//! The coverage of an MR: the Cobertura reports its newest pipeline keeps, once it is proved they are of its head.
use super::Client;
use super::rest::mr_path;
use crate::coverage;
use crate::forge::http::{self, body_within};
use crate::forge::{
    Coverage, DiffFile, FileKind, JobId, JobReport, JobReports, LeftOut, MergedCoverage, MrKey, NoCoverage, PipelineStatus, ProjectId,
    ProjectPath, Refs, Sha,
};
use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// The longest the host a report is redirected to may take to send it.
pub(super) const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
const COBERTURA: &str = "cobertura";
const LOG: &str = "trace";
/// GitLab's own limit on a Cobertura file.
const MAX_PACKED_BYTES: usize = 10 * 1024 * 1024;
const MAX_REPORTS: usize = 64;
/// How many reports are held in memory at once.
const AT_ONCE: usize = 8;

/// A pipeline as `merge_requests/:iid/pipelines` lists it: first the one GitLab shows on the MR, the newest of its kind.
#[derive(Deserialize)]
struct Pipeline {
    id: u64,
    /// The project it ran in: the fork's for an MR from a fork.
    project_id: ProjectId,
    sha: Sha,
    status: PipelineStatus,
}

#[derive(Deserialize)]
struct Job {
    id: JobId,
    name: String,
    status: PipelineStatus,
    #[serde(default)]
    artifacts: Vec<Artifact>,
    #[serde(default)]
    artifacts_expire_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct Artifact {
    file_type: String,
}

impl Job {
    fn has_report(&self) -> bool {
        self.artifacts.iter().any(|artifact| artifact.file_type == COBERTURA)
    }

    /// When its files expired. GitLab then lists none but the log, and never says whether a report was among them.
    fn expired_at(&self) -> Option<DateTime<Utc>> {
        let is_empty = self.artifacts.iter().all(|artifact| artifact.file_type == LOG);
        self.artifacts_expire_at.filter(|_| is_empty)
    }

    /// The job this is one part of, as GitLab's `parallel` names them: `test 1/4` gives `test`.
    fn split_from(&self) -> Option<&str> {
        let (name, part) = self.name.rsplit_once(' ')?;
        let (index, total) = part.split_once('/')?;
        let is_part = [index, total].into_iter().all(|number| number.parse::<u32>().is_ok());
        is_part.then_some(name)
    }
}

/// A job that starts another pipeline, a child of this one or one of another project.
#[derive(Deserialize)]
struct Bridge {
    downstream_pipeline: Option<Downstream>,
}

#[derive(Deserialize)]
struct Downstream {
    project_id: ProjectId,
}

/// The commit a pipeline tested: for a merged result, the target's tip then the MR's head are its parents.
#[derive(Deserialize)]
struct TestedCommit {
    parent_ids: Vec<Sha>,
}

#[derive(Deserialize)]
struct Comparison {
    diffs: Vec<ComparedFile>,
    /// GitLab stopped before the end: `diffs` is only a part.
    compare_timeout: bool,
}

#[derive(Deserialize)]
struct ComparedFile {
    old_path: String,
    new_path: String,
}

/// Whether a redirect of a report may lead to `link`: GitLab names the host, any it keeps files on, but never in clear.
pub(super) fn is_file_link(link: &Url) -> bool {
    link.scheme() == "https"
}

/// The jobs of a pipeline that say what it covers.
struct ReportJobs {
    with_report: Vec<Job>,
    /// The names of those that failed and hold none.
    failed: Vec<String>,
}

/// The jobs that hold a report, or why the reports of `jobs` are not all there.
fn with_every_report(jobs: Vec<Job>) -> Result<ReportJobs, NoCoverage> {
    // A job run again after its pipeline passed has no report until it ends. `Created` is one that never ran.
    if jobs.iter().any(|job| job.status.is_running() && job.status != PipelineStatus::Created) {
        return Err(NoCoverage::PipelineIs(PipelineStatus::Running));
    }
    let last_expired = jobs.iter().filter_map(Job::expired_at).max();
    let (with_report, without): (Vec<Job>, Vec<Job>) = jobs.into_iter().partition(Job::has_report);
    if with_report.is_empty() {
        return Err(last_expired.map_or(NoCoverage::NoReport, NoCoverage::Expired));
    }
    if with_report.len() > MAX_REPORTS {
        return Err(NoCoverage::TooBig);
    }
    let split: BTreeSet<&str> = with_report.iter().filter_map(Job::split_from).collect();
    if without.iter().filter_map(Job::split_from).any(|name| split.contains(name)) {
        return Err(NoCoverage::MissingPart);
    }
    let has_failed = |job: &Job| matches!(job.status, PipelineStatus::Failed | PipelineStatus::Canceled);
    let failed = without.into_iter().filter(has_failed).map(|job| job.name).collect();
    Ok(ReportJobs { with_report, failed })
}

impl Client {
    /// What the reports of the MR's newest pipeline say of `files`; a `NoCoverage` when they cannot be trusted on it.
    /// Everything but the reports `known` is read again: whether they are of the head, and which files the target changed.
    pub(crate) async fn coverage(&self, key: &MrKey, refs: &Refs, files: &[DiffFile], known: &JobReports) -> Result<MergedCoverage> {
        let pipeline = self.passed_pipeline(key).await?;
        let (changed_on_target, jobs, no_child, checkout) = tokio::join!(
            self.changed_on_target(&pipeline, refs),
            self.report_jobs(&pipeline),
            self.ensure_no_child(&pipeline),
            self.project_path(pipeline.project_id)
        );
        let changed_on_target = changed_on_target?;
        let jobs = jobs?;
        no_child?;
        let wanted: BTreeSet<String> = files.iter().filter(|f| f.change != FileKind::Deleted).map(|f| f.new_path.clone()).collect();
        let withheld: Vec<String> = files.iter().filter(|file| file.too_large).map(|file| file.new_path.clone()).collect();
        let reports = self.reports(&pipeline, &jobs.with_report, &checkout?, Arc::new(wanted), known).await?;
        let merged = Coverage { failed_jobs: jobs.failed, ..coverage::merge(reports.0.values()) };
        let coverage = merged.leaving_out(changed_on_target, LeftOut::ChangedOnTarget).leaving_out(withheld, LeftOut::DiffWithheld);
        Ok(MergedCoverage { coverage, reports })
    }

    /// The files that differ between the head of the MR and what `pipeline` tested, so their lines may have moved.
    /// A pipeline that did not test this head, alone or merged in its target, is `OtherCommit`.
    async fn changed_on_target(&self, pipeline: &Pipeline, refs: &Refs) -> Result<BTreeSet<String>> {
        if pipeline.sha == refs.head {
            return Ok(BTreeSet::new());
        }
        let repository = format!("projects/{}/repository", pipeline.project_id);
        let tested: TestedCommit = self.http.get(&format!("{repository}/commits/{}", pipeline.sha)).await.map_err(gone_commit)?;
        let [target, head] = tested.parent_ids.as_slice() else { return Err(NoCoverage::OtherCommit.into()) };
        ensure!(*head == refs.head, NoCoverage::OtherCommit);
        // The diff starts at the target's tip: merging the head there adds nothing to it.
        if *target == refs.base {
            return Ok(BTreeSet::new());
        }
        let path = format!("{repository}/compare?from={}&to={}&straight=true", refs.head, pipeline.sha);
        let comparison: Comparison = self.http.get(&path).await?;
        ensure!(!comparison.compare_timeout, NoCoverage::TargetTooFar);
        Ok(comparison.diffs.into_iter().flat_map(|file| [file.old_path, file.new_path]).collect())
    }

    /// Fails when `pipeline` started one in its own project: a line its reports miss may be one the child ran.
    async fn ensure_no_child(&self, pipeline: &Pipeline) -> Result<()> {
        let bridges: Vec<Bridge> =
            self.http.get_all(&format!("projects/{}/pipelines/{}/bridges", pipeline.project_id, pipeline.id)).await?;
        let has_child =
            bridges.into_iter().filter_map(|bridge| bridge.downstream_pipeline).any(|child| child.project_id == pipeline.project_id);
        ensure!(!has_child, NoCoverage::ChildPipelines);
        Ok(())
    }

    async fn passed_pipeline(&self, key: &MrKey) -> Result<Pipeline> {
        let pipelines: Vec<Pipeline> = self.http.get(&format!("{}/pipelines?per_page=1", mr_path(key))).await?;
        let newest = pipelines.into_iter().next().ok_or(NoCoverage::NoPipeline)?;
        ensure!(newest.status == PipelineStatus::Success, NoCoverage::PipelineIs(newest.status));
        Ok(newest)
    }

    /// The jobs of `pipeline`, the last run of each.
    async fn report_jobs(&self, pipeline: &Pipeline) -> Result<ReportJobs> {
        let jobs: Vec<Job> = self.http.get_all(&format!("projects/{}/pipelines/{}/jobs", pipeline.project_id, pipeline.id)).await?;
        Ok(with_every_report(jobs)?)
    }

    /// Every report, or the first failure: with one missing, the others would show as not covered lines it ran.
    async fn reports(
        &self,
        pipeline: &Pipeline,
        jobs: &[Job],
        checkout: &ProjectPath,
        wanted: Arc<BTreeSet<String>>,
        known: &JobReports,
    ) -> Result<JobReports> {
        let reports = jobs.iter().map(|job| async {
            let report = match known.0.get(&job.id) {
                Some(report) => report.clone(),
                None => self.download(pipeline.project_id, job.id, checkout.clone(), Arc::clone(&wanted)).await?,
            };
            anyhow::Ok((job.id, report))
        });
        // Collected: a stream over the borrowed iterator is not `Send`, and the TUI asks from a task of its own.
        futures_util::stream::iter(reports.collect::<Vec<_>>()).buffer_unordered(AT_ONCE).try_collect().await.map(JobReports)
    }

    /// What the report of one job says of the files `wanted`.
    async fn download(&self, project: ProjectId, job: JobId, checkout: ProjectPath, wanted: Arc<BTreeSet<String>>) -> Result<JobReport> {
        let gzip = self.report(project, job).await?;
        crate::blocking::run(move || Ok(coverage::read_report(&gzip, &checkout, &wanted)?)).await
    }

    /// The report of one job, gzipped. gitlab.com redirects to the host that keeps it, others may send it themselves.
    async fn report(&self, project: ProjectId, job: JobId) -> Result<Vec<u8>> {
        let path = format!("projects/{project}/jobs/{job}/artifacts?file_type={COBERTURA}");
        let answer = self.http.get_or_redirect(&path).await?;
        let file = if answer.status().is_redirection() { self.downloads.follow(&answer).await? } else { answer };
        Ok(body_within(file, MAX_PACKED_BYTES).await?.ok_or(NoCoverage::TooBig)?)
    }
}

/// GitLab drops the merge commit of an old push once nothing points at it.
fn gone_commit(err: anyhow::Error) -> anyhow::Error {
    if http::is_missing(&err) { NoCoverage::OtherCommit.into() } else { err }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::coverage::tests::{PAY, gzip};
    use crate::forge::gitlab::{TOKEN_HEADER, fixture};
    use crate::forge::{Forge, LineCoverage};
    use serde_json::{Value, json};
    use wiremock::matchers::{path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const CHARGE: &str = "packages/pay/src/charge.ts";
    const MISSED: &str = r#"number="12" hits="0""#;

    /// GitLab with the MR `acme/widgets!42`, whose head is `bbbb` and whose diff starts at `aaaa`.
    struct FakeGitLab(MockServer);

    impl FakeGitLab {
        /// Its newest pipeline is `pipeline`, with a job for each of `reports`; the project was cloned as `acme/widgets`.
        async fn with(pipeline: Value, reports: &[Vec<u8>]) -> Self {
            let gitlab = Self(MockServer::start().await);
            gitlab.answers("projects/acme%2Fwidgets/merge_requests/42/pipelines", json!([pipeline])).await;
            gitlab.answers("projects/7", json!({"path_with_namespace": "acme/widgets"})).await;
            let artifacts = json!([{"file_type": "trace"}, {"file_type": "cobertura"}]);
            let jobs =
                (0..reports.len()).map(|id| json!({"id": id, "name": "test", "status": "success", "artifacts": artifacts})).collect();
            gitlab.answers("projects/7/pipelines/9001/jobs", jobs).await;
            gitlab.answers("projects/7/pipelines/9001/bridges", json!([])).await;
            for (id, report) in reports.iter().enumerate() {
                Mock::given(path(format!("/api/v4/projects/7/jobs/{id}/artifacts")))
                    .and(query_param("file_type", "cobertura"))
                    .respond_with(ResponseTemplate::new(200).set_body_bytes(report.clone()))
                    .mount(&gitlab.0)
                    .await;
            }
            gitlab
        }

        async fn requests(&self) -> usize {
            self.asked().await.len()
        }

        /// The path of every request it got.
        async fn asked(&self) -> Vec<String> {
            self.0.received_requests().await.unwrap().iter().map(|request| request.url.path().to_owned()).collect()
        }

        async fn answers(&self, at: &str, body: Value) {
            let answer = ResponseTemplate::new(200).set_body_json(body);
            Mock::given(path(format!("/api/v4/{at}"))).respond_with(answer).mount(&self.0).await;
        }

        fn client(&self) -> Client {
            let credentials = Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
            Client::with_base(&credentials, &format!("{}/api/v4/", self.0.uri())).unwrap()
        }

        /// The coverage of the MR as the app asks for it the first time.
        async fn coverage(&self) -> Result<Coverage, NoCoverage> {
            self.coverage_knowing(&JobReports::default()).await.map(|merged| merged.coverage)
        }

        async fn coverage_knowing(&self, known: &JobReports) -> Result<MergedCoverage, NoCoverage> {
            let refs = Refs { base: "aaaa".into(), start: "aaaa".into(), head: "bbbb".into() };
            let file = DiffFile { old_path: CHARGE.into(), new_path: CHARGE.into(), ..DiffFile::default() };
            Forge::GitLab(self.client()).coverage(&fixture::key(), &refs, &[file], known).await.unwrap()
        }
    }

    fn passed_on(sha: &str) -> Value {
        json!({"id": 9001, "project_id": 7, "sha": sha, "status": "success"})
    }

    #[tokio::test]
    async fn the_reports_of_every_job_are_read_together() {
        let ran = PAY.replace(MISSED, r#"number="12" hits="3""#);
        let gitlab = FakeGitLab::with(passed_on("bbbb"), &[gzip(PAY), gzip(&ran), gzip(PAY)]).await;
        let coverage = gitlab.coverage().await.unwrap();
        assert_eq!(coverage.files[CHARGE].line(12), Some(LineCoverage::Covered));
        assert_eq!(coverage.files.len(), 1, "only the files of the diff");
    }

    #[tokio::test]
    async fn a_pipeline_that_did_not_pass_gives_its_status_and_no_report_is_asked() {
        for status in ["running", "failed", "canceled", "skipped", "manual"] {
            let pipeline = json!({"id": 9001, "project_id": 7, "sha": "bbbb", "status": status});
            let gitlab = FakeGitLab::with(pipeline, &[gzip(PAY)]).await;
            assert!(matches!(gitlab.coverage().await, Err(NoCoverage::PipelineIs(is)) if is.word() == status), "{status}");
            assert_eq!(gitlab.requests().await, 1);
        }
    }

    /// GitLab whose pipeline tested `dddd`, the merge of `head` into `target`.
    async fn merged(target: &str, head: &str) -> FakeGitLab {
        let gitlab = FakeGitLab::with(passed_on("dddd"), &[gzip(PAY)]).await;
        gitlab.answers("projects/7/repository/commits/dddd", json!({"parent_ids": [target, head]})).await;
        gitlab
    }

    #[tokio::test]
    async fn a_pipeline_of_the_head_merged_where_its_diff_starts_tested_the_head_itself() {
        let gitlab = merged("aaaa", "bbbb").await;
        assert_eq!(gitlab.coverage().await.unwrap().files.len(), 1);
        assert!(!gitlab.asked().await.iter().any(|path| path.ends_with("/compare")), "nothing to compare");
    }

    #[tokio::test]
    async fn a_file_the_target_changed_too_is_left_out_and_the_others_stay() {
        let gitlab = merged("eeee", "bbbb").await;
        let changed = |path: &str| json!({"compare_timeout": false, "diffs": [{"old_path": path, "new_path": "src/moved.ts"}]});
        let compare = "projects/7/repository/compare";
        let compared = ResponseTemplate::new(200).set_body_json(changed("src/other.ts"));
        Mock::given(path(format!("/api/v4/{compare}")))
            .and(query_param("from", "bbbb"))
            .and(query_param("to", "dddd"))
            .and(query_param("straight", "true"))
            .respond_with(compared)
            .mount(&gitlab.0)
            .await;
        assert_eq!(gitlab.coverage().await.unwrap().files.len(), 1);
        let gitlab = merged("eeee", "bbbb").await;
        gitlab.answers(compare, changed(CHARGE)).await;
        let coverage = gitlab.coverage().await.unwrap();
        assert_eq!(coverage, Coverage { left_out: [(CHARGE.to_owned(), LeftOut::ChangedOnTarget)].into(), ..Coverage::default() });
    }

    #[tokio::test]
    async fn a_known_report_is_not_downloaded_and_whether_it_fits_the_head_is_read_again() {
        let known = merged("aaaa", "bbbb").await.coverage_knowing(&JobReports::default()).await.unwrap().reports;
        let gitlab = merged("eeee", "bbbb").await;
        let changed = json!({"compare_timeout": false, "diffs": [{"old_path": CHARGE, "new_path": CHARGE}]});
        gitlab.answers("projects/7/repository/compare", changed).await;
        let merged_again = gitlab.coverage_knowing(&known).await.unwrap();
        assert_eq!(merged_again.coverage.left_out[CHARGE], LeftOut::ChangedOnTarget);
        assert_eq!(merged_again.reports, known);
        assert!(!gitlab.asked().await.iter().any(|path| path.ends_with("/artifacts")));
        assert_eq!(merged("aaaa", "cccc").await.coverage_knowing(&known).await, Err(NoCoverage::OtherCommit));
    }

    #[tokio::test]
    async fn a_list_of_target_changes_cut_short_gives_nothing() {
        let gitlab = merged("eeee", "bbbb").await;
        gitlab.answers("projects/7/repository/compare", json!({"compare_timeout": true, "diffs": []})).await;
        assert_eq!(gitlab.coverage().await, Err(NoCoverage::TargetTooFar));
    }

    #[tokio::test]
    async fn a_pipeline_that_did_not_test_the_head_gives_nothing() {
        for gitlab in [merged("aaaa", "cccc").await, merged("bbbb", "cccc").await, FakeGitLab::with(passed_on("dddd"), &[gzip(PAY)]).await]
        {
            assert_eq!(gitlab.coverage().await, Err(NoCoverage::OtherCommit));
        }
    }

    #[tokio::test]
    async fn a_child_pipeline_hides_the_coverage_and_one_of_another_project_does_not() {
        for (project, is_read) in [(7, false), (8, true)] {
            let gitlab = FakeGitLab::with(passed_on("bbbb"), &[]).await;
            gitlab.0.reset().await;
            gitlab
                .answers(
                    "projects/7/pipelines/9001/bridges",
                    json!([{"downstream_pipeline": null}, {"downstream_pipeline": {"project_id": project}}]),
                )
                .await;
            let pipeline = serde_json::from_value(passed_on("bbbb")).unwrap();
            assert_eq!(gitlab.client().ensure_no_child(&pipeline).await.is_ok(), is_read);
        }
    }

    fn job(name: &str, files: &[&str], expire_at: Option<&str>) -> Job {
        let artifacts: Vec<Value> = files.iter().map(|kind| json!({"file_type": kind})).collect();
        serde_json::from_value(
            json!({"id": 1, "name": name, "status": "success", "artifacts": artifacts, "artifacts_expire_at": expire_at}),
        )
        .unwrap()
    }

    #[test]
    fn reports_gone_with_the_files_of_their_jobs_are_expired() {
        let expired = job("test", &["trace"], Some("2026-09-22T09:12:00Z"));
        let reason = with_every_report(vec![job("lint", &["trace"], None), expired]).err().unwrap();
        assert_eq!(reason.to_string(), "its newest pipeline has no coverage report, and files of its jobs expired on 22 Sep 2026");
        let other_files = job("build", &["trace", "archive"], Some("2027-09-22T09:12:00Z"));
        assert_eq!(with_every_report(vec![other_files]).err(), Some(NoCoverage::NoReport));
    }

    #[test]
    fn a_job_run_again_after_its_pipeline_passed_hides_the_others() {
        let again = Job { status: PipelineStatus::Running, ..job("test", &[], None) };
        let reason = with_every_report(vec![job("e2e", &["cobertura"], None), again]).err();
        assert_eq!(reason, Some(NoCoverage::PipelineIs(PipelineStatus::Running)));
    }

    #[tokio::test]
    async fn a_file_whose_diff_is_withheld_is_left_out() {
        let gitlab = FakeGitLab::with(passed_on("bbbb"), &[gzip(PAY)]).await;
        let refs = Refs { base: "aaaa".into(), start: "aaaa".into(), head: "bbbb".into() };
        let file = DiffFile { new_path: CHARGE.into(), too_large: true, ..DiffFile::default() };
        let coverage = gitlab.client().coverage(&fixture::key(), &refs, &[file], &JobReports::default()).await.unwrap().coverage;
        assert_eq!(coverage.left_out[CHARGE], LeftOut::DiffWithheld);
    }

    #[test]
    fn a_part_of_a_split_job_with_no_report_hides_the_others() {
        let reporting = |name: &str| job(name, &["trace", "cobertura"], None);
        let without = |name: &str| job(name, &["trace"], None);
        assert_eq!(with_every_report(vec![reporting("test 1/2"), without("test 2/2")]).err(), Some(NoCoverage::MissingPart));
        assert_eq!(
            with_every_report(vec![reporting("test 1/2"), reporting("test 2/2"), without("e2e 1/2"), without("lint")])
                .unwrap()
                .with_report
                .len(),
            2
        );
    }

    #[test]
    fn a_job_that_failed_with_no_report_is_named_and_one_that_sent_its_report_is_not() {
        let failed = |name: &str, files: &[&str]| Job { status: PipelineStatus::Failed, ..job(name, files, None) };
        let jobs = vec![failed("unit", &["cobertura"]), failed("e2e", &["trace"]), job("lint", &["trace"], None)];
        assert_eq!(with_every_report(jobs).unwrap().failed, ["e2e"]);
    }

    /// GitLab that keeps the one report of its pipeline on another host, which it gives back too.
    async fn with_report_elsewhere(file: ResponseTemplate) -> (FakeGitLab, MockServer) {
        let (gitlab, elsewhere) = (FakeGitLab::with(passed_on("bbbb"), &[]).await, MockServer::start().await);
        let link = format!("{}/1.gz?signature=s3cr3t", elsewhere.uri());
        let redirect = ResponseTemplate::new(302).insert_header("location", link);
        Mock::given(path("/api/v4/projects/7/jobs/3/artifacts")).respond_with(redirect).mount(&gitlab.0).await;
        Mock::given(path("/1.gz")).respond_with(file).mount(&elsewhere).await;
        (gitlab, elsewhere)
    }

    #[tokio::test]
    async fn the_host_that_keeps_a_report_gets_no_token_and_no_other_credential() {
        let (gitlab, elsewhere) = with_report_elsewhere(ResponseTemplate::new(200).set_body_bytes(gzip(PAY))).await;
        assert_eq!(gitlab.client().report(ProjectId(7), JobId(3)).await.unwrap(), gzip(PAY));
        let asked = gitlab.0.received_requests().await.unwrap();
        assert!(asked.iter().all(|request| request.headers.contains_key(TOKEN_HEADER)), "GitLab itself does");
        let fetched = elsewhere.received_requests().await.unwrap();
        let mut sent: Vec<&str> = fetched[0].headers.keys().map(reqwest::header::HeaderName::as_str).collect();
        sent.sort_unstable();
        assert_eq!((fetched.len(), sent), (1, vec!["accept", "host", "user-agent"]));
        assert!(!format!("{:?}", fetched[0]).contains("glpat"));
    }

    #[tokio::test]
    async fn the_signed_link_of_a_report_reaches_neither_the_log_nor_an_error() {
        let (gitlab, _elsewhere) = with_report_elsewhere(ResponseTemplate::new(403).set_body_string("s3cr3t")).await;
        crate::log::capture::start();
        let refused = format!("{:#}", gitlab.client().report(ProjectId(7), JobId(3)).await.unwrap_err());
        assert_eq!(refused, "127.0.0.1 answered HTTP 403");
        let logged = crate::log::capture::text();
        assert!(logged.contains("/api/v4/projects/7/jobs/3/artifacts 302") && !logged.contains(".gz"), "{logged}");
    }

    #[test]
    fn a_report_is_never_fetched_in_clear() {
        let is_followed = |link: &str| is_file_link(&Url::parse(link).unwrap());
        assert!(is_followed("https://cdn.acme.test/1.gz?signature=s3cr3t"));
        assert!(!is_followed("http://cdn.acme.test/1.gz") && !is_followed("file:///etc/passwd"));
    }

    #[tokio::test]
    async fn an_mr_with_no_pipeline_or_no_report_says_so() {
        let gitlab = FakeGitLab::with(passed_on("bbbb"), &[]).await;
        assert_eq!(gitlab.coverage().await, Err(NoCoverage::NoReport));
        gitlab.0.reset().await;
        gitlab.answers("projects/acme%2Fwidgets/merge_requests/42/pipelines", json!([])).await;
        assert_eq!(gitlab.coverage().await, Err(NoCoverage::NoPipeline));
    }

    #[tokio::test]
    async fn one_bad_report_among_good_ones_fails_the_whole_answer() {
        let damaged = FakeGitLab::with(passed_on("bbbb"), &[gzip(PAY), b"<html>".to_vec()]).await;
        assert_eq!(damaged.coverage().await, Err(NoCoverage::Unreadable));
        let huge = FakeGitLab::with(passed_on("bbbb"), &[gzip(PAY), vec![0; MAX_PACKED_BYTES + 1]]).await;
        assert_eq!(huge.coverage().await, Err(NoCoverage::TooBig));
    }

    #[tokio::test]
    async fn more_reports_than_revu_reads_are_too_big_and_none_is_asked() {
        let gitlab = FakeGitLab::with(passed_on("bbbb"), &vec![gzip(PAY); MAX_REPORTS + 1]).await;
        assert_eq!(gitlab.coverage().await, Err(NoCoverage::TooBig));
        assert_eq!(gitlab.requests().await, 4, "the pipelines, the jobs, the bridges and the project");
    }
}

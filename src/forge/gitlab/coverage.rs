//! The coverage of an MR: the Cobertura reports its newest pipeline keeps, once it is proved they are of its head.
use super::Client;
use super::rest::mr_path;
use crate::coverage::{self, Report};
use crate::forge::http::{self, body_within};
use crate::forge::{Coverage, DiffFile, FileKind, MrKey, NoCoverage, PipelineStatus, ProjectId, ProjectPath, Refs, Sha};
use anyhow::{Result, ensure};
use futures_util::{StreamExt as _, TryStreamExt as _};
use reqwest::Method;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::sync::Arc;

const COBERTURA: &str = "cobertura";
/// GitLab's own limit on a Cobertura file.
const MAX_PACKED_BYTES: usize = 10 * 1024 * 1024;
const MAX_REPORTS: usize = 64;
/// How many reports are held in memory at once.
const AT_ONCE: usize = 8;

/// A pipeline as `merge_requests/:iid/pipelines` lists it, newest first.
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
    id: u64,
    #[serde(default)]
    artifacts: Vec<Artifact>,
}

#[derive(Deserialize)]
struct Artifact {
    file_type: String,
}

impl Job {
    fn has_report(&self) -> bool {
        self.artifacts.iter().any(|artifact| artifact.file_type == COBERTURA)
    }
}

impl Client {
    /// What the reports of the MR's newest pipeline say of `files`; a `NoCoverage` when they cannot be trusted on it.
    pub(crate) async fn coverage(&self, key: &MrKey, refs: &Refs, files: &[DiffFile]) -> Result<Coverage> {
        let pipeline = self.passed_pipeline(key).await?;
        ensure!(pipeline.sha == refs.head, NoCoverage::OtherCommit);
        let (jobs, checkout) = tokio::join!(self.report_jobs(&pipeline), self.project_path(pipeline.project_id));
        let wanted = files.iter().filter(|file| file.change != FileKind::Deleted).map(|file| file.new_path.clone()).collect();
        let reports = self.reports(&pipeline, &jobs?, &checkout?, Arc::new(wanted)).await?;
        Ok(coverage::merge(reports))
    }

    async fn passed_pipeline(&self, key: &MrKey) -> Result<Pipeline> {
        let pipelines: Vec<Pipeline> = self.http.get(&format!("{}/pipelines?per_page=1", mr_path(key))).await?;
        let newest = pipelines.into_iter().next().ok_or(NoCoverage::NoPipeline)?;
        ensure!(newest.status == PipelineStatus::Success, NoCoverage::PipelineIs(newest.status));
        Ok(newest)
    }

    /// The jobs of `pipeline` that hold a report, the last run of each.
    async fn report_jobs(&self, pipeline: &Pipeline) -> Result<Vec<Job>> {
        let jobs: Vec<Job> = self.http.get_all(&format!("projects/{}/pipelines/{}/jobs", pipeline.project_id, pipeline.id)).await?;
        let with_report: Vec<Job> = jobs.into_iter().filter(Job::has_report).collect();
        ensure!(!with_report.is_empty(), NoCoverage::NoReport);
        ensure!(with_report.len() <= MAX_REPORTS, NoCoverage::TooBig);
        Ok(with_report)
    }

    /// Every report, or the first failure: with one missing, the others would show as not covered lines it ran.
    async fn reports(
        &self,
        pipeline: &Pipeline,
        jobs: &[Job],
        checkout: &ProjectPath,
        wanted: Arc<BTreeSet<String>>,
    ) -> Result<Vec<Report>> {
        let reports = jobs.iter().map(|job| async {
            let gzip = self.report(pipeline.project_id, job.id).await?;
            let (checkout, wanted) = (checkout.clone(), Arc::clone(&wanted));
            crate::blocking::run(move || Ok(coverage::read_report(&gzip, &checkout, &wanted)?)).await
        });
        futures_util::stream::iter(reports).buffer_unordered(AT_ONCE).try_collect().await
    }

    /// The report of one job, gzipped. A host that keeps it elsewhere redirects, which is not followed.
    async fn report(&self, project: ProjectId, job: u64) -> Result<Vec<u8>> {
        let path = format!("projects/{project}/jobs/{job}/artifacts?file_type={COBERTURA}");
        let answer = self.http.send(Method::GET, &path, None).await.map_err(kept_elsewhere)?;
        Ok(body_within(answer, MAX_PACKED_BYTES).await?.ok_or(NoCoverage::TooBig)?)
    }
}

/// A redirect as its reason: GitLab repeats the link in the body, and that link reads the report with no token.
fn kept_elsewhere(err: anyhow::Error) -> anyhow::Error {
    let is_redirect = http::status(&err).is_some_and(|status| status.is_redirection());
    if is_redirect { NoCoverage::KeptElsewhere.into() } else { err }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::coverage::tests::{PAY, gzip};
    use crate::forge::gitlab::fixture;
    use crate::forge::{Forge, LineCoverage};
    use serde_json::{Value, json};
    use wiremock::matchers::{path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const CHARGE: &str = "packages/pay/src/charge.ts";
    const MISSED: &str = r#"number="12" hits="0""#;

    /// GitLab with the MR `acme/widgets!42`, whose head is `bbbb`.
    struct FakeGitLab(MockServer);

    impl FakeGitLab {
        /// Its newest pipeline is `pipeline`, with a job for each of `reports`; the project was cloned as `acme/widgets`.
        async fn with(pipeline: Value, reports: &[Vec<u8>]) -> Self {
            let gitlab = Self(MockServer::start().await);
            gitlab.answers("projects/acme%2Fwidgets/merge_requests/42/pipelines", json!([pipeline])).await;
            gitlab.answers("projects/7", json!({"path_with_namespace": "acme/widgets"})).await;
            let artifacts = json!([{"file_type": "trace"}, {"file_type": "cobertura"}]);
            let jobs = (0..reports.len()).map(|id| json!({"id": id, "artifacts": artifacts})).collect();
            gitlab.answers("projects/7/pipelines/9001/jobs", jobs).await;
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
            self.0.received_requests().await.unwrap().len()
        }

        async fn answers(&self, at: &str, body: Value) {
            let answer = ResponseTemplate::new(200).set_body_json(body);
            Mock::given(path(format!("/api/v4/{at}"))).respond_with(answer).mount(&self.0).await;
        }

        fn client(&self) -> Client {
            let credentials = Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
            Client::with_base(&credentials, &format!("{}/api/v4/", self.0.uri())).unwrap()
        }

        /// The coverage of the MR as the app asks for it.
        async fn coverage(&self) -> Result<Coverage, NoCoverage> {
            let refs = Refs { base: "aaaa".into(), start: "aaaa".into(), head: "bbbb".into() };
            let file = DiffFile { old_path: CHARGE.into(), new_path: CHARGE.into(), ..DiffFile::default() };
            Forge::GitLab(self.client()).coverage(&fixture::key(), &refs, &[file]).await.unwrap()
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

    #[tokio::test]
    async fn a_pipeline_of_another_commit_gives_nothing() {
        let gitlab = FakeGitLab::with(passed_on("cccc"), &[gzip(PAY)]).await;
        assert_eq!(gitlab.coverage().await, Err(NoCoverage::OtherCommit));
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
    async fn the_signed_link_of_a_report_kept_elsewhere_is_never_shown() {
        let gitlab = FakeGitLab::with(passed_on("bbbb"), &[]).await;
        let moved = ResponseTemplate::new(302).set_body_string("moved to https://cdn.acme.test/1.gz?signature=s3cr3t");
        Mock::given(path("/api/v4/projects/7/jobs/3/artifacts")).respond_with(moved).mount(&gitlab.0).await;
        let err = gitlab.client().report(ProjectId(7), 3).await.unwrap_err();
        assert_eq!(format!("{err:#}"), NoCoverage::KeptElsewhere.to_string());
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
        assert_eq!(gitlab.requests().await, 3, "the pipelines, the jobs and the project");
    }
}

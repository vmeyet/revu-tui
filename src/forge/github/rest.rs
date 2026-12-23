//! What GitHub answers best over REST: who I am, the changed files, public comments, approvals
//! and the lookups the command line needs.
use super::Client;
use super::wire::{self, RestUser};
use crate::forge::checks::{Checks, Found, Job, JobState};
use crate::forge::http::{self, HttpError};
use crate::forge::{self, DiffFile, Discussion, FileKind, MrKey, Note, Position, ProjectPath, Sha, ThreadId};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Repo {
    full_name: ProjectPath,
}

#[derive(Deserialize)]
struct DeploymentWire {
    id: u64,
    sha: String,
    environment: String,
}

#[derive(Deserialize)]
struct DeploymentStatus {
    state: String,
    #[serde(default)]
    environment_url: Option<String>,
}

#[derive(Deserialize)]
struct PrNumber {
    number: u64,
}

/// One changed file of `pulls/:n/files`: `patch` is the unified body, absent for binary files and
/// for diffs GitHub will not send.
#[derive(Deserialize)]
pub(super) struct File {
    filename: String,
    #[serde(default)]
    previous_filename: Option<String>,
    status: String,
    #[serde(default)]
    patch: Option<String>,
    #[serde(default)]
    changes: u32,
}

impl From<File> for DiffFile {
    fn from(f: File) -> Self {
        let withheld = f.patch.is_none() && f.changes > 0;
        DiffFile {
            diff: f.patch.map(|p| if p.is_empty() || p.ends_with('\n') { p } else { format!("{p}\n") }).unwrap_or_default(),
            old_path: f.previous_filename.clone().unwrap_or_else(|| f.filename.clone()),
            new_path: f.filename,
            change: match f.status.as_str() {
                "added" => FileKind::Added,
                "removed" => FileKind::Deleted,
                "renamed" => FileKind::Renamed,
                _ => FileKind::Modified,
            },
            too_large: withheld,
        }
    }
}

/// A public comment as REST answers it: a line comment of a review or a PR comment.
#[derive(Deserialize)]
struct PostedComment {
    id: forge::NoteId,
    node_id: ThreadId,
    body: String,
    user: RestUser,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl PostedComment {
    fn into_discussion(self, position: Option<Position>) -> Discussion {
        let resolvable = position.is_some();
        let note = Note {
            id: self.id,
            body: self.body,
            author: self.user.into(),
            created_at: self.created_at,
            updated_at: self.updated_at,
            system: false,
            resolvable,
            resolved: false,
            lines: position.as_ref().map(|_| forge::NoteLines::Current),
            position,
            file_path: None,
            suggestions: vec![],
            reactions: vec![],
            node: None,
            kind: Some(if resolvable { forge::NoteKind::Inline } else { forge::NoteKind::General }),
        };
        Discussion { id: self.node_id, notes: vec![note] }
    }
}

/// The text of a comment as GitHub answers an edit of it.
#[derive(Deserialize)]
struct Held {
    body: String,
}

/// Where GitHub holds a published comment: line comments and PR comments by repo, a review's summary under its PR.
fn note_path(key: &MrKey, note: &Note) -> Result<String> {
    let repo = repo_path(&key.project);
    match note.kind {
        Some(forge::NoteKind::Inline) => Ok(format!("{repo}/pulls/comments/{}", note.id)),
        Some(forge::NoteKind::General) => Ok(format!("{repo}/issues/comments/{}", note.id)),
        Some(forge::NoteKind::Summary) => Ok(format!("{repo}/pulls/{}/reviews/{}", key.number, note.id)),
        None => bail!("this comment was read by an older revu: refresh with r first"),
    }
}

fn decode(content: &str) -> Result<String> {
    let packed: String = content.split_whitespace().collect();
    let bytes = base64::engine::general_purpose::STANDARD.decode(packed).context("the file came back unreadable")?;
    String::from_utf8(bytes).context("the file is not text")
}

pub(super) fn repo_path(project: &ProjectPath) -> String {
    format!("repos/{project}")
}

/// A file of `project` for the contents API, each segment encoded so a `#`, `?` or space stays in its name.
fn contents_path(project: &ProjectPath, path: &str) -> String {
    let segments: Vec<String> = path.split('/').map(http::encode_segment).collect();
    format!("{}/contents/{}", repo_path(project), segments.join("/"))
}

#[derive(Deserialize)]
struct CheckRuns {
    check_runs: Vec<CheckRun>,
}

#[derive(Deserialize)]
struct CheckRun {
    name: String,
    status: String,
    #[serde(default)]
    conclusion: Option<String>,
    #[serde(default)]
    started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    completed_at: Option<DateTime<Utc>>,
    html_url: String,
    app: CheckApp,
}

#[derive(Deserialize)]
struct CheckApp {
    name: String,
}

#[derive(Deserialize)]
struct WorkflowRuns {
    workflow_runs: Vec<WorkflowRun>,
}

#[derive(Deserialize)]
struct WorkflowRun {
    id: u64,
    name: String,
}

impl CheckRun {
    /// `status` says whether it finished, `conclusion` how.
    fn state(&self) -> JobState {
        match (self.status.as_str(), self.conclusion.as_deref()) {
            ("completed", Some("success" | "neutral")) => JobState::Passed,
            ("completed", Some("skipped" | "stale")) => JobState::Skipped,
            ("completed", Some("cancelled")) => JobState::Canceled,
            ("completed", Some("action_required")) => JobState::Manual,
            ("completed", _) => JobState::Failed,
            ("in_progress", _) => JobState::Running,
            _ => JobState::Pending,
        }
    }

    /// The Actions run it belongs to, read from its page: `…/actions/runs/<id>/job/<id>`.
    fn run_id(&self) -> Option<u64> {
        self.html_url.split("/actions/runs/").nth(1)?.split('/').next()?.parse().ok()
    }

    /// Grouped under its workflow's name when Actions ran it, else under the app that did.
    fn found(self, workflows: &[WorkflowRun]) -> Found {
        let stage =
            self.run_id().and_then(|id| workflows.iter().find(|w| w.id == id)).map_or_else(|| self.app.name.clone(), |w| w.name.clone());
        let seconds = self.started_at.zip(self.completed_at).map(|(from, to)| (to - from).num_seconds().max(0).unsigned_abs());
        let order = self.started_at.map_or_else(|| "~".to_owned(), |at| at.to_rfc3339());
        let state = self.state();
        Found { stage, order, job: Job { name: self.name, state, seconds, web_url: self.html_url, allowed_to_fail: false } }
    }
}

#[derive(Deserialize)]
struct RepoAccess {
    #[serde(default)]
    permissions: Option<Permissions>,
}

#[derive(Deserialize)]
struct Permissions {
    #[serde(default)]
    push: bool,
}

#[derive(Deserialize)]
struct PullHead {
    /// `open`, or `closed` for a merged one too.
    state: String,
    #[serde(default)]
    merged: bool,
    head: HeadRef,
}

impl PullHead {
    fn mr_state(&self) -> forge::MrState {
        match (self.state.as_str(), self.merged) {
            ("open", _) => forge::MrState::Open,
            (_, true) => forge::MrState::Merged,
            (_, false) => forge::MrState::Closed,
        }
    }
}

#[derive(Deserialize)]
struct HeadRef {
    sha: Sha,
    #[serde(default)]
    repo: Option<Repo>,
}

/// A file as the contents API gives it: base64 with line breaks, and the blob it is.
#[derive(Deserialize)]
struct Contents {
    content: String,
    sha: String,
}

impl Client {
    /// GitHub has no API to apply a suggestion: the commit is built here, on the PR's own branch,
    /// and only when I can push to it; a fork's branch or a read-only repo is left to the web.
    /// The file is read at the suggestion's head, not on the branch: its blob sha then makes GitHub refuse the write
    /// when a push changed the file after the head was checked.
    pub(crate) async fn apply(&self, key: &MrKey, branch: &str, suggestion: &forge::Suggestion) -> Result<()> {
        let repo = repo_path(&key.project);
        let pull_path = format!("{repo}/pulls/{}", key.number);
        let (access, pull) = tokio::try_join!(self.http.get::<RepoAccess>(&repo), self.http.get::<PullHead>(&pull_path))?;
        if let Some(reason) = pull.mr_state().finished_reason() {
            bail!(reason);
        }
        let own_branch = pull.head.repo.is_some_and(|r| r.full_name == key.project);
        if !own_branch || !access.permissions.is_some_and(|p| p.push) {
            bail!("GitHub has no API to apply this suggestion here: o opens it on the web");
        }
        if pull.head.sha != suggestion.head {
            bail!("the branch moved since you read it: try again once the MR is refreshed");
        }
        let path = contents_path(&key.project, &suggestion.path);
        let file: Contents = self.http.get(&format!("{path}?ref={}", suggestion.head)).await?;
        let text = decode(&file.content)?;
        let proposal = crate::review::suggestion::Proposal {
            above: suggestion.above,
            below: suggestion.below,
            text: crate::sanitize::unmarked(&suggestion.text),
        };
        let changed = crate::review::suggestion::apply_to(&text, suggestion.line, &proposal)?;
        let body = json!({
            "message": format!("Apply suggestion to {}", suggestion.path),
            "content": base64::engine::general_purpose::STANDARD.encode(changed),
            "sha": file.sha,
            "branch": branch,
        });
        self.http.put_json::<serde_json::Value>(&path, &body).await.map(|_| ()).map_err(commit_refused)
    }

    /// The check runs on `head`, grouped by workflow; `None` when nothing ran on it.
    pub(crate) async fn checks(&self, key: &MrKey, head: &str) -> Result<Option<Checks>> {
        let repo = repo_path(&key.project);
        let runs_path = format!("{repo}/commits/{head}/check-runs?per_page=100");
        let workflows_path = format!("{repo}/actions/runs?head_sha={head}&per_page=100");
        let (runs, workflows) = tokio::try_join!(self.http.get::<CheckRuns>(&runs_path), self.http.get::<WorkflowRuns>(&workflows_path))?;
        if runs.check_runs.is_empty() {
            return Ok(None);
        }
        let found = runs.check_runs.into_iter().map(|run| run.found(&workflows.workflow_runs)).collect();
        let web_url = format!("https://{}/{}/pull/{}/checks", self.host(), key.project, key.number);
        Ok(Some(Checks::from_jobs(Some(web_url), found)))
    }

    /// The newest deployment of each environment the branch went to, once its last status is a
    /// success with an address; GitHub keeps the address on the status, not the deployment.
    pub(crate) async fn deployments(&self, key: &MrKey, branch: &str, head: &str) -> Result<Vec<forge::Deployment>> {
        let repo = repo_path(&key.project);
        let listed: Vec<DeploymentWire> =
            self.http.get(&format!("{repo}/deployments?ref={}&per_page=30", http::encode_segment(branch))).await?;
        let mut newest: Vec<DeploymentWire> = vec![];
        for deployment in listed {
            if newest.iter().all(|n| n.environment != deployment.environment) {
                newest.push(deployment);
            }
        }
        let paths: Vec<String> = newest.iter().map(|d| format!("{repo}/deployments/{}/statuses?per_page=1", d.id)).collect();
        let statuses = futures_util::future::try_join_all(paths.iter().map(|p| self.http.get::<Vec<DeploymentStatus>>(p))).await?;
        Ok(newest
            .into_iter()
            .zip(statuses)
            .filter_map(|(d, status)| {
                let last = status.into_iter().next().filter(|s| s.state == "success")?;
                let url = last.environment_url.filter(|u| !u.is_empty())?;
                Some(forge::Deployment { environment: d.environment, url, current: d.sha == head })
            })
            .collect())
    }

    pub(crate) async fn me(&self) -> Result<forge::User> {
        self.http.get::<RestUser>("user").await.map(forge::User::from)
    }

    /// The `owner/repo` of the repository with this numeric id.
    pub(crate) async fn project_path(&self, id: forge::ProjectId) -> Result<ProjectPath> {
        let repo: Repo = self.http.get(&format!("repositories/{id}")).await.with_context(|| format!("repository {id}"))?;
        Ok(repo.full_name)
    }

    /// The open PR whose head is `branch` in the repository itself, if any.
    pub(crate) async fn mr_for_branch(&self, project: &ProjectPath, branch: &str) -> Result<Option<u64>> {
        let (owner, _) = super::owner_and_name(project)?;
        let head = http::encode_segment(&format!("{owner}:{branch}"));
        let found: Vec<PrNumber> = self.http.get(&format!("{}/pulls?state=open&head={head}", repo_path(project))).await?;
        Ok(found.first().map(|p| p.number))
    }

    /// The whole file at `sha`, raw, to show the lines around a hunk.
    pub(crate) async fn file(&self, project: &ProjectPath, path: &str, sha: &str) -> Result<String> {
        self.get_raw(&format!("{}?ref={}", contents_path(project, path), http::encode_segment(sha))).await
    }

    pub(crate) async fn diffs(&self, key: &MrKey) -> Result<Vec<DiffFile>> {
        let files: Vec<File> =
            self.http.get_all_with_code(&format!("{}/pulls/{}/files", repo_path(&key.project), key.number), "patch").await?;
        Ok(files.into_iter().map(DiffFile::from).collect())
    }

    /// A public comment: on a line of the head commit when `position` is given, else on the PR.
    pub(crate) async fn comment(&self, key: &MrKey, body: &str, position: Option<&Position>) -> Result<Discussion> {
        let Some(position) = position else {
            let path = format!("{}/issues/{}/comments", repo_path(&key.project), key.number);
            return self.http.post_json::<PostedComment>(&path, &json!({"body": body})).await.map(|c| c.into_discussion(None));
        };
        let (side, line) = wire::side_of(position.line).context("the line has no number")?;
        let mut payload = json!({"body": body, "commit_id": position.refs.head, "path": position.path(), "line": line, "side": side});
        if let Some((start_side, start_line)) = position.start.and_then(wire::side_of) {
            payload["start_line"] = json!(start_line);
            payload["start_side"] = json!(start_side);
        }
        let path = format!("{}/pulls/{}/comments", repo_path(&key.project), key.number);
        self.http.post_json::<PostedComment>(&path, &payload).await.map(|c| c.into_discussion(Some(position.clone())))
    }

    /// Deletes one published comment; one already gone is no error.
    pub(crate) async fn delete_note(&self, key: &MrKey, note: &Note) -> Result<()> {
        if note.kind == Some(forge::NoteKind::Summary) {
            bail!("GitHub keeps the summary of a review: it cannot be deleted");
        }
        http::deleted_or_gone(self.http.delete(&note_path(key, note)?).await)
    }

    /// Replaces the text of one published comment; answers the text GitHub now holds.
    pub(crate) async fn edit_note(&self, key: &MrKey, note: &Note, body: &str) -> Result<String> {
        let method = if note.kind == Some(forge::NoteKind::Summary) { Method::PUT } else { Method::PATCH };
        let held = self.http.send_json::<Held>(method, &note_path(key, note)?, &json!({"body": body})).await;
        held.map(|held| held.body).map_err(http::edit_refused)
    }

    /// Gives the PR a new title; GitHub keeps its draft state apart, so the title carries none.
    pub(crate) async fn set_title(&self, key: &MrKey, title: &forge::Title) -> Result<()> {
        let path = format!("{}/pulls/{}", repo_path(&key.project), key.number);
        self.http.send_json::<serde_json::Value>(Method::PATCH, &path, &json!({"title": title.as_str()})).await.map(|_| ())
    }

    /// An approval is a review of its own. GitHub has no taking it back for the one who gave it.
    /// GitHub deletes the branch itself when the repo says so; `sha` refuses a push made after the reader looked.
    pub(crate) async fn merge(&self, key: &MrKey, head: &str, plan: forge::MergePlan) -> Result<()> {
        let method = match plan.method {
            forge::MergeMethod::Merge => "merge",
            forge::MergeMethod::Squash => "squash",
            forge::MergeMethod::Rebase => "rebase",
        };
        let path = format!("{}/pulls/{}/merge", repo_path(&key.project), key.number);
        self.http
            .put_json::<serde_json::Value>(&path, &json!({"sha": head, "merge_method": method}))
            .await
            .map(|_| ())
            .map_err(merge_refused)
    }

    pub(crate) async fn approve(&self, key: &MrKey, change: forge::ApprovalChange) -> Result<()> {
        if change == forge::ApprovalChange::Unapprove {
            bail!("GitHub cannot unapprove; request changes or dismiss the review from the web");
        }
        let path = format!("{}/pulls/{}/reviews", repo_path(&key.project), key.number);
        self.http.post_json::<serde_json::Value>(&path, &json!({"event": "APPROVE"})).await.map(|_| ()).map_err(cannot_approve)
    }
}

/// The answers GitHub gives a merge it will not do, in words the reader can act on.
fn merge_refused(err: anyhow::Error) -> anyhow::Error {
    let Some(refused) = err.downcast_ref::<HttpError>() else { return err };
    match refused.status {
        StatusCode::CONFLICT => anyhow!("the branch moved since you read it: refresh with r and look at the new commits"),
        StatusCode::METHOD_NOT_ALLOWED => anyhow!("GitHub will not merge it yet: {}", refused.message),
        StatusCode::FORBIDDEN => anyhow!("you are not allowed to merge into this branch"),
        _ => err,
    }
}

/// GitHub answers 409 when the file changed since it was read, and when a rule of the branch refuses: its message says which.
fn commit_refused(err: anyhow::Error) -> anyhow::Error {
    match err.downcast_ref::<HttpError>() {
        Some(refused) if refused.status == StatusCode::CONFLICT => {
            anyhow!("GitHub refused: {} · if the branch moved, try again once the MR is refreshed", refused.message)
        }
        _ => err,
    }
}

/// GitHub answers 422 to approving one's own PR, or while a pending review is open.
fn cannot_approve(err: anyhow::Error) -> anyhow::Error {
    match err.downcast_ref::<HttpError>() {
        Some(refused) if refused.status == StatusCode::UNPROCESSABLE_ENTITY => anyhow!("GitHub refused the approval: {}", refused.message),
        _ => err,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::{LineRef, Refs};
    use wiremock::matchers::{body_partial_json, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn key() -> MrKey {
        MrKey::new("acme/widgets", 42)
    }

    fn client(server: &MockServer) -> Client {
        Client::with_base(&Credentials { host: "github.com".into(), token: "ghp_xxxx".into() }, &server.uri()).unwrap()
    }

    fn posted(id: u64) -> serde_json::Value {
        json!({"id": id, "node_id": format!("N_{id}"), "body": "hi", "user": {"id": 2, "login": "nina"}, "created_at": "2026-09-22T10:00:00Z", "updated_at": "2026-09-22T10:00:00Z"})
    }

    #[tokio::test]
    async fn a_line_comment_and_a_pr_comment_are_each_deleted_where_github_holds_them() {
        let server = MockServer::start().await;
        for held in ["/repos/acme/widgets/pulls/comments/7", "/repos/acme/widgets/issues/comments/8"] {
            Mock::given(method("DELETE")).and(path(held)).respond_with(ResponseTemplate::new(204)).expect(1).mount(&server).await;
        }
        let client = client(&server);
        client.delete_note(&key(), &Note::fixture(7, Some(forge::NoteKind::Inline))).await.unwrap();
        client.delete_note(&key(), &Note::fixture(8, Some(forge::NoteKind::General))).await.unwrap();
    }

    #[tokio::test]
    async fn each_kind_of_comment_is_edited_where_github_holds_it() {
        let server = MockServer::start().await;
        let held = [
            ("PATCH", "/repos/acme/widgets/pulls/comments/7", forge::NoteKind::Inline),
            ("PATCH", "/repos/acme/widgets/issues/comments/7", forge::NoteKind::General),
            ("PUT", "/repos/acme/widgets/pulls/42/reviews/7", forge::NoteKind::Summary),
        ];
        for (verb, held_at, _) in held {
            Mock::given(method(verb))
                .and(path(held_at))
                .and(body_partial_json(json!({"body": "hi"})))
                .respond_with(ResponseTemplate::new(200).set_body_json(posted(7)))
                .expect(1)
                .mount(&server)
                .await;
        }
        let client = client(&server);
        for (_, _, kind) in held {
            assert_eq!(client.edit_note(&key(), &Note::fixture(7, Some(kind)), "hi").await.unwrap(), "hi");
        }
    }

    #[tokio::test]
    async fn the_summary_of_a_review_is_refused_before_any_request() {
        let server = MockServer::start().await;
        let refused = client(&server).delete_note(&key(), &Note::fixture(9, Some(forge::NoteKind::Summary))).await.unwrap_err().to_string();
        assert_eq!(refused, "GitHub keeps the summary of a review: it cannot be deleted");
        assert_eq!(server.received_requests().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn a_new_title_is_patched_on_the_pr() {
        let server = MockServer::start().await;
        Mock::given(method("PATCH"))
            .and(path("/repos/acme/widgets/pulls/42"))
            .and(body_partial_json(json!({"title": "Count the widgets"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"number": 42, "title": "Count the widgets"})))
            .expect(1)
            .mount(&server)
            .await;
        client(&server).set_title(&key(), &forge::Title::parse("Count the widgets").unwrap()).await.unwrap();
    }

    #[tokio::test]
    async fn merge_sends_the_head_and_the_method_and_words_the_refusals() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/repos/acme/widgets/pulls/42/merge"))
            .and(body_partial_json(json!({"sha": "bbbb", "merge_method": "squash"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"merged": true, "sha": "cccc"})))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/repos/acme/widgets/pulls/43/merge"))
            .respond_with(
                ResponseTemplate::new(409).set_body_json(json!({"message": "Head branch was modified. Review and try the merge again."})),
            )
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/repos/acme/widgets/pulls/44/merge"))
            .respond_with(ResponseTemplate::new(405).set_body_json(json!({"message": "Required status check \"ci\" is expected."})))
            .mount(&server)
            .await;
        let client = client(&server);
        let plan = forge::MergePlan { method: forge::MergeMethod::Squash, remove_branch: false };
        client.merge(&key(), "bbbb", plan).await.unwrap();
        let moved = client.merge(&MrKey::new("acme/widgets", 43), "bbbb", plan).await.unwrap_err().to_string();
        assert!(moved.contains("the branch moved"), "{moved}");
        let early = client.merge(&MrKey::new("acme/widgets", 44), "bbbb", plan).await.unwrap_err().to_string();
        assert!(early.contains("GitHub will not merge it yet") && early.contains("status check"), "{early}");
    }
    #[tokio::test]
    async fn files_follow_the_pages_and_read_renames_binaries_and_withheld_diffs() {
        let server = MockServer::start().await;
        let next = format!("<{}/repos/acme/widgets/pulls/42/files?per_page=100&page=2>; rel=\"next\"", server.uri());
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/pulls/42/files"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_string(include_str!("fixtures/files_2.json")))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/pulls/42/files"))
            .respond_with(
                ResponseTemplate::new(200).insert_header("link", next.as_str()).set_body_string(include_str!("fixtures/files_1.json")),
            )
            .mount(&server)
            .await;
        let files = client(&server).diffs(&key()).await.unwrap();
        let paths: Vec<&str> = files.iter().map(|f| f.new_path.as_str()).collect();
        assert_eq!(paths, ["src/pay/charge.rs", "src/pay/key.rs", "src/pay/money.rs", "assets/logo.png", "Cargo.lock"]);
        assert!(files[0].diff.starts_with("@@ -12,3 +12,4 @@") && files[0].diff.ends_with("added\n"));
        assert_eq!(files[1].change, FileKind::Added);
        assert_eq!(
            (files[2].change == FileKind::Renamed, files[2].old_path.as_str(), files[2].diff.as_str()),
            (true, "src/pay/amount.rs", "")
        );
        assert!(!files[3].too_large && files[3].diff.is_empty(), "a binary file has no patch and no changes counted");
        assert!(files[4].too_large);
    }

    #[tokio::test]
    async fn a_hidden_character_in_a_patch_shows_as_a_marker() {
        let server = MockServer::start().await;
        let file =
            json!([{"filename": "a.rs", "status": "modified", "changes": 2, "patch": "@@ -1 +1 @@\n-ok\n+if admin\u{2066} {\u{202e}"}]);
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/pulls/42/files"))
            .respond_with(ResponseTemplate::new(200).set_body_json(file))
            .mount(&server)
            .await;
        let files = client(&server).diffs(&key()).await.unwrap();
        assert_eq!(files[0].diff, "@@ -1 +1 @@\n-ok\n+if admin⟨U+2066⟩ {⟨U+202E⟩\n");
    }

    #[tokio::test]
    async fn a_line_comment_goes_on_the_head_commit_and_a_plain_one_on_the_conversation() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/widgets/pulls/42/comments"))
            .and(body_partial_json(
                json!({"commit_id": "bbbb", "path": "src/a.rs", "line": 14, "side": "RIGHT", "start_line": 12, "start_side": "RIGHT"}),
            ))
            .respond_with(ResponseTemplate::new(201).set_body_json(posted(7)))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/widgets/issues/42/comments"))
            .and(body_partial_json(json!({"body": "hi"})))
            .respond_with(ResponseTemplate::new(201).set_body_json(posted(8)))
            .expect(1)
            .mount(&server)
            .await;
        let refs = Refs { base: "aaaa".into(), start: "aaaa".into(), head: "bbbb".into() };
        let position = Position {
            refs,
            old_path: "src/a.rs".into(),
            new_path: "src/a.rs".into(),
            line: LineRef { old: None, new: Some(14) },
            start: Some(LineRef { old: Some(12), new: Some(12) }),
        };
        let client = client(&server);
        let on_line = client.comment(&key(), "hi", Some(&position)).await.unwrap();
        assert!(on_line.notes[0].resolvable && on_line.notes[0].position.is_some());
        let plain = client.comment(&key(), "hi", None).await.unwrap();
        assert_eq!((plain.id.as_str(), plain.notes[0].id), ("N_8", forge::NoteId(8)));
    }

    #[tokio::test]
    async fn lookups_find_the_repository_and_the_pr_of_a_branch() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repositories/7"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"full_name": "acme/widgets"})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/pulls"))
            .and(query_param("head", "acme:feat/checkout"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"number": 42}])))
            .mount(&server)
            .await;
        let client = client(&server);
        assert_eq!(client.project_path(forge::ProjectId(7)).await.unwrap().as_str(), "acme/widgets");
        assert_eq!(client.mr_for_branch(&"acme/widgets".into(), "feat/checkout").await.unwrap(), Some(42));
    }

    #[tokio::test]
    async fn approving_is_a_review_and_unapproving_is_refused_with_the_way_out() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/repos/acme/widgets/pulls/42/reviews"))
            .and(body_partial_json(json!({"event": "APPROVE"})))
            .respond_with(
                ResponseTemplate::new(422)
                    .set_body_json(json!({"message": "Unprocessable Entity", "errors": ["Can not approve your own pull request"]})),
            )
            .mount(&server)
            .await;
        let client = client(&server);
        let err = client.approve(&key(), forge::ApprovalChange::Approve).await.unwrap_err().to_string();
        assert!(err.contains("refused") && err.contains("your own pull request"), "{err}");
        let err = client.approve(&key(), forge::ApprovalChange::Unapprove).await.unwrap_err().to_string();
        assert!(err.contains("cannot unapprove"), "{err}");
    }
    #[tokio::test]
    async fn a_file_is_read_raw_at_a_commit() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/contents/src/pay/charge.rs"))
            .and(query_param("ref", "abc123"))
            .and(wiremock::matchers::header("accept", "application/vnd.github.raw+json"))
            .respond_with(ResponseTemplate::new(200).set_body_string("fn main() {}\n"))
            .mount(&server)
            .await;
        assert_eq!(client(&server).file(&"acme/widgets".into(), "src/pay/charge.rs", "abc123").await.unwrap(), "fn main() {}\n");
    }

    #[tokio::test]
    async fn a_path_or_ref_with_url_characters_stays_whole() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/contents/docs/a%20%231%3F.md"))
            .and(query_param("ref", "fix/#123-login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok\n"))
            .mount(&server)
            .await;
        assert_eq!(client(&server).file(&"acme/widgets".into(), "docs/a #1?.md", "fix/#123-login").await.unwrap(), "ok\n");
    }
    #[tokio::test]
    async fn deployments_take_the_address_from_the_newest_successful_status() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/deployments"))
            .and(query_param("ref", "feat/checkout"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([
                {"id": 3, "sha": "b2", "environment": "preview"},
                {"id": 2, "sha": "b1", "environment": "preview"},
                {"id": 1, "sha": "b1", "environment": "docs"}
            ])))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/deployments/3/statuses"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!([{"state": "success", "environment_url": "https://preview.acme.test"}])),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/deployments/1/statuses"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!([{"state": "failure", "environment_url": "https://docs.acme.test"}])),
            )
            .mount(&server)
            .await;
        let found = client(&server).deployments(&MrKey::new("acme/widgets", 7), "feat/checkout", "b2").await.unwrap();
        assert_eq!(found, [forge::Deployment { environment: "preview".into(), url: "https://preview.acme.test".into(), current: true }]);
    }

    #[tokio::test]
    async fn checks_group_check_runs_by_their_workflow() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/commits/beef/check-runs"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"total_count": 3, "check_runs": [
                {"name": "flaky", "status": "completed", "conclusion": "failure", "started_at": "2026-09-23T11:10:40Z", "completed_at": "2026-09-23T11:10:44Z",
                 "html_url": "https://github.com/acme/widgets/actions/runs/77/job/3", "app": {"name": "GitHub Actions"}},
                {"name": "lint", "status": "completed", "conclusion": "success", "started_at": "2026-09-23T11:10:33Z", "completed_at": "2026-09-23T11:10:36Z",
                 "html_url": "https://github.com/acme/widgets/actions/runs/77/job/1", "app": {"name": "GitHub Actions"}},
                {"name": "coverage", "status": "queued", "conclusion": null, "started_at": null, "completed_at": null,
                 "html_url": "https://codecov.example/run/9", "app": {"name": "Codecov"}}
            ]})))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/actions/runs"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"workflow_runs": [{"id": 77, "name": "ci"}]})))
            .mount(&server)
            .await;
        let checks = client(&server).checks(&key(), "beef").await.unwrap().unwrap();
        let stages: Vec<(&str, Vec<(&str, JobState)>)> =
            checks.stages.iter().map(|s| (s.name.as_str(), s.jobs.iter().map(|j| (j.name.as_str(), j.state)).collect())).collect();
        assert_eq!(
            stages,
            vec![("ci", vec![("flaky", JobState::Failed), ("lint", JobState::Passed)]), ("Codecov", vec![("coverage", JobState::Pending)])]
        );
        assert_eq!(checks.web_url.as_deref(), Some("https://github.com/acme/widgets/pull/42/checks"));
        assert_eq!(checks.stages[0].jobs[0].seconds, Some(4));
    }

    fn suggestion() -> forge::Suggestion {
        forge::Suggestion { id: None, path: "src/a.rs".into(), head: "beef".into(), line: 2, above: 0, below: 0, text: "B".into() }
    }

    async fn repo_and_pull(server: &MockServer, push: bool, head_repo: &str) {
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"full_name": "acme/widgets", "permissions": {"push": push}})))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/pulls/42"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"state": "open", "head": {"sha": "beef", "repo": {"full_name": head_repo}}})),
            )
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn a_suggestion_becomes_a_commit_on_my_own_branch() {
        let server = MockServer::start().await;
        repo_and_pull(&server, true, "acme/widgets").await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/contents/src/a.rs"))
            .and(query_param("ref", "beef"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"content": "YQpi\nCmMK\n", "sha": "blob1"})))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/repos/acme/widgets/contents/src/a.rs"))
            .and(body_partial_json(json!({"content": "YQpCCmMK", "sha": "blob1", "branch": "fix/#123-login"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"commit": {"sha": "c0ffee"}})))
            .expect(1)
            .mount(&server)
            .await;
        client(&server).apply(&key(), "fix/#123-login", &suggestion()).await.unwrap();
    }

    #[tokio::test]
    async fn a_suggestion_holding_a_marker_commits_the_character_it_stands_for() {
        let server = MockServer::start().await;
        repo_and_pull(&server, true, "acme/widgets").await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/contents/src/a.rs"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"content": "YQpiCmMK", "sha": "blob1"})))
            .mount(&server)
            .await;
        let committed = base64::engine::general_purpose::STANDARD.encode("a\nB\u{202e}\nc\n");
        Mock::given(method("PUT"))
            .and(path("/repos/acme/widgets/contents/src/a.rs"))
            .and(body_partial_json(json!({"content": committed})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"commit": {"sha": "c0ffee"}})))
            .expect(1)
            .mount(&server)
            .await;
        let marked = forge::Suggestion { text: "B⟨U+202E⟩".into(), ..suggestion() };
        client(&server).apply(&key(), "main", &marked).await.unwrap();
    }

    #[tokio::test]
    async fn a_suggestion_of_a_pr_merged_meanwhile_is_refused_and_nothing_is_written() {
        let server = MockServer::start().await;
        let pull = json!({"state": "closed", "merged": true, "head": {"sha": "beef", "repo": {"full_name": "acme/widgets"}}});
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/pulls/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(pull))
            .mount(&server)
            .await;
        repo_and_pull(&server, true, "acme/widgets").await;
        Mock::given(method("PUT")).respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).expect(0).mount(&server).await;
        let err = client(&server).apply(&key(), "feat/sum", &suggestion()).await.unwrap_err().to_string();
        assert_eq!(err, "this MR is merged");
    }

    #[tokio::test]
    async fn a_suggestion_read_before_a_push_is_refused_and_nothing_is_written() {
        let server = MockServer::start().await;
        repo_and_pull(&server, true, "acme/widgets").await;
        let pushed = base64::engine::general_purpose::STANDARD.encode("new 1\nnew 2\nnew 3\na\nb\nc\n");
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/contents/src/a.rs"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"content": pushed, "sha": "blob2"})))
            .mount(&server)
            .await;
        Mock::given(method("PUT")).respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).expect(0).mount(&server).await;
        let read_before = forge::Suggestion { head: "a01d".into(), ..suggestion() };
        let err = client(&server).apply(&key(), "feat/sum", &read_before).await.unwrap_err().to_string();
        assert_eq!(err, "the branch moved since you read it: try again once the MR is refreshed");
    }

    #[tokio::test]
    async fn a_file_pushed_between_the_check_and_the_commit_says_to_try_again() {
        let server = MockServer::start().await;
        repo_and_pull(&server, true, "acme/widgets").await;
        Mock::given(method("GET"))
            .and(path("/repos/acme/widgets/contents/src/a.rs"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"content": "YQpiCmMK", "sha": "blob1"})))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(409).set_body_json(json!({"message": "src/a.rs does not match blob1"})))
            .mount(&server)
            .await;
        let err = client(&server).apply(&key(), "feat/sum", &suggestion()).await.unwrap_err().to_string();
        assert_eq!(err, "GitHub refused: src/a.rs does not match blob1 · if the branch moved, try again once the MR is refreshed");
    }

    #[tokio::test]
    async fn a_fork_or_a_read_only_repo_is_left_to_the_web() {
        let server = MockServer::start().await;
        repo_and_pull(&server, true, "someone/widgets").await;
        let err = client(&server).apply(&key(), "feat/sum", &suggestion()).await.unwrap_err().to_string();
        assert!(err.contains("o opens it on the web"), "{err}");
    }
}

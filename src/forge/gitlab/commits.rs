//! The commits of a merge request, and the diff of one of them.
use super::rest::{mr_path, project_path};
use super::{Client, wire};
use crate::forge::{Commit, CommitMessage, DiffFile, MrKey, ProjectPath, Sha};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Deserialize;

/// One commit as `GET /projects/:id/merge_requests/:iid/commits` lists it.
#[derive(Deserialize)]
struct CommitWire {
    id: Sha,
    #[serde(default)]
    parent_ids: Vec<Sha>,
    message: String,
    author_name: String,
    authored_date: DateTime<Utc>,
}

impl From<CommitWire> for Commit {
    fn from(commit: CommitWire) -> Self {
        Self {
            sha: commit.id,
            parent: commit.parent_ids.into_iter().next(),
            message: CommitMessage::parse(&commit.message),
            author: commit.author_name,
            authored_at: commit.authored_date,
        }
    }
}

impl Client {
    /// GitLab lists the newest commit first.
    pub(crate) async fn commits(&self, key: &MrKey) -> Result<Vec<Commit>> {
        let newest_first: Vec<CommitWire> = self.http.get_all(&format!("{}/commits", mr_path(key))).await?;
        Ok(newest_first.into_iter().rev().map(Commit::from).collect())
    }

    /// `GET /projects/:id/repository/commits/:sha/diff`: the files of the MR's diff endpoint, read the same way.
    pub(crate) async fn commit_diff(&self, project: &ProjectPath, sha: &Sha) -> Result<Vec<DiffFile>> {
        let path = format!("{}/repository/commits/{sha}/diff", project_path(project));
        let files: Vec<wire::DiffFile> = self.http.get_all_with_code(&path, "diff").await?;
        Ok(files.into_iter().map(DiffFile::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::FileKind;
    use crate::forge::gitlab::fixture::key;
    use crate::forge::http::paged;
    use wiremock::MockServer;

    const COMMITS: &str = "/api/v4/projects/acme%2Fwidgets/merge_requests/42/commits";
    const DIFF: &str = "/api/v4/projects/acme%2Fwidgets/repository/commits/c3c3c3c3/diff";

    fn client(server: &MockServer) -> Client {
        let creds = Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
        Client::with_base(&creds, &format!("{}/api/v4/", server.uri())).unwrap()
    }

    async fn listed_commits() -> Vec<Commit> {
        let server = MockServer::start().await;
        paged::serve(&server, COMMITS, [include_str!("fixtures/commits_1.json"), include_str!("fixtures/commits_2.json")]).await;
        client(&server).commits(&key()).await.unwrap()
    }

    async fn commit_files() -> Vec<DiffFile> {
        let server = MockServer::start().await;
        paged::serve(&server, DIFF, [include_str!("fixtures/commit_diff_1.json"), include_str!("fixtures/commit_diff_2.json")]).await;
        client(&server).commit_diff(&key().project, &"c3c3c3c3".into()).await.unwrap()
    }

    #[tokio::test]
    async fn commits_follow_the_pages_and_come_back_oldest_first() {
        let shas: Vec<String> = listed_commits().await.iter().map(|commit| commit.sha.short().to_owned()).collect();
        assert_eq!(shas, ["a1a1a1a1", "b2b2b2b2", "c3c3c3c3"]);
    }

    #[tokio::test]
    async fn a_commit_reads_its_message_cut_in_title_and_description() {
        let message = listed_commits().await.remove(2).message;
        assert_eq!((message.title.as_str(), message.description.as_str()), ("fix: round half up", "Bankers did not agree."));
    }

    #[tokio::test]
    async fn a_commit_reads_the_author_git_holds_and_when_they_wrote_it() {
        let commit = listed_commits().await.remove(2);
        assert_eq!((commit.author.as_str(), commit.authored_at), ("Nina", "2026-09-22T08:00:00Z".parse().unwrap()));
    }

    #[tokio::test]
    async fn a_commit_names_its_first_parent_and_the_root_commit_none() {
        let parents: Vec<Option<String>> =
            listed_commits().await.iter().map(|commit| commit.parent.as_ref().map(|parent| parent.short().to_owned())).collect();
        assert_eq!(parents, [None, Some("a1a1a1a1".to_owned()), Some("b2b2b2b2".to_owned())]);
    }

    #[tokio::test]
    async fn a_commit_diff_follows_the_pages() {
        let paths: Vec<String> = commit_files().await.into_iter().map(|file| file.new_path).collect();
        assert_eq!(paths, ["src/pay/charge.rs", "src/pay/money.rs", "assets/logo.png", "Cargo.lock"]);
    }

    #[tokio::test]
    async fn a_commit_diff_keeps_a_hidden_character_as_a_marker() {
        let changed = commit_files().await.remove(0);
        assert_eq!(changed.diff, "@@ -12,2 +12,2 @@\n fn charge() {\n-    half_even()\n+    half_up()⟨U+202E⟩\n");
    }

    #[tokio::test]
    async fn a_commit_diff_reads_a_renamed_file_with_its_old_path() {
        let renamed = commit_files().await.remove(1);
        assert_eq!((renamed.change, renamed.old_path.as_str()), (FileKind::Renamed, "src/pay/amount.rs"));
    }

    #[tokio::test]
    async fn a_commit_diff_reads_a_binary_file_with_no_body() {
        let binary = commit_files().await.remove(2);
        assert_eq!((binary.change, binary.diff.as_str(), binary.too_large), (FileKind::Added, "", false));
    }

    #[tokio::test]
    async fn a_commit_diff_marks_the_file_too_large_to_send() {
        assert!(commit_files().await[3].too_large);
    }
}

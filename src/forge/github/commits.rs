//! The commits of a pull request, and the diff of one of them.
use super::Client;
use super::rest::{File, repo_path};
use crate::forge::{Commit, CommitMessage, DiffFile, MrKey, ProjectPath, Sha};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Deserialize;

/// One commit as `GET /repos/:owner/:repo/pulls/:number/commits` lists it.
#[derive(Deserialize)]
struct CommitWire {
    sha: Sha,
    #[serde(default)]
    parents: Vec<Parent>,
    commit: GitCommit,
}

#[derive(Deserialize)]
struct Parent {
    sha: Sha,
}

/// What git holds of the commit, whoever its author is on GitHub.
#[derive(Deserialize)]
struct GitCommit {
    message: String,
    author: GitAuthor,
}

#[derive(Deserialize)]
struct GitAuthor {
    name: String,
    date: DateTime<Utc>,
}

/// One page of `GET /repos/:owner/:repo/commits/:sha`: the commit again on every page, and the next files it changed.
#[derive(Deserialize)]
struct CommitPage {
    #[serde(default)]
    files: Vec<File>,
}

impl From<CommitWire> for Commit {
    fn from(wire: CommitWire) -> Self {
        let GitCommit { message, author } = wire.commit;
        Self {
            sha: wire.sha,
            parent: wire.parents.into_iter().next().map(|parent| parent.sha),
            message: CommitMessage::parse(&message),
            author: author.name,
            authored_at: author.date,
        }
    }
}

impl Client {
    /// GitHub lists the oldest commit first.
    pub(crate) async fn commits(&self, key: &MrKey) -> Result<Vec<Commit>> {
        let oldest_first: Vec<CommitWire> = self.http.get_all(&format!("{}/pulls/{}/commits", repo_path(&key.project), key.number)).await?;
        Ok(oldest_first.into_iter().map(Commit::from).collect())
    }

    /// The files of a pull request's own list, read the same way. GitHub pages them inside the commit and stops at 3000.
    pub(crate) async fn commit_diff(&self, project: &ProjectPath, sha: &Sha) -> Result<Vec<DiffFile>> {
        let pages: Vec<CommitPage> = self.http.get_pages_with_code(&format!("{}/commits/{sha}", repo_path(project)), "patch").await?;
        Ok(pages.into_iter().flat_map(|page| page.files).map(DiffFile::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::FileKind;
    use crate::forge::http::paged;
    use wiremock::MockServer;

    const COMMITS: &str = "/repos/acme/widgets/pulls/42/commits";
    const COMMIT: &str = "/repos/acme/widgets/commits/c3c3c3c3";

    fn client(server: &MockServer) -> Client {
        Client::with_base(&Credentials { host: "github.com".into(), token: "ghp_xxxx".into() }, &server.uri()).unwrap()
    }

    async fn listed_commits() -> Vec<Commit> {
        let server = MockServer::start().await;
        paged::serve(&server, COMMITS, [include_str!("fixtures/commits_1.json"), include_str!("fixtures/commits_2.json")]).await;
        client(&server).commits(&MrKey::new("acme/widgets", 42)).await.unwrap()
    }

    async fn commit_files() -> Vec<DiffFile> {
        let server = MockServer::start().await;
        paged::serve(&server, COMMIT, [include_str!("fixtures/commit_1.json"), include_str!("fixtures/commit_2.json")]).await;
        client(&server).commit_diff(&"acme/widgets".into(), &"c3c3c3c3".into()).await.unwrap()
    }

    #[tokio::test]
    async fn commits_follow_the_pages_in_the_order_they_were_made() {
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
    async fn a_commit_diff_follows_the_pages_of_files_inside_the_commit() {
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

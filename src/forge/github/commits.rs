//! The commits of a pull request.
#![cfg_attr(not(test), expect(dead_code, reason = "the commit pane, the next PR, is its first caller"))]
use super::Client;
use super::rest::repo_path;
use crate::forge::{Commit, CommitMessage, MrKey, Sha};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Deserialize;

/// One commit as `GET /repos/:owner/:repo/pulls/:number/commits` lists it.
#[derive(Deserialize)]
struct CommitWire {
    sha: Sha,
    commit: GitCommit,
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

impl From<CommitWire> for Commit {
    fn from(wire: CommitWire) -> Self {
        let GitCommit { message, author } = wire.commit;
        Self { sha: wire.sha, message: CommitMessage::parse(&message), author: author.name, authored_at: author.date }
    }
}

impl Client {
    /// GitHub lists the oldest commit first, and stops at 250 of them.
    pub(crate) async fn commits(&self, key: &MrKey) -> Result<Vec<Commit>> {
        let oldest_first: Vec<CommitWire> = self.http.get_all(&format!("{}/pulls/{}/commits", repo_path(&key.project), key.number)).await?;
        Ok(oldest_first.into_iter().map(Commit::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const COMMITS: &str = "/repos/acme/widgets/pulls/42/commits";

    fn client(server: &MockServer) -> Client {
        Client::with_base(&Credentials { host: "github.com".into(), token: "ghp_xxxx".into() }, &server.uri()).unwrap()
    }

    #[tokio::test]
    async fn commits_follow_the_pages_in_the_order_they_were_made_without_hidden_characters() {
        let server = MockServer::start().await;
        let next = format!("<{}{COMMITS}?per_page=100&page=2>; rel=\"next\"", server.uri());
        let page = |body: &str| ResponseTemplate::new(200).set_body_string(body);
        let second = page(include_str!("fixtures/commits_2.json"));
        let first = page(include_str!("fixtures/commits_1.json")).insert_header("link", next.as_str());
        Mock::given(method("GET")).and(path(COMMITS)).and(query_param("page", "2")).respond_with(second).mount(&server).await;
        Mock::given(method("GET")).and(path(COMMITS)).respond_with(first).mount(&server).await;
        let commits = client(&server).commits(&MrKey::new("acme/widgets", 42)).await.unwrap();
        let read: Vec<_> = commits.iter().map(|c| (c.sha.short(), c.message.title.as_str(), c.message.description.as_str())).collect();
        let clean = "Bankers did not agree.";
        assert_eq!(
            read,
            [
                ("a1a1a1a1", "feat: charge cards at checkout", ""),
                ("b2b2b2b2", "test: charge twice", ""),
                ("c3c3c3c3", "fix: round half up", clean)
            ]
        );
        assert_eq!((commits[2].author.as_str(), commits[2].authored_at), ("Nina", "2026-09-22T08:00:00Z".parse().unwrap()));
    }
}

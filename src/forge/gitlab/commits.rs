//! The commits of a merge request.
#![cfg_attr(not(test), expect(dead_code, reason = "the commit pane, the next PR, is its first caller"))]
use super::Client;
use super::rest::mr_path;
use crate::forge::{Commit, CommitMessage, MrKey, Sha};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Deserialize;

/// One commit as `GET /projects/:id/merge_requests/:iid/commits` lists it.
#[derive(Deserialize)]
struct CommitWire {
    id: Sha,
    message: String,
    author_name: String,
    authored_date: DateTime<Utc>,
}

impl From<CommitWire> for Commit {
    fn from(commit: CommitWire) -> Self {
        Self {
            sha: commit.id,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::gitlab::fixture::key;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const COMMITS: &str = "/api/v4/projects/acme%2Fwidgets/merge_requests/42/commits";

    fn client(server: &MockServer) -> Client {
        let creds = Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
        Client::with_base(&creds, &format!("{}/api/v4/", server.uri())).unwrap()
    }

    #[tokio::test]
    async fn commits_follow_the_pages_and_come_back_oldest_first_without_hidden_characters() {
        let server = MockServer::start().await;
        let next = format!("<{}{COMMITS}?per_page=100&page=2>; rel=\"next\"", server.uri());
        let page = |body: &str| ResponseTemplate::new(200).set_body_string(body);
        let second = page(include_str!("fixtures/commits_2.json"));
        let first = page(include_str!("fixtures/commits_1.json")).insert_header("link", next.as_str());
        Mock::given(method("GET")).and(path(COMMITS)).and(query_param("page", "2")).respond_with(second).mount(&server).await;
        Mock::given(method("GET")).and(path(COMMITS)).respond_with(first).mount(&server).await;
        let commits = client(&server).commits(&key()).await.unwrap();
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

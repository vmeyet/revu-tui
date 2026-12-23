//! What the forge holds of merged and closed MRs, asked of every host the queue asks.
use super::Homes;
use crate::forge::{Forge, FoundMr, Mr, MrKey, NotFound, ProjectPath, QueueMr, Where};
use crate::tui::app::{FinishedAnswer, FinishedAsk};
use anyhow::{Result, anyhow};
use futures_util::future::join_all;
use std::collections::HashSet;

/// What one host answered, and its name.
struct Answer {
    host: String,
    found: Result<Vec<FoundMr>>,
}

impl Homes {
    /// What `ask` finds, newest first, each MR once; a host that fails leaves what the others found.
    pub(in crate::tui) async fn find_finished(&self, ask: &FinishedAsk) -> FinishedAnswer {
        let answers = match ask {
            FinishedAsk::Titled { scope, words } => {
                join_all(self.forges_for(scope.as_ref()).map(|(host, forge)| titled(host, forge, scope.as_ref(), words))).await
            }
            FinishedAsk::Numbered(keys) => {
                let fetched = crate::ctx::fetch_each(&self.forge, &self.others, keys).await;
                keys.iter().zip(fetched).map(|(key, mr)| numbered(key, &self.forge, mr)).collect()
            }
        };
        let mut mrs = vec![];
        let mut failure = None;
        for Answer { host, found } in answers {
            match found {
                Ok(found) => mrs.extend(found),
                Err(error) => {
                    tracing::warn!("the search of merged and closed MRs on {host} failed: {error:#}");
                    failure = failure.or(Some(format!("{host}: {error}")));
                }
            }
        }
        mrs.sort_by_key(|found| std::cmp::Reverse(found.mr.updated_at));
        let mut seen = HashSet::new();
        mrs.retain(|found| seen.insert(found.mr.key()));
        FinishedAnswer { mrs, failure }
    }
}

/// The MR `key`, whatever its state; none when the forge does not have it.
fn numbered(key: &MrKey, forge: &Forge, mr: Result<Mr>) -> Answer {
    let found = match mr {
        Ok(mr) => Ok(vec![FoundMr { state: mr.state, mr: QueueMr::from_any_mr(&mr, key.host.clone()) }]),
        Err(error) if error.is::<NotFound>() => Ok(vec![]),
        Err(error) => Err(error),
    };
    Answer { host: forge.host().to_owned(), found }
}

async fn titled(host: Where, forge: &Forge, scope: Option<&ProjectPath>, words: &str) -> Answer {
    let on_host = |found: FoundMr| FoundMr { mr: QueueMr { host: host.clone(), ..found.mr }, ..found };
    let found = if forge.rate().is_scarce() {
        Err(anyhow!("few requests left"))
    } else {
        forge.finished_titled(scope, words).await.map(|found| found.into_iter().map(on_host).collect())
    };
    Answer { host: forge.host().to_owned(), found }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::MrState;
    use crate::forge::gitlab::fixture::{hit, key};
    use crate::tui::backend::test_support::{homes_on, mount_mr};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const LATER: &str = "2026-09-23T10:00:00Z";

    fn titled_in(scope: Option<&str>) -> FinishedAsk {
        FinishedAsk::Titled { scope: scope.map(ProjectPath::from), words: "count".into() }
    }

    /// A host whose every search finds `hits`.
    async fn answering(hits: Vec<serde_json::Value>) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json(hits)).mount(&server).await;
        server
    }

    /// `main`, and `other` logged in to as gl.acme.test.
    fn two_hosts(main: &MockServer, other: &MockServer, dir: &std::path::Path) -> Homes {
        let Homes { forge, cache, .. } = homes_on(other, &dir.join("other"));
        Homes { others: vec![crate::ctx::Home { host: "gl.acme.test".into(), forge, cache }], ..homes_on(main, &dir.join("main")) }
    }

    fn numbers(found: &FinishedAnswer) -> Vec<u64> {
        found.mrs.iter().map(|f| f.mr.number).collect()
    }

    #[tokio::test]
    async fn what_a_project_holds_comes_newest_first() {
        let mut later = hit("acme/widgets", 43, "closed");
        later["updated_at"] = LATER.into();
        let server = answering(vec![hit("acme/widgets", 42, "merged"), later]).await;
        let dir = tempfile::tempdir().unwrap();
        let found = homes_on(&server, dir.path()).find_finished(&titled_in(Some("acme/widgets"))).await;
        assert_eq!((numbers(&found), found.failure), (vec![43, 42], None));
    }

    #[tokio::test]
    async fn an_mr_on_several_of_my_lists_comes_once() {
        let (server, dir) = (answering(vec![hit("acme/widgets", 42, "merged")]).await, tempfile::tempdir().unwrap());
        let found = homes_on(&server, dir.path()).find_finished(&titled_in(None)).await;
        assert_eq!(numbers(&found), [42]);
    }

    #[tokio::test]
    async fn every_project_asks_the_other_hosts_and_each_mr_keeps_its_own() {
        let main = answering(vec![hit("acme/widgets", 42, "merged")]).await;
        let other = answering(vec![hit("acme/tools", 7, "merged")]).await;
        let dir = tempfile::tempdir().unwrap();
        let found = two_hosts(&main, &other, dir.path()).find_finished(&titled_in(None)).await;
        let hosts: Vec<(&Where, u64)> = found.mrs.iter().map(|f| (&f.mr.host, f.mr.number)).collect();
        assert_eq!(hosts, [(&Where::Main, 42), (&Where::Other("gl.acme.test".into()), 7)]);
    }

    #[tokio::test]
    async fn one_project_asks_its_own_host_only() {
        let (main, other) = (answering(vec![]).await, answering(vec![]).await);
        let dir = tempfile::tempdir().unwrap();
        two_hosts(&main, &other, dir.path()).find_finished(&titled_in(Some("acme/widgets"))).await;
        assert_eq!(other.received_requests().await.unwrap_or_default().len(), 0);
    }

    #[tokio::test]
    async fn a_host_that_fails_is_named_beside_what_the_others_found() {
        let (main, other) = (answering(vec![hit("acme/widgets", 42, "merged")]).await, MockServer::start().await);
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(403)).mount(&other).await;
        let dir = tempfile::tempdir().unwrap();
        let found = two_hosts(&main, &other, dir.path()).find_finished(&titled_in(None)).await;
        assert_eq!(numbers(&found), [42]);
        assert!(found.failure.is_some_and(|failure| failure.starts_with("127.0.0.1: ")));
    }

    #[tokio::test]
    async fn a_host_with_few_requests_left_is_not_asked_and_says_so() {
        let (main, other) = (answering(vec![]).await, MockServer::start().await);
        let nearly_spent = ResponseTemplate::new(200).insert_header("ratelimit-remaining", "5").set_body_json([0; 0]);
        Mock::given(method("GET")).respond_with(nearly_spent).mount(&other).await;
        let dir = tempfile::tempdir().unwrap();
        let homes = two_hosts(&main, &other, dir.path());
        homes.find_finished(&titled_in(None)).await;
        let asked = other.received_requests().await.unwrap_or_default().len();
        let found = homes.find_finished(&titled_in(None)).await;
        assert_eq!(found.failure.as_deref(), Some("127.0.0.1: few requests left"));
        assert_eq!(other.received_requests().await.unwrap_or_default().len(), asked);
    }

    #[tokio::test]
    async fn a_number_finds_its_mr_whatever_its_state() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        mount_mr(&server, LATER, [1, 1, 0, 0, 0]).await;
        let found = homes_on(&server, dir.path()).find_finished(&FinishedAsk::Numbered(vec![key()])).await;
        assert_eq!(found.mrs.iter().map(|f| (f.mr.key(), f.state)).collect::<Vec<_>>(), [(key(), MrState::Open)]);
    }

    #[tokio::test]
    async fn a_number_finds_a_merged_mr() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        let mr = serde_json::json!({
            "id": 1042, "iid": 42, "project_id": 7, "title": "Count the widgets", "state": "merged", "draft": false,
            "author": {"id": 5, "username": "omar", "name": "Omar"}, "source_branch": "feat/count", "target_branch": "main",
            "web_url": "https://gitlab.com/acme/widgets/-/merge_requests/42", "updated_at": LATER, "sha": "bbbb", "diff_refs": {"base_sha": "aaaa", "head_sha": "bbbb", "start_sha": "aaaa"}
        });
        Mock::given(path("/api/v4/projects/acme%2Fwidgets/merge_requests/42"))
            .respond_with(ResponseTemplate::new(200).set_body_json(mr))
            .with_priority(1)
            .mount(&server)
            .await;
        mount_mr(&server, LATER, [0, 1, 0, 0, 0]).await;
        let found = homes_on(&server, dir.path()).find_finished(&FinishedAsk::Numbered(vec![key()])).await;
        assert_eq!(found.mrs.iter().map(|f| (f.mr.key(), f.state)).collect::<Vec<_>>(), [(key(), MrState::Merged)]);
    }

    #[tokio::test]
    async fn a_number_the_forge_refuses_to_look_up_is_a_failure() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(401)).mount(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let found = homes_on(&server, dir.path()).find_finished(&FinishedAsk::Numbered(vec![key()])).await;
        assert!(found.mrs.is_empty() && found.failure.is_some());
    }

    #[tokio::test]
    async fn a_number_the_forge_does_not_have_finds_nothing_and_is_no_failure() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        let found = homes_on(&server, dir.path()).find_finished(&FinishedAsk::Numbered(vec![key()])).await;
        assert_eq!(found, FinishedAnswer::default());
    }
}

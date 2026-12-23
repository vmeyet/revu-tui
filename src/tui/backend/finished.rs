//! What the forge holds of merged and closed MRs.
use super::Homes;
use crate::tui::app::{FinishedAnswer, FinishedAsk};

impl Homes {
    /// What `ask` finds, newest first, or why the forge did not say.
    pub(in crate::tui) async fn find_finished(&self, ask: &FinishedAsk) -> FinishedAnswer {
        match self.forge.finished_titled(&ask.project, &ask.words).await {
            Ok(mut mrs) => {
                mrs.sort_by_key(|found| std::cmp::Reverse(found.mr.updated_at));
                FinishedAnswer { mrs, failure: None }
            }
            Err(error) => {
                let host = self.forge.host();
                tracing::warn!("the search of merged and closed MRs on {host} failed: {error:#}");
                FinishedAnswer { mrs: vec![], failure: Some(format!("{host}: {error}")) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::gitlab::fixture::hit;
    use crate::tui::backend::test_support::homes_on;
    use wiremock::matchers::{method, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const LATER: &str = "2026-09-23T10:00:00Z";

    fn ask() -> FinishedAsk {
        FinishedAsk { project: "acme/widgets".into(), words: "count".into() }
    }

    #[tokio::test]
    async fn what_a_project_holds_comes_newest_first() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        let mut later = hit("acme/widgets", 43, "closed");
        later["updated_at"] = LATER.into();
        for (state, mr) in [("merged", hit("acme/widgets", 42, "merged")), ("closed", later)] {
            let found = ResponseTemplate::new(200).set_body_json([mr]);
            Mock::given(method("GET")).and(query_param("state", state)).respond_with(found).mount(&server).await;
        }
        let found = homes_on(&server, dir.path()).find_finished(&ask()).await;
        let numbers: Vec<u64> = found.mrs.iter().map(|f| f.mr.number).collect();
        assert_eq!((numbers, found.failure), (vec![43, 42], None));
    }

    #[tokio::test]
    async fn a_failure_names_the_host() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(403)).mount(&server).await;
        let found = homes_on(&server, dir.path()).find_finished(&ask()).await;
        assert!(found.failure.is_some_and(|failure| failure.starts_with("127.0.0.1: ")));
    }
}

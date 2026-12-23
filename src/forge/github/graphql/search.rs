//! Merged and closed PRs, searched by their title.
use super::queue::{PR_FIELDS, pull_requests};
use crate::forge::github::Client;
use crate::forge::github::wire::{Nodes, QueuePr, pr_state};
use crate::forge::queue::MOST_FOUND;
use crate::forge::{FoundMr, ProjectPath, QueueMr};
use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct FinishedData {
    finished: Nodes<Value>,
}

#[derive(Deserialize)]
struct FinishedPr {
    state: String,
    #[serde(flatten)]
    pr: QueuePr,
}

impl From<FinishedPr> for FoundMr {
    fn from(found: FinishedPr) -> Self {
        FoundMr { state: pr_state(&found.state), mr: QueueMr::from(found.pr) }
    }
}

/// What a quoted word cannot hold, and what stands between two.
const NO_WORD: [char; 3] = ['"', '\\', ' '];

/// The search for `words` in titles: `project`'s PRs, or with none those I took part in.
/// Every word is quoted, so `repo:` or `-label:` typed by the reader is text to find and never widens the search.
fn title_search(project: Option<&ProjectPath>, words: &str) -> String {
    let scope = project.map_or_else(|| "involves:@me".to_owned(), |project| format!("repo:{project}"));
    let plain = words.replace(NO_WORD, " ");
    let quoted: Vec<String> = plain.split_whitespace().map(|word| format!("\"{word}\"")).collect();
    format!("is:pr is:closed in:title sort:updated-desc {scope} {}", quoted.join(" "))
}

impl Client {
    /// The merged and closed PRs of `project` whose title holds `words`; with none, those I took part in anywhere.
    pub(crate) async fn finished_titled(&self, project: Option<&ProjectPath>, words: &str) -> Result<Vec<FoundMr>> {
        if words.chars().all(|c| NO_WORD.contains(&c)) {
            return Ok(vec![]);
        }
        let query = format!(
            "query Finished($search: String!) {{ finished: search(type: ISSUE, first: {MOST_FOUND}, query: $search) \
             {{ nodes {{ ...pr ... on PullRequest {{ state }} }} }} }}{PR_FIELDS}"
        );
        let data: FinishedData = self.graphql(&query, json!({"search": title_search(project, words)})).await?;
        Ok(pull_requests::<FinishedPr>(data.finished)?.into_iter().map(FoundMr::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::client;
    use super::*;
    use crate::forge::MrState;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn a_project_is_searched_by_title_newest_first() {
        assert_eq!(
            title_search(Some(&"acme/widgets".into()), "count widgets"),
            r#"is:pr is:closed in:title sort:updated-desc repo:acme/widgets "count" "widgets""#
        );
    }

    #[test]
    fn every_project_is_searched_among_the_prs_i_took_part_in() {
        assert_eq!(title_search(None, "count"), r#"is:pr is:closed in:title sort:updated-desc involves:@me "count""#);
    }

    #[test]
    fn a_search_term_typed_by_the_reader_is_text_to_find() {
        assert!(
            title_search(None, r#"repo:other/thing -author:nina a" is:open \"#)
                .ends_with(r#""repo:other/thing" "-author:nina" "a" "is:open""#)
        );
    }

    #[tokio::test]
    async fn a_text_without_a_word_asks_nothing() {
        let server = MockServer::start().await;
        assert_eq!(client(&server).finished_titled(None, r"\\\ \").await.unwrap(), []);
        assert_eq!(server.received_requests().await.unwrap_or_default().len(), 0);
    }

    #[tokio::test]
    async fn a_merged_and_a_closed_pr_come_back_each_with_its_state() {
        let server = MockServer::start().await;
        let queue: Value = serde_json::from_str(include_str!("../fixtures/queue.json")).unwrap();
        let pr = |number: u64, state: &str| {
            let mut node = queue["data"]["authored"]["nodes"][0].clone();
            node["number"] = number.into();
            node["state"] = state.into();
            node
        };
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_partial_json(json!({"variables": {"search": title_search(None, "count")}})))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"data": {"finished": {"nodes": [pr(42, "MERGED"), Value::Null, pr(43, "CLOSED")]}}})),
            )
            .mount(&server)
            .await;
        let found = client(&server).finished_titled(None, "count").await.unwrap();
        let read: Vec<(u64, MrState)> = found.iter().map(|f| (f.mr.number, f.state)).collect();
        assert_eq!(read, [(42, MrState::Merged), (43, MrState::Closed)]);
    }
}

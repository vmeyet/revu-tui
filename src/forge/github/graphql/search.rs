//! Merged and closed PRs, searched by their title, and PRs of any state by their numbers.
use super::queue::{PR_FIELDS, pull_requests};
use crate::forge::github::wire::{Answer, Nodes, QueuePr, pr_state};
use crate::forge::github::{Client, owner_and_name};
use crate::forge::queue::MOST_FOUND;
use crate::forge::{FoundMr, ProjectPath, QueueMr};
use anyhow::{Context as _, Result};
use futures_util::future::try_join_all;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct FinishedData {
    finished: Nodes<Value>,
}

/// Each PR by its alias; `None` where GitHub has none of that number.
#[derive(Deserialize)]
struct NumberedData {
    repository: Option<BTreeMap<String, Option<FinishedPr>>>,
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

/// The PRs I took part in, in any project: `involves` leaves out those I only approved.
const MINE: [&str; 2] = ["involves:@me", "reviewed-by:@me"];

/// The search for `words` in titles, among the PRs of `scope`, a term of GitHub's search.
/// Every word is quoted, so `repo:` or `-label:` typed by the reader is text to find and never widens the search.
fn title_search(scope: &str, words: &str) -> String {
    let plain = words.replace(['"', '\\'], " ");
    let quoted: Vec<String> = plain.split_whitespace().map(|word| format!("\"{word}\"")).collect();
    format!("is:pr is:closed in:title sort:updated-desc {scope} {}", quoted.join(" "))
}

/// How many PRs are read by number in one query.
const MOST_NUMBERED: usize = 50;

impl Client {
    /// The merged and closed PRs of `project` whose title holds `words`; with none, those I took part in anywhere.
    /// One I both commented on and approved comes twice.
    pub(crate) async fn finished_titled(&self, project: Option<&ProjectPath>, words: &str) -> Result<Vec<FoundMr>> {
        if !words.contains(char::is_alphanumeric) {
            return Ok(vec![]);
        }
        let query = format!(
            "query Finished($search: String!) {{ finished: search(type: ISSUE, first: {MOST_FOUND}, query: $search) \
             {{ nodes {{ ...pr ... on PullRequest {{ state }} }} }} }}{PR_FIELDS}"
        );
        let scopes = project.map_or_else(|| MINE.map(str::to_owned).to_vec(), |project| vec![format!("repo:{project}")]);
        let asks = scopes.iter().map(|scope| self.graphql::<FinishedData>(&query, json!({"search": title_search(scope, words)})));
        let answers = try_join_all(asks).await?.into_iter().map(|data| pull_requests::<FinishedPr>(data.finished));
        Ok(answers.collect::<Result<Vec<_>>>()?.into_iter().flatten().map(FoundMr::from).collect())
    }

    /// The PRs `numbers` of `project`, whatever their state: one query per `MOST_NUMBERED`, each PR an alias.
    pub(crate) async fn numbered(&self, project: &ProjectPath, numbers: &[u64]) -> Result<Vec<FoundMr>> {
        let (owner, name) = owner_and_name(project)?;
        let asks = numbers.chunks(MOST_NUMBERED).map(|chunk| async move {
            let prs: String = chunk.iter().map(|n| format!(" p{n}: pullRequest(number: {n}) {{ ...pr state }}")).collect();
            let query = format!(
                "query Numbered($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{{prs} }} }}{PR_FIELDS}"
            );
            let body = json!({"query": query, "variables": {"owner": owner, "name": name}});
            self.http.post_json::<Answer<NumberedData>>(self.graphql, &body).await?.into_answered_data()
        });
        let repositories =
            try_join_all(asks).await?.into_iter().map(|data| data.repository.context("GitHub does not show this repository"));
        let prs = repositories.collect::<Result<Vec<_>>>()?.into_iter().flat_map(BTreeMap::into_values).flatten();
        Ok(prs.map(FoundMr::from).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::client;
    use super::*;
    use crate::forge::MrState;
    use wiremock::matchers::{body_partial_json, body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn pr(number: u64, state: &str) -> Value {
        let mut queue: Value = serde_json::from_str(include_str!("../fixtures/queue.json")).unwrap();
        let mut node = queue["data"]["authored"]["nodes"][0].take();
        node["number"] = number.into();
        node["state"] = state.into();
        node
    }

    fn answer(nodes: &[Value]) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(json!({"data": {"finished": {"nodes": nodes}}}))
    }

    #[test]
    fn a_project_is_searched_by_title_newest_first() {
        assert_eq!(
            title_search("repo:acme/widgets", "count widgets"),
            r#"is:pr is:closed in:title sort:updated-desc repo:acme/widgets "count" "widgets""#
        );
    }

    #[tokio::test]
    async fn every_project_is_searched_among_the_prs_i_took_part_in_or_approved() {
        let server = MockServer::start().await;
        for (scope, number) in [("involves:@me", 42), ("reviewed-by:@me", 43)] {
            Mock::given(method("POST"))
                .and(body_partial_json(json!({"variables": {"search": title_search(scope, "count")}})))
                .respond_with(answer(&[pr(number, "MERGED")]))
                .mount(&server)
                .await;
        }
        let found = client(&server).finished_titled(None, "count").await.unwrap();
        assert_eq!(found.iter().map(|f| f.mr.number).collect::<Vec<_>>(), [42, 43]);
    }

    #[test]
    fn a_search_term_typed_by_the_reader_is_text_to_find() {
        assert!(
            title_search("involves:@me", r#"repo:other/thing -author:nina a" is:open \"#)
                .ends_with(r#""repo:other/thing" "-author:nina" "a" "is:open""#)
        );
    }

    #[tokio::test]
    async fn a_text_without_a_word_asks_nothing() {
        let server = MockServer::start().await;
        assert_eq!(client(&server).finished_titled(None, r"--- \\").await.unwrap(), []);
        assert_eq!(server.received_requests().await.unwrap_or_default().len(), 0);
    }

    #[tokio::test]
    async fn prs_are_read_by_their_numbers_in_one_query_and_one_github_has_not_is_left_out() {
        let server = MockServer::start().await;
        let repository = json!({"p42": pr(42, "MERGED"), "p43": pr(43, "OPEN"), "p44": null});
        let answer = json!({"data": {"repository": repository}, "errors": [{"type": "NOT_FOUND", "message": "no PR 44"}]});
        Mock::given(method("POST"))
            .and(body_string_contains("p44: pullRequest(number: 44)"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .expect(1)
            .mount(&server)
            .await;
        let found = client(&server).numbered(&"acme/widgets".into(), &[42, 43, 44]).await.unwrap();
        let read: Vec<(u64, MrState)> = found.iter().map(|f| (f.mr.number, f.state)).collect();
        assert_eq!(read, [(42, MrState::Merged), (43, MrState::Open)]);
    }

    #[tokio::test]
    async fn a_merged_and_a_closed_pr_come_back_each_with_its_state() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_partial_json(json!({"variables": {"search": title_search("repo:acme/widgets", "count")}})))
            .respond_with(answer(&[pr(42, "MERGED"), Value::Null, pr(43, "CLOSED")]))
            .mount(&server)
            .await;
        let found = client(&server).finished_titled(Some(&"acme/widgets".into()), "count").await.unwrap();
        let read: Vec<(u64, MrState)> = found.iter().map(|f| (f.mr.number, f.state)).collect();
        assert_eq!(read, [(42, MrState::Merged), (43, MrState::Closed)]);
    }
}

//! The issues a PR closes.
use crate::forge::github::wire::{Answer, Repository};
use crate::forge::github::{Client, owner_and_name};
use crate::forge::{ClosingIssues, Issue, MrKey};
use anyhow::Result;
use serde::Deserialize;
use serde_json::json;

const CLOSING_ISSUES: &str = r"
query ClosingIssues($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      closingIssuesReferences(first: 10) { nodes { number title body repository { nameWithOwner } } }
    }
  }
}";

#[derive(Deserialize)]
struct Data {
    repository: Option<IssuesRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IssuesRepository {
    pull_request: Option<PullRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequest {
    closing_issues_references: Option<References>,
}

/// GitHub puts null in place of what the token may not read, at any level, and says why in `errors`.
#[derive(Deserialize)]
struct References {
    nodes: Option<Vec<Option<IssueWire>>>,
}

#[derive(Deserialize)]
struct IssueWire {
    number: u64,
    title: String,
    #[serde(default)]
    body: String,
    repository: Repository,
}

impl Client {
    /// Those of the PR's own repository: another one may be private, and what a review says of an issue lands on the PR.
    /// Within one repository, whoever reads its PRs reads its issues: GitHub has no confidential or members-only issue.
    pub(crate) async fn closing_issues(&self, key: &MrKey) -> Result<ClosingIssues> {
        let (owner, name) = owner_and_name(&key.project)?;
        let body = json!({"query": CLOSING_ISSUES, "variables": {"owner": owner, "name": name, "number": key.number}});
        let answer: Answer<Data> = self.http.post_json(self.graphql, &body).await?;
        let pr = answer.into_answered_data()?.repository.and_then(|repository| repository.pull_request);
        let Some(nodes) = pr.and_then(|pr| pr.closing_issues_references).and_then(|references| references.nodes) else {
            return Ok(ClosingIssues { readable: vec![], some_unread: true });
        };
        let some_unread = nodes.iter().any(Option::is_none);
        let is_ours = |issue: &IssueWire| issue.repository.name_with_owner.as_str().eq_ignore_ascii_case(key.project.as_str());
        let read = |issue: IssueWire| Issue {
            reference: format!("{}#{}", key.project, issue.number),
            title: issue.title,
            description: issue.body,
        };
        Ok(ClosingIssues { readable: nodes.into_iter().flatten().filter(is_ours).map(read).collect(), some_unread })
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{client, key};
    use super::*;
    use serde_json::Value;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// What revu reads when GitHub answers `pull_request`, with `errors` beside it.
    async fn closed_by_the_pr(pull_request: Value, errors: Value) -> ClosingIssues {
        let server = MockServer::start().await;
        let answer = json!({"data": {"repository": {"pullRequest": pull_request}}, "errors": errors});
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("closingIssuesReferences"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&server)
            .await;
        client(&server).closing_issues(&key()).await.unwrap()
    }

    fn forbidden() -> Value {
        json!([{"type": "FORBIDDEN", "message": "Resource not accessible by personal access token"}])
    }

    #[tokio::test]
    async fn an_issue_of_the_repository_is_read_clean_and_one_of_another_is_left_out() {
        let nodes = json!([
            {"number": 7, "title": "Refund a payment", "body": "Try 3 times.\u{202e}", "repository": {"nameWithOwner": "acme/widgets"}},
            {"number": 3, "title": "Maybe private", "body": "", "repository": {"nameWithOwner": "acme/shop"}},
        ]);
        let read = closed_by_the_pr(json!({"closingIssuesReferences": {"nodes": nodes}}), Value::Null).await;
        let wanted = Issue { reference: "acme/widgets#7".into(), title: "Refund a payment".into(), description: "Try 3 times.".into() };
        assert_eq!(read, ClosingIssues { readable: vec![wanted], some_unread: false });
    }

    #[tokio::test]
    async fn an_issue_the_token_may_not_read_leaves_the_others_and_is_told() {
        let nodes = json!([null, {"number": 7, "title": "Refund a payment", "body": "", "repository": {"nameWithOwner": "acme/widgets"}}]);
        let read = closed_by_the_pr(json!({"closingIssuesReferences": {"nodes": nodes}}), forbidden()).await;
        assert_eq!(read.readable.iter().map(|issue| issue.reference.as_str()).collect::<Vec<_>>(), ["acme/widgets#7"]);
        assert!(read.some_unread);
    }

    #[tokio::test]
    async fn a_null_in_place_of_the_whole_list_is_told_too() {
        for unread in [json!({"closingIssuesReferences": null}), json!({"closingIssuesReferences": {"nodes": null}}), Value::Null] {
            let read = closed_by_the_pr(unread.clone(), forbidden()).await;
            assert_eq!(read, ClosingIssues { readable: vec![], some_unread: true }, "{unread}");
        }
    }
}

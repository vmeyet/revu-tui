//! The issues a PR closes.
use crate::forge::github::wire::{Nodes, Repository};
use crate::forge::github::{Client, owner_and_name};
use crate::forge::{Issue, MrKey};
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
    closing_issues_references: Nodes<IssueWire>,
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
    pub(crate) async fn closing_issues(&self, key: &MrKey) -> Result<Vec<Issue>> {
        let (owner, name) = owner_and_name(&key.project)?;
        let data: Data = self.graphql(CLOSING_ISSUES, json!({"owner": owner, "name": name, "number": key.number})).await?;
        let issues = data.repository.and_then(|repository| repository.pull_request).map(|pr| pr.closing_issues_references.nodes);
        let is_ours = |issue: &IssueWire| issue.repository.name_with_owner.as_str().eq_ignore_ascii_case(key.project.as_str());
        let read = |issue: IssueWire| Issue {
            reference: format!("{}#{}", key.project, issue.number),
            title: issue.title,
            description: issue.body,
        };
        Ok(issues.unwrap_or_default().into_iter().filter(is_ours).map(read).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::{client, key};
    use super::*;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn an_issue_of_the_repository_is_read_clean_and_one_of_another_is_left_out() {
        let server = MockServer::start().await;
        let nodes = json!([
            {"number": 7, "title": "Refund a payment", "body": "Try 3 times.\u{202e}", "repository": {"nameWithOwner": "acme/widgets"}},
            {"number": 3, "title": "Maybe private", "body": "", "repository": {"nameWithOwner": "acme/shop"}},
        ]);
        let answer = json!({"data": {"repository": {"pullRequest": {"closingIssuesReferences": {"nodes": nodes}}}}});
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("closingIssuesReferences"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&server)
            .await;
        let read = client(&server).closing_issues(&key()).await.unwrap();
        let wanted = Issue { reference: "acme/widgets#7".into(), title: "Refund a payment".into(), description: "Try 3 times.".into() };
        assert_eq!(read, [wanted]);
    }
}

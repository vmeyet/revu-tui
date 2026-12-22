//! The issues a merge request closes.
use super::Client;
use super::rest::mr_path;
use crate::forge::{Issue, MrKey, ProjectPath};
use anyhow::Result;
use serde::Deserialize;

/// One issue as `GET /projects/:id/merge_requests/:iid/closes_issues` lists it. One of an outside tracker (Jira) has
/// no `iid` and no description: GitLab knows its key alone.
#[derive(Default, Deserialize)]
#[serde(default)]
struct IssueWire {
    iid: Option<u64>,
    title: String,
    description: Option<String>,
    confidential: bool,
    web_url: String,
}

impl IssueWire {
    /// None for a confidential one, one of another project and one of an outside tracker: what a review says of it lands
    /// on the MR, which other people read.
    fn into_issue_of(self, project: &ProjectPath) -> Option<Issue> {
        let is_shared = !self.confidential && project_of(&self.web_url)?.eq_ignore_ascii_case(project.as_str());
        let number = self.iid.filter(|_| is_shared)?;
        Some(Issue { reference: format!("{project}#{number}"), title: self.title, description: self.description.unwrap_or_default() })
    }
}

/// `acme/widgets` in `https://gitlab.com/acme/widgets/-/issues/7`.
fn project_of(web_url: &str) -> Option<&str> {
    let (project_url, _) = web_url.split_once("/-/")?;
    project_url.splitn(4, '/').nth(3)
}

impl Client {
    pub(crate) async fn closing_issues(&self, key: &MrKey) -> Result<Vec<Issue>> {
        let issues: Vec<IssueWire> = self.http.get_all(&format!("{}/closes_issues", mr_path(key))).await?;
        Ok(issues.into_iter().filter_map(|issue| issue.into_issue_of(&key.project)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::gitlab::fixture::key;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn closed_by_the_mr(issues: serde_json::Value) -> Vec<Issue> {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/projects/acme%2Fwidgets/merge_requests/42/closes_issues"))
            .respond_with(ResponseTemplate::new(200).set_body_json(issues))
            .mount(&server)
            .await;
        let creds = Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
        let client = Client::with_base(&creds, &format!("{}/api/v4/", server.uri())).unwrap();
        client.closing_issues(&key()).await.unwrap()
    }

    #[tokio::test]
    async fn an_issue_reads_with_its_project_and_its_hidden_characters_gone() {
        let issues = closed_by_the_mr(json!([
            {"id": 900, "iid": 7, "title": "Refund a payment", "description": "Try 3 times.\u{202e}", "confidential": false,
             "web_url": "https://gitlab.com/acme/widgets/-/issues/7"},
            {"id": 901, "iid": 8, "title": "No words", "description": null, "web_url": "https://gitlab.com/acme/widgets/-/work_items/8"},
        ]))
        .await;
        let read: Vec<[&str; 3]> = issues.iter().map(|issue| [&*issue.reference, &*issue.title, &*issue.description]).collect();
        assert_eq!(read, [["acme/widgets#7", "Refund a payment", "Try 3 times."], ["acme/widgets#8", "No words", ""]]);
    }

    #[tokio::test]
    async fn an_issue_the_readers_of_the_mr_may_not_see_is_left_out() {
        let issues = closed_by_the_mr(json!([
            {"id": 902, "iid": 9, "title": "Confidential", "confidential": true, "web_url": "https://gitlab.com/acme/widgets/-/issues/9"},
            {"id": 903, "iid": 3, "title": "Another project", "web_url": "https://gitlab.com/other/acme/widgets/-/issues/3"},
            {"id": "PAY-123", "title": "Outside tracker"},
        ]))
        .await;
        assert_eq!(issues, []);
    }
}

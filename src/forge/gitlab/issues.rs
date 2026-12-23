//! The issues a merge request closes.
use super::Client;
use super::rest::{mr_path, project_path};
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
    confidential: Option<bool>,
    web_url: String,
}

impl IssueWire {
    /// None unless GitLab says it is not confidential, and none for one of another project or of an outside tracker: what a
    /// review says of it lands on the MR, which other people read.
    fn into_issue_of(self, project: &ProjectPath) -> Option<Issue> {
        let is_shared = self.confidential == Some(false) && project_of(&self.web_url)?.eq_ignore_ascii_case(project.as_str());
        let number = self.iid.filter(|_| is_shared)?;
        Some(Issue { reference: format!("{project}#{number}"), title: self.title, description: self.description.unwrap_or_default() })
    }
}

/// Who may see a project, and its issues and MRs within it. GitLab lets a public project keep its issues to its members.
#[derive(Deserialize)]
struct Audience {
    visibility: Option<Visibility>,
    issues_access_level: Option<Access>,
    merge_requests_access_level: Option<Access>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Visibility {
    Private,
    #[serde(other)]
    Wider,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Access {
    /// Whoever sees the project.
    Enabled,
    /// The project's members.
    Private,
    #[serde(other)]
    Other,
}

impl Audience {
    /// Whether everyone who reads an MR reads the issues too; no when GitLab leaves a field out. Only members see a
    /// private project, so there both levels mean the same people.
    fn mr_readers_see_issues(&self) -> bool {
        let (Some(visibility), Some(issues), Some(mrs)) = (&self.visibility, &self.issues_access_level, &self.merge_requests_access_level)
        else {
            return false;
        };
        match (issues, mrs) {
            (Access::Enabled, Access::Enabled | Access::Private) | (Access::Private, Access::Private) => true,
            (Access::Private, Access::Enabled) => matches!(visibility, Visibility::Private),
            _ => false,
        }
    }
}

/// `acme/widgets` in `https://gitlab.com/acme/widgets/-/issues/7`.
fn project_of(web_url: &str) -> Option<&str> {
    let (project_url, _) = web_url.split_once("/-/")?;
    project_url.splitn(4, '/').nth(3)
}

impl Client {
    /// Those every reader of the MR may see: GitLab lists the ones the token sees, and what a review says of an issue
    /// lands on the MR.
    pub(crate) async fn closing_issues(&self, key: &MrKey) -> Result<Vec<Issue>> {
        let issues: Vec<IssueWire> = self.http.get_all(&format!("{}/closes_issues", mr_path(key))).await?;
        let shared: Vec<Issue> = issues.into_iter().filter_map(|issue| issue.into_issue_of(&key.project)).collect();
        if shared.is_empty() {
            return Ok(shared);
        }
        let audience: Audience = self.http.get(&project_path(&key.project)).await?;
        Ok(if audience.mr_readers_see_issues() { shared } else { vec![] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::gitlab::fixture::key;
    use serde_json::{Value, json};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn closed_by_the_mr(issues: Value) -> Vec<Issue> {
        closed_in(json!({"visibility": "public", "issues_access_level": "enabled", "merge_requests_access_level": "enabled"}), issues).await
    }

    /// The same in a project GitLab answers as `project`.
    async fn closed_in(project: Value, issues: Value) -> Vec<Issue> {
        closing_issues(ResponseTemplate::new(200).set_body_json(project), issues).await.unwrap()
    }

    async fn closing_issues(project: ResponseTemplate, issues: Value) -> Result<Vec<Issue>> {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/projects/acme%2Fwidgets/merge_requests/42/closes_issues"))
            .respond_with(ResponseTemplate::new(200).set_body_json(issues))
            .mount(&server)
            .await;
        Mock::given(method("GET")).and(path("/api/v4/projects/acme%2Fwidgets")).respond_with(project).mount(&server).await;
        let creds = Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
        let client = Client::with_base(&creds, &format!("{}/api/v4/", server.uri())).unwrap();
        client.closing_issues(&key()).await
    }

    fn one_issue() -> Value {
        json!([{"iid": 7, "title": "Refund a payment", "confidential": false, "web_url": "https://gitlab.com/acme/widgets/-/issues/7"}])
    }

    #[tokio::test]
    async fn an_issue_reads_with_its_project_and_its_hidden_characters_gone() {
        let issues = closed_by_the_mr(json!([
            {"id": 900, "iid": 7, "title": "Refund a payment", "description": "Try 3 times.\u{202e}", "confidential": false,
             "web_url": "https://gitlab.com/acme/widgets/-/issues/7"},
            {"id": 901, "iid": 8, "title": "No words", "description": null, "confidential": false,
             "web_url": "https://gitlab.com/acme/widgets/-/work_items/8"},
        ]))
        .await;
        let read: Vec<[&str; 3]> = issues.iter().map(|issue| [&*issue.reference, &*issue.title, &*issue.description]).collect();
        assert_eq!(read, [["acme/widgets#7", "Refund a payment", "Try 3 times."], ["acme/widgets#8", "No words", ""]]);
    }

    #[tokio::test]
    async fn an_issue_the_readers_of_the_mr_may_not_see_is_left_out() {
        let issues = closed_by_the_mr(json!([
            {"id": 902, "iid": 9, "title": "Confidential", "confidential": true, "web_url": "https://gitlab.com/acme/widgets/-/issues/9"},
            {"id": 904, "iid": 10, "title": "Not said", "web_url": "https://gitlab.com/acme/widgets/-/issues/10"},
            {"id": 903, "iid": 3, "title": "Another project", "confidential": false, "web_url": "https://gitlab.com/other/acme/widgets/-/issues/3"},
            {"id": "PAY-123", "title": "Outside tracker"},
        ]))
        .await;
        assert_eq!(issues, []);
    }

    #[tokio::test]
    async fn issues_are_read_only_when_whoever_reads_the_mr_may_read_them() {
        for (visibility, issues, mrs, is_read) in [
            ("public", "enabled", "enabled", true),
            ("public", "enabled", "private", true),
            ("public", "private", "private", true),
            ("public", "private", "enabled", false),
            ("internal", "enabled", "enabled", true),
            ("internal", "private", "enabled", false),
            ("private", "enabled", "enabled", true),
            ("private", "private", "enabled", true),
            ("private", "private", "private", true),
            ("public", "a new level", "private", false),
        ] {
            let project = json!({"visibility": visibility, "issues_access_level": issues, "merge_requests_access_level": mrs});
            assert_eq!(!closed_in(project, one_issue()).await.is_empty(), is_read, "{visibility}, issues {issues}, MRs {mrs}");
        }
    }

    #[tokio::test]
    async fn a_project_that_cannot_be_read_fails_and_gives_no_issue() {
        assert!(closing_issues(ResponseTemplate::new(403), one_issue()).await.is_err());
    }

    #[tokio::test]
    async fn a_project_that_does_not_say_who_sees_it_gives_no_issue() {
        for missing in ["visibility", "issues_access_level", "merge_requests_access_level"] {
            let mut project = json!({"visibility": "private", "issues_access_level": "enabled", "merge_requests_access_level": "enabled"});
            project.as_object_mut().unwrap().remove(missing);
            assert_eq!(closed_in(project, one_issue()).await, [], "{missing}");
        }
    }
}

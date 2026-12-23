//! Merged and closed MRs, searched by their title.
use super::Client;
use super::rest::project_path;
use super::todo::ListedMr;
use super::wire::mr_state;
use crate::forge::http::encode_segment;
use crate::forge::queue::MOST_FOUND;
use crate::forge::{FoundMr, ProjectPath};
use anyhow::{Context, Result};
use futures_util::future::try_join_all;
use serde::Deserialize;

/// The lists every project's search reads: gitlab.com gives up on a title search over all of them.
const MY_LISTS: [&str; 3] = ["created_by_me", "assigned_to_me", "reviews_for_me"];

#[derive(Deserialize)]
struct Hit {
    references: References,
    #[serde(flatten)]
    mr: ListedMr,
}

#[derive(Deserialize)]
struct References {
    /// `acme/widgets!42`.
    full: String,
}

impl Hit {
    fn into_found(self) -> Result<FoundMr> {
        let path = self.references.full.rsplit_once('!').and_then(|(path, _)| ProjectPath::parse(path));
        let project = path.with_context(|| format!("`{}` names no MR", self.references.full))?;
        Ok(FoundMr { state: mr_state(&self.mr.state), mr: self.mr.into_queue_mr(project) })
    }
}

impl Client {
    /// The merged and closed MRs of `project` whose title holds `words`; with none, those of my lists in every project.
    /// An MR on two of my lists comes twice.
    pub(crate) async fn finished_titled(&self, project: Option<&ProjectPath>, words: &str) -> Result<Vec<FoundMr>> {
        let lists = match project {
            Some(project) => vec![format!("{}/merge_requests?", project_path(project))],
            None => MY_LISTS.iter().map(|scope| format!("merge_requests?scope={scope}&")).collect(),
        };
        let search = format!("search={}&in=title&order_by=updated_at&sort=desc&per_page={MOST_FOUND}", encode_segment(words));
        let paths = lists.iter().flat_map(|list| ["merged", "closed"].map(|state| format!("{list}state={state}&{search}")));
        let asks = paths.map(|path| async move { self.http.get::<Vec<Hit>>(&path).await });
        try_join_all(asks).await?.into_iter().flatten().map(Hit::into_found).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::MrState;
    use crate::forge::gitlab::fixture::hit;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn client(server: &MockServer) -> Client {
        let creds = Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
        Client::with_base(&creds, &format!("{}/api/v4/", server.uri())).unwrap()
    }

    fn read(found: &[FoundMr]) -> Vec<(String, u64, MrState)> {
        found.iter().map(|f| (f.mr.project.to_string(), f.mr.number, f.state)).collect()
    }

    #[tokio::test]
    async fn a_project_is_searched_by_title_for_its_merged_and_its_closed_mrs() {
        let server = MockServer::start().await;
        for (state, iid) in [("merged", 42), ("closed", 43)] {
            Mock::given(method("GET"))
                .and(path("/api/v4/projects/acme%2Fwidgets/merge_requests"))
                .and(query_param("state", state))
                .and(query_param("search", "count & round"))
                .and(query_param("in", "title"))
                .and(query_param("order_by", "updated_at"))
                .and(query_param("sort", "desc"))
                .respond_with(ResponseTemplate::new(200).set_body_json([hit("acme/widgets", iid, state)]))
                .expect(1)
                .mount(&server)
                .await;
        }
        let found = client(&server).finished_titled(Some(&"acme/widgets".into()), "count & round").await.unwrap();
        assert_eq!(read(&found), [("acme/widgets".into(), 42, MrState::Merged), ("acme/widgets".into(), 43, MrState::Closed)]);
    }

    #[tokio::test]
    async fn every_project_is_searched_through_my_own_lists() {
        let server = MockServer::start().await;
        Mock::given(method("GET")).respond_with(ResponseTemplate::new(200).set_body_json([0; 0])).mount(&server).await;
        for (scope, project) in [("created_by_me", "acme/widgets"), ("assigned_to_me", "acme/billing"), ("reviews_for_me", "acme/tools")] {
            Mock::given(method("GET"))
                .and(path("/api/v4/merge_requests"))
                .and(query_param("scope", scope))
                .and(query_param("state", "merged"))
                .respond_with(ResponseTemplate::new(200).set_body_json([hit(project, 42, "merged")]))
                .with_priority(1)
                .mount(&server)
                .await;
        }
        let found = client(&server).finished_titled(None, "count").await.unwrap();
        let projects: Vec<&str> = found.iter().map(|f| f.mr.project.as_str()).collect();
        assert_eq!(projects, ["acme/widgets", "acme/billing", "acme/tools"]);
    }
}

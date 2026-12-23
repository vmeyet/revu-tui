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
    /// The merged and closed MRs of `project` whose title holds `words`.
    pub(crate) async fn finished_titled(&self, project: &ProjectPath, words: &str) -> Result<Vec<FoundMr>> {
        let list = format!("{}/merge_requests", project_path(project));
        let search = format!("search={}&in=title&order_by=updated_at&sort=desc&per_page={MOST_FOUND}", encode_segment(words));
        let paths = ["merged", "closed"].map(|state| format!("{list}?state={state}&{search}")).into_iter();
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
        let found = client(&server).finished_titled(&"acme/widgets".into(), "count & round").await.unwrap();
        assert_eq!(read(&found), [("acme/widgets".into(), 42, MrState::Merged), ("acme/widgets".into(), 43, MrState::Closed)]);
    }
}

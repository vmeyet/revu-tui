//! The GitLab backend: REST for one MR, GraphQL for the queue. Wire shapes live in `wire` and
//! turn into the neutral model at this edge.
mod award;
mod commits;
mod coverage;
mod graphql;
mod issues;
mod merge;
mod rest;
mod search;
mod title;
mod todo;
mod upload;
mod wire;

pub(crate) use title::bare_title;
pub(crate) use upload::{UPLOADS, upload_url};
#[cfg(test)]
pub(crate) use wire::fixture;

use super::downloads::Downloads;
use super::http::{Flavor, Transport};
use super::{Host, LineRef, Note, User};
use crate::auth::Credentials;
use anyhow::{Context, Result};
use reqwest::header::{HeaderMap, HeaderValue};

const TOKEN_HEADER: &str = "PRIVATE-TOKEN";
/// GitLab's GraphQL endpoint lives beside `/api/v4/`, not under it.
const GRAPHQL: &str = "../graphql";

static FLAVOR: Flavor =
    Flavor { remaining: "ratelimit-remaining", reset: "ratelimit-reset", limits_with_403: false, error_message: wire::error_message };

/// One GitLab host. The token is sent to that host and nowhere else: its client follows no redirect
/// and every URL is checked against its origin before the header goes on.
#[derive(Clone, Debug)]
pub(crate) struct Client {
    http: Transport,
    host: Host,
    /// Fetches the reports GitLab keeps on another host, without the token.
    downloads: std::sync::Arc<Downloads>,
    /// My username here, asked once: an MR reads as mine by it.
    me: std::sync::Arc<tokio::sync::OnceCell<String>>,
}

impl Client {
    pub(crate) fn new(credentials: &Credentials) -> Result<Self> {
        Self::build(credentials, &format!("https://{}/api/v4/", credentials.host))
    }

    /// For tests: point at a mock server. The origin guard still applies to that server.
    #[cfg(test)]
    pub(crate) fn with_base(credentials: &Credentials, base: &str) -> Result<Self> {
        let host = Host::named(url::Url::parse(base)?.host_str().context("base url without a host")?)?;
        let client = Self::build(&Credentials { host, token: credentials.token.clone() }, base)?;
        Ok(Self { downloads: std::sync::Arc::new(client.downloads.trusting()), ..client })
    }

    fn build(credentials: &Credentials, base: &str) -> Result<Self> {
        let mut token = HeaderValue::from_str(&credentials.token).context("token has characters a header cannot carry")?;
        token.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(TOKEN_HEADER, token);
        let http = Transport::new(base, headers, &FLAVOR)?;
        let downloads = std::sync::Arc::new(Downloads::new(coverage::DOWNLOAD_TIMEOUT, coverage::is_file_link)?);
        Ok(Self { http, host: credentials.host.clone(), downloads, me: std::sync::Arc::default() })
    }

    pub(crate) fn host(&self) -> &str {
        self.host.as_str()
    }

    pub(crate) fn rate(&self) -> super::budget::RateLimit {
        self.http.rate()
    }

    pub(crate) async fn me(&self) -> Result<User> {
        self.http.get::<wire::User>("user").await.map(User::from)
    }

    /// My username on this host, asked the first time and kept for the session.
    pub(crate) async fn my_name(&self) -> Result<String> {
        self.me.get_or_try_init(|| async { self.me().await.map(|u| u.username) }).await.cloned()
    }
}

/// GitLab's page for one diff line: the MR's diffs, scrolled to `sha1(path)_old_new`.
pub(crate) fn line_url(web_url: &str, path: &str, line: LineRef) -> String {
    format!("{web_url}/diffs#{}", wire::line_code(path, line.old, line.new))
}

/// GitLab's page for one note: the MR's page, scrolled to `note_<id>`.
pub(crate) fn note_url(web_url: &str, note: &Note) -> String {
    format!("{web_url}#note_{}", note.id)
}

/// The ref GitLab keeps MR `iid`'s head under in its project, whichever project the branch was pushed to.
pub(crate) fn head_ref(iid: u64) -> String {
    format!("refs/merge-requests/{iid}/head")
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn creds() -> Credentials {
        Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() }
    }

    fn me_json() -> serde_json::Value {
        serde_json::json!({"id": 7, "username": "nina", "name": "Nina", "avatar_url": null})
    }

    #[tokio::test]
    async fn me_sends_the_token_header() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/user"))
            .and(header(TOKEN_HEADER, "glpat-xxxx"))
            .respond_with(ResponseTemplate::new(200).set_body_json(me_json()))
            .mount(&server)
            .await;
        let client = Client::with_base(&creds(), &format!("{}/api/v4/", server.uri())).unwrap();
        let me = client.me().await.unwrap();
        assert_eq!((me.id, me.username.as_str()), (7, "nina"));
    }

    #[tokio::test]
    async fn a_logged_request_never_holds_the_token() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/user"))
            .respond_with(ResponseTemplate::new(200).set_body_json(me_json()))
            .mount(&server)
            .await;
        crate::log::capture::start();
        let client = Client::with_base(&creds(), &format!("{}/api/v4/", server.uri())).unwrap();
        client.me().await.unwrap();
        let text = crate::log::capture::text();
        assert!(text.contains("GET 127.0.0.1/api/v4/user 200"), "{text}");
        assert!(!text.contains("glpat-xxxx") && !text.contains(TOKEN_HEADER), "{text}");
    }

    #[tokio::test]
    async fn http_errors_carry_gitlabs_message() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/user"))
            .respond_with(ResponseTemplate::new(401).set_body_json(serde_json::json!({"message": "401 Unauthorized"})))
            .mount(&server)
            .await;
        let client = Client::with_base(&creds(), &format!("{}/api/v4/", server.uri())).unwrap();
        let err = client.me().await.unwrap_err();
        assert_eq!(crate::forge::http::status(&err), Some(reqwest::StatusCode::UNAUTHORIZED));
        assert!(err.to_string().ends_with("HTTP 401 401 Unauthorized"), "{err}");
    }

    #[test]
    fn a_note_links_to_its_anchor_on_the_mr_page() {
        let url = "https://gitlab.com/acme/widgets/-/merge_requests/42";
        assert_eq!(note_url(url, &Note::fixture(7000, Some(crate::forge::NoteKind::General))), format!("{url}#note_7000"));
    }

    #[test]
    fn graphql_lives_beside_v4() {
        let client = Client::new(&creds()).unwrap();
        assert_eq!(client.http.url(GRAPHQL).unwrap().as_str(), "https://gitlab.com/api/graphql");
    }
}

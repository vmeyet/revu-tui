//! Files a forge keeps on another host: it answers with a redirect to a signed link, which carries its own right to
//! read. That one link is fetched by a client that holds no token, and the token's own client follows none.
use super::http::scrub;
use anyhow::{Context as _, Result, bail, ensure};
use reqwest::header::LOCATION;
use reqwest::{Client, Response};
use std::time::Duration;
use url::Url;

#[derive(Clone, Debug)]
pub(super) struct Downloads {
    /// No token, no cookie, and no redirect followed.
    pub(super) client: Client,
    /// Which links a redirect may lead to.
    trusts: fn(&Url) -> bool,
}

impl Downloads {
    /// `timeout` is for one whole answer.
    pub(super) fn new(timeout: Duration, trusts: fn(&Url) -> bool) -> Result<Self> {
        let client = crate::http::client()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .user_agent(concat!("revu/", env!("CARGO_PKG_VERSION")))
            .build()
            .context("building the download client")?;
        Ok(Self { client, trusts })
    }

    /// For tests: any link is trusted, since the mock server speaks `http`.
    #[cfg(test)]
    pub(super) fn trusting(&self) -> Self {
        Self { trusts: |_| true, ..self.clone() }
    }

    /// What the link `redirect` leads to answers, a second redirect refused. The link is a secret while it lasts, so
    /// this request is not logged and an error names its host at most.
    pub(super) async fn follow(&self, redirect: &Response) -> Result<Response> {
        let location = redirect.headers().get(LOCATION).and_then(|v| v.to_str().ok()).context("a redirect without a location")?;
        let link = Url::parse(location).ok().context("a redirect to a bad link")?;
        let host = link.host_str().unwrap_or("?").to_owned();
        // A name or a password in a link would be sent as an `Authorization` header.
        let has_login = !link.username().is_empty() || link.password().is_some();
        if has_login || !(self.trusts)(&link) {
            bail!("refusing to follow a redirect to {host}");
        }
        let answer = self.client.get(link).send().await.map_err(scrub)?;
        ensure!(answer.status().is_success(), "{host} answered HTTP {}", answer.status().as_u16());
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn redirect_to(server: &MockServer, link: &str) -> Response {
        let redirect = ResponseTemplate::new(302).insert_header("location", link);
        Mock::given(path("/from")).respond_with(redirect).mount(server).await;
        downloads().client.get(format!("{}/from", server.uri())).send().await.unwrap()
    }

    fn downloads() -> Downloads {
        Downloads::new(Duration::from_secs(5), |link| link.scheme() == "https").unwrap()
    }

    #[tokio::test]
    async fn a_link_that_is_not_trusted_or_holds_a_login_is_never_asked() {
        let server = MockServer::start().await;
        let plain = redirect_to(&server, &format!("{}/file?sig=s3cr3t", server.uri())).await;
        assert_eq!(downloads().follow(&plain).await.unwrap_err().to_string(), "refusing to follow a redirect to 127.0.0.1");
        server.reset().await;
        let login = redirect_to(&server, &format!("http://nina:pw@{}/file", server.address())).await;
        assert_eq!(downloads().trusting().follow(&login).await.unwrap_err().to_string(), "refusing to follow a redirect to 127.0.0.1");
        assert!(server.received_requests().await.unwrap().iter().all(|request| request.url.path() == "/from"));
    }

    #[tokio::test]
    async fn a_second_redirect_is_not_followed_and_the_error_and_the_log_keep_the_link_out() {
        let server = MockServer::start().await;
        let first = redirect_to(&server, &format!("{}/file?sig=s3cr3t", server.uri())).await;
        let second = ResponseTemplate::new(302).insert_header("location", format!("{}/other", server.uri()));
        Mock::given(path("/file")).respond_with(second).mount(&server).await;
        crate::log::capture::start();
        let err = format!("{:#}", downloads().trusting().follow(&first).await.unwrap_err());
        assert_eq!(err, "127.0.0.1 answered HTTP 302");
        assert_eq!(crate::log::capture::text(), "");
        assert!(server.received_requests().await.unwrap().iter().all(|request| request.url.path() != "/other"));
    }
}

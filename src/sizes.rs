//! The size of each queue row, counted after the queue shows and kept by head commit: a head that
//! did not move is never counted again, and a slow count never holds the queue back.
use crate::cache::{Cache, keys};
use crate::ctx::{Home, home_of};
use crate::forge::{Forge, MrHead, MrKey, Sections, Size, SizeAt, Where};
use crate::log::OrWarn as _;
use anyhow::Result;
use futures_util::{Stream, StreamExt as _};
use std::collections::BTreeMap;

/// How many MRs one ask names: GitLab counts them one after another, so a few answer in seconds.
const PER_ASK: usize = 10;
/// How many asks run at once, across every host.
const ASKS_AT_ONCE: usize = 4;

/// Where each MR's size is counted and kept: the forge and the cache of the host it lives on.
#[derive(Clone, Copy)]
pub(crate) struct Counter<'a> {
    pub(crate) forge: &'a Forge,
    pub(crate) cache: &'a Cache,
    pub(crate) others: &'a [Home],
}

/// One ask: the MRs it named, all on one host, and what that host answered.
pub(crate) struct Ask {
    pub(crate) asked: Vec<MrHead>,
    pub(crate) answer: Result<Vec<SizeAt>>,
}

impl<'a> Counter<'a> {
    /// The cache of `key`'s host; `None` for a host revu cannot reach.
    pub(crate) fn cache_of(self, key: &MrKey) -> Option<&'a Cache> {
        self.home_of(key).ok().map(|home| home.cache)
    }

    fn home_of(self, key: &MrKey) -> Result<Counter<'a>> {
        let home = home_of(self.forge, self.others, key)?;
        Ok(home.map_or(self, |home| Counter { forge: &home.forge, cache: &home.cache, others: self.others }))
    }

    /// Counts `mrs` on their hosts, a few per ask and several asks at once; each size is kept in its
    /// host's cache before its ask comes out.
    pub(crate) fn count(self, mrs: Vec<MrHead>) -> impl Stream<Item = Ask> + 'a {
        futures_util::stream::iter(asks(mrs)).map(move |asked| self.ask(asked)).buffer_unordered(ASKS_AT_ONCE)
    }

    async fn ask(self, asked: Vec<MrHead>) -> Ask {
        let answer = self.sizes_of(&asked).await;
        Ask { asked, answer }
    }

    async fn sizes_of(self, asked: &[MrHead]) -> Result<Vec<SizeAt>> {
        let Some(first) = asked.first() else { return Ok(vec![]) };
        let home = self.home_of(&first.key)?;
        let keys: Vec<MrKey> = asked.iter().map(|mr| mr.key.clone()).collect();
        let sizes = home.forge.sizes(&keys).await?;
        keep(home.cache, sizes.clone()).await;
        Ok(sizes)
    }
}

/// Each row of `sections` without a size takes the one the cache of its host, `cache_of`, keeps for its head.
pub(crate) fn with_cached<'c>(sections: Sections, cache_of: impl Fn(&MrKey) -> Option<&'c Cache>) -> Sections {
    sections.with_sizes_from(|mr| cached(cache_of(&mr.key)?, &mr))
}

/// The size `cache` keeps for `mr` at its head.
pub(crate) fn cached(cache: &Cache, mr: &MrHead) -> Option<Size> {
    cache.read(&keys::size(&mr.key, &mr.head))
}

/// `mrs` cut into asks: each on one host, `PER_ASK` MRs at most.
fn asks(mrs: Vec<MrHead>) -> Vec<Vec<MrHead>> {
    let mut by_host: BTreeMap<Where, Vec<MrHead>> = BTreeMap::new();
    for mr in mrs {
        by_host.entry(mr.key.host.clone()).or_default().push(mr);
    }
    by_host.values().flat_map(|mrs| mrs.chunks(PER_ASK)).map(<[MrHead]>::to_vec).collect()
}

/// Each size in the cache under its head; safe to run twice, as a size at a head never changes.
async fn keep(cache: &Cache, sizes: Vec<SizeAt>) {
    let cache = cache.clone();
    let written = crate::blocking::run(move || {
        sizes.iter().try_for_each(|counted| cache.write(&keys::size(&counted.mr.key, &counted.mr.head), &counted.size))
    });
    written.await.or_warn("caching the sizes");
}

/// What one ask brought back: the sizes that arrived, and each asked MR that came back without one.
pub(crate) struct Answered {
    pub(crate) sizes: Vec<SizeAt>,
    pub(crate) missed: Vec<Missed>,
}

/// An asked MR that came back without a size, and why.
pub(crate) struct Missed {
    pub(crate) mr: MrHead,
    pub(crate) why: String,
    pub(crate) next: Next,
}

/// What to do about a size that did not arrive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// The ask failed: a later one may get through.
    AskAgain,
    /// The forge answered without it: asking again at the same head gets the same.
    GiveUp,
}

impl Ask {
    pub(crate) fn answered(self) -> Answered {
        let (sizes, why, next) = match self.answer {
            Ok(sizes) => (sizes, "the forge did not count it".to_owned(), Next::GiveUp),
            Err(e) => (vec![], format!("{e:#}"), Next::AskAgain),
        };
        let arrived = |mr: &MrHead| sizes.iter().any(|counted| counted.mr.key == mr.key);
        let missed = self.asked.into_iter().filter(|mr| !arrived(mr)).map(|mr| Missed { mr, why: why.clone(), next }).collect();
        Answered { sizes, missed }
    }
}

impl Missed {
    pub(crate) fn warn(&self) {
        tracing::warn!("{} {} goes without a size at {}: {}", self.mr.key.project, self.mr.key.number, self.mr.head.short(), self.why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::QueueMr;
    use crate::forge::gitlab::{Client, fixture};
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn gitlab(server: &MockServer) -> Forge {
        let credentials = crate::auth::Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
        Forge::GitLab(Client::with_base(&credentials, &format!("{}/api/v4/", server.uri())).unwrap())
    }

    async fn answering(answer: serde_json::Value) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(&server)
            .await;
        server
    }

    fn at(number: u64) -> MrHead {
        MrHead { key: MrKey::new("acme/widgets", number), head: format!("c0ffee{number}").as_str().into() }
    }

    async fn asked(counter: Counter<'_>, mrs: Vec<MrHead>) -> Vec<Ask> {
        counter.count(mrs).collect().await
    }

    #[tokio::test]
    async fn each_size_that_lands_is_kept_in_the_cache_by_its_head() {
        let node = json!({"iid": "42", "diffHeadSha": "c0ffee42", "project": {"fullPath": "acme/widgets"},
            "diffStatsSummary": {"additions": 412, "deletions": 38, "fileCount": 9}});
        let server = answering(json!({"data": {"p0": {"mergeRequests": {"nodes": [node]}}}})).await;
        let (forge, dir) = (gitlab(&server), tempfile::tempdir().unwrap());
        let cache = Cache::in_dir(dir.path());
        let asks = asked(Counter { forge: &forge, cache: &cache, others: &[] }, vec![at(42)]).await;
        let size = Size { additions: 412, deletions: 38, files: 9 };
        assert_eq!(asks.into_iter().flat_map(|ask| ask.answered().sizes).collect::<Vec<_>>(), [SizeAt { mr: at(42), size }]);
        assert_eq!(cache.read::<Size>(&keys::size(&at(42).key, &at(42).head)), Some(size));
    }

    #[tokio::test]
    async fn a_long_list_is_counted_a_few_mrs_per_ask() {
        let server = answering(json!({"data": {}})).await;
        let (forge, dir) = (gitlab(&server), tempfile::tempdir().unwrap());
        let cache = Cache::in_dir(dir.path());
        let asks = asked(Counter { forge: &forge, cache: &cache, others: &[] }, (1..=PER_ASK as u64 + 2).map(at).collect()).await;
        let mut sizes: Vec<usize> = asks.iter().map(|ask| ask.asked.len()).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [2, PER_ASK]);
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn an_mr_that_goes_without_a_size_says_why_and_whether_to_ask_again() {
        let server = answering(json!({"data": {}})).await;
        let (forge, dir) = (gitlab(&server), tempfile::tempdir().unwrap());
        let cache = Cache::in_dir(dir.path());
        let gone = MrHead { key: MrKey { host: Where::Other("gone.acme.test".into()), ..at(7).key }, ..at(7) };
        let asks = asked(Counter { forge: &forge, cache: &cache, others: &[] }, vec![at(42), gone]).await;
        let mut missed: Vec<(u64, String, Next)> =
            asks.into_iter().flat_map(|ask| ask.answered().missed).map(|missed| (missed.mr.key.number, missed.why, missed.next)).collect();
        missed.sort_by_key(|(number, ..)| *number);
        assert_eq!(
            missed,
            [
                (7, "not logged in to gone.acme.test: run `revu login gone.acme.test`".to_owned(), Next::AskAgain),
                (42, "the forge did not count it".to_owned(), Next::GiveUp),
            ]
        );
    }

    #[test]
    fn a_row_takes_the_size_its_host_cached_for_its_head() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        let small = Size { additions: 2, deletions: 1, files: 1 };
        cache.write(&keys::size(&at(42).key, &at(42).head), &small).unwrap();
        cache.write(&keys::size(&at(40).key, &"beef".into()), &small).unwrap();
        let shown = fixture::queue(include_str!("forge/gitlab/fixtures/queue.json")).sections(&[]);
        let waiting = |rows: Vec<QueueMr>| rows.into_iter().map(|mr| QueueMr { size: None, ..mr }).collect();
        let sections = || Sections { to_review: waiting(shown.to_review.clone()), done: waiting(shown.done.clone()), ..shown.clone() };
        let sized = with_cached(sections(), |_| Some(&cache));
        assert_eq!((sized.to_review[0].size, sized.done[0].size), (Some(small), None), "40 was cached at another head");
        assert_eq!(with_cached(sections(), |_| None).to_review[0].size, None, "a host revu cannot reach has nothing cached");
    }
}

//! The queue of every host I am logged in to, with the pins and the ready command's answer, merged into sections.
use super::saves::Saves;
use super::{Homes, read_cache, run_blocking, write_cache};
use crate::cache::keys;
use crate::forge::{Fetched, Forge, Host, Identities, Mention, MrHead, MrKey, ProjectPath, Queue, QueueMr, Sections, Size, SizeAt, Where};
use crate::ready::Source as ReadySource;
use crate::sizes::{Answered, Counter, Next};
use crate::tui::app::{self, Incoming};
use anyhow::Result;
use chrono::Utc;
use futures_util::StreamExt as _;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Clone)]
pub(in crate::tui) struct Queues {
    pub(super) homes: Arc<Homes>,
    pub(super) saves: Saves,
    pub(super) watch_labels: Vec<String>,
    pub(super) rules: crate::forge::rules::Rules,
    /// `[queue.ready] command`: what prints the MRs ready for review.
    pub(super) ready_command: Option<String>,
    /// What this session knows of sizes: shared by every poll's task, so none reads a file, asks a size or logs a
    /// miss another already did.
    pub(super) sizes: Arc<Mutex<SizesSeen>>,
}

/// The sizes this session read or counted, by head, and the heads asked or logged.
#[derive(Default)]
pub(super) struct SizesSeen {
    known: HashMap<MrHead, Size>,
    /// Asked, still on the way, or gone without and not worth asking again at that head.
    asked: HashSet<MrHead>,
    /// Logged as going without a size, so a miss is logged once.
    logged: HashSet<MrHead>,
}

impl SizesSeen {
    /// The MRs of `awaiting` neither known nor asked yet, now marked as asked.
    fn mark_asked(&mut self, awaiting: Vec<MrHead>) -> Vec<MrHead> {
        awaiting.into_iter().filter(|mr| !self.known.contains_key(mr) && self.asked.insert(mr.clone())).collect()
    }

    /// Takes in what an ask brought back: a miss is logged once, and asked again when the ask itself failed.
    fn take(&mut self, answered: Answered) -> Vec<SizeAt> {
        for missed in answered.missed {
            if self.logged.insert(missed.mr.clone()) {
                missed.warn();
            }
            if missed.next == Next::AskAgain {
                self.asked.remove(&missed.mr);
            }
        }
        self.known.extend(answered.sizes.iter().map(|counted| (counted.mr.clone(), counted.size)));
        answered.sizes
    }
}

impl Queues {
    /// Every project's queue also asks the other hosts I am logged in to; one that fails to
    /// answer shows the rows it last answered rather than failing the whole queue. The ready command
    /// runs alongside; when it fails the queue still paints, with its last answer, and the reason comes
    /// back apart. My mentions come alongside too, and without them when they do not. What follows the answer: the project's open MRs when they did not load, the pins found
    /// merged or closed, that reason, and the hosts that did not answer.
    pub(in crate::tui) async fn load(&self, scope: Option<ProjectPath>) -> Result<(Incoming, Vec<Incoming>)> {
        let others = async {
            if scope.is_some() {
                return (vec![], vec![]);
            }
            self.other_queues().await
        };
        let (fetched, (others, silent), said, mentions) =
            tokio::join!(self.homes.forge.queue(scope.as_ref()), others, self.ask_ready(), self.mentions(scope.as_ref()));
        let Fetched { queue, missing } = fetched?;
        if !self.is_local() {
            let (wanted, saved) = (scope.clone(), queue.clone());
            write_cache("caching the queue", &self.homes, move |homes| homes.cache.write_entry(&keys::queue(wanted.as_ref()), &saved))
                .await;
        }
        let (ready, failure) = match said {
            Ok(Some(output)) => (Some(self.fresh_ready(scope.as_ref(), output, &queue, &others).await), None),
            Ok(None) => (None, None),
            Err(e) => {
                let wanted = scope.clone();
                (read_cache(self, move |queues| queues.cached_ready(wanted.as_ref())).await, Some(format!("{e:#}")))
            }
        };
        let held = ready.iter().flat_map(|source| &source.outside);
        let listed = std::iter::once(&queue).chain(&others).flat_map(Queue::listed).chain(held.map(QueueMr::key)).collect();
        let (pinned, gone) = self.pins_outside(scope.as_ref(), &listed).await;
        let follow = [
            missing.map(|message| Incoming::Failed { what: app::Failure::QueuePart, message }),
            (!gone.is_empty()).then(|| Incoming::PinsGone { scope: scope.clone(), gone }),
            failure.map(|message| Incoming::Failed { what: app::Failure::Ready, message }),
            (!silent.is_empty()).then(|| Incoming::Failed { what: app::Failure::Host, message: silent_note(&silent) }),
        ];
        let found = Found { pinned, mentions };
        let answer = run_blocking(self, move |queues| queues.answer(scope, &queue, &others, ready.as_ref(), found, false)).await?;
        Ok((answer, follow.into_iter().flatten().collect()))
    }

    /// Counts the sizes of `awaiting`, the rows the queue showed without one, sends each ask's as it lands, and
    /// gives back every size counted.
    pub(in crate::tui) async fn count_sizes(&self, awaiting: Vec<MrHead>, send: &impl Fn(Incoming)) -> Vec<SizeAt> {
        let counter = Counter { forge: &self.homes.forge, cache: &self.homes.cache, others: &self.homes.others };
        let to_ask = self.seen().mark_asked(awaiting);
        let mut asks = std::pin::pin!(counter.count(to_ask));
        let mut counted = vec![];
        while let Some(ask) = asks.next().await {
            let sizes = self.seen().take(ask.answered());
            if !sizes.is_empty() {
                send(Incoming::Sizes(sizes.clone()));
            }
            counted.extend(sizes);
        }
        counted
    }

    /// The size of `mr` at its head, from what this session saw, else from its host's cache.
    fn size_of(&self, mr: MrHead) -> Option<Size> {
        let known = self.seen().known.get(&mr).copied();
        known.or_else(|| {
            let size = crate::sizes::cached(self.homes.cache_to_read(&mr.key)?, &mr)?;
            self.seen().known.insert(mr, size);
            Some(size)
        })
    }

    fn seen(&self) -> MutexGuard<'_, SizesSeen> {
        self.sizes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Each other host's queue; one that does not answer gives the rows it last answered, and its name.
    async fn other_queues(&self) -> (Vec<Queue>, Vec<Host>) {
        let others = &self.homes.others;
        let answers = futures_util::future::join_all(others.iter().map(crate::ctx::Home::queue)).await;
        let mut queues = vec![];
        let mut silent = vec![];
        for (home, answer) in others.iter().zip(answers) {
            match answer {
                Ok(queue) => queues.push(queue),
                Err(e) => {
                    tracing::warn!("the queue of {} failed: {e:#}", home.host);
                    silent.push(home.host.clone());
                }
            }
        }
        let wanted = silent.clone();
        let kept = read_cache(&self.homes, move |homes| {
            homes.others.iter().filter(|home| wanted.contains(&home.host)).filter_map(crate::ctx::Home::cached).collect::<Vec<_>>()
        });
        (queues.into_iter().chain(kept.await).collect(), silent)
    }

    /// A worktree's rows hold what no cached queue keeps, and change under one target.
    fn is_local(&self) -> bool {
        self.homes.forge.kind() == crate::forge::Kind::Local
    }

    pub(in crate::tui) fn cached(&self, scope: Option<ProjectPath>) -> Option<Incoming> {
        if self.is_local() {
            return None;
        }
        let queue = Queue::cached(&self.homes.cache, scope.as_ref())?;
        let others: Vec<Queue> =
            if scope.is_none() { self.homes.others.iter().filter_map(crate::ctx::Home::cached).collect() } else { vec![] };
        let ready = self.cached_ready(scope.as_ref());
        Some(self.answer(scope, &queue, &others, ready.as_ref(), Found::default(), true))
    }

    /// My pending mentions in `scope`, from every host the queue asks; a host that cannot say is logged and gives none.
    async fn mentions(&self, scope: Option<&ProjectPath>) -> Vec<Mention> {
        let others = if scope.is_none() { self.homes.others.as_slice() } else { &[] };
        let hosts = std::iter::once((Where::Main, &self.homes.forge))
            .chain(others.iter().map(|home| (Where::Other(home.host.clone()), &home.forge)));
        let answers = futures_util::future::join_all(hosts.map(|(host, forge)| mentions_of(host, forge))).await;
        answers.into_iter().flatten().filter(|m| scope.is_none_or(|project| &m.mr.project == project)).collect()
    }

    /// The pins of `scope` the queue does not hold yet, each asked of its forge: the open ones come
    /// back as rows, the merged or closed ones as gone. A pin the forge did not answer for stays.
    async fn pins_outside(&self, scope: Option<&ProjectPath>, listed: &HashSet<MrKey>) -> (Vec<QueueMr>, Vec<MrKey>) {
        let wanted = scope.cloned();
        let pins = read_cache(&self.saves, move |saves| saves.pins(wanted.as_ref())).await;
        let missing: Vec<MrKey> = pins.into_iter().filter(|key| !listed.contains(key)).collect();
        let fetched = crate::ctx::fetch_each(&self.homes.forge, &self.homes.others, &missing).await;
        let mut rows = vec![];
        let mut gone = vec![];
        for (key, mr) in missing.into_iter().zip(fetched) {
            let Ok(mr) = mr else { continue };
            match QueueMr::from_mr(&mr, key.host.clone()) {
                Some(row) => rows.push(row),
                None => gone.push(key),
            }
        }
        (rows, gone)
    }

    async fn ask_ready(&self) -> Result<Option<String>> {
        let Some(command) = &self.ready_command else { return Ok(None) };
        crate::ready::output(command).await.map(Some)
    }

    fn cached_ready(&self, scope: Option<&ProjectPath>) -> Option<ReadySource> {
        self.ready_command.as_ref()?;
        self.homes.cache.read(&keys::ready(scope))
    }

    async fn fresh_ready(&self, scope: Option<&ProjectPath>, output: String, queue: &Queue, others: &[Queue]) -> ReadySource {
        let queues: Vec<&Queue> = std::iter::once(queue).chain(others).collect();
        let source = crate::ready::resolve(output, &self.homes.forge, &self.homes.others, scope, &queues).await;
        let (wanted, saved) = (scope.cloned(), source.clone());
        write_cache("caching the ready command's answer", &self.homes, move |homes| {
            homes.cache.write(&keys::ready(wanted.as_ref()), &saved)
        })
        .await;
        source
    }

    fn answer(
        &self,
        scope: Option<ProjectPath>,
        queue: &Queue,
        others: &[Queue],
        ready: Option<&ReadySource>,
        found: Found,
        cached: bool,
    ) -> Incoming {
        let now = Utc::now();
        let parts = std::iter::once(queue).chain(others).map(|q| q.sections_with(&self.watch_labels, &self.rules, now)).collect();
        let sections = Sections::merge(parts);
        let me = Identities::answered(queue, others);
        let sections = match ready {
            Some(source) => source.apply(sections, self.homes.forge.host(), &self.homes.others, scope.as_ref(), &me, &self.rules),
            None => sections,
        };
        let sections = Sections { pinned: found.pinned, ..sections }.with_mentions(found.mentions, now);
        let sections = sections.with_sizes_from(|mr| self.size_of(mr));
        let opened = self.saves.opened_at(&sections);
        Incoming::Queue { scope, me, sections, opened, cached }
    }
}

/// The mentions `forge` holds, each row tagged with `host`; none, logged, when it cannot say.
async fn mentions_of(host: Where, forge: &Forge) -> Vec<Mention> {
    match forge.mentions().await {
        Ok(found) => found.into_iter().map(|m| Mention { mr: QueueMr { host: host.clone(), ..m.mr }, ..m }).collect(),
        Err(e) => {
            tracing::warn!("the mentions of {} did not load: {e:#}", forge.host());
            vec![]
        }
    }
}

/// What the queue's own lists do not hold, each asked on its own.
#[derive(Default)]
struct Found {
    /// The pinned MRs no list holds.
    pinned: Vec<QueueMr>,
    mentions: Vec<Mention>,
}

fn silent_note(hosts: &[Host]) -> String {
    let names: Vec<&str> = hosts.iter().map(Host::as_str).collect();
    format!("{} did not answer · showing {} last rows", names.join(", "), if hosts.len() == 1 { "its" } else { "their" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Cache;
    use crate::forge::Forge;
    use crate::forge::gitlab::Client;
    use crate::forge::gitlab::fixture::key;
    use crate::tui::backend::test_support::{homes_in, homes_on, mount_mr, queue};
    use std::collections::BTreeSet;

    fn queues(homes: Homes) -> Queues {
        let homes = Arc::new(homes);
        Queues {
            saves: Saves::new(Arc::clone(&homes)),
            homes,
            watch_labels: vec![],
            rules: crate::forge::rules::Rules::disabled(),
            ready_command: None,
            sizes: Arc::default(),
        }
    }

    #[test]
    fn an_mr_from_another_host_reaches_that_host_and_its_cache() {
        let dir = tempfile::tempdir().unwrap();
        let github =
            crate::forge::github::Client::new(&crate::auth::Credentials { host: "github.com".into(), token: "ghp_xxxx".into() }).unwrap();
        let other =
            crate::ctx::Home { host: "github.com".into(), forge: Forge::GitHub(github), cache: Cache::in_dir(dir.path().join("gh")) };
        let queue = queue();
        other.cache.write_entry(&keys::queue(None), &queue.clone().on_host(&"github.com".into())).unwrap();
        let queues = queues(Homes { others: vec![other], ..homes_in(&dir.path().join("gl")) });
        queues.homes.cache.write_entry(&keys::queue(None), &queue).unwrap();
        let there = MrKey { host: Where::Other("github.com".into()), ..key() };
        assert_eq!(
            (queues.homes.forge_of(&there).unwrap().kind(), queues.homes.forge_of(&key()).unwrap().kind()),
            (crate::forge::Kind::GitHub, crate::forge::Kind::GitLab)
        );
        let Some(Incoming::Queue { sections, .. }) = queues.cached(None) else { panic!("both caches answer") };
        assert_eq!(
            sections.to_review.iter().filter(|mr| mr.host == Where::Other("github.com".into())).count(),
            queue.sections(&[]).to_review.len()
        );
        assert!(queues.cached(Some("acme/widgets".into())).is_none(), "a scoped queue keeps to its own host");
    }

    #[test]
    fn the_last_ready_answer_paints_ready_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let queues = Queues {
            ready_command: Some("never-run".into()),
            rules: crate::forge::rules::Rules { stale_days: u32::MAX, ..crate::forge::rules::Rules::default() },
            ..queues(homes_in(dir.path()))
        };
        let queue = crate::forge::gitlab::fixture::queue_in(include_str!("../../forge/gitlab/fixtures/queue_scoped.json"), "acme/widgets");
        queues.homes.cache.write_entry(&keys::queue(Some(&"acme/widgets".into())), &queue).unwrap();
        let output = format!("ready: https://{}/acme/widgets/-/merge_requests/51", queues.homes.forge.host());
        queues.homes.cache.write(&keys::ready(Some(&"acme/widgets".into())), &ReadySource { output, outside: vec![] }).unwrap();
        let Some(Incoming::Queue { sections, .. }) = queues.cached(Some("acme/widgets".into())) else { panic!("the cache answers") };
        assert_eq!(sections.ready.iter().map(|mr| mr.number).collect::<Vec<_>>(), [51]);
        assert!(sections.open.iter().all(|mr| mr.number != 51));
        let without = Queues { ready_command: None, ..queues };
        let Some(Incoming::Queue { sections, .. }) = without.cached(Some("acme/widgets".into())) else { panic!("the cache answers") };
        assert!(sections.ready.is_empty(), "no command, no Ready, whatever the cache kept");
    }

    #[tokio::test]
    async fn a_worktree_queue_is_never_cached_and_paints_nothing_before_it_lands() {
        let (repo, dir) = (crate::forge::local::tests::Repo::new(), tempfile::tempdir().unwrap());
        let (client, _) = repo.open().await;
        let queues = queues(Homes { forge: Forge::Local(client), cache: Cache::in_dir(dir.path()), others: vec![] });
        let (Incoming::Queue { sections, .. }, _) = queues.load(None).await.unwrap() else { panic!("no queue") };
        assert_eq!(sections.mine.len(), 1);
        assert!(!dir.path().join(keys::queue(None)).exists());
        assert_eq!(queues.cached(None), None);
    }

    #[tokio::test]
    async fn pins_no_list_holds_are_read_from_the_forge_which_alone_can_drop_them() {
        use wiremock::matchers::{method, path};
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-20T10:00:00Z", [1, 1, 0, 0, 0]).await;
        let merged = serde_json::json!({
            "id": 1043, "iid": 43, "project_id": 7, "title": "fix: old", "description": "", "state": "merged", "draft": false,
            "author": {"id": 5, "username": "omar", "name": "Omar"}, "source_branch": "fix/old", "target_branch": "main",
            "web_url": "https://gitlab.com/acme/widgets/-/merge_requests/43", "updated_at": "2026-09-20T10:00:00Z", "sha": "cccc",
            "diff_refs": {"base_sha": "aaaa", "head_sha": "cccc", "start_sha": "aaaa"}
        });
        let base = "/api/v4/projects/acme%2Fwidgets/merge_requests/43";
        for (route, body) in [
            (base.to_owned(), merged),
            (format!("{base}/approvals"), serde_json::json!({"approved": false, "approvals_left": 0, "approved_by": []})),
        ] {
            wiremock::Mock::given(method("GET"))
                .and(path(route))
                .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(body))
                .mount(&server)
                .await;
        }
        let dir = tempfile::tempdir().unwrap();
        let queues = queues(homes_on(&server, dir.path()));
        let pins: BTreeSet<MrKey> = [42, 43, 44].map(|n| MrKey::new("acme/widgets", n)).into();
        queues.homes.cache.write(&keys::pins(None), &pins).unwrap();
        assert_eq!(queues.saves.pins(None), pins, "the pins round trip through the cache");
        let (rows, gone) = queues.pins_outside(None, &HashSet::new()).await;
        assert_eq!(rows.iter().map(|mr| mr.number).collect::<Vec<_>>(), [42], "an open one shows");
        assert_eq!(gone, [MrKey::new("acme/widgets", 43)], "the merged one goes; 44 failed to fetch and stays");
        let (rows, gone) = queues.pins_outside(None, &queue().listed().collect()).await;
        assert!(rows.is_empty() && gone == [MrKey::new("acme/widgets", 43)], "a listed pin is not fetched");
    }

    #[tokio::test]
    async fn a_host_that_fails_to_answer_keeps_its_last_rows_and_is_named() {
        use wiremock::matchers::{method, path};
        let (main, silent) = (wiremock::MockServer::start().await, wiremock::MockServer::start().await);
        wiremock::Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_string(include_str!("../../forge/gitlab/fixtures/queue.json")))
            .mount(&main)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let creds = crate::auth::Credentials { host: "git.acme.test".into(), token: "glpat-xxxx".into() };
        let forge = Forge::GitLab(Client::with_base(&creds, &format!("{}/api/v4/", silent.uri())).unwrap());
        let other = crate::ctx::Home { host: "git.acme.test".into(), forge, cache: Cache::in_dir(dir.path().join("other")) };
        other.cache.write_entry(&keys::queue(None), &queue().on_host(&"git.acme.test".into())).unwrap();
        let queues = queues(Homes { others: vec![other], ..homes_on(&main, &dir.path().join("main")) });
        let (Incoming::Queue { sections, .. }, follow) = queues.load(None).await.unwrap() else { panic!("a queue") };
        let there = sections.all().filter(|mr| mr.host == Where::Other("git.acme.test".into())).count();
        assert_eq!(there, sections.all().count() / 2, "the silent host keeps the rows it last had");
        let [Incoming::Failed { what: app::Failure::Host, message }] = follow.as_slice() else { panic!("{follow:?}") };
        assert_eq!(message, "git.acme.test did not answer · showing its last rows");
    }

    #[tokio::test]
    async fn each_host_that_answers_says_who_i_am_there() {
        let (main, there) = (queue_server(wiremock::ResponseTemplate::new(200)).await, wiremock::MockServer::start().await);
        let renamed = include_str!("../../forge/gitlab/fixtures/queue.json").replace("\"nina\"", "\"nina-gh\"");
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_string(renamed))
            .mount(&there)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let creds = crate::auth::Credentials { host: "github.com".into(), token: "glpat-xxxx".into() };
        let forge = Forge::GitLab(Client::with_base(&creds, &format!("{}/api/v4/", there.uri())).unwrap());
        let other = crate::ctx::Home { host: "github.com".into(), forge, cache: Cache::in_dir(dir.path().join("other")) };
        let queues = queues(Homes { others: vec![other], ..homes_on(&main, &dir.path().join("main")) });
        let (Incoming::Queue { me, .. }, _) = queues.load(None).await.unwrap() else { panic!("a queue") };
        assert_eq!(me, Identities::from("nina").with_host("github.com".into(), "nina-gh".into()));
    }

    /// A server answering the queue fixture to GraphQL, `todos` to the mentions, and none to what is written to me.
    async fn queue_server(todos: wiremock::ResponseTemplate) -> wiremock::MockServer {
        use wiremock::matchers::{method, path, query_param};
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_string(include_str!("../../forge/gitlab/fixtures/queue.json")))
            .mount(&server)
            .await;
        let todos_of = |action| wiremock::Mock::given(method("GET")).and(path("/api/v4/todos")).and(query_param("action", action));
        todos_of("mentioned").respond_with(todos).mount(&server).await;
        todos_of("directly_addressed").respond_with(wiremock::ResponseTemplate::new(200).set_body_json([0; 0])).mount(&server).await;
        server
    }

    #[tokio::test]
    async fn mentions_the_token_cannot_read_leave_the_queue_without_them_and_quiet() {
        let forbidden = wiremock::ResponseTemplate::new(403).set_body_json(serde_json::json!({"message": "403 Forbidden"}));
        let server = queue_server(forbidden).await;
        let dir = tempfile::tempdir().unwrap();
        let (Incoming::Queue { sections, .. }, follow) = queues(homes_on(&server, dir.path())).load(None).await.unwrap() else {
            panic!("a queue")
        };
        assert!(sections.mentions.is_empty() && !sections.to_review.is_empty());
        assert_eq!(follow, [], "no failure to show");
    }

    #[tokio::test]
    async fn a_scoped_queue_keeps_the_mentions_of_its_project() {
        use crate::forge::gitlab::fixture::todo;
        let todos = serde_json::json!([todo(11, "acme/widgets", 42, "opened", "#note_502"), todo(12, "acme/billing", 7, "opened", "")]);
        let server = queue_server(wiremock::ResponseTemplate::new(200).set_body_json(todos)).await;
        let dir = tempfile::tempdir().unwrap();
        let (Incoming::Queue { sections, .. }, _) = queues(homes_on(&server, dir.path())).load(Some("acme/widgets".into())).await.unwrap()
        else {
            panic!("a queue")
        };
        let kept: Vec<(u64, Option<u64>)> = sections.mentions.iter().map(|m| (m.id.0, m.note.map(|note| note.0))).collect();
        assert_eq!(kept, [(11, Some(502))], "acme/billing is out of scope");
    }

    #[tokio::test]
    async fn a_fresh_queue_paints_the_sizes_cached_for_the_heads_it_lists() {
        let server = queue_server(wiremock::ResponseTemplate::new(200).set_body_json([0; 0])).await;
        let dir = tempfile::tempdir().unwrap();
        let queues = queues(homes_on(&server, dir.path()));
        let size = Size { additions: 2, deletions: 1, files: 1 };
        queues.homes.cache.write(&keys::size(&key(), &"c0ffee42".into()), &size).unwrap();
        let (Incoming::Queue { sections, .. }, _) = queues.load(None).await.unwrap() else { panic!("a queue") };
        assert_eq!(sections.to_review[0].size, Some(size));
        assert_eq!(sections.done[0].size, None, "40 waits on its count");
    }

    #[tokio::test]
    async fn a_size_read_once_is_not_read_from_the_cache_again() {
        let server = queue_server(wiremock::ResponseTemplate::new(200).set_body_json([0; 0])).await;
        let dir = tempfile::tempdir().unwrap();
        let queues = queues(homes_on(&server, dir.path()));
        let size = Size { additions: 2, deletions: 1, files: 1 };
        let file = keys::size(&key(), &"c0ffee42".into());
        queues.homes.cache.write(&file, &size).unwrap();
        queues.load(None).await.unwrap();
        std::fs::remove_file(dir.path().join(&file)).unwrap();
        let (Incoming::Queue { sections, .. }, _) = queues.load(None).await.unwrap() else { panic!("a queue") };
        assert_eq!(sections.to_review[0].size, Some(size));
    }

    #[tokio::test]
    async fn sizes_counted_after_the_queue_are_sent_as_they_land() {
        use wiremock::matchers::{body_string_contains, method};
        let server = wiremock::MockServer::start().await;
        let node = serde_json::json!({"iid": "42", "diffHeadSha": "c0ffee42", "project": {"fullPath": "acme/widgets"},
            "diffStatsSummary": {"additions": 2, "deletions": 1, "fileCount": 1}});
        wiremock::Mock::given(method("POST"))
            .and(body_string_contains("query Sizes("))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data": {"p0": {"mergeRequests": {"nodes": [node]}}}})),
            )
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let sent = Mutex::new(vec![]);
        let at = |number| MrHead { key: MrKey::new("acme/widgets", number), head: format!("c0ffee{number}").as_str().into() };
        queues(homes_on(&server, dir.path())).count_sizes(vec![at(42), at(40)], &|incoming| sent.lock().unwrap().push(incoming)).await;
        let size = Size { additions: 2, deletions: 1, files: 1 };
        assert_eq!(sent.into_inner().unwrap(), [Incoming::Sizes(vec![SizeAt { mr: at(42), size }])]);
    }

    /// `count_sizes` run twice for MR 42 at its head, against a forge that answers every ask with `answer` and
    /// expects it `times` times; what it logged.
    async fn count_twice(answer: wiremock::ResponseTemplate, times: u64) -> String {
        crate::log::capture::start();
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST")).respond_with(answer).expect(times).mount(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let queues = queues(homes_on(&server, dir.path()));
        let awaiting = vec![MrHead { key: key(), head: "c0ffee42".into() }];
        for _ in 0..2 {
            queues.count_sizes(awaiting.clone(), &|_| {}).await;
        }
        crate::log::capture::text()
    }

    #[tokio::test]
    async fn a_size_the_forge_did_not_count_is_not_asked_again_at_that_head() {
        let logged = count_twice(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!({"data": {}})), 1).await;
        assert_eq!(logged.matches("goes without a size").count(), 1, "{logged}");
    }

    #[tokio::test]
    async fn a_failed_ask_is_asked_again_and_logged_once() {
        let logged = count_twice(wiremock::ResponseTemplate::new(502), 2).await;
        assert_eq!(logged.matches("goes without a size").count(), 1, "{logged}");
    }

    #[tokio::test]
    async fn a_project_whose_open_mrs_fail_still_paints_my_lists_and_says_so() {
        use wiremock::matchers::{method, path};
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_string(include_str!("../../forge/gitlab/fixtures/queue.json")))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let queues = queues(homes_on(&server, dir.path()));
        let (Incoming::Queue { sections, .. }, follow) = queues.load(Some("acme/widgets".into())).await.unwrap() else { panic!("a queue") };
        assert_eq!(sections.to_review.iter().map(|mr| mr.number).collect::<Vec<_>>(), [42]);
        let [Incoming::Failed { what: app::Failure::QueuePart, message }] = follow.as_slice() else { panic!("{follow:?}") };
        assert!(message.starts_with("the open MRs of acme/widgets did not load"), "{message}");
    }
}

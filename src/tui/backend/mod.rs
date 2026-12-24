//! The service behind the loop: the forge, the cache and the AI, answering actions off the event loop.
//! Each part holds what one concern needs; `Backend` puts them together for the action runner and opens agent sessions.
mod ai;
mod drafts;
mod files;
mod finished;
mod local_drafts;
mod other_space;
mod overviews;
mod plans;
mod prune;
mod queue;
mod reviews;
mod saves;

pub(super) use other_space::OtherSpace;
pub(super) use overviews::OverviewWriter;
pub(super) use plans::PlanReader;
pub(super) use saves::MrState;

use super::app::Incoming;
use super::lanes::Lanes;
use crate::agent::{Listing, Stop};
use crate::ai::typesafe::TypeSafe;
use crate::auth::HostOrigin;
use crate::blocking;
use crate::cache::Cache;
use crate::forge::{ClosingIssues, Forge, MrKey, ProjectPath, Where};
use crate::log::OrWarn as _;
use crate::review::Draft;
use ai::Ai;
use anyhow::{Context as _, Result, bail};
use drafts::Drafts;
use files::Files;
use queue::Queues;
use reviews::Reviews;
use saves::Saves;
use std::sync::Arc;

/// The forge and the cache of the host revu runs against, and of every other host I am logged in to.
/// Every part holds the same one behind an `Arc`: it is read only, and a part is cloned for each action.
#[derive(Clone)]
pub(super) struct Homes {
    pub(super) forge: Forge,
    pub(super) cache: Cache,
    /// The other hosts I am logged in to: every project's queue asks them too.
    pub(super) others: Vec<crate::ctx::Home>,
}

impl Homes {
    /// The forge an MR lives on: its own host's when the queue merged several.
    pub(super) fn forge_of(&self, key: &MrKey) -> Result<&Forge> {
        Ok(self.home_of(key)?.map_or(&self.forge, |home| &home.forge))
    }

    /// `call` on the forge `key` lives on.
    pub(super) async fn with_forge<T>(&self, key: &MrKey, call: impl AsyncFnOnce(&Forge) -> Result<T>) -> Result<T> {
        call(self.forge_of(key)?).await
    }

    fn cache_of(&self, key: &MrKey) -> Result<&Cache> {
        Ok(self.home_of(key)?.map_or(&self.cache, |home| &home.cache))
    }

    /// The cache of `key`'s host, to read from: a host revu cannot reach has nothing cached here.
    fn cache_to_read(&self, key: &MrKey) -> Option<&Cache> {
        self.cache_of(key).ok()
    }

    /// The hosts a queue of `scope` asks: the main one, and with no scope every other I am logged in to.
    fn forges_for(&self, scope: Option<&ProjectPath>) -> impl Iterator<Item = (Where, &Forge)> {
        let others = if scope.is_none() { self.others.as_slice() } else { &[] };
        std::iter::once((Where::Main, &self.forge)).chain(others.iter().map(|home| (Where::Other(home.host.clone()), &home.forge)))
    }

    pub(super) fn track_asker(&self) -> crate::track_store::Asker<'_> {
        crate::track_store::Asker { forge: &self.forge, cache: &self.cache, others: &self.others }
    }

    fn home_of(&self, key: &MrKey) -> Result<Option<&crate::ctx::Home>> {
        crate::ctx::home_of(&self.forge, &self.others, key)
    }
}

/// What startup read from the config and found on the machine.
pub(super) struct Setup {
    pub(super) fold_globs: Vec<crate::diff::fold::FoldGlob>,
    pub(super) watch_labels: Vec<String>,
    pub(super) rules: crate::forge::rules::Rules,
    pub(super) ready_command: Option<String>,
    pub(super) open: crate::config::Open,
    pub(super) checkout: Option<crate::open::Checkout>,
    /// Where the checkout keeps its plans.
    pub(super) plans: String,
    /// `[tracks] ai`, unless it is off.
    pub(super) overview_model: Option<String>,
    pub(super) jev: Option<TypeSafe>,
    pub(super) agent: Option<crate::agent::Agent>,
    pub(super) host_origin: HostOrigin,
    pub(super) notifier: crate::notify::Notifier,
    pub(super) clipboard: Option<crate::desktop::Clipboard>,
    pub(super) other_space: Option<OtherSpace>,
}

#[derive(Clone)]
pub(super) struct Backend {
    pub(super) homes: Arc<Homes>,
    pub(super) saves: Saves,
    pub(super) queues: Queues,
    pub(super) reviews: Reviews,
    pub(super) drafts: Drafts,
    pub(super) ai: Ai,
    pub(super) files: Files,
    pub(super) plans: PlanReader,
    pub(super) overviews: OverviewWriter,
    /// The agent whose sessions `a` opens, when `[agent]` is on.
    pub(super) agent: Option<crate::agent::Agent>,
    /// How the host revu started with was chosen.
    host_origin: HostOrigin,
    /// What shows the notification for an MR to review, and brings revu back on a click.
    pub(super) notifier: crate::notify::Notifier,
    /// What writes the system clipboard beside the loop's OSC 52 copy; with none (over ssh, none installed) that copy is the only one.
    pub(super) clipboard: Option<crate::desktop::Clipboard>,
    /// Where the palette finds the MRs of the other space.
    pub(super) other_space: Option<OtherSpace>,
    /// Two opens of one MR would each find no session and start one; shared by every clone so they wait.
    session_lanes: Lanes,
}

impl Backend {
    pub(super) fn new(homes: Homes, setup: Setup) -> Self {
        let homes = Arc::new(homes);
        let saves = Saves::new(Arc::clone(&homes));
        Self {
            queues: Queues {
                homes: Arc::clone(&homes),
                saves: saves.clone(),
                watch_labels: setup.watch_labels,
                rules: setup.rules,
                ready_command: setup.ready_command,
                sizes: Arc::default(),
            },
            reviews: Reviews {
                homes: Arc::clone(&homes),
                saves: saves.clone(),
                fold_globs: setup.fold_globs,
                opening: Arc::default(),
                ahead: reviews::LoadingAhead::default(),
            },
            drafts: Drafts { homes: Arc::clone(&homes), lanes: Lanes::default() },
            ai: Ai { homes: Arc::clone(&homes), jev: setup.jev },
            plans: PlanReader::new(Arc::clone(&homes), setup.checkout.clone(), setup.plans),
            files: Files::new(Arc::clone(&homes), setup.open, setup.checkout),
            overviews: OverviewWriter {
                homes: Arc::clone(&homes),
                shared: Cache::shared(),
                agent: setup.agent.clone(),
                model: setup.overview_model,
            },
            agent: setup.agent,
            host_origin: setup.host_origin,
            notifier: setup.notifier,
            clipboard: setup.clipboard,
            other_space: setup.other_space,
            session_lanes: Lanes::default(),
            saves,
            homes,
        }
    }

    /// Why `key` did not open, in the words a command says it. An MR of another host is on the host its row
    /// names, so it gets no hint to ask another.
    pub(super) fn with_host_hint(&self, key: &MrKey, err: anyhow::Error) -> anyhow::Error {
        let origin = if key.host.other().is_some() { HostOrigin::Named } else { self.host_origin };
        crate::ctx::with_host_hint(origin, err)
    }

    /// The agent session of `subject`, found or started, then on show in tmux or ready for the terminal.
    pub(super) async fn session(&self, subject: crate::agent::Subject, choice: crate::agent::Choice) -> Result<Incoming> {
        use crate::agent::{Choice, Outcome, Subject};
        let agent = self.agent.clone().context("agent sessions are off")?;
        let cache = self.homes.cache_of(subject.key())?.clone();
        let _lane = self.session_lanes.enter(subject.key()).await;
        let picked = if let Choice::Session(session) = &choice { Some(session.clone()) } else { None };
        blocking::run(move || {
            let opened = agent.open(&subject, &cache, choice)?;
            if let (Subject::Branch(branch), Some(session)) = (&subject, picked.filter(|_| !subject.key().is_local())) {
                crate::agent::mark_session_read(&cache, branch, &session, chrono::Utc::now()).or_warn("marking the session read");
            }
            Ok(match opened {
                Outcome::Pick(sessions) => Incoming::SessionPick { subject: Box::new(subject), sessions },
                Outcome::Shown(shown) => Incoming::Done(shown),
                Outcome::Handoff(handoff) => Incoming::SessionReady(handoff),
            })
        })
        .await
    }

    /// The agent's quick review of `mr`, written as the reader's drafts. An MR that holds drafts is refused: they may be
    /// the reader's, or a run before this one's, and a second run must not double them.
    pub(super) async fn quick_review(&self, mr: crate::agent::Mr) -> Result<Incoming> {
        let agent = self.agent.clone().context("the agent is off")?;
        let (key, forge) = (mr.key.clone(), self.homes.forge_of(&mr.key)?);
        if !forge.drafts(&key).await?.is_empty() {
            bail!("{} already has drafts: publish or delete them before a quick review", mr.fields.reference);
        }
        let (found, diffs, ClosingIssues { readable: issues, some_unread }) =
            tokio::try_join!(forge.mr(&key), forge.diffs(&key), async { Ok(issues_closed_by(forge, &key).await) })?;
        let review = crate::review::Review::new(found, &diffs, vec![], &[]);
        let kind = forge.kind();
        let drafts = blocking::run(move || agent.quick_review(&mr, &review, kind, &issues)).await?;
        let count = drafts.len();
        for (saved, draft) in drafts.into_iter().enumerate() {
            let stopped = || format!("the quick review wrote {saved} of {count} drafts");
            self.drafts.save(key.clone(), Box::new(draft)).await.with_context(stopped)?;
        }
        Ok(Incoming::QuickReviewed { key, drafts: count, some_issues_unread: some_unread })
    }

    /// `P` on a worktree: its drafts `drafts`, written as `message`, become the next turn of the session of `branch`,
    /// then leave the cache. The session lane is held first, as `a` holds it, so both find the same session.
    pub(super) async fn send_drafts(&self, branch: crate::agent::Branch, message: String, drafts: Vec<Draft>) -> Result<Incoming> {
        let agent = self.agent.clone().context("agent sessions are off")?;
        let key = branch.key.clone();
        let cache = self.homes.cache_of(&key)?.clone();
        let _lane = self.session_lanes.enter(&key).await;
        let deliver = blocking::run(move || agent.send(&branch, &cache, &message));
        let outcome = self.drafts.hand_over(&key, &drafts, deliver).await?;
        Ok(Incoming::DraftsSent { key, drafts: drafts.iter().filter_map(|draft| draft.id).collect(), outcome })
    }

    /// What every agent session is doing, read off the loop: the cache says which ones revu opened for `subjects`.
    pub(super) async fn watch_sessions(&self, subjects: Vec<crate::agent::Subject>) -> Result<Listing> {
        let agent = self.agent.clone().context("agent sessions are off")?;
        let homes = Arc::clone(&self.homes);
        let stop = Stop::default();
        let _stopped_with_this = stop.on_drop();
        blocking::run(move || Ok(Listing::new(agent.sessions(stop)?, &subjects, |key| homes.cache_to_read(key)))).await
    }
}

/// `work` with its own copy of `part` on tokio's blocking pool: the cache is plain file I/O, and
/// building a review parses every diff, marks its words and colours what the first screen shows.
pub(super) async fn run_blocking<P, T>(part: &P, work: impl FnOnce(&P) -> T + Send + 'static) -> Result<T>
where
    P: Clone + Send + 'static,
    T: Send + 'static,
{
    let part = part.clone();
    blocking::run(move || Ok(work(&part))).await
}

/// `run_blocking` for a cache read: a task that stopped is logged and reads as a miss.
pub(super) async fn read_cache<P, T>(part: &P, work: impl FnOnce(&P) -> T + Send + 'static) -> T
where
    P: Clone + Send + 'static,
    T: Default + Send + 'static,
{
    run_blocking(part, work).await.inspect_err(warn_stopped).unwrap_or_default()
}

/// A cache write on the blocking pool whose failure only costs a later fetch: logged as `what`, never handed back.
async fn write_cache<P>(what: &str, part: &P, work: impl FnOnce(&P) -> Result<()> + Send + 'static)
where
    P: Clone + Send + 'static,
{
    run_blocking(part, work).await.and_then(|written| written).or_warn(what);
}

/// The issues the MR closes, best effort: a review without them is worth more than none.
async fn issues_closed_by(forge: &Forge, key: &MrKey) -> ClosingIssues {
    let warn = |error: &anyhow::Error| tracing::warn!("the quick review goes on without the issues the MR closes: {error:#}");
    forge.closing_issues(key).await.inspect_err(warn).unwrap_or(ClosingIssues { readable: vec![], some_unread: true })
}

fn warn_stopped(error: &anyhow::Error) {
    tracing::warn!("{error:#}");
}

#[cfg(test)]
mod cache_shapes;
#[cfg(test)]
mod test_support;

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::cache::keys;
    use crate::tui::app::{Action, Failure};
    use test_support::{homes_in, homes_on};

    pub(super) fn backend(homes: Homes, host_origin: HostOrigin) -> Backend {
        let setup = Setup {
            fold_globs: vec![],
            watch_labels: vec![],
            rules: crate::forge::rules::Rules::default(),
            ready_command: None,
            open: crate::config::Open::default(),
            checkout: None,
            plans: "docs/plans".into(),
            overview_model: None,
            jev: None,
            agent: None,
            host_origin,
            notifier: crate::notify::Notifier::default(),
            clipboard: None,
            other_space: None,
        };
        Backend::new(homes, setup)
    }

    #[tokio::test]
    async fn opening_the_session_of_a_branch_marks_that_session_read() {
        use crate::agent::tests::{Script, WORKTREE, branch, claude};
        let dir = tempfile::tempdir().unwrap();
        let (agent, _script) = claude(Script::default(), std::path::Path::new("/revu-no-such-folder"), false);
        let homes = homes_in(dir.path());
        let cache = homes.cache.clone();
        let backend = Backend { agent: Some(agent), ..backend(homes, HostOrigin::Checkout) };
        let session = crate::agent::Session {
            id: "ab12cd34".into(),
            resume_id: "ab12cd34-0000".into(),
            name: "progress bar".into(),
            dir: WORKTREE.into(),
            live: true,
            state: None,
            started: None,
        };
        let on_branch = crate::agent::Branch { key: MrKey::new("acme/widgets", 0), ..branch() };
        let read = keys::read_session(&on_branch.key, &session.resume_id);
        assert!(cache.read::<crate::agent::ReadSession>(&read).is_none());
        let choice = crate::agent::Choice::Session(Box::new(session));
        backend.session(crate::agent::Subject::Branch(on_branch), choice).await.unwrap();
        assert!(cache.read::<crate::agent::ReadSession>(&read).is_some());
    }

    /// What the app is told when it opens `key` on `backend`.
    async fn open_failure(backend: &Backend, key: MrKey) -> String {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::tui::actions::spawn(Action::Open(key.clone()), backend, tx);
        match rx.recv().await {
            Some(Incoming::Failed { what: Failure::Open { key: failed }, message }) if failed == key => message,
            other => panic!("the open should fail: {other:?}"),
        }
    }

    #[tokio::test]
    async fn opening_an_mr_the_host_of_the_checkout_does_not_have_says_the_host_and_suggests_host() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        let backend = backend(homes_on(&server, dir.path()), HostOrigin::Checkout);
        assert_eq!(
            open_failure(&backend, MrKey::new("acme/widgets", 42)).await,
            "acme/widgets!42 was not found on 127.0.0.1 (the host of this checkout): pass --host to ask another forge"
        );
    }

    #[tokio::test]
    async fn opening_an_mr_of_a_host_with_no_login_says_so_and_never_asks_the_main_host() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        let backend = backend(homes_on(&server, dir.path()), HostOrigin::Checkout);
        let key = MrKey { host: Where::Other("gone.acme.test".into()), ..MrKey::new("acme/widgets", 42) };
        assert_eq!(open_failure(&backend, key).await, "not logged in to gone.acme.test: run `revu login gone.acme.test`");
        assert_eq!(server.received_requests().await.unwrap_or_default().len(), 0);
    }

    #[tokio::test]
    async fn opening_an_mr_another_host_does_not_have_does_not_suggest_host() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        let Homes { forge, cache, .. } = homes_on(&server, &dir.path().join("other"));
        let other = crate::ctx::Home { host: "gl.acme.test".into(), forge, cache };
        let backend = backend(Homes { others: vec![other], ..homes_in(&dir.path().join("main")) }, HostOrigin::Checkout);
        let key = MrKey { host: Where::Other("gl.acme.test".into()), ..MrKey::new("acme/widgets", 42) };
        assert_eq!(open_failure(&backend, key).await, "acme/widgets!42 was not found on 127.0.0.1, or this token cannot see it");
    }

    /// What the reader is told of `action`, which fails, and what the log keeps of it. `Falcon` stands for private words.
    async fn told_and_logged(backend: &Backend, action: Action) -> (String, String) {
        crate::log::capture::start();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::tui::actions::spawn(action, backend, tx);
        let Some(Incoming::Failed { message, .. }) = rx.recv().await else { panic!("it should fail") };
        (message, crate::log::capture::text())
    }

    #[tokio::test]
    async fn a_session_that_does_not_start_tells_the_reader_what_the_program_printed_and_not_the_log() {
        use crate::agent::tests::{Script, claude, mr};
        let dir = tempfile::tempdir().unwrap();
        let scripts = [
            Script::default().says("claude agents", "[]").fails("claude --bg", "Falcon\u{1b}[2J is busy"),
            Script::default().says("claude agents", "[]").says("claude --bg", "Falcon\u{1b}[2J is busy"),
            Script::default().fails("claude agents", "Falcon\u{1b}[2J is busy"),
        ];
        for script in scripts {
            let (agent, _) = claude(script, dir.path(), false);
            let backend = Backend { agent: Some(agent), ..backend(homes_in(dir.path()), HostOrigin::Named) };
            let action = Action::Session { subject: Box::new(crate::agent::Subject::Mr(mr())), choice: crate::agent::Choice::Find };
            let (told, logged) = told_and_logged(&backend, action).await;
            assert!(told.contains("Falcon") && !told.contains('\u{1b}'), "{told:?}");
            assert!(logged.contains("WARN") && !logged.contains("Falcon"), "{logged}");
        }
    }

    mod quick_review {
        use super::*;
        use crate::agent::tests::{Script, claude, mr};
        use test_support::{homes_on, mount_mr};
        use wiremock::matchers::{method, path, path_regex};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        const DRAFTS: &str = "/api/v4/projects/acme%2Fwidgets/merge_requests/42/draft_notes";

        fn reviewing(server: &MockServer, dir: &std::path::Path, findings: &serde_json::Value) -> (Backend, Arc<Script>) {
            let printed = serde_json::json!({"type": "result", "is_error": false, "structured_output": findings}).to_string();
            let (agent, script) = claude(Script::default().says("claude -p", &printed), dir, false);
            (Backend { agent: Some(agent), ..backend(homes_on(server, dir), HostOrigin::Named) }, script)
        }

        fn held_note(id: u64, note: &str) -> serde_json::Value {
            serde_json::json!({"id": id, "author_id": 1, "merge_request_id": 42, "note": note, "position": null})
        }

        async fn nothing_is_published(server: &MockServer) {
            Mock::given(method("POST"))
                .and(path_regex("bulk_publish|approve"))
                .respond_with(ResponseTemplate::new(204))
                .expect(0)
                .mount(server)
                .await;
        }

        #[tokio::test]
        async fn the_findings_become_drafts_on_the_forge_and_nothing_is_published() {
            let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
            mount_mr(&server, "2026-09-22T09:00:00Z", [1, 1, 1, 0, 3]).await;
            nothing_is_published(&server).await;
            Mock::given(method("POST"))
                .and(path(DRAFTS))
                .respond_with(ResponseTemplate::new(201).set_body_json(held_note(6, "saved")))
                .expect(2)
                .mount(&server)
                .await;
            let findings = serde_json::json!({"summary": "One risky line.", "findings": [
                {"path": "a.rs", "line": 1, "level": "should_fix", "title": "Why b?"},
            ]});
            let (backend, _) = reviewing(&server, dir.path(), &findings);
            let reviewed = backend.quick_review(mr()).await.unwrap();
            let wanted = Incoming::QuickReviewed { key: mr().key, drafts: 2, some_issues_unread: true };
            assert_eq!(reviewed, wanted, "the forge failed to list the issues: the review goes on and says so");
            let posted: Vec<serde_json::Value> = server
                .received_requests()
                .await
                .unwrap()
                .iter()
                .filter(|request| request.method == wiremock::http::Method::POST)
                .map(|request| serde_json::from_slice(&request.body).unwrap())
                .collect();
            assert_eq!(posted[0]["note"], "**Summary:** One risky line.");
            assert_eq!((posted[1]["note"].as_str(), posted[1]["position"]["new_line"].as_u64()), (Some("**Should fix:** Why b?"), Some(1)));
        }

        #[tokio::test]
        async fn the_agent_reads_the_issue_the_mr_closes() {
            let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
            mount_mr(&server, "2026-09-22T09:00:00Z", [1, 1, 1, 0, 2]).await;
            let issue = serde_json::json!({"iid": 7, "title": "Refund a payment", "description": "Try 3 times.",
                "confidential": false, "web_url": "https://gitlab.com/acme/widgets/-/issues/7"});
            Mock::given(method("GET"))
                .and(path("/api/v4/projects/acme%2Fwidgets/merge_requests/42/closes_issues"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([issue])))
                .mount(&server)
                .await;
            let project =
                serde_json::json!({"visibility": "private", "issues_access_level": "enabled", "merge_requests_access_level": "enabled"});
            Mock::given(method("GET"))
                .and(path("/api/v4/projects/acme%2Fwidgets"))
                .respond_with(ResponseTemplate::new(200).set_body_json(project))
                .mount(&server)
                .await;
            Mock::given(method("POST"))
                .and(path(DRAFTS))
                .respond_with(ResponseTemplate::new(201).set_body_json(held_note(6, "saved")))
                .mount(&server)
                .await;
            let (backend, script) = reviewing(&server, dir.path(), &serde_json::json!({"summary": "", "findings": [], "gaps": []}));
            let reviewed = backend.quick_review(mr()).await.unwrap();
            let wanted = Incoming::QuickReviewed { key: mr().key, drafts: 1, some_issues_unread: false };
            assert_eq!(reviewed, wanted, "it says no gap was found");
            let calls = script.calls();
            let input = calls.iter().find_map(|call| call.input.as_deref()).unwrap();
            assert!(input.contains("Source: acme/widgets#7\n\nRefund a payment\n\nTry 3 times."), "{input}");
        }

        #[tokio::test]
        async fn a_quick_review_that_fails_tells_the_reader_what_the_agent_printed_and_not_the_log() {
            let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
            mount_mr(&server, "2026-09-22T09:00:00Z", [3, 3, 3, 0, 3]).await;
            let script = |printed: &str| Script::default().says("claude -p", printed);
            let scripts = [
                Script::default().fails("claude -p", "Falcon is busy"),
                script(r#"{"is_error": true, "result": "Falcon is busy"}"#),
                script(r#"{"is_error": "Falcon is busy"}"#),
            ];
            for script in scripts {
                let (agent, _) = claude(script, dir.path(), false);
                let backend = Backend { agent: Some(agent), ..backend(homes_on(&server, dir.path()), HostOrigin::Named) };
                let (told, logged) = told_and_logged(&backend, Action::QuickReview(Box::new(mr()))).await;
                assert!(told.contains("Falcon is busy"), "{told}");
                assert!(logged.contains("QuickReview") && !logged.contains("Falcon"), "{logged}");
            }
        }

        #[tokio::test]
        async fn an_mr_that_holds_drafts_is_refused_before_the_agent_runs() {
            let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
            Mock::given(method("GET"))
                .and(path(DRAFTS))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([held_note(5, "from the last run")])))
                .mount(&server)
                .await;
            Mock::given(method("POST")).respond_with(ResponseTemplate::new(201)).expect(0).mount(&server).await;
            let (backend, script) = reviewing(&server, dir.path(), &serde_json::json!({"summary": "again", "findings": []}));
            let refused = backend.quick_review(mr()).await.unwrap_err().to_string();
            assert_eq!(refused, "!42 already has drafts: publish or delete them before a quick review");
            assert!(script.calls().is_empty(), "no worktree, no agent: {:?}", script.lines());
        }
    }

    #[tokio::test]
    async fn run_blocking_runs_the_work_with_the_part_and_hands_back_its_result() {
        let dir = tempfile::tempdir().unwrap();
        let homes = homes_in(dir.path());
        homes.cache.write(&keys::queue(None), &7_u32).unwrap();
        assert_eq!(run_blocking(&homes, |homes| homes.cache.read::<u32>(&keys::queue(None))).await.unwrap(), Some(7));
    }

    #[tokio::test]
    async fn a_cache_write_that_fails_is_logged_with_where_it_went() {
        crate::log::capture::start();
        let dir = tempfile::tempdir().unwrap();
        let taken = dir.path().join("taken");
        std::fs::write(&taken, "a file where the cache folder goes").unwrap();
        write_cache("caching the queue", &homes_in(&taken), |homes| homes.cache.write(&keys::queue(None), &7_u32)).await;
        let text = crate::log::capture::text();
        assert!(text.contains("WARN") && text.contains("caching the queue failed: writing ") && text.contains("taken/"), "{text}");
    }
}

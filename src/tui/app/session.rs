//! `a` and `:session`: the agent session of the MR, or on `revu local` the branch, under the cursor. The runner finds
//! or starts it; when several could be the one, or on `:session pick`, the search box lists them, a new one first.
use super::mr_here::MrHere;
use super::{Action, App};
use crate::agent::{Branch, Choice, Mr, Session, SessionState, Subject};
use crate::forge::QueueMr;
use crate::share::Fields;
use crate::tui::palette::{Candidate, Mode, Target};
use std::time::Duration;
use vtui::fuzzy;
use vtui::palette::MAX_SHOWN;

/// How often the queue asks what its sessions are doing: one listing on this machine, no request to the forge.
const SESSIONS_EVERY: Duration = Duration::from_secs(15);

const AGENT_OFF: &str = "the agent is off: set `[agent] enabled = true` in the config (docs/guides/agent.md)";

/// What a queue row's agent column shows, most pressing first, so the smallest of several is the one to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AgentMark {
    /// The session asks the reader something: the one mark that waits on them.
    Waiting,
    /// The quick review the reader asked for, `K`: it shows over the session's other states until it ends.
    Reviewing,
    Working,
    Done,
    Stopped,
}

impl From<SessionState> for AgentMark {
    fn from(state: SessionState) -> Self {
        match state {
            SessionState::Waiting => Self::Waiting,
            SessionState::Working => Self::Working,
            SessionState::Done => Self::Done,
            SessionState::Stopped => Self::Stopped,
        }
    }
}

/// The sessions the reader picks among, and what they are for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionPick {
    pub(crate) subject: Subject,
    pub(crate) sessions: Vec<Session>,
}

impl App {
    pub(super) fn open_session(&mut self, choice: Choice) -> Vec<Action> {
        let Some(subject) = self.agent_subject_or_say_why() else { return vec![] };
        let is_finished = self.note_if_finished(&subject);
        let choice = match choice {
            Choice::Find if is_finished => Choice::FindExisting,
            choice => choice,
        };
        self.toast(format!("looking for the session of {}…", subject.reference()));
        vec![Action::Session { subject: Box::new(subject), choice }]
    }

    /// Whether the MR of `subject` merged or closed, remembered for when the answer lands and when a session is picked.
    pub(super) fn note_if_finished(&mut self, subject: &Subject) -> bool {
        let reason = self.finished_reason_of(subject.key());
        self.finished_when_asked.remove(subject.key());
        self.finished_when_asked.extend(reason.map(|reason| (subject.key().clone(), reason)));
        self.finished_when_asked.contains_key(subject.key())
    }

    /// Why `subject` gets no new session: its MR is finished, or was when its session was asked for.
    fn why_no_new_session(&self, subject: &Subject) -> Option<String> {
        self.finished_reason_of(subject.key()).or_else(|| self.finished_when_asked.get(subject.key()).cloned())
    }

    /// `session`, asked for on `subject`.
    pub(super) fn choice_of(&self, session: Session, subject: &Subject) -> Choice {
        let session = Box::new(session);
        if self.why_no_new_session(subject).is_some() { Choice::ExistingSession(session) } else { Choice::Session(session) }
    }

    /// What the agent works on, `a` and `K` alike: what is under the cursor; a toast says why there is none.
    pub(super) fn agent_subject_or_say_why(&mut self) -> Option<Subject> {
        if !self.agent {
            self.toast(AGENT_OFF);
            return None;
        }
        let subject = self.session_subject();
        if subject.is_none() {
            self.say_no_mr_here();
        }
        subject
    }

    /// The branch of the open worktree, which its drafts are about; a toast says why there is none.
    pub(super) fn open_branch_or_say_why(&mut self) -> Option<Branch> {
        if !self.agent {
            self.toast(AGENT_OFF);
            return None;
        }
        let row = self.open.as_ref().and_then(|open| self.queue_mr(&open.key));
        let branch = row.map(|row| self.subject_of(row)).and_then(|subject| match subject {
            Subject::Branch(branch) => Some(branch),
            Subject::Mr(_) => None,
        });
        if branch.is_none() {
            self.toast("open a worktree first");
        }
        branch
    }

    /// What is under the cursor: the queue's row, or the open MR or worktree.
    fn session_subject(&self) -> Option<Subject> {
        match self.mr_here()? {
            MrHere::Row(row) => Some(self.subject_of(row)),
            MrHere::Open(open) if open.key.is_local() => self.queue_mr(&open.key).map(|row| self.subject_of(row)),
            MrHere::Open(open) => {
                let mr = &open.review.mr;
                let fields = Fields::from_mr(mr, self.hosts.kind_of(&open.key));
                Some(Subject::Mr(Mr { key: open.key.clone(), fields, target: mr.target_branch.clone(), mine: mr.mine }))
            }
        }
    }

    pub(super) fn subject_of(&self, row: &QueueMr) -> Subject {
        Subject::of_row(row, self.hosts.kind_of(&row.key()), self.me.on_row(row))
    }

    /// With `[agent]` on: what every session is doing, asked once for the queue and the tracks alike.
    pub(super) fn watch_sessions(&mut self) -> Option<Action> {
        let sections = self.sections.as_ref().filter(|_| self.agent)?;
        let subjects = sections.all().map(|row| self.subject_of(row)).collect();
        self.poll.sessions_due = Some(self.now + SESSIONS_EVERY);
        Some(Action::WatchSessions(subjects))
    }

    /// What the sessions are doing, asked again once it is due.
    pub(super) fn sessions_tick(&mut self) -> Option<Action> {
        self.poll.sessions_due.filter(|due| self.now >= *due)?;
        self.watch_sessions()
    }

    /// The more pressing of what the row's session is doing and its quick review while it runs.
    pub(crate) fn agent_mark(&self, row: &QueueMr) -> Option<AgentMark> {
        let key = row.key();
        let reviewing = self.is_quick_reviewing(&key).then_some(AgentMark::Reviewing);
        self.session_states.get(&key).copied().map(AgentMark::from).into_iter().chain(reviewing).min()
    }

    /// Whether the queue keeps a column for the session marks: only while some session has a state or a review runs.
    pub(crate) fn shows_sessions(&self) -> bool {
        !self.session_states.is_empty() || !self.quick_reviews.is_empty()
    }

    pub(super) fn offer_sessions(&mut self, subject: Subject, sessions: Vec<Session>) {
        if let Some(reason) = self.why_no_new_session(&subject).filter(|_| sessions.is_empty()) {
            return self.warn(format!("no session of {} to open: {reason}", subject.reference()));
        }
        self.session_pick = Some(Box::new(SessionPick { subject, sessions }));
        self.open_palette(Mode::Sessions);
    }

    /// The sessions that match what is typed, after a new one so `enter` alone starts it; a merged or closed MR gets no new one.
    pub(super) fn session_candidates(&self, typed: &str) -> Vec<Candidate> {
        let Some(pick) = &self.session_pick else { return vec![] };
        let new = self.why_no_new_session(&pick.subject).is_none().then(|| Candidate {
            label: format!("new session for {}", pick.subject.reference()),
            detail: String::new(),
            target: Target::Session(None),
        });
        let sessions = pick.sessions.iter().enumerate().map(|(index, session)| {
            let candidate =
                Candidate { label: session.name.clone(), detail: self.session_detail(session), target: Target::Session(Some(index)) };
            (session.name.clone(), candidate)
        });
        let matching = fuzzy::rank(typed, sessions).into_iter().map(|(_, candidate)| candidate);
        new.into_iter().chain(matching).take(MAX_SHOWN).collect()
    }

    fn session_detail(&self, session: &Session) -> String {
        let state = if session.live { "running" } else { "stopped" };
        let age = session.started.map(|at| crate::tui::ui::short_age((self.today - at).to_std().unwrap_or_default()));
        age.map_or_else(|| state.to_owned(), |age| format!("{state} · {age}"))
    }

    pub(super) fn pick_session(&mut self, index: Option<usize>) -> Vec<Action> {
        let Some(pick) = self.session_pick.take() else { return vec![] };
        let picked = index.and_then(|index| pick.sessions.get(index));
        let choice = picked.map_or(Choice::New, |session| self.choice_of(session.clone(), &pick.subject));
        vec![Action::Session { subject: Box::new(pick.subject), choice }]
    }

    /// Taken by the loop, which lends the terminal to the session.
    pub(crate) fn take_handoff(&mut self) -> Option<crate::agent::Handoff> {
        self.handoff.take()
    }

    /// Back from a session, whose state the reader likely changed: the marks are read again at once.
    pub(super) fn apply_session_left(&mut self, said: &str, outcome: Result<(), String>) {
        let watch = self.watch_sessions();
        self.composed.extend(watch);
        match outcome {
            Ok(()) => self.toast(format!("back from {said}")),
            Err(message) => self.warn(message),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::agent::tests::{REPO, Script, WORKTREE, branch, cache, claude};
    use crate::agent::{Call, Choice, Handoff, Outcome, Session, Subject};
    use crate::tui::app::test_support::*;
    use std::sync::Arc;

    fn with_agent(mut app: App) -> App {
        app.agent = true;
        app
    }

    fn session(id: &str, name: &str, live: bool) -> Session {
        Session {
            id: id.into(),
            resume_id: format!("{id}-0000"),
            name: name.into(),
            dir: "/code/widgets".into(),
            live,
            started: Some(today() - chrono::TimeDelta::hours(2)),
            state: None,
        }
    }

    fn queue_with_agent() -> App {
        let mut app = with_agent(app());
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: sections(), opened: HashMap::new(), cached: false });
        app
    }

    /// The subjects of every `WatchSessions` in `actions`, one list per read.
    fn state_reads(actions: &[Action]) -> Vec<Vec<MrKey>> {
        let reads = actions.iter().filter_map(|action| match action {
            Action::WatchSessions(subjects) => Some(subjects.iter().map(|subject| subject.key().clone()).collect()),
            _ => None,
        });
        reads.collect()
    }

    const NO_READ: [Vec<MrKey>; 0] = [];

    #[test]
    fn a_fresh_queue_asks_once_what_the_session_of_every_row_is_doing() {
        let mut app = queue_with_agent();
        let every_row: Vec<MrKey> = sections().all().map(QueueMr::key).collect();
        assert_eq!(state_reads(&app.take_actions()), [every_row]);
    }

    #[test]
    fn with_the_agent_off_the_queue_asks_no_session_state() {
        let mut app = with_queue();
        assert_eq!(state_reads(&app.take_actions()), NO_READ);
        app.now += Duration::from_mins(5);
        assert_eq!(state_reads(&app.tick()), NO_READ);
    }

    #[test]
    fn session_states_are_read_again_every_fifteen_seconds() {
        let mut app = queue_with_agent();
        app.take_actions();
        app.now += Duration::from_secs(14);
        assert_eq!(state_reads(&app.tick()), NO_READ);
        app.now += Duration::from_secs(1);
        assert_eq!(state_reads(&app.tick()).len(), 1);
        assert_eq!(state_reads(&app.tick()), NO_READ, "once per due date");
    }

    #[test]
    fn back_from_a_session_the_states_are_read_again_at_once() {
        let mut app = queue_with_agent();
        app.take_actions();
        app.apply(Incoming::SessionLeft { said: "the session of !42".into(), outcome: Ok(()) });
        assert_eq!(state_reads(&app.take_actions()).len(), 1);
    }

    #[test]
    fn snapshot_queue_with_a_session_in_each_state() {
        use crate::agent::SessionState::{Done, Stopped, Waiting, Working};
        let mut app = queue_with_agent();
        let keys: Vec<MrKey> = sections().all().map(QueueMr::key).collect();
        let states = [Waiting, Working, Done, Stopped];
        app.apply(sessions_in(keys.into_iter().zip(states)));
        app.queue_view.closed_sections.clear();
        app.now = app.started;
        insta::assert_snapshot!("queue_sessions", render(&mut app, 100, 18));
    }

    fn asked(actions: &[Action]) -> (&Subject, &Choice) {
        let [Action::Session { subject, choice }] = actions else { panic!("no session asked: {actions:?}") };
        (subject, choice)
    }

    fn asked_mr(actions: &[Action]) -> (&crate::agent::Mr, &Choice) {
        let (Subject::Mr(mr), choice) = asked(actions) else { panic!("not an MR: {actions:?}") };
        (mr, choice)
    }

    #[test]
    fn disabled_the_key_says_how_to_turn_it_on_and_asks_for_nothing() {
        let mut app = with_queue();
        assert_eq!(press(&mut app, "a"), [] as [Action; 0]);
        let toast = app.live_toast().unwrap().text.clone();
        assert!(toast.contains("[agent] enabled = true") && toast.contains("docs/guides/agent.md"), "{toast}");
        press(&mut app, ":session");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), [] as [Action; 0]);
    }

    #[test]
    fn in_the_queue_a_asks_for_the_session_of_the_selected_mr() {
        let mut app = with_agent(with_queue());
        app.queue_move(0);
        let selected = app.selected_mr().unwrap().clone();
        let actions = press(&mut app, "a");
        let (mr, choice) = asked_mr(&actions);
        assert_eq!(*choice, Choice::Find);
        assert_eq!((mr.key.clone(), mr.fields.url.as_str()), (selected.key(), selected.web_url.as_str()));
        assert_eq!((mr.fields.branch.as_str(), mr.target.as_str()), (selected.source_branch.as_str(), selected.target_branch.as_str()));
        assert_eq!(mr.mine, selected.author == "nina", "someone else's MR gets a plan only");
        assert!(app.live_toast().unwrap().text.starts_with("looking for the session of !"));
    }

    #[test]
    fn in_the_diff_in_zen_and_from_the_command_line_it_is_the_open_mr() {
        let mut app = with_agent(with_mr(|mr| Mr { mine: true, ..mr }));
        let open = Arc::clone(&app.open.as_ref().unwrap().review.mr);
        let actions = press(&mut app, "a");
        let (mr, _) = asked_mr(&actions);
        assert_eq!((mr.key.clone(), mr.fields.title.as_str(), mr.mine), (mr_key(), open.title.as_str(), true));
        assert_eq!((mr.fields.branch.as_str(), mr.target.as_str()), (open.source_branch.as_str(), open.target_branch.as_str()));
        press(&mut app, "zz");
        assert!(app.layout.zen);
        assert_eq!(asked(&press(&mut app, "a")).0.key(), &mr_key());
        press(&mut app, ":session");
        assert_eq!(asked(&app.handle_key(code(KeyCode::Enter))).0.key(), &mr_key());
    }

    #[test]
    fn the_compact_layout_reads_the_same_keys() {
        let mut app = with_agent(with_review());
        phone(&mut app);
        assert!(app.layout.is_compact());
        assert_eq!(asked(&press(&mut app, "a")).0.key(), &mr_key());
    }

    #[test]
    fn a_key_bound_to_session_does_what_a_g_does() {
        let mut app = with_agent(with_queue());
        app.keymap = keymap("[bind]\nsession = \"F\"\n");
        app.queue_move(0);
        assert_eq!(*asked(&press(&mut app, "F")).1, Choice::Find);
    }

    fn picking() -> App {
        let mut app = with_agent(with_queue());
        app.queue_move(0);
        let actions = press(&mut app, "a");
        let subject = asked(&actions).0.clone();
        let sessions = vec![session("11ve0000", "revu: nxt", true), session("01d00000", "widgets: cache", false)];
        app.apply(Incoming::SessionPick { subject: Box::new(subject), sessions });
        app
    }

    #[test]
    fn several_sessions_are_listed_under_a_new_one_with_their_state_and_age() {
        let mut app = picking();
        let palette = app.palette.clone().unwrap();
        assert_eq!(palette.mode, crate::tui::palette::Mode::Sessions);
        let rows: Vec<(String, String)> = app.palette_candidates(&palette).into_iter().map(|c| (c.label, c.detail)).collect();
        let reference = app.session_pick.as_ref().unwrap().subject.reference().to_owned();
        assert_eq!(
            rows,
            [
                (format!("new session for {reference}"), String::new()),
                ("revu: nxt".into(), "running · 2h".into()),
                ("widgets: cache".into(), "stopped · 2h".into()),
            ]
        );
        let screen = render(&mut app, 120, 30);
        assert!(
            screen.contains("sessions of this checkout") && screen.contains("● revu: nxt") && screen.contains("enter opens it"),
            "{screen}"
        );
    }

    #[test]
    fn another_list_of_sessions_opens_on_its_first_row() {
        let mut app = picking();
        app.handle_key(code(KeyCode::Down));
        let SessionPick { subject, sessions } = *app.session_pick.clone().unwrap();
        app.apply(Incoming::SessionPick { subject: Box::new(subject), sessions });
        assert_eq!(app.palette.unwrap().selected, 0);
    }

    #[test]
    fn enter_on_the_first_row_starts_a_new_session_and_on_another_opens_that_one() {
        let mut app = picking();
        let actions = app.handle_key(code(KeyCode::Enter));
        assert_eq!(*asked(&actions).1, Choice::New);
        assert!(app.palette.is_none() && app.session_pick.is_none());
        let mut app = picking();
        app.handle_key(code(KeyCode::Down));
        app.handle_key(code(KeyCode::Down));
        let actions = app.handle_key(code(KeyCode::Enter));
        assert_eq!(*asked(&actions).1, Choice::Session(Box::new(session("01d00000", "widgets: cache", false))));
    }

    #[test]
    fn typing_narrows_the_sessions_and_keeps_the_new_one_and_esc_asks_for_nothing() {
        let mut app = picking();
        press(&mut app, "cache");
        let labels = palette_labels(&app);
        assert_eq!(labels.len(), 2, "{labels:?}");
        assert_eq!(labels[1], "widgets: cache");
        assert_eq!(app.handle_key(code(KeyCode::Esc)), [] as [Action; 0]);
        assert!(app.palette.is_none());
    }

    #[test]
    fn session_pick_asks_for_the_list_of_the_open_mr() {
        let mut app = with_agent(with_review());
        press(&mut app, ":session pick");
        let actions = app.handle_key(code(KeyCode::Enter));
        let (mr, choice) = asked_mr(&actions);
        assert_eq!((&mr.key, choice), (&mr_key(), &Choice::List));
    }

    fn merged() -> App {
        with_agent(with_mr(|mr| Mr { state: crate::forge::MrState::Merged, ..mr }))
    }

    #[test]
    fn a_merged_mr_gets_no_quick_review() {
        for keys in ["K", ":review"] {
            let mut app = merged();
            assert_eq!((press_or_run(&mut app, keys), toast(&app)), (vec![], "cannot review: this MR is merged"), "{keys}");
            assert!(app.quick_reviews.is_empty(), "{keys}");
        }
    }

    #[test]
    fn a_merged_mr_opens_the_session_it_has_and_starts_none() {
        for keys in ["a", ":session"] {
            assert_eq!(*asked(&press_or_run(&mut merged(), keys)).1, Choice::FindExisting, "{keys}");
        }
    }

    #[test]
    fn the_sessions_listed_for_a_merged_mr_hold_no_new_one() {
        let mut app = merged();
        let subject = asked(&command(&mut app, ":session pick")).0.clone();
        app.apply(Incoming::SessionPick { subject: Box::new(subject.clone()), sessions: vec![session("11ve0000", "revu: nxt", true)] });
        assert_eq!(palette_labels(&app), ["revu: nxt"]);
        let picked = app.handle_key(code(KeyCode::Enter));
        assert_eq!(*asked(&picked).1, Choice::ExistingSession(Box::new(session("11ve0000", "revu: nxt", true))));
        app.apply(Incoming::SessionPick { subject: Box::new(subject), sessions: vec![] });
        assert_eq!((app.palette.is_none(), toast(&app)), (true, "no session of !42 to open: this MR is merged"));
    }

    #[test]
    fn a_merged_mr_gets_no_new_session_once_another_mr_shows() {
        let mut app = merged();
        let subject = asked(&press(&mut app, "a")).0.clone();
        let other = MrKey::new("acme/widgets", 43);
        app.open_key(other.clone());
        app.apply(Incoming::Review { key: other, review: Box::new(review()), cached: None });
        assert_eq!(app.finished_reason_of(&mr_key()), None, "nothing on screen says it any more");
        app.apply(Incoming::SessionPick { subject: Box::new(subject.clone()), sessions: vec![] });
        assert_eq!((app.palette.is_none(), toast(&app)), (true, "no session of !42 to open: this MR is merged"));
        app.apply(Incoming::SessionPick { subject: Box::new(subject), sessions: vec![session("11ve0000", "revu: nxt", true)] });
        assert_eq!(palette_labels(&app), ["revu: nxt"]);
    }

    #[test]
    fn tab_completes_session_pick() {
        let mut app = with_agent(with_queue());
        press(&mut app, ":session ");
        app.handle_key(code(KeyCode::Tab));
        assert_eq!(*asked(&app.handle_key(code(KeyCode::Enter))).1, Choice::List);
    }

    #[test]
    fn a_list_with_no_session_shows_only_the_new_one() {
        let mut app = picking();
        let subject = app.session_pick.take().unwrap().subject;
        let new = format!("new session for {}", subject.reference());
        app.apply(Incoming::SessionPick { subject: Box::new(subject), sessions: vec![] });
        let labels = palette_labels(&app);
        assert_eq!(labels, [new]);
    }

    #[test]
    fn the_session_of_a_branchs_own_worktree_is_on_screen_under_many_newer_ones_of_the_main_checkout() {
        let item = |id: &str, dir: &str, started: usize| json!({"id": id, "sessionId": id, "name": id, "cwd": dir, "kind": "background", "status": "idle", "startedAt": started});
        let newer = (1..=20).map(|n| item(&format!("main-{n}"), REPO, n));
        let listed: Vec<_> = std::iter::once(item("in-the-worktree", WORKTREE, 0)).chain(newer).collect();
        let script = Script::default()
            .says("claude agents", &json!(listed).to_string())
            .says("git worktree list", &format!("worktree {REPO}\nHEAD aaaa\n"));
        let (agent, _script) = claude(script, std::path::Path::new("/revu-no-such-folder/jobs"), false);
        let (_dir, cache) = cache();
        let subject = Subject::Branch(branch());
        let Outcome::Pick(sessions) = agent.open(&subject, &cache, Choice::List).unwrap() else { panic!("no list") };
        let mut app = with_agent(with_queue());
        app.apply(Incoming::SessionPick { subject: Box::new(subject), sessions });
        assert_eq!(palette_labels(&app)[..4], ["new session for feat/checkout", "in-the-worktree", "main-20", "main-19"]);
        assert!(render(&mut app, 120, 30).contains("● in-the-worktree"));
    }

    #[test]
    fn outside_tmux_the_loop_takes_the_session_once_and_the_way_back_is_said() {
        let mut app = with_agent(with_queue());
        let handoff = Handoff { call: Call::new(&["claude", "attach", "ab12cd34"]), said: "a new session for !42".into() };
        app.apply(Incoming::SessionReady(handoff.clone()));
        assert_eq!(app.take_handoff(), Some(handoff));
        assert_eq!(app.take_handoff(), None);
        app.apply(Incoming::SessionLeft { said: "a new session for !42".into(), outcome: Ok(()) });
        assert_eq!(app.live_toast().unwrap().text, "back from a new session for !42");
        app.apply(Incoming::SessionLeft { said: "a new session for !42".into(), outcome: Err("cannot run claude: not found".into()) });
        assert!(app.live_toast().unwrap().danger);
    }

    #[test]
    fn a_held_down_asks_once() {
        let mut app = with_agent(with_review());
        assert_eq!(press(&mut app, "aaa").len(), 1);
        app.now += Duration::from_secs(1);
        assert_eq!(asked(&press(&mut app, "a")).0.key(), &mr_key(), "a press after the key was let go asks again");
    }

    #[test]
    fn a_alone_asks_and_waits_for_no_second_key() {
        let mut app = with_agent(with_review());
        assert_eq!(asked(&press(&mut app, "a")).0.key(), &mr_key());
        assert_eq!(app.pending, None);
    }

    #[test]
    fn a_is_in_the_key_list_of_every_pane() {
        let mut app = with_agent(with_queue());
        press(&mut app, "?");
        assert!(render(&mut app, 120, 40).contains("the agent session of the MR"));
    }
}

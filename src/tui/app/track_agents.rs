//! The agents on the steps of the tracks: the listing they come from, their session, and what the reader read of them.
use super::{Action, App, Focus};
use crate::agent::{Branch, Choice, Listing, ProjectBranch, Subject, Watched};
use crate::forge::MrKey;
use crate::track::{AgentCounts, TrackStep};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// How soon the sessions are asked again once one with no MR was opened, which marks it read.
const READ_AGAIN: Duration = Duration::from_secs(3);

impl App {
    /// The sessions as just listed: the tracks are built again only when one changed.
    pub(super) fn take_sessions(&mut self, listing: Listing) {
        let last_read = latest_of(&self.agents_read, listing.last_read);
        if self.sessions != listing.sessions || self.agents_read != last_read {
            self.agents_read = last_read;
            self.show_sessions(listing.sessions);
        }
        let read = self.read_agent_on_screen();
        self.composed.extend(read);
    }

    fn show_sessions(&mut self, sessions: Vec<Arc<Watched>>) {
        let state_of = |watched: &Arc<Watched>| {
            let state = watched.state;
            watched.remembered_for.clone().into_iter().map(move |key| (key, state))
        };
        self.session_states = sessions.iter().flat_map(state_of).collect();
        self.sessions = sessions;
        self.rebuild_tracks();
    }

    /// Those that ask or work, on the steps of the tracks or on none.
    pub(crate) fn agent_counts(&self) -> AgentCounts {
        AgentCounts::new(&self.tracks.all, &self.sessions)
    }

    /// With the diff of an MR in front of the reader, what its agent did is read, and saved once.
    pub(super) fn read_agent_on_screen(&mut self) -> Option<Action> {
        let is_in_front = matches!(self.focus, Focus::Review | Focus::Side) && self.terminal_focused && self.still_loading().is_none();
        let key = self.open.as_ref().filter(|_| is_in_front)?.key.clone();
        if !self.tracks.has_unread_agent(&key, self.agents_read.get(&key).copied()) {
            return None;
        }
        self.agents_read.insert(key.clone(), self.today);
        self.rebuild_tracks();
        Some(Action::MarkAgentRead { key, at: self.today })
    }

    /// `a` and `:session`: on a step of a track, the session of the agent on it, else the one of the MR.
    pub(super) fn open_session_here(&mut self) -> Vec<Action> {
        if self.focus == Focus::Tracks && self.agent {
            if let Some(asked) = self.session_of_step() {
                return asked;
            }
            if let Some(why) = self.why_no_session() {
                self.toast(why);
                return vec![];
            }
        }
        self.open_session(Choice::Find)
    }

    /// The session of the agent the step under the cursor waits on, asked for; `None` with no agent there.
    pub(super) fn session_of_step(&mut self) -> Option<Vec<Action>> {
        let TrackStep { track, step } = self.tracks.step_here()?;
        let agent = step.agent_to_open()?;
        let session = agent.session().clone();
        let on_mr = step.mr_of(agent).map(|mr| self.subject_of(mr));
        let subject = on_mr.unwrap_or_else(|| {
            let of_step = || ProjectBranch { project: track.project.clone(), name: step.id.to_string() };
            let branch = agent.branch().cloned().unwrap_or_else(of_step);
            let key = branch.key_with_no_mr();
            Subject::Branch(Branch { key, name: branch.name, dir: session.dir.clone(), target: String::new() })
        });
        if matches!(subject, Subject::Branch(_)) {
            self.poll.sessions_due = Some(self.now + READ_AGAIN);
        }
        self.toast(format!("looking for the session of {}…", subject.reference()));
        self.note_if_finished(&subject);
        let choice = self.choice_of(session, &subject);
        Some(vec![Action::Session { subject: Box::new(subject), choice }])
    }

    /// With no agent and no MR on the step under the cursor, there is nothing to open.
    fn why_no_session(&self) -> Option<String> {
        let here = self.tracks.step_here().filter(|here| here.step.next_mr().is_none())?;
        let brief = if here.has_brief() { " · y copies its brief" } else { "" };
        Some(format!("no agent on {} yet{brief}", here.step.id))
    }
}

/// The later time of each MR: a listing asked before the reader read an MR does not know it.
fn latest_of(known: &HashMap<MrKey, DateTime<Utc>>, listed: HashMap<MrKey, DateTime<Utc>>) -> HashMap<MrKey, DateTime<Utc>> {
    listed.into_iter().fold(known.clone(), |mut latest, (key, at)| {
        latest.entry(key).and_modify(|known| *known = at.max(*known)).or_insert(at);
        latest
    })
}

#[cfg(test)]
mod tests {
    use crate::agent::SessionState::{Done, Stopped, Waiting, Working};
    use crate::agent::{Choice, ProjectBranch, SessionState, Subject, Watched};
    use crate::track::{Plan, Plans, fixture};
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;
    use crate::tui::marks;

    fn on_branch(name: &str, session: &str, state: SessionState) -> Watched {
        let branch = Some(ProjectBranch { project: "acme/widgets".into(), name: name.into() });
        Watched { branch, since: Some(today() - chrono::Duration::minutes(4)), ..fixture::session(session, state) }
    }

    fn asks_on_b() -> Watched {
        let asks = on_branch("rows-1", "stream the rows", Waiting);
        Watched { question: Some("One table for partial refunds, or two?".into()), ..asks }
    }

    fn sessions(watched: impl IntoIterator<Item = Watched>) -> Incoming {
        listing_of(watched.into_iter().map(Arc::new))
    }

    /// The bulk export plan with `watched` on its steps.
    fn plan_with(watched: impl IntoIterator<Item = Watched>) -> App {
        let mut app = on_plan();
        app.agent = true;
        app.apply(sessions(watched));
        app.take_actions();
        press(&mut app, "g");
        app
    }

    /// One agent in each state, and one on no step.
    fn plan_with_agents() -> App {
        plan_with([
            asks_on_b(),
            on_branch("bulk-export-c", "progress bar", Working),
            on_branch("bulk-export-d", "download link", Stopped),
            on_branch("bulk-export-p1", "bigger disk", Done),
            fixture::session("copy pass", Working),
        ])
    }

    /// The cursor on the first row of all tracks that holds `text`.
    fn on_row(app: &mut App, act: &str, step: &str) {
        let rows = app.tracks.rows();
        let is_there = |row: &TrackRow<'_>| matches!(row, TrackRow::Waiting(waiting) if waiting.next_move.words() == act && waiting.step.id.to_string() == step);
        let at = rows.iter().position(is_there).unwrap_or_else(|| panic!("no {act} {step}"));
        app.tracks.select(at);
    }

    /// On the page of the plan, on its step `id`.
    fn on_step(mut app: App, id: &str) -> App {
        app.handle_key(code(KeyCode::Enter));
        select_step(&mut app, id);
        app
    }

    /// The subject and the name of the session asked for.
    fn asked(actions: &[Action]) -> (&Subject, &str) {
        let [Action::Session { subject, choice: Choice::Session(session) }] = actions else { panic!("no session asked: {actions:?}") };
        (subject, &session.name)
    }

    #[test]
    fn the_agents_show_at_every_width() {
        insta::assert_snapshot!("agents_60", render(&mut plan_with_agents(), 60, 28));
        insta::assert_snapshot!("agents_110", render(&mut plan_with_agents(), 110, 24));
        insta::assert_snapshot!("agent_story_60", render(&mut on_step(plan_with_agents(), "B"), 60, 40));
        insta::assert_snapshot!("agent_story_110", render(&mut on_step(plan_with_agents(), "B"), 110, 40));
    }

    #[test]
    fn a_mark_keeps_its_own_colour_beside_the_name_of_its_step() {
        let mut app = plan_with_agents();
        app.now = app.started;
        let buffer = render_buffer(&mut app, 110, 24);
        let colour = |state: SessionState| marks::session(state.into()).style(&app.theme).fg.unwrap();
        assert_eq!((cell_after(&buffer, "B"), cell_after(&buffer, "C")), (colour(Waiting), colour(Working)));
    }

    /// The colour of the mark after the first ` id` of the blocks.
    fn cell_after(buffer: &ratatui::buffer::Buffer, id: &str) -> Color {
        let cells = buffer.content();
        let at = cells
            .windows(3)
            .position(|cells| cells[0].symbol() == " " && cells[1].symbol() == id && ["?", "»", "○", "◌"].contains(&cells[2].symbol()));
        cells[at.unwrap() + 2].fg
    }

    #[test]
    fn a_opens_the_session_on_the_step_for_its_own_mr_or_its_branch() {
        let pressed = press(&mut on_step(plan_with_agents(), "B"), "a");
        let (Subject::Mr(mr), "stream the rows") = asked(&pressed) else { panic!("{pressed:?}") };
        assert_eq!((mr.key.number, mr.mine), (420, true));
        let pressed = press(&mut on_step(plan_with_agents(), "C"), "a");
        let (Subject::Branch(branch), "progress bar") = asked(&pressed) else { panic!("{pressed:?}") };
        assert_eq!((branch.name.as_str(), branch.key.project.as_str()), ("bulk-export-c", "acme/widgets"));
    }

    #[test]
    fn of_several_sessions_a_opens_the_one_that_asks() {
        let later = Watched { since: Some(today()), ..on_branch("rows-1", "later", Working) };
        assert_eq!(asked(&press(&mut on_step(plan_with([later, asks_on_b()]), "B"), "a")).1, "stream the rows");
    }

    #[test]
    fn with_no_session_a_finds_the_one_of_the_mr_and_says_so_with_no_mr() {
        let pressed = press(&mut on_step(plan_with([]), "B"), "a");
        assert!(matches!(pressed.as_slice(), [Action::Session { choice: Choice::Find, .. }]), "{pressed:?}");
        let mut app = on_step(plan_with([]), "C");
        assert_eq!((press(&mut app, "a"), toast(&app)), (vec![], "no agent on C yet · y copies its brief"));
    }

    #[test]
    fn enter_opens_the_session_that_asks_and_the_diff_of_one_that_finished() {
        let mut app = plan_with_agents();
        on_row(&mut app, "answer agent", "B");
        assert_eq!(asked(&app.handle_key(code(KeyCode::Enter))).1, "stream the rows");
        on_row(&mut app, "read agent", "p1");
        assert_eq!(asked(&app.handle_key(code(KeyCode::Enter))).1, "bigger disk", "it has no MR to open");
    }

    #[test]
    fn the_status_row_says_what_the_agent_asks() {
        let mut app = plan_with_agents();
        on_row(&mut app, "answer agent", "B");
        let screen = render(&mut app, 130, 24);
        assert!(
            screen.lines().last().unwrap().contains("its agent waits for your answer · One table for partial refunds, or two?"),
            "{screen}"
        );
    }

    #[test]
    fn a_listing_with_no_change_builds_nothing() {
        let mut app = plan_with_agents();
        app.tracks.all.clear();
        app.apply(listing_of(app.sessions.clone()));
        assert_eq!(app.tracks.all, []);
    }

    #[test]
    fn opening_the_mr_reads_what_its_agent_did() {
        let draft = |mr: QueueMr| QueueMr { draft: true, ..mr };
        let mut app = on_tracks(Sections { mine: three_tracks().mine.into_iter().map(draft).collect(), ..Sections::default() });
        let done = Watched { remembered_for: vec![MrKey::new("acme/widgets", 411)], ..on_branch("x", "export", Done) };
        app.apply(sessions([done]));
        assert_eq!(unread(&app), 1);
        app.open_key(MrKey::new("acme/widgets", 411));
        app.apply(opened(MrKey::new("acme/widgets", 411)));
        assert_eq!((unread(&app), marked_read(&app.take_actions())), (0, vec![411]));
        app.apply(opened(MrKey::new("acme/widgets", 411)));
        assert_eq!(marked_read(&app.take_actions()), [] as [u64; 0], "read once");
    }

    /// How many rows ask to read an agent.
    fn unread(app: &App) -> usize {
        let is_unread = |row: &&TrackRow<'_>| matches!(row, TrackRow::Waiting(waiting) if waiting.next_move.words() == "read agent");
        app.tracks.rows().iter().filter(is_unread).count()
    }

    fn marked_read(actions: &[Action]) -> Vec<u64> {
        let marked = |action: &Action| if let Action::MarkAgentRead { key, .. } = action { Some(key.number) } else { None };
        actions.iter().filter_map(marked).collect()
    }

    /// All tracks over the loaded diff of !411, a draft of mine whose agent finished since.
    fn finished_behind_the_tracks() -> App {
        let draft = |mr: QueueMr| QueueMr { draft: true, ..mr };
        let mut app = on_tracks(Sections { mine: three_tracks().mine.into_iter().map(draft).collect(), ..Sections::default() });
        app.handle_key(code(KeyCode::Esc));
        let going = app.open_key(MrKey::new("acme/widgets", 411));
        app.after_input(going);
        app.apply(opened(MrKey::new("acme/widgets", 411)));
        app.show_all_tracks();
        app.apply(sessions([Watched { remembered_for: vec![MrKey::new("acme/widgets", 411)], ..on_branch("x", "export", Done) }]));
        app.take_actions();
        app
    }

    #[test]
    fn a_diff_refreshed_behind_the_tracks_reads_nothing() {
        let mut app = finished_behind_the_tracks();
        app.apply(opened(MrKey::new("acme/widgets", 411)));
        assert_eq!((unread(&app), marked_read(&app.take_actions())), (1, vec![]));
    }

    #[test]
    fn going_back_to_the_loaded_diff_reads_what_its_agent_did_once() {
        let mut app = finished_behind_the_tracks();
        let back = app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.focus, marked_read(&back), unread(&app)), (Focus::Review, vec![411], 0));
        assert_eq!(marked_read(&press(&mut app, "j")), [] as [u64; 0]);
    }

    #[test]
    fn a_listing_asked_before_the_mr_was_read_does_not_bring_it_back() {
        let mut app = finished_behind_the_tracks();
        app.handle_key(code(KeyCode::Esc));
        app.apply(listing_of(app.sessions.clone()));
        assert_eq!(unread(&app), 0);
    }

    #[test]
    fn a_diff_left_for_another_mr_still_loading_is_not_read() {
        let mut app = finished_behind_the_tracks();
        let going = app.open_key(MrKey::new("acme/widgets", 1521));
        let sent = app.after_input(going);
        app.apply(listing_of(app.sessions.clone()));
        assert_eq!((marked_read(&sent), marked_read(&app.take_actions()), unread(&app)), (vec![], vec![], 1));
    }

    #[test]
    fn an_agent_that_finishes_while_i_am_in_another_window_is_read_when_i_come_back() {
        let mut app = finished_behind_the_tracks();
        let finished = app.sessions.clone();
        app.apply(sessions([]));
        app.handle_key(code(KeyCode::Esc));
        app.terminal_focus(false);
        app.apply(listing_of(finished));
        assert_eq!((marked_read(&app.take_actions()), unread(&app)), (vec![], 1));
        assert_eq!((marked_read(&app.focus_gained()), unread(&app)), (vec![411], 0));
    }

    #[test]
    fn an_answer_row_opens_the_agent_that_waits_there_not_one_that_waits_elsewhere() {
        let failed = three_tracks();
        let keys: Vec<MrKey> = failed.mine.iter().map(QueueMr::key).collect();
        let mut app = on_tracks(failed);
        app.agent = true;
        let later = today() + chrono::Duration::hours(1);
        let shared = Watched { remembered_for: keys[..2].to_vec(), since: Some(later), ..on_branch("x", "shared", Waiting) };
        let own = Watched { remembered_for: vec![keys[1].clone()], ..on_branch("y", "own", Waiting) };
        app.apply(sessions([shared, own]));
        let opened = |app: &mut App, number: u64| {
            on_row(app, "answer agent", &format!("!{number}"));
            asked(&app.handle_key(code(KeyCode::Enter))).1.to_owned()
        };
        assert_eq!((opened(&mut app, keys[0].number), opened(&mut app, keys[1].number)), ("shared".into(), "own".into()));
    }

    #[test]
    fn the_session_command_opens_the_session_of_the_step_too() {
        let mut app = on_step(plan_with_agents(), "C");
        press(&mut app, ":session");
        assert_eq!(asked(&app.handle_key(code(KeyCode::Enter))).1, "progress bar");
    }

    #[test]
    fn a_step_an_agent_took_is_not_one_to_start_on_the_card_nor_on_the_page() {
        let plan = Plan::parse(PLAN, include_str!("../../track/fixtures/bulk-export-plan.md")).unwrap().with_my_change(true);
        let mut app = on_tracks(Sections::default());
        app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans: vec![plan] })));
        press(&mut app, "g");
        let start = |app: &mut App| render(app, 110, 24).matches("3 can start").count();
        assert_eq!(start(&mut app), 2, "in the title and on the card");
        app.apply(sessions([on_branch("bulk-export-p1", "disk", Working)]));
        assert_eq!(render(&mut app, 110, 24).matches("2 can start").count(), 2);
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.tracks.step_here().unwrap().step.id.to_string(), "B");
    }

    #[test]
    fn the_help_lists_the_marks_of_the_agents_once_there_are_some() {
        let lists = |app: &App| app.legend().iter().any(|mark| mark.means == marks::session(Waiting.into()).means);
        assert_eq!([plan_with([]), plan_with_agents()].map(|app| lists(&app)), [false, true]);
        assert_eq!([plan_with([]), plan_with_agents()].map(|app| lists(&on_step(app, "B"))), [false, true]);
    }

    #[test]
    fn enter_opens_the_agent_not_read_yet_of_two_that_finished_on_a_branch() {
        let older = Some(today() - chrono::Duration::hours(1));
        let read = Watched { read_at: Some(today()), ..on_branch("bulk-export-c", "one", Done) };
        let mut app = plan_with([read, Watched { since: older, ..on_branch("bulk-export-c", "two", Done) }]);
        on_row(&mut app, "read agent", "C");
        assert_eq!(asked(&app.handle_key(code(KeyCode::Enter))).1, "two");
    }

    #[test]
    fn an_agent_with_no_mr_is_read_once_its_session_was_opened_until_it_finishes_again() {
        let done = on_branch("bulk-export-c", "progress bar", Done);
        let mut app = plan_with([done.clone()]);
        on_row(&mut app, "read agent", "C");
        app.poll.sessions_due = None;
        assert_eq!(asked(&app.handle_key(code(KeyCode::Enter))).1, "progress bar");
        assert!(app.poll.sessions_due.is_some(), "asked again, as opening it reads it");
        let waits = |app: &App| app.tracks.rows().iter().filter(|row| matches!(row, TrackRow::Waiting(_))).count();
        let read_at = Some(today());
        app.apply(sessions([Watched { read_at, ..done.clone() }]));
        assert_eq!(waits(&app), 1, "the merge of B alone");
        app.apply(sessions([Watched { read_at, since: Some(today() + chrono::Duration::minutes(1)), ..done }]));
        assert_eq!(waits(&app), 2);
    }
}

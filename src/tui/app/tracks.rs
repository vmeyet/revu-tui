//! All tracks, `-`: the tracks of the queue as a page of their own, and the way there and back.
use super::{Action, App, Focus, MrKey};
use crate::act::{Act, Pane};
use crate::forge::{QueueMr, SizeAt};
use crate::track::{self, Plans, Stage, Startable, Step, StepId, Track, TrackId, Waiting, Who};
use crossterm::event::KeyEvent;
use std::collections::HashSet;

/// The tracks of the queue on screen, built again only when a queue or the plans land, and the cursor over their rows.
#[derive(Debug, Default)]
pub(crate) struct Tracks {
    all: Vec<Track>,
    /// Those of the checkout, once read; boxed since every `App` carries them.
    plans: Option<Box<Plans>>,
    /// Kept by identity, so the rows may move under it; `None` until the page shows a row.
    cursor: Option<RowId>,
    pub(crate) scroll: usize,
}

/// Where the cursor is, whatever row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RowId {
    Track(TrackId),
    Waiting(TrackId, StepId),
    Startable(TrackId, StepId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackRow<'a> {
    Track(&'a Track),
    /// A step that waits on me, under WAITS ON YOU.
    Waiting(Waiting<'a>),
    /// A step nobody started, under CAN START.
    Startable(Startable<'a>),
}

/// How far a step went and who holds it back, which its block says by its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepMark {
    Merged,
    Me,
    Others,
    CanStart,
    /// For a step it needs.
    Waits,
    Blocked,
}

/// How the reader came to the diff or to the tracks, so `esc` goes back one stop and never in a circle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Route {
    #[default]
    FromQueue,
    TracksToDiff,
    DiffToTracks,
}

impl StepMark {
    pub(crate) fn from_step(step: &Step) -> Self {
        match (step.stage, step.turn.as_ref().map(|turn| &turn.who)) {
            (Stage::Merged, _) => Self::Merged,
            (Stage::CanStart, _) => Self::CanStart,
            (Stage::Waits, _) => Self::Waits,
            (Stage::Blocked, _) => Self::Blocked,
            (Stage::Draft | Stage::InReview, Some(Who::Me { .. })) => Self::Me,
            (Stage::Draft | Stage::InReview, Some(Who::Step { .. })) => Self::Waits,
            (Stage::Draft | Stage::InReview, Some(Who::People { .. } | Who::Pipeline | Who::Nobody) | None) => Self::Others,
        }
    }
}

impl<'a> TrackRow<'a> {
    fn id(self) -> RowId {
        match self {
            Self::Track(track) => RowId::Track(track.id.clone()),
            Self::Waiting(Waiting { track, step, .. }) => RowId::Waiting(track.id.clone(), step.id.clone()),
            Self::Startable(Startable { track, step }) => RowId::Startable(track.id.clone(), step.id.clone()),
        }
    }

    fn is_at(self, id: &RowId) -> bool {
        match (self, id) {
            (Self::Track(track), RowId::Track(id)) => track.id == *id,
            (Self::Waiting(waiting), RowId::Waiting(track, step)) => waiting.track.id == *track && waiting.step.id == *step,
            (Self::Startable(startable), RowId::Startable(track, step)) => startable.track.id == *track && startable.step.id == *step,
            (Self::Track(_) | Self::Waiting(_) | Self::Startable(_), _) => false,
        }
    }

    /// The step `enter` opens: the row's own, else the one of the track that waits on me first, else its first open one.
    fn step(self) -> Option<&'a Step> {
        match self {
            Self::Waiting(waiting) => Some(waiting.step),
            Self::Startable(startable) => Some(startable.step),
            Self::Track(track) => {
                let on_me = track::waits_on_me(std::slice::from_ref(track)).first().map(|waiting| waiting.step);
                on_me.or_else(|| track.steps.iter().find(|step| step.turn.is_some()))
            }
        }
    }
}

impl Tracks {
    /// The tracks, then the steps that wait on me, the most pressing first, then the ones that can start.
    pub(crate) fn rows(&self) -> Vec<TrackRow<'_>> {
        let waiting = track::waits_on_me(&self.all).into_iter().map(TrackRow::Waiting);
        let startable = track::can_start(&self.all).into_iter().map(TrackRow::Startable);
        self.all.iter().map(TrackRow::Track).chain(waiting).chain(startable).collect()
    }

    pub(crate) fn selected(&self) -> usize {
        self.selected_in(&self.rows())
    }

    pub(crate) fn selected_in(&self, rows: &[TrackRow<'_>]) -> usize {
        self.cursor.as_ref().and_then(|id| rows.iter().position(|row| row.is_at(id))).unwrap_or_default()
    }

    pub(super) fn select(&mut self, index: usize) {
        self.cursor = self.rows().get(index).map(|row| row.id());
    }

    /// The first row has the cursor until the reader moves it, whatever a refresh puts above it.
    fn rest_cursor(&mut self) {
        if self.cursor.is_none() {
            self.select(0);
        }
    }

    fn select_track_of(&mut self, key: &MrKey) {
        let holds = |track: &&Track| track.steps.iter().flat_map(Step::open_mrs).any(|mr| mr.key() == *key);
        if let Some(track) = self.all.iter().find(holds) {
            self.cursor = Some(RowId::Track(track.id.clone()));
        }
    }

    /// Fresh tracks under the same cursor; when its row left, the cursor takes the row now in its place.
    /// A track goes by its base MR, so once that one merged the cursor follows the MRs left to the track's new id.
    fn replace(&mut self, tracks: Vec<Track>) {
        let at = self.selected();
        let before = std::mem::replace(&mut self.all, tracks);
        if let Some(renamed) = self.renamed_row(&before) {
            self.cursor = Some(renamed);
        }
        let rows = self.rows();
        let is_gone = self.cursor.as_ref().is_some_and(|id| !rows.iter().any(|row| row.is_at(id)));
        if is_gone && !rows.is_empty() {
            self.cursor = Some(rows[at.min(rows.len() - 1)].id());
        }
    }

    /// The cursor's row under the id its track has now, when the MRs of that track are still in one.
    fn renamed_row(&self, before: &[Track]) -> Option<RowId> {
        let cursor = self.cursor.as_ref()?;
        let (RowId::Track(id) | RowId::Waiting(id, _) | RowId::Startable(id, _)) = cursor;
        if self.all.iter().any(|track| track.id == *id) {
            return None;
        }
        let keys = |track: &Track| track.steps.iter().flat_map(Step::open_mrs).map(QueueMr::key).collect::<HashSet<_>>();
        let known = keys(before.iter().find(|track| track.id == *id)?);
        let track = self.all.iter().find(|track| !keys(track).is_disjoint(&known))?.id.clone();
        Some(match cursor {
            RowId::Track(_) => RowId::Track(track),
            RowId::Waiting(_, step) => RowId::Waiting(track, step.clone()),
            RowId::Startable(_, step) => RowId::Startable(track, step.clone()),
        })
    }

    /// The sizes counted since the queue landed; no row moves, as nothing else of a track reads them.
    pub(super) fn take_sizes(&mut self, sizes: &[SizeAt]) {
        for mr in self.all.iter_mut().flat_map(|track| &mut track.steps).flat_map(|step| &mut step.mrs).map(|member| &mut member.mr) {
            mr.size = mr.size.or_else(|| mr.awaiting_size().and_then(|head| SizeAt::find(sizes, &head)));
        }
    }

    /// The MR `enter` opens from the cursor's row, with why it is that one's turn.
    fn next_mr(&self) -> Option<(&QueueMr, &str)> {
        let rows = self.rows();
        let step = rows.get(self.selected_in(&rows))?.step()?;
        let turn = step.turn.as_ref()?;
        Some((step.open_mrs().find(|mr| mr.key() == turn.mr)?, &turn.why))
    }

    /// The step under the cursor when nobody started it.
    fn startable(&self) -> Option<Startable<'_>> {
        let rows = self.rows();
        match rows.get(self.selected_in(&rows))? {
            TrackRow::Startable(startable) => Some(*startable),
            TrackRow::Track(_) | TrackRow::Waiting(_) => None,
        }
    }
}

impl App {
    /// The plans as last read: the tracks are built again only when they changed.
    pub(super) fn take_plans(&mut self, plans: Plans) {
        if self.tracks.plans.as_deref() != Some(&plans) {
            self.tracks.plans = Some(Box::new(plans));
            self.rebuild_tracks();
        }
    }

    /// After anything the tracks are made of changed: the queue, the plans, the scope, or who I am.
    pub(super) fn rebuild_tracks(&mut self) {
        let sections = self.sections.as_ref().filter(|_| !self.is_local());
        let plans = self.tracks.plans.as_deref().filter(|plans| plans.is_told_by(self.scope().as_ref()));
        let tracks = sections.map(|sections| track::from_queue(sections, &self.hosts, &self.me, plans)).unwrap_or_default();
        self.tracks.replace(tracks);
        if self.focus == Focus::Tracks {
            self.tracks.rest_cursor();
        }
    }

    /// The MR a list has under its cursor: the one `enter` opens from the tracks, else the queue's row.
    pub(super) fn listed_mr(&self) -> Option<&QueueMr> {
        match self.focus {
            Focus::Tracks => self.tracks.next_mr().map(|(mr, _)| mr),
            Focus::Queue | Focus::Review | Focus::Side => self.selected_mr(),
        }
    }

    /// `!42: it can merge`, for the status row of the tracks.
    pub(crate) fn turn_reason(&self) -> Option<String> {
        if let Some(Startable { step, .. }) = self.tracks.startable() {
            return Some(format!("{}: nobody started it, y copies its brief", step.id));
        }
        self.tracks.next_mr().map(|(mr, why)| format!("{}: {why}", self.hosts.reference(&mr.key())))
    }

    /// `-`: from an MR up to its track, or to the tracks as they were left when it is in none.
    pub(super) fn zoom_out(&mut self) -> Vec<Action> {
        if self.focus == Focus::Tracks {
            self.did_nothing();
            return vec![];
        }
        if let Some(key) = self.mr_to_zoom_out_of() {
            self.tracks.select_track_of(&key);
        }
        self.show_all_tracks()
    }

    fn mr_to_zoom_out_of(&self) -> Option<MrKey> {
        match self.focus {
            Focus::Queue => match self.queue_rows().get(self.queue_selected)? {
                super::QueueRow::Mr(mr) | super::QueueRow::Stacked(mr) => Some(mr.key()),
                super::QueueRow::Stack { mrs, .. } => mrs.first().map(|mr| mr.key()),
                super::QueueRow::Section { .. } | super::QueueRow::Project { .. } => None,
            },
            Focus::Review | Focus::Side => self.shown_key().cloned(),
            Focus::Tracks => None,
        }
    }

    pub(super) fn show_all_tracks(&mut self) -> Vec<Action> {
        self.route = match self.focus {
            Focus::Tracks => self.route,
            Focus::Review | Focus::Side if self.route != Route::TracksToDiff => Route::DiffToTracks,
            Focus::Queue | Focus::Review | Focus::Side => Route::FromQueue,
        };
        let released = if self.layout.zen { self.leave_zen() } else { vec![] };
        self.mention_note = None;
        self.tracks.rest_cursor();
        self.focus = Focus::Tracks;
        released
    }

    /// The keys go to the diff, which remembers the list it was opened from.
    pub(super) fn go_to_diff(&mut self) {
        self.route = match self.focus {
            Focus::Queue => Route::FromQueue,
            Focus::Tracks => Route::TracksToDiff,
            Focus::Review | Focus::Side => self.route,
        };
        self.focus = Focus::Review;
    }

    /// Out of the diff, back to the list it was opened from.
    pub(super) fn leave_diff(&mut self) {
        self.focus = if self.route == Route::TracksToDiff { Focus::Tracks } else { Focus::Queue };
        self.route = Route::FromQueue;
    }

    /// The keys reached the queue, whichever way: there is nothing left to go back to.
    pub(super) fn forget_route_on_the_queue(&mut self) {
        if self.focus == Focus::Queue {
            self.route = Route::FromQueue;
        }
    }

    fn leave_tracks(&mut self) {
        let has_diff = self.shown_key().is_some();
        self.focus = if self.route == Route::DiffToTracks && has_diff { Focus::Review } else { Focus::Queue };
        self.route = Route::FromQueue;
    }

    pub(super) fn open_from_tracks(&mut self) -> Vec<Action> {
        let Some(key) = self.listed_mr().map(QueueMr::key) else {
            self.did_nothing();
            return vec![];
        };
        self.select_in_queue(&key);
        self.open_key(key)
    }

    /// The link of the MR `enter` opens, else what to tell whoever builds the step.
    fn copy_from_tracks(&mut self) -> Vec<Action> {
        if let Some(mr) = self.listed_mr() {
            return vec![Action::copy_link(mr.web_url.clone())];
        }
        let copied = self.tracks.startable().and_then(|Startable { track, step }| {
            Some(Action::Copy { text: track.brief(step)?, done: format!("copied the brief of {}", step.id) })
        });
        if copied.is_none() {
            self.did_nothing();
        }
        copied.into_iter().collect()
    }

    pub(super) fn handle_tracks_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(act) = self.act_here(Pane::Tracks, key) else { return vec![] };
        let page = self.drawn.list_rows.len().saturating_sub(1).max(1);
        let (act, page) = match act {
            Act::PageDown => (Act::FullPageDown, page.div_ceil(2)),
            Act::PageUp => (Act::FullPageUp, page.div_ceil(2)),
            act => (act, page),
        };
        let rows = self.tracks.rows();
        let (selected, last) = (self.tracks.selected_in(&rows), rows.len().saturating_sub(1));
        if let Some(row) = super::keys::moved_row(act, selected, last, page) {
            self.tracks.select(row);
            return vec![];
        }
        match act {
            Act::Open => return self.open_from_tracks(),
            Act::Refresh => return self.refresh_queue(),
            Act::OpenBrowser => return self.listed_mr().map(|mr| vec![Action::OpenUrl(mr.web_url.clone())]).unwrap_or_default(),
            Act::CopyLink => return self.copy_from_tracks(),
            Act::Back => self.leave_tracks(),
            _ => self.did_nothing(),
        }
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::TrackRow;
    use crate::forge::{MergeVerdict, Size, Where};
    use crate::track::Plans;
    use crate::tui::app::test_support::*;
    use ratatui::style::Modifier;

    /// An MR of the `name` stack, its `at`th from the base, that changed `days` ago.
    fn stacked(number: u64, author: &str, title: &str, (name, at): (&str, u64), days: i64) -> QueueMr {
        let branch = |at: u64| if at == 0 { "main".to_owned() } else { format!("{name}-{at}") };
        let mr = crate::track::fixture::mr(number, author, &branch(at), &branch(at - 1));
        QueueMr {
            title: title.into(),
            updated_at: today() - chrono::Duration::days(days),
            size: Some(Size { files: 3, additions: 180, deletions: 31 }),
            web_url: format!("https://gitlab.com/acme/widgets/-/merge_requests/{number}"),
            ..mr
        }
    }

    fn mergeable(mr: QueueMr) -> QueueMr {
        QueueMr { merge_verdict: MergeVerdict::Mergeable, ..mr }
    }

    /// Three tracks: mine, whose base can merge; one with wide characters in a long name, whose top waits for my review;
    /// one with nothing on me.
    fn three_tracks() -> Sections {
        let export = |at: u64, title: &str| stacked(410 + at, "nina", title, ("export", at), 2);
        let sync = |at: u64| stacked(1520 + at, "lea", &format!("feat: sync the calendar, part {at}"), ("sync", at), 6);
        Sections {
            mine: vec![
                mergeable(export(1, "feat: export a report of any size")),
                mergeable(export(2, "feat: show the progress of the export")),
                QueueMr { draft: true, ..export(3, "feat: send the export by mail") },
                QueueMr { pipeline: Some(PipelineStatus::Failed), ..export(4, "feat: export to CSV") },
            ],
            to_review: vec![stacked(
                72,
                "omar",
                "fix: retry the 請求書 upload when the network drops in the middle of it",
                ("upload", 2),
                1,
            )],
            open: [
                vec![stacked(71, "omar", "fix: 請求書 upload keeps the 日本語 file name of every invoice sent", ("upload", 1), 4)],
                (1..=9).map(sync).collect(),
            ]
            .concat(),
            ..Sections::default()
        }
    }

    fn on_tracks(sections: Sections) -> App {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        press(&mut app, "-");
        assert_eq!(app.focus, Focus::Tracks);
        app
    }

    fn many_tracks(count: u64) -> Sections {
        let pair =
            |at: u64| [1, 2].map(|step| stacked(at * 10 + step, "lea", &format!("feat: part {at}"), (&format!("many{at}"), step), 3));
        Sections { open: (1..=count).flat_map(pair).collect(), ..Sections::default() }
    }

    fn opened(key: MrKey) -> Incoming {
        Incoming::Review { key, review: Box::new(review()), cached: None }
    }

    /// The MR `enter` would open.
    fn next(app: &App) -> Option<u64> {
        app.tracks.next_mr().map(|(mr, _)| mr.number)
    }

    #[test]
    fn all_tracks_at_every_width() {
        let mut app = on_tracks(three_tracks());
        insta::assert_snapshot!("tracks_60", render(&mut app, 60, 40));
        insta::assert_snapshot!("tracks_110", render(&mut app, 110, 28));
        insta::assert_snapshot!("tracks_170", render(&mut app, 170, 28));
    }

    #[test]
    fn a_block_takes_the_colour_of_who_moves_its_step() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        let theme = app.theme;
        let buffer = render_buffer(&mut app, 110, 28);
        let colour = |text: &str| cell_of(&buffer, text).fg;
        assert_eq!((colour("!411"), colour("!412"), colour("!1521")), (theme.warn, theme.faded, theme.accent));
        assert_eq!(cell_of(&buffer, "▒▒▒▒").fg, theme.warn);
        assert!(cell_of(&buffer, "export a report").modifier.contains(Modifier::BOLD), "the cursor's track");
    }

    const PLAN: &str = "docs/plans/bulk-export-plan.md";

    /// The bulk export plan, with an MR of mine that does its step B and can merge.
    fn on_plan() -> App {
        let plan = crate::track::Plan::parse(PLAN, include_str!("../../track/fixtures/bulk-export-plan.md")).unwrap();
        let rows =
            QueueMr { description: format!("Plan: {PLAN}#B"), ..mergeable(stacked(420, "nina", "feat: stream the rows", ("rows", 1), 1)) };
        let mut app = on_tracks(Sections { mine: vec![rows], open: many_tracks(1).open, ..Sections::default() });
        app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans: vec![plan] })));
        press(&mut app, "g");
        app
    }

    #[test]
    fn a_plan_shows_how_far_it_went_what_it_is_for_and_what_can_start() {
        let mut app = on_plan();
        insta::assert_snapshot!("plan_60", render(&mut app, 60, 24));
        insta::assert_snapshot!("plan_110", render(&mut app, 110, 20));
    }

    #[test]
    fn a_block_takes_the_colour_of_how_far_its_step_went() {
        let mut app = on_plan();
        let theme = app.theme;
        let buffer = render_buffer(&mut app, 110, 20);
        let colour = |text: &str| cell_of(&buffer, text).fg;
        assert_eq!((colour("███"), colour("▒▒▒"), colour("▪")), (theme.success, theme.warn, theme.link));
        assert_eq!((colour(" E "), colour("start  ")), (theme.danger, theme.link));
    }

    #[test]
    fn a_step_nobody_started_opens_nothing_and_y_copies_its_brief() {
        let mut app = on_plan();
        press(&mut app, "G");
        assert!(render(&mut app, 110, 20).lines().last().unwrap().contains("C: nobody started it, y copies its brief"));
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!((press(&mut app, "o"), app.focus), (vec![], Focus::Tracks));
        let copied = press(&mut app, "y");
        let [Action::Copy { text, done }] = copied.as_slice() else { panic!("{copied:?}") };
        assert!(text.ends_with(&format!("Plan: {PLAN}#C")), "{text}");
        assert_eq!(done, "copied the brief of C");
    }

    #[test]
    fn an_mr_that_leaves_a_plan_for_another_does_not_take_the_cursor_with_it() {
        let read = |path: &str| {
            let steps = "## Steps\n- [ ] **A. One.**\n- [ ] **B. Two.**\n";
            crate::track::Plan::parse(path, steps).unwrap().with_my_change(true)
        };
        let on = |path: &str| {
            let mr = QueueMr { description: format!("Plan: {path}#A"), ..stacked(420, "lea", "feat: one", ("rows", 1), 1) };
            Sections { open: vec![mr], ..Sections::default() }
        };
        let mut app = on_tracks(on("docs/plans/one.md"));
        let plans = vec![read("docs/plans/one.md"), read("docs/plans/two.md")];
        app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans })));
        app.tracks.select_track_of(&MrKey::new("acme/widgets", 420));
        let before = app.tracks.cursor.clone();
        app.apply(queue_answer(Some("acme/widgets"), on("docs/plans/two.md"), false));
        assert_eq!(app.tracks.cursor, before);
    }

    #[test]
    fn the_plans_of_a_checkout_leave_the_list_of_another_project() {
        let mut app = on_plan();
        app.project = Some("acme/gadgets".into());
        app.rebuild_tracks();
        assert!(app.tracks.all.iter().all(|track| track.plan.is_none()));
    }

    #[test]
    fn plans_read_again_with_no_change_build_nothing() {
        let mut app = on_plan();
        let plans = app.tracks.plans.clone().unwrap();
        app.tracks.all.clear();
        app.apply(Incoming::Plans(plans));
        assert_eq!(app.tracks.all, []);
    }

    #[test]
    fn a_queue_with_no_stack_says_what_makes_a_track() {
        let mut app = with_queue();
        press(&mut app, "-");
        assert!(render(&mut app, 60, 20).contains("no track yet · a plan with steps, or two stacked MRs"));
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!(press(&mut app, "jkGoy"), vec![]);
    }

    #[test]
    fn before_the_queue_lands_the_page_says_it_is_reading_it() {
        let mut app = app();
        press(&mut app, "-");
        assert!(render(&mut app, 60, 20).contains("reading the queue…"));
        app.apply(Incoming::Failed { what: Failure::Queue, message: "offline".into() });
        assert!(render(&mut app, 60, 20).contains("the queue did not load · r to retry"));
        assert_eq!(press(&mut app, "r"), vec![Action::LoadQueue { scope: None, from_cache: false }]);
    }

    #[test]
    fn enter_opens_the_step_that_waits_on_me_first_else_the_first_open_one() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        assert_eq!(next(&app), Some(411), "the merge");
        press(&mut app, "j");
        assert_eq!(next(&app), Some(72), "the review, above a step that is not mine");
        press(&mut app, "j");
        assert_eq!(next(&app), Some(1521), "nothing on me: its first step");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(MrKey::new("acme/widgets", 1521))]);
        assert_eq!(app.focus, Focus::Review);
    }

    #[test]
    fn o_and_y_take_the_link_of_the_mr_enter_opens() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "G");
        let url = format!("https://gitlab.com/acme/widgets/-/merge_requests/{}", next(&app).unwrap());
        assert_eq!(press(&mut app, "o"), vec![Action::OpenUrl(url.clone())]);
        assert_eq!(press(&mut app, "y"), vec![Action::Copy { text: url.clone(), done: format!("copied {url}") }]);
    }

    #[test]
    fn the_status_row_says_why_the_mr_waits() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        assert!(render(&mut app, 110, 28).lines().last().unwrap().contains("!411: it can merge"));
    }

    #[test]
    fn esc_from_a_diff_opened_here_comes_back_to_the_same_row_then_to_the_queue() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "GG");
        let row = app.tracks.selected();
        let key = app.listed_mr().unwrap().key();
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(key));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.focus, app.tracks.selected()), (Focus::Tracks, row));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn up_from_a_diff_and_back_goes_to_the_diff_then_to_the_queue() {
        let mut app = with_review();
        press(&mut app, "-");
        assert_eq!(app.focus, Focus::Tracks);
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Review);
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn up_from_a_diff_opened_here_never_makes_esc_go_in_a_circle() {
        let mut app = on_tracks(three_tracks());
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "-");
        assert_eq!(app.focus, Focus::Tracks);
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn an_mr_opened_from_the_queue_after_the_tracks_goes_back_to_the_queue() {
        let mut app = on_tracks(three_tracks());
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "h");
        assert_eq!(app.focus, Focus::Queue);
        app.handle_key(code(KeyCode::Enter));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn left_from_a_diff_with_no_queue_beside_it_goes_back_to_the_tracks() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 60, 40);
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "h");
        assert_eq!(app.focus, Focus::Tracks);
    }

    #[test]
    fn a_stop_on_the_queue_forgets_the_diff_was_opened_from_the_tracks() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        let key = app.listed_mr().unwrap().key();
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(key));
        press(&mut app, "h");
        assert_eq!(app.focus, Focus::Queue);
        press(&mut app, "zz");
        app.handle_key(code(KeyCode::Esc));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn up_lands_on_the_track_of_the_mr_under_the_keys() {
        let selected = |app: &App| match app.tracks.rows()[app.tracks.selected()] {
            TrackRow::Track(track) => track.steps[0].id.to_string(),
            TrackRow::Waiting(_) | TrackRow::Startable(_) => panic!("a track"),
        };
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        app.queue_selected = stack_row_of(&app, 1521);
        press(&mut app, "-");
        assert_eq!(selected(&app), "!1521", "from its folded stack in the queue");
        app.open_key(MrKey::new("acme/widgets", 72));
        press(&mut app, "-");
        assert_eq!(selected(&app), "!71", "from a diff");
        app.open_key(MrKey::new("acme/widgets", 999));
        press(&mut app, "-");
        assert_eq!(selected(&app), "!71", "an MR in no track leaves the cursor");
    }

    fn stack_row_of(app: &App, number: u64) -> usize {
        app.queue_rows().iter().position(|row| matches!(row, QueueRow::Stack { mrs, .. } if mrs[0].number == number)).unwrap()
    }

    #[test]
    fn the_cursor_stays_on_its_step_when_a_refresh_moves_the_rows() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "G");
        let before = next(&app);
        let reviewed = Sections { to_review: vec![], ..three_tracks() };
        app.apply(queue_answer(Some("acme/widgets"), reviewed, false));
        assert_eq!(next(&app), before, "one track and one waiting step less above it");
    }

    #[test]
    fn a_refresh_that_puts_a_track_on_top_leaves_the_cursor_on_the_first_one_shown() {
        let mut app = with_review();
        press(&mut app, "-");
        let sections = |sections| Incoming::Queue { scope: None, me: "nina".into(), sections, opened: HashMap::new(), cached: false };
        app.apply(sections(Sections { open: three_tracks().open, ..Sections::default() }));
        let before = next(&app);
        app.apply(sections(three_tracks()));
        assert_eq!((next(&app), app.tracks.selected() > 0), (before, true));
    }

    #[test]
    fn a_step_that_no_longer_waits_leaves_the_cursor_on_the_row_that_took_its_place() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "gjjj");
        assert_eq!(next(&app), Some(411), "the first waiting step");
        let mut merged = three_tracks();
        merged.mine.remove(0);
        app.apply(queue_answer(Some("acme/widgets"), merged, false));
        assert!(matches!(app.tracks.rows()[app.tracks.selected()], TrackRow::Waiting(_)));
        assert_eq!(app.tracks.selected(), 3);
    }

    #[test]
    fn a_track_whose_base_merged_keeps_the_cursor_on_it_and_on_its_waiting_steps() {
        let mut merged = three_tracks();
        merged.mine.remove(0);
        merged.mine[0].merge_verdict = MergeVerdict::Unknown;
        for (keys, before, after) in [("g", 411, 414), ("gjjjjj", 414, 414)] {
            let mut app = on_tracks(three_tracks());
            press(&mut app, keys);
            assert_eq!(next(&app), Some(before));
            app.apply(queue_answer(Some("acme/widgets"), merged.clone(), false));
            assert_eq!(next(&app), Some(after));
            assert_ne!(app.tracks.selected(), keys.len() - 1, "the rows moved under the cursor");
        }
    }

    #[test]
    fn the_cursor_waits_for_its_track_while_the_queue_loads_again() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "gj");
        let before = next(&app);
        app.sections = None;
        app.rebuild_tracks();
        assert_eq!(next(&app), None);
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        assert_eq!(next(&app), before);
    }

    #[test]
    fn more_tracks_than_fit_scroll_with_the_cursor() {
        let mut app = on_tracks(many_tracks(30));
        let top = render(&mut app, 110, 20);
        press(&mut app, "G");
        let bottom = render(&mut app, 110, 20);
        let last = app.tracks.rows().last().and_then(|row| row.step()).unwrap().id.to_string();
        assert!(bottom.contains(&last) && bottom != top, "{bottom}");
        assert_eq!(app.drawn.list_rows.last().map(|row| row.index), Some(29));
    }

    #[test]
    fn a_page_moves_by_the_tracks_on_screen_so_none_is_skipped() {
        let mut app = on_tracks(many_tracks(50));
        press(&mut app, "g");
        render(&mut app, 110, 30);
        let last_shown = app.drawn.list_rows.last().unwrap().index;
        app.handle_key(code(KeyCode::PageDown));
        assert_eq!(app.tracks.selected(), last_shown);
        app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(app.tracks.selected(), last_shown - last_shown.div_ceil(2));
    }

    #[test]
    fn a_track_with_more_steps_than_fit_counts_the_rest() {
        let steps = (1..=30).map(|at| stacked(100 + at, "lea", "feat: long", ("long", at), 3)).collect();
        let mut app = on_tracks(Sections { open: steps, ..Sections::default() });
        for (width, more) in [(60, "… 25 more"), (110, "… 24 more"), (170, "… 21 more")] {
            let screen = render(&mut app, width, 20);
            assert!(screen.contains(more), "{more}: {screen}");
        }
    }

    #[test]
    fn a_click_picks_a_row_and_a_second_click_opens_it() {
        let mut app = on_tracks(three_tracks());
        assert_eq!(click_row(&mut app, List::Tracks, 2), vec![]);
        assert_eq!((app.tracks.selected(), app.focus), (2, Focus::Tracks));
        assert_eq!(click_row(&mut app, List::Tracks, 2), vec![Action::Open(MrKey::new("acme/widgets", 1521))]);
    }

    #[test]
    fn the_wheel_moves_one_row_a_notch() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        render(&mut app, 110, 28);
        wheel(&mut app, true, 50, 10);
        assert_eq!(app.tracks.selected(), 1);
        wheel(&mut app, false, 50, 10);
        assert_eq!(app.tracks.selected(), 0);
    }

    #[test]
    fn the_command_opens_the_tracks_from_a_diff() {
        let mut app = with_review();
        press(&mut app, ":tracks");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.focus, Focus::Tracks);
    }

    #[test]
    fn up_from_zen_leaves_zen() {
        let mut app = with_review();
        press(&mut app, "zz-");
        assert!(!app.layout.zen && app.focus == Focus::Tracks);
    }

    #[test]
    fn worktrees_have_no_tracks() {
        let mut app = local_app();
        let before = app.focus;
        press(&mut app, "-");
        assert_eq!(app.focus, before);
    }

    #[test]
    fn keys_that_act_on_an_mr_take_the_one_of_the_row_and_never_the_hidden_diff() {
        let mut app = with_review();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: three_tracks(), opened: HashMap::new(), cached: false });
        app.share_targets = vec![share_target(None)];
        press(&mut app, "-Y");
        assert_eq!(app.sharing.take().unwrap().fields.reference, "!411");
    }

    #[test]
    fn a_command_on_the_open_diff_is_refused_while_the_tracks_hide_it() {
        let mut app = with_review();
        press(&mut app, "-");
        for command in ["approve", "publish", "threads", "commits", "view"] {
            press(&mut app, &format!(":{command}"));
            app.handle_key(code(KeyCode::Enter));
            assert_eq!(app.live_toast().unwrap().text, "open the MR first", "{command}");
            assert_eq!(app.focus, Focus::Tracks, "{command}");
        }
    }

    #[test]
    fn a_size_that_lands_reaches_the_mr_of_its_step() {
        let mut sections = three_tracks();
        let waiting = QueueMr { size: None, head: Some("c0ffee".into()), ..sections.mine[0].clone() };
        let at = waiting.awaiting_size().unwrap();
        sections.mine[0] = waiting;
        let mut app = on_tracks(sections);
        let size = Size { files: 1, additions: 2, deletions: 1 };
        app.apply(Incoming::Sizes(vec![SizeAt { mr: at, size }]));
        press(&mut app, "g");
        assert_eq!(app.listed_mr().unwrap().size, Some(size));
    }

    #[test]
    fn an_mr_that_fails_to_open_does_not_take_the_reader_off_the_tracks() {
        let mut app = on_tracks(three_tracks());
        let key = app.listed_mr().unwrap().key();
        app.handle_key(code(KeyCode::Enter));
        app.handle_key(code(KeyCode::Esc));
        app.apply(Incoming::Failed { what: Failure::Open { key }, message: "offline".into() });
        assert_eq!(app.focus, Focus::Tracks);
    }

    #[test]
    fn an_mr_that_fails_to_open_does_not_take_the_reader_off_the_queue() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        let key = app.listed_mr().unwrap().key();
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "h");
        app.apply(Incoming::Failed { what: Failure::Open { key }, message: "offline".into() });
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn the_status_row_of_the_tracks_says_nothing_of_a_search_in_the_hidden_diff() {
        let mut app = with_review();
        press(&mut app, "/a");
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "-");
        assert!(!render(&mut app, 110, 28).contains("next, previous"));
    }

    #[test]
    fn a_comment_the_forge_refused_opens_no_box_under_the_tracks() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        press(&mut app, "why");
        let posted = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SUPER));
        let [Action::Post { key, to, .. }] = posted.as_slice() else { panic!("{posted:?}") };
        press(&mut app, "-");
        app.apply(Incoming::Failed { what: Failure::Post { key: key.clone(), to: to.clone() }, message: "offline".into() });
        assert!(app.input.is_none() && app.focus == Focus::Tracks);
    }

    #[test]
    fn a_track_on_another_host_opens_there() {
        let there = |mr: QueueMr| QueueMr { host: Where::Other("github.com".into()), ..mr };
        let sections = Sections { open: many_tracks(1).open.into_iter().map(there).collect(), ..Sections::default() };
        let mut app = on_tracks(sections);
        let opened = app.handle_key(code(KeyCode::Enter));
        assert!(matches!(opened.as_slice(), [Action::Open(key)] if key.host == Where::Other("github.com".into())), "{opened:?}");
    }
}

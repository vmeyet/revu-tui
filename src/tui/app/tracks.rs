//! The tracks of the queue: all of them, and the one the reader opened, on its page or beside a diff.
use super::keys::moved_row;
use super::mouse::NOTCH_ROWS;
use super::track_overview::OverviewAsks;
use super::track_page::GuessRow;
use super::track_rows::{self, RowId, TrackRow};
use super::track_scores::StepScores;
use super::trail::Zoom;
use super::zen::Walk;
use super::{Action, App, Focus, List, MrKey, TrackPage};
use crate::act::{Act, Pane};
use crate::forge::{QueueMr, SizeAt};
use crate::track::{GraphRow, Guess, Memory, Move, Origin, Plans, Step, StepId, Track, TrackField, TrackId, TrackStep};
use chrono::{DateTime, Utc};
use crossterm::event::KeyEvent;
use std::collections::HashSet;
use vtui::toward::Toward;

/// The tracks of the queue on screen, built again only when a queue or the plans land, and the cursor over their rows.
#[derive(Debug, Default)]
pub(crate) struct Tracks {
    pub(super) all: Vec<Track>,
    /// Those of the checkout, once read; boxed since every `App` carries them.
    plans: Option<Box<Plans>>,
    /// What the cache remembers of them; `None` until it was read.
    pub(super) memory: Option<Box<Memory>>,
    /// Of the queue they are made of.
    pub(super) origin: Origin,
    /// How many times the forge was asked about the MRs that left; the last answer is the one that counts.
    pub(super) last_ask: u64,
    /// Boxed as `plans` is.
    pub(super) scores: Box<StepScores>,
    pub(super) overviews: OverviewAsks,
    /// Kept by identity, so the rows may move under it; `None` until the page shows a row.
    cursor: Option<RowId>,
    /// The archive lists its tracks.
    pub(super) is_archive_open: bool,
    pub(crate) scroll: usize,
    /// The MRs the cards of the last frame name.
    pub(crate) named_on_cards: Vec<MrKey>,
    pub(super) showing: Showing,
    /// The track last opened, kept while all tracks show so going back in finds its step; boxed as `plans` is.
    opened: Option<Box<TrackPage>>,
}

/// How the tracks show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Showing {
    #[default]
    All,
    Track,
    /// One track beside the diff of one of its MRs, in the queue's place.
    Beside,
}

impl Tracks {
    /// Before another queue takes the place of this one: it has a memory of its own.
    pub(super) fn forget(&mut self) {
        (self.memory, self.origin, self.overviews.awaits_unlisted) = (None, Origin::Cache, false);
    }

    pub(crate) fn rows(&self) -> Vec<TrackRow<'_>> {
        track_rows::rows_of(&self.all, self.is_archive_open)
    }

    /// The track the reader opened, while one shows; `None` too once it left the queue.
    pub(crate) fn page(&self) -> Option<(&Track, &TrackPage)> {
        self.opened_track().filter(|_| self.shows_one())
    }

    pub(crate) fn page_mut(&mut self) -> Option<&mut TrackPage> {
        let shows_one = self.shows_one();
        self.opened.as_deref_mut().filter(|_| shows_one)
    }

    pub(crate) fn shows_one(&self) -> bool {
        self.showing != Showing::All
    }

    pub(crate) fn is_beside_the_diff(&self) -> bool {
        self.showing == Showing::Beside
    }

    pub(super) fn scroll_story(&mut self, toward: Toward) {
        if let Some(page) = self.page_mut() {
            page.story_scroll =
                if toward == Toward::Next { page.story_scroll + NOTCH_ROWS } else { page.story_scroll.saturating_sub(NOTCH_ROWS) };
        }
    }

    pub(super) fn opened_track(&self) -> Option<(&Track, &TrackPage)> {
        let page = self.opened.as_deref()?;
        Some((self.all.iter().find(|track| track.id == page.id)?, page))
    }

    /// The row under the cursor of the page that shows.
    pub(crate) fn selected(&self) -> usize {
        match self.showing {
            Showing::All => self.selected_in(&self.rows()),
            Showing::Track | Showing::Beside => self.page().map(|(track, page)| page.selected(track)).unwrap_or_default(),
        }
    }

    fn last_row(&self) -> usize {
        let rows = match self.showing {
            Showing::All => self.rows().len(),
            Showing::Track | Showing::Beside => self.page().map_or(0, |(track, page)| page.rows(track)),
        };
        rows.saturating_sub(1)
    }

    pub(crate) fn selected_in(&self, rows: &[TrackRow<'_>]) -> usize {
        self.cursor.as_ref().and_then(|id| rows.iter().position(|row| row.is_at(id))).unwrap_or_default()
    }

    pub(super) fn select(&mut self, index: usize) {
        match self.showing {
            Showing::All => self.cursor = self.rows().get(index).map(|row| row.id()),
            Showing::Track | Showing::Beside => self.select_step(index),
        }
    }

    /// The cursor of the opened track on the row `index` of its graph.
    fn select_step(&mut self, index: usize) {
        let Some(page) = self.opened.as_deref_mut() else { return };
        if let Some(track) = self.all.iter().find(|track| track.id == page.id) {
            page.select(index, track);
        }
    }

    /// The first row has the cursor until the reader moves it, whatever a refresh puts above it.
    pub(super) fn rest_cursor(&mut self) {
        if self.cursor.is_none() {
            self.cursor = self.rows().first().map(|row| row.id());
        }
    }

    /// Opens the track the cursor's row names, on the row's own step or the one it was left on; `false` on a row that is an MR
    /// to open.
    fn open_under_cursor(&mut self) -> bool {
        let rows = self.rows();
        let (track, step) = match rows.get(self.selected_in(&rows)).filter(|_| self.showing == Showing::All) {
            Some(TrackRow::Mine(track) | TrackRow::Other(track) | TrackRow::Archived(track)) => (*track, None),
            Some(TrackRow::Startable(TrackStep { track, step })) => (*track, Some(step.id.clone())),
            Some(TrackRow::Waiting(_) | TrackRow::Archive { .. }) | None => return false,
        };
        let left_there = self.opened.as_ref().is_some_and(|page| page.id == track.id);
        if step.is_some() || !left_there {
            self.opened = Some(Box::new(TrackPage::new(track, step)));
        }
        true
    }

    /// Opens the track of the MR `key` on its step, the one already under the cursor when it does several; `false` when it
    /// is in no track.
    pub(super) fn open_on_mr(&mut self, key: &MrKey) -> bool {
        if self.select_mr(key) {
            return true;
        }
        let Some((track, step)) = self.all.iter().find_map(|track| Some((track, track.steps.iter().find(|step| step.has_mr(key))?))) else {
            return false;
        };
        self.opened = Some(Box::new(TrackPage::new(track, Some(step.id.clone()))));
        true
    }

    /// The cursor of the opened track on a step of the MR `key`, the one it is on first; `false` when no step has it.
    pub(super) fn select_mr(&mut self, key: &MrKey) -> bool {
        let Some((track, page)) = self.opened_track() else { return false };
        let is_guessed = page.guess_in(track).is_some_and(|row| row.guess.mr.key() == *key);
        if is_guessed || page.step_in(track).is_some_and(|step| step.has_mr(key)) {
            return true;
        }
        let Some(row) = page.graph.rows.iter().position(|row| track.steps[row.step].has_mr(key)) else { return false };
        self.select_step(row);
        true
    }

    /// The way through the track beside the diff, in the order its graph draws the open MRs, each once, and the one that shows
    /// even once it merged; `None` with no track there. It starts at the step under the cursor.
    pub(super) fn walk_beside_the_diff(&self, shown: Option<&MrKey>) -> Option<Walk> {
        let (track, page) = self.page().filter(|_| self.is_beside_the_diff())?;
        let mrs_of = |rows: &[GraphRow]| {
            let mut seen = HashSet::new();
            let members = rows.iter().flat_map(|row| &track.steps[row.step].mrs);
            let keys = members.map(|member| (member.mr.key(), member.is_open()));
            let walked = keys.filter(|(key, is_open)| *is_open || Some(key) == shown).map(|(key, _)| key);
            walked.filter(|key| seen.insert(key.clone())).collect::<Vec<_>>()
        };
        let rows = &page.graph.rows;
        let above = page.selected(track).min(rows.len());
        Some(Walk { list: "track", start: mrs_of(&rows[..above]).len(), order: mrs_of(rows) })
    }

    /// The cursor of all tracks on the opened one, or on the closed archive it is in, unless it is on one of its rows already.
    pub(super) fn select_opened_track(&mut self) {
        let Some(id) = self.opened.as_ref().map(|page| page.id.clone()) else { return };
        if self.cursor.as_ref().and_then(RowId::track) == Some(&id) {
            return;
        }
        let is_put_away = !self.is_archive_open && self.all.iter().any(|track| track.id == id && track.is_archived());
        self.cursor = Some(if is_put_away { RowId::Archive } else { RowId::Track(id) });
    }

    /// Fresh tracks under the same cursors; when its row left, the cursor takes the row now in its place.
    /// A stack that joins a plan goes by another id: the cursor follows its MRs there.
    fn replace(&mut self, tracks: Vec<Track>) {
        let at = self.selected_in(&self.rows());
        let before = std::mem::replace(&mut self.all, tracks);
        let was = |id: &TrackId| before.iter().find(|track| track.id == *id);
        if let Some(cursor) = self.cursor.take() {
            let now = cursor.track().and_then(|id| Some((self.track_now(&before, id, cursor.step())?, was(id))));
            self.cursor = Some(now.map_or_else(|| cursor.clone(), |(track, was)| cursor.in_track(track, was)));
        }
        self.refresh_page(&before);
        let rows = self.rows();
        let is_gone = self.cursor.as_ref().is_some_and(|id| !rows.iter().any(|row| row.is_at(id)));
        if is_gone && !rows.is_empty() {
            self.cursor = Some(rows[at.min(rows.len() - 1)].id());
        }
    }

    /// The track `id` of `before` as it is now: the one of that id, else the one that has its MRs, those of `step` first.
    fn track_now(&self, before: &[Track], id: &TrackId, step: Option<&StepId>) -> Option<&Track> {
        if let Some(track) = self.all.iter().find(|track| track.id == *id) {
            return Some(track);
        }
        let was = before.iter().find(|track| track.id == *id)?;
        let first = was.steps.iter().find(|was| Some(&was.id) == step);
        let mut keys = first.into_iter().chain(&was.steps).flat_map(Step::every_mr).map(QueueMr::key);
        keys.find_map(|key| self.all.iter().find(|track| track.steps.iter().any(|step| step.has_mr(&key))))
    }

    /// The opened track as it is now; one that is gone waits, as it may be back with the next queue.
    fn refresh_page(&mut self, before: &[Track]) {
        let Some(page) = self.opened.take() else { return };
        let was = before.iter().find(|track| track.id == page.id);
        self.opened = Some(match self.track_now(before, &page.id, page.step_id()) {
            Some(track) => Box::new(page.refreshed(was, track)),
            None => page,
        });
    }

    /// The sizes counted since the queue landed; no row moves, as nothing else of a track reads them.
    pub(super) fn take_sizes(&mut self, sizes: &[SizeAt]) {
        let mrs = self.all.iter_mut().flat_map(|track| {
            let members = track.steps.iter_mut().flat_map(|step| &mut step.mrs).map(|member| &mut member.mr);
            members.chain(track.guesses.iter_mut().map(|guess| &mut guess.mr))
        });
        for mr in mrs {
            mr.size = mr.size.or_else(|| mr.awaiting_size().and_then(|head| SizeAt::find(sizes, &head)));
        }
    }

    /// The track of the cursor's row, or the one that shows.
    pub(super) fn track_here(&self) -> Option<&Track> {
        let id = match self.showing {
            Showing::All => self.rows().get(self.selected())?.id().track()?.clone(),
            Showing::Track | Showing::Beside => self.opened.as_ref()?.id.clone(),
        };
        self.all.iter().find(|track| track.id == id)
    }

    /// The track whose whole row has the cursor of all tracks: the card of mine, or the line of another or of an archived one.
    pub(super) fn whole_track_here(&self) -> Option<&Track> {
        let rows = self.rows();
        match rows.get(self.selected_in(&rows)).filter(|_| self.showing == Showing::All)? {
            TrackRow::Mine(track) | TrackRow::Other(track) | TrackRow::Archived(track) => Some(track),
            TrackRow::Waiting(_) | TrackRow::Startable(_) | TrackRow::Archive { .. } => None,
        }
    }

    pub(super) fn is_on_a_whole_track(&self) -> bool {
        self.whole_track_here().is_some()
    }

    /// The MR the row under the cursor names, for the keys that only open it or take its link: also one that only joined the step.
    pub(super) fn mr_to_open(&self) -> Option<&QueueMr> {
        self.mr_to_act_on().or_else(|| Some(&self.joined_here()?.mr))
    }

    /// The MR that is reviewed, shared or renamed from here: of the step under the cursor, or of the guess under it. One that
    /// joined the step on the word of Jev is not one, as the next answer may put another there.
    pub(super) fn mr_to_act_on(&self) -> Option<&QueueMr> {
        self.guess_here().map(|row| &row.guess.mr).or_else(|| self.step_here()?.step.next_mr())
    }

    /// The MR that joined the step under the cursor, which has none of its own; only the page of its track names it.
    pub(super) fn joined_here(&self) -> Option<&Guess> {
        let (track, page) = self.page()?;
        track.joined_guess(page.step_in(track).filter(|step| step.next_mr().is_none())?)
    }

    /// The step under the cursor has the MR `key`, be it the next one or not.
    pub(super) fn is_on_the_step_of(&self, key: &MrKey) -> bool {
        self.step_here().is_some_and(|here| here.step.has_mr(key))
    }

    /// The guess under the cursor of the page of one track.
    pub(super) fn guess_here(&self) -> Option<GuessRow<'_>> {
        let (track, page) = self.page()?;
        page.guess_in(track)
    }

    /// The reader left the page of the opened track.
    pub(super) fn forget_answers(&mut self) {
        let Some(page) = self.opened.as_deref_mut() else { return };
        page.forget_answers(self.all.iter().find(|track| track.id == page.id));
    }

    /// Whether an agent finished on the MR `key` after it was `last_read`.
    pub(super) fn has_unread_agent(&self, key: &MrKey, last_read: Option<DateTime<Utc>>) -> bool {
        self.all.iter().flat_map(|track| &track.steps).flat_map(|step| &step.agents).any(|agent| agent.is_unread_on(key, last_read))
    }

    /// The step the keys act on: the one of the cursor's row, and on the row of a whole track only one whose MR its card names.
    pub(super) fn step_here(&self) -> Option<TrackStep<'_>> {
        let is_named = |here: &TrackStep<'_>| here.step.next_mr().is_some_and(|mr| self.named_on_cards.contains(&mr.key()));
        self.step_under_cursor().filter(|here| !self.is_on_a_whole_track() || is_named(here))
    }

    /// The step of the cursor's row, which the status row tells of: on the row of a whole track, the first that waits on me, else its
    /// first open one.
    fn step_under_cursor(&self) -> Option<TrackStep<'_>> {
        match self.showing {
            Showing::All => {
                let rows = self.rows();
                rows.get(self.selected_in(&rows))?.step()
            }
            Showing::Track | Showing::Beside => self.page().and_then(|(track, page)| Some(TrackStep { track, step: page.step_in(track)? })),
        }
    }
}

impl App {
    /// All tracks and the page of one hide every pane; beside a diff the track hides only the queue.
    pub(crate) fn tracks_hide_the_diff(&self) -> bool {
        self.focus == Focus::Tracks && !self.tracks.is_beside_the_diff()
    }

    /// The plans as last read, `None` when none were: the tracks are built again only when they changed.
    pub(super) fn take_plans(&mut self, plans: Option<Plans>) {
        self.tracks.overviews.plans_were_tried = true;
        match plans.filter(|plans| self.tracks.plans.as_deref() != Some(plans)) {
            Some(plans) => {
                self.tracks.plans = Some(Box::new(plans));
                self.rebuild_tracks();
            }
            None => self.ask_for_missing_overview(),
        }
    }

    /// The plans as last read, when the queue on screen is of their project.
    pub(super) fn plans_told(&self) -> Option<&Plans> {
        self.tracks.plans.as_deref().filter(|plans| plans.is_told_by(self.scope().as_ref()))
    }

    pub(super) fn show_tracks(&mut self, tracks: Vec<Track>) {
        self.tracks.replace(tracks);
        if self.focus == Focus::Tracks {
            self.tracks.rest_cursor();
        }
    }

    /// `!42: it can merge`, for the status row of the tracks.
    pub(crate) fn turn_reason(&self) -> Option<String> {
        if let Some(row) = self.tracks.guess_here() {
            return Some(self.guess_keys(row));
        }
        let here = self.tracks.step_under_cursor()?;
        if let Some(joined) = self.tracks.joined_here() {
            let enter = if here.step.agent_to_open().is_some() { "enter opens its agent" } else { "enter opens" };
            return Some(format!("{}? may do it: {enter}, x refuses", self.hosts.reference(&joined.mr.key())));
        }
        let name = here.step.next_mr().map_or_else(|| here.step.id.to_string(), |mr| self.hosts.reference(&mr.key()));
        let brief = if here.has_brief() && !self.tracks.is_on_a_whole_track() { ", y copies its brief" } else { "" };
        let asked: String = here.step.questions().into_iter().map(|question| format!(" · {question}")).collect();
        Some(format!("{name}: {}{asked}{brief}", here.track.reason(here.step)))
    }

    /// The row under the cursor waits for my answer to its agent.
    fn is_on_an_agent_that_asks(&self) -> bool {
        let rows = self.tracks.rows();
        let here = rows.get(self.tracks.selected()).filter(|_| self.tracks.showing == Showing::All);
        matches!(here, Some(TrackRow::Waiting(waiting)) if waiting.next_move == Move::AnswerAgent)
    }

    /// `enter`: opens or closes the archive, or goes into the track, into the session of an agent that asks, or into the diff of the
    /// step's MR; with none, into the session of its agent before the diff of an MR that may do it. On a guess, it takes it.
    pub(super) fn open_from_tracks(&mut self) -> Vec<Action> {
        if self.toggle_archive_here() {
            return vec![];
        }
        if self.tracks.open_under_cursor() {
            self.go_in(Zoom::Track);
            return vec![];
        }
        if self.tracks.guess_here().is_some() {
            return self.accept_guess();
        }
        let has_no_mr = self.tracks.step_here().is_some_and(|here| here.step.next_mr().is_none());
        if (has_no_mr || self.is_on_an_agent_that_asks())
            && let Some(asked) = self.session_of_step()
        {
            return asked;
        }
        self.open_mr_here()
    }

    fn open_mr_here(&mut self) -> Vec<Action> {
        let Some(key) = self.tracks.mr_to_open().map(QueueMr::key) else {
            self.say_no_mr_here();
            return vec![];
        };
        self.open_key(key)
    }

    /// Right: as `enter`, but on a guess it opens the diff. Beside the diff it always goes to a diff: back to the one that
    /// shows when it is of an MR of the step, else to the one of the MR under the cursor.
    pub(super) fn enter_from_tracks(&mut self) -> Vec<Action> {
        if !self.tracks.is_beside_the_diff() {
            return if self.tracks.guess_here().is_some() { self.open_mr_here() } else { self.open_from_tracks() };
        }
        let is_shown = |key: &MrKey| self.tracks.mr_to_open().is_some_and(|mr| mr.key() == *key) || self.tracks.is_on_the_step_of(key);
        if self.tracks.mr_to_open().is_none() || self.shown_key().is_some_and(is_shown) {
            self.focus = Focus::Review;
            return vec![];
        }
        self.open_mr_here()
    }

    pub(super) fn tracks_prefixed(&mut self, act: Act) -> Vec<Action> {
        self.did(act);
        match act {
            Act::NextMr | Act::PrevMr => self.step_mr(Toward::next_if(act == Act::NextMr)),
            Act::Zen => self.toggle_zen(),
            _ => {
                self.did_nothing();
                vec![]
            }
        }
    }

    fn act_or_say_no_mr(&mut self, action: Option<Action>) -> Vec<Action> {
        if action.is_none() {
            self.say_no_mr_here();
        }
        action.into_iter().collect()
    }

    /// The link of the MR, else what to tell whoever builds the step, even when an MR joined it: that may be wrong. A step that can
    /// start has only the MRs of its parts done.
    pub(super) fn copy_from_tracks(&mut self) -> Vec<Action> {
        let link = |mr: &QueueMr| Action::copy_link(mr.web_url.clone());
        let brief = |here: TrackStep<'_>| Some(Action::Copy { text: here.brief()?, done: format!("copied the brief of {}", here.step.id) });
        let to_start = self.tracks.step_here().filter(|here| here.step.can_start()).and_then(brief);
        let of_step = to_start.or_else(|| self.tracks.mr_to_act_on().map(link)).or_else(|| self.tracks.step_here().and_then(brief));
        let copied = of_step.or_else(|| self.tracks.mr_to_open().map(link));
        self.act_or_say_no_mr(copied)
    }

    pub(super) fn handle_tracks_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if let Some(done) = self.handle_all_tracks_key(key) {
            return done;
        }
        let Some(act) = self.act_here(Pane::Tracks, key) else { return vec![] };
        let story_h = usize::from(self.areas.story.height);
        if let (Act::PageDown | Act::PageUp | Act::FullPageDown | Act::FullPageUp, 1.., Some(page)) = (act, story_h, self.tracks.page_mut())
        {
            page.story_scroll = moved_row(act, page.story_scroll, usize::MAX, story_h).unwrap_or_default();
            return vec![];
        }
        let page = self.drawn.list_rows.iter().filter(|row| row.list == List::Tracks).count().saturating_sub(1).max(1);
        let (act, page) = match act {
            Act::PageDown => (Act::FullPageDown, page.div_ceil(2)),
            Act::PageUp => (Act::FullPageUp, page.div_ceil(2)),
            act => (act, page),
        };
        if let Some(row) = moved_row(act, self.tracks.selected(), self.tracks.last_row(), page) {
            self.tracks.select(row);
            return vec![];
        }
        match act {
            Act::Open => return self.open_from_tracks(),
            Act::BackToDiff => self.back_to_diff(),
            Act::Refresh => return self.refresh_queue(),
            Act::OpenBrowser => {
                let opened = self.tracks.mr_to_open().map(|mr| Action::OpenUrl(mr.web_url.clone()));
                return self.act_or_say_no_mr(opened);
            }
            Act::CopyLink => return self.copy_from_tracks(),
            Act::EditName => self.ask_track_text(TrackField::Name),
            Act::EditDescription => self.ask_track_text(TrackField::Description),
            Act::NotInTrack => return self.refuse_mr(),
            Act::Back => self.go_back(),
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
    use crate::track::fixture::plan_track;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;
    use crate::tui::tracks_view::about;
    use ratatui::style::Modifier;

    /// The MR the keys act on.
    fn next(app: &App) -> Option<u64> {
        app.tracks.mr_to_act_on().map(|mr| mr.number)
    }

    #[test]
    fn all_tracks_at_every_width() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "gj");
        insta::assert_snapshot!("tracks_60", render(&mut app, 60, 40));
        insta::assert_snapshot!("tracks_110", render(&mut app, 110, 28));
        insta::assert_snapshot!("tracks_170", render(&mut app, 170, 28));
    }

    #[test]
    fn a_list_of_every_project_names_the_one_of_a_track_nobody_described() {
        let mut app = on_tracks(three_tracks());
        let stack = app.tracks.all[0].clone();
        let goal = plan_track("# Plan: x\n\n## Goal\nAnyone can export.\n\n## Steps\n- [ ] **A. Job.**\n");
        let bare = plan_track("# Plan: x\n\n## Steps\n- [ ] **A. Job.**\n");
        let said = |app: &App| [&stack, &goal, &bare].map(|track| ratatui::text::Line::from(about(app, track)).to_string());
        assert_eq!(said(&app), ["nina · 2d", "Anyone can export.", ""]);
        app.everywhere = true;
        assert_eq!(said(&app), ["acme/widgets · nina · 2d", "Anyone can export.", "acme/widgets"]);
    }

    #[test]
    fn a_block_takes_the_colour_of_who_moves_its_step() {
        let mut sections = three_tracks();
        sections.mine[3].pipeline = Some(PipelineStatus::Running);
        let mut app = on_tracks(sections);
        press(&mut app, "g");
        let theme = app.theme;
        let buffer = render_buffer(&mut app, 110, 28);
        let colour = |text: &str| cell_of(&buffer, text).fg;
        assert_eq!((colour("!411"), colour("!412"), colour("!414")), (theme.warn, theme.faded, theme.accent));
        assert_eq!(cell_of(&buffer, "▒▒▒▒").fg, theme.warn);
        assert!(cell_of(&buffer, "export a report").modifier.contains(Modifier::BOLD), "the cursor's track");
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
    fn y_copies_the_brief_of_a_step_nobody_started() {
        let mut app = on_plan();
        select_last_step(&mut app);
        assert!(render(&mut app, 110, 20).lines().last().unwrap().contains("C: nobody started it, y copies its brief"));
        assert_eq!((press(&mut app, "o"), toast(&app)), (vec![], "no MR on C yet · y copies its brief"));
        let copied = press(&mut app, "y");
        let [Action::Copy { text, done }] = copied.as_slice() else { panic!("{copied:?}") };
        assert!(text.ends_with(&format!("Plan: {PLAN}#C")), "{text}");
        assert_eq!(done, "copied the brief of C");
    }

    #[test]
    fn an_mr_that_leaves_a_plan_for_another_does_not_take_the_cursor_with_it() {
        let read = |path: &str| {
            let steps = "## Steps\n- [ ] **A. One.**\n- [ ] **B. Two.**\n";
            crate::track::Plan::parse(path, steps).unwrap().of_mine()
        };
        let on = |path: &str| {
            let mr = QueueMr { description: format!("Plan: {path}#A"), ..stacked(420, "lea", "feat: one", ("rows", 1), 1) };
            Sections { open: vec![mr], ..Sections::default() }
        };
        let mut app = on_tracks(on("docs/plans/one.md"));
        let plans = vec![read("docs/plans/one.md"), read("docs/plans/two.md")];
        app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans })));
        let at = app.tracks.all.iter().position(|track| track.plan.as_ref().is_some_and(|plan| plan.path.ends_with("one.md")));
        app.tracks.select(at.unwrap());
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
    fn the_keys_of_a_track_act_on_the_step_that_waits_on_me_first_else_the_first_open_one() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        assert_eq!(next(&app), Some(411), "the merge");
        let idle = Sections {
            mine: vec![stacked(1, "nina", "a", ("idle", 1), 1), stacked(2, "nina", "b", ("idle", 2), 1)],
            ..Sections::default()
        };
        assert_eq!(next(&on_tracks(idle)), Some(1), "nothing on me: its first step");
    }

    #[test]
    fn no_key_acts_on_an_mr_from_a_card_that_names_none() {
        for keys in ["K", "Y", "a", "o", "y", ":copy", ":review", ":session"] {
            let mut app = on_plan();
            (app.agent, app.share_targets) = (true, vec![share_target(None)]);
            let actions = press_or_run(&mut app, keys);
            assert_eq!((actions, toast(&app)), (vec![], "this row is a track: enter shows its MRs"), "{keys}");
            assert!(app.sharing.is_none(), "{keys}");
        }
    }

    #[test]
    fn a_card_too_narrow_for_the_number_of_an_mr_acts_on_none() {
        let mut long =
            Sections { mine: (1..=30).map(|at| stacked(100 + at, "nina", "feat: long", ("long", at), 3)).collect(), ..Sections::default() };
        long.mine[29] = QueueMr { pipeline: Some(PipelineStatus::Failed), ..long.mine[29].clone() };
        for sections in [long.clone(), Sections { mine: long.mine[..2].to_vec(), ..Sections::default() }] {
            let mut app = on_tracks(sections);
            press(&mut app, "g");
            let screen = render(&mut app, 60, 40);
            let card: String = screen.lines().take(6).collect();
            assert!(next(&app).is_none_or(|number| card.contains(&format!("!{number}"))), "{screen}");
        }
    }

    #[test]
    fn o_and_y_take_the_link_of_the_mr_enter_opens() {
        let mut app = on_tracks(three_tracks());
        select_last_step(&mut app);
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
    fn the_cursor_stays_on_its_step_when_a_refresh_moves_the_rows() {
        let mut app = on_tracks(three_tracks());
        select_last_step(&mut app);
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
        press(&mut app, "gj");
        assert_eq!(next(&app), Some(411), "the first waiting step");
        let mut merged = three_tracks();
        merged.mine.remove(0);
        app.apply(queue_answer(Some("acme/widgets"), merged, false));
        assert!(matches!(app.tracks.rows()[app.tracks.selected()], TrackRow::Waiting(_)));
        assert_eq!(app.tracks.selected(), 1);
    }

    #[test]
    fn a_track_whose_base_merged_keeps_the_cursor_on_it_and_on_its_waiting_steps() {
        let mut merged = three_tracks();
        merged.mine.remove(0);
        merged.mine[0].merge_verdict = MergeVerdict::NotAllowed;
        for (keys, before, after, row) in [("g", 411, 414, 0), ("gjjj", 414, 414, 2)] {
            let mut app = on_tracks(three_tracks());
            press(&mut app, keys);
            assert_eq!(next(&app), Some(before));
            app.apply(queue_answer(Some("acme/widgets"), merged.clone(), false));
            assert_eq!(next(&app), Some(after));
            assert_eq!(app.tracks.selected(), row, "one waiting step less above it");
        }
    }

    #[test]
    fn a_stack_that_joins_a_plan_keeps_the_cursor_on_the_mr_of_its_step() {
        let mut app = on_tracks(stack_of_the_plan());
        select_last_step(&mut app);
        assert_eq!(next(&app), Some(432));
        app.apply(plan_lands());
        assert_eq!(next(&app), Some(432));
    }

    #[test]
    fn an_mr_that_moves_to_another_plan_takes_the_cursor_to_its_step_there() {
        let read = |path: &str| crate::track::Plan::parse(path, "## Steps\n- [ ] **A. One.**\n- [ ] **B. Two.**\n").unwrap();
        let on = |step: &str| {
            let mr = mergeable(stacked(420, "nina", "feat: one", ("rows", 1), 1));
            Sections { mine: vec![QueueMr { description: format!("Plan: docs/plans/{step}"), ..mr }], ..Sections::default() }
        };
        let mut app = on_tracks(on("one.md#A"));
        let plans = vec![read("docs/plans/one.md"), read("docs/plans/two.md")];
        app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans })));
        app.tracks.select(1);
        assert_eq!(next(&app), Some(420));
        app.apply(queue_answer(Some("acme/widgets"), on("two.md#B"), false));
        assert_eq!(next(&app), Some(420));
        assert!(matches!(app.tracks.cursor, Some(super::RowId::Waiting(_, ref step)) if step.to_string() == "B"));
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
        for (author, width) in [("nina", 110), ("lea", 110), ("nina", 60), ("lea", 60)] {
            let mut app = on_tracks(many_tracks(author, 30));
            let top = render(&mut app, width, 20);
            press(&mut app, "G");
            let bottom = render(&mut app, width, 20);
            let last = app.tracks.rows().len() - 1;
            assert!(bottom != top, "{bottom}");
            assert_eq!(app.drawn.list_rows.last().map(|row| row.index), Some(last), "{author} at {width}");
        }
    }

    #[test]
    fn a_page_moves_by_the_rows_on_screen_so_none_is_skipped() {
        for author in ["nina", "lea"] {
            let mut app = on_tracks(many_tracks(author, 50));
            press(&mut app, "g");
            render(&mut app, 110, 30);
            let last_shown = app.drawn.list_rows.last().unwrap().index;
            app.handle_key(code(KeyCode::PageDown));
            assert_eq!(app.tracks.selected(), last_shown);
            app.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
            assert_eq!(app.tracks.selected(), last_shown - last_shown.div_ceil(2));
        }
    }

    #[test]
    fn a_track_with_more_steps_than_fit_counts_the_rest() {
        let steps = (1..=30).map(|at| stacked(100 + at, "nina", "feat: long", ("long", at), 3)).collect();
        let mut app = on_tracks(Sections { mine: steps, ..Sections::default() });
        for (width, more) in [(60, "… 25 more"), (110, "… 24 more"), (170, "… 21 more")] {
            let screen = render(&mut app, width, 20);
            assert!(screen.contains(more), "{more}: {screen}");
        }
    }

    #[test]
    fn a_click_picks_a_row_and_a_second_click_opens_it() {
        let mut app = on_tracks(three_tracks());
        let row = app.tracks.rows().len() - 1;
        assert_eq!(click_row(&mut app, List::Tracks, row), vec![]);
        assert_eq!((app.tracks.selected(), app.focus), (row, Focus::Tracks));
        click_row(&mut app, List::Tracks, row);
        assert_eq!(app.tracks.page().unwrap().0.steps[0].id.to_string(), "!1521");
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
    fn keys_that_act_on_an_mr_take_the_one_of_the_row_and_never_the_hidden_diff() {
        let mut app = with_review();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: three_tracks(), opened: HashMap::new(), cached: false });
        app.share_targets = vec![share_target(None)];
        app.show_all_tracks();
        render(&mut app, 110, 40);
        press(&mut app, "Y");
        assert_eq!(app.sharing.take().unwrap().fields.reference, "!411");
    }

    #[test]
    fn a_command_on_the_open_diff_is_refused_while_the_tracks_hide_it() {
        let mut app = with_review();
        press(&mut app, "-");
        for command in ["approve", "publish", "threads", "commits", "view", "context", "context all"] {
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
        assert_eq!(app.tracks.mr_to_act_on().unwrap().size, Some(size));
    }

    #[test]
    fn an_mr_that_fails_to_open_does_not_take_the_reader_off_the_tracks() {
        let mut app = on_tracks(three_tracks());
        let key = app.tracks.mr_to_act_on().unwrap().key();
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Enter), code(KeyCode::Esc)]);
        app.apply(Incoming::Failed { what: Failure::Open { key }, message: "offline".into() });
        assert_eq!(app.focus, Focus::Tracks);
    }

    #[test]
    fn an_mr_that_fails_to_open_does_not_take_the_reader_off_the_queue() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        select_last_step(&mut app);
        let key = app.tracks.mr_to_act_on().unwrap().key();
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Char('h'))]);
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
    fn a_title_on_the_card_of_a_track_renames_no_mr_and_one_on_a_step_renames_its_own() {
        let mut app = on_plan();
        press(&mut app, ":title Stream every row");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!(toast(&app), "this row is a track: :name renames it, enter shows its MRs");
        let waiting = app.tracks.rows().iter().position(|row| matches!(row, TrackRow::Waiting(_))).unwrap();
        app.tracks.select(waiting);
        press(&mut app, ":title Stream every row");
        let renamed = app.handle_key(code(KeyCode::Enter));
        assert!(matches!(renamed.as_slice(), [Action::SetTitle { key, .. }] if key.number == 420), "{renamed:?}");
    }

    #[test]
    fn a_track_on_another_host_opens_there() {
        let there = |mr: QueueMr| QueueMr { host: Where::Other("github.com".into()), ..mr };
        let sections = Sections { open: many_tracks("lea", 1).open.into_iter().map(there).collect(), ..Sections::default() };
        let mut app = on_tracks(sections);
        app.handle_key(code(KeyCode::Enter));
        let opened = app.handle_key(code(KeyCode::Enter));
        assert!(matches!(opened.as_slice(), [Action::Open(key)] if key.host == Where::Other("github.com".into())), "{opened:?}");
    }
}

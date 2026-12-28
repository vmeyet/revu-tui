//! The right pane: the conversations of one place, opened from a marked line and following the cursor,
//! or every conversation of the MR, opened with `T`.
use super::{Action, App, Focus, MrKey, Open};
use crate::act::{self, Act};
use crate::forge::{Me, Mr, ThreadId};
use crate::review::{Conversation, Entry, EntryKind, Mark, Markers, Place, Review, Row, Spot};
use crossterm::event::KeyEvent;
use mrk::link::LinkBase;
use std::collections::BTreeSet;
use vtui::toward::Toward;

const HALF_PAGE: usize = 5;

/// What the pane shows and where the reader is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pane {
    pub(crate) place: Place,
    /// The entry under the cursor bar, counted over every conversation in order.
    pub(crate) note: usize,
    pub(crate) scroll: usize,
    /// Resolved threads the reader unfolded, by id; the others show their first note only.
    pub(crate) unfolded: BTreeSet<ThreadId>,
    /// `m` in the list of every thread: only the conversations this user takes part in.
    pub(crate) only_with: Option<Me>,
}

impl Pane {
    pub(crate) fn at(place: Place) -> Self {
        Self { place, note: 0, scroll: 0, unfolded: BTreeSet::new(), only_with: None }
    }

    /// The pane with its cursor and scroll at the top: what it lists, which they only move within.
    pub(crate) fn unmoved(&self) -> Self {
        Self { note: 0, scroll: 0, ..self.clone() }
    }
}

/// Every stop of the cursor bar at `place`: all notes of an open thread and my replies after
/// them, the first note alone of a folded resolved thread, my new draft on its own.
pub(crate) fn entries(review: &Review, conversations: &[Conversation], unfolded: &BTreeSet<ThreadId>) -> Vec<Entry> {
    let mut entries = vec![];
    for (index, conversation) in conversations.iter().enumerate() {
        if let Some(thread) = conversation.thread.as_ref().and_then(|id| review.thread(id)) {
            let shown = if thread.resolved && !unfolded.contains(&thread.id) { 1 } else { thread.notes.len() };
            entries.extend((0..shown).map(|note| Entry { conversation: index, kind: EntryKind::Note(note) }));
        }
        entries.extend(conversation.drafts.iter().map(|&draft| Entry { conversation: index, kind: EntryKind::Draft(draft) }));
    }
    entries
}

/// The stop under the pane's cursor, the last one when the cursor ran past them.
pub(super) fn focused(entries: &[Entry], pane: &Pane) -> Option<Entry> {
    entries.get(pane.note.min(entries.len().saturating_sub(1))).copied()
}

/// What the thread keys act on: a note of a thread, one of my drafts in it, or my new draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stop {
    pub(crate) thread: Option<ThreadId>,
    pub(crate) kind: EntryKind,
}

/// Conversations as a list shows them: the pane, or the thread rows under a line of the diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConversationList {
    pub(crate) conversations: Vec<Conversation>,
    /// Every stop of the cursor through the conversations.
    pub(crate) entries: Vec<Entry>,
    /// The stop under the cursor.
    pub(crate) focused: Option<Entry>,
}

impl Open {
    /// What the pane lists and the stop under its cursor.
    pub(crate) fn pane_view(&self) -> Option<ConversationList> {
        Some(self.pane_view_of(self.pane.as_ref()?))
    }

    /// The conversations `pane` lists, its cursor stops and the one under its cursor.
    pub(super) fn pane_view_of(&self, pane: &Pane) -> ConversationList {
        let conversations: Vec<Conversation> = self
            .review
            .conversations(&pane.place)
            .into_iter()
            .filter(|conversation| pane.only_with.as_ref().is_none_or(|me| self.review.takes_part(conversation, me)))
            .collect();
        let entries = entries(&self.review, &conversations, &pane.unfolded);
        let focused = focused(&entries, pane);
        ConversationList { conversations, entries, focused }
    }

    /// The thread under the pane's cursor.
    pub(super) fn focused_thread(&self) -> Option<ThreadId> {
        stop_of(&self.pane_view()?)?.thread
    }

    /// The pane lists every conversation of the MR, not those of one place.
    pub(crate) fn lists_every_thread(&self) -> bool {
        self.pane.as_ref().is_some_and(|pane| pane.place == Place::All)
    }

    /// The pane lists conversations of several lines, so each one says its own.
    pub(crate) fn lists_many_lines(&self) -> bool {
        self.pane.as_ref().is_some_and(|pane| matches!(pane.place, Place::All | Place::OffDiff { .. }))
    }

    /// `place` is a whole file whose threads, or those off the diff, the pane already shows.
    fn pane_on_file(&self, place: &Place) -> bool {
        let Place::File { file } = place else { return false };
        self.pane.as_ref().is_some_and(|pane| matches!(pane.place, Place::File { file: f } | Place::OffDiff { file: f } if f == *file))
    }

    pub(super) fn with_pane(self, pane: Option<Pane>) -> Self {
        Self { pane, ..self }
    }

    /// Whether the row's line carries a thread or a draft, the header conversations on the MR, or a file's row
    /// threads on the whole file.
    pub(super) fn is_marked(&self, row: &Row) -> bool {
        self.mark_in(&self.review.markers(), row).is_some()
    }

    fn mark_in(&self, markers: &Markers, row: &Row) -> Option<Mark> {
        match row {
            Row::Header | Row::File { .. } => self.review.place_of(row).and_then(|place| self.review.mark_at(&place)),
            _ => self.review.marker_of(markers, row).map(|marker| marker.mark),
        }
    }
}

/// The stop under the cursor of a view of conversations.
pub(super) fn stop_of(view: &ConversationList) -> Option<Stop> {
    let focused = view.focused?;
    Some(Stop { thread: view.conversations.get(focused.conversation)?.thread.clone(), kind: focused.kind })
}

impl App {
    /// The pane on `place`, focused, in place of the file tree; never on a line whose threads read in the diff.
    pub(super) fn open_pane(&mut self, place: Place) {
        if self.open.as_ref().is_some_and(|open| !open.pane_takes(&place)) {
            return;
        }
        self.update_open(|open| open.without_side().with_pane(Some(Pane::at(place))));
        self.focus = Focus::Side;
    }

    /// `enter` or `l` on a marked line, the header with conversations on the MR, or a file's row with threads on the
    /// whole file; once the pane shows that file, the row's own keys act again: `enter` folds, `l` the threads off the diff.
    pub(super) fn open_pane_here(&mut self) -> bool {
        let Some(open) = &self.open else { return false };
        let Some(row) = open.row().filter(|row| open.is_marked(row)).cloned() else { return false };
        let opens = |place: &Place| open.pane_takes(place) && !open.pane_on_file(place);
        let Some(place) = open.review.place_of(&row).filter(opens) else { return false };
        self.open_pane(place);
        true
    }

    /// The stop under the diff's cursor on a thread row while the diff has the keys, else under the pane's.
    pub(super) fn stop_here(&self) -> Option<Stop> {
        let open = self.open.as_ref()?;
        let on_row = if self.focus == Focus::Review { open.row_view() } else { None };
        stop_of(&on_row.or_else(|| open.pane_view())?)
    }

    /// `l` on a file row with threads off the diff opens them.
    pub(super) fn open_off_diff_here(&mut self) -> bool {
        let Some(open) = &self.open else { return false };
        let Some(Row::File { index, .. }) = open.row() else { return false };
        if open.review.off_diff(*index).is_empty() {
            return false;
        }
        self.open_pane(Place::OffDiff { file: *index });
        true
    }

    /// `T`: every conversation of the MR, or the pane closed when it already lists them; in zen,
    /// while the diff hides the list, the list shown again.
    pub(super) fn toggle_every_thread(&mut self) {
        let Some(open) = &self.open else { return };
        if self.every_thread_hidden() {
            self.focus = Focus::Side;
        } else if open.lists_every_thread() {
            self.close_pane();
        } else if open.review.conversations(&Place::All).is_empty() {
            self.toast("no thread on this MR yet");
        } else {
            self.open_pane(Place::All);
        }
    }

    /// The list of every conversation is open, but zen shows the diff in its place.
    fn every_thread_hidden(&self) -> bool {
        self.layout.zen
            && self.focus == Focus::Review
            && !self.areas.both_shown()
            && self.open.as_ref().is_some_and(Open::lists_every_thread)
    }

    /// `m` in the list of every conversation: only those I take part in, or every one again.
    fn toggle_mine(&mut self) {
        let Some((key, pane)) = self.open.as_ref().and_then(|o| Some((&o.key, o.pane.clone()?))) else { return };
        let only_with = if pane.only_with.is_some() { None } else { Some(self.me.on(key).clone()) };
        self.update_open(|open| open.with_pane(Some(Pane { note: 0, scroll: 0, only_with, ..pane })));
    }

    /// The keys go to the diff, at once or when the box being written in closes.
    pub(super) fn close_pane(&mut self) {
        self.update_open(|open| open.with_pane(None));
        self.focus = Focus::Review;
        if self.input.is_some() {
            self.compose_from = Focus::Review;
        }
    }

    /// The pane follows the cursor onto another marked line; an unmarked line, a comment being
    /// written in the pane, or the list of every conversation keeps what it shows.
    pub(super) fn follow_cursor(&mut self) {
        if self.input.is_some() {
            return;
        }
        let Some(open) = self.open.as_ref().filter(|open| !open.lists_every_thread()) else { return };
        let Some(pane) = &open.pane else { return };
        let markers = self.kept.markers(open);
        let Some(row) = open.row().filter(|row| open.mark_in(markers, row).is_some()) else { return };
        let moves = |place: &Place| *place != pane.place && open.pane_takes(place) && !open.pane_on_file(place);
        let Some(place) = open.review.place_of(row).filter(moves) else { return };
        self.update_open(|open| open.with_pane(Some(Pane::at(place))));
    }

    /// `]n` `[n`: the next open conversation in file then line order, folded or not; a folded
    /// file or hunk on the way opens, and stays open like one opened by hand. The pane follows when open.
    pub(super) fn jump_to_marked(&mut self, toward: Toward) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(target) = next_marked(open, toward) else {
            self.toast(format!("no open thread · {} lists every thread", self.keymap.label("T")));
            return vec![];
        };
        self.jump_to_row(&target)
    }

    /// `enter` in the list of every conversation: the diff's cursor onto the focused one's line;
    /// zen shows the diff there when the list takes its place.
    fn jump_to_focused(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(ConversationList { conversations, focused: Some(focused), .. }) = open.pane_view() else { return vec![] };
        let Some(target) = row_of(&open.review, open.review.spot(&conversations[focused.conversation])) else {
            self.toast("its line is not in the diff");
            return vec![];
        };
        let actions = self.jump_to_row(&target);
        if self.layout.zen && !self.areas.both_shown() {
            self.focus = Focus::Review;
        }
        actions
    }

    /// The cursor on `target`; its folded file or hunk opens, and stays open like one opened by hand.
    pub(super) fn jump_to_row(&mut self, target: &Row) -> Vec<Action> {
        let Some(open) = self.open.take() else { return vec![] };
        let before = open.review.fold.clone();
        let laid = match target.file() {
            Some(file) => open.unfolding(file, target.hunk().map(|(_, hunk)| hunk).as_slice()),
            None => open,
        };
        let changed = laid.review.fold != before;
        let index = laid.rows.iter().position(|row| super::relaid::same_place(row, target)).unwrap_or(laid.selected);
        let next = laid.jump_to(index);
        let actions = if changed {
            self.show_and_save(next)
        } else {
            self.open = Some(next);
            vec![]
        };
        self.follow_cursor();
        actions
    }

    pub(super) fn handle_pane_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let lists_every_thread = self.open.as_ref().is_some_and(Open::lists_every_thread);
        let Some(act) = act::act_in(act::Pane::Threads, key) else { return self.handle_thread_key(key).unwrap_or_default() };
        self.did(act);
        match act {
            Act::MoveDown => self.pane_move(1),
            Act::MoveUp => self.pane_move(-1),
            Act::PageDown => self.pane_move(HALF_PAGE as isize),
            Act::PageUp => self.pane_move(-(HALF_PAGE as isize)),
            Act::FullPageDown => self.pane_move(2 * HALF_PAGE as isize),
            Act::FullPageUp => self.pane_move(-2 * HALF_PAGE as isize),
            Act::Top => self.pane_move(isize::MIN / 2),
            Act::Bottom => self.pane_move(isize::MAX / 2),
            Act::Open if lists_every_thread => {
                self.unfold_focused();
                return self.jump_to_focused();
            }
            Act::Open => {
                let is_folded = self.unfold_focused();
                self.key_did = is_folded.then_some(Act::FoldToggle);
            }
            Act::EveryThread => self.toggle_every_thread(),
            Act::Mine if lists_every_thread => self.toggle_mine(),
            Act::Publish => return self.publish_drafts(),
            Act::ClosePane => self.close_pane(),
            _ => {
                self.did_nothing();
                return self.handle_thread_key(key).unwrap_or_default();
            }
        }
        vec![]
    }

    /// The keys that act on the thread, note or draft under the cursor, in the pane or on a thread row of the diff.
    pub(super) fn handle_thread_key(&mut self, key: KeyEvent) -> Option<Vec<Action>> {
        let act = act::act_in(act::Pane::ThreadRow, key)?;
        if let Some(reason) = self.still_loading() {
            self.warn(reason);
            return Some(vec![]);
        }
        self.did(act);
        let actions = match act {
            Act::OpenLink => self.link_or_toast().map(|url| vec![Action::OpenUrl(url)]).unwrap_or_default(),
            Act::CopyFirstLink => self.link_or_toast().map(|url| vec![Action::copy_link(url)]).unwrap_or_default(),
            Act::OpenBrowser => self.thread_url().map(|u| vec![Action::OpenUrl(u)]).unwrap_or_default(),
            Act::CopyLink => self.thread_url().map(|u| vec![Action::copy_link(u)]).unwrap_or_default(),
            Act::ViewFile => self.view_thread(),
            Act::Resolve => self.toggle_resolved(),
            Act::DeleteDraft => self.delete_here(),
            Act::Editor => self.compose_draft_here(),
            Act::Reply => {
                self.reply_here();
                vec![]
            }
            Act::ApplySuggestion => {
                self.apply_here();
                vec![]
            }
            Act::React => {
                self.open_react();
                vec![]
            }
            Act::EditDraft => {
                self.edit_here();
                vec![]
            }
            _ => {
                self.did_nothing();
                return None;
            }
        };
        Some(actions)
    }

    fn pane_move(&mut self, delta: isize) {
        let Some(open) = &self.open else { return };
        let Some(ConversationList { entries, .. }) = self.kept.pane_view(open) else { return };
        let Some(pane) = &open.pane else { return };
        let last = entries.len().saturating_sub(1) as isize;
        let note = (pane.note as isize).saturating_add(delta).clamp(0, last) as usize;
        let pane = Pane { note, ..pane.clone() };
        self.update_open(|open| open.with_pane(Some(pane)));
    }

    /// `enter` on a folded resolved thread shows all its notes, and folds it again; `false` on any other thread.
    fn unfold_focused(&mut self) -> bool {
        let Some(open) = &self.open else { return false };
        let (Some(id), Some(pane)) = (open.focused_thread(), &open.pane) else { return false };
        if !open.review.thread(&id).is_some_and(|t| t.resolved) {
            return false;
        }
        let mut unfolded = pane.unfolded.clone();
        if !unfolded.remove(&id) {
            unfolded.insert(id);
        }
        let pane = Pane { unfolded, ..pane.clone() };
        self.update_open(|open| {
            let before = open.pane_stops();
            open.with_pane(Some(pane)).with_pane_followed(before)
        });
        true
    }

    /// The link `u` opens and `U` copies, or a toast that the focused thread has none.
    fn link_or_toast(&mut self) -> Option<String> {
        let link = self.thread_link();
        if link.is_none() {
            self.toast("no link in this thread");
        }
        link
    }

    /// The first `http` link in the focused thread, else its first picture, as the page a browser opens.
    pub(super) fn thread_link(&self) -> Option<String> {
        let open = self.open.as_ref()?;
        let thread = open.review.thread(&self.stop_here()?.thread?)?;
        let picture = || {
            let mut images = thread.notes.iter().flat_map(|n| crate::review::image::images_in(&n.body));
            images.find_map(|image| self.link_url(open, &image.url))
        };
        thread.notes.iter().find_map(|n| first_link(&n.body)).or_else(picture)
    }

    /// The page a browser opens for `url` as a note of the open MR wrote it; none when it leads to no web page.
    pub(crate) fn link_url(&self, open: &Open, url: &str) -> Option<String> {
        let project_url = open.key.project.web_url(self.host_of(&open.key));
        self.hosts.kind_of(&open.key).link_url(&open.review.mr.web_url, &project_url, url)
    }

    /// Where the relative links in the notes of the MR at `key` lead: built once, when it opens.
    pub(super) fn link_base(&self, key: &MrKey, mr: &Mr) -> Option<LinkBase> {
        self.hosts.kind_of(key).link_base(&mr.web_url, &key.project.web_url(self.host_of(key)))
    }

    /// The focused thread's page on the forge.
    fn thread_url(&self) -> Option<String> {
        let open = self.open.as_ref()?;
        let thread = open.review.thread(&self.stop_here()?.thread?)?;
        Some(self.hosts.kind_of(&open.key).note_url(&open.review.mr.web_url, thread.first()))
    }
}

fn first_link(text: &str) -> Option<String> {
    let start = text.find("http://").or_else(|| text.find("https://"))?;
    let rest = &text[start..];
    let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | ']')).unwrap_or(rest.len());
    Some(rest[..end].to_owned())
}

/// The next row with an open conversation: a line whose threads are all resolved has none; one of my drafts is one.
fn next_marked(open: &Open, toward: Toward) -> Option<Row> {
    let markers = open.review.markers();
    next_row(open, toward, |row| open.mark_in(&markers, row).is_some_and(|mark| mark > Mark::Resolved))
}

/// The next row `is_stop` holds for after the cursor, wrapping, among the rows the review shows with every fold open.
pub(super) fn next_row(open: &Open, toward: Toward, is_stop: impl Fn(&Row) -> bool) -> Option<Row> {
    let every = open.review.clone().with_fold(crate::diff::fold::FoldState::default()).rows();
    let here = open.row().and_then(|row| every.iter().position(|r| super::relaid::same_place(r, row))).unwrap_or(0);
    let len = every.len();
    (1..=len)
        .map(|k| toward.wrapped(here, k, len))
        .filter(|&i| i != here && !matches!(every[i], Row::Thread { .. }))
        .find(|&i| is_stop(&every[i]))
        .map(|i| every[i].clone())
}

/// The row showing where a conversation hangs, among the rows the review shows with every fold open:
/// the header for the MR, the file row for the whole file or a line off the diff.
fn row_of(review: &Review, spot: Spot) -> Option<Row> {
    match spot {
        Spot::Mr => Some(Row::Header),
        Spot::File(index) => Some(Row::File { index, open: true }),
        Spot::OffDiff(anchor, _) => review.file_of(&anchor).map(|index| Row::File { index, open: true }),
        Spot::Line(anchor) => {
            review.clone().with_fold(crate::diff::fold::FoldState::default()).rows().into_iter().find(|row| review.row_holds(row, &anchor))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_support::*;

    #[test]
    fn a_second_that_changes_no_shown_age_keeps_the_ages_and_a_later_one_moves_them_on_screen() {
        let mut app = with_review();
        press(&mut app, "T");
        let ages = |app: &App| crate::tui::thread_view::shown_ages(&app.open.as_ref().unwrap().review, app.today);
        let before = ages(&app);
        let screen = render(&mut app, 160, 40);
        assert!(screen.contains("lea · 1h"), "{screen}");
        app.today += chrono::Duration::seconds(1);
        assert_eq!(ages(&app), before, "every age still reads the same");
        app.today += chrono::Duration::hours(1);
        assert_ne!(ages(&app), before);
        let screen = render(&mut app, 160, 40);
        assert!(screen.contains("lea · 3h") && !screen.contains("lea · 1h"), "{screen}");
    }

    #[test]
    fn first_link_stops_at_whitespace_and_brackets() {
        assert_eq!(first_link("see https://a.b/c) now"), Some("https://a.b/c".into()));
        assert_eq!(first_link("[x](http://a.b/c?d=1)"), Some("http://a.b/c?d=1".into()));
        assert_eq!(first_link("no link"), None);
    }

    fn copied(url: &str) -> Vec<Action> {
        vec![Action::Copy { text: url.into(), done: format!("copied {url}") }]
    }

    #[test]
    fn u_opens_the_first_link_of_the_thread_and_shift_u_copies_it() {
        let mut app = with_note("see https://docs.example/refunds then\n![chart](/uploads/ab12/chart.png)");
        assert_eq!(press(&mut app, "u"), vec![Action::OpenUrl("https://docs.example/refunds".into())]);
        assert_eq!(press(&mut app, "U"), copied("https://docs.example/refunds"));
    }

    #[test]
    fn a_picture_is_the_link_of_a_thread_that_has_no_other() {
        let mut app = with_note("Look:\n![chart](/uploads/ab12/chart.png)");
        let picture = "https://gitlab.com/acme/widgets/uploads/ab12/chart.png";
        assert_eq!(press(&mut app, "U"), copied(picture));
        assert_eq!(press(&mut app, "u"), vec![Action::OpenUrl(picture.into())]);
    }

    #[test]
    fn enter_toggles_a_hunk_and_opens_the_pane_on_a_marked_line() {
        let mut app = with_review();
        press(&mut app, "]c");
        app.handle_key(code(KeyCode::Enter));
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Hunk { open: false, .. })));
        app.handle_key(code(KeyCode::Enter));
        walk_to_any_thread(&mut app, Toward::Next);
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.focus, Focus::Side);
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.pane.as_ref().map(|p| &p.place), Some(&Place::Line { file: 0, new: None, old: Some(13) }));
        assert_eq!(open.focused_thread(), Some("c0ffee00c0ffee00".into()));
        assert_eq!(press(&mut app, "u"), vec![], "no link in that thread");
        assert!(app.live_toast().is_some());
        assert_eq!(press(&mut app, "U"), vec![], "none to copy either");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Review);
        assert_eq!(app.open.as_ref().unwrap().pane, None);
    }

    #[test]
    fn l_on_a_file_opens_its_threads_off_the_diff_and_the_header_its_mr_threads() {
        let mut app = with_review();
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::File { index: 0, .. })));
        press(&mut app, "l");
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.pane.as_ref().map(|p| &p.place), Some(&Place::OffDiff { file: 0 }));
        assert_eq!(open.focused_thread(), Some("9f2c0aa1d4e5b6c7".into()));
        press(&mut app, "x");
        assert_eq!(app.open.as_ref().unwrap().pane, None);
        press(&mut app, "k");
        assert_eq!(app.open.as_ref().unwrap().row(), Some(&Row::Header), "the header holds the thread on the MR");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.open.as_ref().unwrap().pane.as_ref().map(|p| &p.place), Some(&Place::Mr));
    }

    #[test]
    fn l_on_a_file_opens_its_threads_outside_the_diff_with_its_outdated_ones_each_saying_which_it_is() {
        let mut app = with_opened(crate::review::tests::review_with_both_off_the_diff());
        press(&mut app, "l");
        assert_eq!(listed_place(&app), Some(Place::OffDiff { file: 0 }));
        let screen = render(&mut app, 160, 40);
        for shown in ["charge.rs · outside the diff · 2 threads", "charge.rs:57 · outdated", "charge.rs:90 · outside the diff"] {
            assert!(screen.contains(shown), "{shown}:\n{screen}");
        }
    }

    #[test]
    fn the_pane_reads_outdated_when_every_thread_it_lists_is() {
        let mut app = with_review();
        press(&mut app, "l");
        let screen = render(&mut app, 160, 40);
        assert!(screen.contains("charge.rs · outdated · 1 thread"), "{screen}");
    }

    fn with_file_thread(path: &str) -> App {
        with_opened(crate::review::tests::review_with_file_thread(path))
    }

    #[test]
    fn enter_on_a_file_row_opens_the_threads_on_the_whole_file_under_its_name() {
        let mut app = with_file_thread("src/pay/charge.rs");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::File { index: 0, .. })));
        app.handle_key(code(KeyCode::Enter));
        assert_eq!((listed_place(&app), app.focus), (Some(Place::File { file: 0 }), Focus::Side));
        assert_eq!(focused_thread(&app).as_deref(), Some("5e1f0c4ab7d2e9f3"));
        let screen = render(&mut app, 160, 24);
        assert!(screen.contains("╭ charge.rs · 1 thread ─") && screen.contains("Split this file in two?"), "{screen}");
    }

    #[test]
    fn once_the_pane_shows_the_whole_file_l_opens_its_threads_off_the_diff_and_enter_folds_it() {
        let mut app = with_file_thread("src/pay/charge.rs");
        press(&mut app, "l");
        press(&mut app, "h");
        press(&mut app, "l");
        assert_eq!(listed_place(&app), Some(Place::OffDiff { file: 0 }));
        press(&mut app, "h");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(listed_place(&app), Some(Place::OffDiff { file: 0 }), "the pane keeps the threads off the diff");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::File { index: 0, open: false })), "enter folded the file");
    }

    #[test]
    fn a_thread_on_a_file_the_diff_does_not_have_opens_from_the_header_on_the_mr() {
        let mut app = with_file_thread("src/gone.rs");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(listed_place(&app), None, "the file row only folds");
        press(&mut app, "k");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(listed_place(&app), Some(Place::Mr));
        assert!(render(&mut app, 160, 24).contains("on the MR · 2 threads"));
    }

    #[test]
    fn bracket_n_stops_on_a_file_row_with_an_open_thread_on_the_whole_file() {
        let mut app = with_file_thread("src/pay/charge.rs");
        assert_eq!(thread_stops(&mut app, "]n", 2), [Row::Header, Row::File { index: 0, open: true }]);
    }

    #[test]
    fn the_pane_follows_the_cursor_onto_marked_lines_only() {
        let mut app = with_review();
        walk_to_any_thread(&mut app, Toward::Next);
        press(&mut app, "l");
        press(&mut app, "h");
        press(&mut app, "k");
        let open = app.open.as_ref().unwrap();
        assert_eq!(
            open.pane.as_ref().map(|p| &p.place),
            Some(&Place::Line { file: 0, new: None, old: Some(13) }),
            "an unmarked line keeps the thread"
        );
        assert!(render(&mut app, 140, 24).contains("↑ line -13"), "and says where it belongs");
        press(&mut app, "x");
        assert_eq!(app.open.as_ref().unwrap().pane, None);
    }

    #[test]
    fn a_range_comment_marks_its_other_lines_while_the_pane_is_on_it() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "Vjjc");
        type_text(&mut app, "these three lines");
        press(&mut app, "l");
        let screen = render(&mut app, 160, 24);
        let line_12 = screen.lines().find(|l| l.contains("12   12")).expect("line 12 on screen");
        assert!(line_12.contains("│   12"), "the first line of the range shows the bar: {line_12}");
        let line_13 = screen.lines().find(|l| l.contains("13 +    let client")).expect("line 13 on screen");
        assert!(line_13.contains("◇"), "the last line carries the draft mark: {line_13}");
    }

    #[test]
    fn below_120_columns_the_pane_is_a_page_and_h_goes_back_to_the_diff() {
        let mut app = with_review();
        press(&mut app, "k");
        app.handle_key(code(KeyCode::Enter));
        let page = render(&mut app, 100, 20);
        assert!(page.contains("on the MR · 1 thread") && !page.contains("Queue"), "the pane alone:\n{page}");
        press(&mut app, "h");
        let diff = render(&mut app, 100, 20);
        assert!(diff.contains("let client = Client::new()") && !diff.contains("on the MR · 1 thread"), "the diff alone:\n{diff}");
        assert!(app.open.as_ref().unwrap().pane.is_some(), "the pane waits for l");
    }

    /// Where `keys` stops, one press at a time, from the top.
    fn thread_stops(app: &mut App, keys: &str, presses: usize) -> Vec<Row> {
        (0..presses)
            .map(|_| {
                press(app, keys);
                app.open.as_ref().unwrap().row().cloned().unwrap()
            })
            .collect()
    }

    fn is_saved_fold(actions: &[Action]) -> bool {
        actions.iter().any(|a| matches!(a, Action::SaveState { .. }))
    }

    /// The review with the fixture's thread on `charge.rs` line 13 open again.
    fn with_open_thread() -> App {
        let mut app = with_review();
        let open = app.open.clone().unwrap();
        app.open = Some(open.relaid(|review| review.with_resolved(&"c0ffee00c0ffee00".into(), false)));
        app
    }

    const LINE_13: Row = Row::Line { file: 0, hunk: 0, index: 1 };

    #[test]
    fn bracket_n_skips_resolved_threads_and_says_how_to_reach_them() {
        let mut app = with_review();
        assert_eq!(thread_stops(&mut app, "]n", 2), [Row::Header, Row::Header], "the resolved line 13 is skipped");
        assert_eq!(app.live_toast().unwrap().text, "no open thread · T lists every thread");
    }

    #[test]
    fn bracket_n_stops_on_my_draft_reply_to_a_resolved_thread() {
        let mut app = with_review();
        let open = app.open.clone().unwrap();
        let reply = Draft::reply("c0ffee00c0ffee00".into(), "agreed");
        app.open = Some(open.relaid(|review| review.with_drafts(vec![reply])));
        assert_eq!(thread_stops(&mut app, "]n", 2), [LINE_13, Row::Header]);
    }

    #[test]
    fn bracket_n_skips_the_header_once_the_mr_thread_is_resolved() {
        let mut app = with_open_thread();
        let open = app.open.clone().unwrap();
        app.open = Some(open.relaid(|review| review.with_resolved(&"6a9c1750b2d6e4f0".into(), true)));
        assert_eq!(thread_stops(&mut app, "]n", 1), [LINE_13]);
    }

    #[test]
    fn bracket_n_opens_a_folded_file_and_lands_on_its_thread() {
        let mut app = with_open_thread();
        fold_every_file(&mut app, crate::diff::fold::Fold::Closed);
        assert!(!app.open.as_ref().unwrap().review.fold.file_is_open("src/pay/charge.rs"));
        press(&mut app, "g");
        let actions = press(&mut app, "]n");
        let open = app.open.as_ref().unwrap();
        assert!(open.review.fold.file_is_open("src/pay/charge.rs"), "the file opened on the way");
        assert_eq!(open.row(), Some(&LINE_13));
        assert!(is_saved_fold(&actions), "the unfold is kept like one done by hand");
    }

    #[test]
    fn bracket_n_saves_nothing_when_no_fold_is_in_the_way() {
        let mut app = with_open_thread();
        let actions = press(&mut app, "]n");
        assert_eq!(app.open.as_ref().unwrap().row(), Some(&LINE_13));
        assert!(!is_saved_fold(&actions), "{actions:?}");
    }

    #[test]
    fn bracket_n_opens_a_folded_hunk_of_an_open_file() {
        let mut app = with_open_thread();
        let Row::Line { hunk, .. } = LINE_13 else { unreachable!() };
        app.review_jump_to(|r| matches!(r, Row::Hunk { file: 0, index, .. } if *index == hunk));
        press(&mut app, "za");
        assert!(!app.open.as_ref().unwrap().review.fold.hunk_is_open("src/pay/charge.rs", hunk));
        assert_eq!(thread_stops(&mut app, "]n", 1), [LINE_13], "the hunk opened and the cursor is on the thread");
        assert!(app.open.as_ref().unwrap().review.fold.hunk_is_open("src/pay/charge.rs", hunk));
    }

    #[test]
    fn bracket_n_order_is_unchanged_when_nothing_is_folded() {
        let mut open_app = with_open_thread();
        fold_every_file(&mut open_app, crate::diff::fold::Fold::Open);
        press(&mut open_app, "g");
        let stops = thread_stops(&mut open_app, "]n", 4);
        let mut folded = with_open_thread();
        fold_every_file(&mut folded, crate::diff::fold::Fold::Closed);
        press(&mut folded, "g");
        assert_eq!(thread_stops(&mut folded, "]n", 4), stops, "folds change nothing about where ]n stops");
        assert_eq!(stops[..2], stops[2..], "it wraps around in the same order");
    }

    #[test]
    fn bracket_n_backwards_opens_a_fold_too() {
        let mut app = with_open_thread();
        fold_every_file(&mut app, crate::diff::fold::Fold::Closed);
        press(&mut app, "G");
        let actions = press(&mut app, "[n");
        assert_eq!(app.open.as_ref().unwrap().row(), Some(&LINE_13));
        assert!(is_saved_fold(&actions));
    }

    #[test]
    fn the_pane_keeps_its_thread_while_a_reply_is_written() {
        let mut app = with_review();
        walk_to_any_thread(&mut app, Toward::Next);
        press(&mut app, "lr");
        assert!(app.input.is_some());
        let open = app.open.clone().unwrap();
        let shown = open.pane.clone().unwrap().place;
        let other = open.rows.iter().position(|row| open.is_marked(row) && open.review.place_of(row).is_some_and(|p| p != shown)).unwrap();
        app.open = Some(Open { selected: other, ..open });
        app.follow_cursor();
        assert_eq!(app.open.as_ref().unwrap().pane.as_ref().map(|p| &p.place), Some(&shown));
        app.handle_key(code(KeyCode::Esc));
        app.follow_cursor();
        assert_ne!(app.open.as_ref().unwrap().pane.as_ref().map(|p| &p.place), Some(&shown), "without the box it follows again");
    }

    #[test]
    fn t_lists_every_thread_and_t_esc_or_q_close_it() {
        let mut app = with_review();
        press(&mut app, "T");
        assert_eq!((listed_place(&app), app.focus), (Some(Place::All), Focus::Side));
        assert_eq!(focused_thread(&app).as_deref(), Some("6a9c1750b2d6e4f0"), "the MR's own thread comes first");
        press(&mut app, "T");
        assert_eq!((listed_place(&app), app.focus), (None, Focus::Review));
        for close in [code(KeyCode::Esc), key('q')] {
            press(&mut app, "T");
            app.handle_key(close);
            assert_eq!(listed_place(&app), None);
        }
        press(&mut app, ":threads");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(listed_place(&app), Some(Place::All), "the palette opens it too");
    }

    #[test]
    fn walking_every_thread_r_and_capital_r_act_on_the_one_under_the_cursor() {
        let mut app = with_review();
        press(&mut app, "T");
        walk_to_thread(&mut app, Toward::Next);
        assert_eq!(focused_thread(&app).as_deref(), Some("9f2c0aa1d4e5b6c7"), "the thread off the diff, still open");
        walk_to_thread(&mut app, Toward::Next);
        assert_eq!(focused_thread(&app).as_deref(), Some("c0ffee00c0ffee00"), "the resolved one last");
        walk_to_thread(&mut app, Toward::Previous);
        assert_eq!(press(&mut app, "R"), vec![Action::Resolve { key: mr_key(), thread: "9f2c0aa1d4e5b6c7".into(), resolved: true }]);
        press(&mut app, "g");
        walk_to_thread(&mut app, Toward::Next);
        let mut actions = press(&mut app, "r");
        actions.extend(type_text(&mut app, "agreed"));
        let [Action::SaveDraft { draft, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(draft.reply_to(), Some(&"c0ffee00c0ffee00".into()), "resolving moved the thread off the diff down");
        assert_eq!(listed_place(&app), Some(Place::All));
    }

    #[test]
    fn e_and_d_in_every_thread_act_on_my_draft_and_keep_the_list() {
        let mut app = with_saved_draft();
        press(&mut app, "T");
        walk_to_thread(&mut app, Toward::Next);
        walk_to_thread(&mut app, Toward::Next);
        assert_eq!(app.draft_here(), Some(0));
        press(&mut app, "e");
        assert_eq!((app.input_label(), listed_place(&app)), ("edit draft".to_owned(), Some(Place::All)));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(deletes(&press(&mut app, "d")), [HeldDraftId(9)]);
    }

    #[test]
    fn enter_in_every_thread_takes_the_diff_to_the_line_and_opens_its_fold() {
        let mut app = with_review();
        fold_every_file(&mut app, crate::diff::fold::Fold::Closed);
        press(&mut app, "T");
        walk_to_thread(&mut app, Toward::Next);
        walk_to_thread(&mut app, Toward::Next);
        assert!(!app.open.as_ref().unwrap().review.fold.file_is_open("src/pay/charge.rs"));
        app.handle_key(code(KeyCode::Enter));
        let open = app.open.as_ref().unwrap();
        assert!(open.review.fold.file_is_open("src/pay/charge.rs"));
        assert_eq!(open.row().and_then(|row| open.review.place_of(row)), Some(Place::Line { file: 0, new: None, old: Some(13) }));
        assert!(open.pane.as_ref().unwrap().unfolded.contains(&"c0ffee00c0ffee00".into()), "a resolved thread unfolds as well");
        assert_eq!((listed_place(&app), app.focus), (Some(Place::All), Focus::Side));
        walk_to_thread(&mut app, Toward::Previous);
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.open.as_ref().unwrap().row(), Some(&Row::File { index: 0, open: true }), "a thread off the diff goes to its file");
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.open.as_ref().unwrap().row(), Some(&Row::Header), "the MR's own thread goes to the header");
    }

    #[test]
    fn moving_in_the_diff_leaves_every_thread_in_the_pane() {
        let mut app = with_review();
        press(&mut app, "Th");
        walk_to_any_thread(&mut app, Toward::Next);
        assert_eq!(app.focus, Focus::Review);
        let open = app.open.as_ref().unwrap();
        assert!(open.is_marked(open.row().unwrap()), "on a marked line");
        press(&mut app, "jk");
        assert_eq!(listed_place(&app), Some(Place::All));
    }

    #[test]
    fn in_zen_enter_in_every_thread_moves_the_diff_above_and_keeps_the_list() {
        let mut app = with_review();
        press(&mut app, "zzT");
        let list = render(&mut app, 138, 40);
        assert!(list.contains("the whole MR · 3 threads") && list.contains("@@ -12,4"), "the diff over the list:\n{list}");
        walk_to_thread(&mut app, Toward::Next);
        walk_to_thread(&mut app, Toward::Next);
        app.handle_key(code(KeyCode::Enter));
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.row().and_then(|row| open.review.place_of(row)), Some(Place::Line { file: 0, new: None, old: Some(13) }));
        assert_eq!((listed_place(&app), app.focus), (Some(Place::All), Focus::Side), "the list keeps the keys");
        assert!(render(&mut app, 138, 40).contains("▎✓   13      -    let client = Client::new();"));
        press(&mut app, "hT");
        assert_eq!(
            (listed_place(&app), app.focus, app.layout.zen),
            (None, Focus::Review, true),
            "T from the diff closes the list it shows"
        );
    }

    #[test]
    fn m_in_every_thread_keeps_mine_until_the_list_closes_and_the_keys_act_on_them() {
        let mut app = with_review();
        press(&mut app, "Tm");
        assert_eq!(focused_thread(&app).as_deref(), Some("c0ffee00c0ffee00"), "nina started the resolved thread only");
        walk_to_thread(&mut app, Toward::Next);
        assert_eq!(focused_thread(&app).as_deref(), Some("c0ffee00c0ffee00"), "nothing after it");
        assert_eq!(press(&mut app, "R"), vec![Action::Resolve { key: mr_key(), thread: "c0ffee00c0ffee00".into(), resolved: false }]);
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.open.as_ref().unwrap().row(), Some(&Row::Line { file: 0, hunk: 0, index: 1 }));
        press(&mut app, "hl");
        assert_eq!(app.open.as_ref().unwrap().pane.as_ref().unwrap().only_with, Some(Me::from("nina")), "kept while the list is open");
        let mut actions = press(&mut app, "r");
        actions.extend(type_text(&mut app, "agreed"));
        let [Action::SaveDraft { draft, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(draft.reply_to(), Some(&"c0ffee00c0ffee00".into()));
        press(&mut app, "m");
        assert_eq!(focused_thread(&app).as_deref(), Some("6a9c1750b2d6e4f0"), "m again lists every thread");
        press(&mut app, "mTT");
        assert_eq!(app.open.as_ref().unwrap().pane.as_ref().unwrap().only_with, None, "a new list shows every thread");
    }
}

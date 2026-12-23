//! The cursor keeps the note or the draft it was on while the lists around it change: drafts sort by level, so an
//! edit, a refresh or a refused write moves them, and `d` must never reach another draft than the one the reader picked.
use super::input::{place_of_draft, place_of_thread};
use super::pane::stop_of;
use super::relaid::{find_again, row_after_refresh};
use super::{App, ConversationList, Focus, Open, Publish};
use crate::forge::{HeldDraftId, NoteId, ThreadId};
use crate::review::{Conversation, Draft, DraftId, Entry, EntryKind, File, LocalDraftId, Place, Review, Row};
use std::sync::Arc;

/// A stop of a cursor, named whatever its place in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StopId {
    Note {
        thread: ThreadId,
        note: NoteId,
    },
    /// Under both its ids: a draft gets the forge's once saved, and two can end up as one there.
    Draft {
        local: Option<LocalDraftId>,
        held: Option<HeldDraftId>,
        reply_to: Option<ThreadId>,
    },
    /// The last row of the publish modal.
    PublishRow,
}

impl StopId {
    fn of_draft(draft: &Draft) -> Self {
        Self::Draft { local: draft.local_id, held: draft.id, reply_to: draft.reply_to().cloned() }
    }

    fn names_same_stop(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Draft { local, held, .. }, Self::Draft { local: other_local, held: other_held, .. }) => {
                (local.is_some() && local == other_local) || (held.is_some() && held == other_held)
            }
            _ => self == other,
        }
    }

    fn thread(&self) -> Option<&ThreadId> {
        match self {
            Self::Note { thread, .. } => Some(thread),
            Self::Draft { reply_to, .. } => reply_to.as_ref(),
            Self::PublishRow => None,
        }
    }

    fn shares_thread(&self, other: &Self) -> bool {
        self.thread().is_some() && self.thread() == other.thread()
    }

    /// How well this stop stands for `gone`, the lowest first: one of its kind in its thread, its thread, any other.
    fn distance_to(&self, gone: &Self) -> u8 {
        let same_kind = std::mem::discriminant(self) == std::mem::discriminant(gone);
        match (self.shares_thread(gone), same_kind) {
            (true, true) => 0,
            (true, false) => 1,
            (false, _) => 2,
        }
    }
}

/// Where the stop at `at` in `before` sits in `after`. Once it is gone, the nearest stop of `before` still there, those
/// of its thread first, then the ones that came after it.
fn followed_position(before: &[StopId], at: usize, after: &[StopId]) -> Option<usize> {
    let position = |was: &StopId| after.iter().position(|is| was.names_same_stop(is));
    let gone = before.get(at)?;
    let (earlier, later) = before.split_at(at);
    let nearest_first = later.iter().chain(earlier.iter().rev());
    let left = nearest_first.filter_map(|was| Some((was.distance_to(gone), position(was)?)));
    position(gone).or_else(|| left.min_by_key(|(distance, _)| *distance).map(|(_, position)| position))
}

fn stop_ids(review: &Review, conversations: &[Conversation], entries: &[Entry]) -> Vec<StopId> {
    let id_of = |entry: &Entry| match entry.kind {
        EntryKind::Draft(index) => review.drafts.get(index).map(StopId::of_draft),
        EntryKind::Note(index) => {
            let thread = review.thread(conversations[entry.conversation].thread.as_ref()?)?;
            Some(StopId::Note { thread: thread.id.clone(), note: thread.notes.get(index)?.id })
        }
    };
    entries.iter().map(id_of).collect::<Option<_>>().unwrap_or_default()
}

/// The stops of the thread rows under the line of `row`.
fn stop_ids_under(review: &Review, row: &Row) -> Vec<StopId> {
    let conversations = review.place_of(row).map(|place| review.conversations(&place)).unwrap_or_default();
    stop_ids(review, &conversations, &review.stops(&conversations))
}

/// Every thread row of the diff: its index in `rows` and its stop.
fn thread_rows(review: &Review, rows: &[Row]) -> (Vec<usize>, Vec<StopId>) {
    let first_rows = rows.iter().enumerate().filter(|(_, row)| matches!(row, Row::Thread { stop: 0, .. }));
    first_rows.flat_map(|(first, row)| (first..).zip(stop_ids_under(review, row))).unzip()
}

/// A row of the diff to find again once the diff is laid out another way.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bookmark {
    row: Row,
    /// The files `row` counts in.
    files: Arc<[File]>,
    /// On a thread row, every stop under its line.
    stops: Vec<StopId>,
}

impl Bookmark {
    /// The row among `rows`, laid out from `review`: a thread row by its note or draft, on whatever line it now hangs,
    /// any other by its file's path; `None` once that file is gone.
    pub(super) fn row_in(&self, review: &Review, rows: &[Row]) -> Option<Row> {
        self.thread_row_in(review, rows).or_else(|| row_after_refresh(&self.row, &self.files, &review.files))
    }

    fn thread_row_in(&self, review: &Review, rows: &[Row]) -> Option<Row> {
        let Row::Thread { stop, .. } = self.row else { return None };
        let (indexes, stops) = thread_rows(review, rows);
        rows.get(indexes[followed_position(&self.stops, stop, &stops)?]).cloned()
    }
}

/// The pane's stops before a change, its cursor on one of them.
pub(super) struct PaneStops {
    stops: Vec<StopId>,
    at: usize,
    /// The files its place counts in.
    files: Arc<[File]>,
}

impl Open {
    /// The row at `at`, to find again later; none on a gap.
    pub(super) fn bookmark(&self, at: usize) -> Option<Bookmark> {
        let row = self.rows.get(at).filter(|row| **row != Row::Gap)?.clone();
        let stops = if matches!(row, Row::Thread { .. }) { stop_ids_under(&self.review, &row) } else { vec![] };
        Some(Bookmark { row, files: Arc::clone(&self.review.files), stops })
    }

    /// Where the bookmarked row sits now, or the closest one left of its line, hunk or file.
    pub(super) fn find(&self, bookmark: &Bookmark) -> Option<usize> {
        find_again(&self.review, &self.rows, &bookmark.row_in(&self.review, &self.rows)?)
    }

    pub(super) fn pane_stops(&self) -> Option<PaneStops> {
        let ConversationList { conversations, entries, .. } = self.pane_view()?;
        let at = self.pane.as_ref()?.note.min(entries.len().saturating_sub(1));
        Some(PaneStops { stops: stop_ids(&self.review, &conversations, &entries), at, files: Arc::clone(&self.review.files) })
    }

    /// The pane's cursor on the stop it was on `before`: its file is found by path, and a thread or draft that left
    /// the pane's line takes the pane along. The pane closes once its file is gone and no other place
    /// lists the stop.
    pub(super) fn with_pane_followed(self, before: Option<PaneStops>) -> Self {
        let Some((before, pane)) = before.zip(self.pane.clone()) else { return self };
        let stop = before.stops.get(before.at);
        let same_file = place_after_refresh(&pane.place, &before.files, &self.review.files);
        let shows_stop = |place: &Place| stop.is_none_or(|stop| self.lists(&pane, place, stop));
        let shown = same_file.clone().filter(shows_stop);
        let place = shown.or_else(|| place_of_stop(&self.review, stop?).filter(shows_stop)).or(same_file);
        let open = self.with_pane(place.map(|place| super::Pane { place, ..pane }));
        let after = open.pane_stops().map(|after| after.stops).unwrap_or_default();
        open.with_pane_cursor(followed_position(&before.stops, before.at, &after))
    }

    /// Whether `pane` moved to `place` would list `stop`, or its thread.
    fn lists(&self, pane: &super::Pane, place: &Place, stop: &StopId) -> bool {
        let view = self.pane_view_of(&super::Pane { place: place.clone(), ..pane.clone() });
        stop_ids(&self.review, &view.conversations, &view.entries).iter().any(|is| stop.names_same_stop(is) || stop.shares_thread(is))
    }

    /// The pane's cursor on my draft `index`, when the pane lists it.
    fn with_pane_on_draft(self, index: usize) -> Self {
        let is_draft = |entry: &Entry| entry.kind == EntryKind::Draft(index);
        let at = self.pane_view().and_then(|view| view.entries.iter().position(is_draft));
        self.with_pane_cursor(at)
    }

    fn with_pane_cursor(self, at: Option<usize>) -> Self {
        let pane = self.pane.clone().map(|pane| super::Pane { note: at.unwrap_or(pane.note), ..pane });
        self.with_pane(pane)
    }

    /// `R` on an open thread sends it after the others: a cursor on one of its notes stays in place, on what comes
    /// next to read; any other follows its own note or draft.
    pub(super) fn with_thread_resolved(self, thread: &ThreadId) -> Self {
        let on_its_note = |view: Option<ConversationList>| {
            let stop = view.as_ref().and_then(stop_of);
            stop.is_some_and(|stop| matches!(stop.kind, EntryKind::Note(_)) && stop.thread.as_ref() == Some(thread))
        };
        let row_kept = on_its_note(self.row_view()).then_some(self.selected);
        let note_kept = self.pane.as_ref().map(|pane| pane.note).filter(|_| on_its_note(self.pane_view()));
        let next = self.relaid(|review| review.with_resolved(thread, true));
        let selected = row_kept.unwrap_or(next.selected);
        Self { selected, ..next }.with_pane_cursor(note_kept)
    }
}

/// `place` over the files `after`, its file found by path; `None` once that file is gone.
fn place_after_refresh(place: &Place, before: &[File], after: &[File]) -> Option<Place> {
    let moved = |file: usize| {
        let path = &before.get(file)?.new_path;
        after.iter().position(|f| f.new_path == *path)
    };
    Some(match *place {
        Place::Line { file, new, old } => Place::Line { file: moved(file)?, new, old },
        Place::File { file } => Place::File { file: moved(file)? },
        Place::OffDiff { file } => Place::OffDiff { file: moved(file)? },
        Place::Mr => Place::Mr,
        Place::All => Place::All,
    })
}

/// Where the thread or draft of `stop` hangs in `review`, the MR when its file left the diff; `None` once it is gone.
fn place_of_stop(review: &Review, stop: &StopId) -> Option<Place> {
    match stop.thread() {
        Some(thread) => review.thread(thread).map(|_| place_of_thread(review, thread)),
        None => {
            review.drafts.iter().find(|draft| stop.names_same_stop(&StopId::of_draft(draft))).map(|draft| place_of_draft(review, draft))
        }
    }
}

impl App {
    /// The pane's cursor on my draft `id`, when the pane lists it.
    pub(super) fn rest_pane_on(&mut self, id: DraftId) {
        self.update_open(|open| match open.review.drafts.iter().position(|draft| draft.is(id)) {
            Some(index) => open.with_pane_on_draft(index),
            None => open,
        });
    }

    /// The pane closed as its file left the diff: the keys, or those of the box over it once it closes, go to the diff.
    pub(super) fn give_the_keys_of_the_pane_back(&mut self) {
        if self.input.is_some() {
            self.compose_from = Focus::Review;
        } else if self.focus == Focus::Side {
            self.focus = Focus::Review;
        }
    }

    /// Runs `change`, the cursor of the publish modal kept on its draft.
    pub(super) fn following_the_publish_cursor(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.publish_stops();
        change(self);
        let after = self.publish_stops();
        self.publish = self.publish.take().map(|publish| {
            let selected = followed_position(&before, publish.selected, &after).unwrap_or(publish.selected);
            Publish { selected, ..publish }
        });
    }

    /// The rows of the publish modal, none while it is closed.
    fn publish_stops(&self) -> Vec<StopId> {
        let Some(open) = self.open.as_ref().filter(|_| self.publish.is_some()) else { return vec![] };
        let drafts = open.review.drafts_by_level().into_iter().map(|(_, draft)| StopId::of_draft(draft));
        drafts.chain([StopId::PublishRow]).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::review::{Anchor, Side};
    use crate::tui::app::test_support::*;

    /// A draft on line 13 of `charge.rs`, held by the forge as `id`.
    fn on_line_13(id: u64, body: &str) -> Draft {
        Draft::at(Anchor { path: "src/pay/charge.rs".into(), side: Side::New, line: 13 }, body).with_id(HeldDraftId(id))
    }

    /// The cursor on line 13 with `drafts` there, the pane open beside it.
    fn in_the_pane(drafts: Vec<Draft>) -> App {
        let mut app = with_opened(review().with_drafts(drafts));
        app.review_jump_to(|row| *row == ADDED_LINE_13);
        press(&mut app, "l");
        assert_eq!(app.focus, Focus::Side);
        app
    }

    /// The publish list open over `drafts`.
    fn in_the_publish_list(drafts: Vec<Draft>) -> App {
        let mut app = with_opened(review().with_drafts(drafts));
        press(&mut app, "P");
        app
    }

    /// In zen the drafts hang under their line: the cursor on the first of them.
    fn in_zen(drafts: Vec<Draft>) -> App {
        let mut app = with_opened(review().with_drafts(drafts));
        press(&mut app, "zz");
        app.review_jump_to(|row| *row == ADDED_LINE_13);
        press(&mut app, "j");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Thread { stop: 0, .. })));
        app
    }

    /// Line 13 of `charge.rs` in the pane.
    const ADDED_LINE: Place = Place::Line { file: 0, new: Some(13), old: None };

    fn reply(id: u64, thread: &str) -> Draft {
        Draft::reply(thread.into(), "agreed").with_id(HeldDraftId(id))
    }

    fn refresh(app: &mut App, drafts: Vec<Draft>) {
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review().with_drafts(drafts)), cached: None });
    }

    fn refuse_delete(app: &mut App, delete: &[Action]) {
        let [Action::DeleteDraft { key, held, .. }] = delete else { panic!("{delete:?}") };
        app.apply(Incoming::Failed { what: Failure::DraftDelete { key: key.clone(), held: held.clone() }, message: "HTTP 500".into() });
    }

    /// The draft `d` deletes: the one under the cursor.
    fn deleted_by_d(app: &mut App) -> Vec<HeldDraftId> {
        deletes(&press(app, "d"))
    }

    const WHERE_DRAFTS_ARE_LISTED: [fn(Vec<Draft>) -> App; 3] = [in_the_pane, in_the_publish_list, in_zen];

    #[test]
    fn a_draft_that_moves_up_once_edited_keeps_the_cursor() {
        for listed in [in_the_pane, in_zen] {
            let mut app = listed(vec![on_line_13(1, "aa"), on_line_13(2, "bb")]);
            press(&mut app, "je");
            assert_eq!(app.buffer.text(), "bb");
            app.handle_key(ctrl('u'));
            type_text(&mut app, "must fix: bb");
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
        }
    }

    #[test]
    fn a_draft_keeps_the_cursor_when_a_refresh_lists_a_more_serious_one_above_it() {
        for listed in WHERE_DRAFTS_ARE_LISTED {
            let mut app = listed(vec![on_line_13(1, "aa"), on_line_13(2, "bb")]);
            press(&mut app, "j");
            refresh(&mut app, vec![on_line_13(1, "aa"), on_line_13(2, "bb"), on_line_13(3, "must fix: cc")]);
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
        }
    }

    #[test]
    fn a_draft_the_forge_refused_to_delete_comes_back_without_taking_the_cursor() {
        for listed in WHERE_DRAFTS_ARE_LISTED {
            let mut app = listed(vec![on_line_13(1, "must fix: aa"), on_line_13(2, "bb"), on_line_13(3, "cc")]);
            let delete = press(&mut app, "d");
            refuse_delete(&mut app, &delete);
            assert_eq!(app.draft_count(), 3);
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)], "the draft the cursor had moved to");
        }
    }

    #[test]
    fn a_draft_gone_from_the_forge_gives_the_cursor_to_the_next_one() {
        for listed in WHERE_DRAFTS_ARE_LISTED {
            let mut app = listed(vec![on_line_13(1, "aa"), on_line_13(2, "bb"), on_line_13(3, "cc")]);
            press(&mut app, "j");
            refresh(&mut app, vec![on_line_13(4, "must fix: dd"), on_line_13(1, "aa"), on_line_13(3, "cc")]);
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(3)]);
        }
    }

    #[test]
    fn an_unsaved_draft_keeps_the_cursor_once_the_forge_holds_it() {
        for listed in WHERE_DRAFTS_ARE_LISTED {
            let unsaved = Draft { id: None, ..on_line_13(2, "bb") }.with_local_id(LocalDraftId(7));
            let mut app = listed(vec![on_line_13(1, "aa"), unsaved.clone()]);
            press(&mut app, "j");
            refresh(&mut app, vec![on_line_13(1, "aa"), on_line_13(3, "must fix: cc")]);
            app.apply(Incoming::DraftSaved { key: mr_key(), draft: Box::new(unsaved), id: HeldDraftId(2), body: "bb".into() });
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
        }
    }

    #[test]
    fn the_publish_row_keeps_the_cursor_when_a_refresh_brings_a_draft() {
        let mut app = in_the_publish_list(vec![on_line_13(1, "aa")]);
        press(&mut app, "j");
        refresh(&mut app, vec![on_line_13(1, "aa"), on_line_13(2, "bb")]);
        assert_eq!(app.publish.as_ref().unwrap().selected, 2);
        assert_eq!(press(&mut app, "d"), vec![]);
    }

    #[test]
    fn a_draft_moved_to_the_mr_keeps_the_cursor_of_the_publish_list() {
        let mut app = in_the_publish_list(vec![on_line_13(1, "aa"), on_line_13(2, "bb"), on_line_13(3, "cc")]);
        press(&mut app, "jm");
        press(&mut app, "e");
        assert_eq!(app.buffer.text(), "bb");
    }

    #[test]
    fn e_in_the_publish_list_leaves_the_pane_on_the_draft_it_edits() {
        let mut app = in_the_pane(vec![on_line_13(1, "aa"), on_line_13(2, "bb")]);
        press(&mut app, "Pje");
        type_text(&mut app, "!");
        assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
    }

    #[test]
    fn leaving_the_box_in_the_diff_gives_the_cursor_back_to_the_draft_a_refresh_moved() {
        let mut app = in_zen(vec![on_line_13(1, "aa"), on_line_13(2, "bb")]);
        press(&mut app, "je");
        refresh(&mut app, vec![on_line_13(1, "aa"), on_line_13(2, "bb"), on_line_13(3, "must fix: cc")]);
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
    }

    /// Two open threads on line 13, each with a reply of mine waiting, listed with `T`.
    fn with_two_replies() -> App {
        let mut app = with_review();
        let threads = discussions().into_iter().chain([thread_on_line_13("aaa", 1), thread_on_line_13("bbb", 1)]).collect();
        app.apply(Incoming::Discussions { key: mr_key(), discussions: threads });
        app.update_open(|open| open.with_drafts_changed(|_| vec![reply(1, "aaa"), reply(2, "bbb")]));
        press(&mut app, "T");
        walk_to_the_note_of(&mut app, "aaa");
        app
    }

    fn walk_to_the_note_of(app: &mut App, thread: &str) {
        while focused_thread(app).as_deref() != Some(thread) {
            press(app, "j");
        }
    }

    #[test]
    fn resolving_a_thread_leaves_the_cursor_where_it_was_on_the_next_one() {
        let mut app = with_two_replies();
        press(&mut app, "R");
        assert_eq!(focused_thread(&app).as_deref(), Some("bbb"));
    }

    #[test]
    fn resolving_a_thread_from_my_reply_keeps_the_cursor_on_the_reply() {
        let mut app = with_two_replies();
        press(&mut app, "jR");
        assert_eq!(deleted_by_d(&mut app), [HeldDraftId(1)]);
    }

    #[test]
    fn a_resolve_the_forge_refused_moves_the_thread_back_and_not_the_cursor() {
        let mut app = with_two_replies();
        press(&mut app, "Rj");
        app.apply(Incoming::Failed {
            what: Failure::Resolve { key: mr_key(), thread: "aaa".into(), resolved: true },
            message: "HTTP 403".into(),
        });
        assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
    }

    /// `charge.rs` with the hunks of `diff`.
    fn charge_with(diff: &str) -> DiffFile {
        DiffFile { diff: diff.into(), old_path: "src/pay/charge.rs".into(), new_path: "src/pay/charge.rs".into(), ..DiffFile::default() }
    }

    fn push(app: &mut App, files: &[DiffFile], drafts: Vec<Draft>) {
        let review = Review::new(mr(), files, discussions(), &[]).with_drafts(drafts);
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
    }

    #[test]
    fn a_push_that_adds_a_hunk_above_keeps_the_cursor_on_its_draft() {
        let hunks = "@@ -1 +1 @@\n-old\n+new\n@@ -12,2 +12,3 @@\n a\n+b\n+c\n d\n";
        for listed in WHERE_DRAFTS_ARE_LISTED {
            let drafts = vec![on_line_13(1, "aa"), on_line_13(2, "bb"), on_line_13(3, "cc")];
            let mut app = listed(drafts.clone());
            press(&mut app, "j");
            push(&mut app, &[charge_with(hunks)], drafts);
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
        }
    }

    #[test]
    fn a_push_that_moves_the_line_of_a_draft_takes_the_cursor_along() {
        let on = |line: u32, id: u64| {
            Draft::at(Anchor { path: "src/pay/charge.rs".into(), side: Side::New, line }, "nit").with_id(HeldDraftId(id))
        };
        for listed in WHERE_DRAFTS_ARE_LISTED {
            let mut app = listed(vec![on(13, 1), on(12, 2)]);
            push(&mut app, &[charge_with("@@ -12,2 +12,4 @@\n+z\n a\n+b\n c\n")], vec![on(14, 1), on(13, 2)]);
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(1)]);
        }
    }

    #[test]
    fn a_push_that_adds_a_file_before_keeps_the_pane_on_its_own_file() {
        let mut app = in_the_pane(vec![on_line_13(1, "aa")]);
        let added =
            DiffFile { diff: "@@ -13 +13 @@\n-a\n+b\n".into(), old_path: "aa.rs".into(), new_path: "aa.rs".into(), ..DiffFile::default() };
        let theirs = Draft::at(Anchor { path: "aa.rs".into(), side: Side::New, line: 13 }, "must fix: zz").with_id(HeldDraftId(9));
        push(&mut app, &[added, diffs()[0].clone()], vec![theirs, on_line_13(1, "aa")]);
        assert_eq!(deleted_by_d(&mut app), [HeldDraftId(1)]);
    }

    #[test]
    fn a_push_that_drops_the_file_of_the_pane_closes_it_and_gives_the_keys_to_the_diff() {
        let mut app = in_the_pane(vec![on_line_13(1, "aa")]);
        app.open_pane(Place::Line { file: 1, new: Some(1), old: None });
        push(&mut app, &diffs()[..1], vec![]);
        assert_eq!((listed_place(&app), app.focus), (None, Focus::Review));
    }

    #[test]
    fn a_push_that_drops_the_file_of_a_draft_or_thread_the_forge_still_holds_never_gives_the_keys_to_another_draft() {
        let on_the_mr = Draft::new(Destination::Mr, "overall").with_id(HeldDraftId(1));
        let on_the_file = Draft::at(Anchor { path: "Cargo.lock".into(), side: Side::New, line: 1 }, "why?").with_id(HeldDraftId(2));
        let mut on_a_thread = thread_on_line_13("aaa", 1);
        let position = on_a_thread.notes[0].position.as_mut().unwrap();
        (position.old_path, position.new_path) = ("Cargo.lock".into(), "Cargo.lock".into());
        position.line = crate::forge::LineRef { old: None, new: Some(1) };
        for (threads, drafts) in [(vec![], vec![on_the_mr.clone(), on_the_file]), (vec![on_a_thread], vec![on_the_mr])] {
            let read = |files: &[DiffFile]| Review::new(mr(), files, threads.clone(), &[]).with_drafts(drafts.clone());
            let mut app = with_opened(read(&diffs()));
            app.open_pane(Place::Line { file: 1, new: Some(1), old: None });
            assert!(app.stop_here().is_some(), "the pane lists it");
            app.apply(Incoming::Review { key: mr_key(), review: Box::new(read(&diffs()[..1])), cached: None });
            assert_eq!((listed_place(&app), app.focus), (None, Focus::Review));
            assert_eq!(press(&mut app, "d"), vec![]);
            assert_eq!(app.draft_count(), drafts.len());
        }
    }

    #[test]
    fn a_reply_box_whose_pane_a_refresh_closed_gives_the_keys_to_the_diff() {
        let read = |files: &[DiffFile]| Review::new(mr(), files, vec![thread_on_line_13("aaa", 1)], &[]);
        for leave in [KeyCode::Esc, KeyCode::Enter] {
            let mut app = with_opened(read(&[charge_with("@@ -1 +1 @@\n-old\n+new\n")]));
            press(&mut app, "zz");
            app.open_pane(Place::OffDiff { file: 0 });
            press(&mut app, "ragreed");
            app.apply(Incoming::Review { key: mr_key(), review: Box::new(read(&diffs())), cached: None });
            render(&mut app, 138, 40);
            assert_eq!((listed_place(&app), app.input.is_some()), (None, true), "its line reads in the diff again");
            app.handle_key(code(leave));
            assert_eq!(app.focus, Focus::Review);
        }
    }

    #[test]
    fn a_thread_someone_resolves_keeps_the_cursor_instead_of_giving_it_to_my_draft() {
        for draft in [on_line_13(1, "aa"), reply(1, "aaa")] {
            let mut app = with_opened(review().with_drafts(vec![draft]));
            app.apply(Incoming::Discussions { key: mr_key(), discussions: vec![thread_on_line_13("aaa", 3)] });
            app.open_pane(ADDED_LINE);
            press(&mut app, "j");
            app.update_open(|open| open.relaid(|review| review.with_resolved(&"aaa".into(), true)));
            assert_eq!((focused_thread(&app).as_deref(), app.draft_here()), (Some("aaa"), None));
        }
    }

    #[test]
    fn an_edit_the_forge_refused_opens_its_box_and_leaves_the_cursor_on_the_draft_it_was_on() {
        for listed in [in_the_pane, in_zen] {
            let mut app = listed(vec![on_line_13(1, "aa"), on_line_13(2, "bb"), on_line_13(3, "cc")]);
            press(&mut app, "e");
            let update = type_text(&mut app, "!");
            let [Action::UpdateDraft { key, held, draft, .. }] = update.as_slice() else { panic!("{update:?}") };
            press(&mut app, "jj");
            let what = Failure::DraftUpdate { key: key.clone(), held: held.clone(), wanted: draft.body.clone() };
            app.apply(Incoming::Failed { what, message: "HTTP 500".into() });
            assert_eq!(app.input_label(), "edit draft");
            app.handle_key(code(KeyCode::Esc));
            assert_eq!(deleted_by_d(&mut app), [HeldDraftId(3)]);
        }
    }

    #[test]
    fn folding_a_resolved_thread_from_my_reply_keeps_the_cursor_on_the_reply() {
        let mut app = with_opened(review().with_drafts(vec![reply(1, "aaa"), reply(2, "bbb")]));
        app.apply(Incoming::Discussions { key: mr_key(), discussions: vec![thread_on_line_13("aaa", 3), thread_on_line_13("bbb", 1)] });
        app.update_open(|open| open.relaid(|review| review.with_resolved(&"aaa".into(), true).with_resolved(&"bbb".into(), true)));
        app.open_pane(ADDED_LINE);
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "jjj");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(deleted_by_d(&mut app), [HeldDraftId(1)]);
    }

    #[test]
    fn resolving_a_thread_from_the_diff_leaves_the_list_on_the_thread_it_was_on() {
        let mut app = with_two_replies();
        walk_to_the_note_of(&mut app, "bbb");
        app.focus = Focus::Review;
        app.review_jump_to(|row| *row == ADDED_LINE_13);
        press(&mut app, "R");
        assert!(app.open.as_ref().unwrap().review.thread(&"aaa".into()).unwrap().resolved);
        assert_eq!(focused_thread(&app).as_deref(), Some("bbb"));
    }
}

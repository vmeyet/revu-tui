//! The cursor keeps the note or the draft it was on while the lists around it change: drafts sort by level, so an
//! edit, a refresh or a refused write moves them, and `d` must never reach another draft than the one the reader picked.
use super::relaid::{find_again, row_after_refresh};
use super::{App, ConversationList, Open, Publish};
use crate::forge::{HeldDraftId, NoteId, ThreadId};
use crate::review::{Conversation, Draft, Entry, EntryKind, File, LocalDraftId, Review, Row};
use std::sync::Arc;

/// A stop of a cursor, named whatever its place in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum StopId {
    Note(ThreadId, NoteId),
    /// Under both its ids: a draft gets the forge's once saved, and two can end up as one there.
    Draft {
        local: Option<LocalDraftId>,
        held: Option<HeldDraftId>,
    },
    /// The last row of the publish modal.
    PublishRow,
}

impl StopId {
    fn of_draft(draft: &Draft) -> Self {
        Self::Draft { local: draft.local_id, held: draft.id }
    }

    fn names_same_stop(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Draft { local, held }, Self::Draft { local: other_local, held: other_held }) => {
                (local.is_some() && local == other_local) || (held.is_some() && held == other_held)
            }
            _ => self == other,
        }
    }
}

/// Where the stop at `at` in `before` sits in `after`. Once it is gone, the nearest stop of `before` still there, the
/// ones that came after it first.
fn follow(before: &[StopId], at: usize, after: &[StopId]) -> Option<usize> {
    let (earlier, from_it_on) = before.split_at_checked(at)?;
    let mut nearest_first = from_it_on.iter().chain(earlier.iter().rev());
    nearest_first.find_map(|was| after.iter().position(|is| was.names_same_stop(is)))
}

fn stop_ids(review: &Review, conversations: &[Conversation], entries: &[Entry]) -> Vec<StopId> {
    let id_of = |entry: &Entry| match entry.kind {
        EntryKind::Draft(index) => review.drafts.get(index).map(StopId::of_draft),
        EntryKind::Note(index) => {
            let thread = review.thread(conversations[entry.conversation].thread.as_ref()?)?;
            Some(StopId::Note(thread.id.clone(), thread.notes.get(index)?.id))
        }
    };
    entries.iter().map(id_of).collect::<Option<_>>().unwrap_or_default()
}

/// The stops of the thread rows under the line of `row`.
fn stop_ids_under(review: &Review, row: &Row) -> Vec<StopId> {
    let conversations = review.place_of(row).map(|place| review.conversations(&place)).unwrap_or_default();
    stop_ids(review, &conversations, &review.stops(&conversations))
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
    /// The row as `review` has it, its file found by path and its note or draft by id; `None` once that file is gone.
    pub(super) fn row_in(&self, review: &Review) -> Option<Row> {
        let row = row_after_refresh(&self.row, &self.files, &review.files)?;
        let Row::Thread { file, hunk, new, old, stop } = row else { return Some(row) };
        let stop = follow(&self.stops, stop, &stop_ids_under(review, &row)).unwrap_or(stop);
        Some(Row::Thread { file, hunk, new, old, stop })
    }
}

/// The pane's stops before the review changed, its cursor on one of them.
pub(super) struct PaneStops {
    stops: Vec<StopId>,
    at: usize,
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
        find_again(&self.review, &self.rows, &bookmark.row_in(&self.review)?)
    }

    pub(super) fn pane_stops(&self) -> Option<PaneStops> {
        let ConversationList { conversations, entries, .. } = self.pane_view()?;
        let at = self.pane.as_ref()?.note.min(entries.len().saturating_sub(1));
        Some(PaneStops { stops: stop_ids(&self.review, &conversations, &entries), at })
    }

    /// The pane's cursor on the stop it was on among `before`.
    pub(super) fn with_pane_followed(self, before: Option<&PaneStops>) -> Self {
        let after = self.pane_stops();
        let at = before.zip(after).and_then(|(before, after)| follow(&before.stops, before.at, &after.stops));
        self.with_pane_cursor(at)
    }

    /// The pane's cursor on my draft `index`, when the pane lists it.
    pub(super) fn with_pane_on_draft(self, index: usize) -> Self {
        let is_draft = |entry: &Entry| entry.kind == EntryKind::Draft(index);
        let at = self.pane_view().and_then(|view| view.entries.iter().position(is_draft));
        self.with_pane_cursor(at)
    }

    fn with_pane_cursor(self, at: Option<usize>) -> Self {
        let pane = self.pane.clone().map(|pane| super::Pane { note: at.unwrap_or(pane.note), ..pane });
        self.with_pane(pane)
    }

    /// `R` on an open thread sends it after the others: a cursor on one of its notes stays in place, on what comes
    /// next to read, and one on a draft follows the draft.
    pub(super) fn with_thread_resolved(self, thread: &ThreadId) -> Self {
        let on_a_note =
            |view: Option<ConversationList>| matches!(view.and_then(|v| v.focused), Some(Entry { kind: EntryKind::Note(_), .. }));
        let row_kept = on_a_note(self.row_view()).then_some(self.selected);
        let note_kept = self.pane.as_ref().map(|pane| pane.note).filter(|_| on_a_note(self.pane_view()));
        let next = self.relaid(|review| review.with_resolved(thread, true));
        let selected = row_kept.unwrap_or(next.selected);
        Self { selected, ..next }.with_pane_cursor(note_kept)
    }
}

impl App {
    /// Runs `change`, the cursor of the publish modal kept on its draft.
    pub(super) fn following_the_publish_cursor(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.publish_stops();
        change(self);
        let after = self.publish_stops();
        self.publish = self.publish.take().map(|publish| {
            let selected = follow(&before, publish.selected, &after).unwrap_or(publish.selected);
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
        let reply = |id: u64, thread: &str| Draft::reply(thread.into(), "agreed").with_id(HeldDraftId(id));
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
        app.apply(Incoming::Failed { what: Failure::Resolve { thread: "aaa".into(), resolved: true }, message: "HTTP 403".into() });
        assert_eq!(deleted_by_d(&mut app), [HeldDraftId(2)]);
    }
}

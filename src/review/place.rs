//! Where conversations live: the anchor column's marks per line, and what the right pane lists
//! for one place (a line, the MR itself, a whole file, a file's threads off the diff, or all of them).
use super::{Anchor, Draft, File, Level, Review, Row, Side, Thread, by_level};
use crate::forge::{NoteLines, Position, ThreadId};
use std::collections::BTreeMap;

/// The most pressing thing on a line, in rising order: an unresolved thread outranks my draft,
/// which outranks threads that are all resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Mark {
    Resolved,
    Draft,
    Unresolved,
}

/// What the anchor column shows for one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Marker {
    pub(crate) mark: Mark,
    /// Threads and new drafts on the line; replies in a thread count with their thread.
    pub(crate) count: usize,
    /// One of my drafts on the line has not reached the forge yet.
    pub(crate) unsaved: bool,
    /// The most serious level among the unresolved threads and my drafts on the line.
    pub(crate) level: Option<Level>,
}

impl Marker {
    fn merge(self, other: Self) -> Self {
        Self {
            mark: self.mark.max(other.mark),
            count: self.count + other.count,
            unsaved: self.unsaved || other.unsaved,
            level: [self.level, other.level].into_iter().flatten().min(),
        }
    }
}

/// Markers by path, then by `(side, line)`, built once per review; drawn rows look them up by a borrowed path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Markers(BTreeMap<String, BTreeMap<(Side, u32), Marker>>);

impl Markers {
    pub(crate) fn at(&self, path: &str, side: Side, line: u32) -> Option<Marker> {
        self.0.get(path)?.get(&(side, line)).copied()
    }

    fn add(&mut self, anchor: &Anchor, marker: Marker) {
        let lines = self.0.entry(anchor.path.clone()).or_default();
        lines.entry((anchor.side, anchor.line)).and_modify(|old| *old = old.merge(marker)).or_insert(marker);
    }
}

/// Where the pane looks: a line of a file (both numbers of a context line), the MR, a whole file, a file's
/// threads whose line is not in the diff, or every conversation of the MR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Line { file: usize, new: Option<u32>, old: Option<u32> },
    Mr,
    File { file: usize },
    OffDiff { file: usize },
    All,
}

/// Where one conversation hangs: on the MR, on a whole file of the diff by its index, on a line of the diff, or on a
/// line the diff does not have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Spot {
    Mr,
    File(usize),
    Line(Anchor),
    OffDiff(Anchor, NoteLines),
}

/// One entry of the pane: a thread with my replies to it, or a draft that starts a new thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Conversation {
    pub(crate) thread: Option<ThreadId>,
    /// Indexes into `Review::drafts`: my replies to `thread`, or the one new draft.
    pub(crate) drafts: Vec<usize>,
}

/// One stop of the cursor among the conversations of a place: a note of a thread, or one of my drafts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) conversation: usize,
    pub(crate) kind: EntryKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryKind {
    /// The note at this index of the thread.
    Note(usize),
    /// The draft at this index of `Review::drafts`.
    Draft(usize),
}

impl Review {
    /// A thread reads as one row in the diff until it is unfolded.
    pub(crate) fn reads_folded(&self, thread: &Thread) -> bool {
        !self.unfolded.contains(&thread.id)
    }

    /// The cursor stops of `conversations` where they read in the diff: a folded thread is one stop on its first
    /// note, an unfolded one each of its notes then my replies, my new draft its own.
    pub(crate) fn stops(&self, conversations: &[Conversation]) -> Vec<Entry> {
        let stops_of = |(index, conversation): (usize, &Conversation)| {
            let drafts = conversation.drafts.iter().map(|&draft| EntryKind::Draft(draft));
            let kinds: Vec<EntryKind> = match conversation.thread.as_ref().and_then(|id| self.thread(id)) {
                Some(thread) if self.reads_folded(thread) => vec![EntryKind::Note(0)],
                Some(thread) => (0..thread.notes.len()).map(EntryKind::Note).chain(drafts).collect(),
                None => drafts.collect(),
            };
            kinds.into_iter().map(move |kind| Entry { conversation: index, kind })
        };
        conversations.iter().enumerate().flat_map(stops_of).collect()
    }

    /// Every line carrying a thread or one of my drafts, with what its anchor column shows.
    pub(crate) fn markers(&self) -> Markers {
        let mut markers = Markers::default();
        for thread in self.threads.iter().filter(|t| t.off_diff.is_none()) {
            let Some(anchor) = &thread.anchor else { continue };
            markers.add(anchor, self.marker_of_thread(thread));
        }
        for draft in self.drafts.iter() {
            let Some(anchor) = draft.anchor() else { continue };
            markers.add(&anchor, Marker { mark: Mark::Draft, count: 1, unsaved: draft.id.is_none(), level: draft.level() });
        }
        markers
    }

    fn marker_of_thread(&self, thread: &Thread) -> Marker {
        let mark = if thread.resolved { Mark::Resolved } else { Mark::Unresolved };
        let unsaved = self.replies_to(&thread.id).any(|(_, d)| d.id.is_none());
        let replied = self.replies_to(&thread.id).next().is_some();
        let level = if thread.resolved { None } else { thread.level() };
        Marker { mark: if replied { mark.max(Mark::Draft) } else { mark }, count: 1, unsaved, level }
    }

    /// The most pressing mark among the conversations at `place`, by the anchor column's rule.
    pub(crate) fn mark_at(&self, place: &Place) -> Option<Mark> {
        let threads = self.threads_in(place).into_iter().map(|t| self.marker_of_thread(t).mark);
        let drafts = self.new_drafts_in(place).into_iter().map(|_| Mark::Draft);
        threads.chain(drafts).max()
    }

    /// The marker a row shows: both sides of a context line, both lines of an inline pair.
    pub(crate) fn marker_of(&self, markers: &Markers, row: &Row) -> Option<Marker> {
        let Place::Line { file, new, old } = self.place_of(row)? else { return None };
        let file = &self.files[file];
        let new = new.and_then(|n| markers.at(&file.new_path, Side::New, n));
        let old = old.and_then(|n| markers.at(&file.old_path, Side::Old, n));
        match (new, old) {
            (Some(a), Some(b)) => Some(a.merge(b)),
            (a, b) => a.or(b),
        }
    }

    /// The place a row stands for in the pane, a thread row the place of its line; the header is the MR itself, a
    /// file's row the whole file.
    pub(crate) fn place_of(&self, row: &Row) -> Option<Place> {
        match row {
            Row::Line { file, hunk, index } => {
                let line = &self.files[*file].hunks[*hunk].lines[*index];
                Some(Place::Line { file: *file, new: line.new, old: line.old })
            }
            Row::Pair { file, hunk, removed, added } => {
                let lines = &self.files[*file].hunks[*hunk].lines;
                Some(Place::Line { file: *file, new: lines[*added].new, old: lines[*removed].old })
            }
            Row::Context { file, old, new, .. } => Some(Place::Line { file: *file, new: Some(*new), old: Some(*old) }),
            Row::Thread { file, new, old, .. } => Some(Place::Line { file: *file, new: *new, old: *old }),
            Row::Header => Some(Place::Mr),
            Row::File { index, .. } => Some(Place::File { file: *index }),
            Row::Hunk { .. } | Row::Gap => None,
        }
    }

    /// What the pane lists at `place`: unresolved threads, then my new drafts, then resolved
    /// threads; threads oldest first and drafts most serious first, or in diff order when the pane lists them all.
    pub(crate) fn conversations(&self, place: &Place) -> Vec<Conversation> {
        let threads = self.threads_in(place);
        let (resolved, open): (Vec<&Thread>, Vec<&Thread>) = threads.into_iter().partition(|t| t.resolved);
        let with_replies =
            |t: &Thread| Conversation { thread: Some(t.id.clone()), drafts: self.replies_to(&t.id).map(|(i, _)| i).collect() };
        let new_drafts = by_level(self.new_drafts_in(place));
        let new_drafts = new_drafts.into_iter().map(|(index, _)| Conversation { thread: None, drafts: vec![index] }).collect();
        let groups = [open.into_iter().map(with_replies).collect(), new_drafts, resolved.into_iter().map(with_replies).collect()];
        groups.into_iter().flat_map(|group| if *place == Place::All { self.in_diff_order(group) } else { group }).collect()
    }

    /// The MR's own conversations first, then files as the diff lists them: those on the whole file, its lines in
    /// order, then its threads off the diff.
    fn in_diff_order(&self, group: Vec<Conversation>) -> Vec<Conversation> {
        let rank = |anchor: &Anchor| self.file_of(anchor).map_or(usize::MAX, |file| file + 1);
        let mut sorted = group;
        sorted.sort_by_cached_key(|conversation| match self.spot(conversation) {
            Spot::Mr => (0, false, 0),
            Spot::File(file) => (file + 1, false, 0),
            Spot::Line(anchor) => (rank(&anchor), false, anchor.line),
            Spot::OffDiff(anchor, _) => (rank(&anchor), true, anchor.line),
        });
        sorted
    }

    /// Whether I wrote a note of the conversation; a draft counts too, since every draft is mine.
    pub(crate) fn takes_part(&self, conversation: &Conversation, me: &crate::forge::Me) -> bool {
        let thread = conversation.thread.as_ref().and_then(|id| self.thread(id));
        !conversation.drafts.is_empty() || thread.is_some_and(|t| t.notes.iter().any(|note| note.written_by(me)))
    }

    /// Where a conversation hangs: its thread's spot, or its new draft's line.
    pub(crate) fn spot(&self, conversation: &Conversation) -> Spot {
        if let Some(thread) = conversation.thread.as_ref().and_then(|id| self.thread(id)) {
            return thread.spot();
        }
        match conversation.drafts.first().and_then(|&index| self.drafts.get(index)?.anchor()) {
            Some(anchor) => Spot::Line(anchor),
            None => Spot::Mr,
        }
    }

    /// The file the anchor hangs in, on its line or among its threads off the diff, also when it was renamed since.
    pub(crate) fn file_of(&self, anchor: &Anchor) -> Option<usize> {
        self.file_named(anchor.side, &anchor.path)
    }

    /// The file at `path` on `side`, one that exists there first: a file added where another left has its path too.
    fn file_on(&self, side: Side, path: &str) -> Option<usize> {
        let at_path = |file: &File| file.path_on(side) == path;
        let exact = self.files.iter().position(|file| at_path(file) && file.exists_on(side));
        exact.or_else(|| self.files.iter().position(at_path))
    }

    /// The file at `path` on `side`, else the one at `path` on the other side: a file renamed since is still found.
    pub(crate) fn file_named(&self, side: Side, path: &str) -> Option<usize> {
        let other = match side {
            Side::New => Side::Old,
            Side::Old => Side::New,
        };
        self.file_on(side, path).or_else(|| self.file_on(other, path))
    }

    /// The file a position is in, else the one that still has one of its two paths.
    pub(crate) fn file_at(&self, position: &Position) -> Option<usize> {
        let still_named = |file: &File| file.new_path == position.new_path || file.old_path == position.old_path;
        self.file_on(position.line.side(), position.path()).or_else(|| self.files.iter().position(still_named))
    }

    /// Whether the anchor hangs in the file at this index. Every file row drawn asks it of every thread, so the paths
    /// of this one file are read before those of all the others.
    pub(crate) fn hangs_in(&self, anchor: &Anchor, file: usize) -> bool {
        let (old_path, new_path) = (&self.files[file].old_path, &self.files[file].new_path);
        [old_path, new_path].contains(&&anchor.path) && self.file_of(anchor) == Some(file)
    }

    /// The code on the anchor's line, when the diff shows it.
    pub(crate) fn line_text(&self, anchor: &Anchor) -> Option<&str> {
        self.files.iter().find_map(|file| file.line_at(anchor)).map(|line| line.text.as_str())
    }

    /// Whether the row shows the anchor's line.
    pub(crate) fn row_holds(&self, row: &Row, anchor: &Anchor) -> bool {
        let Some(Place::Line { file, new, old }) = self.place_of(row) else { return false };
        let number = match anchor.side {
            Side::New => new,
            Side::Old => old,
        };
        number == Some(anchor.line) && self.file_on(anchor.side, &anchor.path) == Some(file)
    }

    /// Threads anchored in the diff that `place` does not show: the footer's "n more in this file".
    pub(crate) fn others_in_file(&self, place: &Place) -> usize {
        let Place::Line { file, .. } = place else { return 0 };
        let here: Vec<&str> = self.threads_in(place).iter().map(|t| t.id.as_str()).collect();
        self.threads
            .iter()
            .filter(|t| t.off_diff.is_none() && !here.contains(&t.id.as_str()))
            .filter(|t| t.anchor.as_ref().is_some_and(|a| self.hangs_in(a, *file)))
            .count()
    }

    /// The text of the lines a note covers, first to last, on the side it hangs on:
    /// what a suggestion in that note replaces.
    pub(crate) fn text_at(&self, position: &Position) -> Vec<String> {
        let Some(file) = self.file_at(position).map(|index| &self.files[index]) else { return vec![] };
        let side = position.line.side();
        let number = |line: crate::forge::LineRef| match side {
            Side::New => line.new,
            Side::Old => line.old,
        };
        let Some(last) = number(position.line) else { return vec![] };
        let first = position.start.and_then(number).unwrap_or(last);
        file.hunks
            .iter()
            .flat_map(|h| &h.lines)
            .filter(|l| match side {
                Side::New => l.new.is_some_and(|n| (first..=last).contains(&n)),
                Side::Old => l.old.is_some_and(|n| (first..=last).contains(&n)),
            })
            .map(|l| l.text.clone())
            .collect()
    }

    fn threads_in(&self, place: &Place) -> Vec<&Thread> {
        match place {
            Place::Line { file, new, old } => {
                let file = &self.files[*file];
                let new = new.map(|n| self.threads_at(&file.new_path, Side::New, n)).unwrap_or_default();
                let old = old.map(|n| self.threads_at(&file.old_path, Side::Old, n)).unwrap_or_default();
                new.into_iter().chain(old).collect()
            }
            Place::Mr => self.threads.iter().filter(|t| t.anchor.is_none() && t.file.is_none()).collect(),
            Place::File { file } => self.threads.iter().filter(|t| t.file == Some(*file)).collect(),
            Place::OffDiff { file } => self.off_diff(*file),
            Place::All => self.threads.iter().collect(),
        }
    }

    fn new_drafts_in(&self, place: &Place) -> Vec<(usize, &Draft)> {
        let starts_a_thread = |(_, draft): &(usize, &Draft)| draft.reply_to().is_none();
        match place {
            Place::Line { file, new, old } => {
                let file = &self.files[*file];
                let new = new.map(|n| self.drafts_at(&file.new_path, Side::New, n)).unwrap_or_default();
                let old = old.map(|n| self.drafts_at(&file.old_path, Side::Old, n)).unwrap_or_default();
                new.into_iter().chain(old).collect()
            }
            Place::Mr => self.drafts.iter().enumerate().filter(|(_, d)| d.anchor().is_none()).filter(starts_a_thread).collect(),
            Place::All => self.drafts.iter().enumerate().filter(starts_a_thread).collect(),
            Place::File { .. } | Place::OffDiff { .. } => vec![],
        }
    }

    fn replies_to<'a>(&'a self, thread: &'a ThreadId) -> impl Iterator<Item = (usize, &'a Draft)> + 'a {
        self.drafts.iter().enumerate().filter(move |(_, d)| d.reply_to() == Some(thread))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{path_taken_again, renamed, review, review_with_file_thread, with_threads_outdated};
    use super::*;
    use crate::forge::{DiffFile, LineRef};
    use crate::review::{Anchor, Destination};

    fn old_13() -> Anchor {
        Anchor { path: "src/pay/charge.rs".into(), side: Side::Old, line: 13 }
    }

    /// The removed line 13 of charge.rs, where the fixture's live thread sits.
    fn removed_line() -> Row {
        Row::Line { file: 0, hunk: 0, index: 1 }
    }

    #[test]
    fn a_line_shows_its_most_pressing_mark_and_counts_threads_and_new_drafts() {
        let review = review().with_resolved(&"c0ffee00c0ffee00".into(), false);
        let markers = review.markers();
        assert_eq!(
            review.marker_of(&markers, &removed_line()),
            Some(Marker { mark: Mark::Unresolved, count: 1, unsaved: false, level: None })
        );
        assert_eq!(review.marker_of(&markers, &Row::Line { file: 0, hunk: 0, index: 0 }), None);
        let with_draft = review.with_drafts(vec![Draft::at(old_13(), "nit")]);
        let markers = with_draft.markers();
        let marker = with_draft.marker_of(&markers, &removed_line()).unwrap();
        assert_eq!((marker.mark, marker.count, marker.unsaved), (Mark::Unresolved, 2, true), "the unsaved draft shows");
    }

    #[test]
    fn a_draft_outranks_resolved_threads_and_a_reply_marks_its_threads_line() {
        let review = review().with_resolved(&"c0ffee00c0ffee00".into(), true);
        let markers = review.markers();
        assert_eq!(review.marker_of(&markers, &removed_line()).unwrap().mark, Mark::Resolved);
        let replied = review.with_drafts(vec![Draft::reply("c0ffee00c0ffee00".into(), "agreed").with_id(crate::forge::HeldDraftId(3))]);
        let markers = replied.markers();
        let marker = replied.marker_of(&markers, &removed_line()).unwrap();
        assert_eq!((marker.mark, marker.count, marker.unsaved), (Mark::Draft, 1, false), "a reply counts with its thread");
    }

    #[test]
    fn a_line_takes_the_most_serious_level_of_its_drafts_and_open_threads() {
        let level = |review: &Review| review.marker_of(&review.markers(), &removed_line()).unwrap().level;
        let thread = review().threads.iter().find(|t| t.id == "c0ffee00c0ffee00".into()).unwrap().clone();
        let on_thread = review().with_note_body(&thread.id, thread.first().id, "**Must fix:** it drops the key");
        let with_a_nit = on_thread.with_drafts(vec![Draft::at(old_13(), "nit: name the key")]);
        assert_eq!(level(&with_a_nit.clone().with_resolved(&thread.id, false)), Some(Level::MustFix));
        assert_eq!(level(&with_a_nit.with_resolved(&thread.id, true)), Some(Level::Nit), "a resolved thread asks nothing more");
    }

    #[test]
    fn drafts_on_the_mr_list_the_most_serious_first() {
        let on_mr = |body: &str| Draft::new(Destination::Mr, body);
        let review = review().with_drafts(vec![on_mr("thanks"), on_mr("nit: a typo"), on_mr("must fix: it leaks")]);
        let listed: Vec<usize> = review.conversations(&Place::Mr).into_iter().flat_map(|c| c.drafts).collect();
        assert_eq!(listed, [2, 1, 0]);
    }

    #[test]
    fn off_diff_and_mr_level_threads_never_mark_a_line() {
        let review = review();
        let markers = review.markers();
        assert_eq!(markers.0.values().map(BTreeMap::len).sum::<usize>(), 1, "only the live thread on old line 13: {markers:?}");
        assert_eq!(review.conversations(&Place::OffDiff { file: 0 }).len(), 1);
        assert_eq!(review.conversations(&Place::Mr).len(), 1);
    }

    #[test]
    fn the_mr_takes_the_most_pressing_mark_of_its_conversations() {
        let review = review();
        assert_eq!(review.mark_at(&Place::Mr), Some(Mark::Unresolved), "a plain comment is never resolved");
        let resolved = review.clone().with_resolved(&"6a9c1750b2d6e4f0".into(), true);
        assert_eq!(resolved.mark_at(&Place::Mr), Some(Mark::Resolved));
        assert_eq!(resolved.with_drafts(vec![Draft::new(Destination::Mr, "one more thing")]).mark_at(&Place::Mr), Some(Mark::Draft));
        let anchored = review.threads.iter().filter(|t| t.anchor.is_some()).cloned().collect();
        assert_eq!(Review { threads: anchored, ..review }.mark_at(&Place::Mr), None, "nothing on the MR");
    }

    #[test]
    fn the_pane_lists_unresolved_then_new_drafts_then_resolved() {
        let base = review().with_resolved(&"c0ffee00c0ffee00".into(), false);
        let new_draft = Draft::at(old_13(), "why drop the default client?");
        let review = base.with_drafts(vec![Draft::reply("c0ffee00c0ffee00".into(), "agreed"), new_draft]);
        let place = review.place_of(&removed_line()).unwrap();
        assert_eq!(place, Place::Line { file: 0, new: None, old: Some(13) });
        let listed = review.conversations(&place);
        assert_eq!(
            listed,
            [Conversation { thread: Some("c0ffee00c0ffee00".into()), drafts: vec![0] }, Conversation { thread: None, drafts: vec![1] },]
        );
        let resolved = review.with_resolved(&"c0ffee00c0ffee00".into(), true);
        assert_eq!(resolved.conversations(&place)[0].thread, None, "a resolved thread goes last");
    }

    #[test]
    fn in_the_diff_a_folded_thread_is_one_stop_and_an_unfolded_one_stops_on_each_note_then_my_replies() {
        let drafts = vec![Draft::reply("c0ffee00c0ffee00".into(), "agreed"), Draft::at(old_13(), "nit")];
        let review = review().with_drafts(drafts);
        let listed = review.conversations(&review.place_of(&removed_line()).unwrap());
        let stop = |conversation, kind| Entry { conversation, kind };
        assert_eq!(review.stops(&listed), [stop(0, EntryKind::Draft(1)), stop(1, EntryKind::Note(0))], "my new draft, the resolved thread");
        let unfolded = review.with_unfolded(std::collections::BTreeSet::from(["c0ffee00c0ffee00".into()]));
        let stops = unfolded.stops(&listed);
        assert_eq!(stops[1..], [stop(1, EntryKind::Note(0)), stop(1, EntryKind::Draft(0))], "its one note, then my reply");
    }

    #[test]
    fn every_conversation_lists_unresolved_then_new_drafts_then_resolved_each_in_diff_order() {
        let lock = Anchor { path: "Cargo.lock".into(), side: Side::New, line: 1 };
        let drafts = vec![
            Draft::at(lock, "why a lock bump?"),
            Draft::reply("c0ffee00c0ffee00".into(), "agreed"),
            Draft::at(old_13(), "why drop the default client?"),
            Draft::new(Destination::Mr, "one more thing"),
        ];
        let review = review().with_resolved(&"c0ffee00c0ffee00".into(), false).with_drafts(drafts);
        let listed = review.conversations(&Place::All);
        let thread = |id: &str, drafts: Vec<usize>| Conversation { thread: Some(id.into()), drafts };
        let draft = |index: usize| Conversation { thread: None, drafts: vec![index] };
        let expected = [
            thread("6a9c1750b2d6e4f0", vec![]),
            thread("c0ffee00c0ffee00", vec![1]),
            thread("9f2c0aa1d4e5b6c7", vec![]),
            draft(3),
            draft(2),
            draft(0),
        ];
        assert_eq!(listed, expected, "the MR, then charge.rs's line, then its thread off the diff; the lock file last");
        let resolved = review.with_resolved(&"c0ffee00c0ffee00".into(), true).conversations(&Place::All);
        assert_eq!(resolved.last(), Some(&thread("c0ffee00c0ffee00", vec![1])), "a resolved thread goes last");
    }

    #[test]
    fn i_take_part_in_a_thread_i_wrote_in_or_answered_and_in_my_new_draft() {
        let review =
            review().with_drafts(vec![Draft::reply("9f2c0aa1d4e5b6c7".into(), "agreed"), Draft::new(Destination::Mr, "one more thing")]);
        let mine: Vec<Conversation> =
            review.conversations(&Place::All).into_iter().filter(|c| review.takes_part(c, &"nina".into())).collect();
        let thread = |id: &str, drafts: Vec<usize>| Conversation { thread: Some(id.into()), drafts };
        let expected =
            [thread("9f2c0aa1d4e5b6c7", vec![0]), Conversation { thread: None, drafts: vec![1] }, thread("c0ffee00c0ffee00", vec![])];
        assert_eq!(mine, expected, "my reply, my new draft, the thread I started; not lea's comment on the MR");
        assert!(review.takes_part(&thread("6a9c1750b2d6e4f0", vec![]), &"lea".into()));
        assert!(!review.takes_part(&thread("c0ffee00c0ffee00", vec![]), &"omar".into()));
    }

    #[test]
    fn a_conversation_hangs_on_the_mr_a_line_or_a_line_off_the_diff() {
        let review = review().with_drafts(vec![Draft::at(old_13(), "nit")]);
        let on = |id: &str| review.spot(&Conversation { thread: Some(id.into()), drafts: vec![] });
        assert_eq!(on("6a9c1750b2d6e4f0"), Spot::Mr);
        assert_eq!(on("c0ffee00c0ffee00"), Spot::Line(old_13()));
        assert!(matches!(on("9f2c0aa1d4e5b6c7"), Spot::OffDiff(anchor, NoteLines::Outdated) if anchor.line == 57));
        assert_eq!(review.spot(&Conversation { thread: None, drafts: vec![0] }), Spot::Line(old_13()), "a new draft hangs on its line");
        assert_eq!(review.line_text(&old_13()), Some("    let client = Client::new();"));
        assert!(review.row_holds(&removed_line(), &old_13()));
        assert!(!review.row_holds(&Row::Line { file: 0, hunk: 0, index: 0 }, &old_13()));
    }

    #[test]
    fn an_inline_pair_is_one_place_with_both_lines() {
        let review = review();
        let pair = Row::Pair { file: 0, hunk: 0, removed: 1, added: 2 };
        assert_eq!(review.place_of(&pair), Some(Place::Line { file: 0, new: Some(13), old: Some(13) }));
        assert_eq!(review.marker_of(&review.markers(), &pair).unwrap().mark, Mark::Resolved, "the fixture's thread is resolved");
        assert_eq!(review.place_of(&Row::Header), Some(Place::Mr));
        assert_eq!(review.place_of(&Row::File { index: 0, open: true }), Some(Place::File { file: 0 }));
    }

    const ON_FILE: &str = "5e1f0c4ab7d2e9f3";

    #[test]
    fn a_thread_on_a_whole_file_is_listed_on_its_file_and_marks_it_not_the_mr() {
        let review = review_with_file_thread("src/pay/charge.rs");
        let on_file = Conversation { thread: Some(ON_FILE.into()), drafts: vec![] };
        assert_eq!(review.conversations(&Place::File { file: 0 }), std::slice::from_ref(&on_file));
        assert!(!review.conversations(&Place::Mr).contains(&on_file));
        assert_eq!(review.spot(&on_file), Spot::File(0));
        assert_eq!((review.mark_at(&Place::File { file: 0 }), review.mark_at(&Place::File { file: 1 })), (Some(Mark::Unresolved), None));
    }

    #[test]
    fn a_thread_on_a_file_the_diff_does_not_have_reads_on_the_mr() {
        let review = review_with_file_thread("src/gone.rs");
        let on_file = Conversation { thread: Some(ON_FILE.into()), drafts: vec![] };
        assert!(review.conversations(&Place::Mr).contains(&on_file));
        assert_eq!(review.spot(&on_file), Spot::Mr);
    }

    #[test]
    fn a_thread_on_a_whole_file_is_listed_before_the_lines_of_its_file() {
        let review = review_with_file_thread("src/pay/charge.rs");
        let threads: Vec<Option<ThreadId>> = review.conversations(&Place::All).into_iter().map(|c| c.thread).collect();
        let ids = ["6a9c1750b2d6e4f0", ON_FILE, "9f2c0aa1d4e5b6c7", "c0ffee00c0ffee00"];
        assert_eq!(threads, ids.map(|id| Some(id.into())), "the MR, the file, its line off the diff; the resolved thread last");
    }

    #[test]
    fn a_note_covers_the_text_of_its_lines_on_its_side() {
        let review = review();
        let refs = review.mr.refs.clone();
        let at = |line: LineRef, start: Option<LineRef>| Position {
            refs: refs.clone(),
            old_path: "src/pay/charge.rs".into(),
            new_path: "src/pay/charge.rs".into(),
            line,
            start,
        };
        let new = |n| LineRef { old: None, new: Some(n) };
        assert_eq!(review.text_at(&at(new(13), None)), ["    let client = Client::with_key(idempotency_key(card));"]);
        assert_eq!(review.text_at(&at(new(14), Some(new(13)))).len(), 2);
        let old = LineRef { old: Some(13), new: None };
        assert_eq!(review.text_at(&at(old, None)), ["    let client = Client::new();"]);
    }

    /// The anchor and the position of the thread `id`.
    fn hung(review: &Review, id: &str) -> (Anchor, Position) {
        let thread = review.thread(&id.into()).unwrap();
        (thread.anchor.clone().unwrap(), thread.first().position.clone().unwrap())
    }

    #[test]
    fn a_removed_line_is_in_the_file_that_moved_not_in_the_one_added_at_its_path() {
        for review in path_taken_again() {
            let file = review.file_of(&hung(&review, "moved").0).unwrap();
            assert_eq!(review.files[file].new_path, "b.rs");
        }
    }

    #[test]
    fn a_note_covers_the_text_of_its_own_file_when_another_had_its_path() {
        for review in path_taken_again() {
            let text = |id| review.text_at(&hung(&review, id).1);
            assert_eq!((text("added"), text("moved")), (vec!["x".into(), "y".into()], vec!["one".into(), "two".into()]));
        }
    }

    #[test]
    fn the_other_threads_of_a_file_leave_out_those_of_the_file_that_had_its_path() {
        for review in path_taken_again() {
            for file in 0..2 {
                assert_eq!(review.others_in_file(&Place::Line { file, new: Some(3), old: None }), 1);
            }
        }
    }

    #[test]
    fn the_outdated_threads_of_a_renamed_file_are_listed_under_its_new_path() {
        let review = with_threads_outdated(renamed());
        let listed = review.conversations(&Place::OffDiff { file: 0 });
        let on = |id: &str| Conversation { thread: Some(id.into()), drafts: vec![] };
        assert_eq!(listed, [on("added"), on("moved")], "one on each side of a.rs");
    }

    #[test]
    fn the_outdated_threads_of_a_moved_file_are_not_listed_under_the_one_added_at_its_path() {
        for review in path_taken_again().map(with_threads_outdated) {
            for (file, changed) in review.files.iter().enumerate() {
                let id = if changed.new_path == "a.rs" { "added" } else { "moved" };
                let listed = review.conversations(&Place::OffDiff { file });
                assert_eq!(listed, [Conversation { thread: Some(id.into()), drafts: vec![] }]);
            }
        }
    }

    #[test]
    fn a_note_on_a_renamed_file_keeps_its_text_once_the_diff_shows_the_file_as_added() {
        let [review, _] = path_taken_again();
        let on_the_rename = Position { line: LineRef { old: None, new: Some(1) }, start: None, ..hung(&review, "moved").1 };
        let file =
            |path: &str, diff: &str| DiffFile { diff: diff.into(), old_path: path.into(), new_path: path.into(), ..DiffFile::default() };
        let files = [file("a.rs", "@@ -1 +1 @@\n-one\n+x\n"), file("b.rs", "@@ -0,0 +1 @@\n+both\n")];
        let review = Review::new((*review.mr).clone(), &files, vec![], &[]);
        assert_eq!(review.text_at(&on_the_rename), ["both"]);
    }
}

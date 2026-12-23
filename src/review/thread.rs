//! A discussion as the review sees it: where it hangs in the diff, and whether it still can.
use super::{Level, Levelled, Spot};
pub(crate) use crate::forge::Side;
use crate::forge::{Discussion, Note, NoteLines, Position, ThreadId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Anchor {
    pub(crate) path: String,
    pub(crate) side: Side,
    pub(crate) line: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Thread {
    pub(crate) id: ThreadId,
    pub(crate) resolvable: bool,
    pub(crate) resolved: bool,
    pub(crate) anchor: Option<Anchor>,
    /// Anchored, but its line is not in the current diff: whether the code there is still what it was written on.
    pub(crate) off_diff: Option<NoteLines>,
    /// On a whole file of the diff rather than a line: that file's index in `Review::files`. A file the diff does not
    /// have leaves it `None`, so the thread reads on the MR.
    pub(crate) file: Option<usize>,
    pub(crate) notes: Vec<Note>,
}

impl Thread {
    /// None when only system notes remain: nothing a reviewer would read.
    pub(super) fn from_discussion(discussion: Discussion) -> Option<Self> {
        let notes: Vec<Note> = discussion.notes.into_iter().filter(|n| !n.system).collect();
        let first = notes.first()?;
        let anchor = first.position.as_ref().and_then(anchor_of);
        Some(Self { id: discussion.id, resolvable: first.resolvable, resolved: first.resolved, anchor, off_diff: None, file: None, notes })
    }

    /// Still waits on someone: resolvable and not resolved yet.
    pub(crate) fn unresolved(&self) -> bool {
        self.resolvable && !self.resolved
    }

    pub(crate) fn first(&self) -> &Note {
        &self.notes[0]
    }

    /// The level its first note gives it.
    pub(crate) fn level(&self) -> Option<Level> {
        Levelled::parse(&self.first().body).level
    }

    /// Where it hangs: its whole file, its line, its line off the diff, else the MR.
    pub(crate) fn spot(&self) -> Spot {
        match (self.file, &self.anchor, self.off_diff) {
            (Some(file), ..) => Spot::File(file),
            (None, Some(anchor), Some(lines)) => Spot::OffDiff(anchor.clone(), lines),
            (None, Some(anchor), None) => Spot::Line(anchor.clone()),
            (None, None, _) => Spot::Mr,
        }
    }
}

/// How a thread whose line is not in the diff reads, wherever revu says its place.
pub(crate) fn off_diff_label(lines: NoteLines) -> &'static str {
    match lines {
        NoteLines::Current => "outside the diff",
        NoteLines::Outdated => "outdated",
    }
}

pub(crate) fn anchor_of(position: &Position) -> Option<Anchor> {
    let line = position.line.number()?;
    Some(Anchor { path: position.path().to_owned(), side: position.line.side(), line })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::gitlab::fixture::discussion;

    #[test]
    fn diff_note_anchors_on_the_new_side() {
        let thread = Thread::from_discussion(discussion(include_str!("../forge/gitlab/fixtures/diff_note.json"))).unwrap();
        assert_eq!(thread.anchor, Some(Anchor { path: "src/pay/charge.rs".into(), side: Side::New, line: 57 }));
        assert!(thread.resolvable && !thread.resolved);
    }

    #[test]
    fn removed_line_note_anchors_on_the_old_side() {
        let thread = Thread::from_discussion(discussion(include_str!("fixtures/old_side_note.json"))).unwrap();
        assert_eq!(thread.anchor, Some(Anchor { path: "src/pay/charge.rs".into(), side: Side::Old, line: 13 }));
    }

    #[test]
    fn mr_level_note_has_no_anchor() {
        let thread = Thread::from_discussion(discussion(include_str!("../forge/gitlab/fixtures/discussions.json"))).unwrap();
        assert_eq!(thread.anchor, None);
        assert!(!thread.resolvable);
    }

    #[test]
    fn system_notes_are_dropped_and_an_all_system_thread_disappears() {
        let mixed = discussion(include_str!("fixtures/system_notes.json"));
        let only_system = Discussion { notes: mixed.notes.iter().filter(|n| n.system).cloned().collect(), ..mixed.clone() };
        assert_eq!(Thread::from_discussion(only_system), None);
        let thread = Thread::from_discussion(mixed).unwrap();
        assert_eq!(thread.notes.len(), 1);
        assert_eq!(thread.first().body, "Rebased, please look again.");
    }
}

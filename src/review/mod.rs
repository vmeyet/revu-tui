//! The value the TUI edits: one MR, its files as parsed hunks, its threads hung on lines, and what is folded.
pub(crate) mod draft;
mod file;
pub(crate) mod image;
mod level;
pub(crate) mod markdown;
pub(crate) mod place;
pub(crate) mod position;
mod rows;
pub(crate) mod suggestion;
pub(crate) mod thread;
pub(crate) mod tree;

pub(crate) use draft::{Destination, Draft, DraftId, LocalDraftId};
pub(crate) use file::File;
pub(crate) use level::{Level, Levelled};
pub(crate) use place::{Conversation, Entry, EntryKind, Mark, Marker, Markers, Place, Spot};
pub(crate) use rows::{LineAt, Row};
pub(crate) use thread::{Anchor, Side, Thread, anchor_of, off_diff_label};

use crate::diff::Hunk;
use crate::diff::fold::{FileMeta, FoldGlob, FoldState};
pub(crate) use crate::forge::FileKind;
use crate::forge::{DiffFile, Discussion, Mr, NoteId, Sha, ThreadId};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// About as many diff lines as a tall terminal shows: what [`Review::colour_first_screen`] colours ahead.
const FIRST_SCREEN_LINES: usize = 150;

/// How far a review went: a file that opens folded counts only once marked viewed, the rest wait apart as `folded`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    pub(crate) viewed: usize,
    pub(crate) files: usize,
    pub(crate) folded: usize,
}

impl Progress {
    pub(crate) fn new(files: usize, viewed: &BTreeSet<String>, auto_folded: &BTreeSet<String>) -> Self {
        let folded = auto_folded.difference(viewed).count();
        Self { viewed: viewed.len(), files: files.saturating_sub(folded), folded }
    }

    pub(crate) fn done(self) -> bool {
        self.viewed == self.files
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Review {
    /// What a fetch brought: never changed afterwards, so copies of the review share it.
    pub(crate) mr: Arc<Mr>,
    pub(crate) files: Arc<[File]>,
    pub(crate) threads: Arc<[Thread]>,
    /// The files that open folded (configured globs, too large, binary): they only count once viewed.
    pub(crate) auto_folded: Arc<BTreeSet<String>>,
    /// Replaced whole on every change, so a copy compared by identity tells whether they changed.
    pub(crate) drafts: Arc<[Draft]>,
    pub(crate) viewed: BTreeSet<String>,
    pub(crate) fold: FoldState,
    /// The old file beside the new one, `D` in the TUI; the reader's choice, kept even while the diff is too narrow.
    pub(crate) side_by_side: bool,
    /// The diff area holds two sides of code; below, side by side falls back to inline.
    pub(crate) wide: bool,
    /// One side of the diff alone, as plain code: before on the old side, after on the new, `<` `>` in the TUI.
    pub(crate) peek: Option<Side>,
    /// Lines that changed only in whitespace read as one quiet row, `W` in the TUI.
    pub(crate) quiet_whitespace: bool,
    /// Unchanged lines shown around hunks, `+` in the TUI.
    pub(crate) context: Context,
    /// Threads read under their lines rather than in the right pane: in zen and in a narrow window.
    pub(crate) threads_in_diff: bool,
    /// The threads whose every note shows in the diff, by id; the others read as one row.
    pub(crate) unfolded: BTreeSet<ThreadId>,
}

/// The files read whole, and how many lines each hunk shows beyond its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Context {
    /// The new side of a file at the head commit, one entry per line, shared between copies of the review.
    pub(crate) texts: BTreeMap<String, Arc<Vec<String>>>,
    /// Extra lines above and below a hunk, by (file, hunk).
    pub(crate) around: BTreeMap<(usize, usize), u32>,
}

impl Review {
    pub(crate) fn new(mr: Mr, diffs: &[DiffFile], discussions: Vec<Discussion>, fold_globs: &[FoldGlob]) -> Self {
        let files: Vec<File> = diffs.iter().map(File::from_diff).collect();
        let metas: Vec<FileMeta> = files.iter().map(File::meta).collect();
        let fold = FoldState::initial(&metas, fold_globs);
        let review = Self {
            mr: Arc::new(mr),
            files: files.into(),
            threads: Arc::from([]),
            auto_folded: Arc::new(fold.files.keys().cloned().collect()),
            drafts: Arc::from([]),
            viewed: BTreeSet::new(),
            fold,
            side_by_side: false,
            wide: true,
            peek: None,
            quiet_whitespace: false,
            context: Context::default(),
            threads_in_diff: false,
            unfolded: BTreeSet::new(),
        };
        review.with_discussions(discussions)
    }

    pub(crate) fn with_mr(self, mr: Mr) -> Self {
        Self { mr: Arc::new(mr), ..self }
    }

    pub(crate) fn with_side_by_side(self, side_by_side: bool) -> Self {
        Self { side_by_side, ..self }
    }

    pub(crate) fn with_wide(self, wide: bool) -> Self {
        Self { wide, ..self }
    }

    pub(crate) fn with_peek(self, peek: Option<Side>) -> Self {
        Self { peek, ..self }
    }

    /// Side by side was chosen, the diff is wide enough for it and no peek reads one side alone.
    pub(crate) fn shows_side_by_side(&self) -> bool {
        self.side_by_side && self.wide && self.peek.is_none()
    }

    pub(crate) fn with_threads_in_diff(self, threads_in_diff: bool) -> Self {
        Self { threads_in_diff, ..self }
    }

    pub(crate) fn with_unfolded(self, unfolded: BTreeSet<ThreadId>) -> Self {
        Self { unfolded, ..self }
    }

    /// Threads hang under their lines: asked for, and the diff is not side by side, where the pane keeps them.
    pub(crate) fn reads_threads_in_diff(&self) -> bool {
        self.threads_in_diff && !self.shows_side_by_side()
    }

    pub(crate) fn with_context(self, context: Context) -> Self {
        Self { context, ..self }
    }

    pub(crate) fn with_quiet_whitespace(self, quiet_whitespace: bool) -> Self {
        Self { quiet_whitespace, ..self }
    }

    pub(crate) fn with_fold(self, fold: FoldState) -> Self {
        Self { fold, ..self }
    }

    pub(crate) fn with_viewed(self, viewed: BTreeSet<String>) -> Self {
        Self { viewed, ..self }
    }

    /// Viewed files with the fingerprint of the change the reader saw, as the cache keeps them.
    pub(crate) fn viewed_fingerprints(&self) -> BTreeMap<String, String> {
        self.files.iter().filter(|f| self.viewed.contains(&f.new_path)).map(|f| (f.new_path.clone(), f.fingerprint())).collect()
    }

    /// The saved viewed files that still show the change the reader saw: one pushed to since is to read again.
    pub(crate) fn still_viewed(&self, saved: &BTreeMap<String, String>) -> BTreeSet<String> {
        self.files.iter().filter(|f| saved.get(&f.new_path) == Some(&f.fingerprint())).map(|f| f.new_path.clone()).collect()
    }

    pub(crate) fn progress(&self) -> Progress {
        Progress::new(self.files.len(), &self.viewed, &self.auto_folded)
    }

    pub(crate) fn with_drafts(self, drafts: Vec<Draft>) -> Self {
        Self { drafts: drafts.into(), ..self }
    }

    /// Colours the open hunks a first screen shows, grammars included, so the first frames draw from colours already
    /// made; for the blocking thread that builds the review, never the loop.
    pub(crate) fn colour_first_screen(&self) {
        let mut lines = 0;
        for (file, index, hunk) in self.open_hunks() {
            if lines >= FIRST_SCREEN_LINES {
                break;
            }
            file.colour_hunk(index);
            lines += hunk.lines.len();
        }
    }

    /// Every hunk the diff shows open, with its file and its index there, in reading order.
    fn open_hunks(&self) -> impl Iterator<Item = (&File, usize, &Hunk)> {
        let open_files = self.files.iter().filter(|file| self.fold.file_is_open(&file.new_path));
        open_files.flat_map(|file| {
            let open = |&(index, _): &(usize, &Hunk)| self.fold.hunk_is_open(&file.new_path, index);
            file.hunks.iter().enumerate().filter(open).map(move |(index, hunk)| (file, index, hunk))
        })
    }

    /// The colours already highlighted in `old` for every file that did not change, so a refresh highlights only what moved.
    pub(crate) fn with_colours_kept(self, old: &Arc<[File]>) -> Self {
        if Arc::ptr_eq(&self.files, old) {
            return self;
        }
        let by_path: BTreeMap<&str, &File> = old.iter().map(|file| (file.new_path.as_str(), file)).collect();
        let kept = |file: &File| by_path.get(file.new_path.as_str()).copied().filter(|old| *old == file).unwrap_or(file).clone();
        Self { files: self.files.iter().map(kept).collect(), ..self }
    }

    /// The same diff with fresh threads, for the cheap discussions poll; threads equal to the current ones stay the same
    /// shared slice, so nothing built on them is built again.
    pub(crate) fn with_discussions(self, discussions: Vec<Discussion>) -> Self {
        let threads = self.threads_of(discussions);
        if *self.threads == *threads {
            return self;
        }
        Self { threads: threads.into(), ..self }
    }

    /// A thread hangs on a head neither the diff nor the threads of `old` were on: the branch was pushed to since, and
    /// what the threads say of their lines is about that head.
    pub(crate) fn shows_a_push_since(&self, old: &Self) -> bool {
        let known = |head: &Sha| *head == old.mr.refs.head || old.thread_heads().any(|seen| seen == head);
        self.thread_heads().any(|head| !known(head))
    }

    fn thread_heads(&self) -> impl Iterator<Item = &Sha> {
        self.threads.iter().filter_map(|thread| Some(&thread.first().position.as_ref()?.refs.head))
    }

    /// Every note in every thread, to notice new ones between two polls.
    pub(crate) fn note_count(&self) -> usize {
        self.threads.iter().map(|t| t.notes.len()).sum()
    }

    /// Note `note` of thread `id` gone, as the forge just said, and the thread with its last note.
    pub(crate) fn without_note(self, id: &ThreadId, note: NoteId) -> Self {
        self.with_notes_of(id, |n| (n.id != note).then(|| n.clone()))
    }

    /// Note `note` of thread `id` reading `body`, the text the forge just said it holds.
    pub(crate) fn with_note_body(self, id: &ThreadId, note: NoteId, body: &str) -> Self {
        self.with_notes_of(id, |n| Some(if n.id == note { crate::forge::Note { body: body.to_owned(), ..n.clone() } } else { n.clone() }))
    }

    /// Thread `id` with each note `change` keeps, as it gives it back; a thread left with no note goes.
    fn with_notes_of(self, id: &ThreadId, change: impl Fn(&crate::forge::Note) -> Option<crate::forge::Note>) -> Self {
        let changed =
            |t: &Thread| if t.id == *id { Thread { notes: t.notes.iter().filter_map(&change).collect(), ..t.clone() } } else { t.clone() };
        let threads = self.threads.iter().map(changed).filter(|t| !t.notes.is_empty()).collect();
        Self { threads, ..self }
    }

    /// The thread flipped locally, ahead of the forge's answer.
    pub(crate) fn with_resolved(self, id: &ThreadId, resolved: bool) -> Self {
        let threads = self.threads.iter().map(|t| if t.id == *id { Thread { resolved, ..t.clone() } } else { t.clone() }).collect();
        Self { threads, ..self }
    }

    /// My reaction `emoji` on note `index` of thread `id` added or taken off, ahead of the forge's answer.
    pub(crate) fn with_reaction(
        self,
        id: &ThreadId,
        index: usize,
        emoji: crate::forge::Emoji,
        change: crate::forge::ReactionChange,
    ) -> Self {
        let react = |note: &crate::forge::Note| crate::forge::Note {
            reactions: crate::forge::toggled(&note.reactions, emoji, change),
            ..note.clone()
        };
        let threads = self
            .threads
            .iter()
            .map(|t| {
                if t.id != *id {
                    return t.clone();
                }
                let notes = t.notes.iter().enumerate().map(|(i, n)| if i == index { react(n) } else { n.clone() }).collect();
                Thread { notes, ..t.clone() }
            })
            .collect();
        Self { threads, ..self }
    }

    /// The MR marked approved by me or not, ahead of the forge's answer.
    /// My approval, `me`'s, added or taken back ahead of the forge's answer, so the header and `M` agree at once.
    pub(crate) fn with_approved(self, change: crate::forge::ApprovalChange, me: &crate::forge::Me) -> Self {
        let approvals = self.mr.approvals.with_mine(change, me);
        Self { mr: Arc::new(Mr { approvals, ..(*self.mr).clone() }), ..self }
    }

    pub(crate) fn unresolved(&self) -> usize {
        self.threads.iter().filter(|t| t.unresolved()).count()
    }

    pub(crate) fn thread(&self, id: &ThreadId) -> Option<&Thread> {
        self.threads.iter().find(|t| t.id == *id)
    }

    pub(crate) fn threads_at(&self, path: &str, side: Side, line: u32) -> Vec<&Thread> {
        self.threads
            .iter()
            .filter(|t| t.off_diff.is_none())
            .filter(|t| t.anchor.as_ref().is_some_and(|a| a.path == path && a.side == side && a.line == line))
            .collect()
    }

    /// Drafts hung on a line, with their index in `drafts`; replies never hang anywhere.
    pub(crate) fn drafts_at(&self, path: &str, side: Side, line: u32) -> Vec<(usize, &Draft)> {
        self.drafts.iter().enumerate().filter(|(_, d)| d.is_at(path, side, line)).collect()
    }

    /// Every draft with its index in `drafts`, the most serious first and those with no level last; those of one level
    /// in the order they were written.
    pub(crate) fn drafts_by_level(&self) -> Vec<(usize, &Draft)> {
        by_level(self.drafts.iter().enumerate().collect())
    }

    /// Drafts hung on a line the current diff no longer has: the forge refuses to publish them.
    pub(crate) fn stranded(&self) -> Vec<usize> {
        self.drafts
            .iter()
            .enumerate()
            .filter(|(_, d)| d.anchor().is_some_and(|a| !self.files.iter().any(|f| f.line_at(&a).is_some())))
            .map(|(i, _)| i)
            .collect()
    }

    /// The threads of the file at this index whose line is not in the diff.
    pub(crate) fn off_diff(&self, file: usize) -> Vec<&Thread> {
        self.threads.iter().filter(|t| t.off_diff.is_some() && t.anchor.as_ref().is_some_and(|a| self.hangs_in(a, file))).collect()
    }

    /// The threads of `discussions` hung in this diff, oldest first.
    fn threads_of(&self, discussions: Vec<Discussion>) -> Vec<Thread> {
        let hung = |thread: Thread| {
            let not_in_diff = thread.anchor.as_ref().is_some_and(|a| self.line_text(a).is_none());
            let off_diff = not_in_diff.then(|| thread.first().lines_state_at(&self.mr.refs.head));
            let file = thread.first().file_path.as_deref().and_then(|path| self.file_named(Side::New, path));
            Thread { off_diff, file, ..thread }
        };
        let mut threads: Vec<Thread> = discussions.into_iter().filter_map(Thread::from_discussion).map(hung).collect();
        threads.sort_by_key(|t| t.first().created_at);
        threads
    }
}

/// `drafts` as [`Review::drafts_by_level`] orders them.
fn by_level(mut drafts: Vec<(usize, &Draft)>) -> Vec<(usize, &Draft)> {
    drafts.sort_by_cached_key(|(_, draft)| {
        let level = draft.level();
        (level.is_none(), level)
    });
    drafts
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::diff::fold::Fold;
    use crate::forge::gitlab::fixture;
    use crate::forge::{LineRef, NoteLines, Position};
    use serde_json::json;

    pub(crate) fn mr() -> Mr {
        fixture::mr(
            &json!({
                "id": 1042, "iid": 42, "project_id": 7, "title": "feat: charge cards at checkout",
                "state": "opened", "draft": false,
                "author": {"id": 5, "username": "omar", "name": "Omar"},
                "source_branch": "feat/checkout", "target_branch": "main",
                "web_url": "https://gitlab.com/acme/widgets/-/merge_requests/42",
                "updated_at": "2026-09-22T09:12:00Z", "sha": "bbbb",
                "diff_refs": {"base_sha": "aaaa", "head_sha": "bbbb", "start_sha": "aaaa"}
            })
            .to_string(),
        )
    }

    /// A review of one generated file, renamed so tests can tell its two paths apart, plus a
    /// second file so ranges can try to cross files.
    pub(crate) fn review_of(diff: &str) -> Review {
        let renamed = DiffFile {
            diff: diff.to_owned(),
            old_path: "src/old.rs".into(),
            new_path: "src/new.rs".into(),
            change: FileKind::Renamed,
            ..DiffFile::default()
        };
        let other =
            DiffFile { diff: "@@ -1 +1 @@\n-a\n+b\n".into(), old_path: "b.rs".into(), new_path: "b.rs".into(), ..DiffFile::default() };
        Review::new(mr(), &[renamed, other], vec![], &[])
    }

    /// `a.rs` moved to `b.rs` and a new `a.rs` in its place, with the two files in either order. Thread `added` covers
    /// the first two lines of the new `a.rs`, thread `moved` the two lines removed from the one that moved.
    pub(crate) fn path_taken_again() -> [Review; 2] {
        let file = |diff: &str, old: &str, new: &str, change| DiffFile {
            diff: diff.into(),
            old_path: old.into(),
            new_path: new.into(),
            change,
            ..DiffFile::default()
        };
        let moved = file("@@ -1,3 +1,2 @@\n-one\n-two\n+both\n three\n", "a.rs", "b.rs", FileKind::Renamed);
        let added = file("@@ -0,0 +1,3 @@\n+x\n+y\n+z\n", "a.rs", "a.rs", FileKind::Added);
        let thread = |id: &str, new_path: &str, [first, last]: [LineRef; 2]| {
            let mut thread = fixture::discussion(include_str!("../forge/gitlab/fixtures/diff_note.json"));
            let position = Position { refs: mr().refs, old_path: "a.rs".into(), new_path: new_path.into(), line: last, start: Some(first) };
            thread.id = id.into();
            thread.notes[0].position = Some(position);
            thread
        };
        let threads = [
            thread("added", "a.rs", [1, 2].map(|n| LineRef { old: None, new: Some(n) })),
            thread("moved", "b.rs", [1, 2].map(|n| LineRef { old: Some(n), new: None })),
        ];
        [[moved.clone(), added.clone()], [added, moved]].map(|files| Review::new(mr(), &files, threads.to_vec(), &[]))
    }

    /// `a.rs` renamed to `b.rs`, with the threads of `path_taken_again`, both at `a.rs`.
    pub(crate) fn renamed() -> Review {
        let [review, _] = path_taken_again();
        Review { files: review.files[..1].into(), ..review }
    }

    /// Every thread moved to line 90 of its file, which the diff does not show.
    pub(crate) fn with_threads_outdated(review: Review) -> Review {
        let far = |anchor: &Anchor| Anchor { line: 90, ..anchor.clone() };
        let threads =
            review.threads.iter().map(|t| Thread { anchor: t.anchor.as_ref().map(far), off_diff: Some(NoteLines::Outdated), ..t.clone() });
        Review { threads: threads.collect(), ..review }
    }

    pub(crate) const FIRST_LINE: LineAt = LineAt { file: 0, hunk: 0, index: 0 };

    /// Every line of the review's first file, in diff order.
    pub(crate) fn lines_of(review: &Review) -> Vec<LineAt> {
        let hunks = review.files[0].hunks.iter().enumerate();
        hunks.flat_map(|(hunk, parsed)| (0..parsed.lines.len()).map(move |index| LineAt { file: 0, hunk, index })).collect()
    }

    pub(super) fn charge() -> DiffFile {
        DiffFile {
            diff: include_str!("fixtures/charge.diff").to_owned(),
            old_path: "src/pay/charge.rs".into(),
            new_path: "src/pay/charge.rs".into(),
            ..DiffFile::default()
        }
    }

    fn lock() -> DiffFile {
        DiffFile {
            diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
            old_path: "Cargo.lock".into(),
            new_path: "Cargo.lock".into(),
            ..DiffFile::default()
        }
    }

    fn discussions() -> Vec<Discussion> {
        vec![
            fixture::discussion(include_str!("../forge/gitlab/fixtures/discussions.json")),
            fixture::discussion(include_str!("../forge/gitlab/fixtures/diff_note.json")),
            fixture::discussion(include_str!("fixtures/old_side_note.json")),
        ]
    }

    /// A review of `files` files of 100 changed lines each, as big as the spec's performance budget.
    fn big_review(files: usize) -> Review {
        let body: String = (0..50).map(|i| format!("-    let value_{i} = old({i});\n+    let value_{i} = new({i});\n")).collect();
        let diffs: Vec<DiffFile> = (0..files)
            .map(|n| DiffFile {
                diff: format!("@@ -1,50 +1,50 @@\n{body}"),
                old_path: format!("src/f{n}.rs"),
                new_path: format!("src/f{n}.rs"),
                ..charge()
            })
            .collect();
        Review::new(mr(), &diffs, discussions(), &[])
    }

    /// Prints what one fold change costs on a 5 000-line review; run with `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure_a_fold_on_a_big_review() {
        let review = big_review(50);
        let rounds = 1_000;
        let started = std::time::Instant::now();
        let mut last = review;
        for _ in 0..rounds {
            let fold = last.fold.clone();
            last = last.with_fold(fold);
        }
        println!("with_fold on {} lines: {:?} each", 50 * 100, started.elapsed() / rounds);
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            let fold = last.fold.clone();
            last = last.with_fold(fold);
            assert_ne!(last.rows(), [] as [Row; 0]);
        }
        println!("with_fold then rows, what za does: {:?} each", started.elapsed() / rounds);
        assert_eq!(last.files.len(), 50);
    }

    pub(crate) fn review() -> Review {
        Review::new(mr(), &[charge(), lock()], discussions(), &["*.lock".into()])
    }

    /// The reports of the fixture MR: of the added lines of `charge.rs`, 13 ran, 14 and 42 did not, and no report names 43.
    pub(crate) fn coverage_of_charge() -> crate::forge::Coverage {
        use crate::forge::LineCoverage::{Covered, NotCovered};
        let mut lines = crate::forge::FileCoverage::default();
        for (number, says) in [(12, Covered), (13, Covered), (14, NotCovered), (15, Covered), (42, NotCovered)] {
            lines.record(number, says);
        }
        crate::forge::Coverage { files: [("src/pay/charge.rs".to_owned(), lines)].into(), ..Default::default() }
    }

    /// Lea's open thread on the whole file at `path`.
    pub(crate) fn on_file(path: &str) -> Discussion {
        let mut thread = fixture::discussion(include_str!("../forge/gitlab/fixtures/file_note.json"));
        thread.notes[0].file_path = Some(path.to_owned());
        thread
    }

    /// The fixture review with lea's thread on the whole of `path`.
    pub(crate) fn review_with_file_thread(path: &str) -> Review {
        let discussions = discussions().into_iter().chain([on_file(path)]).collect();
        Review::new(mr(), &[charge(), lock()], discussions, &["*.lock".into()])
    }

    #[test]
    fn threads_anchor_on_both_sides_and_sort_by_time() {
        let review = review();
        let ids: Vec<&str> = review.threads.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["c0ffee00c0ffee00", "6a9c1750b2d6e4f0", "9f2c0aa1d4e5b6c7"]);
        assert_eq!(review.threads_at("src/pay/charge.rs", Side::Old, 13).len(), 1);
        assert_eq!(review.threads_at("src/pay/charge.rs", Side::New, 13).len(), 0);
        assert_eq!(review.unresolved(), 1);
    }

    /// A thread on new line `line` of charge.rs, its position at `head`, its forge saying `lines` of the code.
    fn on_line(line: u32, head: &str, lines: Option<NoteLines>) -> Discussion {
        let mut thread = fixture::discussion(include_str!("../forge/gitlab/fixtures/diff_note.json"));
        thread.id = format!("line-{line}").into();
        let position = thread.notes[0].position.as_mut().unwrap();
        position.line.new = Some(line);
        position.refs.head = head.into();
        thread.notes[0].lines = lines;
        thread
    }

    /// Two open threads off the diff of charge.rs: line 57, outdated, and line 90, whose code is unchanged.
    pub(crate) fn review_with_both_off_the_diff() -> Review {
        Review::new(mr(), &[charge(), lock()], vec![on_line(57, "aaaa", None), on_line(90, "bbbb", None)], &["*.lock".into()])
    }

    /// How a thread on `line` of a review at head `bbbb` stands to its diff.
    fn off_diff_of(line: u32, head: &str, lines: Option<NoteLines>) -> Option<NoteLines> {
        Review::new(mr(), &[charge()], vec![on_line(line, head, lines)], &[]).threads[0].off_diff
    }

    #[test]
    fn on_gitlab_a_thread_off_the_diff_is_outdated_once_its_position_stays_behind_the_head() {
        assert_eq!(off_diff_of(57, "bbbb", None), Some(NoteLines::Current), "moved to the head: its line is unchanged");
        assert_eq!(off_diff_of(57, "aaaa", None), Some(NoteLines::Outdated));
    }

    #[test]
    fn on_github_a_thread_off_the_diff_is_outdated_when_the_forge_says_so_whatever_its_position() {
        for lines in [NoteLines::Current, NoteLines::Outdated] {
            assert_eq!(off_diff_of(57, "bbbb", Some(lines)), Some(lines));
        }
    }

    #[test]
    fn a_thread_whose_line_is_in_the_diff_stays_on_it_even_when_its_code_changed() {
        for (head, lines) in [("bbbb", None), ("aaaa", None), ("bbbb", Some(NoteLines::Outdated))] {
            assert_eq!(off_diff_of(13, head, lines), None);
        }
    }

    #[test]
    fn a_thread_cached_before_its_forge_said_its_lines_reads_by_its_position_until_the_refresh() {
        let mut older = serde_json::to_value(on_line(57, "bbbb", Some(NoteLines::Outdated))).unwrap();
        older["notes"][0].as_object_mut().unwrap().remove("lines");
        let cached = Review::new(mr(), &[charge()], vec![serde_json::from_value(older).unwrap()], &[]);
        assert_eq!(cached.threads[0].off_diff, Some(NoteLines::Current));
        let refreshed = cached.with_discussions(vec![on_line(57, "bbbb", Some(NoteLines::Outdated))]);
        assert_eq!(refreshed.threads[0].off_diff, Some(NoteLines::Outdated));
    }

    #[test]
    fn a_thread_off_the_diff_is_listed_on_its_file_and_never_hangs_on_a_line() {
        let review = review_with_both_off_the_diff();
        assert_eq!((review.off_diff(0).len(), review.off_diff(1).len()), (2, 0));
        assert!([57, 90].iter().all(|&line| review.threads_at("src/pay/charge.rs", Side::New, line).is_empty()));
    }

    #[test]
    fn fresh_discussions_keep_the_files_and_folds() {
        let review = review();
        let refreshed = review.clone().with_discussions(vec![fixture::discussion(include_str!("../forge/gitlab/fixtures/diff_note.json"))]);
        assert_eq!(refreshed.threads.len(), 1);
        assert_eq!(refreshed.files, review.files);
        assert_eq!(refreshed.fold, review.fold);
    }

    #[test]
    fn a_viewed_file_stays_viewed_until_its_change_moves() {
        let review = review();
        let path = review.files[0].new_path.clone();
        let saved = review.clone().with_viewed(BTreeSet::from([path.clone()])).viewed_fingerprints();
        assert_eq!(review.still_viewed(&saved), BTreeSet::from([path.clone()]));
        let moved = BTreeMap::from([(path, "an older change".to_owned())]);
        assert!(review.still_viewed(&moved).is_empty(), "a file pushed to since is to read again");
    }

    #[test]
    fn progress_leaves_auto_folded_files_apart_until_viewed() {
        let review = review();
        let (charge, lock) = (BTreeSet::from(["src/pay/charge.rs".to_owned()]), BTreeSet::from(["Cargo.lock".to_owned()]));
        assert_eq!(review.progress(), Progress { viewed: 0, files: 1, folded: 1 }, "the lock file waits apart");
        let read = review.clone().with_viewed(charge).progress();
        assert_eq!(read, Progress { viewed: 1, files: 1, folded: 1 });
        assert!(read.done(), "every file to read is viewed");
        assert_eq!(
            review.clone().with_viewed(lock).progress(),
            Progress { viewed: 1, files: 2, folded: 0 },
            "a viewed lock file joins the count"
        );
        let by_hand = review.clone().with_fold(review.fold.with_file("src/pay/charge.rs", Fold::Closed));
        assert_eq!(by_hand.progress().files, 1, "a file folded by hand still counts");
        let unfolded = review.clone().with_fold(review.fold.with_file("Cargo.lock", Fold::Open));
        assert_eq!(unfolded.progress().folded, 1, "unfolding the lock file does not make it count");
    }

    fn typescript_file(path: &str, lines: usize) -> DiffFile {
        let added: String = (0..lines).map(|n| format!("+const n{n} = {n};\n")).collect();
        DiffFile { diff: format!("@@ -0,0 +1,{lines} @@\n{added}"), old_path: path.into(), new_path: path.into(), ..DiffFile::default() }
    }

    fn coloured(review: &Review) -> Vec<usize> {
        review.files.iter().map(File::coloured_hunks).collect()
    }

    #[test]
    fn the_first_screen_colours_open_files_and_skips_folded_ones() {
        let files = [typescript_file("src/folded.ts", 3), typescript_file("src/open.ts", 3)];
        let review = Review::new(mr(), &files, vec![], &["src/folded.ts".into()]);
        review.colour_first_screen();
        assert_eq!(coloured(&review), [0, 1]);
    }

    #[test]
    fn the_first_screen_stops_colouring_after_a_screen_of_lines() {
        let files = [typescript_file("src/a.ts", FIRST_SCREEN_LINES), typescript_file("src/b.ts", 3)];
        let review = Review::new(mr(), &files, vec![], &[]);
        review.colour_first_screen();
        assert_eq!(coloured(&review), [1, 0]);
    }
}

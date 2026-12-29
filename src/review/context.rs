//! The unchanged lines shown around hunks, read from the whole file, and how many stay hidden above each one.
use super::{Review, WholeFile};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

/// Lines a hunk shows beyond its own; asking for more than there are shows them all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Around {
    pub(crate) above: u32,
    pub(crate) below: u32,
}

impl Around {
    const EVERY_LINE: Self = Self { above: u32::MAX, below: u32::MAX };

    fn plus(self, more: Self) -> Self {
        Self { above: self.above.saturating_add(more.above), below: self.below.saturating_add(more.below) }
    }
}

/// The files read whole, and how many lines each hunk shows beyond its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Context {
    /// The new side of a file at the head commit, by path, shared between copies of the review.
    pub(crate) files: BTreeMap<String, Arc<WholeFile>>,
    /// Extra lines around a hunk, by (file, hunk).
    pub(crate) around: BTreeMap<(usize, usize), Around>,
}

impl Context {
    pub(crate) fn with_file(mut self, path: String, file: Arc<WholeFile>) -> Self {
        self.files.insert(path, file);
        self
    }

    pub(crate) fn with_more_around(mut self, file: usize, hunk: usize, more: Around) -> Self {
        let around = self.around.entry((file, hunk)).or_default();
        *around = around.plus(more);
        self
    }

    /// Every line of `file`, around its `hunks` hunks.
    pub(crate) fn with_every_line(mut self, file: usize, hunks: usize) -> Self {
        self.around.extend((0..hunks).map(|hunk| ((file, hunk), Around::EVERY_LINE)));
        self
    }

    /// The hunks of `file` alone; its text stays, for the next lines asked of it.
    pub(crate) fn without_lines_around(mut self, file: usize) -> Self {
        self.around.retain(|&(shown, _), _| shown != file);
        self
    }
}

/// Line ranges here count on the new side, where the whole file is read.
impl Review {
    /// The unchanged lines shown between the `@@` line of a hunk and its first line.
    pub(super) fn lines_above(&self, file: usize, hunk: usize) -> Range<u32> {
        let start = self.files[file].hunks[hunk].new_lines().start;
        let above = self.whole_around(file, hunk).map_or(0, |(_, around)| around.above);
        start.saturating_sub(above).max(self.first_line_left_above(file, hunk))..start
    }

    /// The unchanged lines shown under the last line of a hunk, up to the next hunk or the end of the file.
    pub(super) fn lines_below(&self, file: usize, hunk: usize) -> Range<u32> {
        let hunks = &self.files[file].hunks;
        let end = hunks[hunk].new_lines().end;
        let Some((whole, around)) = self.whole_around(file, hunk) else { return end..end };
        let end_of_file = whole.line_count() as u32 + 1;
        let limit = hunks.get(hunk + 1).map_or(end_of_file, |next| next.new_lines().start.min(end_of_file));
        end..end.saturating_add(around.below).min(limit).max(end)
    }

    /// How many unchanged lines show neither above this hunk nor under the one before it.
    pub(crate) fn lines_hidden_above(&self, file: usize, hunk: usize) -> u32 {
        self.lines_above(file, hunk).start - self.first_line_left_above(file, hunk)
    }

    /// The first line the hunk before this one leaves, line 1 for the first hunk.
    fn first_line_left_above(&self, file: usize, hunk: usize) -> u32 {
        hunk.checked_sub(1).map_or(1, |previous| self.lines_below(file, previous).end)
    }

    /// The whole file and what a hunk shows of it; `None` while the file is not read or the hunk is folded.
    fn whole_around(&self, file: usize, hunk: usize) -> Option<(&WholeFile, Around)> {
        let path = &self.files[file].new_path;
        let whole = self.context.files.get(path).filter(|_| self.fold.hunk_is_open(path, hunk))?;
        Some((whole, *self.context.around.get(&(file, hunk))?))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{mr, review};
    use super::super::{Review, Row, Side};
    use super::*;
    use crate::diff::fold::Fold;
    use crate::forge::DiffFile;

    fn text_of(lines: u32) -> String {
        (1..=lines).map(|n| format!("line {n}\n")).collect()
    }

    fn contexts(review: &Review) -> Vec<(usize, u32, u32)> {
        let context = |r: &Row| if let Row::Context { hunk, old, new, .. } = r { Some((*hunk, *old, *new)) } else { None };
        review.rows().iter().filter_map(context).collect()
    }

    fn both(lines: u32) -> Around {
        Around { above: lines, below: lines }
    }

    /// The fixture review, its first file read whole: hunks on new lines 12 to 16 and 41 to 44, 60 lines in all.
    fn read_whole(change: impl FnOnce(Context) -> Context) -> Review {
        let review = review();
        let path = review.files[0].new_path.clone();
        review.with_context(change(Context::default().with_file(path, WholeFile::plain(&text_of(60)).into())))
    }

    fn hidden(review: &Review) -> [u32; 2] {
        [0, 1].map(|hunk| review.lines_hidden_above(0, hunk))
    }

    /// Every new line the first file shows, in reading order.
    fn new_lines(review: &Review) -> Vec<u32> {
        let number = |row: &Row| match row {
            Row::Context { new, .. } => Some(*new),
            _ => review.line(row.line()?)?.new,
        };
        review.rows().iter().filter(|row| row.file() == Some(0)).filter_map(number).collect()
    }

    #[test]
    fn context_lines_come_from_the_whole_file_numbered_on_both_sides_and_never_twice() {
        let review = read_whole(|context| context.with_more_around(0, 0, both(10)).with_more_around(0, 1, both(20)));
        let rows = contexts(&review);
        let above_first: Vec<u32> = rows.iter().filter(|(h, _, n)| *h == 0 && *n < 12).map(|(_, _, n)| *n).collect();
        assert_eq!(above_first, (2..12).collect::<Vec<_>>(), "ten lines above the first hunk");
        assert!(rows.iter().any(|&(h, o, n)| h == 0 && n == 17 && o == 16), "below the first hunk, old numbers follow its offset");
        let second_above: Vec<u32> = rows.iter().filter(|(h, _, n)| *h == 1 && *n < 41).map(|(_, _, n)| *n).collect();
        assert_eq!(second_above.first(), Some(&27), "the second hunk starts after what the first one showed");
        assert!(rows.iter().any(|&(h, o, n)| h == 1 && n == 40 && o == 39), "the second hunk's offset: old is one less");
        assert!(rows.iter().all(|(_, _, n)| *n <= 60), "never past the end of the file");
        assert_eq!(contexts(&review.with_side_by_side(true)), rows, "side by side shows the same lines around its hunks");
    }

    #[test]
    fn no_context_is_shown_before_the_file_arrives() {
        let waiting = review().with_context(Context::default().with_more_around(0, 0, both(10)));
        assert_eq!(contexts(&waiting), []);
        assert_eq!(hidden(&waiting), [11, 24], "and the count of hidden lines waits with it");
    }

    #[test]
    fn the_hunk_headers_alone_say_how_many_lines_are_hidden() {
        assert_eq!(hidden(&review()), [11, 24], "lines 1 to 11, then 17 to 40");
    }

    #[test]
    fn the_count_goes_down_with_the_lines_of_both_hunks_around_the_gap() {
        assert_eq!(hidden(&read_whole(|context| context.with_more_around(0, 1, Around { above: 10, below: 0 }))), [11, 14]);
        assert_eq!(hidden(&read_whole(|context| context.with_more_around(0, 0, both(10)))), [1, 14]);
        assert_eq!(hidden(&read_whole(|context| context.with_more_around(0, 0, both(20)).with_more_around(0, 1, both(20)))), [0, 0]);
    }

    #[test]
    fn every_line_shows_the_file_once_from_its_first_line_to_its_last() {
        let whole = read_whole(|context| context.with_every_line(0, 2));
        for review in [whole.clone(), whole.clone().with_side_by_side(true), whole.clone().with_peek(Some(Side::New))] {
            assert_eq!(new_lines(&review), (1..=60).collect::<Vec<_>>());
        }
        assert_eq!(hidden(&whole), [0, 0]);
        assert_eq!(contexts(&whole).last(), Some(&(1, 58, 60)), "each hunk added one line");
    }

    #[test]
    fn a_folded_hunk_shows_none_of_its_lines_even_above_the_next_one() {
        let whole = read_whole(|context| context.with_every_line(0, 2));
        let fold = whole.fold.with_hunk("src/pay/charge.rs", 0, Fold::Closed);
        let folded = whole.with_fold(fold);
        assert_eq!(new_lines(&folded), (17..=60).collect::<Vec<_>>());
        assert_eq!(hidden(&folded), [11, 0]);
    }

    #[test]
    fn the_lines_around_one_file_go_without_those_of_another() {
        let context = Context::default().with_every_line(0, 2).with_more_around(1, 0, both(10));
        assert_eq!(context.without_lines_around(0), Context::default().with_more_around(1, 0, both(10)));
    }

    fn review_of_one(diff: &str) -> Review {
        let diff = DiffFile { diff: diff.into(), new_path: "a.rs".into(), old_path: "a.rs".into(), ..DiffFile::default() };
        Review::new(mr(), &[diff], vec![], &[])
    }

    #[test]
    fn an_added_and_a_deleted_file_hide_nothing() {
        for diff in ["@@ -0,0 +1,2 @@\n+a\n+b\n", "@@ -1,2 +0,0 @@\n-a\n-b\n"] {
            assert_eq!(review_of_one(diff).lines_hidden_above(0, 0), 0, "{diff}");
        }
    }

    #[test]
    fn a_hunk_with_no_unchanged_line_counts_and_numbers_from_where_it_sits() {
        for (diff, last_new) in [("@@ -5,2 +4,0 @@\n-a\n-b\n", 8), ("@@ -4,0 +5,2 @@\n+a\n+b\n", 8)] {
            let review = review_of_one(diff);
            assert_eq!(review.lines_hidden_above(0, 0), 4, "{diff}");
            let context = Context::default().with_file("a.rs".into(), WholeFile::plain(&text_of(last_new)).into()).with_every_line(0, 1);
            let review = review.with_context(context);
            let above: Vec<_> = contexts(&review).into_iter().take(4).collect();
            assert_eq!(above, [(0, 1, 1), (0, 2, 2), (0, 3, 3), (0, 4, 4)], "{diff}");
            assert_eq!(new_lines(&review), (1..=last_new).collect::<Vec<_>>(), "{diff}");
        }
    }
}

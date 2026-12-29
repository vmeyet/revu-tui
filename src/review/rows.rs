//! The rows of the review pane in reading order, after folds, pairs, peeks and context.
use super::{File, Markers, Place, Review, Side};
use crate::diff::words;
use crate::diff::{self, Hunk, LineKind, LinePair};

/// One row of the review pane, in reading order, after folds. Indexes point into `Review`, so a row is tiny.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Header,
    File {
        index: usize,
        open: bool,
    },
    Hunk {
        file: usize,
        index: usize,
        open: bool,
    },
    Line {
        file: usize,
        hunk: usize,
        index: usize,
    },
    /// An unchanged line outside the hunk, read from the whole file: `new` is its line on the new side.
    Context {
        file: usize,
        hunk: usize,
        old: u32,
        new: u32,
    },
    /// A removed line and its added twin read as one row, the changed words side by side.
    Pair {
        file: usize,
        hunk: usize,
        removed: usize,
        added: usize,
    },
    /// A conversation under its line, where threads read in the diff: `new` and `old` number the line, `stop` counts
    /// the cursor stops of its conversations.
    Thread {
        file: usize,
        hunk: usize,
        new: Option<u32>,
        old: Option<u32>,
        stop: usize,
    },
    Gap,
}

/// Where a line of the diff sits: its file, its hunk there, its index among the lines of that hunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineAt {
    pub(crate) file: usize,
    pub(crate) hunk: usize,
    pub(crate) index: usize,
}

impl Row {
    /// The file a row belongs to; the header and gaps belong to none.
    pub(crate) fn file(&self) -> Option<usize> {
        match self {
            Row::File { index, .. } => Some(*index),
            Row::Hunk { file, .. }
            | Row::Line { file, .. }
            | Row::Pair { file, .. }
            | Row::Context { file, .. }
            | Row::Thread { file, .. } => Some(*file),
            Row::Header | Row::Gap => None,
        }
    }

    /// The same row in the file now at `moved`; a row of no file stays as it is.
    pub(crate) fn in_file(&self, moved: usize) -> Self {
        let mut row = self.clone();
        if let Row::File { index: file, .. }
        | Row::Hunk { file, .. }
        | Row::Line { file, .. }
        | Row::Pair { file, .. }
        | Row::Context { file, .. }
        | Row::Thread { file, .. } = &mut row
        {
            *file = moved;
        }
        row
    }

    /// The file and hunk a row sits in, a hunk row its own.
    pub(crate) fn hunk(&self) -> Option<(usize, usize)> {
        match self {
            Row::Hunk { file, index: hunk, .. }
            | Row::Line { file, hunk, .. }
            | Row::Pair { file, hunk, .. }
            | Row::Context { file, hunk, .. }
            | Row::Thread { file, hunk, .. } => Some((*file, *hunk)),
            Row::Header | Row::File { .. } | Row::Gap => None,
        }
    }

    /// The line of the diff a row stands for, a pair its added line.
    pub(crate) fn line(&self) -> Option<LineAt> {
        match *self {
            Row::Line { file, hunk, index } | Row::Pair { file, hunk, added: index, .. } => Some(LineAt { file, hunk, index }),
            _ => None,
        }
    }
}

impl Review {
    /// `None` when `at` points outside the diff.
    pub(crate) fn line(&self, at: LineAt) -> Option<&diff::Line> {
        self.files.get(at.file)?.hunks.get(at.hunk)?.lines.get(at.index)
    }

    pub(crate) fn shows_line(&self, line: &diff::Line) -> bool {
        match self.peek {
            None => true,
            Some(Side::Old) => line.kind != LineKind::Added,
            Some(Side::New) => line.kind != LineKind::Removed,
        }
    }

    /// The removed and added lines of `hunk` read as one row; none while a peek shows one side.
    fn pairs(&self, hunk: &Hunk) -> Vec<LinePair> {
        if self.peek.is_some() {
            return vec![];
        }
        if self.shows_side_by_side() {
            return words::side_by_side_pairs(hunk);
        }
        if self.quiet_whitespace { words::inline_or_whitespace_pairs(hunk) } else { words::inline_pairs(hunk) }
    }

    /// The rows of a hunk's lines. An added line waiting ahead of a later twin reads before that twin's row,
    /// so the numbers of both sides only go up.
    fn line_rows(&self, file: usize, hunk_index: usize, hunk: &Hunk) -> Vec<Row> {
        let lines = &hunk.lines;
        let line_row = |index| Row::Line { file, hunk: hunk_index, index };
        let unread = |index: usize, read_added: usize| {
            (lines[index].kind != LineKind::Added || index >= read_added) && self.shows_line(&lines[index])
        };
        let mut rows = Vec::with_capacity(lines.len());
        let (mut next, mut read_added) = (0, 0);
        for LinePair { removed, added } in self.pairs(hunk) {
            let before_removed = (next..removed).filter(|&index| unread(index, read_added));
            let before_added = (read_added.max(removed + 1)..added).filter(|&index| lines[index].kind == LineKind::Added);
            rows.extend(before_removed.chain(before_added).map(line_row));
            rows.push(Row::Pair { file, hunk: hunk_index, removed, added });
            (next, read_added) = (removed + 1, added + 1);
        }
        let rest = (next..lines.len()).filter(|&index| unread(index, read_added));
        rows.extend(rest.map(line_row));
        rows
    }

    /// The lines of a hunk the view shows, as its rows read them: both lines of a pair together, wherever they sit.
    pub(crate) fn lines_in_reading_order(&self, file: usize, hunk_index: usize, hunk: &Hunk) -> Vec<usize> {
        let mut reading = Vec::with_capacity(hunk.lines.len());
        for row in self.line_rows(file, hunk_index, hunk) {
            match row {
                Row::Pair { removed, added, .. } => reading.extend([removed, added]),
                Row::Line { index, .. } => reading.push(index),
                _ => {}
            }
        }
        reading
    }

    pub(crate) fn rows(&self) -> Vec<Row> {
        let rows = self.code_rows();
        if !self.reads_threads_in_diff() {
            return rows;
        }
        let markers = self.markers();
        let with_threads = |row: Row| {
            let threads = self.thread_rows(&markers, &row);
            std::iter::once(row).chain(threads)
        };
        rows.into_iter().flat_map(with_threads).collect()
    }

    /// The conversations of a marked line, a row for each of their cursor stops.
    fn thread_rows(&self, markers: &Markers, row: &Row) -> Vec<Row> {
        let (Some((file, hunk)), Some(_)) = (row.hunk(), self.marker_of(markers, row)) else { return vec![] };
        let Some(place @ Place::Line { new, old, .. }) = self.place_of(row) else { return vec![] };
        let stops = self.stops(&self.conversations(&place)).len();
        (0..stops).map(|stop| Row::Thread { file, hunk, new, old, stop }).collect()
    }

    fn code_rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Header];
        for (index, file) in self.files.iter().enumerate() {
            rows.push(Row::Gap);
            let open = self.fold.file_is_open(&file.new_path);
            rows.push(Row::File { index, open });
            if open {
                self.push_file_rows(&mut rows, index, file);
            }
        }
        rows
    }

    fn push_file_rows(&self, rows: &mut Vec<Row>, index: usize, file: &File) {
        let whole = self.context.files.get(&file.new_path);
        let mut shown_until = 0;
        for (hunk_index, hunk) in file.hunks.iter().enumerate() {
            let open = self.fold.hunk_is_open(&file.new_path, hunk_index);
            rows.push(Row::Hunk { file: index, index: hunk_index, open });
            if !open {
                continue;
            }
            let extra = self.context.around.get(&(index, hunk_index)).copied().unwrap_or(0);
            if whole.is_some() {
                let from = hunk.new_start.saturating_sub(extra).max(shown_until + 1).max(1);
                let offset = i64::from(hunk.old_start) - i64::from(hunk.new_start);
                rows.extend((from..hunk.new_start).map(|new| context_row(index, hunk_index, offset, new)));
            }
            rows.extend(self.line_rows(index, hunk_index, hunk));
            let last_new = hunk.lines.iter().filter_map(|l| l.new).max().unwrap_or(hunk.new_start.saturating_sub(1));
            let last_old = hunk.lines.iter().filter_map(|l| l.old).max().unwrap_or(hunk.old_start.saturating_sub(1));
            shown_until = last_new;
            if let Some(whole) = whole {
                let next_start = file.hunks.get(hunk_index + 1).map_or(u32::MAX, |h| h.new_start);
                let until = (last_new + extra).min(whole.line_count() as u32).min(next_start.saturating_sub(1));
                let offset = i64::from(last_old) - i64::from(last_new);
                rows.extend((last_new + 1..=until).map(|new| context_row(index, hunk_index, offset, new)));
                shown_until = shown_until.max(until);
            }
        }
    }
}

/// Line `new` of the file; `offset` is how far the old side's numbering sits from the new one's there.
fn context_row(file: usize, hunk: usize, offset: i64, new: u32) -> Row {
    let old = (i64::from(new) + offset).max(0) as u32;
    Row::Context { file, hunk, old, new }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{FIRST_LINE, mr, review};
    use super::super::{Anchor, Context, Draft, WholeFile};
    use super::*;
    use crate::diff::fold::Fold;
    use crate::forge::DiffFile;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;

    #[test]
    fn a_pair_stands_for_its_added_line_and_a_row_of_no_line_for_none() {
        assert_eq!(Row::Line { file: 1, hunk: 2, index: 3 }.line(), Some(LineAt { file: 1, hunk: 2, index: 3 }));
        assert_eq!(Row::Pair { file: 1, hunk: 2, removed: 3, added: 4 }.line(), Some(LineAt { file: 1, hunk: 2, index: 4 }));
        assert_eq!(Row::Hunk { file: 1, index: 2, open: true }.line(), None);
        assert_eq!(Row::Context { file: 1, hunk: 2, old: 3, new: 4 }.line(), None);
    }

    #[test]
    fn a_line_is_found_by_its_file_its_hunk_and_its_index() {
        let review = review();
        assert_eq!(review.line(LineAt { hunk: 1, index: 3, ..FIRST_LINE }), Some(&review.files[0].hunks[1].lines[3]));
        assert_eq!(review.line(LineAt { index: 99, ..FIRST_LINE }), None);
    }

    #[test]
    fn rows_follow_folds() {
        let review = review();
        let rows = review.rows();
        assert_eq!(rows[0], Row::Header);
        assert_eq!(rows[2], Row::File { index: 0, open: true });
        assert_eq!(rows[3], Row::Hunk { file: 0, index: 0, open: true });
        let lines = review.files[0].hunks.iter().map(|h| h.lines.len()).sum::<usize>();
        let inline_pairs = 1;
        assert_eq!(
            rows.len(),
            1 + 2 + 2 + 2 + lines - inline_pairs,
            "header, gaps, files, hunks and lines only: conversations live in the pane"
        );
        assert_eq!(rows.last(), Some(&Row::File { index: 1, open: false }), "the lock file starts folded");
        assert_eq!(rows.iter().filter(|r| matches!(r, Row::Gap)).count(), 2);
    }

    fn thread_stops(review: &Review) -> Vec<(Option<u32>, Option<u32>, usize)> {
        let stop = |row: &Row| if let Row::Thread { new, old, stop, .. } = row { Some((*new, *old, *stop)) } else { None };
        review.rows().iter().filter_map(stop).collect()
    }

    #[test]
    fn where_threads_read_in_the_diff_a_marked_line_is_followed_by_a_row_per_cursor_stop() {
        let anchor = Anchor { path: "src/pay/charge.rs".into(), side: Side::Old, line: 13 };
        let drafts = vec![Draft::reply("c0ffee00c0ffee00".into(), "agreed"), Draft::at(anchor, "nit")];
        let review = review().with_drafts(drafts).with_threads_in_diff(true);
        let rows = review.rows();
        let line = rows.iter().position(|row| *row == Row::Line { file: 0, hunk: 0, index: 1 }).unwrap();
        let under = |stop| Row::Thread { file: 0, hunk: 0, new: None, old: Some(13), stop };
        assert_eq!(rows[line + 1..line + 4], [under(0), under(1), Row::Line { file: 0, hunk: 0, index: 2 }], "my draft, then the thread");
        assert_eq!(review.place_of(&under(1)), review.place_of(&rows[line]), "a thread row stands for its line");
        let unfolded = review.clone().with_unfolded(BTreeSet::from(["c0ffee00c0ffee00".into()]));
        assert_eq!(thread_stops(&unfolded), [(None, Some(13), 0), (None, Some(13), 1), (None, Some(13), 2)], "its note and my reply");
        let folded_hunk = review.clone().with_fold(review.fold.with_hunk("src/pay/charge.rs", 0, Fold::Closed));
        assert_eq!(thread_stops(&folded_hunk), [], "a folded hunk hides its threads with its lines");
    }

    #[test]
    fn threads_stay_out_of_the_rows_in_the_pane_layouts_and_side_by_side() {
        assert_eq!(thread_stops(&review()), [], "the pane holds them");
        let side_by_side = review().with_threads_in_diff(true).with_side_by_side(true);
        assert!(side_by_side.shows_side_by_side() && thread_stops(&side_by_side).is_empty());
        assert_eq!(thread_stops(&side_by_side.with_wide(false)).len(), 1, "too narrow for two sides: inline, threads under their lines");
    }

    #[test]
    fn a_closed_hunk_keeps_its_row_and_hides_its_lines() {
        let review = review();
        let folded = review.clone().with_fold(review.fold.with_hunk("src/pay/charge.rs", 0, Fold::Closed));
        let rows = folded.rows();
        assert_eq!(rows[3], Row::Hunk { file: 0, index: 0, open: false });
        assert_eq!(rows[4], Row::Hunk { file: 0, index: 1, open: true });
        assert!(rows.contains(&Row::Line { file: 0, hunk: 1, index: 0 }));
    }

    fn review_of_one(diff: &str) -> Review {
        let diff = DiffFile { diff: diff.into(), new_path: "a.rs".into(), old_path: "a.rs".into(), ..DiffFile::default() };
        Review::new(mr(), &[diff], vec![], &[])
    }

    /// The diff rows of the first hunk as `(removed, added)` for pairs and `(index, index)` for lines.
    fn line_rows(review: &Review) -> Vec<(usize, usize)> {
        let pick = |r: &Row| match r {
            Row::Line { index, .. } => Some((*index, *index)),
            Row::Pair { removed, added, .. } => Some((*removed, *added)),
            _ => None,
        };
        review.rows().iter().filter_map(pick).collect()
    }

    #[test]
    fn quiet_whitespace_pairs_a_reindented_line_the_inline_rule_leaves_apart() {
        let review = review_of_one("@@ -1 +1 @@\n-\t\t\tone();\n+            one();\n");
        assert_eq!(line_rows(&review), [(0, 0), (1, 1)], "too much changed to read inline");
        assert_eq!(line_rows(&review.with_quiet_whitespace(true)), [(0, 1)], "W reads them as one row");
    }

    #[test]
    fn side_by_side_sets_each_removed_line_beside_an_added_one_and_the_longer_run_alone() {
        let review = review_of_one("@@ -1,7 +1,6 @@\n a\n-b\n-c\n-d\n+B\n e\n-f\n+F\n+G\n+H\n").with_side_by_side(true);
        assert_eq!(line_rows(&review), [(0, 0), (1, 4), (2, 2), (3, 3), (5, 5), (6, 7), (8, 8), (9, 9)]);
        let folded = review.clone().with_fold(review.fold.with_hunk("a.rs", 0, Fold::Closed));
        assert!(line_rows(&folded).is_empty(), "a folded hunk hides its rows side by side too");
    }

    #[test]
    fn a_peek_keeps_one_side_of_every_hunk_as_plain_lines() {
        let review = review_of_one("@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n").with_side_by_side(true);
        assert_eq!(line_rows(&review.clone().with_peek(Some(Side::Old))), [(0, 0), (1, 1), (3, 3)], "before: no added line, no pair");
        assert_eq!(line_rows(&review.clone().with_peek(Some(Side::New))), [(0, 0), (2, 2), (3, 3)], "after: no removed line");
        assert!(!review.with_peek(Some(Side::New)).shows_side_by_side(), "a peek reads one side, never two");
    }

    #[test]
    fn side_by_side_falls_back_to_the_inline_rows_while_the_diff_is_narrow() {
        let review = review_of_one("@@ -1,2 +1,1 @@\n-let b = 2;\n-gone\n+let b = 20;\n");
        let narrow = review.clone().with_side_by_side(true).with_wide(false);
        assert!(narrow.side_by_side && !narrow.shows_side_by_side(), "the choice stays");
        assert_eq!(line_rows(&narrow), line_rows(&review));
        assert_eq!(line_rows(&narrow.with_wide(true)), [(0, 2), (1, 1)]);
    }

    const SKIPPED_LINE: &str = "@@ -1,3 +1,2 @@\n-let a = 1;\n-drop_this(now);\n-let c = 3;\n+let a = 10;\n+let c = 30;\n";
    const LATE_TWIN: &str = "@@ -1 +1,2 @@\n-let b = 2;\n+fresh_line(here);\n+let b = 20;\n";

    #[test]
    fn inline_a_removed_line_without_a_twin_reads_between_the_pairs_around_it() {
        assert_eq!(line_rows(&review_of_one(SKIPPED_LINE)), [(0, 3), (1, 1), (2, 4)]);
    }

    #[test]
    fn inline_an_added_line_ahead_of_a_twin_reads_before_the_pair() {
        assert_eq!(line_rows(&review_of_one(LATE_TWIN)), [(1, 1), (0, 2)]);
    }

    #[test]
    fn side_by_side_a_removed_line_without_a_twin_gets_a_row_of_its_own() {
        assert_eq!(line_rows(&review_of_one(SKIPPED_LINE).with_side_by_side(true)), [(0, 3), (1, 1), (2, 4)]);
    }

    #[test]
    fn side_by_side_an_added_line_ahead_of_a_twin_gets_a_row_of_its_own() {
        assert_eq!(line_rows(&review_of_one(LATE_TWIN).with_side_by_side(true)), [(1, 1), (0, 2)]);
    }

    #[test]
    fn a_reindented_twin_past_an_added_line_reads_quiet_under_w() {
        let review = review_of_one("@@ -1 +1,2 @@\n-\t\t\tone();\n+fresh_line(here);\n+            one();\n");
        assert_eq!(line_rows(&review.with_quiet_whitespace(true)), [(1, 1), (0, 2)]);
    }

    #[test]
    fn a_pair_that_skipped_a_line_stands_for_the_numbers_of_its_own_two_lines() {
        let review = review_of_one(SKIPPED_LINE);
        let anchor = |side, line| Anchor { path: "a.rs".into(), side, line };
        let second = Row::Pair { file: 0, hunk: 0, removed: 2, added: 4 };
        assert_eq!(review.place_of(&second), Some(Place::Line { file: 0, new: Some(2), old: Some(3) }));
        assert!(review.row_holds(&second, &anchor(Side::Old, 3)) && review.row_holds(&second, &anchor(Side::New, 2)));
        let skipped = Row::Line { file: 0, hunk: 0, index: 1 };
        assert_eq!(review.place_of(&skipped), Some(Place::Line { file: 0, new: None, old: Some(2) }));
        assert!(review.row_holds(&skipped, &anchor(Side::Old, 2)) && !review.row_holds(&second, &anchor(Side::Old, 2)));
    }

    #[test]
    fn a_draft_on_a_line_without_a_twin_marks_that_row_alone() {
        let draft = Draft::at(Anchor { path: "a.rs".into(), side: Side::Old, line: 2 }, "nit");
        let review = review_of_one(SKIPPED_LINE).with_drafts(vec![draft]);
        let markers = review.markers();
        let marked: Vec<Row> = review.rows().into_iter().filter(|row| review.marker_of(&markers, row).is_some()).collect();
        assert_eq!(marked, [Row::Line { file: 0, hunk: 0, index: 1 }]);
    }

    mod properties {
        use super::super::*;
        use super::review_of_one;
        use crate::diff::arbitrary;
        use proptest::prelude::*;

        fn lines_read(rows: &[Row]) -> Vec<usize> {
            rows.iter()
                .flat_map(|row| match row {
                    Row::Line { index, .. } => vec![*index],
                    Row::Pair { removed, added, .. } => vec![*removed, *added],
                    _ => vec![],
                })
                .collect()
        }

        fn layouts(review: Review) -> [Review; 4] {
            [
                review.clone(),
                review.clone().with_quiet_whitespace(true),
                review.clone().with_side_by_side(true),
                review.with_side_by_side(true).with_quiet_whitespace(true),
            ]
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(256))]

            #[test]
            fn every_line_reads_once_and_the_numbers_of_both_sides_only_go_up(diff in arbitrary::alike_diff()) {
                for review in layouts(review_of_one(&diff)) {
                    let lines = &review.files[0].hunks[0].lines;
                    let read = lines_read(&review.rows());
                    let mut sorted = read.clone();
                    sorted.sort_unstable();
                    prop_assert_eq!(sorted, (0..lines.len()).collect::<Vec<_>>());
                    for numbers in [read.iter().filter_map(|&i| lines[i].old).collect::<Vec<_>>(), read.iter().filter_map(|&i| lines[i].new).collect()] {
                        prop_assert!(numbers.is_sorted(), "{numbers:?}");
                    }
                }
            }
        }
    }

    fn contexts(review: &Review) -> Vec<(usize, u32, u32)> {
        review
            .rows()
            .iter()
            .filter_map(|r| if let Row::Context { hunk, old, new, .. } = r { Some((*hunk, *old, *new)) } else { None })
            .collect()
    }

    #[test]
    fn context_lines_come_from_the_whole_file_numbered_on_both_sides_and_never_twice() {
        let review = review();
        let path = review.files[0].new_path.clone();
        let text: String = (1..=60).map(|n| format!("line {n}\n")).collect();
        let context = Context {
            files: BTreeMap::from([(path, Arc::new(WholeFile::plain(&text)))]),
            around: BTreeMap::from([((0, 0), 10), ((0, 1), 20)]),
        };
        let rows = contexts(&review.clone().with_context(context.clone()));
        let above_first: Vec<u32> = rows.iter().filter(|(h, _, n)| *h == 0 && *n < 12).map(|(_, _, n)| *n).collect();
        assert_eq!(above_first, (2..12).collect::<Vec<_>>(), "ten lines above the first hunk");
        assert!(rows.iter().any(|&(h, o, n)| h == 0 && n == 17 && o == 16), "below the first hunk, old numbers follow its offset");
        let second_above: Vec<u32> = rows.iter().filter(|(h, _, n)| *h == 1 && *n < 41).map(|(_, _, n)| *n).collect();
        assert_eq!(second_above.first(), Some(&27), "the second hunk starts after what the first one showed");
        assert!(rows.iter().any(|&(h, o, n)| h == 1 && n == 40 && o == 39), "the second hunk's offset: old is one less");
        assert!(rows.iter().all(|(_, _, n)| *n <= 60), "never past the end of the file");
        let side_by_side = review.with_side_by_side(true).with_context(context);
        assert_eq!(contexts(&side_by_side), rows, "side by side shows the same lines around its hunks");
    }

    #[test]
    fn no_context_is_shown_before_the_file_arrives() {
        let context = Context { files: BTreeMap::new(), around: BTreeMap::from([((0, 0), 10)]) };
        assert_eq!(contexts(&review().with_context(context)), [] as [(usize, u32, u32); 0]);
    }
}

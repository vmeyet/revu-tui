//! Where a note hangs, built from where the cursor is: one line, or the lines of a `V` selection.
use super::{Anchor, LineAt, Review};
use crate::diff::{Line, LineKind};
use crate::forge::{LineRef, Position};

/// A note on one line. `None` when `at` points outside the diff.
pub(crate) fn for_line(review: &Review, at: LineAt) -> Option<Position> {
    Some(position(review, at.file, review.line(at)?, None))
}

/// A note on the line `anchor` names, in the file that has its path on its side. `None` when the diff has no such line.
pub(crate) fn for_anchor(review: &Review, anchor: &Anchor) -> Option<Position> {
    let (file, line) = review.files.iter().enumerate().find_map(|(file, shown)| Some((file, shown.line_at(anchor)?)))?;
    Some(position(review, file, line, None))
}

/// A note on the selected lines from `start` to `end`: one line is no range.
pub(crate) fn for_selection(review: &Review, start: LineAt, end: LineAt) -> Option<Position> {
    if start == end { for_line(review, end) } else { for_range(review, start, end) }
}

/// A note on the lines from `start` to `end`, inside one file.
pub(crate) fn for_range(review: &Review, start: LineAt, end: LineAt) -> Option<Position> {
    if start.file != end.file {
        return None;
    }
    let (first, last) = (review.line(start)?, review.line(end)?);
    Some(position(review, end.file, last, Some(line_ref(first))))
}

fn position(review: &Review, file: usize, end: &Line, start: Option<LineRef>) -> Position {
    let target = &review.files[file];
    Position {
        refs: review.mr.refs.clone(),
        old_path: target.old_path.clone(),
        new_path: target.new_path.clone(),
        line: line_ref(end),
        start,
    }
}

/// The numbers of a diff line on the sides it exists on.
pub(super) fn line_ref(line: &Line) -> LineRef {
    LineRef { old: line.old.filter(|_| line.kind != LineKind::Added), new: line.new.filter(|_| line.kind != LineKind::Removed) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::Refs;
    use crate::review::tests::{FIRST_LINE, review};

    fn at(old: Option<u32>, new: Option<u32>) -> LineRef {
        LineRef { old, new }
    }

    mod properties {
        use super::super::*;
        use crate::diff::arbitrary;
        use crate::review::tests::{FIRST_LINE, lines_of, review_of};
        use proptest::prelude::*;

        fn expected(line: &Line) -> LineRef {
            match line.kind {
                LineKind::Context => LineRef { old: line.old, new: line.new },
                LineKind::Added => LineRef { old: None, new: line.new },
                LineKind::Removed => LineRef { old: line.old, new: None },
            }
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(64))]

            #[test]
            fn every_line_gets_the_numbers_of_the_sides_it_lives_on(generated in arbitrary::diff()) {
                let review = review_of(&generated.text());
                for at in lines_of(&review) {
                    let line = &review.files[0].hunks[at.hunk].lines[at.index];
                    let position = for_line(&review, at).unwrap();
                    prop_assert_eq!(position.line, expected(line));
                    prop_assert!(position.line.number().is_some());
                    prop_assert_eq!(position.start, None);
                    prop_assert_eq!((position.old_path.as_str(), position.new_path.as_str()), ("src/old.rs", "src/new.rs"));
                    prop_assert_eq!(&position.refs, &review.mr.refs);
                }
            }

            #[test]
            fn a_range_names_its_first_and_last_line_and_stays_in_one_file(generated in arbitrary::diff(), pick in any::<(prop::sample::Index, prop::sample::Index)>()) {
                let review = review_of(&generated.text());
                let lines = lines_of(&review);
                let (a, b) = (pick.0.index(lines.len()), pick.1.index(lines.len()));
                let (first, last) = (lines[a.min(b)], lines[a.max(b)]);
                let position = for_range(&review, first, last).unwrap();
                let hunks = &review.files[0].hunks;
                prop_assert_eq!(position.line, expected(&hunks[last.hunk].lines[last.index]));
                prop_assert_eq!(position.start, Some(expected(&hunks[first.hunk].lines[first.index])));
                prop_assert_eq!(for_range(&review, first, LineAt { file: 1, ..FIRST_LINE }), None);
            }
        }
    }

    #[test]
    fn one_line_positions_follow_the_line_kind() {
        let review = review();
        let cases = [
            (FIRST_LINE, at(Some(12), Some(12)), "context carries both"),
            (LineAt { index: 1, ..FIRST_LINE }, at(Some(13), None), "removed carries old only"),
            (LineAt { index: 2, ..FIRST_LINE }, at(None, Some(13)), "added carries new only"),
            (LineAt { hunk: 1, index: 3, ..FIRST_LINE }, at(None, Some(43)), "second hunk, added"),
        ];
        for (line, expected, why) in cases {
            let position = for_line(&review, line).unwrap();
            assert_eq!(position.line, expected, "{why}");
            assert_eq!(position.start, None, "{why}");
            assert_eq!(position.refs, Refs { base: "aaaa".into(), start: "aaaa".into(), head: "bbbb".into() });
            assert_eq!((position.old_path.as_str(), position.new_path.as_str()), ("src/pay/charge.rs", "src/pay/charge.rs"));
        }
    }

    #[test]
    fn an_anchor_on_a_diff_line_gets_its_position_and_one_off_the_diff_gets_none() {
        let review = review();
        let removed = Anchor { path: "src/pay/charge.rs".into(), side: crate::forge::Side::Old, line: 13 };
        let position = for_anchor(&review, &removed).unwrap();
        assert_eq!((position.line, position.new_path.as_str()), (at(Some(13), None), "src/pay/charge.rs"));
        assert_eq!(for_anchor(&review, &Anchor { line: 900, ..removed.clone() }), None);
        assert_eq!(for_anchor(&review, &Anchor { path: "src/other.rs".into(), ..removed }), None);
    }

    #[test]
    fn out_of_range_indexes_give_nothing() {
        let review = review();
        assert_eq!(for_line(&review, LineAt { file: 9, ..FIRST_LINE }), None);
        assert_eq!(for_line(&review, LineAt { hunk: 9, ..FIRST_LINE }), None);
        assert_eq!(for_line(&review, LineAt { index: 99, ..FIRST_LINE }), None);
        assert_eq!(for_range(&review, FIRST_LINE, LineAt { index: 99, ..FIRST_LINE }), None);
    }

    #[test]
    fn a_range_ends_where_the_selection_ends_and_names_both_edges() {
        let review = review();
        let position = for_range(&review, LineAt { index: 1, ..FIRST_LINE }, LineAt { index: 3, ..FIRST_LINE }).unwrap();
        assert_eq!(position.line, at(None, Some(14)), "the end line is an added one");
        assert_eq!(position.start, Some(at(Some(13), None)), "the start line is a removed one");
    }

    #[test]
    fn a_range_may_cross_hunks_but_not_files() {
        let review = review();
        let across = for_range(&review, LineAt { index: 4, ..FIRST_LINE }, LineAt { hunk: 1, ..FIRST_LINE }).unwrap();
        assert_eq!(across.start, Some(at(Some(14), Some(15))), "context start");
        assert_eq!(across.line, at(Some(40), Some(41)));
        assert_eq!(for_range(&review, FIRST_LINE, LineAt { file: 1, ..FIRST_LINE }), None);
    }

    #[test]
    fn a_one_line_range_is_a_range_all_the_same() {
        let review = review();
        let line = LineAt { index: 2, ..FIRST_LINE };
        let position = for_range(&review, line, line).unwrap();
        assert_eq!(position.start, Some(position.line));
        assert_eq!(position.line, at(None, Some(13)));
    }
}

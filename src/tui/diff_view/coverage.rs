//! The coverage bar of a line: it takes the blank between the line's number and its sign, so a line never moves for it.
use crate::forge::LineCoverage;
use crate::review::{Place, Review, Row, Side};
use crate::tui::app::MrCoverage;
use crate::tui::marks;
use crate::tui::theme::Theme;
use ratatui::style::Modifier;
use ratatui::text::Span;

/// What the bars draw from.
#[derive(Clone, Copy)]
pub(super) struct CoverageBars<'c> {
    pub(super) coverage: &'c MrCoverage,
    pub(super) ascii: bool,
}

impl CoverageBars<'_> {
    /// `drawn`, a line from its numbers on, with the bar of the row's line on the new side.
    pub(super) fn on_row<'s>(self, review: &Review, row: &Row, drawn: Vec<Span<'s>>, theme: Theme) -> Vec<Span<'s>> {
        match review.place_of(row) {
            Some(Place::Line { file, new: Some(number), .. }) if review.peek != Some(Side::Old) => {
                self.on_line(&review.files[file].new_path, number, drawn, theme)
            }
            _ => drawn,
        }
    }

    /// The same for line `number` of the new side of `path`.
    pub(super) fn on_line<'s>(self, path: &str, number: u32, drawn: Vec<Span<'s>>, theme: Theme) -> Vec<Span<'s>> {
        match self.coverage.line(path, number) {
            Some(line) => with_bar(drawn, line, self.ascii, theme),
            None => drawn,
        }
    }
}

fn with_bar(drawn: Vec<Span<'_>>, line: LineCoverage, ascii: bool, theme: Theme) -> Vec<Span<'_>> {
    let Some((numbers, rest)) = drawn.split_first() else { return drawn };
    let Some(before) = numbers.content.strip_suffix(' ') else { return drawn };
    let glyph = marks::coverage(line, ascii);
    let is_dim = line == LineCoverage::Covered && theme.dims_covered();
    let dim = if is_dim { Modifier::DIM } else { Modifier::empty() };
    let bar = Span::styled(glyph.symbol, numbers.style.patch(glyph.style(&theme)).add_modifier(dim));
    [Span::styled(before.to_owned(), numbers.style), bar].into_iter().chain(rest.iter().cloned()).collect()
}

#[cfg(test)]
mod tests {
    use super::super::test_support::spans_text;
    use super::super::wrap::wrap_row;
    use super::super::{Anchors, Gutter, Overflow, row_line, side_by_side_lines};
    use super::*;
    use crate::review::tests::{coverage_of_charge, review};
    use crate::tui::theme::Theme;

    /// The first cells of each diff row of charge.rs, as `draw` cuts them.
    fn drawn(review: &Review, gutter: Gutter, ascii: bool) -> Vec<String> {
        let coverage = MrCoverage::new(&review.files, coverage_of_charge());
        let bars = CoverageBars { coverage: &coverage, ascii };
        let anchors = Anchors { markers: &review.markers(), stretch: None, coverage: Some(bars) };
        let lines = review.rows().into_iter().filter(|row| matches!(row, Row::Line { .. } | Row::Pair { .. }));
        let line_of = |row: Row| row_line(review, &anchors, &row, false, gutter, Overflow::Cut(40), Theme::default());
        lines.map(|row| spans_text(&line_of(row).spans).chars().take(gutter.wrap_indent() + 6).collect()).collect()
    }

    #[test]
    fn each_line_a_report_names_has_a_bar_before_its_sign_and_no_other_does() {
        insta::assert_snapshot!(drawn(&review(), Gutter::Both, false).join("\n"));
    }

    #[test]
    fn a_narrow_window_and_a_phone_keep_the_bars_in_ascii_too() {
        insta::assert_snapshot!([drawn(&review(), Gutter::One, true), drawn(&review(), Gutter::Bar, true)].concat().join("\n"));
    }

    #[test]
    fn the_code_before_shows_no_bar_and_the_code_after_shows_them() {
        let bars = |side| drawn(&Review { peek: Some(side), ..review() }, Gutter::One, false).join("").matches(['▐', '▕']).count();
        assert_eq!((bars(Side::Old), bars(Side::New)), (0, 5));
    }

    #[test]
    fn side_by_side_marks_the_new_side_alone() {
        let review = review().with_side_by_side(true);
        let coverage = MrCoverage::new(&review.files, coverage_of_charge());
        let bars = CoverageBars { coverage: &coverage, ascii: false };
        let anchors = Anchors { markers: &review.markers(), stretch: None, coverage: Some(bars) };
        for row in review.rows() {
            let Some(lines) = side_by_side_lines(&review, &anchors, &row, false, Overflow::Cut(140), Theme::default()) else { continue };
            let text = spans_text(&lines[0].spans);
            let (old, new): (String, String) = (text.chars().take(70).collect(), text.chars().skip(70).collect());
            assert!(!old.contains(['▐', '▕']), "{text}");
            let Some(Place::Line { new: number, .. }) = review.place_of(&row) else { continue };
            let expected = number.and_then(|n| coverage.line("src/pay/charge.rs", n)).filter(|_| row.file() == Some(0));
            assert_eq!(new.contains('▐'), expected == Some(LineCoverage::NotCovered), "{text}");
            assert_eq!(new.contains('▕'), expected == Some(LineCoverage::Covered), "{text}");
        }
    }

    #[test]
    fn a_wrapped_line_has_its_bar_on_its_first_row_only() {
        let review = review();
        let coverage = MrCoverage::new(&review.files, coverage_of_charge());
        let bars = CoverageBars { coverage: &coverage, ascii: false };
        let anchors = Anchors { markers: &review.markers(), stretch: None, coverage: Some(bars) };
        let row = review.rows().into_iter().find(|row| matches!(review.place_of(row), Some(Place::Line { new: Some(14), .. }))).unwrap();
        let line = row_line(&review, &anchors, &row, false, Gutter::One, Overflow::Wrap(24), Theme::default());
        let rows = wrap_row(line, 24, Gutter::One.wrap_indent());
        let with_bar: Vec<bool> = rows.iter().map(|row| spans_text(&row.spans).contains('▐')).collect();
        assert!(rows.len() > 1 && with_bar[0] && !with_bar[1..].contains(&true), "{with_bar:?}");
    }
}

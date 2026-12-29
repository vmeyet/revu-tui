//! Each kind of diff row drawn inline: the MR's own row, files, hunks and lines, tables boxed in Markdown files.
use super::anchors::{Anchors, anchor_spans, range_spans};
use super::line::{line_spans, pair_spans, peeked, quiet_spans};
use super::renamed::old_path_beside;
use super::wrap::is_blank;
use super::{ANCHOR_W, Gutter, Overflow, UNCUT};
use crate::diff::label::ChangeLabel;
use crate::diff::words::same_but_whitespace;
use crate::diff::{Line as DiffLine, LineKind};
use crate::forge::NoteLines;
use crate::review::{File, FileKind, Mark, Place, Review, Row, Thread, WholeFile, off_diff_label};
use crate::syntax::{self, Token};
use crate::tui::table::{self, TableLine};
use crate::tui::theme::Theme;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::ops::Range;
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;
use vtui::text::truncate;

const INDENT: &str = "   ";

pub(super) fn row_line<'a>(
    review: &Review,
    anchors: &Anchors<'_>,
    row: &Row,
    marked: bool,
    gutter: Gutter,
    overflow: Overflow,
    theme: Theme,
) -> Line<'a> {
    let width = match overflow {
        Overflow::Cut(width) => width,
        Overflow::Wrap(_) => UNCUT,
    };
    let bar = Span::styled(if marked { "▎" } else { " " }, Style::default().fg(theme.accent));
    let mut spans = vec![bar];
    let body = width.saturating_sub(1);
    if matches!(row, Row::Line { .. } | Row::Pair { .. } | Row::Context { .. }) {
        let marker = review.marker_of(anchors.markers, row);
        let spans_range = marker.is_none() && anchors.stretch.is_some_and(|stretch| stretch.covers(review, row));
        spans.extend(if spans_range { range_spans(theme) } else { anchor_spans(marker, theme) });
    }
    let body = if spans.len() > 1 { body.saturating_sub(ANCHOR_W) } else { body };
    let with_bar = |drawn: Vec<Span<'a>>| match anchors.coverage {
        Some(bars) => bars.on_row(review, row, drawn, theme),
        None => drawn,
    };
    match row {
        Row::Gap | Row::Thread { .. } => {}
        Row::Header => spans.extend(on_the_mr_spans(review, theme)),
        Row::File { index, open } => {
            let not_covered = anchors.coverage.map_or(0, |bars| bars.coverage.not_covered_in(&review.files[*index].new_path));
            spans.extend(file_spans(review, *index, *open, not_covered, gutter, body, theme));
        }
        Row::Hunk { file, index, open } => {
            let hidden = review.lines_hidden_above(*file, *index);
            spans.extend(hunk_spans(&review.files[*file], *index, *open, hidden, body, theme));
        }
        Row::Line { file, hunk, index } => {
            let file = &review.files[*file];
            let line = &file.hunks[*hunk].lines[*index];
            let shown = review.peek.map(|side| peeked(line, side));
            let drawn = line_spans(shown.as_ref().unwrap_or(line), file.spans(*hunk, *index), marked, gutter, body, theme);
            spans.extend(with_bar(with_table_lines(drawn, file, &line.text, gutter.wrap_indent(), overflow, theme)));
        }
        Row::Pair { file, hunk, removed, added } => {
            let file = &review.files[*file];
            let code = file.spans(*hunk, *added);
            let (old, new) = (&file.hunks[*hunk].lines[*removed], &file.hunks[*hunk].lines[*added]);
            let drawn = if review.quiet_whitespace && same_but_whitespace(&old.text, &new.text) {
                quiet_spans(old, new, code, marked, gutter, body, theme)
            } else {
                pair_spans(old, new, code, marked, gutter, body, theme)
            };
            spans.extend(with_bar(with_table_lines(drawn, file, &new.text, gutter.wrap_indent(), overflow, theme)));
        }
        Row::Context { file, old, new, .. } => {
            let line = context_line(review, *file, *old, *new);
            let line = match review.peek {
                Some(side) => peeked(&line, side),
                None => line,
            };
            let code = context_spans(review, *file, *new);
            let file = &review.files[*file];
            let drawn = line_spans(&line, code, marked, gutter, body, theme);
            spans.extend(with_bar(with_table_lines(drawn, file, &line.text, gutter.wrap_indent(), overflow, theme)));
        }
    }
    Line::from(spans)
}

fn whole_file(review: &Review, file: usize) -> Option<&WholeFile> {
    review.context.files.get(&review.files[file].new_path).map(Arc::as_ref)
}

/// The syntax colours of line `new` of a file read whole; right for its old side too, whose text is the same.
pub(super) fn context_spans(review: &Review, file: usize, new: u32) -> &[(Range<usize>, Token)] {
    whole_file(review, file).map_or(&[], |whole| whole.spans(new))
}

/// Line `new` of a file read whole, `old` on the old side.
pub(super) fn context_line(review: &Review, file: usize, old: u32, new: u32) -> DiffLine {
    let text = whole_file(review, file).and_then(|whole| whole.line(new)).unwrap_or_default().to_owned();
    DiffLine { kind: LineKind::Context, old: Some(old), new: Some(new), text, words: vec![], no_newline: false }
}

/// A drawn diff line, its table pipes as box lines when `text` is a table line of a markdown file,
/// its cells wrapped in their columns when it wraps, the text starting `indent` columns into the row;
/// the gutter and the sign before the text stay as they are.
pub(super) fn with_table_lines<'a>(
    mut spans: Vec<Span<'a>>,
    file: &File,
    text: &str,
    indent: usize,
    overflow: Overflow,
    theme: Theme,
) -> Vec<Span<'a>> {
    let Some(line) = TableLine::parse(text).filter(|_| syntax::is_markdown(&file.new_path)) else { return spans };
    let text_spans = spans.split_off(2.min(spans.len()));
    let pad = text_spans.last().filter(|span| is_blank(span)).cloned();
    let rows = match overflow {
        Overflow::Wrap(width) => {
            table::wrapped(&text_spans, line, width.saturating_sub(indent), pad.as_ref().map(|s| s.style).unwrap_or_default(), theme)
        }
        Overflow::Cut(_) => None,
    };
    match rows {
        // Each row is exactly as wide as the text column, so `wrap_row` cuts the line at their joins.
        Some(rows) => spans.extend(rows.into_iter().flatten().chain(pad)),
        None => spans.extend(table::boxed(text_spans, line, theme)),
    }
    spans
}

/// The row under the header: the conversations on the MR itself, `enter` opens them.
fn on_the_mr_spans<'a>(review: &Review, theme: Theme) -> Vec<Span<'a>> {
    let listed = review.conversations(&Place::Mr);
    if listed.is_empty() {
        return vec![];
    }
    let unresolved = listed.iter().filter_map(|c| c.thread.as_ref().and_then(|id| review.thread(id))).any(|t| !t.resolved);
    let (glyph, colour) = if unresolved { ("◆", theme.warn) } else { ("◇", theme.accent) };
    vec![Span::styled(format!("{glyph} {} on the MR", listed.len()), Style::default().fg(colour))]
}

fn file_spans<'a>(
    review: &Review,
    index: usize,
    open: bool,
    not_covered: usize,
    gutter: Gutter,
    width: usize,
    theme: Theme,
) -> Vec<Span<'a>> {
    let file = &review.files[index];
    let mark = if open { "▾ " } else { "▸ " };
    let (dir, base) = match file.new_path.rsplit_once('/') {
        Some((dir, base)) => (format!("{dir}/"), base.to_owned()),
        None => (String::new(), file.new_path.clone()),
    };
    let counts = format!("+{} −{}", file.additions, file.deletions);
    let in_file = |a: &crate::review::Anchor| review.hangs_in(a, index);
    let on_lines: Vec<&Thread> = review.threads.iter().filter(|t| t.off_diff.is_none() && t.anchor.as_ref().is_some_and(in_file)).collect();
    let resolved = on_lines.iter().filter(|t| t.resolved).count();
    let unresolved = on_lines.len() - resolved;
    let drafts = review.drafts.iter().filter(|d| d.anchor().is_some_and(|a| in_file(&a))).count();
    let (warn, faded) = (Style::default().fg(theme.warn), Style::default().fg(theme.faded));
    let off_diff = review.off_diff(index);
    let whole_file = Place::File { file: index };
    let on_file = review.conversations(&whole_file).len();
    let on_file_style = if review.mark_at(&whole_file) == Some(Mark::Unresolved) { warn } else { faded };
    let mut anchors: Vec<(String, Style)> = [
        (unresolved > 0).then(|| (format!("◆{unresolved}"), warn)),
        (resolved > 0).then(|| (format!("✓{resolved}"), faded)),
        (drafts > 0).then(|| (format!("◇{drafts}"), warn)),
    ]
    .into_iter()
    .flatten()
    .enumerate()
    .map(|(i, (text, style))| (format!("{}{text}", if i == 0 { "  " } else { " " }), style))
    .chain((on_file > 0).then(|| (format!(" · {on_file} on the file"), on_file_style)))
    .chain((not_covered > 0).then(|| (format!(" · {not_covered} not covered"), Style::default().fg(theme.danger))))
    .collect();
    let anchors_w: usize = anchors.iter().map(|(text, _)| text.width()).sum();
    let state = file_state(file, review, open);
    let tail_w = counts.width() + anchors_w + state.as_ref().map_or(0, |s| s.width() + 2);
    let beside_tail = width.saturating_sub(mark.width() + tail_w + 2);
    let off_diff_text = off_diff_counts(&off_diff, beside_tail.saturating_sub(file.new_path.width()));
    let free = beside_tail.saturating_sub(off_diff_text.width());
    anchors.push((off_diff_text, warn));
    let label = label_span(file.label, free.saturating_sub(file.new_path.width()), theme);
    let name_room = free - label.as_ref().map_or(0, Span::width);
    let name = gutter.path(&format!("{dir}{base}"), name_room);
    let (dir, base) = match name.rsplit_once('/') {
        Some((d, b)) => (format!("{d}/"), b.to_owned()),
        None => (String::new(), name),
    };
    let pad = name_room.saturating_sub(dir.width() + base.width()) + 2;
    let mut spans = vec![
        Span::styled(mark, Style::default().fg(theme.faded)),
        Span::styled(dir, Style::default().fg(theme.muted)),
        Span::styled(base, Style::default().add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(pad)),
        Span::styled(format!("+{}", file.additions), Style::default().fg(theme.success)),
        Span::raw(" "),
        Span::styled(format!("−{}", file.deletions), Style::default().fg(theme.danger)),
    ];
    spans.extend(anchors.into_iter().map(|(text, style)| Span::styled(text, style)));
    if let Some(state) = state {
        spans.push(Span::styled(format!("  {state}"), Style::default().fg(theme.faded)));
    }
    spans.extend(label);
    spans
}

/// ` · 1 outside the diff · 1 outdated`, or ` · 2 off the diff` when a file has both and they take more than `room`.
fn off_diff_counts(threads: &[&Thread], room: usize) -> String {
    let count_of = |lines| threads.iter().filter(|t| t.off_diff == Some(lines)).count();
    let counts = [NoteLines::Current, NoteLines::Outdated].map(|lines| (count_of(lines), off_diff_label(lines)));
    let full: String = counts.iter().filter(|(count, _)| *count > 0).map(|(count, label)| format!(" · {count} {label}")).collect();
    let has_both = counts.iter().all(|(count, _)| *count > 0);
    if has_both && full.width() > room { format!(" · {} off the diff", threads.len()) } else { full }
}

/// A row's label and the two cells before it, if `spare` cells are free: it never takes room from a path or a count.
/// `Edited` draws nothing: it is the common case, so a row without a word reads as an ordinary edit.
pub(crate) fn label_span(label: Option<ChangeLabel>, spare: usize, theme: Theme) -> Option<Span<'static>> {
    let label = label?;
    let style = match label {
        ChangeLabel::Whitespace | ChangeLabel::Formatting => Style::default().fg(theme.faded),
        ChangeLabel::Edited => return None,
        ChangeLabel::Rewritten => Style::default().fg(theme.warn),
    };
    let span = Span::styled(format!("  {}", label.word()), style);
    (span.width() <= spare).then_some(span)
}

fn file_state(file: &File, review: &Review, open: bool) -> Option<String> {
    if review.viewed.contains(&file.new_path) {
        return Some("viewed".into());
    }
    if file.binary {
        return Some("binary".into());
    }
    if file.too_large {
        return Some("too large".into());
    }
    match file.kind {
        FileKind::Renamed => Some(format!("renamed from {}", old_path_beside(&file.old_path, &file.new_path))),
        FileKind::Deleted => Some("deleted".into()),
        FileKind::Added => Some("added".into()),
        FileKind::Mode => Some("mode changed".into()),
        FileKind::Modified if !open => Some("folded".into()),
        FileKind::Modified => None,
    }
}

fn hunk_spans<'a>(file: &File, index: usize, open: bool, hidden: u32, width: usize, theme: Theme) -> Vec<Span<'a>> {
    let hunk = &file.hunks[index];
    let mark = if open { "▾ " } else { "▸ " };
    let (range, context) = match hunk.header.find(" @@") {
        Some(at) => (hunk.header[..at + 3].to_owned(), hunk.header[at + 3..].trim().to_owned()),
        None => (hunk.header.clone(), String::new()),
    };
    let count = if open { String::new() } else { format!("  ({} lines)", hunk.lines.len()) };
    let room = width.saturating_sub(INDENT.width() + mark.width() + range.width() + count.width() + 1);
    let spare = room.saturating_sub(context.width());
    let label = label_span(hunk.label, spare, theme);
    let beside_label = spare - label.as_ref().map_or(0, Span::width);
    let hidden = hidden_span(hidden, beside_label, theme).unwrap_or_default();
    let pad = if label.is_some() { beside_label - hidden.width() } else { 0 };
    vec![
        Span::styled(format!("{INDENT}{mark}"), Style::default().fg(theme.faded)),
        Span::styled(format!("{range} "), Style::default().fg(theme.muted)),
        Span::raw(truncate(&context, room)),
        Span::styled(count, Style::default().fg(theme.faded)),
        hidden,
        Span::raw(" ".repeat(pad)),
        label.unwrap_or_default(),
    ]
}

/// `  24 lines hidden`, when there are some and `spare` cells are free: it takes no room from the function's name.
fn hidden_span(lines: u32, spare: usize, theme: Theme) -> Option<Span<'static>> {
    let words = match lines {
        0 => return None,
        1 => "  1 line hidden".to_owned(),
        _ => format!("  {lines} lines hidden"),
    };
    let span = Span::styled(words, Style::default().fg(theme.muted));
    (span.width() <= spare).then_some(span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::Side;
    use crate::tui::diff_view::test_support::{long_added_line, painted, side_by_side_of, spans_text};
    use crate::tui::diff_view::wrap::wrap_row;

    /// The fixture review with its first file's line threads replaced by `resolved` flags, one thread each.
    fn with_line_threads(resolved: &[bool]) -> Review {
        let base = crate::review::tests::review();
        let sample = base.threads.iter().find(|t| t.anchor.is_some() && t.off_diff.is_none()).cloned().expect("a line thread");
        let others = base.threads.iter().filter(|t| t.id != sample.id).cloned();
        let made = resolved.iter().enumerate().map(|(i, &r)| Thread { id: format!("t{i}").into(), resolved: r, ..sample.clone() });
        Review { threads: others.chain(made).collect::<Vec<_>>().into(), ..base }
    }

    fn file_row(review: &Review) -> Vec<Span<'static>> {
        file_spans(review, 0, true, 0, Gutter::Both, 120, Theme::default())
    }

    #[test]
    fn a_renamed_file_says_where_it_was_from_its_folder() {
        let review = crate::review::tests::review();
        let mut file = review.files[0].clone();
        file.old_path = "src/cash/bill.rs".into();
        file.kind = FileKind::Renamed;
        let row = file_row(&Review { files: vec![file].into(), ..review });
        assert!(spans_text(&row).ends_with("renamed from ../cash/bill.rs"), "{}", spans_text(&row));
    }

    #[test]
    fn a_file_counts_open_and_resolved_threads_apart() {
        let all_resolved = file_row(&with_line_threads(&[true, true, true]));
        let text = spans_text(&all_resolved);
        assert!(text.contains("✓3") && !text.contains('◆'), "only resolved threads need nothing: {text}");
        let resolved = all_resolved.iter().find(|s| s.content.contains("✓3")).unwrap();
        assert_eq!(resolved.style.fg, Some(Theme::default().faded));
        let mixed = spans_text(&file_row(&with_line_threads(&[false, true, true])));
        assert!(mixed.contains("◆1 ✓2"), "{mixed}");
        let none = spans_text(&file_row(&with_line_threads(&[])));
        assert!(!none.contains('◆') && !none.contains('✓'), "{none}");
    }

    #[test]
    fn snapshot_file_row_with_a_thread_on_the_whole_file() {
        let review = crate::review::tests::review_with_file_thread("src/pay/charge.rs");
        let row = file_row(&review);
        assert!(spans_text(&row).contains(" · 1 on the file · 1 outdated"), "{}", spans_text(&row));
        insta::assert_snapshot!("file_row_on_the_file", painted(&row));
    }

    fn pricing(path: &str) -> File {
        File::from_diff(&crate::forge::DiffFile {
            diff: "@@ -1,5 +1,5 @@\n # Plans\n \n-| Plan | Seats |\n+| Plan | Seats \\| max |\n |:-----|------:|\n | Team | *10* |\n"
                .into(),
            old_path: path.into(),
            new_path: path.into(),
            ..Default::default()
        })
    }

    fn drawn_lines(file: &File, theme: Theme) -> Vec<Vec<Span<'static>>> {
        let lines = &file.hunks[0].lines;
        let each =
            lines.iter().enumerate().map(|(i, line)| (line_spans(line, file.spans(0, i), false, Gutter::Both, 60, theme), &line.text));
        let pair = (pair_spans(&lines[2], &lines[3], file.spans(0, 3), false, Gutter::Both, 60, theme), &lines[3].text);
        each.chain([pair])
            .map(|(spans, text)| with_table_lines(spans, file, text, Gutter::Both.wrap_indent(), Overflow::Cut(60), theme))
            .collect()
    }

    #[test]
    fn snapshot_markdown_table_hunk() {
        let theme = Theme::named("tokyonight").unwrap();
        let lines: Vec<String> = drawn_lines(&pricing("docs/pricing.md"), theme).iter().map(|spans| painted(spans)).collect();
        insta::assert_snapshot!("markdown_table_hunk", lines.join("\n---\n"));
    }

    #[test]
    fn snapshot_wrapped_markdown_table_in_a_narrow_pane() {
        let diff = crate::forge::DiffFile {
            diff: "@@ -1,4 +1,4 @@\n \
                   | Plan | Seats | Notes                             |\n \
                   |:-----|------:|:----------------------------------|\n\
                   -| Team |    10 | shared billing for each workspace |\n\
                   +| Team |    12 | team billing for all workspaces   |\n \
                   | Solo |     1 | one seat                          |\n"
                .into(),
            old_path: "docs/plans.md".into(),
            new_path: "docs/plans.md".into(),
            ..Default::default()
        };
        let review = Review::new((*crate::review::tests::review().mr).clone(), &[diff], vec![], &[]);
        let anchors = Anchors { markers: &review.markers(), stretch: None, coverage: None };
        let rows = review.rows().into_iter().filter(|row| matches!(row, Row::Line { .. } | Row::Context { .. }));
        let drawn = rows.flat_map(|row| {
            let line = row_line(&review, &anchors, &row, false, Gutter::Both, Overflow::Wrap(44), Theme::default());
            wrap_row(line, 44, Gutter::Both.wrap_indent())
        });
        insta::assert_snapshot!("wrapped_markdown_table", drawn.map(|line| spans_text(&line.spans)).collect::<Vec<_>>().join("\n"));
    }

    #[test]
    fn a_peek_draws_its_side_without_signs_or_fills_numbered_on_that_side_alone() {
        let peek = |side| side_by_side_of("@@ -1,2 +1,2 @@\n a\n-b\n+B\n", "a.txt").with_peek(Some(side));
        let drawn = |review: Review| -> Vec<String> {
            let anchors = Anchors { markers: &review.markers(), stretch: None, coverage: None };
            let lines = review.rows().into_iter().filter(|row| matches!(row, Row::Line { .. }));
            lines
                .map(|row| spans_text(&row_line(&review, &anchors, &row, false, Gutter::Both, Overflow::Cut(40), Theme::default()).spans))
                .collect()
        };
        assert_eq!(drawn(peek(Side::Old)), ["      1       a", "      2       b"]);
        assert_eq!(drawn(peek(Side::New)), ["           1  a", "           2  B"]);
    }

    #[test]
    fn table_pipes_stay_raw_outside_markdown_and_in_the_diff_text() {
        let file = pricing("docs/pricing.txt");
        let theme = Theme::default();
        assert!(drawn_lines(&file, theme).iter().all(|spans| !spans_text(spans).contains('│')));
        let markdown = pricing("docs/pricing.md");
        assert!(drawn_lines(&markdown, theme).iter().all(|spans| !spans_text(&spans[..2]).contains('│')), "the gutter stays");
        assert_eq!(markdown.hunks[0].lines[3].text, "| Plan | Seats \\| max |", "only the drawing changes");
    }

    #[test]
    fn a_wrapped_line_continues_under_its_text_whatever_the_gutter() {
        let review = long_added_line();
        let anchors = Anchors { markers: &review.markers(), stretch: None, coverage: None };
        let row = Row::Line { file: 0, hunk: 0, index: 1 };
        let wrapped = |gutter: Gutter| -> Vec<String> {
            let line = row_line(&review, &anchors, &row, false, gutter, Overflow::Wrap(30), Theme::default());
            wrap_row(line, 30, gutter.wrap_indent()).iter().map(|line| spans_text(&line.spans)).collect()
        };
        let x = |n: usize| "x".repeat(n);
        let under = |indent: usize, n: usize, pad: usize| format!("{}{}{}", " ".repeat(indent), x(n), " ".repeat(pad));
        assert_eq!(wrapped(Gutter::Both), [format!("           2 +{}", x(16)), under(14, 16, 0), under(14, 8, 8)]);
        assert_eq!(wrapped(Gutter::One), [format!("      2 +{}", x(21)), under(9, 19, 2)]);
    }

    fn labelled_file(path: &str, diff: &str) -> File {
        File::from_diff(&crate::forge::DiffFile { diff: diff.into(), old_path: path.into(), new_path: path.into(), ..Default::default() })
    }

    const REINDENT: &str = "@@ -1 +1 @@ fn charge()\n-  a;\n+    a;\n";

    #[test]
    fn a_hunk_row_ends_on_its_label_at_the_edge_of_the_pane() {
        let drawn = spans_text(&hunk_spans(&labelled_file("a.rs", REINDENT), 0, true, 0, 60, Theme::default()));
        assert_eq!(drawn.width(), 60);
        assert!(drawn.starts_with("   ▾ @@ -1 +1 @@ fn charge()") && drawn.ends_with("  whitespace"), "{drawn}");
    }

    #[test]
    fn a_hunk_row_drops_its_label_before_it_cuts_the_context() {
        let drawn = spans_text(&hunk_spans(&labelled_file("a.rs", REINDENT), 0, true, 0, 35, Theme::default()));
        assert_eq!(drawn, "   ▾ @@ -1 +1 @@ fn charge()");
    }

    fn hunk_row(hidden: u32, width: usize) -> String {
        spans_text(&hunk_spans(&labelled_file("a.rs", REINDENT), 0, true, hidden, width, Theme::default()))
    }

    #[test]
    fn a_hunk_row_says_how_many_lines_are_hidden_above_it() {
        assert!(hunk_row(24, 80).starts_with("   ▾ @@ -1 +1 @@ fn charge()  24 lines hidden  "), "{}", hunk_row(24, 80));
        assert!(hunk_row(1, 80).contains("  1 line hidden  "), "{}", hunk_row(1, 80));
        assert!(!hunk_row(0, 80).contains("hidden"));
        assert_eq!(hunk_row(24, 80).width(), 80, "its label stays at the edge of the pane");
        let muted = hidden_span(24, 80, Theme::default()).unwrap().style.fg;
        assert_eq!(muted, Some(Theme::default().muted));
    }

    #[test]
    fn a_narrow_hunk_row_drops_the_hidden_lines_before_its_label_and_the_function_name() {
        let whole = "   ▾ @@ -1 +1 @@ fn charge()  24 lines hidden  whitespace";
        assert_eq!(hunk_row(24, whole.width()), whole);
        let without_count = hunk_row(24, whole.width() - 1);
        assert!(without_count.ends_with("  whitespace") && !without_count.contains("hidden"), "{without_count}");
        assert_eq!(hunk_row(24, 28), "   ▾ @@ -1 +1 @@ fn charge()");
    }

    fn drawn_file_row(file: &File, width: usize) -> String {
        let review = Review { files: [file.clone()].into(), ..Review::new(crate::review::tests::mr(), &[], vec![], &[]) };
        spans_text(&file_spans(&review, 0, true, 0, Gutter::Both, width, Theme::default()))
    }

    #[test]
    fn a_file_row_ends_on_its_label() {
        let drawn = drawn_file_row(&labelled_file("src/a.rs", REINDENT), 60);
        assert!(drawn.ends_with("+1 −1  whitespace") && drawn.starts_with("▾ src/a.rs "), "{drawn}");
    }

    #[test]
    fn a_narrow_file_row_drops_its_label_and_keeps_the_path_and_the_counts_whole() {
        assert_eq!(drawn_file_row(&labelled_file("src/a.rs", REINDENT), 20), "▾ src/a.rs     +1 −1");
    }

    #[test]
    fn a_label_with_no_room_beside_a_long_path_leaves_the_path_whole() {
        let path = "src/pay/checkout_totals.rs";
        let drawn = drawn_file_row(&labelled_file(path, REINDENT), 40);
        assert!(drawn.contains(path), "{drawn}");
        assert!(!drawn.contains("whitespace"), "{drawn}");
    }

    #[test]
    fn a_file_with_nothing_to_label_shows_none() {
        let drawn = drawn_file_row(&labelled_file("logo.png", ""), 60);
        assert!(drawn.ends_with("+0 −0  binary"), "{drawn}");
    }

    const EDIT: &str = "@@ -1 +1 @@ fn charge()\n-let a = 1;\n+let a = 2;\n";

    #[test]
    fn an_edited_hunk_row_draws_no_label() {
        let drawn = spans_text(&hunk_spans(&labelled_file("a.rs", EDIT), 0, true, 0, 60, Theme::default()));
        assert_eq!(drawn, "   ▾ @@ -1 +1 @@ fn charge()");
    }

    #[test]
    fn an_edited_file_row_draws_no_label() {
        let drawn = drawn_file_row(&labelled_file("src/a.rs", EDIT), 60);
        assert!(drawn.ends_with("+1 −1") && drawn.starts_with("▾ src/a.rs "), "{drawn}");
    }

    #[test]
    fn snapshot_labels_read_dim_or_warned() {
        let theme = Theme::named("tokyonight").unwrap();
        let labels = [ChangeLabel::Whitespace, ChangeLabel::Formatting, ChangeLabel::Rewritten];
        let drawn: Vec<Span<'_>> = labels.into_iter().filter_map(|label| label_span(Some(label), 20, theme)).collect();
        insta::assert_snapshot!("change_labels", painted(&drawn));
    }

    #[test]
    fn hunk_rows_split_range_and_context_and_count_when_folded() {
        let file = File::from_diff(&crate::forge::DiffFile {
            diff: "@@ -12,4 +12,5 @@ pub async fn charge\n a\n".into(),
            new_path: "a.rs".into(),
            old_path: "a.rs".into(),
            ..Default::default()
        });
        let open = spans_text(&hunk_spans(&file, 0, true, 0, 80, Theme::default()));
        assert_eq!(open, "   ▾ @@ -12,4 +12,5 @@ pub async fn charge");
        let closed = spans_text(&hunk_spans(&file, 0, false, 0, 80, Theme::default()));
        assert!(closed.ends_with("(1 lines)"), "{closed}");
    }

    #[test]
    fn a_file_row_leaves_out_the_threads_of_the_file_that_had_its_path() {
        for review in crate::review::tests::path_taken_again() {
            for file in 0..2 {
                let drawn = spans_text(&file_spans(&review, file, true, 0, Gutter::Both, 80, Theme::default()));
                assert!(drawn.contains("◆1"), "{drawn}");
            }
        }
    }

    #[test]
    fn the_row_of_a_renamed_file_counts_its_outdated_threads() {
        let drawn = spans_text(&file_row(&crate::review::tests::with_threads_outdated(crate::review::tests::renamed())));
        assert!(drawn.contains("2 outdated"), "{drawn}");
    }

    #[test]
    fn a_file_row_counts_the_threads_outside_the_diff_apart_from_the_outdated_ones() {
        let row = file_row(&crate::review::tests::review_with_both_off_the_diff());
        assert!(spans_text(&row).contains(" · 1 outside the diff · 1 outdated"), "{}", spans_text(&row));
    }

    fn row_text_at(review: &Review, width: usize) -> String {
        spans_text(&file_spans(review, 0, true, 0, Gutter::Both, width, Theme::default()))
    }

    #[test]
    fn a_file_row_counts_both_kinds_as_one_total_only_when_apart_they_would_cut_the_path() {
        let on_line = crate::review::Anchor { path: "src/pay/charge.rs".into(), side: Side::New, line: 13 };
        let review = crate::review::tests::review_with_both_off_the_diff().with_drafts(vec![crate::review::Draft::at(on_line, "nit")]);
        let apart = "▾ src/pay/charge.rs  +4 −2  ◇1 · 1 outside the diff · 1 outdated";
        assert_eq!(row_text_at(&review, apart.width()), apart);
        assert_eq!(
            row_text_at(&review, apart.width() - 1).split_whitespace().collect::<Vec<_>>().join(" "),
            "▾ src/pay/charge.rs +4 −2 ◇1 · 2 off the diff"
        );
    }

    #[test]
    fn a_file_row_with_one_kind_off_the_diff_keeps_its_words_when_narrow() {
        let row = row_text_at(&crate::review::tests::review(), 40);
        assert!(row.contains(" · 1 outdated") && !row.contains("off the diff"), "{row}");
    }
}

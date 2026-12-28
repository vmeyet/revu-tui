//! The file tree pane: folders and files with the same counts and marks as the diff's file rows.
use super::app::{App, Focus, List, ListRow};
use super::diff_view::label_span;
use super::marks::coverage as coverage_mark;
use super::ui::{settle_scroll, side_pane};
use crate::ai::triage::Risk;
use crate::forge::LineCoverage;
use crate::review::Review;
use crate::review::tree::TreeRow;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;
use vtui::text::truncate;

pub(crate) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let theme = app.theme;
    let Some(open) = &app.open else { return };
    let Some(tree) = &open.tree else { return };
    let progress = open.review.progress();
    let title = format!("Files · {}/{} viewed", progress.viewed, progress.files);
    let block = side_pane(theme, &title, app.focus == Focus::Side, app.layout.zen);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let height = inner.height as usize;
    let scroll = settle_scroll(0, tree.selected, height);
    let selected = tree.selected;
    let shown: Vec<TreeRow> = app.kept.tree_rows(open).iter().skip(scroll).take(height).cloned().collect();
    let lines: Vec<Line<'_>> =
        shown.iter().zip(scroll..).map(|(row, i)| row_line(app, &open.review, row, i == selected, inner.width as usize)).collect();
    f.render_widget(Paragraph::new(lines), inner);
    let list_rows: Vec<ListRow> = (scroll..)
        .zip(inner.y..)
        .take(shown.len())
        .map(|(index, y)| ListRow { area: Rect { y, height: 1, ..inner }, list: List::Tree, index })
        .collect();
    app.drawn.list_rows.extend(list_rows);
}

fn row_line<'a>(app: &App, review: &Review, row: &TreeRow, selected: bool, width: usize) -> Line<'a> {
    let theme = app.theme;
    let bar = Span::styled(if selected { "▎" } else { " " }, Style::default().fg(theme.accent));
    match row {
        TreeRow::Folder { name, depth, open, files, .. } => {
            let mark = if *open { "▾ " } else { "▸ " };
            let count = if *open { String::new() } else { format!("  {files}") };
            Line::from(vec![
                bar,
                Span::raw("  ".repeat(*depth)),
                Span::styled(mark, Style::default().fg(theme.faded)),
                Span::styled(format!("{name}/"), Style::default().fg(theme.muted)),
                Span::styled(count, Style::default().fg(theme.faded)),
            ])
        }
        TreeRow::File { index, name, depth } => file_line(app, review, *index, name, *depth, bar, width),
    }
}

fn not_covered_mark(app: &App) -> &'static str {
    coverage_mark(LineCoverage::NotCovered, app.ascii).symbol
}

/// A file: its name, tinted by the risk Jev saw in it, then `+adds −dels`, `◆n` unresolved threads, `▌n` lines no test ran, `✓` once viewed and its label if it fits, right aligned.
fn file_line<'a>(app: &App, review: &Review, index: usize, name: &str, depth: usize, bar: Span<'a>, width: usize) -> Line<'a> {
    let file = &review.files[index];
    let theme = app.theme;
    let risk = app.risk(&file.new_path);
    let viewed = review.viewed.contains(&file.new_path);
    let threads = review.threads.iter().filter(|t| t.unresolved() && t.anchor.as_ref().is_some_and(|a| review.hangs_in(a, index))).count();
    let threads = if threads > 0 { format!(" ◆{threads}") } else { String::new() };
    let not_covered = app.coverage_on_screen().map_or(0, |coverage| coverage.not_covered_in(&file.new_path));
    let not_covered = if not_covered > 0 { format!(" {}{not_covered}", not_covered_mark(app)) } else { String::new() };
    let viewed_mark = if viewed { " ✓" } else { "" };
    let counts = format!("+{} −{}", file.additions, file.deletions);
    let indent = "  ".repeat(depth) + "  ";
    let free = width.saturating_sub(1 + indent.width() + counts.width() + threads.width() + not_covered.width() + viewed_mark.width() + 1);
    let label = label_span(file.label, free.saturating_sub(name.width()), theme);
    let room = free - label.as_ref().map_or(0, Span::width);
    let name = truncate(name, room);
    let pad = room.saturating_sub(name.width()) + 1;
    let text = match (viewed, risk) {
        (true, _) => Style::default().fg(theme.faded),
        (false, Some(Risk::Security)) => Style::default().fg(theme.danger).add_modifier(Modifier::BOLD),
        (false, Some(Risk::Data)) => Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        (false, Some(Risk::Cosmetic)) => Style::default().fg(theme.muted),
        (false, _) => Style::default().add_modifier(Modifier::BOLD),
    };
    let marks_style = Style::default().fg(if viewed { theme.success } else { theme.warn });
    Line::from(vec![
        bar,
        Span::raw(indent),
        Span::styled(name, text),
        Span::raw(" ".repeat(pad)),
        Span::styled(format!("+{}", file.additions), Style::default().fg(theme.success)),
        Span::raw(" "),
        Span::styled(format!("−{}", file.deletions), Style::default().fg(theme.danger)),
        Span::styled(threads, marks_style),
        Span::styled(not_covered, Style::default().fg(theme.danger)),
        Span::styled(viewed_mark, marks_style),
        label.unwrap_or_default(),
    ])
}

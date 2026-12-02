//! The commit pane: one row per commit, oldest on top, then the whole message of the one under the cursor.
use super::app::{App, Focus, Listed};
use super::theme::Theme;
use super::thread_view::wrap;
use super::ui::{draw_empty, settle_scroll, short_age, side_pane};
use crate::forge::Commit;
use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;
use vtui::text::truncate;

/// From this many columns a row has room for the author; under it, only the message below names them.
const WITH_AUTHOR: usize = 60;
const AUTHOR_WIDTH: usize = 14;

pub(crate) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let theme = app.theme;
    let Some(commits) = app.open.as_ref().and_then(|open| open.commits.as_ref()) else { return };
    let title = match &commits.listed {
        Listed::Ready(listed) => match &commits.opening {
            Some(sha) => format!("Commits · {} · reading {}", listed.len(), sha.short()),
            None => format!("Commits · {}", listed.len()),
        },
        Listed::Waiting | Listed::Failed(_) => "Commits".to_owned(),
    };
    let block = side_pane(theme, &title, app.focus == Focus::Side, app.layout.zen);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let listed = match &commits.listed {
        Listed::Waiting => return draw_empty(f, theme, inner, &[app.spinner(), "", "reading the commits"]),
        Listed::Failed(message) => return draw_empty(f, theme, inner, &["commits unreadable", message, "", "r to retry"]),
        Listed::Ready(listed) => listed,
    };
    let Some(selected) = listed.get(commits.selected) else { return draw_empty(f, theme, inner, &["no commit yet"]) };
    let [list, rule, message] =
        Layout::vertical([Constraint::Max(list_height(listed.len(), inner.height)), Constraint::Length(1), Constraint::Min(0)])
            .areas(inner);
    let under_the_shas = Rect { x: message.x + 1, width: message.width.saturating_sub(1), ..message };
    f.render_widget(Paragraph::new(list_lines(listed, commits.selected, list, app.today, theme)), list);
    f.render_widget(Paragraph::new("─".repeat(usize::from(rule.width))).style(Style::default().fg(theme.border)), rule);
    let rows = message_rows(selected, app.today, theme, usize::from(under_the_shas.width));
    let scroll = commits.scroll.min(rows.len().saturating_sub(usize::from(under_the_shas.height)));
    f.render_widget(Paragraph::new(rows).scroll((u16::try_from(scroll).unwrap_or(u16::MAX), 0)), under_the_shas);
    if let Some(pane) = app.open.as_mut().and_then(|open| open.commits.as_mut()) {
        pane.scroll = scroll;
    }
}

/// The list takes the rows it needs, up to half the pane: the message under it keeps the other half.
fn list_height(commits: usize, pane: u16) -> u16 {
    u16::try_from(commits).unwrap_or(u16::MAX).min(pane / 2).max(1)
}

/// The rows of `listed` that fit in `area`, the one at `selected` among them.
fn list_lines<'a>(listed: &[Commit], selected: usize, area: Rect, today: DateTime<Utc>, theme: Theme) -> Vec<Line<'a>> {
    let height = usize::from(area.height);
    let scroll = settle_scroll(0, selected, height);
    let shown = listed.iter().enumerate().skip(scroll).take(height);
    shown.map(|(index, commit)| row_line(commit, index == selected, usize::from(area.width), today, theme)).collect()
}

fn age(commit: &Commit, today: DateTime<Utc>) -> String {
    short_age((today - commit.authored_at).to_std().unwrap_or_default())
}

fn row_line<'a>(commit: &Commit, selected: bool, width: usize, today: DateTime<Utc>, theme: Theme) -> Line<'a> {
    let bar = Span::styled(if selected { "▎" } else { " " }, Style::default().fg(theme.accent));
    let sha = format!(" {} ", commit.sha.short());
    let author = if width >= WITH_AUTHOR { format!("{:<AUTHOR_WIDTH$} ", truncate(&commit.author, AUTHOR_WIDTH)) } else { String::new() };
    let age = format!("{:>3}", age(commit, today));
    let room = width.saturating_sub(1 + sha.width() + 1 + author.width() + age.width());
    let title = truncate(&commit.message.title, room);
    let pad = room.saturating_sub(title.width()) + 1;
    Line::from(vec![
        bar,
        Span::styled(sha, Style::default().fg(theme.muted)),
        Span::styled(title, if selected { Style::default().add_modifier(Modifier::BOLD) } else { Style::default() }),
        Span::raw(" ".repeat(pad)),
        Span::styled(author, Style::default().fg(theme.muted)),
        Span::styled(age, Style::default().fg(theme.faded)),
    ])
}

/// The whole message: the title, who wrote it and when, then the description as git holds it. One line per row of
/// a pane `width` wide, cut at words, so the scroll counts the rows that are drawn.
fn message_rows(commit: &Commit, today: DateTime<Utc>, theme: Theme, width: usize) -> Vec<Line<'static>> {
    let title = Line::from(Span::styled(commit.message.title.clone(), Style::default().add_modifier(Modifier::BOLD)));
    let by = Line::from(Span::styled(format!("{} · {}", commit.author, age(commit, today)), Style::default().fg(theme.faded)));
    let description = commit.message.description.lines().map(|line| Line::from(line.to_owned()));
    let lines = [title, by].into_iter().chain((!commit.message.description.is_empty()).then(Line::default)).chain(description);
    lines.flat_map(|line| wrap(line, width)).collect()
}

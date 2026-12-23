//! The publish modal: the drafts in one list that scrolls, the approval tick, one key to send them all.
use super::app::{App, Publish};
use super::theme::Theme;
use super::ui::{centred, settle_scroll};
use crate::review::{Destination, Draft, Levelled, Side};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use unicode_width::UnicodeWidthStr;
use vtui::pane;
use vtui::text::truncate;

/// Wide enough for a title of 80 characters, what the quick review asks for, beside its place and level.
const WIDTH: u16 = 120;
const FRAME_ROWS: u16 = 2;
/// The rows around the drafts when the modal has room for all of them.
const FULL_CHROME: u16 = 7;
/// The rows no draft may take: the summary, the approval tick and the footer.
const FIXED_ROWS: u16 = 3;

/// Where each part goes, top to bottom; one with no room has no height.
struct Parts {
    summary: Rect,
    above: Rect,
    list: Rect,
    below: Rect,
    approve: Rect,
    footer: Rect,
}

impl Parts {
    /// A blank row never hides a draft. On a tiny screen the counts of hidden drafts go first, then the summary and the approval tick.
    fn of_modal(inner: Rect, drafts: u16) -> Self {
        let rows = inner.height;
        let row_if = |shown: bool| Constraint::Length(u16::from(shown));
        let hides_drafts = rows < drafts.saturating_add(FIXED_ROWS);
        let beside_list = row_if(if hides_drafts { rows > FIXED_ROWS + 2 } else { rows >= drafts.saturating_add(FIXED_ROWS + 2) });
        let blank = row_if(rows >= drafts.saturating_add(FULL_CHROME));
        let parts = [blank, row_if(rows > 3), beside_list, Constraint::Min(0), beside_list, row_if(rows > 2), blank, row_if(true)];
        let [_, summary, above, list, below, approve, _, footer] = Layout::vertical(parts).areas(inner);
        Self { summary, above, list, below, approve, footer }
    }
}

pub(crate) fn draw(f: &mut Frame<'_>, app: &App, publish: &Publish, area: Rect) {
    let theme = app.theme;
    let Some(open) = &app.open else { return };
    let drafts = open.review.drafts_by_level();
    let listed = u16::try_from(drafts.len()).unwrap_or(u16::MAX);
    let height = listed.saturating_add(FULL_CHROME + FRAME_ROWS).min(area.height);
    let popup = centred(area, WIDTH.min(area.width), height);
    let block = pane::framed(&theme, "Publish review", true).style(Style::default().bg(theme.surface));
    let parts = Parts::of_modal(block.inner(popup), listed);
    f.render_widget(Clear, popup);
    f.render_widget(block, popup);

    let visible = usize::from(parts.list.height);
    let scroll = settle_scroll(0, publish.selected.min(drafts.len().saturating_sub(1)), visible);
    let stranded = open.review.stranded();
    let rows = drafts.iter().enumerate().skip(scroll).take(visible).map(|(row, (index, draft))| {
        draft_line(draft, row == publish.selected, stranded.contains(index), usize::from(parts.list.width), theme)
    });
    f.render_widget(Paragraph::new(rows.collect::<Vec<_>>()), parts.list);
    f.render_widget(hidden_line("↑", scroll, theme), parts.above);
    f.render_widget(hidden_line("↓", drafts.len().saturating_sub(scroll + visible), theme), parts.below);
    f.render_widget(summary_line(&open.review.drafts), parts.summary);
    f.render_widget(approve_line(publish, app.finished_reason(), theme), parts.approve);
    f.render_widget(footer_line(app, publish, drafts.len()), parts.footer);
}

fn summary_line<'a>(drafts: &[Draft]) -> Line<'a> {
    let files = drafts.iter().filter_map(|d| d.anchor().map(|a| a.path)).collect::<std::collections::BTreeSet<_>>().len();
    Line::from(Span::styled(
        format!("{} draft{} on {files} file{}", drafts.len(), plural(drafts.len()), plural(files)),
        Style::default().add_modifier(Modifier::BOLD),
    ))
}

/// How many drafts are out of sight on the side `arrow` points to; blank when none is.
fn hidden_line<'a>(arrow: &str, hidden: usize, theme: Theme) -> Line<'a> {
    if hidden == 0 {
        return Line::default();
    }
    Line::from(Span::styled(format!("  {arrow} {hidden} more"), Style::default().fg(theme.muted)))
}

fn footer_line<'a>(app: &App, publish: &Publish, drafts: usize) -> Line<'a> {
    let theme = app.theme;
    if publish.busy {
        return Line::from(vec![
            Span::styled(app.spinner(), Style::default().fg(theme.accent)),
            Span::styled(" publishing", Style::default().fg(theme.muted)),
        ]);
    }
    Line::from(vec![
        Span::styled(if publish.selected >= drafts { "▎" } else { " " }, Style::default().fg(theme.accent)),
        Span::styled("enter publish", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
        Span::styled(" · e edit · d delete · esc back", Style::default().fg(theme.faded)),
    ])
}

/// The approval tick, or why this MR takes none.
fn approve_line<'a>(publish: &Publish, finished: Option<String>, theme: Theme) -> Line<'a> {
    if let Some(reason) = finished {
        return Line::from(Span::styled(format!("no approval: {reason}"), Style::default().fg(theme.faded)));
    }
    let tick = if publish.approve { "[x]" } else { "[ ]" };
    Line::from(vec![
        Span::styled(format!("{tick} approve"), Style::default().fg(if publish.approve { theme.success } else { theme.muted })),
        Span::styled("  a to toggle", Style::default().fg(theme.faded)),
    ])
}

/// One draft: where it hangs, its level and its first line; `✗` when its line left the diff.
fn draft_line<'a>(draft: &Draft, selected: bool, stranded: bool, room: usize, theme: Theme) -> Line<'a> {
    let place = match (&draft.destination, draft.anchor()) {
        (Destination::Reply { .. }, _) => "reply".to_owned(),
        (_, Some(anchor)) => {
            let name = anchor.path.rsplit('/').next().unwrap_or(&anchor.path);
            let sign = if anchor.side == Side::Old { "-" } else { "" };
            format!("{name}:{sign}{}", anchor.line)
        }
        (_, None) => "MR".to_owned(),
    };
    let place = format!("{place:<21}");
    let Levelled { level, text } = Levelled::parse(&draft.body);
    let level = level.map(|level| Span::styled(format!("{}  ", level.name()), Style::default().fg(theme.level(level)))).unwrap_or_default();
    let body = truncate(text.lines().next().unwrap_or_default(), room.saturating_sub(place.width() + level.width() + 2));
    Line::from(vec![
        Span::styled(if selected { "▎" } else { " " }, Style::default().fg(theme.accent)),
        Span::styled(if stranded { "✗" } else { " " }, Style::default().fg(theme.danger)),
        Span::styled(place, Style::default().fg(theme.muted)),
        level,
        Span::styled(body, if selected { Style::default().add_modifier(Modifier::BOLD) } else { Style::default() }),
    ])
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

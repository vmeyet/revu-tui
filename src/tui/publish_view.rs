//! The publish modal: every draft on one screen, the approval tick, one key to send them all.
use super::app::{App, Publish};
use super::ui::centred;
use crate::review::{Destination, Draft, Levelled, Side};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use unicode_width::UnicodeWidthStr;
use vtui::pane;
use vtui::text::truncate;

const WIDTH: u16 = 64;
const CHROME_ROWS: u16 = 9;

pub(crate) fn draw(f: &mut Frame<'_>, app: &App, publish: &Publish, area: Rect) {
    let theme = app.theme;
    let Some(open) = &app.open else { return };
    let drafts = &open.review.drafts;
    let files = drafts.iter().filter_map(|d| d.anchor().map(|a| a.path)).collect::<std::collections::BTreeSet<_>>().len();
    let width = WIDTH.min(area.width);
    let height = (drafts.len() as u16 + CHROME_ROWS).min(area.height);
    let popup = centred(area, width, height);
    let block = pane::framed(&theme, "Publish review", true);
    let inner = block.inner(popup);
    let room = inner.width as usize;
    let muted = Style::default().fg(theme.muted);
    let mut lines = vec![
        Line::default(),
        Line::from(Span::styled(
            format!("{} draft{} on {files} file{}", drafts.len(), plural(drafts.len()), plural(files)),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::default(),
    ];
    let stranded = open.review.stranded();
    let rows = open.review.drafts_by_level().into_iter().enumerate();
    lines.extend(rows.map(|(row, (index, draft))| draft_line(draft, row == publish.selected, stranded.contains(&index), room, theme)));
    lines.push(Line::default());
    lines.push(approve_line(publish, app.finished_reason(), theme));
    lines.push(Line::default());
    let footer = if publish.busy {
        Line::from(vec![Span::styled(app.spinner(), Style::default().fg(theme.accent)), Span::styled(" publishing", muted)])
    } else {
        let on_footer = publish.selected >= drafts.len();
        Line::from(vec![
            Span::styled(if on_footer { "▎" } else { " " }, Style::default().fg(theme.accent)),
            Span::styled("enter publish", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
            Span::styled(" · e edit · d delete · esc back", Style::default().fg(theme.faded)),
        ])
    };
    lines.push(footer);
    f.render_widget(Clear, popup);
    f.render_widget(Paragraph::new(lines).block(block).style(Style::default().bg(theme.surface)), popup);
}

/// The approval tick, or why this MR takes none.
fn approve_line<'a>(publish: &Publish, finished: Option<String>, theme: super::theme::Theme) -> Line<'a> {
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
fn draft_line<'a>(draft: &Draft, selected: bool, stranded: bool, room: usize, theme: super::theme::Theme) -> Line<'a> {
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

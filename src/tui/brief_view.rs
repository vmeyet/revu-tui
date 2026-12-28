//! The cover page, centred over the panes: calm sections under faded headers, the description in
//! the same Markdown as notes, a cursor bar on the thread rows `enter` jumps to.
use super::app::{App, Brief};
use super::diff_view::pipeline_glyph;
use super::prose::Drawn;
use super::theme::Theme;
use super::thread_view::{body_lines, level_spans};
use super::ui::{DEPLOYED, Link, centred, short_age};
use crate::forge::{Me, ReviewState, User, approvals_in_words};
use crate::people::{People, Person};
use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Padding, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;
use vtui::pane;
use vtui::text::truncate;

/// How the cover draws: its palette, and how people read.
#[derive(Clone, Copy)]
struct Look {
    theme: Theme,
    people: People,
}

/// Share of the screen the cover takes each way, and the widest it gets: past that, lines are too long to read.
const SIZE_PCT: u16 = 90;
const MAX_WIDTH: u16 = 110;
const PAD_X: u16 = 2;
const PAD_Y: u16 = 1;
/// Lines each thread takes: what it says, then where it is.
const THREAD_ROWS: usize = 2;

pub(crate) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let theme = app.theme;
    let people = app.people;
    let today = app.today;
    let from_review = app.open.as_ref().is_some_and(|o| app.brief.as_ref().is_some_and(|b| b.key == o.key));
    let coverage = from_review.then(|| app.coverage_on_the_cover()).flatten();
    let Some(brief) = app.brief.as_mut() else { return };
    let width = (area.width * SIZE_PCT / 100).clamp(area.width.min(40), MAX_WIDTH).min(area.width);
    let text_w = width.saturating_sub(2 + 2 * PAD_X);
    let me = app.me.on(&brief.key).clone();
    let description = DescriptionLayout::kept_or_new(app.description_layout.take(), &brief.description, me, usize::from(text_w), theme);
    let description = &app.description_layout.insert(description).lines.rows;
    let (lines, target_lines, app_lines) = lines(brief, coverage, description, Look { theme, people }, today, usize::from(text_w));
    let rows = wrapped_rows(&lines, text_w);
    let frame_y = 2 + 2 * PAD_Y;
    let height = (rows as u16).saturating_add(frame_y).min(area.height * SIZE_PCT / 100).max(area.height.min(10));
    let popup = centred(area, width, height);
    let hint = match (from_review, brief.selected_thread()) {
        (true, Some(thread)) => {
            let keys = " · enter go there · esc close ";
            let room = usize::from(width).saturating_sub(4 + keys.width());
            format!(" {}{keys}", keep_end(&thread.place, room))
        }
        (true, None) => " j k move · p pipeline · o browser · y copy · esc close ".to_owned(),
        (false, _) => " enter open the MR · j k scroll · o browser · y copy · esc close ".to_owned(),
    };
    let block = pane::framed(&theme, &format!("{} {}", brief.reference, brief.title), true)
        .padding(Padding::new(PAD_X, PAD_X, PAD_Y, PAD_Y))
        .title_bottom(Line::from(Span::styled(hint, Style::default().fg(theme.faded))));
    let inner = block.inner(popup);
    let visible = usize::from(inner.height);
    if brief.follow
        && let Some(&line) = brief.selected.and_then(|i| target_lines.get(i))
    {
        let at = wrapped_rows(&lines[..line], inner.width);
        let end = wrapped_rows(&lines[..(line + THREAD_ROWS).min(lines.len())], inner.width);
        brief.scroll = brief.scroll.clamp(end.saturating_sub(visible), at);
        brief.follow = false;
    }
    brief.scroll = brief.scroll.min(rows.saturating_sub(visible));
    let links = app_links(brief, &lines, &app_lines, inner);
    let paragraph = Paragraph::new(lines).wrap(Wrap { trim: false }).scroll((brief.scroll as u16, 0));
    f.render_widget(Clear, popup);
    f.render_widget(paragraph.block(block).style(Style::default().bg(theme.surface)), popup);
    app.drawn.links.extend(links);
}

/// Each review app's address where it shows in `inner`, so a click opens it.
fn app_links(brief: &Brief, lines: &[Line<'_>], app_lines: &[usize], inner: Rect) -> Vec<Link> {
    let shown = |line: usize| {
        let row = wrapped_rows(&lines[..line], inner.width).checked_sub(brief.scroll)?;
        u16::try_from(row).ok().filter(|row| *row < inner.height)
    };
    brief
        .deployments
        .iter()
        .zip(app_lines)
        .filter_map(|(deployment, &line)| {
            let [name, url] = lines[line].spans.as_slice() else { return None };
            let x = inner.x + u16::try_from(name.width()).ok()?;
            Some(Link { x, y: inner.y + shown(line)?, text: url.content.to_string(), url: deployment.url.clone() })
        })
        .collect()
}

/// The description as the last frame drew it, and what it was drawn from: a diagram in it takes
/// too long to lay out again each frame.
#[derive(Debug)]
pub(crate) struct DescriptionLayout {
    text: String,
    me: Me,
    width: usize,
    theme: Theme,
    lines: Drawn<Vec<Line<'static>>>,
}

impl DescriptionLayout {
    /// `last` while it was drawn from the same text for the same me, width and theme and not cut short; else the text
    /// laid out again.
    fn kept_or_new(last: Option<Self>, text: &str, me: Me, width: usize, theme: Theme) -> Self {
        match last.filter(|last| last.text == text && last.me == me && last.width == width && last.theme == theme) {
            Some(last) if !last.lines.is_cut_short() => last,
            Some(last) => {
                let new = Self::new(text, me, width, theme);
                Self { lines: new.lines.again_after(last.lines.late), ..new }
            }
            None => Self::new(text, me, width, theme),
        }
    }

    fn new(text: &str, me: Me, width: usize, theme: Theme) -> Self {
        let lines = match text.trim() {
            "" => Drawn::from(vec![Line::from(Span::styled("no description", Style::default().fg(theme.faded)))]),
            body => body_lines(body, &me, width, theme),
        };
        Self { text: text.to_owned(), me, width, theme, lines }
    }
}

/// The cover's lines around the `description` already drawn, the line each thread row starts on,
/// and the line each review app sits on.
fn lines<'a>(
    brief: &Brief,
    coverage: Option<String>,
    description: &[Line<'a>],
    look: Look,
    today: DateTime<Utc>,
    width: usize,
) -> (Vec<Line<'a>>, Vec<usize>, Vec<usize>) {
    let Look { theme, people } = look;
    let mut lines = head(brief, look, today);
    lines.push(Line::default());
    lines.extend_from_slice(description);
    section(&mut lines, "checks", "", theme);
    lines.push(checks_line(brief, theme, width));
    lines.extend(coverage.map(|words| Line::from(Span::styled(words, Style::default().fg(theme.muted)))));
    if !brief.deployments.is_empty() {
        section(&mut lines, "review apps", "", theme);
    }
    let apps: Vec<usize> = (lines.len()..lines.len() + brief.deployments.len()).collect();
    lines.extend(brief.deployments.iter().map(|d| deployment_line(d, theme, width)));
    section(&mut lines, "review", "", theme);
    lines.extend(review_lines(brief, look, width));
    let mut targets = vec![];
    if let Some(threads) = &brief.threads {
        let open = if threads.is_empty() { "none open".to_owned() } else { format!("{} open", threads.len()) };
        section(&mut lines, "threads", &open, theme);
        let authors = || threads.iter().map(|thread| Person::from(&thread.author));
        for (i, thread) in threads.iter().enumerate() {
            targets.push(lines.len());
            let author = people.name_of(Person::from(&thread.author), authors());
            lines.extend(thread_lines(thread, &author, brief.selected == Some(i), theme, width));
        }
    } else {
        section(&mut lines, "threads", &format!("{} open", brief.unresolved), theme);
        lines.push(Line::from(Span::styled("open the MR to see its threads", Style::default().fg(theme.faded))));
    }
    (lines, targets, apps)
}

fn head<'a>(brief: &Brief, look: Look, today: DateTime<Utc>) -> Vec<Line<'a>> {
    let Look { theme, people } = look;
    let author = &brief.author;
    let muted = Style::default().fg(theme.muted);
    let age = short_age((today - brief.updated_at).to_std().unwrap_or_default());
    let mut spans = vec![
        Span::styled(
            people.name_of(Person::from(author), []),
            Style::default().fg(theme.user(&author.username)).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("  {} → {}", brief.source_branch, brief.target_branch), muted),
        Span::styled(format!("  {age}"), Style::default().fg(theme.faded)),
    ];
    if !brief.labels.is_empty() {
        spans.push(Span::styled(format!("  {}", brief.labels.iter().map(|l| format!("~{l}")).collect::<Vec<_>>().join(" ")), muted));
    }
    vec![Line::from(spans)]
}

/// A blank row, then the section's name in faded capitals and its count, quieter, beside it.
fn section(lines: &mut Vec<Line<'_>>, title: &str, detail: &str, theme: Theme) {
    lines.push(Line::default());
    let mut spans = vec![Span::styled(title.to_uppercase(), Style::default().fg(theme.faded).add_modifier(Modifier::BOLD))];
    if !detail.is_empty() {
        spans.push(Span::styled(format!("  {detail}"), Style::default().fg(theme.faded)));
    }
    lines.push(Line::from(spans));
}

/// A review app: its environment, then its address for the terminal to open.
fn deployment_line<'a>(deployment: &crate::forge::Deployment, theme: Theme, width: usize) -> Line<'a> {
    let name = format!("{DEPLOYED}{}  ", deployment.environment);
    let url = truncate(&deployment.url, width.saturating_sub(name.width()));
    Line::from(vec![Span::styled(name, Style::default().fg(theme.muted)), Span::styled(url, Style::default().fg(theme.link))])
}

fn checks_line<'a>(brief: &Brief, theme: Theme, width: usize) -> Line<'a> {
    let Some(status) = brief.checks.status else {
        return Line::from(Span::styled("no pipeline on this commit", Style::default().fg(theme.faded)));
    };
    let (glyph, colour) = pipeline_glyph(status, theme);
    let mut spans = vec![Span::styled(format!("{glyph} {}", status.word()), Style::default().fg(colour))];
    if !brief.checks.failed.is_empty() {
        let names = truncate(&brief.checks.failed.join(", "), width.saturating_sub(status.word().width() + 6));
        spans.push(Span::styled(format!(" · {names}"), Style::default().fg(theme.danger)));
    }
    Line::from(spans)
}

fn review_lines<'a>(brief: &Brief, look: Look, width: usize) -> Vec<Line<'a>> {
    let Look { theme, people } = look;
    let review = &brief.review;
    let count = review.approved_by.len();
    let approvals = approvals_in_words(count, review.approvals_left.unwrap_or(0), review.left_precision);
    let me = match (review.i_approved, review.i_review) {
        (true, _) => ("you approved", theme.success),
        (false, true) if review.finished => ("you did not approve", theme.faded),
        (false, true) => ("waits on your review", theme.warn),
        (false, false) => ("you are not a reviewer", theme.faded),
    };
    let first = Line::from(vec![
        Span::styled(
            approvals,
            Style::default().fg(if review.approvals_left == Some(0) && count > 0 { theme.success } else { theme.muted }),
        ),
        Span::styled("  ·  ", Style::default().fg(theme.faded)),
        Span::styled(me.0, Style::default().fg(me.1)),
    ]);
    let mut lines = vec![first];
    let same = |a: &User, b: &User| a.username == b.username;
    let is_reviewer = |user: &User| review.reviewers.iter().any(|(reviewer, _)| same(reviewer, user));
    let has_approved = |user: &User| review.approved_by.iter().any(|approver| same(approver, user));
    let other_approvers = review.approved_by.iter().filter(|user| !is_reviewer(user)).map(|user| (user, None));
    let (approved, others): (Vec<_>, Vec<_>) = review
        .reviewers
        .iter()
        .map(|(user, state)| (user, *state))
        .chain(other_approvers)
        .partition(|(user, state)| has_approved(user) || *state == Some(ReviewState::Approved));
    let everyone = || review.reviewers.iter().map(|(user, _)| user).chain(&review.approved_by).map(Person::from);
    let name = |user: &User| people.name_of(Person::from(user), everyone());
    let approved = approved.into_iter().map(|(user, _)| format!("{} ✓", name(user)));
    let others = others.into_iter().map(|(user, state)| match state {
        Some(ReviewState::RequestedChanges) => format!("{} ✗ changes asked", name(user)),
        Some(ReviewState::Reviewed | ReviewState::ReviewStarted) => format!("{} reviewed", name(user)),
        _ => name(user),
    });
    let people: Vec<String> = approved.chain(others).collect();
    if !people.is_empty() {
        lines.push(Line::from(Span::styled(truncate(&people.join("  ·  "), width), Style::default().fg(theme.muted))));
    }
    lines
}

/// The comment first, on the whole width; where it sits comes second, short and quiet.
fn thread_lines<'a>(thread: &super::app::ThreadRow, author: &str, selected: bool, theme: Theme, width: usize) -> [Line<'a>; 2] {
    let faded = Style::default().fg(theme.faded);
    let author =
        Span::styled(author.to_owned(), Style::default().fg(if selected { theme.accent } else { theme.user(&thread.author.username) }));
    let mut what: Line<'a> = [bar(selected, theme), author].into_iter().chain(level_spans(thread.level, theme)).collect();
    what.push_span(Span::styled(" · ", faded));
    what.push_span(Span::raw(truncate(&thread.first_words, width.saturating_sub(what.width()))));
    let replies = match thread.replies {
        0 => String::new(),
        1 => " · 1 reply".to_owned(),
        n => format!(" · {n} replies"),
    };
    let place = truncate(&format!("{}{replies}", thread.short_place), width.saturating_sub(2));
    let bar_style = Style::default().fg(theme.accent);
    let r#where = Line::from(vec![Span::styled(if selected { "▎ " } else { "  " }, bar_style), Span::styled(place, faded)]);
    [what, r#where]
}

fn bar<'a>(selected: bool, theme: Theme) -> Span<'a> {
    Span::styled(if selected { "▎ " } else { "  " }, Style::default().fg(theme.accent))
}

/// `text` cut from the left to `room` columns, so a path keeps its file name and line.
fn keep_end(text: &str, room: usize) -> String {
    if text.width() <= room {
        return text.to_owned();
    }
    let mut kept = String::new();
    let mut used = 1;
    for c in text.chars().rev() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > room {
            break;
        }
        kept.insert(0, c);
        used += w;
    }
    format!("…{kept}")
}

/// Rows the wrapped text takes, close enough to stop the scroll at the last page.
pub(super) fn wrapped_rows(lines: &[Line<'_>], width: u16) -> usize {
    let width = usize::from(width.max(1));
    lines.iter().map(|l| l.width().max(1).div_ceil(width)).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::prose::Late;

    const DESCRIPTION: &str = "Ships the widgets.";

    /// The description laid out by an earlier frame, its rows standing in as `stale`.
    fn stale(late: Late) -> DescriptionLayout {
        let lines = Drawn { rows: vec![Line::from("stale")], late };
        DescriptionLayout { text: DESCRIPTION.to_owned(), me: Me::default(), width: 40, theme: Theme::default(), lines }
    }

    fn first_line(layout: &DescriptionLayout) -> String {
        layout.lines.rows[0].to_string()
    }

    #[test]
    fn a_description_laid_out_whole_is_kept_for_the_next_frame() {
        let layout = DescriptionLayout::kept_or_new(Some(stale(Late::default())), DESCRIPTION, Me::default(), 40, Theme::default());
        assert_eq!(first_line(&layout), "stale");
    }

    #[test]
    fn a_description_cut_short_is_laid_out_again_on_the_next_frame() {
        let layout = DescriptionLayout::kept_or_new(Some(stale(Late::new(1))), DESCRIPTION, Me::default(), 40, Theme::default());
        assert_eq!(first_line(&layout), DESCRIPTION);
    }

    #[test]
    fn a_long_place_keeps_its_end() {
        assert_eq!(keep_end("src/a.rs:3", 20), "src/a.rs:3");
        assert_eq!(keep_end("apps/backend/src/sync/users.ts:10", 17), "…sync/users.ts:10");
    }
}

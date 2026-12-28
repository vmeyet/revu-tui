//! The review pane: rows from `Review::rows()` turned into styled lines, only for the visible window.
mod anchors;
mod coverage;
mod header;
mod line;
mod rows;
mod select;
mod side_by_side;
#[cfg(test)]
mod test_support;
mod wrap;

use super::app::{App, Focus, Legend, Open, STICKY_MIN_HEIGHT, StickyRows, scroll_after_jump, settle_with_sticky, sticky_rows};
use super::prose::Deadline;
use super::theme::Theme;
use super::thread_view;
use super::ui::{draw_empty, settle_scroll};
use crate::review::{Review, Row};
use anchors::{Anchors, focused_range};
use coverage::CoverageBars;
pub(super) use header::pipeline_glyph;
use header::{
    commit_header, deployment_link, header_lines, local_header, local_zen_header, mr_ref, nothing_ahead, pipeline_link, title_link,
    zen_header,
};
use line::number;
pub(super) use line::{coloured, paint, with_markers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding, Paragraph};
pub(super) use rows::label_span;
use rows::row_line;
use select::text_rows;
use side_by_side::{SIDE_BY_SIDE_MIN_W, side_by_side_lines};
use std::collections::VecDeque;
use unicode_width::UnicodeWidthStr;
use vtui::pane;
use vtui::text::{truncate, truncate_middle};
use wrap::wrap_marked_row;

const GUTTER_W: usize = 4;
/// The glyph and count column before the line numbers.
const ANCHOR_W: usize = 2;
const TAB: &str = "→   ";
/// What sets a thread's rows off from the code, ending in the sign's column.
const THREAD_RULE: &str = "│ ";
/// The description of one commit takes at most one row in this many of the pane: the diff keeps the others.
const COMMIT_SHARE: u16 = 3;

/// The line numbers before the sign: both sides, the one side a line is read on when the window is narrow, or none
/// in the compact layout, which leaves the sign alone, after the coverage bar in a file a report names.
#[derive(Clone, Copy)]
pub(super) enum Gutter {
    Both,
    One,
    Sign,
    Bar,
}

impl Gutter {
    /// The new number alone when there is one column, the old one on a line the new side does not have.
    fn numbers(self, old: Option<u32>, new: Option<u32>) -> String {
        match self {
            Self::Both => format!("{} {} ", number(old), number(new)),
            Self::One => format!("{} ", number(new.or(old))),
            Self::Sign => String::new(),
            Self::Bar => " ".to_owned(),
        }
    }

    fn width(self) -> usize {
        match self {
            Self::Both => 2 * (GUTTER_W + 1),
            Self::One => GUTTER_W + 1,
            Self::Sign => 0,
            Self::Bar => 1,
        }
    }

    /// The gutter of the lines of a file: with no number to follow, the coverage bar needs a column of its own.
    fn for_file(self, has_coverage: bool) -> Self {
        match self {
            Self::Sign if has_coverage => Self::Bar,
            other => other,
        }
    }

    /// A file's path cut to `room`: from its end, or from its middle in the compact layout, where a cut end would
    /// take the file's name.
    fn path(self, path: &str, room: usize) -> String {
        match self {
            Self::Both | Self::One => truncate(path, room),
            Self::Sign | Self::Bar => truncate_middle(path, room),
        }
    }

    /// The cursor's line at the right of the pane's title, where no row shows its number.
    fn cursor_title(self, line: Option<u32>, theme: Theme) -> Option<Line<'static>> {
        let number = line.filter(|_| matches!(self, Self::Sign))?;
        Some(Line::from(Span::styled(format!(" L{number} "), Style::default().fg(theme.muted))).right_aligned())
    }

    /// Continuation rows start under the text: past the cursor bar, the anchor column, the numbers and the sign.
    fn wrap_indent(self) -> usize {
        1 + ANCHOR_W + self.width() + 1
    }

    /// The columns a thread's rows have in a diff `width` wide: from where the code starts to one short of the edge.
    fn thread_width(self, width: usize) -> usize {
        width.saturating_sub(self.wrap_indent() + 1)
    }

    /// The columns of `body` a compose box takes under a thread: its frame around the columns of the thread's rows.
    fn thread_box(self, body: Rect) -> Rect {
        let frame = 1;
        let width = self.thread_width(usize::from(body.width)) + 2 * frame;
        Rect { x: body.x + (self.wrap_indent() - frame) as u16, width: width as u16, ..body }
    }
}

pub(crate) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect, gutter: Gutter) {
    let theme = app.theme;
    let title = match &app.open {
        Some(open) if open.key.is_local() => truncate(&open.review.mr.title, area.width.saturating_sub(4) as usize),
        Some(open) => {
            let shown = match &open.one_commit {
                Some(one) => format!("commit {}", one.commit.sha.short()),
                None => truncate(&open.review.mr.title, area.width.saturating_sub(30) as usize),
            };
            format!("{} · {shown}", mr_ref(&open.review, app.hosts.kind_of(&open.key)))
        }
        None => "Review".to_owned(),
    };
    let zen = app.layout.zen;
    let block =
        if zen { Block::default().padding(Padding::horizontal(1)) } else { pane::framed(&theme, &title, app.focus == Focus::Review) };
    let block = match gutter.cursor_title(app.cursor_line(), theme) {
        Some(line) => block.title_top(line),
        None => block,
    };
    if let Some(open) = app.open.as_ref().filter(|o| !zen && !o.key.is_local()) {
        app.drawn.links.push(title_link(&open.review, app.hosts.kind_of(&open.key), area));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    if app.open.is_none() {
        let lines: &[&str] = match app.opening {
            Some(_) => &[app.spinner(), "", "fetching the merge request"],
            None => &["open a merge request", "to read its diff here"],
        };
        return draw_empty(f, theme, inner, lines);
    }
    let today = app.today;
    let wrap = app.layout.wraps();
    let short = app.layout.is_short();
    let sought = app.search.as_ref().map(|s| s.query.clone()).filter(|q| !q.is_empty());
    app.fit_diff(inner.width as usize >= SIDE_BY_SIDE_MIN_W);
    let compose_row = app.compose_row();
    let compose_legend = app.input_legend();
    let composes_at_foot = app.composes_outside_the_diff() && app.areas.side.is_empty();
    let people = app.people;
    let shows_coverage = app.shows_coverage;
    let Some(open) = app.open.as_mut() else { return };
    let local = open.key.is_local();
    let coverage = open.coverage.shown(shows_coverage);
    let header = match &open.one_commit {
        Some(one) if zen || !short => {
            commit_header(open, one, theme, today, inner.width as usize, usize::from(inner.height / COMMIT_SHARE))
        }
        _ if zen && local => vec![local_zen_header(open, theme, inner.width as usize), Line::default()],
        _ if zen => vec![zen_header(open, coverage, &app.hosts.reference(&open.key), people, theme, inner.width as usize), Line::default()],
        _ if short => vec![],
        _ if local => local_header(open, theme, today, inner.width as usize),
        _ => header_lines(open, coverage, app.hosts.kind_of(&open.key), people, theme, today, inner.width as usize),
    };
    app.drawn.diff_header = header.len() as u16;
    let body = Rect { y: inner.y + header.len() as u16, height: inner.height.saturating_sub(header.len() as u16), ..inner };
    let pipeline = if zen { None } else { pipeline_link(&open.review, &header, inner) };
    let deployment = if zen { None } else { deployment_link(open, &header, inner) };
    f.render_widget(Paragraph::new(header), inner);
    app.drawn.links.extend(pipeline.into_iter().chain(deployment));
    if open.prose.is_some() {
        return super::prose_view::draw(f, app, body);
    }
    if local && open.review.files.is_empty() {
        return draw_empty(f, theme, body, &[&nothing_ahead(&open.review.mr)]);
    }
    let body = if composes_at_foot { above_compose(f, theme, &compose_legend, &app.buffer, body) } else { body };
    let compose_box = gutter.thread_box(body);
    let compose = compose_row.map(|row| (row, usize::from(thread_view::box_height(&app.buffer, compose_box))));
    let look = thread_view::Look {
        theme,
        today,
        me: app.me.on(&open.key),
        ascii: app.ascii,
        people: app.people,
        width: gutter.thread_width(usize::from(body.width)),
        link_base: open.link_base.as_ref(),
        deadline: Deadline::from_now(),
    };
    if open.review.reads_threads_in_diff() {
        app.thread_rows.fit(open, look);
    }
    let thread_rows = &mut app.thread_rows;
    let on_row = open.row_view();
    let stretch = focused_range(&open.review, on_row.as_ref().or_else(|| app.kept.pane_view(open)));
    let bars = open.coverage.shown(shows_coverage).map(|coverage| CoverageBars { coverage, ascii: app.ascii });
    let anchors = Anchors { markers: app.kept.markers(open), stretch, coverage: bars };
    let gutter_of = |open: &Open, row: &Row| {
        let path = row.file().map(|file| &open.review.files[file].new_path);
        gutter.for_file(bars.zip(path).is_some_and(|(bars, path)| bars.coverage.names_file(path)))
    };
    let height = body.height as usize;
    let width = body.width as usize;
    let mut row_lines = |open: &Open, i: usize| -> Vec<Line<'static>> {
        let row = &open.rows[i];
        let marked = i == open.selected || open.is_selected(i);
        if let (Row::Thread { stop, .. }, Some(place)) = (row, open.review.place_of(row)) {
            let rows = thread_rows.stops(&open.review, &place, look).get(*stop);
            return thread_lines(rows.map_or(&[], Vec::as_slice), marked, gutter, theme);
        }
        let overflow = if wrap { Overflow::Wrap(width) } else { Overflow::Cut(width) };
        if open.review.shows_side_by_side()
            && let Some(lines) = side_by_side_lines(&open.review, &anchors, row, marked, overflow, theme)
        {
            return lines;
        }
        let gutter = gutter_of(open, row);
        let text_row = matches!(row, Row::Line { .. } | Row::Pair { .. } | Row::Context { .. });
        let found = |line: Line<'static>| match &sought {
            Some(query) if text_row => {
                super::app::mark_search(&line, query, gutter.wrap_indent(), Style::default().add_modifier(Modifier::REVERSED))
            }
            _ => line,
        };
        if wrap && text_row {
            wrap_marked_row(row_line(&open.review, &anchors, row, marked, gutter, overflow, theme), width, gutter.wrap_indent(), found)
        } else {
            vec![found(row_line(&open.review, &anchors, row, marked, gutter, Overflow::Cut(width), theme))]
        }
    };
    let mut render = |open: &Open, i: usize| -> Vec<Line<'static>> {
        let room = compose.filter(|(row, _)| *row == i).map_or(0, |(_, rows)| rows);
        row_lines(open, i).into_iter().chain(std::iter::repeat_n(Line::default(), room)).collect()
    };
    let room_for_sticky = height >= STICKY_MIN_HEIGHT;
    let sticky_from = |open: &Open, scroll: usize| {
        if room_for_sticky { sticky_rows(&open.rows, scroll, open.selected) } else { StickyRows::default() }
    };
    let jumped = std::mem::take(&mut open.jumped);
    let last_to_show = if jumped { open.thread_end(open.selected).min(open.selected + height) } else { open.selected };
    open.scroll = if jumped {
        let room_from = |scroll: usize| height.saturating_sub(sticky_from(open, scroll).count());
        scroll_after_jump(open, last_to_show, room_from, |i| render(open, i).len())
    } else if room_for_sticky {
        settle_with_sticky(&open.rows, open.scroll, open.selected, height).0
    } else {
        settle_scroll(open.scroll, open.selected, height)
    };
    let mut drawn: VecDeque<Vec<Line<'_>>> = (open.scroll..=last_to_show).map(|i| render(open, i)).collect();
    let mut drawn_height: usize = drawn.iter().map(Vec::len).sum();
    while open.scroll < open.selected && drawn_height > height.saturating_sub(sticky_from(open, open.scroll).count()) {
        drawn_height -= drawn.pop_front().map_or(0, |row| row.len());
        open.scroll += 1;
    }
    let sticky = sticky_from(open, open.scroll);
    open.sticky_file = sticky.file;
    let mut lines: Vec<Line<'_>> = [sticky.file, sticky.hunk]
        .into_iter()
        .flatten()
        .map(|i| sticky_line(&open.review, &anchors, &open.rows[i], gutter, width, theme))
        .collect();
    let mut selectable = vec![];
    let mut compose_area = None;
    for i in open.scroll..open.rows.len() {
        if lines.len() >= height {
            break;
        }
        let top = body.y + lines.len() as u16;
        selectable.extend(text_rows(&open.review, &open.rows[i], i, Rect { y: top, ..body }, gutter_of(open, &open.rows[i]), wrap));
        lines.extend(drawn.pop_front().unwrap_or_else(|| render(open, i)));
        if let Some((_, rows)) = compose.filter(|(row, _)| *row == i) {
            let top = body.y + lines.len().saturating_sub(rows) as u16;
            compose_area = Some(Rect { y: top, height: rows as u16, ..compose_box }.intersection(body));
        }
    }
    lines.truncate(height);
    selectable.retain(|row| row.at.y < body.bottom());
    f.render_widget(Paragraph::new(lines), body);
    if let Some(area) = compose_area.filter(|area| !area.is_empty()) {
        thread_view::draw_compose(f, theme, &compose_legend, &app.buffer, area);
    }
    app.drawn.text_rows.extend(selectable);
}

/// The diff's `body` over the compose box, drawn at its foot while what is written has no row on screen to hang
/// under and no pane shows the box.
fn above_compose(f: &mut Frame<'_>, theme: Theme, legend: &Legend, text: &vtui::field::Field, body: Rect) -> Rect {
    let rows = thread_view::box_height(text, body);
    let [body, compose] = Layout::vertical([Constraint::Min(0), Constraint::Length(rows)]).areas(body);
    thread_view::draw_compose(f, theme, legend, text, compose);
    body
}

/// One cursor stop of a conversation under its line: its rows behind a rule, starting where the code does.
fn thread_lines(rows: &[Line<'static>], marked: bool, gutter: Gutter, theme: Theme) -> Vec<Line<'static>> {
    let bar = Span::styled(if marked { "▎" } else { " " }, Style::default().fg(theme.accent));
    let before_rule = gutter.wrap_indent() - 1 - THREAD_RULE.width();
    let rule = Span::styled(format!("{}{THREAD_RULE}", " ".repeat(before_rule)), Style::default().fg(theme.border));
    rows.iter().map(|row| Line::from([vec![bar.clone(), rule.clone()], row.spans.clone()].concat())).collect()
}

/// A sticky header row: drawn like the row itself, on the surface colour so it
/// reads as a bar the diff scrolls under.
fn sticky_line<'a>(review: &Review, anchors: &Anchors<'_>, row: &Row, gutter: Gutter, width: usize, theme: Theme) -> Line<'a> {
    let line = row_line(review, anchors, row, false, gutter, Overflow::Cut(width), theme);
    let used: usize = line.spans.iter().map(Span::width).sum();
    let mut spans = line.spans;
    spans.push(Span::raw(" ".repeat(width.saturating_sub(used))));
    Line::from(spans.into_iter().map(|s| s.patch_style(Style::default().bg(theme.surface))).collect::<Vec<_>>())
}

/// The width a line is drawn at before `w` cuts it into screen rows; wide enough for any real line.
const UNCUT: usize = 4_096;

/// What a line wider than the pane does: cut at `width` with `…`, or drawn whole for `wrap_row` to wrap at `width`.
#[derive(Clone, Copy)]
enum Overflow {
    Cut(usize),
    Wrap(usize),
}

//! All tracks: one card per track, a coloured block per step with its MR under it, then the steps that wait on the reader.
use super::app::{App, Areas, List, ListRow, StepMark, TrackRow};
use super::marks::{self, Marks};
use super::queue_view::{author_of, bar, settle};
use super::theme::Theme;
use super::ui::{draw_empty, fade, short_age};
use crate::forge::QueueMr;
use crate::track::{Track, Waiting};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;
use vtui::pane;
use vtui::text::{truncate, truncate_line};

/// From this many columns the blocks sit beside the name of their track; under it they take lines of their own.
const WIDE: usize = 90;
/// From this many columns a waiting step also says its size and its author.
const VERY_WIDE: usize = 130;
/// The least columns of a block; a longer MR number widens the blocks of its track.
const BLOCK_W: usize = 3;
/// `12 steps` and `12 on you`, right of the blocks.
const TAIL_W: usize = 12;
const MOVE_W: usize = 15;
/// The widest title of a waiting step, so its track stays near.
const TITLE_MAX: usize = 56;

type Spans = Vec<Span<'static>>;

/// The lines of one row, under those that only space it or head its section.
struct Drawn {
    lead: Vec<Line<'static>>,
    lines: Vec<Line<'static>>,
}

pub(super) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let theme = app.theme;
    app.areas = Areas { tracks: area, ..Areas::default() };
    let rows = app.tracks.rows();
    let waiting: Vec<&Waiting<'_>> = rows.iter().filter_map(as_waiting).collect();
    let title = truncate(&title(app, waiting.len()), usize::from(area.width.saturating_sub(4)));
    let block = pane::framed(&theme, &title, true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if rows.is_empty() {
        draw_empty(f, theme, inner, &[nothing_shown(app)]);
        return;
    }
    let (width, height) = (usize::from(inner.width), usize::from(inner.height));
    let first_waiting = rows.len() - waiting.len();
    let columns = Columns::for_rows(&waiting, width);
    let selected = app.tracks.selected_in(&rows);
    let heights: Vec<usize> = rows.iter().enumerate().map(|(at, row)| height_of(row, at == first_waiting, width)).collect();
    let scroll = settle(app.tracks.scroll, selected, &heights, height);
    let mut lines: Vec<Line<'static>> = vec![];
    let mut list_rows = vec![];
    for (index, row) in rows.iter().enumerate().skip(scroll) {
        if lines.len() >= height {
            break;
        }
        let drawn = match row {
            TrackRow::Track(track) => Drawn { lead: vec![Line::default()], lines: card(app, track, index == selected, width) },
            TrackRow::Waiting(waiting) => {
                let heads = index == first_waiting;
                let lead = if heads { vec![Line::default(), rule(theme, rows.len() - first_waiting, width)] } else { vec![] };
                Drawn { lead, lines: vec![waiting_line(app, waiting, &columns, index == selected, width)] }
            }
        };
        let top = lines.len() + drawn.lead.len();
        if top < height {
            let shown = drawn.lines.len().min(height - top) as u16;
            list_rows.push(ListRow { area: Rect { y: inner.y + top as u16, height: shown, ..inner }, list: List::Tracks, index });
        }
        lines.extend(drawn.lead);
        lines.extend(drawn.lines);
    }
    lines.truncate(height);
    f.render_widget(Paragraph::new(lines), inner);
    app.tracks.scroll = scroll;
    app.drawn.list_rows.extend(list_rows);
    if app.modal() {
        fade(f, area, theme, theme.faded);
    }
}

fn as_waiting<'a>(row: &'a TrackRow<'a>) -> Option<&'a Waiting<'a>> {
    match row {
        TrackRow::Track(_) => None,
        TrackRow::Waiting(waiting) => Some(waiting),
    }
}

fn title(app: &App, waiting: usize) -> String {
    let scope = app.scope().map_or_else(|| "all".to_owned(), |project| project.to_string());
    let on_me = if waiting > 0 { format!(" · {waiting} on you") } else { String::new() };
    let stale = if app.queue_failed && app.sections.is_some() { " · not refreshed" } else { "" };
    format!("Tracks · {scope}{on_me}{stale}")
}

fn nothing_shown(app: &App) -> &'static str {
    match app.sections {
        None if app.queue_failed => "the queue did not load · r to retry",
        None => "reading the queue…",
        Some(_) => "no track yet · two MRs stacked on each other make one",
    }
}

fn height_of(row: &TrackRow<'_>, first_waiting: bool, width: usize) -> usize {
    match row {
        TrackRow::Track(_) if width >= WIDE => 3,
        TrackRow::Track(_) => 4,
        TrackRow::Waiting(_) if first_waiting => 3,
        TrackRow::Waiting(_) => 1,
    }
}

/// `── WAITS ON YOU · 3 ─────────`.
fn rule(theme: Theme, count: usize, width: usize) -> Line<'static> {
    let faded = Style::default().fg(theme.faded);
    let label = format!("WAITS ON YOU · {count}");
    let tail = "─".repeat(width.saturating_sub("  ── ".width() + label.width() + 1));
    Line::from(vec![
        Span::styled("  ── ", faded),
        Span::styled(label, Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {tail}"), faded),
    ])
}

/// The name and what is known of the track, its blocks over their MRs, how many steps it has and how many are on me.
fn card(app: &App, track: &Track, selected: bool, width: usize) -> Vec<Line<'static>> {
    let theme = app.theme;
    let bar = bar(theme, selected);
    let name = vec![bar.clone(), Span::styled(track.name.clone(), name_style(selected))];
    let count = vec![Span::styled(steps_count(track), Style::default().fg(theme.muted))];
    let on_me = on_me(theme, track);
    if width < WIDE {
        let [top, under] = blocks(theme, track, width.saturating_sub(bar.width() + TAIL_W));
        return vec![
            spread(name, count, width),
            spread([vec![bar.clone()], top].concat(), on_me, width),
            Line::from([vec![bar], under].concat()),
        ];
    }
    let blocks_w = (width / 3).clamp(40, 60);
    let [top, under] = blocks(theme, track, blocks_w).map(Line::from);
    let beside = |blocks: Line<'static>, tail: Spans| spread(blocks.spans, tail, blocks_w + TAIL_W).spans;
    let facts = vec![bar, Span::styled(facts(app, track), Style::default().fg(theme.muted))];
    vec![spread(name, beside(top, count), width), spread(facts, beside(under, on_me), width)]
}

fn name_style(selected: bool) -> Style {
    if selected { Style::default().add_modifier(Modifier::BOLD) } else { Style::default() }
}

fn steps_count(track: &Track) -> String {
    format!("{} step{}", track.steps.len(), if track.steps.len() == 1 { "" } else { "s" })
}

fn on_me(theme: Theme, track: &Track) -> Spans {
    match track.waits_on_me().count() {
        0 => vec![],
        count => vec![Span::styled(format!("{count} on you"), Style::default().fg(theme.warn).add_modifier(Modifier::BOLD))],
    }
}

/// `acme/widgets · nina · 2h`: the project on a list of every project, who writes the MRs, when one last changed.
fn facts(app: &App, track: &Track) -> String {
    let mrs = || track.steps.iter().flat_map(|step| &step.mrs);
    let project = app.scope().is_none().then(|| track.project.to_string());
    let author = mrs().next().map(|mr| author_of(app, mr));
    let changed = mrs().max_by_key(|mr| mr.updated_at).map(|mr| age(app, mr));
    [project, author, changed].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// One block per step in the colour of who moves it, and its number under it, in `room` columns; the steps that do
/// not fit are counted.
fn blocks(theme: Theme, track: &Track, room: usize) -> [Spans; 2] {
    let numbers: Vec<String> = track.steps.iter().take(room / (BLOCK_W + 1)).map(|step| step.id.to_string()).collect();
    let block_w = numbers.iter().map(|number| number.width()).max().unwrap_or_default().max(BLOCK_W);
    let more = |shown: usize| format!("… {} more", track.steps.len() - shown);
    let shown = match room / (block_w + 1) {
        fit if fit >= track.steps.len() => track.steps.len(),
        _ => room.saturating_sub(more(0).width()) / (block_w + 1),
    };
    let steps = track.steps.iter().zip(numbers).take(shown).map(|(step, number)| {
        let mark = marks::step(StepMark::from_step(step));
        let style = mark.style(&theme);
        (Span::styled(mark.symbol.repeat(block_w), style), Span::styled(format!("{number:^block_w$}"), style))
    });
    let (mut top, under): (Spans, Spans) = steps.flat_map(|(block, number)| [(block, number), (Span::raw(" "), Span::raw(" "))]).unzip();
    if shown < track.steps.len() {
        top.push(Span::styled(more(shown), Style::default().fg(theme.faded)));
    }
    [top, under]
}

/// How wide each part of a waiting step is, one width for them all so they line up.
struct Columns {
    number: usize,
    title: usize,
    /// The name of the track and what the step frees, left out where they would leave the title no room.
    track: Option<usize>,
    frees: usize,
    meta: usize,
}

impl Columns {
    fn for_rows(waiting: &[&Waiting<'_>], width: usize) -> Self {
        let number = waiting.iter().map(|waiting| waiting.step.id.to_string().width()).max().unwrap_or_default() + 1;
        let (track, frees, meta) = match width {
            VERY_WIDE.. => (Some(30), 10, 34),
            WIDE.. => (Some(20), 10, 8),
            _ => (None, 0, 8),
        };
        let used = 2 + MOVE_W + number + track.unwrap_or_default() + frees + meta;
        Self { number, title: width.saturating_sub(used).min(TITLE_MAX), track, frees, meta }
    }
}

/// `review  !412 Download link   Bulk export  frees 2      +182 −31 · omar · 2d ✗`.
fn waiting_line(app: &App, waiting: &Waiting<'_>, columns: &Columns, selected: bool, width: usize) -> Line<'static> {
    let theme = app.theme;
    let Waiting { track, step, act, turn } = waiting;
    let faded = Style::default().fg(theme.faded);
    let act_style = marks::step(StepMark::Me).style(&theme).add_modifier(Modifier::BOLD);
    let mut left = vec![
        bar(theme, selected),
        Span::styled(column(act.words(), MOVE_W), act_style),
        Span::styled(column(&step.id.to_string(), columns.number), Style::default().fg(theme.muted)),
        Span::styled(column(&step.name, columns.title), name_style(selected)),
    ];
    if let Some(track_w) = columns.track {
        left.push(Span::styled(column(&track.name, track_w), Style::default().fg(theme.muted)));
        left.push(Span::styled(column(&frees(step.frees.len()), columns.frees), faded));
    }
    let Some(mr) = step.mrs.iter().find(|mr| mr.key() == turn.mr) else { return Line::from(left) };
    let marks = Marks::for_row(app, mr);
    let badge = marks.badge.or(marks.approval).map_or_else(|| Span::raw(" "), |glyph| glyph.span(app));
    let meta = truncate(&meta(app, mr, width), columns.meta.saturating_sub(3));
    spread(left, vec![Span::styled(format!("{meta} "), faded), badge], width)
}

fn frees(steps: usize) -> String {
    if steps == 0 { String::new() } else { format!("frees {steps}") }
}

fn meta(app: &App, mr: &QueueMr, width: usize) -> String {
    if width < VERY_WIDE {
        return age(app, mr);
    }
    let size = mr.size.map(|size| format!("+{} −{}", size.additions, size.deletions));
    [size, Some(author_of(app, mr)), Some(age(app, mr))].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn age(app: &App, mr: &QueueMr) -> String {
    short_age((app.today - mr.updated_at).to_std().unwrap_or_default())
}

/// `text` cut and filled to `width` columns, the last one a space.
fn column(text: &str, width: usize) -> String {
    let text = truncate(text, width.saturating_sub(1));
    let gap = " ".repeat(width.saturating_sub(text.width()));
    format!("{text}{gap}")
}

/// `left`, cut where it would touch `right`, then `right` flush with the edge of `width`.
fn spread(left: Spans, right: Spans, width: usize) -> Line<'static> {
    let right_w: usize = right.iter().map(Span::width).sum();
    let gap = usize::from(right_w > 0);
    let left = truncate_line(&Line::from(left), width.saturating_sub(right_w + gap));
    let fill = width.saturating_sub(left.width() + right_w);
    Line::from([left.spans, vec![Span::raw(" ".repeat(fill))], right].concat())
}

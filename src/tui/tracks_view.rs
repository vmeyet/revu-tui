//! All tracks: one card per track, a coloured block per step with its MR under it, then the steps that wait on the reader and the ones
//! that can start.
use super::app::{App, List, ListRow, StepMark, TrackRow};
use super::marks::{self, Marks};
use super::queue_view::{BAR_W, author_of, bar, scope_name, settle, slot, stale_mark, tail_w, title_style};
use super::theme::Theme;
use super::ui::{draw_empty, short_age};
use crate::forge::QueueMr;
use crate::track::{Role, Stage, Startable, Step, Track, Waiting};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;
use vtui::pane;
use vtui::text::{truncate, truncate_line};

/// From this many columns the blocks sit beside the name of their track; under it they take lines of their own.
pub(super) const WIDE: usize = 90;
/// From this many columns a waiting step also says its size and its author.
const VERY_WIDE: usize = 130;
/// The least columns of a block; a longer MR number widens the blocks of its track.
const BLOCK_W: usize = 3;
/// `12 of 16 merged` and `12 on you`, right of the blocks.
const TAIL_W: usize = 16;
const MOVE_W: usize = 15;
/// More steps before a track than this say nothing more to the eye.
const MOST_BEFORE: usize = 4;
/// The widest title of a waiting step, so its track stays near.
const TITLE_MAX: usize = 56;

pub(super) type Spans = Vec<Span<'static>>;

/// The lines of one row, under those that only space it or head its section.
pub(super) struct Drawn {
    pub(super) lead: Vec<Line<'static>>,
    pub(super) lines: Vec<Line<'static>>,
}

pub(super) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let theme = app.theme;
    app.areas.tracks = area;
    let rows = app.tracks.rows();
    let sections = Sections::of_rows(&rows);
    let title = truncate(&title(app, &sections), usize::from(area.width.saturating_sub(4)));
    let block = pane::framed(&theme, &title, true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if rows.is_empty() {
        draw_empty(f, theme, inner, &[nothing_shown(app)]);
        return;
    }
    let (width, height) = (usize::from(inner.width), usize::from(inner.height));
    let columns = Columns::for_rows(&rows, width);
    let selected = app.tracks.selected_in(&rows);
    let heights: Vec<usize> = rows.iter().enumerate().map(|(at, row)| height_of(row, sections.at(at).is_some(), width)).collect();
    let scroll = settle(app.tracks.scroll, selected, &heights, height);
    let mut lines: Vec<Line<'static>> = vec![];
    let mut list_rows = vec![];
    for (index, row) in rows.iter().enumerate().skip(scroll) {
        if lines.len() >= height {
            break;
        }
        let selected = index == selected;
        let lead = sections
            .at(index)
            .map(|label| vec![Line::default(), indented(rule(theme, &label, width.saturating_sub(BAR_W)))])
            .unwrap_or_default();
        let drawn = match row {
            TrackRow::Track(track) => Drawn { lead: vec![Line::default()], lines: card(app, track, selected, width) },
            TrackRow::Waiting(waiting) => Drawn { lead, lines: vec![waiting_line(app, waiting, &columns, selected, width)] },
            TrackRow::Startable(startable) => Drawn { lead, lines: vec![startable_line(theme, startable, &columns, selected)] },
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
}

/// How many rows each part of the page holds, in the order it shows them.
struct Sections {
    tracks: usize,
    waiting: usize,
    startable: usize,
}

impl Sections {
    fn of_rows(rows: &[TrackRow<'_>]) -> Self {
        let waiting = rows.iter().filter(|row| matches!(row, TrackRow::Waiting(_))).count();
        let startable = rows.iter().filter(|row| matches!(row, TrackRow::Startable(_))).count();
        Self { tracks: rows.len() - waiting - startable, waiting, startable }
    }

    /// The heading over the row at `index`, when it opens a list of steps.
    fn at(&self, index: usize) -> Option<String> {
        if self.waiting > 0 && index == self.tracks {
            return Some(format!("WAITS ON YOU · {}", self.waiting));
        }
        (self.startable > 0 && index == self.tracks + self.waiting).then(|| format!("CAN START · {}", self.startable))
    }
}

fn title(app: &App, sections: &Sections) -> String {
    let scope = scope_name(app);
    let on_me = if sections.waiting > 0 { format!(" · {} on you", sections.waiting) } else { String::new() };
    let can_start = if sections.startable > 0 { format!(" · {} can start", sections.startable) } else { String::new() };
    let stale = stale_mark(app);
    format!("Tracks · {scope}{on_me}{can_start}{stale}")
}

fn nothing_shown(app: &App) -> &'static str {
    match app.sections {
        None if app.queue_failed => "the queue did not load · r to retry",
        None => "reading the queue…",
        Some(_) => "no track yet · a plan with steps, or two stacked MRs, make one",
    }
}

fn height_of(row: &TrackRow<'_>, has_heading: bool, width: usize) -> usize {
    match row {
        TrackRow::Track(_) if width >= WIDE => 3,
        TrackRow::Track(_) => 4,
        TrackRow::Waiting(_) | TrackRow::Startable(_) if has_heading => 3,
        TrackRow::Waiting(_) | TrackRow::Startable(_) => 1,
    }
}

/// `── WAITS ON YOU · 3 ─────────`.
pub(super) fn rule(theme: Theme, label: &str, width: usize) -> Spans {
    let faded = Style::default().fg(theme.faded);
    let tail = "─".repeat(width.saturating_sub("── ".width() + label.width() + 1));
    vec![
        Span::styled("── ", faded),
        Span::styled(label.to_owned(), Style::default().fg(theme.muted).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {tail}"), faded),
    ]
}

/// `spans` where a row starts its text, past the cursor bar.
pub(super) fn indented(spans: Spans) -> Line<'static> {
    Line::from([vec![Span::raw(" ".repeat(BAR_W))], spans].concat())
}

/// The name and the goal of the track, else what is known of it, its blocks over their ids, how far it went and what
/// is left to me.
fn card(app: &App, track: &Track, selected: bool, width: usize) -> Vec<Line<'static>> {
    let theme = app.theme;
    let bar = bar(theme, selected);
    let name = vec![bar.clone(), Span::styled(track.name.clone(), title_style(selected))];
    let count = vec![Span::styled(track.progress(), Style::default().fg(theme.muted))];
    let to_do = to_do(theme, track);
    if width < WIDE {
        let [squares, ids] = blocks(theme, track, width.saturating_sub(bar.width() + TAIL_W));
        return vec![
            spread(name, count, width),
            spread([vec![bar.clone()], squares].concat(), to_do, width),
            Line::from([vec![bar], ids].concat()),
        ];
    }
    let blocks_w = (width / 3).clamp(40, 60);
    let [squares, ids] = blocks(theme, track, blocks_w).map(Line::from);
    let beside = |blocks: Line<'static>, tail: Spans| spread(blocks.spans, tail, blocks_w + TAIL_W).spans;
    let facts = vec![bar, Span::styled(about(app, track), Style::default().fg(theme.muted))];
    vec![spread(name, beside(squares, count), width), spread(facts, beside(ids, to_do), width)]
}

/// How many steps wait on me, else how many can start.
fn to_do(theme: Theme, track: &Track) -> Spans {
    let can_start = track.steps.iter().filter(|step| step.stage == Stage::CanStart).count();
    match (track.waits_on_me().count(), can_start) {
        (0, 0) => vec![],
        (0, count) => vec![Span::styled(format!("{count} can start"), Style::default().fg(theme.link))],
        (count, _) => vec![Span::styled(format!("{count} on you"), Style::default().fg(theme.warn).add_modifier(Modifier::BOLD))],
    }
}

/// The first line of the plan's goal, else the facts of its MRs.
pub(super) fn about(app: &App, track: &Track) -> String {
    let goal = track.plan.as_ref().and_then(|plan| plan.goal.lines().next());
    goal.map_or_else(|| facts(app, track), str::to_owned)
}

/// `acme/widgets · nina · 2h`: the project on a list of every project, who writes the MRs, when one last changed.
fn facts(app: &App, track: &Track) -> String {
    let mrs = || track.steps.iter().flat_map(Step::open_mrs);
    let project = app.scope().is_none().then(|| track.project.to_string());
    let author = mrs().next().map(|mr| author_of(app, mr));
    let changed = mrs().max_by_key(|mr| mr.updated_at).map(|mr| age(app, mr));
    [project, author, changed].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// One block per main step in the colour of who moves it, and its id under it, in `room` columns; the steps that do
/// not fit are counted. What comes before the track is a small square each, and its follow-ups are a count.
pub(super) fn blocks(theme: Theme, track: &Track, room: usize) -> [Spans; 2] {
    let painted = |step: &Step| marks::step(StepMark::from_step(step)).style(&theme);
    let with = |role: Role| track.steps.iter().filter(move |step| step.role == role);
    let small = |step: &Step| (Span::styled("▪ ", painted(step)), Span::styled("p ", painted(step)));
    let (mut squares, mut ids): (Spans, Spans) = with(Role::Before).take(MOST_BEFORE).map(small).unzip();
    let after = match with(Role::After).count() {
        0 => String::new(),
        count => format!("+{count}"),
    };
    let steps: Vec<&Step> = track.main_steps().collect();
    let room = room.saturating_sub(squares.len() * 2 + after.width());
    let names: Vec<String> = steps.iter().take(room / (BLOCK_W + 1)).map(|step| step.id.to_string()).collect();
    let block_w = names.iter().map(|id| id.width()).max().unwrap_or_default().max(BLOCK_W);
    let rest = |shown: usize| format!("… {} more ", steps.len() - shown);
    let shown = match room / (block_w + 1) {
        fit if fit >= steps.len() => steps.len(),
        _ => room.saturating_sub(rest(0).width()) / (block_w + 1),
    };
    for (step, id) in steps.iter().zip(names).take(shown) {
        let block = marks::step(StepMark::from_step(step)).symbol.repeat(block_w);
        squares.extend([Span::styled(block, painted(step)), Span::raw(" ")]);
        ids.extend([Span::styled(format!("{id:^block_w$}"), painted(step)), Span::raw(" ")]);
    }
    if shown < steps.len() {
        squares.push(Span::styled(rest(shown), Style::default().fg(theme.faded)));
    }
    squares.push(Span::styled(after, Style::default().fg(theme.muted)));
    [squares, ids]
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
    fn for_rows(rows: &[TrackRow<'_>], width: usize) -> Self {
        let listed = rows.iter().filter_map(|row| match row {
            TrackRow::Track(_) => None,
            TrackRow::Waiting(Waiting { step, .. }) | TrackRow::Startable(Startable { step, .. }) => Some(step),
        });
        let number = listed.map(|step| step.id.to_string().width()).max().unwrap_or_default() + 1;
        let (track, frees, meta) = match width {
            VERY_WIDE.. => (Some(30), 10, 34),
            WIDE.. => (Some(20), 10, 8),
            _ => (None, 0, 8),
        };
        let used = BAR_W + MOVE_W + number + track.unwrap_or_default() + frees + meta;
        Self { number, title: width.saturating_sub(used).min(TITLE_MAX), track, frees, meta }
    }
}

/// `review  !412 Download link   Bulk export  frees 2      +182 −31 · omar · 2d ✗`.
fn waiting_line(app: &App, waiting: &Waiting<'_>, columns: &Columns, selected: bool, width: usize) -> Line<'static> {
    let theme = app.theme;
    let Waiting { track, step, act, .. } = waiting;
    let left = step_columns(theme, act.words(), StepMark::Me, (track, step), columns, selected);
    let Some(mr) = step.next_mr() else { return Line::from(left) };
    let marks = Marks::for_row(app, mr);
    let badge = slot(app, marks.badge.or(marks.approval));
    let meta = truncate(&meta(app, mr, width), columns.meta.saturating_sub(3));
    spread(left, vec![Span::styled(format!("{meta} "), Style::default().fg(theme.faded)), badge], width)
}

/// `start   E  Progress bar   Bulk export  frees 2`.
fn startable_line(theme: Theme, startable: &Startable<'_>, columns: &Columns, selected: bool) -> Line<'static> {
    let Startable { track, step } = startable;
    Line::from(step_columns(theme, "start", StepMark::CanStart, (track, step), columns, selected))
}

/// What to do in the colour of `mark`, the step, its track and what it frees.
fn step_columns(theme: Theme, act: &str, mark: StepMark, (track, step): (&Track, &Step), columns: &Columns, selected: bool) -> Spans {
    let muted = Style::default().fg(theme.muted);
    let mut spans = vec![
        bar(theme, selected),
        Span::styled(column(act, MOVE_W), marks::step(mark).style(&theme).add_modifier(Modifier::BOLD)),
        Span::styled(column(&step.id.to_string(), columns.number), muted),
        Span::styled(column(&step.name, columns.title), title_style(selected)),
    ];
    if let Some(track_w) = columns.track {
        spans.push(Span::styled(column(&track.name, track_w), muted));
        spans.push(Span::styled(column(&frees(step.frees.len()), columns.frees), Style::default().fg(theme.faded)));
    }
    spans
}

fn frees(steps: usize) -> String {
    if steps == 0 { String::new() } else { format!("frees {steps}") }
}

/// `+182 −31`.
pub(super) fn size_words(mr: &QueueMr) -> Option<String> {
    mr.size.map(|size| format!("+{} −{}", size.additions, size.deletions))
}

fn meta(app: &App, mr: &QueueMr, width: usize) -> String {
    if width < VERY_WIDE {
        return age(app, mr);
    }
    let size = size_words(mr);
    [size, Some(author_of(app, mr)), Some(age(app, mr))].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

pub(super) fn age(app: &App, mr: &QueueMr) -> String {
    short_age((app.today - mr.updated_at).to_std().unwrap_or_default())
}

/// `text` cut and filled to `width` columns, the last one a space.
pub(super) fn column(text: &str, width: usize) -> String {
    let text = truncate(text, width.saturating_sub(1));
    let gap = " ".repeat(width.saturating_sub(text.width()));
    format!("{text}{gap}")
}

/// `left`, cut where it would touch `right`, then `right` flush with the edge of `width`.
pub(super) fn spread(left: Spans, right: Spans, width: usize) -> Line<'static> {
    let right_w = tail_w(&right);
    let gap = usize::from(right_w > 0);
    let left = truncate_line(&Line::from(left), width.saturating_sub(right_w + gap));
    let fill = width.saturating_sub(left.width() + right_w);
    Line::from([left.spans, vec![Span::raw(" ".repeat(fill))], right].concat())
}

//! All tracks: a card per track of mine, a coloured block per step with its MR under it, then the steps that wait on the reader, the
//! ones that can start, a line per track of somebody else, and the archive.
use super::app::{App, List, ListRow, StepMark, TrackRow};
use super::marks::{self, Marks};
use super::queue_view::{BAR_W, author_of, bar, scope_name, settle, slot, stale_mark, tail_w, title_style};
use super::theme::Theme;
use super::ui::{draw_empty, short_age};
use crate::forge::{MrKey, QueueMr};
use crate::track::{About, Role, Step, Track, TrackStep, Waiting, Writer};
use chrono::{DateTime, Utc};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::collections::HashSet;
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
/// Under `VERY_WIDE`, a waiting step says its author only while its title keeps this many columns.
const TITLE_BESIDE_AUTHOR: usize = 30;
/// ` · omar`, beside the age of a waiting step.
const AUTHOR_W: usize = 12;
const AUTHORS_W: usize = 20;
/// Between how far a track of somebody else went and what is in the way.
const STATE_GAP: &str = "   ";
/// The name of such a track keeps this many columns before the rest of its line.
const LEAST_NAME_W: usize = 16;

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
    let title = title(app, &rows, usize::from(area.width.saturating_sub(4)));
    let block = pane::framed(&theme, &title, true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if rows.is_empty() {
        draw_empty(f, theme, inner, &[nothing_shown(app)]);
        return;
    }
    let (width, height) = (usize::from(inner.width), usize::from(inner.height));
    let columns = Columns::for_rows(app, &rows, width);
    let other_columns = OtherColumns::for_rows(&rows, width);
    let selected = app.tracks.selected_in(&rows);
    let heights: Vec<usize> = rows.iter().enumerate().map(|(at, row)| height_of(row, heading(&rows, at).is_some(), width)).collect();
    let scroll = settle(app.tracks.scroll, selected, &heights, height);
    let mut lines: Vec<Line<'static>> = vec![];
    let (mut list_rows, mut named) = (vec![], vec![]);
    for (index, row) in rows.iter().enumerate().skip(scroll) {
        if lines.len() >= height {
            break;
        }
        let selected = index == selected;
        let lead = heading(&rows, index)
            .map(|label| vec![Line::default(), indented(rule(theme, &label, width.saturating_sub(BAR_W)))])
            .unwrap_or_default();
        let drawn = match row {
            TrackRow::Mine(track) => Drawn { lead: vec![Line::default()], lines: card(app, track, selected, width) },
            TrackRow::Waiting(waiting) => Drawn { lead, lines: vec![waiting_line(app, waiting, &columns, selected, width)] },
            TrackRow::Startable(startable) => Drawn { lead, lines: vec![startable_line(app, *startable, &columns, selected)] },
            TrackRow::Other(track) | TrackRow::Archived(track) => {
                Drawn { lead, lines: vec![other_line(app, track, &other_columns, selected, width)] }
            }
            TrackRow::Archive { count, is_open } => {
                Drawn { lead: vec![Line::default()], lines: vec![archive_line(theme, *count, *is_open, selected, width)] }
            }
        };
        let top = lines.len() + drawn.lead.len();
        if top < height {
            let shown = drawn.lines.len().min(height - top) as u16;
            list_rows.push(ListRow { area: Rect { y: inner.y + top as u16, height: shown, ..inner }, list: List::Tracks, index });
        }
        if let TrackRow::Mine(track) = row {
            named.extend(named_mrs(app, track, drawn.lines.iter().take(height.saturating_sub(top))));
        }
        lines.extend(drawn.lead);
        lines.extend(drawn.lines);
    }
    lines.truncate(height);
    f.render_widget(Paragraph::new(lines), inner);
    (app.tracks.scroll, app.tracks.named_on_cards) = (scroll, named);
    app.drawn.list_rows.extend(list_rows);
}

/// The parts of the page; `TrackRow`s come one part after the other.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Mine,
    WaitsOnMe,
    CanStart,
    Others,
    /// Its line heads it, as the cursor goes there.
    Archive,
}

impl Section {
    fn of_row(row: &TrackRow<'_>) -> Self {
        match row {
            TrackRow::Mine(_) => Self::Mine,
            TrackRow::Waiting(_) => Self::WaitsOnMe,
            TrackRow::Startable(_) => Self::CanStart,
            TrackRow::Other(_) => Self::Others,
            TrackRow::Archive { .. } | TrackRow::Archived(_) => Self::Archive,
        }
    }

    /// `None` for the cards, which open the page, and for the archive.
    fn label(self) -> Option<&'static str> {
        match self {
            Self::Mine | Self::Archive => None,
            Self::WaitsOnMe => Some("WAITS ON YOU"),
            Self::CanStart => Some("CAN START"),
            Self::Others => Some("OTHERS"),
        }
    }

    fn count(self, rows: &[TrackRow<'_>]) -> usize {
        rows.iter().filter(|row| Self::of_row(row) == self).count()
    }
}

/// `WAITS ON YOU · 3`, over the row at `index` when it is the first of its section.
fn heading(rows: &[TrackRow<'_>], index: usize) -> Option<String> {
    let section = Section::of_row(&rows[index]);
    let is_first = index == 0 || Section::of_row(&rows[index - 1]) != section;
    let label = section.label().filter(|_| is_first)?;
    Some(format!("{label} · {}", section.count(rows)))
}

/// How long a fact stays in the title as its room shrinks, the first to go first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Weight {
    InNoTrack,
    Working,
    CanStart,
    Scope,
    WaitsOnMe,
}

/// `Tracks · acme/widgets · 1 agent asks you · 2 can start · 3 on you`; what waits on the reader is the last to go when `width` has
/// no room for all of it.
fn title(app: &App, rows: &[TrackRow<'_>], width: usize) -> String {
    let some = |count: usize, words: &str| (count > 0).then(|| format!("{count} {words}"));
    let [asking, working, in_no_track] = app.agent_counts().words();
    let (on_me, can_start) = (some(Section::WaitsOnMe.count(rows), "on you"), some(Section::CanStart.count(rows), "can start"));
    let facts = [
        (Weight::Scope, Some(scope_name(app))),
        (Weight::WaitsOnMe, asking),
        (Weight::Working, working),
        (Weight::CanStart, can_start),
        (Weight::WaitsOnMe, on_me),
        (Weight::InNoTrack, in_no_track),
    ];
    let from = |least: Weight| {
        let kept = facts.iter().filter(|(weight, _)| *weight >= least).filter_map(|(_, fact)| fact.as_ref());
        format!("Tracks{}{}", kept.map(|fact| format!(" · {fact}")).collect::<String>(), stale_mark(app))
    };
    let shorter = [Weight::InNoTrack, Weight::Working, Weight::CanStart, Weight::Scope].map(from);
    shorter.into_iter().find(|title| title.width() <= width).unwrap_or_else(|| truncate(&from(Weight::WaitsOnMe), width))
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
        TrackRow::Mine(_) if width >= WIDE => 3,
        TrackRow::Mine(_) => 4,
        TrackRow::Archive { .. } => 2,
        TrackRow::Waiting(_) | TrackRow::Startable(_) | TrackRow::Other(_) | TrackRow::Archived(_) if has_heading => 3,
        TrackRow::Waiting(_) | TrackRow::Startable(_) | TrackRow::Other(_) | TrackRow::Archived(_) => 1,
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

/// The MRs whose number the `lines` of a card say: those of a stack, while their blocks fit.
fn named_mrs<'a>(app: &App, track: &Track, lines: impl Iterator<Item = &'a Line<'static>>) -> Vec<MrKey> {
    let words: HashSet<&str> = lines.flat_map(|line| &line.spans).map(|span| span.content.as_ref()).collect();
    track.steps.iter().filter_map(Step::next_mr).map(QueueMr::key).filter(|key| words.contains(app.hosts.reference(key).as_str())).collect()
}

/// The name and the goal of the track, else what is known of it, its blocks over their ids, how far it went, or how long it still shows
/// once finished, and what is left to me.
fn card(app: &App, track: &Track, selected: bool, width: usize) -> Vec<Line<'static>> {
    let theme = app.theme;
    let bar = bar(theme, selected);
    let name = vec![bar.clone(), Span::styled(track.name.clone(), title_style(selected))];
    let standing = track.finished_words().unwrap_or_else(|| track.progress());
    let count = vec![Span::styled(standing, Style::default().fg(theme.muted))];
    let to_do = to_do(theme, track);
    if width < WIDE {
        let [squares, ids] = blocks(app, track, width.saturating_sub(bar.width() + TAIL_W));
        return vec![
            spread(name, count, width),
            spread([vec![bar.clone()], squares].concat(), to_do, width),
            Line::from([vec![bar], ids].concat()),
        ];
    }
    let blocks_w = (width / 3).clamp(40, 60);
    let wider_tail = tail_w(&count).saturating_sub(TAIL_W);
    let [squares, ids] = blocks(app, track, blocks_w - wider_tail).map(Line::from);
    let beside = |blocks: Line<'static>, tail: Spans| spread(blocks.spans, tail, blocks_w + TAIL_W).spans;
    let facts = [vec![bar], about(app, track)].concat();
    vec![spread(name, beside(squares, count), width), spread(facts, beside(ids, to_do), width)]
}

/// How many steps wait on me, else how many can start.
fn to_do(theme: Theme, track: &Track) -> Spans {
    let can_start = track.steps.iter().filter(|step| step.can_start()).count();
    match (track.waits_on_me().count(), can_start) {
        (0, 0) => vec![],
        (0, count) => vec![Span::styled(format!("{count} can start"), Style::default().fg(theme.link))],
        (count, _) => vec![Span::styled(format!("{count} on you"), Style::default().fg(theme.warn).add_modifier(Modifier::BOLD))],
    }
}

/// What the track is about; with only the facts of its MRs, on a list of every project, `acme/widgets · nina · 2h`.
pub(super) fn about(app: &App, track: &Track) -> Spans {
    let About { text, by } = track.about(|mr| author_of(app, mr), |day| age(app, day));
    if by == Writer::Ai {
        return by_ai(app.theme, &text);
    }
    let project = (by == Writer::Facts && app.scope().is_none()).then(|| track.project.to_string());
    let text = project.into_iter().chain(Some(text.replace('\t', "  ")).filter(|text| !text.is_empty())).collect::<Vec<_>>().join(" · ");
    if text.is_empty() { vec![] } else { vec![Span::styled(text, Style::default().fg(app.theme.muted))] }
}

/// `✦ Lets a reader export a report; two MRs can merge.`
pub(super) fn by_ai(theme: Theme, text: &str) -> Spans {
    let mark = Span::styled(format!("{} ", marks::AI.symbol), marks::AI.style(&theme));
    vec![mark, Span::styled(text.to_owned(), Style::default().fg(theme.muted))]
}

/// One block per main step in the colour of who moves it, and its id under it, in `room` columns; the steps that do
/// not fit are counted. What comes before the track is a small square each, and its follow-ups are a count.
pub(super) fn blocks(app: &App, track: &Track, room: usize) -> [Spans; 2] {
    let theme = app.theme;
    let painted = |step: &Step| marks::step(StepMark::from_step(step)).style(&theme);
    let with = |role: Role| track.steps.iter().filter(move |step| step.role == role);
    let small = |step: &Step| {
        let mark = agent_mark(app, step).unwrap_or(Span::raw(" "));
        (Span::styled("▪ ", painted(step)), [Span::styled("p", painted(step)), mark])
    };
    let (mut squares, ids): (Spans, Vec<[Span<'static>; 2]>) = with(Role::Before).take(MOST_BEFORE).map(small).unzip();
    let mut ids: Spans = ids.into_iter().flatten().collect();
    let after = match with(Role::After).count() {
        0 => String::new(),
        count => format!("+{count}"),
    };
    let steps: Vec<&Step> = track.main_steps().collect();
    let room = room.saturating_sub(squares.len() * 2 + after.width());
    let names: Vec<Spans> = steps.iter().take(room / (BLOCK_W + 1)).map(|step| marked_id(app, step, painted(step))).collect();
    let block_w = names.iter().map(|id| tail_w(id)).max().unwrap_or_default().max(BLOCK_W);
    let rest = |shown: usize| format!("… {} more ", steps.len() - shown);
    let shown = match room / (block_w + 1) {
        fit if fit >= steps.len() => steps.len(),
        _ => room.saturating_sub(rest(0).width()) / (block_w + 1),
    };
    for (step, id) in steps.iter().zip(names).take(shown) {
        let block = marks::step(StepMark::from_step(step)).symbol.repeat(block_w);
        squares.extend([Span::styled(block, painted(step)), Span::raw(" ")]);
        let gap = block_w - tail_w(&id);
        ids.push(Span::styled(" ".repeat(gap / 2), painted(step)));
        ids.extend(id);
        ids.push(Span::styled(" ".repeat(gap - gap / 2 + 1), painted(step)));
    }
    if shown < steps.len() {
        squares.push(Span::styled(rest(shown), Style::default().fg(theme.faded)));
    }
    squares.push(Span::styled(after, Style::default().fg(theme.muted)));
    [squares, ids]
}

/// What the agent on `step` is doing.
pub(super) fn agent_mark(app: &App, step: &Step) -> Option<Span<'static>> {
    step.agent_state().map(|state| marks::session(state.into()).span(app))
}

/// The id of `step` with the mark of its agent after it, `C?`.
pub(super) fn marked_id(app: &App, step: &Step, style: Style) -> Spans {
    [Some(Span::styled(step.id.to_string(), style)), agent_mark(app, step)].into_iter().flatten().collect()
}

/// How wide each part of a waiting step is, one width for them all so they line up.
struct Columns {
    name: usize,
    title: usize,
    /// The name of the track and what the step frees, left out where they would leave the title no room.
    track: Option<usize>,
    frees: usize,
    meta: usize,
    /// On a track of somebody else, though the row has no room for its size.
    names_author: bool,
}

impl Columns {
    fn for_rows(app: &App, rows: &[TrackRow<'_>], width: usize) -> Self {
        let listed = rows.iter().filter_map(|row| match row {
            TrackRow::Mine(_) | TrackRow::Other(_) | TrackRow::Archive { .. } | TrackRow::Archived(_) => None,
            TrackRow::Waiting(Waiting { step, .. }) | TrackRow::Startable(TrackStep { step, .. }) => Some(step),
        });
        let name = listed.map(|step| step_name(app, step).width()).max().unwrap_or_default() + 1;
        let (track, frees, meta) = match width {
            VERY_WIDE.. => (Some(30), 10, 34),
            WIDE.. => (Some(20), 10, 8),
            _ => (None, 0, 8),
        };
        let title = width.saturating_sub(BAR_W + MOVE_W + name + track.unwrap_or_default() + frees + meta);
        let is_of_another = |row: &TrackRow<'_>| matches!(row, TrackRow::Waiting(waiting) if !waiting.track.is_mine);
        let has_room = (WIDE..VERY_WIDE).contains(&width) && title >= TITLE_BESIDE_AUTHOR + AUTHOR_W;
        let names_author = has_room && rows.iter().any(is_of_another);
        let author = if names_author { AUTHOR_W } else { 0 };
        Self { name, title: (title - author).min(TITLE_MAX), track, frees, meta: meta + author, names_author }
    }
}

/// `review  D !412 Download link   Bulk export  frees 2      +182 −31 · omar · 2d ✗`.
fn waiting_line(app: &App, waiting: &Waiting<'_>, columns: &Columns, selected: bool, width: usize) -> Line<'static> {
    let theme = app.theme;
    let &Waiting { track, step, next_move, turn } = waiting;
    let left = step_columns(app, next_move.words(), StepMark::Me, TrackStep { track, step }, columns, selected);
    let mr = step.next_mr();
    let marks = step.next_open_mr().map(|mr| Marks::for_row(app, mr)).unwrap_or_default();
    let badge = slot(app, marks.badge.or(marks.approval));
    let is_very_wide = width >= VERY_WIDE;
    let size = mr.filter(|_| is_very_wide).and_then(size_words);
    let author = mr.filter(|_| is_very_wide || (columns.names_author && !track.is_mine)).map(|mr| author_of(app, mr));
    let age = turn.since.map(|since| age(app, since));
    let meta_w = columns.meta.saturating_sub(3);
    let overflow = joined([size.clone(), author.clone(), age.clone()]).width().saturating_sub(meta_w);
    let short_author = author.map(|author| truncate(&author, author.width().saturating_sub(overflow)));
    let meta = truncate(&joined([size, short_author, age]), meta_w);
    spread(left, vec![Span::styled(format!("{meta} "), Style::default().fg(theme.faded)), badge], width)
}

/// `start   E  Progress bar   Bulk export  frees 2`.
fn startable_line(app: &App, startable: TrackStep<'_>, columns: &Columns, selected: bool) -> Line<'static> {
    Line::from(step_columns(app, "start", StepMark::CanStart, startable, columns, selected))
}

/// How wide each part of a track on one line is, of somebody else or archived, one width for them all so they line up.
struct OtherColumns {
    name: usize,
    /// None where the page has no room for them.
    authors: Option<usize>,
    count: usize,
}

impl OtherColumns {
    fn for_rows(rows: &[TrackRow<'_>], width: usize) -> Self {
        let widest = |words: fn(&Track) -> String| {
            let of_others = rows.iter().filter_map(|row| match row {
                TrackRow::Other(track) | TrackRow::Archived(track) => Some(words(track).width()),
                TrackRow::Mine(_) | TrackRow::Waiting(_) | TrackRow::Startable(_) | TrackRow::Archive { .. } => None,
            });
            of_others.max().unwrap_or_default()
        };
        let (name, count, state) = (widest(|track| track.name.clone()) + 2, widest(Track::merged_of_all), widest(Track::state_words));
        let authors = (width >= WIDE).then_some(AUTHORS_W);
        let used = BAR_W + authors.unwrap_or_default() + count + STATE_GAP.width() + state;
        Self { name: name.min(width.saturating_sub(used).clamp(LEAST_NAME_W, TITLE_MAX)), authors, count }
    }
}

/// `── ▸ ARCHIVED · 3 ─────────`, without the `▸` once it is open.
fn archive_line(theme: Theme, count: usize, is_open: bool, selected: bool, width: usize) -> Line<'static> {
    let fold = if is_open { "" } else { "▸ " };
    let label = format!("{fold}ARCHIVED · {count}");
    Line::from([vec![bar(theme, selected)], rule(theme, &label, width.saturating_sub(BAR_W))].concat())
}

/// `Address book tools   omar, nina   3 of 7   2 in review · 1 blocked`, then its project on a list of every one.
fn other_line(app: &App, track: &Track, columns: &OtherColumns, selected: bool, width: usize) -> Line<'static> {
    let theme = app.theme;
    let muted = Style::default().fg(theme.muted);
    let mut spans = vec![bar(theme, selected), Span::styled(column(&track.name, columns.name), title_style(selected))];
    if let Some(authors_w) = columns.authors {
        let authors: Vec<String> = track.mr_by_author().into_iter().map(|mr| author_of(app, mr)).collect();
        spans.push(Span::styled(column(&authors.join(", "), authors_w), muted));
    }
    let project = app.scope().is_none().then(|| track.project.to_string());
    let state = joined([Some(track.state_words()), project]);
    let count = format!("{:>1$}", track.merged_of_all(), columns.count);
    spans.push(Span::styled(format!("{count}{STATE_GAP}{state}"), muted));
    truncate_line(&Line::from(spans), width)
}

/// What to do in the colour of `mark`, the step, its track and what it frees.
fn step_columns(app: &App, action: &str, mark: StepMark, at: TrackStep<'_>, columns: &Columns, selected: bool) -> Spans {
    let TrackStep { track, step } = at;
    let theme = app.theme;
    let muted = Style::default().fg(theme.muted);
    let mut spans = vec![
        bar(theme, selected),
        Span::styled(column(action, MOVE_W), marks::step(mark).style(&theme).add_modifier(Modifier::BOLD)),
        Span::styled(column(&step_name(app, step), columns.name), muted),
        Span::styled(column(&step.name, columns.title), title_style(selected)),
    ];
    if let Some(track_w) = columns.track {
        spans.push(Span::styled(column(&track.name, track_w), muted));
        spans.push(Span::styled(column(&frees(step.frees), columns.frees), Style::default().fg(theme.faded)));
    }
    spans
}

/// `C !412`, and only the MR when the step goes by it.
fn step_name(app: &App, step: &Step) -> String {
    number_beside_id(app, step).map_or_else(|| step.id.to_string(), |number| format!("{} {number}", step.id))
}

/// `!412`, the MR the step waits on; `None` when it has none, and when the step goes by it.
pub(super) fn number_beside_id(app: &App, step: &Step) -> Option<String> {
    let number = app.hosts.reference(&step.next_mr()?.key());
    (number != step.id.to_string()).then_some(number)
}

fn frees(steps: usize) -> String {
    if steps == 0 { String::new() } else { format!("frees {steps}") }
}

/// `+182 −31`.
pub(super) fn size_words(mr: &QueueMr) -> Option<String> {
    mr.size.map(|size| format!("+{} −{}", size.additions, size.deletions))
}

/// The facts there are, `+182 −31 · omar · 2d`.
fn joined(facts: impl IntoIterator<Item = Option<String>>) -> String {
    facts.into_iter().flatten().filter(|fact| !fact.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub(super) fn age(app: &App, day: DateTime<Utc>) -> String {
    short_age((app.today - day).to_std().unwrap_or_default())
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

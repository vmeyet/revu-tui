//! One track: its steps as a graph with who moves each next, and beside it, or under it on a narrow screen, the story of
//! the step under the cursor. The MRs that may do a step come after the graph, to answer.
use super::app::{App, Focus, GuessRow, List, ListRow, StepMark, TrackPage};
use super::marks::{self, Marks};
use super::queue_view::{BAR_W, author_of, bar, settle, slot, stale_mark, tail_w, title_style};
use super::theme::Theme;
use super::thread_view::wrap;
use super::tracks_view::{
    Drawn, Spans, WIDE, about, age, blocks, by_ai, column, indented, marked_id, number_beside_id, rule, size_words, spread,
};
use super::ui::draw_empty;
use crate::forge::QueueMr;
use crate::track::{Choice, GraphRow, Guess, Member, Spot, Stage, Step, StepAgent, StepId, ToCheck, Track, Who, join_ids};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use std::collections::HashSet;
use vtui::pane;
use vtui::text::truncate;

/// The steps' share of a wide page.
const STEPS_PCT: u16 = 56;
/// The story's share under the steps, and the rows it is left out under.
const STORY_PCT: u16 = 40;
const STORY_FROM: u16 = 16;
/// A page with fewer rows than this leaves the goal and the blocks out.
const HEAD_FROM: u16 = 20;
/// The rail takes at most this part of the row; a track with more lanes has its rail cut.
const RAIL_PART: usize = 3;
/// The widest words on who moves a step next, before its title gives way.
const MOVE_W: usize = 24;
/// `1 of 6 merged` beside the blocks.
const COUNT_W: usize = 16;
const MOST_GOAL_LINES: usize = 2;
/// A waiting step names this many of its needs, then only counts them.
const MOST_NEEDS: usize = 3;
/// The blank line and the heading above what to check.
const TO_CHECK_HEAD: usize = 2;
/// The most lines of a step, and those of an MR that may do one.
const ROW_H: usize = 2;
/// The things to check take this many lines at most, the one that counts the rest too.
const MOST_TO_CHECK: usize = 7;
/// The story lists this many of the steps a step needs or frees, then counts them.
const MOST_NEIGHBOURS: usize = 12;
/// The story tells this many of the agents on a step, then counts them.
const MOST_AGENTS: usize = 3;
/// The columns of a plan's text the story shows at most, as every frame wraps it.
const MOST_TEXT_W: usize = 8_000;

pub(super) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let theme = app.theme;
    let Some((track, page)) = app.tracks.page() else {
        app.areas.tracks = area;
        return draw_gone(f, theme, true, area);
    };
    let is_wide = usize::from(area.width) >= WIDE;
    let size = if is_wide { Size::Wide } else { Size::Narrow };
    let [steps_area, story_area] = panes(area, is_wide);
    let has_head = is_wide && area.height >= HEAD_FROM;
    let count = if has_head { String::new() } else { format!(" · {}", track.progress()) };
    let title = format!("Tracks › {}{count}{}", track.name, stale_mark(app));
    let inner = framed(f, theme, &title, true, steps_area);
    let head = if has_head { head(app, track, usize::from(inner.width)) } else { vec![] };
    let [head_area, rows_area] = Layout::vertical([Constraint::Length(head.len() as u16), Constraint::Min(0)]).areas(inner);
    f.render_widget(Paragraph::new(head), head_area);
    let steps = Steps::new(app, track, page, size);
    let (scroll, list_rows) = steps.draw(f, rows_area, page.scroll);
    let story_scroll = if story_area.is_empty() { 0 } else { steps.draw_story(f, story_area, page.story_scroll) };
    if let Some(page) = app.tracks.page_mut() {
        (page.scroll, page.story_scroll) = (scroll, story_scroll);
    }
    (app.areas.tracks, app.areas.story) = (steps_area, story_area);
    app.drawn.list_rows.extend(list_rows);
}

/// The graph alone, in the queue's place beside the diff of one of its MRs.
pub(super) fn draw_beside(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let has_keys = app.focus == Focus::Tracks;
    let Some((track, page)) = app.tracks.page() else { return draw_gone(f, app.theme, has_keys, area) };
    let inner = framed(f, app.theme, &format!("{} · {}", track.progress(), track.name), has_keys, area);
    let steps = Steps::new(app, track, page, Size::Beside);
    let (scroll, list_rows) = steps.draw(f, inner, page.scroll);
    if let Some(page) = app.tracks.page_mut() {
        page.scroll = scroll;
    }
    app.drawn.list_rows.extend(list_rows);
}

fn draw_gone(f: &mut Frame<'_>, theme: Theme, has_keys: bool, area: Rect) {
    let inner = framed(f, theme, "Track", has_keys, area);
    draw_empty(f, theme, inner, &["this track left the queue", "- for all tracks"]);
}

/// The story of a row from its line `scroll`, or from the last page when that is past it; gives the line it is at.
fn draw_story_box(
    f: &mut Frame<'_>,
    theme: Theme,
    title: &str,
    story: impl Fn(usize) -> Vec<Line<'static>>,
    area: Rect,
    scroll: usize,
) -> usize {
    let inner = framed(f, theme, title, false, area);
    let lines = story(usize::from(inner.width));
    let scroll = scroll.min(lines.len().saturating_sub(usize::from(inner.height)));
    let shown: Vec<Line<'_>> = lines.into_iter().skip(scroll).take(usize::from(inner.height)).collect();
    f.render_widget(Paragraph::new(shown), inner);
    scroll
}

/// The steps, then the story; an area too short for both keeps the steps.
fn panes(area: Rect, is_wide: bool) -> [Rect; 2] {
    match (is_wide, area.height) {
        (true, _) => Layout::horizontal([Constraint::Percentage(STEPS_PCT), Constraint::Min(1)]).areas(area),
        (false, STORY_FROM..) => Layout::vertical([Constraint::Min(1), Constraint::Percentage(STORY_PCT)]).areas(area),
        (false, _) => [area, Rect::default()],
    }
}

fn framed(f: &mut Frame<'_>, theme: Theme, title: &str, has_keys: bool, area: Rect) -> Rect {
    let block = pane::framed(&theme, &truncate(title, usize::from(area.width.saturating_sub(4))), has_keys);
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

/// What the track is for, then its blocks and how far it went.
fn head(app: &App, track: &Track, width: usize) -> Vec<Line<'static>> {
    let muted = Style::default().fg(app.theme.muted);
    let room = width.saturating_sub(BAR_W);
    let about = about(app, track);
    let overview = track.overview.as_ref().map(|text| by_ai(app.theme, text.as_str())).filter(|overview| *overview != about);
    let goal = [Some(about).filter(|spans| !spans.is_empty()), overview].into_iter().flatten();
    let goal = goal.flat_map(|spans| wrap(Line::from(spans), room).into_iter().take(MOST_GOAL_LINES));
    let [squares, ids] = blocks(app, track, width.saturating_sub(BAR_W + COUNT_W));
    let count = vec![Span::styled(track.progress(), muted)];
    let goal = goal.map(|line| indented(line.spans)).chain([Line::default()]);
    goal.chain([spread(indented(squares).spans, count, width), indented(ids)]).collect()
}

/// How much a row of the graph says, by the room it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Size {
    Wide,
    Narrow,
    /// Beside the diff: who moves the step goes under its name.
    Beside,
}

/// The graph of the steps, two lines each, or one when nothing is left to say under the name.
struct Steps<'a> {
    app: &'a App,
    track: &'a Track,
    rows: &'a [GraphRow],
    /// After the rows of the graph.
    guesses: Vec<GuessRow<'a>>,
    /// The columns of the widest rail.
    rail_w: usize,
    selected: usize,
    size: Size,
}

impl<'a> Steps<'a> {
    fn new(app: &'a App, track: &'a Track, page: &'a TrackPage, size: Size) -> Self {
        let selected = page.selected(track);
        Self { app, track, rows: &page.graph.rows, guesses: page.guesses(track), rail_w: page.graph.width, selected, size }
    }

    /// Of the row under the cursor; gives the line it is at.
    fn draw_story(&self, f: &mut Frame<'_>, area: Rect, scroll: usize) -> usize {
        let Self { app, track, .. } = *self;
        if let Some(row) = self.rows.get(self.selected) {
            let step = self.step(row);
            let title = format!("{} {}", step.id, step.name);
            return draw_story_box(f, app.theme, &title, |width| story(app, track, step, width), area, scroll);
        }
        let Some(GuessRow { guess, choice }) = self.selected.checked_sub(self.rows.len()).and_then(|at| self.guesses.get(at)) else {
            return 0;
        };
        let title = format!("{} {}", app.hosts.reference(&guess.mr.key()), answer_words(guess, *choice));
        draw_story_box(f, app.theme, &title, |width| guess_story(app, track, guess, width), area, scroll)
    }

    /// Draws the rows around the cursor, and gives the scroll they are at and where each one is.
    fn draw(&self, f: &mut Frame<'_>, area: Rect, scroll: usize) -> (usize, Vec<ListRow>) {
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        let last = (self.rows.len() + self.guesses.len()).saturating_sub(1);
        let steps = self.rows.iter().map(|row| self.lead_h(row) + 1 + usize::from(self.has_line_under(self.step(row))));
        let guesses = self.guesses.iter().enumerate().map(|(at, _)| ROW_H + if at == 0 { TO_CHECK_HEAD } else { 0 });
        let mut heights: Vec<usize> = steps.chain(guesses).collect();
        if let Some(last_h) = heights.last_mut() {
            *last_h += self.to_check(width, height.saturating_sub(*last_h)).len();
        }
        let scroll = settle(scroll, self.selected, &heights, height);
        let id_w = self.rows.iter().map(|row| tail_w(&marked_id(self.app, self.step(row), Style::default()))).max().unwrap_or_default() + 1;
        let (mut lines, mut list_rows): (Vec<Line<'static>>, Vec<ListRow>) = (vec![], vec![]);
        for index in scroll..=last {
            if lines.len() >= height {
                break;
            }
            let Drawn { lead, lines: drawn } = match self.rows.get(index) {
                Some(row) => self.row(index, row, id_w, width),
                None => self.guess_row(index - self.rows.len(), width),
            };
            let top = lines.len() + lead.len();
            if top < height {
                let shown = drawn.len().min(height - top) as u16;
                list_rows.push(ListRow { area: Rect { y: area.y + top as u16, height: shown, ..area }, list: List::Tracks, index });
            }
            lines.extend(lead.into_iter().chain(drawn));
            if index == last {
                lines.extend(self.to_check(width, height.saturating_sub(lines.len())));
            }
        }
        lines.truncate(height);
        f.render_widget(Paragraph::new(lines), area);
        (scroll, list_rows)
    }

    fn step(&self, row: &GraphRow) -> &Step {
        &self.track.steps[row.step]
    }

    fn lead_h(&self, row: &GraphRow) -> usize {
        if row.opens.is_some() { 1 + usize::from(self.size == Size::Wide) } else { 0 }
    }

    /// Beside the diff, the line under the name says who moves the step; elsewhere it may have nothing to say.
    fn has_line_under(&self, step: &Step) -> bool {
        self.size == Size::Beside || !self.facts(step).is_empty()
    }

    /// The columns a rail takes, the space after it too.
    fn rail_room(&self, width: usize) -> usize {
        self.rail_w.min(width / RAIL_PART) + 1
    }

    fn row(&self, index: usize, row: &GraphRow, id_w: usize, width: usize) -> Drawn {
        let theme = self.app.theme;
        let step = self.step(row);
        let is_selected = index == self.selected;
        let rail_w = self.rail_room(width);
        let faded = Style::default().fg(theme.faded);
        let above = index.checked_sub(1).map_or("", |above| &self.rows[above].under);
        let name = match step.stage {
            Stage::Merged | Stage::Waits if !is_selected => Style::default().fg(theme.muted),
            _ => title_style(is_selected),
        };
        let mut id = marked_id(self.app, step, Style::default().fg(theme.muted));
        id.push(Span::raw(" ".repeat(id_w - tail_w(&id))));
        let left = [vec![bar(theme, is_selected)], rail(theme, row, step, rail_w), id, vec![Span::styled(step.name.clone(), name)]];
        let marks = step.next_open_mr().map(|mr| Marks::for_row(self.app, mr)).unwrap_or_default();
        let badge = slot(self.app, marks.badge.or(marks.approval));
        let next = next_label(theme, self.track, step);
        let facts = Span::styled(self.facts(step), faded);
        let (right, facts) = match self.size {
            Size::Wide | Size::Narrow => (vec![next, Span::raw(" "), badge], vec![facts]),
            Size::Beside => (vec![badge], vec![next, Span::raw("  "), facts]),
        };
        let under = self.has_line_under(step).then(|| {
            let lanes = vec![bar(theme, is_selected), Span::styled(column(&row.under, rail_w), faded), Span::raw(" ".repeat(id_w))];
            spread([lanes, facts].concat(), vec![], width)
        });
        Drawn {
            lead: self.heading(row, above, rail_w, width),
            lines: std::iter::once(spread(left.concat(), right, width)).chain(under).collect(),
        }
    }

    /// `? !42 feat: export … may do C`, over why.
    fn guess_row(&self, at: usize, width: usize) -> Drawn {
        let theme = self.app.theme;
        let GuessRow { guess, choice } = self.guesses[at];
        let is_selected = self.rows.len() + at == self.selected;
        let (mark, colour) = match choice {
            None => ("? ", theme.warn),
            Some(Choice::Added(_)) => ("✓ ", theme.success),
            Some(Choice::Refused) => ("✕ ", theme.faded),
        };
        let mark_of = |mark: &str| vec![bar(theme, is_selected), Span::styled(mark.to_owned(), Style::default().fg(colour))];
        let number = Span::styled(format!("{} ", self.app.hosts.reference(&guess.mr.key())), Style::default().fg(theme.link));
        let title = Span::styled(guess.mr.title.clone(), title_style(is_selected));
        let answer = Span::styled(truncate(&answer_words(guess, choice), MOVE_W), Style::default().fg(colour));
        let why = Span::styled(guess.why(), Style::default().fg(theme.faded));
        Drawn {
            lead: if at == 0 { self.to_check_head(width) } else { vec![] },
            lines: vec![
                spread([mark_of(mark), vec![number, title]].concat(), vec![answer], width),
                spread([mark_of("  "), vec![why]].concat(), vec![], width),
            ],
        }
    }

    /// `── TO CHECK · 3 ─────`, what the reader answered left out.
    fn to_check_head(&self, width: usize) -> Vec<Line<'static>> {
        let open = self.track.to_check().count() + self.guesses.iter().filter(|row| row.choice.is_none()).count();
        let label = if open == 0 { "TO CHECK".to_owned() } else { format!("TO CHECK · {open}") };
        vec![Line::default(), indented(rule(self.app.theme, &label, width.saturating_sub(BAR_W)))]
    }

    /// `│ ── STEPS · 6 ─────`: the lanes that go on through it, then the section.
    fn heading(&self, row: &GraphRow, above: &str, rail_w: usize, width: usize) -> Vec<Line<'static>> {
        let Some(role) = row.opens else { return vec![] };
        let theme = self.app.theme;
        let lanes = if above.is_empty() { String::new() } else { column(above, rail_w) };
        let lanes = vec![Span::raw("  "), Span::styled(lanes, Style::default().fg(theme.faded))];
        let label = format!("{} · {}", role.words().to_uppercase(), self.rows.iter().filter(|row| self.step(row).role == role).count());
        let heading = Line::from([lanes.clone(), rule(theme, &label, width.saturating_sub(tail_w(&lanes)))].concat());
        if self.size == Size::Wide { vec![Line::from(lanes), heading] } else { vec![heading] }
    }

    /// The MR of the step, named unless the step goes by it, else what it is stuck on or frees; empty with nothing to add.
    fn facts(&self, step: &Step) -> String {
        let Some(mr) = step.next_mr() else {
            if let Some(guess) = self.track.joined_guess(step) {
                let facts = step.blocked_by().unwrap_or_else(|| mr_facts(self.app, &guess.mr));
                return format!("{}? may do it · {facts}", self.app.hosts.reference(&guess.mr.key()));
            }
            let frees = Some(self.track.frees_words(step)).filter(|words| !words.is_empty());
            return match step.stage {
                Stage::Merged | Stage::Blocked => self.track.reason(step),
                _ => step.parts_words().into_iter().chain(frees).collect::<Vec<_>>().join(" · "),
            };
        };
        let number = number_beside_id(self.app, step);
        let more = step.mrs.len().checked_sub(2).map(|more| format!("+{} more", more + 1));
        [step.parts_words(), number, Some(mr_facts(self.app, mr)), more].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// Where the plan and the forge disagree, then the lines of the plan revu could not use, in `height` lines: what has no room
    /// is counted.
    fn to_check(&self, width: usize, height: usize) -> Vec<Line<'static>> {
        let theme = self.app.theme;
        let words = |ToCheck { at, what }: ToCheck<'_>| match at {
            Spot::Step(id) => format!("{id}: {what}"),
            Spot::Line { line, .. } => format!("line {line}: {what}"),
        };
        let found: Vec<String> = self.track.to_check().map(words).collect();
        if found.is_empty() {
            return vec![];
        }
        let line = |text: &str| {
            let mark = Span::styled("  ≠ ", Style::default().fg(theme.danger));
            spread(vec![mark, Span::styled(text.to_owned(), Style::default().fg(theme.muted))], vec![], width)
        };
        let head = if self.guesses.is_empty() { self.to_check_head(width) } else { vec![] };
        let room = MOST_TO_CHECK.min(height.saturating_sub(head.len()));
        let shown = if found.len() <= room { found.len() } else { room.saturating_sub(1) };
        let hidden = found.len() - shown;
        let more = (hidden > 0).then(|| line(&format!("{hidden} more: `revu tracks` lists them")));
        head.into_iter().chain(found.iter().take(shown).map(|text| line(text))).chain(more).collect()
    }
}

/// The lanes of the row in `width` columns, the step's own node in its colour.
fn rail(theme: Theme, row: &GraphRow, step: &Step, width: usize) -> Spans {
    let node = row.node.min(width.saturating_sub(2));
    let faded = Style::default().fg(theme.faded);
    let part = |cells: String| Span::styled(cells, faded);
    let before: String = row.rail.chars().take(node).collect();
    let after: String = row.rail.chars().skip(node + 1).collect();
    vec![part(before), dot(theme, step), part(column(&after, width.saturating_sub(node + 1)))]
}

/// A step whose open MR waits for another step has the shape of an open MR, in the colour of one that waits.
fn dot(theme: Theme, step: &Step) -> Span<'static> {
    let mark = StepMark::from_step(step);
    let shape = if mark == StepMark::Waits && step.open_mrs().next().is_some() { StepMark::Others } else { mark };
    Span::styled(marks::dot(shape).symbol, marks::dot(mark).style(&theme))
}

/// What happens next on the step, in the colour of who moves it.
fn next_label(theme: Theme, track: &Track, step: &Step) -> Span<'static> {
    let mark = StepMark::from_step(step);
    let style = marks::step(mark).style(&theme);
    let style = if mark == StepMark::Me { style.add_modifier(Modifier::BOLD) } else { style };
    Span::styled(truncate(&next_words(track, step), MOVE_W), style)
}

fn next_words(track: &Track, step: &Step) -> String {
    match (step.turn.as_ref().map(|turn| &turn.who), step.stage) {
        (Some(who @ Who::Step { .. }), _) => format!("waits {}", who.words()),
        (Some(who), _) => who.words(),
        (None, stage @ (Stage::Merged | Stage::CanStart | Stage::Blocked)) => stage.words().to_owned(),
        (None, _) => match track.open_needs(step).as_slice() {
            [] => Stage::Waits.words().to_owned(),
            needs if needs.len() <= MOST_NEEDS => format!("waits {}", join_ids(needs.iter().copied())),
            needs => format!("waits {} steps", needs.len()),
        },
    }
}

/// `nina · +180 −31 · 1d`.
fn mr_facts(app: &App, mr: &QueueMr) -> String {
    [Some(author_of(app, mr)), size_words(mr), Some(age(app, mr.updated_at))].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn wrapped(text: &str, style: Style, width: usize) -> Vec<Line<'static>> {
    text.lines().flat_map(|line| wrap(Line::from(Span::styled(line.replace('\t', "  "), style)), width)).collect()
}

/// What the plan says of the step, who moves it, its neighbours, then its MRs and why each is here.
fn story(app: &App, track: &Track, step: &Step, width: usize) -> Vec<Line<'static>> {
    let theme = app.theme;
    let short = |text: &str| truncate(text, MOST_TEXT_W);
    let plain = |text: &str| wrapped(&short(text), Style::default(), width);
    let muted = |text: &str| wrapped(text, Style::default().fg(theme.muted), width);
    let notes = step.notes.as_ref();
    let decided = notes.iter().flat_map(|notes| &notes.decisions).flat_map(|decision| {
        let id = Span::styled(format!("{} ", decision.id), Style::default().fg(theme.accent));
        let why = Span::styled(short(&decision.why), Style::default().fg(theme.muted));
        wrap(Line::from(vec![id, Span::raw(format!("{}. ", short(&decision.text))), why]), width)
    });
    let asked = step.open_questions().iter().flat_map(|question| {
        let number = Span::styled(format!("{} ", question.number), Style::default().fg(theme.accent));
        let text = question.text.replace('\n', " ");
        wrap(Line::from(vec![number, Span::raw(text)]), width)
    });
    let next = Line::from(vec![
        next_label(theme, track, step),
        Span::styled(format!(" · {}", track.reason(step)), Style::default().fg(theme.muted)),
    ]);
    let drift = step.drift.map(|drift| Line::from(Span::styled(format!("≠ {}", drift.words()), Style::default().fg(theme.danger))));
    let parts = [
        ("", step.overview.as_ref().map(|text| wrap(Line::from(by_ai(theme, text.as_str())), width)).unwrap_or_default()),
        (if step.agents.len() == 1 { "AGENT" } else { "AGENTS" }, agents(app, step, width)),
        ("", notes.map(|notes| plain(&notes.text)).unwrap_or_default()),
        ("DONE WHEN", notes.and_then(|notes| notes.done_when.as_deref()).map(plain).unwrap_or_default()),
        ("DECIDED", decided.collect()),
        (if step.open_questions().len() == 1 { "OPEN QUESTION" } else { "OPEN QUESTIONS" }, asked.collect()),
        ("NEXT", [Some(next), drift].into_iter().flatten().flat_map(|line| wrap(line, width)).collect()),
        ("NEEDS", neighbours(theme, track, &step.needs, width)),
        ("FREES", neighbours(theme, track, track.freed_by(step), width)),
        (if step.mrs.len() == 1 { "MR" } else { "MRS" }, step.mrs.iter().flat_map(|member| mr_card(app, member, width)).collect()),
        ("MAY DO IT", track.guesses.iter().filter(|guess| guess.step == step.id).flat_map(|guess| guess_card(app, guess, width)).collect()),
        ("NO MR YET", how_to_link(track, step).map(|(how, line)| [muted(how), muted(&line)].concat()).unwrap_or_default()),
    ];
    titled(theme, parts)
}

/// The MR and why it shows, then the step it may do.
fn guess_story(app: &App, track: &Track, guess: &Guess, width: usize) -> Vec<Line<'static>> {
    let step = track.steps.iter().find(|step| step.id == guess.step);
    let named = step.map(|step| wrapped(&format!("{} {}", step.id, step.name), Style::default(), width)).unwrap_or_default();
    let notes = step.and_then(|step| step.notes.as_ref());
    let said = notes.map(|notes| wrapped(&truncate(&notes.text, MOST_TEXT_W), Style::default().fg(app.theme.muted), width));
    titled(app.theme, [("MR", guess_card(app, guess, width)), ("THE STEP", [named, said.unwrap_or_default()].concat())])
}

/// Each part under its label, the empty ones left out.
fn titled(theme: Theme, parts: impl IntoIterator<Item = (&'static str, Vec<Line<'static>>)>) -> Vec<Line<'static>> {
    let shown = parts.into_iter().filter(|(_, lines)| !lines.is_empty());
    let titled = shown.flat_map(|(label, lines)| {
        let label = (!label.is_empty()).then(|| Line::from(Span::styled(label, Style::default().fg(theme.faded))));
        [Line::default()].into_iter().chain(label).chain(lines)
    });
    titled.skip(1).collect()
}

/// What each agent on the step is doing, since when, what it asks, and the fact that puts it here.
fn agents(app: &App, step: &Step, width: usize) -> Vec<Line<'static>> {
    let faded = Style::default().fg(app.theme.faded);
    let card = |agent: &StepAgent| {
        let glyph = marks::session(agent.state().into());
        let since = agent.since().map(|since| format!(" · {}", age(app, since))).unwrap_or_default();
        let state = Span::styled(format!(" {}", agent.state().words()), glyph.style(&app.theme));
        let head = vec![glyph.span(app), state, Span::styled(since, faded), Span::raw(format!(" · {}", agent.name()))];
        let question = agent.question().map(|question| wrapped(question, Style::default(), width)).unwrap_or_default();
        let here = spread(vec![Span::styled(format!("here: {}", agent.tied_by.words()), faded)], vec![], width);
        [vec![spread(head, vec![], width)], question, vec![here]].concat()
    };
    let more = step.agents.len().checked_sub(MOST_AGENTS + 1).map(|more| Line::from(Span::styled(format!("+{} more", more + 1), faded)));
    step.agents.iter().take(MOST_AGENTS).flat_map(card).chain(more).collect()
}

/// The steps of `ids`, each with what happens next on it.
fn neighbours<'a>(theme: Theme, track: &Track, ids: impl IntoIterator<Item = &'a StepId>, width: usize) -> Vec<Line<'static>> {
    let ids: HashSet<&StepId> = ids.into_iter().collect();
    let row = |step: &Step| {
        let id = Span::styled(format!(" {} ", step.id), Style::default().fg(theme.muted));
        spread(vec![dot(theme, step), id, Span::raw(step.name.clone())], vec![next_label(theme, track, step)], width)
    };
    let more = ids.len().checked_sub(MOST_NEIGHBOURS + 1).map(|more| format!("+{} more", more + 1));
    let more = more.map(|more| Line::from(Span::styled(more, Style::default().fg(theme.faded))));
    track.steps.iter().filter(|step| ids.contains(&step.id)).take(MOST_NEIGHBOURS).map(row).chain(more).collect()
}

fn mr_card(app: &App, member: &Member, width: usize) -> [Line<'static>; 3] {
    let theme = app.theme;
    let faded = Style::default().fg(theme.faded);
    let state = if member.is_open() {
        let marks = Marks::for_row(app, &member.mr);
        slot(app, marks.badge.or(marks.approval))
    } else {
        Span::styled("merged", marks::step(StepMark::Merged).style(&theme))
    };
    let number = Span::styled(format!("{} ", app.hosts.reference(&member.mr.key())), Style::default().fg(theme.link));
    [
        spread(vec![number, Span::raw(member.mr.title.clone())], vec![state], width),
        spread(vec![Span::styled(mr_facts(app, &member.mr), faded)], vec![], width),
        spread(vec![Span::styled(format!("here: {}", member.matched_by.words()), faded)], vec![], width),
    ]
}

/// `may do C`, or what the reader answered.
fn answer_words(guess: &Guess, choice: Option<&Choice>) -> String {
    match choice {
        None => format!("may do {}", guess.step),
        Some(Choice::Added(step)) => format!("is in {step}"),
        Some(Choice::Refused) => "refused".to_owned(),
    }
}

fn guess_card(app: &App, guess: &Guess, width: usize) -> Vec<Line<'static>> {
    let faded = Style::default().fg(app.theme.faded);
    let number = Span::styled(format!("{}? ", app.hosts.reference(&guess.mr.key())), Style::default().fg(app.theme.link));
    let head = [
        spread(vec![number, Span::raw(guess.mr.title.clone())], vec![], width),
        spread(vec![Span::styled(mr_facts(app, &guess.mr), faded)], vec![], width),
    ];
    head.into_iter().chain(wrapped(&guess.why(), faded, width)).collect()
}

/// How the first MR of a step gets here, and the line to write in it; `None` once it has one, or needs none.
fn how_to_link(track: &Track, step: &Step) -> Option<(&'static str, String)> {
    let line = track.link_line(step).filter(|_| step.lacks_mr())?;
    Some(("y copies this step as a brief. Its MR shows here once its description ends with:", line))
}

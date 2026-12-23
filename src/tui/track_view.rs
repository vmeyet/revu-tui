//! One track: its steps as a graph, with who moves each next.
use super::app::{App, List, ListRow, StepMark};
use super::marks::{self, Marks};
use super::queue_view::{BAR_W, author_of, bar, settle, slot, stale_mark, tail_w, title_style};
use super::theme::Theme;
use super::thread_view::wrap;
use super::tracks_view::{Drawn, Spans, WIDE, about, age, blocks, column, indented, rule, size_words, spread};
use super::ui::draw_empty;
use crate::forge::QueueMr;
use crate::track::{GraphRow, Role, Stage, Step, Track, Who, join_ids};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;
use vtui::pane;
use vtui::text::truncate;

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
/// More lines to check than this are counted.
const MOST_TO_CHECK: usize = 6;

pub(super) fn draw(f: &mut Frame<'_>, app: &mut App, area: Rect) {
    let theme = app.theme;
    let Some((track, page)) = app.tracks.page() else {
        let inner = framed(f, theme, "Track", area);
        app.areas.tracks = area;
        return draw_empty(f, theme, inner, &["this track left the queue", "- for all tracks"]);
    };
    let is_wide = usize::from(area.width) >= WIDE;
    let has_head = is_wide && area.height >= HEAD_FROM;
    let count = if has_head { String::new() } else { format!(" · {}", track.progress()) };
    let title = format!("Tracks › {}{count}{}", track.name, stale_mark(app));
    let inner = framed(f, theme, &title, area);
    let head = if has_head { head(app, track, usize::from(inner.width)) } else { vec![] };
    let [head_area, rows_area] = Layout::vertical([Constraint::Length(head.len() as u16), Constraint::Min(0)]).areas(inner);
    f.render_widget(Paragraph::new(head), head_area);
    let steps = Steps { app, track, rows: &page.graph.rows, rail_w: page.graph.width, selected: page.selected(track), is_wide };
    let (scroll, list_rows) = steps.draw(f, rows_area, page.scroll);
    if let Some(page) = app.tracks.page_mut() {
        page.scroll = scroll;
    }
    app.areas.tracks = area;
    app.drawn.list_rows.extend(list_rows);
}

fn framed(f: &mut Frame<'_>, theme: Theme, title: &str, area: Rect) -> Rect {
    let block = pane::framed(&theme, &truncate(title, usize::from(area.width.saturating_sub(4))), true);
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

/// What the track is for, then its blocks and how far it went.
fn head(app: &App, track: &Track, width: usize) -> Vec<Line<'static>> {
    let muted = Style::default().fg(app.theme.muted);
    let goal = wrapped(&about(app, track), muted, width.saturating_sub(BAR_W)).into_iter().take(MOST_GOAL_LINES);
    let [squares, ids] = blocks(app.theme, track, width.saturating_sub(BAR_W + COUNT_W));
    let count = vec![Span::styled(track.progress(), muted)];
    let goal = goal.map(|line| indented(line.spans)).chain([Line::default()]);
    goal.chain([spread(indented(squares).spans, count, width), indented(ids)]).collect()
}

/// The graph of the steps, two lines each.
struct Steps<'a> {
    app: &'a App,
    track: &'a Track,
    rows: &'a [GraphRow],
    /// The columns of the widest rail.
    rail_w: usize,
    selected: usize,
    is_wide: bool,
}

impl Steps<'_> {
    /// Draws the rows around the cursor, and gives the scroll they are at and where each one is.
    fn draw(&self, f: &mut Frame<'_>, area: Rect, scroll: usize) -> (usize, Vec<ListRow>) {
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        let to_check = self.to_check(width);
        let last = self.rows.len().saturating_sub(1);
        let tail_h = |at: usize| if at == last { to_check.len() } else { 0 };
        let heights: Vec<usize> = self.rows.iter().enumerate().map(|(at, row)| 2 + self.lead_h(row) + tail_h(at)).collect();
        let scroll = settle(scroll, self.selected, &heights, height);
        let id_w = self.rows.iter().map(|row| self.step(row).id.to_string().width()).max().unwrap_or_default() + 1;
        let (mut lines, mut list_rows): (Vec<Line<'static>>, Vec<ListRow>) = (vec![], vec![]);
        for (index, row) in self.rows.iter().enumerate().skip(scroll) {
            if lines.len() >= height {
                break;
            }
            let Drawn { lead, lines: drawn } = self.row(index, row, id_w, width);
            let top = lines.len() + lead.len();
            if top < height {
                let shown = drawn.len().min(height - top) as u16;
                list_rows.push(ListRow { area: Rect { y: area.y + top as u16, height: shown, ..area }, list: List::Tracks, index });
            }
            lines.extend(lead.into_iter().chain(drawn));
            if index == last {
                lines.extend(to_check.iter().cloned());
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
        if row.opens.is_some() { 1 + usize::from(self.is_wide) } else { 0 }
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
        let left = [
            vec![bar(theme, is_selected)],
            rail(theme, row, step, rail_w),
            vec![Span::styled(column(&step.id.to_string(), id_w), Style::default().fg(theme.muted)), Span::styled(step.name.clone(), name)],
        ];
        let mr = step.next_mr();
        let marks = mr.map(|mr| Marks::for_row(self.app, mr)).unwrap_or_default();
        let badge = slot(self.app, marks.badge.or(marks.approval));
        let right = vec![next_move(theme, self.track, step), Span::raw(" "), badge];
        let under = vec![
            bar(theme, is_selected),
            Span::styled(column(&row.under, rail_w), faded),
            Span::raw(" ".repeat(id_w)),
            Span::styled(self.facts(step), faded),
        ];
        Drawn {
            lead: self.heading(row, above, rail_w, width),
            lines: vec![spread(left.concat(), right, width), spread(under, vec![], width)],
        }
    }

    /// `│ ── STEPS · 6 ─────`: the lanes that go on through it, then the section.
    fn heading(&self, row: &GraphRow, above: &str, rail_w: usize, width: usize) -> Vec<Line<'static>> {
        let Some(role) = row.opens else { return vec![] };
        let theme = self.app.theme;
        let lanes = if above.is_empty() { String::new() } else { column(above, rail_w) };
        let lanes = vec![Span::raw("  "), Span::styled(lanes, Style::default().fg(theme.faded))];
        let label = format!("{} · {}", section_name(role), self.rows.iter().filter(|row| self.step(row).role == role).count());
        let heading = Line::from([lanes.clone(), rule(theme, &label, width.saturating_sub(tail_w(&lanes)))].concat());
        if self.is_wide { vec![Line::from(lanes), heading] } else { vec![heading] }
    }

    /// The MR of the step, named unless the step goes by it, else why it has none.
    fn facts(&self, step: &Step) -> String {
        let Some(mr) = step.next_mr() else {
            return match step.stage {
                Stage::Merged | Stage::Blocked => self.track.reason(step),
                _ if step.frees.is_empty() => "no MR yet".to_owned(),
                _ => format!("no MR yet · {}", step.frees_words()),
            };
        };
        let number = Some(self.app.hosts.reference(&mr.key())).filter(|number| *number != step.id.to_string());
        let more = step.mrs.len().checked_sub(2).map(|more| format!("+{} more", more + 1));
        [number, Some(mr_facts(self.app, mr)), more].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }

    /// Where the plan and the forge disagree, then the lines of the plan revu could not use.
    fn to_check(&self, width: usize) -> Vec<Line<'static>> {
        let theme = self.app.theme;
        let drifts = self.track.steps.iter().filter_map(|step| Some(format!("{}: {}", step.id, step.drift?.words())));
        let problems =
            self.track.plan.iter().flat_map(|plan| &plan.problems).map(|problem| format!("line {}: {}", problem.line, problem.what));
        let found: Vec<String> = drifts.chain(problems).collect();
        if found.is_empty() {
            return vec![];
        }
        let line = |text: &str| {
            let mark = Span::styled("  ≠ ", Style::default().fg(theme.danger));
            spread(vec![mark, Span::styled(text.to_owned(), Style::default().fg(theme.muted))], vec![], width)
        };
        let shown = found.iter().take(MOST_TO_CHECK).map(|text| line(text));
        let more = found.len().checked_sub(MOST_TO_CHECK + 1).map(|more| line(&format!("{} more: `revu tracks` lists them", more + 1)));
        [Line::default(), indented(rule(theme, &format!("TO CHECK · {}", found.len()), width.saturating_sub(BAR_W)))]
            .into_iter()
            .chain(shown)
            .chain(more)
            .collect()
    }
}

fn section_name(role: Role) -> &'static str {
    match role {
        Role::Before => "BEFORE",
        Role::Main => "STEPS",
        Role::Beside => "BESIDE",
        Role::After => "AFTER",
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
    let shape = if mark == StepMark::Waits && !step.mrs.is_empty() { StepMark::Others } else { mark };
    Span::styled(marks::dot(shape).symbol, marks::dot(mark).style(&theme))
}

/// What happens next on the step, in the colour of who moves it.
fn next_move(theme: Theme, track: &Track, step: &Step) -> Span<'static> {
    let mark = StepMark::from_step(step);
    let style = marks::step(mark).style(&theme);
    let style = if mark == StepMark::Me { style.add_modifier(Modifier::BOLD) } else { style };
    Span::styled(truncate(&next_words(track, step), MOVE_W), style)
}

fn next_words(track: &Track, step: &Step) -> String {
    match (step.turn.as_ref().map(|turn| &turn.who), step.stage) {
        (Some(Who::Me { act }), _) => act.words().to_owned(),
        (Some(Who::People { usernames }), _) => usernames.join(", "),
        (Some(Who::Pipeline), _) => "pipeline".to_owned(),
        (Some(Who::Step { id }), _) => format!("waits {id}"),
        (Some(Who::Nobody), _) => "nobody".to_owned(),
        (None, Stage::Merged) => "merged".to_owned(),
        (None, Stage::CanStart) => "can start".to_owned(),
        (None, Stage::Blocked) => "blocked".to_owned(),
        (None, _) => match track.open_needs(step).as_slice() {
            [] => "waits".to_owned(),
            needs if needs.len() <= MOST_NEEDS => format!("waits {}", join_ids(needs.iter().copied())),
            needs => format!("waits {} steps", needs.len()),
        },
    }
}

/// `nina · +180 −31 · 1d`.
fn mr_facts(app: &App, mr: &QueueMr) -> String {
    [Some(author_of(app, mr)), size_words(mr), Some(age(app, mr))].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn wrapped(text: &str, style: Style, width: usize) -> Vec<Line<'static>> {
    text.lines().flat_map(|line| wrap(Line::from(Span::styled(line.replace('\t', "  "), style)), width)).collect()
}

//! `/` in the diff: find text anywhere in the MR, in folded files and hunks too, and `n` `N` to
//! walk the matches; a match inside a fold opens it, as vim's search does.
//! A reference to a file and its lines, `charge.rs:70-84`, goes there when the diff does not hold it as text.
use super::file_lines::FileLines;
use super::file_reference::FileReference;
use super::{App, Open, Toast};
use crate::act::Act;
use crate::review::{Review, Row};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::borrow::Cow;
use vtui::toward::Toward;

/// What `/` looks for; `typing` while the line at the bottom takes the keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Search {
    pub(crate) query: String,
    pub(crate) typing: bool,
    /// Its last `enter`, `n` or `N` sought lines of a file, not text.
    on_lines: bool,
}

/// Where a match sits: a file's path, or one line of one of its hunks. Ordered as the diff reads:
/// a line's place in its hunk's rows, since a pair can read lines out of their index order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Hit {
    file: usize,
    hunk: Option<usize>,
    line: Option<HitLine>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct HitLine {
    read_at: usize,
    index: usize,
}

impl Hit {
    pub(super) fn of_file(file: usize) -> Self {
        Self { file, hunk: None, line: None }
    }
}

impl App {
    /// `/`: the search line opens, empty, where the cursor is.
    pub(super) fn start_search(&mut self) {
        self.drop_searched_range();
        self.update_open(|open| Open { search_from: Some(open.selected), ..open });
        self.search = Some(Search { query: String::new(), typing: true, on_lines: false });
    }

    pub(super) fn handle_search_key(&mut self, key: KeyEvent) {
        let Some(search) = self.search.clone() else { return };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.cancel_search(),
            KeyCode::Enter if search.query.is_empty() => self.search = None,
            KeyCode::Enter => {
                self.search = Some(Search { typing: false, ..search });
                self.start_on_lines();
                if self.matches().is_empty() {
                    self.toast("no match");
                }
                self.settle_on_lines();
                self.follow_cursor();
            }
            KeyCode::Backspace if search.query.is_empty() => self.cancel_search(),
            KeyCode::Backspace => self.retype(&search, search.query[..search.query.len() - last_len(&search.query)].to_owned()),
            KeyCode::Char(c) if !ctrl && !c.is_control() => self.retype(&search, format!("{}{c}", search.query)),
            _ => {}
        }
    }

    /// A paste goes on the end of the query, as typing it would.
    pub(super) fn paste_search(&mut self, text: &str) {
        let Some(search) = self.search.clone() else { return };
        self.retype(&search, format!("{}{text}", search.query));
    }

    /// `n` and `N`: the next or previous match, around the end of the MR back to its start.
    pub(super) fn search_step(&mut self, toward: Toward) {
        self.start_on_lines();
        let Some(open) = &self.open else { return };
        let forward = toward == Toward::Next;
        let hits = self.matches();
        let here = hits_at(open);
        let after = |hit: &&Hit| if forward { Some(**hit) > here.last().copied() } else { Some(**hit) < here.first().copied() };
        let next = if forward { hits.iter().find(after) } else { hits.iter().rev().find(after) };
        let wrapped = if forward { hits.first() } else { hits.last() };
        match (next, wrapped) {
            (Some(hit), _) => self.reveal(*hit),
            (None, Some(hit)) => {
                self.reveal(*hit);
                self.toast(if forward { "search went on from the top" } else { "search went on from the bottom" });
            }
            (None, None) => self.toast("no match"),
        }
        self.settle_on_lines();
    }

    /// `esc` with a search kept: its marks go away, and the range it selected.
    pub(super) fn clear_search(&mut self) {
        self.drop_searched_range();
        self.search = None;
    }

    /// `3/17` once the cursor sits on a match, `–/17` elsewhere, for the status line.
    pub(crate) fn search_count(&self) -> Option<String> {
        let open = self.open.as_ref()?;
        let search = self.search.as_ref().filter(|s| !s.query.is_empty())?;
        let hits = hits(&open.review, &search.query);
        let here = hits_at(open);
        let at = hits.iter().position(|hit| here.contains(hit)).map_or_else(|| "–".to_owned(), |i| (i + 1).to_string());
        Some(format!("{at}/{}", hits.len()))
    }

    /// The toast a kept search for lines shows beside its query, since the query holds the row toasts show on.
    pub(crate) fn search_toast(&self) -> Option<&Toast> {
        self.live_toast().filter(|_| self.search.as_ref().is_some_and(|search| search.on_lines))
    }

    /// The lines the query refers to; none when the diff holds it as text.
    fn sought_lines(&self) -> Option<FileLines> {
        let (review, query) = (&self.open.as_ref()?.review, &self.search.as_ref()?.query);
        FileReference::find(review, query)?.lines.filter(|_| text_hits(review, query).is_empty())
    }

    /// Before `enter`, `n` or `N` moves to lines of a file: the toast of the lines before goes, text searches keep theirs.
    fn start_on_lines(&mut self) {
        let on_lines = self.sought_lines().is_some();
        self.search = self.search.take().map(|search| Search { on_lines, ..search });
        if on_lines {
            self.toast = None;
        }
    }

    /// Once `enter`, `n` or `N` lands on lines of a file: selects the range where `V` may, and warns when the diff lacks some.
    fn settle_on_lines(&mut self) {
        let Some((open, sought)) = self.open.as_ref().zip(self.sought_lines()) else { return };
        let Some(file) = open.row().and_then(Row::file) else { return };
        let held = sought.held(&open.review, file);
        let warning = sought.warning(&held, sought.nearest(&open.review, file));
        if let Some(to) = sought.to.filter(|_| self.reaches(Act::Select)) {
            self.update_open(|open| open.selecting_lines(file, &held, to));
        }
        if let Some(warning) = warning {
            self.warn(warning);
        }
    }

    fn matches(&self) -> Vec<Hit> {
        match (&self.open, &self.search) {
            (Some(open), Some(search)) if !search.query.is_empty() => hits(&open.review, &search.query),
            _ => vec![],
        }
    }

    /// Each key typed looks again from where the search started, so the cursor follows the word.
    fn retype(&mut self, search: &Search, query: String) {
        self.search = Some(Search { query, ..search.clone() });
        let Some(open) = &self.open else { return };
        let start = open.search_from.and_then(|from| open.rows.get(from)).and_then(|row| hit_of(&open.review, row));
        let hits = self.matches();
        let by_file = self.sought_lines().is_some();
        let place = |hit: Hit| if by_file { Hit::of_file(hit.file) } else { hit };
        let first = hits.iter().find(|hit| Some(place(**hit)) >= start).or(hits.first()).copied();
        match first {
            Some(hit) => self.reveal(hit),
            None => self.back_to_search_start(),
        }
    }

    fn cancel_search(&mut self) {
        self.search = None;
        self.back_to_search_start();
    }

    fn back_to_search_start(&mut self) {
        self.update_open(|open| match open.search_from {
            Some(from) => open.move_to(from),
            None => open,
        });
    }

    /// The cursor on the match, its file and hunk opened first when folded.
    fn reveal(&mut self, hit: Hit) {
        self.update_open(|open| open.revealing(hit));
    }
}

impl Open {
    fn revealing(self, hit: Hit) -> Self {
        let opened = self.unfolding(hit.file, hit.hunk);
        let row = opened.rows.iter().position(|row| shows(row, hit)).or_else(|| opened.rows.iter().position(|row| shows_hunk(row, hit)));
        match row {
            Some(at) => opened.move_to(at),
            None => opened,
        }
    }
}

/// Every match in the MR, in reading order. A query the diff does not hold as text, `charge.rs:70` or its start
/// `charge.rs:`, finds one place in each file it refers to.
fn hits(review: &Review, query: &str) -> Vec<Hit> {
    let found = text_hits(review, query);
    if !found.is_empty() {
        return found;
    }
    let Some(FileReference { files, lines }) = FileReference::find(review, query) else { return found };
    files.into_iter().map(|file| lines.map_or(Hit::of_file(file), |lines| lines.hit(review, file))).collect()
}

/// A file's path first, then the lines the view can show.
fn text_hits(review: &Review, query: &str) -> Vec<Hit> {
    let sought = SmartCase::new(query);
    let mut found = vec![];
    for (f, file) in review.files.iter().enumerate() {
        if sought.is_in(&file.new_path) {
            found.push(Hit::of_file(f));
        }
        let holding_a_match = file.hunks.iter().enumerate().filter(|(_, hunk)| hunk.lines.iter().any(|line| sought.is_in(&line.text)));
        for (h, hunk) in holding_a_match {
            let reading = review.lines_in_reading_order(f, h, hunk);
            let matching = reading.into_iter().enumerate().filter(|&(_, index)| sought.is_in(&hunk.lines[index].text));
            found.extend(matching.map(|(read_at, index)| Hit { file: f, hunk: Some(h), line: Some(HitLine { read_at, index }) }));
        }
    }
    found
}

/// Where the cursor is, in the order hits are read: both lines of a pair, none above the first file.
fn hits_at(open: &Open) -> Vec<Hit> {
    match open.row() {
        Some(&Row::Pair { file, hunk, removed, added }) => line_hits(&open.review, file, hunk, &[removed, added]),
        row => row.and_then(|row| hit_of(&open.review, row)).into_iter().collect(),
    }
}

fn hit_of(review: &Review, row: &Row) -> Option<Hit> {
    match row {
        &Row::File { index, .. } => Some(Hit::of_file(index)),
        &Row::Hunk { file, index, .. } => Some(Hit { file, hunk: Some(index), line: None }),
        &Row::Line { file, hunk, index } => line_hits(review, file, hunk, &[index]).pop(),
        &Row::Pair { file, hunk, removed, .. } => line_hits(review, file, hunk, &[removed]).pop(),
        &Row::Context { file, hunk, .. } | &Row::Thread { file, hunk, .. } => Some(Hit { file, hunk: Some(hunk), line: None }),
        Row::Header | Row::Gap => None,
    }
}

pub(super) fn line_hits(review: &Review, file: usize, hunk: usize, lines: &[usize]) -> Vec<Hit> {
    let reading = review.files.get(file).and_then(|f| f.hunks.get(hunk)).map_or(vec![], |h| review.lines_in_reading_order(file, hunk, h));
    let read_at = |index: usize| reading.iter().position(|&line| line == index).map(|read_at| HitLine { read_at, index });
    lines.iter().filter_map(|&index| read_at(index)).map(|line| Hit { file, hunk: Some(hunk), line: Some(line) }).collect()
}

pub(super) fn shows(row: &Row, hit: Hit) -> bool {
    match (row, hit.line) {
        (&Row::File { index, .. }, None) => hit.hunk.is_none() && index == hit.file,
        (&Row::Line { file, hunk, index }, Some(line)) => (file, Some(hunk), index) == (hit.file, hit.hunk, line.index),
        (&Row::Pair { file, hunk, removed, added }, Some(line)) => {
            (file, Some(hunk)) == (hit.file, hit.hunk) && (removed == line.index || added == line.index)
        }
        _ => false,
    }
}

fn shows_hunk(row: &Row, hit: Hit) -> bool {
    matches!(row, &Row::Hunk { file, index, .. } if file == hit.file && Some(index) == hit.hunk)
}

/// A query read once for many texts in smart case, as vim's `smartcase`: all lowercase matches any case, a capital asks
/// for the exact one.
pub(super) struct SmartCase<'a> {
    query: Cow<'a, str>,
    exact: bool,
}

impl<'a> SmartCase<'a> {
    pub(super) fn new(query: &'a str) -> Self {
        let exact = exact_case(query);
        Self { query: if exact { query.into() } else { query.to_lowercase().into() }, exact }
    }

    pub(super) fn is_in(&self, text: &str) -> bool {
        let query = self.query.as_ref();
        !query.is_empty() && if self.exact { text.contains(query) } else { text.to_lowercase().contains(query) }
    }
}

/// How smart case compares two characters when `query` is sought.
pub(super) fn same_char(query: &str) -> fn(char, char) -> bool {
    if exact_case(query) { |a, b| a == b } else { |a, b| a == b || a.to_lowercase().eq(b.to_lowercase()) }
}

fn exact_case(query: &str) -> bool {
    query.chars().any(char::is_uppercase)
}

fn last_len(text: &str) -> usize {
    text.chars().next_back().map_or(0, char::len_utf8)
}

/// `line` with every match of `query` past column `from` drawn in `style`, the rest untouched.
pub(crate) fn mark(line: &Line<'static>, query: &str, from: usize, style: Style) -> Line<'static> {
    let chars: Vec<(char, Style)> = line.spans.iter().flat_map(|s| s.content.chars().map(move |c| (c, s.style))).collect();
    let wanted: Vec<char> = query.chars().collect();
    let same = same_char(query);
    let mut marked = vec![false; chars.len()];
    let mut column = 0;
    for at in 0..chars.len() {
        let fits =
            !wanted.is_empty() && at + wanted.len() <= chars.len() && wanted.iter().enumerate().all(|(k, &q)| same(chars[at + k].0, q));
        if fits && column >= from {
            marked[at..at + wanted.len()].iter_mut().for_each(|m| *m = true);
        }
        column += unicode_width::UnicodeWidthChar::width(chars[at].0).unwrap_or(0);
    }
    let mut spans: Vec<Span<'static>> = vec![];
    for ((c, base), on) in chars.into_iter().zip(marked) {
        let style = if on { base.patch(style) } else { base };
        match spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push(c),
            _ => spans.push(Span::styled(c.to_string(), style)),
        }
    }
    Line { spans, style: line.style, alignment: line.alignment }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::Place;
    use crate::tui::app::test_support::*;
    use ratatui::style::Modifier;

    #[test]
    fn a_hit_in_a_file_the_review_lacks_leaves_the_open_mr_as_it_was() {
        let open = Open::new(fixture::key(), crate::review::tests::review(), None);
        assert_eq!(open.clone().revealing(Hit { file: 99, hunk: None, line: None }), open);
    }

    #[test]
    fn smart_case_matches_any_case_until_a_capital_is_typed() {
        assert!(SmartCase::new("client").is_in("let Client = x"));
        assert!(SmartCase::new("client").is_in("let client = x"));
        assert!(!SmartCase::new("Client").is_in("let client = x"));
        assert!(!SmartCase::new("").is_in("anything"));
    }

    #[test]
    fn marks_fall_on_the_match_past_the_gutter_only() {
        let line = Line::from(vec![Span::raw(" 12 "), Span::raw("let x = 12;")]);
        let marked = mark(&line, "12", 4, Style::default().add_modifier(Modifier::REVERSED));
        let shown: Vec<(&str, bool)> =
            marked.spans.iter().map(|s| (s.content.as_ref(), s.style.add_modifier.contains(Modifier::REVERSED))).collect();
        assert_eq!(shown, [(" 12 let x = ", false), ("12", true), (";", false)]);
    }

    /// An MR adding the line `text` then a line `after`, long lines wrapping, `query` searched for.
    fn wrapped_search(text: &str, query: &str) -> App {
        let diff = format!("@@ -1 +1,3 @@\n a\n+{text}\n+after\n");
        let file = DiffFile { diff, old_path: "a.txt".into(), new_path: "a.txt".into(), ..DiffFile::default() };
        let mut app = with_review();
        app.theme = Theme::named("dracula").unwrap();
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(Review::new(mr(), &[file], vec![], &[])), cached: None });
        press(&mut app, "w");
        type_text(&mut app, &format!("/{query}"));
        app
    }

    const SCREEN: (u16, u16) = (120, 40);

    fn row_holding(app: &mut App, text: &str) -> u16 {
        spot(app, text, SCREEN.0, SCREEN.1).1
    }

    fn reversed_cells(app: &mut App, y: u16) -> usize {
        let screen = cells(app, SCREEN.0, SCREEN.1);
        (0..SCREEN.0).filter(|&x| screen[(x, y)].modifier.contains(Modifier::REVERSED)).count()
    }

    #[test]
    fn a_line_ending_in_plain_text_during_a_search_wraps_to_its_own_row_count_with_every_row_filled() {
        let mut app = wrapped_search(&format!("{} db tail", "x".repeat(200)), "db");
        let (first, last) = (row_holding(&mut app, "xxx"), row_holding(&mut app, "tail"));
        assert!(last > first, "the line wraps");
        assert_eq!(row_holding(&mut app, "after"), last + 1, "no blank rows follow the text");
        let screen = cells(&mut app, SCREEN.0, SCREEN.1);
        let fill_edge = |y| (0..SCREEN.0).rev().find(|&x| Some(screen[(x, y)].bg) == app.theme.added_fill);
        assert!((first..=last).all(|y| fill_edge(y) == fill_edge(first)), "every row reaches the edge");
    }

    #[test]
    fn a_match_on_a_line_ending_in_plain_text_reads_marked() {
        let mut app = wrapped_search("let db tail", "db");
        let screen = cells(&mut app, SCREEN.0, SCREEN.1);
        assert!(cell_of(&screen, "db tail").modifier.contains(Modifier::REVERSED));
        let row = row_holding(&mut app, "db tail");
        assert_eq!(reversed_cells(&mut app, row), 2, "the match alone");
    }

    #[test]
    fn a_match_wrapped_across_rows_stays_marked_on_each_of_them() {
        let mut app = wrapped_search(&format!("xxx{} tail", "y".repeat(150)), &"y".repeat(150));
        let (first, last) = (row_holding(&mut app, "xxx"), row_holding(&mut app, "tail"));
        assert!(last > first, "the match wraps");
        assert_eq!((first..=last).map(|y| reversed_cells(&mut app, y)).sum::<usize>(), 150);
    }

    #[test]
    fn a_search_for_spaces_leaves_the_padding_unmarked() {
        let mut app = wrapped_search("let db", "  ");
        let row = row_holding(&mut app, "let db");
        assert_eq!(reversed_cells(&mut app, row), 0);
    }

    #[test]
    fn real_trailing_whitespace_keeps_its_dots_during_a_search() {
        let mut app = wrapped_search("let db  ", "let");
        let row = row_holding(&mut app, "db··");
        assert_eq!(row_holding(&mut app, "after"), row + 1);
    }

    #[test]
    fn slash_finds_text_as_it_is_typed_and_n_walks_the_matches_around_the_mr() {
        let mut app = with_review();
        press(&mut app, "/client");
        assert!(text_here(&app).to_lowercase().contains("client"), "{}", text_here(&app));
        let screen = render(&mut app, 150, 30);
        assert!(screen.contains("/client▏"), "the search line takes the status row:\n{screen}");
        app.handle_key(code(KeyCode::Enter));
        assert!(!app.search.as_ref().unwrap().typing);
        let first = app.open.as_ref().unwrap().selected;
        let count = app.search_count().unwrap();
        assert!(count.starts_with("1/"), "{count}");
        press(&mut app, "n");
        assert_ne!(app.open.as_ref().unwrap().selected, first);
        press(&mut app, "N");
        assert_eq!(app.open.as_ref().unwrap().selected, first);
        press(&mut app, "N");
        assert!(app.live_toast().unwrap().text.contains("from the bottom"), "N before the first match goes round");
        app.handle_key(code(KeyCode::Esc));
        assert!(app.search.is_none(), "esc clears the search");
    }

    #[test]
    fn a_match_inside_a_folded_file_or_hunk_opens_it() {
        let mut app = with_review();
        fold_every_file(&mut app, crate::diff::fold::Fold::Closed);
        press(&mut app, "/line 43");
        assert!(text_here(&app).contains("line 43 is new"), "{}", text_here(&app));
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "/Cargo");
        assert_eq!(text_here(&app), "Cargo.lock", "a path matches too, in a file that opens folded");
        let screen = render(&mut app, 150, 30);
        assert!(screen.contains("1/1"), "{screen}");
    }

    #[test]
    fn esc_while_typing_puts_the_cursor_back_and_a_capital_asks_for_the_exact_case() {
        let mut app = with_review();
        let start = app.open.as_ref().unwrap().selected;
        press(&mut app, "/Client::with");
        assert!(text_here(&app).contains("Client::with_key"));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.open.as_ref().unwrap().selected, app.search.is_none()), (start, true));
        press(&mut app, "/CLIENT");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.live_toast().map(|t| t.text.clone()).as_deref(), Some("no match"));
    }

    #[test]
    fn n_moves_on_from_a_match_on_the_added_half_of_a_pair() {
        let mut app = with_review();
        press(&mut app, "D");
        render(&mut app, 200, 30);
        press(&mut app, "/idempotency");
        app.handle_key(code(KeyCode::Enter));
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Pair { .. })), "{}", text_here(&app));
        assert_eq!(app.search_count().as_deref(), Some("1/2"), "the pair counts as the match its new side holds");
        press(&mut app, "n");
        assert_eq!(app.search_count().as_deref(), Some("2/2"), "{}", text_here(&app));
        assert!(text_here(&app).contains("fn idempotency_key"), "{}", text_here(&app));
        press(&mut app, "N");
        assert_eq!(app.search_count().as_deref(), Some("1/2"));
    }

    /// An app on a review of `diff`, `query` searched and the search line closed.
    fn searched(diff: &str, query: &str) -> App {
        let mut app = with_review_of("a.rs", diff);
        press(&mut app, &format!("/{query}"));
        app.handle_key(code(KeyCode::Enter));
        app
    }

    /// What the cursor reads at the start, then after each press of `key`.
    fn walked(app: &mut App, key: &str, presses: usize) -> Vec<String> {
        let mut seen = vec![text_here(app)];
        for _ in 0..presses {
            press(app, key);
            seen.push(text_here(app));
        }
        seen
    }

    const TWIN_ROW: &str = "let target = compute(one, two); / let target = compute(one, three);";
    const REMOVED_BETWEEN: &str = "@@ -1,4 +1,2 @@\n-let target = compute(one, two);\n-target_gone(now);\n+let target = compute(one, three);\n keep();\n-target_later();\n";
    const ADDED_BEFORE: &str = "@@ -1,3 +1,3 @@\n-let target = compute(one, two);\n+target_fresh(here);\n+let target = compute(one, three);\n keep();\n-target_later();\n";

    #[test]
    fn n_reaches_a_removed_line_that_reads_after_its_neighbours_pair() {
        let seen = walked(&mut searched(REMOVED_BETWEEN, "target"), "n", 3);
        assert_eq!(seen, [TWIN_ROW, "target_gone(now);", "target_later();", TWIN_ROW]);
    }

    #[test]
    fn capital_n_reaches_a_removed_line_that_reads_after_its_neighbours_pair() {
        let seen = walked(&mut searched(REMOVED_BETWEEN, "target"), "N", 3);
        assert_eq!(seen, [TWIN_ROW, "target_later();", "target_gone(now);", TWIN_ROW]);
    }

    #[test]
    fn n_walks_from_an_added_line_that_reads_before_its_neighbours_pair() {
        let seen = walked(&mut searched(ADDED_BEFORE, "target"), "n", 3);
        assert_eq!(seen, ["target_fresh(here);", TWIN_ROW, "target_later();", "target_fresh(here);"]);
    }

    #[test]
    fn capital_n_walks_from_an_added_line_that_reads_before_its_neighbours_pair() {
        let seen = walked(&mut searched(ADDED_BEFORE, "target"), "N", 3);
        assert_eq!(seen, ["target_fresh(here);", "target_later();", TWIN_ROW, "target_fresh(here);"]);
    }

    #[test]
    fn the_count_follows_reading_order_past_a_pair() {
        let mut app = searched(REMOVED_BETWEEN, "target");
        assert_eq!(app.search_count().as_deref(), Some("1/4"));
        press(&mut app, "n");
        assert_eq!(app.search_count().as_deref(), Some("3/4"));
    }

    #[test]
    fn a_peek_leaves_the_side_it_hides_out_of_the_search() {
        let mut app = with_review();
        press(&mut app, ">");
        press(&mut app, "/let");
        app.handle_key(code(KeyCode::Enter));
        let mut seen = vec![app.search_count().unwrap()];
        for _ in 0..2 {
            press(&mut app, "n");
            seen.push(app.search_count().unwrap());
        }
        assert_eq!(seen, ["1/3", "2/3", "3/3"], "the removed `let client` line is hidden, so n skips it");
        assert!(text_here(&app).contains("let response"), "{}", text_here(&app));
    }

    /// The pane open on the MR's own thread, the diff's cursor on the header, one more thread on added line 13.
    fn beside_the_mr_thread() -> App {
        let mut app = on_the_mr_thread();
        let threads = discussions().into_iter().chain([thread_on_line_13("beef", 1)]).collect();
        app.apply(Incoming::Discussions { key: mr_key(), discussions: threads });
        app.focus = Focus::Review;
        app
    }

    fn row_and_pane(app: &App) -> (Option<&Row>, Option<Place>) {
        (app.open.as_ref().unwrap().row(), listed_place(app))
    }

    const AT_ADDED_LINE_13: Place = Place::Line { file: 0, new: Some(13), old: None };

    #[test]
    fn enter_on_a_text_search_takes_the_pane_to_the_thread_of_the_line() {
        let mut app = beside_the_mr_thread();
        type_text(&mut app, "/Client::with_key");
        assert_eq!(row_and_pane(&app), (Some(&ADDED_LINE_13), Some(AT_ADDED_LINE_13)));
    }

    #[test]
    fn enter_on_a_file_and_line_takes_the_pane_to_the_thread_of_the_line() {
        let mut app = beside_the_mr_thread();
        type_text(&mut app, "/charge.rs:13");
        assert_eq!(row_and_pane(&app), (Some(&ADDED_LINE_13), Some(AT_ADDED_LINE_13)));
    }

    #[test]
    fn enter_on_a_range_of_lines_takes_the_pane_to_the_thread_of_its_first_line() {
        let mut app = beside_the_mr_thread();
        type_text(&mut app, "/charge.rs:13-14");
        assert_eq!(row_and_pane(&app), (Some(&ADDED_LINE_13), Some(AT_ADDED_LINE_13)));
    }

    #[test]
    fn enter_on_a_line_with_no_thread_keeps_what_the_pane_shows() {
        let mut app = beside_the_mr_thread();
        type_text(&mut app, "/charge.rs:14");
        assert_eq!(row_and_pane(&app), (Some(&Row::Line { file: 0, hunk: 0, index: 3 }), Some(Place::Mr)));
    }

    #[test]
    fn typing_a_search_keeps_what_the_pane_shows() {
        let mut app = beside_the_mr_thread();
        press(&mut app, "/Client::with_key");
        assert_eq!(row_and_pane(&app), (Some(&ADDED_LINE_13), Some(Place::Mr)));
    }

    #[test]
    fn esc_while_typing_a_search_keeps_what_the_pane_shows() {
        let mut app = beside_the_mr_thread();
        press(&mut app, "/Client::with_key");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(row_and_pane(&app), (Some(&Row::Header), Some(Place::Mr)));
    }
}

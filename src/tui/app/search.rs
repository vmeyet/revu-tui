//! `/` in the diff: find text anywhere in the MR, in folded files and hunks too, and `n` `N` to
//! walk the matches; a match inside a fold opens it, as vim's search does.
//! `charge.rs:70` or `charge.rs:70-84`, text the diff does not hold but whose path it does, goes to those lines.
use super::{App, Open, Toast};
use crate::act::Act;
use crate::review::{Review, Row};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::ops::RangeInclusive;
use vtui::toward::Toward;

/// What `/` looks for; `typing` while the line at the bottom takes the keys, `from` the row the
/// search started on, where `esc` puts the cursor back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Search {
    pub(crate) query: String,
    pub(crate) typing: bool,
    from: usize,
    /// Its last `enter`, `n` or `N` sought lines of a file, not text.
    on_lines: bool,
    /// The `Open::select_from` of the range it selected, to tell that selection from one made with `V`.
    range_from: Option<usize>,
}

/// Where a match sits: a file's path, or one line of one of its hunks. Ordered as the diff reads:
/// a line's place in its hunk's rows, since a pair can read lines out of their index order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Hit {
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
    fn of_file(file: usize) -> Self {
        Self { file, hunk: None, line: None }
    }
}

/// `charge.rs:70` or `charge.rs:70-84` as typed, so `from` is the higher one in `84-70`; the cursor goes to `from`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileLines<'a> {
    path: &'a str,
    from: u32,
    to: Option<u32>,
}

/// A line of the new side the view can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NewLine {
    hunk: usize,
    index: usize,
    number: u32,
}

impl App {
    /// `/`: the search line opens, empty, where the cursor is.
    pub(super) fn start_search(&mut self) {
        let from = self.open.as_ref().map_or(0, |o| o.selected);
        let range_from = self.search.as_ref().and_then(|search| search.range_from);
        if range_from.is_some() && self.open.as_ref().is_some_and(|open| open.select_from == range_from) {
            self.drop_select();
        }
        self.search = Some(Search { query: String::new(), typing: true, from, on_lines: false, range_from: None });
    }

    pub(super) fn handle_search_key(&mut self, key: KeyEvent) {
        let Some(search) = self.search.clone() else { return };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.cancel_search(&search),
            KeyCode::Enter if search.query.is_empty() => self.search = None,
            KeyCode::Enter => {
                self.search = Some(Search { typing: false, ..search });
                self.start_on_lines();
                if self.matches().is_empty() {
                    self.toast("no match");
                }
                self.settle_on_lines();
            }
            KeyCode::Backspace if search.query.is_empty() => self.cancel_search(&search),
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

    /// `esc` with a search kept: its marks go away.
    pub(super) fn clear_search(&mut self) {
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

    fn sought_lines(&self) -> Option<FileLines<'_>> {
        FileLines::sought(&self.open.as_ref()?.review, &self.search.as_ref()?.query)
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
            let range_from = self.open.as_ref().and_then(|open| open.select_from);
            self.search = self.search.take().map(|search| Search { range_from, ..search });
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
        let start = open.rows.get(search.from).and_then(|row| hit_of(&open.review, row));
        let hits = self.matches();
        let by_file = self.sought_lines().is_some();
        let place = |hit: Hit| if by_file { Hit::of_file(hit.file) } else { hit };
        let first = hits.iter().find(|hit| Some(place(**hit)) >= start).or(hits.first()).copied();
        match first {
            Some(hit) => self.reveal(hit),
            None => self.update_open(|open| open.move_to(search.from)),
        }
    }

    fn cancel_search(&mut self, search: &Search) {
        self.search = None;
        self.update_open(|open| open.move_to(search.from));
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

    /// The file at `index` and its `hunks`, opened where folded.
    fn unfolding(self, index: usize, hunks: impl IntoIterator<Item = usize>) -> Self {
        let Some(file) = self.review.files.get(index) else { return self };
        let path = file.new_path.clone();
        let mut fold = self.review.fold.clone();
        if !fold.file_is_open(&path) {
            fold = fold.toggle_file(&path);
        }
        for hunk in hunks {
            if !fold.hunk_is_open(&path, hunk) {
                fold = fold.toggle_hunk(&path, hunk);
            }
        }
        if fold == self.review.fold { self } else { self.with_fold(fold) }
    }

    /// The selection `V` makes, from the cursor to the one of `lines` closest to `to`; none without lines.
    fn selecting_lines(self, file: usize, lines: &[NewLine], to: u32) -> Self {
        let opened = self.unfolding(file, lines.iter().map(|line| line.hunk));
        let end = lines.iter().min_by_key(|line| line.number.abs_diff(to)).and_then(|line| line.hit(&opened.review, file));
        let select_from = end.and_then(|end| opened.rows.iter().position(|row| shows(row, end)));
        Self { select_from, ..opened }
    }
}

impl<'a> FileLines<'a> {
    /// `query` read as lines of a file: its path matches one of `review`, which does not hold `query` as text.
    fn sought(review: &Review, query: &'a str) -> Option<Self> {
        let in_a_file = |lines: &Self| files_matching(review, lines.path).next().is_some();
        Self::parse(query).filter(in_a_file).filter(|_| text_hits(review, query).is_empty())
    }

    /// A range still missing its end, `charge.rs:70-`, reads as its first line.
    fn parse(query: &'a str) -> Option<Self> {
        let (path, lines) = query.rsplit_once(':')?;
        let (from, to) = lines.split_once('-').unwrap_or((lines, ""));
        let to = if to.is_empty() { None } else { Some(line_number(to)?) };
        Some(Self { path, from: line_number(from)?, to })
    }

    fn range(&self) -> RangeInclusive<u32> {
        let to = self.to.unwrap_or(self.from);
        self.from.min(to)..=self.from.max(to)
    }

    /// The lines sought that the view shows of `file`.
    fn held(&self, review: &Review, file: usize) -> Vec<NewLine> {
        let range = self.range();
        new_lines(review, file).filter(|line| range.contains(&line.number)).collect()
    }

    /// The line of `file` closest to `from`, one of the lines sought before any other.
    fn nearest(&self, review: &Review, file: usize) -> Option<NewLine> {
        let range = self.range();
        let distance_to_range = |number: u32| range.start().saturating_sub(number).max(number.saturating_sub(*range.end()));
        new_lines(review, file).min_by_key(|line| (distance_to_range(line.number), line.number.abs_diff(self.from)))
    }

    fn hit(&self, review: &Review, file: usize) -> Hit {
        self.nearest(review, file).and_then(|line| line.hit(review, file)).unwrap_or(Hit::of_file(file))
    }

    /// What to tell the reader when `held`, the lines sought that the view shows, are not all of them.
    fn warning(&self, held: &[NewLine], nearest: Option<NewLine>) -> Option<String> {
        if held.len() >= self.range().count() {
            return None;
        }
        let label = self.to.map_or_else(|| format!("line {}", self.from), |to| format!("{}-{to}", self.from));
        Some(match nearest {
            Some(_) if !held.is_empty() => format!("{label} is only partly in the diff"),
            Some(line) => format!("{label} is not in the diff · nearest is {}", line.number),
            None => format!("{label} is not in the diff"),
        })
    }
}

impl NewLine {
    fn hit(&self, review: &Review, file: usize) -> Option<Hit> {
        line_hits(review, file, self.hunk, &[self.index]).pop()
    }
}

fn new_lines(review: &Review, file: usize) -> impl Iterator<Item = NewLine> {
    let hunks = review.files.get(file).into_iter().flat_map(|file| file.hunks.iter().enumerate());
    hunks.flat_map(|(hunk, parsed)| {
        let shown = parsed.lines.iter().enumerate().filter(|(_, line)| review.shows_line(line));
        shown.filter_map(move |(index, line)| line.new.map(|number| NewLine { hunk, index, number }))
    })
}

/// Digits alone: `parse` would also take the `+` of code like `x:+1`.
fn line_number(text: &str) -> Option<u32> {
    text.parse().ok().filter(|_| text.bytes().all(|b| b.is_ascii_digit()))
}

/// Every match in the MR, in reading order. A query the diff does not hold as text, `charge.rs:70` or its start
/// `charge.rs:`, finds one place in each file its path matches.
fn hits(review: &Review, query: &str) -> Vec<Hit> {
    let found = text_hits(review, query);
    if !found.is_empty() {
        return found;
    }
    match (FileLines::parse(query), query.strip_suffix(':')) {
        (Some(lines), _) => files_matching(review, lines.path).map(|file| lines.hit(review, file)).collect(),
        (None, Some(path)) => files_matching(review, path).map(Hit::of_file).collect(),
        (None, None) => found,
    }
}

/// The file at exactly `path`, else every file whose path holds it.
fn files_matching(review: &Review, path: &str) -> impl Iterator<Item = usize> {
    let exact = review.files.iter().position(|file| file.new_path == path);
    let matching = move |index: &usize| exact.map_or_else(|| finds(&review.files[*index].new_path, path), |exact| exact == *index);
    (0..review.files.len()).filter(matching)
}

/// A file's path first, then the lines the view can show.
fn text_hits(review: &Review, query: &str) -> Vec<Hit> {
    let mut found = vec![];
    for (f, file) in review.files.iter().enumerate() {
        if finds(&file.new_path, query) {
            found.push(Hit::of_file(f));
        }
        let holding_a_match = file.hunks.iter().enumerate().filter(|(_, hunk)| hunk.lines.iter().any(|line| finds(&line.text, query)));
        for (h, hunk) in holding_a_match {
            let reading = review.lines_in_reading_order(f, h, hunk);
            let matching = reading.into_iter().enumerate().filter(|&(_, index)| finds(&hunk.lines[index].text, query));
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

fn line_hits(review: &Review, file: usize, hunk: usize, lines: &[usize]) -> Vec<Hit> {
    let reading = review.files.get(file).and_then(|f| f.hunks.get(hunk)).map_or(vec![], |h| review.lines_in_reading_order(file, hunk, h));
    let read_at = |index: usize| reading.iter().position(|&line| line == index).map(|read_at| HitLine { read_at, index });
    lines.iter().filter_map(|&index| read_at(index)).map(|line| Hit { file, hunk: Some(hunk), line: Some(line) }).collect()
}

fn shows(row: &Row, hit: Hit) -> bool {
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

/// Smart case, as vim's `smartcase`: all lowercase matches any case, a capital asks for the exact one.
fn finds(text: &str, query: &str) -> bool {
    !query.is_empty() && (if exact_case(query) { text.contains(query) } else { text.to_lowercase().contains(&query.to_lowercase()) })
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
    let same = |a: char, b: char| if exact_case(query) { a == b } else { a.to_lowercase().eq(b.to_lowercase()) };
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
    use crate::tui::app::test_support::*;
    use ratatui::style::Modifier;

    #[test]
    fn a_hit_in_a_file_the_review_lacks_leaves_the_open_mr_as_it_was() {
        let open = Open::new(fixture::key(), crate::review::tests::review(), None);
        assert_eq!(open.clone().revealing(Hit { file: 99, hunk: None, line: None }), open);
    }

    #[test]
    fn smart_case_matches_any_case_until_a_capital_is_typed() {
        assert!(finds("let Client = x", "client"));
        assert!(finds("let client = x", "client"));
        assert!(!finds("let client = x", "Client"));
        assert!(!finds("anything", ""));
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

    /// What the row under the cursor reads: a line's text (the new side of a pair), or a file's path.
    fn text_here(app: &App) -> String {
        let open = app.open.as_ref().unwrap();
        let files = &open.review.files;
        match open.row().unwrap() {
            Row::Line { file, hunk, index } => files[*file].hunks[*hunk].lines[*index].text.clone(),
            Row::Pair { file, hunk, removed, added } => {
                let lines = &files[*file].hunks[*hunk].lines;
                format!("{} / {}", lines[*removed].text, lines[*added].text)
            }
            Row::File { index, .. } => files[*index].new_path.clone(),
            other => format!("{other:?}"),
        }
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

    fn file_of(path: &str, diff: &str) -> DiffFile {
        DiffFile { diff: diff.into(), old_path: path.into(), new_path: path.into(), ..DiffFile::default() }
    }

    /// `src/pay/charge.rs` holds new lines 1-30 and 71-100, `src/pay/mod.rs` line 1 and `src/queue/mod.rs` line 7.
    fn with_three_files() -> App {
        let lines = |from: usize| (from..from + 30).map(|i| format!("+    let step_{i} = {i};\n")).collect::<String>();
        let charge = format!("@@ -0,0 +1,30 @@ fn charge\n{}@@ -40,0 +71,30 @@ fn refund\n{}", lines(1), lines(71));
        let files = [
            file_of("src/pay/charge.rs", &charge),
            file_of("src/pay/mod.rs", "@@ -1 +1 @@\n-a\n+b\n"),
            file_of("src/queue/mod.rs", "@@ -7 +7 @@\n-a\n+b\n"),
        ];
        with_opened(Review::new(mr(), &files, vec![], &[]))
    }

    fn pasted(mut app: App, query: &str) -> App {
        press(&mut app, "/");
        app.handle_paste(query);
        app
    }

    fn entered(app: App, query: &str) -> App {
        let mut app = pasted(app, query);
        app.handle_key(code(KeyCode::Enter));
        app
    }

    /// The new-side lines a comment on the selection covers; none without one.
    fn selected_lines(app: &App) -> Option<(u32, u32)> {
        app.open.as_ref()?.select_from?;
        let position = app.position_here()?;
        Some((position.start.unwrap_or(position.line).new?, position.line.new?))
    }

    fn path_here(app: &App) -> String {
        let open = app.open.as_ref().unwrap();
        open.review.files[open.row().and_then(Row::file).unwrap()].new_path.clone()
    }

    #[test]
    fn a_file_and_line_put_the_cursor_on_that_new_line() {
        let app = entered(with_three_files(), "src/pay/charge.rs:75");
        assert_eq!((app.cursor_line(), app.search_count().as_deref()), (Some(75), Some("1/1")));
        assert_eq!((selected_lines(&app), app.live_toast()), (None, None));
    }

    #[test]
    fn a_file_and_line_open_the_folds_they_sit_in() {
        let mut app = with_three_files();
        app.update_open(|open| {
            let fold = open.review.fold.toggle_file("src/pay/charge.rs").toggle_hunk("src/pay/charge.rs", 1);
            open.with_fold(fold)
        });
        assert_eq!(pasted(app, "charge.rs:75").cursor_line(), Some(75));
    }

    #[test]
    fn a_range_is_selected_once_entered() {
        let app = entered(with_three_files(), "charge.rs:75-84");
        assert_eq!((app.cursor_line(), selected_lines(&app), app.live_toast()), (Some(75), Some((75, 84)), None));
    }

    #[test]
    fn a_range_being_typed_selects_nothing_and_says_nothing() {
        let app = pasted(with_three_files(), "charge.rs:60-75");
        assert_eq!((app.cursor_line(), selected_lines(&app), app.live_toast()), (Some(71), None, None));
    }

    #[test]
    fn esc_on_a_typed_range_goes_back_without_a_selection() {
        let app = with_three_files();
        let start = app.open.as_ref().unwrap().selected;
        let mut app = pasted(app, "charge.rs:75-84");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.open.as_ref().unwrap().selected, selected_lines(&app)), (start, None));
    }

    #[test]
    fn a_reversed_range_selects_the_same_lines_with_the_cursor_on_its_first_number() {
        let app = entered(with_three_files(), "charge.rs:84-75");
        assert_eq!((app.cursor_line(), selected_lines(&app)), (Some(84), Some((75, 84))));
    }

    #[test]
    fn a_line_out_of_the_diff_goes_to_the_nearest_one_and_the_search_line_says_so() {
        let mut app = entered(with_three_files(), "charge.rs:60");
        assert_eq!(app.cursor_line(), Some(71));
        let screen = render(&mut app, 150, 30);
        assert!(screen.contains("line 60 is not in the diff · nearest is 71"), "{screen}");
    }

    #[test]
    fn a_range_partly_in_the_diff_selects_that_part_and_says_so() {
        let app = entered(with_three_files(), "charge.rs:60-75");
        assert_eq!((app.cursor_line(), selected_lines(&app)), (Some(71), Some((71, 75))));
        assert_eq!(toast(&app), "60-75 is only partly in the diff");
    }

    #[test]
    fn a_range_prefers_a_line_it_holds_to_a_closer_one_outside() {
        let app = entered(with_three_files(), "charge.rs:32-72");
        assert_eq!((app.cursor_line(), selected_lines(&app)), (Some(71), Some((71, 72))));
    }

    #[test]
    fn a_range_out_of_the_diff_only_moves_to_the_nearest_line() {
        let app = entered(with_three_files(), "charge.rs:40-50");
        assert_eq!((app.cursor_line(), selected_lines(&app)), (Some(30), None));
        assert_eq!(toast(&app), "40-50 is not in the diff · nearest is 30");
    }

    #[test]
    fn a_range_over_two_folded_hunks_opens_both() {
        let mut app = with_three_files();
        app.update_open(|open| {
            let fold = open.review.fold.toggle_hunk("src/pay/charge.rs", 0).toggle_hunk("src/pay/charge.rs", 1);
            open.with_fold(fold)
        });
        assert_eq!(selected_lines(&entered(app, "charge.rs:29-72")), Some((29, 72)));
    }

    #[test]
    fn a_file_without_lines_takes_the_cursor_on_its_row() {
        let app = entered(with_review_of("logo.png", ""), "logo.png:3-5");
        assert_eq!((text_here(&app).as_str(), selected_lines(&app)), ("logo.png", None));
        assert_eq!(toast(&app), "3-5 is not in the diff");
    }

    #[test]
    fn n_walks_the_files_a_path_matches() {
        let mut app = entered(with_three_files(), "mod.rs:7");
        assert_eq!((path_here(&app).as_str(), app.search_count().as_deref()), ("src/pay/mod.rs", Some("1/2")));
        press(&mut app, "n");
        assert_eq!((path_here(&app).as_str(), app.search_count().as_deref()), ("src/queue/mod.rs", Some("2/2")));
    }

    #[test]
    fn n_moves_the_selection_to_the_range_of_the_next_file() {
        let mut app = entered(with_three_files(), "mod.rs:1-7");
        assert_eq!(selected_lines(&app), Some((1, 1)));
        press(&mut app, "n");
        assert_eq!((path_here(&app).as_str(), selected_lines(&app)), ("src/queue/mod.rs", Some((7, 7))));
    }

    #[test]
    fn a_half_typed_reference_keeps_the_file_found() {
        let mut app = with_three_files();
        press(&mut app, "/queue/mod.rs");
        for typed in [":", "7", "-", "9"] {
            press(&mut app, typed);
            assert_eq!(path_here(&app), "src/queue/mod.rs", "after {typed}");
        }
    }

    #[test]
    fn a_line_typed_from_inside_a_matching_file_stays_in_the_file_its_path_found() {
        let mut app = entered(with_three_files(), "pay/mod.rs:1");
        press(&mut app, "/mod.rs");
        assert_eq!(path_here(&app), "src/queue/mod.rs");
        press(&mut app, ":1");
        assert_eq!(path_here(&app), "src/queue/mod.rs");
    }

    #[test]
    fn text_with_a_colon_finds_nothing_when_neither_the_text_nor_a_path_matches() {
        assert_eq!(entered(with_three_files(), "foo:70").live_toast().map(|t| t.text.as_str()), Some("no match"));
    }

    #[test]
    fn text_the_diff_holds_is_found_as_text_even_when_a_path_matches_before_its_colon() {
        for query in ["port:", "port:80"] {
            let app = entered(with_review_of("src/transport.rs", "@@ -0,0 +1,2 @@\n+a\n+port:80\n"), query);
            assert_eq!((text_here(&app).as_str(), app.search_count().as_deref()), ("port:80", Some("1/1")), "{query}");
            assert_eq!(app.live_toast(), None, "{query}");
        }
    }

    #[test]
    fn only_plain_digits_after_the_colon_name_lines() {
        for text in ["a.rs", "a.rs:", "a.rs:+7", "a.rs:7-b", "a.rs:-7", "a.rs:7-8-9", "a.rs:99999999999"] {
            assert_eq!(FileLines::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_range_starting_on_the_new_half_of_a_side_by_side_pair_is_selected() {
        let mut app = with_review();
        press(&mut app, "D");
        render(&mut app, 200, 30);
        let app = entered(app, "charge.rs:13-14");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Pair { .. })), "{}", text_here(&app));
        assert_eq!((selected_lines(&app), app.search_count().as_deref()), (Some((13, 14)), Some("1/1")));
    }

    #[test]
    fn a_file_and_line_are_found_in_the_diff_of_one_commit() {
        let app = entered(with_commit_diff(), "round.rs:8");
        assert_eq!((path_here(&app).as_str(), app.cursor_line()), ("src/pay/round.rs", Some(8)));
    }

    #[test]
    fn n_onto_a_line_the_diff_holds_drops_the_warning_of_the_file_before() {
        let mut app = entered(with_three_files(), "mod.rs:7");
        assert_eq!(toast(&app), "line 7 is not in the diff · nearest is 1");
        press(&mut app, "n");
        assert_eq!((app.cursor_line(), app.live_toast()), (Some(7), None));
    }

    #[test]
    fn a_line_the_diff_holds_drops_the_warning_of_the_search_before() {
        let app = entered(entered(with_three_files(), "charge.rs:60"), "charge.rs:75");
        assert_eq!((app.cursor_line(), app.live_toast()), (Some(75), None));
    }

    #[test]
    fn the_next_search_drops_the_range_the_kept_one_selected() {
        for query in ["charge.rs:10", "queue/mod.rs:7", "step_90"] {
            let app = entered(entered(with_three_files(), "charge.rs:75-84"), query);
            assert_eq!(app.open.unwrap().select_from, None, "{query}");
        }
    }

    #[test]
    fn a_text_search_extends_a_selection_made_by_hand_even_after_a_range() {
        let mut app = entered(with_three_files(), "charge.rs:75-84");
        press(&mut app, "V");
        assert_eq!(selected_lines(&entered(app, "step_90")), Some((75, 90)));
    }

    #[test]
    fn an_exact_path_wins_over_the_paths_that_hold_it() {
        let files = ["crates/a/src/lib.rs", "src/lib.rs"].map(|path| file_of(path, "@@ -70 +70 @@\n-a\n+b\n"));
        for query in ["src/lib.rs:", "src/lib.rs:70"] {
            let app = entered(with_opened(Review::new(mr(), &files, vec![], &[])), query);
            assert_eq!((path_here(&app).as_str(), app.search_count().as_deref()), ("src/lib.rs", Some("1/1")), "{query}");
        }
    }

    #[test]
    fn a_range_on_a_local_diff_only_moves_and_still_warns() {
        let app = entered(local_opened(local_mr(0, "bbbb"), &[file_of("a.rs", "@@ -0,0 +1,2 @@\n+a\n+b\n")]), "a.rs:2-5");
        assert_eq!((app.cursor_line(), app.open.as_ref().unwrap().select_from), (Some(2), None));
        assert_eq!(toast(&app), "2-5 is only partly in the diff");
    }
}

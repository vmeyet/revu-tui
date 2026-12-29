//! The diff laid out again, after a refresh, a fold or another view of it: every row the reader was on is found again.
use super::follow::Bookmark;
use super::search::SearchStart;
use super::selection::{end_of_selection, hunks_unchanged};
use super::{Open, SelectionStart};
use crate::review::{File, Review, Row};
use std::sync::Arc;

impl Open {
    /// The review changed by `change` and laid out again, the cursor kept on what it pointed at: the same file by
    /// its path, whatever files came or went before it, and the same note or draft, in the pane too; once that file is
    /// gone, the nearest row of a file.
    /// The row a search started on moves the same way; a selection stays only while both its ends still show,
    /// in files whose hunks did not change.
    pub(super) fn relaid(self, change: impl FnOnce(Review) -> Review) -> Self {
        let before = Arc::clone(&self.review.files);
        let cursor = self.bookmark(self.selected);
        let selection = self.select_from.and_then(|start| self.bookmark(start.row));
        let search = self.search_from.as_ref().and_then(|from| self.bookmark(from.row));
        let pane = self.pane_stops();
        let review = change(self.review);
        let rows = review.rows();
        let moved = |bookmark: &Option<Bookmark>| bookmark.as_ref()?.row_in(&review, &rows);
        let closest =
            |bookmark, at| moved(bookmark).and_then(|row| find_again(&review, &rows, &row)).unwrap_or_else(|| nearest_of_a_file(&rows, at));
        let same_hunks = |row: &Row| hunks_unchanged(&before, &review.files, row);
        let still_shown = |bookmark| moved(bookmark).filter(same_hunks).and_then(|row| end_of_selection(&rows, &row));
        let ends = still_shown(&selection).zip(still_shown(&cursor));
        let select_from = self.select_from.zip(ends).map(|(start, (row, _))| SelectionStart { row, ..start });
        let selected = ends.map_or_else(|| closest(&cursor, self.selected), |(_, cursor)| cursor);
        let search_from = self.search_from.map(|from| SearchStart { row: closest(&search, from.row), ..from });
        Self { review, rows, selected, select_from, search_from, ..self }.with_pane_followed(pane)
    }
}

/// A row still names the same thing once folds changed, even if its `open` flag flipped.
pub(super) fn same_place(before: &Row, after: &Row) -> bool {
    match (before, after) {
        (Row::File { index: was, .. }, Row::File { index: is, .. }) => was == is,
        (Row::Hunk { file: file_was, index: was, .. }, Row::Hunk { file: file_is, index: is, .. }) => file_was == file_is && was == is,
        (Row::Pair { file, hunk, removed, added }, Row::Line { file: line_file, hunk: line_hunk, index })
        | (Row::Line { file: line_file, hunk: line_hunk, index }, Row::Pair { file, hunk, removed, added }) => {
            file == line_file && hunk == line_hunk && (index == removed || index == added)
        }
        // The unchanged lines between two hunks belong to either one, by how many lines each shows.
        (Row::Context { file: file_was, new: was, .. }, Row::Context { file: file_is, new: is, .. }) => file_was == file_is && was == is,
        _ => before == after,
    }
}

/// `row` as it reads over the files `after`, its file found by path; `None` once that file is gone.
pub(super) fn row_after_refresh(row: &Row, before: &[File], after: &[File]) -> Option<Row> {
    let Some(file) = row.file() else { return Some(row.clone()) };
    let path = &before.get(file)?.new_path;
    after.iter().position(|f| f.new_path == *path).map(|moved| row.in_file(moved))
}

/// The row of a file closest to `at`, later ones first; `at` kept in range when no row has a file.
fn nearest_of_a_file(rows: &[Row], at: usize) -> usize {
    let at = at.min(rows.len().saturating_sub(1));
    let of_a_file = |r: &Row| r.file().is_some();
    let after = rows.iter().skip(at).position(of_a_file).map(|ahead| at + ahead);
    after.or_else(|| rows.iter().rposition(of_a_file)).unwrap_or(at)
}

/// Where `row` sits in `rows`: itself or its pair, a thread row that went the stop before it or its line, the hunk it
/// sat in, else its file's own row.
pub(super) fn find_again(review: &Review, rows: &[Row], row: &Row) -> Option<usize> {
    let hunk = row.hunk();
    let in_hunk = |r: &Row| hunk.is_some() && matches!(r, Row::Hunk { .. }) && r.hunk() == hunk;
    let file_row = |r: &Row| matches!(r, Row::File { .. }) && r.file() == row.file();
    let same = rows.iter().position(|r| same_place(r, row));
    same.or_else(|| before_stop(review, rows, row)).or_else(|| rows.iter().position(in_hunk)).or_else(|| rows.iter().position(file_row))
}

/// The last row of the line a thread row hangs under that comes before its stop.
fn before_stop(review: &Review, rows: &[Row], row: &Row) -> Option<usize> {
    let Row::Thread { stop, .. } = row else { return None };
    let place = review.place_of(row);
    let later = |r: &Row| matches!(r, Row::Thread { stop: other, .. } if other >= stop);
    rows.iter().rposition(|r| !later(r) && review.place_of(r) == place)
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    fn one_line(path: &str) -> DiffFile {
        DiffFile { diff: "@@ -1 +1 @@\n-old\n+new\n".into(), old_path: path.into(), new_path: path.into(), ..DiffFile::default() }
    }

    fn opened_on(paths: &[&str]) -> App {
        with_opened(Review::new(mr(), &paths.iter().map(|path| one_line(path)).collect::<Vec<_>>(), vec![], &[]))
    }

    fn refreshed_to(app: &mut App, paths: &[&str]) {
        let files: Vec<DiffFile> = paths.iter().map(|path| one_line(path)).collect();
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(Review::new(mr(), &files, vec![], &[])), cached: None });
    }

    fn file_under_cursor(app: &App) -> Option<String> {
        let open = app.open.as_ref().unwrap();
        open.row().and_then(Row::file).map(|file| open.review.files[file].new_path.clone())
    }

    #[test]
    fn a_refresh_adding_a_file_before_the_cursor_keeps_it_on_its_file() {
        let mut app = opened_on(&["b.rs", "c.rs"]);
        app.review_jump_to(|row| matches!(row, Row::File { index: 1, .. }));
        refreshed_to(&mut app, &["a.rs", "b.rs", "c.rs"]);
        assert_eq!(file_under_cursor(&app).as_deref(), Some("c.rs"));
    }

    #[test]
    fn a_refresh_removing_a_file_before_the_cursor_keeps_it_on_its_file() {
        let mut app = opened_on(&["a.rs", "b.rs", "c.rs"]);
        app.review_jump_to(|row| matches!(row, Row::File { index: 2, .. }));
        refreshed_to(&mut app, &["b.rs", "c.rs"]);
        assert_eq!(file_under_cursor(&app).as_deref(), Some("c.rs"));
    }

    #[test]
    fn a_refresh_that_folds_the_cursors_line_away_lands_on_its_file_and_not_a_gap() {
        let mut app = opened_on(&["b.rs", "c.rs"]);
        app.review_jump_to(|row| matches!(row, Row::File { index: 0, .. }));
        press(&mut app, "zv");
        app.review_jump_to(|row| matches!(row, Row::File { index: 1, .. }));
        press(&mut app, "\r");
        refreshed_to(&mut app, &["a.rs", "b.rs", "c.rs"]);
        assert_ne!(app.open.as_ref().unwrap().row(), Some(&Row::Gap));
        assert_eq!(file_under_cursor(&app).as_deref(), Some("c.rs"));
    }

    #[test]
    fn a_refresh_that_drops_the_cursors_file_lands_on_the_nearest_row_of_a_file() {
        let mut app = opened_on(&["a.rs", "b.rs", "c.rs"]);
        app.review_jump_to(|row| matches!(row, Row::File { index: 2, .. }));
        refreshed_to(&mut app, &["a.rs", "b.rs"]);
        assert!(file_under_cursor(&app).is_some(), "{:?}", app.open.as_ref().unwrap().row());
    }
}

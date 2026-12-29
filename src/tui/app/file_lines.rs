//! The lines of a file that `/` goes to, found among the lines the diff shows.
use super::search::{Hit, line_hits, shows};
use super::selection::SelectedBy;
use super::{Open, SelectionStart};
use crate::review::Review;
use std::ops::RangeInclusive;

/// The lines of `charge.rs:70` or `charge.rs:70-84` as typed, so `from` is the higher one in `84-70`; the cursor goes to `from`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FileLines {
    from: u32,
    pub(super) to: Option<u32>,
}

/// A line of the new side the view can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NewLine {
    hunk: usize,
    index: usize,
    number: u32,
}

impl Open {
    /// A selection as `V` makes it, but the search's own, from the cursor to the one of `lines` closest to `to`; none without lines.
    pub(super) fn selecting_lines(self, file: usize, lines: &[NewLine], to: u32) -> Self {
        let opened = self.unfolding(file, &lines.iter().map(|line| line.hunk).collect::<Vec<_>>());
        let end = lines.iter().min_by_key(|line| line.number.abs_diff(to)).and_then(|line| line.hit(&opened.review, file));
        let row = end.and_then(|end| opened.rows.iter().position(|row| shows(row, end)));
        Self { select_from: row.map(|row| SelectionStart { row, by: SelectedBy::Search }), ..opened }
    }
}

impl FileLines {
    /// The numbers as written; a range still missing its end, `to` empty, reads as its first line.
    pub(super) fn between(from: &str, to: &str) -> Option<Self> {
        let to = if to.is_empty() { None } else { Some(line_number(to)?) };
        Some(Self { from: line_number(from)?, to })
    }

    fn range(&self) -> RangeInclusive<u32> {
        let to = self.to.unwrap_or(self.from);
        self.from.min(to)..=self.from.max(to)
    }

    /// The lines sought that the view shows of `file`.
    pub(super) fn held(&self, review: &Review, file: usize) -> Vec<NewLine> {
        let range = self.range();
        new_lines(review, file).filter(|line| range.contains(&line.number)).collect()
    }

    /// The line of `file` closest to `from`, one of the lines sought before any other.
    pub(super) fn nearest(&self, review: &Review, file: usize) -> Option<NewLine> {
        let range = self.range();
        let distance_to_range = |number: u32| range.start().saturating_sub(number).max(number.saturating_sub(*range.end()));
        new_lines(review, file).min_by_key(|line| (distance_to_range(line.number), line.number.abs_diff(self.from)))
    }

    pub(super) fn hit(&self, review: &Review, file: usize) -> Hit {
        self.nearest(review, file).and_then(|line| line.hit(review, file)).unwrap_or(Hit::of_file(file))
    }

    /// What to tell the reader when `held`, the lines sought that the view shows, are not all of them.
    pub(super) fn warning(&self, held: &[NewLine], nearest: Option<NewLine>) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::fold::Fold;
    use crate::tui::app::test_support::*;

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
            let fold = open.review.fold.with_file("src/pay/charge.rs", Fold::Closed).with_hunk("src/pay/charge.rs", 1, Fold::Closed);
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
    fn a_reference_is_read_as_people_tools_and_agents_write_it() {
        for (query, selected) in [
            ("`charge.rs:75-84`", Some((75, 84))),
            ("(charge.rs:75)", None),
            ("charge.rs:75,", None),
            ("charge.rs:75:12", None),
            ("charge.rs#L75-L84", Some((75, 84))),
            ("charge.rs#L75", None),
            ("@src/pay/charge.rs#L75-84", Some((75, 84))),
            ("/Users/nina/widgets/src/pay/charge.rs:75", None),
            ("./src/pay/charge.rs:75", None),
            ("b/src/pay/charge.rs:75", None),
            ("charge.rs:75–84", Some((75, 84))),
            ("see `charge.rs:75-84` please", Some((75, 84))),
        ] {
            let app = entered(with_three_files(), query);
            assert_eq!((path_here(&app).as_str(), app.cursor_line()), ("src/pay/charge.rs", Some(75)), "{query}");
            assert_eq!((selected_lines(&app), app.live_toast()), (selected, None), "{query}");
        }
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
            let fold = open.review.fold.with_hunk("src/pay/charge.rs", 0, Fold::Closed).with_hunk("src/pay/charge.rs", 1, Fold::Closed);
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
    fn n_walks_the_files_a_reference_in_a_sentence_names() {
        let mut app = entered(with_three_files(), "see `mod.rs#L1-L7` please");
        assert_eq!((path_here(&app).as_str(), app.search_count().as_deref()), ("src/pay/mod.rs", Some("1/2")));
        press(&mut app, "n");
        assert_eq!((path_here(&app).as_str(), selected_lines(&app)), ("src/queue/mod.rs", Some((7, 7))));
    }

    #[test]
    fn a_sentence_the_diff_holds_is_found_as_text() {
        for query in ["see `a.rs:1` please", "(a.rs:1)", "a.rs#L1"] {
            let app = entered(with_review_of("a.rs", &format!("@@ -0,0 +1,2 @@\n+a\n+{query}\n")), query);
            assert_eq!((text_here(&app).as_str(), app.search_count().as_deref()), (query, Some("1/1")));
        }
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
        for rest in [":7-9", ":7–9", ":7:12:", ":7, please", "#L7-L9", "#L7-9"] {
            let mut app = with_three_files();
            press(&mut app, "/queue/mod.rs");
            for typed in rest.chars() {
                press(&mut app, &typed.to_string());
                let query = &app.search.as_ref().unwrap().query;
                assert_eq!((path_here(&app).as_str(), selected_lines(&app), app.live_toast()), ("src/queue/mod.rs", None, None), "{query}");
            }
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
    fn a_selection_made_by_hand_on_the_far_end_of_a_range_outlives_the_next_search() {
        let mut app = entered(with_three_files(), "charge.rs:75-84");
        press(&mut app, "jjjjjjjjjV");
        assert_eq!(selected_lines(&entered(app, "step_90")), Some((84, 90)));
    }

    #[test]
    fn the_next_search_drops_a_range_the_cursor_has_moved_in() {
        let mut app = entered(with_three_files(), "charge.rs:75-84");
        press(&mut app, "jj");
        assert_eq!(selected_lines(&app), Some((77, 84)));
        assert_eq!(selected_lines(&entered(app, "step_90")), None);
    }

    #[test]
    fn esc_on_a_kept_search_drops_the_range_it_selected() {
        let mut app = entered(with_three_files(), "charge.rs:75-84");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.search.is_none(), selected_lines(&app), app.cursor_line()), (true, None, Some(75)));
    }

    #[test]
    fn esc_on_a_kept_search_leaves_a_selection_made_by_hand() {
        let mut app = entered(with_three_files(), "charge.rs:75-84");
        press(&mut app, "Vj");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.search.is_none(), selected_lines(&app)), (true, Some((75, 76))));
    }

    #[test]
    fn a_range_selected_before_a_search_in_a_commit_goes_with_the_next_search_on_the_mr() {
        let mut app = entered(with_review(), "charge.rs:13-14");
        let head = app.open.as_ref().unwrap().review.mr.refs.head.clone();
        press(&mut app, "L");
        app.apply(Incoming::Commits { key: mr_key(), head, commits: commits() });
        press(&mut app, "G");
        let asked = app.handle_key(code(KeyCode::Enter));
        app.apply(commit_diff_of(&asked));
        let mut app = entered(app, "half_up");
        assert!(app.reads_a_commit() && text_here(&app).contains("half_up"), "{}", text_here(&app));
        press_keys(&mut app, &[code(KeyCode::Esc), code(KeyCode::Esc)]);
        assert_eq!((app.reads_a_commit(), selected_lines(&app)), (false, Some((13, 14))));
        app.focus = Focus::Review;
        assert_eq!(selected_lines(&entered(app, "audit")), None);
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
    fn a_range_on_a_local_diff_selects_its_lines_and_still_warns() {
        let app = entered(local_opened(local_mr(0, "bbbb"), &[file_of("a.rs", "@@ -0,0 +1,2 @@\n+a\n+b\n")]), "a.rs:2-5");
        assert_eq!((app.cursor_line(), selected_lines(&app)), (Some(2), Some((2, 2))));
        assert_eq!(toast(&app), "2-5 is only partly in the diff");
    }

    #[test]
    fn lines_read_around_a_hunk_leave_the_selection_on_its_lines() {
        let mut app = entered(with_three_files(), "charge.rs:75-77");
        press(&mut app, "=");
        let text: String = (1..=110).map(|n| format!("line {n}\n")).collect();
        app.apply(Incoming::File {
            key: mr_key(),
            path: "src/pay/charge.rs".into(),
            sha: "bbbb".into(),
            file: WholeFile::plain(&text).into(),
        });
        assert!(app.open.as_ref().unwrap().rows.iter().any(|row| matches!(row, Row::Context { .. })));
        assert_eq!(selected_lines(&app), Some((75, 77)));
    }

    /// The same MR read again at `head`, with one more file above the others.
    fn refreshed(mut app: App, head: &str) -> App {
        let open = with_three_files().open.unwrap();
        let more = Review::new(mr(), &[file_of("a.rs", "@@ -1 +1 @@\n-a\n+b\n")], vec![], &[]);
        let files = more.files.iter().chain(open.review.files.iter()).cloned().collect();
        let refs = crate::forge::Refs { head: head.into(), ..mr().refs };
        let review = Review { files, mr: Mr { refs, ..mr() }.into(), ..open.review };
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
        app
    }

    #[test]
    fn a_refresh_adding_a_file_above_leaves_the_selection_on_its_lines() {
        let app = refreshed(entered(with_three_files(), "charge.rs:75-77"), "bbbb");
        assert_eq!((path_here(&app).as_str(), selected_lines(&app)), ("src/pay/charge.rs", Some((75, 77))));
    }

    #[test]
    fn a_push_drops_the_selection() {
        let app = refreshed(entered(with_three_files(), "charge.rs:75-77"), "cccc");
        assert_eq!((path_here(&app).as_str(), app.open.unwrap().select_from), ("src/pay/charge.rs", None));
    }

    const TWO_LINES: &str = "@@ -0,0 +1,2 @@\n+one\n+two\n";

    /// `TWO_LINES` selected, then the MR read again at the same head against another base, its file now changed by `diff`.
    fn retargeted(diff: &str) -> App {
        let mut app = entered(with_review_of("a.rs", TWO_LINES), "a.rs:1-2");
        assert_eq!(selected_lines(&app), Some((1, 2)));
        let refs = crate::forge::Refs { base: "dddd".into(), ..mr().refs };
        let review = Review::new(Mr { refs, ..mr() }, &[file_of("a.rs", diff)], vec![], &[]);
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
        app
    }

    #[test]
    fn other_hunks_at_the_same_head_drop_the_selection() {
        let app = retargeted("@@ -0,0 +1,4 @@\n+zero\n+x\n+one\n+two\n");
        assert_eq!(app.open.unwrap().select_from, None);
    }

    #[test]
    fn a_new_base_with_the_same_hunks_keeps_the_selection() {
        assert_eq!(selected_lines(&retargeted(TWO_LINES)), Some((1, 2)));
    }

    #[test]
    fn a_selection_goes_when_a_peek_hides_the_line_at_either_end() {
        for keys in ["jjVj", "jjjVk"] {
            let mut app = with_review_of("a.rs", "@@ -1,2 +1 @@\n-gone\n kept\n");
            press(&mut app, keys);
            assert_eq!(app.open.as_ref().unwrap().selection().count(), 2, "{keys}");
            press(&mut app, ">");
            assert_eq!(app.open.unwrap().select_from, None, "{keys}");
        }
    }

    #[test]
    fn a_selection_ending_on_a_pair_keeps_its_added_line_when_the_pair_splits() {
        for keys in ["Vk", "kVj"] {
            let mut app = with_sum_review();
            press(&mut app, "D");
            walk_to(&mut app, |row| matches!(row, Row::Pair { removed: 5, .. }));
            press(&mut app, keys);
            let before = selected_lines(&app);
            press(&mut app, "D");
            assert_eq!((before, selected_lines(&app)), (Some((4, 5)), Some((4, 5))), "{keys}");
        }
    }

    /// `charge.rs` folded, the cursor on the row of `queue/mod.rs` and `/step_5` typed, which opens `charge.rs`.
    fn typed_over_a_fold() -> App {
        let mut app = with_three_files();
        app.update_open(|open| {
            let fold = open.review.fold.with_file("src/pay/charge.rs", Fold::Closed);
            open.with_fold(fold)
        });
        app.review_jump_to(|row| matches!(row, Row::File { index: 2, .. }));
        press(&mut app, "/step_5");
        assert_eq!(path_here(&app), "src/pay/charge.rs");
        app
    }

    #[test]
    fn esc_goes_back_to_where_the_search_started_after_a_fold_opened_above() {
        let mut app = typed_over_a_fold();
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(text_here(&app), "src/queue/mod.rs");
    }

    #[test]
    fn esc_on_a_reference_typed_or_pasted_gives_back_the_folds_and_the_line_from_before() {
        let ways: [fn(&mut App, &str) -> Vec<Action>; 2] = [press, App::handle_paste];
        for give in ways {
            let mut app = with_three_files();
            app.set_file_fold("src/pay/charge.rs", Fold::Closed);
            app.review_jump_to(|row| matches!(row, Row::File { index: 2, .. }));
            let before = app.open.clone().unwrap();
            press(&mut app, "/");
            give(&mut app, "see `charge.rs#L75-L84`");
            assert_eq!(app.cursor_line(), Some(75));
            app.handle_key(code(KeyCode::Esc));
            let after = app.open.unwrap();
            assert_eq!((after.review.fold, after.selected), (before.review.fold, before.selected));
        }
    }

    #[test]
    fn typing_on_looks_from_where_the_search_started_after_a_fold_opened_above() {
        let mut app = typed_over_a_fold();
        press_keys(&mut app, &[code(KeyCode::Backspace); 5]);
        assert_eq!((app.search.as_ref().unwrap().query.as_str(), text_here(&app).as_str()), ("s", "src/queue/mod.rs"));
    }
}

//! Sticky headers: the file row, and the hunk row under the cursor, stay on top of the diff
//! once they scroll off, so a long file never loses its name.
//! Where the view starts below them is settled here too, after a step and after a jump.
use crate::review::Row;

/// Below this many diff rows sticky headers would eat too much of the view.
pub(crate) const MIN_HEIGHT: usize = 20;

/// The rows kept on top of the diff, as indexes into the review's rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StickyRows {
    pub(crate) file: Option<usize>,
    pub(crate) hunk: Option<usize>,
}

impl StickyRows {
    /// How many screen rows they take.
    pub(crate) fn count(self) -> usize {
        usize::from(self.file.is_some()) + usize::from(self.hunk.is_some())
    }
}

/// The file header owning the top row, when it sits above the view; then the header of the
/// cursor's hunk, when that also sits above the view and the cursor is in the sticky file.
pub(crate) fn sticky_rows(rows: &[Row], scroll: usize, selected: usize) -> StickyRows {
    let Some(file) = (0..=scroll.min(rows.len().saturating_sub(1))).rev().find(|&i| matches!(rows[i], Row::File { .. })) else {
        return StickyRows::default();
    };
    if file >= scroll {
        return StickyRows::default();
    }
    StickyRows { file: Some(file), hunk: hunk_above(rows, file, scroll, selected) }
}

/// Where the view starts once sticky headers take their rows: the cursor always stays below them.
/// A few rounds settle it, since moving the view can change which headers stick.
pub(crate) fn settle(rows: &[Row], scroll: usize, selected: usize, height: usize) -> (usize, StickyRows) {
    let mut scroll = super::super::ui::settle_scroll(scroll, selected, height);
    let mut sticky = sticky_rows(rows, scroll, selected);
    for _ in 0..3 {
        let next = super::super::ui::settle_scroll(scroll, selected, height.saturating_sub(sticky.count()));
        let next_sticky = sticky_rows(rows, next, selected);
        if next == scroll && next_sticky == sticky {
            break;
        }
        (scroll, sticky) = (next, next_sticky);
    }
    (scroll, sticky)
}

/// Where the view starts once the cursor jumped: where it was while the cursor's row and its thread, down to row
/// `last_to_show`, show whole; else with that row a third down, higher when its thread needs the room, at most on top.
/// `room_from` says how many screen rows a view starting on a row has under its sticky headers, `height_of` how many
/// a row takes.
pub(crate) fn scroll_after_jump(
    open: &super::Open,
    last_to_show: usize,
    room_from: impl Fn(usize) -> usize,
    mut height_of: impl FnMut(usize) -> usize,
) -> usize {
    let room_now = room_from(open.scroll);
    let may_fit = open.scroll <= open.selected && last_to_show - open.scroll < room_now;
    if may_fit && (open.scroll..=last_to_show).map(&mut height_of).sum::<usize>() <= room_now {
        return open.scroll;
    }
    let landing_height = (open.selected..=last_to_show).map(&mut height_of).sum();
    let above = (0..open.selected).rev().map(&mut height_of);
    open.selected - rows_kept_above(above, landing_height, room_from(open.selected))
}

/// How many rows stay on screen above the row a jump lands on: those that fit in a third of the `room`, fewer when
/// that row and its thread, `landing_height` screen rows tall, need more of it, and none once they fill it.
/// `above` gives the screen rows each row before it takes, the nearest one first.
fn rows_kept_above(above: impl Iterator<Item = usize>, landing_height: usize, room: usize) -> usize {
    let free = (room / 3).min(room.saturating_sub(landing_height));
    let fits = |total: &mut usize, height: usize| {
        *total += height;
        (*total <= free).then_some(())
    };
    above.scan(0, fits).count()
}

fn hunk_above(rows: &[Row], file: usize, scroll: usize, selected: usize) -> Option<usize> {
    let Row::File { index: file_index, .. } = rows[file] else { return None };
    let (in_file, hunk) = match rows.get(selected)? {
        Row::Line { file, hunk, .. } | Row::Pair { file, hunk, .. } | Row::Context { file, hunk, .. } | Row::Thread { file, hunk, .. } => {
            (*file, *hunk)
        }
        _ => return None,
    };
    if in_file != file_index || selected < scroll {
        return None;
    }
    (file..scroll).find(|&i| matches!(rows[i], Row::Hunk { file: f, index, .. } if f == file_index && index == hunk))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_support::*;

    /// Two files: the first with two hunks of four lines, the second with one hunk of two.
    fn rows() -> Vec<Row> {
        let line = |file, hunk, index| Row::Line { file, hunk, index };
        vec![
            Row::Gap,                                    // 0
            Row::File { index: 0, open: true },          // 1
            Row::Hunk { file: 0, index: 0, open: true }, // 2
            line(0, 0, 0),                               // 3
            line(0, 0, 1),                               // 4
            line(0, 0, 2),                               // 5
            line(0, 0, 3),                               // 6
            Row::Hunk { file: 0, index: 1, open: true }, // 7
            line(0, 1, 0),                               // 8
            line(0, 1, 1),                               // 9
            line(0, 1, 2),                               // 10
            line(0, 1, 3),                               // 11
            Row::Gap,                                    // 12
            Row::File { index: 1, open: true },          // 13
            Row::Hunk { file: 1, index: 0, open: true }, // 14
            line(1, 0, 0),                               // 15
            line(1, 0, 1),                               // 16
        ]
    }

    #[test]
    fn nothing_sticks_while_the_file_header_is_on_screen() {
        assert_eq!(sticky_rows(&rows(), 0, 4), StickyRows::default());
        assert_eq!(sticky_rows(&rows(), 1, 4), StickyRows::default());
        assert_eq!(sticky_rows(&rows(), 13, 15), StickyRows::default(), "the next file's header at the top replaces the sticky one");
    }

    #[test]
    fn the_file_sticks_once_its_header_scrolls_off() {
        assert_eq!(sticky_rows(&rows(), 2, 3), StickyRows { file: Some(1), hunk: None }, "the hunk header is still visible");
        assert_eq!(
            sticky_rows(&rows(), 12, 13),
            StickyRows { file: Some(1), hunk: None },
            "the gap before the next file still belongs to this one"
        );
    }

    #[test]
    fn the_hunk_sticks_too_when_the_cursor_is_inside_it_and_its_header_is_gone() {
        assert_eq!(sticky_rows(&rows(), 4, 5), StickyRows { file: Some(1), hunk: Some(2) });
        assert_eq!(sticky_rows(&rows(), 9, 10), StickyRows { file: Some(1), hunk: Some(7) });
        assert_eq!(sticky_rows(&rows(), 9, 12), StickyRows { file: Some(1), hunk: None }, "the cursor on a gap is in no hunk");
        assert_eq!(sticky_rows(&rows(), 15, 16), StickyRows { file: Some(13), hunk: Some(14) });
    }

    #[test]
    fn a_cursor_on_the_file_or_hunk_row_never_makes_a_hunk_stick() {
        assert_eq!(sticky_rows(&rows(), 3, 7), StickyRows { file: Some(1), hunk: None });
    }

    #[test]
    fn the_cursor_is_never_hidden_under_sticky_headers() {
        let rows = rows();
        for height in 3..10 {
            for selected in 0..rows.len() {
                for from in 0..rows.len() {
                    let (scroll, sticky) = settle(&rows, from, selected, height);
                    assert!(selected >= scroll, "cursor above the view: h={height} sel={selected} from={from}");
                    assert!(selected < scroll + height - sticky.count(), "cursor under the fold: h={height} sel={selected} from={from}");
                    assert_eq!(sticky, sticky_rows(&rows, scroll, selected), "the returned sticky rows match the view");
                }
            }
        }
    }

    fn kept_above<const N: usize>(above: [usize; N], landing_height: usize, room: usize) -> usize {
        rows_kept_above(above.into_iter(), landing_height, room)
    }

    #[test]
    fn a_jump_lands_a_third_down_the_room() {
        assert_eq!(kept_above([1; 10], 1, 30), 10, "every row given fits in the third");
        assert_eq!(kept_above([1; 20], 1, 30), 10);
        assert_eq!(kept_above([4, 4, 4, 1, 1], 1, 30), 2, "wrapped rows count the screen rows they take");
        assert_eq!(kept_above([], 1, 30), 0, "the first row has nothing above it");
    }

    #[test]
    fn a_tall_thread_lifts_the_landing_up_to_the_top_and_never_past_it() {
        assert_eq!(kept_above([1; 10], 20, 30), 10, "it still fits under the third");
        assert_eq!(kept_above([1; 10], 26, 30), 4);
        assert_eq!(kept_above([1; 10], 30, 30), 0);
        assert_eq!(kept_above([1; 10], 45, 30), 0, "taller than the room");
        assert_eq!(kept_above([1; 10], 1, 0), 0, "no room at all");
    }

    #[test]
    fn sticky_rows_count_their_rows() {
        assert_eq!(StickyRows::default().count(), 0);
        assert_eq!(StickyRows { file: Some(1), hunk: Some(2) }.count(), 2);
    }

    fn text_beside_cursor(app: &App, offset: isize) -> String {
        let open = app.open.as_ref().unwrap();
        match open.rows.get(open.selected.checked_add_signed(offset).unwrap()) {
            Some(Row::Line { file, hunk, index }) => open.review.files[*file].hunks[*hunk].lines[*index].text.trim().to_owned(),
            _ => String::new(),
        }
    }

    fn screen_after(app: &mut App, keys: &str, width: u16, height: u16) -> String {
        render(app, width, height);
        press(app, keys);
        render(app, width, height)
    }

    fn view_from_cursor(app: &mut App) {
        let open = app.open.take().unwrap();
        app.open = Some(Open { scroll: open.selected, ..open });
    }

    fn assert_cursor_at_top(app: &mut App, width: u16, height: u16) {
        let screen = screen_after(app, "zt", width, height);
        assert!(screen.contains(&text_beside_cursor(app, 0)), "{screen}");
        assert!(!screen.contains(&text_beside_cursor(app, -1)), "the line above left the view:\n{screen}");
    }

    fn assert_cursor_at_bottom(app: &mut App, width: u16, height: u16) {
        view_from_cursor(app);
        let screen = screen_after(app, "zb", width, height);
        assert!(screen.contains(&text_beside_cursor(app, 0)), "{screen}");
        assert!(!screen.contains(&text_beside_cursor(app, 1)), "the line below left the view:\n{screen}");
    }

    fn deep_in_the_long_file() -> App {
        let mut app = with_long_review();
        to_step(&mut app, 45);
        app
    }

    #[test]
    fn zt_scrolls_the_cursor_line_to_the_top_below_the_sticky_headers() {
        assert_cursor_at_top(&mut deep_in_the_long_file(), 120, 30);
    }

    #[test]
    fn zb_scrolls_the_cursor_line_to_the_bottom() {
        assert_cursor_at_bottom(&mut deep_in_the_long_file(), 120, 30);
    }

    #[test]
    fn zt_and_zb_work_on_a_screen_too_short_for_sticky_headers() {
        assert_cursor_at_top(&mut deep_in_the_long_file(), 120, 14);
        assert_cursor_at_bottom(&mut deep_in_the_long_file(), 120, 14);
    }

    fn wrapped_long_lines() -> App {
        let lines = (0..60).map(|i| format!("+line_{i:03} {}\n", "x".repeat(150))).collect::<String>();
        let mut app = with_review_of("src/long.rs", &format!("@@ -0,0 +1,60 @@\n{lines}"));
        app.focus = Focus::Review;
        press(&mut app, "w");
        to_step(&mut app, 44);
        app
    }

    #[test]
    fn zt_lifts_a_wrapped_cursor_line_to_the_top() {
        let mut app = wrapped_long_lines();
        let screen = screen_after(&mut app, "zt", 60, 30);
        assert!(screen.contains("line_044") && !screen.contains("line_043"), "{screen}");
    }

    #[test]
    fn zb_drops_a_wrapped_cursor_line_as_low_as_whole_lines_allow() {
        let mut app = wrapped_long_lines();
        view_from_cursor(&mut app);
        let screen = screen_after(&mut app, "zb", 60, 30);
        assert!(
            screen.contains("line_040") && !screen.contains("line_039"),
            "four wrapped lines fill the view above the cursor:\n{screen}"
        );
    }

    #[test]
    fn zt_and_zb_keep_the_selection() {
        let mut app = deep_in_the_long_file();
        press(&mut app, "Vjj");
        let before = app.open.as_ref().map(|open| (open.select_from, open.selected));
        screen_after(&mut app, "zt", 120, 30);
        screen_after(&mut app, "zb", 120, 30);
        assert_eq!(app.open.as_ref().map(|open| (open.select_from, open.selected)), before);
    }

    #[test]
    fn zt_and_zb_do_nothing_in_the_queue_and_are_not_counted() {
        let mut app = with_queue();
        app.usage.tally = Some(crate::usage::Tally::default());
        render(&mut app, 120, 30);
        app.take_usage();
        let before = (app.queue_scroll, app.open.clone());
        press(&mut app, "ztzb");
        assert_eq!((app.queue_scroll, app.open.clone()), before);
        assert_eq!(app.take_usage(), None);
    }

    #[test]
    fn the_cursor_line_stays_on_screen_below_sticky_headers() {
        let mut app = with_long_review();
        for _ in 0..70 {
            press(&mut app, "j");
            let screen = render(&mut app, 120, 30);
            let text = text_beside_cursor(&app, 0);
            assert!(text.is_empty() || screen.contains(&text), "`{text}` is hidden:\n{screen}");
        }
    }

    #[test]
    fn za_under_a_sticky_file_folds_that_file_and_lands_on_its_row() {
        let mut app = with_long_review();
        to_step(&mut app, 40);
        render(&mut app, 120, 30);
        assert!(app.open.as_ref().unwrap().sticky_file.is_some());
        press(&mut app, "za");
        let open = app.open.as_ref().unwrap();
        assert!(!open.review.fold.file_is_open("src/pay/charge.rs"));
        assert!(matches!(open.row(), Some(Row::File { index: 0, .. })), "{:?}", open.row());
        assert_eq!(open.sticky_file, None);
    }

    #[test]
    fn zo_under_a_sticky_file_keeps_its_usual_meaning() {
        let mut app = with_long_review();
        to_step(&mut app, 40);
        render(&mut app, 120, 30);
        press(&mut app, "zo");
        assert!(app.open.as_ref().unwrap().review.fold.file_is_open("src/pay/charge.rs"));
    }

    /// The long file in zen, where threads read in the diff, with a thread of `notes` notes on its line 13.
    fn long_file_with_a_thread(notes: usize) -> App {
        let mut app = with_long_review();
        app.apply(Incoming::Discussions { key: mr_key(), discussions: vec![thread_on_line_13("aaa", notes)] });
        press(&mut app, "zz");
        app
    }

    /// Every note of the thread shown under its line: `enter` on that line.
    fn unfold_the_thread(app: &mut App) {
        press(app, "]n");
        app.handle_key(code(KeyCode::Enter));
    }

    fn scroll_of(app: &App) -> usize {
        app.open.as_ref().unwrap().scroll
    }

    #[test]
    fn a_jump_below_the_screen_shows_the_line_with_its_thread_under_it() {
        let mut app = long_file_with_a_thread(3);
        let screen = screen_after(&mut app, "]n", 120, 12);
        let shown: Vec<&str> = screen.lines().skip_while(|line| !line.contains("step_13")).collect();
        assert!(shown.len() > 2 && shown[1].contains("note 0 of aaa"), "the thread reads under its line:\n{screen}");
        assert!(screen.contains("step_10") && !screen.contains("step_9 "), "the line sits a third down:\n{screen}");
    }

    #[test]
    fn a_jump_to_a_thread_taller_than_the_screen_puts_its_line_on_top() {
        let mut app = long_file_with_a_thread(20);
        unfold_the_thread(&mut app);
        let screen = screen_after(&mut app, "gg]n", 120, 12);
        assert!(screen.contains("step_13") && screen.contains("note 0 of aaa") && !screen.contains("step_12"), "{screen}");
    }

    #[test]
    fn a_jump_to_a_line_already_shown_with_its_thread_leaves_the_view_alone() {
        let mut app = long_file_with_a_thread(3);
        screen_after(&mut app, "]n", 120, 12);
        let before = scroll_of(&app);
        let screen = screen_after(&mut app, "kk]n", 120, 12);
        assert_eq!(scroll_of(&app), before, "{screen}");
        assert!(text_beside_cursor(&app, 0).contains("step_13"));
    }

    #[test]
    fn a_jump_lands_a_third_down_under_the_sticky_file_row() {
        let mut app = with_long_review();
        let screen = screen_after(&mut app, "]c]c", 120, 30);
        let lines: Vec<&str> = screen.lines().collect();
        let row_of = |text: &str| lines.iter().position(|line| line.contains(text)).unwrap();
        assert!(app.open.as_ref().unwrap().sticky_file.is_some(), "{screen}");
        assert_eq!(row_of("fn refund") - row_of("src/pay/charge.rs"), 9, "{screen}");
    }

    #[test]
    fn a_step_past_the_last_screen_row_still_scrolls_by_one_row() {
        let mut app = with_long_review();
        for _ in 0..20 {
            screen_after(&mut app, "j", 120, 14);
        }
        let before = scroll_of(&app);
        let screen = screen_after(&mut app, "j", 120, 14);
        assert!(before > 0, "the cursor was on the last screen row");
        assert_eq!(scroll_of(&app), before + 1);
        let shows = |offset: isize| screen.contains(&text_beside_cursor(&app, offset));
        assert!(shows(0) && !shows(1), "the cursor's line is the last one shown:\n{screen}");
    }
}

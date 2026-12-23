use super::test_support::*;
use crate::people::People;
use crate::review::{Anchor, Side};

#[test]
fn a_first_queue_failure_stays_in_the_pane_until_r_retries() {
    let mut app = app();
    app.now = app.started;
    app.apply(Incoming::Failed { what: Failure::Queue, message: "HTTP 502".into() });
    app.now += Duration::from_secs(5);
    insta::assert_snapshot!("queue_failed", render(&mut app, 100, 14));
    assert_eq!(press(&mut app, "r"), vec![Action::LoadQueue { scope: None, from_cache: false }]);
    assert!(!app.queue_failed, "the skeleton comes back while it loads");
}

#[test]
fn snapshot_queue_loading_and_empty() {
    let mut app = app();
    app.queue_loading = false;
    app.now = app.started;
    insta::assert_snapshot!("queue_loading", render(&mut app, 100, 14));
    app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: Sections::default(), opened: HashMap::new(), cached: false });
    insta::assert_snapshot!("queue_empty", render(&mut app, 100, 14));
}

#[test]
fn snapshot_queue_loaded() {
    let mut app = with_queue();
    app.opened.insert(MrKey::new("acme/widgets", 41), "2026-09-01T00:00:00Z".parse().unwrap());
    app.now = app.started;
    insta::assert_snapshot!("queue_loaded", render(&mut app, 100, 16));
}

#[test]
fn snapshot_review_open() {
    let mut app = with_review();
    press(&mut app, "]cj");
    insta::assert_snapshot!("review_open", render(&mut app, 120, 24));
}

#[test]
fn the_header_names_the_approver_after_the_count_when_the_row_has_room() {
    let mut app = with_review();
    let screen = render(&mut app, 120, 24);
    assert!(screen.contains("1 of 2 approvals · lea ✓ · 3 threads, 1 unresolved"), "{screen}");
}

#[test]
fn the_header_names_every_approver_when_they_all_fit() {
    let tom = crate::forge::User { id: 4, username: "tom".into(), name: "Tom".into() };
    let mut app = with_mr(|mut mr| {
        mr.approvals.approved_by.push(tom);
        mr
    });
    let screen = render(&mut app, 120, 24);
    assert!(screen.contains("2 of 3 approvals · lea ✓, tom ✓ · 3 threads"), "{screen}");
}

#[test]
fn the_header_leaves_out_the_approvals_while_none_is_given_or_missing() {
    let mut app = with_mr(|mr| Mr { approvals: crate::forge::Approvals::default(), ..mr });
    let screen = render(&mut app, 120, 24);
    assert!(!screen.contains("approval"), "{screen}");
}

#[test]
fn the_header_shows_no_total_once_no_approval_is_missing() {
    let mut app = with_mr(approved_and_mine);
    let screen = render(&mut app, 120, 24);
    assert!(screen.contains("1 approval · lea ✓"), "{screen}");
}

#[test]
fn snapshot_thread_open() {
    let mut app = with_review();
    walk_to_any_thread(&mut app, Toward::Next);
    app.handle_key(code(KeyCode::Enter));
    insta::assert_snapshot!("thread_open", render(&mut app, 120, 24));
}

/// The review with people read as `people`, lea's thread on the MR open in the right pane.
fn thread_read_as(people: People) -> App {
    let mut app = on_the_mr_thread();
    app.people = people;
    app
}

#[test]
fn snapshot_people_read_by_first_name_in_the_queue_the_header_and_the_thread() {
    let mut app = thread_read_as(People::FirstName);
    insta::assert_snapshot!("people_first_name", render(&mut app, 160, 24));
}

#[test]
fn my_own_note_reads_you_whatever_the_setting() {
    for people in [People::Handle, People::Name, People::FirstName] {
        let mut app = thread_read_as(people);
        app.me = Identities::on_main("lea".into());
        let screen = render(&mut app, 120, 24);
        let pane = |line: &str| line.rsplit('│').nth(1).unwrap_or_default().to_owned();
        let pane: String = screen.lines().map(pane).collect::<Vec<_>>().join("\n");
        assert!(pane.contains("you ·") && !pane.contains("Léa ·") && !pane.contains("lea ·"), "{people:?}\n{screen}");
    }
}

#[test]
fn a_person_keeps_their_colour_whatever_name_they_read_as() {
    let mut by_handle = thread_read_as(People::Handle);
    let mut by_name = thread_read_as(People::Name);
    let handle = cell_of(&render_buffer(&mut by_handle, 120, 24), "lea ·");
    let name = cell_of(&render_buffer(&mut by_name, 120, 24), "Léa ·");
    assert_eq!(handle.fg, name.fg);
}

#[test]
fn snapshot_a_note_mentioning_me_lights_my_name_and_keeps_its_text() {
    let mut app = with_note("cc @nina and @omar: `@nina` in code stays plain");
    let screen = render(&mut app, 120, 24);
    insta::assert_snapshot!("note_mentions_me", screen);
    let buffer = render_buffer(&mut app, 120, 24);
    let mine = cell_of(&buffer, "@nina and");
    assert_eq!((mine.fg, mine.modifier.contains(ratatui::style::Modifier::BOLD)), (app.theme.accent, true));
}

#[test]
fn snapshot_help_for_the_queue() {
    let mut app = with_queue();
    press(&mut app, "?");
    insta::assert_snapshot!("help_queue", render(&mut app, 160, 45));
}

#[test]
fn snapshot_help_for_the_diff() {
    let mut app = with_review();
    press(&mut app, "?");
    insta::assert_snapshot!("help_diff", render(&mut app, 100, 30));
}

#[test]
fn snapshot_help() {
    let mut app = with_queue();
    press(&mut app, "??");
    insta::assert_snapshot!("help", render(&mut app, 160, 45));
}

#[test]
fn snapshot_help_medium() {
    let mut app = with_review();
    press(&mut app, "??");
    insta::assert_snapshot!("help_medium", render(&mut app, 100, 30));
}

#[test]
fn snapshot_help_scrolls_on_a_small_terminal() {
    let mut app = with_queue();
    press(&mut app, "??jjj");
    insta::assert_snapshot!("help_small", render(&mut app, 80, 24));
}

#[test]
fn snapshot_offline_and_filter() {
    let mut app = with_review();
    app.apply(Incoming::Failed { what: Failure::Poll { key: mr_key() }, message: "offline".into() });
    app.open.as_mut().unwrap().cached = Some((app.now.checked_sub(Duration::from_secs(60)).unwrap(), Duration::from_secs(120)));
    press(&mut app, "h/pay");
    insta::assert_snapshot!("offline_filter", render(&mut app, 100, 12));
}

#[test]
fn snapshot_review_with_a_draft_and_the_input_row() {
    let mut app = with_saved_draft();
    press(&mut app, "jjVjc");
    press(&mut app, "fold the");
    insta::assert_snapshot!("input_comment", render(&mut app, 120, 24));
}

#[test]
fn snapshot_publish_modal() {
    let mut app = with_saved_draft();
    press(&mut app, "jjc");
    type_text(&mut app, "second one, a bit longer so the modal cuts it with an ellipsis");
    press(&mut app, "Pja");
    app.now = app.started;
    insta::assert_snapshot!("publish_modal", render(&mut app, 120, 24));
}

/// The publish list open over `count` drafts on the MR, held as 1 and up.
fn with_drafts_to_publish(count: u64) -> App {
    let drafts = (1..=count).map(|id| Draft::new(Destination::Mr, format!("note {id:02}")).with_id(HeldDraftId(id)));
    let mut app = with_opened(review().with_drafts(drafts.collect()));
    press(&mut app, "P");
    app
}

/// The text of the draft the publish list shows under its cursor, on a screen 80 wide.
fn draft_shown_selected(app: &mut App, height: u16) -> String {
    let screen = render(app, 80, height);
    let row =
        screen.lines().find_map(|line| line.split_once("▎ MR")).unwrap_or_else(|| panic!("no selected draft at {height} rows:\n{screen}"));
    row.1.trim_matches([' ', '│']).to_owned()
}

#[test]
fn snapshot_publish_list_longer_than_the_screen() {
    let mut app = with_drafts_to_publish(22);
    press(&mut app, &"j".repeat(17));
    app.now = app.started;
    insta::assert_snapshot!("publish_modal_scrolled", render(&mut app, 80, 24));
}

#[test]
fn the_publish_list_shows_its_cursor_and_what_enter_sends_from_8_rows_up() {
    for height in 8..36 {
        let mut app = with_drafts_to_publish(22);
        for walk in ["j", "k"] {
            for _ in 0..22 {
                let screen = render(&mut app, 80, height);
                let selected = app.publish.as_ref().unwrap().selected;
                let cursor = if selected == 22 {
                    "▎enter publish".to_owned()
                } else {
                    format!("▎ MR{}note {:02}", " ".repeat(19), selected + 1)
                };
                assert!(screen.contains(&cursor), "{cursor} at {height} rows:\n{screen}");
                for always in ["22 drafts on 0 files", "[ ] approve", "enter publish"] {
                    assert!(screen.contains(always), "{always} at {height} rows:\n{screen}");
                }
                press(&mut app, walk);
            }
        }
    }
}

#[test]
fn the_publish_list_counts_the_drafts_above_and_below_what_it_shows() {
    let mut app = with_drafts_to_publish(22);
    let top = render(&mut app, 80, 24);
    assert!(!top.contains('↑') && top.contains("↓ 6 more"), "{top}");
    press(&mut app, &"j".repeat(17));
    let middle = render(&mut app, 80, 24);
    assert!(middle.contains("↑ 2 more") && middle.contains("↓ 4 more"), "{middle}");
    press(&mut app, &"j".repeat(5));
    let end = render(&mut app, 80, 24);
    assert!(end.contains("↑ 6 more") && !end.contains('↓'), "{end}");
}

#[test]
fn a_taller_screen_never_shows_fewer_drafts_to_publish() {
    for count in 1..12 {
        let mut app = with_drafts_to_publish(count);
        let shown: Vec<usize> = (9..30).map(|height| render(&mut app, 80, height).matches("note ").count()).collect();
        assert!(shown.is_sorted(), "{count} drafts: {shown:?}");
        assert_eq!(shown.last(), Some(&(count as usize)));
    }
}

#[test]
fn a_publish_list_that_fits_counts_no_hidden_draft() {
    let screen = render(&mut with_drafts_to_publish(3), 80, 24);
    assert!(!screen.contains(" more"), "{screen}");
}

#[test]
fn the_publish_list_keeps_its_cursor_on_screen_after_a_resize_a_refresh_and_a_delete() {
    let mut app = with_drafts_to_publish(22);
    press(&mut app, &"j".repeat(20));
    assert_eq!(draft_shown_selected(&mut app, 40), "note 21");
    assert_eq!(draft_shown_selected(&mut app, 12), "note 21", "resized");
    let first = Draft::new(Destination::Mr, "must fix: note 99").with_id(HeldDraftId(99));
    let drafts = app.open.as_ref().unwrap().review.drafts.iter().cloned().chain([first]).collect();
    app.apply(Incoming::Review { key: mr_key(), review: Box::new(review().with_drafts(drafts)), cached: None });
    assert_eq!(draft_shown_selected(&mut app, 24), "note 21", "refreshed");
    assert_eq!(deletes(&press(&mut app, "d")), [HeldDraftId(21)]);
    assert_eq!(draft_shown_selected(&mut app, 24), "note 22", "deleted");
}

#[test]
fn the_wheel_walks_the_publish_list_and_d_deletes_the_draft_it_shows_selected() {
    let mut app = with_drafts_to_publish(22);
    render(&mut app, 80, 24);
    for _ in 0..17 {
        wheel(&mut app, true, 40, 10);
    }
    assert_eq!(draft_shown_selected(&mut app, 24), "note 18");
    let (column, row) = spot(&mut app, "note 10", 80, 24);
    assert_eq!(click(&mut app, (column, row)), vec![], "no list over the panes takes a click");
    assert_eq!(draft_shown_selected(&mut app, 24), "note 18");
    assert_eq!(deletes(&press(&mut app, "d")), [HeldDraftId(18)]);
}

#[test]
fn the_publish_list_draws_on_a_screen_too_small_for_it() {
    for height in 1..8 {
        for width in [1, 2, 10, 80] {
            for keys in ["", "jjj"] {
                let mut app = with_drafts_to_publish(5);
                press(&mut app, keys);
                render(&mut app, width, height);
            }
        }
    }
}

/// A teammate's nit and my must fix on the same line, the pane open on them.
fn with_levels_on_a_line() -> App {
    let nit = thread_on_line_13("aaa", 1);
    let note = nit.notes[0].id;
    let review = review().with_discussions(vec![nit]).with_note_body(&"aaa".into(), note, "nit: name the client");
    let mut app = with_opened(review);
    walk_to_any_thread(&mut app, Toward::Next);
    press(&mut app, "c");
    let save = type_text(&mut app, "Must fix: this drops the idempotency key");
    app.apply(saved(&save, HeldDraftId(9)));
    app.handle_key(code(KeyCode::Enter));
    app
}

#[test]
fn snapshot_levels_beside_the_comments_and_on_the_line() {
    insta::assert_snapshot!("comment_levels", render(&mut with_levels_on_a_line(), 140, 24));
}

#[test]
fn a_level_is_painted_in_its_colour_over_its_name() {
    let mut app = with_levels_on_a_line();
    let (x, y) = spot(&mut app, "must fix", 140, 24);
    assert_eq!(cells(&mut app, 140, 24)[(x, y)].fg, app.theme.danger);
    let (x, y) = spot(&mut app, "nit", 140, 24);
    assert_eq!(cells(&mut app, 140, 24)[(x, y)].fg, app.theme.muted);
}

/// A quick review's draft on a line, the cursor on it.
fn with_a_finding(comment: &str) -> App {
    let anchor = Anchor { path: "src/pay/charge.rs".into(), side: Side::New, line: 13 };
    let finding = Draft { id: Some(HeldDraftId(9)), ..Draft::at(anchor, comment) };
    let mut app = with_opened(review().with_discussions(vec![]).with_drafts(vec![finding]));
    walk_to_any_thread(&mut app, Toward::Next);
    app
}

#[test]
fn snapshot_a_full_finding_in_the_pane_and_narrow_in_the_diff() {
    let mut app = with_a_finding(crate::agent::FULL_COMMENT);
    app.handle_key(code(KeyCode::Enter));
    insta::assert_snapshot!("finding_wide", render(&mut app, 140, 24));
    insta::assert_snapshot!("finding_narrow", render(&mut app, 60, 30));
}

#[test]
fn the_publish_list_shows_the_whole_title_of_a_finding() {
    let title = "title ".repeat(14)[..80].to_owned();
    let mut app = with_a_finding(&format!("**Should fix:** {title}\n\n**Fix:** charge first."));
    press(&mut app, "P");
    let screen = render(&mut app, 140, 24);
    assert!(screen.contains(&format!("should fix  {title}")), "{screen}");
}

#[test]
fn snapshot_thread_with_a_draft_reply() {
    let mut app = with_review();
    walk_to_any_thread(&mut app, Toward::Next);
    app.handle_key(code(KeyCode::Enter));
    press(&mut app, "r");
    let save = type_text(&mut app, "agreed, keys are per card");
    app.apply(saved(&save, HeldDraftId(9)));
    insta::assert_snapshot!("thread_draft_reply", render(&mut app, 120, 24));
}

/// The cell holding the first character of the removed text, and the last cell of that row
/// inside the pane (the column before the border is the pane's own padding).
fn removed_line_cells(app: &mut App) -> (ratatui::buffer::Cell, ratatui::buffer::Cell) {
    let buffer = cells(app, 120, 30);
    let text = "let client = Client::new();";
    let (x, y) = (0..30)
        .find_map(|y| {
            let row: String = (0..120).map(|x| buffer[(x, y)].symbol().to_owned()).collect();
            row.find(text).map(|i| (i as u16, y))
        })
        .expect("the removed line is on screen");
    let border = (x..120).find(|&x| buffer[(x, y)].symbol() == "│").expect("a pane border closes the row");
    (buffer[(x, y)].clone(), buffer[(border - 2, y)].clone())
}

#[test]
fn an_unfocused_box_stays_quieter_than_the_focused_one() {
    let mut app = with_review();
    app.theme = Theme::named("catppuccin").unwrap();
    let buffer = cells(&mut app, 160, 30);
    let corners: Vec<Color> = (0..160).filter(|&x| buffer[(x, 0)].symbol() == "╭").map(|x| buffer[(x, 0)].fg).collect();
    assert_eq!(corners, vec![app.theme.border, app.theme.border_focus], "the queue's box, then the diff's");
}

#[test]
fn removed_lines_read_on_every_theme_and_fill_the_row_where_the_theme_knows_its_ground() {
    let mut app = with_review();
    press(&mut app, "]cj");
    let (text, edge) = removed_line_cells(&mut app);
    assert_eq!((text.fg, text.bg), (Color::Reset, Color::Reset), "on an unknown ground, no fill and the terminal's own text");
    assert_eq!(edge.bg, Color::Reset);
    let sign = sign_of_removed_line(&mut app);
    assert_eq!(sign.fg, Color::Red, "the sign alone says removed");
    app.theme = Theme::default().with_ground(0x1e1e2e);
    let (text, edge) = removed_line_cells(&mut app);
    assert_eq!((text.fg, text.bg), (Color::Reset, app.theme.removed_fill.unwrap()), "a known ground gets the tint");
    assert_eq!(edge.bg, app.theme.removed_fill.unwrap());
    app.theme = Theme::named("tokyonight").unwrap();
    let (text, edge) = removed_line_cells(&mut app);
    assert_eq!((text.fg, text.bg), (Color::Reset, app.theme.removed_fill.unwrap()), "the terminal's own text on the theme's fill");
    assert_eq!(edge.bg, app.theme.removed_fill.unwrap(), "the fill reaches the edge of the pane");
}

#[test]
fn a_thread_reads_its_comment_first_and_its_place_second() {
    let mut app = cover_with_threads(2);
    let screen = render(&mut app, 100, 40);
    let comment = screen.lines().position(|l| l.contains("nina · should this retry on timeout")).expect(&screen);
    let place = screen.lines().nth(comment + 1).unwrap();
    assert!(place.contains("syncSlackUsers.ts:10") && !place.contains("useCases"), "the file name only:\n{screen}");
    assert!(screen.contains("syncSlackUsers.ts:11 · 1 reply"), "{screen}");
    let bottom = screen.lines().find(|l| l.contains("enter go there")).expect(&screen);
    assert!(bottom.contains("sync/syncSlackUsers.ts:10"), "the place of the selected thread, its end kept:\n{bottom}");
    let wide = render(&mut app, 160, 40);
    assert!(wide.contains("apps/backend/src/domain/integration/slack/useCases/sync/syncSlackUsers.ts:10"), "whole when it fits");
    insta::assert_snapshot!("cover_threads", screen);
}

#[test]
fn snapshot_description_modal() {
    let mut app = with_review();
    app.open = app.open.clone().map(|o| {
        let mut review = o.review.clone();
        Arc::make_mut(&mut review.mr).description =
            "## Why\n\nCards were charged twice.\n\n- retry with `idempotency_key`\n- log the attempt".into();
        o.with_review(review)
    });
    press(&mut app, "i");
    insta::assert_snapshot!("description_modal", render(&mut app, 120, 40));
    insta::assert_snapshot!("description_modal_small", render(&mut app, 80, 24));
}

#[test]
fn snapshot_queue_scoped_with_open() {
    let mut app = scoped_app();
    app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
    insta::assert_snapshot!("queue_scoped", render(&mut app, 120, 20));
}

#[test]
fn every_recorded_link_sits_on_the_text_it_names_and_a_modal_hides_them() {
    let mut app = with_review();
    let buffer = cells(&mut app, 120, 24);
    let texts: Vec<&str> = app.drawn.links.iter().map(|l| l.text.as_str()).collect();
    assert!(texts.contains(&"!42") && texts.contains(&"acme/widgets!42"), "{texts:?}");
    for link in &app.drawn.links {
        let drawn: String = (0..link.text.chars().count() as u16).map(|i| buffer[(link.x + i, link.y)].symbol().to_owned()).collect();
        assert_eq!(drawn, link.text, "{link:?}");
    }
    press(&mut app, "i");
    cells(&mut app, 120, 24);
    assert!(app.drawn.links.is_empty(), "no link may print over a modal");
}

#[test]
fn snapshot_review_inline() {
    let mut app = with_sum_review();
    on_pair(&mut app);
    insta::assert_snapshot!("review_inline", render(&mut app, 100, 18));
}

#[test]
fn snapshot_review_side_by_side() {
    let mut app = with_sum_review();
    press(&mut app, "D");
    on_pair(&mut app);
    insta::assert_snapshot!("review_side_by_side", render(&mut app, 200, 18));
}

#[test]
fn snapshot_review_side_by_side_in_a_narrow_window() {
    let mut app = with_sum_review();
    press(&mut app, "D");
    insta::assert_snapshot!("review_side_by_side_narrow", render(&mut app, 100, 18));
}

#[test]
fn the_old_word_is_struck_through_in_red_and_the_new_one_green() {
    let mut app = with_sum_review();
    let buffer = cells(&mut app, 100, 18);
    let row = cell_of(&buffer, "let b = 220;");
    assert_eq!(row.fg, Color::Reset, "the kept text reads like context");
    let old = cell_of(&buffer, "220;");
    assert_eq!(old.fg, Color::Red);
    assert!(old.modifier.contains(ratatui::style::Modifier::CROSSED_OUT));
    let new = cell_of(&buffer, "20;");
    assert_eq!(new.fg, Color::Green);
    assert!(!new.modifier.contains(ratatui::style::Modifier::CROSSED_OUT));
    app.theme = Theme::named("tokyonight").unwrap();
    let buffer = cells(&mut app, 100, 18);
    assert_eq!(cell_of(&buffer, "20;").bg, app.theme.added_word.unwrap(), "RGB themes fill the new word");
}

/// The sign column of the removed line: the one cell that still says `-` when there is no fill.
fn sign_of_removed_line(app: &mut App) -> ratatui::buffer::Cell {
    let buffer = cells(app, 120, 30);
    let text = "let client = Client::new();";
    let (x, y) = (0..30)
        .find_map(|y| {
            let row: String = (0..120).map(|x| buffer[(x, y)].symbol().to_owned()).collect();
            row.find(text).map(|i| (row[..i].chars().count() as u16, y))
        })
        .expect("the removed line is on screen");
    let sign = (0..x).rev().find(|&x| buffer[(x, y)].symbol() == "-").expect("a sign before the text");
    buffer[(sign, y)].clone()
}

#[test]
fn snapshot_palette_in_each_mode() {
    let mut app = with_review();
    press(&mut app, ":pu");
    insta::assert_snapshot!("palette_commands", render(&mut app, 100, 24));
    app.handle_key(code(KeyCode::Esc));
    app.handle_key(ctrl_k());
    press(&mut app, "@omar");
    insta::assert_snapshot!("palette_mrs", render(&mut app, 100, 24));
}

#[test]
fn snapshot_palette_with_the_cursor_inside_the_line() {
    let mut app = with_review();
    press(&mut app, ":go !42");
    app.handle_key(alt(KeyCode::Left));
    insta::assert_snapshot!("palette_cursor_inside_the_line", render(&mut app, 100, 24));
}

const REINDENT: &str = "@@ -1 +1 @@\n-  charge(card);\n+    charge(card);\n";

/// The row of `name`, reindented, in the file tree pane at the right of the screen.
fn tree_row(name: &str) -> String {
    let mut app = with_review_of(name, REINDENT);
    press(&mut app, "t");
    let screen = render(&mut app, 120, 20);
    let mut tree_pane = screen.lines().filter_map(|line| line.rsplit('│').nth(1));
    tree_pane.find(|row| row.contains("+1 −1")).unwrap_or_default().to_owned()
}

#[test]
fn a_tree_row_with_room_shows_the_file_label() {
    assert!(tree_row("a.rs").contains("whitespace"), "{}", tree_row("a.rs"));
}

#[test]
fn a_tree_row_without_room_keeps_the_whole_name_and_drops_the_label() {
    let row = tree_row("checkout_totals_by_region.rs");
    assert!(row.contains("checkout_totals_by_region.rs"), "{row}");
    assert!(!row.contains("whitespace"), "{row}");
}

#[test]
fn snapshot_file_tree() {
    let mut app = with_review();
    press(&mut app, "]cjzvt");
    insta::assert_snapshot!("file_tree", render(&mut app, 120, 20));
}

#[test]
fn snapshot_wrapped_lines() {
    let mut app = with_review();
    press(&mut app, "w");
    insta::assert_snapshot!("wrapped", render(&mut app, 80, 24));
}

#[test]
fn snapshot_narrow_pane_and_a_three_line_box() {
    let mut app = with_review();
    press(&mut app, "k");
    app.handle_key(code(KeyCode::Enter));
    insta::assert_snapshot!("pane_narrow", render(&mut app, 100, 20));
    let mut app = with_review();
    walk_to_any_thread(&mut app, Toward::Next);
    press(&mut app, "lr");
    press(&mut app, "agreed");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    press(&mut app, "keys are per card");
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    press(&mut app, "and per amount");
    insta::assert_snapshot!("compose_three_lines", render(&mut app, 160, 24));
}

#[test]
fn snapshot_commit_pane_wide() {
    let mut app = with_commits();
    press(&mut app, "G");
    insta::assert_snapshot!("commits_wide", render(&mut app, 200, 20));
}

#[test]
fn snapshot_commit_pane_narrow() {
    let mut app = with_commits();
    press(&mut app, "G");
    insta::assert_snapshot!("commits_narrow", render(&mut app, 50, 20));
}

#[test]
fn snapshot_pipeline_pane() {
    let mut app = with_pipeline();
    insta::assert_snapshot!("pipeline", render(&mut app, 150, 20));
}

#[test]
fn snapshot_help_with_the_azerty_preset_and_a_binding() {
    let mut app = with_queue();
    app.keymap = keymap(
        r#"
        layout = "azerty"
        [bind]
        next_thread = "F"
        "#,
    );
    press(&mut app, "??");
    insta::assert_snapshot!("help_azerty", render(&mut app, 160, 45));
}

#[test]
fn snapshot_thread_with_a_picture_the_terminal_cannot_draw() {
    let mut app = with_note("Look:\n![the chart](/uploads/0123456789abcdef0123456789abcdef/chart.png)\nthanks");
    let screen = render(&mut app, 150, 24);
    assert!(screen.contains("[image: the chart]"), "{screen}");
    let link = app.drawn.links.iter().find(|l| l.text == "[image: the chart]").expect("the line links to the picture");
    assert_eq!(link.url, "https://gitlab.com/acme/widgets/uploads/0123456789abcdef0123456789abcdef/chart.png");
    insta::assert_snapshot!("thread_picture_fallback", screen);
}

#[test]
fn a_ready_picture_is_painted_in_the_pane_and_hidden_under_a_modal() {
    let mut app = with_note("Look:\n![chart](/uploads/0123456789abcdef0123456789abcdef/chart.png)");
    app.thumbs = crate::tui::images::tests::test_thumbs();
    let url = "/uploads/0123456789abcdef0123456789abcdef/chart.png".to_owned();
    let gradient = image::RgbImage::from_fn(200, 100, |_, y| image::Rgb([y as u8 * 2, y as u8 * 2, y as u8 * 2]));
    app.apply(Incoming::Image { url, image: Some(image::DynamicImage::ImageRgb8(gradient)) });
    let painted = |screen: &str| screen.lines().filter(|l| l.contains('▀') || l.contains('▄')).count();
    assert_eq!(painted(&render(&mut app, 150, 30)), 5, "200x100 at 10x20 cells is 20x5");
    press(&mut app, "?");
    assert_eq!(painted(&render(&mut app, 150, 30)), 0, "a modal covers no picture");
}

#[test]
fn a_picture_arriving_after_the_pane_was_drawn_is_painted_on_the_next_frame() {
    let mut app = with_note("Look:\n![chart](/uploads/0123456789abcdef0123456789abcdef/chart.png)");
    app.thumbs = crate::tui::images::tests::test_thumbs();
    let url = "/uploads/0123456789abcdef0123456789abcdef/chart.png".to_owned();
    app.thumbs.request_new([url.clone()]);
    assert!(render(&mut app, 150, 30).contains("… loading image"));
    app.apply(Incoming::Image { url, image: Some(image::DynamicImage::new_rgb8(200, 100)) });
    let screen = render(&mut app, 150, 30);
    assert!(!screen.contains("… loading image"), "the layout of the last frame is not kept: {screen}");
}

/// A queue with a running pipeline and fresh activity on screen, which is all that may move at rest.
fn queue_with_marks(width: u16, height: u16) -> App {
    let mut app = with_queue();
    app.opened.insert(mr_key(), "2026-09-21T00:00:00Z".parse().unwrap());
    let screen = render(&mut app, width, height);
    assert!(screen.contains('⠋') && screen.contains('●'), "a running pipeline and fresh activity are on screen:\n{screen}");
    app
}

fn moves_within_three_seconds(app: &mut App, width: u16, height: u16) -> bool {
    let at_rest = cells(app, width, height);
    (1..=3).any(|_| {
        app.now += Duration::from_secs(1);
        cells(app, width, height) != at_rest
    })
}

#[test]
fn a_compact_queue_at_rest_draws_the_same_frame_second_after_second() {
    let (width, height) = PHONE;
    let mut app = queue_with_marks(width, height);
    assert_eq!(app.layout.motion(), vtui::motion::Motion::Calm);
    assert!(!moves_within_three_seconds(&mut app, width, height));
    let mut forced = queue_with_marks(120, 40);
    forced.layout.widths = crate::config::Widths { compact: u16::MAX, ..crate::config::Widths::default() };
    render(&mut forced, 120, 40);
    assert!(!moves_within_three_seconds(&mut forced, 120, 40), "forced at any width, it rests the same");
}

#[test]
fn a_wide_and_a_narrow_queue_pulse_their_marks_and_spin_the_running_badge() {
    for width in [160, 100] {
        let mut app = queue_with_marks(width, 40);
        assert_eq!(app.layout.motion(), vtui::motion::Motion::Lively, "{width} columns");
        let lit = cell_of(&cells(&mut app, width, 40), "●").fg;
        app.now += Duration::from_secs(1);
        let screen = render(&mut app, width, 40);
        assert_eq!(cell_of(&cells(&mut app, width, 40), "●").fg, app.theme.faded, "the dot fades for a second");
        assert_ne!(lit, app.theme.faded);
        assert!(!screen.contains('⠋'), "a second on, the badge is at another step:\n{screen}");
    }
}

#[test]
fn a_window_that_crosses_the_compact_width_changes_how_it_moves() {
    let mut app = queue_with_marks(120, 40);
    assert!(moves_within_three_seconds(&mut app, 120, 40));
    render(&mut app, 50, 30);
    assert_eq!((app.layout.motion(), app.layout.motion().tick()), (vtui::motion::Motion::Calm, Duration::from_millis(250)));
    assert!(!moves_within_three_seconds(&mut app, 50, 30), "calm as soon as it is compact");
    render(&mut app, 120, 40);
    assert_eq!(app.layout.motion().tick(), Duration::from_millis(100));
    assert!(moves_within_three_seconds(&mut app, 120, 40), "and lively again from 70 columns");
}

#[test]
fn snapshot_queue_compact() {
    let mut app = with_queue();
    app.layout.queue_layout = crate::config::QueueLayout::Compact;
    app.now = app.started;
    insta::assert_snapshot!("queue_compact", render(&mut app, 100, 16));
}

#[test]
fn snapshot_queue_with_a_stack_at_120_and_170_columns() {
    let mut app = stacked_app();
    insta::assert_snapshot!("queue_stack_120", render(&mut app, 120, 26));
    insta::assert_snapshot!("queue_stack_170", render(&mut app, 170, 26));
    app.queue_selected = stack_row(&app);
    app.handle_key(code(KeyCode::Enter));
    insta::assert_snapshot!("queue_stack_open_170", render(&mut app, 170, 30));
    app.layout.queue_layout = crate::config::QueueLayout::Compact;
    insta::assert_snapshot!("queue_stack_compact_120", render(&mut app, 120, 20));
    insta::assert_snapshot!("queue_stack_compact_170", render(&mut app, 170, 20));
}

#[test]
fn snapshot_queue_with_other() {
    let mut app = scoped_app();
    app.apply(queue_answer(Some("acme/widgets"), ruled_sections(), false));
    press(&mut app, "s");
    insta::assert_snapshot!("queue_with_other", render(&mut app, 120, 30));
}

#[test]
fn snapshot_share_preview() {
    let mut app = sharing_queue(vec![share_target(Some("review"))]);
    press(&mut app, "Y");
    type_text(&mut app, "needs a second pair of eyes");
    insta::assert_snapshot!("share_preview", render(&mut app, 120, 24));
}

#[test]
fn zen_draws_no_frames_no_status_line_and_a_centred_column() {
    let mut app = with_review();
    press(&mut app, "zz");
    let screen = render(&mut app, 160, 45);
    assert!(!screen.contains('╭') && !screen.contains("Queue") && !screen.contains("gitlab.com ·"), "{screen}");
    assert!(app.drawn.links.is_empty(), "no link is printed over zen's one-line header: {:?}", app.drawn.links);
    let first = screen.lines().find(|l| !l.trim().is_empty()).unwrap();
    assert!(first.trim_start().starts_with("!42 feat: charge cards at checkout"), "{first}");
    let indent = first.len() - first.trim_start().len();
    assert_eq!(indent, (160 - 120) / 2 + 1, "120 columns at least in the middle, then its padding");
    insta::assert_snapshot!("zen_wide", screen);
    insta::assert_snapshot!("zen_medium", render(&mut app, 100, 30));
}

#[test]
fn zen_opens_the_thread_pane_under_the_diff_behind_a_rule() {
    let mut app = zen_on_a_thread();
    let screen = render(&mut app, 138, 40);
    assert!(!screen.contains('╭') && !screen.contains('╰'), "no frame:\n{screen}");
    assert!(screen.contains("▎◆ 1 on the MR"), "the diff keeps its cursor row:\n{screen}");
    let rows = screen.lines().collect::<Vec<_>>();
    let rule = rows.iter().position(|row| row.trim_start().starts_with("─ on the MR · 1 thread ──")).expect("a rule over the pane");
    assert!(rows[rule + 3].contains("Looks good overall, one question inline."), "the thread right under it:\n{screen}");
    let (diff, pane) = (app.areas.review, app.areas.side);
    assert_eq!((diff.x, diff.width, diff.bottom()), (pane.x, pane.width, pane.y), "one column, the pane right under the diff");
    assert_eq!(pane.height, 4, "no more rows than the thread takes");
    insta::assert_snapshot!("zen_split", screen);
}

#[test]
fn a_short_zen_column_opens_the_thread_pane_as_a_page_of_its_own() {
    let mut app = zen_on_a_thread();
    let screen = render(&mut app, 100, 24);
    assert!(!screen.contains("let client = Client::new()") && screen.contains("on the MR · 1 thread"), "{screen}");
    let first = screen.lines().find(|l| !l.trim().is_empty()).unwrap();
    assert!(first.starts_with(" !42 · on the MR"), "the title starts where the zen header does, with the MR's number:\n{screen}");
    assert!(!app.areas.both_shown());
    insta::assert_snapshot!("zen_thread_short", screen);
}

#[test]
fn in_zen_the_compose_box_lets_the_pane_under_the_diff_grow() {
    let mut app = zen_on_a_thread();
    render(&mut app, 138, 40);
    let reading = app.areas.side.height;
    press(&mut app, "r");
    for line in ["agreed", "keys are per card", "and per amount"] {
        press(&mut app, line);
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    }
    let screen = render(&mut app, 138, 40);
    assert!(screen.contains("reply to lea") && screen.contains("agreed") && screen.contains("and per amount"), "{screen}");
    assert_eq!((reading, app.areas.side.height), (4, 10), "past the quarter: the thread and a box of four lines");
    insta::assert_snapshot!("zen_split_compose", screen);
    press(&mut app, &"one more line ".repeat(60));
    render(&mut app, 138, 40);
    assert_eq!(app.areas.side.height, 1 + 3 + 8 + 2, "the box stops at eight lines");
    let mut list = with_review();
    press(&mut list, "zzTragreed");
    render(&mut list, 138, 40);
    assert_eq!(list.areas.side.height, 39 / 2, "every thread and a box: half the column, no more");
}

#[test]
fn a_long_file_keeps_its_name_and_hunk_on_top_of_the_diff() {
    let mut app = with_long_review();
    to_step(&mut app, 55);
    let screen = render(&mut app, 120, 30);
    let open = app.open.as_ref().unwrap();
    assert!(open.sticky_file.is_some(), "{screen}");
    let body: Vec<&str> = screen.lines().skip_while(|l| !l.contains("charge.rs")).collect();
    assert!(body.first().is_some_and(|l| l.contains("src/pay/charge.rs")), "the file is the first diff row:\n{screen}");
    assert!(body.get(1).is_some_and(|l| l.contains("fn refund")), "the cursor's hunk follows it:\n{screen}");
    insta::assert_snapshot!("review_sticky", screen);
}

#[test]
fn zen_keeps_the_file_and_hunk_sticky_inside_its_column() {
    let mut app = with_long_review();
    to_step(&mut app, 55);
    press(&mut app, "zz");
    let screen = render(&mut app, 160, 45);
    assert!(app.open.as_ref().unwrap().sticky_file.is_some(), "{screen}");
    let sticky = screen.lines().find(|l| l.contains("src/pay/charge.rs")).expect(&screen);
    let indent = sticky.len() - sticky.trim_start().len();
    assert!(indent >= (160 - 120) / 2, "inside the centred column:\n{screen}");
    assert!(screen.contains("fn refund"), "the cursor's hunk too:\n{screen}");
    insta::assert_snapshot!("zen_sticky", screen);
    let _ = render(&mut app, 160, 18);
    assert_eq!(app.open.as_ref().unwrap().sticky_file, None, "short screens still stick nothing, in zen too");
}

#[test]
fn a_short_view_has_no_sticky_header() {
    let mut app = with_long_review();
    to_step(&mut app, 40);
    let screen = render(&mut app, 120, 18);
    assert_eq!(app.open.as_ref().unwrap().sticky_file, None);
    insta::assert_snapshot!("review_sticky_hidden", screen);
}

#[test]
fn progress_shows_in_the_header_and_on_the_queue_row() {
    let mut app = with_review();
    let started = crate::review::Progress { viewed: 1, files: 3, folded: 0 };
    app.apply(Incoming::Progress(HashMap::from([(MrKey::new("acme/widgets", 41), started)])));
    press(&mut app, "zv");
    assert_eq!(app.progress_of(&mr_key()).map(|p| p.viewed), Some(1), "the open MR counts what I just marked");
    let screen = render(&mut app, 160, 24);
    assert!(screen.contains("viewed 1/1 · 1 folded ━"), "the lock file waits apart: {screen}");
    assert!(screen.contains("41 · 1/3"), "{screen}");
    insta::assert_snapshot!("review_progress", screen);
}

#[test]
fn snapshot_every_thread() {
    let mut app = with_review();
    press(&mut app, "T");
    let wide = render(&mut app, 160, 30);
    assert!(wide.contains("src/pay/charge.rs:-13") && wide.contains("let client = Client::new();"), "{wide}");
    insta::assert_snapshot!("every_thread_wide", wide);
    press(&mut app, "Tzz");
    press(&mut app, "T");
    insta::assert_snapshot!("every_thread_zen", render(&mut app, 160, 30));
}

#[test]
fn in_every_thread_the_reply_box_sits_under_the_thread_it_answers() {
    let mut app = with_review();
    press(&mut app, "Tragreed");
    let screen = render(&mut app, 160, 30);
    let pane: Vec<&str> = screen.lines().map(|line| line.rsplit("││").next().unwrap_or_default()).collect();
    let answered = pane.iter().position(|line| line.contains("Looks good overall")).unwrap();
    assert!(pane[answered + 1].contains("╭ reply to lea"), "{screen}");
    assert!(pane[answered + 5..].iter().any(|line| line.contains("src/pay/charge.rs:57")), "the next thread follows the box:\n{screen}");
    insta::assert_snapshot!("every_thread_reply", screen);
}

/// The screen with each run of reversed cells between `⟦` and `⟧`.
fn render_selected(app: &mut App, width: u16, height: u16) -> String {
    let buffer = cells(app, width, height);
    let reversed = |x: u16, y: u16| x < width && buffer[(x, y)].modifier.contains(ratatui::style::Modifier::REVERSED);
    let row = |y: u16| {
        let mut row = String::new();
        for x in 0..width {
            if reversed(x, y) && (x == 0 || !reversed(x - 1, y)) {
                row.push('⟦');
            }
            row.push_str(buffer[(x, y)].symbol());
            if reversed(x, y) && !reversed(x + 1, y) {
                row.push('⟧');
            }
        }
        row.trim_end().to_owned()
    };
    (0..height).map(row).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_drag_in_the_diff_copies_only_the_code_text_and_lights_it() {
    let mut app = with_review();
    let (x, y) = spot(&mut app, "let client = Client::new()", 120, 24);
    let actions = drag(&mut app, (x, y), (x + 9, y + 1), 120, 24);
    let text = "let client = Client::new();\n    let client".to_owned();
    assert_eq!(actions, vec![Action::Copy { text, done: "copied 2 lines".into() }]);
    insta::assert_snapshot!("diff_selection", render_selected(&mut app, 120, 24));
    press(&mut app, "j");
    assert!(!render_selected(&mut app, 120, 24).contains('⟦'), "the next key clears the highlight");
}

#[test]
fn a_drag_in_the_thread_pane_copies_the_note_as_drawn_without_its_header() {
    let mut app = with_review();
    walk_to_any_thread(&mut app, Toward::Next);
    app.handle_key(code(KeyCode::Enter));
    let open = app.open.as_mut().unwrap();
    let mut threads = open.review.threads.to_vec();
    let thread = threads.iter_mut().find(|t| t.notes[0].body == "Why drop the plain client?").unwrap();
    thread.notes[0].body = "Why drop the `plain` client?\n- keep `Client::new`".into();
    open.review.threads = threads.into();
    let (x, y) = spot(&mut app, "plain", 120, 24);
    let word = drag(&mut app, (x, y), (x + 4, y), 120, 24);
    assert_eq!(word, vec![Action::Copy { text: "plain".into(), done: "copied 1 line".into() }]);
    let (x, y) = spot(&mut app, "Why drop", 120, 24);
    let actions = drag(&mut app, (x, y), (x + 60, y + 5), 120, 24);
    let text = "Why drop the  plain  client?\n\n• keep  Client::new ".to_owned();
    assert_eq!(actions, vec![Action::Copy { text, done: "copied 3 lines".into() }]);
    insta::assert_snapshot!("thread_selection", render_selected(&mut app, 120, 24));
}

#[test]
fn in_a_short_zen_column_enter_in_every_thread_shows_the_diff_and_l_or_t_bring_the_list_back() {
    let mut app = with_review();
    press(&mut app, "zzT");
    assert_eq!((listed_place(&app), app.focus), (Some(Place::All), Focus::Side));
    let list = render(&mut app, 138, 24);
    assert!(list.contains("the whole MR · 3 threads") && !list.contains("@@ -12,4"), "the list takes the diff's column:\n{list}");
    walk_to_thread(&mut app, Toward::Next);
    walk_to_thread(&mut app, Toward::Next);
    app.handle_key(code(KeyCode::Enter));
    let open = app.open.as_ref().unwrap();
    assert_eq!(open.row().and_then(|row| open.review.place_of(row)), Some(Place::Line { file: 0, new: None, old: Some(13) }));
    assert_eq!((listed_place(&app), app.focus, app.layout.zen), (Some(Place::All), Focus::Review, true), "the diff shows the line, in zen");
    assert!(render(&mut app, 138, 24).contains("▎✓   13      -    let client = Client::new();"));
    press(&mut app, "l");
    assert_eq!((listed_place(&app), app.focus), (Some(Place::All), Focus::Side), "l on the marked line goes back to the list");
    assert_eq!(focused_thread(&app).as_deref(), Some("c0ffee00c0ffee00"), "on the thread it left");
    insta::assert_snapshot!("every_thread_zen_back", render(&mut app, 138, 24));
    press(&mut app, "hT");
    assert_eq!((listed_place(&app), app.focus), (Some(Place::All), Focus::Side), "T from the diff shows the hidden list");
    press(&mut app, "T");
    assert_eq!((listed_place(&app), app.focus, app.layout.zen), (None, Focus::Review, true), "T on the list closes it");
}

#[test]
fn snapshot_every_thread_mine() {
    let mut app = with_review();
    press(&mut app, "zzTm");
    let mine = render(&mut app, 200, 50);
    let pane = mine.split("─ the whole MR · mine · 1 of 3 threads").nth(1).unwrap_or_else(|| panic!("the title on the rule:\n{mine}"));
    assert!(!pane.contains("on the MR"), "{mine}");
    insta::assert_snapshot!("every_thread_zen_mine", mine);
    app.me = "omar".into();
    press(&mut app, "mm");
    let none = render(&mut app, 100, 12);
    assert!(none.contains("the whole MR · mine · 0 of 3 threads") && none.contains("you take part in no thread · m shows them all"));
    insta::assert_snapshot!("every_thread_mine_empty", none);
}

#[test]
fn a_peek_badges_the_first_header_row_in_every_layout_and_leaves_the_pipeline_link_on_its_word() {
    let mut app = with_review();
    let first_row =
        |app: &mut App| render(app, 160, 45).lines().find(|l| l.contains("omar") && !l.contains("omar · !")).unwrap().to_owned();
    assert!(!first_row(&mut app).contains("BEFORE"), "no badge while the diff shows");
    press(&mut app, "<");
    insta::assert_snapshot!("review_peek_before", render(&mut app, 160, 24));
    let buffer = cells(&mut app, 160, 24);
    let link = app.drawn.links.iter().find(|l| l.url.contains("/pipelines/")).unwrap();
    let under: String = (link.x..link.x + link.text.chars().count() as u16).map(|x| buffer[(x, link.y)].symbol().to_owned()).collect();
    assert_eq!(under, link.text, "the link still covers the pipeline word");
    let badge = (0..160).find(|&x| buffer[(x, link.y)].symbol() == "B").unwrap();
    let cell = &buffer[(badge, link.y)];
    assert_eq!((cell.fg, cell.bg), (app.theme.base, app.theme.danger), "BEFORE sits on the removed colour");
    assert!(cell.modifier.contains(ratatui::style::Modifier::BOLD));
    press(&mut app, ">>");
    assert!(first_row(&mut app).contains(" AFTER "), "{}", first_row(&mut app));
    press(&mut app, "zz");
    assert!(first_row(&mut app).contains(" AFTER "), "zen: {}", first_row(&mut app));
}

#[test]
fn below_120_columns_an_open_mr_shows_the_queue_only_while_it_has_the_keys() {
    let mut app = with_long_review();
    let reading = render(&mut app, 119, 24);
    assert!(!reading.contains("Queue"), "{reading}");
    assert_eq!((app.areas.queue.width, app.areas.review.width), (0, 119), "the diff takes the window");
    let before = app.open.as_ref().unwrap().selected;
    wheel(&mut app, true, 5, 10);
    assert_ne!(app.open.as_ref().unwrap().selected, before, "the wheel finds the diff where the queue was");
    press(&mut app, "h");
    insta::assert_snapshot!("queue_back_narrow", render(&mut app, 119, 24));
    assert_eq!((app.areas.queue.width, app.areas.review.x), (34, 34), "h brings the queue back");
    press(&mut app, "l");
    render(&mut app, 120, 24);
    assert_eq!(app.areas.queue.width, 34, "from 120 columns the queue stays beside the diff");
}

#[test]
fn below_120_columns_the_queue_shows_while_no_mr_is_open() {
    let mut app = with_queue();
    app.focus = Focus::Review;
    render(&mut app, 100, 24);
    assert_eq!(app.areas.queue.width, 34);
}

#[test]
fn a_narrow_window_numbers_each_line_once_and_a_wide_one_on_both_sides() {
    let mut app = with_review();
    let narrow = render(&mut app, 119, 24);
    assert!(narrow.contains("  ✓   13 -    let client = Client::new();"), "{narrow}");
    assert!(narrow.contains("      15      let response = client.charge(amount).await?;"), "{narrow}");
    let wide = render(&mut app, 120, 24);
    assert!(wide.contains("  ✓   13      -    let client = Client::new();"), "{wide}");
    assert!(wide.contains("      14   15      let response = client.charge(amount).await?;"), "{wide}");
}

#[test]
fn a_set_narrow_width_moves_the_queue_and_the_gutter_with_it() {
    let mut app = with_review();
    app.layout.widths = crate::config::Widths { narrow: 100, ..crate::config::Widths::default() };
    let roomy = render(&mut app, 110, 24);
    assert_eq!(app.areas.queue.width, 34, "110 columns are no longer narrow");
    assert!(roomy.contains("      14   15      let response"), "{roomy}");
    let narrow = render(&mut app, 99, 24);
    assert_eq!(app.areas.queue.width, 0);
    assert!(narrow.contains("      15      let response"), "{narrow}");
}

#[test]
fn in_a_narrow_window_a_drag_and_a_search_start_where_the_text_does() {
    let mut app = with_review();
    let (x, y) = spot(&mut app, "let client = Client::new()", 100, 24);
    assert_eq!(drag(&mut app, (x - 5, y), (x + 9, y), 100, 24), vec![], "the sign is no text");
    let past_the_thread_row = y + 2;
    let actions = drag(&mut app, (x - 4, y), (x + 9, past_the_thread_row), 100, 24);
    let text = "    let client = Client::new();\n    let client".to_owned();
    assert_eq!(actions, vec![Action::Copy { text, done: "copied 2 lines".into() }]);
    type_text(&mut app, "/pub");
    let found = render_selected(&mut app, 100, 24);
    assert!(found.contains("12  ⟦pub⟧ async fn charge"), "{found}");
}

#[test]
fn in_every_thread_the_wheel_moves_the_view_to_a_thread_away_from_the_reply_box() {
    let mut app = with_review();
    press(&mut app, "Tragreed");
    render(&mut app, 160, 12);
    wheel(&mut app, true, 130, 5);
    wheel(&mut app, true, 130, 5);
    let screen = render(&mut app, 160, 12);
    assert!(screen.contains("▎src/pay/charge.rs:-13"), "the cursor shows on the last thread:\n{screen}");
}

//! The MR the keys and the commands act on: the one place that says which, so none of them reaches for a row that is
//! not on screen.
use super::{App, Focus, Open};
use crate::forge::QueueMr;

#[derive(Debug)]
pub(super) enum MrHere<'a> {
    /// The queue's row under the cursor.
    Row(&'a QueueMr),
    /// The one whose diff has the keys.
    Open(&'a Open),
}

impl App {
    /// `None` with no MR under the keys, and in the diff while another MR is on its way to it.
    pub(super) fn mr_here(&self) -> Option<MrHere<'_>> {
        match self.focus {
            Focus::Queue => self.selected_mr().map(MrHere::Row),
            Focus::Review | Focus::Side => self.open.as_ref().filter(|_| self.still_loading().is_none()).map(MrHere::Open),
        }
    }

    /// `!42 is still loading`, while the diff shows another MR than the one asked for, or none.
    pub(super) fn still_loading(&self) -> Option<String> {
        let asked = self.opening.as_ref().filter(|asked| self.open.as_ref().is_none_or(|open| open.key != **asked))?;
        let name = if asked.is_local() { "the worktree".to_owned() } else { self.hosts.reference(asked) };
        Some(format!("{name} is still loading"))
    }
}

#[cfg(test)]
mod tests {
    use crate::act::{ROWS, Row as ActRow};
    use crate::tui::app::test_support::*;

    /// My own MR, so nothing but the rule keeps the keys off it.
    const HIDDEN: u64 = 41;
    const ASKED: u64 = 1521;

    fn mr_of(number: u64) -> MrKey {
        MrKey::new("acme/widgets", number)
    }

    /// The diff of `key`, as the forge answers it.
    fn opened(key: MrKey) -> Incoming {
        Incoming::Review { key, review: Box::new(review()), cached: None }
    }

    /// The queue's cursor on !41, with an agent and a place to share to.
    fn on_the_row_of_hidden() -> App {
        let mut app = with_queue();
        (app.agent, app.share_targets) = (true, vec![share_target(None)]);
        app.select_in_queue(&mr_of(HIDDEN));
        assert_eq!(app.selected_mr().map(|mr| mr.number), Some(HIDDEN));
        app
    }

    fn go_to_asked(app: &mut App) {
        assert_eq!(run_line(app, &format!("go acme/widgets!{ASKED}")), vec![Action::Open(mr_of(ASKED))]);
    }

    /// The diff of !1521 asked for by its number, beside the queue.
    fn loading_beside_the_queue() -> App {
        let mut app = on_the_row_of_hidden();
        render(&mut app, 170, 40);
        go_to_asked(&mut app);
        app
    }

    /// The diff of !1521 asked for by its number, with the queue out of sight.
    fn loading_over_the_queue() -> App {
        let mut app = on_the_row_of_hidden();
        phone(&mut app);
        go_to_asked(&mut app);
        app
    }

    /// The diff of !41 on screen, the one of !1521 on its way to it.
    fn loading_over_another_diff() -> App {
        let mut app = on_the_row_of_hidden();
        app.open_key(mr_of(HIDDEN));
        app.apply(opened(mr_of(HIDDEN)));
        app.take_actions();
        on_line(&mut app);
        go_to_asked(&mut app);
        app
    }

    fn while_loading() -> Vec<App> {
        let apps = vec![loading_beside_the_queue(), loading_over_the_queue(), loading_over_another_diff()];
        for app in &apps {
            assert_eq!((app.focus, app.opening.clone()), (Focus::Review, Some(mr_of(ASKED))));
        }
        apps
    }

    fn run_line(app: &mut App, line: &str) -> Vec<Action> {
        press(app, &format!(":{line}"));
        app.handle_key(code(KeyCode::Enter))
    }

    /// Nothing is asked for on an MR, and nothing waits for one more key to do it.
    fn assert_untouched(app: &App, actions: &[Action], pressed: &str) {
        let told = format!("{actions:?}");
        assert!(!told.contains(&format!("number: {HIDDEN}")) && !told.contains(&format!("merge_requests/{HIDDEN}")), "{pressed}: {told}");
        let asks = app.sharing.is_some() || app.title_target.is_some() || app.confirm.is_some();
        let writes = app.input.is_some() || app.publish.is_some() || app.brief.is_some() || app.react.is_some();
        assert!(!asks && !writes, "{pressed} opens a box on an MR");
    }

    #[test]
    fn no_key_reaches_the_row_of_the_hidden_queue_while_a_diff_loads() {
        let keys = |row: &'static ActRow| row.keys.iter().map(|key| (*key, crate::keymap::parse(key).unwrap()));
        for (name, sequence) in ROWS.iter().flat_map(keys) {
            for load in [loading_beside_the_queue, loading_over_the_queue] {
                let mut app = load();
                let sequence: Vec<KeyEvent> = sequence.iter().map(|key| key.event()).collect();
                let actions = press_keys(&mut app, &sequence);
                assert_untouched(&app, &actions, name);
            }
        }
    }

    #[test]
    fn no_command_reaches_the_row_of_the_hidden_queue_while_a_diff_loads() {
        for verb in crate::act::verbs() {
            for load in [loading_beside_the_queue, loading_over_the_queue] {
                let mut app = load();
                let actions = run_line(&mut app, &format!("{} Count the widgets", verb.word));
                assert_untouched(&app, &actions, verb.word);
                let actions = run_line(&mut app, verb.word);
                assert_untouched(&app, &actions, verb.word);
            }
        }
    }

    #[test]
    fn a_key_that_acts_on_the_mr_says_it_is_still_loading() {
        for key in ["K", "Y", "a", "A", "M", "H", "P", "R", "c", "s", "E", "+", "o", "y", "i", "p", "m"] {
            for mut app in while_loading() {
                let actions = press(&mut app, key);
                assert_untouched(&app, &actions, key);
                assert_eq!((actions, toast(&app)), (vec![], "!1521 is still loading"), "{key}");
            }
        }
    }

    #[test]
    fn a_command_that_acts_on_the_mr_says_it_is_still_loading() {
        for line in ["title Count the widgets", "copy", "approve", "publish", "share", "session", "session pick", "review", "threads"] {
            for mut app in while_loading() {
                let actions = run_line(&mut app, line);
                assert_untouched(&app, &actions, line);
                assert_eq!((actions, toast(&app)), (vec![], "!1521 is still loading"), ":{line}");
            }
        }
    }

    #[test]
    fn a_thread_of_the_diff_on_screen_takes_no_reply_while_another_one_loads() {
        for key in ["r", "R", "S", "+", "o"] {
            let mut app = on_the_mr_thread();
            app.opening = Some(mr_of(ASKED));
            assert_eq!((press(&mut app, key), app.input.is_some()), (vec![], false), "{key}");
            assert_eq!(toast(&app), "!1521 is still loading", "{key}");
        }
    }

    #[test]
    fn a_comment_the_forge_refused_opens_no_box_while_another_mr_loads() {
        let mut app = loading_over_another_diff();
        app.offer_again(&mr_of(HIDDEN), Input::Reply { thread: "aaaa".into() }, "why?".into());
        assert!(app.input.is_none() && app.is_unsent(&Input::Reply { thread: "aaaa".into() }));
    }

    #[test]
    fn enter_on_the_cover_of_the_open_mr_calls_the_other_one_off() {
        let mut app = loading_over_another_diff();
        app.focus = Focus::Queue;
        press(&mut app, "i");
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(mr_of(ASKED)));
        assert_eq!((app.open.map(|open| open.key), app.focus), (Some(mr_of(HIDDEN)), Focus::Review));
    }

    #[test]
    fn enter_on_the_row_of_the_open_mr_calls_the_other_one_off() {
        let mut app = loading_over_another_diff();
        app.focus = Focus::Queue;
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(mr_of(ASKED)));
        assert_eq!((app.open.map(|open| open.key), app.focus), (Some(mr_of(HIDDEN)), Focus::Review));
    }

    #[test]
    fn back_to_the_open_mr_before_the_next_one_landed_stays_on_it() {
        let mut app = with_review();
        press(&mut app, "]m[m");
        assert_eq!((app.opening, app.open.map(|open| open.key)), (None, Some(mr_key())));
    }

    #[test]
    fn once_it_shows_the_keys_act_on_it() {
        let mut app = loading_beside_the_queue();
        app.apply(opened(mr_of(ASKED)));
        app.take_actions();
        assert!(matches!(press(&mut app, "K").as_slice(), [Action::QuickReview(mr)] if mr.key == mr_of(ASKED)));
    }

    #[test]
    fn on_a_phone_a_command_leaves_the_diff_under_the_queue_alone() {
        for line in ["approve", "publish"] {
            let mut app = with_saved_draft();
            phone(&mut app);
            app.focus = Focus::Queue;
            assert_eq!((run_line(&mut app, line), app.publish.is_some()), (vec![], false), ":{line}");
            assert_eq!(toast(&app), "open the MR first", ":{line}");
        }
    }

    #[test]
    fn a_refused_command_never_runs_the_next_match_of_the_palette() {
        for line in ["view", "v", "a", "p"] {
            let mut app = loading_beside_the_queue();
            app.focus = Focus::Queue;
            assert_eq!((run_line(&mut app, line), toast(&app)), (vec![], "!1521 is still loading"), ":{line}");
        }
        for line in ["a", "p"] {
            let mut app = on_the_row_of_hidden();
            phone(&mut app);
            assert_eq!((run_line(&mut app, line), toast(&app)), (vec![], "open the MR first"), ":{line}");
        }
    }

    #[test]
    fn on_a_phone_the_commands_that_only_read_still_open_from_the_queue() {
        for line in ["threads", "commits"] {
            let mut app = with_review();
            phone(&mut app);
            app.focus = Focus::Queue;
            run_line(&mut app, line);
            assert_eq!(app.focus, Focus::Side, ":{line}");
        }
    }

    #[test]
    fn esc_while_the_first_mr_loads_shows_the_queue_the_keys_act_on() {
        let mut app = app();
        app.start_on(mr_of(ASKED));
        app.apply(queue_answer(None, sections(), false));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.focus, app.layout.zen), (Focus::Queue, false));
    }

    #[test]
    fn enter_on_a_cover_opens_its_mr_when_the_queue_moved_under_it() {
        let mut app = on_the_row_of_hidden();
        press(&mut app, "i");
        app.queue_selected += 1;
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(mr_of(HIDDEN))]);
    }
}

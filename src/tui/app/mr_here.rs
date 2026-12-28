//! The MR a review, a share, a session or a new title is for, and why there is none: the one place that says which, so none of
//! them reaches for a row that is not on screen. On the tracks, a key that only opens an MR reads `Tracks::mr_to_open`.
use super::local::reads_the_open_diff;
use super::queue::QueueRow;
use super::{App, Focus, Open};
use crate::act::Act;
use crate::forge::{MrKey, QueueMr};
use crate::track::TrackStep;

#[derive(Debug)]
pub(super) enum MrHere<'a> {
    /// The queue's row under the cursor, or the MR of the track's step under it.
    Row(&'a QueueMr),
    /// The one whose diff has the keys.
    Open(&'a Open),
}

impl MrHere<'_> {
    pub(super) fn key(&self) -> MrKey {
        match self {
            Self::Row(row) => row.key(),
            Self::Open(open) => open.key.clone(),
        }
    }

    fn web_url(&self) -> &str {
        match self {
            Self::Row(row) => &row.web_url,
            Self::Open(open) => &open.review.mr.web_url,
        }
    }
}

impl App {
    /// `None` with no MR under the keys, and in the diff while another MR is on its way to it.
    pub(super) fn mr_here(&self) -> Option<MrHere<'_>> {
        self.mr_under_keys_of(self.focus)
    }

    /// `mr_here`, were the keys in `pane`.
    pub(super) fn mr_under_keys_of(&self, pane: Focus) -> Option<MrHere<'_>> {
        match pane {
            Focus::Queue => self.selected_mr().map(MrHere::Row),
            Focus::Tracks => self.tracks.mr_to_act_on().map(MrHere::Row),
            Focus::Review | Focus::Side => self.open.as_ref().filter(|_| self.still_loading().is_none()).map(MrHere::Open),
        }
    }

    /// Why the row under the cursor of the tracks has no MR to act on; `None` off the tracks, and with no row there.
    pub(super) fn why_no_mr_here(&self) -> Option<String> {
        if self.focus != Focus::Tracks {
            return None;
        }
        if self.tracks.is_on_a_whole_track() {
            return Some("this row is a track: enter shows its MRs".to_owned());
        }
        if let Some(joined) = self.tracks.joined_here() {
            return Some(format!("{} may do {}: accept it under TO CHECK first", self.hosts.reference(&joined.mr.key()), joined.step));
        }
        self.tracks.step_here().map(TrackStep::why_no_mr)
    }

    /// A key or a command that needs an MR found none under the cursor.
    pub(super) fn say_no_mr_here(&mut self) {
        self.toast(self.why_no_mr_here().unwrap_or_else(|| "select an MR first".to_owned()));
    }

    /// Why a key for the open MR is refused: a list beside the diff has the keys on the row of another MR.
    pub(super) fn why_not_the_open_mr(&self, pane: Focus) -> Option<String> {
        if pane == Focus::Queue
            && let Some(reason) = self.why_not_the_open_mr_on_a_stack()
        {
            return Some(reason);
        }
        let row = match pane {
            Focus::Queue => self.selected_mr(),
            Focus::Tracks => self.tracks.mr_to_open(),
            Focus::Review | Focus::Side => None,
        };
        let (row, open) = (row?.key(), &self.open.as_ref()?.key);
        let name = |key: &MrKey| self.hosts.reference(key);
        // On a step with several MRs, `l` goes back to the open one.
        let key = if pane == Focus::Tracks && self.tracks.is_on_the_step_of(open) { "enter" } else { "l" };
        (row != *open).then(|| format!("the open MR is {}, not {1}: tab goes back to it, {key} opens {1}", name(open), name(&row)))
    }

    /// Why `act`, typed with the MR `named`, is refused: it acts on another one. `typed` is how the reader wrote it.
    pub(super) fn why_not_the_named_mr(&self, act: Act, named: &MrKey, typed: &str) -> Option<String> {
        let pane = if reads_the_open_diff(act) { Focus::Review } else { self.focus };
        let Some(here) = self.mr_under_keys_of(pane) else {
            let loading = self.still_loading().filter(|_| matches!(pane, Focus::Review | Focus::Side));
            return Some(loading.unwrap_or_else(|| format!("no MR to act on: `:go {typed}` opens it")));
        };
        let which = match here {
            MrHere::Row(_) => "the MR under the cursor",
            MrHere::Open(_) => "the open MR",
        };
        let key = here.key();
        (!key.is_same_mr(named)).then(|| format!("{which} is {}: `:go {typed}` opens the other", self.name_for_go(&key, here.web_url())))
    }

    /// The row of a whole stack names each of its MRs, and none to open.
    fn why_not_the_open_mr_on_a_stack(&self) -> Option<String> {
        let rows = self.queue_rows();
        let QueueRow::Stack { mrs, .. } = rows.get(self.queue_selected)? else { return None };
        let open = &self.open.as_ref()?.key;
        let is_another = !mrs.iter().any(|mr| mr.key() == *open);
        is_another.then(|| format!("the open MR is {}, which is not in this stack: tab goes back to it", self.hosts.reference(open)))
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
    use crate::act::{Act, ROWS, Row as ActRow};
    use crate::forge::Sections;
    use crate::tui::app::queue::QueueRow;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    /// My own MR, so nothing but the rule keeps the keys off it.
    const HIDDEN: u64 = 411;
    const ASKED: u64 = 1521;

    fn mr_of(number: u64) -> MrKey {
        MrKey::new("acme/widgets", number)
    }

    /// Three stacks in the queue, mine unfolded and the cursor on its !411, with an agent and a place to share to.
    fn on_the_row_of_hidden() -> App {
        let mut app = scoped_app();
        (app.agent, app.share_targets) = (true, vec![share_target(None)]);
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        app.select_in_queue(&mr_of(HIDDEN));
        press(&mut app, "zo");
        app.select_in_queue(&mr_of(HIDDEN));
        while app.selected_mr().is_none() {
            app.handle_key(code(KeyCode::Down));
        }
        assert_eq!(app.selected_mr().map(|mr| mr.number), Some(HIDDEN));
        app
    }

    /// The diff of !1521 asked for from the page of its track.
    fn loading_from_a_track() -> App {
        let mut app = on_the_row_of_hidden();
        render(&mut app, 170, 40);
        app.tracks.open_on_mr(&mr_of(ASKED));
        app.go_in(trail::Zoom::Track);
        app.handle_key(code(KeyCode::Enter));
        app.select_in_queue(&mr_of(HIDDEN));
        app
    }

    /// The diff of !1521 asked for by its number, with the queue out of sight.
    fn loading_from_the_queue() -> App {
        let mut app = on_the_row_of_hidden();
        render(&mut app, 60, 40);
        app.open_key(mr_of(ASKED));
        app.select_in_queue(&mr_of(HIDDEN));
        app
    }

    /// The diff of !411 on screen, the one of !1521 on its way to it.
    fn loading_over_another_diff() -> App {
        let mut app = on_the_row_of_hidden();
        app.open_key(mr_of(HIDDEN));
        app.apply(opened(mr_of(HIDDEN)));
        app.take_actions();
        on_line(&mut app);
        app.open_key(mr_of(ASKED));
        app.select_in_queue(&mr_of(HIDDEN));
        app
    }

    fn while_loading() -> Vec<App> {
        let apps = vec![loading_from_a_track(), loading_from_the_queue(), loading_over_another_diff()];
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
    fn no_key_and_no_command_reaches_the_row_of_the_hidden_queue_while_a_diff_loads() {
        let keys = |row: &'static ActRow| row.keys.iter().map(|key| (*key, crate::keymap::parse(key).unwrap()));
        for (name, sequence) in ROWS.iter().flat_map(keys) {
            for load in [loading_from_a_track, loading_from_the_queue] {
                let mut app = load();
                let sequence: Vec<KeyEvent> = sequence.iter().map(|key| key.event()).collect();
                let actions = press_keys(&mut app, &sequence);
                assert_untouched(&app, &actions, name);
            }
        }
        for verb in crate::act::verbs() {
            for load in [loading_from_a_track, loading_from_the_queue] {
                let mut app = load();
                let actions = run_line(&mut app, &format!("{} Count the widgets", verb.word));
                assert_untouched(&app, &actions, verb.word);
                let actions = run_line(&mut app, verb.word);
                assert_untouched(&app, &actions, verb.word);
            }
        }
    }

    #[test]
    fn what_acts_on_the_mr_says_it_is_still_loading() {
        for key in ["K", "Y", "a", "A", "M", "H", "P", "R", "c", "s", "E", "+", "o", "y", "i", "p", "m"] {
            for mut app in while_loading() {
                let actions = press(&mut app, key);
                assert_untouched(&app, &actions, key);
                assert_eq!((actions, toast(&app)), (vec![], "!1521 is still loading"), "{key}");
            }
        }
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
            assert_eq!((press(&mut app, key), app.input.is_some(), toast(&app)), (vec![], false, "!1521 is still loading"), "{key}");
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
        assert_eq!((app.shown_key(), app.focus), (Some(&mr_of(HIDDEN)), Focus::Review));
    }

    #[test]
    fn the_drafts_of_a_worktree_are_not_sent_while_another_one_loads() {
        let mut app = local_app();
        app.opening = Some(MrKey { number: local_key().number + 1, ..local_key() });
        assert_eq!((run_line(&mut app, "send"), toast(&app)), (vec![], "the worktree is still loading"));
    }

    #[test]
    fn once_it_shows_the_keys_act_on_it() {
        let mut app = loading_from_a_track();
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
            assert_eq!((run_line(&mut app, line), toast(&app)), (vec![], "open the MR first"), ":{line}");
            assert!(app.publish.is_none());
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
    fn on_a_phone_a_command_that_only_reads_is_refused_on_the_row_of_another_mr() {
        for line in ["threads", "commits", "view src/sum.rs"] {
            let mut app = on_another_queue_row();
            phone(&mut app);
            app.take_actions();
            assert_eq!(
                (run_line(&mut app, line), toast(&app)),
                (vec![], "the open MR is !411, not !412: tab goes back to it, l opens !412"),
                ":{line}"
            );
        }
    }

    const ON_THE_OPEN_MR: [&str; 5] = ["approve", "publish", "threads", "commits", "view src/sum.rs"];

    /// The diff of !411 on screen, the keys on the track beside it, on !412.
    fn on_another_step() -> App {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        press(&mut app, "g");
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Enter)]);
        app.apply(opened(mr_of(HIDDEN)));
        press_keys(&mut app, &[code(KeyCode::Esc), code(KeyCode::Down)]);
        app
    }

    /// The diff of !411 on screen, the keys on the queue beside it, on !412.
    fn on_another_queue_row() -> App {
        let mut app = on_the_row_of_hidden();
        render(&mut app, 170, 40);
        app.open_key(mr_of(HIDDEN));
        app.apply(opened(mr_of(HIDDEN)));
        app.focus = Focus::Queue;
        app.handle_key(code(KeyCode::Down));
        app
    }

    #[test]
    fn a_command_on_the_open_mr_is_refused_on_the_row_of_another_one() {
        for line in ON_THE_OPEN_MR {
            for mut app in [on_another_step(), on_another_queue_row()] {
                app.take_actions();
                assert_eq!(
                    (run_line(&mut app, line), toast(&app)),
                    (vec![], "the open MR is !411, not !412: tab goes back to it, l opens !412"),
                    ":{line}"
                );
                assert!(app.publish.is_none() && app.open.as_ref().is_some_and(|open| !open.side_open()), ":{line}");
                app.handle_key(code(KeyCode::Up));
                app.toast = None;
                run_line(&mut app, line);
                assert!(app.live_toast().is_none_or(|toast| !toast.text.starts_with("the open MR is")), ":{line} on its own row");
            }
        }
    }

    #[test]
    fn a_review_that_names_the_open_mr_is_refused_on_the_row_of_another_one() {
        for mut app in [on_another_step(), on_another_queue_row()] {
            app.agent = true;
            app.take_actions();
            assert_eq!(
                (run_line(&mut app, "review !411"), toast(&app)),
                (vec![], "the MR under the cursor is !412: `:go !411` opens the other")
            );
            assert!(matches!(run_line(&mut app, "review !412").as_slice(), [Action::QuickReview(mr)] if mr.key == mr_of(412)));
        }
    }

    #[test]
    fn l_opens_the_mr_the_refusal_names() {
        for mut app in [on_another_step(), on_another_queue_row()] {
            assert_eq!(press(&mut app, "l"), vec![Action::Open(mr_of(412))]);
        }
    }

    /// The diff of !`number` on screen, opened by its number, and the keys back on the queue beside it.
    fn on_the_queue_after_going_to(number: u64) -> App {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        render(&mut app, 170, 40);
        assert_eq!(run_line(&mut app, &format!("go !{number}")), vec![Action::Open(mr_of(number))]);
        app.apply(opened(mr_of(number)));
        app.take_actions();
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Queue);
        app
    }

    #[test]
    fn going_to_an_mr_of_the_queue_puts_the_cursor_on_its_row_in_its_stack() {
        for line in ON_THE_OPEN_MR {
            let mut app = on_the_queue_after_going_to(ASKED);
            assert_eq!(app.selected_mr().map(|mr| mr.number), Some(ASKED));
            run_line(&mut app, line);
            assert!(app.live_toast().is_none_or(|toast| !toast.text.starts_with("the open MR is")), ":{line}: {}", toast(&app));
        }
    }

    #[test]
    fn the_next_mr_of_the_queue_leaves_its_stack_folded() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        for _ in 0..4 {
            press(&mut app, "]m");
        }
        let has_open_stack = app.queue_rows().iter().any(|row| matches!(row, QueueRow::Stack { open: true, .. }));
        assert!(!has_open_stack && app.shown_key().or(app.opening.as_ref()).is_some());
    }

    #[test]
    fn opening_an_mr_two_sections_list_leaves_the_cursor_on_the_row_pressed() {
        let twice = mergeable(stacked(7, "nina", "feat: bar", ("bar", 7), 1));
        let mut app = with_queue();
        app.apply(queue_answer(None, Sections { to_review: vec![twice.clone()], mine: vec![twice], ..Sections::default() }, false));
        app.queue_last();
        while app.selected_mr().is_none() {
            app.handle_key(code(KeyCode::Up));
        }
        let row = app.queue_selected;
        assert_ne!(app.queue_rows().iter().position(|row| row.shows(&mr_of(7))), Some(row));
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.queue_selected, row);
    }

    #[test]
    fn tab_goes_back_to_the_diff_of_an_mr_in_no_list_as_the_refusal_says() {
        let mut app = on_the_queue_after_going_to(9999);
        run_line(&mut app, "threads");
        assert!(toast(&app).starts_with("the open MR is !9999, not !") && toast(&app).contains(": tab goes back to it"), "{}", toast(&app));
        assert_eq!(app.handle_key(code(KeyCode::Tab)), vec![]);
        assert_eq!((app.focus, app.shown_key()), (Focus::Review, Some(&mr_of(9999))));
        run_line(&mut app, "threads");
        assert!(app.open.as_ref().is_some_and(Open::side_open));
    }

    #[test]
    fn tab_goes_back_to_the_open_diff_from_the_step_of_another_mr() {
        let mut app = on_another_step();
        app.handle_key(code(KeyCode::Tab));
        assert_eq!((app.focus, app.shown_key()), (Focus::Review, Some(&mr_of(HIDDEN))));
    }

    #[test]
    fn tab_does_nothing_with_no_diff_to_go_back_to() {
        let mut app = scoped_app();
        app.handle_key(code(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn the_start_of_a_refused_command_runs_no_other_one() {
        for typed in [":v", ":a", ":p", ":vi", ":vie", ":Vi", ":VIEW", ":app", ":pub", ":thr", ":com"] {
            let mut app = on_another_queue_row();
            app.take_actions();
            assert_eq!(
                (command(&mut app, typed), toast(&app)),
                (vec![], "the open MR is !411, not !412: tab goes back to it, l opens !412"),
                "{typed}"
            );
        }
        let mut app = on_another_queue_row();
        assert_eq!((command(&mut app, ":sen"), toast(&app)), (vec![], "`send` does nothing here"));
        assert!(matches!(command(&mut app, ":rev").as_slice(), [Action::QuickReview(mr)] if mr.key == mr_of(412)));
    }

    #[test]
    fn a_command_on_the_open_mr_is_refused_on_a_stack_that_does_not_hold_it() {
        let mut app = on_another_queue_row();
        while !matches!(app.queue_rows().get(app.queue_selected), Some(QueueRow::Stack { mrs, .. }) if mrs[0].number == ASKED) {
            app.handle_key(code(KeyCode::Down));
        }
        app.take_actions();
        assert_eq!(
            (command(&mut app, ":approve"), toast(&app)),
            (vec![], "the open MR is !411, which is not in this stack: tab goes back to it")
        );
        app.queue_selected = 0;
        while !matches!(app.queue_rows().get(app.queue_selected), Some(QueueRow::Stack { .. })) {
            app.handle_key(code(KeyCode::Down));
        }
        assert_eq!(app.refusal(Act::PublishCommand), None, "its own stack");
    }

    /// Step C of the plan has two MRs: the diff of the one that is not next shows, the keys on the step beside it.
    fn on_a_step_with_two_mrs() -> (App, u64) {
        let on_c = |number: u64| QueueMr {
            description: format!("Plan: {PLAN}#C"),
            ..mergeable(stacked(number, "nina", "feat: bar", ("bar", number), 1))
        };
        let mut app = on_tracks(Sections { mine: vec![on_c(450), on_c(460)], ..Sections::default() });
        app.apply(plan_lands());
        press(&mut app, "g");
        render(&mut app, 170, 40);
        app.handle_key(code(KeyCode::Enter));
        app.tracks.open_on_mr(&mr_of(450));
        let next = app.tracks.mr_to_open().unwrap().number;
        let other = if next == 450 { 460 } else { 450 };
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(mr_of(next)));
        app.open_key(mr_of(other));
        app.apply(opened(mr_of(other)));
        press(&mut app, "h");
        app.take_actions();
        assert_eq!((app.focus, app.shown_key(), app.tracks.is_beside_the_diff()), (Focus::Tracks, Some(&mr_of(other)), true));
        (app, next)
    }

    #[test]
    fn on_a_step_with_two_mrs_enter_opens_the_one_the_refusal_names() {
        let (mut app, next) = on_a_step_with_two_mrs();
        command(&mut app, ":approve");
        assert!(toast(&app).ends_with(&format!("enter opens !{next}")), "{}", toast(&app));
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(mr_of(next))]);
    }

    #[test]
    fn enter_on_a_cover_opens_its_mr_when_the_queue_moved_under_it() {
        let mut app = on_the_row_of_hidden();
        press(&mut app, "i");
        app.queue_selected += 1;
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(mr_of(HIDDEN))]);
    }
}

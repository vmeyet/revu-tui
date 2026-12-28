//! One track, `enter` on it or `-` from one of its MRs: its steps as a graph, the MRs that probably do one, and the story of the row
//! under the cursor.
use super::MrKey;
use crate::track::{Choice, Graph, Guess, Stage, Step, StepId, Track, TrackId};

/// What the cursor is on, by identity: a refresh may move its row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PageRow {
    Step(StepId),
    /// The MR of a guess.
    Guess(MrKey),
}

/// A guess the reader answered while the page shows, so its row stays there to take the answer back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Answer {
    pub(super) guess: Guess,
    pub(super) choice: Choice,
    /// What stood before it: an MR put in the track long ago goes back there.
    pub(super) before: Option<Choice>,
}

/// An MR that may do a step, and what the reader answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GuessRow<'a> {
    pub(crate) guess: &'a Guess,
    pub(crate) choice: Option<&'a Choice>,
}

/// Where the reader is in one track; what it shows comes from the track itself.
#[derive(Debug)]
pub(crate) struct TrackPage {
    pub(super) id: TrackId,
    pub(super) at: PageRow,
    pub(super) answers: Vec<Answer>,
    /// Laid out when the track changes, never per frame.
    pub(crate) graph: Graph,
    pub(crate) scroll: usize,
    /// Rows of the story scrolled off its top; the view stops it at the last page.
    pub(crate) story_scroll: usize,
}

impl TrackPage {
    /// `track` with the cursor on `step`, else on the one to look at first.
    pub(super) fn new(track: &Track, step: Option<StepId>) -> Self {
        let step = step.unwrap_or_else(|| step_to_look_at(track));
        Self { id: track.id.clone(), at: PageRow::Step(step), answers: vec![], graph: track.graph(), scroll: 0, story_scroll: 0 }
    }

    /// The page once its track, `before`, became `track`: the cursor follows the MR of its step to
    /// another step; when both left, it takes the step now in its place. From a guess that left, it goes to the step that one was
    /// about.
    pub(super) fn refreshed(self, before: Option<&Track>, track: &Track) -> Self {
        let graph = track.graph();
        if let Some(mr) = self.guessed_mr().filter(|mr| self.guesses(track).iter().any(|row| row.guess.mr.key() == **mr)) {
            return Self { id: track.id.clone(), at: PageRow::Guess(mr.clone()), graph, ..self };
        }
        let was = before.and_then(|before| self.step_in(before));
        let of_guess = || track.steps.iter().find(|step| self.guessed_mr().is_some_and(|mr| step.has_mr(mr)));
        let now = was.map_or_else(|| self.step_in(track).or_else(of_guess), |was| track.step_now(was));
        let step_of_the_guess = || {
            let guess = self.guess_in(before?)?.guess;
            track.steps.iter().find(|step| step.id == guess.step)
        };
        let in_its_place = || {
            let row = self.selected(before?).min(graph.rows.len().checked_sub(1)?);
            Some(&track.steps[graph.rows[row].step])
        };
        let step = now.or_else(step_of_the_guess).or_else(in_its_place).map_or_else(|| step_to_look_at(track), |step| step.id.clone());
        Self { id: track.id.clone(), at: PageRow::Step(step), graph, ..self }
    }

    /// The row under the cursor.
    pub(crate) fn selected(&self, track: &Track) -> usize {
        let row = match &self.at {
            PageRow::Step(id) => self.graph.rows.iter().position(|row| track.steps[row.step].id == *id),
            PageRow::Guess(mr) => {
                let place = self.guesses(track).iter().position(|row| row.guess.mr.key() == *mr);
                place.map(|place| self.graph.rows.len() + place)
            }
        };
        row.unwrap_or_default()
    }

    pub(super) fn rows(&self, track: &Track) -> usize {
        self.graph.rows.len() + self.guesses(track).len()
    }

    /// The step under the cursor; `None` on a guess.
    pub(super) fn step_in<'a>(&self, track: &'a Track) -> Option<&'a Step> {
        let PageRow::Step(id) = &self.at else { return None };
        track.steps.iter().find(|step| step.id == *id)
    }

    pub(super) fn step_id(&self) -> Option<&StepId> {
        if let PageRow::Step(id) = &self.at { Some(id) } else { None }
    }

    fn guessed_mr(&self) -> Option<&MrKey> {
        if let PageRow::Guess(mr) = &self.at { Some(mr) } else { None }
    }

    pub(super) fn guess_in<'a>(&'a self, track: &'a Track) -> Option<GuessRow<'a>> {
        let mr = self.guessed_mr()?;
        self.guesses(track).into_iter().find(|row| row.guess.mr.key() == *mr)
    }

    /// The guesses of `track`, with those answered since the page opened, by step then by MR so an answer moves no row.
    pub(crate) fn guesses<'a>(&'a self, track: &'a Track) -> Vec<GuessRow<'a>> {
        let answered = self.answers.iter().map(|answer| GuessRow { guess: &answer.guess, choice: Some(&answer.choice) });
        let is_open = |guess: &&Guess| self.answers.iter().all(|answer| answer.guess.mr.key() != guess.mr.key());
        let mut rows: Vec<GuessRow<'a>> =
            answered.chain(track.guesses.iter().filter(is_open).map(|guess| GuessRow { guess, choice: None })).collect();
        let place = |id: &StepId| track.steps.iter().position(|step| step.id == *id);
        rows.sort_by_cached_key(|row| (place(&row.guess.step), row.guess.mr.key()));
        rows
    }

    /// The reader's `choice` on `guess`, or its last one taken back when they make it again; gives what stands now. The cursor
    /// goes to its row, so the same key is there to undo it.
    pub(super) fn answer(&mut self, guess: &Guess, choice: Choice) -> Option<Choice> {
        self.at = PageRow::Guess(guess.mr.key());
        let known = self.answers.iter().position(|answer| answer.guess.mr.key() == guess.mr.key()).map(|at| self.answers.remove(at));
        let is_again = known.as_ref().is_some_and(|known| known.choice == choice);
        let was_added = guess.is_added_by_reader().then(|| Choice::Added(guess.step.clone()));
        let before = was_added.or_else(|| known?.before);
        if is_again || before.as_ref() == Some(&choice) {
            return before;
        }
        self.answers.push(Answer { guess: guess.clone(), choice: choice.clone(), before });
        Some(choice)
    }

    /// The reader left the page: an answer stands, and the cursor goes to the step it was about.
    pub(super) fn forget_answers(&mut self, track: Option<&Track>) {
        let answered = track.and_then(|track| self.guess_in(track)).filter(|row| row.choice.is_some());
        if let Some(step) = answered.map(|row| row.guess.step.clone()) {
            self.at = PageRow::Step(step);
        }
        self.answers = vec![];
    }

    /// Another step's story reads from its top.
    pub(super) fn select(&mut self, row: usize, track: &Track) {
        let guess = || Some(PageRow::Guess(self.guesses(track).get(row.checked_sub(self.graph.rows.len())?)?.guess.mr.key()));
        let picked = self.graph.rows.get(row).map(|row| PageRow::Step(track.steps[row.step].id.clone())).or_else(guess);
        if let Some(picked) = picked.filter(|picked| *picked != self.at) {
            self.at = picked;
            self.story_scroll = 0;
        }
    }
}

/// What waits on me first, else what can start, else the first step not merged.
fn step_to_look_at(track: &Track) -> StepId {
    let first = |wanted: fn(&Step) -> bool| track.steps.iter().find(|step| wanted(step));
    let step = track.first_on_me().or_else(|| first(Step::can_start)).or_else(|| first(|step| step.stage != Stage::Merged));
    step.unwrap_or(&track.steps[0]).id.clone()
}

#[cfg(test)]
mod tests {
    use crate::forge::{FoundMr, MrState, Sections, Size, SizeAt};
    use crate::track::{Plan, Plans};
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;
    use ratatui::style::Modifier;

    /// The bulk export plan open on its step `id`.
    fn on_step(id: &str) -> App {
        let mut app = on_plan();
        app.handle_key(code(KeyCode::Enter));
        select_step(&mut app, id);
        app
    }

    fn step_here(app: &App) -> String {
        let (track, page) = app.tracks.page().unwrap();
        page.step_in(track).unwrap().id.to_string()
    }

    #[test]
    fn a_track_at_every_width() {
        insta::assert_snapshot!("track_60", render(&mut on_step("B"), 60, 40));
        insta::assert_snapshot!("track_110", render(&mut on_step("B"), 110, 40));
        insta::assert_snapshot!("track_170", render(&mut on_step("D"), 170, 46));
    }

    #[test]
    fn a_step_shows_how_far_its_parts_went_and_the_question_that_blocks_it() {
        let steps = "- [ ] **A. Mail.**\n  - [x] A1. Read.\n  - [ ] A2. Sort.\n- [ ] **B. Send.** Needs A2. Blocked by open question 1.\n";
        let text = format!("# Digest\n\n## Steps\n{steps}\n## Open questions\n\n1. **Who pays.** Finance, or us?\n");
        let plan = Plan::parse("docs/plans/digest.md", &text).unwrap().of_mine();
        let mut app = on_tracks(Sections::default());
        app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans: vec![plan] })));
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        select_step(&mut app, "B");
        insta::assert_snapshot!("parts_110", render(&mut app, 110, 26));
    }

    #[test]
    fn a_stack_shows_as_a_graph_too() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        insta::assert_snapshot!("stack_110", render(&mut app, 110, 24));
    }

    #[test]
    fn a_dot_takes_the_colour_of_who_moves_its_step() {
        let mut app = on_step("B");
        let theme = app.theme;
        let buffer = render_buffer(&mut app, 60, 40);
        let colour = |text: &str| cell_of(&buffer, text).fg;
        assert_eq!((colour("◐"), colour("├─●"), colour("●"), colour("×")), (theme.warn, theme.faded, theme.success, theme.danger));
        assert!(cell_of(&buffer, "stream the rows  ").modifier.contains(Modifier::BOLD), "the step under the cursor");
    }

    #[test]
    fn enter_on_a_step_opens_its_mr_and_says_when_it_has_none() {
        let mut app = on_step("B");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(MrKey::new("acme/widgets", 420))]);
        for (step, why) in [("C", "no MR on C yet · y copies its brief"), ("A", "A is merged, and revu knows no MR of it")] {
            let mut app = on_step(step);
            assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
            assert_eq!((toast(&app), step_here(&app)), (why, step.to_owned()));
        }
    }

    #[test]
    fn y_copies_the_link_of_the_step_or_its_brief_and_nothing_once_merged() {
        let copied = |id: &str| match press(&mut on_step(id), "y").as_slice() {
            [Action::Copy { text, .. }] => Some(text.lines().last().unwrap().to_owned()),
            _ => None,
        };
        assert_eq!(copied("B").as_deref(), Some("https://gitlab.com/acme/widgets/-/merge_requests/420"));
        assert_eq!(copied("D"), Some(format!("Plan: {PLAN}#D")), "it waits, and may still be handed out");
        assert_eq!(copied("A"), None);
    }

    #[test]
    fn enter_on_a_step_that_can_start_opens_its_track_there() {
        let mut app = on_plan();
        select_last_step(&mut app);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!(step_here(&app), "C");
    }

    #[test]
    fn a_page_key_and_the_wheel_scroll_the_story_and_another_step_reads_from_its_top() {
        let mut app = on_step("B");
        let story = |app: &mut App| {
            render(app, 60, 24);
            app.tracks.page().unwrap().1.story_scroll
        };
        story(&mut app);
        press_keys(&mut app, &[ctrl('d'); 5]);
        let last = story(&mut app);
        app.handle_key(ctrl('d'));
        assert_eq!((story(&mut app), step_here(&app)), (last, "B".to_owned()), "never past its end");
        assert!(last > 10, "{last}");
        wheel(&mut app, false, 20, 18);
        assert_eq!(story(&mut app), last - 3);
        press(&mut app, "j");
        assert_eq!(story(&mut app), 0);
    }

    #[test]
    fn a_click_picks_a_step_and_the_wheel_walks_them() {
        let mut app = on_step("p1");
        click_row(&mut app, List::Tracks, 2);
        assert_eq!(step_here(&app), "B");
        wheel(&mut app, true, 20, 5);
        assert_eq!(step_here(&app), "C");
    }

    #[test]
    fn a_step_that_left_gives_the_cursor_to_the_one_in_its_place_under_the_new_id_of_the_track() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(step_here(&app), "!411");
        let mut merged = three_tracks();
        merged.mine.remove(0);
        app.apply(queue_answer(Some("acme/widgets"), merged, false));
        assert_eq!(step_here(&app), "!412");
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        assert_eq!(step_here(&app), "!412", "the same step, whatever comes above it");
    }

    #[test]
    fn a_stack_that_joins_a_plan_keeps_the_cursor_on_the_mr_of_its_step() {
        let mut app = on_tracks(stack_of_the_plan());
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "G");
        assert_eq!(step_here(&app), "!432");
        app.apply(plan_lands());
        assert_eq!(step_here(&app), "D");
    }

    #[test]
    fn a_track_that_leaves_the_queue_says_so_and_waits_for_its_return() {
        let mut app = on_step("D");
        let sections = app.sections.clone().unwrap();
        app.apply(queue_answer(Some("acme/widgets"), Sections::default(), false));
        assert!(render(&mut app, 60, 24).contains("this track left the queue"));
        assert_eq!((press(&mut app, "jGoy"), app.handle_key(code(KeyCode::Enter))), (vec![], vec![]));
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        assert_eq!(step_here(&app), "D");
    }

    #[test]
    fn a_long_track_scrolls_to_its_last_step_and_what_to_check() {
        let mut app = on_step("p1");
        press(&mut app, "G");
        let screen = render(&mut app, 60, 24);
        assert!(screen.contains("Tell support") && screen.contains("TO CHECK · 1"), "{screen}");
    }

    #[test]
    fn a_page_of_any_size_draws() {
        let mut app = on_step("D");
        for (width, height) in [(1, 1), (8, 5), (24, 16), (89, 19), (90, 12), (300, 6)] {
            render(&mut app, width, height);
        }
    }

    #[test]
    fn share_takes_the_mr_of_the_step_and_not_the_commit_the_page_hides() {
        let mut app = with_commit_diff();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: three_tracks(), opened: HashMap::new(), cached: false });
        app.share_targets = vec![share_target(None)];
        app.show_all_tracks();
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, ":share");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.sharing.take().unwrap().fields.reference, "!411");
    }

    /// The diff of the track's first MR, entered from its page, the keys in it.
    fn beside_the_diff(sections: Sections) -> App {
        let mut app = on_tracks(sections);
        render(&mut app, 110, 40);
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Enter)]);
        answered(app)
    }

    fn answered(mut app: App) -> App {
        let key = app.shown_key().cloned().unwrap();
        app.apply(opened(key));
        app
    }

    #[test]
    fn the_track_takes_the_place_of_the_queue_beside_the_diff() {
        let mut app = on_step("B");
        app.handle_key(code(KeyCode::Enter));
        let mut app = answered(app);
        insta::assert_snapshot!("beside_170", render(&mut app, 170, 30));
        assert!(!render(&mut app, 110, 30).contains("1 of 4 merged"), "the diff has the window, as beside the queue");
        app.handle_key(code(KeyCode::Esc));
        insta::assert_snapshot!("beside_110", render(&mut app, 110, 30));
    }

    #[test]
    fn next_mr_walks_the_track_the_diff_was_entered_from() {
        let mut app = beside_the_diff(three_tracks());
        assert_eq!(press(&mut app, "[m"), vec![]);
        assert_eq!(toast(&app), "the first MR of the track");
        for step in ["!412", "!413", "!414"] {
            press(&mut app, "]m");
            assert_eq!((step_here(&app), app.focus), (step.to_owned(), Focus::Review));
        }
        press(&mut app, "]m");
        assert_eq!(toast(&app), "the last MR of the track");
    }

    #[test]
    fn next_mr_walks_the_queue_again_once_another_way_led_to_the_diff() {
        let mut app = beside_the_diff(three_tracks());
        app.open_key(MrKey::new("acme/widgets", 1523));
        assert!(app.tracks.page().is_none(), "the MR is in another track");
        press(&mut app, "]m");
        assert_eq!(app.shown_key().unwrap().number, 1524);
    }

    #[test]
    fn zen_and_next_mr_work_from_the_track_beside_the_diff() {
        let mut app = beside_the_diff(three_tracks());
        press(&mut app, "h]m");
        assert_eq!((app.shown_key().unwrap().number, app.focus), (412, Focus::Review));
        let mut app = answered(app);
        press(&mut app, "hzz");
        assert!(app.layout.zen && app.focus == Focus::Review);
    }

    #[test]
    fn right_from_the_track_beside_the_diff_opens_the_step_or_goes_back_to_the_diff_when_it_has_no_mr() {
        let mut app = beside_the_diff(three_tracks());
        press(&mut app, "hj");
        assert_eq!(press(&mut app, "l"), vec![Action::Open(MrKey::new("acme/widgets", 412))]);
        let mut app = on_step("B");
        render(&mut app, 110, 40);
        app.handle_key(code(KeyCode::Enter));
        let mut app = answered(app);
        press(&mut app, "hj");
        assert_eq!((step_here(&app), press(&mut app, "l")), ("C".to_owned(), vec![]));
        assert_eq!(app.focus, Focus::Review);
    }

    #[test]
    fn a_command_acts_on_the_diff_the_track_sits_beside() {
        let mut app = beside_the_diff(three_tracks());
        press(&mut app, "h:threads");
        app.handle_key(code(KeyCode::Enter));
        assert!(app.open.as_ref().unwrap().pane.is_some());
    }

    #[test]
    fn a_page_key_beside_the_diff_moves_the_cursor_as_no_story_shows() {
        let mut app = beside_the_diff(Sections { open: three_tracks().open, ..Sections::default() });
        press(&mut app, "h");
        render(&mut app, 110, 20);
        let before = step_here(&app);
        app.handle_key(ctrl('d'));
        assert_ne!(step_here(&app), before);
    }

    #[test]
    fn a_first_mr_that_fails_to_open_beside_its_track_gives_the_page_of_the_track_back() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Enter), code(KeyCode::Esc)]);
        let key = app.shown_key().cloned().unwrap();
        app.apply(Incoming::Failed { what: Failure::Open { key }, message: "offline".into() });
        assert!(app.tracks_hide_the_diff() && app.tracks.page().is_some());
    }

    #[test]
    fn a_track_that_left_the_queue_says_so_beside_the_diff_too() {
        let mut app = beside_the_diff(three_tracks());
        app.apply(queue_answer(Some("acme/widgets"), Sections::default(), false));
        assert!(render(&mut app, 170, 24).contains("this track left the queue"));
    }

    #[test]
    fn a_click_on_the_track_beside_the_diff_picks_a_step_and_a_second_one_opens_it() {
        let mut app = beside_the_diff(three_tracks());
        press(&mut app, "h");
        assert_eq!(click_row(&mut app, List::Tracks, 2), vec![]);
        assert_eq!(step_here(&app), "!413");
        assert_eq!(click_row(&mut app, List::Tracks, 2), vec![Action::Open(MrKey::new("acme/widgets", 413))]);
    }

    #[test]
    fn beside_a_right_pane_the_track_takes_its_place_while_it_has_the_keys() {
        let mut app = beside_the_diff(three_tracks());
        render(&mut app, 130, 40);
        press(&mut app, "thh");
        render(&mut app, 130, 40);
        assert_eq!(app.focus, Focus::Tracks);
        assert!(app.areas.tracks.width > 0 && app.areas.review.width > 0);
    }

    #[test]
    fn next_mr_keeps_to_the_queue_when_it_meets_the_track_again() {
        let mut app = beside_the_diff(three_tracks());
        app.open_key(MrKey::new("acme/widgets", 72));
        press(&mut app, "]m");
        assert_eq!((app.shown_key().unwrap().number, app.tracks.page().is_none()), (411, true));
        press(&mut app, "]m]m]m]m");
        assert_eq!(app.shown_key().unwrap().number, 71, "on past the end of the track");
    }

    #[test]
    fn a_failed_open_puts_back_what_was_beside_the_diff_that_stays() {
        let mut app = beside_the_diff(three_tracks());
        let elsewhere = MrKey::new("acme/widgets", 1523);
        app.open_key(elsewhere.clone());
        app.apply(Incoming::Failed { what: Failure::Open { key: elsewhere.clone() }, message: "offline".into() });
        assert_eq!(step_here(&app), "!411", "the track of the diff still open");
        app.open_key(elsewhere.clone());
        app.apply(opened(elsewhere));
        app.show_all_tracks();
        press(&mut app, "g");
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Enter)]);
        let key = app.shown_key().cloned().unwrap();
        app.apply(Incoming::Failed { what: Failure::Open { key }, message: "offline".into() });
        assert!(app.tracks.page().is_none(), "the diff still open is of another track");
        assert_eq!(app.focus, Focus::Review);
    }

    #[test]
    fn up_from_a_track_that_left_goes_to_all_tracks() {
        let mut app = beside_the_diff(three_tracks());
        press(&mut app, "h");
        app.apply(queue_answer(Some("acme/widgets"), many_tracks("lea", 1), false));
        press(&mut app, "-");
        assert!(app.tracks_hide_the_diff() && !app.tracks.shows_one());
    }

    #[test]
    fn next_mr_goes_on_from_the_place_of_one_that_merged() {
        let mut app = beside_the_diff(three_tracks());
        press(&mut app, "]m]m");
        let mut app = answered(app);
        let mut merged = three_tracks();
        merged.mine[3].target_branch = "export-2".into();
        merged.mine.remove(2);
        app.apply(queue_answer(Some("acme/widgets"), merged, false));
        press(&mut app, "]m");
        assert_eq!(app.shown_key().unwrap().number, 414);
    }

    #[test]
    fn right_goes_back_to_the_diff_of_any_mr_of_the_step() {
        let mut app = on_step("B");
        let mut sections = app.sections.clone().unwrap();
        sections
            .mine
            .push(QueueMr { description: sections.mine[0].description.clone(), ..stacked(430, "nina", "feat: more", ("more", 1), 1) });
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        render(&mut app, 110, 40);
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "]m");
        assert_eq!(app.shown_key().unwrap().number, 430);
        let mut app = answered(app);
        assert_eq!((press(&mut app, "hl"), app.focus), (vec![], Focus::Review));
    }

    #[test]
    fn a_page_key_counts_the_steps_and_not_the_rows_of_the_right_pane() {
        let mut app = beside_the_diff(Sections { open: three_tracks().open, ..Sections::default() });
        let page_down = |app: &mut App| {
            press(app, "h");
            app.tracks.select(0);
            render(app, 170, 14);
            app.handle_key(code(KeyCode::PageDown));
            app.tracks.selected()
        };
        let alone = page_down(&mut app);
        app.focus = Focus::Review;
        press(&mut app, "th");
        assert_eq!(page_down(&mut app), alone);
    }

    #[test]
    fn a_reload_that_fails_leaves_the_keys_and_the_cursor_where_they_are() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Enter)]);
        let key = app.shown_key().cloned().unwrap();
        app.apply(Incoming::Review { key: key.clone(), review: Box::new(review()), cached: Some(Duration::from_secs(60)) });
        press(&mut app, "hjj");
        app.apply(Incoming::Failed { what: Failure::Open { key }, message: "offline".into() });
        assert_eq!((app.focus, step_here(&app)), (Focus::Tracks, "!413".to_owned()));
    }

    #[test]
    fn up_from_the_diff_of_an_mr_that_merged_is_still_the_page_of_its_track() {
        let mut app = beside_the_diff(three_tracks());
        let mut merged = three_tracks();
        merged.mine.remove(0);
        app.apply(queue_answer(Some("acme/widgets"), merged, false));
        press(&mut app, "-");
        assert!(app.tracks_hide_the_diff() && app.tracks.page().is_some());
    }

    fn guess_here(app: &App) -> Option<u64> {
        app.tracks.guess_here().map(|row| row.guess.mr.number)
    }

    #[test]
    fn an_mr_that_may_do_a_step_shows_after_the_graph_at_every_width() {
        insta::assert_snapshot!("guess_60", render(&mut on_a_guess(), 60, 40));
        insta::assert_snapshot!("guess_110", render(&mut on_a_guess(), 110, 36));
        let mut on_its_step = on_a_guess();
        press(&mut on_its_step, "gjjj");
        insta::assert_snapshot!("guess_of_the_step_110", render(&mut on_its_step, 110, 36));
    }

    #[test]
    fn right_opens_the_diff_of_the_guess_and_the_track_beside_it_keeps_the_cursor() {
        let mut app = on_a_guess();
        assert_eq!(app.handle_key(code(KeyCode::Right)), vec![Action::Open(guessed().key())]);
        app.apply(opened(guessed().key()));
        app.handle_key(code(KeyCode::Char('h')));
        assert_eq!((app.focus, guess_here(&app)), (Focus::Tracks, Some(450)));
        insta::assert_snapshot!("guess_beside_170", render(&mut app, 170, 40));
    }

    #[test]
    fn a_guess_whose_mr_left_gives_the_cursor_to_the_step_it_was_about() {
        let mut app = on_a_guess();
        let left = Sections { open: vec![], ..app.sections.clone().unwrap() };
        app.apply(queue_answer(Some("acme/widgets"), left, false));
        let closed = FoundMr { mr: guessed(), state: MrState::Closed };
        app.apply(Incoming::Unlisted { scope: app.scope(), ask: app.tracks.last_ask, found: vec![closed] });
        assert_eq!((guess_here(&app), step_here(&app)), (None, "C".to_owned()));
    }

    #[test]
    fn guesses_turned_off_show_nothing() {
        let mut app = on_a_guess();
        app.track_guesses = false;
        app.rebuild_tracks();
        assert_eq!((app.tracks.page().unwrap().0.guesses.len(), guess_here(&app)), (0, None));
    }

    #[test]
    fn a_size_that_lands_reaches_the_mr_of_a_guess() {
        let mut app = on_a_guess();
        let unsized_mr = QueueMr { size: None, head: Some("c0ffee".into()), ..guessed() };
        let at = unsized_mr.awaiting_size().unwrap();
        app.apply(queue_answer(Some("acme/widgets"), Sections { open: vec![unsized_mr], ..Sections::default() }, false));
        let size = Size { files: 1, additions: 2, deletions: 1 };
        app.apply(Incoming::Sizes(vec![SizeAt { mr: at, size }]));
        assert_eq!(app.tracks.mr_to_act_on().unwrap().size, Some(size));
    }

    #[test]
    fn what_a_short_screen_has_no_room_to_check_is_counted() {
        let needs: String = (1..=9).map(|at| format!("- [ ] **S{at}. Step {at}.** Needs Q{at}.\n")).collect();
        let plan = Plan::parse(PLAN, &format!("# Plan\n\n## Steps\n\n{needs}")).unwrap();
        let mine = QueueMr { description: format!("Plan: {PLAN}#S1"), ..stacked(420, "nina", "feat: rows", ("rows", 1), 1) };
        for (height, hidden) in [(12, 5), (24, 3)] {
            let mut app = on_tracks(Sections { mine: vec![mine.clone()], ..Sections::default() });
            app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans: vec![plan.clone()] })));
            press(&mut app, "g");
            app.handle_key(code(KeyCode::Enter));
            press(&mut app, "G");
            let screen = render(&mut app, 60, height);
            assert!(screen.contains("Step 9") && screen.contains(&format!("{hidden} more: `revu tracks` lists them")), "{screen}");
            press(&mut app, "k");
            let above = render(&mut app, 60, height);
            let (counts, shown): (Vec<_>, Vec<_>) =
                above.lines().filter(|line| line.contains("≠ ")).partition(|line| line.contains("lists them"));
            let counted: usize = counts.iter().filter_map(|line| line.split_once("≠ ")?.1.split(' ').next()?.parse::<usize>().ok()).sum();
            assert_eq!(shown.len() + counted, 9, "with the cursor above the last step\n{above}");
        }
    }

    #[test]
    fn the_azerty_keys_walk_the_mrs_beside_a_diff_and_do_nothing_on_the_page() {
        let mut app = on_tracks(three_tracks());
        app.keymap =
            crate::keymap::Keymap::new(&crate::config::Keys { layout: crate::config::Layout::Azerty, ..Default::default() }).unwrap();
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        let before = app.tracks.selected();
        assert_eq!((press(&mut app, ")m"), app.tracks.selected()), (vec![], before));
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(MrKey::new("acme/widgets", 411)));
        press(&mut app, "h");
        assert!(matches!(press(&mut app, ")m").as_slice(), [Action::Open(key)] if key.number == 412));
    }

    #[test]
    fn the_help_of_a_track_page_lists_its_keys_and_none_of_the_diff() {
        let mut app = on_a_guess();
        press(&mut app, "?");
        let help = render(&mut app, 170, 60);
        assert!(
            help.contains("on one track: this MR is not in it")
                && !help.contains("close the pane")
                && !help.contains("next, previous hunk")
        );
    }
}

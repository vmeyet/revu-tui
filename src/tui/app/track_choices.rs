//! `enter` and `x` on the page of a track: the reader says whether an MR is in it. The same key on the same row takes the answer
//! back, until the page is left.
use super::track_page::GuessRow;
use super::{Action, App};
use crate::forge::QueueMr;
use crate::track::{Choice, Edit, Guess, MatchedBy, Step, Track, TrackStep};

impl App {
    /// `enter` on a guess: its MR does that step.
    pub(super) fn accept_guess(&mut self) -> Vec<Action> {
        let Some(guess) = self.tracks.guess_here().map(|row| row.guess.clone()) else { return vec![] };
        let choice = Choice::Added(guess.step.clone());
        self.answer_guess(&guess, choice)
    }

    /// `x`: the MR of the guess, or the one the reader or Jev put in the step, is not in this track. A fact stays.
    pub(super) fn refuse_mr(&mut self) -> Vec<Action> {
        if let Some(guess) = self.tracks.guess_here().map(|row| row.guess.clone()) {
            return self.answer_guess(&guess, Choice::Refused);
        }
        let Some(TrackStep { track, step }) = self.tracks.step_here().filter(|_| self.tracks.shows_one()) else {
            self.toast("open the track first: x acts on the MR of a step");
            return vec![];
        };
        let Some(guess) = self.added_by_reader(track, step).or_else(|| track.joined_guess(step).cloned()) else {
            self.toast(self.why_it_stays(step));
            return vec![];
        };
        self.answer_guess(&guess, Choice::Refused)
    }

    /// The MR the reader put in `step`, as the guess it was: the one the other keys act on when it is one of theirs.
    fn added_by_reader(&self, track: &Track, step: &Step) -> Option<Guess> {
        let next = step.next_mr().map(QueueMr::key);
        let added = step.mrs.iter().filter(|member| member.matched_by == MatchedBy::Reader);
        let member = added.max_by_key(|member| (Some(member.mr.key()) == next, member.is_open()))?;
        let choice = self.tracks.memory.as_ref().and_then(|memory| memory.choice_of(&track.id, &member.mr.key()));
        let put_in = if let Some(Choice::Added(put_in)) = choice { put_in } else { &step.id };
        Some(Guess::of_added(&member.mr, put_in))
    }

    fn why_it_stays(&self, step: &Step) -> String {
        let Some(mr) = step.next_mr() else { return format!("no MR on {} to take out", step.id) };
        let member = step.mrs.iter().find(|member| member.mr.key() == mr.key());
        let why = member.map_or("", |member| member.matched_by.words());
        format!("{} stays: {why}", self.hosts.reference(&mr.key()))
    }

    fn answer_guess(&mut self, guess: &Guess, choice: Choice) -> Vec<Action> {
        if self.tracks.memory.is_none() {
            self.toast("still reading the tracks: try again");
            return vec![];
        }
        let Some(track) = self.tracks.track_here().cloned() else { return vec![] };
        let now = self.tracks.page_mut().and_then(|page| page.answer(guess, choice));
        self.toast(self.answer_toast(&guess.mr, now.as_ref()));
        self.edit_track(Edit::of_mr(&track, guess.mr.key(), now, self.today.date_naive()))
    }

    fn answer_toast(&self, mr: &QueueMr, choice: Option<&Choice>) -> String {
        let number = self.hosts.reference(&mr.key());
        match choice {
            Some(Choice::Added(step)) => format!("{number} is in {step}"),
            Some(Choice::Refused) => format!("{number} refused: x again undoes it"),
            None => format!("{number} is a question again"),
        }
    }

    /// What the keys do on a guess, for the status row.
    pub(super) fn guess_keys(&self, GuessRow { guess, choice }: GuessRow<'_>) -> String {
        let number = self.hosts.reference(&guess.mr.key());
        match choice {
            None => format!("{number}: enter adds it, x refuses it"),
            Some(Choice::Added(step)) => format!("{number} is in {step}: enter again undoes it"),
            Some(Choice::Refused) => format!("{number} is refused: x again undoes it"),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{FoundMr, MrState};
    use crate::track::{Choice, StepId};
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    fn enter(app: &mut App) -> Vec<Action> {
        app.handle_key(code(KeyCode::Enter))
    }

    /// `C: 1 MR` for each step with one, the progress, and how many guesses wait.
    fn facts(app: &App) -> (Vec<String>, String, usize) {
        let (track, _) = app.tracks.page().unwrap();
        let with_mrs = track.steps.iter().filter(|step| !step.mrs.is_empty()).map(|step| step.id.to_string()).collect();
        (with_mrs, track.progress(), track.guesses.len())
    }

    fn row_here(app: &App) -> Option<(u64, Option<Choice>)> {
        app.tracks.guess_here().map(|row| (row.guess.mr.number, row.choice.cloned()))
    }

    fn in_c() -> Choice {
        Choice::Added(serde_json::from_str::<StepId>("\"C\"").unwrap())
    }

    #[test]
    fn enter_puts_the_mr_in_its_step_and_enter_again_takes_it_back() {
        let mut app = on_a_guess();
        let before = facts(&app);
        assert_eq!(row_here(&app), Some((450, None)));
        let saved = enter(&mut app);
        assert!(matches!(saved.as_slice(), [Action::EditTrack { scope: Some(_), .. }]), "{saved:?}");
        assert_eq!((facts(&app), toast(&app)), ((vec!["B".into(), "C".into()], before.1.clone(), 0), "!450 is in C"));
        assert_eq!(row_here(&app), Some((450, Some(in_c()))), "the row stays, to undo it");
        assert_eq!(enter(&mut app).len(), 1);
        assert_eq!((facts(&app), row_here(&app)), (before, Some((450, None))));
    }

    #[test]
    fn x_refuses_the_mr_and_x_again_takes_it_back() {
        let mut app = on_a_guess();
        let before = facts(&app);
        assert_eq!(press(&mut app, "x").len(), 1);
        assert_eq!((facts(&app).2, row_here(&app)), (0, Some((450, Some(Choice::Refused)))));
        insta::assert_snapshot!("guess_refused_60", render(&mut app, 60, 40));
        press(&mut app, "x");
        assert_eq!((facts(&app), row_here(&app)), (before, Some((450, None))));
    }

    #[test]
    fn the_other_key_changes_the_answer() {
        let mut app = on_a_guess();
        press(&mut app, "x");
        enter(&mut app);
        assert_eq!(row_here(&app), Some((450, Some(in_c()))));
        press(&mut app, "x");
        assert_eq!(row_here(&app), Some((450, Some(Choice::Refused))));
    }

    #[test]
    fn an_answer_stays_on_its_row_until_the_reader_leaves_the_page() {
        let mut app = on_a_guess();
        press(&mut app, "x");
        app.apply(queue_answer(Some("acme/widgets"), Sections { open: vec![guessed()], ..Sections::default() }, false));
        assert_eq!(row_here(&app), Some((450, Some(Choice::Refused))), "a refresh keeps it");
        app.handle_key(code(KeyCode::Esc));
        enter(&mut app);
        assert_eq!(row_here(&app), None);
        assert!(!render(&mut app, 60, 60).contains("!450 feat"), "for good");
    }

    #[test]
    fn x_on_an_mr_the_reader_put_there_takes_it_out_and_its_row_puts_it_back() {
        let mut app = on_a_guess();
        enter(&mut app);
        app.handle_key(code(KeyCode::Esc));
        enter(&mut app);
        press(&mut app, "gg");
        let c = app.tracks.page().map(|(track, page)| page.graph.rows.iter().position(|row| track.steps[row.step].id.to_string() == "C"));
        app.tracks.select(c.flatten().unwrap());
        assert_eq!(app.tracks.mr_to_act_on().map(|mr| mr.number), Some(450));
        press(&mut app, "x");
        assert_eq!(facts(&app).0, ["B", "!450"], "beside, as it names the plan");
        assert!(render(&mut app, 110, 40).contains("you put it here"));
        assert_eq!(row_here(&app), Some((450, Some(Choice::Refused))));
        press(&mut app, "x");
        assert_eq!(facts(&app).0, ["B", "C"], "back where the reader had put it");
    }

    fn select_step(app: &mut App, id: &str) {
        let (track, page) = app.tracks.page().unwrap();
        let row = page.graph.rows.iter().position(|row| track.steps[row.step].id.to_string() == id).unwrap();
        app.tracks.select(row);
    }

    #[test]
    fn x_twice_on_a_step_puts_back_an_mr_accepted_in_the_same_visit() {
        let mut app = on_a_guess();
        enter(&mut app);
        select_step(&mut app, "C");
        press(&mut app, "xx");
        assert_eq!(facts(&app).0, ["B", "C"]);
    }

    #[test]
    fn x_on_a_step_with_two_mrs_takes_out_the_one_the_other_keys_act_on() {
        let mut app = on_a_guess();
        let other = QueueMr { number: 460, source_branch: "other".into(), ..guessed() };
        let queue = |open| queue_answer(Some("acme/widgets"), Sections { open, ..Sections::default() }, false);
        app.apply(queue(vec![guessed(), other.clone()]));
        enter(&mut app);
        press(&mut app, "G");
        enter(&mut app);
        app.apply(queue(vec![other]));
        let merged = FoundMr { mr: guessed(), state: MrState::Merged };
        app.apply(Incoming::Unlisted { scope: app.scope(), ask: app.tracks.last_ask, found: vec![merged] });
        select_step(&mut app, "C");
        assert_eq!(app.tracks.mr_to_act_on().map(|mr| mr.number), Some(460));
        press(&mut app, "x");
        assert_eq!(row_here(&app), Some((460, Some(Choice::Refused))));
    }

    #[test]
    fn x_twice_on_an_mr_whose_step_the_plan_dropped_keeps_the_step_it_was_put_in() {
        let mut app = on_a_guess();
        enter(&mut app);
        let text = include_str!("../../track/fixtures/bulk-export-plan.md");
        let plans = |text: &str| {
            let plan = crate::track::Plan::parse(PLAN, text).unwrap();
            Incoming::Plans(Box::new(crate::track::Plans { project: "acme/widgets".into(), plans: vec![plan] }))
        };
        app.apply(plans(&text.replace("**C. ", "**K. ")));
        select_step(&mut app, "!450");
        press(&mut app, "xx");
        app.apply(plans(text));
        assert_eq!(facts(&app).0, ["B", "C"]);
    }

    #[test]
    fn x_says_why_an_mr_a_fact_put_there_stays() {
        let mut app = on_a_guess();
        let b = app.tracks.page().map(|(track, page)| page.graph.rows.iter().position(|row| track.steps[row.step].id.to_string() == "B"));
        app.tracks.select(b.flatten().unwrap());
        assert_eq!((press(&mut app, "x"), toast(&app)), (vec![], "!420 stays: its description names the plan"));
        press(&mut app, "g");
        assert_eq!((press(&mut app, "x").len(), toast(&app).starts_with("no MR on")), (0, true), "{}", toast(&app));
    }

    #[test]
    fn x_on_all_tracks_says_to_open_one_first() {
        let mut app = on_plan();
        assert_eq!((press(&mut app, "x"), toast(&app)), (vec![], "open the track first: x acts on the MR of a step"));
    }

    #[test]
    fn an_answer_before_the_memory_was_read_is_refused() {
        let mut app = on_a_guess();
        app.tracks.memory = None;
        assert_eq!((press(&mut app, "x"), toast(&app)), (vec![], "still reading the tracks: try again"));
        assert_eq!(row_here(&app), Some((450, None)));
    }

    #[test]
    fn a_click_answers_nothing_until_the_second_one() {
        let mut app = on_a_guess();
        press(&mut app, "k");
        let last = app.tracks.page().map(|(track, page)| page.rows(track) - 1).unwrap();
        assert_eq!((click_row(&mut app, List::Tracks, last), row_here(&app)), (vec![], Some((450, None))));
        assert_eq!(click_row(&mut app, List::Tracks, last).len(), 1);
    }

    #[test]
    fn the_keys_back_on_the_queue_end_the_answers() {
        let mut app = on_a_guess();
        press(&mut app, "x");
        app.handle_key(code(KeyCode::Right));
        app.apply(opened(guessed().key()));
        while app.focus != Focus::Queue {
            app.handle_key(code(KeyCode::Esc));
        }
        assert_eq!(app.tracks.opened_track().unwrap().1.answers, []);
    }

    #[test]
    fn a_second_click_opens_the_mr_of_a_guess_and_answers_nothing() {
        let mut app = on_a_guess();
        let row = app.tracks.selected();
        press(&mut app, "k");
        app.take_actions();
        assert_eq!(click_row(&mut app, List::Tracks, row), []);
        assert!(matches!(click_row(&mut app, List::Tracks, row).as_slice(), [Action::Open(key)] if key.number == 450));
        assert_eq!(app.tracks.page().unwrap().0.guesses.len(), 1);
    }

    #[test]
    fn a_click_on_any_cell_of_a_short_page_lands_on_the_row_drawn_there() {
        for (width, height) in [(60, 12), (50, 30), (110, 14)] {
            let mut app = on_a_guess();
            let mut clicked = 0;
            render(&mut app, width, height);
            for (column, row) in (0..height).flat_map(|row| [(3, row), (width - 1, row)]) {
                let drawn = app.drawn.list_rows.iter().find(|drawn| drawn.area.contains((column, row).into())).map(|drawn| drawn.index);
                let Some(index) = drawn.filter(|index| *index != app.tracks.selected()) else { continue };
                click(&mut app, (column, row));
                assert_eq!(app.tracks.selected(), index, "{column},{row} at {width}x{height}");
                render(&mut app, width, height);
                clicked += 1;
            }
            assert!(clicked > 0, "no other row at {width}x{height}");
        }
    }
}

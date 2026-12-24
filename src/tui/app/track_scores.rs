//! What Jev says of the MRs that may do a step: asked a few at a time, after the marks of the queue itself, so `:ai off`, a refusal or
//! a failure stops the next ones.
use super::{Action, App, MrKey};
use crate::track::{Origin, Scored, ScoredMr, ToScore};
use std::collections::{HashMap, HashSet};

/// How many MRs revu asks about at most per fresh queue; the others wait for the next one.
const MOST_ASKED: usize = 10;
/// Few, so the marks of the queue and of the open MR always find a free slot.
const ASKED_TOGETHER: usize = 2;

#[derive(Debug, Default)]
pub(super) struct StepScores {
    known: HashMap<MrKey, Scored>,
    /// What Jev has not answered, as the tracks were last built.
    pub(super) left: Vec<ToScore>,
    is_answer_on_its_way: bool,
    /// The MRs whose last answer was looked for in the cache.
    looked_up: HashSet<MrKey>,
    /// How many since the last fresh queue.
    asked: usize,
    /// Those with no answer last time go last, the last asked at the end, so the ones Jev cannot answer for never hold the others.
    failed: Vec<MrKey>,
}

impl StepScores {
    pub(super) fn of_mr(&self, mr: &MrKey) -> Option<Scored> {
        self.known.get(mr).cloned()
    }

    pub(super) fn fresh_queue_landed(&mut self) {
        self.asked = 0;
    }

    /// The cache first, then Jev, one answer at a time.
    fn next_ask(&mut self) -> Option<Action> {
        if self.is_answer_on_its_way || self.left.is_empty() {
            return None;
        }
        let not_looked_up: Vec<ToScore> = self.left.iter().filter(|left| !self.looked_up.contains(&left.mr)).cloned().collect();
        if !not_looked_up.is_empty() {
            self.looked_up.extend(not_looked_up.iter().map(|left| left.mr.clone()));
            self.is_answer_on_its_way = true;
            return Some(Action::ReadStepScores(not_looked_up));
        }
        let mut next: Vec<&ToScore> = self.left.iter().collect();
        next.sort_by_cached_key(|left| self.failed.iter().position(|mr| *mr == left.mr));
        let room = ASKED_TOGETHER.min(MOST_ASKED - self.asked);
        let next: Vec<ToScore> = next.into_iter().take(room).cloned().collect();
        self.asked += next.len();
        self.is_answer_on_its_way = !next.is_empty();
        (!next.is_empty()).then_some(Action::ScoreSteps(next))
    }

    /// Whether an answer changed. After a failure nothing more is asked until the next fresh queue.
    fn take(&mut self, asked: &[MrKey], scored: Vec<ScoredMr>) -> bool {
        self.is_answer_on_its_way = false;
        self.failed.retain(|mr| !asked.contains(mr) && !scored.iter().any(|scored| scored.mr == *mr));
        let failed: Vec<&MrKey> = asked.iter().filter(|mr| !scored.iter().any(|scored| scored.mr == **mr)).collect();
        if !failed.is_empty() {
            self.asked = MOST_ASKED;
        }
        self.failed.extend(failed.into_iter().cloned());
        scored.into_iter().fold(false, |is_new, ScoredMr { mr, scored }| {
            let is_same = self.known.get(&mr) == Some(&scored);
            self.known.insert(mr, scored);
            is_new || !is_same
        })
    }
}

impl App {
    /// Nothing until the forge answered the queue and Jev judged every row of it.
    pub(super) fn ask_step_scores(&mut self) {
        let is_wanted = self.triage && self.tracks.origin != Origin::Cache && !self.tracks.scores.left.is_empty();
        if is_wanted && self.rows_to_judge().next().is_none() {
            self.composed.extend(self.tracks.scores.next_ask());
        }
    }

    /// `asked` without an answer in `scored` failed.
    pub(super) fn take_scores(&mut self, asked: &[MrKey], scored: Vec<ScoredMr>) {
        if self.tracks.scores.take(asked, scored) {
            self.rebuild_tracks();
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::agent::{ProjectBranch, SessionState, Watched};
    use crate::track::{Choice, Edit, ScoredMr, ToScore};
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    /// The bulk export plan with an MR of nina on its step B, and another of hers whose title is close to step C.
    fn close_to_c() -> Sections {
        let rows = QueueMr { description: format!("Plan: {PLAN}#B"), ..stacked(420, "nina", "feat: stream the rows", ("rows", 1), 1) };
        Sections { mine: vec![rows, stacked(451, "nina", "feat: show a progress bar", ("bar", 1), 2)], ..Sections::default() }
    }

    fn judged(mr: &QueueMr) -> Incoming {
        let verdict = crate::ai::triage::Verdict { urgency: 1.0, size: crate::ai::triage::Size::Focused, seen: mr.updated_at };
        Incoming::Triaged { key: mr.key(), verdict }
    }

    fn queue_lands() -> Incoming {
        queue_answer(Some("acme/widgets"), close_to_c(), false)
    }

    /// The MRs `actions` ask Jev about.
    fn asked(actions: &[Action]) -> Vec<u64> {
        let of_action = |action: &Action| if let Action::ScoreSteps(asked) = action { asked.clone() } else { vec![] };
        actions.iter().flat_map(of_action).map(|asked| asked.mr.number).collect()
    }

    fn with_jev() -> App {
        let mut app = App::new(Settings { project: Some("acme/widgets".into()), triage: true, ..settings() });
        app.today = today();
        app
    }

    fn nothing_cached() -> Incoming {
        Incoming::StepsScored { asked: vec![], scored: vec![] }
    }

    /// Jev on, and the page of the plan once `sections` landed, every row judged and the cache read; with what it then asks.
    fn judging(sections: &Sections) -> (App, Vec<Action>) {
        let mut app = with_jev();
        app.apply_all([memory_lands(), plan_lands(), queue_answer(Some("acme/widgets"), sections.clone(), false)]);
        let read = app.apply_all(sections.mine.iter().map(judged));
        assert!(matches!(read.as_slice(), [Action::ReadStepScores(_)]), "{read:?}");
        let asks = app.apply_all([nothing_cached()]);
        app.show_all_tracks();
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        (app, asks)
    }

    /// Jev is `sure` of the first step of each MR it was asked about in `actions`.
    fn answers(actions: &[Action], sure: u8) -> Incoming {
        let [Action::ScoreSteps(asked)] = actions else { panic!("{actions:?}") };
        let sure = |asked: &ToScore| std::iter::once(sure).chain(std::iter::repeat_n(0, asked.steps.len() - 1)).collect();
        let scored = asked.iter().map(|asked| ScoredMr { mr: asked.mr.clone(), scored: asked.scored(sure(asked)) }).collect();
        Incoming::StepsScored { asked: asked.iter().map(|asked| asked.mr.clone()).collect(), scored }
    }

    fn fails(actions: &[Action]) -> Incoming {
        let [Action::ScoreSteps(asked)] = actions else { panic!("{actions:?}") };
        Incoming::StepsScored { asked: asked.iter().map(|asked| asked.mr.clone()).collect(), scored: vec![] }
    }

    /// `close_to_c`, with `count` MRs close to it.
    fn many_close(count: u64) -> Sections {
        let mut sections = close_to_c();
        let bar = sections.mine.pop().unwrap();
        let bars = (0..count).map(|at| QueueMr { number: 500 + at, source_branch: format!("bar-{at}"), ..bar.clone() });
        sections.mine.extend(bars);
        sections
    }

    fn guesses(app: &App) -> Vec<(u64, String, bool)> {
        let guesses = &app.tracks.page().unwrap().0.guesses;
        guesses.iter().map(|guess| (guess.mr.number, guess.step.to_string(), guess.joined)).collect()
    }

    fn on_step_c(app: &mut App) {
        let (track, page) = app.tracks.page().unwrap();
        let row = page.graph.rows.iter().position(|row| track.steps[row.step].id.to_string() == "C").unwrap();
        app.tracks.select(row);
    }

    #[test]
    fn nothing_is_asked_before_the_queue_has_its_marks_nor_twice_at_once() {
        let mut app = with_jev();
        let landed = app.apply_all([memory_lands(), plan_lands(), queue_lands()]);
        assert!(!landed.iter().any(|action| matches!(action, Action::ReadStepScores(_) | Action::ScoreSteps(_))), "{landed:?}");
        let (mut app, first) = judging(&close_to_c());
        assert_eq!(asked(&first), [451]);
        let again = app.apply_all([plan_lands(), queue_lands()]);
        assert_eq!(asked(&again), [0; 0], "its answer is on its way");
        assert_eq!(app.apply_all([answers(&first, 95)]), [], "nothing is left");
    }

    #[test]
    fn a_queue_from_the_cache_asks_nothing() {
        let mut app = with_jev();
        let cached = queue_answer(Some("acme/widgets"), close_to_c(), true);
        let actions = app.apply_all([memory_lands(), plan_lands(), cached].into_iter().chain(close_to_c().mine.iter().map(judged)));
        assert_eq!((app.tracks.scores.left.len(), actions), (1, vec![]));
    }

    #[test]
    fn a_fresh_queue_asks_about_ten_mrs_at_most_two_at_a_time() {
        let (mut app, mut asks) = judging(&many_close(25));
        let mut rounds = vec![];
        while !asks.is_empty() {
            rounds.push(asked(&asks).len());
            asks = app.apply_all([answers(&asks, 95)]);
        }
        assert_eq!(rounds, [2; 5]);
        assert_eq!(asked(&app.apply_all([queue_answer(Some("acme/widgets"), many_close(25), false)])), [510, 511]);
    }

    #[test]
    fn a_failure_waits_for_the_next_queue_which_starts_with_the_others() {
        let (mut app, first) = judging(&many_close(5));
        assert_eq!(asked(&first), [500, 501]);
        assert_eq!(app.apply_all([fails(&first)]), []);
        let second = app.apply_all([queue_answer(Some("acme/widgets"), many_close(5), false)]);
        assert_eq!(asked(&second), [502, 503]);
        assert_eq!(asked(&app.apply_all([answers(&second, 95)])), [504, 500]);
    }

    #[test]
    fn an_mr_that_comes_later_is_looked_up_in_the_cache_before_jev_is_asked() {
        let (mut app, first) = judging(&many_close(1));
        app.apply_all([answers(&first, 95)]);
        let two = many_close(2);
        let landed = app.apply_all([queue_answer(Some("acme/widgets"), two.clone(), false)].into_iter().chain(two.mine.iter().map(judged)));
        let looked_up: Vec<&Action> = landed.iter().filter(|action| !matches!(action, Action::Triage(_))).collect();
        let [Action::ReadStepScores(new)] = looked_up.as_slice() else { panic!("{landed:?}") };
        assert_eq!(new.iter().map(|new| new.mr.number).collect::<Vec<_>>(), [501]);
        assert_eq!(asked(&app.apply_all([nothing_cached()])), [501]);
    }

    #[test]
    fn the_mrs_jev_never_answers_for_take_turns() {
        let (mut app, mut asks) = judging(&many_close(4));
        let mut rounds = vec![];
        for _ in 0..4 {
            rounds.push(asked(&asks));
            app.apply_all([fails(&asks)]);
            asks = app.apply_all([queue_answer(Some("acme/widgets"), many_close(4), false)]);
        }
        assert_eq!(rounds, [[500, 501], [502, 503], [500, 501], [502, 503]]);
    }

    #[test]
    fn a_track_shows_ten_of_the_mrs_jev_said_yes_to() {
        let (mut app, first) = judging(&many_close(12));
        let scored = |asked: &ToScore| ScoredMr { mr: asked.mr.clone(), scored: asked.scored(vec![70; asked.steps.len()]) };
        let scored = app.tracks.scores.left.iter().map(scored).collect();
        let [Action::ScoreSteps(asked)] = first.as_slice() else { panic!("{first:?}") };
        app.apply(Incoming::StepsScored { asked: asked.iter().map(|asked| asked.mr.clone()).collect(), scored });
        assert_eq!((app.tracks.scores.left.len(), guesses(&app).len()), (0, 10));
    }

    #[test]
    fn ai_on_goes_on_with_the_mrs_left() {
        let (mut app, first) = judging(&many_close(5));
        command(&mut app, ":ai off");
        app.apply_all([answers(&first, 95)]);
        assert_eq!(asked(&command(&mut app, ":ai on")), [502, 503]);
    }

    #[test]
    fn a_step_with_an_agent_and_an_mr_that_joined_names_both_and_enter_goes_to_the_agent() {
        let (mut app, first) = judging(&close_to_c());
        app.agent = true;
        let branch = Some(ProjectBranch { project: "acme/widgets".into(), name: "bulk-export-c".into() });
        let working = Watched { branch, ..crate::track::fixture::session("progress bar", SessionState::Working) };
        app.apply(listing_of([Arc::new(working)]));
        app.apply(answers(&first, 95));
        app.take_actions();
        on_step_c(&mut app);
        assert!(render(&mut app, 110, 40).contains("!451? may do it"));
        assert_eq!(app.tracks.step_here().unwrap().step.agents.len(), 1);
        let entered = app.handle_key(code(KeyCode::Enter));
        assert!(matches!(entered.as_slice(), [Action::Session { .. }]), "{entered:?}");
        press(&mut app, "x");
        assert_eq!((guesses(&app), app.tracks.step_here().is_none()), (vec![], true));
    }

    #[test]
    fn nothing_more_is_asked_once_jev_is_off() {
        let (mut app, first) = judging(&many_close(5));
        command(&mut app, ":ai off");
        assert_eq!(app.apply_all([answers(&first, 95)]), []);
    }

    #[test]
    fn an_mr_refused_while_it_waits_is_not_asked_about() {
        let (mut app, first) = judging(&many_close(3));
        let track = app.tracks.page().unwrap().0.clone();
        let edit = Edit::of_mr(&track, MrKey::new("acme/widgets", 502), Some(Choice::Refused), today().date_naive());
        app.edit_track(edit);
        assert_eq!(asked(&app.apply_all([answers(&first, 95)])), [0; 0]);
    }

    #[test]
    fn after_a_failure_ai_on_asks_for_the_marks_of_the_queue_first() {
        let mut app = with_jev();
        app.apply_all([memory_lands(), plan_lands(), queue_lands()]);
        command(&mut app, ":ai off");
        let fails = |mr: &QueueMr| Incoming::Failed { what: Failure::Triage { row: Some(mr.key()) }, message: "quota".into() };
        app.apply_all(close_to_c().mine.iter().map(fails));
        let on = command(&mut app, ":ai on");
        assert!(on.len() == 2 && on.iter().all(|action| matches!(action, Action::Triage(_))), "{on:?}");
        assert_eq!(app.apply_all([plan_lands()]), []);
    }

    #[test]
    fn an_answer_already_known_builds_nothing_again() {
        let (mut app, first) = judging(&close_to_c());
        app.apply(answers(&first, 95));
        app.tracks.all[0].name = "kept".into();
        app.apply(answers(&first, 95));
        assert_eq!(app.tracks.all[0].name, "kept");
        app.apply(answers(&first, 70));
        assert_ne!(app.tracks.all[0].name, "kept");
    }

    #[test]
    fn an_mr_jev_is_sure_of_shows_on_its_step_where_enter_opens_it_and_x_refuses_it() {
        let (mut app, first) = judging(&close_to_c());
        let before = app.tracks.page().unwrap().0.progress();
        app.apply(answers(&first, 95));
        assert_eq!(guesses(&app), [(451, "C".into(), true)]);
        assert_eq!(app.tracks.page().unwrap().0.progress(), before);
        on_step_c(&mut app);
        assert_eq!(app.tracks.mr_to_open().map(|mr| mr.number), Some(451));
        insta::assert_snapshot!("joined_110", render(&mut app, 110, 40));
        insta::assert_snapshot!("joined_60", render(&mut app, 60, 50));
        assert!(
            matches!(press(&mut app, "y").as_slice(), [Action::Copy { done, .. }] if done.contains("brief")),
            "to start it all the same"
        );
        press(&mut app, "x");
        assert_eq!((guesses(&app), app.tracks.guess_here().map(|row| row.guess.mr.number)), (vec![], Some(451)));
    }

    /// Step C of the plan, where !451 shows on the word of Jev alone, with an agent and a place to share to.
    fn on_a_joined_step() -> App {
        let (mut app, first) = judging(&close_to_c());
        app.apply(answers(&first, 95));
        app.take_actions();
        on_step_c(&mut app);
        (app.agent, app.share_targets) = (true, vec![share_target(None)]);
        app
    }

    #[test]
    fn an_mr_that_joined_a_step_is_neither_reviewed_nor_shared_nor_renamed_before_it_is_accepted() {
        for keys in ["K", "Y", ":review", ":share", ":title Another name"] {
            let mut app = on_a_joined_step();
            let actions = press_or_run(&mut app, keys);
            assert_eq!((actions, toast(&app)), (vec![], "!451 may do C: accept it under TO CHECK first"), "{keys}");
            assert!(app.sharing.is_none() && app.quick_reviews.is_empty(), "{keys}");
        }
        let mut app = on_a_joined_step();
        press(&mut app, "G");
        assert!(matches!(press(&mut app, "K").as_slice(), [Action::QuickReview(mr)] if mr.key.number == 451), "its own row is the MR");
    }

    #[test]
    fn the_status_row_of_a_step_an_mr_joined_says_what_enter_and_x_do_there() {
        let mut app = on_a_joined_step();
        assert!(render(&mut app, 60, 40).contains("!451? may do it: enter opens, x refuses"));
        assert!(matches!(app.handle_key(code(KeyCode::Enter)).as_slice(), [Action::Open(key)] if key.number == 451));
        let mut app = on_a_joined_step();
        let branch = Some(ProjectBranch { project: "acme/widgets".into(), name: "bulk-export-c".into() });
        app.apply(listing_of([Arc::new(Watched { branch, ..crate::track::fixture::session("bar", SessionState::Working) })]));
        assert!(render(&mut app, 110, 40).contains("!451? may do it: enter opens its agent, x refuses"));
        assert!(matches!(app.handle_key(code(KeyCode::Enter)).as_slice(), [Action::Session { .. }]));
    }

    #[test]
    fn beside_a_diff_l_opens_the_mr_that_joined_the_step_even_with_an_agent_there() {
        let mut app = on_a_joined_step();
        let branch = Some(ProjectBranch { project: "acme/widgets".into(), name: "bulk-export-c".into() });
        app.apply(listing_of([Arc::new(Watched { branch, ..crate::track::fixture::session("bar", SessionState::Working) })]));
        render(&mut app, 170, 40);
        app.tracks.open_on_mr(&MrKey::new("acme/widgets", 420));
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(MrKey::new("acme/widgets", 420)));
        press(&mut app, "h");
        on_step_c(&mut app);
        app.take_actions();
        command(&mut app, ":approve");
        assert_eq!(toast(&app), "the open MR is !420, not !451: l opens !451 first");
        assert_eq!(press(&mut app, "l"), vec![Action::Open(MrKey::new("acme/widgets", 451))]);
    }

    #[test]
    fn copy_on_a_step_an_mr_joined_copies_what_y_does() {
        assert_eq!(command(&mut on_a_joined_step(), ":copy"), press(&mut on_a_joined_step(), "y"));
    }

    #[test]
    fn on_all_tracks_a_step_acts_on_no_mr_its_row_does_not_name() {
        let (mut app, first) = judging(&close_to_c());
        app.apply(answers(&first, 95));
        app.handle_key(code(KeyCode::Esc));
        let c = app.tracks.rows().iter().position(|row| row.step().is_some_and(|here| here.step.id.to_string() == "C")).unwrap();
        app.tracks.select(c);
        assert_eq!(app.tracks.mr_to_act_on(), None);
    }

    #[test]
    fn an_mr_jev_is_less_sure_of_is_only_a_thing_to_check() {
        let (mut app, first) = judging(&close_to_c());
        app.apply(answers(&first, 75));
        assert_eq!(guesses(&app), [(451, "C".into(), false)]);
        on_step_c(&mut app);
        assert_eq!(app.tracks.mr_to_act_on(), None);
    }

    #[test]
    fn what_jev_said_leaves_the_steps_while_it_is_off() {
        let (mut app, first) = judging(&close_to_c());
        app.apply(answers(&first, 95));
        command(&mut app, ":ai off");
        assert_eq!(guesses(&app), []);
        command(&mut app, ":ai on");
        assert_eq!(guesses(&app).len(), 1);
    }

    #[test]
    fn a_failure_of_jev_takes_what_it_said_off_the_steps() {
        let (mut app, first) = judging(&close_to_c());
        app.apply(answers(&first, 95));
        app.apply(Incoming::Failed { what: Failure::Triage { row: None }, message: "⚠ typesafe unavailable: quota".into() });
        assert_eq!(guesses(&app), []);
    }

    #[test]
    fn with_guesses_off_jev_is_never_asked_about_a_step() {
        let mut app = with_jev();
        app.track_guesses = false;
        app.apply_all([memory_lands(), plan_lands(), queue_lands()]);
        assert_eq!(app.apply_all(close_to_c().mine.iter().map(judged)), []);
    }
}

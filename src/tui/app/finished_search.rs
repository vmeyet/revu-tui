//! The merged and closed MRs the palette finds: the queue holds none, so the forge is asked once typing pauses, and
//! they show below the queue's matches.
use super::{Action, App};
use crate::forge::{FoundMr, MrKey, ProjectPath, QueueMr};
use crate::query::Query;
use crate::tui::palette::{Candidate, Mode, Palette, Target};
use std::time::{Duration, Instant};

/// How long typing rests before the forge is asked.
const PAUSE: Duration = Duration::from_millis(300);

/// Fewer typed characters than this ask nothing.
const FEWEST_TYPED: usize = 3;

/// How many of them the palette lists.
const MOST_SHOWN: usize = 10;

/// What the palette asks the forge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FinishedAsk {
    /// The merged and closed MRs with `words` in their title, of `scope` or else of every project.
    Titled { scope: Option<ProjectPath>, words: String },
    /// These MRs the queue does not hold, whatever their state.
    Numbered(Vec<MrKey>),
}

/// What the forge answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FinishedAnswer {
    /// Newest first.
    pub(crate) mrs: Vec<FoundMr>,
    /// Why a host did not answer.
    pub(crate) failure: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    /// Asked once this moment comes: every change of the text moves it.
    Due(Instant),
    Asked,
    Answered(FinishedAnswer),
}

/// The one search the typed text asks for: another text drops it, with any answer still on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FinishedSearch {
    ask: FinishedAsk,
    step: Step,
}

/// What the palette says of the search under its list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FinishedStatus {
    Searching,
    /// Not asked for now, to keep them.
    FewRequestsLeft,
    Nothing,
    Failed(String),
    /// Found by title, and left out by another term typed, like `@nina`.
    LeftOut,
}

impl App {
    /// After a key or a paste: the search follows what is typed now.
    pub(super) fn follow_finished_search(&mut self) {
        let wanted = self.palette.as_ref().and_then(|palette| self.finished_ask(palette));
        let current = self.finished_search.take().filter(|search| Some(&search.ask) == wanted.as_ref());
        self.finished_search = current.or_else(|| Some(FinishedSearch { ask: wanted?, step: Step::Due(self.now + PAUSE) }));
    }

    /// What `palette` needs from the forge: MRs by number when it holds one, else by the words of a title.
    fn finished_ask(&self, palette: &Palette) -> Option<FinishedAsk> {
        let typed = palette.input().trim();
        if self.is_local() || palette.mode != Mode::Mrs || typed.chars().count() < FEWEST_TYPED {
            return None;
        }
        let query = Query::lenient(typed);
        if !query.numbers.is_empty() {
            let project = self.project.as_ref()?;
            let keys = query.numbers.iter().map(|number| MrKey::new(project.clone(), *number));
            let unlisted: Vec<MrKey> = keys.filter(|key| self.queue_mr(key).is_none()).collect();
            return (!unlisted.is_empty()).then_some(FinishedAsk::Numbered(unlisted));
        }
        let words = query.words.join(" ");
        (words.chars().count() >= FEWEST_TYPED).then(|| FinishedAsk::Titled { scope: self.scope(), words })
    }

    /// The main host has few requests left and `ask` needs it alone; over several hosts, each is asked or skipped by itself.
    fn is_held(&self, ask: &FinishedAsk) -> bool {
        let several_hosts = matches!(ask, FinishedAsk::Titled { scope: None, .. }) && !self.hosts.others.is_empty();
        self.rate.is_scarce() && !several_hosts
    }

    /// Asks once the typing rested, and waits longer while the forge has few requests left.
    pub(super) fn finished_search_tick(&mut self) -> Option<Action> {
        let held = self.finished_search.as_ref().is_some_and(|search| self.is_held(&search.ask));
        let search = self.finished_search.as_mut()?;
        let Step::Due(due) = search.step else { return None };
        if held || self.now < due {
            return None;
        }
        search.step = Step::Asked;
        Some(Action::FindFinished(search.ask.clone()))
    }

    /// The answer to `ask`, dropped when something else is typed by now.
    pub(super) fn keep_finished_answer(&mut self, ask: &FinishedAsk, answer: FinishedAnswer) {
        if let Some(search) = self.finished_search.as_mut().filter(|search| search.ask == *ask) {
            search.step = Step::Answered(answer);
        }
    }

    /// The rows found for `typed`, below the queue's own.
    pub(super) fn finished_candidates(&self, typed: &str) -> Vec<Candidate> {
        self.rows_found(typed).into_iter().map(|found| self.finished_candidate(found)).collect()
    }

    fn finished_candidate(&self, FoundMr { mr, state }: &FoundMr) -> Candidate {
        let detail = if state.is_finished() { format!("({}) {}", state.word(), mr.author) } else { mr.author.clone() };
        Candidate { label: self.row_label(mr), detail, target: Target::Mr(mr.key()) }
    }

    /// What the forge found that the other terms typed keep too, without the queue's own rows.
    fn rows_found(&self, typed: &str) -> Vec<&FoundMr> {
        let Some(FinishedSearch { ask, step: Step::Answered(found) }) = &self.finished_search else { return vec![] };
        let query = Query::lenient(typed);
        let is_new = |mr: &QueueMr| self.queue_mr(&mr.key()).is_none() && self.passes_the_other_terms(ask, &query, mr);
        found.mrs.iter().filter(|found| is_new(&found.mr)).take(MOST_SHOWN).collect()
    }

    /// `mr` found for `ask` passes what `query` says beyond it: the forge already matched the words of a title, but
    /// not those typed beside a number.
    fn passes_the_other_terms(&self, ask: &FinishedAsk, query: &Query, mr: &QueueMr) -> bool {
        match ask {
            FinishedAsk::Titled { .. } => query.keeps(mr, self.me.on_row(mr)),
            FinishedAsk::Numbered(_) => query.matches(mr, self.me.on_row(mr)),
        }
    }

    /// Where the search stands; `None` when the rows found say it, or nothing is asked.
    pub(crate) fn finished_status(&self, palette: &Palette) -> Option<FinishedStatus> {
        let FinishedSearch { ask, step } = self.finished_search.as_ref()?;
        match step {
            Step::Due(_) if self.is_held(ask) => Some(FinishedStatus::FewRequestsLeft),
            Step::Due(_) | Step::Asked => Some(FinishedStatus::Searching),
            Step::Answered(FinishedAnswer { failure: Some(failure), .. }) => Some(FinishedStatus::Failed(failure.clone())),
            Step::Answered(answer) if answer.mrs.is_empty() => Some(FinishedStatus::Nothing),
            Step::Answered(answer) => {
                let query = Query::lenient(palette.input());
                let kept = answer.mrs.iter().any(|found| self.passes_the_other_terms(ask, &query, &found.mr));
                (!kept).then_some(FinishedStatus::LeftOut)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::{Kind, MrState, RateLimit};
    use crate::tui::app::test_support::*;

    /// An app on the project of its checkout, its palette open on `typed`.
    fn typing(typed: &str) -> App {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        typing_in(app, typed)
    }

    fn typing_in(mut app: App, typed: &str) -> App {
        app.handle_key(ctrl_k());
        press(&mut app, typed);
        app
    }

    fn first_queued() -> QueueMr {
        scoped_sections().all().next().unwrap().clone()
    }

    fn asks(app: &mut App) -> Vec<FinishedAsk> {
        let asked = |action| if let Action::FindFinished(ask) = action { Some(ask) } else { None };
        app.tick().into_iter().filter_map(asked).collect()
    }

    fn asks_after_the_pause(app: &mut App) -> Vec<FinishedAsk> {
        app.now += PAUSE;
        asks(app)
    }

    fn titled(words: &str) -> FinishedAsk {
        FinishedAsk::Titled { scope: Some("acme/widgets".into()), words: words.into() }
    }

    fn found(number: u64, title: &str, state: MrState) -> FoundMr {
        let mr = QueueMr { number, title: title.into(), author: "omar".into(), ..first_queued() };
        FoundMr { mr, state }
    }

    /// `app` once the forge answered what it asks now with `mrs`.
    fn answer(mut app: App, mrs: Vec<FoundMr>, failure: Option<String>) -> App {
        let ask = asks_after_the_pause(&mut app).remove(0);
        app.apply(Incoming::FinishedFound { ask, answer: FinishedAnswer { mrs, failure } });
        app
    }

    fn answered(typed: &str, mrs: Vec<FoundMr>) -> App {
        answer(typing(typed), mrs, None)
    }

    fn rows(app: &App) -> Vec<String> {
        let candidates = app.palette_candidates(app.palette.as_ref().unwrap());
        candidates.into_iter().map(|row| format!("{} {}", row.label, row.detail)).collect()
    }

    fn status(app: &App) -> Option<FinishedStatus> {
        app.finished_status(app.palette.as_ref().unwrap())
    }

    #[test]
    fn three_characters_ask_the_forge_once_after_a_pause() {
        let mut app = typing("zyx");
        assert_eq!(asks(&mut app), vec![], "typing may go on");
        assert_eq!(asks_after_the_pause(&mut app), vec![titled("zyx")]);
        assert_eq!(asks_after_the_pause(&mut app), vec![], "once");
    }

    #[test]
    fn two_characters_a_number_the_queue_holds_and_a_command_ask_nothing() {
        for typed in ["zy", &format!("!{}", first_queued().number), ">publish"] {
            assert_eq!(asks_after_the_pause(&mut typing(typed)), vec![], "{typed}");
        }
    }

    #[test]
    fn a_key_during_the_pause_starts_it_again() {
        let mut app = typing("zyx");
        app.now += PAUSE / 2;
        press(&mut app, "w");
        app.now += PAUSE / 2;
        assert_eq!(asks(&mut app), vec![]);
        app.now += PAUSE / 2;
        assert_eq!(asks(&mut app), vec![titled("zyxw")]);
    }

    #[test]
    fn a_pasted_text_asks_too() {
        let mut app = typing("");
        app.handle_paste("zyx");
        assert_eq!(asks_after_the_pause(&mut app), vec![titled("zyx")]);
    }

    #[test]
    fn every_project_is_asked_when_the_queue_shows_them_all() {
        let mut app = typing_in(with_queue(), "zyx");
        assert_eq!(asks_after_the_pause(&mut app), vec![FinishedAsk::Titled { scope: None, words: "zyx".into() }]);
    }

    #[test]
    fn a_number_the_queue_does_not_hold_is_asked_by_itself() {
        assert_eq!(asks_after_the_pause(&mut typing("!999")), vec![FinishedAsk::Numbered(vec![MrKey::new("acme/widgets", 999)])]);
    }

    #[test]
    fn a_number_outside_a_checkout_asks_nothing() {
        let mut app = typing_in(with_queue(), "!999");
        assert_eq!(asks_after_the_pause(&mut app), vec![]);
    }

    #[test]
    fn a_local_diff_asks_nothing() {
        let mut app = typing_in(App { project: Some("acme/widgets".into()), ..local_app() }, "zyx");
        assert_eq!(asks_after_the_pause(&mut app), vec![]);
    }

    #[test]
    fn found_mrs_show_marked_merged_or_closed_below_the_matches_of_the_queue() {
        let word = first_queued().author;
        let of_the_queue = rows(&typing(&word));
        let app = answered(&word, vec![found(901, "Count the widgets", MrState::Merged), found(902, "Round them", MrState::Closed)]);
        let below = ["!901 Count the widgets (merged) omar".to_owned(), "!902 Round them (closed) omar".to_owned()];
        assert_ne!(of_the_queue, [] as [String; 0]);
        assert_eq!(rows(&app), [of_the_queue, below.to_vec()].concat());
    }

    #[test]
    fn an_open_mr_found_by_its_number_has_no_word() {
        assert_eq!(rows(&answered("!901", vec![found(901, "Count the widgets", MrState::Open)])), ["!901 Count the widgets omar"]);
    }

    #[test]
    fn the_selected_row_stays_when_the_answer_arrives() {
        let word = first_queued().author;
        let mut app = typing(&word);
        app.handle_key(code(KeyCode::Down));
        let selected = |app: &App| {
            let palette = app.palette.as_ref().unwrap();
            app.palette_candidates(palette)[palette.selected].clone()
        };
        let before = selected(&app);
        assert_eq!(selected(&answer(app, vec![found(901, "Count", MrState::Merged)], None)), before);
    }

    #[test]
    fn at_most_ten_found_mrs_show() {
        let mrs = (901..=911).map(|number| found(number, "zyx", MrState::Merged)).collect();
        assert_eq!(rows(&answered("zyx", mrs)).len(), 10);
    }

    #[test]
    fn an_mr_the_queue_holds_is_not_listed_twice() {
        let listed = FoundMr { mr: first_queued(), state: MrState::Merged };
        assert_eq!(rows(&answered("zyx", vec![listed])), [] as [String; 0]);
    }

    #[test]
    fn another_term_narrows_what_was_found_without_asking_again() {
        let mut app = answered("zyx", vec![found(901, "zyx", MrState::Merged)]);
        press(&mut app, " @nobody");
        assert_eq!((rows(&app), asks_after_the_pause(&mut app)), (vec![], vec![]));
    }

    #[test]
    fn found_mrs_another_term_leaves_out_are_not_said_missing() {
        let mut app = answered("zyx", vec![found(901, "zyx", MrState::Merged)]);
        press(&mut app, " @nobody");
        assert_eq!(status(&app), Some(FinishedStatus::LeftOut));
    }

    #[test]
    fn a_found_row_stays_picked_when_the_queue_grows_above_it() {
        let mut app = answered("zyx", vec![found(901, "zyx", MrState::Merged), found(902, "zyx", MrState::Merged)]);
        app.handle_key(code(KeyCode::Down));
        let mut grown = scoped_sections();
        grown.open = vec![QueueMr { number: 1, title: "zyx".into(), ..first_queued() }];
        app.apply(queue_answer(Some("acme/widgets"), grown, false));
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(MrKey::new("acme/widgets", 902))]);
    }

    #[test]
    fn the_highlight_nobody_moved_goes_to_the_best_match_of_a_queue_that_lands_late() {
        let mut app = answered("zyx", vec![found(901, "zyx", MrState::Merged)]);
        let mut grown = scoped_sections();
        grown.open = vec![QueueMr { number: 1, title: "zyx".into(), ..first_queued() }];
        app.apply(queue_answer(Some("acme/widgets"), grown, false));
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(MrKey::new("acme/widgets", 1))]);
    }

    #[test]
    fn a_short_screen_shows_the_picked_row_and_the_status() {
        let mrs = (901..=910).map(|number| found(number, "zyx", MrState::Merged)).collect();
        let mut app = answer(typing("zyx"), mrs, Some("github.com: no answer".to_owned()));
        (0..9).for_each(|_| _ = app.handle_key(code(KeyCode::Down)));
        let screen = render(&mut app, 120, 13);
        assert!(screen.contains("!910 zyx") && screen.contains("not all searched"), "{screen}");
    }

    #[test]
    fn an_answer_for_an_older_text_is_dropped() {
        let mut app = typing("zyx");
        let ask = asks_after_the_pause(&mut app).remove(0);
        press(&mut app, "w");
        app.apply(Incoming::FinishedFound { ask, answer: FinishedAnswer { mrs: vec![found(901, "zyx", MrState::Merged)], failure: None } });
        assert_eq!((rows(&app), status(&app)), (vec![], Some(FinishedStatus::Searching)));
    }

    #[test]
    fn what_was_found_leaves_with_the_text_that_asked() {
        let mut app = answered("zyx", vec![found(901, "zyx", MrState::Merged)]);
        press(&mut app, "w");
        assert_eq!(rows(&app), [] as [String; 0]);
    }

    #[test]
    fn enter_opens_a_found_mr() {
        let mut app = answered("zyx", vec![found(901, "zyx", MrState::Merged)]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(MrKey::new("acme/widgets", 901))]);
    }

    #[test]
    fn few_requests_left_hold_the_search_until_there_are_more() {
        let mut app = typing("zyx");
        app.hosts.others = vec![("gl.acme.test".into(), Kind::GitLab)];
        app.rate = RateLimit { remaining: Some(12), wait: None };
        assert_eq!((asks_after_the_pause(&mut app), status(&app)), (vec![], Some(FinishedStatus::FewRequestsLeft)));
        app.rate = RateLimit::default();
        assert_eq!(asks(&mut app), vec![titled("zyx")]);
    }

    #[test]
    fn few_requests_left_on_the_main_host_do_not_hold_the_search_of_several_hosts() {
        let mut app = with_queue();
        app.hosts.others = vec![("gl.acme.test".into(), Kind::GitLab)];
        let mut app = typing_in(app, "zyx");
        app.rate = RateLimit { remaining: Some(12), wait: None };
        assert_eq!(status(&app), Some(FinishedStatus::Searching));
        assert_eq!(asks_after_the_pause(&mut app), vec![FinishedAsk::Titled { scope: None, words: "zyx".into() }]);
    }

    #[test]
    fn a_word_beside_a_number_leaves_out_an_mr_without_it() {
        let app = answered("!901 zebra", vec![found(901, "Count the widgets", MrState::Merged)]);
        assert_eq!((rows(&app), status(&app)), (vec![], Some(FinishedStatus::LeftOut)));
    }

    #[test]
    fn the_palette_says_it_searches_then_that_nothing_was_found() {
        let screen = render(&mut typing("zyx"), 120, 30);
        assert!(screen.contains("searching merged and closed MRs"), "{screen}");
        let screen = render(&mut answered("zyx", vec![]), 120, 30);
        assert!(screen.contains("no merged or closed MR found"), "{screen}");
    }

    #[test]
    fn a_failure_shows_beside_what_was_found() {
        let failure = Some("github.com: no answer".to_owned());
        let mut app = answer(typing("zyx"), vec![found(901, "zyx", MrState::Merged)], failure);
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("!901 zyx  (merged) omar"), "{screen}");
        assert!(screen.contains("merged and closed MRs not all searched · github.com: no answer"), "{screen}");
    }

    #[test]
    fn the_list_scrolls_to_a_found_row_past_the_end_of_the_palette() {
        let mut many = scoped_sections();
        many.open = (1..=12).map(|number| QueueMr { number, title: "zyx".into(), ..first_queued() }).collect();
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), many, false));
        let mrs = (901..=910).map(|number| found(number, "zyx", MrState::Merged)).collect();
        let mut app = answer(typing_in(app, "zyx"), mrs, None);
        let screen = render(&mut app, 120, 30);
        assert!(!screen.contains("!910") && screen.contains("↓ 11 more"), "{screen}");
        (0..21).for_each(|_| _ = app.handle_key(code(KeyCode::Down)));
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("!910 zyx  (merged)") && !screen.contains("more"), "{screen}");
    }
}

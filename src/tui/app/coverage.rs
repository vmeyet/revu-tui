//! The coverage of the open MR: asked once the MR is on screen, true for the head it was asked at and dropped with it.
use super::{Action, App, MrKey, Open};
use crate::coverage::AddedLines;
use crate::forge::{Coverage, Kind, LineCoverage, NoCoverage, Sha};
use crate::review::File;
use std::collections::BTreeMap;

/// What revu knows of the coverage of the MR at the head on screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum CoverageRead {
    #[default]
    NotAsked,
    Waiting,
    /// Why there is none, in the words a toast shows.
    Missing(String),
    Ready(MrCoverage),
}

/// The coverage of an MR beside its diff, counted once as it arrives so no frame counts it again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MrCoverage {
    coverage: Coverage,
    /// What a report says of the added lines, by file; one with no such line is absent.
    added: BTreeMap<String, AddedLines>,
    covered: usize,
    not_covered: usize,
}

impl MrCoverage {
    pub(crate) fn new(files: &[File], coverage: Coverage) -> Self {
        let added_of = |file: &File| Some((file.new_path.clone(), AddedLines::new(&file.hunks, coverage.files.get(&file.new_path)?)));
        let added: BTreeMap<String, AddedLines> = files.iter().filter_map(added_of).collect();
        let covered = added.values().map(|lines| lines.covered.len()).sum();
        let not_covered = added.values().map(|lines| lines.not_covered.len()).sum();
        Self { coverage, added, covered, not_covered }
    }

    /// Whether a test ran line `number` of the new side; `None` when no report names it.
    pub(crate) fn line(&self, path: &str, number: u32) -> Option<LineCoverage> {
        self.coverage.files.get(path)?.line(number)
    }

    pub(crate) fn names_file(&self, path: &str) -> bool {
        self.coverage.files.contains_key(path)
    }

    fn has_bars(&self) -> bool {
        !self.coverage.files.is_empty()
    }

    /// How many added lines of the file no test ran.
    pub(crate) fn not_covered_in(&self, path: &str) -> usize {
        self.added.get(path).map_or(0, |lines| lines.not_covered.len())
    }

    /// How many added lines of the MR no test ran.
    pub(crate) fn not_covered(&self) -> usize {
        self.not_covered
    }

    /// The count of the MR; `None` when no report names an added line.
    pub(crate) fn count(&self) -> Option<String> {
        let named = self.covered + self.not_covered;
        (named > 0).then(|| format!("{} of {named} added lines not covered", self.not_covered))
    }

    /// The jobs that failed and sent no report, so the count may hold lines they ran.
    pub(crate) fn failed_jobs(&self) -> Option<String> {
        match self.coverage.failed_jobs.as_slice() {
            [] => None,
            [job] => Some(format!("`{job}` failed")),
            jobs => Some(format!("{} jobs failed", jobs.len())),
        }
    }

    /// The count, then all that makes it less than the whole truth.
    fn summary(&self) -> String {
        let count = self.count().unwrap_or_else(|| "no coverage report names an added line".to_owned());
        let failed = (!self.coverage.failed_jobs.is_empty())
            .then(|| format!("a line only `{}` runs shows as not covered", self.coverage.failed_jobs.join("` or `")));
        let left_out = self.coverage.left_out.iter().map(|(path, reason)| format!("{path} left out: {reason}"));
        std::iter::once(count).chain(failed).chain(left_out).collect::<Vec<_>>().join(" · ")
    }
}

impl CoverageRead {
    /// The coverage to draw while the reader has it on.
    pub(crate) fn shown(&self, is_on: bool) -> Option<&MrCoverage> {
        self.ready().filter(|_| is_on)
    }

    fn ready(&self) -> Option<&MrCoverage> {
        match self {
            Self::Ready(coverage) => Some(coverage),
            Self::NotAsked | Self::Waiting | Self::Missing(_) => None,
        }
    }

    /// Whether asking now may tell something new: a reason goes away with a pipeline that ends, or a job run again.
    fn is_worth_asking(&self) -> bool {
        match self {
            Self::NotAsked | Self::Missing(_) => true,
            Self::Waiting => false,
            Self::Ready(known) => !known.coverage.is_final(),
        }
    }

    /// What it says, or why it says nothing.
    fn words(&self) -> String {
        match self {
            Self::NotAsked => "coverage not read yet · r reads the MR again".to_owned(),
            Self::Waiting => "reading the coverage…".to_owned(),
            Self::Missing(reason) => reason.clone(),
            Self::Ready(coverage) => coverage.summary(),
        }
    }
}

impl App {
    /// The coverage the open diff shows, unless the reader turned it off.
    pub(crate) fn coverage_on_screen(&self) -> Option<&MrCoverage> {
        self.open.as_ref()?.coverage.shown(self.shows_coverage)
    }

    /// Asks for the coverage of the open MR at the head on screen, unless it is off, on its way or known for good.
    pub(super) fn ask_coverage(&mut self) -> Option<Action> {
        let open = self.open.as_ref().filter(|open| self.shows_coverage && open.coverage.is_worth_asking())?;
        let kind = self.hosts.kind_of(&open.key);
        if kind != Kind::GitLab {
            let reason = missing(NoCoverage::Unsupported(kind));
            self.update_open(|open| Open { coverage: reason.into(), ..open });
            return None;
        }
        let ask = Action::LoadCoverage { key: open.key.clone(), refs: open.review.mr.refs.clone() };
        if open.coverage.ready().is_none() {
            self.update_open(|open| Open { coverage: CoverageRead::Waiting.into(), ..open });
        }
        Some(ask)
    }

    /// The forge answered for `head`: nothing changes when another MR or another head shows by now.
    pub(super) fn apply_coverage(&mut self, key: &MrKey, head: &Sha, answer: Result<Coverage, NoCoverage>) {
        self.update_open_at(key, head, |open| {
            let read = answer.map_or_else(missing, |found| CoverageRead::Ready(MrCoverage::new(&open.review.files, found)));
            Open { coverage: read.into(), ..open }
        });
    }

    /// The request failed: what was known stays, else the reason waits for the reader to ask.
    pub(super) fn coverage_failed(&mut self, key: &MrKey, head: &Sha, message: &str) {
        self.update_open_at(key, head, |open| match *open.coverage {
            CoverageRead::Ready(_) => open,
            _ => Open { coverage: CoverageRead::Missing(format!("coverage not read: {message}")).into(), ..open },
        });
    }

    fn update_open_at(&mut self, key: &MrKey, head: &Sha, change: impl FnOnce(Open) -> Open) {
        self.update_open_of(key, |open| if open.review.mr.refs.head == *head { change(open) } else { open });
    }

    /// `zu`: the bars off, or on again; where there is none to turn off, why.
    pub(super) fn toggle_coverage(&mut self) -> Vec<Action> {
        if self.coverage_on_screen().is_some_and(MrCoverage::has_bars) {
            self.shows_coverage = false;
            self.toast("coverage hidden");
            return vec![];
        }
        self.shows_coverage = true;
        let knows_nothing = self.open.as_ref().is_some_and(|open| *open.coverage == CoverageRead::NotAsked);
        let ask = if knows_nothing { self.ask_coverage() } else { None };
        self.say_coverage();
        ask.into_iter().collect()
    }

    fn say_coverage(&mut self) {
        if let Some(words) = self.open.as_ref().map(|open| open.coverage.words()) {
            self.toast(words);
        }
    }

    /// `:set coverage=on` and `off`: from now on, and saved.
    pub(super) fn set_coverage(&mut self, value: &str) -> Vec<Action> {
        let shows = match value {
            "on" | "true" => true,
            "off" | "false" => false,
            _ => {
                self.warn(format!("no coverage `{value}` · on or off"));
                return vec![];
            }
        };
        self.shows_coverage = shows;
        self.toast(format!("coverage {}, saved", if shows { "on" } else { "off" }));
        std::iter::once(Action::SaveCoverage(shows)).chain(self.on_the_mr(Self::ask_coverage)).collect()
    }
}

fn missing(reason: NoCoverage) -> CoverageRead {
    CoverageRead::Missing(format!("no coverage: {reason}"))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::super::{Failure, Focus, Incoming, Settings};
    use super::*;
    use crate::forge::{Mr, PipelineStatus};
    use crate::review::Review;
    use crate::review::tests::coverage_of_charge;
    use crossterm::event::KeyCode;
    use std::time::Duration;

    fn asks(actions: &[Action]) -> bool {
        actions.iter().any(|action| matches!(action, Action::LoadCoverage { .. }))
    }

    fn answered(head: &str, coverage: Result<Coverage, NoCoverage>) -> Incoming {
        Incoming::Coverage { key: mr_key(), head: head.into(), coverage }
    }

    fn fresh(review: Review) -> Incoming {
        Incoming::Review { key: mr_key(), review: Box::new(review), cached: None }
    }

    fn pushed() -> Review {
        let mr = mr();
        let refs = crate::forge::Refs { head: "cccc".into(), ..mr.refs.clone() };
        Review::new(Mr { refs, ..mr }, &diffs(), discussions(), &[])
    }

    fn missing_a_job() -> Coverage {
        Coverage { failed_jobs: vec!["e2e".into()], ..coverage_of_charge() }
    }

    #[test]
    fn a_fresh_review_asks_once_for_the_head_on_screen() {
        let mut app = with_queue();
        app.queue_move(0);
        app.handle_key(code(KeyCode::Enter));
        app.handle_key(code(KeyCode::Enter));
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: Some(Duration::from_secs(60)) });
        assert!(!asks(&app.take_actions()), "the cache paints first");
        app.apply(fresh(review()));
        let asked = app.take_actions();
        assert!(asked.iter().any(|a| matches!(a, Action::LoadCoverage { key, refs } if *key == mr_key() && refs.head.as_str() == "bbbb")));
        app.apply(fresh(review()));
        assert!(!asks(&app.take_actions()), "the answer is on its way");
    }

    #[test]
    fn nothing_is_asked_while_it_is_off_and_turning_it_on_asks() {
        let mut app = App::new(Settings { coverage: false, ..settings() });
        app.open = Some(Open::new(mr_key(), review(), None));
        app.apply(fresh(review()));
        assert!(!asks(&app.take_actions()));
        app.focus = Focus::Review;
        assert!(asks(&press(&mut app, "zu")));
        assert_eq!(toast(&app), "reading the coverage…");
    }

    #[test]
    fn a_push_drops_the_marks_at_once_and_asks_for_the_new_head() {
        let mut app = with_coverage(coverage_of_charge());
        app.apply(fresh(pushed()));
        assert_eq!(app.coverage_on_screen(), None);
        assert!(asks(&app.take_actions()));
    }

    #[test]
    fn a_diff_that_changed_at_the_same_head_drops_the_marks() {
        let mut app = with_coverage(coverage_of_charge());
        app.apply(fresh(Review::new(mr(), &diffs()[..1], discussions(), &[])));
        assert_eq!(app.coverage_on_screen(), None);
    }

    #[test]
    fn a_refresh_at_the_same_head_keeps_the_marks_and_asks_nothing() {
        let mut app = with_coverage(coverage_of_charge());
        app.apply(fresh(review()));
        assert!(app.coverage_on_screen().is_some());
        assert!(!asks(&app.take_actions()));
    }

    #[test]
    fn an_answer_for_an_older_head_or_another_mr_is_dropped() {
        let mut app = with_review();
        app.apply(answered("aaaa", Ok(coverage_of_charge())));
        let other = MrKey::new("acme/widgets", 43);
        app.apply(Incoming::Coverage { key: other, head: "bbbb".into(), coverage: Ok(coverage_of_charge()) });
        assert_eq!(app.coverage_on_screen(), None);
        app.apply(answered("bbbb", Ok(coverage_of_charge())));
        assert_eq!(app.coverage_on_screen().unwrap().count().unwrap(), "2 of 3 added lines not covered");
    }

    #[test]
    fn a_reason_is_said_only_when_asked_and_asked_again_with_a_refresh() {
        let mut app = with_review();
        app.apply(answered("bbbb", Err(NoCoverage::NoReport)));
        assert_eq!(app.toast, None);
        assert!(!asks(&press(&mut app, "zu")));
        assert_eq!(toast(&app), "no coverage: its newest pipeline has no coverage report");
        app.apply(fresh(review()));
        assert!(asks(&app.take_actions()));
    }

    #[test]
    fn a_pipeline_that_moves_asks_again_for_the_reason_it_gave() {
        let mut app = with_review();
        app.apply(answered("bbbb", Err(NoCoverage::PipelineIs(PipelineStatus::Running))));
        app.apply(Incoming::Mr { key: mr_key(), mr: Box::new(mr()) });
        assert!(!asks(&app.take_actions()), "nothing moved");
        let done = Mr { pipeline: None, ..mr() };
        app.apply(Incoming::Mr { key: mr_key(), mr: Box::new(done) });
        assert!(asks(&app.take_actions()));
    }

    #[test]
    fn a_failed_request_says_why_on_zu_and_never_takes_marks_away() {
        let failed = || Incoming::Failed { what: Failure::Coverage { key: mr_key(), head: "bbbb".into() }, message: "timed out".into() };
        let mut app = with_review();
        app.apply(failed());
        assert_eq!(app.toast, None);
        assert_eq!(*app.open.as_ref().unwrap().coverage, CoverageRead::Missing("coverage not read: timed out".into()));
        let mut app = with_coverage(missing_a_job());
        app.apply(fresh(review()));
        assert!(asks(&app.take_actions()), "the job may have been run again");
        assert!(app.coverage_on_screen().is_some());
        app.apply(failed());
        assert!(app.coverage_on_screen().is_some());
    }

    #[test]
    fn zu_hides_the_marks_and_brings_them_back_with_the_whole_story() {
        let mut app = with_coverage(missing_a_job());
        press(&mut app, "zu");
        assert_eq!((toast(&app), app.coverage_on_screen()), ("coverage hidden", None));
        press(&mut app, "zu");
        assert_eq!(toast(&app), "2 of 3 added lines not covered · a line only `e2e` runs shows as not covered");
        assert!(app.coverage_on_screen().is_some());
    }

    #[test]
    fn zu_says_so_when_no_report_names_a_file_of_the_mr() {
        let mut app = with_coverage(Coverage::default());
        press(&mut app, "zu");
        assert_eq!(toast(&app), "no coverage report names an added line");
        assert!(app.shows_coverage);
    }

    #[test]
    fn set_coverage_turns_the_marks_off_and_saves_it() {
        let mut app = with_coverage(coverage_of_charge());
        assert_eq!(command(&mut app, ":set coverage=off"), [Action::SaveCoverage(false)]);
        assert_eq!(app.coverage_on_screen(), None);
        assert_eq!(command(&mut app, ":set coverage=on"), [Action::SaveCoverage(true)]);
        assert!(app.coverage_on_screen().is_some());
        assert_eq!(command(&mut app, ":set coverage=maybe"), []);
    }

    #[test]
    fn a_worktree_asks_nothing_and_says_why_on_zu() {
        let mut app = local_app();
        assert!(!asks(&press(&mut app, "zu")));
        assert_eq!(toast(&app), "no coverage: revu does not read coverage here yet");
    }

    #[test]
    fn the_diff_of_one_commit_shows_no_mark_and_the_mr_still_gets_its_answer() {
        let mut app = with_commit_diff();
        app.apply(answered("bbbb", Ok(coverage_of_charge())));
        assert_eq!(app.coverage_on_screen(), None);
        command(&mut app, ":set coverage=on");
        assert_eq!(*app.open.as_ref().unwrap().coverage, CoverageRead::NotAsked);
        app.handle_key(code(KeyCode::Esc));
        assert!(app.coverage_on_screen().is_some());
    }

    #[test]
    fn snapshot_the_bars_the_count_of_the_file_and_of_the_mr() {
        let mut app = with_coverage(missing_a_job());
        insta::assert_snapshot!("coverage", render(&mut app, 110, 22));
        app.layout.zen = true;
        insta::assert_snapshot!("coverage_zen", render(&mut app, 110, 8));
    }

    #[test]
    fn snapshot_at_60_columns_the_count_of_the_mr_takes_its_own_row() {
        let mut app = with_coverage(missing_a_job());
        insta::assert_snapshot!("coverage_compact", render(&mut app, 60, 22));
        app.layout.zen = true;
        let zen = render(&mut app, 60, 8);
        assert!(zen.lines().any(|line| line.ends_with("· 2 not covered")), "the line keeps whole words:\n{zen}");
    }

    #[test]
    fn the_help_explains_the_bars_only_while_they_show() {
        let mut app = with_coverage(coverage_of_charge());
        let explains = |app: &App| app.legend().iter().any(|mark| mark.means == "no test ran the line");
        assert!(explains(&app));
        press(&mut app, "zu");
        assert!(!explains(&app));
    }
}

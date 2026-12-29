//! The coverage of the open MR: asked once the MR is on screen, true for the head it was asked at and dropped with it.
use super::pane::next_row;
use super::{Action, App, MrKey, Open};
use crate::coverage::{self, AddedLines};
use crate::forge::{Coverage, Kind, LineCoverage, NoCoverage, Refs};
use crate::review::{File, Place, Row, Side};
use std::collections::BTreeMap;
use vtui::toward::Toward;

/// What revu knows of the coverage of the MR at the head on screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum CoverageRead {
    #[default]
    NotRead,
    /// Why there is none.
    Missing(NoCoverage),
    /// The request failed: what the forge or the network said.
    Failed(String),
    Ready(MrCoverage),
}

/// A request for the coverage of the open MR that is on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CoverageRequest {
    /// The diff it asks for, which tells its answer from the one of a request sent before a push.
    refs: Refs,
    /// Something changed since it was sent, so its answer may be old by the time it lands.
    is_asked_again: bool,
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

/// The added lines no test ran among those a report names: `2 of 18`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Missed {
    pub(crate) not_covered: usize,
    named: usize,
}

impl std::fmt::Display for Missed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} of {}", self.not_covered, self.named)
    }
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

    fn is_not_covered(&self, path: &str, number: u32) -> bool {
        self.added.get(path).is_some_and(|lines| lines.not_covered.contains(&number))
    }

    /// The added lines no test ran; `None` when no line is known as one.
    fn missed(&self) -> Option<Missed> {
        (self.not_covered > 0).then_some(Missed { not_covered: self.not_covered, named: self.covered + self.not_covered })
    }

    /// The jobs that failed and sent no report, so the count may hold lines they ran.
    fn failed_jobs(&self) -> Option<String> {
        match self.coverage.failed_jobs.as_slice() {
            [] => None,
            [job] => Some(format!("`{job}` failed")),
            jobs => Some(format!("{} jobs failed", jobs.len())),
        }
    }

    /// The count, then all that makes it less than the whole truth.
    fn summary(&self) -> String {
        let left_out = self.coverage.left_out.iter().map(|(path, reason)| format!("{path} left out: {reason}"));
        self.count_and_failed_jobs().into_iter().chain(left_out).collect::<Vec<_>>().join(" · ")
    }

    /// The same with the files left out only counted, as an MR may have many.
    fn summary_in_short(&self) -> String {
        let left_out = match self.coverage.left_out.len() {
            0 => None,
            1 => Some("1 file left out".to_owned()),
            files => Some(format!("{files} files left out")),
        };
        self.count_and_failed_jobs().into_iter().chain(left_out).collect::<Vec<_>>().join(" · ")
    }

    fn count_and_failed_jobs(&self) -> Vec<String> {
        let count = self.missed().map_or_else(|| coverage::none_missed(self.covered), |count| format!("{count} added lines not covered"));
        let effect = if self.not_covered > 0 { "lines run nowhere else show as not covered" } else { "more lines may have data" };
        let failed = self.failed_jobs().map(|jobs| format!("{jobs} and sent no report: {effect}"));
        std::iter::once(count).chain(failed).collect()
    }
}

impl CoverageRead {
    /// The added lines of the MR no test ran; `None` when no line is known as one.
    pub(crate) fn missed(&self) -> Option<Missed> {
        self.ready()?.missed()
    }

    /// Why the numbers are not safe: a job failed and sent no report, or a report cannot be read.
    pub(crate) fn doubt(&self) -> Option<String> {
        match self {
            Self::Ready(coverage) => coverage.failed_jobs(),
            Self::Missing(reason @ NoCoverage::Unreadable) => Some(reason.to_string()),
            Self::NotRead | Self::Missing(_) | Self::Failed(_) => None,
        }
    }

    /// The coverage to draw while the reader has it on.
    pub(crate) fn shown(&self, is_on: bool) -> Option<&MrCoverage> {
        self.ready().filter(|_| is_on)
    }

    fn ready(&self) -> Option<&MrCoverage> {
        match self {
            Self::Ready(coverage) => Some(coverage),
            Self::NotRead | Self::Missing(_) | Self::Failed(_) => None,
        }
    }

    /// Whether asking now may tell something new: a reason goes away with a pipeline that ends, or a job run again.
    fn is_worth_asking(&self) -> bool {
        match self {
            Self::NotRead | Self::Missing(_) | Self::Failed(_) => true,
            Self::Ready(known) => !known.coverage.is_final(),
        }
    }

    /// What it says, or why it says nothing.
    fn words(&self) -> String {
        match self {
            Self::NotRead => "reading the coverage…".to_owned(),
            Self::Missing(reason) => format!("no coverage: {reason}"),
            Self::Failed(message) => format!("coverage not read: {message}"),
            Self::Ready(coverage) => coverage.summary(),
        }
    }
}

impl App {
    /// The coverage the open diff shows, unless the reader turned it off.
    pub(crate) fn coverage_on_screen(&self) -> Option<&MrCoverage> {
        self.open.as_ref()?.coverage.shown(self.shows_coverage)
    }

    /// Asks for the coverage of the open MR at the head on screen, unless it is off or known for good.
    /// One request runs at a time, so no older answer lands after a newer one: asked meanwhile, it goes once more after.
    pub(super) fn ask_coverage(&mut self) -> Option<Action> {
        let open = self.open.as_ref().filter(|open| self.shows_coverage && open.coverage.is_worth_asking())?;
        let kind = self.hosts.kind_of(&open.key);
        if kind != Kind::GitLab {
            let reason = CoverageRead::Missing(NoCoverage::Unsupported(kind));
            self.update_open(|open| Open { coverage: reason.into(), ..open });
            return None;
        }
        if let Some(sent) = open.coverage_request.as_deref() {
            let request = CoverageRequest { is_asked_again: true, ..sent.clone() };
            self.update_open(|open| Open { coverage_request: Some(request.into()), ..open });
            return None;
        }
        let (key, refs) = (open.key.clone(), open.review.mr.refs.clone());
        let request = CoverageRequest { refs: refs.clone(), is_asked_again: false };
        self.update_open(|open| Open { coverage_request: Some(request.into()), ..open });
        Some(Action::LoadCoverage { key, refs })
    }

    /// The forge answered for the diff of `refs`: nothing changes when another one shows by now.
    pub(super) fn apply_coverage(&mut self, key: &MrKey, refs: &Refs, answer: Result<Coverage, NoCoverage>) {
        self.coverage_answered(key, refs, |open| {
            let read = answer.map_or_else(CoverageRead::Missing, |found| CoverageRead::Ready(MrCoverage::new(&open.review.files, found)));
            Open { coverage: read.into(), ..open }
        });
    }

    /// The request failed: what was known stays, else the reason waits for the reader to ask.
    pub(super) fn coverage_failed(&mut self, key: &MrKey, refs: &Refs, message: &str) {
        self.coverage_answered(key, refs, |open| match *open.coverage {
            CoverageRead::Ready(_) => open,
            _ => Open { coverage: CoverageRead::Failed(message.to_owned()).into(), ..open },
        });
    }

    /// The request for `refs` is over, and `change` applies only while they are still those on screen. When they are not,
    /// whatever moved them, the coverage of the new ones is asked for here.
    fn coverage_answered(&mut self, key: &MrKey, refs: &Refs, change: impl FnOnce(Open) -> Open) {
        let Some(open) = self.open.as_ref().filter(|open| open.key == *key) else { return };
        let is_on_screen = open.review.mr.refs == *refs;
        let request = open.coverage_request.as_deref().filter(|request| request.refs == *refs);
        let asks_again = request.is_some_and(|request| request.is_asked_again || !is_on_screen);
        if request.is_some() {
            self.update_open(|open| Open { coverage_request: None, ..open });
        }
        if is_on_screen {
            self.update_open(change);
        }
        if asks_again {
            let ask = self.ask_coverage();
            self.composed.extend(ask);
        }
    }

    /// `zu`: the bars off, or on again; where there is none to turn off, why.
    pub(super) fn toggle_coverage(&mut self) -> Vec<Action> {
        if self.coverage_on_screen().is_some_and(MrCoverage::has_bars) {
            self.shows_coverage = false;
            self.toast("coverage hidden");
            return vec![];
        }
        self.shows_coverage = true;
        let ask = self.ask_coverage();
        self.say_coverage();
        ask.into_iter().collect()
    }

    /// `]u` `[u`: the next added line no test ran, across files, a fold on the way opening; with none, why.
    pub(super) fn jump_to_not_covered(&mut self, toward: Toward) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        if !self.shows_coverage {
            self.toast(format!("coverage is hidden · {} shows it", self.keymap.label("zu")));
            return vec![];
        }
        if open.review.peek == Some(Side::Old) {
            self.toast("the code before has no added line");
            return vec![];
        }
        if let Some(target) = self.coverage_on_screen().and_then(|coverage| next_not_covered(open, coverage, toward)) {
            return self.jump_to_row(&target);
        }
        let ask = if *open.coverage == CoverageRead::NotRead { self.ask_coverage() } else { None };
        self.say_coverage();
        ask.into_iter().collect()
    }

    /// What the cover page says of the coverage; nothing while it is off or nobody asked for it, nor on a forge revu
    /// reads none from.
    pub(crate) fn coverage_on_the_cover(&self) -> Option<String> {
        let open = self.open.as_ref()?.mr_layer();
        let is_asked = *open.coverage != CoverageRead::NotRead || open.coverage_request.is_some();
        let is_read = self.shows_coverage && is_asked && self.hosts.kind_of(&open.key) == Kind::GitLab;
        is_read.then(|| match open.coverage.shown(true) {
            Some(coverage) => coverage.summary_in_short(),
            None => open.coverage.words(),
        })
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

fn next_not_covered(open: &Open, coverage: &MrCoverage, toward: Toward) -> Option<Row> {
    next_row(open, toward, |row| match open.review.place_of(row) {
        Some(Place::Line { file, new: Some(number), .. }) => coverage.is_not_covered(&open.review.files[file].new_path, number),
        _ => false,
    })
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

    fn refs_at(head: &str) -> Refs {
        Refs { head: head.into(), ..mr().refs }
    }

    fn answered(head: &str, coverage: Result<Coverage, NoCoverage>) -> Incoming {
        Incoming::Coverage { key: mr_key(), refs: refs_at(head), coverage }
    }

    fn fresh(review: Review) -> Incoming {
        Incoming::Review { key: mr_key(), review: Box::new(review), cached: None }
    }

    fn pushed() -> Review {
        Review::new(Mr { refs: refs_at("cccc"), ..mr() }, &diffs(), discussions(), &[])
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
    fn an_answer_for_an_older_head_another_base_or_another_mr_is_dropped() {
        let mut app = with_review();
        app.apply(answered("aaaa", Ok(coverage_of_charge())));
        let refs = Refs { base: "9999".into(), ..refs_at("bbbb") };
        app.apply(Incoming::Coverage { key: mr_key(), refs, coverage: Ok(coverage_of_charge()) });
        let other = MrKey::new("acme/widgets", 43);
        app.apply(Incoming::Coverage { key: other, refs: refs_at("bbbb"), coverage: Ok(coverage_of_charge()) });
        assert_eq!(app.coverage_on_screen(), None);
        app.apply(answered("bbbb", Ok(coverage_of_charge())));
        assert_eq!(app.open.as_ref().unwrap().coverage.missed().unwrap().to_string(), "2 of 3");
    }

    #[test]
    fn a_reason_is_said_only_when_asked_and_asked_again_with_a_refresh() {
        let mut app = with_review();
        app.apply(answered("bbbb", Err(NoCoverage::NoReport)));
        assert_eq!(app.toast, None);
        assert!(asks(&press(&mut app, "zu")), "a job may have been run again since");
        assert_eq!(toast(&app), "no coverage: its newest pipeline has no coverage report");
        app.apply(answered("bbbb", Err(NoCoverage::NoReport)));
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
    fn one_request_runs_at_a_time_and_what_changed_meanwhile_is_read_after_it() {
        let mut app = with_review();
        app.apply(Incoming::Mr { key: mr_key(), mr: Box::new(Mr { pipeline: None, ..mr() }) });
        assert!(!asks(&app.take_actions()), "the first request still runs");
        app.apply(answered("bbbb", Err(NoCoverage::PipelineIs(PipelineStatus::Running))));
        assert!(asks(&app.take_actions()), "its answer is older than the pipeline on screen");
        app.apply(answered("bbbb", Ok(coverage_of_charge())));
        assert!(!asks(&app.take_actions()));
        assert!(app.coverage_on_screen().is_some());
    }

    fn retargeted() -> Mr {
        Mr { refs: Refs { base: "9999".into(), ..mr().refs }, ..mr() }
    }

    fn asks_for_the_new_base(actions: &[Action]) -> bool {
        matches!(actions, [Action::LoadCoverage { refs, .. }] if *refs == retargeted().refs)
    }

    /// The MR gets another base by `moved` while its coverage is read: that answer is dropped, then the new one is asked
    /// for and shown.
    fn assert_the_new_base_gets_its_coverage(moved: Incoming, old_answer: Incoming) {
        let mut app = with_review();
        app.apply(fresh(review()));
        app.apply(moved);
        assert!(!asks(&app.take_actions()), "one request at a time");
        app.apply(old_answer);
        assert_eq!(*app.open.as_ref().unwrap().coverage, CoverageRead::NotRead, "it is of the old base");
        assert!(asks_for_the_new_base(&app.take_actions()));
        app.apply(Incoming::Coverage { key: mr_key(), refs: retargeted().refs, coverage: Ok(coverage_of_charge()) });
        assert!(app.coverage_on_screen().is_some());
        assert!(!asks(&app.take_actions()));
    }

    fn failed_at_the_old_base() -> Incoming {
        Incoming::Failed { what: Failure::Coverage { key: mr_key(), refs: refs_at("bbbb") }, message: "timed out".into() }
    }

    #[test]
    fn a_poll_that_finds_another_base_asks_for_its_coverage() {
        let moved = || Incoming::Mr { key: mr_key(), mr: Box::new(retargeted()) };
        assert_the_new_base_gets_its_coverage(moved(), answered("bbbb", Ok(coverage_of_charge())));
        assert_the_new_base_gets_its_coverage(moved(), failed_at_the_old_base());
    }

    #[test]
    fn a_refresh_that_finds_another_base_asks_for_its_coverage() {
        let moved = || fresh(Review::new(retargeted(), &diffs(), discussions(), &[]));
        assert_the_new_base_gets_its_coverage(moved(), answered("bbbb", Ok(coverage_of_charge())));
        assert_the_new_base_gets_its_coverage(moved(), failed_at_the_old_base());
    }

    #[test]
    fn an_answer_from_before_a_push_leaves_the_request_for_the_new_head_alone() {
        let mut app = with_review();
        app.apply(fresh(pushed()));
        assert!(asks(&app.take_actions()), "a push waits for no older answer");
        app.apply(answered("bbbb", Ok(coverage_of_charge())));
        app.apply(fresh(pushed()));
        assert!(!asks(&app.take_actions()), "the new one is still on its way");
    }

    #[test]
    fn zu_asks_again_for_marks_that_were_not_final_when_hidden() {
        let mut app = with_coverage(missing_a_job());
        assert!(!asks(&press(&mut app, "zu")));
        assert!(asks(&press(&mut app, "zu")));
    }

    #[test]
    fn a_failed_request_says_why_on_zu_and_never_takes_marks_away() {
        let failed = || Incoming::Failed { what: Failure::Coverage { key: mr_key(), refs: refs_at("bbbb") }, message: "timed out".into() };
        let mut app = with_review();
        app.apply(failed());
        assert_eq!(app.toast, None);
        assert_eq!(*app.open.as_ref().unwrap().coverage, CoverageRead::Failed("timed out".into()));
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
        assert_eq!(
            toast(&app),
            "2 of 3 added lines not covered · `e2e` failed and sent no report: lines run nowhere else show as not covered"
        );
        assert!(app.coverage_on_screen().is_some());
    }

    #[test]
    fn zu_says_so_when_no_report_names_a_file_of_the_mr() {
        let mut app = with_coverage(Coverage::default());
        press(&mut app, "zu");
        assert_eq!(toast(&app), "no added line has coverage data");
        assert!(app.shows_coverage);
    }

    #[test]
    fn an_mr_with_no_line_missed_reads_as_covered_for_the_lines_with_data() {
        let mut ran = crate::forge::FileCoverage::default();
        ran.record(13, LineCoverage::Covered);
        ran.record(14, LineCoverage::Covered);
        let files = [("src/pay/charge.rs".to_owned(), ran)].into();
        let mut app = with_coverage(Coverage { files, ..missing_a_job() });
        assert_eq!(
            app.coverage_on_the_cover().unwrap(),
            "all 2 added lines with coverage data are covered · `e2e` failed and sent no report: more lines may have data"
        );
        for (zen, width) in [(false, 60), (false, 160), (true, 160)] {
            app.layout.zen = zen;
            let screen = render(&mut app, width, 22);
            assert!(screen.contains("`e2e` failed") && !screen.contains("coverage data"), "zen {zen}, {width}: {screen}");
        }
    }

    /// The first rows of the diff pane, where the header is.
    fn header_of(app: &mut App, width: u16) -> String {
        render(app, width, 22).lines().take(4).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn the_header_says_nothing_of_the_coverage_when_no_line_is_known_as_missed() {
        let mut ran = crate::forge::FileCoverage::default();
        ran.record(13, LineCoverage::Covered);
        let covered = Coverage { files: [("src/pay/charge.rs".to_owned(), ran)].into(), ..Coverage::default() };
        let plain = |app: &mut App| [60, 110, 160].map(|width| header_of(app, width));
        let without = plain(&mut with_review());
        assert_eq!(plain(&mut with_coverage(covered)), without);
        assert_eq!(plain(&mut with_coverage(Coverage::default())), without, "no added line has data");
        let mut no_pipeline = with_review();
        no_pipeline.apply(answered("bbbb", Err(NoCoverage::NoPipeline)));
        assert_eq!(plain(&mut no_pipeline), without, "a calm reason waits on the cover");
    }

    #[test]
    fn the_header_warns_of_a_report_that_cannot_be_read() {
        let mut app = with_review();
        app.apply(answered("bbbb", Err(NoCoverage::Unreadable)));
        for (zen, width) in [(false, 60), (false, 110), (true, 160)] {
            app.layout.zen = zen;
            let header = header_of(&mut app, width);
            assert!(header.contains("a coverage report cannot be read"), "zen {zen}, {width}: {header}");
        }
        press(&mut app, "zu");
        assert_eq!(toast(&app), "no coverage: a coverage report cannot be read");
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
        assert_eq!(*app.open.as_ref().unwrap().coverage, CoverageRead::NotRead);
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

    /// The fixture reports, and one that says the added line of the folded `Cargo.lock` never ran.
    fn across_files() -> Coverage {
        let mut lock = crate::forge::FileCoverage::default();
        lock.record(1, LineCoverage::NotCovered);
        let mut coverage = coverage_of_charge();
        coverage.files.insert("Cargo.lock".into(), lock);
        coverage
    }

    /// The path and the new number of the line under the cursor.
    fn line_here(app: &App) -> (String, Option<u32>) {
        let open = app.open.as_ref().unwrap();
        let Some(Place::Line { file, new, .. }) = open.review.place_of(open.row().unwrap()) else { panic!("not on a line") };
        (open.review.files[file].new_path.clone(), new)
    }

    #[test]
    fn next_not_covered_walks_every_added_line_across_files_opening_folds_and_wraps() {
        let mut app = with_coverage(across_files());
        let charge = |number| ("src/pay/charge.rs".to_owned(), Some(number));
        let lock = ("Cargo.lock".to_owned(), Some(1));
        let mut walk = |keys: &str| {
            press(&mut app, keys);
            line_here(&app)
        };
        assert_eq!([walk("]u"), walk("]u"), walk("]u"), walk("]u")], [charge(14), charge(42), lock.clone(), charge(14)]);
        assert_eq!([walk("[u"), walk("[u")], [lock, charge(42)]);
    }

    #[test]
    fn next_not_covered_works_on_azerty() {
        let mut app = with_coverage(coverage_of_charge());
        app.keymap = keymap("layout = \"azerty\"");
        press(&mut app, ")u");
        assert_eq!(line_here(&app).1, Some(14));
        press(&mut app, "(u");
        assert_eq!(line_here(&app).1, Some(42));
    }

    #[test]
    fn next_not_covered_says_why_when_there_is_none() {
        let mut app = with_review();
        press(&mut app, "]u");
        assert_eq!(toast(&app), "reading the coverage…");
        app.apply(answered("bbbb", Err(NoCoverage::NoPipeline)));
        press(&mut app, "]u");
        assert_eq!(toast(&app), "no coverage: no pipeline ran for it");
        app.apply(answered("bbbb", Ok(Coverage::default())));
        press(&mut app, "]u");
        assert_eq!(toast(&app), "no added line has coverage data");
        press(&mut app, ":set coverage=off");
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "]u");
        assert_eq!(toast(&app), "coverage is hidden · zu shows it");
    }

    #[test]
    fn snapshot_the_tree_and_the_cover_say_what_is_not_covered() {
        let mut app = with_coverage(missing_a_job());
        press(&mut app, "t");
        insta::assert_snapshot!("coverage_tree", render(&mut app, 150, 10));
        press(&mut app, "ti");
        insta::assert_snapshot!("coverage_cover", render(&mut app, 90, 30));
    }

    #[test]
    fn next_not_covered_goes_from_the_thread_pane_too() {
        let mut app = with_coverage(coverage_of_charge());
        press(&mut app, "Tl");
        assert_eq!(app.focus, Focus::Side);
        assert_eq!(press(&mut app, "]u"), []);
        assert_eq!(line_here(&app).1, Some(14));
    }

    #[test]
    fn next_not_covered_asks_when_the_mr_only_came_from_the_cache() {
        let mut app = with_queue();
        app.open = Some(Open::new(mr_key(), review(), None));
        app.focus = Focus::Review;
        assert_eq!(app.coverage_on_the_cover(), None);
        assert!(asks(&press(&mut app, "]u")));
        assert_eq!(app.coverage_on_the_cover().unwrap(), "reading the coverage…");
    }

    #[test]
    fn next_not_covered_says_the_code_before_has_no_added_line() {
        let mut app = with_coverage(coverage_of_charge());
        press(&mut app, "<]u");
        assert_eq!(toast(&app), "the code before has no added line");
    }

    #[test]
    fn the_cover_counts_the_files_left_out_and_zu_names_them() {
        let reason = crate::forge::LeftOut::ChangedOnTarget;
        let left_out = [("a.rs".to_owned(), reason), ("b.rs".to_owned(), reason)].into();
        let app = with_coverage(Coverage { left_out, ..coverage_of_charge() });
        assert_eq!(app.coverage_on_the_cover().unwrap(), "2 of 3 added lines not covered · 2 files left out");
        assert!(app.open.unwrap().coverage.words().contains("b.rs left out: the target branch"));
    }
}

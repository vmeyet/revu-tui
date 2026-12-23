//! The read `M` makes before it refuses to merge: after my own writes on the MR landed, and a few times over while the
//! forge may still answer from before them.
use super::receiver::Receiver;
use super::{Action, App, Failure, Focus, Incoming};
use crate::forge::{Approval, ApprovalChange, MergeVerdict, Mr, MrKey, QueueMr, Readiness, Sha};
use std::time::{Duration, Instant};

/// The waits before each retry, about ten seconds in all.
const RETRY_AFTER: [Duration; 4] = [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(3), Duration::from_secs(4)];

/// How long after it took a write of mine the forge may still give the verdict from before it.
const VERDICT_LAG: Duration = Duration::from_secs(30);

/// What `M` acts on: the queue's row, or the open MR with the commit its diff shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MergeTarget {
    Row(MrKey),
    Open { key: MrKey, head: Sha },
}

impl MergeTarget {
    fn key(&self) -> &MrKey {
        match self {
            MergeTarget::Row(key) | MergeTarget::Open { key, .. } => key,
        }
    }

    /// The same open MR as `self`, with other commits.
    fn has_new_commits_in(&self, now: &MergeTarget) -> bool {
        matches!((self, now), (Self::Open { key, head }, Self::Open { key: key_now, head: head_now }) if key == key_now && head != head_now)
    }
}

const NEW_COMMITS: &str = "cannot merge: it has new commits, look at them first";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    AfterMyWrites,
    /// The read with this number is on its way; any other answer is an older one.
    Reading(u64),
    RetryAt(Instant),
}

/// The one `M` waiting for the forge's verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MergeCheck {
    target: MergeTarget,
    step: Step,
    retries: usize,
}

/// My writes on one MR that bear on merging it: how many the forge has not answered, and when it last took one that
/// should clear a refusal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MergeWrites {
    running: usize,
    threads_changed: Option<Instant>,
    approved: Option<Instant>,
    marked_ready: Option<Instant>,
}

impl MergeWrites {
    fn with_answered(self, incoming: &Incoming, now: Instant) -> Self {
        let answered = Self { running: self.running.saturating_sub(1), ..self };
        match incoming {
            Incoming::Resolved { .. } | Incoming::NoteDeleted { .. } => Self { threads_changed: Some(now), ..answered },
            Incoming::Approved { change, .. } => Self { approved: (*change == ApprovalChange::Approve).then_some(now), ..answered },
            Incoming::Published { approval: Approval::Given, .. } => Self { approved: Some(now), ..answered },
            Incoming::ReadinessSet { readiness, .. } => Self { marked_ready: (*readiness == Readiness::Ready).then_some(now), ..answered },
            _ => answered,
        }
    }

    /// One of them should clear `verdict`, so the forge may still say it from before. A draft may be turning ready
    /// while one is on its way.
    fn should_clear(&self, verdict: MergeVerdict, now: Instant) -> bool {
        let taken_at = match verdict {
            _ if may_be_about_threads(verdict) => self.threads_changed,
            MergeVerdict::NotApproved | MergeVerdict::ChangesRequested => self.approved,
            MergeVerdict::Draft if self.running > 0 => return true,
            MergeVerdict::Draft => self.marked_ready,
            _ => None,
        };
        taken_at.is_some_and(|at| now < at + VERDICT_LAG)
    }
}

/// GitHub gives unresolved threads as `Blocked`.
fn may_be_about_threads(verdict: MergeVerdict) -> bool {
    matches!(verdict, MergeVerdict::UnresolvedThreads | MergeVerdict::Blocked)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteAnswer {
    Taken,
    Refused,
}

/// The forge's answer to one of my writes that bear on merging `key`.
pub(super) struct AnsweredWrite {
    key: MrKey,
    answer: WriteAnswer,
}

impl AnsweredWrite {
    fn from_incoming(incoming: &Incoming) -> Option<Self> {
        let (key, answer) = match incoming {
            Incoming::Resolved { key, .. }
            | Incoming::Approved { key, .. }
            | Incoming::Published { key, .. }
            | Incoming::Posted { key, .. }
            | Incoming::NoteDeleted { key, .. }
            | Incoming::ReadinessSet { key, .. }
            | Incoming::Applied { key, .. } => (key, WriteAnswer::Taken),
            Incoming::Failed {
                what:
                    Failure::Resolve { key, .. }
                    | Failure::Approve { key }
                    | Failure::Publish { key }
                    | Failure::Post { key, .. }
                    | Failure::DeleteNote { key }
                    | Failure::SetReadiness { key }
                    | Failure::Apply { key },
                ..
            } => (key, WriteAnswer::Refused),
            _ => return None,
        };
        Some(Self { key: key.clone(), answer })
    }
}

/// The MR of a write `AnsweredWrite` hears back from.
fn merge_write_of(action: &Action) -> Option<&MrKey> {
    match action {
        Action::Resolve { key, .. }
        | Action::Approve { key, .. }
        | Action::Publish { key, .. }
        | Action::Post { key, .. }
        | Action::DeleteNote { key, .. }
        | Action::SetReadiness { key, .. }
        | Action::Apply { key, .. } => Some(key),
        _ => None,
    }
}

impl App {
    /// Reads the MR `M` acts on fresh, so the question rests on the forge's verdict of now. A second `M` waits for the
    /// read already on its way.
    pub(super) fn check_merge(&mut self) -> Vec<Action> {
        let Some(target) = self.merge_target() else {
            self.toast("another MR is opening: press M once it shows");
            return vec![];
        };
        self.say_checking(target.key());
        if let Some(check) = self.merge_check.as_mut().filter(|check| check.target == target && matches!(check.step, Step::Reading(_))) {
            check.retries = 0;
            return vec![];
        }
        self.read_to_merge(target, 0)
    }

    /// Reads the MR, or waits for my writes on it to land first.
    fn read_to_merge(&mut self, target: MergeTarget, retries: usize) -> Vec<Action> {
        let key = target.key().clone();
        if self.merge_writes.get(&key).is_some_and(|writes| writes.running > 0) {
            self.merge_check = Some(MergeCheck { target, step: Step::AfterMyWrites, retries });
            return vec![];
        }
        self.last_merge_read += 1;
        let read = self.last_merge_read;
        self.merge_check = Some(MergeCheck { target, step: Step::Reading(read), retries });
        vec![Action::ReadToMerge { key, read }]
    }

    /// The MR as the forge has it now: the question when it may merge, another read while the refusal may be an old
    /// one, else why not. The reader only merges the commits on screen.
    pub(super) fn mr_to_merge(&mut self, key: &MrKey, read: u64, mr: &Mr) -> Vec<Action> {
        let Some(check) = self.merge_check.take_if(|check| check.step == Step::Reading(read)) else { return vec![] };
        self.apply_mr(key, mr.clone());
        if matches!(&check.target, MergeTarget::Open { head, .. } if *head != mr.refs.head) {
            self.warn(NEW_COMMITS);
            return vec![Action::RefreshMr(key.clone())];
        }
        match RETRY_AFTER.get(check.retries) {
            Some(&wait) if self.refusal_may_be_old(key, mr) => {
                self.merge_check = Some(MergeCheck { step: Step::RetryAt(self.now + wait), retries: check.retries + 1, ..check });
            }
            _ => self.ask_to_merge(key, mr),
        }
        vec![]
    }

    pub(super) fn read_to_merge_failed(&mut self, read: u64, message: &str) {
        if self.merge_check.take_if(|check| check.step == Step::Reading(read)).is_some() {
            self.warn(format!("not merged: {message}"));
        }
    }

    pub(super) fn merge_check_tick(&mut self) -> Vec<Action> {
        let Some(check) = self.merge_check.clone() else { return vec![] };
        if self.toast.as_ref().is_none_or(|toast| !toast.fresh(self.now)) {
            self.say_checking(check.target.key());
        }
        match check.step {
            Step::RetryAt(at) if self.now >= at => self.read_to_merge(check.target, check.retries),
            _ => vec![],
        }
    }

    /// Counts the writes among `actions` until answered. A read on its way when a write leaves may answer from before
    /// it, so the check reads again after.
    pub(super) fn count_merge_writes(&mut self, actions: &[Action]) {
        for action in actions {
            let Some(key) = merge_write_of(action) else { continue };
            let writes = self.merge_writes.entry(key.clone()).or_default();
            *writes = MergeWrites { running: writes.running + 1, ..*writes };
            if let Some(check) = self.merge_check.as_mut().filter(|check| check.target.key() == key) {
                check.step = Step::AfterMyWrites;
            }
        }
    }

    /// The check ends once `M` would act on something else, a selection starts, or a program takes the terminal.
    pub(super) fn drop_merge_check_left_behind(&mut self, actions: &[Action]) {
        if self.merge_check.is_none() {
            return;
        }
        let lends_the_terminal =
            actions.iter().any(|action| matches!(action, Action::Compose { .. } | Action::View { .. } | Action::Session { .. }));
        let target = self.merge_target();
        let Some(left) = self.merge_check.take_if(|check| lends_the_terminal || Some(&check.target) != target.as_ref()) else { return };
        if target.is_some_and(|now| left.target.has_new_commits_in(&now)) {
            self.warn(NEW_COMMITS);
        }
    }

    /// Counts the answer to a write of mine, and says which one it was.
    pub(super) fn merge_write_answered(&mut self, incoming: &Incoming) -> Option<AnsweredWrite> {
        let answered = AnsweredWrite::from_incoming(incoming)?;
        let writes = self.merge_writes.entry(answered.key.clone()).or_default();
        *writes = writes.with_answered(incoming, self.now);
        Some(answered)
    }

    /// The last of my writes on the MR landed: the check waiting for it reads. One the forge refused calls the check
    /// off, and its own warning stays on screen.
    pub(super) fn resume_merge_check(&mut self, AnsweredWrite { key, answer }: AnsweredWrite) {
        let Some(check) = self.merge_check.take_if(|check| *check.target.key() == key) else { return };
        match (answer, check.step) {
            (WriteAnswer::Refused, _) => {}
            (WriteAnswer::Taken, Step::AfterMyWrites) => {
                let read = self.read_to_merge(check.target, check.retries);
                self.composed.extend(read);
            }
            (WriteAnswer::Taken, _) => self.merge_check = Some(check),
        }
    }

    /// The forge took a write of mine a moment ago that should clear `verdict`, so the forge may still say it from before.
    pub(super) fn my_write_should_clear(&self, key: &MrKey, verdict: MergeVerdict) -> bool {
        let threads_left = self.open.as_ref().is_some_and(|open| open.key == *key && open.review.unresolved() > 0);
        if threads_left && may_be_about_threads(verdict) {
            return false;
        }
        self.merge_writes.get(key).is_some_and(|writes| writes.should_clear(verdict, self.now))
    }

    fn refusal_may_be_old(&self, key: &MrKey, mr: &Mr) -> bool {
        mr.change_refusal().is_none() && (mr.merge_verdict == MergeVerdict::Checking || self.my_write_should_clear(key, mr.merge_verdict))
    }

    /// The MR `M` acts on, while nothing covers it: no box, no selection, no commit's diff, no other MR on
    /// its way.
    fn merge_target(&self) -> Option<MergeTarget> {
        if self.receiver() != Receiver::Panes {
            return None;
        }
        if self.focus == Focus::Queue {
            return self.selected_mr().map(QueueMr::key).map(MergeTarget::Row);
        }
        if self.focus == Focus::Tracks {
            return None;
        }
        let open = self.open.as_ref().filter(|open| open.select_from.is_none() && !self.reads_a_commit())?;
        let leaving = self.opening.as_ref().is_some_and(|opening| *opening != open.key);
        (!leaving).then(|| MergeTarget::Open { key: open.key.clone(), head: open.review.mr.refs.head.clone() })
    }

    fn say_checking(&mut self, key: &MrKey) {
        self.toast(format!("checking {}…", self.hosts.reference(key)));
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{MergeVerdict, Refs};
    use crate::tui::app::test_support::*;

    fn judged(merge_verdict: MergeVerdict) -> Mr {
        Mr { merge_verdict, ..approved_and_mine(mr()) }
    }

    /// My MR as the forge judged it, its only open thread under the cursor.
    fn on_its_last_thread(merge_verdict: MergeVerdict) -> App {
        let mut app = with_opened(Review::new(judged(merge_verdict), &diffs(), vec![thread_on_line_13("last", 1)], &[]));
        press(&mut app, "]n");
        app.take_actions();
        app
    }

    fn with_verdict(merge_verdict: MergeVerdict) -> App {
        with_mr(|_| judged(merge_verdict))
    }

    fn resolve(app: &mut App) -> Incoming {
        let actions = press(app, "R");
        let [Action::Resolve { key, thread, resolved: true }] = actions.as_slice() else { panic!("{actions:?}") };
        Incoming::Resolved { key: key.clone(), thread: thread.clone(), resolved: true }
    }

    fn land(app: &mut App, incoming: Incoming) -> Vec<Action> {
        app.apply(incoming);
        app.take_actions()
    }

    fn read_of(actions: &[Action]) -> Option<u64> {
        actions.iter().find_map(|action| match action {
            Action::ReadToMerge { read, .. } => Some(*read),
            _ => None,
        })
    }

    fn answer(app: &mut App, read: Option<u64>, mr: Mr) -> Vec<Action> {
        land(app, Incoming::MrToMerge { key: mr_key(), read: read.unwrap(), mr: Box::new(mr) })
    }

    fn after(app: &mut App, seconds: u64) -> Option<u64> {
        app.now += Duration::from_secs(seconds);
        read_of(&app.tick())
    }

    const THREADS_LEFT: &str = "cannot merge: its threads must be resolved first";

    #[test]
    fn m_after_a_refusal_reads_the_mr_again_and_says_so() {
        let mut app = with_verdict(MergeVerdict::PipelineNotPassed);
        assert_eq!(press(&mut app, "M"), vec![Action::ReadToMerge { key: mr_key(), read: 1 }]);
        assert_eq!(toast(&app), "checking !42…");
    }

    #[test]
    fn m_while_a_resolve_is_on_its_way_reads_only_once_it_landed() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        assert_eq!(press(&mut app, "M"), vec![]);
        assert_eq!(toast(&app), "checking !42…");
        assert!(read_of(&land(&mut app, resolved)).is_some());
    }

    #[test]
    fn the_question_opens_by_itself_once_the_forge_says_it_can_merge() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        press(&mut app, "M");
        let read = read_of(&land(&mut app, resolved));
        answer(&mut app, read, judged(MergeVerdict::Mergeable));
        assert!(render(&mut app, 150, 20).contains("merge !42 into main"));
    }

    #[test]
    fn a_verdict_from_before_my_resolve_is_read_again_and_the_good_one_asks() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        land(&mut app, resolved);
        let read = read_of(&press(&mut app, "M"));
        answer(&mut app, read, judged(MergeVerdict::UnresolvedThreads));
        assert_eq!(after(&mut app, 0), None, "not before its wait");
        let again = after(&mut app, 1);
        answer(&mut app, again, judged(MergeVerdict::Mergeable));
        assert!(app.confirm.is_some());
    }

    #[test]
    fn retries_wait_longer_each_time_then_say_the_refusal() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let mut read = read_of(&press(&mut app, "M"));
        for wait in [1, 2, 3, 4] {
            answer(&mut app, read, judged(MergeVerdict::Checking));
            assert_eq!(after(&mut app, wait - 1), None, "{wait}s not over");
            assert_eq!(toast(&app), "checking !42…");
            read = after(&mut app, 1);
        }
        answer(&mut app, read, judged(MergeVerdict::Checking));
        assert!(toast(&app).starts_with("cannot merge: the forge is still checking"));
        assert_eq!(after(&mut app, 5), None);
    }

    #[test]
    fn a_refusal_my_write_does_not_bear_on_is_told_after_one_read() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        land(&mut app, resolved);
        let read = read_of(&press(&mut app, "M"));
        answer(&mut app, read, judged(MergeVerdict::PipelineNotPassed));
        assert_eq!(toast(&app), "cannot merge: its pipeline must pass first");
    }

    #[test]
    fn unresolved_threads_are_told_after_one_read_while_another_one_is_open_on_screen() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        land(&mut app, resolved);
        let more = vec![thread_on_line_13("new", 1)];
        app.apply(Incoming::Discussions { key: mr_key(), discussions: more });
        let read = read_of(&press(&mut app, "M"));
        answer(&mut app, read, judged(MergeVerdict::UnresolvedThreads));
        assert_eq!(toast(&app), THREADS_LEFT);
    }

    #[test]
    fn a_write_older_than_the_forges_lag_earns_no_retry() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        land(&mut app, resolved);
        app.now += Duration::from_secs(30);
        let read = read_of(&press(&mut app, "M"));
        answer(&mut app, read, judged(MergeVerdict::UnresolvedThreads));
        assert_eq!(toast(&app), THREADS_LEFT);
    }

    #[test]
    fn a_write_the_forge_refused_calls_the_check_off_and_keeps_its_warning() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let Incoming::Resolved { key, thread, resolved } = resolve(&mut app) else { panic!() };
        press(&mut app, "M");
        let what = Failure::Resolve { key, thread, resolved };
        assert_eq!(read_of(&land(&mut app, Incoming::Failed { what, message: "HTTP 403".into() })), None);
        assert_eq!(toast(&app), "HTTP 403");
        assert_eq!(after(&mut app, 5), None);
    }

    #[test]
    fn a_write_sent_while_the_mr_is_read_makes_that_answer_too_old() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let before = read_of(&press(&mut app, "M"));
        let resolved = resolve(&mut app);
        answer(&mut app, before, judged(MergeVerdict::UnresolvedThreads));
        assert_eq!(toast(&app), "checking !42…");
        assert!(read_of(&land(&mut app, resolved)).is_some_and(|read| Some(read) != before));
    }

    #[test]
    fn a_draft_i_just_marked_ready_is_read_again_where_any_other_is_refused_at_once() {
        let mut app = with_verdict(MergeVerdict::Draft);
        assert_eq!(press(&mut app, "M"), vec![]);
        assert_eq!(toast(&app), "cannot merge: a draft cannot merge: mark it ready first");
        let mut app = with_mr(|_| Mr { draft: true, ..judged(MergeVerdict::Draft) });
        press(&mut app, "H");
        assert_eq!(press(&mut app, "M"), vec![], "it waits for the write");
        let landed = land(&mut app, Incoming::ReadinessSet { key: mr_key(), readiness: Readiness::Ready });
        assert!(read_of(&landed).is_some());
    }

    #[test]
    fn leaving_the_mr_drops_the_check_even_when_the_reader_comes_back() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M"));
        press(&mut app, "h");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.focus, Focus::Review);
        answer(&mut app, read, judged(MergeVerdict::Mergeable));
        assert!(app.confirm.is_none());
    }

    #[test]
    fn a_box_opened_meanwhile_drops_the_check_even_once_closed() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M"));
        press(&mut app, "?");
        app.handle_key(code(KeyCode::Esc));
        answer(&mut app, read, judged(MergeVerdict::Mergeable));
        assert!(app.confirm.is_none() && app.help.is_none());
    }

    #[test]
    fn a_second_m_while_the_mr_is_read_reads_nothing_more() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M"));
        assert_eq!(press(&mut app, "M"), vec![]);
        answer(&mut app, read, judged(MergeVerdict::Mergeable));
        assert!(app.confirm.is_some());
    }

    #[test]
    fn a_second_m_between_two_reads_reads_at_once_in_place_of_the_retry() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M"));
        answer(&mut app, read, judged(MergeVerdict::Checking));
        assert!(read_of(&press(&mut app, "M")).is_some());
        assert_eq!(after(&mut app, 1), None);
    }

    #[test]
    fn a_read_that_fails_says_so_once_and_stops() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M")).unwrap();
        land(&mut app, Incoming::Failed { what: Failure::ReadToMerge { read }, message: "timed out".into() });
        assert_eq!(toast(&app), "not merged: timed out");
        assert_eq!(after(&mut app, 10), None);
        assert!(app.live_toast().is_none());
    }

    #[test]
    fn the_mr_on_screen_takes_the_fresh_verdict() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M"));
        answer(&mut app, read, judged(MergeVerdict::Conflicts));
        assert_eq!(app.open.as_ref().unwrap().review.mr.merge_verdict, MergeVerdict::Conflicts);
    }

    fn pushed() -> Mr {
        Mr { refs: Refs { head: "dddd".into(), ..mr().refs }, ..judged(MergeVerdict::Mergeable) }
    }

    #[test]
    fn a_push_another_read_brought_on_screen_first_asks_nothing_either() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M"));
        let review = Review::new(pushed(), &diffs(), discussions(), &[]);
        land(&mut app, Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
        assert_eq!(toast(&app), "cannot merge: it has new commits, look at them first");
        answer(&mut app, read, pushed());
        assert!(app.confirm.is_none());
    }

    #[test]
    fn a_selection_started_meanwhile_drops_the_check_so_its_y_still_copies() {
        let mut app = with_verdict(MergeVerdict::Checking);
        on_line(&mut app);
        let read = read_of(&press(&mut app, "M"));
        press(&mut app, "V");
        answer(&mut app, read, judged(MergeVerdict::Mergeable));
        assert!(matches!(press(&mut app, "y").as_slice(), [Action::Copy { .. }]));
    }

    #[test]
    fn another_write_refused_keeps_the_retries_my_resolve_earned() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        land(&mut app, resolved);
        press(&mut app, "A");
        land(&mut app, Incoming::Failed { what: Failure::Approve { key: mr_key() }, message: "HTTP 403".into() });
        let read = read_of(&press(&mut app, "M"));
        answer(&mut app, read, judged(MergeVerdict::UnresolvedThreads));
        assert!(after(&mut app, 1).is_some());
    }

    #[test]
    fn a_resolve_slow_to_land_still_earns_the_retries() {
        let mut app = on_its_last_thread(MergeVerdict::UnresolvedThreads);
        let resolved = resolve(&mut app);
        press(&mut app, "M");
        app.now += Duration::from_secs(40);
        let read = read_of(&land(&mut app, resolved));
        answer(&mut app, read, judged(MergeVerdict::UnresolvedThreads));
        assert!(after(&mut app, 1).is_some());
    }

    #[test]
    fn m_while_another_mr_opens_says_so() {
        let mut app = with_verdict(MergeVerdict::Checking);
        app.opening = Some(MrKey::new("acme/widgets", 43));
        assert_eq!(press(&mut app, "M"), vec![]);
        assert_eq!(toast(&app), "another MR is opening: press M once it shows");
    }

    #[test]
    fn commits_pushed_meanwhile_are_shown_before_any_question() {
        let mut app = with_verdict(MergeVerdict::Checking);
        let read = read_of(&press(&mut app, "M"));
        assert_eq!(answer(&mut app, read, pushed()), vec![Action::RefreshMr(mr_key())]);
        assert!(app.confirm.is_none());
        assert_eq!(toast(&app), "cannot merge: it has new commits, look at them first");
    }
}

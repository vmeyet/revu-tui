//! Who moves an open MR next, and the fact that says so. A rule reads only what the queue row holds.
use super::{Reader, StepId};
use crate::forge::{LeftPrecision, Me, MergeVerdict, MrKey, PipelineStatus, QueueMr, ReviewState, ReviewerState, rules::Reason};
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Turn {
    #[serde(flatten)]
    pub(crate) who: Who,
    /// The fact that decided, in words.
    pub(crate) why: String,
    /// The MR to move; `None` where only the name of its branch puts an agent on the step.
    pub(crate) mr: Option<MrKey>,
    /// When that MR last changed, or its agent did; `None` when the agent does not say.
    pub(crate) since: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "who", rename_all = "snake_case")]
pub(crate) enum Who {
    Me {
        #[serde(rename = "act")]
        next_move: Move,
    },
    People {
        usernames: Vec<String>,
    },
    Pipeline,
    /// The coding agent at work on the step.
    Agent,
    /// A step below must merge first.
    Step {
        id: StepId,
    },
    /// Nobody revu can name.
    Nobody,
}

impl Who {
    /// `omar, lea`, or what I do when the move is mine.
    pub(crate) fn words(&self) -> String {
        match self {
            Who::Me { next_move } => next_move.words().to_owned(),
            Who::People { usernames } => usernames.join(", "),
            Who::Pipeline => "pipeline".to_owned(),
            Who::Agent => "its agent".to_owned(),
            Who::Step { id } => id.to_string(),
            Who::Nobody => "nobody".to_owned(),
        }
    }
}

/// What I do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Move {
    /// The agent on the step asks me something.
    AnswerAgent,
    Merge,
    Review,
    FixPipeline,
    /// The MR of the branch it targets merged, so merging it reaches no branch in use, unless that one lives on.
    CheckTarget,
    FixConflicts,
    Rebase,
    AnswerChanges,
    AnswerThreads,
    GetReview,
    /// An agent ended its turn, and I did not open the MR since.
    ReadAgent,
    MarkReady,
    /// The forge gave no verdict, and the row shows nothing against it.
    TryMerging,
}

impl Move {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Move::AnswerAgent => "answer agent",
            Move::Merge => "merge",
            Move::Review => "review",
            Move::FixPipeline => "fix pipeline",
            Move::CheckTarget => "check its target",
            Move::FixConflicts => "fix conflicts",
            Move::Rebase => "rebase",
            Move::AnswerChanges => "answer changes",
            Move::AnswerThreads => "answer threads",
            Move::GetReview => "get a review",
            Move::ReadAgent => "read agent",
            Move::MarkReady => "mark ready",
            Move::TryMerging => "try merging",
        }
    }

    /// The most pressing first; the fixes of one MR press the same.
    pub(super) fn rank(self) -> u8 {
        match self {
            Move::AnswerAgent => 0,
            Move::Merge => 1,
            Move::Review => 2,
            Move::FixPipeline
            | Move::CheckTarget
            | Move::FixConflicts
            | Move::Rebase
            | Move::AnswerChanges
            | Move::AnswerThreads
            | Move::GetReview => 3,
            Move::ReadAgent => 4,
            Move::MarkReady => 5,
            Move::TryMerging => 6,
        }
    }

    /// What an agent at work on my MR may do for me; merging, reviewing and answering it are mine alone.
    pub(super) fn can_be_done_by_an_agent(self) -> bool {
        match self {
            Move::AnswerAgent | Move::ReadAgent | Move::Merge | Move::Review => false,
            Move::FixPipeline
            | Move::CheckTarget
            | Move::FixConflicts
            | Move::Rebase
            | Move::AnswerChanges
            | Move::AnswerThreads
            | Move::GetReview
            | Move::MarkReady
            | Move::TryMerging => true,
        }
    }

    /// It concerns the agent of the step rather than its MR.
    fn is_about_an_agent(self) -> bool {
        matches!(self, Move::AnswerAgent | Move::ReadAgent)
    }
}

impl Turn {
    /// Who moves `mr` next; `below` is the open step it builds on.
    pub(super) fn next(mr: &QueueMr, reader: &Reader<'_>, below: Option<&StepId>) -> Self {
        let me = reader.me.on_row(mr);
        let (who, why) = if me.is(&mr.author) { next_on_my_mr(mr, me, reader, below) } else { next_on_their_mr(mr, me, reader) };
        Self { who, why, mr: Some(mr.key()), since: Some(mr.updated_at) }
    }

    pub(crate) fn my_move(&self) -> Option<Move> {
        if let Who::Me { next_move } = self.who { Some(next_move) } else { None }
    }

    /// The MR I move next, where the move is not about its agent: that one never stands for the MR on another step.
    pub(super) fn mr_on_me(&self) -> Option<&MrKey> {
        self.mr.as_ref().filter(|_| self.my_move().is_some_and(|my_move| !my_move.is_about_an_agent()))
    }

    /// The MR whose agent waits on me.
    pub(super) fn mr_of_an_agent_on_me(&self) -> Option<&MrKey> {
        self.mr.as_ref().filter(|_| self.my_move().is_some_and(Move::is_about_an_agent))
    }

    /// The most pressing of my moves first.
    pub(super) fn rank(&self) -> u8 {
        self.my_move().map_or(0, Move::rank)
    }
}

type WhoAndWhy = (Who, String);

fn my_move(next_move: Move, why: impl Into<String>) -> WhoAndWhy {
    (Who::Me { next_move }, why.into())
}

/// The first rule that applies. While a step below is open, merging, rebasing and fixing conflicts wait for it; once the MR of the
/// target merged, they give way to another target.
fn next_on_my_mr(mr: &QueueMr, me: &Me, reader: &Reader<'_>, below: Option<&StepId>) -> WhoAndWhy {
    let once_below_merged = |next_move: Move, why: &str| match (below, merged_target(mr, reader)) {
        (Some(id), _) => (Who::Step { id: id.clone() }, format!("{why}, after {id}")),
        (None, Some(merged)) => my_move(Move::CheckTarget, merged),
        (None, None) => my_move(next_move, why),
    };
    let verdict = mr.merge_verdict;
    let running = verdict == MergeVerdict::PipelineRunning || mr.pipeline.is_some_and(PipelineStatus::is_running);
    match () {
        () if mr.pipeline == Some(PipelineStatus::Failed) => my_move(Move::FixPipeline, "its pipeline failed"),
        () if mr.conflicts || verdict == MergeVerdict::Conflicts => once_below_merged(Move::FixConflicts, "it has conflicts"),
        () if changes_requested(mr) => my_move(Move::AnswerChanges, "a reviewer requested changes"),
        () if mr.unresolved > 0 => my_move(Move::AnswerThreads, threads(mr.unresolved)),
        () if verdict == MergeVerdict::UnresolvedThreads => my_move(Move::AnswerThreads, "its threads must be resolved first"),
        () if mr.draft || verdict == MergeVerdict::Draft => my_move(Move::MarkReady, "it is a draft"),
        () if lacks_approval(mr, me) => waits_on_reviewers(mr, me)
            .unwrap_or_else(|| my_move(Move::GetReview, "it needs an approval and revu sees no reviewer left to give one")),
        () if verdict == MergeVerdict::Behind => once_below_merged(Move::Rebase, "it is behind its target branch"),
        () if running => (Who::Pipeline, "its pipeline is still running".to_owned()),
        () if verdict == MergeVerdict::Mergeable => once_below_merged(Move::Merge, "it can merge"),
        () if verdict == MergeVerdict::PipelineNotPassed => my_move(Move::FixPipeline, "its pipeline must pass first"),
        () if verdict == MergeVerdict::Unknown => {
            once_below_merged(Move::TryMerging, "nothing is left to fix, but the forge did not say whether it can merge")
        }
        () => (Who::Nobody, verdict.refusal(0, LeftPrecision::AtLeast).unwrap_or_default()),
    }
}

fn next_on_their_mr(mr: &QueueMr, me: &Me, reader: &Reader<'_>) -> WhoAndWhy {
    let author = |why: &str| (Who::People { usernames: vec![mr.author.clone()] }, why.to_owned());
    let set_aside = mr.reason.as_ref().filter(|reason| reason.moves_out()).map(ToString::to_string);
    let i_only_commented = mr.my_state(me) == Some(ReviewState::Reviewed);
    let is_awaited = unanswered_reviewers(mr, me).next().is_some();
    if let Some(reason @ Reason::NotReadyWord { .. }) = &mr.reason {
        return author(&reason.to_string());
    }
    match () {
        () if waits_for_my_review(mr, me, reader) => my_move(Move::Review, format!("{} waits for your review", mr.author)),
        () if mr.draft => author("it is a draft"),
        () if mr.pipeline == Some(PipelineStatus::Failed) => author("its pipeline failed"),
        () if mr.conflicts => author(&merged_target(mr, reader).unwrap_or_else(|| "it has conflicts".to_owned())),
        () if changes_requested(mr) => author("a reviewer requested changes"),
        () if mr.unresolved > 0 => author(&threads(mr.unresolved)),
        () if set_aside.is_some() => author(&set_aside.unwrap_or_default()),
        () if lacks_approval(mr, me) && i_only_commented && !is_awaited => author("it needs an approval, and you commented on it"),
        () if lacks_approval(mr, me) => waits_on_reviewers(mr, me)
            .unwrap_or_else(|| (Who::Nobody, "it needs an approval and revu sees no reviewer left to give one".to_owned())),
        () if mr.approved_by.is_empty() && mr.reviewers.is_empty() => author("nobody was asked to review it"),
        () => author(&merged_target(mr, reader).unwrap_or_else(|| "its review is done".to_owned())),
    }
}

/// Why `mr` needs another target, when the MR of the branch it targets merged.
fn merged_target(mr: &QueueMr, reader: &Reader<'_>) -> Option<String> {
    reader.branches.has_merged_target(mr).then(|| format!("its target merged already: {}", mr.target_branch))
}

/// In TO REVIEW, or in READY and asked of nobody else, until I answer; asked again, it waits again whatever I answered before.
fn waits_for_my_review(mr: &QueueMr, me: &Me, reader: &Reader<'_>) -> bool {
    let my_state = mr.my_state(me);
    let is_unanswered = my_state.map_or_else(|| !mr.approved_by_me(me), is_unanswered);
    let is_for_me = my_state.is_some() || !other_reviewers(mr, me).any(|reviewer| !reviewer.is_bot);
    let is_mine = reader.asks_me.contains(&mr.key()) || (reader.ready.contains(&mr.key()) && is_for_me);
    is_unanswered && is_mine
}

fn is_unanswered(state: ReviewState) -> bool {
    match state {
        ReviewState::Unreviewed | ReviewState::ReviewStarted | ReviewState::Unapproved => true,
        ReviewState::Approved | ReviewState::Reviewed | ReviewState::RequestedChanges => false,
    }
}

/// The forge keeps its verdict until the reviewer looks again: once they are asked to, the move is theirs.
fn changes_requested(mr: &QueueMr) -> bool {
    let asked_again = mr.reviewers.iter().any(|r| is_unanswered(r.state));
    let requested = mr.reviewers.iter().any(|r| r.state == ReviewState::RequestedChanges);
    requested || (mr.merge_verdict == MergeVerdict::ChangesRequested && !asked_again)
}

/// The forge asks for one more, or somebody was asked and nobody approved yet, even where the forge would merge without.
fn lacks_approval(mr: &QueueMr, me: &Me) -> bool {
    let needed = matches!(mr.merge_verdict, MergeVerdict::NotApproved | MergeVerdict::ChangesRequested);
    let is_awaited = unanswered_reviewers(mr, me).next().is_some();
    needed || mr.approvals_left.is_some_and(|left| left > 0) || (mr.approved_by.is_empty() && is_awaited)
}

/// The reviewers who can still approve: the ones who did not answer, else the ones who only commented; `None` when there
/// is nobody.
fn waits_on_reviewers(mr: &QueueMr, me: &Me) -> Option<WhoAndWhy> {
    let unanswered: Vec<String> = unanswered_reviewers(mr, me).map(|r| r.username.clone()).collect();
    let commented = || other_reviewers(mr, me).filter(|r| r.state == ReviewState::Reviewed).map(|r| r.username.clone()).collect();
    let usernames = if unanswered.is_empty() { commented() } else { unanswered };
    (!usernames.is_empty()).then(|| (Who::People { usernames }, "it needs an approval".to_owned()))
}

fn unanswered_reviewers<'a>(mr: &'a QueueMr, me: &'a Me) -> impl Iterator<Item = &'a ReviewerState> {
    other_reviewers(mr, me).filter(|r| is_unanswered(r.state))
}

/// GitHub lists an author who answered a thread as a reviewer.
fn other_reviewers<'a>(mr: &'a QueueMr, me: &'a Me) -> impl Iterator<Item = &'a ReviewerState> {
    mr.reviewers.iter().filter(|r| !me.is(&r.username) && r.username != mr.author)
}

fn threads(unresolved: u32) -> String {
    format!("{unresolved} open thread{}", if unresolved == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::super::fixture::mr;
    use super::*;
    use crate::forge::Identities;
    use crate::forge::rules::Place;
    use crate::track::record::{Branches, History};
    use std::collections::HashSet;

    fn my_mr() -> QueueMr {
        mr(42, "nina", "pdf-2", "pdf-1")
    }

    fn omars() -> QueueMr {
        mr(42, "omar", "pdf-2", "pdf-1")
    }

    fn asked(username: &str, state: ReviewState) -> Vec<ReviewerState> {
        vec![ReviewerState { username: username.into(), state, is_bot: false }]
    }

    fn turn(mr: &QueueMr, asks_me: &[MrKey], below: Option<&StepId>) -> (Who, String) {
        turn_in(mr, asks_me, &[], below)
    }

    fn turn_in(mr: &QueueMr, asks_me: &[MrKey], ready: &[MrKey], below: Option<&StepId>) -> (Who, String) {
        let me = Identities::from("nina");
        let history = History::default();
        let [asks_me, ready] = [asks_me, ready].map(|keys| keys.iter().cloned().collect::<HashSet<_>>());
        let branches = Branches::new(&[], &history);
        let reader = Reader { me: &me, asks_me, ready, knows_open: true, branches, last_read: &std::collections::HashMap::new() };
        let turn = Turn::next(mr, &reader, below);
        (turn.who, turn.why)
    }

    fn my_next_move(mr: &QueueMr) -> Option<Move> {
        if let (Who::Me { next_move }, _) = turn(mr, &[], None) { Some(next_move) } else { None }
    }

    fn people(usernames: &[&str]) -> Who {
        Who::People { usernames: usernames.iter().map(|&name| name.to_owned()).collect() }
    }

    #[test]
    fn my_mr_waits_on_me_for_what_only_its_author_does() {
        let cases = [
            (QueueMr { merge_verdict: MergeVerdict::Mergeable, ..my_mr() }, Move::Merge),
            (QueueMr { pipeline: Some(PipelineStatus::Failed), ..my_mr() }, Move::FixPipeline),
            (QueueMr { merge_verdict: MergeVerdict::PipelineNotPassed, ..my_mr() }, Move::FixPipeline),
            (QueueMr { conflicts: true, ..my_mr() }, Move::FixConflicts),
            (QueueMr { merge_verdict: MergeVerdict::Behind, ..my_mr() }, Move::Rebase),
            (QueueMr { reviewers: asked("omar", ReviewState::RequestedChanges), ..my_mr() }, Move::AnswerChanges),
            (QueueMr { unresolved: 2, ..my_mr() }, Move::AnswerThreads),
            (QueueMr { merge_verdict: MergeVerdict::UnresolvedThreads, ..my_mr() }, Move::AnswerThreads),
            (QueueMr { approvals_left: Some(1), ..my_mr() }, Move::GetReview),
            (QueueMr { merge_verdict: MergeVerdict::NotApproved, ..my_mr() }, Move::GetReview),
            (QueueMr { draft: true, ..my_mr() }, Move::MarkReady),
            (QueueMr { merge_verdict: MergeVerdict::Draft, ..my_mr() }, Move::MarkReady),
        ];
        for (mr, expected) in cases {
            assert_eq!(my_next_move(&mr), Some(expected), "{mr:?}");
        }
    }

    #[test]
    fn what_the_forge_says_only_i_can_clear_comes_before_an_approval_it_lacks() {
        let waiting = QueueMr { approvals_left: Some(1), reviewers: asked("omar", ReviewState::Unreviewed), ..my_mr() };
        let refused = |merge_verdict| my_next_move(&QueueMr { merge_verdict, ..waiting.clone() });
        assert_eq!(refused(MergeVerdict::UnresolvedThreads), Some(Move::AnswerThreads));
        assert_eq!(refused(MergeVerdict::Draft), Some(Move::MarkReady));
    }

    #[test]
    fn a_broken_draft_is_fixed_before_it_is_marked_ready() {
        assert_eq!(my_next_move(&QueueMr { draft: true, pipeline: Some(PipelineStatus::Failed), ..my_mr() }), Some(Move::FixPipeline));
    }

    #[test]
    fn merging_and_rebasing_wait_for_the_step_below() {
        let below = StepId("!41".into());
        let after = |mr: QueueMr| turn(&mr, &[], Some(&below));
        let expected = |why: &str| (Who::Step { id: below.clone() }, why.to_owned());
        assert_eq!(after(QueueMr { merge_verdict: MergeVerdict::Mergeable, ..my_mr() }), expected("it can merge, after !41"));
        assert_eq!(after(QueueMr { conflicts: true, ..my_mr() }), expected("it has conflicts, after !41"));
    }

    #[test]
    fn my_mr_waits_on_the_reviewers_who_did_not_approve() {
        let reviewers = [asked("omar", ReviewState::Unreviewed), asked("lea", ReviewState::Approved)].concat();
        let waiting = QueueMr { reviewers, pipeline: Some(PipelineStatus::Running), ..my_mr() };
        assert_eq!(turn(&waiting, &[], None), (people(&["omar"]), "it needs an approval".to_owned()));
    }

    #[test]
    fn my_mr_the_forge_gave_no_verdict_on_waits_on_me_and_does_not_say_it_can_merge() {
        let silent = QueueMr { merge_verdict: MergeVerdict::Unknown, ..my_mr() };
        let why = "nothing is left to fix, but the forge did not say whether it can merge";
        assert_eq!(turn(&silent, &[], None), (Who::Me { next_move: Move::TryMerging }, why.to_owned()));
        let broken = QueueMr { pipeline: Some(PipelineStatus::Failed), ..silent };
        assert_eq!(my_next_move(&broken), Some(Move::FixPipeline), "what the row knows comes first");
    }

    #[test]
    fn someone_elses_mr_the_queue_set_aside_says_why() {
        let stale = QueueMr { reviewers: asked("nina", ReviewState::Unreviewed), reason: Some(Reason::Stale { days: 40 }), ..omars() };
        assert_eq!(turn(&stale, &[], None), (people(&["omar"]), "stale 40d".to_owned()));
        assert_eq!(turn(&stale, &[stale.key()], None).0, Who::Me { next_move: Move::Review }, "once I am asked it still waits for me");
    }

    #[test]
    fn an_mr_i_only_commented_on_waits_on_its_author_while_it_lacks_an_approval() {
        let commented = QueueMr { approvals_left: Some(1), reviewers: asked("nina", ReviewState::Reviewed), ..omars() };
        let expected = (people(&["omar"]), "it needs an approval, and you commented on it".to_owned());
        assert_eq!(turn(&commented, &[commented.key()], None), expected);
    }

    #[test]
    fn an_mr_i_only_commented_on_waits_on_the_reviewers_who_did_not_answer() {
        let reviewers = [asked("nina", ReviewState::Reviewed), asked("lea", ReviewState::Unreviewed)].concat();
        let commented = QueueMr { approvals_left: Some(1), reviewers, ..omars() };
        assert_eq!(turn(&commented, &[commented.key()], None), (people(&["lea"]), "it needs an approval".to_owned()));
    }

    #[test]
    fn an_mr_every_reviewer_only_commented_on_waits_on_its_author() {
        let reviewers = [asked("nina", ReviewState::Reviewed), asked("lea", ReviewState::Reviewed)].concat();
        let commented = QueueMr { approvals_left: Some(1), reviewers, ..omars() };
        assert_eq!(turn(&commented, &[], None).0, people(&["omar"]));
    }

    #[test]
    fn my_approved_mr_waits_on_its_pipeline() {
        let approved = QueueMr { approved: true, pipeline: Some(PipelineStatus::Running), ..my_mr() };
        assert_eq!(turn(&approved, &[], None).0, Who::Pipeline);
    }

    #[test]
    fn my_mr_the_forge_refuses_says_why() {
        let refused = QueueMr { merge_verdict: MergeVerdict::NotAllowed, ..my_mr() };
        assert_eq!(turn(&refused, &[], None), (Who::Nobody, "you are not allowed to merge into this branch".to_owned()));
    }

    #[test]
    fn an_mr_the_queue_wants_reviewed_waits_on_me_until_i_answered() {
        let on_me = |mr: &QueueMr| matches!(turn(mr, &[mr.key()], None).0, Who::Me { next_move: Move::Review });
        assert!(on_me(&omars()));
        assert!(!on_me(&QueueMr { approved_by: vec!["nina".into()], ..omars() }));
        assert!(!on_me(&QueueMr { reviewers: asked("nina", ReviewState::RequestedChanges), ..omars() }));
    }

    #[test]
    fn an_mr_only_in_ready_is_mine_until_another_person_is_its_reviewer() {
        let bot = ReviewerState { is_bot: true, ..asked("lint-bot", ReviewState::Unreviewed).remove(0) };
        let person = |state| asked("lea", state).remove(0);
        let waits_on = |reviewers: Vec<ReviewerState>| {
            let mr = QueueMr { reviewers, ..omars() };
            turn_in(&mr, &[], &[mr.key()], None).0
        };
        let review = Who::Me { next_move: Move::Review };
        for mine in [vec![], vec![bot.clone()], asked("omar", ReviewState::Reviewed), asked("nina", ReviewState::Unreviewed)] {
            assert_eq!(waits_on(mine.clone()), review, "{mine:?}");
        }
        assert_eq!(waits_on(vec![person(ReviewState::Unreviewed), bot]), people(&["lea", "lint-bot"]));
        assert_eq!(waits_on(vec![person(ReviewState::RequestedChanges)]), people(&["omar"]));
        let both = QueueMr { reviewers: vec![person(ReviewState::Unreviewed)], ..omars() };
        assert_eq!(turn_in(&both, &[both.key()], &[both.key()], None).0, review, "somebody asked me, or my team");
    }

    #[test]
    fn someone_elses_mr_waits_on_its_author_while_it_is_not_ready() {
        let cases = [
            QueueMr { draft: true, ..omars() },
            QueueMr { pipeline: Some(PipelineStatus::Failed), ..omars() },
            QueueMr { conflicts: true, ..omars() },
            QueueMr { unresolved: 1, ..omars() },
            QueueMr { reviewers: asked("lea", ReviewState::RequestedChanges), ..omars() },
            QueueMr { approved: true, ..omars() },
        ];
        for mr in cases {
            assert_eq!(turn(&mr, &[], None).0, people(&["omar"]), "{mr:?}");
        }
    }

    #[test]
    fn someone_elses_ready_mr_waits_on_its_other_reviewers() {
        let waiting = QueueMr { reviewers: asked("lea", ReviewState::Unreviewed), ..omars() };
        assert_eq!(turn(&waiting, &[], None).0, people(&["lea"]));
    }

    #[test]
    fn a_review_asked_again_after_an_approval_waits_on_who_was_asked() {
        let again =
            |mr: QueueMr, who: &str| QueueMr { approved_by: vec![who.into()], reviewers: asked(who, ReviewState::Unreviewed), ..mr };
        let theirs = again(omars(), "nina");
        assert_eq!(turn(&theirs, &[theirs.key()], None).0, Who::Me { next_move: Move::Review });
        let mine = QueueMr { approvals_left: Some(1), ..again(my_mr(), "omar") };
        assert_eq!(turn(&mine, &[], None).0, people(&["omar"]));
    }

    #[test]
    fn my_mergeable_mr_waits_for_the_first_answer_of_who_was_asked() {
        let unread = QueueMr { merge_verdict: MergeVerdict::Mergeable, reviewers: asked("omar", ReviewState::Unreviewed), ..my_mr() };
        assert_eq!(turn(&unread, &[], Some(&StepId("!41".into()))).0, people(&["omar"]));
        let commented = QueueMr { reviewers: asked("omar", ReviewState::Reviewed), ..unread };
        assert_eq!(my_next_move(&commented), Some(Move::Merge));
    }

    #[test]
    fn my_mergeable_mr_waits_for_its_running_pipeline() {
        let running = QueueMr { merge_verdict: MergeVerdict::Mergeable, pipeline: Some(PipelineStatus::Running), ..my_mr() };
        assert_eq!(turn(&running, &[], None).0, Who::Pipeline);
    }

    #[test]
    fn requested_changes_wait_on_the_reviewer_once_asked_again() {
        let refused = QueueMr { merge_verdict: MergeVerdict::ChangesRequested, ..my_mr() };
        assert_eq!(my_next_move(&refused), Some(Move::AnswerChanges));
        let asked_again = QueueMr { reviewers: asked("omar", ReviewState::Unreviewed), ..refused };
        assert_eq!(turn(&asked_again, &[], None).0, people(&["omar"]));
    }

    #[test]
    fn an_author_who_answered_a_thread_is_not_their_own_reviewer() {
        let mr = QueueMr { approvals_left: Some(1), reviewers: asked("omar", ReviewState::Reviewed), ..omars() };
        assert_eq!(turn(&mr, &[], None).0, Who::Nobody);
    }

    #[test]
    fn someone_elses_mr_says_when_it_is_not_ready_or_nobody_was_asked() {
        let reason = Some(Reason::NotReadyWord { word: "wip".into(), place: Place::Title });
        assert_eq!(turn(&QueueMr { reason, ..omars() }, &[], None), (people(&["omar"]), "\"wip\" in title".to_owned()));
        assert_eq!(turn(&omars(), &[], None), (people(&["omar"]), "nobody was asked to review it".to_owned()));
    }
}

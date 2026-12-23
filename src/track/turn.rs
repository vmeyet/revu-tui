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
    /// The MR to move.
    pub(crate) mr: MrKey,
    /// When that MR last changed.
    pub(crate) since: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "who", rename_all = "snake_case")]
pub(crate) enum Who {
    Me {
        act: Move,
    },
    People {
        usernames: Vec<String>,
    },
    Pipeline,
    /// A step below must merge first.
    Step {
        id: StepId,
    },
    /// Nobody revu can name.
    Nobody,
}

/// What I do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Move {
    Merge,
    Review,
    FixPipeline,
    FixConflicts,
    Rebase,
    AnswerChanges,
    AnswerThreads,
    MarkReady,
}

impl Move {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Move::Merge => "merge",
            Move::Review => "review",
            Move::FixPipeline => "fix pipeline",
            Move::FixConflicts => "fix conflicts",
            Move::Rebase => "rebase",
            Move::AnswerChanges => "answer changes",
            Move::AnswerThreads => "answer threads",
            Move::MarkReady => "mark ready",
        }
    }

    /// The most pressing first; the fixes of one MR press the same.
    pub(super) fn rank(self) -> u8 {
        match self {
            Move::Merge => 0,
            Move::Review => 1,
            Move::FixPipeline | Move::FixConflicts | Move::Rebase | Move::AnswerChanges | Move::AnswerThreads => 2,
            Move::MarkReady => 3,
        }
    }
}

impl Turn {
    /// Who moves `mr` next; `below` is the open step it builds on.
    pub(super) fn next(mr: &QueueMr, reader: &Reader<'_>, below: Option<&StepId>) -> Self {
        let me = reader.me.on_row(mr);
        let (who, why) = if me.is(&mr.author) { next_on_my_mr(mr, me, below) } else { next_on_their_mr(mr, me, reader) };
        Self { who, why, mr: mr.key(), since: mr.updated_at }
    }

    pub(super) fn is_mine(&self) -> bool {
        matches!(self.who, Who::Me { .. })
    }

    /// The most pressing of my moves first.
    pub(super) fn rank(&self) -> u8 {
        if let Who::Me { act } = self.who { act.rank() } else { 0 }
    }
}

type WhoAndWhy = (Who, String);

fn my_move(act: Move, why: impl Into<String>) -> WhoAndWhy {
    (Who::Me { act }, why.into())
}

/// The first rule that applies. While a step below is open, merging, rebasing and fixing conflicts wait for it.
fn next_on_my_mr(mr: &QueueMr, me: &Me, below: Option<&StepId>) -> WhoAndWhy {
    let once_below_merged = |act: Move, why: &str| match below {
        Some(id) => (Who::Step { id: id.clone() }, format!("{why}, after {id}")),
        None => my_move(act, why),
    };
    let verdict = mr.merge_verdict;
    let running = verdict == MergeVerdict::PipelineRunning || mr.pipeline.is_some_and(PipelineStatus::is_running);
    match () {
        () if mr.pipeline == Some(PipelineStatus::Failed) => my_move(Move::FixPipeline, "its pipeline failed"),
        () if mr.conflicts || verdict == MergeVerdict::Conflicts => once_below_merged(Move::FixConflicts, "it has conflicts"),
        () if changes_requested(mr) => my_move(Move::AnswerChanges, "a reviewer requested changes"),
        () if mr.unresolved > 0 => my_move(Move::AnswerThreads, threads(mr.unresolved)),
        () if mr.draft => my_move(Move::MarkReady, "it is a draft"),
        () if lacks_approval(mr, me) => waits_on_reviewers(mr, me),
        () if verdict == MergeVerdict::Behind => once_below_merged(Move::Rebase, "it is behind its target branch"),
        () if running => (Who::Pipeline, "its pipeline is still running".to_owned()),
        () if verdict == MergeVerdict::Mergeable => once_below_merged(Move::Merge, "it can merge"),
        () if verdict == MergeVerdict::PipelineNotPassed => my_move(Move::FixPipeline, "its pipeline must pass first"),
        () => (Who::Nobody, verdict.refusal(0, LeftPrecision::AtLeast).unwrap_or_default()),
    }
}

fn next_on_their_mr(mr: &QueueMr, me: &Me, reader: &Reader<'_>) -> WhoAndWhy {
    let author = |why: &str| (Who::People { usernames: vec![mr.author.clone()] }, why.to_owned());
    if let Some(reason @ Reason::NotReadyWord { .. }) = &mr.reason {
        return author(&reason.to_string());
    }
    match () {
        () if waits_for_my_review(mr, me, reader) => my_move(Move::Review, format!("{} waits for your review", mr.author)),
        () if mr.draft => author("it is a draft"),
        () if mr.pipeline == Some(PipelineStatus::Failed) => author("its pipeline failed"),
        () if mr.conflicts => author("it has conflicts"),
        () if changes_requested(mr) => author("a reviewer requested changes"),
        () if mr.unresolved > 0 => author(&threads(mr.unresolved)),
        () if lacks_approval(mr, me) => waits_on_reviewers(mr, me),
        () if mr.approved_by.is_empty() && mr.reviewers.is_empty() => author("nobody was asked to review it"),
        () => author("its review is done"),
    }
}

/// In READY or TO REVIEW, until I answer; asked again, it waits again whatever I answered before.
fn waits_for_my_review(mr: &QueueMr, me: &Me, reader: &Reader<'_>) -> bool {
    let unanswered = mr.my_state(me).map_or_else(|| !mr.approved_by_me(me), is_unanswered);
    unanswered && reader.to_review.contains(&mr.key())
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
    let unanswered = other_reviewers(mr, me).any(|r| is_unanswered(r.state));
    needed || mr.approvals_left.is_some_and(|left| left > 0) || (mr.approved_by.is_empty() && unanswered)
}

/// The reviewers who can still approve: the ones who did not answer, else the ones who only commented.
fn waits_on_reviewers(mr: &QueueMr, me: &Me) -> WhoAndWhy {
    let named = |wanted: fn(ReviewState) -> bool| -> Vec<String> {
        other_reviewers(mr, me).filter(|r| wanted(r.state)).map(|r| r.username.clone()).collect()
    };
    let usernames = Some(named(is_unanswered)).filter(|names| !names.is_empty()).unwrap_or_else(|| named(|s| s == ReviewState::Reviewed));
    if usernames.is_empty() {
        return (Who::Nobody, "it needs an approval and revu sees no reviewer left to give one".to_owned());
    }
    (Who::People { usernames }, "it needs an approval".to_owned())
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
        vec![ReviewerState { username: username.into(), state }]
    }

    fn turn(mr: &QueueMr, to_review: &[MrKey], below: Option<&StepId>) -> (Who, String) {
        let me = Identities::from("nina");
        let history = History::default();
        let to_review = to_review.iter().cloned().collect::<HashSet<_>>();
        let reader = Reader { me: &me, to_review, knows_open: true, branches: Branches::new(&[], &history) };
        let turn = Turn::next(mr, &reader, below);
        (turn.who, turn.why)
    }

    fn act(mr: &QueueMr) -> Option<Move> {
        if let (Who::Me { act }, _) = turn(mr, &[], None) { Some(act) } else { None }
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
            (QueueMr { draft: true, ..my_mr() }, Move::MarkReady),
        ];
        for (mr, expected) in cases {
            assert_eq!(act(&mr), Some(expected), "{mr:?}");
        }
    }

    #[test]
    fn a_broken_draft_is_fixed_before_it_is_marked_ready() {
        assert_eq!(act(&QueueMr { draft: true, pipeline: Some(PipelineStatus::Failed), ..my_mr() }), Some(Move::FixPipeline));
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
    fn my_mr_with_nobody_to_approve_it_waits_on_nobody() {
        let expected = (Who::Nobody, "it needs an approval and revu sees no reviewer left to give one".to_owned());
        assert_eq!(turn(&QueueMr { approvals_left: Some(1), ..my_mr() }, &[], None), expected);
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
        let on_me = |mr: &QueueMr| matches!(turn(mr, &[mr.key()], None).0, Who::Me { act: Move::Review });
        assert!(on_me(&omars()));
        assert!(!on_me(&QueueMr { approved_by: vec!["nina".into()], ..omars() }));
        assert!(!on_me(&QueueMr { reviewers: asked("nina", ReviewState::RequestedChanges), ..omars() }));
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
        assert_eq!(turn(&theirs, &[theirs.key()], None).0, Who::Me { act: Move::Review });
        let mine = QueueMr { approvals_left: Some(1), ..again(my_mr(), "omar") };
        assert_eq!(turn(&mine, &[], None).0, people(&["omar"]));
    }

    #[test]
    fn my_mergeable_mr_waits_for_the_first_answer_of_who_was_asked() {
        let unread = QueueMr { merge_verdict: MergeVerdict::Mergeable, reviewers: asked("omar", ReviewState::Unreviewed), ..my_mr() };
        assert_eq!(turn(&unread, &[], Some(&StepId("!41".into()))).0, people(&["omar"]));
        let commented = QueueMr { reviewers: asked("omar", ReviewState::Reviewed), ..unread };
        assert_eq!(act(&commented), Some(Move::Merge));
    }

    #[test]
    fn my_mergeable_mr_waits_for_its_running_pipeline() {
        let running = QueueMr { merge_verdict: MergeVerdict::Mergeable, pipeline: Some(PipelineStatus::Running), ..my_mr() };
        assert_eq!(turn(&running, &[], None).0, Who::Pipeline);
    }

    #[test]
    fn requested_changes_wait_on_the_reviewer_once_asked_again() {
        let refused = QueueMr { merge_verdict: MergeVerdict::ChangesRequested, ..my_mr() };
        assert_eq!(act(&refused), Some(Move::AnswerChanges));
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

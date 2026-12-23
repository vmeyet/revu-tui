//! Who moves an open MR next, and the fact that says so. A rule reads only what the queue row holds.
use super::{Inbox, StepId};
use crate::forge::{LeftPrecision, Me, MergeVerdict, MrKey, PipelineStatus, QueueMr, ReviewState};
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
    pub(super) fn next(mr: &QueueMr, inbox: &Inbox<'_>, below: Option<&StepId>) -> Self {
        let me = inbox.me.on_row(mr);
        let (who, why) = if me.is(&mr.author) { on_my_mr(mr, me, below) } else { on_their_mr(mr, inbox) };
        Self { who, why, mr: mr.key(), since: mr.updated_at }
    }

    /// My moves first, the most pressing first.
    pub(super) fn rank(&self) -> (bool, u8) {
        match self.who {
            Who::Me { act } => (false, act.rank()),
            _ => (true, 0),
        }
    }
}

type Because = (Who, String);

fn mine(act: Move, why: impl Into<String>) -> Because {
    (Who::Me { act }, why.into())
}

/// The first rule that applies. What a merge below would undo waits for it: one rebases or merges the bottom of a stack only.
fn on_my_mr(mr: &QueueMr, me: &Me, below: Option<&StepId>) -> Because {
    let once_below_merged = |act: Move, why: &str| match below {
        Some(id) => (Who::Step { id: id.clone() }, format!("{why}, after {id}")),
        None => mine(act, why),
    };
    let verdict = mr.merge_verdict;
    let running = mr.pipeline.is_some_and(PipelineStatus::is_running);
    match () {
        () if mr.pipeline == Some(PipelineStatus::Failed) => mine(Move::FixPipeline, "its pipeline failed"),
        () if mr.conflicts || verdict == MergeVerdict::Conflicts => once_below_merged(Move::FixConflicts, "it has conflicts"),
        () if changes_requested(mr) => mine(Move::AnswerChanges, "a reviewer requested changes"),
        () if mr.unresolved > 0 => mine(Move::AnswerThreads, threads(mr.unresolved)),
        () if mr.draft => mine(Move::MarkReady, "it is a draft"),
        () if verdict == MergeVerdict::Behind => once_below_merged(Move::Rebase, "it is behind its target branch"),
        () if verdict == MergeVerdict::Mergeable => once_below_merged(Move::Merge, "it can merge"),
        () if lacks_approval(mr, me) => on_reviewers(mr, me),
        () if running => (Who::Pipeline, "its pipeline is still running".to_owned()),
        () if verdict == MergeVerdict::PipelineNotPassed => mine(Move::FixPipeline, "its pipeline must pass first"),
        () => (Who::Nobody, verdict.refusal(0, LeftPrecision::AtLeast).unwrap_or_default()),
    }
}

fn on_their_mr(mr: &QueueMr, inbox: &Inbox<'_>) -> Because {
    let me = inbox.me.on_row(mr);
    let author = |why: String| (Who::People { usernames: vec![mr.author.clone()] }, why);
    match () {
        () if waits_for_my_review(mr, inbox) => mine(Move::Review, format!("{} waits for your review", mr.author)),
        () if mr.draft => author("it is a draft".to_owned()),
        () if mr.pipeline == Some(PipelineStatus::Failed) => author("its pipeline failed".to_owned()),
        () if mr.conflicts => author("it has conflicts".to_owned()),
        () if changes_requested(mr) => author("a reviewer requested changes".to_owned()),
        () if mr.unresolved > 0 => author(threads(mr.unresolved)),
        () if lacks_approval(mr, me) => on_reviewers(mr, me),
        () => author("its review is done".to_owned()),
    }
}

/// In READY or TO REVIEW, until I approve it or ask for changes.
fn waits_for_my_review(mr: &QueueMr, inbox: &Inbox<'_>) -> bool {
    let me = inbox.me.on_row(mr);
    inbox.to_review.contains(&mr.key()) && !mr.approved_by_me(me) && mr.my_state(me) != Some(ReviewState::RequestedChanges)
}

fn changes_requested(mr: &QueueMr) -> bool {
    mr.merge_verdict == MergeVerdict::ChangesRequested || mr.reviewers.iter().any(|r| r.state == ReviewState::RequestedChanges)
}

/// The forge asks for one more, or somebody asked has not approved an MR nobody else did.
fn lacks_approval(mr: &QueueMr, me: &Me) -> bool {
    let asked_for = mr.merge_verdict == MergeVerdict::NotApproved || mr.approvals_left.is_some_and(|left| left > 0);
    asked_for || (!mr.approved && !awaited(mr, me).is_empty())
}

fn on_reviewers(mr: &QueueMr, me: &Me) -> Because {
    match awaited(mr, me) {
        usernames if usernames.is_empty() => (Who::Nobody, "it needs an approval and no reviewer is left to give one".to_owned()),
        usernames => (Who::People { usernames }, "it needs an approval".to_owned()),
    }
}

/// The reviewers other than me who did not approve.
fn awaited(mr: &QueueMr, me: &Me) -> Vec<String> {
    let approved = |who: &str| mr.approved_by.iter().any(|by| by == who);
    let others = mr.reviewers.iter().filter(|r| r.state != ReviewState::Approved && !me.is(&r.username) && !approved(&r.username));
    others.map(|r| r.username.clone()).collect()
}

fn threads(unresolved: u32) -> String {
    format!("{unresolved} open thread{}", if unresolved == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::super::fixture::mr;
    use super::*;
    use crate::forge::{Identities, ReviewerState};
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
        let inbox = Inbox { me: &me, to_review: to_review.iter().cloned().collect::<HashSet<_>>() };
        let turn = Turn::next(mr, &inbox, below);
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
        let expected = (Who::Nobody, "it needs an approval and no reviewer is left to give one".to_owned());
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
}

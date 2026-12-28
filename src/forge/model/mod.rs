//! What the app knows about a merge request, whichever forge holds it. Each backend converts its
//! own wire shapes to these at its edge; nothing above `forge` sees a GitLab or GitHub field.

mod commit;
mod coverage;
mod diff;
mod discussion;
mod ids;
mod issue;
mod mention;
mod mr;
mod reaction;

pub(crate) use commit::{Commit, CommitMessage};
pub(crate) use coverage::{Coverage, FileCoverage, JobReport, JobReports, LeftOut, LineCoverage, MergedCoverage, NoCoverage};
pub(crate) use diff::{DiffFile, FileKind, LineRef, Position, Side};
pub(crate) use discussion::{Applicable, Discussion, Draft, NewDraft, Note, NoteKind, NoteLines, Suggestion, SuggestionSpan};
pub(crate) use ids::{HeldDraftId, Host, JobId, MentionId, MrKey, NoteId, ProjectId, ProjectPath, Sha, SuggestionId, ThreadId, Where};
pub(crate) use issue::{ClosingIssues, Issue};
pub(crate) use mention::Mention;
pub(crate) use mr::{
    Approval, ApprovalChange, Approvals, AutoMerge, Deployment, LeftPrecision, MergeMethod, MergePlan, MergeVerdict, MergeableNow, Mr,
    MrState, ONLY_MINE, Pipeline, PipelineStatus, Readiness, Refs, ReviewKind, Standing, Title, User, approvals_in_words,
};
pub(crate) use reaction::{Emoji, Reaction, ReactionChange, tally, toggled};

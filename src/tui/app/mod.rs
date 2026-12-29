//! The pure state machine: keys in, actions out, incoming answers applied. No clock, no network.
mod apply;
mod brief;
mod commands;
mod commit_diff;
mod commits;
mod compact;
mod context;
mod coverage;
mod cutoff;
mod feedback;
mod file_lines;
mod file_reference;
mod filter;
mod finished;
mod finished_search;
mod follow;
mod inbox;
mod incoming;
mod input;
mod kept;
mod keys;
mod layout;
mod legend;
mod local;
mod local_drafts;
mod mention;
mod merge;
mod merge_check;
mod mouse;
mod mr_here;
mod notes;
mod notify;
mod order;
mod pane;
mod paste;
mod pin;
mod pipeline;
pub(crate) mod prefetch;
mod project;
mod prose;
mod queue;
mod quick_review;
pub(crate) mod quit;
mod react;
mod ready;
mod receiver;
mod relaid;
mod repeat;
mod review;
mod search;
mod selection;
mod session;
mod share;
mod state;
mod sticky;
mod switch;
mod taps;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod thread_page;
mod threads;
#[cfg(test)]
mod timing;
mod title;
mod track_agents;
mod track_choices;
#[cfg(test)]
mod track_fixtures;
mod track_memory;
mod track_overview;
mod track_page;
mod track_places;
mod track_rows;
mod track_scores;
mod track_words;
mod tracks;
mod trail;
mod tree;
mod triage;
mod usage;
mod view;
#[cfg(test)]
mod walks;
mod whats_new;
mod write;
mod writes;
mod zen;

pub(crate) use apply::Confirm;
pub(crate) use brief::{Brief, ThreadRow};
pub(crate) use commit_diff::OneCommit;
pub(crate) use commits::{Commits, Listed};
pub(crate) use coverage::{CoverageRead, CoverageRequest, MrCoverage};
pub(crate) use feedback::Toast;
pub(crate) use finished_search::{FinishedAnswer, FinishedAsk, FinishedStatus};
pub(crate) use inbox::Spot;
pub(crate) use input::{Legend, SAVE_KEYS};
pub(crate) use kept::{Kept, ReviewInputs};
pub(crate) use layout::Layout;
pub(crate) use mouse::{Areas, List, ListRow};
pub(crate) use order::{QueueView, ViewChange, with_member};
pub(crate) use pane::{ConversationList, Pane};
pub(crate) use pin::PinChange;
pub(crate) use pipeline::{Pipeline, Run};
pub(crate) use prefetch::Ahead;
pub(crate) use prose::{Prose, Sides, Texts, Versions};
pub(crate) use queue::{Badge, HERE, QueueRow};
pub(crate) use react::{Pick, Prompt, failure as react_failure};
pub(crate) use review::Open;
pub(crate) use search::{Search, mark as mark_search};
pub(crate) use selection::SelectionStart;
pub(crate) use session::{AgentMark, SessionPick};
pub(crate) use share::{Sharing, Stage as ShareStage};
pub(crate) use state::{App, Drawn, Settings};
pub(crate) use sticky::{MIN_HEIGHT as STICKY_MIN_HEIGHT, StickyRows, scroll_after_jump, settle as settle_with_sticky, sticky_rows};
pub(crate) use switch::{OtherRows, Space, Switch};
pub(crate) use taps::{Tap, TapSpot};
pub(crate) use track_page::{GuessRow, TrackPage};
pub(crate) use track_rows::{StepMark, TrackRow};
use tracks::Showing;
pub(crate) use tracks::Tracks;
pub(crate) use tree::Tree;
pub(crate) use triage::Mark;
pub(crate) use whats_new::WhatsNew;
pub(crate) use write::Publish;

use crate::diff::fold::FoldState;
pub(crate) use crate::forge::MrKey;
use crate::forge::{
    ApprovalChange, Discussion, FoundMr, HeldDraftId, Identities, NoteId, Position, ProjectPath, QueueMr, ReactionChange, Readiness,
    ReviewKind, Sections, Sha, SizeAt, ThreadId, Title,
};
use crate::review::{Draft, Review, WholeFile};
pub(crate) use crate::review::{Entry, EntryKind};
use crate::track::{Edit, Memory, Overview, Overviews, Sighting, Track, TrackId, Unlisted};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Focus {
    #[default]
    Queue,
    /// All tracks, or one of them: a page of its own, which hides every pane.
    Tracks,
    Review,
    Side,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    /// The queue for `scope` (a project path, or `None` for every project); `from_cache` paints
    /// the last answer for that scope first, so a switch never shows the other list.
    LoadQueue {
        scope: Option<ProjectPath>,
        from_cache: bool,
    },
    /// Remember one change to how the queue of `scope` is sorted and grouped; `order` counts the changes made.
    ChangeQueueView {
        scope: Option<ProjectPath>,
        change: ViewChange,
        order: u64,
    },
    /// Mark these mentions of `key` done on its forge.
    MarkMentionsDone {
        key: MrKey,
        ids: Vec<crate::forge::MentionId>,
    },
    /// Remember `key` pinned, or unpinned, in the queue of `scope`; `order` counts the changes made.
    ChangePin {
        scope: Option<ProjectPath>,
        key: MrKey,
        change: PinChange,
        order: u64,
    },
    /// Ask where the MRs of tracks that left the queue of `scope` stand. Those with no answer are kept as last listed; `ask`
    /// counts the asks made.
    AskUnlisted {
        scope: Option<ProjectPath>,
        unlisted: Unlisted,
        ask: u64,
    },
    /// Remember which MRs the tracks of `scope` have now.
    RememberTracks {
        scope: Option<ProjectPath>,
        sighting: Box<Sighting>,
    },
    /// Keep a field of a track of `scope` as the reader wrote it; `order` counts the changes made.
    EditTrack {
        scope: Option<ProjectPath>,
        edit: Box<Edit>,
        order: u64,
    },
    /// Have the AI write a line on this track and on each of its steps, as they stand.
    WriteOverview(Box<Track>),
    /// Paint from the cache at once, then fetch the MR, its diffs and its discussions.
    Open(MrKey),
    /// Load these MRs into the cache ahead of time, quietly: nothing answers.
    Prefetch(Vec<Ahead>),
    RefreshMr(MrKey),
    /// The minute's poll: the MR alone while its head is still `head`, the whole review once it moved.
    PollMr {
        key: MrKey,
        head: Sha,
    },
    RefreshDiscussions(MrKey),
    SaveState {
        key: MrKey,
        /// Grows with every save: a save finishing after a newer one changes nothing.
        order: u64,
        fold: FoldState,
        /// Viewed files with the fingerprint of the change seen.
        viewed: BTreeMap<String, String>,
        /// Kept so the queue counts the MR's progress without its diff.
        auto_folded: Arc<BTreeSet<String>>,
        side_by_side: bool,
        /// Where the cursor rests, so the MR opens there next time; `None` keeps what is saved.
        spot: Option<Spot>,
    },
    OpenUrl(String),
    /// Put `text` on the clipboard; `done` is the toast when it worked.
    Copy {
        text: String,
        done: String,
    },
    /// Pipe `message` to the share target's command; `done` is the toast when it worked.
    Share {
        target: Box<crate::share::Target>,
        message: String,
        done: String,
    },
    /// Keep `target` as the one last shared to on `host`, so `Y` there offers it first.
    RememberShare {
        host: String,
        target: Option<String>,
    },
    /// Save `username` as who I am on `host`: its forge corrected the name the config holds.
    RememberMe {
        host: String,
        username: String,
    },
    /// Post a draft of the open review; the answer carries it back with the id the forge gave it.
    SaveDraft {
        key: MrKey,
        draft: Box<Draft>,
    },
    /// The changed draft in full, position included, so GitLab keeps it on its line.
    /// `held` is the draft as the forge holds it now: it goes back on screen if the forge refuses.
    UpdateDraft {
        key: MrKey,
        id: HeldDraftId,
        draft: Box<Draft>,
        held: Box<Draft>,
    },
    DeleteDraft {
        key: MrKey,
        id: HeldDraftId,
        held: Box<Draft>,
    },
    /// Take my published `note` of `thread` off the forge; asked only after the reader said yes.
    DeleteNote {
        key: MrKey,
        thread: ThreadId,
        note: Box<crate::forge::Note>,
    },
    /// Give my published `note` of `thread` the text `body`, public at once.
    EditNote {
        key: MrKey,
        thread: ThreadId,
        note: Box<crate::forge::Note>,
        body: String,
    },
    /// `⌘enter`: the text goes public at once, no draft.
    Post {
        key: MrKey,
        to: Post,
        body: String,
    },
    /// Every draft at once, then the approval when asked.
    Publish {
        key: MrKey,
        kind: ReviewKind,
        count: usize,
    },
    Resolve {
        key: MrKey,
        thread: ThreadId,
        resolved: bool,
    },
    Approve {
        key: MrKey,
        change: ApprovalChange,
    },
    /// The whole file at the head commit, for the lines around a hunk (`=`), in syntax colours when its diff has them.
    LoadFile {
        key: MrKey,
        path: String,
        sha: Sha,
        coloured: bool,
    },
    /// `v`: the file `path` at commit `sha`, for the reader's program at `line`; `note` says whose file it is.
    View {
        key: MrKey,
        path: String,
        sha: Sha,
        line: u32,
        note: Option<String>,
    },
    /// A desktop notification: an MR landed in To review.
    Notify {
        title: String,
        body: String,
    },
    /// My reaction `emoji` on `note` (index `index` of `thread`), added or taken off.
    React {
        key: MrKey,
        thread: ThreadId,
        index: usize,
        note: Box<crate::forge::Note>,
        emoji: crate::forge::Emoji,
        change: ReactionChange,
    },
    /// Count one more `emoji` given on `host`, so the picker there offers it sooner.
    CountReaction {
        host: String,
        emoji: crate::forge::Emoji,
    },
    /// `M`: read the MR fresh, then ask whether to merge it; `read` numbers the reads, so an older answer is told apart.
    ReadToMerge {
        key: MrKey,
        read: u64,
    },
    /// Merge the MR as `plan` says while its head is `head`; asked only after the reader said yes.
    Merge {
        key: MrKey,
        head: Sha,
        plan: crate::forge::MergePlan,
    },
    /// Ask the forge to merge the MR once its pipeline passes, or no longer; asked only after the reader said yes.
    AutoMerge {
        key: MrKey,
        change: crate::forge::AutoMerge,
    },
    /// Mark my MR a draft, or ready for review.
    SetReadiness {
        key: MrKey,
        readiness: Readiness,
    },
    /// Give my MR a new title, keeping it a draft or ready as `readiness` says.
    SetTitle {
        key: MrKey,
        title: Title,
        readiness: Readiness,
    },
    /// Commit `suggestion` on the MR's branch `branch`; asked only after the reader said yes.
    Apply {
        key: MrKey,
        branch: String,
        suggestion: Box<crate::forge::Suggestion>,
    },
    /// A picture a comment of `key` points at, `url` as the note wrote it, shrunk to fit `bounds`.
    LoadImage {
        key: MrKey,
        url: String,
        bounds: crate::tui::images::Bounds,
    },
    /// `p`: the jobs of the CI run on the head commit `head`.
    LoadChecks {
        key: MrKey,
        head: Sha,
    },
    /// What the tests ran of the MR's files, whose diff is read at `refs`.
    LoadCoverage {
        key: MrKey,
        refs: crate::forge::Refs,
    },
    /// `L`: the commits of the MR, whose head is `head`.
    LoadCommits {
        key: MrKey,
        head: Sha,
    },
    /// `enter` on a commit: what `commit` changed, built into a review of `at`, the MR between its parent and it.
    LoadCommitDiff {
        key: MrKey,
        commit: Box<crate::forge::Commit>,
        at: Box<crate::forge::Mr>,
    },
    /// `v`: the Markdown file of `sides`, read at commits `base` and `head`.
    LoadProse {
        key: MrKey,
        base: Sha,
        head: Sha,
        sides: Sides,
    },
    /// The review apps of the MR of `branch`, `head` telling which run it as it is now.
    LoadDeployments {
        key: MrKey,
        branch: String,
        head: Sha,
    },
    /// `:set theme=…`: write the theme to the config so the next start keeps it.
    SaveTheme(String),
    /// `:set coverage=…`: write it to the config so the next start keeps it.
    SaveCoverage(bool),
    /// Ask Jev how urgent and how big a queue MR is.
    Triage(Box<QueueMr>),
    /// Read what Jev said before of the steps these MRs may do.
    ReadStepScores(Vec<crate::track::ToScore>),
    /// Ask Jev whether these MRs do a step of a plan.
    ScoreSteps(Vec<crate::track::ToScore>),
    /// Ask Jev whether the open MR waits on me and how risky each file is, at commit `head`.
    Read {
        key: MrKey,
        head: Sha,
        waits: Option<serde_json::Value>,
        files: Vec<(String, serde_json::Value)>,
    },
    /// `a`: find or start the agent session of `subject`, then show it.
    Session {
        subject: Box<crate::agent::Subject>,
        choice: crate::agent::Choice,
    },
    /// What every agent session is doing, read in one go; the subjects are what revu may have opened one for.
    WatchSessions(Vec<crate::agent::Subject>),
    /// The reader has the MR on screen since its agent finished.
    MarkAgentRead {
        key: MrKey,
        at: DateTime<Utc>,
    },
    /// `K`: the agent's quick review of the MR, its findings written as the reader's drafts.
    QuickReview(Box<crate::agent::Mr>),
    /// `P` on a local diff: the worktree's `drafts`, written as `message`, to the agent session of `branch`.
    SendDrafts {
        branch: Box<crate::agent::Branch>,
        message: String,
        drafts: Vec<Draft>,
    },
    /// `B` or `I` on a local diff: every worktree answers the new way, and `key`'s diff is read again whole.
    ChangeLocal {
        key: MrKey,
        change: crate::forge::local::Change,
    },
    /// The palette opened on MRs: what the other space holds, to list it too.
    FindOtherSpace,
    /// Typing in the palette rested: what the forge holds that the queue does not.
    FindFinished(FinishedAsk),
    /// Run by the event loop itself, never a background task: the editor takes the terminal.
    Compose {
        input: Input,
        draft: String,
    },
}

impl Action {
    /// A link on its way to the clipboard; the toast spells it out, for a reader whose browser is on another machine.
    pub(super) fn copy_link(url: String) -> Self {
        Self::Copy { done: format!("copied {url}"), text: url }
    }
}

/// Where a comment posted at once goes: a new thread on a line (or range), or the end of a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Post {
    Thread(Box<Position>),
    Reply(ThreadId),
}

/// What the input row is for while it is open.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Input {
    /// A new note on the line (or range) `position` names.
    Comment {
        position: Box<Position>,
    },
    Reply {
        thread: ThreadId,
    },
    EditDraft {
        draft: crate::review::DraftId,
    },
    /// My published `note` of `thread`, as it read when the box opened.
    EditNote {
        thread: ThreadId,
        note: Box<crate::forge::Note>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Queue,
    /// The project's open MRs did not load; the queue shows my own lists without them.
    QueuePart,
    /// Another host did not answer the queue; its rows are the ones it last answered.
    Host,
    /// Opening `key` failed; it matters only while `key` is the MR being opened.
    Open {
        key: MrKey,
    },
    /// Reading the open MR `key` again failed; it matters only while `key` is still open.
    Poll {
        key: MrKey,
    },
    Local,
    /// The draft is not saved; `r` posts it again.
    Draft {
        key: MrKey,
    },
    /// The forge kept the draft as `held`; `wanted` is the text it was to take.
    DraftUpdate {
        key: MrKey,
        held: Box<Draft>,
        wanted: String,
    },
    /// The forge kept the draft `held`.
    DraftDelete {
        key: MrKey,
        held: Box<Draft>,
    },
    Publish {
        key: MrKey,
    },
    /// The worktree's drafts did not reach its agent session; they stay.
    Send,
    /// The forge kept the published comment.
    DeleteNote {
        key: MrKey,
    },
    /// The forge kept the text of the published comment; the new one waits in the box.
    EditNote {
        key: MrKey,
        thread: ThreadId,
        note: Box<crate::forge::Note>,
    },
    /// The comment stayed off the forge; its text waits in the box.
    Post {
        key: MrKey,
        to: Post,
    },
    /// Jev could not answer; the views go on without its marks.
    Triage {
        /// The row of the queue it was asked about; `None` for the open MR.
        row: Option<MrKey>,
    },
    /// The quick review of `key` stopped; the drafts it wrote before stay.
    QuickReview {
        key: MrKey,
    },
    Resolve {
        key: MrKey,
        thread: ThreadId,
        resolved: bool,
    },
    Approve {
        key: MrKey,
    },
    /// The CI run could not be read; the pipeline pane says why.
    Checks {
        key: MrKey,
    },
    /// The coverage of `key`, its diff read at `refs`, could not be read; `zu` says why.
    Coverage {
        key: MrKey,
        refs: crate::forge::Refs,
    },
    /// The commits of `key` up to `head` could not be read; the commit pane says why.
    Commits {
        key: MrKey,
        head: Sha,
    },
    /// The diff of the commit `sha` of `key` could not be read; a toast says why.
    CommitDiff {
        key: MrKey,
        sha: Sha,
    },
    /// The Markdown file of `sides` could not be read between `base` and `head`; the prose view of that diff says why.
    Prose {
        key: MrKey,
        base: Sha,
        head: Sha,
        sides: Sides,
    },
    /// The suggestion was not committed.
    Apply {
        key: MrKey,
    },
    /// The forge did not merge the MR.
    Merge,
    /// `M` could not read the MR: its read number `read` failed.
    ReadToMerge {
        read: u64,
    },
    /// The forge kept the MR's auto-merge as it was; its verdict may be stale, so the MR is read again.
    AutoMerge {
        key: MrKey,
    },
    /// The MR kept its draft state.
    SetReadiness {
        key: MrKey,
    },
    /// The MR kept its title.
    SetTitle {
        key: MrKey,
    },
    /// The reaction did not reach the forge; its count goes back.
    React {
        thread: ThreadId,
        index: usize,
        emoji: crate::forge::Emoji,
        change: ReactionChange,
    },
    /// The ready command failed; Ready keeps its last answer.
    Ready,
    /// The forge kept the mentions pending; the next queue brings them back.
    Mention,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Incoming {
    /// `cached` answers only paint while the fresh one is on its way.
    Queue {
        scope: Option<ProjectPath>,
        /// Who each host that answered says I am.
        me: Identities,
        sections: Sections,
        opened: HashMap<MrKey, DateTime<Utc>>,
        cached: bool,
    },
    /// Sizes counted after the queue showed, each at the head it was counted at.
    Sizes(Vec<SizeAt>),
    /// How the queue of `scope` was last sorted and grouped.
    QueueView {
        scope: Option<ProjectPath>,
        view: QueueView,
    },
    /// The MRs pinned in the queue of `scope`, as the cache kept them.
    Pins {
        scope: Option<ProjectPath>,
        pins: BTreeSet<MrKey>,
    },
    /// The tracks of `scope` as they were last seen, with their merged MRs.
    TrackMemory {
        scope: Option<ProjectPath>,
        memory: Box<Memory>,
    },
    /// What an AI wrote before of the tracks of every scope.
    Overviews(Overviews),
    /// What an AI wrote of `track`; `None` when it could not.
    Overview {
        track: TrackId,
        overview: Option<Box<Overview>>,
    },
    /// Where the MRs that left the queue of `scope` stand, those the forge answered for; `ask` is the number of the ask.
    Unlisted {
        scope: Option<ProjectPath>,
        ask: u64,
        found: Vec<FoundMr>,
    },
    /// The forge says these pins of `scope` are merged or closed.
    PinsGone {
        scope: Option<ProjectPath>,
        gone: Vec<MrKey>,
    },
    /// `cached` is how old the cache entry was; `None` means it just came from GitLab.
    Review {
        key: MrKey,
        review: Box<Review>,
        cached: Option<Duration>,
    },
    /// Opening found the painted head still current: the MR, its threads and drafts are fresh, the diff stays.
    Threads {
        key: MrKey,
        mr: Box<crate::forge::Mr>,
        discussions: Vec<Discussion>,
        drafts: Vec<Draft>,
    },
    /// The MR read again at the head already shown: title, state, approvals and the like, the diff unchanged.
    Mr {
        key: MrKey,
        mr: Box<crate::forge::Mr>,
    },
    /// Where the reader left this MR last time, sent once it is painted.
    Resume {
        key: MrKey,
        spot: Spot,
    },
    /// The plan files of the checkout, read again beside each queue.
    Plans(Box<crate::track::Plans>),
    /// revu runs in no checkout, or git could not read its plan files: the tracks keep those they had.
    NoPlans,
    /// How far each started MR went, for the queue.
    Progress(HashMap<MrKey, crate::review::Progress>),
    Discussions {
        key: MrKey,
        discussions: Vec<Discussion>,
    },
    /// What the tests ran of the MR's files, its diff read at `refs`, or why that is not known.
    Coverage {
        key: MrKey,
        refs: crate::forge::Refs,
        coverage: Result<crate::forge::Coverage, crate::forge::NoCoverage>,
    },
    Done(String),
    /// The MRs of the other space, for the palette; `None` when it lists none.
    OtherSpace(Option<OtherRows>),
    FinishedFound {
        ask: FinishedAsk,
        answer: FinishedAnswer,
    },
    /// A file read whole at commit `sha`, for the context around its hunks.
    File {
        key: MrKey,
        path: String,
        sha: Sha,
        file: Arc<WholeFile>,
    },
    /// `draft` is the one sent, as it was sent. The forge may fold it into a note it already holds:
    /// `body` is the text it now holds under `id`.
    DraftSaved {
        key: MrKey,
        draft: Box<Draft>,
        id: HeldDraftId,
        body: String,
    },
    /// The forge took a draft edit or delete.
    DraftChanged {
        key: MrKey,
    },
    Published {
        key: MrKey,
        approval: crate::forge::Approval,
        count: usize,
    },
    Posted {
        key: MrKey,
        to: Post,
    },
    /// The forge holds `body` as the text of my published comment `note` of `thread`.
    NoteEdited {
        key: MrKey,
        thread: ThreadId,
        note: Box<crate::forge::Note>,
        body: String,
    },
    /// The forge deleted my published comment `note` of `thread`.
    NoteDeleted {
        key: MrKey,
        thread: ThreadId,
        note: NoteId,
    },
    Resolved {
        key: MrKey,
        thread: ThreadId,
        resolved: bool,
    },
    Approved {
        key: MrKey,
        change: ApprovalChange,
    },
    /// The MR `M` read, to ask whether to merge it; `read` is the number it was asked with.
    MrToMerge {
        key: MrKey,
        read: u64,
        mr: Box<crate::forge::Mr>,
    },
    /// The forge merged the MR.
    Merged {
        key: MrKey,
    },
    /// The forge took the change to the MR's auto-merge.
    AutoMergeChanged {
        key: MrKey,
        change: crate::forge::AutoMerge,
    },
    /// The MR is a draft now, or ready for review.
    ReadinessSet {
        key: MrKey,
        readiness: Readiness,
    },
    /// The MR has its new title.
    TitleSet {
        key: MrKey,
    },
    /// The suggestion is a commit on `branch` now.
    Applied {
        key: MrKey,
        branch: String,
    },
    /// A picture decoded and ready, or `None` when it could not be fetched or read.
    Image {
        url: String,
        image: Option<image::DynamicImage>,
    },
    /// The CI run of the open MR's head; `None` when nothing ran on it.
    Checks {
        key: MrKey,
        checks: Option<crate::forge::checks::Checks>,
    },
    /// The commits of the MR up to `head`, in the order they were made.
    Commits {
        key: MrKey,
        head: Sha,
        commits: Vec<crate::forge::Commit>,
    },
    /// What `commit` of the MR changed, as a review of its own: no thread, no draft.
    CommitDiff {
        key: MrKey,
        commit: Box<crate::forge::Commit>,
        review: Box<Review>,
    },
    /// Both sides of the Markdown file the prose view shows, read at `base` and `head`.
    Prose {
        key: MrKey,
        base: Sha,
        head: Sha,
        sides: Sides,
        /// Shared, so the view of the MR and of one commit of it can both take them.
        versions: Arc<Versions>,
    },
    /// The open MR's review apps, newest deployment of each environment.
    Deployments {
        key: MrKey,
        deployments: Vec<crate::forge::Deployment>,
    },
    /// A file ready for the reader's program; the loop hands it the terminal.
    ViewReady {
        key: MrKey,
        view: crate::open::View,
    },
    /// Back from the program, with what went wrong if anything did.
    Viewed {
        view: crate::open::View,
        outcome: Result<(), String>,
    },
    /// Several agent sessions could be the subject's: the reader picks one, or a new one.
    SessionPick {
        subject: Box<crate::agent::Subject>,
        sessions: Vec<crate::agent::Session>,
    },
    /// The agent session of the worktree `key` has the drafts `drafts`, and shows as `outcome` says.
    DraftsSent {
        key: MrKey,
        drafts: Vec<HeldDraftId>,
        outcome: crate::agent::Outcome,
    },
    /// The quick review of `key` wrote this many drafts, with or without every issue the MR closes.
    QuickReviewed {
        key: MrKey,
        drafts: usize,
        some_issues_unread: bool,
    },
    /// What every agent session is doing, and what the reader read of it.
    Sessions(crate::agent::Listing),
    /// The session's program, ready for the terminal; the loop lends it.
    SessionReady(crate::agent::Handoff),
    /// Back from the session `said` names, with what went wrong if anything did.
    SessionLeft {
        said: String,
        outcome: Result<(), String>,
    },
    /// What came back from the editor.
    Composed {
        input: Input,
        edited: vtui::editor::Edited,
    },
    /// What Jev answered of the steps the `asked` MRs may do, or the cache when none was asked about.
    StepsScored {
        asked: Vec<MrKey>,
        scored: Vec<crate::track::ScoredMr>,
    },
    Triaged {
        key: MrKey,
        verdict: crate::ai::triage::Verdict,
    },
    Read {
        key: MrKey,
        head: Sha,
        reading: crate::ai::triage::Reading,
    },
    Failed {
        what: Failure,
        message: String,
    },
}

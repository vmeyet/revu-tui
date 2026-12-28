//! The MRs waiting on me, as every forge answers them, and how they sort into the sidebar.
use super::rules::{self, Reason, Rules};
use super::{
    Host, Identities, Kind, Me, Mention, MergeVerdict, MrKey, MrState, PipelineStatus, ProjectPath, Readiness, Sha, Standing, Where,
};
use crate::cache::{Cache, keys};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Queue {
    /// The host that answered it.
    #[serde(default, skip_serializing_if = "Where::is_main")]
    pub(crate) host: Where,
    pub(crate) me: Me,
    /// The project the queue is scoped to; `None` for every project.
    #[serde(default)]
    pub(crate) project: Option<ProjectPath>,
    pub(crate) review_requested: Vec<QueueMr>,
    pub(crate) authored: Vec<QueueMr>,
    pub(crate) assigned: Vec<QueueMr>,
    /// Every open MR of `project`, mine or not.
    #[serde(default)]
    pub(crate) open: Vec<QueueMr>,
    /// `open` did not load, so what others work on is unknown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) lacks_open: bool,
    /// The project has more open MRs than `open` holds, so one it does not list may exist.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) cuts_open: bool,
}

/// One queue row: enough to draw it, badge it and open it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QueueMr {
    /// The host it came from: the queue merges several.
    #[serde(default, skip_serializing_if = "Where::is_main")]
    pub(crate) host: Where,
    pub(crate) number: u64,
    pub(crate) project: ProjectPath,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) description: String,
    pub(crate) draft: bool,
    pub(crate) web_url: String,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) source_branch: String,
    pub(crate) target_branch: String,
    pub(crate) conflicts: bool,
    pub(crate) author: String,
    pub(crate) author_name: String,
    pub(crate) approved: bool,
    pub(crate) approved_by: Vec<String>,
    /// Approvals still missing before the forge lets it merge; `None` when the forge does not say.
    #[serde(default)]
    pub(crate) approvals_left: Option<u32>,
    pub(crate) reviewers: Vec<ReviewerState>,
    /// Whether the forge would merge it now: my lists ask it on my own MRs only, since only they merge from revu.
    #[serde(default)]
    pub(crate) merge_verdict: MergeVerdict,
    #[serde(serialize_with = "upper_case")]
    pub(crate) pipeline: Option<PipelineStatus>,
    /// The commit its branch pointed to when listed; `None` when the forge did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) head: Option<Sha>,
    /// `None` until the forge counted the change at `head`; `revu list --json` then leaves out its three fields.
    #[serde(flatten)]
    pub(crate) size: Option<Size>,
    pub(crate) unresolved: u32,
    pub(crate) labels: Vec<String>,
    pub(crate) notes: u32,
    /// Everyone who commented, the author included.
    #[serde(default)]
    pub(crate) commenters: Vec<String>,
    /// Why the "needs me" rules moved it, or sorted it last; set when the sections are built.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<Reason>,
    /// What only a worktree's row says; `None` on a forge, and never cached.
    #[serde(skip)]
    pub(crate) worktree: Option<WorktreeRow>,
}

/// How many MRs one search asks the forge for, newest first.
pub(super) const MOST_FOUND: usize = 20;

/// An MR with where it stands, for one the queue does not list: found by a search, or read by its number. The cache keeps
/// those of tracks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FoundMr {
    pub(crate) mr: QueueMr,
    pub(crate) state: MrState,
}

impl FoundMr {
    pub(crate) fn on_host(self, host: Where) -> Self {
        Self { mr: QueueMr { host, ..self.mr }, ..self }
    }
}

/// A worktree's row, beside its size: how far it is ahead, and the work not committed yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorktreeRow {
    pub(crate) commits: u32,
    pub(crate) uncommitted: u32,
    /// Why it has nothing to compare: it shares no history with the target.
    pub(crate) no_diff: Option<String>,
    /// Its folder, where its agent sessions run.
    pub(crate) dir: std::path::PathBuf,
}

/// `revu list --json` has spelled a row's pipeline in upper case since before it had a type.
#[expect(clippy::ref_option, clippy::trivially_copy_pass_by_ref, reason = "serde's serialize_with hands a reference")]
fn upper_case<S: serde::Serializer>(status: &Option<PipelineStatus>, serializer: S) -> Result<S::Ok, S::Error> {
    status.map(|s| s.word().to_ascii_uppercase()).serialize(serializer)
}

/// How much an MR changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Size {
    pub(crate) additions: u32,
    pub(crate) deletions: u32,
    pub(crate) files: u32,
}

impl Size {
    pub(crate) fn lines(self) -> u32 {
        self.additions + self.deletions
    }
}

/// An MR at one head commit: what a size is counted for, and kept by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MrHead {
    pub(crate) key: MrKey,
    pub(crate) head: Sha,
}

/// How much an MR changes at one head commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SizeAt {
    pub(crate) mr: MrHead,
    pub(crate) size: Size,
}

impl SizeAt {
    /// The size `sizes` holds for `mr` at its head.
    pub(crate) fn find(sizes: &[SizeAt], mr: &MrHead) -> Option<Size> {
        sizes.iter().find(|counted| &counted.mr == mr).map(|counted| counted.size)
    }
}

/// A queue the forge just answered, and the part of it that did not load, said for the reader.
#[derive(Debug)]
pub(crate) struct Fetched {
    pub(crate) queue: Queue,
    /// Set when the project's open MRs did not load: `queue.open` is then empty, my own lists are there.
    pub(crate) missing: Option<String>,
}

impl Fetched {
    /// `queue` scoped to `project`, with its open MRs when they loaded, else the reason they did not.
    pub(crate) fn scoped(queue: Queue, project: &ProjectPath, open: anyhow::Result<OpenMrs>) -> Self {
        let queue = Queue { project: Some(project.clone()), ..queue };
        match open {
            Ok(OpenMrs { mrs: open, is_cut: cuts_open }) => Self { queue: Queue { open, cuts_open, ..queue }, missing: None },
            Err(e) => {
                Self { queue: Queue { lacks_open: true, ..queue }, missing: Some(format!("the open MRs of {project} did not load: {e:#}")) }
            }
        }
    }
}

/// How many pages of 100 are read of a project's open MRs. Each waits for the one before, and the queue for them all.
const MOST_OPEN_PAGES: usize = 3;

/// The open MRs of a project, the last changed first.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct OpenMrs {
    pub(crate) mrs: Vec<QueueMr>,
    /// The project has more.
    pub(crate) is_cut: bool,
}

/// One page of them.
#[derive(Debug)]
pub(super) struct OpenPage {
    pub(super) mrs: Vec<QueueMr>,
    /// The forge failed to answer for an MR of the page.
    pub(super) lacks_some: bool,
    /// Where it ends; `None` when the forge does not say, so more may follow.
    pub(super) end: Option<PageInfo>,
}

/// Where a page of a GraphQL list ends, which both forges spell alike.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PageInfo {
    has_next_page: bool,
    #[serde(default)]
    end_cursor: Option<String>,
}

impl OpenPage {
    fn is_last(&self) -> bool {
        self.end.as_ref().is_some_and(|end| !end.has_next_page)
    }

    fn next(&self) -> Option<String> {
        self.end.as_ref().filter(|end| end.has_next_page)?.end_cursor.clone()
    }
}

impl OpenMrs {
    /// The pages `ask` answers, each from the cursor it is given. One past the first that fails cuts the list there.
    /// They come the last created first: an MR that changes between two pages would move past the cursor in any other order.
    pub(super) async fn read<Page>(ask: impl Fn(Option<String>) -> Page) -> anyhow::Result<Self>
    where
        Page: Future<Output = anyhow::Result<OpenPage>>,
    {
        let mut page = ask(None).await?;
        let mut open = Self { mrs: vec![], is_cut: false };
        for _ in 1..MOST_OPEN_PAGES {
            let Some(cursor) = page.next() else { break };
            open = open.with(page);
            page = match ask(Some(cursor)).await {
                Ok(page) => page,
                Err(e) => {
                    tracing::warn!("the queue goes with the {} open MRs read so far: {e:#}", open.mrs.len());
                    return Ok(Self { is_cut: true, ..open });
                }
            };
        }
        let is_last = page.is_last();
        let Self { mut mrs, is_cut } = open.with(page);
        mrs.sort_by_key(|mr| std::cmp::Reverse(mr.updated_at));
        Ok(Self { mrs, is_cut: is_cut || !is_last })
    }

    fn with(self, page: OpenPage) -> Self {
        Self { mrs: [self.mrs, page.mrs].concat(), is_cut: self.is_cut || page.lacks_some }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReviewerState {
    pub(crate) username: String,
    pub(crate) state: ReviewState,
    /// As the forge says; one it gives as a plain account reads as a person.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) is_bot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ReviewState {
    Unreviewed,
    Reviewed,
    RequestedChanges,
    Approved,
    ReviewStarted,
    Unapproved,
}

/// The queue sorted into the sidebar sections, each MR in exactly one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Sections {
    /// Pinned MRs no list holds, each fetched on its own; PINNED also takes the pinned MRs of every other section.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) pinned: Vec<QueueMr>,
    pub(crate) to_review: Vec<QueueMr>,
    pub(crate) mine: Vec<QueueMr>,
    /// Others' MRs the ready command named, still needing me: taken out of the sections below.
    pub(crate) ready: Vec<QueueMr>,
    /// Those of READY that come from To review.
    #[serde(skip)]
    pub(crate) ready_asked: Vec<MrKey>,
    pub(crate) watching: Vec<QueueMr>,
    /// The rest of the project's open MRs, only when the queue is scoped to one.
    pub(crate) open: Vec<QueueMr>,
    /// Other people's draft MRs from Watching and Open: not ready, so out of the way.
    pub(crate) drafts: Vec<QueueMr>,
    pub(crate) done: Vec<QueueMr>,
    /// What the "needs me" rules moved out of To review, Watching and Open, each with its reason.
    pub(crate) other: Vec<QueueMr>,
    /// My pending mentions, newest first: they mark their MR's row, and give MENTIONS the MRs no other section lists.
    #[serde(skip)]
    pub(crate) mentions: Vec<Mention>,
    /// The project's open MRs did not load, so what others work on is unknown.
    #[serde(skip)]
    pub(crate) lacks_open: bool,
    /// The project has more open MRs than the sections list.
    #[serde(skip)]
    pub(crate) cuts_open: bool,
}

/// How long a mention on a merged or closed MR still shows: GitLab keeps it pending after the merge.
const FINISHED_MENTION_DAYS: i64 = 14;

impl Sections {
    /// Several hosts' sections as one sidebar: each section holds every host's rows, newest first.
    pub(crate) fn merge(parts: Vec<Sections>) -> Sections {
        let mut merged = Sections::default();
        for part in parts {
            merged.to_review.extend(part.to_review);
            merged.mine.extend(part.mine);
            merged.ready.extend(part.ready);
            merged.ready_asked.extend(part.ready_asked);
            merged.watching.extend(part.watching);
            merged.open.extend(part.open);
            merged.drafts.extend(part.drafts);
            merged.done.extend(part.done);
            merged.other.extend(part.other);
            merged.lacks_open |= part.lacks_open;
            merged.cuts_open |= part.cuts_open;
        }
        for section in [
            &mut merged.to_review,
            &mut merged.mine,
            &mut merged.ready,
            &mut merged.watching,
            &mut merged.open,
            &mut merged.drafts,
            &mut merged.done,
            &mut merged.other,
        ] {
            section.sort_by_key(|mr| std::cmp::Reverse(mr.updated_at));
        }
        merged
    }
}

impl Sections {
    /// Whether they list every open MR of the project, so one that is not there does not exist.
    pub(crate) fn has_every_open_mr(&self) -> bool {
        !self.lacks_open && !self.cuts_open
    }

    /// Every row, section after section.
    pub(crate) fn all(&self) -> impl Iterator<Item = &QueueMr> {
        [&self.pinned, &self.to_review, &self.mine, &self.ready, &self.watching, &self.open, &self.drafts, &self.done, &self.other]
            .into_iter()
            .flatten()
    }

    /// The MRs the ready command named move to Ready, when they still need me: someone else's,
    /// open, not already reviewed by me, and not moved out by a rule. `extra` are named MRs the
    /// queue did not list (outside my lists, fetched one by one), judged by the same rules.
    pub(crate) fn with_ready(self, named: &[MrKey], extra: Vec<QueueMr>, me: &Identities, rules: &Rules, now: DateTime<Utc>) -> Sections {
        let wanted = |mr: &QueueMr| named.contains(&mr.key());
        let ready_asked = self.to_review.iter().map(QueueMr::key).filter(|mr| named.contains(mr)).collect();
        let mut ready = Vec::new();
        let mut take = |rows: Vec<QueueMr>| -> Vec<QueueMr> {
            let (picked, kept): (Vec<_>, Vec<_>) = rows.into_iter().partition(|mr| wanted(mr));
            ready.extend(picked);
            kept
        };
        let to_review = take(self.to_review);
        let watching = take(self.watching);
        let open = take(self.open);
        let listed: HashSet<MrKey> = self
            .mine
            .iter()
            .chain(&ready)
            .chain(&to_review)
            .chain(&watching)
            .chain(&open)
            .chain(&self.drafts)
            .chain(&self.done)
            .chain(&self.other)
            .map(QueueMr::key)
            .collect();
        let done_by_me = |mr: &QueueMr| me.on_row(mr).is(&mr.author) || mr.reviewed_by(me.on_row(mr));
        let fresh = extra.into_iter().filter(|mr| wanted(mr) && !listed.contains(&mr.key()) && !done_by_me(mr));
        let judged = fresh.map(|mr| QueueMr { reason: rules::judge(&mr, me.on_row(&mr), now, rules), ..mr });
        ready.extend(judged.filter(|mr| mr.reason.as_ref().is_none_or(|r| !r.moves_out())));
        ready.sort_by_key(|mr| std::cmp::Reverse(mr.updated_at));
        Sections { to_review, ready, ready_asked, watching, open, ..self }
    }

    /// `mentions` as the queue shows them: those on an MR merged or closed more than two weeks ago are dropped.
    pub(crate) fn with_mentions(self, mentions: Vec<Mention>, now: DateTime<Utc>) -> Sections {
        let recent = |m: &Mention| m.state == MrState::Open || now - m.mr.updated_at <= chrono::Duration::days(FINISHED_MENTION_DAYS);
        Sections { mentions: mentions.into_iter().filter(recent).collect(), ..self }
    }

    /// The MRs of MENTIONS: mentioned, and in no other section; each once, newest first.
    pub(crate) fn mentioned_outside(&self) -> Vec<&QueueMr> {
        let mut rows: Vec<&QueueMr> = vec![];
        for mention in &self.mentions {
            if !self.all().chain(rows.iter().copied()).any(|mr| mention.is_on(mr)) {
                rows.push(&mention.mr);
            }
        }
        rows.sort_by_key(|mr| std::cmp::Reverse(mr.updated_at));
        rows
    }

    /// Every row of every section through `change`; the mentions keep theirs.
    fn map_rows(self, change: impl Fn(QueueMr) -> QueueMr) -> Self {
        let each = |rows: Vec<QueueMr>| rows.into_iter().map(&change).collect();
        Self {
            pinned: each(self.pinned),
            to_review: each(self.to_review),
            mine: each(self.mine),
            ready: each(self.ready),
            ready_asked: self.ready_asked,
            watching: each(self.watching),
            open: each(self.open),
            drafts: each(self.drafts),
            done: each(self.done),
            other: each(self.other),
            mentions: self.mentions,
            lacks_open: self.lacks_open,
            cuts_open: self.cuts_open,
        }
    }

    /// Each row still waiting on its size takes the one `size_of` gives for its MR at the head it shows.
    pub(crate) fn with_sizes_from(self, size_of: impl Fn(MrHead) -> Option<Size>) -> Self {
        self.map_rows(|mr| mr.sized(&size_of))
    }

    /// Every MR whose row still waits on its size, once each.
    pub(crate) fn awaiting_sizes(&self) -> Vec<MrHead> {
        let mut seen = HashSet::new();
        self.all().filter_map(QueueMr::awaiting_size).filter(|mr| seen.insert(mr.clone())).collect()
    }

    /// Each row still waiting on its size takes the one `sizes` counted at the head it shows.
    pub(crate) fn with_sizes(self, sizes: &[SizeAt]) -> Self {
        self.with_sizes_from(|mr| SizeAt::find(sizes, &mr))
    }

    /// Rows from more than one host share the queue: only then does a row need its host's tag.
    /// A queue scoped to a checkout holds one host's rows even when several hosts are logged in.
    pub(crate) fn mixes_hosts(&self) -> bool {
        let mut hosts = self.all().map(|mr| &mr.host);
        hosts.next().is_some_and(|first| hosts.any(|host| host != first))
    }
}

impl QueueMr {
    /// Why I may not change this row's MR from revu, taking it as open: only a row its mention brings is not, see `App::finished`.
    pub(crate) fn change_refusal(&self, me: &Me) -> Option<String> {
        Standing { mine: me.is(&self.author), state: MrState::Open }.change_refusal()
    }

    pub(crate) fn readiness(&self) -> Readiness {
        if self.draft { Readiness::Draft } else { Readiness::Ready }
    }

    /// A queue row for an MR fetched on its own, as the ready command names MRs outside my lists; `None` once it is closed.
    pub(crate) fn from_mr(mr: &super::Mr, host: Where) -> Option<Self> {
        (mr.state == MrState::Open).then(|| Self::from_any_mr(mr, host))
    }

    /// `mr` as a row, whatever its state. What only a list answers (comments, threads) is left empty, and its size
    /// comes later.
    pub(crate) fn from_any_mr(mr: &super::Mr, host: Where) -> Self {
        Self {
            host,
            number: mr.number,
            project: mr.project.clone(),
            title: mr.title.clone(),
            description: mr.description.clone(),
            draft: mr.draft,
            web_url: mr.web_url.clone(),
            updated_at: mr.updated_at,
            created_at: mr.updated_at,
            source_branch: mr.source_branch.clone(),
            target_branch: mr.target_branch.clone(),
            conflicts: mr.conflicts,
            author: mr.author.username.clone(),
            author_name: mr.author.name.clone(),
            approved: mr.approvals.approved,
            approved_by: mr.approvals.approved_by.iter().map(|u| u.username.clone()).collect(),
            approvals_left: Some(mr.approvals.approvals_left),
            reviewers: vec![],
            merge_verdict: mr.merge_verdict,
            pipeline: mr.pipeline.as_ref().map(|p| p.status),
            head: Some(mr.refs.head.clone()),
            size: None,
            unresolved: 0,
            labels: mr.labels.clone(),
            notes: 0,
            commenters: vec![],
            reason: None,
            worktree: None,
        }
    }

    pub(crate) fn approved_by_me(&self, me: &Me) -> bool {
        self.approved_by.iter().any(|who| me.is(who))
    }

    pub(crate) fn my_state(&self, me: &Me) -> Option<ReviewState> {
        self.reviewers.iter().find(|r| me.is(&r.username)).map(|r| r.state)
    }

    fn reviewed_by(&self, me: &Me) -> bool {
        matches!(self.my_state(me), Some(ReviewState::Approved | ReviewState::Reviewed))
    }

    pub(crate) fn key(&self) -> MrKey {
        MrKey { host: self.host.clone(), ..MrKey::new(self.project.clone(), self.number) }
    }

    /// Its MR at the head it was listed at, while it has no size yet.
    pub(crate) fn awaiting_size(&self) -> Option<MrHead> {
        if self.size.is_some() {
            return None;
        }
        Some(MrHead { key: self.key(), head: self.head.clone()? })
    }

    /// The row with the size `size_of` gives for its MR at its head, while it has none.
    pub(crate) fn sized(self, size_of: impl FnOnce(MrHead) -> Option<Size>) -> Self {
        let size = self.size.or_else(|| self.awaiting_size().and_then(size_of));
        Self { size, ..self }
    }

    /// `!42 title` on a forge of `kind`; a worktree has no number to read.
    pub(crate) fn label(&self, kind: Kind) -> String {
        if self.key().is_local() { self.title.clone() } else { format!("{} {}", kind.reference(self.number), self.title) }
    }
}

impl Queue {
    /// The key of every MR the forge listed, all of them open.
    pub(crate) fn listed(&self) -> impl Iterator<Item = MrKey> + '_ {
        self.lists().map(QueueMr::key)
    }

    /// The queue of `scope` as `cache` last held it, its rows on `host`: the session that wrote it may have started
    /// on another host than this one.
    pub(crate) fn cached(cache: &Cache, scope: Option<&ProjectPath>, host: &Where) -> Option<Self> {
        cache.read_entry(&keys::queue(scope)).map(|entry: crate::cache::Entry<Self>| entry.value.moved_to(host))
    }

    /// Every MR the forge listed, once each, in the order of its lists.
    pub(crate) fn rows(&self) -> Vec<QueueMr> {
        let mut seen = HashSet::new();
        self.lists().filter(|mr| seen.insert(mr.key())).cloned().collect()
    }

    fn lists(&self) -> impl Iterator<Item = &QueueMr> {
        self.review_requested.iter().chain(&self.authored).chain(&self.assigned).chain(&self.open)
    }

    /// The queue and every row marked as coming from `host`, so opening one reaches the right forge.
    pub(crate) fn on_host(self, host: &Host) -> Self {
        self.moved_to(&Where::Other(host.clone()))
    }

    fn moved_to(self, host: &Where) -> Self {
        let rows = self.map_rows(|mr| QueueMr { host: host.clone(), ..mr });
        Self { host: host.clone(), ..rows }
    }

    /// Every row of every list through `change`.
    pub(crate) fn map_rows(self, change: impl Fn(QueueMr) -> QueueMr) -> Self {
        let each = |rows: Vec<QueueMr>| rows.into_iter().map(&change).collect();
        Self {
            review_requested: each(self.review_requested),
            authored: each(self.authored),
            assigned: each(self.assigned),
            open: each(self.open),
            ..self
        }
    }

    /// The sections as the forge sorted them, before any "needs me" rule.
    #[cfg(test)]
    pub(crate) fn sections(&self, watch_labels: &[String]) -> Sections {
        self.sections_with(watch_labels, &Rules::disabled(), Utc::now())
    }

    /// The sections, then the "needs me" rules: what does not need me leaves To review, Watching
    /// and Open for Other (a draft for Drafts), and what others already review sorts last.
    pub(crate) fn sections_with(&self, watch_labels: &[String], rules: &Rules, now: DateTime<Utc>) -> Sections {
        let sorted = self.forge_sections(watch_labels);
        if !rules.enabled {
            return sorted;
        }
        let judged = |rows: Vec<QueueMr>| -> Vec<QueueMr> {
            rows.into_iter().map(|mr| QueueMr { reason: rules::judge(&mr, &self.me, now, rules), ..mr }).collect()
        };
        let mut other = Vec::new();
        let mut drafts = judged(sorted.drafts);
        let mut keep = |rows: Vec<QueueMr>| -> Vec<QueueMr> {
            let (moved, kept): (Vec<_>, Vec<_>) =
                judged(rows).into_iter().partition(|mr| mr.reason.as_ref().is_some_and(Reason::moves_out));
            for mr in moved {
                if mr.reason == Some(Reason::Draft) { drafts.push(mr) } else { other.push(mr) }
            }
            kept
        };
        let to_review = keep(sorted.to_review);
        let watching = keep(sorted.watching);
        let open = keep(sorted.open);
        other.sort_by_key(|mr| std::cmp::Reverse(mr.updated_at));
        Sections { to_review, watching, open, drafts, other, ..sorted }
    }

    fn forge_sections(&self, watch_labels: &[String]) -> Sections {
        let me = &self.me;
        let in_scope = |mr: &&QueueMr| self.project.as_ref().is_none_or(|p| &mr.project == p);
        let (done, to_review): (Vec<_>, Vec<_>) = self.review_requested.iter().filter(in_scope).cloned().partition(|mr| mr.reviewed_by(me));
        let mine: Vec<QueueMr> = self.authored.iter().filter(in_scope).cloned().collect();
        let mut seen: HashSet<MrKey> = to_review.iter().chain(&mine).chain(&done).map(QueueMr::key).collect();
        let labelled = self.review_requested.iter().chain(&self.authored).filter(|mr| mr.labels.iter().any(|l| watch_labels.contains(l)));
        let watching: Vec<QueueMr> =
            self.assigned.iter().chain(labelled).filter(in_scope).filter(|mr| seen.insert(mr.key())).cloned().collect();
        let open: Vec<QueueMr> = self.open.iter().filter(|mr| seen.insert(mr.key())).cloned().collect();
        let (watching_drafts, watching): (Vec<_>, Vec<_>) = watching.into_iter().partition(|mr| mr.draft);
        let (open_drafts, open): (Vec<_>, Vec<_>) = open.into_iter().partition(|mr| mr.draft);
        let drafts = watching_drafts.into_iter().chain(open_drafts).collect();
        Sections {
            to_review,
            mine,
            watching,
            open,
            drafts,
            done,
            lacks_open: self.lacks_open,
            cuts_open: self.cuts_open,
            ..Sections::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::gitlab::fixture;

    fn queue() -> Queue {
        fixture::queue(include_str!("gitlab/fixtures/queue.json"))
    }

    fn scoped() -> Queue {
        fixture::queue_in(include_str!("gitlab/fixtures/queue_scoped.json"), "acme/widgets")
    }

    fn day(d: u32) -> DateTime<Utc> {
        use chrono::TimeZone;
        Utc.with_ymd_and_hms(2026, 9, d, 12, 0, 0).unwrap()
    }

    fn numbers(rows: &[QueueMr]) -> Vec<u64> {
        rows.iter().map(|mr| mr.number).collect()
    }

    fn reasons(rows: &[QueueMr]) -> Vec<String> {
        rows.iter().map(|mr| mr.reason.as_ref().map_or_else(|| "-".to_owned(), ToString::to_string)).collect()
    }

    /// The scoped fixture with the Open MRs changed by `change`, judged on 23 September.
    fn judged(change: impl Fn(QueueMr) -> QueueMr) -> Sections {
        let queue = scoped();
        let open = queue.open.into_iter().map(&change).collect();
        Queue { open, ..scoped() }.sections_with(&[], &Rules::default(), day(23))
    }

    #[test]
    fn rows_list_an_mr_in_two_lists_once() {
        let queue = queue();
        assert_ne!(queue.authored, [], "the fixture needs MRs of mine to list twice");
        let twice = Queue { open: queue.open.iter().chain(&queue.authored).cloned().collect(), ..queue.clone() };
        assert_eq!(numbers(&twice.rows()), numbers(&queue.rows()));
    }

    #[test]
    fn with_nothing_to_say_the_rules_change_nothing() {
        let plain = scoped().sections(&[]);
        let ruled = scoped().sections_with(&[], &Rules::default(), day(23));
        assert_eq!(numbers(&ruled.open), numbers(&plain.open));
        assert_eq!(numbers(&ruled.to_review), numbers(&plain.to_review));
        assert_eq!(ruled.other, [] as [QueueMr; 0]);
        assert_eq!(reasons(&ruled.drafts), ["draft"], "a draft says why it waits apart");
    }

    #[test]
    fn stale_failed_and_approved_mrs_leave_open_for_other_with_their_reason() {
        let stale = judged(|mr| if mr.number == 51 { QueueMr { updated_at: day(1), ..mr } } else { mr });
        assert_eq!(numbers(&stale.open), [] as [u64; 0]);
        assert_eq!((numbers(&stale.other), reasons(&stale.other)), (vec![51], vec!["stale 22d".to_owned()]));
        let failed = judged(|mr| if mr.number == 51 { QueueMr { pipeline: Some(PipelineStatus::Failed), ..mr } } else { mr });
        assert_eq!(reasons(&failed.other), ["pipeline failed"]);
        let approved =
            judged(|mr| if mr.number == 51 { QueueMr { approved_by: vec!["omar".into()], approvals_left: Some(0), ..mr } } else { mr });
        assert_eq!(reasons(&approved.other), ["1 approval, needs none"]);
    }

    #[test]
    fn what_others_review_stays_in_its_section_with_a_reason() {
        let reviewed = judged(|mr| QueueMr { notes: 5, commenters: vec![mr.author.clone(), "sam".into(), "kim".into()], ..mr });
        assert_eq!(numbers(&reviewed.open), [51]);
        assert_eq!(reasons(&reviewed.open), ["reviewed by 2"]);
        assert_eq!(reviewed.other, [] as [QueueMr; 0]);
    }

    #[test]
    fn a_draft_asking_me_joins_drafts_and_mine_never_moves() {
        let queue = scoped();
        let review_requested =
            queue.review_requested.into_iter().map(|mr| if mr.number == 42 { QueueMr { draft: true, ..mr } } else { mr }).collect();
        let authored =
            queue.authored.into_iter().map(|mr| QueueMr { updated_at: day(1), pipeline: Some(PipelineStatus::Failed), ..mr }).collect();
        let sections = Queue { review_requested, authored, ..scoped() }.sections_with(&[], &Rules::default(), day(23));
        assert!(numbers(&sections.drafts).contains(&42));
        assert!(!numbers(&sections.to_review).contains(&42));
        assert_eq!(numbers(&sections.mine), [41], "my own MR stays mine, stale and failed alike");
    }

    #[test]
    fn switched_off_the_forge_sections_come_back() {
        let off = Rules { enabled: false, ..Rules::default() };
        let queue = Queue { open: scoped().open.into_iter().map(|mr| QueueMr { updated_at: day(1), ..mr }).collect(), ..scoped() };
        let sections = queue.sections_with(&[], &off, day(23));
        assert_eq!(numbers(&sections.open), [51]);
        assert!(sections.other.is_empty() && sections.all().all(|mr| mr.reason.is_none()));
    }

    #[test]
    fn named_mrs_move_to_ready_when_they_still_need_me() {
        let sections = scoped().sections_with(&[], &Rules::default(), day(23));
        let named = [MrKey::new("acme/widgets", 51), MrKey::new("acme/widgets", 41), MrKey::new("acme/widgets", 40)];
        let ready = sections.with_ready(&named, vec![], &"nina".into(), &Rules::default(), day(23));
        assert_eq!(numbers(&ready.ready), [51], "open and someone else's: ready");
        assert!(!numbers(&ready.open).contains(&51), "never listed twice");
        assert_eq!(numbers(&ready.mine), [41], "mine stays mine");
        assert_eq!(numbers(&ready.done), [40], "already reviewed by me stays done");
    }

    #[test]
    fn ready_remembers_which_of_its_mrs_i_was_asked_to_review() {
        let sections = scoped().sections_with(&[], &Rules::default(), day(23));
        let asked = MrKey::new("acme/widgets", 42);
        assert!(sections.to_review.iter().any(|mr| mr.key() == asked));
        let named = [asked.clone(), MrKey::new("acme/widgets", 51)];
        let ready = sections.with_ready(&named, vec![], &"nina".into(), &Rules::default(), day(23));
        assert_eq!((ready.ready.len(), ready.ready_asked), (2, vec![asked]));
    }

    #[test]
    fn a_named_mr_the_rules_moved_out_stays_out_of_ready() {
        let queue = Queue {
            open: scoped().open.into_iter().map(|mr| QueueMr { pipeline: Some(PipelineStatus::Failed), ..mr }).collect(),
            ..scoped()
        };
        let sections = queue.sections_with(&[], &Rules::default(), day(23));
        let ready = sections.with_ready(&[MrKey::new("acme/widgets", 51)], vec![], &"nina".into(), &Rules::default(), day(23));
        assert_eq!(ready.ready, [] as [QueueMr; 0]);
        assert_eq!(reasons(&ready.other), ["pipeline failed"]);
    }

    #[test]
    fn named_mrs_outside_my_lists_join_ready_once_judged() {
        let sections = scoped().sections_with(&[], &Rules::default(), day(23));
        let outside = QueueMr { project: "acme/billing".into(), number: 9, author: "sam".into(), ..scoped().open[2].clone() };
        let failing = QueueMr { number: 10, pipeline: Some(PipelineStatus::Failed), ..outside.clone() };
        let unnamed = QueueMr { number: 11, ..outside.clone() };
        let named = [MrKey::new("acme/billing", 9), MrKey::new("acme/billing", 10)];
        let ready = sections.with_ready(&named, vec![outside, failing, unnamed], &"nina".into(), &Rules::default(), day(23));
        assert_eq!(numbers(&ready.ready), [9], "a failing one waits, an unnamed one never shows");
    }

    #[test]
    fn rows_from_another_host_carry_it_into_their_key() {
        let tagged = queue().on_host(&"github.com".into());
        let mr = &tagged.review_requested[0];
        assert_eq!(mr.key().host, Where::Other("github.com".into()));
        assert_ne!(mr.key(), queue().review_requested[0].key(), "the same number on two hosts is two MRs");
    }

    #[test]
    fn a_cached_queue_lands_on_the_host_it_is_read_for_whoever_wrote_it() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path().to_path_buf());
        let there = queue().on_host(&"github.com".into());
        cache.write_entry(&keys::queue(None), &queue()).unwrap();
        assert_eq!(Queue::cached(&cache, None, &there.host), Some(there.clone()), "written by a session on that host");
        cache.write_entry(&keys::queue(None), &there).unwrap();
        assert_eq!(Queue::cached(&cache, None, &Where::Main), Some(queue()), "written by a session on another host");
    }

    #[test]
    fn sections_mix_hosts_only_when_rows_come_from_two_of_them() {
        let here = queue().sections(&[]);
        assert!(!here.mixes_hosts());
        assert!(!queue().on_host(&"github.com".into()).sections(&[]).mixes_hosts(), "one other host alone is still one host");
        assert!(Sections::merge(vec![here, queue().on_host(&"github.com".into()).sections(&[])]).mixes_hosts());
        assert!(!Sections::default().mixes_hosts());
    }

    #[test]
    fn merged_sections_keep_every_host_newest_first() {
        let here = queue().sections(&[]);
        let there = queue().on_host(&"github.com".into()).sections(&[]);
        let merged = Sections::merge(vec![here.clone(), there]);
        assert_eq!(merged.to_review.len(), here.to_review.len() * 2);
        assert!(merged.mine.windows(2).all(|w| w[0].updated_at >= w[1].updated_at));
        assert_eq!(merged.to_review.iter().filter(|mr| !mr.host.is_main()).count(), here.to_review.len());
    }

    fn mention(id: u64, mr: QueueMr, state: MrState) -> Mention {
        Mention { id: crate::forge::MentionId(id), mr, state, note: None }
    }

    #[test]
    fn mentions_on_mrs_finished_two_weeks_ago_are_dropped() {
        let row = |updated: u32| QueueMr { number: u64::from(updated), updated_at: day(updated), ..queue().authored[0].clone() };
        let mentions = vec![mention(1, row(1), MrState::Open), mention(2, row(10), MrState::Merged), mention(3, row(2), MrState::Closed)];
        let kept = Sections::default().with_mentions(mentions, day(23));
        assert_eq!(kept.mentions.iter().map(|m| m.id.0).collect::<Vec<_>>(), [1, 2], "an open one stays however old");
    }

    #[test]
    fn mentions_list_once_each_mr_no_section_holds() {
        let sections = queue().sections(&[]);
        let listed = sections.to_review[0].clone();
        let outside = |number, updated| QueueMr { number, updated_at: day(updated), ..listed.clone() };
        let mentions = vec![
            mention(1, listed.clone(), MrState::Open),
            mention(2, outside(90, 1), MrState::Merged),
            mention(3, outside(91, 5), MrState::Open),
            mention(4, outside(90, 1), MrState::Merged),
        ];
        let sections = sections.with_mentions(mentions, day(6));
        assert_eq!(numbers(&sections.mentioned_outside().into_iter().cloned().collect::<Vec<_>>()), [91, 90], "newest first, never twice");
    }

    fn without_sizes() -> Sections {
        let sections = queue().sections(&[]);
        let drop_size = |rows: Vec<QueueMr>| rows.into_iter().map(|mr| QueueMr { size: None, ..mr }).collect();
        Sections { to_review: drop_size(sections.to_review), done: drop_size(sections.done), ..sections }
    }

    fn sizes_of(rows: &[QueueMr]) -> Vec<Option<u32>> {
        rows.iter().map(|mr| mr.size.map(Size::lines)).collect()
    }

    fn at(number: u64, head: &str) -> MrHead {
        MrHead { key: MrKey::new("acme/widgets", number), head: head.into() }
    }

    const SMALL: Size = Size { additions: 2, deletions: 1, files: 1 };

    #[test]
    fn only_rows_listed_at_a_head_without_a_size_wait_on_one() {
        let sections = Sections { watching: vec![QueueMr { head: None, ..without_sizes().watching[0].clone() }], ..without_sizes() };
        assert_eq!(sections.awaiting_sizes(), [at(42, "c0ffee42"), at(40, "c0ffee40")], "41 is sized, 35 has no head");
    }

    #[test]
    fn a_size_counted_at_another_head_leaves_the_row_waiting() {
        let sizes = [SizeAt { mr: at(42, "c0ffee42"), size: SMALL }, SizeAt { mr: at(40, "beef"), size: SMALL }];
        let sections = without_sizes().with_sizes(&sizes);
        assert_eq!((sizes_of(&sections.to_review), sizes_of(&sections.done)), (vec![Some(3)], vec![None]));
    }

    #[test]
    fn a_row_keeps_its_upper_case_pipeline_in_json_and_reads_back_from_an_old_cache() {
        let row = QueueMr { pipeline: Some(PipelineStatus::Failed), ..queue().authored[0].clone() };
        let saved = serde_json::to_value(&row).unwrap();
        assert_eq!(saved["pipeline"], "FAILED");
        assert_eq!(serde_json::from_value::<QueueMr>(saved).unwrap(), row);
    }

    fn ends(has_next_page: bool, cursor: Option<usize>) -> PageInfo {
        PageInfo { has_next_page, end_cursor: cursor.map(|at| at.to_string()) }
    }

    #[tokio::test]
    async fn a_page_that_lacks_an_mr_or_does_not_say_where_it_ends_cuts_the_list() {
        for (lacks_some, end, is_cut) in [
            (false, Some(ends(false, None)), false),
            (true, Some(ends(false, None)), true),
            (false, Some(ends(true, None)), true),
            (false, None, true),
        ] {
            let page = std::cell::RefCell::new(Some(OpenPage { mrs: vec![], lacks_some, end }));
            let open = OpenMrs::read(|_| std::future::ready(Ok(page.take().unwrap()))).await.unwrap();
            assert_eq!(open.is_cut, is_cut);
        }
    }

    #[test]
    fn a_cut_list_of_open_mrs_is_known_as_such_in_the_sections_of_one_host_and_of_several() {
        let cut = Queue { cuts_open: true, ..queue() }.sections(&[]);
        assert!(!cut.has_every_open_mr());
        assert!(!Sections::merge(vec![Sections::default(), cut]).has_every_open_mr());
    }

    /// A project of as many full pages as `pages`, whose page `fails` does not load: what is read of it, and how many MRs.
    async fn read_pages(pages: usize, fails: Option<usize>) -> anyhow::Result<(usize, bool)> {
        let mr = queue().authored[0].clone();
        let ask = |after: Option<String>| {
            let at: usize = after.map_or(0, |cursor| cursor.parse().unwrap());
            let page = OpenPage { mrs: vec![mr.clone(); 100], lacks_some: false, end: Some(ends(at + 1 < pages, Some(at + 1))) };
            async move { if fails == Some(at) { Err(anyhow::anyhow!("no answer")) } else { Ok(page) } }
        };
        OpenMrs::read(ask).await.map(|open| (open.mrs.len(), open.is_cut))
    }

    #[tokio::test]
    async fn the_open_mrs_are_read_page_after_page_up_to_a_few_and_say_when_some_are_left() {
        assert_eq!(read_pages(1, None).await.unwrap(), (100, false));
        assert_eq!(read_pages(MOST_OPEN_PAGES, None).await.unwrap(), (300, false));
        assert_eq!(read_pages(MOST_OPEN_PAGES + 1, None).await.unwrap(), (300, true));
    }

    #[tokio::test]
    async fn a_page_that_fails_cuts_the_list_there_and_a_first_one_that_fails_is_an_error() {
        assert_eq!(read_pages(3, Some(1)).await.unwrap(), (100, true));
        assert!(read_pages(3, Some(0)).await.is_err());
    }
}

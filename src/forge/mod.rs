//! The seam between the app and the forge that hosts the code: one neutral model, one enum that
//! sends each call to the backend of the host.
mod budget;
pub(crate) mod checks;
mod downloads;
pub(crate) mod github;
pub(crate) mod gitlab;
mod http;
mod identity;
pub(crate) mod image;
pub(crate) mod local;
mod model;
mod queue;
pub(crate) mod rules;

pub(crate) use budget::RateLimit;
pub(crate) use identity::{Identities, Me, Renamed};
pub(crate) use model::{
    Applicable, Approval, ApprovalChange, Approvals, AutoMerge, ClosingIssues, Commit, CommitMessage, Coverage, Deployment, DiffFile,
    Discussion, Draft, Emoji, FileCoverage, FileKind, HeldDraftId, Host, Issue, JobId, JobReport, JobReports, LeftOut, LeftPrecision,
    LineCoverage, LineRef, Mention, MentionId, MergeMethod, MergePlan, MergeVerdict, MergeableNow, MergedCoverage, Mr, MrKey, MrState,
    NewDraft, NoCoverage, Note, NoteId, NoteKind, NoteLines, ONLY_MINE, Pipeline, PipelineStatus, Position, ProjectId, ProjectPath,
    Reaction, ReactionChange, Readiness, Refs, ReviewKind, Sha, Side, Standing, Suggestion, SuggestionId, SuggestionSpan, ThreadId, Title,
    User, Where, approvals_in_words, tally, toggled,
};
pub(crate) use queue::{
    Fetched, FoundMr, MrHead, OpenMrs, Queue, QueueMr, ReviewState, ReviewerState, Sections, Size, SizeAt, WorktreeRow,
};

use crate::auth::Credentials;
use crate::config::Config;
use anyhow::{Context, Result};
use mrk::link::LinkBase;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use url::Url;

/// The longest all the coverage reports of an MR may take to load.
const COVERAGE_TIMEOUT: Duration = Duration::from_secs(60);

/// Which forge a host runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    #[default]
    GitLab,
    GitHub,
    /// A worktree on this machine: the config cannot name it, only `revu local` starts it.
    #[serde(skip)]
    Local,
}

impl Kind {
    /// `github.com` is GitHub, anything else GitLab, unless `[hosts."<host>"] forge` says otherwise.
    pub(crate) fn for_host(host: &str, config: &Config) -> Self {
        let named = config.hosts.get(host).and_then(|h| h.forge);
        named.unwrap_or(if host == "github.com" { Kind::GitHub } else { Kind::GitLab })
    }

    /// How MR `number` is named on this forge: `!42`, or `#42` on GitHub.
    pub(crate) fn reference(self, number: u64) -> String {
        format!("{}{number}", self.sigil())
    }

    /// What goes between a project and a number: `group/project!42`, `owner/repo#42`.
    fn sigil(self) -> char {
        match self {
            Kind::GitLab | Kind::Local => '!',
            Kind::GitHub => '#',
        }
    }

    /// `title` as the reader edits it: without the draft marker GitLab writes in it.
    pub(crate) fn bare_title(self, title: &str) -> &str {
        match self {
            Kind::GitLab => gitlab::bare_title(title),
            Kind::GitHub | Kind::Local => title,
        }
    }

    /// Whether a note takes any emoji, or only the eight both forges share.
    pub(crate) fn any_emoji(self) -> bool {
        match self {
            Kind::GitLab => true,
            Kind::GitHub | Kind::Local => false,
        }
    }

    /// Where the forge reads which lines a suggestion replaces; GitHub is only known to read a plain block.
    pub(crate) fn suggestion_span(self) -> SuggestionSpan {
        match self {
            Kind::GitLab | Kind::Local => SuggestionSpan::InBlock,
            Kind::GitHub => SuggestionSpan::LinesOfNote,
        }
    }

    /// Whether this forge says how many approvals are missing; GitHub only says that some are.
    pub(crate) fn left_precision(self) -> LeftPrecision {
        match self {
            Kind::GitLab | Kind::Local => LeftPrecision::Exact,
            Kind::GitHub => LeftPrecision::AtLeast,
        }
    }

    /// The web page of one diff line: the MR's page, scrolled to the line.
    pub(crate) fn line_url(self, web_url: &str, path: &str, line: LineRef) -> String {
        match self {
            Kind::GitLab => gitlab::line_url(web_url, path, line),
            Kind::GitHub => github::line_url(web_url, path, line),
            Kind::Local => web_url.to_owned(),
        }
    }

    /// The web page of `note` on the MR at `mr_url`: the MR's page, scrolled to the note.
    pub(crate) fn note_url(self, mr_url: &str, note: &Note) -> String {
        match self {
            Kind::GitLab => gitlab::note_url(mr_url, note),
            Kind::GitHub => github::note_url(mr_url, note),
            Kind::Local => mr_url.to_owned(),
        }
    }

    /// The ref origin keeps MR `number`'s head under, a fork's branch included; a local diff has none.
    pub(crate) fn head_ref(self, number: u64) -> Option<String> {
        match self {
            Kind::GitLab => Some(gitlab::head_ref(number)),
            Kind::GitHub => Some(github::head_ref(number)),
            Kind::Local => None,
        }
    }

    /// Where the relative links of a note on the MR at `mr_url` lead, as the forge's page reads them:
    /// GitLab writes uploads relative to `project_url`, any other `/path` relative to the host.
    pub(crate) fn link_base(self, mr_url: &str, project_url: &str) -> Option<LinkBase> {
        let page = LinkBase::new(mr_url);
        let base = match self {
            Kind::GitLab => page.and_then(|base| base.rooted_at(gitlab::UPLOADS, project_url)),
            Kind::GitHub => page,
            Kind::Local => return None,
        };
        base.inspect_err(|error| tracing::warn!("relative links of {mr_url} stay text: {error}")).ok()
    }

    /// The web page `target`, a link in a note on the MR at `mr_url`, opens, by the rules of [`Kind::link_base`]:
    /// GitLab's uploads under `project_url`, anything else as a browser on the MR's page reads it.
    /// None when it leads to no `http` or `https` page.
    pub(crate) fn link_url(self, mr_url: &str, project_url: &str, target: &str) -> Option<String> {
        let upload = match self {
            Kind::GitLab => gitlab::upload_url(project_url, target),
            Kind::GitHub | Kind::Local => None,
        };
        let resolved = match upload {
            Some(url) => Url::parse(&url),
            None => Url::parse(target).or_else(|_| Url::parse(mr_url).and_then(|page| page.join(target))),
        };
        resolved.ok().filter(|url| matches!(url.scheme(), "http" | "https")).map(String::from)
    }
}

/// The forge does not have what was asked, an MR or its project; it answers the same for one the token cannot see.
/// Set by the calls that read or post on an MR as a whole: a 404 on a note, a draft or a thread means that one is gone.
/// `ctx::with_host_hint` adds why this host was asked.
#[derive(Debug)]
pub(crate) struct NotFound {
    /// `acme/widgets!42`, or the project alone.
    what: String,
    host: String,
}

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} was not found on {}", self.what, self.host)
    }
}

impl std::error::Error for NotFound {}

/// The hosts a merged queue draws from: the one `revu` started with, and the others. Tells which
/// forge an MR's host runs, and the short tag its row carries once there is more than one host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hosts {
    pub(crate) main: (String, Kind),
    pub(crate) others: Vec<(String, Kind)>,
}

impl Hosts {
    /// How a toast or a pane's title names `key`: `!42`, or `#42` on GitHub.
    pub(crate) fn reference(&self, key: &MrKey) -> String {
        self.kind_of(key).reference(key.number)
    }

    #[cfg(test)]
    pub(crate) fn one(host: &str, kind: Kind) -> Self {
        Self { main: (host.to_owned(), kind), others: vec![] }
    }

    pub(crate) fn kind_of(&self, key: &MrKey) -> Kind {
        match &key.host {
            Where::Main => self.main.1,
            Where::Other(host) => self.others.iter().find(|(name, _)| name == host.as_str()).map_or(self.main.1, |(_, kind)| *kind),
            Where::Local => Kind::Local,
        }
    }

    /// Which of these hosts `host` is, whatever its case; `None` for one revu holds no token of.
    pub(crate) fn where_is(&self, host: &Host) -> Option<Where> {
        let is_it = |name: &str| name.eq_ignore_ascii_case(host.as_str());
        if is_it(&self.main.0) {
            return Some(Where::Main);
        }
        self.others.iter().find(|(name, _)| is_it(name)).and_then(|(name, _)| Host::parse(name)).map(Where::Other)
    }

    /// `gitlab`, `github`: the first name of the host `key` lives on. Callers show it only when
    /// the rows on screen come from several hosts (`Sections::mixes_hosts`).
    pub(crate) fn tag(&self, key: &MrKey) -> Option<String> {
        let host = key.host.name().unwrap_or(&self.main.0);
        host.split('.').next().map(str::to_owned)
    }
}

/// A connected forge. Every method takes and returns the neutral model.
#[derive(Clone, Debug)]
pub(crate) enum Forge {
    GitLab(gitlab::Client),
    GitHub(github::Client),
    /// Its calls are boxed in each arm: they hold whole diffs, and every caller's future would carry them.
    Local(local::Client),
}

impl Forge {
    /// The backend for `kind`, speaking to `credentials.host` only.
    pub(crate) fn connect(kind: Kind, credentials: &Credentials) -> Result<Self> {
        match kind {
            Kind::GitLab => Ok(Forge::GitLab(gitlab::Client::new(credentials)?)),
            Kind::GitHub => Ok(Forge::GitHub(github::Client::new(credentials)?)),
            Kind::Local => anyhow::bail!("a local diff connects to no host"),
        }
    }

    pub(crate) fn kind(&self) -> Kind {
        match self {
            Forge::GitLab(_) => Kind::GitLab,
            Forge::GitHub(_) => Kind::GitHub,
            Forge::Local(_) => Kind::Local,
        }
    }

    pub(crate) fn host(&self) -> &str {
        match self {
            Forge::GitLab(client) => client.host(),
            Forge::GitHub(client) => client.host(),
            Forge::Local(_) => local::HOST,
        }
    }

    /// `answer` to a call about the MR `key`, where the forge saying it is not there becomes a `NotFound` naming it.
    fn found_mr<T>(&self, key: &MrKey, answer: Result<T>) -> Result<T> {
        self.found(|| format!("{}{}", key.project, self.kind().reference(key.number)), answer)
    }

    /// `answer`, where the forge saying `what` is not there becomes a `NotFound` naming it and the host.
    fn found<T>(&self, what: impl FnOnce() -> String, answer: Result<T>) -> Result<T> {
        answer.map_err(|err| if http::is_missing(&err) { NotFound { what: what(), host: self.host().to_owned() }.into() } else { err })
    }

    pub(crate) async fn me(&self) -> Result<User> {
        match self {
            Forge::GitLab(client) => client.me().await,
            Forge::GitHub(client) => client.me().await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Every MR waiting on me; with `project`, only that project's, plus all its other open MRs.
    /// Only my own lists can fail it: the project's open MRs that do not load come back as `missing`.
    pub(crate) async fn queue(&self, project: Option<&ProjectPath>) -> Result<Fetched> {
        match self {
            Forge::GitLab(client) => client.queue(project).await,
            Forge::GitHub(client) => client.queue(project).await,
            Forge::Local(client) => Box::pin(client.queue()).await,
        }
    }

    /// The size of each of `mrs`, all on this host, at its head now, for the rows the queue shows without one.
    /// GitLab's lists never carry one; GitHub's do, so only the rows read one by one (pins, the ready command's) ask.
    pub(crate) async fn sizes(&self, mrs: &[MrKey]) -> Result<Vec<SizeAt>> {
        match self {
            Forge::GitLab(client) => client.sizes(mrs).await,
            Forge::GitHub(client) => client.sizes(mrs).await,
            Forge::Local(_) => Ok(vec![]),
        }
    }

    /// Where someone mentioned me or wrote to me on an MR, still pending; GitHub has none yet.
    pub(crate) async fn mentions(&self) -> Result<Vec<Mention>> {
        match self {
            Forge::GitLab(client) => client.mentions().await,
            Forge::GitHub(_) | Forge::Local(_) => Ok(vec![]),
        }
    }

    /// The merged and closed MRs of `project` whose title holds `words`, at most [`MOST_FOUND`] of a kind; with none,
    /// those of every project I took part in. In no order, and one may come twice.
    pub(crate) async fn finished_titled(&self, project: Option<&ProjectPath>, words: &str) -> Result<Vec<FoundMr>> {
        match self {
            Forge::GitLab(client) => client.finished_titled(project, words).await,
            Forge::GitHub(client) => client.finished_titled(project, words).await,
            Forge::Local(_) => Ok(vec![]),
        }
    }

    /// Marks each mention done; one already done, or gone, is no error.
    pub(crate) async fn mark_done(&self, ids: &[MentionId]) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.mark_done(ids).await,
            Forge::GitHub(_) | Forge::Local(_) => Ok(()),
        }
    }

    /// The path of a project the user named by its numeric id (`123!42`).
    pub(crate) async fn project_path(&self, id: ProjectId) -> Result<ProjectPath> {
        let path = match self {
            Forge::GitLab(client) => client.project_path(id).await,
            Forge::GitHub(client) => client.project_path(id).await,
            Forge::Local(_) => local::forge_only(),
        };
        self.found(|| format!("project {id}"), path)
    }

    /// The open MR whose source is `branch`, if any.
    pub(crate) async fn mr_for_branch(&self, project: &ProjectPath, branch: &str) -> Result<Option<u64>> {
        let number = match self {
            Forge::GitLab(client) => client.mr_for_branch(project, branch).await,
            Forge::GitHub(client) => client.mr_for_branch(project, branch).await,
            Forge::Local(_) => Ok(None),
        };
        self.found(|| project.to_string(), number)
    }

    pub(crate) async fn mr(&self, key: &MrKey) -> Result<Mr> {
        let mr = match self {
            Forge::GitLab(client) => client.mr(key).await,
            Forge::GitHub(client) => client.mr(key).await,
            Forge::Local(client) => Box::pin(client.mr(key)).await,
        };
        self.found_mr(key, mr)
    }

    /// Requests left and any rate-limit wait, as the last answers said.
    pub(crate) fn rate(&self) -> RateLimit {
        match self {
            Forge::GitLab(client) => client.rate(),
            Forge::GitHub(client) => client.rate(),
            Forge::Local(_) => RateLimit::default(),
        }
    }

    /// The whole file `path` at commit `sha`, for the context around a hunk; code shown for review, so its hidden
    /// characters show as markers (`sanitize::code`).
    pub(crate) async fn file(&self, key: &MrKey, path: &str, sha: &Sha) -> Result<String> {
        let raw = match self {
            Forge::GitLab(client) => client.file(&key.project, path, sha.as_str()).await,
            Forge::GitHub(client) => client.file(&key.project, path, sha.as_str()).await,
            Forge::Local(client) => Box::pin(client.file(key, path, sha)).await,
        };
        Ok(crate::sanitize::code(&raw?).into_owned())
    }

    /// The bytes of a picture a note of `key` points at, `url` as the note wrote it. Links off
    /// the forge are refused, and a slow one gives up after [`image::TIMEOUT`].
    pub(crate) async fn image(&self, key: &MrKey, url: &str) -> Result<Vec<u8>> {
        let fetch = async {
            match self {
                Forge::GitLab(client) => client.image(&key.project, url).await,
                Forge::GitHub(client) => client.image(url).await,
                Forge::Local(_) => local::forge_only(),
            }
        };
        tokio::time::timeout(image::TIMEOUT, fetch).await.map_err(|_elapsed| anyhow::anyhow!("timed out"))?
    }

    /// Commits `suggestion` on the MR's source branch `branch`.
    pub(crate) async fn apply(&self, key: &MrKey, branch: &str, suggestion: &Suggestion) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.apply(suggestion).await,
            Forge::GitHub(client) => client.apply(key, branch, suggestion).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// The CI run of the MR's head commit `head`; `None` when nothing ran on it.
    pub(crate) async fn checks(&self, key: &MrKey, head: &Sha) -> Result<Option<checks::Checks>> {
        match self {
            Forge::GitLab(client) => client.checks(key).await,
            Forge::GitHub(client) => client.checks(key, head.as_str()).await,
            Forge::Local(_) => Ok(None),
        }
    }

    /// What the tests of the MR's newest pipeline ran of its changed `files`, read at `refs`; else why that is not known.
    /// Never a guess: nothing is given unless that pipeline ran on this head and passed.
    /// `known` are reports read before for the same files, which are not downloaded again.
    pub(crate) async fn coverage(
        &self,
        key: &MrKey,
        refs: &Refs,
        files: &[DiffFile],
        known: &JobReports,
    ) -> Result<Result<MergedCoverage, NoCoverage>> {
        let read = match self {
            Forge::GitLab(client) => tokio::time::timeout(COVERAGE_TIMEOUT, client.coverage(key, refs, files, known)).await,
            Forge::GitHub(_) | Forge::Local(_) => Ok(Err(NoCoverage::Unsupported(self.kind()).into())),
        };
        match read.context("reading the coverage reports took too long")? {
            Ok(coverage) => Ok(Ok(coverage)),
            Err(err) => err.downcast::<NoCoverage>().map(Err),
        }
    }

    /// The commits of the MR, in the order they were made. GitHub stops at 250 of them.
    pub(crate) async fn commits(&self, key: &MrKey) -> Result<Vec<Commit>> {
        let commits = match self {
            Forge::GitLab(client) => client.commits(key).await,
            Forge::GitHub(client) => client.commits(key).await,
            Forge::Local(_) => local::forge_only(),
        };
        self.found_mr(key, commits)
    }

    /// What the commit `sha` of the MR's project changed, against its first parent: a merge commit shows what it brought
    /// in, the root commit adds every file. Code shown for review, like the MR's own diff, and it never changes.
    /// Both forges cut a huge commit without saying so: GitHub stops at 3000 files, GitLab at its diff limits.
    pub(crate) async fn commit_diff(&self, key: &MrKey, sha: &Sha) -> Result<Vec<DiffFile>> {
        let files = match self {
            Forge::GitLab(client) => client.commit_diff(&key.project, sha).await,
            Forge::GitHub(client) => client.commit_diff(&key.project, sha).await,
            Forge::Local(_) => local::forge_only(),
        };
        self.found(|| format!("commit {} of {}", sha.short(), key.project), files)
    }

    /// The issues merging the MR closes, as its forge's own tracker holds them.
    pub(crate) async fn closing_issues(&self, key: &MrKey) -> Result<ClosingIssues> {
        match self {
            Forge::GitLab(client) => Ok(ClosingIssues { readable: client.closing_issues(key).await?, some_unread: false }),
            Forge::GitHub(client) => client.closing_issues(key).await,
            Forge::Local(_) => Ok(ClosingIssues::default()),
        }
    }

    /// The review apps up for the MR of `branch`, each saying whether it runs `head`.
    pub(crate) async fn deployments(&self, key: &MrKey, branch: &str, head: &Sha) -> Result<Vec<Deployment>> {
        match self {
            Forge::GitLab(client) => client.deployments(key, branch, head.as_str()).await,
            Forge::GitHub(client) => client.deployments(key, branch, head.as_str()).await,
            Forge::Local(_) => Ok(vec![]),
        }
    }

    /// Which of the MRs `numbers` of `project` are merged or closed.
    pub(crate) async fn finished(&self, project: &ProjectPath, numbers: &[u64]) -> Result<Vec<u64>> {
        match self {
            Forge::GitLab(client) => client.finished(project, numbers).await,
            Forge::GitHub(client) => client.finished(project, numbers).await,
            Forge::Local(_) => Ok(vec![]),
        }
    }

    /// The MRs `numbers` of `project` with where each stands, in no order; one the forge does not have is left out.
    pub(crate) async fn numbered(&self, project: &ProjectPath, numbers: &[u64]) -> Result<Vec<FoundMr>> {
        match self {
            Forge::GitLab(client) => client.numbered(project, numbers).await,
            Forge::GitHub(client) => client.numbered(project, numbers).await,
            Forge::Local(_) => Ok(vec![]),
        }
    }

    pub(crate) async fn diffs(&self, key: &MrKey) -> Result<Vec<DiffFile>> {
        let diffs = match self {
            Forge::GitLab(client) => client.diffs(key).await,
            Forge::GitHub(client) => client.diffs(key).await,
            Forge::Local(client) => Box::pin(client.diffs(key)).await,
        };
        self.found_mr(key, diffs)
    }

    pub(crate) async fn discussions(&self, key: &MrKey) -> Result<Vec<Discussion>> {
        let discussions = match self {
            Forge::GitLab(client) => client.discussions(key).await,
            Forge::GitHub(client) => client.discussions(key).await,
            Forge::Local(_) => Ok(vec![]),
        };
        self.found_mr(key, discussions)
    }

    /// My unpublished notes on the MR; a worktree's are in revu's cache, not here.
    pub(crate) async fn drafts(&self, key: &MrKey) -> Result<Vec<Draft>> {
        let drafts = match self {
            Forge::GitLab(client) => client.drafts(key).await,
            Forge::GitHub(client) => client.drafts(key).await,
            Forge::Local(_) => local::forge_only(),
        };
        self.found_mr(key, drafts)
    }

    pub(crate) async fn create_draft(&self, key: &MrKey, draft: &NewDraft) -> Result<Draft> {
        match self {
            Forge::GitLab(client) => client.create_draft(key, draft).await,
            Forge::GitHub(client) => client.create_draft(key, draft).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Replaces the whole draft, position included.
    pub(crate) async fn update_draft(&self, key: &MrKey, id: HeldDraftId, draft: &NewDraft) -> Result<Draft> {
        match self {
            Forge::GitLab(client) => client.update_draft(key, id, draft).await,
            Forge::GitHub(client) => client.update_draft(key, id, draft).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    pub(crate) async fn delete_draft(&self, key: &MrKey, id: HeldDraftId) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.delete_draft(key, id).await,
            Forge::GitHub(client) => client.delete_draft(key, id).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Deletes `note`, a published one of mine; one already gone is no error.
    pub(crate) async fn delete_note(&self, key: &MrKey, note: &Note) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.delete_note(key, note.id).await,
            Forge::GitHub(client) => client.delete_note(key, note).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Replaces the text of `note`, a published one of mine; answers the text the forge now holds.
    pub(crate) async fn edit_note(&self, key: &MrKey, note: &Note, body: &str) -> Result<String> {
        match self {
            Forge::GitLab(client) => client.edit_note(key, note.id, body).await,
            Forge::GitHub(client) => client.edit_note(key, note, body).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Every draft of mine goes public as one review of `kind`; an error means nothing went public.
    pub(crate) async fn publish(&self, key: &MrKey, kind: ReviewKind) -> Result<Approval> {
        match self {
            Forge::GitLab(client) => client.publish(key, kind).await,
            Forge::GitHub(client) => client.publish(key, kind).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    pub(crate) async fn resolve(&self, key: &MrKey, discussion: &ThreadId, resolved: bool) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.resolve(key, discussion, resolved).await,
            Forge::GitHub(client) => client.resolve(discussion, resolved).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Approves the MR, or takes my approval back.
    pub(crate) async fn approve(&self, key: &MrKey, change: ApprovalChange) -> Result<()> {
        let approved = match self {
            Forge::GitLab(client) => client.approve(key, change).await,
            Forge::GitHub(client) => client.approve(key, change).await,
            Forge::Local(_) => local::forge_only(),
        };
        self.found_mr(key, approved)
    }

    /// Adds my `emoji` to `note`, or takes it off. The note must carry the forge's GraphQL id.
    pub(crate) async fn react(&self, note: &Note, emoji: Emoji, change: ReactionChange) -> Result<()> {
        let node = note.node.as_deref().context("this note cannot take reactions yet: refresh with r")?;
        match self {
            Forge::GitLab(client) => client.react(node, emoji, change).await,
            Forge::GitHub(client) => client.react(node, emoji, change).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Merges the MR as `plan` says, only while its head is still `head`: a push in between is refused.
    pub(crate) async fn merge(&self, key: &MrKey, head: &Sha, plan: MergePlan) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.merge(key, head.as_str(), plan).await,
            Forge::GitHub(client) => client.merge(key, head.as_str(), plan).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Asks the forge to merge the MR once its pipeline passes, or no longer.
    pub(crate) async fn auto_merge(&self, key: &MrKey, change: &AutoMerge) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.auto_merge(key, change).await,
            Forge::GitHub(client) => client.auto_merge(key, change).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Marks the MR a draft, or ready; one already there stays as it is.
    pub(crate) async fn set_readiness(&self, key: &MrKey, readiness: Readiness) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.set_readiness(key, readiness).await,
            Forge::GitHub(client) => client.set_readiness(key, readiness).await,
            Forge::Local(_) => local::forge_only(),
        }
    }

    /// Gives the MR a new title; it stays a draft, or ready, as `readiness` says.
    pub(crate) async fn set_title(&self, key: &MrKey, title: &Title, readiness: Readiness) -> Result<()> {
        let changed = match self {
            Forge::GitLab(client) => client.set_title(key, title, readiness).await,
            Forge::GitHub(client) => client.set_title(key, title).await,
            Forge::Local(_) => local::forge_only(),
        };
        self.found_mr(key, changed)
    }

    /// A public new thread, on a line when `position` is given.
    pub(crate) async fn comment(&self, key: &MrKey, body: &str, position: Option<&Position>) -> Result<Discussion> {
        let posted = match self {
            Forge::GitLab(client) => client.comment(key, body, position).await,
            Forge::GitHub(client) => client.comment(key, body, position).await,
            Forge::Local(_) => local::forge_only(),
        };
        self.found_mr(key, posted)
    }

    /// A public reply at the end of the thread `discussion`.
    pub(crate) async fn reply(&self, key: &MrKey, discussion: &ThreadId, body: &str) -> Result<()> {
        match self {
            Forge::GitLab(client) => client.reply(key, discussion, body).await,
            Forge::GitHub(client) => client.reply(key, discussion, body).await,
            Forge::Local(_) => local::forge_only(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Host;

    const GITLAB_MR: &str = "https://gitlab.com/acme/widgets/-/merge_requests/42";
    const GITLAB_PROJECT: &str = "https://gitlab.com/acme/widgets";
    const ATTACHMENT: &str = "https://github.com/user-attachments/assets/1f";

    #[test]
    fn each_forge_names_the_ref_it_keeps_an_mrs_head_under() {
        assert_eq!(Kind::GitLab.head_ref(42).as_deref(), Some("refs/merge-requests/42/head"));
        assert_eq!(Kind::GitHub.head_ref(42).as_deref(), Some("refs/pull/42/head"));
        assert_eq!(Kind::Local.head_ref(42), None);
    }

    #[test]
    fn only_gitlab_roots_uploads_under_the_project_and_a_bad_page_gives_no_base() {
        let (pr, project) = ("https://github.com/acme/gadgets/pull/7", "https://github.com/acme/gadgets");
        assert_eq!(Kind::GitHub.link_base(pr, project), LinkBase::new(pr).ok());
        assert_ne!(Kind::GitLab.link_base(pr, project), LinkBase::new(pr).ok());
        assert_eq!(Kind::GitLab.link_base("", project), None);
        assert_eq!(Kind::GitLab.link_base("https://gitlab.com/a/-/merge_requests/1", "javascript:x"), None);
        assert_eq!(Kind::Local.link_base(pr, project), None);
    }

    #[test]
    fn a_connected_forge_never_prints_its_token() {
        for (kind, host, token) in [(Kind::GitLab, "gitlab.com", "glpat-xxxx"), (Kind::GitHub, "github.com", "ghp_xxxx")] {
            let forge = Forge::connect(kind, &Credentials { host: host.into(), token: token.into() }).unwrap();
            let printed = format!("{forge:?}");
            assert!(!printed.contains(token), "{printed}");
        }
    }

    #[test]
    fn the_host_names_the_forge_unless_the_config_says_otherwise() {
        let config = Config::default();
        assert_eq!(Kind::for_host("github.com", &config), Kind::GitHub);
        assert_eq!(Kind::for_host("gitlab.com", &config), Kind::GitLab);
        assert_eq!(Kind::for_host("git.acme.dev", &config), Kind::GitLab);
        let config =
            Config { hosts: [("git.acme.dev".into(), Host { forge: Some(Kind::GitHub), ..Host::default() })].into(), ..Config::default() };
        assert_eq!(Kind::for_host("git.acme.dev", &config), Kind::GitHub);
    }

    #[test]
    fn each_kind_connects_its_own_backend() {
        let credentials = Credentials { host: "github.com".into(), token: "ghp_xxxx".into() };
        assert_eq!(Forge::connect(Kind::GitHub, &credentials).unwrap().kind(), Kind::GitHub);
        assert_eq!(Forge::connect(Kind::GitLab, &Credentials { host: "gitlab.com".into(), ..credentials }).unwrap().kind(), Kind::GitLab);
    }

    #[test]
    fn references_take_the_sigil_of_the_forge() {
        assert_eq!((Kind::GitLab.reference(42), Kind::GitHub.reference(42)), ("!42".to_owned(), "#42".to_owned()));
    }

    #[test]
    fn a_gitlab_upload_opens_under_the_project() {
        let link = Kind::GitLab.link_url(GITLAB_MR, GITLAB_PROJECT, "/uploads/ab12/chart.png");
        assert_eq!(link.as_deref(), Some("https://gitlab.com/acme/widgets/uploads/ab12/chart.png"));
    }

    #[test]
    fn a_root_relative_link_opens_on_the_host() {
        let link = Kind::GitLab.link_url(GITLAB_MR, GITLAB_PROJECT, "/-/project/7/uploads/ab12/c.png");
        assert_eq!(link.as_deref(), Some("https://gitlab.com/-/project/7/uploads/ab12/c.png"));
    }

    #[test]
    fn a_github_link_under_uploads_stays_on_the_host() {
        let link = Kind::GitHub.link_url("https://github.com/acme/widgets/pull/42", "https://github.com/acme/widgets", "/uploads/c.png");
        assert_eq!(link.as_deref(), Some("https://github.com/uploads/c.png"));
    }

    #[test]
    fn an_absolute_link_opens_as_written() {
        let link = Kind::GitHub.link_url("https://github.com/acme/widgets/pull/42", "https://github.com/acme/widgets", ATTACHMENT);
        assert_eq!(link.as_deref(), Some(ATTACHMENT));
    }

    #[test]
    fn an_absolute_link_opens_even_when_the_mr_has_no_page() {
        assert_eq!(Kind::Local.link_url("", "", ATTACHMENT).as_deref(), Some(ATTACHMENT));
    }

    #[test]
    fn a_link_to_no_web_page_opens_nothing() {
        assert_eq!(Kind::GitLab.link_url(GITLAB_MR, GITLAB_PROJECT, "javascript:alert(1)"), None);
    }

    #[test]
    fn hosts_say_which_forge_an_mr_lives_on_and_name_its_host() {
        let alone = Hosts::one("gitlab.com", Kind::GitLab);
        let key = MrKey::new("acme/widgets", 42);
        assert_eq!((alone.kind_of(&key), alone.tag(&key).as_deref()), (Kind::GitLab, Some("gitlab")));
        let both = Hosts { others: vec![("github.com".into(), Kind::GitHub)], ..alone };
        let there = MrKey { host: Where::Other("github.com".into()), ..key.clone() };
        assert_eq!((both.kind_of(&there), both.tag(&there).as_deref()), (Kind::GitHub, Some("github")));
        assert_eq!((both.kind_of(&key), both.tag(&key).as_deref()), (Kind::GitLab, Some("gitlab")));
    }
}

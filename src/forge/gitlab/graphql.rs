//! The queue in two calls, three when scoped to a project, all in parallel. Wire shapes stay
//! private; callers get `Fetched`, its `Queue` and their `Sections`.
//! GitLab refuses a query scoring over 250 (200 without a token). Its `queryComplexity` scored, in December 2026: the
//! MRs asking me 169, with the fields the "needs me" rules read; mine 80, which skip them; a page of a project's open MRs 114;
//! whether GitLab would merge mine 21. Each call stays under the limit, one query for all would not.
//! No list asks for sizes: GitLab counts an MR's changed lines with one Gitaly call per MR, one after
//! another, so a list of a hundred takes minutes or gives up. `Client::sizes` counts a few MRs at a time apart.
//! Whether GitLab would merge my MRs is worked out MR by MR too, so it comes from a query of its own, a few seconds at most.
use super::Client;
use crate::forge::queue::{OpenPage, PageInfo};
use crate::forge::{
    Fetched, FoundMr, MergeVerdict, MrHead, MrKey, OpenMrs, PipelineStatus, ProjectPath, Queue, QueueMr, Readiness, ReviewState,
    ReviewerState, Sha, Size, SizeAt, Where,
};
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use tokio::time::Instant;

const REQUESTED: &str = "reviewRequested: reviewRequestedMergeRequests(state: opened, first: 50, sort: UPDATED_DESC)";
const ASSIGNED: &str = "assigned: assignedMergeRequests(state: opened, first: 50, sort: UPDATED_DESC)";
const AUTHORED: &str = "authored: authoredMergeRequests(state: opened, first: 50, sort: UPDATED_DESC)";
const OPEN: &str = "mergeRequests(state: opened, first: 100, after: $after, sort: CREATED_DESC)";

const FIELDS: &str = "id iid diffHeadSha title description draft webUrl updatedAt createdAt
    sourceBranch targetBranch conflicts
    project { id fullPath }
    author { username name avatarUrl }
    approved approvedBy { nodes { username } }
    reviewers { nodes { username bot mergeRequestInteraction { reviewState } } }
    headPipeline { status detailedStatus { label } }
    resolvableDiscussionsCount resolvedDiscussionsCount
    labels { nodes { title } }
    userNotesCount";

/// What only the "needs me" rules read: approvals still missing, and who commented.
const RULES: &str = "approvalsLeft commenters { nodes { username } }";

/// Whether GitLab would merge my own MRs now, for me: only they merge from revu. GitLab works it out MR by MR, so it
/// comes from a query of its own, which the queue waits on a few seconds at most.
const MERGE: &str = "iid project { fullPath } detailedMergeStatus userPermissions { canMerge }";

const SIZE: &str = "iid diffHeadSha project { fullPath } diffStatsSummary { additions deletions fileCount }";

const SET_DRAFT: &str = r"
mutation SetDraft($project: ID!, $iid: String!, $draft: Boolean!) {
  mergeRequestSetDraft(input: {projectPath: $project, iid: $iid, draft: $draft}) { errors }
}";

/// How long the queue waits on the parts it can do without.
#[derive(Clone, Copy)]
struct Patience {
    /// The project's open MRs, before my own lists come back without them.
    open: Duration,
    /// Whether GitLab would merge my MRs, before they come back `Unknown`.
    verdicts: Duration,
}

const PATIENCE: Patience = Patience { open: Duration::from_secs(20), verdicts: Duration::from_secs(4) };

fn nodes(list: &str, fields: &str) -> String {
    format!("{list} {{ nodes {{ {fields} }} }}")
}

fn mine_query(name: &str, lists: &[String]) -> String {
    format!("query {name} {{ currentUser {{ username {} }} }}", lists.join(" "))
}

fn asking_query() -> String {
    let fields = format!("{FIELDS} {RULES}");
    mine_query("Asking", &[nodes(REQUESTED, &fields), nodes(ASSIGNED, &fields)])
}

fn authored_query() -> String {
    mine_query("Authored", &[nodes(AUTHORED, FIELDS)])
}

fn project_query() -> String {
    let page = format!("{OPEN} {{ pageInfo {{ hasNextPage endCursor }} nodes {{ {FIELDS} {RULES} }} }}");
    format!("query Open($project: ID!, $after: String) {{ project(fullPath: $project) {{ {page} }} }}")
}

fn my_verdicts_query() -> String {
    mine_query("MyVerdicts", &[nodes(AUTHORED, MERGE)])
}

/// How many MRs are read by number at once: asked with `iids`, 100 of them score 349 and GitLab refuses the query, 50 score 204.
const MOST_NUMBERED: usize = 50;

fn numbered_query() -> String {
    let mrs = nodes(&format!("mergeRequests(iids: $iids, first: {MOST_NUMBERED})"), &format!("state {FIELDS} {RULES}"));
    format!("query Numbered($project: ID!, $iids: [String!]) {{ project(fullPath: $project) {{ {mrs} }} }}")
}

/// The sizes of the MRs of `projects` projects, each named by its variables `$p<n>` and `$i<n>`.
fn sizes_query(projects: usize) -> String {
    let variables: Vec<String> = (0..projects).map(|n| format!("$p{n}: ID!, $i{n}: [String!]")).collect();
    let fields: String = (0..projects)
        .map(|n| format!(" p{n}: project(fullPath: $p{n}) {{ {} }}", nodes(&format!("mergeRequests(iids: $i{n})"), SIZE)))
        .collect();
    format!("query Sizes({}) {{{fields} }}", variables.join(", "))
}

impl Client {
    /// Every MR waiting on me; with `project`, only that project's, plus all its other open MRs.
    pub(crate) async fn queue(&self, project: Option<&ProjectPath>) -> Result<Fetched> {
        self.queue_within(project, PATIENCE).await
    }

    async fn queue_within(&self, project: Option<&ProjectPath>, patience: Patience) -> Result<Fetched> {
        let (lists, verdicts) = tokio::join!(Box::pin(self.lists(project, patience.open)), Box::pin(self.verdicts(patience.verdicts)));
        let Fetched { queue, missing } = lists?;
        Ok(Fetched { queue: judged(queue, &verdicts), missing })
    }

    /// Whether GitLab would merge each of my MRs, by MR; when it fails or takes longer than `patience`, it is logged
    /// and my rows stay `Unknown`.
    async fn verdicts(&self, patience: Duration) -> HashMap<MrKey, MergeVerdict> {
        match within(patience, self.ask(my_verdicts_query())).await {
            Ok(lists) => verdicts_of(lists).collect(),
            Err(e) => {
                tracing::warn!("the queue goes without whether my MRs can merge: {e:#}");
                HashMap::new()
            }
        }
    }

    /// My lists, which the queue cannot do without, and the project's open MRs, which it can.
    async fn lists(&self, project: Option<&ProjectPath>, patience: Duration) -> Result<Fetched> {
        let mine = async { tokio::try_join!(self.ask(asking_query()), self.ask(authored_query())) };
        let Some(path) = project else {
            let (asking, authored) = mine.await?;
            return Ok(Fetched { queue: queue_from(asking, authored)?, missing: None });
        };
        let deadline = Instant::now() + patience;
        let page = |after| within(deadline.saturating_duration_since(Instant::now()), self.open_page(path, after));
        let (mine, open) = tokio::join!(mine, OpenMrs::read(page));
        let (asking, authored) = mine?;
        Ok(Fetched::scoped(queue_from(asking, authored)?, path, open))
    }

    async fn open_page(&self, path: &ProjectPath, after: Option<String>) -> Result<OpenPage> {
        let body = json!({"query": project_query(), "variables": {"project": path, "after": after}});
        open_page_of(self.http.post_json::<Answer<Lists<WireMr>>>(super::GRAPHQL, &body).await?.into_partial_data()?, path)
    }

    /// The size of each of `mrs`, all on this client's host, at the head GitLab holds now, in one query.
    /// An MR GitLab gave up counting is left out with its error: the caller says which MRs went without.
    pub(crate) async fn sizes(&self, mrs: &[MrKey]) -> Result<Vec<SizeAt>> {
        let Some(first) = mrs.first() else { return Ok(vec![]) };
        let mut by_project: BTreeMap<&ProjectPath, Vec<String>> = BTreeMap::new();
        for key in mrs {
            by_project.entry(&key.project).or_default().push(key.number.to_string());
        }
        let mut variables = serde_json::Map::new();
        for (n, (path, iids)) in by_project.iter().enumerate() {
            variables.insert(format!("p{n}"), json!(path));
            variables.insert(format!("i{n}"), json!(iids));
        }
        let body = json!({"query": sizes_query(by_project.len()), "variables": variables});
        let answer: Answer<BTreeMap<String, Option<WireProjectMrs<WireSized>>>> = self.http.post_json(super::GRAPHQL, &body).await?;
        let projects = answer.into_answered_data()?.into_values().flatten();
        Ok(projects.flat_map(|project| project.merge_requests.nodes).filter_map(|node| size_at(node, &first.host)).collect())
    }

    /// The MRs `numbers` of `project`, whatever their state, `MOST_NUMBERED` per query; one GitLab does not have is left out.
    pub(crate) async fn numbered(&self, project: &ProjectPath, numbers: &[u64]) -> Result<Vec<FoundMr>> {
        let asks = numbers.chunks(MOST_NUMBERED).map(|numbers| async move {
            let iids: Vec<String> = numbers.iter().map(ToString::to_string).collect();
            let body = json!({"query": numbered_query(), "variables": {"project": project, "iids": iids}});
            self.http.post_json::<Answer<Lists<WireNumbered>>>(super::GRAPHQL, &body).await?.into_partial_data()
        });
        let answers = futures_util::future::try_join_all(asks).await?;
        let projects = answers.into_iter().map(|answer| answer.project.with_context(|| format!("project {project} not found")));
        let nodes = projects.collect::<Result<Vec<_>>>()?.into_iter().flat_map(|project| project.merge_requests.nodes);
        nodes.map(|node| Ok(FoundMr { state: super::wire::mr_state(&node.state), mr: node.mr.try_into()? })).collect()
    }

    /// One GraphQL query about me; what GitLab answered is kept even when part of it failed.
    async fn ask<T: DeserializeOwned + Send + 'static>(&self, query: String) -> Result<T> {
        self.http.post_json::<Answer<T>>(super::GRAPHQL, &json!({"query": query})).await?.into_partial_data()
    }
}

impl Client {
    /// Marks the MR a draft, or ready; GitLab leaves an MR already there as it is.
    pub(crate) async fn set_readiness(&self, key: &MrKey, readiness: Readiness) -> Result<()> {
        let draft = readiness == Readiness::Draft;
        let variables = json!({"project": key.project, "iid": key.number.to_string(), "draft": draft});
        let answer: Answer<SetDraftData> =
            self.http.post_json(super::GRAPHQL, &json!({"query": SET_DRAFT, "variables": variables})).await?;
        let payload = answer.into_data()?.merge_request_set_draft.context("GraphQL answered without the merge request")?;
        if !payload.errors.is_empty() {
            bail!("GitLab: {}", payload.errors.join("; "));
        }
        Ok(())
    }
}

async fn within<T>(patience: Duration, ask: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(patience, ask).await.unwrap_or_else(|_| Err(anyhow!("no answer within {} s", patience.as_secs_f32())))
}

/// The queue from my two lists' answers, scoped to no project and without its open MRs.
fn queue_from(asking: Lists<WireMr>, authored: Lists<WireMr>) -> Result<Queue> {
    let user = asking.current_user.context("GraphQL answered without currentUser")?;
    let mine = authored.current_user.context("GraphQL answered without currentUser")?;
    Ok(Queue {
        host: Where::Main,
        me: user.username.into(),
        project: None,
        review_requested: convert(user.review_requested)?,
        authored: convert(mine.authored)?,
        assigned: convert(user.assigned)?,
        open: vec![],
        lacks_open: false,
        cuts_open: false,
    })
}

fn open_page_of(answer: Lists<WireMr>, path: &ProjectPath) -> Result<OpenPage> {
    let found = answer.project.with_context(|| format!("project {path} not found, or not visible with this token"))?;
    let Connection { nodes, lacks_some, page_info: end } = found.merge_requests;
    Ok(OpenPage { mrs: nodes.into_iter().map(QueueMr::try_from).collect::<Result<_>>()?, lacks_some, end })
}

fn judged(queue: Queue, verdicts: &HashMap<MrKey, MergeVerdict>) -> Queue {
    queue.map_rows(|mr| QueueMr { merge_verdict: verdicts.get(&mr.key()).copied().unwrap_or_default(), ..mr })
}

/// A row with an iid GitLab spelled wrong is left `Unknown`.
fn verdicts_of(lists: Lists<WireJudged>) -> impl Iterator<Item = (MrKey, MergeVerdict)> {
    lists.current_user.into_iter().flat_map(|user| user.authored.nodes).filter_map(|node| {
        let key = MrKey::new(node.project.full_path, node.iid.parse().ok()?);
        Some((key, super::merge::verdict(node.detailed_merge_status.as_deref(), node.user_permissions.map(|rights| rights.can_merge))))
    })
}

/// A node with an iid or a head GitLab spelled wrong, or no count, has no size.
fn size_at(node: WireSized, host: &Where) -> Option<SizeAt> {
    let stats = node.diff_stats_summary?;
    let key = MrKey { host: host.clone(), ..MrKey::new(node.project.full_path, node.iid.parse().ok()?) };
    let head = Sha::parse(&node.diff_head_sha?)?;
    Some(SizeAt {
        mr: MrHead { key, head },
        size: Size { additions: stats.additions, deletions: stats.deletions, files: stats.file_count },
    })
}

/// A queue straight from a GraphQL answer body; the one body stands for every call's answer, sizes included.
#[cfg(test)]
pub(super) fn queue_from_json(body: &str, project: Option<&str>) -> Result<Queue> {
    let lists = || serde_json::from_str::<Answer<Lists<WireMr>>>(body)?.into_partial_data();
    let queue = queue_from(lists()?, lists()?)?;
    let queue = match project {
        Some(path) => Queue { project: Some(path.into()), open: open_page_of(lists()?, &path.into())?.mrs, ..queue },
        None => queue,
    };
    let sized = serde_json::from_str::<Answer<Lists<WireSized>>>(body)?.into_partial_data()?;
    let mine = sized.current_user.into_iter().flat_map(|user| [user.review_requested, user.assigned, user.authored]);
    let sizes: Vec<SizeAt> = mine
        .chain(sized.project.map(|p| p.merge_requests))
        .flat_map(|list| list.nodes)
        .filter_map(|node| size_at(node, &Where::Main))
        .collect();
    let verdicts = verdicts_of(serde_json::from_str::<Answer<Lists<WireJudged>>>(body)?.into_partial_data()?).collect();
    Ok(judged(queue.map_rows(|mr| mr.sized(|at| SizeAt::find(&sizes, &at))), &verdicts))
}

fn convert(connection: Connection<WireMr>) -> Result<Vec<QueueMr>> {
    connection.nodes.into_iter().map(QueueMr::try_from).collect()
}

impl TryFrom<WireMr> for QueueMr {
    type Error = anyhow::Error;

    fn try_from(w: WireMr) -> Result<Self> {
        Ok(Self {
            host: Where::Main,
            number: w.iid.parse().with_context(|| format!("iid {:?}", w.iid))?,
            project: w.project.full_path,
            title: w.title,
            description: w.description.unwrap_or_default(),
            draft: w.draft,
            web_url: w.web_url,
            updated_at: w.updated_at,
            created_at: w.created_at,
            source_branch: w.source_branch,
            target_branch: w.target_branch,
            conflicts: w.conflicts,
            author: w.author.username,
            author_name: w.author.name,
            approved: w.approved,
            approved_by: w.approved_by.nodes.into_iter().map(|u| u.username).collect(),
            approvals_left: w.approvals_left,
            reviewers: w
                .reviewers
                .nodes
                .into_iter()
                .map(|r| ReviewerState { username: r.username, state: r.merge_request_interaction.review_state, is_bot: r.bot })
                .collect(),
            merge_verdict: MergeVerdict::Unknown,
            pipeline: w.head_pipeline.map(|p| p.status),
            head: w.diff_head_sha.as_deref().and_then(Sha::parse),
            size: None,
            unresolved: w.resolvable_discussions_count.saturating_sub(w.resolved_discussions_count),
            labels: w.labels.nodes.into_iter().map(|l| l.title).collect(),
            notes: w.user_notes_count,
            commenters: w.commenters.map(|c| c.nodes.into_iter().map(|u| u.username).collect()).unwrap_or_default(),
            reason: None,
            worktree: None,
        })
    }
}

#[derive(Deserialize)]
struct Answer<T> {
    data: Option<T>,
    errors: Option<Vec<GraphqlError>>,
}

impl<T> Answer<T> {
    /// The data, unless GitLab reported any error.
    fn into_data(self) -> Result<T> {
        if let Some(message) = self.error_message() {
            bail!("GraphQL: {message}");
        }
        self.data.context("GraphQL answered without data")
    }

    /// The data GitLab answered, whatever failed beside it, logging nothing: a count GitLab gives up on fails
    /// at every poll, and the caller logs once what went missing.
    fn into_answered_data(self) -> Result<T> {
        let message = self.error_message();
        self.data.with_context(|| format!("GraphQL: {}", message.as_deref().unwrap_or("answered without data")))
    }

    /// The data GitLab answered, its errors logged: a field that timed out costs that field, not the rest.
    fn into_partial_data(self) -> Result<T> {
        if let Some(message) = self.error_message() {
            if self.data.is_none() {
                bail!("GraphQL: {message}");
            }
            tracing::warn!("GraphQL answered in part: {message}");
        }
        self.data.context("GraphQL answered without data")
    }

    fn error_message(&self) -> Option<String> {
        let errors = self.errors.as_ref().filter(|e| !e.is_empty())?;
        Some(errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join("; "))
    }
}

#[derive(Deserialize)]
struct GraphqlError {
    message: String,
}

/// What a queue query answers: my lists, or a project's open MRs; `N` is the shape of one MR.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "N: Deserialize<'de>"))]
struct Lists<N> {
    current_user: Option<WireUser<N>>,
    project: Option<WireProjectMrs<N>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetDraftData {
    merge_request_set_draft: Option<MutationPayload>,
}

#[derive(Deserialize)]
struct MutationPayload {
    errors: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "N: Deserialize<'de>"))]
struct WireProjectMrs<N> {
    merge_requests: Connection<N>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "N: Deserialize<'de>"))]
struct WireUser<N> {
    #[serde(default)]
    review_requested: Connection<N>,
    #[serde(default)]
    authored: Connection<N>,
    #[serde(default)]
    assigned: Connection<N>,
    username: String,
}

/// A list GitLab answered in part holds `null` where one node failed: the others still count.
#[derive(Deserialize)]
#[serde(from = "WireConnection<T>", bound(deserialize = "T: Deserialize<'de>"))]
struct Connection<T> {
    nodes: Vec<T>,
    lacks_some: bool,
    /// Only where the query asks for it.
    page_info: Option<PageInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", bound(deserialize = "T: Deserialize<'de>"))]
struct WireConnection<T> {
    nodes: Vec<Option<T>>,
    #[serde(default)]
    page_info: Option<PageInfo>,
}

impl<T> From<WireConnection<T>> for Connection<T> {
    fn from(wire: WireConnection<T>) -> Self {
        let lacks_some = wire.nodes.iter().any(Option::is_none);
        Self { nodes: wire.nodes.into_iter().flatten().collect(), lacks_some, page_info: wire.page_info }
    }
}

impl<T> Default for Connection<T> {
    fn default() -> Self {
        Self { nodes: vec![], lacks_some: false, page_info: None }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireMr {
    iid: String,
    #[serde(default)]
    diff_head_sha: Option<String>,
    title: String,
    description: Option<String>,
    draft: bool,
    web_url: String,
    updated_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
    source_branch: String,
    target_branch: String,
    conflicts: bool,
    project: WireProject,
    author: WireAuthor,
    approved: bool,
    approved_by: Connection<WireUsername>,
    reviewers: Connection<WireReviewer>,
    head_pipeline: Option<WirePipeline>,
    resolvable_discussions_count: u32,
    resolved_discussions_count: u32,
    labels: Connection<WireLabel>,
    user_notes_count: u32,
    #[serde(default)]
    approvals_left: Option<u32>,
    #[serde(default)]
    commenters: Option<Connection<WireUsername>>,
}

/// An MR of any state.
#[derive(Deserialize)]
struct WireNumbered {
    state: String,
    #[serde(flatten)]
    mr: WireMr,
}

/// One of my MRs as the verdict query answers it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireJudged {
    iid: String,
    project: WireProject,
    #[serde(default)]
    detailed_merge_status: Option<String>,
    #[serde(default)]
    user_permissions: Option<WirePermissions>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WirePermissions {
    can_merge: bool,
}

/// One MR as the size queries answer it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSized {
    iid: String,
    #[serde(default)]
    diff_head_sha: Option<String>,
    project: WireProject,
    diff_stats_summary: Option<WireStats>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireProject {
    full_path: ProjectPath,
}

#[derive(Deserialize)]
struct WireAuthor {
    username: String,
    name: String,
}

#[derive(Deserialize)]
struct WireUsername {
    username: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireReviewer {
    username: String,
    #[serde(default)]
    bot: bool,
    merge_request_interaction: WireInteraction,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireInteraction {
    review_state: ReviewState,
}

#[derive(Deserialize)]
struct WirePipeline {
    status: PipelineStatus,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireStats {
    additions: u32,
    deletions: u32,
    file_count: u32,
}

#[derive(Deserialize)]
struct WireLabel {
    title: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Credentials;
    use crate::forge::MrState;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const FIXTURE: &str = include_str!("fixtures/queue.json");
    const SCOPED: &str = include_str!("fixtures/queue_scoped.json");
    /// Patience for the parts a test makes late; my own lists wait as long as they take.
    const QUICK: Patience = Patience { open: Duration::from_millis(100), verdicts: Duration::from_millis(100) };
    /// An answer that never comes within `QUICK`.
    const LATE: Duration = Duration::from_secs(30);

    fn queue() -> Queue {
        queue_from_json(FIXTURE, None).unwrap()
    }

    fn iids(mrs: &[QueueMr]) -> Vec<u64> {
        mrs.iter().map(|m| m.number).collect()
    }

    fn client(server: &MockServer) -> Client {
        Client::with_base(&Credentials { host: "x".into(), token: "glpat-xxxx".into() }, &format!("{}/api/v4/", server.uri())).unwrap()
    }

    /// `query` answered with `answer`; with `project`, only when asked about it.
    async fn answer(server: &MockServer, query: String, project: Option<&ProjectPath>, answer: ResponseTemplate) {
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .and(body_partial_json(match project {
                Some(path) => json!({"query": query, "variables": {"project": path}}),
                None => json!({"query": query}),
            }))
            .respond_with(answer)
            .mount(server)
            .await;
    }

    fn ok(body: &str) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_string(body)
    }

    async fn mount_mine(server: &MockServer, body: &str) {
        for query in [asking_query(), authored_query()] {
            answer(server, query, None, ok(body)).await;
        }
    }

    #[tokio::test]
    async fn queue_posts_the_query_and_parses_the_answer() {
        let server = MockServer::start().await;
        mount_mine(&server, FIXTURE).await;
        let Fetched { queue, missing } = client(&server).queue(None).await.unwrap();
        assert_eq!((queue.me.as_str(), missing), ("nina", None));
        assert_eq!(iids(&queue.review_requested), [42, 40]);
        let first = &queue.review_requested[0];
        assert_eq!(first.key(), MrKey::new("acme/widgets", 42));
        assert_eq!(first.my_state(&"nina".into()), Some(ReviewState::Unreviewed));
        assert_eq!(first.unresolved, 1);
        assert_eq!(first.pipeline, Some(PipelineStatus::Success));
    }

    #[test]
    fn my_own_rows_carry_the_merge_verdict_and_the_others_do_not() {
        let queue = queue();
        assert_eq!(queue.authored[0].merge_verdict, MergeVerdict::Draft);
        assert_eq!(queue.review_requested[0].merge_verdict, MergeVerdict::Unknown);
    }

    #[test]
    fn my_right_to_merge_wins_over_the_status_on_my_rows() {
        let refused = FIXTURE.replace(r#""canMerge": true"#, r#""canMerge": false"#);
        assert_eq!(queue_from_json(&refused, None).unwrap().authored[0].merge_verdict, MergeVerdict::NotAllowed);
    }

    #[tokio::test]
    async fn verdicts_that_come_too_late_leave_my_rows_unknown() {
        let server = MockServer::start().await;
        mount_mine(&server, FIXTURE).await;
        answer(&server, my_verdicts_query(), None, ok(FIXTURE).set_delay(LATE)).await;
        let queue = client(&server).queue_within(None, QUICK).await.unwrap().queue;
        assert_eq!(iids(&queue.authored), [41]);
        assert_eq!(queue.authored[0].merge_verdict, MergeVerdict::Unknown);
    }

    #[tokio::test]
    async fn the_queue_lists_each_row_at_its_head_and_leaves_its_size_to_count_later() {
        let server = MockServer::start().await;
        mount_mine(&server, FIXTURE).await;
        let queue = client(&server).queue(None).await.unwrap().queue;
        let first = &queue.review_requested[0];
        assert_eq!((first.head.clone(), first.size), (Some("c0ffee42".into()), None));
        let asked = server.received_requests().await.unwrap();
        assert!(asked.iter().all(|request| !String::from_utf8_lossy(&request.body).contains("diffStatsSummary")), "no list asks a size");
    }

    /// The sizes query of `answer` mounted for the MRs 42 and 40 of acme/widgets and 7 of acme/gadgets.
    async fn mount_sizes(server: &MockServer, answer: serde_json::Value) {
        let variables = json!({"p0": "acme/gadgets", "i0": ["7"], "p1": "acme/widgets", "i1": ["42", "40"]});
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .and(body_partial_json(json!({"query": sizes_query(2), "variables": variables})))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .mount(server)
            .await;
    }

    fn sized(iid: &str, head: &str, path: &str, additions: u32) -> serde_json::Value {
        json!({"iid": iid, "diffHeadSha": head, "project": {"fullPath": path}, "diffStatsSummary": {"additions": additions, "deletions": 1, "fileCount": 2}})
    }

    fn asked() -> [MrKey; 3] {
        [MrKey::new("acme/widgets", 42), MrKey::new("acme/widgets", 40), MrKey::new("acme/gadgets", 7)]
    }

    #[tokio::test]
    async fn sizes_ask_each_project_once_and_answer_each_mr_at_its_head() {
        let server = MockServer::start().await;
        let widgets = json!({"mergeRequests": {"nodes": [sized("42", "c0ffee42", "acme/widgets", 412), sized("40", "c0ffee40", "acme/widgets", 10)]}});
        let gadgets = json!({"mergeRequests": {"nodes": [sized("7", "c0ffee07", "acme/gadgets", 3)]}});
        mount_sizes(&server, json!({"data": {"p0": gadgets, "p1": widgets}})).await;
        let sizes = client(&server).sizes(&asked()).await.unwrap();
        let counted: Vec<(u64, &str, u32)> = sizes.iter().map(|s| (s.mr.key.number, s.mr.head.as_str(), s.size.additions)).collect();
        assert_eq!(counted, [(7, "c0ffee07", 3), (42, "c0ffee42", 412), (40, "c0ffee40", 10)]);
    }

    #[tokio::test]
    async fn an_mr_gitlab_gave_up_counting_is_left_out_and_the_others_kept() {
        let server = MockServer::start().await;
        let gave_up = json!({"iid": "40", "diffHeadSha": "c0ffee40", "project": {"fullPath": "acme/widgets"}, "diffStatsSummary": null});
        let widgets = json!({"mergeRequests": {"nodes": [sized("42", "c0ffee42", "acme/widgets", 412), gave_up]}});
        let answer = json!({"errors": [{"message": "Timeout on DiffStatsSummary.additions"}], "data": {"p0": null, "p1": widgets}});
        mount_sizes(&server, answer).await;
        let sizes = client(&server).sizes(&asked()).await.unwrap();
        assert_eq!(sizes.iter().map(|s| s.mr.key.number).collect::<Vec<_>>(), [42]);
    }

    #[tokio::test]
    async fn sizes_keep_the_host_of_the_mrs_asked() {
        let server = MockServer::start().await;
        let gadgets = json!({"mergeRequests": {"nodes": [sized("7", "c0ffee07", "acme/gadgets", 3)]}});
        mount_sizes(&server, json!({"data": {"p0": gadgets, "p1": null}})).await;
        let there = asked().map(|key| MrKey { host: Where::Other("git.acme.test".into()), ..key });
        let sizes = client(&server).sizes(&there).await.unwrap();
        assert_eq!(sizes[0].mr.key, there[2]);
    }

    #[tokio::test]
    async fn no_mr_to_count_asks_nothing() {
        let server = MockServer::start().await;
        assert_eq!(client(&server).sizes(&[]).await.unwrap(), []);
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn graphql_errors_without_data_surface_as_messages() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"errors": [{"message": "Field x doesn't exist"}]})))
            .mount(&server)
            .await;
        let err = client(&server).queue(None).await.unwrap_err().to_string();
        assert!(err.contains("doesn't exist"), "{err}");
    }

    #[tokio::test]
    async fn an_answer_with_errors_keeps_the_data_it_holds() {
        let server = MockServer::start().await;
        let partial = FIXTURE
            .replacen("{\n  \"data\"", "{\"errors\": [{\"message\": \"Timeout on DiffStatsSummary.additions\"}], \"data\"", 1)
            .replacen("\"nodes\": [", "\"nodes\": [null, ", 1);
        mount_mine(&server, &partial).await;
        let queue = client(&server).queue(None).await.unwrap().queue;
        assert_eq!(iids(&queue.review_requested), [42, 40], "the failed node is left out, the others stay");
    }

    #[test]
    fn sections_follow_the_spec_table() {
        let sections = queue().sections(&[]);
        assert_eq!(iids(&sections.to_review), [42], "unreviewed request");
        assert_eq!(sections.to_review[0].reviewers.iter().map(|r| r.is_bot).collect::<Vec<_>>(), [false, false, true]);
        assert_eq!(iids(&sections.done), [40], "already approved by me");
        assert_eq!(iids(&sections.mine), [41]);
        assert_eq!(iids(&sections.watching), [35], "assigned, and my own MR is not repeated");
    }

    #[test]
    fn watch_labels_pull_in_mrs_not_placed_elsewhere() {
        let mut q = queue();
        q.review_requested.clear();
        let sections = q.sections(&["payments".into(), "infra".into()]);
        assert_eq!(iids(&sections.watching), [35], "labelled MRs come from the lists the query returned");
        let sections = queue().sections(&["payments".into()]);
        assert_eq!(iids(&sections.to_review), [42], "a label never moves an MR out of To review");
        assert_eq!(iids(&sections.watching), [35]);
    }

    #[tokio::test]
    async fn a_scoped_queue_sends_the_project_and_reads_its_open_mrs() {
        let server = MockServer::start().await;
        let project = ProjectPath::from("acme/widgets");
        answer(&server, project_query(), Some(&project), ok(SCOPED)).await;
        mount_mine(&server, FIXTURE).await;
        let Fetched { queue, missing } = client(&server).queue(Some(&"acme/widgets".into())).await.unwrap();
        assert_eq!((queue.project.as_ref().map(ProjectPath::as_str), missing), (Some("acme/widgets"), None));
        assert_eq!(iids(&queue.open), [42, 50, 51]);
        assert_eq!(queue.open[1].description, "Adds the refund flow.");
    }

    /// The page of open MRs from the cursor `after`.
    async fn answer_page(server: &MockServer, after: Option<&str>, next: Option<&str>, delay: Duration) {
        let mut body: serde_json::Value = serde_json::from_str(SCOPED).unwrap();
        body["data"]["project"]["mergeRequests"]["pageInfo"] = json!({"hasNextPage": next.is_some(), "endCursor": next});
        Mock::given(body_partial_json(json!({"query": project_query(), "variables": {"after": after}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(body).set_delay(delay))
            .expect(1)
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn the_next_page_of_open_mrs_is_asked_from_where_the_last_one_ended() {
        let server = MockServer::start().await;
        answer_page(&server, None, Some("abc"), Duration::ZERO).await;
        answer_page(&server, Some("abc"), None, Duration::ZERO).await;
        mount_mine(&server, FIXTURE).await;
        let queue = client(&server).queue(Some(&"acme/widgets".into())).await.unwrap().queue;
        assert_eq!((iids(&queue.open), queue.cuts_open), (vec![42, 50, 51, 42, 50, 51], false));
    }

    #[tokio::test]
    async fn a_next_page_that_comes_too_late_leaves_the_pages_before_it() {
        let server = MockServer::start().await;
        answer_page(&server, None, Some("abc"), Duration::ZERO).await;
        answer_page(&server, Some("abc"), None, LATE).await;
        mount_mine(&server, FIXTURE).await;
        let Fetched { queue, missing } = client(&server).queue_within(Some(&"acme/widgets".into()), QUICK).await.unwrap();
        assert_eq!((iids(&queue.open), queue.cuts_open, missing), (vec![42, 50, 51], true, None));
    }

    #[tokio::test]
    async fn a_project_that_does_not_answer_in_time_leaves_my_lists_and_says_so() {
        let server = MockServer::start().await;
        answer(&server, project_query(), None, ok(SCOPED).set_delay(LATE)).await;
        mount_mine(&server, FIXTURE).await;
        let Fetched { queue, missing } = client(&server).queue_within(Some(&"acme/widgets".into()), QUICK).await.unwrap();
        assert_eq!(iids(&queue.review_requested), [42, 40]);
        assert_eq!(queue.open, [] as [QueueMr; 0]);
        assert_eq!(queue.project.as_ref().map(ProjectPath::as_str), Some("acme/widgets"), "still scoped to its project");
        let missing = missing.expect("the missing part is named");
        assert!(missing.starts_with("the open MRs of acme/widgets did not load"), "{missing}");
    }

    #[tokio::test]
    async fn mrs_are_read_by_their_numbers_in_one_query_each_with_its_state() {
        let server = MockServer::start().await;
        let scoped: serde_json::Value = serde_json::from_str(SCOPED).unwrap();
        let of_state = |at: usize, state: &str| {
            let mut node = scoped["data"]["project"]["mergeRequests"]["nodes"][at].clone();
            node["state"] = state.into();
            node
        };
        let nodes = [of_state(0, "merged"), of_state(1, "opened")];
        Mock::given(body_partial_json(json!({"query": numbered_query(), "variables": {"iids": ["42", "50", "99"]}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"project": {"mergeRequests": {"nodes": nodes}}}})))
            .expect(1)
            .mount(&server)
            .await;
        let found = client(&server).numbered(&"acme/widgets".into(), &[42, 50, 99]).await.unwrap();
        let read: Vec<(u64, MrState)> = found.iter().map(|found| (found.mr.number, found.state)).collect();
        assert_eq!(read, [(42, MrState::Merged), (50, MrState::Open)]);
    }

    #[tokio::test]
    async fn an_unknown_project_is_named_not_an_empty_list() {
        let server = MockServer::start().await;
        answer(&server, project_query(), None, ResponseTemplate::new(200).set_body_json(json!({"data": {"project": null}}))).await;
        mount_mine(&server, FIXTURE).await;
        let missing = client(&server).queue(Some(&"acme/gone".into())).await.unwrap().missing.unwrap();
        assert!(missing.contains("project acme/gone not found"), "{missing}");
    }

    #[test]
    fn a_scoped_queue_keeps_its_project_and_lists_the_rest_as_open() {
        let sections = queue_from_json(SCOPED, Some("acme/widgets")).unwrap().sections(&[]);
        assert_eq!(iids(&sections.to_review), [42]);
        assert_eq!(iids(&sections.mine), [41]);
        assert_eq!(iids(&sections.done), [40]);
        assert_eq!(iids(&sections.watching), [] as [u64; 0], "the assigned MR lives in another project");
        assert_eq!(iids(&sections.open), [51], "42 is already in To review");
        assert_eq!(iids(&sections.drafts), [50], "someone else's draft waits apart");
        assert_eq!(iids(&sections.mine), [41], "my own draft stays with mine");
    }

    #[tokio::test]
    async fn set_draft_sends_the_project_the_iid_and_the_state_and_reads_the_errors() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .and(body_partial_json(json!({"variables": {"project": "acme/widgets", "iid": "42", "draft": true}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"mergeRequestSetDraft": {"errors": []}}})))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/graphql"))
            .and(body_partial_json(json!({"variables": {"iid": "43"}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"mergeRequestSetDraft": {"errors": ["no can do"]}}})))
            .mount(&server)
            .await;
        let client = client(&server);
        client.set_readiness(&MrKey::new("acme/widgets", 42), Readiness::Draft).await.unwrap();
        let err = client.set_readiness(&MrKey::new("acme/widgets", 43), Readiness::Draft).await.unwrap_err().to_string();
        assert!(err.contains("no can do"), "{err}");
    }
}

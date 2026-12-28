//! The queue: every PR waiting on me in four searches, and which PRs are done.
use crate::forge::github::wire::{self, Actor, CommitNode, MergeFacts, Nodes, QueuePr, Repository};
use crate::forge::github::{Client, owner_and_name};
use crate::forge::queue::{OpenPage, PageInfo};
use crate::forge::{Fetched, MrHead, MrKey, OpenMrs, ProjectPath, Queue, QueueMr, Sha, Size, SizeAt, Where};
use anyhow::{Context, Result};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

pub(super) const PR_FIELDS: &str = r"
fragment pr on PullRequest {
  number title body isDraft url updatedAt createdAt headRefName headRefOid baseRefName mergeable
  repository { nameWithOwner }
  author { login ... on User { name databaseId } }
  reviewDecision
  latestReviews(first: 20) { nodes { state author { __typename login } } }
  reviewRequests(first: 20) { nodes { requestedReviewer { ... on User { login } } } }
  commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
  additions deletions changedFiles
  reviewThreads(first: 100) { nodes { isResolved } }
  labels(first: 20) { nodes { name } }
  comments { totalCount }
  participants(first: 30) { nodes { login } }
}";

/// Whether GitHub would merge my own PRs now, for me: only they merge from revu. GitHub works it out PR by PR, so it is a
/// query of its own, which the queue waits on a few seconds at most.
const VERDICTS: &str = r"
query Verdicts($authored: String!) {
  authored: search(type: ISSUE, first: 50, query: $authored) {
    nodes {
      ... on PullRequest {
        number mergeStateStatus reviewDecision
        repository { nameWithOwner viewerPermission }
        commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
      }
    }
  }
}";

const VERDICTS_PATIENCE: Duration = Duration::from_secs(4);

const QUEUE: &str = r"
query Queue($requested: String!, $authored: String!, $assigned: String!, $reviewed: String!) {
  viewer { login }
  requested: search(type: ISSUE, first: 50, query: $requested) { nodes { ...pr } }
  authored: search(type: ISSUE, first: 50, query: $authored) { nodes { ...pr } }
  assigned: search(type: ISSUE, first: 50, query: $assigned) { nodes { ...pr } }
  reviewed: search(type: ISSUE, first: 50, query: $reviewed) { nodes { ...pr } }
}";

const OPEN: &str = r"
query Open($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 100, after: $after, orderBy: {field: CREATED_AT, direction: DESC}) {
      pageInfo { hasNextPage endCursor }
      nodes { ...pr }
    }
  }
}";

/// The four searches of the queue, scoped to one repository when asked.
fn searches(project: Option<&ProjectPath>) -> Value {
    let scope = project.map(|p| format!(" repo:{p}")).unwrap_or_default();
    let query = |filter: &str| format!("is:pr is:open archived:false {filter}{scope}");
    json!({
        "requested": query("review-requested:@me"),
        "authored": query("author:@me"),
        "assigned": query("assignee:@me"),
        "reviewed": query("reviewed-by:@me -author:@me"),
    })
}

#[derive(Deserialize)]
struct QueueData {
    viewer: Actor,
    requested: Nodes<Value>,
    authored: Nodes<Value>,
    assigned: Nodes<Value>,
    reviewed: Nodes<Value>,
}

const SIZE: &str = "headRefOid additions deletions changedFiles";

/// The sizes query's answer: each repository by its alias, each PR in it by its own; `None` where GitHub found none.
type SizesData = BTreeMap<String, Option<BTreeMap<String, Option<SizedPr>>>>;

/// One PR as the sizes query answers it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SizedPr {
    head_ref_oid: String,
    additions: u32,
    deletions: u32,
    changed_files: u32,
}

#[derive(Deserialize)]
struct VerdictData {
    authored: Nodes<Value>,
}

/// What GitHub says about merging one of my PRs, as the verdict query answers it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeState {
    number: u64,
    #[serde(default)]
    merge_state_status: Option<String>,
    #[serde(default)]
    review_decision: Option<String>,
    repository: Repository,
    #[serde(default)]
    commits: Nodes<CommitNode>,
}

impl MergeState {
    fn key(&self) -> MrKey {
        MrKey::new(self.repository.name_with_owner.clone(), self.number)
    }

    fn apply_to(&self, row: QueueMr) -> QueueMr {
        let facts = MergeFacts {
            open: true,
            merge_state_status: self.merge_state_status.as_deref(),
            review_decision: self.review_decision.as_deref(),
            pipeline: wire::pipeline(&self.commits),
        };
        let merge_verdict = facts.verdict(self.repository.viewer_permission.as_deref());
        QueueMr { merge_verdict, approvals_left: facts.approvals_left(), ..row }
    }
}

/// Search answers every issue type: a node that is no pull request does not read, and is skipped.
fn merge_states_of(nodes: Nodes<Value>) -> HashMap<MrKey, MergeState> {
    nodes.nodes.into_iter().filter_map(|node| serde_json::from_value::<MergeState>(node).ok()).map(|pr| (pr.key(), pr)).collect()
}

fn with_merge_states(queue: Queue, merge_states: &HashMap<MrKey, MergeState>) -> Queue {
    queue.map_rows(|mr| match merge_states.get(&mr.key()) {
        Some(pr) => pr.apply_to(mr),
        None => mr,
    })
}

#[derive(Deserialize)]
struct OpenData {
    repository: Option<OpenRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenRepository {
    pull_requests: PrPage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrPage {
    #[serde(flatten)]
    prs: Nodes<Value>,
    page_info: PageInfo,
}

fn prs(nodes: Nodes<Value>) -> Result<Vec<QueueMr>> {
    Ok(pull_requests::<QueuePr>(nodes)?.into_iter().map(QueueMr::from).collect())
}

/// Search answers every issue type, and only pull requests carry the fragment's fields: any other is an empty node,
/// and a hit it could not resolve is `null`.
/// A pull request revu cannot read is an error, so a change in GitHub's answer never empties the list unseen.
pub(super) fn pull_requests<T: DeserializeOwned>(nodes: Nodes<Value>) -> Result<Vec<T>> {
    let is_pr = |node: &Value| !node.is_null() && node.as_object().is_none_or(|fields| !fields.is_empty());
    let read = |node| serde_json::from_value::<T>(node).context("a pull request in GitHub's answer does not read");
    nodes.nodes.into_iter().filter(is_pr).map(read).collect()
}

/// Reviewed and requested once more both land in `review_requested`, each MR once: the queue
/// sorts them into To review or Done by my state.
fn queue_from(data: QueueData, project: Option<&ProjectPath>, open: Vec<QueueMr>) -> Result<Queue> {
    let mut review_requested = prs(data.requested)?;
    for mr in prs(data.reviewed)? {
        if !review_requested.iter().any(|r| r.key() == mr.key()) {
            review_requested.push(mr);
        }
    }
    Ok(Queue {
        host: Where::Main,
        me: data.viewer.login.into(),
        project: project.cloned(),
        review_requested,
        authored: prs(data.authored)?,
        assigned: prs(data.assigned)?,
        open,
        lacks_open: false,
        cuts_open: false,
    })
}

impl Client {
    /// Every PR waiting on me; with `project`, only that repository's, plus all its other open PRs.
    /// Two calls in parallel keep each query small; when the repository's fails, my searches still answer.
    pub(crate) async fn queue(&self, project: Option<&ProjectPath>) -> Result<Fetched> {
        let mine_query = format!("{QUEUE}{PR_FIELDS}");
        let mine = self.graphql::<QueueData>(&mine_query, searches(project));
        let merge_states = self.merge_states(project);
        let Some(project) = project else {
            let (mine, merge_states) = tokio::join!(mine, merge_states);
            return Ok(Fetched { queue: with_merge_states(queue_from(mine?, None, vec![])?, &merge_states), missing: None });
        };
        let (mine, open, merge_states) = tokio::join!(mine, OpenMrs::read(|after| self.open_page(project, after)), merge_states);
        Ok(Fetched::scoped(with_merge_states(queue_from(mine?, Some(project), vec![])?, &merge_states), project, open))
    }

    /// What GitHub says about merging each of my PRs, by PR; when it fails or takes longer than `VERDICTS_PATIENCE`, it is
    /// logged and my rows stay `Unknown`.
    async fn merge_states(&self, project: Option<&ProjectPath>) -> HashMap<MrKey, MergeState> {
        let ask = self.graphql::<VerdictData>(VERDICTS, json!({"authored": searches(project)["authored"]}));
        match tokio::time::timeout(VERDICTS_PATIENCE, ask).await {
            Ok(Ok(data)) => merge_states_of(data.authored),
            Ok(Err(e)) => {
                tracing::warn!("the queue goes without whether my PRs can merge: {e:#}");
                HashMap::new()
            }
            Err(_) => {
                tracing::warn!("the queue goes without whether my PRs can merge: no answer within {} s", VERDICTS_PATIENCE.as_secs());
                HashMap::new()
            }
        }
    }

    async fn open_page(&self, project: &ProjectPath, after: Option<String>) -> Result<OpenPage> {
        let (owner, name) = owner_and_name(project)?;
        let open: OpenData = self.graphql(&format!("{OPEN}{PR_FIELDS}"), json!({"owner": owner, "name": name, "after": after})).await?;
        let repository = open.repository.with_context(|| format!("repository {project} not found, or not visible with this token"))?;
        let PrPage { prs: nodes, page_info } = repository.pull_requests;
        let lacks_some = nodes.nodes.iter().any(Value::is_null);
        Ok(OpenPage { mrs: prs(nodes)?, lacks_some, end: Some(page_info) })
    }

    /// The size of each of `mrs`, all on this client's host, at the head GitHub holds now: one query, each
    /// repository and PR an alias. My lists size their rows already; this sizes the rows read one by one.
    pub(crate) async fn sizes(&self, mrs: &[MrKey]) -> Result<Vec<SizeAt>> {
        let mut by_repository: BTreeMap<&ProjectPath, Vec<u64>> = BTreeMap::new();
        for key in mrs {
            by_repository.entry(&key.project).or_default().push(key.number);
        }
        if by_repository.is_empty() {
            return Ok(vec![]);
        }
        let mut variables = serde_json::Map::new();
        let mut repositories = vec![];
        for (n, (project, numbers)) in by_repository.iter().enumerate() {
            let (owner, name) = owner_and_name(project)?;
            variables.insert(format!("o{n}"), json!(owner));
            variables.insert(format!("n{n}"), json!(name));
            let prs: String = numbers.iter().map(|k| format!(" p{k}: pullRequest(number: {k}) {{ {SIZE} }}")).collect();
            repositories.push(format!(" r{n}: repository(owner: $o{n}, name: $n{n}) {{{prs} }}"));
        }
        let declared: Vec<String> = (0..by_repository.len()).map(|n| format!("$o{n}: String!, $n{n}: String!")).collect();
        let query = format!("query Sizes({}) {{{} }}", declared.join(", "), repositories.concat());
        let body = json!({"query": query, "variables": variables});
        let answer: wire::Answer<SizesData> = self.http.post_json(self.graphql, &body).await?;
        let data = answer.into_answered_data()?;
        let alias: BTreeMap<&ProjectPath, usize> = by_repository.keys().enumerate().map(|(n, project)| (*project, n)).collect();
        let size_of = |key: &MrKey| {
            let repository = data.get(&format!("r{}", alias.get(&key.project)?))?.as_ref()?;
            let pr = repository.get(&format!("p{}", key.number))?.as_ref()?;
            let size = Size { additions: pr.additions, deletions: pr.deletions, files: pr.changed_files };
            Some(SizeAt { mr: MrHead { key: key.clone(), head: Sha::parse(&pr.head_ref_oid)? }, size })
        };
        Ok(mrs.iter().filter_map(size_of).collect())
    }

    /// Which of `numbers` in `project` are merged or closed: one query per fifty, each PR an alias.
    pub(crate) async fn finished(&self, project: &ProjectPath, numbers: &[u64]) -> Result<Vec<u64>> {
        let (owner, name) = owner_and_name(project)?;
        let mut done = vec![];
        for chunk in numbers.chunks(50) {
            let fields: String = chunk.iter().map(|n| format!(" p{n}: pullRequest(number: {n}) {{ state }}")).collect();
            let query = format!("query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{{fields} }} }}");
            let data: Value = self.graphql(&query, json!({"owner": owner, "name": name})).await?;
            let state = |n: &u64| data["repository"][format!("p{n}")]["state"].as_str().map(str::to_owned);
            done.extend(chunk.iter().filter(|n| state(n).is_some_and(|s| s != "OPEN")));
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::client;
    use super::*;
    use crate::forge::{self, MergeVerdict, ReviewState};
    use wiremock::matchers::{body_partial_json, body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// A queue straight from GraphQL answer bodies, for tests.
    fn queue_from_json(mine: &str, open: Option<(&str, &str)>) -> Result<Queue> {
        let merge_states = merge_states_of(serde_json::from_str::<wire::Answer<VerdictData>>(mine)?.into_data()?.authored);
        let mine: QueueData = serde_json::from_str::<wire::Answer<QueueData>>(mine)?.into_data()?;
        let Some((body, project)) = open else { return Ok(with_merge_states(queue_from(mine, None, vec![])?, &merge_states)) };
        let open: OpenData = serde_json::from_str::<wire::Answer<OpenData>>(body)?.into_data()?;
        queue_from(mine, Some(&project.into()), prs(open.repository.context("no repository")?.pull_requests.prs)?)
    }

    fn numbers(mrs: &[QueueMr]) -> Vec<u64> {
        mrs.iter().map(|m| m.number).collect()
    }

    #[test]
    fn the_queue_sorts_searches_into_sections_and_skips_non_prs() {
        let queue = queue_from_json(include_str!("../fixtures/queue.json"), None).unwrap();
        let sections = queue.sections(&[]);
        assert_eq!(queue.me, "nina".into());
        assert_eq!(numbers(&sections.to_review), [42, 40], "asked again after approving counts as asked");
        assert_eq!(numbers(&sections.done), [39]);
        assert_eq!(numbers(&sections.mine), [41]);
        assert_eq!(numbers(&sections.watching), [35]);
        let failing = &sections.to_review[0];
        assert_eq!(
            (failing.pipeline, failing.unresolved, failing.project.as_str()),
            (Some(forge::PipelineStatus::Failed), 1, "acme/widgets")
        );
        assert!(sections.done[0].conflicts);
        assert_eq!(sections.done[0].my_state(&"nina".into()), Some(ReviewState::Reviewed));
        assert!(sections.mine[0].approved && sections.mine[0].approved_by == ["lea"]);
    }

    #[test]
    fn my_own_rows_carry_the_merge_verdict_and_the_others_do_not() {
        let queue = queue_from_json(include_str!("../fixtures/queue.json"), None).unwrap();
        assert_eq!(queue.authored[0].merge_verdict, MergeVerdict::Mergeable);
        assert_eq!(queue.review_requested[0].merge_verdict, MergeVerdict::Unknown, "asked on my own PRs only");
    }

    /// The approvals my own row misses, changes being requested on it and GitHub giving `merge_state`.
    fn approvals_left_with_changes_requested(merge_state: &Value) -> Option<u32> {
        let mut answer: Value = serde_json::from_str(include_str!("../fixtures/queue.json")).unwrap();
        let mine = answer["data"]["authored"]["nodes"][0].as_object_mut().unwrap();
        mine.insert("mergeStateStatus".into(), merge_state.clone());
        mine.insert("reviewDecision".into(), json!("CHANGES_REQUESTED"));
        queue_from_json(&answer.to_string(), None).unwrap().authored[0].approvals_left
    }

    #[test]
    fn my_row_github_would_merge_misses_no_approval_though_changes_are_requested() {
        for state in ["CLEAN", "HAS_HOOKS", "UNSTABLE"] {
            assert_eq!(approvals_left_with_changes_requested(&json!(state)), Some(0), "{state}");
        }
    }

    #[test]
    fn my_row_github_does_not_call_mergeable_still_misses_an_approval() {
        for state in [json!("BLOCKED"), json!("UNKNOWN"), json!("QUEUED"), Value::Null] {
            assert_eq!(approvals_left_with_changes_requested(&state), Some(1), "{state}");
        }
    }

    #[test]
    fn a_pull_request_that_does_not_read_is_an_error_not_a_shorter_queue() {
        let nodes = Nodes { nodes: vec![json!({}), json!({"number": "forty-two"})] };
        assert!(prs(nodes).is_err());
    }

    #[test]
    fn a_search_hit_that_is_not_a_pull_request_is_skipped() {
        assert_eq!(prs(Nodes { nodes: vec![json!({}), Value::Null] }).unwrap(), []);
    }

    #[test]
    fn a_scoped_queue_adds_the_other_open_prs_of_the_repository() {
        let queue =
            queue_from_json(include_str!("../fixtures/queue.json"), Some((include_str!("../fixtures/open.json"), "acme/widgets"))).unwrap();
        let sections = queue.sections(&[]);
        assert_eq!(sections.open, [] as [QueueMr; 0]);
        assert_eq!(numbers(&sections.drafts), [44], "a draft PR waits apart from the open ones");
        assert!(sections.watching.is_empty(), "acme/infra is out of scope");
    }

    #[tokio::test]
    async fn a_repository_whose_open_prs_fail_leaves_my_searches_and_says_so() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("query Queue("))
            .respond_with(ResponseTemplate::new(200).set_body_string(include_str!("../fixtures/queue.json")))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("query Open("))
            .respond_with(ResponseTemplate::new(502))
            .mount(&server)
            .await;
        let Fetched { queue, missing } = client(&server).queue(Some(&"acme/widgets".into())).await.unwrap();
        assert_eq!(numbers(&queue.review_requested), [42, 40, 39]);
        assert_eq!(queue.open, [] as [QueueMr; 0]);
        let missing = missing.expect("the missing part is named");
        assert!(missing.starts_with("the open MRs of acme/widgets did not load"), "{missing}");
    }

    #[tokio::test]
    async fn the_next_page_of_open_prs_is_asked_from_where_the_last_one_ended() {
        let server = MockServer::start().await;
        for (after, next) in [(None, Some("abc")), (Some("abc"), None)] {
            let mut body: Value = serde_json::from_str(include_str!("../fixtures/open.json")).unwrap();
            body["data"]["repository"]["pullRequests"]["pageInfo"] = json!({"hasNextPage": next.is_some(), "endCursor": next});
            Mock::given(method("POST"))
                .and(body_partial_json(json!({"variables": {"owner": "acme", "after": after}})))
                .respond_with(ResponseTemplate::new(200).set_body_json(body))
                .expect(1)
                .mount(&server)
                .await;
        }
        let project = ProjectPath::from("acme/widgets");
        let client = client(&server);
        let open = OpenMrs::read(|after| client.open_page(&project, after)).await.unwrap();
        assert_eq!((open.mrs.len() % 2, open.is_cut), (0, false));
    }

    #[tokio::test]
    async fn a_verdict_query_that_fails_leaves_the_queue_whole_and_my_rows_unknown() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("query Queue("))
            .respond_with(ResponseTemplate::new(200).set_body_string(include_str!("../fixtures/queue.json")))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("query Verdicts("))
            .respond_with(ResponseTemplate::new(502))
            .mount(&server)
            .await;
        let Fetched { queue, missing } = client(&server).queue(None).await.unwrap();
        assert_eq!((numbers(&queue.authored), missing), (vec![41], None));
        assert_eq!(queue.authored[0].merge_verdict, MergeVerdict::Unknown);
    }

    #[tokio::test]
    async fn sizes_ask_every_pr_in_one_query_at_the_head_github_holds() {
        let server = MockServer::start().await;
        let pr = |head: &str, additions: u32| json!({"headRefOid": head, "additions": additions, "deletions": 1, "changedFiles": 2});
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("r1: repository(owner: $o1, name: $n1) { p42: pullRequest(number: 42)"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {"r0": {"p7": pr("c0ffee07", 3)}, "r1": {"p42": pr("c0ffee42", 412), "p40": null}},
                "errors": [{"type": "NOT_FOUND", "message": "Could not resolve to a PullRequest with the number of 40."}]
            })))
            .mount(&server)
            .await;
        let asked = [MrKey::new("acme/widgets", 42), MrKey::new("acme/widgets", 40), MrKey::new("acme/gadgets", 7)];
        let sizes = client(&server).sizes(&asked).await.unwrap();
        let counted: Vec<(u64, &str, u32)> = sizes.iter().map(|s| (s.mr.key.number, s.mr.head.as_str(), s.size.additions)).collect();
        assert_eq!(counted, [(42, "c0ffee42", 412), (7, "c0ffee07", 3)], "a PR GitHub did not answer has no size");
    }

    #[test]
    fn searches_are_scoped_with_repo() {
        let scoped = searches(Some(&"acme/widgets".into()));
        assert_eq!(scoped["requested"], "is:pr is:open archived:false review-requested:@me repo:acme/widgets");
        assert_eq!(searches(None)["reviewed"], "is:pr is:open archived:false reviewed-by:@me -author:@me");
    }

    #[tokio::test]
    async fn finished_asks_every_pr_in_one_query_and_names_the_closed_ones() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("p7: pullRequest(number: 7)"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"repository": {
                "p7": {"state": "MERGED"}, "p8": {"state": "OPEN"}, "p9": {"state": "CLOSED"}
            }}})))
            .mount(&server)
            .await;
        assert_eq!(client(&server).finished(&"acme/widgets".into(), &[7, 8, 9]).await.unwrap(), [7, 9]);
    }
}

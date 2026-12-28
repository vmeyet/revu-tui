//! GitHub's shapes, as REST and GraphQL send them, and their turn into the neutral model.
use crate::forge::http::Missing;
use crate::forge::{self, LineRef, PipelineStatus, Position, ProjectPath, QueueMr, Refs, ReviewState, ReviewerState, Side, Where};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::Deserialize;

/// A GraphQL answer: `data`, or the `errors` that stopped it.
#[derive(Deserialize)]
pub(crate) struct Answer<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Option<Vec<Message>>,
}

#[derive(Deserialize)]
struct Message {
    message: String,
    /// `NOT_FOUND` for a repository or a pull request that is not there, or that the token cannot see.
    #[serde(default, rename = "type")]
    kind: Option<String>,
}

impl<T> Answer<T> {
    /// The data GitHub answered, whatever failed beside it: a pull request that is gone costs only its own alias.
    pub(super) fn into_answered_data(self) -> Result<T> {
        let said = self.errors.iter().flatten().map(|e| e.message.as_str()).collect::<Vec<_>>().join("; ");
        self.data.with_context(|| format!("GraphQL: {said}"))
    }

    pub(super) fn into_data(self) -> Result<T> {
        let Some(errors) = self.errors.filter(|e| !e.is_empty()) else { return self.data.context("GraphQL answered without data") };
        let said = format!("GraphQL: {}", errors.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join("; "));
        if errors.iter().any(|e| e.kind.as_deref() == Some("NOT_FOUND")) {
            return Err(Missing(said).into());
        }
        bail!(said)
    }
}

/// GitHub errors are `{"message": …, "errors": [{"message": …}]}`; anything else is shown as is.
pub(crate) fn error_message(body: &str) -> String {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else { return body.trim().to_owned() };
    let head = value.get("message").and_then(serde_json::Value::as_str).unwrap_or_default();
    let details: Vec<&str> = value
        .get("errors")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("message").and_then(serde_json::Value::as_str).or_else(|| e.as_str()))
        .collect();
    match (head, details.is_empty()) {
        ("", true) => body.trim().to_owned(),
        (head, true) => head.to_owned(),
        (head, false) => format!("{head}: {}", details.join("; ")),
    }
}

/// A REST user: `/user`, a PR author.
#[derive(Deserialize)]
pub(super) struct RestUser {
    pub(crate) id: u64,
    pub(crate) login: String,
    #[serde(default)]
    pub(crate) name: Option<String>,
}

impl From<RestUser> for forge::User {
    fn from(u: RestUser) -> Self {
        let name = u.name.filter(|n| !n.is_empty()).unwrap_or_else(|| u.login.clone());
        Self { id: u.id, username: u.login, name }
    }
}

/// A GraphQL actor: a user (with a name and an id) or a bot (without); `None` once deleted.
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Actor {
    pub(crate) login: String,
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) database_id: Option<u64>,
    /// `User`, `Bot`; asked of those who reviewed a PR of the queue.
    #[serde(default, rename = "__typename")]
    kind: Option<String>,
}

impl Actor {
    fn is_bot(&self) -> bool {
        self.kind.as_deref() == Some("Bot")
    }
}

pub(super) fn user_of(actor: Option<Actor>) -> forge::User {
    let actor = actor.unwrap_or_else(|| Actor { login: "ghost".into(), ..Actor::default() });
    let name = actor.name.filter(|n| !n.is_empty()).unwrap_or_else(|| actor.login.clone());
    forge::User { id: actor.database_id.unwrap_or_default(), username: actor.login, name }
}

#[derive(Deserialize)]
pub(crate) struct Nodes<T> {
    pub(crate) nodes: Vec<T>,
}

impl<T> Default for Nodes<T> {
    fn default() -> Self {
        Self { nodes: vec![] }
    }
}

#[derive(Deserialize)]
pub(crate) struct Count {
    #[serde(rename = "totalCount")]
    pub(crate) total: u32,
}

#[derive(Deserialize)]
pub(super) struct Label {
    pub(crate) name: String,
}

#[derive(Deserialize)]
pub(crate) struct Review {
    #[serde(default)]
    pub(crate) author: Option<Actor>,
    pub(crate) state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ReviewRequest {
    #[serde(default, deserialize_with = "user_or_team")]
    pub(crate) requested_reviewer: Option<Actor>,
}

/// The user asked to review, or `None` for a team, which `... on User { login }` answers as `{}`.
fn user_or_team<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Actor>, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Asked {
        login: Option<String>,
        name: Option<String>,
        database_id: Option<u64>,
    }
    let asked = Option::<Asked>::deserialize(deserializer)?;
    Ok(asked.and_then(|asked| Some(Actor { login: asked.login?, name: asked.name, database_id: asked.database_id, kind: None })))
}

#[derive(Deserialize)]
pub(super) struct CommitNode {
    pub(crate) commit: Commit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Commit {
    #[serde(default)]
    pub(crate) status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
pub(crate) struct Rollup {
    pub(crate) state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResolvedFlag {
    pub(crate) is_resolved: bool,
}

/// A pull request as the queue fragment asks for it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueuePr {
    pub(crate) number: u64,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) body: Option<String>,
    pub(crate) is_draft: bool,
    pub(crate) url: String,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) head_ref_name: String,
    #[serde(default)]
    pub(crate) head_ref_oid: Option<String>,
    pub(crate) base_ref_name: String,
    #[serde(default)]
    pub(crate) mergeable: Option<String>,
    pub(crate) repository: Repository,
    #[serde(default)]
    pub(crate) author: Option<Actor>,
    #[serde(default)]
    pub(crate) review_decision: Option<String>,
    #[serde(default)]
    pub(crate) latest_reviews: Nodes<Review>,
    #[serde(default)]
    pub(crate) review_requests: Nodes<ReviewRequest>,
    #[serde(default)]
    pub(crate) commits: Nodes<CommitNode>,
    pub(crate) additions: u32,
    pub(crate) deletions: u32,
    pub(crate) changed_files: u32,
    #[serde(default)]
    pub(crate) review_threads: Nodes<ResolvedFlag>,
    #[serde(default)]
    pub(crate) labels: Nodes<Label>,
    pub(crate) comments: Count,
    /// Everyone who took part: the author, reviewers and commenters.
    #[serde(default)]
    pub(crate) participants: Nodes<Actor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Repository {
    pub(crate) name_with_owner: ProjectPath,
    /// Asked by the verdict query only.
    #[serde(default)]
    pub(crate) viewer_permission: Option<String>,
}

pub(super) fn pr_state(state: &str) -> forge::MrState {
    match state {
        "OPEN" => forge::MrState::Open,
        "MERGED" => forge::MrState::Merged,
        _ => forge::MrState::Closed,
    }
}

/// A review state as the queue sorts it: a pending request counts over any earlier review.
pub(crate) fn review_state(state: &str) -> ReviewState {
    match state {
        "APPROVED" => ReviewState::Approved,
        "CHANGES_REQUESTED" => ReviewState::RequestedChanges,
        "COMMENTED" => ReviewState::Reviewed,
        "DISMISSED" => ReviewState::Unapproved,
        "PENDING" => ReviewState::ReviewStarted,
        _ => ReviewState::Unreviewed,
    }
}

/// Every reviewer once: whoever is asked again reads as unreviewed, whatever they said before.
pub(crate) fn reviewers(requests: &Nodes<ReviewRequest>, reviews: &Nodes<Review>) -> Vec<ReviewerState> {
    let reviewer = |actor: &Actor, state| ReviewerState { username: actor.login.clone(), state, is_bot: actor.is_bot() };
    let asked = requests.nodes.iter().filter_map(|r| r.requested_reviewer.as_ref()).map(|a| reviewer(a, ReviewState::Unreviewed));
    let answered = reviews.nodes.iter().filter_map(|r| r.author.as_ref().map(|a| reviewer(a, review_state(&r.state))));
    let mut states: Vec<ReviewerState> = vec![];
    for reviewer in asked.chain(answered) {
        if !states.iter().any(|s| s.username == reviewer.username) {
            states.push(reviewer);
        }
    }
    states
}

/// What GitHub says about merging a PR, read the same from one PR and from a queue row.
pub(super) struct MergeFacts<'a> {
    pub(super) open: bool,
    pub(super) merge_state_status: Option<&'a str>,
    pub(super) review_decision: Option<&'a str>,
    pub(super) pipeline: Option<PipelineStatus>,
}

impl MergeFacts<'_> {
    /// GitHub's verdict on merging this PR, for me. `mergeStateStatus` leaves out my right to push to the
    /// repository, so `permission` decides first; GitHub may leave it out, and then revu cannot tell.
    pub(super) fn verdict(&self, permission: Option<&str>) -> forge::MergeVerdict {
        if !self.open {
            return forge::MergeVerdict::NotOpen;
        }
        match permission {
            Some("WRITE" | "MAINTAIN" | "ADMIN") => self.merge_state_verdict(),
            None => forge::MergeVerdict::Unknown,
            Some(_) => forge::MergeVerdict::NotAllowed,
        }
    }

    /// How many approvals are missing; `None` when GitHub gives no decision on the reviews.
    /// A PR no longer open, or that GitHub would merge, misses none: GitHub may say changes requested where no rule
    /// asks for an approval. Otherwise it gives a decision, never a count: any but approved means at least one.
    pub(super) fn approvals_left(&self) -> Option<u32> {
        if !self.open || self.merge_state_verdict() == forge::MergeVerdict::Mergeable {
            return Some(0);
        }
        match self.review_decision? {
            "APPROVED" => Some(0),
            _ => Some(1),
        }
    }

    /// `mergeStateStatus` as a verdict; a status missing, or newer than this list, is unknown.
    fn merge_state_verdict(&self) -> forge::MergeVerdict {
        match self.merge_state_status.unwrap_or_default() {
            "CLEAN" | "HAS_HOOKS" | "UNSTABLE" => forge::MergeVerdict::Mergeable,
            "UNKNOWN" => forge::MergeVerdict::Checking,
            "DIRTY" => forge::MergeVerdict::Conflicts,
            "BEHIND" => forge::MergeVerdict::Behind,
            "DRAFT" => forge::MergeVerdict::Draft,
            "BLOCKED" => self.blocked_by(),
            _ => forge::MergeVerdict::Unknown,
        }
    }

    /// GitHub's `BLOCKED` names no reason: the review decision, then the checks, say which one shows.
    /// Once approved, failing checks may not be the ones the branch requires, so the rule stays unnamed; running ones
    /// still name the wait, which auto-merge can take over.
    fn blocked_by(&self) -> forge::MergeVerdict {
        match (self.review_decision, self.pipeline) {
            (Some("CHANGES_REQUESTED"), _) => forge::MergeVerdict::ChangesRequested,
            (Some("REVIEW_REQUIRED"), _) => forge::MergeVerdict::NotApproved,
            (Some("APPROVED"), Some(PipelineStatus::Running)) => forge::MergeVerdict::PipelineRunning,
            (Some("APPROVED"), _) => forge::MergeVerdict::Blocked,
            (_, Some(PipelineStatus::Failed)) => forge::MergeVerdict::PipelineNotPassed,
            (_, Some(PipelineStatus::Running)) => forge::MergeVerdict::PipelineRunning,
            _ => forge::MergeVerdict::Blocked,
        }
    }
}

/// The check-run rollup of the newest commit, as a pipeline status.
pub(crate) fn pipeline(commits: &Nodes<CommitNode>) -> Option<PipelineStatus> {
    let state = commits.nodes.last()?.commit.status_check_rollup.as_ref()?.state.as_str();
    Some(match state {
        "SUCCESS" => PipelineStatus::Success,
        "FAILURE" | "ERROR" => PipelineStatus::Failed,
        _ => PipelineStatus::Running,
    })
}

impl From<QueuePr> for QueueMr {
    fn from(pr: QueuePr) -> Self {
        let pipeline = pipeline(&pr.commits);
        // The queue lists open PRs only, and asks their merge state apart, for mine alone.
        let facts = MergeFacts { open: true, merge_state_status: None, review_decision: pr.review_decision.as_deref(), pipeline };
        let approvals_left = facts.approvals_left();
        let author = user_of(pr.author);
        let approved_by: Vec<String> = pr
            .latest_reviews
            .nodes
            .iter()
            .filter(|r| r.state == "APPROVED")
            .filter_map(|r| r.author.as_ref().map(|a| a.login.clone()))
            .collect();
        Self {
            host: Where::Main,
            number: pr.number,
            project: pr.repository.name_with_owner,
            title: pr.title,
            description: pr.body.unwrap_or_default(),
            draft: pr.is_draft,
            web_url: pr.url,
            updated_at: pr.updated_at,
            created_at: pr.created_at,
            source_branch: pr.head_ref_name,
            target_branch: pr.base_ref_name,
            conflicts: pr.mergeable.as_deref() == Some("CONFLICTING"),
            author: author.username,
            author_name: author.name,
            approved: pr.review_decision.as_deref() == Some("APPROVED") || (pr.review_decision.is_none() && !approved_by.is_empty()),
            approved_by,
            approvals_left,
            reviewers: reviewers(&pr.review_requests, &pr.latest_reviews),
            merge_verdict: forge::MergeVerdict::Unknown,
            pipeline,
            head: pr.head_ref_oid.as_deref().and_then(forge::Sha::parse),
            size: Some(forge::Size { additions: pr.additions, deletions: pr.deletions, files: pr.changed_files }),
            unresolved: pr.review_threads.nodes.iter().filter(|t| !t.is_resolved).count() as u32,
            labels: pr.labels.nodes.into_iter().map(|l| l.name).collect(),
            notes: pr.comments.total + pr.review_threads.nodes.len() as u32,
            commenters: pr.participants.nodes.into_iter().map(|a| a.login).collect(),
            reason: None,
            worktree: None,
        }
    }
}

/// A diff line on one side, as GitHub names it (`LEFT` is the old file, `RIGHT` the new one).
fn line_on(side: &str, line: u32) -> LineRef {
    if side == "LEFT" { LineRef { old: Some(line), new: None } } else { LineRef { old: None, new: Some(line) } }
}

/// The side and number GitHub wants for a neutral line: the new file whenever the line is there.
pub(super) fn side_of(line: LineRef) -> Option<(&'static str, u32)> {
    let number = line.number()?;
    Some((if line.side() == Side::New { "RIGHT" } else { "LEFT" }, number))
}

/// A review thread's anchor, on `refs`; outdated threads fall back to where they were written.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Anchor {
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) is_outdated: bool,
    #[serde(default)]
    pub(crate) line: Option<u32>,
    #[serde(default)]
    pub(crate) original_line: Option<u32>,
    #[serde(default)]
    pub(crate) start_line: Option<u32>,
    #[serde(default)]
    pub(crate) original_start_line: Option<u32>,
    #[serde(default)]
    pub(crate) diff_side: Option<String>,
    #[serde(default)]
    pub(crate) start_diff_side: Option<String>,
    /// What the thread is on: lines, or the whole file at `path`.
    #[serde(default)]
    pub(crate) subject_type: SubjectType,
}

/// GitHub's `PullRequestReviewThreadSubjectType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SubjectType {
    #[default]
    Line,
    File,
}

impl Anchor {
    /// The path of the file a thread on a whole file is on.
    pub(crate) fn file_path(&self) -> Option<String> {
        (self.subject_type == SubjectType::File).then(|| self.path.clone())
    }

    /// GitHub may still give an outdated thread a `line`, over code that changed.
    pub(crate) fn lines(&self) -> forge::NoteLines {
        if self.is_outdated || self.line.is_none() { forge::NoteLines::Outdated } else { forge::NoteLines::Current }
    }

    /// Where a thread on lines hangs; none on a whole file, which has no line, current or original.
    pub(crate) fn position(&self, refs: &Refs) -> Option<Position> {
        if self.subject_type == SubjectType::File {
            return None;
        }
        let side = self.diff_side.as_deref().unwrap_or("RIGHT");
        let line = line_on(side, self.line.or(self.original_line)?);
        let start = self
            .start_line
            .or(self.original_start_line)
            .map(|n| line_on(self.start_diff_side.as_deref().unwrap_or(side), n))
            .filter(|start| *start != line);
        Some(Position { refs: refs.clone(), old_path: self.path.clone(), new_path: self.path.clone(), line, start })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs() -> Refs {
        Refs { base: "a".into(), start: "a".into(), head: "b".into() }
    }

    #[test]
    fn a_team_asked_to_review_reads_as_no_user() {
        let request = |json| serde_json::from_value::<ReviewRequest>(json).unwrap().requested_reviewer.map(|actor| actor.login);
        assert_eq!(request(serde_json::json!({"requestedReviewer": {}})), None);
        assert_eq!(request(serde_json::json!({"requestedReviewer": null})), None);
        assert_eq!(request(serde_json::json!({"requestedReviewer": {"login": "nina"}})), Some("nina".to_owned()));
    }

    mod properties {
        use super::super::*;
        use crate::diff::{LineKind, arbitrary};
        use crate::review::position::{for_line, for_range};
        use crate::review::tests::{lines_of, review_of};
        use proptest::prelude::*;

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(64))]

            #[test]
            fn removed_lines_go_left_and_every_other_line_right(generated in arbitrary::diff()) {
                let review = review_of(&generated.text());
                for at in lines_of(&review) {
                    let line = &review.files[0].hunks[at.hunk].lines[at.index];
                    let position = for_line(&review, at).unwrap();
                    let (side, number) = side_of(position.line).unwrap();
                    match line.kind {
                        LineKind::Removed => prop_assert_eq!((side, Some(number)), ("LEFT", line.old)),
                        LineKind::Added | LineKind::Context => prop_assert_eq!((side, Some(number)), ("RIGHT", line.new)),
                    }
                    let back = line_on(side, number);
                    prop_assert_eq!((back.side(), back.number()), (position.line.side(), position.line.number()));
                }
            }

            #[test]
            fn an_anchor_read_back_lands_on_the_same_side_and_line(generated in arbitrary::diff(), pick in any::<(prop::sample::Index, prop::sample::Index)>()) {
                let review = review_of(&generated.text());
                let lines = lines_of(&review);
                let (a, b) = (pick.0.index(lines.len()), pick.1.index(lines.len()));
                let (first, last) = (lines[a.min(b)], lines[a.max(b)]);
                let position = for_range(&review, first, last).unwrap();
                let (side, line) = side_of(position.line).unwrap();
                let (start_side, start_line) = side_of(position.start.unwrap()).unwrap();
                let anchor: Anchor = serde_json::from_value(serde_json::json!({
                    "path": position.new_path, "line": line, "diffSide": side, "startLine": start_line, "startDiffSide": start_side,
                }))
                .unwrap();
                let back = anchor.position(&position.refs).unwrap();
                prop_assert_eq!((back.line.side(), back.line.number()), (position.line.side(), position.line.number()));
                if let Some(start) = back.start {
                    prop_assert_eq!((start.side(), start.number()), (position.start.unwrap().side(), position.start.unwrap().number()));
                }
            }
        }
    }

    #[test]
    fn sides_map_both_ways() {
        let cases = [
            (LineRef { old: None, new: Some(14) }, ("RIGHT", 14)),
            (LineRef { old: Some(13), new: None }, ("LEFT", 13)),
            (LineRef { old: Some(12), new: Some(12) }, ("RIGHT", 12)),
        ];
        for (line, wire) in cases {
            assert_eq!(side_of(line), Some(wire), "{line:?}");
        }
        assert_eq!(line_on("LEFT", 3), LineRef { old: Some(3), new: None });
        assert_eq!(line_on("RIGHT", 3), LineRef { old: None, new: Some(3) });
    }

    #[test]
    fn anchors_become_positions_with_their_range_and_fall_back_when_outdated() {
        let one: Anchor = serde_json::from_value(serde_json::json!({"path": "src/a.rs", "line": 57, "diffSide": "RIGHT"})).unwrap();
        let position = one.position(&refs()).unwrap();
        assert_eq!((position.path(), position.line, position.start), ("src/a.rs", LineRef { old: None, new: Some(57) }, None));
        let range: Anchor = serde_json::from_value(
            serde_json::json!({"path": "src/a.rs", "line": 9, "startLine": 7, "diffSide": "LEFT", "startDiffSide": "LEFT"}),
        )
        .unwrap();
        assert_eq!(range.position(&refs()).unwrap().start, Some(LineRef { old: Some(7), new: None }));
        let outdated: Anchor = serde_json::from_value(serde_json::json!({"path": "x", "line": null, "originalLine": 4})).unwrap();
        assert_eq!(outdated.position(&refs()).unwrap().line.new, Some(4));
        let nowhere: Anchor = serde_json::from_value(serde_json::json!({"path": "x"})).unwrap();
        assert!(nowhere.position(&refs()).is_none());
    }

    #[test]
    fn a_thread_on_a_whole_file_is_on_its_path_and_on_no_line() {
        let on_file: Anchor = serde_json::from_value(serde_json::json!({"path": "src/a.rs", "line": null, "subjectType": "FILE"})).unwrap();
        assert_eq!((on_file.position(&refs()), on_file.file_path().as_deref()), (None, Some("src/a.rs")));
    }

    #[test]
    fn an_outdated_thread_on_lines_with_no_line_left_is_on_no_whole_file() {
        let outdated: Anchor =
            serde_json::from_value(serde_json::json!({"path": "x", "line": null, "originalLine": 4, "subjectType": "LINE"})).unwrap();
        assert_eq!((outdated.file_path(), outdated.position(&refs()).map(|p| p.line.new)), (None, Some(Some(4))));
    }

    #[test]
    fn a_new_request_outranks_an_earlier_review() {
        let requests: Nodes<ReviewRequest> =
            serde_json::from_value(serde_json::json!({"nodes": [{"requestedReviewer": {"login": "nina"}}, {"requestedReviewer": null}]}))
                .unwrap();
        let reviews: Nodes<Review> = serde_json::from_value(serde_json::json!({"nodes": [
            {"author": {"login": "nina"}, "state": "APPROVED"},
            {"author": {"login": "lea"}, "state": "CHANGES_REQUESTED"},
            {"author": {"login": "omar"}, "state": "COMMENTED"},
            {"author": {"__typename": "Bot", "login": "lint"}, "state": "COMMENTED"}
        ]}))
        .unwrap();
        let bots: Vec<bool> = reviewers(&requests, &reviews).iter().map(|r| r.is_bot).collect();
        assert_eq!(bots, [false, false, false, true]);
        let states: Vec<(String, ReviewState)> = reviewers(&requests, &reviews).into_iter().map(|r| (r.username, r.state)).collect();
        assert_eq!(
            states,
            [
                ("nina".into(), ReviewState::Unreviewed),
                ("lea".into(), ReviewState::RequestedChanges),
                ("omar".into(), ReviewState::Reviewed),
                ("lint".into(), ReviewState::Reviewed)
            ]
        );
    }

    #[test]
    fn rollups_read_like_pipelines() {
        let rollup = |state: &str| -> Nodes<CommitNode> {
            serde_json::from_value(serde_json::json!({"nodes": [{"commit": {"statusCheckRollup": {"state": state}}}]})).unwrap()
        };
        for (state, expected) in [
            ("SUCCESS", PipelineStatus::Success),
            ("FAILURE", PipelineStatus::Failed),
            ("ERROR", PipelineStatus::Failed),
            ("PENDING", PipelineStatus::Running),
            ("EXPECTED", PipelineStatus::Running),
        ] {
            assert_eq!(pipeline(&rollup(state)), Some(expected), "{state}");
        }
        let none: Nodes<CommitNode> =
            serde_json::from_value(serde_json::json!({"nodes": [{"commit": {"statusCheckRollup": null}}]})).unwrap();
        assert_eq!(pipeline(&none), None);
    }

    #[test]
    fn error_messages_join_the_details() {
        assert_eq!(
            error_message(r#"{"message":"Validation Failed","errors":[{"message":"line must be part of the diff"}]}"#),
            "Validation Failed: line must be part of the diff"
        );
        assert_eq!(error_message(r#"{"message":"Not Found"}"#), "Not Found");
        assert_eq!(error_message("<html>"), "<html>");
    }
}

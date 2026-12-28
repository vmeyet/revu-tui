//! GitLab's JSON as it comes and goes, and its conversion to and from the neutral model.
use crate::forge::{self, HeldDraftId, LineRef, NoteId, Refs, Sha, SuggestionId, ThreadId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct User {
    pub(crate) id: u64,
    pub(crate) username: String,
    pub(crate) name: String,
}

impl From<User> for forge::User {
    fn from(user: User) -> Self {
        Self { id: user.id, username: user.username, name: user.name }
    }
}

/// One merge request as `GET /projects/:id/merge_requests/:iid` returns it, plus its approvals.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct Mr {
    pub(crate) iid: u64,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) description: Option<String>,
    pub(crate) state: String,
    pub(crate) draft: bool,
    pub(crate) author: User,
    pub(crate) source_branch: String,
    pub(crate) target_branch: String,
    pub(crate) web_url: String,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) diff_refs: DiffRefs,
    #[serde(default)]
    pub(crate) head_pipeline: Option<Pipeline>,
    /// GitLab sends this count as a string, `"9"` or `"1000+"`.
    #[serde(default)]
    pub(crate) changes_count: Option<String>,
    #[serde(default)]
    pub(crate) has_conflicts: bool,
    #[serde(default)]
    pub(crate) reviewers: Vec<User>,
    #[serde(default)]
    pub(crate) labels: Vec<String>,
    #[serde(default)]
    pub(crate) approvals: Approvals,
    /// The project's squash setting as it applies to this MR.
    #[serde(default)]
    pub(crate) squash_on_merge: bool,
    #[serde(default)]
    pub(crate) squash: bool,
    #[serde(default)]
    pub(crate) force_remove_source_branch: Option<bool>,
    #[serde(default)]
    pub(crate) should_remove_source_branch: Option<bool>,
    #[serde(default)]
    pub(crate) detailed_merge_status: Option<String>,
    #[serde(default)]
    pub(crate) merge_when_pipeline_succeeds: bool,
    /// What I may do on this MR; only the answer for one MR carries it, a list does not.
    #[serde(default)]
    pub(crate) user: Option<Rights>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Rights {
    #[serde(default)]
    can_merge: Option<bool>,
}

impl Mr {
    /// The REST answer does not name its project's path; the caller asked by it and knows it.
    pub(crate) fn into_model(self, project: &forge::ProjectPath) -> forge::Mr {
        let can_merge = self.user.as_ref().and_then(|rights| rights.can_merge);
        forge::Mr {
            merge_verdict: super::merge::verdict(self.detailed_merge_status.as_deref(), can_merge),
            project: project.clone(),
            number: self.iid,
            title: self.title,
            description: self.description.unwrap_or_default(),
            state: mr_state(&self.state),
            draft: self.draft,
            author: self.author.into(),
            source_branch: self.source_branch,
            target_branch: self.target_branch,
            web_url: self.web_url,
            updated_at: self.updated_at,
            refs: self.diff_refs.into(),
            pipeline: self.head_pipeline.map(|p| forge::Pipeline { status: p.status, web_url: p.web_url }),
            changes_count: self.changes_count,
            conflicts: self.has_conflicts,
            reviewers: self.reviewers.into_iter().map(forge::User::from).collect(),
            labels: self.labels,
            approvals: self.approvals.into(),
            merge: forge::MergePlan {
                method: if self.squash_on_merge || self.squash { forge::MergeMethod::Squash } else { forge::MergeMethod::Merge },
                remove_branch: self.should_remove_source_branch.or(self.force_remove_source_branch).unwrap_or(false),
            },
            auto_merge: self.merge_when_pipeline_succeeds && mr_state(&self.state) == forge::MrState::Open,
            mine: false,
            uncommitted: 0,
            no_diff: None,
        }
    }
}

/// GitLab's `state` of an MR; `opened`, `locked` and anything newer read as open.
pub(super) fn mr_state(state: &str) -> forge::MrState {
    match state {
        "merged" => forge::MrState::Merged,
        "closed" => forge::MrState::Closed,
        _ => forge::MrState::Open,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DiffRefs {
    pub(crate) base_sha: Sha,
    pub(crate) head_sha: Sha,
    pub(crate) start_sha: Sha,
}

impl From<DiffRefs> for Refs {
    fn from(refs: DiffRefs) -> Self {
        Self { base: refs.base_sha, start: refs.start_sha, head: refs.head_sha }
    }
}

/// One file of `GET …/merge_requests/:iid/diffs`.
#[derive(Deserialize)]
pub(crate) struct DiffFile {
    pub(crate) diff: String,
    pub(crate) old_path: String,
    pub(crate) new_path: String,
    #[serde(default)]
    pub(crate) a_mode: String,
    #[serde(default)]
    pub(crate) b_mode: String,
    #[serde(default)]
    pub(crate) new_file: bool,
    #[serde(default)]
    pub(crate) renamed_file: bool,
    #[serde(default)]
    pub(crate) deleted_file: bool,
    #[serde(default)]
    pub(crate) too_large: bool,
    /// Set on a file whose diff GitLab holds back, or only folds in its own page: then the diff is there.
    #[serde(default)]
    pub(crate) collapsed: bool,
}

impl From<DiffFile> for forge::DiffFile {
    fn from(file: DiffFile) -> Self {
        let change = match () {
            () if file.new_file => forge::FileKind::Added,
            () if file.deleted_file => forge::FileKind::Deleted,
            () if file.renamed_file => forge::FileKind::Renamed,
            () if file.diff.is_empty() && file.a_mode != file.b_mode => forge::FileKind::Mode,
            () => forge::FileKind::Modified,
        };
        let too_large = file.too_large || (file.collapsed && file.diff.is_empty());
        Self { diff: file.diff, old_path: file.old_path, new_path: file.new_path, change, too_large }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Pipeline {
    pub(crate) status: forge::PipelineStatus,
    #[serde(default)]
    pub(crate) web_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Approvals {
    pub(crate) approved: bool,
    #[serde(default)]
    pub(crate) approvals_left: u32,
    #[serde(default)]
    pub(crate) user_has_approved: bool,
    #[serde(default)]
    pub(crate) user_can_approve: bool,
    #[serde(default, deserialize_with = "nested_users")]
    pub(crate) approved_by: Vec<User>,
}

impl From<Approvals> for forge::Approvals {
    fn from(a: Approvals) -> Self {
        Self {
            approved: a.approved,
            approvals_left: a.approvals_left,
            user_has_approved: a.user_has_approved,
            user_can_approve: a.user_can_approve,
            approved_by: a.approved_by.into_iter().map(forge::User::from).collect(),
        }
    }
}

fn nested_users<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<User>, D::Error> {
    #[derive(Deserialize)]
    struct Approver {
        user: User,
    }
    Ok(Vec::<Approver>::deserialize(d)?.into_iter().map(|a| a.user).collect())
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct Discussion {
    pub(crate) id: ThreadId,
    pub(crate) notes: Vec<Note>,
}

impl From<Discussion> for forge::Discussion {
    fn from(d: Discussion) -> Self {
        Self { id: d.id, notes: d.notes.into_iter().map(forge::Note::from).collect() }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub(crate) struct Note {
    pub(crate) id: NoteId,
    /// `DiffNote` on a line of the diff.
    #[serde(default, rename = "type")]
    pub(crate) kind: Option<String>,
    pub(crate) body: String,
    pub(crate) author: User,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
    #[serde(default)]
    pub(crate) system: bool,
    #[serde(default)]
    pub(crate) resolvable: bool,
    #[serde(default)]
    pub(crate) resolved: Option<bool>,
    #[serde(default)]
    pub(crate) position: Option<Position>,
    #[serde(default)]
    pub(crate) suggestions: Vec<SuggestionWire>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SuggestionWire {
    pub(crate) id: SuggestionId,
    #[serde(default)]
    pub(crate) applied: bool,
    #[serde(default)]
    pub(crate) appliable: bool,
}

impl From<Note> for forge::Note {
    fn from(n: Note) -> Self {
        let file_path = n.position.as_ref().and_then(Position::file_path);
        Self {
            id: n.id,
            body: n.body,
            author: n.author.into(),
            created_at: n.created_at,
            updated_at: n.updated_at,
            system: n.system,
            resolvable: n.resolvable,
            resolved: n.resolved.unwrap_or(false),
            position: n.position.and_then(Position::into_model),
            file_path,
            suggestions: n
                .suggestions
                .into_iter()
                .map(|s| forge::Applicable { id: s.id, applied: s.applied, appliable: s.appliable })
                .collect(),
            reactions: vec![],
            node: None,
            kind: Some(if n.kind.as_deref() == Some("DiffNote") { forge::NoteKind::Inline } else { forge::NoteKind::General }),
            lines: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Position {
    pub(crate) base_sha: String,
    pub(crate) head_sha: String,
    pub(crate) start_sha: String,
    pub(crate) position_type: String,
    #[serde(default)]
    pub(crate) old_path: Option<String>,
    #[serde(default)]
    pub(crate) new_path: Option<String>,
    #[serde(default)]
    pub(crate) old_line: Option<u32>,
    #[serde(default)]
    pub(crate) new_line: Option<u32>,
    #[serde(default)]
    pub(crate) line_range: Option<LineRange>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LineRange {
    pub(crate) start: LineCode,
    pub(crate) end: LineCode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LineCode {
    #[serde(default)]
    pub(crate) line_code: Option<String>,
    #[serde(rename = "type", default)]
    pub(crate) kind: Option<String>,
    #[serde(default)]
    pub(crate) old_line: Option<u32>,
    #[serde(default)]
    pub(crate) new_line: Option<u32>,
}

impl Position {
    /// Only a note on text lines hangs on a line; one on an image, or with a sha that is not one,
    /// is a note on the MR here, so one odd note does not lose every thread. A note on a whole file says its `file_path`.
    fn into_model(self) -> Option<forge::Position> {
        if self.position_type != "text" {
            return None;
        }
        let line = LineRef { old: self.old_line, new: self.new_line };
        line.number()?;
        let new_path = self.new_path.clone().or_else(|| self.old_path.clone())?;
        Some(forge::Position {
            refs: Refs { base: Sha::parse(&self.base_sha)?, start: Sha::parse(&self.start_sha)?, head: Sha::parse(&self.head_sha)? },
            old_path: self.old_path.unwrap_or_else(|| new_path.clone()),
            new_path,
            line,
            start: self.line_range.map(|range| LineRef { old: range.start.old_line, new: range.start.new_line }),
        })
    }

    /// The path a note on a whole file is on: its new one, the old one for a deleted file.
    fn file_path(&self) -> Option<String> {
        if self.position_type != "file" {
            return None;
        }
        self.new_path.clone().or_else(|| self.old_path.clone())
    }

    /// GitLab's shape for a neutral position: the three SHAs, both paths, and for a range the
    /// `line_code` of each edge.
    pub(super) fn from_model(position: &forge::Position) -> Self {
        Self {
            base_sha: position.refs.base.to_string(),
            head_sha: position.refs.head.to_string(),
            start_sha: position.refs.start.to_string(),
            position_type: "text".into(),
            old_path: Some(position.old_path.clone()),
            new_path: Some(position.new_path.clone()),
            old_line: position.line.old,
            new_line: position.line.new,
            line_range: position.start.map(|start| LineRange { start: code_of(position, start), end: code_of(position, position.line) }),
        }
    }
}

/// One edge of a range: its `line_code`, and `type` "old" for a removed line, "new" for an added one.
fn code_of(position: &forge::Position, line: LineRef) -> LineCode {
    let (path, kind) = match (line.old, line.new) {
        (Some(_), None) => (&position.old_path, Some("old".into())),
        (None, Some(_)) => (&position.new_path, Some("new".into())),
        _ => (&position.new_path, None),
    };
    LineCode { line_code: Some(line_code(path, line.old, line.new)), kind, old_line: line.old, new_line: line.new }
}

/// `sha1(path)_old_new`, GitLab's name for one diff line; a missing side is `0`.
pub(super) fn line_code(path: &str, old: Option<u32>, new: Option<u32>) -> String {
    let digest = sha1_smol::Sha1::from(path.as_bytes()).digest().to_string();
    format!("{digest}_{}_{}", old.unwrap_or(0), new.unwrap_or(0))
}

/// One of my unpublished review comments, as `GET …/draft_notes` returns it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct DraftNote {
    pub(crate) id: HeldDraftId,
    pub(crate) note: String,
    #[serde(default)]
    pub(crate) discussion_id: Option<ThreadId>,
    #[serde(default)]
    pub(crate) resolve_discussion: bool,
    #[serde(default)]
    pub(crate) line_code: Option<String>,
    /// GitLab sends a position of nulls for a note on the MR itself; that reads as `None`.
    #[serde(default, deserialize_with = "anchored_position")]
    pub(crate) position: Option<Position>,
}

impl From<DraftNote> for forge::Draft {
    fn from(d: DraftNote) -> Self {
        Self {
            id: d.id,
            body: d.note,
            position: d.position.and_then(Position::into_model),
            reply_to: d.discussion_id,
            resolve: d.resolve_discussion,
        }
    }
}

fn anchored_position<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Position>, D::Error> {
    let raw = serde_json::Value::deserialize(d)?;
    if raw.get("head_sha").is_none_or(serde_json::Value::is_null) {
        return Ok(None);
    }
    serde_json::from_value(raw).map(Some).map_err(serde::de::Error::custom)
}

/// What `POST …/draft_notes` needs; `position` anchors it to a line, `in_reply_to_discussion_id` to a thread.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct NewDraft {
    pub(crate) note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) position: Option<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) in_reply_to_discussion_id: Option<ThreadId>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) resolve_discussion: bool,
}

impl From<&forge::NewDraft> for NewDraft {
    fn from(draft: &forge::NewDraft) -> Self {
        Self {
            note: draft.body.clone(),
            position: draft.position.as_ref().map(Position::from_model),
            in_reply_to_discussion_id: draft.reply_to.clone(),
            resolve_discussion: draft.resolve,
        }
    }
}

/// GitLab answers errors as `{"message": …}` or `{"error": …}`; anything else is shown as is.
pub(crate) fn error_message(body: &str) -> String {
    let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let found = parsed.as_ref().and_then(|v| v.get("message").or_else(|| v.get("error")));
    match found {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => body.trim().to_owned(),
    }
}

/// GitLab answers turned into the neutral model, for tests anywhere in the crate.
#[cfg(test)]
pub(crate) mod fixture {
    use super::{super::graphql, Discussion, Mr};
    use crate::forge::{self, MrKey, Queue};
    use serde::de::DeserializeOwned;

    pub(crate) fn parse<T: DeserializeOwned>(json: &str) -> T {
        serde_json::from_str(json).expect("fixture parses")
    }

    /// An MR from its REST answer; the project path comes from its `web_url`.
    pub(crate) fn mr(json: &str) -> forge::Mr {
        let wire: Mr = parse(json);
        let project = wire.web_url.split("/-/merge_requests/").next().and_then(|u| u.splitn(4, '/').nth(3)).map(forge::ProjectPath::from);
        wire.into_model(&project.expect("the web_url names the project"))
    }

    pub(crate) fn discussion(json: &str) -> forge::Discussion {
        parse::<Discussion>(json).into()
    }

    /// A queue from a GraphQL answer body.
    pub(crate) fn queue(body: &str) -> Queue {
        graphql::queue_from_json(body, None).expect("queue fixture parses")
    }

    /// The same, scoped to `project`: one body carries both answers, `currentUser` and `project`.
    pub(crate) fn queue_in(body: &str, project: &str) -> Queue {
        graphql::queue_from_json(body, Some(project)).expect("queue fixture parses")
    }

    /// One to-do item as `GET /todos` lists it: a mention of me on MR `iid` of `project`, its link ending in `url_tail`.
    pub(crate) fn todo(id: u64, project: &str, iid: u64, state: &str, url_tail: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id, "action_name": "mentioned", "target_type": "MergeRequest", "state": "pending",
            "project": {"id": 7, "path_with_namespace": project},
            "target_url": format!("https://gitlab.com/{project}/-/merge_requests/{iid}{url_tail}"),
            "target": {
                "id": 1000 + iid, "iid": iid, "title": "feat: count the widgets", "description": "", "state": state, "draft": false,
                "author": {"id": 5, "username": "omar", "name": "Omar"}, "source_branch": "feat/count", "target_branch": "main",
                "web_url": format!("https://gitlab.com/{project}/-/merge_requests/{iid}"),
                "created_at": "2026-09-20T10:00:00Z", "updated_at": "2026-09-22T10:00:00Z", "labels": ["backend"]
            }
        })
    }

    /// MR `iid` of `project` as a merge request list carries it.
    pub(crate) fn hit(project: &str, iid: u64, state: &str) -> serde_json::Value {
        let mut mr = todo(1, project, iid, state, "")["target"].take();
        mr["references"] = serde_json::json!({"full": format!("{project}!{iid}")});
        mr
    }

    /// The MR every fixture talks about.
    pub(crate) fn key() -> MrKey {
        MrKey::new("acme/widgets", 42)
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{discussion, parse};
    use super::*;

    fn sha(path: &str) -> String {
        sha1_smol::Sha1::from(path.as_bytes()).digest().to_string()
    }

    #[test]
    fn file_kinds_follow_the_flags_and_an_empty_body_with_new_modes() {
        let kind = |extra: serde_json::Value| {
            let mut file = serde_json::json!({"diff": "@@ -1 +1 @@\n-a\n+b\n", "old_path": "a.rs", "new_path": "a.rs"});
            file.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            forge::DiffFile::from(parse::<DiffFile>(&file.to_string())).change
        };
        assert_eq!(kind(serde_json::json!({"new_file": true})), forge::FileKind::Added);
        assert_eq!(kind(serde_json::json!({"deleted_file": true})), forge::FileKind::Deleted);
        assert_eq!(kind(serde_json::json!({"renamed_file": true})), forge::FileKind::Renamed);
        assert_eq!(kind(serde_json::json!({"diff": "", "a_mode": "100644", "b_mode": "100755"})), forge::FileKind::Mode);
        assert_eq!(kind(serde_json::json!({"a_mode": "100644", "b_mode": "100755"})), forge::FileKind::Modified);
        assert_eq!(kind(serde_json::json!({})), forge::FileKind::Modified);
    }

    #[test]
    fn a_collapsed_file_is_too_large_only_when_its_diff_is_held_back() {
        let is_too_large = |diff: &str| {
            let file = serde_json::json!({"diff": diff, "old_path": "a.rs", "new_path": "a.rs", "collapsed": true});
            forge::DiffFile::from(parse::<DiffFile>(&file.to_string())).too_large
        };
        assert!(is_too_large(""));
        assert!(!is_too_large("@@ -1 +1 @@\n-a\n+b\n"));
    }

    fn refs() -> Refs {
        Refs { base: "a".into(), start: "a".into(), head: "b".into() }
    }

    fn at(line: LineRef, start: Option<LineRef>) -> forge::Position {
        forge::Position { refs: refs(), old_path: "src/pay/charge.rs".into(), new_path: "src/pay/charge.rs".into(), line, start }
    }

    mod properties {
        use super::super::*;
        use crate::diff::arbitrary;
        use crate::review::position::{for_line, for_range};
        use crate::review::tests::{lines_of, review_of};
        use proptest::prelude::*;

        fn check_edge(code: &LineCode, line: LineRef, position: &forge::Position) -> Result<(), TestCaseError> {
            let (path, kind) = match (line.old, line.new) {
                (Some(_), None) => (&position.old_path, Some("old")),
                (None, Some(_)) => (&position.new_path, Some("new")),
                _ => (&position.new_path, None),
            };
            prop_assert_eq!(code.kind.as_deref(), kind);
            prop_assert_eq!((code.old_line, code.new_line), (line.old, line.new));
            prop_assert_eq!(code.line_code.clone(), Some(line_code(path, line.old, line.new)));
            Ok(())
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(64))]

            #[test]
            fn a_line_goes_out_with_its_numbers_and_comes_back_whole(generated in arbitrary::diff()) {
                let review = review_of(&generated.text());
                for at in lines_of(&review) {
                    let position = for_line(&review, at).unwrap();
                    let wire = Position::from_model(&position);
                    prop_assert_eq!((wire.old_line, wire.new_line), (position.line.old, position.line.new));
                    prop_assert_eq!(wire.line_range.clone(), None);
                    prop_assert_eq!(wire.into_model(), Some(position));
                }
            }

            #[test]
            fn a_range_names_each_edge_the_way_gitlab_does(generated in arbitrary::diff(), pick in any::<(prop::sample::Index, prop::sample::Index)>()) {
                let review = review_of(&generated.text());
                let lines = lines_of(&review);
                let (a, b) = (pick.0.index(lines.len()), pick.1.index(lines.len()));
                let (first, last) = (lines[a.min(b)], lines[a.max(b)]);
                let position = for_range(&review, first, last).unwrap();
                let wire = Position::from_model(&position);
                let range = wire.line_range.clone().unwrap();
                check_edge(&range.start, position.start.unwrap(), &position)?;
                check_edge(&range.end, position.line, &position)?;
                prop_assert_eq!(wire.into_model(), Some(position));
            }
        }
    }

    #[test]
    fn error_message_reads_both_shapes() {
        assert_eq!(error_message(r#"{"message":"401 Unauthorized"}"#), "401 Unauthorized");
        assert_eq!(error_message(r#"{"error":"invalid_token"}"#), "invalid_token");
        assert_eq!(error_message("<html>gateway</html>"), "<html>gateway</html>");
    }

    #[test]
    fn approvals_flatten_the_nested_users() {
        let approvals: Approvals = parse(
            r#"{"approved": true, "approvals_left": 0, "approved_by": [{"user": {"id": 2, "username": "nina", "name": "Nina"}, "approved_at": "2026-09-22T10:00:00Z"}]}"#,
        );
        let approvals = forge::Approvals::from(approvals);
        assert_eq!(approvals.approved_by.iter().map(|u| u.username.as_str()).collect::<Vec<_>>(), ["nina"]);
    }

    #[test]
    fn draft_note_with_a_null_position_is_unanchored() {
        let drafts: Vec<DraftNote> = parse(include_str!("fixtures/draft_notes.json"));
        assert_eq!(drafts[1].line_code.as_deref(), Some("2f1d_0_13"));
        let drafts: Vec<forge::Draft> = drafts.into_iter().map(forge::Draft::from).collect();
        assert_eq!(drafts[0].position, None);
        assert_eq!(drafts[0].reply_to, Some("6a9c1750".into()));
        let anchored = drafts[1].position.as_ref().unwrap();
        assert_eq!((anchored.new_path.as_str(), anchored.line.new), ("src/pay/charge.rs", Some(13)));
    }

    #[test]
    fn new_draft_serialises_only_what_is_set() {
        let plain = serde_json::to_value(NewDraft::from(&forge::NewDraft { body: "hi".into(), ..forge::NewDraft::default() })).unwrap();
        assert_eq!(plain, serde_json::json!({"note": "hi"}));
        let added = LineRef { old: None, new: Some(3) };
        let anchored = forge::NewDraft { body: "hi".into(), position: Some(at(added, None)), ..forge::NewDraft::default() };
        let json = serde_json::to_value(NewDraft::from(&anchored)).unwrap();
        assert_eq!(json["position"]["new_line"], 3);
        assert_eq!(json["position"]["old_line"], serde_json::Value::Null);
        assert_eq!(json["position"]["position_type"], "text");
        assert_eq!((json["position"]["base_sha"].as_str(), json["position"]["head_sha"].as_str()), (Some("a"), Some("b")));
    }

    #[test]
    fn mr_level_note_has_no_position_and_a_diff_note_has_one() {
        let plain = discussion(include_str!("fixtures/discussions.json"));
        assert!(!plain.notes[0].resolvable);
        assert_eq!(plain.notes[0].position, None);
        let diff = discussion(include_str!("fixtures/diff_note.json"));
        let position = diff.notes[0].position.as_ref().unwrap();
        assert_eq!((position.new_path.as_str(), position.line), ("src/pay/charge.rs", LineRef { old: None, new: Some(57) }));
    }

    #[test]
    fn a_note_on_a_line_is_inline_and_any_other_is_general() {
        let kind = |json: &str| discussion(json).notes[0].kind;
        assert_eq!(kind(include_str!("fixtures/diff_note.json")), Some(forge::NoteKind::Inline));
        assert_eq!(kind(include_str!("fixtures/discussions.json")), Some(forge::NoteKind::General));
    }

    #[test]
    fn an_image_position_hangs_nowhere() {
        let mut note: Note = parse::<Discussion>(include_str!("fixtures/diff_note.json")).notes.remove(0);
        note.position = note.position.map(|p| Position { position_type: "image".into(), ..p });
        assert_eq!(forge::Note::from(note).position, None);
    }

    #[test]
    fn a_file_position_is_on_its_new_path_and_on_no_line() {
        let mut note: Note = parse::<Discussion>(include_str!("fixtures/diff_note.json")).notes.remove(0);
        let on_file = |p: Position| Position { position_type: "file".into(), old_path: Some("src/pay/old.rs".into()), new_line: None, ..p };
        note.position = note.position.map(on_file);
        let note = forge::Note::from(note);
        assert_eq!((note.position, note.file_path.as_deref()), (None, Some("src/pay/charge.rs")));
    }

    #[test]
    fn a_line_position_is_on_no_whole_file() {
        let note: Note = parse::<Discussion>(include_str!("fixtures/diff_note.json")).notes.remove(0);
        assert_eq!(forge::Note::from(note).file_path, None);
    }

    #[test]
    fn a_position_with_a_sha_that_is_not_one_hangs_nowhere() {
        let mut note: Note = parse::<Discussion>(include_str!("fixtures/diff_note.json")).notes.remove(0);
        note.position = note.position.map(|p| Position { head_sha: "../x".into(), ..p });
        assert_eq!(forge::Note::from(note).position, None);
    }

    #[test]
    fn line_code_hashes_the_path_and_zeroes_the_missing_side() {
        assert_eq!(sha("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(line_code("abc", None, Some(13)), "a9993e364706816aba3e25717850c26c9cd0d89d_0_13");
        assert_eq!(line_code("abc", Some(13), None), "a9993e364706816aba3e25717850c26c9cd0d89d_13_0");
        assert_eq!(line_code("abc", Some(12), Some(12)), "a9993e364706816aba3e25717850c26c9cd0d89d_12_12");
    }

    #[test]
    fn one_line_positions_carry_the_numbers_of_their_side() {
        let cases = [
            (LineRef { old: Some(12), new: Some(12) }, Some(12), Some(12), "context carries both"),
            (LineRef { old: Some(13), new: None }, Some(13), None, "removed carries old only"),
            (LineRef { old: None, new: Some(13) }, None, Some(13), "added carries new only"),
        ];
        for (line, old, new, why) in cases {
            let wire = Position::from_model(&at(line, None));
            assert_eq!((wire.old_line, wire.new_line), (old, new), "{why}");
            assert_eq!(wire.line_range, None, "{why}");
            assert_eq!((wire.base_sha.as_str(), wire.head_sha.as_str(), wire.start_sha.as_str()), ("a", "b", "a"));
            assert_eq!(wire.clone().into_model(), Some(at(line, None)), "{why}: round trip");
        }
    }

    #[test]
    fn a_range_names_both_edges_with_their_line_codes() {
        let start = LineRef { old: Some(13), new: None };
        let end = LineRef { old: None, new: Some(14) };
        let wire = Position::from_model(&at(end, Some(start)));
        assert_eq!((wire.old_line, wire.new_line), (None, Some(14)), "the end line is an added one");
        let range = wire.line_range.clone().unwrap();
        let path = sha("src/pay/charge.rs");
        assert_eq!(
            range.start,
            LineCode { line_code: Some(format!("{path}_13_0")), kind: Some("old".into()), old_line: Some(13), new_line: None }
        );
        assert_eq!(
            range.end,
            LineCode { line_code: Some(format!("{path}_0_14")), kind: Some("new".into()), old_line: None, new_line: Some(14) }
        );
        let context = LineRef { old: Some(14), new: Some(15) };
        assert_eq!(Position::from_model(&at(end, Some(context))).line_range.unwrap().start.kind, None, "context start");
        assert_eq!(wire.into_model(), Some(at(end, Some(start))), "round trip");
    }
}

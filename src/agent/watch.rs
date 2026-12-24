//! What every session is doing, with the facts that tie it to an MR or a branch; read from the agent, never written.
use super::{Agent, Branch, Harness, Kept, Session, SessionState, Stop, Subject, claude, worktree};
use crate::cache::{Cache, keys};
use crate::forge::{MrKey, ProjectPath};
use crate::log::without_output;
use crate::mrref::mr_page;
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// The sessions of one look, and what the reader read of their work.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    pub(crate) sessions: Vec<Arc<Watched>>,
    /// When the reader last read what the agents did in each MR.
    pub(crate) last_read: HashMap<MrKey, DateTime<Utc>>,
}

impl Listing {
    /// `sessions` with what revu remembers of them. `subjects` are what the reader may have opened one for, and `cache_of` is the
    /// cache of a subject's host, none for a host revu cannot reach.
    pub(crate) fn new<'c>(sessions: Vec<Watched>, subjects: &[Subject], cache_of: impl Fn(&MrKey) -> Option<&'c Cache>) -> Self {
        let mut remembered = remembered_by_session(subjects, &cache_of);
        let keys = subjects.iter().map(Subject::key);
        let last_read = keys.filter_map(|key| Some((key.clone(), cache_of(key)?.agent_read_at(key)?))).collect();
        let with_memory = |watched: Watched| {
            let remembered_for = remembered.remove(&watched.session.resume_id).unwrap_or_default();
            let read_at = session_read_at(&watched, &cache_of);
            Arc::new(Watched { remembered_for, read_at, ..watched })
        };
        Self { sessions: sessions.into_iter().map(with_memory).collect(), last_read }
    }
}

/// A session that has a state, and what is known of the work it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Watched {
    pub(crate) session: Session,
    pub(crate) state: SessionState,
    /// When it asked, finished or stopped; for one at work, when it started, as nothing says when its turn did.
    pub(crate) since: Option<DateTime<Utc>>,
    /// What it asks the reader, on one line; `None` too when Claude Code did not write the question down.
    pub(crate) question: Option<String>,
    /// The MRs and branches whose session revu remembers it as.
    pub(crate) remembered_for: Vec<MrKey>,
    /// When the reader last opened it as the one of its branch, which no MR has yet.
    pub(crate) read_at: Option<DateTime<Utc>>,
    /// `None` outside a linked worktree: any session may start in the main checkout, whatever its branch is now.
    pub(crate) branch: Option<ProjectBranch>,
    /// The pages of the MRs its state lists, as `mr_page` writes them.
    pub(crate) mr_pages: Vec<String>,
}

/// A branch checked out in a worktree of a project's checkout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectBranch {
    pub(crate) project: ProjectPath,
    pub(crate) name: String,
}

/// When the reader last opened a session with no MR, as nothing else says they read it; one file per session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReadSession {
    at: DateTime<Utc>,
}

/// Keeps that the reader opened `session`, the one of `branch`, at `at`.
pub(crate) fn mark_session_read(cache: &Cache, branch: &Branch, session: &Session, at: DateTime<Utc>) -> Result<()> {
    cache.write(&keys::read_session(&branch.key, &session.resume_id), &ReadSession { at })
}

/// When the reader last opened the `watched` session as the one of its branch, once it finished.
fn session_read_at<'c>(watched: &Watched, cache_of: impl Fn(&MrKey) -> Option<&'c Cache>) -> Option<DateTime<Utc>> {
    let branch = watched.branch.as_ref().filter(|_| watched.state == SessionState::Done)?;
    let key = branch.key_with_no_mr();
    let read: ReadSession = cache_of(&key)?.read(&keys::read_session(&key, &watched.session.resume_id))?;
    Some(read.at)
}

impl ProjectBranch {
    /// Names where revu keeps what it knows of a branch with no MR: no MR has the number 0.
    pub(crate) fn key_with_no_mr(&self) -> MrKey {
        MrKey::new(self.project.clone(), 0)
    }
}

impl Agent {
    /// Every session with a state, read in one listing, before revu says what it remembers of each. Empty under
    /// `[agent] start`: revu cannot ask that agent. An error once `stop` is asked while it lists them.
    pub(crate) fn sessions(&self, stop: Stop) -> Result<Vec<Watched>> {
        let Harness::Claude { jobs } = &self.harness else { return Ok(vec![]) };
        let sessions = claude::every_session(self.run.as_ref(), Some(stop))?;
        let worktrees = if sessions.is_empty() { vec![] } else { self.linked_worktrees() };
        let watched = sessions.into_iter().filter_map(|session| {
            let state = session.state?;
            let job = claude::read_job(jobs, &session.id).unwrap_or_default();
            Some(Watched {
                state,
                since: job.since(state).or(session.started),
                remembered_for: vec![],
                read_at: None,
                branch: branch_of(&session.dir, &worktrees),
                mr_pages: job.links.iter().map(|link| mr_page(link)).filter(|page| !page.is_empty()).collect(),
                question: job.question.filter(|_| state == SessionState::Waiting),
                session,
            })
        });
        Ok(watched.collect())
    }

    /// The linked worktrees of every checkout, each with its project; a checkout git cannot read has none, which is logged.
    fn linked_worktrees(&self) -> Vec<(worktree::Linked, ProjectPath)> {
        let of_checkout = |(project, checkout): (&String, &std::path::PathBuf)| {
            let project = ProjectPath::parse(project).filter(|_| self.run.has_folder(checkout))?;
            let linked = worktree::linked(self.run.as_ref(), checkout)
                .inspect_err(|error| tracing::warn!("the sessions of {project} go by no branch: {}", without_output(error)))
                .ok()?;
            Some(linked.into_iter().map(move |folder| (folder, project.clone())))
        };
        self.checkouts.iter().filter_map(of_checkout).flatten().collect()
    }
}

/// What revu remembers each session for, by the id that resumes it.
fn remembered_by_session<'c>(subjects: &[Subject], cache_of: impl Fn(&MrKey) -> Option<&'c Cache>) -> HashMap<String, Vec<MrKey>> {
    let mut remembered: HashMap<String, Vec<MrKey>> = HashMap::new();
    for subject in subjects {
        let kept = cache_of(subject.key()).and_then(|cache| cache.read::<Kept>(&subject.cache_key()));
        if let Some(id) = kept.and_then(|kept| kept.id) {
            remembered.entry(id).or_default().push(subject.key().clone());
        }
    }
    remembered
}

/// The branch of the worktree `dir` is in, the innermost one when they are nested.
fn branch_of(dir: &Path, worktrees: &[(worktree::Linked, ProjectPath)]) -> Option<ProjectBranch> {
    let holding = worktrees.iter().filter(|(linked, _)| dir.starts_with(&linked.dir));
    let (linked, project) = holding.max_by_key(|(linked, _)| linked.dir.components().count())?;
    Some(ProjectBranch { project: project.clone(), name: linked.branch.clone() })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{REPO, Script, WORKTREE, agent, branch, cache, claude, mr};
    use super::*;
    use std::path::PathBuf;

    const LIST: &str = "claude agents --json --all";
    const WORKTREES: &str = "git worktree list --porcelain";
    const LINKED: &str = "worktree /code/widgets\nHEAD aaaa\nbranch refs/heads/main\n\nworktree /code/widgets/.claude/worktrees/feat+checkout\nHEAD bbbb\nbranch refs/heads/feat/checkout\n";

    fn item(id: &str, state: &str, dir: &str) -> String {
        let process = if matches!(state, "working" | "blocked") { r#""status": "idle", "# } else { "" };
        format!(
            r#"{{"id": "{id}", "sessionId": "{id}-0000", "name": "progress\nof the job", "cwd": "{dir}", "kind": "background", {process}"state": "{state}", "startedAt": 1788220800000}}"#
        )
    }

    fn job(jobs: &Path, id: &str, state: &str) {
        std::fs::create_dir_all(jobs.join(id)).unwrap();
        std::fs::write(jobs.join(id).join("state.json"), state).unwrap();
    }

    /// The sessions of `items`, with git listing the worktree of `feat/checkout`.
    fn sessions_in(jobs: &Path, items: &[String]) -> Vec<Watched> {
        let script = Script::default().says(LIST, &format!("[{}]", items.join(","))).says(WORKTREES, LINKED);
        claude(script, jobs, false).0.sessions(Stop::default()).unwrap()
    }

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }

    #[test]
    fn one_listing_gives_every_session_with_the_mrs_revu_remembers_it_for() {
        let jobs = tempfile::tempdir().unwrap();
        let listed = format!("[{},{}]", item("ab12cd34", "blocked", REPO), item("ma1n0000", "working", REPO));
        let (agent, script) = claude(Script::default().says(LIST, &listed), jobs.path(), false);
        let (_dir, cache) = cache();
        let kept = |id: &str| Kept { name: "x".into(), dir: REPO.into(), id: Some(id.into()), pane: None };
        cache.write(&keys::session(&mr().key), &kept("ab12cd34-0000")).unwrap();
        cache.write(&Subject::Branch(branch()).cache_key(), &kept("ma1n0000-0000")).unwrap();
        let read_at = at("2026-09-02T10:00:00Z");
        cache.write(&keys::state(&mr().key), &serde_json::json!({"agent_read_at": read_at})).unwrap();
        let listing =
            Listing::new(agent.sessions(Stop::default()).unwrap(), &[Subject::Mr(mr()), Subject::Branch(branch())], |_| Some(&cache));
        assert_eq!(listing.last_read, HashMap::from([(mr().key, read_at)]));
        let found: Vec<_> = listing.sessions.iter().map(|watched| (watched.state, watched.remembered_for.clone())).collect();
        assert_eq!(found, [(SessionState::Waiting, vec![mr().key]), (SessionState::Working, vec![branch().key])]);
        assert_eq!(script.lines(), [LIST, WORKTREES]);
    }

    #[test]
    fn the_agent_of_start_gives_no_session_and_runs_nothing() {
        let (agent, script) = agent(Harness::Custom { start: "aider".into(), open: None }, Script::default(), false);
        assert_eq!(agent.sessions(Stop::default()).unwrap(), []);
        assert_eq!(script.lines(), [] as [String; 0]);
    }

    #[test]
    fn a_session_goes_by_the_branch_of_its_worktree_and_by_none_in_the_main_checkout() {
        let jobs = tempfile::tempdir().unwrap();
        let nested = format!("{WORKTREE}/src");
        let watched =
            sessions_in(jobs.path(), &[item("a", "working", &nested), item("b", "working", REPO), item("c", "working", "/elsewhere")]);
        let expected = ProjectBranch { project: "acme/widgets".into(), name: "feat/checkout".into() };
        let branches: Vec<_> = watched.iter().map(|watched| watched.branch.clone()).collect();
        assert_eq!(branches, [Some(expected), None, None]);
    }

    #[test]
    fn a_checkout_git_cannot_read_leaves_its_sessions_without_a_branch() {
        let jobs = tempfile::tempdir().unwrap();
        let script = Script::default()
            .says(LIST, &format!("[{}]", item("a", "working", WORKTREE)))
            .fails(WORKTREES, "`git worktree` failed: broken");
        let watched = claude(script, jobs.path(), false).0.sessions(Stop::default()).unwrap();
        assert_eq!(watched[0].branch, None);
    }

    #[test]
    fn each_finished_session_of_a_branch_says_when_the_reader_opened_it() {
        let (_dir, cache) = cache();
        let project_branch = ProjectBranch { project: "acme/widgets".into(), name: "feat/checkout".into() };
        let opened = Branch { key: project_branch.key_with_no_mr(), name: project_branch.name, ..branch() };
        let read_at = |state: &str| -> Vec<Option<DateTime<Utc>>> {
            let listed = ["one", "two", "unread"].map(|id| item(id, state, WORKTREE)).join(",");
            let script = Script::default().says(LIST, &format!("[{listed}]")).says(WORKTREES, LINKED);
            let sessions = claude(script, Path::new("/revu-no-such-folder"), false).0.sessions(Stop::default()).unwrap();
            let days = ["2026-09-02T10:00:00Z", "2026-09-03T10:00:00Z"].map(at);
            for (watched, day) in sessions.iter().zip(days) {
                mark_session_read(&cache, &opened, &watched.session, day).unwrap();
            }
            Listing::new(sessions, &[], |_| Some(&cache)).sessions.iter().map(|watched| watched.read_at).collect()
        };
        assert_eq!(read_at("done"), [Some(at("2026-09-02T10:00:00Z")), Some(at("2026-09-03T10:00:00Z")), None]);
        assert_eq!(read_at("working"), [None; 3]);
    }

    #[test]
    fn a_question_shows_on_one_line_while_the_session_waits_and_never_after() {
        let jobs = tempfile::tempdir().unwrap();
        let state = r#"{"needs": "One table,\n\u202e\u0007 or two?", "updatedAt": "2026-09-02T10:00:00Z"}"#;
        job(jobs.path(), "a", state);
        job(jobs.path(), "b", state);
        let watched = sessions_in(jobs.path(), &[item("a", "blocked", REPO), item("b", "stopped", REPO), item("c", "blocked", REPO)]);
        let questions: Vec<_> = watched.iter().map(|watched| watched.question.as_deref()).collect();
        assert_eq!(questions, [Some("One table, or two?"), None, None], "the last one has no state to read");
        assert_eq!(watched[0].since, Some(at("2026-09-02T10:00:00Z")));
        assert_eq!(watched[2].since, Some(at("2026-09-01T00:00:00Z")), "when it started");
    }

    #[test]
    fn a_long_question_is_cut() {
        let jobs = tempfile::tempdir().unwrap();
        job(jobs.path(), "a", &serde_json::json!({"needs": "why ".repeat(1_000)}).to_string());
        let question = sessions_in(jobs.path(), &[item("a", "blocked", REPO)])[0].question.clone().unwrap();
        assert!(question.chars().count() <= 400 && question.ends_with('…'), "{question}");
    }

    #[test]
    fn a_finished_session_dates_from_the_end_of_its_turn_and_one_at_work_from_its_start() {
        let jobs = tempfile::tempdir().unwrap();
        for id in ["a", "b"] {
            job(jobs.path(), id, r#"{"lastTerminalAt": "2026-09-02T10:00:00Z", "updatedAt": "2026-09-03T10:00:00Z"}"#);
        }
        let watched = sessions_in(jobs.path(), &[item("a", "done", REPO), item("b", "working", REPO)]);
        assert_eq!((watched[0].since, watched[1].since), (Some(at("2026-09-02T10:00:00Z")), Some(at("2026-09-01T00:00:00Z"))));
    }

    #[test]
    fn the_mrs_a_state_lists_are_kept_as_pages() {
        let jobs = tempfile::tempdir().unwrap();
        job(jobs.path(), "a", r#"{"children": [{"href": "https://gitlab.com/acme/widgets/-/merge_requests/42"}, {"href": ""}]}"#);
        assert_eq!(sessions_in(jobs.path(), &[item("a", "done", REPO)])[0].mr_pages, ["gitlab.com/acme/widgets/merge_requests/42"]);
    }

    #[test]
    fn a_worktree_whose_folder_is_gone_or_with_no_branch_ties_nothing() {
        let listed = format!("{LINKED}prunable gone\n\nworktree /code/widgets/.claude/worktrees/x\nHEAD cccc\ndetached\n");
        let (agent, _) = claude(Script::default().says(WORKTREES, &listed), &PathBuf::from("/revu-no-such-folder"), false);
        assert_eq!(agent.linked_worktrees().len(), 0);
    }
}

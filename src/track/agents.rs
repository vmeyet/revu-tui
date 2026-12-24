//! The coding agents at work on the steps of the tracks. Only a fact puts a session on a step: revu remembers it for an MR of
//! the step, its worktree is on the step's branch, or its own state lists an MR of the step.
use super::{Member, Outline, Plan, Plans, StepId, Track};
use crate::agent::{ProjectBranch, Session, SessionState, Watched, mr_page, one_line, shortened};
use crate::forge::{Identities, MrKey, ProjectPath};
use chrono::{DateTime, Utc};
use serde::{Serialize, Serializer};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const NAME_CHARS: usize = 80;

/// The fact that puts a session on a step, the most direct first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TiedBy {
    Remembered,
    Branch,
    Listed,
}

/// A session on a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StepAgent {
    watched: Arc<Watched>,
    pub(crate) tied_by: TiedBy,
    /// The MR of the step it works on; `None` when only the plan puts it there.
    mr: Option<MrKey>,
}

impl StepAgent {
    pub(crate) fn state(&self) -> SessionState {
        self.watched.state
    }

    pub(crate) fn session(&self) -> &Session {
        &self.watched.session
    }

    pub(crate) fn since(&self) -> Option<DateTime<Utc>> {
        self.watched.since
    }

    /// The most pressing first: one that asks, one at work, one that finished, then the last to move.
    fn rank(&self) -> (u8, Reverse<Option<DateTime<Utc>>>, TiedBy) {
        let pressing = match self.state() {
            SessionState::Waiting => 0,
            SessionState::Working => 1,
            SessionState::Done => 2,
            SessionState::Stopped => 3,
        };
        (pressing, Reverse(self.since()), self.tied_by)
    }
}

/// What the lists say of a session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct AgentFacts {
    name: String,
    state: SessionState,
    since: Option<DateTime<Utc>>,
    question: Option<String>,
}

impl From<&Watched> for AgentFacts {
    fn from(watched: &Watched) -> Self {
        Self { name: name_of(watched), state: watched.state, since: watched.since, question: watched.question.clone() }
    }
}

impl Serialize for StepAgent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Tied<'a> {
            #[serde(flatten)]
            facts: AgentFacts,
            tied_by: TiedBy,
            mr: Option<&'a MrKey>,
        }
        Tied { facts: AgentFacts::from(self.watched.as_ref()), tied_by: self.tied_by, mr: self.mr.as_ref() }.serialize(serializer)
    }
}

fn name_of(watched: &Watched) -> String {
    shortened(&one_line(&watched.session.name), NAME_CHARS)
}

/// The agents that ask or work, wherever they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AgentCounts {
    pub(crate) asking: usize,
    pub(crate) working: usize,
    /// Those of them on no step of the tracks shown.
    pub(crate) in_no_track: Vec<Arc<Watched>>,
}

impl AgentCounts {
    pub(crate) fn new(tracks: &[Track], sessions: &[Arc<Watched>]) -> Self {
        let with = |state: SessionState| sessions.iter().filter(move |watched| watched.state == state);
        let (asking, working) = (with(SessionState::Waiting), with(SessionState::Working));
        let agents = tracks.iter().flat_map(|track| &track.steps).flat_map(|step| &step.agents);
        let on_a_step: HashSet<&str> = agents.map(|agent| agent.session().id.as_str()).collect();
        let in_no_track = asking.clone().chain(working.clone()).filter(|watched| !on_a_step.contains(watched.session.id.as_str()));
        Self { asking: asking.count(), working: working.count(), in_no_track: in_no_track.cloned().collect() }
    }

    /// `2 agents ask you`, `4 working` and `1 agent in no track`, each only when there are some.
    pub(crate) fn words(&self) -> [Option<String>; 3] {
        let agents = |count: usize| if count == 1 { "1 agent".to_owned() } else { format!("{count} agents") };
        let some = |count: usize| Some(count).filter(|&count| count > 0);
        let asks = |count: usize| if count == 1 { "asks" } else { "ask" };
        let working = |count: usize| if self.asking == 0 { format!("{} working", agents(count)) } else { format!("{count} working") };
        [
            some(self.asking).map(|count| format!("{} {} you", agents(count), asks(count))),
            some(self.working).map(working),
            some(self.in_no_track.len()).map(|count| format!("{} in no track", agents(count))),
        ]
    }
}

/// A step by its place in the outlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct StepAt {
    pub(super) track: usize,
    pub(super) step: usize,
}

/// The sessions on each step of `outlines`, the most pressing first.
pub(super) fn agents_on(
    outlines: &[Outline],
    plans: Option<&Plans>,
    me: &Identities,
    sessions: &[Arc<Watched>],
) -> HashMap<StepAt, Vec<StepAgent>> {
    let mut agents: HashMap<StepAt, Vec<StepAgent>> = HashMap::new();
    if sessions.is_empty() {
        return agents;
    }
    let steps = StepsByFact::new(outlines, plans, me, sessions);
    for watched in sessions {
        for Tie { at, tied_by, mr, .. } in steps.ties_of(watched) {
            agents.entry(at).or_default().push(StepAgent { watched: Arc::clone(watched), tied_by, mr });
        }
    }
    for on_step in agents.values_mut() {
        on_step.sort_by_key(StepAgent::rank);
    }
    agents
}

/// A fact that puts a session on a step, and the MR of the step it leads to.
struct Tie {
    at: StepAt,
    tied_by: TiedBy,
    mr: Option<MrKey>,
    is_open: bool,
}

impl Tie {
    fn to_mr((at, member): MrAt<'_>, tied_by: TiedBy) -> Self {
        Self { at, tied_by, mr: Some(member.mr.key()), is_open: member.is_open() }
    }

    fn to_step(at: StepAt) -> Self {
        Self { at, tied_by: TiedBy::Branch, mr: None, is_open: false }
    }
}

type MrAt<'a> = (StepAt, &'a Member);

/// The steps each fact of a session leads to.
struct StepsByFact<'a> {
    by_mr: HashMap<MrKey, Vec<MrAt<'a>>>,
    by_page: HashMap<String, Vec<MrAt<'a>>>,
    /// By the project and the branch of my MRs of the main host. Someone else's may come from a fork, whose branch is not the
    /// one of my worktree.
    by_branch: HashMap<(String, &'a str), Vec<MrAt<'a>>>,
    /// The steps no MR of that branch does, by the project of the plans and what the branch ends with: `export-c`.
    by_plan: HashMap<(String, String), Vec<StepAt>>,
}

impl<'a> StepsByFact<'a> {
    fn new(outlines: &'a [Outline], plans: Option<&Plans>, me: &Identities, sessions: &[Arc<Watched>]) -> Self {
        let by_plan = plans.map(|plans| steps_named_by_branches(outlines, plans, sessions)).unwrap_or_default();
        let mut steps = Self { by_mr: HashMap::new(), by_page: HashMap::new(), by_branch: HashMap::new(), by_plan };
        for (track, outline) in outlines.iter().enumerate() {
            for (step, listed) in outline.steps.iter().enumerate() {
                for member in &listed.mrs {
                    let (mr, at) = (&member.mr, (StepAt { track, step }, member));
                    steps.by_mr.entry(mr.key()).or_default().push(at);
                    steps.by_page.entry(mr_page(&mr.web_url)).or_default().push(at);
                    if mr.host.is_main() && me.on_row(mr).is(&mr.author) {
                        steps.by_branch.entry((folded(&mr.project), &mr.source_branch)).or_default().push(at);
                    }
                }
            }
        }
        steps
    }

    /// Every step `watched` is on, once each: by an open MR first, then by the most direct fact.
    fn ties_of(&self, watched: &Watched) -> Vec<Tie> {
        let remembered = watched.remembered_for.iter().filter_map(|key| self.by_mr.get(key)).flatten();
        let remembered = remembered.map(|at| Tie::to_mr(*at, TiedBy::Remembered));
        let on_branch = watched.branch.iter().flat_map(|branch| self.ties_of_branch(branch));
        let listed = watched.mr_pages.iter().filter_map(|page| self.by_page.get(page)).flatten();
        let listed = listed.map(|at| Tie::to_mr(*at, TiedBy::Listed));
        let mut ties: Vec<Tie> = remembered.chain(on_branch).chain(listed).collect();
        ties.sort_by_key(|tie| (tie.at, !tie.is_open, tie.tied_by));
        ties.dedup_by_key(|tie| tie.at);
        ties
    }

    /// To my MRs of this branch, else to the step an MR of it would join.
    fn ties_of_branch(&self, branch: &ProjectBranch) -> Vec<Tie> {
        let project = folded(&branch.project);
        if let Some(found) = self.by_branch.get(&(project.clone(), &branch.name)) {
            return found.iter().map(|at| Tie::to_mr(*at, TiedBy::Branch)).collect();
        }
        let named = self.by_plan.get(&(project, tail_of(&branch.name)));
        named.into_iter().flatten().copied().map(Tie::to_step).collect()
    }
}

/// The steps the branches of `sessions` name, by what each branch ends with. One that fits several plans names none, whether or
/// not all of them are tracks.
fn steps_named_by_branches(outlines: &[Outline], plans: &Plans, sessions: &[Arc<Watched>]) -> HashMap<(String, String), Vec<StepAt>> {
    let project = folded(&plans.project);
    let branches = sessions.iter().filter_map(|watched| watched.branch.as_ref()).filter(|branch| folded(&branch.project) == project);
    let tails: HashSet<String> = branches.map(|branch| tail_of(&branch.name)).collect();
    let slugs: Vec<(&Plan, String)> =
        plans.plans.iter().flat_map(|plan| plan.slugs().map(move |slug| (plan, slug.to_lowercase()))).collect();
    let steps_of = |tail: String| {
        let named = slugs.iter().filter_map(|(plan, slug)| {
            let id = tail.strip_prefix(slug.as_str())?.strip_prefix('-')?;
            let step = plan.steps.iter().find(|step| step.id.0.to_lowercase() == id)?;
            Some((plan.notes.path.as_str(), &step.id))
        });
        let named: HashSet<(&str, &StepId)> = named.collect();
        let (path, _) = named.iter().next()?;
        let track = outlines.iter().position(|outline| outline.plan.as_ref().is_some_and(|plan| plan.path == *path))?;
        let is_in_one_plan = named.iter().all(|(other, _)| other == path);
        let steps = outlines[track].steps.iter().enumerate().filter(|(_, step)| step.notes.is_some() && named.contains(&(path, &step.id)));
        let steps = steps.map(|(step, _)| StepAt { track, step }).collect();
        is_in_one_plan.then(|| ((project.clone(), tail), steps))
    };
    tails.into_iter().filter_map(steps_of).collect()
}

/// `export-c` for `feat/Export-C`.
fn tail_of(branch: &str) -> String {
    branch.rsplit('/').next().unwrap_or_default().to_lowercase()
}

/// In lower case, as a forge finds a project whatever its case.
fn folded(project: &ProjectPath) -> String {
    project.as_str().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::super::Memory;
    use super::super::fixture::{self, mr, session};
    use super::*;
    use crate::forge::{QueueMr, Sections, Where};
    use SessionState::{Done, Stopped, Waiting, Working};

    /// The tracks of my `mine` MRs and of the export plan, with `sessions` on them.
    fn tracks(mine: Vec<QueueMr>, sessions: Vec<Watched>) -> Vec<Track> {
        let steps = "## Steps\n- [x] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Bar.** Needs A.\n- [ ] **D. Link.** Needs B.\n";
        let plans = ["export", "import"].map(|name| Plan::parse(&format!("docs/plans/{name}.md"), steps).unwrap());
        let [export, import] = plans.map(|plan| plan.with_my_change(true));
        let plans = Plans { project: "acme/widgets".into(), plans: vec![export, import] };
        let sessions: Vec<Arc<Watched>> = sessions.into_iter().map(Arc::new).collect();
        let sections = Sections { mine, ..Sections::default() };
        fixture::tracks_with(&sections, Some(&plans), &Memory::default(), &sessions)
    }

    fn on_branch(project: &str, name: &str, watched: Watched) -> Watched {
        Watched { branch: Some(ProjectBranch { project: project.into(), name: name.into() }), ..watched }
    }

    /// Each step with an agent, as `export B: rows Branch`.
    fn on_steps(tracks: &[Track]) -> Vec<String> {
        let mut found: Vec<String> = tracks
            .iter()
            .flat_map(|track| track.steps.iter().map(move |step| (track, step)))
            .flat_map(|(track, step)| {
                let agents = step.agents.iter();
                agents.map(move |agent| format!("{} {}: {} {:?}", track.name, step.id, agent.session().name, agent.tied_by))
            })
            .collect();
        found.sort();
        found
    }

    /// My MR of the step B, on a branch that does not name it.
    fn rows() -> QueueMr {
        let url = "https://gitlab.com/acme/widgets/-/merge_requests/42".to_owned();
        QueueMr { description: "Plan: docs/plans/export.md#B".into(), web_url: url, ..mr(42, "nina", "stream", "main") }
    }

    #[test]
    fn a_session_is_on_the_step_of_its_mr_by_each_of_the_three_facts() {
        let page = mr_page(&rows().web_url);
        let sessions = vec![
            Watched { remembered_for: vec![rows().key()], ..session("one", Stopped) },
            on_branch("Acme/Widgets", "stream", session("two", Stopped)),
            Watched { mr_pages: vec![page], ..session("three", Stopped) },
        ];
        assert_eq!(
            on_steps(&tracks(vec![rows()], sessions)),
            ["export B: one Remembered", "export B: three Listed", "export B: two Branch"]
        );
    }

    #[test]
    fn the_same_branch_in_another_project_or_on_another_host_ties_nothing() {
        let elsewhere = on_branch("acme/gadgets", "stream", session("one", Working));
        assert_eq!(on_steps(&tracks(vec![rows()], vec![elsewhere])), [] as [String; 0]);
        let stack = [mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a")];
        let there = stack.map(|mr| QueueMr { host: Where::Other("github.com".into()), ..mr }).to_vec();
        assert_eq!(on_steps(&tracks(there, vec![on_branch("acme/widgets", "a", session("one", Working))])), [] as [String; 0]);
    }

    #[test]
    fn a_step_with_no_mr_goes_by_the_plan_and_the_letter_its_branch_ends_with() {
        let on = |branch: &str| on_steps(&tracks(vec![], vec![on_branch("acme/widgets", branch, session("bar", Working))]));
        assert_eq!(on("feat/export-c"), ["export C: bar Branch"]);
        for branch in ["feat/export", "feat/c", "export-c/x", "feat/exports-c", "feat/export-z"] {
            assert_eq!(on(branch), [] as [String; 0], "{branch}");
        }
    }

    #[test]
    fn the_branch_of_an_mr_someone_else_opened_ties_nothing_as_it_may_be_a_forks() {
        let theirs = QueueMr { author: "omar".into(), ..rows() };
        let tracks = tracks(vec![theirs], vec![on_branch("acme/widgets", "stream", session("rows", Working))]);
        assert_eq!(on_steps(&tracks), [] as [String; 0]);
    }

    #[test]
    fn of_several_sessions_the_one_that_asks_comes_first_then_the_one_at_work_then_one_that_finished() {
        let later =
            |hours: i64, watched: Watched| Watched { since: watched.since.map(|at| at + chrono::Duration::hours(hours)), ..watched };
        let all = [session("old", Done), later(9, session("late", Stopped)), later(1, session("work", Working)), session("asks", Waiting)];
        let sessions = all.map(|watched| on_branch("acme/widgets", "stream", watched)).to_vec();
        let tracks = tracks(vec![rows()], sessions);
        let on_b = tracks.iter().flat_map(|track| &track.steps).find(|step| !step.agents.is_empty()).unwrap();
        let names: Vec<&str> = on_b.agents.iter().map(|agent| agent.session().name.as_str()).collect();
        assert_eq!(names, ["asks", "work", "old", "late"]);
    }

    #[test]
    fn agents_on_no_step_are_counted_apart_so_none_is_lost() {
        let sessions = vec![
            on_branch("acme/widgets", "stream", session("rows", Waiting)),
            session("loose", Waiting),
            session("far", Working),
            session("old", Done),
        ];
        let counts = AgentCounts::new(&tracks(vec![rows()], sessions.clone()), &sessions.into_iter().map(Arc::new).collect::<Vec<_>>());
        assert_eq!(counts.words().map(Option::unwrap), ["2 agents ask you", "1 working", "2 agents in no track"]);
        let one = AgentCounts::new(&[], &[Arc::new(session("far", Working))]);
        assert_eq!(one.words(), [None, Some("1 agent working".into()), Some("1 agent in no track".into())]);
    }

    #[test]
    fn the_name_of_a_session_is_one_short_line() {
        let named = Watched {
            session: Session { name: format!("two\nlines {}", "x".repeat(200)), ..session("a", Done).session },
            ..session("a", Done)
        };
        let name = name_of(&named);
        assert!(name.starts_with("two lines x") && name.chars().count() == NAME_CHARS, "{name}");
    }
}

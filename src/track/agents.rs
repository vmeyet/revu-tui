//! The coding agents at work on the steps of the tracks. Only a fact puts a session on a step: revu remembers it for an MR of
//! the step, its worktree is on the step's branch, or its own state lists an MR of the step.
use super::{Member, Move, Outline, Plan, Plans, Stage, StepId, Track, Turn, Who};
use crate::agent::{ProjectBranch, Session, SessionState, Watched, one_line, shortened};
use crate::forge::{Identities, MrKey, ProjectPath};
use crate::mrref::mr_page;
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

impl TiedBy {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Remembered => "revu opened it for the MR",
            Self::Branch => "it is on the branch of the step",
            Self::Listed => "it lists the MR among its own",
        }
    }
}

/// A session on a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StepAgent {
    watched: Arc<Watched>,
    pub(crate) tied_by: TiedBy,
    /// The MRs of the step it works on, the open ones first; none when only the name of its branch puts it there.
    mrs: Vec<MrKey>,
    /// Of all the steps the session is on, this is the one where it waits on me, so it waits once.
    waits_here: bool,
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

    /// The MRs of the step it works on, the open ones first.
    pub(super) fn mrs(&self) -> &[MrKey] {
        &self.mrs
    }

    /// Whether it is the one that gives the step `turn`.
    pub(super) fn gives(&self, turn: &Turn) -> bool {
        let state = match turn.my_move() {
            Some(Move::AnswerAgent) => SessionState::Waiting,
            Some(Move::ReadAgent) => SessionState::Done,
            _ => return false,
        };
        let is_read = state == SessionState::Done && self.mrs.is_empty() && self.is_session_read();
        self.waits_here && !is_read && self.state() == state && turn.mr.as_ref().is_none_or(|mr| self.mrs.contains(mr))
    }

    /// Whether it finished on the MR `key` after that was `last_read`.
    pub(crate) fn is_unread_on(&self, key: &MrKey, last_read: Option<DateTime<Utc>>) -> bool {
        self.state() == SessionState::Done && self.mrs.contains(key) && !is_read(&self.watched, last_read)
    }

    /// The branch of its worktree.
    pub(crate) fn branch(&self) -> Option<&ProjectBranch> {
        self.watched.branch.as_ref()
    }

    /// With no MR of it to read, whether the reader opened its session since it finished.
    fn is_session_read(&self) -> bool {
        is_read(&self.watched, self.watched.read_at)
    }

    /// Its name on one short line.
    pub(crate) fn name(&self) -> String {
        name_of(&self.watched)
    }

    pub(crate) fn question(&self) -> Option<&str> {
        self.watched.question.as_deref()
    }

    /// What it asks me on this step and on no other.
    pub(crate) fn asks_here(&self) -> Option<&str> {
        self.question().filter(|_| self.waits_here)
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

    /// It asks or works on this step, though the step merged and no other one is left for it.
    pub(super) fn is_left_here(&self) -> bool {
        self.waits_here && matches!(self.state(), SessionState::Waiting | SessionState::Working)
    }

    /// Whether it has a say in who moves this step.
    fn has_a_say(&self) -> bool {
        match self.state() {
            SessionState::Waiting | SessionState::Done => self.waits_here,
            SessionState::Working => true,
            SessionState::Stopped => false,
        }
    }

    fn asks(&self, mr: Option<MrKey>) -> Turn {
        self.turn(Who::Me { next_move: Move::AnswerAgent }, "its agent waits for your answer", mr)
    }

    fn works(&self, mr: Option<MrKey>) -> Turn {
        self.turn(Who::Agent, "its agent is at work", mr)
    }

    fn finished(&self, mr: Option<MrKey>) -> Turn {
        self.turn(Who::Me { next_move: Move::ReadAgent }, "its agent finished, and you did not read it yet", mr)
    }

    fn turn(&self, who: Who, why: &str, mr: Option<MrKey>) -> Turn {
        Turn { who, why: why.to_owned(), mr, since: self.since() }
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
            mrs: &'a [MrKey],
        }
        Tied { facts: AgentFacts::from(self.watched.as_ref()), tied_by: self.tied_by, mrs: &self.mrs }.serialize(serializer)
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
    last_read: &HashMap<MrKey, DateTime<Utc>>,
) -> HashMap<StepAt, Vec<StepAgent>> {
    let mut agents: HashMap<StepAt, Vec<StepAgent>> = HashMap::new();
    if sessions.is_empty() {
        return agents;
    }
    let steps = StepsByFact::new(outlines, plans, me, sessions);
    for watched in sessions {
        let ties = steps.ties_of(watched);
        let is_finished = |at: StepAt| outlines[at.track].steps[at.step].has_no_open_work();
        let is_read = |tie: &Tie| {
            let opened = tie.mr.as_ref().map_or(watched.read_at, |mr| last_read.get(mr).copied());
            watched.state == SessionState::Done && is_read(watched, opened)
        };
        let likeliest = ties.iter().min_by_key(|tie| (is_finished(tie.at), is_read(tie), tie.reach, tie.tied_by, tie.at));
        let waits_at = likeliest.map(|tie| tie.at);
        for on_step in ties.chunk_by(|one, next| one.at == next.at) {
            let Tie { at, tied_by, .. } = on_step[0];
            let mrs = on_step.iter().filter_map(|tie| tie.mr.clone()).collect();
            let agent = StepAgent { watched: Arc::clone(watched), tied_by, mrs, waits_here: waits_at == Some(at) };
            agents.entry(at).or_default().push(agent);
        }
    }
    for on_step in agents.values_mut() {
        on_step.sort_by_key(StepAgent::rank);
    }
    agents
}

/// Whether I opened `watched`, or its MR, since it last moved.
fn is_read(watched: &Watched, opened: Option<DateTime<Utc>>) -> bool {
    opened.is_some_and(|opened| watched.since.is_none_or(|since| opened >= since))
}

/// A fact that puts a session on a step, and the MR of the step it leads to.
struct Tie {
    at: StepAt,
    reach: Reach,
    tied_by: TiedBy,
    mr: Option<MrKey>,
}

/// What a tie leads to, the likeliest place of the work first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Reach {
    OpenMr,
    /// The step its branch names.
    Step,
    MergedMr,
}

impl Tie {
    fn to_mr((at, member): MrAt<'_>, tied_by: TiedBy) -> Self {
        let reach = if member.is_open() { Reach::OpenMr } else { Reach::MergedMr };
        Self { at, reach, tied_by, mr: Some(member.mr.key()) }
    }

    fn to_step(at: StepAt) -> Self {
        Self { at, reach: Reach::Step, tied_by: TiedBy::Branch, mr: None }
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
    /// The steps no MR of mine with that branch does, by the project of the plans and what the branch ends with: `export-c`.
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

    /// Every step `watched` is on, step by step, and each MR once: an open one first, then by the most direct fact.
    fn ties_of(&self, watched: &Watched) -> Vec<Tie> {
        let remembered = watched.remembered_for.iter().filter_map(|key| self.by_mr.get(key)).flatten();
        let remembered = remembered.map(|at| Tie::to_mr(*at, TiedBy::Remembered));
        let on_branch = watched.branch.iter().flat_map(|branch| self.ties_of_branch(branch));
        let listed = watched.mr_pages.iter().filter_map(|page| self.by_page.get(page)).flatten();
        let listed = listed.map(|at| Tie::to_mr(*at, TiedBy::Listed));
        let mut ties: Vec<Tie> = remembered.chain(on_branch).chain(listed).collect();
        let mut seen = HashSet::new();
        ties.sort_by_key(|tie| (tie.at, tie.reach, tie.tied_by));
        ties.retain(|tie| seen.insert((tie.at, tie.mr.clone())));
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

/// Who moves an open MR once the agents on it have their say, the most pressing first; `on_mr` is what the MR alone gives, and
/// `opened` when I last opened it. An agent at work takes over what the author would do next, but merging and reviewing stay
/// mine.
pub(super) fn turn_with_agent(on_mr: Turn, agents: &[StepAgent], opened: Option<DateTime<Utc>>) -> Turn {
    let my_move = on_mr.my_move();
    let is_taken_over = my_move.is_some_and(Move::can_be_done_by_an_agent);
    let comes_first = my_move.is_none_or(|my_move| my_move.rank() > Move::ReadAgent.rank());
    let on_it = agents.iter().filter(|agent| agent.has_a_say() && on_mr.mr.as_ref().is_some_and(|mr| agent.mrs.contains(mr)));
    let mut turns = on_it.filter_map(|agent| match agent.state() {
        SessionState::Waiting => Some(agent.asks(on_mr.mr.clone())),
        SessionState::Working if is_taken_over => Some(agent.works(on_mr.mr.clone())),
        SessionState::Done if comes_first && !is_read(&agent.watched, opened) => Some(agent.finished(on_mr.mr.clone())),
        SessionState::Working | SessionState::Done | SessionState::Stopped => None,
    });
    turns.next().unwrap_or(on_mr)
}

/// Who moves the step when an agent is on it and on none of its open MRs. With an MR to read, nothing is left to read in the
/// session. A step nobody else started stays its agent's while that one waits on another step.
pub(super) fn turn_with_no_open_mr(agents: &[StepAgent], mrs: &[Member], stage: Stage) -> Option<Turn> {
    let is_on_open = |agent: &StepAgent| mrs.iter().any(|member| member.is_open() && agent.mrs.contains(&member.mr.key()));
    let says = agents.iter().filter(|agent| agent.has_a_say() && !is_on_open(agent)).find_map(|agent| match agent.state() {
        SessionState::Waiting => Some(agent.asks(agent.mrs.first().cloned())),
        SessionState::Working if stage != Stage::Merged => Some(agent.works(agent.mrs.first().cloned())),
        SessionState::Done if stage != Stage::Merged && mrs.is_empty() && !agent.is_session_read() => Some(agent.finished(None)),
        SessionState::Working | SessionState::Done | SessionState::Stopped => None,
    });
    says.or_else(|| {
        let did_a_part = |agent: &StepAgent| mrs.iter().any(|member| agent.mrs.contains(&member.mr.key()));
        let why = agents.iter().filter(|agent| stage == Stage::CanStart && !did_a_part(agent)).find_map(|agent| match agent.state() {
            SessionState::Waiting => Some((agent, "its agent waits for you on another step")),
            SessionState::Done if agent.is_session_read() => Some((agent, "its agent finished, and no MR does the step yet")),
            SessionState::Done => Some((agent, "its agent finished, and you read its other step first")),
            SessionState::Working | SessionState::Stopped => None,
        });
        why.map(|(agent, why)| agent.turn(Who::Agent, why, None))
    })
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{self, mergeable, mr, session};
    use super::super::{Memory, can_start, waits_on_me};
    use super::*;
    use crate::forge::{FoundMr, MrState, PipelineStatus, QueueMr, Sections, Where};
    use SessionState::{Done, Stopped, Waiting, Working};

    /// The tracks of my `mine` MRs and of the export plan, with `sessions` on them.
    fn tracks_with(mine: Vec<QueueMr>, sessions: Vec<Watched>, opened: &HashMap<MrKey, DateTime<Utc>>) -> Vec<Track> {
        tracks_over(mine, sessions, opened, &Memory::default())
    }

    fn tracks_over(mine: Vec<QueueMr>, sessions: Vec<Watched>, opened: &HashMap<MrKey, DateTime<Utc>>, memory: &Memory) -> Vec<Track> {
        let steps = "## Steps\n- [x] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Bar.** Needs A.\n- [ ] **D. Link.** Needs B.\n";
        let plans = ["export", "import"].map(|name| Plan::parse(&format!("docs/plans/{name}.md"), steps).unwrap());
        let [export, import] = plans.map(Plan::of_mine);
        let plans = Plans { project: "acme/widgets".into(), plans: vec![export, import] };
        let sessions: Vec<Arc<Watched>> = sessions.into_iter().map(Arc::new).collect();
        let sections = Sections { mine, ..Sections::default() };
        fixture::tracks_with(&sections, Some(&plans), memory, &sessions, opened)
    }

    fn tracks(mine: Vec<QueueMr>, sessions: Vec<Watched>) -> Vec<Track> {
        tracks_with(mine, sessions, &HashMap::new())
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

    fn moves(tracks: &[Track]) -> Vec<String> {
        waits_on_me(tracks).iter().map(|waiting| format!("{} {}", waiting.next_move.words(), waiting.step.id)).collect()
    }

    fn startable(tracks: &[Track]) -> Vec<String> {
        can_start(tracks).iter().map(|startable| format!("{} {}", startable.track.name, startable.step.id)).collect()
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
    fn a_step_an_agent_took_is_not_offered_until_the_agent_stops() {
        let offered = |state| startable(&tracks(vec![], vec![on_branch("acme/widgets", "export-c", session("bar", state))]));
        let all = ["export B", "import B", "export C", "import C"];
        assert_eq!(offered(Stopped), all);
        for state in [Waiting, Working, Done] {
            assert_eq!(offered(state), ["export B", "import B", "import C"], "{state:?}");
        }
    }

    #[test]
    fn an_agent_that_asks_comes_before_a_merge_and_one_that_finished_between_the_fixes_and_the_drafts() {
        let on = |branch: &str, state| on_branch("acme/widgets", branch, session(branch, state));
        let mine = vec![
            mergeable(mr(1, "nina", "a", "main")),
            QueueMr { pipeline: Some(PipelineStatus::Failed), ..mr(2, "nina", "b", "a") },
            QueueMr { draft: true, ..mr(3, "nina", "c", "b") },
        ];
        let sessions = vec![on("export-c", Waiting), on("export-b", Done)];
        assert_eq!(moves(&tracks(mine, sessions)), ["answer agent C", "merge !1", "fix pipeline !2", "read agent B", "mark ready !3"]);
    }

    #[test]
    fn an_agent_at_work_takes_the_fixes_of_my_mr_and_leaves_me_its_merge() {
        let with_agent = |mr: QueueMr| moves(&tracks(vec![mr], vec![on_branch("acme/widgets", "stream", session("rows", Working))]));
        assert_eq!(with_agent(QueueMr { pipeline: Some(PipelineStatus::Failed), ..rows() }), [] as [String; 0]);
        assert_eq!(with_agent(QueueMr { draft: true, ..rows() }), [] as [String; 0]);
        assert_eq!(with_agent(mergeable(rows())), ["merge B"]);
    }

    #[test]
    fn what_an_agent_did_is_read_once_its_mr_was_opened_after_it_finished() {
        let done = || on_branch("acme/widgets", "stream", session("rows", Done));
        let waiting = QueueMr { reviewers: vec![], draft: true, ..rows() };
        let opened = |hours: i64| HashMap::from([(rows().key(), done().since.unwrap() + chrono::Duration::hours(hours))]);
        let next = |opened| moves(&tracks_with(vec![waiting.clone()], vec![done()], &opened));
        assert_eq!(next(HashMap::new()), ["read agent B"]);
        assert_eq!((next(opened(-1)), next(opened(1))), (vec!["read agent B".to_owned()], vec!["mark ready B".to_owned()]));
    }

    #[test]
    fn a_finished_agent_on_a_merged_step_asks_for_nothing_and_one_with_a_question_still_does() {
        let on_a = |state| moves(&tracks(vec![rows()], vec![on_branch("acme/widgets", "export-a", session("job", state))]));
        assert_eq!(on_a(Done), ["try merging B"]);
        assert_eq!(on_a(Waiting), ["answer agent A", "try merging B"]);
    }

    #[test]
    fn a_session_on_several_steps_waits_once_and_hides_no_move_of_the_others() {
        let stack = [mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a"), mr(3, "nina", "c", "b")];
        let mine: Vec<QueueMr> = stack
            .map(|mr| QueueMr { pipeline: Some(PipelineStatus::Failed), web_url: format!("https://x.test/{}", mr.number), ..mr })
            .to_vec();
        let pages = mine.iter().map(|mr| mr_page(&mr.web_url)).collect();
        let lead = Watched { mr_pages: pages, ..session("lead", Waiting) };
        assert_eq!(moves(&tracks(mine, vec![lead])), ["answer agent !1", "fix pipeline !2", "fix pipeline !3"]);
    }

    #[test]
    fn a_session_that_waits_on_another_step_hides_none_of_this_one() {
        let failed = |number| QueueMr { pipeline: Some(PipelineStatus::Failed), ..mr(number, "nina", &format!("b{number}"), "main") };
        let mine = vec![failed(1), QueueMr { target_branch: "b1".into(), ..failed(2) }];
        let on = |mrs: &[u64], watched: Watched| Watched {
            remembered_for: mrs.iter().map(|number| MrKey::new("acme/widgets", *number)).collect(),
            ..watched
        };
        let shared = || on(&[1, 2], session("shared", Waiting));
        let with_own = |state| moves(&tracks(mine.clone(), vec![shared(), on(&[2], session("own", state))]));
        assert_eq!(with_own(Waiting), ["answer agent !1", "answer agent !2"]);
        assert_eq!(with_own(Working), ["answer agent !1"]);
    }

    #[test]
    fn an_agent_has_a_say_on_its_own_mr_of_the_step_alone() {
        let failed = QueueMr { pipeline: Some(PipelineStatus::Failed), ..rows() };
        let other = |mr: QueueMr| QueueMr { number: 43, source_branch: "other".into(), web_url: String::new(), ..mr };
        let on_b = |mine: Vec<QueueMr>, state| {
            let tracks = tracks(mine, vec![on_branch("acme/widgets", "stream", session("rows", state))]);
            let turn = tracks[0].steps.iter().find(|step| step.id.0 == "B").unwrap().turn.clone().unwrap();
            (turn.who.words(), turn.mr.unwrap().number)
        };
        assert_eq!(on_b(vec![rows(), mergeable(other(rows()))], Waiting), ("answer agent".into(), 42));
        assert_eq!(on_b(vec![failed.clone(), other(failed)], Working), ("fix pipeline".into(), 43));
    }

    #[test]
    fn opening_another_mr_of_the_step_does_not_read_what_the_agent_did() {
        let draft = QueueMr { draft: true, ..rows() };
        let other = QueueMr { number: 43, source_branch: "other".into(), web_url: String::new(), ..draft.clone() };
        let done = on_branch("acme/widgets", "stream", session("rows", Done));
        let opened = HashMap::from([(other.key(), done.since.unwrap() + chrono::Duration::hours(1))]);
        assert_eq!(moves(&tracks_with(vec![draft, other], vec![done], &opened)), ["read agent B"]);
    }

    #[test]
    fn a_stopped_session_does_not_hide_one_that_finished() {
        let later = Watched { since: session("a", Stopped).since.map(|at| at + chrono::Duration::hours(9)), ..session("late", Stopped) };
        let sessions = [session("old", Done), later].map(|watched| on_branch("acme/widgets", "export-c", watched)).to_vec();
        let tracks = tracks(vec![], sessions);
        assert_eq!(
            (moves(&tracks), startable(&tracks)),
            (vec!["read agent C".into()], ["export B", "import B", "import C"].map(String::from).to_vec())
        );
    }

    #[test]
    fn the_branch_of_an_mr_someone_else_opened_ties_nothing_as_it_may_be_a_forks() {
        let theirs = QueueMr { author: "omar".into(), ..rows() };
        let tracks = tracks(vec![theirs], vec![on_branch("acme/widgets", "stream", session("rows", Working))]);
        assert_eq!(on_steps(&tracks), [] as [String; 0]);
    }

    fn remembered_for(mrs: &[u64], watched: Watched) -> Watched {
        Watched { remembered_for: mrs.iter().map(|number| MrKey::new("acme/widgets", *number)).collect(), ..watched }
    }

    /// Another MR of the step B.
    fn other_rows() -> QueueMr {
        QueueMr { number: 43, source_branch: "other".into(), web_url: String::new(), ..rows() }
    }

    #[test]
    fn a_step_its_agent_left_to_ask_on_another_one_is_not_offered() {
        for state in [Waiting, Done] {
            let moved = on_branch("acme/widgets", "export-c", remembered_for(&[42], session("rows", state)));
            let tracks = tracks(vec![rows()], vec![moved]);
            assert_eq!(startable(&tracks), ["import B", "import C"], "{state:?}");
            assert_eq!(waits_on_me(&tracks)[0].step.id.0, "B", "it waits on the step with the open MR");
        }
    }

    #[test]
    fn a_finished_agent_on_two_steps_is_read_one_step_at_a_time() {
        let failed = QueueMr { pipeline: Some(PipelineStatus::Failed), ..rows() };
        let done = on_branch("acme/widgets", "export-c", remembered_for(&[42], session("rows", Done)));
        let first = tracks(vec![failed.clone()], vec![done.clone()]);
        assert_eq!(moves(&first), ["fix pipeline B"]);
        let on_c = first[0].steps.iter().find(|step| step.id.0 == "C").unwrap().turn.clone().unwrap();
        assert_eq!(on_c.why, "its agent finished, and you read its other step first");
        let opened = HashMap::from([(failed.key(), done.since.unwrap())]);
        assert_eq!(moves(&tracks_with(vec![failed], vec![done], &opened)), ["fix pipeline B", "read agent C"]);
    }

    #[test]
    fn an_mr_that_does_two_steps_waits_once_though_an_agent_is_on_it() {
        let both = |mr: QueueMr| QueueMr { description: "Plan: docs/plans/export.md#B, C".into(), ..mr };
        let on = |mr: QueueMr, state| moves(&tracks(vec![both(mr)], vec![remembered_for(&[42], session("rows", state))]));
        assert_eq!(on(QueueMr { draft: true, ..rows() }, Done), ["read agent B"]);
        assert_eq!(on(mergeable(rows()), Waiting), ["answer agent B"]);
        assert_eq!(on(mergeable(rows()), Stopped), ["merge B"]);
    }

    #[test]
    fn an_agent_on_an_mr_of_two_steps_leaves_the_second_step_to_its_other_mr() {
        let of = |steps: &str, mr: QueueMr| QueueMr { description: format!("Plan: docs/plans/export.md#{steps}"), ..mr };
        let both = of("B, C", mergeable(rows()));
        let failed = of("C", QueueMr { pipeline: Some(PipelineStatus::Failed), ..other_rows() });
        let asks = remembered_for(&[42], session("rows", Waiting));
        assert_eq!(moves(&tracks(vec![both, failed], vec![asks])), ["answer agent B", "fix pipeline C"]);
    }

    #[test]
    fn a_session_whose_mr_merged_waits_on_the_step_its_branch_names_now() {
        let both = vec![rows(), other_rows()];
        let sections = Sections { mine: both.clone(), ..Sections::default() };
        let seen = Memory::default().new_sighting(&tracks(both, vec![]), &sections, None, fixture::today()).unwrap();
        let merged = Memory::default().with_sighting(&seen).with_found(vec![FoundMr { mr: rows(), state: MrState::Merged }]);
        let moved = |state| on_branch("acme/widgets", "export-c", remembered_for(&[42], session("rows", state)));
        let next = |state| moves(&tracks_over(vec![other_rows()], vec![moved(state)], &HashMap::new(), &merged));
        assert_eq!(next(Done), ["read agent C", "try merging B"]);
        assert_eq!(next(Waiting), ["answer agent C", "try merging B"]);
        let on_a = on_branch("acme/widgets", "export-a", remembered_for(&[42], session("rows", Waiting)));
        let tracks = tracks_over(vec![other_rows()], vec![on_a], &HashMap::new(), &merged);
        assert_eq!(moves(&tracks)[0], "answer agent B", "A is done, and B has work left");
    }

    #[test]
    fn a_session_waits_on_the_mr_revu_opened_it_for_before_one_it_lists() {
        let page = "https://x.test/1".to_owned();
        let stack = vec![QueueMr { web_url: page.clone(), ..mr(1, "nina", "a", "main") }, mr(2, "nina", "b", "a")];
        let asks = Watched { mr_pages: vec![mr_page(&page)], ..remembered_for(&[2], session("lead", Waiting)) };
        assert_eq!(moves(&tracks(stack, vec![asks]))[0], "answer agent !2");
    }

    #[test]
    fn an_agent_on_two_mrs_of_a_step_takes_over_both() {
        let failed = |mr: QueueMr| QueueMr { pipeline: Some(PipelineStatus::Failed), ..mr };
        let works = remembered_for(&[42, 43], session("rows", Working));
        assert_eq!(moves(&tracks(vec![failed(rows()), failed(other_rows())], vec![works])), [] as [String; 0]);
    }

    #[test]
    fn a_worker_with_nothing_to_take_over_does_not_hide_one_that_finished() {
        let theirs = QueueMr { reviewers: vec![], approvals_left: Some(1), ..mergeable(rows()) };
        let both = [session("done", Done), session("work", Working)].map(|watched| remembered_for(&[42], watched)).to_vec();
        let draft = QueueMr { draft: true, ..rows() };
        assert_eq!(moves(&tracks(vec![draft], both.clone())), [] as [String; 0], "the worker takes over a draft");
        let on_b = |mr: QueueMr| {
            let tracks = tracks(vec![mr], both.clone());
            tracks[0].steps.iter().find(|step| step.id.0 == "B").unwrap().turn.clone().unwrap().who.words()
        };
        assert_eq!(on_b(QueueMr { author: "omar".into(), ..theirs }), "read agent");
    }

    #[test]
    fn a_finished_agent_on_a_step_with_an_open_mr_of_another_branch_leaves_it_to_that_mr() {
        let done = on_branch("acme/widgets", "export-b", session("rows", Done));
        assert_eq!(moves(&tracks(vec![QueueMr { draft: true, ..rows() }], vec![done])), ["mark ready B"]);
    }

    #[test]
    fn a_branch_that_fits_two_plans_ties_nothing() {
        let steps = "## Steps\n- [ ] **C. Bar.**\n";
        let plans = ["docs/plans/a/export.md", "docs/plans/b/export.md"].map(|path| Plan::parse(path, steps).unwrap());
        let [one, two] = plans;
        let on = |plans: Vec<Plan>| {
            let plans = Plans { project: "acme/widgets".into(), plans };
            let sessions = [Arc::new(on_branch("acme/widgets", "export-c", session("bar", Working)))];
            on_steps(&fixture::tracks_with(&Sections::default(), Some(&plans), &Memory::default(), &sessions, &HashMap::new()))
        };
        assert_eq!(on(vec![one.clone().of_mine()]).len(), 1);
        assert_eq!(on(vec![one.of_mine(), two]), [] as [String; 0], "though the second is no track");
    }

    #[test]
    fn a_merged_step_shows_only_the_agent_that_waits_or_works_there() {
        let state_of_a = |watched: Watched| {
            let tracks = tracks(vec![rows()], vec![on_branch("acme/widgets", "export-a", watched)]);
            tracks[0].steps.iter().find(|step| step.id.0 == "A").unwrap().agent_state()
        };
        assert_eq!(
            [Waiting, Working, Done, Stopped].map(|state| state_of_a(session("job", state))),
            [Some(Waiting), Some(Working), None, None]
        );
        assert_eq!(state_of_a(remembered_for(&[42], session("job", Working))), None, "its work is on B now");
        let asks = Watched { question: Some("One table?".into()), ..remembered_for(&[42], session("job", Waiting)) };
        let tracks = tracks(vec![rows()], vec![on_branch("acme/widgets", "export-a", asks)]);
        let questions: Vec<usize> =
            tracks[0].steps.iter().map(|step| step.agents.iter().filter_map(StepAgent::asks_here).count()).collect();
        assert_eq!(questions, [0, 1, 0, 0]);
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

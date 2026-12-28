//! Tracks: a body of work cut in steps, each step an MR, with who moves next on each.
//! A source says what a track is made of, as an `Outline`; `Track::new` works out the rest, so nothing derived is stored.
mod about;
mod agents;
mod check;
mod choice;
mod dates;
#[cfg(test)]
pub(crate) mod fixture;
mod graph;
mod guess;
mod id;
mod inputs;
mod links;
mod order;
mod overview;
mod page_place;
mod plan;
mod planned;
mod prose;
mod record;
mod score;
pub(crate) mod stack;
mod summary;
pub(crate) mod title;
mod turn;
mod words;

pub(crate) use about::{About, Writer};
pub(crate) use agents::{AgentCounts, AgentFacts, StepAgent};
pub(crate) use check::{Drift, Spot, ToCheck};
pub(crate) use choice::Choice;
pub(crate) use graph::{Graph, GraphRow};
pub(crate) use guess::Guess;
pub(crate) use id::TrackId;
pub(crate) use inputs::{Inputs, Origin, Outcome};
pub(crate) use overview::{AI_MARK, Basis, Overview, OverviewKey, Overviews, overview_prompt};
pub(crate) use page_place::moved_past_next;
pub(crate) use plan::{MyPart, OpenQuestion, PartCount, Plan, PlanNotes, StepNotes};
pub(crate) use planned::Plans;
pub(crate) use record::{Memory, Records, Sighting, Unlisted, with_answers};
#[cfg(test)]
pub(crate) use score::StepText;
pub(crate) use score::{MOST_STEPS, ScoreOf, Scored, ScoredMr, ToScore};
pub(crate) use turn::{Move, Turn, Who};
pub(crate) use words::{Edit, TrackField, TrackText};

use crate::agent::{SessionState, Watched};
use crate::forge::{Hosts, Identities, MrKey, MrState, ProjectPath, QueueMr, Sections};
use agents::StepAt;
use chrono::{DateTime, Utc};
use links::Share;
use order::StepIndexes;
use page_place::PagePlace;
use plan::PlanSignature;
use planned::Planned;
use record::{Branches, Pool};
use serde::{Deserialize, Serialize, Serializer};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How many freed steps a row names before it only counts them.
const MOST_FREED: usize = 3;

/// Which step of its track, as the reader is told: `C` as its plan letters it, or its MR, `!42`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct StepId(String);

impl StepId {
    fn of_mr(mr: &QueueMr, hosts: &Hosts) -> Self {
        Self(hosts.reference(&mr.key()))
    }

    /// By its place in a plan that letters none: `2`.
    fn is_number(&self) -> bool {
        self.0.bytes().all(|digit| digit.is_ascii_digit())
    }
}

impl std::fmt::Display for StepId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a step is to its track.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    /// The track's own work, the only one its count of steps holds.
    Main,
    /// Work the track starts from.
    Before,
    /// Work done along the way that no step asks for.
    Beside,
    /// A follow-up: the track is done without it.
    After,
}

impl Role {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Role::Main => "steps",
            Role::Before => "before",
            Role::Beside => "beside",
            Role::After => "after",
        }
    }
}

/// How far a step went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    /// No MR of it is open, and one is merged, or the plan ticks it or all its parts are done.
    Merged,
    /// An MR of it is open and not a draft, or what merged is not all of it on `main`: an MR that did a part the plan lists no box
    /// for, or that merged into the branch of one still open.
    InReview,
    Draft,
    /// Nobody is on it, nor on its next part, and every step that one needs is merged.
    CanStart,
    /// For a step it needs, or, in a plan that writes no needs, for the steps above it.
    Waits,
    /// By something no step holds: `StepNotes::blocker`.
    Blocked,
}

impl Stage {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Stage::Merged => "merged",
            Stage::InReview => "in review",
            Stage::Draft => "draft",
            Stage::CanStart => "can start",
            Stage::Waits => "waits",
            Stage::Blocked => "blocked",
        }
    }
}

/// Why an MR is in its step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MatchedBy {
    /// The reader put it there.
    Reader,
    /// Its description names the plan.
    Description,
    /// The plan writes its number.
    Plan,
    /// Its branch ends with the plan's name and the step.
    Branch,
    /// It builds on an MR of the track, or one builds on it.
    Stack,
}

impl MatchedBy {
    pub(crate) fn words(self) -> &'static str {
        match self {
            MatchedBy::Reader => "you put it here",
            MatchedBy::Description => "its description names the plan",
            MatchedBy::Plan => "the plan writes its number",
            MatchedBy::Branch => "its branch ends with the step",
            MatchedBy::Stack => "it is stacked with other MRs of the track",
        }
    }
}

/// An MR of a step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Member {
    #[serde(flatten)]
    pub(crate) mr: QueueMr,
    pub(crate) state: MrState,
    pub(crate) matched_by: MatchedBy,
    /// Merging one that does parts only does not end the step.
    #[serde(skip)]
    share: Share,
    /// The MR of the track it builds on, which stays known once that one merged.
    #[serde(skip)]
    builds_on: Option<MrKey>,
    /// What must merge before it, merged or not: the open MR it targets, then the steps that its own steps need.
    #[serde(skip)]
    waits_for: Vec<StepId>,
}

impl Member {
    pub(crate) fn is_open(&self) -> bool {
        self.state == MrState::Open
    }
}

/// A track as its source gives it, before anything is worked out.
struct Outline {
    id: TrackId,
    name: String,
    project: ProjectPath,
    /// Each step after the ones it needs.
    steps: Vec<OutlineStep>,
    plan: Option<PlanNotes>,
    /// Its source says what each step needs; else only the first step nobody started may start.
    has_needs: bool,
    /// I wrote the first version of its plan; `false` for a stack.
    is_plan_by_me: bool,
    guesses: Vec<Guess>,
}

struct OutlineStep {
    id: StepId,
    name: String,
    role: Role,
    needs: Vec<StepId>,
    mrs: Vec<Member>,
    parts: Option<PartCount>,
    notes: Option<StepNotes>,
}

impl OutlineStep {
    /// A step no plan lists, named by its MR.
    fn of_mr(id: StepId, member: Member, below: Option<StepId>) -> Self {
        let name = title::conventional(&member.mr.title).text.to_owned();
        Self { id, name, role: Role::Main, needs: below.into_iter().collect(), mrs: vec![member], parts: None, notes: None }
    }

    /// It is done or has merged MRs, and no open one.
    fn has_no_open_work(&self) -> bool {
        !self.mrs.iter().any(Member::is_open) && (!self.mrs.is_empty() || self.is_done_in_plan())
    }

    /// Its own box is ticked, or all its parts are done.
    fn is_done_in_plan(&self) -> bool {
        self.is_ticked() || self.parts.is_some_and(PartCount::is_all)
    }

    /// Nobody opened an MR of it, or all that did are on `main` and left a part of it to do.
    fn is_to_start(&self, branches: &Branches<'_>) -> bool {
        let is_over = |member: &Member| !member.is_open() && !branches.is_below_an_open_one(&member.mr);
        let has_parts_left = self.parts.is_some_and(|parts| !parts.is_all()) && has_only_parts(&self.mrs);
        self.mrs.is_empty() || (has_parts_left && self.mrs.iter().all(is_over))
    }

    fn open_mrs(&self) -> impl Iterator<Item = &QueueMr> {
        self.mrs.iter().filter(|member| member.is_open()).map(|member| &member.mr)
    }

    fn is_ticked(&self) -> bool {
        self.notes.as_ref().is_some_and(|notes| notes.is_ticked)
    }

    fn drift(&self, stage: Stage) -> Option<Drift> {
        match self.is_ticked() {
            true if self.mrs.iter().any(Member::is_open) => Some(Drift::TickedWithOpenMr),
            false if stage == Stage::Merged && self.parts.is_some_and(PartCount::is_all) => Some(Drift::PartsDoneNotTicked),
            false if self.notes.is_some() && stage == Stage::Merged => Some(Drift::MergedNotTicked),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Track {
    pub(crate) id: TrackId,
    pub(crate) name: String,
    /// One line: the reader's, else the goal of the plan; `Track::about` says what is known without one.
    #[serde(skip)]
    description: Option<About>,
    /// What an AI wrote of it, while it still stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) overview: Option<TrackText>,
    pub(crate) project: ProjectPath,
    /// I wrote the first version of its plan, or an MR of a step the plan lists, merged or not; for a stack, any MR of it.
    #[serde(rename = "mine")]
    pub(crate) is_mine: bool,
    /// `None` for a stack.
    pub(crate) plan: Option<PlanNotes>,
    /// In dependency order: each step after the ones it needs.
    #[serde(serialize_with = "with_steps_freed")]
    pub(crate) steps: Vec<Step>,
    /// The MRs that probably do a step left; they change nothing else here until the reader accepts them.
    pub(crate) guesses: Vec<Guess>,
    /// Every open MR was read, so a step with none is not started.
    #[serde(skip)]
    knows_open: bool,
    /// How many days it still shows, once finished; `None` too while the memory is not read.
    #[serde(skip)]
    finished_days_left: Option<i64>,
    #[serde(skip)]
    place: PagePlace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Step {
    pub(crate) id: StepId,
    pub(crate) name: String,
    pub(crate) role: Role,
    pub(crate) stage: Stage,
    /// The steps it builds on directly.
    pub(crate) needs: Vec<StepId>,
    /// How many steps left wait on it, near or far: `Track::freed_by` lists them, in the JSON too.
    #[serde(skip)]
    pub(crate) frees: usize,
    /// Who moves next, on the MR that waits on me first; `None` when no MR waits on anyone.
    pub(crate) turn: Option<Turn>,
    /// The coding agents on it, the most pressing first.
    pub(crate) agents: Vec<StepAgent>,
    pub(crate) drift: Option<Drift>,
    /// `None` when the plan writes no part of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) parts: Option<PartCount>,
    /// `None` for a step no plan lists.
    pub(crate) notes: Option<StepNotes>,
    /// What an AI wrote of it, while it still stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) overview: Option<TrackText>,
    pub(crate) mrs: Vec<Member>,
}

/// Who I am, and the MRs that may wait for my review.
struct Reader<'a> {
    me: &'a Identities,
    /// Someone asked me, or a team I am in.
    asks_me: HashSet<MrKey>,
    /// In READY: for whoever takes it.
    ready: HashSet<MrKey>,
    /// The queue lists every open MR; else nobody can say that a step is not started.
    knows_open: bool,
    branches: Branches<'a>,
    /// When I last read what the agents did in each MR.
    last_read: &'a HashMap<MrKey, DateTime<Utc>>,
}

/// A step that waits on me.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Waiting<'a> {
    pub(crate) track: &'a Track,
    pub(crate) step: &'a Step,
    pub(crate) next_move: Move,
    pub(crate) turn: &'a Turn,
}

/// A step and the track it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TrackStep<'a> {
    pub(crate) track: &'a Track,
    pub(crate) step: &'a Step,
}

/// What the tracks are made of, beside the memory.
#[derive(Clone, Copy)]
struct Sources<'a> {
    sections: &'a Sections,
    hosts: &'a Hosts,
    me: &'a Identities,
    plans: Option<&'a Plans>,
    sessions: &'a [Arc<Watched>],
    last_read: &'a HashMap<MrKey, DateTime<Utc>>,
    /// Look for the MRs that say a step in prose.
    looks_for_guesses: bool,
}

/// The tracks of the queue and of the plans, with the MRs that left the queue as `memory` holds them: the ones that wait on me in the
/// order of `waits_on_me`, then the last changed first, and the finished ones at the end, unless the reader moved one.
/// `Memory::without_past` says which ones to show.
fn from_queue(sources: Sources<'_>, memory: &Memory) -> Vec<Track> {
    let Sources { sections, hosts, me, plans, sessions, last_read, looks_for_guesses } = sources;
    let memory = &*memory.with_plans_moved(plans);
    let Pool { rows, history } = Pool::new(sections, memory);
    let asks_me = sections.to_review.iter().map(QueueMr::key).chain(sections.ready_asked.iter().cloned()).collect();
    let ready = sections.ready.iter().map(QueueMr::key).collect();
    let (knows_open, branches) = (sections.has_every_open_mr(), Branches::new(&rows, &history));
    let planned = plans
        .map(|plans| planned::outlines(plans, &rows, &history, &branches, hosts, looks_for_guesses))
        .unwrap_or(Planned { outlines: vec![], others: rows });
    let reader = Reader { me, asks_me, ready, knows_open, branches, last_read };
    let stacks = stack::outlines(&planned.others, &history, hosts);
    let outlines: Vec<Outline> = planned.outlines.into_iter().chain(stacks).collect();
    let mut agents_on = agents::agents_on(&outlines, plans, me, sessions, last_read);
    let track = |(track, outline)| Track::new(outline, &reader, |step| agents_on.remove(&StepAt { track, step }).unwrap_or_default());
    let tracks = outlines.into_iter().enumerate().map(track).collect();
    let mut tracks = memory.recognized(tracks, sections, plans);
    tracks.sort_by_cached_key(|track| {
        let first = track.waits_on_me().map(|waiting| waiting.rank()).min();
        (track.is_finished(), first.is_none(), first, Reverse(track.last_changed()))
    });
    if memory.lowest_rank().is_some() { page_place::in_reader_order(tracks) } else { tracks }
}

/// Every step that waits on me, the most pressing first.
pub(crate) fn waits_on_me(tracks: &[Track]) -> Vec<Waiting<'_>> {
    let mut waiting: Vec<Waiting<'_>> = tracks.iter().flat_map(Track::waits_on_me).collect();
    waiting.sort_by_key(Waiting::rank);
    waiting
}

/// Every step of my tracks out of the archive that may start now, the one that frees the most first.
pub(crate) fn can_start(tracks: &[Track]) -> Vec<TrackStep<'_>> {
    let offered = tracks.iter().filter(|track| track.is_mine && !track.is_archived());
    let steps = offered.flat_map(|track| track.steps.iter().map(move |step| TrackStep { track, step }));
    let mut startable: Vec<TrackStep<'_>> = steps.filter(|startable| startable.step.can_start()).collect();
    startable.sort_by_key(|startable| Reverse(startable.step.frees));
    startable
}

impl Waiting<'_> {
    /// Lowest first: the most pressing move, then the step that frees the most, then the one untouched for longest.
    fn rank(&self) -> (u8, Reverse<usize>, Option<DateTime<Utc>>) {
        (self.next_move.rank(), Reverse(self.step.frees), self.turn.since)
    }
}

impl Track {
    /// `agents_on` gives those of the step at an index of the outline.
    fn new(outline: Outline, reader: &Reader<'_>, mut agents_on: impl FnMut(usize) -> Vec<StepAgent>) -> Self {
        let Outline { id, name, project, steps, plan, has_needs, is_plan_by_me, guesses } = outline;
        let merged: HashSet<StepId> = merged_steps(&steps, &reader.branches);
        let to_start: HashSet<StepId> =
            steps.iter().filter(|step| step.is_to_start(&reader.branches)).map(|step| step.id.clone()).collect();
        let is_unstarted = |step: &&OutlineStep| step.role != Role::After && to_start.contains(&step.id) && !merged.contains(&step.id);
        let progress = Progress {
            first_unstarted: steps.iter().find(is_unstarted).map(|step| step.id.clone()),
            to_start: &to_start,
            has_needs,
            merged: &merged,
            knows_open: reader.knows_open,
        };
        let frees = freed_counts(&steps, &merged);
        let mut on_me: HashSet<MrKey> = HashSet::new();
        let mut to_come: HashMap<MrKey, usize> = HashMap::new();
        for mr in steps.iter().flat_map(OutlineStep::open_mrs) {
            *to_come.entry(mr.key()).or_default() += 1;
        }
        let step = |(at, (step, frees)): (usize, (OutlineStep, usize))| {
            for mr in step.open_mrs() {
                to_come.entry(mr.key()).and_modify(|steps| *steps -= 1);
            }
            let is_elsewhere = |mr: &MrKey| on_me.contains(mr) || to_come.get(mr).is_some_and(|&steps| steps > 0);
            let step = Step::new(step, frees, &progress, reader, is_elsewhere, agents_on(at));
            on_me.extend(step.turn.as_ref().filter(|turn| turn.my_move().is_some()).and_then(|turn| turn.mr.clone()));
            step
        };
        let steps: Vec<Step> = steps.into_iter().zip(frees).enumerate().map(step).collect();
        let is_left = |guess: &Guess| steps.iter().any(|step| step.id == guess.step && step.stage != Stage::Merged);
        let guesses = guesses.into_iter().filter(is_left).collect();
        let description = plan.as_ref().and_then(|plan| plan.goal.lines().next()).map(About::by_plan);
        let is_by_me = |mr: &QueueMr| reader.me.on_row(mr).is(&mr.author);
        let is_stack = plan.is_none();
        let is_step_of_the_track = |step: &&Step| is_stack || step.notes.is_some();
        let is_mine = is_plan_by_me || steps.iter().filter(is_step_of_the_track).flat_map(Step::every_mr).any(is_by_me);
        let knows_open = reader.knows_open;
        let (overview, finished_days_left, place) = (None, None, PagePlace::default());
        Self { id, name, description, overview, project, is_mine, plan, steps, guesses, knows_open, finished_days_left, place }
    }

    /// The MR that joined `step` on the word of Jev: it shows there, and still counts for nothing.
    pub(crate) fn joined_guess(&self, step: &Step) -> Option<&Guess> {
        self.guesses.iter().find(|guess| guess.joined && guess.step == step.id)
    }

    /// Those that joined their step stay first.
    fn with_few_guesses(self) -> Self {
        let (joined, others): (Vec<Guess>, Vec<Guess>) = self.guesses.into_iter().partition(|guess| guess.joined);
        Self { guesses: joined.into_iter().chain(others).take(guess::MOST_GUESSES).collect(), ..self }
    }

    /// Its MRs, the merged ones too.
    pub(crate) fn every_mr(&self) -> impl Iterator<Item = &QueueMr> {
        self.steps.iter().flat_map(Step::every_mr)
    }

    /// When an MR of it last changed.
    pub(crate) fn last_changed(&self) -> Option<DateTime<Utc>> {
        self.every_mr().map(|mr| mr.updated_at).max()
    }

    /// The steps the count of a track holds: neither what comes before it, nor beside, nor after.
    pub(crate) fn main_steps(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| step.role == Role::Main)
    }

    /// The steps left that wait on `step`, near or far, in the order of the track.
    pub(crate) fn freed_by<'a>(&'a self, step: &'a Step) -> Vec<&'a StepId> {
        freed_by(&self.steps, step)
    }

    /// `frees D F`, only counted when they are many; empty when none waits on `step`.
    pub(crate) fn frees_words(&self, step: &Step) -> String {
        match step.frees {
            0 => String::new(),
            1..=MOST_FREED => format!("frees {}", join_ids(self.freed_by(step))),
            many => format!("frees {many} steps"),
        }
    }

    /// Nothing is left but its follow-ups.
    fn is_finished(&self) -> bool {
        let is_left = |step: &Step| matches!(step.role, Role::Main | Role::Before) && step.stage != Stage::Merged;
        !self.has_open_mr() && !self.steps.iter().any(is_left)
    }

    fn has_open_mr(&self) -> bool {
        self.steps.iter().any(|step| step.open_mrs().next().is_some())
    }

    /// The needs of `step` left to merge.
    pub(crate) fn open_needs<'a>(&self, step: &'a Step) -> Vec<&'a StepId> {
        let is_open = |need: &&StepId| self.steps.iter().any(|step| step.id == **need && step.stage != Stage::Merged);
        step.needs.iter().filter(is_open).collect()
    }

    /// Why `step` moves next, or does not.
    pub(crate) fn reason(&self, step: &Step) -> String {
        if let Some(turn) = &step.turn {
            return turn.why.clone();
        }
        let why = self.why_it_stands(step);
        step.parts_words().map_or(why.clone(), |parts| format!("{parts} · {why}"))
    }

    fn why_it_stands(&self, step: &Step) -> String {
        match (step.stage, self.open_needs(step).as_slice()) {
            (Stage::Merged, _) if step.drift == Some(Drift::PartsDoneNotTicked) => "all its parts are done".to_owned(),
            (Stage::Merged, _) if step.mrs.is_empty() => "the plan ticks it".to_owned(),
            (Stage::Merged, _) => "nothing is left to do on it".to_owned(),
            (Stage::CanStart, _) if self.joined_guess(step).is_some() => "no MR links it, but one may do it".to_owned(),
            (Stage::CanStart, _) if step.parts_words().is_some() => "nobody started the next one".to_owned(),
            (Stage::CanStart, _) => "nobody started it".to_owned(),
            (Stage::InReview, _) if has_only_parts(&step.mrs) && step.open_mrs().next().is_none() => {
                "a part of it merged, and the plan does not tick it yet".to_owned()
            }
            (Stage::InReview, _) if step.open_mrs().next().is_none() => "it merged into a branch whose MR is still open".to_owned(),
            (Stage::Blocked, _) => step.blocked_by().unwrap_or_default(),
            (_, []) if step.role == Role::After => "a follow-up, for when the track is done".to_owned(),
            (_, []) if !self.knows_open => "revu did not read every open MR, so somebody may have started it".to_owned(),
            (_, []) => "the steps above it come first".to_owned(),
            (_, needs) => format!("it needs {}", join_ids(needs.iter().copied())),
        }
    }

    /// The line that links an MR to `step`; `None` for a step no plan lists.
    pub(crate) fn link_line(&self, step: &Step) -> Option<String> {
        let plan = self.plan.as_ref().filter(|_| step.notes.is_some())?;
        Some(format!("Plan: {}#{}", plan.path, step.id))
    }

    pub(crate) fn graph(&self) -> Graph {
        Graph::new(&self.steps)
    }

    /// The step as plain text for whoever builds it, with the line that links their MR back to it; `None` for a step no
    /// plan lists.
    pub(crate) fn brief(&self, step: &Step) -> Option<String> {
        let (plan, notes) = (self.plan.as_ref()?, step.notes.as_ref()?);
        let titled = |title: &str, lines: Vec<String>| (!lines.is_empty()).then(|| format!("{title}\n{}", lines.join("\n")));
        let decided = notes.decisions.iter().map(|decision| format!("- {}. {}. {}", decision.id, decision.text, decision.why)).collect();
        let parts = [
            Some(plan.name.clone()),
            Some(plan.goal.clone()),
            Some(format!("Step {}. {}\n{}", step.id, step.name, notes.text)),
            notes.done_when.as_ref().map(|done| format!("Done when: {done}")),
            titled("Decided:", decided),
            titled("Out of scope:", plan.out_of_scope.iter().map(|left_out| format!("- {left_out}")).collect()),
            Some(format!("Tick the box of step {} in {} in the same MR.", step.id, plan.path)),
            self.link_line(step).map(|line| format!("End the description of the MR with this line:\n{line}")),
        ];
        Some(
            parts
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .map(|part| part.trim_end().to_owned())
                .collect::<Vec<_>>()
                .join("\n\n"),
        )
    }

    /// The step that waits on me first.
    pub(crate) fn first_on_me(&self) -> Option<&Step> {
        self.waits_on_me().min_by_key(Waiting::rank).map(|waiting| waiting.step)
    }

    /// The step `was` is now: the one that has an MR of it, as another plan may use its id, else the one of its id.
    pub(crate) fn step_now(&self, was: &Step) -> Option<&Step> {
        let has_its_mr = |step: &&Step| was.every_mr().any(|mr| step.has_mr(&mr.key()));
        let of_its_id = self.steps.iter().find(|step| step.id == was.id);
        of_its_id.filter(has_its_mr).or_else(|| self.steps.iter().find(has_its_mr)).or(of_its_id)
    }

    /// An MR that does two steps waits once: where its agent waits, else on the first.
    pub(crate) fn waits_on_me(&self) -> impl Iterator<Item = Waiting<'_>> {
        let turns = self.steps.iter().filter_map(|step| step.turn.as_ref());
        let mut seen: HashSet<&MrKey> = turns.filter_map(Turn::mr_of_an_agent_on_me).collect();
        self.steps.iter().filter_map(move |step| {
            let turn = step.turn.as_ref()?;
            let next_move = turn.my_move()?;
            if turn.mr_on_me().is_some_and(|mr| !seen.insert(mr)) {
                return None;
            }
            Some(Waiting { track: self, step, next_move, turn })
        })
    }
}

impl Step {
    fn new(
        outline: OutlineStep,
        frees: usize,
        progress: &Progress<'_>,
        reader: &Reader<'_>,
        is_elsewhere: impl Fn(&MrKey) -> bool,
        agents: Vec<StepAgent>,
    ) -> Self {
        let stage = progress.stage_of(&outline);
        let drift = outline.drift(stage);
        let OutlineStep { id, name, role, needs, mrs, parts, notes } = outline;
        let beside = agents::turn_with_no_open_mr(&agents, &mrs, stage);
        let turn = turn_on(&mrs, &agents, progress, reader, is_elsewhere, beside);
        Self { id, name, role, stage, needs, frees, turn, agents, drift, parts, notes, overview: None, mrs }
    }

    /// What holds it when no step does: the title of an open question, else the words of its plan.
    pub(crate) fn blocked_by(&self) -> Option<String> {
        Some(self.notes.as_ref()?.blocker.as_ref()?.title())
    }

    pub(crate) fn open_questions(&self) -> &[OpenQuestion] {
        self.notes.as_ref().and_then(|notes| notes.blocker.as_ref()).map_or(&[], |blocker| &blocker.open_questions)
    }

    /// `1 of 2 parts done`, while nobody is on the parts left.
    pub(crate) fn parts_words(&self) -> Option<String> {
        self.parts.filter(|_| self.open_mrs().next().is_none())?.words()
    }

    pub(crate) fn open_mrs(&self) -> impl Iterator<Item = &QueueMr> {
        self.mrs.iter().filter(|member| member.is_open()).map(|member| &member.mr)
    }

    /// Its MRs, the merged ones too.
    pub(crate) fn every_mr(&self) -> impl Iterator<Item = &QueueMr> {
        self.mrs.iter().map(|member| &member.mr)
    }

    /// Nobody is on it, all it needs is merged, and no agent took it: one that stopped left it to take.
    pub(crate) fn can_start(&self) -> bool {
        self.stage == Stage::CanStart && self.turn.is_none()
    }

    /// What its agents ask me, when it waits on that.
    pub(crate) fn questions(&self) -> Vec<&str> {
        let asks = self.turn.as_ref().and_then(Turn::my_move) == Some(Move::AnswerAgent);
        self.agents.iter().filter(|_| asks).filter_map(StepAgent::asks_here).collect()
    }

    /// The agent that gives the step its turn, else the most pressing one.
    pub(crate) fn agent_to_open(&self) -> Option<&StepAgent> {
        let gives_the_turn = |agent: &&StepAgent| self.turn.as_ref().is_some_and(|turn| agent.gives(turn));
        self.agents.iter().find(gives_the_turn).or_else(|| self.agents.first())
    }

    /// The MR `agent` works on: the one to act on when it does several.
    pub(crate) fn mr_of(&self, agent: &StepAgent) -> Option<&QueueMr> {
        let next = self.next_mr().filter(|mr| agent.mrs().contains(&mr.key()));
        next.or_else(|| self.every_mr().find(|mr| agent.mrs().first() == Some(&mr.key())))
    }

    /// What the most pressing of its agents is doing; on a merged step, only one that still asks or works, and on no step left.
    pub(crate) fn agent_state(&self) -> Option<SessionState> {
        let shows = |agent: &&StepAgent| self.stage != Stage::Merged || agent.is_left_here();
        self.agents.iter().find(shows).map(StepAgent::state)
    }

    /// Whether somebody still has to open its first MR.
    pub(crate) fn lacks_mr(&self) -> bool {
        self.mrs.is_empty() && self.stage != Stage::Merged
    }

    pub(crate) fn has_mr(&self, key: &MrKey) -> bool {
        self.every_mr().any(|mr| mr.key() == *key)
    }

    /// The MR to act on: the one of its turn first, else the last open one, else the last merged.
    pub(crate) fn next_mr(&self) -> Option<&QueueMr> {
        let on_turn = self.turn.as_ref().and_then(|turn| turn.mr.as_ref());
        let on_turn = self.every_mr().find(|mr| Some(mr.key()) == on_turn.cloned());
        on_turn.or_else(|| self.mrs.iter().max_by_key(|member| (member.is_open(), member.mr.updated_at)).map(|member| &member.mr))
    }

    /// The one of `next_mr`, unless it merged.
    pub(crate) fn next_open_mr(&self) -> Option<&QueueMr> {
        let next = self.next_mr()?.key();
        self.open_mrs().find(|mr| mr.key() == next)
    }
}

/// Who moves next on a step, of its open MRs with the agents on them and of `beside`, what an agent on none of them gives: one
/// that waits on me and that no other step can show (`is_elsewhere`) goes first.
fn turn_on(
    mrs: &[Member],
    agents: &[StepAgent],
    progress: &Progress<'_>,
    reader: &Reader<'_>,
    is_elsewhere: impl Fn(&MrKey) -> bool,
    beside: Option<Turn>,
) -> Option<Turn> {
    let turns = mrs.iter().filter(|member| member.is_open()).map(|member| {
        let below = member.waits_for.iter().find(|id| !progress.merged.contains(id));
        agents::turn_with_agent(Turn::next(&member.mr, reader, below), agents, reader.last_read.get(&member.mr.key()).copied())
    });
    turns.chain(beside).min_by_key(|turn| (turn.my_move().is_none(), turn.mr_on_me().is_some_and(&is_elsewhere), turn.rank()))
}

/// Each text after its length, so no two different lists read the same.
fn hash_of<'a>(texts: impl Iterator<Item = &'a str>) -> String {
    let mut hash = sha1_smol::Sha1::new();
    for text in texts {
        hash.update(&(text.len() as u64).to_le_bytes());
        hash.update(text.as_bytes());
    }
    hash.digest().to_string()
}

/// `B C`.
pub(crate) fn join_ids<'a>(ids: impl IntoIterator<Item = &'a StepId>) -> String {
    ids.into_iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
}

/// How far the whole track went: what a step's own stage rests on.
struct Progress<'a> {
    merged: &'a HashSet<StepId>,
    /// `OutlineStep::is_to_start`, those merged too.
    to_start: &'a HashSet<StepId>,
    has_needs: bool,
    /// The first step to start that is not merged, follow-ups left out.
    first_unstarted: Option<StepId>,
    knows_open: bool,
}

impl Progress<'_> {
    fn stage_of(&self, step: &OutlineStep) -> Stage {
        let is_next = self.has_needs || self.first_unstarted.as_ref() == Some(&step.id);
        let is_under_way = !self.to_start.contains(&step.id);
        match () {
            () if self.merged.contains(&step.id) => Stage::Merged,
            () if is_under_way && step.has_no_open_work() => Stage::InReview,
            () if step.mrs.iter().any(|member| member.is_open() && !member.mr.draft) => Stage::InReview,
            () if is_under_way => Stage::Draft,
            () if step.notes.as_ref().is_some_and(|notes| notes.blocker.is_some()) => Stage::Blocked,
            () if self.knows_open && step.role != Role::After && is_next && step.needs.iter().all(|need| self.merged.contains(need)) => {
                Stage::CanStart
            }
            () => Stage::Waits,
        }
    }
}

/// No MR of a step does the whole of it.
fn has_only_parts(mrs: &[Member]) -> bool {
    mrs.iter().all(|member| member.share != Share::Whole)
}

/// The steps that are done. One merged in part, or into the branch of an MR still open, is not, unless the plan says it is.
fn merged_steps(steps: &[OutlineStep], branches: &Branches<'_>) -> HashSet<StepId> {
    let is_in_an_open_one = |step: &OutlineStep| step.mrs.iter().any(|member| branches.is_below_an_open_one(&member.mr));
    let is_done = |step: &&OutlineStep| {
        step.has_no_open_work() && (step.is_done_in_plan() || !(has_only_parts(&step.mrs) || is_in_an_open_one(step)))
    };
    steps.iter().filter(is_done).map(|step| step.id.clone()).collect()
}

/// The steps left among `steps`, in dependency order, that wait on `step`.
fn freed_by<'a>(steps: &'a [Step], step: &'a Step) -> Vec<&'a StepId> {
    let (mut held, mut left) = (HashSet::from([&step.id]), vec![]);
    for later in steps.iter().skip_while(|other| other.id != step.id).skip(1) {
        if later.needs.iter().any(|need| held.contains(need)) {
            held.insert(&later.id);
            left.extend((later.stage != Stage::Merged).then_some(&later.id));
        }
    }
    left
}

/// Each step with the names of the ones it frees, which only the JSON holds for all.
fn with_steps_freed<S: Serializer>(steps: &[Step], serializer: S) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Freeing<'a> {
        #[serde(flatten)]
        step: &'a Step,
        frees: Vec<&'a StepId>,
    }
    serializer.collect_seq(steps.iter().map(|step| Freeing { step, frees: freed_by(steps, step) }))
}

/// For each step, how many not `merged` need it, straight or through another: a set of bits per step, filled from the last one.
fn freed_counts(steps: &[OutlineStep], merged: &HashSet<StepId>) -> Vec<usize> {
    let indexes = StepIndexes::from_ids(steps.iter().map(|step| &step.id));
    let mut freed = vec![vec![0_u64; steps.len().div_ceil(64)]; steps.len()];
    for (at, step) in steps.iter().enumerate().rev() {
        let mut with_it = freed[at].clone();
        with_it[at / 64] |= u64::from(!merged.contains(&step.id)) << (at % 64);
        for need in indexes.find(&step.needs).filter(|&need| need < at) {
            freed[need].iter_mut().zip(&with_it).for_each(|(bits, more)| *bits |= more);
        }
    }
    freed.iter().map(|bits| bits.iter().map(|bits| bits.count_ones() as usize).sum()).collect()
}

#[cfg(test)]
mod tests {
    use super::fixture::{mergeable, mr};
    use super::*;
    use crate::forge::{Kind, Me, MergeVerdict, PipelineStatus, Where};
    use chrono::Duration;

    fn mine(mrs: Vec<QueueMr>) -> Sections {
        Sections { mine: mrs, ..Sections::default() }
    }

    fn tracks(sections: &Sections) -> Vec<Track> {
        fixture::tracks(sections, None, &Memory::default())
    }

    /// Each step as `!3 needs !1, frees !4`.
    fn graph(track: &Track) -> Vec<String> {
        let line = |step: &Step| format!("{} needs {}, frees {}", step.id, join_ids(&step.needs), join_ids(track.freed_by(step)));
        track.steps.iter().map(line).collect()
    }

    fn moves(tracks: &[Track]) -> Vec<(Move, String)> {
        waits_on_me(tracks).into_iter().map(|waiting| (waiting.next_move, waiting.step.id.to_string())).collect()
    }

    #[test]
    fn a_stack_is_a_track_and_a_lone_mr_is_not() {
        let found = tracks(&mine(vec![mr(1, "nina", "pdf-1", "main"), mr(2, "nina", "pdf-2", "pdf-1"), mr(9, "nina", "fix", "main")]));
        assert_eq!(found.iter().map(graph).collect::<Vec<_>>(), [["!1 needs , frees !2", "!2 needs !1, frees "]]);
    }

    #[test]
    fn a_step_frees_every_step_above_it_near_or_far() {
        let fork = mine(vec![mr(4, "nina", "d", "b"), mr(3, "nina", "c", "a"), mr(2, "nina", "b", "a"), mr(1, "nina", "a", "main")]);
        let expected = ["!1 needs , frees !2 !3 !4", "!2 needs !1, frees !4", "!3 needs !1, frees ", "!4 needs !2, frees "];
        assert_eq!(graph(&tracks(&fork)[0]), expected);
    }

    #[test]
    fn mrs_that_target_each_other_start_at_the_first_one() {
        let found = tracks(&mine(vec![mr(1, "nina", "x", "y"), mr(2, "nina", "y", "x")]));
        assert_eq!(graph(&found[0]), ["!1 needs , frees !2", "!2 needs !1, frees "]);
    }

    #[test]
    fn a_stack_spread_over_two_sections_is_one_track() {
        let sections = Sections { to_review: vec![mr(1, "omar", "a", "main")], open: vec![mr(2, "omar", "b", "a")], ..Sections::default() };
        assert_eq!(tracks(&sections)[0].steps.len(), 2);
    }

    #[test]
    fn an_mr_in_two_sections_is_one_step() {
        let twice = mr(2, "nina", "b", "a");
        let sections = Sections { to_review: vec![twice.clone()], ..mine(vec![mr(1, "nina", "a", "main"), twice]) };
        assert_eq!(graph(&tracks(&sections)[0]), ["!1 needs , frees !2", "!2 needs !1, frees "]);
    }

    #[test]
    fn mrs_into_a_long_lived_branch_do_not_build_on_its_release() {
        let sections =
            mine(vec![mr(10, "nina", "develop", "main"), mr(11, "nina", "feat-a", "develop"), mr(12, "nina", "feat-b", "develop")]);
        assert_eq!(tracks(&sections), []);
    }

    #[test]
    fn a_step_on_github_goes_by_its_number_sign() {
        let sections = mine(vec![mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a")]);
        let found = fixture::tracks_of(&sections, &Hosts::one("github.com", Kind::GitHub), &"nina".into());
        assert_eq!(graph(&found[0]), ["#1 needs , frees #2", "#2 needs #1, frees "]);
    }

    #[test]
    fn an_mr_of_mine_on_another_host_goes_by_my_name_there() {
        let there = |mr: QueueMr| QueueMr { host: Where::Other("github.com".into()), author: "nina-gh".into(), ..mr };
        let sections = mine(vec![there(mergeable(mr(1, "", "a", "main"))), there(mr(2, "", "b", "a"))]);
        let me = Identities::from("nina").with_host("github.com".into(), Me::from("nina-gh"));
        let found = fixture::tracks_of(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &me);
        assert_eq!(moves(&found), [(Move::Merge, "!1".to_owned())]);
    }

    #[test]
    fn tracks_that_wait_on_me_come_first_then_the_last_changed() {
        let stack = |base: u64, days: i64, verdict| {
            let (low, high) = (format!("low-{base}"), format!("high-{base}"));
            let changed = |mr: QueueMr| QueueMr { updated_at: mr.updated_at + Duration::days(days), ..mr };
            let base_mr = QueueMr { merge_verdict: verdict, ..mr(base, "nina", &low, "main") };
            [changed(base_mr), changed(mr(base + 1, "nina", &high, &low))]
        };
        let stacks =
            [stack(10, 1, MergeVerdict::NotAllowed), stack(20, 5, MergeVerdict::NotAllowed), stack(30, 0, MergeVerdict::Mergeable)];
        let names: Vec<String> = tracks(&mine(stacks.concat())).into_iter().map(|track| track.name).collect();
        assert_eq!(names, ["mr 30", "mr 20", "mr 10"]);
    }

    #[test]
    fn what_waits_on_me_goes_from_merging_to_marking_ready() {
        let sections = Sections {
            to_review: vec![mr(5, "omar", "e", "main")],
            open: vec![mr(6, "omar", "f", "e")],
            mine: vec![
                QueueMr { draft: true, ..mr(3, "nina", "c", "b") },
                QueueMr { pipeline: Some(PipelineStatus::Failed), ..mr(2, "nina", "b", "a") },
                mergeable(mr(1, "nina", "a", "main")),
            ],
            ..Sections::default()
        };
        let expected = [(Move::Merge, "!1"), (Move::Review, "!5"), (Move::FixPipeline, "!2"), (Move::MarkReady, "!3")];
        assert_eq!(moves(&tracks(&sections)), expected.map(|(next, id)| (next, id.to_owned())));
    }

    #[test]
    fn among_equal_moves_the_one_that_frees_the_most_comes_first_then_the_longest_untouched() {
        let older = |mr: QueueMr| QueueMr { updated_at: mr.updated_at - Duration::days(1), ..mr };
        let sections = mine(vec![
            mergeable(mr(1, "nina", "a", "main")),
            mr(2, "nina", "b", "a"),
            older(mergeable(mr(3, "nina", "c", "main"))),
            mr(4, "nina", "d", "c"),
            mergeable(mr(5, "nina", "e", "main")),
            mr(6, "nina", "f", "e"),
            mr(7, "nina", "g", "f"),
        ]);
        let steps: Vec<String> = moves(&tracks(&sections)).into_iter().map(|(_, id)| id).collect();
        assert_eq!(steps, ["!5", "!3", "!1"]);
    }
}

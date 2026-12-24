//! Any queues, one after the other, through the whole of `Inputs::outcome`: MRs that merge and close, a plan that is read, moves or
//! goes, agents at work, choices, and days that pass.
use super::moved::{TEXT, plans};
use super::*;
use crate::agent::{ProjectBranch, SessionState, Watched};
use crate::forge::{Hosts, Kind};
use crate::track::{Inputs, MatchedBy, Move, Origin, Outcome, Overviews, Step, Turn, waits_on_me};
use chrono::{DateTime, Duration, Utc};
use proptest::collection::vec;
use proptest::strategy::Strategy;
use std::sync::Arc;

const MRS: u64 = 6;

/// What the project looks like: who builds on whom and what each MR says never change.
struct Project {
    mrs: Vec<QueueMr>,
    states: Vec<MrState>,
}

/// An MR by the one below it and what it says; then where it stands: closed, merged, or open.
fn any_mrs() -> impl Strategy<Value = Vec<(u64, u8)>> {
    vec((0..MRS, 0_u8..7), MRS as usize)
}

fn any_states() -> impl Strategy<Value = Vec<u8>> {
    vec(0_u8..6, MRS as usize)
}

impl Project {
    fn new(mrs: &[(u64, u8)]) -> Self {
        let row = |(number, &(below, says)): (u64, &(u64, u8))| {
            let description = match says {
                1 => format!("Plan: {PATH}#A"),
                2 => format!("Part of {PATH}.\nIt does step B."),
                3 => "It does step C.".to_owned(),
                4 => format!("Plan: {MOVED}#A"),
                5 => format!("Part of {MOVED}.\nIt does step B."),
                _ => String::new(),
            };
            let target = Some(below % number).filter(|below| *below > 0).map_or("main".to_owned(), |below| format!("b{below}"));
            QueueMr { description, ..mr(number, "nina", &format!("b{number}"), &target) }
        };
        Self { mrs: (1..).zip(mrs).map(row).collect(), states: vec![MrState::Closed; mrs.len()] }
    }

    /// A merged MR stays so. One whose base merged may go to `main`, unless it merged itself.
    fn after(self, states: &[u8]) -> Self {
        let now = |(was, state): (&MrState, &u8)| match (was, state) {
            (MrState::Merged, _) | (_, 1) => MrState::Merged,
            (_, 0) => MrState::Closed,
            _ => MrState::Open,
        };
        let now: Vec<MrState> = self.states.iter().zip(states).map(now).collect();
        let is_merged = |branch: &str| self.mrs.iter().zip(&now).any(|(mr, state)| mr.source_branch == branch && *state == MrState::Merged);
        let target = |(at, mr): (usize, &QueueMr)| {
            let goes_to_main = states[at] >= 4 && now[at] == MrState::Open && is_merged(&mr.target_branch);
            QueueMr { target_branch: if goes_to_main { "main".to_owned() } else { mr.target_branch.clone() }, ..mr.clone() }
        };
        Self { mrs: self.mrs.iter().enumerate().map(target).collect(), states: now }
    }

    fn queue(&self) -> Sections {
        open(self.mrs.iter().zip(&self.states).filter(|(_, state)| **state == MrState::Open).map(|(mr, _)| mr.clone()).collect::<Vec<_>>())
    }

    fn answers(&self, asked: &[MrKey]) -> Vec<FoundMr> {
        self.mrs.iter().zip(&self.states).filter(|(mr, _)| asked.contains(&mr.key())).map(|(mr, state)| found(mr, *state)).collect()
    }

    fn state_of(&self, key: &MrKey) -> MrState {
        self.states[(key.number - 1) as usize]
    }
}

fn plan_in(path: Option<&str>) -> Plans {
    path.map_or(plans([]), |path| plans([(path, TEXT)]))
}

/// What a session is doing, and the MR or the step it is tied to.
fn any_agents() -> impl Strategy<Value = Vec<(u8, u8, u64)>> {
    vec((0_u8..4, 0_u8..4, 1..=MRS), 0..4)
}

fn agent(at: usize, (state, tie, number): (u8, u8, u64)) -> Arc<Watched> {
    let state = [SessionState::Waiting, SessionState::Working, SessionState::Done, SessionState::Stopped][state as usize];
    let on = |name: String| Some(ProjectBranch { project: "acme/widgets".into(), name });
    let session = fixture::session(&format!("job-{at}"), state);
    let key = MrKey::new("acme/widgets", number);
    Arc::new(match tie {
        0 => Watched { remembered_for: vec![key], ..session },
        1 => Watched { branch: on(format!("b{number}")), ..session },
        2 => Watched { branch: on(format!("feat/export-{}", ["a", "b", "c"][number as usize % 3])), ..session },
        _ => Watched { remembered_for: vec![key.clone(), MrKey { number: number % MRS + 1, ..key }], ..session },
    })
}

/// A revu: what it remembers and shows.
#[derive(Default)]
struct Revu {
    memory: Memory,
    shown: Vec<Track>,
}

/// What a revu reads beside its queue.
struct Around<'a> {
    plans: Option<&'a Plans>,
    agents: &'a [Arc<Watched>],
    last_read: &'a HashMap<MrKey, DateTime<Utc>>,
    today: NaiveDate,
}

impl Around<'_> {
    fn outcome(&self, sections: &Sections, origin: Origin, revu: Revu) -> Outcome {
        Inputs {
            sections,
            origin,
            hosts: &Hosts::one("gitlab.com", Kind::GitLab),
            me: &"nina".into(),
            plans: self.plans,
            memory: Some(revu.memory),
            shown: &revu.shown,
            sessions: self.agents,
            last_read: self.last_read,
            overviews: &Overviews::default(),
            today: self.today,
            guesses: true,
            scores: None,
        }
        .outcome()
    }

    /// A refresh: the queue lands, the forge answers for the MRs that left, and what changed goes to `file`.
    fn refresh(&self, project: &Project, revu: Revu, file: &mut Records) -> Revu {
        let sections = project.queue();
        let mut save = |outcome: &Outcome| {
            if let Some(sighting) = &outcome.to_save {
                *file = std::mem::take(file).with_sighting(sighting);
            }
        };
        let mut outcome = self.outcome(&sections, Origin::Forge, revu);
        save(&outcome);
        if let Some(unlisted) = outcome.unlisted {
            let memory = outcome.memory.unwrap().with_found(project.answers(&unlisted.to_ask));
            outcome = self.outcome(&sections, Origin::ForgeAsked, Revu { memory, shown: outcome.tracks });
            save(&outcome);
        }
        Revu { memory: outcome.memory.unwrap(), shown: outcome.tracks }
    }
}

/// What the reader answered so far: the refused MRs, and the ones put in a step.
#[derive(Default)]
struct Answered {
    refused: BTreeSet<MrKey>,
    added: BTreeMap<MrKey, StepId>,
}

impl Answered {
    /// The reader accepts or refuses a guess of the plan of `revu`, for the change to save.
    fn answer(&mut self, revu: &Revu, accepts: bool, pick: usize, today: NaiveDate) -> Option<Edit> {
        let track = revu.shown.iter().find(|track| !track.guesses.is_empty())?;
        let guess = &track.guesses[pick % track.guesses.len()];
        let key = guess.mr.key();
        self.added.remove(&key);
        self.refused.remove(&key);
        let choice = if accepts {
            self.added.insert(key.clone(), guess.step.clone());
            Choice::Added(guess.step.clone())
        } else {
            self.refused.insert(key.clone());
            Choice::Refused
        };
        Some(Edit::of_mr(track, key, Some(choice), today))
    }

    fn assert_stand(&self, tracks: &[Track], sections: &Sections) {
        let is_answered = |key: &MrKey| self.refused.contains(key) || self.added.contains_key(key);
        for track in tracks.iter().filter(|track| track.plan.is_some()) {
            assert_eq!(track.guesses.iter().find(|guess| is_answered(&guess.mr.key())), None, "asked about again");
            let by_reader = |member: &&Member| member.matched_by == MatchedBy::Reader;
            let put =
                track.steps.iter().flat_map(|step| &step.mrs).filter(by_reader).find(|member| self.refused.contains(&member.mr.key()));
            assert_eq!(put, None, "refused, and in a step");
            for (key, step) in self.added.iter().filter(|(key, _)| lists(sections, key)) {
                assert!(track.steps.iter().any(|on| on.id == *step && on.has_mr(key)), "{key:?} left {step}");
            }
        }
    }
}

fn lists(sections: &Sections, key: &MrKey) -> bool {
    sections.all().any(|mr| mr.key() == *key)
}

fn mrs_of(track: &Track) -> BTreeSet<MrKey> {
    track.every_mr().map(QueueMr::key).collect()
}

fn assert_each_mr_has_one_track(tracks: &[Track]) {
    assert_eq!(tracks.iter().map(|track| &track.id).collect::<HashSet<_>>().len(), tracks.len(), "two tracks share an id");
    let mrs: Vec<MrKey> = tracks.iter().flat_map(mrs_of).collect();
    assert_eq!(mrs.iter().collect::<HashSet<_>>().len(), mrs.len(), "an MR is in two tracks");
}

fn assert_steps_hold_together(tracks: &[Track]) {
    for (track, step) in tracks.iter().flat_map(|track| track.steps.iter().map(move |step| (track, step))) {
        assert_eq!(track.freed_by(step).len(), step.frees, "{} frees", step.id);
        let next_move = step.turn.as_ref().and_then(Turn::my_move);
        match step.stage {
            Stage::Merged => {
                assert_eq!(step.open_mrs().next(), None, "{} merged with an open MR", step.id);
                assert!(matches!(next_move, None | Some(Move::AnswerAgent)), "{} merged, and I {next_move:?}", step.id);
            }
            Stage::CanStart => assert!(track.open_needs(step).is_empty() && step.mrs.is_empty(), "{} can start", step.id),
            _ => {}
        }
    }
}

/// An MR waits once and is open, no merge leads to the branch of a merged MR, and an agent asks at most once.
fn assert_waits_are_right(tracks: &[Track], project: &Project, memory: &Memory) {
    let (mut mrs, mut agents) = (HashSet::new(), HashSet::new());
    for waiting in waits_on_me(tracks) {
        if waiting.next_move == Move::AnswerAgent {
            let agent = waiting.step.agent_to_open().unwrap();
            assert_eq!(agent.state(), SessionState::Waiting);
            assert!(agents.insert(agent.session().id.clone()), "one agent asks twice");
            continue;
        }
        let Some(key) = &waiting.turn.mr else { continue };
        assert!(mrs.insert(key.clone()), "{key:?} waits twice");
        assert_eq!(project.state_of(key), MrState::Open, "{key:?} waits");
        let target = &waiting.step.every_mr().find(|mr| mr.key() == *key).unwrap().target_branch;
        let below = project.mrs.iter().find(|mr| mr.source_branch == *target);
        let is_left_behind = below.is_some_and(|below| memory.state_of(&below.key()) == Some(MrState::Merged));
        assert!(!is_left_behind || !matches!(waiting.next_move, Move::Merge | Move::TryMerging), "{key:?} merges into {target}");
    }
}

/// `tracks` by id, with no agent and nobody's turn.
fn without_turns(tracks: Vec<Track>) -> BTreeMap<String, Track> {
    let step = |step: Step| Step { turn: None, agents: vec![], ..step };
    let track = |track: Track| (track.id.to_string(), Track { steps: track.steps.into_iter().map(step).collect(), ..track });
    tracks.into_iter().map(track).collect()
}

/// The day each finished track was first seen so, by its MRs. A plan not read yet shows as several stacks, and is not finished
/// while an MR of any of them is open.
#[derive(Default)]
struct Finished(BTreeMap<BTreeSet<MrKey>, NaiveDate>);

impl Finished {
    fn assert_leaves_in_time(&mut self, all: &[Track], revu: &Revu, project: &Project, today: NaiveDate) {
        let holds = |record: &&Record, mrs: &BTreeSet<MrKey>| record.members.iter().any(|member| mrs.contains(&member.mr));
        let is_open = |record: &Record| record.members.iter().any(|member| project.state_of(&member.mr) == MrState::Open);
        let is_over = |mrs: &BTreeSet<MrKey>| !revu.memory.records.0.iter().filter(|record| holds(record, mrs)).any(is_open);
        let finished = all.iter().filter(|track| track.is_finished()).map(mrs_of).filter(|mrs| !mrs.is_empty() && is_over(mrs));
        let finished: BTreeSet<_> = finished.collect();
        self.0.retain(|mrs, _| finished.contains(mrs));
        for mrs in finished {
            self.0.entry(mrs).or_insert(today);
        }
        for track in &revu.shown {
            let days = self.0.get(&mrs_of(track)).map(|since| (today - *since).num_days());
            assert!(days.is_none_or(|days| days < 7), "{} finished {days:?} days ago", track.id);
        }
    }
}

proptest::proptest! {
    #[test]
    fn whatever_happens_the_tracks_hold_together_and_settle(
        mrs in any_mrs(),
        turns in vec((any_states(), 0_u8..8, 0_i64..20, any_agents(), (0_u8..4, 0_usize..4)), 1..7),
    ) {
        let (mut project, mut revu, mut file) = (Project::new(&mrs), Revu::default(), Records::default());
        let (mut answered, mut finished, mut last_read, mut day) = (Answered::default(), Finished::default(), HashMap::new(), today());
        let mut furthest = 0;
        for (states, plan, days, agents, (act, pick)) in turns {
            day += Duration::days(days);
            // The plan is not read at times; its file moves, then goes, and never comes back.
            furthest = furthest.max(plan.saturating_sub(4));
            let plans = (plan > 0).then(|| plan_in([Some(PATH), Some(PATH), Some(MOVED), None][furthest as usize]));
            let agents: Vec<Arc<Watched>> = agents.into_iter().enumerate().map(|(at, facts)| agent(at, facts)).collect();
            project = project.after(&states);
            answered.added.retain(|key, _| project.state_of(key) != MrState::Closed);
            let sections = project.queue();
            let around = Around { plans: plans.as_ref(), agents: &agents, last_read: &last_read, today: day };

            revu = around.refresh(&project, revu, &mut file);
            assert_eq!(file, revu.memory.records, "the cache and the memory differ");
            assert_each_mr_has_one_track(&revu.shown);
            assert_steps_hold_together(&revu.shown);
            assert_waits_are_right(&revu.shown, &project, &revu.memory);
            answered.assert_stand(&revu.shown, &sections);
            let all = tracks(&revu.memory, &sections, plans.as_ref());
            finished.assert_leaves_in_time(&all, &revu, &project, day);
            let is_listed = |track: &&Track| track.steps.iter().flat_map(Step::open_mrs).any(|mr| lists(&sections, &mr.key()));
            let is_shown = |track: &Track| revu.shown.iter().any(|shown| shown.id == track.id);
            assert!(all.iter().filter(is_listed).all(is_shown), "an open MR is hidden");

            let again = |agents| {
                let revu = Revu { memory: revu.memory.clone(), shown: revu.shown.clone() };
                Around { agents, ..around }.outcome(&sections, Origin::ForgeAsked, revu)
            };
            assert_eq!(again(&agents).to_save, None, "saves for ever");
            assert_eq!(without_turns(again(&[]).tracks), without_turns(revu.shown.clone()), "an agent changes more than who moves");

            if act == 3 {
                let read_at = day.and_hms_opt(0, 0, 0).unwrap().and_utc();
                last_read = last_read.into_iter().chain(sections.all().map(|mr| (mr.key(), read_at))).collect();
            } else if let Some(edit) = (act < 2).then(|| answered.answer(&revu, act == 0, pick, day)).flatten() {
                file = file.with_edit(&edit);
                revu.memory = revu.memory.with_edit(&edit);
            }
        }
    }

    #[test]
    fn two_revus_that_share_the_cache_lose_no_answer_of_the_reader(
        mrs in any_mrs(),
        turns in vec((0_usize..2, any_states(), proptest::option::of(proptest::bool::ANY), (0_u8..3, 0_usize..4)), 1..9),
    ) {
        let (mut project, mut revus, mut file) = (Project::new(&mrs), [Revu::default(), Revu::default()], Records::default());
        let (mut answered, last_read) = (Answered::default(), HashMap::new());
        let mut closed_once = BTreeSet::new();
        for (who, states, is_moved, (act, pick)) in turns {
            project = project.after(&states);
            let plans = is_moved.map(|is_moved| plan_in(Some(if is_moved { MOVED } else { PATH })));
            let around = Around { plans: plans.as_ref(), agents: &[], last_read: &last_read, today: today() };
            let mut revu = around.refresh(&project, std::mem::take(&mut revus[who]), &mut file);
            // A revu that did not look while it was open again still knows it as closed.
            closed_once.extend(project.mrs.iter().map(QueueMr::key).filter(|key| project.state_of(key) == MrState::Closed));
            answered.added.retain(|key, _| !closed_once.contains(key));
            assert_eq!(file.0.iter().map(|record| &record.id).collect::<HashSet<_>>().len(), file.0.len(), "two records share an id");
            let own: HashSet<&MrKey> = file.members().map(|(_, member)| &member.mr).collect();
            assert_eq!(file.members().count(), own.len(), "an MR is in two records");
            let has = |mr: &MrKey, choice: &Choice| file.0.iter().any(|record| record.choices.of_mr(mr) == Some(choice));
            assert!(answered.refused.iter().all(|mr| has(mr, &Choice::Refused)), "a refusal is lost: {file:?}");
            assert!(answered.added.iter().all(|(mr, step)| has(mr, &Choice::Added(step.clone()))), "an added MR is lost: {file:?}");
            if let Some(edit) = (act < 2).then(|| answered.answer(&revu, act == 0, pick, today())).flatten() {
                file = file.with_edit(&edit);
                revu.memory = revu.memory.with_edit(&edit);
            }
            revus[who] = revu;
        }
    }
}

//! MRs that probably do a step of a plan. No fact says so, so nothing of a track rests on one until the reader accepts it.
use super::prose::step_said;
use super::record::History;
use super::{MatchedBy, Plans, StepId};
use crate::forge::QueueMr;
use serde::Serialize;
use std::collections::HashMap;

/// More than this on one track is noise.
pub(super) const MOST_GUESSES: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Guess {
    #[serde(flatten)]
    pub(crate) mr: QueueMr,
    /// The step it probably does.
    pub(crate) step: StepId,
    /// What its description says of that step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) said: Option<String>,
    /// How sure Jev is of it, in hundredths; with no words either, the reader had put the MR there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sure: Option<u8>,
    /// Jev is sure enough for the MR to show on the step itself, and not only as a thing to check.
    pub(crate) joined: bool,
}

impl Guess {
    /// `mr` as a guess again, once the reader takes it out of the `step` they had put it in.
    pub(crate) fn of_added(mr: &QueueMr, step: &StepId) -> Self {
        Self { mr: mr.clone(), step: step.clone(), said: None, sure: None, joined: false }
    }

    pub(crate) fn is_added_by_reader(&self) -> bool {
        self.said.is_none() && self.sure.is_none()
    }

    /// Why revu thinks so.
    pub(crate) fn why(&self) -> String {
        let said = self.said.as_ref().map(|said| format!("its description says \"{said}\""));
        let sure = self.sure.map(|sure| format!("Jev is {sure}% sure"));
        match (said, sure) {
            (Some(said), Some(sure)) => format!("{said}, and {sure}"),
            (Some(said), None) => said,
            (None, Some(sure)) => format!("its words are close to the step, and {sure}"),
            (None, None) => MatchedBy::Reader.words().to_owned(),
        }
    }
}

/// An open MR in no step.
#[derive(Clone, Copy)]
pub(super) struct Unplaced<'a> {
    pub(super) mr: &'a QueueMr,
    /// The one its description names, by its place in the plans.
    pub(super) named_plan: Option<usize>,
}

/// The guesses on each of `plans`. An MR that names no plan is only looked for in the one its author works on, when there is one,
/// as `authors` say.
pub(super) fn guesses(plans: &Plans, unplaced: &[Unplaced<'_>], authors: &Authors<'_>, history: &History<'_>) -> Vec<Vec<Guess>> {
    let refusals = history.refusals(plans);
    let mut found: Vec<Vec<Guess>> = vec![vec![]; plans.plans.len()];
    for Unplaced { mr, named_plan } in unplaced {
        let by_author = || authors.only_plan_of(mr).filter(|_| !mr.description.contains(".md"));
        let Some(place) = named_plan.or_else(by_author) else { continue };
        let plan = &plans.plans[place];
        let (track, key) = (plans.id_of(plan), mr.key());
        let is_refused = if named_plan.is_some() { refusals.of_named_plan(&track, &key) } else { refusals.of_likely_plan(&track, &key) };
        let Some(said) = step_said(plan, &mr.description).filter(|_| !is_refused) else { continue };
        let step = &plan.steps[said.place];
        if !step.notes.is_ticked && (named_plan.is_some() || !step.id.is_number()) {
            found[place].push(Guess { mr: (*mr).clone(), step: step.id.clone(), said: Some(said.words), sure: None, joined: false });
        }
    }
    found
}

/// The plans each author has an MR in.
#[derive(Default)]
pub(super) struct Authors<'a>(HashMap<&'a str, Vec<usize>>);

impl<'a> Authors<'a> {
    pub(super) fn of_mrs(mrs: impl Iterator<Item = (&'a QueueMr, usize)>) -> Self {
        mrs.fold(Self::default(), |mut authors, (mr, plan)| {
            let plans = authors.0.entry(mr.author.as_str()).or_default();
            if !plans.contains(&plan) {
                plans.push(plan);
            }
            authors
        })
    }

    fn only_plan_of(&self, mr: &QueueMr) -> Option<usize> {
        match self.0.get(mr.author.as_str())?.as_slice() {
            [plan] => Some(*plan),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{self, mr, today};
    use super::super::{Choice, Edit, Memory, MyPart, Plan, Role, Sighting, Sources, Stage, Track, can_start, from_queue, waits_on_me};
    use super::*;
    use crate::forge::{FoundMr, Hosts, Kind, MrState, Sections, Where};

    const PATH: &str = "docs/plans/export-plan.md";

    /// A, merged; B and C that need it; D that needs both.
    fn plans() -> Plans {
        let steps = "- [x] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Bar.** Needs A.\n- [ ] **D. Link.** Needs B, C.\n";
        let plan = Plan::parse(PATH, &format!("# Export\n\n## Steps\n\n{steps}")).unwrap();
        Plans { project: "acme/widgets".into(), plans: vec![plan.of_mine()] }
    }

    fn saying(description: &str) -> QueueMr {
        QueueMr { description: description.into(), ..mr(42, "lea", "bar", "main") }
    }

    fn track(mrs: Vec<QueueMr>, memory: &Memory) -> Track {
        fixture::tracks(&Sections { open: mrs, ..Sections::default() }, Some(&plans()), memory).remove(0)
    }

    /// The step the MR of `description` may do, and what it says of it.
    fn guessed(description: &str) -> Option<String> {
        let track = track(vec![saying(description)], &Memory::default());
        assert!(track.guesses.len() < 2, "one guess an MR");
        track.guesses.first().map(|guess| format!("{}: {}", guess.step, guess.said.as_deref().unwrap()))
    }

    fn part_of_the_plan() -> QueueMr {
        saying(&format!("Part of {PATH}.\nIt does step C."))
    }

    fn chosen(memory: Memory, track: &Track, choice: Option<Choice>) -> Memory {
        memory.with_edit(&Edit::of_mr(track, part_of_the_plan().key(), choice, today()))
    }

    fn accepted() -> Memory {
        let before = track(vec![part_of_the_plan()], &Memory::default());
        chosen(Memory::default(), &before, Some(Choice::Added(StepId("C".into()))))
    }

    #[test]
    fn nobody_looks_for_guesses_when_they_are_off() {
        let (sections, plans) = (Sections { open: vec![part_of_the_plan()], ..Sections::default() }, plans());
        let (hosts, me) = (Hosts::one("gitlab.com", Kind::GitLab), "nina".into());
        let last_read = HashMap::new();
        let (plans, sessions) = (Some(&plans), [].as_slice());
        let on = Sources { sections: &sections, hosts: &hosts, me: &me, plans, sessions, last_read: &last_read, looks_for_guesses: true };
        let found = |sources| from_queue(sources, &Memory::default())[0].guesses.len();
        assert_eq!((found(on), found(Sources { looks_for_guesses: false, ..on })), (1, 0));
    }

    #[test]
    fn a_step_already_ticked_makes_no_guess() {
        assert_eq!(guessed(&format!("Part of {PATH}\n\nDoes step B")).as_deref(), Some("B: Does step B"));
        assert_eq!(guessed(&format!("Part of {PATH}\n\nDoes step A")), None);
    }

    #[test]
    fn an_mr_that_names_no_plan_is_looked_for_only_where_its_author_works() {
        assert_eq!(guessed("Does step C."), None, "lea has nothing in the plan");
        let hers = QueueMr { description: format!("Plan: {PATH}#B"), ..mr(41, "lea", "rows", "main") };
        let said = |mrs| track(mrs, &Memory::default()).guesses.into_iter().map(|guess| guess.step.to_string()).collect::<Vec<_>>();
        assert_eq!(said(vec![hers.clone(), saying("Does step C.")]), ["C"]);
        let elsewhere = |mr| QueueMr { project: "acme/gadgets".into(), ..mr };
        assert_eq!(said(vec![hers.clone(), elsewhere(saying("Does step C."))]), [""; 0], "of another project");
        let there = |mr| QueueMr { host: Where::Other("github.com".into()), ..mr };
        assert_eq!(said(vec![hers.clone(), there(saying("Does step C."))]), [""; 0], "of another host");
        assert_eq!(
            said(vec![hers, QueueMr { source_branch: "feat/export-d".into(), ..saying("Does step C.") }]),
            [""; 0],
            "a fact places it"
        );
    }

    #[test]
    fn a_track_keeps_a_few_guesses_however_many_mrs_say_a_step() {
        let many = (1..=50).map(|number| QueueMr { number, source_branch: format!("bar-{number}"), ..part_of_the_plan() }).collect();
        assert_eq!(track(many, &Memory::default()).with_few_guesses().guesses.len(), MOST_GUESSES);
    }

    #[test]
    fn an_mr_that_joined_its_step_is_never_one_too_many() {
        let mut full = track(vec![part_of_the_plan()], &Memory::default());
        let last = Guess { joined: true, mr: mr(99, "lea", "last", "main"), ..full.guesses[0].clone() };
        full.guesses = std::iter::repeat_n(full.guesses[0].clone(), MOST_GUESSES).chain([last]).collect();
        assert_eq!(full.with_few_guesses().guesses[0].mr.number, 99);
    }

    #[test]
    fn a_guess_changes_no_stage_no_count_and_frees_nothing() {
        let mut merged = part_of_the_plan();
        merged.approved = true;
        let (with, without) = (track(vec![merged], &Memory::default()), track(vec![], &Memory::default()));
        let facts = |track: &Track| {
            let main: Vec<(String, Stage, usize)> =
                track.main_steps().map(|step| (step.id.to_string(), step.stage, step.mrs.len())).collect();
            (main, track.progress())
        };
        assert_eq!(facts(&with), facts(&without));
        let ids = |track: &Track| {
            let tracks = [track.clone()];
            let mine = waits_on_me(&tracks).len();
            (mine, can_start(&tracks).iter().map(|start| start.step.id.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(ids(&with), ids(&without));
    }

    #[test]
    fn an_accepted_guess_is_an_mr_of_its_step_and_counts_once_it_merges() {
        let open = track(vec![part_of_the_plan()], &accepted());
        let c = open.steps.iter().find(|step| step.id.to_string() == "C").unwrap();
        assert_eq!((c.stage, c.mrs.len(), open.guesses.len()), (Stage::InReview, 1, 0));
        assert_eq!(accepted().unlisted(&Sections::default()).to_ask, [part_of_the_plan().key()], "asked once it left the queue");
        let merged = accepted().with_found(vec![FoundMr { mr: part_of_the_plan(), state: MrState::Merged }]);
        assert_eq!(track(vec![], &merged).progress(), "2 of 4 merged");
    }

    /// The step C and the MRs of the track once `mr`, accepted then merged, got `choice`.
    fn once_merged(mr: QueueMr, choice: Option<Choice>) -> (Stage, Vec<(String, u64)>) {
        let before = track(vec![part_of_the_plan()], &accepted());
        let sections = Sections { open: vec![part_of_the_plan()], ..Sections::default() };
        let sighting = accepted().new_sighting(std::slice::from_ref(&before), &sections, Some(&plans()), today()).unwrap();
        let merged = accepted().with_sighting(&sighting).with_found(vec![FoundMr { mr, state: MrState::Merged }]);
        let now = track(vec![], &chosen(merged, &before, choice));
        let mrs = now.steps.iter().flat_map(|step| step.mrs.iter().map(|member| (step.id.to_string(), member.mr.number)));
        (now.steps.iter().find(|step| step.id.to_string() == "C").unwrap().stage, mrs.collect())
    }

    #[test]
    fn a_merged_mr_a_link_puts_in_its_step_stays_there_once_the_choice_is_taken_back() {
        let linked = QueueMr { description: format!("Plan: {PATH}#C"), ..part_of_the_plan() };
        assert_eq!(once_merged(linked, None), (Stage::Merged, vec![("C".into(), 42)]));
    }

    #[test]
    fn a_merged_mr_that_names_the_plan_stays_beside_once_refused() {
        assert_eq!(once_merged(part_of_the_plan(), Some(Choice::Refused)), (Stage::CanStart, vec![("!42".into(), 42)]));
    }

    #[test]
    fn a_refused_mr_is_no_guess_any_more_until_it_is_taken_back() {
        let before = track(vec![part_of_the_plan()], &Memory::default());
        let refused = chosen(Memory::default(), &before, Some(Choice::Refused));
        assert_eq!(track(vec![part_of_the_plan()], &refused).guesses, []);
        let back = chosen(refused, &before, None);
        assert_eq!(track(vec![part_of_the_plan()], &back).guesses, before.guesses);
    }

    #[test]
    fn an_mr_that_names_another_plan_is_a_guess_there_once_the_plan_that_refused_it_is_deleted() {
        let refused =
            Edit::of_mr(&track(vec![part_of_the_plan()], &Memory::default()), part_of_the_plan().key(), Some(Choice::Refused), today());
        let other = Plan::parse("docs/plans/other.md", "## Steps\n- [ ] **A. Job.**\n- [ ] **C. Bar.**\n").unwrap();
        let other = Plans { project: "acme/widgets".into(), plans: vec![other.of_mine()] };
        let open = vec![saying("Part of docs/plans/other.md.\nIt does step C.")];
        let tracks = fixture::tracks(&Sections { open, ..Sections::default() }, Some(&other), &Memory::default().with_edit(&refused));
        assert_eq!(tracks.iter().map(|track| track.guesses.len()).sum::<usize>(), 1);
    }

    #[test]
    fn an_mr_put_in_a_step_the_plan_dropped_stays_beside() {
        let before = track(vec![part_of_the_plan()], &Memory::default());
        let memory = chosen(Memory::default(), &before, Some(Choice::Added(StepId("Z".into()))));
        let now = track(vec![part_of_the_plan()], &memory);
        let step = now.steps.iter().find(|step| step.has_mr(&part_of_the_plan().key())).unwrap();
        assert_eq!(step.role, Role::Beside);
    }

    #[test]
    fn what_the_reader_chose_outlives_a_sighting() {
        let sections = Sections { open: vec![part_of_the_plan()], ..Sections::default() };
        let seen = |memory: &Memory| -> Option<Sighting> {
            let tracks = fixture::tracks(&sections, Some(&plans()), memory);
            memory.new_sighting(&tracks, &sections, Some(&plans()), today())
        };
        let memory = accepted();
        let after = seen(&memory).iter().fold(memory, Memory::with_sighting);
        let step = track(vec![part_of_the_plan()], &after).steps.into_iter().find(|step| step.id.to_string() == "C").unwrap();
        assert_eq!(step.mrs.len(), 1);
    }

    #[test]
    fn a_link_to_another_step_gives_way_to_the_reader() {
        let linked = QueueMr { description: format!("Plan: {PATH}#D"), ..part_of_the_plan() };
        let step = track(vec![linked.clone()], &accepted()).steps.into_iter().find(|step| step.has_mr(&linked.key())).unwrap();
        assert_eq!((step.id.to_string(), step.mrs[0].matched_by), ("C".to_owned(), MatchedBy::Reader));
    }

    #[test]
    fn an_author_who_works_on_two_plans_or_a_step_with_no_letter_needs_the_plan_named() {
        let read = |path: &str, steps: &str| Plan::parse(path, &format!("## Steps\n{steps}")).unwrap();
        let guesses = |plans: Vec<Plan>, mrs: Vec<QueueMr>| {
            let plans = Plans { project: "acme/widgets".into(), plans };
            let tracks = fixture::tracks(&Sections { open: mrs, ..Sections::default() }, Some(&plans), &Memory::default());
            tracks.iter().map(|track| track.guesses.len()).sum::<usize>()
        };
        let lettered = "- [ ] **A. Job.**\n- [ ] **B. Rows.**\n";
        let on =
            |path: &str, number| QueueMr { description: format!("Plan: {path}#A"), ..mr(number, "lea", &format!("w{number}"), "main") };
        let one = || read("docs/plans/one.md", lettered);
        assert_eq!(guesses(vec![one()], vec![on("docs/plans/one.md", 1), saying("Does step B")]), 1);
        let two = vec![on("docs/plans/one.md", 1), on("docs/plans/two.md", 2), saying("Does step B")];
        assert_eq!(guesses(vec![one(), read("docs/plans/two.md", lettered)], two), 0);
        let numbered = read("docs/plans/one.md", "- [ ] Job\n- [ ] Rows\n");
        assert_eq!(guesses(vec![numbered], vec![on("docs/plans/one.md", 1), saying("Does step 2")]), 0);
        assert_eq!(guesses(vec![one()], vec![on("docs/plans/one.md", 1), saying("For docs/other.md. Does step B")]), 0, "another file");
        let above = QueueMr { target_branch: "bar".into(), ..mr(50, "lea", "top", "main") };
        assert_eq!(guesses(vec![one()], vec![on("docs/plans/one.md", 1), saying("Does step B"), above]), 0, "in a stack");
    }

    #[test]
    fn a_link_to_the_same_step_makes_an_accepted_mr_one_of_facts() {
        let linked = QueueMr { description: format!("Plan: {PATH}#C"), ..part_of_the_plan() };
        let c = track(vec![linked], &accepted()).steps.into_iter().find(|step| step.id.to_string() == "C").unwrap();
        assert_eq!(c.mrs[0].matched_by, MatchedBy::Description);
    }

    #[test]
    fn a_plan_whose_only_mr_was_refused_stays_a_track_to_take_it_back() {
        let mut plans = plans();
        plans.plans[0] = plans.plans[0].clone().with_my_part(MyPart::default());
        let alone = QueueMr { source_branch: "bar".into(), ..part_of_the_plan() };
        let before = track(vec![alone], &Memory::default());
        let refused = chosen(Memory::default(), &before, Some(Choice::Refused));
        assert_eq!(fixture::tracks(&Sections::default(), Some(&plans), &refused).len(), 1);
        assert_eq!(fixture::tracks(&Sections::default(), Some(&plans), &Memory::default()).len(), 0);
    }

    #[test]
    fn guesses_on_a_merged_step_leave_room_for_the_others() {
        let doing = |step: &str, number| QueueMr {
            description: format!("Part of {PATH}.\n\nDoes step {step}."),
            ..mr(number, "lea", &format!("work-{number}"), "main")
        };
        let merged = QueueMr { description: format!("Plan: {PATH}#B"), ..mr(1, "lea", "rows", "main") };
        let record = serde_json::json!([{"id": format!("acme/widgets:{PATH}"), "members": [{"mr": merged.key()}]}]);
        let memory = Memory::new(serde_json::from_value(record).unwrap(), vec![FoundMr { mr: merged, state: MrState::Merged }]);
        let many = (2..20).map(|number| doing("B", number)).chain([doing("C", 20)]).collect();
        assert_eq!(track(many, &memory).guesses.iter().map(|guess| guess.mr.number).collect::<Vec<_>>(), [20]);
    }
}

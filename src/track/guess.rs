//! MRs that probably do a step of a plan. No fact says so, so nothing of a track rests on one.
use super::prose::step_said;
use super::{Plans, StepId};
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
    pub(crate) said: String,
}

impl Guess {
    /// Why revu thinks so.
    pub(crate) fn why(&self) -> String {
        format!("its description says \"{}\"", self.said)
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
pub(super) fn guesses(plans: &Plans, unplaced: &[Unplaced<'_>], authors: &Authors<'_>) -> Vec<Vec<Guess>> {
    let mut found: Vec<Vec<Guess>> = vec![vec![]; plans.plans.len()];
    for Unplaced { mr, named_plan } in unplaced {
        let by_author = || authors.only_plan_of(mr).filter(|_| !mr.description.contains(".md"));
        let Some(place) = named_plan.or_else(by_author) else { continue };
        let plan = &plans.plans[place];
        let Some(said) = step_said(plan, &mr.description) else { continue };
        let step = &plan.steps[said.place];
        if !step.notes.is_ticked && (named_plan.is_some() || !step.id.is_number()) {
            found[place].push(Guess { mr: (*mr).clone(), step: step.id.clone(), said: said.words });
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
    use super::super::fixture::{self, mr};
    use super::super::{Memory, Plan, Stage, Track, can_start, waits_on_me};
    use super::*;
    use crate::forge::{FoundMr, MrState, Sections, Where};

    const PATH: &str = "docs/plans/export-plan.md";

    /// A, merged; B and C that need it; D that needs both.
    fn plans() -> Plans {
        let steps = "- [x] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Bar.** Needs A.\n- [ ] **D. Link.** Needs B, C.\n";
        let plan = Plan::parse(PATH, &format!("# Export\n\n## Steps\n\n{steps}")).unwrap();
        Plans { project: "acme/widgets".into(), plans: vec![plan.with_my_change(true)] }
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
        track.guesses.first().map(|guess| format!("{}: {}", guess.step, guess.said))
    }

    fn part_of_the_plan() -> QueueMr {
        saying(&format!("Part of {PATH}.\nIt does step C."))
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
        assert_eq!(track(many, &Memory::default()).guesses.len(), MOST_GUESSES);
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

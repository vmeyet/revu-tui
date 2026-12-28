//! The boxes inside the steps of a plan, their parts, and how far those went. Every pass is one loop over the parts, never a
//! recursion: a plan is anybody's text.
use super::{Blocker, Plan, PlanStep};
use crate::track::StepId;
use serde::Serialize;
use std::collections::HashSet;

/// A box inside a step, at any depth.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::track) struct Part {
    pub(super) is_ticked: bool,
    /// The box it is inside of, by its place among the parts of the step: always an earlier one.
    pub(super) within: Option<usize>,
    pub(super) needs: Needs,
    pub(super) blocker: Option<Blocker>,
}

/// What a step or a part of one needs, by places in the plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Needs {
    pub(super) steps: Vec<usize>,
    pub(super) parts: Vec<PartPlace>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::track) struct PartPlace {
    pub(in crate::track) step: usize,
    pub(in crate::track) part: usize,
}

/// The parts of a plan that have MRs of their own.
#[derive(Default)]
pub(in crate::track) struct PartWork {
    /// All that merged are on `main`.
    pub(in crate::track) merged: HashSet<PartPlace>,
    /// An MR is still open, whatever else merged.
    pub(in crate::track) open: HashSet<PartPlace>,
}

/// How many of the boxes right inside a step are done; each speaks for the ones inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PartCount {
    pub(crate) done: usize,
    pub(crate) of: usize,
}

impl PartCount {
    pub(in crate::track) fn is_all(self) -> bool {
        self.done == self.of
    }

    /// `1 of 2 parts done`, while some are done and some are left.
    pub(in crate::track) fn words(self) -> Option<String> {
        (self.done > 0 && !self.is_all()).then(|| format!("{} of {} parts done", self.done, self.of))
    }
}

/// What a step waits for to go on with its next part.
#[derive(Default)]
pub(in crate::track) struct NextPart {
    pub(in crate::track) needs: Vec<StepId>,
    pub(in crate::track) blocker: Option<Blocker>,
}

/// Which parts of each step of a plan are done.
pub(in crate::track) struct PartsDone<'p> {
    steps: &'p [PlanStep],
    done: Vec<Vec<bool>>,
}

impl<'p> PartsDone<'p> {
    pub(in crate::track) fn new(plan: &'p Plan, work: &PartWork) -> Self {
        let done = plan.steps.iter().enumerate().map(|(at, step)| which_are_done(at, &step.parts, work));
        Self { steps: &plan.steps, done: done.collect() }
    }

    /// `None` for a step with no parts.
    pub(in crate::track) fn count_of(&self, step: usize) -> Option<PartCount> {
        let outer = self.steps[step].parts.iter().zip(&self.done[step]).filter(|(part, _)| part.within.is_none());
        let count = outer.fold(PartCount { done: 0, of: 0 }, |count, (_, &is_done)| PartCount {
            done: count.done + usize::from(is_done),
            of: count.of + 1,
        });
        (count.of > 0).then_some(count)
    }

    /// The steps the one at `step` says it needs, a part of one as its step until it is done.
    pub(in crate::track) fn needs_of(&self, step: usize) -> Vec<StepId> {
        let listed = &self.steps[step];
        once_each(listed.needs.iter().cloned().chain(self.holding(step, &listed.needed_parts)))
    }

    /// `needs_of`, then what the next part of it waits for.
    pub(in crate::track) fn all_needs_of(&self, step: usize, next: &NextPart) -> Vec<StepId> {
        once_each(self.needs_of(step).into_iter().chain(next.needs.iter().cloned()))
    }

    /// The first open part of `step` that waits for no other part of it; nothing to wait for when all are done.
    pub(in crate::track) fn next_part_of(&self, step: usize) -> NextPart {
        let (parts, done) = (&self.steps[step].parts, &self.done[step]);
        let has_inside: HashSet<usize> = parts.iter().filter_map(|part| part.within).collect();
        let is_ready = |&at: &usize| {
            let mut needed = with_outer(parts, at).flat_map(|part| &part.needs.parts);
            needed.all(|need| need.step != step || done[need.part])
        };
        let mut innermost = (0..parts.len()).filter(|at| !done[*at] && !has_inside.contains(at));
        let Some(next) = innermost.clone().find(is_ready).or_else(|| innermost.next()) else { return NextPart::default() };
        let needs = with_outer(parts, next).flat_map(|part| {
            let steps = part.needs.steps.iter().filter(|&&need| need != step).map(|&need| self.steps[need].id.clone());
            steps.chain(self.holding(step, &part.needs.parts))
        });
        NextPart { needs: once_each(needs), blocker: with_outer(parts, next).find_map(|part| part.blocker.clone()) }
    }

    /// The steps, `step` left out, of those of `parts` that are not done.
    fn holding(&self, step: usize, parts: &[PartPlace]) -> impl Iterator<Item = StepId> {
        parts.iter().filter(move |need| need.step != step && !self.done[need.step][need.part]).map(|need| self.steps[need.step].id.clone())
    }
}

/// The part at `at`, then the ones it is inside of.
fn with_outer(parts: &[Part], at: usize) -> impl Iterator<Item = &Part> {
    std::iter::successors(Some(&parts[at]), |part| part.within.map(|outer| &parts[outer]))
}

/// Which `parts` of the step at `step` are done: ticked, with an MR merged, with all inside done, or inside one that is. A part with an
/// MR still open, on it or on one inside it, is not.
fn which_are_done(step: usize, parts: &[Part], work: &PartWork) -> Vec<bool> {
    let mut done = vec![false; parts.len()];
    let mut has_open_mr = vec![false; parts.len()];
    let mut is_all_inside_done: Vec<Option<bool>> = vec![None; parts.len()];
    for (at, part) in parts.iter().enumerate().rev() {
        let place = PartPlace { step, part: at };
        has_open_mr[at] |= work.open.contains(&place);
        let is_finished = part.is_ticked || work.merged.contains(&place) || is_all_inside_done[at] == Some(true);
        done[at] = is_finished && !has_open_mr[at];
        if let Some(outer) = part.within {
            has_open_mr[outer] |= has_open_mr[at];
            is_all_inside_done[outer] = Some(done[at] && is_all_inside_done[outer] != Some(false));
        }
    }
    for (at, part) in parts.iter().enumerate() {
        done[at] |= part.within.is_some_and(|outer| done[outer]);
    }
    done
}

fn once_each(ids: impl Iterator<Item = StepId>) -> Vec<StepId> {
    let mut seen = HashSet::new();
    ids.filter(|id| seen.insert(id.clone())).collect()
}

#[cfg(test)]
mod tests {
    use crate::forge::{MergeVerdict, QueueMr, Sections};
    use crate::track::fixture::{self, mr, plan_track};
    use crate::track::{Drift, Memory, Plan, Plans, Stage, Step, Track, can_start};
    use Stage::{Blocked, CanStart, InReview, Merged, Waits};

    /// L has a part done and one that needs K; every box inside K is ticked, some two levels down.
    const MAIL: &str = "# Mail digest\n\n## Steps\n
- [x] **J. Queue.**
- [ ] **K. Collect the news.** Needs J.
  - [x] **K1. `feat(mail): read the news`.**
  - [ ] **K2. Sort them.** Needs K1.
    - [x] **K2a. By day.**
    - [x] **K2b. By team.** Needs K2a.
  - [x] K3 the cache
- [ ] **L. Checks.** In two parts.
  - [x] **L1. Send to nobody.**
  - [ ] **L2. Send to one.** Needs K.
- [ ] **M. Send it.** Needs J and L1.
- [ ] **N. Send it to all.** Needs K3 and M.
- [ ] **O. Tell support.** Needs L2.
";

    fn step<'a>(track: &'a Track, id: &str) -> &'a Step {
        track.steps.iter().find(|step| step.id.0 == id).unwrap()
    }

    fn stage(track: &Track, id: &str) -> Stage {
        step(track, id).stage
    }

    fn needs(track: &Track, id: &str) -> Vec<String> {
        step(track, id).needs.iter().map(ToString::to_string).collect()
    }

    /// The track of the plan with these `steps`.
    fn track(steps: &str) -> Track {
        plan_track(&format!("## Steps\n{steps}"))
    }

    fn with_mrs(steps: &str, mine: Vec<QueueMr>) -> Track {
        let plan = Plan::parse("docs/plans/x.md", &format!("## Steps\n{steps}")).unwrap();
        let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
        fixture::tracks(&Sections { mine, ..Sections::default() }, Some(&plans), &Memory::default()).remove(0)
    }

    fn doing(part: &str) -> QueueMr {
        QueueMr { description: format!("Plan: docs/plans/x.md#{part}"), ..mr(42, "nina", "x", "main") }
    }

    #[test]
    fn a_need_that_names_a_part_is_met_once_that_part_is_done() {
        let track = plan_track(MAIL);
        assert_eq!((stage(&track, "M"), needs(&track, "M")), (CanStart, vec!["J".to_owned()]));
        assert_eq!((stage(&track, "N"), needs(&track, "N")), (Waits, vec!["M".to_owned()]));
        assert_eq!((stage(&track, "O"), needs(&track, "O")), (Waits, vec!["L".to_owned()]), "for the step the part is in");
        let problems = &track.plan.as_ref().unwrap().problems;
        assert_eq!(problems, &[], "a part is a part of the plan");
    }

    #[test]
    fn a_step_whose_parts_are_all_done_is_merged_and_its_own_box_is_to_check() {
        let track = plan_track(MAIL);
        assert_eq!((stage(&track, "K"), step(&track, "K").drift), (Merged, Some(Drift::PartsDoneNotTicked)));
        let to_check: Vec<_> = track.to_check().map(|check| check.what).collect();
        assert_eq!(to_check, ["all its parts are done, its own box is not ticked"]);
        assert_eq!(track.reason(step(&track, "K")), "all its parts are done");
        assert_eq!(track.progress(), "2 of 6 merged", "parts never count");
    }

    #[test]
    fn a_step_goes_on_once_what_its_next_part_needs_is_merged() {
        let track = plan_track(MAIL);
        assert_eq!((stage(&track, "L"), needs(&track, "L")), (CanStart, vec!["K".to_owned()]));
        assert_eq!(track.reason(step(&track, "L")), "1 of 2 parts done · nobody started the next one");
        let track = plan_track(&MAIL.replace("[x] **K2a", "[ ] **K2a"));
        assert_eq!((stage(&track, "K"), stage(&track, "L")), (CanStart, Waits));
        assert_eq!(track.reason(step(&track, "L")), "1 of 2 parts done · it needs K");
    }

    #[test]
    fn the_next_part_is_the_first_one_that_waits_for_no_other_part() {
        let track = track("- [ ] **A. a.**\n- [ ] **B. b.**\n  - [ ] B1. x. Needs B2.\n  - [ ] B2. y. Needs A.\n");
        assert_eq!((stage(&track, "B"), needs(&track, "B")), (Waits, vec!["A".to_owned()]));
    }

    #[test]
    fn a_part_blocked_or_with_a_need_nothing_fits_blocks_its_step_only_when_it_is_next() {
        let of =
            |a1: &str, says: &str| track(&format!("- [ ] **A. a.**\n  - [{a1}] A1. x. {says}\n  - [ ] A2. y.\n- [ ] **B. b.** Needs A.\n"));
        for (says, why) in [("Blocked by the quota.", "the quota"), ("Needs Z9.", "Z9, which is no step of the plan")] {
            assert_eq!((stage(&of(" ", says), "A"), step(&of(" ", says), "A").blocked_by().as_deref()), (Blocked, Some(why)));
            assert_eq!(stage(&of("x", says), "A"), CanStart, "done, so it holds nothing");
        }
    }

    #[test]
    fn a_need_under_the_title_of_a_part_is_its_own_too() {
        for part in ["**B1.** Needs A.", "B1 the rows\n    Needs A.", "B1 the rows\n    - Needs A", "**B1. x.**\n\n    Needs:\n    - A"] {
            let track = track(&format!("- [ ] **A. a.**\n- [ ] **B. b.**\n  - [ ] {part}\n"));
            assert_eq!((stage(&track, "B"), needs(&track, "B")), (Waits, vec!["A".to_owned()]), "{part}");
        }
    }

    #[test]
    fn boxes_with_no_id_are_notes_until_one_beside_them_has_one() {
        let notes = track("- [ ] **A. a.**\n  - [x] A test.\n  - [x] 1. Another.\n");
        assert_eq!((stage(&notes, "A"), step(&notes, "A").parts), (CanStart, None));
        let mixed = track("- [ ] **A. a.**\n  - [x] A1. x.\n  - [ ] A test.\n  - [~] A2. dropped\n");
        assert_eq!(step(&mixed, "A").parts_words().as_deref(), Some("1 of 3 parts done"), "an open one always counts");
    }

    #[test]
    fn a_step_goes_before_a_part_of_the_same_name() {
        let track = track("- [ ] **A. a.**\n  - [x] **B. x.**\n- [ ] **B. b.**\n- [ ] **C. c.** Needs B.\n");
        assert_eq!((stage(&track, "C"), needs(&track, "C")), (Waits, vec!["B".to_owned()]));
    }

    #[test]
    fn a_box_that_names_a_step_or_a_decision_is_no_part() {
        let steps =
            "- [ ] **A. a.**\n- [ ] **B. b.**\n- [ ] **C. c.**\n  - [x] A. the table\n  - [x] D1 the format\n- [ ] **D. d.** Needs C.\n";
        let track = track(&format!("{steps}\n## Decisions\n- **D1. CSV only.** Why.\n"));
        assert_eq!((stage(&track, "C"), step(&track, "C").parts, stage(&track, "D")), (CanStart, None, Waits));
    }

    /// D has a part of the same id as a decision, C a note on that decision, and E needs the part.
    fn with_a_decision_named_as_a_part(d1: &str) -> String {
        let steps = format!("- [ ] **C. c.**\n  - [x] D1 the format\n- [ ] **D. d.**\n  - [{d1}] D1. x.\n  - [ ] D2. y.\n");
        format!("{steps}- [ ] **E. e.** Needs D1.\n\n## Decisions\n- **D1. CSV only.** Why.\n")
    }

    #[test]
    fn a_part_of_its_own_step_keeps_its_id_when_a_decision_has_it_too() {
        let done = track(&with_a_decision_named_as_a_part("x"));
        assert_eq!((stage(&done, "E"), step(&done, "D").parts_words().as_deref()), (CanStart, Some("1 of 2 parts done")));
        assert_eq!((stage(&done, "C"), step(&done, "C").parts), (CanStart, None), "in another step it is a note");
        let left = track(&with_a_decision_named_as_a_part(" "));
        assert_eq!((stage(&left, "E"), needs(&left, "E")), (Waits, vec!["D".to_owned()]));
    }

    #[test]
    fn an_open_mr_on_a_part_named_as_a_decision_is_on_its_step() {
        let track = with_mrs(&with_a_decision_named_as_a_part("x"), vec![doing("D1")]);
        assert_eq!((stage(&track, "D"), stage(&track, "E")), (InReview, Waits));
    }

    #[test]
    fn two_capitals_label_a_note_and_name_no_part() {
        let track = track("- [ ] **A. a.**\n  - [x] QA: open the page.\n  - [x] CI: green.\n- [ ] **B. b.** Needs A.\n");
        assert_eq!((stage(&track, "A"), step(&track, "A").parts, stage(&track, "B")), (CanStart, None, Waits));
    }

    #[test]
    fn a_part_needs_the_one_of_its_own_step_when_two_steps_have_that_name() {
        let first = "- [ ] **A. a.**\n  - [ ] T1. x.\n";
        let track = track(&format!("{first}- [ ] **B. b.**\n  - [x] T1. y.\n  - [ ] T2. z. Needs T1.\n- [ ] **C. c.** Needs T1.\n"));
        assert_eq!((stage(&track, "B"), stage(&track, "C"), needs(&track, "C")), (CanStart, Waits, vec!["A".to_owned()]));
    }

    #[test]
    fn what_stands_under_a_note_is_about_its_step() {
        let of =
            |under: &str| track(&format!("- [ ] **A. a.**\n- [ ] **B. b.**\n  - [ ] Write it.\n    {under}\n- [ ] **C. c.** Needs A.\n"));
        for (under, expected) in [("Needs A.", Waits), ("- Needs A.", Waits), ("Blocked by the quota.", Blocked)] {
            assert_eq!(stage(&of(under), "B"), expected, "{under}");
        }
        let done_when = of("Done when: it reads.").steps.remove(1).notes.unwrap().done_when;
        assert_eq!(done_when.as_deref(), Some("it reads"));
    }

    #[test]
    fn an_open_mr_on_a_part_keeps_its_step_in_review() {
        let steps = "- [ ] **A. a.**\n  - [x] A1. x.\n  - [ ] Q2. y.\n- [ ] **B. b.** Needs Q2.\n";
        let track = with_mrs(steps, vec![QueueMr { merge_verdict: MergeVerdict::NotAllowed, ..doing("Q2") }]);
        assert_eq!((stage(&track, "A"), stage(&track, "B")), (InReview, Waits), "whatever its id starts with");
        assert_eq!(step(&track, "A").parts_words(), None);
        assert_eq!(can_start(&[track]), []);
    }

    #[test]
    fn a_ticked_part_with_an_open_mr_is_not_done() {
        for part in ["K1", "K1a"] {
            let steps = "- [ ] **K. a.**\n  - [x] K1. x.\n    - [x] K1a. y.\n  - [ ] K2. z.\n- [ ] **M. b.** Needs K1.\n";
            assert_eq!(stage(&with_mrs(steps, vec![doing(part)]), "M"), Waits, "{part}");
        }
    }

    #[test]
    fn steps_and_parts_that_wait_on_each_other_still_end() {
        let track = track("- [ ] **A. a.** Needs B1.\n  - [ ] A1. x. Needs A.\n- [ ] **B. b.**\n  - [ ] B1. y. Needs A1, B1.\n");
        assert_eq!(track.steps.len(), 2);
    }

    #[test]
    fn a_plan_as_long_as_revu_reads_is_read_at_once() {
        let deep: String = (0..600).map(|depth| format!("{}- [ ] A{depth}. x. Needs B{depth}.\n", " ".repeat(depth + 1))).collect();
        let wide: String = (0..4_000).map(|at| format!("  - [ ] B{at}. x. !1 Needs A1.\n")).collect();
        let track = with_mrs(&format!("- [ ] **A. a.**\n{deep}- [ ] **B. b.**\n{wide}"), vec![mr(1, "nina", "x", "main")]);
        assert_eq!(step(&track, "B").parts.unwrap().of, 4_000);
    }
}

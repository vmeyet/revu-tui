//! A plan file read as a track: `## Goal`, `## Prerequisites`, `## Steps` and `## Follow-ups`.
//! Reading never fails: a line revu cannot use becomes a `Problem`, and the rest still shows.
mod lines;
mod step;

use super::{Role, StepId};
use lines::Line;
use serde::Serialize;
use std::collections::HashSet;
use step::{ItemKind, WrittenStep};

/// A list longer than this is cut: no reader follows it, and the file is not revu's own.
const MOST_STEPS: usize = 200;
const MOST_PROBLEMS: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(super) name: String,
    pub(super) notes: PlanNotes,
    pub(super) steps: Vec<PlanStep>,
    /// I changed its file lately, so it is a track of mine.
    pub(super) changed_by_me_lately: bool,
}

/// What a plan says beside its steps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PlanNotes {
    /// `docs/plans/export.md`.
    pub(crate) path: String,
    pub(crate) goal: String,
    /// What revu could not use.
    pub(crate) problems: Vec<Problem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Problem {
    /// From 1.
    pub(crate) line: usize,
    pub(crate) what: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PlanStep {
    pub(super) id: StepId,
    pub(super) name: String,
    pub(super) role: Role,
    pub(super) notes: StepNotes,
}

/// What a plan writes about one step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct StepNotes {
    pub(crate) is_ticked: bool,
    pub(crate) text: String,
}

/// A step under the id the others name it by.
struct LetteredStep {
    role: Role,
    id: String,
    head: WrittenStep,
}

impl Plan {
    /// `None` when `text` has no box under `## Steps`: a document, not a track.
    pub(crate) fn parse(path: &str, text: &str) -> Option<Self> {
        let lines = lines::numbered(text);
        let sections: Vec<&[Line<'_>]> = lines::sections(&lines).collect();
        let read = |wanted: &str| -> Vec<Line<'_>> {
            let is_wanted = |line: &Line<'_>| line.heading("## ").is_some_and(|heading| heading.eq_ignore_ascii_case(wanted));
            sections
                .iter()
                .filter(|section| section.first().is_some_and(is_wanted))
                .flat_map(|section| section[1..].iter().copied())
                .collect()
        };
        let mut problems = vec![];
        let steps = steps_in(&read("Steps"), Role::Main, &mut problems);
        if steps.is_empty() {
            return None;
        }
        let before = steps_in(&read("Prerequisites"), Role::Before, &mut problems);
        let after = steps_in(&read("Follow-ups"), Role::After, &mut problems);
        let steps = unique([before, steps, after].into_iter().flatten(), &mut problems);
        problems.sort_by_key(|problem| problem.line);
        problems.truncate(MOST_PROBLEMS);
        let title = lines.iter().find_map(|line| line.heading("# ")).filter(|title| !title.is_empty());
        let notes = PlanNotes { path: path.to_owned(), goal: lines::blocks(&read("Goal")).join("\n"), problems };
        let name = title.map_or_else(|| slug_of(path).to_owned(), |title| title.replace('`', ""));
        Some(Self { name, notes, steps, changed_by_me_lately: false })
    }

    pub(crate) fn with_my_change(self, changed_by_me_lately: bool) -> Self {
        Self { changed_by_me_lately, ..self }
    }

    /// Follow-ups do not count: a track is done without them.
    pub(super) fn has_work_left(&self) -> bool {
        self.steps.iter().any(|step| step.role != Role::After && !step.notes.is_ticked)
    }
}

fn slug_of(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(slug, _)| slug)
}

/// The boxes of a section, each with an id: its own letter, else its place in the list.
fn steps_in(section: &[Line<'_>], role: Role, problems: &mut Vec<Problem>) -> Vec<LetteredStep> {
    let items: Vec<(usize, ItemKind)> = lines::items(section).iter().map(|item| (item.line, WrittenStep::read(item))).collect();
    let letters = items.iter().filter_map(|(_, kind)| if let ItemKind::Step(head) = kind { head.id.clone() } else { None });
    let mut taken: HashSet<String> = letters.collect();
    let (mut steps, mut without_box) = (vec![], vec![]);
    for (line, kind) in items {
        let mut left_out = |what: &str| problems.push(Problem { line, what: what.to_owned() });
        match kind {
            _ if steps.len() == MOST_STEPS => {
                left_out(&format!("only the first {MOST_STEPS} steps are read"));
                break;
            }
            ItemKind::Step(head) => {
                let id = head.id.clone().unwrap_or_else(|| free_id(role, steps.len() + 1, &mut taken));
                steps.push(LetteredStep { role, id, head });
            }
            ItemKind::LeftOut(why) => left_out(&format!("{why}: the step is left out")),
            ItemKind::NoBox => without_box.push(line),
        }
    }
    if let (Role::Main, Some(&line)) = (role, without_box.first()) {
        problems.push(Problem { line, what: format!("{} list items with no box are no steps", without_box.len()) });
    }
    steps
}

/// The id of a step with no letter: its `place`, or the next one no other step has `taken`.
fn free_id(role: Role, place: usize, taken: &mut HashSet<String>) -> String {
    let start = match role {
        Role::Before => "p",
        Role::After => "+",
        Role::Main => "",
    };
    let last = place + taken.len();
    let id = (place..=last).map(|place| format!("{start}{place}")).find(|id| !taken.contains(id)).unwrap_or_default();
    taken.insert(id.clone());
    id
}

/// The steps as the track holds them, the first of each id only.
fn unique(listed: impl Iterator<Item = LetteredStep>, problems: &mut Vec<Problem>) -> Vec<PlanStep> {
    let mut seen = HashSet::new();
    let mut steps = vec![];
    for LetteredStep { role, id, head } in listed {
        if !seen.insert(id.clone()) {
            problems.push(Problem { line: head.line, what: format!("another step is named {id}: this one is left out") });
            continue;
        }
        steps.push(PlanStep { id: StepId(id), name: head.name, role, notes: StepNotes { is_ticked: head.is_ticked, text: head.text } });
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPORT: &str = include_str!("../fixtures/bulk-export-plan.md");

    fn export() -> Plan {
        Plan::parse("docs/plans/bulk-export-plan.md", EXPORT).unwrap()
    }

    fn plan(steps: &str) -> Plan {
        Plan::parse("docs/plans/x.md", &format!("# X\n\n## Steps\n\n{steps}\n")).unwrap()
    }

    fn ids(plan: &Plan) -> Vec<String> {
        plan.steps.iter().map(|step| step.id.to_string()).collect()
    }

    fn problems(plan: &Plan) -> Vec<String> {
        plan.notes.problems.iter().map(|problem| format!("{}: {}", problem.line, problem.what)).collect()
    }

    #[test]
    fn a_plan_gives_its_name_and_its_goal() {
        let plan = export();
        assert_eq!(plan.name, "Bulk export");
        assert_eq!(plan.notes.goal, "Anyone can export a report of any size, with no timeout.");
    }

    #[test]
    fn a_step_has_its_id_its_name_and_its_text() {
        let plan = export();
        assert_eq!(ids(&plan), ["p1", "A", "B", "C", "D", "E", "F", "+1", "X"]);
        let roles = [0, 1, 7].map(|at| plan.steps[at].role);
        assert_eq!(roles, [Role::Before, Role::Main, Role::After]);
        assert_eq!((plan.steps[2].name.as_str(), plan.steps[3].name.as_str()), ("stream the rows", "Progress bar"));
        assert_eq!(
            plan.steps[3].notes.text.lines().next(),
            Some("saved once a second. Depends on A (the table). See [!77](https://gitlab.com/acme/widgets/-/merge_requests/77).")
        );
    }

    #[test]
    fn a_plan_with_many_faults_tells_the_first_ones() {
        assert_eq!(plan(&format!("- [ ] x\n{}", "- [~] y\n".repeat(999))).notes.problems.len(), MOST_PROBLEMS);
    }

    #[test]
    fn a_step_in_a_comment_is_no_step_and_one_space_before_the_list_changes_nothing() {
        let plan = plan(" - [ ] **A. One.**\n - [ ] **B. Two.**\n<!--\n- [ ] **C. X.**\n-->\n<!-- - [ ] **D. X.** -->");
        assert_eq!(ids(&plan), ["A", "B"]);
    }

    #[test]
    fn only_a_real_code_block_hides_the_steps_after_it() {
        let ids = |before: &str| plan(&format!("- [ ] **A. One.**\n{before}\n- [ ] **C. X.**")).steps.len();
        assert_eq!(ids("```revu tracks```"), 2, "code inside a line");
        assert_eq!(ids("```md\n```sh\n- [ ] **B. In code.**\n```"), 2, "a fence with a language closes nothing");
    }

    #[test]
    fn a_new_title_ends_the_steps() {
        assert_eq!(plan("- [ ] **A. One.**\n\n# Notes\n\n- [ ] **C. X.**").steps.len(), 1);
    }

    #[test]
    fn a_box_with_no_letter_takes_a_number_no_other_step_has() {
        let plan = plan("- [ ] **2. Foo.**\n- [ ] Bar\n- [ ] Baz\n- [ ] ");
        let ids: Vec<String> = plan.steps.iter().map(|step| step.id.to_string()).collect();
        assert_eq!(
            (ids, problems(&plan)),
            (["2", "3", "4"].map(str::to_owned).to_vec(), vec!["8: its box names no step: the step is left out".into()])
        );
    }

    #[test]
    fn an_id_is_read_with_a_colon_or_alone_in_bold() {
        let plan = plan("- [ ] **A: One.**\n- [ ] **B** Two");
        assert_eq!(ids(&plan), ["A", "B"]);
        assert_eq!((plan.steps[0].name.as_str(), plan.steps[1].name.as_str()), ("One", "Two"));
    }

    #[test]
    fn boxes_with_no_letter_are_numbered_by_their_place() {
        let plan = plan("- [ ] Ship the page. With a header.\n* [X] Tell support\n- [ ] **C.** ~~Dropped.~~ Later.");
        let named: Vec<(String, &str)> = plan.steps.iter().map(|step| (step.id.to_string(), step.name.as_str())).collect();
        assert_eq!(named, [("1".into(), "Ship the page"), ("2".into(), "Tell support"), ("C".into(), "~~Dropped.~~ Later")]);
        assert_eq!((plan.steps[0].notes.text.as_str(), plan.steps[1].notes.is_ticked), ("With a header.", true));
    }

    #[test]
    fn a_line_revu_cannot_use_is_a_problem_and_the_rest_still_reads() {
        let plan =
            plan("- [ ] **A. One.** Needs B.\n- [ ] **B. Two.** Needs A.\n- [~] **C. Gone.**\n- [ ] **B. Again.**\n- no box\n1. no box");
        assert_eq!(ids(&plan), ["A", "B"]);
        assert_eq!(
            problems(&plan),
            [
                "7: its box is neither [ ] nor [x]: the step is left out",
                "8: another step is named B: this one is left out",
                "9: 2 list items with no box are no steps",
            ]
        );
    }

    #[test]
    fn a_file_with_no_box_under_steps_is_no_track() {
        for text in ["", "# X\n\n## Goal\n\nWords.", "## Steps\n\n1. First\n", "```\n## Steps\n- [ ] A\n```", "## Tests\n- [ ] A"] {
            assert_eq!(Plan::parse("docs/plans/x.md", text), None, "{text}");
        }
    }

    #[test]
    fn a_list_with_no_end_is_cut() {
        let plan = plan(&"- [ ] again\n".repeat(MOST_STEPS + 50));
        assert_eq!(
            (plan.steps.len(), problems(&plan)),
            (MOST_STEPS, vec![format!("{}: only the first 200 steps are read", MOST_STEPS + 5)])
        );
    }

    proptest::proptest! {
        #[test]
        fn no_text_makes_reading_fail(text in "([-*] \\[[ x~]\\] |## Steps\n|\\*\\*|[AB]\\. |Needs |```|\\]\\(|\\[|\\||é|⟨| |\n)*") {
            let _plan = Plan::parse("x.md", &format!("## Steps\n- [ ] a\n{text}"));
        }
    }
}

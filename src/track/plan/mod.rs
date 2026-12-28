//! A plan file read as a track: `## Goal`, `## Steps`, `## Follow-ups`, `## Decisions` and `## Out of scope`.
//! Reading never fails: a line revu cannot use becomes a `Problem`, and the rest still shows.
mod lines;
mod step;

pub(super) use step::{LeadingIds, WrittenMr};

use super::order::{self, Need};
use super::{Role, StepId, hash_of};
use lines::{Block, Line};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use step::{ItemKind, StepDetails, UnresolvedStep, is_id};

/// A list longer than this is cut: no reader follows it, and the file is not revu's own.
const MOST_STEPS: usize = 200;
const MOST_DECISIONS: usize = 100;
const MOST_PROBLEMS: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(super) notes: PlanNotes,
    pub(super) steps: Vec<PlanStep>,
    /// The ids of its decisions, which name no step though they may read as a slice of one: `D1`.
    decisions: HashSet<String>,
    /// Some step says what it needs. When none does, only the place of the steps in the file says their order.
    pub(super) has_needs: bool,
    pub(super) signature: PlanSignature,
    pub(super) my_part: MyPart,
}

/// What I did in the file of a plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MyPart {
    /// I wrote its first version, wherever its file was then.
    pub(crate) wrote_first: bool,
    pub(crate) changed_lately: bool,
}

/// A hash of the title, the goal and the steps of a plan, ticked or not: what tells it from the others once its file moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct PlanSignature(String);

impl PlanSignature {
    fn new(notes: &PlanNotes, steps: &[PlanStep]) -> Self {
        let steps = steps.iter().flat_map(|step| [&step.id.0, &step.name]);
        Self(hash_of([&notes.name, &notes.goal].into_iter().chain(steps).map(String::as_str)))
    }
}

/// What a plan says beside its steps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PlanNotes {
    /// `docs/plans/export.md`, as an MR names it.
    pub(crate) path: String,
    /// The plan's own, whatever name the reader gives its track.
    pub(crate) name: String,
    pub(crate) goal: String,
    pub(crate) out_of_scope: Vec<String>,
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
    pub(super) needs: Vec<StepId>,
    /// The MRs its text writes.
    pub(super) mrs: Vec<WrittenMr>,
    /// The MRs written on a box inside it: each does a part of the step.
    pub(super) slice_mrs: Vec<WrittenMr>,
    pub(super) notes: StepNotes,
}

/// What a plan writes about one step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct StepNotes {
    pub(crate) is_ticked: bool,
    pub(crate) text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) done_when: Option<String>,
    /// Something no step holds, in the words of the plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) blocked_by: Option<String>,
    /// The decisions its text names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) decisions: Vec<Decision>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Decision {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) why: String,
}

/// A step under the id the others name it by.
struct LetteredStep {
    role: Role,
    id: String,
    head: UnresolvedStep,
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
        let decisions: Vec<Decision> = lines::blocks(&read("Decisions")).iter().filter_map(decision).take(MOST_DECISIONS).collect();
        let (steps, has_needs) = with_needs(&[before, steps, after].into_iter().flatten().collect::<Vec<_>>(), &decisions, &mut problems);
        let decisions = decisions.into_iter().map(|decision| decision.id).collect();
        problems.sort_by_key(|problem| problem.line);
        problems.truncate(MOST_PROBLEMS);
        let title = lines.iter().find_map(|line| line.heading("# ")).filter(|title| !title.is_empty());
        let notes = PlanNotes {
            path: path.to_owned(),
            name: title.map_or_else(|| slug_of(path).to_owned(), |title| title.replace('`', "")),
            goal: lines::blocks(&read("Goal")).into_iter().map(|block| block.text).collect::<Vec<_>>().join("\n"),
            out_of_scope: lines::blocks(&read("Out of scope"))
                .into_iter()
                .map(|block| block.text.trim_start_matches("- ").to_owned())
                .collect(),
            problems,
        };
        let signature = PlanSignature::new(&notes, &steps);
        Some(Self { notes, steps, decisions, signature, has_needs, my_part: MyPart::default() })
    }

    pub(crate) fn with_my_part(self, my_part: MyPart) -> Self {
        Self { my_part, ..self }
    }

    /// One I wrote and changed lately.
    #[cfg(test)]
    pub(crate) fn of_mine(self) -> Self {
        self.with_my_part(MyPart { wrote_first: true, changed_lately: true })
    }

    pub(crate) fn is_by_me(&self) -> bool {
        self.my_part.wrote_first
    }

    /// It is a track before any MR names it.
    pub(super) fn is_going_on_for_me(&self) -> bool {
        self.my_part.wrote_first && self.my_part.changed_lately && self.has_work_left()
    }

    pub(super) fn slugs(&self) -> impl Iterator<Item = &str> {
        self.notes.slugs()
    }

    /// The step `id` names: itself, else the one it is a slice of, `B` for `B6b-1`.
    pub(super) fn step_named(&self, id: &str) -> Option<usize> {
        let is_decision = self.decisions.contains(id);
        let names = |step: &PlanStep| step.id.0 == id || (!is_decision && step::is_slice(id, &step.id.0));
        let named = (0..self.steps.len()).filter(|&at| names(&self.steps[at])).max_by_key(|&at| self.steps[at].id.0.len());
        named.or_else(|| self.steps.iter().position(|step| step.id.0.eq_ignore_ascii_case(id)))
    }

    /// Whether `id` names a part of a step rather than the step: `A1` where the plan lists `A`.
    pub(super) fn is_slice(&self, id: &str) -> bool {
        self.step_named(id).is_some_and(|at| !self.steps[at].id.0.eq_ignore_ascii_case(id))
    }

    pub(super) fn has_step(&self, id: &str) -> bool {
        self.steps.iter().any(|step| step.id.0 == id)
    }

    /// Follow-ups do not count: a track is done without them.
    pub(super) fn has_work_left(&self) -> bool {
        self.steps.iter().any(|step| step.role != Role::After && !step.notes.is_ticked)
    }
}

/// The lines of `text` that say something of its MR: a comment, such as the example of an MR template, and a block of code
/// are left out.
pub(super) fn seen_lines(text: &str) -> impl Iterator<Item = &str> {
    lines::numbered(text).into_iter().filter(|line| !line.is_code).map(|line| line.text)
}

impl PlanNotes {
    /// `export` in `docs/plans/export.md` and in `docs/plans/export-plan.md`: what the branch of a step starts with.
    pub(super) fn slugs(&self) -> impl Iterator<Item = &str> {
        let slug = slug_of(&self.path);
        std::iter::once(slug).chain(slug.strip_suffix("-plan"))
    }
}

fn slug_of(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(slug, _)| slug)
}

/// The boxes of a section, each with an id: its own letter, else its place in the list.
fn steps_in(section: &[Line<'_>], role: Role, problems: &mut Vec<Problem>) -> Vec<LetteredStep> {
    let items: Vec<(usize, ItemKind)> = lines::items(section).iter().map(|item| (item.line, UnresolvedStep::read(item))).collect();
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
        Role::Main | Role::Beside => "",
    };
    let last = place + taken.len();
    let id = (place..=last).map(|place| format!("{start}{place}")).find(|id| !taken.contains(id)).unwrap_or_default();
    taken.insert(id.clone());
    id
}

/// The steps with their needs looked up, and whether any of them says what it needs.
fn with_needs(listed: &[LetteredStep], decisions: &[Decision], problems: &mut Vec<Problem>) -> (Vec<PlanStep>, bool) {
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut unique: Vec<&LetteredStep> = vec![];
    for step in listed {
        if places.contains_key(step.id.as_str()) {
            problems.push(Problem { line: step.head.line, what: format!("another step is named {}: this one is left out", step.id) });
        } else {
            places.insert(&step.id, unique.len());
            unique.push(step);
        }
    }
    let ids: HashSet<&str> = places.keys().copied().collect();
    let said: Vec<StepDetails> = unique.iter().map(|step| step.head.details(&ids)).collect();
    let mut needs: Vec<Vec<usize>> =
        said.iter().map(|said| said.needs.iter().filter_map(|id| places.get(id.as_str()).copied()).collect()).collect();
    let has_needs = needs.iter().any(|needs| !needs.is_empty());
    for Need { step, needed } in order::without_circles(&mut needs).circular {
        let (id, other) = (&unique[step].id, &unique[needed].id);
        let what = if id == other {
            format!("{id} needs itself: it is read without that need")
        } else {
            format!("{id} and {other} wait on each other: {id} is read without that need")
        };
        problems.push(Problem { line: unique[step].head.line, what });
    }
    let preliminary: Vec<usize> = (0..unique.len()).filter(|&at| unique[at].role == Role::Before).collect();
    let steps = unique.iter().zip(said).zip(needs).map(|((step, said), needs)| {
        let missing = said.unknown_needs.join(", ");
        if !missing.is_empty() {
            problems.push(Problem { line: step.head.line, what: format!("{} needs {missing}, which is no step of the plan", step.id) });
        }
        let unread = said.has_unread_needs.then_some("needs revu cannot read: write them as `Needs A, B`");
        if let Some(unread) = unread {
            problems.push(Problem { line: step.head.line, what: format!("{} has {unread}", step.id) });
        }
        let missing = (!missing.is_empty()).then(|| format!("{missing}, which is no step of the plan"));
        let needs = if needs.is_empty() && step.role == Role::Main { preliminary.clone() } else { needs };
        let words: HashSet<&str> = said.text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').collect();
        let decisions = decisions.iter().filter(|decision| words.contains(decision.id.as_str())).cloned().collect();
        let notes = StepNotes {
            is_ticked: step.head.is_ticked,
            blocked_by: said.blocked_by.or(missing).or_else(|| unread.map(str::to_owned)),
            decisions,
            text: said.text,
            done_when: said.done_when,
        };
        let needs = needs.into_iter().map(|at| StepId(unique[at].id.clone())).collect();
        let (id, name) = (StepId(step.id.clone()), step.head.name.clone());
        PlanStep { id, name, role: step.role, needs, mrs: said.mrs, slice_mrs: said.slice_mrs, notes }
    });
    (steps.collect(), has_needs)
}

/// `- **D1. CSV only.** Excel opens it`, or `| D1 | CSV only | Excel opens it |`. One with no id is left in the file,
/// since no step can name it.
fn decision(block: &Block) -> Option<Decision> {
    let made = |id: &str, text: &str, why: &str| {
        Some(Decision { id: id.to_owned(), text: text.trim().trim_end_matches('.').to_owned(), why: why.trim().to_owned() })
    };
    if let Some(row) = block.text.strip_prefix('|') {
        let cells: Vec<&str> = row.trim_end_matches('|').split('|').map(str::trim).collect();
        let [id, text, why @ ..] = cells.as_slice() else { return None };
        return is_id(id).then(|| made(id, text, why.first().unwrap_or(&""))).flatten();
    }
    let (head, why) = block.text.strip_prefix("- **")?.split_once("**")?;
    let (Some(id), text) = step::lettered(head) else { return None };
    made(id, text, why)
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

    fn step<'a>(plan: &'a Plan, id: &str) -> &'a PlanStep {
        plan.steps.iter().find(|step| step.id.0 == id).unwrap_or_else(|| panic!("no step {id}"))
    }

    /// Each step as `B: A` for a step B that needs A.
    fn needs(plan: &Plan) -> Vec<String> {
        let ids = |ids: &[StepId]| ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
        plan.steps.iter().map(|step| format!("{}: {}", step.id, ids(&step.needs)).trim_end().to_owned()).collect()
    }

    fn problems(plan: &Plan) -> Vec<String> {
        plan.notes.problems.iter().map(|problem| format!("{}: {}", problem.line, problem.what)).collect()
    }

    #[test]
    fn a_plan_gives_its_name_goal_and_what_it_leaves_out() {
        let plan = export();
        assert_eq!(plan.notes.name, "Bulk export");
        assert_eq!(plan.notes.goal, "Anyone can export a report of any size, with no timeout.");
        assert_eq!(plan.notes.out_of_scope, ["Zip files.", "Exports by phone."]);
        assert_eq!(plan.slugs().collect::<Vec<_>>(), ["bulk-export-plan", "bulk-export"]);
    }

    #[test]
    fn steps_need_the_ones_they_say_and_the_first_ones_need_the_preliminary_work() {
        assert_eq!(needs(&export()), ["p1:", "A: p1", "B: A", "C: A", "D: B C", "E: p1", "F: D", "+1: D", "X:"]);
        let roles: Vec<Role> = export().steps.iter().map(|step| step.role).collect();
        assert_eq!((roles[0], roles[1], roles[7]), (Role::Before, Role::Main, Role::After));
    }

    #[test]
    fn a_step_keeps_its_text_without_the_sentences_revu_took_in() {
        let plan = export();
        let b = step(&plan, "B");
        assert_eq!(b.name, "stream the rows");
        assert_eq!(b.notes.done_when.as_deref(), Some("a million rows export in a constant memory"));
        assert_eq!(
            b.notes.text, "Read 1,000 rows at a time (D1).\n- [ ] B1 the reader. Needs Z.\n  ```sh\n  # Needs C.\n  export --all\n  ```",
            "a slice and a code block are never read"
        );
        assert_eq!(b.notes.decisions, [Decision { id: "D1".into(), text: "CSV only".into(), why: "Excel opens it.".into() }]);
        assert_eq!(step(&plan, "D").notes.decisions[0].text, "Links die after 7 days", "from a table too");
        assert_eq!((step(&plan, "C").name.as_str(), step(&plan, "C").mrs.len()), ("Progress bar", 1));
    }

    #[test]
    fn a_step_is_blocked_by_words_or_by_a_step_the_plan_does_not_have() {
        let plan = export();
        assert_eq!(step(&plan, "E").notes.blocked_by.as_deref(), Some("the quota request"));
        assert_eq!(step(&plan, "F").notes.blocked_by.as_deref(), Some("Q7, which is no step of the plan"));
        assert_eq!(problems(&plan), ["35: F needs Q7, which is no step of the plan"]);
    }

    #[test]
    fn needs_written_as_prose_stay_in_the_text() {
        let plan =
            plan("- [ ] **A. One.** Needs a new table.\n- [ ] **B. Two.** Needs S3 access.\n- [ ] **C. Three.** Needs A once deployed.");
        assert_eq!(needs(&plan), ["A:", "B:", "C: A"]);
        assert_eq!(step(&plan, "B").notes.text, "Needs S3 access.");
        assert_eq!(step(&plan, "C").notes.text, "Needs A once deployed.");
        assert_eq!((&step(&plan, "B").notes.blocked_by, problems(&plan).len()), (&None, 0));
    }

    /// What a step C that says `text` needs, in a plan that has A and B.
    fn needs_of_c(text: &str) -> String {
        needs(&plan(&format!("- [ ] **A. One.**\n- [ ] **B. Two.**\n- [ ] **C. X.** {text}")))[2].clone()
    }

    #[test]
    fn needs_read_the_same_however_they_are_written() {
        let one = ["needs A.", "Needs A!", "(Needs A).", "_Needs A._", "Needs Step A.", "Needs [A](#a).", "\n  * Needs A."];
        for text in one.into_iter().chain(["Needs A; blocked by the quota.", "\n  Needs A\n  Blocked by the quota request"]) {
            assert_eq!(needs_of_c(text), "C: A", "{text}");
        }
        for text in [
            "Needs A; B.",
            "Needs A/B.",
            "Needs both A and B.",
            "Needs A (the table) and B (the rows).",
            "\n  Needs A, B\n  Done when: ok",
            "Needs:\n  - A\n  - B (the rows)",
        ] {
            assert_eq!(needs_of_c(text), "C: A B", "{text}");
        }
    }

    #[test]
    fn a_need_marked_as_an_mr_is_the_step_of_that_number_when_each_is_one() {
        let read = |need: &str| {
            let text = format!("## Steps\n- [ ] **1. Job.**\n- [ ] **2. Rows.**\n- [ ] **3. Bar.** {need}\n");
            let step = Plan::parse("docs/plans/x-plan.md", &text).unwrap().steps.remove(2);
            let needs: Vec<String> = step.needs.iter().map(ToString::to_string).collect();
            (needs.join(" "), step.notes.blocked_by, step.mrs.len())
        };
        let steps = |needs: &str| (needs.to_owned(), None, 0);
        for need in [
            "Needs #1.",
            "Needs #1 (the job).",
            "Depends on step #1.",
            "Needs:\n  - #1",
            "Needs #1 for its rows.",
            "Needs:\n  - #1 for its rows",
        ] {
            assert_eq!(read(need), steps("1"), "{need}");
        }
        assert_eq!(read("Needs #1 and #2."), steps("1 2"));
        assert_eq!(read("Needs #1 (!42)."), steps("1"));
        for need in ["Needs #1 from !42.", "Needs #1, in !42.", "Needs:\n  - #1 from !42"] {
            let (_, blocker, mrs) = read(need);
            assert_eq!((blocker.is_some(), mrs), (true, 0), "{need}: !42 is no MR of this step");
        }
        for need in ["Needs the rows of #1 from !42.", "Needs:\n  - the rows of #1 from !42"] {
            assert_eq!(read(need).2, 0, "{need}: neither is an MR of this step");
        }
        assert_eq!(read("Needs #1 and #99.").1.as_deref(), Some("#1 and #99"), "one is an MR, so both may be");
        assert_eq!(read("Needs acme/widgets#1.").0, "", "the MR of a project is no step");
    }

    #[test]
    fn needs_read_only_in_part_are_a_problem() {
        let said = |text: &str| problems(&plan(&format!("- [ ] **A. One.**\n- [ ] **B. Two.**\n- [ ] **C. X.** {text}"))).len();
        for text in ["Needs A or B.", "Needs A-B.", "Needs:\n  - the quota", "Needs the table of B."] {
            assert_eq!(said(text), 1, "{text}");
        }
        let unread = plan("- [ ] **A. One.**\n- [ ] **B. Two.** Needs the table of A.");
        assert!(step(&unread, "B").notes.blocked_by.is_some(), "it never reads as free to start");
        for text in ["Needs A once deployed.", "Needs a new table.", "Needs nothing."] {
            assert_eq!(said(text), 0, "{text}");
        }
    }

    #[test]
    fn a_step_writes_its_mr_between_marks_and_that_of_a_slice_apart() {
        for under in [" !42", "\n    - !42", "\n\n    Done in !42", "\n    Done when: it reads. !42"] {
            let sliced = &plan(&format!("- [ ] **A. One.**\n  - [x] A1 the reader{under}\n\n  Then !43.")).steps[0];
            assert_eq!((sliced.mrs.len(), sliced.slice_mrs.len()), (1, 1), "{under}");
        }
        for text in ["**!42**", "`!42`", "<https://gitlab.com/acme/widgets/-/merge_requests/42>"] {
            assert_eq!(plan(&format!("- [ ] **A. One.** {text}")).steps[0].mrs.len(), 1, "{text}");
        }
        assert_eq!(plan("- [ ] **A. One.** Blocked by !42.").steps[0].mrs, []);
    }

    #[test]
    fn an_mr_a_step_needs_blocks_it_and_one_after_its_needs_does_it() {
        const LINK: &str = "https://gitlab.com/acme/widgets/-/merge_requests/42";
        let read = |text: &str| plan(&format!("- [ ] **A. One.**\n- [ ] **B. Two.** {text}")).steps.remove(1);
        let blockers = [
            "!42 merged first",
            "A and !42",
            "A, `!42`",
            "A + !42",
            "both A and !42",
            "step A and !42",
            "A, then !42",
            "A/B and !42",
            "A; B and !42",
        ];
        let in_words = ["MR !42 merged", "PRs #42 and #43", "merge request !42", "the merge of !42", "either !42 or !43"];
        let by_link = [
            format!("[!42]({LINK})"),
            format!("[the reader]({LINK})"),
            format!("[the [big] reader]({LINK})"),
            format!("<{LINK}>"),
            format!("step [A](#a) and {LINK}"),
        ];
        for blocker in blockers.into_iter().chain(in_words).chain(by_link.iter().map(String::as_str)) {
            for text in [format!("Needs {blocker}."), format!("Depends on {blocker}"), format!("Needs:\n  - {blocker}")] {
                let step = read(&text);
                assert_eq!((step.notes.blocked_by.as_deref(), step.mrs.len()), (Some(blocker), 0), "{text}");
            }
        }
        for text in [
            "Needs A. !42",
            "Needs A; !42",
            "Needs A — !42",
            "Needs A - !42",
            "Needs A\n  !42",
            "Needs [A](#4) — !42",
            "Needs A; PR !42",
            "Needs [A](#a) !42",
        ] {
            let step = read(text);
            assert_eq!((step.notes.blocked_by, step.needs.len(), step.mrs.len()), (None, 1, 1), "{text}");
        }
        for text in [
            "Needs review: !42",
            "Needs a rebase, !42 is open.",
            "Needs A, done in !42.",
            "Needs nothing, !42",
            "Needs the http client, !42",
            "Needs [A], done in [!42](https://gitlab.com/acme/widgets/-/merge_requests/42)",
        ] {
            let step = read(text);
            assert_eq!((step.notes.blocked_by, step.mrs.len()), (None, 1), "{text}");
        }
        assert_eq!(read("\n  - [ ] B1 the reader. Needs !42.\n  - [ ] B2 the rows. !43").slice_mrs.len(), 1, "a slice too");
    }

    #[test]
    fn an_arrow_further_down_closes_no_comment_a_sentence_names() {
        for (name, after) in [("Drop <!-- in titles.", "\n```mermaid\nA --> B\n```\n"), ("Drop <!-- now", "- [ ] **C. csv --> xlsx.**")] {
            let steps = plan(&format!("- [ ] **A. One.** {name}\n- [ ] **B. Two.**\n{after}")).steps;
            assert_eq!(steps.iter().take(2).map(|step| step.id.0.as_str()).collect::<Vec<_>>(), ["A", "B"], "{name}");
        }
    }

    #[test]
    fn a_step_in_a_comment_is_no_step_and_one_space_before_the_list_changes_nothing() {
        let plan = plan(" - [ ] **A. One.**\n - [ ] **B. Two.**\n<!--\n- [ ] **C. X.**\n-->\n<!-- - [ ] **D. X.** -->");
        assert_eq!(needs(&plan), ["A:", "B:"]);
    }

    #[test]
    fn a_need_and_a_blocker_in_one_sentence_are_both_read() {
        let plan = plan("- [ ] **A. One.**\n- [ ] **B. Two.** Fast; small. Needs A; blocked by the quota.");
        let b = step(&plan, "B");
        assert_eq!((b.notes.blocked_by.as_deref(), b.notes.text.as_str()), (Some("the quota"), "Fast; small."));
    }

    #[test]
    fn what_a_slice_needs_is_its_own_whatever_its_bullet() {
        for bullet in ["-", "*", "1."] {
            assert_eq!(needs_of_c(&format!("\n  {bullet} [ ] C1 the reader. Needs A.")), "C:", "{bullet}");
        }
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
        let plan = plan("- [ ] **A: One.**\n- [ ] **B** Two. Needs A.");
        assert_eq!(needs(&plan), ["A:", "B: A"]);
        assert_eq!((plan.steps[0].name.as_str(), plan.steps[1].name.as_str()), ("One", "Two"));
    }

    #[test]
    fn a_plan_that_never_ends_keeps_what_a_reader_can_follow() {
        let long = format!(
            "- [ ] x. Needs {}.\n{}\n## Decisions\n{}",
            "Q1,Q2,Q3,Q4,Q5,Q6,".repeat(999),
            "- [~] y\n".repeat(999),
            "|A|b|\n".repeat(999)
        );
        let plan = plan(&format!("- [ ] x. A\n{long}"));
        assert_eq!((plan.notes.problems.len(), plan.steps[0].notes.decisions.len()), (MOST_PROBLEMS, MOST_DECISIONS));
        assert_eq!(plan.notes.problems[0].what, "2 needs Q1, Q2, Q3, Q4, Q5, which is no step of the plan");
    }

    #[test]
    fn boxes_with_no_letter_are_numbered_by_their_place() {
        let plan = plan("- [ ] Ship the page. With a header.\n* [X] Tell support\n- [ ] **C.** ~~Dropped.~~ Later.");
        let named: Vec<(String, &str)> = plan.steps.iter().map(|step| (step.id.to_string(), step.name.as_str())).collect();
        assert_eq!(named, [("1".into(), "Ship the page"), ("2".into(), "Tell support"), ("C".into(), "~~Dropped.~~ Later")]);
        assert_eq!((plan.steps[0].notes.text.as_str(), plan.steps[1].notes.is_ticked), ("With a header.", true));
        assert!(!plan.has_needs);
    }

    #[test]
    fn a_line_revu_cannot_use_is_a_problem_and_the_rest_still_reads() {
        let plan =
            plan("- [ ] **A. One.** Needs B.\n- [ ] **B. Two.** Needs A.\n- [~] **C. Gone.**\n- [ ] **B. Again.**\n- no box\n1. no box");
        assert_eq!(needs(&plan), ["A: B", "B:"]);
        assert_eq!(
            problems(&plan),
            [
                "6: B and A wait on each other: B is read without that need",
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

    #[test]
    fn a_slice_names_the_step_it_is_part_of() {
        let plan = plan("- [ ] **A1. a.**\n- [ ] **A10. b.**\n- [ ] **B. c.**\n- [ ] **I2. d.**");
        let named = |id: &str| plan.step_named(id).map(|at| plan.steps[at].id.to_string());
        let cases = [
            ("A10", Some("A10")),
            ("A1b", Some("A1")),
            ("A11", None),
            ("B6b-1", Some("B")),
            ("I2b", Some("I2")),
            ("Beta", None),
            ("B-goal", None),
            ("a10", Some("A10")),
        ];
        for (id, step) in cases {
            assert_eq!(named(id).as_deref(), step, "{id}");
        }
    }

    proptest::proptest! {
        #[test]
        fn no_text_makes_reading_fail(text in "([-*] \\[[ x~]\\] |## Steps\n|\\*\\*|[AB]\\. |Needs |```|\\]\\(|\\[|\\||é|⟨| |\n)*") {
            let _plan = Plan::parse("x.md", &format!("## Steps\n- [ ] a\n{text}"));
        }
    }
}

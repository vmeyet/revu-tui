//! Plans joined with the open MRs of the queue: which MR does which step, and the facts that say so.
use super::plan::{Plan, PlanStep, WrittenMr, is_id};
use super::{MatchedBy, Member, Outline, OutlineStep, Role, StepId, TrackId, order, stack};
use crate::forge::{Hosts, MrKey, ProjectPath, QueueMr};
use crate::named_files::{NamedFile, markdown_files_in};
use std::collections::{HashMap, HashSet};

/// What is read of the plans and steps one description names: anyone may write one, as long as they like.
const MOST_NAMED: usize = 20;

/// The plans of the project the reader's checkout is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plans {
    pub(crate) project: ProjectPath,
    pub(crate) plans: Vec<Plan>,
}

impl Plans {
    /// Whether a queue of `scope` can say how far these plans went. A queue of every project cannot: it holds only the
    /// MRs that concern me, so a step someone else works on would read as not started.
    pub(crate) fn is_told_by(&self, scope: Option<&ProjectPath>) -> bool {
        scope.is_some_and(|scope| is_same(scope, &self.project))
    }
}

pub(super) struct Planned<'a> {
    pub(super) outlines: Vec<Outline>,
    /// The MRs in no plan.
    pub(super) others: Vec<&'a QueueMr>,
}

/// A step, by its plan's place in `Plans` and its own in the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StepAt {
    plan: usize,
    step: usize,
}

/// Where an MR goes in a plan.
#[derive(Clone, Debug)]
struct Place {
    plan: usize,
    seat: Seat,
    matched_by: MatchedBy,
}

#[derive(Clone, Debug)]
enum Seat {
    /// It does the plan's steps at these places.
    Steps(Vec<usize>),
    /// It is a step of its own, which the plan does not list.
    Own(Role),
}

/// One outline per plan that has an open MR, or that I changed lately with work left.
pub(super) fn outlines<'a>(plans: &Plans, rows: &[&'a QueueMr], hosts: &Hosts) -> Planned<'a> {
    let index = Index::new(plans, hosts);
    let below: Vec<Option<usize>> =
        stack::parents(rows).into_iter().map(|below| below.filter(|&below| !stack::is_long_lived(rows[below]))).collect();
    let places = with_stacked(rows.iter().map(|mr| index.place(mr)).collect(), &below);
    let mut members: Vec<Vec<usize>> = vec![vec![]; plans.plans.len()];
    for (row, place) in places.iter().enumerate() {
        if let Some(place) = place {
            members[place.plan].push(row);
        }
    }
    let board = Board { rows, below: &below, places: &places, hosts };
    let tracked = plans
        .plans
        .iter()
        .zip(&members)
        .filter(|(plan, members)| !members.is_empty() || (plan.changed_by_me_lately && plan.has_work_left()));
    Planned {
        outlines: tracked.map(|(plan, members)| board.outline(&plans.project, plan, members)).collect(),
        others: rows.iter().zip(&places).filter(|(_, place)| place.is_none()).map(|(mr, _)| *mr).collect(),
    }
}

/// `places` with the MRs stacked with a plan's MR: the ones under it are done before, the others beside.
fn with_stacked(places: Vec<Option<Place>>, below: &[Option<usize>]) -> Vec<Option<Place>> {
    with_ones_above(with_ones_below(places, below), below)
}

fn stacked(plan: usize, role: Role) -> Place {
    Place { plan, seat: Seat::Own(role), matched_by: MatchedBy::Stack }
}

fn with_ones_below(mut places: Vec<Option<Place>>, below: &[Option<usize>]) -> Vec<Option<Place>> {
    let named: Vec<(usize, usize)> = places.iter().enumerate().filter_map(|(row, place)| Some((row, place.as_ref()?.plan))).collect();
    for (row, plan) in named {
        let mut next = below[row];
        while let Some(under) = next.filter(|&under| places[under].is_none()) {
            places[under] = Some(stacked(plan, Role::Before));
            next = below[under];
        }
    }
    places
}

/// Goes down from each MR with no place until one that has a place, which gives its plan to all those passed.
fn with_ones_above(mut places: Vec<Option<Place>>, below: &[Option<usize>]) -> Vec<Option<Place>> {
    for row in 0..places.len() {
        let mut passed = HashSet::new();
        let mut at = Some(row);
        while let Some(next) = at.filter(|next| places[*next].is_none() && passed.insert(*next)) {
            at = below[next];
        }
        if let Some(plan) = at.and_then(|at| places[at].as_ref()).map(|place| place.plan) {
            for row in passed {
                places[row] = Some(stacked(plan, Role::Beside));
            }
        }
    }
    places
}

/// The queue's MRs once each has its place.
struct Board<'b, 'a> {
    rows: &'b [&'a QueueMr],
    below: &'b [Option<usize>],
    places: &'b [Option<Place>],
    hosts: &'b Hosts,
}

impl Board<'_, '_> {
    /// `plan` with the MRs at `members`: its own steps, then the ones it does not list.
    fn outline(&self, project: &ProjectPath, plan: &Plan, members: &[usize]) -> Outline {
        let listed = |step: &PlanStep| OutlineStep {
            id: step.id.clone(),
            name: step.name.clone(),
            role: step.role,
            needs: step.needs.clone(),
            mrs: vec![],
            notes: Some(step.notes.clone()),
        };
        let mut steps: Vec<OutlineStep> = plan.steps.iter().map(listed).collect();
        for &row in members {
            let Some(place) = &self.places[row] else { continue };
            let below = self.below[row].filter(|&below| self.places[below].as_ref().is_some_and(|other| other.plan == place.plan));
            let (own, needs) = (self.step_id(plan, row), below.map(|below| self.step_id(plan, below)));
            let member = Member { mr: self.rows[row].clone(), matched_by: place.matched_by };
            match &place.seat {
                Seat::Steps(done) => {
                    for &at in done {
                        steps[at].mrs.push(member.clone());
                    }
                    let need = needs.filter(|need| !waits_on(&steps, need, &own));
                    steps[done[0]].needs.extend(need);
                }
                Seat::Own(role) => steps.push(OutlineStep { role: *role, ..OutlineStep::of_mr(own, member, needs) }),
            }
        }
        Outline {
            id: TrackId(format!("{project}:{}", plan.notes.path)),
            name: plan.name.clone(),
            project: project.clone(),
            steps: order::steps_after_needs(steps),
            plan: Some(plan.notes.clone()),
            has_needs: plan.has_needs,
        }
    }

    /// The step of `plan` the MR at `row` does.
    fn step_id(&self, plan: &Plan, row: usize) -> StepId {
        match self.places[row].as_ref().map(|place| &place.seat) {
            Some(Seat::Steps(done)) => plan.steps[done[0]].id.clone(),
            _ => StepId::of_mr(self.rows[row], self.hosts),
        }
    }
}

/// Whether the step `id` is `other` or needs it, straight or through another: `other` may not need it too.
fn waits_on(steps: &[OutlineStep], id: &StepId, other: &StepId) -> bool {
    let (mut seen, mut left) = (HashSet::new(), vec![id]);
    while let Some(id) = left.pop() {
        if id == other {
            return true;
        }
        if seen.insert(id) {
            left.extend(steps.iter().filter(|step| step.id == *id).flat_map(|step| &step.needs));
        }
    }
    false
}

/// What a description names: a plan, and its steps when it says which.
#[derive(Clone)]
struct NamedPlan {
    plan: usize,
    steps: Vec<usize>,
}

/// Every way an MR names a step, looked up at once.
struct Index<'p> {
    plans: &'p Plans,
    hosts: &'p Hosts,
    by_path: HashMap<&'p str, usize>,
    by_reference: HashMap<String, Vec<StepAt>>,
    /// `export-c`, in lower case.
    by_branch: HashMap<String, Vec<StepAt>>,
}

impl<'p> Index<'p> {
    fn new(plans: &'p Plans, hosts: &'p Hosts) -> Self {
        let mut index = Self { plans, hosts, by_path: HashMap::new(), by_reference: HashMap::new(), by_branch: HashMap::new() };
        for (plan, read) in plans.plans.iter().enumerate() {
            index.by_path.insert(&read.notes.path, plan);
            for (step, listed) in read.steps.iter().enumerate() {
                let at = StepAt { plan, step };
                for reference in listed.mrs.iter().filter_map(|mr| reference(mr, &plans.project, hosts)) {
                    index.by_reference.entry(reference).or_default().push(at);
                }
                for slug in read.slugs() {
                    index.by_branch.entry(format!("{slug}-{}", listed.id).to_lowercase()).or_default().push(at);
                }
            }
        }
        index
    }

    /// The plan `mr` names in its description comes first; a step is the one it says there, else the one that writes its
    /// number, else the one its branch ends with.
    fn place(&self, mr: &QueueMr) -> Option<Place> {
        if !mr.host.is_main() || !is_same(&mr.project, &self.plans.project) {
            return None;
        }
        let on_step = |at: StepAt, matched_by| Some(Place { plan: at.plan, seat: Seat::Steps(vec![at.step]), matched_by });
        let named = self.named_by(mr);
        let named = match named {
            Some(NamedPlan { plan, steps }) if !steps.is_empty() => {
                return Some(Place { plan, seat: Seat::Steps(steps), matched_by: MatchedBy::Description });
            }
            named => named.map(|named| named.plan),
        };
        let only_in = |found: Option<&Vec<StepAt>>| {
            let mut fitting = found?.iter().filter(|at| named.is_none_or(|plan| plan == at.plan));
            let first = *fitting.next()?;
            fitting.all(|at| at.plan == first.plan).then_some(first)
        };
        let branch = mr.source_branch.rsplit('/').next().unwrap_or_default().to_lowercase();
        if let Some(at) = only_in(self.by_reference.get(&self.hosts.reference(&mr.key()))) {
            return on_step(at, MatchedBy::Plan);
        }
        if let Some(at) = only_in(self.by_branch.get(&branch)) {
            return on_step(at, MatchedBy::Branch);
        }
        named.map(|plan| Place { plan, seat: Seat::Own(Role::Beside), matched_by: MatchedBy::Description })
    }

    /// The steps the description of `mr` says, `plan.md#C` or `Steps B and C of plan.md`, of the first plan it says one of;
    /// else the first plan it names.
    fn named_by(&self, mr: &QueueMr) -> Option<NamedPlan> {
        let named: Vec<NamedPlan> = mr
            .description
            .lines()
            .filter(|line| line.len() > ".md".len())
            .flat_map(|line| self.named_on(line, &mr.web_url))
            .take(MOST_NAMED)
            .collect();
        let plan = named.iter().find(|named| !named.steps.is_empty()).or(named.first())?.plan;
        let mut seen = HashSet::new();
        let steps = named.iter().filter(|named| named.plan == plan).flat_map(|named| &named.steps).copied();
        Some(NamedPlan { plan, steps: steps.filter(|step| seen.insert(*step)).collect() })
    }

    /// The plans `line` names, in order.
    fn named_on(&self, line: &str, mr_url: &str) -> Vec<NamedPlan> {
        if let Some(named) = self.linked_by(line) {
            return vec![named];
        }
        let files: Vec<(NamedFile<'_>, usize)> =
            markdown_files_in(line, mr_url).filter_map(|file| Some((file, self.plan_at(&file)?))).take(MOST_NAMED).collect();
        if files.is_empty() {
            return vec![];
        }
        let said = steps_said(line);
        let named = files.into_iter().map(|(file, plan)| {
            let read = &self.plans.plans[plan];
            let part = file.part.filter(|part| read.has_step(part) || !is_line(part)).and_then(|part| read.step_named(part));
            let in_words = || {
                let mut runs = said.iter().map(|run| run.iter().filter_map(|id| read.step_named(id)).collect::<Vec<_>>());
                runs.find(|steps| !steps.is_empty()).unwrap_or_default()
            };
            NamedPlan { plan, steps: part.map_or_else(in_words, |step| vec![step]) }
        });
        named.collect()
    }

    /// The line a brief asks for, `Plan: docs/plans/bulk export.md#C`, whatever stands in the path.
    fn linked_by(&self, line: &str) -> Option<NamedPlan> {
        let (path, step) = line.trim().strip_prefix("Plan: ")?.rsplit_once('#')?;
        let plan = *self.by_path.get(path)?;
        Some(NamedPlan { plan, steps: vec![self.plans.plans[plan].step_named(step)?] })
    }

    /// The plan at the path of `file`, or at its end when the link's branch had a `/` in its name.
    fn plan_at(&self, file: &NamedFile<'_>) -> Option<usize> {
        let ends = std::iter::successors(Some(file.path), |path| path.split_once('/').filter(|_| file.is_link).map(|(_, end)| end));
        ends.filter_map(|end| self.by_path.get(end)).copied().next()
    }
}

/// `L12` or `L12-L20`: a link to lines of the file, not to a step.
fn is_line(part: &str) -> bool {
    part.strip_prefix('L').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// The ids `line` puts after each "step", or "steps" as in `Steps B and C`, a list for each.
fn steps_said(line: &str) -> Vec<Vec<&str>> {
    let is_mark = |c: char| !c.is_alphanumeric();
    let is_step = |word: &str| ["step", "steps"].iter().any(|step| word.trim_start_matches(is_mark).eq_ignore_ascii_case(step));
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || "[]()".contains(c)).filter(|word| !word.is_empty()).collect();
    let after = |at: usize| {
        let joins = |word: &&str| matches!(*word, "and" | "&" | "+");
        let ids = words[at + 1..].iter().copied().filter(|word| !joins(word)).map(|word| word.trim_matches(is_mark));
        ids.take(MOST_NAMED).take_while(|word| is_id(word)).collect()
    };
    (0..words.len()).filter(|&at| is_step(words[at])).take(MOST_NAMED).map(after).collect()
}

/// A forge finds a project whatever the case of its path, so a checkout may spell it another way.
fn is_same(project: &ProjectPath, other: &ProjectPath) -> bool {
    project.as_str().eq_ignore_ascii_case(other.as_str())
}

/// `!42`; none for an MR of another project than `here`.
fn reference(written: &WrittenMr, here: &ProjectPath, hosts: &Hosts) -> Option<String> {
    match written {
        WrittenMr::Reference(reference) => Some(reference.clone()),
        WrittenMr::Link(link) => {
            let is_here = link.host.as_str() == hosts.main.0 && is_same(&link.project, here);
            is_here.then(|| hosts.reference(&MrKey::new(here.clone(), link.number)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::mr;
    use super::super::{Drift, Stage, Track, can_start, from_queue, waits_on_me};
    use super::*;
    use crate::forge::{Kind, Sections, Where};

    const PATH: &str = "docs/plans/export-plan.md";

    fn plans(steps: &str) -> Plans {
        let plan = Plan::parse(PATH, &format!("# Export\n\n## Goal\n\nNo timeout.\n\n## Steps\n\n{steps}")).unwrap();
        Plans { project: "acme/widgets".into(), plans: vec![plan.with_my_change(true)] }
    }

    /// A, merged; B and C that need it; D that needs both.
    fn fork() -> Plans {
        plans("- [x] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Bar.** Needs A.\n- [ ] **D. Link.** Needs B, C.\n")
    }

    fn saying(description: &str, mr: QueueMr) -> QueueMr {
        let web_url = format!("https://gitlab.com/acme/widgets/-/merge_requests/{}", mr.number);
        QueueMr { description: description.into(), web_url, ..mr }
    }

    fn tracks(plans: &Plans, mrs: Vec<QueueMr>) -> Vec<Track> {
        let sections = Sections { mine: mrs, ..Sections::default() };
        from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), Some(plans))
    }

    /// Where the MR of `description` and `branch` goes, as `C by Description`.
    fn place(plans: &Plans, description: &str, branch: &str) -> String {
        let tracks = tracks(plans, vec![saying(description, mr(42, "nina", branch, "main"))]);
        let steps = tracks.iter().flat_map(|track| &track.steps);
        steps.flat_map(|step| step.mrs.iter().map(|mr| format!("{} by {:?}", step.id, mr.matched_by))).collect::<Vec<_>>().join(", ")
    }

    fn stages(track: &Track) -> Vec<(String, Stage)> {
        track.steps.iter().map(|step| (step.id.to_string(), step.stage)).collect()
    }

    #[test]
    fn an_mr_joins_the_step_its_description_names() {
        let link = "[the plan](https://gitlab.com/acme/widgets/-/blob/feat/x/docs/plans/export-plan.md";
        let said = [
            format!("Plan: {PATH}#C."),
            format!("Step C of {link})."),
            format!("Step C2 of 4 of {link}#L12)"),
            format!("{link}) > step C, the bar"),
        ];
        for description in said {
            assert_eq!(place(&fork(), &description, "fix"), "C by Description", "{description}");
        }
    }

    #[test]
    fn an_mr_joins_the_step_its_branch_or_the_plan_names() {
        assert_eq!(place(&fork(), "", "feat/export-c"), "C by Branch");
        assert_eq!(place(&fork(), "", "feat/export-cd"), "", "no step, no track");
        let written = plans("- [ ] **A. Job.** Shipped by [!42](https://gitlab.com/acme/widgets/-/merge_requests/42).\n");
        assert_eq!(place(&written, "", "fix"), "A by Plan");
        let elsewhere = plans("- [ ] **A. Job.** Like [!42](https://gitlab.com/acme/gadgets/-/merge_requests/42).\n");
        assert_eq!(place(&elsewhere, "", "fix"), "", "the same number in another project");
    }

    #[test]
    fn an_mr_that_names_the_plan_and_no_step_is_beside() {
        let found = tracks(&fork(), vec![saying(&format!("See {PATH}\n\nStep C comes next."), mr(42, "nina", "docs", "main"))]);
        let beside = found[0].steps.iter().find(|step| step.role == Role::Beside).unwrap();
        assert_eq!((beside.id.to_string(), beside.mrs[0].matched_by), ("!42".to_owned(), MatchedBy::Description));
        assert_eq!(found[0].main_steps().count(), 4, "it does not count");
    }

    #[test]
    fn a_file_with_the_same_name_elsewhere_is_not_the_plan() {
        for said in ["gitlab.com/acme/gadgets/-/blob/main/", "acme/gadgets:", "gadgets/"] {
            assert_eq!(place(&fork(), &format!("See {said}{PATH}#A"), "fix"), "", "{said}");
        }
    }

    #[test]
    fn a_sentence_that_ends_on_step_names_none() {
        assert_eq!(place(&fork(), &format!("This is one step. A later MR ends {PATH}"), "fix"), "!42 by Description");
    }

    #[test]
    fn a_branch_that_fits_two_plans_joins_neither() {
        let read = |path: &str| Plan::parse(path, "## Steps\n- [ ] **C. a.**").unwrap();
        let two = Plans { project: "acme/widgets".into(), plans: vec![read("docs/plans/a/export.md"), read("docs/plans/b/export.md")] };
        assert_eq!(place(&two, "", "feat/export-c"), "");
        assert_eq!(place(&two, "docs/plans/b/export.md", "feat/export-c"), "C by Branch");
    }

    #[test]
    fn a_description_that_never_ends_is_read_up_to_a_few_names() {
        let plans = fork();
        let hosts = Hosts::one("gitlab.com", Kind::GitLab);
        let index = Index::new(&plans, &hosts);
        let line = format!("step X of {PATH} ").repeat(2_000);
        assert_eq!(index.named_on(&line, "").len(), MOST_NAMED);
        assert_eq!(place(&plans, &format!("{line}\n{PATH}#C"), "fix"), "!42 by Description", "the rest is not looked at");
    }

    #[test]
    fn an_mr_of_another_project_or_host_joins_no_plan() {
        let named = || saying(&format!("{PATH}#C"), mr(42, "nina", "x", "main"));
        for other in [QueueMr { project: "acme/gadgets".into(), ..named() }, QueueMr { host: Where::Other("github.com".into()), ..named() }]
        {
            assert!(tracks(&fork(), vec![other])[0].steps.iter().all(|step| step.mrs.is_empty()));
        }
    }

    #[test]
    fn mrs_stacked_with_a_plans_mr_come_along_and_make_no_other_track() {
        let found = tracks(
            &fork(),
            vec![
                mr(1, "nina", "low", "main"),
                saying(&format!("{PATH}#B"), mr(2, "nina", "mid", "low")),
                mr(3, "nina", "high", "mid"),
                mr(4, "nina", "side", "low"),
            ],
        );
        let own: Vec<_> = found[0].steps.iter().filter(|step| step.notes.is_none()).map(|step| (step.id.to_string(), step.role)).collect();
        assert_eq!((found.len(), own), (1, vec![("!1".into(), Role::Before), ("!3".into(), Role::Beside), ("!4".into(), Role::Beside)]));
        let needs =
            |id: &str| found[0].steps.iter().find(|step| step.id.0 == id).unwrap().needs.iter().map(|id| id.0.clone()).collect::<Vec<_>>();
        assert_eq!((needs("B"), needs("!3")), (vec!["A".to_owned(), "!1".to_owned()], vec!["B".to_owned()]));
    }

    #[test]
    fn mrs_that_target_each_other_or_go_against_the_plan_still_end() {
        let named = |id: &str, mr: QueueMr| saying(&format!("{PATH}#{id}"), mr);
        let circle = vec![named("B", mr(1, "nina", "x", "y")), named("D", mr(2, "nina", "y", "x"))];
        let found = tracks(&fork(), circle);
        assert_eq!((found.len(), found[0].steps.len()), (1, 4));
    }

    #[test]
    fn a_step_may_start_once_all_it_needs_is_merged() {
        let found = tracks(&fork(), vec![]);
        let expected = [("A", Stage::Merged), ("B", Stage::CanStart), ("C", Stage::CanStart), ("D", Stage::Waits)];
        assert_eq!(stages(&found[0]), expected.map(|(id, stage)| (id.to_owned(), stage)));
        let startable: Vec<_> =
            can_start(&found).iter().map(|startable| (startable.step.id.0.clone(), startable.step.frees.len())).collect();
        assert_eq!(startable, [("B".to_owned(), 1), ("C".to_owned(), 1)]);
    }

    #[test]
    fn a_plan_that_writes_no_needs_offers_its_first_step_left_and_frees_nothing() {
        let found = tracks(&plans("- [x] One\n- [ ] Two\n- [ ] Three\n\n## Follow-ups\n\n- [ ] Later\n"), vec![]);
        let expected = [("1", Stage::Merged), ("2", Stage::CanStart), ("3", Stage::Waits), ("+1", Stage::Waits)];
        assert_eq!(stages(&found[0]), expected.map(|(id, stage)| (id.to_owned(), stage)));
        assert!(found[0].steps.iter().all(|step| step.frees.is_empty()));
    }

    #[test]
    fn a_ticked_step_whose_mr_is_open_is_not_merged_and_says_so() {
        let found = tracks(&fork(), vec![saying(&format!("{PATH}#A"), mr(42, "nina", "x", "main"))]);
        let a = &found[0].steps[0];
        assert_eq!((a.stage, a.drift), (Stage::InReview, Some(Drift::TickedWithOpenMr)));
        assert_eq!(found[0].steps[1].stage, Stage::Waits, "what needs it waits again");
    }

    #[test]
    fn a_mergeable_mr_waits_for_the_first_step_it_needs_that_is_not_merged() {
        let ready = |id: &str, number| QueueMr {
            merge_verdict: crate::forge::MergeVerdict::Mergeable,
            ..saying(&format!("{PATH}#{id}"), mr(number, "nina", id, "main"))
        };
        let found = tracks(&fork(), vec![ready("B", 1), ready("D", 2)]);
        let waiting: Vec<_> = waits_on_me(&found).iter().map(|waiting| waiting.step.id.0.clone()).collect();
        assert_eq!(waiting, ["B"], "A is merged, so B may merge; D waits for B");
    }

    #[test]
    fn a_step_goes_by_its_id_even_when_it_reads_as_a_line_or_a_decision() {
        let plans = plans("- [ ] **D. Rows.**\n- [ ] **L2. Lines.**\n\n## Decisions\n\n- **D1. CSV only.** Why.\n");
        assert_eq!(place(&plans, &format!("Plan: {PATH}#L2"), "fix"), "L2 by Description");
        assert_eq!(place(&plans, &format!("Plan: {PATH}#D1"), "fix"), "!42 by Description");
        let link = "https://gitlab.com/acme/widgets/-/blob/main/docs/plans/export-plan.md?ref_type=heads";
        assert_eq!(place(&plans, &format!("Plan: {link}#D"), "fix"), "D by Description");
        assert_eq!(place(&plans, &format!("[Step D]({link})"), "fix"), "D by Description");
    }

    /// The steps with an MR.
    fn started(plans: &Plans, mrs: Vec<QueueMr>) -> Vec<String> {
        let tracks = tracks(plans, mrs);
        tracks[0].steps.iter().filter(|step| !step.mrs.is_empty()).map(|step| step.id.to_string()).collect()
    }

    #[test]
    fn an_mr_that_does_two_steps_starts_both_and_waits_on_me_once() {
        for said in [format!("Plan: {PATH}#B\nPlan: {PATH}#C"), format!("Steps B and C of {PATH}"), format!("Steps B, C of {PATH}")] {
            let mr = || QueueMr { merge_verdict: crate::forge::MergeVerdict::Mergeable, ..saying(&said, mr(42, "nina", "x", "main")) };
            assert_eq!(started(&fork(), vec![mr()]), ["B", "C"], "{said}");
            assert_eq!(waits_on_me(&tracks(&fork(), vec![mr()])).len(), 1);
        }
    }

    #[test]
    fn the_line_of_a_brief_is_read_back_whatever_the_path() {
        for path in ["docs/plans/bulk export.md", "docs/plans/export(v2).md", "docs/plans/a:b.md", "docs/plans/bob's.md"] {
            let plan = Plan::parse(path, "## Steps\n- [ ] **A. Job.**\n").unwrap().with_my_change(true);
            let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
            let found = tracks(&plans, vec![]);
            let brief = found[0].brief(&found[0].steps[0]).unwrap();
            assert_eq!(started(&plans, vec![saying(&brief, mr(42, "nina", "x", "main"))]), ["A"], "{path}");
        }
    }

    #[test]
    fn a_checkout_may_spell_its_project_in_another_case() {
        let plans = Plans { project: "Acme/Widgets".into(), ..fork() };
        assert_eq!(started(&plans, vec![saying(&format!("Plan: {PATH}#b"), mr(42, "nina", "x", "main"))]), ["B"]);
        let written = Plans {
            project: "Acme/Widgets".into(),
            ..tests::plans("- [ ] **A. Job.** https://gitlab.com/acme/widgets/-/merge_requests/42\n")
        };
        assert_eq!(started(&written, vec![mr(42, "nina", "x", "main")]), ["A"]);
    }

    #[test]
    fn an_mr_from_a_long_lived_branch_joins_its_step_and_holds_no_stack() {
        let found = tracks(&fork(), vec![saying(&format!("Plan: {PATH}#B"), mr(1, "omar", "main", "main")), mr(2, "omar", "x", "main")]);
        assert_eq!((found[0].steps[1].mrs.len(), found[0].steps.len()), (1, 4));
    }

    #[test]
    fn a_stack_never_takes_a_need_out_of_the_plan() {
        let plans = plans("- [ ] **Y. y.**\n- [ ] **X. x.** Needs Y.\n- [ ] **Z. z.** Needs X.\n");
        let named = |id: &str, mr: QueueMr| saying(&format!("Plan: {PATH}#{id}"), mr);
        let found = tracks(&plans, vec![named("Z", mr(1, "nina", "z", "main")), named("Y", mr(2, "nina", "y", "z"))]);
        let x = found[0].steps.iter().find(|step| step.id.0 == "X").unwrap();
        assert_eq!((x.needs.len(), x.stage), (1, Stage::Waits));
    }

    #[test]
    fn nothing_can_start_while_the_open_mrs_are_unknown() {
        let sections = Sections { lacks_open: true, ..Sections::default() };
        let found = from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), Some(&fork()));
        assert_eq!((found.len(), can_start(&found)), (1, vec![]));
    }

    #[test]
    fn a_queue_of_every_project_does_not_tell_how_far_a_plan_went() {
        assert!(fork().is_told_by(Some(&"acme/widgets".into())));
        assert!(!fork().is_told_by(None) && !fork().is_told_by(Some(&"acme/gadgets".into())));
    }

    #[test]
    fn a_plan_nobody_works_on_is_a_track_only_with_an_open_mr() {
        let idle = |plans: Plans| Plans { plans: plans.plans.into_iter().map(|plan| plan.with_my_change(false)).collect(), ..plans };
        assert_eq!(tracks(&idle(fork()), vec![]).len(), 0);
        assert_eq!(tracks(&idle(fork()), vec![saying(PATH, mr(42, "nina", "x", "main"))]).len(), 1);
        assert_eq!(tracks(&plans("- [x] **A. Job.**\n"), vec![]).len(), 0, "all merged");
    }

    #[test]
    fn a_brief_says_all_a_builder_needs_and_links_their_mr_back() {
        let plans = plans(
            "- [ ] **A. Job.** Own one export (D1). Done when: it resumes.\n\n## Decisions\n\n- **D1. CSV only.** Excel opens it.\n\n## Out of scope\n\n- Zip files.\n",
        );
        let found = tracks(&plans, vec![]);
        insta::assert_snapshot!(found[0].brief(&found[0].steps[0]).unwrap());
    }
}

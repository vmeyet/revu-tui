//! Plans joined with the MRs of the queue: which MR does which step, and the facts that say so.
use super::guess::{self, Authors, Guess, Unplaced};
use super::links::{Claim, LinkedPlan, PlanLinks, Share, once_each};
use super::order::StepNeed;
use super::plan::{PartMr, PartPlace, PartWork, PartsDone, Plan, PlanSignature, StepNotes, WrittenMr};
use super::record::{Branches, History};
use super::{MatchedBy, Member, Outline, OutlineStep, Role, StepId, TrackId, order, stack};
use crate::forge::{Hosts, MrKey, MrState, ProjectPath, QueueMr};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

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

    pub(super) fn id_of(&self, plan: &Plan) -> TrackId {
        TrackId::Plan { project: self.project.clone(), path: plan.notes.path.clone() }
    }

    pub(super) fn ids(&self) -> BTreeSet<TrackId> {
        self.plans.iter().map(|plan| self.id_of(plan)).collect()
    }

    /// What each plan says; `None` when two say the same, as nothing tells them apart.
    pub(super) fn signatures(&self) -> BTreeMap<TrackId, Option<PlanSignature>> {
        let is_alone = |signature: &PlanSignature| self.plans.iter().filter(|plan| plan.signature == *signature).count() == 1;
        self.plans.iter().map(|plan| (self.id_of(plan), Some(plan.signature.clone()).filter(is_alone))).collect()
    }

    pub(super) fn changed_by_me_lately(&self) -> BTreeSet<TrackId> {
        self.plans.iter().filter(|plan| plan.my_part.changed_lately).map(|plan| self.id_of(plan)).collect()
    }
}

pub(super) struct Planned<'a> {
    pub(super) outlines: Vec<Outline>,
    /// The MRs in no plan.
    pub(super) others: Vec<&'a QueueMr>,
}

/// A step an MR does, by the place of its plan in `Plans`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ClaimIn {
    plan: usize,
    claim: Claim,
}

/// Where an MR goes in a plan.
#[derive(Clone, Debug)]
struct Place {
    plan: usize,
    work: Work,
    matched_by: MatchedBy,
}

impl Place {
    /// It does every step `added` does, whole, or like it none of them.
    fn does_the_steps_of(&self, added: &Self) -> bool {
        self.plan == added.plan
            && match (&self.work, &added.work) {
                (Work::Steps(own), Work::Steps(added)) => added.iter().all(|claim| own.contains(claim)),
                (Work::Own(_), Work::Own(_)) => true,
                _ => false,
            }
    }
}

#[derive(Clone, Debug)]
enum Work {
    /// It does these steps of the plan.
    Steps(Vec<Claim>),
    /// It is a step of its own, which the plan does not list.
    Own(Role),
}

/// One outline per plan that has an MR, or that has work left and is mine and changed lately, or has an answer of the reader. Without `looks_for_guesses`, none has a guess.
pub(super) fn outlines<'a>(
    plans: &Plans,
    rows: &[&'a QueueMr],
    history: &History<'_>,
    branches: &Branches<'_>,
    hosts: &Hosts,
    looks_for_guesses: bool,
) -> Planned<'a> {
    let index = Index::new(plans, hosts, history);
    let below: Vec<Option<usize>> =
        history.parents(rows).into_iter().map(|below| below.filter(|&below| !stack::is_long_lived(rows[below]))).collect();
    let places = with_stacked(rows.iter().map(|mr| index.place(mr)).collect(), &below);
    let mut members: Vec<Vec<usize>> = vec![vec![]; plans.plans.len()];
    for (row, place) in places.iter().enumerate() {
        if let Some(place) = place {
            members[place.plan].push(row);
        }
    }
    let authors = Authors::of_mrs(rows.iter().zip(&places).filter_map(|(mr, place)| Some((*mr, place.as_ref()?.plan))));
    let unplaced = if looks_for_guesses { index.unplaced(rows, &places, &below, history) } else { vec![] };
    let guesses = guess::guesses(plans, &unplaced, &authors, history);
    let merged_into = merged_into(rows, &places, history);
    let placed = PlacedMrs { rows, history, branches, below: &below, places: &places, hosts, plans: &plans.plans, merged_into };
    let tracked = plans.plans.iter().zip(&members).zip(guesses).filter(|((plan, members), _)| {
        !members.is_empty() || plan.is_going_on_for_me() || (plan.has_work_left() && history.choices_of(&plans.id_of(plan)).is_some())
    });
    Planned {
        outlines: tracked.map(|((plan, members), guesses)| placed.outline(plans, plan, members, guesses)).collect(),
        others: rows.iter().zip(&places).filter(|(_, place)| place.is_none()).map(|(mr, _)| *mr).collect(),
    }
}

/// `places` with the MRs stacked with a plan's MR: the ones under it are done before, the others beside.
fn with_stacked(places: Vec<Option<Place>>, below: &[Option<usize>]) -> Vec<Option<Place>> {
    with_ones_above(with_ones_below(places, below), below)
}

fn stacked(plan: usize, role: Role) -> Place {
    Place { plan, work: Work::Own(role), matched_by: MatchedBy::Stack }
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
struct PlacedMrs<'b, 'a> {
    rows: &'b [&'a QueueMr],
    history: &'b History<'b>,
    branches: &'b Branches<'b>,
    below: &'b [Option<usize>],
    places: &'b [Option<Place>],
    hosts: &'b Hosts,
    plans: &'b [Plan],
    merged_into: MergedInto<'b>,
}

/// The whole steps merged into each branch: its name, then the plan and the step by their places.
type MergedInto<'b> = HashSet<(&'b str, usize, usize)>;

fn merged_into<'b>(rows: &'b [&QueueMr], places: &[Option<Place>], history: &History<'_>) -> MergedInto<'b> {
    let merged = rows.iter().zip(places).filter(|(mr, _)| history.is_merged(mr));
    let steps = merged.filter_map(|(mr, place)| match place {
        Some(Place { plan, work: Work::Steps(claims), .. }) => Some((mr.target_branch.as_str(), *plan, claims)),
        _ => None,
    });
    let whole = steps.flat_map(|(branch, plan, claims)| {
        claims.iter().filter(|claim| claim.share == Share::Whole).map(move |claim| (branch, plan, claim.step))
    });
    whole.collect()
}

impl PlacedMrs<'_, '_> {
    /// `plan` with the MRs at `members`: its own steps, then the ones it does not list.
    fn outline(&self, plans: &Plans, plan: &Plan, members: &[usize], guesses: Vec<Guess>) -> Outline {
        let parts = PartsDone::new(plan, &self.part_work(members));
        let mut steps: Vec<OutlineStep> = (0..plan.steps.len()).map(|at| listed(plan, &parts, at)).collect();
        for &row in members {
            let Some(place) = &self.places[row] else { continue };
            let member = Member {
                mr: self.rows[row].clone(),
                state: self.history.state_of(self.rows[row]),
                matched_by: place.matched_by,
                share: Share::Whole,
                builds_on: self.below[row].map(|below| self.rows[below].key()),
                waits_for: self.waits_for(row, place, &parts),
            };
            match &place.work {
                Work::Steps(claims) => {
                    for claim in claims {
                        steps[claim.step].mrs.push(Member { share: claim.share.clone(), ..member.clone() });
                    }
                }
                Work::Own(role) => {
                    let id = StepId::of_mr(self.rows[row], self.hosts);
                    steps.push(OutlineStep { role: *role, ..OutlineStep::of_mr(id, member, None) });
                }
            }
        }
        Outline {
            id: plans.id_of(plan),
            name: plan.notes.name.clone(),
            project: plans.project.clone(),
            steps: order::steps_after_needs(steps, &self.stacked_needs(plan, members)),
            plan: Some(plan.notes.clone()),
            has_needs: plan.has_needs,
            is_plan_by_me: plan.is_by_me(),
            guesses,
        }
    }

    fn part_work(&self, members: &[usize]) -> PartWork {
        let has_merged = |mr: &QueueMr| self.history.is_merged(mr);
        let is_off_main = |mr: &QueueMr| self.branches.is_below_an_open_one(mr);
        let on_main = self.parts_claimed(members, |mr| has_merged(mr) && !is_off_main(mr));
        let off_main = self.parts_claimed(members, |mr| has_merged(mr) && is_off_main(mr));
        let open = self.parts_claimed(members, |mr| self.history.state_of(mr) == MrState::Open);
        PartWork { merged: &on_main - &off_main, open }
    }

    /// The parts done by the MRs at `members` that are `wanted`.
    fn parts_claimed(&self, members: &[usize], wanted: impl Fn(&QueueMr) -> bool) -> HashSet<PartPlace> {
        let places = members.iter().filter(|&&row| wanted(self.rows[row])).filter_map(|&row| self.places[row].as_ref());
        let claims = places.flat_map(|place| if let Work::Steps(claims) = &place.work { claims.as_slice() } else { &[] });
        claims.flat_map(|claim| claim.share.parts().into_iter().flatten().map(|&part| PartPlace { step: claim.step, part })).collect()
    }

    /// What must merge before the MR at `row`.
    fn waits_for(&self, row: usize, place: &Place, parts: &PartsDone<'_>) -> Vec<StepId> {
        let own: Vec<usize> = match &place.work {
            Work::Steps(claims) => claims.iter().map(|claim| claim.step).collect(),
            Work::Own(_) => vec![],
        };
        let branch = self.rows[row].source_branch.as_str();
        let steps = &self.plans[place.plan].steps;
        let has_merged = |need: &StepId| {
            steps.iter().position(|step| step.id == *need).is_some_and(|step| self.merged_into.contains(&(branch, place.plan, step)))
        };
        let is_left = |need: &StepId| own.iter().all(|&step| steps[step].id != *need) && !has_merged(need);
        let needs = own.iter().flat_map(|&step| parts.needs_of(step)).filter(is_left);
        self.targeted(row, place).into_iter().chain(needs).collect()
    }

    /// The open MR that the one at `row` targets, by the name the reader finds it under.
    fn targeted(&self, row: usize, place: &Place) -> Option<StepId> {
        let below = self.below[row].filter(|&below| !self.history.is_merged(self.rows[below]))?;
        let step = match (&self.places[below], &place.work) {
            (Some(Place { plan, work: Work::Steps(steps), .. }), Work::Steps(own)) if *plan == place.plan => {
                steps.iter().find(|claim| own.iter().all(|own| own.step != claim.step))
            }
            (Some(Place { plan, work: Work::Steps(steps), .. }), Work::Own(_)) if *plan == place.plan => steps.first(),
            _ => None,
        };
        let named = step.map(|claim| self.plans[place.plan].steps[claim.step].id.clone());
        Some(named.unwrap_or_else(|| StepId::of_mr(self.rows[below], self.hosts)))
    }

    /// Which step builds on which, as the MRs at `members` target each other.
    fn stacked_needs(&self, plan: &Plan, members: &[usize]) -> Vec<StepNeed> {
        let ids = |row: usize| match &self.places[row].as_ref()?.work {
            Work::Steps(claims) => Some(claims.iter().map(|claim| plan.steps[claim.step].id.clone()).collect()),
            Work::Own(_) => Some(vec![StepId::of_mr(self.rows[row], self.hosts)]),
        };
        let plan_of = |row: usize| self.places[row].as_ref().map(|place| place.plan);
        let mut needs = vec![];
        for &row in members {
            let below = self.below[row].filter(|&below| plan_of(below) == plan_of(row));
            let (own, below): (Vec<StepId>, Vec<StepId>) = (ids(row).unwrap_or_default(), below.and_then(ids).unwrap_or_default());
            needs.extend(own.iter().filter_map(|own| below.first().map(|below| StepNeed { step: own.clone(), needed: below.clone() })));
        }
        needs
    }
}

/// The step of `plan` at `at`, with no MR yet, and what `parts` say of it.
fn listed(plan: &Plan, parts: &PartsDone<'_>, at: usize) -> OutlineStep {
    let step = &plan.steps[at];
    let next = parts.next_part_of(at);
    OutlineStep {
        id: step.id.clone(),
        name: step.name.clone(),
        role: step.role,
        needs: parts.all_needs_of(at, &next),
        mrs: vec![],
        parts: parts.count_of(at),
        notes: Some(StepNotes { blocker: step.notes.blocker.clone().or(next.blocker), ..step.notes.clone() }),
    }
}

/// Every way an MR names a step, looked up at once.
struct Index<'p> {
    plans: &'p Plans,
    hosts: &'p Hosts,
    links: PlanLinks<'p>,
    by_reference: HashMap<String, Vec<ClaimIn>>,
    /// `export-c`, in lower case.
    by_branch: HashMap<String, Vec<ClaimIn>>,
    /// Where the reader put an MR, by the place of its plan.
    added: HashMap<&'p MrKey, (usize, &'p StepId)>,
}

impl<'p> Index<'p> {
    fn new(plans: &'p Plans, hosts: &'p Hosts, history: &'p History<'_>) -> Self {
        let former_paths = |(at, plan)| history.former_paths_of(&plans.id_of(plan)).map(move |path| (path, at));
        let links = PlanLinks::new(&plans.plans, plans.plans.iter().enumerate().flat_map(former_paths));
        let mut index = Self { plans, hosts, links, by_reference: HashMap::new(), by_branch: HashMap::new(), added: HashMap::new() };
        for (plan, read) in plans.plans.iter().enumerate() {
            for (mr, step) in history.added_to(&plans.id_of(read)) {
                index.added.entry(mr).or_insert((plan, step));
            }
            for (step, listed) in read.steps.iter().enumerate() {
                let claim = |share: Share| ClaimIn { plan, claim: Claim { step, share } };
                let of_part = |PartMr { part, mr }: &'p PartMr| (mr, claim(Share::Parts(vec![*part])));
                let written = listed.mrs.iter().map(|mr| (mr, claim(Share::Whole))).chain(listed.part_mrs.iter().map(of_part));
                for (reference, claim) in written.filter_map(|(mr, claim)| Some((reference(mr, &plans.project, hosts)?, claim))) {
                    index.by_reference.entry(reference).or_default().push(claim);
                }
                for slug in read.slugs() {
                    index.by_branch.entry(format!("{slug}-{}", listed.id).to_lowercase()).or_default().push(claim(Share::Whole));
                }
            }
        }
        index
    }

    /// Where the reader put `mr`, unless a fact says that step too: only a fact is still there once the reader changes their mind.
    fn place(&self, mr: &QueueMr) -> Option<Place> {
        if !self.is_here(mr) {
            return None;
        }
        let by_facts = self.place_by_facts(mr);
        let Some((plan, step)) = self.added.get(&mr.key()) else { return by_facts };
        let added = self.on_added_step(*plan, step);
        Some(by_facts.filter(|fact| fact.does_the_steps_of(&added)).unwrap_or(added))
    }

    /// The plan `mr` names in its description comes first; a step is the one it links there, else the one that writes its
    /// number, else the one its branch ends with.
    fn place_by_facts(&self, mr: &QueueMr) -> Option<Place> {
        let linked = self.links.read(&mr.description, &mr.web_url);
        let named = linked.as_ref().map(|linked| linked.plan);
        let written = self.by_reference.get(&self.hosts.reference(&mr.key()));
        let branch = mr.source_branch.rsplit('/').next().unwrap_or_default().to_lowercase();
        on_linked_steps(linked)
            .or_else(|| on_steps(written?, named, MatchedBy::Plan))
            .or_else(|| on_steps(self.by_branch.get(&branch)?, named, MatchedBy::Branch))
            .or_else(|| Some(Place { plan: named?, work: Work::Own(Role::Beside), matched_by: MatchedBy::Description }))
    }

    fn is_here(&self, mr: &QueueMr) -> bool {
        mr.host.is_main() && is_same(&mr.project, &self.plans.project)
    }

    /// Beside the others once the plan no longer lists `step`.
    fn on_added_step(&self, plan: usize, step: &StepId) -> Place {
        let step = self.plans.plans[plan].steps.iter().position(|listed| listed.id == *step);
        let work = step.map_or(Work::Own(Role::Beside), |step| Work::Steps(vec![Claim { step, share: Share::Whole }]));
        Place { plan, work, matched_by: MatchedBy::Reader }
    }

    /// The open MRs in no step, of a plan nor of a stack; one that names a plan and no step of it says which plan.
    fn unplaced<'a>(
        &self,
        rows: &[&'a QueueMr],
        places: &[Option<Place>],
        below: &[Option<usize>],
        history: &History<'_>,
    ) -> Vec<Unplaced<'a>> {
        let has_one_above: HashSet<usize> = below.iter().flatten().copied().collect();
        let named_plan = |row: usize| match &places[row] {
            None if below[row].is_none() && !has_one_above.contains(&row) => Some(None),
            Some(Place { plan, work: Work::Own(_), matched_by: MatchedBy::Description }) => Some(Some(*plan)),
            _ => None,
        };
        let open = rows.iter().enumerate().filter(|(_, mr)| history.state_of(mr) == MrState::Open && self.is_here(mr));
        open.filter_map(|(row, mr)| Some(Unplaced { mr, named_plan: named_plan(row)? })).collect()
    }
}

fn on_linked_steps(linked: Option<LinkedPlan>) -> Option<Place> {
    let LinkedPlan { plan, claims } = linked.filter(|linked| !linked.claims.is_empty())?;
    Some(Place { plan, work: Work::Steps(claims), matched_by: MatchedBy::Description })
}

/// On the steps of `found`, those of the plan `named` when there is one; `None` when they are of several plans.
fn on_steps(found: &[ClaimIn], named: Option<usize>, matched_by: MatchedBy) -> Option<Place> {
    let fitting: Vec<&ClaimIn> = found.iter().filter(|found| named.is_none_or(|plan| plan == found.plan)).collect();
    let plan = fitting.first()?.plan;
    let is_of_one = fitting.iter().all(|found| found.plan == plan);
    is_of_one.then(|| Place { plan, work: Work::Steps(once_each(fitting.iter().map(|found| found.claim.clone()))), matched_by })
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
    use super::super::fixture::{self, mr};
    use super::super::{Drift, Memory, MyPart, Stage, Track, can_start, waits_on_me};
    use super::*;
    use crate::forge::{Sections, Where};

    const PATH: &str = "docs/plans/export-plan.md";

    fn plans(steps: &str) -> Plans {
        let plan = Plan::parse(PATH, &format!("# Export\n\n## Goal\n\nNo timeout.\n\n## Steps\n\n{steps}")).unwrap();
        Plans { project: "acme/widgets".into(), plans: vec![plan.of_mine()] }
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
        fixture::tracks(&sections, Some(plans), &Memory::default())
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
    fn an_mr_joins_the_step_its_description_links() {
        assert_eq!(place(&fork(), &format!("Plan: {PATH}#C"), "feat/export-b"), "C by Description", "before its branch");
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
    fn a_branch_that_fits_two_plans_joins_neither() {
        let read = |path: &str| Plan::parse(path, "## Steps\n- [ ] **C. a.**").unwrap();
        let two = Plans { project: "acme/widgets".into(), plans: vec![read("docs/plans/a/export.md"), read("docs/plans/b/export.md")] };
        assert_eq!(place(&two, "", "feat/export-c"), "");
        assert_eq!(place(&two, "docs/plans/b/export.md", "feat/export-c"), "C by Branch");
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
        let startable: Vec<_> = can_start(&found).iter().map(|startable| (startable.step.id.0.clone(), startable.step.frees)).collect();
        assert_eq!(startable, [("B".to_owned(), 1), ("C".to_owned(), 1)]);
    }

    proptest::proptest! {
        #[test]
        fn a_step_counts_the_steps_it_frees_as_it_lists_them(
            steps in proptest::collection::vec((proptest::bool::ANY, proptest::collection::vec(0_usize..90, 0..4)), 1..90),
        ) {
            let needs = |needs: &[usize]| needs.iter().filter(|&&need| need < steps.len()).map(|need| format!("A{need}")).collect::<Vec<_>>();
            let line = |(at, (is_ticked, needed)): (usize, &(bool, Vec<usize>))| {
                let (tick, needs) = (if *is_ticked { "x" } else { " " }, needs(needed).join(", "));
                format!("- [{tick}] **A{at}. a.** {}\n", if needs.is_empty() { String::new() } else { format!("Needs {needs}.") })
            };
            let text: String = steps.iter().enumerate().map(line).collect();
            for track in tracks(&plans(&text), vec![]) {
                for step in &track.steps {
                    proptest::prop_assert_eq!(step.frees, track.freed_by(step).len());
                }
            }
        }
    }

    #[test]
    fn a_plan_that_writes_no_needs_offers_its_first_step_left_and_frees_nothing() {
        let found = tracks(&plans("- [x] One\n- [ ] Two\n- [ ] Three\n\n## Follow-ups\n\n- [ ] Later\n"), vec![]);
        let expected = [("1", Stage::Merged), ("2", Stage::CanStart), ("3", Stage::Waits), ("+1", Stage::Waits)];
        assert_eq!(stages(&found[0]), expected.map(|(id, stage)| (id.to_owned(), stage)));
        assert!(found[0].steps.iter().all(|step| step.frees == 0));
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

    /// The steps with an MR.
    fn started(plans: &Plans, mrs: Vec<QueueMr>) -> Vec<String> {
        let tracks = tracks(plans, mrs);
        tracks[0].steps.iter().filter(|step| !step.mrs.is_empty()).map(|step| step.id.to_string()).collect()
    }

    #[test]
    fn an_mr_that_does_two_steps_starts_both_and_waits_on_me_once() {
        let mr = || mergeable(&format!("Plan: {PATH}#B, C"), mr(42, "nina", "x", "main"));
        assert_eq!(started(&fork(), vec![mr()]), ["B", "C"]);
        assert_eq!(waits_on_me(&tracks(&fork(), vec![mr()])).len(), 1);
    }

    #[test]
    fn another_mr_of_a_step_waits_on_me_beside_the_one_that_does_two_steps() {
        let failed = |id: &str| QueueMr {
            pipeline: Some(crate::forge::PipelineStatus::Failed),
            ..saying(&format!("Plan: {PATH}#{id}"), mr(2, "nina", "y", "main"))
        };
        for (id, expected) in [("B", [("C", 1), ("B", 2)]), ("C", [("B", 1), ("C", 2)]), ("B, C", [("B", 1), ("C", 2)])] {
            let both = mergeable(&format!("Plan: {PATH}#B, C"), mr(1, "nina", "x", "main"));
            let found = tracks(&fork(), vec![both, failed(id)]);
            let on_me: Vec<_> =
                waits_on_me(&found).iter().map(|waiting| (waiting.step.id.0.as_str(), waiting.turn.mr.as_ref().unwrap().number)).collect();
            assert_eq!(on_me, expected, "{id}");
        }
    }

    #[test]
    fn a_step_keeps_the_mr_that_waits_on_me_when_its_other_one_waits_on_someone_else() {
        let both = mergeable(&format!("Plan: {PATH}#B, C"), mr(1, "nina", "x", "main"));
        let found = tracks(&fork(), vec![both, saying(&format!("Plan: {PATH}#C"), mr(2, "omar", "y", "main"))]);
        assert_eq!(found[0].steps[2].turn.as_ref().and_then(|turn| turn.mr.as_ref()).map(|mr| mr.number), Some(1));
    }

    #[test]
    fn the_line_of_a_brief_is_read_back_whatever_the_path() {
        for path in ["docs/plans/bulk export.md", "docs/plans/export(v2).md", "docs/plans/a:b.md", "docs/plans/bob's.md"] {
            let plan = Plan::parse(path, "## Steps\n- [ ] **A. Job.**\n").unwrap().of_mine();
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
    fn a_stack_through_an_mr_no_step_lists_takes_no_need_out_of_the_plan_either() {
        let plans = plans("- [ ] **Y. y.**\n- [ ] **X. x.** Needs Y.\n- [ ] **Z. z.** Needs X.\n");
        let named = |id: &str, mr: QueueMr| saying(&format!("Plan: {PATH}#{id}"), mr);
        let mrs = vec![named("Y", mr(3, "nina", "y", "mid")), mr(2, "nina", "mid", "z"), named("Z", mr(1, "nina", "z", "main"))];
        assert_eq!(can_start(&tracks(&plans, mrs)), []);
    }

    fn mergeable(description: &str, mr: QueueMr) -> QueueMr {
        fixture::mergeable(saying(description, mr))
    }

    /// Why each MR with a step of the first track moves or not.
    fn whys(plans: &Plans, mrs: Vec<QueueMr>) -> Vec<String> {
        let tracks = tracks(plans, mrs);
        tracks.iter().flat_map(|track| &track.steps).filter_map(|step| Some(format!("{}: {}", step.id, step.turn.as_ref()?.why))).collect()
    }

    #[test]
    fn an_mr_that_does_two_steps_waits_for_what_either_needs_and_never_for_itself() {
        let stacked = vec![saying("", mr(1, "nina", "low", "main")), mergeable(&format!("Plan: {PATH}#B, C"), mr(2, "nina", "x", "low"))];
        assert_eq!(whys(&fork(), stacked)[1..], ["B: it can merge, after !1", "C: it can merge, after !1"]);
        let half = mergeable(&format!("Plan: {PATH}#B, D"), mr(2, "nina", "x", "main"));
        assert_eq!(whys(&fork(), vec![half]), ["B: it can merge, after C", "D: it can merge, after C"]);
        let whole = mergeable(&format!("Plan: {PATH}#B, C, D"), mr(2, "nina", "x", "main"));
        assert_eq!(whys(&fork(), vec![whole])[0], "B: it can merge");
    }

    #[test]
    fn an_mr_waits_for_what_it_targets_and_not_for_what_another_mr_of_its_step_does() {
        let named = |id: &str, mr: QueueMr| mergeable(&format!("Plan: {PATH}#{id}"), mr);
        let mrs = vec![named("B", mr(1, "nina", "x", "main")), named("C", mr(2, "nina", "y", "main")), named("B", mr(3, "nina", "z", "y"))];
        let found = tracks(&fork(), mrs);
        let on_me: Vec<_> = waits_on_me(&found).iter().map(|waiting| waiting.turn.mr.as_ref().unwrap().number).collect();
        assert_eq!(on_me, [2, 1], "!3 waits for !2, and !1 for nothing");
    }

    #[test]
    fn an_mr_on_top_of_one_of_another_plan_waits_for_it() {
        let read = |path: &str| Plan::parse(path, "## Steps\n- [ ] **C. a.**").unwrap();
        let two = Plans { project: "acme/widgets".into(), plans: vec![read("docs/plans/a.md"), read("docs/plans/b.md")] };
        let mrs = vec![
            saying("Plan: docs/plans/a.md#C", mr(1, "nina", "low", "main")),
            mergeable("Plan: docs/plans/b.md#C", mr(2, "nina", "x", "low")),
        ];
        assert!(whys(&two, mrs).contains(&"C: it can merge, after !1".to_owned()));
    }

    #[test]
    fn an_mr_the_plan_writes_on_two_steps_starts_both() {
        let plans = plans("- [ ] **B. Rows.** !42\n- [ ] **C. Bar.** !42\n");
        assert_eq!(started(&plans, vec![mr(42, "nina", "x", "main")]), ["B", "C"]);
    }

    #[test]
    fn nothing_can_start_while_the_open_mrs_are_unknown() {
        for sections in [Sections { lacks_open: true, ..Sections::default() }, Sections { cuts_open: true, ..Sections::default() }] {
            let found = fixture::tracks(&sections, Some(&fork()), &Memory::default());
            assert_eq!((found.len(), can_start(&found)), (1, vec![]));
            assert_eq!(found[0].reason(&found[0].steps[1]), "revu did not read every open MR, so somebody may have started it");
        }
    }

    #[test]
    fn a_queue_of_every_project_does_not_tell_how_far_a_plan_went() {
        assert!(fork().is_told_by(Some(&"acme/widgets".into())));
        assert!(!fork().is_told_by(None) && !fork().is_told_by(Some(&"acme/gadgets".into())));
    }

    #[test]
    fn a_plan_nobody_works_on_is_a_track_only_with_an_open_mr() {
        let idle =
            |plans: Plans| Plans { plans: plans.plans.into_iter().map(|plan| plan.with_my_part(MyPart::default())).collect(), ..plans };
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

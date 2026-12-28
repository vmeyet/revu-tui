//! What the memory of tracks keeps, hides and forgets.
mod flow;
mod matching;
mod moved;
mod page_place;

use super::*;
use crate::forge::MergeVerdict;
use crate::track::fixture::{self, mr, today};
use crate::track::{Choice, Drift, MyPart, Plan, Plans, Stage, TrackField, TrackText};

const PATH: &str = "docs/plans/export-plan.md";
const MOVED: &str = "docs/plans/done/export-plan.md";

fn plan() -> Plans {
    let plan = Plan::parse(PATH, "## Steps\n- [ ] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n").unwrap();
    Plans { project: "acme/widgets".into(), plans: vec![plan.of_mine()] }
}

/// The MR of step A of `plan`, and the one of step B.
fn of_plan() -> [QueueMr; 2] {
    [("A", 1), ("B", 2)].map(|(step, number)| QueueMr {
        description: format!("Plan: {PATH}#{step}"),
        ..mr(number, "nina", &format!("export-{number}"), "main")
    })
}

/// `!1`, and `!2` that builds on it.
fn stack() -> [QueueMr; 2] {
    [mr(1, "nina", "pdf-1", "main"), mr(2, "nina", "pdf-2", "pdf-1")]
}

fn open(mrs: impl Into<Vec<QueueMr>>) -> Sections {
    Sections { mine: mrs.into(), ..Sections::default() }
}

fn found(mr: &QueueMr, state: MrState) -> FoundMr {
    FoundMr { mr: mr.clone(), state }
}

fn numbers(keys: &[MrKey]) -> Vec<u64> {
    keys.iter().map(|key| key.number).collect()
}

fn tracks(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<Track> {
    fixture::tracks(sections, plans, memory)
}

/// The memory once `sections` landed, over no track, and the tracks were built.
fn landed(memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
    landed_over(&[], memory, sections, plans)
}

fn landed_over(shown: &[Track], memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
    seen(memory.after_queue(sections, shown), sections, plans)
}

/// `memory` with the tracks built from it.
fn seen(memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
    match memory.new_sighting(&tracks(&memory, sections, plans), sections, plans, today()) {
        Some(sighting) => memory.with_sighting(&sighting),
        None => memory,
    }
}

/// The ids of the tracks, each with its MRs.
fn kept(memory: &Memory) -> Vec<(String, Vec<u64>)> {
    let numbers = |record: &Record| record.members.iter().map(|member| member.mr.number).collect();
    memory.records.0.iter().map(|record| (record.id.to_string(), numbers(record))).collect()
}

fn stages(tracks: &[Track]) -> Vec<(String, Stage)> {
    tracks.iter().flat_map(|track| &track.steps).map(|step| (step.id.to_string(), step.stage)).collect()
}

#[test]
fn a_stack_whose_base_merged_stays_one_track_under_the_same_id() {
    let [base, top] = stack();
    let before = landed(Memory::default(), &open(stack()), None);
    let left = open([QueueMr { target_branch: "main".into(), ..top }]);
    let memory = landed(before.with_found(vec![found(&base, MrState::Merged)]), &left, None);
    let found = tracks(&memory, &left, None);
    assert_eq!(stages(&found), [("!1".into(), Stage::Merged), ("!2".into(), Stage::InReview)]);
    assert_eq!((found[0].id.to_string().as_str(), found[0].progress().as_str()), ("acme/widgets!1", "1 of 2 merged"));
    assert_eq!(kept(&memory), [("acme/widgets!1".to_owned(), vec![1, 2])]);
}

#[test]
fn a_step_whose_mr_merged_is_merged_though_the_plan_does_not_tick_it() {
    let [a, _] = of_plan();
    let before = landed(Memory::default(), &open([a.clone()]), Some(&plan()));
    let memory = before.with_found(vec![found(&a, MrState::Merged)]);
    let found = tracks(&memory, &open([]), Some(&plan()));
    assert_eq!(stages(&found), [("A".into(), Stage::Merged), ("B".into(), Stage::CanStart)]);
    assert_eq!((found[0].steps[0].drift, found[0].steps[1].drift), (Some(Drift::MergedNotTicked), None));
    assert_eq!(found[0].steps[0].next_mr().map(QueueMr::key), Some(a.key()), "it can still be opened");
}

#[test]
fn only_the_mrs_of_tracks_that_left_are_asked_about() {
    let lone = mr(9, "nina", "fix", "main");
    let [base, top] = stack();
    let memory = landed(Memory::default(), &open([base, top.clone(), lone]), None);
    assert_eq!(numbers(&memory.unlisted(&open([top])).to_ask), [1]);
}

#[test]
fn a_merged_mr_is_asked_about_once_and_an_open_one_past_the_end_of_the_queue_each_time() {
    let [base, top] = stack();
    let memory = landed(Memory::default(), &open(stack()), None);
    let memory = memory.with_found(vec![found(&base, MrState::Merged), found(&top, MrState::Open)]);
    assert_eq!(numbers(&memory.unlisted(&open([])).to_ask), [2]);
    assert_eq!(stages(&tracks(&memory, &open([]), None)), [("!1".into(), Stage::Merged), ("!2".into(), Stage::InReview)]);
}

#[test]
fn no_mr_left_a_queue_whose_open_mrs_did_not_load() {
    let memory = landed(Memory::default(), &open(stack()), None);
    assert_eq!(memory.unlisted(&Sections { lacks_open: true, ..open([]) }).to_ask, []);
}

#[test]
fn a_stack_shows_as_before_until_the_forge_says_where_its_mr_went() {
    let [base, top] = stack();
    let sections = open(stack());
    let before = landed(Memory::default(), &sections, None);
    let left = open([QueueMr { target_branch: "main".into(), ..top }]);
    let shown = tracks(&before, &sections, None);
    let after = landed_over(&shown, before.clone(), &left, None);
    assert_eq!((kept(&after), numbers(&after.unlisted(&left).to_ask)), (kept(&before), vec![1]));
    assert_eq!(stages(&tracks(&after, &left, None)), stages(&shown));
    let answered = seen(after.with_found(vec![found(&base, MrState::Merged)]), &left, None);
    assert_eq!((kept(&answered), stages(&tracks(&answered, &left, None))[0].1), (kept(&before), Stage::Merged));
}

#[test]
fn a_stack_whose_base_is_unknown_for_a_while_keeps_its_id() {
    let [base, top] = stack();
    let more = mr(3, "nina", "pdf-3", "pdf-2");
    let before = landed(Memory::default(), &open([base.clone(), top.clone(), more.clone()]), None);
    let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
    let cut = landed(before, &left, None);
    assert_eq!(kept(&cut), [("acme/widgets!1".to_owned(), vec![1, 2, 3])]);
    let whole = seen(cut.with_found(vec![found(&base, MrState::Merged)]), &left, None);
    assert_eq!(kept(&whole), [("acme/widgets!1".to_owned(), vec![1, 2, 3])]);
}

#[test]
fn a_closed_mr_leaves_its_track() {
    let [base, top] = stack();
    let left = open([base]);
    let memory = landed(Memory::default(), &open(stack()), None).with_found(vec![found(&top, MrState::Closed)]);
    let memory = seen(memory, &left, None);
    assert_eq!((kept(&memory), tracks(&memory, &left, None)), (vec![("acme/widgets!1".to_owned(), vec![1])], vec![]));
}

#[test]
fn a_plan_keeps_an_mr_seen_while_the_plans_were_not_read() {
    let sections = open([of_plan()[0].clone()]);
    let planned = landed(Memory::default(), &sections, Some(&plan()));
    assert_eq!(kept(&landed(planned.clone(), &sections, None)), kept(&planned));
}

#[test]
fn an_mr_that_leaves_a_plan_for_a_stack_goes_to_the_record_of_the_stack() {
    let [a, _] = of_plan();
    let planned = landed(Memory::default(), &open([a.clone()]), Some(&plan()));
    let above = mr(5, "nina", "more", "export-1");
    let memory = landed(planned, &open([QueueMr { description: String::new(), ..a }, above]), Some(&plan()));
    assert_eq!(kept(&memory), [("acme/widgets!1".to_owned(), vec![1, 5])]);
}

#[test]
fn a_branch_name_used_again_does_not_rewrite_a_merged_stack() {
    let merged = stack().map(|mr| found(&mr, MrState::Merged));
    let merged = landed(Memory::default(), &open(stack()), None).with_found(merged.into());
    let sections = open([mr(50, "nina", "pdf-1", "main")]);
    let memory = seen(merged, &sections, None);
    let found = tracks(&memory, &sections, None);
    assert_eq!((found.len(), found[0].id.to_string().as_str()), (1, "acme/widgets!1"));
    assert_eq!(stages(&found), [step("!1", Stage::Merged), step("!2", Stage::Merged)]);
    assert_eq!(memory.new_sighting(&found, &sections, None, today()), None);
}

#[test]
fn an_mr_reopened_is_open_again() {
    let [_, top] = stack();
    let before = landed(Memory::default(), &open(stack()), None);
    let memory = landed(before.with_found(vec![found(&top, MrState::Closed)]), &open(stack()), None);
    assert_eq!((memory.state_of(&top.key()), kept(&memory)), (None, vec![("acme/widgets!1".to_owned(), vec![1, 2])]));
}

#[test]
fn the_same_queue_again_adds_nothing() {
    let sections = open(stack());
    let memory = landed(Memory::default(), &sections, None);
    assert_eq!(memory.new_sighting(&tracks(&memory, &sections, None), &sections, None, today()), None);
}

#[test]
fn a_sighting_taken_twice_changes_nothing_and_keeps_what_another_revu_wrote() {
    let elsewhere = [mr(7, "lea", "sync-1", "main"), mr(8, "lea", "sync-2", "sync-1")];
    let theirs = landed(Memory::default(), &open(elsewhere), None).records;
    let sections = open(stack());
    let sighting = Memory::default().new_sighting(&tracks(&Memory::default(), &sections, None), &sections, None, today()).unwrap();
    let once = theirs.with_sighting(&sighting);
    let ids: Vec<String> = once.0.iter().map(|record| record.id.to_string()).collect();
    assert_eq!(ids, ["acme/widgets!1", "acme/widgets!7"]);
    assert_eq!(once.clone().with_sighting(&sighting), once);
}

#[test]
fn a_plan_keeps_its_mrs_while_the_plans_are_not_read_yet() {
    let [a, b] = of_plan();
    let stacked = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
    let planned = landed(Memory::default(), &stacked, Some(&plan()));
    assert_eq!(kept(&planned), [(format!("acme/widgets:{PATH}"), vec![1, 2])]);
    assert_eq!(kept(&landed(planned.clone(), &stacked, None)), kept(&planned));
}

#[test]
fn a_stack_that_joins_a_plan_leaves_no_record_behind() {
    let [a, b] = of_plan();
    let stacked = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
    let memory = landed(landed(Memory::default(), &stacked, None), &stacked, Some(&plan()));
    assert_eq!(kept(&memory), [(format!("acme/widgets:{PATH}"), vec![1, 2])]);
}

fn renamed(memory: Memory, sections: &Sections, plans: Option<&Plans>, name: &str) -> Memory {
    let edit = Edit::of_track(&tracks(&memory, sections, plans)[0], TrackField::Name, TrackText::parse(name), today());
    memory.with_edit(&edit)
}

fn names(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<String> {
    tracks(memory, sections, plans).into_iter().map(|track| track.name).collect()
}

#[test]
fn the_name_the_reader_gave_goes_over_the_plans_and_emptying_it_gives_that_back() {
    let sections = open(of_plan());
    let named = renamed(landed(Memory::default(), &sections, Some(&plan())), &sections, Some(&plan()), "Mine");
    assert_eq!(names(&named, &sections, Some(&plan())), ["Mine"]);
    let emptied = renamed(named, &sections, Some(&plan()), " ");
    assert_eq!(names(&emptied, &sections, Some(&plan())), names(&Memory::default(), &sections, Some(&plan())));
}

#[test]
fn a_plan_with_no_mr_keeps_the_name_the_reader_gave_it() {
    let named = renamed(Memory::default(), &open([]), Some(&plan()), "Mine");
    assert_eq!(names(&landed(named, &open([]), Some(&plan())), &open([]), Some(&plan())), ["Mine"]);
}

#[test]
fn a_stack_that_joins_a_plan_brings_the_name_the_reader_gave_it() {
    let [a, b] = of_plan();
    let sections = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
    let named = renamed(landed(Memory::default(), &sections, None), &sections, None, "Mine");
    assert_eq!(names(&named, &sections, Some(&plan())), ["Mine"], "at once");
    let planned = landed(named, &sections, Some(&plan()));
    assert_eq!(names(&planned, &sections, Some(&plan())), ["Mine"], "and once saved");
    assert_eq!(names(&planned, &sections, None), ["Mine"], "and before the plans are read again");
}

#[test]
fn a_name_of_the_plans_own_stays_over_the_one_of_a_stack_that_joins_it() {
    let [a, b] = of_plan();
    let sections = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
    let of_stack = renamed(landed(Memory::default(), &sections, None), &sections, None, "Stack");
    let of_plan = renamed(of_stack, &open([]), Some(&plan()), "Plan");
    assert_eq!(names(&landed(of_plan, &sections, Some(&plan())), &sections, Some(&plan())), ["Plan"]);
}

#[test]
fn a_stack_whose_base_closed_keeps_its_id_and_its_name() {
    let [base, top] = stack();
    let more = mr(3, "nina", "pdf-3", "pdf-2");
    let sections = open([base.clone(), top.clone(), more.clone()]);
    let named = renamed(landed(Memory::default(), &sections, None), &sections, None, "Mine");
    let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
    let memory = seen(named.with_found(vec![found(&base, MrState::Closed)]), &left, None);
    assert_eq!((names(&memory, &left, None), kept(&memory)), (vec!["Mine".to_owned()], vec![("acme/widgets!1".to_owned(), vec![2, 3])]));
}

#[test]
fn a_stack_split_in_two_keeps_its_name_on_the_part_with_its_base() {
    let mrs =
        [mr(1, "nina", "pdf-1", "main"), mr(2, "nina", "pdf-2", "pdf-1"), mr(3, "nina", "pdf-3", "pdf-2"), mr(4, "nina", "pdf-4", "pdf-3")];
    let whole = open(mrs.clone());
    let named = renamed(landed(Memory::default(), &whole, None), &whole, None, "Mine");
    let [one, two, three, four] = mrs;
    let split = open([one, two, QueueMr { target_branch: "main".into(), ..three }, four]);
    let named_mine = |memory: &Memory| names(memory, &split, None).iter().filter(|name| *name == "Mine").count();
    assert_eq!((named_mine(&named), named_mine(&landed(named.clone(), &split, None))), (1, 1));
}

#[test]
fn an_edit_finds_its_track_by_an_mr_when_its_id_changed_meanwhile() {
    let sections = open(stack());
    let memory = landed(Memory::default(), &sections, None);
    let track = Track { id: TrackId::Stack(MrKey::new("acme/widgets", 0)), ..tracks(&memory, &sections, None).remove(0) };
    let edited = memory.with_edit(&Edit::of_track(&track, TrackField::Name, TrackText::parse("Mine"), today()));
    assert_eq!((names(&edited, &sections, None), edited.records.0.len()), (vec!["Mine".to_owned()], 1));
}

#[test]
fn a_track_past_the_most_mrs_it_keeps_forgets_the_oldest() {
    let member = |number: usize| RecordedMr { mr: MrKey::new("acme/widgets", number as u64), builds_on: None };
    let kept = capped((0..MOST_MEMBERS + 2).map(member).collect());
    assert_eq!((kept.len(), kept[0].mr.number), (MOST_MEMBERS, 2));
}

#[test]
fn an_open_mr_that_took_over_the_branch_of_a_merged_one_carries_its_stack() {
    let [base, top] = stack();
    let before = landed(Memory::default(), &open(stack()), None).with_found(vec![found(&base, MrState::Merged)]);
    let again = QueueMr { number: 3, ..base };
    let steps = tracks(&before, &open([again, top]), None).remove(0).steps;
    assert_eq!(steps.iter().find(|step| step.id.to_string() == "!2").unwrap().needs[0].to_string(), "!3");
}

/// The tracks as the ids of their steps, each with its stage.
fn shown(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<Vec<(String, Stage)>> {
    tracks(memory, sections, plans).iter().map(|track| stages(std::slice::from_ref(track))).collect()
}

fn step(id: &str, stage: Stage) -> (String, Stage) {
    (id.to_owned(), stage)
}

#[test]
fn an_mr_merged_into_its_open_parent_stays_in_review_with_it_until_that_one_merges() {
    let [base, top] = stack();
    let more = mr(3, "nina", "pdf-3", "pdf-1");
    let before =
        landed(Memory::default(), &open([base.clone(), top.clone(), QueueMr { target_branch: "pdf-2".into(), ..more.clone() }]), None);
    let left = open([base.clone(), more.clone()]);
    let memory = seen(before.with_found(vec![found(&top, MrState::Merged)]), &left, None);
    assert_eq!(shown(&memory, &left, None), [[step("!1", Stage::InReview), step("!2", Stage::InReview), step("!3", Stage::InReview)]]);
    let track = tracks(&memory, &left, None).remove(0);
    assert_eq!(track.reason(&track.steps[1]), "it merged into a branch whose MR is still open");
    let base_merged = open([QueueMr { target_branch: "main".into(), ..more }]);
    let memory = memory.with_found(vec![found(&base, MrState::Merged)]);
    assert_eq!(shown(&memory, &base_merged, None), [[step("!1", Stage::Merged), step("!2", Stage::Merged), step("!3", Stage::InReview)]]);
}

#[test]
fn a_step_merged_into_an_open_one_frees_nothing_yet() {
    let plans = three_steps();
    let [a, b] = of_plan();
    let b = QueueMr { target_branch: "export-1".into(), ..b };
    let before = landed(Memory::default(), &open([a.clone(), b.clone()]), Some(&plans));
    let memory = before.with_found(vec![found(&b, MrState::Merged)]);
    let found = tracks(&memory, &open([a]), Some(&plans));
    assert_eq!(stages(&found), [step("A", Stage::InReview), step("B", Stage::InReview), step("C", Stage::Waits)]);
    assert_eq!(found[0].steps[1].drift, None, "the plan is right not to tick it");
}

#[test]
fn an_open_mr_taken_off_its_parent_does_not_join_it_again_once_that_merges() {
    let [base, top] = stack();
    let apart = open([base.clone(), QueueMr { target_branch: "main".into(), ..top.clone() }]);
    let memory = landed(landed(Memory::default(), &open(stack()), None), &apart, None);
    assert_eq!(shown(&memory, &apart, None), Vec::<Vec<_>>::new());
    let left = open([QueueMr { target_branch: "main".into(), ..top }]);
    assert_eq!(shown(&memory.with_found(vec![found(&base, MrState::Merged)]), &left, None), Vec::<Vec<_>>::new());
}

#[test]
fn an_old_answer_does_not_open_a_merged_mr_again() {
    let [base, _] = stack();
    let memory = Memory::default().with_found(vec![found(&base, MrState::Merged)]).with_found(vec![found(&base, MrState::Open)]);
    assert_eq!(memory.state_of(&base.key()), Some(MrState::Merged));
}

fn three_steps() -> Plans {
    let text = "## Steps\n- [ ] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Mail.** Needs B.\n";
    Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] }
}

#[test]
fn a_step_merged_into_the_open_branch_of_someone_else_frees_nothing_yet() {
    let [a, b] = of_plan();
    let b = QueueMr { target_branch: "export-1".into(), author: "omar".into(), ..b };
    let before = landed(Memory::default(), &open([a.clone(), b.clone()]), Some(&three_steps()));
    let memory = before.with_found(vec![found(&b, MrState::Merged)]);
    let stages = stages(&tracks(&memory, &open([a]), Some(&three_steps())));
    assert_eq!(stages, [step("A", Stage::InReview), step("B", Stage::InReview), step("C", Stage::Waits)]);
}

#[test]
fn a_step_does_not_wait_for_one_already_merged_into_its_own_branch() {
    let text = "## Steps\n- [ ] **A. Job.** Needs B.\n- [ ] **B. Rows.**\n";
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] };
    let [a, b] = of_plan();
    let a = QueueMr { merge_verdict: MergeVerdict::Mergeable, ..a };
    let b = QueueMr { target_branch: "export-1".into(), ..b };
    let before = landed(Memory::default(), &open([a.clone(), b.clone()]), Some(&plans));
    let memory = before.with_found(vec![found(&b, MrState::Merged)]);
    let track = tracks(&memory, &open([a]), Some(&plans)).remove(0);
    assert_eq!(track.waits_on_me().map(|waiting| waiting.step.id.to_string()).collect::<Vec<_>>(), ["A"]);
}

#[test]
fn a_stack_under_a_plans_mr_hands_its_name_to_the_plan_while_the_plans_are_not_read() {
    let [one, two] = stack();
    let a = QueueMr { description: format!("Plan: {PATH}#A"), ..mr(3, "nina", "export-3", "main") };
    let apart = open([one.clone(), two.clone(), a.clone()]);
    let memory = landed(Memory::default(), &apart, Some(&plan()));
    let of_stack = tracks(&memory, &apart, Some(&plan())).into_iter().find(|track| track.plan.is_none()).unwrap();
    let named = memory.with_edit(&Edit::of_track(&of_stack, TrackField::Name, TrackText::parse("Mine"), today()));
    let joined = open([one, two, QueueMr { target_branch: "pdf-2".into(), ..a }]);
    assert_eq!(names(&landed(named, &joined, None), &joined, Some(&plan())), ["Mine"]);
}

#[test]
fn a_name_given_while_a_stack_was_cut_in_two_stays_once_it_is_whole_again() {
    let [base, top] = stack();
    let more = mr(3, "nina", "pdf-3", "pdf-2");
    let whole = open([base.clone(), top.clone(), more.clone()]);
    let named = renamed(landed(Memory::default(), &whole, None), &whole, None, "Old");
    let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
    let cut = renamed(landed(named, &left, None), &left, None, "New");
    let whole_again = seen(cut.with_found(vec![found(&base, MrState::Merged)]), &left, None);
    assert_eq!(names(&whole_again, &left, None), ["New"]);
}

#[test]
fn a_name_given_before_the_track_was_remembered_follows_its_mrs() {
    let [base, top] = stack();
    let more = mr(3, "nina", "pdf-3", "pdf-2");
    let named = renamed(Memory::default(), &open([base, top.clone(), more.clone()]), None, "Mine");
    let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
    assert_eq!(names(&landed(named, &left, None), &left, None), ["Mine"]);
}

fn days_later(days: i64) -> NaiveDate {
    today() + chrono::TimeDelta::days(days)
}

/// How many tracks show `days` later.
fn shown_after(days: i64, memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> usize {
    memory.without_past(tracks(memory, sections, plans), plans, days_later(days)).len()
}

/// `memory` once a queue was read `days` later.
fn seen_after(days: i64, memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
    let sighting = memory.new_sighting(&tracks(&memory, sections, plans), sections, plans, days_later(days));
    sighting.iter().fold(memory, Memory::with_sighting)
}

fn all_merged(mrs: [QueueMr; 2], plans: Option<&Plans>) -> Memory {
    let merged = mrs.clone().map(|mr| found(&mr, MrState::Merged));
    seen(landed(Memory::default(), &open(mrs), plans).with_found(merged.into()), &open([]), plans)
}

#[test]
fn a_finished_stack_shows_for_seven_days_and_is_forgotten_after_thirty() {
    let memory = all_merged(stack(), None);
    assert_eq!((shown_after(6, &memory, &open([]), None), shown_after(7, &memory, &open([]), None)), (1, 0));
    assert_eq!(memory.records.clone().without_old(days_later(29), |_| false), memory.records);
    assert_eq!(memory.records.without_old(days_later(30), |_| false), Records::default());
}

#[test]
fn a_finished_track_says_the_days_left_before_the_first_rule_that_hides_it() {
    let merged = of_plan().map(|mr| found(&mr, MrState::Merged));
    let left_when_finished_after = |days, my_part| {
        let plans = Plans { plans: vec![plan().plans.remove(0).with_my_part(my_part)], ..plan() };
        let memory = landed(Memory::default(), &open(of_plan()), Some(&plans)).with_found(merged.clone().into());
        let memory = seen_after(days, memory, &open([]), Some(&plans));
        memory.without_past(tracks(&memory, &open([]), Some(&plans)), Some(&plans), days_later(days))[0].finished_days_left
    };
    let (untouched, changed_by_me) = (MyPart::default(), MyPart { wrote_first: true, changed_lately: true });
    assert_eq!([0, 23, 27].map(|days| left_when_finished_after(days, untouched)), [Some(7), Some(7), Some(3)]);
    assert_eq!(left_when_finished_after(27, changed_by_me), Some(7), "the 30 days do not hide it");
}

#[test]
fn an_mr_that_came_back_and_left_again_shows_as_it_last_was() {
    let [base, top] = stack();
    let renamed = QueueMr { title: "feat: a new title".into(), ..base.clone() };
    let first = landed(Memory::default(), &open(stack()), None).with_found(vec![found(&base, MrState::Open)]);
    let (back, left) = (open([renamed.clone(), top.clone()]), open([top]));
    let started = first.over_cached_queue(&back);
    let shown = tracks(&started, &back, None);
    assert_eq!(landed_over(&shown, started, &left, None).unlisted(&left).last_listed, [found(&renamed, MrState::Open)]);
}

#[test]
fn a_finished_track_seen_again_later_still_counts_from_the_first_day() {
    let memory = all_merged(stack(), None);
    let again = tracks(&memory, &open([]), None);
    assert_eq!(memory.new_sighting(&again, &open([]), None, days_later(9)), None);
}

#[test]
fn a_finished_stack_the_cache_dropped_comes_back_with_the_day_it_finished() {
    let memory = all_merged(stack(), None);
    let another = open([mr(8, "lea", "sync-1", "main"), mr(9, "lea", "sync-2", "sync-1")]);
    let sighting = memory.new_sighting(&tracks(&memory, &another, None), &another, None, days_later(9)).unwrap();
    let written = Records::default().with_sighting(&sighting);
    assert!(written.dates_under(&TrackId::Stack(MrKey::new("acme/widgets", 1))).finished_long_ago(days_later(9)));
}

#[test]
fn a_finished_stack_with_a_new_mr_shows_again_and_counts_anew_once_that_merged() {
    let above = mr(3, "nina", "pdf-3", "pdf-2");
    let more = open([above.clone()]);
    let mut memory = all_merged(stack(), None);
    memory.records.0[0].members.push(RecordedMr { mr: above.key(), builds_on: Some(stack()[1].key()) });
    assert_eq!(shown_after(9, &memory, &more, None), 1);
    assert!(!seen_after(9, memory, &more, None).records.0[0].dates.finished_long_ago(days_later(100)));
}

#[test]
fn a_finished_plan_not_ticked_does_not_show_again_as_not_started_even_when_i_change_it() {
    let memory = all_merged(of_plan(), Some(&plan()));
    let kept = Memory { records: memory.records.clone().without_old(days_later(179), |_| false), ..memory };
    assert_eq!((shown_after(8, &kept, &open([]), Some(&plan())), shown_after(100, &kept, &open([]), Some(&plan()))), (0, 0));
}

#[test]
fn a_finished_plan_does_not_show_as_a_stack_while_the_plans_are_not_read() {
    let [a, b] = of_plan();
    let memory = all_merged([a, QueueMr { target_branch: "export-1".into(), ..b }], Some(&plan()));
    assert_eq!((shown_after(6, &memory, &open([]), None), shown_after(8, &memory, &open([]), None)), (1, 0));
}

#[test]
fn a_finished_plan_whose_file_is_gone_does_not_come_back_as_a_stack() {
    let [a, b] = of_plan();
    let memory = all_merged([a, QueueMr { target_branch: "export-1".into(), ..b }], Some(&plan()));
    let gone = Plans { plans: vec![], ..plan() };
    assert_eq!(shown_after(20, &seen_after(20, memory, &open([]), Some(&gone)), &open([]), Some(&gone)), 0);
}

#[test]
fn a_plan_first_read_once_its_stack_was_past_takes_its_mrs_over() {
    let [a, b] = of_plan();
    let memory = all_merged([a, QueueMr { target_branch: "export-1".into(), ..b }], None);
    let read = seen_after(8, memory, &open([]), Some(&plan()));
    assert_eq!(shown_after(8, &read, &open([]), Some(&plan())), 0, "with the day it finished");
    assert_eq!(kept(&read), [(format!("acme/widgets:{PATH}"), vec![1, 2])]);
}

#[test]
fn a_plan_with_work_left_and_no_open_mr_shows_for_30_days_or_while_i_change_it() {
    let [a, _] = of_plan();
    let memory = landed(Memory::default(), &open([a.clone()]), Some(&plan())).with_found(vec![found(&a, MrState::Merged)]);
    let of_others = Plans { plans: plan().plans.into_iter().map(|plan| plan.with_my_part(MyPart::default())).collect(), ..plan() };
    assert_eq!([29, 30].map(|days| shown_after(days, &memory, &open([]), Some(&of_others))), [1, 0]);
    assert_eq!(shown_after(100, &memory, &open([]), Some(&plan())), 1);
}

#[test]
fn a_named_stack_left_for_two_months_keeps_its_name_and_its_merged_base() {
    let [base, top] = stack();
    let more = mr(3, "nina", "pdf-3", "pdf-2");
    let whole = open([base, top.clone(), more.clone()]);
    let named = renamed(landed(Memory::default(), &whole, None), &whole, None, "Mine");
    let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
    let back = seen_after(60, Memory { records: named.records.without_old(days_later(60), |_| false), ..Memory::default() }, &left, None);
    assert_eq!((names(&back, &left, None), numbers(&back.unlisted(&left).to_ask)), (vec!["Mine".to_owned()], vec![1]));
}

#[test]
fn a_track_nobody_touched_for_180_days_is_forgotten() {
    let records = landed(Memory::default(), &open(stack()), None).records;
    assert_eq!([179, 180].map(|days| records.clone().without_old(days_later(days), |_| false).0.len()), [1, 0]);
}

#[test]
fn a_record_with_no_date_or_a_later_one_counts_from_the_day_it_is_first_looked_at() {
    let text = r#"[{"id": "acme/widgets!1", "members": []}, {"id": "acme/widgets!2", "members": [], "touched_on": "9999-01-01"}]"#;
    let dated = serde_json::from_str::<Records>(text).unwrap().without_old(today(), |_| false);
    assert_eq!([179, 180].map(|days| dated.clone().without_old(days_later(days), |_| false).0.len()), [2, 0]);
}

#[test]
fn an_mr_the_plan_writes_on_a_part_does_not_end_the_step() {
    let text = "## Steps\n- [ ] **A. Job.**\n  - [x] A1 the table !1\n  - [ ] A2 the worker\n- [ ] **B. Rows.** Needs A.\n";
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] };
    let mr = mr(1, "nina", "x", "main");
    let memory = landed(Memory::default(), &open([mr.clone()]), Some(&plans)).with_found(vec![found(&mr, MrState::Merged)]);
    assert_eq!(stages(&tracks(&memory, &open([]), Some(&plans))), [step("A", Stage::CanStart), step("B", Stage::Waits)]);
}

#[test]
fn a_merged_mr_does_the_box_it_is_written_on_even_with_no_id() {
    let text = "## Steps\n- [ ] **K. Job.**\n  - [x] K1 the table\n  - [ ] The docs. !7\n- [ ] **M. Rows.** Needs K.\n";
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] };
    let docs = mr(7, "nina", "x", "main");
    let memory = landed(Memory::default(), &open([docs.clone()]), Some(&plans)).with_found(vec![found(&docs, MrState::Merged)]);
    assert_eq!(stages(&tracks(&memory, &open([]), Some(&plans))), [step("K", Stage::Merged), step("M", Stage::CanStart)]);
}

#[test]
fn a_part_with_a_merged_mr_and_one_not_on_main_yet_is_not_done() {
    let text = "## Steps\n- [ ] **K. Job.**\n  - [ ] K1 the table\n  - [ ] K2 the worker\n- [ ] **M. Rows.** Needs K1.\n";
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] };
    let doing =
        |number, source: &str, target: &str| QueueMr { description: format!("Plan: {PATH}#K1"), ..mr(number, "nina", source, target) };
    let (merged, base) = (doing(1, "x", "main"), mr(3, "nina", "base", "main"));
    let (still_open, into_base) = (doing(2, "y", "main"), doing(2, "y", "base"));
    let is_met = |left: &[QueueMr], also_merged: Option<&QueueMr>| {
        let all: Vec<QueueMr> = [&merged].into_iter().chain(also_merged).chain(left).cloned().collect();
        let gone = [&merged].into_iter().chain(also_merged).map(|mr| found(mr, MrState::Merged)).collect();
        let memory = landed(Memory::default(), &open(all), Some(&plans)).with_found(gone);
        stages(&tracks(&memory, &open(left), Some(&plans))).contains(&step("M", Stage::CanStart))
    };
    assert!(is_met(&[], None));
    assert!(!is_met(&[still_open], None), "the other one is open");
    assert!(!is_met(&[base], Some(&into_base)), "the other one merged into the branch of an open one");
}

/// `mr` merged, saying it does `part` of the plan.
fn merged_doing(part: &str, plans: &Plans) -> Track {
    let mr = QueueMr { description: format!("Plan: {PATH}#{part}"), ..mr(1, "nina", "x", "main") };
    let memory = landed(Memory::default(), &open([mr.clone()]), Some(plans)).with_found(vec![found(&mr, MrState::Merged)]);
    tracks(&memory, &open([]), Some(plans)).remove(0)
}

#[test]
fn a_merged_mr_does_a_part_named_as_a_decision() {
    let steps = "- [ ] **D. Rows.**\n  - [ ] D1. The table.\n  - [ ] D2. The worker.\n- [ ] **E. Bar.** Needs D1.\n";
    let text = format!("## Steps\n{steps}\n## Decisions\n- **D1. CSV only.** Why.\n");
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, &text).unwrap()] };
    let track = merged_doing("D1", &plans);
    assert_eq!(track.steps[0].parts_words().as_deref(), Some("1 of 2 parts done"));
    assert_eq!(stages(&[track]), [step("D", Stage::CanStart), step("E", Stage::CanStart)]);
}

#[test]
fn a_step_merged_in_part_may_go_on_and_ends_with_its_box_or_an_mr_of_the_whole() {
    let parted = |tick: &str, parts: &str| {
        let text = format!("## Steps\n- [{tick}] **A. Job.**\n{parts}- [ ] **B. Rows.** Needs A.\n");
        Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, &text).unwrap()] }
    };
    let boxes = "  - [ ] A1 the table\n  - [ ] A2 the worker\n";
    let in_part = merged_doing("A1", &parted(" ", boxes));
    assert_eq!(stages(std::slice::from_ref(&in_part)), [step("A", Stage::CanStart), step("B", Stage::Waits)]);
    assert_eq!(in_part.reason(&in_part.steps[0]), "1 of 2 parts done · nobody started the next one");
    let unlisted = merged_doing("A1", &parted(" ", ""));
    assert_eq!(stages(std::slice::from_ref(&unlisted)), [step("A", Stage::InReview), step("B", Stage::Waits)]);
    assert_eq!(unlisted.reason(&unlisted.steps[0]), "a part of it merged, and the plan does not tick it yet");
    for whole in
        [merged_doing("A", &parted(" ", boxes)), merged_doing("A1", &parted("x", boxes)), merged_doing("A1, A2", &parted(" ", boxes))]
    {
        assert_eq!(stages(&[whole]), [step("A", Stage::Merged), step("B", Stage::CanStart)]);
    }
}

#[test]
fn a_step_merged_into_an_open_branch_no_track_has_frees_nothing_yet() {
    let [a, _] = of_plan();
    let low = mr(7, "omar", "low", "main");
    let a = QueueMr { target_branch: "low".into(), ..a };
    let before = landed(Memory::default(), &open([low.clone(), a.clone()]), Some(&three_steps()));
    let memory = before.with_found(vec![found(&a, MrState::Merged)]);
    let now = |low: QueueMr| stages(&tracks(&memory, &open([low]), Some(&three_steps())));
    assert_eq!(now(low.clone())[..2], [step("A", Stage::InReview), step("B", Stage::Waits)]);
    let itself = QueueMr { target_branch: "low".into(), ..low.clone() };
    assert_eq!(now(itself)[..2], [step("A", Stage::Merged), step("B", Stage::CanStart)], "a fork's MR from a branch to itself");
    let elsewhere = QueueMr { project: "acme/gadgets".into(), ..low };
    assert_eq!(now(elsewhere)[..2], [step("A", Stage::Merged), step("B", Stage::CanStart)], "a branch of that name in another project");
}

#[test]
fn a_merged_step_follows_where_it_merged_and_not_only_what_it_was_on() {
    let [a, _] = of_plan();
    let low = mr(7, "nina", "low", "main");
    let a = QueueMr { target_branch: "low".into(), ..a };
    let before = landed(Memory::default(), &open([low.clone(), a.clone()]), Some(&three_steps()));
    let now = |found_now: Vec<FoundMr>, left: QueueMr| {
        let sections = open([left]);
        stages(&tracks(&seen(before.clone().with_found(found_now), &sections, Some(&three_steps())), &sections, Some(&three_steps())))
    };
    let another = mr(8, "nina", "low", "main");
    let closed = now(vec![found(&a, MrState::Merged), found(&low, MrState::Closed)], another);
    assert_eq!(closed[..2], [step("A", Stage::InReview), step("B", Stage::Waits)], "a new MR has the branch");
    let on_main = QueueMr { target_branch: "main".into(), ..a };
    let retargeted = now(vec![found(&on_main, MrState::Merged)], low);
    assert!(retargeted.contains(&step("A", Stage::Merged)) && retargeted.contains(&step("B", Stage::CanStart)), "{retargeted:?}");
}

#[test]
fn mrs_that_merged_into_each_other_are_merged() {
    let circle = [mr(1, "nina", "x", "y"), mr(2, "nina", "y", "x")];
    let memory = all_merged(circle, None);
    assert_eq!(stages(&tracks(&memory, &open([]), None)), [step("!1", Stage::Merged), step("!2", Stage::Merged)]);
}

/// Two steps that name their MRs, in the file at `path`.
fn plan_at(path: &str) -> Plans {
    let plan = Plan::parse(path, "## Steps\n- [ ] **A. Job.** !1\n- [ ] **B. Rows.** Needs A. !2\n").unwrap();
    Plans { project: "acme/widgets".into(), plans: vec![plan.of_mine()] }
}

#[test]
fn a_plan_whose_file_moved_keeps_the_name_the_reader_gave_it() {
    let sections = open(stack());
    let (old, new) = (plan_at(PATH), plan_at("docs/plans/done/export-plan.md"));
    let named = renamed(landed(Memory::default(), &sections, Some(&old)), &sections, Some(&old), "Mine");
    assert_eq!(names(&named, &sections, Some(&new)), ["Mine"], "at once");
    let moved = landed(named, &sections, Some(&new));
    assert_eq!(names(&moved, &sections, Some(&new)), ["Mine"], "and once saved");
    assert_eq!(kept(&moved), [("acme/widgets:docs/plans/done/export-plan.md".to_owned(), vec![1, 2])]);
}

#[test]
fn a_plan_that_is_no_more_gives_its_name_to_none_that_had_mrs_already() {
    let others = |plans: Vec<Plan>| Plans { project: "acme/widgets".into(), plans };
    let other = Plan::parse("docs/plans/other.md", "## Steps\n- [ ] **A. Job.** !1 !9\n").unwrap();
    let [low, top] = stack();
    let third = mr(9, "nina", "nine", "main");
    let mine = plan_at(PATH).plans.remove(0);
    let apart = Plan::parse("docs/plans/other.md", "## Steps\n- [ ] **A. Job.** !9\n").unwrap();
    let (before, sections) = (others(vec![mine, apart]), open([low, top, third]));
    let named = renamed(landed(Memory::default(), &sections, Some(&before)), &sections, Some(&before), "Mine");
    let after = others(vec![other]);
    assert!(names(&named, &sections, Some(&before)).contains(&"Mine".to_owned()));
    assert!(!names(&named, &sections, Some(&after)).contains(&"Mine".to_owned()), "at once");
    assert!(!names(&landed(named, &sections, Some(&after)), &sections, Some(&after)).contains(&"Mine".to_owned()), "and once saved");
}

#[test]
fn a_track_whose_mrs_the_forge_never_answers_for_leaves_after_30_days_and_is_forgotten_after_180() {
    let memory = landed(Memory::default(), &open(stack()), None);
    let shown = tracks(&memory, &open(stack()), None);
    let left = landed_over(&shown, memory, &open([]), None);
    let memory = (1..=40).fold(left, |memory, day| seen_after(day, memory, &open([]), None));
    assert_eq!([29, 30].map(|days| shown_after(days, &memory, &open([]), None)), [1, 0]);
    assert_eq!(numbers(&memory.unlisted(&open([])).to_ask), [1, 2], "no answer is not a merge");
    assert_eq!([179, 180].map(|days| memory.records.clone().without_old(days_later(days), |_| false).0.len()), [1, 0]);
}

/// What the reader chose, as `kept` gives the members: the MRs put in a step, then the refused ones.
fn choices(memory: &Memory) -> Vec<(String, Vec<u64>, Vec<u64>)> {
    let records = serde_json::to_value(&memory.records).unwrap();
    let numbers = |list: &serde_json::Value, at: fn(&serde_json::Value) -> &serde_json::Value| {
        list.as_array().into_iter().flatten().filter_map(|mr| at(mr)["number"].as_u64()).collect()
    };
    let row = |record: &serde_json::Value| {
        (record["id"].as_str().unwrap().to_owned(), numbers(&record["added"], |mr| &mr["mr"]), numbers(&record["refused"], |mr| mr))
    };
    records.as_array().unwrap().iter().map(row).collect()
}

/// `!9` put in step A of the first track, and `!8` refused.
fn chosen(memory: Memory, sections: &Sections, plans: &Plans) -> Memory {
    let track = tracks(&memory, sections, Some(plans)).remove(0);
    let choose = |number, choice| Edit::of_mr(&track, mr(number, "lea", "x", "main").key(), Some(choice), today());
    memory.with_edit(&choose(9, Choice::Added(StepId("A".into())))).with_edit(&choose(8, Choice::Refused))
}

#[test]
fn what_the_reader_chose_follows_a_plan_whose_file_moved() {
    let sections = open(stack());
    let (old, new) = (plan_at(PATH), plan_at("docs/plans/done/export-plan.md"));
    let memory = chosen(landed(Memory::default(), &sections, Some(&old)), &sections, &old);
    let moved = landed(memory, &sections, Some(&new));
    assert_eq!(choices(&moved), [("acme/widgets:docs/plans/done/export-plan.md".to_owned(), vec![9], vec![8])]);
}

#[test]
fn a_choice_made_while_a_plan_was_remembered_as_a_stack_is_of_the_plan_at_once() {
    let [a, b] = of_plan();
    let sections = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
    let memory = chosen(landed(Memory::default(), &sections, None), &sections, &plan());
    let of_the_plan = (format!("acme/widgets:{PATH}"), vec![9], vec![8]);
    assert_eq!(choices(&memory)[1], of_the_plan);
    let joined = landed(memory, &sections, Some(&plan()));
    assert_eq!((choices(&joined), kept(&joined)), (vec![of_the_plan], vec![(format!("acme/widgets:{PATH}"), vec![1, 2])]));
}

#[test]
fn an_added_mr_that_closed_is_forgotten_and_not_asked_about_again() {
    let sections = open(of_plan());
    let memory = chosen(landed(Memory::default(), &sections, Some(&plan())), &sections, &plan());
    assert_eq!(numbers(&memory.unlisted(&sections).to_ask), [9]);
    let closed = seen(memory.with_found(vec![found(&mr(9, "lea", "x", "main"), MrState::Closed)]), &sections, Some(&plan()));
    assert_eq!(choices(&closed), [(format!("acme/widgets:{PATH}"), vec![], vec![8])]);
    assert_eq!(numbers(&Memory::new(closed.records, vec![]).unlisted(&sections).to_ask), [0; 0]);
}

#[test]
fn a_choice_made_before_a_moved_plan_was_saved_loses_nothing_said_before() {
    let sections = open(stack());
    let (old, new) = (plan_at(PATH), plan_at("docs/plans/done/export-plan.md"));
    let named = renamed(landed(Memory::default(), &sections, Some(&old)), &sections, Some(&old), "Mine");
    let memory = chosen(named, &sections, &old);
    let track = tracks(&memory, &sections, Some(&new)).remove(0);
    let refused = memory.with_edit(&Edit::of_mr(&track, mr(7, "lea", "x", "main").key(), Some(Choice::Refused), today()));
    let moved = landed(refused, &sections, Some(&new));
    assert_eq!(choices(&moved), [("acme/widgets:docs/plans/done/export-plan.md".to_owned(), vec![9], vec![7, 8])]);
    assert_eq!(names(&moved, &sections, Some(&new)), ["Mine"]);
}

#[test]
fn a_refused_mr_that_closed_stays_refused() {
    let sections = open(of_plan());
    let named = QueueMr { description: PATH.into(), ..mr(8, "lea", "x", "main") };
    let memory = landed(Memory::default(), &open([of_plan()[0].clone(), named.clone()]), Some(&plan()));
    let memory = chosen(memory, &sections, &plan()).with_found(vec![found(&named, MrState::Closed)]);
    assert_eq!(choices(&seen(memory, &sections, Some(&plan())))[0].2, [8]);
}

/// The moves of nina on `sections`, each with its MR and why.
fn moves(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<String> {
    let tracks = tracks(memory, sections, plans);
    let words = |waiting: &crate::track::Waiting<'_>| format!("{} {}: {}", waiting.next_move.words(), waiting.step.id, waiting.turn.why);
    crate::track::waits_on_me(&tracks).iter().map(words).collect()
}

#[test]
fn an_mr_left_on_the_branch_of_a_merged_one_checks_its_target_before_anything_that_rests_on_it() {
    let [base, top] = stack();
    let memory = landed(Memory::default(), &open(stack()), None).with_found(vec![found(&base, MrState::Merged)]);
    let conflicts = QueueMr { conflicts: true, ..top.clone() };
    let behind = QueueMr { merge_verdict: MergeVerdict::Behind, ..top.clone() };
    for left in [fixture::mergeable(top.clone()), conflicts, behind, top.clone()] {
        assert_eq!(moves(&memory, &open([left]), None), ["check its target !2: its target merged already: pdf-1"]);
    }
    let retargeted = fixture::mergeable(QueueMr { target_branch: "main".into(), ..top });
    assert_eq!(moves(&memory, &open([retargeted]), None), ["merge !2: it can merge"]);
}

#[test]
fn the_author_of_an_mr_left_on_the_branch_of_a_merged_one_checks_its_target() {
    let [base, top] = stack().map(|mr| QueueMr { author: "omar".into(), approved_by: vec!["lea".into()], ..mr });
    let memory = landed(Memory::default(), &open([base.clone(), top.clone()]), None).with_found(vec![found(&base, MrState::Merged)]);
    let turn = tracks(&memory, &open([top]), None)[0].steps[1].turn.clone().unwrap();
    assert_eq!((turn.who.words(), turn.why.as_str()), ("omar".to_owned(), "its target merged already: pdf-1"));
}

#[test]
fn an_mr_on_a_branch_that_lives_on_can_merge_there() {
    let [base, top] = stack();
    let top = fixture::mergeable(top);
    let merged = landed(Memory::default(), &open([base.clone(), top.clone()]), None).with_found(vec![found(&base, MrState::Merged)]);
    let again = QueueMr { number: 3, ..base };
    assert_eq!(
        moves(&merged, &open([again, top]), None)[0],
        "try merging !3: nothing is left to fix, but the forge did not say whether it can merge"
    );
    let on_release = [QueueMr { target_branch: "release/2".into(), ..mr(5, "nina", "a", "") }, mr(6, "nina", "b", "a")];
    let on_release = on_release.map(fixture::mergeable);
    assert_eq!(moves(&Memory::default(), &open(on_release), None), ["merge !5: it can merge"]);
    for branch in ["develop", "next", "release/2"] {
        let into_it = QueueMr { description: format!("Plan: {PATH}#A"), ..mr(8, "nina", "x", branch) };
        let (whole, into_it) = (mr(7, "nina", branch, "main"), fixture::mergeable(into_it));
        let plans = plan_at_with(PATH, "!7");
        let memory = landed(Memory::default(), &open([whole.clone(), into_it.clone()]), Some(&plans));
        let memory = memory.with_found(vec![found(&whole, MrState::Merged)]);
        assert_eq!(moves(&memory, &open([into_it]), Some(&plans)), ["merge A: it can merge"], "{branch}");
    }
}

#[test]
fn an_mr_to_a_branch_that_merged_before_and_lives_on_can_merge_there() {
    let into = |branch: &str| fixture::mergeable(mr(7, "nina", "feat/rows", branch));
    let promoted = |number, branch: &str| mr(number, "nina", branch, "main");
    let moves_after = |merged: &[QueueMr], work: QueueMr| {
        let memory = landed(Memory::default(), &open([merged, std::slice::from_ref(&work)].concat()), None);
        let memory = memory.with_found(merged.iter().map(|mr| found(mr, MrState::Merged)).collect());
        moves(&memory, &open([work]), None)
    };
    assert_eq!(moves_after(&[promoted(5, "stage")], into("stage")), [] as [String; 0], "known by its name, it makes no track");
    let once = moves_after(&[promoted(5, "preview")], into("preview"));
    assert_eq!(once, ["check its target !7: its target merged already: preview"], "it may be the branch of a merged MR");
}

#[test]
fn a_stack_goes_on_through_a_branch_named_after_a_release() {
    let rows =
        [mr(1, "nina", "feat/a", "main"), mr(2, "nina", "release/notes-page", "feat/a"), mr(3, "nina", "feat/c", "release/notes-page")];
    let sizes: Vec<usize> = tracks(&Memory::default(), &open(rows), None).iter().map(|track| track.steps.len()).collect();
    assert_eq!(sizes, [3]);
}

#[test]
fn an_mr_merged_into_a_branch_that_lives_on_is_done_though_the_cache_says_it_built_on_the_mr_of_that_branch() {
    let whole = mr(7, "nina", "release/2", "main");
    let into_it = QueueMr { description: format!("Plan: {PATH}#A"), ..mr(8, "nina", "x", "release/2") };
    let plans = plan_at_with(PATH, "!9");
    let mut memory = landed(Memory::default(), &open([whole.clone(), into_it.clone()]), Some(&plans));
    let mut members = memory.records.0.iter_mut().flat_map(|record| &mut record.members);
    members.find(|member| member.mr == into_it.key()).unwrap().builds_on = Some(whole.key());
    let memory = memory.with_found(vec![found(&into_it, MrState::Merged)]);
    assert_eq!(tracks(&memory, &open([whole]), Some(&plans))[0].steps[0].stage, Stage::Merged);
}

/// Two steps, of which `mr` does the second.
fn plan_at_with(path: &str, mr: &str) -> Plans {
    let plan = Plan::parse(path, &format!("## Steps\n- [ ] **A. Job.**\n- [ ] **B. Rows.** {mr}\n")).unwrap();
    Plans { project: "acme/widgets".into(), plans: vec![plan.of_mine()] }
}

#[test]
fn an_mr_a_step_needs_is_not_the_one_that_does_it() {
    let text = "## Steps\n- [ ] **A. Job.**\n- [ ] **B. Rows.** Needs !99 merged first.\n- [ ] **C. Bar.** Depends on !98.\n";
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap().of_mine()] };
    let others = [mr(99, "omar", "unrelated-fix", "main"), mr(98, "omar", "other-fix", "main")];
    let memory = landed(Memory::default(), &open(others.clone()), Some(&plans));
    let merged = memory.clone().with_found(others.iter().map(|mr| found(mr, MrState::Merged)).collect());
    for (memory, sections) in [(memory, open(others)), (merged, open([]))] {
        assert_eq!(stages(&tracks(&memory, &sections, Some(&plans)))[1..], [step("B", Stage::Blocked), step("C", Stage::Blocked)]);
    }
}

#[test]
fn a_plan_that_finishes_while_the_plans_are_not_read_leaves_after_seven_days() {
    let [a, b] = of_plan();
    let on_a = [a, QueueMr { target_branch: "export-1".into(), description: String::new(), ..b }];
    let merged = on_a.clone().map(|mr| found(&mr, MrState::Merged));
    let memory = seen(landed(Memory::default(), &open(on_a), Some(&plan())).with_found(merged.into()), &open([]), None);
    let memory = seen_after(3, memory, &open([]), None);
    assert_eq!([6, 7].map(|days| shown_after(days, &memory, &open([]), None)), [1, 0]);
    assert_eq!(shown_after(8, &memory, &open([]), Some(&plan())), 1, "its step B is left");
}

#[test]
fn a_plan_with_an_open_mr_is_not_finished_when_one_of_its_stacks_is() {
    let first = [mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a")];
    let (alone, stacked) = (vec![mr(3, "nina", "c", "main")], vec![mr(3, "nina", "c", "main"), mr(4, "nina", "d", "c")]);
    let merged = |mrs: &[QueueMr]| mrs.iter().map(|mr| found(mr, MrState::Merged)).collect::<Vec<_>>();
    for left in [alone, stacked] {
        let all = [first.as_slice(), &left].concat();
        let steps: String = all.iter().map(|mr| format!("- [ ] **S{0}. s.** !{0}\n", mr.number)).collect();
        let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, &format!("## Steps\n{steps}")).unwrap()] };
        let before = landed(Memory::default(), &open(all), Some(&plans));
        let half = seen(before.with_found(merged(&first)), &open(left.clone()), None);
        let done = seen_after(5, half.with_found(merged(&left)), &open([]), None);
        assert_eq!([11, 12].map(|days| shown_after(days, &done, &open([]), Some(&plans))), [1, 0], "with {} left", left.len());
    }
}

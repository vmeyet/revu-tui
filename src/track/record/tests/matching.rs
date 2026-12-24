//! Which record each track is: the id and the name of a stack through every change of its MRs, and of a plan whose file goes.
use super::*;

/// `count` MRs, each on the one before.
fn chain(count: u64) -> Vec<QueueMr> {
    let on = |at: u64| if at == 1 { "main".to_owned() } else { format!("pdf-{}", at - 1) };
    (1..=count).map(|at| mr(at, "nina", &format!("pdf-{at}"), &on(at))).collect()
}

fn on_main(mr: QueueMr) -> QueueMr {
    QueueMr { target_branch: "main".into(), ..mr }
}

/// Each track with its id, its name and its MRs.
fn named(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<(String, String, Vec<u64>)> {
    let numbers = |track: &Track| {
        let mut numbers: Vec<u64> = track.steps.iter().flat_map(crate::track::Step::every_mr).map(|mr| mr.number).collect();
        numbers.sort_unstable();
        numbers
    };
    let mut tracks: Vec<_> =
        tracks(memory, sections, plans).iter().map(|track| (track.id.to_string(), track.name.clone(), numbers(track))).collect();
    tracks.sort();
    tracks
}

fn row(id: &str, name: &str, mrs: &[u64]) -> (String, String, Vec<u64>) {
    (id.to_owned(), name.to_owned(), mrs.to_vec())
}

#[test]
fn a_stack_cut_in_two_after_its_base_closed_leaves_its_name_to_one_part() {
    let mrs = chain(5);
    let whole = open(mrs.clone());
    let before = renamed(landed(Memory::default(), &whole, None), &whole, None, "Mine");
    let [base, two, three, four, five] = <[QueueMr; 5]>::try_from(mrs).unwrap();
    let cut = open([on_main(two), three, on_main(four), five]);
    let before = before.with_found(vec![found(&base, MrState::Closed)]);
    let expected = [row("acme/widgets!1", "Mine", &[2, 3]), row("acme/widgets!4", "mr 4", &[4, 5])];
    assert_eq!(named(&before, &cut, None), expected, "at once");
    assert_eq!(named(&landed(before, &cut, None), &cut, None), expected, "and once saved");
}

#[test]
fn a_base_left_alone_does_not_take_the_name_with_its_next_stack() {
    let whole = open(chain(3));
    let before = renamed(landed(Memory::default(), &whole, None), &whole, None, "Mine");
    let [base, two, three] = <[QueueMr; 3]>::try_from(chain(3)).unwrap();
    let left = [base, on_main(two), three];
    let memory = landed(before, &open(left.clone()), None);
    let again = open([left.as_slice(), &[mr(9, "nina", "more", "pdf-1")]].concat());
    let expected = [row("acme/widgets!1", "mr 1", &[1, 9]), row("acme/widgets!2", "Mine", &[2, 3])];
    assert_eq!(named(&memory, &again, None), expected);
    assert_eq!(named(&landed(memory, &again, None), &again, None), expected);
}

#[test]
fn a_closed_base_reopened_under_another_stack_takes_its_id_there() {
    let [base, two, three] = <[QueueMr; 3]>::try_from(chain(3)).unwrap();
    let left = open([on_main(two), three]);
    let before = landed(Memory::default(), &open(chain(3)), None).with_found(vec![found(&base, MrState::Closed)]);
    let memory = seen(before, &left, None);
    let reopened = open([left.mine.as_slice(), &[base, mr(9, "nina", "more", "pdf-1")]].concat());
    let expected = [row("acme/widgets!1", "mr 1", &[1, 9]), row("acme/widgets!2", "mr 2", &[2, 3])];
    let memory = landed(memory, &reopened, None);
    assert_eq!(named(&memory, &reopened, None), expected);
    assert_eq!(kept(&memory).len(), 2);
}

#[test]
fn two_stacks_that_join_are_one_track_under_the_name_of_the_first() {
    let of = |first: u64, on: &str| [mr(first, "nina", &format!("s{first}"), on), mr(first + 1, "nina", "top", &format!("s{first}"))];
    let apart = |on: &str| {
        [of(1, "main").as_slice(), &[QueueMr { source_branch: "end".into(), ..of(5, on)[1].clone() }, of(5, on)[0].clone()]].concat()
    };
    let (before, after) = (open(apart("main")), open(apart("top")));
    let name = |memory: Memory, at: usize, name: &str| {
        let mut found = tracks(&memory, &before, None);
        found.sort_by_key(|track| track.id.clone());
        memory.with_edit(&Edit::of_track(&found[at], TrackField::Name, TrackText::parse(name), today()))
    };
    let only_second = name(landed(Memory::default(), &before, None), 1, "Second");
    assert_eq!(names(&only_second, &after, None), ["Second"], "the first had none");
    let both = landed(name(only_second, 0, "First"), &after, None);
    assert_eq!(
        (names(&both, &after, None), kept(&both)),
        (vec!["First".to_owned()], vec![("acme/widgets!1".to_owned(), vec![1, 2, 5, 6])])
    );
}

#[test]
fn a_revu_that_never_saw_the_base_saves_under_the_id_and_the_name_another_one_gave() {
    let whole = open(chain(3));
    let theirs = renamed(landed(Memory::default(), &whole, None), &whole, None, "Mine").records;
    let [_, two, three] = <[QueueMr; 3]>::try_from(chain(3)).unwrap();
    let left = open([on_main(two), three]);
    let nothing = Memory::default();
    let sighting = nothing.new_sighting(&tracks(&nothing, &left, None), &left, None, today()).unwrap();
    let saved = theirs.with_sighting(&sighting);
    assert_eq!(saved.clone().with_sighting(&sighting), saved);
    assert_eq!(kept(&Memory::new(saved.clone(), vec![])), [("acme/widgets!1".to_owned(), vec![1, 2, 3])]);
    assert_eq!(names(&Memory::new(saved, vec![]), &left, None), ["Mine"]);
}

/// An MR that does the step `step` of the plan at `path`.
fn doing(path: &str, step: &str, number: u64) -> QueueMr {
    QueueMr { description: format!("Plan: {path}#{step}"), ..mr(number, "nina", &format!("b{number}"), "main") }
}

#[test]
fn a_plan_rewritten_as_it_moved_keeps_its_name_when_a_new_mr_of_it_is_seen_before_the_old_ones() {
    let moved = "docs/plans/done/export-plan.md";
    let rewritten = Plan::parse(moved, "## Steps\n- [ ] **A. The job.**\n- [ ] **B. The rows.**\n").unwrap();
    let (old, new) = (plan_at(PATH), Plans { plans: vec![rewritten], ..plan() });
    let before = open([doing(PATH, "A", 11)]);
    let memory = renamed(landed(Memory::default(), &before, Some(&old)), &before, Some(&old), "Mine");
    let new_first = open([doing(PATH, "A", 11), doing(moved, "B", 12)]);
    let memory = landed(memory, &new_first, Some(&new));
    assert_ne!(names(&memory, &new_first, Some(&new)), ["Mine"], "nothing says yet that it is the same plan");
    let all = open([doing(moved, "A", 11), doing(moved, "B", 12)]);
    assert_eq!(names(&memory, &all, Some(&new)), ["Mine"], "at once");
    let memory = landed(memory, &all, Some(&new));
    assert_eq!(names(&memory, &all, Some(&new)), ["Mine"], "and once saved");
    assert_eq!(kept(&memory), [(format!("acme/widgets:{moved}"), vec![11, 12])]);
    assert!(memory.records.0.iter().all(|record| record.came_after.is_empty()), "it waits for no plan any more");
}

#[test]
fn a_plan_rewritten_and_then_moved_still_takes_the_name_of_the_one_it_was() {
    let (rewritten, last) = ("docs/plans/done/export-plan.md", "docs/plans/last.md");
    let new_at = |path| {
        let plan = Plan::parse(path, "## Steps\n- [ ] **A. The job.**\n- [ ] **B. The rows.**\n").unwrap();
        Plans { plans: vec![plan], ..plan_at(path) }
    };
    let before = open([doing(PATH, "A", 11)]);
    let memory = renamed(landed(Memory::default(), &before, Some(&plan_at(PATH))), &before, Some(&plan_at(PATH)), "Mine");
    let on_its_way = |path| open([doing(PATH, "A", 11), doing(path, "B", 12)]);
    let memory = landed(memory, &on_its_way(rewritten), Some(&new_at(rewritten)));
    let memory = landed(memory, &on_its_way(last), Some(&new_at(last)));
    let all = open([doing(last, "A", 11), doing(last, "B", 12)]);
    assert_eq!(names(&memory, &all, Some(&new_at(last))), ["Mine"]);
}

#[test]
fn no_part_of_a_finished_plan_shows_again_while_the_plans_are_not_read() {
    let text = "## Steps\n- [ ] **A. a.** !1\n- [ ] **B. b.** !2\n- [ ] **C. c.** !3\n- [ ] **D. d.** !4\n";
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] };
    let [one, two, three, four] = <[QueueMr; 4]>::try_from(chain(4)).unwrap();
    let mrs = [one, two, on_main(three), four];
    let merged = mrs.clone().map(|mr| found(&mr, MrState::Merged));
    let memory = seen(landed(Memory::default(), &open(mrs), Some(&plans)).with_found(merged.into()), &open([]), Some(&plans));
    assert_eq!((tracks(&memory, &open([]), None).len(), shown_after(8, &memory, &open([]), None)), (2, 0));
    assert_eq!(kept(&seen_after(8, memory.clone(), &open([]), None)), kept(&memory));
}

/// `!number` on the branch of `!on`, or on `main` for 0.
fn on(number: u64, on: u64) -> QueueMr {
    mr(number, "nina", &format!("b{number}"), &if on == 0 { "main".to_owned() } else { format!("b{on}") })
}

/// Each of `mrs` with the one it is on.
fn queue<const N: usize>(mrs: [(u64, u64); N]) -> Sections {
    open(mrs.map(|(number, below)| on(number, below)))
}

/// `memory` once the reader named the track that has `!number`.
fn with_name(memory: Memory, sections: &Sections, plans: Option<&Plans>, number: u64, name: &str) -> Memory {
    let edit = edit_of(&memory, sections, plans, number, name);
    memory.with_edit(&edit)
}

fn edit_of(memory: &Memory, sections: &Sections, plans: Option<&Plans>, number: u64, name: &str) -> Edit {
    let has_it = |track: &&Track| track.steps.iter().flat_map(crate::track::Step::every_mr).any(|mr| mr.number == number);
    let track = tracks(memory, sections, plans).iter().find(has_it).cloned().unwrap();
    Edit::of_track(&track, TrackField::Name, TrackText::parse(name), today())
}

const OTHER: &str = "docs/plans/other.md";

/// Plans of two steps, each with its path and the MR its first step names.
fn plans_of<const N: usize>(plans: [(&str, u64); N]) -> Plans {
    let parse =
        |(path, number): (&str, u64)| Plan::parse(path, &format!("## Steps\n- [ ] **A. a.** !{number}\n- [ ] **B. b.**\n")).unwrap();
    Plans { project: "acme/widgets".into(), plans: plans.map(parse).into() }
}

fn assert_shows(memory: Memory, sections: &Sections, plans: Option<&Plans>, expected: &[(String, String, Vec<u64>)]) -> Memory {
    assert_eq!(named(&memory, sections, plans), expected, "at once");
    let memory = landed(memory, sections, plans);
    assert_eq!(named(&memory, sections, plans), expected, "and once saved");
    memory
}

#[test]
fn an_mr_left_alone_until_its_merged_base_is_known_comes_back_to_its_track() {
    let memory = landed(Memory::default(), &queue([(1, 0), (2, 1), (3, 1), (4, 3)]), None);
    let left = queue([(2, 0), (3, 0), (4, 3)]);
    let memory = landed(memory, &left, None).with_found(vec![found(&on(1, 0), MrState::Merged)]);
    let shown = assert_shows(memory, &left, None, &[row("acme/widgets!1", "mr 1", &[1, 2, 3, 4])]);
    assert_eq!(kept(&shown), [("acme/widgets!1".to_owned(), vec![1, 2, 3, 4])]);
}

#[test]
fn a_stack_whose_base_moves_to_another_one_keeps_its_name() {
    let before = queue([(1, 0), (2, 1), (5, 0), (6, 5), (7, 6)]);
    let memory = with_name(landed(Memory::default(), &before, None), &before, None, 1, "First");
    let memory = with_name(memory, &before, None, 5, "Second");
    let moved = queue([(1, 0), (2, 1), (5, 2), (6, 0), (7, 6)]);
    assert_shows(memory, &moved, None, &[row("acme/widgets!1", "First", &[1, 2, 5]), row("acme/widgets!6", "Second", &[6, 7])]);
}

#[test]
fn the_stack_of_a_deleted_plan_takes_its_name_into_an_older_stack() {
    let before = queue([(1, 0), (2, 1), (5, 0), (6, 5)]);
    let (plan, none) = (plans_of([(PATH, 1)]), plans_of([]));
    let memory = with_name(landed(Memory::default(), &before, Some(&plan)), &before, Some(&plan), 1, "Mine");
    let deleted = [row("acme/widgets!1", "Mine", &[1, 2]), row("acme/widgets!5", "mr 5", &[5, 6])];
    let memory = assert_shows(memory, &before, Some(&none), &deleted);
    let joined = queue([(5, 0), (6, 5), (1, 6), (2, 1)]);
    let memory = assert_shows(memory, &joined, Some(&none), &[row("acme/widgets!1", "Mine", &[1, 2, 5, 6])]);
    assert_eq!(kept(&memory).len(), 1);
}

#[test]
fn the_stack_of_a_deleted_plan_takes_its_name_into_a_plan_known_before() {
    let before = queue([(1, 0), (2, 1), (5, 0)]);
    let (both, one) = (plans_of([(PATH, 1), (OTHER, 5)]), plans_of([(OTHER, 5)]));
    let memory = with_name(landed(Memory::default(), &before, Some(&both)), &before, Some(&both), 1, "Mine");
    let memory = landed(memory, &before, Some(&one));
    let joined = open([QueueMr { description: format!("Plan: {OTHER}#B"), ..on(1, 0) }, on(2, 1), on(5, 0)]);
    assert_shows(memory, &joined, Some(&one), &[row(&format!("acme/widgets:{OTHER}"), "Mine", &[1, 2, 5])]);
}

#[test]
fn an_edit_never_lands_on_a_stack_that_has_none_of_its_mrs() {
    let theirs = queue([(1, 0), (2, 1)]);
    let records = with_name(landed(Memory::default(), &theirs, None), &theirs, None, 1, "Mine").records;
    let without_base = Records(vec![Record { members: records.0[0].members[1..].to_vec(), ..records.0[0].clone() }]);
    let ours = queue([(1, 0), (9, 1)]);
    let edit = edit_of(&Memory::default(), &ours, None, 9, "Nine");
    let edited = Memory::new(without_base.with_edit(&edit), vec![]);
    assert_eq!(kept(&edited), [("acme/widgets!1".to_owned(), vec![2]), ("acme/widgets!9".to_owned(), vec![1, 9])]);
    assert_eq!(edited.records.0[0].words, records.0[0].words);
}

#[test]
fn a_revu_that_never_saw_the_whole_stack_keeps_its_name_on_the_part_still_stacked() {
    let whole = queue([(1, 0), (2, 1), (3, 2)]);
    let file = with_name(landed(Memory::default(), &whole, None), &whole, None, 1, "Mine").records;
    let new = Memory::default();
    let cut = queue([(1, 0), (2, 0), (3, 2)]);
    let sighting = new.new_sighting(&tracks(&new, &cut, None), &cut, None, today()).unwrap();
    let file = Memory::new(file.with_sighting(&sighting), vec![]);
    assert_eq!(named(&file, &cut, None), [row("acme/widgets!2", "Mine", &[2, 3])]);
}

#[test]
fn two_bases_left_alone_then_stacked_together_are_a_track_of_their_own() {
    let before = queue([(1, 0), (2, 1), (3, 2), (5, 0), (6, 5), (7, 6)]);
    let memory = with_name(landed(Memory::default(), &before, None), &before, None, 1, "First");
    let memory = with_name(memory, &before, None, 5, "Second");
    let memory = landed(memory, &queue([(1, 0), (2, 0), (3, 2), (5, 0), (6, 0), (7, 6)]), None);
    let together = queue([(1, 0), (5, 1), (2, 0), (3, 2), (6, 0), (7, 6)]);
    let expected =
        [row("acme/widgets!1", "mr 1", &[1, 5]), row("acme/widgets!2", "First", &[2, 3]), row("acme/widgets!6", "Second", &[6, 7])];
    assert_shows(memory, &together, None, &expected);
}

#[test]
fn every_stack_of_a_plan_not_read_yet_shows_its_name() {
    let text = "## Steps\n- [ ] **A. a.** !1\n- [ ] **B. b.** !2\n- [ ] **C. c.** !3\n- [ ] **D. d.** !4\n";
    let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] };
    let sections = queue([(1, 0), (2, 1), (3, 0), (4, 3)]);
    let memory = with_name(landed(Memory::default(), &sections, Some(&plans)), &sections, Some(&plans), 1, "Mine");
    assert_eq!(names(&memory, &sections, None), ["Mine", "Mine"]);
    let renamed = with_name(memory, &sections, None, 3, "Better");
    assert_eq!(names(&renamed, &sections, None), ["Better", "Better"], "the name is the plan's");
}

#[test]
fn a_stack_of_two_plans_not_read_yet_goes_by_the_name_one_of_them_has() {
    let two = |first: u64, second: u64| format!("## Steps\n- [ ] **A. a.** !{first}\n- [ ] **B. b.** !{second}\n");
    let parse = |(path, text): (&str, String)| Plan::parse(path, &text).unwrap();
    let plans = Plans { project: "acme/widgets".into(), plans: [(PATH, two(1, 4)), (OTHER, two(6, 3))].map(parse).into() };
    let sections = queue([(1, 0), (5, 1), (4, 0), (6, 4), (3, 0), (7, 3)]);
    let memory = landed(Memory::default(), &sections, Some(&plans));
    let memory = with_name(memory, &sections, Some(&plans), 1, "Mine");
    let expected =
        [row("acme/widgets:docs/plans/export-plan.md", "Mine", &[1, 5]), row("acme/widgets:docs/plans/other.md", "mr 3", &[3, 7])];
    let shown = named(&memory, &sections, None);
    assert!(expected.iter().all(|track| shown.contains(track)) && shown.contains(&row("acme/widgets!4", "Mine", &[4, 6])), "{shown:?}");
}

#[test]
fn a_track_out_of_sight_keeps_its_name_when_two_others_take_the_ids_it_could_have() {
    let (name, land) = (with_name, |memory, mrs: &Sections| landed(memory, mrs, None));
    let closed = |memory: Memory, number: u64| memory.with_found(vec![found(&on(number, 0), MrState::Closed)]);
    let first = queue([(1, 0), (3, 1), (2, 0), (5, 2)]);
    let memory = name(name(land(Memory::default(), &first), &first, None, 1, "One"), &first, None, 2, "Two");
    let memory = land(closed(memory, 2), &queue([(1, 0), (3, 1), (5, 0)]));
    let memory = land(closed(memory, 3), &queue([(1, 0), (2, 1), (5, 0)]));
    let memory = land(closed(memory, 1), &queue([(2, 0), (5, 0)]));
    let memory = land(memory, &queue([(1, 0), (9, 1), (2, 0), (5, 0)]));
    assert_eq!(kept(&memory).iter().map(|(_, mrs)| mrs.clone()).collect::<Vec<_>>(), [vec![1, 9], vec![2], vec![5]]);
    let again = queue([(1, 0), (9, 1), (2, 0), (10, 2), (5, 0)]);
    assert_eq!(named(&memory, &again, None)[1], row("acme/widgets!2", "One", &[2, 10]));
}

#[test]
fn a_plan_whose_file_came_back_and_went_again_gives_its_name_to_no_plan_seen_meanwhile() {
    let (only, both, other) = (plans_of([(PATH, 1)]), plans_of([(PATH, 1), (OTHER, 5)]), plans_of([(OTHER, 5)]));
    let (first, sections) = (queue([(1, 0)]), queue([(1, 0), (5, 0)]));
    let memory = with_name(landed(Memory::default(), &first, Some(&only)), &first, Some(&only), 1, "Mine");
    let memory = landed(landed(memory, &sections, Some(&other)), &sections, Some(&both));
    let moved = open([QueueMr { description: format!("Plan: {OTHER}#B"), ..on(1, 0) }, on(5, 0)]);
    assert_eq!(names(&landed(memory, &moved, Some(&other)), &moved, Some(&other)), ["other"]);
}

/// Six MRs, each closed, merged, or open on one of the others or on `main`.
fn any_queue() -> impl proptest::strategy::Strategy<Value = Vec<(u8, u64)>> {
    proptest::collection::vec((0_u8..5, 0_u64..7), 6)
}

/// The next queue `memory` sees, and `memory` once it landed and the forge answered.
fn next(memory: Memory, states: &[(u8, u64)]) -> (Memory, Sections) {
    let rows = states.iter().zip(1..).map(|((state, below), number)| (*state, on(number, *below)));
    let (gone, listed): (Vec<_>, Vec<_>) = rows.partition(|(state, _)| *state < 2);
    let is_merged = |mr: &QueueMr| memory.state_of(&mr.key()) == Some(MrState::Merged);
    let sections = open(listed.into_iter().map(|(_, mr)| mr).filter(|mr| !is_merged(mr)).collect::<Vec<_>>());
    let memory = memory.after_queue(&sections, &[]);
    let asked = memory.unlisted(&sections).to_ask;
    let state = |state: u8| if state == 0 { MrState::Closed } else { MrState::Merged };
    let answers = gone.iter().filter(|(_, mr)| asked.contains(&mr.key())).map(|(of, mr)| found(mr, state(*of))).collect();
    (memory.with_found(answers), sections)
}

/// The plan, at its first path or where it moved.
fn any_plan(is_moved: Option<bool>) -> Option<Plans> {
    is_moved.map(|is_moved| plan_at(if is_moved { "docs/plans/done/export-plan.md" } else { PATH }))
}

fn ids(records: &Records) -> BTreeSet<&TrackId> {
    records.0.iter().map(|record| &record.id).collect()
}

fn name_in(record: &Record) -> Option<String> {
    let written = serde_json::to_value(&record.words).unwrap();
    written.get("name").and_then(|name| name.as_str()).map(str::to_owned)
}

/// The names of `before` that `after` has nowhere, though no track with an MR of theirs has another one.
fn names_lost(before: &Records, after: &Records) -> Vec<String> {
    let has_name = |record: &&Record| name_in(record).is_some();
    let still: BTreeSet<Option<String>> = after.0.iter().map(name_in).collect();
    let took_over = |record: &Record| {
        let shares = |other: &Record| other.members.iter().any(|member| record.members.iter().any(|mine| mine.mr == member.mr));
        after.0.iter().filter(has_name).any(shares)
    };
    let gone = before.0.iter().filter(|record| !still.contains(&name_in(record)));
    gone.filter(|record| !took_over(record) && record.members.iter().any(|member| after.mrs().contains(&member.mr)))
        .filter_map(name_in)
        .collect()
}

proptest::proptest! {
    #[test]
    fn whatever_the_queues_say_each_track_has_its_own_id_and_the_screen_and_the_cache_agree(
        queues in proptest::collection::vec((any_queue(), proptest::option::of(proptest::bool::ANY)), 1..6),
    ) {
        let mut memory = Memory::default();
        for (at, (states, plan)) in queues.iter().enumerate() {
            let plans = any_plan(*plan);
            let (landed, sections) = next(memory, states);
            let at_once = named(&landed, &sections, plans.as_ref());
            let own: BTreeSet<&String> = at_once.iter().map(|(id, _, _)| id).collect();
            proptest::prop_assert_eq!(own.len(), at_once.len(), "{:?}", at_once);
            memory = seen(landed, &sections, plans.as_ref());
            proptest::prop_assert_eq!(named(&memory, &sections, plans.as_ref()), at_once, "once saved");
            let shown = tracks(&memory, &sections, plans.as_ref());
            proptest::prop_assert_eq!(memory.new_sighting(&shown, &sections, plans.as_ref(), today()), None, "saved twice");
            if let Some(track) = shown.first() {
                memory = memory.with_edit(&Edit::of_track(track, TrackField::Name, TrackText::parse(&format!("Name {at}")), today()));
            }
        }
    }

    #[test]
    fn two_revus_that_share_the_cache_lose_no_mr_and_no_name(
        turns in proptest::collection::vec((0_usize..2, any_queue(), proptest::option::of(proptest::bool::ANY), 0_usize..6), 1..8),
    ) {
        let (mut memories, mut file) = ([Memory::default(), Memory::default()], Records::default());
        for (at, (who, states, plan, to_name)) in turns.iter().enumerate() {
            let plans = any_plan(*plan);
            let (memory, sections) = next(std::mem::take(&mut memories[*who]), states);
            let shown = tracks(&memory, &sections, plans.as_ref());
            memories[*who] = match memory.new_sighting(&shown, &sections, plans.as_ref(), today()) {
                Some(sighting) => {
                    let saved = file.clone().with_sighting(&sighting);
                    proptest::prop_assert_eq!(&saved.clone().with_sighting(&sighting), &saved, "replayed");
                    let kept: Vec<&MrKey> = file.mrs().into_iter().filter(|mr| !sighting.closed.contains(mr)).collect();
                    proptest::prop_assert!(kept.iter().all(|mr| saved.mrs().contains(mr)), "an MR is lost: {:?} then {:?}", file, saved);
                    proptest::prop_assert_eq!(names_lost(&file, &saved), Vec::<String>::new(), "{:?} then {:?}", file, saved);
                    file = saved;
                    memory.with_sighting(&sighting)
                }
                None => memory,
            };
            proptest::prop_assert_eq!(ids(&file).len(), file.0.len(), "{:?}", file);
            proptest::prop_assert_eq!(file.members().count(), file.mrs().len(), "an MR is in one track");
            if let Some(track) = shown.get(*to_name) {
                let edit = Edit::of_track(track, TrackField::Name, TrackText::parse(&format!("Name {at}")), today());
                file = file.with_edit(&edit);
                let written = file.0.iter().find(|record| name_in(record) == Some(format!("Name {at}"))).unwrap();
                let shares = written.members.is_empty() || written.members.iter().any(|member| edit.members.contains(&member.mr));
                proptest::prop_assert!(shares || !written.id.is_stack(), "{:?} on {:?}", edit, written);
                memories[*who] = std::mem::take(&mut memories[*who]).with_edit(&edit);
            }
        }
    }
}

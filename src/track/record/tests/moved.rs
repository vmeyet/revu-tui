//! What follows a plan whose file moved, when only its text tells it is the same one.
use super::*;

pub(super) const TEXT: &str = "# Export\n\n## Steps\n- [ ] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Bar.** Needs A.\n";

pub(super) fn plans<const N: usize>(files: [(&str, &str); N]) -> Plans {
    plans_of(files.into_iter())
}

fn plans_of<'a>(files: impl Iterator<Item = (&'a str, &'a str)>) -> Plans {
    let parse = |(path, text): (&str, &str)| Plan::parse(path, text).unwrap().with_my_change(true);
    Plans { project: "acme/widgets".into(), plans: files.map(parse).collect() }
}

fn saying(number: u64, description: &str) -> QueueMr {
    QueueMr { description: description.into(), ..mr(number, "nina", &format!("w{number}"), "main") }
}

/// The plan `Mine` at `PATH`: `!1`, which links step A, merged, `!5` put in step B, and `!8` refused.
fn worked_on() -> (Memory, Sections) {
    let old = plans([(PATH, TEXT)]);
    let linked = saying(1, &format!("Plan: {PATH}#A"));
    let left = open([saying(5, "It does step B."), saying(8, "It does step C.")]);
    let memory = landed(Memory::default(), &open([std::slice::from_ref(&linked), left.mine.as_slice()].concat()), Some(&old));
    let track = tracks(&memory, &left, Some(&old)).remove(0);
    let choose = |number, choice| Edit::of_mr(&track, MrKey::new("acme/widgets", number), Some(choice), today());
    let memory = memory.with_edit(&choose(5, Choice::Added(StepId("B".into())))).with_edit(&choose(8, Choice::Refused));
    let memory = memory.with_edit(&Edit::of_track(&track, TrackField::Name, TrackText::parse("Mine"), today()));
    (seen(memory.with_found(vec![found(&linked, MrState::Merged)]), &left, Some(&old)), left)
}

/// The first track in short: `path Mine: A Merged !1, …`.
fn summary(memory: &Memory, sections: &Sections, plans: &Plans) -> String {
    let track = tracks(memory, sections, Some(plans)).remove(0);
    let mrs = |step: &crate::track::Step| step.every_mr().map(|mr| format!(" !{}", mr.number)).collect::<String>();
    let steps: Vec<String> = track.steps.iter().map(|step| format!("{} {:?}{}", step.id, step.stage, mrs(step))).collect();
    format!("{} {}: {}", track.id.path().unwrap(), track.name, steps.join(", "))
}

#[test]
fn a_moved_plan_keeps_its_name_its_merged_steps_and_what_the_reader_chose() {
    let (memory, left) = worked_on();
    let ticked = TEXT.replace("[ ] **A", "[x] **A");
    let new = plans([(MOVED, &ticked)]);
    let expected = format!("{MOVED} Mine: A Merged !1, B InReview !5, C CanStart");
    assert_eq!(summary(&memory, &left, &new), expected, "at once");
    let memory = landed(memory, &left, Some(&new));
    assert_eq!(summary(&memory, &left, &new), expected, "and once saved");
    let read_back: Records = serde_json::from_str(&serde_json::to_string(&memory.records).unwrap()).unwrap();
    assert_eq!(read_back, memory.records);
    assert_eq!(choices(&memory), [(format!("acme/widgets:{MOVED}"), vec![5], vec![8])]);
    assert_eq!(
        summary(&landed(memory, &left, Some(&plans([(PATH, TEXT)]))), &left, &plans([(PATH, TEXT)]))[..PATH.len()],
        *PATH,
        "and back"
    );
}

#[test]
fn a_moved_plan_with_no_mr_renamed_before_its_move_is_saved_keeps_its_description() {
    let (old, new, none) = (plans([(PATH, TEXT)]), plans([(MOVED, TEXT)]), open([]));
    let write = |memory: Memory, plans: &Plans, field, words: &str| {
        let track = tracks(&memory, &none, Some(plans)).remove(0);
        landed(memory.with_edit(&Edit::of_track(&track, field, TrackText::parse(words), today())), &none, Some(plans))
    };
    let described = write(Memory::default(), &old, TrackField::Description, "For finance");
    let renamed = write(described, &new, TrackField::Name, "Newer");
    let track = tracks(&renamed, &none, Some(&new)).remove(0);
    assert_eq!((track.id.path(), track.name.as_str()), (Some(MOVED), "Newer"));
    assert!(format!("{:?}", track.description).contains("For finance"), "{:?}", track.description);
    assert_eq!(kept(&renamed).len(), 1, "{:?}", kept(&renamed));
}

#[test]
fn a_copy_of_a_plan_the_reader_names_takes_nothing_from_the_first_one() {
    let (old, both, none) = (plans([(PATH, TEXT)]), plans([(PATH, TEXT), (MOVED, TEXT)]), open([]));
    let track = tracks(&Memory::default(), &none, Some(&old)).remove(0);
    let described = Memory::default().with_edit(&Edit::of_track(&track, TrackField::Description, TrackText::parse("For finance"), today()));
    let described = landed(described, &none, Some(&old));
    let copy = tracks(&described, &none, Some(&both)).into_iter().find(|track| track.id.path() == Some(MOVED)).unwrap();
    let named = described.with_edit(&Edit::of_track(&copy, TrackField::Name, TrackText::parse("Copy"), today()));
    let left = landed(landed(named, &none, Some(&both)), &none, Some(&plans([(MOVED, TEXT)])));
    let copy = tracks(&left, &none, Some(&plans([(MOVED, TEXT)]))).remove(0);
    assert!(!format!("{:?}", copy.description).contains("For finance"), "{:?}", copy.description);
}

#[test]
fn a_refused_mr_stays_refused_when_it_names_the_new_path_of_the_plan() {
    let (memory, _) = worked_on();
    let (new, sections) = (plans([(MOVED, TEXT)]), open([saying(8, &format!("Part of {MOVED}.\nIt does step C."))]));
    let guesses = |memory: &Memory| tracks(memory, &sections, Some(&new))[0].guesses.len();
    assert_eq!((guesses(&memory), guesses(&landed(memory.clone(), &sections, Some(&new)))), (0, 0));
}

#[test]
fn a_plan_revu_cannot_be_sure_of_takes_nothing_from_the_one_that_is_gone() {
    let (memory, left) = worked_on();
    let unsure = [
        plans([(MOVED, &TEXT.replace("Rows", "Lines"))]),
        plans([(MOVED, &TEXT.replace("# Export", "# Import"))]),
        plans([(MOVED, &TEXT.replace("## Steps", "## Goal\nFor finance.\n\n## Steps"))]),
        plans([(MOVED, TEXT), ("docs/plans/copy.md", TEXT)]),
    ];
    for new in unsure {
        assert!(!summary(&memory, &left, &new).contains("Mine"), "{new:?}");
        let gone = TrackId::Plan { project: "acme/widgets".into(), path: PATH.into() };
        assert_eq!(landed(memory.clone(), &left, Some(&new)).choice_of(&gone, &left.mine[1].key()), Some(&Choice::Refused));
    }
}

#[test]
fn a_copy_known_beside_a_plan_takes_nothing_from_it_once_that_one_is_gone() {
    let (memory, left) = worked_on();
    let of_copy = open([left.mine.as_slice(), &[saying(9, &format!("Plan: {MOVED}#A"))]].concat());
    let memory = landed(memory, &of_copy, Some(&plans([(PATH, TEXT), (MOVED, TEXT)])));
    assert_eq!(summary(&memory, &of_copy, &plans([(MOVED, TEXT)])), format!("{MOVED} Export: A InReview !9, B Waits, C Waits"));
}

#[test]
fn a_choice_made_on_a_moved_plan_before_it_was_saved_joins_the_ones_made_before() {
    let (memory, left) = worked_on();
    let new = plans([(MOVED, TEXT)]);
    let track = tracks(&memory, &left, Some(&new)).remove(0);
    let edited = memory.with_edit(&Edit::of_mr(&track, MrKey::new("acme/widgets", 7), Some(Choice::Refused), today()));
    assert_eq!(choices(&landed(edited, &left, Some(&new))), [(format!("acme/widgets:{MOVED}"), vec![5], vec![7, 8])]);
}

#[test]
fn a_plan_deleted_beside_one_that_reads_the_same_gives_it_nothing() {
    let (memory, left) = worked_on();
    let both = plans([(PATH, TEXT), (MOVED, TEXT)]);
    let memory = landed(memory, &left, Some(&both));
    assert!(!summary(&memory, &left, &plans([(MOVED, TEXT)])).contains("Mine"));
}

#[test]
fn a_plan_that_comes_once_the_other_was_seen_gone_is_another_one() {
    let (memory, left) = worked_on();
    let memory = landed(memory, &left, Some(&plans([])));
    assert!(!summary(&memory, &left, &plans([(MOVED, TEXT)])).contains("Mine"));
}

#[test]
fn a_plan_that_moves_where_a_deleted_one_was_does_not_join_it() {
    const IMPORT: &str = "# Import\n\n## Steps\n- [ ] **A. Read.**\n- [ ] **B. Write.**\n";
    let (memory, left) = worked_on();
    let of_import = open([left.mine.as_slice(), &[saying(2, &format!("Plan: {MOVED}#B"))]].concat());
    let memory = landed(memory, &of_import, Some(&plans([(PATH, TEXT), (MOVED, IMPORT)])));
    let memory = memory.with_found(vec![found(&of_import.mine[2], MrState::Merged)]);
    let memory = landed(memory, &left, Some(&plans([(PATH, TEXT)])));
    let before: Vec<Record> = memory.records.0.clone();
    let memory = landed(memory, &left, Some(&plans([(MOVED, TEXT)])));
    let mine = |records: &[Record]| records.iter().find(|record| record.id.path() == Some(PATH)).unwrap().members.clone();
    assert_eq!(mine(&memory.records.0), mine(&before));
}

#[test]
fn an_answer_given_while_a_revu_still_shows_the_old_path_goes_to_the_plan_that_moved() {
    let (memory, left) = worked_on();
    let (old, new) = (plans([(PATH, TEXT)]), plans([(MOVED, TEXT)]));
    let shown = tracks(&memory, &left, Some(&old)).remove(0);
    let memory =
        landed(memory, &left, Some(&new)).with_edit(&Edit::of_mr(&shown, MrKey::new("acme/widgets", 7), Some(Choice::Refused), today()));
    assert_eq!(choices(&memory), [(format!("acme/widgets:{MOVED}"), vec![5], vec![7, 8])]);
}

#[test]
fn a_name_given_to_a_new_plan_where_another_one_was_leaves_the_name_of_that_one() {
    let (memory, left) = worked_on();
    let memory = landed(memory, &left, Some(&plans([(MOVED, TEXT)])));
    let new = plans([(PATH, "# Import\n\n## Steps\n- [ ] **B. Write.**\n")]);
    let import = tracks(&Memory::default(), &open([]), Some(&new)).remove(0);
    let memory = memory.with_edit(&Edit::of_track(&import, TrackField::Name, TrackText::parse("Newer"), today()));
    assert!(summary(&memory, &left, &plans([(MOVED, TEXT)])).starts_with(&format!("{MOVED} Mine")));
}

#[test]
fn a_plan_with_a_name_and_no_mr_keeps_its_name_when_it_moves() {
    let (old, none) = (plans([(PATH, TEXT)]), open([]));
    let track = tracks(&Memory::default(), &none, Some(&old)).remove(0);
    let named = Memory::default().with_edit(&Edit::of_track(&track, TrackField::Name, TrackText::parse("Mine"), today()));
    let changed = TEXT.replace("Bar", "Progress bar");
    let memory = landed(landed(named, &none, Some(&old)), &none, Some(&plans([(PATH, &changed)])));
    assert!(summary(&memory, &none, &plans([(MOVED, &changed)])).starts_with(&format!("{MOVED} Mine")));
}

#[test]
fn a_plan_written_where_another_one_was_takes_its_mrs_along_when_it_moves_too() {
    const IMPORT: &str = "# Import\n\n## Steps\n- [ ] **A. Read.**\n- [ ] **B. Write.**\n";
    let (memory, left) = worked_on();
    let memory = landed(memory, &left, Some(&plans([(MOVED, TEXT)])));
    let of_import = saying(2, &format!("Plan: {PATH}#B"));
    let queue = open([left.mine.as_slice(), std::slice::from_ref(&of_import)].concat());
    let memory = landed(memory, &queue, Some(&plans([(MOVED, TEXT), (PATH, IMPORT)])));
    let memory = memory.with_found(vec![found(&of_import, MrState::Merged)]);
    let after = plans([(MOVED, TEXT), ("docs/plans/a.md", IMPORT)]);
    let memory = landed(memory, &left, Some(&after));
    let merged = |memory: &Memory| {
        let steps = tracks(memory, &left, Some(&after)).into_iter().flat_map(|track| track.steps);
        let merged = steps.filter(|step| step.every_mr().any(|mr| mr.number == 2));
        merged.map(|step| step.name).collect::<Vec<_>>()
    };
    assert_eq!(merged(&memory), ["Write"]);
}

proptest::proptest! {
    /// Of three files that may read the same, each there or not at each turn, with an MR that links one of them.
    #[test]
    fn a_queue_seen_twice_changes_the_memory_once(
        turns in proptest::collection::vec((proptest::collection::vec(proptest::option::of(proptest::bool::ANY), 3), 0..3_usize, 0..3_usize), 1..6),
    ) {
        let paths = [PATH, MOVED, "docs/plans/two.md"];
        let import = TEXT.replace("# Export", "# Import");
        let mut memory = Memory::default();
        for (files, linked, other) in turns {
            let files = files.into_iter().zip(paths).filter_map(|(text, path)| Some((path, if text? { TEXT } else { import.as_str() })));
            let now = plans_of(files);
            let queue = open([saying(1, &format!("Plan: {}#A", paths[linked])), saying(2, &format!("Plan: {}#B", paths[other]))]);
            let had = memory.records.members().count();
            if let Some(sighting) = memory.new_sighting(&tracks(&memory, &queue, Some(&now)), &queue, Some(&now), today()) {
                memory = memory.with_sighting(&sighting);
                proptest::prop_assert_eq!(&memory.clone().with_sighting(&sighting).records, &memory.records);
            }
            proptest::prop_assert!(memory.records.members().count() >= had);
            let again = memory.new_sighting(&tracks(&memory, &queue, Some(&now)), &queue, Some(&now), today());
            proptest::prop_assert!(again.is_none());
            if let Some(track) = tracks(&memory, &queue, Some(&now)).first() {
                memory = memory.with_edit(&Edit::of_track(track, TrackField::Name, TrackText::parse(paths[linked]), today()));
            }
        }
    }
}

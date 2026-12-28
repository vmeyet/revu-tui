//! The order and the archive of the reader: kept, followed, and forgotten with their track.
use super::moved::{TEXT, plans};
use super::*;
use crate::track::{Move, can_start, moved_past_next, waits_on_me};
use chrono::Duration;
use vtui::toward::Toward;

const IMPORT: &str = "docs/plans/import-plan.md";

/// Two stacked MRs of `author`, `!10` and `!11` for 10, that changed `days` later and do not wait on me.
fn pair(base: u64, author: &str, days: i64) -> [QueueMr; 2] {
    let (low, high) = (format!("low-{base}"), format!("high-{base}"));
    let changed = |mr: QueueMr| QueueMr { updated_at: mr.updated_at + Duration::days(days), merge_verdict: MergeVerdict::NotAllowed, ..mr };
    [changed(mr(base, author, &low, "main")), changed(mr(base + 1, author, &high, &low))]
}

/// Three stacks of mine, which show as 30, 20, 10 until one moves.
fn three() -> Sections {
    open([pair(10, "nina", 1), pair(20, "nina", 2), pair(30, "nina", 3)].concat())
}

/// The first MR of each track, from the top.
fn order(memory: &Memory, sections: &Sections) -> Vec<u64> {
    tracks(memory, sections, None).iter().map(first_mr).collect()
}

fn first_mr(track: &Track) -> u64 {
    track.every_mr().next().unwrap().number
}

fn track_of(memory: &Memory, sections: &Sections, base: u64) -> Track {
    tracks(memory, sections, None).into_iter().find(|track| first_mr(track) == base).unwrap()
}

/// `memory` once the track `base` went one card up or down with the plans not read, as the cache holds it after a restart.
fn moved(memory: Memory, sections: &Sections, base: u64, toward: Toward) -> Memory {
    let id = track_of(&memory, sections, base).id;
    placed(memory, &id, sections, None, toward)
}

fn placed(memory: Memory, id: &TrackId, sections: &Sections, plans: Option<&Plans>, toward: Toward) -> Memory {
    let edits = moved_past_next(&memory, &tracks(&memory, sections, plans), id, toward, today()).unwrap();
    restarted(edits.iter().fold(memory, Memory::with_edit))
}

fn restarted(memory: Memory) -> Memory {
    let records = serde_json::from_str(&serde_json::to_string(&memory.records).unwrap()).unwrap();
    Memory { records, ..memory }
}

/// `memory` once the reader put `track` in the archive, or took it out.
fn archived(memory: Memory, track: &Track) -> Memory {
    restarted(memory.with_edit(&Edit::of_archive(track, today())))
}

fn is_archived(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<bool> {
    tracks(memory, sections, plans).iter().map(Track::is_archived).collect()
}

fn thirty_down() -> Memory {
    moved(landed(Memory::default(), &three(), None), &three(), 30, Toward::Next)
}

#[test]
fn the_order_is_todays_until_a_track_moves_and_is_then_kept() {
    let memory = landed(Memory::default(), &three(), None);
    assert_eq!(order(&memory, &three()), [30, 20, 10]);
    let memory = moved(memory, &three(), 30, Toward::Next);
    assert_eq!(order(&memory, &three()), [20, 30, 10]);
    assert_eq!(order(&landed(memory.clone(), &three(), None), &three()), [20, 30, 10], "once a queue landed too");
    assert_eq!(order(&moved(memory, &three(), 10, Toward::Previous), &three()), [20, 10, 30]);
}

#[test]
fn a_second_move_changes_the_two_tracks_it_swaps_and_no_other() {
    let memory = thirty_down();
    let shown = tracks(&memory, &three(), None);
    let past = |at: usize, toward| moved_past_next(&memory, &shown, &shown[at].id, toward, today()).map(|edits| edits.len());
    assert_eq!((past(1, Toward::Next), past(0, Toward::Previous), past(2, Toward::Next)), (Some(2), None, None));
}

#[test]
fn a_track_that_starts_waiting_on_me_stays_where_the_reader_put_it() {
    let mut sections = three();
    sections.mine[0].merge_verdict = MergeVerdict::Mergeable;
    assert_eq!(order(&landed(Memory::default(), &sections, None), &sections)[0], 10, "it goes first while nobody moved any");
    assert_eq!(order(&thirty_down(), &sections), [20, 30, 10]);
}

#[test]
fn new_tracks_come_on_top_the_last_started_first_whatever_waits_on_me() {
    let mut sections = open([three().mine, pair(40, "nina", 5).into(), pair(50, "nina", 0).into()].concat());
    assert_eq!(order(&thirty_down(), &sections), [50, 40, 20, 30, 10]);
    sections.mine[6].merge_verdict = MergeVerdict::Mergeable;
    assert_eq!(order(&thirty_down(), &sections), [50, 40, 20, 30, 10]);
}

#[test]
fn a_finished_track_goes_last_and_neither_passes_nor_is_passed_by_the_others() {
    let left = open(three().mine.split_off(2));
    let merged = three().mine[..2].iter().map(|mr| found(mr, MrState::Merged)).collect();
    let memory = moved(moved(thirty_down(), &three(), 10, Toward::Previous), &three(), 10, Toward::Previous);
    assert_eq!(order(&memory, &three()), [10, 20, 30]);
    let memory = landed(memory.with_found(merged), &left, None);
    assert_eq!(order(&memory, &left), [20, 30, 10]);
    let shown = tracks(&memory, &left, None);
    let past = |at: usize, toward| moved_past_next(&memory, &shown, &shown[at].id, toward, today());
    assert_eq!((past(1, Toward::Next), past(2, Toward::Previous)), (None, None));
}

#[test]
fn a_track_out_of_the_archive_is_back_where_it_was() {
    let memory = archived(thirty_down(), &track_of(&thirty_down(), &three(), 30));
    assert_eq!(is_archived(&memory, &three(), None), [false, true, false]);
    let memory = moved(memory, &three(), 10, Toward::Previous);
    assert_eq!(order(&memory, &three()), [10, 30, 20], "the archived one is passed as if it were not there");
    let back = archived(memory.clone(), &track_of(&memory, &three(), 30));
    assert_eq!((order(&back, &three()), is_archived(&back, &three(), None)), (vec![10, 30, 20], vec![false; 3]));
}

#[test]
fn an_archived_track_stays_so_with_a_new_mr_and_still_asks_for_my_review() {
    let sections = Sections { open: pair(10, "omar", 0).into(), ..Sections::default() };
    let memory = landed(Memory::default(), &sections, None);
    let memory = archived(memory.clone(), &tracks(&memory, &sections, None)[0]);
    let more = Sections { to_review: vec![mr(12, "omar", "third", "high-10")], ..sections };
    let memory = landed(memory, &more, None);
    let found = tracks(&memory, &more, None);
    assert_eq!((found.len(), found[0].is_archived(), found[0].steps.len()), (1, true, 3));
    assert_eq!(waits_on_me(&found).iter().map(|waiting| waiting.next_move).collect::<Vec<_>>(), [Move::Review]);
}

#[test]
fn an_archived_plan_with_no_mr_offers_no_step_to_start() {
    let (plan, none) = (plans([(PATH, TEXT)]), open([]));
    let track = tracks(&Memory::default(), &none, Some(&plan)).remove(0);
    let memory = archived(Memory::default(), &track);
    let startable = |memory: &Memory| can_start(&tracks(memory, &none, Some(&plan))).len();
    assert_eq!((startable(&Memory::default()), startable(&memory)), (1, 0));
    assert_eq!(startable(&archived(memory.clone(), &tracks(&memory, &none, Some(&plan))[0])), 1, "once out of it");
}

#[test]
fn the_rank_and_the_archive_follow_a_plan_whose_file_moved() {
    let import = TEXT.replace("# Export", "# Import");
    let (old, new, none) = (plans([(PATH, TEXT), (IMPORT, &import)]), plans([(MOVED, TEXT), (IMPORT, &import)]), open([]));
    let paths = |memory: &Memory, plans| {
        let shown = tracks(memory, &none, Some(plans));
        shown.into_iter().map(|track| (track.id.path().unwrap().to_owned(), track.is_archived())).collect::<Vec<_>>()
    };
    let shown = tracks(&Memory::default(), &none, Some(&old));
    let edits = moved_past_next(&Memory::default(), &shown, &shown[0].id, Toward::Next, today()).unwrap();
    let memory = edits.iter().fold(Memory::default(), Memory::with_edit);
    let first = tracks(&memory, &none, Some(&old)).into_iter().find(|track| track.id.path() == Some(PATH)).unwrap();
    let memory = landed(archived(memory, &first), &none, Some(&old));
    let before = paths(&memory, &old);
    let after: Vec<(String, bool)> =
        before.iter().map(|(path, is)| (if path == PATH { MOVED.into() } else { path.clone() }, *is)).collect();
    assert!(before.contains(&(PATH.to_owned(), true)));
    assert_eq!(paths(&memory, &new), after, "at once");
    assert_eq!(paths(&landed(memory, &none, Some(&new)), &new), after, "and once saved");
}

#[test]
fn every_stack_of_an_archived_plan_is_archived_while_the_plans_are_not_read() {
    let sections = open(
        [pair(10, "nina", 0), pair(20, "nina", 0)]
            .concat()
            .into_iter()
            .map(|mr| {
                let step = if mr.number < 20 { "A" } else { "B" };
                QueueMr { description: format!("Plan: {PATH}#{step}"), ..mr }
            })
            .collect::<Vec<_>>(),
    );
    let plan = plans([(PATH, TEXT)]);
    let memory = landed(Memory::default(), &sections, Some(&plan));
    let memory = archived(memory.clone(), &tracks(&memory, &sections, Some(&plan))[0]);
    assert_eq!(is_archived(&memory, &sections, None), [true, true]);
}

#[test]
fn an_archived_stack_does_not_take_a_plan_on_the_page_to_the_archive() {
    let [low, high] = pair(10, "nina", 0);
    let of_plan = |mr: QueueMr| QueueMr { description: format!("Plan: {PATH}#A"), ..mr };
    let plan = plans([(PATH, TEXT)]);
    let sections = open([low.clone(), high.clone(), of_plan(mr(1, "nina", "job", "main"))]);
    let memory = landed(Memory::default(), &sections, Some(&plan));
    let stack = tracks(&memory, &sections, Some(&plan)).into_iter().find(|track| track.id.is_stack()).unwrap();
    let joined = open([of_plan(low), high, of_plan(mr(1, "nina", "job", "main"))]);
    assert_eq!(is_archived(&archived(memory, &stack), &joined, Some(&plan)), [false]);
}

#[test]
fn an_archived_plan_is_kept_while_its_file_is_there_and_forgotten_like_any_other_after() {
    let (plan, none) = (plans([(PATH, TEXT)]), open([]));
    let track = tracks(&Memory::default(), &none, Some(&plan)).remove(0);
    let memory = landed(archived(Memory::default(), &track), &none, Some(&plan));
    let left = |memory: &Memory, days| memory.records.clone().without_old(days_later(days), |_| true).0.len();
    assert_eq!(left(&memory, 1000), 1);
    let gone = landed(memory, &none, Some(&plans([])));
    assert_eq!([179, 180].map(|days| left(&gone, days)), [1, 0]);
}

#[test]
fn an_archived_stack_is_kept_while_an_mr_of_it_may_be_open() {
    let sections = open(pair(10, "nina", 0));
    let memory = landed(Memory::default(), &sections, None);
    let memory = archived(memory.clone(), &tracks(&memory, &sections, None)[0]);
    let left = |merged: &[u64]| memory.records.clone().without_old(days_later(180), |mr| merged.contains(&mr.number)).0.len();
    assert_eq!((left(&[10]), left(&[10, 11])), (1, 0));
}

#[test]
fn a_place_on_the_page_does_not_make_a_track_show_longer() {
    let memory = thirty_down();
    let left = landed_over(&tracks(&memory, &three(), None), memory, &open([]), None);
    let late =
        |memory: Memory, edit: Edit| shown_after(33, &memory.with_edit(&Edit { written_on: days_later(20), ..edit }), &open([]), None);
    let track = track_of(&left, &open([]), 30);
    assert_eq!(late(left, Edit::of_archive(&track, today())), 0);
}

/// The plan files and the first MR of the stacks, from the top.
fn ids(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<String> {
    tracks(memory, sections, plans)
        .iter()
        .map(|track| track.id.path().map_or_else(|| format!("!{}", first_mr(track)), str::to_owned))
        .collect()
}

/// Two plans of mine then the stacks `!20` and `!10`, all with a rank and saved.
fn plans_and_stacks() -> (Memory, Sections, Plans) {
    let plans = plans([(PATH, TEXT), (IMPORT, &TEXT.replace("# Export", "# Import"))]);
    let sections = open([pair(10, "nina", 1), pair(20, "nina", 2)].concat());
    let ranked = |memory: Memory, id: &str| {
        let shown = tracks(&memory, &sections, Some(&plans));
        let at = ids(&memory, &sections, Some(&plans)).iter().position(|shown| shown == id).unwrap();
        (0..at).fold(memory, |memory, _| placed(memory, &shown[at].id, &sections, Some(&plans), Toward::Previous))
    };
    let memory = ["!10", "!20", IMPORT, PATH].into_iter().fold(landed(Memory::default(), &sections, Some(&plans)), ranked);
    assert_eq!(ids(&memory, &sections, Some(&plans)), [PATH, IMPORT, "!20", "!10"]);
    (memory, sections, plans)
}

#[test]
fn a_move_before_the_plans_are_read_leaves_them_where_they_were() {
    let (memory, sections, plans) = plans_and_stacks();
    let memory = moved(memory, &sections, 10, Toward::Previous);
    assert_eq!(ids(&memory, &sections, Some(&plans)), [PATH, IMPORT, "!10", "!20"]);
}

#[test]
fn a_new_track_moved_before_the_plans_are_read_takes_the_rank_of_no_hidden_one() {
    let (memory, sections, plans) = plans_and_stacks();
    let more = open([sections.mine, pair(30, "nina", 3).into()].concat());
    let memory = moved(memory, &more, 30, Toward::Next);
    assert_eq!(ids(&memory, &more, None), ["!20", "!30", "!10"]);
    assert_eq!(ids(&memory, &more, Some(&plans)), ["!20", PATH, IMPORT, "!30", "!10"]);
}

#[test]
fn two_tracks_with_one_rank_still_swap() {
    let edits = [10, 20].map(|base| Edit::of_rank(&track_of(&thirty_down(), &three(), base), 1, today()));
    let memory = edits.iter().fold(thirty_down(), Memory::with_edit);
    let before = order(&memory, &three());
    let after = order(&moved(memory, &three(), before[1], Toward::Previous), &three());
    assert_eq!(after, [before[1], before[0], before[2]]);
}

#[test]
fn an_archived_stack_does_not_take_a_plan_with_no_mr_to_the_archive() {
    let [low, high] = pair(10, "nina", 0);
    let plan = plans([(PATH, TEXT)]);
    let sections = open([low.clone(), high.clone()]);
    let memory = landed(Memory::default(), &sections, Some(&plan));
    let stack = tracks(&memory, &sections, Some(&plan)).into_iter().find(|track| track.id.is_stack()).unwrap();
    let joined = open([QueueMr { description: format!("Plan: {PATH}#A"), ..low }, high]);
    let memory = archived(memory, &stack);
    assert_eq!(is_archived(&memory, &joined, Some(&plan)), [false]);
    assert_eq!(is_archived(&landed(memory, &joined, Some(&plan)), &joined, Some(&plan)), [false], "nor once saved");
}

#[test]
fn an_archived_plan_whose_file_moved_comes_back_at_once() {
    let (old, new, none) = (plans([(PATH, TEXT)]), plans([(MOVED, TEXT)]), open([]));
    let track = tracks(&Memory::default(), &none, Some(&old)).remove(0);
    let memory = landed(archived(Memory::default(), &track), &none, Some(&old));
    let there = tracks(&memory, &none, Some(&new)).remove(0);
    assert!(there.is_archived());
    let back = archived(memory, &there);
    assert_eq!(is_archived(&back, &none, Some(&new)), [false]);
    assert_eq!(is_archived(&landed(back, &none, Some(&new)), &none, Some(&new)), [false], "and once saved");
}

#[test]
fn the_order_stays_the_readers_once_every_track_with_a_rank_left_the_page() {
    let mut sections = open([pair(40, "nina", 0), pair(50, "nina", 1)].concat());
    sections.mine[0].merge_verdict = MergeVerdict::Mergeable;
    assert_eq!(order(&landed(Memory::default(), &sections, None), &sections), [40, 50]);
    assert_eq!(order(&landed(thirty_down(), &sections, None), &sections), [50, 40]);
}

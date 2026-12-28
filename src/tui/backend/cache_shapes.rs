//! Cache files as revu has written them: a type that no longer reads one makes the cache drop it,
//! and with it the reader's pins, viewed files and drafts.
use super::MrState;
use crate::cache::Entry;
use crate::forge::{Coverage, DiffFile, Discussion, Draft as HeldDraft, FoundMr, JobReports, MergeVerdict, Mr, MrKey, Queue, Size};
use crate::tui::app::QueueView;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeSet;

/// `json` reads as `T` and writes back the same JSON.
fn reads_back<T: DeserializeOwned + Serialize>(json: &str) {
    let read: T = serde_json::from_str(json).unwrap();
    let expected: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), expected);
}

#[test]
fn a_cached_mr_reads_back_unchanged() {
    reads_back::<Entry<Mr>>(include_str!("fixtures/mr.json"));
}

#[test]
fn an_mr_cached_before_revu_read_the_merge_verdict_still_reads_and_is_not_mergeable() {
    let mut older: serde_json::Value = serde_json::from_str(include_str!("fixtures/mr.json")).unwrap();
    older["value"].as_object_mut().unwrap().remove("merge_verdict");
    let read: Entry<Mr> = serde_json::from_value(older).unwrap();
    assert_eq!(read.value.merge_verdict, MergeVerdict::Unknown);
}

#[test]
fn a_cached_commit_diff_reads_back_unchanged() {
    reads_back::<Vec<DiffFile>>(include_str!("fixtures/commit_diff.json"));
}

#[test]
fn cached_threads_read_back_unchanged() {
    reads_back::<Vec<Discussion>>(include_str!("fixtures/discussions.json"));
}

#[test]
fn threads_cached_before_a_note_said_its_kind_and_lines_still_read() {
    let mut older: serde_json::Value = serde_json::from_str(include_str!("fixtures/discussions.json")).unwrap();
    older[0]["notes"][0].as_object_mut().unwrap().retain(|field, _| field != "kind" && field != "lines");
    let read: Vec<Discussion> = serde_json::from_value(older).unwrap();
    assert_eq!((read[0].notes[0].kind, read[0].notes[0].lines), (None, None));
}

#[test]
fn cached_drafts_read_back_unchanged() {
    reads_back::<Vec<HeldDraft>>(include_str!("fixtures/drafts.json"));
}

#[test]
fn cached_plan_files_read_back_unchanged() {
    reads_back::<crate::plans::PlanFiles>(include_str!("fixtures/plans.json"));
}

#[test]
fn pins_read_back_unchanged() {
    reads_back::<BTreeSet<MrKey>>(include_str!("fixtures/pins.json"));
}

#[test]
fn the_tracks_read_back_unchanged() {
    reads_back::<crate::track::Records>(include_str!("fixtures/tracks.json"));
}

#[test]
fn what_jev_said_of_the_steps_an_mr_may_do_reads_back_unchanged() {
    reads_back::<crate::track::Scored>(include_str!("fixtures/scored.json"));
}

#[test]
fn the_mrs_of_tracks_that_left_the_queue_read_back_unchanged() {
    reads_back::<Vec<FoundMr>>(include_str!("fixtures/unlisted_mrs.json"));
}

#[test]
fn a_session_the_reader_opened_reads_back_unchanged() {
    reads_back::<crate::agent::ReadSession>(include_str!("fixtures/read_session.json"));
}

#[test]
fn the_overviews_of_tracks_read_back_unchanged() {
    reads_back::<crate::track_store::KeptOverviews>(include_str!("fixtures/overviews.json"));
}

#[test]
fn the_count_of_overviews_asked_for_reads_back_unchanged() {
    reads_back::<super::overviews::Runs>(r#"{"day": "2026-09-22", "count": 7}"#);
}

#[test]
fn a_saved_state_reads_back_unchanged() {
    reads_back::<MrState>(include_str!("fixtures/state.json"));
}

#[test]
fn a_queue_view_reads_back_unchanged() {
    reads_back::<QueueView>(include_str!("fixtures/queue_view.json"));
}

#[test]
fn a_queue_view_saved_with_a_sort_order_still_reads() {
    let old: QueueView = serde_json::from_str(r#"{"order":"author","closed_sections":["DONE"]}"#).unwrap();
    assert_eq!(old.closed_sections, BTreeSet::from(["DONE".to_owned()]));
}

#[test]
fn a_cached_queue_reads_back_unchanged() {
    reads_back::<Entry<Queue>>(include_str!("fixtures/queue.json"));
}

#[test]
fn a_queue_cached_before_its_rows_held_a_merge_verdict_still_reads_and_none_is_mergeable() {
    let mut older: serde_json::Value = serde_json::from_str(include_str!("fixtures/queue.json")).unwrap();
    older["value"]["authored"][0].as_object_mut().unwrap().remove("merge_verdict");
    let read: Entry<Queue> = serde_json::from_value(older).unwrap();
    assert_eq!(read.value.authored[0].merge_verdict, MergeVerdict::Unknown);
}

#[test]
fn a_cached_size_reads_back_unchanged() {
    reads_back::<Size>(include_str!("fixtures/size.json"));
}

#[test]
fn the_coverage_of_an_mr_reads_back_unchanged() {
    reads_back::<Coverage>(include_str!("fixtures/coverage.json"));
}

#[test]
fn the_reports_of_the_jobs_of_an_mr_read_back_unchanged() {
    reads_back::<JobReports>(include_str!("fixtures/job_reports.json"));
}

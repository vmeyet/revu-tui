//! Invented queue rows the track tests share.
use crate::forge::{MergeVerdict, QueueMr, Where};
use chrono::{Duration, TimeZone, Utc};

/// An open MR nobody was asked to review, created `number` hours into September.
pub(crate) fn mr(number: u64, author: &str, source: &str, target: &str) -> QueueMr {
    let base = Utc.with_ymd_and_hms(2026, 9, 1, 0, 0, 0).unwrap();
    QueueMr {
        host: Where::Main,
        number,
        project: "acme/widgets".into(),
        title: format!("mr {number}"),
        description: String::new(),
        draft: false,
        web_url: String::new(),
        updated_at: base,
        created_at: base + Duration::hours(number.try_into().unwrap()),
        source_branch: source.into(),
        target_branch: target.into(),
        conflicts: false,
        author: author.into(),
        author_name: author.into(),
        approved: false,
        approved_by: vec![],
        approvals_left: None,
        reviewers: vec![],
        merge_verdict: MergeVerdict::Unknown,
        pipeline: None,
        head: None,
        size: None,
        unresolved: 0,
        labels: vec![],
        notes: 0,
        commenters: vec![],
        reason: None,
        worktree: None,
    }
}

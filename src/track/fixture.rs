//! Invented queue rows the track tests share.
use crate::agent::{Session, SessionState, Watched};
use crate::forge::{Hosts, Identities, Kind, MergeVerdict, MrKey, QueueMr, Sections, Where};
use crate::track::{Memory, Overview, Plan, Plans, Sighting, Sources, Track, from_queue};
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::collections::HashMap;
use std::sync::Arc;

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

pub(crate) fn mergeable(mr: QueueMr) -> QueueMr {
    QueueMr { merge_verdict: MergeVerdict::Mergeable, ..mr }
}

/// What nina sees of `sections` on gitlab.com, the tracks too old to show too.
pub(crate) fn tracks(sections: &Sections, plans: Option<&Plans>, memory: &Memory) -> Vec<Track> {
    tracks_with(sections, plans, memory, &[], &HashMap::new())
}

pub(crate) fn tracks_with(
    sections: &Sections,
    plans: Option<&Plans>,
    memory: &Memory,
    sessions: &[Arc<Watched>],
    last_read: &HashMap<MrKey, DateTime<Utc>>,
) -> Vec<Track> {
    let (hosts, me) = (Hosts::one("gitlab.com", Kind::GitLab), "nina".into());
    from_queue(Sources { sections, hosts: &hosts, me: &me, plans, sessions, last_read, looks_for_guesses: true }, memory)
}

/// What `me` sees of `sections`, with no plan.
pub(crate) fn tracks_of(sections: &Sections, hosts: &Hosts, me: &Identities) -> Vec<Track> {
    let sources = Sources { sections, hosts, me, plans: None, sessions: &[], last_read: &HashMap::new(), looks_for_guesses: true };
    from_queue(sources, &Memory::default())
}

/// The session `name`, tied to nothing, that moved an hour after the MRs of `mr`.
pub(crate) fn session(name: &str, state: SessionState) -> Watched {
    let session = Session {
        id: name.into(),
        resume_id: format!("{name}-0000"),
        name: name.into(),
        dir: "/code/widgets".into(),
        live: matches!(state, SessionState::Waiting | SessionState::Working),
        started: None,
        state: Some(state),
    };
    let since = Some(mr(1, "nina", "a", "main").updated_at + Duration::hours(1));
    Watched { session, state, since, question: None, remembered_for: vec![], read_at: None, branch: None, mr_pages: vec![] }
}

/// What a fresh queue of `sections` changes in an empty memory.
pub(crate) fn seen(sections: &Sections) -> Sighting {
    let memory = Memory::default();
    memory.new_sighting(&tracks(sections, None, &memory), sections, None, today()).unwrap()
}

/// The one track of a plan of mine with no MR.
pub(crate) fn plan_track(text: &str) -> Track {
    let plan = Plan::parse("docs/plans/x.md", text).unwrap().with_my_change(true);
    let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
    tracks(&Sections::default(), Some(&plans), &Memory::default()).remove(0)
}

/// The one track of a stack.
pub(crate) fn stack_track(mine: Vec<QueueMr>) -> Track {
    tracks(&Sections { mine, ..Sections::default() }, None, &Memory::default()).remove(0)
}

/// What an AI wrote of `track`: `line`, and `about A` on its step A.
pub(crate) fn overview_of(track: &Track, line: &str) -> Overview {
    let steps = track.steps.iter().map(|step| (step.id.to_string(), format!("about {}", step.id))).collect();
    Overview::new(track, line, &steps, today()).unwrap()
}

/// Every test's day, the one the MRs of `mr` were last changed on.
pub(crate) fn today() -> chrono::NaiveDate {
    mr(1, "nina", "a", "main").updated_at.date_naive()
}

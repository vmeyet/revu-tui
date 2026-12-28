//! Invented tracks the tests of their pages and of the way between them share.
use super::test_support::*;
use super::track_rows::TrackRow;
use crate::forge::{MergeVerdict, Size};
pub(super) use crate::track::fixture::mergeable;
use crate::track::{Plan, Plans};

/// An MR of the `name` stack, its `at`th from the base, that changed `days` ago.
pub(super) fn stacked(number: u64, author: &str, title: &str, (name, at): (&str, u64), days: i64) -> QueueMr {
    let branch = |at: u64| if at == 0 { "main".to_owned() } else { format!("{name}-{at}") };
    let mr = crate::track::fixture::mr(number, author, &branch(at), &branch(at - 1));
    QueueMr {
        title: title.into(),
        updated_at: today() - chrono::Duration::days(days),
        size: Some(Size { files: 3, additions: 180, deletions: 31 }),
        web_url: format!("https://gitlab.com/acme/widgets/-/merge_requests/{number}"),
        ..mr
    }
}

/// Three tracks: mine, whose base can merge; one with wide characters in a long name, whose top waits for my review;
/// one with nothing on me.
pub(super) fn three_tracks() -> Sections {
    let export = |at: u64, title: &str| stacked(410 + at, "nina", title, ("export", at), 2);
    let sync = |at: u64| stacked(1520 + at, "lea", &format!("feat: sync the calendar, part {at}"), ("sync", at), 6);
    Sections {
        mine: vec![
            mergeable(export(1, "feat: export a report of any size")),
            mergeable(export(2, "feat: show the progress of the export")),
            QueueMr { draft: true, ..export(3, "feat: send the export by mail") },
            QueueMr { pipeline: Some(PipelineStatus::Failed), ..export(4, "feat: export to CSV") },
        ],
        to_review: vec![stacked(72, "omar", "fix: retry the 請求書 upload when the network drops in the middle of it", ("upload", 2), 1)],
        open: [
            vec![stacked(71, "omar", "fix: 請求書 upload keeps the 日本語 file name of every invoice sent", ("upload", 1), 4)],
            (1..=9).map(sync).collect(),
        ]
        .concat(),
        ..Sections::default()
    }
}

/// All tracks of `sections`, drawn once as the reader sees them before any key.
pub(super) fn on_tracks(sections: Sections) -> App {
    let mut app = scoped_app();
    app.apply(queue_answer(Some("acme/widgets"), sections, false));
    app.show_all_tracks();
    assert_eq!(app.focus, Focus::Tracks);
    render(&mut app, 110, 60);
    app
}

/// The cursor on the last step of all tracks that waits on me or can start, above the tracks of others.
pub(super) fn select_last_step(app: &mut App) {
    let at = app.tracks.rows().iter().rposition(|row| matches!(row, TrackRow::Waiting(_) | TrackRow::Startable(_)));
    app.tracks.select(at.unwrap());
}

/// The memory of acme/widgets, empty.
pub(super) fn memory_lands() -> Incoming {
    Incoming::TrackMemory { scope: Some("acme/widgets".into()), memory: Box::default() }
}

/// What the forge says is open in acme/widgets.
pub(super) fn queue_lands(sections: Sections) -> Incoming {
    queue_answer(Some("acme/widgets"), sections, false)
}

/// `count` stacks of `author`, none of which waits on me when it is not nina.
pub(super) fn many_tracks(author: &str, count: u64) -> Sections {
    let pair = |at: u64| [1, 2].map(|step| stacked(at * 10 + step, author, &format!("feat: part {at}"), (&format!("many{at}"), step), 3));
    Sections { open: (1..=count).flat_map(pair).collect(), ..Sections::default() }
}

/// The first line of a narrow screen that says `text`, without the borders and the room between its words.
pub(super) fn line_with(app: &mut App, text: &str) -> String {
    let screen = render(app, 60, 50);
    let line = screen.lines().find(|line| line.contains(text)).unwrap_or_else(|| panic!("no {text:?} on:\n{screen}"));
    line.split_whitespace().filter(|word| *word != "│").collect::<Vec<_>>().join(" ")
}

/// The cursor on the step `id` of the page that shows.
pub(super) fn select_step(app: &mut App, id: &str) {
    let (track, page) = app.tracks.page().unwrap();
    let row = page.graph.rows.iter().position(|row| track.steps[row.step].id.to_string() == id).unwrap();
    app.tracks.select(row);
}

/// The diff of `key`, as the forge answers it.
pub(super) fn opened(key: MrKey) -> Incoming {
    let web_url = format!("https://gitlab.com/acme/widgets/-/merge_requests/{}", key.number);
    let mr = Mr { number: key.number, web_url, ..mr() };
    Incoming::Review { key, review: Box::new(Review { mr: mr.into(), ..review() }), cached: None }
}

pub(super) const PLAN: &str = "docs/plans/bulk-export-plan.md";

/// The bulk export plan as the checkout answers it.
pub(super) fn plan_lands() -> Incoming {
    let plan = Plan::parse(PLAN, include_str!("../../track/fixtures/bulk-export-plan.md")).unwrap();
    Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans: vec![plan] }))
}

/// A stack of mine that does the steps B and D of the bulk export plan; the second waits on me.
pub(super) fn stack_of_the_plan() -> Sections {
    let does = |step: &str, mr: QueueMr| QueueMr { description: format!("Plan: {PLAN}#{step}"), ..mr };
    let rows = does("B", QueueMr { merge_verdict: MergeVerdict::NotAllowed, ..stacked(431, "nina", "feat: rows", ("bulk", 1), 1) });
    let link = does("D", QueueMr { pipeline: Some(PipelineStatus::Failed), ..stacked(432, "nina", "feat: link", ("bulk", 2), 1) });
    Sections { mine: vec![rows, link], ..Sections::default() }
}

/// The bulk export plan, with an MR of mine that does its step B and can merge.
pub(super) fn on_plan() -> App {
    let rows =
        QueueMr { description: format!("Plan: {PLAN}#B"), ..mergeable(stacked(420, "nina", "feat: stream the rows", ("rows", 1), 1)) };
    let mut app = on_tracks(Sections { mine: vec![rows], open: many_tracks("lea", 1).open, ..Sections::default() });
    app.apply(plan_lands());
    press(&mut app, "g");
    app
}

/// The page of the bulk export plan, its memory read, with an MR of lea whose description says it does step C.
pub(super) fn on_a_guess() -> App {
    let rows =
        QueueMr { description: format!("Plan: {PLAN}#B"), ..mergeable(stacked(420, "nina", "feat: stream the rows", ("rows", 1), 1)) };
    let mut app = on_tracks(Sections { mine: vec![rows], open: vec![guessed()], ..Sections::default() });
    app.apply(plan_lands());
    app.apply(memory_lands());
    press(&mut app, "g");
    app.handle_key(code(KeyCode::Enter));
    press(&mut app, "G");
    app
}

pub(super) fn guessed() -> QueueMr {
    let description = format!("Part of {PLAN}.\n\nFollows step A, does step C.");
    QueueMr { description, ..stacked(450, "lea", "feat: show how far an export is", ("how-far", 1), 2) }
}

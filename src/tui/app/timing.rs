//! How long opening and idling on a large MR take, in a release build: `cargo test --release -- --ignored timing --nocapture`.
use super::test_support::*;
use crate::agent::{ProjectBranch, SessionState, Watched};
use crate::forge::{FoundMr, MrState};
use crate::track::{Plan, Plans};
use std::time::Instant;

const FILES: usize = 300;
const LINES_PER_FILE: usize = 16;
const LOCK_LINES: usize = 1500;
const THREADS: usize = 40;
const RUNS: usize = 5;

fn source_file(index: usize) -> DiffFile {
    let removed = (0..LINES_PER_FILE / 2).map(|n| format!("-export const value{n} = compute(\"{index}\", {n}) // before"));
    let added = (0..LINES_PER_FILE / 2).map(|n| format!("+export const value{n} = compute(\"{index}\", {n} * 2) // after"));
    let body: Vec<String> = removed.chain(added).collect();
    let path = format!("src/module{index}/file.ts");
    let half = LINES_PER_FILE / 2;
    DiffFile {
        diff: format!("@@ -1,{half} +1,{half} @@\n{}\n", body.join("\n")),
        old_path: path.clone(),
        new_path: path,
        ..DiffFile::default()
    }
}

fn lock_file() -> DiffFile {
    let body: Vec<String> = (0..LOCK_LINES).map(|n| format!("+    \"package-{n}\": {{ \"version\": \"1.0.{n}\" }},")).collect();
    DiffFile {
        diff: format!("@@ -0,0 +1,{LOCK_LINES} @@\n{}\n", body.join("\n")),
        old_path: "package-lock.json".into(),
        new_path: "package-lock.json".into(),
        ..DiffFile::default()
    }
}

fn large_diffs() -> Vec<DiffFile> {
    (0..FILES).map(source_file).chain(std::iter::once(lock_file())).collect()
}

fn thread_on(index: usize) -> Discussion {
    let mut thread: serde_json::Value = serde_json::from_str(include_str!("../../forge/gitlab/fixtures/diff_note.json")).unwrap();
    let first = thread["notes"][0].clone();
    let fence: Vec<String> = (0..10).map(|n| format!("const retry{n} = await charge(card, {n}) // try again")).collect();
    let note = |n: usize| {
        let mut note = first.clone();
        note["id"] = json!(9000 + index * 10 + n);
        note["body"] = json!(format!("Could this read better?\n\n```ts\n{}\n```\n\nnote {n}", fence.join("\n")));
        note["position"]["new_path"] = json!(format!("src/module{index}/file.ts"));
        note["position"]["old_path"] = json!(format!("src/module{index}/file.ts"));
        note["position"]["new_line"] = json!(2);
        note
    };
    thread["id"] = json!(format!("thread{index}"));
    thread["notes"] = json!((0..3).map(note).collect::<Vec<_>>());
    fixture::discussion(&thread.to_string())
}

fn large_discussions() -> Vec<Discussion> {
    (0..THREADS).map(thread_on).collect()
}

fn large_review() -> Review {
    Review::new(mr(), &large_diffs(), large_discussions(), &["package-lock.json".into()])
}

fn opening() -> App {
    let mut app = with_queue();
    app.queue_move(0);
    press(&mut app, "\r");
    app.handle_key(code(KeyCode::Enter));
    app
}

fn draw(app: &mut App) {
    render(app, 200, 60);
}

/// The median of `RUNS` timings of `step`, each on a fresh `setup`, in milliseconds.
fn median_ms<T>(setup: impl Fn() -> T, step: impl Fn(&mut T)) -> f64 {
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let mut value = setup();
            let start = Instant::now();
            step(&mut value);
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[RUNS / 2]
}

fn opened() -> App {
    let mut app = opening();
    app.apply(Incoming::Review { key: mr_key(), review: Box::new(large_review()), cached: Some(Duration::from_secs(60)) });
    draw(&mut app);
    app
}

fn with_pane() -> App {
    let mut app = opened();
    press(&mut app, "T");
    draw(&mut app);
    app
}

/// 50 plans of 100 steps, each step on the two before it, and 500 open MRs on them.
fn large_tracks() -> (Sections, Plans) {
    let path = |plan: usize| format!("docs/plans/part{plan}.md");
    let said = "Reads the rows in parts, so a report of any size is written with no timeout.".repeat(4);
    let steps: String = (1..=100)
        .map(|step| match step {
            1 | 2 => format!("- [ ] **S{step}. Step {step}.** {said}\n"),
            _ => format!("- [ ] **S{step}. Step {step}.** {said} Needs S{}, S{}.\n", step - 1, step - 2),
        })
        .collect();
    let plans = (0..50).map(|plan| Plan::parse(&path(plan), &format!("## Steps\n{steps}")).unwrap()).collect();
    let mr = |at: u64| QueueMr {
        description: format!("Plan: {}#S{}", path(at as usize % 50), at / 50 + 1),
        ..crate::track::fixture::mr(at + 1, "nina", &format!("part-{at}"), "main")
    };
    (Sections { mine: (0..500).map(mr).collect(), ..Sections::default() }, Plans { project: "acme/widgets".into(), plans })
}

/// A session on the branch of an MR, of a step with none, or of nothing revu knows, one in three each.
fn agent_on(at: u64) -> Arc<Watched> {
    let name = match at % 3 {
        0 => format!("part-{at}"),
        1 => format!("feat/part{}-s{}", at % 50, 50 + at / 3),
        _ => format!("chore/other-{at}"),
    };
    let state = [SessionState::Waiting, SessionState::Working, SessionState::Done][at as usize % 3];
    let branch = Some(ProjectBranch { project: "acme/widgets".into(), name });
    Arc::new(Watched { branch, ..crate::track::fixture::session(&format!("agent {at}"), state) })
}

fn on_large_track() -> App {
    let (sections, plans) = large_tracks();
    let mut app = scoped_app();
    app.apply(Incoming::TrackMemory { scope: Some("acme/widgets".into()), memory: Box::default() });
    app.apply(queue_answer(Some("acme/widgets"), sections, false));
    app.apply(Incoming::Plans(Box::new(plans)));
    app.apply(listing_of((0..150).map(agent_on)));
    app.show_all_tracks();
    app.handle_key(code(KeyCode::Enter));
    draw(&mut app);
    app
}

/// `on_large_track` with Jev on: an MR on the first step of each plan, and 450 whose titles are close to 20 steps each.
fn on_close_tracks() -> App {
    let (sections, _) = large_tracks();
    let step = |at: usize| format!("- [ ] **S{at}. Word{} other{}.**\n", at % 250, at % 250);
    let plan = |at: usize| {
        let steps: String = (at * 100..(at + 1) * 100).map(step).collect();
        Plan::parse(&format!("docs/plans/part{at}.md"), &format!("## Steps\n- [ ] **A. First.**\n{steps}")).unwrap()
    };
    let close = |(at, mr): (usize, QueueMr)| match at {
        0..50 => QueueMr { description: format!("Plan: docs/plans/part{at}.md#A"), ..mr },
        _ => QueueMr { title: format!("feat: word{} other{}", at % 250, at % 250), description: "A bar. ".repeat(300), ..mr },
    };
    let mine = sections.mine.into_iter().enumerate().map(close).collect();
    let mut app = App::new(Settings { project: Some("acme/widgets".into()), triage: true, ..settings() });
    app.today = today();
    app.apply(Incoming::TrackMemory { scope: Some("acme/widgets".into()), memory: Box::default() });
    app.apply(queue_answer(Some("acme/widgets"), Sections { mine, ..Sections::default() }, false));
    app.apply(Incoming::Plans(Box::new(Plans { project: "acme/widgets".into(), plans: (0..50).map(plan).collect() })));
    assert_eq!(app.tracks.scores.left.len(), 450);
    app
}

#[test]
#[ignore = "a timing, run on demand in release"]
fn timing_of_tracks() {
    let scoring = median_ms(on_close_tracks, App::rebuild_tracks);
    let rebuild = median_ms(on_large_track, App::rebuild_tracks);
    let written = median_ms(
        || {
            let mut app = on_large_track();
            let overview = |track: &Track| {
                let written = crate::track::fixture::overview_of(track, "Exports a report.");
                (crate::track::OverviewKey::of(&track.id), vec![written])
            };
            let overviews = app.tracks.all.iter().map(overview).collect();
            app.apply(Incoming::Overviews(overviews));
            app
        },
        App::rebuild_tracks,
    );
    let long = "Adds a bar, and says how far each step of the export is.\n\n".repeat(400);
    let in_prose = |mr: QueueMr| QueueMr {
        description: format!("Part of {}.\n\n{long}", mr.description.trim_start_matches("Plan: ").split('#').next().unwrap()),
        ..mr
    };
    let with_no_plan = |mr: QueueMr| QueueMr { description: long.clone(), ..mr };
    let rebuilt_with = |describe: &dyn Fn(QueueMr) -> QueueMr| {
        let app = || {
            let mut app = on_large_track();
            let sections = app.sections.take().unwrap();
            app.sections = Some(Sections { mine: sections.mine.into_iter().map(describe).collect(), ..sections });
            app
        };
        median_ms(app, App::rebuild_tracks)
    };
    let (guessing, unplanned) = (rebuilt_with(&in_prose), rebuilt_with(&with_no_plan));
    let sections = on_large_track().sections.unwrap();
    let left = Sections { mine: sections.mine[250..].to_vec(), ..Sections::default() };
    let lands = median_ms(on_large_track, |app| {
        app.apply(queue_answer(Some("acme/widgets"), left.clone(), false));
        app.take_actions();
    });
    let merged: Vec<FoundMr> = sections.mine[..250].iter().map(|mr| FoundMr { mr: mr.clone(), state: MrState::Merged }).collect();
    let answered = median_ms(on_large_track, |app| {
        app.apply(Incoming::Unlisted { scope: Some("acme/widgets".into()), ask: app.tracks.last_ask, found: merged.clone() });
        app.take_actions();
    });
    let graph = median_ms(on_large_track, |app| {
        app.tracks.page().unwrap().0.graph();
    });
    let frame = median_ms(on_large_track, draw);
    let steps = median_ms(on_large_track, |app| {
        for _ in 0..100 {
            press(app, "j");
            draw(app);
        }
    }) / 100.0;
    let all = median_ms(
        || {
            let mut app = on_large_track();
            app.show_all_tracks();
            app
        },
        draw,
    );
    println!("tracks built with 450 mrs close to 20 steps each, for jev: {scoring:.2} ms");
    println!("50 plans of 100 steps, 500 MRs and 150 agents built again: {rebuild:.1} ms");
    println!("the same, each track with an overview: {written:.1} ms");
    println!("the same, each MR with 20 kB of prose: {guessing:.1} ms when it names a plan, {unplanned:.1} ms when it names none");
    println!("a queue without 250 of them: {lands:.1} ms, and once they are said merged: {answered:.1} ms");
    println!("the graph of 100 steps laid out: {graph:.3} ms");
    println!("a frame of one track: {frame:.2} ms, a step down and its frame: {steps:.2} ms");
    println!("a frame of all tracks: {all:.2} ms");
}

/// A diff of 100 hunks in a file of 10,000 lines, its cursor on the last hunk, and that file.
fn on_a_long_file() -> (App, Arc<WholeFile>) {
    let hunk = |n: u32| format!("@@ -{0} +{0} @@\n-const value{0} = 1 // before\n+const value{0} = 2 // after\n", n * 100);
    let app = with_review_of("src/long.ts", &(1..=100).map(hunk).collect::<String>());
    let text: String = (1..=10_000).map(|n| format!("const value{n} = compute(\"long\", {n} * 2) // after\n")).collect();
    (app, WholeFile::coloured("src/long.ts", &text).into())
}

fn with_a_long_file_whole() -> App {
    let (mut app, file) = on_a_long_file();
    app.review_last();
    app.show_whole_file();
    app.apply(Incoming::File { key: mr_key(), path: "src/long.ts".into(), sha: mr().refs.head, file });
    assert!(app.open.as_ref().unwrap().rows.len() > 10_000);
    draw(&mut app);
    app
}

#[test]
#[ignore = "a timing, run on demand in release"]
fn timing_of_a_long_file_shown_whole() {
    let shown = median_ms(on_a_long_file, |(app, file)| {
        app.show_whole_file();
        app.apply(Incoming::File { key: mr_key(), path: "src/long.ts".into(), sha: mr().refs.head, file: Arc::clone(file) });
        draw(app);
    });
    let frame = median_ms(with_a_long_file_whole, draw);
    let key = |key: &'static str| {
        let hundred = median_ms(with_a_long_file_whole, |app| {
            for _ in 0..100 {
                press(app, key);
                draw(app);
            }
        });
        hundred / 100.0
    };
    println!("10,000 lines shown whole, then the first frame: {shown:.2} ms");
    println!("a frame at its end: {frame:.2} ms");
    println!("a key and its frame there: k {:.2} ms, = {:.2} ms, za {:.2} ms", key("k"), key("="), key("za"));
}

#[test]
#[ignore = "a timing, run on demand in release"]
fn timing() {
    let open = median_ms(opening, |app| {
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(large_review()), cached: Some(Duration::from_secs(60)) });
        draw(app);
    });
    let reopen = median_ms(opened, |app| {
        app.apply(Incoming::Threads { key: mr_key(), mr: Box::new(mr()), discussions: large_discussions(), drafts: vec![] });
        draw(app);
    });
    let idle = median_ms(with_pane, |app| {
        for _ in 0..60 {
            app.today += chrono::Duration::seconds(1);
            draw(app);
        }
    }) / 60.0;
    let poll = median_ms(with_pane, |app| {
        app.apply(Incoming::Discussions { key: mr_key(), discussions: large_discussions() });
        draw(app);
    });
    println!("open to first frame: {open:.1} ms");
    println!("cache-hit reopen, fresh data applied and drawn: {reopen:.1} ms");
    println!("one idle second with the pane open: {idle:.2} ms");
    println!("no-change discussions poll: {poll:.1} ms");
}

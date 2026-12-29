//! What the app tests share: an app on the fixture queue and MR, keys to press, and the screen it draws.
pub(super) use super::*;
pub(super) use crate::forge::gitlab::fixture;
pub(super) use crate::forge::{Approval, DiffFile, Discussion, Emoji, Kind, Mr, PipelineStatus};
pub(super) use crate::review::{Destination, LocalDraftId, Place, Row, WholeFile};
pub(super) use crate::tui::theme::Theme;
pub(super) use crate::tui::ui;
pub(super) use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
pub(super) use ratatui::Terminal;
pub(super) use ratatui::backend::TestBackend;
pub(super) use ratatui::style::Color;
pub(super) use serde_json::json;
pub(super) use std::time::Duration;
pub(super) use vtui::editor::Edited;
pub(super) use vtui::help::Help;
pub(super) use vtui::toward::Toward;

pub(super) fn mr_key() -> MrKey {
    fixture::key()
}

pub(super) fn key(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

pub(super) fn code(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(super) fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

pub(super) fn alt(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::ALT)
}

pub(super) fn press(app: &mut App, keys: &str) -> Vec<Action> {
    keys.chars().flat_map(|c| app.handle_key(key(c))).collect()
}

pub(super) fn press_keys(app: &mut App, keys: &[KeyEvent]) -> Vec<Action> {
    keys.iter().flat_map(|key| app.handle_key(*key)).collect()
}

pub(super) fn today() -> DateTime<Utc> {
    "2026-09-22T12:00:00Z".parse().unwrap()
}

pub(super) fn settings() -> Settings {
    Settings {
        notify: true,
        hosts: crate::forge::Hosts::one("gitlab.com", Kind::GitLab),
        token: crate::auth::Source::Keychain,
        theme: Theme::default(),
        host: "gitlab.com".into(),
        me: "nina".into(),
        project: None,
        ground: None,
        triage: false,
        track_guesses: true,
        track_overviews: false,
        keymap: crate::keymap::Keymap::default(),
        pictures: None,
        queue_layout: crate::config::QueueLayout::default(),
        zen_width: None,
        widths: crate::config::Widths::default(),
        tap_bar: true,
        views: vec![],
        share: vec![],
        last_share: crate::share::LastShare::default(),
        prefetch: 0,
        cutoff_days: 7,
        ascii: false,
        people: crate::people::People::default(),
        reactions: crate::reactions::History::default(),
        quit_confirm: true,
        usage: None,
        whats_new: WhatsNew::default(),
        ignored_settings: vec![],
        agent: false,
        coverage: true,
    }
}

pub(super) fn app() -> App {
    let mut app = App::new(settings());
    app.today = today();
    app
}

pub(super) fn sections() -> Sections {
    fixture::queue(include_str!("../../forge/gitlab/fixtures/queue.json")).sections(&[])
}

pub(super) fn with_queue() -> App {
    let mut app = app();
    app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: sections(), opened: HashMap::new(), cached: false });
    app
}

pub(super) fn mr() -> Mr {
    fixture::mr(
        &json!({
            "id": 1042, "iid": 42, "project_id": 7, "title": "feat: charge cards at checkout",
            "state": "opened", "draft": false,
            "author": {"id": 5, "username": "omar", "name": "Omar"},
            "source_branch": "feat/checkout", "target_branch": "main",
            "web_url": "https://gitlab.com/acme/widgets/-/merge_requests/42",
            "updated_at": "2026-09-22T09:12:00Z", "sha": "bbbb",
            "diff_refs": {"base_sha": "aaaa", "head_sha": "bbbb", "start_sha": "aaaa"},
            "head_pipeline": {"status": "success", "web_url": "https://gitlab.com/acme/widgets/-/pipelines/1"},
            "approvals": {"approved": false, "approvals_left": 1, "user_can_approve": true, "approved_by": [{"user": {"id": 3, "username": "lea", "name": "Léa"}}]}
        })
        .to_string(),
    )
}

pub(super) fn diffs() -> Vec<DiffFile> {
    vec![
        DiffFile {
            diff: include_str!("../../review/fixtures/charge.diff").to_owned(),
            old_path: "src/pay/charge.rs".into(),
            new_path: "src/pay/charge.rs".into(),
            ..DiffFile::default()
        },
        DiffFile {
            diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
            old_path: "Cargo.lock".into(),
            new_path: "Cargo.lock".into(),
            ..DiffFile::default()
        },
    ]
}

pub(super) fn discussions() -> Vec<Discussion> {
    vec![
        fixture::discussion(include_str!("../../forge/gitlab/fixtures/discussions.json")),
        fixture::discussion(include_str!("../../forge/gitlab/fixtures/diff_note.json")),
        fixture::discussion(include_str!("../../review/fixtures/old_side_note.json")),
    ]
}

pub(super) fn review() -> Review {
    Review::new(mr(), &diffs(), discussions(), &["*.lock".into()])
}

pub(super) fn with_review() -> App {
    let mut app = with_queue();
    app.queue_move(0);
    assert_eq!(press(&mut app, "\r"), vec![]);
    let actions = app.handle_key(code(KeyCode::Enter));
    assert_eq!(actions, vec![Action::Open(mr_key())]);
    app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: None });
    let asked = app.take_actions();
    assert!(asked.iter().any(|a| matches!(a, Action::LoadDeployments { branch, .. } if branch == "feat/checkout")), "{asked:?}");
    app
}

/// The review open, `coverage` read for its head.
pub(super) fn with_coverage(coverage: crate::forge::Coverage) -> App {
    let mut app = with_review();
    app.apply(Incoming::Coverage { key: mr_key(), refs: mr().refs, coverage: Ok(coverage) });
    app
}

pub(super) fn render_buffer(app: &mut App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| ui::draw(f, app)).unwrap();
    terminal.backend().buffer().clone()
}

pub(super) fn render(app: &mut App, width: u16, height: u16) -> String {
    let buffer = render_buffer(app, width, height);
    (0..height)
        .map(|y| (0..width).map(|x| buffer[(x, y)].symbol().to_owned()).collect::<String>().trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn on_line(app: &mut App) {
    press(app, "]cj");
    assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Line { .. })));
}

/// `typed`, then `enter`.
pub(super) fn command(app: &mut App, typed: &str) -> Vec<Action> {
    press(app, typed);
    app.handle_key(code(KeyCode::Enter))
}

/// `:review` run as a command, any other `keys` pressed.
pub(super) fn press_or_run(app: &mut App, keys: &str) -> Vec<Action> {
    if keys.starts_with(':') { command(app, keys) } else { press(app, keys) }
}

/// The text of the toast on screen.
pub(super) fn toast(app: &App) -> &str {
    &app.live_toast().unwrap().text
}

pub(super) fn type_text(app: &mut App, text: &str) -> Vec<Action> {
    press(app, text);
    app.handle_key(code(KeyCode::Enter))
}

/// The anchor column of the row under the cursor.
pub(super) fn marker_here(app: &App) -> Option<crate::review::Marker> {
    let open = app.open.as_ref().unwrap();
    open.review.marker_of(&open.review.markers(), open.row()?)
}

pub(super) fn with_saved_draft() -> App {
    let mut app = with_review();
    on_line(&mut app);
    press(&mut app, "c");
    let save = type_text(&mut app, "nit");
    app.apply(saved(&save, HeldDraftId(9)));
    app
}

/// The forge's answer to the one draft save in `actions`.
pub(super) fn saved(actions: &[Action], id: HeldDraftId) -> Incoming {
    let [Action::SaveDraft { key, draft }] = actions else { panic!("{actions:?}") };
    Incoming::DraftSaved { key: key.clone(), draft: draft.clone(), id, body: draft.body.clone() }
}

/// The forge ids of the drafts `actions` delete on the open MR; any other action fails the test.
pub(super) fn deletes(actions: &[Action]) -> Vec<HeldDraftId> {
    let delete = |action: &Action| match action {
        Action::DeleteDraft { key, id, .. } if *key == mr_key() => *id,
        other => panic!("not a draft delete on the MR: {other:?}"),
    };
    actions.iter().map(delete).collect()
}

pub(super) fn cells(app: &mut App, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| ui::draw(f, app)).unwrap();
    terminal.backend().buffer().clone()
}

pub(super) fn scoped_app() -> App {
    let mut app = App::new(Settings { project: Some("acme/widgets".into()), ..settings() });
    app.today = today();
    app
}

pub(super) fn scoped_sections() -> Sections {
    fixture::queue_in(include_str!("../../forge/gitlab/fixtures/queue_scoped.json"), "acme/widgets").sections(&[])
}

pub(super) fn queue_answer(scope: Option<&str>, sections: Sections, cached: bool) -> Incoming {
    Incoming::Queue { scope: scope.map(ProjectPath::from), me: "nina".into(), sections, opened: HashMap::new(), cached }
}

/// The cover over the review, its threads replaced by `count` threads on a deep path.
pub(super) fn cover_with_threads(count: usize) -> App {
    let mut app = with_review();
    press(&mut app, "i");
    let threads = (0..count)
        .map(|i| ThreadRow {
            id: format!("t{i}").into(),
            place: format!("apps/backend/src/domain/integration/slack/useCases/sync/syncSlackUsers.ts:{}", 10 + i),
            short_place: format!("syncSlackUsers.ts:{}", 10 + i),
            author: crate::forge::User { id: 2, username: "nina".into(), name: "Nina".into() },
            level: None,
            first_words: "should this retry on timeout, the provider says keys are safe to reuse".into(),
            replies: i,
        })
        .collect::<Vec<_>>();
    app.brief = app.brief.take().map(|b| Brief { threads: Some(threads), selected: Some(0), ..b });
    app
}

pub(super) fn sum_review() -> Review {
    let file = DiffFile {
        diff: include_str!("../../review/fixtures/sum.diff").to_owned(),
        old_path: "src/sum.rs".into(),
        new_path: "src/sum.rs".into(),
        ..DiffFile::default()
    };
    let on_new_line_three = json!({
        "id": "d3", "individual_note": false,
        "notes": [{
            "id": 900, "type": "DiffNote", "body": "Why twenty?",
            "author": {"id": 3, "username": "lea", "name": "Léa"},
            "created_at": "2026-09-22T10:05:00Z", "updated_at": "2026-09-22T10:05:00Z",
            "system": false, "resolvable": true, "resolved": false,
            "position": {"base_sha": "aaaa", "head_sha": "bbbb", "start_sha": "aaaa", "position_type": "text",
                         "old_path": "src/sum.rs", "new_path": "src/sum.rs", "old_line": null, "new_line": 3}
        }]
    });
    Review::new(mr(), &[file], vec![fixture::discussion(&on_new_line_three.to_string())], &[])
}

/// An app on a review of one file, `path`, changed by `diff`.
pub(super) fn with_review_of(path: &str, diff: &str) -> App {
    let file = DiffFile { diff: diff.into(), new_path: path.into(), old_path: path.into(), ..Default::default() };
    with_opened(Review::new(mr(), &[file], vec![], &[]))
}

pub(super) fn with_sum_review() -> App {
    with_opened(sum_review())
}

pub(super) fn with_opened(review: Review) -> App {
    let mut app = with_queue();
    app.queue_move(0);
    app.handle_key(code(KeyCode::Enter));
    app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
    app
}

/// Moves the cursor down until it sits on a row `wanted` accepts.
pub(super) fn walk_to(app: &mut App, wanted: impl Fn(&Row) -> bool) {
    for _ in 0..40 {
        if app.open.as_ref().unwrap().row().is_some_and(&wanted) {
            return;
        }
        press(app, "j");
    }
    panic!("no such row");
}

/// What the row under the cursor reads: a line's text (the new side of a pair), or a file's path.
pub(super) fn text_here(app: &App) -> String {
    let open = app.open.as_ref().unwrap();
    let files = &open.review.files;
    match open.row().unwrap() {
        Row::Line { file, hunk, index } => files[*file].hunks[*hunk].lines[*index].text.clone(),
        Row::Pair { file, hunk, removed, added } => {
            let lines = &files[*file].hunks[*hunk].lines;
            format!("{} / {}", lines[*removed].text, lines[*added].text)
        }
        Row::File { index, .. } => files[*index].new_path.clone(),
        other => format!("{other:?}"),
    }
}

pub(super) fn on_pair(app: &mut App) {
    walk_to(app, |r| matches!(r, Row::Pair { .. }));
}

/// The cells holding the first character of `text` on screen.
pub(super) fn cell_of(buffer: &ratatui::buffer::Buffer, text: &str) -> ratatui::buffer::Cell {
    let area = buffer.area;
    (0..area.height)
        .find_map(|y| {
            let row: Vec<String> = (0..area.width).map(|x| buffer[(x, y)].symbol().to_owned()).collect();
            let joined: String = row.concat();
            joined.find(text).map(|byte| {
                let x = joined[..byte].chars().count();
                buffer[(x as u16, y)].clone()
            })
        })
        .expect("the text is on screen")
}

pub(super) fn ctrl_k() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL)
}

/// Resolves the one unresolved thread on `charge.rs`.
pub(super) fn resolve_the_diff_note(app: &mut App) {
    let open = app.open.clone().unwrap();
    app.open = Some(Open { review: open.review.with_resolved(&"9f2c0aa1d4e5b6c7".into(), true), ..open });
}

pub(super) fn run() -> crate::forge::checks::Checks {
    use crate::forge::checks::{Checks, Found, Job, JobState};
    let job = |stage: &str, order: &str, name: &str, state: JobState, seconds: u64| Found {
        stage: stage.into(),
        order: order.into(),
        job: Job {
            name: name.into(),
            state,
            seconds: Some(seconds),
            web_url: format!("https://ci.example/{name}"),
            allowed_to_fail: false,
        },
    };
    Checks::from_jobs(
        Some("https://ci.example/run".into()),
        vec![
            job("check", "1", "lint", JobState::Passed, 7),
            job("test", "2", "unit", JobState::Passed, 63),
            job("test", "3", "flaky", JobState::Failed, 4),
        ],
    )
}

pub(super) fn with_pipeline() -> App {
    let mut app = with_review();
    let head = app.open.as_ref().unwrap().review.mr.refs.head.clone();
    assert_eq!(press(&mut app, "p"), vec![Action::LoadChecks { key: mr_key(), head }]);
    app.apply(Incoming::Checks { key: mr_key(), checks: Some(run()) });
    app
}

/// The commits of the fixture MR, oldest first, each on the one before; the last one carries a description.
pub(super) fn commits() -> Vec<crate::forge::Commit> {
    let commit = |sha: &str, parent: &str, message: &str, author: &str, at: &str| crate::forge::Commit {
        sha: sha.into(),
        parent: Some(parent.into()),
        message: crate::forge::CommitMessage::parse(message),
        author: author.into(),
        authored_at: at.parse().unwrap(),
    };
    vec![
        commit("a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1", "aaaa", "feat: charge cards at checkout", "Omar", "2026-09-19T12:00:00Z"),
        commit(
            "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2",
            "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
            "test: a card is never charged twice for one order",
            "Omar",
            "2026-09-21T12:00:00Z",
        ),
        commit(
            "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3",
            "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2",
            "fix: round half up\n\nThe bank rounds half up, so a charge of 10.005 is 10.01.\n\nRefs: acme/widgets!42",
            "Nina Okafor-Lindqvist",
            "2026-09-22T09:00:00Z",
        ),
    ]
}

/// The commit pane open on the fixture MR's commits.
pub(super) fn with_commits() -> App {
    let mut app = with_review();
    let head = app.open.as_ref().unwrap().review.mr.refs.head.clone();
    assert_eq!(press(&mut app, "L"), vec![Action::LoadCommits { key: mr_key(), head: head.clone() }]);
    app.apply(Incoming::Commits { key: mr_key(), head, commits: commits() });
    app
}

/// What a commit of the fixture MR changed: one line of one file.
pub(super) fn commit_files() -> Vec<DiffFile> {
    let diff = "@@ -7,3 +7,3 @@ fn round\n fn round(amount: Amount) -> Amount {\n-    amount.half_even()\n+    amount.half_up()\n }\n";
    vec![DiffFile { diff: diff.into(), old_path: "src/pay/round.rs".into(), new_path: "src/pay/round.rs".into(), ..DiffFile::default() }]
}

/// The forge's answer to the one `LoadCommitDiff` in `actions`.
pub(super) fn commit_diff_of(actions: &[Action]) -> Incoming {
    let [Action::LoadCommitDiff { key, commit, at }] = actions else { panic!("{actions:?}") };
    let review = Review::new(at.as_ref().clone(), &commit_files(), vec![], &[]);
    Incoming::CommitDiff { key: key.clone(), commit: commit.clone(), review: Box::new(review) }
}

/// The diff of the fixture MR's last commit on screen, opened from the commit pane.
pub(super) fn with_commit_diff() -> App {
    let mut app = with_commits();
    press(&mut app, "G");
    let asked = app.handle_key(code(KeyCode::Enter));
    app.apply(commit_diff_of(&asked));
    app
}

/// The review with one more thread on added line 13, whose note carries `body` and GitLab's `suggestions`.
pub(super) fn with_suggestion(body: &str, suggestions: serde_json::Value) -> App {
    let mut app = with_review();
    let mut note: serde_json::Value = serde_json::from_str(include_str!("../../forge/gitlab/fixtures/diff_note.json")).unwrap();
    note["id"] = json!("5ugg");
    note["notes"][0]["body"] = json!(body);
    note["notes"][0]["position"]["new_line"] = json!(13);
    note["notes"][0]["suggestions"] = suggestions;
    let mut all = discussions();
    all.push(fixture::discussion(&note.to_string()));
    app.apply(Incoming::Discussions { key: mr_key(), discussions: all });
    app.open_pane(Place::Line { file: 0, new: Some(13), old: None });
    app.focus = Focus::Side;
    app
}

pub(super) fn keymap(toml: &str) -> crate::keymap::Keymap {
    let keys: crate::config::Keys = toml::from_str(toml).unwrap();
    crate::keymap::Keymap::new(&keys).unwrap()
}

/// The review with one more thread on added line 13 whose note carries `body`, its pane open.
pub(super) fn with_note(body: &str) -> App {
    with_suggestion(body, json!([]))
}

/// The scoped queue with a three-MR PDF chain by `zephyr.quill` added to Open.
pub(super) fn stacked_sections() -> Sections {
    let mut sections = scoped_sections();
    let seed = sections.open[0].clone();
    let link = |number: u64, title: &str, source: &str, target: &str, pipeline: Option<PipelineStatus>| QueueMr {
        number,
        title: title.into(),
        author: "zephyr.quill".into(),
        author_name: "Zephyr".into(),
        source_branch: source.into(),
        target_branch: target.into(),
        pipeline,
        draft: false,
        created_at: seed.created_at + chrono::TimeDelta::hours(number.try_into().unwrap()),
        web_url: format!("https://gitlab.com/acme/widgets/-/merge_requests/{number}"),
        ..seed.clone()
    };
    sections.open.extend([
        link(61, "feat: read shared PDFs from the drive", "pdf-read", "main", Some(PipelineStatus::Success)),
        link(62, "feat: read shared PDFs page by page", "pdf-pages", "pdf-read", Some(PipelineStatus::Failed)),
        link(63, "feat: read shared PDFs with OCR", "pdf-ocr", "pdf-pages", None),
    ]);
    sections
}

pub(super) fn stacked_app() -> App {
    let mut app = scoped_app();
    app.apply(queue_answer(Some("acme/widgets"), stacked_sections(), false));
    app
}

pub(super) fn stack_row(app: &App) -> usize {
    app.queue_rows().iter().position(|r| matches!(r, QueueRow::Stack { .. })).unwrap()
}

/// The scoped fixture judged by the rules on 23 September: 51 went stale, 42 already has two reviewers.
pub(super) fn ruled_sections() -> Sections {
    use crate::forge::QueueMr;
    use chrono::TimeZone;
    let queue = fixture::queue_in(include_str!("../../forge/gitlab/fixtures/queue_scoped.json"), "acme/widgets");
    let old = Utc.with_ymd_and_hms(2026, 9, 1, 12, 0, 0).unwrap();
    let open: Vec<QueueMr> = queue
        .open
        .iter()
        .cloned()
        .map(|mr| match mr.number {
            51 => QueueMr { updated_at: old, ..mr },
            _ => mr,
        })
        .chain([QueueMr { number: 52, notes: 4, commenters: vec!["omar".into(), "sam".into(), "kim".into()], ..queue.open[0].clone() }])
        .chain([QueueMr { number: 53, author: "kim".into(), ..queue.open[0].clone() }])
        .collect();
    let now = Utc.with_ymd_and_hms(2026, 9, 23, 12, 0, 0).unwrap();
    crate::forge::Queue { open, ..queue }.sections_with(&[], &crate::forge::rules::Rules::default(), now)
}

pub(super) fn share_target(name: Option<&str>) -> crate::share::Target {
    crate::share::Target {
        name: name.map(str::to_owned),
        command: format!("slack send '#{}'", name.unwrap_or("review")),
        template: crate::share::DEFAULT_TEMPLATE.into(),
    }
}

pub(super) fn sharing_queue(targets: Vec<crate::share::Target>) -> App {
    let mut app = with_queue();
    app.queue_move(0);
    app.share_targets = targets;
    app
}

/// Zen on the thread on the MR itself, its pane open and focused.
pub(super) fn zen_on_a_thread() -> App {
    let mut app = with_review();
    press(&mut app, "zz");
    open_the_mr_thread(app)
}

/// The thread on the MR itself, its pane open and focused.
pub(super) fn on_the_mr_thread() -> App {
    open_the_mr_thread(with_review())
}

fn open_the_mr_thread(mut app: App) -> App {
    press(&mut app, "k");
    app.handle_key(code(KeyCode::Enter));
    assert_eq!((listed_place(&app), app.focus), (Some(Place::Mr), Focus::Side));
    app
}

/// A thread `id` of `notes` notes by lea on added line 13 of `charge.rs`, as the forge lists it.
pub(super) fn thread_on_line_13(id: &str, notes: usize) -> Discussion {
    let mut thread: serde_json::Value = serde_json::from_str(include_str!("../../forge/gitlab/fixtures/diff_note.json")).unwrap();
    let first = thread["notes"][0].clone();
    let note = |n: usize| {
        let mut note = first.clone();
        note["id"] = json!(7000 + n);
        note["body"] = json!(format!("note {n} of {id}"));
        note["position"]["new_line"] = json!(13);
        note
    };
    thread["id"] = json!(id);
    thread["notes"] = json!((0..notes).map(note).collect::<Vec<_>>());
    fixture::discussion(&thread.to_string())
}

/// The added line 13 of `charge.rs`, where `thread_on_line_13` hangs.
pub(super) const ADDED_LINE_13: Row = Row::Line { file: 0, hunk: 0, index: 2 };

/// The review in zen, where threads read in the diff, with `threads` more than the fixture's; the cursor on added line 13.
pub(super) fn zen_with_threads(threads: Vec<Discussion>) -> App {
    let mut app = with_review();
    app.apply(Incoming::Discussions { key: mr_key(), discussions: discussions().into_iter().chain(threads).collect() });
    press(&mut app, "zz");
    app.review_jump_to(|row| *row == ADDED_LINE_13);
    app
}

/// One long file (two hunks of 30 added lines) and a short one, so the diff scrolls past a header.
pub(super) fn long_review() -> Review {
    let lines = |from: usize| (from..from + 30).map(|i| format!("+    let step_{i} = {i};\n")).collect::<String>();
    let long = DiffFile {
        diff: format!("@@ -0,0 +1,30 @@ fn charge\n{}@@ -40,0 +71,30 @@ fn refund\n{}", lines(1), lines(71)),
        old_path: "src/pay/charge.rs".into(),
        new_path: "src/pay/charge.rs".into(),
        ..DiffFile::default()
    };
    let short = DiffFile {
        diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
        old_path: "src/pay/mod.rs".into(),
        new_path: "src/pay/mod.rs".into(),
        ..DiffFile::default()
    };
    Review::new(mr(), &[long, short], vec![], &[])
}

pub(super) fn with_long_review() -> App {
    let mut app = with_review();
    app.apply(Incoming::Review { key: mr_key(), review: Box::new(long_review()), cached: None });
    app.focus = Focus::Review;
    app
}

/// Puts the cursor on the `n`th added line of the long file.
pub(super) fn to_step(app: &mut App, n: usize) {
    let open = app.open.as_ref().unwrap();
    let at = open.rows.iter().enumerate().filter(|(_, r)| matches!(r, Row::Line { file: 0, .. })).nth(n).unwrap().0;
    app.open = Some(Open { selected: at, ..open.clone() });
}

/// The open review, its MR changed by `change`: mine, approved, and so on.
pub(super) fn with_mr(change: impl FnOnce(Mr) -> Mr) -> App {
    let mut app = with_review();
    let review = Review::new(change(mr()), &diffs(), discussions(), &["*.lock".into()]);
    app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
    app
}

pub(super) fn local_key() -> MrKey {
    MrKey { host: crate::forge::Where::Local, ..MrKey::new("local/widgets", 7) }
}

/// A worktree's MR, as the local backend answers it: `hidden` files left out, at commit `head`.
pub(super) fn local_mr(hidden: u32, head: &str) -> Mr {
    Mr {
        project: "local/widgets".into(),
        number: 7,
        title: "widgets ~ feat/checkout".into(),
        author: crate::forge::User { id: 0, username: String::new(), name: String::new() },
        pipeline: None,
        web_url: String::new(),
        refs: crate::forge::Refs { head: head.into(), ..mr().refs },
        uncommitted: hidden,
        ..mr()
    }
}

/// `revu local` as it starts, a worktree's diff open, out of zen.
pub(super) fn local_opened(mr: Mr, files: &[DiffFile]) -> App {
    let mut app = App::new(Settings {
        hosts: crate::forge::Hosts::one("local", Kind::Local),
        token: crate::auth::Source::Env,
        host: "local".into(),
        me: "widgets".into(),
        ..settings()
    });
    app.today = today();
    app.open_key(local_key());
    app.apply(Incoming::Review { key: local_key(), review: Box::new(Review::new(mr, files, vec![], &[])), cached: None });
    app.take_actions();
    app
}

pub(super) fn local_app() -> App {
    local_opened(local_mr(0, "bbbb"), &diffs())
}

pub(super) fn approved_and_mine(mr: Mr) -> Mr {
    let approvals = crate::forge::Approvals { approved: true, approvals_left: 0, ..mr.approvals.clone() };
    Mr {
        mine: true,
        merge_verdict: crate::forge::MergeVerdict::Mergeable,
        approvals,
        merge: crate::forge::MergePlan { method: crate::forge::MergeMethod::Squash, remove_branch: true },
        ..mr
    }
}

/// The review of `with_long_review`, counting.
pub(super) fn counting() -> App {
    let mut app = with_long_review();
    app.usage.tally = Some(crate::usage::Tally::default());
    app
}

pub(super) fn wheel(app: &mut App, down: bool, column: u16, row: u16) -> Vec<Action> {
    let kind = if down { crossterm::event::MouseEventKind::ScrollDown } else { crossterm::event::MouseEventKind::ScrollUp };
    app.handle_mouse(crossterm::event::MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })
}

pub(super) fn listed_place(app: &App) -> Option<Place> {
    app.open.as_ref().unwrap().pane.as_ref().map(|p| p.place.clone())
}

pub(super) fn focused_thread(app: &App) -> Option<String> {
    app.open.as_ref().unwrap().focused_thread().map(|id| id.to_string())
}

pub(super) fn mouse(app: &mut App, kind: crossterm::event::MouseEventKind, (column, row): (u16, u16)) -> Vec<Action> {
    app.handle_mouse(crossterm::event::MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })
}

/// Presses the left button at `at` and lets go there.
pub(super) fn click(app: &mut App, at: (u16, u16)) -> Vec<Action> {
    use crossterm::event::{MouseButton, MouseEventKind};
    mouse(app, MouseEventKind::Down(MouseButton::Left), at);
    mouse(app, MouseEventKind::Up(MouseButton::Left), at)
}

/// Draws, then clicks the last cell of the row of `list` with cursor stop `index`.
pub(super) fn click_row(app: &mut App, list: List, index: usize) -> Vec<Action> {
    render(app, 160, 30);
    let row = app
        .drawn
        .list_rows
        .iter()
        .find(|row| row.list == list && row.index == index)
        .unwrap_or_else(|| panic!("{list:?} row {index} on screen"));
    click(app, (row.area.right() - 1, row.area.y))
}

/// A phone held upright: under the compact width, with rows to spare.
pub(super) const PHONE: (u16, u16) = (50, 30);

pub(super) fn phone(app: &mut App) -> String {
    render(app, PHONE.0, PHONE.1)
}

/// Presses the left button at `from`, drags to `to` and lets go, drawing between each step as the loop does.
pub(super) fn drag(app: &mut App, from: (u16, u16), to: (u16, u16), width: u16, height: u16) -> Vec<Action> {
    use crossterm::event::{MouseButton, MouseEventKind};
    mouse(app, MouseEventKind::Down(MouseButton::Left), from);
    render(app, width, height);
    mouse(app, MouseEventKind::Drag(MouseButton::Left), to);
    render(app, width, height);
    mouse(app, MouseEventKind::Up(MouseButton::Left), to)
}

/// The cell `text` starts at on screen.
pub(super) fn spot(app: &mut App, text: &str, width: u16, height: u16) -> (u16, u16) {
    let screen = render(app, width, height);
    let found = screen.lines().enumerate().find_map(|(y, row)| row.find(text).map(|i| (row[..i].chars().count(), y)));
    let (x, y) = found.unwrap_or_else(|| panic!("{text} is on screen:\n{screen}"));
    (x as u16, y as u16)
}

/// Every file of the open MR folded, or every one open, as a reader would leave them one by one.
pub(super) fn fold_every_file(app: &mut App, fold: crate::diff::fold::Fold) {
    let paths: Vec<String> = app.open.as_ref().unwrap().review.files.iter().map(|f| f.new_path.clone()).collect();
    for path in paths {
        app.set_file_fold(&path, fold);
    }
}

/// `j` or `k`, the key that moves one row `toward`.
fn step_key(toward: Toward) -> &'static str {
    match toward {
        Toward::Next => "j",
        Toward::Previous => "k",
    }
}

/// The pane's cursor moved note by note onto the next thread, or the one before, as `j` and `k` walk it.
pub(super) fn walk_to_thread(app: &mut App, toward: Toward) {
    let from = focused_thread(app);
    for _ in 0..50 {
        press(app, step_key(toward));
        if focused_thread(app) != from {
            return;
        }
    }
}

/// The diff's cursor moved row by row onto the next line with a thread, resolved ones too, or the one before;
/// past the last row it goes on from the first, so the MR's own thread on the header comes next.
pub(super) fn walk_to_any_thread(app: &mut App, toward: Toward) {
    let rows = app.open.as_ref().unwrap().rows.len();
    for _ in 0..rows {
        let before = app.open.as_ref().unwrap().selected;
        press(app, step_key(toward));
        if app.open.as_ref().unwrap().selected == before {
            press(
                app,
                match toward {
                    Toward::Next => "g",
                    Toward::Previous => "G",
                },
            );
        }
        let open = app.open.as_ref().unwrap();
        if open.row().is_some_and(|row| !matches!(row, Row::Thread { .. }) && open.is_marked(row)) {
            return;
        }
    }
}

/// The queue as section names and MR numbers, top to bottom.
pub(super) fn shown(app: &App) -> Vec<String> {
    app.queue_rows()
        .iter()
        .filter_map(|row| match row {
            QueueRow::Section { name, .. } => Some((*name).to_owned()),
            QueueRow::Mr(mr) => Some(mr.number.to_string()),
            _ => None,
        })
        .collect()
}

pub(super) fn palette_labels(app: &App) -> Vec<String> {
    app.palette_candidates(app.palette.as_ref().unwrap()).into_iter().map(|c| c.label).collect()
}

/// The listing of one session per MR, each remembered for its MR and doing what `states` says.
pub(super) fn listing_of(sessions: impl IntoIterator<Item = Arc<crate::agent::Watched>>) -> Incoming {
    Incoming::Sessions(crate::agent::Listing { sessions: sessions.into_iter().collect(), last_read: HashMap::new() })
}

pub(super) fn sessions_in(states: impl IntoIterator<Item = (MrKey, crate::agent::SessionState)>) -> Incoming {
    let watched = |(key, state): (MrKey, crate::agent::SessionState)| {
        let session = crate::track::fixture::session(&format!("agent of {}", key.number), state);
        Arc::new(crate::agent::Watched { remembered_for: vec![key], ..session })
    };
    listing_of(states.into_iter().map(watched))
}

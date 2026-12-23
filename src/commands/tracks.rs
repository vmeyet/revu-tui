use super::list::{self, ListedQueue};
use crate::cli::ListArgs;
use crate::ctx::Ctx;
use crate::forge::{ProjectPath, Sections};
use crate::log::OrWarn as _;
use crate::open::Checkout;
use crate::render::{self, Cell, Style, Theme, cell, right};
use crate::track::{self, Memory, Plans, Role, Stage, Startable, Step, StepId, Track, TrackId, Turn, Waiting, Who};
use crate::track_store::{self, Asker};
use anyhow::Result;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

const NAME_W: usize = 48;
/// Room for what a plan says blocks a step.
const BLOCKER_W: usize = 80;

/// What `--json` prints.
#[derive(Serialize)]
struct TracksJson<'a> {
    waits_on_you: Vec<WaitingJson<'a>>,
    can_start: Vec<StartableJson<'a>>,
    tracks: &'a [Track],
}

/// A step of `tracks` that waits on me, by its ids.
#[derive(Serialize)]
struct WaitingJson<'a> {
    track: &'a TrackId,
    step: &'a StepId,
    #[serde(flatten)]
    turn: &'a Turn,
    frees: &'a [StepId],
}

impl<'a> From<Waiting<'a>> for WaitingJson<'a> {
    fn from(waiting: Waiting<'a>) -> Self {
        let Waiting { track, step, turn, .. } = waiting;
        Self { track: &track.id, step: &step.id, turn, frees: &step.frees }
    }
}

/// A step of `tracks` that may start now, by its ids.
#[derive(Serialize)]
struct StartableJson<'a> {
    track: &'a TrackId,
    step: &'a StepId,
    frees: &'a [StepId],
    /// What to tell whoever builds it.
    brief: Option<String>,
}

impl<'a> From<Startable<'a>> for StartableJson<'a> {
    fn from(startable: Startable<'a>) -> Self {
        let Startable { track, step } = startable;
        Self { track: &track.id, step: &step.id, frees: &step.frees, brief: track.brief(step) }
    }
}

/// Prints the tracks of the checkout's plans and of the queue `revu list` reads, what waits on me first.
pub async fn run(ctx: &Ctx, args: ListArgs) -> Result<()> {
    let listed = list::read_queue(ctx, &args).await?;
    let now = Utc::now();
    let plans = plans_here(ctx, now).await.filter(|plans| plans.is_told_by(ctx.project.as_ref()));
    if listed.sections.cuts_open && plans.is_some() {
        eprintln!("! the project has too many open MRs to read them all, so no step is said to be free to start");
    }
    let memory = track_memory(ctx, &args, &listed).await;
    let tracks = track::from_queue(&listed.sections, &listed.hosts(ctx), &listed.me, plans.as_ref(), &memory);
    if !args.cached {
        remember(ctx, &memory, &tracks, &listed.sections, plans.as_ref(), now.date_naive());
    }
    let tracks = memory.without_past(tracks, plans.as_ref(), now.date_naive());
    if ctx.json {
        return crate::ctx::emit(&page(&tracks));
    }
    print!("{}", text(&tracks, ctx.project.as_ref(), Theme::detect(), now));
    Ok(())
}

/// What the cache remembers of the tracks, and, unless `--cached`, where the MRs that left the queue stand now.
async fn track_memory(ctx: &Ctx, args: &ListArgs, listed: &ListedQueue) -> Memory {
    let memory = track_store::read(&ctx.cache, ctx.project.as_ref());
    if args.cached {
        return memory;
    }
    let memory = memory.after_queue(&listed.sections, &[]);
    let unlisted = memory.unlisted_to_ask(&listed.sections);
    let asked = unlisted.len();
    let asker = Asker { forge: &ctx.forge, cache: &ctx.cache, others: &listed.others };
    let found = asker.ask(ctx.project.as_ref(), unlisted).await;
    if found.len() < asked {
        eprintln!("! the forge did not say whether {} MRs of your tracks merged", asked - found.len());
    }
    memory.with_found(found)
}

fn remember(ctx: &Ctx, memory: &Memory, tracks: &[Track], sections: &Sections, plans: Option<&Plans>, today: NaiveDate) {
    let Some(sighting) = memory.new_sighting(tracks, sections, plans, today) else { return };
    track_store::save(&ctx.cache, ctx.project.as_ref(), &sighting).or_warn("remembering the tracks");
}

/// The plans of the checkout revu runs in. When git cannot read them, the stacks
/// still show and stderr says why.
async fn plans_here(ctx: &Ctx, now: DateTime<Utc>) -> Option<Plans> {
    let checkout = Checkout::find(&std::env::current_dir().ok()?, ctx.forge.host())?;
    let plans = crate::plans::read(&checkout, &ctx.config.tracks.plans, &ctx.cache, now).await;
    plans.inspect_err(|e| eprintln!("! no plan is read: {e:#}")).ok()
}

fn page(tracks: &[Track]) -> TracksJson<'_> {
    TracksJson {
        waits_on_you: track::waits_on_me(tracks).into_iter().map(WaitingJson::from).collect(),
        can_start: track::can_start(tracks).into_iter().map(StartableJson::from).collect(),
        tracks,
    }
}

fn text(tracks: &[Track], project: Option<&ProjectPath>, theme: Theme, now: DateTime<Utc>) -> String {
    let scope = list::scope_line(project, theme);
    if tracks.is_empty() {
        return format!("{scope}{}\n", theme.paint("no track: a plan with steps, or two MRs stacked on each other, make one", Style::Dim));
    }
    let waiting = track::waits_on_me(tracks).iter().map(|waiting| waiting_row(waiting, now)).collect();
    let startable = track::can_start(tracks).iter().map(startable_row).collect();
    let to_check = tracks.iter().flat_map(rows_to_check).collect();
    let blocks: String = tracks.iter().map(|track| track_block(track, project, theme, now)).collect();
    let titled = |title: &str, rows: Vec<Vec<Cell>>| {
        if rows.is_empty() { String::new() } else { theme.block(title, &rows.len().to_string(), &rows) }
    };
    format!("{scope}{}{}{blocks}{}", titled("WAITS ON YOU", waiting), titled("CAN START", startable), titled("TO CHECK", to_check))
}

fn startable_row(startable: &Startable<'_>) -> Vec<Cell> {
    let Startable { track, step } = startable;
    vec![
        cell(format!("  {}", step.id), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(render::truncate(&track.name, NAME_W), Style::Dim),
        cell(step.frees_words(), Style::Plain),
    ]
}

/// Where the plan of `track` disagrees with the forge, then the lines of it revu could not use.
fn rows_to_check(track: &Track) -> Vec<Vec<Cell>> {
    let Some(plan) = &track.plan else { return vec![] };
    let row = |at: String, what: &str| {
        vec![cell(format!("  {at}"), Style::Accent), cell(what, Style::Warn), cell(render::truncate(&track.name, NAME_W), Style::Dim)]
    };
    let drifts = track.steps.iter().filter_map(|step| Some(row(step.id.to_string(), step.drift?.words())));
    drifts.chain(plan.problems.iter().map(|problem| row(format!("{}:{}", plan.path, problem.line), &problem.what))).collect()
}

fn waiting_row(waiting: &Waiting<'_>, now: DateTime<Utc>) -> Vec<Cell> {
    let Waiting { track, step, act, turn } = waiting;
    vec![
        cell(format!("  {}", act.words()), Style::Warn),
        cell(step.id.to_string(), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(render::truncate(&track.name, NAME_W), Style::Dim),
        cell(step.frees_words(), Style::Plain),
        right(render::age(turn.since, now), Style::Dim),
    ]
}

/// The project is named only on a list of every project. Merged steps are counted, not listed.
fn track_block(track: &Track, scope: Option<&ProjectPath>, theme: Theme, now: DateTime<Utc>) -> String {
    let on_me = Some(track.waits_on_me().count()).filter(|&count| count > 0).map(|count| format!("{count} on you"));
    let project = scope.is_none().then(|| track.project.to_string());
    let count = format!("· {}", track.progress());
    let facts: Vec<String> = [Some(count), on_me, project].into_iter().flatten().collect();
    let left = track.steps.iter().filter(|step| step.stage != Stage::Merged);
    let rows: Vec<Vec<Cell>> = left.map(|step| step_row(track, step, now)).collect();
    theme.block(&render::truncate(&track.name, NAME_W), &facts.join(" · "), &rows)
}

fn step_row(track: &Track, step: &Step, now: DateTime<Utc>) -> Vec<Cell> {
    let (who, why, age) = match (&step.turn, step.stage) {
        (Some(turn), _) => (who_cell(&turn.who), turn.why.clone(), render::age(turn.since, now)),
        (None, Stage::CanStart) => (cell("can start", Style::Accent), String::new(), String::new()),
        (None, Stage::Blocked) => {
            (cell("blocked", Style::Bad), render::truncate(step.blocked_by().unwrap_or_default(), BLOCKER_W), String::new())
        }
        (None, _) => (cell("waits", Style::Dim), String::new(), String::new()),
    };
    let below = track.open_needs(step);
    let needs = if below.is_empty() { String::new() } else { format!("on {}", track::join_ids(below)) };
    vec![
        cell(format!("  {}", step.id), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(role_word(step.role), Style::Dim),
        cell(if step.stage == Stage::Draft { "draft" } else { "" }, Style::Dim),
        cell(needs, Style::Dim),
        who,
        cell(why, Style::Dim),
        right(age, Style::Dim),
    ]
}

fn role_word(role: Role) -> &'static str {
    match role {
        Role::Main => "",
        Role::Before => "before",
        Role::Beside => "beside",
        Role::After => "after",
    }
}

fn who_cell(who: &Who) -> Cell {
    match who {
        Who::Me { act } => cell(format!("you: {}", act.words()), Style::Warn),
        Who::People { usernames } => cell(usernames.join(", "), Style::Plain),
        Who::Pipeline => cell("pipeline", Style::Plain),
        Who::Step { id } => cell(id.to_string(), Style::Plain),
        Who::Nobody => cell("nobody", Style::Dim),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::{FoundMr, Hosts, Kind, MergeVerdict, MrState, QueueMr, Sections};
    use crate::track::fixture::mr;
    use chrono::TimeZone;

    /// A stack of mine whose base can merge, and one of omar's whose top asks for my review.
    fn tracks() -> Vec<Track> {
        let titled = |title: &str, mr: QueueMr| QueueMr { title: title.into(), ..mr };
        let sections = Sections {
            mine: vec![
                titled("feat: store the page", QueueMr { merge_verdict: MergeVerdict::Mergeable, ..mr(61, "nina", "pdf-1", "main") }),
                titled("feat: label PDFs", QueueMr { draft: true, ..mr(62, "nina", "pdf-2", "pdf-1") }),
            ],
            to_review: vec![titled("fix: retry the export", mr(72, "omar", "export-2", "export-1"))],
            open: vec![titled("fix: count the rows", QueueMr { conflicts: true, ..mr(71, "omar", "export-1", "main") })],
            ..Sections::default()
        };
        track::from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), None, &Memory::default())
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 9, 3, 0, 0, 0).unwrap()
    }

    #[test]
    fn what_waits_on_me_prints_before_the_tracks() {
        insta::assert_snapshot!(text(&tracks(), Some(&"acme/widgets".into()), Theme::plain(), now()));
    }

    #[test]
    fn a_list_of_every_project_names_the_one_of_each_track() {
        assert!(text(&tracks(), None, Theme::plain(), now()).contains("\nstore the page · 2 steps · 2 on you · acme/widgets\n"));
    }

    #[test]
    fn a_step_that_frees_many_counts_them() {
        let above = |number: u64| mr(number, "nina", &format!("pdf-{number}"), &format!("pdf-{}", number - 1));
        let sections = Sections { mine: (1..=5).map(above).collect(), ..Sections::default() };
        let tracks = track::from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), None, &Memory::default());
        let freed: Vec<String> = tracks[0].steps.iter().map(Step::frees_words).collect();
        assert_eq!(freed, ["frees 4 steps", "frees !3 !4 !5", "frees !4 !5", "frees !5", ""]);
    }

    /// The bulk export plan with two MRs: one of its steps, open though it is ticked, and one that names no step.
    fn planned() -> Vec<Track> {
        let saying = |title: &str, description: &str, mr: QueueMr| QueueMr { title: title.into(), description: description.into(), ..mr };
        let path = "docs/plans/bulk-export-plan.md";
        let sections = Sections {
            mine: vec![
                saying("feat: own an export", &format!("Plan: {path}#A"), mr(81, "nina", "export-job", "main")),
                saying("docs: say how exports work", path, mr(82, "nina", "export-docs", "main")),
            ],
            ..Sections::default()
        };
        let plan = track::Plan::parse(path, include_str!("../track/fixtures/bulk-export-plan.md")).unwrap();
        let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
        track::from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), Some(&plans), &Memory::default())
    }

    #[test]
    fn a_plan_prints_its_steps_left_what_can_start_and_what_to_check() {
        insta::assert_snapshot!(text(&planned(), Some(&"acme/widgets".into()), Theme::plain(), now()));
    }

    #[test]
    fn json_gives_the_brief_of_a_step_that_can_start_and_what_the_plan_says_of_each() {
        let tracks = planned();
        let page = serde_json::to_value(page(&tracks)).unwrap();
        let start = &page["can_start"][0];
        assert_eq!((&start["track"], &start["step"]), (&"acme/widgets:docs/plans/bulk-export-plan.md".into(), &"p1".into()));
        assert!(start["brief"].as_str().unwrap().ends_with("Plan: docs/plans/bulk-export-plan.md#p1"));
        let track = &page["tracks"][0];
        assert_eq!(track["plan"]["path"], "docs/plans/bulk-export-plan.md");
        let a = track["steps"].as_array().unwrap().iter().find(|step| step["id"] == "A").unwrap();
        assert_eq!((&a["drift"], &a["notes"]["is_ticked"]), (&"ticked_with_open_mr".into(), &true.into()));
        assert_eq!((&a["mrs"][0]["number"], &a["mrs"][0]["matched_by"]), (&81.into(), &"description".into()));
    }

    #[test]
    fn a_merged_mr_of_a_stack_is_a_merged_step_and_json_says_its_state() {
        let records = serde_json::json!([{"id": "acme/widgets!61", "members": [{"mr": {"project": "acme/widgets", "number": 61}}, {
            "mr": {"project": "acme/widgets", "number": 62}, "builds_on": {"project": "acme/widgets", "number": 61}}]}]);
        let memory = Memory::new(
            serde_json::from_value(records).unwrap(),
            vec![FoundMr { mr: mr(61, "nina", "pdf-1", "main"), state: MrState::Merged }],
        );
        let sections = Sections { mine: vec![mr(62, "nina", "pdf-2", "main")], ..Sections::default() };
        let tracks = track::from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), None, &memory);
        let steps = serde_json::to_value(page(&tracks)).unwrap()["tracks"][0]["steps"].clone();
        assert_eq!((&steps[0]["stage"], &steps[0]["mrs"][0]["state"]), (&"merged".into(), &"merged".into()));
        assert_eq!(steps[1]["mrs"][0]["state"], "opened");
        assert!(text(&tracks, None, Theme::plain(), now()).contains("1 of 2 merged"));
    }

    #[test]
    fn a_queue_with_no_stack_says_what_makes_a_track() {
        assert_eq!(text(&[], None, Theme::plain(), now()), "no track: a plan with steps, or two MRs stacked on each other, make one\n");
    }

    #[test]
    fn json_names_what_waits_on_me_by_the_ids_of_its_track_and_step() {
        let tracks = tracks();
        let page = serde_json::to_value(page(&tracks)).unwrap();
        let first = serde_json::json!({
            "track": "acme/widgets!61", "step": "!61", "who": "me", "act": "merge", "why": "it can merge",
            "mr": {"project": "acme/widgets", "number": 61}, "since": "2026-09-01T00:00:00Z", "frees": ["!62"],
        });
        assert_eq!(page["waits_on_you"][0], first);
    }

    #[test]
    fn json_gives_each_step_its_place_and_who_moves_it() {
        let tracks = tracks();
        let step = serde_json::to_value(page(&tracks)).unwrap()["tracks"][0]["steps"][1].clone();
        let of = |key: &str| step[key].clone();
        assert_eq!((of("id"), of("role"), of("stage")), ("!62".into(), "main".into(), "draft".into()));
        assert_eq!((of("needs"), of("frees")), (serde_json::json!(["!61"]), serde_json::json!([])));
        assert_eq!((step["turn"]["who"].clone(), step["turn"]["act"].clone()), ("me".into(), "mark_ready".into()));
        assert_eq!(step["mrs"][0]["number"], 62);
    }
}

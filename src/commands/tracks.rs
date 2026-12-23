use super::list;
use crate::cli::ListArgs;
use crate::ctx::Ctx;
use crate::forge::ProjectPath;
use crate::render::{self, Cell, Style, Theme, cell, right};
use crate::track::{self, Stage, Step, StepId, Track, TrackId, Turn, Waiting, Who};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;

const NAME_W: usize = 48;
/// How many freed steps a row names before it only counts them.
const MOST_NAMED: usize = 3;

/// What `--json` prints.
#[derive(Serialize)]
struct TracksJson<'a> {
    waits_on_you: Vec<WaitingJson<'a>>,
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

/// Prints the tracks of the queue `revu list` reads, what waits on me first.
pub async fn run(ctx: &Ctx, args: ListArgs) -> Result<()> {
    let listed = list::read_queue(ctx, &args).await?;
    let tracks = track::from_queue(&listed.sections, &listed.hosts(ctx), &listed.me);
    if ctx.json {
        return crate::ctx::emit(&page(&tracks));
    }
    print!("{}", text(&tracks, ctx.project.as_ref(), Theme::detect(), Utc::now()));
    Ok(())
}

fn page(tracks: &[Track]) -> TracksJson<'_> {
    TracksJson { waits_on_you: track::waits_on_me(tracks).into_iter().map(WaitingJson::from).collect(), tracks }
}

fn text(tracks: &[Track], project: Option<&ProjectPath>, theme: Theme, now: DateTime<Utc>) -> String {
    let scope = list::scope_line(project, theme);
    if tracks.is_empty() {
        return format!("{scope}{}\n", theme.paint("no track: two MRs stacked on each other make one", Style::Dim));
    }
    let waiting = track::waits_on_me(tracks);
    let on_me = match waiting.as_slice() {
        [] => String::new(),
        waiting => {
            let rows: Vec<Vec<Cell>> = waiting.iter().map(|waiting| waiting_row(waiting, now)).collect();
            theme.block("WAITS ON YOU", &waiting.len().to_string(), &rows)
        }
    };
    let blocks: String = tracks.iter().map(|track| track_block(track, project, theme, now)).collect();
    format!("{scope}{on_me}{blocks}")
}

fn waiting_row(waiting: &Waiting<'_>, now: DateTime<Utc>) -> Vec<Cell> {
    let Waiting { track, step, act, turn } = waiting;
    vec![
        cell(format!("  {}", act.words()), Style::Warn),
        cell(step.id.to_string(), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(render::truncate(&track.name, NAME_W), Style::Dim),
        cell(frees_text(step), Style::Plain),
        right(render::age(turn.since, now), Style::Dim),
    ]
}

/// The project is named only on a list of every project.
fn track_block(track: &Track, scope: Option<&ProjectPath>, theme: Theme, now: DateTime<Utc>) -> String {
    let on_me = Some(track.waits_on_me().count()).filter(|&count| count > 0).map(|count| format!("{count} on you"));
    let project = scope.is_none().then(|| track.project.to_string());
    let facts: Vec<String> = [Some(format!("· {} steps", track.steps.len())), on_me, project].into_iter().flatten().collect();
    let rows: Vec<Vec<Cell>> = track.steps.iter().map(|step| step_row(step, now)).collect();
    theme.block(&render::truncate(&track.name, NAME_W), &facts.join(" · "), &rows)
}

fn step_row(step: &Step, now: DateTime<Utc>) -> Vec<Cell> {
    let draft = if step.stage == Stage::Draft { "draft" } else { "" };
    let (who, why, age) = match &step.turn {
        Some(turn) => (who_cell(&turn.who), turn.why.as_str(), render::age(turn.since, now)),
        None => (cell("", Style::Plain), "", String::new()),
    };
    let needs = if step.needs.is_empty() { String::new() } else { format!("on {}", join_ids(&step.needs)) };
    vec![
        cell(format!("  {}", step.id), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(draft, Style::Dim),
        cell(needs, Style::Dim),
        who,
        cell(why, Style::Dim),
        right(age, Style::Dim),
    ]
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

fn frees_text(step: &Step) -> String {
    match step.frees.len() {
        0 => String::new(),
        1..=MOST_NAMED => format!("frees {}", join_ids(&step.frees)),
        many => format!("frees {many} steps"),
    }
}

fn join_ids(steps: &[StepId]) -> String {
    steps.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::{Hosts, Kind, MergeVerdict, QueueMr, Sections};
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
        track::from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into())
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
        let tracks = track::from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into());
        let freed: Vec<String> = tracks[0].steps.iter().map(frees_text).collect();
        assert_eq!(freed, ["frees 4 steps", "frees !3 !4 !5", "frees !4 !5", "frees !5", ""]);
    }

    #[test]
    fn a_queue_with_no_stack_says_what_makes_a_track() {
        assert_eq!(text(&[], None, Theme::plain(), now()), "no track: two MRs stacked on each other make one\n");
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

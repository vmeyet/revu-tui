use super::list::{self, ListedQueue};
use crate::agent::{Agent, Listing, Stop, Subject, Watched};
use crate::cli::ListArgs;
use crate::ctx::{Ctx, Home};
use crate::forge::{FoundMr, Kind, MrKey, ProjectPath, Sections};
use crate::log::OrWarn as _;
use crate::open::Checkout;
use crate::render::{self, Cell, Style, Theme, cell, right};
use crate::sizes::Counter;
use crate::track::{
    self, AI_MARK, About, AgentCounts, AgentFacts, Inputs, Memory, Origin, Outcome, Plans, Role, ScoreOf, Sighting, Spot, Stage, Step,
    StepId, ToCheck, Track, TrackId, TrackStep, Turn, Unlisted, Waiting, Who, Writer,
};
use crate::track_store::{self, Asker};
use anyhow::Result;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

const NAME_W: usize = 48;
const ABOUT_W: usize = 100;
/// Room for what a plan says blocks a step.
const BLOCKER_W: usize = 80;
/// Room for why an MR may do a step.
const GUESS_W: usize = 80;
const QUESTION_W: usize = 80;

/// What `--json` prints.
#[derive(Serialize)]
struct TracksJson<'a> {
    agents: AgentsJson,
    waits_on_you: Vec<WaitingJson<'a>>,
    can_start: Vec<StartableJson<'a>>,
    tracks: Vec<TrackJson<'a>>,
}

/// How many agents ask me something or work; each step has its own under `agents`.
#[derive(Serialize)]
struct AgentsJson {
    asking: usize,
    working: usize,
    in_no_track: Vec<AgentFacts>,
}

impl From<&AgentCounts> for AgentsJson {
    fn from(counts: &AgentCounts) -> Self {
        let in_no_track = counts.in_no_track.iter().map(|watched| AgentFacts::from(watched.as_ref())).collect();
        Self { asking: counts.asking, working: counts.working, in_no_track }
    }
}

#[derive(Serialize)]
struct TrackJson<'a> {
    #[serde(flatten)]
    track: &'a Track,
    /// The reader put it away: it gives no step to `can_start`.
    archived: bool,
    about: About,
}

impl<'a> From<&'a Track> for TrackJson<'a> {
    fn from(track: &'a Track) -> Self {
        Self { track, archived: track.is_archived(), about: about(track, |day| day.date_naive().to_string()) }
    }
}

/// A step of `tracks` that waits on me, by its ids.
#[derive(Serialize)]
struct WaitingJson<'a> {
    track: &'a TrackId,
    step: &'a StepId,
    #[serde(flatten)]
    turn: &'a Turn,
    frees: Vec<&'a StepId>,
}

impl<'a> From<Waiting<'a>> for WaitingJson<'a> {
    fn from(waiting: Waiting<'a>) -> Self {
        let Waiting { track, step, turn, .. } = waiting;
        Self { track: &track.id, step: &step.id, turn, frees: track.freed_by(step) }
    }
}

/// A step of `tracks` that may start now, by its ids.
#[derive(Serialize)]
struct StartableJson<'a> {
    track: &'a TrackId,
    step: &'a StepId,
    frees: Vec<&'a StepId>,
    /// What to tell whoever builds it.
    brief: Option<String>,
}

impl<'a> From<TrackStep<'a>> for StartableJson<'a> {
    fn from(startable: TrackStep<'a>) -> Self {
        let TrackStep { track, step } = startable;
        Self { track: &track.id, step: &step.id, frees: track.freed_by(step), brief: track.brief(step) }
    }
}

/// Prints the tracks of the checkout's plans and of the queue `revu list` reads, what waits on me first.
pub async fn run(ctx: &Ctx, args: ListArgs) -> Result<()> {
    let now = Utc::now();
    let checkout = ctx.checkout();
    let (config, started_in) = (ctx.config.clone(), checkout.clone());
    let stop = Stop::default();
    // None needs the others. All are waited for, even once the queue fails: leaving would let a program run on with nobody to stop it.
    let (sessions, plans, queues) = tokio::join!(
        sessions_of(move || Agent::of_config(&config, started_in.as_ref()), stop.clone()),
        plans_of(ctx, checkout.as_ref(), now),
        async { read_queues(ctx, &args).await.inspect_err(|_| stop.ask()) }
    );
    let (tracks, agents) = tracks_of(ctx, queues?, plans.as_ref(), sessions, now.date_naive()).await;
    if ctx.json {
        return crate::ctx::emit(&page(&tracks, &agents));
    }
    print!("{}", text(&tracks, &agents, ctx.project.as_ref(), ctx.forge.kind(), Theme::detect(), now));
    Ok(())
}

/// The queue to show, with what revu held before it was read.
struct Queues {
    memory: Memory,
    /// `None` under `--cached`, and when none was cached: `listed` is then all there is.
    cached: Option<ListedQueue>,
    listed: ListedQueue,
    origin: Origin,
}

/// The cached queue, then the fresh one unless `--cached`.
async fn read_queues(ctx: &Ctx, args: &ListArgs) -> Result<Queues> {
    let others = list::other_hosts(ctx);
    let memory = track_store::read(&ctx.cache, &others, ctx.project.as_ref());
    let cached = list::read_queue(ctx, others.clone(), &ListArgs { cached: true }).await;
    if args.cached {
        return Ok(Queues { memory, cached: None, listed: cached?, origin: Origin::Cache });
    }
    let listed = list::read_queue(ctx, others, args).await?;
    Ok(Queues { memory, cached: cached.ok(), listed, origin: Origin::Forge })
}

/// The tracks to show, as the page of the TUI has them, with the agents on them.
async fn tracks_of(
    ctx: &Ctx,
    queues: Queues,
    plans: Option<&Plans>,
    sessions: Vec<Watched>,
    today: NaiveDate,
) -> (Vec<Track>, AgentCounts) {
    let Queues { memory, cached, listed, origin } = queues;
    // What revu asked Jev before, never a new question: a command prints at once.
    let is_jev_on = crate::ai::is_jev_on(&ctx.config.ai);
    let score_of = |mr: &MrKey| track_store::jev_score(&ctx.cache, &listed.others, mr);
    let overviews = &track_store::overviews(&ctx.cache, &listed.others, ctx.config.tracks.ai_model());
    let outcome = |listed: &ListedQueue, origin: Origin, memory: Option<Memory>, shown: &[Track], agents: &Listing| {
        let (sections, hosts, me) = (&listed.sections, &listed.hosts(ctx), &listed.me);
        let (sessions, last_read) = (&agents.sessions, &agents.last_read);
        let guesses = ctx.config.tracks.guesses;
        let scores: Option<&ScoreOf<'_>> = if is_jev_on { Some(&score_of) } else { None };
        Inputs { sections, origin, hosts, me, plans, memory, shown, sessions, last_read, overviews, today, guesses, scores }.outcome()
    };
    let (memory, shown) = match cached {
        Some(cached) => {
            let before = outcome(&cached, Origin::Cache, Some(memory), &[], &Listing::default());
            (before.memory, before.tracks)
        }
        None => (Some(memory), vec![]),
    };
    warn_of_a_cut_queue(&listed.sections, plans);
    let agents = agents_on(ctx, &listed, sessions);
    let unanswered = outcome(&listed, origin, memory.clone(), &shown, &agents);
    let Outcome { tracks, to_save, .. } = match unanswered.unlisted {
        Some(unlisted) => {
            let found = ask_unlisted(ctx, &listed.others, unlisted).await;
            outcome(&listed, Origin::ForgeAsked, memory.map(|memory| memory.with_found(found)), &shown, &agents)
        }
        None => unanswered,
    };
    remember(ctx, to_save);
    let counts = AgentCounts::new(&tracks, &agents.sessions);
    (tracks, counts)
}

/// What the agents do, when `[agent]` is on; when the agent does not answer, the tracks still show and stderr says why.
/// Asking for the `stop` ends it at once, without a word.
async fn sessions_of(agent: impl FnOnce() -> Option<Agent> + Send + 'static, stop: Stop) -> Vec<Watched> {
    let asked = stop.clone();
    let sessions = crate::blocking::run(|| agent().map_or_else(|| Ok(vec![]), |agent| agent.sessions(stop))).await;
    let say = |error: &anyhow::Error| {
        if !asked.is_asked() {
            eprintln!("! the agents are not shown: {error:#}");
        }
    };
    sessions.inspect_err(say).unwrap_or_default()
}

/// `sessions` with the rows of `listed` revu remembers each for.
fn agents_on(ctx: &Ctx, listed: &ListedQueue, sessions: Vec<Watched>) -> Listing {
    let hosts = listed.hosts(ctx);
    let subjects: Vec<Subject> =
        listed.sections.all().map(|row| Subject::of_row(row, hosts.kind_of(&row.key()), listed.me.on_row(row))).collect();
    let cache_of = |key: &MrKey| Counter { forge: &ctx.forge, cache: &ctx.cache, others: &listed.others }.cache_of(key);
    Listing::new(sessions, &subjects, cache_of)
}

fn warn_of_a_cut_queue(sections: &Sections, plans: Option<&Plans>) {
    if sections.cuts_open && plans.is_some() {
        eprintln!("! revu did not read every open MR of the project, so it does not say which steps can start");
    }
}

/// Where the MRs that left the queue stand now.
async fn ask_unlisted(ctx: &Ctx, others: &[Home], unlisted: Unlisted) -> Vec<FoundMr> {
    let asked = unlisted.to_ask.len();
    let found = Asker { forge: &ctx.forge, cache: &ctx.cache, others }.ask(ctx.project.as_ref(), unlisted).await;
    if found.len() < asked {
        eprintln!("! the forge did not say whether {} MRs of your tracks merged", asked - found.len());
    }
    found
}

fn remember(ctx: &Ctx, sighting: Option<Sighting>) {
    if let Some(sighting) = sighting {
        track_store::save(&ctx.cache, ctx.project.as_ref(), &sighting).or_warn("remembering the tracks");
    }
}

/// The plans of the checkout revu runs in; none under `--all`, whose queue cannot say how far they went. When git cannot read them,
/// the stacks still show and stderr says why.
async fn plans_of(ctx: &Ctx, checkout: Option<&Checkout>, now: DateTime<Utc>) -> Option<Plans> {
    ctx.project.as_ref()?;
    let plans = crate::plans::read(checkout?, &ctx.config.tracks.plans, &ctx.cache, now).await;
    plans.inspect_err(|e| eprintln!("! no plan is read: {e:#}")).ok()
}

fn page<'a>(tracks: &'a [Track], agents: &AgentCounts) -> TracksJson<'a> {
    TracksJson {
        agents: AgentsJson::from(agents),
        waits_on_you: track::waits_on_me(tracks).into_iter().map(WaitingJson::from).collect(),
        can_start: track::can_start(tracks).into_iter().map(StartableJson::from).collect(),
        tracks: tracks.iter().map(TrackJson::from).collect(),
    }
}

fn about(track: &Track, day: impl FnOnce(DateTime<Utc>) -> String) -> About {
    track.about(|mr| mr.author.clone(), day)
}

fn text(tracks: &[Track], agents: &AgentCounts, project: Option<&ProjectPath>, kind: Kind, theme: Theme, now: DateTime<Utc>) -> String {
    let scope = list::scope_line(project, theme);
    let agents = agents_line(agents, theme);
    if tracks.is_empty() {
        return format!(
            "{scope}{agents}{}\n",
            theme.paint("no track: a plan with steps, or two MRs stacked on each other, make one", Style::Dim)
        );
    }
    let waiting = track::waits_on_me(tracks).iter().map(|waiting| waiting_row(waiting, now)).collect();
    let startable = track::can_start(tracks).iter().map(startable_row).collect();
    let (archived, shown): (Vec<&Track>, Vec<&Track>) = tracks.iter().partition(|track| track.is_archived());
    let to_check = shown.iter().flat_map(|track| rows_to_check(track, kind)).collect();
    let (mine, others): (Vec<&Track>, Vec<&Track>) = shown.into_iter().partition(|track| track.is_mine);
    let others = others.into_iter().map(|track| other_row(track, project)).collect();
    let blocks: String = mine.into_iter().map(|track| track_block(track, project, kind, theme, now)).collect();
    let titled = |title: &str, rows: Vec<Vec<Cell>>| {
        if rows.is_empty() { String::new() } else { theme.block(title, &rows.len().to_string(), &rows) }
    };
    let (waiting, startable) = (titled("WAITS ON YOU", waiting), titled("CAN START", startable));
    let (others, to_check, archive) = (titled("OTHERS", others), titled("TO CHECK", to_check), archive_line(archived.len(), theme));
    format!("{scope}{agents}{waiting}{startable}{blocks}{others}{to_check}{archive}")
}

/// `ARCHIVED 2`, as on the page while the archive is closed: `--json` has its tracks.
fn archive_line(count: usize, theme: Theme) -> String {
    if count == 0 { String::new() } else { theme.heading("ARCHIVED", &count.to_string()) }
}

/// `2 agents ask you · 4 working · 1 agent in no track`; nothing while none asks nor works.
fn agents_line(agents: &AgentCounts, theme: Theme) -> String {
    let painted = agents.words().into_iter().zip([Style::Warn, Style::Accent, Style::Dim]);
    let parts: Vec<String> = painted.filter_map(|(words, style)| Some(theme.paint(&words?, style))).collect();
    if parts.is_empty() { String::new() } else { format!("{}\n\n", parts.join(" · ")) }
}

fn startable_row(startable: &TrackStep<'_>) -> Vec<Cell> {
    let TrackStep { track, step } = startable;
    vec![
        cell(format!("  {}", step.id), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(render::truncate(&track.name, NAME_W), Style::Dim),
        cell(track.frees_words(step), Style::Plain),
    ]
}

/// A track of somebody else: its steps are in `--json` only.
fn other_row(track: &Track, scope: Option<&ProjectPath>) -> Vec<Cell> {
    let authors: Vec<&str> = track.mr_by_author().into_iter().map(|mr| mr.author.as_str()).collect();
    let project = scope.is_none().then(|| track.project.to_string());
    vec![
        cell(format!("  {}", render::truncate(&track.name, NAME_W)), Style::Plain),
        cell(authors.join(", "), Style::Dim),
        right(track.merged_of_all(), Style::Dim),
        cell(track.state_words(), Style::Dim),
        cell(project.unwrap_or_default(), Style::Dim),
    ]
}

fn rows_to_check(track: &Track, kind: Kind) -> impl Iterator<Item = Vec<Cell>> {
    let row = |at: String, what: String| {
        vec![cell(format!("  {at}"), Style::Accent), cell(what, Style::Warn), cell(render::truncate(&track.name, NAME_W), Style::Dim)]
    };
    let guesses = track.guesses.iter().map(move |guess| {
        let what = format!("may do {}: {}", guess.step, guess.why());
        row(format!("{}?", kind.reference(guess.mr.number)), render::truncate(&what, GUESS_W))
    });
    let found = track.to_check().map(move |ToCheck { at, what }| {
        let at = match at {
            Spot::Step(id) => id.to_string(),
            Spot::Line { path, line } => format!("{path}:{line}"),
        };
        row(at, what.to_owned())
    });
    guesses.chain(found)
}

fn waiting_row(waiting: &Waiting<'_>, now: DateTime<Utc>) -> Vec<Cell> {
    let Waiting { track, step, next_move, turn } = waiting;
    vec![
        cell(format!("  {}", next_move.words()), Style::Warn),
        cell(step.id.to_string(), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(render::truncate(&track.name, NAME_W), Style::Dim),
        cell(track.frees_words(step), Style::Plain),
        right(age_of(turn, now), Style::Dim),
    ]
}

/// The project is named only on a list of every project. Merged steps are counted, not listed, but for one an agent asks or works on.
fn track_block(track: &Track, scope: Option<&ProjectPath>, kind: Kind, theme: Theme, now: DateTime<Utc>) -> String {
    let on_me = Some(track.waits_on_me().count()).filter(|&count| count > 0).map(|count| format!("{count} on you"));
    let project = scope.is_none().then(|| track.project.to_string());
    let count = format!("· {}", track.finished_words().unwrap_or_else(|| track.progress()));
    let facts: Vec<String> = [Some(count), on_me, project].into_iter().flatten().collect();
    let left = track.steps.iter().filter(|step| step.stage != Stage::Merged || step.agent_state().is_some());
    let rows: Vec<Vec<Cell>> = left.map(|step| step_row(track, step, kind, now)).collect();
    let heading = theme.heading(&render::truncate(&track.name, NAME_W), &facts.join(" · "));
    format!("{heading}{}{}\n", about_line(track, theme, now), theme.table(&rows))
}

/// Nothing for a track with no words and no MR.
fn about_line(track: &Track, theme: Theme, now: DateTime<Utc>) -> String {
    let About { text, by } = about(track, |day| render::age(day, now));
    let text = if by == Writer::Ai { format!("{AI_MARK} {text}") } else { text };
    match text.as_str() {
        "" => String::new(),
        text => format!("  {}\n", theme.paint(&render::truncate(text, ABOUT_W), Style::Dim)),
    }
}

fn step_row(track: &Track, step: &Step, kind: Kind, now: DateTime<Utc>) -> Vec<Cell> {
    let (why, age) = match (&step.turn, step.stage) {
        (Some(turn), _) => (why(turn, step), age_of(turn, now)),
        (None, Stage::Blocked) => (render::truncate(&step.blocked_by().unwrap_or_default(), BLOCKER_W), String::new()),
        (None, _) => (step.parts_words().unwrap_or_default(), String::new()),
    };
    let joined = track.joined_guess(step).map(|guess| format!("{}? may do it", kind.reference(guess.mr.number)));
    let why = joined.into_iter().chain(Some(why).filter(|why| !why.is_empty())).collect::<Vec<_>>().join(" · ");
    let below = track.open_needs(step);
    let needs = if below.is_empty() { String::new() } else { format!("on {}", track::join_ids(below)) };
    let agent = step.agent_state().map(|state| format!(" {}", state.symbol())).unwrap_or_default();
    vec![
        cell(format!("  {}{agent}", step.id), Style::Accent),
        cell(render::truncate(&step.name, NAME_W), Style::Plain),
        cell(if step.role == Role::Main { "" } else { step.role.words() }, Style::Dim),
        cell(if step.stage == Stage::Draft { step.stage.words() } else { "" }, Style::Dim),
        cell(needs, Style::Dim),
        next_cell(step),
        cell(why, Style::Dim),
        right(age, Style::Dim),
    ]
}

fn age_of(turn: &Turn, now: DateTime<Utc>) -> String {
    turn.since.map(|since| render::age(since, now)).unwrap_or_default()
}

/// The fact behind `turn`, with what the agents of the step ask when it is that.
fn why(turn: &Turn, step: &Step) -> String {
    let questions: Vec<String> = step.questions().into_iter().map(|question| render::truncate(question, QUESTION_W)).collect();
    if questions.is_empty() { turn.why.clone() } else { format!("{}: {}", turn.why, questions.join(" · ")) }
}

/// Who moves the step next, else how far it is.
fn next_cell(step: &Step) -> Cell {
    match (step.turn.as_ref().map(|turn| &turn.who), step.stage) {
        (Some(me @ Who::Me { .. }), _) => cell(format!("you: {}", me.words()), Style::Warn),
        (Some(who @ Who::Nobody), _) => cell(who.words(), Style::Dim),
        (Some(who), _) => cell(who.words(), Style::Plain),
        (None, stage @ Stage::CanStart) => cell(stage.words(), Style::Accent),
        (None, stage @ Stage::Blocked) => cell(stage.words(), Style::Bad),
        (None, stage @ Stage::Merged) => cell(stage.words(), Style::Dim),
        (None, _) => cell(Stage::Waits.words(), Style::Dim),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Watched;
    use crate::agent::tests::Script;
    use crate::agent::{self, ProjectBranch, SessionState};
    use crate::auth::HostOrigin;
    use crate::cache::keys;
    use crate::commands::show::tests::{ctx, gitlab_on};
    use crate::forge::Kind::GitLab;
    use crate::forge::local::tests::Repo;
    use crate::forge::{FoundMr, MergeVerdict, MrState, QueueMr, Sections};
    use crate::plans::tests::pushed;
    use crate::track::Edit;
    use crate::track::fixture::{self, mr, plan_track};
    use chrono::TimeZone;
    use std::collections::HashMap;
    use std::sync::Arc;
    use wiremock::matchers::{any, body_string_contains};
    use wiremock::{Mock, MockServer, ResponseTemplate};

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
        fixture::tracks(&sections, None, &Memory::default())
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 9, 3, 0, 0, 0).unwrap()
    }

    #[test]
    fn what_waits_on_me_prints_before_the_tracks() {
        insta::assert_snapshot!(text(&tracks(), &AgentCounts::default(), Some(&"acme/widgets".into()), GitLab, Theme::plain(), now()));
    }

    #[test]
    fn a_list_of_every_project_names_the_one_of_each_track() {
        let printed = text(&tracks(), &AgentCounts::default(), None, GitLab, Theme::plain(), now());
        assert!(printed.contains("\nstore the page · 2 steps · 2 on you · acme/widgets\n"), "{printed}");
        let other = printed.lines().find(|line| line.contains("count the rows") && line.contains("omar")).unwrap();
        assert!(other.trim_end().ends_with("2 in review  acme/widgets"), "{printed}");
    }

    #[test]
    fn json_says_which_tracks_are_mine() {
        let page = serde_json::to_value(page(&tracks(), &AgentCounts::default())).unwrap();
        let mine: Vec<_> = page["tracks"].as_array().unwrap().iter().map(|track| (&track["name"], &track["mine"])).collect();
        assert_eq!(mine, [(&"store the page".into(), &true.into()), (&"count the rows".into(), &false.into())]);
    }

    #[test]
    fn a_plan_with_no_goal_and_no_mr_prints_no_line_about_it() {
        let track = plan_track("# Plan: bulk export\n\n## Steps\n- [ ] **A. Job.**\n");
        assert_eq!(about_line(&track, Theme::plain(), now()), "");
    }

    #[test]
    fn a_long_goal_is_cut_to_one_line() {
        let track = plan_track(&format!("# Plan: bulk export\n\n## Goal\n{}\n\n## Steps\n- [ ] **A. Job.**\n", "x".repeat(200)));
        assert_eq!(about_line(&track, Theme::plain(), now()), format!("  {}…\n", "x".repeat(ABOUT_W - 1)));
    }

    #[test]
    fn a_step_that_frees_many_counts_them() {
        let above = |number: u64| mr(number, "nina", &format!("pdf-{number}"), &format!("pdf-{}", number - 1));
        let sections = Sections { mine: (1..=5).map(above).collect(), ..Sections::default() };
        let tracks = fixture::tracks(&sections, None, &Memory::default());
        let freed: Vec<String> = tracks[0].steps.iter().map(|step| tracks[0].frees_words(step)).collect();
        assert_eq!(freed, ["frees 4 steps", "frees !3 !4 !5", "frees !4 !5", "frees !5", ""]);
    }

    /// The bulk export plan with my MR of its step B, whose agent asks, an agent at work on C, and one on no step.
    fn with_agents() -> (Vec<Track>, AgentCounts) {
        let path = "docs/plans/bulk-export-plan.md";
        let plan = track::Plan::parse(path, include_str!("../track/fixtures/bulk-export-plan.md")).unwrap();
        let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
        let rows = QueueMr { title: "feat: stream the rows".into(), ..mr(81, "nina", "rows", "main") };
        let sections = Sections { mine: vec![QueueMr { description: format!("Plan: {path}#B"), ..rows.clone() }], ..Sections::default() };
        let asks = Watched {
            question: Some("One table for partial refunds, or two?".into()),
            remembered_for: vec![rows.key()],
            ..fixture::session("stream the rows", SessionState::Waiting)
        };
        let branch = Some(ProjectBranch { project: "acme/widgets".into(), name: "feat/bulk-export-c".into() });
        let works = Watched { branch, ..fixture::session("progress bar", SessionState::Working) };
        let sessions = [asks, works, fixture::session("copy pass", SessionState::Working)].map(Arc::new);
        let tracks = fixture::tracks_with(&sections, Some(&plans), &Memory::default(), &sessions, &HashMap::new());
        let counts = AgentCounts::new(&tracks, &sessions);
        (tracks, counts)
    }

    #[test]
    fn an_archived_track_is_only_counted_and_json_still_has_it() {
        let sections = Sections { mine: vec![mr(61, "nina", "pdf-1", "main"), mr(62, "nina", "pdf-2", "pdf-1")], ..Sections::default() };
        let stack = fixture::tracks(&sections, None, &Memory::default()).remove(0);
        let archive = Edit::of_archive(&stack, fixture::today());
        let tracks = fixture::tracks(&sections, None, &Memory::default().with_edit(&archive));
        let printed = text(&tracks, &AgentCounts::default(), Some(&"acme/widgets".into()), GitLab, Theme::plain(), now());
        assert!(printed.ends_with("ARCHIVED 1\n") && !printed.contains("2 steps"), "{printed}");
        let json = |tracks: &[Track]| serde_json::to_value(page(tracks, &AgentCounts::default())).unwrap()["tracks"][0]["archived"].clone();
        assert_eq!((json(&tracks), json(&[stack])), (true.into(), false.into()));
    }

    #[test]
    fn an_agent_that_asks_prints_first_with_its_question_and_the_others_are_counted() {
        let (tracks, agents) = with_agents();
        insta::assert_snapshot!(text(&tracks, &agents, Some(&"acme/widgets".into()), GitLab, Theme::plain(), now()));
    }

    #[test]
    fn json_gives_the_agents_of_each_step_and_names_those_in_no_track() {
        let (tracks, agents) = with_agents();
        let page = serde_json::to_value(page(&tracks, &agents)).unwrap();
        assert_eq!((&page["agents"]["asking"], &page["agents"]["working"]), (&1.into(), &2.into()));
        assert_eq!(page["agents"]["in_no_track"][0]["name"], "copy pass");
        assert_eq!((&page["waits_on_you"][0]["act"], &page["waits_on_you"][0]["step"]), (&"answer_agent".into(), &"B".into()));
        let b = page["tracks"][0]["steps"].as_array().unwrap().iter().find(|step| step["id"] == "B").unwrap();
        let rows_key = serde_json::to_value(mr(81, "nina", "rows", "main").key()).unwrap();
        let asks = serde_json::json!({
            "name": "stream the rows", "state": "waiting", "since": "2026-09-01T01:00:00Z",
            "question": "One table for partial refunds, or two?", "tied_by": "remembered",
            "mrs": [rows_key],
        });
        assert_eq!(b["agents"][0], asks);
    }

    #[tokio::test]
    async fn the_agents_are_read_for_the_rows_of_the_queue_and_one_that_fails_leaves_the_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = widgets_in(dir.path(), &MockServer::start().await);
        let row = mr(81, "nina", "rows", "main");
        let polled_since = serde_json::json!({"agent_read_at": "2026-09-02T10:00:00Z", "opened_at": "2026-09-03T10:00:00Z"});
        ctx.cache.write(&keys::state(&row.key()), &polled_since).unwrap();
        let sections = Sections { mine: vec![row.clone()], ..Sections::default() };
        let listed = ListedQueue { sections, me: "nina".into(), others: vec![] };
        let listing = r#"[{"id": "ab", "sessionId": "ab-0", "kind": "background", "status": "idle", "state": "blocked"}]"#;
        let sessions = async |script: Script| {
            let agent = agent::tests::claude(script, dir.path(), false).0;
            sessions_of(|| Some(agent), Stop::default()).await
        };
        let found = agents_on(&ctx, &listed, sessions(Script::default().says("claude agents", listing)).await);
        assert_eq!(
            (found.sessions.len(), found.last_read.get(&row.key()).map(DateTime::to_rfc3339)),
            (1, Some("2026-09-02T10:00:00+00:00".into()))
        );
        assert_eq!(sessions(Script::default().fails("claude agents", "claude: not found")).await, []);
        assert_eq!(sessions_of(|| None, Stop::default()).await, []);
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
        fixture::tracks(&sections, Some(&plans), &Memory::default())
    }

    #[test]
    fn a_plan_prints_its_steps_left_what_can_start_and_what_to_check() {
        insta::assert_snapshot!(text(&planned(), &AgentCounts::default(), Some(&"acme/widgets".into()), GitLab, Theme::plain(), now()));
    }

    #[test]
    fn a_step_says_how_many_parts_are_done_or_the_question_that_blocks_it() {
        let steps = "- [ ] **A. Mail.**\n  - [x] A1. x.\n  - [ ] A2. y.\n- [ ] **B. Send.** Blocked by open question 1.\n";
        let track = plan_track(&format!("## Steps\n{steps}\n## Open questions\n1. **Who pays.** Finance?\n"));
        let page = text(&[track], &AgentCounts::default(), Some(&"acme/widgets".into()), GitLab, Theme::plain(), now());
        let rows: Vec<String> = page.lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        assert!(rows.contains(&"A Mail can start 1 of 2 parts done".to_owned()), "{page}");
        assert!(rows.contains(&"B Send blocked Who pays".to_owned()), "{page}");
    }

    /// The bulk export plan, mine, and an MR that says, in prose, that it does its step C.
    fn guessed() -> Vec<Track> {
        let path = "docs/plans/bulk-export-plan.md";
        let bar = QueueMr {
            title: "feat: show how far it is".into(),
            description: format!("Part of {path}. Follows step A, does step C."),
            ..mr(83, "lea", "how-far", "main")
        };
        let plan = track::Plan::parse(path, include_str!("../track/fixtures/bulk-export-plan.md")).unwrap().of_mine();
        let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
        fixture::tracks(&Sections { open: vec![bar], ..Sections::default() }, Some(&plans), &Memory::default())
    }

    #[test]
    fn an_mr_that_may_do_a_step_prints_under_to_check_with_why() {
        let page = text(&guessed(), &AgentCounts::default(), Some(&"acme/widgets".into()), GitLab, Theme::plain(), now());
        let row = page.lines().find(|line| line.contains("!83?")).unwrap();
        assert_eq!(
            row.split_whitespace().collect::<Vec<_>>().join(" "),
            "!83? may do C: its description says \"does step C.\" Bulk export"
        );
    }

    #[test]
    fn an_mr_jev_is_sure_of_prints_on_the_row_of_its_step_too() {
        let mut tracks = guessed();
        tracks[0].guesses[0].joined = true;
        let page = text(&tracks, &AgentCounts::default(), Some(&"acme/widgets".into()), GitLab, Theme::plain(), now());
        assert!(page.lines().any(|line| line.contains("Progress bar") && line.contains("!83? may do it")), "{page}");
    }

    #[test]
    fn a_blocked_step_an_mr_joined_says_what_blocks_it_too() {
        let mut tracks = guessed();
        let blocked = tracks[0].steps.iter().find(|step| step.stage == Stage::Blocked).unwrap().id.clone();
        (tracks[0].guesses[0].step, tracks[0].guesses[0].joined) = (blocked, true);
        let page = text(&tracks, &AgentCounts::default(), Some(&"acme/widgets".into()), GitLab, Theme::plain(), now());
        assert!(page.contains("!83? may do it · the quota request"), "{page}");
    }

    #[test]
    fn json_lists_a_guess_apart_from_the_mrs_of_the_steps() {
        let tracks = guessed();
        let track = &serde_json::to_value(page(&tracks, &AgentCounts::default())).unwrap()["tracks"][0];
        let guess = &track["guesses"][0];
        assert_eq!((&guess["number"], &guess["step"], &guess["said"]), (&83.into(), &"C".into(), &"does step C.".into()));
        let c = track["steps"].as_array().unwrap().iter().find(|step| step["id"] == "C").unwrap();
        assert_eq!(c["mrs"], serde_json::json!([]));
    }

    #[test]
    fn json_gives_the_brief_of_a_step_that_can_start_and_what_the_plan_says_of_each() {
        let tracks = planned();
        let page = serde_json::to_value(page(&tracks, &AgentCounts::default())).unwrap();
        let start = &page["can_start"][0];
        assert_eq!((&start["track"], &start["step"]), (&"acme/widgets:docs/plans/bulk-export-plan.md".into(), &"p1".into()));
        assert!(start["brief"].as_str().unwrap().ends_with("Plan: docs/plans/bulk-export-plan.md#p1"));
        let track = &page["tracks"][0];
        assert_eq!(track["plan"]["path"], "docs/plans/bulk-export-plan.md");
        let goal = "Anyone can export a report of any size, with no timeout.";
        assert_eq!(track["about"], serde_json::json!({"text": goal, "by": "plan"}));
        let a = track["steps"].as_array().unwrap().iter().find(|step| step["id"] == "A").unwrap();
        assert_eq!((&a["drift"], &a["notes"]["is_ticked"]), (&"ticked_with_open_mr".into(), &true.into()));
        assert_eq!((&a["mrs"][0]["number"], &a["mrs"][0]["matched_by"]), (&81.into(), &"description".into()));
    }

    #[tokio::test]
    async fn the_overview_revu_kept_shows_with_its_mark() {
        let dir = tempfile::tempdir().unwrap();
        let server = gitlab_listing(&[(1, "a", "main"), (2, "b", "a")], &[]).await;
        let ctx = widgets_in(dir.path(), &server);
        let read = async |ctx: &Ctx| read_tracks(ctx, false).await.into_iter().next().unwrap();
        let before = read(&ctx).await;
        track_store::save_overview(&ctx.cache, &[], &before.id, &fixture::overview_of(&before, "Exports a report.")).unwrap();
        let track = read(&ctx).await;
        assert_eq!(about_line(&track, Theme::plain(), now()), "  ✦ Exports a report.\n");
        let json = serde_json::to_value(page(std::slice::from_ref(&track), &AgentCounts::default())).unwrap()["tracks"][0].clone();
        assert_eq!(json["about"], serde_json::json!({"text": "Exports a report.", "by": "ai"}));
        assert_eq!((&json["overview"], &json["steps"][0]["overview"]), (&"Exports a report.".into(), &"about !1".into()));
        let mut off = ctx;
        off.config.tracks.ai = "off".into();
        assert_eq!(read(&off).await.overview, None);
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
        let tracks = fixture::tracks(&sections, None, &memory);
        let steps = serde_json::to_value(page(&tracks, &AgentCounts::default())).unwrap()["tracks"][0]["steps"].clone();
        assert_eq!((&steps[0]["stage"], &steps[0]["mrs"][0]["state"]), (&"merged".into(), &"merged".into()));
        assert_eq!(steps[1]["mrs"][0]["state"], "opened");
        assert!(text(&tracks, &AgentCounts::default(), None, GitLab, Theme::plain(), now()).contains("1 of 2 merged"));
    }

    /// An MR of nina: its number, its branch and its target.
    type Row = (u64, &'static str, &'static str);

    /// GitLab answers `queue` as acme/widgets' open MRs and that `merged` are merged; with none, it refuses to say where the
    /// others stand.
    async fn gitlab_listing(queue: &[Row], merged: &[Row]) -> MockServer {
        let server = MockServer::start().await;
        let mut answer: serde_json::Value = serde_json::from_str(include_str!("../forge/gitlab/fixtures/queue_scoped.json")).unwrap();
        let row = answer["data"]["currentUser"]["authored"]["nodes"][0].clone();
        let node = |(number, source, target): &Row| {
            let mut node = row.clone();
            (node["iid"], node["sourceBranch"], node["targetBranch"]) = (number.to_string().into(), (*source).into(), (*target).into());
            node
        };
        for list in ["reviewRequested", "assigned"] {
            answer["data"]["currentUser"][list]["nodes"] = serde_json::json!([]);
        }
        answer["data"]["currentUser"]["authored"]["nodes"] = queue.iter().map(node).collect();
        answer["data"]["project"]["mergeRequests"]["nodes"] = serde_json::json!([]);
        let merged_node = |row: &Row| {
            let mut node = node(row);
            node["state"] = "merged".into();
            node
        };
        let numbered: Vec<serde_json::Value> = merged.iter().map(merged_node).collect();
        let numbered = match merged {
            [] => ResponseTemplate::new(403),
            _ => ResponseTemplate::new(200).set_body_json(serde_json::json!({"data": {"project": {"mergeRequests": {"nodes": numbered}}}})),
        };
        Mock::given(body_string_contains("query Numbered")).respond_with(numbered).with_priority(1).mount(&server).await;
        Mock::given(any()).respond_with(ResponseTemplate::new(200).set_body_json(answer)).mount(&server).await;
        server
    }

    async fn read_tracks(ctx: &Ctx, cached: bool) -> Vec<Track> {
        let queues = read_queues(ctx, &ListArgs { cached }).await.unwrap();
        tracks_of(ctx, queues, None, vec![], now().date_naive()).await.0
    }

    /// `revu` in acme/widgets, with the cache in `dir`.
    fn widgets_in(dir: &std::path::Path, server: &MockServer) -> Ctx {
        let project = Some("acme/widgets".into());
        Ctx { cache: crate::cache::Cache::in_dir(dir), project, ..ctx(gitlab_on(server), HostOrigin::Named) }
    }

    #[tokio::test]
    async fn the_queue_of_every_project_reads_no_plan() {
        let (dir, repo) = (tempfile::tempdir().unwrap(), Repo::new());
        repo.write("README.md", "acme");
        pushed(&repo);
        let checkout = Checkout { root: repo.path(), project: "acme/widgets".into() };
        let of_one = widgets_in(dir.path(), &MockServer::start().await);
        assert!(plans_of(&of_one, Some(&checkout), now()).await.is_some());
        assert!(plans_of(&Ctx { project: None, ..of_one }, Some(&checkout), now()).await.is_none());
    }

    #[tokio::test]
    async fn a_stack_whose_middle_merged_since_another_command_read_the_queue_keeps_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let args = ListArgs { cached: false };
        let ids = async |ctx: &Ctx| -> Vec<String> {
            let tracks = read_tracks(ctx, false).await;
            tracks.iter().map(|track| format!("{} {}", track.id, track.progress())).collect()
        };
        let stack = [(1, "a", "main"), (2, "b", "a"), (3, "c", "b"), (4, "d", "c")];
        let whole = gitlab_listing(&stack, &[]).await;
        assert_eq!(ids(&widgets_in(dir.path(), &whole)).await, ["acme/widgets!1 4 steps"]);
        let server = gitlab_listing(&[stack[0], stack[2], stack[3]], &stack[1..2]).await;
        let ctx = widgets_in(dir.path(), &server);
        list::read_queue(&ctx, vec![], &args).await.unwrap();
        for run in ["first", "second"] {
            let ids = ids(&ctx).await;
            assert_eq!(ids.len(), 1, "the {run} run");
            assert!(ids[0].starts_with("acme/widgets!1 "), "the {run} run: {ids:?}");
        }
    }

    #[tokio::test]
    async fn a_track_stays_whole_while_the_forge_does_not_say_where_an_mr_that_left_stands() {
        let dir = tempfile::tempdir().unwrap();
        let steps = async |queue: &[Row], cached: bool| -> Vec<Vec<String>> {
            let server = gitlab_listing(queue, &[]).await;
            let ctx = widgets_in(dir.path(), &server);
            let tracks = read_tracks(&ctx, cached).await;
            tracks.iter().map(|track| track.steps.iter().map(|step| step.id.to_string()).collect()).collect()
        };
        let both = [(1, "low", "main"), (2, "high", "low")];
        assert_eq!(steps(&both, false).await, [["!1", "!2"]]);
        for run in ["first", "second"] {
            assert_eq!(steps(&both[1..], false).await, [["!1", "!2"]], "the {run} run after !1 left");
        }
        assert_eq!(steps(&[], true).await, [["!1", "!2"]], "from the cache");
    }

    #[test]
    fn a_queue_with_no_stack_says_what_makes_a_track() {
        assert_eq!(
            text(&[], &AgentCounts::default(), None, GitLab, Theme::plain(), now()),
            "no track: a plan with steps, or two MRs stacked on each other, make one\n"
        );
    }

    #[test]
    fn json_names_what_waits_on_me_by_the_ids_of_its_track_and_step() {
        let tracks = tracks();
        let page = serde_json::to_value(page(&tracks, &AgentCounts::default())).unwrap();
        let first = serde_json::json!({
            "track": "acme/widgets!61", "step": "!61", "who": "me", "act": "merge", "why": "it can merge",
            "mr": {"project": "acme/widgets", "number": 61}, "since": "2026-09-01T00:00:00Z", "frees": ["!62"],
        });
        assert_eq!(page["waits_on_you"][0], first);
    }

    #[test]
    fn json_gives_each_step_its_place_and_who_moves_it() {
        let tracks = tracks();
        let step = serde_json::to_value(page(&tracks, &AgentCounts::default())).unwrap()["tracks"][0]["steps"][1].clone();
        let of = |key: &str| step[key].clone();
        assert_eq!((of("id"), of("role"), of("stage")), ("!62".into(), "main".into(), "draft".into()));
        assert_eq!((of("needs"), of("frees")), (serde_json::json!(["!61"]), serde_json::json!([])));
        assert_eq!((step["turn"]["who"].clone(), step["turn"]["act"].clone()), ("me".into(), "mark_ready".into()));
        assert_eq!(step["mrs"][0]["number"], 62);
    }
}

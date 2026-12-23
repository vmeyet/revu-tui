use crate::cache::keys;
use crate::cli::ListArgs;
use crate::ctx::{Ctx, Home};
use crate::forge::{Fetched, Hosts, Identities, ProjectPath, Queue, QueueMr, Sections, SizeAt};
use crate::log::OrWarn as _;
use crate::ready;
use crate::render::{self, Cell, Style, Theme, cell, right};
use crate::sizes::{Counter, Missed};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use futures_util::StreamExt as _;
use std::time::Duration;

const TITLE_W: usize = 64;
/// How long the list waits on the sizes its cache does not hold.
const SIZE_PATIENCE: Duration = Duration::from_secs(4);

/// The queue as `revu list` and `revu tracks` read it, before the sizes the cache does not hold are counted.
pub(super) struct Listed {
    pub(super) sections: Sections,
    /// Who each host said I am.
    pub(super) me: Identities,
    /// The other hosts that were asked.
    others: Vec<Home>,
}

impl Listed {
    pub(super) fn hosts(&self, ctx: &Ctx) -> Hosts {
        ctx.hosts(&self.others)
    }
}

/// Prints the queue, scoped to the checkout's project unless `--all`.
pub async fn run(ctx: &Ctx, args: ListArgs) -> Result<()> {
    let listed = read(ctx, &args).await?;
    let hosts = listed.hosts(ctx);
    let counter = Counter { forge: &ctx.forge, cache: &ctx.cache, others: &listed.others };
    let sections = if args.cached { listed.sections } else { with_counted_sizes(counter, listed.sections).await };
    if ctx.json {
        return crate::ctx::emit(&sections);
    }
    print!("{}", text(&hosts, &sections, ctx.project.as_ref(), Theme::detect(), Utc::now()));
    Ok(())
}

/// Reads the queue of the checkout's project, or of every project.
/// Outside a checkout (or with `--all`) the other hosts I am logged in to join the list; one that
/// fails to answer is named on stderr and left out, never the whole list; so are the project's open
/// MRs when they do not load.
pub(super) async fn read(ctx: &Ctx, args: &ListArgs) -> Result<Listed> {
    let queue = if args.cached { cached(ctx)? } else { fetched(ctx).await? };
    let (labels, rules, now) = (&ctx.config.queue.watch_labels, &ctx.config.queue.rules, Utc::now());
    let others = if ctx.project.is_none() { ctx.others() } else { vec![] };
    let other_queues = other_queues(&others, args.cached).await;
    let mut parts = vec![queue.sections_with(labels, rules, now)];
    parts.extend(other_queues.iter().map(|q| q.sections_with(labels, rules, now)));
    let sections = Sections::merge(parts);
    let queues: Vec<&Queue> = std::iter::once(&queue).chain(&other_queues).collect();
    let me = Identities::answered(&queue, &other_queues);
    let sections = match ready(ctx, &others, &queues, args.cached).await {
        Some(source) => source.apply(sections, ctx.forge.host(), &others, ctx.project.as_ref(), &me, rules),
        None => sections,
    };
    let counter = Counter { forge: &ctx.forge, cache: &ctx.cache, others: &others };
    let sections = crate::sizes::with_cached(sections, |key| counter.cache_of(key));
    Ok(Listed { sections, me, others })
}

/// The ready command's answer: fresh, else (on `--cached`, or when it fails, said on stderr)
/// the last one kept for this scope.
async fn ready(ctx: &Ctx, others: &[Home], queues: &[&Queue], cached: bool) -> Option<ready::Source> {
    let command = ctx.config.queue.ready.command.as_ref()?;
    let key = keys::ready(ctx.project.as_ref());
    let kept = || ctx.cache.read::<ready::Source>(&key);
    if cached {
        return kept();
    }
    match ready::output(command).await {
        Ok(output) => {
            let source = ready::resolve(output, &ctx.forge, others, ctx.project.as_ref(), queues).await;
            ctx.cache.write(&key, &source).or_warn("caching the ready command's answer");
            Some(source)
        }
        Err(e) => {
            eprintln!("! {e:#}");
            kept()
        }
    }
}

/// The sizes the rows still wait on, counted for `SIZE_PATIENCE` at most; each that lands is cached too.
async fn with_counted_sizes(counter: Counter<'_>, sections: Sections) -> Sections {
    let asks = counter.count(sections.awaiting_sizes()).take_until(tokio::time::sleep(SIZE_PATIENCE));
    let sizes: Vec<SizeAt> = asks
        .flat_map(|ask| {
            let answered = ask.answered();
            answered.missed.iter().for_each(Missed::warn);
            futures_util::stream::iter(answered.sizes)
        })
        .collect()
        .await;
    sections.with_sizes(&sizes)
}

async fn other_queues(others: &[Home], cached: bool) -> Vec<Queue> {
    if cached {
        return others.iter().filter_map(Home::cached).collect();
    }
    let answers = futures_util::future::join_all(others.iter().map(Home::queue)).await;
    others.iter().zip(answers).filter_map(|(home, answer)| answer.inspect_err(|e| eprintln!("! {}: {e}", home.host)).ok()).collect()
}

fn cached(ctx: &Ctx) -> Result<Queue> {
    let key = keys::queue(ctx.project.as_ref());
    ctx.cache.read_entry::<Queue>(&key).map(|e| e.value).context("nothing cached yet: run `revu list` without --cached")
}

async fn fetched(ctx: &Ctx) -> Result<Queue> {
    let Fetched { queue, missing } = ctx.forge.queue(ctx.project.as_ref()).await?;
    if let Some(missing) = missing {
        eprintln!("! {missing}");
    }
    ctx.cache.write_entry(&keys::queue(ctx.project.as_ref()), &queue)?;
    Ok(queue)
}

/// The project a list is scoped to, on a first line so a short one never reads as "nothing else is open".
pub(super) fn scope_line(project: Option<&ProjectPath>, theme: Theme) -> String {
    project.map(|p| format!("{}\n\n", theme.paint(&format!("{p} · --all for every project"), Style::Dim))).unwrap_or_default()
}

/// `project` is the scope of the list.
pub(crate) fn text(hosts: &Hosts, sections: &Sections, project: Option<&ProjectPath>, theme: Theme, now: DateTime<Utc>) -> String {
    let scope = scope_line(project, theme);
    let groups = [
        ("TO REVIEW", &sections.to_review),
        ("MINE", &sections.mine),
        ("READY", &sections.ready),
        ("WATCHING", &sections.watching),
        ("OPEN", &sections.open),
        ("DRAFTS", &sections.drafts),
        ("DONE", &sections.done),
        ("OTHER", &sections.other),
    ];
    let mixed = sections.mixes_hosts();
    let filled: Vec<_> = groups.iter().filter(|(_, mrs)| !mrs.is_empty()).collect();
    if filled.is_empty() {
        return format!("{scope}{}\n", theme.paint("nothing open", Style::Dim));
    }
    let blocks: String = filled
        .iter()
        .map(|(name, mrs)| {
            let header = format!("{} {}\n", theme.paint(name, Style::Bold), theme.paint(&mrs.len().to_string(), Style::Dim));
            let rows: Vec<Vec<Cell>> = mrs.iter().map(|mr| row(hosts, mr, mixed, now)).collect();
            format!("{header}{}\n", theme.table(&rows))
        })
        .collect();
    format!("{scope}{blocks}")
}

fn row(hosts: &Hosts, mr: &QueueMr, mixed: bool, now: DateTime<Utc>) -> Vec<Cell> {
    let key = mr.key();
    let tag = hosts.tag(&key).filter(|_| mixed);
    let project = tag.map_or_else(|| mr.project.to_string(), |tag| format!("{tag}:{}", mr.project));
    let title = if mr.draft { format!("Draft: {}", mr.title) } else { mr.title.clone() };
    vec![
        cell(format!("  {}", hosts.reference(&key)), Style::Accent),
        cell(render::truncate(&title, TITLE_W), Style::Plain),
        cell(&mr.author, Style::Plain),
        right(render::age(mr.updated_at, now), Style::Dim),
        render::pipeline(mr.pipeline),
        right(mr.size.map(|s| format!("+{}", s.additions)).unwrap_or_default(), Style::Ok),
        right(mr.size.map(|s| format!("−{}", s.deletions)).unwrap_or_default(), Style::Bad),
        cell(badges(mr), Style::Warn),
        cell(project, Style::Dim),
        cell(mr.reason.as_ref().map(ToString::to_string).unwrap_or_default(), Style::Dim),
    ]
}

fn badges(mr: &QueueMr) -> String {
    let mut out = Vec::new();
    if mr.conflicts {
        out.push("conflicts".to_owned());
    }
    if mr.unresolved > 0 {
        out.push(format!("{} open", mr.unresolved));
    }
    if mr.approved {
        out.push("approved".to_owned());
    }
    out.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::gitlab::fixture;
    use chrono::TimeZone;

    fn sections() -> Sections {
        fixture::queue(include_str!("../forge/gitlab/fixtures/queue.json")).sections(&[])
    }

    #[test]
    fn sections_print_as_headed_aligned_blocks() {
        let now = Utc.with_ymd_and_hms(2026, 9, 22, 12, 0, 0).unwrap();
        let out = text(&Hosts::one("gitlab.com", crate::forge::Kind::GitLab), &sections(), None, Theme::plain(), now);
        assert!(out.starts_with("TO REVIEW 1\n  !42  "), "{out}");
        assert!(out.contains("\nMINE 1\n") && out.contains("\nWATCHING 1\n") && out.contains("\nDONE 1\n"), "{out}");
        assert!(out.contains("+412") && out.contains("−38") && out.contains("acme/widgets"), "{out}");
    }

    #[test]
    fn an_empty_queue_says_so() {
        assert_eq!(
            text(&Hosts::one("gitlab.com", crate::forge::Kind::GitLab), &Sections::default(), None, Theme::plain(), Utc::now()),
            "nothing open\n"
        );
    }

    #[test]
    fn a_scoped_list_names_its_project_and_shows_the_open_section() {
        let sections = fixture::queue_in(include_str!("../forge/gitlab/fixtures/queue_scoped.json"), "acme/widgets").sections(&[]);
        let out = text(
            &Hosts::one("gitlab.com", crate::forge::Kind::GitLab),
            &sections,
            Some(&"acme/widgets".into()),
            Theme::plain(),
            Utc::now(),
        );
        assert!(out.starts_with("acme/widgets · --all for every project\n\nTO REVIEW 1\n"), "{out}");
        let open = out.find("\nOPEN 1\n").expect("an OPEN section");
        let drafts = out.find("\nDRAFTS 1\n").expect("a DRAFTS section");
        assert!(out.find("\nMINE 1\n").unwrap() < open && open < drafts && drafts < out.find("\nDONE 1\n").unwrap(), "{out}");
    }
}

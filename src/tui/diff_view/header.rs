//! The review header: the MR's title link, its author, size, pipeline, approvals, progress and review app; or the
//! one commit whose diff shows in its place.
use crate::forge::{Approvals, Deployment, Kind, Mr, MrState, PipelineStatus, approvals_in_words};
use crate::people::{People, Person};
use crate::review::{Review, Side};
use crate::tui::app::{MrCoverage, OneCommit, Open, progress_bar};
use crate::tui::theme::Theme;
use crate::tui::thread_view::wrap;
use crate::tui::ui::{DEPLOYED, Link, short_age};
use chrono::{DateTime, Utc};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;
use vtui::text::truncate;

/// Cells of the viewed-files bar in the review header.
const PROGRESS_W: usize = 10;
/// Room for a review app's environment name in the header before it is cut.
const ENVIRONMENT_W: usize = 32;
/// What zen's one line keeps for the MR's title before it says the coverage.
const ZEN_TITLE_W: usize = 4;
const MIN_BRANCH_W: usize = 12;

/// The pipeline word ends the header's first row; it links to the run on the forge.
pub(super) fn pipeline_link(review: &Review, header: &[Line<'_>], area: Rect) -> Option<Link> {
    let url = review.mr.pipeline.as_ref()?.web_url.clone()?;
    let spans = &header.first()?.spans;
    let (last, before) = spans.split_last()?;
    let x = before.iter().map(Span::width).sum::<usize>();
    let x = area.x + u16::try_from(x).ok()?;
    (x + u16::try_from(last.width()).ok()? <= area.right()).then(|| Link { x, y: area.y, text: last.content.to_string(), url })
}

/// The `group/project!42` at the start of the pane title, one cell past the border and its space.
pub(super) fn title_link(review: &Review, kind: Kind, area: Rect) -> Link {
    Link { x: area.x + 2, y: area.y, text: mr_ref(review, kind), url: review.mr.web_url.clone() }
}

/// `group/project!42` on GitLab, `owner/repo#42` on GitHub.
pub(super) fn mr_ref(review: &Review, kind: Kind) -> String {
    format!("{}{}", review.mr.project, kind.reference(review.mr.number))
}

pub(super) fn header_lines<'a>(
    open: &Open,
    coverage: Option<&MrCoverage>,
    kind: Kind,
    people: People,
    theme: Theme,
    today: DateTime<Utc>,
    width: usize,
) -> Vec<Line<'a>> {
    let mr = &open.review.mr;
    let muted = Style::default().fg(theme.muted);
    let dot = || Span::styled(" · ", Style::default().fg(theme.faded));
    let (adds, dels) = line_totals(open);
    let age = short_age((today - mr.updated_at).to_std().unwrap_or_default());
    let status = mr.pipeline.as_ref().map(|p| p.status);
    let (glyph, colour) = status.map_or(("", theme.faded), |s| pipeline_glyph(s, theme));
    let badge = peek_badge(open.review.peek, theme);
    let finished =
        finished_word(mr.state).map(|word| vec![Span::styled(word, muted.add_modifier(Modifier::BOLD)), dot()]).unwrap_or_default();
    let branch_room = width.saturating_sub(40 + badge.iter().chain(&finished).map(Span::width).sum::<usize>());
    let branches = format!("{} → {}", mr.source_branch, mr.target_branch);
    let mut first = vec![Span::raw(" ")];
    first.extend(badge);
    first.extend(finished);
    first.push(Span::styled(people.name_of(Person::from(&mr.author), []), Style::default().fg(theme.user(&mr.author.username))));
    if branch_room >= MIN_BRANCH_W {
        first.push(dot());
        first.push(Span::styled(truncate(&branches, branch_room), muted));
    }
    first.extend([
        dot(),
        Span::styled(age, muted),
        dot(),
        Span::styled(format!("+{adds}"), Style::default().fg(theme.success)),
        Span::raw(" "),
        Span::styled(format!("−{dels}"), Style::default().fg(theme.danger)),
        dot(),
        Span::styled(format!("{} files", open.review.files.len()), muted),
        dot(),
        Span::styled(format!("{glyph} {}", status.map_or("", PipelineStatus::word)), Style::default().fg(colour)),
    ]);
    let first = Line::from(first);
    let approvals = &mr.approvals;
    let given = approvals.approved_by.len();
    let threads = open.review.threads.len();
    let unresolved = open.review.unresolved();
    let mut second = vec![Span::raw("  ")];
    if given > 0 || mr.approvals_left() > 0 {
        second.push(Span::styled(
            approvals_in_words(given, mr.approvals_left(), kind.left_precision()),
            Style::default().fg(if approvals.approved { theme.success } else { theme.muted }),
        ));
    }
    let names_at = second.len();
    if threads > 0 {
        if second.len() > 1 {
            second.push(dot());
        }
        second.push(Span::styled(format!("{threads} threads"), muted));
        if unresolved > 0 {
            second.push(Span::styled(format!(", {unresolved} unresolved"), Style::default().fg(theme.warn)));
        }
    }
    if mr.conflicts && !mr.state.is_finished() {
        second.push(dot());
        second.push(Span::styled("conflicts", Style::default().fg(theme.danger)));
    }
    if mr.auto_merge {
        if second.len() > 1 {
            second.push(dot());
        }
        second.push(Span::styled("auto-merge on", Style::default().fg(theme.success)));
    }
    let progress = viewed_spans(open, theme);
    if !progress.is_empty() {
        if second.len() > 1 {
            second.push(dot());
        }
        second.extend(progress);
    }
    if let Some(deployment) = open.deployments.as_deref().and_then(Deployment::to_try) {
        if second.len() > 1 {
            second.push(dot());
        }
        second.extend(deployment_spans(open, deployment, theme));
    }
    let coverage = coverage.map(|coverage| coverage_spans(coverage, theme)).unwrap_or_default();
    let taken: usize = second.iter().chain(&coverage).map(Span::width).sum::<usize>() + dot().width();
    let (beside, below) = if taken <= width { (coverage, vec![]) } else { (vec![], coverage) };
    if !beside.is_empty() {
        if second.len() > 1 {
            second.push(dot());
        }
        second.extend(beside);
    }
    let below = (!below.is_empty()).then(|| Line::from([vec![Span::raw("  ")], below].concat()));
    if second.len() == 1 {
        return [first].into_iter().chain(below).collect();
    }
    let names = approver_names(approvals, people).map_or_else(Vec::new, |names| vec![dot(), Span::styled(names, muted)]);
    if second.iter().chain(&names).map(Span::width).sum::<usize>() <= width {
        second.splice(names_at..names_at, names);
    }
    [first, Line::from(second)].into_iter().chain(below).collect()
}

/// The added lines no test ran, then the jobs that failed as those may have run them; nothing when no report names one.
fn coverage_spans<'a>(coverage: &MrCoverage, theme: Theme) -> Vec<Span<'a>> {
    let Some(count) = coverage.count() else { return vec![] };
    if coverage.not_covered() == 0 {
        return vec![Span::styled(count, Style::default().fg(theme.muted))];
    }
    let failed = coverage.failed_jobs().map(|jobs| format!(", {jobs}")).unwrap_or_default();
    vec![Span::styled(count, Style::default().fg(theme.danger)), Span::styled(failed, Style::default().fg(theme.warn))]
}

/// `merged` or `closed`; an open MR shows no word.
fn finished_word(state: MrState) -> Option<&'static str> {
    state.is_finished().then(|| state.word())
}

/// One commit's rows in place of the MR's, so no reader takes its diff for the MR's: the commit and its title, who
/// wrote it, its size and the way back, then its description, cut after `room` rows so the diff keeps its place;
/// with room for fewer than two rows, the description stays in the commit pane.
pub(super) fn commit_header(
    open: &Open,
    one: &OneCommit,
    theme: Theme,
    today: DateTime<Utc>,
    width: usize,
    room: usize,
) -> Vec<Line<'static>> {
    let commit = &one.commit;
    let (adds, dels) = line_totals(open);
    let age = short_age((today - commit.authored_at).to_std().unwrap_or_default());
    let name = format!(" commit {} · ", commit.sha.short());
    let badge = peek_badge(open.review.peek, theme);
    let title = truncate(&commit.message.title, width.saturating_sub(name.width() + badge.iter().map(Span::width).sum::<usize>()));
    let named =
        vec![Span::styled(name, Style::default().fg(theme.accent)), Span::styled(title, Style::default().add_modifier(Modifier::BOLD))];
    let size = format!("  {} · {age} · +{adds} −{dels} · {} files · esc goes back to the MR", commit.author, open.review.files.len());
    let by = Line::from(Span::styled(truncate(&size, width), Style::default().fg(theme.muted)));
    let indented = |row: Line<'static>| Line::from([vec![Span::raw("  ")], row.spans].concat());
    let described = commit.message.description.lines().flat_map(|line| wrap(Line::from(line.to_owned()), width.saturating_sub(2)));
    let room = if room < 2 { 0 } else { room };
    let described: Vec<Line<'static>> = described.map(indented).take(room + 1).collect();
    let cut = (room > 0 && described.len() > room).then(|| Line::from(Span::styled("  …", Style::default().fg(theme.faded))));
    let kept = if cut.is_some() { room - 1 } else { described.len().min(room) };
    [Line::from([badge, named].concat()), by].into_iter().chain(described.into_iter().take(kept)).chain(cut).collect()
}

/// Who approved, to read after the count: every name or none, so the row never loses what follows to a name.
fn approver_names(approvals: &Approvals, people: People) -> Option<String> {
    let approvers = || approvals.approved_by.iter().map(Person::from);
    let names: Vec<String> = approvers().map(|approver| format!("{} ✓", people.name_of(approver, approvers()))).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// Lines added and removed, in every file.
fn line_totals(open: &Open) -> (usize, usize) {
    open.review.files.iter().fold((0, 0), |(a, d), f| (a + f.additions, d + f.deletions))
}

/// How far the reading went, once a file was marked viewed.
fn viewed_spans<'a>(open: &Open, theme: Theme) -> Vec<Span<'a>> {
    let progress = open.review.progress();
    if progress.viewed == 0 {
        return vec![];
    }
    let (done, left) = progress_bar(progress.viewed, progress.files, PROGRESS_W);
    let folded = if progress.folded > 0 { format!(" · {} folded", progress.folded) } else { String::new() };
    vec![
        Span::styled(format!("viewed {}/{}{folded} ", progress.viewed, progress.files), Style::default().fg(theme.muted)),
        Span::styled(done, Style::default().fg(if progress.done() { theme.success } else { theme.accent })),
        Span::styled(left, Style::default().fg(theme.faded)),
    ]
}

/// A worktree's two rows: its branches and size, then the work it leaves out and how far the reading went.
pub(super) fn local_header<'a>(open: &Open, theme: Theme, today: DateTime<Utc>, width: usize) -> Vec<Line<'a>> {
    let mr = &open.review.mr;
    let muted = Style::default().fg(theme.muted);
    let dot = || Span::styled(" · ", Style::default().fg(theme.faded));
    let (adds, dels) = line_totals(open);
    let age = short_age((today - mr.updated_at).to_std().unwrap_or_default());
    let first = Line::from(vec![
        Span::raw(" "),
        Span::styled(truncate(&format!("{} → {}", mr.source_branch, mr.target_branch), width.saturating_sub(30)), muted),
        dot(),
        Span::styled(age, muted),
        dot(),
        Span::styled(format!("+{adds}"), Style::default().fg(theme.success)),
        Span::raw(" "),
        Span::styled(format!("−{dels}"), Style::default().fg(theme.danger)),
        dot(),
        Span::styled(format!("{} files", open.review.files.len()), muted),
    ]);
    let hidden = worktree_warning(open).map(|text| Span::styled(text, Style::default().fg(theme.warn)));
    let progress = viewed_spans(open, theme);
    let between = (hidden.is_some() && !progress.is_empty()).then(dot);
    let second: Vec<Span<'a>> = hidden.into_iter().chain(between).chain(progress).collect();
    if second.is_empty() {
        return vec![first];
    }
    vec![first, Line::from([vec![Span::raw("  ")], second].concat())]
}

/// Zen's one line on a worktree: which, against what, its size and the work it leaves out.
pub(super) fn local_zen_header<'a>(open: &Open, theme: Theme, width: usize) -> Line<'a> {
    let mr = &open.review.mr;
    let (adds, dels) = line_totals(open);
    let hidden = worktree_warning(open).map(|text| format!(" · {text}"));
    let hidden_w = hidden.as_ref().map_or(0, |text| text.width());
    let text = format!("{} · {} → {} · +{adds} −{dels}", mr.title, mr.source_branch, mr.target_branch);
    let shown = Span::styled(truncate(&text, width.saturating_sub(hidden_w)), Style::default().fg(theme.faded));
    Line::from([vec![shown], hidden.map(|text| Span::styled(text, Style::default().fg(theme.warn))).into_iter().collect()].concat())
}

/// What the reader must not miss on a worktree: a failing look, and uncommitted work left out.
fn worktree_warning(open: &Open) -> Option<String> {
    let failed = open.look_failed.as_ref().map(|reason| format!("✗ not refreshed: {reason}"));
    let uncommitted = open.review.mr.uncommitted;
    let hidden = (uncommitted > 0).then(|| format!("● {uncommitted} uncommitted, not shown · I shows"));
    let both: Vec<String> = failed.into_iter().chain(hidden).collect();
    (!both.is_empty()).then(|| both.join(" · "))
}

/// What a worktree's empty diff says: why there can be none, or where the work is; commits past the base that change
/// no file are still commits.
pub(super) fn nothing_ahead(mr: &Mr) -> String {
    let ahead = if mr.refs.base == mr.refs.head { "no commits ahead" } else { "no changes ahead" };
    match (&mr.no_diff, mr.uncommitted) {
        (Some(reason), _) => format!("no diff: {reason}"),
        (None, 0) => ahead.to_owned(),
        (None, hidden) => format!("{ahead} · {hidden} uncommitted · I shows them"),
    }
}

/// The review app to try, `+n` for the others the pipeline pane lists, and a word when it runs an older push.
fn deployment_spans<'a>(open: &Open, deployment: &Deployment, theme: Theme) -> Vec<Span<'a>> {
    let behind = !deployment.current;
    let colour = if behind { theme.muted } else { theme.link };
    let mut spans =
        vec![Span::styled(format!("{DEPLOYED}{}", truncate(&deployment.environment, ENVIRONMENT_W)), Style::default().fg(colour))];
    let others = open.deployments.as_ref().map_or(0, |all| all.len().saturating_sub(1));
    if others > 0 {
        spans.push(Span::styled(format!(" +{others}"), Style::default().fg(theme.muted)));
    }
    if behind {
        spans.push(Span::styled(" · older push", Style::default().fg(theme.faded)));
    }
    spans
}

/// The review app on the header's second row links to where it runs.
pub(super) fn deployment_link(open: &Open, header: &[Line<'_>], area: Rect) -> Option<Link> {
    let url = Deployment::to_try(open.deployments.as_deref()?)?.url.clone();
    let spans = &header.get(1)?.spans;
    let at = spans.iter().position(|s| s.content.starts_with(DEPLOYED))?;
    let x = area.x + u16::try_from(spans[..at].iter().map(Span::width).sum::<usize>()).ok()?;
    let text = spans[at].content.to_string();
    (x + u16::try_from(text.width()).ok()? <= area.right()).then(|| Link { x, y: area.y + 1, text, url })
}

/// Zen's one line on top: which MR, whose, its size, its pipeline, its unresolved threads and its
/// lines not covered, all quiet.
pub(super) fn zen_header<'a>(
    open: &Open,
    coverage: Option<&MrCoverage>,
    reference: &str,
    people: People,
    theme: Theme,
    width: usize,
) -> Line<'a> {
    let mr = &open.review.mr;
    let (adds, dels) = line_totals(open);
    let pipeline = mr.pipeline.as_ref().map(|p| format!(" {}", pipeline_glyph(p.status, theme).0)).unwrap_or_default();
    let unresolved = open.review.unresolved();
    let threads = if unresolved > 0 { format!(" · ◆{unresolved}") } else { String::new() };
    let author = people.name_of(Person::from(&mr.author), []);
    let finished = finished_word(mr.state).map(|word| format!(" · {word}")).unwrap_or_default();
    let tail = format!("{finished} · {author} · +{adds} −{dels}{pipeline}{threads}");
    let head = format!("{reference} ");
    let badge = peek_badge(open.review.peek, theme);
    let room = width.saturating_sub(badge.iter().map(Span::width).sum::<usize>() + head.width() + tail.width());
    let not_covered = coverage.map(|coverage| zen_coverage(coverage, room.saturating_sub(ZEN_TITLE_W))).unwrap_or_default();
    let title = truncate(&mr.title, room - not_covered.width());
    Line::from([badge, vec![Span::styled(format!("{head}{title}{tail}{not_covered}"), Style::default().fg(theme.faded))]].concat())
}

/// The added lines no test ran, with the jobs that failed when `room` allows; nothing when there is none.
fn zen_coverage(coverage: &MrCoverage, room: usize) -> String {
    let count = (coverage.not_covered() > 0).then(|| format!(" · {} not covered", coverage.not_covered()));
    let failed = count.as_ref().zip(coverage.failed_jobs()).map(|(count, jobs)| format!("{count}, {jobs}"));
    [failed, count].into_iter().flatten().find(|text| text.width() <= room).unwrap_or_default()
}

/// The side a peek reads, loud at the head of the header, then a gap; nothing while the diff shows.
fn peek_badge<'a>(peek: Option<Side>, theme: Theme) -> Vec<Span<'a>> {
    let Some(side) = peek else { return vec![] };
    let (word, ground) = match side {
        Side::Old => (" BEFORE ", theme.danger),
        Side::New => (" AFTER ", theme.success),
    };
    vec![Span::styled(word, Style::default().fg(theme.base).bg(ground).add_modifier(Modifier::BOLD)), Span::raw(" ")]
}

pub(in crate::tui) fn pipeline_glyph(status: PipelineStatus, theme: Theme) -> (&'static str, Color) {
    match status {
        PipelineStatus::Success => ("✓", theme.success),
        PipelineStatus::Failed => ("✗", theme.danger),
        running if running.is_running() => ("⠋", theme.muted),
        _ => ("○", theme.muted),
    }
}

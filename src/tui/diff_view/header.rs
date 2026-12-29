//! The review header: the MR's title link, its author, size, pipeline, approvals, open threads and what no test ran;
//! or the one commit whose diff shows in its place.
use crate::forge::{Approvals, Kind, Mr, MrState, PipelineStatus, approvals_in_words};
use crate::people::{People, Person};
use crate::review::{Review, Side};
use crate::tui::app::{CoverageRead, OneCommit, Open};
use crate::tui::theme::Theme;
use crate::tui::thread_view::wrap;
use crate::tui::ui::{Link, short_age};
use chrono::{DateTime, Utc};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;
use vtui::text::truncate;

/// What zen's one line keeps for the MR's title before it says the coverage.
const ZEN_TITLE_W: usize = 4;
const MIN_BRANCH_W: usize = 12;

/// The pipeline ends the header's first row; it links to the run on the forge.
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
    coverage: Option<&CoverageRead>,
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
    let (pipeline, colour) = mr.pipeline.as_ref().map_or((String::new(), theme.faded), |p| pipeline_words(p.status, theme));
    let badge = peek_badge(open.review.peek, theme);
    let finished =
        finished_word(mr.state).map(|word| vec![Span::styled(word, muted.add_modifier(Modifier::BOLD)), dot()]).unwrap_or_default();
    let usual_room = width.saturating_sub(40 + badge.iter().chain(&finished).map(Span::width).sum::<usize>());
    let author = Span::styled(people.name_of(Person::from(&mr.author), []), Style::default().fg(theme.user(&mr.author.username)));
    let before = [vec![Span::raw(" ")], badge, finished, vec![author]].concat();
    let after = vec![
        dot(),
        Span::styled(age, muted),
        dot(),
        Span::styled(format!("+{adds}"), Style::default().fg(theme.success)),
        Span::raw(" "),
        Span::styled(format!("−{dels}"), Style::default().fg(theme.danger)),
        dot(),
        Span::styled(format!("{} files", open.review.files.len()), muted),
        dot(),
        Span::styled(pipeline, Style::default().fg(colour)),
    ];
    let taken = before.iter().chain(&after).map(Span::width).sum::<usize>() + dot().width();
    // A long author or size takes from the branches, never from the pipeline that ends the row.
    let branch_room = usual_room.min(width.saturating_sub(taken));
    let branches = truncate(&format!("{} → {}", mr.source_branch, mr.target_branch), branch_room);
    let branches = if branch_room >= MIN_BRANCH_W { vec![dot(), Span::styled(branches, muted)] } else { vec![] };
    let first = [before, branches, after].concat();
    let facts = review_facts(&open.review, kind, theme);
    let coverage = coverage.map(|coverage| coverage_spans(coverage, theme)).unwrap_or_default();
    let together = [facts.as_slice(), std::slice::from_ref(&coverage)].concat();
    let has_room = joined_facts(&together, theme).width() <= width;
    let (beside, below) = if has_room { (together, vec![]) } else { (facts, coverage) };
    let named = approver_names(&mr.approvals, people).map(|names| {
        let (approvals, others) = beside.split_at(1);
        joined_facts(&[approvals, &[vec![Span::styled(names, muted)]], others].concat(), theme)
    });
    let second = named.filter(|named| named.width() <= width).unwrap_or_else(|| joined_facts(&beside, theme));
    [Line::from(first), second, joined_facts(&[below], theme)].into_iter().filter(|row| row.width() > 0).collect()
}

/// What stands between the MR and its merge, the approvals first: each fact only while there is something to say.
fn review_facts<'a>(review: &Review, kind: Kind, theme: Theme) -> Vec<Vec<Span<'a>>> {
    let mr = &review.mr;
    let given = mr.approvals.approved_by.len();
    let unresolved = review.unresolved();
    let approvals_colour = if mr.approvals.approved { theme.success } else { theme.muted };
    let facts = [
        (given > 0 || mr.approvals_left() > 0)
            .then(|| (approvals_in_words(given, mr.approvals_left(), kind.left_precision()), approvals_colour)),
        (unresolved > 0).then(|| (format!("{unresolved} unresolved"), theme.warn)),
        (mr.conflicts && !mr.state.is_finished()).then(|| ("conflicts".to_owned(), theme.danger)),
        mr.auto_merge.then(|| ("auto-merge on".to_owned(), theme.success)),
    ];
    facts.into_iter().flatten().map(|(words, colour)| vec![Span::styled(words, Style::default().fg(colour))]).collect()
}

/// `  1 of 2 approvals · 1 unresolved`, the empty facts left out; an empty line with none.
fn joined_facts<'a>(facts: &[Vec<Span<'a>>], theme: Theme) -> Line<'a> {
    let shown = facts.iter().filter(|fact| !fact.is_empty()).enumerate();
    let spans = shown.flat_map(|(at, fact)| {
        let before = if at == 0 { Span::raw("  ") } else { Span::styled(" · ", Style::default().fg(theme.faded)) };
        std::iter::once(before).chain(fact.iter().cloned())
    });
    Line::from(spans.collect::<Vec<_>>())
}

/// The added lines no test ran, then what makes the reports less than the whole truth; nothing when all is well.
fn coverage_spans<'a>(coverage: &CoverageRead, theme: Theme) -> Vec<Span<'a>> {
    let missed = coverage.missed().map(|count| (format!("{count} added lines not covered"), theme.danger));
    let doubt = coverage.doubt().map(|doubt| (doubt, theme.warn));
    let parts = missed.into_iter().chain(doubt).enumerate();
    parts
        .map(|(at, (words, colour))| Span::styled(if at == 0 { words } else { format!(", {words}") }, Style::default().fg(colour)))
        .collect()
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

/// A worktree's rows: its branches and size, then the work it leaves out.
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
    let second = hidden.map(|warning| Line::from(vec![Span::raw("  "), warning]));
    std::iter::once(first).chain(second).collect()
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

/// Zen's one line on top: which MR, whose, its size, its pipeline, its unresolved threads and its
/// lines not covered, all quiet.
pub(super) fn zen_header<'a>(
    open: &Open,
    coverage: Option<&CoverageRead>,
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

/// The added lines no test ran, with what puts them in doubt when `room` allows; nothing when all is well.
fn zen_coverage(coverage: &CoverageRead, room: usize) -> String {
    let missed = coverage.missed().map(|count| format!(" · {} not covered", count.not_covered));
    let doubt = coverage.doubt();
    let whole = match (&missed, &doubt) {
        (Some(missed), Some(doubt)) => Some(format!("{missed}, {doubt}")),
        (None, Some(doubt)) => Some(format!(" · {doubt}")),
        (_, None) => None,
    };
    [whole, missed].into_iter().flatten().find(|text| text.width() <= room).unwrap_or_default()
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

/// A run that passed is its mark alone; any other state says its word.
fn pipeline_words(status: PipelineStatus, theme: Theme) -> (String, Color) {
    let (glyph, colour) = pipeline_glyph(status, theme);
    let words = if status == PipelineStatus::Success { glyph.to_owned() } else { format!("{glyph} {}", status.word()) };
    (words, colour)
}

pub(in crate::tui) fn pipeline_glyph(status: PipelineStatus, theme: Theme) -> (&'static str, Color) {
    match status {
        PipelineStatus::Success => ("✓", theme.success),
        PipelineStatus::Failed => ("✗", theme.danger),
        running if running.is_running() => ("⠋", theme.muted),
        _ => ("○", theme.muted),
    }
}

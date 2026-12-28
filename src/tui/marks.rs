//! The marks a queue row and a track carry, in one table: what each looks like and what it means.
//! The rows draw from it, and the `?` help and `docs/reference/marks.md` explain it, so a new mark shows in all of them.
use super::app::{AgentMark, App, Badge, Mark, QueueRow, StepMark};
use super::theme::Theme;
use crate::agent::SessionState;
use crate::forge::{LineCoverage, QueueMr};
use crate::track::AI_MARK;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

/// One mark: its glyph, how a row paints it, and what it means in a few plain words.
#[derive(Clone, Copy)]
pub(crate) struct Glyph {
    pub(crate) symbol: &'static str,
    colour: fn(&Theme) -> Color,
    bold: bool,
    animation: Animation,
    pub(crate) means: &'static str,
}

/// How a mark moves on its row; the help draws them all still.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Animation {
    Still,
    /// Asks for attention: faded between two beats.
    Pulse,
    /// Work going on: the glyph turns.
    Spin,
}

impl Glyph {
    /// Its colour lit, and bold or not: a mark that is not bold says so, so it can paint over a bold cell.
    pub(crate) fn style(&self, theme: &Theme) -> Style {
        let style = Style::default().fg((self.colour)(theme));
        if self.bold { style.add_modifier(Modifier::BOLD) } else { style.remove_modifier(Modifier::BOLD) }
    }

    /// As a row draws it at this moment.
    pub(crate) fn span(&self, app: &App) -> Span<'static> {
        let motion = app.layout.motion();
        let style = self.style(&app.theme);
        match self.animation {
            Animation::Pulse if !motion.lit(app.elapsed()) => Span::styled(self.symbol, style.fg(app.theme.faded)),
            Animation::Spin => Span::styled(motion.running(app.elapsed()), style),
            Animation::Still | Animation::Pulse => Span::styled(self.symbol, style),
        }
    }
}

/// A place a row keeps for one mark at a time, in the order a row draws them left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Session,
    Jev,
    Mention,
    Approval,
    Badge,
    Uncommitted,
    /// The block of a step on All tracks, three columns wide or more.
    Step,
    /// Before a line on a track or a step.
    Ai,
    /// Between the number and the sign of a diff line.
    Coverage,
}

/// Every look of a step.
pub(crate) const STEP_MARKS: [StepMark; 6] =
    [StepMark::Merged, StepMark::Me, StepMark::Others, StepMark::CanStart, StepMark::Waits, StepMark::Blocked];

pub(crate) const SLOTS: [Slot; 9] =
    [Slot::Session, Slot::Jev, Slot::Mention, Slot::Approval, Slot::Badge, Slot::Uncommitted, Slot::Step, Slot::Ai, Slot::Coverage];

impl Slot {
    /// Every mark the slot can hold, most pressing first.
    pub(crate) fn glyphs(self) -> Vec<Glyph> {
        match self {
            Self::Session => {
                [AgentMark::Waiting, AgentMark::Reviewing, AgentMark::Working, AgentMark::Done, AgentMark::Stopped].map(session).to_vec()
            }
            Self::Jev => [Mark::WaitsOnMe, Mark::Urgent, Mark::Sprawling].map(jev).to_vec(),
            Self::Mention => vec![MENTION],
            Self::Approval => vec![MERGEABLE, APPROVED],
            Self::Badge => [Badge::Failed, Badge::Running, Badge::Activity, Badge::Draft].map(badge).to_vec(),
            Self::Uncommitted => vec![UNCOMMITTED],
            Self::Step => STEP_MARKS.map(step).to_vec(),
            Self::Ai => vec![AI],
            Self::Coverage => coverage_marks(false).to_vec(),
        }
    }

    /// Its heading on the reference page.
    #[cfg(test)]
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Session => "Agent session",
            Self::Jev => "Jev",
            Self::Mention => "Mention",
            Self::Approval => "Approval and merge",
            Self::Badge => "Badge",
            Self::Uncommitted => "Worktree",
            Self::Step => "Track step",
            Self::Ai => "Overview",
            Self::Coverage => "Coverage",
        }
    }

    /// When the queue keeps the slot, for the reference page.
    #[cfg(test)]
    pub(crate) fn shown_when(self) -> &'static str {
        match self {
            Self::Session => {
                "With `[agent] enabled = true` and Claude Code, once a session or a quick review has a state; on a track, after the name of a step."
            }
            Self::Jev => "When Jev is on and has read the queue.",
            Self::Mention => "While someone's mention waits on you.",
            Self::Approval => "On every MR row.",
            Self::Badge => "On every MR row, the most pressing one alone.",
            Self::Uncommitted => "On `revu local`, on a worktree's row.",
            Self::Step => "On All tracks and on a track's page, `-`: a block per step, in the colour its dot has in the graph.",
            Self::Ai => "On All tracks and on a track's page, once you opened the track, with `[agent] enabled = true` and Claude Code.",
            Self::Coverage => "On a line of the diff that a coverage report names, `|` and `.` with `[tui] ascii = true`.",
        }
    }
}

/// The mark a row holds in each slot, none where it has nothing to say.
#[derive(Default)]
pub(crate) struct Marks {
    pub(crate) session: Option<Glyph>,
    pub(crate) jev: Option<Glyph>,
    pub(crate) mention: Option<Glyph>,
    pub(crate) approval: Option<Glyph>,
    pub(crate) badge: Option<Glyph>,
    pub(crate) uncommitted: Option<Glyph>,
}

impl Marks {
    /// The marks of the queue row under the cursor; none on a header.
    pub(crate) fn under_cursor(app: &App) -> Self {
        match app.queue_rows().get(app.queue_selected) {
            Some(QueueRow::Mr(mr) | QueueRow::Stacked(mr)) => Self::for_row(app, mr),
            Some(QueueRow::Stack { mrs, .. }) => Self::for_stack(app, mrs),
            Some(QueueRow::Section { .. } | QueueRow::Project { .. }) | None => Self::default(),
        }
    }

    /// The marks of a folded stack: its most pressing session and badge, a mention on any of its MRs, the approval
    /// when every one has it. Jev marks MRs one by one, so a stack has none.
    pub(crate) fn for_stack(app: &App, mrs: &[&QueueMr]) -> Self {
        Self {
            session: mrs.iter().filter_map(|mr| app.agent_mark(mr)).min().map(session),
            mention: mrs.iter().any(|mr| app.mentioned(mr)).then_some(MENTION),
            approval: app.stack_approved(mrs).then_some(APPROVED),
            badge: app.stack_badge(mrs).map(badge),
            ..Self::default()
        }
    }

    /// The marks of an MR's row, or of a worktree's on `revu local`.
    pub(crate) fn for_row(app: &App, mr: &QueueMr) -> Self {
        let session = app.agent_mark(mr).map(session);
        if let Some(worktree) = &mr.worktree {
            return Self { session, uncommitted: (worktree.uncommitted > 0).then_some(UNCOMMITTED), ..Self::default() };
        }
        Self {
            session,
            jev: app.triaged().then(|| app.mark(mr)).flatten().map(jev),
            mention: app.mentioned(mr).then_some(MENTION),
            approval: app.mergeable_now(mr).then_some(MERGEABLE).or_else(|| app.approved(mr).then_some(APPROVED)),
            badge: app.badge(mr).map(badge),
            uncommitted: None,
        }
    }

    /// The marks the row shows, left to right.
    fn shown(&self) -> Vec<Glyph> {
        [self.session, self.jev, self.mention, self.approval, self.badge, self.uncommitted].into_iter().flatten().collect()
    }

    /// Each mark the row shows followed by what it means, `✗ pipeline failed or conflicts · ● new activity …`; none
    /// for a row with no mark.
    pub(crate) fn explained(&self, app: &App) -> Vec<Span<'static>> {
        let meaning = Style::default().fg(app.theme.muted);
        let dot = Span::styled(" · ", Style::default().fg(app.theme.faded));
        let explain = |glyph: Glyph| [dot.clone(), glyph.span(app), Span::styled(format!(" {}", glyph.means), meaning)];
        self.shown().into_iter().flat_map(explain).skip(1).collect()
    }
}

pub(crate) const MENTION: Glyph = still("@", |t| t.mention, "someone mentioned you");
pub(crate) const MERGEABLE: Glyph = Glyph { bold: true, ..still("M", |t| t.success, "your MR can merge now: press M") };
pub(crate) const APPROVED: Glyph = still("✓", |t| t.success, "your MR is approved, or you approved theirs");
pub(crate) const UNCOMMITTED: Glyph = still("●", |t| t.warn, "uncommitted work");

pub(crate) fn session(mark: AgentMark) -> Glyph {
    match mark {
        AgentMark::Waiting => {
            Glyph { bold: true, animation: Animation::Pulse, ..still(SessionState::Waiting.symbol(), |t| t.warn, "the agent waits on you") }
        }
        AgentMark::Reviewing => still("✎", |t| t.accent, "the agent's quick review runs"),
        AgentMark::Working => still(SessionState::Working.symbol(), |t| t.accent, "the agent is working"),
        AgentMark::Done => still(SessionState::Done.symbol(), |t| t.success, "the agent is done"),
        AgentMark::Stopped => still(SessionState::Stopped.symbol(), |t| t.faded, "the agent stopped"),
    }
}

pub(crate) fn jev(mark: Mark) -> Glyph {
    match mark {
        Mark::WaitsOnMe => Glyph { animation: Animation::Pulse, ..still("◆", |t| t.warn, "Jev: the last comment needs your answer") },
        Mark::Urgent => Glyph { bold: true, ..still("!", |t| t.danger, "Jev: urgent, someone waits on it") },
        Mark::Sprawling => still("~", |t| t.muted, "Jev: big change, set time aside"),
    }
}

pub(crate) fn badge(badge: Badge) -> Glyph {
    match badge {
        Badge::Failed => still("✗", |t| t.danger, "pipeline failed or conflicts"),
        Badge::Running => Glyph { animation: Animation::Spin, ..still("⠋", |t| t.muted, "pipeline running") },
        Badge::Activity => Glyph { animation: Animation::Pulse, ..still("●", |t| t.accent, "new activity since you opened it") },
        Badge::Draft => still("D", |t| t.muted, "draft"),
    }
}

pub(crate) const AI: Glyph = still(AI_MARK, |t| t.accent, "an AI wrote this line on the track or the step");

pub(crate) fn step(mark: StepMark) -> Glyph {
    match mark {
        StepMark::Merged => still("█", |t| t.success, "the step is merged"),
        StepMark::Me => still("▒", |t| t.warn, "you move the step next"),
        StepMark::Others => still("▒", |t| t.accent, "someone else, a pipeline or an agent moves the step next"),
        StepMark::CanStart => still("░", |t| t.link, "nobody started the step, and all it needs is merged"),
        StepMark::Waits => still("░", |t| t.faded, "another step merges first"),
        StepMark::Blocked => still("░", |t| t.danger, "something no step holds blocks the step"),
    }
}

pub(crate) fn coverage(line: LineCoverage, ascii: bool) -> Glyph {
    match line {
        LineCoverage::NotCovered => still(if ascii { "|" } else { "▐" }, |t| t.danger, "no test ran the line"),
        LineCoverage::Covered => still(if ascii { "." } else { "▕" }, |t| t.covered, "a test ran the line"),
    }
}

pub(crate) fn coverage_marks(ascii: bool) -> [Glyph; 2] {
    [LineCoverage::NotCovered, LineCoverage::Covered].map(|line| coverage(line, ascii))
}

/// The step as a dot of its track's graph, in the colour `step` gives it.
pub(crate) fn dot(mark: StepMark) -> Glyph {
    let symbol = match mark {
        StepMark::Merged => "●",
        StepMark::Me | StepMark::Others => "◐",
        StepMark::CanStart | StepMark::Waits => "○",
        StepMark::Blocked => "×",
    };
    Glyph { symbol, ..step(mark) }
}

const fn still(symbol: &'static str, colour: fn(&Theme) -> Color, means: &'static str) -> Glyph {
    Glyph { symbol, colour, bold: false, animation: Animation::Still, means }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn every_mark_takes_one_column_and_says_something_of_its_own() {
        let glyphs: Vec<Glyph> = SLOTS.into_iter().flat_map(Slot::glyphs).collect();
        let mut meanings = HashSet::new();
        for glyph in &glyphs {
            assert_eq!(glyph.symbol.width(), 1, "{} takes one column", glyph.symbol);
            assert!(meanings.insert(glyph.means), "{} said twice", glyph.means);
        }
    }
}

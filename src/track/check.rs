//! What the reader has to check in a track: where its plan and the forge disagree, and the lines of the plan revu could not use.
use super::{StepId, Track};
use serde::Serialize;

/// Where the plan and the forge disagree on a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Drift {
    TickedWithOpenMr,
    MergedNotTicked,
    PartsDoneNotTicked,
}

impl Drift {
    pub(crate) fn words(self) -> &'static str {
        match self {
            Drift::TickedWithOpenMr => "ticked in the plan, its MR is still open",
            Drift::MergedNotTicked => "its MR is merged, the plan does not tick it yet",
            Drift::PartsDoneNotTicked => "all its parts are done, its own box is not ticked",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ToCheck<'a> {
    pub(crate) at: Spot<'a>,
    pub(crate) what: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Spot<'a> {
    Step(&'a StepId),
    /// Of the file at `path`.
    Line {
        path: &'a str,
        line: usize,
    },
}

impl Track {
    /// The drifts, then the lines of the plan.
    pub(crate) fn to_check(&self) -> impl Iterator<Item = ToCheck<'_>> {
        let drifts = self.steps.iter().filter_map(|step| Some(ToCheck { at: Spot::Step(&step.id), what: step.drift?.words() }));
        let lines = self.plan.iter().flat_map(|plan| {
            plan.problems.iter().map(|problem| ToCheck { at: Spot::Line { path: &plan.path, line: problem.line }, what: &problem.what })
        });
        drifts.chain(lines)
    }
}

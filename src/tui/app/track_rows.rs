//! The rows of the tracks' pages: what each one is, the step it acts on, and how the cursor finds it again.
use crate::track::{Stage, Startable, Step, StepId, Track, TrackId, Waiting, Who};

/// Where the cursor is, whatever row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowId {
    Track(TrackId),
    Waiting(TrackId, StepId),
    Startable(TrackId, StepId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackRow<'a> {
    Track(&'a Track),
    /// A step that waits on me, under WAITS ON YOU.
    Waiting(Waiting<'a>),
    /// A step nobody started, under CAN START.
    Startable(Startable<'a>),
}

/// How far a step went and who holds it back, which its block says by its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepMark {
    Merged,
    Me,
    Others,
    CanStart,
    /// For a step it needs.
    Waits,
    Blocked,
}

impl RowId {
    pub(super) fn track(&self) -> &TrackId {
        let (Self::Track(id) | Self::Waiting(id, _) | Self::Startable(id, _)) = self;
        id
    }

    pub(super) fn step(&self) -> Option<&StepId> {
        match self {
            Self::Track(_) => None,
            Self::Waiting(_, step) | Self::Startable(_, step) => Some(step),
        }
    }

    /// The same row in `track`, which its track `was` became.
    pub(super) fn in_track(&self, track: &Track, was: Option<&Track>) -> Self {
        let step_now = |id: &StepId| {
            let step = was.and_then(|was| was.steps.iter().find(|step| step.id == *id));
            step.and_then(|step| track.step_now(step)).map_or_else(|| id.clone(), |step| step.id.clone())
        };
        let id = track.id.clone();
        match self {
            Self::Track(_) => Self::Track(id),
            Self::Waiting(_, step) => Self::Waiting(id, step_now(step)),
            Self::Startable(_, step) => Self::Startable(id, step_now(step)),
        }
    }
}

impl StepMark {
    pub(crate) fn from_step(step: &Step) -> Self {
        match (step.stage, step.turn.as_ref().map(|turn| &turn.who)) {
            (Stage::Merged, _) => Self::Merged,
            (Stage::CanStart, _) => Self::CanStart,
            (Stage::Waits, _) => Self::Waits,
            (Stage::Blocked, _) => Self::Blocked,
            (Stage::Draft | Stage::InReview, Some(Who::Me { .. })) => Self::Me,
            (Stage::Draft | Stage::InReview, Some(Who::Step { .. })) => Self::Waits,
            (Stage::Draft | Stage::InReview, Some(Who::People { .. } | Who::Pipeline | Who::Nobody) | None) => Self::Others,
        }
    }
}

impl<'a> TrackRow<'a> {
    pub(super) fn id(self) -> RowId {
        match self {
            Self::Track(track) => RowId::Track(track.id.clone()),
            Self::Waiting(Waiting { track, step, .. }) => RowId::Waiting(track.id.clone(), step.id.clone()),
            Self::Startable(Startable { track, step }) => RowId::Startable(track.id.clone(), step.id.clone()),
        }
    }

    pub(super) fn is_at(self, id: &RowId) -> bool {
        match (self, id) {
            (Self::Track(track), RowId::Track(id)) => track.id == *id,
            (Self::Waiting(waiting), RowId::Waiting(track, step)) => waiting.track.id == *track && waiting.step.id == *step,
            (Self::Startable(startable), RowId::Startable(track, step)) => startable.track.id == *track && startable.step.id == *step,
            (Self::Track(_) | Self::Waiting(_) | Self::Startable(_), _) => false,
        }
    }

    /// The step the row acts on: its own, else the one of the track that waits on me first, else its first open one.
    pub(super) fn step(self) -> Option<Placed<'a>> {
        match self {
            Self::Waiting(Waiting { track, step, .. }) | Self::Startable(Startable { track, step }) => Some(Placed { track, step }),
            Self::Track(track) => {
                let step = track.first_on_me().or_else(|| track.steps.iter().find(|step| step.turn.is_some()))?;
                Some(Placed { track, step })
            }
        }
    }
}

/// A step and the track it is in.
#[derive(Clone, Copy)]
pub(super) struct Placed<'a> {
    pub(super) track: &'a Track,
    pub(super) step: &'a Step,
}

impl Placed<'_> {
    /// What to tell whoever builds the step, while it has no MR and none merged.
    pub(super) fn brief(self) -> Option<String> {
        self.has_brief().then(|| self.track.brief(self.step)).flatten()
    }

    pub(super) fn has_brief(self) -> bool {
        self.step.lacks_mr() && self.step.notes.is_some()
    }

    pub(super) fn why_no_mr(self) -> String {
        match self.step.stage {
            Stage::Merged => format!("{} is merged: the queue holds only open MRs", self.step.id),
            _ => format!("no MR on {} yet · y copies its brief", self.step.id),
        }
    }
}

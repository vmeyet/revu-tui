//! When a track was last worked on and when it finished, which say how long it shows and how long revu remembers it.
use super::Track;
use crate::forge::QueueMr;
use chrono::{NaiveDate, TimeDelta};
use serde::{Deserialize, Serialize};

/// A finished track shows this long.
const SHOWS_FINISHED: TimeDelta = TimeDelta::days(7);
/// A track with no MR in the queue shows this long at most after its last MR or edit, and a finished stack is remembered as long.
const SHOWS_UNTOUCHED: TimeDelta = TimeDelta::days(30);
/// Any other track is remembered this long after its last MR or edit. Longer than it shows: nobody may have read its queue lately,
/// and a finished plan whose boxes are not ticked would show again as not started.
const KEEPS_UNTOUCHED: TimeDelta = TimeDelta::days(180);

/// Days, not times, so a track seen all day long is written once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Dates {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    touched_on: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    finished_on: Option<NaiveDate>,
}

impl Dates {
    /// What `track` as it is `today` says: an MR the queue lists touches it every day, any other the day it last changed, as the
    /// forge may never say what became of it.
    pub(super) fn of_track(track: &Track, today: NaiveDate, is_listed: impl Fn(&QueueMr) -> bool) -> Self {
        let touched_on = if track.every_mr().any(is_listed) { Some(today) } else { track.last_changed().map(|at| at.date_naive()) };
        Self { touched_on, finished_on: track.is_finished().then_some(today) }
    }

    /// The last day it was touched, and the first it was seen finished since it last had work left.
    pub(super) fn then_seen(self, seen: Self) -> Self {
        Self { finished_on: seen.finished_on.map(|today| self.finished_on.unwrap_or(today)), ..self.touched_with(seen) }
    }

    pub(super) fn finished_on(self) -> Option<NaiveDate> {
        self.finished_on
    }

    pub(super) fn unfinished(self) -> Self {
        Self { finished_on: None, ..self }
    }

    pub(super) fn or_finished(self, on: impl FnOnce() -> Option<NaiveDate>) -> Self {
        Self { finished_on: self.finished_on.or_else(on), ..self }
    }

    /// Touched the day the other was, if that is later.
    pub(super) fn touched_with(self, other: Self) -> Self {
        Self { touched_on: self.touched_on.max(other.touched_on), ..self }
    }

    pub(super) fn touched(self, today: NaiveDate) -> Self {
        self.touched_with(Self { touched_on: Some(today), finished_on: None })
    }

    /// A track nothing dates counts from `today`, and so does one a wrong clock dated later.
    pub(super) fn dated(self, today: NaiveDate) -> Self {
        Self { touched_on: Some(self.touched_on.map_or(today, |on| on.min(today))), finished_on: self.finished_on.map(|on| on.min(today)) }
    }

    pub(super) fn finished_long_ago(self, today: NaiveDate) -> bool {
        self.finished_on.is_some_and(|finished| today - finished >= SHOWS_FINISHED)
    }

    /// How many days a finished track still shows, when `idle_days_left` does not end first.
    pub(super) fn finished_days_left(self, today: NaiveDate) -> Option<i64> {
        self.finished_on.map(|finished| (SHOWS_FINISHED - (today - finished)).num_days())
    }

    /// How many days it still shows if nothing touches it.
    pub(super) fn idle_days_left(self, today: NaiveDate) -> Option<i64> {
        self.touched_on.map(|touched| (SHOWS_UNTOUCHED - (today - touched)).num_days())
    }

    pub(super) fn is_idle(self, today: NaiveDate) -> bool {
        self.touched_on.is_some_and(|touched| today - touched >= SHOWS_UNTOUCHED)
    }

    pub(super) fn is_forgotten(self, today: NaiveDate) -> bool {
        self.touched_on.is_some_and(|touched| today - touched >= KEEPS_UNTOUCHED)
    }
}

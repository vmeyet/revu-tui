//! Where the reader put a track on the page: its rank among their own, and whether it is in the archive.
use super::{Edit, Track, TrackId};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use vtui::toward::Toward;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PagePlace {
    /// Lowest on top; `None` for a track that came since the reader last moved one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) rank: Option<usize>,
    #[serde(default, rename = "archived", skip_serializing_if = "std::ops::Not::not")]
    pub(super) is_archived: bool,
}

impl PagePlace {
    pub(super) fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// `self`, and what it lacks from `other`.
    pub(super) fn or(self, other: Self) -> Self {
        Self { rank: self.rank.or(other.rank), is_archived: self.is_archived || other.is_archived }
    }
}

impl Track {
    pub(crate) fn is_archived(&self) -> bool {
        self.place.is_archived
    }
}

/// `tracks` as they are until the reader moves one. From then on mine come first, by rank: the new ones on top, the last started of
/// them first, and the finished ones at the end.
pub(super) fn in_reader_order(tracks: Vec<Track>) -> Vec<Track> {
    if tracks.iter().all(|track| track.place.rank.is_none()) {
        return tracks;
    }
    let started_at = |track: &Track| track.every_mr().map(|mr| mr.created_at).min();
    let (mut mine, others): (Vec<Track>, Vec<Track>) = tracks.into_iter().partition(|track| track.is_mine);
    mine.sort_by_key(|track| (track.is_finished(), track.place.rank, Reverse(started_at(track))));
    mine.into_iter().chain(others).collect()
}

/// What changes once my track `moved` takes the place of the next one on the page, `toward` it; `None` when there is none to pass,
/// as a finished one stays under the others. An archived track is ranked too, so it comes back where it was.
pub(crate) fn moved_past_next(tracks: &[Track], moved: &TrackId, toward: Toward, today: NaiveDate) -> Option<Vec<Edit>> {
    let mut mine: Vec<&Track> = tracks.iter().filter(|track| track.is_mine).collect();
    let from = mine.iter().position(|track| track.id == *moved)?;
    let is_passed = |at: &usize| !mine[*at].is_archived() && mine[*at].is_finished() == mine[from].is_finished();
    let to = match toward {
        Toward::Next => (from + 1..mine.len()).find(is_passed),
        Toward::Previous => (0..from).rev().find(is_passed),
    }?;
    mine.swap(from, to);
    let is_ranked_so = |(rank, track): &(usize, &Track)| track.place.rank == Some(*rank);
    let changed = mine.into_iter().enumerate().filter(|ranked| !is_ranked_so(ranked));
    Some(changed.map(|(rank, track)| Edit::of_rank(track, rank, today)).collect())
}

//! Where the reader put a track on the page: its rank among their own, and whether it is in the archive.
use super::{Edit, Memory, Track, TrackId};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use vtui::toward::Toward;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PagePlace {
    /// Lowest on top; `None` for a track that came since the reader last moved one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) rank: Option<i64>,
    /// `None` until the reader archives it. Out of the archive it is `false`, which wins over the record its plan had before its file moved.
    #[serde(default, rename = "archived", skip_serializing_if = "Option::is_none")]
    pub(super) in_archive: Option<bool>,
}

impl PagePlace {
    pub(super) fn is_empty(self) -> bool {
        self == Self::default()
    }

    pub(super) fn is_archived(self) -> bool {
        self.in_archive == Some(true)
    }

    /// `self`, and what it lacks from `other`.
    pub(super) fn or(self, other: Self) -> Self {
        Self { rank: self.rank.or(other.rank), in_archive: self.in_archive.or(other.in_archive) }
    }
}

impl Track {
    pub(crate) fn is_archived(&self) -> bool {
        self.place.is_archived()
    }
}

/// Once the reader moved a track: mine first, by rank, the new ones on top, the last started of them first, and the finished ones at
/// the end.
pub(super) fn in_reader_order(tracks: Vec<Track>) -> Vec<Track> {
    let started_at = |track: &Track| track.every_mr().map(|mr| mr.created_at).min();
    let (mut mine, others): (Vec<Track>, Vec<Track>) = tracks.into_iter().partition(|track| track.is_mine);
    mine.sort_by_key(|track| (track.is_finished(), track.place.rank, Reverse(started_at(track))));
    mine.into_iter().chain(others).collect()
}

/// The rank of each of `mine`, in their order. A new track goes above all the others, also those the page does not show now.
fn ranks_of(mine: &[&Track], lowest: i64) -> Vec<i64> {
    let new_count = mine.iter().filter(|track| track.place.rank.is_none()).count();
    let mut new_ranks = ranks_above(lowest, new_count).into_iter();
    mine.iter().filter_map(|track| track.place.rank.or_else(|| new_ranks.next())).collect()
}

/// `ranks_above(0, 3)` gives `[-3, -2, -1]`.
fn ranks_above(lowest: i64, count: usize) -> Vec<i64> {
    let mut ranks: Vec<i64> = (1..).take(count).map(|above| lowest - above).collect();
    ranks.reverse();
    ranks
}

/// What changes once my track `moved` takes the place of the next one on the page, `toward` it; `None` when there is none to pass,
/// as a finished one stays under the others. An archived track is ranked too, so it comes back where it was.
pub(crate) fn moved_past_next(memory: &Memory, tracks: &[Track], moved: &TrackId, toward: Toward, today: NaiveDate) -> Option<Vec<Edit>> {
    let mine: Vec<&Track> = tracks.iter().filter(|track| track.is_mine).collect();
    let from = mine.iter().position(|track| track.id == *moved)?;
    let is_passed = |at: &usize| !mine[*at].is_archived() && mine[*at].is_finished() == mine[from].is_finished();
    let to = match toward {
        Toward::Next => (from + 1..mine.len()).find(is_passed),
        Toward::Previous => (0..from).rev().find(is_passed),
    }?;
    let lowest = memory.lowest_rank().unwrap_or_default();
    let ranks = ranks_of(&mine, lowest);
    // Two revus open at once, or the stacks of a plan not read yet, may give one rank to two tracks.
    let is_tied = ranks[from] == ranks[to];
    let mut ranks = if is_tied { ranks_above(lowest, mine.len()) } else { ranks };
    ranks.swap(from, to);
    let changed = mine.into_iter().zip(ranks).filter(|(track, rank)| track.place.rank != Some(*rank));
    Some(changed.map(|(track, rank)| Edit::of_rank(track, rank, today)).collect())
}

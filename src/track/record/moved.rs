//! A plan whose file moved goes on under its new path, with its MRs and what the reader chose. Only what the plan says tells it from
//! another one, so revu follows it when exactly one plan reads the same, and else leaves it where it was.
use super::super::{PlanSignature, Plans, TrackId};
use super::{Memory, Record, Records};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// What each plan there is says, as `Plans::signatures` gives it.
pub(super) type PlanSignatures = BTreeMap<TrackId, Option<PlanSignature>>;

/// The path each plan whose file moved had, with the one it has now.
type Moves = BTreeMap<TrackId, TrackId>;

impl Memory {
    pub(in crate::track) fn with_plans_moved(&self, plans: Option<&Plans>) -> Cow<'_, Self> {
        let moves = plans.map(|plans| self.records.moves(&plans.signatures())).unwrap_or_default();
        if moves.is_empty() {
            return Cow::Borrowed(self);
        }
        Cow::Owned(self.clone().with_records(self.records.clone().with_moves(&moves)))
    }
}

impl Records {
    /// With what the plans say now. A plan gone moved now or never, so one that comes later with the same text is another one.
    pub(super) fn with_plans_moved(self, plans: Option<&PlanSignatures>) -> Self {
        let Some(plans) = plans else { return self };
        let moves = self.moves(plans);
        Self(self.with_moves(&moves).0.into_iter().map(|record| record.read_again_in(plans)).collect())
    }

    fn with_moves(self, moves: &Moves) -> Self {
        let (moved, stay): (Vec<_>, Vec<_>) = self.0.into_iter().partition(|record| moves.contains_key(&record.id));
        let mut records: BTreeMap<TrackId, Record> = stay.into_iter().map(|record| (record.id.clone(), record)).collect();
        for record in moved {
            let new_id = &moves[&record.id];
            let written_since = records.remove(new_id).unwrap_or_else(|| Record::new(new_id.clone(), vec![]));
            records.insert(new_id.clone(), record.moved_to(written_since));
        }
        Self(records.into_values().collect())
    }

    /// Only the moves that are sure.
    fn moves(&self, plans: &PlanSignatures) -> Moves {
        let gone: Vec<(&Record, &PlanSignature)> =
            self.plans_gone(plans).filter_map(|record| Some((record, record.signature.as_ref()?))).collect();
        let sure_move = |&(record, signature): &(&Record, &PlanSignature)| {
            let is_alone = gone.iter().filter(|(_, other)| *other == signature).count() == 1;
            let same: Vec<&TrackId> = plans.iter().filter(|(_, other)| other.as_ref() == Some(signature)).map(|(id, _)| id).collect();
            let [new_id] = same[..] else { return None };
            (is_alone && self.may_move(record, new_id)).then(|| (record.id.clone(), new_id.clone()))
        };
        gone.iter().filter_map(sure_move).collect()
    }

    /// Not to a plan known beside it: that one is a copy.
    fn may_move(&self, record: &Record, new_id: &TrackId) -> bool {
        let is_known_beside = |other: &Record| other.id == *new_id && !other.came_after.contains(&record.id);
        record.id.project() == new_id.project() && !self.0.iter().any(is_known_beside)
    }
}

impl Record {
    fn read_again_in(self, plans: &PlanSignatures) -> Self {
        let taken: BTreeSet<String> =
            self.former_ids().filter(|id| plans.contains_key(id)).filter_map(|id| Some(id.path()?.to_owned())).collect();
        let signature = plans.get(&self.id).cloned().flatten();
        Self { signature, former_paths: self.former_paths.difference(&taken).cloned().collect(), ..self }
    }

    /// The names its plan went by.
    pub(super) fn former_ids(&self) -> impl Iterator<Item = TrackId> {
        self.former_paths.iter().map(|path| TrackId::Plan { project: self.id.project().clone(), path: path.clone() })
    }

    /// Under the path of `written_since`, the record of what was written there since the move, whose words, choices and place come first.
    fn moved_to(self, written_since: Self) -> Self {
        let paths = self.former_paths.iter().chain(&written_since.former_paths).map(String::as_str).chain(self.id.path());
        let former_paths = paths.filter(|path| Some(*path) != written_since.id.path()).map(str::to_owned).collect();
        let mut members = [written_since.members, self.members].concat();
        members.sort_by(|one, next| one.mr.cmp(&next.mr));
        Self {
            members,
            words: written_since.words.or(&self.words),
            choices: written_since.choices.or(&self.choices),
            dates: self.dates.touched_with(written_since.dates),
            place: written_since.place.or(self.place),
            signature: self.signature,
            came_after: self.came_after.union(&written_since.came_after).cloned().collect(),
            former_paths,
            ..written_since
        }
    }
}

//! What the reader decided of the MRs of a track: the ones they put in a step, and the ones that are not in it, for good.
use super::{Plans, StepId, TrackId};
use crate::forge::MrKey;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The most a track keeps, so its record does not grow for ever.
const MOST_CHOICES: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// It does this step.
    Added(StepId),
    /// It is not in the track, whatever revu guesses.
    Refused,
}

/// One choice at most per MR.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "WrittenChoices", into = "WrittenChoices")]
pub(super) struct Choices(BTreeMap<MrKey, Choice>);

/// `Choices` as the cache holds them.
#[derive(Default, Serialize, Deserialize)]
struct WrittenChoices {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    added: Vec<AddedMr>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refused: Vec<MrKey>,
}

#[derive(Serialize, Deserialize)]
struct AddedMr {
    mr: MrKey,
    step: StepId,
}

impl From<WrittenChoices> for Choices {
    fn from(WrittenChoices { added, refused }: WrittenChoices) -> Self {
        let refused = refused.into_iter().map(|mr| (mr, Choice::Refused));
        Self(added.into_iter().map(|AddedMr { mr, step }| (mr, Choice::Added(step))).chain(refused).collect())
    }
}

impl From<Choices> for WrittenChoices {
    fn from(choices: Choices) -> Self {
        choices.0.into_iter().fold(Self::default(), |mut written, (mr, choice)| {
            match choice {
                Choice::Added(step) => written.added.push(AddedMr { mr, step }),
                Choice::Refused => written.refused.push(mr),
            }
            written
        })
    }
}

impl Choices {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn of_mr(&self, mr: &MrKey) -> Option<&Choice> {
        self.0.get(mr)
    }

    pub(super) fn is_refused(&self, mr: &MrKey) -> bool {
        self.of_mr(mr) == Some(&Choice::Refused)
    }

    /// Each MR the reader put in the track, with its step.
    pub(super) fn added(&self) -> impl Iterator<Item = (&MrKey, &StepId)> {
        self.0.iter().filter_map(|(mr, choice)| if let Choice::Added(step) = choice { Some((mr, step)) } else { None })
    }

    /// `self`, and what `others` say of the MRs it does not name.
    pub(super) fn or(self, others: &Self) -> Self {
        Self(others.0.clone().into_iter().chain(self.0).collect())
    }

    /// Without the MRs put in a step that `closed` since; a refusal is for good, as the MR may be open again.
    pub(super) fn without_added(self, closed: &BTreeSet<MrKey>) -> Self {
        let stays = |(mr, choice): &(MrKey, Choice)| *choice == Choice::Refused || !closed.contains(mr);
        Self(self.0.into_iter().filter(stays).collect())
    }

    pub(super) fn without(self, is_left_out: impl Fn(&MrKey) -> bool) -> Self {
        Self(self.0.into_iter().filter(|(mr, _)| !is_left_out(mr)).collect())
    }

    /// With `choice` for `mr`, or none any more. Past `MOST_CHOICES`, a refused one is forgotten first, the lowest number of them.
    pub(super) fn with(mut self, mr: &MrKey, choice: Option<Choice>) -> Self {
        self.0.remove(mr);
        if let Some(choice) = choice {
            if self.0.len() >= MOST_CHOICES
                && let Some(forgotten) = self.first_to_forget()
            {
                self.0.remove(&forgotten);
            }
            self.0.insert(mr.clone(), choice);
        }
        self
    }

    fn first_to_forget(&self) -> Option<MrKey> {
        self.0.iter().min_by_key(|(_, choice)| **choice != Choice::Refused).map(|(mr, _)| mr.clone())
    }
}

/// The MRs the reader refused, by track.
pub(super) struct Refusals<'a> {
    by_track: HashMap<&'a TrackId, &'a Choices>,
    of_plans_gone: Vec<&'a Choices>,
}

impl<'a> Refusals<'a> {
    pub(super) fn new(choices: HashMap<&'a TrackId, &'a Choices>, plans: &Plans) -> Self {
        let there = plans.ids();
        let of_plans_gone = choices.iter().filter(|(track, _)| !there.contains(track)).map(|(_, choices)| *choices).collect();
        Self { by_track: choices, of_plans_gone }
    }

    /// Whether the MR that names the plan of `track` was refused there.
    pub(super) fn of_named_plan(&self, track: &TrackId, mr: &MrKey) -> bool {
        self.by_track.get(track).is_some_and(|choices| choices.is_refused(mr))
    }

    /// The same for an MR that names no plan. It may have been refused in this one before its file moved, so a refusal in any plan
    /// whose file is gone counts too.
    pub(super) fn of_likely_plan(&self, track: &TrackId, mr: &MrKey) -> bool {
        self.of_named_plan(track, mr) || self.of_plans_gone.iter().any(|choices| choices.is_refused(mr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(number: u64) -> MrKey {
        MrKey::new("acme/widgets", number)
    }

    #[test]
    fn an_mr_has_one_choice_and_the_last_one_stands() {
        let step = StepId("C".into());
        let choices = Choices::default().with(&key(1), Some(Choice::Refused)).with(&key(1), Some(Choice::Added(step.clone())));
        assert_eq!((choices.is_refused(&key(1)), choices.added().collect::<Vec<_>>()), (false, vec![(&key(1), &step)]));
        assert!(choices.with(&key(1), None).is_empty());
    }

    #[test]
    fn a_track_that_takes_the_choices_of_another_keeps_its_own_first() {
        let own = Choices::default().with(&key(1), Some(Choice::Refused));
        let other = Choices::default().with(&key(1), Some(Choice::Added(StepId("A".into())))).with(&key(2), Some(Choice::Refused));
        let both = own.or(&other);
        assert!(both.is_refused(&key(1)) && both.is_refused(&key(2)));
    }

    #[test]
    fn past_the_most_kept_a_refused_one_goes_and_no_added_one() {
        let full = (2..=MOST_CHOICES as u64).fold(Choices::default(), |choices, at| choices.with(&key(at), Some(Choice::Refused)));
        let full = full.with(&key(1), Some(Choice::Added(StepId("A".into())))).with(&key(9_000), Some(Choice::Refused));
        assert_eq!((full.0.len(), full.is_refused(&key(2)), full.added().count()), (MOST_CHOICES, false, 1));
    }

    #[test]
    fn a_refusal_in_a_plan_whose_file_is_gone_counts_for_an_mr_that_names_no_plan() {
        let plans = |path: &str| Plans {
            project: "acme/widgets".into(),
            plans: vec![super::super::Plan::parse(path, "## Steps\n- [ ] Rows\n").unwrap()],
        };
        let id = |path: &str| TrackId::Plan { project: "acme/widgets".into(), path: path.into() };
        let (old, new) = (id("docs/plans/a.md"), id("docs/plans/done/a.md"));
        let refused = Choices::default().with(&key(1), Some(Choice::Refused));
        let likely = |there: &str| Refusals::new(HashMap::from([(&old, &refused)]), &plans(there)).of_likely_plan(&new, &key(1));
        assert_eq!((likely("docs/plans/done/a.md"), likely("docs/plans/a.md")), (true, false));
        assert!(!Refusals::new(HashMap::from([(&old, &refused)]), &plans("docs/plans/done/a.md")).of_named_plan(&new, &key(1)));
    }
}

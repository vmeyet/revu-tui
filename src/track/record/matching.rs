//! Which record each track is. A stack changes its base when that one merges or closes, is cut in two, or joins a plan: its id,
//! and what the reader wrote of it, come from the record that has its MRs, for the screen and for the cache alike.
use super::super::choice::Choices;
use super::super::page_place::PagePlace;
use super::super::words::Words;
use super::super::{Track, TrackId};
use super::moved::PlanSignatures;
use super::{Record, Records};
use crate::forge::MrKey;
use std::collections::{BTreeSet, HashMap, HashSet};

/// What a queue shows, before the records say which track is which.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown {
    pub(super) tracks: Vec<Record>,
    /// The plans there are, once read. Until then the MRs of a plan show as a stack.
    pub(super) plans: Option<PlanSignatures>,
    /// The MRs the queue lists in no track.
    pub(super) alone: BTreeSet<MrKey>,
}

/// What the reader gave a track: its name and its description, and where it is on the page.
#[derive(Clone, Default)]
pub(super) struct Given {
    pub(super) words: Words,
    pub(super) place: PagePlace,
}

impl Given {
    /// Its own first, then of what joined it. A stack brings its place only to a track no record has: a plan on the page does not go
    /// to the archive with it.
    fn to(own: Option<&Record>, joined: &[&Record]) -> Self {
        let brings_place = |joined: &Record| own.is_none() || !joined.id.is_stack();
        joined.iter().fold(own.map(Record::given).unwrap_or_default(), |given, joined| {
            let place = if brings_place(joined) { joined.place } else { PagePlace::default() };
            given.or(&Self { place, ..joined.given() })
        })
    }

    /// `self`, and what it lacks from `others`.
    fn or(self, others: &Self) -> Self {
        Self { words: self.words.or(&others.words), place: self.place.or(others.place) }
    }

    pub(super) fn over(&self, track: Track) -> Track {
        Track { place: self.place, ..self.words.over(track) }
    }
}

/// A track, and what the records hold of it.
pub(super) struct Match<'r> {
    pub(super) id: TrackId,
    /// `None` for a track no record has yet.
    pub(super) own: Option<&'r Record>,
    /// Those of the tracks it is made of now: a stack that joined it, or the plan it was before its file moved.
    pub(super) joined: Vec<&'r Record>,
    /// What the reader gave the plans, not read yet, that have some of its MRs: each stack a plan shows as goes by its name.
    of_its_plan: Given,
}

impl<'r> Match<'r> {
    pub(super) fn records(&self) -> impl Iterator<Item = &'r Record> {
        self.own.iter().chain(&self.joined).copied()
    }

    pub(super) fn given(&self) -> Given {
        Given::to(self.own, &self.joined)
    }

    /// Its own choices first, as for its words.
    pub(super) fn choices(&self) -> Choices {
        let own = self.own.map(|own| own.choices.clone()).unwrap_or_default();
        self.joined.iter().fold(own, |choices, joined| choices.or(&joined.choices))
    }

    pub(super) fn given_on_screen(&self) -> Given {
        self.given().or(&self.of_its_plan)
    }
}

impl Shown {
    fn is_plan(&self, id: &TrackId) -> bool {
        self.plans.as_ref().is_some_and(|plans| plans.contains_key(id))
    }

    pub(super) fn is_unread_plan(&self, id: &TrackId) -> bool {
        self.plans.is_none() && !id.is_stack()
    }

    /// A record a stack may go by: another stack's, or that of a plan nobody read yet. One of a plan that is no more only joins.
    fn may_be_a_stack(&self, record: &Record) -> bool {
        record.id.is_stack() || self.plans.is_none()
    }

    /// Whether an MR of `record` is in a track that is not finished, or in the queue and in none.
    pub(super) fn has_work_left_of(&self, record: &Record) -> bool {
        let mut unfinished = self.tracks.iter().filter(|track| track.dates.finished_on().is_none()).flat_map(|track| &track.members);
        let own: HashSet<&MrKey> = record.members.iter().map(|member| &member.mr).collect();
        unfinished.any(|member| own.contains(&member.mr)) || own.iter().any(|mr| self.alone.contains(*mr))
    }

    fn places(&self) -> HashMap<&MrKey, usize> {
        self.tracks.iter().enumerate().flat_map(|(at, track)| track.members.iter().map(move |member| (&member.mr, at))).collect()
    }
}

/// A record and the tracks that have its MRs, the one with its base first, then the one with its oldest MR.
struct Lead<'r> {
    record: &'r Record,
    tracks: Vec<usize>,
}

/// For each track, its own record and those that joined it.
struct Owners<'r> {
    own: Vec<Option<&'r Record>>,
    joined: Vec<Vec<&'r Record>>,
}

impl<'r> Owners<'r> {
    /// The stacks of `leads`, and the plans not read yet, each to the first of its tracks, then those left to another one no
    /// record has. A stack with none joins its first; a plan not read yet waits.
    fn with_stacks(mut self, leads: &[Lead<'r>], shown: &Shown) -> Self {
        let is_free = |own: &[Option<&Record>], at: usize| own[at].is_none() && !shown.is_plan(&shown.tracks[at].id);
        for Lead { record, tracks } in leads {
            if is_free(&self.own, tracks[0]) {
                self.own[tracks[0]] = Some(record);
            }
        }
        for lead in leads.iter().filter(|lead| self.track_of(lead).is_none()).collect::<Vec<_>>() {
            match lead.tracks.iter().find(|&&at| is_free(&self.own, at)) {
                Some(&at) => self.own[at] = Some(lead.record),
                None if lead.record.id.is_stack() => self.joined[lead.tracks[0]].push(lead.record),
                None => {}
            }
        }
        self
    }

    /// The plans of `leads`, whose file is gone, each to a track first seen since.
    fn with_plans_gone(mut self, leads: &[Lead<'r>]) -> Self {
        for Lead { record, tracks } in leads {
            if let Some(&at) = tracks.iter().find(|&&at| self.own[at].is_none_or(|own| own.came_after.contains(&record.id))) {
                self.joined[at].push(record);
            }
        }
        self
    }

    fn track_of(&self, lead: &Lead<'_>) -> Option<usize> {
        lead.tracks.iter().copied().find(|&at| self.own[at].is_some_and(|own| own.id == lead.record.id))
    }

    fn given_at(&self, at: usize) -> Given {
        Given::to(self.own[at], &self.joined[at])
    }

    /// For each track, what the reader gave the plans of `leads` that have some of its MRs.
    fn given_to_plans(&self, leads: &[Lead<'r>]) -> Vec<Given> {
        let mut of_plans = vec![Given::default(); self.own.len()];
        for lead in leads.iter().filter(|lead| !lead.record.id.is_stack()) {
            let given = self.track_of(lead).map_or_else(|| lead.record.given(), |at| self.given_at(at));
            for &at in &lead.tracks {
                of_plans[at] = std::mem::take(&mut of_plans[at]).or(&given);
            }
        }
        of_plans
    }
}

impl Records {
    /// The record of each track of `shown`, in their order. A record goes to one track only, so a stack cut in two leaves its id
    /// and its name to one part: the first that has no record of its own.
    pub(super) fn matches<'r>(&'r self, shown: &Shown) -> Vec<Match<'r>> {
        let places = shown.places();
        let (stacks, plans_gone) = self.leads(shown, &places);
        let owners = self.owners_of_plans(shown).with_stacks(&stacks, shown).with_plans_gone(&plans_gone);
        let of_plans = owners.given_to_plans(&stacks);

        let is_of_its_mrs = |at: usize, id: &TrackId| match id {
            TrackId::Stack(base) => places.get(base) == Some(&at),
            TrackId::Plan { .. } => shown.is_plan(id),
        };
        // The id of a stack names an MR that is in it, or that shows nowhere and no other record has, so no two have the same.
        let holders = self.holders();
        let is_free = |base: &MrKey| !shown.alone.contains(base) && !places.contains_key(base);
        let keeps_id = |at: usize, own: &Record| match &own.id {
            TrackId::Stack(base) if is_free(base) => holders.get(base).is_none_or(|holder| *holder == &own.id),
            id => is_of_its_mrs(at, id) || !id.is_stack(),
        };
        let first_id = |at: usize| match (&shown.tracks[at].id, shown.tracks[at].members.first()) {
            (id, Some(oldest)) if !is_of_its_mrs(at, id) => TrackId::Stack(oldest.mr.clone()),
            (id, _) => id.clone(),
        };
        let mut matches = vec![];
        for (at, ((own, joined), of_its_plan)) in owners.own.into_iter().zip(owners.joined).zip(of_plans).enumerate() {
            let kept = own.filter(|own| keeps_id(at, own)).map(|own| own.id.clone());
            matches.push(Match { id: kept.unwrap_or_else(|| first_id(at)), own, joined, of_its_plan });
        }
        matches
    }

    /// The records that are no plan `shown` has, and have an MR in its tracks: those a stack may go by, unread plans first, then
    /// those of the plans whose file is gone.
    fn leads<'r>(&'r self, shown: &Shown, places: &HashMap<&MrKey, usize>) -> (Vec<Lead<'r>>, Vec<Lead<'r>>) {
        let leads = self.0.iter().filter(|record| !shown.is_plan(&record.id)).map(|record| record.lead(places));
        let (mut stacks, plans_gone): (Vec<_>, Vec<_>) =
            leads.filter(|lead| !lead.tracks.is_empty()).partition(|lead| shown.may_be_a_stack(lead.record));
        stacks.sort_by_key(|lead| (lead.record.id.is_stack(), &lead.record.id));
        (stacks, plans_gone)
    }

    fn owners_of_plans<'r>(&'r self, shown: &Shown) -> Owners<'r> {
        let plans: HashMap<&TrackId, &Record> =
            self.0.iter().filter(|record| shown.is_plan(&record.id)).map(|record| (&record.id, record)).collect();
        let own = shown.tracks.iter().map(|track| plans.get(&track.id).copied()).collect();
        Owners { own, joined: vec![vec![]; shown.tracks.len()] }
    }

    /// The id each record goes on under. One that shows nowhere goes by its oldest MR once another track has the MR it names.
    pub(super) fn ids_now<'r>(&'r self, matches: &[Match<'r>], shown: &Shown) -> HashMap<&'r TrackId, TrackId> {
        let matched: HashMap<&TrackId, &TrackId> =
            matches.iter().flat_map(|found| found.records().map(|record| (&record.id, &found.id))).collect();
        let (places, holders) = (shown.places(), self.holders());
        let is_elsewhere = |id: &TrackId, base: &MrKey| places.contains_key(base) || holders.get(base).is_some_and(|holder| *holder != id);
        let id_now = |record: &'r Record| match (matched.get(&record.id), &record.id, record.members.first()) {
            (Some(id), _, _) => (*id).clone(),
            (None, id @ TrackId::Stack(base), Some(oldest)) if is_elsewhere(id, base) => TrackId::Stack(oldest.mr.clone()),
            (None, id, _) => id.clone(),
        };
        self.0.iter().map(|record| (&record.id, id_now(record))).collect()
    }

    /// The record each MR is in.
    fn holders(&self) -> HashMap<&MrKey, &TrackId> {
        self.members().map(|(id, member)| (&member.mr, id)).collect()
    }
}

impl Record {
    fn given(&self) -> Given {
        Given { words: self.words.clone(), place: self.place }
    }

    fn lead(&self, places: &HashMap<&MrKey, usize>) -> Lead<'_> {
        let is_base = |mr: &MrKey| matches!(&self.id, TrackId::Stack(base) if base == mr);
        let mut found: Vec<(bool, &MrKey, usize)> =
            self.members.iter().filter_map(|member| Some((!is_base(&member.mr), &member.mr, *places.get(&member.mr)?))).collect();
        found.sort();
        let mut seen = HashSet::new();
        Lead { record: self, tracks: found.into_iter().map(|(_, _, track)| track).filter(|track| seen.insert(*track)).collect() }
    }
}

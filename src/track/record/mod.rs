//! Which MRs each track has, kept in the cache: the queue lists only open MRs, so without this a merged one would drop out
//! of its track and its step would not show as merged.
mod matching;
mod moved;

use super::choice::{Choice, Choices, Refusals};
use super::dates::Dates;
use super::page_place::PagePlace;
use super::stack::is_long_lived;
use super::words::{Change, Edit, Words};
use super::{Member, PlanSignature, Plans, StepId, Track, TrackId};
use crate::forge::{FoundMr, Host, MrKey, MrState, ProjectPath, QueueMr, Sections, Where};
use chrono::NaiveDate;
use matching::{Given, Match, Shown};
use moved::PlanSignatures;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The most MRs a record keeps, so an endless stack does not grow for ever.
const MOST_MEMBERS: usize = 500;

/// The tracks of one list of MRs, as the cache keeps them: the keys of their MRs, the reader's words and a few
/// days, and nothing revu can work out again. Kept sorted, so the same tracks always read the same.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Records(Vec<Record>);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "WrittenRecord")]
struct Record {
    id: TrackId,
    members: Vec<RecordedMr>,
    #[serde(flatten)]
    words: Words,
    #[serde(flatten)]
    choices: Choices,
    #[serde(flatten)]
    dates: Dates,
    #[serde(flatten)]
    place: PagePlace,
    /// The plans whose file may have moved here: those gone when this one was first seen, or, once the reader wrote of it first, every
    /// other one until the plans are read again. One whose MRs come here later is this plan, before its file moved.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    came_after: BTreeSet<TrackId>,
    /// What its plan said when last read, to know it again once its file moved; `None` when another plan said the same, or once its file
    /// is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<PlanSignature>,
    /// Where the file of its plan was before: its merged MRs still link it there.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    former_paths: BTreeSet<String>,
}

/// A `Record` as its file writes it: the MRs are needed to read the id.
#[derive(Deserialize)]
struct WrittenRecord {
    id: String,
    members: Vec<RecordedMr>,
    #[serde(flatten)]
    words: Words,
    #[serde(flatten)]
    choices: Choices,
    #[serde(flatten)]
    dates: Dates,
    #[serde(flatten)]
    place: PagePlace,
    #[serde(default)]
    came_after: Vec<String>,
    #[serde(default)]
    signature: Option<PlanSignature>,
    #[serde(default)]
    former_paths: BTreeSet<String>,
}

impl TryFrom<WrittenRecord> for Record {
    type Error = String;

    fn try_from(written: WrittenRecord) -> Result<Self, String> {
        let WrittenRecord { id, members, words, choices, dates, place, came_after, signature, former_paths } = written;
        let read = TrackId::read(&id, members.iter().map(|member| &member.mr));
        let id = read.ok_or_else(|| format!("`{id}` is not the id of a track"))?;
        let came_after = came_after.iter().filter_map(|id| TrackId::read(id, [])).collect();
        Ok(Self { id, members, words, choices, dates, place, came_after, signature, former_paths })
    }
}

/// An MR of a track and the one it builds on, which the forge forgets once that one merged: it then targets `main`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct RecordedMr {
    mr: MrKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    builds_on: Option<MrKey>,
}

/// What a fresh queue says of the tracks. Applied to the records the cache holds, so what another revu wrote stays;
/// applying it twice changes nothing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sighting {
    shown: Shown,
    closed: BTreeSet<MrKey>,
    /// The MRs that no longer build on the one they did, both being open.
    unlinked: BTreeSet<MrKey>,
    seen_on: NaiveDate,
}

/// The records and what is known of their MRs that the queue does not list.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Memory {
    records: Records,
    /// As the forge last answered, else as the queue last listed them.
    unlisted: BTreeMap<MrKey, FoundMr>,
}

/// The MRs of tracks that left the queue.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Unlisted {
    /// Those not known to be merged or closed.
    pub(crate) to_ask: Vec<MrKey>,
    /// Those the forge does not say where they stand, as the queue last listed them.
    pub(crate) last_listed: Vec<FoundMr>,
}

impl Unlisted {
    pub(in crate::track) fn is_empty(&self) -> bool {
        self.to_ask.is_empty() && self.last_listed.is_empty()
    }
}

impl Record {
    fn new(id: TrackId, members: Vec<RecordedMr>) -> Self {
        Self {
            id,
            members,
            words: Words::default(),
            choices: Choices::default(),
            dates: Dates::default(),
            place: PagePlace::default(),
            came_after: BTreeSet::new(),
            signature: None,
            former_paths: BTreeSet::new(),
        }
    }

    fn of_track(track: &Track, dates: Dates) -> Self {
        let member = |of_track: &Member| RecordedMr { mr: of_track.mr.key(), builds_on: of_track.builds_on.clone() };
        let members: BTreeMap<MrKey, RecordedMr> =
            track.steps.iter().flat_map(|step| &step.mrs).map(member).map(|member| (member.mr.clone(), member)).collect();
        Self { dates, ..Self::new(track.id.clone(), capped(members.into_values().collect())) }
    }

    /// A plan's record keeps what the reader wrote, chose and placed with no MR; a stack with none is no more.
    fn is_kept(&self) -> bool {
        !self.members.is_empty() || (self.has_reader_input() && !self.id.is_stack())
    }

    /// As far as revu knows: the file of its plan was there when last read, or an MR of it is not known to be merged.
    fn has_plan_or_open_mr(&self, is_merged: impl Fn(&MrKey) -> bool) -> bool {
        self.signature.is_some() || self.members.iter().any(|member| !is_merged(&member.mr))
    }

    fn has_reader_input(&self) -> bool {
        !self.words.is_empty() || !self.choices.is_empty() || !self.place.is_empty()
    }

    /// The MR stays one of the record whatever the choice: a merged one is in no queue to bring it back, and the facts say where it goes.
    fn with_change(self, change: &Change) -> Self {
        match change {
            Change::Text(field, text) => Self { words: self.words.with(*field, text.clone()), ..self },
            Change::Mr(mr, choice) => Self { choices: self.choices.with(mr, choice.clone()), ..self },
            Change::Rank(rank) => Self { place: PagePlace { rank: Some(*rank), ..self.place }, ..self },
            Change::Archive(is_archived) => Self { place: PagePlace { in_archive: Some(*is_archived), ..self.place }, ..self },
        }
    }
}

/// The days of the track of `found`, `seen` now.
fn dates_now(found: &Match<'_>, seen: Dates) -> Dates {
    let known = found.own.map(|own| own.dates).unwrap_or_default();
    found.joined.iter().fold(known, |known, joined| known.touched_with(joined.dates)).then_seen(seen)
}

/// The days of `record` with the MRs it has now. Those of a plan show as several stacks until it is read, and one may be finished when
/// the plan is not.
fn dates_whole(record: &Record, shown: &Shown) -> Dates {
    let has_work_left = shown.is_unread_plan(&record.id) && shown.has_work_left_of(record);
    if has_work_left { record.dates.unfinished() } else { record.dates }
}

/// `members`, sorted by key, without the first ones past `MOST_MEMBERS`: in one project, the oldest.
fn capped(members: Vec<RecordedMr>) -> Vec<RecordedMr> {
    let left_out = members.len().saturating_sub(MOST_MEMBERS);
    members.into_iter().skip(left_out).collect()
}

impl Records {
    /// An MR is in one track: it moves to the one that has it now, and a record left with neither MR nor words goes.
    /// The MR another builds on is forgotten only when both are open: the forge says `main` once that one merged.
    pub(crate) fn with_sighting(self, sighting: &Sighting) -> Self {
        self.without_links_of(&sighting.unlinked).with_plans_moved(sighting.shown.plans.as_ref()).with_tracks_of(sighting)
    }

    fn without_links_of(mut self, mrs: &BTreeSet<MrKey>) -> Self {
        for member in self.0.iter_mut().flat_map(|record| &mut record.members).filter(|member| mrs.contains(&member.mr)) {
            member.builds_on = None;
        }
        self
    }

    fn with_tracks_of(self, sighting: &Sighting) -> Self {
        let matches = self.matches(&sighting.shown);
        let ids = self.ids_now(&matches, &sighting.shown);
        let mut records = self.with_matches(&matches, &ids, &sighting.shown);
        for (id, member) in self.members_now(&matches, &ids, sighting).into_values() {
            records.entry(id.clone()).or_insert_with(|| Record::new(id, vec![])).members.push(member);
        }
        let whole = |record: Record| Record {
            dates: dates_whole(&record, &sighting.shown).dated(sighting.seen_on),
            members: capped(record.members),
            choices: record.choices.without_added(&sighting.closed),
            ..record
        };
        let records = records.into_values().map(whole).filter(Record::is_kept).collect::<Vec<_>>();
        Self(records).without_plans_forgotten(sighting.shown.plans.as_ref())
    }

    /// The records with no MR yet: those of `matches` with what joined them, and those of the tracks that do not show.
    fn with_matches(&self, matches: &[Match<'_>], ids: &HashMap<&TrackId, TrackId>, shown: &Shown) -> BTreeMap<TrackId, Record> {
        let matched: HashSet<&TrackId> = matches.iter().flat_map(Match::records).map(|record| &record.id).collect();
        let emptied = |record: &Record| Record { id: ids[&record.id].clone(), members: vec![], ..record.clone() };
        let left = self.0.iter().filter(|record| !matched.contains(&record.id)).map(emptied);
        let seen = matches.iter().zip(&shown.tracks).map(|(found, track)| {
            let own = found.own.cloned();
            let own = own.unwrap_or_else(|| Record { came_after: self.named_plans_gone(shown), ..Record::new(found.id.clone(), vec![]) });
            let signature = shown.plans.as_ref().and_then(|plans| plans.get(&found.id)).cloned().flatten().or(own.signature);
            let (Given { words, place }, choices, dates) = (found.given(), found.choices(), dates_now(found, track.dates));
            Record { id: found.id.clone(), members: vec![], words, choices, dates, place, signature, ..own }
        });
        left.chain(seen).map(|record| (record.id.clone(), record)).collect()
    }

    /// Each MR with the id of its one track. While the plans are not read, an MR of a plan stays there, whatever stack shows it.
    fn members_now(
        &self,
        matches: &[Match<'_>],
        ids: &HashMap<&TrackId, TrackId>,
        sighting: &Sighting,
    ) -> BTreeMap<MrKey, (TrackId, RecordedMr)> {
        let Sighting { shown, closed, .. } = sighting;
        let before: HashMap<&MrKey, (&TrackId, &RecordedMr)> = self.members().map(|(id, member)| (&member.mr, (id, member))).collect();
        let stays = before.iter().filter(|(mr, _)| !closed.contains(mr));
        let mut members: BTreeMap<MrKey, (TrackId, RecordedMr)> =
            stays.map(|(mr, (id, member))| ((*mr).clone(), (ids[id].clone(), (*member).clone()))).collect();
        for (found, track) in matches.iter().zip(&shown.tracks) {
            for RecordedMr { mr, builds_on } in &track.members {
                let was = before.get(mr).copied();
                let id = was.map(|(id, _)| id).filter(|id| shown.is_unread_plan(id)).unwrap_or(&found.id);
                let builds_on = builds_on.clone().or_else(|| was?.1.builds_on.clone());
                members.insert(mr.clone(), (id.clone(), RecordedMr { mr: mr.clone(), builds_on }));
            }
        }
        members
    }

    /// The plans whose file is in none of `plans`.
    fn plans_gone(&self, plans: &PlanSignatures) -> impl Iterator<Item = &Record> {
        self.0.iter().filter(|record| !record.id.is_stack() && !plans.contains_key(&record.id))
    }

    fn named_plans_gone(&self, shown: &Shown) -> BTreeSet<TrackId> {
        let Some(plans) = &shown.plans else { return BTreeSet::new() };
        self.plans_gone(plans).filter(|record| record.has_reader_input()).map(|record| record.id.clone()).collect()
    }

    /// No record waits for a plan that has none left, nor for one whose file is back.
    fn without_plans_forgotten(self, plans: Option<&PlanSignatures>) -> Self {
        let is_there = |id: &TrackId| plans.is_some_and(|plans| plans.contains_key(id));
        let gone: HashSet<TrackId> = self.0.iter().map(|record| &record.id).filter(|id| !id.is_stack() && !is_there(id)).cloned().collect();
        let with_known =
            |record: Record| Record { came_after: record.came_after.into_iter().filter(|id| gone.contains(id)).collect(), ..record };
        Self(self.0.into_iter().map(with_known).collect())
    }

    /// The change goes to the record of its track, else to the one that has an MR of it, else to a new one. Another revu may have
    /// given the id of a stack to other MRs since. A choice names a step of a plan, so it never goes to the record of a stack the
    /// plan has not taken over yet.
    pub(crate) fn with_edit(self, edit: &Edit) -> Self {
        let has_its_mr = |record: &&Record| record.members.iter().any(|member| edit.members.contains(&member.mr));
        let is_its_own = |record: &&Record| record.id == edit.track && (!record.id.is_stack() || has_its_mr(record));
        let is_choice = matches!(edit.change, Change::Mr(..));
        let was_there = |record: &&Record| has_its_mr(record) && record.former_ids().any(|id| id == edit.track);
        let own = self.0.iter().find(is_its_own).or_else(|| self.0.iter().find(was_there));
        let found = own.or_else(|| self.0.iter().find(has_its_mr).filter(|_| !is_choice)).cloned();
        let its_mrs = || capped(edit.members.iter().map(|mr| RecordedMr { mr: mr.clone(), builds_on: None }).collect());
        let record = found.unwrap_or_else(|| Record {
            came_after: self.plans_beside(&edit.track),
            // The MRs of a choice may still be in the record of the file its plan was before, which joins it later.
            ..Record::new(self.free_id(edit), if is_choice { vec![] } else { its_mrs() })
        });
        let dates = if edit.change.is_work() { record.dates.touched(edit.written_on) } else { record.dates };
        let edited = Record { dates, ..record }.with_change(&edit.change);
        let others = self.0.into_iter().filter(|record| record.id != edited.id).map(|record| (record.id.clone(), record));
        let records: BTreeMap<TrackId, Record> = others.chain([(edited.id.clone(), edited.clone())]).collect();
        Self(records.into_values().filter(Record::is_kept).collect())
    }

    /// The other plans of the project of the plan `track`, as its file may be a new place of any of them. Those still there are
    /// left out once the plans are read again. None for a stack.
    fn plans_beside(&self, track: &TrackId) -> BTreeSet<TrackId> {
        let is_beside = |id: &&TrackId| !track.is_stack() && !id.is_stack() && *id != track && id.project() == track.project();
        self.0.iter().map(|record| &record.id).filter(is_beside).cloned().collect()
    }

    fn free_id(&self, edit: &Edit) -> TrackId {
        let is_free = |id: &TrackId| self.0.iter().all(|record| record.id != *id);
        let of_its_mrs = edit.members.iter().cloned().map(TrackId::Stack);
        std::iter::once(edit.track.clone()).chain(of_its_mrs).find(is_free).unwrap_or_else(|| edit.track.clone())
    }

    /// Without the finished stacks nobody touched for long, nor any track nobody touched for very long, but for the archived ones that
    /// may still come back on the page.
    pub(crate) fn without_old(self, today: NaiveDate, is_merged: impl Fn(&MrKey) -> bool) -> Self {
        let is_old = |record: &Record| {
            record.dates.is_forgotten(today)
                || (record.id.is_stack() && record.dates.finished_long_ago(today) && record.dates.is_idle(today))
        };
        let stays_archived = |record: &Record| record.place.is_archived() && record.has_plan_or_open_mr(&is_merged);
        let dated = self.0.into_iter().map(|record| Record { dates: record.dates.dated(today), ..record });
        Self(dated.filter(|record| !is_old(record) || stays_archived(record)).collect())
    }

    /// Without the MRs of `host`, what the reader chose of them, and the stacks there.
    pub(crate) fn without_host(self, host: &Host) -> Self {
        let is_there = |mr: &MrKey| mr.host.other() == Some(host);
        let is_stack_there = |id: &TrackId| matches!(id, TrackId::Stack(base) if is_there(base));
        let without = |record: Record| {
            let members = record.members.into_iter().filter(|member| !is_there(&member.mr));
            let unlinked = |member: RecordedMr| RecordedMr { builds_on: member.builds_on.filter(|below| !is_there(below)), ..member };
            Record { members: members.map(unlinked).collect(), choices: record.choices.without(is_there), ..record }
        };
        let elsewhere = self.0.into_iter().filter(|record| !is_stack_there(&record.id));
        Self(elsewhere.map(without).filter(Record::is_kept).collect())
    }

    fn lowest_rank(&self) -> Option<i64> {
        self.0.iter().filter_map(|record| record.place.rank).min()
    }

    fn dates_under(&self, id: &TrackId) -> Dates {
        self.0.iter().find(|record| record.id == *id).map(|record| record.dates).unwrap_or_default()
    }

    /// The last day a record with an MR of `track` finished; `None` when an MR of it is in no finished one.
    fn finish_of(&self, track: &Track) -> Option<NaiveDate> {
        let holder = |mr: &MrKey| self.0.iter().find(|record| record.members.iter().any(|member| member.mr == *mr));
        let finishes: Option<Vec<NaiveDate>> = track.every_mr().map(|mr| holder(&mr.key())?.dates.finished_on()).collect();
        finishes?.into_iter().max()
    }

    /// Every MR of every track, with the id of its track.
    fn members(&self) -> impl Iterator<Item = (&TrackId, &RecordedMr)> {
        self.0.iter().flat_map(|record| record.members.iter().map(move |member| (&record.id, member)))
    }

    /// Every MR of a track, those the reader put there too.
    pub(crate) fn mrs(&self) -> HashSet<&MrKey> {
        let added = self.0.iter().flat_map(|record| record.choices.added()).map(|(mr, _)| mr);
        self.members().map(|(_, member)| &member.mr).chain(added).collect()
    }

    /// What the reader chose of the MRs of each track.
    fn choices(&self) -> HashMap<&TrackId, &Choices> {
        self.0.iter().filter(|record| !record.choices.is_empty()).map(|record| (&record.id, &record.choices)).collect()
    }
}

impl Memory {
    pub(crate) fn new(records: Records, unlisted: Vec<FoundMr>) -> Self {
        Self::default().with_records(records).with_found(unlisted)
    }

    fn with_records(self, records: Records) -> Self {
        Self { records, ..self }
    }

    pub(in crate::track) fn with_sighting(self, sighting: &Sighting) -> Self {
        let records = self.records.clone().with_sighting(sighting);
        self.with_records(records)
    }

    /// Of every track revu remembers, on the page or not; `None` until the reader moves one.
    pub(super) fn lowest_rank(&self) -> Option<i64> {
        self.records.lowest_rank()
    }

    pub(crate) fn with_edit(self, edit: &Edit) -> Self {
        let records = self.records.clone().with_edit(edit);
        self.with_records(records)
    }

    /// `tracks` under the ids the records have them by, with the names, the descriptions and the places the reader gave them.
    pub(super) fn recognized(&self, tracks: Vec<Track>, sections: &Sections, plans: Option<&Plans>) -> Vec<Track> {
        let seen = tracks.iter().map(|track| Record::of_track(track, Dates::default())).collect();
        let shown = Shown { tracks: seen, plans: plans.map(Plans::signatures), alone: alone_in(sections, &tracks) };
        let matches = self.records.matches(&shown);
        let known = |(track, found): (Track, Match<'_>)| found.given_on_screen().over(Track { id: found.id, ..track });
        tracks.into_iter().zip(matches).map(known).collect()
    }

    /// The ones of `tracks` to show, the finished ones with the days left to them: without those that finished a while ago, nor those
    /// with no open MR that nobody touched for long, unless they are mine and I changed their plan lately. `new_sighting` needs them
    /// all, so they are left out after it.
    pub(in crate::track) fn without_past(&self, tracks: Vec<Track>, plans: Option<&Plans>, today: NaiveDate) -> Vec<Track> {
        let changed_by_me = plans.map(Plans::changed_by_me_lately).unwrap_or_default();
        let memory = self.with_plans_moved(plans);
        let shown = |track: Track| {
            let dates = memory.dates_of(&track, today);
            let is_going_on = track.is_mine && changed_by_me.contains(&track.id);
            let is_past = dates.finished_long_ago(today) || (dates.is_idle(today) && !is_going_on);
            let idle_days_left = dates.idle_days_left(today).filter(|_| !is_going_on);
            let finished_days_left = dates.finished_days_left(today).map(|days| idle_days_left.map_or(days, |idle| days.min(idle)));
            (!is_past).then_some(Track { finished_days_left, ..track })
        };
        tracks.into_iter().filter_map(shown).collect()
    }

    /// A track with no record of its own finished when the ones that had its MRs did: those of a plan show as a stack while the plans
    /// are not read, or once its file is gone.
    fn dates_of(&self, track: &Track, today: NaiveDate) -> Dates {
        let known = self.records.dates_under(&track.id);
        known
            .or_finished(|| self.records.finish_of(track))
            .then_seen(Dates::of_track(track, today, |mr| self.state_of(&mr.key()).is_none()))
    }

    /// Without the rows of open MRs `cached` lists, the last queue read: they left it once and came back since, so its rows are newer.
    pub(in crate::track) fn over_cached_queue(self, cached: &Sections) -> Self {
        self.after_queue(cached, &[])
    }

    /// What the forge answered on `unlisted`.
    pub(crate) fn with_found(mut self, found: Vec<FoundMr>) -> Self {
        self.unlisted = with_answers(self.unlisted, found);
        self
    }

    /// The memory once `sections` landed over `tracks`: an MR it lists is open, whatever the forge said before, unless it
    /// merged; one that left it stays as `tracks` show it until the forge says where it stands.
    pub(in crate::track) fn after_queue(mut self, sections: &Sections, tracks: &[Track]) -> Self {
        let listed = keys_of(sections);
        self.unlisted.retain(|key, found| found.state == MrState::Merged || !listed.contains(key));
        let members = self.records.mrs();
        let shown = tracks.iter().flat_map(|track| &track.steps).flat_map(super::Step::open_mrs).map(|mr| (mr.key(), mr));
        let left: Vec<(MrKey, &QueueMr)> = shown.filter(|(key, _)| members.contains(key) && !listed.contains(key)).collect();
        for (key, mr) in left {
            self.unlisted.entry(key).or_insert_with(|| FoundMr { mr: mr.clone(), state: MrState::Open });
        }
        self
    }

    /// The MRs of tracks that `sections` does not list. When the project's open MRs did not load, none is asked about.
    pub(crate) fn unlisted(&self, sections: &Sections) -> Unlisted {
        let last_listed = self.unlisted.values().filter(|found| found.state == MrState::Open).cloned().collect();
        if sections.lacks_open {
            return Unlisted { to_ask: vec![], last_listed };
        }
        let listed = keys_of(sections);
        let is_settled = |key: &MrKey| self.state_of(key).is_some_and(MrState::is_finished);
        let to_ask: BTreeSet<&MrKey> = self.records.mrs().into_iter().filter(|key| !listed.contains(key) && !is_settled(key)).collect();
        Unlisted { to_ask: to_ask.into_iter().cloned().collect(), last_listed }
    }

    /// What `tracks`, built from the fresh queue `sections`, `plans` and this memory, change in the records `today`; `None` when
    /// nothing.
    pub(in crate::track) fn new_sighting(
        &self,
        tracks: &[Track],
        sections: &Sections,
        plans: Option<&Plans>,
        today: NaiveDate,
    ) -> Option<Sighting> {
        self.sighting(tracks.iter(), alone_in(sections, tracks), sections, plans, today)
    }

    /// `new_sighting` of the tracks no record has an MR of.
    pub(in crate::track) fn sighting_of_new(
        &self,
        tracks: &[Track],
        sections: &Sections,
        plans: Option<&Plans>,
        today: NaiveDate,
    ) -> Option<Sighting> {
        let known = self.records.mrs();
        let new = tracks.iter().filter(|track| !track.every_mr().any(|mr| known.contains(&mr.key())));
        self.sighting(new, alone_in(sections, tracks), sections, plans, today)
    }

    fn sighting<'t>(
        &self,
        tracks: impl Iterator<Item = &'t Track>,
        alone: BTreeSet<MrKey>,
        sections: &Sections,
        plans: Option<&Plans>,
        today: NaiveDate,
    ) -> Option<Sighting> {
        let has_mrs = |record: &Record| !record.members.is_empty();
        let memory = self.with_plans_moved(plans);
        let seen = tracks.map(|track| Record::of_track(track, memory.dates_of(track, today))).filter(has_mrs).collect();
        let sighting = Sighting {
            shown: Shown { tracks: seen, plans: plans.map(Plans::signatures), alone },
            closed: self.unlisted.values().filter(|found| found.state == MrState::Closed).map(|found| found.mr.key()).collect(),
            unlinked: self.unlinked_in(sections),
            seen_on: today,
        };
        (self.records.clone().with_sighting(&sighting) != self.records).then_some(sighting)
    }

    fn unlinked_in(&self, sections: &Sections) -> BTreeSet<MrKey> {
        let listed: HashMap<MrKey, &QueueMr> = sections.all().map(|mr| (mr.key(), mr)).collect();
        let no_longer_builds_on_it = |(_, member): &(&TrackId, &RecordedMr)| {
            let both = listed.get(&member.mr).zip(member.builds_on.as_ref().and_then(|below| listed.get(below)));
            both.is_some_and(|(mr, below)| mr.target_branch != below.source_branch)
        };
        self.records.members().filter(no_longer_builds_on_it).map(|(_, member)| member.mr.clone()).collect()
    }

    pub(in crate::track) fn refusals(&self, plans: &Plans) -> Refusals<'_> {
        Refusals::new(self.records.choices(), plans)
    }

    /// What the reader chose of `mr` in `track`.
    pub(crate) fn choice_of(&self, track: &TrackId, mr: &MrKey) -> Option<&Choice> {
        self.records.0.iter().find(|record| record.id == *track)?.choices.of_mr(mr)
    }

    /// Whether the choices of the reader are of the same tracks in `other`: a plan whose file moved takes them along.
    pub(in crate::track) fn has_choices_of(&self, other: &Self) -> bool {
        self.records.choices() == other.records.choices()
    }

    /// Where an MR of a track that left the queue stands, as far as revu knows.
    pub(crate) fn state_of(&self, key: &MrKey) -> Option<MrState> {
        self.unlisted.get(key).map(|found| found.state)
    }
}

/// `known` with each of `answers` in the place of the one before it, but a merged MR stays merged: a slow answer may be older.
pub(crate) fn with_answers(mut known: BTreeMap<MrKey, FoundMr>, answers: Vec<FoundMr>) -> BTreeMap<MrKey, FoundMr> {
    for answer in answers {
        let key = answer.mr.key();
        let is_older = answer.state != MrState::Merged && known.get(&key).is_some_and(|known| known.state == MrState::Merged);
        if !is_older {
            known.insert(key, answer);
        }
    }
    known
}

/// The MRs `sections` lists in none of `tracks`.
fn alone_in(sections: &Sections, tracks: &[Track]) -> BTreeSet<MrKey> {
    let in_tracks: HashSet<MrKey> = tracks.iter().flat_map(Track::every_mr).map(QueueMr::key).collect();
    sections.all().map(QueueMr::key).filter(|mr| !in_tracks.contains(mr)).collect()
}

fn keys_of(sections: &Sections) -> HashSet<MrKey> {
    sections.all().map(QueueMr::key).collect()
}

/// Every MR tracks are made of: those the queue lists, and those of a track that left it.
pub(super) struct Pool<'a> {
    pub(super) rows: Vec<&'a QueueMr>,
    pub(super) history: History<'a>,
}

/// How many MRs merged one into the other are followed: a circle ends there.
const MOST_MERGED_DOWN: usize = 100;

/// The MR of each branch, in every project and track, so what merged into a branch still in review is known.
pub(super) struct Branches<'a> {
    by_source: HashMap<(&'a Where, &'a ProjectPath, &'a str), &'a QueueMr>,
    by_key: HashMap<MrKey, &'a QueueMr>,
    history: &'a History<'a>,
}

impl<'a> Branches<'a> {
    pub(super) fn new(rows: &[&'a QueueMr], history: &'a History<'a>) -> Self {
        let is_of_an_mr = |mr: &&&QueueMr| !is_long_lived(mr) && mr.source_branch != mr.target_branch;
        let of_mrs = rows.iter().filter(is_of_an_mr);
        Self {
            by_source: of_mrs.map(|mr| ((&mr.host, &mr.project, mr.source_branch.as_str()), *mr)).collect(),
            by_key: rows.iter().map(|mr| (mr.key(), *mr)).collect(),
            history,
        }
    }

    /// Whether the branch `mr` targets, or the one that branch's MR targets, is of an MR still open.
    pub(super) fn is_below_an_open_one(&self, mr: &QueueMr) -> bool {
        let below = |mr: &QueueMr| self.below(mr);
        std::iter::successors(below(mr), |mr| below(mr)).take(MOST_MERGED_DOWN).any(|mr| !self.history.is_merged(mr))
    }

    /// Whether the open `mr` targets the branch of an MR that merged, and that no open one took over.
    pub(super) fn has_merged_target(&self, mr: &QueueMr) -> bool {
        self.below(mr).is_some_and(|low| self.history.is_merged(low))
    }

    /// The MR of the branch `mr` targets. A merged one stays on the one it was on once that merged too, as another MR may have
    /// its branch by now.
    fn below(&self, mr: &QueueMr) -> Option<&'a QueueMr> {
        let was_on = self.history.built_on.get(&mr.key()).filter(|_| self.history.is_merged(mr)).and_then(|low| self.by_key.get(*low));
        let still = was_on.filter(|low| !is_long_lived(low) && (self.history.is_merged(low) || low.source_branch == mr.target_branch));
        still.or_else(|| self.by_source.get(&(&mr.host, &mr.project, mr.target_branch.as_str()))).copied()
    }
}

/// What the rows do not say of each other: the state of those the queue does not list, and what each was built on.
#[derive(Default)]
pub(super) struct History<'a> {
    unlisted: HashMap<&'a MrKey, MrState>,
    /// The MR each one built on when its track was last seen.
    built_on: HashMap<&'a MrKey, &'a MrKey>,
    choices: HashMap<&'a TrackId, &'a Choices>,
    former_paths: HashMap<&'a TrackId, &'a BTreeSet<String>>,
}

impl<'a> Pool<'a> {
    /// The rows the queue does not list come first, so an open MR that took over a branch name is the one it leads to.
    pub(super) fn new(sections: &'a Sections, memory: &'a Memory) -> Self {
        let (members, listed) = (memory.records.mrs(), keys_of(sections));
        let shows = |(key, found): &(&MrKey, &FoundMr)| {
            members.contains(key)
                && match found.state {
                    MrState::Merged => true,
                    MrState::Open => !listed.contains(*key),
                    MrState::Closed => false,
                }
        };
        let left: Vec<(&MrKey, &FoundMr)> = memory.unlisted.iter().filter(shows).collect();
        let unlisted: HashMap<&MrKey, MrState> = left.iter().map(|(key, found)| (*key, found.state)).collect();
        let mut taken = HashSet::new();
        let open = sections.all().filter(|mr| !unlisted.contains_key(&mr.key()) && taken.insert(mr.key()));
        let rows = left.iter().map(|(_, found)| &found.mr).chain(open).collect();
        let built_on = memory.records.members().filter_map(|(_, member)| Some((&member.mr, member.builds_on.as_ref()?))).collect();
        let former_paths = memory.records.0.iter().map(|record| (&record.id, &record.former_paths)).collect();
        Self { rows, history: History { unlisted, built_on, choices: memory.records.choices(), former_paths } }
    }
}

impl<'a> History<'a> {
    pub(super) fn former_paths_of(&self, track: &TrackId) -> impl Iterator<Item = &'a str> + use<'a> {
        self.former_paths.get(track).copied().into_iter().flatten().map(String::as_str)
    }
}

impl History<'_> {
    pub(super) fn state_of(&self, mr: &QueueMr) -> MrState {
        self.unlisted.get(&mr.key()).copied().unwrap_or(MrState::Open)
    }

    pub(super) fn is_merged(&self, mr: &QueueMr) -> bool {
        self.state_of(mr) == MrState::Merged
    }

    pub(super) fn choices_of(&self, track: &TrackId) -> Option<&Choices> {
        self.choices.get(track).copied()
    }

    pub(super) fn refusals(&self, plans: &Plans) -> Refusals<'_> {
        Refusals::new(self.choices.clone(), plans)
    }

    /// Each MR the reader put in `track`, with its step.
    pub(super) fn added_to(&self, track: &TrackId) -> impl Iterator<Item = (&MrKey, &StepId)> {
        self.choices_of(track).into_iter().flat_map(Choices::added)
    }

    /// For each of `rows`, the one it builds on: the one whose branch it targets, else the one it was on, once that left
    /// the queue. A merged MR stays on the one it was on, as another MR may have its branch by now.
    pub(super) fn parents(&self, rows: &[&QueueMr]) -> Vec<Option<usize>> {
        let places: HashMap<MrKey, usize> = rows.iter().enumerate().map(|(at, mr)| (mr.key(), at)).collect();
        let built_on =
            |mr: &QueueMr| self.built_on.get(&mr.key()).filter(|below| self.is_merged(mr) || self.unlisted.contains_key(*below)).copied();
        let targeted = super::stack::parents(rows);
        let below = |(mr, targeted): (&&QueueMr, Option<usize>)| {
            targeted.filter(|_| !self.is_merged(mr)).or_else(|| places.get(built_on(mr)?).copied())
        };
        rows.iter().zip(targeted).map(below).collect()
    }
}

#[cfg(test)]
mod tests;

//! Which MRs each track has, kept in the cache: the queue lists only open MRs, so without this a merged one would drop out
//! of its track and its step would not show as merged.
use super::dates::Dates;
use super::words::{Edit, Words};
use super::{Member, Plans, Track, TrackId};
use crate::forge::{FoundMr, MrKey, MrState, QueueMr, Sections};
use chrono::NaiveDate;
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
struct Record {
    id: TrackId,
    members: Vec<RecordedMr>,
    #[serde(flatten)]
    words: Words,
    #[serde(flatten)]
    dates: Dates,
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
    tracks: Vec<Record>,
    closed: BTreeSet<MrKey>,
    /// The plans were read: a stack that holds an MR of a plan's record took it from that plan. Else the MRs of a plan only
    /// show as a stack for want of it.
    has_plans: bool,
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

impl Record {
    fn of_track(track: &Track, dates: Dates) -> Self {
        let member = |of_track: &Member| RecordedMr { mr: of_track.mr.key(), builds_on: of_track.builds_on.clone() };
        let members: BTreeMap<MrKey, RecordedMr> =
            track.steps.iter().flat_map(|step| &step.mrs).map(member).map(|member| (member.mr.clone(), member)).collect();
        Self { id: track.id.clone(), members: capped(members.into_values().collect()), words: Words::default(), dates }
    }

    /// A plan's record keeps the reader's words with no MR; a stack with none gave them to the track that has its MRs.
    fn is_kept(&self) -> bool {
        !self.members.is_empty() || !(self.words.is_empty() || self.id.is_stack())
    }

    /// The id its MRs are kept under: that of the plan that has one of them in `planned`, else its own.
    fn id_to_keep_under<'a>(&'a self, planned: &HashMap<&MrKey, &'a TrackId>) -> &'a TrackId {
        let plan = self.id.is_stack().then(|| self.members.iter().find_map(|member| planned.get(&member.mr))).flatten();
        plan.copied().unwrap_or(&self.id)
    }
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
        self.without_links_of(&sighting.unlinked).with_tracks_of(sighting)
    }

    fn without_links_of(mut self, mrs: &BTreeSet<MrKey>) -> Self {
        for member in self.0.iter_mut().flat_map(|record| &mut record.members).filter(|member| mrs.contains(&member.mr)) {
            member.builds_on = None;
        }
        self
    }

    fn with_tracks_of(self, sighting: &Sighting) -> Self {
        let of_plan = |id: &TrackId| !sighting.has_plans && !id.is_stack();
        let planned: HashMap<&MrKey, &TrackId> =
            self.members().filter(|(id, _)| of_plan(id)).map(|(id, member)| (&member.mr, id)).collect();
        let built_on: HashMap<&MrKey, &MrKey> =
            self.members().filter_map(|(_, member)| Some((&member.mr, member.builds_on.as_ref()?))).collect();
        let builds_on = |member: &RecordedMr| member.builds_on.as_ref().or_else(|| built_on.get(&member.mr).copied()).cloned();
        let seen: HashMap<&MrKey, (&TrackId, RecordedMr)> = sighting
            .tracks
            .iter()
            .flat_map(|track| {
                let id = track.id_to_keep_under(&planned);
                track.members.iter().map(move |member| (id, member))
            })
            .map(|(id, member)| (&member.mr, (id, RecordedMr { mr: member.mr.clone(), builds_on: builds_on(member) })))
            .collect();
        let stays = |member: &RecordedMr| !seen.contains_key(&member.mr) && !sighting.closed.contains(&member.mr);
        let kept = self.members().filter(|(_, member)| stays(member)).map(|(id, member)| (id, member.clone()));
        let mut members: BTreeMap<TrackId, BTreeMap<MrKey, RecordedMr>> =
            self.0.iter().map(|record| (record.id.clone(), BTreeMap::new())).collect();
        for (id, member) in kept.chain(seen.values().cloned()) {
            members.entry(id.clone()).or_default().insert(member.mr.clone(), member);
        }
        let ids_seen: HashSet<&TrackId> = sighting.tracks.iter().map(|track| track.id_to_keep_under(&planned)).collect();
        let words = self.words_after(&ids_seen, |mr| seen.get(mr).map(|(id, _)| *id));
        let dates = self.dates_after(sighting, &planned);
        let record = |(id, mrs): (TrackId, BTreeMap<MrKey, RecordedMr>)| Record {
            members: capped(mrs.into_values().collect()),
            words: words.get(&id).cloned().unwrap_or_default(),
            dates: dates.get(&id).copied().unwrap_or_default().dated(sighting.seen_on),
            id,
        };
        Self(members.into_iter().map(record).filter(Record::is_kept).collect())
    }

    /// The reader's words by track: a stack that is no more hands them to the track that has its MRs now, a plan or the same
    /// stack on another base; both parts of one cut in two get them. `ids_seen` are the tracks there are now, and `id_now` the
    /// one that has an MR.
    fn words_after<'a>(
        &'a self,
        ids_seen: &HashSet<&TrackId>,
        id_now: impl Fn(&MrKey) -> Option<&'a TrackId>,
    ) -> HashMap<&'a TrackId, Words> {
        let mut words: HashMap<&TrackId, Words> = self.0.iter().map(|record| (&record.id, record.words.clone())).collect();
        let heirs: BTreeSet<(&TrackId, &TrackId)> = self
            .members()
            .filter(|(from, _)| from.is_stack() && !ids_seen.contains(from))
            .filter_map(|(from, member)| Some((from, id_now(&member.mr).filter(|to| *to != from)?)))
            .collect();
        for (from, to) in &heirs {
            let own = words.remove(to).unwrap_or_default();
            words.insert(to, own.or(&self.words_under(from)));
        }
        for (from, _) in heirs {
            words.remove(from);
        }
        words
    }

    /// The dates by track. A plan's record takes no end from the stack its MRs show as while the plans are not read.
    fn dates_after<'a>(&'a self, sighting: &'a Sighting, planned: &HashMap<&MrKey, &'a TrackId>) -> HashMap<&'a TrackId, Dates> {
        let mut dates: HashMap<&TrackId, Dates> = self.0.iter().map(|record| (&record.id, record.dates)).collect();
        for track in &sighting.tracks {
            let id = track.id_to_keep_under(planned);
            let known = dates.get(id).copied().unwrap_or_default();
            dates.insert(id, if *id == track.id { known.then_seen(track.dates) } else { known.touched_with(track.dates) });
        }
        dates
    }

    /// The field goes to the record of its track, else to the one that has an MR of it, else to a new one.
    pub(crate) fn with_edit(self, edit: &Edit) -> Self {
        let is_its_own = |record: &&Record| record.id == edit.track;
        let has_its_mr = |record: &&Record| record.members.iter().any(|member| edit.members.contains(&member.mr));
        let found = self.0.iter().find(is_its_own).or_else(|| self.0.iter().find(has_its_mr)).cloned();
        let its_mrs = || edit.members.iter().map(|mr| RecordedMr { mr: mr.clone(), builds_on: None }).collect();
        let record = found.unwrap_or_else(|| Record {
            id: edit.track.clone(),
            members: capped(its_mrs()),
            words: Words::default(),
            dates: Dates::default(),
        });
        let (words, dates) = (record.words.with(edit.field, edit.text.clone()), record.dates.touched(edit.written_on));
        let edited = Record { words, dates, ..record };
        let others = self.0.into_iter().filter(|record| record.id != edited.id).map(|record| (record.id.clone(), record));
        let records: BTreeMap<TrackId, Record> = others.chain([(edited.id.clone(), edited.clone())]).collect();
        Self(records.into_values().filter(Record::is_kept).collect())
    }

    /// Without the finished stacks nobody touched for long, nor any track nobody touched for very long.
    pub(crate) fn without_old(self, today: NaiveDate) -> Self {
        let is_old = |record: &Record| {
            record.dates.is_forgotten(today)
                || (record.id.is_stack() && record.dates.finished_long_ago(today) && record.dates.is_idle(today))
        };
        let dated = self.0.into_iter().map(|record| Record { dates: record.dates.dated(today), ..record });
        Self(dated.filter(|record| !is_old(record)).collect())
    }

    fn dates_under(&self, id: &TrackId) -> Dates {
        self.0.iter().find(|record| record.id == *id).map(|record| record.dates).unwrap_or_default()
    }

    /// The last day a record with an MR of `track` finished; `None` when an MR of it is in no finished one.
    fn finish_of(&self, track: &Track) -> Option<NaiveDate> {
        let holder = |mr: &MrKey| self.0.iter().find(|record| record.members.iter().any(|member| member.mr == *mr));
        let finishes: Option<Vec<NaiveDate>> =
            track.steps.iter().flat_map(super::Step::every_mr).map(|mr| holder(&mr.key())?.dates.finished_on()).collect();
        finishes?.into_iter().max()
    }

    fn words_under(&self, id: &TrackId) -> Words {
        self.0.iter().find(|record| record.id == *id).map(|record| record.words.clone()).unwrap_or_default()
    }

    /// Every MR of every track, with the id of its track.
    fn members(&self) -> impl Iterator<Item = (&TrackId, &RecordedMr)> {
        self.0.iter().flat_map(|record| record.members.iter().map(move |member| (&record.id, member)))
    }

    pub(crate) fn mrs(&self) -> HashSet<&MrKey> {
        self.members().map(|(_, member)| &member.mr).collect()
    }
}

impl Memory {
    pub(crate) fn new(records: Records, unlisted: Vec<FoundMr>) -> Self {
        Self::default().with_records(records).with_found(unlisted)
    }

    fn with_records(self, records: Records) -> Self {
        Self { records, ..self }
    }

    pub(crate) fn with_sighting(self, sighting: &Sighting) -> Self {
        let records = self.records.clone().with_sighting(sighting);
        self.with_records(records)
    }

    pub(crate) fn with_edit(self, edit: &Edit) -> Self {
        let records = self.records.clone().with_edit(edit);
        self.with_records(records)
    }

    /// `tracks` under the names and with the descriptions the reader gave them, as `words_after` will hand them over: a track
    /// also gets those of the stacks its MRs were in, and a stack those of the plan it is in while the plans are not read.
    pub(super) fn reworded(&self, tracks: Vec<Track>, plans: Option<&Plans>) -> Vec<Track> {
        let by_id: HashMap<&TrackId, &Words> = self.records.0.iter().map(|record| (&record.id, &record.words)).collect();
        let shown: HashSet<&TrackId> = tracks.iter().map(|track| &track.id).collect();
        let lends = |id: &TrackId| (id.is_stack() || plans.is_none()) && !shown.contains(id);
        let lender_of: HashMap<&MrKey, &TrackId> =
            self.records.members().filter(|(id, _)| lends(id)).map(|(id, member)| (&member.mr, id)).collect();
        let words = |track: &Track| {
            let its_mrs = track.steps.iter().flat_map(super::Step::every_mr);
            let lenders: BTreeSet<&TrackId> = its_mrs.filter_map(|mr| lender_of.get(&mr.key()).copied()).collect();
            let own = by_id.get(&track.id).copied().cloned().unwrap_or_default();
            lenders.into_iter().filter_map(|id| by_id.get(id)).fold(own, |words, lent| words.or(lent))
        };
        tracks.into_iter().map(|track| words(&track).over(track)).collect()
    }

    /// The ones of `tracks` to show: without those that finished a while ago, nor those with no open MR that nobody touched
    /// for long, unless I changed their plan lately. `new_sighting` needs them all, so they are left out after it.
    pub(crate) fn without_past(&self, tracks: Vec<Track>, plans: Option<&Plans>, today: NaiveDate) -> Vec<Track> {
        let changed_by_me = plans.map(Plans::changed_by_me_lately).unwrap_or_default();
        let is_past = |track: &Track| {
            let dates = self.dates_of(track, today);
            dates.finished_long_ago(today) || (dates.is_idle(today) && !changed_by_me.contains(&track.id))
        };
        tracks.into_iter().filter(|track| !is_past(track)).collect()
    }

    /// A track under a new id finished when the ones that had its MRs did: those of a plan show as a stack while the plans
    /// are not read, or once its file is gone.
    fn dates_of(&self, track: &Track, today: NaiveDate) -> Dates {
        let known = self.records.dates_under(&track.id);
        known.or_finished(|| self.records.finish_of(track)).then_seen(Dates::of_track(track, today))
    }

    /// What the forge answered on the MRs of `unlisted_to_ask`.
    pub(crate) fn with_found(mut self, found: Vec<FoundMr>) -> Self {
        self.unlisted = with_answers(self.unlisted, found);
        self
    }

    /// The memory once `sections` landed over `tracks`: an MR it lists is open, whatever the forge said before, unless it
    /// merged; one that left it stays as `tracks` show it until the forge says where it stands.
    pub(crate) fn after_queue(mut self, sections: &Sections, tracks: &[Track]) -> Self {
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

    /// The MRs of tracks to ask the forge about: not in `sections`, and not known to be merged or closed. None when the
    /// project's open MRs did not load.
    pub(crate) fn unlisted_to_ask(&self, sections: &Sections) -> Vec<MrKey> {
        if sections.lacks_open {
            return vec![];
        }
        let listed = keys_of(sections);
        let is_settled = |key: &MrKey| self.state_of(key).is_some_and(MrState::is_finished);
        let to_ask: BTreeSet<&MrKey> = self.records.mrs().into_iter().filter(|key| !listed.contains(key) && !is_settled(key)).collect();
        to_ask.into_iter().cloned().collect()
    }

    /// What `tracks`, built from the fresh queue `sections`, `plans` and this memory, change in the records `today`; `None` when
    /// nothing.
    pub(crate) fn new_sighting(&self, tracks: &[Track], sections: &Sections, plans: Option<&Plans>, today: NaiveDate) -> Option<Sighting> {
        let has_mrs = |record: &Record| !record.members.is_empty();
        let sighting = Sighting {
            tracks: tracks.iter().map(|track| Record::of_track(track, self.dates_of(track, today))).filter(has_mrs).collect(),
            closed: self.unlisted.values().filter(|found| found.state == MrState::Closed).map(|found| found.mr.key()).collect(),
            has_plans: plans.is_some(),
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

fn keys_of(sections: &Sections) -> HashSet<MrKey> {
    sections.all().map(QueueMr::key).collect()
}

/// Every MR tracks are made of: those the queue lists, and those of a track that left it.
pub(super) struct Pool<'a> {
    pub(super) rows: Vec<&'a QueueMr>,
    pub(super) history: History<'a>,
}

/// What the rows do not say of each other: the state of those the queue does not list, and what each was built on.
#[derive(Default)]
pub(super) struct History<'a> {
    unlisted: HashMap<&'a MrKey, MrState>,
    /// The MR each one built on when its track was last seen.
    built_on: HashMap<&'a MrKey, &'a MrKey>,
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
        Self { rows, history: History { unlisted, built_on } }
    }
}

impl History<'_> {
    pub(super) fn state_of(&self, mr: &QueueMr) -> MrState {
        self.unlisted.get(&mr.key()).copied().unwrap_or(MrState::Open)
    }

    pub(super) fn is_merged(&self, mr: &QueueMr) -> bool {
        self.state_of(mr) == MrState::Merged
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
mod tests {
    use super::*;
    use crate::forge::{Hosts, Kind};
    use crate::track::fixture::{mr, today};
    use crate::track::{Drift, Plan, Plans, Stage, TrackField, TrackText, from_queue};

    const PATH: &str = "docs/plans/export-plan.md";

    fn plan() -> Plans {
        let plan = Plan::parse(PATH, "## Steps\n- [ ] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n").unwrap();
        Plans { project: "acme/widgets".into(), plans: vec![plan.with_my_change(true)] }
    }

    /// The MR of step A of `plan`, and the one of step B.
    fn of_plan() -> [QueueMr; 2] {
        [("A", 1), ("B", 2)].map(|(step, number)| QueueMr {
            description: format!("Plan: {PATH}#{step}"),
            ..mr(number, "nina", &format!("export-{number}"), "main")
        })
    }

    /// `!1`, and `!2` that builds on it.
    fn stack() -> [QueueMr; 2] {
        [mr(1, "nina", "pdf-1", "main"), mr(2, "nina", "pdf-2", "pdf-1")]
    }

    fn open(mrs: impl Into<Vec<QueueMr>>) -> Sections {
        Sections { mine: mrs.into(), ..Sections::default() }
    }

    fn found(mr: &QueueMr, state: MrState) -> FoundMr {
        FoundMr { mr: mr.clone(), state }
    }

    fn numbers(keys: &[MrKey]) -> Vec<u64> {
        keys.iter().map(|key| key.number).collect()
    }

    fn tracks(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<Track> {
        from_queue(sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), plans, memory)
    }

    /// The memory once `sections` landed, over no track, and the tracks were built.
    fn landed(memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
        landed_over(&[], memory, sections, plans)
    }

    fn landed_over(shown: &[Track], memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
        seen(memory.after_queue(sections, shown), sections, plans)
    }

    /// `memory` with the tracks built from it.
    fn seen(memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
        match memory.new_sighting(&tracks(&memory, sections, plans), sections, plans, today()) {
            Some(sighting) => memory.with_sighting(&sighting),
            None => memory,
        }
    }

    /// The ids of the tracks, each with its MRs.
    fn kept(memory: &Memory) -> Vec<(String, Vec<u64>)> {
        let numbers = |record: &Record| record.members.iter().map(|member| member.mr.number).collect();
        memory.records.0.iter().map(|record| (record.id.0.clone(), numbers(record))).collect()
    }

    fn stages(tracks: &[Track]) -> Vec<(String, Stage)> {
        tracks.iter().flat_map(|track| &track.steps).map(|step| (step.id.to_string(), step.stage)).collect()
    }

    #[test]
    fn a_stack_whose_base_merged_stays_one_track_under_the_same_id() {
        let [base, top] = stack();
        let before = landed(Memory::default(), &open(stack()), None);
        let left = open([QueueMr { target_branch: "main".into(), ..top }]);
        let memory = landed(before.with_found(vec![found(&base, MrState::Merged)]), &left, None);
        let found = tracks(&memory, &left, None);
        assert_eq!(stages(&found), [("!1".into(), Stage::Merged), ("!2".into(), Stage::InReview)]);
        assert_eq!((found[0].id.0.as_str(), found[0].progress().as_str()), ("acme/widgets!1", "1 of 2 merged"));
        assert_eq!(kept(&memory), [("acme/widgets!1".to_owned(), vec![1, 2])]);
    }

    #[test]
    fn a_step_whose_mr_merged_is_merged_though_the_plan_does_not_tick_it() {
        let [a, _] = of_plan();
        let before = landed(Memory::default(), &open([a.clone()]), Some(&plan()));
        let memory = before.with_found(vec![found(&a, MrState::Merged)]);
        let found = tracks(&memory, &open([]), Some(&plan()));
        assert_eq!(stages(&found), [("A".into(), Stage::Merged), ("B".into(), Stage::CanStart)]);
        assert_eq!((found[0].steps[0].drift, found[0].steps[1].drift), (Some(Drift::MergedNotTicked), None));
        assert_eq!(found[0].steps[0].next_mr().map(QueueMr::key), Some(a.key()), "it can still be opened");
    }

    #[test]
    fn only_the_mrs_of_tracks_that_left_are_asked_about() {
        let lone = mr(9, "nina", "fix", "main");
        let [base, top] = stack();
        let memory = landed(Memory::default(), &open([base, top.clone(), lone]), None);
        assert_eq!(numbers(&memory.unlisted_to_ask(&open([top]))), [1]);
    }

    #[test]
    fn a_merged_mr_is_asked_about_once_and_an_open_one_past_the_end_of_the_queue_each_time() {
        let [base, top] = stack();
        let memory = landed(Memory::default(), &open(stack()), None);
        let memory = memory.with_found(vec![found(&base, MrState::Merged), found(&top, MrState::Open)]);
        assert_eq!(numbers(&memory.unlisted_to_ask(&open([]))), [2]);
        assert_eq!(stages(&tracks(&memory, &open([]), None)), [("!1".into(), Stage::Merged), ("!2".into(), Stage::InReview)]);
    }

    #[test]
    fn no_mr_left_a_queue_whose_open_mrs_did_not_load() {
        let memory = landed(Memory::default(), &open(stack()), None);
        assert_eq!(memory.unlisted_to_ask(&Sections { lacks_open: true, ..open([]) }), []);
    }

    #[test]
    fn a_stack_shows_as_before_until_the_forge_says_where_its_mr_went() {
        let [base, top] = stack();
        let sections = open(stack());
        let before = landed(Memory::default(), &sections, None);
        let left = open([QueueMr { target_branch: "main".into(), ..top }]);
        let shown = tracks(&before, &sections, None);
        let after = landed_over(&shown, before.clone(), &left, None);
        assert_eq!((kept(&after), numbers(&after.unlisted_to_ask(&left))), (kept(&before), vec![1]));
        assert_eq!(stages(&tracks(&after, &left, None)), stages(&shown));
        let answered = seen(after.with_found(vec![found(&base, MrState::Merged)]), &left, None);
        assert_eq!((kept(&answered), stages(&tracks(&answered, &left, None))[0].1), (kept(&before), Stage::Merged));
    }

    #[test]
    fn a_stack_cut_in_two_while_its_base_was_unknown_is_one_again_once_it_is() {
        let [base, top] = stack();
        let more = mr(3, "nina", "pdf-3", "pdf-2");
        let before = landed(Memory::default(), &open([base.clone(), top.clone(), more.clone()]), None);
        let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
        let cut = landed(before, &left, None);
        assert_eq!(kept(&cut), [("acme/widgets!1".to_owned(), vec![1]), ("acme/widgets!2".to_owned(), vec![2, 3])]);
        let whole = seen(cut.with_found(vec![found(&base, MrState::Merged)]), &left, None);
        assert_eq!(kept(&whole), [("acme/widgets!1".to_owned(), vec![1, 2, 3])]);
    }

    #[test]
    fn a_closed_mr_leaves_its_track() {
        let [base, top] = stack();
        let left = open([base]);
        let memory = landed(Memory::default(), &open(stack()), None).with_found(vec![found(&top, MrState::Closed)]);
        let memory = seen(memory, &left, None);
        assert_eq!((kept(&memory), tracks(&memory, &left, None)), (vec![("acme/widgets!1".to_owned(), vec![1])], vec![]));
    }

    #[test]
    fn a_plan_keeps_an_mr_seen_while_the_plans_were_not_read() {
        let sections = open([of_plan()[0].clone()]);
        let planned = landed(Memory::default(), &sections, Some(&plan()));
        assert_eq!(kept(&landed(planned.clone(), &sections, None)), kept(&planned));
    }

    #[test]
    fn an_mr_that_leaves_a_plan_for_a_stack_goes_to_the_record_of_the_stack() {
        let [a, _] = of_plan();
        let planned = landed(Memory::default(), &open([a.clone()]), Some(&plan()));
        let above = mr(5, "nina", "more", "export-1");
        let memory = landed(planned, &open([QueueMr { description: String::new(), ..a }, above]), Some(&plan()));
        assert_eq!(kept(&memory), [("acme/widgets!1".to_owned(), vec![1, 5])]);
    }

    #[test]
    fn a_branch_name_used_again_does_not_rewrite_a_merged_stack() {
        let merged = stack().map(|mr| found(&mr, MrState::Merged));
        let merged = landed(Memory::default(), &open(stack()), None).with_found(merged.into());
        let sections = open([mr(50, "nina", "pdf-1", "main")]);
        let memory = seen(merged, &sections, None);
        let found = tracks(&memory, &sections, None);
        assert_eq!((found.len(), found[0].id.0.as_str()), (1, "acme/widgets!1"));
        assert_eq!(memory.new_sighting(&found, &sections, None, today()), None);
    }

    #[test]
    fn an_mr_reopened_is_open_again() {
        let [_, top] = stack();
        let before = landed(Memory::default(), &open(stack()), None);
        let memory = landed(before.with_found(vec![found(&top, MrState::Closed)]), &open(stack()), None);
        assert_eq!((memory.state_of(&top.key()), kept(&memory)), (None, vec![("acme/widgets!1".to_owned(), vec![1, 2])]));
    }

    #[test]
    fn the_same_queue_again_adds_nothing() {
        let sections = open(stack());
        let memory = landed(Memory::default(), &sections, None);
        assert_eq!(memory.new_sighting(&tracks(&memory, &sections, None), &sections, None, today()), None);
    }

    #[test]
    fn a_sighting_taken_twice_changes_nothing_and_keeps_what_another_revu_wrote() {
        let elsewhere = [mr(7, "lea", "sync-1", "main"), mr(8, "lea", "sync-2", "sync-1")];
        let theirs = landed(Memory::default(), &open(elsewhere), None).records;
        let sections = open(stack());
        let sighting = Memory::default().new_sighting(&tracks(&Memory::default(), &sections, None), &sections, None, today()).unwrap();
        let once = theirs.with_sighting(&sighting);
        let ids: Vec<String> = once.0.iter().map(|record| record.id.0.clone()).collect();
        assert_eq!(ids, ["acme/widgets!1", "acme/widgets!7"]);
        assert_eq!(once.clone().with_sighting(&sighting), once);
    }

    #[test]
    fn a_plan_keeps_its_mrs_while_the_plans_are_not_read_yet() {
        let [a, b] = of_plan();
        let stacked = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
        let planned = landed(Memory::default(), &stacked, Some(&plan()));
        assert_eq!(kept(&planned), [(format!("acme/widgets:{PATH}"), vec![1, 2])]);
        assert_eq!(kept(&landed(planned.clone(), &stacked, None)), kept(&planned));
    }

    #[test]
    fn a_stack_that_joins_a_plan_leaves_no_record_behind() {
        let [a, b] = of_plan();
        let stacked = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
        let memory = landed(landed(Memory::default(), &stacked, None), &stacked, Some(&plan()));
        assert_eq!(kept(&memory), [(format!("acme/widgets:{PATH}"), vec![1, 2])]);
    }

    fn renamed(memory: Memory, sections: &Sections, plans: Option<&Plans>, name: &str) -> Memory {
        let edit = Edit::of_track(&tracks(&memory, sections, plans)[0], TrackField::Name, TrackText::parse(name), today());
        memory.with_edit(&edit)
    }

    fn names(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<String> {
        tracks(memory, sections, plans).into_iter().map(|track| track.name).collect()
    }

    #[test]
    fn the_name_the_reader_gave_goes_over_the_plans_and_emptying_it_gives_that_back() {
        let sections = open(of_plan());
        let named = renamed(landed(Memory::default(), &sections, Some(&plan())), &sections, Some(&plan()), "Mine");
        assert_eq!(names(&named, &sections, Some(&plan())), ["Mine"]);
        let emptied = renamed(named, &sections, Some(&plan()), " ");
        assert_eq!(names(&emptied, &sections, Some(&plan())), names(&Memory::default(), &sections, Some(&plan())));
    }

    #[test]
    fn a_plan_with_no_mr_keeps_the_name_the_reader_gave_it() {
        let named = renamed(Memory::default(), &open([]), Some(&plan()), "Mine");
        assert_eq!(names(&landed(named, &open([]), Some(&plan())), &open([]), Some(&plan())), ["Mine"]);
    }

    #[test]
    fn a_stack_that_joins_a_plan_brings_the_name_the_reader_gave_it() {
        let [a, b] = of_plan();
        let sections = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
        let named = renamed(landed(Memory::default(), &sections, None), &sections, None, "Mine");
        assert_eq!(names(&named, &sections, Some(&plan())), ["Mine"], "at once");
        let planned = landed(named, &sections, Some(&plan()));
        assert_eq!(names(&planned, &sections, Some(&plan())), ["Mine"], "and once saved");
        assert_eq!(names(&planned, &sections, None), ["Mine"], "and before the plans are read again");
    }

    #[test]
    fn a_name_of_the_plans_own_stays_over_the_one_of_a_stack_that_joins_it() {
        let [a, b] = of_plan();
        let sections = open([a, QueueMr { target_branch: "export-1".into(), ..b }]);
        let of_stack = renamed(landed(Memory::default(), &sections, None), &sections, None, "Stack");
        let of_plan = renamed(of_stack, &open([]), Some(&plan()), "Plan");
        assert_eq!(names(&landed(of_plan, &sections, Some(&plan())), &sections, Some(&plan())), ["Plan"]);
    }

    #[test]
    fn a_stack_whose_base_closed_keeps_its_name() {
        let [base, top] = stack();
        let more = mr(3, "nina", "pdf-3", "pdf-2");
        let sections = open([base.clone(), top.clone(), more.clone()]);
        let named = renamed(landed(Memory::default(), &sections, None), &sections, None, "Mine");
        let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
        let memory = seen(named.with_found(vec![found(&base, MrState::Closed)]), &left, None);
        assert_eq!(
            (names(&memory, &left, None), kept(&memory)),
            (vec!["Mine".to_owned()], vec![("acme/widgets!2".to_owned(), vec![2, 3])])
        );
    }

    #[test]
    fn a_stack_split_in_two_keeps_its_name_on_the_part_with_its_base() {
        let mrs = [
            mr(1, "nina", "pdf-1", "main"),
            mr(2, "nina", "pdf-2", "pdf-1"),
            mr(3, "nina", "pdf-3", "pdf-2"),
            mr(4, "nina", "pdf-4", "pdf-3"),
        ];
        let whole = open(mrs.clone());
        let named = renamed(landed(Memory::default(), &whole, None), &whole, None, "Mine");
        let [one, two, three, four] = mrs;
        let split = open([one, two, QueueMr { target_branch: "main".into(), ..three }, four]);
        let named_mine = |memory: &Memory| names(memory, &split, None).iter().filter(|name| *name == "Mine").count();
        assert_eq!((named_mine(&named), named_mine(&landed(named.clone(), &split, None))), (1, 1));
    }

    #[test]
    fn an_edit_finds_its_track_by_an_mr_when_its_id_changed_meanwhile() {
        let sections = open(stack());
        let memory = landed(Memory::default(), &sections, None);
        let track = Track { id: TrackId("acme/widgets!0".into()), ..tracks(&memory, &sections, None).remove(0) };
        let edited = memory.with_edit(&Edit::of_track(&track, TrackField::Name, TrackText::parse("Mine"), today()));
        assert_eq!((names(&edited, &sections, None), edited.records.0.len()), (vec!["Mine".to_owned()], 1));
    }

    #[test]
    fn a_track_past_the_most_mrs_it_keeps_forgets_the_oldest() {
        let member = |number: usize| RecordedMr { mr: MrKey::new("acme/widgets", number as u64), builds_on: None };
        let kept = capped((0..MOST_MEMBERS + 2).map(member).collect());
        assert_eq!((kept.len(), kept[0].mr.number), (MOST_MEMBERS, 2));
    }

    #[test]
    fn an_open_mr_that_took_over_the_branch_of_a_merged_one_carries_its_stack() {
        let [base, top] = stack();
        let before = landed(Memory::default(), &open(stack()), None).with_found(vec![found(&base, MrState::Merged)]);
        let again = QueueMr { number: 3, ..base };
        let steps = tracks(&before, &open([again, top]), None).remove(0).steps;
        assert_eq!(steps.iter().find(|step| step.id.to_string() == "!2").unwrap().needs[0].to_string(), "!3");
    }

    /// The tracks as the ids of their steps, each with its stage.
    fn shown(memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> Vec<Vec<(String, Stage)>> {
        tracks(memory, sections, plans).iter().map(|track| stages(std::slice::from_ref(track))).collect()
    }

    fn step(id: &str, stage: Stage) -> (String, Stage) {
        (id.to_owned(), stage)
    }

    #[test]
    fn an_mr_merged_into_its_open_parent_stays_in_review_with_it_until_that_one_merges() {
        let [base, top] = stack();
        let more = mr(3, "nina", "pdf-3", "pdf-1");
        let before =
            landed(Memory::default(), &open([base.clone(), top.clone(), QueueMr { target_branch: "pdf-2".into(), ..more.clone() }]), None);
        let left = open([base.clone(), more.clone()]);
        let memory = seen(before.with_found(vec![found(&top, MrState::Merged)]), &left, None);
        assert_eq!(shown(&memory, &left, None), [[step("!1", Stage::InReview), step("!2", Stage::InReview), step("!3", Stage::InReview)]]);
        let track = tracks(&memory, &left, None).remove(0);
        assert_eq!(track.reason(&track.steps[1]), "it merged into a branch whose MR is still open");
        let base_merged = open([QueueMr { target_branch: "main".into(), ..more }]);
        let memory = memory.with_found(vec![found(&base, MrState::Merged)]);
        assert_eq!(
            shown(&memory, &base_merged, None),
            [[step("!1", Stage::Merged), step("!2", Stage::Merged), step("!3", Stage::InReview)]]
        );
    }

    #[test]
    fn a_step_merged_into_an_open_one_frees_nothing_yet() {
        let plans = three_steps();
        let [a, b] = of_plan();
        let b = QueueMr { target_branch: "export-1".into(), ..b };
        let before = landed(Memory::default(), &open([a.clone(), b.clone()]), Some(&plans));
        let memory = before.with_found(vec![found(&b, MrState::Merged)]);
        let found = tracks(&memory, &open([a]), Some(&plans));
        assert_eq!(stages(&found), [step("A", Stage::InReview), step("B", Stage::InReview), step("C", Stage::Waits)]);
        assert_eq!(found[0].steps[1].drift, None, "the plan is right not to tick it");
    }

    #[test]
    fn an_open_mr_taken_off_its_parent_does_not_join_it_again_once_that_merges() {
        let [base, top] = stack();
        let apart = open([base.clone(), QueueMr { target_branch: "main".into(), ..top.clone() }]);
        let memory = landed(landed(Memory::default(), &open(stack()), None), &apart, None);
        assert_eq!(shown(&memory, &apart, None), Vec::<Vec<_>>::new());
        let left = open([QueueMr { target_branch: "main".into(), ..top }]);
        assert_eq!(shown(&memory.with_found(vec![found(&base, MrState::Merged)]), &left, None), Vec::<Vec<_>>::new());
    }

    #[test]
    fn an_old_answer_does_not_open_a_merged_mr_again() {
        let [base, _] = stack();
        let memory = Memory::default().with_found(vec![found(&base, MrState::Merged)]).with_found(vec![found(&base, MrState::Open)]);
        assert_eq!(memory.state_of(&base.key()), Some(MrState::Merged));
    }

    fn three_steps() -> Plans {
        let text = "## Steps\n- [ ] **A. Job.**\n- [ ] **B. Rows.** Needs A.\n- [ ] **C. Mail.** Needs B.\n";
        Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] }
    }

    #[test]
    fn a_step_merged_into_the_open_branch_of_someone_else_frees_nothing_yet() {
        let [a, b] = of_plan();
        let b = QueueMr { target_branch: "export-1".into(), author: "omar".into(), ..b };
        let before = landed(Memory::default(), &open([a.clone(), b.clone()]), Some(&three_steps()));
        let memory = before.with_found(vec![found(&b, MrState::Merged)]);
        let stages = stages(&tracks(&memory, &open([a]), Some(&three_steps())));
        assert_eq!(stages, [step("A", Stage::InReview), step("B", Stage::InReview), step("C", Stage::Waits)]);
    }

    #[test]
    fn a_step_does_not_wait_for_one_already_merged_into_its_own_branch() {
        let text = "## Steps\n- [ ] **A. Job.** Needs B.\n- [ ] **B. Rows.**\n";
        let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, text).unwrap()] };
        let [a, b] = of_plan();
        let a = QueueMr { merge_verdict: crate::forge::MergeVerdict::Mergeable, ..a };
        let b = QueueMr { target_branch: "export-1".into(), ..b };
        let before = landed(Memory::default(), &open([a.clone(), b.clone()]), Some(&plans));
        let memory = before.with_found(vec![found(&b, MrState::Merged)]);
        let track = tracks(&memory, &open([a]), Some(&plans)).remove(0);
        assert_eq!(track.waits_on_me().map(|waiting| waiting.step.id.to_string()).collect::<Vec<_>>(), ["A"]);
    }

    #[test]
    fn a_stack_under_a_plans_mr_hands_its_name_to_the_plan_while_the_plans_are_not_read() {
        let [one, two] = stack();
        let a = QueueMr { description: format!("Plan: {PATH}#A"), ..mr(3, "nina", "export-3", "main") };
        let apart = open([one.clone(), two.clone(), a.clone()]);
        let memory = landed(Memory::default(), &apart, Some(&plan()));
        let of_stack = tracks(&memory, &apart, Some(&plan())).into_iter().find(|track| track.plan.is_none()).unwrap();
        let named = memory.with_edit(&Edit::of_track(&of_stack, TrackField::Name, TrackText::parse("Mine"), today()));
        let joined = open([one, two, QueueMr { target_branch: "pdf-2".into(), ..a }]);
        assert_eq!(names(&landed(named, &joined, None), &joined, Some(&plan())), ["Mine"]);
    }

    #[test]
    fn a_name_given_while_a_stack_was_cut_in_two_stays_once_it_is_whole_again() {
        let [base, top] = stack();
        let more = mr(3, "nina", "pdf-3", "pdf-2");
        let whole = open([base.clone(), top.clone(), more.clone()]);
        let named = renamed(landed(Memory::default(), &whole, None), &whole, None, "Old");
        let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
        let cut = renamed(landed(named, &left, None), &left, None, "New");
        let whole_again = seen(cut.with_found(vec![found(&base, MrState::Merged)]), &left, None);
        assert_eq!(names(&whole_again, &left, None), ["New"]);
    }

    #[test]
    fn a_name_given_before_the_track_was_remembered_follows_its_mrs() {
        let [base, top] = stack();
        let more = mr(3, "nina", "pdf-3", "pdf-2");
        let named = renamed(Memory::default(), &open([base, top.clone(), more.clone()]), None, "Mine");
        let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
        assert_eq!(names(&landed(named, &left, None), &left, None), ["Mine"]);
    }

    fn days_later(days: i64) -> NaiveDate {
        today() + chrono::TimeDelta::days(days)
    }

    /// How many tracks show `days` later.
    fn shown_after(days: i64, memory: &Memory, sections: &Sections, plans: Option<&Plans>) -> usize {
        memory.without_past(tracks(memory, sections, plans), plans, days_later(days)).len()
    }

    /// `memory` once a queue was read `days` later.
    fn seen_after(days: i64, memory: Memory, sections: &Sections, plans: Option<&Plans>) -> Memory {
        let sighting = memory.new_sighting(&tracks(&memory, sections, plans), sections, plans, days_later(days));
        sighting.iter().fold(memory, Memory::with_sighting)
    }

    fn all_merged(mrs: [QueueMr; 2], plans: Option<&Plans>) -> Memory {
        let merged = mrs.clone().map(|mr| found(&mr, MrState::Merged));
        seen(landed(Memory::default(), &open(mrs), plans).with_found(merged.into()), &open([]), plans)
    }

    #[test]
    fn a_finished_stack_shows_for_seven_days_and_is_forgotten_after_thirty() {
        let memory = all_merged(stack(), None);
        assert_eq!((shown_after(6, &memory, &open([]), None), shown_after(7, &memory, &open([]), None)), (1, 0));
        assert_eq!(memory.records.clone().without_old(days_later(29)), memory.records);
        assert_eq!(memory.records.without_old(days_later(30)), Records::default());
    }

    #[test]
    fn a_finished_track_seen_again_later_still_counts_from_the_first_day() {
        let memory = all_merged(stack(), None);
        let again = tracks(&memory, &open([]), None);
        assert_eq!(memory.new_sighting(&again, &open([]), None, days_later(9)), None);
    }

    #[test]
    fn a_finished_stack_the_cache_dropped_comes_back_with_the_day_it_finished() {
        let memory = all_merged(stack(), None);
        let another = open([mr(8, "lea", "sync-1", "main"), mr(9, "lea", "sync-2", "sync-1")]);
        let sighting = memory.new_sighting(&tracks(&memory, &another, None), &another, None, days_later(9)).unwrap();
        let written = Records::default().with_sighting(&sighting);
        assert!(written.dates_under(&TrackId("acme/widgets!1".into())).finished_long_ago(days_later(9)));
    }

    #[test]
    fn a_finished_stack_with_a_new_mr_shows_again_and_counts_anew_once_that_merged() {
        let above = mr(3, "nina", "pdf-3", "pdf-2");
        let more = open([above.clone()]);
        let mut memory = all_merged(stack(), None);
        memory.records.0[0].members.push(RecordedMr { mr: above.key(), builds_on: Some(stack()[1].key()) });
        assert_eq!(shown_after(9, &memory, &more, None), 1);
        assert!(!seen_after(9, memory, &more, None).records.0[0].dates.finished_long_ago(days_later(100)));
    }

    #[test]
    fn a_finished_plan_not_ticked_does_not_show_again_as_not_started_even_when_i_change_it() {
        let memory = all_merged(of_plan(), Some(&plan()));
        let kept = Memory { records: memory.records.clone().without_old(days_later(179)), ..memory };
        assert_eq!((shown_after(8, &kept, &open([]), Some(&plan())), shown_after(100, &kept, &open([]), Some(&plan()))), (0, 0));
    }

    #[test]
    fn a_finished_plan_does_not_show_as_a_stack_while_the_plans_are_not_read() {
        let [a, b] = of_plan();
        let memory = all_merged([a, QueueMr { target_branch: "export-1".into(), ..b }], Some(&plan()));
        assert_eq!((shown_after(6, &memory, &open([]), None), shown_after(8, &memory, &open([]), None)), (1, 0));
    }

    #[test]
    fn a_finished_plan_whose_file_is_gone_does_not_come_back_as_a_stack() {
        let [a, b] = of_plan();
        let memory = all_merged([a, QueueMr { target_branch: "export-1".into(), ..b }], Some(&plan()));
        let gone = Plans { plans: vec![], ..plan() };
        assert_eq!(shown_after(20, &seen_after(20, memory, &open([]), Some(&gone)), &open([]), Some(&gone)), 0);
    }

    #[test]
    fn a_plan_first_read_once_its_stack_was_past_takes_its_mrs_over() {
        let [a, b] = of_plan();
        let memory = all_merged([a, QueueMr { target_branch: "export-1".into(), ..b }], None);
        let read = seen_after(8, memory, &open([]), Some(&plan()));
        assert_eq!(shown_after(8, &read, &open([]), Some(&plan())), 0, "with the day it finished");
        assert_eq!(kept(&read), [(format!("acme/widgets:{PATH}"), vec![1, 2])]);
    }

    #[test]
    fn a_plan_with_work_left_and_no_open_mr_shows_for_30_days_or_while_i_change_it() {
        let [a, _] = of_plan();
        let memory = landed(Memory::default(), &open([a.clone()]), Some(&plan())).with_found(vec![found(&a, MrState::Merged)]);
        let of_others = Plans { plans: plan().plans.into_iter().map(|plan| plan.with_my_change(false)).collect(), ..plan() };
        assert_eq!([29, 30].map(|days| shown_after(days, &memory, &open([]), Some(&of_others))), [1, 0]);
        assert_eq!(shown_after(100, &memory, &open([]), Some(&plan())), 1);
    }

    #[test]
    fn a_named_stack_left_for_two_months_keeps_its_name_and_its_merged_base() {
        let [base, top] = stack();
        let more = mr(3, "nina", "pdf-3", "pdf-2");
        let whole = open([base, top.clone(), more.clone()]);
        let named = renamed(landed(Memory::default(), &whole, None), &whole, None, "Mine");
        let left = open([QueueMr { target_branch: "main".into(), ..top }, more]);
        let back = seen_after(60, Memory { records: named.records.without_old(days_later(60)), ..Memory::default() }, &left, None);
        assert_eq!((names(&back, &left, None), numbers(&back.unlisted_to_ask(&left))), (vec!["Mine".to_owned()], vec![1]));
    }

    #[test]
    fn a_track_nobody_touched_for_180_days_is_forgotten() {
        let records = landed(Memory::default(), &open(stack()), None).records;
        assert_eq!([179, 180].map(|days| records.clone().without_old(days_later(days)).0.len()), [1, 0]);
    }

    #[test]
    fn a_record_with_no_date_or_a_later_one_counts_from_the_day_it_is_first_looked_at() {
        let text = r#"[{"id": "acme/widgets!1", "members": []}, {"id": "acme/widgets!2", "members": [], "touched_on": "9999-01-01"}]"#;
        let dated = serde_json::from_str::<Records>(text).unwrap().without_old(today());
        assert_eq!([179, 180].map(|days| dated.clone().without_old(days_later(days)).0.len()), [2, 0]);
    }
}

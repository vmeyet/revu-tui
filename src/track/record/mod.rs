//! Which MRs each track has, kept in the cache: the queue lists only open MRs, so without this a merged one would drop out
//! of its track and its step would not show as merged.
use super::dates::Dates;
use super::stack::is_long_lived;
use super::words::{Edit, Words};
use super::{Member, Plans, Track, TrackId};
use crate::forge::{FoundMr, MrKey, MrState, ProjectPath, QueueMr, Sections, Where};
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
#[serde(try_from = "WrittenRecord")]
struct Record {
    id: TrackId,
    members: Vec<RecordedMr>,
    #[serde(flatten)]
    words: Words,
    #[serde(flatten)]
    dates: Dates,
}

/// A `Record` as its file writes it: the MRs are needed to read the id.
#[derive(Deserialize)]
struct WrittenRecord {
    id: String,
    members: Vec<RecordedMr>,
    #[serde(flatten)]
    words: Words,
    #[serde(flatten)]
    dates: Dates,
}

impl TryFrom<WrittenRecord> for Record {
    type Error = String;

    fn try_from(WrittenRecord { id, members, words, dates }: WrittenRecord) -> Result<Self, String> {
        let read = TrackId::read(&id, members.iter().map(|member| &member.mr));
        Ok(Self { id: read.ok_or_else(|| format!("`{id}` is not the id of a track"))?, members, words, dates })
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
    tracks: Vec<Record>,
    closed: BTreeSet<MrKey>,
    /// The plans there are, once read: a stack that holds an MR of a plan's record then took it from that plan. Else the MRs of
    /// a plan only show as a stack for want of it.
    plans: Option<BTreeSet<TrackId>>,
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

/// Whether the plan `id` is none of `plans`: its file moved, or was deleted. Nobody knows until they are read.
fn is_gone_plan(id: &TrackId, plans: Option<&BTreeSet<TrackId>>) -> bool {
    plans.is_some_and(|plans| !plans.contains(id))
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
        let of_plan = |id: &TrackId| sighting.plans.is_none() && !id.is_stack();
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
        let is_gone = |id: &TrackId| if id.is_stack() { !ids_seen.contains(id) } else { is_gone_plan(id, sighting.plans.as_ref()) };
        let words = self.words_after(is_gone, |mr| seen.get(mr).map(|(id, _)| *id));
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
    /// stack on another base; both parts of one cut in two get them. A plan whose file moved hands them to the track with no
    /// record yet, so never to a plan the reader followed before. `id_now` is the track that has an MR.
    fn words_after<'a>(
        &'a self,
        is_gone: impl Fn(&TrackId) -> bool,
        id_now: impl Fn(&MrKey) -> Option<&'a TrackId>,
    ) -> HashMap<&'a TrackId, Words> {
        let mut words: HashMap<&TrackId, Words> = self.0.iter().map(|record| (&record.id, record.words.clone())).collect();
        let heirs: BTreeSet<(&TrackId, &TrackId)> = self
            .members()
            .filter(|(from, _)| is_gone(from))
            .filter_map(|(from, member)| Some((from, id_now(&member.mr).filter(|to| *to != from)?)))
            .filter(|(from, to)| from.is_stack() || !words.contains_key(to))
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
        let plan_ids = plans.map(Plans::ids);
        let is_moved = |id: &TrackId| !id.is_stack() && is_gone_plan(id, plan_ids.as_ref());
        let lends = |id: &TrackId| (id.is_stack() || plans.is_none() || is_moved(id)) && !shown.contains(id);
        let lender_of: HashMap<&MrKey, &TrackId> =
            self.records.members().filter(|(id, _)| lends(id)).map(|(id, member)| (&member.mr, id)).collect();
        let words = |track: &Track| {
            let its_mrs = track.steps.iter().flat_map(super::Step::every_mr);
            let may_lend = |id: &&TrackId| !is_moved(id) || !by_id.contains_key(&track.id);
            let lenders: BTreeSet<&TrackId> = its_mrs.filter_map(|mr| lender_of.get(&mr.key()).copied()).filter(may_lend).collect();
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
        known
            .or_finished(|| self.records.finish_of(track))
            .then_seen(Dates::of_track(track, today, |mr| self.state_of(&mr.key()).is_none()))
    }

    /// Without the rows of open MRs `cached` lists, the last queue read: they left it once and came back since, so its rows are newer.
    pub(crate) fn over_cached_queue(self, cached: &Sections) -> Self {
        self.after_queue(cached, &[])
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

    /// The MRs that left the queue as they were when it last listed them, for as long as the forge does not say where they
    /// stand.
    pub(crate) fn last_listed(&self) -> Vec<FoundMr> {
        self.unlisted.values().filter(|found| found.state == MrState::Open).cloned().collect()
    }

    /// What `tracks`, built from the fresh queue `sections`, `plans` and this memory, change in the records `today`; `None` when
    /// nothing.
    pub(crate) fn new_sighting(&self, tracks: &[Track], sections: &Sections, plans: Option<&Plans>, today: NaiveDate) -> Option<Sighting> {
        let has_mrs = |record: &Record| !record.members.is_empty();
        let sighting = Sighting {
            tracks: tracks.iter().map(|track| Record::of_track(track, self.dates_of(track, today))).filter(has_mrs).collect(),
            closed: self.unlisted.values().filter(|found| found.state == MrState::Closed).map(|found| found.mr.key()).collect(),
            plans: plans.map(Plans::ids),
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

    /// The MR of the branch `mr` targets. A merged one stays on the one it was on once that merged too, as another MR may have
    /// its branch by now.
    fn below(&self, mr: &QueueMr) -> Option<&'a QueueMr> {
        let was_on = self.history.built_on.get(&mr.key()).filter(|_| self.history.is_merged(mr)).and_then(|low| self.by_key.get(*low));
        let still = was_on.filter(|low| self.history.is_merged(low) || low.source_branch == mr.target_branch);
        still.or_else(|| self.by_source.get(&(&mr.host, &mr.project, mr.target_branch.as_str()))).copied()
    }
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
mod tests;

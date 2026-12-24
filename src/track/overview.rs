//! What an AI wrote of a track and of its steps: words to show beside the facts, which nothing else reads.
use super::{Stage, Step, StepId, Track, TrackId, TrackText};
use crate::forge::{MrKey, ProjectPath, QueueMr, Where};
use chrono::{NaiveDate, TimeDelta};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Raised when the AI is asked for something else, so what it wrote before is written again.
const VERSION: u32 = 1;
/// Before a line an AI wrote, on every screen and in `revu tracks`.
pub(crate) const AI_MARK: &str = "✦";
const KEPT_FOR: TimeDelta = TimeDelta::days(30);

/// What makes an overview old, as two hashes. The AI also reads the titles and descriptions of the MRs, which are edited too
/// often to ask again for.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Basis {
    /// Of the plan's text and of where each MR stands: once it changed, the words may be wrong and no longer show.
    standing: String,
    /// Of the commits of the open MRs: new ones make the words old, not wrong.
    heads: String,
}

impl Basis {
    pub(crate) fn of(track: &Track) -> Self {
        let open = track.steps.iter().flat_map(Step::open_mrs);
        let heads: BTreeMap<_, _> = open.map(|mr| (place(mr), &mr.head)).collect();
        Self { standing: standing(track), heads: hash(&heads) }
    }
}

/// Step by step, so an MR that goes to another one counts, and by their ids, as the queue orders those no plan lists. The needs a rebuild works out alone are not in it.
fn standing(track: &Track) -> String {
    let plan = track.plan.as_ref().map(|plan| (&plan.name, &plan.goal));
    let stands = |step: &Step| {
        let written = step.notes.as_ref().map(|notes| (&step.name, step.role, notes));
        let states: BTreeMap<_, _> = step.mrs.iter().map(|member| (place(&member.mr), (member.state, member.mr.draft))).collect();
        format!("{:?}", (state_words(step.stage), written, states))
    };
    hash(&(VERSION, plan, track.steps.iter().map(|step| (&step.id, stands(step))).collect::<BTreeMap<_, _>>()))
}

/// How far a step went, as the AI is told: whether it may start is left out, as that rests on the other steps.
pub(crate) fn state_words(stage: Stage) -> &'static str {
    match stage {
        Stage::CanStart | Stage::Waits => "not started",
        Stage::Merged | Stage::InReview | Stage::Draft | Stage::Blocked => stage.words(),
    }
}

/// The same whichever host revu started on.
fn place(mr: &QueueMr) -> (&ProjectPath, u64) {
    (&mr.project, mr.number)
}

/// Through `Debug`, which cannot fail; another revu writing a value another way only costs one more run.
fn hash(read: &impl std::fmt::Debug) -> String {
    sha1_smol::Sha1::from(format!("{read:?}").as_bytes()).digest().to_string()
}

/// A line on a track and one on each of its steps, as an AI wrote them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Overview {
    basis: Basis,
    track: TrackText,
    steps: BTreeMap<StepId, TrackText>,
    written_on: NaiveDate,
}

impl Overview {
    /// `line` on the track, and those on its `steps` by their id. `None` when `line` says nothing; one on a step the track does
    /// not have is dropped.
    pub(crate) fn new(track: &Track, line: &str, steps: &HashMap<String, String>, today: NaiveDate) -> Option<Self> {
        let line_on = |id: &StepId| TrackText::parse(steps.get(&id.0)?);
        Some(Self {
            basis: Basis::of(track),
            track: TrackText::parse(line)?,
            steps: track.steps.iter().filter_map(|step| Some((step.id.clone(), line_on(&step.id)?))).collect(),
            written_on: today,
        })
    }

    /// Nothing that makes it old happened since.
    pub(crate) fn is_current(&self, basis: &Basis) -> bool {
        self.basis == *basis
    }

    /// `self` with those of `others` written of the same track as it stood otherwise: the queue of one project and that of every
    /// project may not list the same MRs of a track.
    pub(crate) fn beside(self, others: Vec<Self>) -> Vec<Self> {
        others.into_iter().filter(|other| other.basis.standing != self.basis.standing).chain([self.clone()]).collect()
    }

    pub(crate) fn is_recent(&self, today: NaiveDate) -> bool {
        today - self.written_on < KEPT_FOR
    }
}

/// Where the overview of a track is kept: the host its MRs or its plan are on, and its id there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct OverviewKey {
    pub(crate) host: Where,
    pub(crate) id: String,
}

impl OverviewKey {
    pub(crate) fn of(track: &TrackId) -> Self {
        match track {
            TrackId::Stack(mr) => {
                let there = MrKey { host: Where::Main, ..mr.clone() };
                Self { host: mr.host.clone(), id: TrackId::Stack(there).to_string() }
            }
            TrackId::Plan { .. } => Self { host: Where::Main, id: track.to_string() },
        }
    }
}

/// Every overview revu keeps, several for a track that stood otherwise when each was written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Overviews(HashMap<OverviewKey, Vec<Overview>>);

impl FromIterator<(OverviewKey, Vec<Overview>)> for Overviews {
    fn from_iter<I: IntoIterator<Item = (OverviewKey, Vec<Overview>)>>(kept: I) -> Self {
        Self(kept.into_iter().collect())
    }
}

impl Overviews {
    /// `self`, and what it lacks from `older`.
    pub(crate) fn over(self, older: Self) -> Self {
        let newer = self.0.into_iter().flat_map(|(key, kept)| kept.into_iter().map(move |overview| (key.clone(), overview)));
        newer.fold(older, |mut all, (key, overview)| {
            all.keep(key, overview);
            all
        })
    }

    pub(crate) fn insert(&mut self, track: &TrackId, overview: Overview) {
        self.keep(OverviewKey::of(track), overview);
    }

    fn keep(&mut self, key: OverviewKey, overview: Overview) {
        let kept = self.0.entry(key).or_default();
        *kept = overview.beside(std::mem::take(kept));
    }

    pub(crate) fn has_current(&self, track: &TrackId, basis: &Basis) -> bool {
        self.0.get(&OverviewKey::of(track)).is_some_and(|kept| kept.iter().any(|overview| overview.is_current(basis)))
    }

    /// `track` with the words written of it, while they still stand.
    pub(super) fn on(&self, track: Track) -> Track {
        let Some(kept) = self.0.get(&OverviewKey::of(&track.id)) else { return track };
        let standing = standing(&track);
        let Some(overview) = kept.iter().find(|overview| overview.basis.standing == standing) else { return track };
        let with_line = |step: Step| Step { overview: overview.steps.get(&step.id).cloned(), ..step };
        Track { overview: Some(overview.track.clone()), steps: track.steps.into_iter().map(with_line).collect(), ..track }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{mr, overview_of, plan_track, stack_track, today, tracks};
    use super::*;
    use crate::forge::Sections;
    use crate::track::{Memory, Plan, Plans, Writer};

    const PLAN: &str =
        "# Plan: bulk export\n\n## Goal\nAnyone can export.\n\n## Steps\n- [ ] **A. Job.** Runs at night.\n- [ ] **B. Rows.**\n";

    fn stack(change: impl Fn(QueueMr) -> QueueMr) -> Track {
        stack_track(vec![mr(1, "nina", "a", "main"), change(mr(2, "nina", "b", "a"))])
    }

    /// The track of `PLAN` with `mine`.
    fn planned(mine: Vec<QueueMr>) -> Track {
        let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse("docs/plans/x.md", PLAN).unwrap()] };
        tracks(&Sections { mine, ..Sections::default() }, Some(&plans), &Memory::default()).remove(0)
    }

    /// An MR that names `PLAN`, and the step of it `anchor` says.
    fn linked(number: u64, anchor: &str) -> QueueMr {
        QueueMr { description: format!("Plan: docs/plans/x.md{anchor}"), ..mr(number, "nina", &format!("part-{number}"), "main") }
    }

    /// `track` as it shows once `overview` was written of it.
    fn with(track: Track, overview: Overview) -> Track {
        Overviews::from_iter([(OverviewKey::of(&track.id), vec![overview])]).on(track)
    }

    #[test]
    fn a_new_commit_makes_the_words_old_and_they_still_show() {
        let (before, after) = (stack(|mr| mr), stack(|mr| QueueMr { head: Some("bbbb".into()), ..mr }));
        let overview = overview_of(&before, "Exports.");
        assert!(overview.is_current(&Basis::of(&before)) && !overview.is_current(&Basis::of(&after)));
        assert!(with(after, overview).overview.is_some());
    }

    #[test]
    fn an_mr_that_leaves_draft_takes_the_words_away() {
        let overview = overview_of(&stack(|mr| QueueMr { draft: true, ..mr }), "Exports.");
        assert_eq!(with(stack(|mr| mr), overview).overview, None);
    }

    #[test]
    fn an_mr_that_goes_to_another_step_takes_the_words_away() {
        let doing = |step: &str| planned(vec![linked(1, "#A"), linked(2, "#B"), linked(3, &format!("#{step}"))]);
        let stages = |track: Track| track.steps.iter().map(|step| step.stage).collect::<Vec<_>>();
        assert_eq!(stages(doing("A")), stages(doing("B")));
        let overview = overview_of(&doing("A"), "Exports.");
        assert!(with(doing("A"), overview.clone()).overview.is_some());
        assert_eq!(with(doing("B"), overview).overview, None);
    }

    #[test]
    fn a_track_that_stands_otherwise_in_another_scope_keeps_the_words_of_both() {
        let part = |count: usize| {
            let mine = vec![mr(1, "lea", "a", "main"), mr(2, "lea", "b", "a"), mr(3, "lea", "c", "b")];
            stack_track(mine.into_iter().take(count).collect())
        };
        let mut kept = Overviews::default();
        for track in [part(2), part(3)] {
            kept.insert(&track.id, overview_of(&track, &format!("{} steps.", track.steps.len())));
        }
        let shown = |count| kept.on(part(count)).overview.unwrap().as_str().to_owned();
        assert_eq!([shown(2), shown(3)], ["2 steps.", "3 steps."]);
    }

    #[test]
    fn a_plan_whose_text_changed_takes_the_words_away() {
        let overview = overview_of(&plan_track(PLAN), "Exports.");
        assert!(with(plan_track(PLAN), overview.clone()).overview.is_some());
        assert_eq!(with(plan_track(&PLAN.replace("at night", "at noon")), overview).overview, None);
    }

    #[test]
    fn an_mr_that_only_may_do_a_step_changes_nothing() {
        let saying = |description: &str| planned(vec![linked(1, "#A"), QueueMr { description: description.into(), ..linked(2, "") }]);
        let (without, guessed) = (saying("Part of docs/plans/x.md."), saying("This does step B of docs/plans/x.md."));
        assert_eq!((without.guesses.len(), guessed.guesses.len()), (0, 1));
        assert_eq!(Basis::of(&guessed), Basis::of(&without));
    }

    #[test]
    fn a_comment_an_approval_or_a_later_day_does_not_make_the_words_old() {
        let touched = |mr: QueueMr| QueueMr { updated_at: mr.updated_at + TimeDelta::days(1), notes: 4, approved: true, ..mr };
        assert_eq!(Basis::of(&stack(|mr| mr)), Basis::of(&stack(touched)));
    }

    #[test]
    fn mrs_no_step_asks_for_may_change_places_in_the_queue() {
        let (first, second) = (linked(1, ""), linked(2, ""));
        let (before, after) = (planned(vec![first.clone(), second.clone()]), planned(vec![second, first]));
        assert_ne!(before.steps, after.steps);
        assert_eq!(Basis::of(&before), Basis::of(&after));
    }

    #[test]
    fn a_line_on_a_step_the_track_does_not_have_is_dropped() {
        let track = plan_track(PLAN);
        let steps = [("A", "Queues\nthe export."), ("Z", "Nothing.")].map(|(id, line)| (id.to_owned(), line.to_owned())).into();
        let shown = with(track.clone(), Overview::new(&track, "Exports.", &steps, today()).unwrap());
        let lines: Vec<Option<&str>> = shown.steps.iter().map(|step| step.overview.as_ref().map(TrackText::as_str)).collect();
        assert_eq!(lines, [Some("Queues the export."), None]);
        assert_eq!(Overview::new(&track, " \n", &steps, today()), None);
    }

    #[test]
    fn the_words_of_an_ai_come_after_those_of_the_plan_and_before_the_facts() {
        let about = |track: Track| track.about(|mr| mr.author.clone(), |day| day.to_string()).by;
        let (planned, stacked) = (plan_track(PLAN), stack(|mr| mr));
        assert_eq!(about(with(planned.clone(), overview_of(&planned, "Exports."))), Writer::Plan);
        assert_eq!(about(with(stacked.clone(), overview_of(&stacked, "Exports."))), Writer::Ai);
        assert_eq!(about(stacked), Writer::Facts);
    }

    #[test]
    fn the_brief_of_a_step_has_nothing_an_ai_wrote() {
        let track = plan_track(PLAN);
        let shown = with(track.clone(), overview_of(&track, "Exports."));
        assert!(shown.steps[0].overview.is_some());
        assert_eq!(shown.brief(&shown.steps[0]), track.brief(&track.steps[0]));
    }

    #[test]
    fn a_stack_of_another_host_is_kept_on_that_host_under_the_id_it_has_there() {
        let there = Where::Other("github.com".into());
        let id = TrackId::Stack(MrKey { host: there.clone(), ..MrKey::new("acme/widgets", 7) });
        assert_eq!(OverviewKey::of(&id), OverviewKey { host: there, id: "acme/widgets!7".into() });
    }
}

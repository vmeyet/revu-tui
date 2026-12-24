//! From a queue to the tracks: what to show, what to save and what to ask the forge, for the TUI and `revu tracks` alike.
use super::score::{ScoredTracks, Scoring};
use super::{Memory, Overviews, Plans, ScoreOf, Sighting, Sources, ToScore, Track, Unlisted, from_queue};
use crate::agent::Watched;
use crate::forge::{Hosts, Identities, MrKey, Sections};
use chrono::{DateTime, NaiveDate, Utc};
use std::collections::HashMap;
use std::sync::Arc;

/// All the tracks are made of.
pub(crate) struct Inputs<'a> {
    pub(crate) sections: &'a Sections,
    pub(crate) origin: Origin,
    pub(crate) hosts: &'a Hosts,
    pub(crate) me: &'a Identities,
    /// `None` while they are not read.
    pub(crate) plans: Option<&'a Plans>,
    /// `None` while it is not read: nothing is saved nor asked then.
    pub(crate) memory: Option<Memory>,
    /// The tracks of the queue before this one, which have the rows of the MRs that left since.
    pub(crate) shown: &'a [Track],
    /// The sessions of the agents, tied to the steps by facts alone.
    pub(crate) sessions: &'a [Arc<Watched>],
    /// When I last read what the agents did in each MR.
    pub(crate) last_read: &'a HashMap<MrKey, DateTime<Utc>>,
    pub(crate) overviews: &'a Overviews,
    pub(crate) today: NaiveDate,
    /// `[tracks] guesses`.
    pub(crate) guesses: bool,
    /// The last answer of Jev on an MR; `None` when Jev is off.
    pub(crate) scores: Option<&'a ScoreOf<'a>>,
}

/// Where a queue comes from, and how far the MRs that left it are known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Origin {
    /// It may be older than the memory, so it changes nothing there and nothing is asked.
    #[default]
    Cache,
    /// While the forge has MRs to be asked about, only the tracks nobody knew are learnt: a stack cut in two by an MR that left
    /// would stay so.
    Forge,
    /// The forge was asked about them, whether it answered or not.
    ForgeAsked,
}

pub(crate) struct Outcome {
    /// The tracks to show.
    pub(crate) tracks: Vec<Track>,
    /// With `to_save` in it already.
    pub(crate) memory: Option<Memory>,
    pub(crate) to_save: Option<Sighting>,
    /// The MRs to ask the forge about, then to read again as `Origin::ForgeAsked`; `None` when there is none.
    pub(crate) unlisted: Option<Unlisted>,
    /// What Jev did not answer yet; none when it is off, or while `unlisted` may still change which MRs are in a step.
    pub(crate) to_score: Vec<ToScore>,
}

impl Outcome {
    fn with_tracks(self, change: impl FnMut(Track) -> Track) -> Self {
        Self { tracks: self.tracks.into_iter().map(change).collect(), ..self }
    }
}

impl Inputs<'_> {
    pub(crate) fn outcome(self) -> Outcome {
        let overviews = self.overviews;
        self.with_guesses().with_tracks(|track| overviews.on(track))
    }

    fn with_guesses(self) -> Outcome {
        let Self { sections, me, plans, guesses, scores, .. } = self;
        let outcome = self.with_guesses_in_prose();
        let (Some(memory), Some(plans), Some(scores)) = (&outcome.memory, plans, scores.filter(|_| guesses)) else {
            return outcome.with_tracks(Track::with_few_guesses);
        };
        let ScoredTracks { tracks, to_score } =
            Scoring { sections, me, plans, memory: &memory.with_plans_moved(Some(plans)) }.apply(outcome.tracks, scores);
        Outcome { tracks, to_score: if outcome.unlisted.is_none() { to_score } else { vec![] }, ..outcome }
            .with_tracks(Track::with_few_guesses)
    }

    fn with_guesses_in_prose(self) -> Outcome {
        let Self { sections, origin, hosts, me, plans, memory, shown, sessions, last_read, today, guesses, .. } = self;
        let sources = Sources { sections, hosts, me, plans, sessions, last_read, looks_for_guesses: guesses };
        let tracks_over = |memory: &Memory| from_queue(sources, memory);
        let Some(memory) = memory else {
            let tracks = tracks_over(&Memory::default());
            return Outcome { tracks, memory: None, to_save: None, unlisted: None, to_score: vec![] };
        };
        let memory = match origin {
            Origin::Forge | Origin::ForgeAsked => memory.after_queue(sections, shown),
            Origin::Cache => memory.over_cached_queue(sections),
        };
        let tracks = tracks_over(&memory);
        if origin == Origin::Cache {
            return Outcome {
                tracks: memory.without_past(tracks, plans, today),
                memory: Some(memory),
                to_save: None,
                unlisted: None,
                to_score: vec![],
            };
        }
        let unlisted = Some(memory.unlisted(sections)).filter(|unlisted| origin == Origin::Forge && !unlisted.is_empty());
        let to_save = match unlisted {
            None => memory.new_sighting(&tracks, sections, plans, today),
            Some(_) => memory.sighting_of_new(&tracks, sections, plans, today),
        };
        let (memory, tracks) = match &to_save {
            Some(sighting) => {
                let learnt = memory.clone().with_sighting(sighting);
                let tracks = if learnt.has_choices_of(&memory) { tracks } else { tracks_over(&learnt) };
                (learnt, tracks)
            }
            None => (memory, tracks),
        };
        Outcome { tracks: memory.without_past(tracks, plans, today), memory: Some(memory), to_save, unlisted, to_score: vec![] }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{mr, today};
    use super::*;
    use crate::forge::{FoundMr, Kind, MrState};

    /// On gitlab.com, with no plan read, `days` after the MRs last changed.
    fn outcome(sections: &Sections, origin: Origin, memory: Option<Memory>, shown: &[Track], days: i64) -> Outcome {
        let (hosts, me) = (Hosts::one("gitlab.com", Kind::GitLab), "nina".into());
        let today = today() + chrono::Duration::days(days);
        Inputs {
            sections,
            origin,
            hosts: &hosts,
            me: &me,
            plans: None,
            memory,
            shown,
            sessions: &[],
            last_read: &HashMap::new(),
            overviews: &Overviews::default(),
            today,
            guesses: true,
            scores: None,
        }
        .outcome()
    }

    fn stack() -> Sections {
        let mine = vec![mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a"), mr(3, "nina", "c", "b")];
        Sections { mine, ..Sections::default() }
    }

    /// What `origin` gives on a stack whose top left the queue, over a memory that has it.
    fn once_the_top_left(origin: Origin, memory: Option<Memory>) -> Outcome {
        let before = outcome(&stack(), Origin::Forge, memory, &[], 0);
        let left = Sections { mine: stack().mine[..2].to_vec(), ..Sections::default() };
        outcome(&left, origin, before.memory, &before.tracks, 0)
    }

    #[test]
    fn a_fresh_queue_asks_about_the_mrs_that_left_it_and_shows_them_meanwhile() {
        let outcome = once_the_top_left(Origin::Forge, Some(Memory::default()));
        assert_eq!(outcome.unlisted.unwrap().to_ask, [MrKey::new("acme/widgets", 3)]);
        assert_eq!(outcome.tracks[0].steps.len(), 3);
    }

    #[test]
    fn a_queue_from_the_cache_saves_and_asks_nothing() {
        let outcome = once_the_top_left(Origin::Cache, Some(Memory::default()));
        assert_eq!((outcome.to_save, outcome.unlisted), (None, None));
    }

    #[test]
    fn what_a_queue_says_is_saved_only_once_the_forge_was_asked_about_the_mrs_that_left() {
        let before = once_the_top_left(Origin::Forge, Some(Memory::default()));
        assert_eq!(before.to_save, None);
        let alone = Sections { mine: stack().mine[..1].to_vec(), ..Sections::default() };
        let a_day_later = |origin| outcome(&alone, origin, before.memory.clone(), &before.tracks, 1);
        assert_eq!((a_day_later(Origin::Forge).to_save, a_day_later(Origin::ForgeAsked).unlisted), (None, None));
        assert!(a_day_later(Origin::ForgeAsked).to_save.is_some());
    }

    #[test]
    fn a_stack_first_seen_while_the_forge_is_asked_about_others_is_saved_at_once() {
        let before = once_the_top_left(Origin::Forge, Some(Memory::default()));
        let new = vec![mr(8, "omar", "x", "main"), mr(9, "omar", "y", "x")];
        let queue = Sections { open: new, mine: stack().mine[..2].to_vec(), ..Sections::default() };
        let waiting = outcome(&queue, Origin::Forge, before.memory, &before.tracks, 1);
        let left = waiting.memory.unwrap().unlisted(&Sections::default()).to_ask;
        assert_eq!((waiting.to_save.is_some(), left.len()), (true, 5));
        assert_eq!(waiting.unlisted.unwrap().to_ask, [MrKey::new("acme/widgets", 3)]);
    }

    #[test]
    fn a_queue_that_lists_every_mr_asks_nothing() {
        assert_eq!(outcome(&stack(), Origin::Forge, Some(Memory::default()), &[], 0).unlisted, None);
    }

    #[test]
    fn a_track_finished_long_ago_is_not_shown() {
        let merged = stack().mine.into_iter().map(|mr| FoundMr { mr, state: MrState::Merged }).collect();
        let before = outcome(&stack(), Origin::Forge, Some(Memory::default()), &[], 0).memory.unwrap().with_found(merged);
        let done = outcome(&Sections::default(), Origin::Forge, Some(before), &[], 0).memory;
        for origin in [Origin::Forge, Origin::Cache] {
            let shown = |days| outcome(&Sections::default(), origin, done.clone(), &[], days).tracks.len();
            assert_eq!((shown(1), shown(30)), (1, 0), "{origin:?}");
        }
    }

    #[test]
    fn tracks_show_while_the_memory_is_not_read() {
        let outcome = once_the_top_left(Origin::Forge, None);
        assert_eq!((outcome.tracks.len(), outcome.memory, outcome.to_save), (1, None, None));
    }

    #[test]
    fn the_queue_that_shows_a_plan_moved_has_its_added_mrs_on_their_steps_already() {
        let plan_at = |path: &str| Plans {
            project: "acme/widgets".into(),
            plans: vec![super::super::Plan::parse(path, "## Steps\n- [ ] **A. Job.** !61\n- [ ] **B. Rows.**\n").unwrap()],
        };
        let (hosts, me) = (Hosts::one("gitlab.com", Kind::GitLab), "nina".into());
        let sections = Sections { mine: vec![mr(61, "nina", "job", "main"), mr(62, "nina", "rows", "main")], ..Sections::default() };
        let outcome = |plans: &Plans, memory: Memory| {
            let (sections, plans) = (&sections, Some(plans));
            let memory = Some(memory);
            Inputs {
                sections,
                origin: Origin::Forge,
                hosts: &hosts,
                me: &me,
                plans,
                memory,
                shown: &[],
                sessions: &[],
                last_read: &HashMap::new(),
                overviews: &Overviews::default(),
                today: today(),
                guesses: true,
                scores: None,
            }
            .outcome()
        };
        let before = outcome(&plan_at("docs/plans/export.md"), Memory::default());
        let b = before.tracks[0].steps[1].id.clone();
        let edit = super::super::Edit::of_mr(&before.tracks[0], sections.mine[1].key(), Some(super::super::Choice::Added(b)), today());
        let moved = outcome(&plan_at("docs/plans/done/export.md"), before.memory.unwrap().with_edit(&edit));
        assert_eq!(moved.tracks[0].steps[1].mrs.len(), 1);
    }

    #[test]
    fn jev_is_asked_nothing_while_the_mrs_that_left_may_still_move_a_step() {
        let text = "## Steps\n- [ ] **A. Job.**\n- [ ] **B. Progress bar.**\n";
        let plan = super::super::Plan::parse("docs/plans/export.md", text).unwrap();
        let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
        let on_a = |number, branch: &str| crate::forge::QueueMr {
            description: "Plan: docs/plans/export.md#A".into(),
            ..mr(number, "lea", branch, "main")
        };
        let bar = crate::forge::QueueMr { title: "feat: progress bar".into(), ..mr(3, "lea", "bar", "main") };
        let (hosts, me) = (Hosts::one("gitlab.com", Kind::GitLab), "nina".into());
        let to_score = |origin, open: Vec<crate::forge::QueueMr>, memory: Memory| {
            let sections = Sections { open, ..Sections::default() };
            let outcome = Inputs {
                sections: &sections,
                origin,
                hosts: &hosts,
                me: &me,
                plans: Some(&plans),
                memory: Some(memory),
                shown: &[],
                sessions: &[],
                last_read: &HashMap::new(),
                overviews: &Overviews::default(),
                today: today(),
                guesses: true,
                scores: Some(&|_| None),
            }
            .outcome();
            (outcome.to_score.len(), outcome.memory.unwrap())
        };
        let (asked, memory) = to_score(Origin::Forge, vec![on_a(1, "one"), on_a(2, "two"), bar.clone()], Memory::default());
        let one_left = vec![on_a(1, "one"), bar];
        let waiting = to_score(Origin::Forge, one_left.clone(), memory.clone()).0;
        assert_eq!((asked, waiting, to_score(Origin::ForgeAsked, one_left, memory).0), (1, 0, 1));
    }
}

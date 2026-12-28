//! The memory of the tracks kept in step with the queue: an MR that left it is asked about once, and a merged one stays in
//! its track.
use super::{Action, App};
use crate::forge::{FoundMr, MrKey, MrState};
use crate::track::{Inputs, Memory, Origin, Outcome, Unlisted};

impl App {
    /// A queue came from the forge: what it says of the tracks is remembered, once the MRs that left it were asked about.
    pub(super) fn fresh_queue_landed(&mut self) {
        self.tracks.origin = Origin::Forge;
        self.tracks.scores.fresh_queue_landed();
        let unlisted = self.read_tracks();
        self.tracks.overviews.awaits_unlisted = unlisted.is_some();
        if let Some(unlisted) = unlisted {
            self.tracks.last_ask += 1;
            self.composed.push(Action::AskUnlisted { scope: self.scope(), unlisted, ask: self.tracks.last_ask });
        }
        self.ask_for_missing_overview();
    }

    /// What the cache remembers, once read, whichever of it and the queue comes first.
    pub(super) fn take_track_memory(&mut self, memory: Box<Memory>) {
        self.tracks.memory = Some(memory);
        if self.tracks.origin == Origin::Cache { self.rebuild_tracks() } else { self.fresh_queue_landed() }
    }

    /// What the forge `found` when asked for the `ask`th time. An older ask may have failed while a newer one is on its way.
    pub(super) fn take_unlisted(&mut self, ask: u64, found: Vec<FoundMr>) {
        self.change_memory(|memory| memory.with_found(found));
        if self.tracks.origin == Origin::Forge && ask == self.tracks.last_ask {
            (self.tracks.origin, self.tracks.overviews.awaits_unlisted) = (Origin::ForgeAsked, false);
        }
        self.rebuild_tracks();
    }

    /// Where the MR `key` stands, when a track has it and the queue does not list it.
    pub(super) fn state_once_unlisted(&self, key: &MrKey) -> Option<MrState> {
        self.tracks.memory.as_ref()?.state_of(key)
    }

    pub(super) fn change_memory(&mut self, change: impl FnOnce(Memory) -> Memory) {
        self.tracks.memory = self.tracks.memory.take().map(|memory| Box::new(change(*memory)));
    }

    /// After anything the tracks are made of changed: the queue, the plans, the scope, or who I am. The forge is asked about
    /// the MRs that left only once per fresh queue, in `fresh_queue_landed`.
    pub(super) fn rebuild_tracks(&mut self) {
        self.read_tracks();
        self.ask_for_missing_overview();
    }

    /// Builds the tracks again and saves what the memory learnt; gives the MRs to ask the forge about.
    fn read_tracks(&mut self) -> Option<Unlisted> {
        let memory = self.tracks.memory.take().map(|memory| *memory);
        let Some(sections) = self.sections.as_ref().filter(|_| !self.is_local()) else {
            self.tracks.memory = memory.map(Box::new);
            self.show_tracks(vec![]);
            return None;
        };
        let score_of = |mr: &MrKey| self.tracks.scores.of_mr(mr);
        let inputs = Inputs {
            sections,
            origin: self.tracks.origin,
            hosts: &self.hosts,
            me: &self.me,
            plans: self.plans_told(),
            memory,
            shown: &self.tracks.all,
            sessions: &self.sessions,
            last_read: &self.agents_read,
            overviews: self.tracks.overviews.kept(),
            today: self.today.date_naive(),
            guesses: self.track_guesses,
            scores: if self.triage { Some(&score_of) } else { None },
        };
        let Outcome { tracks, memory, to_save, unlisted, to_score } = inputs.outcome();
        self.tracks.scores.left = to_score;
        self.tracks.memory = memory.map(Box::new);
        if let Some(sighting) = to_save {
            self.composed.push(Action::RememberTracks { scope: self.scope(), sighting: Box::new(sighting) });
        }
        self.show_tracks(tracks);
        unlisted
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{FoundMr, MrState, Sections};
    use crate::track::{Memory, Plan, Plans};
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    /// The answer to the first ask.
    fn answered(mr: QueueMr, state: MrState) -> Incoming {
        answer_to(1, vec![FoundMr { mr, state }])
    }

    fn answer_to(ask: u64, found: Vec<FoundMr>) -> Incoming {
        Incoming::Unlisted { scope: Some("acme/widgets".into()), ask, found }
    }

    /// What the memory asks for among `actions`: the MRs that left, and how many saves.
    fn asked(actions: &[Action]) -> (Vec<u64>, usize) {
        let left = actions.iter().filter_map(|action| match action {
            Action::AskUnlisted { unlisted, .. } => Some(unlisted.to_ask.iter().map(|key| key.number)),
            _ => None,
        });
        (left.flatten().collect(), actions.iter().filter(|action| matches!(action, Action::RememberTracks { .. })).count())
    }

    /// The app on its tracks once `incoming` landed over an empty memory.
    fn remembering(incoming: impl IntoIterator<Item = Incoming>) -> App {
        let mut app = scoped_app();
        app.apply_all([memory_lands()].into_iter().chain(incoming));
        app.show_all_tracks();
        app
    }

    /// `three_tracks` without the base of the first, which merged: the next one targets `main` now.
    fn base_left() -> (QueueMr, Sections) {
        let mut sections = three_tracks();
        let base = sections.mine.remove(0);
        sections.mine[0].target_branch = "main".into();
        (base, sections)
    }

    /// My export stack, its base merged.
    fn base_merged() -> App {
        let (base, left) = base_left();
        remembering([queue_lands(three_tracks()), queue_lands(left), answered(base, MrState::Merged)])
    }

    /// The bulk export plan, the MR of its step B merged and the box of B not ticked.
    fn plan_step_merged() -> App {
        let mut sections = stack_of_the_plan();
        let before = queue_lands(sections.clone());
        let rows = sections.mine.remove(0);
        sections.mine[0].target_branch = "main".into();
        let mut app = remembering([before, plan_lands(), queue_lands(sections), answered(rows, MrState::Merged)]);
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        app
    }

    #[test]
    fn y_copies_the_brief_of_a_step_whose_merged_mr_did_a_part_of_it() {
        let text = "## Steps\n- [ ] **A. Mail.**\n  - [ ] A1. Read.\n  - [ ] A2. Sort.\n";
        let plans = Plans { project: "acme/widgets".into(), plans: vec![Plan::parse("docs/plans/digest.md", text).unwrap()] };
        let description = "Plan: docs/plans/digest.md#A1".into();
        let part = QueueMr { description, ..three_tracks().mine.remove(0) };
        let before = queue_lands(Sections { mine: vec![part.clone()], ..Sections::default() });
        let gone = queue_lands(Sections::default());
        let mut app = remembering([before, Incoming::Plans(Box::new(plans)), gone, answered(part, MrState::Merged)]);
        press(&mut app, "G");
        let copied = press(&mut app, "y");
        assert!(matches!(copied.as_slice(), [Action::Copy { done, .. }] if done == "copied the brief of A"), "{copied:?}");
    }

    #[test]
    fn the_mrs_that_leave_the_queue_are_asked_about_and_the_tracks_saved_once() {
        let mut app = scoped_app();
        assert_eq!(asked(&app.apply_all([memory_lands(), queue_lands(three_tracks())])), (vec![], 1));
        assert_eq!(asked(&app.apply_all([queue_lands(three_tracks())])), (vec![], 0), "nothing changed");
        let (base, left) = base_left();
        assert_eq!(asked(&app.apply_all([queue_lands(left.clone())])), (vec![411], 0), "the track shows as before until the answer");
        assert_eq!(app.tracks.all[0].progress(), "4 steps");
        app.apply_all([answered(base, MrState::Merged)]);
        assert_eq!(asked(&app.apply_all([queue_lands(left)])), (vec![], 0), "it is known now");
    }

    #[test]
    fn a_failed_answer_to_an_older_ask_saves_nothing_while_the_newer_one_is_on_its_way() {
        let mut app = scoped_app();
        app.apply_all([memory_lands(), queue_lands(three_tracks())]);
        let (base, mut left) = base_left();
        left.mine.remove(1);
        assert_eq!(asked(&app.apply_all([queue_lands(left.clone())])), (vec![411, 413], 0));
        assert_eq!(asked(&app.apply_all([queue_lands(left)])), (vec![411, 413], 0));
        assert_eq!(asked(&app.apply_all([answer_to(1, vec![])])).1, 0);
        let merged = FoundMr { mr: QueueMr { updated_at: today(), ..base }, state: MrState::Merged };
        let closed = FoundMr { mr: three_tracks().mine.remove(2), state: MrState::Closed };
        assert_eq!(asked(&app.apply_all([answer_to(2, vec![merged, closed])])).1, 1);
    }

    #[test]
    fn a_stack_whose_middle_merged_while_revu_was_closed_is_not_remembered_as_cut_in_two() {
        let stack = |numbers: &[u64]| {
            let mine = numbers.iter().map(|&at| stacked(500 + at, "nina", "feat: long", ("long", at), 1)).collect();
            Sections { mine, ..Sections::default() }
        };
        let middle = stack(&[2]).mine.remove(0);
        let mut before = scoped_app();
        before.apply_all([memory_lands(), queue_lands(stack(&[1, 2, 3, 4]))]);
        let memory = before.tracks.memory.unwrap();
        let mut app = scoped_app();
        let saves =
            asked(&app.apply_all([Incoming::TrackMemory { scope: Some("acme/widgets".into()), memory }, queue_lands(stack(&[1, 3, 4]))]));
        assert_eq!(saves, (vec![502], 0));
        app.apply_all([answered(middle, MrState::Merged)]);
        assert_eq!(app.tracks.all.iter().map(|track| track.steps.len()).collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn an_mr_that_left_is_kept_when_the_open_mrs_did_not_load_though_none_is_asked_about() {
        let mut app = scoped_app();
        app.apply_all([memory_lands(), queue_lands(three_tracks())]);
        let actions = app.apply_all([queue_lands(Sections { lacks_open: true, ..base_left().1 })]);
        let kept = actions.iter().find_map(|action| match action {
            Action::AskUnlisted { unlisted, .. } => Some((unlisted.to_ask.len(), unlisted.last_listed.len())),
            _ => None,
        });
        assert_eq!(kept, Some((0, 1)));
    }

    #[test]
    fn a_queue_from_the_cache_takes_the_place_of_an_older_row_of_an_mr_it_lists() {
        let (base, left) = base_left();
        let old = QueueMr { title: "an old title".into(), ..base.clone() };
        let mut app = scoped_app();
        app.apply_all([memory_lands(), queue_lands(three_tracks()), queue_lands(left.clone()), answered(old, MrState::Open)]);
        let memory = app.tracks.memory.clone().unwrap();
        let landings = [
            Incoming::TrackMemory { scope: Some("acme/widgets".into()), memory },
            queue_answer(Some("acme/widgets"), three_tracks(), true),
        ];
        let [memory_first, queue_first] = [landings.clone(), {
            let [memory, queue] = landings;
            [queue, memory]
        }];
        for start in [memory_first, queue_first] {
            let mut app = scoped_app();
            app.apply_all(start.into_iter().chain([queue_lands(left.clone())]));
            assert_eq!(app.tracks.memory.unwrap().unlisted(&left).last_listed, [FoundMr { mr: base.clone(), state: MrState::Open }]);
        }
    }

    #[test]
    fn a_late_answer_that_an_mr_closed_does_not_stand_once_the_queue_lists_it_again() {
        let mut app = scoped_app();
        let (base, _) = base_left();
        app.apply_all([memory_lands(), queue_lands(three_tracks()), answered(base.clone(), MrState::Closed)]);
        assert_eq!((app.finished_reason_of(&base.key()), app.tracks.all[0].steps.len()), (None, 4));
    }

    #[test]
    fn a_queue_from_the_cache_asks_and_saves_nothing() {
        let mut app = scoped_app();
        app.apply_all([memory_lands(), queue_lands(three_tracks())]);
        press(&mut app, "**");
        let cached = queue_answer(Some("acme/widgets"), base_left().1, true);
        assert_eq!(asked(&app.apply_all([memory_lands(), cached])), (vec![], 0));
    }

    #[test]
    fn a_memory_read_after_the_queue_landed_still_learns_from_it() {
        let mut app = scoped_app();
        assert_eq!(asked(&app.apply_all([queue_lands(three_tracks())])).1, 0);
        assert_eq!(asked(&app.apply_all([memory_lands()])).1, 1);
    }

    #[test]
    fn the_memory_of_another_scope_is_not_taken() {
        let mut app = scoped_app();
        app.apply(Incoming::TrackMemory { scope: None, memory: Box::<Memory>::default() });
        assert!(app.tracks.memory.is_none());
    }

    #[test]
    fn a_stack_whose_base_merged_keeps_it_as_a_merged_step() {
        let mut app = base_merged();
        press(&mut app, "g");
        assert!(line_with(&mut app, "export a report of any size").ends_with("1 of 4 merged"));
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        assert_eq!(line_with(&mut app, "● !411"), "● !411 export a report of any size merged");
    }

    #[test]
    fn a_step_whose_mr_merged_says_so_under_to_check_when_its_box_is_not_ticked() {
        let mut app = plan_step_merged();
        assert_eq!(line_with(&mut app, "● B "), "├─● B stream the rows merged");
        assert_eq!(line_with(&mut app, "≠ B"), "≠ B: its MR is merged, the plan does not tick it yet");
    }

    #[test]
    fn a_step_whose_mr_merged_shows_that_mr_and_the_box_left_to_tick() {
        let mut app = plan_step_merged();
        press(&mut app, "kk");
        let screen = render(&mut app, 110, 36);
        let line = |text: &str| screen.lines().find(|line| line.contains(text)).unwrap().trim_end_matches(['│', ' ']);
        assert!(line("│ !431 feat: rows").ends_with("merged"), "{screen}");
        assert!(line("≠ its MR is merged").ends_with("the plan does not tick"), "{screen}");
        assert!(screen.contains("!431 · nina · +180 −31 · 1d"), "{screen}");
    }

    #[test]
    fn a_merged_mr_opens_from_its_step() {
        let mut app = base_merged();
        press(&mut app, "g");
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        press(&mut app, "g");
        assert!(render(&mut app, 110, 24).lines().last().unwrap().contains("!411: nothing is left to do on it"));
        assert_eq!(press_keys(&mut app, &[code(KeyCode::Enter)]), vec![Action::Open(MrKey::new("acme/widgets", 411))]);
    }

    #[test]
    fn a_first_mr_that_merged_while_open_is_still_the_first_of_the_track() {
        let mut app = scoped_app();
        app.apply_all([memory_lands(), queue_lands(three_tracks())]);
        app.show_all_tracks();
        press(&mut app, "g");
        render(&mut app, 110, 40);
        press_keys(&mut app, &[code(KeyCode::Enter), code(KeyCode::Enter)]);
        let (base, left) = base_left();
        app.apply_all([opened(base.key()), queue_lands(left), answered(base, MrState::Merged)]);
        press(&mut app, "[m");
        assert_eq!(toast(&app), "the first MR of the track");
        press(&mut app, "]m");
        assert_eq!(app.shown_key().unwrap().number, 412);
        press(&mut app, "[m");
        assert_eq!(toast(&app), "the first MR of the track", "one that merged is not on the way back");
    }

    #[test]
    fn a_merged_mr_of_a_track_takes_no_new_title() {
        let app = base_merged();
        assert_eq!(app.finished_reason_of(&MrKey::new("acme/widgets", 411)).as_deref(), Some("this MR is merged"));
    }
}

//! The memory of the tracks kept in step with the queue: an MR that left it is asked about once, and a merged one stays in
//! its track.
use super::{Action, App};
use crate::forge::{FoundMr, MrKey, MrState};
use crate::track::{Memory, Track};

impl App {
    /// A queue came from the forge: what it says of the tracks is remembered, and the MRs that left it are asked about.
    pub(super) fn fresh_queue_landed(&mut self) {
        self.tracks.is_fresh = true;
        self.match_memory_to_queue();
        self.rebuild_tracks();
        self.ask_unlisted();
    }

    /// A queue came from the cache: nothing is asked nor saved, as it may be older than the memory.
    pub(super) fn cached_queue_landed(&mut self) {
        if let Some(sections) = self.sections.clone().filter(|_| !self.tracks.is_fresh) {
            self.change_memory(|memory| memory.over_cached_queue(&sections));
        }
        self.rebuild_tracks();
    }

    /// What the cache remembers, once read, whichever of it and the queue comes first.
    pub(super) fn take_track_memory(&mut self, memory: Box<Memory>) {
        self.tracks.memory = Some(memory);
        if self.tracks.is_fresh { self.fresh_queue_landed() } else { self.cached_queue_landed() }
    }

    /// An answer may land after the MR came back to the queue, which then knows better.
    pub(super) fn take_unlisted(&mut self, found: Vec<FoundMr>) {
        self.change_memory(|memory| memory.with_found(found));
        self.match_memory_to_queue();
        self.rebuild_tracks();
    }

    /// Where the MR `key` stands, when a track has it and the queue does not list it.
    pub(super) fn state_once_unlisted(&self, key: &MrKey) -> Option<MrState> {
        self.tracks.memory.as_ref()?.state_of(key)
    }

    /// Saves what `tracks`, the ones too old to show too, change in the memory, which takes it in at once: a cached queue changes nothing, as
    /// it may be older than the memory.
    pub(super) fn remember_tracks(&mut self, tracks: &[Track]) {
        let Some(sections) = self.sections.as_ref().filter(|_| self.tracks.is_fresh && !self.is_local()) else { return };
        let (plans, today) = (self.plans_told(), self.today.date_naive());
        let Some(sighting) = self.tracks.memory.as_ref().and_then(|memory| memory.new_sighting(tracks, sections, plans, today)) else {
            return;
        };
        self.change_memory(|memory| memory.with_sighting(&sighting));
        self.composed.push(Action::RememberTracks { scope: self.scope(), sighting: Box::new(sighting) });
    }

    fn match_memory_to_queue(&mut self) {
        if let (Some(memory), Some(sections)) = (&mut self.tracks.memory, &self.sections) {
            **memory = std::mem::take(&mut **memory).after_queue(sections, &self.tracks.all);
        }
    }

    pub(super) fn change_memory(&mut self, change: impl FnOnce(Memory) -> Memory) {
        self.tracks.memory = self.tracks.memory.take().map(|memory| Box::new(change(*memory)));
    }

    fn ask_unlisted(&mut self) {
        let sections = self.sections.as_ref().filter(|_| !self.is_local());
        let Some((memory, sections)) = self.tracks.memory.as_ref().zip(sections) else { return };
        let (unlisted, last_listed) = (memory.unlisted_to_ask(sections), memory.last_listed());
        if !(unlisted.is_empty() && last_listed.is_empty()) {
            self.composed.push(Action::AskUnlisted { scope: self.scope(), unlisted, last_listed });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{FoundMr, MrState, Sections};
    use crate::track::Memory;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    fn memory_lands() -> Incoming {
        Incoming::TrackMemory { scope: Some("acme/widgets".into()), memory: Box::default() }
    }

    fn queue_lands(sections: Sections) -> Incoming {
        queue_answer(Some("acme/widgets"), sections, false)
    }

    fn answered(mr: QueueMr, state: MrState) -> Incoming {
        Incoming::Unlisted { scope: Some("acme/widgets".into()), found: vec![FoundMr { mr, state }] }
    }

    /// What the memory asks for among `actions`: the MRs that left, and how many saves.
    fn asked(actions: &[Action]) -> (Vec<u64>, usize) {
        let left = actions.iter().filter_map(|action| match action {
            Action::AskUnlisted { unlisted, .. } => Some(unlisted.iter().map(|key| key.number)),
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
    fn an_mr_that_left_is_kept_when_the_open_mrs_did_not_load_though_none_is_asked_about() {
        let mut app = scoped_app();
        app.apply_all([memory_lands(), queue_lands(three_tracks())]);
        let actions = app.apply_all([queue_lands(Sections { lacks_open: true, ..base_left().1 })]);
        let kept = actions.iter().find_map(|action| match action {
            Action::AskUnlisted { unlisted, last_listed, .. } => Some((unlisted.len(), last_listed.len())),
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
            assert_eq!(app.tracks.memory.unwrap().last_listed(), [FoundMr { mr: base.clone(), state: MrState::Open }]);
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
        insta::assert_snapshot!("base_merged_110", render(&mut app, 110, 24));
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        insta::assert_snapshot!("base_merged_page_60", render(&mut app, 60, 30));
        insta::assert_snapshot!("base_merged_page_110", render(&mut app, 110, 24));
    }

    #[test]
    fn a_step_whose_mr_merged_says_so_under_to_check_when_its_box_is_not_ticked() {
        let mut app = plan_step_merged();
        insta::assert_snapshot!("not_ticked_60", render(&mut app, 60, 50));
        press(&mut app, "kk");
        insta::assert_snapshot!("not_ticked_110", render(&mut app, 110, 36));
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

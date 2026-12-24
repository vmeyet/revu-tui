//! When the AI is asked for the overview of a track: once the reader opens it, and again while it shows if what was written
//! no longer stands. One at a time; after a failure, once the track changes or the next day.
use super::{Action, App};
use crate::track::{Basis, Origin, Overview, Overviews, TrackId};
use chrono::NaiveDate;
use std::collections::HashMap;

/// The overviews kept, and what was asked for.
#[derive(Debug, Default)]
pub(super) struct OverviewAsks {
    kept: Overviews,
    /// The track that shows waits for one, until the queue says where it stands and the ask before it is answered.
    is_due: bool,
    is_running: bool,
    /// The forge has yet to say where the MRs that left the queue stand.
    pub(super) awaits_unlisted: bool,
    /// The plan files were read, or could not be: a stack may be one of them.
    pub(super) plans_were_tried: bool,
    /// `:ai off`, until `:ai on`.
    is_off: bool,
    /// How each track stood when it was last asked about, and the day: an ask that failed waits for either to change.
    asked: HashMap<(TrackId, Basis), NaiveDate>,
}

impl OverviewAsks {
    pub(super) fn kept(&self) -> &Overviews {
        &self.kept
    }

    /// The reader opened a track: new commits in it are reason enough to ask again.
    pub(super) fn track_opened(&mut self) {
        self.is_due = true;
    }

    pub(super) fn turn_off(&mut self) {
        self.is_off = true;
    }

    /// An ask that failed can be made again.
    pub(super) fn turn_on(&mut self) {
        self.is_off = false;
        self.asked.clear();
    }
}

impl App {
    /// The tracks were built again: one with no overview that stands asks, and one that only got new commits does not.
    pub(super) fn ask_for_missing_overview(&mut self) {
        let is_missing = self.tracks.page().is_some_and(|(track, _)| track.overview.is_none());
        self.tracks.overviews.is_due |= is_missing;
        let asked = self.start_due_overview();
        self.composed.extend(asked);
    }

    pub(super) fn take_kept_overviews(&mut self, read: Overviews) {
        let kept = std::mem::take(&mut self.tracks.overviews.kept);
        self.tracks.overviews.kept = kept.over(read);
    }

    pub(super) fn take_overview(&mut self, track: &TrackId, overview: Option<Box<Overview>>) {
        self.tracks.overviews.is_running = false;
        match overview {
            Some(overview) => {
                self.tracks.overviews.kept.insert(track, *overview);
                self.rebuild_tracks();
            }
            None => self.ask_for_missing_overview(),
        }
    }

    /// The ask of the track that shows, once it is due and can be made; it counts as running from here.
    pub(super) fn start_due_overview(&mut self) -> Option<Action> {
        let is_free = self.track_overviews && !self.tracks.overviews.is_off && !self.tracks.overviews.is_running;
        if !self.tracks.overviews.is_due || !is_free || !self.can_tell_how_tracks_stand() {
            return None;
        }
        self.tracks.overviews.is_due = false;
        let (track, _) = self.tracks.page().filter(|_| !self.tracks.is_beside_the_diff())?;
        let (ask, today) = ((track.id.clone(), Basis::of(track)), self.today.date_naive());
        let OverviewAsks { kept, asked, .. } = &self.tracks.overviews;
        if kept.has_current(&ask.0, &ask.1) || asked.get(&ask) == Some(&today) {
            return None;
        }
        let track = track.clone();
        self.tracks.overviews.is_running = true;
        self.tracks.overviews.asked.insert(ask, today);
        Some(Action::WriteOverview(Box::new(track)))
    }

    /// From the forge, the MRs that left the queue too, with the plans and what the cache remembers.
    fn can_tell_how_tracks_stand(&self) -> bool {
        self.tracks.memory.is_some()
            && self.tracks.origin != Origin::Cache
            && self.tracks.overviews.plans_were_tried
            && !self.tracks.overviews.awaits_unlisted
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{FoundMr, MrState, Sections};
    use crate::track::Track;
    use crate::track::fixture::overview_of;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    /// My export stack on its page, its memory read, with the overviews on.
    fn on_a_stack() -> (App, Vec<Action>) {
        let mut app = scoped_app();
        app.track_overviews = true;
        app.apply_all([memory_lands(), Incoming::NoPlans]);
        app.apply(queue_lands(three_tracks()));
        app.show_all_tracks();
        press(&mut app, "g");
        let actions = press_keys(&mut app, &[code(KeyCode::Enter)]);
        (app, actions)
    }

    fn asked(actions: &[Action]) -> Vec<&Track> {
        let tracks = actions.iter().filter_map(|action| match action {
            Action::WriteOverview(track) => Some(track.as_ref()),
            _ => None,
        });
        tracks.collect()
    }

    fn answer(track: &Track, line: Option<&str>) -> Incoming {
        let overview = line.map(|line| Box::new(overview_of(track, line)));
        Incoming::Overview { track: track.id.clone(), overview }
    }

    /// The first MR of the stack, changed.
    fn with_first(change: impl Fn(QueueMr) -> QueueMr) -> Sections {
        let mut sections = three_tracks();
        let first = sections.mine.remove(0);
        sections.mine.insert(0, change(first));
        sections
    }

    fn reopened(app: &mut App) -> Vec<Action> {
        press_keys(app, &[code(KeyCode::Esc), code(KeyCode::Enter)])
    }

    #[test]
    fn opening_a_track_asks_once_however_often_the_queue_lands() {
        let (mut app, actions) = on_a_stack();
        assert_eq!(asked(&actions).len(), 1);
        assert_eq!(asked(&app.apply_all([queue_lands(three_tracks()), queue_lands(three_tracks())])).len(), 0, "one runs");
        let track = asked(&actions)[0].clone();
        assert_eq!(asked(&app.apply_all([answer(&track, Some("Exports.")), queue_lands(three_tracks())])).len(), 0);
        assert_eq!(asked(&reopened(&mut app)).len(), 0);
    }

    #[test]
    fn an_ask_that_failed_waits_for_a_change_or_the_next_day() {
        let (mut app, actions) = on_a_stack();
        let track = asked(&actions)[0].clone();
        assert_eq!(asked(&app.apply_all([answer(&track, None), queue_lands(three_tracks())])).len(), 0);
        assert_eq!(asked(&reopened(&mut app)).len(), 0);
        app.today += chrono::Duration::days(1);
        assert_eq!(asked(&reopened(&mut app)).len(), 1);
    }

    #[test]
    fn a_new_state_asks_at_once_and_a_new_commit_only_when_the_track_opens_again() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], Some("Exports.")));
        let pushed = with_first(|mr| QueueMr { head: Some("bbbb".into()), ..mr });
        assert_eq!(asked(&app.apply_all([queue_lands(pushed)])).len(), 0);
        let actions = reopened(&mut app);
        assert_eq!(asked(&actions).len(), 1);
        app.apply(answer(asked(&actions)[0], Some("Exports.")));
        let drafted = with_first(|mr| QueueMr { draft: true, ..mr });
        assert_eq!(asked(&app.apply_all([queue_lands(drafted)])).len(), 1);
    }

    #[test]
    fn a_track_opened_from_the_cache_waits_for_the_forge() {
        let mut app = scoped_app();
        app.track_overviews = true;
        app.apply_all([memory_lands(), Incoming::NoPlans, queue_answer(Some("acme/widgets"), three_tracks(), true)]);
        app.show_all_tracks();
        assert_eq!(asked(&press_keys(&mut app, &[code(KeyCode::Enter)])).len(), 0);
        assert_eq!(asked(&app.apply_all([queue_lands(three_tracks())])).len(), 1);
    }

    #[test]
    fn a_track_with_an_mr_that_left_waits_until_the_forge_says_where_it_stands() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], Some("Exports.")));
        let mut left = three_tracks();
        let base = left.mine.remove(0);
        left.mine[0].draft = true;
        assert_eq!(asked(&app.apply_all([queue_lands(left)])).len(), 0);
        let found = vec![FoundMr { mr: base, state: MrState::Merged }];
        assert_eq!(asked(&app.apply_all([Incoming::Unlisted { scope: app.scope(), ask: 1, found }])).len(), 1);
    }

    #[test]
    fn a_track_beside_a_diff_asks_nothing() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], Some("Exports.")));
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        app.apply(opened(MrKey::new("acme/widgets", 411)));
        assert!(app.tracks.is_beside_the_diff());
        let drafted = with_first(|mr| QueueMr { draft: true, ..mr });
        assert_eq!(asked(&app.apply_all([queue_lands(drafted)])).len(), 0);
    }

    #[test]
    fn nothing_is_asked_when_the_config_switched_it_off() {
        let (mut app, _) = on_a_stack();
        app.track_overviews = false;
        app.today += chrono::Duration::days(1);
        assert_eq!(asked(&reopened(&mut app)).len(), 0);
    }

    #[test]
    fn the_lines_show_on_all_tracks_and_on_the_page_with_their_mark() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], Some("Lets a reader export a report; two MRs can merge.")));
        press(&mut app, "g");
        insta::assert_snapshot!("overview_on_the_page", render(&mut app, 110, 30));
        insta::assert_snapshot!("overview_on_a_narrow_page", render(&mut app, 60, 30));
        press_keys(&mut app, &[code(KeyCode::Esc)]);
        insta::assert_snapshot!("overview_on_all_tracks", render(&mut app, 110, 20));
    }

    #[test]
    fn the_line_shows_under_the_goal_of_a_plan() {
        let mut app = on_plan();
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        let track = app.tracks.page().unwrap().0.clone();
        app.apply(answer(&track, Some("Lets anyone export a report.")));
        let screen = render(&mut app, 110, 30);
        let at = |text: &str| screen.lines().position(|line| line.contains(text)).unwrap_or_else(|| panic!("no {text}:\n{screen}"));
        assert_eq!(at("✦ Lets anyone export a report."), at("Anyone can export a report") + 1, "{screen}");
    }

    #[test]
    fn ai_off_asks_for_nothing_and_ai_on_asks_for_the_track_that_shows() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], Some("Exports.")));
        command(&mut app, ":ai off");
        let undrafted = queue_lands(with_first(|mr| QueueMr { draft: !mr.draft, ..mr }));
        app.apply(undrafted);
        assert_eq!(asked(&app.take_actions()).len(), 0);
        assert_eq!(asked(&reopened(&mut app)).len(), 0);
        assert_eq!(asked(&command(&mut app, ":ai on")).len(), 1);
        assert!(!app.triage, "Jev stays as the config has it");
    }

    #[test]
    fn a_track_back_to_how_it_stood_when_an_ask_failed_is_not_asked_about_again() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], None));
        let undrafted = with_first(|mr| QueueMr { draft: !mr.draft, ..mr });
        app.apply(queue_lands(undrafted));
        let again = app.take_actions();
        app.apply(answer(asked(&again)[0], None));
        app.apply(queue_lands(three_tracks()));
        assert_eq!(asked(&app.take_actions()).len(), 0);
    }

    #[test]
    fn ai_on_asks_again_after_a_failure() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], None));
        assert_eq!(asked(&reopened(&mut app)).len(), 0);
        assert_eq!(asked(&command(&mut app, ":ai on")).len(), 1);
    }

    #[test]
    fn describing_a_track_never_starts_from_the_words_of_the_ai() {
        let (mut app, actions) = on_a_stack();
        app.apply(answer(asked(&actions)[0], Some("Exports.")));
        press(&mut app, "E");
        assert_eq!(app.palette.as_ref().unwrap().input(), "describe ");
    }

    #[test]
    fn a_stack_that_may_be_a_plan_waits_for_the_plans_and_no_longer_once_there_are_none() {
        for (answer, asked_for) in [(plan_lands(), "Bulk export"), (Incoming::NoPlans, "rows")] {
            let mut app = scoped_app();
            app.track_overviews = true;
            app.apply_all([memory_lands(), queue_lands(stack_of_the_plan())]);
            app.show_all_tracks();
            assert_eq!(asked(&press_keys(&mut app, &[code(KeyCode::Enter)])).len(), 0);
            let actions = app.apply_all([answer]);
            assert_eq!(asked(&actions).iter().map(|track| track.name.as_str()).collect::<Vec<_>>(), [asked_for]);
        }
    }
}

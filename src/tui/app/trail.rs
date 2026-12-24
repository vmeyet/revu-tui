//! The zoom and the way back: `-` goes up from a diff or a queue row to its track, then to all tracks; `enter` goes in;
//! `esc` goes back one stop, the way the reader came.
use super::{Action, App, Focus, MrKey, QueueRow, Showing};

/// How far the reader zoomed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zoom {
    Queue,
    AllTracks,
    Track,
    Diff,
}

/// The stops `esc` goes back through, the last one first. Each is there once at most, so `esc` never goes in a circle.
#[derive(Debug, Default)]
pub(super) struct Trail(Vec<Zoom>);

impl Trail {
    /// In again from a stop, or to one, the reader came through forgets what came after it.
    fn go_in(&mut self, from: Zoom, to: Zoom) {
        let kept = self.0.iter().position(|stop| [from, to].contains(stop)).unwrap_or(self.0.len());
        self.0.truncate(kept);
        self.0.push(from);
    }

    /// Up to a stop the reader came through is back to it.
    fn go_up(&mut self, from: Zoom, to: Zoom) {
        match self.0.iter().position(|stop| *stop == to) {
            Some(at) => self.0.truncate(at),
            None => self.go_in(from, to),
        }
    }
}

impl App {
    pub(super) fn zoom_here(&self) -> Zoom {
        match self.focus {
            Focus::Queue => Zoom::Queue,
            Focus::Tracks => match self.tracks.showing {
                Showing::All => Zoom::AllTracks,
                Showing::Track => Zoom::Track,
                Showing::Beside => Zoom::Diff,
            },
            Focus::Review | Focus::Side => Zoom::Diff,
        }
    }

    pub(super) fn go_in(&mut self, to: Zoom) {
        let from = self.zoom_here();
        let is_from_track = self.tracks.shows_one();
        if from != to {
            self.trail.go_in(from, to);
        }
        self.stand_at(to);
        if to == Zoom::Diff && is_from_track {
            self.put_track_beside();
        }
    }

    fn go_up(&mut self, to: Zoom) -> Vec<Action> {
        let from = self.zoom_here();
        if from != to {
            self.trail.go_up(from, to);
        }
        let released = if self.layout.zen { self.leave_zen() } else { vec![] };
        self.stand_at(to);
        released
    }

    /// `esc`: back one stop, past the ones that have nothing left to show, and the queue at the end.
    pub(super) fn go_back(&mut self) {
        while let Some(stop) = self.trail.0.pop() {
            let is_there = match stop {
                Zoom::Queue | Zoom::AllTracks => true,
                Zoom::Track => self.tracks.opened_track().is_some(),
                Zoom::Diff => self.shown_key().is_some(),
            };
            if is_there {
                self.stand_at(stop);
                return self.fit_left_pane();
            }
        }
        self.stand_at(Zoom::Queue);
    }

    /// The left pane again after the diff changed under it: the track it was entered from, else the queue.
    pub(super) fn fit_left_pane(&mut self) {
        if self.zoom_here() != Zoom::Diff {
            return;
        }
        self.tracks.showing = Showing::All;
        if self.focus == Focus::Tracks {
            self.focus = Focus::Review;
        }
        if self.trail.0.last() == Some(&Zoom::Track) {
            self.put_track_beside();
        }
    }

    /// The opened track takes the queue's place, its cursor on the MR of the diff, while it has that MR.
    fn put_track_beside(&mut self) {
        if self.shown_key().cloned().is_some_and(|key| self.tracks.select_mr(&key)) {
            self.tracks.showing = Showing::Beside;
        }
    }

    /// The keys reached the queue, whichever way: there is nothing left to go back to.
    pub(super) fn forget_trail_on_the_queue(&mut self) {
        if self.focus == Focus::Queue {
            self.trail = Trail::default();
            self.tracks.showing = Showing::All;
            self.tracks.forget_answers();
        }
    }

    /// `esc` in the diff: to the track beside it, else back one stop.
    pub(super) fn leave_diff(&mut self) {
        if self.tracks.is_beside_the_diff() && self.tracks.page().is_some() && !self.layout.is_compact() {
            self.focus = Focus::Tracks;
        } else {
            self.go_back();
        }
    }

    /// `tab` in a list: the diff that shows, or is on its way, whatever the row under the cursor.
    pub(super) fn back_to_diff(&mut self) {
        if self.shown_key().is_none() {
            return self.did_nothing();
        }
        self.go_in(Zoom::Diff);
    }

    fn stand_at(&mut self, stop: Zoom) {
        self.focus = match stop {
            Zoom::Queue => Focus::Queue,
            Zoom::AllTracks | Zoom::Track => Focus::Tracks,
            Zoom::Diff => Focus::Review,
        };
        self.tracks.showing = match stop {
            Zoom::Queue | Zoom::AllTracks | Zoom::Diff => Showing::All,
            Zoom::Track => Showing::Track,
        };
        if matches!(stop, Zoom::Queue | Zoom::AllTracks) {
            self.tracks.forget_answers();
        }
        if self.focus == Focus::Tracks {
            self.mention_note = None;
            self.tracks.rest_cursor();
        }
        if stop == Zoom::Track {
            self.tracks.overviews.track_opened();
        }
    }

    /// `-`: from an MR up to its track with the cursor on its step, and from there, or from an MR in no track, to all tracks.
    pub(super) fn zoom_out(&mut self) -> Vec<Action> {
        if self.zoom_here() == Zoom::AllTracks {
            self.did_nothing();
            return vec![];
        }
        if self.tracks.is_beside_the_diff() && self.tracks.page().is_some() {
            if let Some(key) = self.mr_to_zoom_out_of() {
                self.tracks.select_mr(&key);
            }
            return self.go_up(Zoom::Track);
        }
        if self.mr_to_zoom_out_of().is_some_and(|key| self.tracks.open_on_mr(&key)) {
            return self.go_up(Zoom::Track);
        }
        self.show_all_tracks()
    }

    fn mr_to_zoom_out_of(&self) -> Option<MrKey> {
        match self.focus {
            Focus::Queue => match self.queue_rows().get(self.queue_selected)? {
                QueueRow::Mr(mr) | QueueRow::Stacked(mr) => Some(mr.key()),
                QueueRow::Stack { mrs, .. } => mrs.first().map(|mr| mr.key()),
                QueueRow::Section { .. } | QueueRow::Project { .. } => None,
            },
            Focus::Review | Focus::Side => self.shown_key().cloned(),
            Focus::Tracks => None,
        }
    }

    pub(super) fn show_all_tracks(&mut self) -> Vec<Action> {
        if self.tracks.shows_one() {
            self.tracks.select_opened_track();
        }
        self.go_up(Zoom::AllTracks)
    }
}

#[cfg(test)]
mod tests {
    use super::Zoom;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    /// The stops after each key, `-`, `esc` or `enter`, from where `app` stands.
    fn walk(app: &mut App, keys: &[KeyCode]) -> Vec<Zoom> {
        keys.iter()
            .map(|&key| {
                app.handle_key(code(key));
                app.zoom_here()
            })
            .collect()
    }

    /// The step under the cursor of the track that shows.
    fn step_here(app: &App) -> String {
        let (track, page) = app.tracks.page().unwrap();
        page.step_in(track).unwrap().id.to_string()
    }

    fn in_queue_on(number: u64) -> App {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        let is_it = |row: &QueueRow<'_>| matches!(row, QueueRow::Stack { mrs, .. } if mrs[0].number == number);
        app.queue_selected = app.queue_rows().iter().position(is_it).unwrap();
        app
    }

    const UP: KeyCode = KeyCode::Char('-');

    #[test]
    fn enter_goes_in_and_esc_comes_back_the_same_way() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 60, 40);
        assert_eq!(walk(&mut app, &[KeyCode::Enter; 2]), [Zoom::Track, Zoom::Diff]);
        assert_eq!(walk(&mut app, &[KeyCode::Esc; 3]), [Zoom::Track, Zoom::AllTracks, Zoom::Queue]);
    }

    #[test]
    fn up_goes_from_a_diff_to_its_track_then_to_all_tracks_and_stops_there() {
        let mut app = with_review();
        assert_eq!(walk(&mut app, &[UP, UP]), [Zoom::AllTracks; 2], "its MR is in no track");
        app.apply(queue_answer(None, three_tracks(), false));
        app.open_key(MrKey::new("acme/widgets", 1523));
        assert_eq!(walk(&mut app, &[UP]), [Zoom::Track]);
        assert_eq!(step_here(&app), "!1523");
        assert_eq!(walk(&mut app, &[UP, UP]), [Zoom::AllTracks; 2]);
        render(&mut app, 110, 40);
        assert_eq!(app.tracks.mr_to_act_on().unwrap().number, 1521, "on the track left, whose first open step acts");
    }

    #[test]
    fn up_from_the_queue_lands_on_the_step_of_its_row() {
        let mut app = in_queue_on(1521);
        assert_eq!(walk(&mut app, &[UP]), [Zoom::Track]);
        assert_eq!(step_here(&app), "!1521");
        assert_eq!(walk(&mut app, &[KeyCode::Esc]), [Zoom::Queue]);
    }

    #[test]
    fn a_click_on_the_row_of_the_open_mr_starts_again_from_the_queue() {
        let mut app = in_queue_on(1521);
        walk(&mut app, &[KeyCode::Enter, KeyCode::Down, UP]);
        app.show_all_tracks();
        app.open_key(MrKey::new("acme/widgets", 1521));
        app.select_in_queue(&MrKey::new("acme/widgets", 1521));
        let row = app.queue_selected;
        click_row(&mut app, List::Queue, row);
        app.show_all_tracks();
        assert_eq!(walk(&mut app, &[KeyCode::Esc; 2]), [Zoom::Diff, Zoom::Queue]);
    }

    #[test]
    fn esc_after_going_up_goes_back_down_the_same_way() {
        let mut app = in_queue_on(1521);
        app.open_key(MrKey::new("acme/widgets", 1523));
        walk(&mut app, &[UP, UP]);
        assert_eq!(walk(&mut app, &[KeyCode::Esc; 3]), [Zoom::Track, Zoom::Diff, Zoom::Queue]);
    }

    #[test]
    fn another_diff_opened_from_the_track_goes_back_to_the_track_and_never_in_a_circle() {
        let mut app = in_queue_on(1521);
        app.open_key(MrKey::new("acme/widgets", 1523));
        render(&mut app, 60, 40);
        walk(&mut app, &[UP]);
        press(&mut app, "j");
        assert_eq!(walk(&mut app, &[KeyCode::Enter, KeyCode::Esc, KeyCode::Esc]), [Zoom::Diff, Zoom::Track, Zoom::Queue]);
    }

    #[test]
    fn a_waiting_step_goes_straight_to_its_diff_and_esc_back_to_its_row() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "GG");
        let row = app.tracks.selected();
        assert_eq!(walk(&mut app, &[KeyCode::Enter, KeyCode::Esc]), [Zoom::Diff, Zoom::AllTracks]);
        assert_eq!(app.tracks.selected(), row);
        assert_eq!(walk(&mut app, &[KeyCode::Enter, UP, UP, KeyCode::Esc]), [Zoom::Diff, Zoom::Track, Zoom::AllTracks, Zoom::Queue]);
    }

    #[test]
    fn a_track_left_and_entered_again_keeps_its_step() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        walk(&mut app, &[KeyCode::Enter]);
        press(&mut app, "jj");
        let step = step_here(&app);
        walk(&mut app, &[UP, KeyCode::Enter]);
        assert_eq!(step_here(&app), step);
    }

    #[test]
    fn left_leaves_the_diff_for_the_queue_beside_it_else_for_where_it_was_opened() {
        for (width, stop) in [(60, Zoom::AllTracks), (170, Zoom::Queue)] {
            let mut app = on_tracks(three_tracks());
            render(&mut app, width, 40);
            press(&mut app, "G");
            assert_eq!(walk(&mut app, &[KeyCode::Enter, KeyCode::Char('h')]), [Zoom::Diff, stop], "{width}");
        }
    }

    #[test]
    fn a_diff_entered_from_a_track_goes_back_through_the_track_beside_it() {
        for back in [KeyCode::Esc, KeyCode::Char('h')] {
            let mut app = on_tracks(three_tracks());
            render(&mut app, 110, 40);
            assert_eq!(walk(&mut app, &[KeyCode::Enter, KeyCode::Enter, back]), [Zoom::Track, Zoom::Diff, Zoom::Diff]);
            assert_eq!(app.focus, Focus::Tracks);
            assert_eq!(walk(&mut app, &[KeyCode::Esc; 3]), [Zoom::Track, Zoom::AllTracks, Zoom::Queue]);
        }
    }

    #[test]
    fn up_from_the_track_beside_a_diff_is_its_page() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        walk(&mut app, &[KeyCode::Enter, KeyCode::Enter, KeyCode::Esc]);
        press(&mut app, "j");
        let step = step_here(&app);
        assert_eq!(walk(&mut app, &[UP]), [Zoom::Track]);
        assert_eq!(step_here(&app), step);
    }

    #[test]
    fn a_stop_on_the_queue_forgets_the_way_back_to_the_tracks() {
        let mut app = on_tracks(three_tracks());
        render(&mut app, 170, 40);
        press(&mut app, "G");
        walk(&mut app, &[KeyCode::Enter]);
        let key = app.shown_key().cloned().unwrap();
        app.apply(opened(key));
        press(&mut app, "hzz");
        assert_eq!(walk(&mut app, &[KeyCode::Esc; 2]), [Zoom::Diff, Zoom::Queue], "out of zen, then out of the diff");
    }

    #[test]
    fn esc_goes_past_a_track_that_left_the_queue() {
        let mut app = on_tracks(three_tracks());
        walk(&mut app, &[KeyCode::Enter; 2]);
        app.apply(queue_answer(Some("acme/widgets"), many_tracks(1), false));
        assert_eq!(walk(&mut app, &[KeyCode::Esc]), [Zoom::AllTracks]);
    }

    #[test]
    fn the_command_opens_all_tracks_from_anywhere() {
        for mut app in [with_review(), with_queue()] {
            press(&mut app, ":tracks");
            assert_eq!(walk(&mut app, &[KeyCode::Enter]), [Zoom::AllTracks]);
        }
    }

    #[test]
    fn up_from_zen_leaves_zen() {
        let mut app = with_review();
        press(&mut app, "zz-");
        assert!(!app.layout.zen && app.zoom_here() == Zoom::AllTracks);
    }

    #[test]
    fn worktrees_have_no_tracks() {
        let mut app = local_app();
        let before = app.zoom_here();
        assert_eq!(walk(&mut app, &[UP]), [before]);
    }
}

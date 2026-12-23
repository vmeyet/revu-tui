//! The zoom and the way back: `-` goes up from a diff or a queue row to all tracks; `enter` goes in; `esc` goes back one
//! stop, the way the reader came.
use super::{Action, App, Focus, MrKey, QueueRow};

/// How far the reader zoomed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Zoom {
    Queue,
    AllTracks,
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
            Focus::Tracks => Zoom::AllTracks,
            Focus::Review | Focus::Side => Zoom::Diff,
        }
    }

    pub(super) fn go_in(&mut self, to: Zoom) {
        let from = self.zoom_here();
        if from != to {
            self.trail.go_in(from, to);
        }
        self.stand_at(to);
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
                Zoom::Diff => self.shown_key().is_some(),
            };
            if is_there {
                return self.stand_at(stop);
            }
        }
        self.stand_at(Zoom::Queue);
    }

    /// The keys reached the queue, whichever way: there is nothing left to go back to.
    pub(super) fn forget_trail_on_the_queue(&mut self) {
        if self.focus == Focus::Queue {
            self.trail = Trail::default();
        }
    }

    fn stand_at(&mut self, stop: Zoom) {
        self.focus = match stop {
            Zoom::Queue => Focus::Queue,
            Zoom::AllTracks => Focus::Tracks,
            Zoom::Diff => Focus::Review,
        };
        if self.focus == Focus::Tracks {
            self.mention_note = None;
            self.tracks.rest_cursor();
        }
    }

    /// `-`: from an MR up to its track, or to the tracks as they were left when it is in none.
    pub(super) fn zoom_out(&mut self) -> Vec<Action> {
        if self.zoom_here() == Zoom::AllTracks {
            self.did_nothing();
            return vec![];
        }
        if let Some(key) = self.mr_to_zoom_out_of() {
            self.tracks.select_track_of(&key);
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
        self.go_up(Zoom::AllTracks)
    }
}

#[cfg(test)]
mod tests {
    use super::Zoom;
    use crate::tui::app::TrackRow;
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

    /// The first step of the track under the cursor of all tracks.
    fn track_here(app: &App) -> String {
        let TrackRow::Track(track) = app.tracks.rows()[app.tracks.selected()] else { panic!("a track") };
        track.steps[0].id.to_string()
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
    fn enter_goes_in_and_esc_comes_back_the_same_way_to_the_same_row() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "GG");
        let row = app.tracks.selected();
        assert_eq!(walk(&mut app, &[KeyCode::Enter]), [Zoom::Diff]);
        let key = app.shown_key().cloned().unwrap();
        app.apply(opened(key));
        assert_eq!(walk(&mut app, &[KeyCode::Esc]), [Zoom::AllTracks]);
        assert_eq!(app.tracks.selected(), row);
        assert_eq!(walk(&mut app, &[KeyCode::Esc]), [Zoom::Queue]);
    }

    #[test]
    fn up_lands_on_the_track_of_the_mr_under_the_keys() {
        let mut app = in_queue_on(1521);
        walk(&mut app, &[UP]);
        assert_eq!(track_here(&app), "!1521", "from its folded stack in the queue");
        app.open_key(MrKey::new("acme/widgets", 72));
        walk(&mut app, &[UP]);
        assert_eq!(track_here(&app), "!71", "from a diff");
        app.open_key(MrKey::new("acme/widgets", 999));
        walk(&mut app, &[UP]);
        assert_eq!(track_here(&app), "!71", "an MR in no track leaves the cursor");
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
        let mut app = with_review();
        assert_eq!(walk(&mut app, &[UP, UP]), [Zoom::AllTracks; 2]);
        assert_eq!(walk(&mut app, &[KeyCode::Esc; 2]), [Zoom::Diff, Zoom::Queue]);
    }

    #[test]
    fn up_from_a_diff_opened_from_the_tracks_never_makes_esc_go_in_a_circle() {
        let mut app = on_tracks(three_tracks());
        assert_eq!(walk(&mut app, &[KeyCode::Enter, UP, KeyCode::Esc]), [Zoom::Diff, Zoom::AllTracks, Zoom::Queue]);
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

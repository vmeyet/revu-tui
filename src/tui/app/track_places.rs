//! `<`, `>` and `x` on all tracks: the reader moves their own up and down, and archives any. `enter` on the archive opens and closes it.
use super::track_rows::TrackRow;
use super::tracks::Showing;
use super::{Action, App};
use crate::act::{Act, Pane};
use crate::track::{Edit, moved_past_next};
use crossterm::event::KeyEvent;
use vtui::toward::Toward;

impl App {
    /// The keys that act on a whole track, for all tracks only; `None` for any other key.
    pub(super) fn handle_all_tracks_key(&mut self, key: KeyEvent) -> Option<Vec<Action>> {
        if self.tracks.showing != Showing::All {
            return None;
        }
        let act = self.act_here(Pane::AllTracks, key)?;
        if self.tracks.memory.is_none() {
            self.toast("still reading the tracks: try again");
            return Some(vec![]);
        }
        match act {
            Act::MoveTrackUp => Some(self.move_track(Toward::Previous)),
            Act::MoveTrackDown => Some(self.move_track(Toward::Next)),
            Act::ArchiveTrack => Some(self.archive_track()),
            _ => None,
        }
    }

    fn move_track(&mut self, toward: Toward) -> Vec<Action> {
        let Some(track) = self.tracks.whole_track_here().filter(|track| track.is_mine && !track.is_archived()) else {
            self.toast("only the cards of your tracks move");
            return vec![];
        };
        let today = self.today.date_naive();
        let past_next = |memory| moved_past_next(memory, &self.tracks.all, &track.id, toward, today);
        let Some(edits) = self.tracks.memory.as_deref().and_then(past_next) else {
            self.toast(if self.has_card_next(toward) { "no further: finished tracks stay last" } else { "no further" });
            return vec![];
        };
        self.edit_tracks(edits)
    }

    fn has_card_next(&self, toward: Toward) -> bool {
        let at = self.tracks.selected();
        let next = match toward {
            Toward::Next => Some(at + 1),
            Toward::Previous => at.checked_sub(1),
        };
        next.is_some_and(|next| matches!(self.tracks.rows().get(next), Some(TrackRow::Mine(_))))
    }

    /// The cursor follows a track out of the archive, and takes the row after one that goes in, so several go in a row.
    fn archive_track(&mut self) -> Vec<Action> {
        let Some(track) = self.tracks.whole_track_here() else {
            self.toast("x archives a track: go to its own row first");
            return vec![];
        };
        let done = if track.is_archived() { "back on the page" } else { "archived: x under ARCHIVED brings it back" };
        let (goes_in, at) = (!track.is_archived(), self.tracks.selected());
        let edit = Edit::of_archive(track, self.today.date_naive());
        self.toast(done);
        let saved = self.edit_track(edit);
        if goes_in {
            self.tracks.select(at);
        }
        saved
    }

    /// `false` when the cursor is not on the line of the archive.
    pub(super) fn toggle_archive_here(&mut self) -> bool {
        let is_on_it =
            self.tracks.showing == Showing::All && matches!(self.tracks.rows().get(self.tracks.selected()), Some(TrackRow::Archive { .. }));
        self.tracks.is_archive_open ^= is_on_it;
        is_on_it
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{FoundMr, MrState, Sections};
    use crate::track::Track;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;
    use crate::tui::app::track_rows::TrackRow;

    /// Two stacks of mine and the ones of omar and lea, the memory read, the cursor on the first card.
    fn with_two_of_mine() -> App {
        let sections = three_tracks();
        let export = |at| stacked(600 + at, "nina", "feat: import a report", ("import", at), 3);
        let mut app = on_tracks(Sections { mine: [sections.mine, vec![export(1), export(2)]].concat(), ..sections });
        app.apply(memory_lands());
        press(&mut app, "g");
        app
    }

    fn cards(app: &App) -> Vec<String> {
        let mine = |row: TrackRow<'_>| if let TrackRow::Mine(track) = row { Some(track.name.clone()) } else { None };
        app.tracks.rows().into_iter().filter_map(mine).collect()
    }

    fn archive(app: &App) -> Option<(usize, bool)> {
        app.tracks
            .rows()
            .into_iter()
            .find_map(|row| if let TrackRow::Archive { count, is_open } = row { Some((count, is_open)) } else { None })
    }

    fn name_here(app: &App) -> Option<String> {
        app.tracks.whole_track_here().map(|track: &Track| track.name.clone())
    }

    fn enter(app: &mut App) -> Vec<Action> {
        app.handle_key(code(KeyCode::Enter))
    }

    fn go_to(app: &mut App, is_it: impl Fn(&TrackRow<'_>) -> bool) {
        let at = app.tracks.rows().iter().position(is_it).unwrap();
        app.tracks.select(at);
    }

    #[test]
    fn a_key_moves_my_track_with_the_cursor_on_it_and_saves_its_place() {
        let mut app = with_two_of_mine();
        let (before, name) = (cards(&app), name_here(&app));
        let saved = press(&mut app, ">");
        assert!(saved.len() == 2 && saved.iter().all(|action| matches!(action, Action::EditTrack { scope: Some(_), .. })), "{saved:?}");
        assert_eq!((cards(&app), name_here(&app)), (before.iter().rev().cloned().collect(), name));
        assert_eq!((press(&mut app, ">"), toast(&app)), (vec![], "no further"));
        press(&mut app, "<");
        assert_eq!(cards(&app), before);
    }

    #[test]
    fn at_the_top_or_alone_a_track_goes_no_further() {
        let mut app = with_two_of_mine();
        assert_eq!((press(&mut app, "<"), toast(&app)), (vec![], "no further"));
        press(&mut app, "x");
        for key in ["<", ">"] {
            assert_eq!((press(&mut app, key), toast(&app)), (vec![], "no further"));
        }
    }

    #[test]
    fn a_track_over_a_finished_one_goes_no_further_and_is_told_why() {
        let mut app = with_two_of_mine();
        let merged =
            [1, 2].map(|at| FoundMr { mr: stacked(600 + at, "nina", "feat: import a report", ("import", at), 3), state: MrState::Merged });
        app.apply(queue_lands(three_tracks()));
        app.apply(Incoming::Unlisted { scope: app.scope(), ask: app.tracks.last_ask, found: merged.into() });
        press(&mut app, "g");
        assert_eq!((cards(&app).len(), press(&mut app, ">"), toast(&app)), (2, vec![], "no further: finished tracks stay last"));
    }

    #[test]
    fn with_the_archive_open_x_leaves_the_cursor_in_place_so_several_go_in_a_row() {
        let mut app = with_two_of_mine();
        go_to(&mut app, |row| matches!(row, TrackRow::Other(_)));
        press(&mut app, "xG");
        enter(&mut app);
        press(&mut app, "g");
        let second = cards(&app)[1].clone();
        press(&mut app, "x");
        assert_eq!(name_here(&app), Some(second));
        press(&mut app, "x");
        assert_eq!((cards(&app), archive(&app)), (vec![], Some((3, true))));
    }

    #[test]
    fn only_a_card_of_mine_moves() {
        let mut app = with_two_of_mine();
        for is_it in [|row: &TrackRow<'_>| matches!(row, TrackRow::Other(_)), |row: &TrackRow<'_>| matches!(row, TrackRow::Waiting(_))] {
            go_to(&mut app, is_it);
            assert_eq!((press(&mut app, "<"), toast(&app)), (vec![], "only the cards of your tracks move"));
        }
    }

    #[test]
    fn x_puts_a_track_in_the_closed_archive_and_x_there_brings_it_back() {
        let mut app = with_two_of_mine();
        let (before, name) = (cards(&app), name_here(&app));
        assert_eq!(press(&mut app, "x").len(), 1);
        assert_eq!((cards(&app), archive(&app)), (before[1..].to_vec(), Some((1, false))));
        assert_eq!(name_here(&app).as_ref(), Some(&before[1]), "the cursor is on the card that took its place");
        press(&mut app, "G");
        assert_eq!(enter(&mut app), []);
        assert_eq!((archive(&app), app.tracks.shows_one()), (Some((1, true)), false));
        press(&mut app, "j");
        assert_eq!(name_here(&app), name);
        press(&mut app, "x");
        assert_eq!((cards(&app), archive(&app), name_here(&app)), (before, None, name));
    }

    #[test]
    fn enter_closes_the_archive_again() {
        let mut app = with_two_of_mine();
        press(&mut app, "xG");
        enter(&mut app);
        enter(&mut app);
        assert_eq!(archive(&app), Some((1, false)));
    }

    #[test]
    fn an_archived_track_of_somebody_else_leaves_the_others_and_its_review_still_waits_on_me() {
        let mut app = with_two_of_mine();
        go_to(&mut app, |row| matches!(row, TrackRow::Other(track) if track.steps[0].id.to_string() == "!71"));
        press(&mut app, "x");
        assert!(!app.tracks.rows().iter().any(|row| matches!(row, TrackRow::Other(track) if track.steps[0].id.to_string() == "!71")));
        assert!(app.tracks.rows().iter().any(|row| matches!(row, TrackRow::Waiting(waiting) if waiting.step.id.to_string() == "!72")));
    }

    #[test]
    fn an_archived_plan_starts_nothing() {
        let mut app = on_plan();
        app.apply(memory_lands());
        let startable = |app: &App| app.tracks.rows().iter().filter(|row| matches!(row, TrackRow::Startable(_))).count();
        assert!(startable(&app) > 0);
        press(&mut app, "gx");
        assert_eq!(startable(&app), 0);
    }

    #[test]
    fn x_on_a_step_or_on_the_archive_archives_nothing() {
        let mut app = with_two_of_mine();
        press(&mut app, "x");
        for is_it in
            [|row: &TrackRow<'_>| matches!(row, TrackRow::Waiting(_)), |row: &TrackRow<'_>| matches!(row, TrackRow::Archive { .. })]
        {
            go_to(&mut app, is_it);
            assert_eq!((press(&mut app, "x"), toast(&app)), (vec![], "x archives a track: go to its own row first"));
        }
    }

    #[test]
    fn a_place_given_before_the_memory_was_read_is_refused() {
        let mut app = with_two_of_mine();
        app.tracks.memory = None;
        for key in [">", "x"] {
            assert_eq!((press(&mut app, key), toast(&app)), (vec![], "still reading the tracks: try again"));
        }
    }

    #[test]
    fn up_from_an_mr_of_an_archived_track_ends_on_the_archive() {
        let mut app = with_two_of_mine();
        press(&mut app, "x");
        app.tracks.open_on_mr(&MrKey::new("acme/widgets", 411));
        app.tracks.showing = Showing::Track;
        press(&mut app, "-");
        assert!(matches!(app.tracks.rows()[app.tracks.selected()], TrackRow::Archive { .. }));
    }

    #[test]
    fn the_archive_at_every_width() {
        let mut app = with_two_of_mine();
        press(&mut app, "x");
        go_to(&mut app, |row| matches!(row, TrackRow::Other(_)));
        press(&mut app, "xG");
        insta::assert_snapshot!("archive_closed_60", render(&mut app, 60, 24));
        enter(&mut app);
        press(&mut app, "G");
        insta::assert_snapshot!("archive_open_60", render(&mut app, 60, 24));
        insta::assert_snapshot!("archive_open_110", render(&mut app, 110, 24));
    }
}

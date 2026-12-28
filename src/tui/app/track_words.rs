//! `e` and `E` on a track, `:name` and `:describe`: the reader's own name and description of it, typed in the palette. Only
//! revu's cache holds them: neither the plan file nor the forge changes.
use super::{Action, App, Focus};
use crate::track::{Edit, Memory, Track, TrackField, TrackText};
use crate::tui::palette::{Mode, Palette};

impl App {
    /// The palette on the command that writes `field`, with what the track says now, to edit in place.
    pub(super) fn ask_track_text(&mut self, field: TrackField) {
        let Some(track) = self.track_to_edit().cloned() else { return self.did_nothing() };
        let mut palette = Palette::new(Mode::Commands, self.palette_history.clone());
        format!("{} {}", field.command(), track.text_of(field)).chars().for_each(|c| palette.type_char(c));
        self.show_palette(palette);
        self.edited_track = Some(Box::new(track));
    }

    /// `:name …` and `:describe …` on the track `e` picked, else on the one under the cursor; with no text, they ask for it.
    pub(super) fn set_track_text(&mut self, field: TrackField, typed: &str) -> Vec<Action> {
        let picked = self.edited_track.take();
        let text = TrackText::parse(typed);
        if picked.is_none() && text.is_none() {
            self.ask_track_text(field);
            return vec![];
        }
        let Some(track) = picked.map(|track| *track).or_else(|| self.track_to_edit().cloned()) else { return vec![] };
        if self.tracks.memory.is_none() {
            self.toast("still reading the tracks: try again");
            return vec![];
        }
        if text == TrackText::parse(track.text_of(field)) {
            self.toast(format!("{} unchanged", field.word()));
            return vec![];
        }
        let done = if text.is_some() { "saved" } else { "back to the one revu gives it" };
        self.toast(format!("{} {done}", field.word()));
        self.edit_track(Edit::of_track(&track, field, text, self.today.date_naive()))
    }

    pub(super) fn edit_track(&mut self, edit: Edit) -> Vec<Action> {
        self.edit_tracks(vec![edit])
    }

    /// On the screen at once, and in the cache.
    pub(super) fn edit_tracks(&mut self, edits: Vec<Edit>) -> Vec<Action> {
        self.change_memory(|memory| edits.iter().fold(memory, Memory::with_edit));
        self.rebuild_tracks();
        self.next_save += 1;
        let (scope, order) = (self.scope(), self.next_save);
        edits.into_iter().map(|edit| Action::EditTrack { scope: scope.clone(), edit: Box::new(edit), order }).collect()
    }

    /// Why `:name` and `:describe` have no track to write to.
    pub(super) fn track_edit_refusal(&self) -> Option<String> {
        let has_track = self.edited_track.is_some() || self.track_to_edit().is_some();
        (!has_track).then(|| "go to a track first: press -".to_owned())
    }

    /// The track under the cursor, or the one the diff was opened from while it reads.
    fn track_to_edit(&self) -> Option<&Track> {
        let is_of_the_diff = matches!(self.focus, Focus::Review | Focus::Side) && self.tracks.is_beside_the_diff();
        (self.focus == Focus::Tracks || is_of_the_diff).then(|| self.tracks.track_here()).flatten()
    }
}

impl TrackField {
    pub(crate) fn command(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Description => "describe",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Description => "description",
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::Sections;
    use crate::track::TrackField;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    /// The page of the bulk export plan, its memory read.
    fn on_page() -> App {
        let mut app = on_tracks(stack_of_the_plan());
        app.apply_all([memory_lands(), plan_lands()]);
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        app
    }

    /// `key`, then the offered text replaced with `text`, then `enter`.
    fn edit(app: &mut App, key: &str, text: &str) -> Vec<Action> {
        press(app, key);
        let line = app.palette.as_ref().unwrap().input().to_owned();
        let offered = line.split_once(' ').unwrap().1.chars().count();
        (0..offered).for_each(|_| _ = app.handle_key(code(KeyCode::Backspace)));
        press(app, text);
        app.handle_key(code(KeyCode::Enter))
    }

    fn shown(app: &App) -> (String, String) {
        let track = app.tracks.page().unwrap().0;
        (track.name.clone(), track.text_of(TrackField::Description).to_owned())
    }

    #[test]
    fn e_offers_the_name_and_big_e_the_description() {
        let mut app = on_page();
        press(&mut app, "e");
        assert_eq!(app.palette.as_ref().unwrap().input(), "name Bulk export");
        app.handle_key(code(KeyCode::Esc));
        press(&mut app, "E");
        assert_eq!(app.palette.as_ref().unwrap().input(), "describe Anyone can export a report of any size, with no timeout.");
    }

    #[test]
    fn what_i_write_shows_at_once_and_is_saved() {
        let mut app = on_page();
        let saved = edit(&mut app, "e", "Exports");
        assert!(matches!(saved.as_slice(), [Action::EditTrack { scope: Some(_), .. }]), "{saved:?}");
        edit(&mut app, "E", "For the finance team");
        assert!(line_with(&mut app, "Tracks ›").contains("Exports"));
        assert!(render(&mut app, 110, 24).contains("For the finance team"));
        assert_eq!(toast(&app), "description saved");
    }

    #[test]
    fn an_emptied_field_goes_back_to_what_the_plan_says() {
        let mut app = on_page();
        let before = shown(&app);
        edit(&mut app, "e", "Exports");
        edit(&mut app, "E", "For finance");
        assert_eq!(shown(&app), ("Exports".to_owned(), "For finance".to_owned()));
        edit(&mut app, "e", "");
        edit(&mut app, "E", "");
        assert_eq!((shown(&app), toast(&app)), (before, "description back to the one revu gives it"));
    }

    #[test]
    fn the_same_text_saves_nothing() {
        let mut app = on_page();
        press(&mut app, "e");
        assert_eq!((app.handle_key(code(KeyCode::Enter)), toast(&app)), (vec![], "name unchanged"));
    }

    #[test]
    fn the_same_text_saves_nothing_when_the_plan_of_the_stack_lands_meanwhile() {
        for key in ["e", "E"] {
            let mut app = on_tracks(stack_of_the_plan());
            app.apply(memory_lands());
            press(&mut app, key);
            app.apply(plan_lands());
            assert_ne!(app.edited_track.as_ref().unwrap().name, app.tracks.all[0].name, "the plan gave it another name");
            assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
            assert!(toast(&app).ends_with("unchanged"), "{}", toast(&app));
        }
    }

    #[test]
    fn a_track_under_the_cursor_of_all_tracks_takes_a_name_too() {
        let mut app = on_tracks(three_tracks());
        app.apply(memory_lands());
        press(&mut app, "g");
        edit(&mut app, "e", "Exports");
        assert!(render(&mut app, 110, 28).contains("▎ Exports "));
    }

    #[test]
    fn a_name_goes_to_the_track_it_was_typed_for_when_a_refresh_moves_the_cursor() {
        let mut app = on_tracks(three_tracks());
        app.apply(memory_lands());
        press(&mut app, "g");
        press(&mut app, "e");
        app.apply(queue_answer(Some("acme/widgets"), Sections { mine: vec![], ..three_tracks() }, false));
        press(&mut app, "!");
        app.handle_key(code(KeyCode::Enter));
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        assert_eq!(app.tracks.all.iter().filter(|track| track.name.ends_with('!')).map(|track| track.steps.len()).collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn a_name_typed_before_the_memory_was_read_is_refused() {
        let mut app = on_tracks(three_tracks());
        assert_eq!((edit(&mut app, "e", "Exports"), toast(&app)), (vec![], "still reading the tracks: try again"));
    }

    #[test]
    fn the_commands_need_a_track_and_a_text() {
        let mut app = with_queue();
        press(&mut app, ":name Exports");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(toast(&app), "go to a track first: press -");
        let mut app = on_page();
        press(&mut app, ":name");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!(app.palette.as_ref().unwrap().input(), "name Bulk export", "it asks for the text");
    }

    #[test]
    fn a_name_backspaced_away_is_written_to_no_track() {
        let mut app = on_tracks(three_tracks());
        app.apply(memory_lands());
        press(&mut app, "ge");
        while app.palette.is_some() {
            app.handle_key(code(KeyCode::Backspace));
        }
        let first = app.tracks.track_here().unwrap().id.clone();
        press(&mut app, "G");
        let next = app.tracks.track_here().unwrap().id.clone();
        press(&mut app, ":name Exports");
        app.handle_key(code(KeyCode::Enter));
        let named = app.tracks.all.iter().find(|track| track.name == "Exports").unwrap();
        assert_eq!((named.id == first, named.id == next), (false, true));
    }

    #[test]
    fn a_step_copied_for_whoever_builds_it_says_the_plans_own_name() {
        let mut app = on_page();
        edit(&mut app, "e", "Secret");
        let track = app.tracks.page().unwrap().0;
        let brief = track.steps.iter().find_map(|step| track.brief(step)).unwrap();
        assert!(brief.starts_with("Bulk export"), "{brief}");
    }

    #[test]
    fn name_typed_in_the_diff_of_a_track_names_that_track() {
        let mut app = on_page();
        select_step(&mut app, "B");
        let key = app.tracks.mr_to_open().unwrap().key();
        app.handle_key(code(KeyCode::Enter));
        app.apply(opened(key));
        assert_eq!(app.focus, Focus::Review);
        assert_eq!(command(&mut app, ":name Exports").len(), 1);
        assert_eq!(app.tracks.page().unwrap().0.name, "Exports");
    }
}

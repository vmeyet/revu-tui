//! One track, `enter` on it or `-` from one of its MRs: its steps as a graph.
use crate::track::{Graph, Stage, Step, StepId, Track, TrackId};

/// Where the reader is in one track; what it shows comes from the track itself.
#[derive(Debug)]
pub(crate) struct TrackPage {
    pub(super) id: TrackId,
    /// The step under the cursor, by id: a refresh may move its row.
    pub(super) step: StepId,
    /// Laid out when the track changes, never per frame.
    pub(crate) graph: Graph,
    pub(crate) scroll: usize,
}

impl TrackPage {
    /// `track` with the cursor on `step`, else on the one to look at first.
    pub(super) fn new(track: &Track, step: Option<StepId>) -> Self {
        let step = step.unwrap_or_else(|| step_to_look_at(track));
        Self { id: track.id.clone(), step, graph: track.graph(), scroll: 0 }
    }

    /// The page once its track, `before`, became `track`: the cursor follows the MR of its step to
    /// another step; when both left, it takes the step now in its place.
    pub(super) fn refreshed(self, before: Option<&Track>, track: &Track) -> Self {
        let graph = track.graph();
        let was = before.and_then(|before| self.step_in(before));
        let now = was.map_or_else(|| self.step_in(track), |was| track.step_now(was));
        let in_its_place = || {
            let row = self.selected(before?).min(graph.rows.len().checked_sub(1)?);
            Some(&track.steps[graph.rows[row].step])
        };
        let step = now.or_else(in_its_place).map_or_else(|| step_to_look_at(track), |step| step.id.clone());
        Self { id: track.id.clone(), step, graph, ..self }
    }

    /// The row under the cursor.
    pub(crate) fn selected(&self, track: &Track) -> usize {
        self.graph.rows.iter().position(|row| track.steps[row.step].id == self.step).unwrap_or_default()
    }

    pub(super) fn step_in<'a>(&self, track: &'a Track) -> Option<&'a Step> {
        track.steps.iter().find(|step| step.id == self.step)
    }

    pub(super) fn select(&mut self, row: usize, track: &Track) {
        if row != self.selected(track)
            && let Some(row) = self.graph.rows.get(row)
        {
            self.step = track.steps[row.step].id.clone();
        }
    }
}

/// What waits on me first, else what can start, else the first step not merged.
fn step_to_look_at(track: &Track) -> StepId {
    let first = |wanted: fn(Stage) -> bool| track.steps.iter().find(|step| wanted(step.stage));
    let step = track.first_on_me().or_else(|| first(|stage| stage == Stage::CanStart)).or_else(|| first(|stage| stage != Stage::Merged));
    step.unwrap_or(&track.steps[0]).id.clone()
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;
    use ratatui::style::Modifier;

    /// The bulk export plan open on its step `id`.
    fn on_step(id: &str) -> App {
        let mut app = on_plan();
        app.handle_key(code(KeyCode::Enter));
        let (track, page) = app.tracks.page().unwrap();
        let row = page.graph.rows.iter().position(|row| track.steps[row.step].id.to_string() == id).unwrap();
        app.tracks.select(row);
        app
    }

    fn step_here(app: &App) -> String {
        let (track, page) = app.tracks.page().unwrap();
        page.step_in(track).unwrap().id.to_string()
    }

    #[test]
    fn a_track_at_every_width() {
        insta::assert_snapshot!("track_60", render(&mut on_step("B"), 60, 40));
        insta::assert_snapshot!("track_110", render(&mut on_step("B"), 110, 40));
        insta::assert_snapshot!("track_170", render(&mut on_step("D"), 170, 46));
    }

    #[test]
    fn a_stack_shows_as_a_graph_too() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        insta::assert_snapshot!("stack_110", render(&mut app, 110, 24));
    }

    #[test]
    fn a_dot_takes_the_colour_of_who_moves_its_step() {
        let mut app = on_step("B");
        let theme = app.theme;
        let buffer = render_buffer(&mut app, 60, 40);
        let colour = |text: &str| cell_of(&buffer, text).fg;
        assert_eq!((colour("◐"), colour("├─●"), colour("●"), colour("×")), (theme.warn, theme.faded, theme.success, theme.danger));
        assert!(cell_of(&buffer, "stream the rows  ").modifier.contains(Modifier::BOLD), "the step under the cursor");
    }

    #[test]
    fn enter_on_a_step_opens_its_mr_and_says_when_it_has_none() {
        let mut app = on_step("B");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(MrKey::new("acme/widgets", 420))]);
        for (step, why) in [("C", "no MR on C yet · y copies its brief"), ("A", "A is merged: the queue holds only open MRs")] {
            let mut app = on_step(step);
            assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
            assert_eq!((toast(&app), step_here(&app)), (why, step.to_owned()));
        }
    }

    #[test]
    fn y_copies_the_link_of_the_step_or_its_brief_and_nothing_once_merged() {
        let copied = |id: &str| match press(&mut on_step(id), "y").as_slice() {
            [Action::Copy { text, .. }] => Some(text.lines().last().unwrap().to_owned()),
            _ => None,
        };
        assert_eq!(copied("B").as_deref(), Some("https://gitlab.com/acme/widgets/-/merge_requests/420"));
        assert_eq!(copied("D"), Some(format!("Plan: {PLAN}#D")), "it waits, and may still be handed out");
        assert_eq!(copied("A"), None);
    }

    #[test]
    fn enter_on_a_step_that_can_start_opens_its_track_there() {
        let mut app = on_plan();
        press(&mut app, "G");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!(step_here(&app), "C");
    }

    #[test]
    fn a_click_picks_a_step_and_the_wheel_walks_them() {
        let mut app = on_step("p1");
        click_row(&mut app, List::Tracks, 2);
        assert_eq!(step_here(&app), "B");
        wheel(&mut app, true, 20, 5);
        assert_eq!(step_here(&app), "C");
    }

    #[test]
    fn a_step_that_left_gives_the_cursor_to_the_one_in_its_place_under_the_new_id_of_the_track() {
        let mut app = on_tracks(three_tracks());
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(step_here(&app), "!411");
        let mut merged = three_tracks();
        merged.mine.remove(0);
        app.apply(queue_answer(Some("acme/widgets"), merged, false));
        assert_eq!(step_here(&app), "!412");
        app.apply(queue_answer(Some("acme/widgets"), three_tracks(), false));
        assert_eq!(step_here(&app), "!412", "the same step, whatever comes above it");
    }

    #[test]
    fn a_stack_that_joins_a_plan_keeps_the_cursor_on_the_mr_of_its_step() {
        let mut app = on_tracks(stack_of_the_plan());
        press(&mut app, "g");
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "G");
        assert_eq!(step_here(&app), "!432");
        app.apply(plan_lands());
        assert_eq!(step_here(&app), "D");
    }

    #[test]
    fn a_track_that_leaves_the_queue_says_so_and_waits_for_its_return() {
        let mut app = on_step("D");
        let sections = app.sections.clone().unwrap();
        app.apply(queue_answer(Some("acme/widgets"), Sections::default(), false));
        assert!(render(&mut app, 60, 24).contains("this track left the queue"));
        assert_eq!((press(&mut app, "jGoy"), app.handle_key(code(KeyCode::Enter))), (vec![], vec![]));
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        assert_eq!(step_here(&app), "D");
    }

    #[test]
    fn a_long_track_scrolls_to_its_last_step_and_what_to_check() {
        let mut app = on_step("p1");
        press(&mut app, "G");
        let screen = render(&mut app, 60, 24);
        assert!(screen.contains("Tell support") && screen.contains("TO CHECK · 1"), "{screen}");
    }

    #[test]
    fn a_page_of_any_size_draws() {
        let mut app = on_step("D");
        for (width, height) in [(1, 1), (8, 5), (24, 16), (89, 19), (90, 12), (300, 6)] {
            render(&mut app, width, height);
        }
    }

    #[test]
    fn share_takes_the_mr_of_the_step_and_not_the_commit_the_page_hides() {
        let mut app = with_commit_diff();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: three_tracks(), opened: HashMap::new(), cached: false });
        app.share_targets = vec![share_target(None)];
        app.show_all_tracks();
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, ":share");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.sharing.take().unwrap().fields.reference, "!411");
    }
}

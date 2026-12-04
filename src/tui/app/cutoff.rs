//! The age cutoff, `s`: the queue hides MRs with no recent activity, except pins and what asks me for a review.
use super::App;
use crate::forge::QueueMr;
use chrono::{DateTime, TimeDelta, Utc};

/// MRs with no activity for more than `days` hide while it is on. It starts on with every revu, as `*` starts on the
/// checkout's project: neither is saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cutoff {
    pub(crate) days: u32,
    pub(crate) on: bool,
}

impl Cutoff {
    pub(crate) fn new(days: u32) -> Self {
        Self { days, on: true }
    }

    fn hides(self, mr: &QueueMr, today: DateTime<Utc>) -> bool {
        self.on && today - mr.updated_at > TimeDelta::days(self.days.into())
    }

    /// What the queue title carries while it is on: `≤7d`.
    pub(crate) fn label(self) -> Option<String> {
        self.on.then(|| format!("≤{}d", self.days))
    }
}

impl App {
    /// `s`: hide the quiet MRs, or show them again; the cursor stays on its MR while it shows.
    pub(super) fn toggle_cutoff(&mut self) {
        let here = self.selected_mr().map(QueueMr::key);
        self.cutoff.on = !self.cutoff.on;
        let row = here.and_then(|key| self.queue_rows().iter().position(|row| row.shows(&key)));
        self.queue_selected = row.unwrap_or(self.queue_selected);
        self.queue_settle();
    }

    /// Whether the cutoff hides `mr` from `section`. Pins, To review and Ready always show: a review request, by the
    /// forge or by a ready source, is the one signal nobody sends by accident, and the rules already move the quiet
    /// MRs that do not ask me to OTHER.
    pub(super) fn hidden_by_cutoff(&self, section: &str, mr: &QueueMr) -> bool {
        !matches!(section, "TO REVIEW" | "READY") && !self.is_pinned(mr) && self.cutoff.hides(mr, self.today)
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    /// The scoped queue seen a fortnight after its MRs last moved.
    fn a_fortnight_later() -> App {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        app.today = today() + chrono::TimeDelta::days(14);
        app
    }

    fn shown(app: &App) -> Vec<u64> {
        app.queue_rows()
            .iter()
            .filter_map(|row| match row {
                QueueRow::Mr(mr) | QueueRow::Stacked(mr) => Some(mr.number),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_cutoff_hides_an_mr_quiet_for_longer() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        assert!(shown(&app).contains(&41), "{:?}", shown(&app));
        app.today = today() + chrono::TimeDelta::days(8);
        assert!(!shown(&app).contains(&41), "{:?}", shown(&app));
    }

    #[test]
    fn a_pinned_mr_shows_past_the_cutoff() {
        let mut app = a_fortnight_later();
        app.pins.insert(app.sections.as_ref().unwrap().mine[0].key());
        assert!(shown(&app).contains(&41), "{:?}", shown(&app));
    }

    #[test]
    fn an_mr_that_asks_me_for_a_review_shows_past_the_cutoff() {
        let app = a_fortnight_later();
        assert_eq!(shown(&app), [42], "To review alone stays");
    }

    #[test]
    fn an_mr_a_ready_source_names_shows_past_the_cutoff() {
        let mut app = a_fortnight_later();
        let mut sections = app.sections.clone().unwrap();
        sections.ready = vec![sections.open[0].clone()];
        app.apply(queue_answer(Some("acme/widgets"), sections.clone(), false));
        assert!(shown(&app).contains(&sections.ready[0].number), "{:?}", shown(&app));
    }

    #[test]
    fn s_shows_the_quiet_mrs_and_hides_them_again() {
        let mut app = a_fortnight_later();
        let hidden = shown(&app).len();
        assert_eq!(press(&mut app, "s"), vec![]);
        assert!(shown(&app).len() > hidden);
        press(&mut app, "s");
        assert_eq!(shown(&app).len(), hidden);
    }

    #[test]
    fn s_keeps_the_cursor_on_its_mr_as_rows_appear_above_it() {
        let mut app = a_fortnight_later();
        let mut sections = app.sections.clone().unwrap();
        sections.open[0].updated_at = app.today;
        let fresh = sections.open[0].number;
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        press(&mut app, "G");
        while app.selected_mr().map(|mr| mr.number) != Some(fresh) {
            press(&mut app, "k");
        }
        press(&mut app, "s");
        assert_eq!(app.selected_mr().map(|mr| mr.number), Some(fresh));
    }

    #[test]
    fn the_queue_title_shows_the_cutoff_and_how_many_it_hides() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        assert!(render(&mut app, 120, 20).contains("Queue · acme/widgets · ≤7d "));
        app.today = today() + chrono::TimeDelta::days(14);
        assert!(app.queue_view_label().is_some_and(|label| label.starts_with("≤7d · ") && label.ends_with(" hidden")));
        press(&mut app, "s");
        assert_eq!(app.queue_view_label(), None);
    }
}

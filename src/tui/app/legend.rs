//! The legend of the marks the `?` help shows under the keys: those the queue's rows keep right now, or those of the tracks.
//! The status row explains the marks of the row under the cursor (`ui::draw_status`, from `Marks::under_cursor`).
use super::{App, Focus};
use crate::tui::marks::{self, Glyph, SLOTS, STEP_MARKS, Slot};

impl App {
    /// The marks the `?` help explains, in the order a row draws them; over a diff, the coverage bars when it shows them.
    pub(crate) fn legend(&self) -> Vec<Glyph> {
        let shown: fn(&Self, Slot) -> bool = match self.focus {
            Focus::Queue => Self::shows_slot,
            Focus::Tracks if self.tracks.shows_one() => {
                let slots = [Slot::Session, Slot::Approval, Slot::Badge]
                    .into_iter()
                    .filter(|slot| *slot != Slot::Session || !self.sessions.is_empty());
                let marks = slots.flat_map(Slot::glyphs).chain(STEP_MARKS.map(marks::dot));
                return marks.chain(self.shows_overviews().then_some(marks::AI)).collect();
            }
            Focus::Tracks => |app, slot| match slot {
                Slot::Step | Slot::Approval | Slot::Badge => true,
                Slot::Session => !app.sessions.is_empty(),
                Slot::Ai => app.shows_overviews(),
                Slot::Jev | Slot::Mention | Slot::Uncommitted | Slot::Coverage => false,
            },
            Focus::Review | Focus::Side => {
                let shows_bars = self.coverage_on_screen().is_some();
                return shows_bars.then(|| marks::coverage_marks(self.ascii)).into_iter().flatten().collect();
            }
        };
        SLOTS.into_iter().filter(|slot| shown(self, *slot)).flat_map(Slot::glyphs).collect()
    }

    fn shows_overviews(&self) -> bool {
        self.tracks.all.iter().any(|track| track.overview.is_some())
    }

    /// Whether the queue's rows keep `slot` now, the rows and the legend alike: worktree rows hold only a session and uncommitted work.
    pub(crate) fn shows_slot(&self, slot: Slot) -> bool {
        let forge = !self.is_local();
        match slot {
            Slot::Session => self.shows_sessions(),
            Slot::Jev => forge && self.triaged(),
            Slot::Mention => forge && self.shows_mentions(),
            Slot::Approval | Slot::Badge => forge,
            Slot::Uncommitted => !forge,
            Slot::Step | Slot::Ai | Slot::Coverage => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;
    use crate::tui::marks::{self, Slot};
    use ratatui::buffer::Cell;

    /// The status row, the last of the screen.
    fn status(app: &mut App) -> String {
        render(app, 120, 30).lines().last().unwrap_or_default().to_owned()
    }

    /// The queue, the cursor on its first MR, which I approved, whose pipeline failed and which moved since I opened it.
    fn on_a_failed_mr_with_news() -> App {
        let mut sections = sections();
        let mr = &mut sections.to_review[0];
        mr.pipeline = Some(PipelineStatus::Failed);
        mr.approved_by = vec!["nina".into()];
        let opened = HashMap::from([(mr.key(), mr.updated_at - chrono::TimeDelta::hours(1))]);
        let mut app = app();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections, opened, cached: false });
        app.queue_first();
        app
    }

    #[test]
    fn the_status_row_explains_the_marks_of_the_row_under_the_cursor() {
        let mut app = on_a_failed_mr_with_news();
        let status = status(&mut app);
        assert!(status.contains("✓ your MR is approved, or you approved theirs · ✗ pipeline failed or conflicts"), "{status}");
        assert!(!status.contains("new activity"), "the row shows its most pressing badge alone, and so does its status: {status}");
        assert!(!status.contains("gitlab.com"), "{status}");
    }

    #[test]
    fn the_status_row_explains_the_marks_of_a_folded_stack() {
        let mut app = stacked_app();
        app.queue_selected = stack_row(&app);
        let status = status(&mut app);
        assert!(status.contains("✗ pipeline failed or conflicts"), "{status}");
    }

    #[test]
    fn a_toast_takes_the_status_row_over_the_marks() {
        let mut app = on_a_failed_mr_with_news();
        app.toast("link copied");
        let status = status(&mut app);
        assert!(status.contains("link copied") && !status.contains("pipeline failed"), "{status}");
    }

    #[test]
    fn the_status_row_says_the_host_and_me_on_a_row_with_no_mark_and_away_from_the_queue() {
        let mut quiet = with_queue();
        quiet.queue_first();
        assert!(status(&mut quiet).starts_with(" gitlab.com · nina"));
        let mut diff = on_a_failed_mr_with_news();
        diff.focus = Focus::Review;
        assert!(status(&mut diff).starts_with(" gitlab.com · nina"));
    }

    /// Whether the open help lists the marks of `slot`, each with its meaning.
    fn lists(app: &mut App, slot: Slot) -> bool {
        let screen = render(app, 160, 60);
        slot.glyphs().iter().all(|glyph| screen.contains(&format!("{}  {}", glyph.symbol, glyph.means)))
    }

    #[test]
    fn the_help_explains_the_marks_from_the_queue_only() {
        let mut queue = with_queue();
        press(&mut queue, "?");
        assert!(render(&mut queue, 160, 60).contains("MARKS"));
        assert!(lists(&mut queue, Slot::Approval) && lists(&mut queue, Slot::Badge));
        let mut diff = with_review();
        press(&mut diff, "?");
        assert!(!render(&mut diff, 160, 60).contains("MARKS"));
    }

    #[test]
    fn the_help_leaves_out_the_marks_of_slots_the_queue_does_not_keep() {
        let mut app = with_queue();
        press(&mut app, "?");
        assert!(!lists(&mut app, Slot::Mention), "no mention waits");
        assert!(!lists(&mut app, Slot::Uncommitted), "not on `revu local`");
    }

    #[test]
    fn the_help_explains_jev_marks_only_once_jev_marks_the_queue() {
        let mut app = App::new(Settings { triage: true, ..settings() });
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: sections(), opened: HashMap::new(), cached: false });
        press(&mut app, "?");
        assert!(!lists(&mut app, Slot::Jev));
        let mr = app.sections.clone().unwrap().to_review[0].clone();
        let verdict = crate::ai::triage::Verdict { urgency: 2.9, size: crate::ai::triage::Size::Focused, seen: mr.updated_at };
        app.apply(Incoming::Triaged { key: mr.key(), verdict });
        assert!(lists(&mut app, Slot::Jev));
    }

    #[test]
    fn the_help_explains_session_marks_only_once_a_session_has_a_state() {
        let mut app = with_queue();
        press(&mut app, "?");
        assert!(!lists(&mut app, Slot::Session));
        app.apply(sessions_in([(mr_key(), crate::agent::SessionState::Working)]));
        assert!(lists(&mut app, Slot::Session));
    }

    #[test]
    fn the_help_paints_a_mark_as_its_row_does() {
        let mut app = with_queue();
        press(&mut app, "?");
        let buffer = render_buffer(&mut app, 160, 60);
        let cells = buffer.content();
        let failed = marks::badge(Badge::Failed);
        let legend_line = |at: &usize| cells[*at..].iter().take(4).map(Cell::symbol).collect::<String>() == "✗  p";
        let at = (0..cells.len()).find(legend_line).unwrap();
        assert_eq!(cells[at].fg, failed.style(&app.theme).fg.unwrap());
        assert!(!cells[at].modifier.contains(ratatui::style::Modifier::BOLD), "not bold as a key is");
    }

    #[test]
    fn on_revu_local_the_legend_explains_the_worktree_mark_alone() {
        let mut app = local_app();
        app.focus = Focus::Queue;
        let means: Vec<&str> = app.legend().iter().map(|glyph| glyph.means).collect();
        assert_eq!(means, [marks::UNCOMMITTED.means]);
    }

    #[test]
    fn the_help_scrolls_down_to_the_last_mark() {
        let mut app = with_queue();
        press(&mut app, "?");
        let draft = marks::badge(Badge::Draft);
        let line = format!("{}  {}", draft.symbol, draft.means);
        assert!(!render(&mut app, 80, 24).contains(&line));
        press(&mut app, "G");
        assert!(render(&mut app, 80, 24).contains(&line));
    }
}

//! The legend of the queue's marks the `?` help shows under the keys: only from the queue, and only the slots its rows
//! keep right now.
use super::{App, Focus};
use crate::tui::marks::{Glyph, SLOTS, Slot};

impl App {
    /// The marks the `?` help explains, in the order a row draws them; none away from the queue.
    pub(crate) fn legend(&self) -> Vec<Glyph> {
        if self.focus != Focus::Queue {
            return vec![];
        }
        SLOTS.into_iter().filter(|slot| self.shows_slot(*slot)).flat_map(Slot::glyphs).collect()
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
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;
    use crate::tui::marks::{self, Slot};
    use ratatui::buffer::Cell;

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
        app.apply(Incoming::SessionStates([(mr_key(), crate::agent::SessionState::Working)].into()));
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

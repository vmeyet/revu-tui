//! An MR merged or closed, open on screen: it still takes comments, replies and reactions, and nothing that settles it.
use super::App;

impl App {
    pub(super) fn is_finished(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.review.mr.state.is_finished())
    }

    /// Why the open MR takes nothing but comments and reactions: `this MR is merged`; `None` while it is open.
    pub(crate) fn finished_reason(&self) -> Option<String> {
        self.open.as_ref()?.review.mr.state.finished_reason()
    }
}

#[cfg(test)]
mod tests {
    use crate::act::Act;
    use crate::forge::{Approvals, MergeVerdict, MrState};
    use crate::tui::app::test_support::*;

    fn merged() -> App {
        with_mr(|mr| Mr { state: MrState::Merged, ..mr })
    }

    /// A merged MR, its publish box open on one draft, the approval ticked before it merged.
    fn publishing_on_merged() -> App {
        let mut app = with_saved_draft();
        let drafts = app.open.as_ref().unwrap().review.drafts.to_vec();
        let review = review().with_drafts(drafts).with_mr(Mr { state: MrState::Merged, ..mr() });
        press(&mut app, "Pa");
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
        let _ = app.take_actions();
        app
    }

    #[test]
    fn the_header_says_merged_or_closed_before_the_author() {
        for (state, word) in [(MrState::Merged, "merged"), (MrState::Closed, "closed")] {
            let screen = render(&mut with_mr(|mr| Mr { state, ..mr }), 120, 24);
            assert!(screen.contains(&format!(" {word} · omar · feat/checkout → main")), "{screen}");
        }
    }

    #[test]
    fn the_header_of_an_open_mr_has_no_word_for_its_state() {
        let screen = render(&mut with_review(), 120, 24);
        assert!(screen.contains("│  omar · feat/checkout"), "{screen}");
    }

    #[test]
    fn the_zen_header_says_merged() {
        let mut app = merged();
        press(&mut app, "zz");
        assert!(render(&mut app, 160, 45).contains(" · merged · omar · +5 −3"));
    }

    #[test]
    fn the_header_asks_for_no_missing_approval_and_no_conflict_fix_on_a_finished_mr() {
        let mut app = with_mr(|mr| Mr { state: MrState::Closed, conflicts: true, ..mr });
        let screen = render(&mut app, 120, 24);
        assert!(screen.contains("1 approval · lea ✓ · 3 threads, 1 unresolved") && !screen.contains("conflicts"), "{screen}");
    }

    #[test]
    fn the_cover_of_a_finished_mr_waits_on_no_review_of_mine() {
        let nina = crate::forge::User { id: 2, username: "nina".into(), name: "Nina".into() };
        let mut app = with_mr(|mr| Mr { state: MrState::Merged, reviewers: vec![nina], ..mr });
        press(&mut app, "i");
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("you did not approve") && !screen.contains("waits on your review"), "{screen}");
    }

    #[test]
    fn big_a_on_a_finished_mr_says_why_and_asks_nothing() {
        let mut app = merged();
        assert_eq!(press(&mut app, "A"), vec![]);
        assert_eq!(toast(&app), "cannot approve: this MR is merged");
    }

    #[test]
    fn an_approval_i_gave_stays_on_a_finished_mr() {
        let mut app = with_mr(|mr| {
            let approvals = Approvals { user_has_approved: true, ..mr.approvals.clone() };
            Mr { state: MrState::Closed, approvals, ..mr }
        });
        assert_eq!(press(&mut app, "A"), vec![]);
        assert_eq!(toast(&app), "cannot approve: this MR is closed");
    }

    #[test]
    fn the_approve_command_on_a_finished_mr_says_why_and_asks_nothing() {
        let mut app = merged();
        press(&mut app, ":");
        assert_eq!(type_text(&mut app, "approve"), vec![]);
        assert_eq!(toast(&app), "cannot approve: this MR is merged");
    }

    #[test]
    fn big_m_on_my_finished_mr_says_why_even_while_the_forge_gave_no_verdict() {
        let mut app = with_mr(|mr| Mr { state: MrState::Merged, merge_verdict: MergeVerdict::Unknown, ..approved_and_mine(mr) });
        assert_eq!(press(&mut app, "M"), vec![]);
        assert_eq!(toast(&app), "cannot merge: this MR is merged");
    }

    #[test]
    fn the_help_of_a_finished_mr_lists_neither_approve_nor_merge() {
        let mut app = with_mr(|mr| Mr { state: MrState::Merged, ..approved_and_mine(mr) });
        press(&mut app, "??");
        let screen = render(&mut app, 160, 200);
        assert!(!screen.contains("approve or unapprove") && !screen.contains("merge mine"), "{screen}");
    }

    #[test]
    fn the_palette_of_a_finished_mr_leaves_approve_out() {
        assert!(!merged().offers_command(Act::ApproveCommand));
    }

    #[test]
    fn the_publish_box_of_a_finished_mr_says_it_takes_no_approval() {
        let mut app = publishing_on_merged();
        let screen = render(&mut app, 120, 24);
        assert!(screen.contains("no approval: this MR is merged") && !screen.contains("a to toggle"), "{screen}");
    }

    #[test]
    fn a_in_the_publish_box_of_a_finished_mr_says_why() {
        let mut app = publishing_on_merged();
        press(&mut app, "a");
        assert_eq!(toast(&app), "cannot approve: this MR is merged");
    }

    #[test]
    fn an_approval_ticked_before_the_mr_merged_is_not_sent_with_the_comments() {
        let mut app = publishing_on_merged();
        assert_eq!(press(&mut app, "p"), vec![Action::Publish { key: mr_key(), kind: ReviewKind::Comment, count: 1 }]);
    }

    #[test]
    fn a_comment_on_a_finished_mr_is_saved_as_a_draft() {
        let mut app = merged();
        on_line(&mut app);
        press(&mut app, "c");
        assert!(matches!(type_text(&mut app, "nit").as_slice(), [Action::SaveDraft { .. }]));
    }

    #[test]
    fn a_suggestion_is_not_committed_on_the_branch_of_a_finished_mr() {
        let mut app = with_suggestion("```suggestion:-0+0\nx\n```", json!([{"id": 77, "applied": false, "appliable": true}]));
        app.apply(Incoming::Mr { key: mr_key(), mr: Box::new(Mr { state: MrState::Merged, ..mr() }) });
        press(&mut app, "S");
        assert_eq!((toast(&app), app.confirm.is_none()), ("not applied: this MR is merged", true));
    }

    #[test]
    fn a_suggestion_confirmed_after_the_mr_merged_is_not_committed() {
        let mut app = with_suggestion("```suggestion:-0+0\nx\n```", json!([{"id": 77, "applied": false, "appliable": true}]));
        press(&mut app, "S");
        app.apply(Incoming::Mr { key: mr_key(), mr: Box::new(Mr { state: MrState::Merged, ..mr() }) });
        assert_eq!(press(&mut app, "y"), vec![]);
        assert_eq!(toast(&app), "not applied: this MR is merged");
    }

    #[test]
    fn a_finished_mr_is_read_again_five_times_slower() {
        let app = merged();
        let after = |due: Option<std::time::Instant>| due.map(|due| due - app.now);
        assert_eq!(after(app.poll.discussions_due), Some(Duration::from_secs(150)));
        assert_eq!(after(app.poll.mr_due), Some(Duration::from_mins(5)));
    }
}

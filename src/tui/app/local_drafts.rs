//! What a worktree's drafts are for: `P` and `:send` hand them all to the agent session of its branch, as one
//! Markdown message, and they go once the session has it.
use super::{Action, App, MrKey};
use crate::agent::Outcome;
use crate::forge::HeldDraftId;
use crate::review::markdown::drafts_message;

impl App {
    /// `P` and `:send` on a local diff: every draft, once all are kept, as one message to the branch's agent session.
    pub(super) fn send_drafts(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else {
            self.toast("open a worktree first");
            return vec![];
        };
        let drafts = open.review.drafts.to_vec();
        if drafts.is_empty() {
            self.toast("no drafts");
            return vec![];
        }
        if drafts.iter().any(|draft| draft.id.is_none()) {
            self.warn("some drafts are not saved yet · r to retry");
            return vec![];
        }
        let message = drafts_message(&open.review);
        let Some(branch) = self.open_branch_or_say_why() else { return vec![] };
        self.toast(format!("sending {} to the session of {}…", drafts_named(drafts.len()), branch.name));
        vec![Action::SendDrafts { branch: Box::new(branch), message, drafts }]
    }

    /// The session has the drafts `sent`: they leave the diff, and the session shows as `a` would show it.
    pub(super) fn apply_drafts_sent(&mut self, key: &MrKey, sent: &[HeldDraftId], outcome: Outcome) {
        self.update_open_of(key, |open| {
            open.with_drafts_changed(|drafts| drafts.into_iter().filter(|draft| draft.id.is_none_or(|id| !sent.contains(&id))).collect())
        });
        let sent = drafts_named(sent.len());
        match outcome {
            Outcome::Shown(shown) => self.toast(format!("sent {sent} to {shown}")),
            Outcome::Handoff(handoff) => {
                self.toast(format!("sent {sent} to {}", handoff.said));
                self.handoff = Some(handoff);
            }
            Outcome::Pick(_) => {}
        }
    }
}

/// `1 draft`, `3 drafts`.
fn drafts_named(count: usize) -> String {
    format!("{count} draft{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use crate::agent::{Handoff, Outcome};
    use crate::forge::{QueueMr, WorktreeRow};
    use crate::review::Draft;
    use crate::tui::app::test_support::*;

    fn draft_saved_by(actions: &[Action]) -> &Draft {
        let [Action::SaveDraft { key, draft }] = actions else { panic!("no draft saved: {actions:?}") };
        assert_eq!(*key, local_key());
        draft
    }

    #[test]
    fn c_on_a_line_of_a_local_diff_saves_a_draft_on_it() {
        let mut app = local_app();
        on_line(&mut app);
        press(&mut app, "c");
        let actions = type_text(&mut app, "rename this");
        let draft = draft_saved_by(&actions);
        assert_eq!((draft.body.as_str(), draft.position().and_then(|p| p.line.new)), ("rename this", Some(12)));
    }

    #[test]
    fn v_then_c_on_a_local_diff_saves_a_draft_on_the_range() {
        let mut app = local_app();
        on_line(&mut app);
        press(&mut app, "Vjjc");
        let actions = type_text(&mut app, "split these");
        let position = draft_saved_by(&actions).position().cloned().unwrap();
        assert_eq!((position.start.and_then(|start| start.new), position.line.new), (Some(12), Some(13)));
    }

    #[test]
    fn the_compose_box_of_a_local_diff_offers_no_post() {
        let mut app = local_app();
        on_line(&mut app);
        press(&mut app, "c");
        assert_eq!(app.input_legend().keys, "enter save · ⌥enter newline");
    }

    #[test]
    fn cmd_enter_on_a_local_diff_saves_a_draft_since_nothing_posts() {
        let mut app = local_app();
        on_line(&mut app);
        press(&mut app, "cnit");
        let actions = app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SUPER));
        assert_eq!(draft_saved_by(&actions).body, "nit");
    }

    #[test]
    fn snapshot_a_draft_shows_on_its_line_of_a_local_diff() {
        let mut app = local_app();
        on_line(&mut app);
        press(&mut app, "c");
        let actions = type_text(&mut app, "rename this");
        app.apply(saved(&actions, HeldDraftId(1)));
        insta::assert_snapshot!("local_draft", render(&mut app, 110, 16));
    }

    /// A local diff listed on the worktree screen, with the agent on and one draft kept under id 1.
    fn with_a_kept_draft() -> App {
        let mut app = local_app();
        app.agent = true;
        let row = QueueMr {
            worktree: Some(WorktreeRow { commits: 1, uncommitted: 0, no_diff: None, dir: "/code/widgets".into() }),
            ..QueueMr::from_mr(&local_mr(0, "bbbb"), local_key().host).unwrap()
        };
        let sections = Sections { mine: vec![row], ..Sections::default() };
        app.apply(Incoming::Queue { scope: None, me: "widgets".into(), sections, opened: HashMap::new(), cached: false });
        on_line(&mut app);
        press(&mut app, "c");
        let actions = type_text(&mut app, "rename this");
        app.apply(saved(&actions, HeldDraftId(1)));
        app.take_actions();
        app
    }

    #[test]
    fn p_sends_every_draft_as_one_message_to_the_session_of_the_branch() {
        let mut app = with_a_kept_draft();
        let actions = press(&mut app, "P");
        let [Action::SendDrafts { branch, message, drafts }] = actions.as_slice() else { panic!("nothing sent: {actions:?}") };
        let ids: Vec<Option<u64>> = drafts.iter().map(|draft| draft.id.map(|id| id.0)).collect();
        assert_eq!((branch.key.clone(), branch.name.as_str(), ids), (local_key(), "feat/checkout", vec![Some(1)]));
        assert!(message.contains("## src/pay/charge.rs:12\n") && message.ends_with("rename this\n"), "{message}");
    }

    #[test]
    fn send_in_the_palette_does_what_p_does() {
        let mut app = with_a_kept_draft();
        press(&mut app, ":send");
        assert!(matches!(app.handle_key(code(KeyCode::Enter)).as_slice(), [Action::SendDrafts { .. }]));
    }

    #[test]
    fn the_drafts_of_a_worktree_are_not_sent_while_another_one_loads() {
        let mut app = with_a_kept_draft();
        app.opening = Some(MrKey { number: local_key().number + 1, ..local_key() });
        press(&mut app, ":send");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!(toast(&app), "the worktree is still loading");
    }

    #[test]
    fn p_waits_while_a_draft_is_not_kept_yet() {
        let mut app = with_a_kept_draft();
        press(&mut app, "c");
        type_text(&mut app, "and this");
        assert_eq!(press(&mut app, "P"), vec![]);
        assert!(app.live_toast().unwrap().danger);
    }

    #[test]
    fn p_with_the_agent_off_says_how_to_switch_it_on() {
        let mut app = with_a_kept_draft();
        app.agent = false;
        assert_eq!(press(&mut app, "P"), vec![]);
        assert!(toast(&app).contains("[agent] enabled = true"), "{}", toast(&app));
    }

    #[test]
    fn sent_drafts_leave_the_diff_and_the_toast_says_where_they_went() {
        let mut app = with_a_kept_draft();
        let outcome = Outcome::Shown("the session working in feat/checkout · in a pane beside revu".into());
        app.apply(Incoming::DraftsSent { key: local_key(), drafts: vec![HeldDraftId(1)], outcome });
        assert!(app.open.as_ref().unwrap().review.drafts.is_empty());
        assert_eq!(toast(&app), "sent 1 draft to the session working in feat/checkout · in a pane beside revu");
    }

    #[test]
    fn sent_drafts_with_nothing_to_split_lend_the_terminal_to_the_session() {
        let mut app = with_a_kept_draft();
        let argv = vec!["claude".into(), "attach".into(), "5e5510n0".into()];
        let call = crate::agent::Call { argv, dir: None, path: None, limit: Duration::from_secs(15), input: None };
        let handoff = Handoff { call, said: "a new session".into() };
        app.apply(Incoming::DraftsSent { key: local_key(), drafts: vec![HeldDraftId(1)], outcome: Outcome::Handoff(handoff.clone()) });
        assert_eq!(app.take_handoff(), Some(handoff));
    }

    #[test]
    fn the_help_of_a_local_diff_says_p_sends_to_the_agent_session() {
        let mut app = local_app();
        press(&mut app, "??");
        assert!(render(&mut app, 160, 60).contains("send every draft to the agent session"));
        let mut forge = with_review();
        press(&mut forge, "??");
        assert!(!render(&mut forge, 160, 60).contains("send every draft"));
    }
}

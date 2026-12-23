//! `K` and `:review`: the agent reviews the MR under the cursor before the reader does, its findings written as the
//! reader's drafts. One review per MR at a time; its queue row says it runs.
use super::{Action, App, MrKey};
use crate::agent::Subject;

impl App {
    pub(super) fn start_quick_review(&mut self) -> Vec<Action> {
        let mr = match self.agent_subject_or_say_why() {
            Some(Subject::Mr(mr)) => mr,
            Some(Subject::Branch(_)) => {
                self.toast("a quick review needs an MR on a forge");
                return vec![];
            }
            None => return vec![],
        };
        if !self.quick_reviews.insert(mr.key.clone()) {
            self.toast(format!("the agent is still reviewing {}", mr.fields.reference));
            return vec![];
        }
        self.toast(format!("the agent is reviewing {}: its findings will be your drafts", mr.fields.reference));
        vec![Action::QuickReview(Box::new(mr))]
    }

    /// The drafts are on the forge: an open MR reads them again, so they show. Unread issues are told here and not in a
    /// draft: the readers of the MR may not know of them.
    pub(super) fn quick_reviewed(&mut self, key: &MrKey, drafts: usize, some_issues_unread: bool) -> Vec<Action> {
        self.quick_reviews.remove(key);
        let reference = self.hosts.reference(key);
        let unread = if some_issues_unread { " · not every issue it closes could be read" } else { "" };
        if drafts == 0 {
            self.toast(format!("the agent found nothing to say on {reference}{unread}"));
        } else {
            self.toast(format!("{drafts} draft{} on {reference}{unread}", if drafts == 1 { "" } else { "s" }));
        }
        self.read_drafts_again(key)
    }

    /// The drafts it wrote before it stopped stay on the forge: an open MR reads them again too.
    pub(super) fn quick_review_failed(&mut self, key: &MrKey, message: String) -> Vec<Action> {
        self.quick_reviews.remove(key);
        self.warn(message);
        self.read_drafts_again(key)
    }

    fn read_drafts_again(&mut self, key: &MrKey) -> Vec<Action> {
        if self.open.as_ref().is_some_and(|open| open.key == *key) { self.refresh_open() } else { vec![] }
    }

    /// Whether the agent is reviewing `key` now.
    pub(super) fn is_quick_reviewing(&self, key: &MrKey) -> bool {
        self.quick_reviews.contains(key)
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    fn queue_with_agent() -> App {
        let mut app = with_queue();
        app.agent = true;
        app.take_actions();
        app
    }

    fn reviews_asked(actions: &[Action]) -> Vec<MrKey> {
        actions
            .iter()
            .filter_map(|action| match action {
                Action::QuickReview(mr) => Some(mr.key.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn k_on_a_queue_row_asks_the_agent_to_review_that_mr() {
        let mut app = queue_with_agent();
        let row = app.selected_mr().unwrap().key();
        assert_eq!(reviews_asked(&press(&mut app, "K")), [row]);
        assert!(toast(&app).starts_with("the agent is reviewing !"), "{}", toast(&app));
        let shown = app.selected_mr().map(|mr| app.agent_mark(mr));
        assert_eq!(shown, Some(Some(AgentMark::Reviewing)), "its row's session mark says so");
    }

    #[test]
    fn a_second_k_while_the_review_runs_asks_nothing() {
        let mut app = queue_with_agent();
        press(&mut app, "K");
        app.now += Duration::from_secs(5);
        assert_eq!(reviews_asked(&press(&mut app, "K")), []);
        assert!(toast(&app).starts_with("the agent is still reviewing"), "{}", toast(&app));
    }

    #[test]
    fn with_the_agent_off_k_says_how_to_switch_it_on() {
        let mut app = with_queue();
        assert_eq!(reviews_asked(&press(&mut app, "K")), []);
        assert!(toast(&app).contains("`[agent] enabled = true`"), "{}", toast(&app));
    }

    #[test]
    fn the_end_of_a_review_says_how_many_drafts_and_reads_the_open_mr_again() {
        let mut app = with_review();
        app.agent = true;
        press(&mut app, "K");
        app.apply(Incoming::QuickReviewed { key: mr_key(), drafts: 5, some_issues_unread: false });
        assert_eq!(toast(&app), "5 drafts on !42");
        assert!(!app.is_quick_reviewing(&mr_key()));
        assert!(app.take_actions().iter().any(|action| matches!(action, Action::RefreshMr(key) if *key == mr_key())));
    }

    #[test]
    fn the_end_of_a_review_says_when_an_issue_the_mr_closes_was_not_read() {
        let mut app = with_review();
        app.apply(Incoming::QuickReviewed { key: mr_key(), drafts: 1, some_issues_unread: true });
        assert_eq!(toast(&app), "1 draft on !42 · not every issue it closes could be read");
    }

    #[test]
    fn publishing_waits_while_the_agent_writes_drafts_on_the_open_mr() {
        let mut app = with_review();
        app.agent = true;
        press(&mut app, "K");
        assert_eq!(app.publish_blocked(&mr_key()), Some("the agent is still writing its drafts · publish once its review ends"));
        app.apply(Incoming::QuickReviewed { key: mr_key(), drafts: 2, some_issues_unread: false });
        assert_eq!(app.publish_blocked(&mr_key()), None);
    }

    #[test]
    fn a_review_that_stops_on_the_open_mr_reads_the_drafts_it_wrote() {
        let mut app = with_review();
        app.agent = true;
        press(&mut app, "K");
        app.apply(Incoming::Failed { what: Failure::QuickReview { key: mr_key() }, message: "stopped".into() });
        assert!(app.take_actions().iter().any(|action| matches!(action, Action::RefreshMr(key) if *key == mr_key())));
    }

    #[test]
    fn a_waiting_session_shows_over_the_running_review_and_the_review_over_the_others() {
        use crate::agent::SessionState;
        let mut app = queue_with_agent();
        let row = app.selected_mr().unwrap().key();
        press(&mut app, "K");
        let mark = |app: &App| app.selected_mr().and_then(|mr| app.agent_mark(mr));
        app.apply(Incoming::SessionStates(HashMap::from([(row.clone(), SessionState::Done)])));
        assert_eq!(mark(&app), Some(AgentMark::Reviewing));
        app.apply(Incoming::SessionStates(HashMap::from([(row, SessionState::Waiting)])));
        assert_eq!(mark(&app), Some(AgentMark::Waiting));
    }

    #[test]
    fn a_review_that_stops_warns_and_frees_the_mr_for_another() {
        let mut app = queue_with_agent();
        let row = app.selected_mr().unwrap().key();
        press(&mut app, "K");
        let message = "!42 already has drafts: publish or delete them before a quick review";
        app.apply(Incoming::Failed { what: Failure::QuickReview { key: row.clone() }, message: message.into() });
        assert_eq!(toast(&app), message);
        app.now += Duration::from_secs(5);
        assert_eq!(reviews_asked(&press(&mut app, "K")), [row]);
    }
}

//! The commit pane (`L`): the commits of the MR in the order they were made, the cursor's with its whole message;
//! `enter` reads the cursor's diff (`commit_diff.rs`).
use super::keys::moved_row;
use super::{Action, App, Focus, MrKey, Open};
use crate::act::{Act, Pane};
use crate::forge::{Commit, Sha};
use crossterm::event::KeyEvent;

/// The pane while it is open: what the forge said of the commits up to `head`, and the commit under the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Commits {
    /// The head the list was asked for: a push asks again, and an answer for another head is dropped.
    pub(crate) head: Sha,
    pub(crate) listed: Listed,
    pub(crate) selected: usize,
    /// Rows of the cursor's message scrolled off its top; the view stops it at the last page.
    pub(crate) scroll: usize,
    /// The commit whose diff was asked for with `enter` and is on its way; an answer for another one is dropped.
    pub(crate) opening: Option<Sha>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Listed {
    Waiting,
    Ready(Vec<Commit>),
    Failed(String),
}

impl Commits {
    fn last_row(&self) -> usize {
        match &self.listed {
            Listed::Ready(commits) => commits.len().saturating_sub(1),
            Listed::Waiting | Listed::Failed(_) => 0,
        }
    }

    pub(super) fn under_cursor(&self) -> Option<&Commit> {
        match &self.listed {
            Listed::Ready(commits) => commits.get(self.selected),
            Listed::Waiting | Listed::Failed(_) => None,
        }
    }

    pub(super) fn waiting_for(self, sha: Sha) -> Self {
        Self { opening: Some(sha), ..self }
    }

    /// No diff is on its way any more: it came, or it failed.
    pub(super) fn settled(self) -> Self {
        Self { opening: None, ..self }
    }

    /// The cursor on the commit `sha`, where it was when the list no longer holds that commit.
    pub(super) fn on_commit(self, sha: &Sha) -> Self {
        let listed = match &self.listed {
            Listed::Ready(commits) => commits.iter().position(|commit| commit.sha == *sha),
            Listed::Waiting | Listed::Failed(_) => None,
        };
        match listed {
            Some(index) => self.selecting(index),
            None => self,
        }
    }

    /// The cursor on `selected`; another commit's message starts from its top.
    fn selecting(self, selected: usize) -> Self {
        Self { scroll: if selected == self.selected { self.scroll } else { 0 }, selected, ..self }
    }

    /// Asked again for `head`: a list already shown stays until the answer, the cursor where it was.
    fn asked_for(held: Option<Self>, head: Sha) -> Self {
        match held {
            Some(pane) if matches!(pane.listed, Listed::Ready(_)) => Self { head, ..pane },
            _ => Self { head, listed: Listed::Waiting, selected: 0, scroll: 0, opening: None },
        }
    }
}

impl Open {
    fn with_commits(self, commits: Option<Commits>) -> Self {
        Self { commits, ..self }
    }
}

impl App {
    pub(super) fn commits_open(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.commits.is_some())
    }

    /// `L`: the commits take the right pane; `L` again gives it back.
    pub(super) fn toggle_commits(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        if open.commits.is_some() {
            self.close_commits();
            return vec![];
        }
        self.focus = Focus::Side;
        self.ask_commits()
    }

    pub(super) fn handle_commits_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let act = self.act_here(Pane::Commits, key);
        let Some(commits) = self.open.as_ref().and_then(|open| open.commits.as_ref()) else { return vec![] };
        let page = super::keys::full_page(self.areas.side).unsigned_abs();
        let pages = matches!(act, Some(Act::PageDown | Act::PageUp | Act::FullPageDown | Act::FullPageUp));
        let (row, last) = if pages { (commits.scroll, usize::MAX) } else { (commits.selected, commits.last_row()) };
        if let Some(moved) = act.and_then(|act| moved_row(act, row, last, page)) {
            let landed = |pane: Commits| if pages { Commits { scroll: moved, ..pane } } else { pane.selecting(moved) };
            self.update_open(|open| Open { commits: open.commits.map(landed), ..open });
            return vec![];
        }
        match act {
            Some(Act::Refresh) => self.ask_commits(),
            Some(Act::Open) => self.ask_commit_diff(),
            Some(Act::Back) if self.reads_a_commit() => {
                self.leave_commit_diff();
                vec![]
            }
            Some(Act::Back | Act::Commits | Act::ClosePane) => {
                self.close_commits();
                vec![]
            }
            _ => {
                self.did_nothing();
                vec![]
            }
        }
    }

    pub(super) fn apply_commits(&mut self, key: &MrKey, head: &Sha, listed: Vec<Commit>) {
        let last = listed.len().saturating_sub(1);
        self.commits_answered(key, head, |pane| Commits { selected: pane.selected.min(last), listed: Listed::Ready(listed), ..pane });
    }

    pub(super) fn commits_failed(&mut self, key: &MrKey, head: &Sha, message: String) {
        self.commits_answered(key, head, |pane| Commits { listed: Listed::Failed(message), ..pane });
    }

    /// The pane of `key` as `answer` leaves it; an answer to a list asked before a push is not about the head on screen.
    fn commits_answered(&mut self, key: &MrKey, head: &Sha, answer: impl FnOnce(Commits) -> Commits) {
        let for_its_head = |pane: Commits| if pane.head == *head { answer(pane) } else { pane };
        self.update_open_of(key, |open| Open { commits: open.commits.map(for_its_head), ..open });
    }

    /// The head moved under an open pane: its commits are asked again.
    pub(super) fn commits_follow_head(&mut self) {
        let moved = |open: &Open| open.commits.as_ref().is_some_and(|commits| commits.head != open.review.mr.refs.head);
        if self.open.as_ref().is_some_and(moved) {
            let asked = self.ask_commits();
            self.composed.extend(asked);
        }
    }

    fn ask_commits(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let (key, head) = (open.key.clone(), open.review.mr.refs.head.clone());
        let asked = head.clone();
        self.update_open(|mut open| {
            let pane = Commits::asked_for(open.commits.take(), asked);
            open.without_side().with_commits(Some(pane))
        });
        vec![Action::LoadCommits { key, head }]
    }

    fn close_commits(&mut self) {
        self.update_open(|open| open.with_commits(None));
        self.focus = Focus::Review;
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    fn pane(app: &App) -> &Commits {
        app.open.as_ref().unwrap().commits.as_ref().unwrap()
    }

    #[test]
    fn the_commits_key_asks_the_forge_once_and_lands_on_the_first_commit() {
        let mut app = with_review();
        assert!(matches!(press(&mut app, "L").as_slice(), [Action::LoadCommits { .. }]));
        assert_eq!((app.focus, &pane(&app).listed), (Focus::Side, &Listed::Waiting));
        let head = pane(&app).head.clone();
        app.apply(Incoming::Commits { key: mr_key(), head, commits: commits() });
        assert_eq!((pane(&app).selected, &pane(&app).listed), (0, &Listed::Ready(commits())));
        assert!(app.tick().iter().all(|a| !matches!(a, Action::LoadCommits { .. })), "a poll leaves the list alone");
    }

    #[test]
    fn every_key_on_a_commit_diff_lists_the_queue_keys_as_they_act_on_its_rows() {
        let mut app = with_commit_diff();
        app.focus = Focus::Review;
        press(&mut app, "??");
        assert!(render(&mut app, 160, 200).contains("pin on top of the queue"));
    }

    #[test]
    fn the_cursor_moves_through_the_commits_and_stops_at_both_ends() {
        let mut app = with_commits();
        press(&mut app, "jjjj");
        assert_eq!(pane(&app).selected, commits().len() - 1);
        press(&mut app, "g");
        assert_eq!(pane(&app).selected, 0);
        press(&mut app, "k");
        assert_eq!(pane(&app).selected, 0);
    }

    #[test]
    fn the_commits_key_again_or_esc_gives_the_pane_back() {
        for close in [key('L'), code(KeyCode::Esc)] {
            let mut app = with_commits();
            app.handle_key(close);
            assert!(!app.commits_open());
            assert_eq!(app.focus, Focus::Review);
        }
    }

    #[test]
    fn the_commits_command_opens_the_pane_of_an_open_mr_only() {
        let mut app = with_review();
        let actions = type_text(&mut app, ":commits");
        assert!(matches!(actions.as_slice(), [Action::LoadCommits { .. }]) && app.commits_open());
        let mut queue = with_queue();
        assert_eq!((type_text(&mut queue, ":commits"), queue.focus), (vec![], Focus::Queue));
    }

    #[test]
    fn a_push_asks_the_commits_again_and_drops_the_answer_for_the_old_head() {
        let mut app = with_commits();
        press(&mut app, "j");
        let old = pane(&app).head.clone();
        let pushed = Mr { refs: crate::forge::Refs { head: "dddd4444".into(), ..mr().refs }, ..mr() };
        let review = Review::new(pushed, &diffs(), discussions(), &[]);
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
        let asked = Action::LoadCommits { key: mr_key(), head: "dddd4444".into() };
        assert!(app.take_actions().contains(&asked));
        press(&mut app, "j");
        assert_eq!((pane(&app).selected, &pane(&app).listed), (2, &Listed::Ready(commits())), "the list stays and the cursor moves");
        app.apply(Incoming::Commits { key: mr_key(), head: old, commits: vec![] });
        assert_eq!(pane(&app).listed, Listed::Ready(commits()), "the list of the old head is not this head's");
        app.apply(Incoming::Commits { key: mr_key(), head: "dddd4444".into(), commits: commits()[..2].to_vec() });
        assert_eq!(pane(&app).selected, 1, "the cursor stays on a commit");
    }

    #[test]
    fn a_failure_says_so_in_the_pane_and_r_asks_again() {
        let mut app = with_commits();
        let head = pane(&app).head.clone();
        let failed =
            |key: MrKey, head: &Sha| Incoming::Failed { what: Failure::Commits { key, head: head.clone() }, message: "HTTP 500".into() };
        app.apply(failed(MrKey::new("acme/widgets", 99), &head));
        app.apply(failed(mr_key(), &"dddd4444".into()));
        assert_eq!(pane(&app).listed, Listed::Ready(commits()), "another MR's failure, then another head's");
        app.apply(failed(mr_key(), &head));
        assert_eq!(pane(&app).listed, Listed::Failed("HTTP 500".into()));
        assert!(render(&mut app, 150, 20).contains("r to retry"));
        assert!(matches!(press(&mut app, "r").as_slice(), [Action::LoadCommits { .. }]));
    }

    #[test]
    fn the_commits_share_the_right_pane_with_the_tree_the_pipeline_and_the_threads() {
        let mut app = with_commits();
        for other in ["t", "p", "T"] {
            press(&mut app, "h");
            press(&mut app, other);
            let open = app.open.as_ref().unwrap();
            assert!(open.side_open() && open.commits.is_none(), "{other} takes the pane");
            press(&mut app, "hL");
            let open = app.open.as_ref().unwrap();
            assert!(open.commits.is_some() && open.tree.is_none() && open.pipeline.is_none() && open.pane.is_none(), "{other}");
        }
    }

    #[test]
    fn an_mr_without_a_commit_says_so() {
        let mut app = with_commits();
        let head = pane(&app).head.clone();
        app.apply(Incoming::Commits { key: mr_key(), head, commits: vec![] });
        assert!(render(&mut app, 150, 20).contains("no commit yet"));
    }

    #[test]
    fn a_long_message_scrolls_by_pages_and_stops_at_its_last_page() {
        let mut app = with_commits();
        let head = pane(&app).head.clone();
        let body: Vec<String> = (1..=30).map(|n| format!("reason {n}")).collect();
        let long = crate::forge::Commit {
            message: crate::forge::CommitMessage::parse(&format!("fix: x\n\n{}", body.join("\n"))),
            ..commits()[0].clone()
        };
        app.apply(Incoming::Commits { key: mr_key(), head, commits: vec![long, commits()[1].clone()] });
        press_keys(&mut app, &[ctrl('d'); 5]);
        let screen = render(&mut app, 150, 20);
        assert!(screen.contains("reason 30") && !screen.contains("reason 1 "), "{screen}");
        let last_page = pane(&app).scroll;
        assert!((1..50).contains(&last_page), "it stops at the last page, not 5 half pages down");
        press(&mut app, "j");
        assert_eq!(pane(&app).scroll, 0, "another commit reads from its top");
    }

    #[test]
    fn a_long_paragraph_scrolls_down_to_its_last_word() {
        let mut app = with_commits();
        let head = pane(&app).head.clone();
        let words: Vec<String> = (1..=40).map(|n| format!("{}{n}", "w".repeat(45))).collect();
        let wordy = crate::forge::Commit {
            message: crate::forge::CommitMessage::parse(&format!("fix: x\n\n{}", words.join(" "))),
            ..commits()[0].clone()
        };
        app.apply(Incoming::Commits { key: mr_key(), head, commits: vec![wordy] });
        press_keys(&mut app, &[ctrl('f'); 10]);
        let screen = render(&mut app, 150, 20);
        assert!(screen.contains(&words[39]), "word wrap takes more rows than the columns divided by the width: {screen}");
    }
}

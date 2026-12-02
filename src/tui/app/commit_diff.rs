//! One commit's diff, read in place of the MR's: `enter` in the commit pane opens it, `esc` gives the MR back.
//! It is a second `Open` held over the MR's own, which waits under it and still takes every poll and late answer.
use super::{Action, App, Commits, Failure, Focus, Incoming, MrKey, Open};
use crate::forge::{Commit, Mr, Refs, Sha};
use crate::review::Review;

/// What an `Open` holds while it shows one commit instead of the MR.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OneCommit {
    pub(crate) commit: Commit,
    /// The MR as the reader left it, given back on `esc`.
    mr: Box<Open>,
}

/// An `Open` taken apart: the MR's own, and the diff of one commit that showed over it, if one did.
struct Layers {
    mr: Open,
    over: Option<(Open, Commit)>,
}

impl Open {
    /// This diff, of `commit`, shown over `mr`.
    fn over(self, commit: Commit, mr: Self) -> Self {
        Self { one_commit: Some(OneCommit { commit, mr: Box::new(mr) }), ..self }
    }

    fn layers(mut self) -> Layers {
        match self.one_commit.take() {
            Some(OneCommit { commit, mr }) => Layers { mr: *mr, over: Some((self, commit)) },
            None => Layers { mr: self, over: None },
        }
    }

    /// The diff of `commit` in place of what shows, the MR kept under it; the reader's layout and the commit pane stay.
    fn reading(self, commit: Commit, review: Review) -> Self {
        let shown = &self.review;
        let review = review.with_side_by_side(shown.side_by_side).with_wide(shown.wide).with_quiet_whitespace(shown.quiet_whitespace);
        let pane = self.commits.clone().map(Commits::settled);
        let mr = self.layers().mr;
        let mr = Self { commits: mr.commits.map(Commits::settled), ..mr };
        Self { commits: pane, ..Self::new(mr.key.clone(), review, None) }.over(commit, mr)
    }
}

/// The MR as the diff of `commit` reads it: from the commit's first parent to the commit, so the lines around a hunk
/// and both sides of a file are read at the right commits, and with no pipeline, which ran on the MR's head.
/// The root commit has no parent: it adds every file, and nothing reads the old side of an added file.
fn mr_at(mr: &Mr, commit: &Commit) -> Mr {
    let parent = commit.parent.clone().unwrap_or_else(|| commit.sha.clone());
    Mr { refs: Refs { base: parent.clone(), start: parent, head: commit.sha.clone() }, pipeline: None, ..mr.clone() }
}

impl App {
    pub(crate) fn reads_a_commit(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.one_commit.is_some())
    }

    /// `enter` in the commit pane: the diff of the commit under the cursor, asked for unless it is the one on screen.
    pub(super) fn ask_commit_diff(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(commit) = open.commits.as_ref().and_then(Commits::under_cursor).cloned() else { return vec![] };
        if open.one_commit.as_ref().is_some_and(|one| one.commit.sha == commit.sha) {
            self.focus = Focus::Review;
            return vec![];
        }
        let (key, at, sha) = (open.key.clone(), Box::new(mr_at(&open.review.mr, &commit)), commit.sha.clone());
        self.update_open(|open| Open { commits: open.commits.map(|pane| pane.waiting_for(sha)), ..open });
        vec![Action::LoadCommitDiff { key, commit: Box::new(commit), at }]
    }

    /// The diff arrived: it shows, unless the reader asked for another commit, closed the pane or left the MR meanwhile.
    pub(super) fn apply_commit_diff(&mut self, key: &MrKey, commit: Commit, review: Review) {
        if self.awaits_commit(key, &commit.sha) {
            self.update_open(|open| open.reading(commit, review));
            self.focus = Focus::Review;
        }
    }

    pub(super) fn commit_diff_failed(&mut self, key: &MrKey, sha: &Sha, message: &str) {
        if self.awaits_commit(key, sha) {
            self.update_open(|open| Open { commits: open.commits.map(Commits::settled), ..open });
            self.warn(format!("commit {} not read: {message} · enter to retry", sha.short()));
        }
    }

    fn awaits_commit(&self, key: &MrKey, sha: &Sha) -> bool {
        let awaited = self.open.as_ref().filter(|open| open.key == *key).and_then(|open| open.commits.as_ref()?.opening.as_ref());
        awaited == Some(sha)
    }

    /// `esc`: the MR's diff again as it was left, the keys back on its commit pane.
    pub(super) fn leave_commit_diff(&mut self) {
        self.update_open(|open| open.layers().mr);
        self.focus = if self.commits_open() { Focus::Side } else { Focus::Review };
    }

    /// `run` with the MR's own `Open` in place of the commit's diff: a poll, a push or a late answer is about the MR
    /// and must find it. The commit's diff comes back over it, unless the MR left the screen meanwhile.
    pub(super) fn on_the_mr<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        let Some(open) = self.open.take() else { return run(self) };
        let Layers { mr, over } = open.layers();
        self.open = Some(mr);
        let answer = run(self);
        if let Some((diff, commit)) = over {
            self.open = self.open.take().map(|mr| if mr.key == diff.key { diff.over(commit, mr) } else { mr });
        }
        answer
    }

    /// An answer the commit's diff on screen asked for itself: its diff, a file or the commits at its own sha, a
    /// Markdown file. Every other answer is about the MR under it.
    pub(super) fn is_for_the_commit_diff(&self, incoming: &Incoming) -> bool {
        let Some(open) = self.open.as_ref().filter(|open| open.one_commit.is_some()) else { return false };
        match incoming {
            Incoming::File { sha, .. }
            | Incoming::Commits { head: sha, .. }
            | Incoming::Failed { what: Failure::Commits { head: sha, .. }, .. } => *sha == open.review.mr.refs.head,
            Incoming::CommitDiff { .. }
            | Incoming::Prose { .. }
            | Incoming::Failed { what: Failure::Prose | Failure::CommitDiff { .. }, .. } => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    fn enter(app: &mut App) -> Vec<Action> {
        app.handle_key(code(KeyCode::Enter))
    }

    fn pushed_review() -> Incoming {
        let pushed = Mr { refs: crate::forge::Refs { head: "dddd4444".into(), ..mr().refs }, ..mr() };
        Incoming::Review { key: mr_key(), review: Box::new(Review::new(pushed, &diffs(), discussions(), &[])), cached: None }
    }

    fn paths(app: &App) -> Vec<&str> {
        app.open.as_ref().unwrap().review.files.iter().map(|file| file.new_path.as_str()).collect()
    }

    #[test]
    fn enter_on_a_commit_asks_for_its_diff_between_its_first_parent_and_itself() {
        let mut app = with_commits();
        press(&mut app, "j");
        let asked = enter(&mut app);
        let [Action::LoadCommitDiff { key, commit, at }] = asked.as_slice() else { panic!("{asked:?}") };
        let (a1, b2) = (commits()[0].sha.clone(), commits()[1].sha.clone());
        assert_eq!((key, &commit.sha), (&mr_key(), &b2));
        assert_eq!(at.refs, crate::forge::Refs { base: a1.clone(), start: a1, head: b2 });
    }

    #[test]
    fn the_root_commit_is_read_against_itself_since_it_has_no_parent() {
        let root = crate::forge::Commit { parent: None, ..commits()[0].clone() };
        assert_eq!(super::mr_at(&mr(), &root).refs.base, root.sha);
    }

    #[test]
    fn the_diff_that_arrives_shows_the_commit_and_takes_the_keys() {
        let app = with_commit_diff();
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.one_commit.as_ref().map(|one| &one.commit), commits().last());
        assert_eq!((paths(&app), app.focus), (vec!["src/pay/round.rs"], Focus::Review));
        assert!(open.review.threads.is_empty() && open.review.drafts.is_empty(), "the MR's threads and drafts stay on the MR");
    }

    #[test]
    fn esc_gives_the_mr_back_with_its_cursor_its_scroll_and_its_commit_pane() {
        let mut app = with_review();
        press(&mut app, "jjjztL");
        let head = app.open.as_ref().unwrap().review.mr.refs.head.clone();
        app.apply(Incoming::Commits { key: mr_key(), head, commits: commits() });
        press(&mut app, "G");
        let before = app.open.clone();
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        press(&mut app, "jj");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.open, before);
        assert_eq!(app.focus, Focus::Side, "the keys are back on the commit pane");
    }

    #[test]
    fn esc_in_the_commit_pane_leaves_the_commit_diff_too() {
        let mut app = with_commit_diff();
        press(&mut app, "l");
        app.handle_key(code(KeyCode::Esc));
        assert!(!app.reads_a_commit() && app.commits_open());
    }

    #[test]
    fn enter_on_another_commit_reads_that_one_and_esc_still_gives_the_mr_back() {
        let mut app = with_commit_diff();
        press(&mut app, "lk");
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        assert_eq!(app.open.as_ref().unwrap().one_commit.as_ref().map(|one| &one.commit), commits().get(1));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(paths(&app), ["src/pay/charge.rs", "Cargo.lock"]);
    }

    #[test]
    fn every_key_that_writes_marks_or_asks_about_the_mr_does_nothing_and_says_why() {
        for key in ["c", "C", "V", "s", "E", "R", "P", "A", "M", "H", "Y", "+", "o", "y", "p", "i", "T", "m", "a", "zv"] {
            let mut app = with_commit_diff();
            press(&mut app, "j");
            let before = app.open.clone();
            assert_eq!(press(&mut app, key), vec![], "{key}");
            assert_eq!(app.open, before, "{key}");
            assert!(app.input.is_none() && app.brief.is_none() && app.publish.is_none() && app.sharing.is_none(), "{key}");
            assert_eq!(toast(&app), "not on one commit's diff · esc goes back to the MR", "{key}");
        }
    }

    #[test]
    fn a_command_about_the_mr_is_refused_and_not_offered() {
        let mut app = with_commit_diff();
        press(&mut app, ":");
        let offered = app.completions_for("");
        assert!(!offered.contains(&"approve".to_owned()) && offered.contains(&"commits".to_owned()), "{offered:?}");
        press(&mut app, "approve");
        assert_eq!(enter(&mut app), vec![]);
        assert_eq!(toast(&app), "`approve` does nothing here");
    }

    #[test]
    fn the_help_of_a_commit_diff_leaves_out_what_writes_on_the_mr() {
        let mut app = with_commit_diff();
        press(&mut app, "??");
        let screen = render(&mut app, 160, 60);
        assert!(!screen.contains("publish every draft") && screen.contains("file tree"), "{screen}");
    }

    #[test]
    fn the_keys_of_the_queue_still_act_on_its_mrs() {
        let mut app = with_commit_diff();
        press(&mut app, "h");
        assert!(matches!(press(&mut app, "y").as_slice(), [Action::Copy { .. }]));
    }

    #[test]
    fn a_fold_on_the_commit_diff_saves_nothing_for_the_mr() {
        let mut app = with_commit_diff();
        let viewed = app.progress.clone();
        assert_eq!(press(&mut app, "za"), vec![]);
        assert!(!app.open.as_ref().unwrap().review.fold.file_is_open("src/pay/round.rs"), "the file folds all the same");
        app.now += Duration::from_secs(5);
        let ticked = [app.tick(), app.tick()].concat();
        assert!(ticked.iter().all(|action| !matches!(action, Action::SaveState { .. })), "{ticked:?}");
        assert_eq!(app.progress, viewed);
    }

    #[test]
    fn more_lines_are_read_at_the_commit_and_land_on_its_diff() {
        let mut app = with_commit_diff();
        press(&mut app, "]c");
        let sha = commits()[2].sha.clone();
        let path = "src/pay/round.rs".to_owned();
        assert_eq!(press(&mut app, "="), vec![Action::LoadFile { key: mr_key(), path: path.clone(), sha: sha.clone() }]);
        app.apply(Incoming::File { key: mr_key(), path: path.clone(), sha, text: "one\ntwo\n".into() });
        assert!(app.open.as_ref().unwrap().review.context.texts.contains_key(&path));
    }

    #[test]
    fn a_poll_asks_about_the_head_of_the_mr_not_about_the_commit() {
        let mut app = with_commit_diff();
        app.now += Duration::from_secs(61);
        let ticked = app.tick();
        assert!(ticked.contains(&Action::PollMr { key: mr_key(), head: "bbbb".into() }), "{ticked:?}");
    }

    #[test]
    fn a_push_while_a_commit_is_read_changes_the_mr_under_it_and_not_the_commit_diff() {
        let mut app = with_commit_diff();
        let before = app.open.as_ref().unwrap().review.clone();
        app.apply(pushed_review());
        assert_eq!(app.open.as_ref().unwrap().review, before);
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.open.as_ref().unwrap().review.mr.refs.head, "dddd4444".into());
    }

    #[test]
    fn a_push_while_a_commit_is_read_asks_the_commits_of_the_new_head() {
        let mut app = with_commit_diff();
        app.apply(pushed_review());
        assert!(app.take_actions().contains(&Action::LoadCommits { key: mr_key(), head: "dddd4444".into() }));
    }

    #[test]
    fn new_threads_while_a_commit_is_read_land_on_the_mr_and_are_not_drawn_on_the_commit() {
        let mut app = with_commit_diff();
        let more: Vec<Discussion> = discussions().into_iter().chain([thread_on_line_13("new", 1)]).collect();
        app.apply(Incoming::Discussions { key: mr_key(), discussions: more });
        assert!(app.open.as_ref().unwrap().review.threads.is_empty());
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.open.as_ref().unwrap().review.threads.len(), discussions().len() + 1);
    }

    #[test]
    fn the_diff_of_a_commit_asked_before_another_one_is_dropped() {
        let mut app = with_commits();
        let first = enter(&mut app);
        press(&mut app, "j");
        let second = enter(&mut app);
        app.apply(commit_diff_of(&first));
        assert!(!app.reads_a_commit(), "the reader asked for another commit since");
        app.apply(commit_diff_of(&second));
        assert_eq!(app.open.as_ref().unwrap().one_commit.as_ref().map(|one| &one.commit), commits().get(1));
    }

    #[test]
    fn a_diff_that_arrives_once_the_pane_closed_is_dropped() {
        let mut app = with_commits();
        let asked = enter(&mut app);
        app.handle_key(code(KeyCode::Esc));
        app.apply(commit_diff_of(&asked));
        assert!(!app.reads_a_commit());
    }

    #[test]
    fn a_diff_that_cannot_be_read_says_so_and_enter_asks_again() {
        let mut app = with_commits();
        let sha = commits()[0].sha.clone();
        enter(&mut app);
        app.apply(Incoming::Failed { what: Failure::CommitDiff { key: mr_key(), sha }, message: "HTTP 500".into() });
        assert_eq!(toast(&app), "commit a1a1a1a1 not read: HTTP 500 · enter to retry");
        assert!(matches!(enter(&mut app).as_slice(), [Action::LoadCommitDiff { .. }]));
    }

    #[test]
    fn opening_another_mr_from_the_queue_drops_the_commit_diff() {
        let mut app = with_commit_diff();
        let other = MrKey::new("acme/widgets", 41);
        app.opening = Some(other.clone());
        let review = Review::new(Mr { number: 41, ..mr() }, &diffs(), vec![], &[]);
        app.apply(Incoming::Review { key: other.clone(), review: Box::new(review), cached: None });
        assert_eq!((app.open.as_ref().unwrap().key.clone(), app.reads_a_commit()), (other, false));
    }

    #[test]
    fn the_title_of_the_diff_names_the_commit_and_not_the_title_of_the_mr() {
        let mut app = with_commit_diff();
        let screen = render(&mut app, 200, 20);
        assert!(screen.contains("acme/widgets!42 · commit c3c3c3c3 ─"), "{screen}");
    }

    #[test]
    fn the_pane_says_which_commit_it_is_reading_until_its_diff_arrives() {
        let mut app = with_commits();
        enter(&mut app);
        assert!(render(&mut app, 150, 20).contains("Commits · 3 · reading a1a1a1a1"));
    }

    #[test]
    fn a_long_description_is_cut_so_the_diff_keeps_its_place() {
        let mut app = with_commits();
        let head = app.open.as_ref().unwrap().review.mr.refs.head.clone();
        let reasons: Vec<String> = (1..=30).map(|n| format!("reason {n}")).collect();
        let message = crate::forge::CommitMessage::parse(&format!("fix: x\n\n{}", reasons.join("\n")));
        let wordy = crate::forge::Commit { message, ..commits()[0].clone() };
        app.apply(Incoming::Commits { key: mr_key(), head, commits: vec![wordy] });
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        let screen = render(&mut app, 150, 20);
        assert!(screen.contains("│   …") && screen.contains("amount.half_up()"), "{screen}");
    }

    #[test]
    fn snapshot_commit_diff_wide() {
        let mut app = with_commit_diff();
        insta::assert_snapshot!("commit_diff_wide", render(&mut app, 200, 20));
    }

    #[test]
    fn snapshot_commit_diff_narrow() {
        let mut app = with_commit_diff();
        insta::assert_snapshot!("commit_diff_narrow", render(&mut app, 50, 20));
    }

    #[test]
    fn snapshot_commit_diff_zen() {
        let mut app = with_commit_diff();
        press(&mut app, "zz");
        insta::assert_snapshot!("commit_diff_zen", render(&mut app, 100, 14));
    }
}

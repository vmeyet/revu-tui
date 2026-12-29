//! One commit's diff, read in place of the MR's: `enter` in the commit pane opens it, `esc` gives the MR back.
//! It is a second `Open` held over the MR's own, which waits under it and still takes every poll and late answer.
use super::{Action, App, Commits, Failure, Focus, Incoming, MrKey, Open, Texts};
use crate::forge::{Commit, Mr, Refs, Sha};
use crate::review::Review;
use std::sync::Arc;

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
    /// The MR's own `Open`, whatever shows over it.
    pub(super) fn mr_layer(&self) -> &Self {
        self.one_commit.as_ref().map_or(self, |one| &one.mr)
    }

    /// This diff, of `commit`, shown over `mr`.
    fn laid_over(self, commit: Commit, mr: Self) -> Self {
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
        Self { commits: pane, ..Self::new(mr.key.clone(), review, None) }.laid_over(commit, mr)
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
    pub(super) fn reads_a_commit(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.one_commit.is_some())
    }

    /// `enter` in the commit pane: the diff of the commit under the cursor, asked for unless it is the one on screen
    /// or already on its way.
    pub(super) fn ask_commit_diff(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(commit) = open.commits.as_ref().and_then(Commits::under_cursor).cloned() else { return vec![] };
        if open.one_commit.as_ref().is_some_and(|one| one.commit.sha == commit.sha) {
            self.focus = Focus::Review;
            return vec![];
        }
        if open.commits.as_ref().is_some_and(|pane| pane.opening.as_ref() == Some(&commit.sha)) {
            return vec![];
        }
        let (key, at, sha) = (open.key.clone(), Box::new(mr_at(&open.review.mr, &commit)), commit.sha.clone());
        self.update_open(|open| Open { commits: open.commits.map(|pane| pane.waiting_for(sha)), ..open });
        vec![Action::LoadCommitDiff { key, commit: Box::new(commit), at }]
    }

    /// The diff arrived: it shows, unless the reader asked for another commit, closed the pane or left the MR meanwhile.
    /// It is dropped too, and says so, once the keys left the commit pane or a box that writes on the MR opened.
    pub(super) fn apply_commit_diff(&mut self, key: &MrKey, commit: Commit, review: Review) {
        if !self.awaits_commit(key, &commit.sha) {
            return;
        }
        let writes = self.input.is_some() || self.publish.is_some() || self.sharing.is_some() || self.brief.is_some();
        if self.focus != Focus::Side || writes {
            self.update_open(|open| Open { commits: open.commits.map(Commits::settled), ..open });
            return self.toast(format!("commit {} not opened · enter in the commit pane reads it", commit.sha.short()));
        }
        self.update_open(|open| open.reading(commit, review));
        self.focus = Focus::Review;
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

    /// The MR's own `Open` in place again, as it was left.
    pub(super) fn back_on_the_mr(&mut self) {
        self.update_open(|open| open.layers().mr);
    }

    /// `esc`: the MR's diff again as it was left, the keys back on its commit pane, whose cursor follows the commit
    /// the reader walked to meanwhile.
    pub(super) fn leave_commit_diff(&mut self) {
        let walked_to = self.open.as_ref().and_then(|open| open.commits.as_ref()?.under_cursor()).map(|commit| commit.sha.clone());
        self.back_on_the_mr();
        if let Some(sha) = walked_to {
            self.update_open(|open| Open { commits: open.commits.map(|pane| pane.on_commit(&sha)), ..open });
        }
        self.focus = if self.commits_open() { Focus::Side } else { Focus::Review };
    }

    /// An answer the commit's diff on screen asked for itself: the commits for its own pane.
    pub(super) fn commit_diff_asked_for(&self, incoming: &Incoming) -> bool {
        let Some(open) = self.open.as_ref().filter(|open| open.one_commit.is_some()) else { return false };
        match incoming {
            Incoming::Commits { head, .. } | Incoming::Failed { what: Failure::Commits { head, .. }, .. } => {
                open.commits.as_ref().is_some_and(|pane| pane.head == *head)
            }
            _ => false,
        }
    }

    /// What was read at a commit, applied to the commit's diff on screen before the MR gets it: a file, a Markdown
    /// file. Each layer guards on its own refs, and on a one-commit MR both have the same and both take it.
    pub(super) fn apply_to_the_commit_diff(&mut self, incoming: &Incoming) {
        if !self.reads_a_commit() {
            return;
        }
        match incoming {
            Incoming::File { key, path, sha, file } => self.apply_file(key, path.clone(), sha, Arc::clone(file)),
            Incoming::Prose { key, base, head, sides, versions } => {
                self.settle_prose_read(key, base, head, sides, Texts::Ready(Arc::clone(versions)));
            }
            Incoming::Failed { what: Failure::Prose { key, base, head, sides }, message } => {
                self.settle_prose_read(key, base, head, sides, Texts::Failed(message.clone()));
            }
            _ => {}
        }
    }

    /// `run` with the MR's own `Open` in place of the commit's diff: a poll, a push or a late answer is about the MR
    /// and must find it. The commit's diff comes back over it, unless the MR left the screen meanwhile, or `run`
    /// opened a box: its text is for the MR, so the MR stays on screen.
    pub(super) fn on_the_mr<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        let Some(open) = self.open.take() else { return run(self) };
        let Layers { mr, over } = open.layers();
        self.open = Some(mr);
        let answer = run(self);
        if let Some((diff, commit)) = over {
            let wrote = self.input.is_some();
            self.open = self.open.take().map(|mr| if mr.key == diff.key && !wrote { diff.laid_over(commit, mr) } else { mr });
        }
        answer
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
    fn esc_leaves_the_pane_cursor_on_the_commit_the_reader_walked_to() {
        let mut app = with_commit_diff();
        press(&mut app, "lk");
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        press(&mut app, "lk");
        app.handle_key(code(KeyCode::Esc));
        let pane = app.open.as_ref().unwrap().commits.as_ref().unwrap();
        assert_eq!(pane.under_cursor(), commits().first());
    }

    #[test]
    fn a_second_enter_on_a_commit_on_its_way_asks_nothing() {
        let mut app = with_commits();
        enter(&mut app);
        assert_eq!(enter(&mut app), vec![]);
    }

    #[test]
    fn every_key_that_writes_marks_or_asks_about_the_mr_does_nothing_and_says_why() {
        for key in ["c", "C", "s", "E", "R", "P", "A", "M", "H", "Y", "+", "o", "y", "p", "i", "T", "m", "a", "zv"] {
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
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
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
    fn a_selection_is_copied_and_cannot_be_commented_on() {
        let mut app = with_commit_diff();
        press(&mut app, "]cjV");
        assert_eq!(press(&mut app, "c"), vec![]);
        assert!(app.input.is_none());
        assert!(matches!(press(&mut app, "y").as_slice(), [Action::Copy { text, .. }] if text == " fn round(amount: Amount) -> Amount {"));
    }

    #[test]
    fn a_command_about_the_mr_is_refused_while_the_keys_are_on_the_queue() {
        let mut app = with_commit_diff();
        press(&mut app, "hh:approve");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![]);
        assert_eq!(toast(&app), "`approve` does nothing here");
    }

    #[test]
    fn a_draft_the_forge_does_not_hold_yet_still_counts_while_a_commit_is_read() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        type_text(&mut app, "nit");
        press(&mut app, "L");
        let head = app.open.as_ref().unwrap().review.mr.refs.head.clone();
        app.apply(Incoming::Commits { key: mr_key(), head, commits: commits() });
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        assert_eq!((app.reads_a_commit(), app.unsaved_drafts()), (true, 1));
    }

    #[test]
    fn more_lines_are_read_at_the_commit_and_land_on_its_diff() {
        let mut app = with_commit_diff();
        press(&mut app, "]c");
        let (sha, path) = (commits()[2].sha.clone(), "src/pay/round.rs".to_owned());
        assert_eq!(press(&mut app, "="), vec![Action::LoadFile { key: mr_key(), path: path.clone(), sha: sha.clone(), coloured: false }]);
        app.apply(Incoming::File { key: mr_key(), path: path.clone(), sha, file: WholeFile::plain("one\ntwo\n").into() });
        assert!(app.open.as_ref().unwrap().review.context.files.contains_key(&path));
    }

    #[test]
    fn more_lines_of_a_commit_have_their_syntax_colours() {
        let mut app = with_commits();
        press(&mut app, "G");
        let asked = enter(&mut app);
        let [Action::LoadCommitDiff { key, commit, at }] = asked.as_slice() else { panic!("{asked:?}") };
        let path = "src/price.ts";
        let diff = "@@ -2 +2 @@\n-let a = 1;\n+let a = 2;\n".to_owned();
        let file = DiffFile { diff, old_path: path.into(), new_path: path.into(), ..DiffFile::default() };
        let review = Box::new(Review::new(at.as_ref().clone(), &[file], vec![], &[]));
        app.apply(Incoming::CommitDiff { key: key.clone(), commit: commit.clone(), review });
        press(&mut app, "]c");
        let sha = commit.sha.clone();
        assert_eq!(press(&mut app, "="), [Action::LoadFile { key: mr_key(), path: path.into(), sha: sha.clone(), coloured: true }]);
        let file = WholeFile::coloured(path, "// one price\nlet a = 2;\n").into();
        app.apply(Incoming::File { key: mr_key(), path: path.into(), sha, file });
        let comment = Theme::default().syntax.colour(crate::syntax::Token::Comment);
        assert_eq!(cell_of(&cells(&mut app, 120, 40), "// one price").fg, comment);
    }

    #[test]
    fn a_file_the_mr_asked_for_lands_on_the_mr_while_a_commit_is_read() {
        let mut app = with_commit_diff();
        let path = "src/pay/charge.rs".to_owned();
        app.apply(Incoming::File { key: mr_key(), path: path.clone(), sha: "bbbb".into(), file: WholeFile::plain("one\n").into() });
        let open = app.open.as_ref().unwrap();
        assert!(!open.review.context.files.contains_key(&path) && open.mr_layer().review.context.files.contains_key(&path));
    }

    /// The MR's last commit read over the MR, the prose view of the same Markdown file open on both: the same key,
    /// head and sides, and only the base tells the two answers apart.
    fn prose_on_both_layers(parent: &str) -> (App, Sides) {
        let diff = "@@ -1 +1 @@\n-old\n+new\n";
        let file =
            DiffFile { diff: diff.into(), old_path: "docs/README.md".into(), new_path: "docs/README.md".into(), ..DiffFile::default() };
        let mut app = with_opened(Review::new(mr(), std::slice::from_ref(&file), vec![], &[]));
        press(&mut app, "v");
        type_text(&mut app, ":commits");
        let last = crate::forge::Commit { sha: "bbbb".into(), parent: Some(parent.into()), ..commits()[2].clone() };
        app.apply(Incoming::Commits { key: mr_key(), head: "bbbb".into(), commits: vec![last] });
        let asked = enter(&mut app);
        let [Action::LoadCommitDiff { key, commit, at }] = asked.as_slice() else { panic!("{asked:?}") };
        let review = Box::new(Review::new(at.as_ref().clone(), &[file], vec![], &[]));
        app.apply(Incoming::CommitDiff { key: key.clone(), commit: commit.clone(), review });
        let read = press(&mut app, "v");
        let [Action::LoadProse { sides, .. }] = read.as_slice() else { panic!("{read:?}") };
        (app, sides.clone())
    }

    fn prose_texts(app: &App) -> [&Texts; 2] {
        let open = app.open.as_ref().unwrap();
        [&open.prose.as_ref().unwrap().texts, &open.mr_layer().prose.as_ref().unwrap().texts]
    }

    #[test]
    fn a_markdown_file_read_from_the_parent_of_the_commit_settles_the_commit_view_alone() {
        let (mut app, sides) = prose_on_both_layers("cccc");
        let versions = Arc::new(Versions::default());
        app.apply(Incoming::Prose { key: mr_key(), base: "cccc".into(), head: "bbbb".into(), sides, versions });
        assert!(matches!(prose_texts(&app), [Texts::Ready(_), Texts::Waiting]));
    }

    #[test]
    fn a_markdown_file_the_mr_could_not_read_fails_the_view_of_the_mr_alone() {
        let (mut app, sides) = prose_on_both_layers("cccc");
        let what = Failure::Prose { key: mr_key(), base: "aaaa".into(), head: "bbbb".into(), sides };
        app.apply(Incoming::Failed { what, message: "HTTP 500".into() });
        assert!(matches!(prose_texts(&app), [Texts::Waiting, Texts::Failed(_)]));
    }

    #[test]
    fn a_markdown_file_of_a_one_commit_mr_settles_the_view_of_the_commit_and_of_the_mr() {
        let (mut app, sides) = prose_on_both_layers("aaaa");
        let versions = Arc::new(Versions::default());
        app.apply(Incoming::Prose { key: mr_key(), base: "aaaa".into(), head: "bbbb".into(), sides, versions });
        assert!(matches!(prose_texts(&app), [Texts::Ready(_), Texts::Ready(_)]));
    }

    #[test]
    fn a_diff_that_arrives_under_a_share_box_opened_from_the_commit_pane_is_dropped_and_says_so() {
        let mut app = with_commits();
        app.share_targets = vec![share_target(None)];
        let asked = enter(&mut app);
        press(&mut app, "Y");
        app.apply(commit_diff_of(&asked));
        assert!(app.sharing.is_some() && !app.reads_a_commit());
        assert_eq!(toast(&app), "commit a1a1a1a1 not opened · enter in the commit pane reads it");
    }

    #[test]
    fn a_diff_that_arrives_under_the_help_or_the_palette_shows() {
        for over in ["?", ":"] {
            let mut app = with_commits();
            let asked = enter(&mut app);
            press(&mut app, over);
            app.apply(commit_diff_of(&asked));
            assert!(app.reads_a_commit(), "{over}");
        }
    }

    #[test]
    fn the_finder_and_the_number_of_the_mr_show_its_own_diff() {
        let mut found = with_commit_diff();
        found.handle_key(ctrl_k());
        type_text(&mut found, "42");
        let mut named = with_commit_diff();
        type_text(&mut named, ":go !42");
        assert_eq!((found.reads_a_commit(), named.reads_a_commit()), (false, false));
    }

    #[test]
    fn r_on_a_commit_diff_posts_again_the_drafts_the_forge_does_not_hold_and_they_land_on_the_mr() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        type_text(&mut app, "nit");
        press(&mut app, "L");
        app.apply(Incoming::Commits { key: mr_key(), head: "bbbb".into(), commits: commits() });
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        let retried: Vec<Action> = press(&mut app, "r").into_iter().filter(|action| matches!(action, Action::SaveDraft { .. })).collect();
        app.apply(saved(&retried, HeldDraftId(9)));
        assert_eq!(app.open.as_ref().unwrap().mr_layer().review.drafts[0].id, Some(HeldDraftId(9)));
    }

    #[test]
    fn a_draft_edit_the_forge_refused_takes_the_mr_back_and_enter_sends_it_again() {
        let mut app = with_saved_draft();
        let held = Box::new(app.open.as_ref().unwrap().review.drafts[0].clone());
        press(&mut app, "L");
        app.apply(Incoming::Commits { key: mr_key(), head: "bbbb".into(), commits: commits() });
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        let what = Failure::DraftUpdate { key: mr_key(), held, wanted: "better".into() };
        app.apply(Incoming::Failed { what, message: "offline".into() });
        assert!(!app.reads_a_commit());
        let sent = enter(&mut app);
        assert!(matches!(sent.as_slice(), [Action::UpdateDraft { id: HeldDraftId(9), .. }]), "{sent:?}");
        assert_eq!(app.open.as_ref().unwrap().review.drafts[0].body, "better");
    }

    #[test]
    fn the_pipeline_asked_from_the_cover_is_the_one_of_the_mr() {
        let mut app = with_commit_diff();
        let asked = press(&mut app, "hip");
        assert!(asked.contains(&Action::LoadChecks { key: mr_key(), head: "bbbb".into() }), "{asked:?}");
        assert!(!app.reads_a_commit() && app.pipeline_open());
    }

    #[test]
    fn l_from_the_queue_goes_back_to_the_commit_diff_and_its_cursor() {
        let mut app = with_commit_diff();
        press(&mut app, "]c");
        let before = app.open.clone();
        press(&mut app, "hl");
        assert_eq!((&app.open, app.focus), (&before, Focus::Review));
    }

    #[test]
    fn enter_on_the_row_of_the_mr_opens_its_own_diff() {
        let mut app = with_commit_diff();
        press(&mut app, "h");
        enter(&mut app);
        assert_eq!((app.reads_a_commit(), app.focus), (false, Focus::Review));
    }

    #[test]
    fn a_diff_that_arrives_under_a_comment_box_is_dropped_and_the_draft_lands_on_the_mr() {
        let mut app = with_commits();
        let asked = enter(&mut app);
        press(&mut app, "h");
        on_line(&mut app);
        press(&mut app, "c");
        app.apply(commit_diff_of(&asked));
        assert!(!app.reads_a_commit());
        let save = type_text(&mut app, "nit");
        app.apply(saved(&save, HeldDraftId(9)));
        assert_eq!(deletes(&app.take_actions()), [] as [HeldDraftId; 0]);
        assert_eq!(app.draft_count(), 1);
    }

    #[test]
    fn a_comment_that_failed_to_post_takes_the_mr_back_on_screen_for_its_box() {
        let mut app = with_review();
        on_line(&mut app);
        let to = Post::Thread(Box::new(app.position_here().unwrap()));
        press(&mut app, "L");
        let head = app.open.as_ref().unwrap().review.mr.refs.head.clone();
        app.apply(Incoming::Commits { key: mr_key(), head, commits: commits() });
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        app.apply(Incoming::Failed { what: Failure::Post { key: mr_key(), to }, message: "HTTP 403".into() });
        assert!(!app.reads_a_commit());
        let save = type_text(&mut app, "nit");
        app.apply(saved(&save, HeldDraftId(9)));
        assert_eq!(deletes(&app.take_actions()), [] as [HeldDraftId; 0]);
        assert_eq!(app.draft_count(), 1);
    }

    #[test]
    fn a_fold_on_the_commit_diff_saves_nothing_for_the_mr() {
        let mut app = with_commit_diff();
        let viewed = app.progress.clone();
        assert_eq!(press(&mut app, "za"), vec![]);
        assert!(!app.open.as_ref().unwrap().review.fold.file_is_open("src/pay/round.rs"), "the file folds all the same");
        press(&mut app, "j");
        let ticked = app.tick();
        app.now += Duration::from_secs(2);
        let ticked = [ticked, app.tick()].concat();
        assert!(ticked.iter().all(|action| !matches!(action, Action::SaveState { .. })), "{ticked:?}");
        assert_eq!(app.progress, viewed);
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
        assert_eq!(app.drawn.diff_header, 2 + 5, "two rows for the commit, then a third of the 16 rows of the pane");
    }

    #[test]
    fn a_pane_with_room_for_one_row_of_description_draws_none() {
        let mut app = with_commit_diff();
        let screen = render(&mut app, 150, 8);
        assert!(screen.contains("▾ src/pay/round.rs"), "the diff keeps the rows: {screen}");
        assert_eq!(app.drawn.diff_header, 2);
    }

    #[test]
    fn a_commit_without_a_description_has_its_two_rows_alone() {
        let mut app = with_commits();
        let asked = enter(&mut app);
        app.apply(commit_diff_of(&asked));
        render(&mut app, 150, 20);
        assert_eq!(app.drawn.diff_header, 2);
    }

    #[test]
    fn a_full_page_moves_by_the_rows_drawn_under_the_header_of_the_commit() {
        let mut app = with_commits();
        press(&mut app, "G");
        let asked = enter(&mut app);
        let [Action::LoadCommitDiff { key, commit, at }] = asked.as_slice() else { panic!("{asked:?}") };
        let review = Box::new(long_review().with_mr(at.as_ref().clone()));
        app.apply(Incoming::CommitDiff { key: key.clone(), commit: commit.clone(), review });
        render(&mut app, 120, 30);
        let top = app.open.as_ref().unwrap().selected;
        let drawn = usize::from(app.areas.review.height - 2 - app.drawn.diff_header);
        app.handle_key(ctrl('f'));
        assert_eq!(app.open.as_ref().unwrap().selected, top + drawn - 2, "two rows of the last page stay in sight");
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

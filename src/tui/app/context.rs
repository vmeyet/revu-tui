//! The unchanged lines around hunks, `=`, and one file whole, `:context all`, read from the file at the head commit.
use super::{Action, App, MrKey};
use crate::forge::Sha;
use crate::review::{Around, Context, FileKind, Row, WholeFile};
use std::sync::Arc;

/// The lines one `=` adds from the `@@` line of a hunk, and from any other row of it.
const MORE_ABOVE: Around = Around { above: 10, below: 0 };
const MORE_AROUND: Around = Around { above: 10, below: 10 };

impl App {
    /// `=`: ten more unchanged lines around the hunk under the cursor, above it only from its `@@` line.
    pub(super) fn expand_context(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some((file, hunk)) = open.row().and_then(Row::hunk) else {
            self.toast("move into a hunk first");
            return vec![];
        };
        let more = if matches!(open.row(), Some(Row::Hunk { .. })) { MORE_ABOVE } else { MORE_AROUND };
        let context = open.review.context.clone().with_more_around(file, hunk, more);
        self.show_context(file, context)
    }

    /// `:context all`: every line of the file under the cursor, its hunks in place; a folded file opens.
    pub(super) fn show_whole_file(&mut self) -> Vec<Action> {
        let Some((file, open)) = self.file_under_cursor().zip(self.open.as_ref()) else { return vec![] };
        let (path, hunks) = (open.review.files[file].new_path.clone(), open.review.files[file].hunks.len());
        if hunks == 0 {
            self.toast("the diff of this file has no lines");
            return vec![];
        }
        let context = open.review.context.clone().with_every_line(file, hunks);
        let saved = self.unfold_file(&path);
        saved.into_iter().chain(self.show_context(file, context)).collect()
    }

    /// `:context`: the diff of the file under the cursor alone, whatever was shown around its hunks.
    pub(super) fn show_hunks_alone(&mut self) {
        let Some(file) = self.file_under_cursor() else { return };
        self.update_open(|open| open.relaid(|review| review.with_context_changed(|context| context.without_lines_around(file))));
    }

    fn file_under_cursor(&mut self) -> Option<usize> {
        let file = self.open.as_ref().and_then(|open| open.row()?.file());
        if file.is_none() {
            self.toast("move onto a file first");
        }
        file
    }

    /// Lays the diff out with `context`, and asks for the text of `file` when it was not read yet.
    /// A deleted file has none at the head, and its diff already holds every line.
    fn show_context(&mut self, file: usize, context: Context) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let shown = &open.review.files[file];
        let is_missing = shown.kind != FileKind::Deleted && !context.files.contains_key(&shown.new_path);
        let load = is_missing.then(|| Action::LoadFile {
            key: open.key.clone(),
            path: shown.new_path.clone(),
            sha: open.review.mr.refs.head.clone(),
            coloured: shown.is_coloured(),
        });
        self.update_open(|open| open.relaid(|review| review.with_context(context)));
        load.into_iter().collect()
    }

    /// A file read whole arrived: the hunks waiting on it show their extra lines, unless a push moved the head since it was asked.
    pub(super) fn apply_file(&mut self, key: &MrKey, path: String, sha: &Sha, file: Arc<WholeFile>) {
        let Some(open) = self.open.take_if(|o| &o.key == key && &o.review.mr.refs.head == sha) else { return };
        self.open = Some(open.relaid(|review| review.with_context_changed(|context| context.with_file(path, file))));
    }
}

#[cfg(test)]
mod tests {
    use crate::diff::fold::Fold;
    use crate::review::{Anchor, Draft, FileKind, Side};
    use crate::tui::app::test_support::*;

    fn file_of(path: &str, diff: &str) -> DiffFile {
        DiffFile { diff: diff.into(), old_path: path.into(), new_path: path.into(), ..DiffFile::default() }
    }

    #[test]
    fn equals_loads_the_file_once_and_shows_ten_more_lines_around_the_hunk() {
        let mut app = with_review();
        press(&mut app, "]cj");
        let actions = press(&mut app, "=");
        let open = app.open.clone().unwrap();
        let path = open.review.files[0].new_path.clone();
        assert!(
            matches!(actions.as_slice(), [Action::LoadFile { path: p, sha, .. }] if *p == path && *sha == open.review.mr.refs.head),
            "{actions:?}"
        );
        let text: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        let contexts = |app: &App| app.open.as_ref().unwrap().rows.iter().filter(|r| matches!(r, Row::Context { .. })).count();
        app.apply(Incoming::File { key: mr_key(), path: path.clone(), sha: "01d".into(), file: WholeFile::plain(&text).into() });
        assert_eq!(contexts(&app), 0, "a file read at another head is dropped");
        app.apply(Incoming::File { key: mr_key(), path, sha: "bbbb".into(), file: WholeFile::plain(&text).into() });
        assert_eq!(contexts(&app), 20, "ten above, ten below");
        assert_eq!(press(&mut app, "="), vec![], "the file is read once");
        let screen = render(&mut app, 120, 40);
        assert!(screen.contains("line 2"), "{screen}");
        let pushed = Mr { refs: crate::forge::Refs { head: "cccc".into(), ..mr().refs }, ..mr() };
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(Review::new(pushed, &diffs(), discussions(), &[])), cached: None });
        assert_eq!(contexts(&app), 0, "after a push the lines around hunks are read again");
    }

    const PRICE_DIFF: &str = "@@ -4 +4 @@\n-const unit = 10;\n+const unit = 100;\n";
    const PRICE_TEXT: &str = "/* Prices\n   in cents\n*/\nconst unit = 100;\nconst name = \"book\";\n";

    /// The file the hunk under the cursor asks for with `=`, `text` read as the loader reads it.
    fn expand(app: &mut App, text: &str) {
        let asked = press(app, "=");
        let [Action::LoadFile { key, path, sha, coloured }] = asked.as_slice() else { panic!("{asked:?}") };
        let file = if *coloured { WholeFile::coloured(path, text) } else { WholeFile::plain(text) };
        app.apply(Incoming::File { key: key.clone(), path: path.clone(), sha: sha.clone(), file: file.into() });
    }

    fn colour_of(app: &mut App, text: &str) -> Color {
        cell_of(&cells(app, 120, 40), text).fg
    }

    fn syntax_colour(token: crate::syntax::Token) -> Color {
        Theme::default().syntax.colour(token)
    }

    #[test]
    fn lines_read_around_a_hunk_have_the_syntax_colours_of_the_diff() {
        let mut app = with_review_of("src/price.ts", PRICE_DIFF);
        press(&mut app, "]cj");
        expand(&mut app, PRICE_TEXT);
        assert_eq!(colour_of(&mut app, "\"book\""), syntax_colour(crate::syntax::Token::String));
    }

    #[test]
    fn a_comment_that_starts_above_the_lines_read_around_a_hunk_keeps_its_colour() {
        let diff = PRICE_DIFF.replace("-4 +4", "-14 +14");
        let text = format!("/* Prices\n{}   in cents\n*/\nconst unit = 100;\n", "   more\n".repeat(10));
        let mut app = with_review_of("src/price.ts", &diff);
        press(&mut app, "]c");
        expand(&mut app, &text);
        assert!(!render(&mut app, 120, 40).contains("Prices"), "its first line is not shown");
        assert_eq!(colour_of(&mut app, "in cents"), syntax_colour(crate::syntax::Token::Comment));
    }

    #[test]
    fn lines_read_again_after_a_push_have_the_colours_of_the_new_text() {
        let mut app = with_review_of("src/price.ts", PRICE_DIFF);
        press(&mut app, "]c");
        expand(&mut app, PRICE_TEXT);
        let refs = crate::forge::Refs { head: "cccc".into(), ..mr().refs };
        let pushed = app.open.as_ref().unwrap().review.clone().with_mr(Mr { refs, ..mr() });
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(pushed), cached: None });
        expand(&mut app, &PRICE_TEXT.replace("/* Prices", "let a;").replace("*/", "let b;").replace("   in cents", "const cents = 1;"));
        assert_eq!(colour_of(&mut app, "const cents"), syntax_colour(crate::syntax::Token::Keyword));
    }

    #[test]
    fn lines_read_around_a_hunk_stay_plain_when_the_diff_is() {
        let large = DiffFile { too_large: true, ..file_of("src/price.ts", PRICE_DIFF) };
        for file in [large, file_of("src/price.xyz", PRICE_DIFF)] {
            let mut app = with_opened(Review::new(mr(), std::slice::from_ref(&file), vec![], &[]));
            press(&mut app, "zo]cj");
            expand(&mut app, PRICE_TEXT);
            assert_eq!(colour_of(&mut app, "\"book\""), Color::Reset, "{}", file.new_path);
        }
    }

    /// `:context` with `argument`, and the file it asks for, `text`, read at the head.
    fn context(app: &mut App, argument: &str, text: &str) {
        for action in command(app, &format!(":context {argument}")) {
            let Action::LoadFile { key, path, sha, .. } = action else { continue };
            app.apply(Incoming::File { key, path, sha, file: WholeFile::plain(text).into() });
        }
    }

    fn numbered(lines: u32) -> String {
        (1..=lines).map(|n| format!("line {n}\n")).collect()
    }

    /// The unchanged lines read from the whole file, as (file, line).
    fn contexts(app: &App) -> Vec<(usize, u32)> {
        let line = |row: &Row| if let Row::Context { file, new, .. } = row { Some((*file, *new)) } else { None };
        app.open.as_ref().unwrap().rows.iter().filter_map(line).collect()
    }

    fn row(app: &App) -> &Row {
        app.open.as_ref().unwrap().row().unwrap()
    }

    #[test]
    fn equals_on_the_line_of_a_hunk_shows_ten_more_lines_above_it_only() {
        let mut app = with_review();
        press(&mut app, "]c]c");
        expand(&mut app, &numbered(60));
        assert_eq!(contexts(&app), (31..41).map(|n| (0, n)).collect::<Vec<_>>());
        assert!(matches!(row(&app), Row::Hunk { index: 1, .. }), "{:?}", row(&app));
        press(&mut app, "j=");
        assert_eq!(contexts(&app), (21..41).chain(45..55).map(|n| (0, n)).collect::<Vec<_>>(), "on a line it goes both ways");
    }

    #[test]
    fn context_all_shows_every_line_of_the_file_under_the_cursor_and_context_none() {
        let mut app = with_review();
        let plain = app.open.as_ref().unwrap().rows.clone();
        press(&mut app, "]cj");
        context(&mut app, "all", &numbered(60));
        let around = (1..12).chain(17..41).chain(45..61);
        assert_eq!(contexts(&app), around.map(|n| (0, n)).collect::<Vec<_>>());
        assert!(!render(&mut app, 120, 100).contains("hidden"), "nothing is left to count");
        press(&mut app, "=");
        context(&mut app, "", "");
        assert_eq!(app.open.as_ref().unwrap().rows, plain);
        assert_eq!(press(&mut app, "="), [], "its text is still there");
        assert_eq!(contexts(&app).len(), 20);
    }

    #[test]
    fn context_acts_on_the_file_under_the_cursor_alone() {
        let far = "@@ -30 +30 @@\n-a\n+b\n";
        let mut app = with_opened(Review::new(mr(), &[file_of("a.rs", far), file_of("b.rs", far)], vec![], &[]));
        context(&mut app, "all", &numbered(40));
        app.handle_key(code(KeyCode::Tab));
        context(&mut app, "all", &numbered(40));
        assert_eq!(contexts(&app).len(), 2 * 39);
        context(&mut app, "", "");
        assert!(contexts(&app).iter().all(|(file, _)| *file == 0) && contexts(&app).len() == 39);
    }

    #[test]
    fn the_cursor_stays_on_its_line_of_code_when_the_whole_file_shows() {
        let mut app = with_review();
        press(&mut app, "]c]cj");
        let on_a_line = row(&app).clone();
        context(&mut app, "all", &numbered(60));
        assert_eq!(*row(&app), on_a_line);
    }

    #[test]
    fn the_cursor_stays_on_a_line_between_two_hunks_that_moves_from_one_to_the_other() {
        let mut app = with_review();
        press(&mut app, "]c]c");
        expand(&mut app, &numbered(60));
        press(&mut app, "j");
        assert!(matches!(row(&app), Row::Context { hunk: 1, new: 31, .. }), "{:?}", row(&app));
        context(&mut app, "all", "");
        assert!(matches!(row(&app), Row::Context { hunk: 0, new: 31, .. }), "{:?}", row(&app));
    }

    #[test]
    fn context_off_a_file_says_so() {
        for argument in ["all", ""] {
            let mut app = with_review();
            walk_to_header(&mut app);
            assert_eq!(command(&mut app, &format!(":context {argument}")), []);
            assert_eq!(toast(&app), "move onto a file first");
        }
    }

    /// The cursor on the row of the MR itself, which is of no file.
    fn walk_to_header(app: &mut App) {
        app.review_jump_to(|row| *row == Row::Header);
    }

    #[test]
    fn context_all_opens_a_folded_file_and_saves_it_open() {
        let mut app = with_review();
        press(&mut app, "zc");
        let actions = command(&mut app, ":context all");
        assert!(matches!(actions.as_slice(), [Action::SaveState { .. }, Action::LoadFile { .. }]), "{actions:?}");
        assert_eq!(app.open.as_ref().unwrap().review.fold.file_fold("src/pay/charge.rs"), Fold::Open);
    }

    #[test]
    fn context_all_on_a_file_with_no_hunk_asks_for_nothing_and_says_so() {
        for kind in [FileKind::Modified, FileKind::Renamed] {
            let logo = DiffFile { change: kind, ..file_of("logo.png", "") };
            let mut app = with_opened(Review::new(mr(), &[logo], vec![], &[]));
            assert_eq!(command(&mut app, ":context all"), []);
            assert_eq!(toast(&app), "the diff of this file has no lines");
        }
    }

    #[test]
    fn a_deleted_file_is_not_read_at_the_head_which_does_not_have_it() {
        let gone = DiffFile { change: FileKind::Deleted, ..file_of("old.rs", "@@ -1,2 +0,0 @@\n-a\n-b\n") };
        let mut app = with_opened(Review::new(mr(), &[gone], vec![], &[]));
        assert_eq!(command(&mut app, ":context all"), []);
        press(&mut app, "]c");
        assert_eq!(press(&mut app, "="), []);
    }

    #[test]
    fn a_push_brings_back_the_plain_diff() {
        let mut app = with_review();
        context(&mut app, "all", &numbered(60));
        let pushed = Mr { refs: crate::forge::Refs { head: "cccc".into(), ..mr().refs }, ..mr() };
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(Review::new(pushed, &diffs(), discussions(), &[])), cached: None });
        assert_eq!(contexts(&app), []);
    }

    #[test]
    fn a_draft_on_a_line_of_the_whole_file_marks_it() {
        let mut app = with_review();
        context(&mut app, "all", &numbered(60));
        let on_30 = Anchor { path: "src/pay/charge.rs".into(), side: Side::New, line: 30 };
        app.update_open(|open| open.with_drafts_changed(|_| vec![Draft::at(on_30, "why?")]));
        walk_to(&mut app, |row| matches!(row, Row::Context { new: 30, .. }));
        assert!(marker_here(&app).is_some());
    }

    #[test]
    fn snapshot_a_hunk_expanded_above() {
        let mut app = with_review();
        press(&mut app, "]c]c");
        expand(&mut app, &numbered(60));
        insta::assert_snapshot!("context_above", render(&mut app, 110, 40));
    }
}

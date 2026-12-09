//! One changed file as the review reads it: its parsed hunks, its counts, and its syntax colours.
use super::{Anchor, Side};
use crate::diff::fold::FileMeta;
use crate::diff::label::{self, ChangeLabel};
use crate::diff::words;
use crate::diff::{self, Hunk, LineKind};
use crate::forge::{DiffFile, FileKind};
use crate::syntax::{self, Spans};
use std::sync::OnceLock;

/// Above this many lines a file starts folded, whatever the forge says, and marks no changed words.
const TOO_LARGE_LINES: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct File {
    pub(crate) old_path: String,
    pub(crate) new_path: String,
    pub(crate) kind: FileKind,
    pub(crate) binary: bool,
    pub(crate) too_large: bool,
    pub(crate) hunks: Vec<Hunk>,
    pub(crate) additions: usize,
    pub(crate) deletions: usize,
    /// The worst label of its hunks; none for a binary or too large file, or one without hunks.
    pub(crate) label: Option<ChangeLabel>,
    colours: Colours,
}

/// The syntax colours of a file, per hunk and per line, each hunk highlighted the first time one of its lines is
/// read: a folded file costs nothing until it is opened and drawn.
#[derive(Clone, Default)]
struct Colours {
    language: Option<&'static syntax::Language>,
    hunks: Vec<OnceLock<Vec<Spans>>>,
}

impl Colours {
    fn coloured(&self) -> usize {
        self.hunks.iter().filter(|hunk| hunk.get().is_some()).count()
    }
}

/// Colours follow from the hunks and the path, so files equal in those have equal colours, highlighted yet or not.
impl PartialEq for Colours {
    fn eq(&self, other: &Self) -> bool {
        self.language.map(|l| l.name) == other.language.map(|l| l.name)
    }
}

impl Eq for Colours {}

impl std::fmt::Debug for Colours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Colours")
            .field("language", &self.language.map(|l| l.name))
            .field("coloured", &self.coloured())
            .finish_non_exhaustive()
    }
}

impl File {
    pub(crate) fn from_diff(diff: &DiffFile) -> Self {
        let kind = diff.change;
        let path = if kind == FileKind::Deleted { &diff.old_path } else { &diff.new_path };
        let parsed = diff::parse(&diff.diff);
        let too_large = diff.too_large || parsed.iter().map(|h| h.lines.len()).sum::<usize>() > TOO_LARGE_LINES;
        let marked = if too_large { words::mark_whitespace_only(&parsed) } else { words::mark_file(&parsed) };
        let hunks: Vec<Hunk> = marked.into_iter().map(|hunk| label::labelled(hunk, path)).collect();
        let count = |kind: LineKind| hunks.iter().flat_map(|h| &h.lines).filter(|l| l.kind == kind).count();
        let language = syntax::language_for(path, &syntax::LANGUAGES).filter(|_| !too_large);
        let colours = Colours { language, hunks: hunks.iter().map(|_| OnceLock::new()).collect() };
        Self {
            old_path: diff.old_path.clone(),
            new_path: diff.new_path.clone(),
            kind,
            binary: diff.diff.is_empty() && !matches!(kind, FileKind::Mode | FileKind::Renamed),
            too_large,
            colours,
            additions: count(LineKind::Added),
            deletions: count(LineKind::Removed),
            label: hunks.iter().filter_map(|hunk| hunk.label).max().filter(|_| !too_large),
            hunks,
        }
    }

    /// The syntax colours of one diff line, its hunk highlighted on the first ask; empty when the file is not coloured.
    pub(crate) fn spans(&self, hunk: usize, line: usize) -> &[(std::ops::Range<usize>, syntax::Token)] {
        self.hunk_spans(hunk).and_then(|lines| lines.get(line)).map_or(&[], Vec::as_slice)
    }

    /// Highlights a hunk now, so drawing it later finds its colours made.
    pub(super) fn colour_hunk(&self, hunk: usize) {
        self.hunk_spans(hunk);
    }

    /// The syntax colours of every line of a hunk, highlighted on the first ask; `None` when the file is not coloured.
    fn hunk_spans(&self, hunk: usize) -> Option<&[Spans]> {
        let (Some(language), Some(cell), Some(lines)) = (self.colours.language, self.colours.hunks.get(hunk), self.hunks.get(hunk)) else {
            return None;
        };
        Some(cell.get_or_init(|| colour(language, lines)))
    }

    /// Builds the grammar of this file's language now, so the first hunk drawn does not wait for it.
    pub(super) fn load_grammar(&self) {
        if let Some(language) = self.colours.language {
            syntax::load(language);
        }
    }

    /// How many hunks were highlighted so far.
    #[cfg(test)]
    pub(crate) fn coloured_hunks(&self) -> usize {
        self.colours.coloured()
    }

    /// Names this file's change: equal fingerprints mean nothing was pushed to it since.
    pub(crate) fn fingerprint(&self) -> String {
        let mut hash = sha1_smol::Sha1::new();
        for hunk in &self.hunks {
            hash.update(hunk.header.as_bytes());
            for line in &hunk.lines {
                hash.update(&[line.kind as u8]);
                hash.update(line.text.as_bytes());
                hash.update(b"\n");
            }
        }
        hash.digest().to_string()
    }

    pub(crate) fn meta(&self) -> FileMeta {
        FileMeta { path: self.new_path.clone(), too_large: self.too_large, binary: self.binary }
    }

    pub(super) fn path_on(&self, side: Side) -> &str {
        match side {
            Side::New => &self.new_path,
            Side::Old => &self.old_path,
        }
    }

    /// Whether the file exists on `side`: an added or a deleted one has a path on both all the same.
    pub(super) fn exists_on(&self, side: Side) -> bool {
        match side {
            Side::New => self.kind != FileKind::Deleted,
            Side::Old => self.kind != FileKind::Added,
        }
    }

    pub(super) fn line_at(&self, anchor: &Anchor) -> Option<&diff::Line> {
        if self.path_on(anchor.side) != anchor.path {
            return None;
        }
        self.hunks.iter().flat_map(|h| &h.lines).find(|l| match anchor.side {
            Side::New => l.new == Some(anchor.line),
            Side::Old => l.old == Some(anchor.line),
        })
    }
}

/// Each side of a hunk is highlighted as one text, so a string or comment spanning lines keeps its
/// colour; each line then takes the spans of the side it belongs to (context lines, the new side).
fn colour(language: &syntax::Language, hunk: &Hunk) -> Vec<Spans> {
    let side = |skip: LineKind| -> (Vec<usize>, Vec<Spans>) {
        let indexes: Vec<usize> = hunk.lines.iter().enumerate().filter(|(_, l)| l.kind != skip).map(|(i, _)| i).collect();
        let text: Vec<&str> = indexes.iter().map(|&i| hunk.lines[i].text.as_str()).collect();
        (indexes, syntax::highlight(language, &text.join("\n")))
    };
    let (old_lines, old_spans) = side(LineKind::Added);
    let (new_lines, new_spans) = side(LineKind::Removed);
    let mut lines = vec![Spans::new(); hunk.lines.len()];
    for (index, spans) in old_lines.into_iter().zip(old_spans) {
        lines[index] = spans;
    }
    for (index, spans) in new_lines.into_iter().zip(new_spans) {
        lines[index] = spans;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::Review;
    use super::super::tests::{charge, mr};
    use super::*;

    fn cart() -> DiffFile {
        DiffFile {
            diff: include_str!("fixtures/cart.ts.diff").to_owned(),
            old_path: "src/cart.ts".into(),
            new_path: "src/cart.ts".into(),
            ..DiffFile::default()
        }
    }

    fn has_span(file: &File, line: usize, text: &str, token: syntax::Token) -> bool {
        let written = &file.hunks[0].lines[line].text;
        file.spans(0, line).iter().any(|(r, t)| &written[r.clone()] == text && *t == token)
    }

    #[test]
    fn typescript_files_carry_syntax_per_line_and_other_files_none() {
        let file = File::from_diff(&cart());
        assert!(has_span(&file, 1, "const", syntax::Token::Keyword));
        assert!(has_span(&file, 4, "\"total\"", syntax::Token::String));
        assert!(File::from_diff(&charge()).spans(0, 1).is_empty(), "no grammar for .rs yet");
        assert!(File::from_diff(&DiffFile { too_large: true, ..cart() }).spans(0, 1).is_empty(), "too large files stay plain");
    }

    #[test]
    fn a_hunk_is_highlighted_the_first_time_one_of_its_lines_is_read() {
        let file = File::from_diff(&cart());
        assert_eq!(file.coloured_hunks(), 0, "parsing a diff highlights nothing");
        assert!(has_span(&file, 4, "\"total\"", syntax::Token::String));
        assert_eq!(file.coloured_hunks(), 1);
    }

    #[test]
    fn a_refresh_keeps_the_colours_of_unchanged_files_and_colours_changed_ones_afresh() {
        let edited = DiffFile { diff: cart().diff.replace("\"total\"", "total + 1"), ..cart() };
        let other = DiffFile { old_path: "src/other.ts".into(), new_path: "src/other.ts".into(), ..cart() };
        let old = Review::new(mr(), &[cart(), other.clone()], vec![], &[]);
        old.files.iter().for_each(|file| assert_ne!(file.spans(0, 1), []));
        let fresh = Review::new(mr(), &[edited.clone(), other], vec![], &[]).with_colours_kept(&old.files);
        assert_eq!(fresh.files[1].coloured_hunks(), 1, "the unchanged file keeps its colours");
        assert_eq!(fresh.files[0].coloured_hunks(), 0, "the changed file is highlighted again when read");
        assert!(!has_span(&fresh.files[0], 4, "\"total\"", syntax::Token::String), "no colour of the old text survives");
        assert_eq!(fresh.files[0].spans(0, 4), File::from_diff(&edited).spans(0, 4));
    }

    #[test]
    fn counts_additions_and_deletions() {
        let file = File::from_diff(&charge());
        assert_eq!((file.additions, file.deletions, file.hunks.len()), (4, 2, 2));
    }

    const REINDENT: &str = "@@ -1 +1 @@\n-  a;\n+    a;\n";
    const EDIT: &str = "@@ -9 +9 @@\n-let a = 1;\n+let a = 2;\n";

    fn at_path(path: &str, diff: String) -> DiffFile {
        DiffFile { diff, old_path: path.into(), new_path: path.into(), ..DiffFile::default() }
    }

    #[test]
    fn a_file_reads_as_its_worst_hunk() {
        let file = File::from_diff(&at_path("a.rs", format!("{REINDENT}{EDIT}")));
        assert_eq!(
            file.hunks.iter().map(|hunk| hunk.label).collect::<Vec<_>>(),
            [Some(ChangeLabel::Whitespace), Some(ChangeLabel::Edited)]
        );
        assert_eq!(file.label, Some(ChangeLabel::Edited));
    }

    #[test]
    fn a_deleted_file_is_labelled_by_its_old_path() {
        let deleted =
            DiffFile { change: FileKind::Deleted, old_path: "a.rs".into(), new_path: "/dev/null".into(), ..at_path("", REINDENT.into()) };
        assert_eq!(File::from_diff(&deleted).label, Some(ChangeLabel::Whitespace));
    }

    #[test]
    fn a_binary_file_has_no_label() {
        assert_eq!(File::from_diff(&at_path("logo.png", String::new())).label, None);
    }

    #[test]
    fn a_too_large_file_has_no_label() {
        let large = DiffFile { too_large: true, ..at_path("a.rs", REINDENT.into()) };
        assert_eq!(File::from_diff(&large).label, None);
    }

    fn long_diff(old_line: &str, new_line: &str) -> String {
        let lines = TOO_LARGE_LINES / 2 + 1;
        format!("@@ -1,{lines} +1,{lines} @@\n{}{}", format!("-{old_line}\n").repeat(lines), format!("+{new_line}\n").repeat(lines))
    }

    #[test]
    fn a_too_large_file_marks_no_changed_words() {
        let file = File::from_diff(&at_path("a.rs", long_diff("let a = 1;", "let a = 2;")));
        assert!(file.too_large);
        assert_eq!(file.hunks[0].pairs, []);
        assert!(file.hunks[0].lines.iter().all(|line| line.words.is_empty()));
    }

    #[test]
    fn a_too_large_file_keeps_its_whitespace_only_pairs_for_w() {
        let file = File::from_diff(&at_path("a.rs", long_diff("  let a = 1;", "    let a = 1;")));
        assert_eq!(file.hunks[0].pairs.len(), TOO_LARGE_LINES / 2 + 1);
        assert!(file.hunks[0].lines.iter().all(|line| line.words.is_empty()));
    }

    #[test]
    fn a_file_with_only_context_lines_has_no_label() {
        assert_eq!(File::from_diff(&at_path("a.rs", "@@ -1 +1 @@\n a\n".into())).label, None);
    }

    #[test]
    fn an_empty_diff_is_binary_unless_it_is_a_mode_change_or_a_rename() {
        let empty = |diff: DiffFile| File::from_diff(&DiffFile { diff: String::new(), ..diff }).binary;
        assert!(empty(charge()));
        assert!(empty(DiffFile { change: FileKind::Added, ..charge() }));
        assert!(!empty(DiffFile { change: FileKind::Mode, ..charge() }));
        assert!(!empty(DiffFile { change: FileKind::Renamed, old_path: "src/pay/old.rs".into(), ..charge() }));
        assert!(!File::from_diff(&charge()).binary);
    }

    #[test]
    fn too_large_from_gitlab_or_from_the_line_count() {
        assert!(File::from_diff(&DiffFile { too_large: true, ..charge() }).too_large);
        let long = format!("@@ -1,0 +1,{n} @@\n{}", "+x\n".repeat(TOO_LARGE_LINES + 1), n = TOO_LARGE_LINES + 1);
        assert!(File::from_diff(&DiffFile { diff: long, ..charge() }).too_large);
        assert!(!File::from_diff(&charge()).too_large);
    }
}

//! References to a file of the diff as people, tools and agents write them: `charge.rs:70`, `` `charge.rs:70-84` ``,
//! `@src/pay/charge.rs#L70-L84`, alone or in a sentence.
use super::file_lines::FileLines;
use super::search::{exact_case, finds};
use crate::review::Review;
use std::borrow::Cow;
use std::iter::successors;

/// Each reads one way to write lines after a path; a new way to write them is one more entry.
const FORMATS: [fn(&str) -> Option<Written<'_>>; 2] = [after_colon, after_hash];

/// What a reference still missing its line ends with, the longest first.
const HALF_TYPED: [&str; 3] = [":", "#L", "#"];

/// What can stand before a path that is not part of it; a path may also start with one, as `@scope/` does.
const OPENING: [char; 11] = ['`', '"', '\'', '“', '‘', '(', '[', '{', '<', '*', '@'];

/// What can stand after the last line number.
const CLOSING: [char; 15] = ['`', '"', '\'', '”', '’', ')', ']', '}', '>', '*', ',', ';', '.', '!', '?'];

/// A path and its lines as written, the path not yet looked for in the diff; no lines while half typed, `charge.rs:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Written<'a> {
    path: &'a str,
    lines: Option<FileLines>,
}

/// The files of the diff a query refers to, at least one, and the lines it gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FileReference {
    pub(super) files: Vec<usize>,
    pub(super) lines: Option<FileLines>,
}

impl FileReference {
    /// A query that is a reference and nothing else may give any part of a path.
    /// One wrapped, or a word of a sentence, has to name its file: `{a:1}` is not line 1 of every path with an `a`.
    pub(super) fn find(review: &Review, query: &str) -> Option<Self> {
        let typed = Written::parse(query).map(|written| Self { files: files_holding(review, written.path), lines: written.lines });
        let whole = Written::parse_closed(query).into_iter();
        let words = query.split_whitespace().filter_map(Written::parse_closed).filter(|written| written.lines.is_some());
        let named = whole.chain(words).map(|written| Self { files: files_named(review, written.path), lines: written.lines });
        typed.into_iter().chain(named).find(|reference| !reference.files.is_empty())
    }
}

impl<'a> Written<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let half_typed = || HALF_TYPED.iter().find_map(|end| text.strip_suffix(end)).map(|path| Self { path, lines: None });
        FORMATS.iter().find_map(|format| format(text)).or_else(half_typed)
    }

    fn parse_closed(text: &'a str) -> Option<Self> {
        Self::parse(text.trim_end_matches(CLOSING))
    }
}

/// `charge.rs:70`, `charge.rs:70-84`, and `charge.rs:70:12` with its column left out.
fn after_colon(text: &str) -> Option<Written<'_>> {
    let split = |text| {
        let (path, lines) = str::rsplit_once(text, ':')?;
        Some(Written { path, lines: Some(range(lines)?) })
    };
    let last = split(text.strip_suffix(':').unwrap_or(text))?;
    Some(split(last.path).unwrap_or(last))
}

/// `charge.rs#L70`, `charge.rs#L70-L84` and `charge.rs#L70-84`.
fn after_hash(text: &str) -> Option<Written<'_>> {
    let (path, lines) = text.rsplit_once("#L")?;
    let (from, to) = ends(lines);
    Some(Written { path, lines: Some(FileLines::between(from, to.strip_prefix('L').unwrap_or(to))?) })
}

fn range(text: &str) -> Option<FileLines> {
    let (from, to) = ends(text);
    FileLines::between(from, to)
}

fn ends(range: &str) -> (&str, &str) {
    range.split_once(['-', '–']).unwrap_or((range, ""))
}

/// The file at exactly `path`, else every file whose path holds it.
fn files_holding(review: &Review, path: &str) -> Vec<usize> {
    exact_or_matching(review, path, finds)
}

/// The files `path` names in full, read with as few of its `OPENING` characters dropped as finds one.
/// Else the file of the diff it ends with, `/Users/nina/widgets/src/pay/charge.rs`.
fn files_named(review: &Review, path: &str) -> Vec<usize> {
    successors(Some(path), |path| path.strip_prefix(OPENING))
        .map(|path| exact_or_matching(review, path, ends_with_name))
        .find(|files| !files.is_empty())
        .unwrap_or_else(|| longest_file_ending(review, path).into_iter().collect())
}

fn exact_or_matching(review: &Review, path: &str, matches: fn(&str, &str) -> bool) -> Vec<usize> {
    match review.files.iter().position(|file| file.new_path == path) {
        Some(exact) => vec![exact],
        None => (0..review.files.len()).filter(|&file| matches(&review.files[file].new_path, path)).collect(),
    }
}

/// A space also starts a name: a sentence is cut at its spaces, so `my notes.md` comes as `notes.md`.
fn ends_with_name(file: &str, name: &str) -> bool {
    ends_after(&cased(file, name), &cased(name, name), &['/', ' '])
}

/// A `path` with spaces is most often a sentence, whose words are read one by one: only a file with spaces needs it whole.
fn longest_file_ending(review: &Review, path: &str) -> Option<usize> {
    let wanted = cased(path, path);
    let ending = |file: &str| (file.contains(' ') || !path.contains(' ')) && ends_after(&wanted, &cased(file, path), &['/']);
    let files = review.files.iter().enumerate().filter(|(_, file)| ending(&file.new_path));
    files.max_by_key(|(_, file)| file.new_path.len()).map(|(index, _)| index)
}

/// `text` is `end`, or ends with it right after one of `boundaries`.
fn ends_after(text: &str, end: &str, boundaries: &[char]) -> bool {
    !end.is_empty() && text.strip_suffix(end).is_some_and(|before| before.is_empty() || before.ends_with(boundaries))
}

/// `text` as smart case compares it when `query` is sought.
fn cased<'a>(text: &'a str, query: &str) -> Cow<'a, str> {
    if exact_case(query) { Cow::Borrowed(text) } else { Cow::Owned(text.to_lowercase()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_support::*;

    /// The paths of `paths` that `query` refers to.
    fn found<'a>(paths: &[&'a str], query: &str) -> Vec<&'a str> {
        let file = |path: &&str| DiffFile { old_path: (*path).into(), new_path: (*path).into(), ..DiffFile::default() };
        let review = Review::new(mr(), &paths.iter().map(file).collect::<Vec<_>>(), vec![], &[]);
        FileReference::find(&review, query).map_or(vec![], |reference| reference.files.iter().map(|&file| paths[file]).collect())
    }

    #[test]
    fn only_plain_digits_after_the_colon_name_lines() {
        for text in ["a.rs", "a.rs:", "a.rs:+7", "a.rs:7-b", "a.rs:-7", "a.rs:7-8-9", "a.rs:99999999999", "a.rs#7", "a.rs#L+7"] {
            assert_eq!(Written::parse(text).and_then(|written| written.lines), None, "{text}");
        }
    }

    #[test]
    fn the_longest_file_a_path_ends_with_wins() {
        let paths = ["charge.rs", "pay/charge.rs", "src/pay/charge.rs", "y/charge.rs"];
        for query in ["/Users/nina/widgets/src/pay/charge.rs:75", "./src/pay/charge.rs:75", "b/src/pay/charge.rs:75"] {
            assert_eq!(found(&paths, query), ["src/pay/charge.rs"], "{query}");
        }
    }

    #[test]
    fn a_path_ends_with_a_file_only_after_a_slash() {
        assert_eq!(found(&["charge.rs"], "src/recharge.rs:75"), [""; 0]);
    }

    #[test]
    fn a_wrapped_path_goes_to_its_file_before_one_it_ends_with() {
        for query in ["@src/lib.rs#L7", "(src/lib.rs:7)", "see `src/lib.rs:7` and lib.rs:7"] {
            assert_eq!(found(&["lib.rs", "src/lib.rs"], query), ["src/lib.rs"], "{query}");
        }
    }

    #[test]
    fn characters_that_wrap_stay_when_a_path_holds_them() {
        let paths = ["id]/page.tsx", "[id]/page.tsx", "scope/a.ts", "@scope/a.ts", "app/[id]/(group)/page.tsx", "c#/a.cs"];
        for (query, path) in [
            ("[id]/page.tsx:3", "[id]/page.tsx"),
            ("([id]/page.tsx:3)", "[id]/page.tsx"),
            ("@scope/a.ts#L3", "@scope/a.ts"),
            ("see `@scope/a.ts:3`", "@scope/a.ts"),
            ("(group)/page.tsx:3", "app/[id]/(group)/page.tsx"),
            ("@app/[id]/(group)/page.tsx#L3", "app/[id]/(group)/page.tsx"),
            ("c#/a.cs#L3", "c#/a.cs"),
        ] {
            assert_eq!(found(&paths, query), [path], "{query}");
        }
    }

    #[test]
    fn a_path_with_spaces_is_found() {
        let paths = ["README.md", "my docs/read me.md"];
        for query in ["read me.md:3", "`my docs/read me.md:3`", "/Users/nina/my docs/read me.md:3", "see my docs/read me.md:3 please"] {
            assert_eq!(found(&paths, query), ["my docs/read me.md"], "{query}");
        }
    }

    #[test]
    fn the_first_word_of_a_sentence_that_names_a_file_wins() {
        let paths = ["mod.rs", "src/pay/charge.rs"];
        assert_eq!(found(&paths, "at 12:30, foo.rs:3 then pay/charge.rs:75:12: or src/mod.rs:7"), ["src/pay/charge.rs"]);
    }

    #[test]
    fn a_file_in_a_sentence_needs_a_line_number() {
        for query in ["see charge.rs please", "see charge.rs:", "see charge.rs#L", "`charge.rs`"] {
            assert_eq!(found(&["src/pay/charge.rs"], query), [""; 0], "{query}");
        }
    }

    #[test]
    fn text_around_a_part_of_a_name_refers_to_no_file() {
        for query in ["{a:1}", "a:1 r:2", "charge:75,"] {
            assert_eq!(found(&["src/pay/charge.rs"], query), [""; 0], "{query}");
        }
    }

    #[test]
    fn a_path_matches_any_case_until_a_capital_is_typed() {
        for query in ["`readme.md:3`", "/home/nina/docs/readme.md:3"] {
            assert_eq!(found(&["docs/README.md"], query), ["docs/README.md"], "{query}");
        }
        assert_eq!(found(&["docs/README.md"], "`Readme.md:3`"), [""; 0]);
    }
}

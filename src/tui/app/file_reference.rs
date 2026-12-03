//! References to a file of the diff as people, tools and agents write them: `charge.rs:70`, `` `charge.rs:70-84` ``,
//! `@src/pay/charge.rs#L70-L84`, alone or in a sentence.
use super::file_lines::FileLines;
use super::search::{SmartCase, same_char};
use crate::review::Review;
use std::iter::successors;

/// Each reads one way to write lines after a path; a new way to write them is one more entry.
const FORMATS: [fn(&str) -> Option<Written<'_>>; 3] = [after_colon_with_column, after_colon, after_hash];

/// What can stand before a path that is not part of it; a path may also start with one, as `@scope/` does.
const OPENING: [char; 11] = ['`', '"', '\'', '“', '‘', '(', '[', '{', '<', '*', '@'];

/// How many `OPENING` characters are dropped at most, more than anyone wraps a path in: each one costs a look at every file.
const MOST_DROPPED: usize = 7;

/// What can stand after the last line number.
const CLOSING: [char; 18] = ['`', '"', '\'', '”', '’', ')', ']', '}', '>', '*', '_', ',', ';', ':', '.', '…', '!', '?'];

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
    /// `path:lines` and its start `path:`, alone, may give any part of a path.
    /// Every other reference has to name its file: `{a:1}` is not line 1 of every path with an `a`.
    /// The words of a sentence are all tried by name before any is cut down to a file it ends with.
    pub(super) fn find(review: &Review, query: &str) -> Option<Self> {
        let to = |files: fn(&Review, &str) -> Vec<usize>| {
            move |written: Written<'_>| {
                Some(Self { files: files(review, written.path), lines: written.lines }).filter(|to| !to.files.is_empty())
            }
        };
        let words = || query.split_whitespace().filter_map(Written::in_text).filter(|written| written.lines.is_some());
        let typed = || Written::alone(query).and_then(to(files_typed));
        let whole = || Written::in_text(query.trim_end()).and_then(to(files_meant));
        typed().or_else(whole).or_else(|| words().find_map(to(files_named))).or_else(|| words().find_map(to(longest_file_ending)))
    }
}

impl<'a> Written<'a> {
    fn alone(text: &'a str) -> Option<Self> {
        after_colon(text).or_else(|| text.strip_suffix(':').map(|path| Self { path, lines: None }))
    }

    fn in_text(text: &'a str) -> Option<Self> {
        let text = unwrapped_end(text);
        let half_typed = || text.strip_suffix("#L").or_else(|| text.strip_suffix('#')).map(|path| Self { path, lines: None });
        FORMATS.iter().find_map(|format| format(text)).or_else(half_typed)
    }
}

/// `text` without what closes it. A `_` goes from the start only when one closes it too: `_app.tsx` is a name.
fn unwrapped_end(text: &str) -> &str {
    let open = text.trim_end_matches(CLOSING);
    let in_italics = text[open.len()..].contains('_');
    open.strip_prefix('_').filter(|_| in_italics).unwrap_or(open)
}

/// `charge.rs:70:12`, its column left out.
fn after_colon_with_column(text: &str) -> Option<Written<'_>> {
    after_colon(after_colon(text)?.path)
}

/// `charge.rs:70` and `charge.rs:70-84`.
fn after_colon(text: &str) -> Option<Written<'_>> {
    let (path, lines) = text.rsplit_once(':')?;
    let (from, to) = ends(lines);
    Some(Written { path, lines: Some(FileLines::between(from, to)?) })
}

/// `charge.rs#L70`, `charge.rs#L70-L84` and `charge.rs#L70-84`.
fn after_hash(text: &str) -> Option<Written<'_>> {
    let (path, lines) = text.rsplit_once("#L")?;
    let (from, to) = ends(lines);
    Some(Written { path, lines: Some(FileLines::between(from, to.strip_prefix('L').unwrap_or(to))?) })
}

fn ends(range: &str) -> (&str, &str) {
    range.split_once(['-', '–']).unwrap_or((range, ""))
}

/// Every file whose path holds `path`, unless `path` means another file: `b/src/a.rs` is `src/a.rs` before `lib/src/a.rs`.
fn files_typed(review: &Review, path: &str) -> Vec<usize> {
    let (held, meant) = (files_holding(review, path), files_meant(review, path));
    if meant.is_empty() || meant.iter().any(|file| held.contains(file)) { held } else { meant }
}

/// The file at exactly `path`, else every file whose path holds it.
fn files_holding(review: &Review, path: &str) -> Vec<usize> {
    let part = SmartCase::new(path);
    exact_or_matching(review, path, |file| part.is_in(file))
}

/// The files `path` names, else the one it ends with.
fn files_meant(review: &Review, path: &str) -> Vec<usize> {
    let named = files_named(review, path);
    if named.is_empty() { longest_file_ending(review, path) } else { named }
}

/// The files `path` names in full, read with as few of its `OPENING` characters dropped as finds one.
fn files_named(review: &Review, path: &str) -> Vec<usize> {
    let unwrapped = successors(Some(path), |path| path.strip_prefix(OPENING)).take(MOST_DROPPED + 1);
    unwrapped.map(|path| files_ending_with(review, path)).find(|files| !files.is_empty()).unwrap_or_default()
}

/// A space also starts a name: a sentence is cut at its spaces, so `my notes.md` comes as `notes.md`.
fn files_ending_with(review: &Review, name: &str) -> Vec<usize> {
    let same = same_char(name);
    exact_or_matching(review, name, |file| ends_after(file, name, same, |c| matches!(c, '/' | ' ')))
}

fn exact_or_matching(review: &Review, path: &str, matches: impl Fn(&str) -> bool) -> Vec<usize> {
    match review.files.iter().position(|file| file.new_path == path) {
        Some(exact) => vec![exact],
        None => (0..review.files.len()).filter(|&file| matches(&review.files[file].new_path)).collect(),
    }
}

/// The longest file `path` ends with, `/Users/nina/widgets/src/pay/charge.rs` or `file=src/pay/charge.rs`; none or one.
/// A `path` with spaces is most often a sentence, whose words are read one by one: only a file with spaces needs it whole.
fn longest_file_ending(review: &Review, path: &str) -> Vec<usize> {
    let (same, in_words) = (same_char(path), path.contains(' '));
    let starts_a_path = |c| matches!(c, '/' | '=' | ':' | ',' | ';' | '|') || OPENING.contains(&c);
    let ending = |file: &str| (!in_words || file.contains(' ')) && ends_after(path, file, same, starts_a_path);
    let files = review.files.iter().enumerate().filter(|(_, file)| ending(&file.new_path));
    files.max_by_key(|(_, file)| file.new_path.len()).map(|(index, _)| index).into_iter().collect()
}

/// `text` is `end`, or ends with it right after a character that is a `boundary`.
/// Read from the end, most files are ruled out in a few characters: each word of a pasted text looks at all of them.
fn ends_after(text: &str, end: &str, same: fn(char, char) -> bool, boundary: impl Fn(char) -> bool) -> bool {
    let mut before = text.chars().rev();
    !end.is_empty() && end.chars().rev().all(|c| before.next().is_some_and(|t| same(t, c))) && before.next().is_none_or(boundary)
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
            assert_eq!(Written::in_text(text).and_then(|written| written.lines), None, "{text}");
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
    fn a_path_does_not_end_with_a_file_in_the_middle_of_a_name() {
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
        let paths = ["src/pay/charge.rs", "db/0012_add.sql", "src/key.rs", "src/identity.rs", "README.md"];
        for query in [
            "{a:1}",
            "a:1 r:2",
            "charge:75,",
            "charge:75:12",
            "charge#L70",
            "12:30:45",
            "key:80:",
            "key:1:2",
            "c#",
            "id#",
            "http://localhost:8080",
            "https://a.b:443/README.md",
        ] {
            assert_eq!(found(&paths, query), [""; 0], "{query}");
        }
    }

    #[test]
    fn a_file_whose_name_ends_as_lines_do_is_reachable() {
        assert_eq!(found(&["notes", "notes:7"], "notes:7:3"), ["notes:7"]);
    }

    #[test]
    fn the_file_a_path_ends_with_wins_over_one_holding_it_inside_a_name() {
        assert_eq!(found(&["lib/src/a.rs", "src/a.rs"], "b/src/a.rs:7"), ["src/a.rs"]);
        assert_eq!(found(&["lib/src/a.rs"], "b/src/a.rs:7"), ["lib/src/a.rs"]);
        assert_eq!(found(&["a.rs", "lib/src/a.rs"], "src/a.rs:7"), ["lib/src/a.rs"]);
    }

    #[test]
    fn text_glued_around_a_reference_is_left_out() {
        for query in [
            "[r](docs/README.md#L3)",
            "file=docs/README.md:3",
            "error:docs/README.md:3",
            "\"file\":\"docs/README.md:3\"",
            "x,docs/README.md:3",
            "a;docs/README.md:3",
            "x|docs/README.md:3",
            "src/a.rs:3,docs/README.md:3",
            "docs/README.md#L3: broken",
            "docs/README.md:3):",
            "docs/README.md:3…",
            "_docs/README.md:3_",
        ] {
            assert_eq!(found(&["README.md", "docs/README.md"], query), ["docs/README.md"], "{query}");
        }
    }

    #[test]
    fn a_wrapped_path_with_spaces_goes_to_its_file_before_one_named_as_its_last_word() {
        for query in ["see `docs/Release notes.md:3`", "see `docs/Release notes.md:3` "] {
            assert_eq!(found(&["notes.md", "docs/Release notes.md"], query), ["docs/Release notes.md"], "{query}");
        }
    }

    #[test]
    fn a_word_naming_a_file_wins_over_an_earlier_one_that_only_ends_with_one() {
        let query = "at node_modules/x/README.md:3:1 at src/pay/charge.rs:7:1";
        assert_eq!(found(&["README.md", "src/pay/charge.rs"], query), ["src/pay/charge.rs"]);
        assert_eq!(found(&["README.md"], query), ["README.md"]);
    }

    #[test]
    fn a_name_starting_with_an_underscore_keeps_it() {
        assert_eq!(found(&["button.scss"], "_button.scss:3"), [""; 0]);
    }

    #[test]
    fn only_so_many_opening_characters_are_dropped() {
        let wrapped = |count: usize| format!("{}pay/charge.rs:7", "(".repeat(count));
        assert_eq!(found(&["src/pay/charge.rs"], &wrapped(MOST_DROPPED)), ["src/pay/charge.rs"]);
        assert_eq!(found(&["src/pay/charge.rs"], &wrapped(MOST_DROPPED + 1)), [""; 0]);
    }

    #[test]
    fn a_path_matches_any_case_until_a_capital_is_typed() {
        for query in ["`readme.md:3`", "/home/nina/docs/readme.md:3"] {
            assert_eq!(found(&["docs/README.md"], query), ["docs/README.md"], "{query}");
        }
        assert_eq!(found(&["docs/README.md"], "`Readme.md:3`"), [""; 0]);
    }
}

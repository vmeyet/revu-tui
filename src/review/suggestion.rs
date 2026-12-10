//! The ```suggestion``` block both forges turn into an "apply" button: written prefilled with the
//! selected lines, read back from a note, and applied to a file.
use super::{LineAt, Review, position};
use crate::diff::{Line, LineKind};
use crate::forge::{Position, SuggestionSpan};
use anyhow::{Result, bail};
use std::borrow::Cow;

const OPENER: &str = "```suggestion";
const CLOSER: &str = "```";

/// The line of the note and the 100 above it: GitLab cuts a longer span, and would replace only a part of the lines.
const MAX_LINES: usize = 101;

/// A note about to be written: a suggestion block holding the lines it replaces, unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Prefilled {
    pub(crate) position: Position,
    pub(crate) body: String,
}

/// A suggestion for the `selected` lines, in reading order, or why no block can replace them.
/// Removed lines are left out: only lines still in the file can be replaced.
pub(crate) fn prefill(review: &Review, selected: &[LineAt], span: SuggestionSpan) -> Result<Prefilled, &'static str> {
    let still_in_file = |&at: &LineAt| review.line(at).filter(|line| line.kind != LineKind::Removed).map(|line| (at, line));
    let (kept, lines): (Vec<LineAt>, Vec<&Line>) = selected.iter().filter_map(still_in_file).unzip();
    let (Some(&first), Some(&last)) = (kept.first(), kept.last()) else {
        return Err("only removed lines here: a suggestion changes lines still in the file");
    };
    let position = position::for_selection(review, first, last).ok_or("a suggestion stays in one file")?;
    check_replaceable(&lines, span)?;
    Ok(Prefilled { position, body: block(&lines, span) })
}

/// Refuses `lines`, all of one file, when no block can replace them, and says why.
fn check_replaceable(lines: &[&Line], span: SuggestionSpan) -> Result<(), &'static str> {
    if !lines.is_sorted_by(|above, below| above.new.map(|n| n + 1) == below.new) {
        return Err("a suggestion cannot skip lines: select inside one hunk");
    }
    if lines.iter().any(|line| line.text.trim_start().starts_with(CLOSER)) {
        return Err("a suggestion cannot hold a line starting with ```");
    }
    if span == SuggestionSpan::InBlock && lines.len() > MAX_LINES {
        return Err("a suggestion replaces 101 lines at most");
    }
    Ok(())
}

fn block(lines: &[&Line], span: SuggestionSpan) -> String {
    let opener = match span {
        SuggestionSpan::InBlock => format!("{OPENER}:-{}+0", lines.len() - 1),
        SuggestionSpan::LinesOfNote => OPENER.to_owned(),
    };
    let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    format!("{opener}\n{}\n{CLOSER}\n", text.join("\n"))
}

/// A suggestion read from a note: how many lines above and below the anchored one it replaces
/// (`suggestion:-A+B`, both 0 when absent), and the text that takes their place, each line with its newline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub(crate) above: u32,
    pub(crate) below: u32,
    pub(crate) text: String,
}

impl Proposal {
    /// The proposal over the lines it replaces in a thread at `position`, or why it cannot be told.
    pub(crate) fn spanning(self, position: Option<&Position>, span: SuggestionSpan) -> Result<Self, &'static str> {
        if span == SuggestionSpan::InBlock {
            return Ok(self);
        }
        let above = position.and_then(Position::new_lines_above);
        let above = above.ok_or("this suggestion starts on a removed line: o opens it on the web")?;
        if above == 0 && (self.above, self.below) != (0, 0) {
            return Err("this suggestion names lines its comment does not cover: o opens it on the web");
        }
        Ok(Self { above, below: 0, ..self })
    }
}

/// The first suggestion block of `body`, if it has one. A lone blank line reads as no text: the forges delete there.
pub(crate) fn parse(body: &str) -> Option<Proposal> {
    let mut lines = body.lines();
    let opener = lines.by_ref().find(|l| opens(l))?;
    let (above, below) = parse_span(opener.trim_start().trim_start_matches(OPENER));
    let text = lines.take_while(|l| !closes(l)).flat_map(|l| [l, "\n"]).collect::<String>();
    Some(Proposal { above, below, text: if text == "\n" { String::new() } else { text } })
}

/// `body` with each line inside a suggestion block through `code` and every other line, fences included, through
/// `text`; each line goes with its line end.
pub(crate) fn rewrite<'a>(body: &'a str, code: impl Fn(&'a str) -> Cow<'a, str>, text: impl Fn(&'a str) -> Cow<'a, str>) -> Cow<'a, str> {
    if !body.contains(OPENER) {
        return text(body);
    }
    let mut rewritten = String::with_capacity(body.len());
    let mut inside = false;
    for line in body.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        let is_code = inside && !closes(content);
        inside = if inside { is_code } else { opens(content) };
        rewritten.push_str(&if is_code { code(line) } else { text(line) });
    }
    Cow::Owned(rewritten)
}

fn opens(line: &str) -> bool {
    line.trim_start().starts_with(OPENER)
}

fn closes(line: &str) -> bool {
    line.trim_start() == CLOSER
}

/// `:-2+1` → (2, 1); anything else reads as the anchored line alone.
fn parse_span(rest: &str) -> (u32, u32) {
    let Some(rest) = rest.strip_prefix(":-") else { return (0, 0) };
    let Some((above, below)) = rest.split_once('+') else { return (0, 0) };
    (above.trim().parse().unwrap_or(0), below.trim().parse().unwrap_or(0))
}

/// `file` with the lines around `line` (1-based) replaced by the proposal, every other line kept byte for byte.
/// The new lines end as the last replaced one does.
/// A file without a final newline stays without one: deleting its last line takes the ending of the line above too.
pub(crate) fn apply_to(file: &str, line: u32, proposal: &Proposal) -> Result<String> {
    let lines: Vec<&str> = file.split_inclusive('\n').collect();
    let Some(first) = line.checked_sub(proposal.above).filter(|&first| first >= 1) else { bail!("the suggestion starts above the file") };
    let last = line + proposal.below;
    if last as usize > lines.len() {
        bail!("the suggestion ends below the file: the lines moved since it was written");
    }
    let (above, below) = (lines[..first as usize - 1].concat(), lines[last as usize..].concat());
    if proposal.text.is_empty() {
        return Ok(without_lines_between(&above, &below, file.ends_with('\n')));
    }
    Ok(format!("{above}{}{below}", with_endings_of(&lines[..last as usize], &proposal.text)))
}

/// `above` then `below`, the lines between them deleted: a file that had no final newline gets none.
fn without_lines_between(above: &str, below: &str, had_final_newline: bool) -> String {
    let above = if below.is_empty() && !had_final_newline { split_ending(above).0 } else { above };
    format!("{above}{below}")
}

/// `text` with its last line ending as the last of `lines` does.
/// When that one has no newline, the lines before it take the nearest newline above.
/// Only the `\n` of `text` is a line ending: `parse` dropped the CR before it, so one still there is code.
fn with_endings_of(lines: &[&str], text: &str) -> String {
    let endings = || lines.iter().rev().map(|line| split_ending(line).1);
    let newline = endings().find(|ending| ending.ends_with('\n')).unwrap_or("\n");
    let last_ending = endings().next().unwrap_or_default();
    let text = text.strip_suffix('\n').unwrap_or(text);
    format!("{}{last_ending}", text.replace('\n', newline))
}

/// `text` cut before its line ending, `\n`, `\r\n` or none; a CR that ends the file is one too, as `sanitize::code` reads it.
fn split_ending(text: &str) -> (&str, &str) {
    let without_newline = text.strip_suffix('\n').unwrap_or(text);
    let content = without_newline.strip_suffix('\r').unwrap_or(without_newline);
    text.split_at(content.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::{FIRST_LINE, review, review_of};

    const IN_BLOCK: SuggestionSpan = SuggestionSpan::InBlock;

    /// Lines `from` to `to` of the first hunk of charge.rs: context 12, removed 13, added 13 and 14, context 15 and 16.
    fn charge_lines(from: usize, to: usize) -> Vec<LineAt> {
        (from..=to).map(|index| LineAt { index, ..FIRST_LINE }).collect()
    }

    fn charge_block(from: usize, to: usize) -> String {
        prefill(&review(), &charge_lines(from, to), IN_BLOCK).unwrap().body
    }

    mod properties {
        use super::super::*;
        use crate::diff::arbitrary;
        use crate::review::tests::{lines_of, review_of};
        use proptest::prelude::*;

        /// The first file on its new side, up to the last line the diff shows; lines outside its hunks are made up.
        fn new_file(review: &Review) -> String {
            let lines: Vec<&Line> = review.files[0].hunks.iter().flat_map(|h| &h.lines).filter(|l| l.new.is_some()).collect();
            let last = lines.iter().filter_map(|l| l.new).max().unwrap_or(0);
            let text_of = |n| lines.iter().find(|l| l.new == Some(n)).map_or("outside", |l| l.text.as_str());
            (1..=last).flat_map(|n| [text_of(n), "\n"]).collect()
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(128))]

            #[test]
            fn a_block_applied_as_prefilled_leaves_the_file_unchanged(generated in arbitrary::diff(), start in any::<prop::sample::Index>(), length in 1usize..12) {
                let review = review_of(&generated.text());
                let lines = lines_of(&review);
                let selected: Vec<_> = lines[start.index(lines.len())..].iter().copied().take(length).collect();
                let file = new_file(&review);
                let crlf_file = file.replace('\n', "\r\n");
                for span in [SuggestionSpan::InBlock, SuggestionSpan::LinesOfNote] {
                    let Ok(Prefilled { position, body }) = prefill(&review, &selected, span) else { continue };
                    let proposal = parse(&body).unwrap().spanning(Some(&position), span).unwrap();
                    let is_lone_blank_line = proposal.text.is_empty();
                    for file in [&file, &crlf_file] {
                        prop_assert!(is_lone_blank_line || &apply_to(file, position.line.new.unwrap(), &proposal).unwrap() == file);
                    }
                }
            }
        }
    }

    #[test]
    fn one_line_replaces_itself() {
        assert_eq!(charge_block(3, 3), "```suggestion:-0+0\n    let attempt = Attempt::first();\n```\n");
    }

    #[test]
    fn a_range_goes_up_from_its_last_line() {
        let block = "```suggestion:-1+0\n    let attempt = Attempt::first();\n    let response = client.charge(amount).await?;\n```\n";
        assert_eq!(charge_block(3, 4), block);
    }

    #[test]
    fn a_block_for_a_forge_that_reads_the_span_on_the_note_names_none() {
        let prefilled = prefill(&review(), &charge_lines(3, 4), SuggestionSpan::LinesOfNote).unwrap();
        assert!(prefilled.body.starts_with("```suggestion\n    let attempt"), "{}", prefilled.body);
        assert_eq!(prefilled.position.new_lines_above(), Some(1));
    }

    #[test]
    fn removed_lines_are_neither_in_the_block_nor_counted() {
        let block = charge_block(0, 2);
        assert!(block.starts_with("```suggestion:-1+0\npub async fn charge") && !block.contains("Client::new()"), "{block}");
    }

    #[test]
    fn a_selection_starting_or_ending_on_a_removed_line_hangs_on_the_lines_still_in_the_file() {
        let edges = |from, to| {
            let position = prefill(&review(), &charge_lines(from, to), IN_BLOCK).unwrap().position;
            (position.start.and_then(|start| start.new), position.line.new)
        };
        assert_eq!(edges(1, 3), (Some(13), Some(14)), "starts on removed line 13");
        assert_eq!(edges(0, 1), (None, Some(12)), "ends on removed line 13");
    }

    #[test]
    fn only_removed_lines_make_no_block() {
        let refused = prefill(&review(), &charge_lines(1, 1), IN_BLOCK);
        assert_eq!(refused, Err("only removed lines here: a suggestion changes lines still in the file"));
    }

    #[test]
    fn two_hunks_with_lines_between_them_make_no_block() {
        let refused = prefill(&review(), &[LineAt { index: 5, ..FIRST_LINE }, LineAt { hunk: 1, ..FIRST_LINE }], IN_BLOCK);
        assert_eq!(refused, Err("a suggestion cannot skip lines: select inside one hunk"));
    }

    #[test]
    fn two_hunks_that_touch_make_one_block() {
        let review = review_of("@@ -1 +1 @@\n a\n@@ -2 +2 @@\n b\n");
        assert_eq!(
            prefill(&review, &[FIRST_LINE, LineAt { hunk: 1, ..FIRST_LINE }], IN_BLOCK).unwrap().body,
            "```suggestion:-1+0\na\nb\n```\n"
        );
    }

    #[test]
    fn two_files_make_no_block() {
        assert_eq!(
            prefill(&review(), &[FIRST_LINE, LineAt { file: 1, index: 1, ..FIRST_LINE }], IN_BLOCK),
            Err("a suggestion stays in one file")
        );
    }

    #[test]
    fn a_span_the_forge_would_cut_makes_no_block() {
        let review = review_of(&format!("@@ -0,0 +1,102 @@\n{}", "+x\n".repeat(102)));
        let selected: Vec<_> = (0..102).map(|index| LineAt { index, ..FIRST_LINE }).collect();
        assert!(prefill(&review, &selected[..101], IN_BLOCK).unwrap().body.starts_with("```suggestion:-100+0\n"));
        assert_eq!(prefill(&review, &selected, IN_BLOCK), Err("a suggestion replaces 101 lines at most"));
        assert!(prefill(&review, &selected, SuggestionSpan::LinesOfNote).is_ok(), "no span to cut");
    }

    #[test]
    fn a_fence_among_the_lines_makes_no_block() {
        let review = review_of("@@ -0,0 +1 @@\n+```rust\n");
        assert_eq!(prefill(&review, &[FIRST_LINE], IN_BLOCK), Err("a suggestion cannot hold a line starting with ```"));
    }

    #[test]
    fn a_block_of_one_blank_line_deletes_as_an_empty_one_does() {
        for body in ["```suggestion\n\n```", "```suggestion\n```"] {
            assert_eq!(apply_to("a\nx\nb\n", 2, &parse(body).unwrap()).unwrap(), "a\nb\n", "{body}");
        }
    }

    #[test]
    fn blank_lines_next_to_another_line_stay() {
        for (body, text) in [("```suggestion\n\n\n```", "\n\n"), ("```suggestion\nx\n\n```", "x\n\n")] {
            assert_eq!(apply_to("a\nx\nb\n", 2, &parse(body).unwrap()).unwrap(), format!("a\n{text}b\n"));
        }
    }

    #[test]
    fn a_note_gives_back_its_suggestion_and_span() {
        let body = "Nit:\n```suggestion:-1+2\nlet b = 21;\nlet c = 3;\n```\nthanks";
        assert_eq!(parse(body), Some(Proposal { above: 1, below: 2, text: "let b = 21;\nlet c = 3;\n".into() }));
        assert_eq!(parse("```suggestion\nx\n```").map(|p| (p.above, p.below)), Some((0, 0)));
        assert_eq!(parse("```suggestion:-0+0\n```").map(|p| p.text), Some(String::new()), "an empty block deletes the line");
        assert_eq!(parse("```rust\nx\n```"), None);
    }

    #[test]
    fn applying_replaces_the_span_and_keeps_the_rest() {
        let file = "a\nb\nc\nd\n";
        let one = Proposal { above: 0, below: 0, text: "B".into() };
        assert_eq!(apply_to(file, 2, &one).unwrap(), "a\nB\nc\nd\n");
        let wide = Proposal { above: 1, below: 1, text: "X".into() };
        assert_eq!(apply_to(file, 2, &wide).unwrap(), "X\nd\n");
        let gone = Proposal { above: 0, below: 0, text: String::new() };
        assert_eq!(apply_to("a\nb", 2, &gone).unwrap(), "a");
        assert!(apply_to(file, 4, &Proposal { above: 0, below: 3, text: "z".into() }).is_err());
        assert!(apply_to(file, 1, &Proposal { above: 1, below: 0, text: "z".into() }).is_err());
    }

    /// `file` once the suggestion block holding `lines`, over line `line` and the `above` ones, is applied.
    fn applied(file: &str, line: u32, above: u32, lines: &str) -> String {
        apply_to(file, line, &parse(&format!("```suggestion:-{above}+0\n{lines}```")).unwrap()).unwrap()
    }

    #[test]
    fn applying_keeps_the_crlf_of_every_line() {
        assert_eq!(applied("a\r\nold\r\nb\r\n", 2, 0, "new\n"), "a\r\nnew\r\nb\r\n");
        assert_eq!(applied("a\r\nold\r\nb\r\n", 2, 0, "x\n\ny\n"), "a\r\nx\r\n\r\ny\r\nb\r\n");
    }

    #[test]
    fn in_a_file_of_mixed_endings_the_new_lines_end_as_the_last_replaced_one() {
        assert_eq!(applied("a\r\nb\nc\r\nd\n", 3, 1, "x\ny\n"), "a\r\nx\r\ny\r\nd\n");
        assert_eq!(applied("a\nb\r\nc\nd\r\n", 3, 1, "x\ny\n"), "a\nx\ny\nd\r\n");
    }

    #[test]
    fn a_file_without_a_final_newline_stays_without_one() {
        assert_eq!(applied("a\r\nb\r\nc", 2, 0, "x\n"), "a\r\nx\r\nc", "above its last line");
        assert_eq!(applied("a\r\nb", 2, 0, "x\ny\n"), "a\r\nx\r\ny", "on its last line");
        assert_eq!(applied("a\r\nb", 2, 1, "x\ny\n"), "x\r\ny", "on every line");
        assert_eq!(applied("a", 1, 0, "x\ny\n"), "x\ny", "on its only line");
    }

    #[test]
    fn a_cr_that_ends_the_file_stays() {
        assert_eq!(applied("a\r\nb\r", 2, 0, "x\ny\n"), "a\r\nx\r\ny\r");
    }

    #[test]
    fn deleting_lines_leaves_the_others_as_they_were() {
        assert_eq!(applied("a\r\nb\nc\r\n", 2, 0, ""), "a\r\nc\r\n", "in the middle");
        assert_eq!(applied("a\r\nb\r\n", 2, 0, ""), "a\r\n", "the last line");
        assert_eq!(applied("a\r\nb", 2, 0, ""), "a", "the last line, without a final newline");
    }

    #[test]
    fn deleting_every_line_leaves_an_empty_file() {
        for (file, line) in [("a\n", 1), ("a\r\n", 1), ("a", 1), ("a\nb\n", 2), ("a\r\nb", 2)] {
            assert_eq!(applied(file, line, line - 1, ""), "", "{file:?}");
        }
    }

    #[test]
    fn a_note_written_with_crlf_takes_the_endings_of_the_file() {
        let proposal = parse("Nit:\r\n```suggestion\r\nx\r\ny\r\n```\r\n").unwrap();
        assert_eq!(apply_to("a\nb\n", 2, &proposal).unwrap(), "a\nx\ny\n");
        assert_eq!(apply_to("a\r\nb\r\n", 2, &proposal).unwrap(), "a\r\nx\r\ny\r\n");
        assert_eq!(parse("```suggestion\r\n\r\n```\r\n").unwrap().text, "", "a lone blank line deletes");
    }

    #[test]
    fn a_cr_the_reader_saw_as_a_marker_stays_in_the_code() {
        let shown = parse(&format!("```suggestion\n{}```", crate::sanitize::code("x\r\r\n"))).unwrap();
        assert_eq!(shown.text, "x⟨U+000D⟩\n");
        let proposal = Proposal { text: crate::sanitize::unmarked(&shown.text), ..shown };
        assert_eq!(apply_to("x\r\r\nb\r\n", 1, &proposal).unwrap(), "x\r\r\nb\r\n");
    }
}

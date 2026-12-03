//! The ```suggestion``` block both forges turn into an "apply" button: written prefilled with the
//! selected lines, read back from a note, and applied to a file.
use super::{Review, position};
use crate::diff::{Line, LineKind};
use crate::forge::{Position, SuggestionSpan};
use anyhow::{Result, bail};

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

/// A suggestion for the `selected` lines, each `(file, hunk, line)` in reading order, or why no block can replace them.
/// Removed lines are left out: only lines still in the file can be replaced.
pub(crate) fn prefill(review: &Review, selected: &[(usize, usize, usize)], span: SuggestionSpan) -> Result<Prefilled, &'static str> {
    let line_at = |&(file, hunk, line): &(usize, usize, usize)| &review.files[file].hunks[hunk].lines[line];
    let kept: Vec<(usize, usize, usize)> = selected.iter().copied().filter(|at| line_at(at).kind != LineKind::Removed).collect();
    let (Some(&first), Some(&last)) = (kept.first(), kept.last()) else {
        return Err("only removed lines here: a suggestion changes lines still in the file");
    };
    let position = position::for_selection(review, first, last).ok_or("a suggestion stays in one file")?;
    let lines: Vec<&Line> = kept.iter().map(line_at).collect();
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
/// (`suggestion:-A+B`, both 0 when absent), and the text that takes their place,
/// each line with its newline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Proposal {
    pub(crate) above: u32,
    pub(crate) below: u32,
    pub(crate) text: String,
}

impl Proposal {
    /// The proposal over the lines it replaces in a thread at `position`, or why it cannot be told.
    pub(crate) fn spanning(self, position: Option<&Position>, span: SuggestionSpan) -> Result<Self, &'static str> {
        match span {
            SuggestionSpan::InBlock => Ok(self),
            SuggestionSpan::LinesOfNote => {
                let above = position.and_then(Position::new_lines_above);
                let above = above.ok_or("this suggestion starts on a removed line: o opens it on the web")?;
                if above == 0 && (self.above, self.below) != (0, 0) {
                    return Err("this suggestion names lines its comment does not cover: o opens it on the web");
                }
                Ok(Self { above, below: 0, ..self })
            }
        }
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
pub(crate) fn rewrite(body: &str, code: impl Fn(&str) -> String, text: impl Fn(&str) -> String) -> String {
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
    rewritten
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

/// `file` with the lines around `line` (1-based) replaced by the proposal, its final newline kept.
pub(crate) fn apply_to(file: &str, line: u32, proposal: &Proposal) -> Result<String> {
    let lines: Vec<&str> = file.lines().collect();
    let Some(first) = line.checked_sub(proposal.above).filter(|&first| first >= 1) else { bail!("the suggestion starts above the file") };
    let last = line + proposal.below;
    if last as usize > lines.len() {
        bail!("the suggestion ends below the file: the lines moved since it was written");
    }
    let (first, last) = (first as usize - 1, last as usize);
    let mut out: Vec<&str> = lines[..first].to_vec();
    out.extend(proposal.text.lines());
    out.extend(&lines[last..]);
    let ending = if file.ends_with('\n') { "\n" } else { "" };
    Ok(format!("{}{ending}", out.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::{review, review_of};

    const IN_BLOCK: SuggestionSpan = SuggestionSpan::InBlock;

    /// Lines `from` to `to` of the first hunk of charge.rs: context 12, removed 13, added 13 and 14, context 15 and 16.
    fn charge_lines(from: usize, to: usize) -> Vec<(usize, usize, usize)> {
        (from..=to).map(|line| (0, 0, line)).collect()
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
                let selected: Vec<_> = lines[start.index(lines.len())..].iter().take(length).map(|&(h, l)| (0, h, l)).collect();
                let file = new_file(&review);
                for span in [SuggestionSpan::InBlock, SuggestionSpan::LinesOfNote] {
                    let Ok(Prefilled { position, body }) = prefill(&review, &selected, span) else { continue };
                    let proposal = parse(&body).unwrap().spanning(Some(&position), span).unwrap();
                    let is_lone_blank_line = proposal.text.is_empty();
                    prop_assert!(is_lone_blank_line || apply_to(&file, position.line.new.unwrap(), &proposal).unwrap() == file);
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
        let refused = prefill(&review(), &[(0, 0, 5), (0, 1, 0)], IN_BLOCK);
        assert_eq!(refused, Err("a suggestion cannot skip lines: select inside one hunk"));
    }

    #[test]
    fn two_hunks_that_touch_make_one_block() {
        let review = review_of("@@ -1 +1 @@\n a\n@@ -2 +2 @@\n b\n");
        assert_eq!(prefill(&review, &[(0, 0, 0), (0, 1, 0)], IN_BLOCK).unwrap().body, "```suggestion:-1+0\na\nb\n```\n");
    }

    #[test]
    fn two_files_make_no_block() {
        assert_eq!(prefill(&review(), &[(0, 0, 0), (1, 0, 1)], IN_BLOCK), Err("a suggestion stays in one file"));
    }

    #[test]
    fn a_span_the_forge_would_cut_makes_no_block() {
        let review = review_of(&format!("@@ -0,0 +1,102 @@\n{}", "+x\n".repeat(102)));
        let selected: Vec<_> = (0..102).map(|line| (0, 0, line)).collect();
        assert!(prefill(&review, &selected[..101], IN_BLOCK).unwrap().body.starts_with("```suggestion:-100+0\n"));
        assert_eq!(prefill(&review, &selected, IN_BLOCK), Err("a suggestion replaces 101 lines at most"));
        assert!(prefill(&review, &selected, SuggestionSpan::LinesOfNote).is_ok(), "no span to cut");
    }

    #[test]
    fn a_fence_among_the_lines_makes_no_block() {
        let review = review_of("@@ -0,0 +1 @@\n+```rust\n");
        assert_eq!(prefill(&review, &[(0, 0, 0)], IN_BLOCK), Err("a suggestion cannot hold a line starting with ```"));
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
}

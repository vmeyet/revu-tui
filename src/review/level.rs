//! How much a comment asks of the MR's author. The forge holds a comment as plain text, so its level is the words it
//! starts with, `**Must fix:** …`, written and read back here alone: one typed by hand counts as much as revu's own.
use serde::Deserialize;

/// The most serious first, which is how levels sort.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Level {
    MustFix,
    ShouldFix,
    Nit,
}

impl Level {
    const ALL: [Self; 3] = [Self::MustFix, Self::ShouldFix, Self::Nit];

    /// As revu shows it beside a comment.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::MustFix => "must fix",
            Self::ShouldFix => "should fix",
            Self::Nit => "nit",
        }
    }

    /// The comment `body` starting with this level, in place of any it already starts with.
    pub(crate) fn prefixed_to(self, body: &str) -> String {
        let text = Levelled::parse(body).text;
        let gap = if BLOCK_STARTS.iter().any(|start| text.starts_with(start)) { "\n\n" } else { " " };
        let prefix = match self {
            Self::MustFix => "**Must fix:**",
            Self::ShouldFix => "**Should fix:**",
            Self::Nit => "**Nit:**",
        };
        format!("{prefix}{gap}{text}")
    }

    /// The text of `body` after this level, when it starts with it.
    fn text_after(self, body: &str) -> Option<&str> {
        let after = |(before, end)| without_prefix(body, &format!("{before}{}{end}", self.name()));
        let text = TYPED_AROUND.into_iter().find_map(after)?.trim_start();
        (!text.is_empty()).then_some(text)
    }
}

/// What a comment may have around the name of its level.
const TYPED_AROUND: [(&str, &str); 3] = [("**", ":**"), ("**", "**:"), ("", ":")];
/// What Markdown reads as a block only at the start of a line: a fence, a list, a quote, a heading, a table.
const BLOCK_STARTS: [&str; 7] = ["```", "~~~", "- ", "* ", "> ", "#", "|"];

/// A comment's text apart from the level it starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Levelled<'a> {
    pub(crate) level: Option<Level>,
    pub(crate) text: &'a str,
}

impl<'a> Levelled<'a> {
    /// The comment `body`, its level read in any case, bold or not. Without one, or with nothing after it, the text is
    /// all of `body`.
    pub(crate) fn parse(body: &'a str) -> Self {
        let start = body.trim_start();
        let read = |level: Level| level.text_after(start).map(|text| Self { level: Some(level), text });
        Level::ALL.into_iter().find_map(read).unwrap_or(Self { level: None, text: body })
    }
}

/// `text` after `prefix`, whatever the case of either.
fn without_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (start, rest) = text.split_at_checked(prefix.len())?;
    start.eq_ignore_ascii_case(prefix).then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(body: &str) -> (Option<Level>, &str) {
        let Levelled { level, text } = Levelled::parse(body);
        (level, text)
    }

    #[test]
    fn a_level_prefixed_to_a_comment_reads_back_with_its_text() {
        for level in Level::ALL {
            assert_eq!(parsed(&level.prefixed_to("The error is dropped.")), (Some(level), "The error is dropped."));
        }
        assert_eq!(Level::MustFix.prefixed_to("The error is dropped."), "**Must fix:** The error is dropped.");
    }

    #[test]
    fn a_level_typed_by_hand_counts_bold_or_not_in_any_case() {
        assert_eq!(parsed("nit: a typo"), (Some(Level::Nit), "a typo"));
        assert_eq!(parsed("**Nit**: a typo"), (Some(Level::Nit), "a typo"));
        assert_eq!(parsed("Should fix: retry it"), (Some(Level::ShouldFix), "retry it"));
        assert_eq!(parsed("**must fix:** it leaks"), (Some(Level::MustFix), "it leaks"));
    }

    #[test]
    fn a_comment_that_starts_with_no_level_keeps_its_text() {
        for body in ["", "nit", "nitpick: a typo", "You must fix: this", "**Nit** a typo", "Nit: ", "é"] {
            assert_eq!(parsed(body), (None, body));
        }
    }

    #[test]
    fn a_level_replaces_the_one_a_comment_already_starts_with() {
        assert_eq!(Level::Nit.prefixed_to("**Must fix:** a typo"), "**Nit:** a typo");
    }

    #[test]
    fn a_comment_that_starts_with_a_block_keeps_it_at_the_start_of_a_line() {
        for body in ["```suggestion:-0+0\nlet paid = 1;\n```", "- one\n- two"] {
            let written = Level::Nit.prefixed_to(body);
            assert_eq!(written, format!("**Nit:**\n\n{body}"));
            assert_eq!(parsed(&written), (Some(Level::Nit), body));
        }
    }
}

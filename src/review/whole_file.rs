//! One file read whole at a commit, for the unchanged lines shown around its hunks.
use crate::syntax::{self, Spans, Token};
use std::ops::Range;

/// The lines of a file and the syntax colours made from that very text, so new text never shows old colours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WholeFile {
    lines: Vec<String>,
    /// One entry per line; none when the file is not coloured.
    spans: Vec<Spans>,
}

impl WholeFile {
    pub(crate) fn plain(text: &str) -> Self {
        Self { lines: text.lines().map(str::to_owned).collect(), spans: vec![] }
    }

    /// `text` in the colours of the language `path` names, highlighted as one text so a string or comment spanning
    /// lines keeps its colour. It takes over 100 ms on 10,000 lines: for a blocking thread, never the loop.
    pub(crate) fn coloured(path: &str, text: &str) -> Self {
        let spans = syntax::language_for(path, &syntax::LANGUAGES).map(|language| syntax::highlight(language, text));
        Self { spans: spans.unwrap_or_default(), ..Self::plain(text) }
    }

    pub(super) fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// The text of line `number`, counted from 1.
    pub(crate) fn line(&self, number: u32) -> Option<&str> {
        self.lines.get(index_of(number)?).map(String::as_str)
    }

    /// The syntax colours of line `number`, counted from 1; empty when the file is not coloured.
    pub(crate) fn spans(&self, number: u32) -> &[(Range<usize>, Token)] {
        index_of(number).and_then(|index| self.spans.get(index)).map_or(&[], Vec::as_slice)
    }
}

fn index_of(number: u32) -> Option<usize> {
    (number as usize).checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMENTED: &str = "/* Prices\n   in cents\n*/\nconst unit = 100;\n";

    #[test]
    fn a_comment_over_several_lines_is_coloured_on_each_of_them() {
        let file = WholeFile::coloured("src/price.ts", COMMENTED);
        assert_eq!(file.line(2), Some("   in cents"));
        assert_eq!(file.spans(2), [(0..11, Token::Comment)]);
        assert!(file.spans(4).contains(&(0..5, Token::Keyword)), "{:?}", file.spans(4));
    }

    #[test]
    fn windows_line_endings_leave_the_colours_on_their_lines() {
        let file = WholeFile::coloured("src/price.ts", &COMMENTED.replace('\n', "\r\n"));
        assert_eq!(file.line(4), Some("const unit = 100;"));
        assert!(file.spans(4).contains(&(0..5, Token::Keyword)), "{:?}", file.spans(4));
    }

    #[test]
    fn an_unknown_language_stays_plain() {
        let file = WholeFile::coloured("src/price.xyz", COMMENTED);
        assert_eq!((file.line(4), file.spans(4)), (Some("const unit = 100;"), &[][..]));
    }

    #[test]
    fn a_line_outside_the_file_has_no_text_and_no_colour() {
        let file = WholeFile::coloured("src/price.ts", COMMENTED);
        for number in [0, 9] {
            assert_eq!((file.line(number), file.spans(number)), (None, &[][..]), "{number}");
        }
    }
}

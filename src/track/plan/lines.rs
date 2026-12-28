//! A plan file cut in sections, list items and paragraphs. Code blocks are kept whole and never read.
use super::step::is_fact;

/// A comment opened after words is looked for its end in this many lines: anyone may write as many openings as they like.
const MOST_COMMENT_LINES: usize = 50;

#[derive(Clone, Copy, Debug)]
pub(super) struct Line<'a> {
    /// From 1.
    pub(super) number: usize,
    pub(super) text: &'a str,
    pub(super) is_code: bool,
}

impl<'a> Line<'a> {
    /// The text of a heading of this `level`: `## ` for a section.
    pub(super) fn heading(&self, level: &str) -> Option<&'a str> {
        self.text.strip_prefix(level).filter(|_| !self.is_code).map(str::trim)
    }

    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// The lines of `text` a reader of the page sees: comments are left out.
pub(super) fn numbered(text: &str) -> Vec<Line<'_>> {
    let mut open: Option<&str> = None;
    let mut is_comment = false;
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines.iter().copied().enumerate().filter_map(|(at, text)| {
        is_comment |= open.is_none() && text.trim_start().starts_with("<!--");
        if is_comment {
            is_comment = !text.contains("-->");
            return None;
        }
        is_comment = open.is_none() && leaves_comment_open(text, &lines[at + 1..]);
        let fence = fence(text);
        let is_code = open.is_some() || fence.is_some();
        open = match open {
            Some(opened) => (!fence.is_some_and(|fence| fence.starts_with(opened) && text.trim() == fence)).then_some(opened),
            None => fence,
        };
        Some(Line { number: at + 1, text, is_code })
    });
    cut.collect()
}

/// Whether a comment starts after the words of `text` and ends in the lines `under` it, before their paragraph does: a page
/// shows any other `<!--` as it is written.
fn leaves_comment_open(text: &str, under: &[&str]) -> bool {
    let is_code = |before: &str| before.matches('`').count() % 2 == 1;
    let starts = text.rfind("<!--").is_some_and(|at| !text[at..].contains("-->") && !is_code(&text[..at]));
    let goes_on = |line: &&&str| {
        !line.trim().is_empty() && !line.starts_with('#') && without_bullet(line.trim_start()).is_none() && fence(line).is_none()
    };
    starts && under.iter().take(MOST_COMMENT_LINES).take_while(goes_on).any(|line| line.contains("-->"))
}

/// The backticks or tildes that open or close a code block, after the bullet when an item starts with it.
fn fence(text: &str) -> Option<&str> {
    let text = text.trim_start();
    let text = without_bullet(text).unwrap_or(text).trim_start();
    let mark = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let after = text.trim_start_matches(mark);
    let run = &text[..text.len() - after.len()];
    let is_inline = mark == '`' && after.contains('`');
    (run.len() >= 3 && !is_inline).then_some(run)
}

/// The lines under each `# ` or `## ` heading, the heading first.
pub(super) fn sections<'l, 'a>(lines: &'l [Line<'a>]) -> impl Iterator<Item = &'l [Line<'a>]> {
    lines.chunk_by(|_, next| next.heading("# ").or_else(|| next.heading("## ")).is_none())
}

/// A list item at the start of a line, with everything indented under it.
pub(super) struct Item<'a> {
    pub(super) line: usize,
    /// `2` for `2. …`.
    pub(super) number: Option<usize>,
    /// Its bullet left out of the first one.
    lines: Vec<Line<'a>>,
}

/// The items of a section. Text between two lists belongs to none.
pub(super) fn items<'a>(section: &[Line<'a>]) -> Vec<Item<'a>> {
    let mut items: Vec<Item<'a>> = vec![];
    let (mut is_open, mut after_blank) = (false, false);
    for line in section {
        if let Some(text) = without_bullet(line.text.strip_prefix(' ').unwrap_or(line.text)).filter(|_| !line.is_code) {
            items.push(Item { line: line.number, number: number_of(line.text), lines: vec![Line { text, ..*line }] });
            is_open = true;
        } else if let Some(item) = items.last_mut().filter(|_| is_open) {
            let is_indented = line.text.starts_with([' ', '\t']);
            is_open = line.is_blank() || is_indented || (!after_blank && !line.text.starts_with('#'));
            item.lines.extend(is_open.then_some(*line));
        }
        after_blank = line.is_blank();
    }
    items
}

/// The one a line of a numbered list starts with.
fn number_of(text: &str) -> Option<usize> {
    let text = text.trim_start();
    text[..text.find(|c: char| !c.is_ascii_digit())?].parse().ok()
}

pub(super) fn without_bullet(text: &str) -> Option<&str> {
    let after_number = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let is_numbered = after_number.len() < text.len();
    let rest = if is_numbered {
        after_number.strip_prefix(". ").or_else(|| after_number.strip_prefix(") "))
    } else {
        ["- ", "* ", "+ "].iter().find_map(|bullet| text.strip_prefix(bullet))
    };
    rest.map(str::trim_start)
}

/// A paragraph, a nested bullet, a table row, a line of code, or a line that opens on a fact, its wrapped lines joined.
pub(super) struct Block {
    pub(super) text: String,
    /// The spaces before its first line.
    pub(super) indent: usize,
    pub(super) is_code: bool,
}

impl<'a> Item<'a> {
    pub(super) fn blocks(&self) -> Vec<Block> {
        blocks(&self.lines)
    }

    pub(super) fn first_line(&self) -> &'a str {
        self.lines.first().map_or("", |line| line.text)
    }
}

pub(super) fn blocks(lines: &[Line<'_>]) -> Vec<Block> {
    let mut blocks: Vec<Block> = vec![];
    let mut is_open = false;
    for line in lines {
        let text = line.text.trim();
        let indent = line.text.len() - line.text.trim_start().len();
        let starts = !is_open || line.is_code || text.starts_with('|') || without_bullet(text).is_some() || is_fact(text);
        match blocks.last_mut() {
            _ if line.is_blank() && !line.is_code => {}
            Some(block) if !starts => {
                block.text.push(' ');
                block.text.push_str(text);
            }
            _ if line.is_code => blocks.push(Block { text: line.text.trim_end().to_owned(), indent, is_code: true }),
            _ => blocks.push(Block { text: text.to_owned(), indent, is_code: false }),
        }
        is_open = !line.is_blank() && !line.is_code;
    }
    blocks
}

//! One step of a plan: its box, its name and its text.
use super::lines::Item;
use crate::track::title::conventional;

const MOST_ID_CHARS: usize = 8;

/// A step as its item writes it.
pub(super) struct WrittenStep {
    pub(super) line: usize,
    pub(super) is_ticked: bool,
    /// `C`; none when the plan does not letter it.
    pub(super) id: Option<String>,
    pub(super) name: String,
    /// What follows its name.
    pub(super) text: String,
}

/// What a line that starts with a bullet is.
pub(super) enum ItemKind {
    Step(WrittenStep),
    /// A box revu cannot use, and why.
    LeftOut(&'static str),
    NoBox,
}

impl WrittenStep {
    /// `- [x] **C. Title.** body`, or `- [ ] Title. body`.
    pub(super) fn read(item: &Item<'_>) -> ItemKind {
        let Some((mark, _)) = item.first_line().strip_prefix('[').and_then(|text| text.split_once("] ")) else { return ItemKind::NoBox };
        let is_ticked = match mark {
            " " => false,
            "x" | "X" => true,
            _ if mark.chars().count() == 1 => return ItemKind::LeftOut("its box is neither [ ] nor [x]"),
            _ => return ItemKind::NoBox,
        };
        let mut blocks = item.blocks().into_iter();
        let first = blocks.next().unwrap_or_default();
        let first = first.split_once("] ").map_or("", |(_, text)| text).trim();
        let bold = first.strip_prefix("**").and_then(|text| text.split_once("**"));
        let (id, bold, rest) = bold.map_or((None, "", first), |(bold, rest)| {
            let (id, title) = if is_id(bold) { (Some(bold), "") } else { lettered(bold) };
            (id, title, rest)
        });
        let (id, text) = if id.is_none() && bold.is_empty() { lettered(rest) } else { (id, rest.trim_start_matches([':', ' '])) };
        let (title, rest) = if bold.is_empty() { first_sentence(text) } else { (bold, text) };
        if title.trim().is_empty() {
            return ItemKind::LeftOut("its box names no step");
        }
        let head = Self {
            line: item.line,
            is_ticked,
            id: id.map(str::to_owned),
            name: conventional(title.replace('`', "").trim().trim_end_matches(['.', ':'])).text.to_owned(),
            text: std::iter::once(rest.trim_start_matches([',', '.', ':', ' ']).to_owned())
                .chain(blocks)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        };
        ItemKind::Step(head)
    }
}

/// `A`, `B2`, `A6c-2`, `12`: one or two capitals, or a digit among letters. A word or a name is never a step.
fn is_id(word: &str) -> bool {
    let is_short = !word.is_empty() && word.len() <= MOST_ID_CHARS && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let is_capitals = word.len() <= 2 && word.chars().all(|c| c.is_ascii_uppercase());
    let has_digit = word.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit()) && word.contains(|c: char| c.is_ascii_digit());
    let has_word = word.as_bytes().windows(2).any(|pair| pair.iter().all(u8::is_ascii_lowercase));
    is_short && !has_word && (is_capitals || has_digit)
}

/// `C. Title` or `C: Title` as its id and its title.
fn lettered(text: &str) -> (Option<&str>, &str) {
    match text.split_once(['.', ':']) {
        Some((id, title)) if is_id(id) && (title.is_empty() || title.starts_with(' ')) => (Some(id), title.trim()),
        _ => (None, text),
    }
}

fn first_sentence(text: &str) -> (&str, &str) {
    text.split_once(". ").unwrap_or((text, ""))
}

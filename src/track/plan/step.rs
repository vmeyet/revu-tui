//! One step of a plan: its box, its name, and the sentences revu understands. The rest is its text.
use super::lines::{Block, Item, without_bullet};
use crate::mrref::{MrLink, is_url};
use crate::track::title::conventional;
use std::borrow::Cow;
use std::collections::HashSet;

/// `Done when: …`, whatever Markdown marks stand around it.
const DONE_WHEN: &[&str] = &["Done when"];
const NEEDS: &[&str] = &["Needs", "Depends on"];
const BLOCKED: &[&str] = &["Blocked by"];
const MOST_ID_CHARS: usize = 8;
/// A step that writes more unknown needs than this is not telling them to a reader.
const MOST_UNKNOWN_NEEDS: usize = 5;

/// The box of a step and its name, before the steps it needs are looked up.
pub(super) struct UnresolvedStep {
    pub(super) line: usize,
    pub(super) is_ticked: bool,
    /// `C`; none when the plan does not letter it.
    pub(super) id: Option<String>,
    pub(super) name: String,
    blocks: Vec<Block>,
}

/// What a line that starts with a bullet is.
pub(super) enum ItemKind {
    Step(UnresolvedStep),
    /// A box revu cannot use, and why.
    LeftOut(&'static str),
    NoBox,
}

/// An MR a step writes: `!42`, or a link to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WrittenMr {
    Reference(String),
    Link(MrLink),
}

/// What the sentences of a step say.
#[derive(Debug, Default)]
pub(super) struct StepDetails {
    pub(super) text: String,
    pub(super) done_when: Option<String>,
    pub(super) needs: Vec<String>,
    /// Needs that read as steps of the plan and are not.
    pub(super) unknown_needs: Vec<String>,
    /// A sentence says needs in words revu does not understand.
    pub(super) has_unread_needs: bool,
    pub(super) blocked_by: Option<String>,
    pub(super) mrs: Vec<WrittenMr>,
    /// The MRs written on a box inside the step, or under it.
    pub(super) slice_mrs: Vec<WrittenMr>,
}

impl UnresolvedStep {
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
        let first = blocks.next().map_or_else(String::new, |block| block.text);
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
            blocks: std::iter::once(Block { text: rest.trim_start_matches([',', '.', ':', ' ']).to_owned(), indent: 0, is_code: false })
                .chain(blocks)
                .collect(),
        };
        ItemKind::Step(head)
    }

    /// `ids` are the steps of the plan. A box inside the step is one of its slices: what that slice needs is its own.
    pub(super) fn details(&self, ids: &HashSet<&str>) -> StepDetails {
        let mut details = StepDetails::default();
        let mut kept: Vec<String> = vec![];
        let mut lists_needs = false;
        let mut slice_indent: Option<usize> = None;
        details.mrs.extend(mrs_in(&self.name));
        for block in &self.blocks {
            let text = without_bullet(&block.text).unwrap_or(&block.text);
            let bullet = &block.text[..block.text.len() - text.len()];
            let is_slice = !bullet.is_empty() && text.starts_with('[') && text[1..].chars().nth(1) == Some(']');
            slice_indent = if is_slice { Some(block.indent) } else { slice_indent.filter(|&slice| block.indent > slice) };
            if is_slice {
                let own = sentences(text).into_iter().filter(|sentence| blocker_in(sentence).is_none());
                details.slice_mrs.extend(own.flat_map(mrs_in));
            }
            if block.is_code || is_slice {
                kept.push(block.text.clone());
                continue;
            }
            let is_listed_need = lists_needs && !bullet.is_empty();
            let listed = is_listed_need.then(|| format!("{} {}", NEEDS[0], with_steps_unmarked(text, ids)));
            if listed.as_ref().is_some_and(|need| details.take_fact(need, ids)) {
                continue;
            }
            if is_heading_of_needs(text) {
                lists_needs = true;
                continue;
            }
            let (mut prose, mut prose_mrs) = (vec![], vec![]);
            for sentence in sentences(text) {
                let is_need = is_listed_need || text_after(sentence, NEEDS).is_some();
                let read = if is_need { with_steps_unmarked(sentence, ids) } else { sentence.into() };
                if !details.take_fact(&read, ids) {
                    prose.push(sentence);
                    let mrs = if is_need && marks_steps(sentence, ids) { vec![] } else { mrs_in(sentence) };
                    prose_mrs.extend(mrs);
                }
            }
            let mrs = if slice_indent.is_some() { &mut details.slice_mrs } else { &mut details.mrs };
            mrs.extend(prose_mrs);
            if !prose.is_empty() {
                kept.push(format!("{bullet}{}", prose.join(" ")));
            }
        }
        details.has_unread_needs |= lists_needs && details.needs.is_empty();
        details.text = kept.join("\n");
        details
    }
}

impl StepDetails {
    /// Keeps what `sentence` says and answers whether revu understood it whole; else it stays in the text too.
    fn take_fact(&mut self, sentence: &str, ids: &HashSet<&str>) -> bool {
        if let Some(what) = text_after(sentence, DONE_WHEN).filter(|what| !what.is_empty() && self.done_when.is_none()) {
            self.done_when = Some(what.to_owned());
            return true;
        }
        let blocker = blocker_in(sentence);
        let Some(what) = blocker.or_else(|| text_after(sentence, NEEDS)) else { return false };
        let leading = LeadingIds::read(what);
        let mut seen = HashSet::new();
        for id in leading.ids.iter().filter(|id| seen.insert(id.as_str())) {
            let is_known = ids.contains(id.as_str());
            let said = if is_known { &mut self.needs } else { &mut self.unknown_needs };
            if (is_known || (leading.is_whole && said.len() < MOST_UNKNOWN_NEEDS)) && !said.contains(id) {
                said.push(id.clone());
            }
        }
        if blocker.is_none() && !leading.is_whole {
            let mut others = what.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| ids.contains(word));
            self.has_unread_needs |= others.any(|word| !seen.contains(word));
        }
        let is_understood = leading.is_whole || matches!(what, "nothing" | "none");
        if blocker.is_some() && !is_understood {
            self.blocked_by.get_or_insert_with(|| what.to_owned());
        }
        is_understood || blocker.is_some()
    }
}

/// The step ids a sentence starts with: `A, B and C (the table)`.
pub(in crate::track) struct LeadingIds {
    pub(in crate::track) ids: Vec<String>,
    /// The sentence says nothing else.
    pub(in crate::track) is_whole: bool,
}

impl LeadingIds {
    pub(in crate::track) fn read(text: &str) -> Self {
        let text = without_brackets(text);
        let words = text.split(|c: char| c.is_whitespace() || ",;/&+`*_[]".contains(c)).map(|word| word.trim_end_matches(['.', '!']));
        let is_filler = |word: &str| ["", "and", "both", "step", "steps"].iter().any(|filler| word.eq_ignore_ascii_case(filler));
        let words: Vec<&str> = words.filter(|word| !is_filler(word)).collect();
        let ids: Vec<String> = words.iter().take_while(|word| is_id(word)).map(|&word| word.to_owned()).collect();
        Self { is_whole: !ids.is_empty() && ids.len() == words.len(), ids }
    }
}

/// `text` without what stands in round brackets: a remark, or where a link leads.
fn without_brackets(text: &str) -> String {
    let mut depth = 0_usize;
    let is_out = |c: &char| {
        let was_out = depth == 0;
        depth = match c {
            '(' => depth + 1,
            ')' => depth.saturating_sub(1),
            _ => depth,
        };
        was_out && !matches!(c, '(' | ')')
    };
    text.chars().filter(is_out).collect()
}

/// `A`, `B2`, `A6c-2`, `12`: one or two capitals, or a digit among letters. A word or a name is never a step.
pub(super) fn is_id(word: &str) -> bool {
    let is_short = !word.is_empty() && word.len() <= MOST_ID_CHARS && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let is_capitals = word.len() <= 2 && word.chars().all(|c| c.is_ascii_uppercase());
    let has_digit = word.starts_with(|c: char| c.is_ascii_uppercase() || c.is_ascii_digit()) && word.contains(|c: char| c.is_ascii_digit());
    let has_word = word.as_bytes().windows(2).any(|pair| pair.iter().all(u8::is_ascii_lowercase));
    is_short && !has_word && (is_capitals || has_digit)
}

/// Whether `id` numbers a slice of `step`, as `I2b` does for `I2`; `A10` is no slice of `A1`, nor `2-4` of `2`, nor `A1-A3` of `A1`.
pub(super) fn is_slice(id: &str, step: &str) -> bool {
    let next = id.strip_prefix(step).and_then(|rest| rest.chars().next());
    let is_digit = |c: char| c.is_ascii_digit();
    let end = id.strip_prefix(step).and_then(|rest| rest.strip_prefix('-'));
    let is_range = end.is_some_and(|end| end.starts_with(|c: char| c.is_ascii_uppercase()));
    let is_new_kind =
        |next| if next == '-' { !is_range && !step.chars().all(is_digit) } else { step.ends_with(is_digit) != is_digit(next) };
    is_id(id) && next.is_some_and(is_new_kind)
}

/// `C. Title` or `C: Title` as its id and its title.
pub(super) fn lettered(text: &str) -> (Option<&str>, &str) {
    match text.split_once(['.', ':']) {
        Some((id, title)) if is_id(id) && (title.is_empty() || title.starts_with(' ')) => (Some(id), title.trim()),
        _ => (None, text),
    }
}

/// What follows one of `keys` at the start of `sentence`, its last period left out.
fn text_after<'a>(sentence: &'a str, keys: &[&str]) -> Option<&'a str> {
    let sentence = sentence.trim_start_matches(['*', '_', '(']);
    let rest = keys.iter().find_map(|key| {
        let (start, rest) = sentence.split_at_checked(key.len())?;
        start.eq_ignore_ascii_case(key).then_some(rest)
    })?;
    let is_word = !rest.starts_with(|c: char| c.is_alphanumeric());
    is_word.then(|| rest.trim_start_matches([':', '*', '_', ' ']).trim_end_matches(['.', '!', ';', ' ']))
}

/// What holds the step though no step of the plan does: `Blocked by …`, or a need that lists an MR.
fn blocker_in(sentence: &str) -> Option<&str> {
    text_after(sentence, BLOCKED).or_else(|| text_after(sentence, NEEDS).filter(|need| lists_an_mr(need)))
}

/// How many marks that may start an MR are looked at: anyone may write a plan, as long as they like.
const MOST_MARKS: usize = 50;

/// The words of a list of needs that name none.
const LISTING: [&str; 18] = [
    "", "and", "both", "either", "merge", "mr", "mrs", "of", "or", "pr", "prs", "pull", "request", "requests", "step", "steps", "the",
    "then",
];

/// `!99 merged` and `A and !99` do. In `A — !42`, `A, done in !42` or `review: !42` the MR is a remark, and may be the one that does
/// the step.
fn lists_an_mr(need: &str) -> bool {
    let Some(before) = first_mr(need).map(|at| without_brackets(&need[..at])) else { return false };
    let before = before.trim_end_matches([' ', '*', '_', '`', '<', ']']);
    let is_listing = |word: &str| LISTING.iter().any(|listing| word.eq_ignore_ascii_case(listing));
    let words: Vec<&str> = before.split([' ', ',', ';', '/', '&', '+', '*', '_', '`', '[', ']']).collect();
    let is_remark = before.rsplit_once(';').is_some_and(|(_, after)| after.split(' ').all(is_listing));
    !is_remark && words.iter().all(|word| is_listing(word) || is_id(word)) && words.last().is_none_or(|word| is_listing(word))
}

/// Where the bracket that opens `text` closes: a label may have others in it.
fn label_end(text: &str) -> Option<usize> {
    let mut depth = 0_i32;
    text.find(|c: char| {
        depth += i32::from(c == '[') - i32::from(c == ']');
        c == ']' && depth == 0
    })
}

/// Where the first MR of `text` starts, its link when it is one.
fn first_mr(text: &str) -> Option<usize> {
    let mut from = 0;
    for _ in 0..MOST_MARKS {
        let at = from + text[from..].find(['!', '#', '[', 'h'])?;
        let rest = &text[at..];
        let label = rest.starts_with('[').then(|| label_end(rest)).flatten();
        let link = label.filter(|&label| rest[label..].starts_with("](")).and_then(|label| Some(label + rest[label..].find(')')? + 1));
        let end = link.or_else(|| rest.find(char::is_whitespace)).unwrap_or(rest.len());
        if !mrs_in(&rest[..end]).is_empty() {
            return Some(at);
        }
        from = at + link.unwrap_or(1);
    }
    None
}

/// Whether `need` has `#n` marks and each numbers a step of the plan, so none of them is an MR.
fn marks_steps(need: &str, ids: &HashSet<&str>) -> bool {
    let is_step = |(at, _): (usize, &str)| {
        let number = need[at + 1..].split(|c: char| !c.is_ascii_alphanumeric() && c != '-').next().unwrap_or_default();
        let is_of_a_project_or_link = need[..at].ends_with(|c: char| c.is_alphanumeric() || matches!(c, '[' | '/' | '-' | '_' | '.'));
        !is_of_a_project_or_link && ids.contains(number)
    };
    need.contains('#') && need.match_indices('#').all(is_step)
}

/// `1 and 2` for `#1 and #2` when `need` `marks_steps`. One with an MR beside the steps stays as it is, so the MR still blocks.
fn with_steps_unmarked<'a>(need: &'a str, ids: &HashSet<&str>) -> Cow<'a, str> {
    if !marks_steps(need, ids) {
        return need.into();
    }
    let unmarked = need.replace('#', "");
    let is_only_steps = LeadingIds::read(text_after(&unmarked, NEEDS).unwrap_or(&unmarked)).is_whole;
    if is_only_steps || mrs_in(&unmarked).is_empty() { unmarked.into() } else { need.into() }
}

/// `Needs:`, with its steps listed under it.
fn is_heading_of_needs(text: &str) -> bool {
    text_after(text, NEEDS) == Some("")
}

/// Whether `text` opens on what revu takes in: a need, a blocker or what ends the step.
pub(super) fn is_fact(text: &str) -> bool {
    [DONE_WHEN, NEEDS, BLOCKED].iter().any(|keys| text_after(text, keys).is_some())
}

fn first_sentence(text: &str) -> (&str, &str) {
    text.split_once(". ").unwrap_or((text, ""))
}

/// A `;` ends a sentence too when a fact follows it.
fn sentences(text: &str) -> Vec<&str> {
    let mut found = vec![];
    for sentence in text.split_inclusive(". ") {
        let mut start = 0;
        for (at, _) in sentence.match_indices("; ") {
            if is_fact(&sentence[at + 2..]) {
                found.push(&sentence[start..=at]);
                start = at + 2;
            }
        }
        found.push(&sentence[start..]);
    }
    found.into_iter().map(str::trim).filter(|sentence| !sentence.is_empty()).collect()
}

/// The MRs `text` writes. In `[!42](link)` only the link counts, as it says of which project.
fn mrs_in(text: &str) -> Vec<WrittenMr> {
    let (mut found, mut rest) = (vec![], text);
    while let Some((before, after)) = rest.split_once("](") {
        found.extend(plain_mrs(before.rsplit_once('[').map_or(before, |(before, _)| before)));
        let (link, after) = after.split_once(')').unwrap_or((after, ""));
        found.extend(MrLink::parse(link).map(WrittenMr::Link));
        rest = after;
    }
    found.extend(plain_mrs(rest));
    found
}

fn plain_mrs(text: &str) -> impl Iterator<Item = WrittenMr> {
    text.split(|c: char| c.is_whitespace() || "()[]<>*`,;".contains(c)).filter_map(|word| {
        let word = word.trim_end_matches(['.', ':']);
        if is_url(word) {
            return MrLink::parse(word).map(WrittenMr::Link);
        }
        let number = word.strip_prefix(['!', '#'])?;
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then(|| WrittenMr::Reference(word.to_owned()))
    })
}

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

/// What a step, or a part of one, says it waits for.
#[derive(Debug, Default)]
pub(super) struct Waits {
    /// Steps of the plan and parts of them.
    pub(super) needs: Vec<String>,
    /// Needs that read as steps of the plan and are not.
    pub(super) unknown_needs: Vec<String>,
    /// A sentence says needs in words revu does not understand.
    has_unread_needs: bool,
    /// It has a heading of needs, so each bullet after it is one.
    lists_needs: bool,
    pub(super) blocked_by: Option<String>,
}

/// What the sentences of a step say.
#[derive(Debug, Default)]
pub(super) struct StepDetails {
    pub(super) text: String,
    pub(super) done_when: Option<String>,
    pub(super) waits: Waits,
    pub(super) mrs: Vec<WrittenMr>,
    /// Empty when no box inside the step has an id: they are then notes of the step.
    pub(super) parts: Vec<UnresolvedPart>,
    /// The MRs written on a box inside the step, or under it.
    pub(super) part_mrs: Vec<PartMr>,
}

/// A box inside a step, before what it needs is looked up.
#[derive(Debug)]
pub(super) struct UnresolvedPart {
    pub(super) id: Option<String>,
    pub(super) is_ticked: bool,
    pub(super) within: Option<usize>,
    indent: usize,
    pub(super) waits: Waits,
}

/// An MR that does a part of a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::track) struct PartMr {
    /// The place of its box among those inside the step.
    pub(in crate::track) part: usize,
    pub(in crate::track) mr: WrittenMr,
}

/// A sentence revu did not take in, and the MRs it writes.
struct Prose<'t> {
    sentence: &'t str,
    mrs: Vec<WrittenMr>,
}

/// The ids that name something else than a part.
pub(super) struct ReservedIds<'a> {
    pub(super) steps: HashSet<&'a str>,
    pub(super) decisions: HashSet<&'a str>,
}

impl ReservedIds<'_> {
    /// Whether a box of `step` that goes by `id` is about that step or that decision. With a decision `D1`, a box `D1` is one of the
    /// parts of `D`, and a note in any other step.
    fn has(&self, id: &str, step: &str) -> bool {
        let is_decision = self.decisions.contains(id) && !is_part_name(id, step);
        is_decision || self.steps.contains(id)
    }
}

/// `**C. Title.** body`, or `C. Title. body`, cut in its parts.
pub(super) struct Titled<'a> {
    id: Option<&'a str>,
    pub(super) title: &'a str,
    body: &'a str,
}

impl<'a> Titled<'a> {
    pub(super) fn read(text: &'a str) -> Self {
        let bold = text.strip_prefix("**").and_then(|text| text.split_once("**"));
        let (id, bold, rest) = bold.map_or((None, "", text), |(bold, rest)| {
            let (id, title) = if is_id(bold) { (Some(bold), "") } else { lettered(bold) };
            (id, title, rest)
        });
        let (id, text) = if id.is_none() && bold.is_empty() { lettered(rest) } else { (id, rest.trim_start_matches([':', ' '])) };
        let (title, body) = if bold.is_empty() { first_sentence(text) } else { (bold, text) };
        Self { id, title, body: body.trim_start_matches([',', '.', ':', ' ']) }
    }

    /// Its id as a part of `step`, where a first word that starts with the one of the step is enough: `L1 the reader`. A box that
    /// opens on a `reserved` id is about that step or that decision, and one on two capitals has a label: `QA: open the page`.
    fn id_in(&self, step: &str, reserved: &ReservedIds<'_>) -> Option<&'a str> {
        let is_number = |id: &str| id.bytes().all(|digit| digit.is_ascii_digit());
        let is_label = |id: &str| id.len() == 2 && id.bytes().all(|letter| letter.is_ascii_uppercase());
        let first_word = || self.title.split_whitespace().next().filter(|word| is_part_name(word, step));
        self.id.or_else(first_word).filter(|id| !is_number(id) && !is_label(id) && !reserved.has(id, step))
    }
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
        let Titled { id, title, body } = Titled::read(first.split_once("] ").map_or("", |(_, text)| text).trim());
        if title.trim().is_empty() {
            return ItemKind::LeftOut("its box names no step");
        }
        let head = Self {
            line: item.line,
            is_ticked,
            id: id.map(str::to_owned),
            name: conventional(title.replace('`', "").trim().trim_end_matches(['.', ':'])).text.to_owned(),
            blocks: std::iter::once(Block { text: body.to_owned(), indent: 0, is_code: false }).chain(blocks).collect(),
        };
        ItemKind::Step(head)
    }

    /// The ids of the boxes inside the step, which goes by `id`, each with its place among them.
    pub(super) fn part_ids(&self, id: &str, reserved: &ReservedIds<'_>) -> impl Iterator<Item = (usize, &str)> {
        let boxes = self.blocks.iter().filter_map(PartBox::read).enumerate();
        boxes.filter_map(move |(at, part)| Some((at, part.titled.id_in(id, reserved)?)))
    }

    /// `names` are the steps of the plan and their parts; the step itself goes by `id`. What a box inside the step says is about
    /// that part alone, and stays in the text of the step. When no box has an id they are notes: what stands under one is about
    /// the step.
    pub(super) fn details(&self, id: &str, names: &HashSet<&str>, reserved: &ReservedIds<'_>) -> StepDetails {
        let has_parts = self.part_ids(id, reserved).next().is_some();
        let mut details = StepDetails::default();
        let mut kept: Vec<String> = vec![];
        let mut innermost: Option<usize> = None;
        details.mrs.extend(mrs_in(&self.name));
        for block in &self.blocks {
            while let Some(part) = innermost.map(|at| &details.parts[at]).filter(|part| part.indent >= block.indent) {
                innermost = part.within;
            }
            if let Some(part) = PartBox::read(block) {
                details.open_part(&part, part.titled.id_in(id, reserved), block.indent, innermost, names);
                innermost = Some(details.parts.len() - 1);
                kept.push(block.text.clone());
            } else if block.is_code {
                kept.push(block.text.clone());
            } else if let Some(at) = innermost.filter(|_| has_parts) {
                details.take_under_part(at, block, names);
                kept.push(block.text.clone());
            } else {
                kept.extend(details.take(block, innermost, names));
            }
        }
        if !has_parts {
            details.parts.clear();
        }
        details.text = kept.join("\n");
        details
    }
}

/// `- [x] L1. The reader. Needs A.`
struct PartBox<'a> {
    is_ticked: bool,
    titled: Titled<'a>,
}

impl<'a> PartBox<'a> {
    fn read(block: &'a Block) -> Option<Self> {
        let text = without_bullet(&block.text).filter(|_| !block.is_code)?.strip_prefix('[')?;
        let mark = text.chars().next()?;
        let text = text[mark.len_utf8()..].strip_prefix(']').filter(|text| text.is_empty() || text.starts_with(' '))?;
        Some(Self { is_ticked: matches!(mark, 'x' | 'X'), titled: Titled::read(text.trim()) })
    }
}

impl StepDetails {
    fn open_part(&mut self, part: &PartBox<'_>, id: Option<&str>, indent: usize, within: Option<usize>, names: &HashSet<&str>) {
        let PartBox { is_ticked, titled } = part;
        let id = id.map(str::to_owned);
        self.parts.push(UnresolvedPart { id, is_ticked: *is_ticked, within, indent, waits: Waits::default() });
        for text in [titled.title, titled.body] {
            self.take_in_part(self.parts.len() - 1, text, false, names);
        }
    }

    fn take_under_part(&mut self, part: usize, block: &Block, names: &HashSet<&str>) {
        let text = without_bullet(&block.text);
        self.take_in_part(part, text.unwrap_or(&block.text), text.is_some(), names);
    }

    fn take_in_part(&mut self, part: usize, text: &str, is_bullet: bool, names: &HashSet<&str>) {
        let mrs = self.parts[part].waits.take(text, is_bullet, names).into_iter().flat_map(|prose| prose.mrs);
        self.part_mrs.extend(mrs.map(|mr| PartMr { part, mr }));
    }

    /// Takes in a block about the step itself, and gives what is left of it for the text. An MR it writes under the box at `note`
    /// does that box only.
    fn take(&mut self, block: &Block, note: Option<usize>, names: &HashSet<&str>) -> Option<String> {
        let text = without_bullet(&block.text).unwrap_or(&block.text);
        let bullet = &block.text[..block.text.len() - text.len()];
        let mut left: Vec<&str> = vec![];
        for Prose { sentence, mrs } in self.waits.take(text, !bullet.is_empty(), names) {
            if let Some(what) = text_after(sentence, DONE_WHEN).filter(|what| !what.is_empty() && self.done_when.is_none()) {
                self.done_when = Some(what.to_owned());
                continue;
            }
            left.push(sentence);
            match note {
                Some(part) => self.part_mrs.extend(mrs.into_iter().map(|mr| PartMr { part, mr })),
                None => self.mrs.extend(mrs),
            }
        }
        (!left.is_empty()).then(|| format!("{bullet}{}", left.join(" ")))
    }
}

impl Waits {
    /// Takes in what `text` says to wait for, and gives the sentences left.
    fn take<'t>(&mut self, text: &'t str, is_bullet: bool, names: &HashSet<&str>) -> Vec<Prose<'t>> {
        let is_listed_need = self.lists_needs && is_bullet;
        if is_listed_need && self.take_sentence(&format!("{} {}", NEEDS[0], with_steps_unmarked(text, names)), names) {
            return vec![];
        }
        if is_heading_of_needs(text) {
            self.lists_needs = true;
            return vec![];
        }
        let mut left = vec![];
        for sentence in sentences(text) {
            let is_need = is_listed_need || text_after(sentence, NEEDS).is_some();
            let read = if is_need { with_steps_unmarked(sentence, names) } else { sentence.into() };
            if !self.take_sentence(&read, names) {
                let mrs = if is_need && marks_steps(&read, names) { vec![] } else { mrs_in(&read) };
                left.push(Prose { sentence, mrs });
            }
        }
        left
    }

    /// Whether revu understood `sentence` whole; else it stays in the text too.
    fn take_sentence(&mut self, sentence: &str, names: &HashSet<&str>) -> bool {
        let blocker = blocker_in(sentence);
        let Some(what) = blocker.or_else(|| text_after(sentence, NEEDS)) else { return false };
        let leading = LeadingIds::read(what);
        let mut seen = HashSet::new();
        for id in leading.ids.iter().filter(|id| seen.insert(id.as_str())) {
            if names.contains(id.as_str()) {
                self.needs.push(id.clone());
            } else if leading.is_whole && self.unknown_needs.len() < MOST_UNKNOWN_NEEDS && !self.unknown_needs.contains(id) {
                self.unknown_needs.push(id.clone());
            }
        }
        if blocker.is_none() && !leading.is_whole {
            let mut others = what.split(|c: char| !c.is_ascii_alphanumeric() && c != '!').filter(|word| names.contains(word));
            self.has_unread_needs |= others.any(|word| !seen.contains(word));
        }
        let is_understood = leading.is_whole || matches!(what, "nothing" | "none");
        if blocker.is_some() && !is_understood {
            self.blocked_by.get_or_insert_with(|| what.to_owned());
        }
        is_understood || blocker.is_some()
    }

    pub(super) fn is_unread(&self) -> bool {
        self.has_unread_needs || (self.lists_needs && self.needs.is_empty())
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
pub(super) fn without_brackets(text: &str) -> String {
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

/// Whether `id` reads as a part of `step`, as `I2b` does of `I2`; `A10` is no part of `A1`, nor `2-4` of `2`, nor `A1-A3` of `A1`.
pub(super) fn is_part_name(id: &str, step: &str) -> bool {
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

/// `1 and 2` for `#1 and #2` when `need` `marks_steps`. One with an MR beside the steps stays as it is, so the MR still blocks, but
/// for one after a dash: in `#1 — !42` it is the MR that does the step.
fn with_steps_unmarked<'a>(need: &'a str, ids: &HashSet<&str>) -> Cow<'a, str> {
    if !marks_steps(need, ids) {
        return need.into();
    }
    let unmarked = need.replace('#', "");
    let steps = text_after(&unmarked, NEEDS).unwrap_or(&unmarked);
    let is_only_steps = |text: &str| LeadingIds::read(text).is_whole;
    let has_own_mr = [" — ", " – ", " - "]
        .iter()
        .any(|dash| steps.split_once(dash).is_some_and(|(steps, after)| is_only_steps(steps) && after.starts_with(['!', '['])));
    if is_only_steps(steps) || has_own_mr || mrs_in(&unmarked).is_empty() { unmarked.into() } else { need.into() }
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

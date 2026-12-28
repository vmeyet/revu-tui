//! The step a description says its MR does, in prose: `Follows step A, does step B`. Only a few plain shapes are read, as a step
//! named for any other reason must make no guess.
use super::links::{Share, claims_in};
use super::plan::{Plan, seen_lines};
use vtui::text::truncate;

/// How much of a description is read, in bytes: anyone may write one, as long as they like, and every rebuild reads it.
const MOST_BYTES: usize = 2_000;
const MOST_CLAUSES: usize = 50;
/// The columns kept of what an MR says.
const MOST_SAID: usize = 120;
/// Right before the step: `implements step C`.
const DOES: [&str; 7] = ["completes", "covers", "delivers", "does", "finishes", "implements", "ships"];
/// The same with `we` before it; alone, only the start of a sentence says it of this MR.
const DO: [&str; 7] = ["complete", "cover", "deliver", "do", "finish", "implement", "ship"];
/// All that may come before the verb, so `another MR does step C` says nothing of this one.
const THIS_MR: [&str; 13] = ["this", "it", "i", "we", "mr", "pr", "merge", "pull", "request", "change", "branch", "also", "now"];
/// Words with one of these are about other work, or a part of the step. In order, to be searched.
const OTHER_WORK: [&str; 49] = [
    "after",
    "another",
    "before",
    "block",
    "blocked",
    "blocks",
    "builds",
    "come",
    "depend",
    "depends",
    "done",
    "except",
    "first",
    "follow",
    "following",
    "follows",
    "followups",
    "half",
    "halfway",
    "instead",
    "later",
    "left",
    "merge",
    "merged",
    "need",
    "needs",
    "never",
    "next",
    "no",
    "not",
    "once",
    "other",
    "part",
    "partially",
    "partly",
    "remaining",
    "require",
    "requires",
    "scope",
    "see",
    "since",
    "stacked",
    "todo",
    "unless",
    "until",
    "wait",
    "waits",
    "when",
    "without",
];
/// A line of so few words is a title, with `#` or not.
const MOST_TITLE_WORDS: usize = 3;

pub(super) struct StepSaid {
    /// Its place in the plan.
    pub(super) place: usize,
    /// The words that say so.
    pub(super) words: String,
}

/// The first step of `plan` that `description` says it does whole. A line that only names a step counts when no other line does:
/// several are a list of the steps of the plan.
pub(super) fn step_said(plan: &Plan, description: &str) -> Option<StepSaid> {
    let read = &description[..description.floor_char_boundary(MOST_BYTES)];
    if !may_name_a_step(read) {
        return None;
    }
    let blocks = blocks(read);
    let own = of_this_mr(&blocks);
    let done = own.iter().find_map(|text| step_done_in(plan, text));
    done.or_else(|| {
        let is_alone = blocks.iter().filter(|block| Mention::read(&block.text).is_some_and(|mention| mention.at == 0)).count() == 1;
        own.iter().filter(|_| is_alone).find_map(|text| step_titled(plan, text))
    })
}

/// The texts of `blocks` that are not about other work, by the heading or the intro they are under.
fn of_this_mr(blocks: &[Block]) -> Vec<&str> {
    let mut own = vec![];
    let (mut is_other_section, mut is_other_list) = (false, false);
    for Block { kind, text } in blocks {
        let is_other = is_other_work(text);
        let is_title = *kind == BlockKind::Heading || (*kind == BlockKind::Text && is_other && reads_as_a_title(text));
        match kind {
            _ if is_title => (is_other_section, is_other_list) = (is_other, false),
            BlockKind::Text => {
                own.extend((!is_other_section).then_some(text.as_str()));
                is_other_list = is_other;
                is_other_section |= is_other && text.ends_with(':');
            }
            BlockKind::Item => own.extend((!is_other_section && !is_other_list).then_some(text.as_str())),
            BlockKind::Heading | BlockKind::Skipped => {}
        }
    }
    own
}

/// `Follow-ups` with no `#`, but not `Part of docs/plans/export.md`.
fn reads_as_a_title(text: &str) -> bool {
    text.split(' ').count() <= MOST_TITLE_WORDS && !text.ends_with('.') && !text.contains(".md")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockKind {
    Heading,
    Text,
    Item,
    /// A quote, or a box nobody ticked.
    Skipped,
}

/// A paragraph, or an item of a list, its lines joined.
struct Block {
    kind: BlockKind,
    text: String,
}

fn blocks(text: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = vec![];
    let mut is_open = false;
    for line in seen_lines(text).map(str::trim) {
        let (kind, said) = kind_of(line);
        let goes_on = is_open && kind == BlockKind::Text && !said.is_empty();
        match blocks.last_mut().filter(|_| goes_on) {
            Some(last) => last.text.extend([" ", said]),
            None if !said.is_empty() => blocks.push(Block { kind, text: said.trim_start().to_owned() }),
            None => {}
        }
        is_open = !line.is_empty() && kind != BlockKind::Heading;
    }
    blocks
}

fn kind_of(line: &str) -> (BlockKind, &str) {
    if line.starts_with('>') {
        return (BlockKind::Skipped, line);
    }
    if line.starts_with('#') {
        return (BlockKind::Heading, line);
    }
    let after_number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    let numbered = after_number.strip_prefix(". ").filter(|_| after_number.len() < line.len());
    let Some(item) = ["- ", "* ", "+ "].iter().find_map(|bullet| line.strip_prefix(bullet)).or(numbered) else {
        return (BlockKind::Text, line);
    };
    let item = item.trim_start();
    if let Some(left) = item.strip_prefix("[ ]") {
        return (BlockKind::Skipped, left);
    }
    (BlockKind::Item, item.strip_prefix("[x]").or_else(|| item.strip_prefix("[X]")).unwrap_or(item))
}

/// `Follows step A, does step B`: a clause that says so, with none beside it about other work, but on a step of its own.
fn step_done_in(plan: &Plan, text: &str) -> Option<StepSaid> {
    if text.contains("~~") {
        return None;
    }
    let text = text.replace(['*', '`'], "");
    let sentences = text.split(['\n', ';']).flat_map(|part| part.split(". ")).take(MOST_CLAUSES);
    sentences.into_iter().filter(|sentence| may_name_a_step(sentence)).find_map(|sentence| {
        let clauses = sentence.split(',').flat_map(|part| part.split(" but ")).flat_map(|part| part.split(" and "));
        let clauses: Vec<&str> = clauses.take(MOST_CLAUSES).collect();
        let is_beside_other_work = clauses.iter().any(|clause| is_other_work(clause) && Mention::read(clause).is_none());
        let mut clauses = clauses.into_iter().enumerate().filter(|_| !is_beside_other_work);
        clauses.find_map(|(at, clause)| {
            let mention = Mention::read(clause)?;
            let is_done = is_done_here(&mention.plain[..mention.at], at == 0) && mention.names_all_of_it();
            is_done.then(|| mention.step_of(plan))?
        })
    })
}

/// `Step C`, `Step C: the bar` and `Step C of the plan`. A number needs a verb: `Step 1: open the page` tells how to test.
fn step_titled(plan: &Plan, text: &str) -> Option<StepSaid> {
    let text = text.replace(['*', '`'], "");
    let mention = Mention::read(&text).filter(|mention| mention.at == 0 && mention.names_all_of_it() && !text.contains("~~"))?;
    let is_number = mention.id.chars().all(|c| c.is_ascii_digit());
    mention.step_of(plan).filter(|_| !is_number)
}

/// Whether `Mention::read` may find a step in `text`, or in a part of it, told much faster: most sentences name none.
fn may_name_a_step(text: &str) -> bool {
    text.as_bytes().windows("step".len()).any(|part| part.eq_ignore_ascii_case(b"step") || part.eq_ignore_ascii_case(b".md#"))
}

/// In lower case, with no mark around it.
fn plain(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

/// `plain` is `word` with no mark around it.
fn names_a_step(word: &str, plain: &str) -> bool {
    plain == "step" || word.contains(".md#")
}

/// The first step some words name, by `step B` or by `export.md#B`.
struct Mention<'a> {
    words: Vec<&'a str>,
    /// `words` in lower case, without what is around them.
    plain: Vec<String>,
    /// Where it starts in them.
    at: usize,
    id_word: &'a str,
    id: &'a str,
    rest: usize,
}

impl<'a> Mention<'a> {
    fn read(text: &'a str) -> Option<Self> {
        if !may_name_a_step(text) {
            return None;
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        let plain: Vec<String> = words.iter().map(|word| plain(word)).collect();
        let at = (0..words.len()).find(|&at| names_a_step(words[at], &plain[at]))?;
        let (id_word, rest) = match words[at].split_once(".md#") {
            Some((_, id)) => (id, at + 1),
            None => (*words.get(at + 1)?, at + 2),
        };
        Some(Self { id: id_at(id_word), id_word, words, plain, at, rest })
    }

    /// Nothing after the step says that it is a part of it, or something about it: `step C lands first`, `step C's tests`.
    fn names_all_of_it(&self) -> bool {
        let rest = &self.words[self.rest..];
        let ends_there = match rest {
            [] => true,
            ["of", "the" | "this" | "our", ..] => self.plain.get(self.rest + 2).is_some_and(|word| word == "plan"),
            ["of", path, ..] => path.contains(".md"),
            [next, ..] => self.id_word.ends_with(':') || ["-", "–", "—"].contains(next),
        };
        // In lower case, `a` and `in` are words of a sentence.
        let is_an_id = !self.id.starts_with(|c: char| c.is_ascii_lowercase()) && !self.id_word.contains(['\'', '’']);
        let names_an_mr = rest.iter().any(|word| word.contains(['!', '#']) && word.contains(|c: char| c.is_ascii_digit()));
        ends_there && is_an_id && !names_an_mr && !is_other_work(&rest.join(" "))
    }

    /// `None` for a part of a step, and for a step of another file.
    fn step_of(&self, plan: &Plan) -> Option<StepSaid> {
        if self.words.iter().any(|word| names_another_file(plan, word)) {
            return None;
        }
        let claim = claims_in(plan, self.id).into_iter().next().filter(|claim| claim.share == Share::Whole)?;
        Some(StepSaid { place: claim.step, words: truncate(&self.words.join(" "), MOST_SAID) })
    }
}

/// `This MR implements`, right before the step.
fn is_done_here(before: &[String], starts_the_sentence: bool) -> bool {
    let before = before.strip_suffix(&["the".to_owned()]).unwrap_or(before);
    let Some((verb, subject)) = before.split_last() else { return false };
    let has_subject = !subject.is_empty();
    let is_done = DOES.contains(&verb.as_str())
        || (DO.contains(&verb.as_str()) && (has_subject || starts_the_sentence))
        || (verb == "is" && has_subject);
    is_done && subject.iter().all(|word| THIS_MR.contains(&word.as_str()))
}

fn is_other_work(text: &str) -> bool {
    let lower = text.to_lowercase().replace('’', "'");
    lower.split(|c: char| !c.is_alphanumeric() && c != '\'').any(|word| OTHER_WORK.binary_search(&word).is_ok() || word.ends_with("n't"))
}

/// `docs/plans/other.md`, in a sentence that would else be about `plan`.
fn names_another_file(plan: &Plan, word: &str) -> bool {
    let Some(end) = word.find(".md") else { return false };
    let named = word[..end + ".md".len()].rsplit(['(', '[', '<', '"']).next().unwrap_or_default();
    let path = &plan.notes.path;
    !named.ends_with(path.as_str()) && !path.ends_with(&format!("/{named}"))
}

/// `B` in `**B**` and in `B](docs/plans/export.md)`.
fn id_at(word: &str) -> &str {
    let is_of_id = |c: char| c.is_ascii_alphanumeric() || c == '+' || c == '-';
    let word = word.trim_start_matches(|c| !is_of_id(c));
    &word[..word.find(|c| !is_of_id(c)).unwrap_or(word.len())]
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str = "docs/plans/export-plan.md";

    fn said_in(steps: &str, description: &str) -> Option<String> {
        let plan = Plan::parse(PATH, &format!("## Steps\n{steps}")).unwrap();
        step_said(&plan, description).map(|said| format!("{}: {}", plan.steps[said.place].id, said.words))
    }

    fn said(description: &str) -> Option<String> {
        said_in("- [ ] **A. Job.**\n- [ ] **B. Rows.**\n- [ ] **C. Bar.**\n", description)
    }

    #[test]
    fn a_plain_sentence_says_the_step_the_mr_does() {
        for (prose, step) in [
            ("Follows step A, does step B.", "B: does step B."),
            ("This is step C of the plan", "C: This is step C of the plan"),
            ("This MR implements **Step C**: the bar", "C: This MR implements Step C: the bar"),
            ("Builds on step A and does the step C.", "C: does the step C."),
            ("[step B](docs/plans/export-plan.md)", "B: [step B](docs/plans/export-plan.md)"),
            ("Does docs/plans/export-plan.md#C", "C: Does docs/plans/export-plan.md#C"),
            ("Step C: the progress bar", "C: Step C: the progress bar"),
            ("- does step C\n- keeps the CSV", "C: does step C"),
            ("The plan:\n\n- Step A: job\n- Step B: rows\n\nThis MR does step B.", "B: This MR does step B."),
            ("Does step B, needs step A", "B: Does step B"),
            ("Adds a bar.\nIt does\n\tstep C.", "C: It does step C."),
        ] {
            assert_eq!(said(prose).as_deref(), Some(step), "{prose}");
        }
    }

    #[test]
    fn a_step_named_for_another_reason_says_nothing() {
        for prose in [
            "- Step A: job\n- Step B: this MR\n- Step C: to come",
            "- [x] Step A: job\n- [ ] Step B: rows",
            "After this, do step C.",
            "Once merged, we ship step C.",
            "Next, we do step C.",
            "First we ship the job. Then we do step C.",
            "Merge this and do step C",
            "Adds step C to the plan.",
            "Closes step B discussion",
            "It is step B that breaks the export",
            "Does step B, but not the retries",
            "Implements step B, the first half",
            "Implements step B (1/2)",
            "We do step C in !43.",
            "Step C (lea does it)",
            "Step B: merged in !41",
            "Implements step A of the rollout RFC",
            "Implements step A of !300",
            "TODO\n\n- does step C",
            "Follow-ups\n- does step C",
            "This change is blocked by all of these:\n\ndoes step C",
            "Depends on step B.",
            "Depends on step A, step B.",
            "Blocked by step A, step B and step C",
            "This change depends on\nstep B.",
            "wait for\nstep B to merge.",
            "Depends on\n- step B",
            "Blocked by:\n\n- step B\n- step C",
            "Stacked on step B",
            "Once step B lands",
            "Step B merged last week",
            "Ready once steps B and C are merged",
            "Step C comes next.",
            "Step C is out of scope",
            "Step C cannot ship yet",
            "Reverts step C",
            "Skips step C",
            "Leaves step C for lea",
            "Another MR does step C",
            "This does not do step C",
            "It doesn’t do step C",
            "Does step C later",
            "It does step C's groundwork",
            "> does step C",
            "~~does step C~~",
            "- [ ] does step C",
            "## What is next\nstep C\n\nstep B",
            "```\ndoes step C\n```",
            "Does docs/plans/other.md#C",
            "Does step C of docs/plans/report.md",
            "Does step Z",
            "It does one step a day",
            "",
        ] {
            assert_eq!(said(prose), None, "{prose}");
        }
    }

    #[test]
    fn the_words_of_other_work_are_in_order() {
        assert!(OTHER_WORK.is_sorted());
    }

    #[test]
    fn a_part_of_a_step_is_not_the_step() {
        assert_eq!(said("It does step C1"), None);
    }

    #[test]
    fn a_step_with_no_letter_needs_a_verb() {
        let steps = "- [ ] Job\n- [ ] Rows\n";
        assert_eq!(said_in(steps, "## How to test\nStep 1: open the page"), None);
        assert_eq!(said_in(steps, "This MR does step 2").as_deref(), Some("2: This MR does step 2"));
    }

    #[test]
    fn a_step_out_of_how_many_is_no_step_of_the_plan() {
        assert_eq!(said_in("- [ ] Job\n- [ ] Rows\n", "This is step 2 of 3"), None);
    }

    #[test]
    fn a_long_description_is_read_from_its_start_only_and_what_it_says_is_cut() {
        assert_eq!(said(&format!("{}\n\nDoes step C", "é".repeat(MOST_BYTES))), None);
        let long = said(&format!("Step C: {}", "x".repeat(500))).unwrap();
        assert!(long.chars().count() <= MOST_SAID + "C: ".len(), "{long}");
    }

    proptest::proptest! {
        #[test]
        fn the_words_that_name_a_step_are_never_passed_over(text in "([sS][tT][eE][pP]|\\.md#|\\.MD#|[A-C ,.:*ſ-]){0,8}") {
            proptest::prop_assert!(may_name_a_step(&text) || !text.split_whitespace().any(|word| names_a_step(word, &plain(word))));
        }
    }
}

//! Which plan and which of its steps an MR's description links. Only a few fixed forms put the MR on a step: prose such as
//! `Depends on export.md#A` names the plan and no step, since revu does not understand it.
use super::plan::{LeadingIds, Plan, seen_lines};
use crate::mrref::is_url;
use crate::named_files::{NamedFile, markdown_files_in, may_name_markdown};
use std::collections::HashMap;

/// How many links of one description are read: anyone may write one, as long as they like.
const MOST_LINKS: usize = 20;
/// The steps of a list past this many characters are not read.
const MOST_LIST_CHARS: usize = 120;
/// What Markdown puts before a word or a link.
const MARKS: [char; 6] = ['*', '_', '`', '<', '(', ' '];

/// A step an MR says it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Claim {
    /// Its place in the plan.
    pub(super) step: usize,
    pub(super) share: Share,
}

/// How much of a step an MR does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Share {
    Whole,
    /// The ones at these places in the step: none for `A1` where the plan has `A` and no box `A1`.
    Parts(Vec<usize>),
}

impl Share {
    /// `None` for the whole step.
    pub(super) fn parts(&self) -> Option<&[usize]> {
        if let Self::Parts(parts) = self { Some(parts) } else { None }
    }

    fn add(&mut self, other: Self) {
        match (&mut *self, other) {
            (Self::Parts(parts), Self::Parts(more)) => parts.extend(more),
            _ => *self = Self::Whole,
        }
    }
}

/// What a description links: a plan, and its steps when it says which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LinkedPlan {
    /// Its place in the plans.
    pub(super) plan: usize,
    pub(super) claims: Vec<Claim>,
}

/// The plans, found by their path.
pub(super) struct PlanLinks<'p> {
    plans: &'p [Plan],
    by_path: HashMap<&'p str, usize>,
}

/// A plan a text starts with the path of, or a link to.
struct LinkStart<'t> {
    plan: usize,
    /// From its `#` when it has one: `#B and #C`.
    after: &'t str,
    /// `the plan` in `[the plan](link)`.
    label: Option<&'t str>,
}

impl<'p> PlanLinks<'p> {
    /// `former_paths` are where the files of some of `plans` were before they moved: a merged MR still links the plan there.
    pub(super) fn new(plans: &'p [Plan], former_paths: impl Iterator<Item = (&'p str, usize)>) -> Self {
        let paths = plans.iter().enumerate().map(|(at, plan)| (plan.notes.path.as_str(), at));
        Self { plans, by_path: former_paths.chain(paths).collect() }
    }

    /// The plan `description` links steps of, on a line `Plan: export.md#C`, else in its first sentence when that is all it
    /// says; else the first plan it names, with no step.
    pub(super) fn read(&self, description: &str, mr_url: &str) -> Option<LinkedPlan> {
        if !may_name_markdown(description) {
            return None;
        }
        let lines: Vec<&str> = seen_lines(description).collect();
        let on_plan_lines = lines.iter().filter_map(|line| self.after_plan_mark(line, mr_url));
        let on_plan_lines: Vec<LinkedPlan> = on_plan_lines.take(MOST_LINKS).collect();
        let first = || self.alone_in(&first_sentence(&lines), mr_url).filter(|linked| !linked.claims.is_empty());
        let named = || {
            let mut files = lines.iter().filter(|line| may_name_markdown(line)).flat_map(|line| markdown_files_in(line, mr_url));
            files.find_map(|file| self.plan_at(&file))
        };
        let plan = on_plan_lines.first().map(|linked| linked.plan);
        let without_step = || Some(LinkedPlan { plan: plan.or_else(named)?, claims: vec![] });
        of_one_plan(on_plan_lines).or_else(first).or_else(without_step)
    }

    /// `Plan: export.md#C`, whatever marks stand around the word. Four spaces before it make a block of code.
    fn after_plan_mark(&self, line: &str, mr_url: &str) -> Option<LinkedPlan> {
        let line = Some(line).filter(|line| !line.starts_with("    ") && !line.starts_with('\t'))?;
        let (word, link) = line.trim_start_matches(['*', '_', '-', '+', ' ']).split_once(':')?;
        let is_plan = word.trim_end_matches(MARKS).eq_ignore_ascii_case("plan");
        let LinkStart { plan, after, .. } = self.start_of(is_plan.then_some(link)?, mr_url)?;
        Some(LinkedPlan { plan, claims: claims_in(&self.plans[plan], after) })
    }

    /// The steps of `sentence` when it is their link and nothing else: `export.md#C`, or `Step C of export.md`. The label of a
    /// link says nothing else either: `[Depends on the rows](export.md#B)` does.
    fn alone_in(&self, sentence: &str, mr_url: &str) -> Option<LinkedPlan> {
        let sentence =
            Some(sentence).filter(|sentence| !["* ", "    "].iter().any(|start| sentence.starts_with(start)))?.trim_start_matches(MARKS);
        let steps_and_link = without_step_word(sentence).and_then(|rest| rest.split_once(" of "));
        let LinkStart { plan, after, label } = self.start_of(steps_and_link.map_or(sentence, |(_, link)| link), mr_url)?;
        let (steps, rest) = match steps_and_link {
            Some((steps, _)) => (steps, after_place(after)),
            None => (after, ""),
        };
        let is_plain = |label: &str| !label.contains(' ') || is_only_steps(label);
        (label.is_none_or(|label| steps_and_link.is_some() || is_plain(label)) && is_only_steps(steps) && !has_words(rest))
            .then(|| LinkedPlan { plan, claims: claims_in(&self.plans[plan], steps) })
    }

    fn start_of<'t>(&self, text: &'t str, mr_url: &str) -> Option<LinkStart<'t>> {
        let text = text.trim_start_matches(MARKS);
        let labelled = text.strip_prefix('[').and_then(|text| text.split_once("](")).filter(|(label, _)| !label.contains(']'));
        let (label, text) = labelled.map_or((None, text), |(label, link)| (Some(label), link));
        let start = self.path_with_spaces(text).or_else(|| {
            let word = text.split_whitespace().next()?;
            let file = markdown_files_in(word, mr_url).next()?;
            let starts = is_url(word) || word.trim_start_matches("./").starts_with(file.path);
            let end = word.find('#').or_else(|| Some(word.find(file.path)? + file.path.len())).filter(|_| starts)?;
            Some(LinkStart { plan: self.plan_at(&file)?, after: &text[end..], label: None })
        })?;
        Some(LinkStart { label, ..start })
    }

    /// The path up to a `#`, whatever stands in it, as a brief writes it: `docs/plans/bulk export.md#C`.
    fn path_with_spaces<'t>(&self, text: &'t str) -> Option<LinkStart<'t>> {
        let mut ends = text.match_indices('#').take(MOST_LINKS);
        ends.find_map(|(end, _)| Some(LinkStart { plan: *self.by_path.get(&text[..end])?, after: &text[end..], label: None }))
    }

    fn plan_at(&self, file: &NamedFile<'_>) -> Option<usize> {
        file.paths().find_map(|path| self.by_path.get(path)).copied()
    }
}

/// The one `lines` start with: what stands under a heading or after other words may be what the MR waits for.
fn first_sentence(lines: &[&str]) -> String {
    let lines = lines.iter().skip_while(|line| line.trim().is_empty()).take_while(|line| !line.trim().is_empty());
    let paragraph = lines.copied().collect::<Vec<_>>().join(" ");
    paragraph.split(". ").next().unwrap_or_default().to_owned()
}

/// `Steps B and C of …` without its first word.
fn without_step_word(sentence: &str) -> Option<&str> {
    let (word, rest) = sentence.split_once(' ')?;
    ["step", "steps"].iter().any(|step| word.eq_ignore_ascii_case(step)).then_some(rest)
}

/// The steps the first of `links` that has one links, with those the others link of the same plan.
fn of_one_plan(links: Vec<LinkedPlan>) -> Option<LinkedPlan> {
    let plan = links.iter().find(|link| !link.claims.is_empty())?.plan;
    let claims = links.into_iter().filter(|link| link.plan == plan).flat_map(|link| link.claims);
    Some(LinkedPlan { plan, claims: once_each(claims) })
}

/// A step claimed whole somewhere is claimed whole.
pub(super) fn once_each(claims: impl Iterator<Item = Claim>) -> Vec<Claim> {
    let mut found: Vec<Claim> = vec![];
    for claim in claims {
        match found.iter_mut().find(|known| known.step == claim.step) {
            Some(known) => known.share.add(claim.share),
            None => found.push(claim),
        }
    }
    found
}

/// The steps of `plan` that `said` starts with: `#B, C`. Before other words, as in `#C A progress bar`, only the first one
/// counts, since a word may read as a step.
pub(super) fn claims_in(plan: &Plan, said: &str) -> Vec<Claim> {
    let first = first_id(said);
    if is_line(first) && !plan.lists(first) {
        return vec![];
    }
    let list = list_in(said);
    let is_list = list.is_whole && list.ids.first().is_some_and(|id| id == first);
    let ids = if is_list { list.ids } else { vec![first.to_owned()] };
    let share = |id: &str| plan.parts_named(id).map_or(Share::Whole, Share::Parts);
    once_each(ids.iter().filter_map(|id| Some(Claim { step: plan.step_named(id)?, share: share(id) })))
}

/// The list of steps `said` starts with, `#B and #C` or `B/C`. A sentence, a `:`, a dash, a remark in brackets and the
/// total in `2/5` end it.
fn list_in(said: &str) -> LeadingIds {
    let end = said.char_indices().nth(MOST_LIST_CHARS).map_or(said.len(), |(end, _)| end);
    let said = &said[..end].replace(" / ", "/");
    let is_total =
        |at: usize| said[..at].ends_with(|c: char| c.is_ascii_digit()) && said[at + 1..].starts_with(|c: char| c.is_ascii_digit());
    let total = said.match_indices('/').map(|(at, _)| at).find(|&at| is_total(at));
    let end =
        [said.find(". "), said.find(" - "), said.find([':', '(', ';', '–', '—']), total].into_iter().flatten().min().unwrap_or(said.len());
    LeadingIds::read(&said[..end].replace('#', " "))
}

/// `C` in `#C, the bar`; also `+1` and `p1`, which no list holds.
fn first_id(said: &str) -> &str {
    let said = said.trim_start_matches('#');
    let end = said.find(|c: char| c.is_whitespace() || ",;/)]*_`\">".contains(c)).unwrap_or(said.len());
    said[..end].trim_end_matches(['.', ':', '!', '?'])
}

/// Whether `said` holds steps and no other word, not even a remark between brackets.
fn is_only_steps(said: &str) -> bool {
    let after_first = || said.split_once(first_id(said)).map_or("", |(_, rest)| rest);
    !said.contains('(') && (LeadingIds::read(&said.replace('#', " ")).is_whole || !has_words(after_first()))
}

/// Whether `text` holds more than what closes a sentence or a mark: `PATH#C?` asks, and `PATH#C ❌` says no.
fn has_words(text: &str) -> bool {
    text.contains(|c: char| !c.is_whitespace() && !".!,;*_`>)]".contains(c))
}

/// What follows the place a link leads to in its file, `#L12`, or how the forge shows it, `?plain=1`.
fn after_place(after: &str) -> &str {
    let line = after.strip_prefix('#').map(|part| (first_id(part), part)).filter(|(id, _)| is_line(id));
    if let Some((id, part)) = line {
        return part.strip_prefix(id).unwrap_or(part);
    }
    let query = after.strip_prefix('?').and_then(|query| query.split_once('='));
    query.map_or(after, |(_, value)| value.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || "/_-.%&=".contains(c)))
}

/// `L12` or `L12-L20`: a link to lines of the file, not to a step.
fn is_line(part: &str) -> bool {
    part.strip_prefix('L').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH: &str = "docs/plans/export-plan.md";
    const MR: &str = "https://gitlab.com/acme/widgets/-/merge_requests/42";
    const FILES: &str = "https://gitlab.com/acme/widgets/-/blob";

    fn plan(path: &str, steps: &str) -> Plan {
        Plan::parse(path, &format!("## Steps\n\n{steps}")).unwrap()
    }

    fn lettered() -> Vec<Plan> {
        vec![plan(PATH, "- [ ] **A. Job.**\n- [ ] **B. Rows.**\n- [ ] **C. Bar.**\n- [ ] **D. Link.**\n")]
    }

    /// What `description` links in `plans`: the steps with a space between them, `` for the plan alone and `-` for nothing.
    fn linked(plans: &[Plan], description: &str) -> String {
        let id = |plan: usize, claim: &Claim| plans[plan].steps[claim.step].id.to_string();
        let steps = |link: LinkedPlan| link.claims.iter().map(|claim| id(link.plan, claim)).collect::<Vec<_>>().join(" ");
        PlanLinks::new(plans, std::iter::empty()).read(description, MR).map_or("-".to_owned(), steps)
    }

    #[test]
    fn a_plan_line_links_its_steps_however_it_is_marked() {
        let on_c = [
            format!("Plan: {PATH}#C"),
            format!("Adds the bar.\nPlan: {PATH}#C.\nMore words."),
            format!("**Plan:** `{PATH}#C`"),
            format!("- **Plan**: [the plan]({FILES}/main/{PATH}#C)"),
            format!("Plan: {FILES}/feat/x/{PATH}?ref_type=heads#C"),
            format!("Plan: {PATH}#C: A progress bar"),
            format!("Plan: {PATH}#C A progress bar"),
            format!("Plan: {PATH}#C, after step B"),
            format!("Plan: {PATH}#c"),
            format!("Follow-up of step A of {PATH}.\n\nPlan: {PATH}#C\n\n{PATH}#B"),
        ];
        for description in on_c {
            assert_eq!(linked(&lettered(), &description), "C", "{description}");
        }
        for list in [
            format!("{PATH}#B, C"),
            format!("{PATH}#B and #C"),
            format!("{PATH}#B/C"),
            format!("{PATH}#B, C - the rows"),
            format!("{PATH}#B, C; after A"),
            format!("{PATH}#B\nPlan: {PATH}#C"),
        ] {
            assert_eq!(linked(&lettered(), &format!("Plan: {list}")), "B C", "{list}");
        }
    }

    #[test]
    fn a_plan_is_linked_whatever_the_case_of_its_extension() {
        let plans = vec![plan("docs/plans/EXPORT.MD", "- [ ] **A. Job.**\n- [ ] **B. Rows.**\n")];
        assert_eq!(linked(&plans, "Plan: docs/plans/EXPORT.MD#B"), "B");
        assert_eq!(linked(&plans, "Ends. Then é.é and md."), "-");
    }

    #[test]
    fn a_first_sentence_that_is_only_the_link_of_a_step_links_it() {
        let link = format!("[the plan]({FILES}/feat/x/{PATH})");
        let on_c = [
            format!("{PATH}#C"),
            format!("\n[{PATH}]({FILES}/main/{PATH}#C).\n\nIt adds a bar."),
            format!("[step C]({FILES}/main/{PATH}#C)"),
            format!("Step C of {PATH}. It adds a bar."),
            format!("Step C of {link}."),
            format!("step C of `{PATH}`"),
            format!("Step C of {FILES}/main/{PATH}#L12"),
            format!("Step C of [the plan]({FILES}/main/{PATH}?ref_type=heads#L12-L20)."),
            format!("Step C of {FILES}/main/{PATH}?plain=1."),
        ];
        for description in on_c {
            assert_eq!(linked(&lettered(), &description), "C", "{description}");
        }
        assert_eq!(linked(&lettered(), &format!("Steps B and C of {PATH}")), "B C");
    }

    #[test]
    fn prose_that_names_a_step_names_only_the_plan() {
        let prose = [
            "Depends on PATH#B",
            "Blocked by step B of PATH",
            "Does not do step B of PATH",
            "Follows step A, does step B of PATH",
            "See PATH#B",
            "Unlike PATH#A, PATH#B streams.",
            "Step B of PATH comes later.",
            "Step B of PATH\nmust merge first.",
            "This change depends on\nPATH#B",
            "This change waits. It depends on PATH#B",
            "PATH#B (must merge first)",
            "PATH#B: comes later",
            "Depends on:\n\nPATH#B",
            "Depends on:\n- PATH#B",
            "- Step B of PATH",
            "1. PATH#B",
            "> Plan: PATH#B",
            "> PATH#B",
            "```\nPlan: PATH#B\n```\nPATH",
            "Plan: PATH, not step B",
            "Plan: PATH (blocked by step B)",
            "Plan: PATH, closes #B",
            "Plan: after PATH#B",
            "Next plan: PATH#B",
            "Step B or C of PATH",
            "See PATH\n\nStep C comes next.",
            "## Depends on\n\nPATH#B",
            "Depends on\n=====\nPATH#B",
            "**Depends on:**\n\nPATH#B",
            "Depends on the following.\n\nPATH#B",
            "[WIP] Depends on [the rows](PATH#B)",
            "[Depends on the rows](PATH#B)",
            "* [ ] Wait for [the rows](PATH#B)",
            "* PATH#B",
            "PATH#B?",
            "    PATH#B",
            "Step B of PATH?",
            "Step B of PATH(blocked)",
            "Step B of PATH,not-done",
            "Step B of PATH#C",
            "PATH#B ❌",
            "An example:\n\n    Plan: PATH#B",
            "Fixes it. <!-- template\nPlan: PATH#B\n-->\nPATH",
        ];
        for said in prose {
            assert_eq!(linked(&lettered(), &said.replace("PATH", PATH)), "", "{said}");
        }
        assert_eq!(linked(&lettered(), &format!("<!-- Plan: {PATH}#C -->")), "-");
    }

    #[test]
    fn a_file_that_only_ends_like_the_plan_is_another_file() {
        for start in ["gitlab.com/acme/gadgets/-/blob/main/", "acme/gadgets:", "gadgets/", &format!("{FILES}/main/archive/2024/")] {
            assert_eq!(linked(&lettered(), &format!("Plan: {start}{PATH}#A")), "-", "{start}");
        }
    }

    #[test]
    fn a_step_goes_by_its_id_even_when_it_reads_as_a_line_or_a_decision() {
        let plans =
            [plan(PATH, "- [ ] **D. Rows.**\n- [ ] **L. Links.**\n- [ ] **L2. Lines.**\n\n## Decisions\n\n- **D1. CSV only.** Why.\n")];
        for (part, step) in [("L2", "L2"), ("L12", ""), ("L3-L9", ""), ("D1", ""), ("D", "D"), ("c-progress-bar", "")] {
            assert_eq!(linked(&plans, &format!("Plan: {PATH}#{part}")), step, "{part}");
        }
    }

    #[test]
    fn a_part_the_plan_lists_is_linked_even_when_it_reads_as_a_line() {
        let plans = [plan(PATH, "- [ ] **K. Rows.**\n- [ ] **L. Links.**\n  - [ ] L1. The reader.\n")];
        for (part, step) in [("L1", "L"), ("L2", ""), ("L1-L9", "")] {
            assert_eq!(linked(&plans, &format!("Plan: {PATH}#{part}")), step, "{part}");
        }
    }

    #[test]
    fn a_step_with_no_letter_goes_by_its_number_and_a_range_names_none() {
        let plans = [plan(PATH, "- [ ] One\n- [ ] Two\n- [ ] Three\n\n## Follow-ups\n\n- [ ] Later\n")];
        for (said, step) in [
            ("Plan: PATH#+1", "+1"),
            ("PATH#+1", "+1"),
            ("Plan: PATH#2/3", "2"),
            ("Step 2/3 of PATH", "2"),
            ("Steps 2-3 of PATH", ""),
            ("Plan: PATH#2 / 3", "2"),
        ] {
            assert_eq!(linked(&plans, &said.replace("PATH", PATH)), step, "{said}");
        }
    }

    #[test]
    fn a_step_followed_by_any_letter_or_dash_is_read_to_its_end() {
        let plans = [plan(PATH, "- [ ] **A1. One.**\n- [ ] **10. Ten.**\n")];
        for (said, step) in [("A1–A3", ""), ("10–14", ""), ("10…", ""), ("é", ""), ("A1é", ""), ("A1 — the rows", "A1")] {
            assert_eq!(linked(&plans, &format!("Plan: {PATH}#{said}")), step, "{said}");
        }
    }

    #[test]
    fn a_range_of_slices_names_no_step() {
        let plans = [plan(PATH, "- [ ] **A1. One.**\n- [ ] **A2. Two.**\n- [ ] **A3. Three.**\n")];
        assert_eq!(linked(&plans, &format!("Plan: {PATH}#A1-A3")), "");
    }

    #[test]
    fn a_remark_or_a_block_of_code_around_a_plan_line_adds_no_step() {
        for said in
            ["Plan: PATH#C, D (B must merge first)", "- ```\n  Plan: PATH#B\n  ```\n\nPlan: PATH#C, D", "Plan: [ ] PATH#A\nPlan: PATH#C, D"]
        {
            assert_eq!(linked(&lettered(), &said.replace("PATH", PATH)), "C D", "{said}");
        }
    }

    #[test]
    fn a_part_claims_no_more_of_its_step_unless_the_whole_step_is_linked_too() {
        let claims = |said: &str| PlanLinks::new(&lettered(), std::iter::empty()).read(&said.replace("PATH", PATH), MR).unwrap().claims;
        assert_eq!(claims("Plan: PATH#A1"), [Claim { step: 0, share: Share::Parts(vec![]) }]);
        assert_eq!(claims("Plan: PATH#A1, A"), [Claim { step: 0, share: Share::Whole }]);
    }

    #[test]
    fn the_steps_of_one_plan_only_are_linked() {
        let plans = [plan("docs/plans/a.md", "- [ ] **A. a.**"), plan("docs/plans/b.md", "- [ ] **B. b.**\n- [ ] **C. c.**")];
        assert_eq!(
            linked(&plans, "Plan: docs/plans/a.md\nPlan: docs/plans/b.md#B\nPlan: docs/plans/a.md#A\nPlan: docs/plans/b.md#C"),
            "B C"
        );
    }

    #[test]
    fn links_past_a_few_are_not_read() {
        let plan_lines = format!("Plan: {PATH}#Z\n").repeat(MOST_LINKS);
        assert_eq!(linked(&lettered(), &format!("{plan_lines}Plan: {PATH}#C")), "");
    }

    proptest::proptest! {
        #[test]
        fn no_description_makes_reading_fail(
            text in "(Plan: |docs/plans/export-plan\\.md|#|#C|#A1|#10|–|—| step |Steps | of | and |B|é|🙂|/|2/5|\\. |:|\\*|,|\n|L12|\\?|\\(|\\)|\\[|\\]\\(|https://gitlab\\.com/acme/widgets/-/blob/|main/|`|>|\\+1)*"
        ) {
            linked(&lettered(), &text);
            linked(&[plan(PATH, "- [ ] **A1. One.**\n- [ ] **B1. Two.**\n- [ ] **10. Ten.**\n")], &text);
        }
    }
}

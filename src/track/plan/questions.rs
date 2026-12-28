//! What holds a step though no step of the plan does, and the items of `## Open questions` it names.
use super::lines::{self, Item, Line};
use super::step::{Titled, without_brackets};
use crate::agent::shortened;
use serde::Serialize;
use std::collections::BTreeSet;

const MOST_QUESTIONS: usize = 100;
/// The room of one question: every step it holds has its own copy.
const TITLE_CHARS: usize = 200;
const TEXT_CHARS: usize = 2_000;
/// A blocker that names more questions than this keeps the words of the plan alone.
const MOST_NAMED: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Blocker {
    /// The words of the plan.
    #[serde(rename = "blocked_by")]
    pub(crate) words: String,
    /// What those words name; empty when they say anything else too, or name one the plan does not have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) open_questions: Vec<OpenQuestion>,
}

impl Blocker {
    /// The titles of its questions, else the words of the plan.
    pub(crate) fn title(&self) -> String {
        if self.open_questions.is_empty() {
            return self.words.clone();
        }
        self.open_questions.iter().map(|question| question.title.as_str()).collect::<Vec<_>>().join(", ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct OpenQuestion {
    pub(crate) number: usize,
    pub(crate) title: String,
    /// All of it, its title too.
    pub(crate) text: String,
}

pub(super) struct OpenQuestions(Vec<OpenQuestion>);

impl OpenQuestions {
    /// Of the items of `section`, by the numbers the plan writes when each has its own, else by their places.
    pub(super) fn read(section: &[Line<'_>]) -> Self {
        let items: Vec<Item<'_>> = lines::items(section).into_iter().take(MOST_QUESTIONS).collect();
        let written: BTreeSet<usize> = items.iter().filter_map(|item| item.number).collect();
        let is_numbered = written.len() == items.len();
        let number = |at: usize, item: &Item<'_>| item.number.filter(|_| is_numbered).unwrap_or(at + 1);
        Self(items.iter().enumerate().map(|(at, item)| question(number(at, item), item)).collect())
    }

    pub(super) fn blocker(&self, words: String) -> Blocker {
        let named = numbers_in(&words);
        let found: Vec<OpenQuestion> = self.0.iter().filter(|question| named.contains(&question.number)).cloned().collect();
        let has_all = found.len() == named.len();
        Blocker { words, open_questions: if has_all { found } else { vec![] } }
    }
}

fn question(number: usize, item: &Item<'_>) -> OpenQuestion {
    let text = item.blocks().into_iter().map(|block| block.text).collect::<Vec<_>>().join("\n");
    let title = Titled::read(text.lines().next().unwrap_or_default()).title;
    let title = title.split_inclusive("? ").next().unwrap_or_default().trim().trim_end_matches(['.', ':']);
    OpenQuestion { number, title: shortened(title, TITLE_CHARS), text: shortened(&text.replace("**", ""), TEXT_CHARS) }
}

/// `open questions 1 and 2` gives 1 and 2; nothing when `words` say anything else, or name too many.
fn numbers_in(words: &str) -> BTreeSet<usize> {
    let words = without_brackets(words).to_lowercase();
    let mut words = words
        .split(|c: char| c.is_whitespace() || ",&*_`".contains(c))
        .filter(|word| !["", "the", "open", "and"].contains(word))
        .map(|word| word.trim_start_matches('#'));
    if !words.next().is_some_and(|word| ["question", "questions"].contains(&word)) {
        return BTreeSet::new();
    }
    let numbers: Option<BTreeSet<usize>> = words.map(|word| word.parse().ok()).collect();
    numbers.filter(|numbers| numbers.len() <= MOST_NAMED).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use crate::track::Stage;
    use crate::track::fixture::plan_track;

    const QUESTIONS: &str = "1. **Who pays.** Finance or us?\n   We ask in March.\n2. Which day do we send it? Monday, or Friday.";

    /// What holds the step A that says `blocker`, and the numbers of the questions its story shows.
    fn blocked_by(blocker: &str, questions: &str) -> (String, Vec<usize>) {
        let track = plan_track(&format!("## Steps\n- [ ] **A. Send it.** Blocked by {blocker}.\n\n## Open questions\n\n{questions}\n"));
        let step = &track.steps[0];
        assert_eq!(step.stage, Stage::Blocked);
        (track.reason(step), step.open_questions().iter().map(|question| question.number).collect())
    }

    #[test]
    fn a_step_blocked_by_an_open_question_goes_by_its_title() {
        assert_eq!(blocked_by("open question 1", QUESTIONS), ("Who pays".to_owned(), vec![1]));
        assert_eq!(blocked_by("the open question #2 (the day)", QUESTIONS), ("Which day do we send it?".to_owned(), vec![2]));
        assert_eq!(blocked_by("questions 1 and 2", QUESTIONS), ("Who pays, Which day do we send it?".to_owned(), vec![1, 2]));
    }

    #[test]
    fn a_blocker_that_says_more_or_names_no_question_keeps_the_words_of_the_plan() {
        for words in ["open question 3", "open question 1 and the quota", "the open questions", "open questions 1 and 9", "1 question"] {
            assert_eq!(blocked_by(words, QUESTIONS), (words.to_owned(), vec![]));
        }
        assert_eq!(blocked_by("open question 1", ""), ("open question 1".to_owned(), vec![]));
    }

    #[test]
    fn questions_go_by_their_own_numbers_else_by_their_place() {
        assert_eq!(blocked_by("open question 2", "2. **The day.**\n3. **The hour.**").0, "The day");
        assert_eq!(blocked_by("open question 2", "1. **The day.**\n1. **The hour.**").0, "The hour");
        assert_eq!(blocked_by("open question 2", "- **The day.**\n- **The hour.**").0, "The hour");
    }

    #[test]
    fn a_question_keeps_all_its_text() {
        let track = plan_track(&format!("## Steps\n- [ ] **A. x.** Blocked by open question 1.\n\n## Open questions\n\n{QUESTIONS}\n"));
        assert_eq!(track.steps[0].open_questions()[0].text, "Who pays. Finance or us? We ask in March.");
    }
}

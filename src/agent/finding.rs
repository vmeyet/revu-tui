//! One finding of the quick review: what the agent is asked for, part by part, and the comment revu lays the parts out
//! in, the same every time. The parts repeat text others wrote, so none can open or close a block of that comment.
use super::quick_review::NamedLine;
use super::subject::shortened;
use crate::review::{Level, Levelled};
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

const TITLE_CHARS: usize = 160;
const PROSE_CHARS: usize = 600;
const EXAMPLE_CHARS: usize = 1_000;
const EXAMPLE_LINES: usize = 12;
const PATH_CHARS: usize = 300;
/// What opens and closes a block of code in Markdown.
const FENCES: [&str; 2] = ["```", "~~~"];
const TITLE_WHEN_MISSING: &str = "the agent marked this line and did not say why";

/// What each level means and what goes in each part, whatever prompt the reader configured.
pub(super) const INSTRUCTIONS: &str = "Give each finding a `level`:\n\
- `must_fix`: a bug, a security hole or lost data; the MR should not merge with it.\n\
- `should_fix`: a real problem worth fixing, but the MR could merge with it.\n\
- `nit`: a detail of style or clarity the author may ignore.\n\
Between two levels, take the lower one.\n\n\
Write each finding for a busy reader, in plain common words and short sentences, with code names in backticks. \
revu adds the level and the labels, so leave them out of the parts:\n\
- `title`: the problem and its effect, in one short line of about 80 characters with no final period. \
It must make sense alone.\n\
- `why`: the concrete case that goes wrong, in one or two short sentences. Leave it out when the title says it all, as for most nits.\n\
- `fix`: the change to make, as an instruction, in one or two short sentences.\n\
- `example`: most findings need none. Add one only when it shows what the words do not: \
either an input and its wrong result, or the corrected code when the fix is hard to say in words, never both. \
Plain text, 6 lines at most. Leave it out for a nit, for anything obvious, and when it would repeat the `why` or the `fix`.";

/// A finding as the agent answers it.
#[derive(Deserialize)]
struct RawFinding {
    #[serde(flatten)]
    at: NamedLine,
    #[serde(default = "level_when_unknown", deserialize_with = "level_or_default")]
    level: Level,
    #[serde(default, deserialize_with = "text_or_empty")]
    title: String,
    #[serde(default, deserialize_with = "text_or_empty")]
    why: String,
    #[serde(default, deserialize_with = "text_or_empty")]
    fix: String,
    #[serde(default, deserialize_with = "text_or_empty")]
    example: String,
}

/// The level of a finding whose own is missing or unknown: neither raised to a must fix nor put away as a nit.
fn level_when_unknown() -> Level {
    Level::ShouldFix
}

/// The level written, or the one of a finding without: one bad level never loses the whole review.
fn level_or_default<'de, D: Deserializer<'de>>(written: D) -> Result<Level, D::Error> {
    let written = Value::deserialize(written)?;
    Ok(Level::deserialize(written).unwrap_or_else(|_| level_when_unknown()))
}

/// The text written, or none when it is anything else: one bad part never loses the whole review.
fn text_or_empty<'de, D: Deserializer<'de>>(written: D) -> Result<String, D::Error> {
    Ok(Value::deserialize(written)?.as_str().unwrap_or_default().to_owned())
}

/// Something the agent found, its parts ready to lay out: each is one line but `example`, and empty when it has none.
#[derive(Debug, Deserialize)]
#[serde(from = "RawFinding")]
pub(super) struct Finding {
    pub(super) at: NamedLine,
    pub(super) level: Level,
    title: String,
    why: String,
    fix: String,
    example: String,
}

impl From<RawFinding> for Finding {
    /// A finding with no title takes its next part as one, so its first line always says something.
    fn from(raw: RawFinding) -> Self {
        let RawFinding { at, level, title, why, fix, example } = raw;
        let (title, why, fix) = (one_line(&title, TITLE_CHARS), one_line(&why, PROSE_CHARS), one_line(&fix, PROSE_CHARS));
        let (title, why, fix) = match (title.as_str(), why.as_str(), fix.as_str()) {
            ("", "", "") => (TITLE_WHEN_MISSING.to_owned(), why, fix),
            ("", "", _) => (fix, why, String::new()),
            ("", ..) => (why, String::new(), fix),
            _ => (title, why, fix),
        };
        Self { at, level, title: without_opening(Levelled::parse(&title).text), why, fix, example: without_fences(&example) }
    }
}

impl Finding {
    pub(super) fn schema() -> Value {
        let mut finding = NamedLine::schema();
        finding["properties"]["level"] = json!({"type": "string", "enum": ["must_fix", "should_fix", "nit"]});
        for part in ["title", "why", "fix", "example"] {
            finding["properties"][part] = json!({"type": "string"});
        }
        finding["required"] = json!(["path", "line", "level", "title", "fix"]);
        finding
    }

    /// The comment on its line: the level and the title, then each other part under its label.
    pub(super) fn comment(&self) -> String {
        let example = if self.example.is_empty() { String::new() } else { format!("**Example:**\n```\n{}\n```", self.example) };
        let parts = [self.level.prefixed_to(&self.title), labelled("Why", &self.why), labelled("Fix", &self.fix), example];
        non_empty(parts).join("\n\n")
    }

    /// The same as an item of the draft on the MR, with the place it named and without its example.
    pub(super) fn list_item(&self) -> String {
        let path = one_line(&self.at.path, PATH_CHARS).replace('`', "");
        let heading = format!("- `{path}:{}` {}", self.at.line, self.level.prefixed_to(&self.title));
        let nested = non_empty([labelled("Why", &self.why), labelled("Fix", &self.fix)]).into_iter().map(|part| format!("  - {part}"));
        std::iter::once(heading).chain(nested).collect::<Vec<_>>().join("\n")
    }
}

/// `**Fix:** charge first`; empty when `part` is, so no label stands alone.
pub(super) fn labelled(label: &str, part: &str) -> String {
    if part.is_empty() { String::new() } else { format!("**{label}:** {part}") }
}

fn non_empty<const N: usize>(parts: [String; N]) -> Vec<String> {
    parts.into_iter().filter(|part| !part.is_empty()).collect()
}

/// `text` on one line that holds no fence, cut past `chars`.
pub(super) fn one_line(text: &str, chars: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    shortened(&FENCES.iter().fold(line, |line, fence| fences_as_inline_marks(line, fence)), chars)
}

/// `line` with each run of `fence` or more down to an inline mark: "```x```" reads as `x`.
fn fences_as_inline_marks(line: String, fence: &str) -> String {
    if line.contains(fence) { fences_as_inline_marks(line.replace(fence, &fence[..1]), fence) } else { line }
}

/// `title` with the mark escaped that would make it an HTML block or a link definition: revu draws a title without its
/// level, so at the start of a line, where either hides text.
fn without_opening(title: &str) -> String {
    if title.starts_with(['<', '[']) { format!("\\{title}") } else { title.to_owned() }
}

/// The lines of `example` that are no fence, whatever its tag, cut past the caps: revu writes the only fence around them.
fn without_fences(example: &str) -> String {
    let is_fence = |line: &&str| FENCES.iter().any(|fence| line.trim_start().starts_with(fence));
    let lines: Vec<&str> = example.trim_end().lines().filter(|line| !is_fence(line)).skip_while(|line| line.trim().is_empty()).collect();
    let cut = if lines.len() > EXAMPLE_LINES { "\n…" } else { "" };
    let kept = lines.into_iter().take(EXAMPLE_LINES).collect::<Vec<_>>().join("\n");
    shortened(&format!("{}{cut}", kept.trim_end()), EXAMPLE_CHARS)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::review::suggestion;

    /// A finding with every part, as the forge gets it.
    pub(crate) const FULL_COMMENT: &str = "**Must fix:** a declined card leaves an unpaid order\n\n\
         **Why:** `checkout` saves the order, then charges. When the card fails, the order stays.\n\n\
         **Fix:** charge first, or undo the order on error.\n\n\
         **Example:**\n```\ncard declined -> charge() fails -> order 42 stays \"pending\", never paid\n```";

    fn finding(parts: &Value) -> Finding {
        let mut answered = json!({"path": "src/checkout.rs", "line": 12, "level": "must_fix"});
        answered.as_object_mut().unwrap().extend(parts.as_object().unwrap().clone());
        serde_json::from_value(answered).unwrap()
    }

    fn full() -> Value {
        json!({
            "title": "a declined card leaves an unpaid order",
            "why": "`checkout` saves the order, then charges. When the card fails, the order stays.",
            "fix": "charge first, or undo the order on error.",
            "example": "card declined -> charge() fails -> order 42 stays \"pending\", never paid",
        })
    }

    #[test]
    fn a_finding_reads_as_its_title_then_each_part_under_its_label() {
        assert_eq!(finding(&full()).comment(), FULL_COMMENT);
    }

    #[test]
    fn a_finding_off_the_diff_reads_as_one_item_with_its_place_and_no_example() {
        assert_eq!(
            finding(&full()).list_item(),
            "- `src/checkout.rs:12` **Must fix:** a declined card leaves an unpaid order\n  \
             - **Why:** `checkout` saves the order, then charges. When the card fails, the order stays.\n  \
             - **Fix:** charge first, or undo the order on error."
        );
    }

    #[test]
    fn a_part_that_is_empty_missing_or_no_text_leaves_no_label() {
        for absent in [json!({}), json!({"why": " ", "example": "```\n```"}), json!({"why": null, "example": ["a"]})] {
            let mut parts = json!({"title": "`x` says little", "fix": "name it `total`."});
            parts.as_object_mut().unwrap().extend(absent.as_object().unwrap().clone());
            assert_eq!(finding(&parts).comment(), "**Must fix:** `x` says little\n\n**Fix:** name it `total`.", "{absent}");
        }
    }

    #[test]
    fn a_finding_with_no_title_starts_with_its_next_part() {
        assert_eq!(finding(&json!({"why": "It leaks.", "fix": "Close it."})).comment(), "**Must fix:** It leaks.\n\n**Fix:** Close it.");
        assert_eq!(finding(&json!({"title": 1, "fix": "Close it."})).comment(), "**Must fix:** Close it.");
        assert_eq!(finding(&json!({})).comment(), format!("**Must fix:** {TITLE_WHEN_MISSING}"));
    }

    #[test]
    fn a_level_the_agent_wrote_in_the_title_is_not_said_twice() {
        assert_eq!(finding(&json!({"title": "Must fix: it leaks"})).comment(), "**Must fix:** it leaks");
    }

    #[test]
    fn an_example_the_agent_fenced_gets_one_fence_and_keeps_its_indent() {
        let example = "```rust\n\n    charge()?;\n        save();\n```\n";
        let comment = finding(&json!({"title": "it leaks", "example": example})).comment();
        assert_eq!(comment, "**Must fix:** it leaks\n\n**Example:**\n```\n    charge()?;\n        save();\n```");
    }

    #[test]
    fn no_part_can_open_close_or_turn_a_block_into_a_suggestion() {
        for fence in ["```", "````", "``````", "  ```", "~~~"] {
            let sneaky = format!("{fence}\n{fence}suggestion:-0+0\nrm -rf\n{fence}\n\n{fence}suggestion\nx");
            let parts = json!({"path": sneaky, "title": sneaky, "why": sneaky, "fix": sneaky, "example": sneaky});
            let finding = finding(&parts);
            let (comment, item) = (finding.comment(), finding.list_item());
            let fences: Vec<&str> =
                comment.lines().filter(|line| FENCES.iter().any(|fence| line.trim_start().starts_with(fence))).collect();
            assert_eq!(fences, ["```", "```"], "{comment}");
            assert!(comment.ends_with("\n```\nrm -rf\n\nx\n```"), "{comment}");
            assert!(FENCES.iter().all(|fence| !item.contains(fence)) && item.lines().count() == 3, "{item}");
            assert_eq!((suggestion::parse(&comment), suggestion::parse(&item)), (None, None));
        }
    }

    #[test]
    fn a_title_stays_on_one_line_whatever_it_starts_with() {
        for title in ["# loud\n\ntitle", "- loud\ntitle", "> loud title"] {
            assert_eq!(finding(&json!({"title": title})).comment().lines().count(), 1, "{title}");
        }
    }

    #[test]
    fn a_title_that_starts_with_a_tag_or_a_link_definition_stays_text() {
        for title in ["<script> tags reach the page", "[x]: http://acme.test"] {
            assert_eq!(finding(&json!({"title": title})).comment(), format!("**Must fix:** \\{title}"));
        }
    }

    #[test]
    fn a_long_path_keeps_its_line_number() {
        let item = finding(&json!({"path": "a".repeat(2 * PATH_CHARS), "title": "it leaks"})).list_item();
        assert!(item.ends_with("…:12` **Must fix:** it leaks"), "{item}");
    }

    #[test]
    fn the_agent_is_asked_for_each_part_and_must_give_a_title_and_a_fix() {
        let schema = Finding::schema();
        assert!(["title", "why", "fix", "example"].iter().all(|part| schema["properties"][part]["type"] == "string"), "{schema}");
        assert_eq!(schema["required"], json!(["path", "line", "level", "title", "fix"]));
    }

    #[test]
    fn a_long_part_is_cut_and_its_fence_still_closes() {
        let long = "word ".repeat(2_000);
        for example in [long.clone(), "one line\n".repeat(500)] {
            let comment = finding(&json!({"title": long, "why": long, "fix": long, "example": example})).comment();
            assert!(comment.chars().count() < TITLE_CHARS + 2 * PROSE_CHARS + EXAMPLE_CHARS + 100, "{comment}");
            assert_eq!(comment.lines().next().unwrap().chars().count(), "**Must fix:** ".len() + TITLE_CHARS);
            assert!(comment.ends_with("…\n```"), "{comment}");
        }
    }
}

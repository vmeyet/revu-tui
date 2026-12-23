//! What an MR and a stack of them are called, read from their titles.
use crate::forge::QueueMr;

/// Conventional-commit kinds shown as a chip in front of the title.
const KINDS: [&str; 12] = ["feat", "fix", "docs", "refactor", "test", "chore", "perf", "ci", "build", "style", "tech", "revert"];

/// A title without its conventional-commit head.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Title<'a, T> {
    pub(crate) kind: Option<&'a str>,
    pub(crate) text: T,
}

/// `feat(notion): sync users` is `feat` and `sync users`; a draft prefix goes, since the row's
/// `D` already says it. A title in no known shape comes back whole.
pub(crate) fn conventional(title: &str) -> Title<'_, &str> {
    let title = ["Draft: ", "draft: ", "WIP: "].iter().find_map(|p| title.strip_prefix(p)).unwrap_or(title).trim_start();
    let Some((head, rest)) = title.split_once(':') else { return Title { kind: None, text: title } };
    let kind = head.split('(').next().unwrap_or(head).trim_end_matches('!');
    let well_formed = head.ends_with(')') == head.contains('(') && !head.contains(' ');
    match KINDS.iter().find(|k| **k == kind) {
        Some(known) if well_formed && !rest.trim().is_empty() => Title { kind: Some(known), text: rest.trim_start() },
        _ => Title { kind: None, text: title },
    }
}

/// What a stack is about: the words its titles share when they share two or more, else the
/// base MR's title. The kind chip shows when every MR has the same one.
pub(crate) fn of_stack<'m>(mrs: &[&'m QueueMr]) -> Title<'m, String> {
    let parts: Vec<Title<'_, &str>> = mrs.iter().map(|mr| conventional(&mr.title)).collect();
    let kind = parts.first().and_then(|part| part.kind).filter(|kind| parts.iter().all(|other| other.kind == Some(*kind)));
    let words: Vec<Vec<&str>> = parts.iter().map(|part| part.text.split_whitespace().collect()).collect();
    let shared = words.first().map_or(0, |first| (0..first.len()).take_while(|&i| words.iter().all(|w| w.get(i) == first.get(i))).count());
    let text = match (shared, words.first()) {
        (2.., Some(first)) => first[..shared].join(" "),
        _ => parts.first().map_or_else(String::new, |part| part.text.to_owned()),
    };
    Title { kind, text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::fixture::mr;

    #[test]
    fn a_conventional_title_splits_into_its_kind_and_the_rest() {
        let cases = [
            ("feat(notion): sync users", Some("feat"), "sync users"),
            ("fix: stop the leak", Some("fix"), "stop the leak"),
            ("feat!: drop v1", Some("feat"), "drop v1"),
            ("Draft: docs(agent): write it down", Some("docs"), "write it down"),
            ("tech(slack): batch pages", Some("tech"), "batch pages"),
            ("Update the README", None, "Update the README"),
            ("Draft: Update the README", None, "Update the README"),
            ("note: not a kind", None, "note: not a kind"),
            ("feat:", None, "feat:"),
            ("feat (spaced): nope", None, "feat (spaced): nope"),
        ];
        for (title, kind, text) in cases {
            assert_eq!(conventional(title), Title { kind, text }, "{title}");
        }
    }

    #[test]
    fn a_stack_is_named_by_the_words_its_titles_share_else_by_its_base() {
        let shared = titled(&["feat: read shared PDFs from the drive", "feat: read shared PDFs page by page"]);
        let refs: Vec<&QueueMr> = shared.iter().collect();
        assert_eq!(of_stack(&refs), Title { kind: Some("feat"), text: "read shared PDFs".to_owned() });
        let apart = titled(&["feat: store the page", "fix: label PDFs"]);
        let refs: Vec<&QueueMr> = apart.iter().collect();
        assert_eq!(
            of_stack(&refs),
            Title { kind: None, text: "store the page".to_owned() },
            "one shared word is not a name; mixed kinds show no chip"
        );
    }

    fn titled(titles: &[&str]) -> Vec<QueueMr> {
        titles.iter().map(|title| QueueMr { title: (*title).to_owned(), ..mr(1, "nina", "a", "main") }).collect()
    }
}

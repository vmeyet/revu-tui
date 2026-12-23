//! What an MR and a stack of them are called, read from their titles.
use crate::forge::QueueMr;

/// Conventional-commit kinds shown as a chip in front of the title.
const KINDS: [&str; 12] = ["feat", "fix", "docs", "refactor", "test", "chore", "perf", "ci", "build", "style", "tech", "revert"];

/// `feat(notion): sync users` is `feat` and `sync users`; a draft prefix goes, since the row's
/// `D` already says it. A title in no known shape comes back whole.
pub(crate) fn conventional(title: &str) -> (Option<&str>, &str) {
    let title = ["Draft: ", "draft: ", "WIP: "].iter().find_map(|p| title.strip_prefix(p)).unwrap_or(title).trim_start();
    let Some((head, rest)) = title.split_once(':') else { return (None, title) };
    let kind = head.split('(').next().unwrap_or(head).trim_end_matches('!');
    let well_formed = head.ends_with(')') == head.contains('(') && !head.contains(' ');
    match KINDS.iter().find(|k| **k == kind) {
        Some(known) if well_formed && !rest.trim().is_empty() => (Some(known), rest.trim_start()),
        _ => (None, title),
    }
}

/// What a stack is about: the words its titles share when they share two or more, else the
/// base MR's title. The kind chip shows when every MR has the same one.
pub(crate) fn of_stack<'m>(mrs: &[&'m QueueMr]) -> (Option<&'m str>, String) {
    let parts: Vec<(Option<&str>, &str)> = mrs.iter().map(|mr| conventional(&mr.title)).collect();
    let kind = parts.first().and_then(|(k, _)| *k).filter(|k| parts.iter().all(|(other, _)| *other == Some(*k)));
    let words: Vec<Vec<&str>> = parts.iter().map(|(_, rest)| rest.split_whitespace().collect()).collect();
    let shared = words.first().map_or(0, |first| (0..first.len()).take_while(|&i| words.iter().all(|w| w.get(i) == first.get(i))).count());
    let title = match (shared, words.first()) {
        (2.., Some(first)) => first[..shared].join(" "),
        _ => parts.first().map_or_else(String::new, |(_, rest)| (*rest).to_owned()),
    };
    (kind, title)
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
        for (title, kind, rest) in cases {
            assert_eq!(conventional(title), (kind, rest), "{title}");
        }
    }

    #[test]
    fn a_stack_is_named_by_the_words_its_titles_share_else_by_its_base() {
        let shared = titled(&["feat: read shared PDFs from the drive", "feat: read shared PDFs page by page"]);
        let refs: Vec<&QueueMr> = shared.iter().collect();
        assert_eq!(of_stack(&refs), (Some("feat"), "read shared PDFs".to_owned()));
        let apart = titled(&["feat: store the page", "fix: label PDFs"]);
        let refs: Vec<&QueueMr> = apart.iter().collect();
        assert_eq!(of_stack(&refs), (None, "store the page".to_owned()), "one shared word is not a name; mixed kinds show no chip");
    }

    fn titled(titles: &[&str]) -> Vec<QueueMr> {
        titles.iter().map(|title| QueueMr { title: (*title).to_owned(), ..mr(1, "nina", "a", "main") }).collect()
    }
}

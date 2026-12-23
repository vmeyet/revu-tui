//! The Markdown files an MR's description names, by their path or by a link to them on the forge.
use crate::mrref::is_url;
use crate::open::safe_path;
use std::path::Path;

/// What stands around a path or a link in Markdown, besides spaces.
const AROUND: &str = "()[]<>{}\"'`*,;|";
/// No file of a repository worth naming has a longer path, and the text comes from anyone.
const MOST_PATH_BYTES: usize = 256;
/// The end of a project's address in the link of one of its MRs, and what follows that address in the link of a file.
const PAGES: [(&str, &str); 2] = [("/-/merge_requests/", "/-/blob/"), ("/pull/", "/blob/")];

/// A path inside the repository, and what a `#` after it points at: a heading, a line, a step of a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NamedFile<'a> {
    pub(crate) path: &'a str,
    pub(crate) part: Option<&'a str>,
    /// A link says it, so the path may start with the end of a branch's name.
    pub(crate) is_link: bool,
}

impl<'a> NamedFile<'a> {
    fn new(word: &'a str, is_link: bool) -> Option<Self> {
        let (path, part) = word.split_once('#').map_or((word, None), |(path, part)| (path, Some(part)));
        let path = path.split('?').next().unwrap_or(path).trim_end_matches('.').trim_start_matches("./");
        let is_markdown = Path::new(path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
        (is_markdown && path.len() <= MOST_PATH_BYTES && safe_path(path).is_ok()).then_some(Self {
            path,
            part: part.map(|part| part.trim_end_matches(['.', '?', '!'])),
            is_link,
        })
    }
}

/// The Markdown files `text` names, in order. A link counts when it leads to a file of the project the MR at `mr_url` is
/// in; its branch is dropped, and one with a `/` in its name leaves its end before the path.
pub(crate) fn markdown_files_in<'a>(text: &'a str, mr_url: &str) -> impl Iterator<Item = NamedFile<'a>> {
    let blobs = PAGES.iter().find_map(|(mr, file)| Some(format!("{}{file}", mr_url.split_once(mr)?.0)));
    let words = text.split(|c: char| c.is_whitespace() || AROUND.contains(c));
    words.filter_map(move |word| {
        let linked = blobs.as_deref().and_then(|blobs| word.strip_prefix(blobs)?.split_once('/'));
        let linked = linked.and_then(|(_, path)| NamedFile::new(path.trim_end_matches(':'), true));
        let as_written = if is_url(word) { None } else { word.split(':').find(|part| part.contains(['/', '.'])) };
        linked.or_else(|| NamedFile::new(as_written?, false))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(text: &str, mr_url: &str) -> Vec<String> {
        let written = |file: NamedFile<'_>| file.part.map_or_else(|| file.path.to_owned(), |part| format!("{} at {part}", file.path));
        markdown_files_in(text, mr_url).map(written).collect()
    }

    const MR: &str = "https://gitlab.com/acme/widgets/-/merge_requests/42";

    #[test]
    fn a_file_is_named_as_text_code_or_a_relative_link() {
        let text = "Plan: docs/plans/export.md#C. See `docs/a.md`, plans/b.md:12 and [it](./docs/SPEC.md#limits).";
        assert_eq!(named(text, MR), ["docs/plans/export.md at C", "docs/a.md", "plans/b.md", "docs/SPEC.md at limits"]);
    }

    #[test]
    fn a_link_to_a_file_of_the_mrs_project_names_it_on_both_forges() {
        let gitlab = "Step C of [the plan](https://gitlab.com/acme/widgets/-/blob/main/docs/plans/export.md#C).";
        assert_eq!(named(gitlab, MR), ["docs/plans/export.md at C"]);
        let github = "[plan](https://github.com/acme/widgets/blob/0a1b/docs/plans/export.md?plain=1#L3)";
        assert_eq!(named(github, "https://github.com/acme/widgets/pull/42"), ["docs/plans/export.md at L3"]);
    }

    #[test]
    fn a_path_no_repository_would_have_names_nothing() {
        assert_eq!(named(&format!("{}plans/a.md", "a/".repeat(MOST_PATH_BYTES)), MR), [] as [&str; 0]);
    }

    #[test]
    fn a_link_to_another_project_or_out_of_the_repository_names_nothing() {
        let text = "https://gitlab.com/acme/gadgets/-/blob/main/plans/a.md https://acme.test/plans/b.md acme/gadgets:plans/f.md \
                    https://gitlab.com/acme/widgets/-/blob/main/../../plans/c.md ../plans/d.md /etc/plans/e.md";
        assert_eq!(named(text, MR), [] as [&str; 0]);
    }
}

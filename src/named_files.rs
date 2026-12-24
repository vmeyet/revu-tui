//! The Markdown files an MR's description names, by their path or by a link to them on the forge.
use crate::mrref::is_url;
use crate::open::safe_path;
use std::path::Path;

/// What stands around a path or a link in Markdown, besides spaces.
const AROUND: &str = "()[]<>{}\"'`*,;|";
/// No file of a repository worth naming has a longer path, and the text comes from anyone.
const MOST_PATH_BYTES: usize = 256;
/// No branch worth reading has more `/` in its name.
const MOST_BRANCH_PARTS: usize = 4;
/// The end of a project's address in the link of one of its MRs, and what follows that address in the link of a file.
const PAGES: [(&str, &str); 2] = [("/-/merge_requests/", "/-/blob/"), ("/pull/", "/blob/")];

/// A path inside the repository, and what a `#` after it points at: a heading, a line, a step of a plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NamedFile<'a> {
    pub(crate) path: &'a str,
    /// A link gives it, through a branch that may have a `/` in its name: `path` may then start with the end of that name.
    may_start_with_branch: bool,
}

impl<'a> NamedFile<'a> {
    fn new(word: &'a str) -> Option<Self> {
        let path = word.split(['#', '?']).next().unwrap_or(word).trim_end_matches('.').trim_start_matches("./");
        let is_markdown = Path::new(path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
        let is_named = is_markdown && path.len() <= MOST_PATH_BYTES && safe_path(path).is_ok();
        is_named.then_some(Self { path, may_start_with_branch: false })
    }

    /// From `feat/export/docs/plans/export.md`, what follows the address of the files in a link.
    fn linked(branch_and_path: &'a str) -> Option<Self> {
        let (branch, path) = branch_and_path.split_once('/')?;
        Some(Self { may_start_with_branch: !is_whole_ref(branch), ..Self::new(path.trim_end_matches(':'))? })
    }

    /// The paths it may have, the likeliest first.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        let may_be_cut = self.may_start_with_branch;
        let cut = move |path: &&'a str| path.split_once('/').filter(|_| may_be_cut).map(|(_, end)| end);
        std::iter::successors(Some(self.path), cut).take(MOST_BRANCH_PARTS)
    }
}

/// Branches nobody starts another name with: `stable` or `qa` are not here, as `stable/2.x` is a branch too.
const WHOLE_BRANCHES: [&str; 7] = ["main", "master", "develop", "dev", "next", "staging", "production"];

/// Whether `name` is all of a branch or a commit: git has no `main/x` beside `main`.
fn is_whole_ref(name: &str) -> bool {
    let is_commit = name.len() >= 7 && name.bytes().all(|digit| digit.is_ascii_hexdigit());
    is_commit || name == "HEAD" || WHOLE_BRANCHES.contains(&name)
}

/// Whether `text` may name a Markdown file, read much faster than the names themselves: most descriptions name none.
pub(crate) fn may_name_markdown(text: &str) -> bool {
    text.split('.').skip(1).any(|after| after.get(..2).is_some_and(|extension| extension.eq_ignore_ascii_case("md")))
}

/// The Markdown files `text` names, in order. A link counts when it leads to a file of the project the MR at `mr_url` is
/// in: see `NamedFile::paths`.
pub(crate) fn markdown_files_in<'a>(text: &'a str, mr_url: &str) -> impl Iterator<Item = NamedFile<'a>> {
    let blobs = PAGES.iter().find_map(|(mr, file)| Some(format!("{}{file}", mr_url.split_once(mr)?.0)));
    let words = text.split(|c: char| c.is_whitespace() || AROUND.contains(c));
    words.filter_map(move |word| {
        let linked = blobs.as_deref().and_then(|blobs| NamedFile::linked(word.strip_prefix(blobs)?));
        let as_written = if is_url(word) { None } else { word.split(':').find(|part| part.contains(['/', '.'])) };
        linked.or_else(|| NamedFile::new(as_written?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(text: &str, mr_url: &str) -> Vec<String> {
        markdown_files_in(text, mr_url).map(|file| file.path.to_owned()).collect()
    }

    const MR: &str = "https://gitlab.com/acme/widgets/-/merge_requests/42";

    #[test]
    fn a_file_is_named_as_text_code_or_a_relative_link() {
        let text = "Plan: docs/plans/export.md#C. See `docs/a.md`, plans/b.md:12 and [it](./docs/SPEC.md#limits).";
        assert_eq!(named(text, MR), ["docs/plans/export.md", "docs/a.md", "plans/b.md", "docs/SPEC.md"]);
    }

    #[test]
    fn a_link_to_a_file_of_the_mrs_project_names_it_on_both_forges() {
        let gitlab = "Step C of [the plan](https://gitlab.com/acme/widgets/-/blob/main/docs/plans/export.md#C).";
        assert_eq!(named(gitlab, MR), ["docs/plans/export.md"]);
        let github = "[plan](https://github.com/acme/widgets/blob/0a1b/docs/plans/export.md?plain=1#L3)";
        assert_eq!(named(github, "https://github.com/acme/widgets/pull/42"), ["docs/plans/export.md"]);
    }

    #[test]
    fn a_link_leaves_the_end_of_a_branch_with_a_slash_before_the_path_and_never_that_of_a_whole_one() {
        let paths = |through: &str| -> Vec<String> {
            let link = format!("https://gitlab.com/acme/widgets/-/blob/{through}/plans/a.md");
            markdown_files_in(&link, MR).flat_map(|file| file.paths()).map(str::to_owned).collect()
        };
        assert_eq!(paths("feat/export"), ["export/plans/a.md", "plans/a.md", "a.md"]);
        assert_eq!(paths("stable/2.x"), ["2.x/plans/a.md", "plans/a.md", "a.md"]);
        assert_eq!(paths(&"x/".repeat(40)).len(), 0, "an empty part");
        assert_eq!(paths(&format!("x{}", "/x".repeat(40))).len(), MOST_BRANCH_PARTS);
        for whole in ["main", "HEAD", "0a1b2c3d4e"] {
            assert_eq!(paths(&format!("{whole}/old")), ["old/plans/a.md"], "{whole}");
        }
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

    proptest::proptest! {
        #[test]
        fn a_text_that_names_a_file_is_never_passed_over(text in "(https://gitlab\\.com/acme/widgets/-/blob/main/|[a-c./:#?% ]|\\.(md|MD|mdx|markdown)){0,8}") {
            proptest::prop_assert!(markdown_files_in(&text, MR).next().is_none() || may_name_markdown(&text));
        }
    }
}

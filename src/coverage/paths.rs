//! Which file of the repository a report means: it names each file as the CI machine saw it.
use crate::forge::{NoCoverage, ProjectPath};
use std::collections::BTreeSet;

/// Where the file `filename` is in the repository, in a report whose `<source>` folders are `sources`; `None` when it is
/// a file outside it.
/// Only a full path into the checkout places a file: guessing from the end of a path, or from a relative folder, would
/// give what a report says of `packages/a/src/index.ts` to the `src/index.ts` of the diff.
/// A relative name fails unless the sources are one such folder: a report misread hides the lines it ran.
pub(super) fn place(checkout: &ProjectPath, sources: &[String], filename: &str) -> Result<Option<String>, NoCoverage> {
    if filename.starts_with('/') {
        return Ok(in_checkout(checkout, filename).and_then(|path| normalized(&path)));
    }
    let folders: BTreeSet<Option<String>> = sources.iter().map(|source| in_checkout(checkout, &format!("{source}/"))).collect();
    match folders.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(folder)] => Ok(normalized(&format!("{folder}/{filename}"))),
        _ => Err(NoCoverage::UnknownPaths),
    }
}

/// `"/builds/acme/widgets/src/a.rs"` gives `"src/a.rs"` for `acme/widgets`: a GitLab runner clones a project into a
/// folder named by its path, somewhere under a `builds` one.
fn in_checkout(checkout: &ProjectPath, path: &str) -> Option<String> {
    let (_, under_builds) = path.split_once("/builds/")?;
    let from_builds = format!("/{under_builds}");
    let (_, inside) = from_builds.split_once(&format!("/{checkout}/"))?;
    Some(inside.trim_end_matches('/').to_owned())
}

/// `path` without its `.` and `..`; `None` when it leaves the repository.
fn normalized(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = vec![];
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(sources: &[&str], filename: &str) -> Result<Option<String>, NoCoverage> {
        let sources: Vec<String> = sources.iter().map(|&source| source.to_owned()).collect();
        place(&"acme/widgets".into(), &sources, filename)
    }

    #[test]
    fn a_file_of_the_checkout_is_placed_from_the_repository_root() {
        let charge = || Ok(Some("src/charge.ts".to_owned()));
        assert_eq!(placed(&["/builds/acme/widgets/packages/pay"], "src/charge.ts"), Ok(Some("packages/pay/src/charge.ts".to_owned())));
        assert_eq!(placed(&["/builds/acme/widgets"], "src/charge.ts"), charge());
        assert_eq!(placed(&["/home/ci/builds/x1y2/0/acme/widgets/"], "./src/../src/charge.ts"), charge());
        assert_eq!(placed(&["/builds/acme/widgets", "/builds/acme/widgets/"], "src/charge.ts"), charge(), "one folder, twice");
        assert_eq!(placed(&["/app"], "/builds/acme/widgets/src/charge.ts"), charge());
    }

    #[test]
    fn a_full_path_that_leads_out_of_the_checkout_is_no_file_of_it() {
        assert_eq!(placed(&[], "/usr/lib/charge.ts"), Ok(None));
        assert_eq!(placed(&[], "/usr/share/vendor/acme/widgets/src/charge.ts"), Ok(None), "an installed copy of the project");
        assert_eq!(placed(&["/builds/acme/widgets"], "../gadgets/src/charge.ts"), Ok(None));
    }

    #[test]
    fn a_relative_name_is_never_guessed() {
        let two = ["/builds/acme/widgets/a", "/builds/acme/widgets/b"];
        for sources in [&[][..], &["."], &["src"], &["/app"], &["/builds/acme/widgets-old"], &two, &["/app", "/builds/acme/widgets"]] {
            assert_eq!(placed(sources, "src/charge.ts"), Err(NoCoverage::UnknownPaths), "{sources:?}");
        }
    }
}

//! Where a newer `revu` comes from, and whether the running one is already it.
use crate::cache::Cache;
use crate::changelog::Position;
use crate::forge::Sha;
use crate::version;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

/// Where `revu update` installs from.
pub(crate) const REPO: &str = "https://github.com/vmeyet/revu-tui";

/// The Homebrew formula `revu update` upgrades when brew installed the running binary.
pub(crate) const FORMULA: &str = "vmeyet/tap/revu";

/// cargo's build folder, kept in the cache between updates so only revu recompiles.
/// Hosts are the other names at the cache root and always hold a dot, so this one cannot collide.
const BUILD_FOLDER: &str = "cargo_target";

/// The newest commit of the repo: the one `install` builds.
pub(crate) fn latest() -> Result<Sha> {
    let listing = git(&["ls-remote", REPO, "HEAD"])?;
    let head = listing.split_whitespace().next().with_context(|| format!("{REPO} has no HEAD"))?;
    Sha::parse(head).with_context(|| format!("{REPO} answered {head:?} for HEAD, not a commit"))
}

/// Rebuilds and installs `commit` of the repo with cargo, reusing the dependencies built last time.
pub(crate) fn install(commit: &Sha) -> Result<()> {
    let build = Cache::shared().folder(BUILD_FOLDER)?;
    forget_revu(&build)?;
    let status = install_command(commit, &build).status().context("running cargo install")?;
    if !status.success() {
        bail!("cargo install failed");
    }
    Ok(())
}

/// Builds the commit that was checked, never a newer one pushed since, with the dependency versions its `Cargo.lock` pins.
fn install_command(commit: &Sha, build: &Path) -> Command {
    let mut command = Command::new("cargo");
    command.args(["install", "--git", REPO, "--rev", commit.as_str(), "--locked", "--force", "--target-dir"]).arg(build);
    command
}

/// Whether brew installed the running binary, so brew is the one to upgrade it.
pub(crate) fn installed_by_brew() -> bool {
    std::env::current_exe().and_then(std::fs::canonicalize).is_ok_and(|exe| is_in_brew_cellar(&exe))
}

fn is_in_brew_cellar(exe: &Path) -> bool {
    exe.components().any(|part| part.as_os_str() == "Cellar")
}

/// Upgrades the formula with brew, or reinstalls it when `force` asks to install the same version again.
pub(crate) fn brew(force: bool) -> Result<()> {
    let action = if force { "reinstall" } else { "upgrade" };
    let status = Command::new("brew").args([action, FORMULA]).status().context("running brew")?;
    if !status.success() {
        bail!("brew {action} {FORMULA} failed");
    }
    Ok(())
}

/// Lets the binary now installed print what is new past `had`: the running one only holds its own changelog.
pub(crate) fn show_news(had: Position) -> Result<()> {
    let installed = std::env::current_exe().context("finding the installed revu")?;
    Command::new(installed).args(news_args(had)).status().context("running the installed revu")?;
    Ok(())
}

fn news_args(had: Position) -> [String; 4] {
    ["news".to_owned(), "--after-update".to_owned(), "--since".to_owned(), had.to_string()]
}

/// cargo ties a `--git` build to the repo URL, never to the commit, so a kept build folder would
/// look fresh and reinstall the old binary with its old commit hash. Dropping revu's own
/// fingerprints recompiles revu and reruns `build.rs`; the dependencies stay built.
fn forget_revu(build: &Path) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(build.join("release").join(".fingerprint")) else { return Ok(()) };
    let prefix = concat!(env!("CARGO_PKG_NAME"), "-");
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(prefix) {
            std::fs::remove_dir_all(entry.path()).with_context(|| format!("removing {}", entry.path().display()))?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Install,
    UpToDate,
}

/// Only a commit we know we already run spares the rebuild.
pub(crate) fn decide(installed: &str, latest: &Sha, force: bool) -> Decision {
    let running = installed != version::UNKNOWN && latest.as_str() == installed;
    if running && !force { Decision::UpToDate } else { Decision::Install }
}

fn git(args: &[&str]) -> Result<String> {
    let output = Command::new("git").args(args).env("GIT_TERMINAL_PROMPT", "0").output().context("running git")?;
    if !output.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLED: &str = "9731436a0e7c4d1b2f3a4b5c6d7e8f9a0b1c2d3e";
    const NEWER: &str = "635cf1b0000000000000000000000000000000ff";

    #[test]
    fn forgetting_revu_drops_only_its_own_fingerprints() {
        let build = tempfile::tempdir().unwrap();
        let fingerprints = build.path().join("release").join(".fingerprint");
        for name in ["revu-3483aceb8f1a5a28", "revu-e613dd567bc7d97f", "serde-0123456789abcdef", "revulsion-0000000000000000"] {
            std::fs::create_dir_all(fingerprints.join(name)).unwrap();
        }
        forget_revu(build.path()).unwrap();
        let mut left: Vec<String> =
            std::fs::read_dir(&fingerprints).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["revulsion-0000000000000000", "serde-0123456789abcdef"]);
    }

    #[test]
    fn forgetting_revu_in_a_folder_never_built_is_fine() {
        let build = tempfile::tempdir().unwrap();
        forget_revu(&build.path().join("missing")).unwrap();
        forget_revu(build.path()).unwrap();
    }

    #[test]
    fn a_binary_in_the_brew_cellar_is_installed_by_brew() {
        assert!(is_in_brew_cellar(Path::new("/opt/homebrew/Cellar/revu/0.2.0/bin/revu")));
    }

    #[test]
    fn a_binary_built_by_cargo_is_not_installed_by_brew() {
        assert!(!is_in_brew_cellar(Path::new("/Users/nina/.cargo/bin/revu")));
    }

    #[test]
    fn the_installed_binary_is_asked_what_is_new_past_the_one_that_ran() {
        let had = "0.6.0+2".parse().unwrap();
        assert_eq!(news_args(had), ["news", "--after-update", "--since", "0.6.0+2"]);
        let cli = <crate::cli::Cli as clap::Parser>::try_parse_from(std::iter::once("revu".to_owned()).chain(news_args(had))).unwrap();
        assert!(matches!(cli.command, Some(crate::cli::Command::News(args)) if args.after_update && args.since == Some(had)));
    }

    fn sha(text: &str) -> Sha {
        Sha::parse(text).unwrap()
    }

    #[test]
    fn same_commit_needs_no_install() {
        assert_eq!(decide(INSTALLED, &sha(INSTALLED), false), Decision::UpToDate);
    }

    #[test]
    fn a_newer_commit_installs() {
        assert_eq!(decide(INSTALLED, &sha(NEWER), false), Decision::Install);
    }

    #[test]
    fn force_installs_over_the_same_commit() {
        assert_eq!(decide(INSTALLED, &sha(INSTALLED), true), Decision::Install);
    }

    #[test]
    fn a_build_without_git_history_installs() {
        assert_eq!(decide(version::UNKNOWN, &sha(NEWER), false), Decision::Install);
    }

    #[test]
    fn cargo_builds_the_checked_commit_with_its_locked_dependencies() {
        let command = install_command(&sha(NEWER), Path::new("/cache/cargo_target"));
        let words: Vec<_> = command.get_args().map(|word| word.to_string_lossy().into_owned()).collect();
        assert_eq!(words, ["install", "--git", REPO, "--rev", NEWER, "--locked", "--force", "--target-dir", "/cache/cargo_target"]);
    }
}

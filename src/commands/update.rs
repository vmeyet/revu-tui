use crate::changelog::Changelog;
use crate::cli::UpdateArgs;
use crate::render::{Style, Theme};
use crate::update::{self, Decision, FORMULA, REPO, decide};
use crate::version;
use anyhow::{Context, Result};

/// Rebuilds and installs `revu` when the repo moved past the running commit, or hands over to brew when brew installed it.
pub fn run(args: &UpdateArgs) -> Result<()> {
    let theme = Theme::detect();
    if update::installed_by_brew() {
        return upgrade_with_brew(theme, args.force);
    }
    let latest = update::latest().context("finding the latest commit to install")?;
    match decide(version::COMMIT, &latest, args.force) {
        Decision::UpToDate => println!("{} already up to date ({})", theme.paint("✓", Style::Ok), version::label()),
        Decision::Install => {
            println!("{} installing revu {} from {REPO}…", theme.paint("→", Style::Accent), latest.short());
            update::install(&latest)?;
            println!("{} updated, run `revu --version` to see it", theme.paint("✓", Style::Ok));
            show_news(theme);
        }
    }
    Ok(())
}

/// brew ships tagged releases only, so the latest commit says nothing about what brew would install.
fn upgrade_with_brew(theme: Theme, force: bool) -> Result<()> {
    println!("{} upgrading revu with brew ({FORMULA})…", theme.paint("→", Style::Accent));
    update::brew(force)?;
    println!("{} done, run `revu --version` to see it", theme.paint("✓", Style::Ok));
    show_news(theme);
    Ok(())
}

/// The update worked either way, so a changelog that cannot be shown only warns.
fn show_news(theme: Theme) {
    let shown = Changelog::embedded().and_then(|log| update::show_news(log.position()));
    if let Err(err) = shown {
        eprintln!("{} could not show what is new: {err}", theme.paint("!", Style::Warn));
    }
}

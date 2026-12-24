use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// `[tracks]`: where the plans that make tracks are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Tracks {
    /// The folder of the plan files, from the root of the repository.
    #[serde(default = "default_plans")]
    pub(crate) plans: String,
}

fn default_plans() -> String {
    "docs/plans".to_owned()
}

impl Default for Tracks {
    fn default() -> Self {
        Self { plans: default_plans() }
    }
}

impl Tracks {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn check(&self) -> Result<()> {
        let has_dot = self.plans.split('/').any(|part| part == ".");
        if has_dot || crate::open::safe_path(&self.plans).is_err() || self.plans.contains(char::is_control) {
            bail!("`tracks.plans` must be a folder inside the repository, such as `docs/plans`");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::config::Config;

    #[test]
    fn a_plans_folder_out_of_the_repository_fails_with_its_key() {
        for folder in ["../plans", "/etc", "docs/", ".", "./docs", "a\\nb"] {
            let file = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(file.path(), format!("[tracks]\nplans = \"{folder}\"\n")).unwrap();
            let refused = format!("{:#}", Config::load_from(file.path()).unwrap_err());
            assert!(refused.contains("tracks.plans"), "{refused}");
        }
    }
}

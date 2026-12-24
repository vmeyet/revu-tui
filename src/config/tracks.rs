use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// What `ai` holds for no AI at all.
const OFF: &str = "off";

/// `[tracks]`: where the plans that make tracks are, and what revu adds to them: its guesses, and the words of an AI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Tracks {
    /// The folder of the plan files, from the root of the repository.
    #[serde(default = "default_plans")]
    pub(crate) plans: String,
    /// Show the open MRs that probably do a step.
    #[serde(default = "default_guesses")]
    pub(crate) guesses: bool,
    /// The Claude model that writes a line on a track and on each of its steps, or `off`.
    #[serde(default = "default_ai")]
    pub(crate) ai: String,
}

fn default_plans() -> String {
    "docs/plans".to_owned()
}

fn default_guesses() -> bool {
    true
}

fn default_ai() -> String {
    "haiku".to_owned()
}

impl Default for Tracks {
    fn default() -> Self {
        Self { plans: default_plans(), guesses: default_guesses(), ai: default_ai() }
    }
}

impl Tracks {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// `None` when switched off.
    pub(crate) fn ai_model(&self) -> Option<&str> {
        Some(self.ai.as_str()).filter(|model| !model.eq_ignore_ascii_case(OFF))
    }

    pub(super) fn check(&self) -> Result<()> {
        let has_dot = self.plans.split('/').any(|part| part == ".");
        if has_dot || crate::open::safe_path(&self.plans).is_err() || self.plans.contains(char::is_control) {
            bail!("`tracks.plans` must be a folder inside the repository, such as `docs/plans`");
        }
        if self.ai.is_empty() || self.ai.contains(|c: char| c.is_whitespace() || c.is_control()) {
            bail!("`tracks.ai` must be the name of a Claude model, such as `haiku`, or `off`");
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

    #[test]
    fn the_ai_is_a_small_model_unless_the_config_names_another_or_none() {
        let model = |text: &str| toml::from_str::<Config>(text).unwrap().tracks.ai_model().map(str::to_owned);
        assert_eq!(model("").as_deref(), Some("haiku"));
        assert_eq!(model("[tracks]\nai = \"sonnet\"").as_deref(), Some("sonnet"));
        assert_eq!((model("[tracks]\nai = \"off\""), model("[tracks]\nai = \"Off\"")), (None, None));
    }

    #[test]
    fn a_model_that_is_not_one_word_fails_with_its_key() {
        for ai in ["", "haiku --tools Bash"] {
            let file = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(file.path(), format!("[tracks]\nai = \"{ai}\"\n")).unwrap();
            let refused = format!("{:#}", Config::load_from(file.path()).unwrap_err());
            assert!(refused.contains("tracks.ai"), "{refused}");
        }
    }
}

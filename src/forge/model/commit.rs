//! One commit of an MR, as the commit list shows it.
use super::Sha;
use chrono::{DateTime, Utc};

/// A commit of the MR's branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Commit {
    pub(crate) sha: Sha,
    /// What its diff compares against: the first parent of a merge commit, `None` for the root commit.
    pub(crate) parent: Option<Sha>,
    pub(crate) message: CommitMessage,
    /// The author's name as git holds it, not a username of the forge.
    pub(crate) author: String,
    pub(crate) authored_at: DateTime<Utc>,
}

/// A commit message cut where git cuts it: its first line, then the rest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommitMessage {
    pub(crate) title: String,
    /// Empty when the message is its title alone.
    pub(crate) description: String,
}

impl CommitMessage {
    pub(crate) fn parse(message: &str) -> Self {
        let message = message.trim();
        let (title, description) = message.split_once('\n').unwrap_or((message, ""));
        Self { title: title.trim_end().to_owned(), description: description.trim().to_owned() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_its_first_line_then_the_rest_without_the_blank_line_between() {
        let message = CommitMessage::parse("feat: count the widgets\n\nOne by one.\nNo widget is left out.\n");
        assert_eq!(message.title, "feat: count the widgets");
        assert_eq!(message.description, "One by one.\nNo widget is left out.");
    }

    #[test]
    fn a_message_of_one_line_has_no_description() {
        assert_eq!(CommitMessage::parse("fix: typo\n"), CommitMessage { title: "fix: typo".into(), description: String::new() });
    }
}

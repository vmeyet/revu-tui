//! Threads and their notes, suggestions, and my drafts not yet published.
use super::{HeldDraftId, NoteId, Position, Reaction, Sha, SuggestionId, ThreadId, User};
use crate::forge::Me;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// A thread as the forge holds it: its notes in order, the first one carrying where it hangs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Discussion {
    pub(crate) id: ThreadId,
    pub(crate) notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Note {
    pub(crate) id: NoteId,
    pub(crate) body: String,
    pub(crate) author: User,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
    /// Written by the forge itself: "added 2 commits", "approved this merge request".
    pub(crate) system: bool,
    pub(crate) resolvable: bool,
    pub(crate) resolved: bool,
    pub(crate) position: Option<Position>,
    /// The path of the file a note on a whole file is on; such a note has no `position`.
    #[serde(default)]
    pub(crate) file_path: Option<String>,
    /// The suggestions the forge can apply for us, by id; GitHub has none, its suggestions live in the text only.
    #[serde(default)]
    pub(crate) suggestions: Vec<Applicable>,
    /// The reactions on it, one entry per emoji that has any.
    #[serde(default)]
    pub(crate) reactions: Vec<Reaction>,
    /// The forge's GraphQL id for the note, which reacting needs: `gid://gitlab/DiffNote/…`, GitHub's node id.
    #[serde(default)]
    pub(crate) node: Option<String>,
    /// None on a note cached by a revu that did not read it yet: the next refresh brings it.
    #[serde(default)]
    pub(crate) kind: Option<NoteKind>,
    /// None on GitLab, which never says it, off the diff, and on a note cached by a revu that did not read it yet:
    /// `Note::lines_state_at` answers for all of them.
    #[serde(default)]
    pub(crate) lines: Option<NoteLines>,
}

/// Whether the lines a note covers on the head are still those it was written on, wherever a push moved them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoteLines {
    Current,
    Outdated,
}

impl Note {
    /// Whether I wrote it: only its author edits or deletes a note.
    pub(crate) fn written_by(&self, me: &Me) -> bool {
        me.is(&self.author.username)
    }

    /// What `lines` says, else what the position tells: GitLab moves it to each new head while its line is unchanged,
    /// and leaves it on the last head that had the line once it changed. `head` is the one read with the note.
    pub(crate) fn lines_state_at(&self, head: &Sha) -> NoteLines {
        let on_head = self.position.as_ref().is_some_and(|position| position.refs.head == *head);
        self.lines.unwrap_or(if on_head { NoteLines::Current } else { NoteLines::Outdated })
    }

    /// Note `id` of `kind`, written by nina, for tests.
    #[cfg(test)]
    pub(crate) fn fixture(id: u64, kind: Option<NoteKind>) -> Self {
        let at = DateTime::UNIX_EPOCH;
        Self {
            id: NoteId(id),
            body: "Looks good.".into(),
            author: User { id: 5, username: "nina".into(), name: "Nina".into() },
            created_at: at,
            updated_at: at,
            system: false,
            resolvable: kind == Some(NoteKind::Inline),
            resolved: false,
            position: None,
            file_path: None,
            suggestions: vec![],
            reactions: vec![],
            node: None,
            kind,
            lines: None,
        }
    }
}

/// What a published note is on its forge, which decides how its author changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum NoteKind {
    /// A comment of a thread on a line.
    Inline,
    /// A comment on the MR itself.
    General,
    /// The text of a whole review, on GitHub: the forge keeps it, so it is never deleted.
    Summary,
}

/// A suggestion to commit on the MR's branch: GitLab applies it by `id`; elsewhere the lines around
/// `line` of `path` are replaced by `text` (`above` lines before it, `below` after).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Suggestion {
    pub(crate) id: Option<SuggestionId>,
    pub(crate) path: String,
    /// The head `line` counts on: the one its thread was read at, which may not be the diff's.
    pub(crate) head: Sha,
    pub(crate) line: u32,
    pub(crate) above: u32,
    pub(crate) below: u32,
    pub(crate) text: String,
}

/// Where a forge reads which lines a suggestion replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SuggestionSpan {
    /// In the block's first line, `suggestion:-A+B`, counted from the line the note sits on.
    InBlock,
    /// On the note: the block replaces the lines it covers, and its first line says no span.
    LinesOfNote,
}

/// A suggestion the forge applies itself when asked by its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Applicable {
    pub(crate) id: SuggestionId,
    pub(crate) applied: bool,
    /// False once the lines moved under it or the MR closed.
    pub(crate) appliable: bool,
}

/// A note of mine the forge holds but has not published yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Draft {
    pub(crate) id: HeldDraftId,
    pub(crate) body: String,
    /// On a line; `None` on the MR itself or in a reply.
    pub(crate) position: Option<Position>,
    /// The thread it answers.
    pub(crate) reply_to: Option<ThreadId>,
    /// Publishing it also resolves the thread it answers.
    pub(crate) resolve: bool,
}

/// What a forge needs to hold a new draft, or to replace one whole.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct NewDraft {
    pub(crate) body: String,
    pub(crate) position: Option<Position>,
    pub(crate) reply_to: Option<ThreadId>,
    pub(crate) resolve: bool,
}

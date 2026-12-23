//! `S` and `d` in the thread pane, `M` in the review: a change others see, which waits for the reader's `y`.
use super::pane::Stop;
use super::{Action, App, EntryKind, Open};
use crate::forge::{AutoMerge, MergePlan, MrKey, Note, NoteLines, Side, Suggestion, SuggestionId, SuggestionSpan, ThreadId};
use crate::render::truncate;
use crate::review::suggestion;
use crossterm::event::{KeyCode, KeyEvent};

/// How much of a comment its question quotes, so the reader sees which one goes.
const QUOTED: usize = 28;

/// A change waiting for the reader's yes: nothing reaches the forge before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Confirm {
    /// The suggestion of a note, on the MR's branch.
    Apply { suggestion: Suggestion, branch: String },
    /// The MR `name` (`!42`) into `into`, only while its head is still `head`.
    Merge { key: MrKey, name: String, head: crate::forge::Sha, into: String, plan: MergePlan },
    /// The MR `name` merged into `into` by the forge once it allows it, only while its head is still `head`.
    AutoMerge { key: MrKey, name: String, head: crate::forge::Sha, into: String, plan: MergePlan },
    /// The auto-merge of the MR `name`, cancelled.
    CancelAutoMerge { key: MrKey, name: String },
    /// My published `note` of `thread`, off the forge for everyone who reads the MR.
    DeleteNote { key: MrKey, thread: ThreadId, note: Box<Note> },
}

impl Confirm {
    pub(crate) fn question(&self) -> String {
        match self {
            Confirm::Apply { suggestion, branch } => {
                format!("commit this suggestion to {} on {branch}? y commits · any other key cancels", suggestion.path)
            }
            Confirm::Merge { name, into, plan, .. } => {
                format!("merge {name} into {into} ({})? y merges · any other key cancels", plan_words(*plan))
            }
            Confirm::AutoMerge { name, into, plan, .. } => format!(
                "merge {name} into {into} once the forge allows it (checks still running, {})? y sets auto-merge · any other key cancels",
                plan_words(*plan)
            ),
            Confirm::CancelAutoMerge { name, .. } => {
                format!("cancel auto-merge of {name}? y cancels it · any other key keeps it")
            }
            Confirm::DeleteNote { note, .. } => {
                format!("delete your published comment \"{}\"? y deletes · any other key cancels", truncate(&note.body, QUOTED))
            }
        }
    }

    /// What the toast says when the reader answers anything but `y`.
    fn cancelled(&self) -> &'static str {
        match self {
            Confirm::Apply { .. } => "not applied",
            Confirm::Merge { .. } => "not merged",
            Confirm::AutoMerge { .. } => "auto-merge not set",
            Confirm::CancelAutoMerge { .. } => "auto-merge kept",
            Confirm::DeleteNote { .. } => "not deleted",
        }
    }
}

/// `squash, delete the branch`: how the forge will merge, as the question names it.
fn plan_words(plan: MergePlan) -> String {
    let branch = if plan.remove_branch { ", delete the branch" } else { "" };
    format!("{}{branch}", plan.method.word())
}

impl App {
    /// `S`: the note's suggestion, anchored where its thread is, waits for `y`.
    pub(super) fn apply_here(&mut self) {
        if self.refuses_to_apply() {
            return;
        }
        let Some(open) = &self.open else { return };
        match suggestion_here(open, self.stop_here(), self.hosts.kind_of(&open.key).suggestion_span()) {
            Ok(suggestion) => self.confirm = Some(Confirm::Apply { suggestion, branch: open.review.mr.source_branch.clone() }),
            Err(reason) => self.toast(reason),
        }
    }

    /// Says why the open MR takes no commit, when it is merged or closed.
    fn refuses_to_apply(&mut self) -> bool {
        let reason = self.finished_reason();
        if let Some(reason) = &reason {
            self.toast(format!("not applied: {reason}"));
        }
        reason.is_some()
    }

    /// The MR may have merged while the question was on screen.
    fn apply_confirmed(&mut self, suggestion: Suggestion, branch: String) -> Vec<Action> {
        if self.refuses_to_apply() {
            return vec![];
        }
        let Some(open) = &self.open else { return vec![] };
        vec![Action::Apply { key: open.key.clone(), branch, suggestion: Box::new(suggestion) }]
    }

    pub(super) fn handle_confirm_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(confirm) = self.confirm.take() else { return vec![] };
        if key.code != KeyCode::Char('y') {
            self.toast(confirm.cancelled());
            return vec![];
        }
        match confirm {
            Confirm::Apply { suggestion, branch } => self.apply_confirmed(suggestion, branch),
            Confirm::Merge { key, head, plan, .. } => vec![Action::Merge { key, head, plan }],
            Confirm::AutoMerge { key, head, plan, .. } => vec![Action::AutoMerge { key, change: AutoMerge::Set { head, plan } }],
            Confirm::CancelAutoMerge { key, .. } => vec![Action::AutoMerge { key, change: AutoMerge::Cancel }],
            Confirm::DeleteNote { key, thread, note } => vec![Action::DeleteNote { key, thread, note }],
        }
    }

    /// The branch moved: say so, and read the MR again so the diff shows the new commit.
    pub(super) fn applied(&mut self, branch: &str) -> Vec<Action> {
        self.toast(format!("suggestion committed on {branch}"));
        self.open.as_ref().map(|o| vec![Action::RefreshMr(o.key.clone())]).unwrap_or_default()
    }
}

/// The suggestion of the note at `stop`, the cursor's, or why there is none to apply.
fn suggestion_here(open: &Open, stop: Option<Stop>, span: SuggestionSpan) -> Result<Suggestion, &'static str> {
    let stop = stop.ok_or("open a thread first")?;
    let EntryKind::Note(index) = stop.kind else { return Err("a draft is not published yet: nothing to apply") };
    let thread = stop.thread.as_ref().and_then(|id| open.review.thread(id)).ok_or("open a thread first")?;
    let note = thread.notes.get(index).ok_or("open a thread first")?;
    let proposal = suggestion::parse(&note.body).ok_or("this note has no suggestion")?;
    let first = thread.first();
    let (Some(anchor), Some(position)) = (&thread.anchor, &first.position) else {
        return Err("this thread is on the MR, not on a line");
    };
    if anchor.side == Side::Old {
        return Err("this suggestion is on a removed line: nothing left to change");
    }
    if span == SuggestionSpan::LinesOfNote {
        check_lines_current(first)?;
    }
    let proposal = proposal.spanning(Some(position), span)?;
    let applicable = note_applicable(note)?;
    Ok(Suggestion {
        id: applicable,
        path: anchor.path.clone(),
        head: position.refs.head.clone(),
        line: anchor.line,
        above: proposal.above,
        below: proposal.below,
        text: proposal.text,
    })
}

fn check_lines_current(note: &Note) -> Result<(), &'static str> {
    match note.lines {
        Some(NoteLines::Current) => Ok(()),
        Some(NoteLines::Outdated) => Err("the lines of this suggestion changed: o opens it on the web"),
        None => Err("not known yet if these lines changed: try again once the MR is refreshed"),
    }
}

/// GitLab's own id for the suggestion when it lists one; it also says when it cannot apply.
fn note_applicable(note: &Note) -> Result<Option<SuggestionId>, &'static str> {
    match note.suggestions.first() {
        None => Ok(None),
        Some(s) if s.applied => Err("this suggestion is already applied"),
        Some(s) if !s.appliable => Err("the forge cannot apply this suggestion any more: the lines moved"),
        Some(s) => Ok(Some(s.id)),
    }
}

#[cfg(test)]
mod tests {
    use super::NoteLines;
    use crate::tui::app::test_support::*;

    #[test]
    fn big_s_asks_first_and_commits_only_on_y() {
        let body = "Nit:\n```suggestion:-0+0\n    let client = Client::default();\n```";
        let mut app = with_suggestion(body, json!([{"id": 77, "applied": false, "appliable": true}]));
        assert_eq!(press(&mut app, "S"), vec![]);
        let Some(Confirm::Apply { suggestion: asked, .. }) = app.confirm.clone() else { panic!("a question waits") };
        assert_eq!((asked.id, asked.path.as_str(), asked.line), (Some(crate::forge::SuggestionId(77)), "src/pay/charge.rs", 13));
        assert!(render(&mut app, 150, 20).contains("commit this suggestion to src/pay/charge.rs on feat/checkout?"));
        assert_eq!(press(&mut app, "n"), vec![], "any other key cancels");
        assert!(app.confirm.is_none());
        press(&mut app, "S");
        let actions = press(&mut app, "y");
        let [Action::Apply { branch, suggestion, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        let branch = branch.clone();
        assert_eq!((branch.as_str(), suggestion.text.as_str()), ("feat/checkout", "    let client = Client::default();\n"));
        app.apply(Incoming::Applied { key: mr_key(), branch });
        assert_eq!(app.take_actions(), vec![Action::RefreshMr(mr_key())], "the diff reads the new commit");
        assert!(app.live_toast().unwrap().text.contains("committed on feat/checkout"));
    }

    #[test]
    fn big_s_says_why_when_there_is_nothing_to_apply() {
        let mut plain = with_suggestion("Should this retry?", json!([]));
        press(&mut plain, "S");
        assert!(plain.confirm.is_none());
        assert_eq!(plain.live_toast().unwrap().text, "this note has no suggestion");
        let body = "```suggestion:-0+0\nx\n```";
        let mut done = with_suggestion(body, json!([{"id": 77, "applied": true, "appliable": false}]));
        press(&mut done, "S");
        assert_eq!(done.live_toast().unwrap().text, "this suggestion is already applied");
        let mut github = with_suggestion(body, json!([]));
        press(&mut github, "S");
        let Some(Confirm::Apply { suggestion, .. }) = &github.confirm else { panic!("a question waits") };
        assert_eq!(suggestion.id, None, "GitHub lists no id: revu builds the commit");
    }

    /// `S` on a GitHub note on added line 13, or from `start` to it, its block naming a span GitHub does not document.
    fn apply_on_github(start: Option<crate::forge::LineRef>, lines: Option<NoteLines>) -> App {
        let mut app = with_review();
        app.hosts = crate::forge::Hosts::one("github.com", Kind::GitHub);
        let mut thread = thread_on_line_13("aaa", 1);
        thread.notes[0].body = "```suggestion:-0+2\nx\n```".into();
        thread.notes[0].position.as_mut().unwrap().start = start;
        thread.notes[0].lines = lines;
        app.apply(Incoming::Discussions { key: mr_key(), discussions: vec![thread] });
        app.open_pane(Place::Line { file: 0, new: Some(13), old: None });
        app.focus = Focus::Side;
        press(&mut app, "S");
        app
    }

    #[test]
    fn on_github_a_suggestion_replaces_the_lines_its_note_covers() {
        let app = apply_on_github(Some(crate::forge::LineRef { old: None, new: Some(12) }), Some(NoteLines::Current));
        let Some(Confirm::Apply { suggestion, .. }) = &app.confirm else { panic!("a question waits") };
        assert_eq!((suggestion.line, suggestion.above, suggestion.below), (13, 1, 0));
    }

    #[test]
    fn a_suggestion_carries_the_head_its_thread_was_read_at_not_the_diffs() {
        let mut app = with_review();
        let mut thread = thread_on_line_13("aaa", 1);
        thread.notes[0].body = "```suggestion:-0+0\nx\n```".into();
        thread.notes[0].position.as_mut().unwrap().refs.head = "f00d".into();
        app.apply(Incoming::Discussions { key: mr_key(), discussions: vec![thread] });
        app.open_pane(Place::Line { file: 0, new: Some(13), old: None });
        app.focus = Focus::Side;
        press(&mut app, "S");
        let Some(Confirm::Apply { suggestion, .. }) = &app.confirm else { panic!("a question waits") };
        assert_eq!(suggestion.head, "f00d".into());
    }

    #[test]
    fn on_github_a_suggestion_starting_on_a_removed_line_is_left_to_the_web() {
        let app = apply_on_github(Some(crate::forge::LineRef { old: Some(13), new: None }), Some(NoteLines::Current));
        assert_eq!((toast(&app), app.confirm.is_none()), ("this suggestion starts on a removed line: o opens it on the web", true));
    }

    #[test]
    fn on_github_a_suggestion_whose_lines_are_not_known_on_the_head_is_refused() {
        let changed = "the lines of this suggestion changed: o opens it on the web";
        let unread = "not known yet if these lines changed: try again once the MR is refreshed";
        for (lines, why) in [(Some(NoteLines::Outdated), changed), (None, unread)] {
            let app = apply_on_github(Some(crate::forge::LineRef { old: None, new: Some(12) }), lines);
            assert_eq!((toast(&app), app.confirm.is_none()), (why, true));
        }
    }

    #[test]
    fn on_github_a_span_typed_in_a_one_line_note_is_left_to_the_web() {
        let app = apply_on_github(None, Some(NoteLines::Current));
        let why = "this suggestion names lines its comment does not cover: o opens it on the web";
        assert_eq!((toast(&app), app.confirm.is_none()), (why, true));
    }
}

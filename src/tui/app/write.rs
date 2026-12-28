//! Everything that changes the MR: drafts, the publish modal, resolving, approving, merging, draft or ready.
use super::selection::SelectedBy;
use super::{Action, App, EntryKind, Failure, Input, MrKey, Open, SelectionStart};
use crate::act::{self, Act, Pane};
use crate::forge::{Approval, ApprovalChange, HeldDraftId, Position, ReviewKind, ThreadId};
use crate::review::suggestion::{self, Prefilled};
use crate::review::{Draft, LineAt, LocalDraftId, Row, position};
use crossterm::event::{KeyCode, KeyEvent};

/// The publish modal: the cursor walks the drafts and ends on the publish row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Publish {
    /// A row of `Review::drafts_by_level`, not an index into `Review::drafts`; past the last one, the publish row.
    pub(crate) selected: usize,
    pub(crate) approve: bool,
    /// Sent, waiting for GitLab: keys are ignored until it answers.
    pub(crate) busy: bool,
}

impl App {
    pub(super) fn handle_write_key(&mut self, key: KeyEvent) -> Option<Vec<Action>> {
        let selecting = self.open.as_ref().is_some_and(|o| o.select_from.is_some());
        let act = act::act_in(Pane::Diff, key)?;
        self.did(act);
        let actions = match act {
            Act::Comment => self.comment_here(),
            Act::CommentOld => self.comment_old_side(),
            Act::Select => {
                self.start_select();
                vec![]
            }
            Act::Editor => self.compose_in_editor(),
            Act::Resolve => self.toggle_resolved(),
            Act::Suggest => self.compose_suggestion(),
            Act::Approve => self.toggle_approval(),
            Act::Merge => self.merge_here(),
            Act::Ready => self.toggle_draft(),
            Act::Publish => self.publish_drafts(),
            Act::Back if selecting => {
                self.drop_select();
                vec![]
            }
            Act::CopyLink if selecting => {
                let text = self.open.as_ref().map(Open::selected_text).unwrap_or_default();
                self.drop_select();
                vec![Action::Copy { text, done: "copied".into() }]
            }
            _ => {
                self.did_nothing();
                return None;
            }
        };
        Some(actions)
    }

    fn comment_here(&mut self) -> Vec<Action> {
        match self.position_here() {
            Some(position) => self.open_input(Input::Comment { position: Box::new(position) }, ""),
            None => self.toast("move onto a line first"),
        }
        vec![]
    }

    /// `C` on a changed pair: the note goes on the removed line instead of the added one.
    fn comment_old_side(&mut self) -> Vec<Action> {
        let place = self.open.as_ref().filter(|o| o.select_from.is_none()).and_then(|open| match open.row() {
            Some(&Row::Pair { file, hunk, removed, .. }) => position::for_line(&open.review, LineAt { file, hunk, index: removed }),
            _ => None,
        });
        match place {
            Some(position) => self.open_input(Input::Comment { position: Box::new(position) }, ""),
            None => self.toast("C comments on the old side of a changed pair"),
        }
        vec![]
    }

    fn start_select(&mut self) {
        let Some(open) = &self.open else { return };
        if open.row().and_then(Row::line).is_none() {
            self.toast("move onto a line first");
            return;
        }
        let start = SelectionStart { row: open.selected, by: SelectedBy::Reader };
        self.update_open(|open| Open { select_from: Some(start), ..open });
    }

    pub(super) fn drop_select(&mut self) {
        self.update_open(|open| Open { select_from: None, ..open });
    }

    /// The position for a note here: the cursor's line, or the `V` range around it.
    pub(super) fn position_here(&self) -> Option<Position> {
        let open = self.open.as_ref()?;
        let lines = open.selected_lines();
        position::for_selection(&open.review, *lines.first()?, *lines.last()?)
    }

    /// My draft under the cursor of the pane, or of the diff on a thread row.
    pub(super) fn draft_here(&self) -> Option<usize> {
        match self.stop_here()?.kind {
            EntryKind::Draft(index) => Some(index),
            EntryKind::Note(_) => None,
        }
    }

    pub(super) fn delete_draft(&mut self, index: usize) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(draft) = open.review.drafts.get(index) else { return vec![] };
        let delete = draft.id.map(|id| Action::DeleteDraft { key: open.key.clone(), id, held: Box::new(draft.clone()) });
        self.update_open(|open| {
            open.with_drafts_changed(|drafts| drafts.into_iter().enumerate().filter(|(i, _)| *i != index).map(|(_, d)| d).collect())
        });
        if let Some(publish) = &self.publish {
            self.publish = Some(Publish { selected: publish.selected.min(self.draft_count()), ..publish.clone() });
        }
        delete.into_iter().collect()
    }

    pub(super) fn edit_draft_here(&mut self) -> bool {
        let Some(index) = self.draft_here() else { return false };
        self.edit_draft(index)
    }

    fn edit_draft(&mut self, index: usize) -> bool {
        let Some(draft) = self.open.as_ref().and_then(|o| o.review.drafts.get(index)) else { return false };
        let Some(id) = draft.draft_id() else { return false };
        let input = Input::EditDraft { draft: id };
        let body = if self.is_unsent(&input) { String::new() } else { draft.body.clone() };
        self.open_input(input, &body);
        self.rest_pane_on(id);
        true
    }

    /// `E` in the pane: my draft under the cursor in the editor, else a reply to the thread.
    pub(super) fn compose_draft_here(&self) -> Vec<Action> {
        let Some(open) = self.open.as_ref() else { return vec![] };
        if let Some(draft) = self.draft_here().map(|index| &open.review.drafts[index])
            && let Some(id) = draft.draft_id()
        {
            return vec![Action::Compose { input: Input::EditDraft { draft: id }, draft: draft.body.clone() }];
        }
        match self.stop_here().and_then(|stop| stop.thread) {
            Some(thread) => vec![Action::Compose { input: Input::Reply { thread }, draft: String::new() }],
            None => vec![],
        }
    }

    /// A new thread on the line under the cursor, or why there is none.
    fn new_thread_here(&mut self) -> Option<Input> {
        let Some(position) = self.position_here() else {
            self.toast("move onto a line first");
            return None;
        };
        Some(Input::Comment { position: Box::new(position) })
    }

    /// `E`: a new thread on the line under the cursor, written in the editor.
    fn compose_in_editor(&mut self) -> Vec<Action> {
        let Some(input) = self.new_thread_here() else { return vec![] };
        vec![Action::Compose { input, draft: String::new() }]
    }

    /// `s`: the box opens with a suggestion block for the selected lines, or a toast says why none can replace them.
    fn compose_suggestion(&mut self) -> Vec<Action> {
        match self.prefilled_here() {
            Ok(Prefilled { position, body }) => {
                self.drop_select();
                self.open_input(Input::Comment { position: Box::new(position) }, &body);
            }
            Err(why) => self.toast(why),
        }
        vec![]
    }

    fn prefilled_here(&self) -> Result<Prefilled, &'static str> {
        let open = self.open.as_ref().ok_or("move onto a line first")?;
        let lines = open.selected_lines();
        if lines.is_empty() {
            return Err("move onto a line first");
        }
        suggestion::prefill(&open.review, &lines, self.hosts.kind_of(&open.key).suggestion_span())
    }

    pub(super) fn toggle_approval(&self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let change = if open.review.mr.approvals.user_has_approved { ApprovalChange::Unapprove } else { ApprovalChange::Approve };
        vec![Action::Approve { key: open.key.clone(), change }]
    }

    /// Why `A` is refused on the open MR: it is merged or closed, or the forge says I may not approve it and I have no
    /// approval to take back.
    pub(super) fn approval_refusal(&self) -> Option<String> {
        let approvals = &self.open.as_ref()?.review.mr.approvals;
        let refused = !approvals.user_can_approve && !approvals.user_has_approved;
        let not_mine_to_give = || refused.then(|| "it is yours, or its approval rules leave you out".to_owned());
        self.finished_reason().or_else(not_mine_to_give).map(|reason| format!("cannot approve: {reason}"))
    }

    pub(super) fn draft_count(&self) -> usize {
        self.open.as_ref().map_or(0, |o| o.review.drafts.len())
    }

    /// The MR's drafts the forge does not hold yet, whatever shows over the MR.
    pub(crate) fn unsaved_drafts(&self) -> usize {
        self.open.as_ref().map_or(0, |o| o.mr_layer().review.drafts.iter().filter(|d| d.id.is_none()).count())
    }

    /// `P`: the publish modal on a forge; on a local diff, which has none, the drafts go to the agent session.
    pub(super) fn publish_drafts(&mut self) -> Vec<Action> {
        if self.is_local() {
            return self.send_drafts();
        }
        self.open_publish();
        vec![]
    }

    pub(super) fn open_publish(&mut self) {
        if self.draft_count() == 0 {
            self.toast("no drafts");
            return;
        }
        self.publish = Some(Publish::default());
    }

    pub(super) fn handle_publish_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(publish) = self.publish.clone() else { return vec![] };
        if publish.busy {
            return vec![];
        }
        let listed = self.open.as_ref().map(|open| open.review.drafts_by_level()).unwrap_or_default();
        let (last, picked) = (listed.len(), listed.get(publish.selected).map(|(index, _)| *index));
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.publish = None,
            KeyCode::Char('j') | KeyCode::Down => self.publish = Some(Publish { selected: (publish.selected + 1).min(last), ..publish }),
            KeyCode::Char('k') | KeyCode::Up => self.publish = Some(Publish { selected: publish.selected.saturating_sub(1), ..publish }),
            KeyCode::Char('a') => match self.finished_reason() {
                Some(reason) => self.warn(format!("cannot approve: {reason}")),
                None => self.publish = Some(Publish { approve: !publish.approve, ..publish }),
            },
            KeyCode::Char('d') => return picked.map(|index| self.delete_draft(index)).unwrap_or_default(),
            KeyCode::Char('m') => return picked.map(|index| self.move_to_the_mr(index)).unwrap_or_default(),
            KeyCode::Char('e') => {
                if let Some(index) = picked {
                    self.publish = None;
                    self.edit_draft(index);
                }
            }
            KeyCode::Char('p') | KeyCode::Enter => return self.publish_now(),
            _ => {}
        }
        vec![]
    }

    /// A draft whose line is gone becomes a note on the MR: the forge draft is replaced by a fresh one.
    fn move_to_the_mr(&mut self, index: usize) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(draft) = open.review.drafts.get(index).filter(|d| d.anchor().is_some()).cloned() else { return vec![] };
        let key = open.key.clone();
        let delete = draft.id.map(|id| Action::DeleteDraft { key: key.clone(), id, held: Box::new(draft.clone()) });
        let moved = draft.on_the_mr().with_local_id(self.new_local_id());
        let save = Action::SaveDraft { key, draft: Box::new(moved.clone()) };
        self.update_open(|open| open.with_draft_replaced(index, moved));
        delete.into_iter().chain([save]).collect()
    }

    fn publish_now(&mut self) -> Vec<Action> {
        let (Some(open), Some(publish)) = (&self.open, &self.publish) else { return vec![] };
        if self.unsaved_drafts() > 0 {
            self.warn("some drafts are not saved yet · r to retry");
            return vec![];
        }
        if let Some(why) = self.publish_blocked(&open.key) {
            self.warn(why);
            return vec![];
        }
        let stranded = open.review.stranded();
        let mut shown = open.review.drafts_by_level().into_iter().enumerate();
        if let Some((row, (_, draft))) = shown.find(|(_, (index, _))| stranded.contains(index)) {
            let place = draft.anchor().map(|a| format!("{}:{}", a.path.rsplit('/').next().unwrap_or(&a.path), a.line));
            self.publish = Some(Publish { selected: row, ..publish.clone() });
            self.warn(format!("the line of the draft on {} left the diff · m moves it to the MR", place.unwrap_or_default()));
            return vec![];
        }
        let kind = if publish.approve && !self.is_finished() { ReviewKind::Approve } else { ReviewKind::Comment };
        let action = Action::Publish { key: open.key.clone(), kind, count: open.review.drafts.len() };
        self.publish = Some(Publish { busy: true, ..publish.clone() });
        vec![action]
    }

    /// Drafts GitLab does not hold yet, posted again; a post that already landed is skipped by the backend.
    pub(super) fn retry_unsaved(&self) -> Vec<Action> {
        let Some(open) = self.open.as_ref().map(Open::mr_layer) else { return vec![] };
        open.review
            .drafts
            .iter()
            .filter(|d| d.id.is_none())
            .map(|draft| Action::SaveDraft { key: open.key.clone(), draft: Box::new(draft.clone()) })
            .collect()
    }

    pub(super) fn reply_here(&mut self) {
        let Some(thread) = self.stop_here().and_then(|stop| stop.thread) else {
            self.toast("r and c reply to a thread; c on a line starts a new one");
            return;
        };
        self.open_input(Input::Reply { thread }, "");
    }

    /// The thread `R` acts on: the pane's or the thread row's, else the first open one on the cursor's line.
    fn thread_to_resolve(&self) -> Option<ThreadId> {
        let open = self.open.as_ref()?;
        if self.focus == super::Focus::Side || matches!(open.row(), Some(Row::Thread { .. })) {
            return self.stop_here()?.thread;
        }
        let place = open.review.place_of(open.row()?)?;
        let listed = open.review.conversations(&place);
        listed.into_iter().find_map(|c| c.thread)
    }

    /// Flipped on screen at once; GitLab's refusal flips it back.
    pub(super) fn toggle_resolved(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(thread) = self.thread_to_resolve().and_then(|id| open.review.thread(&id).cloned()) else {
            self.toast("no thread here");
            return vec![];
        };
        if !thread.resolvable {
            self.toast("this thread cannot be resolved");
            return vec![];
        }
        let resolved = !thread.resolved;
        let action = Action::Resolve { key: open.key.clone(), thread: thread.id.clone(), resolved };
        self.update_open(|open| {
            if resolved { open.with_thread_resolved(&thread.id) } else { open.relaid(|review| review.with_resolved(&thread.id, false)) }
        });
        vec![action]
    }

    pub(super) fn new_local_id(&mut self) -> LocalDraftId {
        self.next_draft = self.next_draft.next();
        self.next_draft
    }

    /// The save's answer finds its draft by local id. A draft gone meanwhile, or held already under another id,
    /// is deleted from the forge so publishing never shows it; one edited meanwhile is updated there.
    /// Any other draft under the same id is the one the forge folded this note into: it goes.
    pub(super) fn apply_draft_saved(&mut self, key: &MrKey, sent: &Draft, id: HeldDraftId, body: &str) -> Vec<Action> {
        self.draft_write_answered(key);
        let Some(open) = self.open.as_ref().filter(|o| &o.key == key) else { return vec![] };
        let landed = Draft { local_id: None, ..sent.clone() }.held_as(id, body);
        let delete = vec![Action::DeleteDraft { key: key.clone(), id, held: Box::new(landed) }];
        let Some(draft) = open.review.drafts.iter().find(|d| d.local_id == sent.local_id) else { return delete };
        match draft.id {
            None => {}
            Some(held) if held == id => return vec![],
            Some(_) => return delete,
        }
        let saved = draft.clone().held_as(id, refolded(body, &sent.body, &draft.body));
        let held = Box::new(draft.clone().held_as(id, body));
        let update = (saved.body != body).then(|| Action::UpdateDraft { key: key.clone(), id, draft: Box::new(saved.clone()), held });
        self.update_open(|open| {
            open.with_drafts_changed(|drafts| {
                drafts
                    .into_iter()
                    .filter(|d| d.id != Some(id))
                    .map(|d| if d.local_id == sent.local_id { saved.clone() } else { d })
                    .collect()
            })
        });
        update.into_iter().collect()
    }

    pub(super) fn apply_published(&mut self, key: &MrKey, approval: &Approval, count: usize) {
        if self.open.as_ref().is_none_or(|o| &o.key != key) {
            return;
        }
        self.update_open(|open| open.with_drafts_changed(|_| vec![]));
        self.publish = None;
        self.poll.discussions_due = Some(self.now);
        let published = format!("published {count} comment{}", if count == 1 { "" } else { "s" });
        match approval {
            Approval::NotAsked => self.toast(published),
            Approval::Given => {
                self.toast(format!("{published} and approved"));
                self.set_approved(key, ApprovalChange::Approve);
            }
            Approval::Refused(why) => self.warn(format!("{published}, not approved: {why}")),
        }
        self.offer_next();
        let follow = self.reread(key);
        self.composed.extend(follow);
    }

    pub(super) fn apply_resolved(&mut self, key: &MrKey, thread: &ThreadId, resolved: bool) {
        if self.open.as_ref().is_none_or(|o| &o.key != key) {
            return;
        }
        self.update_open(|open| open.relaid(|review| review.with_resolved(thread, resolved)));
        if resolved {
            self.answer_mentions(key, thread);
        }
        let follow = self.reread(key);
        self.composed.extend(follow);
    }

    pub(super) fn set_approved(&mut self, key: &MrKey, change: ApprovalChange) {
        let me = self.me.on(key).clone();
        self.update_open_of(key, |open| open.relaid(|review| review.with_approved(change, &me)));
    }

    pub(super) fn apply_write_failure(&mut self, what: Failure, message: String) {
        match what {
            Failure::Draft { key } => {
                self.draft_write_answered(&key);
                self.warn(format!("draft not saved: {message} · r to retry"));
            }
            Failure::DraftUpdate { key, held, wanted } => {
                let warning = format!("draft not changed: {message} · your text waits in the box");
                self.draft_write_refused(&key, &held, Some(wanted), warning);
            }
            Failure::DraftDelete { key, held } => {
                self.draft_write_refused(&key, &held, None, format!("draft not deleted: {message} · it is back, d deletes it again"));
            }
            Failure::Publish { .. } => {
                if let Some(publish) = &self.publish {
                    self.publish = Some(Publish { busy: false, ..publish.clone() });
                }
                self.warn(format!("not published: {message}"));
            }
            Failure::Send => self.warn(format!("drafts not sent: {message}")),
            Failure::Resolve { key, thread, resolved } => {
                self.update_open_of(&key, |open| open.relaid(|review| review.with_resolved(&thread, !resolved)));
                self.warn(message);
            }
            Failure::DeleteNote { .. } => self.warn(format!("comment not deleted: {message}")),
            Failure::EditNote { key, thread, note } => {
                self.warn(format!("comment not changed: {message} · your text waits in the box"));
                self.reopen_input(&key, Input::EditNote { thread, note });
            }
            Failure::Post { key, to } => self.post_failed(&key, &to, &message),
            Failure::Approve { .. } => self.warn(message),
            Failure::Checks { key } => self.checks_failed(&key, message),
            Failure::Commits { key, head } => self.commits_failed(&key, &head, message),
            Failure::Coverage { key, head } => self.coverage_failed(&key, &head, &message),
            Failure::CommitDiff { key, sha } => self.commit_diff_failed(&key, &sha, &message),
            Failure::Prose { key, base, head, sides } => {
                self.settle_prose_read(&key, &base, &head, &sides, super::Texts::Failed(message));
            }
            Failure::Apply { .. } => self.warn(format!("not applied: {message}")),
            Failure::Merge => self.warn(format!("not merged: {message}")),
            Failure::ReadToMerge { read } => self.read_to_merge_failed(read, &message),
            Failure::AutoMerge { key } => {
                self.warn(format!("auto-merge not changed: {message}"));
                self.composed.push(Action::RefreshMr(key));
            }
            Failure::Mention => self.warn(format!("mention not marked done: {message}")),
            Failure::SetReadiness { .. } => self.warn(format!("not changed: {message}")),
            Failure::SetTitle { key } => self.warn(format!("title of {} not changed: {message}", self.hosts.reference(&key))),
            Failure::React { thread, index, emoji, change } => self.react_failed(&thread, index, emoji, change, &message),
            Failure::QuickReview { key } => {
                let follow = self.quick_review_failed(&key, message);
                self.composed.extend(follow);
            }
            Failure::Queue
            | Failure::QueuePart
            | Failure::Open { .. }
            | Failure::Poll { .. }
            | Failure::Local
            | Failure::Host
            | Failure::Triage { .. }
            | Failure::Ready => {
                self.warn(message);
            }
        }
    }
}

/// The text the forge should hold once the note sent as `sent` reads `now`: on GitHub a note on the PR itself
/// sits at the end of one shared review text, so only that tail changes.
fn refolded(held: &str, sent: &str, now: &str) -> String {
    match held.strip_suffix(sent) {
        Some(rest) => format!("{rest}{now}"),
        None => now.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    #[test]
    fn a_draft_the_forge_folds_into_one_it_already_holds_leaves_one_draft() {
        let mut app = with_review();
        let open = app.open.clone().unwrap();
        let sent = Draft::new(Destination::Mr, "Also: docs").with_local_id(LocalDraftId(2));
        let drafts = vec![Draft::new(Destination::Mr, "Two nits.").with_id(HeldDraftId(209)).with_local_id(LocalDraftId(1)), sent.clone()];
        app.open = Some(open.relaid(|review| review.with_drafts(drafts)));
        let follow = app.apply_draft_saved(&mr_key(), &sent, HeldDraftId(209), "Two nits.\n\nAlso: docs");
        let held: Vec<(Option<HeldDraftId>, &str)> =
            app.open.as_ref().unwrap().review.drafts.iter().map(|d| (d.id, d.body.as_str())).collect();
        assert_eq!(held, [(Some(HeldDraftId(209)), "Two nits.\n\nAlso: docs")], "an edit or a delete of it then keeps both texts");
        assert_eq!(follow, vec![]);
    }

    #[test]
    fn a_folded_draft_edited_while_its_save_ran_updates_only_its_own_text() {
        let mut app = with_review();
        let open = app.open.clone().unwrap();
        let sent = Draft::new(Destination::Mr, "Also: docs").with_local_id(LocalDraftId(2));
        let drafts = vec![
            Draft::new(Destination::Mr, "Two nits.").with_id(HeldDraftId(209)).with_local_id(LocalDraftId(1)),
            sent.clone().with_body("Also: docs, please"),
        ];
        app.open = Some(open.relaid(|review| review.with_drafts(drafts)));
        let follow = app.apply_draft_saved(&mr_key(), &sent, HeldDraftId(209), "Two nits.\n\nAlso: docs");
        let [Action::UpdateDraft { id: HeldDraftId(209), draft, .. }] = follow.as_slice() else { panic!("{follow:?}") };
        assert_eq!(draft.body, "Two nits.\n\nAlso: docs, please", "the other note on the PR stays");
    }

    #[test]
    fn v_selects_a_range_for_c_y_and_esc() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "Vj");
        let actions = press(&mut app, "y");
        let [Action::Copy { text, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(text, " pub async fn charge(card: &Card, amount: Money) -> Result<Receipt> {\n-    let client = Client::new();");
        assert_eq!(app.open.as_ref().unwrap().select_from, None, "copying drops the selection");
        press(&mut app, "k");
        press(&mut app, "Vjj");
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.selection().count(), 3, "three lines, nothing between them");
        assert!(open.is_selected(open.selected - 1));
        press(&mut app, "c");
        let actions = type_text(&mut app, "fold these");
        let [Action::SaveDraft { draft, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        let position = draft.position().unwrap();
        assert_eq!(position.line.new, Some(13));
        let start = position.start.expect("a range");
        assert_eq!((start.old, position.line.new), (Some(12), Some(13)));
        assert_eq!(app.open.as_ref().unwrap().select_from, None, "sending drops the selection");
        press(&mut app, "Vj");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.open.as_ref().unwrap().select_from, None);
        assert_eq!(app.focus, Focus::Review, "esc dropped the selection, nothing else");
    }

    #[test]
    fn r_in_a_thread_replies_as_a_draft_shown_in_the_pane_not_the_diff() {
        let mut app = with_review();
        walk_to_any_thread(&mut app, Toward::Next);
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "r");
        assert_eq!(app.input_label(), "reply to nina");
        let actions = type_text(&mut app, "agreed");
        let [Action::SaveDraft { draft, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(draft.reply_to(), Some(&"c0ffee00c0ffee00".into()));
        assert_eq!(app.focus, Focus::Side);
        assert!(render(&mut app, 140, 24).contains("you · unsaved ◇"));
    }

    #[test]
    fn my_approval_shows_at_once_lets_me_merge_and_is_read_back_from_the_forge() {
        let mut app = with_review();
        let approvals = |app: &App| app.open.as_ref().unwrap().review.mr.approvals.clone();
        let before = approvals(&app);
        app.apply(Incoming::Approved { key: mr_key(), change: ApprovalChange::Approve });
        let after = approvals(&app);
        assert!(after.user_has_approved && after.approved_by.iter().any(|u| u.username == "nina"));
        assert_eq!(after.approvals_left, before.approvals_left.saturating_sub(1));
        let screen = render(&mut app, 150, 30);
        assert!(screen.contains("2 approvals"), "the header counts it:\n{screen}");
        let asked = app.take_actions();
        assert!(asked.contains(&Action::RefreshMr(mr_key())), "then the forge's count replaces the guess: {asked:?}");
        app.apply(Incoming::Approved { key: mr_key(), change: ApprovalChange::Unapprove });
        assert_eq!(approvals(&app), before, "taking it back undoes it");
    }

    #[test]
    fn big_r_flips_resolved_at_once_and_a_refusal_flips_it_back() {
        let mut app = with_review();
        walk_to_any_thread(&mut app, Toward::Next);
        app.handle_key(code(KeyCode::Enter));
        let id: ThreadId = "c0ffee00c0ffee00".into();
        assert!(app.open.as_ref().unwrap().review.thread(&id).unwrap().resolved);
        let actions = press(&mut app, "R");
        assert_eq!(actions, vec![Action::Resolve { key: mr_key(), thread: id.clone(), resolved: false }]);
        assert!(!app.open.as_ref().unwrap().review.thread(&id).unwrap().resolved);
        app.apply(Incoming::Failed {
            what: Failure::Resolve { key: mr_key(), thread: id.clone(), resolved: false },
            message: "HTTP 403".into(),
        });
        assert!(app.open.as_ref().unwrap().review.thread(&id).unwrap().resolved, "back to resolved");
        assert!(app.live_toast().unwrap().danger);
        press(&mut app, "R");
        app.apply(Incoming::Resolved { key: mr_key(), thread: id.clone(), resolved: false });
        assert!(!app.open.as_ref().unwrap().review.thread(&id).unwrap().resolved);
    }

    #[test]
    fn e_in_the_pane_edits_my_draft_and_d_deletes_it() {
        let mut app = with_saved_draft();
        press(&mut app, "l");
        assert_eq!(app.draft_here(), Some(0));
        press(&mut app, "e");
        assert_eq!((app.input_label(), app.buffer.text()), ("edit draft".to_owned(), "nit"));
        let actions = type_text(&mut app, " (typo)");
        let [Action::UpdateDraft { key, id: HeldDraftId(9), draft, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(*key, mr_key());
        assert_eq!((draft.body.as_str(), draft.position().is_some()), ("nit (typo)", true), "the position travels with the edit");
        assert_eq!(app.open.as_ref().unwrap().review.drafts[0].body, "nit (typo)");
        assert_eq!(deletes(&press(&mut app, "d")), [HeldDraftId(9)]);
        assert_eq!(app.draft_count(), 0);
        assert_eq!(marker_here(&app), None, "the line is plain again");
    }

    #[test]
    fn an_unsaved_draft_is_posted_again_by_r_and_deleted_without_a_request() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        type_text(&mut app, "nit");
        app.apply(Incoming::Failed { what: Failure::Draft { key: mr_key() }, message: "offline".into() });
        assert!(app.live_toast().unwrap().text.contains("r to retry"));
        let actions = press(&mut app, "r");
        assert!(matches!(actions.as_slice(), [Action::RefreshMr(key), Action::SaveDraft { .. }] if *key == mr_key()), "{actions:?}");
        press(&mut app, "l");
        assert_eq!(press(&mut app, "d"), vec![], "GitLab never had it");
        assert_eq!(app.draft_count(), 0);
    }

    /// The review as the forge lists it once the one draft save in `actions` landed as `id`.
    fn listing(actions: &[Action], id: HeldDraftId) -> Review {
        let [Action::SaveDraft { draft, .. }] = actions else { panic!("{actions:?}") };
        review().with_drafts(vec![Draft { id: Some(id), local_id: None, ..draft.as_ref().clone() }])
    }

    fn draft_writes(actions: Vec<Action>) -> Vec<Action> {
        actions
            .into_iter()
            .filter(|a| matches!(a, Action::SaveDraft { .. } | Action::UpdateDraft { .. } | Action::DeleteDraft { .. }))
            .collect()
    }

    #[test]
    fn a_draft_deleted_while_its_save_is_in_flight_is_deleted_on_the_forge_once_the_save_lands() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        let save = type_text(&mut app, "nit");
        press(&mut app, "l");
        assert_eq!(press(&mut app, "d"), vec![], "no id to delete yet");
        app.apply(saved(&save, HeldDraftId(9)));
        assert_eq!(deletes(&app.take_actions()), [HeldDraftId(9)], "the forge would publish it otherwise");
        assert_eq!(app.draft_count(), 0);
    }

    #[test]
    fn a_save_answered_twice_changes_nothing_and_a_twin_on_the_forge_is_deleted() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        let save = type_text(&mut app, "nit");
        app.apply(saved(&save, HeldDraftId(9)));
        app.apply(saved(&save, HeldDraftId(9)));
        assert_eq!(app.take_actions(), vec![]);
        app.apply(saved(&save, HeldDraftId(11)));
        assert_eq!(deletes(&app.take_actions()), [HeldDraftId(11)], "two saves raced and both posted");
        assert_eq!(app.open.as_ref().unwrap().review.drafts[0].id, Some(HeldDraftId(9)));
    }

    #[test]
    fn a_save_lands_on_its_own_draft_after_an_earlier_draft_went() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        let first = type_text(&mut app, "nit");
        press(&mut app, "jjc");
        let second = type_text(&mut app, "second");
        press(&mut app, "Pd");
        app.handle_key(code(KeyCode::Esc));
        app.apply(saved(&first, HeldDraftId(9)));
        assert_eq!(deletes(&app.take_actions()), [HeldDraftId(9)]);
        assert_eq!(app.unsaved_drafts(), 1, "the second draft did not take the first one's id");
        app.apply(saved(&second, HeldDraftId(10)));
        let drafts = &app.open.as_ref().unwrap().review.drafts;
        assert_eq!((drafts.len(), drafts[0].id, drafts[0].body.as_str()), (1, Some(HeldDraftId(10)), "second"));
    }

    #[test]
    fn an_edit_made_while_the_save_is_in_flight_survives_a_refresh_and_reaches_the_forge() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        let save = type_text(&mut app, "nit");
        press(&mut app, "le");
        assert_eq!(type_text(&mut app, " (typo)"), vec![], "no id to update yet");
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(listing(&save, HeldDraftId(9))), cached: None });
        app.take_actions();
        app.apply(saved(&save, HeldDraftId(9)));
        let actions = draft_writes(app.take_actions());
        let [Action::UpdateDraft { id: HeldDraftId(9), draft, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(draft.body, "nit (typo)");
        let drafts = &app.open.as_ref().unwrap().review.drafts;
        assert_eq!(
            (drafts.len(), drafts[0].id, drafts[0].body.as_str()),
            (1, Some(HeldDraftId(9)), "nit (typo)"),
            "one draft, the new text"
        );
    }

    #[test]
    fn a_refresh_keeps_a_draft_whose_save_failed_until_the_forge_lists_it() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        let save = type_text(&mut app, "nit");
        app.apply(Incoming::Failed { what: Failure::Draft { key: mr_key() }, message: "offline".into() });
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: None });
        assert_eq!((app.draft_count(), app.unsaved_drafts()), (1, 1), "the poll did not lose it");
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(listing(&save, HeldDraftId(9))), cached: None });
        assert_eq!((app.draft_count(), app.unsaved_drafts()), (1, 0), "the post had landed: one draft, saved");
        assert_eq!(draft_writes(app.take_actions()), vec![]);
    }

    #[test]
    fn the_publish_modal_walks_the_drafts_toggles_approve_and_publishes() {
        let mut app = with_saved_draft();
        press(&mut app, "jjc");
        let save = type_text(&mut app, "second");
        app.apply(saved(&save, HeldDraftId(10)));
        press(&mut app, "P");
        let publish = app.publish.clone().unwrap();
        assert_eq!((publish.selected, publish.approve, publish.busy), (0, false, false));
        press(&mut app, "jjj");
        assert_eq!(app.publish.as_ref().unwrap().selected, 2, "stops on the publish row");
        press(&mut app, "a");
        assert!(app.publish.as_ref().unwrap().approve);
        let actions = app.handle_key(code(KeyCode::Enter));
        assert_eq!(actions, vec![Action::Publish { key: mr_key(), kind: ReviewKind::Approve, count: 2 }]);
        assert!(app.publish.as_ref().unwrap().busy);
        assert_eq!(press(&mut app, "a"), vec![], "keys wait for the answer");
        app.apply(Incoming::Published { key: mr_key(), approval: Approval::Given, count: 2 });
        assert_eq!(app.publish, None);
        assert_eq!(app.draft_count(), 0);
        assert!(app.open.as_ref().unwrap().review.mr.approvals.user_has_approved);
        assert_eq!(app.poll.discussions_due, Some(app.now), "threads refresh at once");
        assert_eq!(app.live_toast().unwrap().text, "published 2 comments and approved");
    }

    /// Three drafts on the MR held as 1, 2 and 3: a nit, one with no level and a must fix.
    fn with_levels() -> App {
        let held = |id: u64, body: &str| Draft::new(Destination::Mr, body).with_id(HeldDraftId(id));
        let drafts = vec![held(1, "**Nit:** a typo"), held(2, "Looks good overall."), held(3, "**Must fix:** the card is charged twice")];
        with_opened(review().with_drafts(drafts))
    }

    #[test]
    fn the_publish_modal_lists_the_most_serious_drafts_first_and_its_keys_act_on_the_row_shown() {
        let mut app = with_levels();
        press(&mut app, "P");
        let screen = render(&mut app, 120, 24);
        let row = |text: &str| screen.lines().position(|line| line.contains(text)).expect(&screen);
        let (must, nit, none) = (row("must fix  the card is charged twice"), row("nit  a typo"), row("Looks good overall."));
        assert!(must < nit && nit < none, "{screen}");
        assert_eq!(deletes(&press(&mut app, "d")), [HeldDraftId(3)], "the first row is the must fix");
        press(&mut app, "je");
        assert_eq!(app.buffer.text(), "Looks good overall.");
    }

    #[test]
    fn a_publish_whose_approval_is_refused_clears_the_drafts_and_says_why_it_is_not_approved() {
        let mut app = with_saved_draft();
        press(&mut app, "Pa");
        app.handle_key(code(KeyCode::Enter));
        let refused = Approval::Refused("you cannot approve this MR (own MR or approval rules)".into());
        app.apply(Incoming::Published { key: mr_key(), approval: refused, count: 1 });
        assert_eq!((app.publish.as_ref(), app.draft_count()), (None, 0), "the forge published them");
        assert!(!app.open.as_ref().unwrap().review.mr.approvals.user_has_approved);
        let toast = app.live_toast().unwrap();
        assert!(toast.danger, "{toast:?}");
        assert_eq!(toast.text, "published 1 comment, not approved: you cannot approve this MR (own MR or approval rules)");
    }

    #[test]
    fn an_edit_lands_on_its_draft_when_a_refresh_moved_it_in_the_list() {
        let mut app = with_saved_draft();
        press(&mut app, "Pe");
        let nit = app.open.as_ref().unwrap().review.drafts[0].clone();
        let held = |id: u64, body: &str, position| {
            Draft::from_held(&crate::forge::Draft { id: HeldDraftId(id), body: body.into(), position, reply_to: None, resolve: false })
        };
        let refreshed = review().with_drafts(vec![held(3, "from the web", None), held(9, "nit", nit.position().cloned())]);
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(refreshed), cached: None });
        let actions = type_text(&mut app, "!");
        let drafts = &app.open.as_ref().unwrap().review.drafts;
        assert_eq!((drafts[0].body.as_str(), drafts[1].body.as_str()), ("from the web", "nit!"));
        assert!(matches!(actions.as_slice(), [Action::UpdateDraft { id: HeldDraftId(9), .. }]), "{actions:?}");
    }

    #[test]
    fn the_publish_modal_edits_deletes_and_survives_a_failure() {
        let mut app = with_saved_draft();
        press(&mut app, "P");
        press(&mut app, "e");
        assert_eq!(app.input_label(), "edit draft");
        assert!(app.publish.is_none(), "the modal steps aside for the compose box in the pane");
        assert!(app.open.as_ref().unwrap().pane.is_some());
        type_text(&mut app, "!");
        press(&mut app, "Pp");
        app.apply(Incoming::Failed { what: Failure::Publish { key: mr_key() }, message: "HTTP 500".into() });
        assert!(!app.publish.as_ref().unwrap().busy);
        assert_eq!(app.open.as_ref().unwrap().review.drafts[0].body, "nit!");
        assert!(app.live_toast().unwrap().text.contains("not published"));
        assert_eq!(deletes(&press(&mut app, "d")), [HeldDraftId(9)]);
        assert_eq!(app.draft_count(), 0);
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.publish, None);
        press(&mut app, "P");
        assert_eq!(app.publish, None);
        assert_eq!(app.live_toast().unwrap().text, "no drafts");
    }

    #[test]
    fn publishing_waits_for_unsaved_drafts() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        type_text(&mut app, "nit");
        press(&mut app, "P");
        assert_eq!(press(&mut app, "p"), vec![]);
        assert!(app.live_toast().unwrap().danger);
        assert!(!app.publish.as_ref().unwrap().busy);
    }

    #[test]
    fn big_a_approves_then_unapproves() {
        let mut app = with_review();
        assert_eq!(press(&mut app, "A"), vec![Action::Approve { key: mr_key(), change: ApprovalChange::Approve }]);
        app.apply(Incoming::Approved { key: mr_key(), change: ApprovalChange::Approve });
        assert_eq!(app.live_toast().unwrap().text, "approved");
        assert_eq!(press(&mut app, "A"), vec![Action::Approve { key: mr_key(), change: ApprovalChange::Unapprove }]);
        app.apply(Incoming::Failed { what: Failure::Approve { key: mr_key() }, message: "you cannot approve this MR".into() });
        assert!(app.live_toast().unwrap().danger);
    }

    fn not_mine_to_approve(mr: Mr) -> Mr {
        Mr { approvals: crate::forge::Approvals { user_can_approve: false, ..mr.approvals.clone() }, ..mr }
    }

    #[test]
    fn big_a_on_an_mr_the_forge_will_not_let_me_approve_says_why_and_asks_nothing() {
        let mut app = with_mr(not_mine_to_approve);
        assert_eq!(press(&mut app, "A"), vec![]);
        assert_eq!(app.live_toast().unwrap().text, "cannot approve: it is yours, or its approval rules leave you out");
    }

    #[test]
    fn the_approve_command_is_left_out_of_the_palette_where_the_forge_refuses_it() {
        assert!(with_review().offers_command(crate::act::Act::ApproveCommand));
        assert!(!with_mr(not_mine_to_approve).offers_command(crate::act::Act::ApproveCommand));
    }

    #[test]
    fn an_approval_i_gave_can_be_taken_back_though_the_forge_lets_me_approve_no_more() {
        let mut app = with_mr(|mr| {
            let approvals = crate::forge::Approvals { user_has_approved: true, ..not_mine_to_approve(mr.clone()).approvals };
            Mr { approvals, ..mr }
        });
        assert_eq!(press(&mut app, "A"), vec![Action::Approve { key: mr_key(), change: ApprovalChange::Unapprove }]);
    }

    #[test]
    fn big_e_and_s_open_the_editor_and_what_comes_back_is_a_draft() {
        let mut app = with_review();
        on_line(&mut app);
        let actions = press(&mut app, "E");
        let [Action::Compose { input: Input::Comment { position }, draft }] = actions.as_slice() else { panic!("{actions:?}") };
        assert!(draft.is_empty() && position.line.new == Some(12));
        assert_eq!(press(&mut app, "Vjs"), vec![], "s opens the compose box, prefilled");
        assert_eq!(app.input_label(), "new thread · charge.rs:12");
        let actions = app.handle_key(ctrl('o'));
        let [Action::Compose { draft, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(draft, "```suggestion:-0+0\npub async fn charge(card: &Card, amount: Money) -> Result<Receipt> {\n```\n");
        assert!(app.input.is_none(), "the editor takes the text over");
        let input = Input::Comment { position: position.clone() };
        app.apply(Incoming::Composed { input: input.clone(), edited: Edited::Cancelled });
        assert_eq!(app.take_actions(), vec![]);
        assert_eq!(app.draft_count(), 0);
        app.apply(Incoming::Composed { input, edited: Edited::Done("from the editor".into()) });
        let actions = app.take_actions();
        assert!(matches!(actions.as_slice(), [Action::SaveDraft { .. }]), "{actions:?}");
        assert_eq!(app.open.as_ref().unwrap().review.drafts[0].body, "from the editor");
        press(&mut app, "kl");
        assert_eq!(app.draft_here(), Some(0));
        let actions = press(&mut app, "E");
        assert!(
            matches!(actions.as_slice(), [Action::Compose { input: Input::EditDraft { draft: crate::review::DraftId::Local(LocalDraftId(1)) }, draft }] if draft == "from the editor")
        );
    }

    #[test]
    fn s_on_a_range_side_by_side_takes_the_new_half_of_a_pair() {
        let mut app = with_review();
        render(&mut app, 180, 40);
        press(&mut app, "D]cjVjj");
        let open = app.open.as_ref().unwrap();
        assert!(open.selection().any(|i| matches!(open.rows[i], Row::Pair { .. })), "{:?}", open.rows);
        press(&mut app, "s");
        let Some(Input::Comment { position }) = &app.input else { panic!("{:?}", app.input) };
        assert_eq!((position.start.and_then(|start| start.new), position.line.new), (Some(12), Some(14)));
        let text = app.buffer.text();
        assert!(text.starts_with("```suggestion:-2+0\npub async fn charge") && text.contains("Client::with_key"), "{text}");
        assert!(!text.contains("Client::new()"), "{text}");
    }

    #[test]
    fn s_on_github_leaves_the_span_to_the_lines_of_the_note() {
        let mut app = with_review();
        app.hosts = crate::forge::Hosts::one("github.com", Kind::GitHub);
        on_line(&mut app);
        press(&mut app, "Vjjs");
        assert!(app.buffer.text().starts_with("```suggestion\npub async fn charge"), "{}", app.buffer.text());
    }

    #[test]
    fn s_on_a_removed_line_says_why_and_keeps_the_selection() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "jVs");
        assert_eq!(toast(&app), "only removed lines here: a suggestion changes lines still in the file");
        assert!(app.input.is_none() && app.open.as_ref().unwrap().select_from.is_some());
    }

    #[test]
    fn text_from_an_editor_that_exited_with_an_error_waits_in_the_box() {
        let mut app = with_review();
        on_line(&mut app);
        let actions = press(&mut app, "E");
        let [Action::Compose { input, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        app.apply(Incoming::Composed { input: input.clone(), edited: Edited::Errored("half a thought".into()) });
        assert_eq!(app.take_actions(), vec![], "nothing is saved before a look");
        assert_eq!((app.input.as_ref(), app.buffer.text()), (Some(input), "half a thought"));
        assert!(app.live_toast().unwrap().text.contains("the editor exited with an error"));
        let actions = app.handle_key(code(KeyCode::Enter));
        assert!(matches!(actions.as_slice(), [Action::SaveDraft { draft, .. }] if draft.body == "half a thought"), "{actions:?}");
    }

    #[test]
    fn a_draft_whose_line_left_the_diff_is_named_before_publishing_and_m_moves_it_to_the_mr() {
        let mut app = with_saved_draft();
        let open = app.open.clone().unwrap();
        let path = open.review.drafts[0].anchor().unwrap().path;
        let gone = Draft::at(crate::review::Anchor { path, side: crate::review::Side::New, line: 9_999 }, "must fix: it leaks")
            .with_id(HeldDraftId(5))
            .with_local_id(LocalDraftId(99));
        let drafts = vec![open.review.drafts[0].clone(), gone];
        app.open = Some(open.relaid(|review| review.with_drafts(drafts)));
        press(&mut app, "P");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![], "nothing is sent while a draft hangs on a missing line");
        assert_eq!(app.publish.as_ref().unwrap().selected, 0, "the cursor lands on the stranded draft, listed first as a must fix");
        assert!(app.live_toast().unwrap().text.contains("m moves it to the MR"));
        let actions = press(&mut app, "m");
        let [Action::DeleteDraft { id: HeldDraftId(5), .. }, Action::SaveDraft { draft, .. }] = actions.as_slice() else {
            panic!("{actions:?}")
        };
        assert_eq!(draft.destination, Destination::Mr, "the note now sits on the MR");
        let first = app.open.as_ref().unwrap().review.drafts[0].local_id;
        assert!(draft.local_id.is_some() && draft.local_id != first, "the save's answer finds the moved draft, not its neighbour");
        assert_eq!(app.open.as_ref().unwrap().review.stranded(), [] as [usize; 0]);
    }
}

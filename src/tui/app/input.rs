//! The one-row input under the panes: what it is for, and what happens to the text on `enter`.
use super::{Action, App, Input, MrKey, Open, Post};
use crate::forge::{Position, ThreadId};
use crate::review::{Destination, Draft, DraftId, Place, Review};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vtui::editor::Edited;
use vtui::field::adds_a_line;

/// The keys of a box whose `enter` saves: a comment or a reply as a draft, a draft changed, the share note.
pub(crate) const SAVE_KEYS: &str = "enter save · ⌘enter post · ⌥enter newline";
/// The same on a local diff, where nothing posts: `⌘enter` saves too.
const LOCAL_SAVE_KEYS: &str = "enter save · ⌥enter newline";

/// What frames a compose box: what it writes in the top border, its keys in the bottom one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Legend {
    pub(crate) label: String,
    pub(crate) keys: &'static str,
}

impl Input {
    /// The keys its box names: what `enter` does to this kind of text.
    fn keys(&self) -> &'static str {
        match self {
            Input::Comment { .. } | Input::Reply { .. } | Input::EditDraft { .. } => SAVE_KEYS,
            Input::EditNote { .. } => "enter publish · esc cancel",
        }
    }
}

impl App {
    /// Opens the compose box on `input`, in the diff under the row it will land after where the diff holds it, else
    /// in the pane at its line; `text` prefills it, else the text left unsent for that target earlier comes back.
    pub(super) fn open_input(&mut self, input: Input, text: &str) {
        let kept = self.unsent.remove(&target_key(&input));
        let text = if text.is_empty() { kept.unwrap_or_default() } else { text.to_owned() };
        self.buffer = vtui::field::Field::new(text);
        self.compose_from = self.focus;
        self.show_target(&input);
        self.input = Some(input);
    }

    /// The pane shows where the text goes: the line of a new thread, the thread of a reply. Written from the diff
    /// where it holds the box, the diff shows it instead and the pane stays as it is.
    fn show_target(&mut self, input: &Input) {
        if self.compose_in_diff(input) {
            return;
        }
        let Some(open) = &self.open else { return };
        let review = &open.review;
        let place = match input {
            Input::Comment { position } => place_of_position(review, position),
            Input::Reply { .. } if open.pane.is_some() => None,
            Input::EditDraft { .. } | Input::EditNote { .. } if open.lists_every_thread() => None,
            Input::Reply { thread } | Input::EditNote { thread, .. } => Some(place_of_thread(review, thread)),
            Input::EditDraft { draft } => review.drafts.iter().find(|d| d.is(*draft)).map(|draft| place_of_draft(review, draft)),
        };
        match place {
            Some(place) if !open.pane_takes(&place) => {}
            Some(place) if open.pane.as_ref().is_none_or(|p| p.place != place) => {
                self.open_pane(place);
                if let Input::EditDraft { draft } = input {
                    self.rest_pane_on(*draft);
                }
            }
            _ => self.focus = super::Focus::Side,
        }
    }

    pub(super) fn handle_input_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let post = key.modifiers.contains(KeyModifiers::SUPER);
        match key.code {
            KeyCode::Esc => self.leave_input(),
            KeyCode::Enter if post => return self.post_input(),
            KeyCode::Char('s') if ctrl => return self.post_input(),
            KeyCode::Enter if !adds_a_line(key) => return self.submit_input(),
            KeyCode::Char('o') if ctrl => return self.move_to_editor(),
            _ => self.buffer.press(key),
        }
        vec![]
    }

    /// `esc`: the box closes and its text waits for the same target to come back.
    fn leave_input(&mut self) {
        let text = self.buffer.take();
        if let Some(input) = self.input.take()
            && !text.trim().is_empty()
        {
            self.unsent.insert(target_key(&input), text);
        }
        self.back_from_compose();
    }

    /// `ctrl-o`: the text goes on in `$EDITOR`; if the editor gives nothing back, the box keeps it.
    fn move_to_editor(&mut self) -> Vec<Action> {
        let text = self.buffer.take();
        let Some(input) = self.input.take() else { return vec![] };
        if !text.trim().is_empty() {
            self.unsent.insert(target_key(&input), text.clone());
        }
        self.back_from_compose();
        vec![Action::Compose { input, draft: text }]
    }

    /// `⌘enter`, `ctrl-s`: a new thread or a reply goes public at once; any other box, and any box on a local diff,
    /// saves as `enter` does. The text waits under its target until the forge takes it, so a failure loses nothing.
    fn post_input(&mut self) -> Vec<Action> {
        let to = self.input.as_ref().filter(|_| !self.is_local()).and_then(Post::from_input);
        let Some(to) = to else { return self.submit_input() };
        let Some(key) = self.open.as_ref().map(|o| o.key.clone()) else { return vec![] };
        let body = self.buffer.text().trim().to_owned();
        if body.is_empty() {
            return vec![];
        }
        self.leave_input();
        if let Post::Thread(position) = &to {
            self.close_pane_of_new_thread(position);
        }
        vec![Action::Post { key, to, body }]
    }

    pub(super) fn apply_posted(&mut self, key: &MrKey, to: &Post) {
        self.unsent.remove(&target_key(&to.input()));
        self.toast("posted");
        if let Post::Reply(thread) = to {
            self.answer_mentions(key, thread);
        }
        let follow = self.reread(key);
        self.composed.extend(follow);
    }

    pub(super) fn post_failed(&mut self, key: &MrKey, to: &Post, message: &str) {
        self.warn(format!("not posted: {message}"));
        self.reopen_input(key, to.input());
    }

    /// `text` waits under `input`, in the box at once when nothing else is being written on that MR.
    pub(super) fn offer_again(&mut self, key: &MrKey, input: Input, text: String) {
        self.unsent.insert(target_key(&input), text);
        self.reopen_input(key, input);
    }

    /// The box comes back with the text left unsent when nothing else is being written on that MR; not under the tracks,
    /// which hide it, nor with another MR about to take its place: the text waits there for the box to open again.
    pub(super) fn reopen_input(&mut self, key: &MrKey, input: Input) {
        let shows = !self.tracks_hide_the_diff() && self.still_loading().is_none();
        if self.input.is_none() && shows && self.open.as_ref().is_some_and(|o| &o.key == key) {
            self.open_input(input, "");
        }
    }

    pub(super) fn is_unsent(&self, input: &Input) -> bool {
        self.unsent.contains_key(&target_key(input))
    }

    fn submit_input(&mut self) -> Vec<Action> {
        let text = self.buffer.take().trim().to_owned();
        let Some(input) = self.input.take() else { return vec![] };
        self.back_from_compose();
        if text.is_empty() {
            return vec![];
        }
        self.submit(input, text)
    }

    /// A finished text, from the compose box or the editor, becomes a draft or changes one.
    pub(super) fn submit(&mut self, input: Input, text: String) -> Vec<Action> {
        self.unsent.remove(&target_key(&input));
        if self.open.is_none() {
            return vec![];
        }
        // What a box holds is for the MR: one commit's diff gives way to it first.
        self.back_on_the_mr();
        match input {
            Input::Comment { position } => {
                self.close_pane_of_new_thread(&position);
                self.add_draft(Draft::on(*position, text))
            }
            Input::Reply { thread } => self.add_draft(Draft::reply(thread, text)),
            Input::EditDraft { draft } => self.change_draft(draft, text),
            Input::EditNote { thread, note } => self.change_note(thread, note, text),
        }
    }

    /// With the keys back on the diff, a new thread written from it in the pane closes the pane showing its line, so
    /// reading goes on in the code; a failed post opens the box again, and the pane with it. Written in the diff,
    /// it leaves the pane as it is.
    fn close_pane_of_new_thread(&mut self, position: &Position) {
        let written_in_pane = |open: &&Open| self.focus == super::Focus::Review && open.comment_row(position).is_none();
        let Some(open) = self.open.as_ref().filter(written_in_pane) else { return };
        let line = place_of_position(&open.review, position);
        if open.pane.as_ref().is_some_and(|pane| Some(&pane.place) == line.as_ref()) {
            self.close_pane();
        }
    }

    /// What the editor gave back becomes a draft; after an editor error the text waits in the box, to be read before it is saved.
    pub(super) fn apply_composed(&mut self, input: Input, edited: Edited) {
        match edited {
            Edited::Cancelled => {}
            Edited::Done(text) => self.composed = self.submit(input, text),
            Edited::Errored(text) if self.open.is_some() => {
                self.open_input(input, &text);
                self.warn("the editor exited with an error · your text is in the box, enter saves it");
            }
            Edited::Errored(_) => {}
        }
    }

    fn add_draft(&mut self, draft: Draft) -> Vec<Action> {
        let Some(key) = self.open.as_ref().map(|o| o.key.clone()) else { return vec![] };
        let draft = draft.with_local_id(self.new_local_id());
        let save = Action::SaveDraft { key, draft: Box::new(draft.clone()) };
        self.update_open(|open| Open {
            select_from: None,
            ..open.with_drafts_changed(|drafts| drafts.into_iter().chain([draft]).collect())
        });
        self.rest_on_draft(self.draft_count().saturating_sub(1));
        vec![save]
    }

    fn change_draft(&mut self, id: DraftId, text: String) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(index) = open.review.drafts.iter().position(|d| d.is(id)) else { return vec![] };
        let draft = &open.review.drafts[index];
        let changed = draft.clone().with_body(text);
        let update = draft.id.map(|id| Action::UpdateDraft {
            key: open.key.clone(),
            id,
            draft: Box::new(changed.clone()),
            held: Box::new(draft.clone()),
        });
        self.update_open(|open| open.with_draft_replaced(index, changed));
        self.rest_on_draft(index);
        update.into_iter().collect()
    }

    /// The frame of the compose box: its title, and the keys of what is being written.
    pub(crate) fn input_legend(&self) -> Legend {
        let keys = if self.is_local() { LOCAL_SAVE_KEYS } else { self.input.as_ref().map_or(SAVE_KEYS, Input::keys) };
        Legend { label: self.input_label(), keys }
    }

    /// The compose box's title: `new thread · charge.rs:57`, `new thread · charge.rs:55–57`,
    /// `reply to nina`, `edit draft`, `edit comment`.
    pub(crate) fn input_label(&self) -> String {
        match &self.input {
            Some(Input::Comment { position }) => {
                let path = position.new_path.as_str();
                let name = path.rsplit('/').next().unwrap_or(path);
                let number = |line: crate::forge::LineRef| match (line.new, line.old) {
                    (Some(n), _) => n.to_string(),
                    (None, Some(o)) => format!("-{o}"),
                    (None, None) => String::new(),
                };
                match position.start {
                    Some(start) => format!("new thread · {name}:{}–{}", number(start), number(position.line)),
                    None => format!("new thread · {name}:{}", number(position.line)),
                }
            }
            Some(Input::Reply { thread }) => {
                let author = self.open.as_ref().and_then(|o| o.review.thread(thread)).map(|t| t.first().author.username.clone());
                format!("reply to {}", author.unwrap_or_else(|| "the thread".into()))
            }
            Some(Input::EditDraft { .. }) => "edit draft".to_owned(),
            Some(Input::EditNote { .. }) => "edit comment".to_owned(),
            None => String::new(),
        }
    }
}

impl Post {
    fn from_input(input: &Input) -> Option<Self> {
        match input {
            Input::Comment { position } => Some(Post::Thread(position.clone())),
            Input::Reply { thread } => Some(Post::Reply(thread.clone())),
            Input::EditDraft { .. } | Input::EditNote { .. } => None,
        }
    }

    fn input(&self) -> Input {
        match self {
            Post::Thread(position) => Input::Comment { position: position.clone() },
            Post::Reply(thread) => Input::Reply { thread: thread.clone() },
        }
    }
}

/// The pane place a position hangs on: its end line, with both numbers it carries.
fn place_of_position(review: &Review, position: &Position) -> Option<Place> {
    let file = review.file_at(position)?;
    Some(Place::Line { file, new: position.line.new, old: position.line.old })
}

/// Where a draft lives in the pane: its line, its thread's place, or the MR.
pub(super) fn place_of_draft(review: &Review, draft: &Draft) -> Place {
    match &draft.destination {
        Destination::Line(position) => place_of_position(review, position).unwrap_or(Place::Mr),
        Destination::Reply { thread, .. } => place_of_thread(review, thread),
        Destination::Mr => Place::Mr,
    }
}

/// Where a thread lives in the pane: its line, its whole file, the file's threads off the diff, or the MR.
pub(super) fn place_of_thread(review: &Review, id: &ThreadId) -> Place {
    let Some(thread) = review.thread(id) else { return Place::Mr };
    if let Some(file) = thread.file {
        return Place::File { file };
    }
    let Some(anchor) = &thread.anchor else { return Place::Mr };
    let Some(file) = review.file_of(anchor) else { return Place::Mr };
    match (thread.off_diff, anchor.side) {
        (Some(_), _) => Place::OffDiff { file },
        (None, crate::review::Side::New) => Place::Line { file, new: Some(anchor.line), old: None },
        (None, crate::review::Side::Old) => Place::Line { file, new: None, old: Some(anchor.line) },
    }
}

/// Which unsent text belongs to which target: a line (or range), a thread, a draft, a published note.
pub(super) fn target_key(input: &Input) -> String {
    match input {
        Input::Comment { position } => {
            format!("line {}:{:?}:{:?}:{:?}", position.new_path, position.line, position.start, position.old_path)
        }
        Input::Reply { thread } => format!("reply {thread}"),
        Input::EditDraft { draft } => format!("draft {draft:?}"),
        // With its last change: text left unsent never comes back over a version of the note it was not written on.
        Input::EditNote { thread, note } => format!("note {thread} {} {}", note.id, note.updated_at),
    }
}

#[cfg(test)]
mod tests {
    use crate::review::tests::path_taken_again;
    use crate::tui::app::test_support::*;

    #[test]
    fn c_on_a_line_opens_the_input_and_enter_makes_a_draft() {
        let mut app = with_review();
        assert_eq!(press(&mut app, "c"), vec![], "the cursor is on a file row");
        assert!(app.input.is_none() && app.live_toast().is_some());
        on_line(&mut app);
        press(&mut app, "c");
        assert_eq!(app.input_label(), "new thread · charge.rs:12");
        let actions = type_text(&mut app, "nit: rename");
        let [Action::SaveDraft { key, draft }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(*key, mr_key());
        assert_eq!(draft.body, "nit: rename");
        assert_eq!(draft.position().and_then(|p| p.line.new), Some(12));
        assert_eq!(draft.id, None);
        assert!(app.input.is_none());
        let marker = marker_here(&app).expect("the line is marked");
        assert_eq!((marker.mark, marker.unsaved), (crate::review::Mark::Draft, true), "an unsaved draft of mine, no row inserted");
        assert_eq!(app.unsaved_drafts(), 1);
        app.apply(saved(&actions, HeldDraftId(9)));
        assert_eq!(app.open.as_ref().unwrap().review.drafts[0].id, Some(HeldDraftId(9)));
        assert_eq!(app.unsaved_drafts(), 0);
    }

    #[test]
    fn option_arrows_jump_words_in_the_compose_box_whatever_the_terminal_sends() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        press(&mut app, "fix the bug");
        app.handle_key(alt(KeyCode::Left));
        app.handle_key(alt(KeyCode::Char('b')));
        press(&mut app, "x");
        assert_eq!(app.buffer.text(), "fix xthe bug", "⌥← and esc-b both jump a word back, and type nothing");
        app.handle_key(alt(KeyCode::Right));
        app.handle_key(alt(KeyCode::Char('f')));
        app.handle_key(alt(KeyCode::Backspace));
        assert_eq!(app.buffer.text(), "fix xthe ", "⌥→ and esc-f jump a word on, ⌥⌫ deletes the word before");
    }

    fn composing(text: &str) -> App {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        app.handle_paste(text);
        app
    }

    #[test]
    fn ctrl_a_and_ctrl_e_in_the_compose_box_stay_on_the_cursor_s_line() {
        let mut app = composing("fix\nthe bug");
        press_keys(&mut app, &[ctrl('a'), key('x'), ctrl('e'), key('y')]);
        assert_eq!(app.buffer.text(), "fix\nxthe bugy");
    }

    #[test]
    fn ctrl_u_and_ctrl_k_in_the_compose_box_delete_to_the_ends_of_the_cursor_s_line() {
        let mut app = composing("fix\nthe old bug");
        press_keys(&mut app, &[alt(KeyCode::Left), ctrl('k'), alt(KeyCode::Left), ctrl('u')]);
        assert_eq!(app.buffer.text(), "fix\nold ");
    }

    #[test]
    fn the_compose_box_edits_in_place_keeps_its_text_on_esc_and_takes_newlines() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "cab");
        assert_eq!((app.focus, listed_place(&app)), (Focus::Review, None), "the box lives in the diff, under its line");
        app.handle_key(code(KeyCode::Left));
        press(&mut app, "x");
        assert_eq!(app.buffer.text(), "axb");
        app.handle_key(ctrl('a'));
        app.handle_key(code(KeyCode::Delete));
        assert_eq!(app.buffer.text(), "xb");
        app.handle_key(ctrl('e'));
        app.handle_key(alt(KeyCode::Enter));
        press(&mut app, "y");
        assert_eq!(app.buffer.text(), "xb\ny", "alt-enter is a newline, not a send");
        app.handle_key(code(KeyCode::Esc));
        assert!(app.input.is_none());
        assert_eq!(app.focus, Focus::Review, "back where the box was opened from");
        press(&mut app, "j");
        press(&mut app, "c");
        assert_eq!(app.buffer.text(), "", "another line starts empty");
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![], "an empty comment is dropped");
        press(&mut app, "k");
        press(&mut app, "c");
        assert_eq!(app.buffer.text(), "xb\ny", "the text left on line 12 comes back");
        let actions = app.handle_key(code(KeyCode::Enter));
        assert!(matches!(actions.as_slice(), [Action::SaveDraft { draft, .. }] if draft.body == "xb\ny"), "{actions:?}");
    }

    fn cmd_enter() -> KeyEvent {
        KeyEvent::new(KeyCode::Enter, KeyModifiers::SUPER)
    }

    #[test]
    fn cmd_enter_posts_a_new_thread_at_once_and_ctrl_s_posts_a_reply() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        press(&mut app, " nit ");
        let actions = app.handle_key(cmd_enter());
        let [Action::Post { key, to: Post::Thread(position), body }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!((key, position.line.new, body.as_str()), (&mr_key(), Some(12), "nit"));
        assert!(app.input.is_none(), "the box closes while the forge answers");
        assert!(app.open.as_ref().unwrap().review.drafts.is_empty(), "no draft on the way");
        walk_to_any_thread(&mut app, Toward::Next);
        app.handle_key(code(KeyCode::Enter));
        press(&mut app, "r");
        press(&mut app, "agreed");
        let actions = app.handle_key(ctrl('s'));
        assert_eq!(actions, vec![Action::Post { key: mr_key(), to: Post::Reply("c0ffee00c0ffee00".into()), body: "agreed".into() }]);
    }

    #[test]
    fn a_posted_comment_clears_its_text_and_refreshes_the_threads() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        press(&mut app, "nit");
        let actions = app.handle_key(cmd_enter());
        let [Action::Post { to, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        app.poll.discussions_due = None;
        app.apply(Incoming::Posted { key: mr_key(), to: to.clone() });
        assert_eq!(app.live_toast().map(|t| t.text.as_str()), Some("posted"));
        assert!(app.take_actions().contains(&Action::RefreshMr(mr_key())), "the new note is read back at once");
        press(&mut app, "c");
        assert_eq!(app.buffer.text(), "", "nothing left to send on the line");
    }

    #[test]
    fn a_refused_post_opens_the_box_again_with_its_text() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        press(&mut app, "nit");
        let actions = app.handle_key(cmd_enter());
        let [Action::Post { key, to, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        app.apply(Incoming::Failed { what: Failure::Post { key: key.clone(), to: to.clone() }, message: "HTTP 403".into() });
        assert!(app.live_toast().unwrap().danger);
        assert_eq!((app.input_label().as_str(), app.buffer.text()), ("new thread · charge.rs:12", "nit"));
        assert_eq!((app.compose_row().is_some(), listed_place(&app)), (true, None), "under its line again");
    }

    #[test]
    fn a_new_thread_written_side_by_side_closes_the_pane_and_gives_the_keys_back_to_the_code() {
        let mut app = with_review();
        press(&mut app, "D");
        render(&mut app, 200, 40);
        app.review_jump_to(|row| matches!(row, Row::Pair { .. }));
        press(&mut app, "c");
        assert_eq!(app.focus, Focus::Side, "the box lives in the pane");
        type_text(&mut app, "nit");
        assert_eq!((listed_place(&app), app.focus), (None, Focus::Review));
        press(&mut app, "c");
        press(&mut app, "nit");
        app.handle_key(cmd_enter());
        assert_eq!((listed_place(&app), app.focus), (None, Focus::Review), "posting at once closes it too");
    }

    #[test]
    fn a_reply_keeps_the_pane_open_on_its_thread() {
        let mut app = with_review();
        walk_to_any_thread(&mut app, Toward::Next);
        app.handle_key(code(KeyCode::Enter));
        let place = listed_place(&app);
        press(&mut app, "r");
        type_text(&mut app, "agreed");
        assert_eq!((listed_place(&app), app.focus), (place, Focus::Side));
    }

    #[test]
    fn cmd_enter_on_an_empty_box_does_nothing_and_saves_other_boxes_as_enter_does() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        press(&mut app, "  ");
        assert_eq!(app.handle_key(cmd_enter()), vec![]);
        assert!(app.input.is_some(), "the box stays open");
        let mut app = with_saved_draft();
        press(&mut app, "le");
        let actions = app.handle_key(ctrl('s'));
        assert!(matches!(actions.as_slice(), [Action::UpdateDraft { .. }]), "an edited draft stays a draft: {actions:?}");
    }

    #[test]
    fn up_and_down_in_the_compose_box_move_between_its_lines() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "cab");
        app.handle_key(alt(KeyCode::Enter));
        press(&mut app, "cd");
        app.handle_key(code(KeyCode::Up));
        press(&mut app, "x");
        app.handle_key(code(KeyCode::Down));
        press(&mut app, "y");
        assert_eq!(app.buffer.text(), "abx\ncdy");
    }

    /// The path of the file `place` is in.
    fn path_of<'r>(review: &'r Review, place: &Place) -> Option<&'r str> {
        let (Place::Line { file, .. } | Place::OffDiff { file }) = place else { return None };
        Some(&review.files[*file].new_path)
    }

    #[test]
    fn a_reply_goes_to_the_file_of_its_thread_when_another_had_its_path() {
        for review in path_taken_again() {
            let path = |id: &str| path_of(&review, &super::place_of_thread(&review, &id.into()));
            assert_eq!((path("added"), path("moved")), (Some("a.rs"), Some("b.rs")));
        }
    }

    #[test]
    fn a_new_thread_goes_to_the_file_of_its_line_when_another_had_its_path() {
        for review in path_taken_again() {
            let position = |id: &str| review.thread(&id.into()).unwrap().first().position.clone().unwrap();
            let path = |id| path_of(&review, &super::place_of_position(&review, &position(id)).unwrap());
            assert_eq!((path("added"), path("moved")), (Some("a.rs"), Some("b.rs")));
        }
    }

    #[test]
    fn a_reply_to_a_thread_written_before_a_rename_goes_to_the_renamed_file() {
        let [review, _] = path_taken_again();
        let moved = Review { files: review.files[..1].into(), ..review };
        assert_eq!(path_of(&moved, &super::place_of_thread(&moved, &"added".into())), Some("b.rs"));
    }
}

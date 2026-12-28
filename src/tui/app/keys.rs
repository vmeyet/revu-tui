use super::receiver::Receiver;
use super::{Action, App, Focus};
use crate::act::{self, Act, Pane};
use crate::diff::fold::FoldMove;
use crate::review::Row;
use crate::tui::help;
use crate::tui::palette::Mode;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use vtui::help::Help;
use vtui::toward::Toward;

const HALF_PAGE: isize = 10;
/// Rows of one page still on screen after a full page down, as vim keeps them for context.
const KEPT_ROWS: u16 = 2;

impl App {
    /// Any key but the one finishing a quit calls the pending quit off, then does its own job.
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Vec<Action> {
        self.count_input();
        self.drag = None;
        let pending = self.quitting;
        let actions = self.route_key(key);
        if self.quitting == pending {
            self.quitting = None;
        }
        self.after_input(actions)
    }

    pub(super) fn route_key(&mut self, key: KeyEvent) -> Vec<Action> {
        self.news = None;
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return self.quit_key(super::quit::QuitKey::CtrlC);
        }
        let receiver = self.receiver();
        if !matches!(receiver, Receiver::Help(_))
            && let Some(answered) = self.answer_offer(key)
        {
            return answered;
        }
        match receiver {
            Receiver::Help(open) => {
                self.help = self.help_key(open, paged(key));
                vec![]
            }
            Receiver::Confirm => self.handle_confirm_key(key),
            Receiver::React => self.handle_react_key(key),
            Receiver::Compose => self.handle_input_key(key),
            Receiver::Share => self.handle_share_key(key),
            Receiver::Palette => self.handle_palette_key(key),
            Receiver::Publish => self.handle_publish_key(key),
            Receiver::Brief => self.through_keymap(key, Self::handle_brief_key),
            Receiver::NewsPage => self.through_keymap(key, Self::handle_news_page_key),
            Receiver::Filter => self.handle_filter_key(key),
            Receiver::Search => {
                self.handle_search_key(key);
                vec![]
            }
            Receiver::Panes if key.code == KeyCode::Esc && self.search.is_some() && self.focus == Focus::Review => {
                self.clear_search();
                vec![]
            }
            Receiver::Panes => self.through_keymap(key, Self::dispatch),
        }
    }

    /// A key after the user's bindings turned it into revu's own: the first of two is held, the rest handled.
    fn through_keymap(&mut self, key: KeyEvent, handle: fn(&mut Self, KeyEvent) -> Vec<Action>) -> Vec<Action> {
        match self.keymap.feed(self.held.take(), key) {
            crate::keymap::Feed::Hold(first) => {
                self.held = Some(first);
                vec![]
            }
            crate::keymap::Feed::Keys(keys) => keys.into_iter().flat_map(|key| handle(self, paged(key))).collect(),
        }
    }

    /// A key after the user's bindings turned it into revu's own, counted when `[usage]` is on.
    fn dispatch(&mut self, key: KeyEvent) -> Vec<Action> {
        self.repeat = Some(super::repeat::Repeat::after(self.repeat, key.code, self.now));
        self.key_did = None;
        let actions = self.dispatch_key(key);
        self.count_key();
        actions
    }

    /// Prefixes first, then the keys every pane shares, then the pane's own.
    fn dispatch_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if let Some(prefix) = self.pending.take() {
            return self.handle_prefixed(prefix, key);
        }
        if let Some(act) = self.out_of_reach(key) {
            return self.refuse_key(act);
        }
        if let Some(mode) = palette_key(key) {
            self.did(if mode == Mode::Commands { Act::Palette } else { Act::Jump });
            return self.palette_on(mode);
        }
        if let Some(actions) = self.handle_anywhere(key) {
            return actions;
        }
        if let Some(prefix) = self.prefix_opened(key) {
            self.pending = Some(prefix);
            return vec![];
        }
        match self.focus {
            Focus::Queue => self.handle_queue_key(key),
            Focus::Tracks => self.handle_tracks_key(key),
            Focus::Review => self.handle_review_key(key),
            Focus::Side => self.handle_side_key(key),
        }
    }

    /// The keys every pane shares; `q` closes a right pane first.
    fn handle_anywhere(&mut self, key: KeyEvent) -> Option<Vec<Action>> {
        let closes_a_pane = matches!(self.focus, Focus::Review | Focus::Side) && self.open.as_ref().is_some_and(super::Open::side_open);
        let act = act::act_in(Pane::Anywhere, key)?;
        self.did(act);
        let actions = match act {
            Act::Palette => self.palette_on(Mode::Commands),
            Act::Jump => self.palette_on(Mode::Mrs),
            Act::Quit if closes_a_pane => {
                self.key_did = Some(Act::ClosePane);
                self.handle_side_key(KeyEvent::from(KeyCode::Esc))
            }
            Act::Quit => self.quit_key(super::quit::QuitKey::Q),
            Act::Help => {
                self.help = Some(Help::default());
                vec![]
            }
            Act::Share => {
                self.start_share(None);
                vec![]
            }
            Act::Session if !self.key_is_held() => self.open_session_here(),
            Act::QuickReview if !self.key_is_held() => self.start_quick_review(),
            Act::ZoomOut => self.zoom_out(),
            Act::FocusLeft => self.focus_left(),
            Act::FocusRight => self.focus_right(),
            _ => {
                self.did_nothing();
                return None;
            }
        };
        Some(actions)
    }

    /// On MRs it also lists the other space's, found again each time since worktrees come and go.
    fn palette_on(&mut self, mode: Mode) -> Vec<Action> {
        self.open_palette(mode);
        if mode != Mode::Mrs || self.finding_other {
            return vec![];
        }
        self.finding_other = true;
        vec![Action::FindOtherSpace]
    }

    /// The first key of a two-key default, where the focused pane reads it as one.
    fn prefix_opened(&self, key: KeyEvent) -> Option<char> {
        let KeyCode::Char(c) = key.code else { return None };
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return None;
        }
        let is_read = matches!(c, 'z' | '[' | ']')
            && match self.focus {
                Focus::Queue | Focus::Review => true,
                Focus::Side => self.tree_open() || (c != 'z' && self.threads_open()),
                Focus::Tracks => self.tracks.is_beside_the_diff(),
            };
        is_read.then_some(c)
    }

    /// Left, toward the queue; from the diff it also leaves zen, which hides the queue. Where the diff has the window to
    /// itself, left is the page it was opened from.
    fn focus_left(&mut self) -> Vec<Action> {
        let released = if self.focus == Focus::Review { self.leave_zen() } else { vec![] };
        match self.focus {
            Focus::Side => self.focus = Focus::Review,
            Focus::Review if self.layout.is_narrow() || self.tracks.is_beside_the_diff() => self.leave_diff(),
            Focus::Review | Focus::Queue => self.focus = Focus::Queue,
            Focus::Tracks => self.did_nothing(),
        }
        released
    }

    /// From the queue, right opens the selected MR, as `enter` does, so the diff always matches the row. One commit
    /// of that MR being read stays: right only moves the keys back to it, where `enter` asks for the MR's own diff.
    /// In the diff, a marked line or file (or a file's threads off the diff) opens the pane on it, unless the pane
    /// lists every thread: the reader goes back to the list, which `enter` on the line would replace.
    fn focus_right(&mut self) -> Vec<Action> {
        if self.focus == Focus::Tracks {
            return self.enter_from_tracks();
        }
        let keeps_list = self.open.as_ref().is_some_and(super::Open::lists_every_thread);
        if self.focus == Focus::Review && !keeps_list && (self.open_pane_here() || self.open_off_diff_here()) {
            return vec![];
        }
        let on_its_row = self.selected_mr().map(crate::forge::QueueMr::key) == self.open.as_ref().map(|open| open.key.clone());
        if self.focus == Focus::Queue && self.reads_a_commit() && on_its_row {
            self.stay_on_the_open_mr();
            self.focus = Focus::Review;
            return vec![];
        }
        self.focus = match (self.focus, &self.open) {
            (Focus::Queue, _) => return self.open_selected(),
            (Focus::Review, Some(open)) if open.side_open() => Focus::Side,
            (Focus::Side, _) => Focus::Side,
            (focus, _) => focus,
        };
        vec![]
    }

    fn handle_filter_key(&mut self, key: KeyEvent) -> Vec<Action> {
        match key.code {
            KeyCode::Esc => {
                self.filter.clear();
                self.view = None;
                self.filtering = false;
            }
            KeyCode::Enter => self.filtering = false,
            KeyCode::Backspace => {
                self.filter.pop();
                self.view = None;
            }
            KeyCode::Char(c) => {
                self.filter.push(c);
                self.view = None;
            }
            _ => {}
        }
        self.queue_settle();
        vec![]
    }

    pub(super) fn handle_queue_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(act) = act::act_in(Pane::Queue, key) else { return vec![] };
        self.did(act);
        match act {
            Act::MoveDown => self.queue_move(self.step()),
            Act::MoveUp => self.queue_move(-self.step()),
            Act::Top => self.queue_first(),
            Act::Bottom => self.queue_last(),
            Act::PageDown => self.queue_move(HALF_PAGE),
            Act::PageUp => self.queue_move(-HALF_PAGE),
            Act::FullPageDown => self.queue_move(full_page(self.areas.queue)),
            Act::FullPageUp => self.queue_move(-full_page(self.areas.queue)),
            Act::Filter => self.filtering = true,
            Act::Scope => return self.toggle_scope(),
            Act::Cutoff => self.toggle_cutoff(),
            Act::Views => {
                if let KeyCode::Char(rank @ '1'..='9') = key.code {
                    self.apply_view(rank);
                } else {
                    self.pending = Some('\'');
                    self.did_nothing();
                }
            }
            Act::Pin => return self.toggle_pin(),
            Act::MentionDone => return self.mention_done(),
            Act::EditTitle => self.ask_title(),
            Act::Merge => return self.check_merge(),
            Act::ChangeTarget => self.ask_target(),
            Act::ToggleUncommitted => return self.change_local(crate::forge::local::Change::Uncommitted),
            Act::Description => self.open_brief_from_queue(),
            Act::Open => return self.open_selected(),
            Act::BackToDiff => self.back_to_diff(),
            Act::Refresh => return self.refresh_queue(),
            Act::OpenBrowser => return self.open_link_here(),
            Act::CopyLink => return self.copy_link_here(),
            Act::Back if !self.filter.is_empty() => {
                self.filter.clear();
                self.view = None;
                self.queue_settle();
            }
            _ => self.did_nothing(),
        }
        vec![]
    }

    pub(super) fn refresh_queue(&mut self) -> Vec<Action> {
        self.update_open(|open| super::Open { look_failed: None, ..open });
        if self.queue_loading {
            return vec![];
        }
        self.queue_loading = true;
        self.queue_failed = false;
        vec![Action::LoadQueue { scope: self.scope(), from_cache: false }]
    }

    /// Between the checkout's project and every project; the other list paints from its cache.
    fn toggle_scope(&mut self) -> Vec<Action> {
        if self.project.is_none() {
            self.toast("not in a GitLab checkout: the queue already shows every project");
            return vec![];
        }
        self.everywhere = !self.everywhere;
        self.sections = None;
        self.queue_selected = 0;
        self.queue_scroll = 0;
        self.tracks.forget();
        self.rebuild_tracks();
        self.queue_loading = true;
        self.queue_failed = false;
        vec![Action::LoadQueue { scope: self.scope(), from_cache: true }]
    }

    pub(super) fn handle_review_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if self.open.is_none() {
            if act::act_in(Pane::Diff, key) == Some(Act::Back) {
                self.did(Act::Back);
                self.leave_diff();
                return self.leave_zen();
            }
            return vec![];
        }
        if self.prose_open() {
            return self.handle_prose_key(key);
        }
        if self.on_thread_row()
            && let Some(actions) = self.handle_thread_key(key)
        {
            return actions;
        }
        if let Some(actions) = self.handle_write_key(key) {
            return actions;
        }
        let actions = self.move_in_review(key);
        self.follow_cursor();
        actions
    }

    fn move_in_review(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(act) = act::act_in(Pane::Diff, key) else { return vec![] };
        self.did(act);
        let has_pane = self.open.as_ref().is_some_and(|o| o.pane.is_some());
        match act {
            Act::MoveDown => self.review_move(self.step()),
            Act::MoveUp => self.review_move(-self.step()),
            Act::Top => self.review_first(),
            Act::Bottom => self.review_last(),
            Act::Search => self.start_search(),
            Act::NextThread | Act::PrevThread if self.search.is_some() => {
                self.key_did = Some(Act::Search);
                self.search_step(Toward::next_if(act == Act::NextThread));
            }
            Act::NextThread => return self.jump_to_thread(Toward::Next),
            Act::PrevThread => return self.jump_to_thread(Toward::Previous),
            Act::ViewedNext => return self.view_and_move_on(),
            Act::ChangeTarget => self.ask_target(),
            Act::ToggleUncommitted => return self.change_local(crate::forge::local::Change::Uncommitted),
            Act::PageDown => self.review_move(HALF_PAGE),
            Act::PageUp => self.review_move(-HALF_PAGE),
            Act::FullPageDown => self.review_move(self.diff_page()),
            Act::FullPageUp => self.review_move(-self.diff_page()),
            Act::SideBySide => return self.toggle_side_by_side(),
            Act::PeekAfter => return self.cycle_peek(Toward::Next),
            Act::PeekBefore => return self.cycle_peek(Toward::Previous),
            Act::Tree => self.toggle_tree(),
            Act::EveryThread => self.toggle_every_thread(),
            Act::Pipeline => return self.toggle_pipeline(),
            Act::Commits => return self.toggle_commits(),
            Act::Whitespace => self.toggle_whitespace(),
            Act::React => {
                self.open_react_here();
            }
            Act::MoreContext => return self.expand_context(),
            Act::Wrap => {
                let wrap = self.layout.toggle_wrap();
                self.toast(if wrap { "long lines wrap" } else { "long lines end in …" });
            }
            Act::NextFile => self.review_jump(Toward::Next, |r| matches!(r, Row::File { .. })),
            Act::PrevFile => self.review_jump(Toward::Previous, |r| matches!(r, Row::File { .. })),
            Act::Open => return self.enter_review_row(),
            Act::Back if self.reads_a_commit() => self.leave_commit_diff(),
            Act::Back | Act::ClosePane if has_pane => {
                self.key_did = Some(Act::ClosePane);
                self.close_pane();
            }
            Act::Back if self.layout.zen => return self.leave_zen_on_a_screen(),
            Act::Back => self.leave_diff(),
            Act::Refresh => return self.refresh_open(),
            Act::Description => self.open_brief_from_review(),
            Act::ViewFile => return self.view_here(crate::review::Side::New),
            Act::Prose => return self.open_prose(),
            Act::OpenBrowser => return self.open_link_here(),
            Act::CopyLink => return self.copy_link_here(),
            _ => self.did_nothing(),
        }
        vec![]
    }

    /// A full page of the diff: the rows drawn under its header, so no line is skipped under a long one.
    fn diff_page(&self) -> isize {
        (full_page(self.areas.review) - self.drawn.diff_header as isize).max(1)
    }

    /// `n` and `N` with no search live: `]n` and `[n`, counted as them.
    fn jump_to_thread(&mut self, toward: Toward) -> Vec<Action> {
        self.key_did = Some(match toward {
            Toward::Next => Act::NextThread,
            Toward::Previous => Act::PrevThread,
        });
        self.jump_to_marked(toward)
    }

    /// A refresh also posts again every draft GitLab does not hold yet.
    pub(super) fn refresh_open(&mut self) -> Vec<Action> {
        let Some(key) = self.open.as_ref().map(|o| o.key.clone()) else { return vec![] };
        self.update_open(|open| super::Open { look_failed: None, ..open });
        let mut actions = vec![Action::RefreshMr(key)];
        actions.extend(self.retry_unsaved());
        actions
    }

    /// The second key of a two-key default: the views and the queue's own first, then the prose's folds, then the diff's.
    fn handle_prefixed(&mut self, prefix: char, key: KeyEvent) -> Vec<Action> {
        let KeyCode::Char(c) = key.code else { return vec![] };
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return vec![];
        }
        if prefix == '\'' {
            self.did(Act::Views);
            self.apply_view(c);
            return vec![];
        }
        let act = act::act_after(prefix, c);
        if let Some(act) = act.filter(|act| !self.reaches(*act)) {
            return self.refuse_key(act);
        }
        if self.focus == Focus::Queue {
            return act.map(|act| self.queue_prefixed(act)).unwrap_or_default();
        }
        if self.focus == Focus::Tracks {
            return act.map(|act| self.tracks_prefixed(act)).unwrap_or_default();
        }
        if self.prose_open() {
            return self.prose_prefixed(act);
        }
        act.map(|act| self.diff_prefixed(act)).unwrap_or_default()
    }

    fn queue_prefixed(&mut self, act: Act) -> Vec<Action> {
        self.did(act);
        let fold_move = match act {
            Act::NextMr | Act::PrevMr => return self.step_mr(Toward::next_if(act == Act::NextMr)),
            Act::FoldOpen => FoldMove::Open,
            Act::FoldClose => FoldMove::Close,
            Act::FoldToggle => FoldMove::Toggle,
            Act::Zen => return self.toggle_zen(),
            _ => {
                self.did_nothing();
                return vec![];
            }
        };
        if let Some(actions) = self.fold_stack(fold_move).or_else(|| self.fold_project(fold_move)) {
            return actions;
        }
        self.fold_section(fold_move)
    }

    fn diff_prefixed(&mut self, act: Act) -> Vec<Action> {
        self.did(act);
        match act {
            Act::FoldToggle => return self.fold_at_cursor(FoldMove::Toggle),
            Act::FoldOpen => return self.fold_at_cursor(FoldMove::Open),
            Act::FoldClose => return self.fold_at_cursor(FoldMove::Close),
            Act::Zen => return self.toggle_zen(),
            Act::LineToTop => self.update_open(|open| super::Open { scroll: open.selected, ..open }),
            Act::LineToBottom => self.update_open(|open| super::Open { scroll: 0, ..open }),
            Act::Viewed => return self.toggle_viewed(),
            Act::Coverage => return self.toggle_coverage(),
            Act::NextMr | Act::PrevMr => return self.step_mr(Toward::next_if(act == Act::NextMr)),
            Act::NextHunk | Act::PrevHunk => self.review_jump(Toward::next_if(act == Act::NextHunk), |r| matches!(r, Row::Hunk { .. })),
            Act::NextThread | Act::PrevThread => return self.jump_to_marked(Toward::next_if(act == Act::NextThread)),
            Act::NextNotCovered | Act::PrevNotCovered => return self.jump_to_not_covered(Toward::next_if(act == Act::NextNotCovered)),
            _ => self.did_nothing(),
        }
        vec![]
    }

    /// The thread pane has the keys of the right side: what jumps in the diff jumps from there too, and the pane follows.
    fn threads_open(&self) -> bool {
        !self.pipeline_open() && !self.commits_open() && self.open.as_ref().is_some_and(|open| open.pane.is_some())
    }

    fn tree_open(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.tree.is_some())
    }

    pub(super) fn handle_side_key(&mut self, key: KeyEvent) -> Vec<Action> {
        if self.pipeline_open() {
            return self.handle_pipeline_key(key);
        }
        if self.commits_open() {
            return self.handle_commits_key(key);
        }
        if self.tree_open() {
            return self.handle_tree_key(key);
        }
        self.handle_pane_key(key)
    }
}

impl App {
    /// `?`, or the user's key for it, widens the focused pane's keys to every key, then closes the list.
    fn help_key(&self, open: Help, key: KeyEvent) -> Option<Help> {
        if self.is_help_key(key) {
            return (!open.every_key).then_some(Help { scroll: 0, every_key: true });
        }
        let last = help::last_row(self, open.every_key);
        scroll_key(open.scroll, last, key).map(|scroll| Help { scroll, ..open })
    }

    fn is_help_key(&self, key: KeyEvent) -> bool {
        let crate::keymap::Feed::Keys(keys) = self.keymap.feed(None, key) else { return false };
        keys.first().is_some_and(|k| act::act_in(Pane::Anywhere, *k) == Some(Act::Help))
    }
}

/// The row a moving action lands on from `row`, kept at or under `last`, a full page being `page` rows; `None` for any other action.
pub(super) fn moved_row(act: Act, row: usize, last: usize, page: usize) -> Option<usize> {
    let half = HALF_PAGE.unsigned_abs();
    let moved = match act {
        Act::MoveDown => row.saturating_add(1),
        Act::MoveUp => row.saturating_sub(1),
        Act::PageDown => row.saturating_add(half),
        Act::PageUp => row.saturating_sub(half),
        Act::FullPageDown => row.saturating_add(page),
        Act::FullPageUp => row.saturating_sub(page),
        Act::Top => 0,
        Act::Bottom => last,
        _ => return None,
    };
    Some(moved.min(last))
}

/// The scroll a moving key gives on a page with no pane of its own to measure, kept at or under `last`; `None` for any other key.
pub(super) fn scroll_key(scroll: usize, last: usize, key: KeyEvent) -> Option<usize> {
    moved_row(act::act_in(Pane::Page, key)?, scroll, last, 2 * HALF_PAGE.unsigned_abs())
}

/// `PageDown` pages down as `ctrl-f` does and `PageUp` up as `ctrl-b`, as in a pager; space keeps
/// the half page of `ctrl-d`. Wherever no text is typed.
fn paged(key: KeyEvent) -> KeyEvent {
    match (key.code, key.modifiers) {
        (KeyCode::PageDown, _) => KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
        (KeyCode::PageUp, _) => KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL),
        (KeyCode::Char(' '), KeyModifiers::NONE) => KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        _ => key,
    }
}

/// The rows a full page moves in a pane drawn on `area`: those inside its border but the kept ones,
/// or twice a half page before the pane was ever drawn.
pub(super) fn full_page(area: Rect) -> isize {
    if area.is_empty() {
        return 2 * HALF_PAGE;
    }
    area.height.saturating_sub(2 + KEPT_ROWS).max(1) as isize
}

/// `ctrl-k` and `⌘k` open the palette on MRs; `⌘⇧k`, where the terminal tells it apart, on commands.
fn palette_key(key: KeyEvent) -> Option<Mode> {
    use crate::tui::palette::Mode;
    let k = matches!(key.code, KeyCode::Char('k' | 'K'));
    let command = key.modifiers.contains(KeyModifiers::SUPER);
    match (k, command, key.modifiers.contains(KeyModifiers::SHIFT) || key.code == KeyCode::Char('K')) {
        (true, true, true) => Some(Mode::Commands),
        (true, true, false) => Some(Mode::Mrs),
        _ if key.code == KeyCode::Char('k') && key.modifiers.contains(KeyModifiers::CONTROL) => Some(Mode::Mrs),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;
    use ratatui::layout::Rect;

    #[test]
    fn the_removed_keys_do_nothing() {
        let mut queue = with_queue();
        let before = (queue.queue_rows().len(), queue.queue_view_label());
        assert_eq!(press(&mut queue, "S"), vec![]);
        assert_eq!((queue.queue_rows().len(), queue.queue_view_label()), before, "no grouping by author");
        for keys in ["zh", "zM", "zR", "]N", "[N", "]f", "[f", "]r", "[r"] {
            let mut app = with_review();
            let before = (app.open.as_ref().unwrap().selected, app.open.as_ref().unwrap().review.fold.clone());
            assert_eq!(press(&mut app, keys), vec![], "{keys}");
            let after = (app.open.as_ref().unwrap().selected, app.open.as_ref().unwrap().review.fold.clone());
            assert_eq!(after, before, "{keys} leaves the diff as it was");
        }
        let mut pane = with_review();
        press(&mut pane, "T");
        let note = pane.open.as_ref().unwrap().pane.as_ref().unwrap().note;
        press(&mut pane, "JK");
        assert_eq!(pane.open.as_ref().unwrap().pane.as_ref().unwrap().note, note, "no thread jumps in the pane");
    }

    #[test]
    fn the_second_key_of_two_with_ctrl_does_nothing() {
        let mut app = with_review();
        press(&mut app, "z");
        assert_eq!(app.handle_key(ctrl('a')), vec![], "`z` then `^a` is not `za`");
        assert!(app.open.as_ref().unwrap().review.fold.file_is_open("src/pay/charge.rs"));
        assert_eq!(app.pending, None, "the prefix is spent");
    }

    #[test]
    fn r_refreshes_once_and_o_y_take_the_mr_url() {
        let mut app = with_queue();
        assert_eq!(press(&mut app, "r"), vec![Action::LoadQueue { scope: None, from_cache: false }]);
        assert_eq!(press(&mut app, "r"), vec![], "not while one is in flight");
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: sections(), opened: HashMap::new(), cached: false });
        let url = "https://gitlab.com/acme/widgets/-/merge_requests/42".to_owned();
        assert_eq!(press(&mut app, "o"), vec![Action::OpenUrl(url.clone())]);
        assert_eq!(press(&mut app, "y"), vec![Action::Copy { text: url.clone(), done: format!("copied {url}") }]);
    }

    #[test]
    fn h_l_and_esc_move_the_focus() {
        let mut app = with_review();
        press(&mut app, "h");
        assert_eq!(app.focus, Focus::Queue);
        press(&mut app, "l");
        assert_eq!(app.focus, Focus::Review);
        press(&mut app, "l");
        assert_eq!(app.focus, Focus::Side, "the file row opens its threads off the diff");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Review, "esc closes the pane first");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.focus, Focus::Queue);
    }

    #[test]
    fn help_and_quit() {
        let mut app = app();
        press(&mut app, "?");
        assert_eq!(app.help, Some(Help::default()));
        press(&mut app, "jjk");
        assert_eq!(app.help, Some(Help { scroll: 1, every_key: false }), "moving keys scroll the list");
        press(&mut app, "G");
        assert_eq!(app.help, Some(Help { scroll: crate::tui::help::last_row(&app, false), every_key: false }));
        press(&mut app, "?");
        assert_eq!(app.help, Some(Help { scroll: 0, every_key: true }), "a second `?` lists every key from the top");
        press(&mut app, "G");
        assert_eq!(app.help.map(|h| h.scroll), Some(crate::tui::help::last_row(&app, true)));
        press(&mut app, "?");
        assert_eq!(app.help, None, "`?` on every key closes it");
        press(&mut app, "?x");
        assert_eq!(app.help, None, "any other key closes it");
        app.handle_key(ctrl('c'));
        app.handle_key(ctrl('c'));
        assert!(app.should_quit);
    }

    /// The group titles the open key list shows, as its uppercase headers.
    fn help_titles(app: &mut App) -> Vec<&'static str> {
        let screen = render(app, 160, 60);
        crate::tui::help::GROUPS.iter().map(|g| g.title()).filter(|t| screen.contains(&format!("  {} ", t.to_uppercase()))).collect()
    }

    #[test]
    fn the_first_question_mark_lists_the_keys_of_the_focused_pane_and_the_second_every_key() {
        let mut queue = with_queue();
        press(&mut queue, "?");
        assert_eq!(help_titles(&mut queue), ["move", "queue", "search & app"]);
        let mut diff = with_review();
        assert_eq!(diff.focus, Focus::Review);
        press(&mut diff, "?");
        assert_eq!(help_titles(&mut diff), ["move", "view", "comment & publish", "search & app"]);
        let mut thread = with_review();
        walk_to_any_thread(&mut thread, Toward::Next);
        thread.handle_key(code(KeyCode::Enter));
        assert_eq!(thread.focus, Focus::Side);
        press(&mut thread, "?");
        assert_eq!(help_titles(&mut thread), ["comment & publish", "thread pane", "search & app"]);
        press(&mut thread, "?");
        assert_eq!(help_titles(&mut thread), crate::tui::help::GROUPS.map(crate::act::Group::title));
        thread.handle_key(code(KeyCode::Esc));
        assert_eq!(thread.help, None);
    }

    #[test]
    fn right_from_the_queue_opens_the_selected_mr_like_enter() {
        let mut app = with_queue();
        assert_eq!(press(&mut app, "l"), vec![Action::Open(mr_key())]);
        assert_eq!(app.focus, Focus::Review);
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: None });
        press(&mut app, "hj");
        let next = app.selected_mr().unwrap().key();
        assert_ne!(next, mr_key());
        assert_eq!(press(&mut app, "l"), vec![Action::Open(next)], "the diff must follow the queue row, never show the previous MR");
        assert_eq!(app.focus, Focus::Review);
    }

    fn with_keys(toml: &str) -> App {
        let mut app = with_review();
        app.keymap = keymap(toml);
        app
    }

    #[test]
    fn with_the_azerty_preset_parentheses_jump_like_brackets() {
        let mut plain = with_review();
        let before = plain.open.as_ref().unwrap().row().cloned();
        press(&mut plain, ")f");
        assert_eq!(plain.open.as_ref().unwrap().row().cloned(), before, "without the preset `)f` does nothing");
        let mut app = with_keys(r#"layout = "azerty""#);
        press(&mut app, ")c)c)n");
        assert_eq!(app.open.as_ref().unwrap().row(), Some(&Row::Header), "`)c` twice then `)n`, as `]c]c]n` would");
        press(&mut app, "]c");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Hunk { index: 0, .. })), "brackets keep working");
    }

    #[test]
    fn with_no_search_n_and_capital_n_jump_between_open_threads_like_brackets() {
        let row = |app: &App| app.open.as_ref().unwrap().row().cloned();
        for (letter, brackets) in [("n", "]n"), ("N", "[n"), ("nn", "]n]n"), ("Nn", "[n]n")] {
            let mut typed = with_review();
            let mut jumped = with_review();
            press(&mut typed, letter);
            press(&mut jumped, brackets);
            assert_eq!(row(&typed), row(&jumped), "{letter} as {brackets}");
        }
        let mut zen = with_review();
        let mut bracket_zen = with_review();
        press(&mut zen, "zzn");
        press(&mut bracket_zen, "zz]n");
        assert_eq!(row(&zen), row(&bracket_zen), "in zen too");
    }

    #[test]
    fn with_a_live_search_n_and_capital_n_still_step_through_the_matches() {
        let mut app = with_review();
        press(&mut app, "/client");
        app.handle_key(code(KeyCode::Enter));
        let first = app.open.as_ref().unwrap().selected;
        let mut thread = with_review();
        thread.open = app.open.clone();
        press(&mut thread, "]n");
        press(&mut app, "n");
        let after_n = app.open.as_ref().unwrap().selected;
        assert_ne!(after_n, first);
        assert_ne!(after_n, thread.open.as_ref().unwrap().selected, "the next match, not the next thread");
        press(&mut app, "N");
        assert_eq!(app.open.as_ref().unwrap().selected, first);
        app.handle_key(code(KeyCode::Esc));
        press(&mut app, "n");
        assert_eq!(app.open.as_ref().unwrap().row(), thread.open.as_ref().unwrap().row(), "once esc clears it, n is ]n again");
    }

    #[test]
    fn a_bound_key_does_what_its_action_does_and_a_two_key_one_waits() {
        let mut app = with_keys(r#"bind = { next_hunk = "F", next_file = ["ft", "ctrl-e"] }"#);
        let mut tabbed = with_review();
        press(&mut app, "F");
        press(&mut tabbed, "]c");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Hunk { index: 0, .. })));
        press(&mut app, "f");
        assert!(app.held.is_some(), "`f` waits for its second key");
        press(&mut app, "t");
        assert!(app.held.is_none());
        tabbed.handle_key(code(KeyCode::Tab));
        assert_eq!(app.open.as_ref().unwrap().row(), tabbed.open.as_ref().unwrap().row(), "`ft` is `tab`");
        app.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL));
        tabbed.handle_key(code(KeyCode::Tab));
        assert_eq!(app.open.as_ref().unwrap().row(), tabbed.open.as_ref().unwrap().row(), "`ctrl-e` is `tab` too");
    }

    #[test]
    fn a_key_bound_to_help_widens_and_closes_the_list_like_the_question_mark() {
        let mut app = with_queue();
        app.keymap = keymap("[bind]\nhelp = \"F\"");
        press(&mut app, "F");
        assert_eq!(app.help, Some(Help::default()));
        press(&mut app, "F");
        assert_eq!(app.help, Some(Help { scroll: 0, every_key: true }));
        press(&mut app, "F");
        assert_eq!(app.help, None);
    }

    #[test]
    fn page_keys_page_like_their_ctrl_key_and_count_as_it() {
        let selected = |app: &App| app.open.as_ref().unwrap().selected;
        let after = |key: KeyEvent| {
            let mut app = with_long_review();
            app.handle_key(key);
            selected(&app)
        };
        assert_eq!((after(code(KeyCode::PageDown)), after(key(' '))), (after(ctrl('f')), after(ctrl('d'))));
        let mut paged = counting();
        paged.handle_key(code(KeyCode::PageDown));
        paged.handle_key(code(KeyCode::PageUp));
        assert_eq!(selected(&paged), selected(&with_long_review()));
        let counts = paged.take_usage().unwrap();
        assert_eq!((counts.actions.get("full_page_down"), counts.actions.get("full_page_up")), (Some(&1), Some(&1)));
    }

    #[test]
    fn ctrl_f_and_ctrl_b_move_the_diff_cursor_by_the_rows_the_pane_shows() {
        let mut app = with_long_review();
        render(&mut app, 120, 30);
        let top = app.open.as_ref().unwrap().selected;
        let page = usize::from(app.areas.review.height - app.drawn.diff_header) - 4;
        app.handle_key(ctrl('f'));
        assert_eq!(app.open.as_ref().unwrap().selected, top + page);
        app.handle_key(ctrl('b'));
        assert_eq!(app.open.as_ref().unwrap().selected, top);
    }

    #[test]
    fn a_moving_action_lands_inside_the_list_and_any_other_is_no_move() {
        use crate::act::Act;
        let moved = |act| super::moved_row(act, 15, 20, 7);
        assert_eq!((moved(Act::MoveDown), moved(Act::MoveUp)), (Some(16), Some(14)));
        assert_eq!((moved(Act::PageDown), moved(Act::PageUp)), (Some(20), Some(5)));
        assert_eq!((moved(Act::FullPageDown), moved(Act::FullPageUp)), (Some(20), Some(8)));
        assert_eq!((moved(Act::Top), moved(Act::Bottom)), (Some(0), Some(20)));
        assert_eq!(moved(Act::Open), None);
    }

    #[test]
    fn a_page_down_from_the_very_end_stays_there() {
        let end = usize::MAX;
        for key in [ctrl('f'), ctrl('d'), key('j')] {
            assert_eq!(super::scroll_key(end, end, key), Some(end), "{key:?}");
        }
    }

    #[test]
    fn a_full_page_keeps_two_rows_inside_the_border_and_is_twice_a_half_page_before_any_frame() {
        assert_eq!(super::full_page(Rect::new(0, 0, 80, 24)), 24 - 2 - 2);
        assert_eq!(super::full_page(Rect::new(0, 0, 80, 3)), 1);
        assert_eq!(super::full_page(Rect::default()), 2 * super::HALF_PAGE);
    }
}

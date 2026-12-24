//! The mouse wheel scrolls the pane under the pointer, as its arrow keys would, and leaves the focus where it is.
//! Over an overlay the wheel scrolls it as its arrow keys would, but never edits what is typed, and only its links answer a click.
//! A drag with the left button selects the text of the pane it starts in and copies it on release.
//! A click on a link opens it: the terminal hands revu the clicks, so it no longer opens links itself.
//! A click on a list row picks it, and a click on the picked row does what `enter` does on it, or opens the diff of an MR that may do a step.
//! A click on a label of the tap bar presses its keys.
use super::receiver::Receiver;
use super::{Action, App, Focus, Pane, Tree};
use crate::tui::drag::Drag;
use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use vtui::toward::Toward;

/// Rows of the diff or of a page one notch of the wheel moves; a list moves one item.
pub(super) const NOTCH_ROWS: usize = 3;

/// Where each pane was drawn in the last frame; a hidden pane has no area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Areas {
    pub(crate) queue: Rect,
    /// The tracks, or the steps of one.
    pub(crate) tracks: Rect,
    /// The story of a track's step, which has no cursor.
    pub(crate) story: Rect,
    pub(crate) review: Rect,
    pub(crate) side: Rect,
}

impl Areas {
    /// The diff and the right pane were both on screen.
    pub(super) fn both_shown(self) -> bool {
        !self.review.is_empty() && !self.side.is_empty()
    }

    fn under(self, at: Position) -> Option<Focus> {
        [(self.queue, Focus::Queue), (self.tracks, Focus::Tracks), (self.review, Focus::Review), (self.side, Focus::Side)]
            .into_iter()
            .find_map(|(area, pane)| area.contains(at).then_some(pane))
    }
}

/// The lists a click can pick a row in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum List {
    Queue,
    Tracks,
    Tree,
    Threads,
}

/// A list row as the last frame drew it: which list, and the index its cursor takes on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ListRow {
    pub(crate) area: Rect,
    pub(crate) list: List,
    pub(crate) index: usize,
}

impl App {
    /// The wheel, a left drag, a click on a link or on a list row; over an overlay the wheel and its links answer, over a prompt nothing.
    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent) -> Vec<Action> {
        let actions = self.route_mouse(mouse);
        self.after_input(actions)
    }

    fn route_mouse(&mut self, mouse: MouseEvent) -> Vec<Action> {
        self.count_input();
        let at = Position::new(mouse.column, mouse.row);
        if self.confirm.is_some() || self.react.is_some() {
            return vec![];
        }
        if let Some(toward) = notch(mouse.kind) {
            return if self.modal() { self.wheel_overlay(toward) } else { self.wheel(at, toward) };
        }
        if self.modal() {
            let released = matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left));
            return self.link_at(at).filter(|_| released).map(|url| vec![Action::OpenUrl(url)]).unwrap_or_default();
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.pressed = Some(at);
                self.drag = Drag::start(&self.drawn.text_rows, at);
                vec![]
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                self.drag = self.drag.map(|drag| drag.moved_to(&self.drawn.text_rows, at));
                vec![]
            }
            MouseEventKind::Up(MouseButton::Left) => self.release(at),
            _ => vec![],
        }
    }

    fn wheel(&mut self, at: Position, toward: Toward) -> Vec<Action> {
        self.drag = None;
        if self.areas.story.contains(at) {
            self.count_scroll(Focus::Tracks);
            self.tracks.scroll_story(toward);
            return vec![];
        }
        let Some(pane) = self.areas.under(at) else { return vec![] };
        self.repeat = None;
        self.count_scroll(pane);
        let times = if pane == Focus::Review { NOTCH_ROWS } else { 1 };
        let moved: Vec<Action> = (0..times).flat_map(|_| self.pane_key(pane, arrow(toward))).collect();
        if pane != Focus::Queue {
            return moved;
        }
        [moved, self.show_selected_worktree()].concat()
    }

    /// A page scrolls as the diff does and publish and share take one arrow, in every stage of share; the palette
    /// moves its highlight alone, and a prompt or a box being typed in takes nothing.
    fn wheel_overlay(&mut self, toward: Toward) -> Vec<Action> {
        let times = match self.receiver() {
            Receiver::Palette => {
                self.count_scroll(self.focus);
                self.wheel_palette(toward);
                return vec![];
            }
            Receiver::Help(_) | Receiver::Brief | Receiver::NewsPage => NOTCH_ROWS,
            Receiver::Share | Receiver::Publish => 1,
            Receiver::Confirm | Receiver::React | Receiver::Compose | Receiver::Filter | Receiver::Search | Receiver::Panes => 0,
        };
        if times > 0 {
            self.count_scroll(self.focus);
        }
        (0..times).flat_map(|_| self.route_key(arrow(toward))).collect()
    }

    /// A release where the press was is a click, on a link, a label of the tap bar or a list row; any other ends
    /// the drag.
    fn release(&mut self, at: Position) -> Vec<Action> {
        if self.pressed.take() != Some(at) {
            return self.copy_drag();
        }
        self.drag = None;
        if let Some(url) = self.link_at(at) {
            return vec![Action::OpenUrl(url)];
        }
        self.tap_at(at).unwrap_or_else(|| self.click_row(at))
    }

    /// The row takes the cursor and its pane the keys; on the row the cursor is already on, `enter`, or right on
    /// an MR that may do a step: `enter` would answer for it, and a click only opens.
    /// While text is being typed the keys belong to it, so rows do not answer.
    fn click_row(&mut self, at: Position) -> Vec<Action> {
        if self.input.is_some() || self.filtering {
            return vec![];
        }
        let Some(row) = self.drawn.list_rows.iter().find(|row| row.area.contains(at)).copied() else { return vec![] };
        self.focus = row.list.pane();
        if self.picked(row.list) == Some(row.index) {
            if row.list == List::Tracks && self.tracks.guess_here().is_some() {
                return self.enter_from_tracks();
            }
            return self.pane_key(self.focus, KeyEvent::from(KeyCode::Enter));
        }
        self.pick(row.list, row.index);
        vec![]
    }

    fn picked(&self, list: List) -> Option<usize> {
        let open = self.open.as_ref();
        match list {
            List::Queue => Some(self.queue_selected),
            List::Tracks => Some(self.tracks.selected()),
            List::Tree => open?.tree.as_ref().map(|tree| tree.selected),
            List::Threads => open?.pane.as_ref().map(|pane| pane.note),
        }
    }

    fn pick(&mut self, list: List, index: usize) {
        match list {
            List::Queue => self.queue_selected = index,
            List::Tracks => self.tracks.select(index),
            List::Tree => self.update_open(|open| {
                let tree = open.tree.clone().map(|tree| Tree { selected: index, ..tree });
                open.with_tree(tree)
            }),
            List::Threads => self.update_open(|open| {
                let pane = open.pane.clone().map(|pane| Pane { note: index, ..pane });
                open.with_pane(pane)
            }),
        }
    }

    fn link_at(&self, at: Position) -> Option<String> {
        let covers = |link: &&crate::tui::ui::Link| {
            let width = u16::try_from(link.text.chars().count()).unwrap_or(u16::MAX);
            link.y == at.y && (link.x..link.x.saturating_add(width)).contains(&at.x)
        };
        self.drawn.links.iter().find(covers).map(|link| link.url.clone())
    }

    /// A release ends the drag: the text goes to the clipboard, the highlight stays until the next key or click.
    fn copy_drag(&mut self) -> Vec<Action> {
        self.drag = self.drag.filter(|drag| !drag.is_click());
        let Some(text) = self.drag.map(|drag| drag.text(&self.drawn.text_rows)).filter(|text| !text.is_empty()) else {
            return vec![];
        };
        let lines = text.lines().count();
        vec![Action::Copy { text, done: format!("copied {lines} line{}", if lines == 1 { "" } else { "s" }) }]
    }

    fn pane_key(&mut self, pane: Focus, key: KeyEvent) -> Vec<Action> {
        match pane {
            Focus::Queue => self.handle_queue_key(key),
            Focus::Tracks => self.handle_tracks_key(key),
            Focus::Review => self.handle_review_key(key),
            Focus::Side => self.handle_side_key(key),
        }
    }

    /// An overlay holds the screen: help, publish, the cover, the news page, the palette or a share preview.
    pub(crate) fn modal(&self) -> bool {
        let page = self.brief.is_some() || self.news_page.is_some();
        self.help.is_some() || self.publish.is_some() || page || self.palette.is_some() || self.sharing.is_some()
    }
}

/// Which way a notch of the wheel goes; none for any other mouse event.
fn notch(kind: MouseEventKind) -> Option<Toward> {
    match kind {
        MouseEventKind::ScrollDown => Some(Toward::Next),
        MouseEventKind::ScrollUp => Some(Toward::Previous),
        _ => None,
    }
}

fn arrow(toward: Toward) -> KeyEvent {
    KeyEvent::from(if toward == Toward::Next { KeyCode::Down } else { KeyCode::Up })
}

impl List {
    fn pane(self) -> Focus {
        match self {
            Self::Queue => Focus::Queue,
            Self::Tracks => Focus::Tracks,
            Self::Tree | Self::Threads => Focus::Side,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{List, ListRow};
    use crate::review::tree::TreeRow;
    use crate::tui::app::test_support::*;

    #[test]
    fn the_wheel_scrolls_the_pane_under_the_pointer_and_leaves_the_focus() {
        let mut app = with_long_review();
        let mut walked = with_long_review();
        render(&mut app, 160, 30);
        wheel(&mut app, true, 80, 10);
        press(&mut walked, "jjj");
        assert_eq!(app.open.as_ref().unwrap().selected, walked.open.as_ref().unwrap().selected, "a notch is three rows of the diff");
        let queue_row = app.queue_selected;
        wheel(&mut app, true, 5, 5);
        assert_ne!(app.queue_selected, queue_row, "the queue moves under the pointer");
        assert_eq!(app.focus, Focus::Review, "the keys stay in the diff");
        wheel(&mut app, false, 5, 5);
        assert_eq!(app.queue_selected, queue_row);
    }

    #[test]
    fn the_wheel_scrolls_help_as_three_arrows_would() {
        let mut app = with_long_review();
        let mut walked = with_long_review();
        render(&mut app, 160, 30);
        let before = app.open.as_ref().unwrap().selected;
        press(&mut app, "?");
        wheel(&mut app, true, 80, 10);
        press(&mut walked, "?jjj");
        assert_ne!(app.help.map(|help| help.scroll), Some(0), "the help scrolled");
        assert_eq!(app.help, walked.help);
        assert_eq!(app.open.as_ref().unwrap().selected, before);
    }

    #[test]
    fn the_wheel_moves_the_palette_cursor_one_row_a_notch() {
        let mut app = with_queue();
        press_keys(&mut app, &[ctrl_k()]);
        wheel(&mut app, true, 80, 10);
        assert_eq!(app.palette.as_ref().unwrap().selected, 1);
    }

    #[test]
    fn the_wheel_moves_the_command_list_and_leaves_the_typed_line() {
        let mut app = with_queue();
        press(&mut app, ":");
        press(&mut app, "re");
        wheel(&mut app, true, 80, 10);
        let palette = app.palette.as_ref().unwrap();
        assert_eq!((palette.input(), palette.selected), ("re", 1));
    }

    #[test]
    fn the_wheel_does_not_complete_the_argument_being_typed() {
        let mut app = with_queue();
        press(&mut app, ":");
        press(&mut app, "go ");
        wheel(&mut app, true, 80, 10);
        assert_eq!(app.palette.as_ref().unwrap().input(), "go ");
    }

    #[test]
    fn the_wheel_up_on_an_empty_command_line_recalls_nothing() {
        let mut app = with_queue();
        app.palette_history = vec!["help".to_owned()];
        press(&mut app, ":");
        wheel(&mut app, false, 80, 10);
        assert_eq!(app.palette.as_ref().unwrap().input(), "");
    }

    #[test]
    fn walking_history_then_a_wheel_notch_leaves_the_line_and_what_enter_runs() {
        let recalled = || {
            let mut app = with_queue();
            app.palette_history = vec!["re".to_owned()];
            press(&mut app, ":");
            app.handle_key(code(KeyCode::Up));
            app
        };
        let mut app = recalled();
        let mut still = recalled();
        wheel(&mut app, true, 80, 10);
        assert_eq!(app.palette, still.palette);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), still.handle_key(code(KeyCode::Enter)));
        assert_eq!(app.palette, still.palette);
    }

    #[test]
    fn a_box_being_typed_in_over_an_overlay_ignores_the_wheel() {
        let mut app = with_review();
        on_line(&mut app);
        press(&mut app, "c");
        press(&mut app, "looks good");
        app.open_palette(crate::tui::palette::Mode::Mrs);
        let before = (app.input.clone(), app.palette.clone());
        assert_eq!(wheel(&mut app, true, 80, 10), vec![]);
        assert_eq!((app.input, app.palette), before);
    }

    #[test]
    fn a_click_without_a_drag_or_from_the_gutter_copies_nothing() {
        use crossterm::event::{MouseButton, MouseEventKind};
        let mut app = with_review();
        let at = spot(&mut app, "let client = Client::new()", 120, 24);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), at);
        assert_eq!(mouse(&mut app, MouseEventKind::Up(MouseButton::Left), at), vec![]);
        assert!(app.drag.is_none());
        let gutter = (at.0 - 8, at.1);
        assert_eq!(drag(&mut app, gutter, (at.0 + 5, at.1), 120, 24), vec![]);
    }

    #[test]
    fn a_click_on_a_link_opens_it_and_a_drag_over_it_does_not() {
        use crossterm::event::{MouseButton, MouseEventKind};
        let mut app = with_review();
        render(&mut app, 160, 30);
        let title = app.drawn.links.iter().find(|link| link.text == "acme/widgets!42").expect("the diff's title links to the MR").clone();
        let at = (title.x + 3, title.y);
        mouse(&mut app, MouseEventKind::Down(MouseButton::Left), at);
        assert_eq!(mouse(&mut app, MouseEventKind::Up(MouseButton::Left), at), vec![Action::OpenUrl(title.url)]);
        let code = spot(&mut app, "let client = Client::new()", 160, 30);
        let dragged = drag(&mut app, code, at, 160, 30);
        assert!(dragged.iter().all(|action| !matches!(action, Action::OpenUrl(_))), "{dragged:?}");
    }

    /// The first row of `list` drawn that its cursor is not on.
    fn other_row(app: &mut App, list: List) -> ListRow {
        render(app, 160, 30);
        let picked = app.picked(list);
        *app.drawn.list_rows.iter().find(|row| row.list == list && Some(row.index) != picked).expect("a row besides the picked one")
    }

    #[test]
    fn a_click_on_a_queue_row_picks_it_and_a_second_click_opens_its_mr() {
        let mut app = with_queue();
        app.focus = Focus::Review;
        let row = other_row(&mut app, List::Queue);
        assert_eq!(click_row(&mut app, row.list, row.index), vec![]);
        assert_eq!((app.queue_selected, app.focus), (row.index, Focus::Queue));
        let key = app.selected_mr().expect("an MR row").key();
        assert_eq!(click_row(&mut app, row.list, row.index), vec![Action::Open(key)]);
        assert_eq!(app.focus, Focus::Review, "the MR opens in the diff");
    }

    #[test]
    fn a_drag_over_queue_rows_picks_and_opens_nothing() {
        let mut app = with_queue();
        let row = other_row(&mut app, List::Queue);
        let before = app.queue_selected;
        let from = (row.area.right() - 1, row.area.y);
        assert_eq!(drag(&mut app, (from.0 - 1, from.1), from, 160, 30), vec![]);
        assert_eq!(app.queue_selected, before);
    }

    #[test]
    fn rows_do_not_answer_while_the_filter_is_typed() {
        let mut app = with_queue();
        let row = other_row(&mut app, List::Queue);
        let before = app.queue_selected;
        press(&mut app, "/");
        assert_eq!(click_row(&mut app, row.list, row.index), vec![]);
        assert_eq!(app.queue_selected, before);
    }

    #[test]
    fn a_click_on_a_tree_row_picks_it_and_a_second_click_shows_the_file() {
        let with_tree = || {
            let mut app = with_review();
            press(&mut app, "t");
            app.focus = Focus::Review;
            app
        };
        let mut app = with_tree();
        render(&mut app, 160, 30);
        let picked = app.picked(List::Tree);
        let rows = app.kept.tree_rows(app.open.as_ref().unwrap()).to_vec();
        let unpicked_file =
            |row: &&ListRow| row.list == List::Tree && Some(row.index) != picked && matches!(rows[row.index], TreeRow::File { .. });
        let row = *app.drawn.list_rows.iter().find(unpicked_file).expect("a file besides the picked row");
        click_row(&mut app, row.list, row.index);
        assert_eq!((app.picked(List::Tree), app.focus), (Some(row.index), Focus::Side));
        let mut walked = with_tree();
        walked.pick(List::Tree, row.index);
        walked.focus = Focus::Side;
        walked.handle_key(code(KeyCode::Enter));
        click_row(&mut app, row.list, row.index);
        assert_eq!(app.focus, Focus::Review);
        assert_eq!(app.open.as_ref().unwrap().selected, walked.open.as_ref().unwrap().selected, "the diff's cursor lands as enter puts it");
    }

    #[test]
    fn a_click_on_a_listed_thread_picks_it_and_a_second_click_jumps_to_its_line() {
        let with_list = || {
            let mut app = with_review();
            press(&mut app, "T");
            app
        };
        let mut app = with_list();
        render(&mut app, 160, 30);
        let row = *app.drawn.list_rows.iter().rfind(|row| row.list == List::Threads).expect("a listed thread");
        let before = app.open.as_ref().unwrap().selected;
        click_row(&mut app, row.list, row.index);
        assert_eq!(app.picked(List::Threads), Some(row.index));
        assert_eq!(app.open.as_ref().unwrap().selected, before, "a pick alone leaves the diff where it was");
        let mut walked = with_list();
        walked.pick(List::Threads, row.index);
        walked.handle_key(code(KeyCode::Enter));
        assert_ne!(walked.open.as_ref().unwrap().selected, before, "enter moves the diff's cursor");
        click_row(&mut app, row.list, row.index);
        assert_eq!(app.open.as_ref().unwrap().selected, walked.open.as_ref().unwrap().selected);
    }

    #[test]
    fn a_drag_side_by_side_stays_in_the_half_it_started_in() {
        let mut app = with_review();
        app.focus = Focus::Review;
        press(&mut app, "D");
        let old = spot(&mut app, "let client = Client::new()", 320, 24);
        let new = spot(&mut app, "let client = Client::with_key", 320, 24);
        assert_eq!(old.1, new.1, "both halves on one row");
        let actions = drag(&mut app, (old.0, old.1 - 1), (new.0 + 3, new.1), 320, 24);
        let Some(Action::Copy { text, .. }) = actions.first() else { panic!("a copy: {actions:?}") };
        assert!(text.ends_with("\n    let client = Client::new();"), "{text}");
        assert!(!text.contains("with_key"), "{text}");
    }
}

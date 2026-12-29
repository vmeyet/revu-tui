use super::search::SearchStart;
use super::{Action, App, MrKey, SelectionStart};
use crate::diff::fold::{Fold, FoldMove, FoldState};
use crate::forge::{Kind, LineRef, Sha};
use crate::review::{Draft, Review, Row, Side, WholeFile};
use mrk::link::LinkBase;
use std::sync::Arc;
use std::time::{Duration, Instant};
use vtui::toward::Toward;

/// The MR on screen: the review plus where the reader is in it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Open {
    pub(crate) key: MrKey,
    pub(crate) review: Review,
    pub(crate) rows: Vec<Row>,
    pub(crate) selected: usize,
    pub(crate) scroll: usize,
    /// The cursor jumped to its row and no draw has placed that row yet: the next one shows it with its thread.
    pub(crate) jumped: bool,
    /// The conversations of one place, when the right pane holds them.
    pub(crate) pane: Option<super::pane::Pane>,
    /// How old the painted data was when it came from the cache, and when that was.
    pub(crate) cached: Option<(Instant, Duration)>,
    /// Where the selection starts, when there is one.
    pub(crate) select_from: Option<SelectionStart>,
    /// Where the search being typed started: `esc` goes back to it, and its folds are the ones saved meanwhile.
    pub(super) search_from: Option<SearchStart>,
    /// The file tree, when it holds the right pane.
    pub(crate) tree: Option<super::Tree>,
    /// The CI run, when it holds the right pane.
    pub(crate) pipeline: Option<super::Pipeline>,
    /// The MR's commits, when they hold the right pane.
    pub(crate) commits: Option<super::Commits>,
    /// The commit this diff is of, when it shows one commit over the MR and not the MR itself.
    pub(crate) one_commit: Option<super::OneCommit>,
    /// The Markdown file drawn rendered, when it holds the diff area.
    pub(crate) prose: Option<super::Prose>,
    /// The sticky file row at the last draw, so `za` and `zc` fold that file.
    pub(crate) sticky_file: Option<usize>,
    /// Where the branch was deployed; `None` until the forge was asked.
    pub(crate) deployments: Option<Vec<crate::forge::Deployment>>,
    /// What the tests ran at the head on screen; one commit's diff never asks.
    pub(crate) coverage: Arc<super::CoverageRead>,
    /// Boxed to keep `App` small: clippy caps what a test may put on the stack.
    pub(super) coverage_request: Option<Box<super::CoverageRequest>>,
    /// Why the last look at a local diff failed: what shows may be stale, so the header says so until a look works.
    pub(crate) look_failed: Option<String>,
    /// Where the relative links in its notes lead; `None` leaves them as text.
    pub(crate) link_base: Option<LinkBase>,
}

impl Open {
    pub(crate) fn new(key: MrKey, review: Review, link_base: Option<LinkBase>) -> Self {
        let rows = review.rows();
        let selected = first_selectable(&rows);
        Self {
            key,
            review,
            rows,
            selected,
            scroll: 0,
            jumped: false,
            pane: None,
            cached: None,
            select_from: None,
            search_from: None,
            tree: None,
            pipeline: None,
            commits: None,
            one_commit: None,
            prose: None,
            sticky_file: None,
            deployments: None,
            coverage: Arc::default(),
            coverage_request: None,
            look_failed: None,
            link_base,
        }
    }

    /// Fresh data under the same cursor: the row it was on is found again, else the index is kept.
    /// The reader's inline or side by side choice outlives the refresh; the lines read around hunks and
    /// the selection only while the head stays, and the coverage only while the very same diff does.
    pub(super) fn with_review(self, review: Review) -> Self {
        let same_head = review.mr.refs.head == self.review.mr.refs.head;
        let select_from = self.select_from.filter(|_| same_head);
        let same_diff = same_head && review.files == self.review.files;
        let (coverage, coverage_request) = if same_diff { (self.coverage, self.coverage_request) } else { Default::default() };
        Self { select_from, coverage, coverage_request, ..self }.relaid(|old| Review {
            side_by_side: old.side_by_side,
            wide: old.wide,
            peek: old.peek,
            quiet_whitespace: old.quiet_whitespace,
            threads_in_diff: old.threads_in_diff,
            unfolded: old.unfolded,
            context: if same_head { old.context } else { crate::review::Context::default() },
            ..review
        })
    }

    /// The right pane holds something: threads, the tree, the pipeline or the commits.
    pub(crate) fn side_open(&self) -> bool {
        self.pane.is_some() || self.tree.is_some() || self.pipeline.is_some() || self.commits.is_some()
    }

    /// The right pane shows threads: no file tree, pipeline or commits took their place.
    pub(crate) fn shows_threads(&self) -> bool {
        self.pane.is_some() && self.tree.is_none() && self.pipeline.is_none() && self.commits.is_none()
    }

    /// The right pane given back, for the one that takes it next.
    pub(super) fn without_side(self) -> Self {
        Self { pane: None, tree: None, pipeline: None, commits: None, ..self }
    }

    pub(crate) fn row(&self) -> Option<&Row> {
        self.rows.get(self.selected)
    }

    /// The age of what is on screen, for the `offline` line.
    pub(crate) fn staleness(&self, now: Instant) -> Option<Duration> {
        self.cached.map(|(at, age)| age + now.saturating_duration_since(at))
    }

    /// The cursor on row `index`, reached by stepping: the view moves only as far as it must to show it.
    pub(super) fn move_to(self, index: usize) -> Self {
        Self { selected: index.min(self.rows.len().saturating_sub(1)), jumped: false, ..self }
    }

    /// The cursor on row `index`, far from where it was: the view shows it with the thread under it.
    pub(super) fn jump_to(self, index: usize) -> Self {
        Self { jumped: true, ..self.move_to(index) }
    }

    fn move_by(self, delta: isize) -> Self {
        let on_the_mr = !self.review.conversations(&crate::review::Place::Mr).is_empty();
        let selectable = |i: usize| is_selectable(&self.rows[i], on_the_mr);
        let mut at = self.selected as isize;
        let mut left = delta.abs();
        let step = delta.signum();
        while left > 0 {
            let next = at + step;
            if next < 0 || next >= self.rows.len() as isize {
                break;
            }
            at = next;
            if selectable(at as usize) {
                left -= 1;
            }
        }
        self.move_to(at as usize)
    }

    fn file_row(&self, index: usize) -> Option<usize> {
        self.rows.iter().position(|row| matches!(row, Row::File { index: i, .. } if *i == index))
    }

    /// The cursor on the row of file `index`, as a step: the file it was in, folded under it.
    pub(super) fn on_file_row(self, index: usize) -> Self {
        match self.file_row(index) {
            Some(at) => self.move_to(at),
            None => self,
        }
    }

    /// The cursor on the row of file `index`, as a jump: a file picked from elsewhere.
    pub(super) fn jump_to_file_row(self, index: usize) -> Self {
        match self.file_row(index) {
            Some(at) => self.jump_to(at),
            None => self,
        }
    }

    /// The index of the next row after the cursor that `wanted` accepts, wrapping around; None when there is none.
    fn seek(&self, toward: Toward, wanted: impl Fn(&Row) -> bool) -> Option<usize> {
        let len = self.rows.len();
        (1..len).map(|k| toward.wrapped(self.selected, k, len)).find(|&i| wanted(&self.rows[i]))
    }

    fn fold_target(&self) -> Option<(String, Option<usize>)> {
        let row = self.row()?;
        let file = &self.review.files[row.file()?];
        Some((file.new_path.clone(), row.hunk().map(|(_, hunk)| hunk)))
    }

    /// Laid out again only when `fold` is not the one showing.
    pub(super) fn with_fold(self, fold: FoldState) -> Self {
        if fold == self.review.fold { self } else { self.relaid(|review| review.with_fold(fold)) }
    }

    /// The folds as the reader changes them, which a search being typed gives back changed too.
    fn folding(self, change: impl Fn(&FoldState) -> FoldState) -> Self {
        let fold = change(&self.review.fold);
        let search_from = self.search_from.map(|from| SearchStart { fold: change(&from.fold), ..from });
        Self { search_from, ..self }.with_fold(fold)
    }

    /// The file at `index` and its `hunks`, opened where folded.
    pub(super) fn unfolding(self, index: usize, hunks: &[usize]) -> Self {
        let Some(path) = self.review.files.get(index).map(|file| file.new_path.clone()) else { return self };
        self.folding(|fold| fold.with_opened(&path, hunks))
    }

    fn with_quiet_whitespace(self, quiet: bool) -> Self {
        self.relaid(|review| review.with_quiet_whitespace(quiet))
    }

    /// The drafts `change` makes of the current ones, laid out again.
    pub(super) fn with_drafts_changed(self, change: impl FnOnce(Vec<Draft>) -> Vec<Draft>) -> Self {
        self.relaid(|review| Review { drafts: change(review.drafts.to_vec()).into(), ..review })
    }

    pub(super) fn with_draft_replaced(self, index: usize, draft: Draft) -> Self {
        self.with_drafts_changed(|mut drafts| {
            drafts[index] = draft;
            drafts
        })
    }

    /// The web page of the line under the cursor, the MR's page anywhere else.
    pub(crate) fn line_url(&self, kind: Kind) -> String {
        let mr = &self.review.mr;
        let Some(at) = self.row().and_then(Row::line) else { return mr.web_url.clone() };
        let Some(line) = self.review.line(at) else { return mr.web_url.clone() };
        kind.line_url(&mr.web_url, &self.review.files[at.file].new_path, LineRef { old: line.old, new: line.new })
    }
}

/// Gaps are air, and the header row only holds something when the MR itself has conversations.
fn is_selectable(row: &Row, on_the_mr: bool) -> bool {
    match row {
        Row::Gap => false,
        Row::Header => on_the_mr,
        _ => true,
    }
}

/// Where the cursor starts: the first file, even when the header holds conversations.
pub(super) fn first_selectable(rows: &[Row]) -> usize {
    rows.iter().position(|row| is_selectable(row, false)).unwrap_or(0)
}

/// The side `>` shows after `peek`, or `<` going back: diff, after, before, and round.
fn next_peek(peek: Option<Side>, toward: Toward) -> Option<Side> {
    match (peek, toward) {
        (None, Toward::Next) | (Some(Side::Old), Toward::Previous) => Some(Side::New),
        (Some(Side::New), Toward::Next) | (None, Toward::Previous) => Some(Side::Old),
        (Some(Side::Old), Toward::Next) | (Some(Side::New), Toward::Previous) => None,
    }
}

/// How many lines `+` adds on each side of a hunk.
const CONTEXT_STEP: u32 = 10;
const TOO_NARROW: &str = "side by side needs a wider window";

impl App {
    /// The open MR replaced by what `change` makes of it; nothing happens when none is open.
    pub(super) fn update_open(&mut self, change: impl FnOnce(Open) -> Open) {
        self.open = self.open.take().map(change);
    }

    /// The open MR replaced by what `change` makes of it, only while it is `key`.
    pub(super) fn update_open_of(&mut self, key: &MrKey, change: impl FnOnce(Open) -> Open) {
        self.open = self.open.take().map(|open| if open.key == *key { change(open) } else { open });
    }

    pub(super) fn review_move(&mut self, delta: isize) {
        self.update_open(|open| open.move_by(delta));
    }

    /// Moves to the next row `wanted` accepts, wrapping around.
    pub(super) fn review_jump(&mut self, toward: Toward, wanted: impl Fn(&Row) -> bool) {
        let Some(open) = &self.open else { return };
        match open.seek(toward, wanted) {
            Some(index) => self.update_open(|open| open.jump_to(index)),
            None => self.toast("nothing to jump to"),
        }
    }

    /// Moves to the first row `wanted` accepts, from the top.
    pub(super) fn review_jump_to(&mut self, wanted: impl Fn(&Row) -> bool) {
        let Some(open) = &self.open else { return };
        if let Some(index) = open.rows.iter().position(wanted) {
            self.update_open(|open| open.jump_to(index));
        }
    }

    pub(super) fn review_first(&mut self) {
        self.update_open(|open| {
            let first = first_selectable(&open.rows);
            open.jump_to(first)
        });
    }

    pub(super) fn review_last(&mut self) {
        self.update_open(|open| {
            let last = open.rows.len().saturating_sub(1);
            open.move_to(last)
        });
    }

    /// `za`: the file or hunk under the cursor; `zo` and `zc` only move in one direction.
    /// While a file header is sticky, `za` and `zc` fold that file instead.
    pub(super) fn fold_at_cursor(&mut self, fold_move: FoldMove) -> Vec<Action> {
        if fold_move != FoldMove::Open
            && let Some(actions) = self.fold_sticky_file()
        {
            return actions;
        }
        let Some(open) = &self.open else { return vec![] };
        let Some((path, hunk)) = open.fold_target() else { return vec![] };
        let fold = &open.review.fold;
        let now = hunk.map_or_else(|| fold.file_fold(&path), |index| fold.hunk_fold(&path, index));
        let next = fold_move.after(now);
        if next == now {
            return vec![];
        }
        self.apply_fold(|fold| match hunk {
            Some(index) => fold.with_hunk(&path, index, next),
            None => fold.with_file(&path, next),
        })
    }

    /// Folds the sticky file and puts the cursor on its row, when the cursor sits inside it on a
    /// line; on a hunk row the hunk still folds, as without a sticky header.
    fn fold_sticky_file(&mut self) -> Option<Vec<Action>> {
        let open = self.open.as_ref()?;
        let Row::File { index: file, .. } = open.rows.get(open.sticky_file?)? else { return None };
        let file = *file;
        let row = open.row()?;
        let in_hunk = matches!(row, Row::Line { .. } | Row::Pair { .. } | Row::Context { .. } | Row::Thread { .. });
        if !in_hunk || row.file() != Some(file) {
            return None;
        }
        let path = open.review.files[file].new_path.clone();
        let actions = self.set_file_fold(&path, Fold::Closed);
        self.update_open(|open| Open { sticky_file: None, ..open.on_file_row(file) });
        Some(actions)
    }

    /// One file open or folded, whatever it was, and saved even when its fold was already that one.
    pub(super) fn set_file_fold(&mut self, path: &str, fold: Fold) -> Vec<Action> {
        self.apply_fold(|folds| folds.with_file(path, fold))
    }

    /// One file opened and saved when it was folded; nothing to do or save when it was open.
    pub(super) fn unfold_file(&mut self, path: &str) -> Vec<Action> {
        match &self.open {
            Some(open) if !open.review.fold.file_is_open(path) => self.set_file_fold(path, Fold::Open),
            _ => vec![],
        }
    }

    fn apply_fold(&mut self, change: impl Fn(&FoldState) -> FoldState) -> Vec<Action> {
        let Some(open) = self.open.take() else { return vec![] };
        self.show_and_save(open.folding(change))
    }

    /// `D`: changed words inline, or the old file beside the new one.
    pub(super) fn toggle_side_by_side(&mut self) -> Vec<Action> {
        let Some(open) = self.open.take() else { return vec![] };
        let next = open.relaid(|review| {
            let side_by_side = !review.side_by_side;
            review.with_side_by_side(side_by_side)
        });
        self.toast(match (next.review.side_by_side, next.review.wide) {
            (true, true) => "side by side",
            (true, false) => TOO_NARROW,
            (false, _) => "inline diff",
        });
        self.show_and_save(next)
    }

    /// `>` and `<`: the diff, the code after, the code before, each key the other way round.
    pub(super) fn cycle_peek(&mut self, toward: Toward) -> Vec<Action> {
        let Some(open) = self.open.take() else { return vec![] };
        let next = open.relaid(|review| {
            let peek = next_peek(review.peek, toward);
            review.with_peek(peek)
        });
        self.toast(match next.review.peek {
            Some(Side::Old) => "before",
            Some(Side::New) => "after",
            None => "diff",
        });
        self.open = Some(next);
        vec![]
    }

    /// The diff area is drawn wide enough for two sides, or not: side by side falls back to inline
    /// while it is narrow, saying so once, and comes back when it widens.
    pub(crate) fn fit_diff(&mut self, wide: bool) {
        let Some(open) = self.open.take_if(|o| o.review.wide != wide) else { return };
        let next = open.relaid(|review| review.with_wide(wide));
        if next.review.side_by_side && !wide {
            self.toast(TOO_NARROW);
        }
        self.open = Some(next);
    }

    /// `+`: ten more unchanged lines above and below the hunk under the cursor, read from the whole file.
    pub(super) fn expand_context(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some((file, hunk)) = open.row().and_then(Row::hunk) else {
            self.toast("move into a hunk first");
            return vec![];
        };
        let mut context = open.review.context.clone();
        *context.around.entry((file, hunk)).or_insert(0) += CONTEXT_STEP;
        let path = open.review.files[file].new_path.clone();
        let load = (!context.files.contains_key(&path)).then(|| Action::LoadFile {
            key: open.key.clone(),
            path,
            sha: open.review.mr.refs.head.clone(),
            coloured: open.review.files[file].is_coloured(),
        });
        self.update_open(|open| open.relaid(|review| review.with_context(context)));
        load.into_iter().collect()
    }

    /// A file read whole arrived: the hunks waiting on it show their extra lines, unless a push moved the head since it was asked.
    pub(super) fn apply_file(&mut self, key: &MrKey, path: String, sha: &Sha, file: Arc<WholeFile>) {
        let Some(open) = self.open.take_if(|o| &o.key == key && &o.review.mr.refs.head == sha) else { return };
        self.open = Some(open.relaid(|review| {
            let mut context = review.context.clone();
            context.files.insert(path, file);
            review.with_context(context)
        }));
    }

    /// `W`: lines that changed only in whitespace read as one quiet row, or show as they are.
    pub(super) fn toggle_whitespace(&mut self) {
        let Some(open) = self.open.take() else { return };
        let quiet = !open.review.quiet_whitespace;
        let next = open.with_quiet_whitespace(quiet);
        self.toast(if next.review.quiet_whitespace { "whitespace-only changes hidden" } else { "whitespace changes shown" });
        self.open = Some(next);
    }

    /// Shows `next` and saves what the reader chose in it: folds, viewed files, side by side.
    pub(super) fn show_and_save(&mut self, next: Open) -> Vec<Action> {
        if next.one_commit.is_none() {
            self.count_viewed(&next.key, &next.review);
        }
        self.open = Some(next);
        self.save_state(None).into_iter().collect()
    }

    /// What the reader chose in the open MR and, when given, where the cursor rests. One commit's diff saves
    /// nothing: its folds and its cursor are not the MR's.
    pub(super) fn save_state(&mut self, spot: Option<super::Spot>) -> Option<Action> {
        self.next_save += 1;
        let open = self.open.as_ref().filter(|open| open.one_commit.is_none())?;
        let review = &open.review;
        Some(Action::SaveState {
            key: open.key.clone(),
            order: self.next_save,
            fold: open.search_from.as_ref().map_or(&review.fold, |from| &from.fold).clone(),
            viewed: review.viewed_fingerprints(),
            auto_folded: Arc::clone(&review.auto_folded),
            side_by_side: review.side_by_side,
            spot,
        })
    }

    pub(super) fn enter_review_row(&mut self) -> Vec<Action> {
        if self.toggle_threads_here() || self.open_pane_here() {
            return vec![];
        }
        match self.open.as_ref().and_then(|o| o.row().cloned()) {
            Some(Row::File { .. } | Row::Hunk { .. }) => {
                self.key_did = Some(crate::act::Act::FoldToggle);
                self.fold_at_cursor(FoldMove::Toggle)
            }
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    #[test]
    fn tab_and_brackets_jump_between_files_hunks_and_threads() {
        let mut app = with_review();
        press(&mut app, "]c");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Hunk { index: 0, .. })));
        press(&mut app, "]c");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Hunk { index: 1, .. })));
        app.handle_key(code(KeyCode::Tab));
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::File { index: 1, .. })));
        app.handle_key(code(KeyCode::BackTab));
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::File { index: 0, .. })));
    }

    #[test]
    fn folds_save_state_and_keep_the_cursor_on_the_same_place() {
        let mut app = with_review();
        let actions = press(&mut app, "za");
        assert!(matches!(actions.as_slice(), [Action::SaveState { key, .. }] if *key == mr_key()));
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.row(), Some(&Row::File { index: 0, open: false }));
        assert_eq!(open.rows.len(), 5, "header, gap, file, gap, file");
        assert_eq!(press(&mut app, "zc"), vec![], "already closed");
        press(&mut app, "zo");
        assert!(app.open.as_ref().unwrap().rows.len() > 5);
    }

    #[test]
    fn a_hunk_fold_is_saved_once_until_it_changes() {
        let mut app = with_review();
        press(&mut app, "]c");
        assert_eq!(press(&mut app, "zo"), [], "already open");
        let actions = press(&mut app, "zc");
        assert!(
            matches!(actions.as_slice(), [Action::SaveState { fold, .. }] if !fold.hunk_is_open("src/pay/charge.rs", 0)),
            "{actions:?}"
        );
        assert_eq!(press(&mut app, "zc"), [], "already closed");
    }

    #[test]
    fn o_and_y_on_a_line_use_the_line_url() {
        let mut app = with_review();
        press(&mut app, "]cj");
        let url = match press(&mut app, "y").as_slice() {
            [Action::Copy { text, done }] if *done == format!("copied {text}") => text.clone(),
            other => panic!("{other:?}"),
        };
        let digest = sha1_smol::Sha1::from("src/pay/charge.rs".as_bytes()).digest().to_string();
        assert_eq!(url, format!("https://gitlab.com/acme/widgets/-/merge_requests/42/diffs#{digest}_12_12"));
    }

    #[test]
    fn a_one_word_change_reads_as_one_row_with_its_thread_under_it() {
        let app = with_sum_review();
        let rows = &app.open.as_ref().unwrap().rows;
        let pair = rows.iter().position(|r| matches!(r, Row::Pair { removed: 2, added: 3, .. })).expect("the b line pairs up");
        let open = app.open.as_ref().unwrap();
        assert!(open.review.marker_of(&open.review.markers(), &rows[pair]).is_some(), "the thread on the added line marks the pair");
        let lines: Vec<usize> = rows.iter().filter_map(|r| if let Row::Line { index, .. } = r { Some(*index) } else { None }).collect();
        assert_eq!(lines, vec![0, 1, 4, 5, 6, 7], "the rewritten d line stays on two rows");
    }

    fn row_of(app: &App) -> Option<Row> {
        app.open.as_ref().unwrap().row().cloned()
    }

    #[test]
    fn big_d_sets_the_old_file_beside_the_new_and_back_keeping_the_cursor_and_saving_the_choice() {
        let mut app = with_sum_review();
        walk_to(&mut app, |r| matches!(r, Row::Line { index: 6, .. }));
        let actions = press(&mut app, "D");
        assert!(matches!(actions.as_slice(), [Action::SaveState { side_by_side: true, .. }]), "{actions:?}");
        assert_eq!(app.live_toast().map(|t| t.text.as_str()), Some("side by side"));
        assert!(matches!(row_of(&app), Some(Row::Pair { removed: 5, added: 6, .. })), "the rewritten d line sits beside its old text");
        let actions = press(&mut app, "D");
        assert!(matches!(actions.as_slice(), [Action::SaveState { side_by_side: false, .. }]));
        assert!(matches!(row_of(&app), Some(Row::Line { index: 5, .. })), "{:?}", row_of(&app));
    }

    fn peeked(app: &App) -> Vec<usize> {
        app.open.as_ref().unwrap().rows.iter().filter_map(|r| if let Row::Line { index, .. } = r { Some(*index) } else { None }).collect()
    }

    #[test]
    fn angle_brackets_cycle_the_diff_through_after_and_before_each_the_other_way() {
        let mut app = with_sum_review();
        let diff = app.open.as_ref().unwrap().rows.clone();
        press(&mut app, ">");
        assert_eq!((peeked(&app), app.live_toast().map(|t| t.text.clone())), (vec![0, 1, 3, 4, 6, 7], Some("after".to_owned())));
        press(&mut app, ">");
        assert_eq!((peeked(&app), app.live_toast().map(|t| t.text.clone())), (vec![0, 1, 2, 4, 5, 7], Some("before".to_owned())));
        press(&mut app, ">");
        assert_eq!(app.open.as_ref().unwrap().rows, diff, "back to the diff");
        press(&mut app, "<");
        assert_eq!(peeked(&app), vec![0, 1, 2, 4, 5, 7], "< goes to before first");
        press(&mut app, "<");
        assert_eq!(peeked(&app), vec![0, 1, 3, 4, 6, 7]);
    }

    #[test]
    fn a_peek_keeps_the_cursor_on_its_line_or_on_its_hunk_when_the_line_hides() {
        let mut app = with_sum_review();
        walk_to(&mut app, |r| matches!(r, Row::Line { index: 6, .. }));
        press(&mut app, ">");
        assert!(matches!(row_of(&app), Some(Row::Line { index: 6, .. })), "{:?}", row_of(&app));
        press(&mut app, ">");
        assert!(matches!(row_of(&app), Some(Row::Hunk { index: 0, .. })), "{:?}", row_of(&app));
    }

    #[test]
    fn a_refresh_keeps_the_side_by_side_choice() {
        let mut app = with_sum_review();
        press(&mut app, "D");
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(sum_review()), cached: None });
        assert!(app.open.as_ref().unwrap().review.shows_side_by_side());
    }

    #[test]
    fn side_by_side_falls_back_to_inline_in_a_narrow_diff_saying_so_once() {
        let mut app = with_sum_review();
        press(&mut app, "D");
        app.fit_diff(false);
        let open = app.open.as_ref().unwrap();
        assert!(open.review.side_by_side && !open.rows.iter().any(|r| matches!(r, Row::Pair { removed: 5, .. })), "inline rows");
        assert_eq!(app.live_toast().map(|t| t.text.as_str()), Some("side by side needs a wider window"));
        app.toast("seen");
        app.fit_diff(false);
        assert_eq!(app.live_toast().map(|t| t.text.as_str()), Some("seen"), "no second toast while it stays narrow");
        app.fit_diff(true);
        assert!(app.open.as_ref().unwrap().rows.iter().any(|r| matches!(r, Row::Pair { removed: 5, .. })), "back side by side");
    }

    #[test]
    fn c_on_a_side_by_side_row_comments_the_new_side_and_big_c_the_old_side() {
        let mut app = with_sum_review();
        press(&mut app, "D");
        walk_to(&mut app, |r| matches!(r, Row::Pair { removed: 5, .. }));
        press(&mut app, "c");
        assert_eq!(app.input_label(), "new thread · sum.rs:5");
        app.handle_key(code(KeyCode::Esc));
        press(&mut app, "C");
        assert_eq!(app.input_label(), "new thread · sum.rs:-5");
    }

    #[test]
    fn c_on_a_pair_comments_the_new_side_and_big_c_the_old_side() {
        let mut app = with_sum_review();
        on_pair(&mut app);
        press(&mut app, "c");
        assert_eq!(app.input_label(), "new thread · sum.rs:3");
        app.handle_key(code(KeyCode::Esc));
        press(&mut app, "C");
        assert_eq!(app.input_label(), "new thread · sum.rs:-3");
        app.handle_key(code(KeyCode::Esc));
        press(&mut app, "k");
        press(&mut app, "C");
        assert_eq!(app.input_label(), "", "C only means something on a pair");
    }

    #[test]
    fn v_treats_a_pair_as_its_added_line() {
        let mut app = with_sum_review();
        walk_to(&mut app, |r| matches!(r, Row::Line { index: 1, .. }));
        press(&mut app, "Vjjc");
        let Some(Input::Comment { position }) = &app.input else { panic!("no comment input") };
        let start = position.start.expect("a range");
        assert_eq!((start.new, position.line.new), (Some(2), Some(4)), "from line 2 through the pair to line 4");
    }

    #[test]
    fn moving_and_jumping_step_over_pair_rows_like_lines() {
        let mut app = with_sum_review();
        on_pair(&mut app);
        press(&mut app, "j");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Line { .. })), "no thread row after the pair");
        press(&mut app, "kk");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Line { index: 1, .. })));
        press(&mut app, "[c");
        assert!(matches!(app.open.as_ref().unwrap().row(), Some(Row::Hunk { .. })));
    }

    #[test]
    fn big_w_hides_whitespace_only_changes_and_back() {
        let mut app = with_review();
        press(&mut app, "W");
        assert!(app.open.as_ref().unwrap().review.quiet_whitespace);
        assert!(app.live_toast().unwrap().text.contains("hidden"));
        press(&mut app, "W");
        assert!(!app.open.as_ref().unwrap().review.quiet_whitespace);
    }

    #[test]
    fn equals_loads_the_file_once_and_shows_ten_more_lines_around_the_hunk() {
        let mut app = with_review();
        press(&mut app, "]cj");
        let actions = press(&mut app, "=");
        let open = app.open.clone().unwrap();
        let path = open.review.files[0].new_path.clone();
        assert!(
            matches!(actions.as_slice(), [Action::LoadFile { path: p, sha, .. }] if *p == path && *sha == open.review.mr.refs.head),
            "{actions:?}"
        );
        let text: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        let contexts = |app: &App| app.open.as_ref().unwrap().rows.iter().filter(|r| matches!(r, Row::Context { .. })).count();
        app.apply(Incoming::File { key: mr_key(), path: path.clone(), sha: "01d".into(), file: WholeFile::plain(&text).into() });
        assert_eq!(contexts(&app), 0, "a file read at another head is dropped");
        app.apply(Incoming::File { key: mr_key(), path, sha: "bbbb".into(), file: WholeFile::plain(&text).into() });
        assert_eq!(contexts(&app), 20, "ten above, ten below");
        assert_eq!(press(&mut app, "="), vec![], "the file is read once");
        let screen = render(&mut app, 120, 40);
        assert!(screen.contains("line 2"), "{screen}");
        let pushed = Mr { refs: crate::forge::Refs { head: "cccc".into(), ..mr().refs }, ..mr() };
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(Review::new(pushed, &diffs(), discussions(), &[])), cached: None });
        assert_eq!(contexts(&app), 0, "after a push the lines around hunks are read again");
    }

    fn json_file(path: &str) -> DiffFile {
        DiffFile {
            diff: "@@ -1 +1 @@\n-{\"a\": 1}\n+{\"a\": 2}\n".into(),
            old_path: path.into(),
            new_path: path.into(),
            ..DiffFile::default()
        }
    }

    #[test]
    fn a_folded_file_is_highlighted_only_once_unfolded_and_drawn() {
        let mut app = with_review();
        let review = Review::new(mr(), &[json_file("package-lock.json"), json_file("config.json")], vec![], &["package-lock.json".into()]);
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review), cached: None });
        render(&mut app, 120, 40);
        let coloured =
            |app: &App| app.open.as_ref().unwrap().review.files.iter().map(crate::review::File::coloured_hunks).collect::<Vec<_>>();
        assert_eq!(coloured(&app), [0, 1], "the folded lock file waits, the open file is coloured as drawn");
        walk_to(&mut app, |row| matches!(row, Row::File { index: 0, .. }));
        press(&mut app, "zo");
        assert_eq!(coloured(&app), [0, 1], "unfolding alone highlights nothing");
        let screen = cells(&mut app, 120, 40);
        assert_eq!(coloured(&app), [1, 1]);
        assert_eq!(
            cell_of(&screen, "\"a\"").fg,
            Theme::default().syntax.colour(crate::syntax::Token::String),
            "drawn in its syntax colour"
        );
    }

    const PRICE_DIFF: &str = "@@ -4 +4 @@\n-const unit = 10;\n+const unit = 100;\n";
    const PRICE_TEXT: &str = "/* Prices\n   in cents\n*/\nconst unit = 100;\nconst name = \"book\";\n";

    /// The file the hunk under the cursor asks for with `=`, `text` read as the loader reads it.
    fn expand(app: &mut App, text: &str) {
        let asked = press(app, "=");
        let [Action::LoadFile { key, path, sha, coloured }] = asked.as_slice() else { panic!("{asked:?}") };
        let file = if *coloured { WholeFile::coloured(path, text) } else { WholeFile::plain(text) };
        app.apply(Incoming::File { key: key.clone(), path: path.clone(), sha: sha.clone(), file: file.into() });
    }

    fn colour_of(app: &mut App, text: &str) -> Color {
        cell_of(&cells(app, 120, 40), text).fg
    }

    fn syntax_colour(token: crate::syntax::Token) -> Color {
        Theme::default().syntax.colour(token)
    }

    #[test]
    fn lines_read_around_a_hunk_have_the_syntax_colours_of_the_diff() {
        let mut app = with_review_of("src/price.ts", PRICE_DIFF);
        press(&mut app, "]c");
        expand(&mut app, PRICE_TEXT);
        assert_eq!(colour_of(&mut app, "\"book\""), syntax_colour(crate::syntax::Token::String));
    }

    #[test]
    fn a_comment_that_starts_above_the_lines_read_around_a_hunk_keeps_its_colour() {
        let diff = PRICE_DIFF.replace("-4 +4", "-14 +14");
        let text = format!("/* Prices\n{}   in cents\n*/\nconst unit = 100;\n", "   more\n".repeat(10));
        let mut app = with_review_of("src/price.ts", &diff);
        press(&mut app, "]c");
        expand(&mut app, &text);
        assert!(!render(&mut app, 120, 40).contains("Prices"), "its first line is not shown");
        assert_eq!(colour_of(&mut app, "in cents"), syntax_colour(crate::syntax::Token::Comment));
    }

    #[test]
    fn lines_read_again_after_a_push_have_the_colours_of_the_new_text() {
        let mut app = with_review_of("src/price.ts", PRICE_DIFF);
        press(&mut app, "]c");
        expand(&mut app, PRICE_TEXT);
        let refs = crate::forge::Refs { head: "cccc".into(), ..mr().refs };
        let pushed = app.open.as_ref().unwrap().review.clone().with_mr(Mr { refs, ..mr() });
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(pushed), cached: None });
        expand(&mut app, &PRICE_TEXT.replace("/* Prices", "let a;").replace("*/", "let b;").replace("   in cents", "const cents = 1;"));
        assert_eq!(colour_of(&mut app, "const cents"), syntax_colour(crate::syntax::Token::Keyword));
    }

    #[test]
    fn lines_read_around_a_hunk_stay_plain_when_the_diff_is() {
        let large = DiffFile { too_large: true, ..json_file("src/price.ts") };
        let unknown = json_file("src/price.xyz");
        for file in [DiffFile { diff: PRICE_DIFF.into(), ..large }, DiffFile { diff: PRICE_DIFF.into(), ..unknown }] {
            let mut app = with_opened(Review::new(mr(), std::slice::from_ref(&file), vec![], &[]));
            press(&mut app, "zo]c");
            expand(&mut app, PRICE_TEXT);
            assert_eq!(colour_of(&mut app, "\"book\""), Color::Reset, "{}", file.new_path);
        }
    }
}

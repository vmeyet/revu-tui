//! The MR's cover page, `i`: what it says about itself, its checks, who reviews it and its open
//! threads, from the queue row or the open review. Threads are rows the cursor walks; `enter` jumps
//! to one in the diff. It opens only on demand: an MR opens on its diff.
use super::{Action, App, Focus};
use crate::act::{self, Act, Pane};
use crate::forge::checks::JobState;
use crate::forge::{Kind, LeftPrecision, Me, MrKey, PipelineStatus, QueueMr, ReviewState, ThreadId, User};
use crate::review::{Level, Levelled, Place, Review, Row, Spot, off_diff_label};
use chrono::{DateTime, Utc};
use crossterm::event::KeyEvent;

const HALF_PAGE: usize = 10;
/// Words of a thread's first note kept for its row; the view cuts them to the width.
const FIRST_WORDS: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Brief {
    pub(crate) key: MrKey,
    /// `!42`, or `#42` on GitHub, as the MR's forge names it.
    pub(crate) reference: String,
    pub(crate) title: String,
    pub(crate) author: User,
    pub(crate) source_branch: String,
    pub(crate) target_branch: String,
    pub(crate) labels: Vec<String>,
    pub(crate) description: String,
    pub(crate) web_url: String,
    pub(crate) updated_at: DateTime<Utc>,
    pub(crate) checks: Checks,
    pub(crate) review: ReviewLine,
    /// The open threads; `None` from the queue, which only counts them.
    pub(crate) threads: Option<Vec<ThreadRow>>,
    /// The review app to try; known only from an open MR.
    pub(crate) deployments: Vec<crate::forge::Deployment>,
    /// Open threads as the queue counts them, shown when `threads` is `None`.
    pub(crate) unresolved: usize,
    /// The thread the cursor is on; `None` while reading above them, after `g` or `k` past the first.
    pub(crate) selected: Option<usize>,
    /// First line shown; the view clamps it and keeps the cursor on screen while it moves.
    pub(crate) scroll: usize,
    /// The cursor moved since the last frame, so the view brings it into sight.
    pub(crate) follow: bool,
}

/// The pipeline in one line: its status, and the names of the jobs that failed once fetched.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Checks {
    pub(crate) status: Option<PipelineStatus>,
    pub(crate) failed: Vec<String>,
}

/// Approvals and reviewers, and where I stand.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReviewLine {
    pub(crate) approved_by: Vec<User>,
    pub(crate) approvals_left: Option<u32>,
    pub(crate) left_precision: LeftPrecision,
    /// Reviewers with their state when the forge gave it (the queue does, one MR's page does not).
    pub(crate) reviewers: Vec<(User, Option<ReviewState>)>,
    pub(crate) i_approved: bool,
    pub(crate) i_review: bool,
    /// Merged or closed: it waits on nobody.
    pub(crate) finished: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThreadRow {
    pub(crate) id: ThreadId,
    /// `path:line`, `path (outside the diff)`, `path (outdated)` or `the MR`: the whole place, shown while the row is selected.
    pub(crate) place: String,
    /// The same place with the file name only, for the row's quiet second line.
    pub(crate) short_place: String,
    pub(crate) author: User,
    pub(crate) level: Option<Level>,
    pub(crate) first_words: String,
    pub(crate) replies: usize,
}

impl Brief {
    fn of_queue(mr: &QueueMr, kind: Kind, me: &Me) -> Self {
        let reviewers = mr.reviewers.iter().map(|r| (unnamed(&r.username), Some(r.state))).collect();
        Self {
            key: mr.key(),
            reference: kind.reference(mr.number),
            title: mr.title.clone(),
            author: User { id: 0, username: mr.author.clone(), name: mr.author_name.clone() },
            source_branch: mr.source_branch.clone(),
            target_branch: mr.target_branch.clone(),
            labels: mr.labels.clone(),
            description: mr.description.clone(),
            web_url: mr.web_url.clone(),
            updated_at: mr.updated_at,
            checks: Checks { status: mr.pipeline, failed: vec![] },
            review: ReviewLine {
                approved_by: mr.approved_by.iter().map(|username| unnamed(username)).collect(),
                approvals_left: mr.approvals_left,
                left_precision: kind.left_precision(),
                reviewers,
                i_approved: mr.approved_by_me(me),
                i_review: mr.reviewers.iter().any(|r| me.is(&r.username)),
                finished: false,
            },
            threads: None,
            deployments: vec![],
            unresolved: mr.unresolved as usize,
            selected: None,
            scroll: 0,
            follow: false,
        }
    }

    /// `checks` are the jobs when the pipeline pane already fetched them.
    fn of_review(key: MrKey, review: &Review, kind: Kind, me: &Me, checks: Option<&crate::forge::checks::Checks>) -> Self {
        let mr = &review.mr;
        let failed = checks.map_or_else(Vec::new, |c| {
            c.jobs().filter(|j| j.state == JobState::Failed && !j.allowed_to_fail).map(|j| j.name.clone()).collect()
        });
        let threads = open_threads(review);
        Self {
            reference: kind.reference(key.number),
            key,
            title: mr.title.clone(),
            author: mr.author.clone(),
            source_branch: mr.source_branch.clone(),
            target_branch: mr.target_branch.clone(),
            labels: mr.labels.clone(),
            description: mr.description.clone(),
            web_url: mr.web_url.clone(),
            updated_at: mr.updated_at,
            checks: Checks { status: mr.pipeline.as_ref().map(|p| p.status), failed },
            review: ReviewLine {
                approved_by: mr.approvals.approved_by.clone(),
                approvals_left: Some(mr.approvals_left()),
                left_precision: kind.left_precision(),
                reviewers: mr.reviewers.iter().map(|u| (u.clone(), None)).collect(),
                i_approved: mr.approvals.user_has_approved,
                i_review: mr.reviewers.iter().any(|u| me.is(&u.username)),
                finished: mr.state.is_finished(),
            },
            selected: (!threads.is_empty()).then_some(0),
            unresolved: threads.len(),
            threads: Some(threads),
            deployments: vec![],
            scroll: 0,
            follow: false,
        }
    }

    /// The threads the cursor walks, in the order they are drawn.
    pub(crate) fn targets(&self) -> Vec<ThreadId> {
        self.threads.iter().flatten().map(|t| t.id.clone()).collect()
    }

    /// The selected thread, for its full place and for `enter`.
    pub(crate) fn selected_thread(&self) -> Option<&ThreadRow> {
        self.threads.as_ref()?.get(self.selected?)
    }

    fn down(self) -> Self {
        let last = self.targets().len().saturating_sub(1);
        let selected = self.selected.map_or(0, |i| (i + 1).min(last));
        Self { selected: Some(selected), follow: true, ..self }
    }

    /// Up from the first thread lets go of it and scrolls on, so the head and description come back.
    fn up(self) -> Self {
        match self.selected {
            Some(i) if i > 0 => Self { selected: Some(i - 1), follow: true, ..self },
            _ => Self { selected: None, ..self.scrolled(-1) },
        }
    }

    fn scrolled(self, by: isize) -> Self {
        Self { scroll: self.scroll.saturating_add_signed(by), follow: false, ..self }
    }
}

/// Someone the queue names by handle only: the cover reads them as their handle.
fn unnamed(username: &str) -> User {
    User { id: 0, username: username.to_owned(), name: String::new() }
}

/// Unresolved threads: those on whole files and lines first in file order, then those off the diff, then the MR's own.
fn open_threads(review: &Review) -> Vec<ThreadRow> {
    let path = |file: usize| review.files[file].new_path.clone();
    let mut threads: Vec<&crate::review::Thread> = review.threads.iter().filter(|t| t.unresolved()).collect();
    threads.sort_by_cached_key(|t| match t.spot() {
        Spot::File(file) => (0, path(file), 0),
        Spot::Line(a) => (0, a.path, a.line),
        Spot::OffDiff(a, _) => (1, a.path, a.line),
        Spot::Mr => (2, String::new(), 0),
    });
    threads
        .into_iter()
        .map(|t| {
            let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
            let (place, short_place) = match t.spot() {
                Spot::File(file) => (path(file), name(&path(file))),
                Spot::OffDiff(a, lines) => {
                    let label = off_diff_label(lines);
                    (format!("{} ({label})", a.path), format!("{} ({label})", name(&a.path)))
                }
                Spot::Line(a) => (format!("{}:{}", a.path, a.line), format!("{}:{}", name(&a.path), a.line)),
                Spot::Mr => ("the MR".to_owned(), "on the MR".to_owned()),
            };
            let note = t.first();
            let Levelled { level, text } = Levelled::parse(&note.body);
            let first_words = text.split_whitespace().take(FIRST_WORDS).collect::<Vec<_>>().join(" ");
            let replies = t.notes.len().saturating_sub(1);
            ThreadRow { id: t.id.clone(), place, short_place, author: note.author.clone(), level, first_words, replies }
        })
        .collect()
}

impl App {
    /// `i` in the queue: the cover from what the queue row knows.
    pub(super) fn open_brief_from_queue(&mut self) {
        self.brief = self.selected_mr().map(|mr| Brief::of_queue(mr, self.hosts.kind_of(&mr.key()), self.me.on_row(mr)));
    }

    /// `i` in the review: the cover with its threads and, once fetched, failed jobs.
    pub(super) fn open_brief_from_review(&mut self) {
        let Some(open) = &self.open else { return };
        let checks = open.pipeline.as_ref().and_then(|p| match &p.run {
            super::pipeline::Run::Ready(checks) => Some(checks),
            _ => None,
        });
        let kind = self.hosts.kind_of(&open.key);
        let brief = Brief::of_review(open.key.clone(), &open.review, kind, self.me.on(&open.key), checks);
        let to_try = open.deployments.as_deref().and_then(crate::forge::Deployment::to_try).cloned();
        self.brief = Some(Brief { deployments: to_try.into_iter().collect(), ..brief });
    }

    pub(super) fn handle_brief_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(brief) = self.brief.clone() else { return vec![] };
        let walks = !brief.targets().is_empty();
        self.brief = match act::act_in(Pane::Cover, key) {
            Some(Act::Back | Act::Description | Act::Quit) => None,
            Some(Act::OpenBrowser) => return vec![Action::OpenUrl(brief.web_url)],
            Some(Act::CopyLink) => return vec![Action::copy_link(brief.web_url)],
            Some(Act::Open) => return self.brief_enter(&brief),
            Some(Act::Pipeline) => return self.brief_pipeline(),
            Some(Act::PageDown) => Some(brief.scrolled(HALF_PAGE as isize)),
            Some(Act::PageUp) => Some(brief.scrolled(-(HALF_PAGE as isize))),
            Some(Act::FullPageDown) => Some(brief.scrolled(2 * HALF_PAGE as isize)),
            Some(Act::FullPageUp) => Some(brief.scrolled(-2 * HALF_PAGE as isize)),
            Some(Act::MoveDown) if walks => Some(brief.down()),
            Some(Act::MoveUp) if walks => Some(brief.up()),
            Some(Act::MoveDown) => Some(brief.scrolled(1)),
            Some(Act::MoveUp) => Some(brief.scrolled(-1)),
            Some(Act::Top) => Some(Brief { scroll: 0, selected: None, follow: false, ..brief }),
            Some(Act::Bottom) if walks => {
                Some(Brief { selected: Some(brief.targets().len() - 1), follow: true, scroll: usize::MAX, ..brief })
            }
            Some(Act::Bottom) => Some(Brief { scroll: usize::MAX, ..brief }),
            _ => Some(brief),
        };
        vec![]
    }

    /// `enter`: the thread under the cursor in the diff; from the queue, the MR itself. Both are the MR's, not a commit's.
    fn brief_enter(&mut self, brief: &Brief) -> Vec<Action> {
        self.brief = None;
        self.back_on_the_mr();
        if self.open.as_ref().is_none_or(|o| o.key != brief.key) {
            return self.open_mr(brief.key.clone());
        }
        self.stay_on_the_open_mr();
        self.focus = Focus::Review;
        match brief.selected_thread() {
            Some(thread) => self.show_thread(&thread.id.clone()),
            None => vec![],
        }
    }

    /// `p`: the pipeline pane, for an open MR.
    fn brief_pipeline(&mut self) -> Vec<Action> {
        let on_open = self.open.as_ref().is_some_and(|o| self.brief.as_ref().is_some_and(|b| b.key == o.key));
        if !on_open {
            self.toast("open the MR to see its pipeline");
            return vec![];
        }
        self.brief = None;
        self.stay_on_the_open_mr();
        self.back_on_the_mr();
        if self.pipeline_open() { vec![] } else { self.toggle_pipeline() }
    }

    /// Puts the cursor on the thread's line, its file unfolded, and opens it in the pane.
    pub(super) fn show_thread(&mut self, id: &ThreadId) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(thread) = open.review.thread(id) else { return vec![] };
        if let Some(file) = thread.file {
            self.update_open(|open| open.jump_to_file_row(file));
            self.open_pane(Place::File { file });
            return vec![];
        }
        let Some(anchor) = thread.anchor.clone() else {
            self.review_jump_to(|row| matches!(row, Row::Header));
            self.open_pane(Place::Mr);
            return vec![];
        };
        let Some(file) = open.review.file_of(&anchor) else { return vec![] };
        if thread.off_diff.is_some() {
            self.update_open(|open| open.jump_to_file_row(file));
            self.open_pane(Place::OffDiff { file });
            return vec![];
        }
        let path = open.review.files[file].new_path.clone();
        let actions = self.unfold_file(&path);
        let Some(open) = &self.open else { return actions };
        let found = open.rows.iter().enumerate().find(|(_, row)| open.review.row_holds(row, &anchor));
        let found = found.and_then(|(i, row)| open.review.place_of(row).map(|p| (i, p)));
        if let Some((index, place)) = found {
            self.update_open(|open| open.jump_to(index));
            self.open_pane(place);
        } else {
            self.update_open(|open| open.jump_to_file_row(file));
            self.toast("its hunk is folded: zo opens it");
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use crate::review::tests::{renamed, with_threads_outdated};
    use crate::tui::app::test_support::*;

    #[test]
    fn i_opens_the_description_from_the_queue_and_the_review_and_closes_on_esc() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        press(&mut app, "Gk");
        press(&mut app, "zo");
        press(&mut app, "i");
        let brief = app.brief.clone().unwrap();
        assert_eq!((brief.key.number, brief.description.as_str()), (50, "Adds the refund flow."));
        assert_eq!(press(&mut app, "o"), vec![Action::OpenUrl(brief.web_url.clone())]);
        assert!(app.brief.is_some(), "the cover stays for the next key");
        assert_eq!(press(&mut app, "y"), vec![Action::Copy { done: format!("copied {}", brief.web_url), text: brief.web_url }]);
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.brief, None);
        let mut app = with_review();
        press(&mut app, "i");
        assert_eq!(app.brief.as_ref().map(|b| b.key.number), Some(42));
        press(&mut app, "q");
        assert!(app.brief.is_none() && !app.should_quit, "q closes the modal, it does not quit");
    }

    /// The cover over the review, with these reviewers and these approvers.
    fn cover_reviewed_by(reviewers: &[&str], approved_by: &[&str]) -> App {
        let mut app = with_review();
        press(&mut app, "i");
        let review = super::ReviewLine {
            reviewers: reviewers.iter().map(|name| (super::unnamed(name), None)).collect(),
            approved_by: approved_by.iter().map(|name| super::unnamed(name)).collect(),
            approvals_left: Some(1),
            ..Default::default()
        };
        app.brief = app.brief.take().map(|b| Brief { review, ..b });
        app
    }

    #[test]
    fn the_cover_says_so_when_nobody_approved_and_no_approval_is_missing() {
        let mut app = with_mr(|mr| Mr { approvals: crate::forge::Approvals::default(), ..mr });
        press(&mut app, "i");
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("no approvals yet"), "{screen}");
    }

    #[test]
    fn on_github_the_header_and_the_cover_show_no_total_while_an_approval_is_missing() {
        let mut app = with_review();
        app.hosts = crate::forge::Hosts::one("github.com", Kind::GitHub);
        let header = render(&mut app, 120, 24);
        assert!(header.contains("1 approval, more needed · lea ✓"), "{header}");
        press(&mut app, "i");
        let cover = render(&mut app, 120, 30);
        assert!(cover.contains("1 approval, more needed  ·  you are not a reviewer"), "{cover}");
    }

    #[test]
    fn the_cover_names_an_approver_who_is_not_a_reviewer() {
        let mut app = cover_reviewed_by(&["tom"], &["lea"]);
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("lea ✓  ·  tom"), "{screen}");
    }

    #[test]
    fn the_cover_still_names_an_outside_approver_when_the_reviewers_do_not_fit() {
        let mut app = cover_reviewed_by(&["tom", "omar", "nina", "sam", "ines", "paul"], &["lea"]);
        let screen = render(&mut app, 40, 30);
        let people = screen.lines().find(|line| line.contains("tom")).expect(&screen);
        assert!(people.contains("lea ✓  ·  tom") && people.contains('…'), "{screen}");
    }

    #[test]
    fn the_cover_names_once_a_reviewer_who_approved() {
        let mut app = cover_reviewed_by(&["lea", "tom"], &["lea"]);
        let screen = render(&mut app, 100, 30);
        let people = screen.lines().find(|line| line.contains("tom")).expect(&screen);
        assert_eq!(people.matches("lea").count(), 1, "{screen}");
        assert!(people.contains("lea ✓  ·  tom"), "{screen}");
    }

    #[test]
    fn a_bound_key_does_on_the_cover_what_its_action_does() {
        let mut app = with_review();
        app.keymap = keymap("bind = { copy_link = \"F\", open_browser = \"fx\" }");
        press(&mut app, "i");
        let url = app.brief.as_ref().unwrap().web_url.clone();
        assert_eq!(press(&mut app, "F"), vec![Action::copy_link(url.clone())]);
        assert_eq!(press(&mut app, "f"), vec![], "`f` waits for the second key of `fx`");
        assert_eq!(press(&mut app, "x"), vec![Action::OpenUrl(url)]);
    }

    #[test]
    fn the_cover_scrolls_its_text_and_keeps_the_cursor_row_in_sight() {
        let mut app = with_review();
        let long: String = (1..=80).map(|n| format!("line {n}\n")).collect();
        app.open = app.open.clone().map(|o| {
            let mut review = o.review.clone();
            Arc::make_mut(&mut review.mr).description = long.clone();
            o.with_review(review)
        });
        press(&mut app, "i");
        app.handle_key(ctrl('d'));
        assert_eq!(app.brief.as_ref().unwrap().scroll, 10);
        app.handle_key(ctrl('u'));
        assert_eq!(app.brief.as_ref().unwrap().scroll, 0);
        render(&mut app, 100, 30);
        press(&mut app, "G");
        let screen = render(&mut app, 100, 30);
        assert!(app.brief.as_ref().unwrap().scroll > 0, "the last thread pulls the page down");
        assert!(screen.lines().any(|l| l.contains("▎ ") && l.contains("(outdated)")), "the cursor row is on screen:\n{screen}");
    }

    /// The cover over the review, its MR described by `description`.
    fn cover_described(description: &str) -> App {
        let mut app = with_review();
        press(&mut app, "i");
        app.brief = app.brief.take().map(|b| Brief { description: description.to_owned(), ..b });
        app
    }

    #[test]
    fn the_cover_draws_a_mermaid_description_as_a_diagram() {
        let mut app = cover_described("```mermaid\nflowchart LR\n  scan[Scan] --> ship[Ship]\n```");
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("│ Scan ├") && !screen.contains("flowchart"), "{screen}");
    }

    #[test]
    fn the_cover_lights_my_mention_in_the_description() {
        let mut app = cover_described("Needs a look from @nina before Friday.");
        let mine = cell_of(&render_buffer(&mut app, 100, 30), "@nina");
        assert_eq!(mine.fg, app.theme.accent);
    }

    #[test]
    fn the_cover_shows_a_changed_description_on_the_next_frame() {
        let mut app = cover_described("Adds the refund flow.");
        render(&mut app, 100, 30);
        app.brief = app.brief.take().map(|b| Brief { description: "Drops the refund flow.".to_owned(), ..b });
        let screen = render(&mut app, 100, 30);
        assert!(screen.contains("Drops the refund flow.") && !screen.contains("Adds"), "{screen}");
    }

    #[test]
    fn the_cover_lists_a_thread_on_a_whole_file_before_those_off_the_diff_and_enter_opens_it_on_the_file_row() {
        let mut app = with_opened(crate::review::tests::review_with_file_thread("src/pay/charge.rs"));
        press(&mut app, "i");
        let places: Vec<String> = app.brief.as_ref().unwrap().threads.iter().flatten().map(|t| t.place.clone()).collect();
        assert_eq!(places, ["src/pay/charge.rs", "src/pay/charge.rs (outdated)"]);
        app.handle_key(code(KeyCode::Enter));
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.pane.as_ref().map(|p| p.place.clone()), Some(Place::File { file: 0 }));
        assert!(matches!(open.row(), Some(Row::File { index: 0, .. })));
    }

    #[test]
    fn the_cover_says_which_threads_are_outside_the_diff_and_which_are_outdated() {
        let mut app = with_opened(crate::review::tests::review_with_both_off_the_diff());
        press(&mut app, "i");
        let places: Vec<String> = app.brief.as_ref().unwrap().threads.iter().flatten().map(|t| t.place.clone()).collect();
        assert_eq!(places, ["src/pay/charge.rs (outdated)", "src/pay/charge.rs (outside the diff)"]);
    }

    #[test]
    fn the_cover_shows_the_level_of_a_thread_before_its_words() {
        let mut app = cover_with_threads(1);
        app.brief = app.brief.take().map(|brief| {
            let threads =
                brief.threads.iter().flatten().map(|t| ThreadRow { level: Some(crate::review::Level::MustFix), ..t.clone() }).collect();
            Brief { threads: Some(threads), ..brief }
        });
        let screen = render(&mut app, 100, 40);
        assert!(screen.contains("nina · must fix · should this retry"), "{screen}");
    }

    #[test]
    fn the_cover_walks_threads_and_enter_goes_there() {
        let mut app = with_review();
        press(&mut app, "i");
        let brief = app.brief.clone().unwrap();
        assert_eq!(brief.targets().len(), 1, "one open thread, and no file rows any more");
        assert_eq!(brief.selected, Some(0), "the first thread is ready for enter");
        assert!(!render(&mut app, 120, 40).contains("FILES"));
        app.handle_key(code(KeyCode::Enter));
        let open = app.open.as_ref().unwrap();
        assert_eq!(
            open.pane.as_ref().map(|p| p.place.clone()),
            Some(Place::OffDiff { file: 0 }),
            "the thread off the diff opens in the pane"
        );
        assert_eq!(app.focus, Focus::Side);
    }

    #[test]
    fn showing_a_thread_saves_only_when_its_file_was_folded() {
        let mut app = with_review();
        press(&mut app, "zc");
        let actions = app.show_thread(&"c0ffee00c0ffee00".into());
        assert!(matches!(actions.as_slice(), [Action::SaveState { fold, .. }] if fold.file_is_open("src/pay/charge.rs")), "{actions:?}");
        assert_eq!(app.show_thread(&"c0ffee00c0ffee00".into()), [], "already open");
    }

    #[test]
    fn up_from_the_first_thread_scrolls_back_to_the_top_and_g_stays_there() {
        let mut app = cover_with_threads(20);
        press(&mut app, "G");
        render(&mut app, 100, 24);
        let bottom = app.brief.as_ref().unwrap().scroll;
        assert!(bottom > 0, "the last thread is below the first page");
        press(&mut app, "g");
        render(&mut app, 100, 24);
        let brief = app.brief.as_ref().unwrap();
        assert_eq!((brief.scroll, brief.selected), (0, None), "g stays at the top: nothing pulls it back down");
        press(&mut app, "j");
        assert_eq!(app.brief.as_ref().unwrap().selected, Some(0));
        for _ in 0..3 {
            press(&mut app, "j");
        }
        render(&mut app, 100, 24);
        let before = app.brief.as_ref().unwrap().scroll;
        for _ in 0..(before + 10) {
            press(&mut app, "k");
        }
        render(&mut app, 100, 24);
        let brief = app.brief.as_ref().unwrap();
        assert_eq!((brief.scroll, brief.selected), (0, None), "k past the first thread lets go and reaches the head");
    }

    #[test]
    fn the_cover_from_the_queue_opens_the_mr_on_enter_and_has_no_pipeline_yet() {
        let mut app = with_queue();
        app.queue_move(0);
        press(&mut app, "i");
        assert!(app.brief.as_ref().unwrap().threads.is_none());
        assert!(render(&mut app, 120, 40).contains("open the MR to see its threads"));
        assert_eq!(press(&mut app, "p"), [] as [Action; 0]);
        assert!(app.live_toast().unwrap().text.contains("open the MR"));
        assert_eq!(app.handle_key(code(KeyCode::Enter)), vec![Action::Open(mr_key())]);
        assert_eq!(app.brief, None);
    }

    #[test]
    fn p_on_the_cover_opens_the_pipeline_pane() {
        let mut app = with_review();
        press(&mut app, "i");
        let actions = press(&mut app, "p");
        assert_eq!(app.brief, None);
        assert!(app.pipeline_open());
        assert_eq!(actions.len(), 1, "the pipeline loads");
    }

    #[test]
    fn going_to_an_outdated_thread_of_a_renamed_file_opens_it() {
        for id in ["added", "moved"] {
            let mut app = with_opened(with_threads_outdated(renamed()));
            app.show_thread(&id.into());
            let open = app.open.as_ref().unwrap();
            assert_eq!(open.pane.as_ref().map(|pane| &pane.place), Some(&Place::OffDiff { file: 0 }), "{id}");
            assert!(matches!(open.row(), Some(Row::File { index: 0, .. })), "{id}");
        }
    }
}

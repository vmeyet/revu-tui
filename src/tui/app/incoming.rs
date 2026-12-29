use super::search::SearchStart;
use super::{App, Failure, Incoming, Open};
use crate::auth::Source;
use crate::diff::fold::FoldState;
use crate::forge::{ApprovalChange, Discussion, Identities, Renamed};
use crate::review::{Draft, File, Review, draft};

impl App {
    /// An answer applied to what it is about: the MR, even while one commit's diff shows over it. The diff of a
    /// commit is for the pane on screen, which waits for it, and so is what the commit's diff asked for itself.
    /// A file or a Markdown file read at a commit is for every diff that sits there.
    pub(crate) fn apply(&mut self, incoming: Incoming) {
        self.apply_to_its_diff(incoming);
        self.pick_again();
    }

    fn apply_to_its_diff(&mut self, incoming: Incoming) {
        let about_a_commit = matches!(incoming, Incoming::CommitDiff { .. } | Incoming::Failed { what: Failure::CommitDiff { .. }, .. });
        if about_a_commit || self.commit_diff_asked_for(&incoming) {
            return self.apply_to_the_open(incoming);
        }
        self.apply_to_the_commit_diff(&incoming);
        let answered = self.merge_write_answered(&incoming);
        self.on_the_mr(|app| app.following_the_publish_cursor(|app| app.apply_to_the_open(incoming)));
        if let Some(answered) = answered {
            self.resume_merge_check(answered);
        }
    }

    fn apply_to_the_open(&mut self, incoming: Incoming) {
        match incoming {
            Incoming::Queue { scope, .. }
            | Incoming::QueueView { scope, .. }
            | Incoming::Pins { scope, .. }
            | Incoming::PinsGone { scope, .. }
            | Incoming::TrackMemory { scope, .. }
            | Incoming::Unlisted { scope, .. }
                if scope != self.scope() => {}
            Incoming::QueueView { view, .. } => {
                self.queue_view = view;
                self.queue_settle();
            }
            Incoming::Pins { pins, .. } => {
                self.pins = pins;
                self.queue_settle();
            }
            Incoming::PinsGone { gone, .. } => {
                let follow = self.drop_pins(&gone);
                self.composed.extend(follow);
            }
            Incoming::TrackMemory { memory, .. } => self.take_track_memory(memory),
            Incoming::Overviews(read) => self.take_kept_overviews(read),
            Incoming::Overview { track, overview } => self.take_overview(&track, overview),
            Incoming::Unlisted { ask, found, .. } => self.take_unlisted(ask, found),
            Incoming::Queue { me, sections, opened, cached: true, .. } => {
                self.me = self.me.over(&me);
                if self.sections.is_none() {
                    self.sections = Some(sections);
                    self.opened = opened;
                    self.queue_settle();
                }
                self.rebuild_tracks();
            }
            Incoming::Queue { me, sections, opened, .. } => {
                self.correct_me(&me);
                let folded_header = self.folded_header_here();
                self.sections = Some(sections);
                self.opened = opened;
                self.queue_loading = false;
                self.queue_failed = false;
                self.offline = None;
                self.keep_cursor(folded_header);
                self.queue_settle();
                self.fresh_queue_landed();
                if self.shown_worktree_left() {
                    let follow = self.follow_the_row();
                    self.composed.extend(follow);
                }
                self.schedule_queue();
                self.ask_triage();
                let watch = self.watch_sessions();
                self.composed.extend(watch);
                let notice = self.notify_new();
                self.notice(notice);
                self.prefetch();
            }
            Incoming::Plans(plans) => self.take_plans(Some(*plans)),
            Incoming::NoPlans => self.take_plans(None),
            Incoming::Sizes(sizes) => {
                self.sections = self.sections.take().map(|sections| sections.with_sizes(&sizes));
                self.tracks.take_sizes(&sizes);
            }
            Incoming::Review { key, review, cached } => self.apply_review(key, *review, cached),
            Incoming::Threads { key, mr, discussions, drafts } => self.apply_threads(key, *mr, discussions, drafts),
            Incoming::Mr { key, mr } => self.apply_mr(&key, *mr),
            Incoming::Resume { key, spot } => self.resume(&key, &spot),
            Incoming::Progress(counts) => {
                let open = self.open.as_ref().map(|o| (o.key.clone(), o.review.progress()));
                self.progress = counts;
                self.progress.extend(open);
            }
            Incoming::Discussions { key, discussions } => {
                if let Some(open) = self.open.take_if(|o| o.key == key) {
                    let fresh = open.review.clone().with_discussions(discussions);
                    let moved = !std::sync::Arc::ptr_eq(&fresh.threads, &open.review.threads);
                    self.news = news(&open.review, &fresh).or(self.news.take());
                    if fresh.shows_a_push_since(&open.review) {
                        self.poll.mr_due = Some(self.now);
                    }
                    self.open = Some(if moved { open.with_review(fresh) } else { open });
                    self.offline = None;
                    self.schedule_discussions();
                }
            }
            Incoming::Done(text) => self.toast(text),
            Incoming::OtherSpace(rows) => {
                self.other_rows = rows;
                self.finding_other = false;
            }
            Incoming::FinishedFound { ask, answer } => self.keep_finished_answer(&ask, answer),
            Incoming::File { key, path, sha, file } => self.apply_file(&key, path, &sha, file),
            Incoming::DraftSaved { key, draft, id, body } => {
                let follow = self.apply_draft_saved(&key, &draft, id, &body);
                self.composed.extend(follow);
            }
            Incoming::DraftChanged { key } => self.draft_write_answered(&key),
            Incoming::Published { key, approval, count } => self.apply_published(&key, &approval, count),
            Incoming::Posted { key, to } => self.apply_posted(&key, &to),
            Incoming::NoteEdited { key, thread, note, body } => {
                let follow = self.note_edited(&key, thread, note, &body);
                self.composed.extend(follow);
            }
            Incoming::NoteDeleted { key, thread, note } => {
                let follow = self.note_deleted(&key, &thread, note);
                self.composed.extend(follow);
            }
            Incoming::Resolved { key, thread, resolved } => self.apply_resolved(&key, &thread, resolved),
            Incoming::Checks { key, checks } => self.apply_checks(&key, checks),
            Incoming::Commits { key, head, commits } => self.apply_commits(&key, &head, commits),
            Incoming::Coverage { key, refs, coverage } => self.apply_coverage(&key, &refs, coverage),
            Incoming::CommitDiff { key, commit, review } => self.apply_commit_diff(&key, *commit, *review),
            Incoming::Prose { key, base, head, sides, versions } => {
                self.settle_prose_read(&key, &base, &head, &sides, super::Texts::Ready(versions));
            }
            Incoming::Deployments { key, deployments } => {
                self.update_open_of(&key, |open| Open { deployments: Some(deployments), ..open });
            }
            Incoming::Image { url, image } => self.thumbs.arrived(&url, image),
            Incoming::Applied { key, branch } => {
                if self.open.as_ref().is_some_and(|o| o.key == key) {
                    let follow = self.applied(&branch);
                    self.composed.extend(follow);
                }
            }
            Incoming::MrToMerge { key, read, mr } => {
                let follow = self.mr_to_merge(&key, read, &mr);
                self.composed.extend(follow);
            }
            Incoming::Merged { key } => {
                let follow = self.merged(&key);
                self.composed.extend(follow);
            }
            Incoming::AutoMergeChanged { key, change } => {
                let follow = self.auto_merge_changed(&key, &change);
                self.composed.extend(follow);
            }
            Incoming::ReadinessSet { key, readiness } => {
                let follow = self.readiness_set(&key, readiness);
                self.composed.extend(follow);
            }
            Incoming::TitleSet { key } => {
                let follow = self.title_set(&key);
                self.composed.extend(follow);
            }
            Incoming::Approved { key, change } => {
                self.set_approved(&key, change);
                self.toast(match change {
                    ApprovalChange::Approve => "approved",
                    ApprovalChange::Unapprove => "approval removed",
                });
                let follow = self.reread(&key);
                self.composed.extend(follow);
            }
            Incoming::Composed { input, edited } => self.apply_composed(input, edited),
            Incoming::ViewReady { key, view } => self.apply_view_ready(&key, view),
            Incoming::Viewed { view, outcome } => self.apply_viewed(&view, outcome),
            Incoming::SessionPick { subject, sessions } => self.offer_sessions(*subject, sessions),
            Incoming::SessionReady(handoff) => self.handoff = Some(handoff),
            Incoming::Sessions(listing) => self.take_sessions(listing),
            Incoming::DraftsSent { key, drafts, outcome } => self.apply_drafts_sent(&key, &drafts, outcome),
            Incoming::QuickReviewed { key, drafts, some_issues_unread } => {
                let follow = self.quick_reviewed(&key, drafts, some_issues_unread);
                self.composed.extend(follow);
            }
            Incoming::SessionLeft { said, outcome } => self.apply_session_left(&said, outcome),
            Incoming::StepsScored { asked, scored } => self.take_scores(&asked, scored),
            Incoming::Triaged { key, verdict } => self.apply_triaged(key, verdict),
            Incoming::Read { key, head, reading } => self.apply_read(key, head, reading),
            Incoming::Failed { what, message } => self.apply_failure(what, message),
        }
    }

    /// Every answer that is waiting applied in one go, so the loop draws once per batch and not once per piece of a stream.
    pub(crate) fn apply_all(&mut self, waiting: impl IntoIterator<Item = Incoming>) -> Vec<super::Action> {
        waiting
            .into_iter()
            .flat_map(|incoming| {
                self.apply(incoming);
                self.ask_step_scores();
                self.take_actions()
            })
            .collect()
    }

    /// The forges said who I am: their names replace the ones held, and one that corrects a held name is saved.
    /// The main host's is saved only when its token is the keychain's; the other hosts always use theirs.
    fn correct_me(&mut self, answered: &Identities) {
        let of_my_account = |renamed: &Renamed| !renamed.host.is_main() || self.token == Source::Keychain;
        let saves = self.me.renamed_by(answered).into_iter().filter(of_my_account).map(|renamed| super::Action::RememberMe {
            host: renamed.host.name().unwrap_or(&self.hosts.main.0).to_owned(),
            username: renamed.me.to_string(),
        });
        self.composed.extend(saves);
        self.me = answered.over(&self.me);
    }

    /// Actions an `Incoming` produced, taken by the loop right after `apply`.
    pub(crate) fn take_actions(&mut self) -> Vec<super::Action> {
        let actions = std::mem::take(&mut self.composed);
        self.sending(actions)
    }

    fn apply_review(&mut self, key: super::MrKey, review: Review, cached: Option<std::time::Duration>) {
        if self.opening.as_ref() != Some(&key) && self.open.as_ref().is_none_or(|o| o.key != key) {
            return;
        }
        if cached.is_none() {
            let told = self.open.as_ref().filter(|o| o.key == key && !key.is_local()).and_then(|o| news(&o.review, &review));
            self.news = told.or(self.news.take());
            self.drafts_read(&key);
        }
        let had_pane = self.open.as_ref().is_some_and(|open| open.pane.is_some());
        let current = self.open.take_if(|o| o.key == key);
        let fresh_open = current.is_none();
        let pushed = current.as_ref().is_some_and(|o| o.review.mr.refs.head != review.mr.refs.head);
        let next = if let Some(open) = current {
            let fold_kept = |fold: &FoldState| carried_fold(&open.review.files, fold, &review);
            let search_from = open.search_from.as_ref().map(|from| SearchStart { fold: fold_kept(&from.fold), ..*from });
            let carried = carry_over(&open.review, review);
            Open { search_from, ..open }.with_review(carried)
        } else {
            let link_base = self.link_base(&key, &review.mr);
            Open::new(key.clone(), review, link_base)
        };
        self.count_viewed(&key, &next.review);
        self.open = Some(Open { cached: cached.map(|age| (self.now, age)), look_failed: None, ..next });
        if had_pane && self.open.as_ref().is_some_and(|open| open.pane.is_none()) {
            self.give_the_keys_of_the_pane_back();
        }
        self.commits_follow_head();
        if fresh_open {
            self.spot_saved = self.spot().map(|spot| (key.clone(), spot));
        }
        if cached.is_none() && (pushed || self.open.as_ref().is_some_and(|o| o.deployments.is_none())) {
            self.ask_deployments();
        }
        if cached.is_none() {
            self.opening.take_if(|opening| *opening == key);
            self.offline = None;
            self.opened.insert(key, self.today);
            let read = self.read_agent_on_screen();
            self.composed.extend(read);
            self.schedule_review();
            self.ask_reading();
            let coverage = self.ask_coverage();
            self.composed.extend(coverage);
            if self.prefetch_due {
                self.prefetch();
            }
        }
        let landed = self.land_on_mention();
        self.composed.extend(landed);
    }

    /// The painted review with the fresh MR, threads and drafts, arriving as a fresh review would: the files stay the
    /// same shared slice, so their colours and every layout built on them are kept.
    fn apply_threads(&mut self, key: super::MrKey, mr: crate::forge::Mr, discussions: Vec<Discussion>, drafts: Vec<Draft>) {
        let Some(open) = self.open.as_ref().filter(|o| o.key == key && o.review.mr.refs.head == mr.refs.head) else { return };
        let review = open.review.clone().with_mr(mr).with_discussions(discussions).with_drafts(drafts);
        self.apply_review(key, review, None);
    }

    /// A poll found the head unchanged: the MR's own fields change, the diff and the reader's place stay.
    pub(super) fn apply_mr(&mut self, key: &super::MrKey, mr: crate::forge::Mr) {
        if self.local_base_moved(key, &mr) {
            self.composed.push(super::Action::RefreshMr(key.clone()));
            return;
        }
        let Some(open) = self.open.take_if(|o| o.key == *key) else { return };
        let same_head = open.review.mr.refs.head == mr.refs.head;
        let pipeline_moved = open.review.mr.pipeline != mr.pipeline;
        self.open = Some(if same_head { Open { review: open.review.with_mr(mr), cached: None, look_failed: None, ..open } } else { open });
        self.offline = None;
        self.schedule_review();
        if pipeline_moved {
            let coverage = self.ask_coverage();
            self.composed.extend(coverage);
        }
    }

    fn apply_failure(&mut self, what: Failure, message: String) {
        match what {
            Failure::Open { key } if self.opening.as_ref() != Some(&key) => {}
            Failure::Poll { key } if self.open.as_ref().is_none_or(|o| o.key != key) => {}
            Failure::Queue => {
                self.queue_loading = false;
                self.queue_failed = true;
                self.warn(format!("queue not refreshed: {message} · r to retry"));
                self.back_off();
            }
            Failure::Open { .. } if self.is_local() && self.open.is_some() => {
                self.opening = None;
                self.warn(message);
                self.back_off();
            }
            Failure::Poll { .. } if self.is_local() => self.local_look_failed(message),
            Failure::Open { key } => {
                self.opening = None;
                if let Some(open) = &self.open {
                    if open.key != key {
                        self.fit_left_pane();
                        return self.warn(message);
                    }
                    self.offline = self.offline.or(Some(self.now));
                } else {
                    let held = self.leave_zen();
                    self.composed.extend(held);
                    if self.zoom_here() == super::trail::Zoom::Diff {
                        self.go_back();
                    }
                    self.warn(format!("{message} · enter to retry"));
                }
                self.back_off();
            }
            Failure::Poll { .. } => {
                self.offline = self.offline.or(Some(self.now));
                self.back_off();
            }
            Failure::Local | Failure::QueuePart => self.warn(message),
            Failure::Host => self.toast(message),
            Failure::Triage { row } => self.triage_failed(row.as_ref(), &message),
            other => self.apply_write_failure(other, message),
        }
    }
}

/// What a poll brought to the open MR, in the words of the status line; nothing when nothing moved.
fn news(old: &Review, fresh: &Review) -> Option<String> {
    if old.mr.refs.head != fresh.mr.refs.head {
        return Some("● new commits".into());
    }
    let new_notes = fresh.note_count().saturating_sub(old.note_count());
    (new_notes > 0).then(|| format!("● {new_notes} new note{}", if new_notes == 1 { "" } else { "s" }))
}

/// Fresh data keeps the folds of every file that did not change, so a poll never unfolds what was read,
/// and the drafts the forge does not hold yet, so a poll never loses one.
fn carry_over(old: &Review, fresh: Review) -> Review {
    let fold = carried_fold(&old.files, &old.fold, &fresh);
    let viewed = fresh.still_viewed(&old.viewed_fingerprints());
    let drafts = draft::carry(&fresh.drafts, &old.drafts);
    fresh.with_fold(fold).with_viewed(viewed).with_drafts(drafts).with_colours_kept(&old.files)
}

/// The folds of `fresh`, and over them those `kept` holds for the `files` that did not change.
fn carried_fold(files: &[File], kept: &FoldState, fresh: &Review) -> FoldState {
    let mut fold = fresh.fold.clone();
    for file in files {
        let unchanged = fresh.files.iter().any(|f| f.new_path == file.new_path && f.hunks == file.hunks);
        if !unchanged {
            continue;
        }
        if let Some(state) = kept.files.get(&file.new_path) {
            fold.files.insert(file.new_path.clone(), *state);
        }
        if let Some(hunks) = kept.hunks.get(&file.new_path) {
            fold.hunks.insert(file.new_path.clone(), hunks.clone());
        }
    }
    fold
}

#[cfg(test)]
mod tests {
    use crate::forge::{MrHead, QueueMr, Sections, Size, SizeAt};
    use crate::tui::app::test_support::*;

    #[test]
    fn enter_opens_the_mr_and_the_review_arrives() {
        let app = with_review();
        assert_eq!(app.opening, None);
        assert_eq!(app.focus, Focus::Review);
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.key, mr_key());
        assert_eq!(open.row(), Some(&Row::File { index: 0, open: true }), "the cursor starts on the first file");
        assert_eq!(app.opened.get(&mr_key()), Some(&today()));
        assert!(app.poll.mr_due.is_some() && app.poll.discussions_due.is_some());
    }

    #[test]
    fn a_poll_that_brings_nothing_new_keeps_the_threads_so_nothing_is_laid_out_again() {
        let mut app = with_review();
        let threads = |app: &App| Arc::clone(&app.open.as_ref().unwrap().review.threads);
        let before = threads(&app);
        app.apply(Incoming::Discussions { key: mr_key(), discussions: discussions() });
        assert!(Arc::ptr_eq(&threads(&app), &before), "the same threads, kept by identity");
        assert!(app.poll.discussions_due.is_some(), "the next poll is set");
        let more: Vec<Discussion> = discussions().into_iter().chain([thread_on_line_13("new", 1)]).collect();
        app.apply(Incoming::Discussions { key: mr_key(), discussions: more });
        assert!(!Arc::ptr_eq(&threads(&app), &before), "a new thread replaces them");
        assert_eq!(app.open.as_ref().unwrap().review.threads.len(), before.len() + 1);
    }

    #[test]
    fn opening_over_a_current_cache_keeps_the_painted_diff_and_takes_the_fresh_threads() {
        let mut app = with_queue();
        app.handle_key(code(KeyCode::Enter));
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: Some(Duration::from_secs(120)) });
        let painted = Arc::clone(&app.open.as_ref().unwrap().review.files);
        let more: Vec<Discussion> = discussions().into_iter().chain([thread_on_line_13("new", 1)]).collect();
        app.apply(Incoming::Threads { key: mr_key(), mr: Box::new(mr()), discussions: more, drafts: vec![] });
        let open = app.open.as_ref().unwrap();
        assert!(Arc::ptr_eq(&open.review.files, &painted), "the diff is the one painted");
        assert_eq!(open.review.threads.len(), review().threads.len() + 1);
        assert_eq!(open.staleness(app.now), None);
        assert_eq!(app.opening, None);
        assert!(app.poll.mr_due.is_some() && app.poll.discussions_due.is_some());
    }

    #[test]
    fn a_cached_review_paints_first_and_the_fresh_one_clears_the_age() {
        let mut app = with_queue();
        app.handle_key(code(KeyCode::Enter));
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: Some(Duration::from_secs(120)) });
        assert!(app.opening.is_some(), "still fetching");
        assert_eq!(app.open.as_ref().unwrap().staleness(app.now), Some(Duration::from_secs(120)));
        app.apply(Incoming::Failed { what: Failure::Open { key: mr_key() }, message: "offline".into() });
        assert!(app.offline.is_some() && app.open.is_some(), "the cached view stays");
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: None });
        assert_eq!(app.open.as_ref().unwrap().staleness(app.now), None);
        assert_eq!(app.offline, None);
    }

    #[test]
    fn an_mr_that_does_not_open_says_why_and_leaves_the_one_on_screen_and_its_polls_alone() {
        let mut app = with_review();
        let polls = app.poll.clone();
        let missing = MrKey::new("acme/widgets", 999);
        app.open_key(missing.clone());
        app.apply(Incoming::Failed { what: Failure::Open { key: missing }, message: "acme/widgets!999 was not found".into() });
        assert_eq!((toast(&app), app.offline, app.opening.as_ref()), ("acme/widgets!999 was not found", None, None));
        assert_eq!((app.open.as_ref().map(|open| &open.key), &app.poll), (Some(&mr_key()), &polls));
    }

    #[test]
    fn a_late_open_failure_of_the_mr_left_behind_spares_the_one_opening() {
        let mut app = with_queue();
        let left = app.selected_mr().unwrap().key();
        app.handle_key(code(KeyCode::Enter));
        app.handle_key(code(KeyCode::Esc));
        press(&mut app, "j");
        app.handle_key(code(KeyCode::Enter));
        let wanted = app.selected_mr().unwrap().key();
        assert_eq!(app.opening.as_ref(), Some(&wanted), "the keys leave a pending open for another");
        app.apply(Incoming::Failed { what: Failure::Open { key: left }, message: "HTTP 502".into() });
        assert_eq!((app.opening.as_ref(), app.focus, app.offline), (Some(&wanted), Focus::Review, None));
        assert!(app.live_toast().is_none());
        app.apply(Incoming::Review { key: wanted.clone(), review: Box::new(review()), cached: None });
        assert_eq!(app.open.as_ref().map(|open| &open.key), Some(&wanted));
    }

    #[test]
    fn a_late_poll_failure_of_another_mr_leaves_the_open_one_online() {
        let mut app = with_review();
        let poll = app.poll.clone();
        app.apply(Incoming::Failed { what: Failure::Poll { key: MrKey::new("acme/widgets", 99) }, message: "offline".into() });
        assert_eq!((app.offline, &app.poll), (None, &poll));
        app.apply(Incoming::Failed { what: Failure::Poll { key: mr_key() }, message: "offline".into() });
        assert!(app.offline.is_some());
    }

    /// The threads of the fixture review, their positions moved to `head`.
    fn discussions_at(head: &str) -> Vec<Discussion> {
        let mut discussions = discussions();
        for position in discussions.iter_mut().flat_map(|d| &mut d.notes).filter_map(|note| note.position.as_mut()) {
            position.refs.head = head.into();
        }
        discussions
    }

    #[test]
    fn threads_on_a_head_never_seen_ask_for_the_mr_at_once_and_only_the_first_time() {
        let mut app = with_review();
        let polls = |app: &mut App| app.tick().iter().any(|action| matches!(action, Action::PollMr { .. }));
        app.apply(Incoming::Discussions { key: mr_key(), discussions: discussions_at("bbbb") });
        assert!(!polls(&mut app), "the diff is at that head");
        app.apply(Incoming::Discussions { key: mr_key(), discussions: discussions_at("cccc") });
        assert!(polls(&mut app), "a push moved the threads before the MR was read again");
        app.apply(Incoming::Discussions { key: mr_key(), discussions: discussions_at("cccc") });
        assert!(!polls(&mut app));
    }

    #[test]
    fn a_review_for_another_mr_is_ignored() {
        let mut app = with_review();
        app.apply(Incoming::Review { key: MrKey::new("acme/widgets", 99), review: Box::new(review()), cached: None });
        assert_eq!(app.open.as_ref().unwrap().key, mr_key());
    }

    #[test]
    fn answers_for_another_mr_leave_the_open_one_as_it_was() {
        let mut app = with_review();
        let before = app.open.clone();
        let other = MrKey::new("acme/widgets", 99);
        let head = before.as_ref().unwrap().review.mr.refs.head.clone();
        app.apply(Incoming::Deployments { key: other.clone(), deployments: vec![] });
        app.apply(Incoming::File {
            key: other.clone(),
            path: "src/pay/charge.rs".into(),
            sha: head,
            file: WholeFile::plain("fn main() {}").into(),
        });
        app.apply(Incoming::Checks { key: other.clone(), checks: None });
        app.apply(Incoming::Resolved { key: other.clone(), thread: "c0ffee00c0ffee00".into(), resolved: true });
        app.apply(Incoming::Approved { key: other.clone(), change: ApprovalChange::Approve });
        app.apply(Incoming::Published { key: other, approval: Approval::NotAsked, count: 1 });
        assert_eq!(app.open, before);
    }

    #[test]
    fn fresh_discussions_replace_the_threads_and_reschedule() {
        let mut app = with_review();
        app.poll.discussions_due = None;
        app.apply(Incoming::Discussions {
            key: mr_key(),
            discussions: vec![fixture::discussion(include_str!("../../forge/gitlab/fixtures/diff_note.json"))],
        });
        assert_eq!(app.open.as_ref().unwrap().review.threads.len(), 1);
        assert!(app.poll.discussions_due.is_some());
    }

    #[test]
    fn a_fresh_review_keeps_the_folds_of_unchanged_files() {
        let mut app = with_review();
        press(&mut app, "za");
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review()), cached: None });
        assert!(!app.open.as_ref().unwrap().review.fold.file_is_open("src/pay/charge.rs"));
    }

    #[test]
    fn a_push_keeps_open_an_unchanged_file_folded_by_default_that_the_reader_opened() {
        let mut app = with_review();
        app.review_jump_to(|row| matches!(row, Row::File { index: 1, open: false }));
        press(&mut app, "zo");
        let pushed = Mr { refs: crate::forge::Refs { head: "cccc".into(), ..mr().refs }, ..mr() };
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(review().with_mr(pushed)), cached: None });
        let open = app.open.as_ref().unwrap();
        assert_eq!(open.review.mr.refs.head.as_str(), "cccc");
        assert!(open.review.fold.file_is_open("Cargo.lock"));
    }

    #[test]
    fn a_poll_at_the_same_head_changes_the_mr_and_keeps_the_diff_and_the_cursor() {
        let mut app = with_review();
        press(&mut app, "]cj");
        let before = app.open.clone().unwrap();
        let renamed = Mr { title: "feat: charge cards twice".into(), ..mr() };
        app.apply(Incoming::Mr { key: mr_key(), mr: Box::new(renamed) });
        let open = app.open.clone().unwrap();
        assert_eq!(open.review.mr.title, "feat: charge cards twice");
        assert_eq!((open.selected, open.rows), (before.selected, before.rows));
        let pushed = Mr { title: "pushed".into(), refs: crate::forge::Refs { head: "cccc".into(), ..mr().refs }, ..mr() };
        app.apply(Incoming::Mr { key: mr_key(), mr: Box::new(pushed) });
        assert_eq!(app.open.as_ref().unwrap().review.mr.title, "feat: charge cards twice", "a moved head waits for the whole review");
        assert!(app.poll.mr_due.is_some(), "polling goes on either way");
    }

    #[test]
    fn queue_failures_toast_and_stop_the_spinner() {
        let mut app = app();
        app.apply(Incoming::Failed { what: Failure::Queue, message: "HTTP 401".into() });
        assert!(!app.queue_loading);
        let toast = app.live_toast().unwrap();
        assert!(toast.danger && toast.text.contains("r to retry"));
        app.now += Duration::from_secs(5);
        assert!(app.live_toast().is_none(), "toasts age out");
    }

    #[test]
    fn a_queue_failure_keeps_the_queue_already_shown() {
        let mut app = with_queue();
        app.apply(Incoming::Failed { what: Failure::Queue, message: "HTTP 502".into() });
        assert!(!render(&mut app, 100, 16).contains("did not load"));
    }

    #[test]
    fn a_queue_failure_marks_the_queue_shown_as_not_refreshed_until_one_lands() {
        let mut app = with_queue();
        app.apply(Incoming::Failed { what: Failure::Queue, message: "timed out".into() });
        assert_eq!(app.live_toast().unwrap().text, "queue not refreshed: timed out · r to retry");
        app.now += Duration::from_secs(5);
        assert!(render(&mut app, 160, 16).contains("Queue · all · ≤7d · not refreshed"), "the mark outlives the toast");
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: sections(), opened: HashMap::new(), cached: false });
        assert!(!render(&mut app, 100, 16).contains("not refreshed"));
    }

    #[test]
    fn a_size_that_lands_fills_the_row_listed_at_its_head() {
        let shown = sections();
        let waiting = |mr: &QueueMr| QueueMr { size: None, ..mr.clone() };
        let mut app = with_queue();
        app.apply(Incoming::Queue {
            scope: None,
            me: "nina".into(),
            sections: Sections { to_review: shown.to_review.iter().map(waiting).collect(), ..shown.clone() },
            opened: HashMap::new(),
            cached: false,
        });
        let size = Size { additions: 2, deletions: 1, files: 1 };
        let row = &shown.to_review[0];
        let at = MrHead { key: row.key(), head: row.head.clone().unwrap() };
        app.apply(Incoming::Sizes(vec![SizeAt { mr: at, size }]));
        assert_eq!(app.sections.as_ref().map(|s| s.to_review[0].size), Some(Some(size)));
    }

    #[test]
    fn a_missing_part_of_the_queue_warns() {
        let mut app = with_queue();
        app.apply(Incoming::Failed { what: Failure::QueuePart, message: "the open MRs of acme/widgets did not load: timed out".into() });
        let toast = app.live_toast().unwrap();
        assert!(toast.danger && toast.text.contains("acme/widgets"));
    }

    #[test]
    fn a_poll_that_brings_notes_says_so_until_the_next_key() {
        let mut app = with_review();
        let mut more = discussions();
        let extra = more[1].notes[0].clone();
        more[1].notes.push(crate::forge::Note { id: NoteId(999), ..extra });
        app.apply(Incoming::Discussions { key: mr_key(), discussions: more });
        assert_eq!(app.news.as_deref(), Some("● 1 new note"));
        assert!(render(&mut app, 120, 20).contains("● 1 new note"));
        press(&mut app, "j");
        assert_eq!(app.news, None);
    }
}

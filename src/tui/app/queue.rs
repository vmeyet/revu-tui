use super::order::{self, ViewChange};
use super::trail::Zoom;
use super::{Action, App};
use crate::diff::fold::{Fold, FoldMove};
use crate::forge::{MergeVerdict, PipelineStatus, ProjectPath, QueueMr, Sections};
use crate::track::stack::{self, Item};

/// The one glyph at the right edge of a queue row, most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Badge {
    Failed,
    Running,
    Activity,
    Draft,
}

/// The section of the worktree revu ran from: always one row, so it counts none.
pub(crate) const HERE: &str = "HERE";

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum QueueRow<'a> {
    Section {
        name: &'static str,
        count: usize,
        open: bool,
    },
    Mr(&'a QueueMr),
    /// The MRs of one project inside a section, while the queue shows every project; folded, it is this one row.
    Project {
        /// Its fold, as [`super::order::project_fold`] keeps it.
        id: String,
        path: &'a ProjectPath,
        count: usize,
        open: bool,
    },
    /// A chain of one author's MRs, each built on the one below; folded, it is this one row.
    Stack {
        id: String,
        mrs: Vec<&'a QueueMr>,
        open: bool,
    },
    /// A member of an unfolded stack, drawn under its stack row.
    Stacked(&'a QueueMr),
}

impl QueueRow<'_> {
    /// The cursor may land on it: an MR, a stack, or the header of a folded section or project.
    pub(crate) fn selectable(&self) -> bool {
        matches!(
            self,
            Self::Mr(_) | Self::Stack { .. } | Self::Stacked(_) | Self::Section { open: false, .. } | Self::Project { open: false, .. }
        )
    }

    /// The row shows the MR `key`: its own row, or the folded stack holding it.
    pub(crate) fn shows(&self, key: &crate::forge::MrKey) -> bool {
        match self {
            Self::Mr(mr) | Self::Stacked(mr) => mr.key() == *key,
            Self::Stack { mrs, open: false, .. } => mrs.iter().any(|mr| mr.key() == *key),
            Self::Stack { open: true, .. } | Self::Section { .. } | Self::Project { .. } => false,
        }
    }
}

/// Every section the forge fills, in the order the queue shows them under PINNED.
fn section_lists(sections: &Sections) -> [(&'static str, Vec<&QueueMr>); 9] {
    [
        ("TO REVIEW", sections.to_review.iter().collect()),
        ("MINE", sections.mine.iter().collect()),
        ("READY", sections.ready.iter().collect()),
        ("MENTIONS", sections.mentioned_outside()),
        ("WATCHING", sections.watching.iter().collect()),
        ("OPEN", sections.open.iter().collect()),
        ("DRAFTS", sections.drafts.iter().collect()),
        ("DONE", sections.done.iter().collect()),
        ("OTHER", sections.other.iter().collect()),
    ]
}

impl App {
    /// Sections and their rows after the cutoff and the filter; a section with no match
    /// still shows its header, except the ones that only exist when they hold something. A pinned
    /// MR leaves its section for PINNED, on top.
    pub(crate) fn queue_rows(&self) -> Vec<QueueRow<'_>> {
        let Some(sections) = &self.sections else { return vec![] };
        if self.is_local() {
            return self.worktree_rows(sections);
        }
        let unpinned = section_lists(sections)
            .map(|(name, mrs)| (name, mrs.into_iter().filter(|mr| !self.is_pinned(mr) && !self.hidden_by_cutoff(name, mr)).collect()));
        let groups = std::iter::once(("PINNED", self.pinned(sections))).chain(unpinned);
        let mut rows = Vec::new();
        for (name, mrs) in groups {
            let open = !self.queue_view.closed_sections.contains(name);
            let only_when_filled = matches!(name, "PINNED" | "READY" | "MENTIONS" | "OPEN" | "DRAFTS" | "OTHER") && mrs.is_empty();
            let matching = self.in_order(mrs.into_iter().filter(|mr| self.matches_filter(mr)).collect());
            if only_when_filled || (name == "DONE" && matching.is_empty() && self.filter.is_empty()) {
                continue;
            }
            rows.push(QueueRow::Section { name, count: matching.len(), open });
            if !open {
                continue;
            }
            rows.extend(self.by_project(name, &matching));
        }
        rows
    }

    /// How many MRs the cutoff hides from the queue.
    pub(super) fn hidden_count(&self) -> usize {
        let Some(sections) = self.sections.as_ref().filter(|_| !self.is_local()) else { return 0 };
        section_lists(sections).into_iter().map(|(name, mrs)| mrs.into_iter().filter(|mr| self.hidden_by_cutoff(name, mr)).count()).sum()
    }

    /// The worktree screen: what the local backend sorted in three lists, a section for each that holds a row.
    fn worktree_rows<'m>(&self, sections: &'m Sections) -> Vec<QueueRow<'m>> {
        let groups = [(HERE, &sections.mine), ("AHEAD", &sections.to_review), ("NOTHING AHEAD", &sections.open)];
        let mut rows = Vec::new();
        for (name, mrs) in groups.into_iter().filter(|(_, mrs)| !mrs.is_empty()) {
            let open = !self.queue_view.closed_sections.contains(name);
            let matching = self.in_order(mrs.iter().filter(|mr| self.matches_filter(mr)).collect());
            rows.push(QueueRow::Section { name, count: matching.len(), open });
            if open {
                rows.extend(matching.into_iter().map(QueueRow::Mr));
            }
        }
        rows
    }

    /// The pinned MRs of every section, newest activity first as the forge lists any section.
    fn pinned<'m>(&self, sections: &'m Sections) -> Vec<&'m QueueMr> {
        let mut pinned: Vec<&QueueMr> = sections.all().filter(|mr| self.is_pinned(mr)).collect();
        pinned.sort_by_key(|mr| std::cmp::Reverse(mr.updated_at));
        pinned
    }

    /// `mrs` as rows, each chain as one stack row, followed by its MRs when it is unfolded.
    pub(super) fn stacked<'m>(&self, mrs: &[&'m QueueMr]) -> Vec<QueueRow<'m>> {
        let mut rows = vec![];
        for item in stack::group(mrs) {
            match item {
                Item::Single(mr) => rows.push(QueueRow::Mr(mr)),
                Item::Stack(stack) => {
                    let open = self.queue_view.open_stacks.contains(&stack.id);
                    let members: Vec<&QueueMr> = if open { stack.mrs.clone() } else { vec![] };
                    rows.push(QueueRow::Stack { id: stack.id, mrs: stack.mrs, open });
                    rows.extend(members.into_iter().map(QueueRow::Stacked));
                }
            }
        }
        rows
    }

    /// A section's rows as the forge lists them, newest activity first, or most urgent first once Jev ranked them;
    /// what others already review last.
    pub(super) fn in_order<'m>(&self, rows: Vec<&'m QueueMr>) -> Vec<&'m QueueMr> {
        let ranked = if self.triaged() { order::by_urgency(rows, |mr| self.urgency(mr)) } else { rows };
        let (fresh, reviewed): (Vec<_>, Vec<_>) =
            ranked.into_iter().partition(|mr| mr.reason.as_ref().is_none_or(crate::forge::rules::Reason::moves_out));
        fresh.into_iter().chain(reviewed).collect()
    }

    /// Why the selected MR sits where it does, when a "needs me" rule placed it: the status line says it.
    pub(crate) fn selected_reason(&self) -> Option<String> {
        self.selected_mr()?.reason.as_ref().map(ToString::to_string)
    }

    pub(super) fn change_view(&mut self, change: ViewChange) -> Vec<Action> {
        self.queue_view = change.clone().apply(std::mem::take(&mut self.queue_view));
        self.queue_settle();
        self.next_save += 1;
        vec![Action::ChangeQueueView { scope: self.scope(), change, order: self.next_save }]
    }

    /// What the queue title says after the scope: the filter (or the view that set it) and the cutoff.
    pub(crate) fn queue_view_label(&self) -> Option<String> {
        let filter = if self.filter.is_empty() { None } else { Some(self.view.clone().unwrap_or_else(|| self.filter.as_str().to_owned())) };
        let cutoff = self.cutoff.label().filter(|_| !self.is_local());
        let hidden = Some(self.hidden_count()).filter(|&n| n > 0).map(|n| format!("{n} hidden"));
        let words: Vec<String> = filter.into_iter().chain(cutoff).chain(hidden).collect();
        (!words.is_empty()).then(|| words.join(" · "))
    }

    pub(crate) fn queue_is_empty(&self) -> bool {
        self.sections.as_ref().is_some_and(|s| s == &Sections::default())
    }

    pub(super) fn matches_filter(&self, mr: &QueueMr) -> bool {
        self.filter.matches(mr, self.me.on_row(mr))
    }

    /// `'` then a letter, or a digit: the saved view of that first letter, or that rank, filters
    /// the queue; the title names it. Anything else leaves the queue as it was.
    pub(super) fn apply_view(&mut self, pick: char) {
        let chosen = match pick.to_digit(10) {
            Some(rank @ 1..=9) => self.views.get(rank as usize - 1),
            _ => self.views.iter().find(|(name, _)| name.chars().next().is_some_and(|c| c.eq_ignore_ascii_case(&pick))),
        };
        let Some((name, query)) = chosen.cloned() else {
            self.toast(format!("no view on `{pick}` · [queue.views] in the config"));
            return;
        };
        self.filter.set(query);
        self.view = Some(name);
        self.queue_settle();
    }

    /// What `'` offers while it waits for its letter: `f front · b backlog`.
    pub(crate) fn views_hint(&self) -> String {
        let listed: Vec<String> =
            self.views.iter().filter_map(|(name, _)| name.chars().next().map(|first| format!("{first} {name}"))).collect();
        if listed.is_empty() { "no saved views: [queue.views] in the config".into() } else { format!("views: {}", listed.join(" · ")) }
    }

    pub(super) fn selected_mr(&self) -> Option<&QueueMr> {
        match self.queue_rows().get(self.queue_selected) {
            Some(QueueRow::Mr(mr) | QueueRow::Stacked(mr)) => Some(mr),
            _ => None,
        }
    }

    /// A stack's badge: the most pressing of its MRs' badges.
    pub(crate) fn stack_badge(&self, mrs: &[&QueueMr]) -> Option<Badge> {
        mrs.iter().filter_map(|mr| self.badge(mr)).min()
    }

    /// A stack carries the approval mark when every one of its MRs does.
    pub(crate) fn stack_approved(&self, mrs: &[&QueueMr]) -> bool {
        !mrs.is_empty() && mrs.iter().all(|mr| self.approved(mr))
    }

    /// The approval mark, beside the badge: on my MR, the forge would let it merge; on anyone
    /// else's, I approved it. An MR no rule guards counts as approved, so mine also needs an approver.
    pub(crate) fn approved(&self, mr: &QueueMr) -> bool {
        let me = self.me.on_row(mr);
        if me.is(&mr.author) { mr.approved && !mr.approved_by.is_empty() } else { mr.approved_by_me(me) }
    }

    /// My MR the queue last read as mergeable: the row's green `M`, a hint, since `M` reads any row's MR again.
    pub(crate) fn mergeable_now(&self, mr: &QueueMr) -> bool {
        mr.merge_verdict == MergeVerdict::Mergeable && self.me.on_row(mr).is(&mr.author)
    }

    /// The row's host, named only when rows from several hosts share the queue.
    pub(crate) fn host_tag(&self, mr: &QueueMr) -> Option<String> {
        self.sections.as_ref().filter(|s| s.mixes_hosts()).and_then(|_| self.hosts.tag(&mr.key()))
    }

    pub(crate) fn badge(&self, mr: &QueueMr) -> Option<Badge> {
        let failed = mr.conflicts || mr.pipeline == Some(PipelineStatus::Failed);
        let running = mr.pipeline.is_some_and(PipelineStatus::is_running);
        let activity = self.opened.get(&mr.key()).is_some_and(|opened| mr.updated_at > *opened);
        [(failed, Badge::Failed), (running, Badge::Running), (activity, Badge::Activity), (mr.draft, Badge::Draft)]
            .into_iter()
            .find_map(|(on, badge)| on.then_some(badge))
    }

    /// The cursor walks MR rows and the headers of folded sections and projects, the only row such a fold has.
    pub(super) fn queue_move(&mut self, delta: isize) {
        let selectable = self.queue_selectable();
        if selectable.is_empty() {
            self.queue_selected = 0;
            return;
        }
        let at = selectable.iter().position(|&i| i >= self.queue_selected).unwrap_or(selectable.len() - 1);
        let next = (at as isize + delta).clamp(0, selectable.len() as isize - 1) as usize;
        self.queue_selected = selectable[next];
    }

    fn queue_selectable(&self) -> Vec<usize> {
        self.queue_rows().iter().enumerate().filter(|(_, row)| row.selectable()).map(|(i, _)| i).collect()
    }

    pub(super) fn queue_first(&mut self) {
        self.queue_selected = 0;
        self.queue_move(0);
    }

    pub(super) fn queue_last(&mut self) {
        self.queue_selected = usize::MAX;
        self.queue_move(0);
    }

    /// After the rows changed under the cursor: land on the nearest row the cursor may take.
    pub(super) fn queue_settle(&mut self) {
        let len = self.queue_rows().len();
        self.queue_selected = self.queue_selected.min(len.saturating_sub(1));
        self.queue_move(0);
    }

    /// The section the cursor sits in: its header, or the header above its MR.
    fn section_here(&self) -> Option<&'static str> {
        self.queue_rows().into_iter().take(self.queue_selected + 1).rev().find_map(|row| match row {
            QueueRow::Section { name, .. } => Some(name),
            QueueRow::Mr(_) | QueueRow::Project { .. } | QueueRow::Stack { .. } | QueueRow::Stacked(_) => None,
        })
    }

    /// `zo`, `zc`, `za` and `enter` on a header: open, close or flip the section under the cursor,
    /// and keep the cursor on its header when the section closes over it.
    pub(super) fn fold_section(&mut self, fold_move: FoldMove) -> Vec<Action> {
        let Some(name) = self.section_here() else { return vec![] };
        let now = if self.queue_view.closed_sections.contains(name) { Fold::Closed } else { Fold::Open };
        if let Some(header) = self.queue_rows().iter().position(|r| matches!(r, QueueRow::Section { name: n, .. } if *n == name)) {
            self.queue_selected = header;
        }
        self.change_view(ViewChange::Section { name: name.to_owned(), closed: fold_move.after(now) == Fold::Closed })
    }

    /// The stack under the cursor: its row, or the row of the stack an unfolded MR belongs to.
    fn stack_here(&self) -> Option<(usize, String)> {
        let rows = self.queue_rows();
        match rows.get(self.queue_selected)? {
            QueueRow::Stack { id, .. } => Some((self.queue_selected, id.clone())),
            QueueRow::Stacked(_) => rows[..self.queue_selected].iter().enumerate().rev().find_map(|(i, row)| match row {
                QueueRow::Stack { id, .. } => Some((i, id.clone())),
                _ => None,
            }),
            _ => None,
        }
    }

    /// `zo`, `zc`, `za` and `enter` on a stack: unfold it MR by MR, or fold it back into its row,
    /// the cursor on that row. `None` when the cursor is on no stack, so the section folds instead.
    pub(super) fn fold_stack(&mut self, fold_move: FoldMove) -> Option<Vec<Action>> {
        let (row, id) = self.stack_here()?;
        let now = if self.queue_view.open_stacks.contains(&id) { Fold::Open } else { Fold::Closed };
        let next = fold_move.after(now);
        if next == Fold::Closed {
            self.queue_selected = row;
        }
        Some(self.change_view(ViewChange::Stack { id, open: next == Fold::Open }))
    }

    pub(super) fn open_selected(&mut self) -> Vec<Action> {
        if matches!(self.queue_rows().get(self.queue_selected), Some(QueueRow::Section { .. })) {
            return self.fold_section(FoldMove::Toggle);
        }
        if matches!(self.queue_rows().get(self.queue_selected), Some(QueueRow::Stack { .. })) {
            return self.fold_stack(FoldMove::Toggle).unwrap_or_default();
        }
        if matches!(self.queue_rows().get(self.queue_selected), Some(QueueRow::Project { .. })) {
            return self.fold_project(FoldMove::Toggle).unwrap_or_default();
        }
        self.selected_mr().map(QueueMr::key).map(|key| self.open_mr(key)).unwrap_or_default()
    }

    /// Shows the MR `key` with the cursor on its newest mention, when it has one.
    pub(super) fn open_mr(&mut self, key: crate::forge::MrKey) -> Vec<Action> {
        self.aim_at_mention(&key);
        let opening = self.open_key(key);
        [opening, self.land_on_mention()].concat()
    }

    /// Shows the MR `key` in the review, fetching it unless it is the one already open: then its own diff comes back
    /// over one commit's, since the reader asked for the MR. The queue's cursor goes to its row, or to the folded stack
    /// that holds it, when the queue shows either.
    pub(super) fn open_key(&mut self, key: crate::forge::MrKey) -> Vec<Action> {
        self.select_in_queue(&key);
        if self.open.as_ref().is_some_and(|o| o.key == key) {
            self.stay_on_the_open_mr();
            self.back_on_the_mr();
            self.go_in(Zoom::Diff);
            return vec![];
        }
        self.opening = Some(key.clone());
        self.go_in(Zoom::Diff);
        vec![Action::Open(key)]
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{MergeVerdict, Where};
    use crate::tui::app::test_support::*;

    #[test]
    fn the_queue_lands_in_sections_and_the_cursor_on_the_first_mr() {
        let app = with_queue();
        assert!(!app.queue_loading);
        assert!(app.poll.queue_due.is_some());
        assert_eq!(app.selected_mr().map(|m| m.number), Some(42));
        let rows = app.queue_rows();
        assert!(matches!(rows[0], QueueRow::Section { name: "TO REVIEW", count: 1, open: true }));
        assert!(rows.iter().any(|r| matches!(r, QueueRow::Section { name: "DONE", open: false, .. })));
    }

    #[test]
    fn j_and_k_skip_section_headers_and_stop_at_the_ends() {
        let mut app = with_queue();
        press(&mut app, "j");
        assert_eq!(app.selected_mr().map(|m| m.number), Some(41), "MINE header is skipped");
        press(&mut app, "kkk");
        assert_eq!(app.selected_mr().map(|m| m.number), Some(42));
        press(&mut app, "G");
        assert!(app.selected_mr().is_none(), "the last row is the folded Done header");
        press(&mut app, "k");
        assert_eq!(app.selected_mr().map(|m| m.number), Some(35));
        press(&mut app, "g");
        assert_eq!(app.selected_mr().map(|m| m.number), Some(42));
    }

    #[test]
    fn zo_and_zc_fold_the_section_under_the_cursor() {
        let mut app = with_queue();
        press(&mut app, "G");
        assert!(app.selected_mr().is_none(), "the folded Done header takes the cursor");
        press(&mut app, "zo");
        assert!(!app.queue_view.closed_sections.contains("DONE"));
        press(&mut app, "G");
        assert_eq!(app.selected_mr().map(|m| m.number), Some(40));
        press(&mut app, "zczc");
        assert!(app.queue_view.closed_sections.contains("DONE"));
        assert!(matches!(app.queue_rows()[app.queue_selected], QueueRow::Section { name: "DONE", .. }), "the cursor stays on its header");
        press(&mut app, "g");
        press(&mut app, "zczc");
        assert!(app.queue_view.closed_sections.contains("TO REVIEW"), "any section folds, not only Done");
        assert!(matches!(app.queue_rows()[app.queue_selected], QueueRow::Section { name: "TO REVIEW", .. }));
        app.handle_key(code(KeyCode::Enter));
        assert!(!app.queue_view.closed_sections.contains("TO REVIEW"), "enter on a folded header opens it");
    }

    #[test]
    fn a_folded_section_is_saved_and_comes_back_folded() {
        let mut app = with_queue();
        press(&mut app, "gzc");
        let actions = press(&mut app, "zc");
        let [Action::ChangeQueueView { change, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(change, &ViewChange::Section { name: "TO REVIEW".into(), closed: true });
        let mut next = with_queue();
        next.apply(Incoming::QueueView { scope: next.scope(), view: change.clone().apply(QueueView::default()) });
        assert!(
            next.queue_rows().iter().any(|r| matches!(r, QueueRow::Section { name: "TO REVIEW", open: false, .. })),
            "folded after a restart"
        );
    }

    #[test]
    fn folding_a_folded_section_again_saves_the_same_choice() {
        let mut app = with_queue();
        press(&mut app, "gzczc");
        let actions = press(&mut app, "zc");
        let [Action::ChangeQueueView { change, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(change, &ViewChange::Section { name: "TO REVIEW".into(), closed: true });
    }

    #[test]
    fn a_view_saved_before_folds_were_kept_folds_done_drafts_and_other() {
        let old: QueueView = serde_json::from_str(r#"{"order":"updated","by_author":true}"#).unwrap();
        assert_eq!(old.closed_sections, QueueView::default().closed_sections);
        assert!(old.closed_sections.contains("DONE") && !old.closed_sections.contains("OPEN"));
    }

    #[test]
    fn the_filter_narrows_live_and_esc_clears_it() {
        let mut app = with_queue();
        press(&mut app, "/runner");
        assert!(app.filtering);
        assert_eq!(app.selected_mr().map(|m| m.number), Some(35));
        app.handle_key(code(KeyCode::Enter));
        assert!(!app.filtering && app.filter.as_str() == "runner");
        app.handle_key(code(KeyCode::Esc));
        assert!(app.filter.is_empty());
        press(&mut app, "/omar");
        let iids: Vec<u64> = app.queue_rows().iter().filter_map(|r| if let QueueRow::Mr(m) = r { Some(m.number) } else { None }).collect();
        assert_eq!(iids, [42, 35], "author matches too");
        app.handle_key(code(KeyCode::Esc));
        assert!(app.filter.is_empty() && !app.filtering);
    }

    #[test]
    fn badges_follow_the_spec_order() {
        let mut app = with_queue();
        assert_eq!(app.badge(&queued(40)), Some(Badge::Failed));
        assert_eq!(app.badge(&queued(35)), Some(Badge::Running));
        assert_eq!(app.badge(&queued(42)), None);
        app.opened.insert(mr_key(), "2026-09-21T00:00:00Z".parse().unwrap());
        assert_eq!(app.badge(&queued(42)), Some(Badge::Activity), "updated after it was last opened");
        app.opened.insert(mr_key(), today());
        assert_eq!(app.badge(&queued(42)), None);
    }

    fn queued(number: u64) -> QueueMr {
        let sections = sections();
        [sections.to_review, sections.mine, sections.watching, sections.done].into_iter().flatten().find(|m| m.number == number).unwrap()
    }

    #[test]
    fn my_mr_carries_the_approval_mark_once_the_forge_would_merge_it() {
        let app = with_queue();
        let mine = queued(41);
        assert!(app.me.on_row(&mine).is(&mine.author));
        assert!(!app.approved(&mine), "not approved");
        assert!(app.approved(&QueueMr { approved: true, approved_by: vec!["lea".into()], ..mine.clone() }));
        assert!(!app.approved(&QueueMr { approved: true, ..mine }), "no approval rule and nobody approved");
    }

    #[test]
    fn only_my_mr_the_forge_would_merge_now_carries_the_merge_mark_over_the_approval() {
        let app = with_queue();
        let mergeable =
            |mr: QueueMr| QueueMr { merge_verdict: MergeVerdict::Mergeable, approved: true, approved_by: vec!["lea".into()], ..mr };
        let symbol = |mr: &QueueMr| crate::tui::marks::Marks::for_row(&app, mr).approval.map(|glyph| glyph.symbol);
        assert_eq!(symbol(&mergeable(queued(41))), Some("M"));
        assert_eq!(symbol(&QueueMr { merge_verdict: MergeVerdict::NotApproved, ..mergeable(queued(41)) }), Some("✓"));
        assert!(!app.mergeable_now(&mergeable(queued(42))), "not mine: M does not merge it");
    }

    #[test]
    fn someone_elses_mr_carries_the_approval_mark_when_i_approved_it() {
        let app = with_queue();
        let theirs = queued(42);
        assert!(!app.approved(&theirs));
        assert!(!app.approved(&QueueMr { approved: true, approved_by: vec!["lea".into()], ..theirs.clone() }), "approved, not by me");
        assert!(app.approved(&QueueMr { approved_by: vec!["nina".into()], ..theirs }));
    }

    #[test]
    fn a_failed_mr_i_approved_shows_both_marks() {
        let mut app = with_queue();
        let failed = queued(40);
        assert_eq!((app.badge(&failed), app.approved(&failed)), (Some(Badge::Failed), true));
        press(&mut app, "Gzo");
        let screen = render(&mut app, 100, 20);
        assert!(screen.contains("✓ ✗ │"), "{screen}");
    }

    #[test]
    fn in_a_checkout_the_queue_starts_on_its_project_and_star_widens_it() {
        let mut app = scoped_app();
        let scope = Some("acme/widgets".into());
        assert_eq!(app.start(), vec![Action::LoadQueue { scope: scope.clone(), from_cache: true }]);
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        assert!(app.queue_rows().iter().any(|r| matches!(r, QueueRow::Section { name: "OPEN", count: 1, .. })));
        assert!(app.queue_rows().iter().any(|r| matches!(r, QueueRow::Section { name: "DRAFTS", count: 1, open: false })));
        assert_eq!(press(&mut app, "*"), vec![Action::LoadQueue { scope: None, from_cache: true }]);
        assert_eq!(app.sections, None, "the project's list is gone before the wider one paints");
        assert_eq!(press(&mut app, "*"), vec![Action::LoadQueue { scope, from_cache: true }]);
    }

    #[test]
    fn an_answer_for_the_other_scope_is_dropped_and_a_cached_one_never_hides_a_fresh_one() {
        let mut app = scoped_app();
        app.apply(queue_answer(None, sections(), false));
        assert_eq!(app.sections, None, "the answer to a scope we left");
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), true));
        assert!(app.sections.is_some() && app.queue_loading, "the cache paints while the fetch runs");
        app.apply(queue_answer(Some("acme/widgets"), Sections::default(), false));
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), true));
        assert_eq!(app.sections, Some(Sections::default()), "a late cache answer never replaces a fresh one");
        assert!(!app.queue_loading);
    }

    #[test]
    fn star_outside_a_checkout_says_why_it_does_nothing() {
        let mut app = with_queue();
        assert_eq!(press(&mut app, "*"), vec![]);
        assert!(app.live_toast().unwrap().text.contains("checkout"));
    }

    fn answer_naming_me(me: &str, cached: bool) -> Incoming {
        Incoming::Queue { scope: None, me: me.into(), sections: sections(), opened: HashMap::new(), cached }
    }

    fn remembered(app: &mut App) -> Vec<Action> {
        app.take_actions().into_iter().filter(|action| matches!(action, Action::RememberMe { .. })).collect()
    }

    #[test]
    fn the_queue_names_me_when_no_login_did_and_saves_nothing() {
        let mut app = App::new(Settings { me: Identities::default(), ..settings() });
        app.apply(answer_naming_me("nina", false));
        assert_eq!((remembered(&mut app), app.me), (vec![], "nina".into()));
    }

    #[test]
    fn the_name_of_the_config_holds_until_a_forge_answers_whatever_the_cache_says() {
        let mut app = App::new(settings());
        app.apply(answer_naming_me("nina-then", true));
        assert_eq!(app.me, "nina".into());
    }

    #[test]
    fn the_name_the_forge_answers_replaces_a_stale_one_and_is_saved_once() {
        let mut app = App::new(Settings { me: "nina-then".into(), ..settings() });
        app.apply(answer_naming_me("nina", false));
        assert_eq!(app.me, "nina".into());
        assert_eq!(remembered(&mut app), [Action::RememberMe { host: "gitlab.com".into(), username: "nina".into() }]);
        app.apply(answer_naming_me("nina", false));
        assert_eq!(remembered(&mut app), [], "a name that did not change is not saved again");
    }

    #[test]
    fn a_token_from_the_environment_names_me_for_the_session_and_saves_only_the_other_hosts() {
        let me = Identities::from("nina").with_host("github.com".into(), "nina-then".into());
        let mut app = App::new(Settings { me, token: crate::auth::Source::Env, hosts: two_hosts(), ..settings() });
        let answered = Identities::from("build-bot").with_host("github.com".into(), "nina-gh".into());
        app.apply(Incoming::Queue { scope: None, me: answered, sections: sections(), opened: HashMap::new(), cached: false });
        assert!(app.approved(&QueueMr { approved_by: vec!["build-bot".into()], ..queued(42) }), "the forge's name decides what is mine");
        assert_eq!(remembered(&mut app), [Action::RememberMe { host: "github.com".into(), username: "nina-gh".into() }]);
    }

    #[test]
    fn a_row_of_another_host_is_approved_by_me_under_my_name_there() {
        let mut app = App::new(Settings { hosts: two_hosts(), ..settings() });
        app.me = Identities::from("nina").with_host("github.com".into(), "nina-gh".into());
        let there = QueueMr { host: Where::Other("github.com".into()), approved_by: vec!["nina-gh".into()], ..queued(42) };
        assert!(app.approved(&there));
        assert!(!app.approved(&QueueMr { host: Where::Main, ..there }), "that name is nobody on the main host");
    }

    #[test]
    fn a_queue_across_hosts_tags_each_row_and_opens_it_on_its_host() {
        let hosts = crate::forge::Hosts {
            others: vec![("github.com".into(), Kind::GitHub)],
            ..crate::forge::Hosts::one("gitlab.com", Kind::GitLab)
        };
        let mut app = App::new(Settings { hosts, ..settings() });
        let here = sections();
        let queue = fixture::queue(include_str!("../../forge/gitlab/fixtures/queue.json"));
        let there = queue.on_host(&"github.com".into()).sections(&[]);
        let merged = Sections::merge(vec![here, there]);
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: merged, opened: HashMap::new(), cached: false });
        let screen = render(&mut app, 120, 40);
        assert!(screen.contains("#42") && screen.contains("!42"), "the sigil tells the forges apart:\n{screen}");
        app.layout.queue_layout = crate::config::QueueLayout::Compact;
        let screen = render(&mut app, 120, 20);
        assert!(screen.contains("github") && screen.contains("gitlab"), "{screen}");
        let github_row = app.queue_rows().iter().position(|r| matches!(r, QueueRow::Mr(mr) if !mr.host.is_main())).unwrap();
        app.queue_selected = github_row;
        let actions = app.handle_key(code(KeyCode::Enter));
        let [Action::Open(key)] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!(key.host, Where::Other("github.com".into()));
    }

    fn two_hosts() -> crate::forge::Hosts {
        crate::forge::Hosts { others: vec![("github.com".into(), Kind::GitHub)], ..crate::forge::Hosts::one("gitlab.com", Kind::GitLab) }
    }

    #[test]
    fn inside_a_checkout_rows_carry_no_host_tag_even_with_two_hosts_logged_in() {
        let mut app = App::new(Settings { project: Some("acme/widgets".into()), hosts: two_hosts(), ..settings() });
        app.today = today();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        let mr = app.sections.as_ref().unwrap().open[0].clone();
        assert_eq!(app.host_tag(&mr), None);
        let screen = render(&mut app, 120, 20);
        assert!(!screen.contains("gitlab "), "{screen}");
    }

    #[test]
    fn the_merged_queue_tags_each_row_with_its_host() {
        let mut app = App::new(Settings { hosts: two_hosts(), ..settings() });
        app.today = today();
        let mut merged = sections();
        let mut there = merged.to_review[0].clone();
        there.host = Where::Other("github.com".into());
        there.number = 7;
        merged.mine.push(there.clone());
        app.apply(queue_answer(None, merged, false));
        assert_eq!(app.host_tag(&there).as_deref(), Some("github"));
        let here = app.sections.as_ref().unwrap().to_review[0].clone();
        assert_eq!(app.host_tag(&here).as_deref(), Some("gitlab"));
    }

    #[test]
    fn others_drafts_wait_folded_in_their_own_section_and_mine_stay_mine() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        let rows = app.queue_rows();
        let drafts = rows.iter().position(|r| matches!(r, QueueRow::Section { name: "DRAFTS", open: false, count: 1 })).unwrap();
        let done = rows.iter().position(|r| matches!(r, QueueRow::Section { name: "DONE", .. })).unwrap();
        let open = rows.iter().position(|r| matches!(r, QueueRow::Section { name: "OPEN", .. })).unwrap();
        assert!(open < drafts && drafts < done);
        assert!(rows.iter().any(|r| matches!(r, QueueRow::Mr(mr) if mr.number == 41 && mr.draft)), "my own draft is in Mine");
    }

    #[test]
    fn go_and_the_jump_reach_a_draft_folded_away_in_drafts() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        assert_eq!(app.completions_for("go "), ["!42", "!41", "!51", "!50", "!40"]);
        press(&mut app, ":");
        type_text(&mut app, "go !50");
        assert_eq!(app.opening, Some(MrKey::new("acme/widgets", 50)));
    }

    #[test]
    fn the_queue_filter_speaks_the_query_language_and_esc_clears_it() {
        let mut app = with_queue();
        press(&mut app, "/");
        type_text(&mut app, "@omar is:failing");
        let shown: Vec<u64> =
            app.queue_rows().iter().filter_map(|r| if let QueueRow::Mr(mr) = r { Some(mr.number) } else { None }).collect();
        assert!(shown.iter().all(|n| [42, 35].contains(n)), "{shown:?}");
        assert_eq!(app.queue_view_label().as_deref(), Some("@omar is:failing · ≤7d"));
        press(&mut app, "/");
        app.handle_key(code(KeyCode::Esc));
        assert_eq!((app.filter.as_str(), app.queue_view_label().as_deref()), ("", Some("≤7d")));
    }

    fn with_views() -> App {
        let views = vec![("backlog".to_owned(), "size:small".to_owned()), ("omar".to_owned(), "@omar".to_owned())];
        let mut app = App::new(Settings { views, ..settings() });
        app.today = today();
        app.apply(Incoming::Queue { scope: None, me: "nina".into(), sections: sections(), opened: HashMap::new(), cached: false });
        app
    }

    #[test]
    fn quote_then_a_letter_or_a_digit_applies_a_saved_view() {
        let mut app = with_views();
        press(&mut app, "'");
        assert!(app.views_hint().contains("b backlog · o omar"), "{}", app.views_hint());
        press(&mut app, "o");
        assert_eq!((app.filter.as_str(), app.view.as_deref()), ("@omar", Some("omar")));
        assert_eq!(app.queue_view_label().as_deref(), Some("omar · ≤7d"), "the title names the view");
        press(&mut app, "1");
        assert_eq!(app.view.as_deref(), Some("backlog"), "digits take views in name order");
        press(&mut app, "'z");
        assert!(app.live_toast().unwrap().text.contains("no view on `z`"));
        app.handle_key(code(KeyCode::Esc));
        assert!(app.filter.is_empty() && app.view.is_none());
    }

    #[test]
    fn the_status_line_lists_views_while_quote_waits() {
        let mut app = with_views();
        press(&mut app, "'");
        let screen = render(&mut app, 100, 12);
        assert!(screen.lines().last().unwrap().contains("' views: b backlog · o omar"), "{screen}");
    }

    #[test]
    fn what_the_rules_move_out_waits_folded_in_other_and_reviewed_mrs_sort_last() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), ruled_sections(), false));
        press(&mut app, "s");
        let rows = app.queue_rows();
        assert!(rows.iter().any(|r| matches!(r, QueueRow::Section { name: "OTHER", count: 1, open: false })));
        let open: Vec<u64> = rows
            .iter()
            .skip_while(|r| !matches!(r, QueueRow::Section { name: "OPEN", .. }))
            .skip(1)
            .take_while(|r| matches!(r, QueueRow::Mr(_)))
            .map(|r| match r {
                QueueRow::Mr(mr) => mr.number,
                _ => 0,
            })
            .collect();
        assert_eq!(open.last(), Some(&52), "reviewed by others sorts last: {open:?}");
        assert!(open.contains(&53));
    }

    #[test]
    fn the_status_line_says_why_the_selected_mr_sits_there() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), ruled_sections(), false));
        let at = app.queue_rows().iter().position(|r| matches!(r, QueueRow::Mr(mr) if mr.number == 52)).unwrap();
        app.queue_selected = at;
        assert_eq!(app.selected_reason().as_deref(), Some("reviewed by 2"));
        assert!(render(&mut app, 120, 30).lines().last().unwrap().contains("reviewed by 2"));
        app.queue_selected = app.queue_rows().iter().position(|r| matches!(r, QueueRow::Mr(mr) if mr.number == 53)).unwrap();
        assert_eq!(app.selected_reason(), None);
    }

    #[test]
    fn ready_sits_right_after_mine_and_a_failing_command_only_warns() {
        let mut app = scoped_app();
        let sections = scoped_sections();
        let picked = sections.open.iter().find(|mr| !mr.draft).cloned().unwrap();
        let sections = Sections {
            ready: vec![picked.clone()],
            open: sections.open.iter().filter(|mr| mr.number != picked.number).cloned().collect(),
            ..sections
        };
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        let names: Vec<&str> = app
            .queue_rows()
            .iter()
            .filter_map(|r| match r {
                QueueRow::Section { name, .. } => Some(*name),
                _ => None,
            })
            .collect();
        let at = |name| names.iter().position(|n| *n == name).unwrap();
        assert_eq!(at("READY"), at("MINE") + 1);
        app.apply(Incoming::Failed { what: Failure::Ready, message: "ready command `slack` failed: not logged in".into() });
        assert!(app.live_toast().unwrap().text.contains("not logged in"));
        assert!(app.sections.as_ref().is_some_and(|s| s.ready.len() == 1), "Ready keeps its last answer");
    }

    #[test]
    fn a_chain_of_one_authors_mrs_is_one_folded_row() {
        let app = stacked_app();
        let rows = app.queue_rows();
        let QueueRow::Stack { id, mrs, open } = &rows[stack_row(&app)] else { panic!() };
        assert_eq!((id.as_str(), mrs.iter().map(|m| m.number).collect::<Vec<_>>(), *open), ("acme/widgets!61", vec![61, 62, 63], false));
        assert!(!rows.iter().any(|r| matches!(r, QueueRow::Stacked(_))), "folded by default");
        assert!(!rows.iter().any(|r| matches!(r, QueueRow::Mr(mr) if mr.number == 62)), "its MRs are not rows of their own");
        assert_eq!(app.stack_badge(mrs), Some(Badge::Failed), "the worst badge of the stack");
    }

    #[test]
    fn enter_and_zo_unfold_a_stack_base_first_and_zc_folds_it_back_onto_its_row() {
        let mut app = stacked_app();
        app.queue_selected = stack_row(&app);
        let actions = app.handle_key(code(KeyCode::Enter));
        assert!(
            matches!(actions.as_slice(), [Action::ChangeQueueView { change: ViewChange::Stack { id, open: true }, .. }] if id == "acme/widgets!61")
        );
        let members: Vec<u64> =
            app.queue_rows().iter().filter_map(|r| if let QueueRow::Stacked(mr) = r { Some(mr.number) } else { None }).collect();
        assert_eq!(members, vec![61, 62, 63]);
        press(&mut app, "jj");
        assert_eq!(app.selected_mr().map(|mr| mr.number), Some(62), "an unfolded MR is a row the cursor takes and opens");
        press(&mut app, "zc");
        assert_eq!(app.queue_selected, stack_row(&app), "the cursor lands on the stack's row");
        assert!(!app.queue_rows().iter().any(|r| matches!(r, QueueRow::Stacked(_))));
        press(&mut app, "zo");
        assert!(app.queue_rows().iter().any(|r| matches!(r, QueueRow::Stacked(_))));
    }

    #[test]
    fn unfolding_an_unfolded_stack_again_saves_the_same_choice() {
        let mut app = stacked_app();
        app.queue_selected = stack_row(&app);
        press(&mut app, "zo");
        let actions = press(&mut app, "zo");
        assert!(
            matches!(actions.as_slice(), [Action::ChangeQueueView { change: ViewChange::Stack { id, open: true }, .. }] if id == "acme/widgets!61"),
            "{actions:?}"
        );
    }

    #[test]
    fn an_unfolded_stack_is_remembered_with_the_queue_view() {
        let mut app = stacked_app();
        let view = QueueView { open_stacks: BTreeSet::from(["acme/widgets!61".to_owned()]), ..QueueView::default() };
        app.apply(Incoming::QueueView { scope: Some("acme/widgets".into()), view });
        assert!(app.queue_rows().iter().any(|r| matches!(r, QueueRow::Stack { open: true, .. })));
    }

    #[test]
    fn zo_on_a_section_header_still_folds_the_section() {
        let mut app = stacked_app();
        app.queue_selected = app.queue_rows().iter().position(|r| matches!(r, QueueRow::Section { name: "OPEN", .. })).unwrap();
        press(&mut app, "zc");
        assert!(app.queue_rows().iter().any(|r| matches!(r, QueueRow::Section { name: "OPEN", open: false, .. })));
    }
}

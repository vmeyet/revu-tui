//! `M` in the diff or on the queue: merge my own MR once the forge says it can merge, or hand it the wait while its
//! pipeline runs, after a `y` that names the method.
use super::receiver::Receiver;
use super::{Action, App, Confirm, Focus, Open};
use crate::forge::{AutoMerge, Kind, MergeVerdict, Mr, MrKey, ONLY_MINE, QueueMr};

impl App {
    /// `M` in the diff: the question when the MR may merge, else why not.
    pub(super) fn merge_here(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let question = merge_question(&open.key, &open.review.mr, self.hosts.kind_of(&open.key));
        let read_again = if question.is_err() { read_again_while_unanswered(open) } else { vec![] };
        self.ask_to_merge(question);
        read_again
    }

    /// `M` on the queue: the row's MR is read fresh first, so the question rests on the forge's verdict of now; a
    /// second `M` while that read runs reads nothing more.
    pub(super) fn merge_selected(&mut self) -> Vec<Action> {
        let Some(key) = self.selected_mr().map(QueueMr::key) else { return vec![] };
        self.toast(format!("reading {} to merge…", self.hosts.reference(&key)));
        if !self.merge_reads.insert(key.clone()) {
            return vec![];
        }
        vec![Action::ReadToMerge(key)]
    }

    /// Why `M` pressed in `pane` is refused, as the forge last said; `None` where `M` asks, or reads the MR again to
    /// know. On the queue, the row decides only when it is not mine or its verdict is settled.
    pub(super) fn merge_refusal(&self, pane: Focus) -> Option<String> {
        if pane == Focus::Queue {
            let mr = self.selected_mr()?;
            if !self.me.on_row(mr).is(&mr.author) {
                return Some(ONLY_MINE.to_owned());
            }
            return settled(mr.merge_verdict)
                .then(|| mr.merge_verdict.refusal(0, self.hosts.kind_of(&mr.key()).left_precision()))
                .flatten();
        }
        let open = self.open.as_ref()?;
        match merge_step(&open.review.mr, self.hosts.kind_of(&open.key)) {
            MergeStep::Refuse(reason) if read_again_while_unanswered(open).is_empty() => Some(reason),
            _ => None,
        }
    }

    /// The MR `M` read on the queue: the same question as in its diff, unless a box opened meanwhile.
    pub(super) fn mr_to_merge(&mut self, key: &MrKey, mr: &Mr) {
        self.merge_reads.remove(key);
        if self.receiver() == Receiver::Panes {
            self.ask_to_merge(merge_question(key, mr, self.hosts.kind_of(key)));
        }
    }

    fn ask_to_merge(&mut self, question: Result<Confirm, String>) {
        match question {
            Ok(question) => self.confirm = Some(question),
            Err(reason) => self.warn(format!("cannot merge: {reason}")),
        }
    }

    /// The forge took the auto-merge, or dropped it: say so, and read the MR and the queue again so the header agrees.
    pub(super) fn auto_merge_changed(&mut self, key: &MrKey, change: &AutoMerge) -> Vec<Action> {
        let name = self.hosts.reference(key);
        self.toast(match change {
            AutoMerge::Set { .. } => format!("auto-merge set: {name} merges once the forge allows it"),
            AutoMerge::Cancel => format!("auto-merge of {name} cancelled"),
        });
        self.reread(key)
    }

    /// The forge merged it: say so, and read the MR and the queue again so it leaves Mine.
    pub(super) fn merged(&mut self, key: &MrKey) -> Vec<Action> {
        self.toast(format!("merged {}", self.hosts.reference(key)));
        self.reread(key)
    }

    /// The MR changed on the forge: read it and the queue again so the header and the rows agree.
    pub(super) fn reread(&mut self, key: &MrKey) -> Vec<Action> {
        let mut actions = vec![Action::RefreshMr(key.clone())];
        actions.extend(self.refresh_queue());
        actions
    }
}

/// What `M` does to an MR, as the forge last judged it: the one place its order of checks lives.
enum MergeStep {
    CancelAutoMerge,
    /// Its pipeline still runs: the forge merges it once it passes.
    AutoMerge,
    Merge,
    Refuse(String),
}

fn merge_step(mr: &Mr, kind: Kind) -> MergeStep {
    if mr.auto_merge && mr.change_refusal().is_none() {
        return MergeStep::CancelAutoMerge;
    }
    if mr.waits_on_its_pipeline() {
        return MergeStep::AutoMerge;
    }
    mr.merge_refusal(kind.left_precision()).map_or(MergeStep::Merge, MergeStep::Refuse)
}

/// What `M` asks about `mr`, on a forge of `kind`: cancel its auto-merge, set one while its pipeline runs, or merge it;
/// else why not.
fn merge_question(key: &MrKey, mr: &Mr, kind: Kind) -> Result<Confirm, String> {
    let (key, name) = (key.clone(), kind.reference(key.number));
    let (head, into, plan) = (mr.refs.head.clone(), mr.target_branch.clone(), mr.merge);
    match merge_step(mr, kind) {
        MergeStep::CancelAutoMerge => Ok(Confirm::CancelAutoMerge { key, name }),
        MergeStep::AutoMerge => Ok(Confirm::AutoMerge { key, name, head, into, plan }),
        MergeStep::Merge => Ok(Confirm::Merge { key, name, head, into, plan }),
        MergeStep::Refuse(reason) => Err(reason),
    }
}

/// A verdict that holds until the reader changes the MR on the forge, and never sits beside an auto-merge `M` could
/// cancel: the queue's row refuses `M` on it alone; any other verdict is read again fresh first.
fn settled(verdict: MergeVerdict) -> bool {
    matches!(verdict, MergeVerdict::Conflicts | MergeVerdict::Draft | MergeVerdict::NotOpen | MergeVerdict::NotAllowed)
}

/// My MR the forge gave no answer on yet is read again at once, alone, so the next `M` decides on a fresh verdict.
fn read_again_while_unanswered(open: &Open) -> Vec<Action> {
    let mr = &open.review.mr;
    match mr.merge_verdict {
        MergeVerdict::Checking | MergeVerdict::Unknown if mr.mine => {
            vec![Action::PollMr { key: open.key.clone(), head: mr.refs.head.clone() }]
        }
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::{AutoMerge, Kind};
    use crate::tui::app::test_support::*;

    #[test]
    fn big_m_asks_first_names_the_method_and_merges_only_on_y() {
        let mut app = with_mr(approved_and_mine);
        assert_eq!(press(&mut app, "M"), vec![]);
        assert!(render(&mut app, 150, 20).contains("merge !42 into main (squash, delete the branch)? y merges"));
        assert_eq!(press(&mut app, "n"), vec![], "any other key cancels");
        assert_eq!(app.live_toast().unwrap().text, "not merged");
        press(&mut app, "M");
        let actions = press(&mut app, "y");
        let [Action::Merge { key, head, plan }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!((key, head.as_str(), plan.method), (&mr_key(), "bbbb", crate::forge::MergeMethod::Squash));
        app.apply(Incoming::Merged { key: mr_key() });
        let follow = app.take_actions();
        assert!(follow.contains(&Action::RefreshMr(mr_key())), "{follow:?}");
        assert!(follow.iter().any(|a| matches!(a, Action::LoadQueue { .. })), "the queue reads again so the MR leaves Mine: {follow:?}");
        assert!(app.live_toast().unwrap().text.contains("merged !42"));
    }

    #[test]
    fn big_m_says_why_it_will_not_merge() {
        type Change = fn(Mr) -> Mr;
        let cases: [(Change, &str); 2] = [
            (|mr| mr, "cannot merge: only your own MRs merge from revu"),
            (
                |mr| Mr { merge_verdict: crate::forge::MergeVerdict::UnresolvedThreads, ..approved_and_mine(mr) },
                "cannot merge: its threads must be resolved first",
            ),
        ];
        for (change, reason) in cases {
            let mut app = with_mr(change);
            assert_eq!(press(&mut app, "M"), vec![]);
            assert!(app.confirm.is_none());
            assert_eq!(app.live_toast().unwrap().text, reason);
        }
    }

    #[test]
    fn big_m_on_github_gives_no_number_for_the_approvals_it_still_needs() {
        let mut app = with_mr(|mr| Mr { mine: true, merge_verdict: crate::forge::MergeVerdict::NotApproved, ..mr });
        app.hosts = crate::forge::Hosts::one("github.com", Kind::GitHub);
        press(&mut app, "M");
        assert_eq!(app.live_toast().unwrap().text, "cannot merge: it needs more approvals");
    }

    #[test]
    fn big_m_on_an_mr_the_forge_gave_no_answer_on_says_so_and_reads_the_mr_alone_again() {
        let cases = [
            (crate::forge::MergeVerdict::Checking, "cannot merge: the forge is still checking whether it can merge: try again in a moment"),
            (
                crate::forge::MergeVerdict::Unknown,
                "cannot merge: the forge did not say whether it can merge: try again in a moment, or merge it from its page",
            ),
        ];
        for (merge_verdict, reason) in cases {
            let mut app = with_mr(|mr| Mr { merge_verdict, ..approved_and_mine(mr) });
            assert_eq!(press(&mut app, "M"), vec![Action::PollMr { key: mr_key(), head: "bbbb".into() }]);
            assert!(app.confirm.is_none());
            assert_eq!(app.live_toast().unwrap().text, reason);
        }
    }

    fn running(mr: Mr) -> Mr {
        Mr { merge_verdict: crate::forge::MergeVerdict::PipelineRunning, ..approved_and_mine(mr) }
    }

    #[test]
    fn big_m_on_my_mr_whose_checks_run_asks_to_merge_once_the_forge_allows_it() {
        let mut app = with_mr(running);
        assert_eq!(press(&mut app, "M"), vec![]);
        let question = "merge !42 into main once the forge allows it (checks still running, squash, delete the branch)? y sets auto-merge";
        assert!(render(&mut app, 160, 20).contains(question));
    }

    #[test]
    fn any_other_key_than_y_leaves_auto_merge_unset() {
        let mut app = with_mr(running);
        press(&mut app, "M");
        assert_eq!(press(&mut app, "n"), vec![]);
        assert_eq!(app.live_toast().unwrap().text, "auto-merge not set");
    }

    #[test]
    fn y_sets_auto_merge_with_the_plan_and_the_head_shown() {
        let mut app = with_mr(running);
        press(&mut app, "M");
        let plan = crate::forge::MergePlan { method: crate::forge::MergeMethod::Squash, remove_branch: true };
        assert_eq!(press(&mut app, "y"), vec![Action::AutoMerge { key: mr_key(), change: AutoMerge::Set { head: "bbbb".into(), plan } }]);
    }

    #[test]
    fn auto_merge_set_says_so_and_reads_the_mr_and_the_queue_again() {
        let mut app = with_mr(running);
        let change = AutoMerge::Set { head: "bbbb".into(), plan: crate::forge::MergePlan::default() };
        app.apply(Incoming::AutoMergeChanged { key: mr_key(), change });
        let follow = app.take_actions();
        assert!(follow.contains(&Action::RefreshMr(mr_key())), "{follow:?}");
        assert!(follow.iter().any(|a| matches!(a, Action::LoadQueue { .. })), "{follow:?}");
        assert_eq!(app.live_toast().unwrap().text, "auto-merge set: !42 merges once the forge allows it");
    }

    fn auto_merging(mr: Mr) -> Mr {
        Mr { auto_merge: true, ..running(mr) }
    }

    #[test]
    fn the_header_shows_an_mr_set_to_auto_merge() {
        assert!(render(&mut with_mr(auto_merging), 150, 20).contains("auto-merge on"));
    }

    #[test]
    fn big_m_on_my_mr_set_to_auto_merge_offers_to_cancel_it_and_cancels_only_on_y() {
        let mut app = with_mr(auto_merging);
        press(&mut app, "M");
        assert!(render(&mut app, 150, 20).contains("cancel auto-merge of !42? y cancels it"));
        assert_eq!(press(&mut app, "y"), vec![Action::AutoMerge { key: mr_key(), change: AutoMerge::Cancel }]);
    }

    #[test]
    fn auto_merge_cancelled_says_so() {
        let mut app = with_mr(auto_merging);
        app.apply(Incoming::AutoMergeChanged { key: mr_key(), change: AutoMerge::Cancel });
        assert_eq!(app.live_toast().unwrap().text, "auto-merge of !42 cancelled");
    }

    /// The queue, read by omar, the author of its first row: !42.
    fn as_author() -> App {
        let mut app = with_queue();
        app.me = "omar".into();
        app
    }

    #[test]
    fn big_m_on_the_queue_reads_the_mr_of_my_row_fresh_first_and_says_so() {
        let mut app = as_author();
        assert_eq!(press(&mut app, "M"), vec![Action::ReadToMerge(mr_key())]);
        assert!(app.confirm.is_none());
        assert_eq!(app.live_toast().unwrap().text, "reading !42 to merge…");
    }

    #[test]
    fn big_m_on_someone_elses_row_says_why_without_asking_the_forge() {
        let mut app = with_queue();
        assert_eq!(press(&mut app, "M"), vec![]);
        assert_eq!(app.live_toast().unwrap().text, "cannot merge: only your own MRs merge from revu");
    }

    /// The queue, read by omar, its first row !42 as the forge judged it.
    fn as_author_of(merge_verdict: crate::forge::MergeVerdict) -> App {
        let mut sections = sections();
        sections.to_review[0].merge_verdict = merge_verdict;
        let mut app = app();
        app.apply(queue_answer(None, sections, false));
        app.me = "omar".into();
        app
    }

    #[test]
    fn big_m_on_my_row_the_forge_refused_says_why_without_asking_it() {
        let mut app = as_author_of(crate::forge::MergeVerdict::Conflicts);
        assert_eq!(press(&mut app, "M"), vec![]);
        assert_eq!(app.live_toast().unwrap().text, "cannot merge: it has conflicts with its target branch");
    }

    #[test]
    fn big_m_on_my_row_a_fresh_read_may_answer_otherwise_reads_it() {
        let mut app = as_author_of(crate::forge::MergeVerdict::NotApproved);
        assert_eq!(press(&mut app, "M"), vec![Action::ReadToMerge(mr_key())], "approved since, or its auto-merge to cancel");
    }

    #[test]
    fn the_help_on_the_queue_lists_m_only_where_the_forge_would_not_refuse_it() {
        let lists_m = |mut app: App| {
            press(&mut app, "?");
            render(&mut app, 150, 50).contains("merge your MR")
        };
        assert!(lists_m(as_author_of(crate::forge::MergeVerdict::Mergeable)));
        assert!(lists_m(as_author_of(crate::forge::MergeVerdict::Unknown)), "M reads the MR again to know");
        assert!(!lists_m(as_author_of(crate::forge::MergeVerdict::Conflicts)));
        assert!(!lists_m(with_queue()), "not mine");
    }

    #[test]
    fn every_key_on_the_queue_judges_each_m_by_the_mr_it_acts_on() {
        let lists = |change: fn(Mr) -> Mr, me: &str| {
            let mut app = with_mr(change);
            app.me = me.into();
            app.focus = Focus::Queue;
            press(&mut app, "??");
            let screen = render(&mut app, 160, 200);
            (screen.contains("merge mine"), screen.contains("merge your MR"))
        };
        assert_eq!(lists(approved_and_mine, "nina"), (true, false), "the open MR is mine, the row is not");
        assert_eq!(lists(|mr| mr, "omar"), (false, true), "the row is mine, the open MR is not");
    }

    #[test]
    fn the_diffs_m_is_refused_exactly_where_pressing_it_says_why() {
        use crate::forge::{MergeVerdict, MrState};
        let verdicts = [
            MergeVerdict::Mergeable,
            MergeVerdict::Checking,
            MergeVerdict::Conflicts,
            MergeVerdict::Behind,
            MergeVerdict::PipelineNotPassed,
            MergeVerdict::PipelineRunning,
            MergeVerdict::NotApproved,
            MergeVerdict::ChangesRequested,
            MergeVerdict::UnresolvedThreads,
            MergeVerdict::Draft,
            MergeVerdict::NotOpen,
            MergeVerdict::NotAllowed,
            MergeVerdict::Blocked,
            MergeVerdict::Unknown,
        ];
        let standings = [(false, false), (false, true), (true, false), (true, true)];
        for merge_verdict in verdicts {
            for (auto_merge, mine) in standings {
                for state in [MrState::Open, MrState::Merged] {
                    let mut app = with_mr(|mr| Mr { state, merge_verdict, auto_merge, mine, ..approved_and_mine(mr) });
                    let refusal = app.refusal(crate::act::Act::Merge);
                    let asked = press(&mut app, "M");
                    let said = (app.confirm.is_none() && asked.is_empty()).then(|| app.live_toast().unwrap().text.clone());
                    assert_eq!(refusal, said, "{merge_verdict:?}, auto-merge {auto_merge}, mine {mine}, {state:?}");
                }
            }
        }
    }

    #[test]
    fn a_second_big_m_while_the_read_runs_reads_nothing_more() {
        let mut app = as_author();
        press(&mut app, "M");
        assert_eq!(press(&mut app, "M"), vec![]);
    }

    #[test]
    fn big_m_reads_again_once_the_last_read_answered_or_failed() {
        let mut app = as_author();
        press(&mut app, "M");
        app.apply(Incoming::Failed { what: Failure::ReadToMerge { key: mr_key() }, message: "timed out".into() });
        assert_eq!(app.live_toast().unwrap().text, "not merged: timed out");
        assert_eq!(press(&mut app, "M"), vec![Action::ReadToMerge(mr_key())]);
        app.apply(Incoming::MrToMerge { key: mr_key(), mr: Box::new(mr()) });
        assert_eq!(press(&mut app, "M"), vec![Action::ReadToMerge(mr_key())]);
    }

    fn read_on_the_queue(change: fn(Mr) -> Mr) -> App {
        let mut app = with_queue();
        app.apply(Incoming::MrToMerge { key: mr_key(), mr: Box::new(change(mr())) });
        app
    }

    #[test]
    fn the_mr_read_on_the_queue_gets_the_question_its_review_asks() {
        let mut app = read_on_the_queue(approved_and_mine);
        assert!(render(&mut app, 150, 20).contains("merge !42 into main (squash, delete the branch)? y merges"));
        let plan = crate::forge::MergePlan { method: crate::forge::MergeMethod::Squash, remove_branch: true };
        assert_eq!(press(&mut app, "y"), vec![Action::Merge { key: mr_key(), head: "bbbb".into(), plan }]);
    }

    #[test]
    fn the_mr_read_on_the_queue_says_why_it_will_not_merge_and_reads_nothing_more() {
        let mut app = read_on_the_queue(|mr| Mr { merge_verdict: crate::forge::MergeVerdict::Unknown, ..approved_and_mine(mr) });
        assert_eq!(app.take_actions(), vec![]);
        assert!(app.confirm.is_none());
        assert!(app.live_toast().unwrap().text.starts_with("cannot merge: the forge did not say"));
    }

    #[test]
    fn the_mr_read_on_the_queue_asks_nothing_once_a_box_opened_meanwhile() {
        let mut app = with_queue();
        press(&mut app, "/");
        app.apply(Incoming::MrToMerge { key: mr_key(), mr: Box::new(approved_and_mine(mr())) });
        assert!(app.confirm.is_none());
    }

    fn auto_merge_refused(app: &mut App) {
        let message = crate::forge::MergeableNow.to_string();
        app.apply(Incoming::Failed { what: Failure::AutoMerge { key: mr_key() }, message });
    }

    #[test]
    fn auto_merge_the_forge_refuses_warns_in_its_words() {
        let mut app = with_mr(running);
        auto_merge_refused(&mut app);
        assert_eq!(app.live_toast().unwrap().text, "auto-merge not changed: it can merge now: press M");
    }

    #[test]
    fn auto_merge_the_forge_refuses_reads_the_mr_again_as_its_verdict_may_be_stale() {
        let mut app = with_mr(running);
        auto_merge_refused(&mut app);
        assert_eq!(app.take_actions(), vec![Action::RefreshMr(mr_key())]);
    }
}

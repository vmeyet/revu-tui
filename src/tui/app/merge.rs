//! `M` in the review: merge my own MR once the forge says it can merge, or hand it the wait while its pipeline runs,
//! after a `y` that names the method.
use super::{Action, App, Confirm, Open};
use crate::forge::{AutoMerge, MergeVerdict, MrKey};

impl App {
    /// `M`: the question when the MR may merge, else why not.
    pub(super) fn merge_here(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let name = format!("{}{}", self.hosts.kind_of(&open.key).sigil(), open.review.mr.number);
        match merge_question(open, name) {
            Ok(question) => {
                self.confirm = Some(question);
                vec![]
            }
            Err(reason) => {
                let read_again = read_again_while_unanswered(open);
                self.warn(format!("cannot merge: {reason}"));
                read_again
            }
        }
    }

    /// The forge took the auto-merge, or dropped it: say so, and read the MR and the queue again so the header agrees.
    pub(super) fn auto_merge_changed(&mut self, key: &MrKey, change: &AutoMerge) -> Vec<Action> {
        let name = format!("{}{}", self.hosts.kind_of(key).sigil(), key.number);
        self.toast(match change {
            AutoMerge::Set { .. } => format!("auto-merge set: {name} merges once the forge allows it"),
            AutoMerge::Cancel => format!("auto-merge of {name} cancelled"),
        });
        self.reread(key)
    }

    /// The forge merged it: say so, and read the MR and the queue again so it leaves Mine.
    pub(super) fn merged(&mut self, key: &MrKey) -> Vec<Action> {
        self.toast(format!("merged {}{}", self.hosts.kind_of(key).sigil(), key.number));
        self.reread(key)
    }

    /// The MR changed on the forge: read it and the queue again so the header and the rows agree.
    pub(super) fn reread(&mut self, key: &MrKey) -> Vec<Action> {
        let mut actions = vec![Action::RefreshMr(key.clone())];
        actions.extend(self.refresh_queue());
        actions
    }
}

/// What `M` asks about the open MR, named `name`: cancel its auto-merge, set one while its pipeline runs, or merge it;
/// else why not.
fn merge_question(open: &Open, name: String) -> Result<Confirm, String> {
    let mr = &open.review.mr;
    let key = open.key.clone();
    if mr.auto_merge && mr.change_refusal().is_none() {
        return Ok(Confirm::CancelAutoMerge { key, name });
    }
    let (head, into, plan) = (mr.refs.head.clone(), mr.target_branch.clone(), mr.merge);
    if mr.waits_on_its_pipeline() {
        return Ok(Confirm::AutoMerge { key, name, head, into, plan });
    }
    match mr.merge_refusal() {
        Some(reason) => Err(reason),
        None => Ok(Confirm::Merge { key, name, head, into, plan }),
    }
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
    use crate::forge::AutoMerge;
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

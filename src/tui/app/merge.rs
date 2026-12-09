//! `M` in the review: merge my own MR once the forge says it can merge, or hand it the wait while its pipeline runs,
//! after a `y` that names the method.
use super::{Action, App, Confirm};
use crate::forge::{AutoMerge, MergeVerdict, MrKey};

impl App {
    /// `M`: the question when the MR may merge, else why not.
    /// My MR whose pipeline still runs may be left to the forge to merge once it passes, and that auto-merge cancelled.
    /// My MR the forge gave no answer on yet is read again at once, alone, so the next `M` decides on a fresh verdict.
    pub(super) fn merge_here(&mut self) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let mr = &open.review.mr;
        let (key, head, into) = (open.key.clone(), mr.refs.head.clone(), mr.target_branch.clone());
        let name = format!("{}{}", self.hosts.kind_of(&key).sigil(), mr.number);
        let confirm = if mr.auto_merge && mr.change_refusal().is_none() {
            Confirm::AutoMerge { key, name, into, change: AutoMerge::Cancel }
        } else if mr.waits_on_its_pipeline() {
            Confirm::AutoMerge { key, name, into, change: AutoMerge::Set { head, plan: mr.merge } }
        } else if let Some(reason) = mr.merge_refusal() {
            let read_again = match mr.merge_verdict {
                MergeVerdict::Checking | MergeVerdict::Unknown if mr.mine => vec![Action::PollMr { key, head }],
                _ => vec![],
            };
            self.warn(format!("cannot merge: {reason}"));
            return read_again;
        } else {
            Confirm::Merge { key, name, head, into, plan: mr.merge }
        };
        self.confirm = Some(confirm);
        vec![]
    }

    /// The forge took the auto-merge, or dropped it: say so, and read the MR and the queue again so the header agrees.
    pub(super) fn auto_merge_changed(&mut self, key: &MrKey, change: &AutoMerge) -> Vec<Action> {
        let name = format!("{}{}", self.hosts.kind_of(key).sigil(), key.number);
        self.toast(match change {
            AutoMerge::Set { .. } => format!("auto-merge set: {name} merges when its pipeline passes"),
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
    fn big_m_on_my_mr_whose_pipeline_runs_offers_auto_merge_and_sets_it_only_on_y() {
        let mut app = with_mr(running);
        assert_eq!(press(&mut app, "M"), vec![]);
        let question = "merge !42 into main when its pipeline passes (squash, delete the branch)? y sets auto-merge";
        assert!(render(&mut app, 150, 20).contains(question));
        press(&mut app, "n");
        assert_eq!(app.live_toast().unwrap().text, "auto-merge not set");
        press(&mut app, "M");
        let actions = press(&mut app, "y");
        let plan = crate::forge::MergePlan { method: crate::forge::MergeMethod::Squash, remove_branch: true };
        assert_eq!(actions, vec![Action::AutoMerge { key: mr_key(), change: AutoMerge::Set { head: "bbbb".into(), plan } }]);
    }

    #[test]
    fn auto_merge_set_says_so_and_reads_the_mr_and_the_queue_again() {
        let mut app = with_mr(running);
        let change = AutoMerge::Set { head: "bbbb".into(), plan: crate::forge::MergePlan::default() };
        app.apply(Incoming::AutoMergeChanged { key: mr_key(), change });
        let follow = app.take_actions();
        assert!(follow.contains(&Action::RefreshMr(mr_key())), "{follow:?}");
        assert!(follow.iter().any(|a| matches!(a, Action::LoadQueue { .. })), "{follow:?}");
        assert_eq!(app.live_toast().unwrap().text, "auto-merge set: !42 merges when its pipeline passes");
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

    #[test]
    fn auto_merge_the_forge_refuses_warns_in_its_words_and_reads_the_mr_again() {
        let mut app = with_mr(running);
        let message = "Pull request is in clean status".to_owned();
        app.apply(Incoming::Failed { what: Failure::AutoMerge { key: mr_key() }, message });
        assert_eq!(app.live_toast().unwrap().text, "auto-merge not changed: Pull request is in clean status");
        assert_eq!(app.take_actions(), vec![Action::RefreshMr(mr_key())], "its verdict may be stale");
    }
}

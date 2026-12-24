//! How the queue lays out its rows inside a section: Jev's urgency order, and the folds of sections, projects and
//! stacks, which are remembered per scope so a repo keeps its own.
use crate::forge::{Host, QueueMr};
use serde::{Deserialize, Serialize};

/// Which stacks are unfolded and which sections and projects folded, for one scope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct QueueView {
    /// Stacks shown MR by MR, by their base MR's key; every other stack is one folded row.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(crate) open_stacks: std::collections::BTreeSet<String>,
    /// Sections shown as their header alone, by name.
    #[serde(default = "folded_at_first")]
    pub(crate) closed_sections: std::collections::BTreeSet<String>,
    /// The projects of a section shown as their header alone, by [`project_fold`].
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(crate) closed_projects: std::collections::BTreeSet<String>,
}

impl Default for QueueView {
    fn default() -> Self {
        Self {
            open_stacks: std::collections::BTreeSet::new(),
            closed_sections: folded_at_first(),
            closed_projects: std::collections::BTreeSet::new(),
        }
    }
}

impl QueueView {
    /// Without the stacks and the projects of `host`, which the reader logged out of.
    pub(crate) fn without_host(self, host: &Host) -> Self {
        let there = format!("{}/", host.as_str());
        let is_elsewhere = |id: &String| !id.rsplit(' ').next().is_some_and(|place| place.starts_with(&there));
        let elsewhere = |ids: std::collections::BTreeSet<String>| ids.into_iter().filter(is_elsewhere).collect();
        Self { open_stacks: elsewhere(self.open_stacks), closed_projects: elsewhere(self.closed_projects), ..self }
    }
}

/// One choice in the queue view, saved over the view the cache holds so a choice made in another revu stays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ViewChange {
    Section { name: String, closed: bool },
    Project { id: String, closed: bool },
    Stack { id: String, open: bool },
}

impl ViewChange {
    /// What the change sets: of two changes to one target, the later one made wins.
    pub(crate) fn target(&self) -> String {
        match self {
            ViewChange::Section { name, .. } => format!("section {name}"),
            ViewChange::Project { id, .. } => format!("project {id}"),
            ViewChange::Stack { id, .. } => format!("stack {id}"),
        }
    }

    pub(crate) fn apply(self, view: QueueView) -> QueueView {
        match self {
            ViewChange::Section { name, closed } => QueueView { closed_sections: with_member(view.closed_sections, name, closed), ..view },
            ViewChange::Project { id, closed } => QueueView { closed_projects: with_member(view.closed_projects, id, closed), ..view },
            ViewChange::Stack { id, open } => QueueView { open_stacks: with_member(view.open_stacks, id, open), ..view },
        }
    }
}

/// How the fold of `mr`'s project is kept: per section, so folding it in one leaves it open in the others, and per
/// host, so two hosts' projects of one path never fold together.
pub(crate) fn project_fold(section: &str, mr: &QueueMr) -> String {
    match mr.host.name() {
        Some(host) => format!("{section} {host}/{}", mr.project),
        None => format!("{section} {}", mr.project),
    }
}

/// `set` holding `item` when `on`, without it otherwise.
pub(crate) fn with_member<T: Ord>(mut set: std::collections::BTreeSet<T>, item: T, on: bool) -> std::collections::BTreeSet<T> {
    if on {
        set.insert(item);
    } else {
        set.remove(&item);
    }
    set
}

/// What the reader rarely needs, until they fold or open a section themselves.
fn folded_at_first() -> std::collections::BTreeSet<String> {
    ["DONE", "DRAFTS", "OTHER"].map(str::to_owned).into()
}

/// `rows` most urgent first, as Jev scores them. The sort is stable, so rows that tie keep the
/// forge's order: newest activity first.
pub(crate) fn by_urgency(mut rows: Vec<&QueueMr>, urgency: impl Fn(&QueueMr) -> f64) -> Vec<&QueueMr> {
    rows.sort_by(|a, b| urgency(b).total_cmp(&urgency(a)));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_support::*;

    fn numbered(number: u64) -> QueueMr {
        QueueMr { number, ..scoped_sections().open[0].clone() }
    }

    fn numbers(rows: &[&QueueMr]) -> Vec<u64> {
        rows.iter().map(|mr| mr.number).collect()
    }

    #[test]
    fn a_change_sets_one_choice_and_leaves_the_others() {
        let view = ViewChange::Section { name: "DONE".into(), closed: false }.apply(QueueView::default());
        let view = ViewChange::Stack { id: "acme/widgets!61".into(), open: true }.apply(view);
        let view = ViewChange::Section { name: "OPEN".into(), closed: true }.apply(view);
        assert_eq!(view.closed_sections, ["DRAFTS", "OPEN", "OTHER"].map(str::to_owned).into());
        assert_eq!(view.open_stacks, ["acme/widgets!61".to_owned()].into());
        let closed_again = ViewChange::Stack { id: "acme/widgets!61".into(), open: false }.apply(view);
        assert!(closed_again.open_stacks.is_empty());
        assert_eq!(
            ViewChange::Stack { id: "acme/widgets!61".into(), open: false }.target(),
            ViewChange::Stack { id: "acme/widgets!61".into(), open: true }.target()
        );
    }

    #[test]
    fn logging_out_of_a_host_leaves_the_folds_of_the_others() {
        let here = numbered(1);
        let there = QueueMr { host: crate::forge::Where::Other("github.com".into()), ..here.clone() };
        let folded = |mrs: &[&QueueMr]| QueueView {
            open_stacks: mrs.iter().map(|mr| TrackId::Stack(mr.key()).to_string()).collect(),
            closed_projects: mrs.iter().map(|mr| project_fold("TO REVIEW", mr)).collect(),
            ..QueueView::default()
        };
        let left = folded(&[&here, &there]).without_host(&"github.com".into());
        assert_eq!(left, folded(&[&here]));
        assert_eq!(left.clone().without_host(&"github.com".into()), left);
    }

    #[test]
    fn urgency_puts_the_most_urgent_first_and_ties_keep_the_forge_order() {
        let (a, b, c) = (numbered(1), numbered(2), numbered(3));
        let urgent = |mr: &QueueMr| if mr.number == 3 { 2.5 } else { 0.5 };
        assert_eq!(numbers(&by_urgency(vec![&a, &b, &c], urgent)), [3, 1, 2]);
    }

    #[test]
    fn with_jev_on_every_section_is_in_urgency_order() {
        let mut app = App::new(Settings { project: Some("acme/widgets".into()), triage: true, ..settings() });
        app.today = today();
        app.apply(queue_answer(Some("acme/widgets"), stacked_sections(), false));
        let last = app.sections.clone().unwrap().open.last().unwrap().clone();
        app.apply(Incoming::Triaged {
            key: last.key(),
            verdict: crate::ai::triage::Verdict { urgency: 2.9, size: crate::ai::triage::Size::Focused, seen: last.updated_at },
        });
        let open = app.in_order(app.sections.as_ref().unwrap().open.iter().collect());
        assert_eq!(open.first().map(|mr| mr.number), Some(last.number), "{:?}", numbers(&open));
    }

    #[test]
    fn a_saved_view_for_this_scope_applies_and_one_for_another_is_dropped() {
        let mut app = scoped_app();
        let unfolded = QueueView { open_stacks: ["acme/widgets!61".to_owned()].into(), ..QueueView::default() };
        app.apply(Incoming::QueueView { scope: None, view: unfolded.clone() });
        assert_eq!(app.queue_view, QueueView::default());
        app.apply(Incoming::QueueView { scope: Some("acme/widgets".into()), view: unfolded.clone() });
        assert_eq!(app.queue_view, unfolded);
    }
}

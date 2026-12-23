//! Plans as tracks.
use super::plan::{Plan, PlanStep};
use super::{Outline, OutlineStep, TrackId, order};
use crate::forge::ProjectPath;

/// The plans of the project the reader's checkout is on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plans {
    pub(crate) project: ProjectPath,
    pub(crate) plans: Vec<Plan>,
}

impl Plans {
    /// Whether a queue of `scope` is about the project of these plans.
    pub(crate) fn is_told_by(&self, scope: Option<&ProjectPath>) -> bool {
        scope.is_some_and(|scope| scope.as_str().eq_ignore_ascii_case(self.project.as_str()))
    }
}

/// One outline per plan I changed lately with work left.
pub(super) fn outlines(plans: &Plans) -> impl Iterator<Item = Outline> {
    let tracked = plans.plans.iter().filter(|plan| plan.changed_by_me_lately && plan.has_work_left());
    tracked.map(|plan| outline(&plans.project, plan))
}

fn outline(project: &ProjectPath, plan: &Plan) -> Outline {
    let listed = |step: &PlanStep| OutlineStep {
        id: step.id.clone(),
        name: step.name.clone(),
        role: step.role,
        needs: step.needs.clone(),
        mrs: vec![],
        notes: Some(step.notes.clone()),
    };
    Outline {
        id: TrackId(format!("{project}:{}", plan.notes.path)),
        name: plan.name.clone(),
        project: project.clone(),
        steps: order::steps_after_needs(plan.steps.iter().map(listed).collect()),
        plan: Some(plan.notes.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Stage, Step, Track, from_queue};
    use super::*;
    use crate::forge::{Hosts, Kind, Sections};

    fn tracks(steps: &str, is_mine: bool) -> Vec<Track> {
        let plan = Plan::parse("docs/plans/export.md", &format!("# Export\n\n## Steps\n\n{steps}")).unwrap().with_my_change(is_mine);
        let plans = Plans { project: "acme/widgets".into(), plans: vec![plan] };
        from_queue(&Sections::default(), &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), Some(&plans))
    }

    #[test]
    fn a_ticked_step_is_merged_and_only_the_main_ones_count() {
        let found = tracks("- [x] **A. Job.**\n- [ ] **B. Rows.**\n\n## Follow-ups\n\n- [ ] Later\n", true);
        assert_eq!(found[0].steps.iter().map(|step| step.stage).collect::<Vec<_>>(), [Stage::Merged, Stage::Waits, Stage::Waits]);
        assert_eq!(found[0].progress(), "1 of 2 merged");
    }

    #[test]
    fn a_step_comes_after_the_ones_it_needs_and_frees_the_ones_left() {
        let steps =
            "- [ ] **A. Page.** Needs B.\n- [x] **B. Job.** Needs C.\n- [ ] **C. Table.**\n- [ ] **D. Mail.** Blocked by the quota.\n";
        let read =
            |step: &Step| (step.id.to_string(), step.stage, step.frees.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "));
        let expected = [("C", Stage::Waits, "A"), ("B", Stage::Merged, "A"), ("A", Stage::Waits, ""), ("D", Stage::Blocked, "")];
        let expected = expected.map(|(id, stage, frees)| (id.to_owned(), stage, frees.to_owned()));
        assert_eq!(tracks(steps, true)[0].steps.iter().map(read).collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_plan_i_did_not_touch_lately_or_with_nothing_left_is_no_track() {
        assert_eq!(tracks("- [ ] **A. Job.**\n", false), []);
        assert_eq!(tracks("- [x] **A. Job.**\n\n## Follow-ups\n\n- [ ] Later\n", true), []);
    }

    #[test]
    fn a_queue_of_every_project_or_another_one_is_not_about_the_plans() {
        let plans = Plans { project: "acme/widgets".into(), plans: vec![] };
        assert!(plans.is_told_by(Some(&"acme/widgets".into())));
        assert!(!plans.is_told_by(None) && !plans.is_told_by(Some(&"acme/gadgets".into())));
    }
}

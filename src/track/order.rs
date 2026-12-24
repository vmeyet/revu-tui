//! Steps put after the ones they need.

use super::{OutlineStep, StepId};
use std::collections::HashMap;

/// Where each step is in a list of steps.
pub(super) struct StepIndexes<'a>(HashMap<&'a StepId, usize>);

impl<'a> StepIndexes<'a> {
    pub(super) fn from_ids(ids: impl Iterator<Item = &'a StepId>) -> Self {
        Self(ids.enumerate().map(|(at, id)| (id, at)).collect())
    }

    /// Those of `needs`, without the ones that name no step.
    pub(super) fn find(&self, needs: &[StepId]) -> impl Iterator<Item = usize> {
        needs.iter().filter_map(|need| self.find_one(need))
    }

    fn find_one(&self, id: &StepId) -> Option<usize> {
        self.0.get(id).copied()
    }
}

/// A need between two steps, by their ids; `Need` is one by their places in a list.
pub(super) struct StepNeed {
    pub(super) step: StepId,
    pub(super) needed: StepId,
}

/// `steps` each after the ones it needs, without the needs that go in a circle or name no step. The needs `stacked` MRs
/// add give way: one that would close a circle is left out, so what the steps say of themselves stays.
pub(super) fn steps_after_needs(steps: Vec<OutlineStep>, stacked: &[StepNeed]) -> Vec<OutlineStep> {
    let indexes = StepIndexes::from_ids(steps.iter().map(|step| &step.id));
    let mut needs: Vec<Vec<usize>> = steps.iter().map(|step| indexes.find(&step.needs).collect()).collect();
    for need in stacked {
        let (Some(step), Some(needed)) = (indexes.find_one(&need.step), indexes.find_one(&need.needed)) else { continue };
        if !needs[step].contains(&needed) && !waits_on(&needs, needed, step) {
            needs[step].push(needed);
        }
    }
    let Order { order, .. } = without_circles(&mut needs);
    let ids: Vec<StepId> = steps.iter().map(|step| step.id.clone()).collect();
    let ordered =
        |step: OutlineStep, needs: Vec<usize>| OutlineStep { needs: needs.into_iter().map(|need| ids[need].clone()).collect(), ..step };
    let mut waiting: Vec<Option<OutlineStep>> = steps.into_iter().zip(needs).map(|(step, needs)| Some(ordered(step, needs))).collect();
    order.into_iter().filter_map(|step| waiting[step].take()).collect()
}

/// The order of a list of steps, by their places in it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Order {
    /// Each step after its needs, else where it stood.
    pub(super) order: Vec<usize>,
    /// The needs left out, since the step needed waits on the one that needs it.
    pub(super) circular: Vec<Need>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Need {
    pub(super) step: usize,
    pub(super) needed: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    Unseen,
    Open,
    Done,
}

/// The order of steps where `needs[step]` lists the places of the ones it needs. The needs that close a circle are taken
/// out of `needs`.
pub(super) fn without_circles(needs: &mut [Vec<usize>]) -> Order {
    let mut visits = vec![Visit::Unseen; needs.len()];
    let mut found = Order::default();
    for step in 0..needs.len() {
        visit(step, needs, &mut visits, &mut found);
    }
    for circle in &found.circular {
        needs[circle.step].retain(|&kept| kept != circle.needed);
    }
    found
}

fn visit(step: usize, needs: &[Vec<usize>], visits: &mut [Visit], found: &mut Order) {
    if visits[step] != Visit::Unseen {
        return;
    }
    visits[step] = Visit::Open;
    for &need in &needs[step] {
        match visits[need] {
            Visit::Open => found.circular.push(Need { step, needed: need }),
            _ => visit(need, needs, visits, found),
        }
    }
    visits[step] = Visit::Done;
    found.order.push(step);
}

/// Whether the step at `at` is `other` or needs it, straight or through another: `other` may not need it too.
fn waits_on(needs: &[Vec<usize>], at: usize, other: usize) -> bool {
    let (mut seen, mut left) = (vec![false; needs.len()], vec![at]);
    while let Some(at) = left.pop() {
        if at == other {
            return true;
        }
        if !std::mem::replace(&mut seen[at], true) {
            left.extend(&needs[at]);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_comes_right_after_its_needs_and_the_others_stay_in_place() {
        assert_eq!(without_circles(&mut [vec![], vec![3], vec![], vec![0]]).order, [0, 3, 1, 2]);
    }

    #[test]
    fn a_circle_loses_the_need_that_closes_it() {
        let mut needs = [vec![1], vec![2], vec![0], vec![3]];
        let found = without_circles(&mut needs);
        assert_eq!(found.order, [2, 1, 0, 3]);
        assert_eq!(found.circular, [Need { step: 2, needed: 0 }, Need { step: 3, needed: 3 }]);
        assert_eq!(needs, [vec![1], vec![2], vec![], vec![]]);
    }
}

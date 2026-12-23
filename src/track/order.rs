//! Steps put after the ones they need.

use super::{OutlineStep, StepId};
use std::collections::HashMap;

/// `steps` each after the ones it needs, without the needs that go in a circle or name no step.
pub(super) fn steps_after_needs(steps: Vec<OutlineStep>) -> Vec<OutlineStep> {
    let places: HashMap<&StepId, usize> = steps.iter().enumerate().map(|(at, step)| (&step.id, at)).collect();
    let mut needs: Vec<Vec<usize>> =
        steps.iter().map(|step| step.needs.iter().filter_map(|need| places.get(need).copied()).collect()).collect();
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

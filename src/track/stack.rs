//! Stacked MRs: one author's MRs that build on each other, each targeting the branch of the one
//! below. The queue shows such a chain as one row that unfolds, base first, and it is a track of its own.
use super::links::Share;
use super::record::History;
use super::{MatchedBy, Member, Outline, OutlineStep, StepId, TrackId, title};
use crate::forge::{Hosts, MrKey, QueueMr};
use std::collections::HashMap;

/// A section's rows once chains are found: lone MRs, and stacks of two or more.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Item<'a> {
    Single(&'a QueueMr),
    Stack(Stack<'a>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stack<'a> {
    /// The base MR's key, stable while the chain lives: what the queue state remembers unfolded.
    pub(crate) id: String,
    /// Base first, each MR after the one it targets.
    pub(crate) mrs: Vec<&'a QueueMr>,
}

/// Branches that outlive an MR: MRs that share one as their target do not build on the MR that merges it, so that MR is
/// in no stack.
const LONG_LIVED: [&str; 12] =
    ["main", "master", "develop", "dev", "next", "integration", "qa", "stage", "staging", "stable", "prod", "production"];

pub(super) fn is_long_lived(mr: &QueueMr) -> bool {
    is_long_lived_branch(&mr.source_branch)
}

fn is_long_lived_branch(name: &str) -> bool {
    LONG_LIVED.contains(&name) || name.strip_prefix("release/").is_some_and(starts_with_version)
}

/// `0.22` and `v2` do, `notes-page` and `video` do not.
fn starts_with_version(text: &str) -> bool {
    text.strip_prefix('v').unwrap_or(text).starts_with(|c: char| c.is_ascii_digit())
}

/// Every stack of `rows` as a track to be: a step per MR, which needs the MR it targets.
pub(super) fn outlines(rows: &[&QueueMr], history: &History<'_>, hosts: &Hosts) -> Vec<Outline> {
    let rows: Vec<&QueueMr> = rows.iter().copied().filter(|mr| !is_long_lived(mr)).collect();
    let parents = history.parents(&rows);
    let parents_by_key: HashMap<MrKey, MrKey> =
        rows.iter().zip(&parents).filter_map(|(mr, below)| Some((mr.key(), rows[(*below)?].key()))).collect();
    let stacks = grouped(&rows, &parents).into_iter().filter_map(|item| if let Item::Stack(stack) = item { Some(stack) } else { None });
    stacks.filter_map(|stack| outline(&stack, &parents_by_key, history, hosts)).collect()
}

fn outline(stack: &Stack<'_>, parents_by_key: &HashMap<MrKey, MrKey>, history: &History<'_>, hosts: &Hosts) -> Option<Outline> {
    let base = stack.mrs.first()?.key();
    let id = |mr: &QueueMr| StepId::of_mr(mr, hosts);
    let parent_at = |at: usize| {
        let key = parents_by_key.get(&stack.mrs[at].key())?;
        stack.mrs[..at].iter().find(|low| low.key() == *key)
    };
    let step = |(at, mr): (usize, &&QueueMr)| {
        let below = parent_at(at);
        let needed = below.map(|low| id(low));
        let member = Member {
            mr: (*mr).clone(),
            state: history.state_of(mr),
            matched_by: MatchedBy::Stack,
            share: Share::Whole,
            builds_on: below.map(|low| low.key()),
            waits_for: needed.iter().cloned().collect(),
        };
        OutlineStep::of_mr(id(mr), member, needed)
    };
    let steps = stack.mrs.iter().enumerate().map(step).collect();
    let name = title::of_stack(&stack.mrs).text;
    Some(Outline {
        name,
        project: base.project.clone(),
        steps,
        id: TrackId::Stack(base),
        plan: None,
        has_needs: true,
        is_plan_by_me: false,
        guesses: vec![],
    })
}

/// `mrs` with every chain folded into one item, at the place its first member held. A chain only
/// joins MRs of one author in one project; a fork (two MRs on one base) stays one stack.
pub(crate) fn group<'a>(mrs: &[&'a QueueMr]) -> Vec<Item<'a>> {
    grouped(mrs, &parents(mrs))
}

fn grouped<'a>(mrs: &[&'a QueueMr], parents: &[Option<usize>]) -> Vec<Item<'a>> {
    let roots: Vec<usize> = (0..mrs.len()).map(|i| root(parents, i)).collect();
    let mut sizes: HashMap<usize, usize> = HashMap::new();
    for root in &roots {
        *sizes.entry(*root).or_default() += 1;
    }
    let mut emitted = vec![false; mrs.len()];
    let mut items = vec![];
    for (i, mr) in mrs.iter().enumerate() {
        let root = roots[i];
        if sizes[&root] < 2 {
            items.push(Item::Single(mr));
        } else if !emitted[root] {
            emitted[root] = true;
            items.push(Item::Stack(stack(mrs, parents, &roots, root)));
        }
    }
    items
}

/// For each MR, the MR whose branch it targets: same author, same project and host.
pub(super) fn parents(mrs: &[&QueueMr]) -> Vec<Option<usize>> {
    let by_source: HashMap<_, usize> =
        mrs.iter().enumerate().map(|(i, mr)| ((&mr.host, &mr.project, &mr.author, &mr.source_branch), i)).collect();
    let parent = |mr: &QueueMr| by_source.get(&(&mr.host, &mr.project, &mr.author, &mr.target_branch)).copied();
    mrs.iter().enumerate().map(|(i, mr)| parent(mr).filter(|&p| p != i)).collect()
}

/// The chain's base: up the parents until none is left. A cycle has no base, so it settles on
/// its lowest index, the same one from every member.
fn root(parents: &[Option<usize>], start: usize) -> usize {
    let mut seen = vec![start];
    let mut at = start;
    while let Some(parent) = parents[at] {
        if seen.contains(&parent) {
            return seen[seen.iter().position(|&s| s == parent).unwrap_or(0)..].iter().copied().min().unwrap_or(start);
        }
        seen.push(parent);
        at = parent;
    }
    at
}

/// The stack under `root`, base first: by how far each MR sits from the base, then oldest first.
fn stack<'a>(mrs: &[&'a QueueMr], parents: &[Option<usize>], roots: &[usize], root: usize) -> Stack<'a> {
    let depth = |i: usize| {
        let mut depth = 0;
        let mut at = i;
        while at != root && depth < mrs.len() {
            let Some(parent) = parents[at] else { break };
            at = parent;
            depth += 1;
        }
        depth
    };
    let mut members: Vec<usize> = (0..mrs.len()).filter(|&i| roots[i] == root).collect();
    members.sort_by_cached_key(|&i| (depth(i), mrs[i].created_at));
    Stack { id: TrackId::Stack(mrs[root].key()).to_string(), mrs: members.into_iter().map(|i| mrs[i]).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::fixture::mr;

    #[test]
    fn a_release_branch_lives_on_only_with_a_version() {
        for name in ["release/0.22", "release/v2", "release/2026-12", "stage", "main"] {
            assert!(is_long_lived_branch(name), "{name}");
        }
        for name in ["release/notes-page", "release/video", "release/", "release/v", "feat/stage"] {
            assert!(!is_long_lived_branch(name), "{name}");
        }
    }

    fn shape(items: &[Item<'_>]) -> Vec<Vec<u64>> {
        items
            .iter()
            .map(|item| match item {
                Item::Single(mr) => vec![mr.number],
                Item::Stack(stack) => stack.mrs.iter().map(|mr| mr.number).collect(),
            })
            .collect()
    }

    #[test]
    fn a_chain_folds_into_one_stack_base_first_where_its_first_member_stood() {
        let (a, b, c) = (mr(1, "nina", "pdf-1", "main"), mr(2, "nina", "pdf-2", "pdf-1"), mr(3, "nina", "pdf-3", "pdf-2"));
        let lone = mr(9, "omar", "fix", "main");
        let items = group(&[&c, &lone, &a, &b]);
        assert_eq!(shape(&items), vec![vec![1, 2, 3], vec![9]], "the stack stands where its newest member stood");
        let Item::Stack(stack) = &items[0] else { panic!() };
        assert_eq!(stack.id, "acme/widgets!1");
    }

    #[test]
    fn a_fork_on_one_base_stays_one_stack() {
        let (a, b, c) = (mr(1, "nina", "base", "main"), mr(2, "nina", "left", "base"), mr(3, "nina", "right", "base"));
        assert_eq!(shape(&group(&[&a, &b, &c])), vec![vec![1, 2, 3]]);
    }

    #[test]
    fn another_authors_mr_on_the_branch_is_not_stacked() {
        let (a, b) = (mr(1, "nina", "pdf-1", "main"), mr(2, "omar", "pdf-2", "pdf-1"));
        assert_eq!(shape(&group(&[&a, &b])), vec![vec![1], vec![2]]);
    }

    #[test]
    fn another_projects_branch_of_the_same_name_is_not_stacked() {
        let a = mr(1, "nina", "pdf-1", "main");
        let b = QueueMr { project: "acme/gadgets".into(), ..mr(2, "nina", "pdf-2", "pdf-1") };
        assert_eq!(shape(&group(&[&a, &b])), vec![vec![1], vec![2]]);
    }

    #[test]
    fn a_cycle_ends_the_walk_and_still_stacks_once() {
        let (a, b) = (mr(1, "nina", "x", "y"), mr(2, "nina", "y", "x"));
        let items = group(&[&a, &b]);
        assert_eq!(items.len(), 1);
        let Item::Stack(stack) = &items[0] else { panic!() };
        assert_eq!(stack.mrs.len(), 2);
    }

    #[test]
    fn lone_mrs_keep_their_order() {
        let (a, b) = (mr(1, "nina", "a", "main"), mr(2, "nina", "b", "main"));
        assert_eq!(shape(&group(&[&b, &a])), vec![vec![2], vec![1]]);
    }

    #[test]
    fn an_mr_targeting_its_own_branch_is_alone() {
        let a = mr(1, "nina", "same", "same");
        assert_eq!(shape(&group(&[&a])), vec![vec![1]]);
    }
}

//! The steps of a track drawn as `git log --graph` draws commits: lanes that fork and join, the needs on top.
use super::{Role, Step, StepId};
use std::collections::HashMap;

/// The parts of a track, in the order its page shows them.
const SECTIONS: [Role; 4] = [Role::Before, Role::Main, Role::Beside, Role::After];

/// Laid out once per change of its track, so a frame only reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Graph {
    /// Section after section, each step after the ones it needs in its section; a need in a later one draws no line.
    pub(crate) rows: Vec<GraphRow>,
    /// The columns of the widest rail.
    pub(crate) width: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GraphRow {
    /// Its place in `Track::steps`.
    pub(crate) step: usize,
    /// Its role, when it opens a section.
    pub(crate) opens: Option<Role>,
    /// `├─● │`, the step itself at the column `node`.
    pub(crate) rail: String,
    pub(crate) node: usize,
    /// The lanes that go on under it: `│   │`.
    pub(crate) under: String,
}

impl Graph {
    pub(super) fn new(steps: &[Step]) -> Self {
        let order: Vec<usize> =
            SECTIONS.iter().flat_map(|role| (0..steps.len()).filter(|&step| steps[step].role == *role).collect::<Vec<_>>()).collect();
        let edges = Edges::new(steps, &order);
        let mut lanes = Lanes::default();
        let rows: Vec<GraphRow> = order
            .iter()
            .enumerate()
            .map(|(row, &step)| {
                let is_first = row == 0 || steps[order[row - 1]].role != steps[step].role;
                GraphRow { step, opens: is_first.then_some(steps[step].role), ..lanes.draw(step, row, &edges) }
            })
            .collect();
        let width = rows.iter().map(|row| row.rail.chars().count().max(row.under.chars().count())).max().unwrap_or_default();
        Self { rows, width }
    }
}

/// Who needs whom, by places in `Track::steps`.
struct Edges {
    needs: Vec<Vec<usize>>,
    /// The last row that needs each step; its lane ends there. 0 when no later row does.
    last_row: Vec<usize>,
}

impl Edges {
    fn new(steps: &[Step], order: &[usize]) -> Self {
        let places: HashMap<&StepId, usize> = steps.iter().enumerate().map(|(at, step)| (&step.id, at)).collect();
        let needs: Vec<Vec<usize>> =
            steps.iter().map(|step| step.needs.iter().filter_map(|need| places.get(need).copied()).collect()).collect();
        let mut last_row = vec![0; steps.len()];
        for (row, &step) in order.iter().enumerate() {
            for &need in &needs[step] {
                last_row[need] = row;
            }
        }
        Self { needs, last_row }
    }
}

/// The lanes open at a row, each with the step it comes from.
#[derive(Default)]
struct Lanes(Vec<Option<usize>>);

impl Lanes {
    /// Draws `step` on `row` and takes its lane: the first one that ends there, else the first free one.
    fn draw(&mut self, step: usize, row: usize, edges: &Edges) -> GraphRow {
        let needed = |from: Option<usize>| from.is_some_and(|from| edges.needs[step].contains(&from));
        let ends = |from: Option<usize>| needed(from) && from.is_some_and(|from| edges.last_row[from] <= row);
        let lane = self.0.iter().position(|&from| ends(from)).or_else(|| self.0.iter().position(Option::is_none)).unwrap_or(self.0.len());
        if lane == self.0.len() {
            self.0.push(None);
        }
        let joined = || (0..self.0.len()).filter(|&at| needed(self.0[at])).chain([lane]);
        let (low, high) = (joined().min().unwrap_or(lane), joined().max().unwrap_or(lane));
        let cell = |at: usize| {
            let from = self.0[at];
            let is_between = low < at && at < high;
            match from {
                _ if at == lane => '●',
                _ if ends(from) && is_between => '┴',
                _ if ends(from) => '╯',
                _ if needed(from) && is_between => '┼',
                _ if needed(from) && at < lane => '├',
                _ if needed(from) => '┤',
                Some(_) => '│',
                None if is_between => '─',
                None => ' ',
            }
        };
        let rail: String = (0..self.0.len()).flat_map(|at| [cell(at), if low <= at && at < high { '─' } else { ' ' }]).collect();
        let is_needed_later = edges.last_row[step] > row;
        let open = |at: usize| if at == lane { is_needed_later.then_some(step) } else { self.0[at].filter(|&from| !ends(Some(from))) };
        let mut open: Vec<Option<usize>> = (0..self.0.len()).map(open).collect();
        open.truncate(open.iter().rposition(Option::is_some).map_or(0, |last| last + 1));
        let under: String = open.iter().map(|from| if from.is_some() { "│ " } else { "  " }).collect();
        self.0 = open;
        GraphRow { step, opens: None, rail: rail.trim_end().to_owned(), node: lane * 2, under: under.trim_end().to_owned() }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::plan_track;
    use super::*;

    /// Each row as `├─● B`, the step's id after its rail.
    fn drawn(steps: &str) -> Vec<String> {
        let track = plan_track(&format!("## Steps\n{steps}"));
        track.graph().rows.iter().map(|row| format!("{} {}", row.rail, track.steps[row.step].id)).collect()
    }

    #[test]
    fn steps_side_by_side_take_a_lane_each_and_meet_again() {
        let steps = "- [ ] **A. a.**\n- [ ] **B. b.** Needs A.\n- [ ] **C. c.** Needs A.\n- [ ] **D. d.** Needs B, C.\n";
        assert_eq!(drawn(steps), ["● A", "├─● B", "● │ C", "●─╯ D"]);
    }

    #[test]
    fn a_step_that_joins_far_lanes_crosses_the_ones_between() {
        let steps = "- [ ] **A. a.**\n- [ ] **B. b.**\n- [ ] **C. c.**\n- [ ] **D. d.** Needs A, C.\n- [ ] **E. e.** Needs A, B.\n\
                     - [ ] **F. f.** Needs D, E.\n";
        assert_eq!(drawn(steps), ["● A", "│ ● B", "│ │ ● C", "├─│─● D", "●─╯ │ E", "●───╯ F"]);
    }

    #[test]
    fn a_need_between_two_others_looks_unlike_a_lane_only_crossed() {
        let with_needs = |needs: &str| {
            let start = "- [ ] **A. a.**\n- [ ] **B. b.**\n- [ ] **C. c.**\n";
            let end = "- [ ] **E. e.** Needs A.\n- [ ] **F. f.** Needs B.\n- [ ] **G. g.** Needs C.\n";
            drawn(&format!("{start}- [ ] **D. d.** Needs {needs}.\n{end}"))[3].clone()
        };
        assert_eq!([with_needs("A, C"), with_needs("A, B, C")], ["├─│─┼─● D", "├─┼─┼─● D"]);
    }

    #[test]
    fn steps_with_no_need_share_one_lane_and_no_line() {
        let track = plan_track("## Steps\n- [ ] **A. a.**\n- [ ] **B. b.**\n");
        assert_eq!(track.graph().rows.iter().map(|row| (row.rail.as_str(), row.under.as_str())).collect::<Vec<_>>(), [("●", ""); 2]);
    }

    #[test]
    fn the_sections_follow_each_other_and_a_lane_goes_from_one_to_the_next() {
        let track = plan_track(
            "## Follow-ups\n- [ ] Clean. Needs B.\n## Steps\n- [ ] **A. a.**\n- [ ] **B. b.**\n## Prerequisites\n- [ ] Bigger disk.\n",
        );
        let graph = track.graph();
        let rows: Vec<_> = graph.rows.iter().map(|row| (track.steps[row.step].id.to_string(), row.opens, row.under.as_str())).collect();
        let expected = [("p1", Some(Role::Before), "│"), ("A", Some(Role::Main), "│"), ("B", None, "│"), ("+1", Some(Role::After), "")];
        assert_eq!(rows, expected.map(|(id, opens, under)| (id.to_owned(), opens, under)));
    }

    #[test]
    fn steps_that_need_each_other_still_draw_once_each() {
        let steps = "- [ ] **A. a.** Needs B.\n- [ ] **B. b.** Needs A.\n";
        assert_eq!(drawn(steps).len(), 2);
    }
}

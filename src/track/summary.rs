//! A track in a few words: how far it went, what is in the way, and who writes it.
use super::{Stage, Step, Track};
use crate::forge::QueueMr;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// The stages a track in one line counts, the furthest first.
const COUNTED: [Stage; 3] = [Stage::InReview, Stage::Draft, Stage::Blocked];

impl Track {
    /// `2 of 6 merged`; `3 steps` for a stack none of which merged yet.
    pub(crate) fn progress(&self) -> String {
        let steps = self.main_steps().count();
        match (&self.plan, self.main_steps_at(Stage::Merged)) {
            (None, 0) => format!("{steps} step{}", if steps == 1 { "" } else { "s" }),
            _ => format!("{} merged", self.merged_of_all()),
        }
    }

    /// `2 of 6`.
    pub(crate) fn merged_of_all(&self) -> String {
        format!("{} of {}", self.main_steps_at(Stage::Merged), self.main_steps().count())
    }

    /// `finished · 6 days left`, once it is.
    pub(crate) fn finished_words(&self) -> Option<String> {
        let days = self.finished_days_left?;
        Some(format!("finished · {days} day{} left", if days == 1 { "" } else { "s" }))
    }

    /// `2 in review · 1 blocked`, else that it is finished; empty when nothing moves.
    pub(crate) fn state_words(&self) -> String {
        let counted = COUNTED.map(|stage| (self.main_steps_at(stage), stage)).into_iter().filter(|(count, _)| *count > 0);
        let counts = || counted.map(|(count, stage)| format!("{count} {}", stage.words())).collect::<Vec<_>>().join(" · ");
        self.finished_words().unwrap_or_else(counts)
    }

    /// An MR of each author, the one who wrote the most first. An MR that does many steps counts once.
    pub(crate) fn mr_by_author(&self) -> Vec<&QueueMr> {
        let mut written: HashMap<&str, usize> = HashMap::new();
        let mut first_mrs = vec![];
        let mut seen = HashSet::new();
        for mr in self.every_mr().filter(|mr| seen.insert(mr.key())) {
            let count = written.entry(&mr.author).or_default();
            *count += 1;
            if *count == 1 {
                first_mrs.push(mr);
            }
        }
        first_mrs.sort_by_key(|mr| Reverse(written[mr.author.as_str()]));
        first_mrs
    }

    fn main_steps_at(&self, stage: Stage) -> usize {
        self.main_steps().filter(|step: &&Step| step.stage == stage).count()
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{mr, today, tracks};
    use super::super::{Memory, MyPart, Plan, Plans, Role, can_start, waits_on_me};
    use super::*;
    use crate::forge::{FoundMr, MrState, Sections};

    const PATH: &str = "docs/plans/export.md";
    const STEPS: &str = "# Export\n\n## Steps\n- [x] **A. Job.**\n- [ ] **B. Rows.**\n- [ ] **C. Bar.** Blocked by the quota.\n- [ ] **D. Link.**\n- [ ] **E. Mail.** Needs D.\n";

    fn on(step: &str, mr: QueueMr) -> QueueMr {
        QueueMr { description: format!("Plan: {PATH}#{step}"), ..mr }
    }

    fn plans(my_part: MyPart) -> Plans {
        Plans { project: "acme/widgets".into(), plans: vec![Plan::parse(PATH, STEPS).unwrap().with_my_part(my_part)] }
    }

    fn shown(plans: &Plans, open: Vec<QueueMr>) -> Vec<Track> {
        tracks(&Sections { open, ..Sections::default() }, Some(plans), &Memory::default())
    }

    const I_CHANGED_IT: MyPart = MyPart { wrote_first: false, changed_lately: true };
    const I_WROTE_IT: MyPart = MyPart { wrote_first: true, changed_lately: false };

    #[test]
    fn a_plan_is_mine_when_i_wrote_it_first_or_wrote_an_mr_of_it() {
        let mine = |my_part, author| shown(&plans(my_part), vec![on("B", mr(1, author, "rows", "main"))])[0].is_mine;
        assert!(mine(I_WROTE_IT, "omar") && mine(MyPart::default(), "nina"));
        assert!(!mine(MyPart::default(), "omar") && !mine(I_CHANGED_IT, "omar"), "one commit to it is not enough");
    }

    #[test]
    fn a_plan_of_somebody_else_shows_only_for_its_mrs() {
        assert_eq!(shown(&plans(I_CHANGED_IT), vec![]).len(), 0);
        assert_eq!(shown(&plans(I_CHANGED_IT), vec![on("B", mr(1, "omar", "rows", "main"))]).len(), 1);
        assert_eq!(shown(&plans(I_WROTE_IT), vec![]).len(), 0, "mine, but nobody touched it lately");
    }

    #[test]
    fn a_plan_whose_only_mr_of_mine_merged_stays_mine() {
        let merged = on("B", mr(1, "nina", "rows", "main"));
        let record = serde_json::json!([{"id": format!("acme/widgets:{PATH}"), "members": [{"mr": merged.key()}]}]);
        let memory = Memory::new(serde_json::from_value(record).unwrap(), vec![FoundMr { mr: merged, state: MrState::Merged }]);
        let found = tracks(&Sections::default(), Some(&plans(MyPart::default())), &memory);
        assert!(found[0].is_mine);
    }

    #[test]
    fn an_mr_of_mine_that_only_names_a_plan_of_somebody_else_does_not_make_it_mine() {
        let mention = QueueMr { description: format!("Follows {PATH}."), ..mr(2, "nina", "notes", "main") };
        let track = shown(&plans(MyPart::default()), vec![on("B", mr(1, "omar", "rows", "main")), mention]).remove(0);
        assert!(track.steps.iter().any(|step| step.role == Role::Beside && step.id.to_string() == "!2"));
        assert_eq!((track.is_mine, can_start(&[track]).len()), (false, 0));
    }

    #[test]
    fn an_mr_of_mine_under_one_that_only_names_a_plan_does_not_make_it_mine() {
        let base = mr(2, "nina", "notes", "main");
        let mention = QueueMr { description: format!("Follows {PATH}."), ..mr(3, "nina", "more-notes", "notes") };
        let track = shown(&plans(MyPart::default()), vec![on("B", mr(1, "omar", "rows", "main")), base, mention]).remove(0);
        assert!(track.steps.iter().any(|step| step.role == Role::Before && step.id.to_string() == "!2"));
        assert_eq!((track.is_mine, can_start(&[track]).len()), (false, 0));
    }

    #[test]
    fn a_stack_is_of_who_wrote_it() {
        let stack = |author: &str| vec![mr(1, author, "a", "main"), mr(2, author, "b", "a")];
        let is_mine = |author| tracks(&Sections { open: stack(author), ..Sections::default() }, None, &Memory::default())[0].is_mine;
        assert!(is_mine("nina") && !is_mine("omar"));
    }

    #[test]
    fn only_my_tracks_have_steps_to_start_and_any_track_waits_on_me() {
        let with = |my_part| {
            let review = on("B", mr(1, "omar", "rows", "main"));
            let found = tracks(&Sections { to_review: vec![review], ..Sections::default() }, Some(&plans(my_part)), &Memory::default());
            (can_start(&found).len(), waits_on_me(&found).len())
        };
        assert_eq!((with(I_WROTE_IT), with(MyPart::default())), ((1, 1), (0, 1)));
    }

    #[test]
    fn a_track_says_what_is_in_the_way_in_one_line() {
        let draft = QueueMr { draft: true, ..on("D", mr(2, "omar", "link", "main")) };
        let track = shown(&plans(MyPart::default()), vec![on("B", mr(1, "omar", "rows", "main")), draft]).remove(0);
        assert_eq!((track.merged_of_all().as_str(), track.state_words().as_str()), ("1 of 5", "1 in review · 1 draft · 1 blocked"));
    }

    #[test]
    fn who_wrote_the_most_mrs_comes_first() {
        let by = |number, author, step| on(step, mr(number, author, &format!("branch-{number}"), "main"));
        let track = shown(&plans(MyPart::default()), vec![by(1, "omar", "B"), by(2, "lea", "D"), by(3, "lea", "E")]).remove(0);
        assert_eq!(track.mr_by_author().iter().map(|mr| mr.author.as_str()).collect::<Vec<_>>(), ["lea", "omar"]);
    }

    #[test]
    fn an_mr_that_does_many_steps_counts_once_for_its_author() {
        let many = QueueMr { description: format!("Plan: {PATH}#B, C, D"), ..mr(1, "omar", "rows", "main") };
        let by_lea = |number| on("E", mr(number, "lea", &format!("branch-{number}"), "main"));
        let track = shown(&plans(MyPart::default()), vec![many, by_lea(2), by_lea(3)]).remove(0);
        assert_eq!(track.every_mr().filter(|mr| mr.author == "omar").count(), 3);
        assert_eq!(track.mr_by_author().iter().map(|mr| mr.author.as_str()).collect::<Vec<_>>(), ["lea", "omar"]);
    }

    #[test]
    fn a_finished_track_says_how_long_it_still_shows() {
        let stack = vec![mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a")];
        let whole = Sections { mine: stack.clone(), ..Sections::default() };
        let seen = super::super::fixture::seen(&whole);
        let merged = stack.into_iter().map(|mr| FoundMr { mr, state: MrState::Merged }).collect();
        let memory = Memory::default().with_sighting(&seen).with_found(merged);
        let gone = Sections::default();
        let finished = memory.new_sighting(&tracks(&gone, None, &memory), &gone, None, today()).unwrap();
        let memory = memory.with_sighting(&finished);
        let words = |days| {
            let shown = memory.without_past(tracks(&gone, None, &memory), None, today() + chrono::Duration::days(days));
            shown.first().and_then(Track::finished_words)
        };
        assert_eq!([0, 1, 6].map(words).map(Option::unwrap), ["finished · 7 days left", "finished · 6 days left", "finished · 1 day left"]);
        assert_eq!(words(7), None);
    }
}

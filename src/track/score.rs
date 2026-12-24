//! The open MRs whose words are close to a step nobody started: what to ask Jev about them, and what its answers make of them.
use super::guess::Guess;
use super::{MatchedBy, Memory, Plans, Role, Stage, Step, StepId, Track, title};
use crate::forge::{Identities, MrKey, QueueMr, Sections};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The most steps asked about for one MR.
pub(crate) const MOST_STEPS: usize = 3;
const DESCRIPTION_CHARS: usize = 2000;
const STEP_CHARS: usize = 400;
/// A word this many steps share says nothing of any of them, and looking each up would cost.
const MOST_STEPS_OF_A_WORD: usize = 20;
const FEWEST_SHARED_WORDS: usize = 2;
const SHORTEST_WORD: usize = 3;
/// Words that are in any title: conventional kinds, and small words. Without a last `s`, and in order, to be searched.
const COMMON_WORDS: [&str; 23] = [
    "add", "all", "and", "build", "chore", "doc", "each", "feat", "fix", "for", "from", "into", "new", "not", "one", "perf", "refactor",
    "test", "the", "use", "when", "wip", "with",
];
/// In hundredths. An MR joins its step from here, when no other step comes near: a wrong one costs trust, a missed one a key press.
const JOINS_FROM: u8 = 90;
const AHEAD_BY: u8 = 15;
/// A clear yes, as for the marks of the queue: below it revu says nothing.
const ASKS_FROM: u8 = 60;

/// One MR and the steps it may do, as Jev reads them; nothing else is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToScore {
    pub(crate) mr: MrKey,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) branch: String,
    pub(crate) steps: Vec<StepText>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StepText {
    pub(crate) title: String,
    pub(crate) text: String,
}

/// An MR with the last answer of Jev on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScoredMr {
    pub(crate) mr: MrKey,
    pub(crate) scored: Scored,
}

/// How sure Jev is that an MR does each step of a `ToScore`, in hundredths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Scored {
    /// A hash of what Jev read: other words are asked about again.
    read: String,
    sure: Vec<u8>,
}

impl ToScore {
    /// `sure`, as the answer to this.
    pub(crate) fn scored(&self, sure: Vec<u8>) -> Scored {
        Scored { read: self.hash(), sure }
    }

    pub(crate) fn is_answered_by(&self, scored: &Scored) -> bool {
        scored.read == self.hash() && scored.sure.len() == self.steps.len() && scored.sure.iter().all(|&sure| sure <= 100)
    }

    /// Each text after its length, so no two different ones read the same.
    fn hash(&self) -> String {
        let steps = self.steps.iter().flat_map(|step| [&step.title, &step.text]);
        let mut hash = sha1_smol::Sha1::new();
        for text in [&self.title, &self.description, &self.branch].into_iter().chain(steps) {
            hash.update(&(text.len() as u64).to_le_bytes());
            hash.update(text.as_bytes());
        }
        hash.digest().to_string()
    }
}

/// The last answer of Jev on an MR.
pub(crate) type ScoreOf<'a> = dyn Fn(&MrKey) -> Option<Scored> + 'a;

/// What the words of the queue are read against.
pub(super) struct Scoring<'a> {
    pub(super) sections: &'a Sections,
    pub(super) me: &'a Identities,
    pub(super) plans: &'a Plans,
    pub(super) memory: &'a Memory,
}

/// `tracks` with what Jev said of the MRs close to their steps, and the MRs it did not answer for.
pub(super) struct ScoredTracks {
    pub(super) tracks: Vec<Track>,
    pub(super) to_score: Vec<ToScore>,
}

/// A step, by the places of its track and of itself there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct StepPlace {
    track: usize,
    step: usize,
}

struct Candidate<'a> {
    mr: &'a QueueMr,
    steps: Vec<StepPlace>,
    to_score: ToScore,
}

impl Scoring<'_> {
    /// An answer on other words than the ones of today is asked for again.
    pub(super) fn apply(&self, mut tracks: Vec<Track>, known: &ScoreOf<'_>) -> ScoredTracks {
        let mut to_score = vec![];
        let mut sure_of: HashMap<StepPlace, Vec<u8>> = HashMap::new();
        for Candidate { mr, steps, to_score: asked } in self.candidates(&tracks) {
            match known(&asked.mr).filter(|scored| asked.is_answered_by(scored)) {
                Some(scored) => {
                    for (place, sure) in steps.iter().zip(&scored.sure) {
                        sure_of.entry(*place).or_default().push(*sure);
                    }
                    if let Some(Best { at, sure, joins }) = Best::of(&scored.sure) {
                        let StepPlace { track, step } = steps[at];
                        let track = &mut tracks[track];
                        take_score(&mut track.guesses, mr, &track.steps[step].id, sure, joins);
                    }
                }
                None => to_score.push(asked),
            }
        }
        for (at, track) in tracks.iter_mut().enumerate() {
            let sure_of_step = |id: &StepId| {
                let step = track.steps.iter().position(|step| step.id == *id)?;
                sure_of.get(&StepPlace { track: at, step })
            };
            for guess in track.guesses.iter_mut().filter(|guess| guess.joined) {
                guess.joined = sure_of_step(&guess.step).is_some_and(|sures| has_no_rival(guess.sure, sures));
            }
        }
        ScoredTracks { tracks, to_score }
    }

    /// The MRs in no step that say in prose they do one, or whose author works on a plan with a step their words are close to.
    fn candidates<'s>(&'s self, tracks: &[Track]) -> Vec<Candidate<'s>> {
        let placed = Placed::new(tracks);
        let mut seen = HashSet::new();
        let is_free =
            |mr: &&QueueMr| mr.host.is_main() && self.plans.is_told_by(Some(&mr.project)) && !placed.in_a_step.contains(&mr.key());
        let free: Vec<&QueueMr> = self.sections.all().filter(is_free).filter(|mr| seen.insert(mr.key())).collect();
        if free.is_empty() {
            return vec![];
        }
        let words = StepWords::new(tracks);
        let authors = authors(tracks);
        let mine = self.plans.changed_by_me_lately();
        let refusals = self.memory.refusals(self.plans);
        let candidate = |mr: &'s QueueMr| {
            let key = mr.key();
            let is_mine = self.me.on_row(mr).is(&mr.author);
            let has_mrs_in = authors.get(mr.author.as_str());
            let is_of_author =
                |track: usize| has_mrs_in.is_some_and(|tracks| tracks.contains(&track)) || (is_mine && mine.contains(&tracks[track].id));
            let works_on = |track: usize| placed.beside.get(&key).map_or_else(|| is_of_author(track), |&named| named == track);
            let names_a_plan = placed.beside.contains_key(&key);
            let is_refused = |id| if names_a_plan { refusals.of_named_plan(id, &key) } else { refusals.of_likely_plan(id, &key) };
            let is_open = |track: usize| works_on(track) && !is_refused(&tracks[track].id);
            let steps = placed.said.get(&key).map_or_else(|| words.close_to(mr, is_open), |said| said.iter().copied().collect());
            (!steps.is_empty()).then(|| {
                let texts = steps.iter().map(|place| step_text(&tracks[place.track].steps[place.step])).collect();
                Candidate { mr, steps, to_score: to_score(mr, texts) }
            })
        };
        free.into_iter().filter_map(candidate).collect()
    }
}

fn to_score(mr: &QueueMr, steps: Vec<StepText>) -> ToScore {
    ToScore {
        mr: mr.key(),
        title: mr.title.clone(),
        description: cut(&mr.description, DESCRIPTION_CHARS),
        branch: mr.source_branch.clone(),
        steps,
    }
}

fn step_text(step: &Step) -> StepText {
    let text = step.notes.as_ref().map_or("", |notes| notes.text.as_str());
    StepText { title: step.name.clone(), text: cut(text, STEP_CHARS) }
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// The step Jev is most sure of.
struct Best {
    at: usize,
    sure: u8,
    joins: bool,
}

impl Best {
    /// `None` when it is not a clear yes.
    fn of(sure: &[u8]) -> Option<Self> {
        let (at, &best) = sure.iter().enumerate().max_by_key(|&(at, sure)| (sure, Reverse(at)))?;
        let next = sure.iter().enumerate().filter(|(other, _)| *other != at).map(|(_, &sure)| sure).max().unwrap_or_default();
        (best >= ASKS_FROM).then(|| Self { at, sure: best, joins: best >= JOINS_FROM && best - next >= AHEAD_BY })
    }
}

/// A guess its description makes takes the score; else the score makes one.
fn take_score(guesses: &mut Vec<Guess>, mr: &QueueMr, step: &StepId, sure: u8, joined: bool) {
    match guesses.iter_mut().find(|guess| guess.mr.key() == mr.key()) {
        Some(guess) => (guess.sure, guess.joined) = (Some(sure), joined),
        None => guesses.push(Guess { mr: mr.clone(), step: step.clone(), said: None, sure: Some(sure), joined }),
    }
}

/// Of two MRs Jev is about as `sure` of for one step, none joins it: at most one does a step. `sure_of_step` holds what it said of
/// every MR there, this one too.
fn has_no_rival(sure: Option<u8>, sure_of_step: &[u8]) -> bool {
    sure.is_some_and(|own| sure_of_step.iter().filter(|other| **other + AHEAD_BY > own).count() == 1)
}

/// Where the MRs of the tracks are.
struct Placed {
    in_a_step: HashSet<MrKey>,
    /// The plan each one names, when it names no step of it, by the place of its track.
    beside: HashMap<MrKey, usize>,
    /// The step each one says in prose it does, `None` when that one has an MR already: Jev has nothing to add there.
    said: HashMap<MrKey, Option<StepPlace>>,
}

impl Placed {
    fn new(tracks: &[Track]) -> Self {
        let mut placed = Self { in_a_step: HashSet::new(), beside: HashMap::new(), said: HashMap::new() };
        for (at, track) in tracks.iter().enumerate() {
            for (step, member) in track.steps.iter().flat_map(|step| step.mrs.iter().map(move |member| (step, member))) {
                if track.plan.is_some() && step.role == Role::Beside && member.matched_by == MatchedBy::Description {
                    placed.beside.insert(member.mr.key(), at);
                } else {
                    placed.in_a_step.insert(member.mr.key());
                }
            }
            for guess in &track.guesses {
                let step = track.steps.iter().position(|step| step.id == guess.step && step.mrs.is_empty());
                placed.said.insert(guess.mr.key(), step.map(|step| StepPlace { track: at, step }));
            }
        }
        placed
    }
}

/// The plans each author has an MR in, by the places of their tracks.
fn authors(tracks: &[Track]) -> HashMap<&str, HashSet<usize>> {
    let plans = tracks.iter().enumerate().filter(|(_, track)| track.plan.is_some());
    plans.fold(HashMap::new(), |mut authors, (at, track)| {
        for mr in track.every_mr() {
            authors.entry(mr.author.as_str()).or_insert_with(HashSet::new).insert(at);
        }
        authors
    })
}

/// The steps nobody started, by the words of their names, so an MR is read against those of its own words only.
struct StepWords<'a> {
    tracks: &'a [Track],
    by_word: HashMap<String, Vec<StepPlace>>,
    /// How many words each name has.
    counts: HashMap<StepPlace, usize>,
}

impl<'a> StepWords<'a> {
    fn new(tracks: &'a [Track]) -> Self {
        let mut words = Self { tracks, by_word: HashMap::new(), counts: HashMap::new() };
        for (at, track) in tracks.iter().enumerate() {
            let is_left = |step: &Step| step.stage != Stage::Merged && step.mrs.is_empty() && step.notes.is_some();
            for (step, left) in track.steps.iter().enumerate().filter(|(_, step)| is_left(step)) {
                let of_name = words_of(&left.name);
                let place = StepPlace { track: at, step };
                words.counts.insert(place, of_name.len());
                for word in of_name {
                    words.by_word.entry(word).or_default().push(place);
                }
            }
        }
        words.by_word.retain(|_, steps| steps.len() <= MOST_STEPS_OF_A_WORD);
        words
    }

    /// The steps with half the words of their name in the title or the branch of `mr`, the closest first. In an order the last change of
    /// a track does not move, as another one is another question to Jev.
    fn close_to(&self, mr: &QueueMr, is_open: impl Fn(usize) -> bool) -> Vec<StepPlace> {
        let own = words_of(&format!("{} {}", title::conventional(&mr.title).text, mr.source_branch));
        let mut shared: BTreeMap<StepPlace, usize> = BTreeMap::new();
        for place in own.iter().filter_map(|word| self.by_word.get(word)).flatten().filter(|place| is_open(place.track)) {
            *shared.entry(*place).or_default() += 1;
        }
        shared.retain(|place, shared| *shared >= FEWEST_SHARED_WORDS && *shared * 2 >= self.counts[place]);
        let mut close: Vec<StepPlace> = shared.keys().copied().collect();
        let closest = |place: &StepPlace| (Reverse(shared[place] * 100 / self.counts[place]), Reverse(shared[place]));
        close.sort_by_key(|place| (closest(place), place.step, &self.tracks[place.track].id));
        close.truncate(MOST_STEPS);
        close
    }
}

/// In lower case and without a last `s`, the common words left out.
fn words_of(text: &str) -> BTreeSet<String> {
    let words = text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase);
    let words = words.map(|word| word.strip_suffix('s').map(str::to_owned).unwrap_or(word));
    words.filter(|word| word.chars().count() >= SHORTEST_WORD && COMMON_WORDS.binary_search(&word.as_str()).is_err()).collect()
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{self, mr, today};
    use super::super::{Choice, Edit, Plan};
    use super::*;
    use crate::forge::Where;

    const PATH: &str = "docs/plans/export-plan.md";
    const STEPS: &str = "- [x] **A. Export job.**\n- [ ] **B. Stream the rows.** One at a time.\n- [ ] **C. Progress bar.** Saved once a second.\n\
                         - [ ] **D. Download link.**\n- [ ] **E. Progress mail.**\n";

    fn plans(steps: &str) -> Plans {
        let plan = Plan::parse(PATH, &format!("# Export\n\n## Steps\n\n{steps}")).unwrap();
        Plans { project: "acme/widgets".into(), plans: vec![plan] }
    }

    fn titled(number: u64, title: &str) -> QueueMr {
        QueueMr { title: title.into(), ..mr(number, "lea", &format!("work-{number}"), "main") }
    }

    /// An MR of lea on step B, so she works on the plan.
    fn on_b() -> QueueMr {
        QueueMr { description: format!("Plan: {PATH}#B"), ..titled(1, "feat: rows") }
    }

    /// The track of the plan over `mrs`, on_b with them, once Jev gave each MR the `sure` of its number.
    fn scored(plans: &Plans, mrs: &[QueueMr], memory: &Memory, sure: &[(u64, &[u8])]) -> ScoredTracks {
        let sections = Sections { open: [vec![on_b()], mrs.to_vec()].concat(), ..Sections::default() };
        let scoring = Scoring { sections: &sections, me: &"nina".into(), plans, memory };
        let tracks = fixture::tracks(&sections, Some(plans), memory);
        let asked = scoring.apply(tracks.clone(), &|_| None).to_score;
        let answer = |mr: &MrKey| {
            let (_, sure) = sure.iter().find(|(number, _)| *number == mr.number)?;
            Some(asked.iter().find(|asked| asked.mr == *mr)?.scored(sure.to_vec()))
        };
        scoring.apply(tracks, &answer)
    }

    /// The titles of the steps Jev is asked about for an MR `title`.
    fn asked(title: &str) -> Vec<String> {
        asked_of(titled(2, title))
    }

    fn asked_of(mr: QueueMr) -> Vec<String> {
        let to_score = scored(&plans(STEPS), &[mr], &Memory::default(), &[]).to_score;
        to_score.into_iter().flat_map(|asked| asked.steps).map(|step| step.title).collect()
    }

    /// `C 95 joined` for the guess on the MR `title`, once Jev is `sure` of each step it was asked about.
    fn guessed(title: &str, sure: &[u8]) -> Option<String> {
        let tracks = scored(&plans(STEPS), &[titled(2, title)], &Memory::default(), &[(2, sure)]).tracks;
        let guess = tracks[0].guesses.first()?;
        Some(format!("{} {}{}", guess.step, guess.sure?, if guess.joined { " joined" } else { "" }))
    }

    #[test]
    fn a_step_is_asked_about_when_half_its_words_are_in_the_title_or_the_branch() {
        assert_eq!(asked("feat(export): show the progress in a bar"), ["Progress bar"]);
        assert_eq!(asked_of(QueueMr { source_branch: "feat/progress-bars".into(), ..titled(2, "wip") }), ["Progress bar"]);
        assert_eq!(asked("feat: a bar"), [""; 0], "one word is by chance");
        assert_eq!(asked("feat: progress bar by mail"), ["Progress bar", "Progress mail"], "the closest two");
    }

    #[test]
    fn a_step_ticked_or_with_an_mr_is_never_asked_about() {
        assert_eq!((asked("feat: export job"), asked("feat: stream the rows")), (vec![], vec![]));
    }

    #[test]
    fn an_mr_of_someone_who_has_nothing_in_the_plan_is_not_asked_about_unless_it_names_the_plan() {
        let bar = QueueMr { author: "omar".into(), ..titled(2, "feat: progress bar") };
        assert_eq!(asked_of(bar.clone()), [""; 0]);
        assert_eq!(asked_of(QueueMr { description: format!("Part of {PATH}."), ..bar }), ["Progress bar"]);
        assert_eq!(asked_of(QueueMr { project: "acme/gadgets".into(), ..titled(2, "feat: progress bar") }), [""; 0]);
        assert_eq!(asked_of(QueueMr { host: Where::Other("github.com".into()), ..titled(2, "feat: progress bar") }), [""; 0]);
    }

    #[test]
    fn my_own_mr_is_asked_about_on_a_plan_i_changed_lately() {
        let mine = QueueMr { author: "nina".into(), ..titled(2, "feat: progress bar") };
        assert_eq!(asked_of(mine.clone()), [""; 0]);
        let mut plans = plans(STEPS);
        plans.plans = plans.plans.into_iter().map(|plan| plan.with_my_change(true)).collect();
        assert_eq!(scored(&plans, &[mine], &Memory::default(), &[]).to_score.len(), 1);
    }

    #[test]
    fn a_refused_mr_is_never_asked_about_again() {
        let bar = titled(2, "feat: progress bar");
        let track = scored(&plans(STEPS), &[], &Memory::default(), &[]).tracks.remove(0);
        let memory = Memory::default().with_edit(&Edit::of_mr(&track, bar.key(), Some(Choice::Refused), today()));
        let after = scored(&plans(STEPS), &[bar], &memory, &[]);
        assert_eq!((after.to_score, after.tracks[0].guesses.len()), (vec![], 0));
    }

    #[test]
    fn a_word_of_many_steps_makes_none_of_them_close() {
        let steps: String = (0..30).map(|at| format!("- [ ] **S{at}. Export report part{at}.**\n")).collect();
        let steps = format!("- [ ] **B. Rows.**\n{steps}");
        assert_eq!(scored(&plans(&steps), &[titled(2, "feat: export report")], &Memory::default(), &[]).to_score, []);
    }

    #[test]
    fn a_very_sure_answer_joins_a_clear_yes_is_a_thing_to_check_and_the_rest_is_nothing() {
        let bar = |sure| guessed("feat: progress bar", &[sure]).unwrap_or_default();
        assert_eq!([bar(100), bar(90), bar(89), bar(60), bar(59)], ["C 100 joined", "C 90 joined", "C 89", "C 60", ""]);
    }

    #[test]
    fn a_common_word_in_the_plural_makes_no_step_close() {
        let steps = format!("{STEPS}- [ ] **G. Export tests.**\n");
        assert_eq!(scored(&plans(&steps), &[titled(2, "feat: export adds tests")], &Memory::default(), &[]).to_score, []);
    }

    #[test]
    fn at_most_three_steps_are_asked_about_for_one_mr() {
        let steps: String = ["A", "B", "C", "D", "E"].map(|id| format!("- [ ] **{id}. Progress bar {id}{id}{id}.**\n")).concat();
        let steps = format!("{steps}- [ ] **R. Rows.**\n");
        let on_r = QueueMr { description: format!("Plan: {PATH}#R"), ..titled(3, "feat: rows") };
        let asked = scored(&plans(&steps), &[titled(2, "feat: progress bar"), on_r], &Memory::default(), &[]).to_score;
        assert_eq!(asked.iter().map(|asked| asked.steps.len()).collect::<Vec<_>>(), [MOST_STEPS]);
    }

    #[test]
    fn two_steps_as_likely_join_none() {
        let both = |sure| guessed("feat: progress bar by mail", sure).unwrap_or_default();
        assert_eq!([both(&[95, 85]), both(&[95, 80]), both(&[20, 95])], ["C 95", "C 95 joined", "E 95 joined"]);
    }

    #[test]
    fn an_mr_that_says_its_step_in_prose_is_asked_about_that_one_and_stays_whatever_jev_says() {
        let says = QueueMr { description: "Does step D.".into(), ..titled(2, "feat: progress bar") };
        let after = |sure: u8| {
            let ScoredTracks { tracks, to_score } = scored(&plans(STEPS), std::slice::from_ref(&says), &Memory::default(), &[(2, &[sure])]);
            assert_eq!(to_score, []);
            let guess = &tracks[0].guesses[0];
            (guess.step.to_string(), guess.said.is_some(), guess.sure, guess.joined)
        };
        assert_eq!(after(95), ("D".into(), true, Some(95), true));
        assert_eq!(after(10), ("D".into(), true, None, false));
    }

    #[test]
    fn a_joined_mr_changes_no_step_and_no_count() {
        let facts = |sure| {
            let track = scored(&plans(STEPS), &[titled(2, "feat: progress bar")], &Memory::default(), &[(2, sure)]).tracks.remove(0);
            (track.guesses.len(), (track.progress(), track.steps))
        };
        assert_eq!((facts(&[95]).0, facts(&[0]).0), (1, 0));
        assert_eq!(facts(&[95]).1, facts(&[0]).1);
    }

    #[test]
    fn an_answer_on_other_words_does_not_count() {
        let bar = scored(&plans(STEPS), &[titled(2, "feat: progress bar")], &Memory::default(), &[]).to_score.remove(0);
        let answer = bar.scored(vec![95; bar.steps.len()]);
        assert!(bar.is_answered_by(&answer));
        for changed in [
            ToScore { title: "feat: the bar".into(), ..bar.clone() },
            ToScore { description: "More".into(), ..bar.clone() },
            ToScore { steps: vec![StepText { text: "Saved twice.".into(), ..bar.steps[0].clone() }], ..bar.clone() },
        ] {
            assert!(!changed.is_answered_by(&answer), "{changed:?}");
        }
    }

    #[test]
    fn long_texts_are_cut_before_they_are_sent() {
        let long = QueueMr { description: "é".repeat(5_000), ..titled(2, "feat: progress bar") };
        let steps = STEPS.replace("Saved once a second.", &"Saved. ".repeat(500));
        let asked = scored(&plans(&steps), &[long], &Memory::default(), &[]).to_score.remove(0);
        assert_eq!((asked.description.chars().count(), asked.steps[0].text.chars().count()), (DESCRIPTION_CHARS, STEP_CHARS));
    }

    #[test]
    fn two_mrs_as_likely_on_one_step_join_none() {
        let joined = |first: u8, second: u8| {
            let mrs = [titled(2, "feat: progress bar"), titled(3, "feat: the progress bar")];
            let track = scored(&plans(STEPS), &mrs, &Memory::default(), &[(2, &[first]), (3, &[second])]).tracks.remove(0);
            track.guesses.iter().filter(|guess| guess.joined).map(|guess| guess.mr.number).collect::<Vec<_>>()
        };
        assert_eq!([joined(95, 95), joined(95, 85), joined(95, 80), joined(70, 99)], [vec![], vec![], vec![2], vec![3]]);
    }

    #[test]
    fn an_mr_as_likely_on_the_step_is_a_rival_even_when_another_step_suits_it_more() {
        let mrs = [titled(2, "feat: progress bar"), titled(3, "feat: progress bar by mail")];
        let joined = |on_c: u8| {
            let track = scored(&plans(STEPS), &mrs, &Memory::default(), &[(2, &[95]), (3, &[on_c, 97])]).tracks.remove(0);
            track.guesses.iter().any(|guess| guess.mr.number == 2 && guess.joined)
        };
        assert_eq!([joined(90), joined(10)], [false, true]);
    }

    #[test]
    fn the_question_stays_the_same_when_another_track_changed_last() {
        let other =
            Plan::parse("docs/plans/other.md", "## Steps\n- [ ] **A. Rows.**\n- [ ] **B. More.**\n- [ ] **C. Progress bar.** Other.\n");
        let mut plans = plans(STEPS);
        plans.plans.extend(other);
        let asked = |days: i64| {
            let updated_at = on_b().updated_at + chrono::Duration::days(days);
            let there = QueueMr { description: "Plan: docs/plans/other.md#A".into(), updated_at, ..titled(3, "feat: rows") };
            scored(&plans, &[titled(2, "feat: progress bar"), there], &Memory::default(), &[]).to_score.remove(0)
        };
        assert_eq!(asked(-1), asked(1));
    }

    #[test]
    fn an_mr_that_says_a_step_with_an_mr_already_is_not_asked_about() {
        let says = QueueMr { description: "Does step B.".into(), ..titled(2, "feat: progress bar") };
        let ScoredTracks { tracks, to_score } = scored(&plans(STEPS), &[says], &Memory::default(), &[]);
        assert_eq!((tracks[0].guesses.len(), to_score), (1, vec![]));
    }

    #[test]
    fn an_mr_that_names_a_plan_is_asked_about_no_other() {
        let other = Plan::parse("docs/plans/other.md", "## Steps\n- [ ] **A. Rows.**\n- [ ] **B. Progress bar.**\n").unwrap();
        let mut plans = plans(STEPS);
        plans.plans.push(other);
        let there = QueueMr { description: "Plan: docs/plans/other.md#A".into(), ..titled(3, "feat: rows") };
        let steps_of = |description: &str| {
            let bar = QueueMr { description: description.into(), ..titled(2, "feat: progress bar") };
            scored(&plans, &[bar, there.clone()], &Memory::default(), &[]).to_score[0].steps.len()
        };
        assert_eq!((steps_of(""), steps_of("Part of docs/plans/other.md.")), (2, 1));
    }

    #[test]
    fn an_mr_of_a_stack_is_not_asked_about() {
        let bar = QueueMr { source_branch: "bar".into(), ..titled(2, "feat: progress bar") };
        let above = QueueMr { target_branch: "bar".into(), ..titled(3, "feat: more") };
        assert_eq!(scored(&plans(STEPS), &[bar, above], &Memory::default(), &[]).to_score, []);
    }

    #[test]
    fn an_answer_past_a_hundred_or_of_another_count_is_no_answer() {
        let bar = scored(&plans(STEPS), &[titled(2, "feat: progress bar")], &Memory::default(), &[]).to_score.remove(0);
        assert_eq!([vec![255], vec![95, 95], vec![100]].map(|sure| bar.is_answered_by(&bar.scored(sure))), [false, false, true]);
    }
}

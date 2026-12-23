//! `+` in the thread pane, or on a diff line with a thread: react to a note with one of the eight reactions
//! both forges share, or on GitLab with any emoji. Typing searches them by name. The count moves at once;
//! a refusal puts it back. The reactions I give most on the host lead the row.
use super::{Action, App, EntryKind, Failure, MrKey};
use crate::forge::{Emoji, Note, ReactionChange, ThreadId};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashSet;

/// The picker open on note `note` of thread `thread`, `selected` the reaction `enter` gives.
/// The choices are `row`, or with a `search` the emoji whose name matches it, among those the forge takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    pub(crate) thread: ThreadId,
    pub(crate) note: usize,
    pub(crate) selected: usize,
    pub(crate) row: Vec<Emoji>,
    pub(crate) search: Option<Search>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Search {
    pub(crate) query: String,
    pub(crate) found: Vec<Emoji>,
}

/// How many choices the status line shows at once.
const PAGE: usize = 8;

/// How many of my most used reactions lead the row: under half of it, so most of the eight keep their place.
const LEADING: usize = 3;

/// The picker's row: my `LEADING` most used reactions, then the eight in their fixed order without those.
fn row(most_used: &[Emoji]) -> Vec<Emoji> {
    let leading = &most_used[..most_used.len().min(LEADING)];
    let rest = Emoji::ALL.into_iter().filter(|e| !leading.contains(e));
    leading.iter().copied().chain(rest).take(PAGE).collect()
}

impl Pick {
    fn choices(&self) -> &[Emoji] {
        self.search.as_ref().map_or(&self.row, |s| &s.found)
    }

    fn moved_to(&self, selected: usize) -> Self {
        Self { selected, ..self.clone() }
    }

    fn with_search(&self, search: Option<Search>) -> Self {
        Self { selected: 0, search, ..self.clone() }
    }
}

impl Search {
    /// An emoji named exactly `query` comes first, and equally good matches keep the order of `candidates`.
    /// One listed or matched twice comes once.
    fn ranked(query: String, candidates: impl Iterator<Item = Emoji>) -> Self {
        let names = candidates.flat_map(|e| e.search_names().map(move |name| (name, (name, e))));
        let mut ranked = vtui::fuzzy::rank(&query, names);
        ranked.sort_by_key(|(_, (name, _))| !name.eq_ignore_ascii_case(&query));
        let mut seen = HashSet::new();
        let found = ranked.into_iter().map(|(_, (_, e))| e).filter(|e| seen.insert(*e)).collect();
        Self { query, found }
    }
}

impl App {
    /// `+`: the picker on the focused note, or why there is none.
    pub(super) fn open_react(&mut self) {
        let Some(stop) = self.stop_here() else {
            self.toast("open a thread first");
            return;
        };
        let EntryKind::Note(note) = stop.kind else {
            self.toast("a draft is not published yet: nothing to react to");
            return;
        };
        let Some(thread) = stop.thread else { return };
        self.react = Some(self.pick_on(thread, note));
    }

    /// `+` on a diff line with a thread: the picker on its first note, as the pane would open it,
    /// with the diff keeping the focus so zen stays on it.
    pub(super) fn open_react_here(&mut self) -> bool {
        let Some(open) = &self.open else { return false };
        let place = open.row().filter(|row| open.is_marked(row)).and_then(|row| open.review.place_of(row));
        let Some(thread) = place.and_then(|place| open.review.conversations(&place).into_iter().find_map(|c| c.thread)) else {
            return false;
        };
        self.react = Some(self.pick_on(thread, 0));
        true
    }

    fn pick_on(&self, thread: ThreadId, note: usize) -> Pick {
        Pick { thread, note, selected: 0, row: row(&self.most_used()), search: None }
    }

    pub(super) fn host_of<'a>(&'a self, key: &'a MrKey) -> &'a str {
        key.host.name().unwrap_or(&self.host)
    }

    /// The reactions I gave on the open MR's host that its forge takes, the most used first.
    fn most_used(&self) -> Vec<Emoji> {
        let Some(open) = &self.open else { return vec![] };
        let any = self.any_emoji();
        self.reactions.most_used(self.host_of(&open.key)).into_iter().filter(|e| any || Emoji::ALL.contains(e)).collect()
    }

    /// Whether the open MR's forge takes any emoji, not only the eight.
    fn any_emoji(&self) -> bool {
        self.open.as_ref().is_some_and(|o| self.hosts.kind_of(&o.key).any_emoji())
    }

    /// The emoji the open MR's forge takes that match `query`, my most used first among equal matches.
    fn search_emoji(&self, query: String) -> Search {
        let others = self.any_emoji().then(Emoji::others).into_iter().flatten();
        Search::ranked(query, self.most_used().into_iter().chain(Emoji::ALL).chain(others))
    }

    pub(super) fn handle_react_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(pick) = self.react.take() else { return vec![] };
        if key.code == KeyCode::Enter {
            let chosen = pick.choices().get(pick.selected).copied();
            return chosen.map(|emoji| self.toggle_reaction(&pick, emoji)).unwrap_or_default();
        }
        self.react = self.pick_after(&pick, key);
        vec![]
    }

    /// The picker once `key` moved in it, searched or closed it; any other key leaves it as it is.
    fn pick_after(&self, pick: &Pick, key: KeyEvent) -> Option<Pick> {
        let last = pick.choices().len().saturating_sub(1);
        let is_typing = !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let typed = pick.search.as_ref().map_or("", |s| &s.query);
        let searching = |query: String| pick.with_search(Some(self.search_emoji(query)));
        Some(match (key.code, &pick.search) {
            (KeyCode::Esc, _) => return None,
            (KeyCode::Right, _) => pick.moved_to((pick.selected + 1).min(last)),
            (KeyCode::Left, _) => pick.moved_to(pick.selected.saturating_sub(1)),
            (KeyCode::Backspace, Some(_)) => match typed.char_indices().next_back() {
                Some((end, _)) => searching(typed[..end].to_owned()),
                None => pick.with_search(None),
            },
            (KeyCode::Char('/'), None) if is_typing => searching(String::new()),
            (KeyCode::Char(c), _) if is_typing => searching(format!("{typed}{c}")),
            _ => pick.clone(),
        })
    }

    /// Mine on or off, shown at once, then asked of the forge; one given is counted.
    fn toggle_reaction(&mut self, pick: &Pick, emoji: Emoji) -> Vec<Action> {
        let Some(open) = &self.open else { return vec![] };
        let Some(note) = open.review.thread(&pick.thread).and_then(|t| t.notes.get(pick.note)).cloned() else { return vec![] };
        let change = if note.reactions.iter().any(|r| r.emoji == emoji && r.mine) { ReactionChange::Remove } else { ReactionChange::Add };
        let host = self.host_of(&open.key).to_owned();
        let react =
            Action::React { key: open.key.clone(), thread: pick.thread.clone(), index: pick.note, note: Box::new(note), emoji, change };
        self.update_open(|open| open.relaid(|review| review.with_reaction(&pick.thread, pick.note, emoji, change)));
        if change == ReactionChange::Remove {
            return vec![react];
        }
        vec![react, self.count_reaction(host, emoji)]
    }

    fn count_reaction(&mut self, host: String, emoji: Emoji) -> Action {
        self.reactions = self.reactions.with(&host, emoji);
        Action::CountReaction { host, emoji }
    }

    /// The forge refused: the count goes back to what it was.
    pub(super) fn react_failed(&mut self, thread: &ThreadId, index: usize, emoji: Emoji, change: ReactionChange, message: &str) {
        self.update_open(|open| open.relaid(|review| review.with_reaction(thread, index, emoji, change.undone())));
        self.warn(format!("no reaction: {message}"));
    }

    /// The picker as the status line shows it: the search typed so far, then the page of choices
    /// around the selected one, my reactions standing out, the selected one framed.
    pub(crate) fn react_prompt(&self) -> Option<Prompt> {
        let pick = self.react.as_ref()?;
        let note: Option<&Note> = self.open.as_ref()?.review.thread(&pick.thread).and_then(|t| t.notes.get(pick.note));
        let mine = |emoji: Emoji| note.is_some_and(|n| n.reactions.iter().any(|r| r.emoji == emoji && r.mine));
        let first = pick.selected - pick.selected % PAGE;
        let label = |emoji: Emoji| {
            if self.ascii {
                return emoji.text().to_owned();
            }
            match &pick.search {
                None => emoji.glyph().to_owned(),
                Some(_) => format!("{} {}", emoji.glyph(), emoji.gitlab()),
            }
        };
        let choices = pick.choices().iter().enumerate().skip(first).take(PAGE);
        Some(Prompt {
            search: pick.search.as_ref().map(|s| s.query.clone()),
            choices: choices.map(|(i, &emoji)| (label(emoji), mine(emoji), i == pick.selected)).collect(),
        })
    }
}

/// What the status line shows while the picker is open.
pub(crate) struct Prompt {
    /// The name typed so far, once a search started.
    pub(crate) search: Option<String>,
    /// Each choice's label, whether it is mine, and whether it is selected.
    pub(crate) choices: Vec<(String, bool, bool)>,
}

/// The reaction the failure was about, for `Failure::React`.
pub(crate) fn failure(thread: ThreadId, index: usize, emoji: Emoji, change: ReactionChange) -> Failure {
    Failure::React { thread, index, emoji, change }
}

#[cfg(test)]
mod tests {
    use super::row;
    use crate::reactions::History;
    use crate::tui::app::test_support::*;

    /// A thread open in the pane whose one note already has `👍 2`, one of them mine.
    fn with_reactions() -> App {
        let mut app = with_suggestion("Nice", json!([]));
        let mut all = discussions();
        let mut note: serde_json::Value = serde_json::from_str(include_str!("../../forge/gitlab/fixtures/diff_note.json")).unwrap();
        note["id"] = json!("5ugg");
        note["notes"][0]["body"] = json!("Nice");
        note["notes"][0]["position"]["new_line"] = json!(13);
        let mut thread = fixture::discussion(&note.to_string());
        thread.notes[0].node = Some("gid://gitlab/DiffNote/1".into());
        thread.notes[0].reactions = vec![crate::forge::Reaction { emoji: Emoji::ThumbsUp, count: 2, mine: true }];
        all.push(thread);
        app.apply(Incoming::Discussions { key: mr_key(), discussions: all });
        app
    }

    fn reactions_of(app: &App) -> Vec<crate::forge::Reaction> {
        app.open.as_ref().unwrap().review.thread(&"5ugg".into()).unwrap().notes[0].reactions.clone()
    }

    fn on_github() -> App {
        let mut app = with_reactions();
        app.hosts = crate::forge::Hosts::one("gitlab.com", Kind::GitHub);
        app
    }

    /// Opens the picker, types `query` and gives the first match.
    fn give(app: &mut App, query: &str) -> Vec<Action> {
        type_text(app, &format!("+{query}"))
    }

    /// What the open picker's search holds, `None` on the row.
    fn query(app: &App) -> Option<&str> {
        app.react.as_ref().unwrap().search.as_ref().map(|s| s.query.as_str())
    }

    /// The first match for `query` typed in the picker.
    fn first_match(app: &mut App, query: &str) -> Option<Emoji> {
        press(app, &format!("+{query}"));
        app.react.take().unwrap().choices().first().copied()
    }

    fn hundred() -> Emoji {
        Emoji::from_gitlab("100").unwrap()
    }

    /// The history after giving each of `given` once on gitlab.com, in that order.
    fn given(given: &[Emoji]) -> History {
        given.iter().fold(History::default(), |history, &emoji| history.with("gitlab.com", emoji))
    }

    fn row_on_plus(app: &mut App) -> Vec<Emoji> {
        press(app, "+");
        app.react.take().unwrap().row
    }

    /// The diff's cursor moved onto the line whose thread has the note, the pane closed.
    fn move_to_the_line(app: &mut App) {
        app.close_pane();
        let mut open = app.open.clone().unwrap();
        let place = Place::Line { file: 0, new: Some(13), old: None };
        open.selected = open.rows.iter().position(|r| open.review.place_of(r).as_ref() == Some(&place)).unwrap();
        app.open = Some(open);
    }

    fn on_the_line() -> App {
        let mut app = with_reactions();
        move_to_the_line(&mut app);
        app
    }

    fn in_zen() -> App {
        let mut app = on_the_line();
        app.layout.zen = true;
        app
    }

    #[test]
    fn with_no_history_the_row_is_the_eight_in_their_order() {
        assert_eq!(row(&[]), Emoji::ALL);
        assert_eq!(row_on_plus(&mut with_reactions()), Emoji::ALL);
    }

    #[test]
    fn the_most_used_lead_and_the_eight_follow_without_them() {
        use Emoji::{Confused, Eyes, Heart, Hooray, Laugh, Rocket, ThumbsDown, ThumbsUp};
        assert_eq!(row(&[Eyes]), [Eyes, ThumbsUp, ThumbsDown, Laugh, Confused, Heart, Hooray, Rocket]);
        assert_eq!(row(&[Eyes, Rocket, Heart, Laugh]), [Eyes, Rocket, Heart, ThumbsUp, ThumbsDown, Laugh, Confused, Hooray], "three lead");
    }

    #[test]
    fn on_gitlab_an_emoji_found_by_name_can_lead_and_the_last_of_the_eight_make_room() {
        use Emoji::{Confused, Eyes, Heart, Hooray, Laugh, ThumbsDown, ThumbsUp};
        let mut app = with_reactions();
        app.reactions = given(&[hundred(), Eyes, hundred()]);
        assert_eq!(row_on_plus(&mut app), [hundred(), Eyes, ThumbsUp, ThumbsDown, Laugh, Confused, Heart, Hooray]);
    }

    #[test]
    fn on_github_only_the_eight_lead() {
        let mut app = on_github();
        app.reactions = given(&[hundred(), hundred(), Emoji::Eyes]);
        let row = row_on_plus(&mut app);
        assert_eq!(row[0], Emoji::Eyes);
        assert!(row.iter().all(|e| Emoji::ALL.contains(e)), "{row:?}");
    }

    #[test]
    fn equal_counts_go_to_the_latest_given() {
        let mut app = with_reactions();
        app.reactions = given(&[Emoji::Heart, Emoji::Rocket, Emoji::Eyes, Emoji::Laugh]);
        assert_eq!(row_on_plus(&mut app)[..3], [Emoji::Laugh, Emoji::Eyes, Emoji::Rocket]);
    }

    #[test]
    fn counts_are_kept_per_host() {
        let mut app = with_reactions();
        app.reactions = History::default().with("github.com", Emoji::Eyes);
        assert_eq!(row_on_plus(&mut app), Emoji::ALL, "github.com's counts stay on github.com");
    }

    #[test]
    fn a_reaction_is_counted_when_given_not_when_taken_off() {
        let mut app = with_reactions();
        let given = give(&mut app, "laugh");
        assert!(
            matches!(given.as_slice(), [Action::React { change: ReactionChange::Add, .. }, Action::CountReaction { host, emoji: Emoji::Laugh }] if host == "gitlab.com")
        );
        assert_eq!(app.reactions.most_used("gitlab.com"), [Emoji::Laugh]);
        let taken = give(&mut app, "laugh");
        assert!(matches!(taken.as_slice(), [Action::React { emoji: Emoji::Laugh, change: ReactionChange::Remove, .. }]), "{taken:?}");
        assert_eq!(app.reactions, History::default().with("gitlab.com", Emoji::Laugh));
    }

    #[test]
    fn the_pane_and_the_diff_line_open_the_same_row() {
        let mut app = with_reactions();
        app.reactions = given(&[Emoji::Rocket]);
        let in_pane = row_on_plus(&mut app);
        move_to_the_line(&mut app);
        assert_eq!(row_on_plus(&mut app), in_pane);
        assert_eq!(in_pane[0], Emoji::Rocket);
    }

    #[test]
    fn a_search_puts_my_most_used_first_among_equal_matches() {
        let mut app = with_reactions();
        app.reactions = given(&[hundred()]);
        press(&mut app, "+/");
        assert_eq!(app.react.as_ref().unwrap().choices()[..2], [hundred(), Emoji::ThumbsUp], "an empty search matches all alike");
    }

    #[test]
    fn a_better_match_comes_before_my_most_used() {
        let mut app = with_reactions();
        app.reactions = given(&[hundred()]);
        assert_eq!(first_match(&mut app, "rocket"), Some(Emoji::Rocket));
        app.reactions = given(&[Emoji::ThumbsDown]);
        assert_eq!(first_match(&mut app, "thumbsup"), Some(Emoji::ThumbsUp));
    }

    #[test]
    fn the_picker_row_with_history() {
        let mut app = with_reactions();
        app.reactions = given(&[hundred(), Emoji::Eyes, hundred(), Emoji::Rocket]);
        press(&mut app, "+");
        let screen = render(&mut app, 150, 24);
        insta::assert_snapshot!("react_row_with_history", screen.lines().last().unwrap());
    }

    #[test]
    fn plus_opens_the_picker_and_enter_toggles_my_reaction_at_once() {
        let mut app = with_reactions();
        let screen = render(&mut app, 150, 24);
        assert!(screen.contains("👍") && screen.contains(" 2"), "the count shows under the note:\n{screen}");
        assert_eq!(press(&mut app, "+"), vec![]);
        assert!(render(&mut app, 150, 24).contains("react"), "the picker takes the status line");
        let actions = type_text(&mut app, "rocket");
        let [Action::React { emoji, change, note, .. }, _] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!((*emoji, *change, note.node.as_deref()), (Emoji::Rocket, ReactionChange::Add, Some("gid://gitlab/DiffNote/1")));
        assert!(reactions_of(&app).contains(&crate::forge::Reaction { emoji: Emoji::Rocket, count: 1, mine: true }));
        assert!(app.react.is_none(), "one pick closes the picker");
        let actions = give(&mut app, "thumbsup");
        let [Action::React { emoji, change, .. }] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!((*emoji, *change), (Emoji::ThumbsUp, ReactionChange::Remove), "a pick of my own reaction takes it off");
        assert_eq!(reactions_of(&app)[0], crate::forge::Reaction { emoji: Emoji::ThumbsUp, count: 1, mine: false });
    }

    #[test]
    fn plus_on_a_diff_line_with_a_thread_reacts_there_and_elsewhere_does_nothing() {
        let mut app = in_zen();
        assert_eq!(press(&mut app, "+"), vec![]);
        assert_eq!(app.react.as_ref().map(|p| (p.thread.as_str(), p.note)), Some(("5ugg", 0)), "the line's first note");
        assert_eq!(app.focus, Focus::Review, "the diff keeps the focus");
        assert!(render(&mut app, 150, 24).contains("react"), "zen shows the picker");
        let actions = type_text(&mut app, "rocket");
        assert!(matches!(actions.as_slice(), [Action::React { emoji: Emoji::Rocket, change: ReactionChange::Add, .. }, _]), "{actions:?}");
        let mut open = app.open.clone().unwrap();
        open.selected = open.rows.iter().position(|r| matches!(r, Row::Line { .. }) && !open.is_marked(r)).unwrap();
        app.open = Some(open);
        assert_eq!(press(&mut app, "+"), vec![]);
        assert!(app.react.is_none(), "a line without a thread");
    }

    #[test]
    fn typing_searches_at_once_and_enter_gives_the_match() {
        let mut app = with_reactions();
        press(&mut app, "+100");
        let screen = render(&mut app, 150, 24);
        assert!(screen.contains("/100▏") && screen.contains("💯"), "{screen}");
        let actions = app.handle_key(code(KeyCode::Enter));
        let [Action::React { emoji, change, .. }, _] = actions.as_slice() else { panic!("{actions:?}") };
        assert_eq!((emoji.gitlab(), *change), ("100", ReactionChange::Add));
        assert!(reactions_of(&app).iter().any(|r| r.emoji.glyph() == "💯" && r.mine), "the count moves at once");
    }

    #[test]
    fn letters_digits_and_signs_all_start_the_search_on_both_forges() {
        for mut app in [with_reactions(), on_github()] {
            for c in ['h', 'l', '1', '8', '+', '-', 'T'] {
                press(&mut app, &format!("+{c}"));
                assert_eq!(query(&app), Some(c.to_string().as_str()));
                app.react = None;
            }
        }
    }

    #[test]
    fn plus_one_and_minus_one_find_the_thumbs_on_both_forges() {
        for mut app in [with_reactions(), on_github()] {
            assert_eq!(first_match(&mut app, "+1"), Some(Emoji::ThumbsUp));
            assert_eq!(first_match(&mut app, "-1"), Some(Emoji::ThumbsDown));
        }
    }

    #[test]
    fn each_name_of_the_eight_finds_it_first_on_both_forges() {
        for mut app in [with_reactions(), on_github()] {
            for emoji in Emoji::ALL {
                for name in emoji.search_names() {
                    assert_eq!(first_match(&mut app, name), Some(emoji), "{name}");
                }
            }
        }
    }

    #[test]
    fn an_exact_name_comes_before_a_longer_one() {
        let mut app = with_reactions();
        for name in ["fire", "ok", "Fire"] {
            assert_eq!(first_match(&mut app, name), Emoji::from_gitlab(&name.to_lowercase()), "{name}");
        }
    }

    #[test]
    fn an_emoji_is_found_by_any_of_its_short_codes() {
        let mut app = with_reactions();
        for name in ["poop", "punch"] {
            assert_eq!(first_match(&mut app, name), Emoji::from_gitlab(name), "{name}");
        }
    }

    #[test]
    fn slash_opens_an_empty_search_then_is_typed_like_any_character() {
        for mut app in [with_reactions(), on_github()] {
            press(&mut app, "+/");
            assert_eq!(query(&app), Some(""));
            press(&mut app, "r/");
            assert_eq!(query(&app), Some("r/"));
        }
    }

    #[test]
    fn backspace_empties_the_search_then_goes_back_to_the_row() {
        let mut app = with_reactions();
        press(&mut app, "+r");
        app.handle_key(code(KeyCode::Backspace));
        assert_eq!(query(&app), Some(""));
        app.handle_key(code(KeyCode::Backspace));
        assert_eq!(query(&app), None);
    }

    #[test]
    fn ctrl_and_alt_keys_do_not_type() {
        let mut app = with_reactions();
        press(&mut app, "+");
        press_keys(&mut app, &[ctrl('k'), alt(KeyCode::Char('r')), alt(KeyCode::Char('/'))]);
        assert_eq!(query(&app), None);
        press(&mut app, "ro");
        press_keys(&mut app, &[ctrl('k'), alt(KeyCode::Char('r'))]);
        assert_eq!(query(&app), Some("ro"));
    }

    #[test]
    fn on_github_a_search_finds_only_among_the_eight() {
        let mut app = on_github();
        press(&mut app, "+/");
        assert_eq!(app.react.take().unwrap().choices(), Emoji::ALL);
        assert_eq!(first_match(&mut app, "hooray"), Some(Emoji::Hooray));
        assert_eq!(first_match(&mut app, "100"), None);
    }

    #[test]
    fn enter_with_no_match_gives_nothing() {
        assert_eq!(give(&mut on_github(), "100"), vec![]);
    }

    #[test]
    fn a_match_comes_once_however_many_of_its_names_match() {
        let mut app = with_reactions();
        app.reactions = given(&[Emoji::Rocket]);
        press(&mut app, "+rocket");
        let choices = app.react.as_ref().unwrap().choices().to_vec();
        assert_eq!(choices.iter().filter(|e| **e == Emoji::Rocket).count(), 1);
    }

    #[test]
    fn the_arrows_move_and_esc_closes_without_a_change() {
        let mut app = with_reactions();
        press(&mut app, "+");
        press_keys(&mut app, &[code(KeyCode::Right), code(KeyCode::Right), code(KeyCode::Right), code(KeyCode::Left)]);
        assert_eq!(app.react.as_ref().unwrap().selected, 2);
        assert_eq!(app.handle_key(code(KeyCode::Esc)), vec![]);
        assert!(app.react.is_none());
        assert_eq!(reactions_of(&app), vec![crate::forge::Reaction { emoji: Emoji::ThumbsUp, count: 2, mine: true }]);
    }

    #[test]
    fn a_refused_reaction_puts_the_count_back() {
        let mut app = with_reactions();
        give(&mut app, "tada");
        assert_eq!(reactions_of(&app).len(), 2);
        app.apply(Incoming::Failed {
            what: react_failure("5ugg".into(), 0, Emoji::Hooray, ReactionChange::Add),
            message: "GitLab refused the reaction".into(),
        });
        assert_eq!(reactions_of(&app), vec![crate::forge::Reaction { emoji: Emoji::ThumbsUp, count: 2, mine: true }]);
        assert!(app.live_toast().unwrap().text.starts_with("no reaction:"));
    }

    /// The status rows the picker takes, from its label to the bottom of the screen.
    fn picker_rows(app: &mut App, width: u16, height: u16) -> String {
        let screen = render(app, width, height);
        let rows: Vec<&str> = screen.lines().skip_while(|row| !row.starts_with(" react")).collect();
        assert!(!rows.is_empty(), "the picker shows:\n{screen}");
        rows.join("\n")
    }

    fn shows_every_choice(rows: &str) -> bool {
        Emoji::ALL.iter().all(|emoji| rows.contains(emoji.glyph()))
    }

    #[test]
    fn snapshot_the_picker_on_small_screens() {
        for (width, ascii, search) in [
            (40, false, ""),
            (50, false, ""),
            (60, false, ""),
            (80, false, ""),
            (40, true, ""),
            (50, true, ""),
            (50, false, "/"),
            (60, false, "/"),
            (80, false, "/"),
            (50, true, "/"),
        ] {
            let mut app = with_reactions();
            app.ascii = ascii;
            press(&mut app, &format!("+{search}"));
            let name =
                format!("react_picker_{width}{}{}", if search.is_empty() { "" } else { "_search" }, if ascii { "_ascii" } else { "" });
            insta::assert_snapshot!(name, picker_rows(&mut app, width, 30));
        }
    }

    /// The one row the open picker takes.
    fn only_row(app: &mut App, width: u16) -> String {
        let row = picker_rows(app, width, 24);
        assert_eq!(row.lines().count(), 1, "{row}");
        row
    }

    #[test]
    fn a_wide_screen_shows_the_full_key_hint() {
        let mut app = with_reactions();
        press(&mut app, "+");
        assert!(only_row(&mut app, 150).ends_with("type to search · ← → enter · esc"));
    }

    #[test]
    fn at_80_columns_a_shorter_key_hint_still_says_to_type() {
        for mut app in [with_reactions(), on_github()] {
            press(&mut app, "+");
            for ascii in [false, true] {
                app.ascii = ascii;
                let row = only_row(&mut app, 80);
                assert!(row.ends_with("type to search · esc"), "{row}");
            }
        }
    }

    #[test]
    fn no_key_hint_shows_when_the_shorter_one_does_not_fit() {
        let mut app = with_reactions();
        press(&mut app, "+");
        let row = only_row(&mut app, 60);
        assert!(shows_every_choice(&row) && !row.contains("esc"), "{row}");
        let rows = picker_rows(&mut app, 40, 24);
        assert!(rows.lines().count() > 1 && !rows.contains("esc"), "{rows}");
    }

    fn on_a_thread_row() -> App {
        let mut app = with_reactions();
        render(&mut app, 50, 30);
        app.close_pane();
        walk_to_any_thread(&mut app, Toward::Next);
        press(&mut app, "j");
        assert!(app.on_thread_row());
        app
    }

    fn under_a_search() -> App {
        let mut app = with_reactions();
        app.close_pane();
        press(&mut app, "/client");
        app.handle_key(code(KeyCode::Enter));
        move_to_the_line(&mut app);
        assert!(app.search.is_some(), "the search stays");
        app
    }

    #[test]
    fn the_picker_wraps_wherever_it_opens() {
        let places = vec![
            ("the thread pane", with_reactions(), 30),
            ("a diff line", on_the_line(), 30),
            ("a diff line under a search", under_a_search(), 30),
            ("a thread row", on_a_thread_row(), 30),
            ("zen", in_zen(), 30),
            ("a short screen", on_the_line(), 14),
        ];
        for (place, mut app, height) in places {
            press(&mut app, "+");
            assert!(app.react.is_some(), "{place}: the picker opens");
            let screen = render(&mut app, 40, height);
            assert_eq!(screen.lines().count(), usize::from(height), "{place}: the bottom row is the picker's");
            assert!(shows_every_choice(&picker_rows(&mut app, 40, height)), "{place}:\n{screen}");
            assert!(!app.shows_taps(), "{place}: the tap bar hides");
        }
    }

    #[test]
    fn ascii_draws_reactions_in_plain_words() {
        let mut app = with_reactions();
        app.ascii = true;
        let screen = render(&mut app, 150, 24);
        assert!(screen.contains("+1 2") && !screen.contains("👍"), "{screen}");
    }
}

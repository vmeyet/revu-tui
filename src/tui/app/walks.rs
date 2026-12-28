//! Random walks through the app: whatever the reader pressed and whatever answered since, a key acts on an MR the screen names.
use crate::forge::Sections;
use crate::tui::app::test_support::*;
use crate::tui::app::track_fixtures::*;

const WALKS: u64 = 15;
const KEYS_OF_A_WALK: usize = 50;
const SIZES: [(u16, u16); 6] = [(170, 40), (110, 30), (60, 40), (50, 30), (60, 12), (130, 14)];

/// The numbers a walk goes by: the same seed gives the same walk.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % sides
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.roll(from.len())]
    }
}

/// The queue in one of the states a refresh can bring: tracks lose their first MR or the ones to review, a plan has a guess.
fn some_queue(dice: &mut Dice) -> Sections {
    let mut sections = three_tracks();
    match dice.roll(5) {
        0 => {}
        1 => {
            sections.mine.remove(0);
            sections.mine[0].target_branch = "main".into();
        }
        2 => sections.to_review.clear(),
        3 => {
            let of_plan = stack_of_the_plan().mine;
            sections = Sections { mine: [of_plan, sections.mine].concat(), open: vec![guessed()], ..Sections::default() };
        }
        _ => sections = many_tracks("lea", 2),
    }
    sections
}

fn setting_out(dice: &mut Dice) -> App {
    let mut app = scoped_app();
    (app.agent, app.share_targets) = (true, vec![share_target(None)]);
    app.apply_all([memory_lands(), queue_lands(some_queue(dice))]);
    app
}

/// Something answers: a queue, the plans, the MR on its way, or the run of the open one.
fn answer(app: &mut App, dice: &mut Dice) -> &'static str {
    let asked = app.opening.clone();
    let shown = app.open.as_ref().map(|open| open.key.clone());
    let answers = [
        Some(queue_lands(some_queue(dice))),
        Some(plan_lands()),
        asked.map(opened),
        shown.map(|key| Incoming::Checks { key, checks: Some(run()) }),
    ];
    app.apply_all(answers.into_iter().nth(dice.roll(4)).flatten());
    "an answer"
}

fn press_named(app: &mut App, key: &str) -> Vec<Action> {
    match key {
        "enter" => app.handle_key(code(KeyCode::Enter)),
        "esc" => app.handle_key(code(KeyCode::Esc)),
        "tab" => app.handle_key(code(KeyCode::Tab)),
        keys => press_or_run(app, keys),
    }
}

/// The MR `action` acts on or takes the reader to; what only reads the MR for a pane is left out, as the pane names it.
fn acted_on(action: &Action) -> Option<u64> {
    let of_link = |link: &str| link.split_once("merge_requests/")?.1.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok();
    match action {
        Action::QuickReview(mr) => Some(mr.key.number),
        Action::Session { subject, .. } => Some(subject.key().number),
        Action::Approve { key, .. } | Action::Publish { key, .. } | Action::ReadToMerge { key, .. } | Action::View { key, .. } => {
            Some(key.number)
        }
        Action::OpenUrl(link) => of_link(link),
        Action::Copy { text, .. } if text.starts_with("http") => of_link(text),
        _ => None,
    }
}

fn asks_something(app: &App) -> bool {
    app.modal() || app.asks() || app.input.is_some()
}

/// Every box the last key opened, closed, so the walk goes on.
fn leave_boxes(app: &mut App) {
    for _ in 0..4 {
        if asks_something(app) {
            app.handle_key(code(KeyCode::Esc));
        }
    }
}

/// The lines of `screen` the row under the cursor of all tracks takes; the status row names the MR of a card too, so it does not count.
fn row_under_the_cursor(app: &App, screen: &str) -> String {
    let is_here = |row: &&ListRow| row.list == List::Tracks && row.index == app.tracks.selected();
    let area = app.drawn.list_rows.iter().find(is_here).map(|row| row.area).unwrap_or_default();
    screen.lines().skip(area.y.into()).take(area.height.into()).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_card_cut_by_the_bottom_of_the_screen_names_only_the_mrs_still_on_it() {
    for height in 4..24 {
        let mut app = on_tracks(many_tracks("nina", 4));
        press(&mut app, "g");
        let screen = render(&mut app, 110, height);
        let cards = app.drawn.list_rows.iter().filter(|row| row.list == List::Tracks).map(|row| row.area);
        let drawn: String = cards.flat_map(|area| screen.lines().skip(area.y.into()).take(area.height.into())).collect();
        for mr in &app.tracks.named_on_cards {
            assert!(drawn.contains(&format!("!{}", mr.number)), "!{} at height {height}\n{screen}", mr.number);
        }
    }
}

/// Read with no toast on screen: one hides the status row, which names the MR, for a few seconds.
#[test]
fn a_key_on_a_list_acts_on_an_mr_the_screen_names() {
    let keys = [
        "enter", "enter", "enter", "esc", "j", "j", "k", "g", "G", "-", "K", "Y", "a", "o", "y", "x", "l", "h", "]m", "[m", "zz", "M", "A",
        "P", "i", "p", ":approve", ":publish", ":review", ":agent",
    ];
    for seed in 0..WALKS {
        let mut dice = Dice(seed * 7919 + 13);
        let mut app = setting_out(&mut dice);
        let (width, height) = dice.pick(&SIZES);
        let mut walked = vec![];
        for _ in 0..KEYS_OF_A_WALK {
            app.toast = None;
            let screen = render(&mut app, width, height);
            if dice.roll(6) == 0 {
                walked.push(answer(&mut app, &mut dice));
                continue;
            }
            let on_a_list = matches!(app.focus, Focus::Queue | Focus::Tracks);
            let named_by =
                if app.tracks.is_on_a_whole_track() && app.focus == Focus::Tracks { row_under_the_cursor(&app, &screen) } else { screen };
            let key = dice.pick(&keys);
            walked.push(key);
            for number in press_named(&mut app, key).iter().filter_map(acted_on).filter(|_| on_a_list) {
                assert!(named_by.contains(&format!("!{number}")), "!{number} at {width}x{height} after {walked:?}\n{named_by}");
            }
            leave_boxes(&mut app);
        }
    }
}

#[test]
fn no_key_acts_on_the_diff_that_still_shows_while_another_mr_loads() {
    let keys = [
        "enter", "enter", "esc", "tab", "j", "k", "K", "Y", "a", "o", "y", "x", "l", "h", "]m", "[m", "zz", "M", "A", "P", "i", "p", "c",
        "C", "R", "r", "S", "+", "s", "m", "T", "L", "t", "V", "E", "]c", "]n", "-", "d", "e", "u", "U",
    ];
    for seed in 0..WALKS {
        let mut dice = Dice(seed * 104_729 + 7);
        let mut app = setting_out(&mut dice);
        app.open_key(MrKey::new("acme/widgets", 411));
        app.apply(opened(MrKey::new("acme/widgets", 411)));
        app.open_key(MrKey::new("acme/widgets", 412));
        let (width, height) = dice.pick(&SIZES);
        let mut walked = vec![];
        for _ in 0..KEYS_OF_A_WALK {
            render(&mut app, width, height);
            if dice.roll(8) == 0 {
                walked.push(answer(&mut app, &mut dice));
                continue;
            }
            let is_loading = app.still_loading().is_some() && matches!(app.focus, Focus::Review | Focus::Side);
            let still_shown = app.open.as_ref().map(|open| open.key.number);
            let key = dice.pick(&keys);
            walked.push(key);
            let acted = press_named(&mut app, key).iter().filter_map(acted_on).any(|number| Some(number) == still_shown);
            let boxed = asks_something(&app);
            assert!(!is_loading || !(acted || boxed), "{still_shown:?} at {width}x{height} after {walked:?}");
            leave_boxes(&mut app);
        }
    }
}

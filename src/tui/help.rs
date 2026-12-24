//! The `?` overlay: the keys of the focused pane, or every key after a second `?`, grouped by task in the order a
//! review goes. In the compact layout the first `?` lists the keys of the tap bar alone. From the queue and the
//! tracks, the legend of their marks follows the keys. vtui draws it.
use super::app::{App, Focus};
use super::marks::Glyph;
use super::theme::Theme;
use crate::act::Group;
use crate::keymap::Keymap;
use ratatui::Frame;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Position, Rect};
use ratatui::style::Modifier;
use vtui::help::{Help, Row, Section};

/// The groups, in the order a review goes.
pub(crate) const GROUPS: [Group; 7] = [Group::Move, Group::Queue, Group::Tracks, Group::View, Group::Comment, Group::Thread, Group::App];

/// The panes whose first `?` shows the group.
fn panes(group: Group) -> &'static [Focus] {
    match group {
        Group::Move => &[Focus::Queue, Focus::Review],
        Group::Queue => &[Focus::Queue],
        Group::Tracks => &[Focus::Tracks],
        Group::View => &[Focus::Review],
        Group::Comment => &[Focus::Review, Focus::Side],
        Group::Thread => &[Focus::Side],
        Group::App => &[Focus::Queue, Focus::Tracks, Focus::Review, Focus::Side],
        Group::Jump | Group::Commands => &[],
    }
}

/// The groups the overlay lists: every one, or those of the focused pane.
fn groups(every_key: bool, focus: Focus) -> impl Iterator<Item = Group> {
    GROUPS.into_iter().filter(move |g| every_key || panes(*g).contains(&focus))
}

/// The pane the keys of `group` act in: the focused one when it shows the group, else the first that does.
fn acting_pane(group: Group, focus: Focus) -> Focus {
    let panes = panes(group);
    if panes.contains(&focus) { focus } else { panes.first().copied().unwrap_or(focus) }
}

/// The last row the list can scroll to.
pub(super) fn last_row(app: &App, every_key: bool) -> usize {
    vtui::help::last_row(&shown(app, every_key, &app.legend()))
}

/// The keys, then the legend of the queue's marks when it has any.
fn shown(app: &App, every_key: bool, legend: &[Glyph]) -> Vec<Section> {
    let marks = (!legend.is_empty()).then(|| Section {
        title: "marks",
        rows: legend.iter().map(|glyph| Row { keys: glyph.symbol.to_owned(), does: glyph.means }).collect(),
    });
    key_sections(app, every_key).into_iter().chain(marks).collect()
}

/// The groups with their keys as they are in effect: the user's bindings, `(`/`)` on AZERTY. In the compact layout,
/// until every key is asked for, one group: the keys of the page's tap bar.
fn key_sections(app: &App, every_key: bool) -> Vec<Section> {
    let keymap: &Keymap = &app.keymap;
    if app.layout.is_compact() && !every_key {
        let page = app.page();
        let rows = app.taps_here().iter().map(|tap| Row { keys: keymap.label(tap.keys), does: tap.does }).collect();
        return vec![Section { title: page.name(), rows }];
    }
    let row = |line: &crate::act::Line| Row { keys: keymap.label(line.keys), does: line.does };
    groups(every_key, app.focus)
        .map(|g| {
            let pane = acting_pane(g, app.focus);
            let offered = g.lines_on(app.diff_kind_in(pane)).filter(|line| line.act.is_none_or(|act| app.refusal_in(pane, act).is_none()));
            Section { title: g.title(), rows: offered.map(row).collect() }
        })
        .filter(|section| !section.rows.is_empty())
        .collect()
}

/// The overlay, centred, at most 90 % of the screen each way; it scrolls by `scroll` rows when taller than that.
pub(crate) fn draw(f: &mut Frame<'_>, app: &App, area: Rect, help: Help) {
    let legend = app.legend();
    vtui::help::draw(f, &app.theme, area, help, &shown(app, help.every_key, &legend));
    paint_marks(f.buffer_mut(), area, &app.theme, &legend);
}

/// Where vtui starts a key's meaning after a one-column key: past its two-column gap.
const MEANING_AT: u16 = 3;
/// Enough of a meaning to tell a legend line from a key's line.
const MEANING_READ: usize = 6;

/// vtui paints every key in the accent; each mark of the legend takes back the colour its row gives it. A legend line
/// is the mark's glyph in the key colour, then the start of its meaning. It goes once vtui's `help::Row` takes a style.
fn paint_marks(buffer: &mut Buffer, area: Rect, theme: &Theme, legend: &[Glyph]) {
    if legend.is_empty() {
        return;
    }
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &buffer[(x, y)];
            if cell.fg != theme.accent || !cell.modifier.contains(Modifier::BOLD) {
                continue;
            }
            if let Some(glyph) = legend.iter().find(|glyph| is_legend_line(buffer, Position::new(x, y), glyph)) {
                buffer[(x, y)].set_style(glyph.style(theme));
            }
        }
    }
}

fn is_legend_line(buffer: &Buffer, at: Position, glyph: &Glyph) -> bool {
    let symbol_at = |x: u16| buffer.cell((x, at.y)).map_or("", Cell::symbol);
    let mut shown = (at.x + MEANING_AT..).map(symbol_at);
    symbol_at(at.x) == glyph.symbol && glyph.means.chars().take(MEANING_READ).all(|c| shown.next() == Some(c.encode_utf8(&mut [0; 4])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// A help word as the key map writes a default: `S-tab` is `backtab`, `^k` is `ctrl-k`.
    fn as_default(word: &str) -> String {
        match word {
            "S-tab" => "backtab".to_owned(),
            "←" => "left".to_owned(),
            "→" => "right".to_owned(),
            _ => word.strip_prefix('^').map_or_else(|| word.to_owned(), |rest| format!("ctrl-{rest}")),
        }
    }

    #[test]
    fn every_bindable_action_has_its_key_in_a_group() {
        let words: HashSet<String> = GROUPS.iter().flat_map(|g| g.lines()).flat_map(|line| line.keys.split(' ')).map(as_default).collect();
        let missing: Vec<&str> = crate::act::bindable().filter(|(_, key)| !words.contains(*key)).map(|(name, _)| name).collect();
        assert!(missing.is_empty(), "actions with no line in the help: {missing:?}");
    }

    #[test]
    fn a_key_says_one_thing_per_group() {
        for group in &GROUPS {
            let mut seen = HashSet::new();
            for line in group.lines() {
                assert!(seen.insert(line.keys), "{} twice in {}", line.keys, group.title());
            }
        }
    }

    #[test]
    fn a_pane_lists_its_own_groups_and_every_key_lists_them_all() {
        let titles = |every_key, focus| groups(every_key, focus).map(Group::title).collect::<Vec<_>>();
        assert_eq!(titles(false, Focus::Queue), ["move", "queue", "search & app"]);
        assert_eq!(titles(false, Focus::Tracks), ["tracks", "search & app"]);
        assert_eq!(titles(false, Focus::Review), ["move", "view", "comment & publish", "search & app"]);
        assert_eq!(titles(false, Focus::Side), ["comment & publish", "thread pane", "search & app"]);
        assert_eq!(titles(true, Focus::Side), GROUPS.map(Group::title));
    }
}

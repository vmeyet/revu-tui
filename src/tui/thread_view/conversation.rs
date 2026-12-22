//! The conversations of a place as notes and drafts, and as the diff draws them under a line.
use super::body::{Fences, Replaced, body_pieces};
use super::{Look, Piece, lay_out};
use crate::forge::{Me, Note, ThreadId};
use crate::people::Person;
use crate::review::{Anchor, Conversation, Level, Levelled, Place, Review, Side, Spot, Thread, off_diff_label};
use crate::tui::app::{Entry, EntryKind, Open, ReviewInputs};
use crate::tui::images::Thumbs;
use crate::tui::prose::{Drawn, Late};
use crate::tui::theme::Theme;
use crate::tui::ui::short_age;
use chrono::{DateTime, Utc};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::{BTreeMap, BTreeSet};
use unicode_width::UnicodeWidthStr;

const SEPARATOR: &str = " · ";

/// The conversations of each line as the diff draws them under it, kept while what they are laid out from stays
/// the same: code in a note is highlighted when its rows are laid out, never on each frame.
#[derive(Debug, Default)]
pub(crate) struct InlineLayout {
    inputs: Option<InlineInputs>,
    stops: BTreeMap<LineKey, Drawn<Vec<StopRows>>>,
    /// What the rows of each line dropped to be laid out again left late, so the next try is kept unless it draws more.
    retried: BTreeMap<LineKey, Late>,
}

/// A line of a file: the file, its new number, its old one.
type LineKey = (usize, Option<u32>, Option<u32>);
/// The screen rows of one cursor stop.
type StopRows = Vec<Line<'static>>;

#[derive(Debug, PartialEq)]
struct InlineInputs {
    review: ReviewInputs,
    unfolded: BTreeSet<ThreadId>,
    width: usize,
    theme: Theme,
    ages: Vec<String>,
    me: Me,
    ascii: bool,
    people: crate::people::People,
}

impl InlineLayout {
    /// Forgets the rows laid out from anything but what `open` and `look` show now.
    pub(in crate::tui) fn fit(&mut self, open: &Open, look: Look<'_>) {
        let inputs = InlineInputs {
            review: ReviewInputs::from_open(open),
            unfolded: open.review.unfolded.clone(),
            width: look.width,
            theme: look.theme,
            ages: shown_ages(&open.review, look.today),
            me: look.me.clone(),
            ascii: look.ascii,
            people: look.people,
        };
        if self.inputs.as_ref() != Some(&inputs) {
            *self = Self { inputs: Some(inputs), ..Self::default() };
            return;
        }
        let (again, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.stops).into_iter().partition(|(_, drawn)| drawn.is_cut_short());
        self.retried = again.into_iter().map(|(line, drawn)| (line, drawn.late)).collect();
        self.stops = kept.into_iter().collect();
    }

    /// The rows of each cursor stop of the conversations on a line.
    pub(in crate::tui) fn stops(&mut self, review: &Review, place: &Place, look: Look<'_>) -> &[StopRows] {
        let Place::Line { file, new, old } = place else { return &[] };
        let line = (*file, *new, *old);
        let drawn = self.stops.entry(line).or_insert_with(|| {
            let drawn = inline_stops(review, place, look);
            match self.retried.get(&line) {
                Some(&last) => drawn.again_after(last),
                None => drawn,
            }
        });
        &drawn.rows
    }
}

/// The conversations of `place` as the rows of each cursor stop, `look.width` columns wide: a folded thread is its
/// one summary row, any other reads as in the pane. A picture reads as its `[image: …]` line.
fn inline_stops(review: &Review, place: &Place, look: Look<'_>) -> Drawn<Vec<StopRows>> {
    let conversations = review.conversations(place);
    let entries = review.stops(&conversations);
    let thumbs = Thumbs::disabled();
    let rows_of =
        |piece: Piece| lay_out(piece, &thumbs, look.width, look.theme, &|url: &str| Some(url.to_owned())).into_iter().map(|(line, _)| line);
    let mut stops = vec![vec![]; entries.len()];
    let mut late = Late::default();
    for (index, conversation) in conversations.iter().enumerate() {
        let thread = conversation.thread.as_ref().and_then(|id| review.thread(id));
        let pieces = match thread.filter(|thread| review.reads_folded(thread)) {
            Some(folded) => {
                let first = entries.iter().find(|e| e.conversation == index).copied();
                Drawn::from(vec![(first, Piece::Text(summary(folded, conversation.drafts.len(), look)))])
            }
            None => conversation_lines(review, conversation, index, &entries, look),
        };
        late = late.with_more(pieces.late);
        for (entry, piece) in pieces.rows {
            if let Some(stop) = entries.iter().position(|e| Some(*e) == entry) {
                stops[stop].extend(rows_of(piece));
            }
        }
    }
    Drawn { rows: stops, late }
}

/// A folded thread on one row: its state, who started it, its level, the first line they wrote, how many notes follow, and
/// a `◇` while replies of mine wait in it.
fn summary(thread: &Thread, drafts: usize, look: Look<'_>) -> Line<'static> {
    let Look { theme, width, .. } = look;
    let separator = || Span::styled(SEPARATOR, Style::default().fg(theme.faded));
    let first = thread.first();
    let Levelled { level, text } = Levelled::parse(&first.body);
    let replies = match thread.notes.len().saturating_sub(1) {
        0 => String::new(),
        1 => " · 1 reply".to_owned(),
        n => format!(" · {n} replies"),
    };
    let waiting = if drafts > 0 { " ◇" } else { "" };
    let words = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let mut row = status(thread, thread.notes.len(), theme);
    row.extend([separator(), author_span(first, thread, look)]);
    row.extend(level_spans(level, theme));
    row.push_span(separator());
    let room = width.saturating_sub(row.width() + replies.width() + waiting.width());
    row.extend([
        Span::raw(vtui::text::truncate(words, room)),
        Span::styled(replies, Style::default().fg(theme.faded)),
        Span::styled(waiting, Style::default().fg(theme.accent)),
    ]);
    row
}

/// A thread, or my new draft, as the pane shows it: status, the notes `entries` stop on, my replies; each line
/// tagged with the cursor stop it belongs to.
pub(super) fn conversation_lines(
    review: &Review,
    conversation: &Conversation,
    index: usize,
    entries: &[Entry],
    look: Look<'_>,
) -> Drawn<Vec<(Option<Entry>, Piece)>> {
    let theme = look.theme;
    let stop = |kind: EntryKind| entries.iter().find(|e| e.conversation == index && e.kind == kind).copied();
    let mut parts = vec![];
    if let Some(thread) = conversation.thread.as_ref().and_then(|id| review.thread(id)) {
        let shown = entries.iter().filter(|e| e.conversation == index && matches!(e.kind, EntryKind::Note(_))).count();
        parts.push(Drawn::from(vec![(stop(EntryKind::Note(0)), Piece::Text(status(thread, shown, theme)))]));
        let replaced = Replaced::at(review, thread.first().position.as_ref());
        for (n, note) in thread.notes.iter().take(shown).enumerate() {
            let entry = stop(EntryKind::Note(n));
            parts.push(note_lines(note, thread, &replaced, look).map_rows(|line| (entry, line)));
        }
    }
    for &draft in &conversation.drafts {
        let entry = stop(EntryKind::Draft(draft));
        let draft = &review.drafts[draft];
        if conversation.thread.is_none() {
            parts.push(Drawn::from(vec![(entry, Piece::Text(Line::from(Span::styled("◇ draft", Style::default().fg(theme.accent)))))]));
        }
        let position = draft.position().or_else(|| {
            let thread = conversation.thread.as_ref().and_then(|id| review.thread(id))?;
            thread.first().position.as_ref()
        });
        let replaced = Replaced::at(review, position);
        parts.push(draft_lines(draft, &replaced, look).map_rows(|line| (entry, line)));
    }
    parts.into_iter().collect()
}

/// Where a conversation hangs, over it in a list of several lines: `path:line`, then the
/// code of that line, faded, so the reader keeps the context.
pub(super) fn heading(review: &Review, conversation: &Conversation, look: Look<'_>) -> Vec<Line<'static>> {
    let (place, code) = match review.spot(conversation) {
        Spot::Mr => ("on the MR".to_owned(), None),
        Spot::File(file) => (review.files[file].new_path.clone(), None),
        Spot::OffDiff(anchor, lines) => (format!("{} · {}", line_name(&anchor), off_diff_label(lines)), None),
        Spot::Line(anchor) => (line_name(&anchor), review.line_text(&anchor)),
    };
    let place = Line::from(Span::styled(place, Style::default().fg(look.theme.muted)));
    let code =
        code.map(|text| Line::from(Span::styled(vtui::text::truncate(text.trim(), look.width), Style::default().fg(look.theme.faded))));
    std::iter::once(place).chain(code).collect()
}

/// `src/pay/charge.rs:57`, `src/pay/charge.rs:-13` for the old side.
fn line_name(anchor: &Anchor) -> String {
    match anchor.side {
        Side::New => format!("{}:{}", anchor.path, anchor.line),
        Side::Old => format!("{}:-{}", anchor.path, anchor.line),
    }
}

fn status(thread: &Thread, shown: usize, theme: Theme) -> Line<'static> {
    let (text, colour) = if thread.resolved && shown < thread.notes.len() {
        let hidden = thread.notes.len() - shown;
        (format!("✓ resolved · {hidden} more note{} · enter unfolds", if hidden == 1 { "" } else { "s" }), theme.faded)
    } else if thread.resolved {
        ("✓ resolved".to_owned(), theme.faded)
    } else if thread.resolvable {
        ("◆ unresolved".to_owned(), theme.warn)
    } else {
        ("· comment".to_owned(), theme.muted)
    };
    Line::from(Span::styled(text, Style::default().fg(colour)))
}

/// ` · must fix` after who wrote a comment, in the colour of its level; nothing for a comment without one.
pub(in crate::tui) fn level_spans(level: Option<Level>, theme: Theme) -> impl Iterator<Item = Span<'static>> {
    let spans = |level: Level| {
        [Span::styled(SEPARATOR, Style::default().fg(theme.faded)), Span::styled(level.name(), Style::default().fg(theme.level(level)))]
    };
    level.map(spans).into_iter().flatten()
}

/// My draft: `you · draft ◇ · must fix`, `unsaved` in danger until the forge holds it.
fn draft_lines(draft: &crate::review::Draft, replaced: &Replaced, look: Look<'_>) -> Drawn<Vec<Piece>> {
    let theme = look.theme;
    let (state, colour) = if draft.id.is_none() { ("unsaved", theme.danger) } else { ("draft", theme.muted) };
    let Levelled { level, text } = Levelled::parse(&draft.body);
    let author = [
        Span::styled("you", Style::default().fg(theme.accent).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" · {state} ◇"), Style::default().fg(colour)),
    ];
    let head = Piece::Text(author.into_iter().chain(level_spans(level, theme)).collect());
    let body = body_pieces(text, &Fences::Coloured { replaced, link_base: look.link_base }, look.me, look.deadline, look.width, theme);
    Drawn { rows: std::iter::once(head).chain(body.rows).collect(), late: body.late }
}

/// Who wrote a note of `thread`, `you` for me, in the colour of their handle whatever name it reads as.
fn author_span(note: &Note, thread: &Thread, look: Look<'_>) -> Span<'static> {
    let shown = if note.written_by(look.me) {
        "you".to_owned()
    } else {
        look.people.name_of(Person::from(&note.author), thread.notes.iter().map(|other| Person::from(&other.author)))
    };
    Span::styled(shown, Style::default().fg(look.theme.user(&note.author.username)).add_modifier(Modifier::BOLD))
}

fn note_age(note: &Note, today: DateTime<Utc>) -> String {
    short_age((today - note.created_at).to_std().unwrap_or_default())
}

/// The age of every note as it reads now: the layouts hold until one of them reads otherwise.
pub(in crate::tui) fn shown_ages(review: &Review, today: DateTime<Utc>) -> Vec<String> {
    review.threads.iter().flat_map(|thread| &thread.notes).map(|note| note_age(note, today)).collect()
}

fn note_lines(note: &Note, thread: &Thread, replaced: &Replaced, look: Look<'_>) -> Drawn<Vec<Piece>> {
    let Look { theme, today, ascii, width, link_base, deadline, .. } = look;
    let age = note_age(note, today);
    let Levelled { level, text } = Levelled::parse(&note.body);
    let author = [author_span(note, thread, look), Span::styled(format!(" · {age}"), Style::default().fg(theme.muted))];
    let head = Piece::Text(author.into_iter().chain(level_spans(level, theme)).collect());
    let body = body_pieces(text, &Fences::Coloured { replaced, link_base }, look.me, deadline, width, theme);
    let reactions = (!note.reactions.is_empty()).then(|| Piece::Text(reactions_line(&note.reactions, theme, ascii)));
    Drawn { rows: std::iter::once(head).chain(body.rows).chain(reactions).collect(), late: body.late }
}

/// `👍 2  🎉 1` under a note, mine in the accent colour.
fn reactions_line(reactions: &[crate::forge::Reaction], theme: Theme, ascii: bool) -> Line<'static> {
    let spans = reactions.iter().enumerate().flat_map(|(i, r)| {
        let face = if ascii { r.emoji.text() } else { r.emoji.glyph() };
        let style = if r.mine { Style::default().fg(theme.accent).add_modifier(Modifier::BOLD) } else { Style::default().fg(theme.muted) };
        let gap = if i == 0 { "" } else { "  " };
        [Span::raw(gap), Span::styled(format!("{face} {}", r.count), style)]
    });
    Line::from(spans.collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::tests::{review, with_threads_outdated};
    use ratatui::style::Color;

    /// An open outdated thread of three notes.
    fn outdated_thread() -> Thread {
        let thread = with_threads_outdated(review()).threads[0].clone();
        Thread { resolvable: true, resolved: false, notes: vec![thread.notes[0].clone(); 3], ..thread }
    }

    fn text_and_colour(line: &Line<'_>) -> (String, Option<Color>) {
        (line.to_string(), line.spans[0].style.fg)
    }

    #[test]
    fn an_unresolved_outdated_thread_reads_unresolved_in_the_warn_colour() {
        let theme = Theme::default();
        let line = status(&outdated_thread(), 3, theme);
        assert_eq!(text_and_colour(&line), ("◆ unresolved".to_owned(), Some(theme.warn)));
    }

    #[test]
    fn a_folded_resolved_outdated_thread_keeps_its_unfold_hint() {
        let theme = Theme::default();
        let line = status(&Thread { resolved: true, ..outdated_thread() }, 1, theme);
        assert_eq!(text_and_colour(&line), ("✓ resolved · 2 more notes · enter unfolds".to_owned(), Some(theme.faded)));
    }
}

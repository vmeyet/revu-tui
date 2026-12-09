//! Markdown drawn by mrk: a file block by block, each block marked same, added, removed or changed, and a note's text.
use super::prose_view::Rows;
use super::theme::Theme;
use crate::forge::Me;
use mrk::diff::SectionChange;
use mrk::document::{self, Block, Rgb, Settings};
use mrk::link::LinkBase;
use mrk::markdown::Section;
use mrk::theme::{Appearance, Palette};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::convert::identity;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The bar and the space after it.
pub(super) const GUTTER: usize = 2;
/// The blank column between the two sides.
const GAP: usize = 1;
/// A run of unchanged blocks longer than this folds, its first and last block kept.
const FOLD_FROM: usize = 3;
/// How long mrk may lay out the diagrams of one text on the loop before it shows the rest as source, and how long after
/// it starts a layout (the thread pane, the threads under the diff's lines, a description, a prose file) starts the
/// diagrams of a text: those it does not start show as source and get the next frame. A simple diagram takes about
/// 10 ms and mrk measured its slowest at 500 ms; one that outlasts its text's time stays as source for the whole
/// session, so the limit leaves room to the diagrams people draw while a layout stalls no more than half a second.
/// Tests wait for every diagram, so none depends on the clock.
const DIAGRAM_TIME: Duration = if cfg!(test) { Duration::from_secs(60) } else { Duration::from_millis(250) };
/// The start of the note mrk writes over a diagram it shows as source because the deadline came before it started,
/// short enough to survive a narrow column; mrk keeps every other outcome, so only this one is worth laying out again.
const OUT_OF_TIME: &str = "mermaid: out of";
/// Every char of a block, to fade it whole.
const WHOLE: Range<usize> = 0..usize::MAX;
/// revu themes with an mrk preset of their own, so code blocks keep the palette's syntax scheme.
const PRESETS: [(&str, &str); 5] = [
    ("dracula", "dracula"),
    ("catppuccin", "catppuccin-mocha"),
    ("catppuccin-latte", "catppuccin-latte"),
    ("nord", "nord"),
    ("tokyonight", "tokyo-night"),
];

/// When one layout stops starting the diagrams of its texts, `DIAGRAM_TIME` after it began.
#[derive(Clone, Copy, Debug)]
pub(super) struct Deadline(Instant);

impl Deadline {
    pub(super) fn from_now() -> Self {
        Self(Instant::now() + DIAGRAM_TIME)
    }

    /// The deadline mrk gets for the diagrams of the text laid out now: a time of its own, so a diagram never gives up
    /// for the texts before it, or the past once the layout ran out, so none starts.
    fn for_text(self) -> Instant {
        let now = Instant::now();
        if now >= self.0 { self.0 } else { now + DIAGRAM_TIME }
    }

    /// A deadline already gone, so no diagram starts.
    #[cfg(test)]
    pub(super) fn past() -> Self {
        Self(Instant::now())
    }
}

/// The rows of `old` and `new` drawn as prose in `width` columns, inline or `beside` each other, unchanged runs folded and open.
/// Both sides lay out in the same frame, so their diagrams share one `Deadline`.
pub(crate) fn render(old: &str, new: &str, width: usize, beside: bool, theme: Theme) -> Drawn<Rows> {
    render_until(Deadline::from_now(), old, new, width, beside, theme)
}

fn render_until(deadline: Deadline, old: &str, new: &str, width: usize, beside: bool, theme: Theme) -> Drawn<Rows> {
    let layout = if beside { Layout::Beside { half: width.saturating_sub(GAP) / 2 } } else { Layout::Inline };
    let mut settings = settings(theme, layout.side_width(width).saturating_sub(GUTTER));
    settings.diagram_deadline = Some(deadline.for_text());
    let look = Look { theme, palette: settings.theme.palette };
    let changes = mrk::diff::sections(old, new, &settings);
    let late = Late::count_in(changes.iter().flat_map(sections_of).flat_map(|section| &section.blocks));
    let rows = Rows { folded: rows(&changes, false, layout, &look), unfolded: rows(&changes, true, layout, &look) };
    Drawn { rows, late }
}

/// The sections a change holds, before any word of them is marked.
fn sections_of(change: &SectionChange) -> Vec<&Section> {
    match change {
        SectionChange::Same { old, new } | SectionChange::Changed { old, new, .. } => vec![old, new],
        SectionChange::Added(section) | SectionChange::Removed(section) => vec![section],
        _ => vec![],
    }
}

/// Every block in one column, or the old side on the left and the new one on the right, each `half` columns wide.
#[derive(Clone, Copy)]
enum Layout {
    Inline,
    Beside { half: usize },
}

impl Layout {
    /// The columns one side is drawn in, its bar included.
    fn side_width(self, width: usize) -> usize {
        match self {
            Self::Inline => width,
            Self::Beside { half } => half,
        }
    }
}

/// mrk's settings in revu's colours: the preset of the same theme, or mrk's own for the ground, then every RGB colour revu has.
pub(crate) fn settings(theme: Theme, width: usize) -> Settings {
    let preset = PRESETS.iter().find(|(revu, _)| *revu == theme.name).and_then(|(_, mrk)| mrk::theme::find(mrk));
    let base = preset.unwrap_or_else(|| mrk::theme::default_for(appearance(theme.base)));
    let own = |colour: Color, fallback: Rgb| rgb(colour).unwrap_or(fallback);
    let mut palette = base.palette;
    palette.accent = own(theme.accent, palette.accent);
    palette.link = own(theme.link, palette.link);
    palette.code = own(theme.code, palette.code);
    palette.muted = own(theme.muted, palette.muted);
    palette.subtle = own(theme.faded, palette.subtle);
    palette.surface = own(theme.surface, palette.surface);
    palette.success = own(theme.success, palette.success);
    palette.warning = own(theme.warn, palette.warning);
    palette.caution = own(theme.danger, palette.caution);
    let mut settings = Settings::default();
    settings.width = width;
    settings.theme = base;
    settings.theme.palette = palette;
    settings
}

/// One span of Markdown as mrk draws it, and the target it links to.
pub(super) struct Linked {
    pub(super) span: Span<'static>,
    pub(super) link: Option<Arc<str>>,
}

/// `row` with each mention of me in the accent colour, bold, its characters unchanged: code and links keep their own
/// look, since a username written there is not someone calling me.
pub(super) fn with_my_mentions(row: Vec<Linked>, me: &Me, theme: Theme) -> Vec<Linked> {
    row.into_iter().flat_map(|linked| linked.with_my_mentions(me, theme)).collect()
}

impl Linked {
    fn with_my_mentions(self, me: &Me, theme: Theme) -> Vec<Self> {
        let style = self.span.style;
        let is_prose = self.link.is_none() && style.bg.is_none() && !style.add_modifier.contains(Modifier::UNDERLINED);
        let mentions = if is_prose { me.mentions_in(&self.span.content) } else { vec![] };
        if mentions.is_empty() {
            return vec![self];
        }
        let text = self.span.content;
        let lit = style.fg(theme.accent).add_modifier(Modifier::BOLD);
        let mut pieces = vec![];
        let mut from = 0;
        for mention in mentions {
            pieces.push(Span::styled(text[from..mention.start].to_owned(), style));
            pieces.push(Span::styled(text[mention.clone()].to_owned(), lit));
            from = mention.end;
        }
        pieces.push(Span::styled(text[from..].to_owned(), style));
        pieces.into_iter().filter(|span| !span.content.is_empty()).map(|span| Self { span, link: None }).collect()
    }
}

/// Whether a link shows its text alone, in a pane where it clicks, a relative one resolved against the base, or its target after it.
#[derive(Clone, Copy)]
pub(super) enum Links<'a> {
    Clickable(Option<&'a LinkBase>),
    Printed,
}

/// Rows mrk drew, and how many of their diagrams it showed as source because the deadline came first.
#[derive(Debug)]
pub(super) struct Drawn<T> {
    pub(super) rows: T,
    pub(super) late: Late,
}

impl<T> Drawn<T> {
    /// Rows cut short show a diagram as source that another frame can draw, so they are drawn but laid out again
    /// instead of kept, and mrk, which keeps the diagrams it finished, goes on.
    pub(super) fn is_cut_short(&self) -> bool {
        self.late.is_worth_again()
    }

    /// These rows laid out again from what the rows that left `last` were laid out from.
    pub(super) fn again_after(self, last: Late) -> Self {
        Self { late: self.late.again_after(last), ..self }
    }
}

impl<T> Drawn<Vec<T>> {
    pub(super) fn map_rows<U>(self, each: impl FnMut(T) -> U) -> Drawn<Vec<U>> {
        Drawn { rows: self.rows.into_iter().map(each).collect(), late: self.late }
    }
}

/// Rows with no diagram in them.
impl<T> From<Vec<T>> for Drawn<Vec<T>> {
    fn from(rows: Vec<T>) -> Self {
        Self { rows, late: Late::default() }
    }
}

/// Parts one after the other, their late diagrams added up.
impl<T> FromIterator<Drawn<Vec<T>>> for Drawn<Vec<T>> {
    fn from_iter<I: IntoIterator<Item = Drawn<Vec<T>>>>(parts: I) -> Self {
        parts.into_iter().fold(Self::from(vec![]), |mut all, part| {
            all.rows.extend(part.rows);
            all.late = all.late.with_more(part.late);
            all
        })
    }
}

/// How many diagrams of a layout mrk showed as source because the deadline came first, and how many the layout before
/// it, from the same input, left so. A layout is tried again only while each try draws more, so it never loops: not
/// on a note someone wrote to look like mrk's, nor when the work before a diagram leaves it no time on any frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Late {
    now: usize,
    before: Option<usize>,
}

impl Late {
    /// Read from the note mrk writes over each such diagram: a diagram mrk already drew, or a slow text without one,
    /// counts for none.
    fn count_in<'a>(blocks: impl IntoIterator<Item = &'a Block>) -> Self {
        let notes = blocks.into_iter().flat_map(Block::lines).flat_map(|line| &line.spans);
        Self { now: notes.filter(|span| span.text.starts_with(OUT_OF_TIME)).count(), before: None }
    }

    /// `now` late diagrams in a first layout.
    #[cfg(test)]
    pub(super) fn new(now: usize) -> Self {
        Self { now, before: None }
    }

    /// Another frame can draw some diagram these rows show as source.
    pub(super) fn is_worth_again(self) -> bool {
        self.now > 0 && self.before.is_none_or(|before| self.now < before)
    }

    /// This layout's count, the layout before it, from the same input, having left `last`.
    pub(super) fn again_after(self, last: Self) -> Self {
        Self { before: Some(last.now), ..self }
    }

    /// `more` late diagrams in the same layout, which keeps what the layout before it left.
    pub(super) fn with_more(self, more: Self) -> Self {
        Self { now: self.now + more.now, ..self }
    }
}

/// `text` as mrk draws it `width` columns wide, row by row, in revu's colours, its diagrams laid out until `deadline`.
pub(super) fn markdown(deadline: Deadline, text: &str, width: usize, links: Links<'_>, theme: Theme) -> Drawn<Vec<Vec<Linked>>> {
    let mut settings = settings(theme, width);
    if let Links::Clickable(link_base) = links {
        settings.hyperlinks = true;
        settings.link_base = link_base.cloned();
    }
    settings.diagram_deadline = Some(deadline.for_text());
    let colour = settings.theme.palette.text;
    let blocks = mrk::markdown::render(text, &settings).blocks;
    let late = Late::count_in(&blocks);
    let lines = blocks.iter().flat_map(|block| block.lines().to_vec());
    let linked = |span: document::Span| Linked { span: cleaned(&span, colour), link: span.link };
    let rows = lines.map(|line| line.spans.into_iter().map(linked).collect()).collect();
    Drawn { rows, late }
}

/// A fence mrk draws as a diagram rather than as code, by the first word of its tag as mrk reads it: `mermaid,ignore`
/// and `{.mermaid}` are diagrams too.
pub(super) fn is_diagram(tag: &str) -> bool {
    let words = tag.split(|character: char| character.is_whitespace() || character == ',');
    words
        .map(|word| word.trim_matches(['{', '}', '.']))
        .find(|word| !word.is_empty())
        .is_some_and(|name| name.eq_ignore_ascii_case("mermaid"))
}

/// What the rows are drawn with: revu's theme for the bars and fills, mrk's palette for the text.
struct Look {
    theme: Theme,
    palette: Palette,
}

impl Look {
    /// A removed word struck through in `danger`, on the removed word fill when the ground is known.
    fn removed_word(&self) -> impl Fn(document::Style) -> document::Style {
        let (fg, fill) = (self.palette.caution, self.theme.removed_word.and_then(rgb));
        move |style| on_fill(style.with_fg(fg).strike(), fill)
    }

    /// An added word underlined in `success`, on the added word fill when the ground is known.
    fn added_word(&self) -> impl Fn(document::Style) -> document::Style {
        let (fg, fill) = (self.palette.success, self.theme.added_word.and_then(rgb));
        move |style| on_fill(style.with_fg(fg).underline(), fill)
    }
}

/// `style` on the `fill` colour when there is one, else on its own ground.
fn on_fill(style: document::Style, fill: Option<Rgb>) -> document::Style {
    fill.map_or(style, |fill| style.on(fill))
}

/// One block after its bar; a same block has none.
struct Marked {
    bar: Option<Color>,
    lines: Vec<document::Line>,
}

/// One block of the view, the two sides of a change `half` columns wide each, or a fold standing for several.
enum Shown {
    Block(Marked),
    Beside { old: Option<Marked>, new: Option<Marked>, half: usize },
    Folded(usize),
}

fn rows(changes: &[SectionChange], unfolded: bool, layout: Layout, look: &Look) -> Vec<Line<'static>> {
    let changed = changes.iter().any(|change| !is_same(change));
    let shown = |change: &SectionChange| shown(change, changed, layout, look);
    let all = changes.chunk_by(|a, b| is_same(a) && is_same(b)).flat_map(|run| match run {
        [first, .., last] if is_same(first) && changed && !unfolded && run.len() > FOLD_FROM => {
            [shown(first), vec![Shown::Folded(run.len() - 2)], shown(last)].into_iter().flatten().collect::<Vec<_>>()
        }
        _ => run.iter().flat_map(shown).collect::<Vec<_>>(),
    });
    let drawn: Vec<Vec<Line<'static>>> = all.map(|shown| drawn(shown, look)).collect();
    drawn.join(&Line::default())
}

fn is_same(change: &SectionChange) -> bool {
    matches!(change, SectionChange::Same { .. })
}

/// A change as the blocks it shows, in one column or side by side.
fn shown(change: &SectionChange, changed: bool, layout: Layout, look: &Look) -> Vec<Shown> {
    let (old, new) = sides(change, changed, look);
    match layout {
        Layout::Beside { half } => vec![Shown::Beside { old, new, half }],
        Layout::Inline => [old.filter(|_| shows_old_inline(change)), new].into_iter().flatten().map(Shown::Block).collect(),
    }
}

/// The block of each side, none on the side it is missing from; same blocks fade only when something else changed.
/// A kind of change a later mrk adds shows on neither side.
fn sides(change: &SectionChange, changed: bool, look: &Look) -> (Option<Marked>, Option<Marked>) {
    let (added, removed, faded) = (Some(look.theme.success), Some(look.theme.danger), Some(look.palette.subtle));
    match change {
        SectionChange::Same { old, new } => {
            let faded = faded.filter(|_| changed);
            (Some(marked_same(old, faded)), Some(marked_same(new, faded)))
        }
        SectionChange::Added(block) => (None, Some(Marked { bar: added, lines: marked(block, None, &[], identity) })),
        SectionChange::Removed(block) => (Some(Marked { bar: removed, lines: marked(block, faded, &[], identity) }), None),
        SectionChange::Changed { old, new, old_words, new_words } => (
            Some(Marked { bar: removed, lines: marked(old, faded, old_words, look.removed_word()) }),
            Some(Marked { bar: added, lines: marked(new, None, new_words, look.added_word()) }),
        ),
        _ => (None, None),
    }
}

/// In one column a same block shows once, and a change that only adds words shows its new side alone.
fn shows_old_inline(change: &SectionChange) -> bool {
    match change {
        SectionChange::Same { .. } => false,
        SectionChange::Changed { old_words, new_words, .. } => !old_words.is_empty() || new_words.is_empty(),
        _ => true,
    }
}

fn marked_same(block: &Section, faded: Option<Rgb>) -> Marked {
    Marked { bar: None, lines: marked(block, faded, &[], identity) }
}

/// The block's lines, all in the `faded` colour when given, then its `words` restyled.
fn marked(
    block: &Section,
    faded: Option<Rgb>,
    words: &[Range<usize>],
    restyle: impl Fn(document::Style) -> document::Style,
) -> Vec<document::Line> {
    let text: Vec<document::Line> = block.blocks.iter().flat_map(Block::lines).cloned().collect();
    let text = match faded {
        Some(colour) => document::highlight(&text, &[WHOLE], |style| style.with_fg(colour)),
        None => text,
    };
    let lit = if words.is_empty() { text } else { document::highlight(&text, words, restyle) };
    let mut lit = lit.into_iter();
    block
        .blocks
        .iter()
        .flat_map(|part| match part {
            Block::Picture(picture) => vec![document::Line::new(vec![document::Span::plain(format!("[picture: {}]", picture.alt))])],
            _ => lit.by_ref().take(part.lines().len()).collect(),
        })
        .collect()
}

fn drawn(shown: Shown, look: &Look) -> Vec<Line<'static>> {
    match shown {
        Shown::Block(block) => barred(block, look),
        Shown::Beside { old, new, half } => {
            let side = |block: Option<Marked>| block.map(|block| barred(block, look)).unwrap_or_default();
            beside(&side(old), &side(new), half)
        }
        Shown::Folded(count) => {
            vec![Line::styled(
                format!("  ··· {count} unchanged block{}", if count == 1 { "" } else { "s" }),
                Style::default().fg(look.theme.muted),
            )]
        }
    }
}

fn barred(block: Marked, look: &Look) -> Vec<Line<'static>> {
    let text = look.palette.text;
    let bar = Span::styled(if block.bar.is_some() { "▎ " } else { "  " }, Style::default().fg(block.bar.unwrap_or_default()));
    block
        .lines
        .into_iter()
        .map(|line| {
            let spans = line.spans.iter().map(|span| cleaned(span, text));
            Line::from(std::iter::once(bar.clone()).chain(spans).collect::<Vec<_>>())
        })
        .collect()
}

/// The old rows padded to `half` columns and the gap, the new rows after them; the shorter side ends in blank rows.
fn beside(old: &[Line<'static>], new: &[Line<'static>], half: usize) -> Vec<Line<'static>> {
    let row = |lines: &[Line<'static>], i: usize| lines.get(i).cloned().unwrap_or_default();
    (0..old.len().max(new.len()))
        .map(|i| {
            let left = row(old, i);
            let pad = Span::raw(" ".repeat((half + GAP).saturating_sub(left.width())));
            Line::from([left.spans, vec![pad], row(new, i).spans].concat())
        })
        .collect()
}

/// One span mrk drew, in revu's colours and cleaned like forge text: comrak decodes `&#x202E;` or `&#27;` into the
/// character itself, which the forge's cleaning never saw.
fn cleaned(span: &document::Span, text: Rgb) -> Span<'static> {
    Span::styled(crate::sanitize::text(&span.text), style(span.style, text))
}

/// mrk's style as ratatui's; mrk's text colour becomes the terminal's own, as everywhere in revu.
fn style(style: document::Style, text: Rgb) -> Style {
    let colour = |Rgb(r, g, b): Rgb| Color::Rgb(r, g, b);
    let base = Style { fg: style.fg.filter(|&fg| fg != text).map(colour), bg: style.bg.map(colour), ..Style::default() };
    let modifiers = [
        (style.bold, Modifier::BOLD),
        (style.italic, Modifier::ITALIC),
        (style.underline, Modifier::UNDERLINED),
        (style.strike, Modifier::CROSSED_OUT),
        (style.dim, Modifier::DIM),
    ];
    modifiers.into_iter().filter(|(on, _)| *on).fold(base, |style, (_, modifier)| style.add_modifier(modifier))
}

fn rgb(colour: Color) -> Option<Rgb> {
    match colour {
        Color::Rgb(r, g, b) => Some(Rgb(r, g, b)),
        _ => None,
    }
}

/// Light when the ground is a known bright colour; an ANSI name says nothing, so dark.
fn appearance(ground: Color) -> Appearance {
    match rgb(ground) {
        Some(Rgb(r, g, b)) if u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114 > 128_000 => Appearance::Light,
        _ => Appearance::Dark,
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::single_range_in_vec_init, reason = "a block change holds a list of word ranges, here of one")]
    use super::*;

    const README: &str = "# Widgets\n\nAcme widgets for nina.\n\n- one\n- two\n\nThe end.\n";

    fn theme() -> Theme {
        Theme::named("tokyonight").unwrap()
    }

    fn source(text: &str) -> Vec<Section> {
        mrk::markdown::render_sections(text, &settings(theme(), 40))
    }

    fn block(text: &str) -> Section {
        source(text).remove(0)
    }

    fn same_block(text: &str) -> SectionChange {
        SectionChange::Same { old: block(text), new: block(text) }
    }

    /// Each row as its bar and text, trailing spaces cut.
    fn plain(rows: &[Line<'_>]) -> Vec<String> {
        rows.iter().map(|row| row.spans.iter().map(|s| s.content.as_ref()).collect::<String>().trim_end().to_owned()).collect()
    }

    fn look() -> Look {
        Look { theme: theme(), palette: settings(theme(), 40).theme.palette }
    }

    fn span<'a>(rows: &'a [Line<'_>], text: &str) -> &'a Span<'a> {
        rows.iter().flat_map(|row| &row.spans).find(|s| s.content == text).expect(text)
    }

    #[test]
    fn an_edited_readme_marks_its_removed_heading_edited_paragraph_and_added_bullet_and_fades_the_rest() {
        let old = "# Widgets\n\n## Install\n\nRun the installer once.\n\n- one\n- two\n\nThe end.\n";
        let new = old.replace("## Install\n\n", "").replace("once", "twice").replace("- two\n", "- two\n- three\n");
        let rows = render(old, &new, 40, false, theme()).rows.unfolded;
        assert_eq!(
            plain(&rows),
            [
                "  Widgets",
                &format!("  {}", "━".repeat(38)),
                "",
                "▎ ▍ Install",
                "",
                "▎ Run the installer once.",
                "",
                "▎ Run the installer twice.",
                "",
                "  • one",
                "",
                "  • two",
                "",
                "▎ • three",
                "",
                "  The end."
            ]
        );
        let bars: Vec<Option<Color>> = rows.iter().map(|row| row.spans.first().and_then(|bar| bar.style.fg)).collect();
        let (added, removed) = (Some(theme().success), Some(theme().danger));
        assert_eq!([bars[3], bars[5], bars[7], bars[13]], [removed, removed, added, added]);
        assert!(span(&rows, "once").style.add_modifier.contains(Modifier::CROSSED_OUT));
        assert!(span(&rows, "twice").style.add_modifier.contains(Modifier::UNDERLINED));
        assert_eq!(span(&rows, "The end.").style.fg, Some(theme().faded), "unchanged blocks fade");
    }

    #[test]
    fn a_file_with_no_change_reads_as_plain_prose_nothing_faded_or_folded() {
        let rows = render(README, README, 40, false, theme()).rows.folded;
        assert_eq!(
            plain(&rows),
            ["  Widgets", &format!("  {}", "━".repeat(38)), "", "  Acme widgets for nina.", "", "  • one", "", "  • two", "", "  The end."]
        );
        assert_eq!(span(&rows, "Acme widgets for nina.").style.fg, None, "mrk's text colour is the terminal's own");
    }

    #[test]
    fn added_and_removed_blocks_carry_their_bar_and_a_removed_one_fades() {
        let rows =
            rows(&[SectionChange::Added(block("New line.")), SectionChange::Removed(block("Old line."))], false, Layout::Inline, &look());
        assert_eq!(plain(&rows), ["▎ New line.", "", "▎ Old line."]);
        assert_eq!(rows[0].spans[0].style.fg, Some(theme().success));
        assert_eq!(rows[2].spans[0].style.fg, Some(theme().danger));
        assert_eq!(span(&rows, "Old line.").style.fg, Some(theme().faded));
    }

    #[test]
    fn a_changed_block_strikes_its_old_words_and_underlines_its_new_ones() {
        let change = SectionChange::Changed {
            old: block("Pay by card."),
            new: block("Pay by cash."),
            old_words: vec![7..11],
            new_words: vec![7..11],
        };
        let rows = rows(&[change], false, Layout::Inline, &look());
        assert_eq!(plain(&rows), ["▎ Pay by card.", "", "▎ Pay by cash."]);
        let (old, new) = (span(&rows, "card"), span(&rows, "cash"));
        assert!(old.style.add_modifier.contains(Modifier::CROSSED_OUT) && old.style.fg == Some(theme().danger));
        assert!(new.style.add_modifier.contains(Modifier::UNDERLINED) && new.style.fg == Some(theme().success));
        assert_eq!(span(&rows[2..], "Pay by ").style.fg, None, "kept words of the new side stay plain");
    }

    #[test]
    fn a_change_that_only_adds_words_shows_its_new_side_alone() {
        let change = SectionChange::Changed { old: block("Pay."), new: block("Pay now."), old_words: vec![], new_words: vec![3..7] };
        assert_eq!(plain(&rows(&[change], false, Layout::Inline, &look())), ["▎ Pay now."]);
    }

    #[test]
    fn a_long_unchanged_run_folds_to_its_ends_unless_unfolded() {
        let mut changes: Vec<SectionChange> = ["One.", "Two.", "Three.", "Four.", "Five."].into_iter().map(same_block).collect();
        changes.push(SectionChange::Added(block("Six.")));
        assert_eq!(
            plain(&rows(&changes, false, Layout::Inline, &look())),
            ["  One.", "", "  ··· 3 unchanged blocks", "", "  Five.", "", "▎ Six."]
        );
        assert_eq!(plain(&rows(&changes, true, Layout::Inline, &look())).len(), 11);
        assert_eq!(
            span(&rows(&changes, true, Layout::Inline, &look()), "Two.").style.fg,
            Some(theme().faded),
            "same blocks fade next to a change"
        );
    }

    #[test]
    fn side_by_side_puts_old_left_and_new_right_and_pads_the_shorter_side() {
        let long = "Pay by card or by bank transfer, whichever comes first.";
        let changes = [
            SectionChange::Removed(block("Old.")),
            SectionChange::Changed { old: block(long), new: block("Pay by cash."), old_words: vec![7..11], new_words: vec![7..11] },
            SectionChange::Added(block("New.")),
        ];
        let rows = rows(&changes, false, Layout::Beside { half: 42 }, &look());
        let right = |text: &str| format!("{}{text}", " ".repeat(43));
        assert_eq!(
            plain(&rows),
            [
                "▎ Old.".to_owned(),
                String::new(),
                format!("{:43}▎ Pay by cash.", "▎ Pay by card or by bank transfer,"),
                "▎ whichever comes first.".to_owned(),
                String::new(),
                right("▎ New."),
            ]
        );
        assert!(span(&rows, "card").style.add_modifier.contains(Modifier::CROSSED_OUT));
        assert!(span(&rows, "cash").style.add_modifier.contains(Modifier::UNDERLINED));
    }

    #[test]
    fn an_escape_or_a_bidi_override_written_as_an_entity_never_reaches_a_prose_row() {
        let rows = render("", "red &#27;[31mtext&#x202E; here\n", 40, false, theme()).rows.unfolded;
        assert_eq!(plain(&rows), ["▎ red [31mtext here"]);
    }

    #[test]
    fn settings_take_the_preset_of_the_same_theme_and_revu_colours_over_it() {
        let tokyo = settings(theme(), 40);
        assert_eq!(tokyo.theme.name, "tokyo-night");
        assert_eq!(Some(tokyo.theme.palette.accent), rgb(theme().accent));
        let plain = settings(Theme::default(), 40);
        assert_eq!(plain.theme.name, "mrk-dark", "the default theme's ANSI colours keep mrk's own");
        assert_eq!(plain.theme.palette, mrk::theme::find("mrk-dark").unwrap().palette);
        assert_eq!(settings(Theme::named("rosepine-dawn").unwrap(), 40).theme.name, "mrk-light");
    }

    #[test]
    fn a_bold_label_in_a_mermaid_note_draws_bold() {
        let note = "```mermaid\nflowchart LR\n  A[\"<b>Ship</b> it\"] --> B[Done]\n```\n";
        let rows = markdown(Deadline::from_now(), note, 60, Links::Printed, theme()).rows;
        let spans = || rows.iter().flatten().map(|linked| &linked.span);
        let bold =
            |text: &str| spans().filter(|span| span.content.contains(text)).all(|span| span.style.add_modifier.contains(Modifier::BOLD));
        assert!(spans().any(|span| span.content.contains("Ship")), "the label is drawn");
        assert!(bold("Ship"), "the emphasised word is bold");
        assert!(!bold("it"), "the rest of the label is not");
    }

    /// Each row of `drawn` as its text.
    fn row_texts(drawn: &Drawn<Vec<Vec<Linked>>>) -> Vec<String> {
        drawn.rows.iter().map(|row| row.iter().map(|linked| linked.span.content.as_ref()).collect()).collect()
    }

    #[test]
    fn a_diagram_out_of_time_shows_as_source_and_its_rows_are_cut_short() {
        let note = "```mermaid\nflowchart LR\n  late[Late] --> never[Never drawn]\n```\n";
        let drawn = markdown(Deadline::past(), note, 60, Links::Printed, theme());
        assert!(drawn.is_cut_short());
        assert!(row_texts(&drawn).iter().any(|row| row.contains("late[Late] --> never[Never drawn]")), "{:#?}", row_texts(&drawn));
    }

    #[test]
    fn a_diagram_in_time_draws_and_its_rows_are_whole() {
        let note = "```mermaid\nflowchart LR\n  soon[Soon] --> drawn[Drawn]\n```\n";
        let drawn = markdown(Deadline::from_now(), note, 60, Links::Printed, theme());
        assert!(!drawn.is_cut_short());
        assert!(row_texts(&drawn).iter().any(|row| row.contains("│ Soon ├")), "{:#?}", row_texts(&drawn));
        assert!(!row_texts(&drawn).iter().any(|row| row.contains("-->")), "{:#?}", row_texts(&drawn));
    }

    #[test]
    fn a_text_without_a_diagram_is_never_cut_short() {
        assert!(!markdown(Deadline::past(), "Plain **prose**.\n```rust\nlet x = 1;\n```\n", 60, Links::Printed, theme()).is_cut_short());
    }

    #[test]
    fn a_diagram_already_drawn_is_whole_past_the_deadline() {
        let note = "```mermaid\nflowchart LR\n  kept[Kept] --> again[Again]\n```\n";
        markdown(Deadline::from_now(), note, 60, Links::Printed, theme());
        let drawn = markdown(Deadline::past(), note, 60, Links::Printed, theme());
        assert!(!drawn.is_cut_short());
        assert!(row_texts(&drawn).iter().any(|row| row.contains("│ Kept ├")), "{:#?}", row_texts(&drawn));
    }

    #[test]
    fn a_prose_diagram_already_drawn_is_whole_past_the_deadline() {
        let file = "```mermaid\nflowchart LR\n  big[Big] --> file[File]\n```\n\nA long file.\n";
        render("", file, 60, false, theme());
        assert!(!render_until(Deadline::past(), "", file, 60, false, theme()).is_cut_short());
    }

    #[test]
    fn a_prose_diagram_out_of_time_in_a_changed_list_is_cut_short() {
        let diagram = "  ```mermaid\n  flowchart LR\n    listed[Listed] --> late[Late]\n  ```\n";
        let (old, new) = (format!("- one\n{diagram}"), format!("- two\n{diagram}"));
        assert!(render_until(Deadline::past(), &old, &new, 60, false, theme()).is_cut_short());
    }

    #[test]
    fn a_fence_mrk_reads_as_mermaid_is_a_diagram() {
        for tag in ["mermaid", "Mermaid title", "mermaid,ignore", "{.mermaid}"] {
            assert!(is_diagram(tag), "{tag}");
        }
        assert!(!is_diagram("rust") && !is_diagram("mermaidish"));
    }

    #[test]
    fn a_prose_diagram_out_of_time_shows_as_source_and_its_rows_are_cut_short() {
        let new = "```mermaid\nflowchart LR\n  stale[Stale] --> unseen[Unseen]\n```\n";
        let drawn = render_until(Deadline::past(), "", new, 60, false, theme());
        let rows = plain(&drawn.rows.unfolded);
        assert!(drawn.is_cut_short());
        assert!(rows.iter().any(|row| row.contains("stale[Stale] --> unseen[Unseen]")), "{rows:#?}");
    }

    #[test]
    fn a_prose_diagram_in_time_draws_and_its_rows_are_whole() {
        let new = "```mermaid\nflowchart LR\n  fresh[Fresh] --> shown[Shown]\n```\n";
        let drawn = render("", new, 60, false, theme());
        let rows = plain(&drawn.rows.unfolded);
        assert!(!drawn.is_cut_short());
        assert!(rows.iter().any(|row| row.contains("│ Fresh ├")), "{rows:#?}");
        assert!(!rows.iter().any(|row| row.contains("-->")), "{rows:#?}");
    }

    #[test]
    fn parts_join_in_order_and_add_up_their_late_diagrams() {
        let parts = [Drawn::from(vec![1]), Drawn { rows: vec![2, 3], late: Late::new(1) }, Drawn { rows: vec![4], late: Late::new(2) }];
        let joined: Drawn<Vec<i32>> = parts.into_iter().collect();
        assert_eq!((joined.rows, joined.late), (vec![1, 2, 3, 4], Late::new(3)));
    }

    #[test]
    fn a_first_layout_with_a_late_diagram_is_tried_again() {
        assert!(Late::new(2).is_worth_again());
    }

    #[test]
    fn a_layout_that_draws_more_than_the_one_before_is_tried_again() {
        assert!(Late::new(1).again_after(Late::new(2)).is_worth_again());
    }

    #[test]
    fn a_layout_that_draws_no_more_than_the_one_before_is_kept() {
        assert!(!Late::new(2).again_after(Late::new(2)).is_worth_again());
    }

    #[test]
    fn a_note_that_only_reads_like_mrks_is_tried_again_once_then_kept() {
        let note = "mermaid: out of time for the document's diagrams\n";
        let first = markdown(Deadline::from_now(), note, 60, Links::Printed, theme());
        let again = markdown(Deadline::from_now(), note, 60, Links::Printed, theme()).again_after(first.late);
        assert!(first.is_cut_short() && !again.is_cut_short());
    }

    #[test]
    fn styles_keep_every_modifier_and_drop_the_text_colour() {
        let text = Rgb(1, 2, 3);
        let mrk = document::Style::fg(Rgb(9, 9, 9)).on(text).bold().strike();
        let expected =
            Style::default().fg(Color::Rgb(9, 9, 9)).bg(Color::Rgb(1, 2, 3)).add_modifier(Modifier::BOLD | Modifier::CROSSED_OUT);
        assert_eq!(style(mrk, text), expected);
        assert_eq!(style(document::Style::fg(text), text), Style::default());
    }
}

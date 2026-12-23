//! The palette popup: the prompt with its mode, then MRs or sessions to pick, or the commands that
//! match what is typed.
use super::app::{App, FinishedStatus};
use super::palette::{Mode, Palette, Target, verbs_for};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use vtui::palette::MAX_SHOWN;
use vtui::palette::view::{self, Pick, Popup};
use vtui::text::truncate;

/// The rows the popup spends on its border, prompt and footer.
const FRAME_ROWS: usize = 5;

pub(crate) fn draw(f: &mut Frame<'_>, app: &App, palette: &Palette, area: Rect) {
    let theme = &app.theme;
    let (sign, what) = palette.mode.prompt();
    let title = format!("search · {what}");
    let prompt = view::prompt(theme, palette, sign, |input| app.completions_for(input));
    let popup = Popup { title: &title, prompt, footer: footer(palette.mode) };
    let rows = MAX_SHOWN.min(usize::from(area.height).saturating_sub(FRAME_ROWS));
    view::draw(f, theme, area, popup, |room| match palette.mode {
        Mode::Commands => view::verb_lines(theme, palette, &verbs_for(palette.input(), |act| app.offers_command(act)), room),
        Mode::Mrs | Mode::Sessions => list_lines(app, palette, room, rows),
    });
}

/// The picks in view, around the highlighted one, in `rows` rows of `room` columns; the last one says what they do not.
fn list_lines(app: &App, palette: &Palette, room: usize, rows: usize) -> Vec<Line<'static>> {
    let theme = &app.theme;
    let candidates = app.palette_candidates(palette);
    let picks: Vec<Pick<'_>> = candidates
        .iter()
        .map(|candidate| {
            let (icon, colour) = match candidate.target {
                Target::Mr(_) => ("◆", theme.accent),
                Target::OtherSpace(_) => ("◇", theme.muted),
                Target::Session(Some(_)) => ("●", theme.accent),
                Target::Session(None) => ("+", theme.muted),
            };
            Pick { icon, colour, label: &candidate.label, detail: view::faded(theme, &candidate.detail) }
        })
        .collect();
    let beside_a_note = rows.saturating_sub(1);
    let last_seen = (palette.selected + 1).max(beside_a_note);
    let more =
        (picks.len() > rows && last_seen < picks.len()).then(|| note(theme.muted, &format!("↓ {} more", picks.len() - last_seen), room));
    let under = app.finished_status(palette).map(|status| status_line(app, status, room)).or(more).filter(|_| rows > 1);
    let shown = if under.is_some() { beside_a_note } else { rows };
    let above = (palette.selected + 1).saturating_sub(shown);
    view::pick_lines(theme, &picks, palette.selected, room).into_iter().skip(above).take(shown).chain(under).collect()
}

/// What the last row says of the search of merged and closed MRs.
fn status_line(app: &App, status: FinishedStatus, room: usize) -> Line<'static> {
    let muted = app.theme.muted;
    let (text, colour) = match status {
        FinishedStatus::Searching => (format!("{} searching merged and closed MRs", app.spinner()), muted),
        FinishedStatus::FewRequestsLeft => ("merged and closed MRs not searched: few requests left".to_owned(), muted),
        FinishedStatus::Nothing => ("no merged or closed MR found".to_owned(), muted),
        FinishedStatus::LeftOut => ("the merged and closed MRs found do not match the other terms".to_owned(), muted),
        FinishedStatus::Failed(reason) => {
            (format!("merged and closed MRs not all searched · {}", reason.replace('\n', " ")), app.theme.warn)
        }
    };
    note(colour, &text, room)
}

fn note(colour: Color, text: &str, room: usize) -> Line<'static> {
    Line::styled(format!("  {}", truncate(text, room)), Style::default().fg(colour))
}

fn footer(mode: Mode) -> &'static str {
    match mode {
        Mode::Mrs => "  ↑↓ pick · enter opens · > commands · esc",
        Mode::Sessions => "  ↑↓ pick · enter opens it · esc",
        Mode::Commands => "  ↑↓ pick · ↑ history · tab completes · esc",
    }
}

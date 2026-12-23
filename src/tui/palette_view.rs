//! The palette popup: the prompt with its mode, then MRs or sessions to pick, or the commands that
//! match what is typed.
use super::app::{App, FinishedStatus};
use super::palette::{Mode, Palette, Target, verbs_for};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use vtui::palette::MAX_SHOWN;
use vtui::palette::view::{self, Pick, Popup};
use vtui::text::truncate;

pub(crate) fn draw(f: &mut Frame<'_>, app: &App, palette: &Palette, area: Rect) {
    let theme = &app.theme;
    let (sign, what) = palette.mode.prompt();
    let title = format!("search · {what}");
    let prompt = view::prompt(theme, palette, sign, |input| app.completions_for(input));
    let popup = Popup { title: &title, prompt, footer: footer(palette.mode) };
    view::draw(f, theme, area, popup, |room| match palette.mode {
        Mode::Commands => view::verb_lines(theme, palette, &verbs_for(palette.input(), |act| app.offers_command(act)), room),
        Mode::Mrs | Mode::Sessions => list_lines(app, palette, room),
    });
}

fn list_lines(app: &App, palette: &Palette, room: usize) -> Vec<Line<'static>> {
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
    let under = app.finished_status(palette).map(|status| status_line(app, status, room));
    let rows = MAX_SHOWN - usize::from(under.is_some());
    let above = (palette.selected + 1).saturating_sub(rows);
    view::pick_lines(theme, &picks, palette.selected, room).into_iter().skip(above).take(rows).chain(under).collect()
}

/// What the last row says of the search of merged and closed MRs.
fn status_line(app: &App, status: FinishedStatus, room: usize) -> Line<'static> {
    let muted = app.theme.muted;
    let (text, colour) = match status {
        FinishedStatus::Searching => (format!("{} searching merged and closed MRs", app.spinner()), muted),
        FinishedStatus::FewRequestsLeft => ("merged and closed MRs not searched: few requests left".to_owned(), muted),
        FinishedStatus::Nothing => ("no merged or closed MR found".to_owned(), muted),
        FinishedStatus::Below => ("merged and closed MRs below: ↓".to_owned(), muted),
        FinishedStatus::Failed(reason) => {
            (format!("merged and closed MRs not all searched · {}", reason.replace('\n', " ")), app.theme.warn)
        }
    };
    Line::styled(format!("  {}", truncate(&text, room)), Style::default().fg(colour))
}

fn footer(mode: Mode) -> &'static str {
    match mode {
        Mode::Mrs => "  ↑↓ pick · enter opens · > commands · esc",
        Mode::Sessions => "  ↑↓ pick · enter opens it · esc",
        Mode::Commands => "  ↑↓ pick · ↑ history · tab completes · esc",
    }
}

//! The rows of the tracks' pages: what each one is, the step it acts on, and how the cursor finds it again.
use crate::track::{self, Stage, Step, StepId, Track, TrackId, TrackStep, Waiting, Who};

/// Where the cursor is, whatever row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowId {
    /// A whole track, whose section changes once it becomes mine.
    Track(TrackId),
    Waiting(TrackId, StepId),
    Startable(TrackId, StepId),
    Archive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackRow<'a> {
    /// A track of mine, as a card.
    Mine(&'a Track),
    /// A step that waits on me, under WAITS ON YOU.
    Waiting(Waiting<'a>),
    /// A step of my tracks nobody started, under CAN START.
    Startable(TrackStep<'a>),
    /// A track of somebody else, on one line under OTHERS.
    Other(&'a Track),
    /// The line that opens and closes the archive.
    Archive { count: usize, is_open: bool },
    /// A track the reader put away, on one line under the open archive.
    Archived(&'a Track),
}

/// The rows of all tracks, section after section, each in the order of `tracks` or the most pressing step first.
pub(super) fn rows_of(tracks: &[Track], is_archive_open: bool) -> Vec<TrackRow<'_>> {
    let (archived, shown): (Vec<&Track>, Vec<&Track>) = tracks.iter().partition(|track| track.is_archived());
    let (mine, others): (Vec<&Track>, Vec<&Track>) = shown.into_iter().partition(|track| track.is_mine);
    let waiting = track::waits_on_me(tracks).into_iter().map(TrackRow::Waiting);
    let startable = track::can_start(tracks).into_iter().map(TrackRow::Startable);
    let mine = mine.into_iter().map(TrackRow::Mine);
    let others = others.into_iter().map(TrackRow::Other);
    let archive = (!archived.is_empty()).then_some(TrackRow::Archive { count: archived.len(), is_open: is_archive_open });
    let archived = archived.into_iter().filter(|_| is_archive_open).map(TrackRow::Archived);
    mine.chain(waiting).chain(startable).chain(others).chain(archive).chain(archived).collect()
}

/// How far a step went and who holds it back, which its block says by its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepMark {
    Merged,
    Me,
    Others,
    CanStart,
    /// For a step it needs.
    Waits,
    Blocked,
}

impl RowId {
    pub(super) fn track(&self) -> Option<&TrackId> {
        match self {
            Self::Track(id) | Self::Waiting(id, _) | Self::Startable(id, _) => Some(id),
            Self::Archive => None,
        }
    }

    pub(super) fn step(&self) -> Option<&StepId> {
        match self {
            Self::Track(_) | Self::Archive => None,
            Self::Waiting(_, step) | Self::Startable(_, step) => Some(step),
        }
    }

    /// The same row in `track`, which its track `was` became.
    pub(super) fn in_track(&self, track: &Track, was: Option<&Track>) -> Self {
        let step_now = |id: &StepId| {
            let step = was.and_then(|was| was.steps.iter().find(|step| step.id == *id));
            step.and_then(|step| track.step_now(step)).map_or_else(|| id.clone(), |step| step.id.clone())
        };
        let id = track.id.clone();
        match self {
            Self::Track(_) => Self::Track(id),
            Self::Waiting(_, step) => Self::Waiting(id, step_now(step)),
            Self::Startable(_, step) => Self::Startable(id, step_now(step)),
            Self::Archive => Self::Archive,
        }
    }
}

impl StepMark {
    pub(crate) fn from_step(step: &Step) -> Self {
        match (step.turn.as_ref().map(|turn| &turn.who), step.stage) {
            (Some(Who::Me { .. }), _) => Self::Me,
            (Some(Who::Step { .. }), _) | (None, Stage::Waits) => Self::Waits,
            (Some(Who::People { .. } | Who::Pipeline | Who::Agent | Who::Nobody), _) | (None, Stage::Draft | Stage::InReview) => {
                Self::Others
            }
            (None, Stage::Merged) => Self::Merged,
            (None, Stage::CanStart) => Self::CanStart,
            (None, Stage::Blocked) => Self::Blocked,
        }
    }
}

impl<'a> TrackRow<'a> {
    pub(super) fn id(self) -> RowId {
        match self {
            Self::Mine(track) | Self::Other(track) | Self::Archived(track) => RowId::Track(track.id.clone()),
            Self::Waiting(Waiting { track, step, .. }) => RowId::Waiting(track.id.clone(), step.id.clone()),
            Self::Startable(TrackStep { track, step }) => RowId::Startable(track.id.clone(), step.id.clone()),
            Self::Archive { .. } => RowId::Archive,
        }
    }

    pub(super) fn is_at(self, id: &RowId) -> bool {
        match (self, id) {
            (Self::Mine(track) | Self::Other(track) | Self::Archived(track), RowId::Track(id)) => track.id == *id,
            (Self::Waiting(waiting), RowId::Waiting(track, step)) => waiting.track.id == *track && waiting.step.id == *step,
            (Self::Startable(startable), RowId::Startable(track, step)) => startable.track.id == *track && startable.step.id == *step,
            (Self::Archive { .. }, id) => *id == RowId::Archive,
            (Self::Mine(_) | Self::Waiting(_) | Self::Startable(_) | Self::Other(_) | Self::Archived(_), _) => false,
        }
    }

    /// The step the row acts on: its own, else the one of the track that waits on me first, else its first open one.
    pub(super) fn step(self) -> Option<TrackStep<'a>> {
        match self {
            Self::Waiting(Waiting { track, step, .. }) | Self::Startable(TrackStep { track, step }) => Some(TrackStep { track, step }),
            Self::Mine(track) | Self::Other(track) | Self::Archived(track) => {
                let step = track.first_on_me().or_else(|| track.steps.iter().find(|step| step.turn.is_some()))?;
                Some(TrackStep { track, step })
            }
            Self::Archive { .. } => None,
        }
    }
}

impl TrackStep<'_> {
    /// What to tell whoever builds the step, while it has no MR, or parts left that nobody started.
    pub(super) fn brief(self) -> Option<String> {
        self.has_brief().then(|| self.track.brief(self.step)).flatten()
    }

    pub(super) fn has_brief(self) -> bool {
        (self.step.lacks_mr() || self.step.can_start()) && self.step.notes.is_some()
    }

    pub(super) fn why_no_mr(self) -> String {
        match self.step.stage {
            Stage::Merged => format!("{} is merged, and revu knows no MR of it", self.step.id),
            _ => format!("no MR on {} yet · y copies its brief", self.step.id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::TrackRow;
    use crate::forge::{FoundMr, MrState, Sections};
    use crate::people::People;
    use crate::tui::app::test_support::*;
    use crate::tui::app::track_fixtures::*;

    /// Each row as its kind and its first step.
    fn rows(app: &App) -> Vec<(&'static str, String)> {
        let named = |row: TrackRow<'_>| match row {
            TrackRow::Mine(track) => ("mine", track.steps[0].id.to_string()),
            TrackRow::Waiting(waiting) => ("waiting", waiting.step.id.to_string()),
            TrackRow::Startable(startable) => ("startable", startable.step.id.to_string()),
            TrackRow::Other(track) => ("other", track.steps[0].id.to_string()),
            TrackRow::Archive { count, .. } => ("archive", count.to_string()),
            TrackRow::Archived(track) => ("archived", track.steps[0].id.to_string()),
        };
        app.tracks.rows().into_iter().map(named).collect()
    }

    fn kinds(app: &App) -> Vec<&'static str> {
        let mut kinds: Vec<&str> = rows(app).into_iter().map(|(kind, _)| kind).collect();
        kinds.dedup();
        kinds
    }

    fn select_track(app: &mut App, first_step: &str) {
        let at = rows(app).iter().position(|(kind, id)| matches!(*kind, "mine" | "other") && id == first_step);
        app.tracks.select(at.unwrap());
    }

    /// The bulk export plan is mine; eight stacks are not, and one of them waits for my review.
    fn with_every_section() -> App {
        let mut app = on_plan();
        app.apply(queue_answer(
            Some("acme/widgets"),
            Sections {
                mine: app.sections.as_ref().unwrap().mine.clone(),
                to_review: three_tracks().to_review,
                open: [three_tracks().open, many_tracks("lea", 6).open].concat(),
                ..Sections::default()
            },
            false,
        ));
        app
    }

    #[test]
    fn my_tracks_come_first_and_those_of_others_last() {
        assert_eq!(kinds(&with_every_section()), ["mine", "waiting", "startable", "other"]);
        assert_eq!(kinds(&on_tracks(many_tracks("lea", 2))), ["other"], "a section with no row is not there");
    }

    #[test]
    fn the_keys_and_the_wheel_go_through_every_section_and_back() {
        for (width, height) in [(60, 16), (110, 20)] {
            let mut app = with_every_section();
            press(&mut app, "g");
            let last = app.tracks.rows().len() - 1;
            for down in [true, false] {
                for step in 1..=last {
                    if step % 2 == 0 {
                        press(&mut app, if down { "j" } else { "k" });
                    } else {
                        render(&mut app, width, height);
                        wheel(&mut app, down, 20, 8);
                    }
                    let here = if down { step } else { last - step };
                    render(&mut app, width, height);
                    assert_eq!(app.tracks.selected(), here);
                    assert!(app.drawn.list_rows.iter().any(|row| row.index == here), "row {here} is on screen at {width}");
                }
            }
        }
    }

    #[test]
    fn every_row_on_screen_takes_the_click_on_its_own_line() {
        let mut app = with_every_section();
        press(&mut app, "G");
        press_keys(&mut app, &[code(KeyCode::PageUp)]);
        render(&mut app, 60, 24);
        for row in app.drawn.list_rows.clone().into_iter().filter(|row| row.list == List::Tracks) {
            click(&mut app, (row.area.x + 4, row.area.y));
            assert_eq!(app.tracks.selected(), row.index);
        }
    }

    #[test]
    fn a_track_of_somebody_else_opens_on_its_page_and_esc_is_back_on_its_line() {
        let mut app = with_every_section();
        select_track(&mut app, "!1521");
        let row = app.tracks.selected();
        press_keys(&mut app, &[code(KeyCode::Enter)]);
        assert_eq!(app.tracks.page().unwrap().0.steps[0].id.to_string(), "!1521");
        press_keys(&mut app, &[code(KeyCode::Esc)]);
        assert_eq!((app.tracks.shows_one(), app.tracks.selected()), (false, row));
    }

    #[test]
    fn the_cursor_follows_a_track_that_becomes_mine() {
        let mut app = with_every_section();
        select_track(&mut app, "!1521");
        let mut sections = app.sections.clone().unwrap();
        sections.open.iter_mut().filter(|mr| mr.number >= 1521).for_each(|mr| mr.author = "nina".into());
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        assert_eq!(rows(&app)[app.tracks.selected()], ("mine", "!1521".to_owned()));
    }

    #[test]
    fn authors_read_as_the_reader_asked() {
        let named = |people: People| {
            let mut sections = many_tracks("omar.haddad", 1);
            sections.open.iter_mut().for_each(|mr| mr.author_name = "Omar Haddad".into());
            let mut app = on_tracks(sections);
            app.people = people;
            render(&mut app, 110, 12)
        };
        let line = |screen: String| screen.lines().find(|line| line.contains("0 of 2")).unwrap().to_owned();
        assert!(line(named(People::Handle)).contains("  omar  "));
        assert!(line(named(People::Name)).contains("Omar Haddad"));
        assert!(line(named(People::FirstName)).contains("  Omar  "));
    }

    #[test]
    fn a_long_author_name_is_cut_before_the_age_of_a_waiting_step() {
        let mut sections = three_tracks();
        for mr in sections.to_review.iter_mut().chain(&mut sections.open).filter(|mr| mr.author == "omar") {
            mr.author_name = "Bartholomew Featherstonehaugh the Third".into();
        }
        let mut app = on_tracks(sections);
        app.people = People::Name;
        for (width, shown) in [(110, "Bartholomew… · 1d"), (170, "+180 −31 · Bartholomew Fe… · 1d")] {
            let screen = render(&mut app, width, 40);
            assert!(screen.contains(shown), "{width}:\n{screen}");
        }
    }

    #[test]
    fn a_finished_track_says_how_long_it_still_shows_in_each_section() {
        for author in ["nina", "lea"] {
            let mut app = scoped_app();
            app.apply_all([memory_lands(), queue_lands(many_tracks(author, 1)), queue_lands(Sections::default())]);
            let found = many_tracks(author, 1).open.into_iter().map(|mr| FoundMr { mr, state: MrState::Merged }).collect();
            app.apply(Incoming::Unlisted { scope: Some("acme/widgets".into()), ask: 1, found });
            app.show_all_tracks();
            for width in [60, 110] {
                let screen = render(&mut app, width, 20);
                assert!(screen.contains("finished · 7 days left"), "{author} at {width}:\n{screen}");
            }
        }
    }

    #[test]
    fn a_finished_track_with_many_steps_keeps_its_words_whole() {
        let steps = || (1..=30).map(|at| stacked(100 + at, "nina", "feat: long", ("long", at), 3));
        let mut app = scoped_app();
        let open = Sections { mine: steps().collect(), ..Sections::default() };
        app.apply_all([memory_lands(), queue_lands(open), queue_lands(Sections::default())]);
        let found = steps().map(|mr| FoundMr { mr, state: MrState::Merged }).collect();
        app.apply(Incoming::Unlisted { scope: Some("acme/widgets".into()), ask: 1, found });
        app.show_all_tracks();
        let screen = render(&mut app, 110, 20);
        assert!(screen.contains("more") && screen.contains("finished · 7 days left"), "{screen}");
    }
}

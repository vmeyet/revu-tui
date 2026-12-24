//! The overviews of the tracks: read from the cache, and written by the agent, at most `MOST_RUNS` a day on this machine.
use super::Homes;
use crate::agent::{Agent, Stop};
use crate::blocking;
use crate::cache::{Cache, keys};
use crate::log::OrWarn as _;
use crate::track::{self, Overview, Overviews, Track};
use crate::track_store;
use anyhow::{Context as _, Result, bail};
use chrono::{NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// How many overviews every revu of this machine may ask for in a day.
const MOST_RUNS: u32 = 20;
/// How often a revu that waits for its turn looks again.
const TURN_EVERY: Duration = Duration::from_millis(200);
/// Where the agent runs: with nothing in it, there is nothing for it to pick up.
const EMPTY_FOLDER: &str = "overview";

/// The runs of one day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Runs {
    day: NaiveDate,
    count: u32,
}

#[derive(Clone)]
pub(in crate::tui) struct OverviewWriter {
    pub(super) homes: Arc<Homes>,
    /// What belongs to no host: the count of the day, and whose turn it is.
    pub(super) shared: Cache,
    pub(super) agent: Option<Agent>,
    /// `[tracks] ai`; `None` when it is off, and then what was written before does not show.
    pub(super) model: Option<String>,
}

impl OverviewWriter {
    /// Blocking.
    pub(in crate::tui) fn kept(&self) -> Overviews {
        track_store::overviews(&self.homes.cache, &self.homes.others, self.model.as_deref())
    }

    /// An overview of `track` as it stands: the one kept, else a new one. `None`, once logged, when there is none to have.
    /// Dropping it stops the agent.
    pub(in crate::tui) async fn write(&self, track: Track) -> Option<Overview> {
        let (writer, stop) = (self.clone(), Stop::default());
        let _stopped_with_this = stop.on_drop();
        let written = blocking::run(move || writer.write_blocking(&track, stop, Utc::now().date_naive())).await;
        written.inspect_err(|error| tracing::warn!("no overview of the track: {error:#}")).ok()
    }

    /// One run at a time on this machine: a revu that waited may find what it wants already written. Blocking.
    fn write_blocking(&self, track: &Track, stop: Stop, today: NaiveDate) -> Result<Overview> {
        let (agent, model) = self.agent.as_ref().zip(self.model.as_deref()).context("overviews are off")?;
        let _turn = self.turn(&stop)?;
        let (cache, others) = (&self.homes.cache, &self.homes.others);
        if let Some(kept) = track_store::overview(cache, others, track) {
            return Ok(kept);
        }
        let dir = self.shared.folder(EMPTY_FOLDER)?;
        self.count_run(today)?;
        let lines = agent.track_overview(track::overview_prompt(track), model, &dir, stop)?;
        let overview = Overview::new(track, &lines.track, &lines.steps, today).context("the overview is empty")?;
        track_store::save_overview(cache, others, &track.id, &overview).or_warn("keeping the overview of a track");
        Ok(overview)
    }

    fn turn(&self, stop: &Stop) -> Result<std::fs::File> {
        loop {
            if let Some(turn) = self.shared.try_lock(&keys::overview_turn())? {
                return Ok(turn);
            }
            if stop.is_asked() {
                bail!("revu stopped waiting for its turn");
            }
            std::thread::sleep(TURN_EVERY);
        }
    }

    /// Counted before the run, so one that fails counts too, and one that cannot be counted does not start.
    fn count_run(&self, today: NaiveDate) -> Result<()> {
        let runs: Runs = self.shared.read(&keys::overview_runs()).filter(|runs: &Runs| runs.day == today).unwrap_or_default();
        if runs.count >= MOST_RUNS {
            bail!("{MOST_RUNS} were asked for today already");
        }
        self.shared.write(&keys::overview_runs(), &Runs { day: today, count: runs.count + 1 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::tests::{Script, claude};
    use crate::track::Basis;
    use crate::track::fixture::{mr, stack_track, today};
    use crate::tui::app::{Action, Incoming};
    use crate::tui::backend::test_support::homes_in;

    const ANSWER: &str = r#"{"is_error": false, "structured_output": {"track": "Exports.", "steps": []}}"#;

    fn stack() -> Track {
        stack_track(vec![mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a")])
    }

    /// A revu whose caches are in `dir`, and the agent it asks.
    fn writer(dir: &std::path::Path, script: Script) -> (OverviewWriter, Arc<Script>) {
        let (agent, script) = claude(script, dir, false);
        let shared = Cache::in_dir(dir.join("shared"));
        (OverviewWriter { homes: homes_in(dir).into(), shared, agent: Some(agent), model: Some("haiku".into()) }, script)
    }

    #[test]
    fn a_track_that_did_not_change_is_written_once_whichever_revu_asks() {
        let dir = tempfile::tempdir().unwrap();
        let (first, script) = writer(dir.path(), Script::default().says("claude -p", ANSWER));
        let written = first.write_blocking(&stack(), Stop::default(), today()).unwrap();
        let (second, idle) = writer(dir.path(), Script::default());
        assert_eq!(second.write_blocking(&stack(), Stop::default(), today()).unwrap(), written);
        assert_eq!((script.calls().len(), idle.calls().len()), (1, 0));
        assert_eq!(script.calls()[0].input, Some(track::overview_prompt(&stack())));
        assert!(second.kept().has_current(&stack().id, &Basis::of(&stack())));
    }

    #[test]
    fn the_runs_of_a_day_are_counted_across_restarts_failed_ones_too() {
        let dir = tempfile::tempdir().unwrap();
        let ask = |day| {
            let (writer, script) = writer(dir.path(), Script::default().fails("claude -p", "offline"));
            assert!(writer.write_blocking(&stack(), Stop::default(), day).is_err());
            script.calls().len()
        };
        let asked: usize = (0..MOST_RUNS + 5).map(|_| ask(today())).sum();
        assert_eq!(asked, 20);
        assert_eq!(ask(today().succ_opt().unwrap()), 1, "a new day");
    }

    #[tokio::test]
    async fn the_agent_is_told_to_stop_once_nobody_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let (writer, script) = writer(dir.path(), Script::default().says("claude -p", ANSWER));
        writer.write(stack()).await.unwrap();
        assert!(script.calls()[0].stop.as_ref().is_some_and(Stop::is_asked), "the end of the wait, an early one too, asks for it");
    }

    #[tokio::test]
    async fn what_was_written_before_is_read_with_the_cached_queue_and_before_the_memory() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        let (writer, _) = writer(dir.path(), Script::default().says("claude -p", ANSWER));
        writer.write_blocking(&stack(), Stop::default(), today()).unwrap();
        let homes = crate::tui::backend::test_support::homes_on(&server, dir.path());
        let mut backend = crate::tui::backend::tests::backend(homes, crate::auth::HostOrigin::Named);
        backend.overviews.model = Some("haiku".into());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        crate::tui::actions::spawn(Action::LoadQueue { scope: None, from_cache: true }, &backend, tx);
        let mut read = None;
        while let Some(incoming) = rx.recv().await {
            match incoming {
                Incoming::Overviews(overviews) => read = Some(overviews),
                Incoming::TrackMemory { .. } => break,
                _ => {}
            }
        }
        assert!(read.is_some_and(|read| read.has_current(&stack().id, &Basis::of(&stack()))));
    }

    #[test]
    fn a_revu_that_quits_stops_waiting_for_its_turn() {
        let dir = tempfile::tempdir().unwrap();
        let (writer, script) = writer(dir.path(), Script::default());
        let _held = writer.shared.try_lock(&keys::overview_turn()).unwrap().unwrap();
        let stop = Stop::default();
        drop(stop.on_drop());
        assert!(writer.write_blocking(&stack(), stop, today()).is_err());
        assert_eq!(script.calls(), []);
    }

    #[test]
    fn switched_off_it_shows_nothing_it_kept_and_asks_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (on, _) = writer(dir.path(), Script::default().says("claude -p", ANSWER));
        on.write_blocking(&stack(), Stop::default(), today()).unwrap();
        let (off, script) = writer(dir.path(), Script::default());
        let off = OverviewWriter { model: None, ..off };
        assert_eq!(off.kept(), Overviews::default());
        assert!(off.write_blocking(&stack(), Stop::default(), today()).is_err());
        assert_eq!(script.calls(), []);
    }
}

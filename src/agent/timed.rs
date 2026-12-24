//! A program given a time to end in: past it, the program and whatever it started are stopped.
use crate::program::{AFTER_EXIT, Group};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How often a running program is checked for its end.
const CHECK_EVERY: Duration = Duration::from_millis(20);

/// Tells a running program to stop, from the task that waits for it: a run nobody waits for must not hold revu open.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stop {
    /// Shared by the task that waits and the thread that runs the program.
    is_asked: Arc<AtomicBool>,
}

impl PartialEq for Stop {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.is_asked, &other.is_asked)
    }
}

impl Eq for Stop {}

/// Asks for the stop once dropped.
#[cfg_attr(not(test), expect(dead_code, reason = "the overview of a track is the first run to stop"))]
pub(crate) struct StopOnDrop(Stop);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.is_asked.store(true, Ordering::Relaxed);
    }
}

impl Stop {
    #[cfg_attr(not(test), expect(dead_code, reason = "the overview of a track is the first run to stop"))]
    pub(crate) fn on_drop(&self) -> StopOnDrop {
        StopOnDrop(self.clone())
    }

    pub(crate) fn is_asked(&self) -> bool {
        self.is_asked.load(Ordering::Relaxed)
    }
}

/// What `command` printed once it ended, or `None` when it was stopped: still running after `limit`, or because `stop` was asked;
/// `input` is written on its stdin, which is empty without it.
pub(super) fn output_within(
    mut command: Command,
    input: Option<&str>,
    limit: Duration,
    stop: Option<&Stop>,
) -> std::io::Result<Option<Output>> {
    let stdin = if input.is_some() { Stdio::piped() } else { Stdio::null() };
    let mut child = command.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn()?;
    let mut group = Group::led_by(Some(child.id()));
    let fed = input.map(|input| feed(child.stdin.take(), input.to_owned()));
    let printed = drain(child.stdout.take());
    let complained = drain(child.stderr.take());
    let deadline = Instant::now() + limit;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline || stop.is_some_and(Stop::is_asked) {
            group.stop();
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(CHECK_EVERY);
    }
    let status = child.wait()?;
    let all_closed = || printed.is_finished() && complained.is_finished() && fed.as_ref().is_none_or(JoinHandle::is_finished);
    wait_for_pipes(all_closed, group)?;
    if let Some(fed) = fed {
        fed.join().map_err(|_panic| std::io::Error::other("writing the program's input panicked"))?;
    }
    Ok(Some(Output { status, stdout: drained(printed)?, stderr: drained(complained)? }))
}

/// `input` written on `pipe` from its own thread, so a program that prints before it reads all of it never waits on revu;
/// a program that stops reading early is its own business, and any other failed write is only logged.
fn feed(pipe: Option<impl Write + Send + 'static>, input: String) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let Some(mut pipe) = pipe else { return };
        if let Err(error) = pipe.write_all(input.as_bytes())
            && error.kind() != std::io::ErrorKind::BrokenPipe
        {
            tracing::warn!("writing the program's input failed: {error}");
        }
    })
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<std::io::Result<Vec<u8>>> {
    std::thread::spawn(move || {
        let mut bytes = vec![];
        if let Some(mut pipe) = pipe {
            pipe.read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    })
}

/// What a drain read; one that failed or panicked is an error, never an empty output passed off as the program's.
fn drained(drain: JoinHandle<std::io::Result<Vec<u8>>>) -> std::io::Result<Vec<u8>> {
    drain.join().map_err(|_panic| std::io::Error::other("reading the program's output panicked"))?
}

/// Once the program exited, its pipes get `AFTER_EXIT` to close; a child it left behind still holding them, such as
/// the `ssh` of a `git fetch` or a hook's background job, is stopped with the whole `group`. One that left the group
/// and still holds them after that is an error, so revu never waits on it.
fn wait_for_pipes(all_closed: impl Fn() -> bool, mut group: Group) -> std::io::Result<()> {
    if !closed_within(&all_closed, AFTER_EXIT) {
        group.stop();
    }
    group.release();
    if closed_within(&all_closed, AFTER_EXIT) {
        Ok(())
    } else {
        Err(std::io::Error::other("a program it started outside its process group kept its output open"))
    }
}

fn closed_within(all_closed: &impl Fn() -> bool, grace: Duration) -> bool {
    let deadline = Instant::now() + grace;
    while !all_closed() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(CHECK_EVERY);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_program_that_ends_in_time_gives_what_it_printed() {
        let output = output_within(sh("echo said; echo complained >&2; exit 3"), None, Duration::from_secs(5), None).unwrap().unwrap();
        assert_eq!((output.stdout.as_slice(), output.stderr.as_slice()), (&b"said\n"[..], &b"complained\n"[..]));
        assert_eq!(output.status.code(), Some(3));
    }

    #[test]
    fn the_input_reaches_the_program_on_its_stdin() {
        let output = output_within(sh("tr a-z A-Z"), Some("long diff"), Duration::from_secs(5), None).unwrap().unwrap();
        assert_eq!(output.stdout, b"LONG DIFF");
    }

    #[test]
    fn a_drain_that_fails_or_panics_is_an_error() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("pipe broke"))
            }
        }
        assert_eq!(drained(drain(Some(Broken))).unwrap_err().to_string(), "pipe broke");
        let panicked = std::thread::spawn(|| -> std::io::Result<Vec<u8>> { panic!("reader died") });
        assert_eq!(drained(panicked).unwrap_err().to_string(), "reading the program's output panicked");
        assert_eq!(drained(drain(None::<&[u8]>)).unwrap(), b"");
    }

    #[test]
    fn a_program_still_running_at_its_limit_is_stopped_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let started = Instant::now();
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
        assert!(output_within(sh(&script), None, Duration::from_millis(300), None).unwrap().is_none());
        assert!(started.elapsed() < Duration::from_secs(5), "it did not wait for the program: {:?}", started.elapsed());
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let is_alive = || Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().unwrap().success();
        let reaped_by = Instant::now() + Duration::from_secs(3);
        while is_alive() && Instant::now() < reaped_by {
            std::thread::sleep(CHECK_EVERY);
        }
        assert!(!is_alive(), "the program it started was stopped too");
    }

    #[test]
    fn a_program_nobody_waits_for_any_more_is_stopped_before_its_limit() {
        let (stop, started) = (Stop::default(), Instant::now());
        drop(stop.on_drop());
        assert!(output_within(sh("sleep 30"), None, Duration::from_secs(20), Some(&stop)).unwrap().is_none());
        assert!(started.elapsed() < Duration::from_secs(10), "it did not wait for the program: {:?}", started.elapsed());
    }

    #[test]
    fn a_program_that_leaves_a_child_holding_its_output_still_gives_what_it_printed() {
        let started = Instant::now();
        let output = output_within(sh("echo said; sleep 30 &"), None, Duration::from_secs(20), None).unwrap().unwrap();
        assert_eq!(output.stdout, b"said\n");
        assert!(started.elapsed() < Duration::from_secs(10), "it did not wait for the child: {:?}", started.elapsed());
    }

    #[test]
    fn a_child_that_left_the_group_holding_the_output_is_an_error_not_a_wait() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let script = format!("perl -MPOSIX -e 'setsid(); sleep 30' & echo $! > '{}'", pid_file.display());
        let started = Instant::now();
        let error = output_within(sh(&script), None, Duration::from_secs(20), None).unwrap_err();
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        Command::new("kill").args(["-9", pid.trim()]).status().unwrap();
        assert!(error.to_string().contains("kept its output open"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(10), "it did not wait for the child: {:?}", started.elapsed());
    }
}

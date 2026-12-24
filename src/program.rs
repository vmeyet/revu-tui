//! Running a command the user wrote in the config: split into words, never through a shell,
//! with a time limit and capped output, so a slow or loud program cannot hang revu.
use anyhow::{Context, Result, bail};
use std::pin::pin;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) const OUTPUT_CAP: u64 = 1024 * 1024;
const STDERR_CAP: u64 = 16 * 1024;

/// How long the pipes of a program that exited may stay open: a child it left behind holding them is stopped after that.
pub(crate) const AFTER_EXIT: Duration = Duration::from_millis(500);

/// Words a program printed, cleaned: the cause of an error that ends on them. `{:#}` shows them to the reader, and
/// `log::without_output` keeps them out of the log, as they may be words of a session or of an MR.
#[derive(Debug)]
pub(crate) struct ProgramOutput(String);

impl ProgramOutput {
    pub(crate) fn error(printed: &str) -> anyhow::Error {
        anyhow::Error::new(Self(crate::sanitize::text(printed).into_owned()))
    }
}

impl std::fmt::Display for ProgramOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProgramOutput {}

/// The process group of a program spawned with `process_group(0)`, so it and whatever it started stop together.
/// Dropping it stops the group, so a program abandoned on a timeout leaves nothing behind.
/// It is only stopped while its leader is unreaped or a member still holds the program's pipes: past that, the group id
/// can name a new process, so a group done with is released instead.
pub(crate) struct Group {
    leader: Option<libc::pid_t>,
}

impl Group {
    /// The group `child_id` leads, from the child's `id()`; `None` (already reaped) gives a group with nothing to stop.
    pub(crate) fn led_by(child_id: Option<u32>) -> Self {
        Self { leader: child_id.and_then(|id| libc::pid_t::try_from(id).ok()) }
    }

    /// Kills every process of the group; a second call does nothing.
    pub(crate) fn stop(&mut self) {
        let Some(leader) = self.leader.take() else { return };
        // SAFETY: `kill` only sends a signal, and takes no pointer.
        if unsafe { libc::kill(-leader, libc::SIGKILL) } != 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                tracing::warn!("stopping the process group {leader} failed: {error}");
            }
        }
    }

    /// Done with the group: what is left of it runs on, and dropping it stops nothing.
    pub(crate) fn release(mut self) {
        self.leader = None;
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Runs `command` with `input` on its stdin (nothing when `None`) and returns what it printed.
/// `what` names the command in errors (`ready command`, `share command`); a failure, a timeout or a
/// missing program is an error saying which and why. Output cut at the cap counts as success.
pub(crate) async fn run(command: &str, input: Option<&str>, what: &str, limit: Duration) -> Result<String> {
    let words = shell_words::split(command).with_context(|| format!("{what} `{command}` does not split into words"))?;
    let Some((program, args)) = words.split_first() else { bail!("the {what} is empty") };
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("{what}: cannot run `{program}`"))?;
    let group = Group::led_by(child.id());
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else { bail!("{what}: no output pipes") };
    let stdin = child.stdin.take();
    let run = async {
        let reading = async { tokio::join!(feed(stdin, input), read_capped(stdout, OUTPUT_CAP), read_capped(stderr, STDERR_CAP)) };
        let (status, (written, out, err)) = read_until_closed(child.wait(), reading, group).await;
        written?;
        anyhow::Ok((status?, out?, err?))
    };
    let (status, out, err) =
        tokio::time::timeout(limit, run).await.with_context(|| format!("{what} `{program}` took longer than {}s", limit.as_secs()))??;
    let cut_at_cap = out.len() as u64 == OUTPUT_CAP;
    if !status.success() && !cut_at_cap {
        let err = crate::sanitize::text(&String::from_utf8_lossy(&err)).into_owned();
        let why = err.lines().find(|l| !l.trim().is_empty()).map_or("no message", str::trim);
        bail!("{what} `{program}` failed: {why}");
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// What `reading` read and how the program `exited`. Once it has exited, a child it left behind holding the pipes
/// gets `AFTER_EXIT` before the whole `group` is stopped, which closes them. Dropped before the end, it stops the group.
async fn read_until_closed<T>(
    exited: impl Future<Output = std::io::Result<ExitStatus>>,
    reading: impl Future<Output = T>,
    mut group: Group,
) -> (std::io::Result<ExitStatus>, T) {
    let (mut exited, mut reading) = (pin!(exited), pin!(reading));
    let status = tokio::select! {
        read = &mut reading => {
            let status = exited.await;
            group.release();
            return (status, read);
        }
        status = &mut exited => status,
    };
    let read = match tokio::time::timeout(AFTER_EXIT, &mut reading).await {
        Ok(read) => read,
        Err(_still_open) => {
            group.stop();
            reading.await
        }
    };
    group.release();
    (status, read)
}

/// Writes the input and closes stdin, so the program sees the end of it. A program that exits
/// without reading everything closes the pipe first: that is its choice, not an error.
async fn feed(stdin: Option<tokio::process::ChildStdin>, input: Option<&str>) -> std::io::Result<()> {
    let (Some(mut stdin), Some(input)) = (stdin, input) else { return Ok(()) };
    match stdin.write_all(input.as_bytes()).await {
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        other => other,
    }
}

/// Up to `cap` bytes, then the pipe closes: a command printing more gets a broken pipe and ends,
/// instead of blocking on a pipe nobody reads while the other one waits for it to finish.
async fn read_capped(pipe: impl tokio::io::AsyncRead + Unpin, cap: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.take(cap).read_to_end(&mut bytes).await?;
    Ok(bytes)
}

/// The command reads as words; checked when the config loads. `key` names it in the error.
pub(crate) fn check(command: &str, key: &str) -> Result<()> {
    let words = shell_words::split(command).with_context(|| format!("`{key}` does not split into words: {command}"))?;
    if words.is_empty() {
        bail!("`{key}` is empty");
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A script in a temp dir, and the command that runs it.
    pub(crate) fn script(body: &str) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("program.sh");
        std::fs::write(&path, format!("{body}\n")).unwrap();
        // Handing the file to `sh` rather than exec'ing it: on Linux a test running beside this one can fork while
        // the write is still open, and exec then fails with "Text file busy".
        let command = format!("/bin/sh {}", shell_words::quote(&path.to_string_lossy()));
        (dir, command)
    }

    #[tokio::test]
    async fn the_input_reaches_stdin_whole() {
        let (_dir, echo) = script("cat");
        let message = "[!42 charge cards](https://gitlab.com/acme/widgets/-/merge_requests/42)\n_needs a second look_\n";
        assert_eq!(run(&echo, Some(message), "share command", Duration::from_secs(5)).await.unwrap(), message);
    }

    #[tokio::test]
    async fn a_program_that_ignores_its_input_still_succeeds() {
        let (_dir, quiet) = script("echo done");
        let big = "x".repeat(200_000);
        assert_eq!(run(&quiet, Some(&big), "share command", Duration::from_secs(5)).await.unwrap(), "done\n");
    }

    #[tokio::test]
    async fn errors_name_the_command_kind() {
        let (_dir, failing) = script("cat >/dev/null\necho 'channel not found' >&2\nexit 1");
        let err = run(&failing, Some("hi"), "share command", Duration::from_secs(5)).await.unwrap_err().to_string();
        assert!(err.starts_with("share command") && err.contains("channel not found"), "{err}");
    }

    #[tokio::test]
    async fn an_error_reaches_revu_without_terminal_escapes() {
        let (_dir, failing) = script("printf 'channel \\033]52;c;aGk=\\007not found\\n' >&2\nexit 1");
        let err = run(&failing, None, "share command", Duration::from_secs(5)).await.unwrap_err().to_string();
        assert!(err.contains("not found") && !err.contains(['\u{1b}', '\u{7}']), "{err:?}");
    }

    #[tokio::test]
    async fn a_program_that_leaves_a_child_holding_its_output_still_returns_what_it_printed() {
        let (_dir, forking) = script("echo done\nsleep 30 &");
        assert_eq!(run(&forking, None, "ready command", Duration::from_secs(20)).await.unwrap(), "done\n");
    }

    #[tokio::test]
    async fn a_slow_program_is_stopped_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let (_script_dir, slow) = script(&format!("sleep 30 &\necho $! > '{}'\nwait", pid_file.display()));
        let err = run(&slow, None, "ready command", Duration::from_secs(1)).await.unwrap_err().to_string();
        assert!(err.contains("took longer than 1s"), "{err}");
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let is_alive = || std::process::Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().unwrap().success();
        let reaped_by = std::time::Instant::now() + Duration::from_secs(3);
        while is_alive() && std::time::Instant::now() < reaped_by {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!is_alive(), "the program it started was stopped too");
    }
}

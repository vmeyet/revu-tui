use super::store::{SecretStore, plain};
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::io::{ErrorKind, Write};
use std::process::{Command, Output, Stdio};

/// The Secret Service (GNOME Keyring, KWallet) through libsecret's `secret-tool`.
/// The service and the account go in argv, which hold nothing secret, after `--` so neither reads as an
/// option; the secret goes in on stdin, never through the terminal, and comes back on a pipe.
pub(crate) struct SecretTool {
    service: String,
}

const PROGRAM: &str = "secret-tool";

/// `secret-tool store` keeps the first 8 KiB of its input and drops the rest without failing.
const MAX_SECRET: usize = 8192;

/// A server or a container runs no Secret Service: the token variables still work there.
const NO_SECRET_SERVICE: &str = "with no Secret Service running, set the token variable instead, such as GITLAB_TOKEN or GITHUB_TOKEN";

impl SecretTool {
    pub(super) fn new(service: &str) -> Self {
        Self { service: service.to_owned() }
    }

    fn command(&self, args: &[&str], account: &str) -> Result<Command> {
        let mut command = Command::new(PROGRAM);
        command.args(args).args(["--", "service", &self.service, "account", plain(account)?]);
        Ok(command)
    }

    fn run(&self, args: &[&str], account: &str, input: Option<&str>) -> Result<Option<Vec<u8>>> {
        let mut command = self.command(args, account)?;
        let stdin = if input.is_some() { Stdio::piped() } else { Stdio::null() };
        let mut child = command.stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(not_started)?;
        let written = match (input, child.stdin.take()) {
            (Some(input), Some(mut stdin)) => stdin.write_all(input.as_bytes()),
            _ => Ok(()),
        };
        let found = stdout_or_missing(child.wait_with_output().context("running secret-tool")?)?;
        written.context("writing to secret-tool")?;
        Ok(found)
    }
}

impl SecretStore for SecretTool {
    fn get(&self, account: &str) -> Result<Option<String>> {
        // No trim: `secret-tool` ends the secret with a newline only on a terminal.
        let secret = self.run(&["lookup"], account, None)?;
        Ok(secret.map(String::from_utf8).transpose()?)
    }

    /// `search` without `--unlock` never asks to unlock a collection; the secret of an unlocked item still
    /// comes over the pipe, and is dropped, so a provider that confirms every read (KeePassXC) may ask.
    fn has(&self, account: &str) -> Result<bool> {
        Ok(self.run(&["search"], account, None)?.is_some_and(|listed| !listed.is_empty()))
    }

    /// An item with the same service and account is replaced, so a second login overwrites the first.
    fn set(&self, account: &str, secret: &str) -> Result<()> {
        ensure!(secret.len() < MAX_SECRET, "a secret of {} bytes is longer than the Secret Service keeps", secret.len());
        let label = format!("--label={} {account}", self.service);
        self.run(&["store", &label], account, Some(secret))?
            .with_context(|| format!("secret-tool store failed without a reason; {NO_SECRET_SERVICE}"))?;
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<()> {
        self.run(&["clear"], account, None)?;
        Ok(())
    }
}

/// `secret-tool` exits 1 and says nothing when no item matches; any other failure says why on stderr.
fn stdout_or_missing(output: Output) -> Result<Option<Vec<u8>>> {
    if output.status.success() {
        return Ok(Some(output.stdout));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() == Some(1) && stderr.trim().is_empty() {
        return Ok(None);
    }
    bail!("the Secret Service failed: {}; {NO_SECRET_SERVICE}", stderr.trim())
}

fn not_started(err: std::io::Error) -> anyhow::Error {
    if err.kind() == ErrorKind::NotFound {
        return anyhow!(
            "`secret-tool` not found: install libsecret-tools (Debian, Ubuntu) or libsecret, or set GITLAB_TOKEN or GITHUB_TOKEN"
        );
    }
    anyhow::Error::new(err).context("running secret-tool")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn exited(code: i32, stdout: &str, stderr: &str) -> Output {
        Output { status: ExitStatusExt::from_raw(code << 8), stdout: stdout.into(), stderr: stderr.into() }
    }

    #[test]
    fn the_service_and_the_account_come_after_the_end_of_options() {
        let command = SecretTool::new("revu").command(&["store", "--label=revu gitlab.com"], "gitlab.com").unwrap();
        let words: Vec<_> = command.get_args().map(|word| word.to_string_lossy().into_owned()).collect();
        assert_eq!(command.get_program(), PROGRAM);
        assert_eq!(words, ["store", "--label=revu gitlab.com", "--", "service", "revu", "account", "gitlab.com"]);
    }

    #[test]
    fn an_account_with_a_space_is_refused_before_secret_tool_runs() {
        let err = SecretTool::new("revu").set("gitlab.com --all", "glpat-xxxx").unwrap_err().to_string();
        assert!(err.starts_with("not a keychain account name"), "{err}");
    }

    #[test]
    fn a_silent_exit_1_is_no_item() {
        assert_eq!(stdout_or_missing(exited(1, "", "")).unwrap(), None);
    }

    #[test]
    fn a_success_gives_back_what_secret_tool_printed() {
        assert_eq!(stdout_or_missing(exited(0, "glpat-xxxx", "")).unwrap().as_deref(), Some(b"glpat-xxxx".as_slice()));
    }

    #[test]
    fn a_failure_says_why_and_points_to_the_token_variables() {
        let said = "secret-tool: Cannot autolaunch D-Bus without X11 $DISPLAY";
        let err = stdout_or_missing(exited(1, "", said)).unwrap_err().to_string();
        assert!(err.contains(said) && err.contains("GITLAB_TOKEN"), "{err}");
    }

    #[test]
    fn a_secret_secret_tool_would_cut_is_refused() {
        let err = SecretTool::new("revu").set("typesafe", &"x".repeat(MAX_SECRET)).unwrap_err().to_string();
        assert!(err.contains("longer than the Secret Service keeps"), "{err}");
    }

    #[test]
    #[ignore = "touches the real Secret Service"]
    fn secret_tool_round_trip() {
        crate::auth::store::assert_round_trip(&SecretTool::new("revu-test"));
    }
}

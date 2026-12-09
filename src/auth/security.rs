use super::store::{SecretStore, plain};
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::process::{Command, Stdio};

/// macOS keychain through `/usr/bin/security`.
/// Reads and deletes name the service and account in argv, which hold nothing secret; the secret
/// comes back on a pipe. Writes go through `security -i`, so the secret never shows in argv.
/// Items are owned by Apple's signed binary, so a rebuilt CLI never triggers an ACL prompt.
pub(crate) struct SecurityCli {
    service: String,
}

const NOT_FOUND: i32 = 44;

impl SecurityCli {
    pub(crate) fn new(service: &str) -> Self {
        Self { service: service.to_owned() }
    }

    fn command(&self, verb: &str, account: &str) -> Command {
        let mut cmd = Command::new("/usr/bin/security");
        cmd.arg(verb).arg("-a").arg(account).arg("-s").arg(&self.service);
        cmd
    }
}

impl SecretStore for SecurityCli {
    fn get(&self, account: &str) -> Result<Option<String>> {
        let output = self.command("find-generic-password", account).arg("-w").output().context("running security")?;
        if output.status.code() == Some(NOT_FOUND) {
            return Ok(None);
        }
        if !output.status.success() {
            bail!("keychain read failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        }
        Ok(Some(String::from_utf8(output.stdout)?.trim_end().to_owned()))
    }

    /// Without `-w` or `-g`, `security` prints the item's attributes only: the secret is not read, so no unlock is asked.
    fn has(&self, account: &str) -> Result<bool> {
        let output = self.command("find-generic-password", account).output().context("running security")?;
        match output.status.code() {
            Some(0) => Ok(true),
            Some(NOT_FOUND) => Ok(false),
            _ => bail!("keychain lookup failed: {}", String::from_utf8_lossy(&output.stderr).trim()),
        }
    }

    /// Written through `security -i` with hex data: the secret never appears in argv,
    /// and unlike a bare `-w` it is never read from the terminal.
    fn set(&self, account: &str, secret: &str) -> Result<()> {
        let line = format!("add-generic-password -a {} -s {} -U -X {}\n", plain(account)?, self.service, hex(secret));
        let mut child = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("running security")?;
        child.stdin.take().context("security took no input")?.write_all(line.as_bytes())?;
        let output = child.wait_with_output()?;
        if !output.status.success() {
            bail!("keychain write failed: {}", String::from_utf8_lossy(&output.stderr).trim());
        }
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<()> {
        let output = self.command("delete-generic-password", account).output().context("running security")?;
        if output.status.success() || output.status.code() == Some(NOT_FOUND) {
            return Ok(());
        }
        bail!("keychain delete failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keychain_account_with_a_space_or_a_quote_is_refused_before_security_runs() {
        let err = SecurityCli::new("revu-test").set("gitlab.com -s other", "glpat-xxxx").unwrap_err().to_string();
        assert!(err.starts_with("not a keychain account name"), "{err}");
    }

    #[test]
    fn hex_encodes_bytes() {
        assert_eq!(hex("A{\"}"), "417b227d");
    }

    #[test]
    #[ignore = "touches the real login keychain"]
    fn security_cli_round_trip() {
        crate::auth::store::assert_round_trip(&SecurityCli::new("revu-test"));
    }
}

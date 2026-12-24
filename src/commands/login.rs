use crate::auth::{self, Credentials, Env, SecretStore};
use crate::cache::{Cache, keys};
use crate::cli::LoginArgs;
use crate::config::Config;
use crate::forge::{Forge, Host, Kind};
use anyhow::{Context, Result, bail};
use std::io::{ErrorKind, IsTerminal, Read};
use std::process::Command;

/// Verifies a token and stores it in the keychain.
pub async fn run(args: LoginArgs, host_flag: Option<&str>, json: bool) -> Result<()> {
    let mut config = Config::load()?;
    let host = auth::pick_host(&Env::from_process(), &config, args.host.as_deref().or(host_flag), |_| true)?.name;
    let kind = Kind::for_host(host.as_str(), &config);
    let token = read_token(&args, host.as_str(), kind)?;
    let credentials = Credentials { host: host.clone(), token };
    let forge = Forge::connect(kind, &credentials)?;
    let me = forge.me().await.with_context(|| format!("token rejected: it needs the `{}` scope", scope(kind)))?;
    auth::keychain().set(host.as_str(), &credentials.token)?;
    remember(&mut config, host.as_str(), &me.username);
    config.save()?;
    if json {
        println!("{}", serde_json::json!({"host": host, "username": me.username}));
    } else {
        println!("logged in to {host} as {}", me.username);
        if args.from_glab || args.from_gh {
            println!("note: the forge's own CLI still keeps its copy of this token");
        }
    }
    Ok(())
}

/// The first host logged in becomes the default; every host remembers who I am there.
fn remember(config: &mut Config, host: &str, username: &str) {
    if config.host.is_none() {
        config.host = Some(host.to_owned());
    }
    config.set_username(host, username);
}

/// Forgets a host: keychain entry, cache, its MRs in the caches of the other hosts, then config. The config names the host to
/// log out of, so it goes last: after a failure, the same command goes on with the same host.
pub fn logout(host: Option<&str>) -> Result<()> {
    let mut config = Config::load()?;
    let host = auth::pick_host(&Env::default(), &config, host, |_| true)?.name;
    auth::keychain().delete(host.as_str())?;
    Cache::for_host(&host).clear()?;
    Cache::for_host(&Host::local()).clear()?;
    forget_in_other_caches(&Cache::of_every_host(), &host)?;
    if let Some(entry) = config.hosts.get_mut(host.as_str()) {
        entry.username = None;
    }
    if config.host.as_deref() == Some(host.as_str()) {
        config.host = None;
        config.username = None;
    }
    config.save()?;
    println!("logged out of {host}");
    Ok(())
}

/// Safe to run twice.
fn forget_in_other_caches(caches: &[Cache], host: &Host) -> Result<()> {
    crate::track_store::forget_host(caches, host)?;
    for cache in caches {
        cache.forget_host(host)?;
        cache.update_every_scope(keys::QUEUE_VIEW, |view: crate::tui::QueueView| view.without_host(host))?;
    }
    Ok(())
}

fn scope(kind: Kind) -> &'static str {
    match kind {
        Kind::GitLab | Kind::Local => "api",
        Kind::GitHub => "repo",
    }
}

fn read_token(args: &LoginArgs, host: &str, kind: Kind) -> Result<String> {
    let raw = if args.from_glab {
        glab_token(host)?
    } else if args.from_gh {
        gh_token(host)?
    } else if args.token.as_deref() == Some("-") {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        text
    } else if let Some(other) = &args.token {
        bail!("--token only accepts `-` (read from stdin), got {other:?}; a token in argv shows up in `ps`")
    } else {
        prompt(host, kind)?
    };
    let token = raw.trim().to_owned();
    if token.is_empty() {
        bail!("empty token");
    }
    Ok(token)
}

/// Runs a forge CLI, saying how to go on without it when it is not installed.
fn forge_cli(program: &str, args: &[&str], host: &str) -> Result<std::process::Output> {
    match Command::new(program).args(args).output() {
        Err(err) if err.kind() == ErrorKind::NotFound => {
            bail!(
                "{program} is not installed: install it and log in with it, or run `revu login {host}` to paste a token (`--token -` reads stdin)"
            )
        }
        other => other.with_context(|| format!("running {program}")),
    }
}

fn glab_token(host: &str) -> Result<String> {
    let output = forge_cli("glab", &["auth", "status", "--show-token", "--hostname", host], host)?;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    text.lines()
        .find_map(|line| line.split("Token found:").nth(1))
        .map(|token| token.trim().to_owned())
        .with_context(|| format!("glab holds no token for {host}: run `glab auth login --hostname {host}` first"))
}

fn gh_token(host: &str) -> Result<String> {
    let output = forge_cli("gh", &["auth", "token", "--hostname", host], host)?;
    if !output.status.success() {
        bail!("gh holds no token for {host}: run `gh auth login --hostname {host}` first");
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// Where to make a token, and the flag that borrows the forge CLI's one instead.
fn token_page(host: &str, kind: Kind) -> (String, &'static str) {
    match kind {
        Kind::GitLab | Kind::Local => (format!("https://{host}/-/user_settings/personal_access_tokens?scopes=api"), "--from-glab"),
        Kind::GitHub => (format!("https://{host}/settings/tokens"), "--from-gh"),
    }
}

fn prompt(host: &str, kind: Kind) -> Result<String> {
    let (page, borrow) = token_page(host, kind);
    if !std::io::stdin().is_terminal() {
        bail!("no terminal to prompt on: pipe the token with `--token -`, or use `{borrow}`");
    }
    eprintln!("Create a token with the `{}` scope at {page} (or run `revu login {borrow}`)", scope(kind));
    super::prompt::read_hidden("Token")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logging_out_of_a_host_leaves_its_name_in_no_file_of_the_other_caches() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        let mr = r#"{"host": "github.com", "project": "acme/widgets", "number": 5}"#;
        let files = [
            (keys::pins(None), format!("[{mr}]")),
            (keys::tracks(None), format!(r#"[{{"id": "github.com/acme/widgets!5", "members": [{{"mr": {mr}}}]}}]"#)),
            (keys::ready(None), r#"{"output": "https://github.com/acme/widgets/pull/5", "outside": []}"#.to_owned()),
            (keys::queue_view(None), r#"{"open_stacks": ["github.com/acme/widgets!5"]}"#.to_owned()),
            (keys::queue_view(Some(&"acme/widgets".into())), r#"{"open_stacks": ["github.com/acme/widgets!5""#.to_owned()),
        ];
        for (file, text) in &files {
            cache.write_bytes(file, text.as_bytes()).unwrap();
        }
        for _ in 0..2 {
            forget_in_other_caches(std::slice::from_ref(&cache), &"github.com".into()).unwrap();
            for file in std::fs::read_dir(dir.path()).unwrap() {
                let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
                assert!(!text.contains("github.com"), "{text}");
            }
        }
    }

    #[test]
    fn each_forge_names_its_scope_page_and_cli() {
        assert_eq!(token_page("github.com", Kind::GitHub), ("https://github.com/settings/tokens".into(), "--from-gh"));
        assert_eq!(token_page("gitlab.com", Kind::GitLab).1, "--from-glab");
        assert_eq!((scope(Kind::GitHub), scope(Kind::GitLab)), ("repo", "api"));
    }

    #[test]
    fn a_missing_cli_says_how_to_go_on_without_it() {
        let err = forge_cli("mr-no-such-cli", &[], "github.com").unwrap_err().to_string();
        assert!(err.contains("not installed") && err.contains("revu login github.com") && err.contains("--token -"), "{err}");
    }

    #[test]
    fn the_first_login_sets_the_default_and_every_host_keeps_its_name() {
        let mut config = Config::default();
        remember(&mut config, "gitlab.com", "nina");
        remember(&mut config, "github.com", "nina-gh");
        assert_eq!(config.host.as_deref(), Some("gitlab.com"));
        assert_eq!(config.username_for("gitlab.com").as_deref(), Some("nina"));
        assert_eq!(config.username_for("github.com").as_deref(), Some("nina-gh"));
    }
}

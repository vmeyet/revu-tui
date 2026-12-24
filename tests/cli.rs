//! End-to-end runs of the `revu` binary: arguments, help and failures that need no network.
#![cfg(test)]
use assert_cmd::Command;
use assert_cmd::cargo::CommandCargoExt as _;
use predicates::prelude::*;

fn revu() -> Command {
    Command::from_std(revu_process())
}

/// The binary in a throwaway home, so no run reads or moves the real config, cache or tokens.
fn revu_process() -> std::process::Command {
    let home = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut cmd = std::process::Command::cargo_bin("revu").unwrap();
    cmd.env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("GITLAB_TOKEN")
        .env_remove("GITLAB_HOST")
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_TOKEN");
    cmd
}

#[test]
fn help_lists_the_subcommands() {
    revu().arg("--help").assert().success().stdout(predicate::str::contains("login")).stdout(predicate::str::contains("whoami"));
}

#[test]
fn version_carries_the_commit() {
    revu().arg("--version").assert().success().stdout(predicate::str::is_match(r"revu \d+\.\d+\.\d+ \(\w+\)").unwrap());
}

#[test]
fn whoami_with_a_bad_env_token_fails_before_any_prompt() {
    revu()
        .args(["--host", "localhost:1", "whoami"])
        .env("GITLAB_TOKEN", "glpat-xxxx")
        .assert()
        .failure()
        .stderr(predicate::str::contains("✗"));
}

#[test]
fn login_refuses_a_token_in_argv() {
    revu().args(["login", "--token", "glpat-xxxx"]).assert().failure().stderr(predicate::str::contains("ps"));
}

#[test]
fn local_outside_a_repository_says_so_without_asking_for_a_login() {
    let outside = tempfile::tempdir().unwrap();
    revu().arg("local").current_dir(outside.path()).assert().failure().stderr(predicate::str::contains("not a git repository"));
}

/// Deletes a keychain entry that does not exist, in whatever keychain `security` finds.
#[test]
#[ignore = "touches the login keychain"]
fn logout_also_wipes_what_local_diffs_and_the_tracks_of_another_host_kept() {
    let cache = tempfile::tempdir().unwrap();
    let state = cache.path().join("local/mr/local+widgets/7/state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(&state, "{}").unwrap();
    let tracks = cache.path().join("gitlab.com/tracks.json");
    std::fs::create_dir_all(tracks.parent().unwrap()).unwrap();
    let member = r#"{"mr": {"host": "gl.acme.test", "project": "acme/widgets", "number": 5}}"#;
    std::fs::write(&tracks, format!(r#"[{{"id": "gl.acme.test/acme/widgets!5", "members": [{member}]}}]"#)).unwrap();
    revu().args(["logout", "gl.acme.test"]).env("REVU_CACHE_DIR", cache.path()).assert().success();
    assert!(!state.exists());
    assert_eq!(std::fs::read_to_string(&tracks).unwrap(), "[]");
}

#[test]
fn completions_render_for_zsh() {
    revu().args(["completions", "zsh"]).assert().success().stdout(predicate::str::contains("_revu"));
}

#[test]
fn list_help_mentions_the_cached_flag() {
    revu().args(["list", "--help"]).assert().success().stdout(predicate::str::contains("--cached"));
}

#[test]
fn tracks_read_the_same_cached_queue_as_list() {
    let cache = tempfile::tempdir().unwrap();
    revu()
        .args(["--host", "localhost:1", "--all", "tracks", "--cached"])
        .env("REVU_CACHE_DIR", cache.path())
        .env("GITLAB_TOKEN", "glpat-xxxx")
        .assert()
        .failure()
        .stderr(predicate::str::contains("nothing cached yet"));
}

#[test]
fn tracks_whose_queue_fails_say_so_at_once_and_leave_no_agent_running() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (claude, pid) = (dir.path().join("claude"), dir.path().join("pid"));
    std::fs::write(&claude, format!("#!/bin/sh\necho $$ > '{}'\nexec sleep 60\n", pid.display())).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(dir.path().join("config/revu")).unwrap();
    std::fs::write(dir.path().join("config/revu/config.toml"), "[agent]\nenabled = true\n").unwrap();
    let started = std::time::Instant::now();
    revu()
        .args(["--host", "localhost:1", "--all", "tracks"])
        .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
        .env("XDG_CONFIG_HOME", dir.path().join("config"))
        .env("REVU_CACHE_DIR", dir.path().join("cache"))
        .env("GITLAB_TOKEN", "glpat-xxxx")
        .assert()
        .failure()
        .stderr(predicate::str::contains("the agents are not shown").not());
    assert!(started.elapsed() < std::time::Duration::from_secs(10), "it waited for the agents: {:?}", started.elapsed());
    if let Ok(pid) = std::fs::read_to_string(&pid) {
        let is_alive = std::process::Command::new("kill").args(["-0", pid.trim()]).output().unwrap().status.success();
        assert!(!is_alive, "the listing still runs");
    }
}

#[test]
fn show_rejects_a_reference_before_touching_the_network() {
    revu()
        .args(["--host", "localhost:1", "show", "nonsense"])
        .env("GITLAB_TOKEN", "glpat-xxxx")
        .assert()
        .failure()
        .stderr(predicate::str::contains("group/project!42"));
}

#[test]
fn write_commands_explain_themselves() {
    revu().args(["comment", "--help"]).assert().success().stdout(predicate::str::contains("--at"));
    revu().args(["approve", "--help"]).assert().success().stdout(predicate::str::contains("--undo"));
    revu().args(["ready", "--help"]).assert().success().stdout(predicate::str::contains("--undo"));
    revu().args(["publish", "--help"]).assert().success().stdout(predicate::str::contains("draft"));
}

#[test]
fn comment_needs_a_text() {
    revu().args(["--host", "localhost:1", "comment", "acme/widgets!42"]).env("GITLAB_TOKEN", "glpat-xxxx").assert().failure().code(2);
}

#[test]
fn update_help_mentions_force() {
    revu().args(["update", "--help"]).assert().success().stdout(predicate::str::contains("--force"));
}

#[test]
fn ai_login_refuses_a_key_in_argv() {
    revu().args(["ai", "login", "typesafe", "--token", "ts-key"]).assert().failure().stderr(predicate::str::contains("ps"));
}

#[test]
fn ai_status_names_the_provider_without_its_key() {
    revu()
        .args(["ai", "status"])
        .env("TYPESAFE_API_KEY", "ts-secret")
        .assert()
        .success()
        .stdout(predicate::str::contains("typesafe"))
        .stdout(predicate::str::contains("TYPESAFE_API_KEY"))
        .stdout(predicate::str::contains("ts-secret").not());
}

#[test]
fn merge_help_mentions_yes() {
    revu().args(["merge", "--help"]).assert().success().stdout(predicate::str::contains("--yes"));
}

#[test]
fn a_bare_number_outside_a_checkout_fails_before_the_tui() {
    revu()
        .args(["--host", "localhost:1", "42"])
        .current_dir(std::env::temp_dir())
        .env("GITLAB_TOKEN", "glpat-xxxx")
        .assert()
        .failure()
        .stderr(predicate::str::contains("group/project!42"));
}

#[test]
fn a_bad_reference_fails_before_the_screen_changes() {
    revu()
        .args(["--host", "localhost:1", "nonsense"])
        .env("GITLAB_TOKEN", "glpat-xxxx")
        .assert()
        .failure()
        .stderr(predicate::str::contains("group/project!42"));
}

#[test]
fn news_prints_every_version_newest_first() {
    let page = revu().arg("news").assert().success().get_output().stdout.clone();
    let page = String::from_utf8(page).unwrap();
    let (newer, older) = (page.find("0.6.0 · 2026-10-06").unwrap(), page.find("0.2.0 · 2026-09-30").unwrap());
    assert!(newer < older, "{page}");
    assert!(page.contains("  New\n  • "), "{page}");
}

#[test]
fn news_since_keeps_the_newer_versions_only() {
    revu()
        .args(["news", "--since", "0.5.0"])
        .assert()
        .success()
        .stdout(predicate::str::contains("0.6.0 · 2026-10-06").and(predicate::str::contains("0.5.0 · ").not()));
    revu().args(["news", "--since", "99.0.0"]).assert().success().stdout("Nothing new since 99.0.0.\n");
    revu().args(["news", "--since", "banana"]).assert().failure().code(2).stderr(predicate::str::contains("write it like 0.6.0"));
}

#[test]
fn news_as_json_lists_what_where_and_how() {
    let output = revu().args(["news", "--since", "0.5.0", "--json"]).assert().success().get_output().stdout.clone();
    let sections: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let release = sections.as_array().unwrap().iter().find(|s| s["version"] == "0.6.0").unwrap();
    assert_eq!(release["date"], "2026-10-06");
    let entry = &release["new"][0];
    assert!(entry["what"].is_string() && entry["where"].is_string() && entry["how"].is_string(), "{entry}");
    assert!(release["fixed"].is_array());
}

#[test]
fn json_to_a_reader_that_left_fails_without_a_panic() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = revu_process().args(["news", "--json"]).stdout(writer).output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("Broken pipe") && !stderr.contains("panicked"), "{stderr}");
}

#[test]
fn the_update_tail_prints_nothing_when_nothing_is_new() {
    revu().args(["news", "--after-update", "--since", "99.0.0"]).assert().success().stdout("");
    revu()
        .args(["news", "--after-update", "--since", "0.5.0"])
        .assert()
        .success()
        .stdout(predicate::str::starts_with("\nNew since 0.5.0\n").and(predicate::str::contains("revu news")));
}

#[test]
fn completions_know_the_news_command() {
    revu()
        .args(["completions", "zsh"])
        .assert()
        .success()
        .stdout(predicate::str::contains("news").and(predicate::str::contains("--since")));
}

#[test]
fn a_config_written_for_a_newer_revu_warns_once_and_the_command_runs() {
    let config = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(config.path().join("revu")).unwrap();
    std::fs::write(config.path().join("revu/config.toml"), "[tui]\nsparkles = true\n\n[sync.later]\nevery = 5\n").unwrap();
    let warned = predicate::str::contains("`tui.sparkles` is not a setting this revu knows; it is ignored")
        .and(predicate::str::contains("`sync` is not a setting"))
        .and(predicate::str::contains("config.toml"));
    revu().env("XDG_CONFIG_HOME", config.path()).arg("usage").assert().success().stderr(warned);
    revu().env("XDG_CONFIG_HOME", config.path()).arg("--version").assert().success().stderr("");
}

/// A checkout of `acme/widgets` on git.acme.test.
fn checkout_elsewhere() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for args in [&["init", "-q", "-b", "feat/checkout"][..], &["remote", "add", "origin", "https://git.acme.test/acme/widgets.git"]] {
        assert!(std::process::Command::new("git").current_dir(dir.path()).args(args).status().unwrap().success());
    }
    dir
}

/// A host that hangs up on whoever connects, and notes it first.
struct HangingUp {
    name: String,
    calls: std::sync::mpsc::Receiver<()>,
}

impl HangingUp {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind("localhost:0").unwrap();
        let name = format!("localhost:{}", listener.local_addr().unwrap().port());
        let (noted, calls) = std::sync::mpsc::channel();
        std::thread::spawn(move || listener.incoming().try_for_each(|_call| noted.send(())));
        Self { name, calls }
    }

    fn was_called(&self) -> bool {
        self.calls.try_recv().is_ok()
    }
}

#[test]
fn a_bare_number_in_a_checkout_of_another_host_is_refused_by_every_command_and_nothing_is_sent() {
    let (dir, host) = (checkout_elsewhere(), HangingUp::start());
    let config = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(config.path().join("revu")).unwrap();
    std::fs::write(config.path().join("revu/config.toml"), "[share]\ncommand = \"true\"\n").unwrap();
    let named = predicate::str::contains(format!("this checkout is on git.acme.test and revu asks {}", host.name));
    for command in [
        &["42"][..],
        &["show", "42"],
        &["diff", "!42"],
        &["comment", "42", "looks good"],
        &["approve", "42"],
        &["approve"],
        &["merge", "42", "--yes"],
        &["ready", "#42"],
        &["publish"],
        &["share", "42"],
    ] {
        let mut run = revu();
        run.env("XDG_CONFIG_HOME", config.path()).env("GITLAB_TOKEN", "glpat-xxxx");
        run.args(["--host", &host.name]).args(command).current_dir(dir.path());
        run.assert().failure().stderr(named.clone().and(predicate::str::contains("group/project!42")));
        assert!(!host.was_called(), "{command:?}");
    }
}

#[test]
fn a_bare_number_is_refused_when_gitlab_host_names_another_host_than_the_checkout() {
    let (dir, host) = (checkout_elsewhere(), HangingUp::start());
    let mut run = revu();
    run.args(["approve", "42"]).current_dir(dir.path()).env("GITLAB_HOST", &host.name).env("GITLAB_TOKEN", "glpat-xxxx");
    run.assert().failure().stderr(predicate::str::contains("drop --host and GITLAB_HOST"));
    assert!(!host.was_called());
}

#[test]
fn an_mr_named_in_full_is_asked_to_the_named_host_from_a_checkout_of_another() {
    let (dir, host) = (checkout_elsewhere(), HangingUp::start());
    let mut run = revu();
    run.args(["--host", &host.name, "show", "acme/widgets!42"]).current_dir(dir.path()).env("GITLAB_TOKEN", "glpat-xxxx");
    run.assert().failure().stderr(predicate::str::contains("this checkout is on").not());
    assert!(host.was_called());
}

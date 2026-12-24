//! How a merge request is named on the command line: `group/project!42`, `owner/repo#42`, `42`, `!42`
//! or `#42`, an MR or PR URL, or nothing.
use crate::auth::{HostOrigin, PickedHost};
use crate::forge::{Host, ProjectId, ProjectPath};
use crate::open::printed_text;
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProjectRef {
    Path(ProjectPath),
    Id(ProjectId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MrRef {
    pub(crate) project: ProjectRef,
    pub(crate) number: u64,
}

/// What the argument points at once parsed: an MR, or the open MR of a branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Mr(MrRef),
    Branch { project: ProjectPath, branch: String },
}

impl Target {
    /// `arg` as typed; the git checkout under `dir` fills in what the argument leaves out, and is refused when its origin
    /// is on another host than `asked`.
    pub(crate) fn from_arg(arg: Option<&str>, dir: &Path, asked: &PickedHost) -> Result<Self> {
        if let Some(text) = arg {
            return parse(text, || local_project(dir, asked)).map(Target::Mr);
        }
        let project = local_project(dir, asked)?.context("not in a checkout: name the MR as group/project!42 or owner/repo#42")?;
        let branch = current_branch(dir).context("no branch checked out")?;
        Ok(Target::Branch { project, branch })
    }
}

/// `local_project` is only asked for the bare `42`, `!42` and `#42` forms.
pub(crate) fn parse(text: &str, local_project: impl FnOnce() -> Result<Option<ProjectPath>>) -> Result<MrRef> {
    let text = text.trim();
    if is_url(text) {
        let link = MrLink::parse(text).with_context(|| format!("not a merge request URL: {text}"))?;
        return Ok(MrRef { project: ProjectRef::Path(link.project), number: link.number });
    }
    let (project, number) = text
        .rsplit_once(['!', '#'])
        .or_else(|| text.parse::<u64>().is_ok().then_some(("", text)))
        .with_context(|| format!("not an MR reference: {text} (try group/project!42 or owner/repo#42)"))?;
    let number: u64 = number.parse().with_context(|| format!("not an MR number: {number}"))?;
    let project = match project {
        "" => ProjectRef::Path(
            local_project()?.context("`42`, `!42` and `#42` need a checkout with an origin remote: name the MR as group/project!42")?,
        ),
        digits if digits.bytes().all(|b| b.is_ascii_digit()) => ProjectRef::Id(ProjectId(digits.parse()?)),
        path => ProjectRef::Path(ProjectPath::parse(path).with_context(|| format!("not a project path: {path}"))?),
    };
    Ok(MrRef { project, number })
}

pub(crate) fn is_url(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

/// The MR a web page shows, and the host that serves the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MrLink {
    pub(crate) host: Host,
    pub(crate) project: ProjectPath,
    pub(crate) number: u64,
}

impl MrLink {
    /// `https://host/group/sub/project/-/merge_requests/42[/diffs][#note_1]` or `https://host/owner/repo/pull/42[/files]`.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let url = Url::parse(text).ok()?;
        let (project, tail) = url.path().split_once("/-/merge_requests/").or_else(|| url.path().split_once("/pull/"))?;
        Some(Self {
            host: Host::of_url(&url)?,
            project: ProjectPath::parse(project.trim_matches('/'))?,
            number: tail.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?,
        })
    }
}

/// A link to an MR as two links to it are compared: the scheme, a trailing slash, GitLab's `/-/`, a query and letter case
/// do not count.
pub(crate) fn mr_page(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    path.trim_end_matches('/').replace("/-/", "/").to_ascii_lowercase()
}

/// `git@host:group/project.git` or `https://host/group/project(.git)` → `group/project`.
fn project_from_remote(url: &str) -> Option<ProjectPath> {
    let url = url.trim();
    let path = if let Some((_, rest)) = url.split_once("://") {
        rest.split_once('/')?.1
    } else if let Some((_, rest)) = url.split_once(':') {
        rest
    } else {
        return None;
    };
    let path = path.trim_matches('/').strip_suffix(".git").unwrap_or(path.trim_matches('/'));
    ProjectPath::parse(path)
}

/// The project of the checkout under `dir`, `None` without an origin on a host. Fails when that host is not the one
/// `asked`: the same path there is another project.
fn local_project(dir: &Path, asked: &PickedHost) -> Result<Option<ProjectPath>> {
    let Some(remote) = git(dir, ["remote", "get-url", "origin"]) else { return Ok(None) };
    if remote_host(&remote).is_none() {
        return Ok(None);
    }
    if asked.origin != HostOrigin::Checkout
        && let Some(other) = other_host(&remote, &asked.name, ssh_host_name)
    {
        bail!(
            "this checkout is on {other} and revu asks {}: name the MR in full, as group/project!42, or {}",
            asked.name,
            way_to_ask(&other, asked.origin)
        );
    }
    Ok(project_from_remote(&remote))
}

/// How to have revu ask `host`, the one of the checkout, when `origin` picked another.
fn way_to_ask(host: &str, origin: HostOrigin) -> String {
    if origin == HostOrigin::Named {
        "drop --host and GITLAB_HOST".to_owned()
    } else {
        format!("pass --host {host} if its web pages are there")
    }
}

/// The host of `remote` when it is not `asked`. revu asks over https, so only an https remote has a port to compare.
/// An ssh one may go through an alias, which `ssh_host_name` turns into the host it stands for, or the forge's `ssh.` host.
fn other_host(remote: &str, asked: &Host, ssh_host_name: impl Fn(&str) -> Option<String>) -> Option<String> {
    let written = remote_host(remote)?;
    let url = Url::parse(remote).ok();
    let is_asked = |name: &str| name.eq_ignore_ascii_case(without_port(asked.as_str()));
    match url {
        Some(url) if url.scheme() == "https" => {
            let host = Host::of_url(&url).map_or_else(|| written.to_owned(), |host| host.to_string());
            (!host.eq_ignore_ascii_case(asked.as_str())).then_some(host)
        }
        Some(url) if url.scheme() == "http" => {
            let host = url.host_str().unwrap_or(written);
            (!is_asked(host)).then(|| host.to_owned())
        }
        _ => {
            let serves_asked = |name: &str| is_asked(name) || is_asked(web_name(name));
            if serves_asked(written) {
                return None;
            }
            let real = ssh_host_name(written).unwrap_or_else(|| written.to_owned());
            (!serves_asked(&real)).then(|| web_name(&real).to_owned())
        }
    }
}

/// `ssh.github.com` and `altssh.gitlab.com` take ssh on port 443 for the host without that first part.
fn web_name(ssh_host: &str) -> &str {
    ssh_host.strip_prefix("altssh.").or_else(|| ssh_host.strip_prefix("ssh.")).unwrap_or(ssh_host)
}

/// The host `ssh` connects to for `name`, aliases of `~/.ssh/config` followed; it prints it and opens no
/// connection to it.
fn ssh_host_name(name: &str) -> Option<String> {
    if !is_plain_name(name) {
        return None;
    }
    host_name_in(&printed_text(Command::new("ssh").args(["-G", name]).output().ok()?)?)
}

/// Safe to hand to `ssh`: a name starting with `-` would read as an option, and the config may run commands on it.
fn is_plain_name(name: &str) -> bool {
    !name.starts_with('-') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// The `hostname` line of what `ssh -G` printed.
fn host_name_in(ssh_settings: &str) -> Option<String> {
    ssh_settings.lines().find_map(|line| line.strip_prefix("hostname ")).map(str::to_owned)
}

/// What the `origin` of a checkout names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Remote {
    pub(crate) host: String,
    project: Option<ProjectPath>,
}

impl Remote {
    pub(crate) fn of_checkout(dir: &Path) -> Option<Self> {
        let url = git(dir, ["remote", "get-url", "origin"])?;
        Some(Self { host: remote_host(&url)?.to_owned(), project: project_from_remote(&url) })
    }

    /// Its project, when it lives on `host`.
    pub(crate) fn project_on(&self, host: &Host) -> Option<ProjectPath> {
        self.project.clone().filter(|_| self.host == host.as_str())
    }
}

#[cfg(test)]
impl From<&str> for Remote {
    fn from(host: &str) -> Self {
        Self { host: host.to_owned(), project: None }
    }
}

/// `git@host:group/project.git`, `ssh://git@host:22/…` or `https://user@host/…` → `host`.
fn remote_host(url: &str) -> Option<&str> {
    let url = url.trim();
    let authority = match url.split_once("://") {
        Some((_, rest)) => rest.split('/').next()?,
        None => url.split_once(':')?.0,
    };
    let host = authority.rsplit('@').next()?;
    let host = without_port(host);
    (!host.is_empty()).then_some(host)
}

fn without_port(host: &str) -> &str {
    host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(name, _)| name)
}

fn current_branch(dir: &Path) -> Option<String> {
    git(dir, ["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD")
}

fn git<const N: usize>(dir: &Path, args: [&str; N]) -> Option<String> {
    printed_text(Command::new("git").arg("-C").arg(dir).args(args).output().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_links_to_one_mr_are_the_same_page() {
        let page = mr_page("https://gitlab.com/acme/widgets/-/merge_requests/42");
        for link in
            ["https://gitlab.com/Acme/Widgets/merge_requests/42/", "http://gitlab.com/acme/widgets/-/merge_requests/42?tab=x#note_1"]
        {
            assert_eq!(mr_page(link), page, "{link}");
        }
        assert_ne!(mr_page("https://gitlab.com/acme/widgets/-/merge_requests/421"), page);
    }

    #[test]
    fn every_written_form_parses() {
        let cases = [
            ("acme/widgets!42", ProjectRef::Path("acme/widgets".into()), 42),
            ("acme/sub/widgets!7", ProjectRef::Path("acme/sub/widgets".into()), 7),
            ("123!42", ProjectRef::Id(ProjectId(123)), 42),
            ("https://gitlab.com/acme/widgets/-/merge_requests/42", ProjectRef::Path("acme/widgets".into()), 42),
            ("https://gitlab.com/acme/sub/widgets/-/merge_requests/42/diffs#note_9", ProjectRef::Path("acme/sub/widgets".into()), 42),
            ("http://gl.example/acme/widgets/-/merge_requests/3?tab=1", ProjectRef::Path("acme/widgets".into()), 3),
            ("acme/widgets#42", ProjectRef::Path("acme/widgets".into()), 42),
            ("https://github.com/acme/widgets/pull/42", ProjectRef::Path("acme/widgets".into()), 42),
            ("https://github.com/acme/widgets/pull/42/files#diff-abc", ProjectRef::Path("acme/widgets".into()), 42),
        ];
        for (text, project, number) in cases {
            assert_eq!(parse(text, || Ok(None)).unwrap(), MrRef { project, number }, "{text}");
        }
    }

    #[test]
    fn a_link_names_the_host_that_serves_its_page() {
        let cases = [
            ("https://gitlab.com/acme/widgets/-/merge_requests/42", "gitlab.com"),
            ("https://GitHub.com/acme/widgets/pull/42", "github.com"),
            ("https://gl.example:8443/acme/widgets/-/merge_requests/42", "gl.example:8443"),
            ("https://gitlab.com@gl.example/acme/widgets/-/merge_requests/42", "gl.example"),
        ];
        for (text, host) in cases {
            assert_eq!(MrLink::parse(text).unwrap(), MrLink { host: host.into(), project: "acme/widgets".into(), number: 42 }, "{text}");
        }
    }

    #[test]
    fn a_checkout_gives_its_project_to_the_host_of_its_origin_alone() {
        let repo = crate::forge::local::tests::Repo::new();
        assert_eq!(Remote::of_checkout(&repo.path()), None, "with no origin");
        repo.git(&["remote", "add", "origin", "git@gitlab.com:acme/widgets.git"]);
        let remote = Remote::of_checkout(&repo.path()).unwrap();
        let on = |host: &str| remote.project_on(&host.into());
        assert_eq!((on("gitlab.com"), on("gl.acme.test")), (Some("acme/widgets".into()), None));
    }

    #[test]
    fn a_bare_number_uses_the_local_project() {
        assert_eq!(
            parse("!42", || Ok(Some("acme/widgets".into()))).unwrap(),
            MrRef { project: ProjectRef::Path("acme/widgets".into()), number: 42 }
        );
        assert!(parse("!42", || Ok(None)).unwrap_err().to_string().contains("origin remote"));
        assert!(parse("42", || Ok(None)).unwrap_err().to_string().contains("group/project!42"));
        assert_eq!(
            parse("42", || Ok(Some("acme/widgets".into()))).unwrap(),
            MrRef { project: ProjectRef::Path("acme/widgets".into()), number: 42 }
        );
        assert_eq!(
            parse("#42", || Ok(Some("acme/widgets".into()))).unwrap(),
            MrRef { project: ProjectRef::Path("acme/widgets".into()), number: 42 }
        );
    }

    #[test]
    fn garbage_says_what_a_reference_looks_like() {
        for text in [
            "nonsense",
            "acme/widgets!x",
            "https://gitlab.com/acme/widgets/-/issues/1",
            "https://github.com/acme/widgets/issues/1",
            "!",
            "#",
        ] {
            assert!(parse(text, || Ok(None)).is_err(), "{text}");
        }
        assert!(parse("nonsense", || Ok(None)).unwrap_err().to_string().contains("group/project!42"));
    }

    #[test]
    fn remotes_reduce_to_the_project_path() {
        let cases = [
            ("git@gitlab.com:acme/widgets.git", Some("acme/widgets")),
            ("ssh://git@gitlab.com/acme/sub/widgets.git", Some("acme/sub/widgets")),
            ("https://gitlab.com/acme/widgets", Some("acme/widgets")),
            ("https://oauth2:token@gitlab.com/acme/widgets.git", Some("acme/widgets")),
            ("git@github.com:acme/widgets.git", Some("acme/widgets")),
            ("https://github.com/acme/widgets.git", Some("acme/widgets")),
            ("/local/path", None),
        ];
        for (url, expected) in cases {
            assert_eq!(project_from_remote(url).as_ref().map(ProjectPath::as_str), expected, "{url}");
        }
    }

    #[test]
    fn remote_hosts_come_from_every_remote_shape() {
        for (url, host) in [
            ("git@gitlab.com:acme/widgets.git", Some("gitlab.com")),
            ("ssh://git@gitlab.acme.dev:2222/acme/widgets.git", Some("gitlab.acme.dev")),
            ("https://oauth2:tok@gitlab.com/acme/widgets", Some("gitlab.com")),
            ("https://gitlab.com/acme/widgets.git", Some("gitlab.com")),
            ("/local/path", None),
        ] {
            assert_eq!(remote_host(url), host, "{url}");
        }
    }

    /// A checkout on branch `feat/checkout`, its origin at `remote`.
    fn checkout_of(remote: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for args in [
            &["init", "-q", "-b", "feat/checkout"][..],
            &["-c", "user.name=nina", "-c", "user.email=nina@acme.test", "commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "start"],
            &["remote", "add", "origin", remote],
        ] {
            assert!(Command::new("git").arg("-C").arg(dir.path()).args(args).status().unwrap().success());
        }
        dir
    }

    fn picked(host: &str, origin: HostOrigin) -> PickedHost {
        PickedHost { name: host.into(), origin }
    }

    const ELSEWHERE: &str = "https://git.acme.test/acme/widgets.git";

    #[test]
    fn a_reference_without_its_project_is_refused_when_the_checkout_is_on_another_host() {
        let dir = checkout_of(ELSEWHERE);
        for arg in [Some("42"), Some("!42"), Some("#42"), None] {
            let refused = Target::from_arg(arg, dir.path(), &picked("gitlab.com", HostOrigin::Named)).unwrap_err().to_string();
            assert_eq!(
                refused,
                "this checkout is on git.acme.test and revu asks gitlab.com: name the MR in full, as group/project!42, or drop --host and GITLAB_HOST",
                "{arg:?}"
            );
        }
    }

    #[test]
    fn a_refusal_nobody_named_a_host_for_says_how_to_ask_the_host_of_the_checkout() {
        let dir = checkout_of(ELSEWHERE);
        for origin in [HostOrigin::Config, HostOrigin::Default] {
            let refused = Target::from_arg(Some("42"), dir.path(), &picked("gitlab.com", origin)).unwrap_err().to_string();
            assert!(refused.ends_with("or pass --host git.acme.test if its web pages are there"), "{refused}");
        }
    }

    #[test]
    fn a_reference_with_its_project_ignores_the_host_of_the_checkout() {
        let dir = checkout_of(ELSEWHERE);
        let target = Target::from_arg(Some("acme/widgets!42"), dir.path(), &picked("gitlab.com", HostOrigin::Named)).unwrap();
        assert_eq!(target, Target::Mr(MrRef { project: ProjectRef::Path("acme/widgets".into()), number: 42 }));
    }

    #[test]
    fn no_argument_names_the_branch_of_a_checkout_on_the_host_revu_asks() {
        let dir = checkout_of(ELSEWHERE);
        let target = Target::from_arg(None, dir.path(), &picked("git.acme.test", HostOrigin::Named)).unwrap();
        assert_eq!(target, Target::Branch { project: "acme/widgets".into(), branch: "feat/checkout".into() });
    }

    #[test]
    fn a_host_picked_from_the_checkout_is_never_refused_for_the_port_of_its_remote() {
        let dir = checkout_of("https://git.acme.test:8443/acme/widgets.git");
        assert!(Target::from_arg(Some("42"), dir.path(), &picked("git.acme.test", HostOrigin::Checkout)).is_ok());
    }

    #[test]
    fn a_checkout_without_an_origin_on_a_host_asks_for_the_full_name() {
        for dir in [tempfile::tempdir().unwrap(), checkout_of("file:///srv/acme/widgets.git")] {
            let refused = Target::from_arg(Some("42"), dir.path(), &picked("gitlab.com", HostOrigin::Named)).unwrap_err().to_string();
            assert!(refused.contains("need a checkout with an origin remote"), "{refused}");
        }
    }

    /// The host names of `~/.ssh/config` as these tests have it.
    fn ssh_config(name: &str) -> Option<String> {
        let aliases = [("work", "git.acme.test"), ("work-443", "altssh.git.acme.test"), ("other", "git.other.test")];
        aliases.into_iter().find(|(alias, _)| *alias == name).map(|(_, real)| real.to_owned())
    }

    fn elsewhere(remote: &str, asked: &str) -> Option<String> {
        other_host(remote, &asked.into(), ssh_config)
    }

    #[test]
    fn a_remote_of_the_host_revu_asks_is_recognised_in_every_shape() {
        for (remote, asked) in [
            ("https://git.acme.test/acme/widgets.git", "git.acme.test"),
            ("https://nina@Git.Acme.test:443/acme/widgets.git", "git.acme.TEST"),
            ("https://git.acme.test:8443/acme/widgets.git", "git.acme.test:8443"),
            ("http://git.acme.test:8080/acme/widgets.git", "git.acme.test"),
            ("git@Git.Acme.test:acme/widgets.git", "git.acme.test"),
            ("git@git.acme.test:acme/widgets.git", "git.acme.test:8443"),
            ("ssh://git@git.acme.test:2222/acme/widgets.git", "git.acme.test"),
        ] {
            assert_eq!(elsewhere(remote, asked), None, "{remote} and {asked}");
        }
    }

    #[test]
    fn an_ssh_alias_counts_as_the_host_it_stands_for() {
        assert_eq!(elsewhere("work:acme/widgets.git", "git.acme.test"), None);
        assert_eq!(elsewhere("git@work-443:acme/widgets.git", "git.acme.test"), None);
        assert_eq!(elsewhere("git@other:acme/widgets.git", "git.acme.test").as_deref(), Some("git.other.test"));
    }

    #[test]
    fn the_ssh_host_of_a_forge_counts_as_that_forge() {
        assert_eq!(elsewhere("ssh://git@ssh.github.com:443/acme/widgets.git", "github.com"), None);
        assert_eq!(elsewhere("ssh://git@altssh.gitlab.com:443/acme/widgets.git", "gitlab.com"), None);
        assert_eq!(elsewhere("ssh://git@ssh.github.com:443/acme/widgets.git", "gitlab.com").as_deref(), Some("github.com"));
    }

    #[test]
    fn an_ssh_alias_nothing_resolves_is_another_host() {
        let other = other_host("work:acme/widgets.git", &"git.acme.test".into(), |_| None);
        assert_eq!(other.as_deref(), Some("work"));
    }

    #[test]
    fn two_ports_of_one_name_are_two_https_hosts() {
        assert_eq!(elsewhere("https://git.acme.test:8443/acme/widgets.git", "git.acme.test").as_deref(), Some("git.acme.test:8443"));
        assert_eq!(elsewhere("https://git.acme.test/acme/widgets.git", "git.acme.test:8443").as_deref(), Some("git.acme.test"));
    }

    #[test]
    fn a_host_that_only_looks_alike_is_another_one() {
        for remote in [
            "https://git.acme.test@evil.test/acme/widgets",
            "git@git.acme.test.evil.test:acme/widgets",
            "https://ssh.git.acme.test/acme/widgets",
            "http://evil.test\\@git.acme.test/acme/widgets",
            "ssh://git@[::1]:22/acme/widgets",
        ] {
            assert!(elsewhere(remote, "git.acme.test").is_some(), "{remote}");
        }
    }

    #[test]
    fn a_name_that_reads_as_an_option_or_a_command_is_not_plain() {
        for name in ["-oProxyCommand=id", "-V", "a$(id)", "a`id`", "a;id", "a b"] {
            assert!(!is_plain_name(name), "{name}");
        }
    }

    #[test]
    fn an_alias_or_a_host_is_a_plain_name() {
        for name in ["work", "work_443", "git-ssh.acme.test"] {
            assert!(is_plain_name(name), "{name}");
        }
    }

    #[test]
    fn the_host_of_an_alias_is_read_from_the_settings_ssh_prints() {
        let printed = "host work\nuser git\nhostname git.acme.test\nport 22\nhostkeyalias other";
        assert_eq!(host_name_in(printed).as_deref(), Some("git.acme.test"));
    }
}

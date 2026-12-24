//! What every command opens first: the forge, the config, the cache and the checkout's project.
use crate::auth::{self, Credentials, Env, HostOrigin, Login, SecretStore, Source};
use crate::cache::Cache;
use crate::config::Config;
use crate::forge::{Forge, Host, Identities, Kind, Me, Mr, MrKey, NotFound, ProjectPath, Where, local};
use crate::log::OrWarn as _;
use crate::open::Checkout;
use anyhow::{Context as _, Result};
use serde::Serialize;
use std::io::Write as _;

/// Everything a command needs, opened once from the config, the environment and the keychain.
#[derive(Debug)]
pub struct Ctx {
    pub(crate) forge: Forge,
    pub(crate) credentials: Credentials,
    pub(crate) source: Source,
    pub(crate) host_origin: HostOrigin,
    pub(crate) config: Config,
    pub(crate) cache: Cache,
    pub(crate) json: bool,
    /// The project of the checkout the command runs in: the queue shows only it unless `--all`.
    pub(crate) project: Option<ProjectPath>,
    /// The project of the checkout, with `--all` too.
    pub(crate) project_here: Option<ProjectPath>,
}

/// How the command line asked revu to start, so the TUI opens the forge or the worktrees again the same way.
#[derive(Clone, Debug)]
pub(crate) struct Launch {
    /// `--host`.
    pub(crate) host: Option<String>,
    /// `--all`.
    pub(crate) all: bool,
    /// `revu local <target>`: what a local diff compares against.
    pub(crate) target: Option<String>,
}

impl Launch {
    /// The forge as `revu` opens it.
    pub(crate) fn forge(&self) -> Result<Ctx> {
        Ok(Ctx::open(self.host.as_deref(), false)?.everywhere(self.all))
    }

    /// The host `forge` opens and the project its queue shows, found without reading a token, so a local session can
    /// read that queue from the cache.
    pub(crate) fn forge_queue(&self, env: &Env, store: &dyn SecretStore, config: &Config) -> Result<ForgeQueue> {
        let host = auth::login_host(env, store, config, self.host.as_deref())?.name;
        let project = if self.all { None } else { env.project_on(&host) };
        Ok(ForgeQueue { kind: Kind::for_host(host.as_str(), config), host, project })
    }

    /// The repository of the current folder as `revu local` opens it, and the worktree revu runs in.
    pub(crate) async fn local(&self) -> Result<LocalHere> {
        let dir = std::env::current_dir().context("reading the current folder")?;
        let client = local::Client::open(&dir, self.target.as_deref()).await?;
        let here = client.here_key().await?;
        Ok(LocalHere { ctx: Ctx::local(client)?, here })
    }
}

/// Where `revu` reads its queue: the host and its forge, and the project of the checkout unless `--all`.
pub(crate) struct ForgeQueue {
    pub(crate) host: Host,
    pub(crate) kind: Kind,
    pub(crate) project: Option<ProjectPath>,
}

/// The repository revu runs in, opened as `revu local` does, and the worktree it runs in.
pub(crate) struct LocalHere {
    pub(crate) ctx: Ctx,
    pub(crate) here: MrKey,
}

impl Ctx {
    /// Reads the config, finds the token and the checkout's project.
    pub fn open(host: Option<&str>, json: bool) -> Result<Self> {
        let config = Config::load()?;
        let store = auth::keychain();
        let env = Env::from_process();
        let ctx = Self::build(&env, &store, config, host, json)?;
        let project_here = env.project_on(&ctx.credentials.host);
        Ok(Self { project: project_here.clone(), project_here, ..ctx })
    }

    /// The checkout revu runs in, when its origin lives on the host of this forge. Asks git: once a run is enough.
    pub(crate) fn checkout(&self) -> Option<Checkout> {
        Checkout::around(&std::env::current_dir().ok()?, self.project_here.clone()?)
    }

    /// `revu local`: no token, no other host, no Jev and nothing that only makes sense on a forge.
    fn local(client: local::Client) -> Result<Self> {
        let mut config = Config::load()?;
        config.host = None;
        config.hosts.clear();
        config.ai.typesafe.enabled = false;
        config.notify.enabled = false;
        config.queue.prefetch = 0;
        config.queue.rules.enabled = false;
        config.queue.ready.command = None;
        Ok(Self {
            forge: Forge::Local(client),
            credentials: Credentials { host: Host::local(), token: String::new() },
            source: Source::Env,
            host_origin: HostOrigin::Named,
            config,
            cache: Cache::for_host(&Host::local()),
            json: false,
            project: None,
            project_here: None,
        })
    }

    /// `--all`: every project, wherever the command runs.
    pub fn everywhere(self, all: bool) -> Self {
        if all { Self { project: None, ..self } } else { self }
    }

    /// `err` saying why this host was asked and how to ask another, when the forge did not find the MR.
    pub fn with_host_hint(&self, err: anyhow::Error) -> anyhow::Error {
        with_host_hint(self.host_origin, err)
    }

    pub(crate) fn build(env: &Env, store: &dyn SecretStore, config: Config, host: Option<&str>, json: bool) -> Result<Self> {
        let Login { credentials, source, host_origin } = auth::resolve(env, store, &config, host)?;
        let cache = Cache::for_host(&credentials.host);
        let forge = Forge::connect(Kind::for_host(credentials.host.as_str(), &config), &credentials)?;
        Ok(Self { forge, credentials, source, host_origin, config, cache, json, project: None, project_here: None })
    }
}

/// `err` in words the reader can act on when it is a `NotFound`: the host asked, why it was, and how to ask
/// another. A named host gets no such hint, and any other error passes through.
pub(crate) fn with_host_hint(origin: HostOrigin, err: anyhow::Error) -> anyhow::Error {
    let missing = match err.downcast::<NotFound>() {
        Ok(missing) => missing,
        Err(other) => return other,
    };
    let why = match origin {
        HostOrigin::Named => return anyhow::anyhow!("{missing}, or this token cannot see it"),
        HostOrigin::Checkout => "the host of this checkout",
        HostOrigin::Config => "the host in the config",
        HostOrigin::Default => "the default host",
    };
    anyhow::anyhow!("{missing} ({why}): pass --host to ask another forge")
}

/// Another host I am logged in to, ready for the queue to ask.
#[derive(Clone)]
pub(crate) struct Home {
    pub(crate) host: Host,
    pub(crate) forge: Forge,
    pub(crate) cache: Cache,
}

impl Home {
    fn connect(host: &Host, config: &Config, credentials: &Credentials) -> Result<Self> {
        let forge = Forge::connect(Kind::for_host(host.as_str(), config), credentials)?;
        Ok(Self { host: host.clone(), forge, cache: Cache::for_host(host) })
    }

    /// This host's queue across every project, each row tagged with the host.
    pub(crate) async fn queue(&self) -> Result<crate::forge::Queue> {
        let queue = self.forge.queue(None).await?.queue.on_host(&self.host);
        let (cache, saved) = (self.cache.clone(), queue.clone());
        crate::blocking::run(move || cache.write_entry(&crate::cache::keys::queue(None), &saved)).await.or_warn("caching the queue");
        Ok(queue)
    }

    pub(crate) fn cached(&self) -> Option<crate::forge::Queue> {
        crate::forge::Queue::cached(&self.cache, None, &Where::Other(self.host.clone()))
    }
}

/// The home of the other host `key` lives on, `None` for the one revu started with, whose forge is `main`, and for a
/// worktree when that forge is `revu local`'s.
/// A host revu cannot reach fails, as a pin or a cached row of a host whose login is gone: never another host,
/// whose forge and cache hold other MRs under the same names.
pub(crate) fn home_of<'a>(main: &Forge, others: &'a [Home], key: &MrKey) -> Result<Option<&'a Home>> {
    match &key.host {
        Where::Main => Ok(None),
        Where::Local if main.kind() == Kind::Local => Ok(None),
        Where::Local => anyhow::bail!("a worktree opens on `revu local` only"),
        Where::Other(host) => {
            let home = others.iter().find(|home| &home.host == host);
            home.map(Some).with_context(|| format!("not logged in to {host}: run `revu login {host}`"))
        }
    }
}

/// Each MR read on its own from the host it lives on, all at once, answers in the order of `keys`.
pub(crate) async fn fetch_each(main: &Forge, others: &[Home], keys: &[MrKey]) -> Vec<Result<Mr>> {
    let fetch = keys.iter().map(|key| async move { home_of(main, others, key)?.map_or(main, |home| &home.forge).mr(key).await });
    futures_util::future::join_all(fetch).await
}

impl Ctx {
    /// The hosts a merged queue names: this one and every other with a login.
    pub(crate) fn hosts(&self, others: &[Home]) -> crate::forge::Hosts {
        crate::forge::Hosts {
            main: (self.credentials.host.to_string(), self.forge.kind()),
            others: others.iter().map(|h| (h.host.to_string(), h.forge.kind())).collect(),
        }
    }

    /// Who the config says I am on each host: the hint held until a forge answers.
    pub(crate) fn identities(&self, others: &[Home]) -> Identities {
        let hint = |host: &Host| Me::from(self.config.username_for(host.as_str()).unwrap_or_default());
        others
            .iter()
            .fold(Identities::on_main(hint(&self.credentials.host)), |all, home| all.with_host(home.host.clone(), hint(&home.host)))
    }

    /// The other hosts the config remembers a login for, each with a token found for it.
    pub(crate) fn others(&self) -> Vec<Home> {
        let store = auth::keychain();
        others(&store, &self.config, &self.credentials.host)
    }
}

pub(crate) fn others(store: &dyn SecretStore, config: &Config, current: &Host) -> Vec<Home> {
    let mut hosts: Vec<&String> =
        config.host.iter().chain(config.hosts.keys()).filter(|h| !h.eq_ignore_ascii_case(current.as_str())).collect();
    hosts.sort();
    hosts.dedup();
    hosts
        .into_iter()
        .filter_map(|name| {
            let host = Host::named(name).inspect_err(|e| tracing::warn!("leaving out a configured host: {e:#}")).ok()?;
            // A configured host without a token is one not logged in to yet: nothing went wrong.
            let credentials = auth::resolve_extra(store, &host).ok()?;
            Home::connect(&host, config, &credentials).inspect_err(|e| tracing::warn!("leaving out {host}: {e:#}")).ok()
        })
        .collect()
}

/// Prints `value` as pretty JSON, what every command does under `--json`; fails when the reader of a pipe is gone.
pub(crate) fn emit<T: Serialize>(value: &T) -> Result<()> {
    writeln!(std::io::stdout(), "{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::MemoryStore;
    use crate::config::Host;

    #[test]
    fn the_current_host_is_left_out_of_the_others_whatever_its_case() {
        let store = MemoryStore::default();
        store.set("GitLab.com", "glpat-xxxx").unwrap();
        store.set("gl.acme.dev", "glpat-xxxx").unwrap();
        let config =
            Config { host: Some("GitLab.com".into()), hosts: [("gl.acme.dev".into(), Host::default())].into(), ..Config::default() };
        let hosts: Vec<String> = others(&store, &config, &"gitlab.com".into()).into_iter().map(|home| home.host.to_string()).collect();
        assert_eq!(hosts, ["gl.acme.dev"]);
    }

    #[test]
    fn a_configured_host_that_is_a_path_is_left_out_of_the_others() {
        let store = MemoryStore::default();
        store.set("gl.acme.dev", "glpat-xxxx").unwrap();
        let config =
            Config { hosts: [("../x".into(), Host::default()), ("gl.acme.dev".into(), Host::default())].into(), ..Config::default() };
        let hosts: Vec<String> = others(&store, &config, &"gitlab.com".into()).into_iter().map(|home| home.host.to_string()).collect();
        assert_eq!(hosts, ["gl.acme.dev"]);
    }

    fn main_forge() -> Forge {
        Forge::GitLab(crate::forge::gitlab::Client::new(&Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() }).unwrap())
    }

    #[test]
    fn an_mr_of_a_host_with_no_login_finds_no_home_rather_than_the_main_one() {
        let key = MrKey { host: Where::Other("gone.acme.test".into()), ..MrKey::new("acme/widgets", 42) };
        let error = home_of(&main_forge(), &[], &key).err().map(|e| e.to_string());
        assert_eq!(error.as_deref(), Some("not logged in to gone.acme.test: run `revu login gone.acme.test`"));
    }

    #[test]
    fn a_worktree_finds_no_home_on_a_forge() {
        let key = MrKey { host: Where::Local, ..MrKey::new("local/widgets", 7) };
        let error = home_of(&main_forge(), &[], &key).err().map(|e| e.to_string());
        assert_eq!(error.as_deref(), Some("a worktree opens on `revu local` only"));
    }
}

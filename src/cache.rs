//! Cached answers under `~/.cache/revu/<host>/`, one JSON file per key. The files hold MR
//! content, so directories are 0700 and files 0600; writes go through a temp name then a rename.
use crate::forge::{Host, MrKey, ProjectPath};
use crate::log::OrWarn as _;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;
/// Added to the name of a file `read` could not parse; nothing reads such a file back.
const UNREADABLE: &str = ".unreadable";

#[derive(Clone, Debug)]
pub(crate) struct Cache {
    dir: PathBuf,
}

/// The times the TUI stamps in the `state.json` of an MR.
#[derive(Deserialize)]
struct Stamps {
    #[serde(default)]
    opened_at: Option<DateTime<Utc>>,
    #[serde(default)]
    agent_read_at: Option<DateTime<Utc>>,
}

/// An MR the cache holds a folder for, and when anything in it was last written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) project: ProjectPath,
    pub(crate) number: u64,
    pub(crate) touched: SystemTime,
}

/// The kept MRs to drop: those the forge says are merged or closed, and any untouched for `idle`,
/// which also covers an MR on a project the forge could not answer for.
pub(crate) fn to_forget<'a>(kept: &'a [Kept], finished: &HashSet<(ProjectPath, u64)>, now: SystemTime, idle: Duration) -> Vec<&'a Kept> {
    let old = |k: &Kept| now.duration_since(k.touched).is_ok_and(|age| age > idle);
    kept.iter().filter(|k| finished.contains(&(k.project.clone(), k.number)) || old(k)).collect()
}

/// When anything under `path` was last written, looking one folder deep as the MR layout is.
fn newest_write(path: &Path) -> Option<SystemTime> {
    std::fs::read_dir(path)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if meta.is_dir() { newest_write(&entry.path()) } else { meta.modified().ok() }
        })
        .max()
}

/// A cached value and when it was fetched, so a stale view can say how stale.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry<T> {
    pub(crate) value: T,
    pub(crate) fetched_at: DateTime<Utc>,
}

impl<T> Entry<T> {
    pub(crate) fn now(value: T) -> Self {
        Self { value, fetched_at: Utc::now() }
    }

    pub(crate) fn age(&self, now: DateTime<Utc>) -> Duration {
        (now - self.fetched_at).to_std().unwrap_or(Duration::ZERO)
    }
}

impl Cache {
    pub(crate) fn for_host(host: &Host) -> Self {
        Self::in_dir(root().join(host.as_str()))
    }

    pub(crate) fn in_dir(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The cache root itself, for what belongs to no host.
    pub(crate) fn shared() -> Self {
        Self::in_dir(root())
    }

    /// The cache of every host with a folder under the root, those no longer logged in to too.
    pub(crate) fn of_every_host() -> Vec<Self> {
        Self::shared().host_caches()
    }

    fn host_caches(&self) -> Vec<Self> {
        let Ok(folders) = std::fs::read_dir(&self.dir) else { return vec![] };
        // `revu.log` beside them reads as a host name too.
        let folders = folders.filter_map(Result::ok).filter(|entry| entry.path().is_dir());
        let names = folders.filter_map(|folder| Host::parse(folder.file_name().to_str()?));
        names.map(|host| Self::in_dir(self.dir.join(host.as_str()))).collect()
    }

    /// A folder for files that are not JSON, created private on first use.
    pub(crate) fn folder(&self, name: &str) -> Result<PathBuf> {
        let path = self.dir.join(name);
        create_private_dirs(&self.dir, &path)?;
        Ok(path)
    }

    /// When the MR `key` was last loaded in the TUI, in front of the reader or not.
    pub(crate) fn last_opened(&self, key: &MrKey) -> Option<DateTime<Utc>> {
        self.read::<Stamps>(&keys::state(key))?.opened_at
    }

    /// When the reader last had the MR `key` on screen after its agent finished.
    pub(crate) fn agent_read_at(&self, key: &MrKey) -> Option<DateTime<Utc>> {
        self.read::<Stamps>(&keys::state(key))?.agent_read_at
    }

    /// Whether an entry is there, without reading it: a big diff is not parsed only to be dropped.
    pub(crate) fn has(&self, key: &str) -> bool {
        self.dir.join(key).is_file()
    }

    /// The scopes this cache holds the tracks of, or only the rows of tracks a revu started on another host keeps.
    pub(crate) fn scopes_of_tracks(&self) -> Vec<Option<ProjectPath>> {
        let Ok(files) = std::fs::read_dir(&self.dir) else { return vec![] };
        let projects = files.filter_map(Result::ok).filter_map(|file| keys::project_of_tracks(file.file_name().to_str()?));
        let every_project = (self.has(&keys::tracks(None)) || self.has(&keys::unlisted_mrs(None))).then_some(None);
        every_project.into_iter().chain(projects.map(Some)).collect()
    }

    /// Every MR this cache holds a folder for, with when anything in it was last written.
    pub(crate) fn kept_mrs(&self) -> Vec<Kept> {
        let mrs = self.dir.join("mr");
        let Ok(projects) = std::fs::read_dir(&mrs) else { return vec![] };
        let mut kept = vec![];
        for project in projects.filter_map(Result::ok) {
            let Some(path) = project.file_name().to_str().and_then(|slug| ProjectPath::parse(&slug.replace('+', "/"))) else { continue };
            let Ok(numbers) = std::fs::read_dir(project.path()) else { continue };
            for folder in numbers.filter_map(Result::ok) {
                let Some(number) = folder.file_name().to_str().and_then(|n| n.parse().ok()) else { continue };
                let touched = newest_write(&folder.path()).unwrap_or(SystemTime::UNIX_EPOCH);
                kept.push(Kept { project: path.clone(), number, touched });
            }
        }
        kept
    }

    /// Drops everything kept for one MR, unless something was written there since `kept` listed it: the reader
    /// opened it meanwhile, and a later prune decides again. A write landing between that check and the removal is
    /// still lost, a window of one folder read. A folder already gone is fine.
    pub(crate) fn forget_kept(&self, kept: &Kept) -> Result<()> {
        let path = self.dir.join(keys::mr_dir(&kept.project, kept.number));
        if newest_write(&path).is_some_and(|written| written > kept.touched) {
            return Ok(());
        }
        match std::fs::remove_dir_all(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| format!("removing {}", path.display())),
            _ => Ok(()),
        }
    }

    /// A missing or unreadable file is a miss; an unreadable one is logged and set aside so it cannot
    /// fail again, yet a revu that reads it can still get it back.
    pub(crate) fn read<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        let path = self.dir.join(key);
        let raw = std::fs::read(&path).ok()?;
        serde_json::from_slice(&raw).inspect_err(|e| set_aside(&path, e)).ok()
    }

    /// Drops the files set aside as unreadable and the marks of sessions read once untouched for `idle`, in every folder below;
    /// safe to run twice. The folder of the branches with no MR stays as long as one of them is worked on, so its marks go alone.
    pub(crate) fn forget_old_files(&self, now: SystemTime, idle: Duration) {
        let old = |path: &Path| {
            let touched = std::fs::metadata(path).and_then(|m| m.modified());
            touched.is_ok_and(|touched| now.duration_since(touched).is_ok_and(|age| age > idle))
        };
        let is_dropped_once_old = |name: &str| name.ends_with(UNREADABLE) || name.starts_with(keys::READ_SESSION);
        for path in files_below(&self.dir, &is_dropped_once_old).into_iter().filter(|path| old(path)) {
            remove_if_there(&path).or_warn("dropping an old cache file");
        }
    }

    /// Drops the pins on the MRs of `host`, which the reader logged out of, and every answer of the ready command: its text
    /// may link to them, and the next queue asks it again. Safe to run twice.
    pub(crate) fn forget_host(&self, host: &Host) -> Result<()> {
        let elsewhere = |pins: BTreeSet<MrKey>| pins.into_iter().filter(|mr| mr.host.other() != Some(host)).collect::<BTreeSet<_>>();
        self.update_every_scope(keys::PINS, elsewhere)?;
        self.files_named(keys::READY)?.iter().try_for_each(|file| remove_if_there(&self.dir.join(file)))
    }

    /// `update` on the file of `name` of each scope, then drops those set aside as unreadable: what they hold cannot be changed.
    pub(crate) fn update_every_scope<T>(&self, name: &str, change: impl Fn(T) -> T) -> Result<()>
    where
        T: Serialize + DeserializeOwned + Default,
    {
        for file in self.files_named(name)?.iter().filter(|file| file.strip_suffix(".json").is_some()) {
            self.update(file, &change)?;
        }
        self.forget_unreadable_of(name)
    }

    /// Drops the files of `name` set aside as unreadable, whatever their scope.
    pub(crate) fn forget_unreadable_of(&self, name: &str) -> Result<()> {
        let files = self.files_named(name)?;
        files.iter().filter(|file| file.ends_with(UNREADABLE)).try_for_each(|file| remove_if_there(&self.dir.join(file)))
    }

    /// The files of `name` right under this cache, one or more per scope: `pins.json`, `pins.acme+widgets.json.lock`.
    fn files_named(&self, name: &str) -> Result<Vec<String>> {
        let listed = match std::fs::read_dir(&self.dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            listed => listed.and_then(Iterator::collect::<std::io::Result<Vec<_>>>),
        };
        let listed = listed.with_context(|| format!("listing {}", self.dir.display()))?;
        let files = listed.into_iter().filter_map(|file| file.file_name().into_string().ok());
        Ok(files.filter(|file| file.strip_prefix(name).is_some_and(|rest| rest.starts_with('.'))).collect())
    }

    pub(crate) fn write<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<()> {
        self.write_bytes(key, &serde_json::to_vec(value)?)
    }

    /// Reads, changes and writes one entry while holding `<key>.lock`, so revu processes sharing
    /// the cache take turns and none loses another's change; a missing or broken entry starts from the default.
    pub(crate) fn update<T: Serialize + DeserializeOwned + Default>(&self, key: &str, change: impl FnOnce(T) -> T) -> Result<T> {
        let _lock = self.lock(key)?;
        let changed = change(self.read(key).unwrap_or_default());
        self.write(key, &changed)?;
        Ok(changed)
    }

    /// `update` for a file that is not JSON: `change` gets its text, empty when missing, and gives the new text.
    pub(crate) fn update_text(&self, key: &str, change: impl FnOnce(&str) -> Result<String>) -> Result<()> {
        let _lock = self.lock(key)?;
        let text = self.read_bytes(key).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        self.write_bytes(key, change(&text)?.as_bytes())
    }

    /// `<key>.lock`, held until the file it gives back is dropped.
    fn lock(&self, key: &str) -> Result<std::fs::File> {
        let file = self.lock_file(key)?;
        file.lock().with_context(|| format!("locking {key}"))?;
        Ok(file)
    }

    /// `lock` when nobody holds it.
    pub(crate) fn try_lock(&self, key: &str) -> Result<Option<std::fs::File>> {
        let file = self.lock_file(key)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error).with_context(|| format!("locking {key}")),
        }
    }

    fn lock_file(&self, key: &str) -> Result<std::fs::File> {
        let lock = self.dir.join(format!("{key}.lock"));
        create_private_dirs(&self.dir, lock.parent().context("cache key has no parent")?)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock)
            .with_context(|| format!("opening {}", lock.display()))?;
        std::fs::set_permissions(&lock, private(FILE_MODE))?;
        Ok(file)
    }

    /// A file that is not JSON, such as a downloaded picture; a missing one is a miss.
    pub(crate) fn read_bytes(&self, key: &str) -> Option<Vec<u8>> {
        std::fs::read(self.dir.join(key)).ok()
    }

    pub(crate) fn write_bytes(&self, key: &str, bytes: &[u8]) -> Result<()> {
        let path = self.dir.join(key);
        write_private(&self.dir, &path, bytes).with_context(|| format!("writing {}", path.display()))
    }

    pub(crate) fn read_entry<T: DeserializeOwned>(&self, key: &str) -> Option<Entry<T>> {
        self.read(key)
    }

    pub(crate) fn write_entry<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.write(key, &Entry::now(value))
    }

    /// File `name` opened to append, private like the rest. Past `max` bytes it first moves to
    /// `<name>.1`, dropping the one before, so it never holds more than twice `max`.
    pub(crate) fn append(&self, name: &str, max: u64) -> Result<std::fs::File> {
        let path = self.dir.join(name);
        create_private_dirs(&self.dir, &self.dir)?;
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > max) {
            std::fs::rename(&path, self.dir.join(format!("{name}.1"))).with_context(|| format!("rolling {}", path.display()))?;
        }
        let file =
            std::fs::OpenOptions::new().create(true).append(true).open(&path).with_context(|| format!("opening {}", path.display()))?;
        std::fs::set_permissions(&path, private(FILE_MODE))?;
        Ok(file)
    }

    pub(crate) fn clear(&self) -> Result<()> {
        match std::fs::remove_dir_all(&self.dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).with_context(|| format!("removing {}", self.dir.display())),
        }
    }
}

/// Through a private temp file then a rename, so a reader never sees half a file.
fn write_private(root: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("cache key has no parent")?;
    create_private_dirs(root, parent)?;
    let temp = tempfile::Builder::new().prefix(".tmp-").tempfile_in(parent).context("creating a temp file")?;
    std::fs::set_permissions(temp.path(), private(FILE_MODE))?;
    std::fs::write(temp.path(), bytes)?;
    temp.persist(path)?;
    Ok(())
}

/// Moved to `<name>.unreadable`, replacing the one before; a file already gone is fine.
fn set_aside(path: &Path, error: &serde_json::Error) {
    let aside = aside_of(path);
    tracing::warn!("setting aside unreadable cache file {} as {}: {error}", path.display(), aside.display());
    if let Err(e) = move_aside(path, &aside)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!("moving the unreadable cache file {} aside failed: {e}", path.display());
    }
}

fn aside_of(path: &Path) -> PathBuf {
    let mut aside = path.as_os_str().to_owned();
    aside.push(UNREADABLE);
    aside.into()
}

/// Stamped now once moved, so the prune keeps it as long from when it was set aside.
fn move_aside(path: &Path, aside: &Path) -> std::io::Result<()> {
    std::fs::rename(path, aside)?;
    std::fs::File::options().write(true).open(aside)?.set_modified(SystemTime::now())
}

/// Every file under `dir` whose name `is_wanted`, at any depth.
fn files_below(dir: &Path, is_wanted: &impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let Ok(listed) = std::fs::read_dir(dir) else { return vec![] };
    listed
        .filter_map(Result::ok)
        .flat_map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => files_below(&entry.path(), is_wanted),
            Ok(_) if is_wanted(&entry.file_name().to_string_lossy()) => vec![entry.path()],
            _ => vec![],
        })
        .collect()
}

fn remove_if_there(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| format!("removing {}", path.display())),
        _ => Ok(()),
    }
}

/// Every directory from the cache root down to `leaf` is created private, whoever created the root's parents.
fn create_private_dirs(root: &Path, leaf: &Path) -> Result<()> {
    let relative = leaf.strip_prefix(root).unwrap_or(Path::new(""));
    let mut current = root.to_path_buf();
    for step in std::iter::once(Path::new("")).chain(relative.iter().map(Path::new)) {
        current = current.join(step);
        if !current.exists() {
            std::fs::create_dir_all(&current).with_context(|| format!("creating {}", current.display()))?;
        }
        std::fs::set_permissions(&current, private(DIR_MODE))?;
    }
    Ok(())
}

#[cfg(unix)]
fn private(mode: u32) -> std::fs::Permissions {
    use std::os::unix::fs::PermissionsExt;
    std::fs::Permissions::from_mode(mode)
}

#[cfg(not(unix))]
fn private(_mode: u32) -> std::fs::Permissions {
    std::fs::metadata(".").map(|m| m.permissions()).expect("current dir is readable")
}

fn root() -> PathBuf {
    std::env::var_os("REVU_CACHE_DIR")
        .map(PathBuf::from)
        .or_else(|| dirs::cache_dir().map(|d| d.join("revu")))
        .unwrap_or_else(|| PathBuf::from(".revu-cache"))
}

/// The one place cache paths are spelled.
pub(crate) mod keys {
    use crate::forge::{MrKey, ProjectPath, Sha};

    /// In the name of every file holding forge text, bumped when revu cleans that text another way (`sanitize`), so
    /// a file written before is never read and the forge is asked again: files without it hold the forge's raw strings.
    const FORGE_TEXT: &str = "v2";

    /// The name of every file of tracks up to its first dot, as the names below are for theirs.
    pub(crate) const TRACKS: &str = "tracks";
    pub(crate) const QUEUE_VIEW: &str = "queue_view";
    pub(super) const PINS: &str = "pins";
    pub(super) const READY: &str = "ready";

    /// `name` as a file holding forge text names itself.
    fn forge_text(name: &str) -> String {
        format!("{name}.{FORGE_TEXT}")
    }

    /// One file per scope, so switching between a repo and every project never shows the other list.
    pub(crate) fn queue(project: Option<&ProjectPath>) -> String {
        scoped(&forge_text("queue"), project)
    }

    /// The ready command's last output for a scope, and the MRs it named outside my lists.
    pub(crate) fn ready(project: Option<&ProjectPath>) -> String {
        scoped(&forge_text(READY), project)
    }

    /// The plan files of the default branch of a project's checkout.
    pub(crate) fn plans(project: &ProjectPath) -> String {
        scoped(&forge_text("plans"), Some(project))
    }

    /// The tracks of one scope's queue: the keys of their MRs, the reader's words and two days, no forge text.
    pub(crate) fn tracks(project: Option<&ProjectPath>) -> String {
        scoped(TRACKS, project)
    }

    /// The project whose tracks sit in `file`.
    pub(super) fn project_of_tracks(file: &str) -> Option<ProjectPath> {
        ProjectPath::parse(&file.strip_prefix(TRACKS)?.strip_prefix('.')?.strip_suffix(".json")?.replace('+', "/"))
    }

    /// The MRs of those tracks the queue no longer lists, as the forge last described them.
    pub(crate) fn unlisted_mrs(project: Option<&ProjectPath>) -> String {
        scoped(&forge_text("unlisted_mrs"), project)
    }

    /// What an AI wrote of the tracks of this host.
    pub(crate) fn overviews() -> String {
        format!("{}.json", forge_text("overviews"))
    }

    /// How many overviews were asked for today, in the shared cache.
    pub(crate) fn overview_runs() -> String {
        "overview_runs.json".to_owned()
    }

    /// Held by the one revu of this machine that asks for an overview, in the shared cache.
    pub(crate) fn overview_turn() -> String {
        "overview_turn".to_owned()
    }

    /// How the queue of one scope is sorted and grouped, next to its list.
    pub(crate) fn queue_view(project: Option<&ProjectPath>) -> String {
        scoped(QUEUE_VIEW, project)
    }

    /// The MRs pinned in the queue of one scope.
    pub(crate) fn pins(project: Option<&ProjectPath>) -> String {
        scoped(PINS, project)
    }

    fn scoped(name: &str, project: Option<&ProjectPath>) -> String {
        match project {
            Some(path) => format!("{name}.{}.json", slug(path)),
            None => format!("{name}.json"),
        }
    }

    /// The directory of one MR: its project path with `+` for `/`, then its number.
    fn dir(key: &MrKey) -> String {
        mr_dir(&key.project, key.number)
    }

    /// The folder everything about one MR sits in.
    pub(super) fn mr_dir(project: &ProjectPath, number: u64) -> String {
        format!("mr/{}/{number}", slug(project))
    }

    /// When the cache of every host was last cleaned, in the shared cache.
    pub(crate) fn pruned() -> String {
        "pruned.json".to_owned()
    }

    /// How far the reader got in revu's own changelog, in the shared cache.
    pub(crate) fn news() -> String {
        "news.json".to_owned()
    }

    /// How often I gave each reaction, per host, in the shared cache.
    pub(crate) fn reactions() -> String {
        "reactions.json".to_owned()
    }

    /// The target I last shared to, per host, in the shared cache.
    pub(crate) fn last_share() -> String {
        "share.json".to_owned()
    }

    fn slug(project: &ProjectPath) -> String {
        project.as_str().replace('/', "+")
    }

    pub(crate) fn mr(key: &MrKey) -> String {
        format!("{}/{}.json", dir(key), forge_text("mr"))
    }

    pub(crate) fn diffs(key: &MrKey, head: &Sha) -> String {
        format!("{}/{}.{head}.json", dir(key), forge_text("diffs"))
    }

    /// How much the MR changes at one head commit: a number, no forge text.
    pub(crate) fn size(key: &MrKey, head: &Sha) -> String {
        format!("{}/size.{head}.json", dir(key))
    }

    /// What one commit of the MR changed, under another name than the MR's own diffs.
    pub(crate) fn commit_diff(key: &MrKey, sha: &Sha) -> String {
        format!("{}/{}.{sha}.json", dir(key), forge_text("commit"))
    }

    /// What the tests ran at one head commit, of the files as the diff `diff_digest` names shows them.
    pub(crate) fn coverage(key: &MrKey, head: &Sha, diff_digest: &str) -> String {
        format!("{}/{}.{head}.{diff_digest}.json", dir(key), forge_text("coverage"))
    }

    /// What each job's coverage report says of those same files.
    pub(crate) fn job_reports(key: &MrKey, head: &Sha, diff_digest: &str) -> String {
        format!("{}/{}.{head}.{diff_digest}.json", dir(key), forge_text("job_reports"))
    }

    pub(crate) fn discussions(key: &MrKey) -> String {
        format!("{}/{}.json", dir(key), forge_text("discussions"))
    }

    /// A downloaded picture, by the link a note gave; hashed, since the link holds slashes and queries.
    pub(crate) fn image(url: &str) -> String {
        format!("images/{}", sha1_smol::Sha1::from(url.as_bytes()).digest())
    }

    pub(crate) fn drafts(key: &MrKey) -> String {
        format!("{}/drafts.json", dir(key))
    }

    pub(crate) fn state(key: &MrKey) -> String {
        format!("{}/state.json", dir(key))
    }

    /// The agent session revu last opened for an MR.
    pub(crate) fn session(key: &MrKey) -> String {
        format!("{}/session.json", dir(key))
    }

    /// The agent session revu last opened for one branch of a local worktree, named by a hash of the branch so no
    /// branch name becomes a path.
    pub(crate) fn branch_session(key: &MrKey, branch: &str) -> String {
        format!("{}/session.{}.json", dir(key), sha1_smol::Sha1::from(branch.as_bytes()).digest())
    }

    pub(super) const READ_SESSION: &str = "read_session.";

    /// When the reader last opened the session `resume_id` of a branch with no MR; the id is the agent's, so it is hashed.
    pub(crate) fn read_session(key: &MrKey, resume_id: &str) -> String {
        format!("{}/{READ_SESSION}{}.json", dir(key), sha1_smol::Sha1::from(resume_id.as_bytes()).digest())
    }

    /// What Jev said about an MR as a queue row.
    pub(crate) fn verdict(key: &MrKey) -> String {
        format!("{}/ai/verdict.json", dir(key))
    }

    /// How sure Jev is that an MR does a step.
    pub(crate) fn scored(key: &MrKey) -> String {
        format!("{}/ai/steps.json", dir(key))
    }

    /// What Jev read in an MR at one head commit.
    pub(crate) fn reading(key: &MrKey, head: &Sha) -> String {
        format!("{}/ai/reading.{head}.json", dir(key))
    }

    /// A file at one commit, named by a hash of its path so no path from the forge becomes a directory.
    pub(crate) fn file(key: &MrKey, sha: &Sha, path: &str) -> String {
        format!("{}/{}/{sha}/{}.json", dir(key), forge_text("files"), sha1_smol::Sha1::from(path.as_bytes()).digest())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::Where;
    use chrono::TimeDelta;

    fn key() -> MrKey {
        MrKey::new("acme/widgets", 42)
    }

    fn cache() -> (tempfile::TempDir, Cache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path().join("gitlab.com"));
        (dir, cache)
    }

    /// Every file under `dir` set aside as unreadable, at any depth.
    fn unreadable_files(dir: &Path) -> Vec<PathBuf> {
        files_below(dir, &|name| name.ends_with(UNREADABLE))
    }

    #[test]
    fn an_appended_file_is_private_and_rolls_over_once_past_its_cap() {
        use std::io::Write;
        let (_dir, cache) = cache();
        cache.append("revu.log", 4).unwrap().write_all(b"first").unwrap();
        cache.append("revu.log", 4).unwrap().write_all(b"second").unwrap();
        cache.append("revu.log", 100).unwrap().write_all(b" third").unwrap();
        assert_eq!(cache.read_bytes("revu.log.1").as_deref(), Some(&b"first"[..]));
        assert_eq!(cache.read_bytes("revu.log").as_deref(), Some(&b"second third"[..]));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(cache.dir.join("revu.log")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn pictures_are_kept_as_private_bytes_under_a_hashed_key() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path().join("host"));
        let key = keys::image("https://github.com/user-attachments/assets/1f?x=1");
        assert!(key.starts_with("images/") && !key.contains("github"), "{key}");
        assert_eq!(cache.read_bytes(&key), None);
        cache.write_bytes(&key, b"\x89PNG").unwrap();
        assert_eq!(cache.read_bytes(&key).as_deref(), Some(&b"\x89PNG"[..]));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("host").join(&key)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn a_folder_is_created_once_and_reused() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path().join("root"));
        let first = cache.folder("cargo_target").unwrap();
        std::fs::write(first.join("kept"), "").unwrap();
        let second = cache.folder("cargo_target").unwrap();
        assert!(first.is_dir());
        assert_eq!(first, second);
        assert!(second.join("kept").exists(), "a second call keeps what the folder holds");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path().join("root"));
        let folder = cache.folder("cargo_target").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&cache.dir), mode(&folder)), (0o700, 0o700));
    }

    #[test]
    fn round_trip_under_a_nested_key() {
        let (_dir, cache) = cache();
        let key = keys::diffs(&key(), &"abc".into());
        assert_eq!(cache.read::<Vec<u32>>(&key), None);
        cache.write(&key, &vec![1, 2]).unwrap();
        assert_eq!(cache.read::<Vec<u32>>(&key), Some(vec![1, 2]));
        cache.write(&key, &vec![3]).unwrap();
        assert_eq!(cache.read::<Vec<u32>>(&key), Some(vec![3]));
    }

    /// The queue file of the host cache in `dir`, written with `bytes`.
    fn queue_file(dir: &tempfile::TempDir, bytes: &[u8]) -> PathBuf {
        let path = dir.path().join("gitlab.com").join(keys::queue(None));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn an_unreadable_file_is_a_miss_and_is_set_aside_replacing_the_one_before() {
        let (dir, cache) = cache();
        let path = queue_file(&dir, b"{old");
        assert_eq!(cache.read::<Vec<u32>>(&keys::queue(None)), None);
        queue_file(&dir, b"{new");
        assert_eq!(cache.read::<Vec<u32>>(&keys::queue(None)), None);
        assert_eq!(cache.read::<Vec<u32>>(&keys::queue(None)), None, "a second read finds nothing to move");
        assert!(!path.exists());
        assert_eq!(std::fs::read(aside_of(&path)).unwrap(), b"{new");
    }

    #[test]
    fn an_unreadable_file_set_aside_leaves_its_path_in_the_log() {
        crate::log::capture::start();
        let (dir, cache) = cache();
        let path = queue_file(&dir, b"{nope");
        assert_eq!(cache.read::<Vec<u32>>(&keys::queue(None)), None);
        let text = crate::log::capture::text();
        assert!(text.contains("WARN") && text.contains(&format!("setting aside unreadable cache file {}", path.display())), "{text}");
    }

    #[test]
    fn files_set_aside_are_forgotten_once_old_at_any_depth_and_twice_without_harm() {
        let (dir, cache) = cache();
        queue_file(&dir, b"{nope");
        cache.write(&keys::state(&key()), &"x").unwrap();
        std::fs::write(dir.path().join("gitlab.com").join(keys::state(&key())), b"{nope").unwrap();
        cache.read::<Vec<u32>>(&keys::queue(None));
        cache.read::<String>(&keys::state(&key()));
        let day = Duration::from_hours(24);
        let now = SystemTime::now();
        cache.forget_old_files(now, day);
        assert_eq!(unreadable_files(&cache.dir).len(), 2, "both were set aside just now");
        cache.forget_old_files(now + day * 2, day);
        cache.forget_old_files(now + day * 2, day);
        assert_eq!(unreadable_files(&cache.dir), [] as [PathBuf; 0]);
    }

    #[test]
    fn the_mark_of_a_session_read_long_ago_goes_though_its_folder_is_in_use() {
        let (_dir, cache) = cache();
        let on_no_mr = MrKey::new("acme/widgets", 0);
        let (read, kept) = (keys::read_session(&on_no_mr, "ab-0"), keys::session(&on_no_mr));
        cache.write(&read, &1).unwrap();
        cache.write(&kept, &2).unwrap();
        let (now, day) = (SystemTime::now(), Duration::from_hours(24));
        cache.forget_old_files(now, day);
        assert!(cache.has(&read), "it was read just now");
        cache.forget_old_files(now + day * 2, day);
        cache.forget_old_files(now + day * 2, day);
        assert_eq!((cache.has(&read), cache.has(&kept)), (false, true));
    }

    #[cfg(unix)]
    #[test]
    fn files_and_directories_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, cache) = cache();
        cache.write(&keys::mr(&key()), &"x").unwrap();
        let host = dir.path().join("gitlab.com");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&host), DIR_MODE);
        assert_eq!(mode(&host.join("mr")), DIR_MODE);
        assert_eq!(mode(&host.join("mr/acme+widgets/42")), DIR_MODE);
        assert_eq!(mode(&host.join(keys::mr(&key()))), FILE_MODE);
    }

    #[test]
    fn write_leaves_no_temp_file_behind() {
        let (dir, cache) = cache();
        cache.write(&keys::state(&key()), &"x").unwrap();
        let names: Vec<String> = std::fs::read_dir(dir.path().join("gitlab.com/mr/acme+widgets/42"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec!["state.json"]);
    }

    #[test]
    fn kept_mrs_are_found_by_folder_and_forgotten_twice_without_harm() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        cache.write("mr/acme+widgets/42/mr.json", &1).unwrap();
        cache.write("mr/acme+widgets/42/ai/verdict.json", &2).unwrap();
        cache.write("mr/acme+widgets/41/mr.json", &3).unwrap();
        let mut kept = cache.kept_mrs();
        kept.sort_by_key(|k| k.number);
        assert_eq!(kept.iter().map(|k| (k.project.as_str(), k.number)).collect::<Vec<_>>(), [("acme/widgets", 41), ("acme/widgets", 42)]);
        cache.forget_kept(&kept[1]).unwrap();
        cache.forget_kept(&kept[1]).unwrap();
        assert_eq!(cache.kept_mrs().len(), 1);
    }

    fn there(number: u64) -> MrKey {
        MrKey { host: Where::Other("github.com".into()), ..MrKey::new("acme/widgets", number) }
    }

    #[test]
    fn the_files_beside_the_folders_of_the_hosts_are_no_host() {
        let (dir, cache) = cache();
        cache.write(&keys::queue(None), &1).unwrap();
        for file in ["revu.log", "news.json"] {
            std::fs::write(dir.path().join(file), "x").unwrap();
        }
        let found = Cache::in_dir(dir.path()).host_caches();
        assert_eq!(found.iter().map(|cache| &cache.dir).collect::<Vec<_>>(), [&cache.dir]);
    }

    #[test]
    fn logging_out_of_a_host_leaves_only_the_pins_of_the_others() {
        let (_dir, cache) = cache();
        let elsewhere = MrKey { host: Where::Other("gl.acme.test".into()), ..key() };
        let scopes = [None, Some("acme/widgets".into())];
        for scope in &scopes {
            cache.write(&keys::pins(scope.as_ref()), &[key(), elsewhere.clone(), there(5)]).unwrap();
        }
        for _ in 0..2 {
            cache.forget_host(&"github.com".into()).unwrap();
            for scope in &scopes {
                let left: BTreeSet<MrKey> = cache.read(&keys::pins(scope.as_ref())).unwrap();
                assert_eq!(left, [key(), elsewhere.clone()].into());
            }
        }
    }

    #[test]
    fn logging_out_of_a_host_leaves_no_answer_of_the_ready_command_in_the_other_caches() {
        let (_dir, cache) = cache();
        let answer = r#"{"output": "https://github.com/acme/widgets/pull/5", "outside": []}"#;
        let (every, one) = (keys::ready(None), keys::ready(Some(&"acme/widgets".into())));
        let files = [every.clone(), one, format!("{every}{UNREADABLE}"), "ready.json".to_owned()];
        for file in &files {
            cache.write_bytes(file, answer.as_bytes()).unwrap();
        }
        cache.write(&keys::queue(None), &1).unwrap();
        for _ in 0..2 {
            cache.forget_host(&"github.com".into()).unwrap();
            assert_eq!(files.iter().filter(|file| cache.has(file)).count(), 0);
            assert!(cache.has(&keys::queue(None)));
        }
    }

    #[test]
    fn logging_out_of_a_host_leaves_no_damaged_file_of_pins() {
        let (_dir, cache) = cache();
        cache.write_bytes(&keys::pins(None), br#"[{"host": "github.com""#).unwrap();
        cache.forget_host(&"github.com".into()).unwrap();
        assert_eq!(unreadable_files(&cache.dir), [] as [PathBuf; 0]);
    }

    #[test]
    fn logging_out_of_a_host_makes_no_file_and_no_folder_in_an_empty_cache() {
        let (_dir, cache) = cache();
        cache.forget_host(&"github.com".into()).unwrap();
        assert!(!cache.dir.exists());
    }

    #[test]
    fn the_scopes_of_tracks_are_found_among_the_other_files() {
        let (_dir, cache) = cache();
        for scope in [None, Some("acme/widgets".into()), Some("acme/tools/gadgets".into())] {
            cache.update(&keys::tracks(scope.as_ref()), |n: u32| n).unwrap();
        }
        cache.write(&keys::unlisted_mrs(None), &1).unwrap();
        cache.write_bytes("tracks.json.unreadable", b"{").unwrap();
        cache.write_bytes("tracks.nope.json", b"{").unwrap();
        let mut scopes = cache.scopes_of_tracks();
        scopes.sort_by_key(|scope| scope.as_ref().map(ToString::to_string));
        assert_eq!(scopes, [None, Some("acme/tools/gadgets".into()), Some("acme/widgets".into())]);
    }

    #[test]
    fn a_kept_mr_written_since_it_was_listed_is_not_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        cache.write("mr/acme+widgets/42/mr.json", &1).unwrap();
        let listed = Kept { touched: SystemTime::UNIX_EPOCH, ..cache.kept_mrs().remove(0) };
        cache.forget_kept(&listed).unwrap();
        assert_eq!(cache.kept_mrs().len(), 1);
    }

    #[test]
    fn merged_closed_and_long_untouched_mrs_are_forgotten() {
        let now = SystemTime::now();
        let day = Duration::from_hours(24);
        let kept = |number: u64, days: u64| Kept { project: "acme/widgets".into(), number, touched: now - day * days as u32 };
        let all = [kept(40, 2), kept(41, 2), kept(42, 45)];
        let finished: HashSet<(ProjectPath, u64)> = [("acme/widgets".into(), 40)].into();
        let gone: Vec<u64> = to_forget(&all, &finished, now, day * 30).into_iter().map(|k| k.number).collect();
        assert_eq!(gone, [40, 42], "41 is open and was read two days ago");
    }

    #[test]
    fn an_update_starts_a_missing_or_broken_entry_from_the_default() {
        let (dir, cache) = cache();
        assert_eq!(cache.update("count.json", |n: u32| n + 1).unwrap(), 1);
        assert_eq!(cache.update("count.json", |n: u32| n + 1).unwrap(), 2);
        std::fs::write(dir.path().join("gitlab.com/count.json"), b"{nope").unwrap();
        assert_eq!(cache.update("count.json", |n: u32| n + 1).unwrap(), 1);
        assert_eq!(cache.read::<u32>("count.json"), Some(1));
    }

    #[test]
    fn updates_from_many_writers_at_once_lose_nothing() {
        let (_dir, cache) = cache();
        let writers: Vec<_> = (0..8)
            .map(|_| {
                let cache = cache.clone();
                std::thread::spawn(move || {
                    for _ in 0..25 {
                        cache.update("count.json", |n: u32| n + 1).unwrap();
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        assert_eq!(cache.read::<u32>("count.json"), Some(200));
    }

    #[test]
    fn clear_is_idempotent() {
        let (_dir, cache) = cache();
        cache.write(&keys::queue(None), &"x").unwrap();
        cache.clear().unwrap();
        cache.clear().unwrap();
        assert_eq!(cache.read::<String>(&keys::queue(None)), None);
    }

    #[test]
    fn entries_remember_when_they_were_fetched() {
        let (_dir, cache) = cache();
        cache.write_entry(&keys::queue(None), &"x").unwrap();
        let entry = cache.read_entry::<String>(&keys::queue(None)).unwrap();
        assert_eq!(entry.value, "x");
        let later = entry.fetched_at + TimeDelta::minutes(3);
        assert_eq!(entry.age(later), Duration::from_secs(180));
        assert_eq!(entry.age(entry.fetched_at - TimeDelta::seconds(1)), Duration::ZERO);
    }

    #[test]
    fn every_folder_named_after_a_host_is_the_cache_of_one() {
        let (_dir, cache) = cache();
        for host in ["gitlab.com", "gl.acme.test:8443"] {
            Cache::in_dir(cache.dir.join(host)).write(&keys::tracks(None), &host).unwrap();
        }
        cache.write("..x/tracks.json", &"x").unwrap();
        let mut held: Vec<String> = cache.host_caches().iter().filter_map(|host| host.read(&keys::tracks(None))).collect();
        held.sort();
        assert_eq!(held, ["gitlab.com", "gl.acme.test:8443"]);
    }

    #[test]
    fn keys_are_stable() {
        assert_eq!(keys::discussions(&key()), "mr/acme+widgets/42/discussions.v2.json");
        assert_eq!(keys::diffs(&key(), &"bbbb".into()), "mr/acme+widgets/42/diffs.v2.bbbb.json");
        assert!(keys::file(&key(), &"bbbb".into(), "a.rs").starts_with("mr/acme+widgets/42/files.v2/bbbb/"));
        assert_eq!(keys::ready(None), "ready.v2.json");
        assert_eq!(keys::state(&key()), "mr/acme+widgets/42/state.json", "what the reader keeps outlives a change of forge text");
    }

    #[test]
    fn forge_text_cached_before_it_was_cleaned_is_never_read() {
        let (_dir, cache) = cache();
        cache.write("mr/acme+widgets/42/discussions.json", &vec!["fix the \u{202e}gub"]).unwrap();
        cache.write("queue.json", &"raw").unwrap();
        assert_eq!(cache.read::<Vec<String>>(&keys::discussions(&key())), None);
        assert_eq!(cache.read::<String>(&keys::queue(None)), None);
    }

    #[test]
    fn queue_keys_differ_per_scope() {
        assert_eq!(keys::queue(None), "queue.v2.json");
        assert_eq!(keys::queue(Some(&"acme/sub/widgets".into())), "queue.v2.acme+sub+widgets.json");
        assert_eq!(keys::pins(None), "pins.json");
        assert_eq!(keys::pins(Some(&"acme/widgets".into())), "pins.acme+widgets.json");
    }
}

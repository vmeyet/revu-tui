//! The plan files of the checkout, as the default branch of `origin` holds them since the last fetch.
//! git reads them from its objects and never from the disk, so no path and no symlink leads out of the repository.
use crate::blocking;
use crate::cache::{Cache, keys};
use crate::log::OrWarn as _;
use crate::open::{Checkout, safe_path};
use crate::track::{Plan, Plans};
use anyhow::{Context as _, Result, bail, ensure};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use tokio::io::AsyncWriteExt as _;

/// The default branch, and the only name to trust for it: anyone who may push can make a `master`.
const DEFAULT_BRANCH: &str = "refs/remotes/origin/HEAD";
/// A bigger file is no plan.
const MOST_BYTES: usize = 256 * 1024;
/// The files past this many bytes in all are not read.
const MOST_BYTES_IN_ALL: usize = 16 * 1024 * 1024;
/// A plan I changed since is work of mine that goes on.
const RECENT_DAYS: i64 = 30;
/// Bump it when a file left out before is read now: such a file is not in the cache.
const READER_VERSION: u32 = 2;
/// git answers from its own files; past this it is stuck.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// The plan files as last read, kept in the cache.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct PlanFiles {
    /// The folder, the id git gives its content and who I am: while none moves, nothing is read again.
    version: String,
    files: Vec<PlanFile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PlanFile {
    path: String,
    text: String,
    /// When I last committed to it, within `RECENT_DAYS` of the reading.
    changed_by_me: Option<DateTime<Utc>>,
}

/// The plans under `folder`; none when the default branch has no such folder.
pub(crate) async fn read(checkout: &Checkout, folder: &str, cache: &Cache, now: DateTime<Utc>) -> Result<Plans> {
    let files = match Folder::find(&checkout.root, folder).await? {
        Some(folder) => folder.files(cache, &keys::plans(&checkout.project), now).await?,
        None => vec![],
    };
    let project = checkout.project.clone();
    blocking::run(move || Ok(Plans { project, plans: files.iter().filter_map(|file| file.plan(now)).collect() })).await
}

impl PlanFile {
    fn plan(&self, now: DateTime<Utc>) -> Option<Plan> {
        let is_recent = self.changed_by_me.is_some_and(|changed| now - changed < Duration::days(RECENT_DAYS));
        Some(Plan::parse(&self.path, &self.text)?.with_my_change(is_recent))
    }
}

/// The plans folder on the default branch.
struct Folder<'a> {
    root: &'a Path,
    path: &'a str,
    /// git's id of the folder with everything in it.
    tree: String,
}

impl<'a> Folder<'a> {
    async fn find(root: &'a Path, path: &'a str) -> Result<Option<Self>> {
        let branch = git(root, &["cat-file", "--batch-check=%(objecttype)"], DEFAULT_BRANCH).await?;
        ensure!(branch.starts_with(b"commit"), "git does not know the default branch of origin: run `git remote set-head origin --auto`");
        let listed = git(root, &["ls-tree", "--full-tree", "-d", "-z", DEFAULT_BRANCH, "--", path], "").await;
        let listed = listed.with_context(|| how_to_fetch(path))?;
        let listed = String::from_utf8_lossy(&listed);
        let tree = listed.split_once('\t').and_then(|(about, _)| about.strip_prefix("040000 tree "));
        Ok(tree.map(|tree| Self { root, path, tree: tree.to_owned() }))
    }

    /// From the cache under `key` while the folder did not change.
    async fn files(&self, cache: &Cache, key: &str, now: DateTime<Utc>) -> Result<Vec<PlanFile>> {
        let me = Author::here(self.root).await;
        let version = format!("{READER_VERSION} {} {} {} <{}>", self.path, self.tree, me.name, me.email);
        let (cached, name) = (cache.clone(), key.to_owned());
        let kept = blocking::run(move || Ok(cached.read::<PlanFiles>(&name))).await?;
        if let Some(kept) = kept.filter(|kept| kept.version == version) {
            return Ok(kept.files);
        }
        let mine = match self.changed_by(&me, now).await {
            Ok(mine) => mine,
            Err(error) => {
                tracing::warn!("no plan is known to be mine: {error:#}");
                return self.read_files(HashMap::new()).await;
            }
        };
        let read = PlanFiles { version, files: self.read_files(mine).await? };
        let (cache, name, saved) = (cache.clone(), key.to_owned(), read.clone());
        blocking::run(move || cache.write(&name, &saved)).await.or_warn("caching the plans");
        Ok(read.files)
    }

    /// `mine` says when I last changed the files I did. A file a partial clone has not fetched fails them all: it may be a plan,
    /// and one that is not read must not pass for one that is no more.
    async fn read_files(&self, mine: HashMap<String, DateTime<Utc>>) -> Result<Vec<PlanFile>> {
        let listed = git(self.root, &["ls-tree", "-r", "-l", "-z", &self.tree], "").await.with_context(|| how_to_fetch(self.path))?;
        let listed = String::from_utf8_lossy(&listed);
        let listed: Vec<Blob> = listed.split('\0').filter_map(Blob::listed).collect();
        ensure!(listed.iter().all(|blob| blob.size.is_some()), how_to_fetch(self.path));
        let mut left = MOST_BYTES_IN_ALL;
        let fits = |blob: &Blob| {
            let rest = left.checked_sub(blob.size.unwrap_or_default());
            left = rest.unwrap_or_default();
            rest.is_some()
        };
        let blobs: Vec<Blob> = listed.into_iter().take_while(fits).collect();
        let ids: String = blobs.iter().map(|blob| format!("{}\n", blob.id)).collect();
        let printed = git(self.root, &["cat-file", "--batch"], &ids).await?;
        let folder = self.path.to_owned();
        let file = move |(blob, text): (Blob, String)| {
            let path = format!("{folder}/{}", blob.path);
            Plan::parse(&path, &text)?;
            Some(PlanFile { changed_by_me: mine.get(&path).copied(), path, text })
        };
        blocking::run(move || Ok(blobs.into_iter().zip(texts_of(&printed)).filter_map(file).collect())).await
    }

    /// The files `author` committed to in the last `RECENT_DAYS`, and when they last did.
    async fn changed_by(&self, author: &Author, now: DateTime<Utc>) -> Result<HashMap<String, DateTime<Utc>>> {
        let since = format!("--since=@{}", (now - Duration::days(RECENT_DAYS)).timestamp());
        let args = ["-c", "core.quotepath=off", "log", &since, "--no-show-signature", "--no-color", "--no-renames", "--no-relative"];
        let args = [&args[..], &["--name-only", "--format=@%ct %aN <%aE>", DEFAULT_BRANCH, "--", self.path]].concat();
        Ok(changed_by(author, &String::from_utf8_lossy(&git(self.root, &args, "").await?)))
    }
}

/// For a partial clone, which reads a file from the forge only when a command needs it.
fn how_to_fetch(folder: &str) -> String {
    format!("git has not fetched the plans: run `git archive -o /dev/null 'origin/HEAD:{folder}'`")
}

/// A Markdown file of the folder.
struct Blob {
    id: String,
    path: String,
    /// `None` for one a partial clone has not fetched.
    size: Option<usize>,
}

impl Blob {
    /// From `100644 blob <id> <size>\t<path>`, where the size reads `BAD` for a file git has not fetched.
    /// A symlink (`120000`), a big file and a path to distrust are left out.
    fn listed(line: &str) -> Option<Self> {
        let (about, path) = line.split_once('\t')?;
        let [mode, "blob", id, size] = about.split_whitespace().collect::<Vec<_>>()[..] else { return None };
        let is_markdown = Path::new(path).extension().is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
        let size: Option<usize> = size.parse().ok();
        let is_small = size.is_none_or(|size| size <= MOST_BYTES);
        let is_plain = mode.starts_with("100");
        let is_safe = safe_path(path).is_ok() && !path.contains(char::REPLACEMENT_CHARACTER) && crate::sanitize::text(path) == path;
        (is_markdown && is_plain && is_small && is_safe).then(|| Self { id: id.to_owned(), path: path.to_owned(), size })
    }
}

/// The texts `git cat-file --batch` printed, each after a line that ends with its size, cleaned like forge text.
fn texts_of(printed: &[u8]) -> Vec<String> {
    let (mut texts, mut rest) = (vec![], printed);
    while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
        let head = String::from_utf8_lossy(&rest[..end]);
        let size = head.rsplit(' ').next().and_then(|size| size.parse().ok()).unwrap_or(0);
        let body = &rest[end + 1..];
        let text = &body[..size.min(body.len())];
        texts.push(crate::sanitize::text(&String::from_utf8_lossy(text)).into_owned());
        rest = body.get(size + 1..).unwrap_or_default();
    }
    texts
}

/// Who git writes in a commit.
#[derive(Default)]
struct Author {
    name: String,
    email: String,
}

impl Author {
    /// Who commits in `root`; nobody when git was never told.
    async fn here(root: &Path) -> Self {
        let said = git(root, &["var", "GIT_AUTHOR_IDENT"], "").await;
        let said = said.inspect_err(|error| tracing::warn!("git does not say who commits: {error:#}")).unwrap_or_default();
        Self::written(&String::from_utf8_lossy(&said)).unwrap_or_default()
    }

    /// From `Nina <nina@acme.test> …`.
    fn written(text: &str) -> Option<Self> {
        let (name, rest) = text.split_once(" <")?;
        Some(Self { name: name.to_owned(), email: rest.split('>').next().unwrap_or(rest).to_owned() })
    }
}

/// The files of `log` whose last change by `me` it dates. My name or my email is enough: a forge that squashes an MR may
/// write another email of mine.
fn changed_by(me: &Author, log: &str) -> HashMap<String, DateTime<Utc>> {
    let is_me = |author: &str| Author::written(author).is_some_and(|author| author.name == me.name || author.email == me.email);
    let mut changed = HashMap::new();
    let mut mine = None;
    for line in log.lines().filter(|line| !line.is_empty()) {
        if let Some((time, author)) = line.strip_prefix('@').and_then(|line| line.split_once(' ')) {
            mine = time.parse().ok().and_then(|time| DateTime::from_timestamp(time, 0)).filter(|_| is_me(author));
        } else if let Some(time) = mine {
            changed.entry(line.to_owned()).or_insert(time);
        }
    }
    changed
}

/// What `git` prints in `root` once fed `input`.
async fn git(root: &Path, args: &[&str], input: &str) -> Result<Vec<u8>> {
    let mut child = tokio::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("running git")?;
    let mut stdin = child.stdin.take().context("git takes no input")?;
    let feed = async move { stdin.write_all(input.as_bytes()).await };
    let answered = tokio::time::timeout(TIMEOUT, async { tokio::join!(feed, child.wait_with_output()) }).await;
    // A git that stops reading says why on its exit, checked below.
    let (_, output) = answered.with_context(|| format!("git took longer than {}s", TIMEOUT.as_secs()))?;
    let output = output.context("running git")?;
    if !output.status.success() {
        bail!("git: {}", crate::sanitize::text(String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or("no message")));
    }
    Ok(output.stdout)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::forge::local::tests::Repo;

    const PLAN: &str = "# Export\n\n## Steps\n\n- [ ] Ship it\n";

    /// A day after `Repo` commits.
    fn now() -> DateTime<Utc> {
        Repo::COMMITTED_AT.parse::<DateTime<Utc>>().unwrap() + Duration::days(1)
    }

    /// A clone's worth of refs: `origin/main` is where `repo` stands.
    pub(crate) fn pushed(repo: &Repo) {
        repo.git(&["add", "-A"]);
        repo.commit("plans");
        repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        repo.git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
    }

    fn with_plans(files: &[(&str, &str)]) -> Repo {
        let repo = Repo::new();
        std::fs::create_dir_all(repo.path().join("docs/plans/deep")).unwrap();
        for (path, text) in files {
            repo.write(path, text);
        }
        pushed(&repo);
        repo.git(&["config", "user.name", "nina"]);
        repo.git(&["config", "user.email", "nina@acme.test"]);
        repo
    }

    async fn read_in(repo: &Repo, cache: &Cache) -> Plans {
        let checkout = Checkout { root: repo.path(), project: "acme/widgets".into() };
        read(&checkout, "docs/plans", cache, now()).await.unwrap()
    }

    async fn files_in(repo: &Repo) -> Vec<PlanFile> {
        let root = repo.path();
        let folder = Folder::find(&root, "docs/plans").await.unwrap().unwrap();
        let mine = folder.changed_by(&Author::here(&root).await, now()).await.unwrap();
        folder.read_files(mine).await.unwrap()
    }

    #[tokio::test]
    async fn plans_are_read_at_any_depth_from_the_default_branch_and_not_from_the_disk() {
        let repo = with_plans(&[
            ("docs/plans/a.md", PLAN),
            ("docs/plans/deep/b.md", PLAN),
            ("docs/plans/notes.md", "words"),
            ("docs/plans/c.txt", PLAN),
        ]);
        repo.write("docs/plans/later.md", PLAN);
        let paths: Vec<String> = files_in(&repo).await.into_iter().map(|file| file.path).collect();
        assert_eq!(paths, ["docs/plans/a.md", "docs/plans/deep/b.md"]);
    }

    #[tokio::test]
    async fn a_symlink_and_a_file_too_big_are_never_read() {
        let repo = with_plans(&[("docs/plans/a.md", PLAN), ("docs/plans/big.md", &format!("{PLAN}{}", "x".repeat(MOST_BYTES)))]);
        std::os::unix::fs::symlink("/etc/hosts", repo.path().join("docs/plans/out.md")).unwrap();
        pushed(&repo);
        let paths: Vec<String> = files_in(&repo).await.into_iter().map(|file| file.path).collect();
        assert_eq!(paths, ["docs/plans/a.md"]);
    }

    #[tokio::test]
    async fn plan_text_is_cleaned_like_forge_text() {
        let repo = with_plans(&[("docs/plans/a.md", "## Steps\n- [ ] Ship\u{202e} it\u{1b}[2J\n")]);
        assert_eq!(files_in(&repo).await[0].text, "## Steps\n- [ ] Ship it[2J\n");
    }

    #[tokio::test]
    async fn nothing_is_read_again_until_the_folder_changes() {
        let repo = with_plans(&[("docs/plans/a.md", PLAN)]);
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        assert_eq!(read_in(&repo, &cache).await.plans.len(), 1);
        let key = keys::plans(&"acme/widgets".into());
        let kept: PlanFiles = cache.read(&key).unwrap();
        cache.write(&key, &PlanFiles { files: vec![], ..kept }).unwrap();
        assert_eq!(read_in(&repo, &cache).await.plans.len(), 0, "the cache answers");
        repo.write("docs/plans/b.md", PLAN);
        pushed(&repo);
        assert_eq!(read_in(&repo, &cache).await.plans.len(), 2);
    }

    #[tokio::test]
    async fn a_repository_with_no_plans_folder_has_no_plan() {
        let repo = Repo::new();
        repo.write("README.md", "acme");
        pushed(&repo);
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_in(&repo, &Cache::in_dir(dir.path())).await.plans, []);
    }

    #[tokio::test]
    async fn a_plan_i_committed_to_lately_is_mine() {
        let repo = with_plans(&[("docs/plans/a.md", PLAN)]);
        assert!(files_in(&repo).await[0].changed_by_me.is_some());
        repo.git(&["config", "user.name", "omar"]);
        repo.git(&["config", "user.email", "omar@acme.test"]);
        assert_eq!(files_in(&repo).await[0].changed_by_me, None);
    }

    #[tokio::test]
    async fn a_plan_becomes_mine_once_git_knows_who_i_am() {
        let repo = with_plans(&[("docs/plans/a.md", PLAN)]);
        repo.git(&["config", "user.name", "omar"]);
        repo.git(&["config", "user.email", "omar@acme.test"]);
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        let before = read_in(&repo, &cache).await;
        repo.git(&["config", "user.name", "nina"]);
        assert_ne!(read_in(&repo, &cache).await, before);
    }

    #[tokio::test]
    async fn a_branch_is_not_the_default_one_for_being_named_main_or_master() {
        let repo = with_plans(&[("docs/plans/pushed-by-anyone.md", PLAN)]);
        repo.git(&["update-ref", "refs/remotes/origin/master", "HEAD"]);
        repo.git(&["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"]);
        let (checkout, dir) = (Checkout { root: repo.path(), project: "acme/widgets".into() }, tempfile::tempdir().unwrap());
        let failed = read(&checkout, "docs/plans", &Cache::in_dir(dir.path()), now()).await.unwrap_err();
        assert!(failed.to_string().contains("git remote set-head origin --auto"), "{failed:#}");
    }

    /// A clone of `upstream` that fetches only what `filter` lets through.
    fn partial_clone(upstream: &Repo, filter: &str) -> Repo {
        upstream.git(&["config", "uploadpack.allowFilter", "true"]);
        upstream.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
        upstream.git(&["branch", "-f", "main", "HEAD"]);
        let clone = Repo::new();
        clone.git(&["remote", "add", "origin", &format!("file://{}", upstream.path().display())]);
        clone.git(&["fetch", "-q", filter, "origin"]);
        clone.git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        clone
    }

    #[tokio::test]
    async fn plans_a_partial_clone_has_not_fetched_are_unknown_and_read_once_it_has() {
        let upstream = with_plans(&[("docs/plans/a.md", PLAN)]);
        for filter in ["--filter=blob:none", "--filter=tree:0"] {
            let (clone, dir) = (partial_clone(&upstream, filter), tempfile::tempdir().unwrap());
            let (checkout, cache) = (Checkout { root: clone.path(), project: "acme/widgets".into() }, Cache::in_dir(dir.path()));
            let failed = format!("{:#}", read(&checkout, "docs/plans", &cache, now()).await.unwrap_err());
            assert!(failed.contains("git archive -o /dev/null 'origin/HEAD:docs/plans'"), "{filter}: {failed}");
            clone.git(&["archive", "-o", "/dev/null", "origin/HEAD:docs/plans"]);
            assert_eq!(read_in(&clone, &cache).await.plans.len(), 1, "{filter}");
        }
    }

    #[test]
    fn my_last_change_counts_under_my_name_or_my_email() {
        let log = "@30 Nina <nina@forge.test>\n\ndocs/a.md\n@20 omar <omar@acme.test>\n\ndocs/b.md\n@10 n <nina@acme.test>\n\ndocs/a.md\ndocs/b.md\n";
        let mut changed: Vec<(String, i64)> = changed_by(&Author::written("Nina <nina@acme.test> 5 +0100").unwrap(), log)
            .into_iter()
            .map(|(path, time)| (path, time.timestamp()))
            .collect();
        changed.sort();
        assert_eq!(changed, [("docs/a.md".to_owned(), 30), ("docs/b.md".to_owned(), 10)]);
    }
}

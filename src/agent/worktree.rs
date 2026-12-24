//! The folder a session works in, new or back after its folder went: a git worktree on the MR's own branch,
//! never a new branch.
use super::{Call, Run};
use crate::forge::Sha;
use crate::log::without_output;
use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};

/// Where revu adds worktrees, under the checkout's root.
const WORKTREES: &str = ".claude/worktrees";
/// A review worktree's git settings: git writes it and reads it back with symlinks off, the same files either way.
const NO_SYMLINKS: &[&str] = &["-c", "core.symlinks=false"];
/// What git says when the remote has no such branch: it lives on a fork, or was deleted once merged.
const NO_SUCH_BRANCH: &str = "couldn't find remote ref";

/// A folder on the MR's branch, and what the session should know about that branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Folder {
    pub(super) dir: PathBuf,
    /// Said in the toast: a branch revu found already there is used as it is, even behind origin.
    pub(super) notice: Option<String>,
}

/// The worktree of `repo` on `branch`. Origin's branch is fetched first. A worktree that has the
/// branch checked out, the main checkout included, is used as it is; so is a branch the checkout
/// holds, in a new worktree. revu never moves either: it says when they are behind origin or have
/// left it. With neither, the new worktree starts from origin's branch. A worktree whose folder was
/// deleted is pruned first, so the branch gets a new one.
pub(super) fn on_branch(run: &dyn Run, repo: &Path, branch: &str) -> Result<Folder> {
    trusted(branch)?;
    let listed = git(run, repo, &["worktree", "list", "--porcelain"])?;
    let fetched = fetch(run, repo, branch);
    match checked_out(&listed, branch) {
        Listed::In(dir) => return Ok(Folder { dir, notice: fetched.is_ok().then(|| notice(run, repo, branch)).flatten() }),
        Listed::Gone => git(run, repo, &["worktree", "prune"]).map(drop)?,
        Listed::Nowhere => {}
    }
    let dir = folder_of(repo, branch);
    let place = dir.to_string_lossy();
    let is_here = git(run, repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok();
    if is_here {
        run.output(&git_call(repo, &["worktree", "add", &place, branch]).slow())?;
        return Ok(Folder { dir: dir.clone(), notice: fetched.is_ok().then(|| notice(run, repo, branch)).flatten() });
    }
    fetched.map_err(|why| not_fetched(branch, why))?;
    run.output(&git_call(repo, &["worktree", "add", "-b", branch, &place, &format!("origin/{branch}")]).slow())?;
    Ok(Folder { dir, notice: None })
}

/// The MR a quick review reads: its number, the ref origin keeps its head under, and the commit its diff was read at.
pub(super) struct Head<'a> {
    pub(super) number: u64,
    pub(super) git_ref: &'a str,
    pub(super) sha: &'a Sha,
}

/// A worktree of `repo` detached at `head`'s commit, new for one quick review: the commits only, none of the checkout's
/// untracked files or edits, and symlinks written as plain files so no link in the tree points Read outside it. Its folder starts with a
/// `.`, which no branch name does, so it is never a session's. One a stopped review left is replaced while it holds
/// nothing git would lose; `remove` takes it away after.
pub(super) fn fresh(run: &dyn Run, repo: &Path, head: &Head<'_>) -> Result<PathBuf> {
    let dir = repo.join(WORKTREES).join(format!(".review+{}", head.number));
    let fetch = ["fetch", "--no-write-fetch-head", "origin", head.git_ref];
    run.output(&git_call(repo, &fetch).slow())
        .with_context(|| format!("no quick review: origin's `{}` could not be fetched, is origin the MR's project?", head.git_ref))?;
    clear_leftover(run, repo, &dir)?;
    let place = dir.to_string_lossy();
    let add = [NO_SYMLINKS, &["worktree", "add", "--detach", &place, head.sha.as_str()]].concat();
    run.output(&git_call(repo, &add).slow())
        .context("no quick review: its commit could not be checked out, the MR may have moved since revu read it")?;
    Ok(dir)
}

/// The file at `path` as the commit `sha` of `repo` holds it.
pub(super) fn file_at(run: &dyn Run, repo: &Path, sha: &Sha, path: &str) -> Result<String> {
    git(run, repo, &["cat-file", "blob", &format!("{sha}:{path}")])
}

/// The worktree `dir` revu just added, taken away whatever it holds, and git told so; one that is not there is no error.
pub(super) fn remove(run: &dyn Run, repo: &Path, dir: &Path) -> Result<()> {
    if run.has_folder(dir) {
        git(run, repo, &["worktree", "remove", "--force", &dir.to_string_lossy()])?;
    }
    git(run, repo, &["worktree", "prune"]).map(drop)
}

/// The review worktree a stopped review left in `dir`, taken away only when git says it holds no change.
fn clear_leftover(run: &dyn Run, repo: &Path, dir: &Path) -> Result<()> {
    if run.has_folder(dir) {
        let place = dir.to_string_lossy();
        let remove = [NO_SYMLINKS, &["worktree", "remove", &place]].concat();
        git(run, repo, &remove).with_context(|| format!("no quick review: revu leaves {} as it is", dir.display()))?;
    }
    git(run, repo, &["worktree", "prune"]).map(drop)
}

/// The git setting revu puts on the branch of someone else's MR it opens a session on, so a session on that branch from
/// `revu local` is guarded too; git drops it with the branch.
fn others_mr_setting(branch: &str) -> String {
    format!("branch.{branch}.revuOthersMr")
}

/// Where revu adds the worktree of `branch`.
fn folder_of(repo: &Path, branch: &str) -> PathBuf {
    repo.join(WORKTREES).join(branch.replace('/', "+"))
}

/// Marks `branch` of `repo` as the branch of someone else's MR when `dir` is the worktree revu adds for it: the main
/// checkout and the reader's own worktrees, which a fork's branch of the same name may land on, stay unmarked.
pub(super) fn mark_as_others_mr(run: &dyn Run, repo: &Path, branch: &str, dir: &Path) -> Result<()> {
    if dir != folder_of(repo, branch) {
        return Ok(());
    }
    git(run, repo, &["config", "--type=bool", &others_mr_setting(branch), "true"]).map(drop)
}

/// Whether the branch checked out in `dir` is one revu marked as someone else's MR. A detached `HEAD` is not; a folder
/// or a mark git cannot read is, so a failure guards the session instead of trusting the folder.
pub(super) fn holds_others_mr(run: &dyn Run, dir: &Path) -> bool {
    let read = git(run, dir, &["rev-parse", "--abbrev-ref", "HEAD"]).and_then(|head| match head.trim() {
        "" | "HEAD" => Ok(false),
        branch => git(run, dir, &["config", "--type=bool", "--default=false", "--get", &others_mr_setting(branch)])
            .map(|value| value.trim() == "true"),
    });
    read.unwrap_or_else(|error| {
        tracing::warn!("guarding the session in {}, whose branch git could not read: {}", dir.display(), without_output(&error));
        true
    })
}

fn trusted(branch: &str) -> Result<()> {
    if branch.starts_with('-') || branch.contains("..") {
        bail!("revu does not trust the branch name {}", branch.escape_debug());
    }
    Ok(())
}

/// Origin's `branch` fetched again, a force-push included.
fn fetch(run: &dyn Run, repo: &Path, branch: &str) -> Result<String> {
    run.output(&git_call(repo, &["fetch", "origin", &format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")]).slow())
}

/// Why no session starts: the remote has no such branch, or whatever else git said.
fn not_fetched(branch: &str, why: anyhow::Error) -> anyhow::Error {
    if format!("{why:#}").contains(NO_SUCH_BRANCH) {
        return anyhow!("no session started: the branch `{branch}` is not on origin: it lives on a fork, or was deleted after the merge");
    }
    why.context(format!("no session started: the branch `{branch}` could not be fetched from origin"))
}

/// How the local `branch` stands against origin's, when it is not level with it or ahead of it.
fn notice(run: &dyn Run, repo: &Path, branch: &str) -> Option<String> {
    let counted = git(run, repo, &["rev-list", "--left-right", "--count", &format!("{branch}...origin/{branch}")]).ok()?;
    let mut counts = counted.split_whitespace().map(str::parse::<u32>);
    let (ahead, behind) = (counts.next()?.ok()?, counts.next()?.ok()?);
    let commits = if behind == 1 { "commit" } else { "commits" };
    match (ahead, behind) {
        (_, 0) => None,
        (0, _) => Some(format!("its branch is {behind} {commits} behind origin: pull before you trust it")),
        (_, _) => Some("its branch and origin's have gone separate ways: revu left it as it is".to_owned()),
    }
}

/// The main checkout of the repository `dir` is in, which git lists first: started in a worktree,
/// revu still adds the next one beside it and not inside it.
pub(super) fn main_checkout(run: &dyn Run, dir: &Path) -> Result<PathBuf> {
    let listed = git(run, dir, &["worktree", "list", "--porcelain"])?;
    listed.lines().find_map(|line| line.strip_prefix("worktree ")).map(PathBuf::from).context("`git worktree list` named no worktree")
}

/// A linked worktree, never the main checkout, and the branch checked out in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Linked {
    pub(super) dir: PathBuf,
    pub(super) branch: String,
}

/// The linked worktrees of `repo` whose folder is there, those with a detached `HEAD` left out.
pub(super) fn linked(run: &dyn Run, repo: &Path) -> Result<Vec<Linked>> {
    let listed = git(run, repo, &["worktree", "list", "--porcelain"])?;
    let linked = |worktree: &str| {
        let line = |field: &str| worktree.lines().find_map(|line| line.strip_prefix(field));
        let branch = line("branch refs/heads/").filter(|_| line("prunable").is_none())?;
        Some(Linked { dir: line("worktree ")?.into(), branch: branch.to_owned() })
    };
    Ok(listed.split("\n\n").skip(1).filter_map(linked).collect())
}

fn git_call(repo: &Path, args: &[&str]) -> Call {
    Call::new(&[&["git"], args].concat()).in_dir(repo)
}

fn git(run: &dyn Run, repo: &Path, args: &[&str]) -> Result<String> {
    run.output(&git_call(repo, args))
}

/// Where `git worktree list --porcelain` has a branch checked out.
enum Listed {
    In(PathBuf),
    /// In a folder deleted since, which git marks `prunable` until `git worktree prune` forgets it.
    Gone,
    Nowhere,
}

/// The worktree whose `branch` line names `branch`, in what `git worktree list --porcelain` printed.
fn checked_out(listed: &str, branch: &str) -> Listed {
    let wanted = format!("branch refs/heads/{branch}");
    let Some(worktree) = listed.split("\n\n").find(|worktree| worktree.lines().any(|line| line == wanted)) else {
        return Listed::Nowhere;
    };
    if worktree.lines().any(|line| line.starts_with("prunable")) {
        return Listed::Gone;
    }
    worktree.lines().find_map(|line| line.strip_prefix("worktree ")).map_or(Listed::Nowhere, |dir| Listed::In(dir.into()))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{HEAD, IS_MARKED, MARK, REPO, Script, on_checkout};
    use super::*;

    const LISTED: &str = "worktree /code/widgets\nHEAD aaaa\nbranch refs/heads/main\n\nworktree /code/widgets/.claude/worktrees/fix+cache\nHEAD bbbb\nbranch refs/heads/fix/cache\n\nworktree /code/widgets/.claude/worktrees/old\nHEAD cccc\ndetached\n";
    const LIST: &str = "git worktree list --porcelain";
    const FETCH: &str = "git fetch origin +refs/heads/feat/checkout:refs/remotes/origin/feat/checkout";
    const NEW: &str = "/code/widgets/.claude/worktrees/feat+checkout";
    const REVIEWED: &str = "/code/widgets/.claude/worktrees/.review+42";

    fn listed() -> Script {
        Script::default().says("git worktree list", LISTED)
    }

    fn only_on_origin() -> Script {
        listed().fails("git rev-parse", "`git rev-parse` failed: no message")
    }

    #[test]
    fn a_branch_already_checked_out_reuses_its_folder_the_main_checkout_included() {
        let script = listed().says("git rev-list", "0\t0\n");
        let folder = on_branch(&script, Path::new(REPO), "fix/cache").unwrap();
        assert_eq!(folder, Folder { dir: "/code/widgets/.claude/worktrees/fix+cache".into(), notice: None });
        assert_eq!(on_branch(&script, Path::new(REPO), "main").unwrap().dir, PathBuf::from(REPO));
        let lines = script.lines();
        assert_eq!(
            lines[..3],
            [
                LIST,
                "git fetch origin +refs/heads/fix/cache:refs/remotes/origin/fix/cache",
                "git rev-list --left-right --count fix/cache...origin/fix/cache"
            ]
        );
        assert!(!lines.iter().any(|line| line.starts_with("git worktree add")), "nothing is added");
    }

    #[test]
    fn a_worktree_whose_folder_was_deleted_is_pruned_and_the_branch_gets_a_new_one() {
        let stale = "worktree /code/widgets\nHEAD aaaa\nbranch refs/heads/main\n\nworktree /code/widgets/.claude/worktrees/feat+checkout\nHEAD bbbb\nbranch refs/heads/feat/checkout\nprunable gitdir file points to non-existent location\n";
        let script = Script::default().says("git worktree list", stale).says("git rev-list", "0\t0\n");
        let folder = on_branch(&script, Path::new(REPO), "feat/checkout").unwrap();
        assert_eq!(folder, Folder { dir: NEW.into(), notice: None });
        let add = "git worktree add /code/widgets/.claude/worktrees/feat+checkout feat/checkout";
        let count = "git rev-list --left-right --count feat/checkout...origin/feat/checkout";
        assert_eq!(
            script.lines(),
            [LIST, FETCH, "git worktree prune", "git rev-parse --verify --quiet refs/heads/feat/checkout", add, count]
        );
    }

    #[test]
    fn a_branch_found_behind_origin_or_apart_from_it_is_left_alone_and_the_toast_says_so() {
        let stands = |counts: &str| on_branch(&listed().says("git rev-list", counts), Path::new(REPO), "fix/cache").unwrap().notice;
        assert_eq!(stands("0\t3\n").as_deref(), Some("its branch is 3 commits behind origin: pull before you trust it"));
        assert_eq!(stands("0\t1\n").as_deref(), Some("its branch is 1 commit behind origin: pull before you trust it"));
        assert_eq!(stands("2\t5\n").as_deref(), Some("its branch and origin's have gone separate ways: revu left it as it is"));
        assert_eq!(stands("2\t0\n"), None, "ahead of origin is the reader's own work");
        assert_eq!(stands("nonsense"), None);
        let unreachable = listed().fails("git fetch", "`git fetch` failed: fatal: unable to access");
        let folder = on_branch(&unreachable, Path::new(REPO), "fix/cache").unwrap();
        assert_eq!(folder.notice, None, "origin did not answer: nothing to compare with");
        assert!(!unreachable.lines().iter().any(|line| line.starts_with("git rev-list")));
    }

    #[test]
    fn a_branch_the_checkout_holds_gets_a_worktree_as_it_is_never_moved() {
        let script = listed().says("git rev-list", "0\t4\n");
        let folder = on_branch(&script, Path::new(REPO), "feat/checkout").unwrap();
        assert_eq!(folder.dir, PathBuf::from(NEW));
        assert!(folder.notice.unwrap().contains("4 commits behind origin"));
        let add = "git worktree add /code/widgets/.claude/worktrees/feat+checkout feat/checkout";
        let count = "git rev-list --left-right --count feat/checkout...origin/feat/checkout";
        assert_eq!(script.lines(), [LIST, FETCH, "git rev-parse --verify --quiet refs/heads/feat/checkout", add, count]);
    }

    #[test]
    fn a_branch_only_origin_holds_is_fetched_over_a_rewritten_one_and_the_worktree_starts_from_it() {
        let script = only_on_origin();
        let folder = on_branch(&script, Path::new(REPO), "feat/checkout").unwrap();
        assert_eq!(folder, Folder { dir: NEW.into(), notice: None });
        let add = "git worktree add -b feat/checkout /code/widgets/.claude/worktrees/feat+checkout origin/feat/checkout";
        assert_eq!(script.lines(), [LIST, FETCH, "git rev-parse --verify --quiet refs/heads/feat/checkout", add]);
        assert!(FETCH.contains(" +refs/heads/"), "the + lets a force-pushed branch replace the one fetched before");
        assert!(script.calls().iter().all(|call| call.dir.as_deref() == Some(Path::new(REPO))), "git runs in the checkout");
    }

    #[test]
    fn a_branch_origin_does_not_have_starts_nothing_and_says_it_is_on_a_fork_or_deleted() {
        let script = only_on_origin().fails("git fetch", "`git fetch` failed: fatal: couldn't find remote ref refs/heads/feat/checkout");
        let err = format!("{:#}", on_branch(&script, Path::new(REPO), "feat/checkout").unwrap_err());
        assert_eq!(
            err,
            "no session started: the branch `feat/checkout` is not on origin: it lives on a fork, or was deleted after the merge"
        );
        assert!(!script.lines().iter().any(|line| line.starts_with("git worktree add")), "no worktree is added");
    }

    /// A review of PR `number` at `bbbb`, run against `script`.
    fn review(script: &Script, number: u64) -> Result<PathBuf> {
        let (git_ref, sha) = (format!("refs/pull/{number}/head"), Sha::parse("bbbb").unwrap());
        fresh(script, Path::new(REPO), &Head { number, git_ref: &git_ref, sha: &sha })
    }

    fn reviewed(number: u64) -> PathBuf {
        review(&Script::default(), number).unwrap()
    }

    #[test]
    fn a_review_fetches_the_mrs_own_head_and_checks_out_the_commit_its_diff_was_read_at() {
        let script = Script::default().without_folder(REVIEWED);
        assert_eq!(review(&script, 42).unwrap(), PathBuf::from(REVIEWED));
        let add = format!("git -c core.symlinks=false worktree add --detach {REVIEWED} bbbb");
        assert_eq!(script.lines(), ["git fetch --no-write-fetch-head origin refs/pull/42/head", "git worktree prune", &add]);
    }

    #[test]
    fn a_review_worktree_is_added_with_symlinks_off() {
        let script = Script::default().without_folder(REVIEWED);
        review(&script, 42).unwrap();
        let add = script.lines().into_iter().find(|line| line.contains("worktree add")).unwrap();
        assert!(add.starts_with("git -c core.symlinks=false worktree add"), "{add}");
    }

    #[test]
    fn no_branch_gets_the_folder_of_a_review() {
        let review = reviewed(42);
        for branch in ["review/feat/checkout", "review+42", "review/42", "feat/checkout"] {
            let session = on_branch(&only_on_origin(), Path::new(REPO), branch).unwrap().dir;
            assert_ne!(session, review, "{branch}");
        }
        assert!(review.file_name().unwrap().to_string_lossy().starts_with('.'), "git refuses a branch name that starts with a dot");
    }

    #[test]
    fn two_mrs_from_one_branch_get_two_review_folders() {
        assert_ne!(reviewed(42), reviewed(43));
    }

    #[test]
    fn a_folder_a_stopped_review_left_is_removed_without_force() {
        let script = Script::default();
        review(&script, 42).unwrap();
        let removes = format!("git -c core.symlinks=false worktree remove {REVIEWED}");
        assert!(script.lines().contains(&removes), "{:?}", script.lines());
        assert!(!script.lines().iter().any(|line| line.contains("--force")), "{:?}", script.lines());
    }

    #[test]
    fn a_folder_a_stopped_review_left_with_changes_stays_and_starts_no_review() {
        let dirty = Script::default()
            .fails("git -c core.symlinks=false worktree remove", "`git worktree` failed: fatal: contains modified or untracked files");
        let err = format!("{:#}", review(&dirty, 42).unwrap_err());
        assert!(err.starts_with(&format!("no quick review: revu leaves {REVIEWED} as it is")), "{err}");
        assert!(!dirty.lines().iter().any(|line| line.contains("worktree add")), "nothing replaces it");
    }

    #[test]
    fn an_mr_head_origin_cannot_give_starts_no_review() {
        let script = Script::default().fails("git fetch", "`git fetch` failed: fatal: couldn't find remote ref refs/pull/42/head");
        let err = format!("{:#}", review(&script, 42).unwrap_err());
        assert!(err.starts_with("no quick review: origin's `refs/pull/42/head` could not be fetched"), "{err}");
        assert_eq!(script.lines().len(), 1, "nothing else runs");
    }

    #[test]
    fn removing_a_review_worktree_that_is_gone_only_prunes() {
        let script = Script::default().without_folder(REVIEWED);
        remove(&script, Path::new(REPO), Path::new(REVIEWED)).unwrap();
        assert_eq!(script.lines(), ["git worktree prune"]);
    }

    #[test]
    fn any_other_fetch_failure_gives_gits_own_reason_and_no_guess() {
        let rejected = "`git fetch` failed: ! [rejected] feat/checkout -> origin/feat/checkout  (non-fast-forward)";
        let script = only_on_origin().fails("git fetch", rejected);
        let err = format!("{:#}", on_branch(&script, Path::new(REPO), "feat/checkout").unwrap_err());
        assert_eq!(err, format!("no session started: the branch `feat/checkout` could not be fetched from origin: {rejected}"));
        assert!(!err.contains("fork"));
    }

    #[test]
    fn the_fetch_and_the_new_worktree_get_the_long_limit_and_a_stuck_fetch_starts_nothing() {
        let script = only_on_origin();
        on_branch(&script, Path::new(REPO), "feat/checkout").unwrap();
        let limits: Vec<u64> = script.calls().iter().map(|call| call.limit.as_secs()).collect();
        assert_eq!(limits, [15, 120, 15, 120], "{:?}", script.lines());
        let stuck = only_on_origin().fails("git fetch", "`git fetch` took longer than 120s: revu stopped it");
        let err = format!("{:#}", on_branch(&stuck, Path::new(REPO), "feat/checkout").unwrap_err());
        assert!(err.starts_with("no session started") && err.ends_with("revu stopped it"), "{err}");
    }

    #[test]
    fn a_worktree_gives_the_main_checkout_and_a_folder_git_does_not_know_gives_gits_reason() {
        let script = listed();
        let worktree = Path::new("/code/widgets/.claude/worktrees/fix+cache");
        assert_eq!(main_checkout(&script, worktree).unwrap(), PathBuf::from(REPO));
        assert_eq!(script.calls()[0].dir.as_deref(), Some(worktree));
        let unknown = Script::default().fails("git worktree list", "not a git repository");
        assert_eq!(main_checkout(&unknown, Path::new("/tmp/elsewhere")).unwrap_err().to_string(), "not a git repository");
    }

    #[test]
    fn the_worktree_revu_adds_for_someone_elses_branch_is_marked() {
        let script = Script::default();
        mark_as_others_mr(&script, Path::new(REPO), "feat/checkout", Path::new(NEW)).unwrap();
        assert_eq!(script.lines(), [MARK]);
    }

    #[test]
    fn the_main_checkout_or_a_worktree_of_my_own_on_that_branch_is_never_marked() {
        let script = Script::default();
        for dir in [REPO, "/code/widgets/.claude/worktrees/mine"] {
            mark_as_others_mr(&script, Path::new(REPO), "feat/checkout", Path::new(dir)).unwrap();
        }
        assert_eq!(script.lines(), [] as [String; 0]);
    }

    #[test]
    fn a_folder_on_a_marked_branch_holds_someone_elses_mr() {
        assert!(holds_others_mr(&on_checkout().says(IS_MARKED, "true\n"), Path::new(NEW)));
    }

    #[test]
    fn a_folder_on_an_unmarked_branch_does_not_hold_someone_elses_mr() {
        let script = on_checkout().says(IS_MARKED, "false\n");
        assert!(!holds_others_mr(&script, Path::new(NEW)));
        assert_eq!(script.lines(), [HEAD, IS_MARKED]);
    }

    #[test]
    fn a_folder_on_a_detached_head_does_not_hold_someone_elses_mr() {
        let script = Script::default().says(HEAD, "HEAD\n");
        assert!(!holds_others_mr(&script, Path::new(NEW)));
        assert_eq!(script.lines(), [HEAD]);
    }

    #[test]
    fn a_folder_whose_branch_or_mark_git_cannot_read_counts_as_someone_elses() {
        assert!(holds_others_mr(&Script::default().fails(HEAD, "not a git repository"), Path::new(NEW)));
        assert!(holds_others_mr(&on_checkout().fails(IS_MARKED, "bad config line 3"), Path::new(NEW)));
    }

    #[test]
    fn a_branch_name_that_reads_as_a_flag_or_climbs_out_is_refused_before_git_runs() {
        let script = Script::default();
        for branch in ["--upload-pack=x", "a/../../b"] {
            assert!(on_branch(&script, Path::new(REPO), branch).is_err(), "{branch}");
        }
        assert_eq!(script.lines(), [] as [String; 0]);
    }
}

//! Opening an MR: painted from the cache, fetched again, built into a `Review`, and loaded ahead of time.
use super::saves::Saves;
use super::{Homes, drafts, read_cache, run_blocking, warn_stopped, write_cache};
use crate::cache::{Entry, keys};
use crate::diff::fold::{FoldGlob, FoldState};
use crate::forge::{
    Coverage, DiffFile, Discussion, Draft as HeldDraft, Forge, JobReports, MergedCoverage, Mr, MrKey, NoCoverage, Refs, Sha, local,
};
use crate::log::OrWarn as _;
use crate::review::{Draft, Review};
use crate::tui::app::{self, Ahead, Incoming};
use crate::tui::lanes::Lanes;
use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};

/// How many MRs load ahead at once: enough to fill the cache soon, few enough to leave the network to the reader.
const AHEAD: usize = 2;

#[derive(Clone)]
pub(in crate::tui) struct Reviews {
    pub(super) homes: Arc<Homes>,
    pub(super) saves: Saves,
    pub(super) fold_globs: Vec<FoldGlob>,
    /// MRs being opened right now, counted by every task: loading ahead waits while there are any.
    pub(super) opening: Arc<AtomicUsize>,
    pub(super) ahead: LoadingAhead,
}

/// Loading ahead across every plan the loop sends, as one queue.
#[derive(Clone)]
pub(super) struct LoadingAhead {
    /// Shared by every task, so plans that overlap still load `AHEAD` MRs at once in all.
    slots: Arc<Semaphore>,
    /// An MR loading ahead holds its lane, so a plan naming it again skips it instead of fetching it twice.
    lanes: Lanes,
}

impl Default for LoadingAhead {
    fn default() -> Self {
        Self { slots: Arc::new(Semaphore::new(AHEAD)), lanes: Lanes::default() }
    }
}

/// The right to load one MR ahead, given back when the load ends, fails or is dropped.
struct Turn {
    _slot: OwnedSemaphorePermit,
    _lane: OwnedMutexGuard<()>,
}

impl LoadingAhead {
    /// Waits for a free slot, then `None` when `key` is loading ahead already. The lane is taken last,
    /// so a plan waiting for its slot never makes a newer plan skip the MR. The slots never close.
    async fn take_turn(&self, key: &MrKey) -> Option<Turn> {
        let slot = Arc::clone(&self.slots).acquire_owned().await.ok()?;
        let lane = self.lanes.try_enter(key)?;
        Some(Turn { _slot: slot, _lane: lane })
    }
}

/// What opening an MR fetches.
struct Fetched {
    mr: Mr,
    diffs: Vec<DiffFile>,
    discussions: Vec<Discussion>,
    /// The drafts the forge holds for me.
    drafts: Vec<HeldDraft>,
}

/// Counts an MR being opened for as long as it lives, so loading ahead steps aside.
pub(in crate::tui) struct Opening(Arc<AtomicUsize>);

impl Drop for Opening {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Reviews {
    /// Counts an MR as being opened until the returned guard drops.
    pub(in crate::tui) fn start_opening(&self) -> Opening {
        self.opening.fetch_add(1, Ordering::SeqCst);
        Opening(Arc::clone(&self.opening))
    }

    pub(in crate::tui) fn open_cached(&self, key: &MrKey) -> Option<Incoming> {
        if key.is_local() {
            return None;
        }
        let cache = self.homes.cache_to_read(key)?;
        let mr: Entry<Mr> = cache.read_entry(&keys::mr(key))?;
        let diffs: Vec<DiffFile> = cache.read(&keys::diffs(key, &mr.value.refs.head))?;
        let discussions: Vec<Discussion> = cache.read(&keys::discussions(key)).unwrap_or_default();
        let drafts: Vec<HeldDraft> = cache.read(&keys::drafts(key)).unwrap_or_default();
        let age = mr.age(Utc::now());
        let review = self.build(key, mr.value, &diffs, discussions, &drafts);
        Some(Incoming::Review { key: key.clone(), review: Box::new(review), cached: Some(age) })
    }

    /// Opening with nothing painted: a worktree that cannot be read opens empty and says why, so the pane agrees with the cursor.
    pub(in crate::tui) async fn open_fresh(&self, key: MrKey) -> Result<Incoming> {
        let answer = self.fetch_review(key.clone()).await;
        let (Err(failed), Ok(Forge::Local(client))) = (&answer, self.homes.forge_of(&key)) else { return answer };
        let mr = client.mr_saying(&key, failed.to_string()).await?;
        self.reviewed(key, Fetched { mr, diffs: vec![], discussions: vec![], drafts: vec![] }).await
    }

    pub(in crate::tui) async fn fetch_review(&self, key: MrKey) -> Result<Incoming> {
        let fetched = self.fetch(&key).await?;
        self.reviewed(key, fetched).await
    }

    /// The MR alone while its head is still `head`: no diffs, threads or drafts fetched, nothing highlighted again.
    /// Once the head moved, the review is built again, with the new head's diffs from the cache when loading ahead put them there.
    pub(in crate::tui) async fn poll_review(&self, key: MrKey, head: &Sha) -> Result<Incoming> {
        let forge = self.homes.forge_of(&key)?;
        let mr = forge.mr(&key).await?;
        if &mr.refs.head == head {
            // Looked at every 2s, and read nowhere: no state.json write for a look that found nothing.
            if key.is_local() {
                return Ok(Incoming::Mr { key, mr: Box::new(mr) });
            }
            let (wanted, kept) = (key.clone(), mr.clone());
            run_blocking(self, move |reviews| {
                reviews.homes.cache_of(&wanted).and_then(|cache| cache.write_entry(&keys::mr(&wanted), &kept)).or_warn("caching the MR");
                reviews.saves.mark_opened(&wanted);
            })
            .await?;
            return Ok(Incoming::Mr { key, mr: Box::new(mr) });
        }
        let (diffs, discussions, drafts) =
            tokio::try_join!(self.diffs_at(&key, &mr.refs.head), forge.discussions(&key), drafts::held(&self.homes, &key))?;
        self.reviewed(key, Fetched { mr, diffs, discussions, drafts }).await
    }

    /// Opening over a painted cache: the MR, its threads and drafts read at once. While the head is still the painted
    /// `head`, no diff is read and the painted one stays; once it moved, the review is built again.
    pub(in crate::tui) async fn reopen(&self, key: MrKey, head: &Sha) -> Result<Incoming> {
        let forge = self.homes.forge_of(&key)?;
        let (mr, discussions, drafts) = tokio::try_join!(forge.mr(&key), forge.discussions(&key), drafts::held(&self.homes, &key))?;
        if &mr.refs.head != head {
            let diffs = self.diffs_at(&key, &mr.refs.head).await?;
            return self.reviewed(key, Fetched { mr, diffs, discussions, drafts }).await;
        }
        run_blocking(self, move |reviews| {
            reviews.keep_threads(&key, &mr, &discussions, &drafts);
            reviews.saves.mark_opened(&key);
            let drafts = drafts.iter().map(Draft::from_held).collect();
            Incoming::Threads { key, mr: Box::new(mr), discussions, drafts }
        })
        .await
    }

    /// `B` or `I`: the backend answers the new way, then the diff is read whole, since one head holds many diffs.
    pub(in crate::tui) async fn change_local(&self, key: MrKey, change: local::Change) -> Result<Incoming> {
        let Forge::Local(client) = self.homes.forge_of(&key)? else { return local::forge_only() };
        client.change(change).await?;
        self.fetch_review(key).await
    }

    pub(in crate::tui) async fn fetch_discussions(&self, key: MrKey) -> Result<Incoming> {
        let discussions = self.homes.forge_of(&key)?.discussions(&key).await?;
        let (wanted, saved) = (key.clone(), discussions.clone());
        write_cache("caching the threads", &self.homes, move |homes| homes.cache_of(&wanted)?.write(&keys::discussions(&wanted), &saved))
            .await;
        Ok(Incoming::Discussions { key, discussions })
    }

    /// Sends where the reader left `key` last time, when a place was saved.
    pub(in crate::tui) async fn resume(&self, key: &MrKey, send: &impl Fn(Incoming)) {
        let wanted = key.clone();
        if let Ok(Some(spot)) = run_blocking(&self.saves, move |saves| saves.state(&wanted).spot).await {
            send(Incoming::Resume { key: key.clone(), spot });
        }
    }

    /// The diffs of `head`, which never change once pushed: from the cache when it holds them.
    async fn diffs_at(&self, key: &MrKey, head: &Sha) -> Result<Vec<DiffFile>> {
        if key.is_local() {
            return self.homes.forge_of(key)?.diffs(key).await;
        }
        match self.cached(key, keys::diffs(key, head)).await {
            Some(diffs) => Ok(diffs),
            None => self.homes.forge_of(key)?.diffs(key).await,
        }
    }

    /// What the tests ran of the files the reader sees, whose diff was read at `refs`, or why that is not known.
    /// Only a final answer is cached whole: a reason may go away, with a pipeline that ends or a job run again. One that a
    /// job run again may change keeps its reports, so asking again downloads those of new jobs alone. An answer that failed keeps none.
    pub(in crate::tui) async fn coverage(&self, key: &MrKey, refs: &Refs) -> Result<Result<Coverage, NoCoverage>> {
        let shown = self.diffs_at(key, &refs.head).await?;
        let diff = digest(&shown);
        let (whole, by_job) = (keys::coverage(key, &refs.head, &diff), keys::job_reports(key, &refs.head, &diff));
        if let Some(coverage) = self.cached(key, whole.clone()).await {
            return Ok(Ok(coverage));
        }
        let known: JobReports = self.cached(key, by_job.clone()).await.unwrap_or_default();
        let forge = self.homes.forge_of(key)?;
        let MergedCoverage { coverage, reports } = match forge.coverage(key, refs, &shown, &known).await? {
            Ok(merged) => merged,
            Err(reason) => return Ok(Err(reason)),
        };
        ensure_same_diff(forge, key, &refs.head, &shown).await?;
        if coverage.is_final() {
            self.keep_coverage(key, whole, coverage.clone()).await;
        } else if reports != known {
            self.keep_coverage(key, by_job, reports).await;
        }
        Ok(Ok(coverage))
    }

    /// What the cache of the host of `key` holds under the name `entry`.
    async fn cached<T: DeserializeOwned + Send + 'static>(&self, key: &MrKey, entry: String) -> Option<T> {
        let wanted = key.clone();
        read_cache(&self.homes, move |homes| homes.cache_to_read(&wanted)?.read(&entry)).await
    }

    async fn keep_coverage<T: Serialize + Send + 'static>(&self, key: &MrKey, entry: String, value: T) {
        let wanted = key.clone();
        write_cache("caching the coverage", &self.homes, move |homes| homes.cache_of(&wanted)?.write(&entry, &value)).await;
    }

    /// What the commit `sha` changed, as a review of `at`: no thread and no draft, and nothing the reader saved for the MR.
    /// A commit's diff never changes, so the cache serves it for as long as it keeps the MR.
    pub(in crate::tui) async fn commit_diff(&self, key: &MrKey, sha: &Sha, at: Mr) -> Result<Review> {
        let cache_key = keys::commit_diff(key, sha);
        let cached: Option<Vec<DiffFile>> = self.cached(key, cache_key.clone()).await;
        let fresh = cached.is_none();
        let files = match cached {
            Some(files) => files,
            None => self.homes.forge_of(key)?.commit_diff(key, sha).await?,
        };
        let wanted = key.clone();
        run_blocking(self, move |reviews| {
            if fresh {
                reviews.homes.cache_of(&wanted).and_then(|cache| cache.write(&cache_key, &files)).or_warn("caching the commit's diff");
            }
            let review = Review::new(at, &files, vec![], &reviews.fold_globs);
            review.colour_first_screen();
            review
        })
        .await
    }

    /// What a fetch brought, kept in the cache and built into a review off the loop.
    async fn reviewed(&self, key: MrKey, fetched: Fetched) -> Result<Incoming> {
        run_blocking(self, move |reviews| {
            reviews.keep(&key, &fetched);
            reviews.saves.mark_opened(&key);
            let Fetched { mr, diffs, discussions, drafts } = fetched;
            let review = reviews.build(&key, mr, &diffs, discussions, &drafts);
            Incoming::Review { key, review: Box::new(review), cached: None }
        })
        .await
    }

    /// Everything opening an MR needs, from the forge.
    async fn fetch(&self, key: &MrKey) -> Result<Fetched> {
        let forge = self.homes.forge_of(key)?;
        let (mr, diffs, discussions, drafts) =
            tokio::try_join!(forge.mr(key), forge.diffs(key), forge.discussions(key), drafts::held(&self.homes, key))?;
        Ok(Fetched { mr, diffs, discussions, drafts })
    }

    /// Writes what a fetch brought where opening reads it; a failed write only costs a later fetch.
    fn keep(&self, key: &MrKey, fetched: &Fetched) {
        if key.is_local() {
            return;
        }
        self.homes
            .cache_of(key)
            .and_then(|cache| cache.write(&keys::diffs(key, &fetched.mr.refs.head), &fetched.diffs))
            .or_warn("caching the diffs");
        self.keep_threads(key, &fetched.mr, &fetched.discussions, &fetched.drafts);
    }

    /// Writes what changes at a head the cache already holds the diffs of.
    fn keep_threads(&self, key: &MrKey, mr: &Mr, discussions: &[Discussion], drafts: &[HeldDraft]) {
        let Some(cache) = self.homes.cache_of(key).inspect_err(|e| tracing::warn!("caching the threads failed: {e:#}")).ok() else {
            return;
        };
        cache.write_entry(&keys::mr(key), mr).or_warn("caching the MR");
        cache.write(&keys::discussions(key), discussions).or_warn("caching the threads");
        cache.write(&keys::drafts(key), drafts).or_warn("caching the drafts");
    }

    /// Loads one MR into the cache ahead of time, quietly, once its turn comes. It never marks the MR
    /// opened, so its activity dot stays; it skips an MR already loading ahead, and steps aside while
    /// an MR is being opened or requests run low.
    pub(in crate::tui) async fn load_ahead(&self, ahead: Ahead) {
        let Some(_turn) = self.ahead.take_turn(&ahead.key).await else { return };
        let busy = self.opening.load(Ordering::SeqCst) > 0;
        let forge = match self.homes.forge_of(&ahead.key) {
            Ok(forge) => forge,
            Err(e) => return tracing::warn!("loading ahead failed: {e:#}"),
        };
        let low = forge.rate().remaining.is_some_and(|left| left < app::prefetch::SPARE);
        let (wanted, seen) = (ahead.key.clone(), ahead.updated_at);
        if busy || low || run_blocking(self, move |reviews| reviews.is_fresh(&wanted, seen)).await.inspect_err(warn_stopped).unwrap_or(true)
        {
            return;
        }
        if let Ok(fetched) = Box::pin(self.fetch(&ahead.key)).await {
            let key = ahead.key;
            run_blocking(self, move |reviews| reviews.keep(&key, &fetched)).await.or_warn("loading ahead");
        }
    }

    /// The cache already holds this MR as the queue last saw it, diff included.
    fn is_fresh(&self, key: &MrKey, seen: DateTime<Utc>) -> bool {
        let Some(cache) = self.homes.cache_to_read(key) else { return false };
        cache
            .read_entry::<Mr>(&keys::mr(key))
            .is_some_and(|mr| mr.value.updated_at >= seen && cache.has(&keys::diffs(key, &mr.value.refs.head)))
    }

    fn build(&self, key: &MrKey, mr: Mr, diffs: &[DiffFile], discussions: Vec<Discussion>, drafts: &[HeldDraft]) -> Review {
        let state = self.saves.state(key);
        let review = Review::new(mr, diffs, discussions, &self.fold_globs);
        let fold = merged_fold(review.fold.clone(), state.fold);
        let viewed = review.still_viewed(&state.viewed_files);
        let review = review
            .with_fold(fold)
            .with_viewed(viewed)
            .with_side_by_side(state.side_by_side)
            .with_drafts(drafts.iter().map(Draft::from_held).collect());
        review.colour_first_screen();
        review
    }
}

/// Names the lines of `files`: equal digests mean the same diff.
fn digest(files: &[DiffFile]) -> String {
    let mut hash = sha1_smol::Sha1::new();
    for part in files.iter().flat_map(|file| [&file.new_path, &file.diff]) {
        hash.update(part.as_bytes());
        hash.update(b"\0");
    }
    hash.digest().to_string()
}

/// Fails unless `shown` is the diff of `head`. Opening reads both at once, so a push between the two pairs the diff of
/// one head with the name of the other, and coverage would then mark the wrong lines. Reading the diff, then the MR again
/// tells: the head was already `head` before, so the diff read between is its own.
async fn ensure_same_diff(forge: &Forge, key: &MrKey, head: &Sha, shown: &[DiffFile]) -> Result<()> {
    let now = forge.diffs(key).await?;
    let is_same = forge.mr(key).await?.refs.head == *head && digest(&now) == digest(shown);
    ensure!(is_same, "the diff changed while it was read · r reads it again");
    Ok(())
}

/// What the reader folded wins over the defaults, file by file.
fn merged_fold(initial: FoldState, saved: FoldState) -> FoldState {
    let mut files = initial.files;
    files.extend(saved.files);
    let mut hunks = initial.hunks;
    hunks.extend(saved.hunks);
    FoldState { files, hunks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::fold::Fold;
    use crate::forge::LineCoverage;
    use crate::forge::gitlab::fixture::key;
    use crate::tui::backend::MrState;
    use crate::tui::backend::test_support::{homes_in, homes_on, mount_mr};
    use std::collections::BTreeMap;

    fn reviews(homes: Homes) -> Reviews {
        let homes = Arc::new(homes);
        Reviews {
            saves: Saves::new(Arc::clone(&homes)),
            homes,
            fold_globs: vec![],
            opening: Arc::default(),
            ahead: LoadingAhead::default(),
        }
    }

    fn ahead(updated: &str) -> Ahead {
        Ahead { key: key(), updated_at: updated.parse().unwrap() }
    }

    #[test]
    fn saved_folds_win_over_the_defaults() {
        let mut initial = FoldState::default();
        initial.files.insert("Cargo.lock".into(), Fold::Closed);
        let mut saved = FoldState::default();
        saved.files.insert("src/a.rs".into(), Fold::Closed);
        let merged = merged_fold(initial, saved);
        assert!(!merged.file_is_open("Cargo.lock"));
        assert!(!merged.file_is_open("src/a.rs"));
    }

    const LOCK_DIFF: &str = "@@ -1 +1 @@\n-a\n+b\n";

    /// A review of `Cargo.lock` alone, its change being `diff`, built over the saved state.
    fn built_with_lock(reviews: &Reviews, diff: &str) -> Review {
        let mr = serde_json::from_str::<Entry<Mr>>(include_str!("fixtures/mr.json")).unwrap().value;
        let lock = DiffFile { diff: diff.into(), old_path: "Cargo.lock".into(), new_path: "Cargo.lock".into(), ..DiffFile::default() };
        reviews.build(&key(), mr, &[lock], vec![], &[])
    }

    /// The reader opened `Cargo.lock`, folded by default, when its change was `LOCK_DIFF`.
    fn reviews_with_lock_opened(dir: &std::path::Path) -> Reviews {
        let reviews = Reviews { fold_globs: vec!["*.lock".into()], ..reviews(homes_in(dir)) };
        let folded = built_with_lock(&reviews, LOCK_DIFF).fold;
        assert!(!folded.file_is_open("Cargo.lock"));
        let opened = MrState { fold: folded.with_file("Cargo.lock", Fold::Open), ..MrState::default() };
        reviews.saves.save_state(&key(), 1, opened).unwrap();
        reviews
    }

    #[test]
    fn a_file_folded_by_default_and_opened_by_the_reader_reopens_open() {
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews_with_lock_opened(dir.path());
        let reopened = built_with_lock(&reviews, LOCK_DIFF);
        assert!(reopened.fold.file_is_open("Cargo.lock"));
        assert!(reopened.auto_folded.contains("Cargo.lock"), "it still counts as folded by default");
    }

    #[test]
    fn a_file_opened_by_the_reader_stays_open_when_a_push_changes_it() {
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews_with_lock_opened(dir.path());
        assert!(built_with_lock(&reviews, "@@ -1 +1 @@\n-a\n+c\n").fold.file_is_open("Cargo.lock"));
    }

    #[tokio::test]
    async fn loading_ahead_fills_the_cache_opening_reads_without_marking_the_mr_opened() {
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [1; 5]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        reviews.load_ahead(ahead("2026-09-22T09:00:00Z")).await;
        let Some(Incoming::Review { cached, .. }) = reviews.open_cached(&key()) else { panic!("opening paints from the cache") };
        assert!(cached.is_some());
        assert_eq!(reviews.saves.state(&key()).opened_at, None, "loading ahead never hides the activity dot");
    }

    #[tokio::test]
    async fn an_mr_of_a_host_with_no_login_never_paints_the_main_hosts_cached_mr_of_the_same_name() {
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [1; 5]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        reviews.load_ahead(ahead("2026-09-22T09:00:00Z")).await;
        let gone = MrKey { host: crate::forge::Where::Other("gone.acme.test".into()), ..key() };
        assert!(reviews.open_cached(&key()).is_some());
        assert_eq!(reviews.open_cached(&gone), None);
    }

    #[test]
    fn an_mr_of_a_host_with_no_login_is_marked_opened_in_no_cache() {
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_in(dir.path()));
        let gone = MrKey { host: crate::forge::Where::Other("gone.acme.test".into()), ..key() };
        reviews.saves.mark_opened(&gone);
        assert_eq!(std::fs::read_dir(dir.path()).map_or(0, Iterator::count), 0);
        assert_eq!(reviews.saves.state(&gone).opened_at, None);
    }

    #[tokio::test]
    async fn a_commit_diff_is_read_once_then_served_from_the_cache_under_its_own_name() {
        use wiremock::matchers::{method, path};
        let server = wiremock::MockServer::start().await;
        let files = serde_json::json!([{"diff": "@@ -1 +1 @@\n-a\n+b\n", "old_path": "a.rs", "new_path": "a.rs"}]);
        wiremock::Mock::given(method("GET"))
            .and(path("/api/v4/projects/acme%2Fwidgets/repository/commits/c3c3/diff"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(files))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        let at = serde_json::from_str::<Entry<Mr>>(include_str!("fixtures/mr.json")).unwrap().value;
        for _ in 0..2 {
            let review = reviews.commit_diff(&key(), &"c3c3".into(), at.clone()).await.unwrap();
            assert_eq!(review.files[0].new_path, "a.rs");
        }
        assert!(reviews.homes.cache.has(&keys::commit_diff(&key(), &"c3c3".into())));
        assert!(!reviews.homes.cache.has(&keys::diffs(&key(), &"c3c3".into())), "never where the diffs of the MR are kept");
    }

    #[tokio::test]
    async fn a_cache_as_new_as_the_queue_is_not_fetched_again_and_a_newer_change_is() {
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [2; 5]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        reviews.load_ahead(ahead("2026-09-22T09:00:00Z")).await;
        reviews.load_ahead(ahead("2026-09-22T09:00:00Z")).await;
        reviews.load_ahead(ahead("2026-09-22T10:00:00Z")).await;
    }

    #[tokio::test]
    async fn a_poll_reads_only_the_mr_while_the_head_stays_and_a_new_heads_diffs_come_from_the_cache() {
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [2, 2, 0, 1, 1]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        let Ok(Incoming::Mr { mr, .. }) = reviews.poll_review(key(), &"bbbb".into()).await else { panic!("the head did not move") };
        assert_eq!(mr.refs.head.as_str(), "bbbb");
        assert!(reviews.saves.state(&key()).opened_at.is_some());
        reviews.homes.cache.write(&keys::diffs(&key(), &"bbbb".into()), &Vec::<DiffFile>::new()).unwrap();
        let Ok(Incoming::Review { review, cached: None, .. }) = reviews.poll_review(key(), &"aaaa".into()).await else {
            panic!("the head moved")
        };
        assert!(review.files.is_empty(), "the diffs came from the cache, not the forge");
    }

    #[tokio::test]
    async fn reopening_at_the_painted_head_reads_no_diff_and_a_moved_head_builds_the_review_again() {
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [2, 2, 0, 2, 2]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        let Ok(Incoming::Threads { mr, .. }) = reviews.reopen(key(), &"bbbb".into()).await else { panic!("the head did not move") };
        assert_eq!(mr.refs.head.as_str(), "bbbb");
        assert!(reviews.saves.state(&key()).opened_at.is_some());
        reviews.homes.cache.write(&keys::diffs(&key(), &"bbbb".into()), &Vec::<DiffFile>::new()).unwrap();
        let Ok(Incoming::Review { review, cached: None, .. }) = reviews.reopen(key(), &"aaaa".into()).await else {
            panic!("the head moved")
        };
        assert!(review.files.is_empty(), "the diffs came from the cache, not the forge");
    }

    /// A job that sent a report on `a.rs`.
    struct Reporting {
        id: u64,
        /// How many times it ran line 12.
        hits: u32,
        /// How many times its report must be downloaded.
        downloads: u64,
    }

    /// GitLab whose MR 42 passed its pipeline, with the jobs `reporting` and `others`.
    async fn mount_coverage(server: &wiremock::MockServer, reporting: &[Reporting], others: &[serde_json::Value]) {
        use serde_json::json;
        use wiremock::matchers::path;
        let sent = |job: &Reporting| json!({"id": job.id, "name": "unit", "status": "success", "artifacts": [{"file_type": "cobertura"}]});
        let jobs: serde_json::Value = reporting.iter().map(sent).chain(others.iter().cloned()).collect();
        let answers = [
            (
                "projects/acme%2Fwidgets/merge_requests/42/pipelines",
                json!([{"id": 9, "project_id": 7, "sha": "bbbb", "status": "success"}]),
            ),
            ("projects/7", json!({"path_with_namespace": "acme/widgets"})),
            ("projects/7/pipelines/9/bridges", json!([])),
            ("projects/7/pipelines/9/jobs", jobs),
        ];
        for (at, body) in answers {
            let answer = wiremock::ResponseTemplate::new(200).set_body_json(body);
            wiremock::Mock::given(path(format!("/api/v4/{at}"))).respond_with(answer).mount(server).await;
        }
        let report = crate::coverage::tests::PAY.replace("widgets/packages/pay", "widgets").replace("src/charge.ts", "a.rs");
        for job in reporting {
            let hits = format!(r#"number="12" hits="{}""#, job.hits);
            let gzipped = crate::coverage::tests::gzip(&report.replace(r#"number="12" hits="0""#, &hits));
            wiremock::Mock::given(path(format!("/api/v4/projects/7/jobs/{}/artifacts", job.id)))
                .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(gzipped))
                .expect(job.downloads)
                .mount(server)
                .await;
        }
    }

    /// The backend of a reader who sees `diff` as the one of MR 42.
    fn reviews_showing(diff: &str, server: &wiremock::MockServer, dir: &std::path::Path) -> Reviews {
        let reviews = reviews(homes_on(server, dir));
        let file = DiffFile { diff: diff.into(), old_path: "a.rs".into(), new_path: "a.rs".into(), ..DiffFile::default() };
        reviews.homes.cache.write(&keys::diffs(&key(), &"bbbb".into()), &vec![file]).unwrap();
        reviews
    }

    const HEAD_DIFF: &str = "@@ -1 +1 @@\n-a\n+b\n";

    async fn coverage_of_42(reviews: &Reviews) -> Result<Result<Coverage, NoCoverage>> {
        let refs = Refs { base: "aaaa".into(), start: "aaaa".into(), head: "bbbb".into() };
        reviews.coverage(&key(), &refs).await
    }

    fn failed_e2e() -> serde_json::Value {
        serde_json::json!({"id": 2, "name": "e2e", "status": "failed", "artifacts": []})
    }

    #[tokio::test]
    async fn a_whole_coverage_is_read_once_then_served_from_the_cache() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        mount_mr(&server, "2026-09-22T09:00:00Z", [1, 1, 1, 0, 0]).await;
        mount_coverage(&server, &[Reporting { id: 1, hits: 0, downloads: 1 }], &[]).await;
        let reviews = reviews_showing(HEAD_DIFF, &server, dir.path());
        let first = coverage_of_42(&reviews).await.unwrap().unwrap();
        assert!(first.files["a.rs"].line(12).is_some());
        assert_eq!(coverage_of_42(&reviews).await.unwrap().unwrap(), first);
    }

    #[tokio::test]
    async fn a_coverage_with_a_failed_job_downloads_no_report_twice_and_only_the_one_of_a_job_run_again() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        mount_mr(&server, "2026-09-22T09:00:00Z", [2, 2, 2, 0, 0]).await;
        mount_coverage(&server, &[Reporting { id: 1, hits: 0, downloads: 1 }], &[failed_e2e()]).await;
        let reviews = reviews_showing(HEAD_DIFF, &server, dir.path());
        let first = coverage_of_42(&reviews).await.unwrap().unwrap();
        assert_eq!((first.failed_jobs.as_slice(), first.files["a.rs"].line(12)), (&["e2e".to_owned()][..], Some(LineCoverage::NotCovered)));
        assert_eq!(coverage_of_42(&reviews).await.unwrap().unwrap(), first);
        server.verify().await;

        server.reset().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [1, 1, 1, 0, 0]).await;
        let run_again = Reporting { id: 3, hits: 5, downloads: 1 };
        mount_coverage(&server, &[Reporting { id: 1, hits: 0, downloads: 0 }, run_again], &[]).await;
        let whole = coverage_of_42(&reviews).await.unwrap().unwrap();
        assert_eq!((whole.failed_jobs.len(), whole.files["a.rs"].line(12)), (0, Some(LineCoverage::Covered)));
    }

    #[tokio::test]
    async fn reports_kept_for_one_diff_are_not_used_for_another_at_the_same_head() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        mount_mr(&server, "2026-09-22T09:00:00Z", [1, 1, 1, 0, 0]).await;
        mount_coverage(&server, &[Reporting { id: 1, hits: 0, downloads: 1 }], &[failed_e2e()]).await;
        let reviews = reviews_showing(HEAD_DIFF, &server, dir.path());
        let without_a = digest(&[DiffFile { new_path: "b.rs".into(), ..DiffFile::default() }]);
        let kept = JobReports([(crate::forge::JobId(1), BTreeMap::new())].into());
        reviews.homes.cache.write(&keys::job_reports(&key(), &"bbbb".into(), &without_a), &kept).unwrap();
        assert!(coverage_of_42(&reviews).await.unwrap().unwrap().files.contains_key("a.rs"));
    }

    #[tokio::test]
    async fn damaged_reports_in_the_cache_are_downloaded_again() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        mount_mr(&server, "2026-09-22T09:00:00Z", [2, 2, 2, 0, 0]).await;
        mount_coverage(&server, &[Reporting { id: 1, hits: 0, downloads: 2 }], &[failed_e2e()]).await;
        let reviews = reviews_showing(HEAD_DIFF, &server, dir.path());
        let first = coverage_of_42(&reviews).await.unwrap().unwrap();
        let shown: Vec<DiffFile> = reviews.homes.cache.read(&keys::diffs(&key(), &"bbbb".into())).unwrap();
        let kept = keys::job_reports(&key(), &"bbbb".into(), &digest(&shown));
        assert!(reviews.homes.cache.has(&kept));
        reviews.homes.cache.write_bytes(&kept, br#"{"1": {"a.rs": {"12": "cov"#).unwrap();
        assert_eq!(coverage_of_42(&reviews).await.unwrap().unwrap(), first);
    }

    #[tokio::test]
    async fn a_diff_that_is_not_the_one_of_the_head_gives_no_coverage() {
        let (server, dir) = (wiremock::MockServer::start().await, tempfile::tempdir().unwrap());
        mount_mr(&server, "2026-09-22T09:00:00Z", [2, 2, 2, 0, 0]).await;
        mount_coverage(&server, &[Reporting { id: 1, hits: 0, downloads: 2 }], &[]).await;
        let reviews = reviews_showing("@@ -9 +9 @@\n-old\n+push\n", &server, dir.path());
        for _ in 0..2 {
            let refused = coverage_of_42(&reviews).await.unwrap_err();
            assert_eq!(refused.to_string(), "the diff changed while it was read · r reads it again");
        }
    }

    async fn local_reviews(repo: &local::tests::Repo, cache: &std::path::Path) -> (Reviews, MrKey) {
        let (client, key) = repo.open().await;
        (reviews(Homes { forge: Forge::Local(client), cache: crate::cache::Cache::in_dir(cache), others: vec![] }), key)
    }

    #[tokio::test]
    async fn a_local_diff_keeps_its_state_and_no_diff_and_never_paints_from_the_cache() {
        let (repo, dir) = (local::tests::Repo::new(), tempfile::tempdir().unwrap());
        let (reviews, key) = local_reviews(&repo, dir.path()).await;
        let Ok(Incoming::Review { cached: None, .. }) = reviews.fetch_review(key.clone()).await else { panic!("no review") };
        let state = dir.path().join(keys::state(&key));
        assert!(state.is_file());
        let kept = std::fs::read_dir(state.parent().unwrap()).unwrap().count();
        assert_eq!(kept, 1, "only state.json");
        assert_eq!(reviews.open_cached(&key), None);
    }

    #[tokio::test]
    async fn a_worktree_opens_with_the_drafts_its_cache_keeps() {
        let (repo, dir) = (local::tests::Repo::new(), tempfile::tempdir().unwrap());
        let (reviews, key) = local_reviews(&repo, dir.path()).await;
        let note = crate::forge::NewDraft { body: "rename this".into(), ..crate::forge::NewDraft::default() };
        super::super::local_drafts::create(&reviews.homes.cache, &key, &note).unwrap();
        let Ok(Incoming::Review { review, .. }) = reviews.fetch_review(key).await else { panic!("no review") };
        assert_eq!(
            review.drafts.iter().map(|draft| (draft.id, draft.body.as_str())).collect::<Vec<_>>(),
            [(Some(crate::forge::HeldDraftId(1)), "rename this")]
        );
    }

    #[tokio::test]
    async fn a_look_at_a_still_head_writes_nothing() {
        let (repo, dir) = (local::tests::Repo::new(), tempfile::tempdir().unwrap());
        let (reviews, key) = local_reviews(&repo, dir.path()).await;
        let head = reviews.homes.forge.mr(&key).await.unwrap().refs.head;
        let Ok(Incoming::Mr { .. }) = reviews.poll_review(key, &head).await else { panic!("the head did not move") };
        assert_eq!(std::fs::read_dir(dir.path()).map_or(0, Iterator::count), 0);
    }

    #[tokio::test]
    async fn a_worktree_that_fails_to_read_opens_empty_saying_why() {
        let (repo, dir) = (local::tests::Repo::new(), tempfile::tempdir().unwrap());
        repo.write("one.txt", "one\n");
        repo.commit("one");
        let short = repo.path().join("short");
        repo.git(&["worktree", "add", "-q", "-b", "short", short.to_str().unwrap(), "main"]);
        let (client, _) = repo.open_on("HEAD~1").await;
        let there = client.queue().await.unwrap().queue.open[0].key();
        let reviews = reviews(Homes { forge: Forge::Local(client), cache: crate::cache::Cache::in_dir(dir.path()), others: vec![] });
        let Ok(Incoming::Review { review, .. }) = reviews.open_fresh(there).await else { panic!("no review") };
        assert_eq!(review.mr.no_diff.as_deref(), Some("HEAD~1 is not a commit here"));
    }

    #[tokio::test]
    async fn changing_i_brings_the_diff_back_whole_at_the_same_real_head() {
        let (repo, dir) = (local::tests::Repo::new(), tempfile::tempdir().unwrap());
        repo.write("new.txt", "fresh\n");
        let (reviews, key) = local_reviews(&repo, dir.path()).await;
        let Ok(Incoming::Review { review, .. }) = reviews.change_local(key, local::Change::Uncommitted).await else { panic!("no review") };
        assert_eq!(review.files[0].new_path, "new.txt");
    }

    #[tokio::test]
    async fn a_bad_target_fails_and_the_next_read_keeps_the_old_one() {
        let (repo, dir) = (local::tests::Repo::new(), tempfile::tempdir().unwrap());
        let (reviews, key) = local_reviews(&repo, dir.path()).await;
        assert!(reviews.change_local(key.clone(), local::Change::Target("nope".into())).await.is_err());
        let Ok(Incoming::Review { review, .. }) = reviews.fetch_review(key).await else { panic!("no review") };
        assert_eq!(review.mr.target_branch, "main");
    }

    #[tokio::test]
    async fn an_mr_already_loading_ahead_is_skipped() {
        let loading = LoadingAhead::default();
        let _first = loading.take_turn(&key()).await.expect("a free slot");
        assert!(loading.take_turn(&key()).await.is_none());
    }

    #[tokio::test]
    async fn a_third_mr_waits_for_a_slot_given_back() {
        let loading = LoadingAhead::default();
        let [a, b, c] = [42, 43, 44].map(|n| MrKey::new("acme/widgets", n));
        let first = loading.take_turn(&a).await.expect("a free slot");
        let _second = loading.take_turn(&b).await.expect("a free slot");
        let mut third = std::pin::pin!(loading.take_turn(&c));
        assert!(futures_util::poll!(&mut third).is_pending(), "a third MR waits for a slot");
        drop(first);
        assert!(third.await.is_some(), "a slot given back goes to the MR waiting");
    }

    #[tokio::test]
    async fn two_plans_naming_the_same_mr_at_once_fetch_it_once() {
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [1; 5]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        tokio::join!(reviews.load_ahead(ahead("2026-09-22T09:00:00Z")), reviews.load_ahead(ahead("2026-09-22T09:00:00Z")));
    }

    #[tokio::test]
    async fn loading_ahead_steps_aside_while_an_mr_opens() {
        let server = wiremock::MockServer::start().await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [0; 5]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        let _opening = reviews.start_opening();
        reviews.load_ahead(ahead("2026-09-22T09:00:00Z")).await;
    }

    #[tokio::test]
    async fn loading_ahead_stops_when_requests_run_low() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, ResponseTemplate};
        let server = wiremock::MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/user"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ratelimit-remaining", "150")
                    .set_body_json(serde_json::json!({"id": 1, "username": "nina", "name": "Nina"})),
            )
            .mount(&server)
            .await;
        mount_mr(&server, "2026-09-22T09:00:00Z", [0; 5]).await;
        let dir = tempfile::tempdir().unwrap();
        let reviews = reviews(homes_on(&server, dir.path()));
        reviews.homes.forge.me().await.unwrap();
        reviews.load_ahead(ahead("2026-09-22T09:00:00Z")).await;
    }
}

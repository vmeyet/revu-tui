//! Once a day, the cache drops what it keeps for finished or long untouched MRs and tracks, and the files it
//! set aside as unreadable, or that say a session was read, long ago.
use super::{Homes, warn_stopped};
use crate::blocking;
use crate::cache::{Cache, Kept, keys};
use crate::forge::{Forge, Host, ProjectPath};
use crate::log::OrWarn as _;
use chrono::Utc;
use std::collections::BTreeMap;
use std::time::Duration;

/// How often the cache drops what it keeps for finished MRs.
const PRUNE_EVERY: Duration = Duration::from_hours(24);
/// An MR nobody opened for this long is dropped even when its forge could not say it is finished;
/// a file set aside as unreadable is kept as long.
const KEEP_UNTOUCHED: Duration = Duration::from_hours(30 * 24);

impl Homes {
    /// At most once a day, what the cache keeps for merged, closed or long untouched MRs goes:
    /// their diffs and threads. Safe to run twice; a failure leaves the cache as it is.
    pub(in crate::tui) async fn prune_daily(&self) {
        // No forge to ask, and the stamp belongs to the hosts: a daily `revu local` must not put off their prune.
        if matches!(self.forge, Forge::Local(_)) {
            prune(&self.forge, &self.cache).await;
            return self.forget_old_tracks().await;
        }
        let last = blocking::run(|| Ok(Cache::shared().read_entry::<()>(&keys::pruned()))).await.inspect_err(warn_stopped).ok().flatten();
        if last.is_some_and(|entry| entry.age(Utc::now()) < PRUNE_EVERY) {
            return;
        }
        let homes = std::iter::once((&self.forge, &self.cache)).chain(self.others.iter().map(|home| (&home.forge, &home.cache)));
        for (forge, cache) in homes {
            prune(forge, cache).await;
        }
        self.forget_old_tracks().await;
        let forget_old_files = || {
            Cache::shared().forget_old_files(std::time::SystemTime::now(), KEEP_UNTOUCHED);
            Ok(())
        };
        blocking::run(forget_old_files).await.or_warn("dropping the old cache files");
        blocking::run(|| Cache::shared().write_entry(&keys::pruned(), &())).await.or_warn("noting the prune");
    }

    async fn forget_old_tracks(&self) {
        let (main, cache) = (Host::named(self.forge.host()), self.cache.clone());
        let others: Vec<_> = self.others.iter().map(|home| (home.host.clone(), home.cache.clone())).collect();
        let forget = move || crate::track_store::forget_old(&[vec![(main?, cache)], others].concat(), Utc::now().date_naive());
        blocking::run(forget).await.or_warn("dropping old tracks");
    }
}

/// One host's cache pruned: the forge asked once per project which kept MRs are finished; a
/// project it cannot answer for keeps its MRs until they are old.
async fn prune(forge: &Forge, cache: &Cache) {
    let listed = cache.clone();
    let Ok(kept) = blocking::run(move || Ok(listed.kept_mrs())).await else { return };
    let mut by_project: BTreeMap<ProjectPath, Vec<u64>> = BTreeMap::new();
    // `a` on a step with no MR keeps its session under the number 0, which no forge has.
    for mr in kept.iter().filter(|mr| mr.number > 0) {
        by_project.entry(mr.project.clone()).or_default().push(mr.number);
    }
    let mut finished = std::collections::HashSet::new();
    for (project, numbers) in by_project {
        if let Ok(done) = forge.finished(&project, &numbers).await {
            finished.extend(done.into_iter().map(|number| (project.clone(), number)));
        }
    }
    let gone: Vec<Kept> =
        crate::cache::to_forget(&kept, &finished, std::time::SystemTime::now(), KEEP_UNTOUCHED).into_iter().cloned().collect();
    let cache = cache.clone();
    blocking::run(move || {
        for mr in &gone {
            cache.forget_kept(mr).or_warn("pruning the cache");
        }
        Ok(())
    })
    .await
    .or_warn("pruning the cache");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::backend::test_support::homes_on;

    /// The start of `revu acme/widgets!42` on a merged MR: the prune may drop its folder after it was painted from it.
    #[tokio::test]
    async fn an_mr_dropped_while_on_screen_still_polls_and_keeps_what_is_saved_after() {
        use crate::forge::Sha;
        use crate::tui::app::Incoming;
        use crate::tui::backend::{MrState, test_support};
        let server = wiremock::MockServer::start().await;
        test_support::mount_mr(&server, "2026-09-22T09:12:00Z", [2, 2, 1, 1, 1]).await;
        let dir = tempfile::tempdir().unwrap();
        let backend = crate::tui::backend::tests::backend(homes_on(&server, dir.path()), crate::auth::HostOrigin::Named);
        let key = crate::forge::MrKey::new("acme/widgets", 42);
        backend.reviews.fetch_review(key.clone()).await.unwrap();
        backend.homes.cache.forget_kept(&backend.homes.cache.kept_mrs()[0]).unwrap();
        assert_eq!(backend.homes.cache.kept_mrs().len(), 0);
        let polled = backend.reviews.poll_review(key.clone(), &Sha::from("bbbb")).await.unwrap();
        assert!(matches!(polled, Incoming::Mr { .. }));
        let chosen = MrState { side_by_side: true, ..MrState::default() };
        backend.saves.save_state(&key, 1, chosen).unwrap();
        assert!(backend.saves.state(&key).side_by_side);
    }

    #[tokio::test]
    async fn pruning_drops_the_merged_mrs_keeps_the_open_ones_and_runs_twice_without_harm() {
        use wiremock::matchers::{method, path};
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(method("GET"))
            .and(path("/api/v4/projects/acme%2Fwidgets/merge_requests"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(serde_json::json!([
                {"iid": 40, "state": "merged"}, {"iid": 42, "state": "opened"}
            ])))
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let Homes { forge, cache, .. } = homes_on(&server, dir.path());
        cache.write("mr/acme+widgets/40/ai/answer.1.json", &1).unwrap();
        cache.write("mr/acme+widgets/42/mr.json", &2).unwrap();
        cache.write("mr/acme+widgets/0/session.json", &3).unwrap();
        prune(&forge, &cache).await;
        prune(&forge, &cache).await;
        let mut left: Vec<u64> = cache.kept_mrs().into_iter().map(|k| k.number).collect();
        left.sort_unstable();
        assert_eq!(left, [0, 42]);
        let asked = server.received_requests().await.unwrap();
        assert!(asked.iter().all(|request| !request.url.query_pairs().any(|(_, value)| value == "0")), "no forge has an MR 0");
    }
}

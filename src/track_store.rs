//! What revu remembers of tracks, between the cache and the forge: read with a queue, asked of the forge for the MRs that
//! left it, and written when a fresh queue changed it.
use crate::cache::{Cache, keys};
use crate::ctx::{Home, home_of};
use crate::forge::{Forge, FoundMr, Host, MrKey, MrState, ProjectPath, QueueMr, Where};
use crate::log::OrWarn as _;
use crate::track::{Memory, Records, Sighting, with_answers};
use anyhow::Result;
use chrono::NaiveDate;
use std::collections::{BTreeMap, HashSet};

/// The memory of `scope` as `cache`, the one of the host revu runs on, and those of `others` hold it, empty when it
/// cannot be read. Blocking.
pub(crate) fn read(cache: &Cache, others: &[Home], scope: Option<&ProjectPath>) -> Memory {
    let records: Records = cache.read(&keys::tracks(scope)).unwrap_or_default();
    let of_host = |(host, cache): (Where, &Cache)| {
        let rows: Vec<FoundMr> = cache.read(&keys::unlisted_mrs(scope)).unwrap_or_default();
        rows.into_iter().filter(|found| found.mr.host == Where::Main).map(move |found| found.on_host(host.clone())).collect::<Vec<_>>()
    };
    Memory::new(records, cache_by_host(cache, others).flat_map(of_host).collect())
}

/// The cache of each host. An MR's text stays in the one of its own host, which `revu logout` wipes, and each cache
/// holds its rows as those of the main host: revu may start on any of them.
fn cache_by_host<'a>(main: &'a Cache, others: &'a [Home]) -> impl Iterator<Item = (Where, &'a Cache)> {
    std::iter::once((Where::Main, main)).chain(others.iter().map(|home| (Where::Other(home.host.clone()), &home.cache)))
}

/// `sighting` over what the cache holds now, so another revu's changes stay. Blocking.
pub(crate) fn save(cache: &Cache, scope: Option<&ProjectPath>, sighting: &Sighting) -> Result<()> {
    cache.update(&keys::tracks(scope), |records: Records| records.with_sighting(sighting)).map(|_| ())
}

/// Drops the old tracks of every scope of `caches`, each with its host, then the rows no track left has. The rows of one
/// host may belong to a track another host's cache holds, so all are read before any row goes. Blocking.
pub(crate) fn forget_old(caches: &[(Host, Cache)], today: NaiveDate) -> Result<()> {
    let left: Vec<HashSet<MrOnHost>> = caches.iter().map(|(host, cache)| forget_old_tracks(host, cache, today)).collect::<Result<_>>()?;
    let left: HashSet<MrOnHost> = left.into_iter().flatten().collect();
    caches.iter().try_for_each(|(host, cache)| forget_rows_not_in(&left, host, cache))
}

/// An MR by the name of its host, the same whichever host revu started on.
type MrOnHost = (Host, ProjectPath, u64);

fn on_named_host(key: &MrKey, main: &Host) -> MrOnHost {
    (key.host.other().unwrap_or(main).clone(), key.project.clone(), key.number)
}

/// The MRs of the tracks of `host`'s cache that are left.
fn forget_old_tracks(host: &Host, cache: &Cache, today: NaiveDate) -> Result<HashSet<MrOnHost>> {
    let mut left = HashSet::new();
    for scope in cache.scopes_of_tracks() {
        let records = cache.update(&keys::tracks(scope.as_ref()), |records: Records| records.without_old(today))?;
        left.extend(records.mrs().into_iter().map(|key| on_named_host(key, host)));
    }
    Ok(left)
}

/// An MR another revu adds between the two writes is asked about again.
fn forget_rows_not_in(left: &HashSet<MrOnHost>, host: &Host, cache: &Cache) -> Result<()> {
    let stays = |found: &FoundMr| found.mr.host.is_main() && left.contains(&on_named_host(&found.mr.key(), host));
    for scope in cache.scopes_of_tracks() {
        cache.update(&keys::unlisted_mrs(scope.as_ref()), |rows: Vec<FoundMr>| rows.into_iter().filter(stays).collect::<Vec<_>>())?;
    }
    Ok(())
}

/// Who says where the MRs that left a queue stand: the forge of the queue, or of the other host an MR lives on.
#[derive(Clone, Copy)]
pub(crate) struct Asker<'a> {
    pub(crate) forge: &'a Forge,
    pub(crate) cache: &'a Cache,
    pub(crate) others: &'a [Home],
}

impl Asker<'_> {
    /// Where the MRs `unlisted` stand, kept in the caches of `scope`: one call per project, none to a host that asks revu to
    /// slow down. An MR no host answered for is left out, to be asked again with the next queue; its row of `last_listed` is
    /// kept meanwhile, so its track stays whole.
    pub(crate) async fn ask(self, scope: Option<&ProjectPath>, unlisted: Vec<MrKey>, last_listed: Vec<FoundMr>) -> Vec<FoundMr> {
        let asks = by_project(unlisted).into_iter().map(|((host, project), numbers)| async move {
            let answer = self.ask_project(&host, &project, &numbers).await;
            answer.inspect_err(|e| tracing::warn!("the MRs of {project} that left the queue were not read: {e:#}")).unwrap_or_default()
        });
        let found: Vec<FoundMr> = futures_util::future::join_all(asks).await.into_iter().flatten().collect();
        self.keep(scope, [last_listed, found.clone()].concat()).await;
        found
    }

    async fn ask_project(self, host: &Where, project: &ProjectPath, numbers: &[u64]) -> Result<Vec<FoundMr>> {
        let Some(first) = numbers.first() else { return Ok(vec![]) };
        let key = MrKey { host: host.clone(), project: project.clone(), number: *first };
        let forge = home_of(self.forge, self.others, &key)?.map_or(self.forge, |home| &home.forge);
        if forge.rate().is_scarce() {
            return Ok(vec![]);
        }
        let as_asked = |found: FoundMr| FoundMr { mr: QueueMr { host: host.clone(), project: project.clone(), ..found.mr }, ..found };
        Ok(forge.numbered(project, numbers).await?.into_iter().map(as_asked).collect())
    }

    async fn keep(self, scope: Option<&ProjectPath>, found: Vec<FoundMr>) {
        for (host, cache) in cache_by_host(self.cache, self.others) {
            let of_host = found.iter().filter(|found| found.mr.host == host).cloned().map(as_kept).collect();
            let (cache, key) = (cache.clone(), keys::unlisted_mrs(scope));
            let written = crate::blocking::run(move || keep_in(&cache, &key, of_host));
            written.await.or_warn("caching the MRs of tracks that left the queue");
        }
    }
}

/// A row as its own host's cache holds it; why the queue set it aside is worked out again from the rest.
fn as_kept(found: FoundMr) -> FoundMr {
    let FoundMr { mr, state } = found.on_host(Where::Main);
    FoundMr { mr: QueueMr { reason: None, ..mr }, state }
}

/// `found` over what the file `key` holds, written only when that changes it. Blocking.
fn keep_in(cache: &Cache, key: &str, found: Vec<FoundMr>) -> Result<()> {
    let kept: Vec<FoundMr> = cache.read(key).unwrap_or_default();
    if to_keep(kept.clone(), found.clone()) == kept {
        return Ok(());
    }
    cache.update(key, |kept| to_keep(kept, found)).map(|_| ())
}

fn by_project(keys: Vec<MrKey>) -> BTreeMap<(Where, ProjectPath), Vec<u64>> {
    keys.into_iter().fold(BTreeMap::new(), |mut projects, MrKey { host, project, number }| {
        projects.entry((host, project)).or_insert_with(Vec::new).push(number);
        projects
    })
}

/// `kept` once the forge gave `answers`; a closed MR goes, as no track has it.
fn to_keep(kept: Vec<FoundMr>, answers: Vec<FoundMr>) -> Vec<FoundMr> {
    let known = kept.into_iter().map(|found| (found.mr.key(), found)).collect();
    with_answers(known, answers).into_values().filter(|found| found.state != MrState::Closed).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::gitlab::Client;
    use crate::forge::{Hosts, Kind, Sections};
    use crate::track::fixture::{mr, today};
    use crate::track::from_queue;
    use serde_json::{Value, json};
    use wiremock::matchers::body_partial_json;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn gitlab(server: &MockServer) -> Forge {
        let credentials = crate::auth::Credentials { host: "gitlab.com".into(), token: "glpat-xxxx".into() };
        Forge::GitLab(Client::with_base(&credentials, &format!("{}/api/v4/", server.uri())).unwrap())
    }

    /// What a queue of the MR `base` and one stacked on it says of the tracks.
    fn stack_seen(base: u64) -> Sighting {
        let (low, high) = (format!("low-{base}"), format!("high-{base}"));
        let mine = vec![mr(base, "nina", &low, "main"), mr(base + 1, "nina", &high, &low)];
        let sections = Sections { mine, ..Sections::default() };
        let tracks = from_queue(&sections, &Hosts::one("gitlab.com", Kind::GitLab), &"nina".into(), None, &Memory::default());
        Memory::default().new_sighting(&tracks, &sections, None, today()).unwrap()
    }

    fn keys(numbers: &[u64]) -> Vec<MrKey> {
        numbers.iter().map(|number| MrKey::new("acme/widgets", *number)).collect()
    }

    fn numbers(mut keys: Vec<MrKey>) -> Vec<u64> {
        keys.sort();
        keys.into_iter().map(|key| key.number).collect()
    }

    /// The one answer of `server` on `project`: its MRs of these numbers and states.
    async fn answers(server: &MockServer, project: &str, mrs: &[(u64, &str)]) {
        let scoped: Value = serde_json::from_str(include_str!("forge/gitlab/fixtures/queue_scoped.json")).unwrap();
        let node = |(number, state): &(u64, &str)| {
            let mut node = scoped["data"]["project"]["mergeRequests"]["nodes"][0].clone();
            (node["iid"], node["state"]) = (number.to_string().into(), (*state).into());
            node
        };
        let nodes: Vec<Value> = mrs.iter().map(node).collect();
        Mock::given(body_partial_json(json!({"variables": {"project": project}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"project": {"mergeRequests": {"nodes": nodes}}}})))
            .expect(1)
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn the_mrs_that_left_are_read_in_one_call_a_project_and_kept_unless_closed() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        answers(&server, "acme/widgets", &[(61, "merged"), (62, "closed")]).await;
        let (forge, cache) = (gitlab(&server), Cache::in_dir(dir.path()));
        let found = Asker { forge: &forge, cache: &cache, others: &[] }.ask(None, keys(&[61, 62]), vec![]).await;
        assert_eq!(found.iter().map(|found| found.state).collect::<Vec<_>>(), [MrState::Merged, MrState::Closed]);
        let kept = read(&cache, &[], None);
        assert_eq!((kept.state_of(&keys(&[61])[0]), kept.state_of(&keys(&[62])[0])), (Some(MrState::Merged), None));
    }

    #[tokio::test]
    async fn an_mr_its_host_did_not_answer_for_is_in_no_answer_and_the_others_still_are() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        answers(&server, "acme/widgets", &[(61, "merged")]).await;
        let (forge, cache) = (gitlab(&server), Cache::in_dir(dir.path()));
        let gone = MrKey { host: Where::Other("gone.acme.test".into()), ..MrKey::new("acme/widgets", 5) };
        let unlisted = [keys(&[61]), vec![MrKey::new("acme/gadgets", 7), gone]].concat();
        let found = Asker { forge: &forge, cache: &cache, others: &[] }.ask(None, unlisted, vec![]).await;
        assert_eq!(found.iter().map(|found| found.mr.number).collect::<Vec<_>>(), [61]);
    }

    /// !5 of github.com, asked from a revu that runs on gitlab.com: its two caches, and what they remember.
    async fn asked_of_another_host(dir: &std::path::Path, mrs: &[(u64, &str)], last_listed: Vec<FoundMr>) -> (Cache, Home) {
        let (main, there) = (MockServer::start().await, MockServer::start().await);
        answers(&there, "acme/widgets", mrs).await;
        let (forge, cache) = (gitlab(&main), Cache::in_dir(dir.join("gitlab.com")));
        let other = Home { host: "github.com".into(), forge: gitlab(&there), cache: Cache::in_dir(dir.join("github.com")) };
        Asker { forge: &forge, cache: &cache, others: std::slice::from_ref(&other) }.ask(None, vec![there_5()], last_listed).await;
        (cache, other)
    }

    fn there_5() -> MrKey {
        MrKey { host: Where::Other("github.com".into()), ..MrKey::new("acme/widgets", 5) }
    }

    #[tokio::test]
    async fn the_text_of_an_mr_of_another_host_goes_with_the_cache_of_that_host() {
        let dir = tempfile::tempdir().unwrap();
        let (cache, other) = asked_of_another_host(dir.path(), &[(5, "merged")], vec![]).await;
        assert_eq!(read(&cache, std::slice::from_ref(&other), None).state_of(&there_5()), Some(MrState::Merged));
        assert!(!cache.has(&keys::unlisted_mrs(None)));
        let of_its_own = read(&other.cache, &[], None).state_of(&MrKey::new("acme/widgets", 5));
        assert_eq!(of_its_own, Some(MrState::Merged), "revu started on that host reads it as its own");
        other.cache.clear().unwrap();
        assert_eq!(read(&cache, &[other], None).state_of(&there_5()), None);
    }

    #[tokio::test]
    async fn an_mr_no_host_answered_for_is_kept_as_the_queue_last_listed_it() {
        let dir = tempfile::tempdir().unwrap();
        let listed = FoundMr { mr: mr(5, "nina", "low", "main"), state: MrState::Open }.on_host(there_5().host);
        let (cache, other) = asked_of_another_host(dir.path(), &[], vec![listed.clone()]).await;
        assert_eq!(read(&cache, &[other], None).last_listed(), [listed]);
    }

    fn row(number: u64, host: Where) -> FoundMr {
        FoundMr { mr: mr(number, "nina", "low", "main"), state: MrState::Merged }.on_host(host)
    }

    #[test]
    fn the_prune_keeps_a_row_while_a_track_in_the_cache_of_any_host_has_it() {
        let dir = tempfile::tempdir().unwrap();
        let caches = ["gitlab.com", "github.com"].map(|host| (Host::from(host), Cache::in_dir(dir.path().join(host))));
        let records = json!([{"id": "acme/widgets!5", "touched_on": today(), "members": [{"mr": there_5()}]}]);
        let [(_, here), (_, there)] = &caches;
        here.write(&keys::tracks(None), &records).unwrap();
        there.write(&keys::unlisted_mrs(None), &[row(5, Where::Main), row(6, Where::Main), row(5, there_5().host)]).unwrap();
        let rows = || there.read::<Vec<FoundMr>>(&keys::unlisted_mrs(None)).unwrap();
        forget_old(&caches, today()).unwrap();
        assert_eq!(rows(), [row(5, Where::Main)], "!6 is in no track, and a row of another host has no place here");
        forget_old(&caches, today() + chrono::TimeDelta::days(180)).unwrap();
        assert_eq!(rows(), []);
    }

    #[tokio::test]
    async fn a_row_the_queue_set_aside_is_not_written_again_when_nothing_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut listed = row(5, there_5().host);
        listed.mr.reason = Some(crate::forge::rules::Reason::Stale { days: 40 });
        let (_, other) = asked_of_another_host(dir.path(), &[], vec![listed.clone()]).await;
        let kept: Vec<FoundMr> = other.cache.read(&keys::unlisted_mrs(None)).unwrap();
        assert_eq!(kept, [as_kept(listed)]);
    }

    #[test]
    fn two_revus_saving_at_once_keep_the_tracks_of_both() {
        let dir = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for base in [10, 20, 30, 40] {
                let (cache, start) = (Cache::in_dir(dir.path()), &start);
                scope.spawn(move || {
                    let sighting = stack_seen(base);
                    start.wait();
                    save(&cache, None, &sighting).unwrap();
                });
            }
        });
        let known = read(&Cache::in_dir(dir.path()), &[], None).unlisted_to_ask(&Sections::default());
        assert_eq!(numbers(known), [10, 11, 20, 21, 30, 31, 40, 41]);
    }

    #[test]
    fn an_old_track_goes_from_every_scope_with_its_mrs() {
        let (dir, widgets) = (tempfile::tempdir().unwrap(), ProjectPath::from("acme/widgets"));
        let cache = Cache::in_dir(dir.path());
        for scope in [None, Some(&widgets)] {
            save(&cache, scope, &stack_seen(10)).unwrap();
            let merged = FoundMr { mr: mr(10, "nina", "low-10", "main"), state: MrState::Merged };
            cache.write(&keys::unlisted_mrs(scope), &[merged]).unwrap();
        }
        let after = |days| today() + chrono::TimeDelta::days(days);
        let left = |scope| numbers(read(&cache, &[], scope).unlisted_to_ask(&Sections::default()));
        let caches = [(Host::from("gitlab.com"), cache.clone())];
        forget_old(&caches, after(179)).unwrap();
        assert_eq!((left(None), left(Some(&widgets))), (vec![11], vec![11]), "!10 is known to be merged");
        forget_old(&caches, after(180)).unwrap();
        forget_old(&caches, after(180)).unwrap();
        assert_eq!((left(None), read(&cache, &[], Some(&widgets))), (vec![], Memory::default()));
    }

    #[test]
    fn a_damaged_file_reads_as_no_memory_and_the_next_save_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        for damage in [&b"[{\"id\": \"acme/widgets!61\", \"members\": 7}]"[..], b"{", b"\xff\xfe\0"] {
            cache.write_bytes(&keys::tracks(None), damage).unwrap();
            cache.write_bytes(&keys::unlisted_mrs(None), damage).unwrap();
            assert_eq!(read(&cache, &[], None), Memory::default());
            save(&cache, None, &stack_seen(10)).unwrap();
            assert_eq!(numbers(read(&cache, &[], None).unlisted_to_ask(&Sections::default())), [10, 11]);
        }
    }

    #[test]
    fn a_merged_answer_replaces_the_one_before_it_and_a_closed_one_goes() {
        let answer = |title: &str, state| FoundMr { mr: QueueMr { title: title.into(), ..mr(61, "nina", "a", "main") }, state };
        let merged = answer("after", MrState::Merged);
        let kept = to_keep(vec![answer("before", MrState::Open)], vec![merged.clone()]);
        assert_eq!(kept, [merged]);
        assert_eq!(to_keep(vec![answer("before", MrState::Open)], vec![answer("after", MrState::Closed)]), []);
    }
}

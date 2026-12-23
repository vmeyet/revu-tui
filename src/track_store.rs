//! What revu remembers of tracks, between the cache and the forge: read with a queue, asked of the forge for the MRs that
//! left it, and written when a fresh queue changed it.
use crate::cache::{Cache, keys};
use crate::ctx::{Home, home_of};
use crate::forge::{Forge, FoundMr, MrKey, MrState, ProjectPath, QueueMr, Where};
use crate::log::OrWarn as _;
use crate::track::{Memory, Records, Sighting, with_answers};
use anyhow::Result;
use chrono::NaiveDate;
use std::collections::BTreeMap;

/// The memory of `scope` as the cache holds it, empty when it cannot be read. Blocking.
pub(crate) fn read(cache: &Cache, scope: Option<&ProjectPath>) -> Memory {
    let records: Records = cache.read(&keys::tracks(scope)).unwrap_or_default();
    Memory::new(records, cache.read(&keys::unlisted_mrs(scope)).unwrap_or_default())
}

/// `sighting` over what the cache holds now, so another revu's changes stay. Blocking.
pub(crate) fn save(cache: &Cache, scope: Option<&ProjectPath>, sighting: &Sighting) -> Result<()> {
    cache.update(&keys::tracks(scope), |records: Records| records.with_sighting(sighting)).map(|_| ())
}

/// Drops the old tracks of every scope of the cache. Blocking.
pub(crate) fn forget_old(cache: &Cache, today: NaiveDate) {
    for scope in cache.scopes_of_tracks() {
        forget_old_in(cache, scope.as_ref(), today).or_warn("dropping old tracks");
    }
}

/// An MR another revu adds between the two writes is asked about again.
fn forget_old_in(cache: &Cache, scope: Option<&ProjectPath>, today: NaiveDate) -> Result<()> {
    let left = cache.update(&keys::tracks(scope), |records: Records| records.without_old(today))?;
    let mrs = left.mrs();
    cache.update(&keys::unlisted_mrs(scope), |unlisted: Vec<FoundMr>| {
        unlisted.into_iter().filter(|found| mrs.contains(&found.mr.key())).collect::<Vec<_>>()
    })?;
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
    /// Where the MRs `unlisted` stand, kept in the cache of `scope`: one call per project, none to a host that asks revu to
    /// slow down. An MR no host answered for is left out, to be asked again with the next queue.
    pub(crate) async fn ask(self, scope: Option<&ProjectPath>, unlisted: Vec<MrKey>) -> Vec<FoundMr> {
        let asks = by_project(unlisted).into_iter().map(|((host, project), numbers)| async move {
            let answer = self.ask_project(&host, &project, &numbers).await;
            answer.inspect_err(|e| tracing::warn!("the MRs of {project} that left the queue were not read: {e:#}")).unwrap_or_default()
        });
        let found: Vec<FoundMr> = futures_util::future::join_all(asks).await.into_iter().flatten().collect();
        self.keep(scope, found.clone()).await;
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
        if found.is_empty() {
            return;
        }
        let (cache, key) = (self.cache.clone(), keys::unlisted_mrs(scope));
        let written = crate::blocking::run(move || {
            let kept: Vec<FoundMr> = cache.read(&key).unwrap_or_default();
            if to_keep(kept.clone(), found.clone()) == kept { Ok(()) } else { cache.update(&key, |kept| to_keep(kept, found)).map(|_| ()) }
        });
        written.await.or_warn("caching the MRs of tracks that left the queue");
    }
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
        let found = Asker { forge: &forge, cache: &cache, others: &[] }.ask(None, keys(&[61, 62])).await;
        assert_eq!(found.iter().map(|found| found.state).collect::<Vec<_>>(), [MrState::Merged, MrState::Closed]);
        let kept = read(&cache, None);
        assert_eq!((kept.state_of(&keys(&[61])[0]), kept.state_of(&keys(&[62])[0])), (Some(MrState::Merged), None));
    }

    #[tokio::test]
    async fn an_mr_its_host_did_not_answer_for_is_in_no_answer_and_the_others_still_are() {
        let (server, dir) = (MockServer::start().await, tempfile::tempdir().unwrap());
        answers(&server, "acme/widgets", &[(61, "merged")]).await;
        let (forge, cache) = (gitlab(&server), Cache::in_dir(dir.path()));
        let gone = MrKey { host: Where::Other("gone.acme.test".into()), ..MrKey::new("acme/widgets", 5) };
        let unlisted = [keys(&[61]), vec![MrKey::new("acme/gadgets", 7), gone]].concat();
        let found = Asker { forge: &forge, cache: &cache, others: &[] }.ask(None, unlisted).await;
        assert_eq!(found.iter().map(|found| found.mr.number).collect::<Vec<_>>(), [61]);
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
        let known = read(&Cache::in_dir(dir.path()), None).unlisted_to_ask(&Sections::default());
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
        let left = |scope| numbers(read(&cache, scope).unlisted_to_ask(&Sections::default()));
        forget_old(&cache, after(179));
        assert_eq!((left(None), left(Some(&widgets))), (vec![11], vec![11]), "!10 is known to be merged");
        forget_old(&cache, after(180));
        forget_old(&cache, after(180));
        assert_eq!((left(None), read(&cache, Some(&widgets))), (vec![], Memory::default()));
    }

    #[test]
    fn a_damaged_file_reads_as_no_memory_and_the_next_save_replaces_it() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        for damage in [&b"[{\"id\": \"acme/widgets!61\", \"members\": 7}]"[..], b"{", b"\xff\xfe\0"] {
            cache.write_bytes(&keys::tracks(None), damage).unwrap();
            cache.write_bytes(&keys::unlisted_mrs(None), damage).unwrap();
            assert_eq!(read(&cache, None), Memory::default());
            save(&cache, None, &stack_seen(10)).unwrap();
            assert_eq!(numbers(read(&cache, None).unlisted_to_ask(&Sections::default())), [10, 11]);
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

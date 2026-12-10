//! The drafts of a worktree's diff: no forge holds them, so the cache does, in one file per worktree under `local/`.
//! Each change reads and writes that file under its lock, so two revu writing on one worktree at once never overwrite each other.
use crate::cache::{Cache, keys};
use crate::forge::{Draft as HeldDraft, ForgeDraftId, MrKey, NewDraft};
use anyhow::{Context as _, Result, bail};

pub(super) fn held(cache: &Cache, key: &MrKey) -> Vec<HeldDraft> {
    cache.read(&keys::drafts(key)).unwrap_or_default()
}

/// Keeps `draft` under an id no kept draft has.
pub(super) fn create(cache: &Cache, key: &MrKey, draft: &NewDraft) -> Result<HeldDraft> {
    let kept = cache.update(&keys::drafts(key), |held: Vec<HeldDraft>| {
        let id = held.iter().map(|kept| kept.id).max().map_or(ForgeDraftId(1), |last| ForgeDraftId(last.0 + 1));
        held.into_iter().chain([kept_as(id, draft)]).collect::<Vec<_>>()
    })?;
    kept.into_iter().last().context("the draft was not kept")
}

/// Replaces the draft `id` whole; one no longer kept is refused, so the reader sees it went.
pub(super) fn replace(cache: &Cache, key: &MrKey, id: ForgeDraftId, draft: &NewDraft) -> Result<()> {
    let replaced = |kept: HeldDraft| if kept.id == id { kept_as(id, draft) } else { kept };
    let kept = cache.update(&keys::drafts(key), |held: Vec<HeldDraft>| held.into_iter().map(replaced).collect::<Vec<_>>())?;
    if !kept.iter().any(|kept| kept.id == id) {
        bail!("this draft is no longer kept");
    }
    Ok(())
}

/// Drops the drafts `ids`; one already gone is no error.
pub(super) fn delete(cache: &Cache, key: &MrKey, ids: &[ForgeDraftId]) -> Result<()> {
    cache
        .update(&keys::drafts(key), |held: Vec<HeldDraft>| held.into_iter().filter(|kept| !ids.contains(&kept.id)).collect::<Vec<_>>())
        .map(drop)
}

fn kept_as(id: ForgeDraftId, draft: &NewDraft) -> HeldDraft {
    let NewDraft { body, position, reply_to, resolve } = draft.clone();
    HeldDraft { id, body, position, reply_to, resolve }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> MrKey {
        MrKey { host: Some(crate::forge::local::HOST.to_owned()), ..MrKey::new("local/widgets", 7) }
    }

    fn note(body: &str) -> NewDraft {
        NewDraft { body: body.into(), ..NewDraft::default() }
    }

    fn bodies(cache: &Cache) -> Vec<(u64, String)> {
        held(cache, &key()).into_iter().map(|kept| (kept.id.0, kept.body)).collect()
    }

    #[test]
    fn each_new_draft_gets_an_id_above_every_kept_one() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        assert_eq!(create(&cache, &key(), &note("nit")).unwrap().id, ForgeDraftId(1));
        create(&cache, &key(), &note("why?")).unwrap();
        delete(&cache, &key(), &[ForgeDraftId(1)]).unwrap();
        assert_eq!(create(&cache, &key(), &note("typo")).unwrap().id, ForgeDraftId(3));
        assert_eq!(bodies(&cache), [(2, "why?".to_owned()), (3, "typo".to_owned())]);
    }

    #[test]
    fn a_replaced_draft_keeps_its_id_and_place() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        create(&cache, &key(), &note("nit")).unwrap();
        create(&cache, &key(), &note("why?")).unwrap();
        replace(&cache, &key(), ForgeDraftId(1), &note("nit: rename")).unwrap();
        assert_eq!(bodies(&cache), [(1, "nit: rename".to_owned()), (2, "why?".to_owned())]);
    }

    #[test]
    fn replacing_a_draft_no_longer_kept_fails_and_adds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        assert!(replace(&cache, &key(), ForgeDraftId(4), &note("nit")).is_err());
        assert_eq!(bodies(&cache), []);
    }

    #[test]
    fn deleting_twice_deletes_once() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        create(&cache, &key(), &note("nit")).unwrap();
        delete(&cache, &key(), &[ForgeDraftId(1)]).unwrap();
        delete(&cache, &key(), &[ForgeDraftId(1)]).unwrap();
        assert_eq!(bodies(&cache), []);
    }
}

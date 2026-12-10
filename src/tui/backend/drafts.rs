//! Draft writes and publishing, one at a time per MR. The forge holds an MR's drafts; the cache holds a worktree's
//! (`local_drafts`), which nothing publishes.
use super::{Homes, local_drafts, run_blocking, write_cache};
use crate::cache::{Cache, keys};
use crate::forge::{Draft as HeldDraft, HeldDraftId, MrKey, NewDraft, ReviewKind};
use crate::log::OrWarn as _;
use crate::review::Draft;
use crate::tui::app::Incoming;
use crate::tui::lanes::Lanes;
use anyhow::{Result, bail};
use std::sync::Arc;

#[derive(Clone)]
pub(in crate::tui) struct Drafts {
    pub(super) homes: Arc<Homes>,
    /// Draft writes and publishing of one MR wait for each other across tasks: on GitHub each reads the pending review, then writes it.
    pub(super) lanes: Lanes,
}

impl Drafts {
    /// Posts the draft unless the forge already lists it: a retry after a lost answer never doubles a note.
    pub(in crate::tui) async fn save(&self, key: MrKey, draft: Box<Draft>) -> Result<Incoming> {
        let _lane = self.lanes.enter(&key).await;
        let held = held(&self.homes, &key).await?;
        let saved = match held.into_iter().find(|note| draft.same_as(&Draft::from_held(note))) {
            Some(note) => note,
            None => self.create(&key, draft.payload()).await?,
        };
        Ok(Incoming::DraftSaved { key, draft, id: saved.id, body: saved.body })
    }

    async fn create(&self, key: &MrKey, draft: NewDraft) -> Result<HeldDraft> {
        if key.is_local() {
            return self.in_cache(key, move |cache, key| local_drafts::create(cache, key, &draft)).await;
        }
        self.homes.forge_of(key)?.create_draft(key, &draft).await
    }

    pub(in crate::tui) async fn update(&self, key: &MrKey, id: HeldDraftId, draft: &Draft) -> Result<()> {
        let _lane = self.lanes.enter(key).await;
        let draft = draft.payload();
        if key.is_local() {
            return self.in_cache(key, move |cache, key| local_drafts::replace(cache, key, id, &draft)).await;
        }
        self.homes.forge_of(key)?.update_draft(key, id, &draft).await.map(|_| ())
    }

    pub(in crate::tui) async fn delete(&self, key: &MrKey, id: HeldDraftId) -> Result<()> {
        let _lane = self.lanes.enter(key).await;
        if key.is_local() {
            return self.in_cache(key, move |cache, key| local_drafts::delete(cache, key, &[id])).await;
        }
        self.homes.forge_of(key)?.delete_draft(key, id).await
    }

    /// Hands the worktree's `drafts` over with `deliver`, then forgets them; the lane is held throughout, so no edit
    /// lands in between. Drafts the cache no longer keeps as they were sent already, or changed: nothing goes twice,
    /// and no edit is lost. Once delivered, a draft the cache fails to forget is only logged: the session has it.
    pub(in crate::tui) async fn hand_over<T>(&self, key: &MrKey, drafts: &[Draft], deliver: impl Future<Output = Result<T>>) -> Result<T> {
        let _lane = self.lanes.enter(key).await;
        let kept = held(&self.homes, key).await?;
        let is_kept = |draft: &Draft| kept.iter().any(|note| Some(note.id) == draft.id && draft.same_as(&Draft::from_held(note)));
        if !drafts.iter().all(is_kept) {
            bail!("these drafts were sent already, or changed meanwhile: nothing was sent");
        }
        let delivered = deliver.await?;
        let sent: Vec<HeldDraftId> = drafts.iter().filter_map(|draft| draft.id).collect();
        self.in_cache(key, move |cache, key| local_drafts::delete(cache, key, &sent)).await.or_warn("forgetting the drafts sent");
        Ok(delivered)
    }

    /// `change` on the cache of `key`, off the loop.
    async fn in_cache<T: Send + 'static>(
        &self,
        key: &MrKey,
        change: impl FnOnce(&Cache, &MrKey) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let key = key.clone();
        run_blocking(&self.homes, move |homes| change(homes.cache_of(&key)?, &key)).await?
    }

    pub(in crate::tui) async fn publish(&self, key: MrKey, kind: ReviewKind, count: usize) -> Result<Incoming> {
        let _lane = self.lanes.enter(&key).await;
        let approval = self.homes.forge_of(&key)?.publish(&key, kind).await?;
        let wanted = key.clone();
        write_cache("caching the drafts", &self.homes, move |homes| {
            homes.cache_of(&wanted)?.write(&keys::drafts(&wanted), &Vec::<HeldDraft>::new())
        })
        .await;
        Ok(Incoming::Published { key, approval, count })
    }
}

/// My drafts on `key`: the forge's for an MR, the cache's for a worktree.
pub(super) async fn held(homes: &Arc<Homes>, key: &MrKey) -> Result<Vec<HeldDraft>> {
    if !key.is_local() {
        return homes.forge_of(key)?.drafts(key).await;
    }
    let wanted = key.clone();
    run_blocking(homes, move |homes| homes.cache_of(&wanted).map(|cache| local_drafts::held(cache, &wanted))).await?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::gitlab::fixture::key;
    use crate::forge::local::tests::Repo;
    use crate::forge::{Forge, LineRef, Position, Refs};
    use crate::review::Destination;
    use crate::tui::backend::test_support::{homes_on, homes_on_nothing};
    use std::time::Duration;

    fn drafts(homes: Homes) -> Drafts {
        Drafts { homes: homes.into(), lanes: Lanes::default() }
    }

    fn held_note(id: u64, note: &str, new_line: u32) -> serde_json::Value {
        serde_json::json!({
            "id": id, "author_id": 1, "merge_request_id": 42, "note": note,
            "position": {"base_sha": "a", "head_sha": "b", "start_sha": "a", "position_type": "text",
                         "old_path": "src/a.rs", "new_path": "src/a.rs", "old_line": null, "new_line": new_line}
        })
    }

    fn draft_at(new_line: u32, body: &str) -> Draft {
        let refs = Refs { base: "a".into(), start: "a".into(), head: "b".into() };
        let line = LineRef { old: None, new: Some(new_line) };
        Draft::on(Position { refs, old_path: "src/a.rs".into(), new_path: "src/a.rs".into(), line, start: None }, body)
    }

    /// A GitHub whose pending review text is read slowly and written whole, as `create_draft` does for a note on the PR.
    struct PendingReview(Arc<std::sync::Mutex<String>>);

    impl wiremock::Respond for PendingReview {
        fn respond(&self, request: &wiremock::Request) -> wiremock::ResponseTemplate {
            let asked: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            let mut text = self.0.lock().unwrap();
            if let Some(body) = asked["variables"]["body"].as_str() {
                body.clone_into(&mut text);
                let review = serde_json::json!({"id": "PRR_9", "fullDatabaseId": "209", "body": *text, "createdAt": "2026-09-22T10:00:00Z",
                    "updatedAt": "2026-09-22T10:00:00Z", "state": "PENDING", "author": {"login": "nina"}});
                return wiremock::ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data": {"updatePullRequestReview": {"pullRequestReview": review}}}));
            }
            let mut threads: serde_json::Value = serde_json::from_str(include_str!("../../forge/github/fixtures/threads.json")).unwrap();
            let reviews = threads["data"]["repository"]["pullRequest"]["reviews"]["nodes"].as_array_mut().unwrap();
            reviews.iter_mut().filter(|r| r["state"] == "PENDING").for_each(|r| r["body"] = serde_json::json!(*text));
            drop(text);
            wiremock::ResponseTemplate::new(200).set_body_json(threads).set_delay(Duration::from_millis(30))
        }
    }

    #[tokio::test]
    async fn two_notes_on_a_github_pr_saved_at_once_both_land() {
        let server = wiremock::MockServer::start().await;
        let text = Arc::new(std::sync::Mutex::new("Two nits.".to_owned()));
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .and(wiremock::matchers::path("/graphql"))
            .respond_with(PendingReview(Arc::clone(&text)))
            .mount(&server)
            .await;
        let creds = crate::auth::Credentials { host: "github.com".into(), token: "ghp_xxxx".into() };
        let forge = Forge::GitHub(crate::forge::github::Client::with_base(&creds, &server.uri()).unwrap());
        let drafts = drafts(Homes { forge, ..homes_on_nothing() });
        let pr = MrKey::new("acme/widgets", 42);
        let (one, two) = tokio::join!(
            drafts.save(pr.clone(), Box::new(Draft::new(Destination::Mr, "Also: docs"))),
            drafts.save(pr.clone(), Box::new(Draft::new(Destination::Mr, "And tests")))
        );
        assert!(one.is_ok() && two.is_ok(), "{one:?} {two:?}");
        let text = text.lock().unwrap().clone();
        assert!(text.contains("Also: docs") && text.contains("And tests"), "one note overwrote the other: {text:?}");
    }

    #[tokio::test]
    async fn a_publish_whose_approval_is_refused_still_forgets_the_published_drafts() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let base = "/api/v4/projects/acme%2Fwidgets/merge_requests/42";
        Mock::given(method("POST"))
            .and(path(format!("{base}/draft_notes/bulk_publish")))
            .respond_with(ResponseTemplate::new(204))
            .mount(&server)
            .await;
        Mock::given(method("POST")).and(path(format!("{base}/approve"))).respond_with(ResponseTemplate::new(401)).mount(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let drafts = drafts(homes_on(&server, dir.path()));
        let held = vec![HeldDraft { id: HeldDraftId(5), body: "nit".into(), position: None, reply_to: None, resolve: false }];
        drafts.homes.cache.write(&keys::drafts(&key()), &held).unwrap();
        let Incoming::Published { approval, count: 1, .. } = drafts.publish(key(), ReviewKind::Approve, 1).await.unwrap() else {
            panic!("not published")
        };
        assert!(matches!(approval, crate::forge::Approval::Refused(_)), "{approval:?}");
        assert_eq!(drafts.homes.cache.read::<Vec<HeldDraft>>(&keys::drafts(&key())), Some(vec![]));
    }

    #[tokio::test]
    async fn a_draft_on_a_worktree_is_kept_in_the_cache_once_however_often_it_is_saved() {
        let (repo, dir) = (Repo::new(), tempfile::tempdir().unwrap());
        let (drafts, worktree) = on_worktree(&repo, dir.path()).await;
        let draft = Box::new(draft_at(12, "rename this"));
        let first = drafts.save(worktree.clone(), draft.clone()).await.unwrap();
        assert_eq!(drafts.save(worktree.clone(), draft).await.unwrap(), first);
        let kept = held(&drafts.homes, &worktree).await.unwrap();
        assert_eq!(kept.iter().map(|note| (note.id, note.body.as_str())).collect::<Vec<_>>(), [(HeldDraftId(1), "rename this")]);
    }

    /// Drafts on the worktree of `repo`, whose cache is in `dir`.
    async fn on_worktree(repo: &Repo, dir: &std::path::Path) -> (Drafts, MrKey) {
        let (client, worktree) = repo.open().await;
        (drafts(Homes { forge: Forge::Local(client), cache: Cache::in_dir(dir), others: vec![] }), worktree)
    }

    /// Drafts on the worktree of `repo`, whose cache is in `dir`, holding one draft, `nit`, under id 1.
    async fn worktree_with_a_draft(repo: &Repo, dir: &std::path::Path) -> (Drafts, MrKey) {
        let (drafts, worktree) = on_worktree(repo, dir).await;
        drafts.save(worktree.clone(), Box::new(draft_at(12, "nit"))).await.unwrap();
        (drafts, worktree)
    }

    #[tokio::test]
    async fn a_worktree_draft_is_changed_in_the_cache() {
        let (repo, dir) = (Repo::new(), tempfile::tempdir().unwrap());
        let (drafts, worktree) = worktree_with_a_draft(&repo, dir.path()).await;
        drafts.update(&worktree, HeldDraftId(1), &draft_at(12, "nit: rename")).await.unwrap();
        assert_eq!(held(&drafts.homes, &worktree).await.unwrap()[0].body, "nit: rename");
    }

    #[tokio::test]
    async fn a_worktree_draft_is_deleted_from_the_cache() {
        let (repo, dir) = (Repo::new(), tempfile::tempdir().unwrap());
        let (drafts, worktree) = worktree_with_a_draft(&repo, dir.path()).await;
        drafts.delete(&worktree, HeldDraftId(1)).await.unwrap();
        assert_eq!(held(&drafts.homes, &worktree).await.unwrap(), vec![]);
    }

    /// The draft `worktree_with_a_draft` keeps, as the diff holds it.
    fn kept_draft() -> Draft {
        draft_at(12, "nit").held_as(HeldDraftId(1), "nit")
    }

    #[tokio::test]
    async fn a_draft_edited_since_it_was_handed_over_is_not_sent() {
        let (repo, dir) = (Repo::new(), tempfile::tempdir().unwrap());
        let (drafts, worktree) = worktree_with_a_draft(&repo, dir.path()).await;
        drafts.update(&worktree, HeldDraftId(1), &draft_at(12, "nit: rename")).await.unwrap();
        assert!(drafts.hand_over(&worktree, &[kept_draft()], async { Ok(()) }).await.is_err());
        assert_eq!(held(&drafts.homes, &worktree).await.unwrap()[0].body, "nit: rename");
    }

    #[tokio::test]
    async fn handed_over_drafts_leave_the_cache_once_delivered() {
        let (repo, dir) = (Repo::new(), tempfile::tempdir().unwrap());
        let (drafts, worktree) = worktree_with_a_draft(&repo, dir.path()).await;
        assert_eq!(drafts.hand_over(&worktree, &[kept_draft()], async { Ok("delivered") }).await.unwrap(), "delivered");
        assert_eq!(held(&drafts.homes, &worktree).await.unwrap(), vec![]);
    }

    #[tokio::test]
    async fn drafts_whose_delivery_fails_stay_in_the_cache() {
        let (repo, dir) = (Repo::new(), tempfile::tempdir().unwrap());
        let (drafts, worktree) = worktree_with_a_draft(&repo, dir.path()).await;
        assert!(
            drafts.hand_over(&worktree, &[kept_draft()], async { anyhow::bail!("claude is not logged in") as Result<()> }).await.is_err()
        );
        assert_eq!(held(&drafts.homes, &worktree).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn drafts_handed_over_twice_are_delivered_once() {
        let (repo, dir) = (Repo::new(), tempfile::tempdir().unwrap());
        let (drafts, worktree) = worktree_with_a_draft(&repo, dir.path()).await;
        let delivered = std::sync::atomic::AtomicUsize::new(0);
        let deliver = || async {
            delivered.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        };
        drafts.hand_over(&worktree, &[kept_draft()], deliver()).await.unwrap();
        assert!(drafts.hand_over(&worktree, &[kept_draft()], deliver()).await.is_err());
        assert_eq!(delivered.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_draft_the_forge_already_holds_is_not_posted_twice() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/projects/acme%2Fwidgets/merge_requests/42/draft_notes"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!([held_note(5, "nit", 12)])))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/v4/projects/acme%2Fwidgets/merge_requests/42/draft_notes"))
            .respond_with(ResponseTemplate::new(201).set_body_json(held_note(6, "other", 13)))
            .expect(1)
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let drafts = drafts(homes_on(&server, dir.path()));
        let same = Box::new(draft_at(12, "nit"));
        assert_eq!(
            drafts.save(key(), same.clone()).await.unwrap(),
            Incoming::DraftSaved { key: key(), draft: same, id: HeldDraftId(5), body: "nit".into() }
        );
        let fresh = Box::new(draft_at(13, "other"));
        assert_eq!(
            drafts.save(key(), fresh.clone()).await.unwrap(),
            Incoming::DraftSaved { key: key(), draft: fresh, id: HeldDraftId(6), body: "other".into() }
        );
    }
}

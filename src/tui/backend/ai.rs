//! Jev's verdicts and readings, each kept in the cache once given.
use super::{Homes, read_cache, write_cache};
use crate::ai::steps;
use crate::ai::triage::{self, Verdict};
use crate::ai::typesafe::{Judge, TypeSafe, Unavailable};
use crate::cache::keys;
use crate::forge::{MrKey, Sha};
use crate::track::{ScoredMr, ToScore};
use crate::track_store;
use crate::tui::app::Incoming;
use chrono::Utc;
use std::sync::Arc;

#[derive(Clone)]
pub(in crate::tui) struct Ai {
    pub(super) homes: Arc<Homes>,
    /// Jev, when `[ai.typesafe]` is on and a key was found.
    pub(super) jev: Option<TypeSafe>,
}

impl Ai {
    /// Jev's verdict on a queue MR, from the cache while the MR has not moved.
    pub(in crate::tui) async fn triage(&self, mr: &crate::forge::QueueMr) -> Result<Incoming, Unavailable> {
        let key = mr.key();
        let wanted = key.clone();
        let cached: Option<Verdict> =
            read_cache(&self.homes, move |homes| homes.cache_to_read(&wanted)?.read(&keys::verdict(&wanted))).await;
        let verdict = if let Some(verdict) = cached.filter(|v| v.fresh_for(mr)) {
            verdict
        } else {
            let jev = self.jev.as_ref().ok_or_else(|| Unavailable("switched off".into()))?;
            let verdict = triage::judge_mr(jev, mr, Utc::now()).await?;
            let (wanted, saved) = (key.clone(), verdict.clone());
            write_cache("caching the verdict", &self.homes, move |homes| homes.cache_of(&wanted)?.write(&keys::verdict(&wanted), &saved))
                .await;
            verdict
        };
        Ok(Incoming::Triaged { key, verdict })
    }

    /// What Jev said before of `wanted`, while their words are the same.
    pub(in crate::tui) async fn read_step_scores(&self, wanted: Vec<ToScore>) -> Vec<ScoredMr> {
        read_cache(&self.homes, move |homes| {
            let before = |wanted: ToScore| {
                let scored = track_store::jev_score(&homes.cache, &homes.others, &wanted.mr)?;
                wanted.is_answered_by(&scored).then_some(ScoredMr { mr: wanted.mr, scored })
            };
            wanted.into_iter().filter_map(before).collect()
        })
        .await
    }

    /// Asks Jev about each of `wanted`. Those it does not answer for are left out: no guess is worth a warning.
    pub(in crate::tui) async fn score_steps(&self, wanted: &[ToScore]) -> Vec<ScoredMr> {
        let Some(jev) = &self.jev else { return vec![] };
        self.score_steps_by(jev, wanted).await
    }

    async fn score_steps_by(&self, judge: &impl Judge, wanted: &[ToScore]) -> Vec<ScoredMr> {
        let answers = futures_util::future::join_all(wanted.iter().map(|wanted| self.score(judge, wanted))).await;
        let warn = |failed: &Unavailable| tracing::warn!("Jev did not say which step an MR does: {failed}");
        answers.into_iter().filter_map(|answer| answer.inspect_err(warn).ok()).collect()
    }

    async fn score(&self, judge: &impl Judge, wanted: &ToScore) -> Result<ScoredMr, Unavailable> {
        let scored = steps::judge_steps(judge, wanted).await?;
        let (mr, saved) = (wanted.mr.clone(), scored.clone());
        write_cache("caching what Jev said of a step", &self.homes, move |homes| homes.cache_of(&mr)?.write(&keys::scored(&mr), &saved))
            .await;
        Ok(ScoredMr { mr: wanted.mr.clone(), scored })
    }

    /// Jev's reading of an open MR at `head`, from the cache once read.
    pub(in crate::tui) async fn read(
        &self,
        key: MrKey,
        head: Sha,
        waits: Option<serde_json::Value>,
        files: Vec<(String, serde_json::Value)>,
    ) -> Result<Incoming, Unavailable> {
        let (wanted, at) = (key.clone(), head.clone());
        let cached = read_cache(&self.homes, move |homes| homes.cache_to_read(&wanted)?.read(&keys::reading(&wanted, &at))).await;
        let reading = if let Some(reading) = cached {
            reading
        } else {
            let jev = self.jev.as_ref().ok_or_else(|| Unavailable("switched off".into()))?;
            let reading = triage::judge_open(jev, waits, files).await?;
            let (wanted, at, saved) = (key.clone(), head.clone(), reading.clone());
            write_cache("caching the reading", &self.homes, move |homes| {
                homes.cache_of(&wanted)?.write(&keys::reading(&wanted, &at), &saved)
            })
            .await;
            reading
        };
        Ok(Incoming::Read { key, head, reading })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::typesafe::stub::Stub;
    use crate::forge::gitlab::fixture::key;
    use crate::tui::backend::test_support::{homes_in, queue};
    use std::collections::BTreeMap;

    fn ai_in(dir: &std::path::Path) -> Ai {
        Ai { homes: homes_in(dir).into(), jev: None }
    }

    #[tokio::test]
    async fn jev_is_asked_once_per_mr_state_and_answers_from_the_cache_after() {
        let dir = tempfile::tempdir().unwrap();
        let ai = ai_in(dir.path());
        let mr = queue().review_requested[0].clone();
        let verdict = Verdict { urgency: 2.8, size: triage::Size::Large, seen: mr.updated_at };
        ai.homes.cache.write(&keys::verdict(&mr.key()), &verdict).unwrap();
        let Ok(Incoming::Triaged { verdict: cached, .. }) = ai.triage(&mr).await else { panic!("the cache answers") };
        assert_eq!(cached, verdict);
        let moved = crate::forge::QueueMr { updated_at: mr.updated_at + chrono::TimeDelta::minutes(5), ..mr };
        assert!(ai.triage(&moved).await.is_err(), "a moved MR needs Jev, which is off here");
        let reading = triage::Reading { waits_on_me: true, risks: BTreeMap::new() };
        ai.homes.cache.write(&keys::reading(&key(), &"abc".into()), &reading).unwrap();
        let Ok(Incoming::Read { reading: read, .. }) = ai.read(key(), "abc".into(), None, vec![]).await else { panic!("cached") };
        assert!(read.waits_on_me);
    }

    fn asked(number: u64, title: &str) -> ToScore {
        let step = crate::track::StepText { title: "Progress bar".into(), text: String::new() };
        ToScore {
            mr: MrKey::new("acme/widgets", number),
            title: title.into(),
            description: String::new(),
            branch: String::new(),
            steps: vec![step],
        }
    }

    fn numbers(scored: &[ScoredMr]) -> Vec<u64> {
        scored.iter().map(|scored| scored.mr.number).collect()
    }

    #[tokio::test]
    async fn an_answer_is_read_back_from_the_cache_until_the_words_of_the_mr_change() {
        let dir = tempfile::tempdir().unwrap();
        let ai = ai_in(dir.path());
        let sure = Stub(|_| Ok(serde_json::json!({"step_1": {"noul": 0.9}})));
        let answered = ai.score_steps_by(&sure, &[asked(1, "a bar")]).await;
        assert_eq!(ai.read_step_scores(vec![asked(1, "a bar"), asked(2, "a bar")]).await, answered);
        assert_eq!(ai.read_step_scores(vec![asked(1, "another bar")]).await, []);
    }

    #[tokio::test]
    async fn an_mr_jev_fails_on_leaves_the_answer_on_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let ai = ai_in(dir.path());
        let fails_on_1 = Stub(|state| {
            let title = state["merge_request"]["title"].as_str().unwrap();
            if title == "1" { Err(Unavailable("bad".into())) } else { Ok(serde_json::json!({"step_1": {"noul": 0.9}})) }
        });
        assert_eq!(numbers(&ai.score_steps_by(&fails_on_1, &[asked(1, "1"), asked(2, "2")]).await), [2]);
    }

    #[tokio::test]
    async fn with_no_jev_nothing_is_answered() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(ai_in(dir.path()).score_steps(&[asked(1, "a bar")]).await, []);
    }
}

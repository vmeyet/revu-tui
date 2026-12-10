//! One lane per MR: whatever enters it runs one at a time.
use crate::forge::MrKey;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

#[derive(Clone, Debug, Default)]
pub(super) struct Lanes(Arc<Mutex<HashMap<MrKey, Arc<AsyncMutex<()>>>>>);

impl Lanes {
    /// Waits until the lane of `key` is free; it stays taken until the guard drops.
    pub(super) async fn enter(&self, key: &MrKey) -> OwnedMutexGuard<()> {
        self.lane_of(key).lock_owned().await
    }

    /// Takes the lane of `key` only if it is free, so a caller can skip what already runs.
    pub(super) fn try_enter(&self, key: &MrKey) -> Option<OwnedMutexGuard<()>> {
        self.lane_of(key).try_lock_owned().ok()
    }

    fn lane_of(&self, key: &MrKey) -> Arc<AsyncMutex<()>> {
        let mut lanes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(lanes.entry(key.clone()).or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    async fn most_at_once(keys: [MrKey; 3]) -> usize {
        let lanes = Lanes::default();
        let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let (lanes, running, most) = (&lanes, &running, &most);
        let run = |key: MrKey| async move {
            let _lane = lanes.enter(&key).await;
            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            running.fetch_sub(1, Ordering::SeqCst);
        };
        let [a, b, c] = keys;
        tokio::join!(run(a), run(b), run(c));
        most.load(Ordering::SeqCst)
    }

    #[tokio::test(start_paused = true)]
    async fn one_mr_runs_one_at_a_time_and_two_mrs_run_side_by_side() {
        let one = MrKey::new("acme/widgets", 42);
        assert_eq!(most_at_once([one.clone(), one.clone(), one]).await, 1);
        assert_eq!(most_at_once([42, 43, 44].map(|n| MrKey::new("acme/widgets", n))).await, 3);
    }

    #[test]
    fn trying_a_taken_lane_fails_until_it_is_let_go() {
        let (lanes, one) = (Lanes::default(), MrKey::new("acme/widgets", 42));
        let taken = lanes.try_enter(&one).expect("a free lane");
        assert!(lanes.try_enter(&one).is_none());
        assert!(lanes.try_enter(&MrKey::new("acme/widgets", 43)).is_some(), "another MR has its own lane");
        drop(taken);
        assert!(lanes.try_enter(&one).is_some());
    }
}

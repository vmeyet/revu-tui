//! The plan files of the checkout, for the tracks.
use super::Homes;
use crate::open::Checkout;
use crate::track::Plans;
use std::sync::Arc;

#[derive(Clone)]
pub(in crate::tui) struct PlanReader {
    homes: Arc<Homes>,
    checkout: Option<Checkout>,
    folder: String,
}

impl PlanReader {
    pub(super) fn new(homes: Arc<Homes>, checkout: Option<Checkout>, folder: String) -> Self {
        Self { homes, checkout, folder }
    }

    /// `None` with no checkout, and when git cannot read them, which is only logged: the page shows the last ones.
    pub(in crate::tui) async fn read(&self) -> Option<Plans> {
        let checkout = self.checkout.as_ref()?;
        let plans = crate::plans::read(checkout, &self.folder, &self.homes.cache, chrono::Utc::now()).await;
        plans.inspect_err(|e| tracing::warn!("the tracks keep the plans they had: {e:#}")).ok()
    }
}

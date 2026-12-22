//! Everything GitHub answers best in GraphQL: the queue, one PR, the issues it closes, its threads, and the pending
//! review that holds my drafts until `publish` submits it.
mod drafts;
mod issues;
mod pr;
mod queue;
#[cfg(test)]
mod test_support;
mod threads;

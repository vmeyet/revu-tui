//! An issue of the forge's own tracker, as far as revu reads one: what an MR that closes it was asked to do.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Issue {
    /// `acme/widgets#7`, which both forges link from any project.
    pub(crate) reference: String,
    pub(crate) title: String,
    pub(crate) description: String,
}

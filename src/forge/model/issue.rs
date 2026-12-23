//! An issue of the forge's own tracker, as far as revu reads one: what an MR that closes it was asked to do.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Issue {
    /// `acme/widgets#7`, which both forges link from any project.
    pub(crate) reference: String,
    pub(crate) title: String,
    pub(crate) description: String,
}

/// The issues an MR closes, as far as the forge let revu read them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ClosingIssues {
    pub(crate) readable: Vec<Issue>,
    /// The forge failed to give one or more of them. One left out because the MR's readers may not see it does not count.
    pub(crate) some_unread: bool,
}

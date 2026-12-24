//! How a track is told from the others, whatever its place on screen, and how the cache and the JSON write it.
use crate::forge::{MrKey, ProjectPath};
use serde::{Serialize, Serializer};

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum TrackId {
    /// By its base MR when it was first seen: it keeps the id once that one merged or closed, and goes by its new base once that
    /// one is in another track or in none.
    Stack(MrKey),
    /// By where its file is.
    Plan { project: ProjectPath, path: String },
}

impl TrackId {
    pub(super) fn is_stack(&self) -> bool {
        matches!(self, Self::Stack(_))
    }

    /// Where the file of a plan is.
    pub(super) fn path(&self) -> Option<&str> {
        if let Self::Plan { path, .. } = self { Some(path) } else { None }
    }

    pub(super) fn project(&self) -> &ProjectPath {
        match self {
            Self::Stack(base) => &base.project,
            Self::Plan { project, .. } => project,
        }
    }

    /// From the text of `Display`. `github.com/acme/widgets!7` does not say whether `github.com` is a host or a group: the MRs
    /// of the track do, all of a stack being of one project.
    pub(super) fn read<'a>(text: &str, members: impl IntoIterator<Item = &'a MrKey>) -> Option<Self> {
        let of_stack = text.rsplit_once('!').and_then(|(project, number)| Some((project, number.parse().ok()?)));
        if let Some((project, number)) = of_stack {
            let on_their_host = members.into_iter().map(|mr| Self::Stack(MrKey { number, ..mr.clone() })).find(|id| id.to_string() == text);
            return on_their_host.or_else(|| Some(Self::Stack(MrKey::new(ProjectPath::parse(project)?, number))));
        }
        let (project, path) = text.split_once(':')?;
        Some(Self::Plan { project: ProjectPath::parse(project)?, path: path.to_owned() })
    }
}

/// `acme/widgets!42`, after its host when it is not the main one, or `acme/widgets:docs/plans/export.md`.
impl std::fmt::Display for TrackId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stack(MrKey { host, project, number }) => match host.name() {
                Some(host) => write!(f, "{host}/{project}!{number}"),
                None => write!(f, "{project}!{number}"),
            },
            Self::Plan { project, path } => write!(f, "{project}:{path}"),
        }
    }
}

impl Serialize for TrackId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::Where;

    fn on_host(host: &str, project: &str, number: u64) -> MrKey {
        MrKey { host: Where::Other(host.into()), ..MrKey::new(project, number) }
    }

    #[test]
    fn an_id_reads_back_from_its_own_text() {
        let plan = |path: &str| TrackId::Plan { project: "acme/widgets".into(), path: path.into() };
        let stacks =
            [MrKey::new("acme/widgets", 7), on_host("github.com", "acme/widgets", 7), on_host("gl.acme.test:8443", "acme/widgets", 7)];
        for id in stacks.map(TrackId::Stack).into_iter().chain([plan("docs/plans/export.md"), plan("docs/plans/a:b.md")]) {
            let member = match &id {
                TrackId::Stack(base) => MrKey { number: 8, ..base.clone() },
                TrackId::Plan { .. } => MrKey::new("acme/widgets", 8),
            };
            assert_eq!(TrackId::read(&id.to_string(), [&member]), Some(id));
        }
    }

    #[test]
    fn the_mrs_of_a_stack_tell_its_host_from_a_group_named_like_one() {
        let text = "github.com/acme/widgets!7";
        let of_group = MrKey::new("github.com/acme/widgets", 7);
        assert_eq!(
            TrackId::read(text, [&on_host("github.com", "acme/widgets", 8)]),
            Some(TrackId::Stack(on_host("github.com", "acme/widgets", 7)))
        );
        assert_eq!(TrackId::read(text, [&MrKey { number: 8, ..of_group.clone() }]), Some(TrackId::Stack(of_group.clone())));
        assert_eq!(TrackId::read(text, []), Some(TrackId::Stack(of_group)), "with no MR to tell");
    }

    #[test]
    fn a_text_that_is_no_id_reads_as_none() {
        for text in ["", "!", "widgets!7", "acme/widgets", "../..!7", "acme/widgets!99999999999999999999999", ":docs/x.md"] {
            assert_eq!(TrackId::read(text, []), None, "{text:?}");
        }
    }
}

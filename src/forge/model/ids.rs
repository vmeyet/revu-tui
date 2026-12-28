//! The names an MR, its project, a commit and a thread go by.
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Display, serde as a plain JSON string, and a test-only `From<&str>` for a text newtype whose
/// `parse` keeps its invariant: reading JSON goes through `parse` too.
macro_rules! parsed_text {
    ($name:ident, $what:literal) => {
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                $name::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("`{text}` is not {}", $what)))
            }
        }

        #[cfg(test)]
        impl From<&str> for $name {
            fn from(text: &str) -> Self {
                $name::parse(text).unwrap_or_else(|| panic!("`{text}` is not {}", $what))
            }
        }
    };
}

/// The one way an MR is addressed: the path of its project (`group/sub/project`, `owner/repo`)
/// and its number there.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct MrKey {
    /// The host it lives on: a queue can hold several.
    #[serde(default, skip_serializing_if = "Where::is_main")]
    pub(crate) host: Where,
    pub(crate) project: ProjectPath,
    pub(crate) number: u64,
}

impl MrKey {
    pub(crate) fn new(project: impl Into<ProjectPath>, number: u64) -> Self {
        Self { host: Where::Main, project: project.into(), number }
    }

    /// Whether both name one MR: forges ignore letter case in a project's path, and a reader may type any.
    pub(crate) fn is_same_mr(&self, other: &Self) -> bool {
        let same_project = self.project.as_str().eq_ignore_ascii_case(other.project.as_str());
        same_project && self.host == other.host && self.number == other.number
    }

    /// A worktree on this machine, not an MR on a forge: its diff changes under one head, so nothing of it is cached.
    pub(crate) fn is_local(&self) -> bool {
        self.host == Where::Local
    }
}

/// A forge's host, `name` or `name:port`. It names a cache folder and a keychain account, so nothing that reaches
/// outside a folder passes: no `..`, no `/`, no path. Kept as typed: two names differing in case are two hosts, as
/// their cache folders and keychain entries are.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Host(Arc<str>);

impl Host {
    /// The URL parser keeps `.` and `..` as names, hence the dot rule.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let parsed = url::Url::parse(&format!("https://{text}")).ok();
        let whole = parsed.and_then(|url| authority(&url)).is_some_and(|authority| authority.eq_ignore_ascii_case(text));
        let dotted = text.starts_with('.') || text.contains("..");
        (whole && !dotted).then(|| Self(text.into()))
    }

    /// The host that serves `url`, its port kept when it is not the scheme's own.
    pub(crate) fn of_url(url: &url::Url) -> Option<Self> {
        Self::parse(&authority(url)?)
    }

    /// `parse`, failing with the text it refused.
    pub(crate) fn named(text: &str) -> anyhow::Result<Self> {
        Self::parse(text).ok_or_else(|| anyhow::anyhow!("not a host name: {text:?}"))
    }

    /// Where `revu local` keeps its cache; no forge answers there.
    pub(crate) fn local() -> Self {
        Self(crate::forge::local::HOST.into())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

parsed_text!(Host, "a host name");

fn authority(url: &url::Url) -> Option<String> {
    let name = url.host_str()?;
    Some(url.port().map_or_else(|| name.to_owned(), |port| format!("{name}:{port}")))
}

/// Which host an MR lives on. `MrKey` stores it as its `host`: none for the main one, the name of another,
/// `local` for a worktree.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Where {
    /// The host `revu` started with.
    #[default]
    Main,
    /// Another host I am logged in to, whose queue the main one merges.
    Other(Host),
    /// A worktree on this machine, on `revu local`.
    Local,
}

impl Where {
    pub(crate) fn is_main(&self) -> bool {
        *self == Where::Main
    }

    /// The other host it names, if any.
    pub(crate) fn other(&self) -> Option<&Host> {
        match self {
            Where::Other(host) => Some(host),
            Where::Main | Where::Local => None,
        }
    }

    /// The name a key stores, `None` for the main host: what tells two hosts' MRs of one path apart.
    pub(crate) fn name(&self) -> Option<&str> {
        match self {
            Where::Main => None,
            Where::Other(host) => Some(host.as_str()),
            Where::Local => Some(crate::forge::local::HOST),
        }
    }
}

impl Serialize for Where {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.name().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Where {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<String>::deserialize(deserializer)?.as_deref() {
            None => Where::Main,
            Some(crate::forge::local::HOST) => Where::Local,
            Some(text) => Where::Other(Host::named(text).map_err(serde::de::Error::custom)?),
        })
    }
}

/// A project's path on its forge: `group/sub/project` on GitLab, `owner/repo` on GitHub.
/// Two or more `/`-separated names of ASCII letters, digits, `-`, `_` and `.`, none of them `.`
/// or `..`, so it can name a cache folder. Stored as a plain JSON string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct ProjectPath(Arc<str>);

impl ProjectPath {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let name = |part: &str| {
            !matches!(part, "" | "." | "..") && part.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        };
        (text.contains('/') && text.split('/').all(name)).then(|| Self(text.into()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// The project's page on `host`, where both forges serve it.
    pub(crate) fn web_url(&self, host: &str) -> String {
        format!("https://{host}/{}", self.0)
    }
}

parsed_text!(ProjectPath, "a project path");

/// A commit id: 1 to 64 hex digits, never anything else, so it can name a cache file.
/// Stored as a plain JSON string.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Sha(Arc<str>);

impl Sha {
    /// SHA-256 object names are 64 digits; SHA-1 ones 40.
    const MAX_LEN: usize = 64;

    pub(crate) fn parse(text: &str) -> Option<Self> {
        let valid = (1..=Self::MAX_LEN).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit());
        valid.then(|| Self(text.into()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Its first 8 digits, enough for a reader to tell commits apart.
    pub(crate) fn short(&self) -> &str {
        self.0.get(..8).unwrap_or(&self.0)
    }
}

parsed_text!(Sha, "a commit sha");

/// A thread's id as its forge names it: GitLab's discussion id, GitHub's review thread node id.
/// Any text the forge sent; stored as a plain JSON string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct ThreadId(Arc<str>);

impl ThreadId {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for ThreadId {
    fn from(id: &str) -> Self {
        Self(id.into())
    }
}

impl From<String> for ThreadId {
    fn from(id: String) -> Self {
        Self(id.into())
    }
}

impl std::fmt::Display for ThreadId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A number the forge gave one of its things, its own type per thing so one is never sent for another.
/// Stored as a plain JSON number.
macro_rules! forge_number {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub(crate) struct $name(pub(crate) u64);

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

forge_number!(
    /// One run of a CI job: run again, the job gets a new number.
    JobId
);

forge_number!(
    /// A project's numeric id on its forge, which a user may type in place of its path (`123!42`).
    ProjectId
);
forge_number!(
    /// A published note's id on its forge.
    NoteId
);
forge_number!(
    /// The id of a draft held unpublished: by the forge, or by the cache for a worktree.
    HeldDraftId
);
forge_number!(
    /// The forge's id for a suggestion it applies itself.
    SuggestionId
);
forge_number!(
    /// The forge's id for one pending mention, which marking it done names.
    MentionId
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::Refs;

    #[test]
    fn a_sha_holds_hex_digits_only_so_no_cache_path_comes_from_anything_else() {
        assert_eq!(Sha::parse("0123abcDEF").map(|sha| sha.to_string()).as_deref(), Some("0123abcDEF"));
        for bad in ["", "../etc", "ab/cd", "beef ", "g", &"a".repeat(65)] {
            assert_eq!(Sha::parse(bad), None, "{bad:?}");
        }
        assert!(serde_json::from_str::<Refs>(r#"{"base": "aaaa", "start": "aaaa", "head": "../../x"}"#).is_err());
    }

    #[test]
    fn a_project_path_holds_plain_names_only_so_no_cache_path_climbs_out() {
        for good in ["acme/widgets", "acme/sub.group/My_Widgets-2"] {
            assert_eq!(ProjectPath::parse(good).map(|path| path.to_string()).as_deref(), Some(good));
        }
        for bad in [
            "",
            "solo",
            "acme/",
            "/acme/widgets",
            "acme//widgets",
            "acme/..",
            "./widgets",
            "acme/wid gets",
            "acme+widgets",
            "acme\\widgets",
        ] {
            assert_eq!(ProjectPath::parse(bad), None, "{bad:?}");
        }
        assert!(serde_json::from_str::<MrKey>(r#"{"project": "../../etc", "number": 1}"#).is_err());
    }

    #[test]
    fn a_forge_number_is_stored_and_shown_as_the_plain_number() {
        assert_eq!(serde_json::to_string(&NoteId(503)).unwrap(), "503");
        assert_eq!(serde_json::from_str::<HeldDraftId>("209").unwrap(), HeldDraftId(209));
        assert_eq!(ProjectId(7).to_string(), "7");
    }

    #[test]
    fn only_a_plain_host_name_passes() {
        for host in ["gitlab.com", "gl.acme.dev", "gitlab.acme.dev:8443", "GitLab.com", "localhost", "[fd00::1]:8443"] {
            assert!(Host::parse(host).is_some(), "{host}");
        }
        for host in ["", ".", "..", "/", "../etc", "a/b", "a\\b", "a..b", "nina@gitlab.com", "gitlab.com?x", "gitlab.com:x", "gitlab.com/"]
        {
            assert_eq!(Host::parse(host), None, "{host:?}");
        }
    }

    #[test]
    fn the_local_cache_folder_is_a_plain_host_name_too() {
        assert_eq!(Host::parse(crate::forge::local::HOST), Some(Host::local()));
    }

    #[test]
    fn a_key_names_its_host_as_it_always_did() {
        let keys = [
            (r#"{"project":"acme/widgets","number":42}"#, Where::Main),
            (r#"{"host":"github.com","project":"acme/widgets","number":42}"#, Where::Other("github.com".into())),
            (r#"{"host":"local","project":"acme/widgets","number":42}"#, Where::Local),
        ];
        for (json, host) in keys {
            let key: MrKey = serde_json::from_str(json).unwrap();
            assert_eq!(key.host, host);
            assert_eq!(serde_json::to_string(&key).unwrap(), json);
        }
    }

    #[test]
    fn a_key_whose_host_is_a_path_is_refused() {
        assert!(serde_json::from_str::<MrKey>(r#"{"host": "../x", "project": "acme/widgets", "number": 1}"#).is_err());
    }
}

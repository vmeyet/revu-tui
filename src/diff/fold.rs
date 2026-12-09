//! What is folded in a review, cached per MR so reopening restores it.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Fold {
    #[default]
    Open,
    Closed,
}

/// What the reader asks of a fold: `zo`, `zc` or `za`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FoldMove {
    Open,
    Close,
    Toggle,
}

impl FoldMove {
    /// The fold this move leaves where `now` was.
    pub(crate) fn after(self, now: Fold) -> Fold {
        match (self, now) {
            (FoldMove::Open, _) | (FoldMove::Toggle, Fold::Closed) => Fold::Open,
            (FoldMove::Close, _) | (FoldMove::Toggle, Fold::Open) => Fold::Closed,
        }
    }
}

/// A `[review] fold` glob, read when the config loads: a typo is an error there, not a file left open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct FoldGlob(glob::Pattern);

impl FoldGlob {
    fn matches(&self, path: &str) -> bool {
        self.0.matches(path)
    }
}

impl TryFrom<String> for FoldGlob {
    type Error = glob::PatternError;

    fn try_from(written: String) -> Result<Self, Self::Error> {
        glob::Pattern::new(&written).map(Self)
    }
}

impl From<FoldGlob> for String {
    fn from(glob: FoldGlob) -> Self {
        glob.0.as_str().to_owned()
    }
}

#[cfg(test)]
impl From<&str> for FoldGlob {
    fn from(written: &str) -> Self {
        Self::try_from(written.to_owned()).unwrap()
    }
}

/// What `initial` needs to know about a file; kept apart from the API types on purpose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileMeta {
    pub(crate) path: String,
    pub(crate) too_large: bool,
    pub(crate) binary: bool,
}

/// A missing key means open.
/// A closed file the reader opens is kept as `Open`, which wins over `initial` closing it again.
/// Hunks always start open, so only closed ones have a key.
/// Hunks nest under their file path because JSON has no tuple keys.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FoldState {
    #[serde(default)]
    pub(crate) files: BTreeMap<String, Fold>,
    #[serde(default)]
    pub(crate) hunks: BTreeMap<String, BTreeMap<usize, Fold>>,
}

impl FoldState {
    /// Closes what nobody wants to read first: huge files, binaries and the configured globs.
    pub(crate) fn initial(files: &[FileMeta], fold_globs: &[FoldGlob]) -> Self {
        let closed = |file: &FileMeta| file.too_large || file.binary || fold_globs.iter().any(|glob| glob.matches(&file.path));
        let files = files.iter().filter(|f| closed(f)).map(|f| (f.path.clone(), Fold::Closed)).collect();
        Self { files, hunks: BTreeMap::new() }
    }

    pub(crate) fn file_fold(&self, path: &str) -> Fold {
        self.files.get(path).copied().unwrap_or_default()
    }

    pub(crate) fn hunk_fold(&self, path: &str, index: usize) -> Fold {
        self.hunks.get(path).and_then(|h| h.get(&index)).copied().unwrap_or_default()
    }

    pub(crate) fn file_is_open(&self, path: &str) -> bool {
        self.file_fold(path) == Fold::Open
    }

    pub(crate) fn hunk_is_open(&self, path: &str, index: usize) -> bool {
        self.hunk_fold(path, index) == Fold::Open
    }

    /// The file at `path` open or closed, whatever it was; one already so adds no key.
    pub(crate) fn with_file(&self, path: &str, fold: Fold) -> Self {
        if self.file_fold(path) == fold {
            return self.clone();
        }
        let mut files = self.files.clone();
        files.insert(path.to_owned(), fold);
        Self { files, hunks: self.hunks.clone() }
    }

    /// Hunk `index` of the file at `path` open or closed, whatever it was; the file's own fold stays.
    pub(crate) fn with_hunk(&self, path: &str, index: usize, fold: Fold) -> Self {
        let mut hunks = self.hunks.clone();
        let mut in_file = hunks.remove(path).unwrap_or_default();
        match fold {
            Fold::Open => in_file.remove(&index),
            Fold::Closed => in_file.insert(index, fold),
        };
        if !in_file.is_empty() {
            hunks.insert(path.to_owned(), in_file);
        }
        Self { files: self.files.clone(), hunks }
    }

    /// The file at `path` and its `hunks` open, the other hunks as they were.
    pub(crate) fn with_opened(&self, path: &str, hunks: &[usize]) -> Self {
        hunks.iter().fold(self.with_file(path, Fold::Open), |fold, &hunk| fold.with_hunk(path, hunk, Fold::Open))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileMeta {
        FileMeta { path: path.into(), too_large: false, binary: false }
    }

    #[test]
    fn everything_starts_open() {
        let state = FoldState::default();
        assert!(state.file_is_open("src/a.rs"));
        assert!(state.hunk_is_open("src/a.rs", 0));
    }

    #[test]
    fn initial_closes_large_binary_and_glob_matches() {
        let files = [
            file("src/a.rs"),
            FileMeta { too_large: true, ..file("data.json") },
            FileMeta { binary: true, ..file("logo.png") },
            file("Cargo.lock"),
            file("src/snapshots/x.snap"),
        ];
        let globs = ["*.lock".into(), "**/*.snap".into()];
        let state = FoldState::initial(&files, &globs);
        assert!(state.file_is_open("src/a.rs"));
        assert!(!state.file_is_open("data.json"));
        assert!(!state.file_is_open("logo.png"));
        assert!(!state.file_is_open("Cargo.lock"));
        assert!(!state.file_is_open("src/snapshots/x.snap"));
        assert_eq!(state.files.len(), 4);
    }

    #[test]
    fn opening_a_closed_file_is_kept_as_open() {
        let closed = FoldState::default().with_file("a", Fold::Closed);
        let reopened = closed.with_file("a", Fold::Open);
        assert_eq!(reopened.files, BTreeMap::from([("a".to_owned(), Fold::Open)]));
        assert!(!closed.file_is_open("a"), "the source is untouched");
    }

    #[test]
    fn opening_a_file_already_open_adds_no_key() {
        assert_eq!(FoldState::default().with_file("a", Fold::Open), FoldState::default());
    }

    #[test]
    fn closing_then_opening_a_hunk_returns_to_the_same_value_and_leaves_no_key() {
        let state = FoldState::default();
        let hunk_closed = state.with_hunk("a", 2, Fold::Closed);
        assert!(!hunk_closed.hunk_is_open("a", 2));
        assert!(hunk_closed.hunk_is_open("a", 1));
        assert_eq!(hunk_closed.with_hunk("a", 2, Fold::Open), state);
    }

    #[test]
    fn opening_or_closing_a_file_twice_is_the_same_as_once() {
        for fold in [Fold::Open, Fold::Closed] {
            let once = FoldState::default().with_file("a", fold);
            assert_eq!(once.file_fold("a"), fold);
            assert_eq!(once.with_file("a", fold), once);
        }
    }

    #[test]
    fn opening_or_closing_a_hunk_twice_is_the_same_as_once() {
        for fold in [Fold::Open, Fold::Closed] {
            let once = FoldState::default().with_hunk("a", 2, fold);
            assert_eq!(once.hunk_fold("a", 2), fold);
            assert_eq!(once.with_hunk("a", 2, fold), once);
        }
    }

    #[test]
    fn only_a_toggle_depends_on_the_fold_it_starts_from() {
        let after = |fold_move: FoldMove| [Fold::Open, Fold::Closed].map(|now| fold_move.after(now));
        assert_eq!(after(FoldMove::Open), [Fold::Open, Fold::Open]);
        assert_eq!(after(FoldMove::Close), [Fold::Closed, Fold::Closed]);
        assert_eq!(after(FoldMove::Toggle), [Fold::Closed, Fold::Open]);
    }

    #[test]
    fn round_trips_through_json() {
        let state = FoldState::default().with_file("a", Fold::Closed).with_hunk("b", 3, Fold::Closed);
        let text = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<FoldState>(&text).unwrap(), state);
    }
}

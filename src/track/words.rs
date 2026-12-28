//! The name and the description the reader gave a track, which go over what its plan or its MRs say.
use super::{About, Choice, Track, TrackId};
use crate::forge::MrKey;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const MOST_CHARS: usize = 300;

/// What the reader or an AI wrote of a track or of a step: one clean line, never empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct TrackText(String);

impl TrackText {
    /// `None` when nothing is left of `raw`.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let words = crate::sanitize::text(raw).split_whitespace().collect::<Vec<_>>().join(" ");
        (!words.is_empty()).then(|| Self(words.chars().take(MOST_CHARS).collect()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Through `parse`, as anything may have written the file.
impl<'de> Deserialize<'de> for TrackText {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(deserializer)?).ok_or_else(|| serde::de::Error::custom("an empty text"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackField {
    Name,
    Description,
}

/// A field the reader did not write, or emptied, is `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Words {
    #[serde(default, deserialize_with = "cleaned", skip_serializing_if = "Option::is_none")]
    name: Option<TrackText>,
    #[serde(default, deserialize_with = "cleaned", skip_serializing_if = "Option::is_none")]
    description: Option<TrackText>,
}

/// Through `parse`, as anything may have written the file.
fn cleaned<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<TrackText>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.and_then(|raw| TrackText::parse(&raw)))
}

impl Words {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `self`, and each field it lacks from `others`.
    pub(super) fn or(self, others: &Self) -> Self {
        Self { name: self.name.or_else(|| others.name.clone()), description: self.description.or_else(|| others.description.clone()) }
    }

    pub(super) fn with(self, field: TrackField, text: Option<TrackText>) -> Self {
        match field {
            TrackField::Name => Self { name: text, ..self },
            TrackField::Description => Self { description: text, ..self },
        }
    }

    pub(super) fn over(&self, track: Track) -> Track {
        let name = self.name.as_ref().map_or(track.name, |name| name.as_str().to_owned());
        let description = self.description.as_ref().map(|text| About::by_reader(text.as_str())).or(track.description);
        Track { name, description, ..track }
    }
}

/// What the reader changed in a track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Edit {
    pub(super) track: TrackId,
    /// Its MRs, which find it should its id have changed since.
    pub(super) members: BTreeSet<MrKey>,
    pub(super) change: Change,
    pub(super) written_on: NaiveDate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Change {
    /// An empty text gives the track its own words back.
    Text(TrackField, Option<TrackText>),
    /// With no choice, whether it is in the track is a question again.
    Mr(MrKey, Option<Choice>),
    /// Its place among my tracks, from the top.
    Rank(usize),
    /// Whether it is in the archive.
    Archive(bool),
}

impl Change {
    /// It is work on the track, which then shows and is remembered longer; where it is on the page is not.
    pub(super) fn is_work(&self) -> bool {
        matches!(self, Self::Text(..) | Self::Mr(..))
    }
}

impl Edit {
    pub(crate) fn of_track(track: &Track, field: TrackField, text: Option<TrackText>, today: NaiveDate) -> Self {
        Self::new(track, Change::Text(field, text), today)
    }

    pub(crate) fn of_mr(track: &Track, mr: MrKey, choice: Option<Choice>, today: NaiveDate) -> Self {
        Self::new(track, Change::Mr(mr, choice), today)
    }

    pub(super) fn of_rank(track: &Track, rank: usize, today: NaiveDate) -> Self {
        Self::new(track, Change::Rank(rank), today)
    }

    /// Into the archive, or back on the page when it is there.
    pub(crate) fn of_archive(track: &Track, today: NaiveDate) -> Self {
        Self::new(track, Change::Archive(!track.is_archived()), today)
    }

    fn new(track: &Track, change: Change, today: NaiveDate) -> Self {
        let members = track.every_mr().map(crate::forge::QueueMr::key).collect();
        Self { track: track.id.clone(), members, change, written_on: today }
    }

    /// What it writes: a newer edit of the same one replaces it.
    pub(crate) fn target(&self) -> String {
        match &self.change {
            Change::Text(field, _) => format!("{field:?} {}", self.track),
            Change::Mr(mr, _) => format!("{mr:?} {}", self.track),
            Change::Rank(_) => format!("rank {}", self.track),
            Change::Archive(_) => format!("archive {}", self.track),
        }
    }
}

impl Track {
    pub(crate) fn text_of(&self, field: TrackField) -> &str {
        match field {
            TrackField::Name => &self.name,
            TrackField::Description => self.description.as_ref().map_or("", |about| &about.text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::plan_track;
    use super::*;

    #[test]
    fn a_description_i_wrote_replaces_the_goal_of_the_plan_and_says_it_is_mine() {
        let track = plan_track("# Plan: bulk export\n\n## Goal\nAnyone can export.\n\n## Steps\n- [ ] **A. Job.**\n");
        let words = Words { name: None, description: TrackText::parse("For finance") };
        let about = words.over(track).about(|_| String::new(), |_| String::new());
        assert_eq!(serde_json::to_value(about).unwrap(), serde_json::json!({"text": "For finance", "by": "reader"}));
    }

    #[test]
    fn what_the_reader_writes_becomes_one_clean_short_line() {
        let text = |raw: &str| TrackText::parse(raw).map(|text| text.0);
        assert_eq!(text("  Bulk\n\texport\u{202e}\u{1b} ").as_deref(), Some("Bulk export"));
        assert_eq!(text(" \u{200b}\n"), None);
        assert_eq!(text(&"é".repeat(400)).map(|text| text.chars().count()), Some(MOST_CHARS));
    }

    #[test]
    fn words_read_from_a_file_are_cleaned_too() {
        let words: Words = serde_json::from_str(r#"{"name": "Bulk\u001b\nexport", "description": ""}"#).unwrap();
        assert_eq!(words, Words { name: TrackText::parse("Bulk export"), description: None });
    }
}

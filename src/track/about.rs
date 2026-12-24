//! What a track is about, in one line, and who wrote it.
use super::Track;
use crate::forge::QueueMr;
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct About {
    pub(crate) text: String,
    pub(crate) by: Writer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Writer {
    Reader,
    /// The goal of the plan.
    Plan,
    Ai,
    /// Nobody: what revu knows of its MRs.
    Facts,
}

impl About {
    pub(super) fn by_plan(text: &str) -> Self {
        Self { text: text.to_owned(), by: Writer::Plan }
    }

    pub(super) fn by_reader(text: &str) -> Self {
        Self { text: text.to_owned(), by: Writer::Reader }
    }
}

impl Track {
    /// Its description, else what an AI wrote of it, else who writes its MRs and when one last changed: `nina · 2h`, in the words
    /// `author` and `day` give.
    pub(crate) fn about(&self, author: impl FnOnce(&QueueMr) -> String, day: impl FnOnce(DateTime<Utc>) -> String) -> About {
        let by_ai = || self.overview.as_ref().map(|text| About { text: text.as_str().to_owned(), by: Writer::Ai });
        self.description.clone().or_else(by_ai).unwrap_or_else(|| {
            let facts = [self.every_mr().next().map(author), self.last_changed().map(day)];
            About { text: facts.into_iter().flatten().collect::<Vec<_>>().join(" · "), by: Writer::Facts }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{mr, plan_track, tracks};
    use super::*;
    use crate::forge::Sections;
    use crate::track::Memory;

    fn about(track: &Track) -> About {
        track.about(|mr| mr.author.clone(), |day| day.date_naive().to_string())
    }

    #[test]
    fn a_plan_is_about_its_goal() {
        let track = plan_track("# Plan: bulk export\n\n## Goal\nAnyone can export a report.\n\n## Steps\n- [ ] **A. Job.**\n");
        assert_eq!(about(&track), About::by_plan("Anyone can export a report."));
    }

    #[test]
    fn a_stack_nobody_described_says_who_writes_it_and_when_it_last_changed() {
        let sections = Sections { mine: vec![mr(1, "nina", "a", "main"), mr(2, "nina", "b", "a")], ..Sections::default() };
        assert_eq!(about(&tracks(&sections, None, &Memory::default())[0]), About { text: "nina · 2026-09-01".into(), by: Writer::Facts });
    }
}

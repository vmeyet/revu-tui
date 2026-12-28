//! Which lines of an MR's files its CI ran, and why that is not known.
use super::super::Kind;
use super::{JobId, PipelineStatus};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// What the reports of a pipeline say of the changed files of an MR, by each file's new path in the diff.
/// A file or a line they do not name is absent: nobody measured it, which is not the same as "not covered".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Coverage {
    pub(crate) files: BTreeMap<String, FileCoverage>,
    /// The changed files a report names that are kept out of `files`: which lines they speak of is not sure.
    pub(crate) left_out: BTreeMap<String, LeftOut>,
    /// The jobs that failed, as they may, and sent no report: a line only they run is not covered in `files`.
    pub(crate) failed_jobs: Vec<String>,
}

impl Coverage {
    /// Whether asking again for the same head would answer the same: a job run again may still send its report.
    pub(crate) fn is_final(&self) -> bool {
        self.failed_jobs.is_empty()
    }

    /// The same coverage with those of `paths` it has left out for `reason`.
    pub(crate) fn leaving_out(mut self, paths: impl IntoIterator<Item = String>, reason: LeftOut) -> Self {
        for path in paths {
            if self.files.remove(&path).is_some() {
                self.left_out.insert(path, reason);
            }
        }
        self
    }
}

/// Why a changed file has no coverage though its pipeline has some.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LeftOut {
    /// The pipeline tested the file merged with changes of the target branch, which may have moved its lines.
    ChangedOnTarget,
    /// The forge withheld its diff, so which lines the MR adds is not known.
    DiffWithheld,
}

impl fmt::Display for LeftOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LeftOut::ChangedOnTarget => "the target branch changed the file too, so the lines tested may not be these",
            LeftOut::DiffWithheld => "its diff is too large for the forge to send",
        })
    }
}

/// What the reports say of the lines of one file, by line number on the new side.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FileCoverage(BTreeMap<u32, LineCoverage>);

/// Whether a test ran a line. Ordered so the greater of two reports is what both say together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LineCoverage {
    NotCovered,
    Covered,
}

impl FileCoverage {
    /// `None` for a line no report names.
    pub(crate) fn line(&self, number: u32) -> Option<LineCoverage> {
        self.0.get(&number).copied()
    }

    /// Adds what a report says of a line: one hit anywhere covers it, whatever the others say.
    pub(crate) fn record(&mut self, number: u32, says: LineCoverage) {
        self.0.entry(number).and_modify(|known| *known = says.max(*known)).or_insert(says);
    }

    pub(crate) fn record_all(&mut self, other: &Self) {
        for (&number, &says) in &other.0 {
            self.record(number, says);
        }
    }
}

/// What one report says of the files of a diff, by path in the repository, before the others join it.
pub(crate) type JobReport = BTreeMap<String, FileCoverage>;

/// The reports of a pipeline by the job that sent them. That of a job never changes, as a job run again gets a new id:
/// one read for a diff holds as long as that diff does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct JobReports(pub(crate) BTreeMap<JobId, JobReport>);

/// A coverage and the reports it is merged from, for a later reading to download only the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MergedCoverage {
    pub(crate) coverage: Coverage,
    pub(crate) reports: JobReports,
}

/// Why an MR has no coverage to show: every case where a mark could be wrong ends in one of these.
/// It travels as an error inside a backend, so `Forge::coverage` hands it back as a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoCoverage {
    /// No pipeline ran for the MR.
    NoPipeline,
    /// The newest pipeline did not pass: one still running or failed lacks some reports.
    PipelineIs(PipelineStatus),
    /// The newest pipeline did not run on the head the reader sees.
    OtherCommit,
    /// No job of the pipeline holds a coverage report.
    NoReport,
    /// No job holds a report any more, if one did: files its jobs kept expired on that day.
    Expired(DateTime<Utc>),
    /// A job split in parts, as `test 1/4`, has a part with no report.
    MissingPart,
    /// The pipeline started others, whose reports may cover what its own do not.
    ChildPipelines,
    /// The target branch moved too far from the head for the forge to list what it changed.
    TargetTooFar,
    /// The reports are larger, or more, than revu reads.
    TooBig,
    /// A report is damaged, or is not in the format it says.
    Unreadable,
    /// A report does not say which files of the repository it speaks of.
    UnknownPaths,
    /// revu does not read coverage from this forge yet.
    Unsupported(Kind),
}

impl fmt::Display for NoCoverage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoCoverage::NoPipeline => f.write_str("no pipeline ran for it"),
            NoCoverage::PipelineIs(status) => {
                write!(f, "its newest pipeline is `{}`, and coverage needs one that passed", status.word())
            }
            NoCoverage::OtherCommit => f.write_str("its newest pipeline ran on another commit than its head"),
            NoCoverage::NoReport => f.write_str("its newest pipeline has no coverage report"),
            NoCoverage::Expired(day) => {
                write!(f, "its newest pipeline has no coverage report, and files of its jobs expired on {}", day.format("%-d %b %Y"))
            }
            NoCoverage::MissingPart => f.write_str("a job split in parts has a coverage report for some of them only"),
            NoCoverage::ChildPipelines => f.write_str("its newest pipeline started child pipelines, whose reports revu does not read yet"),
            NoCoverage::TargetTooFar => f.write_str("its target branch moved too far to tell which files it changed"),
            NoCoverage::TooBig => f.write_str("its coverage reports are too big"),
            NoCoverage::Unreadable => f.write_str("a coverage report cannot be read"),
            NoCoverage::UnknownPaths => f.write_str("a coverage report does not say where its files are in the project"),
            NoCoverage::Unsupported(Kind::GitHub) => f.write_str("revu does not read coverage from GitHub yet"),
            NoCoverage::Unsupported(_) => f.write_str("revu does not read coverage here yet"),
        }
    }
}

impl std::error::Error for NoCoverage {}

impl NoCoverage {
    /// The reason in one word, for scripts.
    pub(crate) fn code(self) -> String {
        let code = match self {
            NoCoverage::NoPipeline => "no_pipeline",
            NoCoverage::PipelineIs(status) => return format!("pipeline_{}", status.word()),
            NoCoverage::OtherCommit => "other_commit",
            NoCoverage::NoReport => "no_report",
            NoCoverage::Expired(_) => "expired",
            NoCoverage::MissingPart => "missing_part",
            NoCoverage::ChildPipelines => "child_pipelines",
            NoCoverage::TargetTooFar => "target_too_far",
            NoCoverage::TooBig => "too_big",
            NoCoverage::Unreadable => "unreadable",
            NoCoverage::UnknownPaths => "unknown_paths",
            NoCoverage::Unsupported(_) => "unsupported",
        };
        code.to_owned()
    }
}

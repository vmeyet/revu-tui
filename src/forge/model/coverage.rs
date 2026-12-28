//! Which lines of an MR's files its CI ran, and why that is not known.
use super::super::Kind;
use super::PipelineStatus;
use std::collections::BTreeMap;
use std::fmt;

/// What the reports of a pipeline say of the changed files of an MR, by each file's new path in the diff.
/// A file or a line they do not name is absent: nobody measured it, which is not the same as "not covered".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Coverage {
    pub(crate) files: BTreeMap<String, FileCoverage>,
}

/// What the reports say of the lines of one file, by line number on the new side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileCoverage(BTreeMap<u32, LineCoverage>);

/// Whether a test ran a line. Ordered so the greater of two reports is what both say together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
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

    pub(crate) fn record_all(&mut self, other: Self) {
        for (number, says) in other.0 {
            self.record(number, says);
        }
    }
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
    /// The host answers a report with a link to another one, which revu does not follow yet.
    KeptElsewhere,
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
            NoCoverage::KeptElsewhere => f.write_str("its coverage reports are kept on another host, which revu does not read yet"),
            NoCoverage::TooBig => f.write_str("its coverage reports are too big"),
            NoCoverage::Unreadable => f.write_str("a coverage report cannot be read"),
            NoCoverage::UnknownPaths => f.write_str("a coverage report does not say where its files are in the project"),
            NoCoverage::Unsupported(Kind::GitHub) => f.write_str("revu does not read coverage from GitHub yet"),
            NoCoverage::Unsupported(_) => f.write_str("revu does not read coverage here yet"),
        }
    }
}

impl std::error::Error for NoCoverage {}

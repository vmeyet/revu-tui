//! What the coverage reports of a pipeline say of the files of a diff. Pure: bytes in, `Coverage` out.
//! A report is untrusted: its size is capped, nothing in it opens a file, and no text of it is kept or shown.
mod cobertura;
mod paths;

use crate::diff::{Hunk, LineKind};
use crate::forge::{Coverage, FileCoverage, LineCoverage, NoCoverage, ProjectPath};
use flate2::bufread::MultiGzDecoder;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufReader, Read as _};

/// The most a report may unpack to: ten times what a large project's holds.
const MAX_UNPACKED_BYTES: u64 = 64 * 1024 * 1024;

/// What one report says of the wanted files, by path in the repository, before the others join it.
pub(crate) type Report = BTreeMap<String, FileCoverage>;

/// Reads a gzipped Cobertura report of the project whose checkout is `checkout`, for the files `wanted`.
pub(crate) fn read_report(gzip: &[u8], checkout: &ProjectPath, wanted: &BTreeSet<String>) -> Result<Report, NoCoverage> {
    read_within(MAX_UNPACKED_BYTES, gzip, checkout, wanted)
}

fn read_within(max: u64, gzip: &[u8], checkout: &ProjectPath, wanted: &BTreeSet<String>) -> Result<Report, NoCoverage> {
    let mut xml = BufReader::new(MultiGzDecoder::new(gzip).take(max + 1));
    let read = cobertura::read(&mut xml, checkout, wanted);
    let is_past_max = xml.get_ref().limit() == 0;
    if is_past_max { Err(NoCoverage::TooBig) } else { read }
}

/// What all the reports of a pipeline say together: a line is not covered only when each one that names it says so.
pub(crate) fn merge(reports: Vec<Report>) -> Coverage {
    let mut merged = Coverage::default();
    for (path, lines) in reports.into_iter().flatten() {
        merged.files.entry(path).or_default().record_all(lines);
    }
    merged
}

/// The added lines of a file that a report names, by number on the new side.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct AddedLines {
    pub(crate) covered: Vec<u32>,
    pub(crate) not_covered: Vec<u32>,
}

impl AddedLines {
    pub(crate) fn new(hunks: &[Hunk], file: &FileCoverage) -> Self {
        let added = hunks.iter().flat_map(|hunk| &hunk.lines).filter(|line| line.kind == LineKind::Added).filter_map(|line| line.new);
        let numbers = |says| added.clone().filter(|&number| file.line(number) == Some(says)).collect();
        Self { covered: numbers(LineCoverage::Covered), not_covered: numbers(LineCoverage::NotCovered) }
    }
}

/// What to say of an MR with no added line known as not covered, `covered` being those a test ran.
/// It speaks only of the lines with data: one no report names, or in a file left out, may be one no test ran.
pub(crate) fn none_missed(covered: usize) -> String {
    match covered {
        0 => "no added line has coverage data".to_owned(),
        1 => "the only added line with coverage data is covered".to_owned(),
        _ => format!("all {covered} added lines with coverage data are covered"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write as _;

    pub(crate) const PAY: &str = include_str!("fixtures/pay.xml");
    const CHARGE: &str = "packages/pay/src/charge.ts";

    pub(crate) fn gzip(text: &str) -> Vec<u8> {
        let mut packed = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        packed.write_all(text.as_bytes()).unwrap();
        packed.finish().unwrap()
    }

    fn wanted() -> BTreeSet<String> {
        [CHARGE.to_owned()].into()
    }

    fn read(gzip: &[u8]) -> Result<Report, NoCoverage> {
        read_report(gzip, &"acme/widgets".into(), &wanted())
    }

    fn line(coverage: &Coverage, number: u32) -> Option<LineCoverage> {
        coverage.files.get(CHARGE)?.line(number)
    }

    #[test]
    fn a_line_is_not_covered_only_when_every_report_that_names_it_says_so() {
        let shard = |hits: &str| read(&gzip(&PAY.replace("number=\"12\" hits=\"0\"", hits))).unwrap();
        let missed = || shard("number=\"12\" hits=\"0\"");
        assert_eq!(line(&merge(vec![missed(), missed()]), 12), Some(LineCoverage::NotCovered));
        assert_eq!(line(&merge(vec![missed(), shard("number=\"12\" hits=\"1\""), missed()]), 12), Some(LineCoverage::Covered));
    }

    #[test]
    fn a_report_past_the_size_cap_is_too_big_however_small_it_was_packed() {
        let padded = format!("{PAY}{}", " ".repeat(200_000));
        let packed = gzip(&padded);
        assert!(packed.len() < 5_000, "{} bytes", packed.len());
        let within = |max: usize| read_within(max as u64, &packed, &"acme/widgets".into(), &wanted());
        assert_eq!(within(padded.len() - 1), Err(NoCoverage::TooBig));
        assert!(within(padded.len()).is_ok());
    }

    #[test]
    fn a_job_that_uploads_several_reports_has_them_all_read() {
        let second = PAY.replace("number=\"12\" hits=\"0\"", "number=\"12\" hits=\"3\"");
        let both = [gzip(PAY), gzip(&second)].concat();
        assert_eq!(line(&merge(vec![read(&both).unwrap()]), 12), Some(LineCoverage::Covered));
    }

    #[test]
    fn a_damaged_report_is_unreadable() {
        let packed = gzip(PAY);
        assert_eq!(read(&packed[..packed.len() / 2]), Err(NoCoverage::Unreadable));
        assert_eq!(read(PAY.as_bytes()), Err(NoCoverage::Unreadable), "not gzipped");
    }

    #[test]
    fn only_added_lines_a_report_names_are_counted() {
        let hunks = crate::diff::parse("@@ -10,3 +10,4 @@\n a\n-b\n+b2\n+c\n+d\n");
        let coverage = merge(vec![read(&gzip(PAY)).unwrap()]);
        assert_eq!(AddedLines::new(&hunks, &coverage.files[CHARGE]), AddedLines { covered: vec![11], not_covered: vec![12] });
        let context = crate::diff::parse("@@ -11,2 +11,2 @@\n b2\n c\n");
        assert_eq!(AddedLines::new(&context, &coverage.files[CHARGE]), AddedLines::default());
    }
}

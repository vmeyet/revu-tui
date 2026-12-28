use super::target;
use crate::cli::RefArgs;
use crate::coverage::{self, AddedLines};
use crate::ctx::Ctx;
use crate::diff;
use crate::forge::{Coverage, DiffFile, JobReports, Kind, LeftOut, Mr, NoCoverage, ProjectPath, Sha};
use crate::render::{Style, Theme};
use anyhow::Result;
use serde::Serialize;

/// Prints the added lines the MR's newest pipeline did not run, or why that is not known.
pub async fn run(ctx: &Ctx, args: RefArgs) -> Result<()> {
    let key = target::resolve(ctx, args.mr.as_deref()).await?;
    // The diff first: after a push between the two reads, the head is one whose pipeline has not passed yet,
    // while the other order could put the coverage of the old head on the lines of the new diff.
    let files = ctx.forge.diffs(&key).await?;
    let mr = ctx.forge.mr(&key).await?;
    let answer = ctx.forge.coverage(&key, &mr.refs, &files, &JobReports::default()).await?;
    let coverage = answer.map(|merged| Tested::new(&files, merged.coverage));
    if ctx.json {
        return crate::ctx::emit(&CoverageJson::new(&mr, &coverage));
    }
    print!("{}", text(ctx.forge.kind(), key.number, &coverage, Theme::detect()));
    Ok(())
}

/// The coverage of the lines an MR adds, in the order of its diff.
#[derive(Serialize)]
struct Tested {
    files: Vec<TestedFile>,
    left_out: Vec<LeftOutFile>,
    failed_jobs: Vec<String>,
}

#[derive(Serialize)]
struct TestedFile {
    path: String,
    #[serde(flatten)]
    added: AddedLines,
}

#[derive(Serialize)]
struct LeftOutFile {
    path: String,
    reason: LeftOut,
}

/// The `--json` answer: `coverage` or `no_coverage` is null, never both.
#[derive(Serialize)]
struct CoverageJson<'a> {
    project: &'a ProjectPath,
    number: u64,
    head: &'a Sha,
    coverage: Option<&'a Tested>,
    no_coverage: Option<ReasonJson>,
}

#[derive(Serialize)]
struct ReasonJson {
    code: String,
    message: String,
}

impl<'a> CoverageJson<'a> {
    fn new(mr: &'a Mr, coverage: &'a Result<Tested, NoCoverage>) -> Self {
        let no_coverage = coverage.as_ref().err().map(|reason| ReasonJson { code: reason.code(), message: reason.to_string() });
        Self { project: &mr.project, number: mr.number, head: &mr.refs.head, coverage: coverage.as_ref().ok(), no_coverage }
    }
}

impl Tested {
    fn new(files: &[DiffFile], coverage: Coverage) -> Self {
        let tested = files.iter().filter_map(|file| {
            let lines = coverage.files.get(&file.new_path)?;
            Some(TestedFile { path: file.new_path.clone(), added: AddedLines::new(&diff::parse(&file.diff), lines) })
        });
        let files = tested.collect();
        let left_out = coverage.left_out.into_iter().map(|(path, reason)| LeftOutFile { path, reason }).collect();
        Self { files, left_out, failed_jobs: coverage.failed_jobs }
    }

    fn count(&self, lines: impl Fn(&AddedLines) -> &Vec<u32>) -> usize {
        self.files.iter().map(|file| lines(&file.added).len()).sum()
    }
}

fn text(kind: Kind, number: u64, coverage: &Result<Tested, NoCoverage>, theme: Theme) -> String {
    let name = theme.paint(&kind.reference(number), Style::Accent);
    let tested = match coverage {
        Ok(tested) => tested,
        Err(reason) => return format!("{name} no coverage: {reason}\n"),
    };
    let missed: String = tested
        .files
        .iter()
        .flat_map(|file| file.added.not_covered.iter().map(|line| theme.paint(&format!("{}:{line}", file.path), Style::Bad) + "\n"))
        .collect();
    let left_out: String =
        tested.left_out.iter().map(|file| theme.paint(&format!("{} left out: {}", file.path, file.reason), Style::Dim) + "\n").collect();
    let has_missed = tested.count(|added| &added.not_covered) > 0;
    let effect = if has_missed { "a line only it runs shows as not covered" } else { "it may have data on more lines" };
    let failed: String = tested
        .failed_jobs
        .iter()
        .map(|job| theme.paint(&format!("job `{job}` failed with no report: {effect}"), Style::Dim) + "\n")
        .collect();
    format!("{name} {}\n{missed}{left_out}{failed}", summary(tested))
}

fn summary(tested: &Tested) -> String {
    let missed = tested.count(|added| &added.not_covered);
    let covered = tested.count(|added| &added.covered);
    match missed {
        0 => coverage::none_missed(covered),
        _ => format!("{missed} of the {} added lines a report names are not covered", missed + covered),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::{FileCoverage, LineCoverage, PipelineStatus};
    use serde_json::json;

    const CHARGE: &str = "src/pay/charge.rs";

    /// An MR that adds lines 11 to 14 of `charge.rs`, and what a report says of some of its lines.
    fn tested(lines: &[(u32, LineCoverage)]) -> Tested {
        let diff = "@@ -10 +10,5 @@\n fn pay() {\n+a\n+b\n+c\n+d\n".into();
        let files = [DiffFile { diff, new_path: CHARGE.into(), ..DiffFile::default() }];
        let mut coverage = FileCoverage::default();
        for &(number, says) in lines {
            coverage.record(number, says);
        }
        let named = [(CHARGE.to_owned(), coverage), ("a/charge.py".to_owned(), FileCoverage::default())];
        let coverage = Coverage { files: named.into(), failed_jobs: vec!["e2e".to_owned()], ..Coverage::default() };
        Tested::new(&files, coverage.leaving_out(["a/charge.py".to_owned()], LeftOut::ChangedOnTarget))
    }

    fn printed(coverage: &Result<Tested, NoCoverage>) -> String {
        text(Kind::GitLab, 42, coverage, Theme::plain())
    }

    #[test]
    fn each_added_line_no_test_ran_is_a_path_and_a_line() {
        let lines =
            [(10, LineCoverage::NotCovered), (11, LineCoverage::Covered), (12, LineCoverage::NotCovered), (13, LineCoverage::NotCovered)];
        assert_eq!(
            printed(&Ok(tested(&lines))),
            "!42 2 of the 3 added lines a report names are not covered\nsrc/pay/charge.rs:12\nsrc/pay/charge.rs:13\n\
             a/charge.py left out: the target branch changed the file too, so the lines tested may not be these\n\
             job `e2e` failed with no report: a line only it runs shows as not covered\n"
        );
    }

    #[test]
    fn no_line_named_never_reads_as_all_covered() {
        let out = printed(&Ok(tested(&[(10, LineCoverage::Covered)])));
        assert!(out.starts_with("!42 no added line has coverage data\n"), "{out}");
    }

    #[test]
    fn a_covered_mr_says_so_of_the_lines_with_data_alone() {
        let out = printed(&Ok(tested(&[(11, LineCoverage::Covered), (12, LineCoverage::Covered)])));
        assert!(out.ends_with("job `e2e` failed with no report: it may have data on more lines\n"), "{out}");
        assert!(out.starts_with("!42 all 2 added lines with coverage data are covered\n"), "{out}");
        let out = printed(&Ok(tested(&[(11, LineCoverage::Covered)])));
        assert!(out.starts_with("!42 the only added line with coverage data is covered\n"), "{out}");
    }

    #[test]
    fn json_gives_the_lines_of_each_file_or_the_reason_there_are_none() {
        let mr = crate::review::tests::mr();
        let json = |coverage| serde_json::to_value(CoverageJson::new(&mr, &coverage)).unwrap();
        let read = json(Ok(tested(&[(11, LineCoverage::Covered), (12, LineCoverage::NotCovered)])));
        assert_eq!(
            read,
            json!({"project": "acme/widgets", "number": 42, "head": "bbbb", "no_coverage": null, "coverage": {
                "files": [{"path": CHARGE, "covered": [11], "not_covered": [12]}],
                "left_out": [{"path": "a/charge.py", "reason": "changed_on_target"}],
                "failed_jobs": ["e2e"],
            }})
        );
        let missing = json(Err(NoCoverage::NoReport));
        assert_eq!(
            (&missing["coverage"], &missing["no_coverage"]),
            (&json!(null), &json!({"code": "no_report", "message": "its newest pipeline has no coverage report"}))
        );
    }

    #[test]
    fn the_code_of_a_pipeline_that_did_not_pass_tells_a_wait_from_a_failure() {
        let codes = [PipelineStatus::Running, PipelineStatus::Failed].map(|status| NoCoverage::PipelineIs(status).code());
        assert_eq!(codes, ["pipeline_running", "pipeline_failed"]);
    }

    #[test]
    fn no_coverage_gives_the_reason() {
        assert_eq!(printed(&Err(NoCoverage::NoReport)), "!42 no coverage: its newest pipeline has no coverage report\n");
        let github = Err(NoCoverage::Unsupported(Kind::GitHub));
        assert_eq!(text(Kind::GitHub, 42, &github, Theme::plain()), "#42 no coverage: revu does not read coverage from GitHub yet\n");
    }
}

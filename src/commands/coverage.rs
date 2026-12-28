use super::target;
use crate::cli::RefArgs;
use crate::coverage::AddedLines;
use crate::ctx::Ctx;
use crate::diff;
use crate::forge::{Coverage, DiffFile, Kind, NoCoverage};
use crate::render::{Style, Theme};
use anyhow::{Result, ensure};

/// Prints the added lines the MR's newest pipeline did not run, or why that is not known.
pub async fn run(ctx: &Ctx, args: RefArgs) -> Result<()> {
    ensure!(!ctx.json, "`revu coverage` prints no JSON yet");
    let key = target::resolve(ctx, args.mr.as_deref()).await?;
    // The diff first: after a push between the two reads, the head is one whose pipeline has not passed yet,
    // while the other order could put the coverage of the old head on the lines of the new diff.
    let files = ctx.forge.diffs(&key).await?;
    let mr = ctx.forge.mr(&key).await?;
    let coverage = ctx.forge.coverage(&key, &mr.refs, &files).await?.map(|coverage| Tested::new(&files, &coverage));
    print!("{}", text(ctx.forge.kind(), key.number, &coverage, Theme::detect()));
    Ok(())
}

/// The coverage of the lines an MR adds, in the order of its diff.
struct Tested(Vec<TestedFile>);

struct TestedFile {
    path: String,
    added: AddedLines,
}

impl Tested {
    fn new(files: &[DiffFile], coverage: &Coverage) -> Self {
        let tested = files.iter().filter_map(|file| {
            let lines = coverage.files.get(&file.new_path)?;
            Some(TestedFile { path: file.new_path.clone(), added: AddedLines::new(&diff::parse(&file.diff), lines) })
        });
        Self(tested.collect())
    }

    fn count(&self, lines: impl Fn(&AddedLines) -> &Vec<u32>) -> usize {
        self.0.iter().map(|file| lines(&file.added).len()).sum()
    }
}

fn text(kind: Kind, number: u64, coverage: &Result<Tested, NoCoverage>, theme: Theme) -> String {
    let name = theme.paint(&kind.reference(number), Style::Accent);
    let tested = match coverage {
        Ok(tested) => tested,
        Err(reason) => return format!("{name} no coverage: {reason}\n"),
    };
    let missed: String = tested
        .0
        .iter()
        .flat_map(|file| file.added.not_covered.iter().map(|line| theme.paint(&format!("{}:{line}", file.path), Style::Bad) + "\n"))
        .collect();
    format!("{name} {}\n{missed}", summary(tested))
}

fn summary(tested: &Tested) -> String {
    let missed = tested.count(|added| &added.not_covered);
    match missed + tested.count(|added| &added.covered) {
        0 => "no report names a line it adds".to_owned(),
        named => format!("{missed} of the {named} added lines a report names are not covered"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::{FileCoverage, LineCoverage};

    const CHARGE: &str = "src/pay/charge.rs";

    /// An MR that adds lines 11 to 14 of `charge.rs`, and what a report says of some of its lines.
    fn tested(lines: &[(u32, LineCoverage)]) -> Tested {
        let diff = "@@ -10 +10,5 @@\n fn pay() {\n+a\n+b\n+c\n+d\n".into();
        let files = [DiffFile { diff, new_path: CHARGE.into(), ..DiffFile::default() }];
        let mut coverage = FileCoverage::default();
        for &(number, says) in lines {
            coverage.record(number, says);
        }
        Tested::new(&files, &Coverage { files: [(CHARGE.to_owned(), coverage)].into() })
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
            "!42 2 of the 3 added lines a report names are not covered\nsrc/pay/charge.rs:12\nsrc/pay/charge.rs:13\n"
        );
    }

    #[test]
    fn no_line_named_never_reads_as_all_covered() {
        assert_eq!(printed(&Ok(tested(&[(10, LineCoverage::Covered)]))), "!42 no report names a line it adds\n");
    }

    #[test]
    fn no_coverage_gives_the_reason() {
        assert_eq!(printed(&Err(NoCoverage::NoReport)), "!42 no coverage: its newest pipeline has no coverage report\n");
        let github = Err(NoCoverage::Unsupported(Kind::GitHub));
        assert_eq!(text(Kind::GitHub, 42, &github, Theme::plain()), "#42 no coverage: revu does not read coverage from GitHub yet\n");
    }
}

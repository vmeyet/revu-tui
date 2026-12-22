use super::show::FileStat;
use super::target;
use crate::cli::RefArgs;
use crate::ctx::Ctx;
use crate::diff::{self, Hunk, Line, LineKind};
use crate::forge::{DiffFile, FileKind, Mr};
use crate::render::{Style, Theme};
use anyhow::{Context, Result};
use serde::Serialize;
use std::io::{IsTerminal, Write};
use std::process::{Command, Stdio};

/// Prints the coloured diff, through the pager on a terminal, or its files, hunks and lines under `--json`.
pub async fn run(ctx: &Ctx, args: RefArgs) -> Result<()> {
    let key = target::resolve(&ctx.forge, args.mr.as_deref()).await?;
    let (mr, diffs, _) = super::show::fetch(ctx, &key).await?;
    if ctx.json {
        return crate::ctx::emit(&DiffJson::new(&mr, &diffs));
    }
    let out = text(&diffs, Theme::detect());
    if std::io::stdout().is_terminal() { page(&out) } else { print_all(&out) }
}

/// The `--json` answer: the shas, paths and line numbers a comment on a line needs, named as in `revu show --json`.
#[derive(Serialize)]
struct DiffJson<'a> {
    mr: &'a Mr,
    files: Vec<FileJson>,
}

#[derive(Serialize)]
struct FileJson {
    #[serde(flatten)]
    stat: FileStat,
    change: FileKind,
    too_large: bool,
    hunks: Vec<HunkJson>,
}

#[derive(Serialize)]
struct HunkJson {
    header: String,
    lines: Vec<LineJson>,
}

#[derive(Serialize)]
struct LineJson {
    kind: LineKind,
    old: Option<u32>,
    new: Option<u32>,
    text: String,
}

impl<'a> DiffJson<'a> {
    fn new(mr: &'a Mr, diffs: &[DiffFile]) -> Self {
        Self { mr, files: diffs.iter().map(FileJson::from).collect() }
    }
}

impl From<&DiffFile> for FileJson {
    fn from(file: &DiffFile) -> Self {
        let hunks = diff::parse(&file.diff);
        Self {
            stat: FileStat::from_hunks(file, &hunks),
            change: file.change,
            too_large: file.too_large,
            hunks: hunks.into_iter().map(HunkJson::from).collect(),
        }
    }
}

impl From<Hunk> for HunkJson {
    fn from(hunk: Hunk) -> Self {
        Self { header: hunk.header, lines: hunk.lines.into_iter().map(LineJson::from).collect() }
    }
}

impl From<Line> for LineJson {
    fn from(line: Line) -> Self {
        Self { kind: line.kind, old: line.old, new: line.new, text: line.text }
    }
}

pub(crate) fn text(diffs: &[DiffFile], theme: Theme) -> String {
    diffs.iter().map(|file| file_text(file, theme)).collect()
}

fn file_text(file: &DiffFile, theme: Theme) -> String {
    let head = format!("diff --git a/{} b/{}\n--- a/{}\n+++ b/{}\n", file.old_path, file.new_path, file.old_path, file.new_path);
    let body: String = file
        .diff
        .lines()
        .map(|line| {
            let style = match line.as_bytes().first() {
                Some(b'@') => Style::Accent,
                Some(b'+') => Style::Ok,
                Some(b'-') => Style::Bad,
                _ => Style::Plain,
            };
            theme.paint(line, style) + "\n"
        })
        .collect();
    theme.paint(&head, Style::Bold) + &body
}

fn page(out: &str) -> Result<()> {
    let pager = std::env::var("PAGER").ok().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| "less -R".to_owned());
    let mut parts = pager.split_whitespace();
    let program = parts.next().context("empty PAGER")?;
    let mut child = Command::new(program).args(parts).stdin(Stdio::piped()).spawn().with_context(|| format!("running {pager}"))?;
    let fed = child.stdin.take().map_or(Ok(()), |mut stdin| stdin.write_all(out.as_bytes()));
    child.wait()?;
    match fed {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e).context("writing to the pager"),
        _ => Ok(()),
    }
}

fn print_all(out: &str) -> Result<()> {
    std::io::stdout().write_all(out.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn file_json(file: &DiffFile) -> Value {
        serde_json::to_value(FileJson::from(file)).unwrap()
    }

    #[test]
    fn json_names_the_mr_and_the_shas_a_comment_is_made_against() {
        let mr = crate::review::tests::mr();
        let printed = serde_json::to_value(DiffJson::new(&mr, &[])).unwrap();
        assert_eq!((&printed["mr"]["project"], &printed["mr"]["number"]), (&json!("acme/widgets"), &json!(42)));
        assert_eq!(printed["mr"]["refs"], json!({"base": "aaaa", "start": "aaaa", "head": "bbbb"}));
        assert_eq!(printed["files"], json!([]));
    }

    #[test]
    fn json_gives_each_line_its_kind_its_numbers_and_its_text_without_the_sign() {
        let file = DiffFile { diff: "@@ -3,2 +3,3 @@ fn pay()\n a\n-b\n+c\n+d\n".into(), ..DiffFile::default() };
        assert_eq!(
            file_json(&file)["hunks"],
            json!([{"header": "@@ -3,2 +3,3 @@ fn pay()", "lines": [
                {"kind": "Context", "old": 3, "new": 3, "text": "a"},
                {"kind": "Removed", "old": 4, "new": null, "text": "b"},
                {"kind": "Added", "old": null, "new": 4, "text": "c"},
                {"kind": "Added", "old": null, "new": 5, "text": "d"},
            ]}])
        );
    }

    #[test]
    fn json_says_how_a_file_changed_with_both_its_paths() {
        let file = DiffFile {
            diff: "@@ -1 +1,2 @@\n-a\n+b\n+c\n".into(),
            old_path: "src/pay.rs".into(),
            new_path: "src/charge.rs".into(),
            change: FileKind::Renamed,
            too_large: false,
        };
        let mut printed = file_json(&file);
        printed.as_object_mut().unwrap().remove("hunks");
        assert_eq!(
            printed,
            json!({"old_path": "src/pay.rs", "new_path": "src/charge.rs", "additions": 2, "deletions": 1,
                "change": "Renamed", "too_large": false})
        );
    }

    #[test]
    fn json_lists_a_file_the_forge_withheld_with_no_hunks() {
        let printed = file_json(&DiffFile { new_path: "data.json".into(), too_large: true, ..DiffFile::default() });
        assert_eq!((&printed["too_large"], &printed["hunks"]), (&json!(true), &json!([])));
    }

    #[test]
    fn json_keeps_the_marker_of_a_hidden_character() {
        let diff = crate::sanitize::code("@@ -0,0 +1 @@\n+let a = \u{202e}1;\n").into_owned();
        let printed = file_json(&DiffFile { diff, ..DiffFile::default() });
        assert_eq!(printed["hunks"][0]["lines"][0]["text"], "let a = ⟨U+202E⟩1;");
    }

    #[test]
    fn each_file_gets_a_git_header_and_coloured_signs() {
        let files = vec![DiffFile {
            diff: "@@ -1 +1 @@\n-a\n+b\n".into(),
            old_path: "x.rs".into(),
            new_path: "x.rs".into(),
            ..DiffFile::default()
        }];
        assert_eq!(text(&files, Theme::plain()), "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-a\n+b\n");
        let coloured = text(&files, Theme { color: true });
        assert!(coloured.contains("\x1b[32m+b\x1b[39m") && coloured.contains("\x1b[31m-a\x1b[39m"), "{coloured:?}");
    }
}

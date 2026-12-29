# Coverage

revu shows which lines of an MR no test ran, beside the diff and on the command line.
It reads the reports GitLab keeps for its own coverage view, so revu needs no setting: the project's CI declares them.

```yaml
test:
  artifacts:
    reports:
      coverage_report:
        coverage_format: cobertura
        path: coverage/cobertura-coverage.xml
```

## In the diff

The bars come a moment after the diff, between the line number and the sign.

```
▾ src/pay/charge.rs                              +4 −2 · 2 not covered
     12▕ pub async fn charge(card: &Card, amount: Money) {
     13 -    let client = Client::new();
     13▕+    let client = Client::with_key(key(card));
     14▐+    let attempt = Attempt::first();
     15▕     client.charge(amount).await?;
     16  }
```

| Bar | Means |
|---|---|
| `▐` red | No test ran the line |
| `▕` green | A test ran the line |
| None | No report names the line, or it is a removed one |

- The file's row counts the added lines no test ran, and the header counts them for the MR: `2 of 18 added lines not covered`.
  With none known as not covered, the header says nothing, and the cover page keeps the whole sentence.
  It also warns when the numbers are not safe: `` `e2e` failed `` for a job that sent no report, or `a coverage report cannot be read`.
- Lines the MR did not change have bars too, but are never counted.
- `]u` and `[u` go to the next and previous added line no test ran, across files; a folded file or hunk on the way opens.
- The file tree, `t`, has the count of each file, as `▌2`.
  The cover page, `i`, has the count of the MR, or says why there is none.
- `zu` hides the bars until you quit, and brings them back.
  With no bars to hide, it says why there are none.
- When revu leaves a file out, `zu` names it and says why: press it twice while other files have bars.
- `:set coverage=off` turns them off for good, as [`[review] coverage = false`](../reference/config.md#review) does: revu then asks GitLab nothing.
- A push takes the bars away at once; they come back when the pipeline of the new head passed.
- The diff of one commit has no bars.
- With `[tui] ascii = true` the bars are `|` and `.`.

## On the command line

`revu coverage` lists the lines an MR adds that no test ran.

```sh
revu coverage '!42'   # nothing after it: the MR of the current branch
```

```
!42 2 of the 18 added lines a report names are not covered
src/pay/charge.rs:12
src/pay/charge.rs:13
```

With no line to list, it says `all 18 added lines with coverage data are covered`, or `no added line has coverage data`.

## What counts

- A line is covered when one report of the pipeline ran it.
- It is not covered when every report that names it says it never ran.
- A line no report names is neither, and is not counted.
  It may be a comment, a type, the rest of a long statement, or in a file with no test setup.
- Only added lines are listed and counted.

## When there is no answer

revu shows no coverage rather than a wrong one, and says why.

| It says | Means |
|---|---|
| `no pipeline ran for it` | The MR has no pipeline |
| `its newest pipeline is …` | It did not pass, so some reports may be missing |
| `its newest pipeline ran on another commit than its head` | A push came after it, or it tested something else |
| `its newest pipeline has no coverage report` | No job declares one |
| `… no coverage report, and files of its jobs expired on …` | Its jobs kept their files until that day, a report among them if there was one |
| `a job split in parts has a coverage report for some of them only` | One of `test 1/4`, `test 2/4`… failed while allowed to, or its report expired first |
| `its newest pipeline started child pipelines …` | Their reports may cover what these do not |
| `its target branch moved too far …` | The files the target changed are too many to list: rebase the branch |
| `its coverage reports are too big` | Over 64 reports, or one over 10 MB packed or 64 MB unpacked |
| `a coverage report cannot be read` | It is damaged, or is not Cobertura |
| `a coverage report does not say where its files are in the project` | Its `<source>` is not one folder under `/builds/<project>`: it is relative, there are several, or the tests ran in a container with another folder |

GitLab often tests your branch merged in its target.
A file the target changed too is then `left out`, as its lines may have moved; the other files stay.
A file too large for GitLab to send its diff is left out as well.

## For scripts

`revu coverage --json '!42'` gives `coverage`, with the `covered` and `not_covered` added lines of each file, or `no_coverage`, with a `code` and a `message`.
Both ways end with success: no coverage is an answer.

## Limits

- GitLab only, and Cobertura only.
- A job that failed while allowed to and sent no report is named beside the count and under the list.
  In `--json` it is in `failed_jobs`.
  A line only that job runs shows as not covered, or has no data.
- Bars read once are kept with the MR: they stay those of that pipeline until the diff changes, even if you run it again.
  While a failed job sent no report, a refresh does look at the pipeline again.
  It then downloads only the reports the bars do not come from yet.
- A job whose report expired before the others is not noticed.

## See also

- [Commands](../reference/commands.md#revu-coverage).

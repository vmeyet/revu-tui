<!-- Written from the code by `src/docs.rs`. Edit the code, then run `UPDATE_DOCS=1 cargo test docs`. -->
# Marks

The marks a queue row carries at its right edge, in the order a row draws them.
Then those of All tracks and of a diff.
Press `?` on any of them to see the ones it shows now.

## Agent session

With `[agent] enabled = true` and Claude Code, once a session or a quick review has a state; on a track, after the name of a step.

| Mark | Means |
|---|---|
| `?` | the agent waits on you |
| `✎` | the agent's quick review runs |
| `»` | the agent is working |
| `○` | the agent is done |
| `◌` | the agent stopped |

## Jev

When Jev is on and has read the queue.

| Mark | Means |
|---|---|
| `◆` | Jev: the last comment needs your answer |
| `!` | Jev: urgent, someone waits on it |
| `~` | Jev: big change, set time aside |

## Mention

While someone's mention waits on you.

| Mark | Means |
|---|---|
| `@` | someone mentioned you |

## Approval and merge

On every MR row.

| Mark | Means |
|---|---|
| `M` | your MR can merge now: press M |
| `✓` | your MR is approved, or you approved theirs |

## Badge

On every MR row, the most pressing one alone.

| Mark | Means |
|---|---|
| `✗` | pipeline failed or conflicts |
| `⠋` | pipeline running |
| `●` | new activity since you opened it |
| `D` | draft |

## Worktree

On `revu local`, on a worktree's row.

| Mark | Means |
|---|---|
| `●` | uncommitted work |

## Track step

On All tracks and on a track's page, `-`: a block per step, in the colour its dot has in the graph.

| Mark | Means |
|---|---|
| `█` | the step is merged |
| `▒` | you move the step next |
| `▒` | someone else, a pipeline or an agent moves the step next |
| `░` | nobody started the step, and all it needs is merged |
| `░` | another step merges first |
| `░` | something no step holds blocks the step |

## Overview

On All tracks and on a track's page, once you opened the track, with `[agent] enabled = true` and Claude Code.

| Mark | Means |
|---|---|
| `✦` | an AI wrote this line on the track or the step |

## Coverage

On a line of the diff that a coverage report names, `|` and `.` with `[tui] ascii = true`.

| Mark | Means |
|---|---|
| `▌` | no test ran the line |
| `▏` | a test ran the line |

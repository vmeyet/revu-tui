# AI

revu uses two AIs, each with its own switch: Jev, below, and Claude, for [the lines on tracks](#the-lines-on-tracks).

Jev is an optional helper that marks what matters in the queue.

It is off until you switch it on.
Switching it on sends MR content, and text of your plan files, to its provider: [what is sent](#what-is-sent).

## Switch it on

1. Store the key in the keychain.
2. Switch the provider on in the config.

```sh
revu ai login typesafe     # Jev
revu ai status             # whether it is on, and where its key comes from
```

```toml
[ai.typesafe]
enabled = true
```

`TYPESAFE_API_KEY` overrides the keychain.

## What Jev does

| Where | Shows |
|---|---|
| Queue | `!` on urgent MRs, and a mark on MRs whose last comment waits on you |
| Queue order | The most urgent MRs come first in each section |
| File tree | Risky files are tinted |
| [Tracks](tracks.md#mrs-that-may-do-a-step) | The MRs that may do a step nobody started, by their words |

`:ai off` stops Jev and the lines on tracks until you type `:ai on`.

## What is sent

revu sends Jev nothing while it is off, and never your token.
It adds no link and no number of an MR, but a link written in one of these texts goes with it.
For each question, it sends this and no more:

| For | Sent |
|---|---|
| A row of the queue | Title, first 2,000 characters of the description, labels, draft, age, pipeline, conflicts, open threads and size |
| The MR you open | Its author, your username, and the last three comments with who wrote them, up to 600 characters each |
| Each text file of the MR you open | Its path and the first 1,500 characters of its changes |
| An MR that may do a step | Title, first 2,000 characters of the description, and branch of the MR; for up to three steps of your plans, the title and the first 400 characters |

The last one is the only one that gives Jev text of your plans.
It comes after the marks of the queue, two MRs at a time, and ten at most each time the queue is fresh.
`:ai off` stops the next ones.
revu asks again only when that text changes.
`[tracks] guesses = false` in the [config](../reference/config.md) stops it alone.
`revu tracks` never asks Jev: it shows what the app asked before.

## The lines on tracks

Claude writes [a line on a track you open](tracks.md#the-lines-an-ai-writes), through Claude Code and your account there.
It needs `[agent] enabled`, and `[tracks] ai = "off"` in the [config](../reference/config.md) stops it alone.

| For | Sent |
|---|---|
| The track you open | Name and goal of the plan; the name, state and text of its steps; the number, title, state and description of their MRs |

The steps take 60,000 characters at most: 100 steps, and 1,500 characters for one.
An MR that only [may do a step](tracks.md#mrs-that-may-do-a-step) is not in it, unless its description names the plan: it is then beside the steps.

## See also

- [Open an agent session on an MR](agent.md), to ask Claude Code about the MR on its branch.
- [Config reference: `[ai]`](../reference/config.md).
- [Troubleshooting](../troubleshooting.md).

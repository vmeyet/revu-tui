# AI

Jev is an optional helper that marks what matters in the queue.

It is off until you switch it on.
Switching it on sends MR content to its provider: [what is sent](#what-is-sent).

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

`:ai off` stops Jev until you type `:ai on`.

## What is sent

revu sends nothing while Jev is off, and never your token.
It adds no link and no number of an MR, but a link written in one of these texts goes with it.
For each question, it sends this and no more:

| For | Sent |
|---|---|
| A row of the queue | Title, first 2,000 characters of the description, labels, draft, age, pipeline, conflicts, open threads and size |
| The MR you open | Its author, your username, and the last three comments with who wrote them, up to 600 characters each |
| Each text file of the MR you open | Its path and the first 1,500 characters of its changes |

## See also

- [Open an agent session on an MR](agent.md), to ask Claude Code about the MR on its branch.
- [Config reference: `[ai]`](../reference/config.md).
- [Troubleshooting](../troubleshooting.md).

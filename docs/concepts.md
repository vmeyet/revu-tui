# Concepts

revu shows the MRs you care about, lets you read them, and turns your comments into one review.

## Words

### MR

A merge request on GitLab, or a pull request on GitHub.
revu calls both an MR.
It is open, `merged` or `closed`: a finished one still opens [from the search](guides/search-and-views.md#find-a-merged-or-closed-mr) or with [`:go`](guides/search-and-views.md#open-any-mr), to read and to comment.
`acme/widgets!42` is MR 42 of the GitLab project `acme/widgets`, and `acme/widgets#42` is PR 42 on GitHub.

### Forge

The site that hosts the code: GitLab or GitHub.
revu picks it from the host name: `github.com` is GitHub, any other host is GitLab.
`[hosts."<host>"] forge` says it for a host whose name does not tell.

### Queue

The list of MRs in the left pane.
Inside a checkout, it shows that project only.
`*` switches to every project you can see; each section then groups its MRs under one header per project.
It hides MRs with no activity for a week, except pinned ones, TO REVIEW and READY: `s` shows them.

### Section

A group of MRs in the queue.

| Section | Holds |
|---|---|
| PINNED | MRs you pinned with `b`, on top until they are merged or closed |
| TO REVIEW | MRs where you are a reviewer and have not approved yet |
| MINE | MRs you wrote |
| READY | MRs a [ready source](guides/ready-source.md) names, when they need you; [sharing](guides/share.md) to that source puts an MR here |
| MENTIONS | MRs where someone [mentioned you](guides/mentions.md) that no other section shows |
| WATCHING | MRs assigned to you, or with a label from `[queue] watch_labels` |
| OPEN | Every other open MR of the project |
| DRAFTS | Other people's draft MRs, folded |
| OTHER | MRs the "needs me" rules moved out, folded |
| DONE | MRs you already approved or reviewed, folded |

MRs by one author that build on each other fold into one stack row.

### Track

A body of work cut in steps: a plan file with `## Steps`, or a stack of MRs by one author.
Press `-` to [go up](guides/tracks.md) from an MR to its track, then to all of them.
Each step says who moves next, and stays when its MR merges; `revu tracks` prints them.

### Draft

A comment only you can see.
Every comment you write in revu starts as a draft.
Drafts survive a restart.

### Level

How much a comment asks of the author: `must fix`, `should fix` or `nit`.
It is the word a comment starts with, so it works the same on GitLab, on GitHub and in the browser.
See [Say how serious a comment is](guides/review-and-publish.md#say-how-serious-a-comment-is).

### Review

All your drafts on one MR, made public at once with `P`.
You can approve in the same step.

| | GitLab | GitHub |
|---|---|---|
| A draft is | a draft note | a comment in your pending review |
| `P` sends | every draft note | the pending review |
| Approve with it | yes | yes |

### Outside the diff, outdated

A file row counts apart the threads whose line the diff does not show.

| Word | Means |
|---|---|
| `outside the diff` | The comment is on a line the diff does not show, and the code there is unchanged |
| `outdated` | The code changed since the comment |
| `off the diff` | The total of both, where the row is too narrow to count them apart |

### Change label

The word at the end of a file row or a hunk row, saying how much the change matters; an ordinary edit shows none.

| Label | Means |
|---|---|
| `whitespace` | Only whitespace differs |
| `formatting` | The same code, laid out on other lines |
| no label | An ordinary edit: small changes, new code, removed code, or a layout change that a string could give meaning to |
| `rewritten` | Removed and added code with little in common |

A hunk reads as its worst block of changed lines, and a file as its worst hunk.
`whitespace` and `formatting` only show for languages where whitespace between tokens has no meaning, and not when a line shows a string changing.
They describe the text, not its effect: a hunk cannot see a multi-line string it starts in, so no label promises safety.
A label only informs: it hides, sorts and skips nothing, and a narrow pane drops it first.

## How the queue is built

```mermaid
flowchart LR
    F["Forge: your MRs, review requests, the project's MRs"] --> S["Sections"]
    R["Ready source"] --> S
    S --> N["Needs me rules"]
    N --> Q["Query from / or a saved view"]
    Q --> P["Queue pane"]
```

revu asks the forge at start, then again every minute.
It paints from its cache first, so the screen is never empty.
On GitLab, the size of each MR fills in after its row shows, and is counted again only after a push.
It also loads the first 5 MRs that need you ahead, so opening them needs no network.
`[queue] prefetch` changes that number, and 0 turns it off.

## What "needs me" means

Plain rules keep TO REVIEW, WATCHING and OPEN to what needs you.
An MR that fails a rule moves to OTHER, which is folded.

| Rule | An MR moves when |
|---|---|
| Stale | No activity for 14 days |
| Approved enough | It has an approval and needs no more |
| Not ready | It is a draft, its pipeline fails, or its title says `WIP` |
| Reviewed | Others left 3 comments and you left none: it stays, sorted last |

An MR that asks you by name escapes the stale and approved rules.
Your own MRs are never moved.
The status line says why the selected MR sits where it does, for example `stale 21d`.
`[queue.rules]` changes the numbers, and `enabled = false` turns the rules off.

## How a review goes

```mermaid
flowchart LR
    O["Open an MR"] --> R["Read the diff"]
    R --> C["Comment: a draft"]
    C --> R
    R --> P["P: publish every draft"]
    P --> A["Optionally approve"]
```

## Where revu keeps things

| What | Where |
|---|---|
| Tokens and AI keys | The system's keychain, service `revu`: the login keychain on macOS, the Secret Service (GNOME Keyring, KWallet) on Linux |
| Config | `~/.config/revu/config.toml` |
| Cache | `~/Library/Caches/revu/` on macOS, `~/.cache/revu/` (or `$XDG_CACHE_HOME/revu/`) on Linux |
| Log | `revu.log` in the cache folder |

The cache keeps each MR's diff, threads and coverage, the size of each MR in the queue, and the MRs of each track.
Once a day revu drops what it keeps for merged or closed MRs, and for MRs you have not opened in 30 days.
The tracks go too: a finished stack 30 days after its last MR or edit, any other track after 180.
The lines an AI wrote on a track go 30 days after it wrote them.
`revu local` keeps what you read of each worktree, its viewed files, folds and cursor, and the agent session of each branch.
It also keeps your drafts on each worktree.
`revu logout` wipes it too.
Close revu before you log out: one left open can write what it holds again.
A cache file revu cannot read moves aside to `<file>.unreadable`; revu drops it after 30 days.

## See also

- [Start here](start.md), to try it.
- [Config reference](reference/config.md), for every setting.

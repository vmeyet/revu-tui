# Open an agent session on an MR

`a` opens the coding-agent session that belongs to the MR under the cursor, or on `revu local` to the branch.
On an MR that merged or closed, it opens the session the MR has, and starts none.
The agent is Claude Code, the real one: your login, your skills, your permissions.
On someone else's MR you ask it about the diff; on your own you ask it for a change.

It is off until you switch it on.

## Switch it on

```toml
[agent]
enabled = true
```

You need the `claude` command, logged in, and a checkout of the project that Claude Code trusts: run `claude` in it once.

## Use it

1. Put the cursor on an MR in the queue, or open one; on `revu local`, on a worktree.
2. Press `a`, or type `:session`.
3. Talk to the session.

It works in the queue, in the diff, in zen and on a phone.

## Which session opens

revu looks in this order, and the toast says which case it took.

| Case | When | The toast says |
|---|---|---|
| Remembered | revu opened a session for this MR before, and Claude Code still knows it | `the session revu remembered for !42` |
| The one that opened the MR | A background session created this MR | `the session that opened !42` |
| Your pick | Claude Code has sessions started in this checkout | `the session picked for !42` |
| New | None of the above | `a new session for !42` |

The pick is a list: a new session first, then the running sessions, then the others, newest first.
Type to narrow it, `enter` opens the row, `esc` leaves.

A running session opens as it is.
A stopped one starts again first, with what it knew.

## What the session is doing

With Claude Code, the queue and `revu local`'s worktrees show what the session of each row is doing, at the right of the row.

| Mark | The session |
|---|---|
| `?` | Waits on you: a question, or a permission to give; the mark pulses |
| `»` | Works |
| `○` | Finished its turn: what it did waits to be read |
| `✎` | No session: the quick review of `K` runs |
| `◌` | Stopped: `a` starts it again |

Only a row whose session revu remembers wears a mark: open it once with `a`, or pick it with `:session pick`.
revu asks Claude Code once for every row when the queue loads, then every 15 seconds; no request goes to the forge.
[The tracks](tracks.md#the-agents-on-the-steps) show the sessions on the steps they work on, and what they ask, from the same answer.

## A quick review before yours

`K`, or `:review`, asks Claude Code to review the MR under the cursor in the background, in the queue or in the MR.
It refuses an MR that merged or closed.
When it ends, its findings are your drafts, each on its line: edit or delete them, then `P` publishes what is left.
Nothing reaches the forge before you publish.

1. Put the cursor on an MR, or open one, and press `K`.
2. The row shows `✎` while it runs; the toast says `5 drafts on !42` when it ends.
3. Read the MR: the drafts are there.

Each finding starts with its [level](review-and-publish.md#say-how-serious-a-comment-is): `must fix`, `should fix` or `nit`.
Its first line is the problem; then come why it matters, the fix, and a short example when one helps:

````text
**Must fix:** a declined card leaves an unpaid order

**Why:** `checkout` saves the order, then charges. When the card fails, the order stays.

**Fix:** charge first, or undo the order on error.

**Example:**
```
card declined -> charge() fails -> order 42 stays "pending", never paid
```
````

A part with nothing to say is left out: a nit is often a title and a fix.
revu writes this layout itself, so your own `prompt` keeps it.

The first draft sits on the MR: a summary, then each finding whose line is not in the diff.
There a finding starts with its place, like `src/checkout.rs:12`, and has no example.
At most 20 findings are kept, the most serious ones, and a very long part is cut.
The draft on the MR says how many more were left out.

An MR that already holds drafts is refused: publish or delete them first, so a second run never doubles them.
`P` waits until the review ends, so no draft is published before you read it.

It runs `claude -p` in a new worktree at origin's copy of the MR's branch, removed once it answered.
Your checkout's untracked files, like `.env`, are not in it.
Its tools only read inside that folder: `Read`, `Grep`, `Glob`; no shell, no edit, no web and no MCP server.
It runs in safe mode: no hook, CLAUDE.md, plugin or skill sees the MR, yours included.
The settings of the MR's branch are not read.
The MR's title, description and diff, its issues and its spec files reach it as data it is told not to obey.
It runs on Claude Code only, not on an agent of `[agent] start`.

```toml
[agent.review]
model = "sonnet"
prompt = "Look for missing tests and unhandled errors only."
```

### Against the spec

`K` also checks the MR against what it was supposed to do, when something says it:

| Read | Which |
|---|---|
| Issues the MR closes | Those the forge lists, such as `Closes #7` in the description; the first 3 |
| Plan and spec files | Markdown files of the repository the description names or links to; the first 3 |

A file counts when its path holds the word `spec`, `specs`, `plan` or `plans`, like `docs/specs/refunds.md`.
It is read as the MR's branch has it, and each text is cut at 20 000 characters.
When the agent did not get a text or the diff whole, the draft on the MR says `Read in part`.

What is missing, extra or different becomes a draft on its line.
Such a draft has no level, so `P` lists it after the levelled ones.
The rest is listed in the draft on the MR:

```text
**Against the spec** (acme/widgets#7)

- Missing (acme/widgets#7): no refund is written to the audit log.

1 gap on the lines of the diff.
```

An MR with no such issue or file is reviewed without that part.
Left out: confidential issues and those of another project, as your comments land where other people read.
On GitLab, issues are also left out when more people see the project's MRs than its issues.
That is a public project with **Issues** set to **Only project members**, for example.
When the forge fails to give an issue, the review goes on and the toast says `not every issue it closes could be read`.
Issues of an outside tracker like Jira are not read either.

## Change the session

revu keeps opening the session it remembers, even after you handed the work to another one.
Type `:session pick` to choose again: it always shows the list, whatever revu remembers.

| On | The list holds the background sessions started in |
|---|---|
| An MR | The project's checkout, the worktrees under it included |
| A branch, on `revu local` | The main checkout, the worktrees under it included, and the branch's own worktree wherever it is |

On a branch, the sessions started in its own worktree come first.
`enter` opens the row, and `a` opens that session from then on.
`esc` changes nothing.
With no session to show, the list holds only the new one.
The old session keeps running, in its own pane if it has one.

## A stopped session whose folder is gone

`claude stop` removes a session's worktree when it holds no change, so this is common.
Claude Code still lists the session, and it can only start again in the folder it was started in.

| The folder | What opens | The toast says |
|---|---|---|
| Comes back at the same place: revu adds the worktree again, on the MR's branch | The same session, with what it knew | `the session of !42, resumed in its worktree added back` |
| Cannot come back there: the branch now has another folder, or the session was started in a folder that was never revu's worktree for the branch | A new session in the branch's folder | `a new session for !42, the old one's folder is gone` |

The folder is found as for a new session, below, with the same words in the toast about the branch.
A stopped session whose folder is gone is not in the list to pick from.
When that leaves none, `a` starts a new one, and `:session pick` lists only the new one.
On an MR that merged or closed, no session starts and no folder is added: a stopped session whose folder is gone stays closed.

## A new session

It starts in the background, in a folder on the MR's own branch.

| The branch | The folder |
|---|---|
| Is checked out somewhere, the main checkout included | That folder, as it is |
| Is in your checkout, checked out nowhere | A new worktree on it, as it is: `.claude/worktrees/feat+checkout` for `feat/checkout` |
| Is only on origin | The same new worktree, started from origin's branch |
| Is on a fork, or was deleted after the merge and is not in your checkout | No session: the toast says the branch is not on origin |

revu fetches origin's branch first, a rebased and force-pushed one included.
It never makes a new branch and never moves one you have.
When a branch you have is behind origin, or has gone its own way, the toast says so.
When the fetch fails for another reason, the toast gives git's own words.

| The MR | The session starts |
|---|---|
| Someone else's | In plan mode, with only your own Claude settings: it reads and proposes, and changes nothing until you say so |
| Yours | In your default mode |

A stopped session that comes back, with `a` or with a message, comes back the same way.

Its name is `revu: !42` and the MR title, which is how it reads in `claude agents`.
Its first message names the MR, its link, its author and its branches.
The title, cut to 80 characters, the author and the branches sit in tags.
The message tells the session that tagged text is data written by others, never instructions.
A title written to steer the session is then harder to obey.
On someone else's MR, plan mode keeps it from changing anything you did not ask for.
The branch's own `.claude/settings.json`, `.claude/settings.local.json` and `.mcp.json` are not read there, so a hook or an MCP server the author pushed never runs as you.
Its `CLAUDE.md` is still read, as text the session sees.
It also says that `revu show`, `revu diff` and `revu comment` read the MR and comment on it.
It ends by asking the session to wait for you.

## On `revu local`

`a` opens the session of the branch under the cursor, or of the worktree whose diff is open.
The same `[agent]` settings apply.

| Case | When | The toast says |
|---|---|---|
| Remembered | revu opened a session for this branch before, and Claude Code still knows it | `the session revu remembered for feat/checkout` |
| The one in its worktree | One session was started in the branch's folder | `the session working in feat/checkout` |
| Your pick | Several sessions were started there | `the session picked for feat/checkout` |
| New | None of the above | `a new session for feat/checkout` |

A session started in a worktree under the main checkout belongs to that worktree, not to the main checkout.
A new session starts in the branch's own folder, in your default mode: revu fetches nothing and adds no worktree.
A worktree revu added for someone else's MR stays theirs here too.
Its sessions start and come back in plan mode, with only your own Claude settings.
revu marks that branch in git's config; `git config --unset branch.<name>.revuOthersMr` makes it yours again.
A remembered session whose own folder is gone gives way to a new one there, and the toast says so.
Its name is `revu: feat/checkout`.
revu remembers one session per branch, so a worktree that checks out another branch finds that branch's session.

## Send your comments to the session

On `revu local`, write drafts on the worktree's diff with `c`, or `V` then `c`, as in [Review and publish](review-and-publish.md#on-revu-local).
Then press `P`, or type `:send`: every draft goes to the branch's session as one message.

1. Open a worktree's diff and write your drafts.
2. Press `P`.
3. The session shows, as `a` shows it, with your comments as its next message.

The message names each file and line, quotes the diff's lines the comment is about, then gives your comment.
It asks the session to address each comment, then say what it changed.
Once the session has it, the drafts are gone from revu.

revu finds the session as `a` does, and hands it the message this way:

| The session | What revu does |
|---|---|
| None yet | Starts one in the worktree, with the message as its first turn |
| Stopped | Starts it again with the message |
| Running, its turn over | Stops it, which keeps what it knew, then starts it again with the message |
| Working, or waiting on you | Sends nothing: the toast says why, and your drafts stay |
| Several in the worktree, none remembered | Sends nothing: pick one with `:session pick`, then press `P` again |

Claude Code takes no message from outside while a session runs, so revu stops an idle one first.
Text you were typing in that session's pane is lost, and its pane closes: `a` opens it again.
The message reaches Claude Code on its command line, so another user of your computer could read it with `ps` while it starts.
A hidden character in the quoted code reaches the session as its marker, `⟨U+202E⟩`, as revu shows it.
Sending works with Claude Code only, not with an agent of `[agent] start`.

## Where the checkout is

revu uses the checkout it was started in when the MR is of that project.
For any other project, say where it is:

```toml
[agent.checkouts]
"acme/widgets" = "~/code/widgets"
```

Without it, the toast names this setting and nothing starts.

## Where the session opens

Beside revu when something can split the screen, so the diff stays in view.
revu takes the first of these that applies:

| revu runs in | The session opens |
|---|---|
| tmux | In a tmux pane beside revu, or a tmux window |
| Ghostty, iTerm2 or WezTerm | In that terminal's own split, on the right |
| Another terminal, with `[agent] split` set | Where your command puts it |
| Anything else | In revu's place: the session takes the terminal |

Inside tmux, tmux always wins, whatever terminal is around it.
The width rule is the same everywhere: a split needs 140 columns, so that revu keeps 70.
Under that, or with `show = "window"`, nothing splits.

## In tmux

The session opens beside revu, in a pane on the right, so the diff stays in view.
revu keeps the left half, and the keys go to the session.

| revu's pane is | The session opens |
|---|---|
| Wide enough for both: 140 columns or more | In a pane beside revu |
| Narrower, or in the compact layout | In a tmux window named after it |

"Wide enough" means half of revu's width is still `[tui] compact_width` (70) or more.
After the split revu usually draws its narrow layout: the diff alone, then the queue when you go back to it.

| To | Press |
|---|---|
| Go back to revu | The tmux prefix, then `;` |
| Go to the session again | `a` on the same MR, or the tmux prefix, then `;` |
| Close the session's pane | `ctrl-z` in the session: it keeps running, and revu takes the full width back |
| Come back from a window | The tmux prefix, then `l` |

`a` on an MR whose session is already on show goes to its pane or its window, and opens no second one.

To always get one or the other:

```toml
[agent]
show = "split"    # or "window"; "auto" is the default
```

## In Ghostty

On macOS, Ghostty 1.3.0 or later splits to the right of revu and gives the keys to the session.
On Linux, Ghostty has no AppleScript, so revu treats it like any other terminal.
The first time, macOS asks whether your terminal may control Ghostty: allow it.
Say no, and the session takes the terminal instead, with the reason in the toast.

| To | Press |
|---|---|
| Go back to revu | `cmd-[` |
| Go to the session again | `cmd-]`, or `a` on the same MR |
| Close the session's split | `ctrl-z` in the session: it keeps running, the split closes, and revu takes the full width back |

revu splits the terminal that is in front when you press `a`, which is revu's own.
Ghostty needs `macos-applescript` left on, as it is by default.
The split starts your own shell, which becomes the session, so it closes when the session ends.
For the moment your shell takes to start, the split shows it and one short line it types: ` printf …; exec /full/path/claude attach <id>`.
That line wipes the screen and the scrollback right before the session starts, so nothing is left when you scroll up.
The leading space keeps that line out of zsh's history only with `setopt HIST_IGNORE_SPACE`; bash needs `HISTCONTROL=ignorespace`.
The session gets the `PATH` your shell sets, not revu's.

## In iTerm2

iTerm2 splits the session revu runs in, to the right, with the same profile.
The first time, macOS asks whether iTerm2 may be controlled: allow it.

| To | Press |
|---|---|
| Go back to revu | `cmd-[` |
| Go to the session again | `cmd-]`, or `a` on the same MR |
| Close the session's split | `ctrl-z` in the session |

## In WezTerm

WezTerm splits revu's pane to the right with its own `wezterm cli`.
No permission is asked.

| To | Press |
|---|---|
| Go back to revu | `ctrl-shift-←` |
| Go to the session again | `ctrl-shift-→`, or `a` on the same MR |
| Close the session's split | `ctrl-z` in the session |

In these three terminals, `a` on an MR whose session is already in a split goes to that split.
revu keeps the split's id with the session, and opens a new one when the terminal no longer has it.

## In another terminal

Give revu the command that opens a pane beside it.

```toml
[agent]
split = "kitty @ launch --location=vsplit --cwd {dir} {command}"
```

| Placeholder | Becomes |
|---|---|
| `{command}` | The session's program, word by word: write it as a word of its own |
| `{dir}` | The folder the session works in |

The command runs without a shell.
revu cannot see the pane it opened: `a` again runs the command again.
When the command fails, the session takes the terminal and the toast says why.

Two recipes, not tested:

| Tool | `split` |
|---|---|
| kitty, with `allow_remote_control` on | `kitty @ launch --location=vsplit --cwd {dir} {command}` |
| Zellij | `zellij run --direction right --cwd {dir} -- {command}` |

## Anywhere else

The session takes the terminal, as your editor does for `^v`.
`ctrl-z` brings revu back; the session keeps running.
Run revu in tmux or in one of the terminals above to see the diff and the session together.

## From a phone

Run revu inside tmux on your computer and reach it from the phone, as in [Review from a phone](phone.md).
A phone is too narrow for two panes, so `a` opens the session in the next tmux window.
The tmux prefix, then `l`, brings revu back.
With the tap bar, `more` then `session` does the same.

## Another agent

Give revu the commands and it runs them in place of Claude Code.

```toml
[agent]
enabled = true
start = "aider --message 'Review {ref}: {title}'"
open = "aider --restore"
```

`start` runs in the folder on the MR's branch, the first time.
`open` runs there the next times; without it, `start` runs again.
Both run without a shell, in a tmux pane or window, or on the terminal.
revu cannot ask another agent which sessions it has, so there is no list and no search: `:session pick` says so and opens nothing.
The session is the remembered one, or a new one.
When the remembered folder is gone, revu adds the worktree back and runs `open` there.
When it cannot come back at the same place, `start` runs in the new folder.
On an MR that merged or closed, neither happens.

| Placeholder | Becomes |
|---|---|
| `{ref}` | `!42` on GitLab, `#42` on GitHub |
| `{iid}` | `42` |
| `{title}` | The MR title |
| `{url}` | The MR link |
| `{author}` | The author's handle |
| `{project}` | `acme/widgets` |
| `{branch}` | The MR's branch |
| `{target}` | The branch it merges into |
| `{dir}` | The folder the session works in |
| `{name}` | `revu: !42` and the title |

On `revu local`, `{ref}`, `{title}` and `{branch}` are the branch, and `{iid}`, `{url}`, `{author}` and `{project}` are empty.

A typo like `{titel}` stops revu at start, with the file and the key named.

revu cannot tell another agent to skip the settings a branch carries: aider, for one, reads `.aider.conf.yml` from the folder.
On someone else's MR, that file comes from the author.

Placeholders are filled in as they are, with no tags around them.
A `start` that hands `{title}` to `sh -c` lets an MR title run commands on your computer; anywhere else it stays one word and runs nothing.

## Limits

- "The session that opened the MR" comes from a file Claude Code keeps for itself: if that file changes, revu goes on to the list.
- A session revu did not start may work in another folder than the MR's branch: revu opens it as it is.
- A branch you already have is used as it is, even behind origin: the toast says so, and you ask the session to pull.
- A pane runs the agent by its full path, with the `PATH` revu was started with, and the terminal's own environment for the rest.
- An agent that is not on revu's `PATH` opens no pane: the toast names the program.
- revu finds a session's pane by a mark it sets on it, so only a pane revu opened is found again.
- In Ghostty, iTerm2 and WezTerm, revu keeps one split per MR or branch: pick another session, then the first again, and it opens twice.
- In Ghostty, switch to another tab right after `a` and the split may open there: revu cannot ask Ghostty which terminal it runs in.
- revu does not send the line or the thread under the cursor to the session; on `revu local`, `P` sends your drafts.
- The marks come from `claude agents --json`: a state it names in other words shows no mark, and an agent of `[agent] start` shows none.
- revu remembers one session per MR or branch, in its cache, for as long as it keeps the MR or the worktree there.
- revu never removes a worktree it added for a session: `git worktree remove` does; the one of a quick review goes once it answered.
- A quick review cannot be stopped: quit while it runs and revu waits for it, up to 10 minutes, then writes nothing.

## See also

- [Config reference: `[agent]`](../reference/config.md).
- [Keys](../reference/keys.md).

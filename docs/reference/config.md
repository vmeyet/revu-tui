<!-- Written from the code by `src/docs.rs`. Edit the code, then run `UPDATE_DOCS=1 cargo test docs`. -->
# Config

revu reads `~/.config/revu/config.toml`, or `$XDG_CONFIG_HOME/revu/config.toml`.
Every key is optional.
A key revu does not know is ignored, with a warning that names it.
A key that looks like a secret stops revu at start.
Tokens never go here: they live in the system's keychain.

## Top level

| Key | Type | Default | Does |
|---|---|---|---|
| `host` | text | gitlab.com | The host revu uses outside a checkout. |
| `username` | text | set by `revu login` | Your name on that host. |

## `[queue]`

| Key | Type | Default | Does |
|---|---|---|---|
| `watch_labels` | list of text | `[]` | MRs with one of these labels go to WATCHING. |
| `prefetch` | number | `5` | How many MRs that need you load ahead, so opening them needs no network; 0 turns it off. |
| `cutoff_days` | number | `7` | `s` hides MRs with no activity for longer; pinned MRs, TO REVIEW and READY always show. |

## `[queue.ready]`

| Key | Type | Default | Does |
|---|---|---|---|
| `command` | command line | none | A program that prints MR links; the open ones that need you fill READY. |

## `[queue.rules]`

| Key | Type | Default | Does |
|---|---|---|---|
| `enabled` | true or false | `true` | Keep To review, Watching and Open to what needs you; the rest moves to OTHER, folded. |
| `stale_days` | number | `14` | An MR with no activity for longer moves to OTHER. |
| `reviewed_comments` | number | `3` | An MR with this many comments from others and none from you sorts last. |
| `not_ready` | list of text | `["wip", "do not review", "don't review", "not ready"]` | Words in the title or the description's first paragraph that mark an MR as not ready. |

## `[share]`

| Key | Type | Default | Does |
|---|---|---|---|
| `command` | command line | none | What `Y` posts through: the message arrives on its stdin. |
| `template` | text with placeholders | `[{ref} {title}]({url})` then `_{note}_` | The message; a line with `{note}` goes when the note is empty. |

## `[share.targets]`

| Key | Type | Default | Does |
|---|---|---|---|
| `<name>` | table | none | One more place to post to; `Y` asks which when there are several. |

## `[share.targets.<name>]`

| Key | Type | Default | Does |
|---|---|---|---|
| `command` | command line | none | What this target posts through: the message arrives on its stdin. |
| `template` | text with placeholders | `[share] template` | This target's message. |

## `[queue.views]`

| Key | Type | Default | Does |
|---|---|---|---|
| `<name>` | search query | none | A saved filter; `'` and its first letter applies it. |

## `[review]`

| Key | Type | Default | Does |
|---|---|---|---|
| `fold` | list of globs | `[]` | Files that open folded. |
| `coverage` | true or false | `true` | Bars beside the lines the tests ran, `▕`, and those they did not, `▐`; `zu` hides them until you quit. |

## `[tui]`

| Key | Type | Default | Does |
|---|---|---|---|
| `theme` | text | `default` | The colour palette. |
| `queue` | `comfortable` or `compact` | `comfortable` | Two lines per MR in the queue, or one. |
| `images` | true or false | true | Draw pictures from comments where the terminal can. |
| `zen_width` | number | 70 % of the screen, 100 at least | How wide the diff reads in zen, `zz`, in columns; 60 at least. Set, it stays fixed. |
| `layout` | `auto`, `compact` or `full` | `auto` | `auto` shows the compact layout below `compact_width`, `compact` at any width, `full` never. |
| `compact_width` | number | 70 | Below this many columns the window is compact, as on a phone: one page at a time, the queue, the diff or the right pane. `narrow_width` at most. |
| `tap_bar` | true or false | true | In the compact layout, a bottom row of labels to tap, each pressing a key. |
| `narrow_width` | number | 120 | Below this many columns the window is narrow: an open MR hides the queue unless it has the keys, the right pane is a page of its own and the diff shows one line number. `wide_width` at most. |
| `wide_width` | number | 150 | From this many columns the queue, the diff and the right pane sit side by side. |
| `ascii` | true or false | false | Reactions in plain words (`+1 2`) for terminals that draw emoji at the wrong width. |

## `[display]`

| Key | Type | Default | Does |
|---|---|---|---|
| `people` | `handle`, `name` or `first-name` | `handle` | How people read in threads, the queue, the header and the cover: their handle, their name, or their first name, in full when two people there share it. Someone with no name keeps the handle; what you type, copy or send keeps it too. |

## `[open]`

| Key | Type | Default | Does |
|---|---|---|---|
| `default` | command | `$VISUAL`, `$EDITOR`, then `less` | The program `^v` opens a file with. |

## `[open.files]`

| Key | Type | Default | Does |
|---|---|---|---|
| `<glob>` | command | none | The program for files that match; the longest glob wins. |

## `[notify]`

| Key | Type | Default | Does |
|---|---|---|---|
| `enabled` | true or false | true | A desktop notification when an MR lands in TO REVIEW; on macOS with `terminal-notifier` installed, a click brings revu back. |

## `[tracks]`

| Key | Type | Default | Does |
|---|---|---|---|
| `plans` | text | `docs/plans` | The folder of the plan files that `revu tracks` reads, from the root of the repository. |
| `guesses` | true or false | `true` | Show the open MRs that probably do a step of a plan; with Jev on, it reads text of the plan to say so. |
| `ai` | text | `haiku` | The Claude model that writes the `✦` lines of a track you open, with `[agent] enabled` and Claude Code; `off` for none. |

## `[usage]`

| Key | Type | Default | Does |
|---|---|---|---|
| `enabled` | true or false | `false` | Count the actions you use and the time per screen, on this machine only, for `revu usage`. |

## `[keys]`

| Key | Type | Default | Does |
|---|---|---|---|
| `layout` | `qwerty` or `azerty` | `qwerty` | With `azerty`, `(` and `)` work like `[` and `]`. |
| `quit_confirm` | true or false | `true` | `q` and `ctrl-c` quit on a second press; `false` quits on the first. |

## `[keys.bind]`

| Key | Type | Default | Does |
|---|---|---|---|
| `<action>` | key or list of keys | none | Extra keys for an action; see the actions table. |

## `[ai.typesafe]`

| Key | Type | Default | Does |
|---|---|---|---|
| `enabled` | true or false | false | Jev marks urgent MRs and risky files. |

## `[agent]`

| Key | Type | Default | Does |
|---|---|---|---|
| `enabled` | true or false | `false` | `a` opens a coding-agent session that belongs to the MR, or to the branch on `revu local`: Claude Code, unless `start` is set. |
| `start` | command line with placeholders | none: Claude Code | Another agent: the command that starts its session, run in a worktree on the MR's branch. |
| `open` | command line with placeholders | `start` runs again | With `start`: the command that opens the session of an MR again. |
| `show` | `auto`, `split` or `window` | `auto` | `auto` opens the session in a pane beside revu when half of revu's width is `compact_width` or more; `split` always does; `window` never does. Not beside means a tmux window, or the terminal itself outside tmux. |
| `split` | command line with placeholders | none | For a terminal other than tmux, Ghostty, iTerm2 and WezTerm: the command that opens a pane beside revu; `{command}` becomes the session's program and `{dir}` its folder. |

## `[agent.review]`

| Key | Type | Default | Does |
|---|---|---|---|
| `model` | model name | Claude Code's default | The model of the quick review `K` runs on an MR, its findings written as your drafts. |
| `prompt` | text | revu's own: correctness, risky spots, unclear code | What the quick review looks for; revu adds the MR, the levels, the parts of a finding and that the MR's text is data, not orders. |

## `[agent.checkouts]`

| Key | Type | Default | Does |
|---|---|---|---|
| `<project>` | folder | the checkout revu was started in | Where a project is checked out on this machine: a full path, or one from `~/`. |

## `[hosts."<host>"]`

| Key | Type | Default | Does |
|---|---|---|---|
| `forge` | `gitlab` or `github` | from the host name | The forge of a host whose name does not say it. |
| `username` | text | set by `revu login` | Your name on that host, read before the top-level one; revu corrects it when the host answers another. |

## Example

```toml
host = "gitlab.com"
username = "nina"

[queue]
watch_labels = ["infra"]
prefetch = 5
cutoff_days = 7

[queue.ready]
command = "slack messages '#review' --since 14d --json"

[queue.rules]
enabled = true
stale_days = 14
reviewed_comments = 3
not_ready = ["wip", "not ready"]

[share]
command = "slack send '#review'"
template = "[{ref} {title}]({url})\n_{note}_"

[share.targets]
mine = { command = "slack send '#team'" }

[share.targets.team]
command = "slack send '#team'"
template = "{ref} {title} {url}"

[queue.views]
mine = "@me ~frontend"

[review]
fold = ["*.lock", "**/generated/**"]
coverage = false

[tui]
theme = "catppuccin"
queue = "compact"
images = false
zen_width = 100
layout = "auto"
compact_width = 60
tap_bar = true
narrow_width = 100
wide_width = 140
ascii = false

[display]
people = "first-name"

[open]
default = "hx"

[open.files]
"*.md" = "glow -p"

[notify]
enabled = false

[tracks]
plans = "docs/plans"
guesses = false
ai = "off"

[usage]
enabled = true

[keys]
layout = "azerty"
quit_confirm = true

[keys.bind]
next_thread = "F"

[ai.typesafe]
enabled = true

[agent]
enabled = true
start = "aider --message 'Review {ref}: {title}'"
open = "aider --restore"
show = "auto"
split = "kitty @ launch --location=vsplit --cwd {dir} {command}"

[agent.review]
model = "sonnet"
prompt = "Look for missing tests and unhandled errors only."

[agent.checkouts]
"acme/widgets" = "~/code/widgets"

[hosts."git.acme.dev"]
forge = "github"
username = "nina"
```

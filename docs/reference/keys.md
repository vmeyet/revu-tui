<!-- Written from the code by `src/docs.rs`. Edit the code, then run `UPDATE_DOCS=1 cargo test docs`. -->
# Keys

Every key revu reads, grouped by task.
Press `?` in revu for the keys of the pane you are in, `?` again for this whole list, with your own keys.
A key like `]n` is two keys in a row: `]`, then `n`.

## Move

| Keys | Does |
|---|---|
| `j` `k` | move |
| `g` `G` | first, last |
| `^d` `^u` | half a page; space too |
| `^f` `^b` | a full page; PgDn PgUp too |
| `h` `l` | pane to the left, to the right |
| `enter` | open, or toggle the fold or the thread |
| `esc` `x` | close the pane, back to the queue |
| `-` | up: the track of the MR, then all tracks |
| `tab` `S-tab` | next, previous file |
| `]c` `[c` | next, previous hunk |
| `]n` `[n` | next, previous open conversation |
| `]u` `[u` | next, previous added line no test ran |
| `n` `N` | the same, while no search is on |
| `]m` `[m` | next, previous MR of the queue or track |

## Queue

| Keys | Does |
|---|---|
| `/` | filter: words @author !42 ~label |
| `'` `1-9` | a saved view, by letter or rank |
| `*` | this repo, or every project |
| `s` | hide quiet MRs, or show them |
| `b` | pin on top of the queue, or unpin |
| `tab` | back to the open diff |
| `zo` `zc` | open, fold the section, project or stack |
| `x` | mark the mentions of the MR done |
| `e` | change the title of your MR |
| `M` | merge your MR |

## Tracks

| Keys | Does |
|---|---|
| `j` `k` | move |
| `g` `G` | first, last |
| `^d` `^u` | scroll the story, or half a page; space too |
| `enter` | open the track or the MR, or add the MR to its step |
| `l` | in: the track, or the MR, also one that may do a step |
| `<` `>` | all tracks: move a track of yours up, down |
| `x` | archive the track; on its page, refuse the MR |
| `e` `E` | your name, your description of the track |
| `y` | with no MR on the step, copy its brief |
| `tab` | back to the open diff |
| `esc` | back where you came from |
| `-` | up: the page of the track, then all tracks |
| `]m` `[m` | beside a diff: next, previous MR of the track |

## View

| Keys | Does |
|---|---|
| `/` `n` `N` | find text in the MR, next, previous |
| `i` | the MR cover page |
| `D` | inline or side by side, diff and prose |
| `>` `<` | the code after, before, alone |
| `t` | file tree |
| `T` | every thread of the MR |
| `p` | pipeline |
| `L` | the commits of the MR; enter reads one |
| `v` | prose: the Markdown file rendered, its blocks marked |
| `zz` | zen: the diff alone, quiet |
| `zt` `zb` | scroll the line to the top, the bottom |
| `zu` | coverage bars, or why there are none |
| `w` `W` | wrap long lines, hide whitespace changes |
| `=` | 10 more lines around the hunk; on @@, above it |
| `:context` | all: the whole file; alone: its hunks again |
| `+` | react on a thread |
| `^v` | the file in your own program |
| `za` `zc` `zo` | toggle, close, open the fold |
| `zR` `zM` | in prose: show, fold the unchanged blocks |
| `zv` | file viewed: it folds away |
| `m` | file viewed, on to the next one |

## Comment & publish

| Keys | Does |
|---|---|
| `c` | comment on the line, reply on a thread |
| `C` | comment on the old side |
| `V` | select lines |
| `s` | suggest a change |
| `E` | write in $EDITOR |
| `r` `R` `e` `d` | on a thread row: reply, resolve, edit, delete |
| `⌘enter` `^s` | in the box: post now, no draft |
| `⌥enter` `^o` | in the box: new line, $EDITOR |
| `⌥←` `⌥→` `⌥⌫` | in the box: word back, on, delete |
| `^a` `^e` `^u` `^k` | in the box: line start, end, delete to them |
| `esc` | drop the selection, leave the box |
| `P` | publish every draft |
| `A` | approve or unapprove |
| `M` | merge mine |
| `H` | mark mine draft or ready |
| `Y` | share the MR, after a preview |

## Thread pane

| Keys | Does |
|---|---|
| `r` `c` | reply, as a draft |
| `R` | resolve, unresolve |
| `T` | every thread; enter goes to it |
| `m` | every thread: only mine, or all |
| `e` `d` | edit, delete my draft or my comment |
| `S` `+` | apply the suggestion, react |
| `u` `U` | open, copy the first link |

## Search & app

| Keys | Does |
|---|---|
| `^k` `,` | MRs · > commands |
| `:` | commands: :go !42, :set theme=nord |
| `o` `y` | open in the browser, copy the link |
| `a` | the agent session of the MR or branch |
| `K` | the agent reviews the MR first, as your drafts |
| `r` | refresh |
| `B` | `revu local`: compare against another branch |
| `I` | `revu local`: show uncommitted work, or hide it |
| `P` | `revu local`: send every draft to the agent session |
| `?` | this help |
| `q` `^c` | quit: twice; q closes a pane first |

## AZERTY

With `[keys] layout = "azerty"`, these keys change.
The old ones keep working.

| Default | AZERTY |
|---|---|
| `]c` `[c` | `)c` `(c` |
| `]n` `[n` | `)n` `(n` |
| `]u` `[u` | `)u` `(u` |
| `]m` `[m` | `)m` `(m` |

## Actions you can bind

Give an action more keys under `[keys.bind]`, as in `next_thread = "F"`.
A bound key adds to the default key, it does not replace it.

| Action | Default key |
|---|---|
| `next_thread` | `]n` |
| `prev_thread` | `[n` |
| `next_not_covered` | `]u` |
| `prev_not_covered` | `[u` |
| `next_hunk` | `]c` |
| `prev_hunk` | `[c` |
| `next_file` | `tab` |
| `prev_file` | `backtab` |
| `fold_toggle` | `za` |
| `fold_open` | `zo` |
| `fold_close` | `zc` |
| `fold_all` | `zM` |
| `unfold_all` | `zR` |
| `viewed` | `zv` |
| `zen` | `zz` |
| `line_to_top` | `zt` |
| `line_to_bottom` | `zb` |
| `coverage` | `zu` |
| `prev_mr` | `[m` |
| `next_mr` | `]m` |
| `side_by_side` | `D` |
| `peek_after` | `>` |
| `peek_before` | `<` |
| `tree` | `t` |
| `every_thread` | `T` |
| `pipeline` | `p` |
| `commits` | `L` |
| `prose` | `v` |
| `wrap` | `w` |
| `whitespace` | `W` |
| `more_context` | `=` |
| `view_file` | `ctrl-v` |
| `description` | `i` |
| `comment` | `c` |
| `comment_old` | `C` |
| `select` | `V` |
| `suggest` | `s` |
| `editor` | `E` |
| `resolve` | `R` |
| `publish` | `P` |
| `approve` | `A` |
| `merge` | `M` |
| `ready` | `H` |
| `share` | `Y` |
| `session` | `a` |
| `quick_review` | `K` |
| `react` | `+` |
| `open_browser` | `o` |
| `copy_link` | `y` |
| `scope` | `*` |
| `cutoff` | `s` |
| `filter` | `/` |
| `palette` | `:` |
| `views` | `'` |
| `jump` | `ctrl-k` |
| `help` | `?` |
| `quit` | `q` |
| `mention_done` | `x` |
| `edit_title` | `e` |
| `zoom_out` | `-` |

# Review and publish

Comment on lines, reply in threads, then publish everything as one review.

## See the whole MR first

`i` opens the MR's cover.
It shows the description, the pipeline, who reviews and the open threads.
Everyone who approved comes first with a `✓`, reviewer or not, and the MR header names them after the count when its row has room.
Each thread reads its comment first, then its file name and line.
`j` `k` walk the threads, and the bottom line shows the full path of the one you are on.
`enter` goes there in the diff.
`k` above the first thread, or `g`, takes you back to the top.
`p` opens the pipeline, `esc` closes the cover.
The MR header counts the threads left to resolve, and says nothing with none.
A pipeline that passed is a `✓` there; any other has its word.
When the branch was deployed, the top of the pipeline pane, `p`, lists its review apps, `⧉ review/…`, even with no pipeline to show.
The cover shows the one to try.
Click the address under or beside its name to open it.
A review app deployed before the last push says `older push`.
The file tree, `t`, lists the files, with `◆n` for the unresolved threads in each.
`L` or `:commits` lists the MR's commits in the right pane, oldest on top: short sha, title, author and age.
`j` `k` walk them, and the whole message of the one under the cursor shows below the list.
`^d` `^u`, space and the page keys scroll a message longer than its space.
`enter` on a commit reads its diff in place of the MR's: what that commit changed against its parent.
It reads like the MR's diff, with the same folds, file tree, `=` and `D`.
The header names the commit, with its title and its description, and `esc` goes back to the MR's diff, where you left it.
`enter` on the MR in the queue, the finder and `:go !42` go back to the MR's diff too.
A long description is cut at a third of the pane: `l` then `^d` reads the rest in the commit pane.
One commit is read-only: no comment, draft, suggestion, approval or viewed mark, and the MR's threads are not drawn on it.
A key that needs the MR says so and does nothing.

## See the code around a change

A `@@` line ends with the number of unchanged lines hidden above it, such as `24 lines hidden`.
It counts from the change before, or from the top of the file, and a narrow row leaves it out.

| You type | Shows |
|---|---|
| `=` on the `@@` line | 10 more lines above the change |
| `=` on any other line of the change | 10 more above it, and 10 below |
| `:context all` | The whole file under the cursor, its changes in place |
| `:context` | The changes of that file alone again |

Both commands act on one file, never on the others of the MR.
A new push goes back to the changes alone.

## Comment

| Key | Does |
|---|---|
| `c` | Comment on the line under the cursor; on a thread, reply to it |
| `V`, then `j` `k`, then `c` | Comment on a range of lines |
| `C` | Comment on the old side of a line shown inline or side by side |
| `s` | Suggest a change: the box starts with the lines to edit, the cursor's or a `V` range |
| `E` | Write the comment in `$EDITOR` |

A suggestion replaces the selected lines still in the file: removed lines are left out.
It stays in one file, skips no line between two hunks, and holds no line starting with three backticks.
GitLab also stops at 101 lines.
Anything else is refused with a toast that says why.

The box of a new comment opens in the diff, under the line you comment, so the code around it stays in view.
The right pane does not open for it, and one already open stays as it is.
A reply or an edited draft is written in the right pane, under its thread.
In a narrow window and in zen those sit in the diff too, under the thread you write on.
Side by side, `D`, writes every comment in the right pane.
`enter` saves the draft.
`⌘enter` posts a new comment or a reply at once, with no draft; `ctrl-s` does the same where the terminal keeps `⌘enter` for itself.
Side by side, a new comment written from the diff closes the pane once saved or posted; a reply keeps it open.
`⌥enter` adds a new line, `↑` and `↓` move between lines.
`⌥←` and `⌥→` jump a word, `⌥⌫` deletes the word before the cursor.
`ctrl-a` and `ctrl-e`, or `home` and `end`, go to the start and the end of the cursor's line.
`ctrl-u` deletes from the start of that line to the cursor, `ctrl-k` from the cursor to its end.
`ctrl-o` moves the text to `$EDITOR`.
When the editor exits with an error, as vim does on `:cq`, the text you wrote waits in the box: `enter` saves it.
`esc` leaves the box and keeps the text for later.

## Say how serious a comment is

Start the comment with a level and a colon.

| Start with | Means | Colour |
|---|---|---|
| `must fix:` | The MR should not merge with it | red |
| `should fix:` | A real problem, but the MR could merge with it | yellow |
| `nit:` | A detail the author may ignore | grey |

Capitals do not matter, and the bold `**Must fix:**` counts too: the quick review of `K` writes it that way.
revu shows the level after who wrote the comment, `you · draft ◇ · must fix`, and leaves the prefix out of the text.
The forge keeps the comment as you wrote it, so your team reads the level there too.
A teammate's comment that starts the same way shows its level as well.

## Read and answer threads

A line with a conversation has a mark left of its numbers.

| Mark | Means |
|---|---|
| `◆` | An open thread |
| `◇` | Your draft |
| `✓` | A resolved thread |
| `!` after the mark | One of them is a must fix; else a digit counts them when there are several |

| Key | Does |
|---|---|
| `enter` or `l` on a marked line | Open its threads in the right pane; in a narrow window, `enter` unfolds them under the line |
| `]n` `[n` | Next, previous line with an open thread or your draft; a folded file or hunk on the way opens |
| `]u` `[u` | Next, previous added line [no test ran](coverage.md#in-the-diff) |
| `n` `N` | The same as `]n` `[n`, while no search is on |
| `T` or `:threads` | Every thread of the MR in the right pane, open ones first; `j` `k` walk them, `enter` takes the diff to one |
| `m` in that list | Only the threads you take part in: you wrote in it, or have a draft there; `m` again shows them all |
| `r` or `c` | Reply, as a draft |
| `R` | Resolve or unresolve |
| `q`, `x` or `esc` | Close the pane |
| `e` `d` | Edit, delete your draft |
| `e` on your published comment | Edit it: `enter` publishes the new text at once |
| `d` on your published comment | Delete it on the forge, after a `y` |
| `S` | Apply the suggestion under the cursor, after a `y` |
| `+` | React to the note under the cursor; in the diff, to the first note of the line's thread |

On GitHub, `S` commits nothing when the branch moved since revu read the thread: the suggestion could land on the wrong lines.
A toast says so; try again once the MR is refreshed, which revu does on its own.

## Edit or delete a published comment

`e` on a comment you published opens the comment box with its text, where a reply is written.
`enter` publishes the new text at once, with no draft.
`esc` leaves the comment as it is, and so does a text you did not change.
The thread shows the new text once the forge holds it.
When the forge refuses, the comment keeps its text and yours waits in the box.

`d` on a comment you published asks first, quoting how it starts: everyone who reads the MR loses it.
`y` deletes it, any other key cancels.
The comment leaves the thread once the forge has deleted it, and a thread with no comment left goes with it.
`d` leaves these alone and says why:

- A comment someone else wrote.
- The first comment of a thread that has replies: they would answer nothing.
- The summary of a review on GitHub, which GitHub keeps: `e` edits it.

When the forge refuses, for example while you are offline, the comment stays and the warning says why.
A comment someone already deleted counts as deleted.

## In a narrow window

Under 120 columns there is no room for the pane beside the diff, so the threads of a line read in the diff, under it.
`[tui] narrow_width` moves that limit, see the [config reference](../reference/config.md).
Each thread is one row: its state, who started it, the first words and the number of replies.
`enter` on the line unfolds them, `enter` on a thread unfolds or folds that one, and `j` `k` walk its notes.
`r`, `R`, `e`, `d`, `S` and `+` act on the thread or note under the cursor.
[Zen](zen.md#threads-in-the-diff) reads threads the same way, at any width.
The MR's own threads, a file's own, those outside the diff or outdated and the list of every thread, `T`, still open in the pane.
There the pane takes the diff's place until `h`.
Its title then starts with the MR's number, `!42` or `#42`, as no diff shows to say it.
Side by side, `D`, keeps every thread in the pane.

## React

`+` opens the eight reactions both forges share: 👍 👎 😄 😕 💖 🎉 🚀 👀.
The three you give most on that host come first, then the rest of the eight in that order.
Move with `←` `→` and press `enter`, or type part of a name to search: `rocket`, `+1`.
On GitLab the search covers every emoji (`100`, `party`); GitHub has only the eight.
`backspace` on an empty search goes back to the eight, and `esc` closes the picker.
Your reaction shows at once, and a second pick takes it off.
Reactions show under each note, yours in the accent colour.
Set `[tui] ascii = true` when your terminal draws emoji at the wrong width.

## Publish

1. Press `P`.
2. Move through your drafts with `j` `k`: the most serious come first, those with no level last.
3. Press `a` to approve in the same step.
4. Press `enter` to publish.

| Key in the publish list | Does |
|---|---|
| `e` | Edit the draft |
| `d` | Delete the draft |
| `m` | Move a draft whose line is gone to the MR itself |

`A` approves or unapproves without publishing.

Publishing sends what the forge holds, so it waits until every draft change has reached it.
While a save, an edit or a delete is on its way, `enter` says so: publish again in a moment.
When the forge refuses an edit or a delete, for example while you are offline, the draft comes back as the forge holds it.
The new text of a refused edit waits in the comment box.
Publishing then waits until `r` has read the drafts again, so you see what would go out.

On GitLab the approval is a second step.
When GitLab publishes the comments but refuses the approval, the warning says `published 2 comments, not approved:` and why.
The comments are out: press `A` to approve again once the cause is fixed.

## On `revu local`

`c`, `C`, `V` then `c`, and `E` write drafts on a worktree's diff too.
They show on their lines as an MR's drafts do, and `e` and `d` on one edit and delete it.
No forge holds them: revu keeps them in its cache, per worktree, until 30 days after you last open it.
A draft stays on its line number, so it may move to other code when the lines above it change.
A draft whose line left the diff shows only under `T`.
`⌘enter` saves a draft as `enter` does, since there is nothing to post to.
`P`, or `:send`, sends every draft to the branch's agent session: see [Send your comments to the session](agent.md#send-your-comments-to-the-session).

## Draft or ready

`H` marks your own MR ready for review when it is a draft, and a draft when it is ready.
revu does not ask first: `H` again takes it back.
A toast names the new state, and the header and the queue follow.
revu refuses, and says why, when the MR is not yours or is no longer open.
`revu ready !42` does the same from the shell, and `--undo` makes it a draft again.

## Merge

`M` merges your own MR once the forge says it can merge.
revu asks first, and names the method: `merge !42 into main (squash)?`.
`y` merges, any other key cancels.
The forge decides, with the rules of the project: revu asks it and does not guess.
A project that asks for no approval lets you merge without one.
revu refuses, and says why, when the MR is not yours, or when the forge says it cannot merge yet.
The forge names a draft, conflicts, a branch behind its target, a pipeline that failed or still runs, or a missing approval.
It also names changes a reviewer requested, unresolved threads, and a branch you may not merge into.
For any other rule of the project, revu sends you to the MR's page.
A refusal can be out of date, like after you resolve the last thread: `M` then shows `checking !42…` and asks the forge again.
If the MR can merge now, the question opens by itself, with no second `M`.
revu waits for what you sent, and tries for about ten seconds while the forge is still checking or catching up with it.
Opening a box or leaving the MR stops the check.
The method follows the project: squash when it squashes, a merge commit otherwise.
If someone pushes after you looked, the forge refuses the merge: press `r` and look at the new commits.
`revu merge !42` does the same from the shell, and `--yes` skips the question.

## See also

- [Review mode](review-mode.md), to go through every MR that needs you.

- [Concepts: draft and review](../concepts.md#draft).
- [Keys](../reference/keys.md).

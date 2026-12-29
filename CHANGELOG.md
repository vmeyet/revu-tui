# What's new in revu

Every change you can see or use, newest first.
`revu news` prints this page, and `:news` opens it inside revu.

Each entry says what changed, then where, then how to use it.

## Unreleased

## 0.23.0 - 2026-12-29

### New

- **Read a whole file with its changes in place, without leaving the diff.**
  In the diff of an MR, of one commit and of `revu local`: only the file under the cursor.
  Type `:context all` to show it, and `:context` to go back to its changes alone.
- **Each `@@` line says how many lines are hidden above it.**
  In every diff, where the row has room: it counts from the change before, or from the top of the file.
  Press `=` on the `@@` line to show 10 more of them; on any other line, `=` still adds 10 above and 10 below.
- **See in the diff which lines no test ran: a red bar beside each, a thin green one beside those a test ran.**
  In the diff, on GitLab, with the count per file and for the MR: only when the newest pipeline passed on the head you review.
  Press `zu` to hide the bars, or to read why there are none; `:set coverage=off` turns them off for good.
- **Go straight to the next line no test ran, whatever file it is in.**
  In the diff, on GitLab; the file tree `t` counts them per file, and the cover page `i` for the MR.
  Press `]u` for the next one and `[u` for the previous one.
- **See all your tracks on one page, each step coloured by who moves it, and what waits on you.**
  In the queue and the diff, on GitLab and GitHub: a track is two or more stacked MRs of one author.
  Type `:tracks`, or press `-` until you are there; `enter` goes in, and `esc` goes back the way you came.
- **See one track as a graph: which step waits for which, who moves each one, and the story of the one you are on.**
  In the queue and the diff, on GitLab and GitHub: the plan's text, its decisions and the MRs of the step show beside the graph.
  Press `-` to go up from an MR to its track, on its step, then `enter` on another step to open its diff.
- **Read the MRs of a track one after the other, with its graph beside the diff.**
  In a diff you opened from the page of a track, on GitLab and GitHub: the graph takes the place of the queue.
  Press `]m` or `[m` for the next or previous MR of the track, and `h` to pick a step.
- **`revu tracks` shows your stacked MRs as tracks, and what waits on you first.**
  On the command line, on GitLab and GitHub: two or more MRs of one author that build on each other make a track.
  Run `revu tracks`, with `--all` for every project or `--json` for a script.
- **`revu tracks` reads your plan files: which steps are merged, which can start, and what each one waits for.**
  In a checkout: every Markdown file of `docs/plans` with checkboxes under `## Steps`, on the default branch.
  Write `Plan: docs/plans/export.md#C` in an MR's description to join its step, and set `[tracks] plans` for another folder.
- **A step of a plan shows how far its parts went, and one that needs a single part of another waits for that part only.**
  On the pages of `:tracks` and in `revu tracks`: with every part done the step is merged, and `TO CHECK` says its own box is not ticked.
  Put boxes with an id inside a step, such as `- [ ] B1. Read the rows.`, and write `Needs B1` in another one.
- **A step an open question blocks shows that question.**
  On the pages of `:tracks` and in `revu tracks`: its title on the row, and all of it in the story.
  Write `Blocked by open question 1.` in the step, and number the items under `## Open questions`.
- **All tracks shows your plans too: how far each went, what it is for, and what can start.**
  On the page `:tracks` opens, in the project of your checkout: a green block is merged, a blue one can start.
  Press `y` on a step under `CAN START` to copy its brief for whoever builds it.
- **`revu tracks` shows the coding agents on your steps, and the one that asks you something comes first.**
  On the command line, on GitLab and GitHub, with `[agent] enabled` and Claude Code: a session joins the step whose MR or branch it works on.
  Run `revu tracks` to see its question, or `--json` for every agent of each step.
- **All tracks and the page of a track show your coding agents, and the ones that ask you something come first.**
  On the pages of `:tracks`, with `[agent] enabled` and Claude Code: `?` asks, `»` works, `○` finished and `◌` stopped, after the name of a step.
  Press `a` on a step to open its session, or `enter` on an `answer agent` row; the story of the step has the question.
- **Give a track your own name and description.**
  On the pages of `:tracks` and in `revu tracks`: only revu on this machine shows them, and the plan file does not change.
  Press `e` for the name or `E` for the description, and empty the text to go back to what the plan says.
- **A track keeps its merged MRs: their steps turn green, even with a box nobody ticked in the plan.**
  On the pages of `:tracks` and in `revu tracks`, on GitLab and GitHub: a stack whose first MR merged stays one track.
  Press `enter` on a merged step to read its MR, and look under `TO CHECK` for the boxes left to tick.
- **A finished track leaves the list after seven days.**
  On the pages of `:tracks` and in `revu tracks`: all its steps are merged and no MR of it is open; it says `finished · 6 days left`.
  A plan comes back with a new MR, or when you commit a new step to it.
- **A track shows the MRs that probably do one of its steps, for you to accept or refuse.**
  On the page of a track and in `revu tracks`: an open MR whose description says `does step C` in prose, with no link to the step.
  Press `enter` on its row under `TO CHECK` to put it in the step, `x` to refuse it, or set `[tracks] guesses = false` to see none.
- **With Jev on, see the MRs whose title or branch is close to a step nobody started, on that step when Jev is very sure.**
  On the page of a track and in `revu tracks`, with `[ai.typesafe]` on: Jev also reads the start of those steps.
  Press `enter` or `x` on its row under `TO CHECK` to accept or refuse it, or set `[tracks] guesses = false` to send nothing of your plans.
- **A track you open gets a line that says what it is and where it stands, and so does each of its steps.**
  On the pages of `:tracks`, with `[agent] enabled` and Claude Code: an AI wrote the lines with a `✦`, and `revu tracks` shows those it has.
  Press `E` to describe the track yourself, or set `[tracks] ai` to another Claude model, or to `"off"` for none.
- **Your tracks come first, and those of other people take one line each.**
  On the page `:tracks` opens and in `revu tracks`: yours are those whose plan, or an MR of a step, you wrote; only they fill `CAN START`.
  Press `enter` on a line under `OTHERS` to open that track; `--json` says `mine` for each.
- **Put your tracks in the order you want, and it stays.**
  On the page `:tracks` opens, and in `revu tracks`: new tracks come on top, finished ones stay last.
  Press `<` to move the track under the cursor up, and `>` to move it down.
- **Archive a track you do not follow, yours or not.**
  On the page `:tracks` opens, and in `revu tracks`: `ARCHIVED` counts them, and a review you owe there still shows.
  Press `x` on the track, `enter` on `ARCHIVED` to see it again, and `x` there to bring it back.
- **`tab` goes back to the open diff, whatever row you are on.**
  In the queue and on the pages of `:tracks`, also when no row is the one of the open MR.
  Press `tab`.
- **List the lines an MR adds that no test ran.**
  On GitLab, from the Cobertura reports of the MR's newest pipeline: only when it passed on the head you review, else revu says why.
  Run `revu coverage '!42'`; each line is a `path:line`, and `--json` gives them to a script.
- **A renamed file says where it was as read from its own folder, when that is shorter.**
  On the row of the file in the diff: `renamed from ./old.ts`, or `renamed from ../y/old.ts` from the folder beside.
  A path with no `./` or `../` in front is the full one; run `revu show '!42'` to read both paths whole.

### Fixed

- **`=` on a change below a folded one no longer shows the lines of the folded change as unchanged.**
  In the diff of an MR, of one commit and of `revu local`.
- **The unchanged lines `=` shows around a hunk have syntax colours, like the lines of the diff.**
  In the diff of an MR and of one commit, inline and side by side.
- **An MR you open by its number, its link or the finder has the queue's cursor on its row, when the queue shows it.**
  In the queue beside a diff: the cursor stayed on another MR.
- **`:ai on` asks for the marks of the queue again at once, the ones a failure of Jev took too.**
  In the queue, with `[ai.typesafe]` on: some rows had no mark until revu started again.
- **A busy project shows up to 300 open MRs, not only the 100 changed last.**
  In the queue of one project and in `revu list`, on GitLab and GitHub.
- **A quick review checks the MR against the plan its description links to.**
  With `K` on GitLab and GitHub: a link to a plan or spec file of the project now counts, through any branch.
- **A quick review no longer gets the tokens and keys revu reads from your environment.**
  With `K` on GitLab and GitHub: `GITLAB_TOKEN`, `GITHUB_TOKEN`, `GH_TOKEN` and `TYPESAFE_API_KEY` stay with revu.
- **The cached queue keeps each MR on its own host when you are logged in to several.**
  In `revu list --cached` and the queue as revu starts: an MR of another host no longer shows as one of the host revu runs on.
- **The queue shows again when you go back to it with the right pane open.**
  On a screen of 120 to 149 columns, with `h` from the diff: the keys went to a queue that was not on screen.
- **`:approve`, `:publish`, `:threads`, `:commits` and `:view` no longer act on the open MR from the row of another one.**
  In the queue beside a diff: they say which MR is open.
  Press `tab` to go back to it, or `l` to open the one under the cursor.
- **`:approve !41` no longer approves the open MR when that is another one.**
  In the queue and the diff, also with `:publish`, `:threads`, `:commits`, `:review` and `:copy`: they say which MR they act on, and do nothing.
  Type `:go !41` to open the other one first; a command that takes nothing after it now refuses any other word.
- **`o`, `y` and `r` in the pipeline pane no longer act on the run of the MR you left.**
  In the pane `p` opens, while the next MR loads: they say `!42 is still loading`.
- **The error of a run that did not load no longer shows under another MR.**
  In the pane `p` opens, when you went on to the next MR before the answer.
- **`K` and `a` no longer start work on an MR that merged or closed.**
  In the queue and in the diff: `K` says why, and `a` opens the session the MR has, if it has one.
- **A typo no longer runs a command that only looks like it.**
  After `:`: `:rw` started a quick review; now it asks `did you mean :review?` and runs nothing.
  The start of a command still runs it, and so does a row of the list you move to.
- **`revu logout` also forgets your pins on that host and the ready list that named its MRs.**
  In the cache of the other hosts you are logged in to: close revu first, as one left open can write them again.
- **`revu.log` no longer holds what a program printed when a session or a quick review fails.**
  With `a`, `K` and `:send`: the message on the screen still says it.
- **The pipeline pane lists the review apps with no pipeline to show too.**
  In the pane `p` opens on an MR: while the pipeline loads, when it cannot be read, and when none ran on the commit.

### Removed

- **The header of an MR says only what is wrong, or yours to act on.**
  In the diff: the viewed files, the count of all threads, `success` after `✓`, and `enter opens` under it are gone.
  Look at the queue row or the file tree `t` for the viewed files, and press `enter` on that row as before.
- **The header of an MR has no link to the review app any more.**
  In the diff: the pipeline pane and the cover page have it.
  Press `p` or `i`, then click its address.

## 0.22.1 - 2026-12-28

### Fixed

- **A key pressed while a diff loads no longer acts on another MR.**
  In the diff, with `K`, `Y`, `a`, `A`, `M`, `:title`, `:copy` or a comment: it says `!42 is still loading` instead.
- **`:approve` and `:publish` no longer act on a diff that is not on screen.**
  On the queue of a screen that shows one page at a time: they ask you to open the MR first.
- **A comment the forge refused no longer comes back on another MR.**
  In the diff, when the next MR was already loading: its text waits for the box to open again on its line.
- **`enter` on the cover of an MR opens that MR, even when the queue moved under it.**
  On the page `i` opens in the queue.
- **`[m` right after `]m` shows the MR you came from again.**
  In the diff: with the next MR still loading, revu went on to it.
- **`esc` while the MR you started revu on still loads shows the queue again.**
  On `revu 42`: the keys went to a row of a queue that was not on screen.

## 0.22.0 - 2026-12-23

### New

- **`⌘K` finds merged and closed MRs too.**
  In the search, on GitLab and GitHub: they show below the queue's matches, marked `(merged)` or `(closed)`.
  Type three characters of a title, or a number like `!42`, then press `enter` on one to open it.
- **Comments carry a level: must fix, should fix or nit.**
  In the diff, the threads and the list of `P`, on drafts and published comments; `K` gives one to each finding.
  Start a comment with `must fix:`, `should fix:` or `nit:`; `P` lists the most serious first, and `!` marks a line with a must fix.
- **A finding of the quick review reads in parts: the problem, why, the fix.**
  In the drafts `K` writes, on GitLab and GitHub; a short example follows when it helps.
  Press `K`, then `P`: the list is wider and shows the problem of each finding, so you see what to open.
- **Open a merged or closed MR to read its diff and comments.**
  In `:go`, on GitLab and GitHub: its header says `merged` or `closed`, you can still comment, and approving and merging are off.
  Type `:go !42` for any MR of your checkout's project, or paste a link: `:go https://gitlab.com/acme/widgets/-/merge_requests/42`.
- **The quick review checks the MR against what it was supposed to do.**
  With `K`, on GitLab and GitHub, when the MR closes an issue or its description names a plan or spec file.
  Press `K`: gaps are drafts on their lines, and the draft on the MR lists the others under `Against the spec`.
- **`A` and `M` say why when the forge would refuse them.**
  In the diff, and `M` in the queue too, on GitLab and GitHub.
  The key says why and asks nothing; the `?` help and the `ctrl-k` palette leave it out.
- **Merge your MR from the queue.**
  In the queue, on GitLab and GitHub: your MR the forge would merge now carries a green `M` on its row.
  Press `M` on the row: revu reads the MR again, then asks as it does in the diff, or says why it cannot merge.
- **Usage counts say which screen each action ran on, and count wheel scrolling.**
  In `revu usage`, with `[usage] enabled = true`.
  MOST USED shows the screens next to each action, like `diff 40 · queue 2`, and `--json` gives them under `places`; a wheel notch counts as `scroll`.
- **Type to find a reaction, with no `/` first.**
  In the reaction picker, on GitLab among every emoji and on GitHub among its eight.
  Press `+` then type a name, like `rocket` or `+1`, and `enter`; `←` `→` move, and digits no longer pick, nor `h` `l` move.

### Fixed

- **The highlight in the `ctrl-k` palette stays on the MR or the command you picked when revu refreshes.**
  In the MR search and after `:`, where a refresh could put another one under the highlight before you press `enter`.
- **The `ctrl-k` search scrolls on a short terminal.**
  In the list of MRs and of sessions: it follows the highlight, and `↓ 3 more` says how many are below.
- **The list of drafts to publish scrolls when it is longer than the screen.**
  In the list of `P`: the selected draft, the approve tick and `enter publish` stay in sight, and `↓ 6 more` says how many drafts are below.
- **A bare number is refused when your checkout is on another host than the one revu asks.**
  On `revu 42`, `show`, `approve` and every command that takes an MR, with `42`, `!42` or no argument.
  Name the MR in full, as `group/project!42`, or drop `--host` and `GITLAB_HOST`.
- **A link to another host is refused instead of naming an MR of the same number here.**
  On `revu <link>`, `show`, `approve`, `publish` and every command that takes an MR.
  It says which host the link is on, and `--host` asks that one.
- **A push no longer moves the cursor from one of your drafts to another, or crashes the thread pane.**
  In the thread pane, and under the diff's lines in zen or a narrow window.
  The cursor stays on its draft when lines, hunks or files come and go; the pane closes once its file left the diff.
- **`M` right after you resolve the last thread or approve no longer says the MR cannot merge.**
  In the diff and the queue, on GitLab and GitHub.
  It shows `checking !42…` while the forge catches up, then the question opens by itself.
- **The approvals show a total only when some are missing and the forge says how many.**
  In the diff's header and the cover `i`: `1 of 2 approvals` while one is missing, `2 approvals` once none is.
  On GitHub, which never says how many are missing, it reads `1 approval, more needed`.
- **A thread on unchanged code the diff does not show no longer reads `outdated`.**
  On the file row, in the thread pane and on the cover, on GitLab and GitHub.
  It reads `outside the diff`; `outdated` now means the code changed, a narrow row shows the total like `2 off the diff`, and `→` still opens both.
- **A pull request with changes requested shows an approval as missing once open, as the queue does.**
  In the diff's header and the cover `i`, on GitHub, unless it is merged or closed, or GitHub would merge it.
  Until then, one your ready command names from outside your lists shows in Ready, where a single approval used to hide it.
- **A pull request short of approvals no longer says how many it needs, as GitHub never tells.**
  On `M` and `revu merge`, on GitHub: it reads `it needs more approvals`.
- **`revu diff --json` prints JSON instead of the coloured diff.**
  On the command line, on GitLab and GitHub.
  It holds the MR, its files and how each changed, then every line of their hunks with its old and new number.
- **`--json` no longer crashes when the program reading it stops early.**
  On `revu diff`, `show`, `list`, `usage` and `news`, as in `revu show --json | head -1`.
- **A jump no longer lands its line on the last row, with the comments under it off the screen.**
  In the diff, on `]n`, `]c`, `]f`, `n`, `gg`, a search and a thread opened from a list.
  The line lands a third down, higher under a long thread, and the view stays put when both already show.
- **An outdated thread shows whether it is resolved.**
  In the thread pane, an outdated thread reads `resolved` or `unresolved` like any other, and a folded resolved one says how many notes it hides.
- **Interactive Claude Code sessions no longer fill the log with a warning at every poll.**
  In `revu.log`, which kept rolling over and lost the warnings that matter.
- **The queue shows as soon as its MRs are known, and their sizes fill in after.**
  In the queue and `revu list`, on GitLab.
  A size is counted once per push and kept, so a slow GitLab no longer holds the queue back or leaves every row without one.

## 0.21.1 - 2026-12-10

### New

- **A comment on a whole file sits on that file's row instead of on the MR.**
  In the diff, on GitLab and GitHub; a file the diff no longer has keeps it on the MR.
  The file row reads `1 on the file`: press `enter` or `→` on it to open the thread, and `]n` stops there.

## 0.21.0 - 2026-12-10

### New

- **Your name stands out where a comment mentions you.**
  In the thread pane, the threads under the diff and the description on the cover.
  Nothing to set: `@` and your username show in the accent colour, bold, except inside code or a link.
- **revu runs on Linux.**
  On x86_64 and arm64, with tokens in the Secret Service, links through `xdg-open`, copies through `wl-copy`, `xclip` or `xsel`.
  Install with `brew install vmeyet/tap/revu` or cargo; on a server with no keyring, set `GITLAB_TOKEN` or `GITHUB_TOKEN`.
- **`P` sends your drafts on a worktree to its branch's agent session.**
  On `revu local`, with `[agent] enabled = true` and Claude Code as the agent.
  Press `P` or type `:send`: each comment goes with its file, line and quoted code, and the drafts are gone once sent.
- **Comment on the lines of a worktree's diff, as drafts revu keeps.**
  On `revu local`, in the diff of a worktree, inline and side by side.
  Press `c` on a line, or `V` then `c` on a range, then `enter`; `e` and `d` on the draft edit and delete it.
- **`?` on the queue explains the marks its rows carry.**
  In the queue, and on `revu local`'s worktrees.
  Press `?` on the queue: MARKS, under the keys, lists the marks it shows now; `docs/reference/marks.md` lists them all.
- **The status row says what the marks of the row under the cursor mean.**
  In the queue, and on `revu local`'s worktrees, in place of the host and your name.
  Move the cursor to a row with marks to read `✗ pipeline failed or conflicts · @ someone mentioned you`; a toast or a prompt still comes first.
- **The mouse wheel scrolls any overlay.**
  In help, the description, the news page, the palette, publish and share.
  Use the wheel or the trackpad as you would the arrows: a page moves three rows a notch, a list one row.
- **`M` hands the wait to the forge: your MR merges on its own once its pipeline passes.**
  In the review of your own open MR while its pipeline runs; the header then shows `auto-merge on`.
  Press `M`, then `y` to set auto-merge; press `M` again on that MR to cancel it.
- **People can read by their name instead of their handle.**
  In threads, the queue, the review header and the cover; what you type or copy keeps the handle, and your notes read `you`.
  Set `[display] people = "name"`, or `"first-name"`, which shows the full name when two people there share a first name.

### Fixed

- **An MR of a host you are no longer logged in to says so, instead of opening the main host's MR of the same name.**
  In the queue and the ready command's rows of another host: opening one tells you to run `revu login <host>`.
- **A thread's link on GitHub opens the page at that comment, not at the top of the pull request.**
  In the thread pane and on a thread row of the diff, with `o` and `y`.
- **A held key no longer keeps moving the cursor after you let it go.**
  In every pane, on a large review or a long queue.
- **A ready or share command that leaves a program running in the background no longer makes revu wait for it.**
  In the queue's ready source and in share, `Y`.
- **An agent's git or `claude` call that leaves a program running no longer holds back the next session on that MR.**
  In the agent session of an MR or a worktree, `a`.
- **An error printed by a program revu runs no longer reaches the terminal with its escape sequences.**
  In the toasts of the ready and share commands, the agent, `revu local` and TypeSafe.
- **A `[review] fold` glob that does not read stops revu at start, naming the config file, instead of being ignored.**
  In `config.toml`, under `[review]`.
- **A GitHub queue revu cannot read says so, instead of showing fewer pull requests.**
  In the queue, on github.com.
- **A pull request that asks a team for review shows in the queue again.**
  In the queue, on github.com.
- **revu no longer starts a second agent session when it cannot read Claude Code's list of sessions.**
  In the agent session of an MR or a worktree, `a`.
- **A thread full of screenshots no longer freezes keys or fills memory.**
  In the thread pane: each picture shrinks to the size it shows at, and a few load at once.
- **An agent session on someone else's MR leaves out the branch's Claude settings and MCP servers.**
  With Claude Code as the agent, when a session starts or comes back, and on `revu local` in the worktree revu added for it.
- **revu opens and prints as links only `http` and `https` addresses.**
  Everywhere a link opens or is clickable: a `file:` or app link from the forge stays plain text.
- **`revu update` builds the commit it checked, with the library versions its `Cargo.lock` pins.**
  On a revu installed with cargo.

## 0.20.0 - 2026-12-04

### New

- **`K` has the agent review an MR first, its findings written as your drafts.**
  In the queue and in an MR, with `[agent] enabled = true` and Claude Code as the agent; nothing is published until you press `P`.
  Press `K` or type `:review`; the row shows `✎` while it runs, and `[agent.review]` sets its model and prompt.
- **`/` goes to a file and line you paste, and selects a range of lines.**
  In the diff of an MR, of one commit, and of `revu local`, where a range only moves the cursor since `V` does nothing there.
  Press `/`, paste `charge.rs:70-84`, `charge.rs#L70`, a full path or a sentence holding one, then `enter`; `y` copies the range, and on an MR `c` comments.
- **`:session pick` changes which agent session belongs to an MR or a branch.**
  On an MR and on `revu local`, with `[agent] enabled = true` and Claude Code as the agent.
  Type `:session pick`, choose a session and press `enter`: `a` opens that one from then on.
- **The queue shows what each MR's agent session is doing.**
  In the queue and on `revu local`'s worktrees, with `[agent] enabled = true` and Claude Code as the agent.
  A row with a session shows `?` when it waits on you, `»` while it works, `○` once done and `◌` once stopped.
- **The queue hides MRs with no activity for a week.**
  In the queue of a forge; pinned MRs, TO REVIEW and READY always show, and the title says `≤7d` and how many it hides.
  Press `s` to show them, again to hide them; `[queue] cutoff_days` changes the week.
- **Every project at once groups each section by project.**
  In the queue with every project shown, outside a checkout or after `*`.
  Each project gets a header like `▾ acme/widgets · 2`; `zc` on an MR folds its project, and again folds the section.

### Fixed

- **A control character written as an HTML entity, like `&#27;` or `&#x202E;`, no longer reaches the terminal or the clipboard.**
  In comments, the MR description and Markdown files shown as prose, `v`.
- **A mermaid block in a comment or a description draws as a diagram, not as its source.**
  In the threads of an MR and in its description, `i`.
  A diagram too slow to lay out in a quarter of a second stays as its source, so a large one no longer freezes revu.
- **A large mermaid diagram no longer freezes revu.**
  In a Markdown file shown as prose, `v`.
  A diagram too slow to lay out in a quarter of a second stays as its source.
- **A suggestion on a range of lines replaces those lines, not the ones below them.**
  In the diff of an MR, inline and side by side, with `V` then `s`, and on GitHub with `S` too.
  Removed lines are left out; a toast says why `s` cannot replace a selection, or why `S` on GitHub refuses, as when the lines changed.
- **`S` no longer replaces the wrong lines after a push.**
  In the threads of a GitHub PR, when someone pushed since revu read the thread.
  Nothing is committed and a toast says the branch moved: press `S` again once the MR is refreshed.
- **Applying a suggestion keeps the line endings of the file.**
  On GitHub, with `S`, which turned every CRLF of the file into LF.
  The new lines end as the last line they replace, and deleting the only line of a file leaves it empty.
- **A selection stays on its lines when the diff changes around it.**
  In the diff of an MR and of one commit: after a refresh, `=`, `W` or a fold, it could cover other lines.
  The selection goes when one of its ends is hidden, when a push changes the MR, or when a new target changes its file's diff.
- **`esc` while typing a search goes back to the line you started on.**
  In the diff, when the search had opened a folded file or hunk above that line.
- **A search folds again what it opened on the way to its match.**
  In the diff, as you type after `/`: only the file and hunk of the match under the cursor stay open.
  `esc`, or deleting what you typed, folds that one again too; `enter` keeps it open.
- **`enter` on a search shows the threads of the line it lands on.**
  In the diff with the thread pane open, which kept showing the threads of the line before.
- **The outdated threads of a renamed file open under its new name.**
  In the diff of an MR: one at the old path opened an empty pane or nothing, and the file's row left it out.
  The file tree also counts the unresolved threads on the removed lines of a renamed file.
- **A suggestion on a renamed file shows the lines it replaces when the diff no longer pairs the two paths.**
  In the threads of a GitLab MR, after a push that adds a file at the old path: it could show that file's lines.
- **`:view` with a path opens the file there, not the one renamed from it.**
  On `revu local` with uncommitted work shown, when a new untracked file has the old path of a renamed one.
- **A file that starts folded stays open once you open it.**
  In the diff of an MR and on `revu local`, for the files the `fold` setting names.
  They folded again when you reopened the MR, or after a push.

### Removed

- **`s` no longer cycles the sort order of the queue.**
  In the queue and on `revu local`: rows keep the forge's order, newest activity first, and with Jev on the most urgent come first.
  A `sort_queue` binding under `[keys.bind]` is warned and left out.
- **`K` is no longer free for your own binding: it is revu's quick review.**
  In `[keys.bind]`: a binding on `K` now stops revu at load with "already revu's `K`".
  Move it to another key.

## 0.19.0 - 2026-12-02

### New

- **Who approved an MR, by name.**
  In the header of an open MR, `1 of 2 approvals · lea ✓`, and on its cover, reviewer or not.
  Open an MR, or press `i` for its cover; a header row too narrow for every name keeps the count alone.
- **The commits of an MR, in the order they were made, each with its whole message.**
  In an open MR, on GitLab and GitHub, in the right pane.
  Press `L` or run `:commits`, walk them with `j` `k`, scroll a long message with `^d` `^u`, and `esc` closes the pane.
- **The diff of one commit of an MR, read in place of the MR's diff.**
  In the commit pane of an open MR, on GitLab and GitHub: the header shows the commit's title and description, and its diff is read-only.
  Press `enter` on a commit and read it like the MR's diff; `esc` goes back to the MR where you left it.
- **The thread pane's title starts with the MR's number, `!42` or `#42`, when the pane is a page of its own.**
  In a window under 120 columns and in a zen column too short for the diff: no diff shows there to name the MR.
  Open a thread in the pane, with `enter` on the MR's own threads or `T` for every thread.

### Fixed

- **`^f` and `^b` no longer skip the rows the header hides.**
  In the diff of every MR: a full page is the rows drawn under the header.
- **`esc` and `x` close the file tree on `revu local`.**
  In the tree of a worktree's diff, where `esc` and `x` did nothing.
- **`a` opens a stopped session again when its worktree folder is gone, as after `claude stop`.**
  On an MR with `[agent]` on: revu adds the worktree back and resumes the session there.
  When the folder cannot come back where it was, a new session starts, and the toast says which.
- **A stopped session whose folder is gone is no longer offered in the list of sessions to pick.**
  In the list `a` shows when several sessions could be the MR's.
- **The toast for a branch that is not on origin no longer says only "a fork".**
  When `a` starts a session on a merged MR whose branch was deleted: it names both cases.

## 0.18.0 - 2026-12-01

### New

- **Mermaid block and architecture diagrams draw as text instead of showing their source.**
  In comments and in a Markdown file shown as prose.
  Write a `block-beta` or `architecture-beta` diagram in a `mermaid` code block.
- **Bold and italic in Mermaid labels show bold and italic, as Mermaid draws them.**
  In Mermaid diagrams drawn as text, in comments and in a Markdown file shown as prose.
  Write `<b>`, `<strong>`, `<i>` or `<em>` in a label, or `**bold**` and `*italic*` in a Markdown string label.

### Fixed

- **Mermaid diagrams drawn as text keep edges on the sides they name and find room for their labels.**
  In comments and in a Markdown file shown as prose; a sequence diagram's messages show tags like `<b>` as written, as Mermaid does.

## 0.17.0 - 2026-11-27

### Fixed

- **Text from the forge can no longer hide characters or send escape sequences to your terminal.**
  In titles, comments, names, branches, file paths and the forge's errors, on screen, in `revu show` and `revu diff`, and in what you copy.
- **A hidden character in the code under review shows as a marker like `⟨U+202E⟩` instead of vanishing.**
  In diffs, files at a commit, suggestions and `revu local`, in the warning colour, and in what you copy, so a trojan-source trick cannot hide.
- **Mermaid diagrams drawn as text read cleaner: flowchart, sequence, state, class and ER, their labels without HTML tags.**
  In a Markdown file shown as prose.

### Removed

- **Pie, gantt, mindmap, timeline and the other Mermaid kinds show as their source.**
  In a Markdown file shown as prose, until mrk draws them as text.

## 0.16.0 - 2026-11-23

### New

- **`:local` and `:forge` switch between your worktrees and the forge without leaving revu.**
  In the palette: `:local` on the forge's queue, `:forge` on `revu local`.
  Type `:local` to review the worktrees of the checkout revu runs in, and `:forge` to go back to your queue.
- **The `ctrl-k` finder also lists the other space.**
  On the forge after your MRs: the worktrees of the checkout, marked `local`; on `revu local`: your last queue, marked `forge`.
  Pick one: revu switches space and opens it.
- **`e` gives your MR a new title.**
  In the queue, on your own open MRs; `:title` does the same for the MR under the cursor.
  Press `e`: the palette opens on `:title` and the current title, edit it and press `enter`.
- **Clicking the notification brings you back to revu.**
  For the macOS notification of an MR that lands in TO REVIEW, once `terminal-notifier` is installed: `brew install terminal-notifier`.
  Click it: your terminal comes in front and, in tmux, revu's session, window and pane are selected.
- **`revu show --json` says whether the forge would merge the MR.**
  In the `mr` object, as `merge_verdict`, with the rules of the project applied.
  Read `mergeable`, `checking`, `unknown` when the forge did not say, or a blocker: `conflicts`, `behind`, `pipeline_not_passed`, `pipeline_running`, `not_approved`, `changes_requested`, `unresolved_threads`, `draft`, `not_open`, `not_allowed`, `blocked`.

### Fixed

- **Merging asks the forge whether the MR can merge, and no longer guesses it.**
  On `M` and `revu merge`, where revu refused an MR with no approval even when its project asked for none.
  A rule of the project that blocks it is named before the question: unresolved threads, a branch behind its target, no right to merge.

## 0.15.0 - 2026-11-18

### New

- **`e` edits a comment you published.**
  In the thread pane and on a thread row of the diff, on your own comments and review summaries.
  Press `e`: the box opens with the comment's text, `enter` publishes the edit at once and `esc` changes nothing.
- **`d` deletes a comment you published, after a `y`.**
  In the thread pane and on a thread row of the diff; a first comment with replies and a GitHub review summary stay.
  Press `d` on your comment: the question quotes it, `y` deletes it for everyone and any other key cancels.
- **`zt` and `zb` scroll the diff so the cursor line sits at the top or the bottom.**
  In the diff, as in vim; the sticky file and hunk headers stay above the line.
  Press `zt` or `zb`, or bind `line_to_top` and `line_to_bottom` under `[keys.bind]`.
- **A new comment is written in the diff, under its line, beside the right pane too.**
  In the diff of an MR at any width, as zen and a narrow window already did; side by side still writes in the pane.
  Press `c`, `C` or `s` on a line: the box opens under it, and the pane stays as it was.
- **The search line of `ctrl-k` and `:` has a cursor: go back in what you typed and fix it there.**
  In the palette, on MRs, commands and sessions; `tab` and the grey suggestion wait until the cursor is back at the end.
  Press `←` `→` to move by character, `⌥←` `⌥→` by word, `ctrl-a` `ctrl-e` to the ends; `⌥⌫` deletes a word, `ctrl-u` the line's start.
- **`ctrl-u` and `ctrl-k` delete to the start and the end of the line in the comment box and the share note.**
  In the box of `c`, `r`, `e` and `s`, and in the note of `Y` and `:share`.
  Press `ctrl-u` to delete what is before the cursor on its line, `ctrl-k` what is after it.

### Fixed

- **An MR the host does not have says which host was asked, why, and how to ask another.**
  In `revu <ref>` and every command that takes an MR, where it printed a bare `HTTP 404`.
  Pass `--host <host>` when the MR lives on another forge than the one of the checkout.
- **Your own comments, approvals and MRs are yours again after a rename on the forge, and on every host of the queue.**
  On `e`, `d`, the `you` label, the approval mark and `is:mine`, where the name `revu login` saved decided for every host.
  The host's answer now wins and is saved to the config under `[hosts."<host>"]`; names are compared without case.
- **`ctrl-a`, `ctrl-e`, `home` and `end` stay on the cursor's line in the comment box and the share note.**
  In a text of several lines, where they went to the start and the end of the whole text.
- **The cursor of a box steps over an emoji or an accented letter made of several characters as one.**
  In the comment box and the share note.
- **The share note takes the editing keys of the comment box: `⌥←` `⌥→` by word, `⌥⌫` deletes a word, `↑` `↓` between lines.**
  In the note box of `Y` and `:share`.

## 0.14.0 - 2026-11-06

### New

- **`a` opens the agent session of a branch in `revu local`.**
  On the worktree screen and in a worktree's diff, with `[agent] enabled = true`.
  Press `a` or type `:session`: the session started in that worktree opens, else a new one starts there.
- **The queue shows where someone mentioned you, and takes you there.**
  On GitLab: `@` ends a mentioned MR's row, and MENTIONS lists the mentioned MRs no other section shows.
  `enter` opens the MR on the thread that mentions you; `x`, a reply or a resolve there marks it done.

### Fixed

- **An MR title or a branch name can no longer run a command when its agent session opens in tmux.**
  With `[agent] enabled = true`, on `a` or `:session` inside tmux.
- **A new Claude Code session reads the MR title, author and branches as data, never as instructions.**
  In the first message of a session `a` starts: those fields sit in tags, escaped, and a title is cut to 80 characters.

## 0.13.0 - 2026-11-06

### New

- **`revu local` reads your own branch's diff, with no forge and no token.**
  In the current worktree, logged out too, in zen; it never fetches and never writes to the repo.
  Run `revu local [target]`, press `B` to compare against another branch and `I` to show uncommitted work.

- **The worktree screen lists every worktree of the repo beside the diff of the selected one.**
  In `revu local`, after `esc`: `HERE`, `AHEAD` and `NOTHING AHEAD`, newest first, with `●` on uncommitted work.
  Move with `j` `k`; the diff follows the cursor, looks again every 2 seconds and on terminal focus, and rebuilds only when its head moved.

### Fixed

- **The cursor stays on its file when a refresh changes the list of files.**
  In the diff of any MR or worktree.

## 0.12.0 - 2026-11-04

### New

- **`a` opens the agent session: it was `a g`.**
  In the queue, the diff and every right pane.
  Press `a` alone: a `g` typed out of habit now counts as its own key.

- **`↑` on an empty line brings back the last command, as in pgbg and slack.**
  In the palette, on commands, once the top of the list is highlighted.
  `↑` `↓` walk the commands you ran until you type, `↓` still picks from the list, and `ctrl-p` `ctrl-n` still recall from any line.

- **A file or hunk that is not an ordinary edit says so: `whitespace`, `formatting` or `rewritten`.**
  In the diff's file and hunk rows and the file tree, whenever the row has room for the word.
  Nothing to do: no label means an ordinary edit, and a label describes the text, not whether the change is safe.

- **A changed line is compared with the line most like it, not the one at the same place.**
  In the diff; a block past 50 lines compares lines at the same place, and a file over 2000 lines stays plain.
  Nothing to do: a line added or removed keeps the marks on the others, and a one-line change marks once both lines share a word.

- **A changed line marks the code that changed, not what is stuck to it.**
  In the diff, where more small edits now read as one row.
  Nothing to do: `Client::new();` to `Client::with_key(key);` marks `new`, `with_key` and `key`.

- **Bold, italic and struck text in comments read as they do on the forge.**
  In the thread pane, the description, the answer pane and tables.
  Write `**bold**`, `_italic_` or `~~struck~~`; a marker inside a word or a code span stays as written.

- **Bash and Terraform code is coloured.**
  In the diff for `.sh`, `.bash`, `.zsh`, `.tf`, `.tfvars` and `.hcl` files, and in code blocks of comments.
  Tag a code block `bash`, `sh`, `zsh`, `terraform` or `hcl` to colour it.

- **Comments read as full Markdown: headings, lists, quotes, tables and links, wrapped to the pane.**
  In the thread pane, under a diff line, the description and the answer pane; code blocks and suggestions keep the diff's colours.
  Nothing to do: write Markdown as on the forge, and a drag copies the text as it is drawn.

### Fixed

- **`revu merge` and `revu share` ask the same way: on stderr, and `y` or `yes` in any case.**
  In both commands without `--yes`; `revu merge --json` no longer mixes the question into its output.

- **A changed line no longer runs on into blank rows while wrapping and searching.**
  In the diff with `w` on and a `/` search active, for lines ending in uncoloured text.

- **A binding on an action revu does not know no longer stops it at start.**
  In `[keys.bind]`: revu warns, leaves that binding out and loads the rest.

### Removed

- **Palette verbs that only repeated a key: `:open`, `:merge`, `:ready`, `:all`, `:pin`, `:unpin` and `:help`.**
  In the palette: `o`, `M`, `H`, `*`, `b` and `?` stay, each in the pane it works in, so `b` pins from the queue only.

- **Usage hints.**
  With `[usage] enabled = true`: no more `tip:` toasts, and no HINTS in `revu usage`.
  The counts and the rest of the report stay, and an older `usage.jsonl` still loads.

- **The outline.**
  In the review: `O`, `:outline` and the call tree of the changed symbols.
  An `outline` left in `[keys.bind]` gets a warning, and the rest of the config loads.

- **Ask Claude.**
  In the review and on the command line: `a a`, `a h`, `:ask`, the answer pane, `revu ai ask` and `[ai.anthropic]`, which now only warns in the config.
  An agent session asks about the MR instead; a key you stored stays in the keychain until `security delete-generic-password -s revu -a anthropic`.

- **`revu tui`.**
  On the command line: `revu` opens the review screen, and `revu 42` opens it on one MR.

- **`revu ai login --from-slack-tui` and the offer to reuse slack-tui's key.**
  In `revu ai login typesafe`: paste the key, or pipe it with `--token -`.

- **The settings `inline_max_words` and `inline_min_same`.**
  In `[review]`: a config that holds them gets a warning.
  A pair of lines still reads as one row at 2 changed words and 60% kept.

- **Old names in the config.**
  `split` in `[keys.bind]` no longer binds `side_by_side`, and `[ai] enabled`, `provider` and `model` no longer say where they moved.

- **The `prose` cargo feature.**
  When you build revu: the Markdown view is always in.

## 0.11.0 - 2026-10-29

### New

- **The pane closes once a new comment is written from the diff.**
  In the diff, for a comment opened with `c`, `C` or `s`, saved with `enter` or posted with `⌘enter`.
  Go on reading the code; a reply, or a comment written in the pane, keeps the pane open.

### Fixed

- **The reply box sits under the thread it answers.**
  In the thread pane and `T`, the box opens after the last note of that thread instead of at the bottom.

- **A link in a comment shows as its text, and clicks through.**
  In the thread pane and under a diff line, a markdown link reads as its text in the link colour, not as markdown.

- **A new session starts when the worktree of its branch was deleted.**
  In `a g` and `:session`, revu prunes the deleted worktree and adds a new one on the branch.
  A program set to run in a missing folder now names that folder instead of saying the program is not found.

- **The screen is drawn again after the editor or another program closes.**
  After `E` in the thread pane, `ctrl-o` in the compose box, the `^v` viewer or an agent session.
  revu no longer comes back to a blank screen until the next key.

- **A paste arrives whole.**
  In the compose box, the share note, the `ctrl-k` palette, the queue filter and the diff search.
  A pasted newline stays text instead of pressing `enter`, and a one-line box joins the lines.

- **The palette keeps its footer on a short terminal.**
  In the `ctrl-k` palette, the list loses its last rows first.

## 0.10.2 - 2026-10-26

### Fixed

- **`n` moves on from a match on a changed line.**
  In the diff, side by side or with a short change read inline, and while `<` or `>` shows one side.
  After `/`, `n` no longer stays on a row whose new side holds the match, and a search skips the side a peek hides.

- **Connections to GitLab and GitHub refuse certificates that are no longer trusted.**
  In every request revu sends to a forge.

## 0.10.1 - 2026-10-16

### Fixed

- **The queue refreshes even when GitLab is slow to count changed lines.**
  In the queue and `revu list`, a row GitLab did not count in time shows no size, and `--json` leaves out its three size fields.
  Open MRs that fail to load leave yours shown with a warning, and a queue that fails is titled `not refreshed` until `r` works.

## 0.10.0 - 2026-10-16

### Fixed

- **Failures revu works around now show in the log.**
  A cache write that failed, a host left out of the queue or an unreadable key leaves a warning.
  Read `revu.log` in the cache folder when something looks off.

- **A token from the environment goes only to the host it names.**
  With `GITLAB_TOKEN`, `GITHUB_TOKEN` or `GH_TOKEN` set: it goes to `--host`, else `GITLAB_HOST`, else gitlab.com or github.com, and every other host uses its keychain token.
  `host` in the config no longer gets it; set `GITLAB_HOST` to that host as well, or run `revu login <host>`.

- **`revu login` takes an IPv6 host.**
  A host such as `[fd00::1]:8443` now stores its token in the keychain.

- **A host written with capitals is asked once.**
  When `host` in the config differs from the host in use only by case, the queue no longer fetches it twice.

- **A cache file revu cannot read is kept, not deleted.**
  Pins, queue settings or review state this version cannot read move aside to `<file>.unreadable` in the cache folder.
  Rename it back to restore it with a version that reads it; revu drops it after 30 days.

- **The log stays small in a long session.**
  `revu.log` rolls over to `revu.log.1` whenever it passes 2 MB, not only at startup, so a warning repeated at every poll cannot fill the disk.

- **Steadier internals.**
  revu's code got a cleanup for safety and speed: errors are logged, tokens stay on their host, and caches survive upgrades.

## 0.9.0 - 2026-10-15

### New

- **A binding on an action revu removed only warns.**
  In `[keys.bind]`: revu starts, says which action it skipped, and loads your other keys.
  Delete that line to stop the warning.

- **Mark a file viewed and move on in one key.**
  In the diff and zen, on a thread row, and as `viewed` in the phone's tap bar.
  `m` marks the file viewed and jumps to the first change of the next file not viewed; `zv` still stays put.

- **Jump between threads with `n` and `N`.**
  In the diff and zen, while no search is on.
  `n` and `N` do what `]n` and `[n` do; with a search on, they still step through its matches.

- **Share to the same place again.**
  In the list `Y` opens when you have several places to share to, on each host apart.
  It opens on the place you last shared to, so `Y` then `enter` repeats it; `1` to `9` pick one directly.

### Fixed

- **The reaction picker fits a phone.**
  After `+` on a narrow screen, such as a phone: the key hint goes first, then the choices wrap onto more rows.
  Every choice stays on screen and its digit still picks it.

- **The news page marks a new version `● new for you`.**
  On the page `:news` opens, beside each version that came after the one you last ran.

- **Paging down at the end of a Markdown file no longer stops revu.**
  In the prose view (`v`), after `G`, with `^f` or PgDn.

- **A letter pressed with ctrl no longer does what the letter alone does.**
  Everywhere outside a text box: `^t` no longer closes the file tree, `^r` no longer replies, `^j` no longer moves.
  Only the ctrl keys the help lists act: `^d` `^u` `^f` `^b` `^k` `^v` and `^c`.

- **The file tree, the outline and the pipeline page like the other panes.**
  In the right pane: `^f` and `^b` move a full page there too, and `x` closes the file tree.

- **`[keys.bind]` no longer takes the arrow keys from revu.**
  In `config.toml`: revu stops at start and names the key, as it does for any key already taken.

- **`revu usage` counts what each key did.**
  In `revu usage`: a key that does nothing, like `c` in prose, no longer counts; `enter` in the thread pane counts as what it did.

- **`revu usage` lists every action it counts, in one order.**
  Under NEVER USED and RARELY USED: `b`, `:ready`, `:pin` and the other commands now show when unused.
  Actions follow the order of the keys reference, and commands the order of the palette.

- **Your own keys work on the cover page.**
  On the MR cover page, `i`: a key from `[keys.bind]` does what its action does there, as in every other pane.

- **Your own keys work on the news page too.**
  On the page `:news` opens: a key from `[keys.bind]` closes or scrolls it like its default key.

- **A second key pressed with ctrl no longer finishes a two-key sequence.**
  After `z`, `[`, `]`, `a` or `'`: `z` then `^a` does nothing, as `^a` alone does.

- **A second host that misses one refresh keeps its MRs.**
  In the queue across several hosts, such as a GitLab behind a VPN: its last rows stay, and a toast names it.
  Once it answers again, no notification comes for an MR you already had.

- **Pins and the queue layout are never lost.**
  In the queue, when you press `b` twice quickly, or run revu on a desktop and a phone at once.
  Each revu keeps the other's pins, sort order and folded sections.

- **A slow MR you left no longer spoils the next one.**
  When an MR is slow to open and you open another: its late error no longer shows, marks you offline or blocks the new one.

- **GitHub's secondary rate limit is waited out.**
  On GitHub, when it asks revu to slow down while requests are left.
  A short wait passes on its own; a long one says `rate limited until 14:05`, and refreshing comes back then.

### Removed

- **Grouping the queue by author, `S`.**
  In the queue: `s` still sorts by author, which keeps one author's MRs together.

- **Folding the MR header with `zh`, and every file with `zM` and `zR`.**
  In the diff: `za`, `zo` and `zc` still fold one file; in the prose view `zR` and `zM` still show and fold the unchanged blocks.

- **Jumping thread by thread with `J` and `K`.**
  In the thread pane and the list of every thread: `j` and `k` walk the notes.

- **The ready-made questions to Claude: `a e`, `a r`, `a s`, `a t` and `a c`.**
  In the diff and the thread pane: `a a` or `:ask` asks the same in your own words.

- **The jumps `]N` `[N`, `]f` `[f` and `]r` `[r`.**
  In the diff and the queue: `]n` `[n` still jump between open threads, `T` lists every thread, and `]m` `[m` change MR.

- **Finding a file of the open MR with `^k` then `/`.**
  In the search box: `t` opens the file tree, and `/` in the diff finds a path too.

## 0.8.0 - 2026-10-14

### New

- **Your most used reactions come first.**
  In the reaction picker, on each host apart, with GitLab emoji you found by name among them.
  `+` lists the three you give most, then the usual eight.

- **Copy a link to the device in your hand.**
  Over ssh or mosh, and inside tmux with `set-clipboard on`.
  `y` copies the link of the MR, line, thread or job, and every copy reaches your terminal's clipboard.

- **Copy the first link of a thread.**
  In the thread pane and on a thread row of the diff.
  `U` copies what `u` opens, or the thread's first picture when it has no link.

- **Copy a link from the command line.**
  In the queue and in the diff.
  `:copy` copies the link `:open` would show in the browser.

- **Review from a phone, one page at a time.**
  In a window under 70 columns: the queue, the diff and the right pane each take the whole screen.
  `enter` opens the diff, `h` goes back a page, and `[tui] layout = "compact"` forces it at any width.

- **A diff that fits a phone.**
  In the compact layout: long lines wrap, only the sign shows, and the title tells the cursor's line.
  `w` cuts long lines again, and a long file path keeps its folder and its name.

- **More rows for the page when the keyboard is up.**
  In the compact layout under 20 rows: the status row and the MR header hide.
  A question, the search and the queue filter keep their row, and a toast shows on the bottom row.

- **Tap a label instead of typing a key.**
  In the compact layout, on the bottom row: the main actions of the page, and `more` for every command.
  Tap a label to press its key, and set `[tui] tap_bar = false` to hide the row.

- **A short key list for the page you are on.**
  In the compact layout, on the first `?`: the keys of the tap bar.
  `?` again lists every key.

- **Open the search with a comma.**
  In the queue, the diff and the right pane, wherever `ctrl-k` works.
  `,` opens it on MRs, then `/` finds files and `>` runs commands.

- **Open the Claude Code session of an MR.**
  In the queue, the diff and zen, once `[agent] enabled = true` is in the config.
  `a` then `g`, or `:session`, opens it beside the diff in a tmux, Ghostty, iTerm2 or WezTerm split, or starts one on the MR's branch.

### Fixed

- **A screen at rest sends nothing to a slow link.**
  In the compact layout: the queue marks stay lit, and a spinner turns four steps a second.

- **Usage time counts reading, not a screen left open.**
  In the TIME of `revu usage`: a screen stops counting a minute after your last key, click or wheel, or when the terminal loses focus.
  Days counted before keep their actions, and the report leaves out their time and hints.

- **Usage hints fire only where a faster key would have helped.**
  In the diff and the queue, with `[usage] enabled = true`.
  The first three times a hint fires, a toast names the key to try.

- **Usage counts a key by what it did.**
  In `revu usage`: `q`, `esc` or `x` closing a pane counts as `close_pane`, and `enter` on a file or hunk as `fold_toggle`.

- **A config written for a newer revu no longer stops this one.**
  In every command and the TUI: a setting revu does not know is ignored, and a warning names it once at start.
  An old `[ai] enabled` or `provider` now warns and points at `[ai.anthropic]` and `[ai.typesafe]`.

- **Refreshing comes back after a sleep or a dropped VPN.**
  In the queue and an open MR: a request that gets no answer gives up, the status line says offline, and polling tries again.

- **Opening an agent session no longer waits forever.**
  On `a g` and `:session`: a stuck `git fetch`, tmux or terminal is stopped and the toast says which.

- **A draft you deleted or edited is never published as it was.**
  When deleting or editing a draft fails, for example while you are offline.
  The draft comes back as the forge holds it, your new text waits in the box, and `P` waits for `r`.

- **A comment survives an editor that exits with an error.**
  When you write in `$EDITOR` with `E` or `ctrl-o`, and vim quits with `:cq` or after an error.
  The text waits in the comment box, and `enter` saves it.

- **A refused approval no longer reads as a failed publish.**
  On GitLab, when you publish and approve with `P`, `a`, `enter`.
  The comments are published and leave the list, and the warning says why the approval was refused.

- **Notes saved together on a GitHub PR all reach it.**
  On GitHub, when several drafts save at once, as `r` does after you were offline.
  Each draft now waits for the one before it, so none overwrites another.

- **A big MR opens faster.**
  In the diff: folded files are coloured only once unfolded, and an unchanged MR opens without fetching its diff again.

- **An open MR at rest stays quiet.**
  In the thread pane and under lines, where threads are laid out again only when a thread or the age of a note changes.

## 0.7.0 - 2026-10-12

### New

- **See what changed in revu.**
  In the terminal and inside revu.
  `revu news` prints it, `:news` opens it, and `revu update` ends with what is new for you.

- **Read the threads of a line in the diff, under that line.**
  In zen and in a window under 120 columns, one row per thread.
  `enter` on the line unfolds its threads, and `enter` on a thread folds or unfolds that one.

- **Write a comment in the diff, where it will land.**
  In zen and in a window under 120 columns, for a new comment, a reply and an edited draft.
  `c` on a line, `r` on a thread or `e` on your draft opens the box under it.

- **Reply to a thread with the comment key.**
  On a thread, in the thread pane and in the diff.
  `c` replies as `r` does, and still starts a new comment on a line of code.

- **A narrow window gives its whole width to the diff.**
  In a window under 120 columns, with an MR open: the queue hides and one line number shows.
  `h` or `esc` brings the queue back, and `l` or `enter` returns to the diff.

- **Choose the widths where the layout changes.**
  In the config, under `[tui]`.
  `narrow_width` sets where a window counts as narrow, 120 by default, and `wide_width` where three columns fit, 150 by default.

- **Pick and open a row with the mouse.**
  In the queue, the file tree, the outline and the list of every thread.
  Click a row to pick it, and click it again to open it.

## 0.6.0 - 2026-10-06

### New

- **Read a Markdown file as a page, with its changes marked.**
  In the diff, on a Markdown file.
  `v` opens the page, `v` again goes back, and `zR` shows the parts that did not change.

- **See the old page beside the new one.**
  In the Markdown page that `v` opens.
  `D` puts them side by side, and `D` again goes back to one column.

- **Move a full page at a time.**
  In the queue, the diff, the thread pane, the cover and the key list.
  `ctrl-f` goes down and `ctrl-b` goes up, as `PgDn` and `PgUp` do.

### Fixed

- **A signature that only moved between one line and several no longer shows as changed.**
  In the outline that `O` opens.

## 0.5.0 - 2026-10-02

### New

- **Keep an MR on top of the queue.**
  In the queue, under PINNED, until the MR is merged or closed.
  `b` pins or unpins it, and `:pin` and `:unpin` do the same from the diff.

- **Code in comments takes the colours of the diff.**
  In the thread pane, in code blocks and suggestions.
  Name the language at the top of a code block, as on the forge.

### Fixed

- **Scrolling a big MR no longer lags.**
  In the thread pane, the file tree and the pipeline pane.

## 0.4.0 - 2026-10-02

### New

- **See the functions and classes an MR changes, and how they call each other.**
  In the right pane, for TypeScript, JavaScript and Python files.
  `O` or `:outline` opens it, `enter` goes to the code, and `t` switches to a flat list.

## 0.3.0 - 2026-09-30

### New

- **Read only the new code, or only the old code.**
  In the diff.
  `>` shows the code after the change, `>` again the code before, and `<` goes the other way.

## 0.2.0 - 2026-09-30

### New

- **Install revu with Homebrew.**
  On macOS.
  Run `brew install vmeyet/tap/revu`, and `revu update` upgrades it later.

- **One queue for GitLab and GitHub.**
  In the left pane, with every host you logged in to.
  `revu login --from-glab` and `revu login github.com --from-gh` reuse the tokens you already have.

- **The queue keeps to what needs you.**
  In the queue, where stale, approved and unready MRs move to OTHER.
  `[queue.rules] enabled = false` shows them all again.

- **Filter, sort and group the queue.**
  In the queue.
  `/` filters with words like `@nina` or `~infra`, `s` sorts, `S` groups by author, and `*` shows every project.

- **Save a filter as a view.**
  In the queue, from `[queue.views]` in the config.
  `'` then the first letter of a view applies it.

- **Read a diff with folds and syntax colours.**
  In the diff.
  `]c` and `[c` jump between changes, `tab` goes to the next file, and `za` folds.

- **See the old file beside the new one.**
  In the diff.
  `D` switches between inline and side by side.

- **Wrap long lines, hide whitespace changes and show more lines around a change.**
  In the diff.
  `w` wraps, `W` hides whitespace changes, and `=` shows more lines.

- **Find text anywhere in the MR.**
  In the diff, in folded files too.
  `/` searches, then `n` and `N` go to the next and previous match.

- **Comment on a line, a range or with a suggestion.**
  In the diff, as drafts only you can see.
  `c` comments, `V` selects lines first, and `s` suggests a change.

- **Publish every draft as one review.**
  In the diff and the thread pane.
  `P` lists your drafts, then `a` approves with it and `enter` publishes.

- **Post a comment at once, without a draft.**
  In the comment box.
  `⌘enter` posts it, or `ctrl-s` where the terminal keeps `⌘enter`.

- **Read and answer threads beside the code.**
  In the right pane, from a line with a mark.
  `enter` opens the threads, `r` replies and `R` resolves.

- **Walk the threads of an MR.**
  In the diff and the right pane.
  `]n` and `[n` jump between open threads, `T` lists every thread, and `m` keeps yours.

- **React to a comment.**
  In the thread pane, and in the diff on a line with a thread.
  `+` opens the reactions, then `1` to `8` picks one.

- **Apply a suggestion.**
  In the thread pane, on a comment that holds a suggestion.
  `S` applies it after a `y`.

- **Approve, merge, and mark your MR draft or ready.**
  In the diff, and from the shell.
  `A` approves, `M` merges yours, `H` switches draft and ready, like `revu approve`, `revu merge` and `revu ready`.

- **See an MR at a glance on its cover page.**
  Over the queue or the diff.
  `i` opens the description, the checks, the reviewers and the open threads.

- **See the pipeline and its failed jobs.**
  In the right pane.
  `p` opens it, and `o` opens a job in the browser.

- **Browse the files as a tree and mark them viewed.**
  In the right pane and the diff.
  `t` opens the tree, and `zv` marks a file viewed.

- **Zen shows the diff alone.**
  In the diff, and at start with `revu 42`.
  `zz` enters and leaves it, and `]m` and `[m` change MR without leaving.

- **Go through the MRs that need you like an inbox.**
  In the queue and the diff.
  `]r` opens the next MR that needs you, and `[r` the previous one.

- **One search for MRs, files and commands.**
  Anywhere in revu.
  `⌘K` or `ctrl-k` opens it, `/` first finds files, and `:` runs a command.

- **Open a file in your own editor.**
  In the diff, at the line under the cursor.
  `ctrl-v` opens it, and `:view old` opens it as it was before the change.

- **Ask Claude about the diff.**
  In the diff and the thread pane, once `[ai.anthropic]` is switched on.
  `a` then `e` explains, `a` then `r` lists risks, and `a` then `s` sums up the MR.

- **Share an MR to a place you choose.**
  In the queue and the diff, through a `[share]` command.
  `Y` or `:share` shows the message first, then `y` sends it.

- **Scroll with the wheel and copy by dragging.**
  In every pane, with the mouse.
  Drag over code or over a comment to copy it.

- **Get a notification when an MR needs your review.**
  On macOS, while revu runs.
  `[notify] enabled = false` turns it off.

- **Add your own keys, or use an AZERTY keyboard.**
  In the config, under `[keys]`.
  `[keys.bind]` adds keys, and `layout = "azerty"` makes `(` and `)` work like `[` and `]`.

- **Pick a theme.**
  Anywhere in revu.
  `:set theme=nord` changes it and saves it.

- **See the keys of the pane you are in.**
  Anywhere in revu.
  `?` shows them, and `?` again shows every key.

- **Review from the shell.**
  In the terminal, for scripts too.
  `revu list`, `revu show`, `revu diff`, `revu comment` and `revu publish` work without the screen, and `--json` prints data.

- **See which keys you use.**
  In the terminal, once `[usage] enabled = true` is in the config.
  `revu usage` prints what you use most and what you never use.

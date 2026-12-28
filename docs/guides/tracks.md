# See what waits on you, track by track

revu shows your plans and your stacked MRs as tracks, and says who moves next on each step.

## On screen

Press `-` in the queue or in a diff: revu opens the track of the MR you were on, on its step.
Press `-` again for all tracks, or type `:tracks` from anywhere.
An MR in no track goes straight to all tracks.

### All tracks

The page has five parts, and one with nothing in it does not show:

1. Your tracks, a card each.
2. `WAITS ON YOU`: the steps you move next, in any track.
3. `CAN START`: the steps of your tracks to hand out.
4. `OTHERS`: the tracks of other people, a line each.
5. `ARCHIVED`: the tracks you [put away](#order-and-archive), one closed line.

A track is [yours](#which-tracks-are-yours) when you wrote its plan or an MR that does a step of it.
Your track shows a block per step, with its letter or its MR under it.

| Block | The step |
|---|---|
| Green `███` | Is merged |
| Amber `▒▒▒` | Waits on you |
| Accent colour `▒▒▒` | Waits on someone else, on a pipeline or on an agent |
| Blue `░░░` | Can start: nobody did, and all it needs is merged |
| Faded `░░░` | Waits for another step to merge |
| Red `░░░` | Is blocked by something no step holds |

A small `▪` is work to do before the track, and `+2` counts its follow-ups.

Once every step is merged, the card says how long it still shows: `finished · 6 days left`.

`WAITS ON YOU` has the most pressing step first.
A step with an MR shows its number, and the status row says why it waits.
On a track of somebody else it names the author of the MR too, from 90 columns when its title keeps enough room.

`OTHERS` says who writes the MRs of each track, the one with the most first, how many steps merged, and what is in the way:

```
  ── OTHERS · 2 ─────────────────────────────────────────────
  Address book tools   omar, nina   3 of 7   2 in review · 1 blocked
  Better reports       omar         4 of 6
```

Under 90 columns the authors are left out.
They read as `[display] people` says in the [config](../reference/config.md).

| Key | Does |
|---|---|
| `j` `k` `g` `G` | Move |
| `enter` on a track, yours or not | Open the track on the first step that waits on you, or on the step you left if it is the last track you opened |
| `enter` on a step | Open its MR when it waits on you, the session of an agent that asks, or its track when it can start |
| `esc` | Back where you came from, one stop at a time |
| `o` `y` on a track | Open its MR in the browser, copy its link: the one that waits on you first, else its first open one, when the card shows its number |
| `y` on a step that can start | Copy its brief, to paste to whoever builds it |
| `a` | Open the [agent session](#the-agents-on-the-steps) on the step |
| `<` `>` on your track | Move it [up or down](#order-and-archive) |
| `x` on a track | [Archive](#order-and-archive) it, or bring it back |
| `r` | Refresh |

A click picks a row, a second click opens it, and the wheel moves the cursor.

### Order and archive

Your tracks that wait on you come first, then the last changed, until you move one with `<` or `>`.
From then on they stay in your order, and none goes up because it waits on you.
A new track comes on top, and the finished ones stay last.
`OTHERS` keeps its own order.
Once revu [forgot](#what-makes-a-track) every track you placed, the order is as before your first move.

Press `x` on a track, yours or not, to archive it.
`ARCHIVED · 2` at the bottom counts these tracks, and `enter` on it opens and closes the list.
There, `enter` opens a track, and `x` brings it back where it was.
An archived track stays there when it gets new MRs, and none of its steps is under `CAN START`.
What you have to do in it, such as a review, still shows under `WAITS ON YOU`.

revu keeps the order and the archive on this machine, with your name for the track.
They too are for the list you are on: `--all` has its own.
On the page of one track, `x` is about [an MR](#mrs-that-may-do-a-step), not the track.

### Your own name and description

Press `e` on a track, on either page, to give it your own name, and `E` for a description in one line.
The commands `:name` and `:describe` do the same, and in a diff opened from a track they are for that track.
Empty the text to go back to what the plan says, or to the title of the first MR.
revu keeps them on this machine, for the list you are on: the plan file never changes, and `--all` has its own.
A stack that later joins a plan brings its name and description along.

### One track

The steps show as a graph, as `git log --graph` shows commits: a lane goes from a step to each one that needs it.
A need listed in a later section draws no lane.

```
  ── STEPS · 4 ─────────────────────────
  ●   A Export job                merged
  │     the plan ticks it
  ├─◐ B Stream the rows            merge
  │ │   !420 · nina · +180 −31 · 1d
  ○ │ C Progress bar           can start
  │ │   no MR yet · frees D
  ○─╯ D Download link          waits B C
        no MR yet
```

`●` is merged, `◐` has an open MR, `○` has none, and `×` is blocked, each in the colour of its block.
At the right edge is who moves the step next, or your move.
`BEFORE` is the work the track starts from, `BESIDE` the MRs no step asks for, and `AFTER` the follow-ups.
`TO CHECK` is what revu could not use in the plan, where the plan and the forge disagree, and the MRs that [may do a step](#mrs-that-may-do-a-step).
It shows seven lines at most, fewer on a short screen, and says under the last step how many are left out.
`revu tracks` lists them all.

The other pane tells the story of the step under the cursor, from the plan: its text, when it is done, and what was decided.
Then come who moves it and why, the steps it needs and frees, and why each MR is there.
On a narrow screen it sits under the steps.

| Key | Does |
|---|---|
| `j` `k` `g` `G` | Move from step to step |
| `space` `^d` `^u` | Scroll the story of the step; the wheel over it too |
| `enter` | Open the diff of the step's MR, merged or not: the one that waits on you first when it has several |
| `esc` | Back where you came from, one stop at a time |
| `-` | All tracks |
| `o` `y` | Open that MR in the browser, copy its link |
| `y` on a step with no MR | Copy its brief |
| `enter` on an MR that may do a step | Put it in that step; again to undo |
| `x` on an MR that may do a step | Refuse it; again to undo |
| `x` on a step | Take out the MR you put there |
| `a` | Open the [agent session](#the-agents-on-the-steps) on the step, else the one of its MR |
| `r` | Refresh |

### Beside a diff

A diff opened from the page of a track keeps that track beside it, where the queue would be.
Its graph follows the MR you read, and each step says who moves it under its name.

| Key | Does |
|---|---|
| `]m` `[m` | Open the next or previous MR of the track |
| `h`, or `esc` | Move the keys from the diff to the track |
| `enter` or `l` on a step | Open its MR in the diff |
| `-`, or `esc` from the track | The page of the track |

Under 120 columns the track shows only while it has the keys, as the queue does.
So it does under 150 when the right pane is open.
Under 70 columns `h` and `esc` go to the page of the track at once.

## On the command line

```sh
revu tracks            # the checkout's project
revu tracks --all      # every project, on every host
revu tracks --cached   # the last queue revu read, with no network
```

It prints your tracks step by step, in [your order](#order-and-archive), and those of others on one line each under `OTHERS`.
The archived ones are only counted, on the last line.
`--json` has the steps of them all.

## What makes a track

A track is a plan file of the repository, or a stack of open MRs.
revu reads the same queue as `revu list`, so an open MR the queue never held is in no track.
revu remembers the MRs of each track: when one leaves the queue, it asks the forge whether it merged.
A merged MR stays in its track and its step is merged; a closed one leaves it.
An MR that merged into the branch of another one, still open, stays in review with that one.
An MR that merged before revu saw it in a track is not there.
revu does not read a merged MR again: write the `Plan:` line of its description before it merges.
An MR that merges a branch which lives on, such as `main` or `release/2`, is in no stack.
revu knows these by name: `main`, `master`, `develop`, `dev`, `next`, `integration`, `qa`, `stage`, `staging`, `stable`, `prod`, `production`.
A `release/` branch counts too when a version follows, as in `release/v2`.

A **stack** is two or more open MRs by one author, where each targets the branch of the one below.
Each MR is a step, and the base comes first.
It stays one track as its MRs merge.

A **plan** is a Markdown file of `docs/plans`, at any depth, with checkboxes under `## Steps`.
revu reads it in the checkout, from the default branch as you last fetched it, and never writes it.
When revu says git does not know the default branch, run `git remote set-head origin --auto`.
In a partial clone, `revu tracks` says how to fetch the plans git has not fetched yet.
It shows when it has an open MR, or one revu saw merge.
A plan you wrote shows too when you committed to it in the last 30 days and it has steps left.
A commit to a plan of somebody else is not enough.
So it does when you accepted or refused an MR there.
It shows on the list of its project only: with `--all`, revu does not see every open MR, so it cannot say what is left.
`[tracks] plans` in the [config](../reference/config.md) names another folder.

A track whose steps are all merged goes to the end of the list, then leaves it after seven days.
One with no MR in the queue and nothing new leaves it after 30 days.
Yours stays if you committed to its plan meanwhile.
A plan comes back with a new MR, or when you commit a new step to it.
revu forgets your name for a track and its place 180 days after its last MR or edit.
For a finished stack, it is 30 days.
An archived track is kept as long as its plan is there or an MR of it is open.
A plan file that moves keeps your name, its place, its merged steps and your answers.
For this, its title, its goal and its steps must read the same, ticked or not, in one file only.
Else revu follows it once its MRs are on the steps of the file at its new place.
An MR you put there yourself does not count for this.

### Which tracks are yours

A track is yours when one of these is true:

- You wrote the first version of its plan, wherever its file was then.
- You wrote an MR that does a step of it, open or merged.

An MR of yours that only mentions the plan of somebody else does not make that plan yours.
The MR shows under `BESIDE` on the page of the track.
Nor does an MR the plan does not list, under `BEFORE` because another one builds on it.
Every MR of a stack is a step, so a stack is yours when you wrote its MRs.

Any other is under `OTHERS`, also when you committed to its plan, renamed it, or accepted or refused an MR in it.

git says who wrote the plans, by the name or the email you commit with here.
revu reads the history of every Markdown file of the default branch for that, once each time the plans folder changes.
A file moved and rewritten in the same commit counts as a new one, by whoever moved it.
In a shallow clone the first commit of a plan may be missing: then nobody is known as its author.
Only its MRs make it yours, until `git fetch --unshallow` gets the whole history.
So it is when git takes more than 20 seconds to read the history.
In a partial clone, a plan whose text changed as its file moved has no known author either.

## Write a plan

```md
# Bulk export

## Goal

Anyone can export a report of any size.

## Steps

- [x] **A. Export job.** A worker owns one export from start to end.
- [ ] **B. Stream the rows.** Read 1,000 rows at a time (D1). Needs A.
- [ ] **C. Progress bar.** Needs A. Done when: a running export says how many rows are left.
- [ ] **D. Bigger cluster.** Blocked by the quota request.

## Follow-ups

- [ ] Remove the old export.

## Decisions

- **D1. CSV only.** Excel opens it.

## Out of scope

- Zip files.
```

Only `## Steps` is required, and a box with no letter goes by its place in the list.

| You write | revu reads |
|---|---|
| `- [x]` | The step is merged, unless an MR of it is still open; so is one not ticked whose MR merged, or whose [parts](#the-parts-of-a-step) are all done |
| `Needs A, B` or `Depends on A` | The steps to merge first; `Needs #1` too when the plan has a step 1, and `Needs B1` for one part of `B` |
| `Blocked by ...`, `Needs !99` | Steps to merge first, or something no step holds, such as another MR |
| `Blocked by open question 1` | What item 1 of `## Open questions` asks: its title shows on the row, all of it in the story |
| `Done when: ...`, `(D1)` | What ends the step, and the decision it follows |
| `## Prerequisites` | Boxes to do before the steps, marked `before` |
| `## Follow-ups` | Boxes to do after them, marked `after` |

A plan with no `Needs` says no order, so only the first step nobody started can start.
`TO CHECK` lists what revu could not use in a plan, and where its boxes and your MRs disagree.
A step is there when it is ticked with an MR still open, or not ticked though its MR merged.
revu reads the plan as you last fetched it, so a box ticked since shows after a fetch.
`TO CHECK` ends the page of the track, and `revu tracks`.

### The parts of a step

A box inside a step is a part of it, at any depth, as soon as one box of the step has an id:

```markdown
- [ ] **B. Stream the rows.** Needs A.
  - [x] B1. Read them by thousands.
  - [ ] B2. Write them as they come. Needs C.
- [ ] **D. Warn on big exports.** Needs B1.
```

A part is done when it is ticked, when its MR merged, or when every box inside it is done.
It is not done while an MR of it, or of a box inside it, is open.

- `D` waits for `B1` only, so it can start here, before `B` is merged.
- `B` shows `1 of 2 parts done`, and waits for what its next open part needs: `C`.
- With all its parts done, a step is merged even when its own box is not ticked, and `TO CHECK` says so.

A part has no row and never counts in `2 of 6 merged`.

A box that starts with the id of a step has no id of its own.
Nor has one that starts with the id of a decision, such as `D1`.
Inside step `D`, though, `D1` is a part, even when a decision has the same id.
One that starts with a number, or with two capitals such as `QA:`, has no id either.
When no box of a step has an id, they are notes, and ticking them does not merge the step.
`Needs A` on a line under a note is about the step.
When two steps have a part `T1`, `Needs T1` on a part means the one of its own step first.
On a step, it means the first `T1` of the plan.

## Link an MR to its step

The first of these that fits decides:

1. The description links the step, in one of the forms below.
2. The step writes the MR: `!42`, or a link to it.
3. The branch ends with the plan and the step: `feat/export-c`.

| In the description | Where |
|---|---|
| `Plan: docs/plans/export.md#C`, or `#B, C` for two steps | At the start of a line: such a line decides alone, and what follows the steps is not read |
| `docs/plans/export.md#C`, or `Step C of docs/plans/export.md` | The first sentence of the description, with nothing else in it |

A link to the plan on the forge does as well as its path.
Any other wording, such as `Depends on docs/plans/export.md#B`, puts the MR on no step, and so does a range such as `#B-D`.
Prefer the `Plan:` line: it works anywhere in the description.
After several steps, put `:` or `;` before any other word, else only the first one counts.
`#C2` is a part of step `C` when the plan has no step `C2`.
An MR written on a box inside the step does a part of it too.
Such a step is merged once the plan ticks it, or its last part is done, or an MR of the whole step merges.
An MR that names the plan and no step is marked `beside`, and so is one stacked on an MR of the track.
An MR below one of the track is marked `before`.
Neither counts in `2 of 6 merged`.

## MRs that may do a step

Some descriptions say in prose which step they do: `Follows step A, does step B`.
That is not a link, so revu only asks you: the MR shows under `TO CHECK` with a `?`, the step, and the words it read.

```
  ── TO CHECK · 1 ──────────────────────
  ? !450 show how far an export is      may do C
    its description says "does step C."
```

Until you accept it, it counts for nothing: its step does not change, and neither does `2 of 6 merged`.

| Key | Does |
|---|---|
| `enter` | Put the MR in the step: it now counts like any other |
| `x` | Refuse it: revu never asks again about this MR in this track; one that names the plan stays marked `beside` |
| `→` or `l`, `o`, `y` | Open its diff, open it in the browser, copy its link |

A second click on the row opens the diff, and on a phone the tap bar has a label for each answer.
The row stays with your answer until you leave the page: the same key again undoes it, and the other key changes it.
Later, `x` on a step takes out the MR you put there, and `x` again undoes it.
An MR a link, a branch or a stack put in a step stays: revu says why.
revu forgets that you put an MR in a step once that MR closes.
revu keeps your answers on this machine, with your name for the track.

revu asks about an MR when all of this is true:

- It is open, in the project of the plan, and in no step.
- Its description names the plan; else it is in no stack, and its author has an MR in this plan and in no other.
- Its description says it plainly: `does step B`, `This MR implements step B`, or a single paragraph that starts with `Step B:`.
- The step is not merged, and the description names no part of it: `does step B1` asks nothing.

revu reads only the start of the description, about 2,000 characters.

An MR whose author works on the plan but that does not name it is asked about only for a step with a letter.
A track shows ten such MRs at most.

### With Jev

With [Jev](ai.md) on, revu also asks it about MRs that say nothing of a step but whose words are close to one.
Half the words of the step's title, and two at least, must be in the title or the branch of the MR.
Common words such as `add` or `test` do not count, nor does one that more than 20 steps share.
The step has no MR, and the MR names the plan or its author works on it.
An author works on a plan when they have an MR there; so do you when you changed it lately.
What Jev answers decides where the MR shows:

| Jev is | The MR shows |
|---|---|
| 90% sure or more, and 15 points ahead of any other step and of any other MR on this one | On the row of the step, as `!451? may do it`, and under `TO CHECK` |
| 60% sure or more | Under `TO CHECK` only |
| Less sure | Nowhere, unless its description says the step |

Even on the row of its step, it counts for nothing until you accept it: a step that could start still can.
On that row, `enter` opens the MR, `x` refuses it, and `y` still copies the brief of a step that has one.
`K`, `Y` and `:title` ask you to accept it first.
With an agent on the step, `enter` opens its session instead.
An MR that says its step in prose is asked about for that one alone, and only while the step has no MR.
[What is sent](ai.md#what-is-sent) says what Jev reads, the text of your plan included.

### See none

Set `guesses = false` under `[tracks]` in the [config](../reference/config.md) to see none.

## What waits on you

`WAITS ON YOU` comes first, the most pressing move on top.

| You | When |
|---|---|
| `answer agent` | The [agent](#the-agents-on-the-steps) on the step waits for your answer |
| `merge` | The forge would merge your MR, nothing below it is open, and no fix, answer, first review or running pipeline is left |
| `review` | The MR is in TO REVIEW, or in READY with no reviewer but you and bots, and you did not answer since you were asked |
| `fix pipeline` | The pipeline of your MR failed, or must pass first |
| `check its target` | The branch your MR targets merged already: give the MR another target, unless that branch is still in use |
| `fix conflicts`, `rebase` | Your MR conflicts with its target or is behind it, and nothing below it is open |
| `answer changes`, `answer threads` | A reviewer requested changes on your MR, or it has open threads |
| `get a review` | Your MR needs an approval, and revu sees no reviewer left to give one |
| `read agent` | The agent on the step finished, and you did not open its MR in revu since; with no MR, you did not open its session from the track since |
| `mark ready` | Your MR is a draft |
| `try merging` | Nothing is left to fix on your MR, but the forge did not say whether it can merge |

All the fixes and answers press the same.
Between two equal moves, the step that frees the most others comes first, then the one untouched for longest.

The queue counts open threads but not who spoke last, so `answer threads` stays until they are resolved.
An agent at work takes over your fixes, `mark ready` and `try merging`: the step waits on it, and only `merge` and `review` stay yours.
A stack holds one author's MRs: revu does not see that yours builds on someone else's branch.

## What can start

`CAN START` lists the steps of [your tracks](#which-tracks-are-yours) nobody started whose needs are all merged, the one that frees the most first.
The page of a track of somebody else still says which of its steps can start.
A step with some parts done is there again when its next part can start.
A step whose MR revu never saw reads as not started until its box is ticked and you fetch.
A step whose [agent](#the-agents-on-the-steps) works, asks or finished is not there; one whose agent stopped is.
It stays empty when revu cannot see every open MR of the project: some did not load, or there are more than 300.

## Who moves the other steps

Each track lists its steps with who moves next and why.

| You read | It waits on |
|---|---|
| A username | That reviewer, or the author of the MR |
| `!41` | The step below, which merges first |
| `pipeline` | A pipeline that still runs |
| `its agent` | The coding agent on the step |
| `waits` | A step it needs, or in a plan with no needs, its place in the list |
| `blocked` | What the plan says after `Blocked by`, or the open question it names |
| `nobody` | Nobody revu can name, for example an MR that needs an approval with no reviewer left: the reason says more |

## The agents on the steps

With `[agent] enabled` and Claude Code, revu reads what your [agent sessions](agent.md) are doing, and puts each one on its steps.
All tracks and `revu tracks` count them at the top: `2 agents ask you · 4 working · 1 agent in no track`.
A mark follows the letter or the MR of a step: `?` is an agent that asks, and `»` one at work.
`○` is one that finished, and `◌` one that stopped.

The story of a step says what its agents do, since when, what they ask, and why they are there.
`a` on a step opens its session, and so does `enter` on an `answer agent` row.

Only a fact puts a session on a step, the first of these that fits:

1. revu remembers the session for an open MR of the step: you opened it with `a`.
2. It runs in a worktree on the branch of your MR of the step, or on one that names the plan and the step: `feat/export-c`.
3. Claude Code lists an MR of the step among those of the session.

A session in the main folder of a checkout goes by no branch, as any session may start there.
Nor does one on another host than your default one.
The branch of someone else's MR counts only when it names the step, as a fork may use the same one.
On a step with several sessions, the one that asks comes first, then one that works, then one that finished.
An agent speaks for its own MR only, and one on several steps asks you once.
One that finished waits on one step at a time: read that MR, and it waits on the next.
revu shows a question only when Claude Code wrote it down, which it does not always do.

## The lines an AI writes

With `[agent] enabled` and Claude Code, opening a track asks a small Claude model for a line on it and one on each step.
Each says what it is and where it stands, and starts with `✦`.
On a plan of more than 100 steps, the others get no line, the merged ones first.

```
  ✦ Lets a reader export a report of any size; two of six steps are merged.
```

Your own description comes first, then the goal of the plan, then this line, then what revu knows of the MRs.
The page of a track shows it under your description or the goal, when it has one.
A line on a step opens its story, beside the graph.

| The track | What revu does |
|---|---|
| Did not change | Shows the lines it has, and asks nothing |
| Has new commits | Keeps the lines, and asks again when you next open it |
| Has a new goal or step text in its plan, or an MR that opened, merged, left draft or changed step | Hides the lines, and asks again while the track shows |

revu asks for one track at a time, and at most 20 times a day on this machine.
When there is no answer, the page stays as it was.
revu then asks again once the track changes, the next day, or after `:ai on` or a restart.

Claude reads the name, the goal and the steps of the plan, and the titles, descriptions and states of the MRs.
It gets no tool, no code, and nothing your agents or you wrote about the track.
The lines never go into a brief you copy with `y`, and `E` never starts from them.

`:ai off` stops the next ones until `:ai on`, and [what is sent](ai.md#the-lines-on-tracks) has the limits.
Set `ai` under `[tracks]` in the [config](../reference/config.md) to another model, or to `"off"` for none.

## Use it in a script

`revu tracks --json` prints `waits_on_you` and `can_start`, in the same order, and `tracks` with every step.
A track has `"mine": true` when it is [yours](#which-tracks-are-yours), and `can_start` holds steps of those only.
It has `"archived": true` when you archived it: its steps are then not in `can_start`, but still in `waits_on_you`.
Once you moved a track, yours come first in `tracks`, in your order.
The `about` of a track is its line of text, and `by` says who wrote it.
That is `reader` for you, `plan` for the goal of the plan, `ai` for the `✦` line, or `facts` for its MRs.
A track and its steps have an `overview` when an AI wrote a line on them: `revu tracks` never asks for one.
`agents` counts those that ask and work, and names those `in_no_track`.
Each step lists its own `agents`, with `state`, `since`, `question`, their `mrs`, and the fact they are `tied_by`.
`mr` is null in `waits_on_you` when only the name of its branch puts an agent on the step.
The `guesses` of a track are the MRs that may do a step, and none of them is in `steps`.
Each has the `step`, what its description `said`, and how `sure` Jev is, out of 100.
`joined` is true for one that shows on the row of its step.
An MR you put in a step yourself has `"matched_by": "reader"`.
A step with parts has `parts`, with how many are `done` `of` them all, and one that open questions block lists them in `open_questions`.
Each step that can start comes with its `brief`: the goal, the step, its decisions and the line that links the MR back.

```sh
revu tracks --json | jq -r '.waits_on_you[] | "\(.act) \(.track) \(.step)"'
revu tracks --json | jq -r '.can_start[0].brief'
```

## See also

- [Concepts: what "needs me" means](../concepts.md#what-needs-me-means).
- [Commands](../reference/commands.md).

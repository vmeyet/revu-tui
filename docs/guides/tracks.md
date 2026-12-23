# See what waits on you, track by track

`revu tracks` groups stacked MRs into tracks and says who moves next on each.

```sh
revu tracks            # the checkout's project
revu tracks --all      # every project, on every host
revu tracks --cached   # the last queue revu read, with no network
```

## What makes a track

Two or more open MRs by one author, where each targets the branch of the one below.
Each MR is a step, and the base comes first.
revu reads the same queue as `revu list`, so an MR the queue does not hold is in no track.
An MR that merges `main`, `master`, `develop`, `dev`, `staging` or `production` elsewhere is in no track either.

## What waits on you

`WAITS ON YOU` comes first, the most pressing move on top.

| You | When |
|---|---|
| `merge` | The forge would merge your MR, nothing below it is open, and no fix, answer, first review or running pipeline is left |
| `review` | The MR is in READY or TO REVIEW, and you did not answer since you were asked |
| `fix pipeline` | The pipeline of your MR failed, or must pass first |
| `fix conflicts`, `rebase` | Your MR conflicts with its target or is behind it, and nothing below it is open |
| `answer changes`, `answer threads` | A reviewer requested changes on your MR, or it has open threads |
| `mark ready` | Your MR is a draft |

All the fixes and answers press the same.
Between two equal moves, the step that frees the most others comes first, then the one untouched for longest.

The queue counts open threads but not who spoke last, so `answer threads` stays until they are resolved.
A track holds one author's MRs: revu does not see that yours builds on someone else's branch.

## Who moves the other steps

Each track lists its steps with who moves next and why.

| You read | It waits on |
|---|---|
| A username | That reviewer, or the author of the MR |
| `!41` | The step below, which merges first |
| `pipeline` | A pipeline that still runs |
| `nobody` | Nobody revu can name, for example an MR that needs an approval with no reviewer left: the reason says more |

## Use it in a script

`revu tracks --json` prints `waits_on_you`, in the same order, and `tracks` with every step.

```sh
revu tracks --json | jq -r '.waits_on_you[] | "\(.act) \(.mr.project)!\(.mr.number)"'
```

## See also

- [Concepts: what "needs me" means](../concepts.md#what-needs-me-means).
- [Commands](../reference/commands.md).

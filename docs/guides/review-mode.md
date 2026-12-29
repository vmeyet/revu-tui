# Review mode

Review mode walks the MRs that need you like an inbox.

## Move through them

| Key | Does |
|---|---|
| `enter` after `P` | Open the next MR that needs you; `esc` stays |
| `]m` `[m` | Open the next or previous MR of the queue, from the diff too, or of the [track](tracks.md#beside-a-diff) beside it |

The order is READY first, then TO REVIEW, as the queue sorts them.
MRs you already approved are skipped.

## See how far you got

`zv` marks a file viewed.
`m` does the same, then jumps to the first change of the next file you have not viewed.
The queue shows the count, `7/12`, on the row of each MR you started, and so does the title of the file tree, `t`.
Files that open folded (lock files, huge or binary files) count only once you mark them viewed.

## Pick up where you stopped

revu remembers the file and line under your cursor in each MR.
Opening the MR again puts you back there, even after the author pushed changes to other files.

## See also

- [Review and publish](review-and-publish.md).
- [Concepts: what "needs me" means](../concepts.md#what-needs-me-means).

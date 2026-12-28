# Search and saved views

`⌘K` finds any MR or command, and `/` filters the queue with the same words.

## Search with ⌘K

Press `⌘K`, `ctrl-k` or `,`.
Type to search.
The first character picks what you search.

| You type | Finds |
|---|---|
| `charge` | MRs whose title, author, project or branch hold the word |
| `>publish` | Commands |

`:` opens the search on commands directly.
`↑` `↓` pick a command from the list, and `enter` runs it.
A command that needs more, like `go`, waits for you to finish the line.
`↑` on an empty line, at the top of the list, brings back the command you ran last.
`↑` `↓` then walk the ones before it until you type.
`ctrl-p` and `ctrl-n` do the same from any line.
`⌫` on an empty line goes back to MRs, then closes.

The line has a cursor, and what you type goes in where it is.
`←` `→` move it by character, `⌥←` `⌥→` by word, `home` `end` or `ctrl-a` `ctrl-e` to the ends of the line.
`⌥⌫` or `ctrl-w` deletes the word before it, `ctrl-u` everything before it.
`tab` and the grey suggestion complete the end of the line, so they wait until the cursor is back there.
`→` at the end of the line takes the suggestion.

## Find a merged or closed MR

The queue lists open MRs, so the search also asks the forge.
Type three characters and stop for a moment.
Merged and closed MRs then show below the queue's matches, the ones changed last first.

| You type | Finds |
|---|---|
| `count widgets` | Finished MRs with those words in their title, at most 10 |
| `!42` | That MR of your checkout's project, open or finished |

Each says `(merged)` or `(closed)`, and `enter` opens it.
The search covers the project of the queue, or with `*` the MRs you took part in, on every host.
On GitLab these are the ones you wrote, are assigned to or review.
Other terms, like `@nina`, only narrow the newest ones the forge found, 20 for each search it runs.
GitLab gives no size nor pipeline in this search, so `size:` keeps none of them there.
GitHub finds whole words only, so `widget` does not find `widgets`.
The line under the list says when the search runs, finds nothing or fails.

## Open any MR

`:go` opens an MR the queue does not list, a merged or closed one too.
Back in the queue, `tab` goes to the open diff again, whatever row you are on.

| You type | Opens |
|---|---|
| `:go !42`, `:go #42`, `:go 42` | The MR of that number in the project of your checkout; outside one, in the queue |
| `:go acme/widgets!42` | That MR, in any project |
| `:go https://gitlab.com/acme/widgets/-/merge_requests/42` | The MR of that link, or the PR of a GitHub link |

A link opens only on a host you are logged in to; for any other, revu says so and asks nothing.

`:approve`, `:publish`, `:threads` and `:commits` act on the open MR, `:review` and `:copy` on the one under the cursor.
You may name that MR, as in `:approve !42`: when you name another one, revu does nothing and says how to open it.

The header of a finished MR says `merged` or `closed`.
You can still comment, reply, resolve threads and react.
`A`, `M` and `S` say why they do nothing there.
revu looks for new comments on it less often: `r` asks now.

## Find in the diff

`/` in the diff finds text anywhere in the MR, not only on screen.
It looks in every file, folded ones too, and opens the fold where it lands.
As you type, a fold it opened on the way folds again.
Type lowercase to match any case; a capital letter matches that case only.
`esc` while typing goes back to the line and the folds you had.
`enter` keeps the search, then `n` and `N` go to the next and previous match.
`esc` clears it.
Your terminal's `⌘F` only sees the screen, so use `/` instead.

`/` also takes a file and its lines, on the new side of the diff:

| Type or paste, then `enter` | Where you land |
|---|---|
| `charge.rs:70` | On line 70 of that file |
| `src/pay/charge.rs:70-84` | On line 70, with lines 70 to 84 selected as `V` does |
| `charge.rs:70:12` | On line 70, the column is ignored |
| `charge.rs#L70-L84`, `@src/pay/charge.rs#L70-84` | On line 70, with lines 70 to 84 selected |
| `/Users/nina/widgets/src/pay/charge.rs:70` | On line 70 of the file of the diff that path ends with |
| ``see `charge.rs:70-84` please`` | On the first reference that names a file of the diff |

On an MR and on `revu local`, `c` comments on the selected lines and `y` copies them.
One commit's diff is read-only, so only `y` works there.
The next `/`, or the `esc` that clears the search, drops the range.
A selection you made with `V` stays, unless you search for another range.

A part of the path is enough, and `n` and `N` walk the files that match.
A full path goes to that file alone.
Quotes, brackets, `*` and one pair of `_` around a reference are ignored, and so is the punctuation after it.
There, in a sentence, with a column or with `#`, give the whole file name: `charge.rs:70:12`, not `charge:70:12`.
In a sentence the line number is needed too.
A longer path may land on another file with the same ending: `node_modules/x/README.md:3` goes to your `README.md`.
When the diff does not hold a line, you land on the nearest one and revu says so.
A range covers the part the diff holds.
Text comes first: when the diff holds what you typed word for word, like `port:80`, `/` finds that text.

## Filter the queue

Press `/` in the queue and type a query.
`esc` clears it.

| Term | Keeps MRs |
|---|---|
| `word`, `"two words"` | With the word in the title, author, project or branch |
| `@nina`, `@me` | By that author |
| `!42`, `#42` | Of that number |
| `~infra` | With that label |
| `draft:yes`, `draft:no` | That are drafts, or not |
| `size:small`, `size:large` | Up to 100 changed lines, or 500 and more; a row without a size matches neither |
| `is:failing` | Whose pipeline failed, or that conflict |
| `is:mine` | That you wrote |

Terms add up: `@nina ~infra slack` keeps Nina's infra MRs about slack.

## Save a view

Add views to `~/.config/revu/config.toml`.

```toml
[queue.views]
mine = "is:mine"
failing = "is:failing"
small = "size:small draft:no"
```

Press `'` then the first letter of a view to apply it.
`1` to `9` apply views in name order.
Two views may not start with the same letter.

## Hide quiet MRs

The queue hides MRs with no activity for 7 days, and its title says `≤7d` and how many it hides.
Pinned MRs, TO REVIEW and READY always show.
Rows keep the forge's order, newest activity first; with [Jev](ai.md) on, the most urgent come first.

| Key in the queue | Does |
|---|---|
| `s` | Hide quiet MRs, or show them |
| `*` | This project, or every project |
| `zo` `zc` | Open, fold the section, project or stack |

With every project shown, each section groups its MRs under one header per project, such as `▾ acme/widgets · 2`.
A project sits where its newest, or most urgent, MR would.
`zc` on an MR folds its project, and again folds the section.

`[queue] cutoff_days` changes the 7 days.
Each revu starts with quiet MRs hidden.

## See also

- [Concepts: queue and section](../concepts.md#queue).
- [Config reference](../reference/config.md).

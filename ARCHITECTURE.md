# Architecture

`revu` is one binary: a TUI (`revu`) and scriptable commands (`revu list`, `revu show`, ...).
`src/lib.rs` holds everything and exports only `cli`, `commands`, `ctx` and `log` to `src/main.rs`, which parses the command line and calls a command.
This page says how the code is laid out today.
When a boundary or a flow changes, change this page in the same MR.

## Module map

| Module | What it holds |
|---|---|
| `main.rs`, `cli.rs` | The clap command line and the dispatch to `commands/` |
| `commands/` | One module per subcommand, each with a `run`; plain output through `render.rs`, JSON through `ctx::emit`; `prompt.rs` asks on the terminal |
| `ctx.rs` | `Ctx`: forge, credentials, config, cache and the checkout's project, opened once per command |
| `forge/mod.rs` | `Forge`, one enum over the backends (GitLab, GitHub, local); every method takes and returns the neutral model |
| `forge/model/` | The neutral model, one file per concern: `ids.rs` (`MrKey` and its `Where`, `Host`, `ProjectPath`, `Sha`, `ThreadId`, and the forge's numbers: `ProjectId`, `NoteId`, `HeldDraftId`, `SuggestionId`, `MentionId`, `JobId`), `mr.rs` (`Mr`, pipeline, approvals, merge and its `MergeVerdict`), `commit.rs` (`Commit`, `CommitMessage`), `coverage.rs` (`Coverage`, `JobReports`, what each job's report says, and `NoCoverage`, why there is none), `diff.rs` (`DiffFile`, `Position`), `discussion.rs` (`Discussion`, `Note` and its `NoteKind`, `Draft`), `mention.rs` (`Mention`), `issue.rs` (`Issue`), `reaction.rs` |
| `forge/gitlab/`, `forge/github/` | One backend each: the client in `mod.rs`, calls and wire shapes in `rest.rs` and GraphQL (`graphql.rs` on GitLab, `graphql/` on GitHub), shared shapes and conversion in `wire.rs` |
| `forge/local/` | The local backend, `revu local`: a worktree's branch read with `git`, in `git.rs`, cut into files by `split.rs`, with no host and no token |
| `forge/github/graphql/` | GitHub's GraphQL calls, one file per concern: `queue.rs`, `pr.rs` (one PR, readiness, reactions, auto-merge), `issues.rs` (the issues it closes), `threads.rs` (read page after page), `drafts.rs` (the pending review and replies) |
| `forge/gitlab/award.rs`, `upload.rs`, `todo.rs`, `merge.rs`, `forge/github/attachment.rs` | GitLab reactions (award emoji), pictures GitLab notes hold as uploads, mentions read from and marked done in the to-do list, the merge, its auto-merge and GitLab's verdict on it, pictures in GitHub comments |
| `forge/gitlab/search.rs`, `forge/github/graphql/search.rs` | `Forge::finished_titled`: merged and closed MRs by words of their title |
| `forge/gitlab/commits.rs`, `forge/github/commits.rs` | `Forge::commits`: the commits of an MR, every page of them, turned oldest first whatever order the forge lists them in; `Forge::commit_diff`: what one commit changed against its first parent, every page of its files, read as the MR's own diff is |
| `forge/gitlab/issues.rs`, `forge/github/graphql/issues.rs` | `Forge::closing_issues`: the issues merging an MR closes, which the quick review reads as its spec; what a review says of them lands on the MR, so one is left out unless every reader of the MR may read it: on GitLab only with `confidential: false` and a project whose access levels show its issues to at least as many people as its MRs (`Audience`), a missing field leaving it out; on both, never one of another project or an outside tracker; `ClosingIssues` says when the forge failed to give some |
| `forge/http.rs`, `http.rs` | The shared transport: the token goes to one host (and GitHub's web host for attachments), no redirects, TLS on rustls and ring |
| `sanitize.rs` | Forge text made safe to show: every string of a forge's JSON answer and error body, cleaned with mrk's `sanitize` as the transport decodes it; code shown for review keeps its hidden characters as markers (`code`, `markers`, `unmarked`), and a suggestion revu sends gets them back (`outgoing`) |
| `forge/downloads.rs` | `Downloads`: the one redirect revu follows, to the signed link of a file a forge keeps on another host, with no token |
| `forge/queue.rs`, `rules.rs`, `checks.rs`, `budget.rs`, `image.rs` | The queue and its sections, the "needs me" rules, CI runs, the rate limit, pictures in notes |
| `forge/identity.rs` | `Me`, my username on one host, compared without case, and `Identities`, one per host of the queue |
| `track/` | Tracks, pure and derived from the queue and the plans: `mod.rs` holds the model (`Track`, `Step`) and `Outline`, what a source says a track is made of; `id.rs` names a track by its base MR or its plan file; `plan/` reads a plan file (`lines.rs` cuts it, `step.rs` reads one step, `parts.rs` says how far the boxes inside one went and `questions.rs` which open question blocks it); `links.rs` reads which steps of a plan a description links, and `planned.rs` joins plans with the open MRs; `guess.rs` finds the MRs that probably do a step, as `prose.rs` reads it in their description, and `choice.rs` holds what the reader answered; `score.rs` finds the few MRs whose words are close to a step, for Jev to judge, and says what its answers make of them; `stack.rs` finds one author's stacked MRs, for the queue's stack rows and as the other source of tracks; `inputs.rs` goes from a queue to what to show, save and ask; `order.rs` puts steps after the ones they need; `graph.rs` lays them out in lanes, section by section; `turn.rs` says who moves an MR next and why, and `agents.rs` which agent sessions are on each step and what they change in it; `record/` holds the `Memory` of which MRs each track has, so a merged one stays in it, and says which record each track is (`matching.rs`) and where a plan whose file moved is now (`moved.rs`), `words.rs` the name and description the reader gives one, `page_place.rs` its rank among mine and whether it is archived, `about.rs` its one line of text and who wrote it, `summary.rs` how far it went, what is in the way and who writes it in a few words, `check.rs` what the reader has to check in it, `overview.rs` what an AI is asked about it (`overview_prompt`), what it wrote and what it had read then (`Basis`), and `dates.rs` the days that say how long it is remembered; `title.rs` names an MR and a stack |
| `plans.rs` | The plan files of the checkout, read with `git` from the default branch of `origin` and kept in the cache by the id of their folder |
| `named_files.rs` | The Markdown files an MR's description names, by path or by link: the specs of a quick review and the plan of an MR |
| `review/` | `Review`: the value the TUI edits; `file.rs` (hunks and syntax colours), `whole_file.rs` (a file read whole and its colours, for the lines around a hunk), `context.rs` (which of those lines show, and how many stay hidden), `rows.rs` (the pane in reading order), folds, drafts, where threads hang; `level.rs`, how serious a comment is, read from and written as the words it starts with; `markdown.rs`, the drafts as one message for an agent session |
| `diff/` | Unified diff parsing, which lines are twins (`align.rs`), word highlighting inside them (`words.rs`), change labels (`label.rs`), fold state; `arbitrary.rs` builds diffs for property tests |
| `coverage/` | What coverage reports say of the files of a diff, pure: `cobertura.rs` reads one report as a stream, `paths.rs` finds which file of the repository it means, `mod.rs` caps what a report unpacks to, merges the reports and keeps the added lines |
| `syntax/` | Syntax colours from tree-sitter grammars, loaded on first use |
| `act.rs` | Every action in one table: name, default keys, palette verb, panes, usage group; the lines of the `?` help in a table beside it |
| `keymap.rs` | The user's `[keys]` on top of the defaults |
| `tui/mod.rs` | The event loop: terminal events, answers and ticks in, frames out; one session after another as `:local` and `:forge` switch space |
| `tui/app/` | `App`, the pure state machine: keys in, `Action`s out, `Incoming` answers applied; `mr_here.rs` says which MR the keys and the commands act on, `follow.rs` keeps every cursor on its note or draft, by id, while drafts change order; `tracks.rs` holds all tracks and the one opened, `track_rows.rs` what each row of theirs is, `track_page.rs` where the reader is in that one, `track_memory.rs` keeps their memory in step with the queue, `track_agents.rs` takes the sessions of the agents and opens the one on a step, `track_words.rs` edits the name and the description of one, `track_places.rs` moves a track up or down and archives it, `track_choices.rs` puts an MR in a step or refuses it, `track_scores.rs` asks Jev about the MRs that may do one, and `trail.rs` the zoom, `-` `enter` `esc`, between them |
| `tui/actions.rs` | The action runner: one task per `Action`, answers sent back as `Incoming` |
| `tui/backend/mod.rs` | `Backend`: the parts behind the runner, one per concern, and `Homes`, each host's forge and cache: `forge_of` and `cache_of` find them by `MrKey::host` (`forge::Where`: the main host, another one logged in, or a worktree) through `ctx::home_of`, and a host with no login fails there, never falling back to the main one |
| `tui/backend/saves.rs`, `queue.rs`, `reviews.rs` | What the reader keeps (`state.json`, pins, queue view); the queue of every host; opening an MR and loading ahead, and `Reviews::commit_diff`, one commit's diff built into a `Review`, from the cache when it holds it |
| `tui/backend/drafts.rs`, `local_drafts.rs`, `tui/lanes.rs` | Draft writes and publishing; a worktree's drafts, which the cache holds since no forge does; one lane per MR so they run one at a time |
| `tui/backend/ai.rs`, `files.rs`, `prune.rs` | Jev's marks; files at a commit and pictures; the daily cache prune |
| `tui/backend/finished.rs` | The merged and closed MRs the palette asks for, from every host the queue asks |
| `tui/backend/other_space.rs` | What the palette lists of the other space: the worktrees from the forge, the forge's cached queue from the worktrees |
| `tui/backend/cache_shapes.rs` | Tests only: one fixture per type written to the cache, so a change that stops reading an older file fails (the cache would drop it, and the reader's pins, viewed files and drafts with it); a new cached type adds its fixture here |
| `tui/ui.rs`, `tui/*_view.rs` | Drawing: layout in `ui.rs`, one view module per pane or modal |
| `tui/diff_view/` | The review pane: the visible window of rows in `mod.rs`, then one file per part: the header, row kinds, painted lines, side by side, wrapping, the anchor column, the coverage bar, drag selection |
| `tui/thread_view/` | The thread pane and the compose box in `mod.rs`; notes, drafts and the rows under a diff line in `conversation.rs`; bodies in `body.rs`: revu draws fenced code, suggestions and pictures, `prose.rs` draws the Markdown between them with mrk |
| `tui/theme.rs` | revu's colours over vtui's palette: the fills of a changed line; code colours come from vtui's `Syntax` |
| `tui/palette.rs`, `palette_view.rs`, `help.rs` | revu's side of the `ctrl-k` palette (its modes, commands and what it lists) and of the `?` overlay (its groups of keys per pane, and from the queue the legend of its marks, `App::legend`) |
| `tui/tracks_view.rs` | All tracks, `-`: a page over the panes, a card per track of mine, the steps that wait on the reader, the ones that can start, a line per track of others, then the archive; `Section` heads each part |
| `tui/track_view.rs` | One track: the graph of its steps, and the story of the one under the cursor; beside a diff, the graph alone |
| `tui/marks.rs` | Every mark a queue row, a track's step or a diff line's coverage carries, one `Glyph` each (glyph, colour, motion, meaning) in the `Slot` the row keeps for it, and `Marks`, what one row holds in each; the rows, the `?` legend, the status row and `docs/reference/marks.md` read it |
| `tui/prose.rs`, `table.rs`, `images.rs` | Markdown drawn by mrk (files block by block, note bodies), the tables of a Markdown file in the diff, pictures in the thread pane |
| `tui/drag.rs` | Text selection by drag; `$EDITOR` for a comment is `vtui::editor` |
| `cache.rs`, `blocking.rs` | JSON files under the cache folder; `cache::keys` spells the path of every entry; `blocking::run`, blocking work on tokio's blocking pool |
| `config/` | `config.toml`: one file per section group (`queue`, `tui`, `programs`), load, and `save` that rewrites only the changed keys; keys this revu does not read are warned, secrets refused (`ignored`) |
| `auth/` | Credentials and the keychain, `auth::keychain()`: `/usr/bin/security` on macOS (`security.rs`), the Secret Service through `secret-tool` elsewhere (`secret_tool.rs`) |
| `ai/` | Jev (`typesafe.rs`, `triage.rs`, marks on the queue, `steps.rs`, whether an MR does a step) and where its key comes from |
| `agent/` | Coding-agent sessions per MR, or per branch on `revu local` (`a`, `subject.rs`): find or start one, show it in tmux or a terminal split; `watch.rs` reads what every session is doing and the facts that tie it to an MR or a branch, in one `claude agents` listing for the queue's marks and the tracks alike; `quick_review.rs` runs `claude -p` with read-only tools on an MR (`K`) and turns its findings into drafts; `track_overview.rs` runs it with no tool on the prompt of a track and gives a line on it and one per step; `finding.rs` says which parts a finding has and lays them out as a comment; `spec.rs` finds what the MR was supposed to do and turns the gaps into drafts too; `Agent::send` hands a session a message as its next turn (`P` on `revu local`) |
| `notify.rs` | The desktop notification for an MR to review: `terminal-notifier`, whose click switches tmux to revu's pane and brings its terminal in front, else `osascript` on macOS and `notify-send` on Linux |
| `desktop.rs` | The programs a link or a copy goes to, their output kept off the screen: `open` and `pbcopy` on macOS; on Linux `xdg-open`, and the first of `wl-copy`, `xclip`, `xsel` the display allows, found once at start |
| `open.rs`, `program.rs`, `share.rs`, `ready.rs` | Programs the user configures: a viewer, a share target, a ready source |
| `track_store.rs` | `Asker`: the memory of the tracks read from and saved to the cache, and the MRs that left the queue asked of their hosts; the TUI and `revu tracks` share it |
| `sizes.rs` | `Counter`: the sizes the queue rows wait on, counted after the queue shows, on each row's host, and kept by head |
| `changelog.rs`, `update.rs`, `version.rs` | `CHANGELOG.md` built into the binary, `revu update`, the version label |
| `docs.rs`, `sources.rs` | Tests only: `docs/reference/` checked against the code, written with `UPDATE_DOCS=1`; the crate's own source files for checks that read them |
| `usage.rs`, `reactions.rs`, `log.rs` | Local usage counts (revu's `Rules` for vtui's `usage`: the actions it lists, their groups and the file in the cache), the reactions used most, the log file |
| `vtui` (crate) | The TUI pieces no app owns, shared with the other vmeyet TUIs: `screen` (raw mode, the alternate screen, `Screen::lend`), `ground` (the terminal's background, asked once at startup), `clipboard` (OSC 52), `motion` (how often the screen moves on its own), `field` (the input box), `text` (text cut to terminal columns), `theme` (the colour tokens and named palettes), `pane` (the frame of a pane or modal), `fuzzy` (fzf-style matching), `toward` (which way a move goes through a list that wraps around), `palette` (the `ctrl-k` line with tab completion, generic over revu's modes), `help` (the `?` overlay over the groups revu builds), `usage` (the counts of each action and the screen it ran on, the screen-time clock, the `usage.jsonl` format and the report) |
| `people.rs` | How a person reads where revu shows who wrote, approved or reviews something, as `[display] people` says: the handle, the name or the first name; every view asks it, and keys colours and actions on the handle |
| `mrref.rs`, `query.rs`, `render.rs` | Parsing `group/project!42`, the filter language, terminal output |

## Data flow

Reading an MR:

1. A backend in `forge/<backend>/` fetches the MR, its diffs, its discussions and the reader's drafts.
2. `forge::http` decodes the answer through `sanitize::json`, which drops from every string the characters a terminal interprets or that disguise text; the diff bodies go through `sanitize::code` instead, which writes them as markers, `⟨U+202E⟩`. The backend turns that JSON into the neutral model, and nothing outside it sees the JSON.
3. `Reviews::build` makes a `Review` and adds what the cache remembers for this MR: folds, viewed files, side by side.
4. The runner sends `Incoming::Review`; `App::apply` puts it in the state, and the last cursor spot follows as `Incoming::Resume`.
5. `ui::draw` renders the state on each frame; heavy derived values are rebuilt only when their inputs change (`tui/app/kept.rs`).
   The terminal events already waiting are handled before the next frame, so a held key never queues one frame per repeat.
   mrk lays out the diagrams of comments, a description or a Markdown file shown as prose on the loop: each text gets `prose::DIAGRAM_TIME`, and a layout (the thread pane, the threads under the diff's lines in one frame, a description, both sides of a prose file) starts no text's diagrams past its `prose::Deadline`.
   A diagram not started shows as source under a `mermaid: out of time` note, which `prose::Late` counts.
   Those rows are shown, then laid out again on the next frame instead of kept, as long as each try draws more (`prose::Drawn::is_cut_short`).

Loading the queue:

1. `Forge::queue` asks my own lists and, when scoped, the project's open MRs, in parallel; each row carries its head commit, and on both forges whether my MRs can merge comes from one more query.
   GitHub sizes each row as it lists it; GitLab counts lines with one Gitaly call per MR, one after another, so its lists ask none.
   `Forge::sizes` counts the rows still without one: every GitLab row, and on GitHub the rows read one by one (pins, the ready command's).
2. The open MRs are read a page of 100 after the other, `MOST_OPEN_PAGES` at most (`OpenMrs::read`): most projects need one call, and a list with some left out says so (`Queue::cuts_open`).
   Only my own lists can fail it: open MRs that do not load come back as `Fetched::missing`, and merge verdicts that take more than a few seconds are left out, so the row shows none.
3. `Queues::load` adds the other hosts, the pins and the ready command; each part that fails follows the queue as an `Incoming::Failed`.
   It asks `Forge::mentions` alongside, kept in `Sections::mentions`; a host that cannot answer is logged and gives none, and nothing of it is cached.
   `Queues::answer` gives each row without a size the one this session already knows for its head (`Queues::sizes`), else the one its host's cache keeps.
4. Once the queue is sent, `Queues::count_sizes` asks the rows still without one through `sizes::Counter`: on each row's host, ten MRs per ask, four asks at once, each size kept by head as it lands and sent as `Incoming::Sizes`.
   `Queues::sizes` keeps what the session knows: no head is asked twice while its ask runs, and one the forge answered without a size is not asked again until it moves; an ask that failed is asked again at the next poll, and each miss is logged once.
   Once sizes land, the reading progress is sent again, as it counts files by the size.
   `revu list` does the same, waiting on the count a few seconds at most.
5. A queue that fails as a whole keeps the one on screen, its title marked `not refreshed` until one lands.
6. Each queue says who I am on its host, and `Incoming::Queue` carries the names as `Identities`.
   `App::me` starts from the config's names (`Ctx::identities`); a fresh answer replaces them, a cached one only fills a host with no name.
   "Is this mine" asks `App::me` for the name on the MR's or the row's host (`me.on(&key)`, `me.on_row(mr)`), then `Me::is`.
   A fresh name that differs from a held one goes out as `Action::RememberMe`, and `Config::correct_username` saves it under `[hosts."<host>"]`.
   The main host's name is never saved when its token came from the environment (`App::token`): it may be another account's.

Building the tracks: `revu tracks` and the page both fill `track::Inputs`, and `Inputs::outcome` gives the tracks to show, what to save and which MRs to ask the forge about:

1. `commands::list::read_queue` reads the queue as `revu list` does.
   `track_store::read` gives the `Memory` of the tracks, and `Asker::ask` asks where the MRs of a track that left the queue stand: one call per project, and none while nothing left.
   Only the forge's answer says an MR merged or closed: an MR it did not answer for, and every MR of a queue with `Sections::lacks_open`, stays as the queue last listed it (`Unlisted::last_listed`), in `revu tracks` as on the page.
   `revu tracks` reads the cached queue before the fresh one takes its place, to know that row.
   It reads the plans and the sessions of the agents beside the queue, as each waits on programs or on the forge and none needs the others.
2. `plans::read` asks git for the id of the `[tracks] plans` folder on `origin`'s default branch, as last fetched.
   Only `origin/HEAD` names that branch, as anyone who may push can make a `master`; without it the plans fail with the command that sets it.
   A file a partial clone has not fetched fails the reading, so it never passes for a plan that is no more: the page keeps the plans it had.
   While that id and my git name are the ones in the cache, nothing else is read; else every Markdown file of the folder is, from git's objects and never from the disk, and cleaned with `sanitize::text`.
   One `git log` with renames over every Markdown file of the branch says who wrote the first version of each plan and when I last changed it (`Histories`), as a plan may have moved into the folder.
   The first commit of a shallow clone reads as the author of every file, so it is left out and that reading is not kept; one that takes too long is kept with no author, or git would run on every refresh.
   A partial clone lacks the old texts git compares, so there only a file moved with no change keeps its author.
   `Plan::parse` never fails: a line it cannot use becomes a `Problem`, and a step with needs it cannot read is blocked.
3. `from_queue` first gives the plans their MRs (`planned.rs`), of the checkout's project only.
   Plans join a queue scoped to that project and no other (`Plans::is_told_by`): a queue of every project lacks the MRs that do not concern me.
   Anyone writes a description, so what is read of it is bounded: `MOST_LINKS` links, and no path past `MOST_PATH_BYTES`.
   The step is the one the description links in one of a few fixed forms (`PlanLinks`: a line `Plan: plan.md#C`, or a first sentence that is only `plan.md#C` or `Step C of plan.md`), else the one that writes the MR's number, else the one the branch ends with.
   Prose is never read for a step, as a wrong one marks work as started or merged: `Depends on plan.md#A` only names the plan.
   A link through a branch with a `/` in its name does not say where the path starts, so `NamedFile::paths` gives each path it may be.
   An MR that names the plan and no step is `Beside`; the MRs a plan's MR builds on are `Before`, the others of its stack `Beside`.
   A plan with no MR, open or merged, is a track only while it has work left and I wrote it (`MyPart`) and committed to its file in the last 30 days, or while the reader's choices on it are kept.
   `Memory::without_past` leaves out what is too old to show: a track finished seven days ago, and one with no MR in the queue and nothing new for 30 days, unless it is mine and I changed its plan lately.
   It also says how many days a finished one still shows (`Track::finished_words`).
   An MR that left the queue and that the forge never answers for stays open and is asked again, but does not keep its track.
4. The MRs left are grouped by stack: two or more are an `Outline`, a step per MR, base first.
   A guess, an MR whose description says a step in prose, stays out of every step, in `Track::guesses`: no stage, count or turn can rest on one.
   The reader accepts it (`Choice::Added`), and it is then placed there unless a fact says the same step, or refuses it (`Choice::Refused`), and it is no guess again.
   With Jev on, `track/score.rs` adds the MRs whose words are close to a step with no MR: an index by word finds them, so no MR is read against every step.
   `Outcome::to_score` is what Jev has not answered; `Inputs::scores` gives what it has, and a very sure one shows on its step (`Guess::joined`), still in no step.
   The text of an MR may try to talk Jev into it, so it is sent as data, cut short, and a wrong answer costs a `?` and no count.
5. `Track::new` works out the rest from the outlines: the stage of each step, the steps it frees, where the plan and the forge disagree (`Drift`), and its `Turn`, who moves next and the fact that says so.
   `Track::is_mine` is one whose plan I wrote first, or with an MR of mine on a step the plan lists, merged or not; a stack is mine by any of its MRs.
   READY and TO REVIEW decide which MRs wait for my review, so the "needs me" rules apply to tracks too; one in READY with another person as reviewer waits on them (`turn::waits_for_my_review`).
   A step is merged when no MR of it is open and one merged, or the plan ticks it; the merged MRs come from the `Memory`.
   One that does a part of a step, `#A1` where the plan lists `A` or a number on a box inside it, does not end it: it does that part (`Share::Parts`), which is not done while another MR of it is open.
   A step whose boxes inside are all done is merged too (`PartsDone`, one loop over the parts and never a recursion, as a plan is anybody's text); with some left it waits for what the next open one needs.
   A merged MR of a part the plan has no box for keeps the step in review until the plan ticks it or an MR of the whole step merges.
   One merged into the branch of an MR still open is not on `main` yet: its step stays in review and frees nothing (`merged_steps`), whatever track that MR is in, or none (`record::Branches`).
   A merged MR keeps the one it was built on (`History::built_on`), so a stack whose base merged stays one track under the same id.
   What it was built on is forgotten only when both MRs are open and the one above targets another branch.
   When the queue may lack an open MR of the project (`Sections::has_every_open_mr`), no step can start.
   In a plan that writes no needs the order is unknown: only the first step nobody started may start, and only the prerequisites free others.
   The sessions of the agents (`Agent::sessions`, tied to the queue by `Listing::new`) then join the steps by facts alone (`track/agents.rs`): the MRs revu remembers one for, the branch of its worktree with the project of that checkout (my MRs only, as a fork may use the same name), or the MRs its own state lists.
   An agent has its say on its own MR (`turn_with_agent`): one that asks or finished makes it mine, and one at work takes over what its author would do; one on several steps waits on one of them.
   `AgentCounts` keeps those that ask or work on no step, so none is lost.
6. `track::waits_on_me` lists the steps I move next: answer an agent, merge, review, fix, answer or get a review, read an agent, mark ready, try merging; then the step that frees the most, then the one untouched for longest.
   `track::can_start` lists the steps of my tracks out of the archive that nobody started, no agent included, whose needs are all merged; `Track::brief` is such a step as text for whoever builds it.
7. `Outcome::to_save` is what the tracks of a fresh queue add to the memory, `None` when nothing.
   Until the forge was asked about the MRs that left (`Origin::ForgeAsked`), only tracks nobody knew are learnt, so a stack is not remembered as cut in two; an ask with no answer counts too, and the TUI waits for its last one.
   `Records::with_sighting` takes it over what the cache holds: an MR is in one track, so it moves to the one that has it now, a stack that joins a plan included.
   `Records::matches` says which record each track is, for the screen (`Memory::recognized`) and for the cache alike: a stack goes by the record that has its MRs, whatever its base is now, and a plan by its path.
   A stack keeps its id while the MR it names is in it, or shows nowhere and is in no other record; else it goes by its base, so no two tracks share an id.
   A record goes to one track only: a stack cut in two leaves its name to the part with its base, else with its oldest MR.
   A stack that joins a plan, or another stack, hands it its MRs, and its words where that one has none.
   A plan whose file moved goes on under its new path when exactly one plan has the same title, goal and steps (`PlanSignature`, `record/moved.rs`) and was not known beside it; `Record::former_paths` keeps the old path, as its merged MRs still link the plan there.
   When its text changed too, only its MRs tell: it hands all it has to the plan that has them now and was not known while its file was there (`Record::came_after`), and a plan whose file was deleted to the stack its MRs are now.
   While the plans are not read, the MRs of a plan stay in its record, and each stack they show as goes by its name.

Showing them, `-` or `:tracks`:

1. `App::rebuild_tracks` calls `Inputs::outcome` when a queue, their memory, the plans or a changed session land, when the scope changes, or once I open an MR whose agent finished, never per frame; sizes land in place through `Tracks::take_sizes`, and `revu local` has no track.
   `Action::LoadQueue` reads the plans beside the queue, off the loop, and they land as `Incoming::Plans`, or `Incoming::NoPlans` when none were read.
   From the cache it also sends `Incoming::TrackMemory`, once per scope; from then on a fresh queue sends `Action::AskUnlisted` and `Action::RememberTracks`, only when an MR left or a track changed.
   A queue from the cache does neither, as it may be older than the memory.
   Once Jev judged the rows of a fresh queue, `Action::ScoreSteps` asks it about the steps, two MRs at a time and ten at most per fresh queue; the app sends the next two once the answer is back, so `:ai off`, a refusal or a failure stops them.
   Nothing is asked while MRs that left the queue are unknown, as a step may be theirs, and what the reader refused in a plan whose file is gone is refused everywhere (`choice::Refusals`).
   `Action::ReadStepScores` reads the cache first: each answer is there, beside the MR's other verdicts with a hash of the words Jev read, and `revu tracks` reads those and asks nothing.
2. `Tracks::replace` keeps the cursor of each page on its track or step by id; when that row left, the row that took its place gets it.
   When a stack joins a plan or another stack, or before the memory is read, the id is another one: `Tracks::track_now` and `Track::step_now` then follow the MRs.
   The page of one track, `TrackPage`, lays its `Graph` out again there and nowhere else: a frame only reads it.
3. `Focus::Tracks` shows the page of `Showing::All` or `Showing::Track` alone, over the queue, the diff and the right pane, so a key, a command or an answer that concerns the hidden diff leaves it alone; `Tracks::mr_to_act_on` is the MR the keys act on there, and `Tracks::mr_to_open` the one a key only opens.
   The rows of all tracks come section after section (`track_rows::rows_of`): the cards of my tracks, what waits on me in any track, what can start in mine, a line per track of somebody else, then the archive.
   `RowId::Track` names a whole track in any section, so the cursor follows one that becomes mine.
   The keys of `Pane::AllTracks` go before those of `Pane::Tracks` there: `x` archives a track, and refuses an MR on the page of one.
   A move swaps the ranks of two tracks, one `Edit` each; a track with no rank first gets one above every rank the `Memory` holds, so it takes none of a track that does not show now.
   While the `Memory` holds a rank, `page_place::in_reader_order` orders my tracks; else `from_queue` alone does.
4. `Trail` holds the stops behind the reader (queue, all tracks, one track, diff), each once at most, so `esc` goes back one stop and never in a circle.
   A diff entered from the track that has its MR shows it in the queue's place, `Showing::Beside`, where the diff shows, so commands act on it while the cursor names no other MR, and `]m` walks the track's MRs.
   `enter` adds the stop it leaves; `-` up to a stop already behind the reader is back to it.

Writing the overview of a track, the `✦` lines:

1. Opening the page of a track, or a rebuild that leaves the one that shows with no overview, makes it due (`tui/app/track_overview.rs`).
   `App::start_due_overview` sends `Action::WriteOverview` once the forge said where every MR stands and the plans were tried, as a stack may be one, one at a time, and once a day for the same `Basis`: a failure is not tried again.
2. `OverviewWriter::write` takes the turn of this machine (`keys::overview_turn`), gives back the overview another revu wrote meanwhile, counts the run (`keys::overview_runs`, 20 a day), then calls `Agent::track_overview`.
   It runs in an empty folder, with no tool; the text of the plan and of the MRs goes in on its stdin as fenced data, cut to 100 steps and 60,000 characters.
   Nothing of a session and none of the reader's words is in it, and nothing of the track is on the command line.
3. The answer is cleaned as forge text, and `Overview::new` keeps the lines of known steps only.
   `Overviews::on` puts them on a track while its `Basis::standing`, the plan's text, how far each step went and where its MRs stand, is what the AI read; new commits only make a new ask due.
   A track has one overview per `standing`, as the queue of one project and that of every project may not list the same MRs of it.
   A failure is logged without the words of the program, which may repeat a plan or an MR.
4. `Track::about` gives the line when neither the reader nor the plan says one; `Track::brief` and `:describe` never read it.
   `revu tracks` reads what the cache has, and never asks.

Handling a key:

1. `tui/mod.rs` reads a terminal event and calls `App::handle_key`.
2. `keymap.rs` maps the user's keys to revu's own, then `act.rs` turns a key into an `Act` for the focused pane.
3. The pane's handler in `tui/app/` changes the state and returns a list of `Action`s.
4. The loop hands each `Action` to `actions::spawn`, which runs it in its own task through `Backend`; only `Action::Compose` runs in the loop, which hands the terminal to the editor.
   `Action::Copy` also writes the terminal's clipboard from the loop (OSC 52) before its task runs the system's clipboard program, when `desktop::Clipboard` found one.
5. The answer comes back as an `Incoming`, applied like any other.

A quick review, `K`:

1. `App::start_quick_review` sends `Action::QuickReview` for the MR under the cursor, unless one runs for it (`App::quick_reviews`, which the queue row shows as `✎`).
2. `Backend::quick_review` refuses an MR that holds drafts, so a second run never doubles them; then it reads the MR, its diff and the issues it closes (`Forge::closing_issues`; after a failure the review goes on without them, and the toast at the end says so, never a draft).
3. `Agent::quick_review` runs `claude -p` on the blocking pool, in a new detached worktree at the commit its diff was read at, fetched from the ref the forge keeps the MR's head under (`forge::Kind::head_ref`), so a fork's branch too (`worktree::fresh`: a `.review+<number>` folder no branch can name, symlinks off, removed after), with `Read`, `Grep` and `Glob` only, `dontAsk`, `--safe-mode`, the user's settings alone and no MCP server; the MR reaches it on stdin, fenced as data.
   `spec::read_specs` adds what the MR was supposed to do, each text cut at `SPEC_CHARS` and fenced the same way: those issues, and the plan or spec files its description names.
   Such a file is read by git from the commit under review (`worktree::file_at`), never from the disk, so no path and no symlink in a description leads out of the repository; its text is cleaned with `sanitize::text`.
   Only then does the answer's shape hold `gaps`, each naming one of these specs.
4. Its JSON is decoded through `sanitize::json`; the 20 most serious findings are kept, each becomes a draft on its line (`review::position::for_anchor`), and the summary and the findings off the diff one draft on the MR.
   `Finding` lays its parts out (`title`, `why`, `fix`, `example`): the level and the title on the first line, should fix when the agent named no level revu knows; a part that is empty or not text leaves no label.
   The parts repeat text others wrote, so each is one line with no fence (three or more backticks or tildes), and revu drops every fence line of an example and writes the only fence around it: no part ends the block or becomes a suggestion the forge can commit.
   Gaps go the same way (`spec::Comparison`), with no level: on their line, else in the draft on the MR under `Against the spec`; one that names no spec that was sent is dropped.
   That part says what was read in part, and gives no verdict when the agent did not answer on it.
5. `Drafts::save` writes each draft; nothing publishes. `Incoming::QuickReviewed` toasts the count and reads the open MR again.

Sending a worktree's drafts, `P` or `:send` on `revu local`:

1. `App::send_drafts` (`tui/app/local_drafts.rs`) refuses while a draft is not kept yet, then writes every draft as one Markdown message (`review::markdown`): its file and line, the diff's lines it covers in a fence, the comment.
   Quoted code keeps its markers: Claude Code shows the message on a terminal, and the session reads the real file anyway.
2. `Action::SendDrafts` carries the branch, the message and the ids of the drafts in it.
3. `Backend::send_drafts` holds the branch's session lane, then `Drafts::hand_over` its draft lane, so no edit lands meanwhile; drafts no longer all kept were sent already, and nothing goes twice.
4. `Agent::send` finds the session as `a` does and hands it the message as its next turn: `claude --bg --resume <id> <message>`, or a new session started with it.
   A running session takes no message from outside: one whose turn is over is stopped first (`claude stop`, which keeps its conversation); one that works or waits on the reader is refused.
   Several sessions in the worktree, none remembered, are refused too: `:session pick` chooses first.
5. The drafts leave the cache once the session has the message; `Incoming::DraftsSent` drops them from the diff and shows the session as `a` does.

Reading the coverage of an MR, `revu coverage`:

1. The command reads the diff, then the MR: a push between the two gives a head no pipeline has passed on yet, never the old coverage on the new lines.
2. `Forge::coverage` answers a `Coverage`, or the `NoCoverage` that says why there is none; a failed request alone is an error.
   Inside `forge/gitlab/coverage.rs` a `NoCoverage` travels as an error, so any step ends the reading with its reason.
3. The newest pipeline must have passed on the head of the MR, or on a merge commit whose second parent is that head.
   For a merge commit whose first parent is not where the diff starts, one compare call lists the files the target changed, which are left out (`LeftOut`); a list GitLab cut short gives nothing.
   Its jobs list which of them hold a `cobertura` report; a part of a split job without one, a job run again, or a child pipeline gives nothing, as lines would show as not covered that a test ran.
4. Each report is downloaded, up to 10 MB, but those of the jobs the caller already knows (`JobReports`): gitlab.com redirects to a signed link on another host, which `Downloads::follow` asks without the token.
5. `coverage::read_report` reads it on the blocking pool, up to 64 MB unpacked, and keeps only the files of the diff.
   It holds no text of the report: the paths it answers with are the diff's own.
   A report places a file by its one `<source>` folder, `/builds/<project>/…`, never by a relative folder or the end of a path, which may be those of another package's file.
6. `coverage::merge` joins them: a line is not covered only when every report that names it says so, and a line none names is absent.
   One report that cannot be read fails the whole answer, as the lines it ran would show as not covered.

Showing the coverage beside the diff (`tui/app/coverage.rs`):

1. A fresh review, never the cached one or one loaded ahead, sends `Action::LoadCoverage` with the refs on screen; the diff is already drawn, and nothing waits on the answer.
   GitHub and `revu local` send nothing: `App::ask_coverage` writes the reason down itself.
2. `Reviews::coverage` reads it as above, for the very diff on screen.
   Opening an MR reads its refs and its diff at once, so a push between the two may pair the diff of one head with the name of another: before it answers, it reads the diff then the MR again, and answers only if both are the ones on screen.
3. `Incoming::Coverage` carries the refs it was asked at, and an answer for another diff or MR is dropped.
   `MrCoverage::new` counts the added lines once as it arrives, so a frame only looks lines up.
4. `Open::with_review` keeps it only while the head and the files stay the same: after a push the bars go at once, and the new head is asked.
5. A reason, a failed request and a coverage with a failed job may change with a job run again: a refresh asks again, and so does the MR's own poll when its pipeline moved.
   Asking again lists the pipeline and its jobs again, proves they are of the head again, and downloads only the reports of jobs that no earlier answer came from: a job run again has a new id.
   One request runs at a time (`CoverageRequest`); what asks meanwhile is asked once more after its answer, so no older answer replaces a newer one.
   An answer that finds other refs on screen, as after a change of target branch, is dropped and asks for the new ones itself (`App::coverage_answered`), so whatever moves the refs has nothing to reset; a push does not wait for it.
   Nothing is said until `zu` or `]u` asks, or the cover page opens on a GitLab MR.
6. `diff_view/coverage.rs` draws a line whole, then puts its bar over the blank that ends its numbers (`Gutter::Bar` adds that blank where no number shows), so no other column knows of it.
7. `]u` and `[u` walk the rows the diff has with every fold open, as `]n` does (`pane::next_row`), and stop on the added lines of `MrCoverage` no test ran.

Merging an MR:

1. Reading one MR, each backend turns the forge's own answer into `Mr::merge_verdict`: GitLab's `detailed_merge_status` and `user.can_merge` in `forge/gitlab/merge.rs`, GitHub's `mergeStateStatus` and `viewerPermission` in `forge/github/wire.rs` (`MergeFacts`), which a queue row reads the same way.
   GitHub's `BLOCKED` names no reason, so its backend takes one from the review decision, then from the checks.
   Once approved, running checks read as `PipelineRunning`, the wait auto-merge can take over; failing ones name no reason.
   The trade-off: a hidden rule (required deployments, push restrictions) beside running checks reads as running too, and GitHub's auto-merge still waits on it.
   A value the backend does not know, or none, is `Unknown`.
   `MergeFacts` also says whether an approval is missing: none on a PR that is not open, or that GitHub would merge.
   GitHub is asked for the merge state of my own rows only, so a row of someone else's PR goes by its review decision alone until the PR is opened.
2. `Mr::merge_refusal` decides for `M` (`tui/app/merge.rs`) and `revu merge` alike, in this order: an MR that is not mine is refused, which is revu's own rule; then one that is no longer open; then the verdict decides.
3. `Mergeable` merges whatever revu's other fields show, and every other verdict refuses in its own words.
4. `Unknown` always refuses with "the forge did not say": revu never guesses a reason from the fields it holds.
5. `revu merge` asks the forge once. In the diff, `M` asks at once when the verdict on screen allows it, and refuses at once on an MR that is not mine or a settled verdict (`Conflicts`, `Draft`, `NotOpen`, `NotAllowed`).
   Any other refusal may be old, so `M` starts the one `App::merge_check` (`tui/app/merge_check.rs`): it reads the MR alone with `Action::ReadToMerge`, puts the answer on screen, then asks or says why not.
   - It waits for my writes on that MR first (`App::merge_writes`: a resolve, an approval, a publish, a comment posted or deleted, ready or draft, a suggestion), and reads again when one leaves during the read; a write the forge refuses calls it off.
   - It reads again after 1, 2, 3 then 4 seconds, on the app's tick, while the forge says `Checking`, or a refusal that a write of mine the forge took under 30 seconds ago should have cleared; any other refusal is told after one read, and so is one about threads while the screen shows an unresolved one.
   - It is dropped once `M` would act on something else (`App::merge_target`: another MR or pane, a box, a `V` selection, a commit's diff) or a program takes the terminal; each read has a number, so a late answer is dropped too.
   - A head that is not the one on screen when `M` was pressed asks nothing, whichever read brought it, so the reader sees the commits first.
   - A `Draft` I just marked ready is not settled.
6. Under `PipelineRunning`, `M` on my open MR hands the wait to the forge instead (`Mr::waits_on_its_pipeline`): after a `y`, `Action::AutoMerge` sends `forge::AutoMerge::Set` with the plan and the head, so a moved branch is refused.
   GitLab gets the merge with `auto_merge` and its older `merge_when_pipeline_succeeds`; GitHub gets `enablePullRequestAutoMerge` with `expectedHeadOid`, and a repository that does not allow it answers an error the toast shows, a PR that can merge now `MergeableNow`; a refusal reads the MR again, as its verdict may be stale.
7. Each backend reads it back into `Mr::auto_merge` (`merge_when_pipeline_succeeds`, `autoMergeRequest`), only on an open MR, which the header shows as `auto-merge on`; `M` on such an MR offers `AutoMerge::Cancel` before anything else.
   GitLab cancels on `cancel_auto_merge`, where 409 means it was off, so cancelling twice cancels once; before 17.11 that path is a 404 and the older one answers 201 with any refusal in its body, which fails.
   Set or cancelled, `Incoming::AutoMergeChanged` toasts and reads the MR and the queue again, as a merge does.
8. The rows of my own MRs hold a verdict too, from one query over my authored list beside the queue's (GitLab's `detailedMergeStatus` and `userPermissions.canMerge`, GitHub's `mergeStateStatus` and `viewerPermission`), never one request per row.
   The forge works it out MR by MR, so the queue waits on it a few seconds at most, as on the sizes; past that, or on a failure, my rows hold `Unknown`, as every other row does.
   The queue marks my row `M` while it is `Mergeable` (`App::mergeable_now`).
9. `M` on the queue refuses a row that is not mine at once; on mine, unless its verdict is settled, it always starts the check of step 5, so a merge never rests on the queue's older verdict; moving to another row drops it.

Listing the commits of an MR:

1. `L` or `:commits` opens the commit pane (`tui/app/commits.rs`) and sends `Action::LoadCommits` with the head on screen; no poll asks again.
2. `Forge::commits` reads every page and answers oldest first; the messages are forge text, cleaned like any other, and nothing of the list is cached.
3. `Incoming::Commits` carries the head it was asked for: the pane drops an answer for another head, and a fresh review whose head moved asks again.

Reading the diff of one commit:

1. `enter` in the commit pane (`tui/app/commit_diff.rs`) sends `Action::LoadCommitDiff` with the commit and the MR as that diff reads it: its refs go from the commit's first parent to the commit, so the lines around a hunk and both sides of a file are read at those commits.
2. `Reviews::commit_diff` reads `Forge::commit_diff`, or the cache, and builds a `Review` with no thread and no draft.
3. `Incoming::CommitDiff` puts a second `Open` in `App::open`, holding the commit and, under it, the MR's own `Open` as the reader left it (`OneCommit`); an answer the pane no longer waits for is dropped, and so is one that finds the keys off the pane or a box open.
4. While it shows, `App::apply` and `App::tick` run with the MR's `Open` back in place (`App::on_the_mr`): a poll, a push or a late answer changes the MR and never the commit's diff.
   A box that opens meanwhile keeps the MR on screen, and every box is submitted on the MR's `Open`.
   Only what the commit's diff asked for itself lands on it: the commits for its own pane, and a file or a Markdown file read at its own commits, which the MR's `Open` gets too.
5. It is read-only: `App::diff_kind` answers `DiffKind::Commit` to every `Reach`, and `App::open_diff` to every command, so the keys, the help and the palette leave out what writes on the MR, marks it or asks about it; `App::save_state` saves nothing of it.
6. `esc` gives the MR's `Open` back, untouched.
   Asking for the MR does too (`App::open_key`): `enter` on its queue row, the finder, `:go !42`; `l` from the queue only moves the keys back to the commit's diff.

A paste arrives as one `Event::Paste`, not as keys: `App::handle_paste` (`tui/app/paste.rs`) types it whole into the box `App::receiver` (`tui/app/receiver.rs`) says takes the next key, and drops it where no box is open.
The editing keys of the compose box, the share note and the palette live in vtui: each keeps only its own keys and hands every other one to `Field::press`, or `Palette::press` for the palette.

Commands: `main.rs` runs the ones that need no forge (`login`, `update`, `news`, ...) at once.
The others get a `Ctx`, call `Forge` and print; `revu` and `revu <ref>` hand the `Ctx` to `tui::run`.
`commands/target.rs` turns the MR a command was given into its `MrKey`.
An MR named without its project takes the checkout's, and `mrref::local_project` refuses it before any request when the origin is on another host than the one picked; an ssh alias is resolved with `ssh -G`, which opens no connection to it.
An MR or a project the host does not have fails as `forge::NotFound`, whatever the backend answered; `ctx::with_host_hint` turns it into the message with `auth::HostOrigin`, how the host was chosen: `Ctx::with_host_hint` for every command in `main.rs`, `Backend::with_host_hint` when the TUI opens an MR.
`revu local` runs before any login: `Ctx::local` holds the local backend, no token, no other host and no Jev, and `tui::run` takes it like any other; `a` opens the session of a worktree's branch, `agent::Subject::Branch`, where a forge opens an MR's.
Its queue is the worktree screen, `App::worktree_rows` over the lists `local::Client::queue` fills; the cursor's worktree opens as the cursor lands on it, and an open one is looked at every 2s while the terminal has focus, and when it comes back.

Switching space, `:local`, `:forge` and the palette:

1. `tui::run` asks the terminal once (`TerminalAnswers`), builds a `Session` (its `App`, `Backend` and answer channel) from the `Ctx`, and enters the screen.
2. The command sets `App::switch`; `event_loop` ends on it and hands the `Switch` back, the screen still entered.
3. The loop toasts what it opens and draws that frame, then `open_space` opens the other `Ctx` through `ctx::Launch`, the `--host`, `--all` and local target the command line gave: the forge as `revu` does, the worktrees as `revu local` does, on the one revu runs in.
4. Keys typed meanwhile are dropped, so none reaches a screen the reader did not see.
5. The new `Session` replaces the old one and says which space it reads, unless it starts on a toast of its own; tasks of the old one still finish, their answers dropped.
6. A space that does not open, no login or no repository, leaves the old session as it was, its channel kept, and toasts why.
7. No loop runs between two sessions: opening the next one may block, as startup does.
8. The palette on MRs also lists the other space: opening it sends `Action::FindOtherSpace`, unless one is still on its way, and `backend::OtherSpace` answers with `Incoming::OtherSpace`.
   From the forge in a checkout, its worktrees from `git worktree list` alone (`local::worktrees`); outside one, nothing.
   From the worktrees, the queue `revu` would show, read from its host's cache: the host is picked once a session as `auth::resolve` picks it, the keychain only asked whether it holds a token (`SecretStore::has`), so no unlock is asked and no network either.
   Typed words rank both spaces together; an empty line keeps a few rows for the other space.
   A space it cannot read is logged and lists nothing.
9. Picking one of those rows sets `App::switch` with the MR in it, `Switch::open`, and the next session starts on it.

Finding a merged or closed MR in the palette:

1. After every key or paste, `App::follow_finished_search` reads what the typed text needs, a `FinishedAsk`: words of a title, or the numbers the queue does not hold.
   Under three characters, on commands and in `revu local`, it needs nothing.
2. `App::tick` sends `Action::FindFinished` once typing rested, and waits while the main host's rate limit is low, unless several hosts are asked: `Homes::find_finished` then skips and names one that is; the palette's spinner keeps the ticks close enough.
3. `backend::Homes::find_finished` asks the hosts the queue of that scope asks, through `Forge::finished_titled`, or `Forge::mr` for a number; it sorts them newest first and names the host that failed.
   Over every project, GitHub searches `involves:@me` and `reviewed-by:@me`, and GitLab my own lists: gitlab.com gives up on a title search over all of them.
4. `Incoming::FinishedFound` carries its ask back, and an answer to anything but the text typed now is dropped.
5. `App::palette_candidates` lists what was found after the queue's rows, so the row picked does not move.

Opening a merged or closed MR:

1. `:go` (`App::resolve` in `tui/app/commands.rs`) takes a bare number from the checkout's project, or from the queue outside one; the forge answers whether it is there.
2. A link is read by `mrref::MrLink`, and `Hosts::where_is` gives the host it names: one revu holds no token of is refused there, so no request leaves.
3. `MrState::finished_reason` is the one place that says such an MR takes no approval, merge, title, readiness or suggestion: the keys, the help, the publish box, `revu approve` and `revu merge` all ask it.
   Comments, replies, resolving and reactions ask the forge as on any MR, and its refusal shows.
4. It is read again five times slower (`App::schedule_review`), and its header shows no missing approval and no conflict.
5. Its files are read at commits, never at its branch, so they load once the branch is deleted.
   What needs a branch or a ref in git may fail in git's words: `a` with no worktree on it, and `K` on GitLab once the MR's head ref is gone.
   The daily prune may drop it from the cache while it is on screen: a poll, a save or the next open writes it again.

## Boundaries

- Only `src/forge/<backend>/` sees a GitLab or GitHub field; everything else uses `forge/model/`.
- Only `src/forge/local/` runs the git commands that read a local diff; a key with no use on it says so with `Reach` in `act.rs`, which keys, help and palette read against `act::DiffKind`, which diff is open under the keys (an MR, a worktree, one commit), and `.key.is_local()` says what is not cached.
  A key the forge already refuses on the MR under the keys (`A` where I may not approve, `M` where its verdict says no) says so through `App::refusal`, which `App::reaches` reads too, so the keys, the help (`Line::act`) and the palette leave it out the same way.
- `App::mr_here` is the one answer to "which MR do the keys act on": the row or the step under the cursor, else the open MR; nothing falls back to a row off screen.
  In the diff, while the MR asked for is still loading, it answers none, and `App::refusal` says so for every `Act` whose `Reach` is the MR (`Reach::needs_the_mr`).
  On all tracks, the card of a track acts on an MR only when the last frame drew its number on that card (`Tracks::named_on_cards`).
  An MR that shows on a step on the word of Jev alone is no MR of that step: `enter`, `l`, `o` and `x` reach it, the other keys ask to accept it first.
- What acts on the open MR (`:approve`, `:publish`, `:threads`, `:commits`, `:view`) is refused while the queue or the track beside the diff has the keys on the row of another MR, or of a stack without it: `App::why_not_the_open_mr` says which one is open.
- A command that acts on one MR may name it (`palette::command_on_mr`, `:approve !42`), and never picks another: `App::why_not_the_named_mr` refuses a name that is not the MR it acts on.
  Any other word after a command that takes none is refused by `palette::parse`.
- No review and no new session starts on an MR that merged or closed (`App::finished_reason_of`); `Choice::FindExisting` and `Choice::ExistingSession` still open the one it has, unless it stopped and its folder is gone.
- Side effects live at the edges: `main.rs`, `commands/`, `tui/mod.rs` (the loop and the terminal), `tui/actions.rs` and `tui/backend/` (network, cache, processes).
- `tui/app/` is pure: it reads time from `app.now` and `app.today`, set by the loop, and never does I/O; its tests drive it with keys and `Incoming` values.
- The one exception is `App::new`, which reads the clock once to set `now` and `today` before the loop takes over.
- A program that takes the terminal (`$EDITOR`, the `^v` viewer, an agent session) runs from the loop through `vtui::screen::Screen::lend`, with the key stream paused.
- Secrets are read only in `auth/`, `ai/` and the `login` and `ai` commands, which ask through `commands/prompt.rs`: `revu login` takes a token from `glab`, `gh` or stdin.
- Plan files are untrusted text of the repository: `plans.rs` cleans them as it reads them, and takes no symlink and no path that leaves their folder.
- What a session writes is untrusted: `agent::claude` reads its `state.json` only from the folder its plain id names, follows no link, stops at `MOST_STATE_BYTES`, cleans it like forge text, and takes a file it cannot read for one that says nothing.
  revu never writes there, and no word of a session goes to a forge, a log or a brief; the cache keeps only what opens the session of an MR again (`Kept`: its name, id, folder and pane).
- What a program run through `agent::Run` (git, the agent, a terminal) printed ends its error as a `program::ProgramOutput`: `{:#}` shows it to the reader, cleaned, and the log gets the error through `log::without_output`, which leaves it out.
- Forge text is cleaned once, where `forge::http` decodes it (`sanitize.rs`); the views, `revu show`, the clipboard and the links revu prints use the model as it is and never clean it again.
  The one exception is what mrk draws from Markdown: comrak turns an entity like `&#27;` back into its character, so `tui::prose` cleans every span it draws the same way.
  Code shown for review keeps its hidden characters as markers: the diff fields of an MR and of one commit (`Transport::get_all_with_code`, and `get_pages_with_code` where GitHub pages the files inside the commit), a file at a commit (`Forge::file`, every backend), `revu local`'s diffs (`local::split`) and the suggestion blocks of any string (`review::suggestion::rewrite`); `diff_view::line` paints each marker in the warning colour.
  What revu sends goes through `sanitize::outgoing`, which turns the markers of a suggestion block back into their characters, so a suggestion written over marked lines commits the code it shows.
  `revu local` cleans its branches, paths and repository name like forge text.
- A `claude -p` revu runs (`claude::one_shot`) gets none of the tokens and keys revu reads from its environment; the sessions the reader starts keep them.
- No request with the token follows a redirect; `forge::downloads` alone follows one, once, over `https`, with a client that has no token.
- Secrets are sent only by `forge::http` (to the forge's API host, and its web host for GitHub attachments) and Jev's client.
- A Claude Code session on someone else's MR starts and resumes with `claude::OTHERS_MR`: plan mode, the user's settings alone, no MCP server, so the author's hooks never run as me.
  The worktree revu adds for such an MR marks its branch with `branch.<name>.revuOthersMr` in git's config (`worktree::mark_as_others_mr`); any session started or resumed in a folder on a marked branch is guarded too, from `revu local` or a pick (`worktree::holds_others_mr`, which fails closed).

## Concurrency

- One tokio multi-thread runtime (`#[tokio::main]`).
- The loop is one task with a `tokio::select!` over terminal events, an unbounded `Incoming` channel and a tick; it never awaits the network.
- Each `Action` runs in its own `tokio::spawn` task.
- Blocking work goes to `spawn_blocking` through `blocking::run` (or `backend::run_blocking`, which hands the work its own copy of the backend part it needs): cache reads and writes, agent sessions, usage saves, and decoding a forge answer over 64 KiB (`forge::http`).
- Child programs that answer quickly use `tokio::process`; programs that own the terminal block the loop on purpose.
- A program revu runs for its output (`program::run`, `agent::timed`) leads its own process group, `program::Group`: past its time limit, or `program::AFTER_EXIT` after it exited with its pipes still held open, the whole group is stopped, so a child it left behind never hangs revu.
  Out of the terminal's group, such a program cannot read the terminal, and Ctrl-C does not reach it.

State shared between tasks, and why:

| What | Why |
|---|---|
| `Reviews::opening: Arc<AtomicUsize>` | Loading ahead waits while the reader opens an MR |
| `Reviews::ahead: LoadingAhead` (`Arc<Semaphore>` and `Lanes`) | Plans to load ahead overlap, after each queue answer and each review: together they load 2 MRs at once, and an MR already loading is skipped, not fetched twice |
| `forge::local::Client::choice: Arc<RwLock<Choice>>` | `B` and `I` answer for every clone of the client, since `Forge` methods take only a key; `Action::ChangeLocal` is its one writer |
| `Saves::saved: Arc<Mutex<HashMap<MrKey, u64>>>` | The one lock every `state.json` write takes, the reader's saves and the opened stamp alike; saves finish out of order, and one older than the last is dropped |
| `Saves::changed: Arc<Mutex<HashMap<String, u64>>>` | The same for pins, the queue view and the edits of tracks |
| `Queues::sizes: Arc<Mutex<SizesSeen>>` | Every poll's task gives its rows the sizes known, and counts the rest: none reads a file, asks a size or logs a miss another already did |
| `Drafts::lanes: Lanes` | Draft writes and publishing of one MR run one at a time: on GitHub each reads the pending review, then writes it |
| `Backend::session_lanes: Lanes` | Opening one MR's agent session runs one at a time, so a second open finds the session the first one started |
| `forge::budget::Budget` (atomics) | Every clone of a client shares the rate limit, so the loop shows what the tasks saw |
| GitLab `Client::me: Arc<OnceCell<String>>` | The reader's username is asked once and shared by every clone of the client |
| `Client::downloads: Arc<Downloads>`, on GitHub and GitLab | Read only: the client with no token is shared so the forge client stays cheap to clone |
| `agent::Stop` (`Arc<AtomicBool>`) | The task that waits for an overview or for the listing of the agents stops the program when it is dropped, so quitting revu does not wait for it; `revu tracks` asks for the stop once its queue failed |
| `OtherSpace::Forge::found: Arc<OnceCell<_>>` | Every clone of the backend reads the forge's cached queue from where the first palette found it, once a session |
| `Files::pictures: Arc<Semaphore>` | At most 4 pictures are fetched and decoded at once, so a thread full of screenshots does not hold gigabytes while they decode |
| `TypeSafe::slots: Arc<Semaphore>` | At most 8 Jev requests run at once, across every task that asks |
| `log` subscriber: `Mutex<File>` | Every task writes the one log file |
| `OnceLock` in `syntax`, `review`; `LazyLock` in `act`, `version` | Grammars, hunk colours, the default keys and the version label are built once, on first use; `Reviews::build` colours the first screen of a review ahead, off the loop; a file read whole for `=` and `:context all` (`WholeFile`) comes with its colours made, off the loop too |

## Caching

What the cache holds for users, and where, is in [`docs/concepts.md`](docs/concepts.md).
The internals:

- One folder per host under the platform cache folder (`dirs::cache_dir()/revu`, or `$REVU_CACHE_DIR`), one JSON file per key; `Cache::for_host` takes a `forge::Host`, which parses only a plain `name` or `name:port`, so no folder climbs out.
- Folders are 0700, files 0600, written to a temp name then renamed.
- A cache failure never stops the reader: `backend::read_cache` turns a stopped task into a logged miss, `backend::write_cache` logs a failed write, and an unreadable file is logged then moved aside to `<file>.unreadable`, which nothing reads back.
- `Cache::shared()` is the root, for what belongs to no host: the changelog position, reactions, usage, the last share, the prune stamp, the log.
- Opening an MR paints the cached review at once, then fetches it again; when the head did not move, the diffs are not read again.
- Diffs are keyed by head sha; a file at a sha is cached forever.
- A queue row's size is kept by head sha too, in its MR's folder (`keys::size`): a head that did not move is never counted again.
- One commit's diff is kept with its MR, by its sha, under a name of its own: it never changes, and it goes when the MR's folder is pruned.
- The coverage of an MR is kept by its head and the digest of its diff (`keys::coverage`), and only when it is final (`Coverage::is_final`): a reason why there is none is asked again.
  One that is not final keeps what each job's report says instead (`keys::job_reports`), under the same head and digest, as a report is read for the files of one diff.
  `forge/` knows nothing of that file: `Reviews::coverage` hands it the reports and takes them back.
- Plan files are kept with the id git gives their folder: while it does not move, git is asked for that id and nothing else.
- The tracks of a scope are kept in two files: `keys::tracks` holds only keys, the reader's words, choices and places on the page, and two days (`track/dates.rs`), so a new `FORGE_TEXT` loses none of it, and `keys::unlisted_mrs` the rows of the MRs that left the queue, asked again when missing.
  Those rows are forge text, so each one is in the cache of its own host, which `revu logout` wipes; `track_store::read` puts them together, and the prune keeps a row while the tracks of any host's cache have it.
  `keys::tracks` names the MRs of every host, so `revu logout` also takes those of its host out of the other caches (`track_store::forget_host`).
  The same goes for the pins and the folds of the queue, and for the answers of the ready command, which are dropped whole as their text may link to any host (`commands::login`).
  A revu left open during a logout keeps its token and its rows until it quits, so it can write them back: `revu logout` of that host again, once it is closed, takes them out.
  The daily prune drops a finished stack 30 days after its last MR or edit, and any other track after 180.
  An archived one stays while the file of its plan was there when last read, or an MR of it is not known to be merged.
  That is longer than it shows, as the reader may be away while its MRs are open, and a finished plan with boxes not ticked would come back as not started.
  Stage, turn and what a step frees are never stored.
- What an AI wrote of the tracks is forge text too: `keys::overviews`, one file in the cache of the host of the track, never in `keys::tracks`; the daily prune drops an overview 30 days after it was written.
- Files holding forge text (queue, ready list, plans, MRs of tracks that left the queue, overviews, MR, diffs, one commit's diff, coverage, the reports of its jobs, threads, files at a commit) carry `keys::FORGE_TEXT` in their name: files from before revu cleaned that text are never read, and the forge is asked again.
- Each MR keeps `state.json`: folds, viewed files, the cursor spot, the side-by-side setting.
  It also holds when the reader last had the diff on screen after an agent finished on it (`agent_read_at`): `opened_at` moves with every poll, so it says nothing of what was read.
  With no MR to read, opening the session of the agent from its step reads it: `keys::read_session` keeps when, in one file per session.
- A local diff keeps its `state.json`, which sections are folded and its drafts (`drafts.json`, written under its lock), under `local/`: one head can hold many diffs, so no diff, file or MR of it is cached. `revu logout` wipes `local/` with the host's folder.
- MRs waiting on the reader load ahead, two at a time, so `enter` paints at once.
- Once a day the cache drops MRs the forge says are merged or closed, any MR untouched for 30 days, and, 30 days after they were written, the files set aside as unreadable and the marks of the sessions read on a branch with no MR.

## Where to add things

- **A key**: an `Act` variant, its row in `act.rs` `ROWS` and its line in `HELP`; handle it in the pane's handler in `tui/app/` (`handle_queue_key`, `handle_review_key`, `handle_side_key`); run `UPDATE_DOCS=1 cargo test docs`.
- **An action with a side effect**: an `Action` variant in `tui/app/mod.rs`, its arm in `tui/actions.rs`, the work in the `Backend` part it concerns, and an `Incoming` variant applied in `tui/app/incoming.rs`.
- **A change to a published note**: `Forge` takes the `Note`, whose `NoteKind` tells the backend where the forge holds it; `tui/app/notes.rs` decides whether it is mine to change, a delete asks through `Confirm` and an edit is written as `Input::EditNote`, and the screen changes only once the forge answered.
- **A forge field**: the field in `forge/model/`, filled by both backends in `forge/gitlab/` and `forge/github/`.
- **A command**: a variant in `cli.rs`, a module in `commands/` with `run`, an arm in `main.rs`; run `UPDATE_DOCS=1 cargo test docs`.
- **A source of tracks**: a function in `track/` that returns `Outline`s from values already read, each step after the ones it needs; `from_queue` turns every outline into a `Track`.
- **A move that waits on me**: a `Move` variant with its words and rank in `track/turn.rs`, and the rule that gives it.
- **A word for who moves, how far a step went or what it is to its track**: `Who::words`, `Stage::words` and `Role::words`, which the CLI and the TUI both read.
- **A part of the page of all tracks**: a `TrackRow` variant, its place in `track_rows::rows_of`, and its `Section` with its heading and line in `tui/tracks_view.rs`.
- **A thing to check in a track**: `Track::to_check` in `track/check.rs`; the page and `revu tracks` list what it gives.
- **A look for a step**: a `StepMark` in `tui/app/track_rows.rs`, given by `StepMark::from_step`, its `Glyph` and its dot in `tui/marks.rs`; run `UPDATE_DOCS=1 cargo test docs`.
- **A queue mark**: its `Glyph` in `tui/marks.rs`, under the `Slot` the row keeps for it, set in `Marks::for_row`; run `UPDATE_DOCS=1 cargo test docs`.
- **A config key**: the field in `config/` and a row in `docs::SETTINGS`; a test fails without it.
- **A syntax language**: see `AGENTS.md`.

## Glossary

One word per concept, in code, docs and UI.
The words users see are also in [`docs/concepts.md`](docs/concepts.md).

| Word | Means |
|---|---|
| queue | The list of MRs on the left, grouped in sections |
| section | One group of the queue: `PINNED`, `TO REVIEW`, `MINE`, ...; `forge::Sections` lists them |
| project header | With every project shown, the row over one project's MRs inside a section, folded on its own; `QueueRow::Project` |
| MR | One merge request (a pull request on GitHub), `group/project!42` or `owner/repo#42`; in code an `MrKey` |
| reference | How a forge names an MR by its number: `!42`, or `#42` on GitHub; `forge::Kind::reference` |
| forge | The host's code platform: GitLab or GitHub |
| file | One changed file in the MR diff |
| hunk | One `@@` block inside a file |
| coverage | Which lines of an MR's files the tests of its pipeline ran; `forge::Coverage` |
| coverage bar | The mark of a diff line between its number and its sign: a test ran it, or none did; a line no report names has no bar |
| spec | What an MR was supposed to do: an issue it closes, or a plan or spec file its description names or links to; `agent::spec::Spec` |
| gap | What an MR misses, adds or does another way than its spec; `agent::spec::Gap` |
| stack | One author's MRs that build on each other, each targeting the branch of the one below; `track::stack::Stack` |
| track | A body of work cut in steps: a plan, or a stack; `track::Track` |
| plan | A Markdown file of the repository whose `## Steps` lists the steps of a track; `track::Plan` |
| all tracks | The page over the queue that shows every track, and the steps that wait on me; `tui::app::Tracks` |
| place on the page | Where the reader put a track: its rank among mine, and whether it is in the archive; `track::page_place::PagePlace` |
| my track | A track whose plan I wrote first, or with an MR of mine that does a step; any other is of others; `Track::is_mine` |
| story | What a track's page says of the step under the cursor, beside the graph |
| step | One piece of a track, with its MRs, the steps it needs and the steps it frees; `track::Step` |
| part | A box inside a step, at any depth, which other steps may need by its id; it has no row and counts in no total; `track::plan::parts::Part` |
| memory | Which MRs each track has, the merged ones too, kept in the cache as one record per track; `track::Memory` |
| sighting | What the tracks of a fresh queue change in the memory; `track::Sighting` |
| drift | Where the plan of a track and the forge disagree on a step; `track::Drift` |
| guess | An open MR that probably does a step, which counts for nothing until the reader accepts it; `track::Guess` |
| choice | What the reader said of an MR in a track: it does this step, or it is refused; `track::Choice` |
| about | The one line that says what a track is for, and who wrote it: the reader, its plan, an AI, or nobody, and then it is the facts of its MRs; `Track::about` |
| overview | The line an AI wrote on a track, and those on its steps, marked `✦`; `track::Overview` |
| brief | A step of a plan as text for whoever builds it; `Track::brief` |
| watched session | A session of an agent, what it is doing, and the facts that tie it to an MR or a branch; `agent::Watched`, and `track::StepAgent` once on a step |
| turn | Who moves a step next, and the fact that says so; `track::Turn` |
| commit diff | What one commit changed against its first parent, read in place of the MR's diff and read-only; `tui::app::OneCommit` |
| commit | One commit of the MR's branch, as its forge lists it: a sha, its first parent, a message cut in title and description, the author's name as git holds it; `forge::Commit` |
| change label | How much a hunk or file's change matters: `whitespace`, `formatting`, `edited` or `rewritten`, the worst run deciding; rows draw no word for `edited`, so no label means an ordinary edit; describes the text change only, not its effect, and is display only; `diff::label::ChangeLabel` |
| prose | A Markdown file drawn rendered, block by block |
| line | One diff row with an old and/or new number |
| thread | One discussion, resolvable or not, on a line, a whole file or the MR; `review::Spot` says which |
| outside the diff, outdated | A thread whose line no hunk shows: `outside the diff` while its code is unchanged, `outdated` once it changed; `Thread::off_diff`. GitHub says which (`Note::lines`); on GitLab a position left behind the MR's head means outdated (`Note::lines_state_at`). `off the diff` covers both |
| note | One comment inside a thread |
| draft | A note not yet published, written locally or held by the forge |
| level | How much a comment asks of the author: must fix, should fix or nit; the words it starts with on the forge (`**Must fix:** …`), so it survives a sync and one typed by hand counts; `review::Level` |
| destination | Where a draft goes once published: the MR, a line, or the end of a thread; `review::Destination` |
| auto-merge | The forge merging my MR on its own once its pipeline passes; set and cancelled with `M`, read back as `Mr::auto_merge`; `forge::AutoMerge` |
| merge verdict | What the forge answers to "would you merge this MR now, for me", its project's rules applied; `forge::MergeVerdict` |
| review | The set of drafts, published together with `P` |
| viewed | A file the reviewer marked as read; it folds |
| worktree | One entry of `git worktree list`: on `revu local`, it stands where an MR does |
| space | What a session reads: the forge, or the worktrees of the checkout; `:local` and `:forge` switch it; `tui::app::Space` |
| target | What a local diff compares against, its merge base with `HEAD` being where the diff starts; `B` changes it |
| mark | One glyph a queue row carries to say something about its MR or worktree, in the `Slot` the row keeps for it; `tui::marks::Glyph`. `app::Mark` is Jev's kind of mark, `AgentMark` the session's |
| pin | An MR kept on top of the queue, in `PINNED`, until it is merged or closed |
| mention | Someone wrote my name, or to me, on an MR and I have not answered; a GitLab to-do item of kind `mentioned` or `directly_addressed`; `forge::Mention` |
| username | Who someone is on the forge, their `@` handle: what revu types, copies and sends, and what colours a person; `[display] people` may show their name in its place, `people::Person` |
| jump | A move of the diff's cursor far from where it was (`]n`, `]f`, a search hit, a thread picked in a list, the spot an MR was left on): the next draw leaves the view alone when the row and the thread under it show, else puts the row a third down, higher when the thread needs the room; a step (`j`, a page, the wheel, `G`) only keeps the cursor on screen; `Open::jump_to`, `Open::move_to` |
| sticky header | The file row, and the cursor's hunk row, kept on top of the diff once they scroll off; `tui/app/sticky.rs` |

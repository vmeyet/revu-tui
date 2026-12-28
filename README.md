# revu

Review GitLab merge requests and GitHub pull requests in your terminal, with the keyboard only.

> [!IMPORTANT]
> revu runs on macOS and Linux.
> It is built for personal use: use it at your own risk.

## Install

```sh
brew install vmeyet/tap/revu   # or: cargo install --git https://github.com/vmeyet/revu-tui
revu login --from-glab            # GitLab: reuse the token glab holds
revu login github.com --from-gh   # GitHub: reuse the token gh holds
```

Building with cargo needs Rust 1.92 or newer; brew installs a built binary, on Linux too.
On Linux, the token goes to the Secret Service through `secret-tool`, from `libsecret-tools` on Debian and Ubuntu.
`revu update` installs the latest version later, and ends with what is new for you.
When brew installed revu, `revu update` runs `brew upgrade` for you.

## A 30-second tour

```sh
cd ~/code/widgets   # any checkout of a GitLab or GitHub project
revu
revu 42             # straight into MR 42 of this project, in zen
```

| You see | You do |
|---|---|
| The queue: MRs that wait on you, yours, and the rest of the repo | `j` `k` or the wheel to move, `space` to page, `enter` or a second click to open one, `]m` for the next one |
| The diff of that MR, with folds and syntax colours | `]c` next change, `]n` next open thread, `T` every thread (`m` only yours), `za` fold, `D` side by side, `c` comment on a line, drag to copy code or a comment |
| The track of an MR: the plan or the stack it belongs to, step by step, and who moves each one | `-` from the queue or a diff, `-` again for all tracks, `enter` to go in, `esc` back |
| Your comments, kept as drafts | `P` publishes them all as one review, `M` merges your MR once the forge allows it, from the queue too, `H` marks yours draft or ready |
| Anything else | `⌘K` or `ctrl-k` to search, `?` for the keys where you are, `?` again for every key |

## Learn more

| Page | For |
|---|---|
| [Start here](docs/start.md) | Your first review, step by step |
| [Concepts](docs/concepts.md) | The words revu uses, and how it works |
| [Guides](docs/guides/) | One task per page: review mode, search, tracks, mentions, ready source, share, coverage, zen, phone, AI, agent sessions, your editor, keys, hosts, usage, update |
| [Keys](docs/reference/keys.md), [marks](docs/reference/marks.md), [config](docs/reference/config.md), [commands](docs/reference/commands.md) | Every key, queue mark, setting and command |
| [Troubleshooting](docs/troubleshooting.md) | When something does not work |
| [What's new](CHANGELOG.md) | What changed in each version, and how to use it |

Contributors: read [`ARCHITECTURE.md`](ARCHITECTURE.md), then [`AGENTS.md`](AGENTS.md).

## License

[MIT](LICENSE)

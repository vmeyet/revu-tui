# Start here

Install revu, log in, and publish your first review in five minutes.

## 1. Install

```sh
cargo install --git https://github.com/vmeyet/revu-tui
revu --version
```

You need macOS or Linux, and Rust 1.92 or newer.
On Debian and Ubuntu, cargo also needs `build-essential` for the C parts.
`brew install vmeyet/tap/revu` installs a built binary instead, on both; on Linux it needs glibc 2.34 or newer.

## 2. Log in

Pick the line for your forge.

```sh
revu login --from-glab            # GitLab, with the token glab already holds
revu login github.com --from-gh   # GitHub, with the token gh already holds
revu whoami
```

The token goes to the system's keychain, never to a file: the login keychain on macOS, the Secret Service on Linux.
On Linux, revu reaches it through `secret-tool`, from `libsecret-tools` on Debian and Ubuntu.
With no Secret Service running, on a server or in a container, set `GITLAB_TOKEN` or `GITHUB_TOKEN` instead.
Without `glab` or `gh`, run `revu login` and paste a token.

## 3. Open the queue

```sh
cd ~/code/widgets
revu
```

The left pane is the [queue](concepts.md#queue): the MRs of this repo, in [sections](concepts.md#section).
Move with `j` and `k`.
Press `enter` on an MR to open its diff.

To go straight to one MR, give its number: `revu 42` opens MR 42 of this repo in [zen](guides/zen.md), and `esc` brings the queue back.
`revu acme/widgets!42` and an MR URL work from anywhere.
Quote `'!42'` if you write it that way: bash and zsh read `!` as history.

## 4. Read the diff

In a window under 120 columns the diff takes the whole width and shows one line number per line.
`[tui] narrow_width` moves that limit, see the [config reference](reference/config.md).
`h` or `esc` brings the queue back, and `l` or `enter` hides it again.
Under 70 columns revu shows one page at a time, see [Review from a phone](guides/phone.md).

| Key | Does |
|---|---|
| `]c` `[c` | Next, previous change |
| `tab` | Next file |
| `za` | Fold or unfold the file or change under the cursor |
| `i` | The MR cover: description, checks, reviews, open threads, files |

## 5. Leave a comment

1. Put the cursor on a line of the diff.
2. Press `c`.
3. Type your comment in the box that opens under the line.
4. Press `enter`.

Your comment is now a [draft](concepts.md#draft): only you see it.

## 6. Publish

1. Press `P`.
2. Check the list of drafts.
3. Press `enter`.

Every draft is now public, as one [review](concepts.md#review).

## See also

- [Review and publish](guides/review-and-publish.md), for replies, suggestions and approvals.
- [Keys](reference/keys.md), for every key.
- [Troubleshooting](troubleshooting.md), when a step fails.

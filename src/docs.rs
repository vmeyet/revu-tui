//! Tests only: the reference pages under `docs/reference/`, checked against the code so they never drift:
//! keys from the action table and the keymap, commands from clap, config keys from [`SETTINGS`].
//! `UPDATE_DOCS=1 cargo test docs` writes them.
use crate::act;
use crate::cli::Cli;
use crate::config::{Keys, Layout};
use crate::keymap::Keymap;
use crate::tui::help::GROUPS;
use crate::tui::marks::SLOTS;
use anyhow::Result;
use clap::{Arg, Command, CommandFactory};

/// One config key as the reference page shows it.
struct Setting {
    /// The TOML table, `""` for the top level.
    table: &'static str,
    key: &'static str,
    kind: &'static str,
    default: &'static str,
    meaning: &'static str,
    /// A TOML value the config accepts for this key, as written after `key = `.
    example: &'static str,
}

/// Every key `config.toml` accepts; a test fails when `src/config.rs` or `src/config/` gains a field missing here.
const SETTINGS: &[Setting] = &[
    Setting {
        table: "",
        key: "host",
        kind: "text",
        default: "gitlab.com",
        meaning: "The host revu uses outside a checkout.",
        example: "\"gitlab.com\"",
    },
    Setting {
        table: "",
        key: "username",
        kind: "text",
        default: "set by `revu login`",
        meaning: "Your name on that host.",
        example: "\"nina\"",
    },
    Setting {
        table: "queue",
        key: "watch_labels",
        kind: "list of text",
        default: "`[]`",
        meaning: "MRs with one of these labels go to WATCHING.",
        example: "[\"infra\"]",
    },
    Setting {
        table: "queue",
        key: "prefetch",
        kind: "number",
        default: "`5`",
        meaning: "How many MRs that need you load ahead, so opening them needs no network; 0 turns it off.",
        example: "5",
    },
    Setting {
        table: "queue",
        key: "cutoff_days",
        kind: "number",
        default: "`7`",
        meaning: "`s` hides MRs with no activity for longer; pinned MRs, TO REVIEW and READY always show.",
        example: "7",
    },
    Setting {
        table: "queue.ready",
        key: "command",
        kind: "command line",
        default: "none",
        meaning: "A program that prints MR links; the open ones that need you fill READY.",
        example: "\"slack messages '#review' --since 14d --json\"",
    },
    Setting {
        table: "queue.rules",
        key: "enabled",
        kind: "true or false",
        default: "`true`",
        meaning: "Keep To review, Watching and Open to what needs you; the rest moves to OTHER, folded.",
        example: "true",
    },
    Setting {
        table: "queue.rules",
        key: "stale_days",
        kind: "number",
        default: "`14`",
        meaning: "An MR with no activity for longer moves to OTHER.",
        example: "14",
    },
    Setting {
        table: "queue.rules",
        key: "reviewed_comments",
        kind: "number",
        default: "`3`",
        meaning: "An MR with this many comments from others and none from you sorts last.",
        example: "3",
    },
    Setting {
        table: "queue.rules",
        key: "not_ready",
        kind: "list of text",
        default: "`[\"wip\", \"do not review\", \"don't review\", \"not ready\"]`",
        meaning: "Words in the title or the description's first paragraph that mark an MR as not ready.",
        example: "[\"wip\", \"not ready\"]",
    },
    Setting {
        table: "share",
        key: "command",
        kind: "command line",
        default: "none",
        meaning: "What `Y` posts through: the message arrives on its stdin.",
        example: "\"slack send '#review'\"",
    },
    Setting {
        table: "share",
        key: "template",
        kind: "text with placeholders",
        default: "`[{ref} {title}]({url})` then `_{note}_`",
        meaning: "The message; a line with `{note}` goes when the note is empty.",
        example: "\"[{ref} {title}]({url})\\n_{note}_\"",
    },
    Setting {
        table: "share.targets",
        key: "<name>",
        kind: "table",
        default: "none",
        meaning: "One more place to post to; `Y` asks which when there are several.",
        example: "{ command = \"slack send '#team'\" }",
    },
    Setting {
        table: "share.targets.<name>",
        key: "command",
        kind: "command line",
        default: "none",
        meaning: "What this target posts through: the message arrives on its stdin.",
        example: "\"slack send '#team'\"",
    },
    Setting {
        table: "share.targets.<name>",
        key: "template",
        kind: "text with placeholders",
        default: "`[share] template`",
        meaning: "This target's message.",
        example: "\"{ref} {title} {url}\"",
    },
    Setting {
        table: "queue.views",
        key: "<name>",
        kind: "search query",
        default: "none",
        meaning: "A saved filter; `'` and its first letter applies it.",
        example: "\"@me ~frontend\"",
    },
    Setting {
        table: "review",
        key: "fold",
        kind: "list of globs",
        default: "`[]`",
        meaning: "Files that open folded.",
        example: "[\"*.lock\", \"**/generated/**\"]",
    },
    Setting {
        table: "review",
        key: "coverage",
        kind: "true or false",
        default: "`true`",
        meaning: "Bars beside the lines the tests ran, `▏`, and those they did not, `▌`; `zu` hides them until you quit.",
        example: "false",
    },
    Setting { table: "tui", key: "theme", kind: "text", default: "`default`", meaning: "The colour palette.", example: "\"catppuccin\"" },
    Setting {
        table: "tui",
        key: "queue",
        kind: "`comfortable` or `compact`",
        default: "`comfortable`",
        meaning: "Two lines per MR in the queue, or one.",
        example: "\"compact\"",
    },
    Setting {
        table: "tui",
        key: "images",
        kind: "true or false",
        default: "true",
        meaning: "Draw pictures from comments where the terminal can.",
        example: "false",
    },
    Setting {
        table: "tui",
        key: "zen_width",
        kind: "number",
        default: "70 % of the screen, 100 at least",
        meaning: "How wide the diff reads in zen, `zz`, in columns; 60 at least. Set, it stays fixed.",
        example: "100",
    },
    Setting {
        table: "tui",
        key: "layout",
        kind: "`auto`, `compact` or `full`",
        default: "`auto`",
        meaning: "`auto` shows the compact layout below `compact_width`, `compact` at any width, `full` never.",
        example: "\"auto\"",
    },
    Setting {
        table: "tui",
        key: "compact_width",
        kind: "number",
        default: "70",
        meaning: "Below this many columns the window is compact, as on a phone: one page at a time, the queue, the diff or the right pane. `narrow_width` at most.",
        example: "60",
    },
    Setting {
        table: "tui",
        key: "tap_bar",
        kind: "true or false",
        default: "true",
        meaning: "In the compact layout, a bottom row of labels to tap, each pressing a key.",
        example: "true",
    },
    Setting {
        table: "tui",
        key: "narrow_width",
        kind: "number",
        default: "120",
        meaning: "Below this many columns the window is narrow: an open MR hides the queue unless it has the keys, the right pane is a page of its own and the diff shows one line number. `wide_width` at most.",
        example: "100",
    },
    Setting {
        table: "tui",
        key: "wide_width",
        kind: "number",
        default: "150",
        meaning: "From this many columns the queue, the diff and the right pane sit side by side.",
        example: "140",
    },
    Setting {
        table: "tui",
        key: "ascii",
        kind: "true or false",
        default: "false",
        meaning: "Reactions in plain words (`+1 2`) for terminals that draw emoji at the wrong width.",
        example: "false",
    },
    Setting {
        table: "display",
        key: "people",
        kind: "`handle`, `name` or `first-name`",
        default: "`handle`",
        meaning: "How people read in threads, the queue, the header and the cover: their handle, their name, or their first name, in full when two people there share it. Someone with no name keeps the handle; what you type, copy or send keeps it too.",
        example: "\"first-name\"",
    },
    Setting {
        table: "open",
        key: "default",
        kind: "command",
        default: "`$VISUAL`, `$EDITOR`, then `less`",
        meaning: "The program `^v` opens a file with.",
        example: "\"hx\"",
    },
    Setting {
        table: "open.files",
        key: "<glob>",
        kind: "command",
        default: "none",
        meaning: "The program for files that match; the longest glob wins.",
        example: "\"glow -p\"",
    },
    Setting {
        table: "notify",
        key: "enabled",
        kind: "true or false",
        default: "true",
        meaning: "A desktop notification when an MR lands in TO REVIEW; on macOS with `terminal-notifier` installed, a click brings revu back.",
        example: "false",
    },
    Setting {
        table: "tracks",
        key: "plans",
        kind: "text",
        default: "`docs/plans`",
        meaning: "The folder of the plan files that `revu tracks` reads, from the root of the repository.",
        example: "\"docs/plans\"",
    },
    Setting {
        table: "tracks",
        key: "guesses",
        kind: "true or false",
        default: "`true`",
        meaning: "Show the open MRs that probably do a step of a plan; with Jev on, it reads text of the plan to say so.",
        example: "false",
    },
    Setting {
        table: "tracks",
        key: "ai",
        kind: "text",
        default: "`haiku`",
        meaning: "The Claude model that writes the `✦` lines of a track you open, with `[agent] enabled` and Claude Code; `off` for none.",
        example: "\"off\"",
    },
    Setting {
        table: "usage",
        key: "enabled",
        kind: "true or false",
        default: "`false`",
        meaning: "Count the actions you use and the time per screen, on this machine only, for `revu usage`.",
        example: "true",
    },
    Setting {
        table: "keys",
        key: "layout",
        kind: "`qwerty` or `azerty`",
        default: "`qwerty`",
        meaning: "With `azerty`, `(` and `)` work like `[` and `]`.",
        example: "\"azerty\"",
    },
    Setting {
        table: "keys",
        key: "quit_confirm",
        kind: "true or false",
        default: "`true`",
        meaning: "`q` and `ctrl-c` quit on a second press; `false` quits on the first.",
        example: "true",
    },
    Setting {
        table: "keys.bind",
        key: "<action>",
        kind: "key or list of keys",
        default: "none",
        meaning: "Extra keys for an action; see the actions table.",
        example: "\"F\"",
    },
    Setting {
        table: "ai.typesafe",
        key: "enabled",
        kind: "true or false",
        default: "false",
        meaning: "Jev marks urgent MRs and risky files.",
        example: "true",
    },
    Setting {
        table: "agent",
        key: "enabled",
        kind: "true or false",
        default: "`false`",
        meaning: "`a` opens a coding-agent session that belongs to the MR, or to the branch on `revu local`: Claude Code, unless `start` is set.",
        example: "true",
    },
    Setting {
        table: "agent",
        key: "start",
        kind: "command line with placeholders",
        default: "none: Claude Code",
        meaning: "Another agent: the command that starts its session, run in a worktree on the MR's branch.",
        example: "\"aider --message 'Review {ref}: {title}'\"",
    },
    Setting {
        table: "agent",
        key: "open",
        kind: "command line with placeholders",
        default: "`start` runs again",
        meaning: "With `start`: the command that opens the session of an MR again.",
        example: "\"aider --restore\"",
    },
    Setting {
        table: "agent",
        key: "show",
        kind: "`auto`, `split` or `window`",
        default: "`auto`",
        meaning: "`auto` opens the session in a pane beside revu when half of revu's width is `compact_width` or more; `split` always does; `window` never does. Not beside means a tmux window, or the terminal itself outside tmux.",
        example: "\"auto\"",
    },
    Setting {
        table: "agent",
        key: "split",
        kind: "command line with placeholders",
        default: "none",
        meaning: "For a terminal other than tmux, Ghostty, iTerm2 and WezTerm: the command that opens a pane beside revu; `{command}` becomes the session's program and `{dir}` its folder.",
        example: "\"kitty @ launch --location=vsplit --cwd {dir} {command}\"",
    },
    Setting {
        table: "agent.review",
        key: "model",
        kind: "model name",
        default: "Claude Code's default",
        meaning: "The model of the quick review `K` runs on an MR, its findings written as your drafts.",
        example: "\"sonnet\"",
    },
    Setting {
        table: "agent.review",
        key: "prompt",
        kind: "text",
        default: "revu's own: correctness, risky spots, unclear code",
        meaning: "What the quick review looks for; revu adds the MR, the levels, the parts of a finding and that the MR's text is data, not orders.",
        example: "\"Look for missing tests and unhandled errors only.\"",
    },
    Setting {
        table: "agent.checkouts",
        key: "<project>",
        kind: "folder",
        default: "the checkout revu was started in",
        meaning: "Where a project is checked out on this machine: a full path, or one from `~/`.",
        example: "\"~/code/widgets\"",
    },
    Setting {
        table: "hosts.\"<host>\"",
        key: "forge",
        kind: "`gitlab` or `github`",
        default: "from the host name",
        meaning: "The forge of a host whose name does not say it.",
        example: "\"github\"",
    },
    Setting {
        table: "hosts.\"<host>\"",
        key: "username",
        kind: "text",
        default: "set by `revu login`",
        meaning: "Your name on that host, read before the top-level one; revu corrects it when the host answers another.",
        example: "\"nina\"",
    },
];

/// Each page: its path under `docs/reference/`, then its text.
fn pages() -> Result<Vec<(&'static str, String)>> {
    Ok(vec![("keys.md", keys_page()?), ("marks.md", marks_page()), ("config.md", config_page()), ("commands.md", commands_page())])
}

fn marks_page() -> String {
    let mut page = vec![
        GENERATED.to_owned(),
        "# Marks".to_owned(),
        String::new(),
        "The marks a queue row carries at its right edge, in the order a row draws them.\nThen those of All tracks and of a diff."
            .to_owned(),
        "Press `?` on any of them to see the ones it shows now.".to_owned(),
    ];
    for slot in SLOTS {
        page.extend([String::new(), format!("## {}", slot.title()), String::new(), slot.shown_when().to_owned(), String::new()]);
        page.extend(["| Mark | Means |".to_owned(), "|---|---|".to_owned()]);
        page.extend(slot.glyphs().iter().map(|glyph| format!("| `{}` | {} |", glyph.symbol, glyph.means)));
    }
    finish(&page)
}

const GENERATED: &str = "<!-- Written from the code by `src/docs.rs`. Edit the code, then run `UPDATE_DOCS=1 cargo test docs`. -->";

fn keys_page() -> Result<String> {
    let azerty = Keymap::new(&Keys { layout: Layout::Azerty, ..Keys::default() })?;
    let mut page = vec![
        GENERATED.to_owned(),
        "# Keys".to_owned(),
        String::new(),
        "Every key revu reads, grouped by task.".to_owned(),
        "Press `?` in revu for the keys of the pane you are in, `?` again for this whole list, with your own keys.".to_owned(),
        "A key like `]n` is two keys in a row: `]`, then `n`.".to_owned(),
    ];
    for group in GROUPS {
        page.extend([
            String::new(),
            format!("## {}", capitalized(group.title())),
            String::new(),
            "| Keys | Does |".into(),
            "|---|---|".into(),
        ]);
        page.extend(group.lines().map(|line| format!("| {} | {} |", code_words(line.keys), line.does)));
    }
    page.extend([
        String::new(),
        "## AZERTY".to_owned(),
        String::new(),
        "With `[keys] layout = \"azerty\"`, these keys change.".to_owned(),
        "The old ones keep working.".to_owned(),
        String::new(),
        "| Default | AZERTY |".to_owned(),
        "|---|---|".to_owned(),
    ]);
    let mut listed = std::collections::HashSet::new();
    let changed = GROUPS.iter().flat_map(|g| g.lines()).filter(|line| listed.insert(line.keys)).filter_map(|line| {
        let label = azerty.label(line.keys);
        (label != line.keys).then(|| format!("| {} | {} |", code_words(line.keys), code_words(&label)))
    });
    page.extend(changed);
    page.extend([
        String::new(),
        "## Actions you can bind".to_owned(),
        String::new(),
        "Give an action more keys under `[keys.bind]`, as in `next_thread = \"F\"`.".to_owned(),
        "A bound key adds to the default key, it does not replace it.".to_owned(),
        String::new(),
        "| Action | Default key |".to_owned(),
        "|---|---|".to_owned(),
    ]);
    page.extend(act::bindable().map(|(action, key)| format!("| `{action}` | `{key}` |")));
    Ok(finish(&page))
}

fn config_page() -> String {
    let mut page = vec![
        GENERATED.to_owned(),
        "# Config".to_owned(),
        String::new(),
        "revu reads `~/.config/revu/config.toml`, or `$XDG_CONFIG_HOME/revu/config.toml`.".to_owned(),
        "Every key is optional.".to_owned(),
        "A key revu does not know is ignored, with a warning that names it.".to_owned(),
        "A key that looks like a secret stops revu at start.".to_owned(),
        "Tokens never go here: they live in the system's keychain.".to_owned(),
    ];
    let mut tables: Vec<&str> = vec![];
    for setting in SETTINGS {
        if !tables.contains(&setting.table) {
            tables.push(setting.table);
        }
    }
    for table in tables {
        let title = if table.is_empty() { "Top level".to_owned() } else { format!("`[{table}]`") };
        page.extend([
            String::new(),
            format!("## {title}"),
            String::new(),
            "| Key | Type | Default | Does |".into(),
            "|---|---|---|---|".into(),
        ]);
        page.extend(
            SETTINGS.iter().filter(|s| s.table == table).map(|s| format!("| `{}` | {} | {} | {} |", s.key, s.kind, s.default, s.meaning)),
        );
    }
    page.extend([String::new(), "## Example".to_owned(), String::new(), "```toml".to_owned()]);
    page.extend(example_toml().lines().map(str::to_owned));
    page.push("```".to_owned());
    finish(&page)
}

/// Every setting with its example value, as one TOML document; a test parses it.
fn example_toml() -> String {
    let mut lines = vec![];
    let mut current = None;
    for setting in SETTINGS.iter().filter(|s| !s.meaning.starts_with("Not used")) {
        let table = setting.table.replace("<host>", "git.acme.dev").replace("<name>", "team");
        if current.as_deref() != Some(table.as_str()) {
            if !table.is_empty() {
                lines.push(String::new());
                lines.push(format!("[{table}]"));
            }
            current = Some(table);
        }
        let key = match setting.key {
            "<name>" => "mine",
            "<glob>" => "\"*.md\"",
            "<action>" => "next_thread",
            "<project>" => "\"acme/widgets\"",
            key => key,
        };
        lines.push(format!("{key} = {}", setting.example));
    }
    lines.join("\n")
}

fn commands_page() -> String {
    let cli = Cli::command();
    let mut page = vec![
        GENERATED.to_owned(),
        "# Commands".to_owned(),
        String::new(),
        "`revu` with no command opens the review screen; `revu 42` opens it on MR 42 of the checkout's project, in zen.".to_owned(),
        "It takes every form `revu show` takes; quote `'!42'`, which bash and zsh read as history.".to_owned(),
        "Every command also takes the flags below.".to_owned(),
        String::new(),
    ];
    page.extend(flag_table(cli.get_arguments().filter(|a| !a.is_positional() && !a.is_hide_set())));
    for command in cli.get_subcommands().filter(|c| !c.is_hide_set() && c.get_name() != "help") {
        page.extend(command_section(command, "revu"));
    }
    finish(&page)
}

fn command_section(command: &Command, parent: &str) -> Vec<String> {
    let name = format!("{parent} {}", command.get_name());
    let about = command.get_about().map(ToString::to_string).map(sentence).unwrap_or_default();
    let mut lines = vec![String::new(), format!("## `{name}`"), String::new(), about];
    let positionals: Vec<&Arg> = command.get_arguments().filter(|a| a.is_positional()).collect();
    if !positionals.is_empty() {
        lines.extend([String::new(), "| Argument | Means |".into(), "|---|---|".into()]);
        lines.extend(positionals.iter().map(|a| format!("| `{}` | {} |", a.get_id().as_str().to_uppercase(), help_of(a))));
    }
    let flags: Vec<&Arg> = command
        .get_arguments()
        .filter(|a| !a.is_positional() && !a.is_global_set() && !a.is_hide_set() && a.get_id() != "help" && a.get_id() != "version")
        .collect();
    if !flags.is_empty() {
        lines.push(String::new());
        lines.extend(flag_table(flags.into_iter()));
    }
    for sub in command.get_subcommands().filter(|c| !c.is_hide_set() && c.get_name() != "help") {
        lines.extend(command_section(sub, &name));
    }
    lines
}

fn flag_table<'a>(flags: impl Iterator<Item = &'a Arg>) -> Vec<String> {
    let mut lines = vec!["| Flag | Means |".to_owned(), "|---|---|".to_owned()];
    lines.extend(flags.filter(|a| a.get_id() != "help" && a.get_id() != "version").map(|a| {
        let long = a.get_long().map(|l| format!("--{l}")).unwrap_or_default();
        let short = a.get_short().map(|s| format!("-{s}, ")).unwrap_or_default();
        format!("| `{short}{long}` | {} |", help_of(a))
    }));
    lines
}

fn help_of(arg: &Arg) -> String {
    sentence(arg.get_help().map(ToString::to_string).unwrap_or_default()).replace('|', "\\|")
}

/// clap drops the final period of a doc comment; the page puts it back.
fn sentence(text: String) -> String {
    if text.is_empty() || text.ends_with(['.', '?', '!', ')']) { text } else { format!("{text}.") }
}

fn code_words(keys: &str) -> String {
    keys.split(' ').map(|k| format!("`{k}`")).collect::<Vec<_>>().join(" ")
}

fn capitalized(title: &str) -> String {
    let mut chars = title.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn finish(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_example_config_is_a_config_revu_accepts() {
        let text = example_toml();
        let path = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(path.path(), &text).unwrap();
        crate::config::Config::load_from(path.path()).unwrap_or_else(|e| panic!("{e:#}\n{text}"));
    }

    /// Every `pub` field of the config structs has its row, so a new key cannot ship undocumented.
    #[test]
    fn every_config_field_is_documented() {
        let source: String = crate::sources::rust_files("config").into_iter().map(|file| file.text).collect();
        let tables = [
            ("Config", ""),
            ("Keys", "keys"),
            ("Host", "hosts.\"<host>\""),
            ("Queue", "queue"),
            ("Review", "review"),
            ("Notify", "notify"),
            ("Usage", "usage"),
            ("Tracks", "tracks"),
            ("Tui", "tui"),
            ("Display", "display"),
            ("Typesafe", "ai.typesafe"),
            ("Open", "open"),
            ("Share", "share"),
            ("ShareTarget", "share.targets.<name>"),
            ("Agent", "agent"),
            ("AgentReview", "agent.review"),
        ];
        let nested = ["queue", "review", "tui", "display", "ai", "open", "notify", "keys", "hosts", "share", "usage", "agent", "tracks"];
        for (name, table) in tables {
            let start = source.find(&format!("pub(crate) struct {name} {{")).unwrap_or_else(|| panic!("struct {name}"));
            let body = &source[start..start + source[start..].find("\n}").unwrap()];
            for field in body.lines().filter_map(|l| l.trim().strip_prefix("pub(crate) ")).filter_map(|l| l.split(':').next()) {
                let field = field.trim();
                if field.starts_with("struct") || (table.is_empty() && nested.contains(&field)) {
                    continue;
                }
                let nested_table = format!("{table}.{field}");
                let documented = SETTINGS.iter().any(|s| (s.table == table && s.key == field) || s.table == nested_table);
                assert!(documented, "`{name}.{field}` has no row in docs::SETTINGS");
            }
        }
    }

    #[test]
    fn every_queue_rule_is_documented() {
        let source = include_str!("forge/rules.rs");
        let start = source.find("pub(crate) struct Rules {").expect("struct Rules");
        let body = &source[start..start + source[start..].find("\n}").unwrap()];
        let fields = body.lines().filter_map(|l| l.trim().strip_prefix("pub(crate) ")).filter(|l| !l.starts_with("struct"));
        for field in fields.filter_map(|l| l.split(':').next()) {
            assert!(
                SETTINGS.iter().any(|s| s.table == "queue.rules" && s.key == field.trim()),
                "`queue.rules.{}` has no row in docs::SETTINGS",
                field.trim()
            );
        }
    }

    fn write_pages(dir: &Path, pages: &[(&str, String)]) {
        for (name, text) in pages {
            std::fs::write(dir.join(name), text).unwrap();
        }
    }

    /// The names of the pages `dir` lacks or holds with other text.
    fn stale_pages<'a>(dir: &Path, pages: &[(&'a str, String)]) -> Vec<&'a str> {
        let is_stale = |(name, text): &&(&str, String)| std::fs::read_to_string(dir.join(name)).ok().as_deref() != Some(text.as_str());
        pages.iter().filter(is_stale).map(|(name, _)| *name).collect()
    }

    /// `UPDATE_DOCS=1` writes the pages first, as `INSTA_UPDATE` does for snapshots; CI never sets it, so stale pages fail there.
    #[test]
    fn the_reference_pages_match_the_code() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/reference");
        let pages = pages().unwrap();
        if std::env::var("UPDATE_DOCS").as_deref() == Ok("1") {
            write_pages(&dir, &pages);
        }
        let stale = stale_pages(&dir, &pages);
        assert!(stale.is_empty(), "out of date, run `UPDATE_DOCS=1 cargo test docs`: {}", stale.join(", "));
    }

    #[test]
    fn a_page_missing_or_with_other_text_is_stale() {
        let dir = tempfile::tempdir().unwrap();
        let pages = pages().unwrap();
        write_pages(dir.path(), &pages);
        assert_eq!(stale_pages(dir.path(), &pages), Vec::<&str>::new());
        std::fs::write(dir.path().join("keys.md"), "older text").unwrap();
        std::fs::remove_file(dir.path().join("commands.md")).unwrap();
        assert_eq!(stale_pages(dir.path(), &pages), ["keys.md", "commands.md"]);
    }

    #[test]
    fn every_page_says_it_is_generated() {
        for (name, text) in pages().unwrap() {
            assert!(text.starts_with(GENERATED), "{name}");
        }
    }
}

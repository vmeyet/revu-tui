//! The palette, `ctrl-k` or `⌘k`: one box that finds MRs or runs commands, picked by the first
//! character as VS Code does. Nothing typed finds MRs (`@author`, `!42`, `~label` narrow them, see
//! `query`), `>` runs commands. `:` opens it on commands, with fuzzy tab completion, a ghost
//! suggestion and history.
use crate::act::{self, Act, Verb};
use crate::forge::{MrKey, Title};
use crate::track::TrackField;
use crate::tui::app::Space;
use vtui::palette::typed::{Setting, TypedLine, Typing, unknown_verb};

/// What the palette searches, from the first character typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Mrs,
    Commands,
    /// The agent sessions that could be an MR's, `a`.
    Sessions,
}

impl vtui::palette::Mode for Mode {
    fn switched_by(self, first: char) -> Option<Self> {
        (self == Mode::Mrs && first == '>').then_some(Mode::Commands)
    }

    fn takes_commands(self) -> bool {
        self == Mode::Commands
    }
}

/// The palette over revu's modes.
pub(crate) type Palette = vtui::palette::Palette<Mode>;

impl Mode {
    /// The character that switches to this mode, and the word the prompt shows.
    pub(crate) fn prompt(self) -> (&'static str, &'static str) {
        match self {
            Mode::Mrs => ("", "MRs · @author !42 ~label draft:no"),
            Mode::Commands => (">", "commands"),
            Mode::Sessions => ("", "sessions of this checkout"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Mr(MrKey),
    /// An MR of the other space: picking it switches space and opens it.
    OtherSpace(MrKey),
    /// An agent session, by its index in the list `a` found; `None` for a new one.
    Session(Option<usize>),
}

/// What a row of the palette stands for, whichever its mode lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaletteRow {
    Target(Target),
    /// A command, by its word.
    Command(&'static str),
}

/// One row of the palette's list: what it shows, and where `enter` goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) label: String,
    /// Dim text after the label: the author of an MR, or the space of an MR of the other one.
    pub(crate) detail: String,
    pub(crate) target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Open an MR: `!42`, `#42`, `42`, `group/project!42`, `owner/repo#42`, or its link.
    Go(String),
    /// `:copy`: the link `o` would open, on the clipboard.
    Copy,
    Approve,
    Publish,
    /// `:threads`: every conversation of the MR in the right pane, as `T` does.
    Threads,
    /// `:commits`: the commits of the MR in the right pane, as `L` does.
    Commits,
    /// `:tracks`: all tracks, as `-` does.
    Tracks,
    Set {
        key: String,
        value: String,
    },
    /// The file in the reader's program: nothing for the cursor's file, `old` for its base version, or `path[:line]`.
    View(String),
    /// `:context all`: the whole file under the cursor, its hunks in place.
    WholeFile,
    /// `:context`: the hunks of that file alone.
    HunksAlone,
    /// `:ai off`: no more AI calls this session.
    AiOff,
    /// `:ai on`: back to what the config switched on.
    AiOn,
    /// `:share [target]`: post the MR through a `[share]` command, after a preview.
    Share(Option<String>),
    /// `:session`: the agent session of the MR, as `a` does.
    Session,
    /// `:session pick`: the list of sessions, to change which one belongs to the MR or the branch.
    SessionPick,
    /// `:review`: the agent's quick review of the MR, as `K` does.
    QuickReview,
    /// `:news`: what changed in revu, version by version.
    News,
    /// `:target main`: a local diff compares against this.
    Target(String),
    /// `:send`: every draft of the worktree to its branch's agent session, as `P` does on `revu local`.
    Send,
    /// `:title Count the widgets`: a new title for my MR under the cursor.
    Title(Title),
    /// `:name Bulk export` and `:describe …`: the reader's words on the track under the cursor.
    EditTrack {
        field: TrackField,
        text: String,
    },
    /// `:local` and `:forge`: the other space, in the same screen.
    Switch(Space),
    Quit,
}

impl Command {
    /// The action the command is counted and listed as.
    pub(crate) fn act(&self) -> Act {
        match self {
            Self::Go(_) => Act::GoCommand,
            Self::Copy => Act::CopyCommand,
            Self::Approve => Act::ApproveCommand,
            Self::Publish => Act::PublishCommand,
            Self::Threads => Act::ThreadsCommand,
            Self::Commits => Act::CommitsCommand,
            Self::Tracks => Act::TracksCommand,
            Self::Set { .. } => Act::SetCommand,
            Self::View(_) => Act::ViewCommand,
            Self::WholeFile | Self::HunksAlone => Act::ContextCommand,
            Self::AiOff | Self::AiOn => Act::AiCommand,
            Self::Share(_) => Act::ShareCommand,
            Self::Session | Self::SessionPick => Act::SessionCommand,
            Self::QuickReview => Act::QuickReviewCommand,
            Self::News => Act::NewsCommand,
            Self::Target(_) => Act::TargetCommand,
            Self::Send => Act::SendCommand,
            Self::Title(_) => Act::TitleCommand,
            Self::EditTrack { field: TrackField::Name, .. } => Act::NameCommand,
            Self::EditTrack { field: TrackField::Description, .. } => Act::DescribeCommand,
            Self::Switch(Space::Local) => Act::LocalCommand,
            Self::Switch(Space::Forge) => Act::ForgeCommand,
            Self::Quit => Act::QuitCommand,
        }
    }

    /// Whether it acts on one MR and takes nothing else, so an MR typed after it can only be that one.
    fn may_name_its_mr(&self) -> bool {
        matches!(self, Self::Approve | Self::Publish | Self::Threads | Self::Commits | Self::QuickReview | Self::Copy)
    }

    /// Whether it reads what is typed after its word; for the others, anything there is refused.
    fn takes_an_argument(&self) -> bool {
        matches!(
            self,
            Self::Go(_)
                | Self::Set { .. }
                | Self::View(_)
                | Self::WholeFile
                | Self::AiOff
                | Self::AiOn
                | Self::Share(_)
                | Self::SessionPick
                | Self::Target(_)
                | Self::Title(_)
                | Self::EditTrack { .. }
        )
    }
}

/// revu's commands that match what is typed, best first.
pub(super) fn verbs_for(input: &str, offered: impl Fn(Act) -> bool) -> Vec<Verb> {
    vtui::palette::verbs_for(input, act::verbs_where(offered))
}

/// A command that acts on one MR, and the MR as typed after it: `:approve !42`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CommandOnMr<'a> {
    pub(super) command: Command,
    pub(super) reference: &'a str,
}

/// `None` for a command that takes no MR after it, and for one with nothing after it.
pub(super) fn command_on_mr(line: &str) -> Option<CommandOnMr<'_>> {
    let TypedLine { verb, rest: reference, .. } = TypedLine::read(line);
    let command = parse(verb).ok().filter(Command::may_name_its_mr)?;
    (!reference.is_empty()).then_some(CommandOnMr { command, reference })
}

pub(crate) fn parse(line: &str) -> Result<Command, String> {
    let typed = TypedLine::read(line);
    let TypedLine { verb, rest, .. } = typed;
    let command = parse_typed(typed)?;
    if rest.is_empty() || command.takes_an_argument() { Ok(command) } else { Err(format!(":{verb} takes nothing after it")) }
}

fn parse_typed(typed: TypedLine<'_>) -> Result<Command, String> {
    let TypedLine { verb, rest, .. } = typed;
    match verb {
        "" => Err("type a command, tab completes".into()),
        "go" | "g" if rest.is_empty() => Err(":go needs an MR, like !42".into()),
        "go" | "g" => Ok(Command::Go(rest.to_owned())),
        "copy" => Ok(Command::Copy),
        "approve" | "a" => Ok(Command::Approve),
        "publish" | "p" => Ok(Command::Publish),
        "threads" => Ok(Command::Threads),
        "commits" => Ok(Command::Commits),
        "tracks" => Ok(Command::Tracks),
        "set" => {
            let Some(Setting { key, value }) = typed.setting() else { return Err(":set needs key=value, e.g. theme=nord".into()) };
            Ok(Command::Set { key: key.to_owned(), value: value.to_owned() })
        }
        "view" | "v" => Ok(Command::View(rest.to_owned())),
        "context" if rest.is_empty() => Ok(Command::HunksAlone),
        "context" if rest == "all" => Ok(Command::WholeFile),
        "context" => Err(":context or :context all".into()),
        "ai" if rest == "off" => Ok(Command::AiOff),
        "ai" if rest == "on" => Ok(Command::AiOn),
        "ai" => Err(":ai off or :ai on".into()),
        "share" => Ok(Command::Share((!rest.is_empty()).then(|| rest.to_owned()))),
        "session" if rest.is_empty() => Ok(Command::Session),
        "session" if rest == "pick" => Ok(Command::SessionPick),
        "session" => Err(":session or :session pick".into()),
        "review" => Ok(Command::QuickReview),
        "news" => Ok(Command::News),
        "target" if rest.is_empty() => Err(":target needs a branch, like main".into()),
        "target" => Ok(Command::Target(rest.to_owned())),
        "send" => Ok(Command::Send),
        "title" => Title::parse(rest).map(Command::Title).ok_or_else(|| ":title needs the new title".into()),
        "name" => Ok(Command::EditTrack { field: TrackField::Name, text: rest.to_owned() }),
        "describe" => Ok(Command::EditTrack { field: TrackField::Description, text: rest.to_owned() }),
        "quit" | "q" | "exit" => Ok(Command::Quit),
        word => Space::from_word(word).map(Command::Switch).ok_or_else(|| unknown_verb(word, act::verbs().map(|verb| verb.word))),
    }
}

/// What the token under the cursor can complete to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slot {
    Verb,
    Mr,
    Setting,
    Theme,
    /// `old` or a file of the open MR.
    File,
    /// `pick`.
    Session,
    /// `all`.
    Context,
    Free,
}

pub(crate) fn slot(line: &str) -> Slot {
    let TypedLine { verb, typing, .. } = TypedLine::read(line);
    let Typing::Argument(argument) = typing else { return Slot::Verb };
    match (verb, argument) {
        ("go" | "g", 0) => Slot::Mr,
        ("set", 0) if line.contains("theme=") => Slot::Theme,
        ("set", 0) => Slot::Setting,
        ("view" | "v", 0) => Slot::File,
        ("session", 0) => Slot::Session,
        ("context", 0) => Slot::Context,
        _ => Slot::Free,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act::DiffKind;
    use vtui::toward::Toward;

    fn typed(text: &str) -> Palette {
        let mut p = Palette::new(Mode::Commands, vec![]);
        text.chars().for_each(|c| p.type_char(c));
        p
    }

    #[test]
    fn a_command_is_the_act_of_its_verb() {
        for verb in act::verbs() {
            let command = ["", " off", " x=y"].iter().find_map(|argument| parse(&format!("{}{argument}", verb.word)).ok()).unwrap();
            assert_eq!(command.act().row().verb, Some(verb), "{}", verb.word);
        }
    }

    #[test]
    fn parses_verbs_and_aliases() {
        assert_eq!(parse(":go !42"), Ok(Command::Go("!42".into())));
        assert_eq!(parse("g acme/widgets!42"), Ok(Command::Go("acme/widgets!42".into())));
        assert_eq!(parse("set theme=nord"), Ok(Command::Set { key: "theme".into(), value: "nord".into() }));
        assert_eq!(parse(":threads"), Ok(Command::Threads));
        assert_eq!(parse(":commits"), Ok(Command::Commits));
        assert_eq!(parse(":news"), Ok(Command::News));
        assert_eq!(parse(":session"), Ok(Command::Session));
        assert_eq!(parse("session "), Ok(Command::Session));
        assert_eq!(parse("session pick"), Ok(Command::SessionPick));
        assert_eq!(parse(":context"), Ok(Command::HunksAlone));
        assert_eq!(parse("context all"), Ok(Command::WholeFile));
        assert_eq!(parse("q"), Ok(Command::Quit));
        assert_eq!(parse("view old"), Ok(Command::View("old".into())));
        assert_eq!(parse("v src/a.rs:42"), Ok(Command::View("src/a.rs:42".into())));
        assert_eq!(parse("view"), Ok(Command::View(String::new())));
        assert_eq!(parse("title Count the widgets"), Ok(Command::Title(Title::parse("Count the widgets").unwrap())));
    }

    #[test]
    fn a_verb_that_only_repeated_a_key_is_unknown() {
        for line in ["open", "o", "merge", "ready", "all", "*", "pin", "unpin", "help", "h", "?"] {
            assert!(parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn errors_are_helpful() {
        assert_eq!(parse("go"), Err(":go needs an MR, like !42".into()));
        assert!(parse("aprove").unwrap_err().contains("did you mean :approve"));
        assert_eq!(parse("set theme"), Err(":set needs key=value, e.g. theme=nord".into()));
        assert_eq!(parse("session pikc"), Err(":session or :session pick".into()));
        assert_eq!(parse("context 20"), Err(":context or :context all".into()));
        assert_eq!(parse("title   "), Err(":title needs the new title".into()));
    }

    #[test]
    fn slots_follow_the_verb() {
        assert_eq!(slot("pu"), Slot::Verb);
        assert_eq!(slot("go "), Slot::Mr);
        assert_eq!(slot("set "), Slot::Setting);
        assert_eq!(slot("set theme=to"), Slot::Theme);
        assert_eq!(slot("session "), Slot::Session);
        assert_eq!(slot("context "), Slot::Context);
        assert_eq!(slot("go !42 more"), Slot::Free);
    }

    #[test]
    fn tab_cycles_and_the_ghost_suggests() {
        let verbs: Vec<String> = act::verbs().map(|verb| verb.word.to_owned()).collect();
        let mut p = typed("pu");
        assert_eq!(p.ghost(&verbs).as_deref(), Some("blish"));
        p.accept(&verbs);
        assert_eq!(p.input(), "publish ");
        let mrs = vec!["!42".to_owned(), "!41".to_owned()];
        let mut p = typed("go 4");
        p.complete(&mrs, Toward::Next);
        assert_eq!(p.input(), "go !42 ");
        assert!(p.hint().unwrap().starts_with("[!42]"));
        p.complete(&mrs, Toward::Next);
        assert_eq!(p.input(), "go !41 ");
    }

    #[test]
    fn the_first_character_picks_the_mode_and_backspace_steps_back() {
        let mut p = Palette::default();
        p.type_char('>');
        assert_eq!((p.mode, p.input()), (Mode::Commands, ""));
        p.type_char('>');
        assert_eq!(p.input(), ">", "only the first character switches");
        assert!(p.backspace() && p.backspace());
        assert_eq!(p.mode, Mode::Mrs, "an empty line steps back to MRs");
        assert!(!p.backspace(), "nothing left: the palette closes");
        p.type_char('/');
        assert_eq!((p.mode, p.input()), (Mode::Mrs, "/"), "a slash is typed like any letter");
        let mut p = Palette::default();
        p.type_char('@');
        assert_eq!((p.mode, p.input()), (Mode::Mrs, "@"), "@ ! # ~ narrow MRs, they are no modes");
    }

    #[test]
    fn the_command_list_follows_the_typed_verb() {
        let on_mr = |act: Act| act.row().reach.serves(DiffKind::Mr);
        assert_eq!(verbs_for("", on_mr).len(), act::verbs_where(on_mr).count().min(vtui::palette::MAX_SHOWN));
        assert_eq!(verbs_for("pub", on_mr).first().map(|verb| verb.word), Some("publish"));
        assert_eq!(verbs_for("go !42", on_mr).first().map(|verb| verb.word), Some("go"));
        assert!(typed("pu").naming_command() && !typed("go !4").naming_command());
    }
}

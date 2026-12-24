//! `a` and `:session`: the coding-agent session that belongs to an MR, or to a branch on `revu local`, found or
//! started, then shown.
//! Claude Code is the built-in agent (`claude.rs`); `[agent] start` names another one (`custom.rs`).
//! Every program runs through [`Run`], which also says whether a folder is there, so a test never starts a
//! session, a tmux window or a git command, and never reads the disk for a session's folder.
mod claude;
mod custom;
mod finding;
mod place;
mod quick_review;
mod show;
mod spec;
mod subject;
mod terminal;
mod timed;
mod track_overview;
mod watch;
mod worktree;

use crate::cache::Cache;
use crate::config;
use crate::log::without_output;
use crate::program::ProgramOutput;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

pub(crate) use claude::{DATA_NOT_INSTRUCTIONS, fenced};
pub(crate) use custom::check;
#[cfg(test)]
pub(crate) use finding::tests::FULL_COMMENT;
pub(crate) use place::check_split;
pub(crate) use subject::{Branch, Mr, Subject, one_line, shortened};
pub(crate) use terminal::Terminal;
pub(crate) use timed::Stop;
#[cfg(test)]
pub(crate) use watch::ReadSession;
pub(crate) use watch::{Listing, ProjectBranch, Watched, mark_session_read};

/// A listing, or a terminal asked for a pane, answers well within this; past it the program is stuck.
const QUICK_TIMEOUT: Duration = Duration::from_secs(15);
/// Fetching a branch, adding a worktree or starting a session waits on the network or a big checkout.
const SLOW_TIMEOUT: Duration = Duration::from_secs(120);

/// One program to run: its words, and the folder it runs in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Call {
    pub(crate) argv: Vec<String>,
    pub(crate) dir: Option<PathBuf>,
    /// revu's `PATH`, for a program a terminal starts with an environment of its own.
    pub(crate) path: Option<String>,
    /// How long it may run before it is stopped, unless it runs on the terminal.
    pub(crate) limit: Duration,
    /// How much of its output revu reads: past it the output closes, and what is left of it is lost.
    pub(crate) most_bytes: u64,
    /// What it prints may be words of a session, which a failure must not repeat.
    pub(crate) is_output_private: bool,
    /// The variables of revu's environment it does not get.
    pub(crate) hidden_variables: Vec<&'static str>,
    /// What it reads on its stdin; none gives it an empty one.
    pub(crate) input: Option<String>,
    /// What stops it before its limit.
    pub(crate) stop: Option<Stop>,
}

impl Call {
    pub(crate) fn new<S: AsRef<str>>(argv: &[S]) -> Self {
        let argv = argv.iter().map(|word| word.as_ref().to_owned()).collect();
        Self {
            argv,
            dir: None,
            path: None,
            limit: QUICK_TIMEOUT,
            most_bytes: u64::MAX,
            is_output_private: false,
            hidden_variables: vec![],
            input: None,
            stop: None,
        }
    }

    fn slow(self) -> Self {
        Self { limit: SLOW_TIMEOUT, ..self }
    }

    /// `git worktree`: the program and its first word past git's `-c name=value` settings, as a failure names it.
    fn named(&self) -> String {
        let words = self.argv.get(1..).unwrap_or_default();
        let settings = if self.program() == "git" { words.chunks(2).take_while(|pair| pair[0] == "-c").count() } else { 0 };
        format!("{} {}", self.program(), words.get(2 * settings).map_or("", String::as_str))
    }

    /// The words that run the program as it is meant to run: behind `env PATH=…` when it carries a `PATH`.
    fn words(&self) -> Vec<String> {
        let with_path = self.path.iter().flat_map(|path| ["/usr/bin/env".to_owned(), format!("PATH={path}")]);
        with_path.chain(self.argv.iter().cloned()).collect()
    }

    fn in_dir(self, dir: &Path) -> Self {
        Self { dir: Some(dir.to_owned()), ..self }
    }

    fn program(&self) -> &str {
        self.argv.first().map_or("", String::as_str)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(self.program());
        command.args(self.argv.iter().skip(1));
        if let Some(dir) = &self.dir {
            command.current_dir(dir);
        }
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        for variable in &self.hidden_variables {
            command.env_remove(variable);
        }
        command
    }
}

/// Where programs run: on this machine, or in a test's script.
pub(crate) trait Run: Send + Sync {
    /// What the program printed on its output; a failure names the program and gives the first line it complained with.
    fn output(&self, call: &Call) -> Result<String>;
    /// The program on the terminal as it is, until it exits; the error is a line for the reader.
    fn foreground(&self, call: &Call) -> Result<(), String>;
    /// How many columns revu's own terminal has, when it says.
    fn width(&self) -> Option<u16>;
    /// revu's own `PATH`, which a pane opened by a terminal does not get by itself.
    fn search_path(&self) -> Option<String>;
    /// The full path of `program` as revu's own `PATH` finds it.
    fn locate(&self, program: &str) -> Option<String>;
    /// Whether the folder `dir` is there for a program to run in.
    fn has_folder(&self, dir: &Path) -> bool;
    /// `dir` as the system names it, symlinks and `..` followed; none for a folder that is not there.
    fn resolved(&self, dir: &Path) -> Option<PathBuf>;
}

/// The first folder of `search_path` that holds something `is_runnable` under the name `program`;
/// a program already written as a path is that path.
fn find_in(search_path: &str, program: &str, is_runnable: impl Fn(&Path) -> bool) -> Option<String> {
    if program.contains('/') {
        return Some(program.to_owned());
    }
    let found = std::env::split_paths(search_path).map(|folder| folder.join(program)).find(|file| is_runnable(file))?;
    Some(found.to_string_lossy().into_owned())
}

fn is_runnable(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    file.metadata().is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
}

/// The line of what a failed program wrote that carries the reason: git's `fatal:`, `error:` or
/// `!` line when there is one, else the last line, since the first is often only a heading.
fn reason<'a>(complained: &'a str, printed: &'a str) -> &'a str {
    let lines: Vec<&str> = complained.lines().chain(printed.lines()).map(str::trim).filter(|line| !line.is_empty()).collect();
    let marked = lines.iter().find(|line| ["fatal:", "error:", "!"].iter().any(|mark| line.starts_with(mark)));
    marked.or(lines.last()).copied().unwrap_or("no message")
}

/// Why `call` did not start. The system reports a missing folder to run in as the program not
/// found, so that case names the folder instead.
fn not_started(call: &Call, error: std::io::Error) -> anyhow::Error {
    match &call.dir {
        Some(dir) if error.kind() == std::io::ErrorKind::NotFound && !dir.is_dir() => {
            anyhow!("cannot run `{}`: the folder it runs in, {}, is missing", call.program(), dir.display())
        }
        _ => anyhow::Error::new(error).context(format!("cannot run `{}`", call.program())),
    }
}

/// The programs of this machine.
pub(crate) struct Programs;

impl Run for Programs {
    fn output(&self, call: &Call) -> Result<String> {
        let ended = timed::output_within(call).map_err(|error| not_started(call, error))?;
        let output = ended.with_context(|| match &call.stop {
            Some(stop) if stop.is_asked() => format!("nobody waits for `{}` any more: revu stopped it", call.named()),
            _ => format!("`{}` took longer than {}s: revu stopped it", call.named(), call.limit.as_secs()),
        })?;
        let printed = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            let complained = crate::sanitize::text(&String::from_utf8_lossy(&output.stderr)).into_owned();
            let printed = if call.is_output_private { "".into() } else { crate::sanitize::text(&printed) };
            return Err(ProgramOutput::error(reason(&complained, &printed)).context(format!("`{}` failed", call.named())));
        }
        Ok(printed.into_owned())
    }

    fn foreground(&self, call: &Call) -> Result<(), String> {
        let program = call.program();
        let status = call.command().status().map_err(|e| format!("cannot run {program}: {e}"))?;
        if status.success() { Ok(()) } else { Err(format!("{program} ended with {status}")) }
    }

    fn width(&self) -> Option<u16> {
        crossterm::terminal::size().ok().map(|(columns, _)| columns)
    }

    fn search_path(&self) -> Option<String> {
        std::env::var("PATH").ok().filter(|path| !path.is_empty())
    }

    fn locate(&self, program: &str) -> Option<String> {
        find_in(&self.search_path()?, program, is_runnable)
    }

    fn has_folder(&self, dir: &Path) -> bool {
        dir.is_dir()
    }

    fn resolved(&self, dir: &Path) -> Option<PathBuf> {
        dir.canonicalize().ok()
    }
}

/// A session the agent knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Session {
    /// What opens it.
    pub(crate) id: String,
    /// What starts it again once it stopped.
    pub(crate) resume_id: String,
    pub(crate) name: String,
    /// The folder it was started in.
    pub(crate) dir: PathBuf,
    /// Running or waiting, so it opens as it is; a stopped one is started again first.
    pub(crate) live: bool,
    pub(crate) started: Option<DateTime<Utc>>,
    /// What it is doing; none when the agent gives no state, or one revu does not know.
    pub(crate) state: Option<SessionState>,
}

/// What a session is doing, most pressing first, so the smallest of several is the one to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SessionState {
    /// It asks the reader something: a question, or a permission.
    Waiting,
    Working,
    /// Its turn is over: what it did waits to be read.
    Done,
    /// No process runs it: `a` starts it again.
    Stopped,
}

impl SessionState {
    /// Its one-column mark, on every screen and in `revu tracks`.
    pub(crate) const fn symbol(self) -> &'static str {
        match self {
            Self::Waiting => "?",
            Self::Working => "»",
            Self::Done => "○",
            Self::Stopped => "◌",
        }
    }

    pub(crate) const fn words(self) -> &'static str {
        match self {
            Self::Waiting => "asks you",
            Self::Working => "at work",
            Self::Done => "finished",
            Self::Stopped => "stopped",
        }
    }
}

/// The session revu last opened for an MR, kept in the cache so a restart finds it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    /// The agent's own id for it, when it gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) id: Option<String>,
    /// The pane of the terminal revu showed it in, to go back to while the terminal still has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pane: Option<String>,
}

/// Which session `a` is after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The one that belongs to the MR or the branch, wherever it is found.
    Find,
    /// As `Find`, but none is started: with none found, or its folder gone, the list to pick from is empty.
    FindExisting,
    /// None yet: the reader asked for the list, even when revu would find the session.
    List,
    /// The one the reader picked in the list.
    Session(Box<Session>),
    /// As `Session`, but no other one is started in its place when its folder is gone.
    ExistingSession(Box<Session>),
    New,
}

impl Choice {
    /// What opens as it is, or not at all: no worktree is added and no session started.
    fn starts_none(&self) -> bool {
        matches!(self, Self::FindExisting | Self::ExistingSession(_))
    }
}

/// How the session was found, for the toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Remembered,
    Opener,
    /// The one session started in the branch's worktree.
    Worktree,
    Picked,
    New,
    /// A stopped one whose folder was gone, started again in that same folder once revu added it back.
    Restored,
    /// A new one, because the folder of the stopped one could not be added back where it was.
    Replaced,
}

impl Case {
    fn describe(self, reference: &str) -> String {
        match self {
            Case::Remembered => format!("the session revu remembered for {reference}"),
            Case::Opener => format!("the session that opened {reference}"),
            Case::Worktree => format!("the session working in {reference}"),
            Case::Picked => format!("the session picked for {reference}"),
            Case::New => format!("a new session for {reference}"),
            Case::Restored => format!("the session of {reference}, resumed in its worktree added back"),
            Case::Replaced => format!("a new session for {reference}, the old one's folder is gone"),
        }
    }
}

/// A session ready to show: what to remember, and the program that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ready {
    kept: Kept,
    call: Call,
    case: Case,
    /// Something the reader should know about the folder it works in, for the toast.
    notice: Option<String>,
}

enum Step {
    Pick(Vec<Session>),
    Ready(Box<Ready>),
}

impl From<Ready> for Step {
    fn from(ready: Ready) -> Self {
        Self::Ready(Box::new(ready))
    }
}

/// The session's program, waiting for the terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Handoff {
    pub(crate) call: Call,
    /// Which session this is and how it was found, for the toast on the way back.
    pub(crate) said: String,
}

/// What `a` led to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The reader picks among these, or starts a new one: several could be the one, the reader asked for the list, or none may be
    /// started.
    Pick(Vec<Session>),
    /// The session is on show beside revu or in a tmux window; the text says which.
    Shown(String),
    /// Nothing could split: the loop lends the terminal to the session.
    Handoff(Handoff),
}

/// Which agent runs the sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Harness {
    /// Claude Code; `jobs` is where it keeps one folder per background session.
    Claude { jobs: PathBuf },
    /// The commands of `[agent] start` and `open`.
    Custom { start: String, open: Option<String> },
}

/// The socket of the tmux server revu runs in: `TMUX` holds it before its first comma.
pub(crate) fn tmux_socket(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    env("TMUX")?.split(',').next().filter(|socket| !socket.is_empty()).map(str::to_owned)
}

/// What revu learns from the machine at start.
struct Machine {
    home: PathBuf,
    /// Claude Code's own folder, `~/.claude` unless `CLAUDE_CONFIG_DIR` moves it.
    claude_home: PathBuf,
    /// revu runs inside tmux.
    tmux: bool,
    /// The terminal revu runs in, when it is one revu can split.
    terminal: Option<Terminal>,
    /// Under this many columns revu's own window is compact: a pane beside it must leave it that much.
    compact_width: u16,
    /// The checkout revu was started in: its project and its root, which may be a worktree.
    started_in: Option<(String, PathBuf)>,
}

/// `[agent]` switched on: everything `a` needs to find, start and show a session.
#[derive(Clone)]
pub(crate) struct Agent {
    harness: Harness,
    /// Project path → its checkout; the one revu was started in wins over the config's. Each is named as the
    /// system names it, which is how Claude Code names a session's folder, so the two compare as paths.
    checkouts: BTreeMap<String, PathBuf>,
    /// What can show a session beside revu, and when it should.
    place: place::Place,
    /// `[agent.review]`: the model and the words of the quick review.
    review: config::AgentReview,
    pub(crate) run: Arc<dyn Run>,
}

impl Agent {
    /// The agent of `[agent]`, when it is switched on, with what this machine says: the home folder, Claude
    /// Code's own folder, whether revu runs in tmux, and the `checkout` it was started in.
    pub(crate) fn of_config(config: &config::Config, checkout: Option<&crate::open::Checkout>) -> Option<Self> {
        if !config.agent.enabled {
            return None;
        }
        let env = |name: &str| std::env::var(name).ok();
        let home = dirs::home_dir()?;
        let machine = Machine {
            claude_home: std::env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| home.join(".claude"), PathBuf::from),
            home,
            tmux: tmux_socket(env).is_some(),
            terminal: Terminal::detect(env),
            compact_width: config.tui.widths().compact,
            started_in: checkout.map(|checkout| (checkout.project.to_string(), checkout.root.clone())),
        };
        Some(Self::new(&config.agent, machine, Arc::new(Programs)))
    }

    fn new(config: &config::Agent, machine: Machine, run: Arc<dyn Run>) -> Self {
        let harness = match &config.start {
            Some(start) => Harness::Custom { start: start.clone(), open: config.open.clone() },
            None => Harness::Claude { jobs: machine.claude_home.join("jobs") },
        };
        let main_checkout = |folder: PathBuf| {
            worktree::main_checkout(run.as_ref(), &folder)
                .inspect_err(|error| tracing::warn!("{} is taken as the checkout: {}", folder.display(), without_output(error)))
                .unwrap_or(folder)
        };
        let started_in = machine.started_in.map(|(project, folder)| (project, main_checkout(folder)));
        let resolved = |(project, folder): (String, PathBuf)| (project, run.resolved(&folder).unwrap_or(folder));
        let checkouts = config.folders(&machine.home).into_iter().chain(started_in).map(resolved).collect();
        let screen = match (machine.tmux, machine.terminal, &config.split) {
            (true, _, _) => place::Screen::Tmux,
            (false, Some(terminal), _) => place::Screen::Terminal(terminal),
            (false, None, Some(command)) => place::Screen::Command(command.clone()),
            (false, None, None) => place::Screen::Plain,
        };
        let place = place::Place { screen, show: config.show, compact_width: machine.compact_width };
        Self { harness, checkouts, place, review: config.review.clone(), run }
    }

    /// Finds or starts the session of `subject`, remembers it in `cache`, and shows it beside revu where
    /// something can split. Where nothing can, the caller owns the terminal, so the program comes back.
    pub(crate) fn open(&self, subject: &Subject, cache: &Cache, choice: Choice) -> Result<Outcome> {
        if choice == Choice::List && matches!(self.harness, Harness::Custom { .. }) {
            bail!("no list of sessions: revu cannot ask the agent of `[agent] start` which ones it has");
        }
        let before = cache.read::<Kept>(&subject.cache_key());
        let origin = self.place.origin(self.run.as_ref());
        let step = match &self.harness {
            Harness::Claude { jobs } => claude::session(self, jobs, subject, before.as_ref(), choice)?,
            Harness::Custom { start, open } => custom::session(self, start, open.as_deref(), subject, before.as_ref(), &choice)?,
        };
        match step {
            Step::Pick(sessions) => Ok(Outcome::Pick(sessions)),
            Step::Ready(ready) => self.show(subject, cache, before, origin.as_deref(), &ready),
        }
    }

    /// Hands `message` to the session of `branch` as its next turn, Claude Code's only, then shows it as `open` does.
    /// Once the session has the message, a failure to show it is only said: the message must not be sent again.
    pub(crate) fn send(&self, branch: &Branch, cache: &Cache, message: &str) -> Result<Outcome> {
        let Harness::Claude { jobs } = &self.harness else {
            bail!("sending drafts needs Claude Code: revu cannot hand the agent of `[agent] start` a message");
        };
        let subject = Subject::Branch(branch.clone());
        let before = cache.read::<Kept>(&subject.cache_key());
        let origin = self.place.origin(self.run.as_ref());
        let ready = claude::deliver(self, jobs, &subject, before.as_ref(), message)?;
        let shown = self.show(&subject, cache, before, origin.as_deref(), &ready);
        Ok(shown.unwrap_or_else(|error| {
            Outcome::Shown(format!("{} · not shown: {error:#}", show::session_notice(&ready, subject.reference())))
        }))
    }

    /// Remembers the `ready` session of `subject` in `cache`, then shows it beside revu, in the pane it showed in
    /// `before` when the terminal still has it.
    fn show(&self, subject: &Subject, cache: &Cache, before: Option<Kept>, origin: Option<&str>, ready: &Ready) -> Result<Outcome> {
        let key = subject.cache_key();
        let is_same = |kept: &Kept| kept.id == ready.kept.id && kept.name == ready.kept.name;
        let shown_in = before.filter(is_same).and_then(|kept| kept.pane);
        cache.write(&key, &Kept { pane: shown_in.clone(), ..ready.kept.clone() })?;
        let placed = self.place.put(self.run.as_ref(), origin, ready, shown_in.as_deref(), subject.reference())?;
        if placed.pane != shown_in {
            cache.write(&key, &Kept { pane: placed.pane, ..ready.kept.clone() })?;
        }
        Ok(placed.outcome)
    }

    /// Where a session of `subject` works, new or back after its folder went: a worktree on the MR's branch, or the
    /// branch's own worktree. The folder is there once this returns.
    fn folder(&self, subject: &Subject) -> Result<worktree::Folder> {
        match subject {
            Subject::Mr(mr) => self.mr_folder(mr),
            Subject::Branch(branch) if !self.run.has_folder(&branch.dir) => {
                bail!("the folder of the branch `{}`, {}, is gone", branch.name, branch.dir.display())
            }
            Subject::Branch(branch) => Ok(worktree::Folder { dir: branch.dir.clone(), notice: None }),
        }
    }

    /// The worktree on the branch of `mr`, marked as someone else's when it is not mine.
    fn mr_folder(&self, mr: &Mr) -> Result<worktree::Folder> {
        let run = self.run.as_ref();
        let repo = self.checkout(&mr.fields.project)?;
        let folder = worktree::on_branch(run, repo, &mr.fields.branch)?;
        if !mr.mine {
            worktree::mark_as_others_mr(run, repo, &mr.fields.branch, &folder.dir)?;
        }
        Ok(folder)
    }

    /// The folder for a stopped session of `subject` whose own folder `gone` is no longer there; a failure says so
    /// first, since the reader asked for a session and not for a folder. It leaves the name out: the log gets it too.
    fn folder_again(&self, subject: &Subject, gone: &Path) -> Result<worktree::Folder> {
        self.folder(subject).with_context(|| format!("the folder of the stopped session, {}, is gone", gone.display()))
    }

    fn checkout(&self, project: &str) -> Result<&Path> {
        let Some(folder) = self.checkouts.get(project) else {
            bail!("no checkout of {project} is known: add `\"{project}\" = \"/its/folder\"` under `[agent.checkouts]` in the config");
        };
        Ok(folder)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::cache::keys;
    use crate::forge::MrKey;
    use crate::share::Fields;
    use std::sync::Mutex;

    /// Programs that answer from a list instead of running: the first entry whose words start the call's.
    #[derive(Default)]
    pub(crate) struct Script {
        answers: Vec<(String, Result<String, String>)>,
        calls: Mutex<Vec<Call>>,
        width: Option<u16>,
        search_path: Option<String>,
        missing: Vec<String>,
        gone: Vec<PathBuf>,
        links: Vec<(PathBuf, PathBuf)>,
    }

    impl Script {
        pub(crate) fn says(self, starts_with: &str, printed: &str) -> Self {
            self.then(starts_with, Ok(printed.to_owned()))
        }

        /// revu's terminal is `width` columns wide.
        pub(crate) fn wide(self, width: u16) -> Self {
            Self { width: Some(width), ..self }
        }

        /// revu's `PATH` is `search_path`, and every program but the missing ones is in its first folder.
        pub(crate) fn with_path(self, search_path: &str) -> Self {
            Self { search_path: Some(search_path.to_owned()), ..self }
        }

        pub(crate) fn without(mut self, program: &str) -> Self {
            self.missing.push(program.to_owned());
            self
        }

        /// The folder `dir` is not there; every other folder is.
        pub(crate) fn without_folder(mut self, dir: &str) -> Self {
            self.gone.push(dir.into());
            self
        }

        /// The folder `written` is a way to the folder `real`; every other folder resolves to nothing.
        pub(crate) fn resolving(mut self, written: &str, real: &str) -> Self {
            self.links.push((written.into(), real.into()));
            self
        }

        pub(crate) fn fails(self, starts_with: &str, why: &str) -> Self {
            self.then(starts_with, Err(why.to_owned()))
        }

        fn then(mut self, starts_with: &str, answer: Result<String, String>) -> Self {
            self.answers.push((starts_with.to_owned(), answer));
            self
        }

        pub(crate) fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }

        /// Every call as one line, for a test that reads the order.
        pub(crate) fn lines(&self) -> Vec<String> {
            self.calls().iter().map(|call| call.argv.join(" ")).collect()
        }
    }

    impl Run for Script {
        fn output(&self, call: &Call) -> Result<String> {
            self.calls.lock().unwrap().push(call.clone());
            let line = call.argv.join(" ");
            match self.answers.iter().find(|(starts_with, _)| line.starts_with(starts_with)) {
                Some((_, Ok(printed))) => Ok(printed.clone()),
                Some((_, Err(why))) => Err(ProgramOutput::error(why)),
                None => Ok(String::new()),
            }
        }

        fn foreground(&self, call: &Call) -> Result<(), String> {
            self.calls.lock().unwrap().push(call.clone());
            Ok(())
        }

        fn width(&self) -> Option<u16> {
            self.width
        }

        fn search_path(&self) -> Option<String> {
            self.search_path.clone()
        }

        /// With no `PATH` set by the test, a program is found under its own name.
        fn locate(&self, program: &str) -> Option<String> {
            if self.missing.iter().any(|missing| missing == program) {
                return None;
            }
            let Some(search_path) = &self.search_path else { return Some(program.to_owned()) };
            find_in(search_path, program, |_| true)
        }

        fn has_folder(&self, dir: &Path) -> bool {
            !self.gone.iter().any(|gone| gone == dir)
        }

        fn resolved(&self, dir: &Path) -> Option<PathBuf> {
            self.links.iter().find(|(written, _)| written == dir).map(|(_, real)| real.clone())
        }
    }

    pub(crate) fn mr() -> Mr {
        Mr {
            key: MrKey::new("acme/widgets", 42),
            fields: Fields {
                reference: "!42".into(),
                number: 42,
                title: "charge cards at checkout".into(),
                url: "https://gitlab.com/acme/widgets/-/merge_requests/42".into(),
                author: "omar".into(),
                project: "acme/widgets".into(),
                branch: "feat/checkout".into(),
            },
            target: "main".into(),
            mine: false,
        }
    }

    pub(crate) const REPO: &str = "/code/widgets";
    pub(crate) const WORKTREE: &str = "/code/widgets/.claude/worktrees/feat+checkout";
    /// A folder Claude Code made for a session of its own: not where revu puts the MR's branch.
    pub(super) const ELSEWHERE: &str = "/code/widgets/.claude/worktrees/agent-0pener00";

    /// How revu marks `feat/checkout` as the branch of someone else's MR, then reads a folder's branch and its mark back.
    pub(super) const MARK: &str = "git config --type=bool branch.feat/checkout.revuOthersMr true";
    pub(super) const HEAD: &str = "git rev-parse --abbrev-ref HEAD";
    pub(super) const IS_MARKED: &str = "git config --type=bool --default=false --get branch.feat/checkout.revuOthersMr";

    /// Every folder is on `feat/checkout`.
    pub(super) fn on_checkout() -> Script {
        Script::default().says(HEAD, "feat/checkout\n")
    }

    pub(crate) fn branch() -> Branch {
        Branch {
            key: MrKey { host: crate::forge::Where::Local, ..MrKey::new("local/feat-checkout", 7) },
            name: "feat/checkout".into(),
            dir: WORKTREE.into(),
            target: "main".into(),
        }
    }

    pub(crate) fn claude(script: Script, jobs: &Path, tmux: bool) -> (Agent, Arc<Script>) {
        let harness = Harness::Claude { jobs: jobs.to_owned() };
        agent(harness, script, tmux)
    }

    pub(super) fn agent(harness: Harness, script: Script, tmux: bool) -> (Agent, Arc<Script>) {
        let screen = if tmux { place::Screen::Tmux } else { place::Screen::Plain };
        on_screen(harness, script, screen)
    }

    pub(super) fn on_screen(harness: Harness, script: Script, screen: place::Screen) -> (Agent, Arc<Script>) {
        let script = Arc::new(script);
        let checkouts = BTreeMap::from([("acme/widgets".to_owned(), PathBuf::from(REPO))]);
        let place = place::Place { screen, show: config::AgentShow::Auto, compact_width: 70 };
        let review = config::AgentReview::default();
        (Agent { harness, checkouts, place, review, run: Arc::<Script>::clone(&script) }, script)
    }

    pub(super) fn handed(outcome: Outcome) -> Handoff {
        let Outcome::Handoff(handoff) = outcome else { panic!("no hand-off: {outcome:?}") };
        handoff
    }

    pub(crate) fn cache() -> (tempfile::TempDir, Cache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        (dir, cache)
    }

    #[test]
    fn the_tmux_socket_is_what_tmux_writes_before_the_first_comma() {
        let socket = |value: &str| {
            let value = value.to_owned();
            tmux_socket(move |name| (name == "TMUX").then(|| value.clone()))
        };
        assert_eq!(socket("/private/tmp/tmux-501/default,1234,2").as_deref(), Some("/private/tmp/tmux-501/default"));
        assert_eq!(socket(""), None, "an empty TMUX is no tmux");
        assert_eq!(socket(",1234,2"), None, "a server with no socket is no tmux");
        assert_eq!(tmux_socket(|_| None), None, "no TMUX is no tmux");
    }

    #[test]
    fn the_checkout_revu_was_started_in_wins_over_the_config_and_the_agent_follows_start() {
        let config = config::Agent {
            enabled: true,
            checkouts: BTreeMap::from([("acme/widgets".into(), "~/old/widgets".into()), ("acme/api".into(), "~/code/api".into())]),
            ..config::Agent::default()
        };
        let machine = || Machine {
            home: "/Users/nina".into(),
            claude_home: "/Users/nina/.claude".into(),
            tmux: true,
            terminal: Some(Terminal::Ghostty),
            compact_width: 60,
            started_in: Some(("acme/widgets".into(), REPO.into())),
        };
        let agent = Agent::new(&config, machine(), Arc::new(Script::default()));
        assert_eq!(agent.checkout("acme/widgets").unwrap(), Path::new(REPO));
        assert_eq!(agent.checkout("acme/api").unwrap(), Path::new("/Users/nina/code/api"));
        assert_eq!(agent.harness, Harness::Claude { jobs: "/Users/nina/.claude/jobs".into() });
        let placed = |screen| place::Place { screen, show: config::AgentShow::Auto, compact_width: 60 };
        assert_eq!(agent.place, placed(place::Screen::Tmux), "tmux first, whatever the terminal around it");
        let with_split = config::Agent { split: Some("kitty @ launch {command}".into()), ..config.clone() };
        let screen_of = |machine: Machine| Agent::new(&with_split, machine, Arc::new(Script::default())).place.screen;
        assert_eq!(
            screen_of(Machine { tmux: false, ..machine() }),
            place::Screen::Terminal(Terminal::Ghostty),
            "then a terminal revu knows"
        );
        let unknown = Machine { tmux: false, terminal: None, ..machine() };
        assert_eq!(screen_of(unknown), place::Screen::Command("kitty @ launch {command}".into()), "then the split command");
        let plain = Agent::new(&config, Machine { tmux: false, terminal: None, ..machine() }, Arc::new(Script::default()));
        assert_eq!(plain.place, placed(place::Screen::Plain), "then the terminal itself");
        let missing = agent.checkout("acme/other").unwrap_err().to_string();
        assert!(missing.contains("[agent.checkouts]") && missing.contains("acme/other"), "{missing}");
        let in_a_worktree =
            Machine { started_in: Some(("acme/widgets".into(), "/code/widgets/.claude/worktrees/fix".into())), ..machine() };
        let listed = Script::default().says("git worktree list", "worktree /code/widgets\nHEAD aaaa\nbranch refs/heads/main\n");
        let agent = Agent::new(&config, in_a_worktree, Arc::new(listed));
        assert_eq!(agent.checkout("acme/widgets").unwrap(), Path::new(REPO), "started in a worktree, the checkout is the main one");
        let custom = config::Agent { start: Some("aider".into()), open: Some("aider --restore".into()), ..config };
        let agent = Agent::new(&custom, machine(), Arc::new(Script::default()));
        assert_eq!(agent.harness, Harness::Custom { start: "aider".into(), open: Some("aider --restore".into()) });
    }

    #[test]
    fn started_where_git_does_not_list_the_worktrees_the_folder_is_the_checkout_and_the_log_says_so() {
        crate::log::capture::start();
        let machine = Machine {
            home: "/Users/nina".into(),
            claude_home: "/Users/nina/.claude".into(),
            tmux: false,
            terminal: None,
            compact_width: 60,
            started_in: Some(("acme/widgets".into(), WORKTREE.into())),
        };
        let script = Script::default().fails("git worktree list", "fatal: broken");
        let agent = Agent::new(&config::Agent::default(), machine, Arc::new(script));
        assert_eq!(agent.checkout("acme/widgets").unwrap(), Path::new(WORKTREE));
        let text = crate::log::capture::text();
        assert!(text.contains(&format!("{WORKTREE} is taken as the checkout")) && !text.contains("fatal: broken"), "{text}");
    }

    #[test]
    fn the_pane_a_session_was_shown_in_is_remembered_with_it_and_forgotten_once_gone() {
        let jobs = tempfile::tempdir().unwrap();
        let item = |live: &str| {
            format!(
                r#"[{{"id": "ab12cd34", "sessionId": "ab12cd34-0000", "name": "revu: nxt", "cwd": "/code/widgets", "kind": "background"{live}}}]"#
            )
        };
        let listed = item(r#", "status": "idle""#);
        let ghostty = |script: Script| {
            on_screen(Harness::Claude { jobs: jobs.path().to_owned() }, script.wide(200), place::Screen::Terminal(Terminal::Ghostty))
        };
        let front = "osascript -e tell application";
        let (dir, cache) = cache();
        let kept = || Cache::in_dir(dir.path()).read::<Kept>(&keys::session(&mr().key)).unwrap();
        cache
            .write(
                &keys::session(&mr().key),
                &Kept { name: "revu: nxt".into(), dir: REPO.into(), id: Some("ab12cd34-0000".into()), pane: None },
            )
            .unwrap();

        let (agent, script) = ghostty(Script::default().says("claude agents", &listed).says(front, "A1\n").says("osascript", "B2\n"));
        let shown = agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap();
        assert_eq!(shown, Outcome::Shown("the session revu remembered for !42 · revu: nxt · in a pane beside revu".into()));
        assert!(script.lines()[0].starts_with(front), "revu's own terminal is asked before anything slow: {:?}", script.lines());
        assert_eq!(kept().pane.as_deref(), Some("B2"));

        let (agent, script) = ghostty(Script::default().says("claude agents", &listed).says(front, "A1\n").says("osascript", "focused\n"));
        let shown = agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap();
        assert_eq!(shown, Outcome::Shown("the session revu remembered for !42 · revu: nxt · already open beside revu".into()));
        assert_eq!(script.calls().last().unwrap().argv[3..], ["B2"], "the remembered pane gets the keys");
        assert_eq!(kept().pane.as_deref(), Some("B2"));

        let gone = Script::default()
            .says("claude agents", &listed)
            .says(front, "A1\n")
            .says("osascript -e on run argv\n  tell application \"Ghostty\"\n    set found", "gone\n");
        let (agent, _script) = ghostty(gone.says("osascript", "C3\n"));
        agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap();
        assert_eq!(kept().pane.as_deref(), Some("C3"), "a pane that is gone is forgotten for the new one");

        let (agent, _script) = ghostty(Script::default().says("claude agents", &listed).fails("osascript", "not authorized"));
        let handoff = handed(agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap());
        assert!(handoff.said.contains("Ghostty did not split"), "{}", handoff.said);
        assert_eq!(kept().pane, None, "a session lent the terminal is in no pane");
    }

    #[test]
    fn a_session_picked_in_place_of_the_remembered_one_gets_a_pane_of_its_own() {
        let on_ghostty = Script::default().wide(200).says("osascript -e tell application", "A1\n").says("osascript", "C3\n");
        let harness = Harness::Claude { jobs: "/revu-no-such-folder/jobs".into() };
        let (agent, script) = on_screen(harness, on_ghostty, place::Screen::Terminal(Terminal::Ghostty));
        let (_dir, cache) = cache();
        let key = keys::session(&mr().key);
        let before = Kept { name: "revu: nxt".into(), dir: REPO.into(), id: Some("01d00000-0000".into()), pane: Some("B2".into()) };
        cache.write(&key, &before).unwrap();
        let picked = Session {
            id: "11ve0000".into(),
            resume_id: "11ve0000-0000".into(),
            name: before.name.clone(),
            dir: REPO.into(),
            live: true,
            started: None,
            state: None,
        };
        let shown = agent.open(&Subject::Mr(mr()), &cache, Choice::Session(Box::new(picked))).unwrap();
        assert_eq!(shown, Outcome::Shown("the session picked for !42 · revu: nxt · in a pane beside revu".into()));
        assert!(!script.calls().iter().any(|call| call.argv.iter().any(|word| word == "B2")), "the old pane is left alone");
        let after = Kept { id: Some("11ve0000-0000".into()), pane: Some("C3".into()), ..before };
        assert_eq!(cache.read::<Kept>(&key), Some(after));
    }

    /// A file named `program` in `folder`, runnable or not.
    fn file_in(folder: &Path, program: &str, runnable: bool) {
        use std::os::unix::fs::PermissionsExt;
        let file = folder.join(program);
        std::fs::write(&file, "").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(if runnable { 0o755 } else { 0o644 })).unwrap();
    }

    #[test]
    fn a_program_is_found_in_the_first_folder_of_the_path_that_has_a_runnable_one() {
        let root = tempfile::tempdir().unwrap();
        let folders: Vec<PathBuf> = ["first", "second", "third", "my tools"].iter().map(|name| root.path().join(name)).collect();
        for folder in &folders {
            std::fs::create_dir(folder).unwrap();
        }
        file_in(&folders[0], "agent", false);
        std::fs::create_dir(folders[0].join("folder")).unwrap();
        file_in(&folders[1], "agent", true);
        file_in(&folders[2], "agent", true);
        file_in(&folders[2], "folder", true);
        file_in(&folders[3], "tool", true);
        let search_path = std::env::join_paths(&folders).unwrap().into_string().unwrap();
        let found = |program: &str| find_in(&search_path, program, is_runnable);
        assert_eq!(found("agent"), Some(folders[1].join("agent").to_string_lossy().into_owned()), "a file that cannot run is passed over");
        assert_eq!(found("folder"), Some(folders[2].join("folder").to_string_lossy().into_owned()), "so is a folder of that name");
        assert_eq!(found("tool"), Some(folders[3].join("tool").to_string_lossy().into_owned()), "a folder with a space is read whole");
        assert_eq!(found("missing"), None);
        assert_eq!(find_in("", "agent", is_runnable), None);
        assert_eq!(found("/opt/tools/agent").as_deref(), Some("/opt/tools/agent"), "a path is kept as written, there or not");
        assert_eq!(found("./agent").as_deref(), Some("./agent"));
    }

    #[test]
    fn a_failed_program_gives_the_line_that_carries_its_reason() {
        let fetch = "From gitlab.com:acme/widgets\n ! [rejected] feat/checkout -> origin/feat/checkout  (non-fast-forward)\n";
        assert_eq!(reason(fetch, ""), "! [rejected] feat/checkout -> origin/feat/checkout  (non-fast-forward)", "not the heading");
        assert_eq!(
            reason("From gitlab.com:acme/widgets\nfatal: couldn't find remote ref x\nmore\n", ""),
            "fatal: couldn't find remote ref x"
        );
        assert_eq!(reason("first\nlast\n", ""), "last");
        assert_eq!(reason("", "said on its output\n"), "said on its output");
        assert_eq!(reason("", ""), "no message");
    }

    /// Only `sh` is asked of the machine, found through `PATH` wherever it lives.
    fn sh(script: &str) -> Call {
        Call::new(&["sh", "-c", script])
    }

    #[test]
    fn a_failure_names_gits_command_past_its_settings() {
        assert_eq!(Call::new(&["git", "-c", "core.symlinks=false", "worktree", "add"]).named(), "git worktree");
    }

    #[test]
    fn the_real_runner_returns_what_a_program_printed_and_names_the_one_that_failed() {
        let dir = tempfile::tempdir().unwrap();
        let printed = Programs.output(&sh("pwd").in_dir(dir.path())).unwrap();
        assert!(printed.trim().ends_with(dir.path().file_name().unwrap().to_str().unwrap()), "{printed}");
        let failed = format!("{:#}", Programs.output(&sh("echo 'a heading' >&2; echo 'fatal: broken' >&2; exit 3")).unwrap_err());
        assert_eq!(failed, "`sh -c` failed: fatal: broken");
        let warned = Programs.output(&sh("echo '[]'; echo 'a warning' >&2")).unwrap();
        assert_eq!(warned, "[]\n", "a warning beside the answer is not part of it");
        assert!(Programs.output(&Call::new(&["revu-no-such-program"])).unwrap_err().to_string().contains("revu-no-such-program"));
        let stuck = Call { limit: Duration::from_secs(1), ..sh("sleep 30") };
        assert_eq!(Programs.output(&stuck).unwrap_err().to_string(), "`sh -c` took longer than 1s: revu stopped it");
        assert_eq!(Programs.foreground(&sh("exit 0")), Ok(()));
        assert!(Programs.foreground(&sh("exit 3")).unwrap_err().starts_with("sh ended with"));
    }

    #[test]
    fn a_failed_program_that_prints_private_words_gives_none_of_them_as_its_reason() {
        let failed = |script: &str| format!("{:#}", Programs.output(&Call { is_output_private: true, ..sh(script) }).unwrap_err());
        assert_eq!(failed("echo Falcon; exit 3"), "`sh -c` failed: no message");
        assert_eq!(failed("echo Falcon; echo 'not logged in' >&2; exit 3"), "`sh -c` failed: not logged in");
    }

    #[test]
    fn a_failed_programs_reason_reaches_revu_without_terminal_escapes() {
        let failed = format!("{:#}", Programs.output(&sh("printf 'fatal: \\033[2Jbroken\\n' >&2; exit 3")).unwrap_err());
        assert!(failed.contains("broken") && !failed.contains('\u{1b}'), "{failed:?}");
    }

    #[test]
    fn a_program_set_to_run_in_a_missing_folder_says_the_folder_is_missing_not_the_program() {
        let root = tempfile::tempdir().unwrap();
        let gone = root.path().join("feat+checkout");
        let err = Programs.output(&sh("pwd").in_dir(&gone)).unwrap_err().to_string();
        assert_eq!(err, format!("cannot run `sh`: the folder it runs in, {}, is missing", gone.display()));
    }

    #[test]
    fn a_branch_whose_own_folder_is_gone_gets_no_session_and_the_error_names_the_folder() {
        let (agent, script) = claude(Script::default().without_folder(WORKTREE), Path::new("/revu-no-such-folder/jobs"), false);
        let (_dir, cache) = cache();
        let err = agent.open(&Subject::Branch(branch()), &cache, Choice::New).unwrap_err().to_string();
        assert_eq!(err, format!("the folder of the branch `feat/checkout`, {WORKTREE}, is gone"));
        assert_eq!(script.lines(), [] as [String; 0], "nothing starts");
    }

    #[test]
    fn a_checkout_written_through_a_symlink_is_kept_as_the_folder_the_system_names() {
        let config = config::Agent {
            enabled: true,
            checkouts: BTreeMap::from([("acme/widgets".into(), "~/link/widgets".into())]),
            ..config::Agent::default()
        };
        let machine = Machine {
            home: "/Users/nina".into(),
            claude_home: "/Users/nina/.claude".into(),
            tmux: false,
            terminal: None,
            compact_width: 60,
            started_in: None,
        };
        let agent = Agent::new(&config, machine, Arc::new(Script::default().resolving("/Users/nina/link/widgets", REPO)));
        assert_eq!(agent.checkout("acme/widgets").unwrap(), Path::new(REPO));
    }
}

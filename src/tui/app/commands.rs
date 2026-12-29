//! The palette: MRs, the open MR's files, or commands, typed instead of walked to.
use super::mr_here::MrHere;
use super::{Action, App, Focus};
use crate::act::{self, Act, Verb};
use crate::agent::Choice;
use crate::forge::{MrKey, ProjectPath, QueueMr, Where};
use crate::mrref::{self, MrLink};
use crate::query::Query;
use crate::tui::palette::{self, Candidate, Command, CommandOnMr, Mode, Palette, PaletteRow, Slot, Target};
use crate::tui::theme::Theme;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use vtui::fuzzy;
use vtui::palette::MAX_SHOWN;
use vtui::toward::Toward;

/// Rows of the other space an empty line always shows, so a long queue never hides them.
const OTHER_SPACE_SLOTS: usize = 3;

fn does_nothing_here(line: &str) -> String {
    format!("`{line}` does nothing here")
}

impl App {
    /// `ctrl-k` and `⌘k` open it on MRs, `:` and `⌘⇧k` on commands.
    pub(super) fn open_palette(&mut self, mode: Mode) {
        self.show_palette(Palette::new(mode, self.palette_history.clone()));
    }

    /// The palette closed: what it was writing to is no longer picked.
    fn forget_edited(&mut self) {
        (self.title_target, self.edited_track) = (None, None);
    }

    pub(super) fn handle_palette_key(&mut self, key: KeyEvent) -> Vec<Action> {
        let Some(mut palette) = self.palette.take() else { return vec![] };
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let plain = !ctrl && !key.modifiers.contains(KeyModifiers::ALT);
        let commands = palette.mode == Mode::Commands;
        match key.code {
            KeyCode::Esc => {
                self.forget_edited();
                return vec![];
            }
            KeyCode::Enter => {
                let actions = self.palette_enter(palette);
                if self.palette.is_none() {
                    self.forget_edited();
                }
                return actions;
            }
            KeyCode::Backspace if plain && !palette.backspace() => {
                self.forget_edited();
                return vec![];
            }
            KeyCode::Backspace if plain => {}
            // `ctrl-k` opens the palette, so in it the key deletes nothing.
            KeyCode::Char('k') if ctrl => {}
            KeyCode::Char('p') if ctrl && commands => palette.history_up(),
            KeyCode::Char('n') if ctrl && commands => palette.history_down(),
            KeyCode::Char('n') if ctrl => palette.move_by(1, self.palette_candidates(&palette).len()),
            KeyCode::Char('p') if ctrl => palette.move_by(-1, self.palette_candidates(&palette).len()),
            KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab if commands => self.command_key(&mut palette, key.code),
            KeyCode::Right | KeyCode::End if commands && palette.field().at_end() => {
                palette.accept(&self.completions_for(palette.input()));
            }
            KeyCode::Down | KeyCode::Tab => palette.move_by(1, self.palette_candidates(&palette).len()),
            KeyCode::Up | KeyCode::BackTab => palette.move_by(-1, self.palette_candidates(&palette).len()),
            _ => palette.press(key),
        }
        self.show_palette(palette);
        vec![]
    }

    /// A notch of the wheel moves the highlight one row of the list shown, and never touches the typed line: a flick
    /// of the trackpad sends dozens, which as arrows would complete the line or walk the history.
    /// While a recalled line shows, `enter` runs that line and not a row of the list, so a notch does nothing.
    pub(super) fn wheel_palette(&mut self, toward: Toward) {
        let Some(mut palette) = self.palette.take() else { return };
        if !palette.walking_history() {
            let delta = if toward == Toward::Next { 1 } else { -1 };
            palette.move_by(delta, self.listed_rows(&palette).len());
        }
        self.show_palette(palette);
    }

    /// The rows the palette lists: the commands while one is being named, none while its arguments are typed.
    fn listed_rows(&self, palette: &Palette) -> Vec<PaletteRow> {
        match palette.mode {
            Mode::Commands if palette.naming_command() => palette::verbs_for(palette.input(), |act| self.offers_command(act))
                .into_iter()
                .map(|verb| PaletteRow::Command(verb.word))
                .collect(),
            _ => self.palette_candidates(palette).into_iter().map(|candidate| PaletteRow::Target(candidate.target)).collect(),
        }
    }

    /// ↑ ↓ pick a command from the list, ↑ on an empty line at the top of it recalls the last line, then they walk
    /// the options of the argument as tab does; ^p ^n walk the history from any line, as in a shell.
    fn command_key(&self, palette: &mut Palette, code: KeyCode) {
        let candidates = self.completions_for(palette.input());
        let listed = palette::verbs_for(palette.input(), |act| self.offers_command(act)).len();
        match code {
            KeyCode::Up | KeyCode::Down if palette.naming_command() || palette.walking_history() => {
                palette.arrow(Toward::next_if(code == KeyCode::Down), listed);
            }
            KeyCode::Up | KeyCode::Down => palette.complete(&candidates, Toward::next_if(code == KeyCode::Down)),
            KeyCode::Tab | KeyCode::BackTab => palette.complete(&candidates, Toward::next_if(code == KeyCode::Tab)),
            _ => {}
        }
    }

    /// What to say when no command offered starts with `typed`: the list then holds only looser matches, which suggest and
    /// never run by themselves, so `:vw` does not run `:review`.
    fn refusal_of_the_start(&self, typed: &str) -> Option<String> {
        let start = typed.to_lowercase();
        let starts = |verb: &Verb| verb.word.starts_with(&start);
        if act::verbs_where(|act| self.offers_command(act)).any(|verb| starts(&verb)) {
            return None;
        }
        let unknown = palette::parse(typed).err()?;
        let refusal = |act: Act| self.refusal(act).filter(|_| act.row().reach.serves(self.open_diff()));
        let mut started: Vec<(Act, Verb)> = act::commands().filter(|(_, verb)| starts(verb)).collect();
        started.sort_by_key(|(act, _)| refusal(*act).is_none());
        let Some((act, verb)) = started.first() else { return Some(unknown) };
        Some(refusal(*act).unwrap_or_else(|| does_nothing_here(verb.word)))
    }

    fn palette_enter(&mut self, mut palette: Palette) -> Vec<Action> {
        let on_the_best_match = palette.naming_command() && palette.selected == 0;
        if on_the_best_match && let Some(reason) = self.refusal_of_the_start(palette.input()) {
            self.warn(reason);
            return vec![];
        }
        let typed_out_of_reach =
            palette.selected == 0 && palette::parse(palette.input()).is_ok_and(|command| !self.offers_command(command.act()));
        if palette.naming_command() && !typed_out_of_reach {
            let picked = palette::verbs_for(palette.input(), |act| self.offers_command(act)).get(palette.selected).map(|verb| verb.word);
            if let Some(verb) = picked {
                palette.set_input(verb);
                if palette::parse(verb).is_err() {
                    palette.type_char(' ');
                    self.show_palette(palette);
                    return vec![];
                }
            }
        }
        if palette.mode == Mode::Commands {
            let line = palette.submit();
            self.palette_history.clone_from(&palette.history);
            return match self.read_command(&line) {
                Ok(command) if !self.offers_command(command.act()) => {
                    let served = command.act().row().reach.serves(self.open_diff());
                    let refusal = self.refusal(command.act()).filter(|_| served);
                    self.warn(refusal.unwrap_or_else(|| does_nothing_here(&line)));
                    vec![]
                }
                Ok(command) => {
                    self.count_command(&command);
                    self.run_command(command)
                }
                Err(reason) => {
                    self.warn(reason);
                    vec![]
                }
            };
        }
        match self.palette_candidates(&palette).into_iter().nth(palette.selected).map(|c| c.target) {
            Some(Target::Mr(key)) => {
                self.count("palette_mr");
                self.open_named(key)
            }
            Some(Target::OtherSpace(key)) => {
                self.count("palette_mr");
                self.switch_space(self.space().other(), Some(key));
                vec![]
            }
            Some(Target::Session(index)) => self.pick_session(index),
            None => vec![],
        }
    }

    /// The rows the palette lists for what is typed: MRs the query keeps, ranked by its free
    /// words, then the merged and closed ones the forge found; nothing for commands, which complete in place.
    pub(crate) fn palette_candidates(&self, palette: &Palette) -> Vec<Candidate> {
        match palette.mode {
            Mode::Mrs => [self.mr_candidates(palette.input()), self.finished_candidates(palette.input())].concat(),
            Mode::Sessions => self.session_candidates(palette.input()),
            Mode::Commands => vec![],
        }
    }

    /// Shows `palette` after a key, the wheel or a paste, and remembers the row the reader moved the highlight to;
    /// none while it rests on the first, the best match.
    pub(super) fn show_palette(&mut self, palette: Palette) {
        let moved = palette.selected > 0;
        self.palette_pick = moved.then(|| self.listed_rows(&palette).into_iter().nth(palette.selected)).flatten();
        self.palette = Some(palette);
    }

    /// Once an answer moved the rows, the highlight goes back on the one the reader picked, or on the best match when it left.
    pub(super) fn pick_again(&mut self) {
        let Some((palette, picked)) = self.palette.as_ref().zip(self.palette_pick.as_ref()) else { return };
        let row = self.listed_rows(palette).iter().position(|row| row == picked);
        if let Some(palette) = &mut self.palette {
            palette.selected = row.unwrap_or_default();
        }
        self.palette_pick = self.palette_pick.take().filter(|_| row.is_some());
    }

    /// This space's MRs, then the other space's, each marked with the word that switches to it. Typed words rank both
    /// together; on an empty line a few of the other space's keep their place below a long queue.
    fn mr_candidates(&self, typed: &str) -> Vec<Candidate> {
        let query = Query::lenient(typed);
        let here = self
            .queue_mrs()
            .into_iter()
            .filter(|mr| query.keeps(mr, self.me.on_row(mr)))
            .map(|mr| (mr, Candidate { label: self.row_label(mr), detail: mr.author.clone(), target: Target::Mr(mr.key()) }));
        let other = self.space().other().word();
        let elsewhere: Vec<_> = self
            .other_rows
            .iter()
            .flat_map(|rows| {
                rows.mrs.iter().filter(|mr| query.keeps(mr, &rows.me)).map(move |mr| {
                    (mr, Candidate { label: mr.label(rows.kind), detail: other.to_owned(), target: Target::OtherSpace(mr.key()) })
                })
            })
            .collect();
        let words = query.words.join(" ");
        let shown: Vec<Candidate> = if words.is_empty() {
            let kept_here = MAX_SHOWN - elsewhere.len().min(OTHER_SPACE_SLOTS);
            let here = self.cut_around_the_pick(here.map(|(_, c)| c).collect(), kept_here);
            here.into_iter().chain(elsewhere.into_iter().map(|(_, c)| c)).collect()
        } else {
            let searched = here.chain(elsewhere).map(|(mr, c)| (format!("{} {} {}", c.label, mr.author, mr.source_branch), c));
            fuzzy::rank(&words, searched).into_iter().map(|(_, c)| c).collect()
        };
        self.cut_around_the_pick(shown, MAX_SHOWN)
    }

    /// The first `most` rows; the last of them is the one the reader picked when it ranks below them.
    fn cut_around_the_pick(&self, rows: Vec<Candidate>, most: usize) -> Vec<Candidate> {
        let is_picked = |row: &Candidate| self.palette_pick.as_ref() == Some(&PaletteRow::Target(row.target.clone()));
        let below = rows.iter().skip(most).find(|row| is_picked(row)).cloned();
        let kept = if below.is_some() { most.saturating_sub(1) } else { most };
        rows.into_iter().take(kept).chain(below).collect()
    }

    /// What the token under the cursor completes to, for tab and the ghost text.
    pub(crate) fn completions_for(&self, line: &str) -> Vec<String> {
        match palette::slot(line) {
            Slot::Verb => act::verbs_where(|act| self.offers_command(act)).map(|verb| verb.word.to_owned()).collect(),
            Slot::Mr => self.queue_mrs().into_iter().map(|mr| self.name_for_go(&mr.key(), &mr.web_url)).collect(),
            Slot::Setting => vec!["theme=".to_owned(), "coverage=on".to_owned(), "coverage=off".to_owned()],
            Slot::Theme => Theme::NAMES.iter().map(|name| format!("theme={name}")).collect(),
            Slot::File => {
                let files = self.open.iter().flat_map(|o| o.review.files.iter()).map(|f| f.new_path.clone());
                std::iter::once("old".to_owned()).chain(files).collect()
            }
            Slot::Session => vec!["pick".to_owned()],
            Slot::Context => vec!["all".to_owned()],
            Slot::Free => vec![],
        }
    }

    /// The command of `line`; the MR it may name is the one it acts on, or it is refused. A worktree is no MR to name.
    fn read_command(&self, line: &str) -> Result<Command, String> {
        let Some(CommandOnMr { command, reference }) = palette::command_on_mr(line).filter(|_| !self.is_local()) else {
            return palette::parse(line);
        };
        let named = self.resolve(reference)?;
        self.why_not_the_named_mr(command.act(), &named, reference).map_or(Ok(command), Err)
    }

    fn run_command(&mut self, command: Command) -> Vec<Action> {
        match command {
            Command::Go(reference) => self.open_reference(&reference),
            Command::Copy if self.focus == Focus::Tracks => self.copy_from_tracks(),
            Command::Copy => self.copy_link_here(),
            Command::Approve => self.toggle_approval(),
            Command::Send => self.send_drafts(),
            Command::Publish => {
                self.open_publish();
                vec![]
            }
            Command::Threads => {
                self.toggle_every_thread();
                vec![]
            }
            Command::Commits => self.toggle_commits(),
            Command::Tracks => self.show_all_tracks(),
            Command::Set { key, value } => self.set(&key, &value),
            Command::View(argument) => self.view_command(&argument),
            Command::WholeFile => self.show_whole_file(),
            Command::HunksAlone => {
                self.show_hunks_alone();
                vec![]
            }
            Command::AiOff => {
                self.ai_off();
                vec![]
            }
            Command::AiOn => {
                self.ai_on();
                self.take_actions()
            }
            Command::Share(target) => {
                self.start_share(target.as_deref());
                vec![]
            }
            Command::Session => self.open_session_here(),
            Command::SessionPick => self.open_session(Choice::List),
            Command::QuickReview => self.start_quick_review(),
            Command::News => {
                self.open_whats_new();
                vec![]
            }
            Command::Target(target) => self.change_local(crate::forge::local::Change::Target(target)),
            Command::Title(title) => self.set_title(title),
            Command::EditTrack { field, text } => self.set_track_text(field, &text),
            Command::Switch(space) => {
                self.switch_space(space, None);
                vec![]
            }
            Command::Quit => {
                self.should_quit = true;
                vec![]
            }
        }
    }

    fn open_reference(&mut self, reference: &str) -> Vec<Action> {
        match self.resolve(reference.trim()) {
            Ok(key) => self.open_named(key),
            Err(reason) => {
                self.warn(reason);
                vec![]
            }
        }
    }

    /// `!42`, `#42` or `42` name the MR of that number in the checkout's project, and in the queue, else the open one, outside
    /// a checkout or among worktrees; `group/project!42` and a link name one anywhere. Fails with what to type instead.
    fn resolve(&self, reference: &str) -> Result<MrKey, String> {
        let unread = || format!("not an MR: {reference} · try !42, group/project!42 or its link");
        if reference.contains(char::is_whitespace) {
            return Err(unread());
        }
        if mrref::is_url(reference) {
            return self.key_of_link(MrLink::parse(reference).ok_or_else(unread)?);
        }
        if let Some((project, number)) = reference.rsplit_once(['!', '#']).filter(|(p, _)| !p.is_empty()) {
            let project = ProjectPath::parse(project).ok_or_else(unread)?;
            return Ok(MrKey::new(project, number.parse().ok().ok_or_else(unread)?));
        }
        let number: u64 = reference.trim_start_matches(['!', '#']).parse().ok().ok_or_else(unread)?;
        if let Some(project) = self.project.clone().filter(|_| !self.is_local()) {
            return Ok(MrKey::new(project, number));
        }
        let queued = self.queue_mrs().into_iter().find(|mr| mr.number == number).map(QueueMr::key);
        let open = || self.open.as_ref().map(|open| open.key.clone()).filter(|key| key.number == number);
        queued.or_else(open).ok_or_else(|| format!("no MR {reference} in the queue · name it in full: group/project!42"))
    }

    /// What `:go` takes to open `key`, whose page is `web_url`: its number, or its full name when the number alone means
    /// another MR.
    pub(super) fn name_for_go(&self, key: &MrKey, web_url: &str) -> String {
        let number = self.hosts.reference(key);
        match &key.host {
            _ if self.resolve(&number).is_ok_and(|named| named == *key) => number,
            Where::Main | Where::Local => format!("{}{number}", key.project),
            Where::Other(_) => web_url.to_owned(),
        }
    }

    /// The MR of `link` when its host is one revu holds a token of: a link never makes revu ask another host.
    fn key_of_link(&self, link: MrLink) -> Result<MrKey, String> {
        if self.is_local() {
            return Err("a link opens on the forge only · :forge goes there".to_owned());
        }
        let host = self.hosts.where_is(&link.host).ok_or_else(|| format!("not logged in to {0}: run `revu login {0}`", link.host))?;
        Ok(MrKey { host, project: link.project, number: link.number })
    }

    /// The page of the line under the cursor in an open MR, else of the MR a list has under its cursor.
    fn link_here(&self) -> Option<String> {
        self.mr_here().map(|here| match here {
            MrHere::Open(open) => open.line_url(self.hosts.kind_of(&open.key)),
            MrHere::Row(mr) => mr.web_url.clone(),
        })
    }

    pub(super) fn copy_link_here(&self) -> Vec<Action> {
        self.link_here().map(Action::copy_link).into_iter().collect()
    }

    pub(super) fn open_link_here(&self) -> Vec<Action> {
        self.link_here().map(Action::OpenUrl).into_iter().collect()
    }

    fn set(&mut self, key: &str, value: &str) -> Vec<Action> {
        match key {
            "theme" => self.set_theme(value),
            "coverage" => self.set_coverage(value),
            _ => {
                self.warn(format!("unknown setting `{key}` · try :set theme=nord or coverage=off"));
                vec![]
            }
        }
    }

    fn set_theme(&mut self, value: &str) -> Vec<Action> {
        let Some(theme) = Theme::named(value) else {
            self.warn(format!("no theme `{value}` · try {}", Theme::NAMES.join(", ")));
            return vec![];
        };
        self.theme = self.ground.map_or(theme, |ground| theme.with_ground(ground));
        self.toast(format!("theme {}, saved", theme.name));
        vec![Action::SaveTheme(theme.name.to_owned())]
    }

    /// Every MR the queue holds, whatever the filter and the folded sections.
    fn queue_mrs(&self) -> Vec<&QueueMr> {
        self.sections.iter().flat_map(crate::forge::Sections::all).collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::forge::Kind;
    use crate::forge::Where;
    use crate::tui::app::OtherRows;
    use crate::tui::app::test_support::*;
    use crate::tui::palette::{Mode, Palette, PaletteRow};

    fn run_line(app: &mut App, line: &str) -> Vec<Action> {
        press(app, ":");
        press(app, line);
        app.handle_key(code(KeyCode::Enter))
    }

    fn with_review_and_agent() -> App {
        let mut app = with_review();
        app.agent = true;
        app
    }

    #[test]
    fn a_word_no_command_starts_with_suggests_and_runs_nothing() {
        let typos = [("vw", "view"), ("rw", "review"), ("aprove", "approve"), ("pblish", "publish"), ("snd", "send"), ("shre", "share")];
        for (typo, meant) in typos.into_iter().chain([("sssion", "session"), ("cpy", "copy"), ("qt", "quit"), ("RW", "review")]) {
            let mut app = with_review_and_agent();
            assert_eq!(run_line(&mut app, typo), vec![], ":{typo}");
            let said = toast(&app);
            assert!(said.starts_with(&format!("unknown command :{typo}, did you mean :")) && said.contains(meant), "{said}");
            assert!(app.publish.is_none() && !app.should_quit, ":{typo}");
        }
    }

    #[test]
    fn a_loose_match_the_reader_moves_to_runs() {
        let mut app = with_review_and_agent();
        press(&mut app, ":vw");
        app.handle_key(code(KeyCode::Down));
        assert_eq!(app.listed_rows(app.palette.as_ref().unwrap())[1], PaletteRow::Command("review"));
        assert!(matches!(app.handle_key(code(KeyCode::Enter)).as_slice(), [Action::QuickReview(_)]));
    }

    #[test]
    fn go_opens_an_mr_by_number_or_full_reference() {
        let mut app = with_queue();
        let actions = run_line(&mut app, "go !41");
        assert!(matches!(actions.as_slice(), [Action::Open(key)] if key.number == 41), "{actions:?}");
        let actions = run_line(&mut app, "go other/thing!7");
        assert!(
            matches!(actions.as_slice(), [Action::Open(key)] if key.project.as_str() == "other/thing" && key.number == 7),
            "{actions:?}"
        );
    }

    #[test]
    fn go_with_a_number_no_row_has_opens_it_in_the_project_of_the_checkout() {
        let mut app = scoped_app();
        app.apply(queue_answer(Some("acme/widgets"), scoped_sections(), false));
        for typed in ["go !999", "go #999", "go 999"] {
            assert_eq!(run_line(&mut app, typed), vec![Action::Open(MrKey::new("acme/widgets", 999))], "{typed}");
        }
    }

    /// A checkout of acme/widgets, its queue holding only an MR of another project, on `host`.
    fn beside_another_project(host: Where) -> (App, QueueMr) {
        let mut app = scoped_app();
        let web_url = "https://github.com/acme/billing/pull/42".to_owned();
        let theirs = QueueMr { host, project: "acme/billing".into(), web_url, ..with_queue().queue_mrs()[0].clone() };
        app.sections = Some(Sections { to_review: vec![theirs.clone()], ..Sections::default() });
        (app, theirs)
    }

    #[test]
    fn go_with_a_number_in_a_checkout_opens_its_mr_even_when_the_queue_holds_that_number_elsewhere() {
        let (mut app, theirs) = beside_another_project(Where::Main);
        assert_eq!(run_line(&mut app, &format!("go !{}", theirs.number)), vec![Action::Open(MrKey::new("acme/widgets", theirs.number))]);
    }

    #[test]
    fn go_completes_two_mrs_of_one_number_to_two_names_outside_a_checkout() {
        let mut app = with_queue();
        let first = app.queue_mrs()[0].clone();
        let second = QueueMr { project: "acme/billing".into(), ..first.clone() };
        app.sections = Some(Sections { to_review: vec![first, second], ..Sections::default() });
        assert_eq!(app.completions_for("go "), ["!42", "acme/billing!42"]);
    }

    #[test]
    fn go_completes_an_mr_of_another_project_to_a_name_that_opens_it() {
        for (host, name) in
            [(Where::Main, "acme/billing!42"), (Where::Other("github.com".into()), "https://github.com/acme/billing/pull/42")]
        {
            assert_eq!(beside_another_project(host).0.completions_for("go "), [name]);
        }
    }

    #[test]
    fn go_with_a_number_no_row_has_outside_a_checkout_asks_for_the_full_name() {
        let mut app = with_queue();
        assert_eq!(run_line(&mut app, "go !999"), vec![]);
        assert_eq!(toast(&app), "no MR !999 in the queue · name it in full: group/project!42");
    }

    #[test]
    fn go_with_something_else_than_an_mr_says_what_to_type() {
        for typed in ["nonsense", "acme!42", "https://gitlab.com/acme/widgets/-/issues/42"] {
            let mut app = scoped_app();
            assert_eq!(run_line(&mut app, &format!("go {typed}")), vec![]);
            assert_eq!(toast(&app), format!("not an MR: {typed} · try !42, group/project!42 or its link"));
        }
    }

    /// revu on gitlab.com, logged in to github.com too.
    fn on_two_hosts() -> App {
        let mut app = with_queue();
        app.hosts.others = vec![("github.com".into(), Kind::GitHub)];
        app
    }

    #[test]
    fn go_with_a_link_opens_its_mr_on_the_main_host() {
        let actions = run_line(&mut on_two_hosts(), "go https://gitlab.com/acme/tools/-/merge_requests/7/diffs#note_9");
        assert_eq!(actions, vec![Action::Open(MrKey::new("acme/tools", 7))]);
    }

    #[test]
    fn go_with_a_link_of_another_host_i_am_logged_in_to_opens_it_there() {
        let actions = run_line(&mut on_two_hosts(), "go https://github.com/acme/tools/pull/7/files");
        let host = Where::Other("github.com".into());
        assert_eq!(actions, vec![Action::Open(MrKey { host, ..MrKey::new("acme/tools", 7) })]);
    }

    #[test]
    fn go_with_a_link_of_a_host_revu_does_not_use_opens_nothing_and_says_so() {
        let links = [
            ("https://gl.example/acme/widgets/-/merge_requests/42", "gl.example"),
            ("https://gitlab.com@gl.example/acme/widgets/-/merge_requests/42", "gl.example"),
            ("https://gitlab.com:8443/acme/widgets/-/merge_requests/42", "gitlab.com:8443"),
        ];
        for (link, host) in links {
            let mut app = on_two_hosts();
            assert_eq!(run_line(&mut app, &format!("go {link}")), vec![]);
            assert_eq!(toast(&app), format!("not logged in to {host}: run `revu login {host}`"));
        }
    }

    /// !42 of acme/widgets on screen, with a draft to publish.
    fn with_draft_and_agent() -> App {
        let mut app = with_saved_draft();
        app.agent = true;
        app
    }

    const ON_THE_MR: [&str; 6] = ["approve", "publish", "threads", "commits", "review", "copy"];

    fn assert_did_nothing(app: &App, actions: &[Action], line: &str) {
        assert_eq!(actions, [], ":{line}");
        assert!(app.publish.is_none() && app.quick_reviews.is_empty() && !app.should_quit, ":{line}");
        assert!(app.open.as_ref().is_none_or(|open| !open.side_open()), ":{line}");
    }

    #[test]
    fn a_command_that_names_another_mr_than_the_open_one_does_nothing_and_says_which_is_open() {
        let link = "https://gitlab.com/acme/widgets/-/merge_requests/41";
        for verb in ON_THE_MR.into_iter().chain(["a", "p"]) {
            for named in ["!41", "#41", "41", "acme/widgets!41", link] {
                let (mut app, line) = (with_draft_and_agent(), format!("{verb} {named}"));
                let actions = run_line(&mut app, &line);
                assert_did_nothing(&app, &actions, &line);
                assert_eq!(toast(&app), format!("the open MR is !42: `:go {named}` opens the other"), ":{line}");
            }
        }
    }

    #[test]
    fn a_command_that_names_the_open_mr_works_as_without_a_name() {
        let ran = |line: &str| {
            let mut app = with_draft_and_agent();
            let actions = run_line(&mut app, line);
            (actions, app.publish.is_some(), app.open.as_ref().is_some_and(Open::side_open))
        };
        for verb in ON_THE_MR {
            let alone = ran(verb);
            assert_ne!(alone, (vec![], false, false), ":{verb}");
            for named in ["!42", "#42", "42", "acme/widgets!42", "https://gitlab.com/acme/widgets/-/merge_requests/42/diffs"] {
                assert_eq!(ran(&format!("{verb} {named}")), alone, ":{verb} {named}");
            }
        }
    }

    #[test]
    fn the_number_of_the_open_mr_in_another_project_or_on_another_host_names_another_mr() {
        for named in ["acme/billing!42", "https://github.com/acme/widgets/pull/42"] {
            let mut app = with_draft_and_agent();
            app.hosts.others = vec![("github.com".into(), Kind::GitHub)];
            assert_eq!(run_line(&mut app, &format!("approve {named}")), vec![]);
            assert_eq!(toast(&app), format!("the open MR is !42: `:go {named}` opens the other"));
        }
    }

    #[test]
    fn a_number_is_read_in_the_project_of_the_checkout_and_the_open_mr_of_another_one_is_named_in_full() {
        let mut app = with_review();
        app.project = Some("acme/billing".into());
        assert_eq!(run_line(&mut app, "approve !42"), vec![]);
        assert_eq!(toast(&app), "the open MR is acme/widgets!42: `:go !42` opens the other");
    }

    #[test]
    fn a_name_of_another_mr_is_refused_before_what_the_open_one_refuses() {
        let mut app = with_review();
        let mut own = review();
        Arc::make_mut(&mut own.mr).approvals.user_can_approve = false;
        app.apply(Incoming::Review { key: mr_key(), review: Box::new(own), cached: None });
        run_line(&mut app, "approve !41");
        assert_eq!(toast(&app), "the open MR is !42: `:go !41` opens the other");
        run_line(&mut app, "approve !42");
        assert!(toast(&app).starts_with("cannot approve: it is yours"), "{}", toast(&app));
    }

    #[test]
    fn a_review_of_a_named_mr_reads_the_row_under_the_cursor_of_the_queue() {
        let mut app = with_queue();
        app.agent = true;
        let row = app.selected_mr().unwrap().number;
        assert_eq!(run_line(&mut app, "review !41"), vec![]);
        assert_eq!(toast(&app), format!("the MR under the cursor is !{row}: `:go !41` opens the other"));
        assert!(matches!(run_line(&mut app, &format!("review !{row}")).as_slice(), [Action::QuickReview(mr)] if mr.key.number == row));
    }

    #[test]
    fn a_command_that_names_an_mr_with_none_open_says_how_to_open_it() {
        let mut app = with_queue();
        assert_eq!((run_line(&mut app, "approve !41"), toast(&app)), (vec![], "no MR to act on: `:go !41` opens it"));
    }

    #[test]
    fn a_command_that_names_an_mr_while_one_loads_waits_for_it() {
        let mut app = with_review();
        app.open_key(MrKey::new("acme/widgets", 41));
        for named in ["!41", "!42"] {
            assert_eq!((run_line(&mut app, &format!("approve {named}")), toast(&app)), (vec![], "!41 is still loading"), "{named}");
        }
    }

    #[test]
    fn words_after_a_link_are_refused_and_not_dropped() {
        let link = "https://gitlab.com/acme/widgets/-/merge_requests/42";
        for line in [format!("approve {link} now"), format!("go {link} !41")] {
            let mut app = with_review();
            assert_eq!(run_line(&mut app, &line), vec![], ":{line}");
            assert!(toast(&app).starts_with("not an MR: https://"), "{}", toast(&app));
        }
    }

    #[test]
    fn the_number_of_the_open_mr_names_it_when_no_queue_lists_it() {
        let mut app = with_review();
        app.sections = Some(Sections::default());
        assert!(matches!(run_line(&mut app, "approve !42").as_slice(), [Action::Approve { key, .. }] if *key == mr_key()));
    }

    #[test]
    fn letter_case_in_a_project_names_the_same_mr() {
        for named in ["Acme/Widgets!42", "https://gitlab.com/Acme/Widgets/-/merge_requests/42"] {
            let actions = run_line(&mut with_review(), &format!("approve {named}"));
            assert!(matches!(actions.as_slice(), [Action::Approve { key, .. }] if *key == mr_key()), "{named}: {actions:?}");
        }
    }

    #[test]
    fn a_word_after_a_command_that_takes_none_runs_nothing() {
        for verb in ON_THE_MR {
            let mut app = with_draft_and_agent();
            let actions = run_line(&mut app, &format!("{verb} now"));
            assert_did_nothing(&app, &actions, verb);
            assert_eq!(toast(&app), "not an MR: now · try !42, group/project!42 or its link", ":{verb}");
        }
        for verb in ["tracks", "news", "local", "quit", "q", "exit"] {
            let mut app = with_draft_and_agent();
            let actions = run_line(&mut app, &format!("{verb} !42"));
            assert_did_nothing(&app, &actions, verb);
            assert_eq!(toast(&app), format!(":{verb} takes nothing after it"));
        }
    }

    #[test]
    fn a_worktree_takes_no_mr_after_a_command() {
        for verb in ["send", "threads", "forge"] {
            let mut app = local_app();
            let actions = run_line(&mut app, &format!("{verb} !42"));
            assert_did_nothing(&app, &actions, verb);
            assert_eq!(toast(&app), format!(":{verb} takes nothing after it"));
        }
    }

    #[test]
    fn copy_takes_the_link_o_would_open_in_the_browser() {
        let copied = |url: &str| vec![Action::Copy { text: url.into(), done: format!("copied {url}") }];
        let mut app = with_queue();
        assert_eq!(run_line(&mut app, "copy"), copied("https://gitlab.com/acme/widgets/-/merge_requests/42"));
        let mut app = with_review();
        press(&mut app, "]cj");
        let opened = press(&mut app, "o");
        let [Action::OpenUrl(line)] = opened.as_slice() else { panic!("the line in the browser: {opened:?}") };
        assert!(line.contains("/diffs#"), "{line}");
        assert_eq!(run_line(&mut app, "copy"), copied(line));
    }

    #[test]
    fn set_theme_changes_it_now_and_asks_to_save_it() {
        let mut app = with_queue();
        assert_eq!(run_line(&mut app, "set theme=nord"), vec![Action::SaveTheme("nord".into())]);
        assert_eq!(app.theme.name, "nord");
        assert_eq!(run_line(&mut app, "set theme=nope"), vec![]);
        assert!(app.live_toast().unwrap().danger);
    }

    #[test]
    fn tab_completes_verbs_mrs_and_themes_and_up_recalls() {
        let mut app = with_queue();
        press(&mut app, ":pu");
        app.handle_key(code(KeyCode::Tab));
        assert_eq!(app.palette.as_ref().unwrap().input(), "publish ");
        app.handle_key(code(KeyCode::Esc));
        assert!(app.palette.is_none());
        assert!(app.completions_for("go ").contains(&"!42".to_owned()));
        assert!(app.completions_for("set theme=").contains(&"theme=tokyonight".to_owned()));
        run_line(&mut app, "copy");
        press(&mut app, ":");
        app.handle_key(ctrl('p'));
        assert_eq!(app.palette.as_ref().unwrap().input(), "copy", "^p recalls, as in a shell");
    }

    #[test]
    fn up_on_an_empty_line_recalls_the_last_command_and_the_arrows_walk_on() {
        let mut app = with_queue();
        run_line(&mut app, "copy");
        run_line(&mut app, "set theme=nord");
        press(&mut app, ":");
        app.handle_key(code(KeyCode::Up));
        assert_eq!(app.palette.as_ref().unwrap().input(), "set theme=nord");
        app.handle_key(code(KeyCode::Up));
        assert_eq!(app.palette.as_ref().unwrap().input(), "copy");
        app.handle_key(code(KeyCode::Down));
        app.handle_key(code(KeyCode::Down));
        assert_eq!(app.palette.as_ref().unwrap().input(), "");
    }

    #[test]
    fn down_on_an_empty_line_picks_from_the_list_with_history_to_recall() {
        let mut app = with_queue();
        run_line(&mut app, "copy");
        press(&mut app, ":");
        app.handle_key(code(KeyCode::Down));
        let palette = app.palette.as_ref().unwrap();
        assert_eq!((palette.input(), palette.selected), ("", 1));
    }

    #[test]
    fn up_finding_mrs_never_recalls_a_command() {
        let mut app = with_queue();
        run_line(&mut app, "copy");
        app.handle_key(ctrl_k());
        app.handle_key(code(KeyCode::Up));
        assert_eq!(app.palette.as_ref().unwrap().input(), "");
    }

    #[test]
    fn arrows_pick_a_command_from_the_list_and_enter_runs_it_or_waits_for_its_argument() {
        let mut app = with_queue();
        press(&mut app, ":");
        for _ in 0..crate::act::verbs().position(|verb| verb.word == "copy").unwrap() {
            app.handle_key(code(KeyCode::Down));
        }
        app.handle_key(code(KeyCode::Up));
        app.handle_key(code(KeyCode::Down));
        assert!(render(&mut app, 120, 30).contains("▸ copy"), "the picked command stands out");
        let actions = app.handle_key(code(KeyCode::Enter));
        assert!(app.palette.is_none() && matches!(actions.as_slice(), [Action::Copy { .. }]), "copy runs at once");
        press(&mut app, ":g");
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.palette.as_ref().map(Palette::input), Some("go "), "go needs an MR: the line waits for it");
        press(&mut app, "4");
        app.handle_key(code(KeyCode::Down));
        assert_eq!(app.palette.as_ref().unwrap().input(), "go !42 ", "past the verb, ↓ walks the argument's options");
    }

    /// The palette after `line` is typed on commands, then `keys` pressed.
    fn command_line_after(line: &str, keys: &[KeyEvent]) -> App {
        let mut app = with_queue();
        press(&mut app, ":");
        press(&mut app, line);
        press_keys(&mut app, keys);
        app
    }

    /// The palette's line, with `|` where its cursor is.
    fn line_with_cursor(app: &App) -> String {
        let (before, under, after) = app.palette.as_ref().unwrap().field().split();
        format!("{before}|{under}{after}")
    }

    #[test]
    fn left_and_right_move_the_cursor_of_the_palette_by_character() {
        let left = code(KeyCode::Left);
        assert_eq!(line_with_cursor(&command_line_after("go !42", &[left, left, code(KeyCode::Right)])), "go !4|2");
    }

    #[test]
    fn alt_left_and_alt_right_move_the_cursor_of_the_palette_by_word() {
        let back = alt(KeyCode::Left);
        assert_eq!(line_with_cursor(&command_line_after("go !42 now", &[back, back, back, alt(KeyCode::Right)])), "go| !42 now");
    }

    #[test]
    fn alt_b_and_alt_f_move_by_word_in_the_palette_and_type_no_letter() {
        let app = command_line_after("go !42", &[alt(KeyCode::Char('b')), alt(KeyCode::Char('b')), alt(KeyCode::Char('f'))]);
        assert_eq!(line_with_cursor(&app), "go| !42");
    }

    #[test]
    fn a_character_is_typed_where_the_cursor_of_the_palette_is() {
        assert_eq!(line_with_cursor(&command_line_after("go !2", &[code(KeyCode::Left), key('4')])), "go !4|2");
    }

    #[test]
    fn alt_backspace_in_the_palette_deletes_the_word_before_the_cursor() {
        assert_eq!(line_with_cursor(&command_line_after("go !42 now", &[alt(KeyCode::Left), alt(KeyCode::Backspace)])), "go |now");
    }

    #[test]
    fn ctrl_u_in_the_palette_deletes_back_to_the_start_of_the_line() {
        assert_eq!(line_with_cursor(&command_line_after("go !42", &[alt(KeyCode::Left), ctrl('u')])), "|!42");
    }

    #[test]
    fn ctrl_k_in_the_open_palette_keeps_the_line_and_the_mode() {
        let app = command_line_after("go !42", &[alt(KeyCode::Left), ctrl_k()]);
        assert_eq!((line_with_cursor(&app).as_str(), app.palette.as_ref().unwrap().mode), ("go |!42", Mode::Commands));
    }

    #[test]
    fn right_at_the_end_of_the_line_takes_the_ghost() {
        assert_eq!(line_with_cursor(&command_line_after("pu", &[code(KeyCode::Right)])), "publish |");
    }

    #[test]
    fn right_inside_the_line_moves_the_cursor_and_takes_no_ghost() {
        assert_eq!(line_with_cursor(&command_line_after("pu", &[code(KeyCode::Left), code(KeyCode::Right)])), "pu|");
    }

    #[test]
    fn end_inside_the_line_goes_to_its_end_and_takes_no_ghost() {
        assert_eq!(line_with_cursor(&command_line_after("pu", &[code(KeyCode::Home), code(KeyCode::End)])), "pu|");
    }

    #[test]
    fn backspace_at_the_start_of_a_typed_line_keeps_the_palette_open() {
        assert_eq!(line_with_cursor(&command_line_after("go", &[code(KeyCode::Home), code(KeyCode::Backspace)])), "|go");
    }

    #[test]
    fn ctrl_n_and_ctrl_p_move_the_highlight_in_the_list_of_mrs() {
        let mut app = with_queue();
        press_keys(&mut app, &[ctrl_k(), ctrl('n'), ctrl('n'), ctrl('p')]);
        assert_eq!(app.palette.as_ref().unwrap().selected, 1);
    }

    #[test]
    fn ctrl_k_finds_mrs() {
        let mut app = with_review();
        app.handle_key(ctrl_k());
        assert_eq!(app.palette.as_ref().unwrap().mode, Mode::Mrs);
        press(&mut app, "!41");
        assert_eq!(palette_labels(&app), ["!41 fix: flaky cache test"]);
        let actions = app.handle_key(code(KeyCode::Enter));
        assert!(matches!(actions.as_slice(), [Action::Open(key)] if key.number == 41));
    }

    #[test]
    fn the_mr_search_combines_author_label_number_and_words() {
        let mut app = with_queue();
        app.handle_key(ctrl_k());
        press(&mut app, "@omar");
        assert_eq!(palette_labels(&app), ["!42 feat: charge cards at checkout", "!35 infra: new runner"]);
        press(&mut app, " run");
        assert_eq!(palette_labels(&app), ["!35 infra: new runner"], "words rank what the terms keep");
        app.handle_key(code(KeyCode::Esc));
        app.handle_key(ctrl_k());
        press(&mut app, "@nobody");
        assert_eq!(palette_labels(&app), [] as [String; 0]);
    }

    #[test]
    fn greater_than_switches_to_commands_and_backspace_comes_back_to_mrs() {
        let mut app = with_queue();
        app.handle_key(ctrl_k());
        press(&mut app, ">co");
        assert_eq!(app.palette.as_ref().unwrap().mode, Mode::Commands);
        app.handle_key(code(KeyCode::Tab));
        assert_eq!(app.palette.as_ref().unwrap().input(), "copy ");
        app.handle_key(code(KeyCode::Enter));
        assert!(app.palette.is_none());
        app.handle_key(ctrl_k());
        press(&mut app, ">");
        app.handle_key(code(KeyCode::Backspace));
        assert_eq!(app.palette.as_ref().unwrap().mode, Mode::Mrs);
        app.handle_key(code(KeyCode::Backspace));
        assert!(app.palette.is_none(), "a backspace on nothing closes it");
    }

    #[test]
    fn command_k_opens_the_palette_on_mrs_and_command_shift_k_on_commands() {
        let mut app = with_queue();
        app.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::SUPER));
        assert_eq!(app.palette.as_ref().map(|p| p.mode), Some(Mode::Mrs));
        app.handle_key(code(KeyCode::Esc));
        app.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::SUPER | KeyModifiers::SHIFT));
        assert_eq!(app.palette.as_ref().map(|p| p.mode), Some(Mode::Commands));
        app.handle_key(code(KeyCode::Esc));
        press(&mut app, ":");
        assert_eq!(app.palette.as_ref().map(|p| p.mode), Some(Mode::Commands), "`:` keeps its muscle memory");
    }

    /// The palette on `zyx`, over a queue whose open MRs are `numbers`, all of that title.
    fn finding_zyx_among(numbers: &[u64]) -> App {
        let mut app = with_zyx_queue(scoped_app(), numbers);
        app.handle_key(ctrl_k());
        press(&mut app, "zyx");
        app
    }

    fn with_zyx_queue(mut app: App, numbers: &[u64]) -> App {
        let first = scoped_sections().all().next().unwrap().clone();
        let zyx = |number: &u64| QueueMr { number: *number, title: "zyx".into(), ..first.clone() };
        let sections = Sections { open: numbers.iter().map(zyx).collect(), ..scoped_sections() };
        app.apply(queue_answer(Some("acme/widgets"), sections, false));
        app
    }

    fn opened(number: u64) -> Vec<Action> {
        vec![Action::Open(MrKey::new("acme/widgets", number))]
    }

    #[test]
    fn the_highlight_follows_its_mr_when_the_queue_grows_above_it() {
        let mut app = finding_zyx_among(&[2, 3]);
        app.handle_key(code(KeyCode::Down));
        let mut app = with_zyx_queue(app, &[1, 2, 3]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(3));
    }

    #[test]
    fn the_highlight_nobody_moved_goes_to_the_best_match_of_a_queue_that_lands_late() {
        let mut app = with_zyx_queue(finding_zyx_among(&[2, 3]), &[1, 2, 3]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(1));
    }

    #[test]
    fn the_highlight_follows_its_mr_down_again_from_the_first_row() {
        let mut app = finding_zyx_among(&[2, 3]);
        app.handle_key(code(KeyCode::Down));
        let mut app = with_zyx_queue(with_zyx_queue(app, &[3]), &[1, 3]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(3));
    }

    #[test]
    fn the_highlight_goes_to_the_best_match_when_its_own_mr_leaves_the_queue() {
        let mut app = finding_zyx_among(&[1, 2, 3]);
        press_keys(&mut app, &[code(KeyCode::Down); 2]);
        let mut app = with_zyx_queue(app, &[1, 2]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(1));
    }

    #[test]
    fn a_pick_that_left_does_not_take_the_highlight_when_it_comes_back() {
        let mut app = finding_zyx_among(&[2, 3]);
        app.handle_key(code(KeyCode::Down));
        let mut app = with_zyx_queue(with_zyx_queue(app, &[2]), &[2, 3]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(2));
    }

    #[test]
    fn a_picked_mr_stays_listed_when_new_ones_push_it_past_the_last_row() {
        let numbers: Vec<u64> = (1..=14).collect();
        let mut app = finding_zyx_among(&numbers[2..]);
        press_keys(&mut app, &[code(KeyCode::Down); 11]);
        let mut app = with_zyx_queue(app, &numbers);
        assert_eq!(palette_labels(&app).len(), 12);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(14));
    }

    #[test]
    fn a_picked_mr_stays_listed_when_the_other_space_takes_its_row() {
        let numbers: Vec<u64> = (1..=12).collect();
        let mut app = with_zyx_queue(scoped_app(), &numbers);
        app.handle_key(ctrl_k());
        press_keys(&mut app, &[code(KeyCode::Down); 11]);
        let picked = palette_labels(&app).remove(11);
        let elsewhere = OtherRows { kind: Kind::GitHub, me: "nina".into(), mrs: sections().all().cloned().collect() };
        app.apply(Incoming::OtherSpace(Some(elsewhere)));
        assert!(palette_labels(&app).contains(&picked), "{picked}");
        let palette = app.palette.as_ref().unwrap();
        assert_eq!(palette_labels(&app)[palette.selected], picked);
    }

    #[test]
    fn typing_after_a_pick_puts_the_highlight_back_on_the_best_match() {
        let mut app = finding_zyx_among(&[2, 3]);
        press_keys(&mut app, &[code(KeyCode::Down), code(KeyCode::Backspace)]);
        let mut app = with_zyx_queue(app, &[1, 2, 3]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(1));
    }

    #[test]
    fn pasting_after_a_pick_puts_the_highlight_back_on_the_best_match() {
        let mut app = with_zyx_queue(scoped_app(), &[2, 3]);
        press_keys(&mut app, &[ctrl_k(), code(KeyCode::Down)]);
        app.handle_paste("zyx");
        let mut app = with_zyx_queue(app, &[1, 2, 3]);
        assert_eq!(app.handle_key(code(KeyCode::Enter)), opened(1));
    }

    #[test]
    fn the_highlight_follows_its_command_when_an_answer_offers_another_above_it() {
        let review_with = |can_approve| {
            let mut review = review();
            Arc::make_mut(&mut review.mr).approvals.user_can_approve = can_approve;
            Incoming::Review { key: mr_key(), review: Box::new(review), cached: None }
        };
        let highlighted = |app: &App| {
            let palette = app.palette.as_ref().unwrap();
            app.listed_rows(palette).into_iter().nth(palette.selected)
        };
        let mut app = with_review();
        app.apply(review_with(false));
        press(&mut app, ":");
        press_keys(&mut app, &[code(KeyCode::Down); 2]);
        assert_eq!(highlighted(&app), Some(PaletteRow::Command("publish")));
        app.apply(review_with(true));
        assert!(app.listed_rows(app.palette.as_ref().unwrap()).contains(&PaletteRow::Command("approve")));
        assert_eq!(highlighted(&app), Some(PaletteRow::Command("publish")));
    }

    #[test]
    fn a_short_screen_says_how_many_mrs_are_below() {
        let numbers: Vec<u64> = (901..=910).collect();
        let mut app = finding_zyx_among(&numbers);
        app.finished_search = None;
        let screen = render(&mut app, 120, 13);
        assert!(screen.contains("!906 zyx") && !screen.contains("!907 zyx") && screen.contains("↓ 4 more"), "{screen}");
    }

    #[test]
    fn a_list_of_one_row_shows_the_highlighted_mr() {
        let screen = render(&mut finding_zyx_among(&[901, 902]), 120, 7);
        assert!(screen.contains("!901 zyx") && !screen.contains("more"), "{screen}");
    }

    #[test]
    fn a_short_screen_scrolls_to_the_highlighted_mr() {
        let numbers: Vec<u64> = (901..=910).collect();
        let mut app = finding_zyx_among(&numbers);
        press_keys(&mut app, &[code(KeyCode::Down); 9]);
        let screen = render(&mut app, 120, 13);
        assert!(screen.contains("!910 zyx") && !screen.contains("more"), "{screen}");
    }
}

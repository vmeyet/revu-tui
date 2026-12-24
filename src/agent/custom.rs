//! Another agent than Claude Code: two commands of the reader's, with the MR or the branch filled in.
//! revu cannot ask such an agent what it runs, so a session is either the one revu remembers or a new one.
//! A remembered one whose folder is gone opens again only once that same folder is back.
use super::{Agent, Call, Case, Choice, Kept, Ready, Step, Subject};
use anyhow::{Context, Result, bail};
use std::path::Path;

const PLACEHOLDERS: [&str; 10] = ["ref", "iid", "url", "author", "project", "branch", "target", "dir", "name", "title"];

/// The command splits into words, starts with a program and names only placeholders revu fills; checked
/// when the config loads. A program that is a placeholder would run text the forge wrote.
pub(crate) fn check(command: &str, key: &str) -> Result<()> {
    crate::program::check(command, key)?;
    let program = command.split_whitespace().next().unwrap_or_default();
    if crate::share::placeholders(program).next().is_some() {
        bail!("`{key}` starts with a placeholder: its first word is the program to run");
    }
    crate::share::check_placeholders(command, key, &PLACEHOLDERS)
}

pub(super) fn session(
    agent: &Agent,
    start: &str,
    open: Option<&str>,
    subject: &Subject,
    kept: Option<&Kept>,
    choice: &Choice,
) -> Result<Step> {
    let remembered = kept.zip(open);
    if let Some((kept, open)) = remembered
        && agent.run.has_folder(&kept.dir)
    {
        return reopened(open, subject, kept, Case::Remembered, None).map(Step::from);
    }
    if choice.starts_none() {
        return Ok(Step::Pick(vec![]));
    }
    let folder = match remembered {
        Some((kept, _)) => agent.folder_again(subject, &kept.name, &kept.dir)?,
        None => agent.folder(subject)?,
    };
    if let Some((kept, open)) = remembered.filter(|(kept, _)| kept.dir == folder.dir) {
        return reopened(open, subject, kept, Case::Restored, folder.notice).map(Step::from);
    }
    let case = if remembered.is_some() { Case::Replaced } else { Case::New };
    let name = subject.session_name();
    let call = call(start, subject, &name, &folder.dir)?;
    let kept = Kept { name, dir: folder.dir, id: None, pane: None };
    Ok(Step::from(Ready { kept, call, case, notice: folder.notice }))
}

/// The `open` command on the session revu remembers, in the folder it was started in.
fn reopened(open: &str, subject: &Subject, kept: &Kept, case: Case, notice: Option<String>) -> Result<Ready> {
    let call = call(open, subject, &kept.name, &kept.dir)?;
    Ok(Ready { kept: kept.clone(), call, case, notice })
}

/// The command's words with the subject filled in, word by word after the split, so a title with a quote stays one word.
/// A branch has no number, link, author or project: those are left empty, and its name is its `{ref}` and `{title}`.
fn call(command: &str, subject: &Subject, name: &str, dir: &Path) -> Result<Call> {
    let words = shell_words::split(command).with_context(|| format!("`{command}` does not split into words"))?;
    let (folder, name) = (dir.to_string_lossy().into_owned(), name.to_owned());
    let values = match subject {
        Subject::Mr(mr) => {
            let fields = &mr.fields;
            [
                fields.reference.clone(),
                fields.number.to_string(),
                fields.url.clone(),
                fields.author.clone(),
                fields.project.clone(),
                fields.branch.clone(),
                mr.target.clone(),
                folder,
                name,
                fields.title.clone(),
            ]
        }
        Subject::Branch(branch) => {
            let none = String::new;
            [
                branch.name.clone(),
                none(),
                none(),
                none(),
                none(),
                branch.name.clone(),
                branch.target.clone(),
                folder,
                name,
                branch.name.clone(),
            ]
        }
    };
    let fill = |word: &String| {
        PLACEHOLDERS.iter().zip(&values).fold(word.clone(), |word, (name, value)| word.replace(&format!("{{{name}}}"), value))
    };
    Ok(Call::new(&words.iter().map(fill).collect::<Vec<_>>()).in_dir(dir))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ELSEWHERE, Script, WORKTREE, agent, branch, cache, handed, mr, on_screen};
    use super::super::{Handoff, Harness, Outcome, Terminal, place};
    use super::*;
    use std::path::PathBuf;

    const START: &str = "aider --message 'Review {ref} \"{title}\" by {author}: {url} ({branch} into {target})' --name {name}";

    fn custom(open: Option<&str>) -> Harness {
        Harness::Custom { start: START.into(), open: open.map(str::to_owned) }
    }

    #[test]
    fn commands_name_only_placeholders_revu_fills() {
        assert!(check(START, "agent.start").is_ok());
        assert!(check("aider --config '{\"a\": 1}' {dir} {iid} {project}", "agent.start").is_ok(), "JSON braces are not placeholders");
        let typo = check("aider {titel}", "agent.start").unwrap_err().to_string();
        assert!(typo.contains("agent.start") && typo.contains("{titel}") && typo.contains("{title}"), "{typo}");
        assert!(check("aider 'open", "agent.open").unwrap_err().to_string().contains("agent.open"));
        assert!(check(" ", "agent.start").is_err());
        let program = check("{title} --review", "agent.start").unwrap_err().to_string();
        assert!(program.contains("agent.start") && program.contains("program"), "{program}");
    }

    #[test]
    fn drafts_cannot_be_sent_to_another_agent_and_nothing_runs() {
        let (agent, script) = agent(custom(None), Script::default(), false);
        let (_dir, cache) = cache();
        assert!(agent.send(&branch(), &cache, "My review").unwrap_err().to_string().contains("Claude Code"));
        assert_eq!(script.lines(), [] as [String; 0]);
    }

    #[test]
    fn the_first_time_the_start_command_runs_in_the_worktree_with_the_mr_filled_in() {
        let (agent, script) = agent(custom(Some("aider --restore {dir}")), Script::default(), false);
        let (_dir, cache) = cache();
        let Handoff { call, said } = handed(agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap());
        assert_eq!(
            call.argv,
            [
                "aider",
                "--message",
                "Review !42 \"charge cards at checkout\" by omar: https://gitlab.com/acme/widgets/-/merge_requests/42 (feat/checkout into main)",
                "--name",
                "revu: !42 charge cards at checkout",
            ]
        );
        assert_eq!(call.dir, Some(PathBuf::from(WORKTREE)));
        assert_eq!(said, "a new session for !42 · revu: !42 charge cards at checkout");
        assert!(script.lines().iter().all(|line| line.starts_with("git ")), "only git ran: {:?}", script.lines());
    }

    #[test]
    fn the_next_time_the_open_command_runs_in_the_folder_revu_remembered() {
        let (agent, script) = agent(custom(Some("aider --restore {dir}")), Script::default(), false);
        let (_dir, cache) = cache();
        agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap();
        let before = script.calls().len();
        let Handoff { call, said } = handed(agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap());
        assert_eq!(call, Call::new(&["aider", "--restore", WORKTREE]).in_dir(Path::new(WORKTREE)));
        assert!(said.starts_with("the session revu remembered for !42"), "{said}");
        assert_eq!(script.calls().len(), before, "nothing is looked for: no git, no list");
    }

    const OPEN: &str = "aider --restore {dir}";

    fn remembered_in(dir: &str) -> (tempfile::TempDir, crate::cache::Cache) {
        let (root, cache) = cache();
        let kept = Kept { name: "revu: !42 charge cards at checkout".into(), dir: dir.into(), id: None, pane: None };
        cache.write(&crate::cache::keys::session(&mr().key), &kept).unwrap();
        (root, cache)
    }

    #[test]
    fn the_open_command_runs_in_the_remembered_folder_once_its_gone_worktree_is_added_back() {
        let (agent, script) = agent(custom(Some(OPEN)), Script::default().without_folder(WORKTREE), false);
        let (_dir, cache) = remembered_in(WORKTREE);
        let Handoff { call, said } = handed(agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap());
        assert_eq!(call, Call::new(&["aider", "--restore", WORKTREE]).in_dir(Path::new(WORKTREE)));
        assert_eq!(said, "the session of !42, resumed in its worktree added back · revu: !42 charge cards at checkout");
        let add = format!("git worktree add {WORKTREE} feat/checkout");
        assert!(script.lines().contains(&add), "{:?}", script.lines());
    }

    #[test]
    fn a_remembered_folder_that_does_not_come_back_where_it_was_starts_a_new_session_in_the_worktree() {
        let (agent, _script) = agent(custom(Some(OPEN)), Script::default().without_folder(ELSEWHERE), false);
        let (_dir, cache) = remembered_in(ELSEWHERE);
        let Handoff { call, said } = handed(agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap());
        assert_eq!((call.argv[0].as_str(), call.dir), ("aider", Some(PathBuf::from(WORKTREE))));
        assert_eq!(call.argv[1], "--message", "start runs, not open");
        assert_eq!(said, "a new session for !42, the old one's folder is gone · revu: !42 charge cards at checkout");
    }

    #[test]
    fn asking_for_the_list_says_there_is_none_and_runs_nothing() {
        let (agent, script) = on_screen(custom(Some(OPEN)), Script::default(), place::Screen::Terminal(Terminal::Ghostty));
        let (_dir, cache) = remembered_in(WORKTREE);
        let err = agent.open(&Subject::Mr(mr()), &cache, Choice::List).unwrap_err().to_string();
        assert_eq!(err, "no list of sessions: revu cannot ask the agent of `[agent] start` which ones it has");
        assert_eq!(script.lines(), [] as [String; 0]);
    }

    #[test]
    fn without_an_open_command_start_runs_again() {
        let (agent, _script) = agent(custom(None), Script::default(), false);
        let (_dir, cache) = cache();
        agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap();
        let Handoff { call, said } = handed(agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap());
        assert_eq!(call.argv[0], "aider");
        assert!(said.starts_with("a new session for !42"), "{said}");
    }

    #[test]
    fn a_finished_mr_opens_the_remembered_session_and_starts_none() {
        let (agent, script) = agent(custom(Some(OPEN)), Script::default(), false);
        let (_dir, cache) = cache();
        let open = |cache| agent.open(&Subject::Mr(mr()), cache, Choice::FindExisting).unwrap();
        assert_eq!((open(&cache), script.lines()), (Outcome::Pick(vec![]), vec![]));
        let (_dir, cache) = remembered_in(WORKTREE);
        assert_eq!(handed(open(&cache)).call.argv[..2], ["aider", "--restore"]);
    }

    #[test]
    fn on_a_finished_mr_a_remembered_session_whose_folder_is_gone_starts_nothing() {
        let (agent, script) = agent(custom(Some(OPEN)), Script::default().without_folder(ELSEWHERE), false);
        let (_dir, cache) = remembered_in(ELSEWHERE);
        let outcome = agent.open(&Subject::Mr(mr()), &cache, Choice::FindExisting).unwrap();
        assert_eq!((outcome, script.lines()), (Outcome::Pick(vec![]), vec![]));
    }

    #[test]
    fn in_tmux_the_command_gets_a_pane_in_the_worktree_marked_with_the_session_name() {
        let wide = Script::default().says("tmux display-message", "200\n").says("tmux split-window", "%5\n");
        let (agent, script) = agent(custom(None), wide, true);
        let (_dir, cache) = cache();
        assert!(matches!(agent.open(&Subject::Mr(mr()), &cache, Choice::Find).unwrap(), Outcome::Shown(_)));
        let lines = script.lines();
        let pane = lines.iter().find(|line| line.starts_with("tmux split-window")).unwrap();
        assert!(pane.starts_with(&format!("tmux split-window -h -P -F #{{pane_id}} -c {WORKTREE} aider --message")), "{pane}");
        assert_eq!(lines.last().unwrap(), "tmux set-option -p -t %5 @revu_session revu: !42 charge cards at checkout");
    }

    #[test]
    fn a_branch_starts_in_its_own_worktree_with_its_name_as_ref_and_title_and_no_mr_fields() {
        let (agent, script) = agent(custom(None), Script::default(), false);
        let (_dir, cache) = cache();
        let Handoff { call, said } = handed(agent.open(&Subject::Branch(branch()), &cache, Choice::Find).unwrap());
        let message = "Review feat/checkout \"feat/checkout\" by :  (feat/checkout into main)";
        assert_eq!(call.argv, ["aider", "--message", message, "--name", "revu: feat/checkout"]);
        assert_eq!((call.dir, said.as_str()), (Some(PathBuf::from(WORKTREE)), "a new session for feat/checkout · revu: feat/checkout"));
        assert_eq!(script.lines(), [] as [String; 0], "no worktree is looked for");
    }
}

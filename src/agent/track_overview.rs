//! The lines Claude Code writes on a track and its steps: one run with no tool, over a prompt.
use super::claude::{self, Tools};
use super::{Agent, Call, Harness, Stop};
use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

/// No answer that keeps to a line per step is as long.
const MOST_ANSWER_BYTES: u64 = 256 * 1024;

/// A line on a track, and those on its steps by their id, as the program printed them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TrackLines {
    pub(crate) track: String,
    pub(crate) steps: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Answer {
    track: String,
    #[serde(default)]
    steps: Vec<StepLine>,
}

#[derive(Deserialize)]
struct StepLine {
    id: String,
    line: String,
}

impl Agent {
    /// Claude Code runs without a session for it; no other agent does.
    pub(crate) fn writes_overviews(&self) -> bool {
        matches!(self.harness, Harness::Claude { .. })
    }

    /// What `model` answers to `prompt` on a track, run in `dir`, which holds nothing, until `stop`. An error repeats nothing the program
    /// printed, as it may be words of the plan or of an MR, and the error goes to the log. Blocking.
    pub(crate) fn track_overview(&self, prompt: String, model: &str, dir: &Path, stop: Stop) -> Result<TrackLines> {
        ensure!(self.writes_overviews(), "overviews are written by Claude Code only: `[agent] start` names another agent");
        let call = claude::one_shot(prompt, &schema(), Some(model), Tools::None, dir).slow();
        let call = Call { stop: Some(stop), most_bytes: MOST_ANSWER_BYTES + 1, ..call };
        let printed = self.run.output(&call).map_err(|error| not_run(&error))?;
        ensure!(printed.len() as u64 <= MOST_ANSWER_BYTES, "the overview is too long");
        let Answer { track, steps } =
            claude::answer_in(&printed, "the overview").ok().context("Claude Code gave no answer revu can read")?;
        Ok(TrackLines { track, steps: steps.into_iter().map(|step| (step.id, step.line)).collect() })
    }
}

/// `error` without its words.
fn not_run(error: &anyhow::Error) -> anyhow::Error {
    match error.root_cause().downcast_ref::<std::io::Error>() {
        Some(io) => anyhow!("Claude Code did not run: {}", io.kind()),
        None => anyhow!("Claude Code failed, or was stopped"),
    }
}

/// Names no step: it goes on the command line, which every user of the machine can read.
fn schema() -> String {
    let step = json!({"type": "object", "properties": {"id": {"type": "string"}, "line": {"type": "string"}}, "required": ["id", "line"]});
    let properties = json!({"track": {"type": "string"}, "steps": {"type": "array", "items": step}});
    json!({"type": "object", "properties": properties, "required": ["track", "steps"]}).to_string()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Script, claude};
    use super::*;

    /// What Claude Code gives when `script` answers for it, and how it was called.
    fn asked(script: Script) -> (Result<TrackLines>, Call) {
        let jobs = tempfile::tempdir().unwrap();
        let (agent, script) = claude(script, jobs.path(), false);
        let lines = agent.track_overview("Step !1: export".into(), "haiku", Path::new("/empty"), Stop::default());
        let call = script.calls().into_iter().find(|call| call.program() == "claude").unwrap();
        (lines, call)
    }

    fn printing(printed: &str) -> (Result<TrackLines>, Call) {
        asked(Script::default().says("claude -p", printed))
    }

    fn answer(track: &str) -> String {
        let steps = json!([{"id": "!1", "line": "Adds the export."}]);
        json!({"is_error": false, "result": "", "structured_output": {"track": track, "steps": steps}}).to_string()
    }

    #[test]
    fn it_runs_with_no_tool_and_nothing_of_the_track_on_the_command_line() {
        let (lines, call) = printing(&answer("Exports."));
        let steps = [("!1".to_owned(), "Adds the export.".to_owned())].into();
        assert_eq!(lines.unwrap(), TrackLines { track: "Exports.".into(), steps });
        let tools = call.argv.iter().position(|word| word == "--tools").unwrap();
        assert_eq!((call.argv[tools + 1].as_str(), call.argv.last().unwrap().as_str()), ("", "--model=haiku"));
        assert_eq!(call.dir.as_deref(), Some(Path::new("/empty")));
        assert_eq!(call.most_bytes, MOST_ANSWER_BYTES + 1, "the rest of a longer answer is never read");
        assert!(!call.argv.iter().any(|word| word.contains("export")), "{:?}", call.argv);
        assert_eq!(call.input.as_deref(), Some("Step !1: export"));
    }

    #[test]
    fn a_bad_answer_is_an_error() {
        let failed = json!({"is_error": true, "result": "no credit", "structured_output": null}).to_string();
        for printed in ["", "{}", "[]", &failed, &answer(&"x".repeat(256 * 1024))] {
            assert!(printing(printed).0.is_err(), "{}", printed.len());
        }
    }

    #[test]
    fn an_error_repeats_nothing_the_agent_said() {
        let failed = json!({"is_error": true, "result": "Falcon"}).to_string();
        let misshapen = json!({"structured_output": {"track": "x", "steps": "Falcon"}}).to_string();
        let not_run = asked(Script::default().fails("claude -p", "`claude -p` failed: Falcon")).0;
        for refused in [not_run, printing(&failed).0, printing(&misshapen).0] {
            let said = format!("{:#}", refused.unwrap_err());
            assert!(!said.contains("Falcon"), "{said}");
        }
    }
}

//! The log file, `revu.log` in the cache root; never the terminal, which the TUI owns.
//! `REVU_LOG` sets the level. A request line holds its method, host, path, status and time:
//! never a header, so never a token, and never a query, which may carry a signed link's secret.
use crate::cache::Cache;
use crate::program::ProgramOutput;
use std::io::Write;
use std::time::Instant;
use tracing::level_filters::LevelFilter;

const FILE: &str = "revu.log";
const LEVEL: &str = "REVU_LOG";
const DEFAULT_LEVEL: LevelFilter = LevelFilter::WARN;
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const HTTP: &str = "revu::http";

/// Logs to the file for the rest of the process; a file that cannot open leaves revu unlogged, not stopped.
pub fn start() {
    let level = level(std::env::var(LEVEL).ok().as_deref());
    if level == LevelFilter::OFF {
        return;
    }
    let Ok(file) = Rolling::open(Cache::shared(), MAX_BYTES) else { return };
    #[expect(clippy::let_underscore_must_use, reason = "`start` runs once per process, so no subscriber is set before")]
    let _ = tracing::subscriber::set_global_default(subscriber(std::sync::Mutex::new(file), level));
}

/// The log file, rolled over again whenever it passes `max` bytes, so a warning repeated at every
/// poll through a long session still keeps it under twice `max`.
struct Rolling {
    cache: Cache,
    max: u64,
    file: std::fs::File,
    size: u64,
}

impl Rolling {
    fn open(cache: Cache, max: u64) -> anyhow::Result<Self> {
        let file = cache.append(FILE, max)?;
        let size = file.metadata()?.len();
        Ok(Self { cache, max, file, size })
    }

    fn roll_over(&mut self) {
        match Self::open(self.cache.clone(), self.max) {
            Ok(next) => *self = next,
            // A log that cannot roll over has nowhere to say so: it goes on in the same file and tries again later.
            Err(_) => self.size = 0,
        }
    }
}

impl Write for Rolling {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.size > self.max {
            self.roll_over();
        }
        let written = self.file.write(bytes)?;
        self.size += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// Only revu's own events: the HTTP libraries below log frames and headers at their debug levels.
fn subscriber<W>(writer: W, level: LevelFilter) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'w> tracing_subscriber::fmt::MakeWriter<'w> + Send + Sync + 'static,
{
    use tracing_subscriber::layer::SubscriberExt;
    let only_revu = tracing_subscriber::filter::Targets::new().with_target(env!("CARGO_CRATE_NAME"), level);
    tracing_subscriber::fmt().with_writer(writer).with_ansi(false).with_max_level(level).finish().with(only_revu)
}

/// A level `REVU_LOG` names (`error` to `trace`, or `off`); anything else keeps the default.
fn level(variable: Option<&str>) -> LevelFilter {
    variable.and_then(|v| v.trim().parse().ok()).unwrap_or(DEFAULT_LEVEL)
}

/// `error` and its causes as `{:#}` writes them, without the words a program printed.
pub(crate) fn without_output(error: &anyhow::Error) -> String {
    let said = |cause: &(dyn std::error::Error + 'static)| {
        if cause.is::<ProgramOutput>() { "what it printed is not logged".to_owned() } else { cause.to_string() }
    };
    error.chain().map(said).collect::<Vec<_>>().join(": ")
}

/// Work the reader's flow goes on without, such as a cache write: a failure is left in the log, not handed back.
pub(crate) trait OrWarn {
    /// `what` names the work in the log line, before the error.
    fn or_warn(self, what: &str);
}

impl<T, E: Into<anyhow::Error>> OrWarn for Result<T, E> {
    fn or_warn(self, what: &str) {
        if let Err(e) = self {
            tracing::warn!("{what} failed: {}", without_output(&e.into()));
        }
    }
}

/// Sends `request` like `RequestBuilder::send`, and logs its line once it is answered or not.
pub(crate) async fn send(request: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    let (client, request) = request.build_split();
    let request = request?;
    let line = Line::start(request.method(), request.url());
    let sent = client.execute(request).await;
    line.write(sent.as_ref().ok().map(|r| r.status().as_u16()));
    sent
}

/// One request on the clock.
struct Line {
    method: String,
    target: String,
    started: Instant,
}

impl Line {
    fn start(method: &reqwest::Method, url: &url::Url) -> Self {
        Self { method: method.to_string(), target: format!("{}{}", url.host_str().unwrap_or("?"), url.path()), started: Instant::now() }
    }

    /// `status` is `None` when no answer came back at all.
    fn write(self, status: Option<u16>) {
        let Self { method, target, started } = self;
        let ms = started.elapsed().as_millis();
        match status {
            Some(status) if status < 400 => tracing::info!(target: HTTP, "{method} {target} {status} {ms}ms"),
            Some(status) => tracing::warn!(target: HTTP, "{method} {target} {status} {ms}ms"),
            None => tracing::warn!(target: HTTP, "{method} {target} no answer {ms}ms"),
        }
    }
}

/// Reading back what the running test logged. One global subscriber writes each thread's lines
/// to that thread's buffer: scoped subscribers race over tracing's shared callsite cache.
#[cfg(test)]
pub(crate) mod capture {
    use std::cell::RefCell;
    use tracing::level_filters::LevelFilter;

    thread_local! {
        static LOGGED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Forgets what this thread logged so far.
    pub(crate) fn start() {
        static GLOBAL: std::sync::Once = std::sync::Once::new();
        GLOBAL.call_once(|| {
            #[expect(clippy::let_underscore_must_use, reason = "`call_once` sets it once per test binary")]
            let _ = tracing::subscriber::set_global_default(super::subscriber(|| ThisThread, LevelFilter::TRACE));
        });
        LOGGED.with_borrow_mut(Vec::clear);
    }

    /// What this thread logged since [`start`].
    pub(crate) fn text() -> String {
        LOGGED.with_borrow(|bytes| String::from_utf8_lossy(bytes).into_owned())
    }

    struct ThisThread;

    impl std::io::Write for ThisThread {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            LOGGED.with_borrow_mut(|logged| logged.extend_from_slice(bytes));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_comes_from_the_variable_else_warn() {
        assert_eq!(level(Some("debug")), LevelFilter::DEBUG);
        assert_eq!(level(Some(" off ")), LevelFilter::OFF);
        assert_eq!(level(Some("loud")), LevelFilter::WARN);
        assert_eq!(level(None), LevelFilter::WARN);
    }

    #[test]
    fn the_log_rolls_over_mid_session_once_past_its_cap() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        let mut log = Rolling::open(cache.clone(), 8).unwrap();
        log.write_all(b"first").unwrap();
        log.write_all(b"second").unwrap();
        log.write_all(b"third").unwrap();
        assert_eq!(cache.read_bytes("revu.log.1").as_deref(), Some(&b"firstsecond"[..]), "a line is never cut");
        assert_eq!(cache.read_bytes("revu.log").as_deref(), Some(&b"third"[..]));
    }

    #[test]
    fn a_request_line_names_method_host_path_and_status_without_the_query() {
        capture::start();
        let url = |raw: &str| url::Url::parse(raw).unwrap();
        Line::start(&reqwest::Method::GET, &url("https://gitlab.com/api/v4/user?private_token=glpat-xxxx")).write(Some(200));
        Line::start(&reqwest::Method::POST, &url("https://api.typesafe.ai/v1/systemone")).write(None);
        let text = capture::text();
        assert!(text.contains("INFO") && text.contains("GET gitlab.com/api/v4/user 200 "), "{text}");
        assert!(text.contains("WARN") && text.contains("POST api.typesafe.ai/v1/systemone no answer "), "{text}");
        assert!(!text.contains("glpat") && !text.contains('?'), "{text}");
    }

    #[test]
    fn the_log_names_the_program_that_failed_without_what_it_printed() {
        capture::start();
        let failed = || ProgramOutput::error("fatal: Falcon").context("`git fetch` failed").context("no session started");
        Err::<(), _>(failed()).or_warn("opening");
        let text = capture::text();
        assert!(text.contains("opening failed: no session started: `git fetch` failed: ") && !text.contains("Falcon"), "{text}");
        assert_eq!(format!("{:#}", failed()), "no session started: `git fetch` failed: fatal: Falcon");
    }

    #[test]
    fn a_failed_best_effort_step_leaves_a_warning_and_a_done_one_nothing() {
        capture::start();
        Ok::<(), anyhow::Error>(()).or_warn("caching the queue");
        assert_eq!(capture::text(), "");
        Err::<(), _>(anyhow::anyhow!("disk full").context("writing queue.json")).or_warn("caching the queue");
        let text = capture::text();
        assert!(text.contains("WARN") && text.contains("caching the queue failed: writing queue.json: disk full"), "{text}");
    }
}

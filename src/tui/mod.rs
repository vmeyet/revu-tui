//! The review TUI: an event loop over a pure `App`, with the network at its edge.
mod actions;
mod app;
mod backend;
mod brief_view;
mod commits_view;
mod diff_view;
mod drag;
pub(crate) mod help;
mod images;
mod lanes;
pub(crate) mod marks;
mod palette;
mod palette_view;
mod pipeline_view;
mod prose;
mod prose_view;
mod publish_view;
mod queue_view;
mod share_view;
mod table;
mod taps_view;
mod theme;
mod thread_view;
mod track_view;
mod tracks_view;
mod tree_view;
mod ui;
mod whats_new_view;

use crate::ai;
use crate::ai::typesafe::TypeSafe;
use crate::blocking;
use crate::cache::Cache;
use crate::ctx::{Ctx, Launch, LocalHere};
use crate::forge::MrKey;
use crate::log::OrWarn as _;
use actions::{failed, spawn};
use anyhow::Result;
use app::{Action, App, Failure, Incoming, Input, Settings, Space, Switch};
use backend::Backend;
use chrono::Utc;
use crossterm::event::{Event, EventStream, KeyEventKind};
use futures_util::StreamExt;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use unicode_width::UnicodeWidthStr;
use vtui::screen::Screen;

/// A screen that stood still for a tick is looked at once a second: ages, toasts, pulses and polls need no more.
const IDLE_TICK: Duration = Duration::from_secs(1);

/// Events already waiting are handled before the next frame, up to this many: input faster than
/// revu handles it still shows a frame now and then, and lets answers and ticks in.
const UNDRAWN_EVENTS: usize = 32;

/// Runs the review TUI until the user quits, restoring the terminal on the way out; on `start` in zen when given.
/// `launch` opens the other space again when `:local` or `:forge` asks.
pub(crate) async fn run(ctx: Ctx, start: Option<MrKey>, launch: Launch) -> Result<()> {
    let answers = TerminalAnswers::ask(&ctx.config);
    let session = Session::start(&ctx, start, &answers, &launch)?;
    tokio::spawn({
        let backend = session.backend.clone();
        async move { backend.homes.prune_daily().await }
    });
    let (mut terminal, screen) = Screen::enter();
    let outcome = Box::pin(run_sessions(&mut terminal, &screen, session, &answers, &launch)).await;
    screen.leave();
    outcome
}

/// What the terminal answered once at start, kept for every session after it.
struct TerminalAnswers {
    ground: Option<u32>,
    pictures: Option<ratatui_image::picker::Picker>,
}

impl TerminalAnswers {
    fn ask(config: &crate::config::Config) -> Self {
        let ground = vtui::ground::ask();
        let pictures = if config.tui.images.unwrap_or(true) { images::ask_terminal() } else { None };
        Self { ground, pictures }
    }
}

/// One space's app, the backend it runs on, and the channel the answers of its tasks come back on.
struct Session {
    app: App,
    backend: Backend,
    tx: mpsc::UnboundedSender<Incoming>,
    rx: mpsc::UnboundedReceiver<Incoming>,
}

/// Sessions one after another, as `:local` and `:forge` ask, until the reader quits; a space that does not open
/// leaves the session on screen as it was.
async fn run_sessions(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &Screen,
    mut session: Session,
    answers: &TerminalAnswers,
    launch: &Launch,
) -> Result<()> {
    while let Some(switch) = event_loop(terminal, screen, &mut session).await? {
        let space = switch.to;
        session.app.opening(space);
        terminal.draw(|f| ui::draw(f, &mut session.app))?;
        let opened = open_space(switch, answers, launch).await;
        drop_typed_ahead()?;
        session = match opened {
            Ok(mut next) => {
                next.app.switched();
                next
            }
            Err(err) => {
                wake(&mut session.app);
                session.app.switch_failed(space, &format!("{err:#}"));
                session
            }
        };
    }
    Ok(())
}

/// The session `:local` or `:forge` asked for, opened as `revu local` and `revu` open theirs, on the MR the palette
/// picked when it did.
async fn open_space(switch: Switch, answers: &TerminalAnswers, launch: &Launch) -> Result<Session> {
    match switch.to {
        Space::Local => {
            let LocalHere { ctx, here } = launch.local().await?;
            Session::start(&ctx, Some(switch.open.unwrap_or(here)), answers, launch)
        }
        Space::Forge => Session::start(&launch.forge()?, switch.open, answers, launch),
    }
}

/// Keys typed while the screen stood still were aimed at a screen that is gone: none of them reaches the next loop.
fn drop_typed_ahead() -> std::io::Result<()> {
    while crossterm::event::poll(Duration::ZERO)? {
        crossterm::event::read()?;
    }
    Ok(())
}

impl Session {
    /// The app over `ctx`, its first actions already sent.
    fn start(ctx: &Ctx, start: Option<MrKey>, answers: &TerminalAnswers, launch: &Launch) -> Result<Self> {
        let theme = match ctx.config.tui.theme.as_deref() {
            Some(name) => theme::Theme::named(name).ok_or_else(|| {
                anyhow::anyhow!("config `tui.theme = \"{name}\"` is not a theme (try {})", theme::Theme::NAMES.join(", "))
            })?,
            None => theme::Theme::default(),
        };
        let theme = answers.ground.map_or(theme, |ground| theme.with_ground(ground));
        let others = ctx.others();
        let hosts = ctx.hosts(&others);
        let checkout = std::env::current_dir().ok().and_then(|dir| crate::open::Checkout::find(&dir, ctx.forge.host()));
        let space = if ctx.forge.kind() == crate::forge::Kind::Local { Space::Local } else { Space::Forge };
        let other_space = backend::OtherSpace::for_session(space, checkout.as_ref().map(|c| c.root.clone()), launch);
        let me = ctx.identities(&others);
        let homes = backend::Homes { forge: ctx.forge.clone(), cache: ctx.cache.clone(), others };
        let setup = backend::Setup {
            fold_globs: ctx.config.review.fold.clone(),
            watch_labels: ctx.config.queue.watch_labels.clone(),
            rules: ctx.config.queue.rules.clone(),
            ready_command: ctx.config.queue.ready.command.clone(),
            open: ctx.config.open.clone(),
            agent: agent(&ctx.config.agent, ctx.config.tui.widths().compact, checkout.as_ref()),
            notifier: notifier(),
            clipboard: clipboard(),
            checkout,
            plans: ctx.config.tracks.plans.clone(),
            jev: jev(&ctx.config.ai),
            host_origin: ctx.host_origin,
            other_space,
        };
        let triage = setup.jev.is_some();
        let backend = Backend::new(homes, setup);
        let settings = Settings {
            theme,
            host: ctx.forge.host().to_owned(),
            me,
            project: ctx.project.clone(),
            ground: answers.ground,
            triage,
            notify: ctx.config.notify.enabled,
            hosts,
            token: ctx.source,
            keymap: crate::keymap::Keymap::new(&ctx.config.keys)?,
            pictures: answers.pictures.clone(),
            queue_layout: ctx.config.tui.queue,
            zen_width: ctx.config.tui.zen_width,
            widths: ctx.config.tui.widths(),
            tap_bar: ctx.config.tui.tap_bar,
            views: ctx.config.queue.views.clone().into_iter().collect(),
            share: crate::share::targets(&ctx.config.share),
            last_share: crate::share::last_share(&Cache::shared()),
            prefetch: ctx.config.queue.prefetch,
            cutoff_days: ctx.config.queue.cutoff_days,
            ascii: ctx.config.tui.ascii,
            people: ctx.config.display.people,
            reactions: crate::reactions::read(&Cache::shared()),
            quit_confirm: ctx.config.keys.quit_confirm,
            usage: ctx.config.usage.enabled.then(crate::usage::Tally::default),
            whats_new: whats_new(&Cache::shared(), crate::changelog::Changelog::embedded()?),
            ignored_settings: crate::config::warnings(),
            agent: backend.agent.is_some(),
        };
        let mut app = App::new(settings);
        let first = match start {
            Some(key) => app.start_on(key),
            None => app.start(),
        };
        let (tx, rx) = mpsc::unbounded_channel::<Incoming>();
        for action in first {
            spawn(action, &backend, tx.clone());
        }
        Ok(Self { app, backend, tx, rx })
    }
}

/// Runs `session` until the reader quits, `None`, or asks for the other space.
async fn event_loop(terminal: &mut ratatui::DefaultTerminal, screen: &Screen, session: &mut Session) -> Result<Option<Switch>> {
    let Session { app, backend, tx, rx } = session;
    let mut keys = Keys::new();
    let mut shown = Shown::default();
    let mut ticked = Instant::now();
    let mut flushed = Instant::now();
    let mut undrawn = 0;
    while !app.session_over() {
        if flushed.elapsed() >= USAGE_FLUSH {
            flushed = Instant::now();
            if let Some(counts) = app.take_usage() {
                tokio::spawn(save_usage(counts));
            }
        }
        let waiting = if undrawn < UNDRAWN_EVENTS { keys.next_ready().await } else { None };
        let actions = if let Some(event) = waiting {
            undrawn += 1;
            handle_event(app, event?)
        } else {
            undrawn = 0;
            let changed = draw_frame(terminal, app, &mut shown)?;
            let next_tick = ticked + if changed { app.layout.motion().tick() } else { IDLE_TICK };
            tokio::select! {
                Some(event) = keys.next() => handle_event(app, event?),
                Some(incoming) = rx.recv() => {
                    wake(app);
                    // A failure backs off by the wait its request was just told.
                    app.rate = backend.homes.forge.rate();
                    app.apply_all(std::iter::once(incoming).chain(std::iter::from_fn(|| rx.try_recv().ok())))
                }
                () = tokio::time::sleep_until(next_tick.into()) => {
                    ticked = Instant::now();
                    wake(app);
                    app.rate = backend.homes.forge.rate();
                    app.tick()
                }
            }
        };
        for action in actions {
            match action {
                Action::Compose { input, draft } => {
                    for follow_up in compose_inline(terminal, screen, &mut keys, app, input, &draft) {
                        spawn(follow_up, backend, tx.clone());
                    }
                    shown.forget();
                }
                other => {
                    if let Action::Copy { text, .. } = &other {
                        vtui::clipboard::print(text);
                    }
                    spawn(other, backend, tx.clone());
                }
            }
        }
        if let Some(view) = app.take_view() {
            view_inline(terminal, screen, &mut keys, app, view);
            shown.forget();
        }
        if let (Some(handoff), Some(agent)) = (app.take_handoff(), &backend.agent) {
            let outcome = lend(terminal, screen, &mut keys, || agent.run.foreground(&handoff.call));
            wake(app);
            app.apply(Incoming::SessionLeft { said: handoff.said, outcome });
            shown.forget();
        }
    }
    app.count_time();
    if let Some(counts) = app.take_usage() {
        save_usage(counts).await;
    }
    Ok(app.take_switch())
}

/// Draws a frame and says whether the terminal showed something else before it.
fn draw_frame(terminal: &mut ratatui::DefaultTerminal, app: &mut App, shown: &mut Shown) -> Result<bool> {
    let frame = terminal.draw(|f| ui::draw(f, app))?;
    let changed = shown.changed(frame.buffer);
    if changed {
        print_links(&hyperlinks(frame.buffer, &app.drawn.links));
    }
    Ok(changed)
}

/// Hands one terminal event to the app; a key let go means nothing.
fn handle_event(app: &mut App, event: Event) -> Vec<Action> {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            wake(app);
            app.handle_key(key)
        }
        Event::Mouse(mouse) => {
            wake(app);
            app.handle_mouse(mouse)
        }
        Event::FocusGained => {
            wake(app);
            app.focus_gained()
        }
        Event::FocusLost => {
            wake(app);
            app.terminal_focus(false);
            vec![]
        }
        Event::Paste(text) => {
            wake(app);
            app.handle_paste(&text)
        }
        _ => vec![],
    }
}

/// What is new since the last start. This start is remembered at once, so the next one has nothing to say again.
fn whats_new(cache: &Cache, changelog: crate::changelog::Changelog) -> app::WhatsNew {
    let key = crate::cache::keys::news();
    let seen = cache.read::<String>(&key).and_then(|position| position.parse().ok()).unwrap_or_else(|| changelog.previous());
    let here = changelog.position();
    if seen != here {
        cache.write(&key, &here.to_string()).or_warn("remembering the changelog position");
    }
    app::WhatsNew { changelog, seen }
}

/// The last frame on the terminal: an unchanged one needs no links printed and no quick tick after it.
#[derive(Default)]
struct Shown(Option<ratatui::buffer::Buffer>);

impl Shown {
    /// Keeps `frame` and says whether the terminal showed something else before it.
    fn changed(&mut self, frame: &ratatui::buffer::Buffer) -> bool {
        let changed = self.0.as_ref() != Some(frame);
        if changed {
            self.0 = Some(frame.clone());
        }
        changed
    }

    /// Another program drew over the terminal: whatever comes next is new to it.
    fn forget(&mut self) {
        self.0 = None;
    }
}

/// `[usage]` counts go to the cache now and then, not on every key.
const USAGE_FLUSH: Duration = Duration::from_secs(60);

/// Adds `counts` to today's line of the usage file; a failure costs a minute of counts, nothing else.
async fn save_usage(counts: crate::usage::Counts) {
    let today = chrono::Local::now().date_naive();
    blocking::run(move || crate::usage::record(&Cache::shared(), today, &counts)).await.or_warn("saving the usage counts");
}

/// The reader's program owns the terminal until it exits; the app, untouched, draws again after.
fn view_inline(terminal: &mut ratatui::DefaultTerminal, screen: &Screen, keys: &mut Keys, app: &mut App, view: crate::open::View) {
    let outcome = lend(terminal, screen, keys, || crate::open::run(&view.argv));
    wake(app);
    app.apply(Incoming::Viewed { view, outcome });
}

/// Another program owns the terminal and its keys while `run` lasts.
fn lend<T>(terminal: &mut ratatui::DefaultTerminal, screen: &Screen, keys: &mut Keys, run: impl FnOnce() -> T) -> T {
    keys.pause();
    let outcome = screen.lend(terminal, run);
    keys.resume();
    outcome
}

/// The clock stood still while a program had the terminal: what comes next is timed from now.
fn wake(app: &mut App) {
    app.now = Instant::now();
    app.today = Utc::now();
}

/// The editor owns the terminal for a while; the answer goes through `apply` like any other.
fn compose_inline(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &Screen,
    keys: &mut Keys,
    app: &mut App,
    input: Input,
    draft: &str,
) -> Vec<Action> {
    let edited = lend(terminal, screen, keys, || vtui::editor::edit(draft, "mr-").map_err(anyhow::Error::from));
    wake(app);
    match edited {
        Ok(edited) => app.apply(Incoming::Composed { input, edited }),
        Err(e) => app.apply(failed(Failure::Local, &e)),
    }
    app.take_actions()
}

/// The terminal's keys. The event stream keeps a thread reading the terminal, which would steal
/// the keys typed into a program that takes it over: `pause` drops the stream, which stops that
/// thread, and `resume` starts a new one once the program is gone. A new stream cannot be made
/// before the old one is dropped: both need the same reader lock.
struct Keys(Option<EventStream>);

impl Keys {
    fn new() -> Self {
        Self(Some(EventStream::new()))
    }

    async fn next(&mut self) -> Option<std::io::Result<Event>> {
        match &mut self.0 {
            Some(stream) => stream.next().await,
            None => None,
        }
    }

    /// An event the terminal already sent, without waiting for the next one.
    async fn next_ready(&mut self) -> Option<std::io::Result<Event>> {
        ready_now(self.next()).await.flatten()
    }

    fn pause(&mut self) {
        self.0 = None;
    }

    fn resume(&mut self) {
        self.0 = Some(EventStream::new());
    }
}

/// What `future` gives on its first poll, or `None` when it would wait.
/// It polls with the task's own waker, unlike `now_or_never`: `EventStream` keeps the first waker it is
/// given until an event comes, so a no-op one would leave the loop asleep on the next key.
async fn ready_now<F: Future>(future: F) -> Option<F::Output> {
    match futures_util::poll!(std::pin::pin!(future)) {
        std::task::Poll::Ready(output) => Some(output),
        std::task::Poll::Pending => None,
    }
}

/// A link as the terminal will print it: only where the drawn cells still spell its text,
/// in the colours they were drawn with.
struct Hyperlink {
    link: ui::Link,
    fg: ratatui::style::Color,
    bg: ratatui::style::Color,
}

fn hyperlinks(buffer: &ratatui::buffer::Buffer, links: &[ui::Link]) -> Vec<Hyperlink> {
    links
        .iter()
        .filter(|link| crate::desktop::is_web(&link.url))
        .filter(|link| drawn_at(buffer, link).is_some_and(|drawn| drawn == link.text))
        .filter_map(|link| {
            let cell = buffer.cell((link.x, link.y))?;
            Some(Hyperlink { link: link.clone(), fg: cell.fg, bg: cell.bg })
        })
        .collect()
}

/// The text `buffer` holds on the cells `link` takes, each symbol once however many cells it is wide.
fn drawn_at(buffer: &ratatui::buffer::Buffer, link: &ui::Link) -> Option<String> {
    let end = link.x.checked_add(u16::try_from(link.text.width()).ok()?)?;
    let mut drawn = String::new();
    let mut x = link.x;
    while x < end {
        let symbol = buffer.cell((x, link.y))?.symbol();
        drawn.push_str(symbol);
        x = x.saturating_add(u16::try_from(symbol.width().max(1)).ok()?);
    }
    Some(drawn)
}

/// OSC 8 over the text ratatui drew; terminals without it show the same text, unchanged.
fn print_links(links: &[Hyperlink]) {
    use ratatui::backend::IntoCrossterm;
    use ratatui::crossterm::{cursor, queue, style};
    use std::io::Write;
    let mut out = std::io::stdout();
    for Hyperlink { link, fg, bg } in links {
        queue!(
            out,
            cursor::SavePosition,
            cursor::MoveTo(link.x, link.y),
            style::SetForegroundColor(fg.into_crossterm()),
            style::SetBackgroundColor(bg.into_crossterm()),
            style::Print(format!("\x1b]8;;{}\x1b\\{}\x1b]8;;\x1b\\", link.url, link.text)),
            style::ResetColor,
            cursor::RestorePosition,
        )
        .or_warn("drawing a link");
    }
    out.flush().or_warn("drawing the links");
}

/// Jev, only when the config switches it on and a key is found; the environment can still switch it off.
fn jev(ai: &crate::config::Ai) -> Option<TypeSafe> {
    if !ai.typesafe.enabled {
        return None;
    }
    if let Some(reason) = ai::typesafe::disabled_reason() {
        tracing::info!("Jev is off: {reason}");
        return None;
    }
    let keychain = crate::auth::keychain();
    let found = ai::key(ai::Provider::Typesafe, &ai::KeyEnv::from_process(), &keychain);
    let (key, _) = found.inspect_err(|e| tracing::warn!("reading the Jev key failed: {e:#}")).ok().flatten()?;
    TypeSafe::connect(&key).inspect_err(|e| tracing::warn!("Jev is off: {e}")).ok()
}

fn notifier() -> crate::notify::Notifier {
    use crate::agent::Run as _;
    crate::notify::Notifier::detect(|name| std::env::var(name).ok(), |program| crate::agent::Programs.locate(program))
}

fn clipboard() -> Option<crate::desktop::Clipboard> {
    use crate::agent::Run as _;
    crate::desktop::Clipboard::detect(|name| std::env::var(name).ok(), |program| crate::agent::Programs.locate(program))
}

/// The agent of `[agent]`, when it is switched on, with what this machine says: the home folder, Claude
/// Code's own folder, whether revu runs in tmux, and the checkout it was started in.
fn agent(config: &crate::config::Agent, compact_width: u16, checkout: Option<&crate::open::Checkout>) -> Option<crate::agent::Agent> {
    if !config.enabled {
        return None;
    }
    let home = dirs::home_dir()?;
    let machine = crate::agent::Machine {
        claude_home: std::env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| home.join(".claude"), std::path::PathBuf::from),
        home,
        tmux: crate::agent::tmux_socket(|name| std::env::var(name).ok()).is_some(),
        terminal: crate::agent::Terminal::detect(|name| std::env::var(name).ok()),
        compact_width,
        started_in: checkout.map(|checkout| (checkout.project.to_string(), checkout.root.clone())),
    };
    Some(crate::agent::Agent::new(config, machine, std::sync::Arc::new(crate::agent::Programs)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ready_now_takes_what_already_waits_and_never_waits_for_more() {
        let mut held = futures_util::stream::iter(['j', 'j']).chain(futures_util::stream::pending());
        assert_eq!(ready_now(held.next()).await, Some(Some('j')));
        assert_eq!(ready_now(held.next()).await, Some(Some('j')));
        assert_eq!(ready_now(held.next()).await, None, "nothing waits: the loop draws");
    }

    #[test]
    fn what_is_new_is_announced_on_the_first_start_after_an_update_only() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        let changelog = crate::changelog::tests::sample();
        let first = whats_new(&cache, changelog.clone());
        assert_eq!(
            first.announcement().as_deref(),
            Some("revu 0.6.0 · 4 new things · :news"),
            "nothing remembered: the last release is new"
        );
        assert_eq!(whats_new(&cache, changelog.clone()).announcement(), None, "never twice for the same version");
        let text = crate::changelog::tests::SAMPLE.replace("## Unreleased", "## 0.7.0 - 2026-10-20");
        let updated = crate::changelog::Changelog::parse(&text, "0.7.0".parse().unwrap()).unwrap();
        assert_eq!(whats_new(&cache, updated.clone()).announcement().as_deref(), Some("revu 0.7.0 · 1 new thing · :news"));
        assert_eq!(whats_new(&cache, updated).announcement(), None);
        assert_eq!(whats_new(&cache, changelog).announcement(), None, "an older binary has nothing new");
    }

    #[test]
    fn a_build_from_main_announces_only_the_entries_added_since_the_last_one() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::in_dir(dir.path());
        let changelog = crate::changelog::tests::sample();
        cache.write(&crate::cache::keys::news(), &"0.6.0").unwrap();
        assert_eq!(whats_new(&cache, changelog.clone()).announcement().as_deref(), Some("revu 0.6.0 · 1 new thing · :news"));
        assert_eq!(whats_new(&cache, changelog).announcement(), None, "the same build again");
    }

    #[test]
    fn a_frame_is_new_until_the_terminal_shows_it_and_again_once_another_program_drew() {
        let area = ratatui::layout::Rect::new(0, 0, 4, 1);
        let (idle, busy) = (ratatui::buffer::Buffer::with_lines(["⠋ ok"]), ratatui::buffer::Buffer::with_lines(["⠙ ok"]));
        let mut shown = Shown::default();
        assert!(shown.changed(&idle));
        assert!(!shown.changed(&idle));
        assert!(shown.changed(&busy));
        shown.forget();
        assert!(shown.changed(&busy));
        assert!(shown.changed(&ratatui::buffer::Buffer::empty(area)));
    }

    #[test]
    fn a_link_prints_only_where_its_text_is_still_on_screen() {
        let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 10, 2));
        buffer.set_string(1, 0, "!42 x", ratatui::style::Style::default());
        buffer.set_string(1, 1, "!4…", ratatui::style::Style::default());
        let link = |y| ui::Link { x: 1, y, text: "!42".into(), url: "https://gitlab.com/acme/widgets/-/merge_requests/42".into() };
        let printed = hyperlinks(&buffer, &[link(0), link(1)]);
        assert_eq!(printed.len(), 1, "the clipped `!4…` stays plain text");
        assert_eq!(printed[0].link.y, 0);
    }

    #[test]
    fn a_link_of_wide_characters_prints_where_ratatui_drew_them() {
        let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 10, 1));
        buffer.set_string(1, 0, "文 🚀 ok", ratatui::style::Style::default());
        let link = ui::Link { x: 1, y: 0, text: "文 🚀 ok".into(), url: "https://x/a".into() };
        assert_eq!(hyperlinks(&buffer, &[link]).len(), 1);
    }

    #[test]
    fn a_link_that_is_not_a_web_page_stays_plain_text() {
        let mut buffer = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 10, 1));
        buffer.set_string(1, 0, "deploy", ratatui::style::Style::default());
        let link = ui::Link { x: 1, y: 0, text: "deploy".into(), url: "file:///tmp/x.command".into() };
        assert!(hyperlinks(&buffer, &[link]).is_empty());
    }
}

use super::filter::Filter;
use super::{Action, Brief, ConversationList, Focus, Input, MrKey, Open, Publish, Toast};
use crate::forge::{Identities, ProjectPath, Sections};
use crate::review::LocalDraftId;
use crate::tui::theme::Theme;
use chrono::{DateTime, Utc};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};
use vtui::field::Field;

const QUEUE_EVERY: Duration = Duration::from_secs(60);
const MR_EVERY: Duration = Duration::from_secs(60);
const DISCUSSIONS_EVERY: Duration = Duration::from_secs(30);
/// How many times slower a merged or closed MR is read again: little but comments still changes it.
const FINISHED_SLOWER: u32 = 5;
/// How often a local diff looks at its head: asking `git` costs no request, and the reader works beside it.
const LOCAL_EVERY: Duration = Duration::from_secs(2);
const BACKOFF: Duration = Duration::from_secs(300);
const SLOW_DOWN: u32 = 5;

/// What the app is started with; everything else it learns from `Incoming`.
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub(crate) theme: Theme,
    pub(crate) host: String,
    pub(crate) me: Identities,
    /// Where the main host's token came from: one from the environment may be another account's, so its name is never saved.
    pub(crate) token: crate::auth::Source,
    /// The project of the checkout `revu` runs in; `None` outside one or with `--all`.
    pub(crate) project: Option<ProjectPath>,
    /// The terminal's own background, when it said: `:set theme=` tints the new theme from it.
    pub(crate) ground: Option<u32>,
    /// Jev is switched on and holds a key: the queue and the files get its marks.
    pub(crate) triage: bool,
    /// `[tracks] guesses`.
    pub(crate) track_guesses: bool,
    /// `[tracks] ai` names a model, and there is an agent to run it.
    pub(crate) track_overviews: bool,
    /// `[notify] enabled`: a desktop notification when an MR lands in To review.
    pub(crate) notify: bool,
    /// The hosts the queue draws from: which forge each MR is on, and its row's tag.
    pub(crate) hosts: crate::forge::Hosts,
    /// `[keys]`: the user's keys, each standing for revu's default ones.
    pub(crate) keymap: crate::keymap::Keymap,
    /// How the terminal draws pictures, asked once at start; `None` when it cannot or `[tui] images = false`.
    pub(crate) pictures: Option<ratatui_image::picker::Picker>,
    /// `[tui] queue`: two-line rows, or one.
    pub(crate) queue_layout: crate::config::QueueLayout,
    /// How wide the diff reads in zen; `None` grows it with the screen.
    pub(crate) zen_width: Option<u16>,
    /// `[tui] narrow_width` and `wide_width`.
    pub(crate) widths: crate::config::Widths,
    /// `[tui] tap_bar`: a row of labels to tap under the compact layout.
    pub(crate) tap_bar: bool,
    /// `[queue.views]`, in name order: saved filters `'` and the digits apply.
    /// `[share]`: where `Y` can post an MR, the bare target first.
    pub(crate) share: Vec<crate::share::Target>,
    /// The target I last shared to on each host, read once at start: `Y` offers it first.
    pub(crate) last_share: crate::share::LastShare,
    pub(crate) views: Vec<(String, String)>,
    /// `[queue] prefetch`: how many MRs that need me are loaded ahead; 0 turns it off.
    pub(crate) prefetch: usize,
    /// `[queue] cutoff_days`: how long an MR may stay quiet before `s` hides it.
    pub(crate) cutoff_days: u32,
    /// `[tui] ascii`: reactions in plain words, for terminals that draw emoji at the wrong width.
    pub(crate) ascii: bool,
    /// `[display] people`: how a person reads where revu shows who wrote, approved or reviews something.
    pub(crate) people: crate::people::People,
    /// The reactions I gave on each host, read once at start: the picker offers the most used first.
    pub(crate) reactions: crate::reactions::History,
    /// `[keys] quit_confirm`: `q` and `ctrl-c` need a second press.
    pub(crate) quit_confirm: bool,
    /// `[usage] enabled`: count the actions used and the time per screen, from this tally on.
    pub(crate) usage: Option<crate::usage::Tally>,
    /// revu's own changelog, and how far the reader had got in it.
    pub(crate) whats_new: super::WhatsNew,
    /// The keys of the config this revu ignores, toasted at start.
    pub(crate) ignored_settings: Vec<String>,
    /// `[agent] enabled`: `a` opens an agent session on an MR.
    pub(crate) agent: bool,
    /// `[review] coverage`: bars beside the lines the tests ran, and those they did not.
    pub(crate) coverage: bool,
}

/// When each background refresh is due; `None` until the first answer arrived.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Poll {
    pub(crate) queue_due: Option<Instant>,
    pub(crate) mr_due: Option<Instant>,
    pub(crate) discussions_due: Option<Instant>,
    pub(crate) sessions_due: Option<Instant>,
}

/// What the last frame drew and where, so the loop and the mouse can answer it; each frame starts it over.
#[derive(Debug, Default)]
pub(crate) struct Drawn {
    /// Where the `!42`s were drawn, so the loop can make them clickable.
    pub(crate) links: Vec<crate::tui::ui::Link>,
    /// The rows of text a drag can select.
    pub(crate) text_rows: Vec<crate::tui::drag::TextRow>,
    /// The list rows a click can pick.
    pub(crate) list_rows: Vec<super::ListRow>,
    /// The labels of the tap bar.
    pub(crate) taps: Vec<super::TapSpot>,
    /// The rows the header takes above the diff, which a page of the diff does not have.
    pub(crate) diff_header: u16,
}

#[derive(Debug)]
pub(crate) struct App {
    pub(crate) theme: Theme,
    pub(crate) host: String,
    pub(crate) me: Identities,
    /// Where the main host's token came from: one from the environment may be another account's, so its name is never saved.
    pub(crate) token: crate::auth::Source,
    pub(crate) focus: Focus,
    /// The checkout's project; the queue shows only it unless `everywhere`.
    pub(crate) project: Option<ProjectPath>,
    pub(crate) everywhere: bool,
    pub(crate) sections: Option<Sections>,
    /// When each MR was last opened here, so the queue can mark what moved since.
    pub(crate) opened: HashMap<MrKey, DateTime<Utc>>,
    pub(crate) queue_selected: usize,
    pub(crate) queue_scroll: usize,
    /// Boxed, as the tests hold several `App`s on the stack.
    pub(crate) tracks: Box<super::Tracks>,
    pub(super) trail: super::trail::Trail,
    pub(crate) filter: Filter,
    /// The saved view the filter came from, named in the queue title until the filter changes.
    pub(crate) view: Option<String>,
    /// Where `Y` can post an MR.
    pub(crate) share_targets: Vec<crate::share::Target>,
    /// The target I last shared to on each host, kept as I share.
    pub(crate) last_share: crate::share::LastShare,
    /// The post being prepared; nothing is sent before its preview gets a `y`.
    pub(crate) sharing: Option<super::Sharing>,
    pub(crate) views: Vec<(String, String)>,
    /// The filter row is taking keys.
    pub(crate) filtering: bool,
    /// How the screen is laid out: zen, the size the last frame fit, the line wrap.
    pub(crate) layout: super::Layout,
    /// The MR zen just switched to, shown on top for a moment: when, and what it says.
    pub(crate) zen_switch: Option<(Instant, String)>,
    /// Notifications that arrived in zen, sent when it ends.
    pub(crate) quiet_notices: Vec<Action>,
    /// What the forge's rate limit says, copied in by the loop each tick.
    pub(crate) rate: crate::forge::RateLimit,
    /// What changed in the open MR since the reader last pressed a key: `● 2 new notes`.
    pub(crate) news: Option<String>,
    /// A commit waiting for `y`; every key answers it first.
    pub(crate) confirm: Option<super::Confirm>,
    /// The reaction picker `+` opened on a note; every key answers it first.
    pub(crate) react: Option<super::Pick>,
    /// The reactions I gave on each host, counted as I give them.
    pub(crate) reactions: crate::reactions::History,
    /// What `/` looks for in the diff, while it is typed and after, until `esc`.
    pub(crate) search: Option<super::Search>,
    pub(crate) ascii: bool,
    /// The coverage of the open MR shows, and is asked for: `[review] coverage` at start, then `zu`.
    pub(crate) shows_coverage: bool,
    /// `[display] people`: how a person reads where revu shows who wrote, approved or reviews something.
    pub(crate) people: crate::people::People,
    pub(crate) notify: bool,
    pub(crate) hosts: crate::forge::Hosts,
    /// What To review held at the last fresh answer, so only newcomers are announced.
    pub(crate) seen: Option<super::notify::Seen>,
    /// Which sections and stacks are folded, for this scope.
    pub(crate) queue_view: super::QueueView,
    /// `s`: hide the MRs with no recent activity.
    pub(crate) cutoff: super::cutoff::Cutoff,
    /// The MRs pinned in this scope: PINNED shows them above every section.
    pub(crate) pins: BTreeSet<MrKey>,
    /// The note of a mention `enter` opened an MR on: the cursor goes to its thread once the MR is painted.
    pub(crate) mention_note: Option<super::mention::MentionAim>,
    pub(crate) queue_loading: bool,
    /// The last load failed: with nothing to show, the pane says so until one succeeds or `r` asks again.
    pub(crate) queue_failed: bool,
    /// How many MRs to load ahead after each fresh queue.
    pub(crate) prefetch_limit: usize,
    /// A plan held back while an MR was being opened: it goes out once that MR arrived.
    pub(crate) prefetch_due: bool,
    /// The next MR that needs me, offered in the status line after a publish.
    pub(crate) offer: Option<MrKey>,
    /// Per started MR: the queue shows how far each review went.
    pub(crate) progress: HashMap<MrKey, crate::review::Progress>,
    /// The cursor's place as last saved, so a resting cursor is written once.
    pub(crate) spot_saved: Option<(MrKey, super::Spot)>,
    /// Where the cursor rests and since when: it is saved once it rested a moment.
    pub(crate) spot_pending: Option<(super::Spot, Instant)>,
    pub(crate) open: Option<Open>,
    /// The MR being fetched for the first time; the review pane shows a spinner until it lands.
    pub(crate) opening: Option<MrKey>,
    /// First half of `z`, `[` or `]`.
    /// The first key of a two-key binding of the user's, waiting for its second.
    pub(crate) held: Option<crossterm::event::KeyEvent>,
    /// The key pressed over and over right now, as a held key repeats.
    pub(crate) repeat: Option<super::repeat::Repeat>,
    /// A quit key pressed once, and when: the same key again inside the window quits.
    pub(crate) quitting: Option<(super::quit::QuitKey, Instant)>,
    pub(crate) quit_confirm: bool,
    pub(crate) usage: super::usage::Usage,
    /// What the key in flight did, named by its handler where the same key does something else elsewhere.
    pub(crate) key_did: Option<crate::act::Act>,
    pub(crate) keymap: crate::keymap::Keymap,
    pub(crate) pending: Option<char>,
    /// The input row is open for this; `buffer` holds what is typed.
    pub(crate) input: Option<Input>,
    pub(crate) buffer: Field,
    /// Text typed for a target and left with `esc`, by target: it comes back when the box opens there again.
    pub(crate) unsent: HashMap<String, String>,
    /// Per MR, the draft writes the forge has not answered yet and whether it refused one.
    pub(crate) draft_writes: HashMap<MrKey, super::writes::DraftWrites>,
    /// Where the compose box was opened from: the keys go back there once it closes.
    pub(crate) compose_from: Focus,
    /// The diff row the cursor left for the compose box under another row; it goes back there once the box closes.
    pub(crate) compose_left: Option<super::follow::Bookmark>,
    pub(crate) publish: Option<Publish>,
    /// The MR description modal.
    pub(crate) brief: Option<Brief>,
    /// The modal's description as the last frame laid it out.
    pub(crate) description_layout: Option<crate::tui::brief_view::DescriptionLayout>,
    /// revu's own changelog, and how far the reader had got in it before this start.
    pub(crate) whats_new: super::WhatsNew,
    /// The first row of the `:news` page while it is open.
    pub(crate) news_page: Option<usize>,
    pub(crate) drawn: Drawn,
    /// Where the panes were drawn this frame, so the wheel scrolls the one under the pointer.
    pub(crate) areas: super::Areas,
    /// Where the left button went down, so a release elsewhere is a drag and not a click.
    pub(crate) pressed: Option<ratatui::layout::Position>,
    /// The text a drag covers; it stays lit after the copy until the next key or click.
    pub(crate) drag: Option<crate::tui::drag::Drag>,
    /// Pictures of the comments the right pane shows, each fetched once.
    pub(crate) thumbs: crate::tui::images::Thumbs,
    /// What frames read from the open review, kept until it changes.
    pub(crate) kept: super::Kept,
    /// The right pane as the last frame laid it out.
    pub(crate) pane_layout: Option<Box<crate::tui::thread_view::PaneLayout>>,
    /// The conversations the diff draws under their lines, as the last frame laid them out.
    pub(crate) thread_rows: crate::tui::thread_view::InlineLayout,
    /// A file ready for the reader's program; the loop takes it and hands over the terminal.
    pub(crate) viewing: Option<crate::open::View>,
    /// `[agent] enabled`: `a` opens an agent session on an MR.
    pub(crate) agent: bool,
    /// Every agent session, as last listed.
    pub(super) sessions: Vec<std::sync::Arc<crate::agent::Watched>>,
    /// When the reader last read what the agents did in each MR.
    pub(super) agents_read: HashMap<MrKey, DateTime<Utc>>,
    /// What the session of each queue row is doing, as its agent last said; a row with no session is not in it.
    pub(crate) session_states: HashMap<MrKey, crate::agent::SessionState>,
    /// The MRs the agent is reviewing now, `K`: one review per MR at a time.
    pub(crate) quick_reviews: HashSet<MrKey>,
    /// The `M` waiting for the forge's fresh verdict, until it asks, refuses, or the reader moves on.
    pub(crate) merge_check: Option<super::merge_check::MergeCheck>,
    /// The number of the last read `M` asked for: the answer of an older one is dropped.
    pub(crate) last_merge_read: u64,
    /// Per MR, my writes that bear on merging it.
    pub(crate) merge_writes: HashMap<MrKey, super::merge_check::MergeWrites>,
    /// The sessions `a` found for an MR, which the search box lists.
    pub(crate) session_pick: Option<Box<super::SessionPick>>,
    /// Why the MRs a session was last asked for were finished then: the answer may land once nothing else says it.
    pub(super) finished_when_asked: HashMap<MrKey, String>,
    /// An agent session ready for the terminal; the loop takes it and hands the terminal over.
    pub(crate) handoff: Option<crate::agent::Handoff>,
    /// What the editor's text turned into; the loop drains it after `apply`.
    pub(crate) composed: Vec<Action>,
    /// The key list, open.
    pub(crate) help: Option<vtui::help::Help>,
    pub(crate) palette: Option<crate::tui::palette::Palette>,
    /// The row the reader moved the palette's highlight to, which it follows when an answer moves the rows.
    pub(super) palette_pick: Option<crate::tui::palette::PaletteRow>,
    pub(crate) palette_history: Vec<String>,
    /// What the palette asks the forge for the text typed now.
    pub(super) finished_search: Option<super::finished_search::FinishedSearch>,
    /// The MR `e` offered a new title for, while the palette is open: `enter` sends it there, wherever the cursor went.
    pub(crate) title_target: Option<super::title::TitleTarget>,
    /// The track `e` or `E` picked, as it stood then.
    pub(super) edited_track: Option<Box<crate::track::Track>>,
    pub(crate) ground: Option<u32>,
    /// Jev ranks the queue and the files: on with `[ai.typesafe]` and a key, off after `:ai off` or a failure until `:ai on`.
    pub(crate) triage: bool,
    /// Tracks show the MRs that probably do a step.
    pub(super) track_guesses: bool,
    /// The config lets an AI write a line on a track; `:ai off` leaves it as it is.
    pub(super) track_overviews: bool,
    /// Whether the config switched Jev on at start, so `:ai on` can bring it back after `:ai off`.
    pub(crate) triage_configured: bool,
    /// The local id of the last draft written.
    pub(crate) next_draft: LocalDraftId,
    /// The number of the last state save sent: one that finishes after a newer one is dropped.
    pub(crate) next_save: u64,
    /// What Jev said about each queue MR.
    pub(crate) verdicts: HashMap<MrKey, crate::ai::triage::Verdict>,
    /// MRs Jev is being asked about right now, so a new queue does not ask twice, each with the `times_ai_on` it was asked at.
    pub(crate) triage_asked: HashMap<MrKey, u32>,
    /// How many times the reader typed `:ai on`: a failure from before the last one says nothing of Jev now.
    pub(crate) times_ai_on: u32,
    /// What Jev read in each opened MR, with the head commit it read.
    pub(crate) readings: HashMap<MrKey, (crate::forge::Sha, crate::ai::triage::Reading)>,
    pub(crate) toast: Option<Toast>,
    /// Since when refreshes fail while a cached view is shown.
    pub(crate) offline: Option<Instant>,
    pub(crate) poll: Poll,
    /// False once the terminal said it lost focus: a local diff stops looking until it comes back.
    pub(crate) terminal_focused: bool,
    pub(crate) should_quit: bool,
    /// `:local` or `:forge`, or a pick in the palette, asked for; the loop takes it and opens that space.
    pub(super) switch: Option<super::Switch>,
    /// What the palette lists of the other space, as last found when it opened on MRs.
    pub(super) other_rows: Option<super::OtherRows>,
    /// A search for the other space is on its way: the palette opened again meanwhile waits for its answer.
    pub(super) finding_other: bool,
    pub(crate) started: Instant,
    /// Set by the event loop each time it wakes, so nothing below reads the clock.
    pub(crate) now: Instant,
    /// Wall clock, for ages next to notes and MRs; set with `now`.
    pub(crate) today: DateTime<Utc>,
}

/// A config this revu partly ignores says so before what is new in revu, which shows again on `:news`.
fn first_toast(settings: &Settings, now: Instant) -> Option<Toast> {
    if !settings.ignored_settings.is_empty() {
        return Some(Toast::warning(settings.ignored_settings.join(" · "), now));
    }
    settings.whats_new.announcement().map(|text| Toast::info(text, now))
}

impl App {
    pub(crate) fn new(settings: Settings) -> Self {
        let now = Instant::now();
        let toast = first_toast(&settings, now);
        let layout = super::Layout::new(&settings);
        Self {
            theme: settings.theme,
            host: settings.host,
            me: settings.me,
            focus: Focus::default(),
            everywhere: settings.project.is_none(),
            project: settings.project,
            sections: None,
            opened: HashMap::new(),
            queue_selected: 0,
            queue_scroll: 0,
            tracks: Box::default(),
            trail: super::trail::Trail::default(),
            filter: Filter::default(),
            view: None,
            share_targets: settings.share,
            last_share: settings.last_share,
            sharing: None,
            views: settings.views,
            filtering: false,
            layout,
            zen_switch: None,
            quiet_notices: vec![],
            rate: crate::forge::RateLimit::default(),
            news: None,
            confirm: None,
            react: None,
            reactions: settings.reactions,
            search: None,
            ascii: settings.ascii,
            shows_coverage: settings.coverage,
            people: settings.people,
            notify: settings.notify,
            hosts: settings.hosts,
            token: settings.token,
            seen: None,
            queue_view: super::QueueView::default(),
            cutoff: super::cutoff::Cutoff::new(settings.cutoff_days),
            pins: BTreeSet::new(),
            mention_note: None,
            prefetch_limit: settings.prefetch,
            prefetch_due: false,
            offer: None,
            progress: HashMap::new(),
            spot_saved: None,
            spot_pending: None,
            queue_loading: true,
            queue_failed: false,
            open: None,
            opening: None,
            held: None,
            repeat: None,
            quitting: None,
            quit_confirm: settings.quit_confirm,
            usage: super::usage::Usage { tally: settings.usage, clock: vtui::usage::Clock::starting(now) },
            key_did: None,
            keymap: settings.keymap,
            pending: None,
            input: None,
            buffer: Field::default(),
            unsent: HashMap::new(),
            draft_writes: HashMap::new(),
            compose_from: Focus::default(),
            compose_left: None,
            publish: None,
            brief: None,
            description_layout: None,
            toast,
            whats_new: settings.whats_new,
            news_page: None,
            drawn: Drawn::default(),
            areas: super::Areas::default(),
            pressed: None,
            drag: None,
            kept: super::Kept::default(),
            pane_layout: None,
            thread_rows: crate::tui::thread_view::InlineLayout::default(),
            thumbs: settings.pictures.map_or_else(crate::tui::images::Thumbs::disabled, crate::tui::images::Thumbs::with_picker),
            viewing: None,
            agent: settings.agent,
            sessions: vec![],
            agents_read: HashMap::new(),
            session_states: HashMap::new(),
            finished_when_asked: HashMap::new(),
            quick_reviews: HashSet::new(),
            merge_check: None,
            last_merge_read: 0,
            merge_writes: HashMap::new(),
            session_pick: None,
            handoff: None,
            composed: vec![],
            help: None,
            palette: None,
            palette_pick: None,
            palette_history: vec![],
            title_target: None,
            edited_track: None,
            ground: settings.ground,
            triage_configured: settings.triage,
            triage: settings.triage,
            track_guesses: settings.track_guesses,
            track_overviews: settings.track_overviews,
            next_draft: LocalDraftId::default(),
            next_save: 0,
            verdicts: HashMap::new(),
            triage_asked: HashMap::new(),
            times_ai_on: 0,
            readings: HashMap::new(),
            offline: None,
            poll: Poll::default(),
            terminal_focused: true,
            should_quit: false,
            switch: None,
            other_rows: None,
            finished_search: None,
            finding_other: false,
            started: now,
            now,
            today: Utc::now(),
        }
    }

    pub(crate) fn start(&self) -> Vec<Action> {
        vec![Action::LoadQueue { scope: self.scope(), from_cache: true }]
    }

    /// `revu 42`: the MR opens in zen at once, and the queue loads behind it.
    pub(crate) fn start_on(&mut self, key: MrKey) -> Vec<Action> {
        let opening = self.open_key(key);
        self.layout.zen = true;
        [self.start(), opening].concat()
    }

    /// The project the queue is limited to, `None` for every project.
    pub(crate) fn scope(&self) -> Option<ProjectPath> {
        self.project.clone().filter(|_| !self.everywhere)
    }

    /// Called on every tick: what the clock says is due, at most once per due date. The polls and the saved place
    /// are the MR's, even while one commit's diff shows over it.
    pub(crate) fn tick(&mut self) -> Vec<Action> {
        self.on_the_mr(Self::tick_on_the_mr)
    }

    fn tick_on_the_mr(&mut self) -> Vec<Action> {
        self.count_time();
        let mut actions = vec![];
        if self.poll.queue_due.is_some_and(|due| self.now >= due) && !self.queue_loading {
            self.queue_loading = true;
            self.poll.queue_due = None;
            actions.push(Action::LoadQueue { scope: self.scope(), from_cache: false });
        }
        actions.extend(self.sessions_tick());
        actions.extend(self.merge_check_tick());
        actions.extend(self.finished_search_tick());
        let Some((key, head)) = self.open.as_ref().map(|o| (o.key.clone(), o.review.mr.refs.head.clone())) else { return actions };
        let away = self.is_local() && !self.terminal_focused;
        if !away && self.poll.mr_due.is_some_and(|due| self.now >= due) {
            self.poll.mr_due = None;
            actions.push(Action::PollMr { key: key.clone(), head });
        }
        if self.poll.discussions_due.is_some_and(|due| self.now >= due) {
            self.poll.discussions_due = None;
            actions.push(Action::RefreshDiscussions(key));
        }
        actions.extend(self.pipeline_tick());
        actions.extend(self.spot_tick());
        actions.extend(self.picture_requests());
        actions
    }

    /// The pictures of the conversations the right pane shows that were never asked for.
    fn picture_requests(&mut self) -> Vec<Action> {
        let Some(bounds) = self.thumbs.bounds() else { return vec![] };
        let Some(open) = &self.open else { return vec![] };
        let Some(ConversationList { conversations, .. }) = self.kept.pane_view(open) else { return vec![] };
        let review = &open.review;
        let bodies = conversations.iter().flat_map(|c| {
            let notes =
                c.thread.as_ref().and_then(|id| review.thread(id)).into_iter().flat_map(|t| t.notes.iter().map(|n| n.body.as_str()));
            notes.chain(c.drafts.iter().map(|&d| review.drafts[d].body.as_str()))
        });
        let urls: Vec<String> = bodies.flat_map(crate::review::image::images_in).map(|image| image.url).collect();
        let key = open.key.clone();
        self.thumbs.request_new(urls).into_iter().map(|url| Action::LoadImage { key: key.clone(), url, bounds }).collect()
    }

    pub(super) fn schedule_queue(&mut self) {
        self.poll.queue_due = Some(self.now + self.paced(QUEUE_EVERY));
    }

    pub(super) fn schedule_review(&mut self) {
        if self.is_local() {
            self.poll.mr_due = Some(self.now + LOCAL_EVERY);
            return;
        }
        self.poll.mr_due = Some(self.now + self.paced_for_the_mr(MR_EVERY));
        self.schedule_discussions();
    }

    pub(super) fn schedule_discussions(&mut self) {
        self.poll.discussions_due = Some(self.now + self.paced_for_the_mr(DISCUSSIONS_EVERY));
    }

    /// `paced`, slower still on an MR that is merged or closed.
    fn paced_for_the_mr(&self, every: Duration) -> Duration {
        let every = if self.is_finished() { every * FINISHED_SLOWER } else { every };
        self.paced(every)
    }

    /// Polls five times slower while the forge says few requests are left, so the window lasts.
    fn paced(&self, every: Duration) -> Duration {
        if self.rate.is_low() { every * SLOW_DOWN } else { every }
    }

    /// Five minutes, or as long as the forge asked to wait when that is longer.
    pub(super) fn back_off(&mut self) {
        if self.is_local() {
            self.poll.mr_due = Some(self.now + LOCAL_EVERY);
            self.poll.queue_due.get_or_insert(self.now + QUEUE_EVERY);
            return;
        }
        let wait = self.rate.wait.unwrap_or_default().max(BACKOFF);
        let later = Some(self.now + wait);
        self.poll = Poll { queue_due: later, mr_due: later, discussions_due: later, ..self.poll };
    }

    pub(crate) fn loading(&self) -> bool {
        self.queue_loading || self.opening.is_some()
    }
}

#[cfg(test)]
mod tests {
    use crate::tui::app::test_support::*;

    #[test]
    fn starts_by_loading_the_queue() {
        assert_eq!(app().start(), vec![Action::LoadQueue { scope: None, from_cache: true }]);
    }

    #[test]
    fn polling_fires_once_per_due_date_and_backs_off_on_failure() {
        let mut app = with_review();
        assert_eq!(app.tick(), vec![]);
        app.now += Duration::from_secs(31);
        assert_eq!(app.tick(), vec![Action::RefreshDiscussions(mr_key())]);
        assert_eq!(app.tick(), vec![]);
        app.now += Duration::from_secs(30);
        let actions = app.tick();
        assert!(
            actions.contains(&Action::LoadQueue { scope: None, from_cache: false })
                && actions.contains(&Action::PollMr { key: mr_key(), head: "bbbb".into() }),
            "{actions:?}"
        );
        app.apply(Incoming::Failed { what: Failure::Poll { key: mr_key() }, message: "offline".into() });
        assert!(app.offline.is_some());
        app.now += Duration::from_secs(120);
        assert_eq!(app.tick(), vec![], "backed off for five minutes");
        app.now += Duration::from_secs(200);
        assert_ne!(app.tick(), [] as [Action; 0]);
    }

    #[test]
    fn a_forge_asking_a_long_wait_is_polled_again_once_it_ends() {
        let mut app = with_review();
        app.rate = crate::forge::RateLimit { remaining: Some(4000), wait: Some(Duration::from_mins(20)) };
        app.apply(Incoming::Failed { what: Failure::Queue, message: "rate limited until 14:05".into() });
        assert_eq!(app.live_toast().unwrap().text, "queue not refreshed: rate limited until 14:05 · r to retry");
        assert_eq!(app.poll.queue_due, Some(app.now + Duration::from_mins(20)), "not five minutes, when it would fail again");
        app.now += Duration::from_mins(20);
        assert!(app.tick().contains(&Action::LoadQueue { scope: None, from_cache: false }));
    }

    #[test]
    fn few_requests_left_slow_polling_and_a_wait_shows_in_the_status_line() {
        let mut app = with_queue();
        app.rate = crate::forge::RateLimit { remaining: Some(12), wait: None };
        app.schedule_queue();
        assert_eq!(app.poll.queue_due, Some(app.now + Duration::from_secs(300)), "five times slower");
        assert!(render(&mut app, 120, 20).contains("12 requests left"));
        app.rate = crate::forge::RateLimit { remaining: Some(0), wait: Some(Duration::from_secs(42)) };
        let screen = render(&mut app, 120, 20);
        assert!(screen.contains("⏳") && screen.contains("42s"), "{screen}");
    }

    #[test]
    fn the_pane_asks_for_each_of_its_pictures_once() {
        let mut app = with_note("Look:\n![chart](/uploads/0123456789abcdef0123456789abcdef/chart.png)");
        assert!(app.tick().iter().all(|a| !matches!(a, Action::LoadImage { .. })), "a terminal without pictures asks for none");
        app.thumbs = crate::tui::images::tests::test_thumbs();
        let url = "/uploads/0123456789abcdef0123456789abcdef/chart.png".to_owned();
        let asked: Vec<Action> = app.tick().into_iter().filter(|a| matches!(a, Action::LoadImage { .. })).collect();
        let bounds = app.thumbs.bounds().unwrap();
        assert_eq!(asked, vec![Action::LoadImage { key: mr_key(), url: url.clone(), bounds }]);
        assert!(app.tick().iter().all(|a| !matches!(a, Action::LoadImage { .. })), "asked once");
        app.apply(Incoming::Image { url: url.clone(), image: Some(image::DynamicImage::new_rgb8(200, 100)) });
        assert!(matches!(app.thumbs.get(&url), Some(crate::tui::images::Thumb::Ready(..))));
    }
}

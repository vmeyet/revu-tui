//! A note that is written but not published: one the forge holds as a draft, or one the reviewer just typed.
use super::thread::{Anchor, Side, anchor_of};
use super::{Level, Levelled};
use crate::forge::{self, HeldDraftId, Position, ThreadId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Draft {
    /// Set once the forge holds it as a draft.
    pub(crate) id: Option<HeldDraftId>,
    /// Set on a draft written in this session, so the forge's late answer finds it wherever the list moved.
    pub(crate) local_id: Option<LocalDraftId>,
    pub(crate) destination: Destination,
    pub(crate) body: String,
    /// Publishing this draft also resolves the thread it replies to.
    pub(crate) resolve: bool,
}

/// Where a draft goes once published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    Mr,
    /// A new thread on the line, or range, the position names.
    Line(Position),
    /// The end of a thread; a reply has no row of its own.
    Reply {
        thread: ThreadId,
        /// The thread's line, when the forge gives it with the reply: sent back whole on an update, since
        /// GitLab drops the position of a draft updated without it.
        held_position: Option<Position>,
    },
}

impl Destination {
    fn from_held(draft: &forge::Draft) -> Self {
        match (&draft.reply_to, &draft.position) {
            (Some(thread), held_position) => Self::Reply { thread: thread.clone(), held_position: held_position.clone() },
            (None, Some(position)) => Self::Line(position.clone()),
            (None, None) => Self::Mr,
        }
    }
}

/// A draft named whatever its place in the list: by the id this session gave it, else by the forge's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DraftId {
    Local(LocalDraftId),
    Held(HeldDraftId),
}

/// The id this session gives a draft it writes, before the forge holds it: never sent to the forge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalDraftId(pub(crate) u64);

impl LocalDraftId {
    pub(crate) fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl Draft {
    pub(crate) fn new(destination: Destination, body: impl Into<String>) -> Self {
        Self { id: None, local_id: None, destination, body: body.into(), resolve: false }
    }

    /// A fresh note on the line `position` names.
    pub(crate) fn on(position: Position, body: impl Into<String>) -> Self {
        Self::new(Destination::Line(position), body)
    }

    pub(crate) fn reply(thread: ThreadId, body: impl Into<String>) -> Self {
        Self::new(Destination::Reply { thread, held_position: None }, body)
    }

    /// A fresh note on `anchor`, against made-up refs, for tests that only look at where it sits.
    #[cfg(test)]
    pub(crate) fn at(anchor: Anchor, body: impl Into<String>) -> Self {
        let number = Some(anchor.line);
        let line = match anchor.side {
            Side::New => forge::LineRef { old: None, new: number },
            Side::Old => forge::LineRef { old: number, new: None },
        };
        let sha = forge::Sha::parse("c0ffee").unwrap();
        let refs = forge::Refs { base: sha.clone(), start: sha.clone(), head: sha };
        Self::on(Position { refs, old_path: anchor.path.clone(), new_path: anchor.path, line, start: None }, body)
    }

    /// One the forge already holds.
    pub(crate) fn from_held(draft: &forge::Draft) -> Self {
        Self { id: Some(draft.id), resolve: draft.resolve, ..Self::new(Destination::from_held(draft), draft.body.clone()) }
    }

    /// What the forge needs to hold this draft, or to replace it whole.
    pub(crate) fn payload(&self) -> forge::NewDraft {
        forge::NewDraft {
            body: self.body.clone(),
            position: match &self.destination {
                Destination::Line(position) | Destination::Reply { held_position: Some(position), .. } => Some(position.clone()),
                Destination::Mr | Destination::Reply { held_position: None, .. } => None,
            },
            reply_to: self.reply_to().cloned(),
            resolve: self.resolve,
        }
    }

    /// The level its text starts with.
    pub(crate) fn level(&self) -> Option<Level> {
        Levelled::parse(&self.body).level
    }

    /// The line it starts a thread on; None on the MR itself or in a reply.
    pub(crate) fn position(&self) -> Option<&Position> {
        match &self.destination {
            Destination::Line(position) => Some(position),
            Destination::Mr | Destination::Reply { .. } => None,
        }
    }

    /// The line it hangs on in the diff; None on the MR itself or in a reply.
    pub(crate) fn anchor(&self) -> Option<Anchor> {
        self.position().and_then(anchor_of)
    }

    pub(crate) fn reply_to(&self) -> Option<&ThreadId> {
        match &self.destination {
            Destination::Reply { thread, .. } => Some(thread),
            Destination::Mr | Destination::Line(_) => None,
        }
    }

    /// The same text as a note on the MR itself, not yet held by the forge.
    pub(crate) fn on_the_mr(self) -> Self {
        Self { id: None, destination: Destination::Mr, ..self }
    }

    pub(crate) fn with_body(self, body: impl Into<String>) -> Self {
        Self { body: body.into(), ..self }
    }

    /// Held by the forge under `id`, with the text the forge holds.
    pub(crate) fn held_as(self, id: HeldDraftId, body: impl Into<String>) -> Self {
        Self { id: Some(id), body: body.into(), ..self }
    }

    /// The same note as the forge would list it: body, thread and line all equal.
    pub(crate) fn same_as(&self, other: &Draft) -> bool {
        self.body == other.body && self.reply_to() == other.reply_to() && self.anchor() == other.anchor()
    }

    #[cfg(test)]
    pub(crate) fn with_id(self, id: HeldDraftId) -> Self {
        Self { id: Some(id), ..self }
    }

    pub(crate) fn with_local_id(self, local_id: LocalDraftId) -> Self {
        Self { local_id: Some(local_id), ..self }
    }

    pub(crate) fn draft_id(&self) -> Option<DraftId> {
        self.local_id.map(DraftId::Local).or(self.id.map(DraftId::Held))
    }

    pub(crate) fn is(&self, id: DraftId) -> bool {
        match id {
            DraftId::Local(local) => self.local_id == Some(local),
            DraftId::Held(held) => self.id == Some(held),
        }
    }

    /// Whether this draft sits in the diff at `(path, side, line)`.
    pub(super) fn is_at(&self, path: &str, side: Side, line: u32) -> bool {
        self.anchor().is_some_and(|a| a.path == path && a.side == side && a.line == line)
    }
}

/// The forge's fresh drafts plus the ones this session wrote that it does not hold yet: a refresh never loses a draft.
/// A written draft the forge now lists takes its id instead of showing twice; every draft keeps its local id.
pub(crate) fn carry(held: &[Draft], old: &[Draft]) -> Vec<Draft> {
    let unsaved: Vec<&Draft> = old.iter().filter(|d| d.id.is_none()).collect();
    let listed = |draft: &Draft| held.iter().find(|h| h.same_as(draft)).and_then(|h| h.id);
    let local_of = |held: &Draft| old.iter().find(|d| d.id.is_some() && d.id == held.id).and_then(|d| d.local_id);
    let kept = held.iter().filter(|h| !unsaved.iter().any(|d| d.same_as(h))).map(|h| Draft { local_id: local_of(h), ..h.clone() });
    kept.chain(unsaved.iter().map(|d| Draft { id: listed(d), ..(*d).clone() })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::gitlab::fixture::discussion;

    fn position() -> Position {
        let diff = discussion(include_str!("../forge/gitlab/fixtures/diff_note.json"));
        diff.notes[0].position.clone().unwrap()
    }

    fn held(id: u64, body: &str, position: Option<Position>, reply_to: Option<&str>, resolve: bool) -> Draft {
        Draft::from_held(&forge::Draft {
            id: HeldDraftId(id),
            body: body.into(),
            position,
            reply_to: reply_to.map(ThreadId::from),
            resolve,
        })
    }

    #[test]
    fn a_held_draft_keeps_its_id_and_anchor() {
        let draft = held(9, "nit", Some(position()), None, false);
        assert_eq!(draft.id, Some(HeldDraftId(9)));
        assert_eq!(draft.anchor(), Some(Anchor { path: "src/pay/charge.rs".into(), side: Side::New, line: 57 }));
        assert!(draft.is_at("src/pay/charge.rs", Side::New, 57));
        assert!(!draft.is_at("src/pay/charge.rs", Side::Old, 57));
    }

    #[test]
    fn a_reply_never_sits_on_a_line_even_when_the_forge_gives_it_a_position() {
        let draft = held(9, "agreed", Some(position()), Some("6a9c"), true);
        assert_eq!((draft.reply_to(), draft.anchor()), (Some(&"6a9c".into()), None));
        assert_eq!(draft.payload().position, Some(position()), "an update sends the forge's position back, so GitLab keeps it");
        assert!(draft.resolve);
        assert!(!draft.is_at("src/pay/charge.rs", Side::New, 57));
    }

    #[test]
    fn a_held_draft_on_no_line_and_no_thread_goes_on_the_mr() {
        assert_eq!(held(9, "looks good", None, None, false).destination, Destination::Mr);
    }

    #[test]
    fn a_local_draft_has_no_id_until_the_forge_answers() {
        let draft = Draft::new(Destination::Mr, "overall: looks good");
        assert_eq!((draft.id, draft.local_id), (None, None));
        let on = Draft::on(position(), "nit");
        assert!(on.is_at("src/pay/charge.rs", Side::New, 57));
        assert!(on.same_as(&held(4, "nit", Some(position()), None, false)));
        assert!(!on.same_as(&on.clone().with_body("other")));
        assert_eq!(draft.with_id(HeldDraftId(3)).id, Some(HeldDraftId(3)));
        assert_eq!(Draft::reply("t1".into(), "yes").reply_to(), Some(&"t1".into()));
    }

    #[test]
    fn the_payload_carries_the_whole_draft() {
        let payload = Draft::on(position(), "nit").payload();
        assert_eq!((payload.body.as_str(), payload.position, payload.reply_to, payload.resolve), ("nit", Some(position()), None, false));
    }

    #[test]
    fn a_refresh_keeps_the_drafts_the_forge_does_not_hold_and_adopts_the_ones_it_now_lists() {
        let web = held(3, "from the web", None, None, false);
        let landed = Draft::on(position(), "nit").with_local_id(LocalDraftId(1));
        let offline = Draft::reply("t1".into(), "agreed").with_local_id(LocalDraftId(2));
        let saved = held(5, "typo", None, None, false);
        let fresh = [web.clone(), saved.clone(), held(7, "nit", Some(position()), None, false)];
        let carried = carry(&fresh, &[web.clone(), saved.clone().with_local_id(LocalDraftId(4)), landed.clone(), offline.clone()]);
        assert_eq!(
            carried,
            vec![web, saved.with_local_id(LocalDraftId(4)), landed.with_id(HeldDraftId(7)), offline],
            "one copy of the landed draft, and every draft still findable by its local id"
        );
    }
}

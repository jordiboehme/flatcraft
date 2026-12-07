//! Cut, Copy and Paste of objects in the window: the texts of the dimmed
//! rows, the Pastes (a read of the system clipboard first, see
//! [`sysclip`]), and the clipboard keys.
//!
//! The window takes Cmd+X, Cmd+C, Cmd+V and Shift+Cmd+V itself (egui's own
//! clipboard shortcuts are off, see `main.rs`), once per frame, and sends
//! each press to one place ([`route`]): a focused text field gets it back
//! as egui's own Cut, Copy or Paste, Prepare runs it on the objects, and
//! otherwise Cut and Copy still copy selected label text while a Paste
//! says why nothing was pasted.

use egui::{Event, Key, Modifiers, ViewportCommand};
use flatcraft_engine::paste::offer::Kind;
use serde_json::{Map, Value, json};

use super::Action;
use super::help::{self, PrepareKey};
use super::prepare::{PrepareState, Snapshot};
use super::sysclip;
use super::tools::{self, Act};

/// Why Cut and Copy are dimmed with nothing selected.
pub const SELECT_OBJECTS: &str = tools::SELECT_FIRST;
/// Why a Paste key does nothing outside Prepare.
pub const ONLY_IN_PREPARE: &str = "Switch to Prepare to work with objects.";
/// Why Cut, Copy and the Pastes wait inside an object.
pub const INSIDE: &str = "Cut, copy and paste work on whole objects. Leave the object (Esc) first.";
/// Why the Paste here row is always dimmed: it needs the point of a
/// right-click on the mat.
pub const PASTE_HERE_NEEDS_A_SPOT: &str =
    "Right-click the mat where the objects should go, then pick Paste here.";

/// Where pasted objects landed, for the toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landed {
    /// In the view, or nothing better to say.
    InView,
    /// Outside the view but on the mat: Zoom to fit shows them.
    OffView,
    /// Off the mat, where Zoom to fit does not reach.
    OffMat,
    /// Off the mat and all hidden, so Arrange once leaves them alone.
    OffMatHidden,
}

/// The toast after a paste of `n` objects; for objects outside the view
/// it says how to get to them.
pub fn pasted_text(n: usize, landed: Landed) -> String {
    let (text, they, them) = if n == 1 {
        ("Pasted 1 object.".to_string(), "It", "it")
    } else {
        (format!("Pasted {n} objects."), "They", "them")
    };
    match landed {
        Landed::InView => text,
        Landed::OffView => {
            format!("{text} {they} landed outside the view: Zoom to fit shows {them}.")
        }
        Landed::OffMat => format!(
            "{text} {they} landed off the mat: Arrange once tries to pack {them} onto the cutting area, or Undo takes {them} away."
        ),
        Landed::OffMatHidden => {
            let are = if n == 1 { "is" } else { "are" };
            format!("{text} {they} {are} hidden and landed off the mat: Undo takes {them} away.")
        }
    }
}

/// The title of the card after a paste from another app, from the new
/// object's name: a text by its words, an SVG, a PDF or a picture (named
/// "Pasted ..." by the paste) by its kind.
pub fn paste_card_title(name: &str) -> String {
    match name {
        "Pasted picture" => "Pasted a picture".into(),
        "Pasted SVG" => "Pasted an SVG".into(),
        "Pasted PDF" => "Pasted a PDF".into(),
        _ => format!("Pasted '{name}'"),
    }
}

/// Why Paste and Paste in place are dimmed when neither FlatCraft nor
/// another app copied anything yet. The keys still read the clipboard, so
/// a Cmd+V then says what it found.
pub const NOTHING_ANYWHERE: &str =
    "Nothing to paste yet. Copy something here or in another app first.";

/// A Paste: the worker reads the clipboard ([`sysclip::read`]), and the
/// window pastes what it found ([`paste_params`] for its own objects).
/// `at_mm` is the point of Paste here (the block's top-left), else the
/// centre of the mat in view. Inside a group the person entered, the
/// pasted objects join that group.
pub fn paste_action(
    snap: &Snapshot,
    st: &PrepareState,
    in_place: bool,
    at_mm: Option<[f64; 2]>,
) -> Action {
    request(snap, st, sysclip::Want::Paste, in_place, at_mm)
}

/// A "Paste as..." of `kind`: a Paste ([`paste_action`]) of that kind
/// only, with Paste's place.
pub fn paste_as_action(snap: &Snapshot, st: &PrepareState, kind: Kind) -> Action {
    request(snap, st, sysclip::Want::As(kind), false, None)
}

fn request(
    snap: &Snapshot,
    st: &PrepareState,
    want: sysclip::Want,
    in_place: bool,
    at_mm: Option<[f64; 2]>,
) -> Action {
    Action::PasteFromClipboard(sysclip::PasteRequest {
        doc_id: snap.doc_id,
        want,
        at_mm: at_mm.unwrap_or_else(|| view_centre(snap, st)),
        top_left: at_mm.is_some(),
        in_place,
        group_id: super::canvas::entered(snap, st),
        has_objects: snap.clipboard.is_some(),
    })
}

/// Why FlatCraft's own objects cannot be pasted now: nothing copied, or
/// the entered group does not take them (an Auto-copy group only holds
/// its own copies, and no auto group goes into an Auto-arrange group).
pub fn objects_why(snap: &Snapshot) -> Option<&'static str> {
    match snap.clipboard {
        None => Some(NOTHING_ANYWHERE),
        Some(_) if super::auto_group::in_copy(snap, snap.entered) => {
            Some(flatcraft_engine::auto_group::copies::ONLY_OWN)
        }
        Some(c) if c.holds_auto && super::auto_group::in_auto(snap, snap.entered) => Some(
            flatcraft_engine::auto_group::nesting_text(false, c.holds_copy),
        ),
        Some(_) => None,
    }
}

/// Why "Paste as..." cannot run now: inside an object the Pastes wait,
/// else it needs two kinds on the clipboard
/// ([`sysclip::paste_as_blocked`] with the last look).
pub fn paste_as_why(snap: &Snapshot) -> Option<&'static str> {
    if snap.inside.is_some() {
        return Some(INSIDE);
    }
    sysclip::paste_as_blocked(snap.clip_offer.as_deref())
}

/// Why the row of `kind` in "Paste as..." cannot run: FlatCraft's own
/// objects keep the object clipboard's reasons; another app's shapes,
/// pictures and words go to the engine, which refuses where needed.
pub fn paste_kind_why(snap: &Snapshot, kind: Kind) -> Option<&'static str> {
    paste_as_why(snap).or_else(|| match kind {
        Kind::Objects => objects_why(snap),
        _ => None,
    })
}

/// The centre of the part of the mat in view, in mm (the cutting area, or
/// the view itself, without a mat).
pub fn view_centre(snap: &Snapshot, st: &PrepareState) -> [f64; 2] {
    let view = st.view;
    let canvas = st.canvas_rect;
    let shown =
        || kurbo::Rect::from_points(view.screen_to_mm(canvas.min), view.screen_to_mm(canvas.max));
    let mat = snap
        .mat
        .as_ref()
        .map(|m| snap.mat_rect(m))
        .or(snap.area)
        .unwrap_or_else(shown);
    let c = sysclip::view_centre_mm(view, canvas, mat);
    if c.iter().all(|v| v.is_finite()) {
        c
    } else {
        [0.0, 0.0]
    }
}

/// The `object.paste` params of a Paste of FlatCraft's own objects:
/// where they were (or a step aside), exactly there (`in_place`), with
/// their top-left at the point of Paste here, or, inside an entered
/// group, centred in the view, joining the group.
pub fn paste_params(req: &sysclip::PasteRequest) -> Value {
    let mut params = Map::new();
    if req.top_left {
        params.insert("at_mm".into(), json!(req.at_mm));
    } else if req.in_place {
        params.insert("in_place".into(), Value::Bool(true));
    } else if req.group_id.is_some() {
        params.insert("at_mm".into(), json!(req.at_mm));
        params.insert("anchor".into(), json!("centre"));
    }
    if let Some(g) = req.group_id {
        params.insert("group_id".into(), json!(g));
    }
    Value::Object(params)
}

/// A clipboard key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKey {
    Cut,
    Copy,
    Paste,
    PasteInPlace,
}

impl ClipKey {
    const ALL: [ClipKey; 4] = [
        ClipKey::Cut,
        ClipKey::Copy,
        ClipKey::PasteInPlace,
        ClipKey::Paste,
    ];

    /// Its rows in the shortcut table.
    fn prepare_key(self) -> PrepareKey {
        match self {
            ClipKey::Cut => PrepareKey::CutToClipboard,
            ClipKey::Copy => PrepareKey::CopyToClipboard,
            ClipKey::Paste => PrepareKey::Paste,
            ClipKey::PasteInPlace => PrepareKey::PasteInPlace,
        }
    }

    /// The ribbon action it runs on objects.
    pub fn act(self) -> Act {
        match self {
            ClipKey::Cut => Act::CutToClipboard,
            ClipKey::Copy => Act::CopyToClipboard,
            ClipKey::Paste => Act::Paste,
            ClipKey::PasteInPlace => Act::PasteInPlace,
        }
    }

    /// What a text field does with it.
    fn text_command(self) -> ViewportCommand {
        match self {
            ClipKey::Cut => ViewportCommand::RequestCut,
            ClipKey::Copy => ViewportCommand::RequestCopy,
            ClipKey::Paste | ClipKey::PasteInPlace => ViewportCommand::RequestPaste,
        }
    }

    /// Whether the pressed `key` with `modifiers` is this clipboard key:
    /// its rows of the shortcut table on this system, or the keyboard's
    /// own Cut, Copy or Paste key.
    fn is(self, key: Key, modifiers: Modifiers) -> bool {
        let own = match self {
            ClipKey::Cut => Key::Cut,
            ClipKey::Copy => Key::Copy,
            ClipKey::Paste => Key::Paste,
            ClipKey::PasteInPlace => return self.row(key, modifiers),
        };
        key == own || self.row(key, modifiers)
    }

    fn row(self, key: Key, modifiers: Modifiers) -> bool {
        help::rows(self.prepare_key())
            .filter(|s| s.here())
            .any(|s| s.key() == Some(key) && modifiers.matches_exact(s.modifiers))
    }
}

/// Takes the first clipboard key pressed in this frame's input, if any.
pub fn take_key(ctx: &egui::Context) -> Option<ClipKey> {
    ctx.input_mut(|i| {
        let (at, k) = i.events.iter().enumerate().find_map(|(at, e)| match e {
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => ClipKey::ALL
                .into_iter()
                .find(|k| k.is(*key, *modifiers))
                .map(|k| (at, k)),
            _ => None,
        })?;
        i.events.remove(at);
        Some(k)
    })
}

/// Where a clipboard key goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// To the focused text field, or to selected label text, as egui's
    /// own Cut, Copy or Paste.
    Text(ViewportCommand),
    /// To the objects: the action's ribbon row runs.
    Objects(ClipKey),
    /// Nothing to paste: this says why, as a toast.
    Notice(&'static str),
    Nothing,
}

/// Where the clipboard key `key` goes: to a focused text field first
/// (`text_focused`, also in a dialog); else, in Prepare (`prepare`) with no
/// dialog open (`modal`), to the objects when its row can run. Otherwise
/// Cut and Copy still copy selected label text, and a Paste says why it
/// did nothing (nothing while a dialog is open).
pub fn route(
    key: ClipKey,
    text_focused: bool,
    modal: bool,
    prepare: Option<(&Snapshot, &PrepareState)>,
) -> Route {
    if text_focused {
        return Route::Text(key.text_command());
    }
    let why = prepare.map(|(snap, _)| tools::by_act(key.act()).blocked(snap));
    // With nothing known to paste, a Paste key still reads the
    // clipboard: another app may have copied something meanwhile, and
    // otherwise the card says what is there.
    let pastes = matches!(key, ClipKey::Paste | ClipKey::PasteInPlace);
    if !modal && (why == Some(None) || (pastes && why == Some(Some(NOTHING_ANYWHERE)))) {
        return Route::Objects(key);
    }
    match key {
        ClipKey::Cut | ClipKey::Copy => Route::Text(key.text_command()),
        ClipKey::Paste | ClipKey::PasteInPlace if modal => Route::Nothing,
        ClipKey::Paste | ClipKey::PasteInPlace => {
            Route::Notice(why.flatten().unwrap_or(ONLY_IN_PREPARE))
        }
    }
}

/// Runs the clipboard key `key` on the objects: its ribbon row. A Paste
/// reads the clipboard also while its row is dimmed with
/// [`NOTHING_ANYWHERE`] (see [`route`]).
pub fn run_key(
    key: ClipKey,
    snap: &Snapshot,
    st: &mut PrepareState,
    show_debug: &mut bool,
    actions: &mut Vec<Action>,
) {
    match key {
        ClipKey::Paste | ClipKey::PasteInPlace => {
            // A late key or menu click on a row that cannot run does
            // nothing.
            let why = tools::by_act(key.act()).blocked(snap);
            if why.is_none() || why == Some(NOTHING_ANYWHERE) {
                actions.push(paste_action(snap, st, key == ClipKey::PasteInPlace, None));
            }
        }
        ClipKey::Cut | ClipKey::Copy => tools::by_act(key.act()).run(snap, st, show_debug, actions),
    }
}

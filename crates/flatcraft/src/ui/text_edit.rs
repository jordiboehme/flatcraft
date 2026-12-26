//! The Text tool and typing on the canvas: the tool's cards and hint, how
//! it starts and ends, what its click on the mat does, and the editor of
//! the words.
//!
//! Typing is done by the canvas itself, not by an egui `TextEdit`: egui
//! lays text out in its own galley with no bidi, so its caret, selection,
//! Up and Down and IME position would follow letters that are not ours.
//! While typing, the editor holds the keyboard focus under [`TYPING_ID`]
//! with a focus lock (Tab, the arrows and Esc stay with it), so every
//! other key handler sees a focused field and keeps out. Each frame it
//! takes the key, text, clipboard and IME events itself, edits the words
//! and lays the caret and the selection out on the real shaped letters.
//!
//! The words live here until they have something to draw; then the text
//! object is made (`object.text`) and every change after that is one
//! `object.set_text`. All of them carry one `coalesce_key` per editing
//! session, so the session is one undo step.

use std::sync::atomic::{AtomicU64, Ordering};

use egui::{Event, EventFilter, ImeEvent, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui};
use flatcraft_core::document::ObjectId;
use flatcraft_core::text::{Align, FontId, MAX_CHARS, clean_words};
use flatcraft_engine::text::{FONT_MISSING, TextDefaults, font_name, layout_affine};
use flatcraft_import::text::layout::{self, Layout, Settings};
use flatcraft_import::text::library::{Face, Lookup};
use kurbo::{Affine, Point};
use serde_json::{Value, json};

use super::Action;
use super::canvas::CanvasView;
use super::metrics;
use super::prepare::{PrepareState, Snapshot};
use super::theme::Tokens;

/// The hover card of the Text button.
pub const TEXT_CARD: &str = "Click on the mat and type, in any font on this computer. The words stay editable until you convert them to paths. Cut them out or draw them with a pen.";

/// The one line the canvas shows while the Text tool is on.
pub const TEXT_HINT: &str =
    "Click where the text starts, or click a text to change it. Esc goes back to selecting.";

/// The hover card of the Test pattern button.
pub const TEST_PATTERN_CARD: &str = "Adds the quick-check test pattern to this project, at the first free spot on the mat. Cut it before a real job to check the blade, the force and the size.";

/// The hover card of the Create group.
pub const CREATE_CARD: &str = "Make new things on the mat: text in your own fonts, handwriting for a pen, shapes from a line to a heart, the test sheet, and bridges that hold the middle of an O in a stencil.";

/// Shown while the fonts of this computer are still loading.
pub const LOOKING: &str = "Looking for your fonts...";

/// Why words typed while the font was still loading were not kept.
pub const NOT_KEPT: &str = "Your fonts were still loading, so these words were not kept. Wait until the letters show, then type them again.";

/// Why an emptied text of an Auto-copy group got its words back.
pub const KEPT_IN_COPIES: &str = "The Auto-copy group makes its copies from this text, so it cannot be left empty: its words came back. To remove it, delete the whole group.";

/// Why an emptied text with linked copies got its words back.
pub const KEPT_LINKED: &str = "Its linked copies share these words, so it cannot be left empty: its words came back. To remove it, select it and press Delete.";

/// The id of the editor's focus: the egui `Id` is made from it.
pub const TYPING_ID: &str = "flatcraft-typing";

/// The egui id of the editor.
pub fn typing_id() -> egui::Id {
    egui::Id::unique(TYPING_ID)
}

/// True while the words on the canvas have the keyboard.
pub fn has_keys(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()) == Some(typing_id())
}

/// Gives the editor the keys again when nothing has them: a click off the
/// caret lets egui's focus go. A field that took the focus keeps it, and
/// typing ends on that in [`show`].
fn hold_focus(ctx: &egui::Context) {
    if ctx.memory(|m| m.focused()).is_none() {
        ctx.memory_mut(|m| m.request_focus(typing_id()));
    }
}

/// Where a button went down this frame. Read from the events: with the
/// press and the release in one frame (a quick click on a slow frame),
/// egui's press origin is gone again.
fn pressed_at(ctx: &egui::Context) -> Option<egui::Pos2> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::PointerButton {
                pos, pressed: true, ..
            } => Some(*pos),
            _ => None,
        })
    })
}

/// Called first in the frame, before any shortcut or widget: a press
/// outside the canvas ends typing now, so its last words go out before
/// what the pressed widget does (an Undo, a Delete). While typing goes
/// on, the keys of this frame go to the words, also when the last
/// frame's click let the focus go.
pub fn first_in_frame(ctx: &egui::Context, st: &mut PrepareState, actions: &mut Vec<Action>) {
    end_words_edit(ctx, st, actions);
    let Some(t) = &st.typing else {
        return;
    };
    let outside = pressed_at(ctx)
        .is_some_and(|p| !st.canvas_rect.contains(p) || ctx.layer_id_at(p) != t.layer);
    if outside {
        stop_away(st, actions);
    } else {
        hold_focus(ctx);
    }
}

/// The note on characters a font has no letter for: "This font has no
/// {list}. They are left out.", the characters joined by spaces.
pub fn missing_note(chars: &[char]) -> String {
    let list: Vec<String> = chars.iter().map(char::to_string).collect();
    format!("This font has no {}. They are left out.", list.join(" "))
}

/// The editing sessions of this app, for their undo keys.
static SESSIONS: AtomicU64 = AtomicU64::new(1);

/// A new undo key for one edit of a text in document `doc_id`: the
/// commands sent with it join one undo step.
pub fn session_key(doc_id: u64) -> String {
    let n = SESSIONS.fetch_add(1, Ordering::Relaxed);
    format!("text-edit:{doc_id}:{n}")
}

/// True when `l` (words laid out in `face`) has nothing to draw: no
/// letter with an outline. Empty words, spaces, letters the font lacks
/// and characters without ink (a zero-width space) all count.
pub fn draws_nothing(face: &Face, l: &Layout) -> bool {
    !l.lines
        .iter()
        .flat_map(|line| &line.glyphs)
        .any(|g| !g.missing && layout::glyph_outline(face, g.gid).is_some())
}

/// An open edit of the words of a text in the inspector's Words field,
/// kept outside the field, so it ends however the field goes away.
#[derive(Debug, Clone)]
pub struct WordsEdit {
    pub doc_id: u64,
    pub id: u64,
    /// The egui id of the field.
    pub field: egui::Id,
    /// The undo key of the edit's commands.
    pub key: String,
    /// The words when the edit began.
    pub start: String,
    /// The words the field holds, as last sent.
    pub words: String,
    pub font: FontId,
    pub fonts: flatcraft_import::text::library::FontLibrary,
    /// Why the text may not be removed alone (see [`shared`]).
    pub shared: Option<&'static str>,
}

/// Ends the open Words edit once its field has no keys any more (left,
/// or no longer drawn: another selection, an agent, another document):
/// called first in every frame. Words left with nothing to draw remove
/// the text in the edit's undo step, as on the mat, with a note on the
/// letters the font lacks; a text that may not go alone gets its start
/// words back.
pub fn end_words_edit(ctx: &egui::Context, st: &mut PrepareState, actions: &mut Vec<Action>) {
    let open = st
        .words_edit
        .as_ref()
        .is_some_and(|e| ctx.memory(|m| m.focused()) != Some(e.field));
    if open && let Some(e) = st.words_edit.take() {
        finish_words(e, actions);
    }
}

fn finish_words(e: WordsEdit, actions: &mut Vec<Action>) {
    // Without the font nothing was shaped and nothing can be judged.
    let Lookup::Found(face) = e.fonts.try_find(&e.font) else {
        return;
    };
    let l = layout::layout(
        &face,
        &Settings {
            string: &e.words,
            size_mm: 10.0,
            letter_spacing_mm: 0.0,
            line_spacing: 1.0,
            align: Align::Left,
        },
    );
    if !draws_nothing(&face, &l) {
        return;
    }
    let run = |command: &'static str, params: Value| Action::RunIn {
        doc_id: e.doc_id,
        command,
        params,
    };
    match e.shared {
        Some(why) => {
            actions.push(run(
                "object.set_text",
                json!({ "id": e.id, "text": e.start, "coalesce_key": e.key }),
            ));
            actions.push(Action::Info(why.to_string()));
        }
        None => {
            actions.push(run(
                "object.delete",
                json!({ "ids": [e.id], "coalesce_key": e.key }),
            ));
            if !l.missing.is_empty() && !e.words.trim().is_empty() {
                actions.push(Action::Info(missing_note(&l.missing)));
            }
        }
    }
}

/// A text being typed on the canvas: one editing session.
#[derive(Debug, Clone)]
pub struct Typing {
    /// The document it is typed in.
    pub doc_id: u64,
    /// The text object, once it exists.
    pub id: Option<u64>,
    /// Where a new text goes on the mat: the alignment point of its first
    /// baseline.
    pub at_mm: [f64; 2],
    /// The `coalesce_key` of every command of this session.
    pub key: String,
    pub words: String,
    /// The caret, a byte index on a character boundary of `words`.
    pub caret: usize,
    /// The other end of the selection, in bytes (`caret` when nothing is
    /// selected).
    pub anchor: usize,
    /// An input method's composition, shown at the caret and never sent.
    pub preedit: Option<String>,
    /// The words and caret before each change of this session (Cmd+Z),
    /// and the ones stepped back from (Shift+Cmd+Z).
    pub history: Vec<(String, usize)>,
    pub future: Vec<(String, usize)>,
    /// A text made in this session (a click on the mat).
    pub new: bool,
    /// A new text whose first strong character is right-to-left turned
    /// to Align right, once.
    pub turned_right: bool,
    /// The words hold the most a text may (2000 characters): typing and
    /// pasting take no more.
    pub at_limit: bool,
    /// The settings a new text is laid out with until it exists (the
    /// session's defaults when typing started).
    defaults: Option<TextDefaults>,
    /// The words the object holds, as last sent.
    sent: String,
    /// The Align right of a turned new text is sent.
    right_sent: bool,
    /// The words when the session started.
    start_words: String,
    /// The words have nothing to draw: empty, only spaces, or only
    /// characters the font does not have.
    blank: bool,
    /// The characters the font has no letter for.
    missing: Vec<char>,
    /// Why the text may not be removed alone when it ends up empty.
    shared: Option<&'static str>,
    /// The font is still being looked for: nothing is sent meanwhile.
    waiting: bool,
    /// A press on the words moves the caret until it is released.
    dragging: bool,
    /// Typing started this frame: the focus is not ours yet.
    fresh: bool,
    /// The canvas layer the words were last drawn on.
    layer: Option<egui::LayerId>,
    /// The last layout of the words.
    cache: Option<(LayoutKey, Layout)>,
}

#[derive(Debug, Clone, PartialEq)]
struct LayoutKey {
    string: String,
    face: u64,
    size_mm: f64,
    letter_spacing_mm: f64,
    line_spacing: f64,
    align: Align,
}

/// Where and how the words are laid out this frame.
struct Place {
    font: FontId,
    size_mm: f64,
    letter_spacing_mm: f64,
    line_spacing: f64,
    align: Align,
    /// The layout's mm onto the mat.
    to_mat: Affine,
}

impl Typing {
    fn begin(doc_id: u64, id: Option<u64>, at_mm: [f64; 2], words: String) -> Self {
        Self {
            doc_id,
            id,
            at_mm,
            key: session_key(doc_id),
            caret: words.len(),
            anchor: words.len(),
            at_limit: words.chars().count() >= MAX_CHARS,
            sent: words.clone(),
            start_words: words.clone(),
            blank: id.is_none(),
            words,
            preedit: None,
            history: Vec::new(),
            future: Vec::new(),
            new: id.is_none(),
            turned_right: false,
            defaults: None,
            right_sent: false,
            layer: None,
            missing: Vec::new(),
            shared: None,
            waiting: false,
            dragging: false,
            fresh: true,
            cache: None,
        }
    }

    /// The selection, start before end.
    /// Takes over `words` that changed outside the window. The caret
    /// stays where it was, or at the end when the words got shorter.
    fn take_over(&mut self, words: &str) {
        let fit = |i: usize| {
            let mut i = i.min(words.len());
            while !words.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        self.caret = fit(self.caret);
        self.anchor = fit(self.anchor);
        self.words = words.to_owned();
        self.sent = words.to_owned();
        self.at_limit = words.chars().count() >= MAX_CHARS;
        self.future.clear();
    }

    fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    /// Keeps the words before a change, for Cmd+Z.
    fn remember(&mut self) {
        self.history.push((self.words.clone(), self.caret));
        self.future.clear();
    }

    fn changed(&mut self) {
        self.at_limit = self.words.chars().count() >= MAX_CHARS;
    }

    /// Puts `s` in place of the selection, as far as the 2000 characters
    /// allow. True when the words changed.
    fn insert(&mut self, s: &str) -> bool {
        let (a, b) = self.range();
        let kept = self.words.chars().count() - self.words[a..b].chars().count();
        let room = MAX_CHARS.saturating_sub(kept);
        let s: String = s.chars().take(room).collect();
        if s.is_empty() && a == b {
            self.changed();
            return false;
        }
        self.remember();
        self.words.replace_range(a..b, &s);
        self.caret = a + s.len();
        self.anchor = self.caret;
        self.changed();
        true
    }

    /// Removes the bytes `a..b`. True when the words changed.
    fn remove(&mut self, a: usize, b: usize) -> bool {
        if a >= b {
            return false;
        }
        self.remember();
        self.words.replace_range(a..b, "");
        self.caret = a;
        self.anchor = a;
        self.changed();
        true
    }

    fn undo(&mut self) -> bool {
        let Some((words, caret)) = self.history.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut self.words, words);
        self.future.push((now, self.caret));
        self.caret = caret.min(self.words.len());
        self.anchor = self.caret;
        self.changed();
        true
    }

    fn redo(&mut self) -> bool {
        let Some((words, caret)) = self.future.pop() else {
            return false;
        };
        let now = std::mem::replace(&mut self.words, words);
        self.history.push((now, self.caret));
        self.caret = caret.min(self.words.len());
        self.anchor = self.caret;
        self.changed();
        true
    }

    /// Where and how the words go this frame: the object's own settings
    /// and place, or for a new text the defaults at the click.
    fn place(&mut self, snap: &Snapshot) -> Option<Place> {
        match self.id {
            Some(id) => {
                let o = snap.object(id)?;
                let t = o.text.as_ref()?;
                let align = if self.turned_right && !self.right_sent {
                    Align::Right
                } else {
                    t.align
                };
                Some(Place {
                    font: t.font.clone(),
                    size_mm: t.size_mm,
                    letter_spacing_mm: t.letter_spacing_mm,
                    line_spacing: t.line_spacing,
                    align,
                    to_mat: layout_affine(&o.transform, o.local_bounds, Some(t)),
                })
            }
            None => {
                let d = self
                    .defaults
                    .get_or_insert_with(|| snap.text_defaults.clone());
                Some(Place {
                    font: d.font.clone(),
                    size_mm: d.size_mm,
                    letter_spacing_mm: d.letter_spacing_mm,
                    line_spacing: d.line_spacing,
                    align: if self.turned_right {
                        Align::Right
                    } else {
                        Align::Left
                    },
                    to_mat: Affine::translate((self.at_mm[0], self.at_mm[1])),
                })
            }
        }
    }

    /// `string` laid out in `face` as `p` says; the words' layout is kept
    /// for the next frame.
    fn laid_out(&mut self, face: &Face, p: &Place, string: &str) -> Layout {
        let key = LayoutKey {
            string: string.to_owned(),
            face: face.key.0,
            size_mm: p.size_mm,
            letter_spacing_mm: p.letter_spacing_mm,
            line_spacing: p.line_spacing,
            align: p.align,
        };
        if let Some((k, l)) = &self.cache
            && *k == key
        {
            return l.clone();
        }
        let l = layout::layout(
            face,
            &Settings {
                string,
                size_mm: p.size_mm,
                letter_spacing_mm: p.letter_spacing_mm,
                line_spacing: p.line_spacing,
                align: p.align,
            },
        );
        self.cache = Some((key, l.clone()));
        l
    }

    /// The layout of the words now, when the font is there.
    fn words_layout(&mut self, face: Option<&Face>, p: &Place) -> Option<Layout> {
        let words = self.words.clone();
        face.map(|f| self.laid_out(f, p, &words))
    }

    /// The byte under `mm` on the mat; with `strict` only when `mm` lies
    /// on the lines of the words.
    fn hit(&mut self, snap: &Snapshot, mm: Point, strict: bool) -> Option<usize> {
        let p = self.place(snap)?;
        let face = match snap.fonts.try_find(&p.font) {
            Lookup::Found(f) => f,
            _ => return None,
        };
        let l = self.words_layout(Some(&face), &p)?;
        let at = p.to_mat.inverse() * mm;
        if strict && !on_lines(&l, at, p.size_mm) {
            return None;
        }
        Some(l.hit(at.x, at.y))
    }
}

/// Starts the Text tool: the next click on the mat places a text. A
/// waiting frame tool, the Bridge tool, a shape tool or the keep picker
/// ends, so only one tool owns the pointer.
pub fn start_tool(st: &mut PrepareState) {
    st.frame_tool = None;
    st.keep_pick = None;
    st.bridge_tool = None;
    st.shape_tool = None;
    super::handwriting::tool::leave(st);
    st.text_tool = true;
}

/// Leaves the Text tool: the canvas goes back to selecting.
pub fn end_tool(st: &mut PrepareState) {
    st.text_tool = false;
}

/// Starts typing a new text in document `doc_id` with the alignment point
/// of its first baseline at `at_mm`. Nothing is made until the words have
/// something to draw. The Text tool ends: one text per click.
pub fn start_at(st: &mut PrepareState, doc_id: u64, at_mm: [f64; 2]) {
    end_tool(st);
    st.typing = Some(Typing::begin(doc_id, None, at_mm, String::new()));
}

/// Starts typing in the text `id` with the caret nearest to `at_mm`.
/// Without its font there is no caret: a toast says why instead.
pub fn start_on(
    st: &mut PrepareState,
    snap: &Snapshot,
    id: u64,
    at_mm: [f64; 2],
    actions: &mut Vec<Action>,
) {
    let Some(text) = snap.object(id).and_then(|o| o.text.as_ref()) else {
        return;
    };
    end_tool(st);
    if st.typing.is_some() {
        stop(st, snap, actions);
    }
    if matches!(snap.fonts.try_find(&text.font), Lookup::Missing) {
        actions.push(Action::Info(
            FONT_MISSING.replace("{font}", &font_name(&text.font)),
        ));
        return;
    }
    let mut t = Typing::begin(snap.doc_id, Some(id), at_mm, text.string.clone());
    if let Some(b) = t.hit(snap, Point::new(at_mm[0], at_mm[1]), false) {
        t.caret = b;
        t.anchor = b;
    }
    t.blank = false;
    st.typing = Some(t);
}

/// Starts typing in the selected text `id` with the caret at the end of
/// its words (Enter). Like [`start_on`], a missing font gives its toast
/// instead of a caret; while the fonts of this computer are still being
/// looked for, nothing happens.
pub fn start_at_end(st: &mut PrepareState, snap: &Snapshot, id: u64, actions: &mut Vec<Action>) {
    let Some(o) = snap.object(id) else {
        return;
    };
    let Some(text) = o.text.as_ref() else {
        return;
    };
    if matches!(snap.fonts.try_find(&text.font), Lookup::Loading) {
        return;
    }
    let c = o.transform.center_mm;
    start_on(st, snap, id, [c.x, c.y], actions);
    if let Some(t) = st.typing.as_mut().filter(|t| t.id == Some(id)) {
        t.caret = t.words.len();
        t.anchor = t.caret;
    }
}

/// Ends typing: the last change is sent, and a text left with nothing to
/// draw is removed in the same undo step (with a note on the letters the
/// font lacks). A text that was never made leaves nothing behind.
pub fn stop(st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    if let Some(t) = st.typing.take() {
        finish(t, Some(snap), actions);
    }
}

/// [`stop`] without a snapshot: the window leaves Layout or a dialog
/// takes the keys.
pub fn stop_away(st: &mut PrepareState, actions: &mut Vec<Action>) {
    if let Some(t) = st.typing.take() {
        finish(t, None, actions);
    }
}

fn finish(t: Typing, snap: Option<&Snapshot>, actions: &mut Vec<Action>) {
    // Sent to the document it was typed in, also after a switch.
    let doc_id = t.doc_id;
    let run = |command: &'static str, params: Value| Action::RunIn {
        doc_id,
        command,
        params,
    };
    let gone = snap
        .filter(|s| s.doc_id == doc_id)
        .zip(t.id)
        .is_some_and(|(s, id)| s.object(id).is_none_or(|o| o.text.is_none()));
    if gone {
        return;
    }
    // Nothing can be sent before the font is found: say so, instead of
    // the engine's error.
    if t.waiting {
        let typed = match t.id {
            None => !t.words.trim().is_empty(),
            Some(_) => t.words != t.sent || (t.turned_right && !t.right_sent),
        };
        if typed {
            actions.push(Action::Info(NOT_KEPT.to_string()));
        }
        return;
    }
    let lacks = !t.missing.is_empty() && !t.words.trim().is_empty();
    match t.id {
        Some(id) if t.blank => match t.shared {
            // The copies cannot lose their source: the words come back.
            Some(why) => {
                actions.push(run(
                    "object.set_text",
                    json!({ "id": id, "text": t.start_words, "coalesce_key": t.key }),
                ));
                actions.push(Action::Info(why.to_string()));
            }
            None => {
                actions.push(run(
                    "object.delete",
                    json!({ "ids": [id], "coalesce_key": t.key }),
                ));
                if lacks {
                    actions.push(Action::Info(missing_note(&t.missing)));
                }
            }
        },
        Some(id) => {
            if let Some(params) = change(&t, id) {
                actions.push(run("object.set_text", params));
            }
        }
        // Words to draw that were not sent yet (typed in the frame that
        // ended typing).
        None if !t.blank && t.words != t.sent => {
            if let Some(params) = new_text(&t) {
                actions.push(run("object.text", params));
            }
        }
        None if lacks => actions.push(Action::Info(missing_note(&t.missing))),
        None => {}
    }
}

/// The `object.text` that makes the new text `t`.
fn new_text(t: &Typing) -> Option<Value> {
    let d = t.defaults.as_ref()?;
    let font = if d.font.postscript_name.is_empty() {
        json!({ "family": d.font.family, "style": d.font.style })
    } else {
        json!({ "postscript_name": d.font.postscript_name })
    };
    Some(json!({
        "text": t.words,
        "at": { "x": t.at_mm[0], "y": t.at_mm[1] },
        "align": "left",
        "font": font,
        "size_mm": d.size_mm,
        "letter_spacing_mm": d.letter_spacing_mm,
        "line_spacing": d.line_spacing,
        "coalesce_key": t.key,
    }))
}

/// The `object.set_text` for what changed since the last one, if
/// anything did.
fn change(t: &Typing, id: u64) -> Option<Value> {
    let mut p = json!({ "id": id, "coalesce_key": t.key });
    let mut any = false;
    if t.words != t.sent {
        p["text"] = t.words.clone().into();
        any = true;
    }
    if t.turned_right && !t.right_sent {
        p["align"] = "right".into();
        any = true;
    }
    any.then_some(p)
}

/// Sends what changed this frame: at most one command.
fn sync(t: &mut Typing, actions: &mut Vec<Action>) {
    if t.waiting {
        return;
    }
    match t.id {
        None => {
            if !t.blank
                && t.words != t.sent
                && let Some(params) = new_text(t)
            {
                actions.push(Action::run(t.doc_id, "object.text", params));
                t.sent = t.words.clone();
            }
        }
        Some(id) => {
            if let Some(params) = change(t, id) {
                actions.push(Action::run(t.doc_id, "object.set_text", params));
                t.sent = t.words.clone();
                if t.turned_right {
                    t.right_sent = true;
                }
            }
        }
    }
}

/// The reply to the window's `object.text`: the session's text exists now.
pub fn made(st: &mut PrepareState, doc_id: u64, result: &Value) {
    if let Some(t) = &mut st.typing
        && t.id.is_none()
        && t.doc_id == doc_id
    {
        t.id = result["id"].as_u64();
    }
}

/// Why the text `id` may not be removed alone when it ends up empty.
pub fn shared(snap: &Snapshot, id: Option<u64>) -> Option<&'static str> {
    let id = id?;
    if snap.tree.auto_copy_of(ObjectId(id)).is_some() {
        return Some(KEPT_IN_COPIES);
    }
    let group = snap.object(id)?.link_group?;
    snap.objects
        .iter()
        .any(|o| o.id != id && o.link_group == Some(group))
        .then_some(KEPT_LINKED)
}

/// The text on top under `mm` on the mat, if any: on its lines (from
/// the top of the letters to below the baseline, a little past both
/// ends), or without its font inside the box of its letters.
pub fn text_under(snap: &Snapshot, mm: Point) -> Option<u64> {
    snap.objects
        .iter()
        .rev()
        .filter(|o| o.visible)
        .find(|o| {
            let Some(t) = &o.text else {
                return false;
            };
            match snap.fonts.try_find(&t.font) {
                Lookup::Found(face) => {
                    let l = layout::layout(
                        &face,
                        &Settings {
                            string: &t.string,
                            size_mm: t.size_mm,
                            letter_spacing_mm: t.letter_spacing_mm,
                            line_spacing: t.line_spacing,
                            align: t.align,
                        },
                    );
                    let at = layout_affine(&o.transform, o.local_bounds, Some(t)).inverse() * mm;
                    on_lines(&l, at, t.size_mm)
                }
                _ => o
                    .transform
                    .affine(o.local_bounds)
                    .transform_rect_bbox(o.local_bounds)
                    .contains(mm),
            }
        })
        .map(|o| o.id)
}

/// Whether `at` (layout mm) lies on the lines of `l`, laid out at
/// `size_mm`: a little past both ends counts.
fn on_lines(l: &Layout, at: Point, size_mm: f64) -> bool {
    let slack = size_mm * 0.3;
    l.lines.iter().any(|line| {
        line.x0 - slack <= at.x
            && at.x <= line.x1 + slack
            && line.top <= at.y
            && at.y <= line.bottom
    })
}

/// The pointer while the Text tool is on: the text cursor over the
/// canvas, and a click on the mat, or a drag where it starts, is where
/// the text goes: on a text it starts typing in it, elsewhere a new
/// text. The tool ends there. Nothing else on the canvas takes the
/// pointer meanwhile.
pub fn tool_pointer(
    ui: &egui::Ui,
    resp: &egui::Response,
    snap: &Snapshot,
    st: &mut PrepareState,
    actions: &mut Vec<Action>,
) {
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    let at: Option<Pos2> = if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
    } else if resp.clicked_by(egui::PointerButton::Primary) {
        resp.interact_pointer_pos()
    } else {
        None
    };
    let Some(p) = at else {
        return;
    };
    end_tool(st);
    let mm = st.view.screen_to_mm(p);
    match text_under(snap, mm) {
        Some(id) => {
            actions.push(Action::run(
                snap.doc_id,
                "object.select",
                json!({ "ids": [id] }),
            ));
            start_on(st, snap, id, [mm.x, mm.y], actions);
        }
        None => start_at(st, snap.doc_id, [mm.x, mm.y]),
    }
}

/// The pointer on the canvas while typing: a press on the words puts the
/// caret there (Shift extends the selection) and a drag selects; a press
/// anywhere else ends typing and goes on as a normal click. True when the
/// press was the words'.
pub fn pointer(
    ui: &Ui,
    resp: &egui::Response,
    snap: &Snapshot,
    st: &mut PrepareState,
    actions: &mut Vec<Action>,
) -> bool {
    let view = st.view;
    let Some(t) = st.typing.as_mut() else {
        return false;
    };
    if t.doc_id != snap.doc_id {
        return false;
    }
    let (down, pressed, at, shift) = ui.input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.primary_pressed(),
            i.pointer.interact_pos(),
            i.modifiers.shift,
        )
    });
    if t.dragging {
        if !down {
            t.dragging = false;
        } else if let Some(p) = at
            && let Some(b) = t.hit(snap, view.screen_to_mm(p), false)
        {
            t.caret = b;
        }
        return true;
    }
    if !pressed || !resp.contains_pointer() {
        return false;
    }
    let Some(p) = ui.input(|i| i.pointer.press_origin()) else {
        return false;
    };
    if let Some(b) = t.hit(snap, view.screen_to_mm(p), true) {
        t.caret = b;
        if !shift {
            t.anchor = b;
        }
        t.dragging = true;
        return true;
    }
    stop(st, snap, actions);
    false
}

/// The events the editor takes: keys, typed text, the clipboard and the
/// input method.
fn take_events(ui: &Ui) -> Vec<Event> {
    ui.input_mut(|i| {
        let (mine, rest): (Vec<Event>, Vec<Event>) =
            std::mem::take(&mut i.events).into_iter().partition(|e| {
                matches!(
                    e,
                    Event::Text(_)
                        | Event::Paste(_)
                        | Event::Copy
                        | Event::Cut
                        | Event::Ime(_)
                        | Event::Key { .. }
                )
            });
        i.events = rest;
        mine
    })
}

/// Characters of typed text, without control characters.
fn typed(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Pasted words, cleaned as the commands clean them, and without other
/// control characters.
fn pasted(s: &str) -> String {
    clean_words(s)
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect()
}

fn prev_char(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |(j, _)| j)
}

fn next_char(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

/// Back over the spaces, then over the word before them.
fn prev_word(s: &str, mut i: usize) -> usize {
    while i > 0 && s[..i].chars().next_back().is_some_and(char::is_whitespace) {
        i = prev_char(s, i);
    }
    while i > 0
        && s[..i]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace())
    {
        i = prev_char(s, i);
    }
    i
}

/// On over the spaces, then over the word after them.
fn next_word(s: &str, mut i: usize) -> usize {
    while i < s.len() && s[i..].chars().next().is_some_and(char::is_whitespace) {
        i = next_char(s, i);
    }
    while i < s.len() && s[i..].chars().next().is_some_and(|c| !c.is_whitespace()) {
        i = next_char(s, i);
    }
    i
}

/// The word Backspace removes with Alt (macOS) or Ctrl: the run of
/// non-space characters next to the caret, plus the spaces before it.
fn word_before(s: &str, mut i: usize) -> usize {
    let on_word = s[..i]
        .chars()
        .next_back()
        .is_some_and(|c| !c.is_whitespace());
    i = prev_word(s, i);
    if on_word {
        while i > 0 && s[..i].chars().next_back().is_some_and(|c| c == ' ') {
            i = prev_char(s, i);
        }
    }
    i
}

fn line_start(s: &str, i: usize) -> usize {
    s[..i].rfind('\n').map_or(0, |j| j + 1)
}

fn line_end(s: &str, i: usize) -> usize {
    s[i..].find('\n').map_or(s.len(), |j| i + j)
}

/// Alt on macOS, Ctrl elsewhere: a word at a time.
fn word_key(m: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.alt
    } else {
        m.ctrl
    }
}

/// Cmd on macOS: to the line's end.
fn line_key(m: Modifiers) -> bool {
    cfg!(target_os = "macos") && m.command
}

/// Applies this frame's events to `t`. True when Esc ended typing.
fn apply(
    t: &mut Typing,
    face: Option<&Face>,
    p: &Place,
    events: Vec<Event>,
    ctx: &egui::Context,
) -> bool {
    for e in events {
        match e {
            Event::Text(s) => {
                t.insert(&typed(&s));
            }
            Event::Paste(s) => {
                t.insert(&pasted(&s));
            }
            Event::Copy | Event::Cut => {
                let (a, b) = t.range();
                if a < b {
                    ctx.copy_text(t.words[a..b].to_string());
                    if matches!(e, Event::Cut) {
                        t.remove(a, b);
                    }
                }
            }
            Event::Ime(ImeEvent::Preedit { text, .. }) => {
                if text.is_empty() {
                    t.preedit = None;
                } else {
                    let (a, b) = t.range();
                    t.remove(a, b);
                    t.preedit = Some(text);
                }
            }
            Event::Ime(ImeEvent::Commit(s)) => {
                t.preedit = None;
                t.insert(&typed(&s));
            }
            Event::Ime(ImeEvent::DeleteSurrounding {
                before_chars,
                after_chars,
            }) => {
                let mut a = t.caret;
                for _ in 0..before_chars {
                    a = prev_char(&t.words, a);
                }
                let mut b = t.caret;
                for _ in 0..after_chars {
                    b = next_char(&t.words, b);
                }
                t.remove(a, b);
            }
            Event::Ime(_) => {}
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } if key_pressed(t, face, p, key, modifiers) => return true,
            _ => {}
        }
    }
    false
}

/// One key press. True for Esc.
fn key_pressed(t: &mut Typing, face: Option<&Face>, p: &Place, key: Key, m: Modifiers) -> bool {
    let (a, b) = t.range();
    match key {
        Key::Escape => return true,
        Key::Enter => {
            t.insert("\n");
        }
        Key::Tab => {
            t.insert(" ");
        }
        Key::A if m.command => {
            t.anchor = 0;
            t.caret = t.words.len();
        }
        Key::Z if m.command && m.shift => {
            t.redo();
        }
        Key::Z if m.command => {
            t.undo();
        }
        Key::Y if m.command => {
            t.redo();
        }
        Key::Backspace => {
            let w = &t.words;
            let from = if a < b {
                a
            } else if line_key(m) {
                line_start(w, t.caret)
            } else if word_key(m) {
                word_before(w, t.caret)
            } else {
                prev_char(w, t.caret)
            };
            t.remove(from, b);
        }
        Key::Delete => {
            let w = &t.words;
            let to = if a < b {
                b
            } else if line_key(m) {
                line_end(w, t.caret)
            } else if word_key(m) {
                next_word(w, t.caret)
            } else {
                next_char(w, t.caret)
            };
            t.remove(a, to);
        }
        Key::ArrowLeft | Key::ArrowRight => {
            let lay = t.words_layout(face, p);
            // Swapped in a right-to-left line: Left goes on through the
            // words there.
            let rtl = lay
                .as_ref()
                .and_then(|l| l.lines.get(l.line_of(t.caret)))
                .is_some_and(|l| l.rtl);
            let forward = (key == Key::ArrowRight) != rtl;
            let w = &t.words;
            let to = match (forward, line_key(m), word_key(m)) {
                (true, true, _) => line_end(w, t.caret),
                (false, true, _) => line_start(w, t.caret),
                (true, _, true) => next_word(w, t.caret),
                (false, _, true) => prev_word(w, t.caret),
                _ if a < b && !m.shift => {
                    if forward {
                        b
                    } else {
                        a
                    }
                }
                (true, ..) => next_char(w, t.caret),
                (false, ..) => prev_char(w, t.caret),
            };
            move_to(t, to, m.shift);
        }
        Key::ArrowUp | Key::ArrowDown => {
            let up = key == Key::ArrowUp;
            let to = if line_key(m) {
                if up { 0 } else { t.words.len() }
            } else if let Some(l) = t.words_layout(face, p) {
                let (line, x) = l.caret(t.caret);
                let target = if up {
                    line.checked_sub(1)
                } else {
                    Some(line + 1).filter(|n| *n < l.lines.len())
                };
                match target {
                    Some(n) => {
                        let row = &l.lines[n];
                        l.hit(x, (row.top + row.bottom) / 2.0)
                    }
                    None if up => 0,
                    None => t.words.len(),
                }
            } else {
                t.caret
            };
            move_to(t, to, m.shift);
        }
        Key::Home => move_to(t, line_start(&t.words, t.caret), m.shift),
        Key::End => move_to(t, line_end(&t.words, t.caret), m.shift),
        _ => {}
    }
    false
}

fn move_to(t: &mut Typing, to: usize, extend: bool) {
    t.caret = to;
    if !extend {
        t.anchor = to;
    }
}

/// Typing, each frame: keeps the keyboard, applies this frame's keys,
/// text, clipboard and input method events, sends at most one command,
/// and draws the caret, the selection, the composition and the boxes of
/// missing letters on the canvas. It ends when another document shows,
/// the text is gone, another field takes the keys, a press lands outside
/// the canvas, or Esc.
pub fn show(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    view: &CanvasView,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let canvas = st.canvas_rect;
    let Some(typing) = st.typing.as_mut() else {
        return;
    };
    if typing.doc_id != snap.doc_id {
        stop(st, snap, actions);
        return;
    }
    // An agent deleted it, an undo took it away, or it is no text now.
    if let Some(id) = typing.id
        && snap.object(id).is_none_or(|o| o.text.is_none())
    {
        st.typing = None;
        return;
    }
    // An agent's set_text or undo changed the words: they are taken over,
    // so the next key does not put the window's old words back.
    if let Some(now) = typing
        .id
        .and_then(|id| snap.object(id))
        .and_then(|o| o.text.as_ref())
        .filter(|x| x.string != typing.sent)
    {
        typing.take_over(&now.string);
    }
    let ctx = ui.ctx().clone();
    let id = typing_id();
    let focused = ctx.memory(|m| m.focused());
    let taken = !typing.fresh && focused.is_some_and(|f| f != id);
    let layer = ui.layer_id();
    let outside =
        pressed_at(&ctx).is_some_and(|p| !canvas.contains(p) || ctx.layer_id_at(p) != Some(layer));
    if taken || outside {
        stop(st, snap, actions);
        return;
    }
    typing.fresh = false;
    typing.layer = Some(layer);
    if focused != Some(id) {
        ctx.memory_mut(|m| m.request_focus(id));
    }
    ctx.memory_mut(|m| {
        m.set_focus_lock_filter(
            id,
            EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            },
        );
    });
    let Some(place) = typing.place(snap) else {
        st.typing = None;
        return;
    };
    let face = match snap.fonts.try_find(&place.font) {
        Lookup::Found(f) => Some(f),
        Lookup::Loading => None,
        Lookup::Missing => {
            actions.push(Action::Info(
                FONT_MISSING.replace("{font}", &font_name(&place.font)),
            ));
            stop(st, snap, actions);
            return;
        }
    };
    typing.waiting = face.is_none();
    if typing.waiting {
        // Look again soon: the words go out once the font is found.
        ctx.request_repaint_after(LOOK_AGAIN);
    }
    let events = take_events(ui);
    let esc = apply(typing, face.as_ref(), &place, events, &ctx);
    // A new text whose first strong character is right-to-left turns to
    // Align right, once; the engine keeps its alignment point, so its
    // right end stays at the click.
    if typing.new && !typing.turned_right && layout::first_strong_rtl(&typing.words) == Some(true) {
        typing.turned_right = true;
    }
    let Some(place) = typing.place(snap) else {
        st.typing = None;
        return;
    };
    let lay = typing.words_layout(face.as_ref(), &place);
    if let (Some(l), Some(f)) = (&lay, &face) {
        typing.blank = draws_nothing(f, l);
        typing.missing.clone_from(&l.missing);
    }
    typing.shared = shared(snap, typing.id);
    if esc {
        stop(st, snap, actions);
        return;
    }
    sync(typing, actions);
    let caret = draw(ui, canvas, typing, face.as_ref(), &place, lay, view, t);
    ui.interact(caret, id, Sense::focusable_noninteractive());
    // A click off the thin caret gives the focus up (egui surrenders it on
    // a click elsewhere): take it back, so the next key is the words'.
    hold_focus(&ctx);
    let to_global = ctx.layer_transform_to_global(layer).unwrap_or_default();
    ctx.output_mut(|o| {
        o.ime = Some(egui::output::IMEOutput {
            purpose: egui::IMEPurpose::Normal,
            rect: to_global * caret,
            cursor_rect: to_global * caret,
            should_interrupt_composition: false,
        });
    });
}

/// How often the editor looks for a font that is still loading.
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(100);

/// How strongly the selected words are tinted.
const SELECTION_ALPHA: f32 = 0.3;

/// Draws the typing on the canvas and returns the caret on screen.
#[expect(clippy::too_many_arguments, reason = "one drawing pass of the editor")]
fn draw(
    ui: &Ui,
    canvas: Rect,
    typing: &Typing,
    face: Option<&Face>,
    p: &Place,
    words: Option<Layout>,
    view: &CanvasView,
    t: &Tokens,
) -> Rect {
    let painter = ui.painter_at(canvas);
    let m = p.to_mat;
    let screen = |x: f64, y: f64| view.mm_to_screen(m * Point::new(x, y));
    let thin = |c| Stroke::new(metrics::HAIRLINE, c);
    let (Some(face), Some(words)) = (face, words) else {
        // The font is still being looked for: a caret at the click and
        // the note beside it.
        let top = screen(0.0, -p.size_mm);
        let bottom = screen(0.0, 0.0);
        caret_line(&painter, top, bottom);
        painter.text(
            top + egui::vec2(metrics::SPACE_4, 0.0),
            egui::Align2::LEFT_TOP,
            LOOKING,
            super::fonts::medium(metrics::TEXT_SECONDARY),
            t.text_dim,
        );
        return Rect::from_two_pos(top, bottom).expand2(egui::vec2(CARET_HALO_WIDTH / 2.0, 0.0));
    };
    // The composition sits at the caret, laid out with the words.
    let (lay, caret) = match &typing.preedit {
        Some(pre) => {
            let mut s = typing.words.clone();
            s.insert_str(typing.caret, pre);
            let l = layout::layout(
                face,
                &Settings {
                    string: &s,
                    size_mm: p.size_mm,
                    letter_spacing_mm: p.letter_spacing_mm,
                    line_spacing: p.line_spacing,
                    align: p.align,
                },
            );
            (l, typing.caret + pre.len())
        }
        None => (words, typing.caret),
    };
    let quad = |r: kurbo::Rect| {
        vec![
            screen(r.x0, r.y0),
            screen(r.x1, r.y0),
            screen(r.x1, r.y1),
            screen(r.x0, r.y1),
        ]
    };
    // The faint boxes of the letters the font does not have.
    for line in &lay.lines {
        for g in line.glyphs.iter().filter(|g| g.missing) {
            let r = kurbo::Rect::new(g.x, line.y - p.size_mm, g.x + g.advance, line.y);
            painter.add(super::lines::line(quad(r), true, thin(t.text_dim)));
        }
    }
    let (a, b) = typing.range();
    if a < b && typing.preedit.is_none() {
        let fill = t.accent_layout.gamma_multiply(SELECTION_ALPHA);
        for r in lay.selection_boxes(a..b) {
            painter.add(egui::Shape::convex_polygon(quad(r), fill, Stroke::NONE));
        }
    }
    if let Some(pre) = &typing.preedit {
        for r in lay.selection_boxes(typing.caret..typing.caret + pre.len()) {
            caret_line(&painter, screen(r.x0, r.y1), screen(r.x1, r.y1));
        }
    }
    let (index, x) = lay.caret(caret);
    let (top, bottom) = lay
        .lines
        .get(index)
        .map_or((-p.size_mm, 0.0), |l| (l.top, l.bottom));
    let (top, bottom) = (screen(x, top), screen(x, bottom));
    caret_line(&painter, top, bottom);
    Rect::from_two_pos(top, bottom).expand2(egui::vec2(CARET_HALO_WIDTH / 2.0, 0.0))
}

/// The caret: a dark line with a light edge, so it shows on any mat and
/// paper, in both themes (the theme's text colour is white in dark mode,
/// on a white mat).
pub const CARET_INK: egui::Color32 = egui::Color32::from_rgb(0x11, 0x11, 0x11);
/// The caret's light edge.
pub const CARET_HALO: egui::Color32 = egui::Color32::WHITE;
const CARET_WIDTH: f32 = 1.5;
const CARET_HALO_WIDTH: f32 = 3.5;

fn caret_line(painter: &egui::Painter, top: egui::Pos2, bottom: egui::Pos2) {
    painter.line_segment([top, bottom], Stroke::new(CARET_HALO_WIDTH, CARET_HALO));
    painter.line_segment([top, bottom], Stroke::new(CARET_WIDTH, CARET_INK));
}

/// How faint the letter outline behind a Centre line text is.
const LETTER_ALPHA: f32 = 0.5;

/// The colour of the faint letter outline behind a selected Centre line
/// text.
pub fn letter_ink(t: &Tokens) -> egui::Color32 {
    t.text_dim.gamma_multiply(LETTER_ALPHA)
}

/// The window's drawing of one selected text, in mat mm: the outlines of
/// its letters (Centre line only) and the boxes of the letters its font
/// does not have.
#[derive(Debug, Clone)]
struct Drawn {
    key: DrawnKey,
    outlines: Vec<Vec<Point>>,
    boxes: Vec<[Point; 4]>,
}

#[derive(Debug, Clone, PartialEq)]
struct DrawnKey {
    doc_id: u64,
    id: u64,
    text: flatcraft_core::text::Text,
    to_mat: Affine,
}

/// What [`draw_selected`] drew last frame, laid out once per change.
#[derive(Debug, Clone, Default)]
pub struct Preview(Vec<Drawn>);

/// How closely the faint letter outline follows the curves, in mm.
const PREVIEW_TOLERANCE_MM: f64 = 0.05;

/// Lays out the text `t` of an object placed by `to_mat`, when its font
/// is here.
fn drawn(snap: &Snapshot, key: DrawnKey) -> Option<Drawn> {
    let t = &key.text;
    let Lookup::Found(face) = snap.fonts.try_find(&t.font) else {
        return None;
    };
    let l = layout::layout(
        &face,
        &Settings {
            string: &t.string,
            size_mm: t.size_mm,
            letter_spacing_mm: t.letter_spacing_mm,
            line_spacing: t.line_spacing,
            align: t.align,
        },
    );
    let m = key.to_mat;
    let mut outlines = Vec::new();
    let mut boxes = Vec::new();
    for line in &l.lines {
        for g in &line.glyphs {
            if g.missing {
                let r = kurbo::Rect::new(g.x, line.y - t.size_mm, g.x + g.advance, line.y);
                boxes.push([
                    m * Point::new(r.x0, r.y0),
                    m * Point::new(r.x1, r.y0),
                    m * Point::new(r.x1, r.y1),
                    m * Point::new(r.x0, r.y1),
                ]);
            } else if t.draw == flatcraft_core::text::Draw::CentreLine
                && let Some(path) = layout::placed_outline(&face, &l, g)
            {
                let mut ring: Vec<Point> = Vec::new();
                kurbo::flatten(m * path, PREVIEW_TOLERANCE_MM, |e| match e {
                    kurbo::PathEl::MoveTo(p) => {
                        if ring.len() > 1 {
                            outlines.push(std::mem::take(&mut ring));
                        }
                        ring.clear();
                        ring.push(p);
                    }
                    kurbo::PathEl::LineTo(p) => ring.push(p),
                    _ => {}
                });
                if ring.len() > 1 {
                    outlines.push(ring);
                }
            }
        }
    }
    Some(Drawn {
        key,
        outlines,
        boxes,
    })
}

/// Draws what the window adds to the selected texts, never cut: behind a
/// Centre line text the faint outline of its letters, so the person sees
/// how well the line follows them, and a faint box where a letter is
/// missing from the font (the words being typed draw their own). Only
/// while the font is here.
pub fn draw_selected(
    painter: &egui::Painter,
    snap: &Snapshot,
    st: &mut PrepareState,
    view: &CanvasView,
    t: &Tokens,
) {
    let typed = st.typing.as_ref().and_then(|ty| ty.id);
    let mut now = Vec::new();
    for o in snap.selected().filter(|o| o.visible) {
        let Some(text) = &o.text else {
            continue;
        };
        if snap.fonts.has(&text.font) != Some(true) {
            continue;
        }
        let key = DrawnKey {
            doc_id: snap.doc_id,
            id: o.id,
            text: text.clone(),
            to_mat: layout_affine(&o.transform, o.local_bounds, Some(text)),
        };
        let found = st
            .text_preview
            .0
            .iter()
            .position(|d| d.key == key)
            .map(|i| st.text_preview.0.swap_remove(i));
        if let Some(d) = found.or_else(|| drawn(snap, key)) {
            now.push(d);
        }
    }
    let screen = |p: &Point| view.mm_to_screen(*p);
    let faint = Stroke::new(metrics::HAIRLINE, letter_ink(t));
    let boxed = Stroke::new(metrics::HAIRLINE, t.text_dim);
    for d in &now {
        for ring in &d.outlines {
            painter.add(super::lines::line(
                ring.iter().map(screen).collect(),
                true,
                faint,
            ));
        }
        if typed != Some(d.key.id) {
            for b in &d.boxes {
                painter.add(super::lines::line(
                    b.iter().map(screen).collect(),
                    true,
                    boxed,
                ));
            }
        }
    }
    st.text_preview.0 = now;
}

/// The Text tool's hint, at the canvas's top left (where the frame tool
/// shows its prompt).
pub fn draw_hint(painter: &egui::Painter, rect: egui::Rect, t: &Tokens) {
    painter.text(
        rect.left_top() + egui::Vec2::splat(super::canvas::RULER + super::metrics::SPACE_8),
        egui::Align2::LEFT_TOP,
        TEXT_HINT,
        super::fonts::medium(super::metrics::TEXT_SECONDARY),
        t.text,
    );
}

#[cfg(test)]
mod tests {

    /// The caret shows on a white mat and on a black one, whatever the
    /// theme: its ink on the light mats, its edge on the dark ones.
    #[test]
    fn the_caret_shows_on_any_mat() {
        use flatcraft_core::colour::contrast_ratio;
        let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
        for mat in [
            [255, 255, 255],
            [0, 0, 0],
            [0x2B, 0xB3, 0xA3],
            [0x9E, 0xC9, 0xE8],
        ] {
            let best = contrast_ratio(rgb(super::CARET_INK), mat)
                .max(contrast_ratio(rgb(super::CARET_HALO), mat));
            assert!(best >= 3.0, "{mat:?}: {best}");
        }
        assert!(contrast_ratio(rgb(super::CARET_INK), rgb(super::CARET_HALO)) >= 4.5);
    }

    use super::*;

    #[test]
    fn words_and_lines_end_where_they_should() {
        let s = "foo bar  baz\nqux";
        assert_eq!(prev_word(s, 7), 4);
        assert_eq!(prev_word(s, 9), 4);
        assert_eq!(next_word(s, 3), 7);
        assert_eq!(word_before(s, 7), 3);
        assert_eq!(line_start(s, 15), 13);
        assert_eq!(line_end(s, 2), 12);
        assert_eq!(line_end(s, 14), s.len());
        assert_eq!(prev_char("aé", 3), 1);
        assert_eq!(next_char("éa", 0), 2);
    }

    #[test]
    fn pasted_words_are_cleaned() {
        assert_eq!(pasted("a\r\nb\rc\td\u{7}"), "a\nb\nc d");
        assert_eq!(typed("a\u{8}b"), "ab");
    }

    #[test]
    fn the_limit_cuts_an_insert() {
        let mut t = Typing::begin(1, None, [0.0, 0.0], "a".repeat(MAX_CHARS - 2));
        assert!(t.insert("xyz"));
        assert_eq!(t.words.chars().count(), MAX_CHARS);
        assert!(t.at_limit);
        assert!(!t.insert("q"));
        assert!(t.undo());
        assert!(!t.at_limit);
        assert!(t.redo());
        assert!(t.at_limit);
    }
}

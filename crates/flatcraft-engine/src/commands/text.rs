//! Text objects: `object.text`, `object.set_text`, `object.text_to_paths`,
//! the `text` block of `document.state`, and `fonts.list`.

use std::collections::BTreeSet;
use std::sync::Arc;

use flatcraft_core::document::{CutOptions, KeepMode, Object, ObjectId, Source};
use flatcraft_core::text::{self as core_text, Align, Draw, FontId, Text, Trim};
use flatcraft_core::transform::Transform;
use flatcraft_import::text::library::{Face, FontLibrary, LoadState, Lookup};
use kurbo::{Point, Rect};
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::IdsParams;
use super::{command, ids_json, object_mut, resolve_ids};
use crate::session::{CommandError, Origin, Session};
use crate::text::{
    self, Built, EMPTY_WORDS, FONT_MISSING, NO_GLYPHS, NO_SUCH_FONT, NOT_A_TEXT,
    NOT_A_TEXT_OR_SHAPE, SINGLE_LINE_OUTLINE, STILL_LOOKING, TOO_MANY_CHARS, TextDefaults,
    font_name, snap_size, snap_spacing,
};

// ---------------------------------------------------------------- params

/// A font by its PostScript name.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FontByName {
    /// The PostScript name of the face, such as IBMPlexSans-SmBld (fonts.list gives it).
    pub postscript_name: String,
}

/// A font by its family and style.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FontByFamily {
    /// The family, such as IBM Plex Sans.
    pub family: String,
    /// The style in the family, such as SemiBold or Bold Italic.
    pub style: String,
}

/// A font: {postscript_name} or {family, style}.
#[derive(Debug, schemars::JsonSchema)]
#[serde(untagged)]
pub enum FontParam {
    Name(FontByName),
    Family(FontByFamily),
}

/// The refusal of object.set_text without exactly one of id and ids.
const ID_OR_IDS: &str = "Give id (one text) or ids (several texts), not both.";

/// How a font is given, for the refusal of any other shape.
const FONT_SHAPE: &str = "font is {postscript_name} or {family, style}";

impl<'de> Deserialize<'de> for FontParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Any {
            postscript_name: Option<String>,
            family: Option<String>,
            style: Option<String>,
        }
        let a = Any::deserialize(d).map_err(|e| D::Error::custom(format!("{FONT_SHAPE} ({e})")))?;
        match (a.postscript_name, a.family, a.style) {
            (Some(postscript_name), None, None) => {
                Ok(FontParam::Name(FontByName { postscript_name }))
            }
            (None, Some(family), Some(style)) => {
                Ok(FontParam::Family(FontByFamily { family, style }))
            }
            _ => Err(D::Error::custom(FONT_SHAPE)),
        }
    }
}

impl FontParam {
    /// The font to look for, and its name in a refusal.
    fn wanted(&self) -> (FontId, String) {
        let (postscript_name, family, style) = match self {
            FontParam::Name(n) => (n.postscript_name.clone(), String::new(), String::new()),
            FontParam::Family(f) => (String::new(), f.family.clone(), f.style.clone()),
        };
        let name = match self {
            FontParam::Name(n) => n.postscript_name.clone(),
            FontParam::Family(f) => format!("{} {}", f.family, f.style),
        };
        let id = FontId {
            postscript_name,
            family,
            style,
            weight: 400,
            italic: false,
            stretch: 5,
            coords: Vec::new(),
        };
        (id, name)
    }
}

/// How the lines of a text line up.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignParam {
    Left,
    Centre,
    Right,
}

impl From<AlignParam> for Align {
    fn from(a: AlignParam) -> Self {
        match a {
            AlignParam::Left => Align::Left,
            AlignParam::Centre => Align::Centre,
            AlignParam::Right => Align::Right,
        }
    }
}

/// How a text is cut.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawParam {
    Outline,
    CentreLine,
}

impl From<DrawParam> for Draw {
    fn from(d: DrawParam) -> Self {
        match d {
            DrawParam::Outline => Draw::Outline,
            DrawParam::CentreLine => Draw::CentreLine,
        }
    }
}

/// The word `auto`.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutoWord {
    Auto,
}

/// How much a centre line's branches are trimmed: "auto" or a percentage.
#[derive(Debug, Clone, Copy, schemars::JsonSchema)]
#[serde(untagged)]
pub enum TrimParam {
    Auto(AutoWord),
    Percent(f64),
}

impl<'de> Deserialize<'de> for TrimParam {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(w) if w == "auto" => Ok(TrimParam::Auto(AutoWord::Auto)),
            Value::Number(n) if n.as_f64().is_some() => {
                Ok(TrimParam::Percent(n.as_f64().unwrap_or_default()))
            }
            _ => Err(serde::de::Error::custom(
                "trim_branches is \"auto\" or a number from 1 to 50",
            )),
        }
    }
}

impl From<TrimParam> for Trim {
    fn from(t: TrimParam) -> Self {
        match t {
            TrimParam::Auto(AutoWord::Auto) => Trim::Auto,
            TrimParam::Percent(p) => Trim::Percent(p),
        }
    }
}

/// A point on the mat, mm.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PointParam {
    /// Across the mat, mm (right is positive). At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub x: f64,
    /// Along the feed, mm (down is positive). At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub y: f64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextParams {
    /// The words. Lines are split by a line break. At most 2000 characters.
    pub text: String,
    /// The font: {postscript_name} or {family, style}. Default: the last text's font, else IBM Plex Sans SemiBold.
    pub font: Option<FontParam>,
    /// The height of a capital letter in mm, 1 to 500. Default: the last text's size, else 10.
    pub size_mm: Option<f64>,
    /// Extra space after every letter in mm, from minus to plus the size. Default: the last text's, else 0.
    pub letter_spacing_mm: Option<f64>,
    /// The distance of the lines, as a factor of the font's line height, 0.5 to 3. Default: the last text's, else 1.
    #[schemars(range(min = 0.5, max = 3.0))]
    pub line_spacing: Option<f64>,
    /// How the lines line up at `at`: left, centre or right. Default: the last text's, else left.
    #[schemars(with = "Option<AlignParam>")]
    pub align: Option<AlignParam>,
    /// outline (cut around the letters) or centre_line (draw along their middle). Default: the last text's, else outline.
    #[schemars(with = "Option<DrawParam>")]
    pub draw: Option<DrawParam>,
    /// Unite touching letters of a line into one shape. Default: the last text's, else true.
    pub join_letters: Option<bool>,
    /// How much a centre line's short branches are trimmed: "auto" or a percentage of the size, 1 to 50. Default: the last text's, else "auto".
    pub trim_branches: Option<TrimParam>,
    /// The alignment point of the first baseline on the mat, mm: its left end, middle or right end by align.
    pub at: PointParam,
    /// Joins this command to the undo step of the commands just before it that had the same key and the same object, when nothing else changed the document in between. The window uses one key while the person types.
    pub coalesce_key: Option<String>,
}

// ---------------------------------------------------------------- object.text

/// The face for `id`, without waiting for the fonts of this computer.
/// `name` names it in a refusal.
pub(crate) fn find_face(lib: &FontLibrary, id: &FontId, name: &str) -> Result<Face, CommandError> {
    match lib.try_find(id) {
        Lookup::Found(face) => Ok(face),
        Lookup::Loading => Err(CommandError::Refused(STILL_LOOKING.into())),
        Lookup::Missing => Err(CommandError::NotFound(NO_SUCH_FONT.replace("{name}", name))),
    }
}

/// Refuses words that are too long or blank. `words` are cleaned already.
fn check_words(words: &str) -> Result<(), CommandError> {
    if words.chars().count() > core_text::MAX_CHARS {
        return Err(CommandError::InvalidParams(TOO_MANY_CHARS.into()));
    }
    if words.trim().is_empty() {
        return Err(CommandError::InvalidParams(EMPTY_WORDS.into()));
    }
    Ok(())
}

/// Refuses a value out of range: a size with [`text::SIZE_RANGE`], as
/// `object.scale` does, anything else with the reason `Text::check` gives.
pub(crate) fn check_text(t: &Text) -> Result<(), CommandError> {
    if t.size_mm.is_finite() && !core_text::SIZE_MM.contains(&t.size_mm) {
        return Err(CommandError::InvalidParams(text::SIZE_RANGE.into()));
    }
    t.check()
        .map_err(|why| CommandError::InvalidParams(format!("The text {why}")))
}

/// A new object with no geometry yet: its local 0,0 sits at `at`.
pub(crate) fn empty_object(id: ObjectId, name: String, at: Point) -> Object {
    Object {
        id,
        name,
        source: Source::Svg {
            name: text::SOURCE_NAME.into(),
            bytes: Arc::from(Vec::new()),
        },
        transform: Transform {
            center_mm: at,
            ..Transform::default()
        },
        visible: true,
        step: flatcraft_core::document::StepId(1),
        projection: None,
        cut_enabled: true,
        cut_alone: false,
        cut: CutOptions::default(),
        keep: KeepMode::Pieces,
        link: None,
        geometry: Arc::default(),
        local_bounds: Rect::ZERO,
        frame: Rect::ZERO,
        link_group: None,
        parent: None,
        test_pattern: None,
        offset: None,
        text: None,
        bridge: None,
        shapes: None,
        basic_shape: None,
        line_style: flatcraft_core::line_style::LineStyle::Cut,
        line_styles: Default::default(),
        handwriting: None,
    }
}

fn run_text(s: &mut Session, p: TextParams, _: Origin) -> Result<Value, CommandError> {
    let words = core_text::clean_words(&p.text);
    check_words(&words)?;
    let d = s.text_defaults();
    let lib = s.fonts();
    let face = match &p.font {
        Some(f) => {
            let (id, name) = f.wanted();
            find_face(&lib, &id, &name)?
        }
        None => find_face(&lib, &d.font, &font_name(&d.font))?,
    };
    let size_mm = snap_size(p.size_mm.unwrap_or(d.size_mm));
    let t = Text {
        letter_spacing_mm: snap_spacing(
            p.letter_spacing_mm.unwrap_or(d.letter_spacing_mm),
            size_mm,
        ),
        line_spacing: p.line_spacing.unwrap_or(d.line_spacing),
        align: p.align.map_or(d.align, Align::from),
        // A single-line pen font starts on Centre line.
        draw: match p.draw {
            Some(draw) => draw.into(),
            None if text::face_is_single_line(&face) => Draw::CentreLine,
            None => d.draw,
        },
        join_letters: p.join_letters.unwrap_or(d.join_letters),
        trim: p.trim_branches.map_or(d.trim, Trim::from),
        ..core_text::new_text(words, face.id.clone(), size_mm)
    };
    check_text(&t)?;
    let mut defaults = TextDefaults::of(&t);
    if p.draw.is_none() {
        // Only a Draw as someone chose carries over: the Centre line a
        // single-line font starts on does not.
        defaults.draw = d.draw;
    }
    let draw = t.draw;
    let name = core_text::auto_name(&t.string);
    let mut o = empty_object(ObjectId(0), name, Point::new(p.at.x, p.at.y));
    let built = text::build(&mut o, t, &face).map_err(CommandError::Failed)?;
    // Nothing to draw: every character missing, or only characters
    // without ink.
    if !built.has_paths {
        return Err(CommandError::Refused(
            NO_GLYPHS.replace("{font}", &font_name(&face.id)),
        ));
    }
    let doc = &mut s.doc_mut().document;
    let id = doc.take_id();
    o.id = id;
    o.step = crate::steps::active(doc);
    doc.objects.push(o);
    let st = s.doc_mut();
    st.selection.clear();
    st.selection.insert(id);
    if let Some(key) = p.coalesce_key {
        s.coalesce_with(key, vec![id]);
    }
    s.last_text = Some(defaults);
    Ok(with_note(
        json!({
            "id": id.0,
            "missing_chars": chars_json(&built.missing_chars),
            "wide_letters": built.wide_letters,
        }),
        built.single_line,
        draw,
    ))
}

/// Adds the `note` about Outline with a single-line font to a reply,
/// when it applies.
fn with_note(mut reply: Value, single_line: bool, draw: Draw) -> Value {
    if single_line && draw == Draw::Outline {
        reply["note"] = SINGLE_LINE_OUTLINE.into();
    }
    reply
}

command!(
    ObjectText,
    id: "object.text",
    title: "Text",
    mutates: true,
    params: TextParams,
    run: run_text,
    description: "Makes a text object: words set in a font installed on this computer, cut around its letters (draw outline) or drawn along their middle (draw centre_line). The letters' outlines are saved in the project as its source (text.svg, paths only), never the font, so the project opens and cuts on any computer; while the font is installed the words, font and settings can still be changed with object.set_text. object.text_to_paths makes it a plain object, and fonts.list names the fonts. Parameters: text (the words; lines are split by a line break; at most 2000 characters; a Windows or old Mac line end becomes a line break and a tab becomes a space before anything else), font ({postscript_name} or {family, style}, as fonts.list names them), size_mm (the height of a capital letter, from the font's cap height, in mm, 1 to 500), letter_spacing_mm (extra space after every letter in mm, from minus to plus the size; never added inside the joins of Arabic and other joining scripts), line_spacing (a factor of the font's line height, 0.5 to 3), align (left, centre or right: how the lines line up at at), draw (outline or centre_line; a single-line pen font, whose letters are single strokes, starts on centre_line when draw is left out; that centre_line is not carried over to the next text), join_letters (true: touching letters of a line are united into one shape; false: every letter is cut on its own), trim_branches (\"auto\" or a percentage of the size, 1 to 50: how much a centre line's short branches are trimmed) and at ({x, y} in mm, required: the alignment point of the first baseline on the mat, its left end, middle or right end by align; the origin is the 0,0 of the grid printed on the mat, x right, y down). Every other setting left out is the one of the last text made or changed in this session, else IBM Plex Sans SemiBold, 10 mm, letter spacing 0, line spacing 1, left, outline, join_letters true and trim_branches auto. The new object is named after the first line of its words and selected; it is cut with Object outlines, or with All lines while it is drawn as centre_line (object.set_cut_options then refuses another mode with \"Centre line text is cut along its lines. Switch the text to Outline to cut around the letters (a single-line font is cut along its strokes either way).\"; back to outline sets Object outlines again). A uniform object.scale changes its size_mm. Refused: blank words (\"Type at least one character.\"), more than 2000 characters (\"A text holds at most 2000 characters.\"), words of which the font has no letter at all (\"None of these characters is in <family> <style>.\", naming the font used), a font that is not installed (\"No installed font is called {name}. fonts.list names the fonts on this computer.\"), a font while FlatCraft is still looking for the fonts on this computer (\"FlatCraft is still looking for the fonts on this computer. Try again in a moment.\": try again) a size_mm outside 1 to 500 (\"A text's size must stay between 1 and 500 mm.\") and other values out of range. With coalesce_key, a run of object.text, object.set_text and object.delete on this one text with the same key joins one undo step. Returns {id, missing_chars: [character] (the characters the font has no letter for, each once, in order: they keep their room but are not cut), wide_letters (letters too bold for a centre line, drawn around their edge)}, plus note when draw is outline in a single-line font (\"This is a single-line font: its letters have no inside, so Outline cuts along the strokes. Pick a filled font to cut letters out.\"): such a font is cut along its strokes either way, each stroke once.",
);

// ---------------------------------------------------------------- object.set_text

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTextParams {
    /// The text to change. Give id or ids, not both.
    pub id: Option<u64>,
    /// Several texts to change with the same values, in one undo step and all or nothing. Linked copies count once.
    pub ids: Option<Vec<u64>>,
    /// The new words. Lines are split by a line break. At most 2000 characters; blank words are kept (the window removes such a text when typing ends).
    pub text: Option<String>,
    /// A new font: {postscript_name} or {family, style}.
    pub font: Option<FontParam>,
    /// The height of a capital letter in mm, 1 to 500.
    pub size_mm: Option<f64>,
    /// Extra space after every letter in mm, from minus to plus the size.
    pub letter_spacing_mm: Option<f64>,
    /// The distance of the lines, as a factor of the font's line height, 0.5 to 3.
    #[schemars(range(min = 0.5, max = 3.0))]
    pub line_spacing: Option<f64>,
    /// How the lines line up at the alignment point: left, centre or right.
    #[schemars(with = "Option<AlignParam>")]
    pub align: Option<AlignParam>,
    /// outline (cut around the letters) or centre_line (draw along their middle).
    #[schemars(with = "Option<DrawParam>")]
    pub draw: Option<DrawParam>,
    /// Unite touching letters of a line into one shape.
    pub join_letters: Option<bool>,
    /// How much a centre line's short branches are trimmed: "auto" or a percentage of the size, 1 to 50.
    pub trim_branches: Option<TrimParam>,
    /// Joins this command to the undo step of the commands just before it that had the same key and the same object, when nothing else changed the document in between. The window uses one key while the person types.
    pub coalesce_key: Option<String>,
}

/// The settings of the session's next text: the ones it had, with the
/// fields `p` set taken from `t`.
fn defaults_after(mut d: TextDefaults, p: &SetTextParams, t: &Text) -> TextDefaults {
    if p.font.is_some() {
        d.font = t.font.clone();
    }
    if p.size_mm.is_some() {
        d.size_mm = t.size_mm;
    }
    if p.letter_spacing_mm.is_some() {
        d.letter_spacing_mm = t.letter_spacing_mm;
    }
    if p.line_spacing.is_some() {
        d.line_spacing = t.line_spacing;
    }
    if p.align.is_some() {
        d.align = t.align;
    }
    if p.draw.is_some() {
        d.draw = t.draw;
    }
    if p.join_letters.is_some() {
        d.join_letters = t.join_letters;
    }
    if p.trim_branches.is_some() {
        d.trim = t.trim;
    }
    d
}

fn run_set_text(s: &mut Session, p: SetTextParams, _: Origin) -> Result<Value, CommandError> {
    let given = match (&p.id, &p.ids) {
        (Some(id), None) => vec![*id],
        (None, Some(ids)) if !ids.is_empty() => ids.clone(),
        _ => return Err(CommandError::InvalidParams(ID_OR_IDS.into())),
    };
    // A projection of a text keeps its own Draw as; its words and every
    // other setting are its original's, so they change there.
    let (given, keep_draw, own_draw) = to_originals(&s.doc().document, given, p.draw);
    // A linked copy shares its text: each link group once, by its
    // smallest id, so the order of ids never changes what is sent.
    let mut ids: Vec<u64> = Vec::new();
    let mut groups: Vec<(flatcraft_core::document::GroupId, usize)> = Vec::new();
    for id in given {
        let group = s
            .doc()
            .document
            .get(ObjectId(id))
            .and_then(|o| o.link_group);
        match group {
            Some(g) => match groups.iter().find(|(k, _)| *k == g) {
                Some(&(_, at)) => ids[at] = ids[at].min(id),
                None => {
                    groups.push((g, ids.len()));
                    ids.push(id);
                }
            },
            None if ids.contains(&id) => {}
            None => ids.push(id),
        }
    }
    // A refusal of any text fails the whole command, which leaves the
    // document as it was.
    let mut replies = Vec::new();
    for id in &ids {
        // An original reached through its projection keeps its own draw.
        replies.push(set_one(s, *id, &p, keep_draw.contains(id))?);
    }
    for (projection, draw) in own_draw {
        set_own_draw(s, projection, draw)?;
    }
    if let Some(key) = p.coalesce_key.clone() {
        let mut all: Vec<ObjectId> = ids.iter().copied().map(ObjectId).collect();
        all.sort();
        s.coalesce_with(key, all);
    }
    match (p.ids.is_some(), replies.len()) {
        (false, 1) => Ok(replies.remove(0)),
        _ => Ok(json!({ "texts": replies })),
    }
}

/// The texts `given` with every projection replaced by its original, each
/// once; the originals reached only through a projection, which keep
/// their own Draw as; and each projection with the Draw as `draw` it
/// takes for itself, when one is given.
fn to_originals(
    doc: &flatcraft_core::document::Document,
    given: Vec<u64>,
    draw: Option<DrawParam>,
) -> (Vec<u64>, BTreeSet<u64>, Vec<(ObjectId, Draw)>) {
    let mut out = Vec::new();
    let mut direct = BTreeSet::new();
    let mut through = BTreeSet::new();
    let mut own = Vec::new();
    for id in given {
        let o = doc.get(ObjectId(id));
        let original = o
            .filter(|o| o.projection.is_some())
            .and_then(|o| crate::projection::original(doc, o.id));
        match original {
            Some(src) => {
                through.insert(src.0);
                if let Some(d) = draw {
                    own.push((ObjectId(id), d.into()));
                }
                if !out.contains(&src.0) {
                    out.push(src.0);
                }
            }
            None => {
                direct.insert(id);
                if !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    }
    let keep = through.difference(&direct).copied().collect();
    (out, keep, own)
}

/// Sets text projection `id` in its own Draw as `draw`, with its
/// original's words and settings: its shape, its source and the cut mode
/// that goes with the draw. The follow pass after the command places it.
fn set_own_draw(s: &mut Session, id: ObjectId, draw: Draw) -> Result<(), CommandError> {
    let doc = &s.doc().document;
    let Some(text) = crate::projection::original(doc, id)
        .and_then(|src| doc.get(src))
        .and_then(|o| o.text.clone())
    else {
        return Err(CommandError::InvalidParams(
            NOT_A_TEXT.replace("{id}", &id.0.to_string()),
        ));
    };
    if doc.get(id).and_then(|o| o.text.as_ref()).map(|t| t.draw) == Some(draw) {
        return Ok(());
    }
    let lib = s.fonts();
    let face = match lib.try_find(&text.font) {
        Lookup::Found(face) => face,
        Lookup::Loading => return Err(CommandError::Refused(STILL_LOOKING.into())),
        Lookup::Missing => {
            return Err(CommandError::Refused(
                FONT_MISSING.replace("{font}", &font_name(&text.font)),
            ));
        }
    };
    let t = Text { draw, ..text };
    let o = object_mut(&mut s.doc_mut().document, id)?;
    text::build(o, t, &face).map_err(CommandError::Failed)?;
    Ok(())
}

/// `object.set_text`'s values `p` for the one text `id`; with `keep_draw`
/// its Draw as stays as it is.
fn set_one(
    s: &mut Session,
    id: u64,
    p: &SetTextParams,
    keep_draw: bool,
) -> Result<Value, CommandError> {
    let pid = id;
    let id = ObjectId(id);
    let o = s
        .doc()
        .document
        .get(id)
        .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", pid)))?;
    let Some(old) = o.text.clone() else {
        return Err(CommandError::InvalidParams(
            NOT_A_TEXT.replace("{id}", &pid.to_string()),
        ));
    };
    let words = p.text.as_deref().map(core_text::clean_words);
    if words
        .as_ref()
        .is_some_and(|w| w.chars().count() > core_text::MAX_CHARS)
    {
        return Err(CommandError::InvalidParams(TOO_MANY_CHARS.into()));
    }
    let lib = s.fonts();
    let new_face = match &p.font {
        Some(f) => {
            let (font, name) = f.wanted();
            Some(find_face(&lib, &font, &name)?)
        }
        None => None,
    };
    let size_mm = snap_size(p.size_mm.unwrap_or(old.size_mm));
    let t = Text {
        string: words.unwrap_or_else(|| old.string.clone()),
        font: new_face
            .as_ref()
            .map_or_else(|| old.font.clone(), |f| f.id.clone()),
        size_mm,
        letter_spacing_mm: snap_spacing(
            p.letter_spacing_mm.unwrap_or(old.letter_spacing_mm),
            size_mm,
        ),
        line_spacing: p.line_spacing.unwrap_or(old.line_spacing),
        align: p.align.map_or(old.align, Align::from),
        // A new single-line font switches to Centre line, unless a draw
        // value is given.
        draw: match (p.draw, &new_face) {
            _ if keep_draw => old.draw,
            (Some(draw), _) => draw.into(),
            (None, Some(face)) if text::face_is_single_line(face) => Draw::CentreLine,
            (None, _) => old.draw,
        },
        join_letters: p.join_letters.unwrap_or(old.join_letters),
        trim: p.trim_branches.map_or(old.trim, Trim::from),
        ..old.clone()
    };
    check_text(&t)?;
    if t == old {
        // Nothing to change: the document stays untouched, so no step is
        // recorded and a burst of typing goes on.
        return Ok(with_note(
            json!({
                "id": pid,
                "missing_chars": chars_json(&old.missing_chars),
                "wide_letters": old.wide_letters,
            }),
            old.single_line,
            old.draw,
        ));
    }
    // Without its font a text can still change its size: its saved
    // outlines are scaled.
    let only_size = Text {
        size_mm: old.size_mm,
        ..t.clone()
    } == old;
    let face = match new_face {
        Some(face) => Some(face),
        None => match lib.try_find(&old.font) {
            Lookup::Found(face) => Some(face),
            Lookup::Loading => return Err(CommandError::Refused(STILL_LOOKING.into())),
            Lookup::Missing if only_size => None,
            Lookup::Missing => {
                return Err(CommandError::Refused(
                    FONT_MISSING.replace("{font}", &font_name(&old.font)),
                ));
            }
        },
    };
    let defaults = defaults_after(s.text_defaults(), p, &t);
    let draw = t.draw;
    let (old_name, legacy_name, new_name) = (
        core_text::auto_name(&old.string),
        core_text::auto_name_0_1(&old.string),
        core_text::auto_name(&t.string),
    );
    let doc = &mut s.doc_mut().document;
    // Linked copies take the new words; each keeps its own alignment point
    // where it is on the mat, whatever its turn or mirror.
    let group = doc.get(id).and_then(|o| o.link_group);
    let members: Vec<(ObjectId, Point)> = doc
        .objects
        .iter()
        .filter(|m| m.id != id && group.is_some() && m.link_group == group)
        .map(|m| (m.id, text::anchor_on_mat(m)))
        .collect();
    // A name that is the words' own follows them, also the one 0.1 gave
    // them (cut at 24 characters); a name the person gave stays.
    let follow = |o: &mut Object| {
        if o.name == old_name || o.name == legacy_name {
            o.name.clone_from(&new_name);
        }
    };
    let o = object_mut(doc, id)?;
    let built = match face {
        Some(face) => text::build(o, t, &face).map_err(CommandError::Failed)?,
        None => {
            let size_mm = t.size_mm;
            text::rescale(o, size_mm / old.size_mm, &lib).map_err(text::rescale_error)?;
            let now = o.text.as_mut().ok_or_else(|| {
                CommandError::Failed(NOT_A_TEXT.replace("{id}", &pid.to_string()))
            })?;
            // The Size asked for, not the old one times the factor.
            now.size_mm = size_mm;
            Built {
                missing_chars: now.missing_chars.clone(),
                wide_letters: now.wide_letters,
                single_line: now.single_line,
                has_paths: true,
            }
        }
    };
    follow(o);
    doc.spread_shared(id);
    for (mid, anchor) in members {
        let m = object_mut(doc, mid)?;
        m.transform.center_mm += anchor - text::anchor_on_mat(m);
        follow(m);
    }
    s.last_text = Some(defaults);
    let Built {
        missing_chars,
        wide_letters,
        single_line,
        ..
    } = built;
    Ok(with_note(
        json!({
            "id": pid,
            "missing_chars": chars_json(&missing_chars),
            "wide_letters": wide_letters,
        }),
        single_line,
        draw,
    ))
}

command!(
    ObjectSetText,
    id: "object.set_text",
    title: "Change text",
    mutates: true,
    params: SetTextParams,
    run: run_set_text,
    description: "Changes a text object made with object.text: its words, font, size or settings. Parameters: id (the text) or ids (several texts: the same values for each, linked copies once, all in one undo step and all or nothing, so a refusal for any of them changes none; give one of id and ids), and any of text, font, size_mm, letter_spacing_mm, line_spacing, align, draw, join_letters and trim_branches, with the meanings and ranges of object.text; what is left out stays. A Windows or old Mac line end becomes a line break and a tab becomes a space. Blank words and words the font has no letter for are kept (the window passes through them while typing). A text left blank has nothing to cut and stays in the project: delete it with object.delete when no words go back in. The alignment point of the first baseline stays where it is on the mat, so a new align moves the words around that point. Linked copies change too, and each keeps its own alignment point in its place; in an Auto-copy group (see group.auto_copy) the group places its copies again when the ink box changes. The name follows the words (the first line; a line longer than 24 characters is cut after its last whole word that fits, with \"...\") while it is still the name the old words gave, also the plain 24 character cut of FlatCraft 0.1; a name the person gave stays. A new font that is a single-line pen font switches draw to centre_line unless draw is given. Values equal to the text's own change nothing and record no undo step. A projection of a text (see object.project) keeps its own draw: draw given for the projection changes only the projection, and every other setting changes its original (and so the projection too). Refused: an object that is not a text (\"{id} is not a text\"), more than 2000 characters (\"A text holds at most 2000 characters.\"), a size_mm outside 1 to 500 (\"A text's size must stay between 1 and 500 mm.\"), other values out of range, a new font that is not installed (\"No installed font is called {name}. fonts.list names the fonts on this computer.\"), any change but size_mm alone while the text's font is not installed on this computer (\"This text uses <family> <style>, which is not installed on this computer. It still cuts, moves and resizes as it is. To change its words or other settings, install the font, or pick another font for it.\"; a new font that is installed is the way out: it sets the saved words in that font; size_mm alone scales the saved outlines, and the letter spacing with them, as object.scale does) and a font while FlatCraft is still looking for the fonts on this computer (\"FlatCraft is still looking for the fonts on this computer. Try again in a moment.\": try again). With coalesce_key, a run of object.text, object.set_text and object.delete on this one text (or object.set_text on these same ids) with the same key joins one undo step. Returns {id, missing_chars: [character], wide_letters}, plus note for outline in a single-line font, as object.text does; with ids, {texts: [that, per text]}.",
);

// ---------------------------------------------------------------- object.text_to_paths

fn run_text_to_paths(s: &mut Session, p: IdsParams, _: Origin) -> Result<Value, CommandError> {
    let given = resolve_ids(s, &p.ids)?;
    let doc = &mut s.doc_mut().document;
    // Drawings among them (a selection or a group may hold some) are
    // passed by; only when there is no text, handwriting or basic shape at
    // all is it refused.
    let texts: Vec<ObjectId> = given
        .iter()
        .copied()
        .filter(|id| {
            doc.get(*id).is_some_and(|o| {
                o.text.is_some() || o.handwriting.is_some() || o.basic_shape.is_some()
            })
        })
        .collect();
    if given
        .iter()
        .all(|id| doc.get(*id).is_some_and(|o| o.bridge.is_some()))
    {
        return Err(CommandError::Refused(super::bridge::NO_CUT.into()));
    }
    if texts.is_empty() {
        // Named by an id the caller gave (a group's own id, not one of
        // its objects), else by the first selected object.
        let first = p
            .ids
            .first()
            .copied()
            .or_else(|| given.first().map(|id| id.0));
        let first = first.unwrap_or_default();
        return Err(CommandError::InvalidParams(
            NOT_A_TEXT_OR_SHAPE.replace("{id}", &first.to_string()),
        ));
    }
    // A projection would take its original's text or shape back at once.
    if texts
        .iter()
        .any(|id| doc.get(*id).is_some_and(|o| o.projection.is_some()))
    {
        return Err(CommandError::Refused(crate::projection::TO_PATHS.into()));
    }
    for id in &texts {
        let o = object_mut(doc, *id)?;
        // Nothing is shaped: the geometry, its place and the cut options
        // stay, so it cuts the same lines. Its paths stay cut once along
        // their middle (strokes centre_line), now as a plain choice that
        // object.set_cut_options can change.
        o.text = None;
        o.handwriting = None;
        // The source of a basic shape is its path on a page; an open
        // anchors a plain object by that page, so the frame becomes it
        // (a line's page is as high as its stroke). The place stays.
        if let Some(shape) = o.basic_shape.take() {
            o.frame = crate::basic_shape::page(&shape);
        }
        // Its colour is the one its source draws it in from now on.
        crate::offset::object::take_black(o);
        // Its lines are named by key from now on, as in any drawing.
        crate::line_styles::index_to_ring(o);
        // Its linked copies stay what they are.
        o.link_group = None;
        let Source::Svg { name, .. } = &mut o.source else {
            return Err(CommandError::Failed(format!(
                "internal: the object {} has no SVG source",
                id.0
            )));
        };
        *name = format!("{}.svg", o.name);
    }
    // Its projections name the same lines by key too.
    for o in &mut doc.objects {
        if o.projection.is_some_and(|p| texts.contains(&p.source)) {
            crate::line_styles::index_to_ring(o);
        }
    }
    Ok(json!({ "ids": ids_json(&texts) }))
}

command!(
    ObjectTextToPaths,
    id: "object.text_to_paths",
    title: "Convert to paths",
    mutates: true,
    params: IdsParams,
    run: run_text_to_paths,
    description: "Makes text objects (see object.text), handwriting (see object.handwriting) and basic shapes (see object.add_basic_shape) plain SVG objects, in one undo step (the window's Convert to paths): each keeps its geometry, place, size and cut options, so it cuts the same lines as before, but its words, font and settings (a handwriting's words, size, spacing, align and neatness, a shape's width, height, corners, sides, points or depth) can no longer change. Its source keeps the letters' outlines, the strokes of the handwriting or the shape's path and is named \"<name>.svg\". From then on it is an object like any imported drawing: the shape commands (object.shapes, shape.*) and object.break_apart work on it, a resize changes its scale, and object.set_cut_options can change its strokes and line mode (a text's paths stay cut once along their middle, strokes centre_line, and a line stays in all_lines with strokes centre_line, until that changes). Nothing is shaped, so the font need not be installed and FlatCraft need not have found the fonts of this computer yet. ids: objects or groups (a group stands for every object in it); an empty list means the current selection. Objects that are no text, handwriting or basic shape are passed by; refused with \"{id} is not a text, handwriting or a shape\" when none of them is one. A linked copy (see object.copies) leaves its set of linked copies: the others stay texts, handwriting or shapes and stay linked to each other. A projection (see object.project) follows its original's shape, so one among them is refused with \"A projection follows its original's shape, so it cannot be converted to paths. Convert the original, or detach the projection from it first.\". A text or shape in an Auto-copy group (see group.auto_copy) is refused with \"The copies of an Auto-copy group stay linked. Turn it into a normal group or ungroup it first to unlink them.\". Returns {ids: [the objects converted]}.",
);

// ---------------------------------------------------------------- fonts.list

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FontsListParams {
    /// Only the families whose name holds this, case ignored, such as "plex" or "mono".
    pub query: Option<String>,
    /// Only the styles found to be single-line pen fonts so far. Default false.
    pub single_line_only: Option<bool>,
}

fn run_fonts_list(s: &mut Session, p: FontsListParams, _: Origin) -> Result<Value, CommandError> {
    let lib = s.fonts();
    let scan = s.font_scan();
    // Asked before anything is read: a scan that ends meanwhile must not mark
    // what was read before its end as complete.
    let loading = lib.state() == LoadState::Loading || !scan.is_done();
    let query = p.query.as_deref().map(str::to_lowercase);
    let only = p.single_line_only.unwrap_or(false);
    let mut families = Vec::new();
    for family in lib.families_now().iter() {
        if query
            .as_deref()
            .is_some_and(|q| !family.name.to_lowercase().contains(q))
        {
            continue;
        }
        let styles: Vec<Value> = family
            .styles
            .iter()
            .filter_map(|style| {
                let single_line = scan.single_line(&style.id);
                (!only || single_line == Some(true)).then(|| {
                    json!({
                        "style": style.id.style,
                        "postscript_name": style.id.postscript_name,
                        "weight": style.id.weight,
                        "italic": style.id.italic,
                        "single_line": single_line,
                    })
                })
            })
            .collect();
        if !styles.is_empty() {
            families.push(json!({ "family": family.name, "styles": styles }));
        }
    }
    let (done, of) = scan.progress();
    Ok(json!({
        "families": families,
        "loading": loading,
        "scan": { "done": done, "of": of },
    }))
}

command!(
    FontsList,
    id: "fonts.list",
    title: "Fonts",
    mutates: false,
    params: FontsListParams,
    run: run_fonts_list,
    description: "Lists the fonts a text can be set in: the fonts installed on this computer and the IBM Plex Sans faces FlatCraft ships, by family, sorted by name. Never waits: while FlatCraft is still looking for the fonts on this computer, or still checking which of them are single-line pen fonts, it lists what it has with loading true; call it again a moment later for the rest. Parameters: query (only families whose name holds it, case ignored) and single_line_only (only the styles found to be single-line pen fonts so far: fonts whose letters are single strokes, made for pens and engraving, found by the shape of their letters; a text in one starts on draw centre_line). Returns {families: [{family, styles: [{style, postscript_name, weight, italic, single_line: true, false or null (not checked yet)}]}], loading, scan: {done, of} (how many styles are checked for single strokes, of how many; 0 of 0 while the fonts are still loading)}. Give object.text and object.set_text a font as {postscript_name} or {family, style} from this list.",
);

// ---------------------------------------------------------------- document.state

pub(crate) fn chars_json(chars: &[char]) -> Value {
    chars
        .iter()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .into()
}

/// The `text` block of a text in `document.state`. `font_installed` is
/// null while the fonts of this computer are still loading.
pub(crate) fn text_json(t: &Text, fonts: &FontLibrary) -> Value {
    // Only whether it is there: no face is loaded for a description.
    let installed = fonts.has(&t.font).map_or(Value::Null, Value::from);
    json!({
        "text": t.string,
        "font": {
            "family": t.font.family,
            "style": t.font.style,
            "postscript_name": t.font.postscript_name,
        },
        "font_installed": installed,
        "size_mm": t.size_mm,
        "letter_spacing_mm": t.letter_spacing_mm,
        "line_spacing": t.line_spacing,
        "align": t.align,
        "draw": t.draw,
        "join_letters": t.join_letters,
        "trim_branches": t.trim,
        "missing_chars": chars_json(&t.missing_chars),
        "wide_letters": t.wide_letters,
        "single_line": t.single_line,
    })
}

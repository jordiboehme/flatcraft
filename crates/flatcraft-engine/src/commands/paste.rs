//! `object.paste_data`: bytes another app copied (or an agent has) become
//! a new object, as an import of a file does, placed where the person
//! pasted. Nothing here reads the system clipboard: the window reads it
//! and gives the bytes.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flatcraft_core::document::ObjectId;
use flatcraft_core::text::{self as core_text, Draw, Text};
use flatcraft_import::text::layout::cap_units;
use flatcraft_import::text::library::{Face, FontLibrary};
use kurbo::Point;
use serde::Deserialize;
use serde_json::{Value, json};

use super::clipboard::TOO_FAR;
use super::import::{ImportPlace, add_colours, import_beside, import_only_issues};
use super::object::{Anchor, Bytes, add_pdf, add_raster, add_svg, bounds_json, report_of};
use super::text::{chars_json, check_text, empty_object, find_face};
use super::{arrange_bounds, check_node, command, knife_of, object_mut, translate, used_area};
use crate::auto_group::copies::ONLY_OWN;
use crate::offset::num;
use crate::paste::rich::FontFacts;
use crate::paste::words::{DEFAULT_PT, match_face, pasted_words, size_mm_of};
use crate::report::{Issue, missing_font_issue, mm};
use crate::session::{CommandError, Origin, Session};
use crate::text::{self, EMPTY_WORDS, NO_GLYPHS, TextDefaults, font_name, snap_size, snap_spacing};

/// The refusal of `data` that is not base64 for a kind that takes bytes.
pub const BAD_BASE64: &str = "data must be base64 for svg, pdf and image.";

/// The refusal of pasted bytes over the size limit of a source file.
pub const TOO_BIG: &str = "The pasted data is larger than 50 MB.";

/// The refusal of a pasted picture over [`MAX_PICTURE_BYTES`].
pub const PICTURE_TOO_BIG: &str = "The pasted picture is larger than 512 MB.";

/// The most bytes a pasted picture may have as it came: a picture is
/// stored as PNG, so only that PNG must fit the 50 MB of a source file
/// (an uncompressed TIFF of a photo is far larger than its PNG). Its
/// pixels are limited when it is read.
pub const MAX_PICTURE_BYTES: u64 = flatcraft_import::raster::MAX_ALLOC_BYTES;

/// The warning of pasted words that were cut to the text limit.
const WORDS_CUT: &str =
    "FlatCraft took the first 2000 characters. A cutting mat is no place for a novel.";

/// The family a pasted text is set in when its own font is not installed.
const FALLBACK_FAMILY: &str = "IBM Plex Sans";

/// What the pasted data is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PasteKind {
    /// An SVG document.
    Svg,
    /// A PDF document; its first page is used.
    Pdf,
    /// A picture (PNG, JPEG, TIFF, WebP or GIF), traced.
    Image,
    /// Words, set as a text object.
    Text,
}

/// Which point of the pasted block's box lands on `at_mm`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PasteAnchor {
    /// The centre of the box.
    #[default]
    Centre,
    /// The top-left corner of the box.
    TopLeft,
}

impl PasteAnchor {
    /// The point of `r` that lands on `at_mm`.
    pub(crate) fn point(self, r: kurbo::Rect) -> Point {
        match self {
            PasteAnchor::Centre => Anchor::Center.point(r),
            PasteAnchor::TopLeft => Anchor::TopLeft.point(r),
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasteDataParams {
    /// What data holds: svg, pdf, image or text.
    pub kind: PasteKind,
    /// The bytes as base64 for svg, pdf and image; the plain words for text.
    pub data: String,
    /// Only for text: the font of the copied words (family, size_pt, bold, italic, mixed). Leave out for the default font and size.
    pub font: Option<FontFacts>,
    /// Only for text: true ignores font and sets the words in the default font and size (default false).
    #[serde(default)]
    pub plain: bool,
    /// The point [x, y] in mm (origin the 0,0 of the grid printed on the mat, y down) where anchor of the new object's box lands. Leave out to place svg and pdf as object.import does, and to centre image and text on the cutting area.
    #[schemars(inner(range(min = -1000000, max = 1000000)))]
    pub at_mm: Option<[f64; 2]>,
    /// Which point of the box lands on at_mm: centre (default) or top_left.
    #[serde(default)]
    pub anchor: PasteAnchor,
    /// The group the new object joins; leave out (or null) for the top level.
    pub group_id: Option<u64>,
    /// Where the new object goes after that: as_in_file (default, at at_mm) or beside (moved to the free spot nearest to it, clear of the design).
    #[serde(default)]
    pub place: ImportPlace,
}

/// The bytes of `data`, decoded from base64 and checked against `max`;
/// more is refused with `too_big`.
fn bytes_of(data: &str, max: u64, too_big: &str) -> Result<Vec<u8>, CommandError> {
    let too_big = || CommandError::InvalidParams(too_big.into());
    // Base64 holds 3 bytes in 4 characters: refuse before decoding what
    // can only be too big.
    if (data.len() as u64 / 4).saturating_mul(3) > max + 2 {
        return Err(too_big());
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| CommandError::InvalidParams(BAD_BASE64.into()))?;
    if bytes.len() as u64 > max {
        return Err(too_big());
    }
    Ok(bytes)
}

/// The pasted picture `bytes` as the PNG FlatCraft stores, and its dpi.
/// A PNG over `max` bytes is refused with [`TOO_BIG`]: a project could
/// not open such a source again.
fn picture_png(bytes: &[u8], max: u64) -> Result<crate::memo::Png, CommandError> {
    let png = crate::memo::pasted_png(bytes).map_err(|e| Bytes::Pasted.error(e))?;
    if png.0.len() as u64 > max {
        return Err(CommandError::InvalidParams(TOO_BIG.into()));
    }
    Ok(png)
}

/// Moves object `id` so that `anchor` of its box lands on `at`. Refused
/// with [`TOO_FAR`] when it would land too far from the mat.
fn place_block(
    s: &mut Session,
    id: ObjectId,
    at: Point,
    anchor: PasteAnchor,
) -> Result<(), CommandError> {
    let knife = knife_of(s);
    let o = object_mut(&mut s.doc_mut().document, id)?;
    if let Some(b) = arrange_bounds(o, knife) {
        translate(o, at - anchor.point(b));
    }
    if o.placement_is_valid() {
        Ok(())
    } else {
        Err(CommandError::Refused(TOO_FAR.into()))
    }
}

/// Moves object `id` so that the 0,0 of the page it came from lands on
/// `at`: the shapes of a FlatCraft copy go back exactly where they were.
/// Refused with [`TOO_FAR`] when it would land too far from the mat.
fn place_page(s: &mut Session, id: ObjectId, at: Point) -> Result<(), CommandError> {
    let o = object_mut(&mut s.doc_mut().document, id)?;
    let now = o.transform.affine(o.local_bounds) * Point::ORIGIN;
    translate(o, at - now);
    if o.placement_is_valid() {
        Ok(())
    } else {
        Err(CommandError::Refused(TOO_FAR.into()))
    }
}

/// Puts object `id` into group `g`, with the checks of `object.paste`.
fn join_group(s: &mut Session, id: ObjectId, g: ObjectId) -> Result<(), CommandError> {
    let doc = &mut s.doc_mut().document;
    check_node(doc, g)?;
    if doc.group_node(g).is_none() {
        return Err(CommandError::InvalidParams(format!(
            "{} is an object, not a group",
            g.0
        )));
    }
    let tree = doc.tree();
    if tree.is_auto_copy(g) || tree.auto_copy_of(g).is_some() {
        return Err(CommandError::Refused(ONLY_OWN.into()));
    }
    doc.set_parent(id, Some(g));
    doc.normalize_groups();
    Ok(())
}

/// The face and size of a pasted text, and the family it asked for when
/// that is not installed.
struct PastedFont {
    face: Face,
    size_mm: f64,
    missing: Option<String>,
}

/// The face and size for a pasted text: the built-in default font and
/// size without `facts`; else the installed face the facts name (IBM Plex
/// Sans when there is none) at their true size, clamped to the text sizes.
/// Waits for the fonts of this computer when there are facts: this runs
/// off the session lock. The clamp and the mixed-fonts hint are added to
/// `warnings`.
fn pasted_font(
    lib: &FontLibrary,
    facts: Option<&FontFacts>,
    warnings: &mut Vec<String>,
) -> Result<PastedFont, CommandError> {
    let Some(f) = facts else {
        let d = TextDefaults::default();
        return Ok(PastedFont {
            face: find_face(lib, &d.font, &font_name(&d.font))?,
            size_mm: d.size_mm,
            missing: None,
        });
    };
    let families = lib.families();
    let (id, missing) = match match_face(&families, &f.family, f.bold, f.italic) {
        Some(id) => (id, None),
        None => (
            match_face(&families, FALLBACK_FAMILY, f.bold, f.italic)
                .unwrap_or_else(FontLibrary::default_font),
            Some(f.family.clone()),
        ),
    };
    let face = find_face(lib, &id, &font_name(&id))?;
    // A size of 0 or below names no size.
    let pt = f.size_pt.filter(|pt| *pt > 0.0).unwrap_or(DEFAULT_PT);
    let em = f64::from(face.font.units_per_em());
    let wanted = size_mm_of(pt, cap_units(&face) / em);
    let range = core_text::SIZE_MM;
    let size_mm = snap_size(wanted.clamp(*range.start(), *range.end()));
    if !range.contains(&snap_size(wanted)) {
        warnings.push(format!(
            "The copied text is {} pt, so its capitals would be {} tall. FlatCraft text is 1 to 500 mm, so it is {} now.",
            num(pt),
            mm(wanted),
            mm(size_mm)
        ));
    }
    if f.mixed {
        warnings.push(format!(
            "Some parts of the copied text used other fonts. FlatCraft set it all in {}.",
            font_name(&face.id)
        ));
    }
    Ok(PastedFont {
        face,
        size_mm,
        missing,
    })
}

/// A pasted object: its name, its id and import reply, and the issues
/// only the paste could find.
type Pasted = (String, (ObjectId, Value), Vec<Issue>);

/// Adds the words `data` as a text object at 0,0: in the font `facts`
/// name, or the default font and size without them. The other settings
/// are those of the session's next text, which stays as it was. Returns
/// its name, id, the import reply and the issue of a missing font.
fn add_text(
    s: &mut Session,
    data: &str,
    facts: Option<&FontFacts>,
) -> Result<Pasted, CommandError> {
    let (words, cut) = pasted_words(data);
    if words.trim().is_empty() {
        return Err(CommandError::InvalidParams(EMPTY_WORDS.into()));
    }
    let mut warnings = Vec::new();
    if cut {
        warnings.push(WORDS_CUT.to_string());
    }
    let font = pasted_font(&s.fonts(), facts, &mut warnings)?;
    let face = font.face;
    let size_mm = font.size_mm;
    let d = s.text_defaults();
    // The last text's spacing may be wider than this text is tall.
    let spacing = d.letter_spacing_mm.clamp(-size_mm, size_mm);
    let t = Text {
        letter_spacing_mm: snap_spacing(spacing, size_mm),
        line_spacing: d.line_spacing,
        align: d.align,
        // A single-line pen font starts on Centre line, as in object.text.
        draw: if text::face_is_single_line(&face) {
            Draw::CentreLine
        } else {
            d.draw
        },
        join_letters: d.join_letters,
        trim: d.trim,
        ..core_text::new_text(words, face.id.clone(), size_mm)
    };
    check_text(&t)?;
    let name = core_text::auto_name(&t.string);
    let mut o = empty_object(ObjectId(0), name.clone(), Point::ZERO);
    let built = text::build(&mut o, t, &face).map_err(CommandError::Failed)?;
    if !built.has_paths {
        return Err(CommandError::Refused(
            NO_GLYPHS.replace("{font}", &font_name(&face.id)),
        ));
    }
    let doc = &mut s.doc_mut().document;
    let id = doc.take_id();
    o.id = id;
    doc.objects.push(o);
    let mut out = json!({
        "id": id.0,
        "warnings": warnings,
        "wide_letters": built.wide_letters,
    });
    if !built.missing_chars.is_empty() {
        out["missing_chars"] = chars_json(&built.missing_chars);
    }
    let issues = font
        .missing
        .map(|family| vec![missing_font_issue(id, &family)])
        .unwrap_or_default();
    Ok((name, (id, out), issues))
}

fn run_paste_data(s: &mut Session, p: PasteDataParams, _: Origin) -> Result<Value, CommandError> {
    let at = match p.at_mm {
        Some([x, y]) if x.is_finite() && y.is_finite() => Some(Point::new(x, y)),
        Some(_) => {
            return Err(CommandError::InvalidParams(
                "at_mm must be two numbers".into(),
            ));
        }
        None => None,
    };
    // Where a FlatCraft copy's shapes stood on the mat.
    let mut origin = None;
    let source_max = flatcraft_core::limits::MAX_SOURCE_BYTES;
    let (name, added, pasted_issues) = match p.kind {
        PasteKind::Svg => {
            let name = "Pasted SVG";
            let bytes = bytes_of(&p.data, source_max, TOO_BIG)?;
            origin = crate::paste::out::origin_of(&bytes);
            (
                name.to_string(),
                add_svg(
                    s,
                    name.into(),
                    "pasted.svg".into(),
                    bytes.into(),
                    Bytes::Pasted,
                )?,
                Vec::new(),
            )
        }
        PasteKind::Pdf => {
            let name = "Pasted PDF";
            let bytes = bytes_of(&p.data, source_max, TOO_BIG)?;
            (
                name.to_string(),
                add_pdf(
                    s,
                    name.into(),
                    "pasted.pdf".into(),
                    bytes.into(),
                    Bytes::Pasted,
                )?,
                Vec::new(),
            )
        }
        PasteKind::Image => {
            let name = "Pasted picture";
            let bytes = bytes_of(&p.data, MAX_PICTURE_BYTES, PICTURE_TOO_BIG)?;
            let png = picture_png(&bytes, source_max)?;
            (
                name.to_string(),
                add_raster(
                    s,
                    name.into(),
                    "pasted.png".into(),
                    png.0.clone(),
                    Bytes::Pasted,
                )?,
                Vec::new(),
            )
        }
        PasteKind::Text => {
            let facts = if p.plain { None } else { p.font.as_ref() };
            add_text(s, &p.data, facts)?
        }
    };
    let (id, mut out) = added;
    object_mut(&mut s.doc_mut().document, id)?.link = None;
    crate::steps::place_new(&mut s.doc_mut().document, &[id]);
    // Without at_mm an SVG or PDF stays where the import put it (its
    // place on its page, moved into the cutting area when it lies
    // outside), a FlatCraft copy goes back where it was, and a picture or
    // a text is centred on the cutting area.
    let target = match (at, p.kind) {
        (Some(at), _) => Some((at, p.anchor)),
        (None, PasteKind::Svg | PasteKind::Pdf) => None,
        (None, PasteKind::Image | PasteKind::Text) => {
            used_area(s).ok().map(|a| (a.center(), PasteAnchor::Centre))
        }
    };
    if let Some((target, anchor)) = target {
        place_block(s, id, target, anchor)?;
        if at.is_none() {
            super::onto_roll(s, id);
        }
    } else if let (None, Some(origin)) = (at, origin) {
        place_page(s, id, origin)?;
    }
    if let Some(g) = p.group_id {
        join_group(s, id, ObjectId(g))?;
    }
    // What the data had stays; the checks are of the final place.
    let mut found = import_only_issues(&out);
    found.extend(pasted_issues);
    out["report"] = report_of(s, &[id], found).to_json();
    out["bounds_mm"] = bounds_json(s, id);
    out["name"] = name.into();
    if p.place == ImportPlace::Beside {
        import_beside(s, &mut out)?;
    }
    add_colours(s, &mut out);
    let st = s.doc_mut();
    st.selection.clear();
    st.selection.insert(id);
    Ok(super::landed(s, out))
}

command!(
    ObjectPasteData,
    id: "object.paste_data",
    title: "Paste data",
    mutates: true,
    params: PasteDataParams,
    run: run_paste_data,
    description: "Pastes data another app copied as a new object in the active document, in one undo step, and selects it. Agents never read the system clipboard; this takes bytes the agent has. kind says what data holds: svg (an SVG document), pdf (a PDF; its first page is used, as object.import does), image (a picture: PNG, JPEG, TIFF, WebP or GIF, traced with the default trace settings as object.import traces it) or text (words for a text object). data is base64 (standard alphabet, with padding) for svg, pdf and image, and the plain words for text; data that is not base64 is refused with \"data must be base64 for svg, pdf and image.\", an svg or pdf of more than 50 MB with \"The pasted data is larger than 50 MB.\", and an image of more than 512 MB with \"The pasted picture is larger than 512 MB.\" (an image is stored as PNG, and a PNG of more than 50 MB is refused with \"The pasted data is larger than 50 MB.\"). Data that cannot be read fails with a text about the pasted data, never about a file. font and plain are only for text: font is the font of the copied words {family, size_pt, bold, italic, mixed}, plain true ignores it. Text: line breaks are kept, a Windows or old Mac line end becomes a line break and a tab a space, blank lines at the start and the end are dropped, and blank words are refused with \"Type at least one character.\"; of more than 2000 characters the first 2000 are taken, with the warning \"FlatCraft took the first 2000 characters. A cutting mat is no place for a novel.\" Without font, or with plain true, the words are set in IBM Plex Sans SemiBold at 10 mm. With font, FlatCraft waits until it knows the fonts of this computer (it never refuses because it is still looking), then takes the installed family of that name (case ignored), else the face of that PostScript name; bold and italic pick the style in the family. A font that is not installed is replaced by IBM Plex Sans, and the report gets a missing_font issue naming the asked font. size_pt (default 12, also for a size_pt of 0 or below) is set at true size: the height of a capital is size_pt x 25.4 / 72 x the font's cap height per em, in mm; outside 1 to 500 mm it is clamped, with a warning (\"The copied text is {pt} pt, so its capitals would be {mm} mm tall. FlatCraft text is 1 to 500 mm, so it is {clamped} mm now.\"). mixed true adds the warning \"Some parts of the copied text used other fonts. FlatCraft set it all in {family} {style}.\" Letter spacing, line spacing, align, draw, join_letters and trim_branches are those object.text would use next (the letter spacing kept within the size); a pasted text does not change them. A text whose font has no letter for any of its characters is refused with \"None of these characters is in {family} {style}.\"; the reply lists the characters it has no letter for in missing_chars (only when there are some), and for a text has wide_letters (letters too bold for a centre line, drawn around their edge). The text is named after its first line. The object lands at true size. With at_mm [x, y] (mm, origin the 0,0 of the grid printed on the mat, y down) its box lands there, with anchor centre (default: the centre of the box) or top_left (the top-left corner of the box), and a page position in the data (an SVG's or PDF's place on its page) is ignored. Without at_mm, an svg or pdf lands as object.import places a file: at its place on its page, moved to the top-left of the cutting area only when its shapes lie outside it; an SVG that FlatCraft copied carries data-flatcraft-origin-mm=\"x y\" on its root (where its page's 0,0 stood on the mat, mm), and its page's 0,0 lands on that point, so the shapes land exactly where they were; an image or text is centred on the centre of the cutting area. A paste that would land more than 1 km from the mat is refused and adds nothing. A picture keeps the dpi written in it when that is at least 10 dpi; a picture without a dpi, or with a smaller one, is 96 dpi (the screen size most apps copy at). Pictures are stored as PNG with that dpi written in, so object.retrace keeps the size; SVG and PDF are stored as they are. The object is named \"Pasted SVG\", \"Pasted PDF\" or \"Pasted picture\" (a text by its first line) and is not linked to a file, so object.reload does not apply to it; object.relink gives a pasted SVG, PDF or picture a link to a file of the same kind (a text has no file). group_id puts it into that group (default: the top level); into an Auto-arrange group, the group then arranges it. Pasting into an Auto-copy group is refused with \"An Auto-copy group only holds copies of its own object.\" place: as_in_file (default) keeps it at at_mm; beside then moves it to the free spot of the cutting area nearest to where it landed, as object.import does with place beside (placed_beside true, or false with the no-room line in warnings). Returns what object.import returns for one file {id, bounds_mm: {x0,y0,x1,y1}, warnings: [text], report: {shapes, issues: [issue]}, and for a picture dropped_small, despeckled, threshold_used and size_mm}, plus name (the new object's name); bounds_mm and the report are of the place it landed. With more than one colour the reply also has colours ([{name, colour (#RRGGBB, or null for gradients and patterns), shapes}]) and colour_steps (how many steps object.split_by_colour would use). The result also has doc_id and document_name (null for a document never saved): the document it landed in.",
);

#[cfg(test)]
mod tests {
    use super::*;

    const DOT_TIFF: &[u8] =
        include_bytes!("../../../flatcraft-import/tests/fixtures/dot_200dpi.tif");

    /// A picture is measured by the PNG FlatCraft stores, not by the
    /// bytes it came as: data over the limit of a source file is taken up
    /// to its own limit.
    #[test]
    fn a_picture_may_come_larger_than_a_source_file() {
        let max = flatcraft_core::limits::MAX_SOURCE_BYTES;
        let data = crate::paste::data_param(&vec![0u8; 3000]);
        assert!(bytes_of(&data, 3000, TOO_BIG).is_ok());
        match bytes_of(&data, 2999, PICTURE_TOO_BIG) {
            Err(CommandError::InvalidParams(m)) => assert_eq!(m, PICTURE_TOO_BIG),
            other => panic!("{other:?}"),
        }
        assert!(MAX_PICTURE_BYTES > max);
        // A TIFF stays a TIFF in the params; only its PNG must fit.
        let png = picture_png(DOT_TIFF, max).unwrap();
        assert!(flatcraft_import::dpi::read_dpi(&png.0).is_some());
    }

    /// Pasted data that cannot be read says so without naming a file.
    #[test]
    fn a_picture_that_cannot_be_read_names_no_file() {
        let e = picture_png(b"not a picture", 1000).unwrap_err().to_string();
        assert!(e.contains("The pasted data could not be read"), "{e}");
        assert!(!e.to_lowercase().contains("file"), "{e}");
    }

    /// A picture whose stored PNG is over the limit is refused like data
    /// over the limit, so a saved project always opens again.
    #[test]
    fn a_stored_png_over_the_limit_is_refused() {
        let (png, _) = flatcraft_import::raster::pasted_png(DOT_TIFF).unwrap();
        let len = png.len() as u64;
        assert!(picture_png(DOT_TIFF, len).is_ok());
        match picture_png(DOT_TIFF, len - 1) {
            Err(CommandError::InvalidParams(m)) => assert_eq!(m, TOO_BIG),
            other => panic!("{other:?}"),
        }
    }
}

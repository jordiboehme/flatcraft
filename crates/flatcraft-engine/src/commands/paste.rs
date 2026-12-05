//! `object.paste_data`: bytes another app copied (or an agent has) become
//! a new object, as an import of a file does, placed where the person
//! pasted. Nothing here reads the system clipboard: the window reads it
//! and gives the bytes.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flatcraft_core::document::ObjectId;
use kurbo::Point;
use serde::Deserialize;
use serde_json::Value;

use super::clipboard::TOO_FAR;
use super::object::{
    Anchor, ImportPlace, add_pdf, add_raster, add_svg, bounds_json, import_beside, import_error,
    import_only_issues, report_of,
};
use super::{arrange_bounds, check_node, command, cutting_area, knife_of, object_mut, translate};
use crate::auto_group::copies::ONLY_OWN;
use crate::paste::rich::FontFacts;
use crate::session::{CommandError, Origin, Session};

/// The refusal of `data` that is not base64 for a kind that takes bytes.
pub const BAD_BASE64: &str = "data must be base64 for svg, pdf and image.";

/// The refusal of pasted bytes over the size limit of a source file.
pub const TOO_BIG: &str = "The pasted data is larger than 50 MB.";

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
    fn point(self, r: kurbo::Rect) -> Point {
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
    /// The point [x, y] in mm (origin the 0,0 of the grid printed on the mat, y down) where anchor of the new object's box lands. Leave out to centre it on the cutting area.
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

/// The bytes of `data`, decoded from base64 and checked against the size
/// limit of a source file.
fn bytes_of(data: &str) -> Result<Vec<u8>, CommandError> {
    let max = flatcraft_core::limits::MAX_SOURCE_BYTES;
    let too_big = || CommandError::InvalidParams(TOO_BIG.into());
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
    let png = crate::memo::pasted_png(bytes).map_err(import_error)?;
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
    let (name, added) = match p.kind {
        PasteKind::Svg => {
            let name = "Pasted SVG";
            let bytes = bytes_of(&p.data)?;
            (
                name,
                add_svg(s, name.into(), "pasted.svg".into(), bytes.into())?,
            )
        }
        PasteKind::Pdf => {
            let name = "Pasted PDF";
            let bytes = bytes_of(&p.data)?;
            (
                name,
                add_pdf(s, name.into(), "pasted.pdf".into(), bytes.into())?,
            )
        }
        PasteKind::Image => {
            let name = "Pasted picture";
            let bytes = bytes_of(&p.data)?;
            let png = picture_png(&bytes, flatcraft_core::limits::MAX_SOURCE_BYTES)?;
            (
                name,
                add_raster(s, name.into(), "pasted.png".into(), png.0.clone())?,
            )
        }
        PasteKind::Text => {
            return Err(CommandError::InvalidParams(
                "kind text cannot be pasted yet".into(),
            ));
        }
    };
    let (id, mut out) = added;
    object_mut(&mut s.doc_mut().document, id)?.link = None;
    let target = at.or_else(|| cutting_area(s).ok().map(|a| a.center()));
    if let Some(target) = target {
        // Without at_mm the block is centred on the cutting area.
        let anchor = if at.is_some() {
            p.anchor
        } else {
            PasteAnchor::Centre
        };
        place_block(s, id, target, anchor)?;
    }
    if let Some(g) = p.group_id {
        join_group(s, id, ObjectId(g))?;
    }
    // What the data had stays; the checks are of the final place.
    let found = import_only_issues(&out);
    out["report"] = report_of(s, &[id], found).to_json();
    out["bounds_mm"] = bounds_json(s, id);
    out["name"] = name.into();
    if p.place == ImportPlace::Beside {
        import_beside(s, &mut out)?;
    }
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
    description: "Pastes data another app copied as a new object in the active document, in one undo step, and selects it. Agents never read the system clipboard; this takes bytes the agent has. kind says what data holds: svg (an SVG document), pdf (a PDF; its first page is used, as object.import does), image (a picture: PNG, JPEG, TIFF, WebP or GIF, traced with the default trace settings as object.import traces it) or text (words for a text object). data is base64 (standard alphabet, with padding) for svg, pdf and image, and the plain words for text; data that is not base64 is refused with \"data must be base64 for svg, pdf and image.\" and more than 50 MB of bytes with \"The pasted data is larger than 50 MB.\" font and plain are only for text: font is the font of the copied words {family, size_pt, bold, italic, mixed}, plain true ignores it. The object lands at true size, and a page position in the data (an SVG's or PDF's place on its page) is ignored: at_mm [x, y] (mm, origin the 0,0 of the grid printed on the mat, y down) is where its box lands, with anchor centre (default: the centre of the box) or top_left (the top-left corner of the box). Without at_mm the box is centred on the centre of the cutting area. A paste that would land more than 1 km from the mat is refused and adds nothing. A picture keeps the dpi written in it when that is at least 10 dpi; a picture without a dpi, or with a smaller one, is 96 dpi (the screen size most apps copy at). Pictures are stored as PNG with that dpi written in, so object.retrace keeps the size; SVG and PDF are stored as they are. The object is named \"Pasted SVG\", \"Pasted PDF\" or \"Pasted picture\" and is not linked to a file, so object.reload does not apply to it; object.relink gives it a link to a file of the same kind. group_id puts it into that group (default: the top level); into an Auto-arrange group, the group then arranges it. Pasting into an Auto-copy group is refused with \"An Auto-copy group only holds copies of its own object.\" place: as_in_file (default) keeps it at at_mm; beside then moves it to the free spot of the cutting area nearest to where it landed, as object.import does with place beside (placed_beside true, or false with the no-room line in warnings). Returns what object.import returns for one file {id, bounds_mm: {x0,y0,x1,y1}, warnings: [text], report: {shapes, issues: [issue]}, and for a picture dropped_small, despeckled, threshold_used and size_mm}, plus name (the new object's name); bounds_mm and the report are of the place it landed. The result also has doc_id and document_name (null for a document never saved): the document it landed in.",
);

#[cfg(test)]
mod tests {
    use super::*;

    const DOT_TIFF: &[u8] =
        include_bytes!("../../../flatcraft-import/tests/fixtures/dot_200dpi.tif");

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

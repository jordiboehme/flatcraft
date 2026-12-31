//! PDF writer (pdf-writer): one page the size of the mat's grid at 1:1,
//! thin strokes, black without layers, no fill. The content stream draws in millimetres
//! with y down, like the mat: its transform scales mm to points and flips
//! y against the page height, so the mat's 0,0 is the top left of the
//! page. The weed box and weed lines are drawn after the objects. The
//! stream is not compressed.
//!
//! With layers ([`write_coloured`]) each one is drawn in its colour and is an
//! optional content group (ISO 32000-1, 8.11), which viewers that know
//! layers list by name to switch on and off. All are on.

use pdf_writer::types::{LineCapStyle, LineJoinStyle};
use pdf_writer::{Content, Name, Pdf, Rect, Ref, TextStr};

use super::{ExportDoc, ExportLayer, ExportShape};

/// Points per millimetre.
pub const PT_PER_MM: f64 = 72.0 / 25.4;

/// Stroke width, mm.
pub const STROKE_MM: f32 = 0.1;

/// The first object number after those every file has: the layers.
const FIRST_LAYER: i32 = 6;

/// The PDF bytes of `doc`.
pub fn write(doc: &ExportDoc) -> Vec<u8> {
    document((doc.width_mm, doc.height_mm), &[], |c| {
        c.set_stroke_gray(0.0);
        for shape in doc.objects.iter().flat_map(|o| &o.shapes).chain(&doc.weeds) {
            stroke(c, shape);
        }
    })
}

/// The PDF bytes of `layers` on a page of `page_mm`.
pub fn write_coloured(page_mm: (f64, f64), layers: &[ExportLayer]) -> Vec<u8> {
    document(page_mm, layers, |c| {
        for (i, layer) in layers.iter().enumerate() {
            c.begin_marked_content_with_properties(Name(b"OC"))
                .properties_named(Name(resource(i).as_bytes()));
            let [r, g, b] = layer.colour.map(|v| f32::from(v) / 255.0);
            c.set_stroke_rgb(r, g, b);
            for shape in &layer.shapes {
                stroke(c, shape);
            }
            c.end_marked_content();
        }
    })
}

/// The name the page's content calls the layer `i` by.
fn resource(i: usize) -> String {
    format!("L{}", i + 1)
}

/// The whole file: one page of `page_mm` with what `draw` puts on it, in mm
/// with y down, and `layers` as its optional content groups.
fn document(
    page_mm: (f64, f64),
    layers: &[ExportLayer],
    draw: impl FnOnce(&mut Content),
) -> Vec<u8> {
    let catalog = Ref::new(1);
    let tree = Ref::new(2);
    let page = Ref::new(3);
    let content_id = Ref::new(4);
    let info = Ref::new(5);
    let groups: Vec<Ref> = (FIRST_LAYER..).map(Ref::new).take(layers.len()).collect();
    let (w, h) = (
        (page_mm.0 * PT_PER_MM) as f32,
        (page_mm.1 * PT_PER_MM) as f32,
    );

    let mut pdf = Pdf::new();
    {
        let mut c = pdf.catalog(catalog);
        c.pages(tree);
        if !groups.is_empty() {
            let mut all = c.insert(Name(b"OCProperties")).dict();
            all.insert(Name(b"OCGs"))
                .array()
                .items(groups.iter().copied());
            // How they start: each one on, listed in cut order.
            let mut start = all.insert(Name(b"D")).dict();
            start
                .insert(Name(b"Order"))
                .array()
                .items(groups.iter().copied());
        }
    }
    pdf.pages(tree).kids([page]).count(1);
    {
        let mut p = pdf.page(page);
        p.media_box(Rect::new(0.0, 0.0, w, h));
        p.parent(tree);
        p.contents(content_id);
        let mut resources = p.resources();
        if !groups.is_empty() {
            let mut named = resources.insert(Name(b"Properties")).dict();
            for (i, id) in groups.iter().enumerate() {
                named.pair(Name(resource(i).as_bytes()), *id);
            }
        }
    }
    pdf.document_info(info)
        .title(TextStr("FlatCraft cut paths"))
        .producer(TextStr("FlatCraft"));
    for (id, layer) in groups.iter().zip(layers) {
        let mut group = pdf.indirect(*id).dict();
        group.pair(Name(b"Type"), Name(b"OCG"));
        group.pair(Name(b"Name"), TextStr(&layer.name));
    }

    let k = PT_PER_MM as f32;
    let mut c = Content::new();
    c.save_state();
    c.transform([k, 0.0, 0.0, -k, 0.0, h]);
    c.set_line_width(STROKE_MM);
    c.set_line_join(LineJoinStyle::RoundJoin);
    c.set_line_cap(LineCapStyle::RoundCap);
    draw(&mut c);
    c.restore_state();
    pdf.stream(content_id, &c.finish());
    pdf.finish()
}

/// Draws one shape in the colour that is set.
fn stroke(c: &mut Content, shape: &ExportShape) {
    let Some((first, rest)) = shape.points.split_first() else {
        return;
    };
    c.move_to(first.x as f32, first.y as f32);
    for p in rest {
        c.line_to(p.x as f32, p.y as f32);
    }
    if shape.closed {
        c.close_path();
    }
    c.stroke();
}

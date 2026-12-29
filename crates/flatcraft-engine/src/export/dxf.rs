//! DXF writer: ASCII AutoCAD R12 (`AC1009`), millimetres (`$INSUNITS` 4).
//! One layer per object (its name made safe for R12 and unique), declared
//! in the LAYER table; one POLYLINE with VERTEX entities per shape, the
//! closed flag set on rings (the first point is not repeated). The weed
//! box and weed lines go on a layer of their own, `WEED` (made unique
//! when an object already took the name).
//!
//! DXF's y axis points up, the mat's points down: y is flipped against
//! the page height (`y_dxf = height - y`), so the drawing shows the layout
//! the right way round, with the mat's 0,0 at the top left of the page.

use std::fmt::Write;

use flatcraft_core::names::plain_letters;

use super::{ExportDoc, ExportLayer, ExportShape, num};

/// The colour number of a layer in black: white on a dark screen, black on
/// paper.
const BLACK: u8 = 7;

/// Longest layer name R12 takes.
const MAX_LAYER: usize = 31;

/// The DXF text of `doc`.
pub fn write(doc: &ExportDoc) -> String {
    let layers = layer_names(doc);
    let weed_layer = (!doc.weeds.is_empty()).then(|| weed_layer(&layers));
    let shapes: Vec<(&ExportShape, &String)> = doc
        .objects
        .iter()
        .zip(&layers)
        .flat_map(|(o, layer)| o.shapes.iter().map(move |s| (s, layer)))
        .chain(
            weed_layer
                .iter()
                .flat_map(|l| doc.weeds.iter().map(move |s| (s, l))),
        )
        .collect();
    let names: Vec<(&String, u8)> = layers
        .iter()
        .chain(&weed_layer)
        .map(|name| (name, BLACK))
        .collect();
    document((doc.width_mm, doc.height_mm), &names, &shapes)
}

/// The DXF text of `layers` on a page of `page_mm`: one LAYER entry per
/// layer (the name made safe for R12 and unique), its entities on it, all
/// in black: what an export machine writes.
pub fn write_layers(page_mm: (f64, f64), layers: &[ExportLayer]) -> String {
    layered(page_mm, layers, |_| BLACK)
}

/// [`write_layers`] with each layer in its colour, or the closest one that
/// has a number: R12 knows no others.
pub fn write_coloured(page_mm: (f64, f64), layers: &[ExportLayer]) -> String {
    layered(page_mm, layers, |l| {
        flatcraft_import::dxf::closest_number(l.colour)
    })
}

fn layered(
    page_mm: (f64, f64),
    layers: &[ExportLayer],
    number: impl Fn(&ExportLayer) -> u8,
) -> String {
    let names = safe_names(
        layers
            .iter()
            .enumerate()
            .map(|(i, l)| (l.name.as_str(), i as u64 + 1)),
    );
    let shapes: Vec<(&ExportShape, &String)> = layers
        .iter()
        .zip(&names)
        .flat_map(|(l, n)| l.shapes.iter().map(move |s| (s, n)))
        .collect();
    let table: Vec<(&String, u8)> = names.iter().zip(layers.iter().map(number)).collect();
    document(page_mm, &table, &shapes)
}

/// The whole file: `layers` are the LAYER table entries with their colour
/// numbers, `shapes` the entities with their layer, whose colour they take.
fn document(
    page_mm: (f64, f64),
    layers: &[(&String, u8)],
    shapes: &[(&ExportShape, &String)],
) -> String {
    let h = page_mm.1;
    let mut out = Dxf::default();
    out.section("HEADER");
    out.pair(9, "$ACADVER");
    out.pair(1, "AC1009");
    // $INSUNITS came with later DXF versions; R12 readers ignore it and
    // take the numbers as they are. The coordinates are millimetres either
    // way, and newer readers read the unit from here.
    out.pair(9, "$INSUNITS");
    out.pair(70, "4");
    out.pair(9, "$EXTMIN");
    out.point(0.0, 0.0);
    out.pair(9, "$EXTMAX");
    out.point(page_mm.0, page_mm.1);
    out.end_section();

    out.section("TABLES");
    out.pair(0, "TABLE");
    out.pair(2, "LTYPE");
    out.pair(70, "1");
    out.pair(0, "LTYPE");
    out.pair(2, "CONTINUOUS");
    out.pair(70, "0");
    out.pair(3, "Solid line");
    out.pair(72, "65");
    out.pair(73, "0");
    out.pair(40, "0.0");
    out.pair(0, "ENDTAB");
    out.pair(0, "TABLE");
    out.pair(2, "LAYER");
    out.pair(70, &layers.len().to_string());
    for (name, colour) in layers {
        out.pair(0, "LAYER");
        out.pair(2, name);
        out.pair(70, "0");
        out.pair(62, &colour.to_string());
        out.pair(6, "CONTINUOUS");
    }
    out.pair(0, "ENDTAB");
    out.end_section();

    out.section("ENTITIES");
    for (shape, layer) in shapes {
        out.pair(0, "POLYLINE");
        out.pair(8, layer);
        out.pair(66, "1");
        out.point(0.0, 0.0);
        out.pair(70, if shape.closed { "1" } else { "0" });
        for p in &shape.points {
            out.pair(0, "VERTEX");
            out.pair(8, layer);
            out.point(p.x, h - p.y);
        }
        out.pair(0, "SEQEND");
        out.pair(8, layer);
    }
    out.end_section();
    out.pair(0, "EOF");
    out.0
}

#[derive(Default)]
struct Dxf(String);

impl Dxf {
    /// One group: the code right-aligned in three columns, then the value.
    fn pair(&mut self, code: i32, value: &str) {
        let _ = write!(self.0, "{code:>3}\n{value}\n");
    }

    /// A point (codes 10, 20, 30), z = 0.
    fn point(&mut self, x: f64, y: f64) {
        self.pair(10, &num(x));
        self.pair(20, &num(y));
        self.pair(30, "0");
    }

    fn section(&mut self, name: &str) {
        self.pair(0, "SECTION");
        self.pair(2, name);
    }

    fn end_section(&mut self) {
        self.pair(0, "ENDSEC");
    }
}

/// The weed layer's name: `WEED`, or `WEED_2`, `WEED_3` and so on when an
/// object's layer took it.
fn weed_layer(layers: &[String]) -> String {
    let mut name = "WEED".to_string();
    let mut n = 2;
    while layers.contains(&name) {
        name = format!("WEED_{n}");
        n += 1;
    }
    name
}

/// One layer name per object, in order: upper case `A-Z`, `0-9`, `_` and
/// `-` (a letter with a mark becomes plain, "Küche" gives `KUECHE`, and
/// anything else `_`), at most 31 characters, never empty and
/// never twice (a clash gets `_<object id>`).
fn layer_names(doc: &ExportDoc) -> Vec<String> {
    safe_names(doc.objects.iter().map(|o| (o.name.as_str(), o.id.0)))
}

/// The safe, unique names of `(name, id)` entries, as [`layer_names`].
fn safe_names<'a>(entries: impl Iterator<Item = (&'a str, u64)>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (raw, id) in entries {
        let mut name: String = plain_letters(raw)
            .chars()
            .map(|c| {
                let c = c.to_ascii_uppercase();
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(MAX_LAYER)
            .collect();
        if name.is_empty() || name == "0" {
            name = format!("OBJECT_{id}");
        }
        if out.contains(&name) {
            let suffix = format!("_{id}");
            let keep = MAX_LAYER.saturating_sub(suffix.len());
            name = format!("{}{suffix}", name.chars().take(keep).collect::<String>());
            let mut n = 2;
            while out.contains(&name) {
                name = format!("OBJECT_{id}_{n}");
                n += 1;
            }
        }
        out.push(name);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{ExportObject, ExportShape};
    use flatcraft_core::document::ObjectId;
    use kurbo::Point;

    fn object(id: u64, name: &str) -> ExportObject {
        ExportObject {
            id: ObjectId(id),
            name: name.into(),
            shapes: vec![ExportShape {
                points: vec![Point::new(0.0, 0.0), Point::new(10.0, 5.0)],
                closed: false,
            }],
        }
    }

    #[test]
    fn layer_names_are_safe_short_and_unique() {
        let doc = ExportDoc {
            width_mm: 100.0,
            height_mm: 100.0,
            objects: vec![
                object(1, "Star badge"),
                object(2, "star-badge"),
                object(3, "star badge"),
                object(4, ""),
                object(5, &"x".repeat(50)),
                object(6, "Über"),
                object(7, "Gewu\u{308}rzgläser groß Café"),
                object(8, "日本"),
            ],
            weeds: Vec::new(),
        };
        let names = layer_names(&doc);
        assert_eq!(names[0], "STAR_BADGE");
        assert_eq!(names[1], "STAR-BADGE");
        assert_eq!(names[2], "STAR_BADGE_3");
        assert_eq!(names[3], "OBJECT_4");
        assert_eq!(names[4].len(), MAX_LAYER);
        assert_eq!(names[5], "UEBER");
        assert_eq!(names[6], "GEWUERZGLAESER_GROSS_CAFE");
        assert_eq!(names[7], "__");
    }

    #[test]
    fn an_open_line_has_no_closed_flag_and_y_is_flipped() {
        let doc = ExportDoc {
            width_mm: 100.0,
            height_mm: 80.0,
            objects: vec![object(1, "a")],
            weeds: Vec::new(),
        };
        let text = write(&doc);
        assert!(text.contains(" 70\n0\n  0\nVERTEX\n"), "{text}");
        // (10, 5) on the mat is (10, 75) in the drawing.
        assert!(text.contains(" 10\n10\n 20\n75\n"), "{text}");
        assert!(text.starts_with("  0\nSECTION\n  2\nHEADER\n"));
        assert!(text.ends_with("  0\nEOF\n"));
    }

    #[test]
    fn weeds_get_a_layer_of_their_own() {
        let doc = ExportDoc {
            width_mm: 100.0,
            height_mm: 80.0,
            objects: vec![object(1, "weed")],
            weeds: vec![ExportShape {
                points: vec![Point::new(1.0, 2.0), Point::new(9.0, 2.0)],
                closed: false,
            }],
        };
        let text = write(&doc);
        // The object took WEED, so the weeds go on WEED_2, declared in
        // the LAYER table with the object's layer.
        assert!(text.contains("  2\nLAYER\n 70\n2\n"), "{text}");
        assert!(text.contains("  0\nLAYER\n  2\nWEED_2\n"), "{text}");
        assert!(text.contains("  0\nPOLYLINE\n  8\nWEED_2\n"), "{text}");
    }
}

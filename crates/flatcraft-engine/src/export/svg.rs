//! SVG writer: the page is the mat's grid, `width`/`height` in mm and a
//! `viewBox` in mm, so one user unit is one millimetre and y points down
//! as on the mat. One `<g>` per object (`id="object-<id>"`, the object's
//! name in `data-name`), one stroked `<path>` per shape, no fill. The weed
//! box and weed lines come last, in `<g id="weed">`.

use std::fmt::Write;

use super::{ExportDoc, ExportLayer, ExportShape, num};
use flatcraft_device::profile::ExportFlavour;

/// Stroke width of the paths, mm: thin, but visible in a viewer.
pub const STROKE_MM: f64 = 0.1;

/// The SVG text of `doc`.
pub fn write(doc: &ExportDoc) -> String {
    write_with(doc, None)
}

/// The SVG text of `doc`, whose page's 0,0 stood at `origin` on the mat:
/// its root says so in [`crate::paste::out::ORIGIN_ATTR`] (`"x y"` in mm),
/// so a paste into FlatCraft puts the shapes back there.
pub fn write_at(doc: &ExportDoc, origin: kurbo::Point) -> String {
    write_with(doc, Some(origin))
}

fn write_with(doc: &ExportDoc, origin: Option<kurbo::Point>) -> String {
    let (w, h) = (num(doc.width_mm), num(doc.height_mm));
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let at = origin.map_or_else(String::new, |p| {
        format!(
            " {}=\"{} {}\"",
            crate::paste::out::ORIGIN_ATTR,
            num(p.x),
            num(p.y)
        )
    });
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\"{at} width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">"
    );
    out.push_str("<title>FlatCraft cut paths</title>\n");
    for o in &doc.objects {
        let _ = writeln!(
            out,
            "<g id=\"object-{}\" data-name=\"{}\" fill=\"none\" stroke=\"#000000\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\">",
            o.id.0,
            escape(&o.name),
            num(STROKE_MM)
        );
        for shape in &o.shapes {
            let _ = writeln!(out, "<path d=\"{}\"/>", path_data(shape));
        }
        out.push_str("</g>\n");
    }
    if !doc.weeds.is_empty() {
        let _ = writeln!(
            out,
            "<g id=\"weed\" data-name=\"{}\" fill=\"none\" stroke=\"#000000\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\">",
            super::WEED_NAME,
            num(STROKE_MM)
        );
        for shape in &doc.weeds {
            let _ = writeln!(out, "<path d=\"{}\"/>", path_data(shape));
        }
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    out
}

/// The SVG text of `layers` on a page of `page_mm`, each stroked in its
/// colour. `inkscape:groupmode` and `inkscape:label` make each group a layer
/// with a name in Inkscape
/// (<https://wiki.inkscape.org/wiki/Inkscape_SVG_vs._plain_SVG>); every other
/// reader passes them by. The id is a plain one, because an XML id takes
/// neither a digit in front nor a space.
pub fn write_coloured(page_mm: (f64, f64), layers: &[ExportLayer]) -> String {
    let (w, h) = (num(page_mm.0), num(page_mm.1));
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" version=\"1.1\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">"
    );
    out.push_str("<title>FlatCraft cut paths</title>\n");
    for (i, layer) in layers.iter().enumerate() {
        let name = escape(&layer.name);
        let _ = writeln!(
            out,
            "<g id=\"layer-{}\" data-name=\"{name}\" inkscape:groupmode=\"layer\" inkscape:label=\"{name}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\">",
            i + 1,
            hex(layer.colour),
            num(STROKE_MM)
        );
        for shape in &layer.shapes {
            let _ = writeln!(out, "<path d=\"{}\"/>", path_data(shape));
        }
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    out
}

/// The SVG text of `layers` on a page of `page_mm`, for an export machine: one `<g id>` per layer,
/// stroked in the layer colour. With `FilledShapes` the closed shapes are
/// also filled in that colour (`evenodd`); open shapes never are.
pub fn write_layers(flavour: ExportFlavour, page_mm: (f64, f64), layers: &[ExportLayer]) -> String {
    let (w, h) = (num(page_mm.0), num(page_mm.1));
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">"
    );
    out.push_str("<title>FlatCraft cut paths</title>\n");
    for layer in layers {
        let c = hex(layer.colour);
        let _ = writeln!(
            out,
            "<g id=\"{}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\">",
            escape(&layer.name),
            num(STROKE_MM)
        );
        if flavour == ExportFlavour::FilledShapes {
            let roots = outermost(&layer.shapes);
            for (i, shape) in layer.shapes.iter().enumerate() {
                if !shape.closed {
                    let _ = writeln!(out, "<path d=\"{}\"/>", path_data(shape));
                } else if roots[i] == i {
                    let d = std::iter::once(i)
                        .chain((0..roots.len()).filter(|&j| j != i && roots[j] == i))
                        .map(|j| path_data(&layer.shapes[j]))
                        .collect::<Vec<_>>()
                        .join(" ");
                    let _ = writeln!(out, "<path d=\"{d}\" fill=\"{c}\" fill-rule=\"evenodd\"/>");
                }
            }
        } else {
            for shape in &layer.shapes {
                let _ = writeln!(out, "<path d=\"{}\"/>", path_data(shape));
            }
        }
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    out
}

/// For each shape, the index of the outermost closed shape it lies in
/// (itself when it lies in none, and for open shapes). A shape's parent is
/// the smallest closed shape that contains its first point and ranks above
/// it (larger area, ties by lower index), so the relation is acyclic and
/// every closed shape ends up with exactly one root. `evenodd` then makes
/// the nested rings of one root holes, and islands in them fill again.
fn outermost(shapes: &[ExportShape]) -> Vec<usize> {
    let area: Vec<f64> = shapes
        .iter()
        .map(|s| if s.closed { ring_area(&s.points) } else { 0.0 })
        .collect();
    let above = |k: usize, j: usize| area[k] > area[j] || (area[k] == area[j] && k < j);
    let parent: Vec<Option<usize>> = (0..shapes.len())
        .map(|j| {
            let first = shapes[j].points.first().filter(|_| shapes[j].closed)?;
            (0..shapes.len())
                .filter(|&k| k != j && shapes[k].closed && above(k, j))
                .filter(|&k| contains(&shapes[k].points, *first))
                .min_by(|&x, &y| area[x].total_cmp(&area[y]).then(x.cmp(&y)))
        })
        .collect();
    (0..shapes.len())
        .map(|mut j| {
            while let Some(p) = parent[j] {
                j = p;
            }
            j
        })
        .collect()
}

/// The absolute area of the polygon `ring`.
fn ring_area(ring: &[kurbo::Point]) -> f64 {
    let n = ring.len();
    let twice: f64 = (0..n)
        .map(|k| {
            let (a, b) = (ring[k], ring[(k + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    twice.abs() / 2.0
}

/// Whether `p` lies inside the polygon `ring` (even-odd ray casting).
fn contains(ring: &[kurbo::Point], p: kurbo::Point) -> bool {
    let mut inside = false;
    let n = ring.len();
    for k in 0..n {
        let (a, b) = (ring[k], ring[(k + 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    inside
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// The `d` attribute of one shape.
fn path_data(shape: &ExportShape) -> String {
    let mut d = String::new();
    for (i, p) in shape.points.iter().enumerate() {
        let cmd = if i == 0 { "M" } else { " L" };
        let _ = write!(d, "{cmd}{} {}", num(p.x), num(p.y));
    }
    if shape.closed {
        d.push_str(" Z");
    }
    d
}

/// `s` as XML attribute text. Control characters, which XML 1.0 does not
/// allow, become spaces.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{ExportObject, ExportShape};
    use flatcraft_core::document::ObjectId;
    use kurbo::Point;

    fn doc() -> ExportDoc {
        ExportDoc {
            width_mm: 304.8,
            height_mm: 304.8,
            objects: vec![ExportObject {
                id: ObjectId(7),
                name: "tab\tname".into(),
                shapes: vec![
                    ExportShape {
                        points: vec![
                            Point::new(1.0, 2.0),
                            Point::new(3.5, 2.0),
                            Point::new(3.5, 4.0),
                        ],
                        closed: true,
                    },
                    ExportShape {
                        points: vec![Point::new(10.0, 10.0), Point::new(20.0, 12.25)],
                        closed: false,
                    },
                ],
            }],
            weeds: Vec::new(),
        }
    }

    #[test]
    fn one_group_per_object_and_one_path_per_shape() {
        let text = write(&doc());
        assert!(text.contains(r#"width="304.8mm" height="304.8mm" viewBox="0 0 304.8 304.8""#));
        assert!(
            text.contains(r#"<g id="object-7" data-name="tab name""#),
            "{text}"
        );
        assert!(
            text.contains(r#"<path d="M1 2 L3.5 2 L3.5 4 Z"/>"#),
            "{text}"
        );
        assert!(text.contains(r#"<path d="M10 10 L20 12.25"/>"#), "{text}");
        assert_eq!(text.matches("<g ").count(), 1);
        assert_eq!(text.matches("<path ").count(), 2);
    }
}

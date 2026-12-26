//! Whether a sample file is still its design.

/// How far a point of a line may lie from the bundled one, in mm. The maths
/// library of each system rounds in its own way, and the centre line of a
/// letter makes that larger: 0.00201 mm on Windows. A step of a plotter is
/// 0.05 mm.
const POINT: f64 = 0.01;

/// The same for a number of the project, like the frame of a text: 0.000012
/// on Windows.
const NUMBER: f64 = 1e-4;

/// `a` and `b` agree, numbers within [`NUMBER`]. Returns the path of the
/// first difference.
pub fn differs(a: &serde_json::Value, b: &serde_json::Value, at: &str) -> Option<String> {
    use serde_json::Value;
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            ((x - y).abs() > NUMBER).then(|| format!("{at}: {x} != {y}"))
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (p, q))| differs(p, q, &format!("{at}[{i}]"))),
        (Value::Object(x), Value::Object(y)) if x.len() == y.len() => {
            x.iter().find_map(|(k, p)| match y.get(k) {
                Some(q) => differs(p, q, &format!("{at}.{k}")),
                None => Some(format!("{at}.{k} is missing")),
            })
        }
        // A source's file name is the hash of its text; the texts are
        // compared on their own.
        _ if at.ends_with(".Svg.file") => None,
        _ => (a != b).then(|| format!("{at} differs")),
    }
}

/// The project.json of a sample file.
pub fn project_json(bytes: &[u8]) -> serde_json::Value {
    flatcraft_core::project::Archive::from_bytes(bytes)
        .unwrap()
        .project
}

/// Every `Svg.file` in a project.json, in order.
pub fn svg_files(v: &serde_json::Value, out: &mut Vec<String>) {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            if let Some(Value::String(f)) = m.get("Svg").and_then(|s| s.get("file")) {
                out.push(f.clone());
            }
            m.values().for_each(|x| svg_files(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| svg_files(x, out)),
        _ => {}
    }
}

/// Two SVG texts are the same, numbers within [`POINT`].
pub fn same_svg(a: &str, b: &str) -> bool {
    fn parts(s: &str) -> Vec<Result<f64, String>> {
        let mut out: Vec<Result<f64, String>> = Vec::new();
        let mut rest = s;
        while !rest.is_empty() {
            let n = rest
                .char_indices()
                .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || (i == 0 && c == '-'))
                .count();
            if n > 0
                && let Ok(x) = rest[..n].parse::<f64>()
            {
                out.push(Ok(x));
                rest = &rest[n..];
                continue;
            }
            let c = rest.chars().next().unwrap();
            match out.last_mut() {
                Some(Err(t)) => t.push(c),
                _ => out.push(Err(c.to_string())),
            }
            rest = &rest[c.len_utf8()..];
        }
        out
    }
    // Path data is compared point by point; everything else part by part.
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split("d=\"").collect(), b.split("d=\"").collect());
    if a.len() != b.len() || !same_parts(&parts(a[0]), &parts(b[0])) {
        return false;
    }
    a[1..].iter().zip(&b[1..]).all(|(x, y)| {
        let (Some((dx, rx)), Some((dy, ry))) = (x.split_once('"'), y.split_once('"')) else {
            return false;
        };
        same_parts(&parts(rx), &parts(ry)) && same_path(&parts(dx), &parts(dy))
    })
}

fn same_parts(a: &[Result<f64, String>], b: &[Result<f64, String>]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| match (x, y) {
            (Ok(x), Ok(y)) => (x - y).abs() <= POINT,
            (Err(x), Err(y)) => x == y,
            _ => false,
        })
}

/// Two path data agree: the same commands, and every point within [`POINT`],
/// or both on the straight line between the same two neighbours. When a
/// curve that is really a straight line is flattened, where its middle
/// point lands is rounding noise, and it changes nothing that is cut.
fn same_path(a: &[Result<f64, String>], b: &[Result<f64, String>]) -> bool {
    let letters = |p: &[Result<f64, String>]| {
        p.iter()
            .filter_map(|x| x.as_ref().err().map(|t| t.trim().to_string()))
            .collect::<Vec<_>>()
    };
    let points = |p: &[Result<f64, String>]| {
        let n: Vec<f64> = p.iter().filter_map(|x| x.as_ref().ok().copied()).collect();
        n.chunks(2)
            .map(|c| (c[0], c.get(1).copied().unwrap_or(0.0)))
            .collect::<Vec<_>>()
    };
    if letters(a) != letters(b) {
        return false;
    }
    let (pa, pb) = (points(a), points(b));
    let near = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) <= POINT;
    let on_line = |p: (f64, f64), s: (f64, f64), e: (f64, f64)| {
        let (dx, dy) = (e.0 - s.0, e.1 - s.1);
        let len = dx.hypot(dy);
        len > 0.0 && ((p.0 - s.0) * dy - (p.1 - s.1) * dx).abs() / len <= POINT
    };
    pa.len() == pb.len()
        && (0..pa.len()).all(|i| {
            near(pa[i], pb[i])
                || (i > 0
                    && i + 1 < pa.len()
                    && near(pa[i - 1], pb[i - 1])
                    && near(pa[i + 1], pb[i + 1])
                    && on_line(pa[i], pa[i - 1], pa[i + 1])
                    && on_line(pb[i], pa[i - 1], pa[i + 1]))
        })
}

#[test]
fn a_sample_that_changed_is_seen() {
    let svg = |x: f64| format!("<svg width=\"9mm\"><path d=\"M 1 2 L {x} 7 L 3 9\"/></svg>");
    assert!(same_svg(&svg(5.0), &svg(5.0021)));
    assert!(!same_svg(&svg(5.0), &svg(5.02)));
    let project = |x: f64| serde_json::json!({ "objects": [{ "x1": x }] });
    assert_eq!(differs(&project(40.0), &project(40.00002), "p"), None);
    assert_eq!(
        differs(&project(40.0), &project(40.001), "p").unwrap(),
        "p.objects[0].x1: 40 != 40.001"
    );
}

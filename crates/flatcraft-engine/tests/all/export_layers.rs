//! The layers of an export: one per object in black, one per step in the
//! colour of the step, which of them is the default, and that the files of
//! the export machines and of a design with one step stay as they were.

use crate::common;
use common::{Dirs, dirs, run, session};

use flatcraft_device::PresetInfo;
use flatcraft_device::store::ProfileStore;
use flatcraft_engine::jobs::Payload;
use flatcraft_engine::jobs::freeze::freeze;
use flatcraft_engine::machines::{Machines, SaveTo};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// A square with a square hole and an open line: only straight lines, so
/// the bytes are the same on every computer.
const PLATE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><path d="M0 0H30V30H0Z M10 10V20H20V10Z" fill="#000"/><path d="M35 0V30" fill="none" stroke="#000" stroke-width="0.1"/></svg>"##;

/// A plain square.
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

/// The bytes FlatCraft wrote right before an export could have a layer per
/// step, as SHA-256.
fn of_before(name: &str) -> String {
    let all: Value = serde_json::from_str(include_str!("../fixtures/export-bytes.json")).unwrap();
    all[name].as_str().unwrap_or("not known").to_string()
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Imports `svg` as `name` with its corner at `x`, 10 mm.
fn put(s: &mut Session, svg: &str, name: &str, x: f64) -> u64 {
    let id = run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": 10.0 }),
    );
    id
}

/// A step of `ids` after the last one, named `name`; its id.
fn step(s: &mut Session, name: &str, ids: &[u64]) -> u64 {
    let last = s.doc().document.job.steps.last().unwrap().id.0;
    run(
        s,
        "steps.add",
        json!({ "name": name, "ids": ids, "after": last }),
    )["id"]
        .as_u64()
        .unwrap()
}

fn first_step(s: &Session) -> u32 {
    s.doc().document.job.primary().id.0
}

fn weed_box(s: &mut Session, step: u64) {
    run(
        s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 3.0, "step": step }),
    );
}

/// The file `document.export` writes and its answer.
fn export(
    s: &mut Session,
    d: &Dirs,
    format: &str,
    extra: Value,
    origin: Origin,
) -> (Vec<u8>, Value) {
    let path = d.out.path().join(format!("export.{format}"));
    let mut params = json!({ "path": path, "format": format, "scope": "all" });
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    let answer = s
        .execute("document.export", params, origin)
        .unwrap_or_else(|e| panic!("export failed: {e}"));
    (std::fs::read(&path).unwrap(), answer)
}

const FORMATS: [&str; 3] = ["svg", "dxf", "pdf"];

/// One step with two objects and a weed box.
fn one_step(d: &Dirs) -> Session {
    let mut s = session(d);
    put(&mut s, PLATE, "Plate & co", 10.0);
    put(&mut s, SQUARE, "Küche", 80.0);
    let first = first_step(&s);
    weed_box(&mut s, first.into());
    s
}

/// Every file of a design with one step, by default and with the layers per
/// object asked for.
#[test]
fn one_step_gives_the_bytes_of_today() {
    let d = dirs();
    let mut s = one_step(&d);
    for format in FORMATS {
        let (bytes, _) = export(&mut s, &d, format, json!({}), Origin::User);
        let before = of_before(&format!("one-step-{format}"));
        assert_eq!(sha(&bytes), before, "{format}");
        let asked = json!({ "layers": "objects" });
        let (bytes, answer) = export(&mut s, &d, format, asked, Origin::User);
        assert_eq!(sha(&bytes), before, "{format}, asked for");
        assert_eq!(answer["layers"], "objects");
    }
}

/// The four export machines, with several steps, a weed box, names that a
/// format does not allow and a step colour picked by hand.
#[test]
fn export_machines_keep_their_bytes() {
    const PRESETS: [&str; 4] = [
        "cricut-design-space-svg",
        "silhouette-studio-basic-dxf",
        "silhouette-studio-designer-svg",
        "brother-scanncut-svg",
    ];
    let d = dirs();
    let mut m = Machines::seeded(Some(d.out.path().to_path_buf()));
    for id in PRESETS {
        let added = m.add(
            &PresetInfo {
                id: id.into(),
                name: id.into(),
                system: true,
                inherits: None,
                simulator: false,
                developer: false,
                import_hint: None,
            },
            true,
        );
        m.list.iter_mut().find(|m| m.id == added).unwrap().save_to =
            Some(SaveTo::Remember(Some(d.out.path().to_path_buf())));
    }
    m.save(d.config.path()).unwrap();
    let mut s = Session::new(
        ProfileStore::load(d.config.path()).unwrap(),
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    );
    put(&mut s, PLATE, "Plate", 10.0);
    let b = put(&mut s, SQUARE, "Square", 80.0);
    let first = first_step(&s);
    weed_box(&mut s, first.into());
    let two = step(&mut s, "Süß <&> \"tief\"", &[b]);
    weed_box(&mut s, two);
    run(&mut s, "steps.set", json!({ "id": two, "colour": 5 }));
    for id in PRESETS {
        let machine = s
            .machines
            .list
            .iter()
            .find(|m| m.name == id)
            .unwrap()
            .clone();
        let job =
            freeze(&s, s.doc().id(), &machine, None, None).unwrap_or_else(|e| panic!("{id}: {e}"));
        let Payload::Export(bytes) = &job.steps[0].payload else {
            panic!("{id} is no export");
        };
        assert_eq!(sha(bytes), of_before(id), "{id}");
    }
}

/// A layer of an exported file: its name, its colour and its lines.
type Layer = (String, String, usize);

/// The layers of an SVG as Inkscape sees them.
fn svg_layers(bytes: &[u8]) -> Vec<Layer> {
    let text = std::str::from_utf8(bytes).unwrap();
    let tree = usvg::roxmltree::Document::parse(text).unwrap();
    let ink = "http://www.inkscape.org/namespaces/inkscape";
    let groups = tree
        .root_element()
        .children()
        .filter(|n| n.has_tag_name(("http://www.w3.org/2000/svg", "g")));
    groups
        .map(|g| {
            assert_eq!(g.attribute((ink, "groupmode")), Some("layer"), "{text}");
            (
                g.attribute((ink, "label")).unwrap().to_string(),
                g.attribute("stroke").unwrap().to_string(),
                g.children().filter(|n| n.is_element()).count(),
            )
        })
        .collect()
}

fn dxf_pairs(bytes: &[u8]) -> Vec<(String, String)> {
    let text = std::str::from_utf8(bytes).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    lines
        .chunks(2)
        .map(|c| (c[0].trim().to_string(), c[1].to_string()))
        .collect()
}

/// The layers of the LAYER table with their colour numbers.
fn dxf_layers(bytes: &[u8]) -> Vec<Layer> {
    let pairs = dxf_pairs(bytes);
    let is = |p: &(String, String), code: &str, value: &str| p.0 == code && p.1 == value;
    let entries = pairs.windows(4).filter(|w| is(&w[0], "0", "LAYER"));
    entries
        .map(|w| {
            let on =
                |p: &&[(String, String)]| is(&p[0], "0", "POLYLINE") && is(&p[1], "8", &w[1].1);
            (
                w[1].1.clone(),
                w[3].1.clone(),
                pairs.windows(2).filter(on).count(),
            )
        })
        .collect()
}

/// The layers of a PDF whose names are plain ASCII, with the colour each
/// one sets.
fn pdf_layers(bytes: &[u8]) -> Vec<Layer> {
    let text = String::from_utf8_lossy(bytes);
    let names = text.split("/Type /OCG").skip(1).map(|t| {
        let t = &t[t.find('(').unwrap() + 1..];
        t[..t.find(')').unwrap()].to_string()
    });
    let content = text
        .split(" BDC\n")
        .skip(1)
        .map(|t| &t[..t.find("EMC").unwrap()]);
    names
        .zip(content)
        .map(|(name, c)| {
            let ops = |op: &str| {
                c.lines()
                    .filter(|l| l.split(' ').next_back() == Some(op))
                    .count()
            };
            let rgb = c.lines().next().unwrap();
            let rgb: Vec<u8> = rgb
                .strip_suffix(" RG")
                .unwrap_or_else(|| panic!("no colour: {rgb}"))
                .split(' ')
                .map(|v| (v.parse::<f64>().unwrap() * 255.0).round() as u8)
                .collect();
            (
                name,
                format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]),
                ops("S"),
            )
        })
        .collect()
}

fn layer(name: &str, colour: &str, lines: usize) -> Layer {
    (name.into(), colour.into(), lines)
}

/// The names of the layers of the SVG export.
fn names(s: &mut Session, d: &Dirs, extra: Value) -> Vec<String> {
    let (svg, _) = export(s, d, "svg", extra, Origin::User);
    svg_layers(&svg).into_iter().map(|l| l.0).collect()
}

fn rename(s: &mut Session, step: u64, name: &str) {
    run(s, "steps.set", json!({ "id": step, "name": name }));
}

/// Two steps: "Kiss cut" with the plate, "Cut through" with the square.
fn two_steps(d: &Dirs) -> (Session, [u64; 2], [u64; 2]) {
    let mut s = session(d);
    let a = put(&mut s, PLATE, "Plate", 10.0);
    let b = put(&mut s, SQUARE, "Square", 80.0);
    let one = u64::from(first_step(&s));
    rename(&mut s, one, "Kiss cut");
    let two = step(&mut s, "Cut through", &[b]);
    (s, [one, two], [a, b])
}

#[test]
fn several_steps_give_a_layer_per_step_in_cut_order() {
    let d = dirs();
    let (mut s, [_, two], _) = two_steps(&d);
    run(&mut s, "steps.set", json!({ "id": two, "colour": 4 }));
    let (svg, answer) = export(&mut s, &d, "svg", json!({}), Origin::User);
    assert_eq!(answer["layers"], "steps");
    let want = [
        layer("1 Kiss cut", "#B0145A", 3),
        layer("2 Cut through", "#7C3AED", 1),
    ];
    assert_eq!(svg_layers(&svg), want);
    let (pdf, _) = export(&mut s, &d, "pdf", json!({}), Origin::User);
    assert_eq!(pdf_layers(&pdf), want);
    let (dxf, _) = export(&mut s, &d, "dxf", json!({}), Origin::User);
    let number = |rgb| flatcraft_import::dxf::closest_number(rgb).to_string();
    let want = [
        layer("1_KISS_CUT", &number([0xB0, 0x14, 0x5A]), 3),
        layer("2_CUT_THROUGH", &number([0x7C, 0x3A, 0xED]), 1),
    ];
    assert_eq!(dxf_layers(&dxf), want);
    // The lines take the colour of their layer: none has its own.
    let entities = dxf_pairs(&dxf);
    let start = entities.iter().position(|p| p.1 == "ENTITIES").unwrap();
    assert!(entities[start..].iter().all(|p| p.0 != "62"));

    // Another cut order, another order of the layers.
    run(&mut s, "steps.move", json!({ "id": two, "index": 0 }));
    assert_eq!(
        names(&mut s, &d, json!({})),
        ["1 Cut through", "2 Kiss cut"]
    );
    // In black, as before.
    let (svg, answer) = export(
        &mut s,
        &d,
        "svg",
        json!({ "layers": "objects" }),
        Origin::User,
    );
    assert_eq!(answer["layers"], "objects");
    let svg = String::from_utf8(svg).unwrap();
    assert!(!svg.contains("inkscape"), "{svg}");
    assert_eq!(svg.matches("stroke=\"#000000\"").count(), 2, "{svg}");
}

#[test]
fn weeding_lines_have_their_own_layer_beside_the_step() {
    let d = dirs();
    let (mut s, [one, two], _) = two_steps(&d);
    weed_box(&mut s, one);
    weed_box(&mut s, two);
    let (svg, _) = export(&mut s, &d, "svg", json!({}), Origin::User);
    let want = [
        layer("1 Kiss cut", "#B0145A", 3),
        layer("1 Weed box and weed lines", "#B0145A", 1),
        layer("2 Cut through", "#1E40AF", 1),
        layer("2 Weed box and weed lines", "#1E40AF", 1),
    ];
    assert_eq!(svg_layers(&svg), want);
    let (dxf, _) = export(&mut s, &d, "dxf", json!({}), Origin::User);
    let got: Vec<String> = dxf_layers(&dxf).into_iter().map(|l| l.0).collect();
    let want = [
        "1_KISS_CUT",
        "1_WEED_BOX_AND_WEED_LINES",
        "2_CUT_THROUGH",
        "2_WEED_BOX_AND_WEED_LINES",
    ];
    assert_eq!(got, want);
    // Only the second step has weeding: it stays beside that step.
    run(
        &mut s,
        "job.set_weeding",
        json!({ "box": false, "step": one }),
    );
    let want = ["1 Kiss cut", "2 Cut through", "2 Weed box and weed lines"];
    assert_eq!(names(&mut s, &d, json!({})), want);
}

#[test]
fn hidden_and_skipped_objects_stay_out() {
    let d = dirs();
    let (mut s, _, [a, b]) = two_steps(&d);
    let c = put(&mut s, SQUARE, "Third", 120.0);
    step(&mut s, "Border", &[c]);
    let all = ["1 Kiss cut", "2 Cut through", "3 Border"];
    assert_eq!(names(&mut s, &d, json!({})), all);
    // The step keeps its number when another has nothing to show.
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    assert_eq!(names(&mut s, &d, json!({})), ["1 Kiss cut", "3 Border"]);
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [b], "visible": true }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    assert_eq!(names(&mut s, &d, json!({})), ["1 Kiss cut", "3 Border"]);
    assert_eq!(names(&mut s, &d, json!({ "include_skipped": true })), all);
    // An object of None lines draws nothing, so its step is no layer.
    run(&mut s, "object.set_cut", json!({ "ids": [b], "cut": true }));
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [b], "style": "none" }),
    );
    assert_eq!(names(&mut s, &d, json!({})), ["1 Kiss cut", "3 Border"]);
    // One step is left with something to export: the file of one step.
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [c], "visible": false }),
    );
    let (_, answer) = export(&mut s, &d, "svg", json!({}), Origin::User);
    assert_eq!(answer["layers"], "objects");
    // So does a selection from one step of several.
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [c], "visible": true }),
    );
    run(&mut s, "object.select", json!({ "ids": [a] }));
    let selected = json!({ "scope": "selected" });
    let (_, answer) = export(&mut s, &d, "svg", selected, Origin::User);
    assert_eq!(answer["layers"], "objects");
    run(&mut s, "object.select", json!({ "ids": [c] }));
    let asked = json!({ "scope": "selected", "layers": "steps" });
    assert_eq!(names(&mut s, &d, asked), ["3 Border"]);
}

/// The box of every line of `svg`, as FlatCraft imports it, sorted.
fn boxes(svg: &[u8]) -> Vec<[i64; 4]> {
    let fonts = std::sync::Arc::new(usvg::fontdb::Database::new());
    let back = flatcraft_import::svg::import_svg(svg, fonts).unwrap();
    let mut all: Vec<[i64; 4]> = back
        .paths
        .iter()
        .flat_map(|p| flatcraft_path::shape_lines(&p.path, 0.01, 0.01))
        .map(|l| {
            let xs = l.points.iter().map(|p| p.x);
            let ys = l.points.iter().map(|p| p.y);
            [
                xs.clone().fold(f64::MAX, f64::min),
                ys.clone().fold(f64::MAX, f64::min),
                xs.fold(f64::MIN, f64::max),
                ys.fold(f64::MIN, f64::max),
            ]
            // Hundredths of a mm.
            .map(|v| (v * 100.0).round() as i64)
        })
        .collect();
    all.sort_unstable();
    all
}

#[test]
fn our_own_import_reads_the_coloured_svg_and_dxf() {
    let d = dirs();
    let (mut s, ..) = two_steps(&d);
    let want = |x: i64, y: i64| {
        [
            [10, 10, 40, 40],
            [20, 20, 30, 30],
            [45, 10, 45, 40],
            [80, 10, 100, 30],
        ]
        .map(|[a, b, c, e]| [a - x, b - y, c - x, e - y].map(|v| v * 100))
    };
    let (svg, _) = export(&mut s, &d, "svg", json!({}), Origin::User);
    assert_eq!(svg_layers(&svg).len(), 2);
    assert_eq!(boxes(&svg), want(0, 0));
    // A DXF comes in with the corner of the drawing at 0,0.
    let (dxf, _) = export(&mut s, &d, "dxf", json!({}), Origin::User);
    assert_eq!(dxf_layers(&dxf).len(), 2);
    let drawing = flatcraft_import::dxf::read(&dxf).unwrap();
    assert!(drawing.left_out.is_empty());
    let back = drawing.svg(1.0).unwrap();
    assert_eq!(boxes(back.as_bytes()), want(10, 10));
    // Both come in with the colours of the steps told apart.
    for format in ["svg", "dxf"] {
        let d2 = dirs();
        let mut s2 = session(&d2);
        let path = d.out.path().join(format!("export.{format}"));
        run(&mut s2, "object.import", json!({ "path": path }));
        let ids: Vec<u64> = s2.doc().document.objects.iter().map(|o| o.id.0).collect();
        let split = run(&mut s2, "object.split_by_colour", json!({ "ids": ids }));
        assert_eq!(
            split["steps"].as_array().unwrap().len(),
            2,
            "{format}: {split}"
        );
    }
}

#[test]
fn an_agent_gets_the_same_default() {
    let d = dirs();
    let (mut s, ..) = two_steps(&d);
    let mut one = one_step(&d);
    for format in FORMATS {
        let (person, _) = export(&mut s, &d, format, json!({}), Origin::User);
        let (agent, answer) = export(&mut s, &d, format, json!({}), Origin::Agent);
        assert_eq!(answer["layers"], "steps");
        assert_eq!(person, agent, "{format}");
        let (agent, answer) = export(&mut one, &d, format, json!({}), Origin::Agent);
        assert_eq!(answer["layers"], "objects");
        assert_eq!(
            sha(&agent),
            of_before(&format!("one-step-{format}")),
            "{format}"
        );
    }
}

#[test]
fn no_two_steps_share_a_layer() {
    let d = dirs();
    let (mut s, [one, two], _) = two_steps(&d);
    weed_box(&mut s, one);
    // The same name and colour twice: the number tells them apart.
    for id in [one, two] {
        run(
            &mut s,
            "steps.set",
            json!({ "id": id, "name": "Same", "colour": 3 }),
        );
    }
    let want = ["1 Same", "1 Weed box and weed lines", "2 Same"];
    assert_eq!(names(&mut s, &d, json!({})), want);
    // A step called like the layer of its own weeding.
    rename(&mut s, one, "Weed box and weed lines");
    let got = names(&mut s, &d, json!({}));
    let want = [
        "1 Weed box and weed lines",
        "1 Weed box and weed lines (2)",
        "2 Same",
    ];
    assert_eq!(got, want);
    // The same after cleaning for DXF, and cut at 31 characters.
    rename(&mut s, one, "weed box & weed lines");
    rename(&mut s, two, &"Größe / ".repeat(10));
    let (dxf, _) = export(&mut s, &d, "dxf", json!({}), Origin::User);
    let got: Vec<Layer> = dxf_layers(&dxf);
    let mut unique: Vec<&String> = got.iter().map(|l| &l.0).collect();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 3, "{got:?}");
    assert!(got.iter().all(|l| l.0.len() <= 31 && l.2 > 0), "{got:?}");
    assert!(got[2].0.starts_with("2_GROESSE___GROESSE"), "{got:?}");
}

/// Names from a file that no field of the window would take.
#[test]
fn odd_step_names_give_a_readable_file() {
    let d = dirs();
    let (mut s, ..) = two_steps(&d);
    let steps = &mut s.doc_mut().document.job.steps;
    steps[0].name = String::new();
    steps[1].name = "<a & \"b\">\n\u{1}\u{FFFF}".into();
    // A colour there is none of is the first one, as on the mat.
    steps[1].colour = flatcraft_core::document::StepColour(200);
    let (svg, _) = export(&mut s, &d, "svg", json!({}), Origin::User);
    let want = [
        layer("1", "#B0145A", 3),
        layer("2 <a & \"b\">", "#B0145A", 1),
    ];
    assert_eq!(svg_layers(&svg), want);
    let (dxf, _) = export(&mut s, &d, "dxf", json!({}), Origin::User);
    let got: Vec<String> = dxf_layers(&dxf).into_iter().map(|l| l.0).collect();
    assert_eq!(got, ["1", "2__A____B__"]);
    export(&mut s, &d, "pdf", json!({}), Origin::User);
}

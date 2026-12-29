//! The import report and the reasons a job has nothing to cut, as agents
//! get them: stable codes, severities, object ids, plain messages and
//! fixes that are registry commands. Every offered fix is run as an agent
//! and must resolve its issue.

use flatcraft_device::ProfileStore;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::registry;
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

/// How far a box may reach over the cutting area and still count as inside.
const SLACK: f64 = flatcraft_engine::commands::AREA_SLACK_MM;

fn session(dir: &tempfile::TempDir, out: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(out.path().to_path_buf()))
        .save(dir.path())
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, dir.path().to_path_buf())
}

struct T {
    s: Session,
    _dir: tempfile::TempDir,
    _out: tempfile::TempDir,
}

fn t() -> T {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    T {
        s: session(&dir, &out),
        _dir: dir,
        _out: out,
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

fn svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#
    )
}

/// Imports SVG markup; returns the id and the whole result.
fn import(s: &mut Session, name: &str, body: &str) -> (u64, Value) {
    let r = run(
        s,
        "object.import_svg",
        json!({ "name": name, "svg": svg(body) }),
    );
    (r["id"].as_u64().unwrap(), r)
}

fn issues(v: &Value) -> Vec<Value> {
    v["issues"].as_array().cloned().unwrap_or_default()
}

fn codes(v: &Value) -> Vec<String> {
    issues(v)
        .iter()
        .map(|i| i["code"].as_str().unwrap().to_string())
        .collect()
}

fn issue(v: &Value, code: &str) -> Value {
    issues(v)
        .into_iter()
        .find(|i| i["code"] == code)
        .unwrap_or_else(|| panic!("no {code} in {v}"))
}

fn check(s: &mut Session) -> Value {
    run(s, "document.check", json!({}))
}

/// Runs a fix as an agent would: one `execute` of its command and args.
fn apply(s: &mut Session, fix: &Value) {
    let command = fix["command"].as_str().unwrap();
    assert!(registry::get(command).is_some(), "{command}");
    s.execute(command, fix["args"].clone(), Origin::Agent)
        .unwrap_or_else(|e| panic!("{command} {}: {e}", fix["args"]));
}

/// Every issue has the fields agents read, plain text without em-dashes
/// and fixes with a label, a description, a command and args.
fn well_formed(v: &Value) {
    for i in issues(v) {
        for key in [
            "code",
            "severity",
            "object_ids",
            "paths",
            "message",
            "hint",
            "fixes",
        ] {
            assert!(i.get(key).is_some(), "{key} missing in {i}");
        }
        assert!(
            ["info", "warning", "error"].contains(&i["severity"].as_str().unwrap()),
            "{i}"
        );
        let text = i.to_string();
        assert!(!text.contains('\u{2014}'), "{text}");
        assert!(!i["message"].as_str().unwrap().is_empty());
        assert!(!i["hint"].as_str().unwrap().is_empty());
        for f in i["fixes"].as_array().unwrap() {
            assert!(f["label"].as_str().is_some_and(|l| !l.is_empty()), "{f}");
            assert!(
                f["description"].as_str().is_some_and(|l| !l.is_empty()),
                "{f}"
            );
            assert!(f["args"].is_object(), "{f}");
        }
    }
}

const RECT: &str = r#"<rect x="20" y="20" width="30" height="30"/>"#;

// ---------------------------------------------------------------- import report

#[test]
fn a_clean_file_reports_its_shapes_and_no_issues() {
    let mut t = t();
    let (_, r) = import(
        &mut t.s,
        "clean",
        &format!(
            r#"{RECT}<path d="M10 80 L90 85" fill="none" stroke="black" stroke-width="0.26"/>"#
        ),
    );
    assert_eq!(r["report"]["shapes"], 2, "{r}");
    assert_eq!(issues(&r["report"]), Vec::<Value>::new(), "{r}");
    assert_eq!(issues(&check(&mut t.s)), Vec::<Value>::new());
}

#[test]
fn an_outline_with_a_gap_is_an_open_path_without_an_automatic_fix() {
    let mut t = t();
    let (id, r) = import(
        &mut t.s,
        "gap",
        r#"<path d="M10 10 H40 V40 H10 V10.4" fill="none" stroke="black" stroke-width="0.2"/>"#,
    );
    well_formed(&r["report"]);
    let i = issue(&r["report"], "open_paths");
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["object_ids"], json!([id]));
    assert_eq!(i["paths"], 1);
    assert_eq!(
        i["message"],
        "'gap': 1 shape is not closed, so the knife cuts a line there and the piece stays on the sheet."
    );
    assert_eq!(i["fixes"], json!([]));
    assert!(i["hint"].as_str().unwrap().contains("Close the gaps"));
}

#[test]
fn filled_open_paths_cut_as_lines_are_fixed_by_object_outlines() {
    let mut t = t();
    let (id, r) = import(&mut t.s, "tri", r#"<path d="M10 10 L40 10 L25 40"/>"#);
    // Object outlines (the default) cut the edge of the fill: closed.
    assert_eq!(codes(&r["report"]), Vec::<String>::new(), "{r}");
    run(
        &mut t.s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines" }),
    );
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "open_paths");
    let fixes = i["fixes"].as_array().unwrap();
    assert_eq!(fixes.len(), 1);
    assert_eq!(fixes[0]["label"], "Use object outlines");
    assert_eq!(fixes[0]["command"], "object.set_cut_options");
    assert_eq!(
        fixes[0]["args"],
        json!({ "ids": [id], "mode": "object_outlines" })
    );
    apply(&mut t.s, &fixes[0]);
    assert!(!codes(&check(&mut t.s)).contains(&"open_paths".to_string()));
}

#[test]
fn a_stroke_cut_on_both_edges_below_the_minimum_feature_is_a_hairline() {
    let mut t = t();
    let (id, r) = import(
        &mut t.s,
        "frame",
        r#"<rect x="20" y="20" width="30" height="30" fill="none" stroke="black" stroke-width="1"/>"#,
    );
    // By default a stroke under the minimum feature size is cut once.
    assert!(
        !codes(&r["report"]).contains(&"hairline".to_string()),
        "{r}"
    );
    outline_strokes(&mut t.s, id);
    let r = json!({ "report": check(&mut t.s) });
    well_formed(&r["report"]);
    let i = issue(&r["report"], "hairline");
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["paths"], 1);
    assert_eq!(
        i["message"],
        "'frame': 1 line is cut along both edges but only 1 mm wide. A strip thinner than 1.5 mm tears."
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Cut as single lines");
    assert_eq!(
        fix["args"],
        json!({ "ids": [id], "strokes": "centre_line" })
    );
    apply(&mut t.s, fix);
    assert_eq!(codes(&check(&mut t.s)), Vec::<String>::new());
}

#[test]
fn tiny_shapes_are_below_the_minimum_feature_and_scale_up_when_all_are_tiny() {
    let mut t = t();
    let dots = r#"<circle cx="20" cy="20" r="0.4"/><circle cx="23" cy="20" r="0.5"/>"#;
    let (id, r) = import(&mut t.s, "dots", dots);
    well_formed(&r["report"]);
    let i = issue(&r["report"], "below_min_feature");
    assert_eq!(i["paths"], 2);
    assert_eq!(
        i["message"],
        "'dots': 2 shapes are smaller than 1.5 mm, the smallest shape this blade cuts cleanly. They may tear or not come off."
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Scale up");
    assert_eq!(fix["command"], "object.scale");
    assert_eq!(fix["args"]["ids"], json!([id]));
    apply(&mut t.s, fix);
    assert!(!codes(&check(&mut t.s)).contains(&"below_min_feature".to_string()));
    // Idempotent: the size is absolute.
    let scale = |s: &mut Session| {
        run(s, "document.state", json!({}))["objects"][0]["transform"]["scale_x"]
            .as_f64()
            .unwrap()
    };
    let before = scale(&mut t.s);
    apply(&mut t.s, fix);
    assert!((scale(&mut t.s) - before).abs() < 1e-9);
}

#[test]
fn a_tiny_shape_next_to_big_ones_has_no_automatic_fix() {
    let mut t = t();
    let (_, r) = import(
        &mut t.s,
        "mixed",
        &format!(r#"{RECT}<circle cx="70" cy="70" r="0.4"/>"#),
    );
    let i = issue(&r["report"], "below_min_feature");
    assert_eq!(i["paths"], 1);
    assert_eq!(i["fixes"], json!([]));
    assert!(
        i["hint"]
            .as_str()
            .unwrap()
            .contains("remove the tiny shapes")
    );
}

#[test]
fn a_fill_without_area_is_ignored_by_object_outlines_and_cut_by_all_lines() {
    let mut t = t();
    let (id, r) = import(
        &mut t.s,
        "lines",
        &format!(r#"{RECT}<path d="M10 80 L90 80"/>"#),
    );
    well_formed(&r["report"]);
    let i = issue(&r["report"], "fill_ignored");
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["paths"], 1);
    assert_eq!(
        i["message"],
        "'lines': 1 filled shape has no area or is thinner than 0.01 mm, so the line mode Object outlines cuts nothing of it."
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Cut all lines");
    assert_eq!(fix["args"], json!({ "ids": [id], "mode": "all_lines" }));
    // job.preview names it too, and the plan still cuts the rectangle.
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["ready"], true);
    assert_eq!(codes(&p), ["fill_ignored"]);
    apply(&mut t.s, fix);
    assert_eq!(codes(&check(&mut t.s)), Vec::<String>::new());
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["issues"], json!([]));
    assert_eq!(p["toolpaths"], 2);
}

#[test]
fn a_file_larger_than_the_mat_scales_to_fit_in_one_click() {
    let mut t = t();
    let r = run(
        &mut t.s,
        "object.import_svg",
        json!({ "name": "big", "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="500mm" height="100mm" viewBox="0 0 500 100"><rect x="0" y="0" width="500" height="100"/></svg>"# }),
    );
    let id = r["id"].as_u64().unwrap();
    well_formed(&r["report"]);
    assert_eq!(codes(&r["report"]), ["larger_than_area"]);
    let i = issue(&r["report"], "larger_than_area");
    assert_eq!(i["severity"], "error");
    assert!(
        i["message"]
            .as_str()
            .unwrap()
            .starts_with("'big' is 500 x 100 mm, larger than the cutting area ("),
        "{i}"
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Scale to fit the mat");
    assert_eq!(fix["command"], "object.scale");
    assert_eq!(fix["args"]["anchor"], "top_left");
    apply(&mut t.s, fix);
    assert_eq!(codes(&check(&mut t.s)), Vec::<String>::new());
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["ready"], true, "{p}");
    let _ = id;
}

#[test]
fn an_object_off_the_mat_moves_onto_it() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "sq", RECT);
    run(
        &mut t.s,
        "object.move",
        json!({ "ids": [id], "dx_mm": -100.0 }),
    );
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "outside_area");
    assert_eq!(i["severity"], "error");
    assert_eq!(i["message"], "'sq' is outside the cutting area.");
    // job.preview says the same, as data, instead of failing.
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["ready"], false);
    assert_eq!(p["nothing_to_cut"], false);
    assert!(
        p["reason"]
            .as_str()
            .unwrap()
            .contains("outside the cutting area")
    );
    assert_eq!(codes(&p), ["outside_area"]);
    let fix = &issue(&p, "outside_area")["fixes"][0];
    assert_eq!(fix["label"], "Move onto the mat");
    assert_eq!(fix["command"], "object.move");
    apply(&mut t.s, fix);
    assert_eq!(codes(&check(&mut t.s)), Vec::<String>::new());
    assert_eq!(run(&mut t.s, "job.preview", json!({}))["ready"], true);
}

#[test]
fn a_shape_sticking_out_says_so() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "sq", RECT);
    run(
        &mut t.s,
        "object.move",
        json!({ "ids": [id], "x_mm": -10.0 }),
    );
    let c = check(&mut t.s);
    assert_eq!(
        issue(&c, "outside_area")["message"],
        "'sq' sticks out of the cutting area."
    );
}

#[test]
fn document_check_takes_ids() {
    let mut t = t();
    let (a, _) = import(&mut t.s, "a", RECT);
    let (b, _) = import(&mut t.s, "b", r#"<circle cx="80" cy="80" r="0.4"/>"#);
    assert_eq!(
        codes(&run(&mut t.s, "document.check", json!({ "ids": [a] }))),
        Vec::<String>::new()
    );
    let r = run(&mut t.s, "document.check", json!({ "ids": [b] }));
    assert_eq!(codes(&r), ["below_min_feature"]);
    assert_eq!(r["shapes"], 1);
    assert!(
        t.s.execute("document.check", json!({ "ids": [999] }), Origin::Agent)
            .is_err()
    );
}

#[test]
fn importing_several_files_reports_each_object() {
    let mut t = t();
    let dir = tempfile::tempdir().unwrap();
    let clean = dir.path().join("clean.svg");
    let dots = dir.path().join("dots.svg");
    std::fs::write(&clean, svg(RECT)).unwrap();
    std::fs::write(&dots, svg(r#"<circle cx="80" cy="80" r="0.4"/>"#)).unwrap();
    let r = run(&mut t.s, "object.import", json!({ "paths": [clean, dots] }));
    let ids = r["imported"].as_array().unwrap().clone();
    assert_eq!(r["report"]["shapes"], 2, "{r}");
    assert_eq!(codes(&r["report"]), ["below_min_feature"]);
    assert_eq!(
        issue(&r["report"], "below_min_feature")["object_ids"],
        json!([ids[1]])
    );
    // One file with path: the same report, and the new dot lies on the
    // first one.
    let one = run(&mut t.s, "object.import", json!({ "path": dots }));
    assert_eq!(
        codes(&one["report"]),
        ["below_min_feature", "objects_overlap"]
    );
}

#[test]
fn a_traced_image_reports_what_the_trace_did() {
    let mut t = t();
    // A white image: nothing to trace.
    let img = image::RgbImage::from_pixel(40, 40, image::Rgb([255, 255, 255]));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("blank.png");
    img.save(&path).unwrap();
    let r = run(&mut t.s, "object.import", json!({ "path": path }));
    well_formed(&r["report"]);
    let i = issue(&r["report"], "nothing_traced");
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["fixes"], json!([]));
    assert!(
        i["message"]
            .as_str()
            .unwrap()
            .starts_with("Nothing was traced")
    );
}

// ---------------------------------------------------------------- nothing to cut

fn preview(s: &mut Session) -> Value {
    let p = run(s, "job.preview", json!({}));
    well_formed(&p);
    p
}

#[test]
fn an_empty_document_has_nothing_to_cut_and_no_fix() {
    let mut t = t();
    let p = preview(&mut t.s);
    assert_eq!(p["ready"], false);
    assert_eq!(p["nothing_to_cut"], true);
    assert_eq!(p["toolpaths"], 0);
    assert_eq!(
        p["reason"],
        "Nothing to send: no visible object has cut paths."
    );
    let i = issue(&p, "empty_document");
    // The start of every project, not a fault: info, yet it stops the cut.
    assert_eq!(i["severity"], "info");
    assert_eq!(i["object_ids"], json!([]));
    assert_eq!(i["fixes"], json!([]));
    assert!(i["hint"].as_str().unwrap().contains("Import"));
    // job.send still refuses with the same words.
    assert!(t.s.execute("job.send", json!({}), Origin::User).is_err());
}

#[test]
fn hidden_and_skipped_objects_each_name_their_reason_and_fix() {
    let mut t = t();
    let (a, _) = import(&mut t.s, "a", RECT);
    let (b, _) = import(&mut t.s, "b", RECT);
    run(
        &mut t.s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    run(
        &mut t.s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    let p = preview(&mut t.s);
    assert_eq!(p["nothing_to_cut"], true);
    assert_eq!(codes(&p), ["hidden", "skipped"]);
    let hidden = issue(&p, "hidden");
    assert_eq!(
        hidden["message"],
        "'a' is hidden, and hidden objects are not cut."
    );
    assert_eq!(hidden["object_ids"], json!([a]));
    assert_eq!(
        hidden["fixes"][0]["args"],
        json!({ "ids": [a], "visible": true })
    );
    let skipped = issue(&p, "skipped");
    assert_eq!(
        skipped["message"],
        "'b' is set to Skip, so the job leaves it out."
    );
    apply(&mut t.s, &hidden["fixes"][0]);
    let p = preview(&mut t.s);
    assert_eq!(p["ready"], true, "{p}");
    run(
        &mut t.s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    apply(&mut t.s, &skipped["fixes"][0]);
    let p = preview(&mut t.s);
    assert_eq!(p["ready"], true, "{p}");
}

#[test]
fn only_fills_without_area_say_the_cut_mode_ignores_them() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "line", r#"<path d="M10 80 L90 80"/>"#);
    let p = preview(&mut t.s);
    assert_eq!(p["nothing_to_cut"], true);
    assert_eq!(codes(&p), ["fill_ignored"]);
    let i = issue(&p, "fill_ignored");
    assert_eq!(i["severity"], "error");
    assert_eq!(i["object_ids"], json!([id]));
    apply(&mut t.s, &i["fixes"][0]);
    assert_eq!(preview(&mut t.s)["ready"], true);
}

#[test]
fn a_job_too_tiny_to_move_the_plotter_scales_up() {
    let mut t = t();
    let (id, _) = import(
        &mut t.s,
        "speck",
        r#"<path d="M60 60 L60.02 60" stroke="black" fill="none"/>"#,
    );
    run(
        &mut t.s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines" }),
    );
    let p = preview(&mut t.s);
    assert_eq!(p["nothing_to_cut"], true);
    assert_eq!(codes(&p), ["too_small"]);
    let i = issue(&p, "too_small");
    assert_eq!(i["object_ids"], json!([id]));
    assert_eq!(i["fixes"][0]["command"], "object.scale");
    apply(&mut t.s, &i["fixes"][0]);
    assert_eq!(preview(&mut t.s)["ready"], true);
}

#[test]
fn a_ready_job_has_no_issues() {
    let mut t = t();
    import(&mut t.s, "sq", RECT);
    let p = preview(&mut t.s);
    assert_eq!(p["ready"], true);
    assert_eq!(p["nothing_to_cut"], false);
    assert_eq!(p["issues"], json!([]));
    assert!(p["toolpaths"].as_u64().unwrap() > 0);
}

#[test]
fn the_codes_are_documented_for_agents() {
    let desc = |id: &str| registry::get(id).unwrap().description();
    for code in flatcraft_engine::report::Code::ALL {
        assert!(
            desc("document.check").contains(code.as_str()),
            "{} is not in document.check",
            code.as_str()
        );
    }
    for id in ["object.import", "object.import_svg", "job.preview"] {
        assert!(desc(id).contains("document.check"), "{id}");
    }
}

// ---------------------------------------------------------------- fix round 1

fn area(s: &mut Session) -> [f64; 4] {
    let a = &run(s, "document.state", json!({}))["cutting_area_mm"];
    [
        a["x0"].as_f64().unwrap(),
        a["y0"].as_f64().unwrap(),
        a["x1"].as_f64().unwrap(),
        a["y1"].as_f64().unwrap(),
    ]
}

/// An object a hair (half the area slack) wider or taller than the
/// cutting area, off the mat: it counts as fitting, and the move fix
/// clamps it in without a panic.
#[test]
fn an_object_a_hair_wider_than_the_area_moves_without_a_panic() {
    for wide in [true, false] {
        let mut t = t();
        let (id, _) = import(&mut t.s, "sq", RECT);
        let [x0, y0, x1, y1] = area(&mut t.s);
        let size = if wide {
            json!({ "ids": [id], "width_mm": x1 - x0 + SLACK / 2.0, "keep_aspect": false })
        } else {
            json!({ "ids": [id], "height_mm": y1 - y0 + SLACK / 2.0, "keep_aspect": false })
        };
        run(&mut t.s, "object.scale", size);
        let off = if wide {
            json!({ "ids": [id], "dy_mm": 1000.0 })
        } else {
            json!({ "ids": [id], "dx_mm": 1000.0 })
        };
        run(&mut t.s, "object.move", off);
        let c = check(&mut t.s);
        assert_eq!(codes(&c), ["outside_area"], "{c}");
        let p = preview(&mut t.s);
        assert_eq!(p["ready"], false);
        assert_eq!(codes(&p), ["outside_area"]);
        let e =
            t.s.execute("job.send", json!({}), Origin::User)
                .unwrap_err();
        assert_eq!(
            e.to_string(),
            "Refused: These objects are outside the cutting area: sq. Move or scale them, or pick a bigger mat."
        );
        apply(&mut t.s, &issue(&c, "outside_area")["fixes"][0]);
        assert_eq!(codes(&check(&mut t.s)), Vec::<String>::new());
        assert_eq!(preview(&mut t.s)["ready"], true);
    }
}

/// Applies the first offered fix until none is offered; returns the steps.
fn fix_until_done(s: &mut Session, limit: usize) -> usize {
    for step in 0..=limit {
        let c = check(s);
        let p = run(s, "job.preview", json!({}));
        let fix = issues(&c)
            .into_iter()
            .chain(issues(&p))
            .flat_map(|i| i["fixes"].as_array().cloned().unwrap_or_default())
            .next();
        match fix {
            Some(f) => apply(s, &f),
            None => return step,
        }
    }
    panic!("fixes did not end within {limit} steps: {}", check(s));
}

const TRIANGLE: &str = r#"<path d="M10 10 L40 10 L25 40"/>"#;
const FLAT: &str = r#"<path d="M10 80 L90 80"/>"#;

#[test]
fn open_paths_and_fill_ignored_never_undo_each_other() {
    for mode in ["all_lines", "object_outlines"] {
        let mut t = t();
        let (id, _) = import(&mut t.s, "mix", &format!("{TRIANGLE}{FLAT}"));
        run(
            &mut t.s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": mode }),
        );
        let c = check(&mut t.s);
        // The fix that would raise the other issue is withheld, with a hint.
        let code = if mode == "all_lines" {
            "open_paths"
        } else {
            "fill_ignored"
        };
        let i = issue(&c, code);
        assert_eq!(i["fixes"], json!([]), "{i}");
        assert!(i["hint"].as_str().unwrap().contains("own object"), "{i}");
        assert!(fix_until_done(&mut t.s, 8) <= 8);
    }
}

/// An object 1.5 times the slack wider (or taller) than the area: more
/// than the slack, so it is larger than the area and "Scale to fit"
/// resolves it.
#[test]
fn an_object_just_over_the_slack_scales_to_fit() {
    for wide in [true, false] {
        let mut t = t();
        hair_off_the_mat(&mut t.s, wide, 1.5 * SLACK);
        let c = check(&mut t.s);
        assert_eq!(codes(&c), ["larger_than_area"], "{c}");
        let p = preview(&mut t.s);
        assert_eq!(codes(&p), ["larger_than_area"], "{p}");
        // Scale to fit, then (it is off the mat) move onto it.
        assert!(fix_until_done(&mut t.s, 4) <= 2);
        assert_eq!(codes(&check(&mut t.s)), Vec::<String>::new());
        assert_eq!(preview(&mut t.s)["ready"], true);
    }
}

/// Imports a square, makes it `over` mm wider (or taller) than the area
/// and moves it off the mat the other way.
fn hair_off_the_mat(s: &mut Session, wide: bool, over: f64) -> u64 {
    let (id, _) = import(s, "sq", RECT);
    let [x0, y0, x1, y1] = area(s);
    let size = if wide {
        json!({ "ids": [id], "width_mm": x1 - x0 + over, "keep_aspect": false })
    } else {
        json!({ "ids": [id], "height_mm": y1 - y0 + over, "keep_aspect": false })
    };
    run(s, "object.scale", size);
    let off = if wide {
        json!({ "ids": [id], "dy_mm": 1000.0 })
    } else {
        json!({ "ids": [id], "dx_mm": 1000.0 })
    };
    run(s, "object.move", off);
    id
}

#[test]
fn a_group_too_large_for_the_mat_gets_one_scale_to_fit_in_preview() {
    let mut t = t();
    let r = run(
        &mut t.s,
        "object.import_svg",
        json!({ "name": "big", "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="500mm" height="100mm" viewBox="0 0 500 100"><rect width="500" height="100"/></svg>"# }),
    );
    let id = r["id"].as_u64().unwrap();
    run(
        &mut t.s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    );
    let p = preview(&mut t.s);
    let large: Vec<Value> = issues(&p)
        .into_iter()
        .filter(|i| i["code"] == "larger_than_area")
        .collect();
    assert_eq!(large.len(), 1, "{p}");
    assert_eq!(large[0]["object_ids"].as_array().unwrap().len(), 3);
}

#[test]
fn offered_fixes_always_come_to_an_end() {
    // Objects a hair over the area, between the slacks and beyond.
    for over in [SLACK / 2.0, SLACK, 1.5 * SLACK, 2.5 * SLACK] {
        for wide in [true, false] {
            let mut t = t();
            hair_off_the_mat(&mut t.s, wide, over);
            assert!(fix_until_done(&mut t.s, 10) <= 10, "{over} {wide}");
            assert_eq!(
                codes(&check(&mut t.s)),
                Vec::<String>::new(),
                "{over} {wide}"
            );
        }
    }
    let bodies = [
        format!("{TRIANGLE}{FLAT}"),
        format!("{TRIANGLE}{FLAT}{FRAME}"),
        format!(
            r#"{TRIANGLE}<path d="M60 10 H90 V40 H60 V10.4" fill="none" stroke="black" stroke-width="0.2"/>"#
        ),
        r#"<circle cx="10" cy="10" r="0.3"/><circle cx="95" cy="95" r="0.3"/>"#.to_string(),
        format!("{FRAME}{FLAT}"),
    ];
    for body in &bodies {
        for mode in ["all_lines", "object_outlines"] {
            let mut t = t();
            let (id, _) = import(&mut t.s, "mix", body);
            run(
                &mut t.s,
                "object.set_cut_options",
                json!({ "ids": [id], "mode": mode }),
            );
            run(
                &mut t.s,
                "object.move",
                json!({ "ids": [id], "dx_mm": -150.0 }),
            );
            assert!(fix_until_done(&mut t.s, 10) <= 10, "{body} {mode}");
        }
    }
}

const FRAME: &str =
    r#"<rect x="60" y="60" width="30" height="30" fill="none" stroke="black" stroke-width="1"/>"#;

/// Cuts every stroke of object `id` around its outline: the person's own
/// choice, so a thin stroke becomes a hairline the report names.
fn outline_strokes(s: &mut Session, id: u64) {
    run(
        s,
        "object.set_cut_options",
        json!({ "ids": [id], "strokes": "outline" }),
    );
}

#[test]
fn object_outlines_is_offered_for_filled_shapes_even_with_gaps() {
    let mut t = t();
    let (id, _) = import(
        &mut t.s,
        "both",
        &format!(
            r#"{TRIANGLE}<path d="M60 10 H90 V40 H60 V10.4" fill="none" stroke="black" stroke-width="0.2"/>"#
        ),
    );
    run(
        &mut t.s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines" }),
    );
    let i = issue(&check(&mut t.s), "open_paths");
    assert_eq!(i["paths"], 2);
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Use object outlines");
    assert!(
        fix["description"]
            .as_str()
            .unwrap()
            .contains("1 shape with a gap stay")
    );
    apply(&mut t.s, fix);
    let i = issue(&check(&mut t.s), "open_paths");
    assert_eq!(i["paths"], 1);
    assert_eq!(i["fixes"], json!([]));
}

#[test]
fn reload_relink_and_retrace_return_the_report() {
    let mut t = t();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("frame.svg");
    std::fs::write(&file, svg(RECT)).unwrap();
    let id = run(&mut t.s, "object.import", json!({ "path": file }))["id"]
        .as_u64()
        .unwrap();
    outline_strokes(&mut t.s, id);
    // The file changes: now it has a dashed line and a hairline frame.
    let dashed = format!(
        r#"<path d="M10 10 H90" fill="none" stroke="black" stroke-width="0.2" stroke-dasharray="0 1"/>{FRAME}"#
    );
    std::fs::write(&file, svg(&dashed)).unwrap();
    let r = run(&mut t.s, "object.reload", json!({ "ids": [id] }));
    well_formed(&r["report"]);
    assert_eq!(codes(&r["report"]), ["dashes_unusable", "hairline"], "{r}");
    // Relink to another copy of the file.
    let other = dir.path().join("moved.svg");
    std::fs::write(&other, svg(RECT)).unwrap();
    let r = run(
        &mut t.s,
        "object.relink",
        json!({ "id": id, "path": other }),
    );
    assert_eq!(r["report"]["issues"], json!([]), "{r}");
    assert_eq!(r["report"]["shapes"], 1);
    // Retrace a blank image.
    let img = image::RgbImage::from_pixel(40, 40, image::Rgb([255, 255, 255]));
    let png = dir.path().join("blank.png");
    img.save(&png).unwrap();
    let rid = run(&mut t.s, "object.import", json!({ "path": png }))["id"]
        .as_u64()
        .unwrap();
    let r = run(
        &mut t.s,
        "object.retrace",
        json!({ "id": rid, "settings": { "threshold": 100 } }),
    );
    assert_eq!(codes(&r["report"]), ["nothing_traced"], "{r}");
}

#[test]
fn a_fix_of_linked_copies_names_every_member() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "frame", FRAME);
    outline_strokes(&mut t.s, id);
    let r = run(
        &mut t.s,
        "object.copies",
        json!({ "id": id, "count": 2, "linked": true }),
    );
    let _ = r;
    let ids: Vec<u64> = run(&mut t.s, "document.state", json!({}))["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    let c = check(&mut t.s);
    // One issue for the group, not one per copy.
    let hair: Vec<Value> = issues(&c)
        .into_iter()
        .filter(|i| i["code"] == "hairline")
        .collect();
    assert_eq!(hair.len(), 1, "{c}");
    assert_eq!(hair[0]["object_ids"], json!(ids));
    let fix = &hair[0]["fixes"][0];
    assert!(
        fix["description"]
            .as_str()
            .unwrap()
            .ends_with("This object and its linked copies change together.")
    );
    apply(&mut t.s, fix);
    for o in run(&mut t.s, "document.state", json!({}))["objects"]
        .as_array()
        .unwrap()
    {
        assert_eq!(o["cut"]["strokes"], "centre_line");
    }
    assert!(!codes(&check(&mut t.s)).contains(&"hairline".to_string()));
}

#[test]
fn a_job_that_cannot_be_cut_still_carries_its_warnings() {
    let mut t = t();
    let (a, _) = import(&mut t.s, "a", RECT);
    run(
        &mut t.s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    let p = preview(&mut t.s);
    assert_eq!(p["ready"], false);
    assert_eq!(p["warnings"], json!(["'a' is hidden and will not be cut."]));
}

/// Each fix is exactly one undo step, and undoing it brings the issue back.
#[test]
fn each_fix_is_one_undo_step() {
    let undo = |s: &Session| s.doc().undo.undo_len();
    type Setup = Box<dyn Fn(&mut Session)>;
    let cases: Vec<(&str, Setup)> = vec![
        (
            "hairline",
            Box::new(|s| {
                let (id, _) = import(s, "frame", FRAME);
                outline_strokes(s, id);
            }),
        ),
        (
            "fill_ignored",
            Box::new(|s| {
                import(s, "lines", &format!("{RECT}{FLAT}"));
            }),
        ),
        (
            "below_min_feature",
            Box::new(|s| {
                import(s, "dot", r#"<circle cx="20" cy="20" r="0.4"/>"#);
            }),
        ),
        (
            "outside_area",
            Box::new(|s| {
                let (id, _) = import(s, "sq", RECT);
                run(s, "object.move", json!({ "ids": [id], "dx_mm": -100.0 }));
            }),
        ),
        (
            "larger_than_area",
            Box::new(|s| {
                run(
                    s,
                    "object.import_svg",
                    json!({ "name": "big", "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="500mm" height="100mm" viewBox="0 0 500 100"><rect width="500" height="100"/></svg>"# }),
                );
            }),
        ),
    ];
    for (code, setup) in cases {
        let mut t = t();
        setup(&mut t.s);
        let fix = issue(&check(&mut t.s), code)["fixes"][0].clone();
        let before = undo(&t.s);
        apply(&mut t.s, &fix);
        assert_eq!(undo(&t.s), before + 1, "{code}");
        assert!(
            !codes(&check(&mut t.s)).contains(&code.to_string()),
            "{code}"
        );
        run(&mut t.s, "edit.undo", json!({}));
        assert!(
            codes(&check(&mut t.s)).contains(&code.to_string()),
            "{code}"
        );
    }
    // Nothing-to-cut fixes too.
    let mut t = t();
    let (a, _) = import(&mut t.s, "a", RECT);
    run(
        &mut t.s,
        "object.set_cut",
        json!({ "ids": [a], "cut": false }),
    );
    let fix = issue(&preview(&mut t.s), "skipped")["fixes"][0].clone();
    let before = undo(&t.s);
    apply(&mut t.s, &fix);
    assert_eq!(undo(&t.s), before + 1);
}

// ---------------------------------------------------------------- pairs of objects

/// Two 30 mm squares side by side, `gap` mm apart; returns their ids.
fn two_squares(s: &mut Session, gap: f64) -> (u64, u64) {
    let (a, _) = import(s, "left", RECT);
    let (b, _) = import(
        s,
        "right",
        &format!(
            r#"<rect x="{}" y="20" width="30" height="30"/>"#,
            50.0 + gap
        ),
    );
    (a, b)
}

/// The pair hints that are not hidden.
fn pair_codes(v: &Value) -> Vec<String> {
    issues(v)
        .iter()
        .filter(|i| i["hidden"] != true)
        .map(|i| i["code"].as_str().unwrap().to_string())
        .filter(|c| c.starts_with("objects_"))
        .collect()
}

#[test]
fn objects_closer_than_the_minimum_feature_are_a_hint() {
    let mut t = self::t();
    let (a, b) = two_squares(&mut t.s, 0.3);
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "objects_close");
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["object_ids"], json!([a, b]));
    assert_eq!(
        i["message"],
        "'left' and 'right' are only 0.3 mm apart. The strip between them is too thin to cut cleanly or to weed (peel the waste away), and the blade may tear it."
    );
    let labels: Vec<&str> = i["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Move apart", "Ignore for this object pair"]);
    assert_eq!(
        i["hint"],
        "Close shaves can be part of the design. If they are not, move the objects at least 1.5 mm apart, the narrowest strip this blade cuts cleanly. If they are, hide this hint for the pair."
    );
    // The import report of the second object names the pair too.
    let mut t = self::t();
    let (_, _) = import(&mut t.s, "left", RECT);
    let (_, r) = import(
        &mut t.s,
        "right",
        r#"<rect x="50.3" y="20" width="30" height="30"/>"#,
    );
    assert_eq!(pair_codes(&r["report"]), ["objects_close"], "{r}");

    let mut t = self::t();
    two_squares(&mut t.s, 2.0);
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());
}

#[test]
fn overlapping_objects_are_a_hint() {
    let mut t = self::t();
    let (a, b) = two_squares(&mut t.s, -5.0);
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "objects_overlap");
    assert_eq!(i["severity"], "info");
    assert_eq!(i["object_ids"], json!([a, b]));
    assert_eq!(
        i["message"],
        "'left' and 'right' overlap, so the knife cuts through both."
    );
    // Merging welds the two filled squares into one piece, so it is
    // offered first.
    assert_eq!(i["fixes"][0]["label"], "Merge into one outline");
    assert_eq!(i["fixes"][1]["label"], "Ignore for this object pair");
    assert_eq!(pair_codes(&c), ["objects_overlap"]);
    // One inside the other, no line crossing: an overlap too.
    let mut t = self::t();
    import(&mut t.s, "big", RECT);
    import(
        &mut t.s,
        "small",
        r#"<rect x="30" y="30" width="5" height="5"/>"#,
    );
    assert_eq!(pair_codes(&check(&mut t.s)), ["objects_overlap"]);
}

/// Puts `b` into a new step after the first, with `step` set on the first
/// step and `next` on the new one.
fn second_step(s: &mut Session, b: u64, step: Value, next: Value) {
    run(s, "steps.add", json!({ "ids": [b] }));
    for (id, more) in [(1, step), (2, next)] {
        let mut p = json!({ "id": id });
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        run(s, "steps.set", p);
    }
}

/// Two objects are a pair only when they lie on one sheet: in one step, or
/// in two whose sheet is the same or that the mat stays in between.
#[test]
fn objects_on_two_sheets_are_no_pair() {
    let none = Vec::<String>::new();
    let red = json!({ "material_colour": "#FF0000", "mat_stays_loaded": false });
    let blue = json!({ "material_colour": "#0000FF" });
    let out = json!({ "mat_stays_loaded": false });
    for (gap, code) in [(-5.0, "objects_overlap"), (0.3, "objects_close")] {
        let codes = |step: Value, next: Value| {
            let mut t = self::t();
            let (_, b) = two_squares(&mut t.s, gap);
            second_step(&mut t.s, b, step, next);
            pair_codes(&check(&mut t.s))
        };
        // Another colour, another material, and the mat comes out.
        assert_eq!(codes(red.clone(), blue.clone()), none, "{code}");
        let card = json!({ "material_id": "heat-transfer-vinyl" });
        assert_eq!(codes(out.clone(), card.clone()), none, "{code}");
        // The mixed colours of a split beside a colour.
        let mixed = json!({ "name": "Mixed colours" });
        assert_eq!(codes(red.clone(), mixed.clone()), none, "{code}");
        // The same sheet again.
        assert_eq!(codes(out.clone(), json!({})), [code]);
        assert_eq!(codes(out.clone(), mixed), [code]);
        let alike = json!({ "material_colour": "#ED1C24" });
        assert_eq!(codes(red.clone(), alike), [code]);
        // Nobody knows the colour of the second sheet.
        assert_eq!(codes(red.clone(), json!({})), [code]);
        // The mat stays in, so both are cut from what lies on it.
        let stays = json!({ "material_colour": "#FF0000" });
        assert_eq!(codes(stays, blue.clone()), [code]);
        assert_eq!(codes(json!({}), card), [code]);
    }
}

/// Merging works among the objects of one step only, so it is not offered
/// across steps.
#[test]
fn merging_is_offered_in_one_step_only() {
    let mut t = self::t();
    let (_, b) = two_squares(&mut t.s, -5.0);
    second_step(&mut t.s, b, json!({}), json!({}));
    let i = issue(&check(&mut t.s), "objects_overlap");
    assert_eq!(i["fixes"].as_array().unwrap().len(), 1, "{i}");
    assert_eq!(i["fixes"][0]["label"], "Ignore for this object pair");
}

/// A pen cuts through nothing and tears no strip.
#[test]
fn a_pen_draws_over_what_overlaps() {
    let mut t = self::t();
    two_squares(&mut t.s, -5.0);
    run(&mut t.s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "objects_overlap");
    assert_eq!(
        i["message"],
        "'left' and 'right' overlap, so the pen draws both, one over the other."
    );
    let merge = &i["fixes"][0];
    assert_eq!(merge["label"], "Merge into one outline");
    assert_eq!(
        merge["description"],
        "Sets both objects to Merged outline, so they are drawn as one shape: one line around both and none where they overlap. One undo step."
    );
    apply(&mut t.s, merge);
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());

    let none = Vec::<String>::new();
    let pen = json!({ "tool": "pen" });
    // Two close lines, a pen and a blade, two pens.
    let mut t = self::t();
    two_squares(&mut t.s, 0.3);
    run(&mut t.s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(pair_codes(&check(&mut t.s)), none);
    for next in [json!({}), pen.clone()] {
        for gap in [-5.0, 0.3] {
            let mut t = self::t();
            let (_, b) = two_squares(&mut t.s, gap);
            second_step(&mut t.s, b, pen.clone(), next.clone());
            assert_eq!(pair_codes(&check(&mut t.s)), none, "{next} {gap}");
        }
    }
}

#[test]
fn move_apart_clears_the_hint_in_one_undo_step() {
    let mut t = self::t();
    let (_, b) = two_squares(&mut t.s, 0.3);
    let c = check(&mut t.s);
    let fix = issue(&c, "objects_close")["fixes"][0].clone();
    assert_eq!(fix["command"], "object.move");
    assert_eq!(fix["args"]["ids"], json!([b]));
    let undo = t.s.doc().undo.undo_len();
    apply(&mut t.s, &fix);
    assert_eq!(t.s.doc().undo.undo_len(), undo + 1);
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());
    // Absolute: running it again changes nothing.
    apply(&mut t.s, &fix);
    assert_eq!(t.s.doc().undo.undo_len(), undo + 1);
    run(&mut t.s, "edit.undo", json!({}));
    assert_eq!(pair_codes(&check(&mut t.s)), ["objects_close"]);
}

#[test]
fn move_apart_is_not_offered_when_every_way_is_blocked() {
    let mut t = self::t();
    let [_, y0, x1, _] = area(&mut t.s);
    let mut square = |name: &str, x: f64, y: f64| {
        let (id, _) = import(&mut t.s, name, RECT);
        run(
            &mut t.s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
        );
        id
    };
    // b in the top right corner of the cutting area, a 0.3 mm to its left,
    // e 2 mm left of a and d 2 mm below b: right and up leave the area,
    // left and down land on e or d.
    square("b", x1 - 30.0, y0);
    square("a", x1 - 60.3, y0);
    square("e", x1 - 92.3, y0);
    square("d", x1 - 30.0, y0 + 32.0);
    let c = check(&mut t.s);
    let close: Vec<Value> = issues(&c)
        .into_iter()
        .filter(|i| i["code"] == "objects_close")
        .collect();
    assert_eq!(close.len(), 1, "{c}");
    let labels: Vec<&str> = close[0]["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["Ignore for this object pair"], "{c}");
}

#[test]
fn move_apart_picks_a_way_that_makes_no_new_pair() {
    let mut t = self::t();
    let (_, b) = two_squares(&mut t.s, 0.3);
    // c 2 mm right of b: a move to the right would bring b close to c.
    import(
        &mut t.s,
        "c",
        r#"<rect x="82.3" y="20" width="30" height="30"/>"#,
    );
    let c = check(&mut t.s);
    assert_eq!(pair_codes(&c), ["objects_close"], "{c}");
    let fix = issue(&c, "objects_close")["fixes"][0].clone();
    assert_eq!(fix["label"], "Move apart");
    assert_eq!(fix["args"]["ids"], json!([b]));
    assert!(
        fix["description"].as_str().unwrap().contains(" down, "),
        "{fix}"
    );
    apply(&mut t.s, &fix);
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());
}

#[test]
fn ignoring_a_pair_is_kept_in_the_project() {
    let mut t = self::t();
    let (a, b) = two_squares(&mut t.s, -5.0);
    let c = check(&mut t.s);
    let fix = issue(&c, "objects_overlap")["fixes"][1].clone();
    assert_eq!(fix["command"], "document.ignore_issue");
    let undo = t.s.doc().undo.undo_len();
    apply(&mut t.s, &fix);
    assert_eq!(t.s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert!(t.s.doc().dirty);
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());
    // Saved and opened again, the pair stays ignored.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pair.flatcraft");
    run(&mut t.s, "project.save", json!({ "path": path }));
    let mut t2 = self::t();
    run(&mut t2.s, "project.open", json!({ "path": path }));
    assert_eq!(pair_codes(&check(&mut t2.s)), Vec::<String>::new());
    assert!(t2.s.doc().document.is_ignored("objects_overlap", b, a));
    // Undo brings the hint back; ignore false too.
    run(&mut t.s, "edit.undo", json!({}));
    assert_eq!(pair_codes(&check(&mut t.s)), ["objects_overlap"]);
    run(&mut t.s, "edit.redo", json!({}));
    run(
        &mut t.s,
        "document.ignore_issue",
        json!({ "code": "objects_overlap", "object_ids": [b, a], "ignore": false }),
    );
    assert_eq!(pair_codes(&check(&mut t.s)), ["objects_overlap"]);
    // Nothing that is left out of the cut, only objects.
    for bad in [
        json!({ "code": "thin_slivers", "object_ids": [a, b] }),
        json!({ "code": "objects_close", "object_ids": [a, a] }),
        json!({ "code": "objects_close", "object_ids": [a, 999] }),
    ] {
        assert!(
            t.s.execute("document.ignore_issue", bad.clone(), Origin::Agent)
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn overlapping_objects_plan_and_send_normally() {
    let mut t = self::t();
    two_squares(&mut t.s, -5.0);
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["ready"], true, "{p}");
    assert_eq!(p["issues"], json!([]), "{p}");
    let r = run(&mut t.s, "job.send", json!({}));
    assert!(r["bytes_sent"].as_u64().unwrap() > 0, "{r}");
    let mut t = self::t();
    two_squares(&mut t.s, 0.3);
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["ready"], true, "{p}");
    assert_eq!(p["issues"], json!([]), "{p}");
}

#[test]
fn a_pair_in_different_groups_moves_with_its_group() {
    // In different groups, the second one's group moves with it.
    let mut t = self::t();
    let (a, b) = two_squares(&mut t.s, 0.3);
    let (c3, _) = import(
        &mut t.s,
        "far",
        r#"<rect x="85" y="20" width="5" height="5"/>"#,
    );
    let g = run(&mut t.s, "object.group", json!({ "ids": [b, c3] }))["group_id"].clone();
    let c = check(&mut t.s);
    let fix = issue(&c, "objects_close")["fixes"][0].clone();
    assert!(g.is_u64(), "{g}");
    assert_eq!(fix["args"]["ids"], json!([g]));
    assert!(
        fix["description"]
            .as_str()
            .unwrap()
            .starts_with("Moves 'right' and the rest of its group"),
        "{fix}"
    );
    apply(&mut t.s, &fix);
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());
    let _ = a;
}

/// Hidden and skipped objects are not on the sheet: no pair hints.
#[test]
fn hidden_and_skipped_objects_form_no_pairs() {
    let mut t = self::t();
    let (a, b) = two_squares(&mut t.s, -5.0);
    run(
        &mut t.s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());
    run(
        &mut t.s,
        "object.set_visible",
        json!({ "ids": [a], "visible": true }),
    );
    run(
        &mut t.s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    assert_eq!(pair_codes(&check(&mut t.s)), Vec::<String>::new());
}

/// A stroke wide enough to show as a band, but under the Auto threshold,
/// is cut once along its middle: the report says so, as a hint.
#[test]
fn strokes_cut_once_lose_their_width_out_loud() {
    let frame = |w: f64| {
        format!(
            r#"<rect x="20" y="20" width="30" height="30" fill="none" stroke="black" stroke-width="{w}"/>"#
        )
    };
    let mut t = self::t();
    let (id, r) = import(&mut t.s, "frame", &frame(1.0));
    well_formed(&r["report"]);
    let i = issue(&r["report"], "strokes_cut_once");
    assert_eq!(i["severity"], "info");
    assert_eq!(i["object_ids"], json!([id]));
    assert_eq!(
        i["message"],
        "'frame': 1 stroke is thinner than 1.5 mm, so it is cut once along its middle. Outline it if you want the stroke width as vinyl."
    );
    assert_eq!(i["fixes"], json!([]));
    run(
        &mut t.s,
        "object.set_cut_options",
        json!({ "ids": [id], "strokes": "outline" }),
    );
    let c = check(&mut t.s);
    assert!(!codes(&c).contains(&"strokes_cut_once".to_string()), "{c}");
    for w in [0.3, 2.0] {
        let mut t = self::t();
        let (_, r) = import(&mut t.s, "frame", &frame(w));
        assert!(
            !codes(&r["report"]).contains(&"strokes_cut_once".to_string()),
            "{w}: {r}"
        );
    }
}

/// A move that turns a close neighbour into an overlapping one makes a
/// new problem: that direction is not offered.
#[test]
fn move_apart_never_pushes_into_a_close_neighbour() {
    let mut t = self::t();
    let (_, b) = two_squares(&mut t.s, 0.3);
    // c 1 mm right of b: already close; moving b 1.2 mm right would
    // put it over c.
    import(
        &mut t.s,
        "c",
        r#"<rect x="81.3" y="20" width="30" height="30"/>"#,
    );
    let c = check(&mut t.s);
    let fix = issues(&c)
        .into_iter()
        .find(|i| i["code"] == "objects_close" && i["object_ids"][1] == b)
        .and_then(|i| i["fixes"].as_array().unwrap().first().cloned())
        .unwrap();
    assert_eq!(fix["label"], "Move apart", "{c}");
    assert!(
        !fix["description"]
            .as_str()
            .unwrap()
            .contains("to the right"),
        "{fix}"
    );
}

/// A deleted object takes its ignored pairs with it, in the same undo step.
#[test]
fn deleting_an_object_forgets_its_ignored_pairs() {
    let mut t = self::t();
    let (a, b) = two_squares(&mut t.s, -5.0);
    run(
        &mut t.s,
        "document.ignore_issue",
        json!({ "code": "objects_overlap", "object_ids": [a, b] }),
    );
    assert_eq!(t.s.doc().document.ignored_pairs.len(), 1);
    run(&mut t.s, "object.delete", json!({ "ids": [b] }));
    assert!(t.s.doc().document.ignored_pairs.is_empty());
    run(&mut t.s, "edit.undo", json!({}));
    assert_eq!(t.s.doc().document.ignored_pairs.len(), 1);
}

/// Six letters set close in one group: one hint for the group, not
/// fifteen; Ignore for this group clears it in one undo step; a loose
/// object near the group still gets its own pair hint.
#[test]
fn close_objects_in_one_group_are_one_hint() {
    let mut t = self::t();
    let mut ids = Vec::new();
    for k in 0..6 {
        let x = 10.0 + f64::from(k) * 8.5;
        let (id, _) = import(
            &mut t.s,
            &format!("letter {k}"),
            &format!(r#"<rect x="{x}" y="20" width="8" height="12"/>"#),
        );
        ids.push(id);
    }
    let g = run(&mut t.s, "object.group", json!({ "ids": ids }))["group_id"]
        .as_u64()
        .unwrap();
    run(
        &mut t.s,
        "object.rename",
        json!({ "id": g, "name": "Word" }),
    );
    // A loose square 0.4 mm below the last letter.
    let (loose, _) = import(
        &mut t.s,
        "loose",
        r#"<rect x="54.5" y="32.4" width="6" height="8"/>"#,
    );
    let c = check(&mut t.s);
    well_formed(&c);
    let groups: Vec<Value> = issues(&c)
        .into_iter()
        .filter(|i| i["code"] == "group_objects_close")
        .collect();
    assert_eq!(groups.len(), 1, "{c}");
    let i = &groups[0];
    assert_eq!(i["severity"], "info");
    assert_eq!(i["paths"], 5);
    assert_eq!(
        i["message"],
        "5 pairs of objects in 'Word' are very close or overlap."
    );
    assert_eq!(i["object_ids"], json!(ids));
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Ignore for this group");
    // The loose square and the last letter: a pair hint of their own.
    let pairs: Vec<Value> = issues(&c)
        .into_iter()
        .filter(|i| i["code"] == "objects_close")
        .collect();
    assert_eq!(pairs.len(), 1, "{c}");
    assert_eq!(pairs[0]["object_ids"], json!([ids[5], loose]));

    let undo = t.s.doc().undo.undo_len();
    apply(&mut t.s, fix);
    assert_eq!(t.s.doc().undo.undo_len(), undo + 1);
    let c = check(&mut t.s);
    assert_eq!(pair_codes(&c), ["objects_close"], "{c}");
    assert_eq!(issue(&c, "group_objects_close")["hidden"], true, "{c}");
    run(&mut t.s, "edit.undo", json!({}));
    let c = check(&mut t.s);
    assert!(
        codes(&c).contains(&"group_objects_close".to_string()),
        "{c}"
    );
    // Redo, then ungroup: the ignored group is gone with the group.
    run(&mut t.s, "edit.redo", json!({}));
    assert_eq!(t.s.doc().document.ignored_groups.len(), 1);
    run(&mut t.s, "object.ungroup", json!({ "ids": [g] }));
    assert!(t.s.doc().document.ignored_groups.is_empty());
    run(&mut t.s, "edit.undo", json!({}));
    assert_eq!(t.s.doc().document.ignored_groups.len(), 1);
}

// ---------------------------------------------------------------- test patterns

const PATTERN_HINT: &str = "Test patterns must be cut at their true size, so they are never scaled. Make the test pattern narrower in its panel, switch tests off, or pick a bigger mat or a wider material.";

/// The width of the cutting area, as `document.state` says.
fn area_width(s: &mut Session) -> f64 {
    let state = run(s, "document.state", json!({}));
    let a = &state["cutting_area_mm"];
    a["x1"].as_f64().unwrap() - a["x0"].as_f64().unwrap()
}

#[test]
fn a_too_wide_pattern_offers_fit_the_width() {
    let mut t = t();
    let width = area_width(&mut t.s);
    assert!((width - 294.8).abs() < 1e-9, "{width}");
    let r = run(&mut t.s, "tools.test_patterns", json!({ "width_mm": 400 }));
    let id = r["id"].as_u64().unwrap();
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "larger_than_area");
    assert_eq!(i["severity"], "error");
    assert_eq!(i["hint"], PATTERN_HINT);
    let fixes = i["fixes"].as_array().unwrap();
    assert_eq!(fixes.len(), 1, "{i}");
    let fix = &fixes[0];
    assert_eq!(fix["label"], flatcraft_engine::report::FIT_PATTERN_WIDTH);
    assert_eq!(fix["label"], "Fit the width");
    assert_eq!(fix["command"], "object.set_test_pattern");
    assert_eq!(fix["args"], json!({ "id": id, "width_mm": width }));
    apply(&mut t.s, fix);
    let c = check(&mut t.s);
    assert!(!codes(&c).contains(&"larger_than_area".to_string()), "{c}");
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["ready"], true, "{p}");
}

/// A session on a roll `width` mm wide (5 mm inset each side, as the roll
/// is not calibrated).
fn narrow_roll(width: f64) -> T {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("narrow.toml"),
        format!(
            "id = \"narrow\"\nname = \"Narrow\"\ninherits = \"silhouette-cameo-2\"\n\
             media = [{{ id = \"roll\", name = \"Roll\", kind = \"NoMat\", width_mm = {width:.1}, \
             height_mm = 1000.0, calibrated = false, grid = {{ origin_x_mm = 0.0, \
             origin_y_mm = 0.0, width_mm = {width:.1}, height_mm = 1000.0 }} }}]\n"
        ),
    )
    .unwrap();
    let mut s = session(&dir, &out);
    run(&mut s, "job.set_plotter", json!({ "id": "narrow" }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    T {
        s,
        _dir: dir,
        _out: out,
    }
}

#[test]
fn a_pattern_that_cannot_fit_offers_no_fix() {
    let mut t = narrow_roll(100.0);
    // As Layout has it: at the origin the whole job gets one issue.
    run(&mut t.s, "job.set_start_at_origin", json!({ "on": false }));
    let width = area_width(&mut t.s);
    let r = run(&mut t.s, "tools.test_patterns", json!({}));
    // Held at its smallest, still wider than the area.
    let min = r["min_width_mm"].as_f64().unwrap();
    assert!(min > width, "{min} {width}");
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "larger_than_area");
    assert_eq!(i["hint"], PATTERN_HINT);
    assert!(i["fixes"].as_array().unwrap().is_empty(), "{i}");
    let p = run(&mut t.s, "job.preview", json!({}));
    assert_eq!(p["ready"], false, "{p}");
}

// ---------------------------------------------------------------- line styles

/// A 30 mm square with a 10 mm hole (ring 1, shape 1 hole 1), at `x`, `x`.
fn square_o(x: f64) -> String {
    format!(
        r#"<path fill-rule="evenodd" d="M{x} {x}h30v30h-30Z M{h} {h}v10h10v-10Z"/>"#,
        h = x + 10.0
    )
}

const HOLE: usize = 1;

fn hole_ref() -> Value {
    json!([{ "shape": 1, "hole": 1 }])
}

fn obj(s: &Session, id: u64) -> &flatcraft_core::document::Object {
    s.doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
}

fn ring_style(s: &Session, id: u64, ring: usize) -> flatcraft_core::line_style::LineStyle {
    flatcraft_engine::line_styles::style_of_ring(obj(s, id), ring)
}

fn nowhere(s: &Session, id: u64) -> Vec<usize> {
    flatcraft_engine::line_styles::cut_nowhere(
        &s.doc().document,
        flatcraft_core::document::ObjectId(id),
    )
}

fn has(v: &Value, code: &str) -> bool {
    codes(v).iter().any(|c| c == code)
}

/// A Fold cut shorter than the minimum dash (4 blade offsets, 1 mm at the
/// usual 0.25 mm) is a warning; its fix sets the minimum and keeps the gap.
#[test]
fn dash_too_short_warns_and_fixes() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "sq", RECT);
    run(
        &mut t.s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold", "cut_mm": 0.5, "gap_mm": 3.0 }),
    );
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "dash_too_short");
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["object_ids"], json!([id]));
    assert_eq!(
        i["message"],
        "'sq': some of its dashes are 0.5 mm long, shorter than the 1 mm the blade cuts cleanly. They are cut 1 mm long."
    );
    assert_eq!(
        i["hint"],
        "Make the dashes longer, or use a blade with a smaller offset."
    );
    let fixes = i["fixes"].as_array().unwrap();
    assert_eq!(fixes.len(), 1, "{i}");
    let fix = &fixes[0];
    assert_eq!(fix["label"], "Make the dashes longer");
    assert_eq!(
        fix["description"],
        "Sets the cut length to 1 mm, the shortest cut the blade makes cleanly."
    );
    assert_eq!(fix["command"], "object.set_line_style");
    assert_eq!(
        fix["args"],
        json!({ "ids": [id], "style": "fold", "cut_mm": 1.0, "gap_mm": 3.0 })
    );
    apply(&mut t.s, fix);
    assert_eq!(
        obj(&t.s, id).line_style,
        flatcraft_core::line_style::LineStyle::Fold {
            cut_mm: 1.0,
            gap_mm: 3.0
        }
    );
    let c = check(&mut t.s);
    assert!(!has(&c, "dash_too_short"), "{c}");

    // A Tear-off exception that is too short warns too, without a fix:
    // the fix is for the object's own style only.
    run(
        &mut t.s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "cut" }),
    );
    run(
        &mut t.s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "style": "tear_off", "cut_mm": 0.4 }),
    );
    let c = check(&mut t.s);
    let i = issue(&c, "dash_too_short");
    assert!(
        i["message"].as_str().unwrap().contains("0.4 mm long"),
        "{i}"
    );
    assert_eq!(i["fixes"], json!([]), "{i}");
}

/// A dash pattern from a file below the minimum counts as typed: a
/// warning, with no fix (the file's pattern is the person's).
#[test]
fn a_short_file_pattern_warns_without_a_fix() {
    let mut t = t();
    let (id, r) = import(
        &mut t.s,
        "dashes",
        r##"<path d="M10 10H90" fill="none" stroke="#000" stroke-width="0.2" stroke-dasharray="0.5 2"/>"##,
    );
    assert!(
        matches!(
            obj(&t.s, id).line_style,
            flatcraft_core::line_style::LineStyle::Dashed { .. }
        ),
        "{r}"
    );
    assert!(has(&r["report"], "dash_too_short"), "{r}");
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "dash_too_short");
    assert_eq!(i["severity"], "warning");
    assert_eq!(
        i["message"],
        "'dashes': some of its dashes are 0.5 mm long, shorter than the 1 mm the blade cuts cleanly. They are cut 1 mm long."
    );
    assert_eq!(i["fixes"], json!([]), "{i}");
}

/// Per-line styles in Merged or Visible outline are not used: an info
/// with "Use object outlines" while the object is alone, and the fix
/// clears it.
#[test]
fn line_styles_unused_in_merged_outline() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    run(
        &mut t.s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": hole_ref(), "style": "fold" }),
    );
    let c = check(&mut t.s);
    assert!(!has(&c, "line_styles_unused"), "{c}");
    for (mode, name) in [
        ("visible_outline", "Visible outline"),
        ("merged_outline", "Merged outline"),
    ] {
        run(
            &mut t.s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": mode }),
        );
        let c = check(&mut t.s);
        well_formed(&c);
        let i = issue(&c, "line_styles_unused");
        assert_eq!(i["severity"], "info");
        assert_eq!(i["object_ids"], json!([id]));
        assert_eq!(
            i["message"],
            format!(
                "'o': its per-line styles are not used, because {name} makes new outlines across objects."
            )
        );
        assert_eq!(
            i["hint"],
            "Per-line styles work with Object outlines and All lines."
        );
        let fixes = i["fixes"].as_array().unwrap();
        assert_eq!(fixes.len(), 1, "{i}");
        assert_eq!(fixes[0]["label"], "Use object outlines");
        assert_eq!(fixes[0]["command"], "object.set_cut_options");
        assert_eq!(
            fixes[0]["args"],
            json!({ "ids": [id], "mode": "object_outlines" })
        );
    }
    let c = check(&mut t.s);
    apply(&mut t.s, &issue(&c, "line_styles_unused")["fixes"][0]);
    let c = check(&mut t.s);
    assert!(!has(&c, "line_styles_unused"), "{c}");
    assert_eq!(
        ring_style(&t.s, id, HOLE),
        flatcraft_core::line_style::LineStyle::fold()
    );
}

/// "Merge into one outline" would make per-line styles unused, and "Use
/// object outlines" would make the objects overlap again: neither is
/// offered then, so the fixes never undo each other.
#[test]
fn the_fixes_never_undo_each_other() {
    let mut t = t();
    let (a, _) = import(&mut t.s, "a", RECT);
    let (b, _) = import(&mut t.s, "b", &square_o(40.0));
    let merge = |c: &Value| {
        issue(c, "objects_overlap")["fixes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["label"] == "Merge into one outline")
    };
    let c = check(&mut t.s);
    assert!(merge(&c), "the pair would weld: {c}");
    run(
        &mut t.s,
        "shape.set_line_style",
        json!({ "id": b, "shapes": hole_ref(), "style": "fold" }),
    );
    let c = check(&mut t.s);
    well_formed(&c);
    assert!(!merge(&c), "b has per-line styles: {c}");

    run(
        &mut t.s,
        "object.set_cut_options",
        json!({ "ids": [a, b], "mode": "merged_outline" }),
    );
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "line_styles_unused");
    assert_eq!(i["object_ids"], json!([b]));
    assert_eq!(i["fixes"], json!([]), "b welds with a: {i}");
    assert!(!has(&c, "objects_overlap"), "{c}");
}

/// Moves the hole of `id` to a new step; the step and its member there.
fn hole_to_new_step(s: &mut Session, id: u64) -> (u64, u64) {
    let step = run(s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let r = run(
        s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": hole_ref(), "step": step }),
    );
    (step, r["member"].as_u64().unwrap())
}

/// The `lines_cut_nowhere` issue of `id`, checked, its fix run: the hole
/// is cut in `id`'s step again.
fn fix_cut_nowhere(s: &mut Session, id: u64, name: &str) {
    assert_eq!(nowhere(s, id), [HOLE]);
    let c = check(s);
    well_formed(&c);
    let i = issue(&c, "lines_cut_nowhere");
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["object_ids"], json!([id]));
    assert_eq!(
        i["message"],
        format!(
            "'{name}': 1 of its lines is set to None in every step, so the blade never meets them."
        )
    );
    assert_eq!(
        i["hint"],
        "Cut them here, or move them to a step that cuts them."
    );
    let fixes = i["fixes"].as_array().unwrap();
    assert_eq!(fixes.len(), 1, "{i}");
    let fix = &fixes[0];
    assert_eq!(fix["label"], "Cut them here");
    assert_eq!(fix["command"], "shape.set_line_style");
    assert_eq!(
        fix["args"],
        json!({ "id": id, "shapes": hole_ref(), "style": "object" })
    );
    assert_eq!(
        fix["description"],
        format!("Sets these lines back to the object's style in '{name}', so they are cut there.")
    );
    apply(s, fix);
    assert!(nowhere(s, id).is_empty());
    assert_eq!(
        ring_style(s, id, HOLE),
        flatcraft_core::line_style::LineStyle::Cut
    );
    let c = check(s);
    assert!(!has(&c, "lines_cut_nowhere"), "{c}");
}

#[test]
fn lines_cut_nowhere_after_deleting_the_projection() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    let (_, member) = hole_to_new_step(&mut t.s, id);
    let c = check(&mut t.s);
    assert!(!has(&c, "lines_cut_nowhere"), "cut in step 2: {c}");
    run(&mut t.s, "object.delete", json!({ "ids": [member] }));
    fix_cut_nowhere(&mut t.s, id, "o");
}

#[test]
fn lines_cut_nowhere_after_deleting_the_step() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    let (step, _) = hole_to_new_step(&mut t.s, id);
    run(
        &mut t.s,
        "steps.remove",
        json!({ "id": step, "objects": "delete" }),
    );
    fix_cut_nowhere(&mut t.s, id, "o");
}

/// An object that is None as a whole, with no line of a style of its own,
/// is set back to Cut as a whole.
#[test]
fn a_none_object_is_cut_as_a_whole() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    run(
        &mut t.s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "none" }),
    );
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "lines_cut_nowhere");
    assert_eq!(
        i["message"],
        "'o': 2 of its lines are set to None in every step, so the blade never meets them."
    );
    let fixes = i["fixes"].as_array().unwrap();
    assert_eq!(fixes.len(), 1, "{i}");
    let fix = &fixes[0];
    assert_eq!(fix["label"], "Cut it here");
    assert_eq!(fix["command"], "object.set_line_style");
    assert_eq!(fix["args"], json!({ "ids": [id], "style": "cut" }));
    assert_eq!(
        fix["description"],
        "Sets 'o' back to Solid, so it is cut in its own step."
    );
    apply(&mut t.s, fix);
    assert_eq!(
        obj(&t.s, id).line_style,
        flatcraft_core::line_style::LineStyle::Cut
    );
    let c = check(&mut t.s);
    assert!(!has(&c, "lines_cut_nowhere"), "{c}");
}

/// When the object's own style is None and a line has a style of its
/// own, "object" would leave the other lines None: the fix cuts them.
#[test]
fn lines_cut_nowhere_in_a_none_object_are_cut() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    run(
        &mut t.s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "none" }),
    );
    run(
        &mut t.s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "style": "fold" }),
    );
    let c = check(&mut t.s);
    let i = issue(&c, "lines_cut_nowhere");
    assert_eq!(
        i["message"],
        "'o': 1 of its lines is set to None in every step, so the blade never meets them."
    );
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Cut them here");
    assert_eq!(
        fix["args"],
        json!({ "id": id, "shapes": hole_ref(), "style": "cut" })
    );
    apply(&mut t.s, fix);
    let c = check(&mut t.s);
    assert!(!has(&c, "lines_cut_nowhere"), "{c}");
    assert_eq!(
        ring_style(&t.s, id, HOLE),
        flatcraft_core::line_style::LineStyle::Cut
    );
}

/// A hidden ring is not cut anyway: it is no line cut nowhere. Shown
/// again, a moved line that is None in every member is reported.
#[test]
fn hidden_rings_are_not_cut_nowhere() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    let (_, member) = hole_to_new_step(&mut t.s, id);
    run(&mut t.s, "object.delete", json!({ "ids": [member] }));
    run(
        &mut t.s,
        "shape.hide",
        json!({ "id": id, "shapes": hole_ref() }),
    );
    assert!(nowhere(&t.s, id).is_empty());
    let c = check(&mut t.s);
    assert!(!has(&c, "lines_cut_nowhere"), "{c}");
    run(&mut t.s, "shape.show", json!({ "id": id }));
    fix_cut_nowhere(&mut t.s, id, "o");
}

/// A moved line hidden and shown again in the original: hiding changes
/// the original's lines, so the projection loses the line's style and the
/// guard cannot tell which line it was. It ends None in both members, and
/// the check says so.
#[test]
fn a_moved_line_hidden_and_shown_again_is_reported() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    hole_to_new_step(&mut t.s, id);
    run(
        &mut t.s,
        "shape.hide",
        json!({ "id": id, "shapes": hole_ref() }),
    );
    run(&mut t.s, "shape.show", json!({ "id": id }));
    fix_cut_nowhere(&mut t.s, id, "o");
}

/// A linked outline set to None as a whole has its lines cut nowhere
/// too. shape.set_line_style does not work on it, so its fix sets the
/// whole outline back to Cut.
#[test]
fn an_outline_cut_nowhere_is_cut_as_a_whole() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "sq", RECT);
    let outline = run(
        &mut t.s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    run(
        &mut t.s,
        "object.set_line_style",
        json!({ "ids": [outline], "style": "none" }),
    );
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "lines_cut_nowhere");
    assert_eq!(i["object_ids"], json!([outline]), "{c}");
    let fix = &i["fixes"][0];
    assert_eq!(fix["label"], "Cut it here");
    assert_eq!(fix["command"], "object.set_line_style");
    assert_eq!(fix["args"], json!({ "ids": [outline], "style": "cut" }));
    apply(&mut t.s, fix);
    let c = check(&mut t.s);
    assert!(!has(&c, "lines_cut_nowhere"), "{c}");
}

/// A linked copy whose member in step 2 was deleted by hand has the moved
/// line None and cut nowhere. The copy gets the issue, but no fix: linked
/// copies share their styles, so cutting the line in the copy's step
/// would cut it through in the original's step too, besides the
/// original's member in step 2.
#[test]
fn a_linked_copy_without_its_member_is_cut_nowhere() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    let (step, _) = hole_to_new_step(&mut t.s, id);
    let r = run(
        &mut t.s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = r["ids"][0].as_u64().unwrap();
    let member = flatcraft_engine::line_styles::family(
        &t.s.doc().document,
        flatcraft_core::document::ObjectId(copy),
    )
    .into_iter()
    .find(|m| obj(&t.s, m.0).step.0 as u64 == step)
    .expect("a new linked copy gets its member")
    .0;
    run(&mut t.s, "object.delete", json!({ "ids": [member] }));
    assert!(nowhere(&t.s, id).is_empty());
    assert_eq!(nowhere(&t.s, copy), [HOLE]);
    let name = obj(&t.s, copy).name.clone();
    let c = check(&mut t.s);
    well_formed(&c);
    let i = issue(&c, "lines_cut_nowhere");
    assert_eq!(i["object_ids"], json!([copy]), "{c}");
    assert_eq!(
        i["message"],
        format!(
            "'{name}': 1 of its lines is set to None in every step, so the blade never meets them."
        )
    );
    assert_eq!(i["fixes"], json!([]), "{i}");
}

/// Two linked copies that both lost the member that cut a line come as
/// one issue, and the fix cuts the line in both.
#[test]
fn linked_copies_cut_nowhere_come_as_one_issue() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    let copy = run(
        &mut t.s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let (step, _) = hole_to_new_step(&mut t.s, id);
    run(
        &mut t.s,
        "steps.remove",
        json!({ "id": step, "objects": "delete" }),
    );
    let c = check(&mut t.s);
    let found: Vec<Value> = issues(&c)
        .into_iter()
        .filter(|i| i["code"] == "lines_cut_nowhere")
        .collect();
    assert_eq!(found.len(), 1, "{c}");
    assert_eq!(found[0]["object_ids"], json!([id, copy]), "{c}");
    let fix = found[0]["fixes"][0].clone();
    assert!(
        fix["description"]
            .as_str()
            .unwrap()
            .ends_with(" This object and its linked copies change together."),
        "{fix}"
    );
    apply(&mut t.s, &fix);
    assert!(nowhere(&t.s, id).is_empty());
    assert!(nowhere(&t.s, copy).is_empty());
}

/// Removing the step with the default objects "move" puts the member
/// that cut the line into the original's step: it gives the line back to
/// the original and goes, so the line is cut once, in the original, with
/// no warning and no overlap. Undo brings the step and the member back.
#[test]
fn removing_a_step_and_moving_its_objects_cuts_the_line_still() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    run(
        &mut t.s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": hole_ref(), "style": "fold" }),
    );
    let (step, member) = hole_to_new_step(&mut t.s, id);
    let r = run(&mut t.s, "steps.remove", json!({ "id": step }));
    assert!(
        t.s.doc()
            .document
            .get(flatcraft_core::document::ObjectId(member))
            .is_none(),
        "{r}"
    );
    assert_eq!(
        ring_style(&t.s, id, HOLE),
        flatcraft_core::line_style::LineStyle::fold()
    );
    assert!(nowhere(&t.s, id).is_empty());
    let c = check(&mut t.s);
    assert!(!has(&c, "lines_cut_nowhere"), "{c}");
    assert!(!has(&c, "objects_overlap"), "{c}");
    run(&mut t.s, "edit.undo", json!({}));
    assert_eq!(
        ring_style(&t.s, member, HOLE),
        flatcraft_core::line_style::LineStyle::fold()
    );
    assert_eq!(
        ring_style(&t.s, id, HOLE),
        flatcraft_core::line_style::LineStyle::None
    );
}

/// With no blade (a pen, blade offset 0) the shortest dash is 0.2 mm, and
/// the fix says so.
#[test]
fn a_pen_draws_dashes_down_to_0_2_mm() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("pen.toml"),
        "id = \"pen\"\nname = \"Pen\"\ninherits = \"silhouette-cameo-2\"\nblade_offset_mm = 0.0\n",
    )
    .unwrap();
    let mut s = session(&dir, &out);
    run(&mut s, "job.set_plotter", json!({ "id": "pen" }));
    let (id, _) = import(&mut s, "sq", RECT);
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold", "cut_mm": 0.1, "gap_mm": 2.0 }),
    );
    let c = check(&mut s);
    well_formed(&c);
    let i = issue(&c, "dash_too_short");
    assert_eq!(
        i["message"],
        "'sq': some of its dashes are 0.1 mm long, shorter than the 0.2 mm the blade cuts cleanly. They are cut 0.2 mm long."
    );
    let fix = &i["fixes"][0];
    assert_eq!(
        fix["description"],
        "Sets the cut length to 0.2 mm, the shortest dash a pen draws."
    );
    assert_eq!(fix["args"]["cut_mm"], json!(0.2));
    apply(&mut s, fix);
    let c = check(&mut s);
    assert!(!has(&c, "dash_too_short"), "{c}");
}

#[test]
fn a_step_holding_only_the_projection_shows_lines_cut_nowhere() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    let (step, member) = hole_to_new_step(&mut t.s, id);
    run(
        &mut t.s,
        "shape.set_line_style",
        json!({ "id": member, "shapes": hole_ref(), "style": "none" }),
    );
    assert_eq!(nowhere(&t.s, id), [HOLE]);
    let input = flatcraft_engine::job::JobInput::of_step(
        &t.s,
        flatcraft_core::document::StepId(u32::try_from(step).unwrap()),
    )
    .unwrap();
    assert_eq!(input.objects.len(), 1, "the step holds the projection only");
    assert_eq!(input.cut_nowhere.len(), 1, "{:?}", input.cut_nowhere);
    assert_eq!(input.cut_nowhere[0].issue.object_ids, vec![id]);
}

#[test]
fn line_styles_unused_offers_object_outlines_with_a_projection() {
    let mut t = t();
    let (id, _) = import(&mut t.s, "o", &square_o(10.0));
    run(
        &mut t.s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": hole_ref(), "style": "fold" }),
    );
    run(
        &mut t.s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "merged_outline" }),
    );
    let step = run(&mut t.s, "steps.add", json!({}))["id"]
        .as_u64()
        .unwrap();
    run(
        &mut t.s,
        "object.project",
        json!({ "ids": [id], "step": step }),
    );
    let c = check(&mut t.s);
    let i = c["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "line_styles_unused" && i["object_ids"] == json!([id]))
        .unwrap_or_else(|| panic!("{c}"))
        .clone();
    assert_eq!(
        i["fixes"][0]["label"], "Use object outlines",
        "its own projection does not count as another object: {i}"
    );
}

#[test]
fn nothing_to_cut_fixes_are_the_shared_ones() {
    use flatcraft_engine::job::{JobInput, build_classified};
    use flatcraft_engine::report::{Code, cut_fix, show_fix};
    let mut t = t();
    let (a, _) = import(&mut t.s, "a", RECT);
    let (b, _) = import(&mut t.s, "b", RECT);
    run(
        &mut t.s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    run(
        &mut t.s,
        "object.set_cut",
        json!({ "ids": [b], "cut": false }),
    );
    let failure = build_classified(&JobInput::of(&t.s).unwrap()).unwrap_err();
    assert!(failure.nothing_to_cut);
    let hidden = failure
        .issues
        .iter()
        .find(|i| i.code == Code::Hidden)
        .unwrap();
    assert_eq!(hidden.fixes, vec![show_fix(&[a])]);
    let skipped = failure
        .issues
        .iter()
        .find(|i| i.code == Code::Skipped)
        .unwrap();
    assert_eq!(skipped.fixes, vec![cut_fix(&[b])]);
    assert_eq!(show_fix(&[1]).label, "Show it");
    assert_eq!(show_fix(&[1, 2]).label, "Show them");
    assert_eq!(cut_fix(&[1]).label, "Include it again");
    assert_eq!(cut_fix(&[1, 2]).label, "Include them again");
    assert_eq!(show_fix(&[1, 2]).command, "object.set_visible");
    assert_eq!(
        show_fix(&[1, 2]).args,
        json!({ "ids": [1, 2], "visible": true })
    );
    assert_eq!(cut_fix(&[1]).command, "object.set_cut");
    assert_eq!(cut_fix(&[1]).args, json!({ "ids": [1], "cut": true }));
}

/// The group hint speaks of strips a blade cannot cut, so it is not for a
/// group a pen draws.
#[test]
fn a_group_a_pen_draws_has_no_hint_about_strips() {
    for (tool, count) in [("blade", 1), ("pen", 0)] {
        let mut t = self::t();
        let (a, b) = two_squares(&mut t.s, -5.0);
        run(&mut t.s, "object.group", json!({ "ids": [a, b] }));
        run(&mut t.s, "steps.set", json!({ "id": 1, "tool": tool }));
        let c = codes(&check(&mut t.s));
        let found = c.iter().filter(|c| *c == "group_objects_close").count();
        assert_eq!(found, count, "{tool}: {c:?}");
    }
}

/// A dashed zigzag on the mat whose line is far too long for its small
/// dashes: it is cut as a whole line, and everybody hears it.
#[test]
fn a_line_with_far_too_many_dashes_is_said() {
    let mut t = t();
    let mut d = String::from("M5 5");
    for row in 0..850 {
        let (x, y) = ([285, 5][row % 2], 5.0 + row as f64 * 0.3);
        d += &format!("H{x}V{:.1}", y + 0.3);
    }
    let zigzag = |pattern: &str| {
        format!(
            r##"<path d="{d}" fill="none" stroke="#000" stroke-width="0.1" stroke-dasharray="{pattern}"/>"##
        )
    };
    let (id, r) = import(&mut t.s, "zigzag", &zigzag("1 0.1"));
    let text = "'zigzag' has far too many dashes, so it is cut as a whole line.";
    let c = check(&mut t.s);
    well_formed(&c);
    for report in [&r["report"], &c] {
        let i = issue(report, "too_many_dashes");
        assert_eq!(i["severity"], "warning");
        assert_eq!(i["object_ids"], json!([id]));
        assert_eq!(i["paths"], 1);
        assert_eq!(i["message"], text);
        assert_eq!(
            i["hint"],
            "Use longer dashes and gaps, or cut the line in shorter parts."
        );
        // It has no dash that could be too short.
        assert!(!has(report, "dash_too_short"), "{report}");
    }
    let preview = run(&mut t.s, "job.preview", json!({}));
    let warnings = preview["warnings"].as_array().unwrap();
    assert!(warnings.contains(&json!(text)), "{warnings:?}");

    // With room for its dashes it is dashed.
    let (_, r) = import(&mut t.s, "fine", &zigzag("2 1"));
    assert!(!has(&r["report"], "too_many_dashes"), "{r}");
}

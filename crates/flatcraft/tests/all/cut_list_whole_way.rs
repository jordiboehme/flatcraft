//! The whole way of the cut list through the window: three projects, their
//! designs on the list, FlatCraft closed and opened again, one packed sheet,
//! and the files that come out of it read back. Nothing here opens a USB
//! port: File Output writes its files, and the plotters only save theirs.

use std::path::Path;
use std::sync::{Arc, Mutex};

use flatcraft::ui::jobs::together::{CUT, CUT_MENU, LAYOUT};
use flatcraft::ui::{Workspace, cut, put_on_list, save_file};
use flatcraft_device::link::fake::FakeFinder;
use flatcraft_device::{ProfileStore, gpgl, hpgl};
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_mcp::SharedSession;
use kurbo::{Point, Rect};
use serde_json::{Value, json};

use crate::common::{
    self, AppHarness, FakePicker, RunPlan as _, app, app_mut, harness_with, jobs::step_until,
    session,
};
use crate::cut_list::{button, number, tick, type_into, window_on};

const GAP: f64 = 5.0;
/// What the rounding to plotter steps may take of the gap.
const SLACK: f64 = 0.1;
/// A blade that FlatCraft steers is turned in the waste where a cut starts:
/// the way of its holder leaves the design a little. No limit FlatCraft
/// promises: it is measured on the three shapes below, with some room.
const LEAD: f64 = 1.2;
/// A warm-up cut is no longer than this.
const WARM_UP: f64 = 10.0;

/// Name, width and height in mm, the number and the path.
type Design = (&'static str, f64, f64, u32, &'static str);

/// The rocket is in three parts, 2 mm apart: they stay together.
const DESIGNS: [Design; 3] = [
    (
        "Rocket",
        60.0,
        75.0,
        4,
        "M20 0H40V75H20ZM0 40H18V75H0ZM42 40H60V75H42Z",
    ),
    ("Star", 55.0, 50.0, 3, "M27 0L55 50H0Z"),
    ("Planet", 42.0, 42.0, 1, "M0 0H42V42H0ZM12 12V30H30V12Z"),
];

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    let done = s.lock().unwrap().execute(cmd, params, Origin::User);
    done.unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

struct Place {
    /// The plotter preset the designs are made for.
    preset: &'static str,
    media: &'static str,
    roll_width: Option<f64>,
    /// Where the blade may go, mm; a side without an end is as long as needed.
    area: Rect,
}

const ENDLESS: f64 = 1.0e6;

const FILE: &str = "file-output-gpgl-cameo2";
const JINKA: &str = "jinka-xl-pro-721";

fn on_mat(preset: &'static str) -> Place {
    Place {
        preset,
        media: "mat-12x12",
        roll_width: None,
        area: Rect::new(5.0, 5.0, 299.8, 299.8),
    }
}

fn on_roll(preset: &'static str, media: &'static str) -> Place {
    let width = 300.0;
    // A plotter with the origin at the right writes the roll the other way
    // round, but across it is as wide.
    Place {
        preset,
        media,
        roll_width: Some(width),
        area: Rect::new(0.0, 0.0, width, ENDLESS),
    }
}

/// Makes a project for each design and puts it on the list with the item of
/// the Send menu.
fn collect(dir: &tempfile::TempDir, s: &SharedSession, place: &Place) {
    let mut h = harness_with(dir, s.clone(), |a| a);
    for (name, w, d, _, path) in DESIGNS {
        run(s, "document.new", json!({}));
        run(s, "job.set_plotter", json!({ "id": place.preset }));
        run(s, "job.set_media", json!({ "id": place.media }));
        if let Some(mm) = place.roll_width {
            run(s, "job.set_roll_width", json!({ "width_mm": mm }));
        }
        let vinyl = json!({ "id": "adhesive-vinyl-permanent" });
        run(s, "job.set_material", vinyl);
        let values = json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 });
        run(s, "steps.set", values);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{d}mm" viewBox="0 0 {w} {d}"><path fill-rule="evenodd" d="{path}"/></svg>"#
        );
        run(s, "object.import_svg", json!({ "svg": svg, "name": name }));
        let file = dir.path().join(format!("{name}.flatcraft"));
        run(s, "project.save", json!({ "path": file }));
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        h.run_plan();
        button(&h, cut::SEND_MENU.into()).click();
        h.run_plan();
        button(&h, put_on_list::ITEM.into()).click();
        h.run_plan();
        std::fs::remove_file(&file).unwrap();
    }
    assert_eq!(s.lock().unwrap().cut_list.entries().len(), 3);
    assert!(common::held::runner(s).jobs().is_empty(), "nothing is sent");
    eframe::App::on_exit(app_mut(&mut h), None);
}

/// FlatCraft on the same config folder, as a new start finds it.
fn opened_again(dir: &tempfile::TempDir) -> SharedSession {
    let config = dir.path();
    Arc::new(Mutex::new(Session::with_finder(
        ProfileStore::load(&config.join("profiles")).unwrap(),
        Preferences::load(config),
        true,
        config.to_path_buf(),
        Arc::new(FakeFinder::new(Vec::new())),
    )))
}

/// Jobs with the three designs ticked and their numbers typed in.
fn ticked(dir: &tempfile::TempDir, s: &SharedSession, picker: FakePicker) -> AppHarness {
    let mut h = window_on(dir, s, move |a| a.with_file_picker(picker));
    for (name, _, _, count, _) in DESIGNS {
        assert_eq!(number(&h, name), "1");
        type_into(&mut h, name, &count.to_string());
        h.key_press(egui::Key::Enter);
        h.run_plan();
        tick(&mut h, name);
    }
    h.run_plan();
    h
}

/// The lines the blade cuts, in mm from the zero point of the plotter.
fn cut_lines(file: &Path) -> Vec<Vec<Point>> {
    let bytes = std::fs::read(file).unwrap();
    let numbers = |text: &str| -> Vec<f64> {
        let all = text.split(',').filter(|t| !t.trim().is_empty());
        all.map(|t| t.trim().parse().unwrap()).collect()
    };
    let mut lines: Vec<Vec<Point>> = Vec::new();
    let mut at = Point::ZERO;
    let mut down = |at: &mut Point, new: bool, to: Point| {
        if new {
            lines.push(vec![*at]);
        }
        lines.last_mut().unwrap().push(to);
        *at = to;
    };
    if file.extension().is_some_and(|e| e == "gpgl") {
        let mut cuts = false;
        for c in gpgl::decode::decode(&bytes) {
            let (up, rest) = match (c.raw.strip_prefix('M'), c.raw.strip_prefix('D')) {
                (Some(rest), _) => (true, rest),
                (_, Some(rest)) => (false, rest),
                _ => continue,
            };
            for yx in numbers(rest).chunks(2) {
                let to = Point::new(yx[1] / 20.0, yx[0] / 20.0);
                match up {
                    true => at = to,
                    false => down(&mut at, !cuts, to),
                }
                cuts = !up;
            }
        }
    } else {
        let (mut pen, mut cuts) = (false, false);
        for c in hpgl::split_commands(&bytes) {
            let c = std::str::from_utf8(c).unwrap().trim();
            let Some(rest) = ["PU", "PD", "PA"].iter().find_map(|k| c.strip_prefix(k)) else {
                continue;
            };
            pen = match &c[..2] {
                "PU" => false,
                "PD" => true,
                _ => pen,
            };
            cuts &= pen;
            // This one writes the feed first.
            for yx in numbers(rest.trim_end_matches(';')).chunks(2) {
                let to = Point::new(yx[1] / 40.0, yx[0] / 40.0);
                match pen {
                    false => at = to,
                    true => down(&mut at, !cuts, to),
                }
                cuts = pen;
            }
        }
    }
    lines
}

fn apart(a: Rect, b: Rect) -> f64 {
    let x = (b.x0 - a.x1).max(a.x0 - b.x1).max(0.0);
    let y = (b.y0 - a.y1).max(a.y0 - b.y1).max(0.0);
    x.hypot(y)
}

/// How far the lines in `file` may leave the design: a Silhouette plotter
/// steers its blade itself.
fn lead(file: &Path) -> f64 {
    match file.extension().is_some_and(|e| e == "plt") {
        true => LEAD,
        false => 0.0,
    }
}

/// The boxes of the pieces in `file`: what is nearer than the gap is one, so
/// pieces that do not keep it are too few. Every line has to stay inside the
/// area, the short warm-up cuts too, which are no pieces.
#[track_caller]
fn pieces(file: &Path, area: Rect) -> Vec<Rect> {
    let near = GAP - 2.0 * lead(file) - SLACK;
    let mut all: Vec<Rect> = Vec::new();
    for line in cut_lines(file) {
        let long: f64 = line.windows(2).map(|w| w[0].distance(w[1])).sum();
        let first = Rect::from_points(line[0], line[0]);
        let mut whole = line.iter().fold(first, |r, p| r.union_pt(*p));
        let inside = whole.x0 >= area.x0 - SLACK && whole.x1 <= area.x1 + SLACK;
        let inside = inside && whole.y0 >= area.y0 - SLACK && whole.y1 <= area.y1 + SLACK;
        assert!(inside, "{}: {whole:?} is outside", file.display());
        if long < WARM_UP {
            continue;
        }
        while let Some(i) = all.iter().position(|r| apart(*r, whole) < near) {
            whole = whole.union(all.swap_remove(i));
        }
        all.push(whole);
    }
    all
}

/// The 8 pieces are there, each as large as its design, with the gap between
/// them and inside the area.
#[track_caller]
fn check(file: &Path, place: &Place) {
    let found = pieces(file, place.area);
    let what = file.display();
    let mut sizes: Vec<(i64, i64)> = Vec::new();
    for r in &found {
        let (a, b) = (r.width().round() as i64, r.height().round() as i64);
        sizes.push((a.min(b), a.max(b)));
    }
    sizes.sort_unstable();
    let mut want = Vec::new();
    for (_, w, h, count, _) in DESIGNS {
        let size = (w.min(h) as i64, w.max(h) as i64);
        want.extend(std::iter::repeat_n(size, count as usize));
    }
    want.sort_unstable();
    assert_eq!(sizes.len(), want.len(), "{what}: {found:?}");
    for (is, want) in sizes.iter().zip(&want) {
        let most = 1 + lead(file).round() as i64;
        let near = (is.0 - want.0).abs() <= most && (is.1 - want.1).abs() <= most;
        assert!(near, "{what}: {sizes:?}");
    }
}

/// What comes after the last cut, without the numbers.
fn end_of(file: &Path) -> Vec<String> {
    let bytes = std::fs::read(file).unwrap();
    let all: Vec<String> = match file.extension().is_some_and(|e| e == "gpgl") {
        true => (gpgl::decode::decode(&bytes).into_iter())
            .map(|c| c.raw)
            .collect(),
        false => (hpgl::split_commands(&bytes).into_iter())
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect(),
    };
    let cuts = |c: &String| c.starts_with('D') || c.starts_with("PD");
    let last = all.iter().rposition(cuts).unwrap();
    let plain = |c: &String| c.chars().filter(|c| !c.is_ascii_digit()).collect();
    all[last + 1..].iter().map(plain).collect()
}

fn written(s: &SharedSession, job: usize) -> std::path::PathBuf {
    let view = common::held::runner(s).jobs()[job].clone();
    assert_eq!(view.state, JobState::Done);
    let ours = view.files.iter().map(std::path::PathBuf::from);
    let mut ours = ours.filter(|f| f.extension().is_some_and(|e| e == "gpgl" || e == "plt"));
    ours.next().unwrap()
}

/// File Output cuts the sheet, and the same sheet opened in Layout and sent
/// from there gives the same pieces.
#[test]
fn from_three_projects_to_one_file() {
    for place in [on_mat(FILE), on_roll(FILE, "no-mat")] {
        let dir = tempfile::tempdir().unwrap();
        collect(&dir, &session(&dir), &place);
        let s = opened_again(&dir);
        let mut h = ticked(&dir, &s, FakePicker::default());

        button(&h, LAYOUT.into()).click();
        h.run_plan();
        assert_eq!(app(&h).ui.workspace, Workspace::Layout);
        let sent = run(&s, "job.send", json!({}));
        assert_eq!(sent["state"], "done", "{sent}");
        let by_hand = written(&s, 0);
        check(&by_hand, &place);

        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        h.run_plan();
        button(&h, CUT.into()).click();
        step_until(&mut h, "the file", |_| {
            let jobs = common::held::runner(&s).jobs();
            jobs.len() == 2 && !jobs[1].state.is_active()
        });
        h.run_plan();
        let file = written(&s, 1);
        check(&file, &place);
        assert_eq!(end_of(&file), end_of(&by_hand));
        assert_eq!(end_of(&file).last().map(String::as_str), Some("H"));
        assert!(app(&h).ui.jobs.cut.ticks.ticked().is_empty());
        assert_eq!(s.lock().unwrap().cut_list.entries().len(), 3);
    }
}

/// "Save as file..." for a plotter: nothing is sent to it.
#[test]
fn from_three_projects_to_a_stick() {
    for (place, ending) in [
        (on_mat("silhouette-cameo-2"), "gpgl"),
        (on_roll("silhouette-cameo-2", "no-mat"), "gpgl"),
        (on_roll(JINKA, "roll"), "plt"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let first = session(&dir);
        common::held::add_machine(&first, place.preset, "Kitchen", None);
        collect(&dir, &first, &place);
        let s = opened_again(&dir);
        let file = dir.path().join(format!("sheet.{ending}"));
        let mut h = ticked(&dir, &s, FakePicker::answering([file.clone()]));
        button(&h, CUT_MENU.into()).click();
        h.run_plan();
        button(&h, save_file::ITEM.into()).click();
        step_until(&mut h, "the file", |h| {
            file.exists() && !app(h).file_save.busy()
        });
        h.run_plan();
        check(&file, &place);
        assert!(common::held::runner(&s).jobs().is_empty(), "it was sent");
        assert!(app(&h).ui.jobs.cut.ticks.ticked().is_empty());

        // One of the designs sent alone ends the same.
        let one = dir.path().join(format!("one.{ending}"));
        run(&s, "document.new", json!({}));
        run(&s, "job.set_plotter", json!({ "id": place.preset }));
        run(&s, "job.set_media", json!({ "id": place.media }));
        let vinyl = json!({ "id": "adhesive-vinyl-permanent" });
        run(&s, "job.set_material", vinyl);
        let values = json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 });
        run(&s, "steps.set", values);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="60mm" viewBox="0 0 60 60"><path d="M0 0H60V60H0Z"/></svg>"#;
        run(&s, "object.import_svg", json!({ "svg": svg, "name": "r" }));
        run(&s, "job.save_file", json!({ "path": one }));
        assert_eq!(end_of(&file), end_of(&one));
        if ending == "gpgl" {
            assert_eq!(end_of(&file).last().map(String::as_str), Some("H"));
        }
    }
}

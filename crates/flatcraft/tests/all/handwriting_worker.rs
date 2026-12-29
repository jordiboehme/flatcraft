//! The window writes by hand on a worker: finished lines show on the mat
//! and nowhere else, Stop brings the old writing back, and nothing is left
//! over however it ends. The pen is made up and waits for the test before
//! it finishes a line.

use crate::common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use common::*;
use flatcraft::ui::handwriting::{Ended, Preview};
use flatcraft::ui::{Action, Workspace, canvas, prepare};
use flatcraft_core::document::{Object, ObjectId};
use flatcraft_core::text::Align;
use flatcraft_engine::CommandError;
use flatcraft_engine::handwriting::{
    Ask, BUSY_AGENT, BUSY_WINDOW, CHANGED, CLOSED, GONE, Handwriter, LineWriter, STOPPED, Strokes,
    Target,
};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, UnlockedHook};
use flatcraft_mcp::SharedSession;
use kurbo::{PathEl, Point, Rect};
use serde_json::{Value, json};

// ---------------------------------------------------------------- the pen

/// The pen. While it is `held`, it says which line it begins and waits
/// until the test lets it finish. It waits no longer once the test ended.
pub(crate) struct Pen {
    pub(crate) held: Arc<AtomicBool>,
    pub(crate) begun: Receiver<String>,
    pub(crate) finish: Sender<()>,
}

impl Pen {
    /// Gives `s` the pen, also for the hands somebody added. Each line has one zigzag per letter with `points`
    /// points, and no two lines are the same.
    pub(crate) fn new(s: &SharedSession, points: usize) -> Self {
        let held = Arc::new(AtomicBool::new(false));
        let (begun_tx, begun) = mpsc::channel();
        let (finish, finish_rx) = mpsc::channel::<()>();
        let gate = Mutex::new((begun_tx, finish_rx));
        let tries = AtomicUsize::new(0);
        let hold = Arc::clone(&held);
        let writer: LineWriter = Arc::new(move |words, _, _, _| {
            if hold.load(Ordering::SeqCst) {
                let gate = gate.lock().unwrap();
                let _ = gate.0.send(words.to_owned());
                let _ = gate.1.recv();
            }
            Ok(zigzags(words, tries.fetch_add(1, Ordering::SeqCst), points))
        });
        // The model of an added hand is a text file with its name in it.
        let own = Arc::clone(&writer);
        let reads = move |file: &std::path::Path| {
            let name = std::fs::read_to_string(file).map_err(|_| None)?;
            Ok((name, Arc::clone(&own)))
        };
        let writer = Handwriter::made_up("pen", writer).reading_with(Box::new(reads));
        s.lock().unwrap().set_handwriter(writer);
        Self {
            held,
            begun,
            finish,
        }
    }

    pub(crate) fn hold(&self) {
        self.held.store(true, Ordering::SeqCst);
    }

    /// Waits until it begins the line `words`.
    pub(crate) fn begins(&self, words: &str) {
        assert_eq!(self.begun.recv_timeout(WORKER_TIMEOUT).unwrap(), words);
    }

    /// Lets it finish the line it is at.
    pub(crate) fn finish(&self) {
        self.finish.send(()).unwrap();
    }
}

pub(crate) fn zigzags(words: &str, nth: usize, points: usize) -> Strokes {
    let low = 0.05 + 0.01 * (nth % 20) as f64;
    let n = words.chars().count();
    let letter = |i: usize| {
        (0..points)
            .map(|k| {
                let x = i as f64 * 0.7 + 0.5 * k as f64 / (points - 1) as f64;
                [x, if k % 2 == 0 { -1.0 } else { -low }]
            })
            .collect()
    };
    Strokes {
        paths: Arc::new((0..n).map(letter).collect()),
        hard_to_read: words.contains("hard"),
    }
}

// ---------------------------------------------------------------- the window

/// A window with a pen, not held yet, in Layout.
pub(crate) struct Desk {
    pub(crate) pen: Pen,
    pub(crate) s: SharedSession,
    pub(crate) h: AppHarness,
    pub(crate) dir: tempfile::TempDir,
}

pub(crate) fn desk() -> Desk {
    desk_with(4)
}

pub(crate) fn desk_with(points: usize) -> Desk {
    desk_in(tempfile::tempdir().unwrap(), points, [1400.0, 900.0])
}

/// A FlatCraft with the preferences in `dir`.
pub(crate) fn desk_in(dir: tempfile::TempDir, points: usize, size: [f32; 2]) -> Desk {
    let s = session(&dir);
    let stored = Preferences::load(dir.path()).handwriting;
    s.lock().unwrap().prefs.handwriting = stored;
    let pen = Pen::new(&s, points);
    let mut h = harness_sized(&dir, s.clone(), size, 4, |app| app);
    to_layout(&mut h);
    Desk { pen, s, h, dir }
}

impl Desk {
    pub(crate) fn run(&self, id: &str, params: Value) -> Value {
        let mut s = self.s.lock().unwrap();
        s.execute(id, params, Origin::User).unwrap()
    }

    /// Writes `lines` at (60, 60), 10 mm high, and shows them.
    pub(crate) fn card(&mut self, lines: &[&str]) -> u64 {
        let id = self.run(
            "object.handwriting",
            json!({ "lines": lines, "at": { "x": 60.0, "y": 60.0 }, "size_mm": 10.0 }),
        )["id"]
            .as_u64()
            .unwrap();
        self.show();
        id
    }

    /// Lets the window show what the document has.
    pub(crate) fn show(&mut self) {
        wait_until(&mut self.h, |app| {
            workers(app).iter().any(|w| *w != "handwriting")
        });
    }

    pub(crate) fn doc_id(&self) -> u64 {
        self.s.lock().unwrap().doc().id()
    }

    pub(crate) fn rev(&self) -> u64 {
        self.s.lock().unwrap().doc().revision()
    }

    pub(crate) fn object(&self, id: u64) -> Object {
        let s = self.s.lock().unwrap();
        s.doc().document.get(ObjectId(id)).unwrap().clone()
    }

    pub(crate) fn words(&self, id: u64) -> String {
        self.object(id).handwriting.unwrap().words()
    }

    pub(crate) fn start(&mut self, ask: Ask) -> Result<(), CommandError> {
        let (ctx, s, doc) = (self.h.ctx.clone(), self.s.clone(), self.doc_id());
        let app = app_mut(&mut self.h);
        app.ui.prepare.handwriting.worker.start(&ctx, s, doc, ask)
    }

    /// Holds the pen and asks for the words `lines` in the object `id`.
    pub(crate) fn write(&mut self, id: u64, lines: &[&str]) {
        self.pen.hold();
        self.start(words_for(id, lines)).unwrap();
    }

    pub(crate) fn stop(&mut self) {
        app_mut(&mut self.h).ui.prepare.handwriting.worker.stop();
    }

    pub(crate) fn busy(&self) -> bool {
        app(&self.h).ui.prepare.handwriting.worker.busy()
    }

    /// Runs frames until `n` lines are there.
    pub(crate) fn lines_show(&mut self, n: usize) {
        self.frames(|d| {
            let run = app(&d.h).ui.prepare.handwriting.worker.running();
            run.is_some_and(|r| r.done.iter().flatten().count() == n)
        });
    }

    /// Runs frames until `there`. Every step of the worker asks for one.
    pub(crate) fn frames(&mut self, there: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !there(self) {
            assert!(start.elapsed() < WORKER_TIMEOUT, "it never came");
            self.h.step();
            std::thread::yield_now();
        }
    }

    /// Runs frames until the thread ended and two more, and keeps what
    /// each painted.
    pub(crate) fn frames_kept(&mut self, kept: &mut Vec<Vec<egui::Shape>>) {
        let start = Instant::now();
        let mut after = 0;
        while after < 2 {
            assert!(start.elapsed() < WORKER_TIMEOUT, "it never came");
            self.h.step();
            kept.push(painted(&self.h));
            after += usize::from(!self.busy());
        }
    }

    /// Runs frames until the thread ended, and says how.
    pub(crate) fn end(&mut self) -> Result<Value, CommandError> {
        self.frames(|d| !d.busy());
        self.ended().expect("the end was told").result
    }

    pub(crate) fn ended(&mut self) -> Option<Ended> {
        app_mut(&mut self.h).ui.prepare.handwriting.ended.take()
    }

    pub(crate) fn preview(&mut self) -> Option<Preview> {
        let ctx = self.h.ctx.clone();
        let app = app_mut(&mut self.h);
        let snap = prepare::snapshot(app, &ctx);
        app.ui.prepare.handwriting.preview(&snap)
    }

    /// The strokes of the object `id` on the mat, as the document has them.
    pub(crate) fn strokes(&self, id: u64) -> Vec<Vec<Point>> {
        let o = self.object(id);
        let a = o.transform.affine(o.local_bounds);
        let points = |p: &kurbo::BezPath| {
            let points = p.elements().iter().filter_map(|e| match e {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => Some(a * *p),
                _ => None,
            });
            points.collect()
        };
        o.geometry.iter().map(|c| points(&c.path)).collect()
    }

    /// How many of `strokes` the canvas of Layout painted last frame.
    pub(crate) fn painted(&self, strokes: &[Vec<Point>]) -> usize {
        self.among(&painted(&self.h), strokes)
    }

    /// How many of `strokes` are among `shapes`, painted in Layout.
    pub(crate) fn among(&self, shapes: &[egui::Shape], strokes: &[Vec<Point>]) -> usize {
        let view = app(&self.h).ui.prepare.view;
        let there = |stroke: &&Vec<Point>| {
            shapes.iter().any(|shape| match shape {
                egui::Shape::Path(p) => {
                    p.points.len() == stroke.len()
                        && p.points
                            .iter()
                            .zip(stroke.iter())
                            .all(|(a, b)| a.distance(view.mm_to_screen(*b)) < 0.1)
                }
                _ => false,
            })
        };
        strokes.iter().filter(there).count()
    }

    /// Whether anybody has the turn to write.
    pub(crate) fn turn(&self) -> Option<Origin> {
        self.s.lock().unwrap().handwriter.busy()
    }

    pub(crate) fn toasts(&self) -> Vec<String> {
        let toasts = app(&self.h).ui.toasts.iter();
        toasts.map(|t| t.text.clone()).collect()
    }
}

pub(crate) fn words_for(id: u64, lines: &[&str]) -> Ask {
    Ask {
        lines: Some(lines.iter().map(|l| (*l).to_owned()).collect()),
        ..Ask::new(Target::Change(ObjectId(id)))
    }
}

pub(crate) fn refused(why: &str) -> Result<Value, CommandError> {
    Err(CommandError::Refused(why.into()))
}

pub(crate) fn bounds(strokes: &[Vec<Point>]) -> Rect {
    let points = strokes.iter().flatten();
    points
        .map(|p| Rect::from_points(*p, *p))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

pub(crate) fn moved(strokes: &[Vec<Point>], by: kurbo::Vec2) -> Vec<Vec<Point>> {
    let stroke = |s: &Vec<Point>| s.iter().map(|p| *p + by).collect();
    strokes.iter().map(stroke).collect()
}

// ---------------------------------------------------------------- the lines

#[test]
fn lines_appear_one_by_one() {
    let mut d = desk();
    let id = d.card(&["ab", "cd", "ef"]);
    let outline = d.run("object.offset", json!({ "ids": [id], "distance_mm": 2.0 }))["created"][0]
        .as_u64()
        .unwrap();
    d.show();
    let (rev, old) = (d.rev(), d.strokes(id));
    d.write(id, &["gh", "ij", "kl"]);
    d.pen.begins("gh");
    // Nothing is finished: the old writing stays.
    d.h.step();
    let run = app(&d.h).ui.prepare.handwriting.worker.running().unwrap();
    assert_eq!((run.object, run.line, run.lines), (Some(id), 1, 3));
    assert!(!run.loading);
    assert!(d.preview().is_none());

    d.pen.finish();
    d.pen.begins("ij");
    d.lines_show(1);
    let p = d.preview().unwrap();
    assert_eq!(p.hidden, [id, outline], "the old object and its outline");
    let per_line: Vec<usize> = p.placed.lines.iter().map(Vec::len).collect();
    assert_eq!(per_line, [2, 0, 0], "line 1 has its strokes");
    let first = p.strokes(&p.spots[0], 0);
    assert_eq!(d.painted(&first), 2, "it is drawn");
    assert_eq!(d.painted(&old), 0, "the old one is not");
    assert_eq!(d.rev(), rev, "the document knows nothing");

    // Frames place nothing anew, the next line does.
    let placed = |d: &Desk| app(&d.h).ui.prepare.handwriting.placed();
    let before = placed(&d);
    d.h.step();
    d.h.step();
    assert_eq!(placed(&d), before);
    d.pen.finish();
    d.pen.begins("kl");
    d.lines_show(2);
    d.h.step();
    assert_eq!(placed(&d), before + 1);
    assert_eq!(d.rev(), rev);
    d.pen.finish();
    d.end().unwrap();
}

#[test]
fn a_kept_line_shows_at_once() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    d.write(id, &["ab", "xy"]);
    d.pen.begins("xy");
    d.lines_show(1);
    let p = d.preview().unwrap();
    let per_line: Vec<usize> = p.placed.lines.iter().map(Vec::len).collect();
    assert_eq!(per_line, [2, 0]);
    d.pen.finish();
    d.end().unwrap();
    assert_eq!(d.words(id), "ab\nxy");
}

#[test]
fn copies_and_projections_show_the_new_lines_too() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.run(
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = {
        let s = d.s.lock().unwrap();
        let ids = s.doc().document.objects.iter().map(|o| o.id.0);
        ids.max().unwrap()
    };
    d.run("object.rotate", json!({ "ids": [copy], "degrees": 90.0 }));
    let step = d.run("steps.add", json!({}))["id"].as_u64().unwrap();
    let projection = d.run("object.project", json!({ "ids": [id], "step": step }))["projections"]
        [0]
    .as_u64()
    .unwrap();
    d.show();
    d.write(id, &["xyz"]);
    d.pen.begins("xyz");
    d.pen.finish();
    d.end().unwrap();
    d.show();
    // With another line below, the first one is kept and shows at once.
    let again = Ask {
        lines: Some(vec!["xyz".into(), "q".into()]),
        ..Ask::new(Target::Change(ObjectId(id)))
    };
    d.start(again).unwrap();
    d.pen.begins("q");
    d.lines_show(1);
    let p = d.preview().unwrap();
    let mut ids: Vec<u64> = p.spots.iter().filter_map(|s| s.object).collect();
    ids.sort_unstable();
    assert_eq!(ids, [id, copy, projection]);
    assert_eq!(p.hidden, ids);
    for spot in &p.spots {
        assert_eq!(d.painted(&p.strokes(spot, 0)), 3, "{:?}", spot.object);
    }
    // The starting point of each stays, so the copy is turned about its own.
    for spot in &p.spots {
        let o = d.object(spot.object.unwrap());
        let [x, y] = o.handwriting.as_ref().unwrap().baseline;
        let start = o.transform.affine(o.local_bounds) * Point::new(x, y);
        let [x, y] = p.placed.baseline;
        let now = spot.place * Point::new(x, y);
        assert!(start.distance(now) < 1e-6, "{:?}", spot.object);
    }
    d.stop();
    d.pen.finish();
    assert_eq!(d.end(), refused(STOPPED));
}

#[test]
fn a_new_one_shows_at_its_starting_point() {
    let mut d = desk();
    d.pen.hold();
    let ask = Ask {
        lines: Some(vec!["ab".into(), "cd".into()]),
        size_mm: Some(12.0),
        ..Ask::new(Target::New { at: [70.0, 80.0] })
    };
    d.start(ask).unwrap();
    d.pen.begins("ab");
    d.pen.finish();
    d.pen.begins("cd");
    d.lines_show(1);
    let p = d.preview().unwrap();
    assert!(p.hidden.is_empty());
    let first = p.strokes(&p.spots[0], 0);
    assert_eq!(d.painted(&first), 2);
    let b = bounds(&first);
    assert!(
        (b.x0 - 70.0).abs() < 1e-6 && (b.y0 - 68.0).abs() < 1e-6,
        "{b:?}"
    );
    assert!(d.s.lock().unwrap().doc().document.objects.is_empty());
    d.pen.finish();
    let id = d.end().unwrap()["id"].as_u64().unwrap();
    let there = bounds(&d.strokes(id)[..2]);
    assert!((there.x0 - b.x0).abs() < 1e-3 && (there.y0 - b.y0).abs() < 1e-3);
    assert_eq!(undo_len(&d.s), 1);
}

#[test]
fn a_moved_object_takes_the_preview_along() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    d.run("object.select", json!({ "ids": [id] }));
    d.show();
    d.write(id, &["xy", "cd"]);
    d.pen.begins("xy");
    d.lines_show(1);
    let p = d.preview().unwrap();
    let kept = p.strokes(&p.spots[0], 1);
    assert_eq!(d.painted(&kept), 2);
    let placed = app(&d.h).ui.prepare.handwriting.placed();

    // While it is dragged, the lines are where the object is drawn.
    let view = app(&d.h).ui.prepare.view;
    // Not a corner: a handle is there.
    let from = view.mm_to_screen(d.strokes(id)[1][1]);
    d.h.hover_at(from);
    d.h.step();
    d.h.drag_at(from);
    d.h.step();
    for x in [10.0, 30.0] {
        d.h.hover_at(from + egui::vec2(x, 0.0));
        d.h.step();
    }
    let by = {
        let ctx = d.h.ctx.clone();
        let app = app_mut(&mut d.h);
        let snap = prepare::snapshot(app, &ctx);
        let drag = app.ui.prepare.drag.as_ref();
        let drag = canvas::drag_preview(drag, &snap, id).expect("it is dragged");
        drag.translation()
    };
    assert!(by.x > 1.0, "{by:?}");
    assert_eq!(d.painted(&moved(&kept, by)), 2, "with the drag");
    assert_eq!(d.painted(&kept), 0);
    d.h.drop_at(from + egui::vec2(30.0, 0.0));
    d.h.step();
    d.h.step();
    // And after the drop where the object is now.
    let p = d.preview().unwrap();
    let now = bounds(&p.strokes(&p.spots[0], 1));
    let then = bounds(&moved(&kept, by));
    assert!((now.x0 - then.x0).abs() < 1e-3, "{now:?} is not {then:?}");
    let same = app(&d.h).ui.prepare.handwriting.placed();
    assert_eq!(same, placed, "a move places no line anew");
    // Another size does.
    d.run(
        "object.scale",
        json!({ "ids": [id], "factor": 2.0, "keep_aspect": true }),
    );
    let p2 = d.preview().unwrap();
    let doubled = p2.placed.size_mm / p.placed.size_mm;
    assert!((doubled - 2.0).abs() < 1e-6, "{doubled}");
    d.pen.finish();
    d.end().unwrap();
}

// ---------------------------------------------------------------- the document

#[test]
fn a_save_and_a_send_use_the_old_writing() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    let job = |d: &Desk| {
        let s = d.s.lock().unwrap();
        flatcraft_engine::job::build(&s).unwrap().job.bytes
    };
    let save = |d: &Desk, name: &str| {
        let path = d.dir.path().join(name);
        d.run("project.save", json!({ "path": path }));
        std::fs::read(path).unwrap()
    };
    let export = |d: &Desk, name: &str| {
        let path = d.dir.path().join(name);
        d.run("document.export", json!({ "path": path, "format": "svg" }));
        std::fs::read(path).unwrap()
    };
    let (job_then, saved, exported) = (job(&d), save(&d, "a.flatcraft"), export(&d, "a.svg"));
    d.write(id, &["xy", "cd", "ef"]);
    d.pen.begins("xy");
    d.pen.finish();
    d.pen.begins("ef");
    d.lines_show(2);
    assert!(d.preview().is_some());
    assert!(job(&d) == job_then, "the job");
    assert!(save(&d, "b.flatcraft") == saved, "the project file");
    assert!(export(&d, "b.svg") == exported, "the export");
    d.pen.finish();
    d.end().unwrap();
    assert!(job(&d) != job_then, "the new writing is another job");
}

#[test]
fn the_end_is_one_undo_step() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    let (undo, old) = (undo_len(&d.s), d.strokes(id));
    d.write(id, &["xy", "vw"]);
    d.pen.begins("xy");
    d.pen.finish();
    d.pen.begins("vw");
    d.lines_show(1);
    // Line 1 before line 2 is there, and as it is in the end.
    let first = {
        let p = d.preview().unwrap();
        p.strokes(&p.spots[0], 0)
    };
    d.pen.finish();
    // The store may come at any point of a frame, so the frames are kept
    // and looked at when the end is known.
    let mut frames = Vec::new();
    d.frames_kept(&mut frames);
    let last = d.strokes(id)[..2].to_vec();
    for (i, shapes) in frames.iter().enumerate() {
        let n = frames.len();
        assert_eq!(d.among(shapes, &old), 0, "{i} of {n}: the old writing");
        let new = d.among(shapes, &first).max(d.among(shapes, &last));
        assert_eq!(new, 2, "{i} of {n}: no writing at all");
    }
    assert_eq!(d.painted(&last), 2);
    assert_eq!(d.ended().unwrap().result.unwrap()["id"], id);
    assert!(d.preview().is_none(), "the object draws itself");
    assert_eq!(d.words(id), "xy\nvw");
    assert_eq!(undo_len(&d.s), undo + 1);
    assert_eq!(d.turn(), None);
    d.run("edit.undo", json!({}));
    assert_eq!(d.words(id), "ab\ncd");
}

/// The last lines the preview shows are those of the object: nothing on the
/// mat moves when Apply ends.
#[test]
fn nothing_moves_when_apply_ends() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    d.run("object.scale", json!({ "ids": [id], "factor": 1.26 }));
    d.run("object.rotate", json!({ "ids": [id], "degrees": 20.0 }));
    d.show();
    let kept = d.strokes(id)[..2].to_vec();
    let still = |a: &[Vec<Point>], b: &[Vec<Point>]| {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!(a.distance(*b) < 1e-4, "{a:?} is not {b:?}");
        }
    };
    let new = Ask {
        lines: Some(vec!["xyz".into(), "v".into(), "long long long".into()]),
        align: Some(Align::Centre),
        ..Ask::new(Target::New { at: [120.0, 90.0] })
    };
    let changed = words_for(id, &["ab", "xyz", "long long long"]);
    // Mirrored and stretched before, and with a typed size.
    let sized = Ask {
        size_mm: Some(9.0),
        ..words_for(id, &["ab", "other", "long long"])
    };
    d.pen.hold();
    for (ask, first) in [(changed, "xyz"), (new, "xyz"), (sized, "other")] {
        let changes = ask.align.is_none();
        let keeps = changes && ask.size_mm.is_none();
        if ask.size_mm.is_some() {
            let mirror = json!({ "ids": [id], "axis": "horizontal" });
            d.run("object.mirror", mirror);
            // Only an upright one can be stretched.
            let turn = json!({ "ids": [id], "degrees": 20.0 });
            d.run("object.rotate", turn.clone());
            let wide =
                json!({ "ids": [id], "width_mm": 90.0, "height_mm": 30.0, "keep_aspect": false });
            d.run("object.scale", wide);
            d.run("object.rotate", turn);
            d.show();
        }
        d.start(ask).unwrap();
        d.pen.begins(first);
        d.pen.finish();
        if !changes {
            d.pen.begins("v");
            d.pen.finish();
        }
        d.pen.begins(if first == "other" {
            "long long"
        } else {
            "long long long"
        });
        d.lines_show(2);
        let p = d.preview().unwrap();
        let shown: Vec<Vec<Point>> = (0..2).flat_map(|i| p.strokes(&p.spots[0], i)).collect();
        if keeps {
            still(&shown[..2], &kept);
        }
        d.pen.finish();
        let id = d.end().unwrap()["id"].as_u64().unwrap();
        still(&shown, &d.strokes(id)[..shown.len()]);
        d.show();
    }
}

/// Big shapes are not built until the sender is dropped.
fn hold_shapes(d: &mut Desk) -> Sender<()> {
    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let cache = &mut app_mut(&mut d.h).ui.prepare.cache;
    cache.set_builder(move |input| {
        let _ = gate.lock().unwrap().recv();
        prepare::build_shape(input)
    });
    go
}

#[test]
fn a_long_writing_stays_until_its_shape_is_built() {
    // More points than a frame builds itself.
    let mut d = desk_with(3000);
    let id = d.card(&["ab"]);
    let old = d.strokes(id);
    let go = hold_shapes(&mut d);
    d.write(id, &["xyz"]);
    d.pen.begins("xyz");
    d.pen.finish();
    d.end().unwrap();
    for _ in 0..3 {
        d.h.step();
        assert_eq!(d.painted(&old), 0, "the old shape is not drawn");
        let p = d.preview().expect("its lines stand in");
        assert_eq!(p.hidden, [id]);
        assert_eq!(p.strokes(&p.spots[0], 0).len(), 3);
    }
    drop(go);
    d.show();
    assert!(d.preview().is_none());
}

#[test]
fn a_change_right_after_it_is_stored_keeps_the_lines() {
    let mut d = desk_with(3000);
    let id = d.card(&["ab"]);
    let old = d.strokes(id);
    let go = hold_shapes(&mut d);
    // Asked for a size: after it is stored the object says how large it is.
    d.pen.hold();
    let ask = Ask {
        size_mm: Some(20.0),
        ..words_for(id, &["xyz"])
    };
    d.start(ask).unwrap();
    d.pen.begins("xyz");
    d.pen.finish();
    d.end().unwrap();
    d.run(
        "object.move",
        json!({ "ids": [id], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    d.run(
        "object.scale",
        json!({ "ids": [id], "factor": 0.5, "keep_aspect": true }),
    );
    d.h.step();
    assert_eq!(d.painted(&old), 0, "the old shape is not drawn");
    let p = d.preview().expect("its lines stand in");
    let (there, now) = (bounds(&p.strokes(&p.spots[0], 0)), bounds(&d.strokes(id)));
    assert!(
        (there.x0 - now.x0).abs() < 1e-2 && (there.y1 - now.y1).abs() < 1e-2,
        "{there:?} is not {now:?}"
    );
    // Undo takes the move, the size and then the writing itself back.
    d.run("edit.undo", json!({}));
    d.run("edit.undo", json!({}));
    assert!(d.preview().is_some());
    d.run("edit.undo", json!({}));
    assert_eq!(d.words(id), "ab");
    assert!(d.preview().is_none(), "the writing is gone");
    drop(go);
    d.show();
}

#[test]
fn a_skipped_one_is_dashed_in_its_own_colour() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    d.write(id, &["ab", "xy"]);
    d.pen.begins("xy");
    d.lines_show(1);
    let kept = {
        let p = d.preview().unwrap();
        p.strokes(&p.spots[0], 0)
    };
    assert_eq!(d.painted(&kept), 2, "whole lines while it is cut");
    d.run("object.set_cut", json!({ "ids": [id], "cut": false }));
    d.h.step();
    d.h.step();
    assert_eq!(d.painted(&kept), 0, "no whole line");
    let near = bounds(&kept).inflate(0.5, 0.5);
    let dashes = |d: &Desk| {
        let view = app(&d.h).ui.prepare.view;
        let mut colours = Vec::new();
        for shape in painted(&d.h) {
            if let egui::Shape::LineSegment { points, stroke } = shape
                && points.iter().all(|p| near.contains(view.screen_to_mm(*p)))
                && stroke.width == 1.25
            {
                colours.push(stroke.color);
            }
        }
        colours.dedup();
        colours
    };
    let writing = dashes(&d);
    d.stop();
    d.pen.finish();
    assert_eq!(d.end(), refused(STOPPED));
    d.h.step();
    assert_eq!(writing.len(), 1, "{writing:?}");
    assert_eq!(writing, dashes(&d), "as the object itself");
}

#[test]
fn the_waste_is_not_hatched_while_it_writes() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    app_mut(&mut d.h).ui.prepare.show_kept_waste = true;
    d.show();
    let hatched = |d: &Desk| {
        let id = app(&d.h).ui.cut.kept.texture_id().expect("a mask");
        painted(&d.h)
            .iter()
            .any(|s| matches!(s, egui::Shape::Mesh(m) if m.texture_id == id))
    };
    assert!(hatched(&d));
    d.write(id, &["ab", "xy"]);
    d.pen.begins("xy");
    d.lines_show(1);
    d.h.step();
    assert!(!hatched(&d), "it would be that of the old writing");
    d.stop();
    d.h.step();
    assert!(hatched(&d));
    d.pen.finish();
    assert_eq!(d.end(), refused(STOPPED));
}

// ---------------------------------------------------------------- stop

#[test]
fn stop_brings_the_old_writing_back() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    let (rev, undo, old) = (d.rev(), undo_len(&d.s), d.strokes(id));
    d.write(id, &["xy", "vw"]);
    d.pen.begins("xy");
    d.pen.finish();
    d.pen.begins("vw");
    d.lines_show(1);
    assert_eq!(d.painted(&old), 0);
    d.stop();
    d.h.step();
    assert!(d.preview().is_none());
    assert_eq!(d.painted(&old), 4, "nothing is hidden in the next frame");
    let worker = &app(&d.h).ui.prepare.handwriting.worker;
    assert!(worker.running().is_none() && worker.stopping());
    // The next one waits until the line is given up.
    let next = d.start(words_for(id, &["q"]));
    assert_eq!(next, Err(CommandError::Refused(BUSY_WINDOW.into())));
    d.pen.finish();
    assert_eq!(d.end(), refused(STOPPED));
    assert_eq!((d.rev(), undo_len(&d.s)), (rev, undo));
    assert_eq!(d.turn(), None);
    assert!(d.toasts().is_empty(), "{:?}", d.toasts());
    d.h.step();
    assert_eq!(d.painted(&old), 4);
    // Then it writes again.
    d.write(id, &["q"]);
    d.pen.begins("q");
    d.pen.finish();
    d.end().unwrap();
    assert_eq!(d.words(id), "q");
}

/// Lets the thread come to the last step, where it wants to store, and
/// runs `then` before it may.
fn before_it_stores(d: &mut Desk, then: impl FnOnce(&mut Desk)) {
    let session = d.s.clone();
    let lock = session.lock().unwrap();
    d.pen.finish();
    let start = Instant::now();
    loop {
        let worker = &mut app_mut(&mut d.h).ui.prepare.handwriting.worker;
        assert_eq!(worker.poll(), None);
        let run = worker.running().unwrap();
        if run.done.iter().all(Option::is_some) {
            break;
        }
        assert!(start.elapsed() < WORKER_TIMEOUT);
        std::thread::yield_now();
    }
    then(d);
    drop(lock);
}

#[test]
fn stop_at_the_last_moment() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let rev = d.rev();
    d.write(id, &["xy"]);
    d.pen.begins("xy");
    // Somebody has the session: Stop does not wait for it.
    before_it_stores(&mut d, Desk::stop);
    assert_eq!(d.end(), refused(STOPPED));
    assert_eq!((d.rev(), d.words(id)), (rev, "ab".into()));
}

#[test]
fn a_stop_without_new_lines_counts_too() {
    let mut d = desk();
    let id = d.card(&["ab", "c"]);
    let rev = d.rev();
    // Only Align: no model, no turn, and the lines show at once.
    let ask = Ask {
        align: Some(flatcraft_core::text::Align::Right),
        ..Ask::new(Target::Change(ObjectId(id)))
    };
    let session = d.s.clone();
    let (at, reached) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let at = Mutex::new(at);
    session.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |_| {
        let _ = at.lock().unwrap().send(());
        let _ = gate.lock().unwrap().recv();
    })));
    d.start(ask.clone()).unwrap();
    reached.recv_timeout(WORKER_TIMEOUT).unwrap();
    assert_eq!(d.turn(), None);
    d.stop();
    go.send(()).unwrap();
    assert_eq!(d.end(), refused(STOPPED));
    assert_eq!(d.rev(), rev);
    session.lock().unwrap().unlocked_hook = None;
    d.start(ask).unwrap();
    d.end().unwrap();
    assert_ne!(d.rev(), rev);
}

#[test]
fn a_stop_that_comes_too_late_keeps_the_new_writing() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let (rev, undo) = (d.rev(), undo_len(&d.s));
    d.write(id, &["xy"]);
    d.pen.begins("xy");
    d.pen.finish();
    // It is stored, but no frame has heard of it.
    let start = Instant::now();
    while d.rev() == rev {
        assert!(start.elapsed() < WORKER_TIMEOUT);
        std::thread::yield_now();
    }
    d.stop();
    d.h.step();
    assert_eq!(d.painted(&d.strokes(id)), 2, "the new writing shows");
    assert_eq!(d.end().unwrap()["id"], id, "it was already done");
    assert_eq!((d.words(id), undo_len(&d.s)), ("xy".into(), undo + 1));
    assert!(d.toasts().is_empty());
    d.run("edit.undo", json!({}));
    assert_eq!(d.words(id), "ab");
}

#[test]
fn a_stop_before_the_last_word_shows_no_old_strokes() {
    use flatcraft::ui::handwriting::worker::STORED;
    let mut d = desk_with(3000);
    let id = d.card(&["ab"]);
    let old = d.strokes(id);
    let shapes = hold_shapes(&mut d);
    let (at, stored) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let (at, gate) = (Mutex::new(at), Mutex::new(gate));
    d.s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |name| {
        if name == STORED {
            let _ = at.lock().unwrap().send(());
            let _ = gate.lock().unwrap().recv();
        }
    })));
    d.write(id, &["xyz"]);
    d.pen.begins("xyz");
    d.pen.finish();
    // It is stored and the thread has not said so.
    stored.recv_timeout(WORKER_TIMEOUT).unwrap();
    d.stop();
    for _ in 0..3 {
        d.h.step();
        assert!(app(&d.h).ui.prepare.handwriting.worker.stopping());
        assert_eq!(d.painted(&old), 0, "the old shape is not drawn");
        let p = d.preview().expect("its lines stand in");
        assert_eq!(p.strokes(&p.spots[0], 0).len(), 3);
    }
    go.send(()).unwrap();
    d.end().unwrap();
    drop(shapes);
    d.show();
    assert!(d.preview().is_none());
}

#[test]
fn a_stop_that_comes_too_late_shows_no_old_strokes() {
    let mut d = desk_with(3000);
    let id = d.card(&["ab"]);
    let (rev, old) = (d.rev(), d.strokes(id));
    let go = hold_shapes(&mut d);
    d.write(id, &["xyz"]);
    d.pen.begins("xyz");
    d.pen.finish();
    let start = Instant::now();
    while d.rev() == rev {
        assert!(start.elapsed() < WORKER_TIMEOUT);
        std::thread::yield_now();
    }
    d.stop();
    let look = |d: &mut Desk| {
        d.h.step();
        assert_eq!(d.painted(&old), 0, "the old shape is not drawn");
        let p = d.preview().expect("its lines stand in");
        assert_eq!(p.strokes(&p.spots[0], 0).len(), 3);
    };
    look(&mut d);
    d.end().unwrap();
    look(&mut d);
    drop(go);
    d.show();
    assert!(d.preview().is_none());
}

// ---------------------------------------------------------------- other ends

#[test]
fn closing_the_project_stops_it() {
    let mut d = desk();
    let first = d.doc_id();
    let other = d.card(&["other"]);
    d.run("document.new", json!({}));
    let doc = d.doc_id();
    let id = d.card(&["ab"]);
    let path = d.dir.path().join("card.flatcraft");
    d.run("project.save", json!({ "path": path }));
    d.write(id, &["xy", "vw"]);
    d.pen.begins("xy");
    let rev = |d: &Desk| {
        let s = d.s.lock().unwrap();
        s.docs[s.doc_index(first).unwrap()].revision()
    };
    let before = rev(&d);
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![Action::Close(doc)]);
    assert!(app(&d.h).ui.unsaved.is_none(), "it asks nothing");
    assert_eq!(d.doc_id(), first);
    d.h.step();
    assert_eq!(d.ended().unwrap().result, refused(CLOSED));
    assert!(d.toasts().is_empty(), "the person knows");
    assert!(app(&d.h).ui.prepare.handwriting.worker.stopping());
    d.pen.finish();
    d.frames(|d| !d.busy());
    assert_eq!(d.ended(), None, "the end is told once");
    assert_eq!(d.turn(), None);
    assert!(d.pen.begun.try_recv().is_err(), "no second line");
    assert_eq!((rev(&d), d.words(other)), (before, "other".into()));
}

#[test]
fn a_deleted_object_ends_it() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.write(id, &["xy", "vw"]);
    d.pen.begins("xy");
    d.run("object.delete", json!({ "ids": [id] }));
    let undo = undo_len(&d.s);
    d.h.step();
    assert_eq!(d.ended().unwrap().result, refused(GONE), "in one frame");
    assert_eq!(d.toasts(), [GONE]);
    assert!(d.preview().is_none());
    d.pen.finish();
    d.frames(|d| !d.busy());
    assert_eq!(d.ended(), None);
    assert_eq!((undo_len(&d.s), d.turn()), (undo, None));
}

#[test]
fn words_an_agent_changed_win() {
    let mut d = desk();
    let id = d.card(&["ab", "cd"]);
    d.write(id, &["xy", "vw"]);
    d.pen.begins("xy");
    // One line less needs no pen.
    {
        let mut s = d.s.lock().unwrap();
        let params = json!({ "id": id, "lines": ["ab"] });
        s.execute("object.set_handwriting", params, Origin::Agent)
            .unwrap();
    }
    d.pen.finish();
    assert_eq!(d.end(), refused(CHANGED));
    assert_eq!(d.toasts(), [CHANGED]);
    assert_eq!(d.words(id), "ab");
    assert!(d.preview().is_none());
}

#[test]
fn a_dead_thread_leaves_nothing_behind() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let old = d.strokes(id);
    d.s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(|_| panic!("the pen broke"))));
    d.write(id, &["xy"]);
    let why = d.end().unwrap_err().to_string();
    assert!(why.contains("internal error"), "{why}");
    assert_eq!(d.turn(), None);
    d.h.step();
    assert_eq!(d.painted(&old), 2);
    d.s.lock().unwrap().unlocked_hook = None;
    d.write(id, &["xy"]);
    d.pen.begins("xy");
    d.pen.finish();
    d.end().unwrap();
}

#[test]
fn a_refusal_starts_nothing() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    assert!(d.start(words_for(id, &[""])).is_err());
    assert!(!d.busy());
    assert_eq!(d.turn(), None);
}

#[test]
fn closing_the_window_does_not_wait() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.write(id, &["xy"]);
    d.pen.begins("xy");
    let pace = d.s.lock().unwrap().handwriter.at_work().unwrap().1;
    // The line is not finished: a wait for the thread would never end.
    eframe::App::on_exit(app_mut(&mut d.h), None);
    assert!(pace.is_stopped());
    d.pen.finish();
    d.frames(|d| !d.busy());
    assert_eq!((d.words(id), d.turn()), ("ab".into(), None));
}

#[test]
fn a_window_that_is_gone_stores_nothing() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.write(id, &["xy"]);
    d.pen.begins("xy");
    let Desk { pen, s, h, dir } = d;
    let (writer, pace) = {
        let s = s.lock().unwrap();
        let at_work = s.handwriter.at_work().unwrap();
        (Arc::clone(&s.handwriter), at_work.1)
    };
    drop(h);
    assert!(pace.is_stopped());
    pen.finish();
    let start = Instant::now();
    while writer.busy().is_some() {
        assert!(start.elapsed() < WORKER_TIMEOUT);
        std::thread::yield_now();
    }
    let s = s.lock().unwrap();
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.handwriting.as_ref().unwrap().words(), "ab");
    drop(dir);
}

// ---------------------------------------------------------------- the window goes on

#[test]
fn frames_are_drawn_while_it_writes() {
    let mut d = desk();
    let square = import_square(&d.s);
    d.run(
        "object.move",
        json!({ "ids": [square], "dx_mm": 100.0, "dy_mm": 100.0 }),
    );
    let id = d.card(&["ab"]);
    d.run("object.select", json!({ "ids": [id] }));
    d.show();
    d.write(id, &["xy"]);
    d.pen.begins("xy");
    let edge = {
        let o = d.object(square);
        let b = o.local_bounds;
        let left = Point::new(b.x0, b.center().y);
        o.transform.affine(b) * left
    };
    let at = app(&d.h).ui.prepare.view.mm_to_screen(edge);
    d.h.drag_at(at);
    d.h.step();
    d.h.drop_at(at);
    d.h.step();
    d.h.step();
    let picked = |d: &Desk| {
        let s = d.s.lock().unwrap();
        let ids = s.doc().selection.iter().map(|i| i.0);
        ids.collect::<Vec<_>>()
    };
    assert_eq!(picked(&d), [square]);
    assert!(app(&d.h).ui.prepare.handwriting.worker.running().is_some());
    assert_eq!(d.turn(), Some(Origin::User));
    let ctx = d.h.ctx.clone();
    let snap = prepare::snapshot(app_mut(&mut d.h), &ctx);
    assert_eq!(snap.busy_by, Some(Origin::User));
    d.pen.finish();
    d.end().unwrap();
    assert_eq!(picked(&d), [square], "the selection is the person's");
}

#[test]
fn it_ends_behind_other_workspaces() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    for (workspace, words) in [(Workspace::Home, "xy"), (Workspace::Prepare, "vw")] {
        app_mut(&mut d.h).ui.workspace = workspace;
        d.show();
        let plan = |d: &Desk| {
            let job = app(&d.h).ui.cut.job();
            job.map(|j| j.job.bytes.clone())
        };
        let before = plan(&d);
        assert_eq!(before.is_some(), workspace == Workspace::Prepare);
        // The last line is there while the next one is written.
        d.write(id, &[words, "zz"]);
        d.pen.begins(words);
        d.pen.finish();
        d.pen.begins("zz");
        d.lines_show(1);
        d.show();
        assert!(d.busy());
        assert!(plan(&d) == before, "Prepare draws the old writing");
        d.pen.finish();
        d.end().unwrap();
        assert_eq!(d.words(id), format!("{words}\nzz"));
        d.show();
        if workspace == Workspace::Prepare {
            assert!(plan(&d) != before, "and then the new one");
        }
        // One line again for the next round.
        d.pen.held.store(false, Ordering::SeqCst);
        d.run(
            "object.set_handwriting",
            json!({ "id": id, "lines": ["ab"] }),
        );
    }
}

// ---------------------------------------------------------------- agents

#[test]
fn an_agent_that_writes_shows_and_can_be_stopped() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.pen.hold();
    let s = d.s.clone();
    let agent = std::thread::spawn(move || {
        let params = json!({ "id": id, "lines": ["xy"] });
        flatcraft_engine::unlocked::execute(&s, "object.set_handwriting", params, Origin::Agent)
    });
    d.pen.begins("xy");
    d.h.step();
    let shown = |d: &Desk| app(&d.h).ui.prepare.handwriting.agent.clone();
    let writing = shown(&d).expect("the window knows");
    assert_eq!((writing.line(), writing.stopping()), (1, false));
    assert!(app(&d.h).ui.prepare.handwriting.worker.running().is_none());
    let mine = d.start(words_for(id, &["mine"]));
    assert_eq!(mine, Err(CommandError::Refused(BUSY_AGENT.into())));
    writing.stop();
    d.h.step();
    assert!(shown(&d).unwrap().stopping());
    d.pen.finish();
    assert_eq!(agent.join().unwrap(), refused(STOPPED));
    d.h.step();
    assert!(shown(&d).is_none());
    assert_eq!(d.words(id), "ab");
}

//! Many designs of the cut list packed onto one sheet: where the pieces
//! lie, and that each is cut as it would be alone.

use std::sync::Arc;

use flatcraft_core::document::{Document, ObjectId};
use flatcraft_core::project;
use flatcraft_device::PresetInfo;
use flatcraft_engine::cut_list::sheet::{self, Options, Pick, Sheet};
use flatcraft_engine::cut_list::{Entry, EntryId, store, take};
use flatcraft_engine::jobs::{FrozenJob, freeze};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::offset::links::object_is_cut;
use flatcraft_engine::session::{CommandError, DocState, Session};
use flatcraft_path::plan::ToolpathKind;
use kurbo::{Point, Rect, Vec2};
use serde_json::{Value, json};

use crate::common::{Dirs, LETTER_O, dirs, file_output_writes, import_svg, run, session};

const CAMEO: &str = "silhouette-cameo-2";
const VINYL: &str = "adhesive-vinyl-permanent";
const IRON_ON: &str = "heat-transfer-vinyl";
const ROLL: &str = "no-mat";
const PLAIN: Options = Options {
    gap_mm: 5.0,
    may_turn: false,
};
const TURNING: Options = Options {
    gap_mm: 5.0,
    may_turn: true,
};

/// A session with the Cameo 2 "Kitchen".
struct Shop {
    d: Dirs,
    s: Session,
    kitchen: MachineId,
}

fn add_machine(s: &mut Session, preset: &str, name: &str) -> MachineId {
    let info = PresetInfo {
        id: preset.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    s.machines.add(&info, false)
}

impl Shop {
    /// With an empty design on `media`.
    fn new(media: &str) -> Self {
        let d = dirs();
        let mut s = session(&d);
        let kitchen = add_machine(&mut s, CAMEO, "Kitchen");
        s.machines.save(d.config.path()).unwrap();
        let mut shop = Self { d, s, kitchen };
        shop.empty(media);
        shop
    }

    fn empty(&mut self, media: &str) {
        *self.s.doc_mut() = DocState::new(self.s.new_doc_state().document);
        self.run("job.set_plotter", json!({ "id": CAMEO }));
        self.run("job.set_media", json!({ "id": media }));
        self.run("job.set_material", json!({ "id": VINYL }));
    }

    fn run(&mut self, id: &str, params: Value) -> Value {
        run(&mut self.s, id, params)
    }

    fn at(&mut self, id: u64, x: f64, y: f64) -> u64 {
        self.run("object.move", json!({ "ids": [id], "x_mm": x, "y_mm": y }));
        id
    }

    fn rect(&mut self, name: &str, [x, y, w, h]: [f64; 4]) -> u64 {
        self.shape(name, [x, y, w, h], &format!("M0 0H{w}V{h}H0Z"))
    }

    /// An "L", which shows a mirror and a turn.
    fn ell(&mut self, name: &str, [x, y, w, h]: [f64; 4]) -> u64 {
        let (a, b) = (w / 4.0, h * 0.75);
        self.shape(name, [x, y, w, h], &format!("M0 0H{a}V{b}H{w}V{h}H0Z"))
    }

    fn shape(&mut self, name: &str, [x, y, w, h]: [f64; 4], path: &str) -> u64 {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="{path}"/></svg>"#,
        );
        let id = import_svg(&mut self.s, name, &svg);
        self.at(id, x, y)
    }

    fn mode(&mut self, id: u64, mode: &str) {
        self.run(
            "object.set_cut_options",
            json!({ "ids": [id], "mode": mode }),
        );
    }

    fn skip(&mut self, id: u64) {
        self.run("object.set_cut", json!({ "ids": [id], "cut": false }));
    }

    fn mirror(&mut self, how: &str) {
        self.run("job.set_mirror", json!({ "mirror": how }));
    }

    fn area(&self, media: &str) -> Rect {
        let plotter = self.s.profiles.plotter(CAMEO).unwrap();
        plotter.cutting_area_for(media, None).unwrap()
    }

    /// The place in Layout counts, on a roll too.
    fn stay_put(&mut self, media: &str) {
        if media == ROLL {
            self.run("job.set_start_at_origin", json!({ "on": false }));
        }
    }

    fn weed(&mut self, params: Value) {
        self.run("job.set_weeding", params);
    }

    /// A stencil "O" at 20,20 with a bridge across its left side.
    fn bridged(&mut self) -> u64 {
        let ring = import_svg(&mut self.s, "ring", LETTER_O);
        self.at(ring, 20.0, 20.0);
        self.run(
            "object.set_keep",
            json!({ "ids": [ring], "keep": "stencil" }),
        );
        let points = json!({ "points_mm": [[16.0, 30.0], [28.0, 30.0]] });
        assert_eq!(
            self.run("object.add_bridge", points)["hosts"],
            json!([ring])
        );
        ring
    }

    fn design(&self) -> &Document {
        &self.s.doc().document
    }

    /// The open design as it comes off the list, `count` times.
    fn pick(&self, name: &str, count: u32) -> Pick {
        let taken = take::snapshot(&self.s, self.s.doc().id(), None, Some(&self.kitchen.0));
        let (mut entry, design, picture) = taken.unwrap().finish().unwrap();
        entry.name = name.into();
        store::write(self.d.config.path(), &entry, &design, &picture).unwrap();
        let design = store::design(self.d.config.path(), &entry.id).unwrap();
        assert!(design.objects.iter().all(|o| o.geometry.is_empty()));
        Pick {
            entry,
            design: Arc::new(design),
            count,
        }
    }

    fn join(&self, picks: &[Pick], o: Options) -> Sheet {
        self.try_join(picks, o).unwrap()
    }

    fn try_join(&self, picks: &[Pick], o: Options) -> Result<Sheet, CommandError> {
        sheet::join(&self.s, picks, o)
    }

    fn refusal(&self, picks: &[Pick], o: Options) -> String {
        match self.try_join(picks, o) {
            Err(CommandError::Refused(why)) => why,
            other => panic!("not refused: {other:?}"),
        }
    }

    fn job(&self, doc: &Document) -> FrozenJob {
        // `session` writes the machines of its folder anew.
        let d = dirs();
        let mut s = session(&d);
        s.machines = self.s.machines.clone();
        *s.doc_mut() = DocState::new(doc.clone());
        let machine = s.machines.get(&self.kitchen).unwrap().clone();
        freeze(&s, s.doc().id(), &machine, None, None).unwrap()
    }

    /// What the job of `doc` really cuts, step by step.
    fn cut(&self, doc: &Document) -> Vec<Vec<Line>> {
        let of_step = |plan: &flatcraft_path::CutPlan| {
            let line = |t: &flatcraft_path::plan::Toolpath| Line {
                object: t.source.object,
                kind: t.kind,
                points: t.points.clone(),
                lap: t.points[t.lap_range.clone()].to_vec(),
            };
            plan.toolpaths.iter().map(line).collect()
        };
        let job = self.job(doc);
        let steps = job.steps.iter();
        steps
            .map(|step| of_step(&step.result.as_ref().unwrap().plan))
            .collect()
    }

    /// The box of what each piece of `sheet` cuts, all steps together.
    fn piece_boxes(&self, sheet: &Sheet) -> Vec<Rect> {
        let lines: Vec<Line> = self.cut(&sheet.document).into_iter().flatten().collect();
        let of = |ids: &[ObjectId]| of_points(lines.iter().filter(|l| ids.contains(&l.object)));
        sheet.pieces.iter().map(|(_, ids)| of(ids)).collect()
    }

    /// Asserts that every piece of `sheet`, which has only pieces of the
    /// open design, is cut as that design alone.
    #[track_caller]
    fn each_is_cut_as_alone(&self, sheet: &Sheet) {
        for (id, _) in &sheet.placed {
            self.is_cut_as_alone(sheet, id, self.design());
        }
    }

    /// Asserts that every piece of the entry `id` is cut as `design` alone.
    #[track_caller]
    fn is_cut_as_alone(&self, sheet: &Sheet, id: &EntryId, design: &Document) {
        let shape = |lines: &[&Line]| {
            let from = of_points(lines.iter().copied()).origin().to_vec2();
            let mut all: Vec<_> = lines.iter().map(|l| corners(l, from)).collect();
            all.sort();
            all
        };
        let joined = self.cut(&sheet.document);
        let alone = self.cut(design);
        assert_eq!(joined.len(), alone.len());
        for (joined, alone) in joined.iter().zip(&alone) {
            let design = |l: &&Line| l.kind == ToolpathKind::Cut;
            let alone = shape(&alone.iter().filter(design).collect::<Vec<_>>());
            for (_, ids) in sheet.pieces.iter().filter(|(of, _)| of == id) {
                let own = |l: &&Line| design(l) && ids.contains(&l.object);
                let own = shape(&joined.iter().filter(own).collect::<Vec<_>>());
                assert!(own == alone, "{own:?}\nalone:\n{alone:?}");
            }
        }
    }
}

/// One toolpath.
#[derive(Debug, Clone)]
struct Line {
    object: ObjectId,
    kind: ToolpathKind,
    points: Vec<Point>,
    /// One lap of `points`.
    lap: Vec<Point>,
}

#[track_caller]
fn of_points<'a>(lines: impl Iterator<Item = &'a Line>) -> Rect {
    let points = lines.flat_map(|l| &l.points);
    let boxes = points.map(|p| Rect::from_points(*p, *p));
    boxes.reduce(|a, b| a.union(b)).expect("it cuts something")
}

/// The corners of `line`, wherever the knife starts on it, seen from `from`.
fn corners(line: &Line, from: Vec2) -> Vec<(i64, i64)> {
    // Off the round numbers, so noise rounds the same way.
    let on_grid = |mm: f64| ((mm + 0.0137) / 0.05).floor() as i64;
    let mut out: Vec<_> = (line.lap.iter())
        .map(|p| (on_grid(p.x - from.x), on_grid(p.y - from.y)))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// How far two boxes lie apart; negative when they overlap.
fn apart(a: Rect, b: Rect) -> f64 {
    let x = (b.x0 - a.x1).max(a.x0 - b.x1);
    x.max((b.y0 - a.y1).max(a.y0 - b.y1))
}

fn least_apart(boxes: &[Rect]) -> f64 {
    let pairs = (boxes.iter().enumerate()).flat_map(|(i, a)| boxes[..i].iter().map(|b| (*a, *b)));
    pairs
        .map(|(a, b)| apart(a, b))
        .fold(f64::INFINITY, f64::min)
}

fn count_of(list: &[(EntryId, u32)], entry: &Entry) -> u32 {
    let own = list.iter().filter(|(id, _)| *id == entry.id);
    own.map(|(_, n)| n).sum()
}

/// `inner` lies in `area`, up to the rounding of the planner.
fn holds(area: Rect, inner: Rect) -> bool {
    area.inflate(0.002, 0.002).union(inner) == area.inflate(0.002, 0.002)
}

fn close(a: f64, b: f64, mm: f64) -> bool {
    (a - b).abs() <= mm
}

// ------------------------------------------------------- cut as if alone

/// Each design is cut from a roll with Start at the origin, where the place
/// in Layout does not count: the paths are equal, in their order too.
#[test]
fn one_piece_is_cut_as_a_one_off_send() {
    type Case = (&'static str, fn(&mut Shop));
    let cases: [Case; 13] = [
        ("plain", |b| {
            b.ell("l", [30.0, 40.0, 40.0, 20.0]);
        }),
        ("weeding per object", |b| {
            b.ell("l", [30.0, 40.0, 40.0, 20.0]);
            b.rect("r", [110.0, 40.0, 20.0, 20.0]);
            b.weed(json!({ "box": true, "per_object": true, "margin_mm": 4, "lines": "both", "spacing_mm": 10 }));
        }),
        ("one weed box", |b| {
            b.ell("l", [30.0, 40.0, 40.0, 20.0]);
            b.rect("r", [110.0, 40.0, 20.0, 20.0]);
            b.weed(json!({ "box": true, "lines": "horizontal", "spacing_mm": 10 }));
        }),
        ("mirror each group", |b| {
            let l = b.ell("l", [30.0, 40.0, 40.0, 20.0]);
            let r = b.rect("r", [80.0, 40.0, 20.0, 10.0]);
            b.run("object.group", json!({ "ids": [l, r] }));
            b.ell("loose", [120.0, 40.0, 30.0, 20.0]);
            b.mirror("each_group");
        }),
        ("several loose groups", |b| {
            for x in [30.0, 100.0] {
                let l = b.ell("l", [x, 40.0, 20.0, 20.0]);
                let r = b.rect("r", [x + 30.0, 40.0, 10.0, 10.0]);
                b.run("object.group", json!({ "ids": [l, r] }));
            }
        }),
        ("bridges", |b| {
            b.bridged();
        }),
        ("bridges and a mirror", |b| {
            b.bridged();
            b.rect("r", [60.0, 30.0, 10.0, 10.0]);
            b.mirror("each_group");
        }),
        ("linked outline", |b| {
            let l = b.ell("l", [30.0, 40.0, 40.0, 20.0]);
            let params = json!({ "ids": [l], "distance_mm": 3, "cut_original": true });
            b.run("object.offset", params);
        }),
        ("an outline mirrored with its skipped original", |b| {
            let l = b.ell("l", [30.0, 40.0, 40.0, 20.0]);
            let params = json!({ "ids": [l], "distance_mm": 3, "cut_original": true });
            b.run("object.offset", params);
            b.skip(l);
            b.rect("r", [100.0, 40.0, 20.0, 20.0]);
            b.mirror("each_group");
        }),
        ("visible outline under a skipped front", |b| {
            let back = b.ell("back", [30.0, 40.0, 40.0, 40.0]);
            b.mode(back, "visible_outline");
            let front = b.rect("front", [20.0, 60.0, 20.0, 40.0]);
            b.skip(front);
        }),
        ("the same, mirrored in place", |b| {
            let back = b.ell("back", [30.0, 40.0, 40.0, 40.0]);
            b.mode(back, "visible_outline");
            let front = b.rect("front", [20.0, 60.0, 20.0, 40.0]);
            b.skip(front);
            b.run("object.group", json!({ "ids": [back, front] }));
            b.mirror("each_group");
        }),
        ("mirror as laid out", |b| {
            let back = b.ell("back", [30.0, 40.0, 40.0, 40.0]);
            b.mode(back, "visible_outline");
            let front = b.rect("front", [20.0, 60.0, 20.0, 40.0]);
            b.skip(front);
            b.rect("r", [120.0, 40.0, 20.0, 20.0]);
            b.mirror("layout");
        }),
        ("a pen and a blade", |b| {
            b.ell("l", [30.0, 40.0, 40.0, 20.0]);
            let step = b.run("steps.add", json!({}))["id"].clone();
            b.run("steps.set", json!({ "id": step, "tool": "pen" }));
            let r = b.rect("r", [40.0, 45.0, 10.0, 10.0]);
            b.run("object.set_step", json!({ "ids": [r], "step": step }));
        }),
    ];
    for (name, build) in cases {
        let mut b = Shop::new(ROLL);
        build(&mut b);
        let sheet = b.join(&[b.pick(name, 1)], TURNING);
        assert_eq!((sheet.placed.len(), sheet.pieces.len()), (1, 1), "{name}");
        assert!(sheet.warnings.is_empty(), "{name}: {:?}", sheet.warnings);
        let (one_off, joined) = (b.cut(b.design()), b.cut(&sheet.document));
        assert_eq!(one_off.len(), joined.len(), "{name}");
        for (one_off, joined) in one_off.iter().zip(&joined) {
            let kinds = |l: &[Line]| l.iter().map(|l| l.kind).collect::<Vec<_>>();
            assert_eq!(kinds(one_off), kinds(joined), "{name}");
            for (a, b) in one_off.iter().zip(joined) {
                let same = |(p, q): (&Point, &Point)| p.distance(*q) < 1e-6;
                assert!(
                    a.points.len() == b.points.len() && a.points.iter().zip(&b.points).all(same),
                    "{name}: {a:?}\n{b:?}"
                );
            }
        }
    }
}

/// An uncut front hangs out of its piece, on the other side once the cut is
/// mirrored in place. It covers its own piece and no other one.
#[test]
fn an_uncut_front_never_covers_a_neighbour() {
    for mirror in ["off", "each_group", "layout"] {
        let mut b = Shop::new("mat-12x12");
        let small = b.rect("small", [40.0, 40.0, 20.0, 25.0]);
        b.mode(small, "visible_outline");
        b.mirror(mirror);
        let (behind, alone) = (b.pick("small", 8), b.design().clone());
        b.empty("mat-12x12");
        let back = b.ell("back", [60.0, 40.0, 30.0, 30.0]);
        b.mode(back, "visible_outline");
        let front = b.rect("front", [25.0, 50.0, 50.0, 10.0]);
        b.skip(front);
        b.run("object.group", json!({ "ids": [back, front] }));
        b.mirror(mirror);
        let covered = b.pick("a", 6);
        let sheet = b.join(&[behind.clone(), covered.clone()], PLAIN);
        assert_eq!(sheet.pieces.len(), 14, "{mirror}");
        b.is_cut_as_alone(&sheet, &behind.entry.id, &alone);
        b.is_cut_as_alone(&sheet, &covered.entry.id, b.design());
    }
}

/// Edges on each other are one edge for these, so they get a little air.
#[test]
fn pieces_side_by_side_are_not_one_shape() {
    let gap_0 = Options {
        gap_mm: 0.0,
        ..PLAIN
    };
    for mode in ["visible_outline", "merged_outline"] {
        let mut b = Shop::new("mat-12x12");
        let r = b.rect("r", [40.0, 40.0, 30.0, 30.0]);
        b.mode(r, mode);
        b.each_is_cut_as_alone(&b.join(&[b.pick("a", 12)], gap_0));
    }
    let mut b = Shop::new("mat-12x12");
    b.bridged();
    b.each_is_cut_as_alone(&b.join(&[b.pick("a", 12)], gap_0));
}

#[test]
fn a_stencil_and_the_bridges_of_another_design_are_refused() {
    let mut b = Shop::new("mat-12x12");
    let left = b.rect("left", [20.0, 20.0, 20.0, 20.0]);
    let right = b.rect("right", [50.0, 20.0, 20.0, 20.0]);
    let points = json!({ "points_mm": [[35.0, 30.0], [55.0, 30.0]] });
    let hosts = b.run("object.add_bridge", points)["hosts"].clone();
    assert_eq!(hosts, json!([left, right]));
    let bridged = b.pick("Rocket", 2);
    b.each_is_cut_as_alone(&b.join(std::slice::from_ref(&bridged), PLAIN));
    b.empty("mat-12x12");
    let plain = b.rect("plain", [20.0, 20.0, 20.0, 20.0]);
    let pieces = b.pick("Star", 1);
    b.run(
        "object.set_keep",
        json!({ "ids": [plain], "keep": "stencil" }),
    );
    let stencil = b.pick("Frame", 1);
    b.join(&[bridged.clone(), pieces.clone()], PLAIN);
    b.join(&[pieces, stencil.clone()], PLAIN);
    let says = "Frame keeps the sheet around its shapes, and next to it the bridges of Rocket would hold on to that sheet. Cut the two in separate jobs.";
    assert_eq!(b.refusal(&[bridged.clone(), stencil.clone()], PLAIN), says);
    assert_eq!(b.refusal(&[stencil, bridged], PLAIN), says);
}

/// As in Layout: a stencil keeps the whole sheet, so no weed box is cut.
#[test]
fn a_stencil_takes_the_weed_box_from_the_others() {
    let mut b = Shop::new("mat-12x12");
    let r = b.rect("r", [40.0, 40.0, 30.0, 30.0]);
    b.weed(json!({ "box": true }));
    let pieces = b.pick("Star", 1);
    b.run("object.set_keep", json!({ "ids": [r], "keep": "stencil" }));
    let stencil = b.pick("Frame", 1);
    let warnings = |picks: &[Pick]| {
        let job = b.job(&b.join(picks, PLAIN).document);
        job.steps[0].summary.warnings.clone()
    };
    let says = "A weed box would cut through material you keep, so it is not cut.";
    let says = says.to_string();
    assert!(!warnings(std::slice::from_ref(&pieces)).contains(&says));
    assert!(warnings(&[pieces, stencil]).contains(&says));
}

// ------------------------------------------------------------- the places

#[test]
fn pieces_keep_the_gap() {
    let mut b = Shop::new("mat-12x12");
    b.ell("l", [30.0, 40.0, 40.0, 20.0]);
    let a = b.pick("a", 4);
    b.empty("mat-12x12");
    b.rect("r", [30.0, 40.0, 25.0, 60.0]);
    let c = b.pick("c", 3);
    for gap_mm in [0.0, 5.0, 100.0] {
        for may_turn in [false, true] {
            let sheet = b.join(&[a.clone(), c.clone()], Options { gap_mm, may_turn });
            let least = least_apart(&b.piece_boxes(&sheet));
            assert!(close(least, gap_mm, 0.003), "{gap_mm} {may_turn}: {least}");
        }
    }
    let bad = |gap_mm| b.try_join(std::slice::from_ref(&a), Options { gap_mm, ..PLAIN });
    for gap_mm in [-1.0, 100.5, f64::NAN] {
        assert!(matches!(bad(gap_mm), Err(CommandError::InvalidParams(_))));
    }
}

/// Weed boxes nearer than 5 mm become one. Those of two pieces never do.
#[test]
fn every_piece_keeps_its_own_weed_box() {
    let mut b = Shop::new("mat-12x12");
    b.rect("r", [30.0, 40.0, 30.0, 20.0]);
    b.weed(json!({ "box": true, "per_object": true, "margin_mm": 4 }));
    let sheet = b.join(&[b.pick("a", 6)], PLAIN);
    let least = least_apart(&b.piece_boxes(&sheet));
    assert!((13.0..13.2).contains(&least), "{least}");
    let lines = b.cut(&sheet.document).remove(0);
    let boxes = lines.iter().filter(|l| l.kind == ToolpathKind::Weed);
    let sizes: Vec<_> = boxes.map(|l| of_points([l].into_iter()).size()).collect();
    assert_eq!(sizes.len(), 6);
    let whole = |s: &kurbo::Size| close(s.width, 38.0, 0.01) && close(s.height, 28.0, 0.01);
    assert!(sizes.iter().all(whole), "{sizes:?}");
}

#[test]
fn all_steps_of_a_piece_move_as_one() {
    let mut b = Shop::new("mat-12x12");
    let two = |b: &mut Shop, extra: bool| {
        b.rect("base", [30.0, 40.0, 40.0, 20.0]);
        let mut step = b.run("steps.add", json!({}))["id"].clone();
        if extra {
            // The second step gets another id.
            let next = b.run("steps.add", json!({}))["id"].clone();
            b.run("steps.remove", json!({ "id": step }));
            step = next;
        }
        let top = b.rect("top", [35.0, 42.0, 10.0, 5.0]);
        b.run("object.set_step", json!({ "ids": [top], "step": step }));
        b.pick("two", 5)
    };
    let first = two(&mut b, false);
    b.empty("mat-12x12");
    let other = two(&mut b, true);
    let ids = |p: &Pick| p.design.job.steps.iter().map(|s| s.id).collect::<Vec<_>>();
    assert_ne!(ids(&first), ids(&other));

    let sheet = b.join(&[first.clone(), other], TURNING);
    assert_eq!(sheet.pieces.len(), 10);
    let steps = b.cut(&sheet.document);
    assert_eq!(steps.len(), 2);
    let mut turned = 0;
    for (_, ids) in &sheet.pieces {
        let of = |step: usize| of_points(steps[step].iter().filter(|l| ids.contains(&l.object)));
        let (base, top) = (of(0), of(1));
        let by = top.origin() - base.origin();
        // Clockwise: the left edge is on top, the bottom edge on the left.
        let want = match base.width() > base.height() {
            true => Vec2::new(5.0, 2.0),
            false => {
                turned += 1;
                Vec2::new(20.0 - 2.0 - 5.0, 5.0)
            }
        };
        assert!((by - want).hypot() < 0.01, "{by:?} {want:?}");
    }
    assert!((1..10).contains(&turned), "{turned} turned");
    let settings = &sheet.document.job;
    assert_eq!(settings.steps, first.entry.job.steps);
}

#[test]
fn weeding_and_overcut_stay_inside() {
    for (media, height) in [("mat-12x12", 294.8), (ROLL, 400.0)] {
        for (weed, margin) in [
            (json!({ "box": false }), 0.0),
            (json!({ "box": true, "margin_mm": 6 }), 6.0),
            (
                json!({ "box": true, "per_object": true, "margin_mm": 6 }),
                6.0,
            ),
            (
                json!({ "lines": "both", "margin_mm": 6, "spacing_mm": 20 }),
                6.0,
            ),
        ] {
            for mirror in ["off", "layout", "each_group"] {
                let mut b = Shop::new(media);
                b.weed(weed.clone());
                b.mirror(mirror);
                b.stay_put(media);
                let whole = b.area(media);
                let area = Rect {
                    y1: whole.y1.min(whole.y0 + height),
                    ..whole
                };
                // One piece as wide as the room, and small ones.
                b.ell("wide", [20.0, 20.0, area.width() - 2.0 * margin, 30.0]);
                let wide = b.pick("wide", 2);
                b.empty(media);
                b.weed(weed.clone());
                b.mirror(mirror);
                b.stay_put(media);
                b.ell("small", [20.0, 20.0, 30.0, 25.0]);
                let sheet = b.join(&[wide.clone(), b.pick("small", 9)], TURNING);
                let what = format!("{media} {weed} {mirror}");
                assert!(sheet.too_large.is_empty(), "{what}");
                assert!(count_of(&sheet.placed, &wide.entry) == 2, "{what}");
                let job = b.job(&sheet.document);
                assert!(job.steps[0].summary.warnings.is_empty(), "{what}");
                let lines = b.cut(&sheet.document).remove(0);
                assert_eq!(
                    margin > 0.0,
                    lines.iter().any(|l| l.kind == ToolpathKind::Weed)
                );
                assert!(holds(area, of_points(lines.iter())), "{what}");
            }
        }
    }
}

/// A bridge over a notch in the left edge sticks out there, and at the right
/// once the whole layout is mirrored.
#[test]
fn a_mirrored_bridge_stays_inside() {
    let area = Shop::new("mat-12x12").area("mat-12x12");
    let join = |mirror: &str, less: f64| {
        let mut b = Shop::new("mat-12x12");
        let w = area.width() - less;
        let notched = format!("M0 0H{w}V60H0V40H20V20H0Z");
        b.shape("r", [10.0, 10.0, w, 60.0], &notched);
        let points = json!({ "points_mm": [[10.0, 20.0], [10.0, 60.0]] });
        b.run("object.add_bridge", points);
        let bridge = b.design().objects.iter().find_map(|o| o.bridge.as_ref());
        assert_eq!(bridge.unwrap().width_mm, 2.0);
        b.mirror(mirror);
        let sheet = b.join(&[b.pick("a", 1)], PLAIN);
        (b, sheet)
    };
    for (mirror, less, fits) in [
        ("off", 1.0, true),
        ("layout", 1.0, false),
        ("layout", 3.0, true),
    ] {
        let (b, sheet) = join(mirror, less);
        assert_eq!(sheet.pieces.len(), usize::from(fits), "{mirror} {less}");
        assert_eq!(sheet.too_large.is_empty(), fits, "{mirror} {less}");
        if fits {
            let lines = b.cut(&sheet.document).remove(0);
            let cut = of_points(lines.iter());
            assert!(holds(area, cut), "{mirror} {less}: {cut:?}");
            assert!(
                close(cut.width(), area.width() - less + 1.0, 0.01),
                "{cut:?}"
            );
        }
    }
}

#[test]
fn not_all_fit() {
    let mut b = Shop::new("mat-12x12");
    b.rect("big", [20.0, 20.0, 140.0, 90.0]);
    let big = b.pick("big", 8);
    let sheet = b.join(std::slice::from_ref(&big), PLAIN);
    assert_eq!(sheet.placed, [(big.entry.id.clone(), 6)]);
    assert_eq!(sheet.left, [(big.entry.id.clone(), 2)]);
    assert!(sheet.too_large.is_empty());
    assert_eq!(sheet.pieces.len(), 6);
    let (w, h) = sheet.used_mm;
    assert!(close(w, 285.0, 0.01) && close(h, 280.0, 0.01), "{w} {h}");

    b.empty("mat-12x12");
    b.rect("small", [20.0, 20.0, 30.0, 30.0]);
    let small = b.pick("small", 3);
    for picks in [[big.clone(), small.clone()], [small.clone(), big.clone()]] {
        let sheet = b.join(&picks, TURNING);
        for p in &picks {
            let (placed, left) = (
                count_of(&sheet.placed, &p.entry),
                count_of(&sheet.left, &p.entry),
            );
            assert_eq!(placed + left, p.count);
            let pieces = sheet.pieces.iter().filter(|(id, _)| *id == p.entry.id);
            assert_eq!(pieces.count(), placed as usize);
        }
        assert!(sheet.left.iter().all(|(_, n)| *n > 0), "{:?}", sheet.left);
    }
}

#[test]
fn too_large_alone() {
    let mut b = Shop::new("mat-12x12");
    b.empty("mat-12x24");
    let area = b.area("mat-12x24");
    let free = (area.width(), area.height());
    assert!(free.1 > 400.0, "{free:?}");
    b.rect("long", [10.0, 10.0, 400.0, 50.0]);
    let long = b.pick("long", 2);
    b.empty("mat-12x24");
    b.rect("small", [10.0, 10.0, 50.0, 50.0]);
    let small = b.pick("small", 1);

    let turned = b.join(&[long.clone(), small.clone()], TURNING);
    assert_eq!(count_of(&turned.placed, &long.entry), 2);
    let sheet = b.join(&[long.clone(), small.clone()], PLAIN);
    assert_eq!(sheet.placed, [(small.entry.id, 1)]);
    assert!(
        sheet.left.is_empty(),
        "never offered again: {:?}",
        sheet.left
    );
    let [t] = &sheet.too_large[..] else {
        panic!("{:?}", sheet.too_large);
    };
    assert_eq!(t.entry, long.entry.id);
    let near = |a: (f64, f64), b: (f64, f64)| close(a.0, b.0, 0.01) && close(a.1, b.1, 0.01);
    assert!(
        near(t.size_mm, (400.0, 50.0)) && near(t.free_mm, free),
        "{t:?}"
    );

    // Only an uncut front is too large: the size told is of what is cut.
    b.empty("mat-12x24");
    let back = b.rect("back", [10.0, 10.0, 50.0, 50.0]);
    b.mode(back, "visible_outline");
    let front = b.rect("front", [10.0, 30.0, 400.0, 10.0]);
    b.skip(front);
    let sheet = b.join(&[b.pick("covered", 1)], PLAIN);
    assert!(sheet.document.objects.is_empty() && sheet.pieces.is_empty());
    assert!(near(sheet.too_large[0].size_mm, (50.0, 50.0)));
}

#[test]
fn five_hundred_pieces_and_501() {
    let mut b = Shop::new(ROLL);
    b.ell("l", [30.0, 40.0, 10.0, 8.0]);
    let (some, more) = (b.pick("a", 499), b.pick("b", 1));
    let sheet = b.join(&[some.clone(), more.clone()], TURNING);
    assert_eq!(sheet.pieces.len(), 500);
    assert!(sheet.left.is_empty() && sheet.too_large.is_empty());
    let ids: std::collections::BTreeSet<_> = sheet.document.objects.iter().map(|o| o.id).collect();
    assert_eq!(ids.len(), 500);
    let more = Pick { count: 2, ..more };
    let says = "At most 500 pieces go into one job.";
    assert_eq!(b.refusal(&[some, more.clone()], TURNING), says);
    let many = Pick {
        count: u32::MAX,
        ..more
    };
    assert_eq!(b.refusal(&[many.clone(), many], TURNING), says);
}

/// The cut mirrors the whole sheet but not what the pen draws: a drawing
/// would land on another piece.
#[test]
fn a_mirror_that_takes_the_steps_of_a_piece_apart_is_refused() {
    let mut b = Shop::new("mat-12x12");
    b.run("job.set_material", json!({ "id": IRON_ON }));
    b.ell("l", [30.0, 40.0, 40.0, 20.0]);
    let step = b.run("steps.add", json!({}))["id"].clone();
    b.run("steps.set", json!({ "id": step, "tool": "pen" }));
    let r = b.rect("r", [32.0, 42.0, 5.0, 5.0]);
    b.run("object.set_step", json!({ "ids": [r], "step": step }));
    b.mirror("layout");
    b.join(&[b.pick("a", 1)], TURNING);
    let says = "Whole layout mirrors only some of the steps here, so the steps of a design would no longer meet. Set Mirror to Each group in place in Prepare and put the designs on the cut list again, or cut one piece at a time.";
    assert_eq!(b.refusal(&[b.pick("a", 2)], PLAIN), says);
    b.mirror("each_group");
    let sheet = b.join(&[b.pick("a", 2)], TURNING);
    b.each_is_cut_as_alone(&sheet);
}

/// Mirrored in place, two loose shapes that touch meet elsewhere once the
/// piece is turned.
#[test]
fn a_piece_turns_only_when_it_is_cut_the_same() {
    let turned = |b: &Shop| {
        let sheet = b.join(&[b.pick("a", 5)], TURNING);
        let boxes = b.piece_boxes(&sheet);
        boxes.iter().any(|r| r.height() > r.width())
    };
    let build = |x: f64, mirror: &str| {
        let mut b = Shop::new("mat-12x12");
        for (name, r) in [
            ("l", [30.0, 40.0, 60.0, 30.0]),
            ("m", [x, 45.0, 60.0, 20.0]),
        ] {
            let id = b.ell(name, r);
            b.mode(id, "merged_outline");
        }
        b.mirror(mirror);
        b
    };
    assert!(turned(&build(80.0, "off")));
    assert!(turned(&build(80.0, "layout")));
    assert!(turned(&build(95.0, "each_group")));
    let b = build(80.0, "each_group");
    assert!(!turned(&b));
    b.each_is_cut_as_alone(&b.join(&[b.pick("a", 4)], TURNING));
}

// ------------------------------------------------------ what comes along

#[test]
fn pieces_share_links_with_their_own_entry_only() {
    let mut b = Shop::new("mat-12x12");
    let l = b.ell("l", [30.0, 40.0, 20.0, 20.0]);
    let r = b.rect("r", [60.0, 40.0, 10.0, 10.0]);
    b.run("object.group", json!({ "ids": [l, r] }));
    let params = json!({ "ids": [l], "distance_mm": 2, "cut_original": true });
    b.run("object.offset", params);
    let sheet = b.join(&[b.pick("a", 3), b.pick("b", 1)], TURNING);
    let doc = &sheet.document;
    assert!(doc.link_groups_agree() && doc.groups_valid());
    assert_eq!(doc.groups.len(), 4);
    let mut sets = std::collections::BTreeMap::new();
    for (entry, ids) in &sheet.pieces {
        for id in ids {
            let o = doc.get(*id).unwrap();
            assert!(
                o.parent
                    .is_none_or(|g| doc.tree().leaves_of(g).iter().all(|l| ids.contains(l)))
            );
            if let Some(f) = &o.offset {
                assert!(f.source_ids().iter().all(|s| ids.contains(s)));
            } else if let Some(set) = o.link_group {
                let (of, n) = sets.entry(set).or_insert((entry, 0));
                assert_eq!(*of, entry);
                *n += 1;
            }
        }
    }
    let sizes: Vec<_> = sets.values().map(|(_, n)| *n).collect();
    assert_eq!(sizes, [3, 3], "the lone piece has no links");
}

#[test]
fn for_layout_groups_each_piece() {
    let loose = |b: &mut Shop| {
        b.ell("l", [30.0, 40.0, 20.0, 20.0]);
        b.bridged();
    };
    let mut b = Shop::new("mat-12x12");
    loose(&mut b);
    let sheet = b.join(&[b.pick("a", 3)], TURNING);
    let (before, pieces) = (sheet.document.clone(), sheet.pieces.clone());
    let doc = sheet.for_layout();
    assert_eq!(doc.groups.len(), 3);
    assert!(doc.groups_valid());
    let names: std::collections::BTreeSet<_> = doc.groups.iter().map(|g| &g.name).collect();
    assert_eq!(names.len(), 3);
    for (_, ids) in &pieces {
        let group = doc.get(ids[0]).unwrap().parent.unwrap();
        assert_eq!(doc.tree().leaves_of(group), *ids);
    }
    let same_cut = |a: &Document, c: &Document| {
        let lines = |d| -> Vec<_> { b.cut(d).remove(0).into_iter().map(|l| l.points).collect() };
        lines(a) == lines(c)
    };
    assert!(same_cut(&before, &doc));

    // Open, and after a first small edit.
    let mut s = session(&b.d);
    *s.doc_mut() = DocState::new(doc.clone());
    let first = doc.objects[0].id.0;
    run(
        &mut s,
        "object.rename",
        json!({ "id": first, "name": "still" }),
    );
    let edited = &s.doc().document;
    let places = |d: &Document| {
        d.objects
            .iter()
            .map(|o| (o.id, o.transform))
            .collect::<Vec<_>>()
    };
    assert_eq!(places(edited), places(&doc));
    assert!(same_cut(edited, &doc));
    // A piece moves as one, its bridge with it.
    let group = doc.groups[0].id;
    run(
        &mut s,
        "object.move",
        json!({ "ids": [group.0], "dx_mm": 1 }),
    );
    let edited = &s.doc().document;
    for (a, c) in doc.objects.iter().zip(&edited.objects) {
        let by = if a.parent == Some(group) { 1.0 } else { 0.0 };
        let moved = c.transform.center_mm - a.transform.center_mm;
        assert!((moved - Vec2::new(by, 0.0)).hypot() < 1e-9, "{}", a.name);
    }

    for exception in ["weeding", "mirror"] {
        let mut b = Shop::new("mat-12x12");
        loose(&mut b);
        match exception {
            "weeding" => b.weed(json!({ "box": true, "per_object": true })),
            _ => b.mirror("each_group"),
        }
        let doc = b.join(&[b.pick("a", 2)], TURNING).for_layout();
        assert!(doc.groups.is_empty(), "{exception}");
    }
}

#[test]
fn a_missing_font_changes_nothing() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/handwriting-kept-box.flatcraft");
    let mut b = Shop::new("mat-12x12");
    b.s.set_fonts(flatcraft_import::text::testing::fixed_library());
    let hand = project::load(&fixture).unwrap();
    let job = b.design().job.clone();
    let mut hand = Document { job, ..hand };
    for o in &mut hand.objects {
        o.step = hand.job.steps[0].id;
    }
    let file = b.d.out.path().join("hand.flatcraft");
    project::save_at(&hand, &file, None).unwrap();
    b.run("project.open", json!({ "path": file }));
    let at = json!({ "x": 20.0, "y": 90.0 });
    b.run("object.text", json!({ "text": "Rocket", "at": at }));
    // Nobody has this font.
    let mut doc = b.design().clone();
    let text = doc.objects.last_mut().unwrap();
    text.text.as_mut().unwrap().font.family = "No Such Font".into();
    *b.s.doc_mut() = DocState::new(doc);
    let pick = b.pick("words", 3);
    assert!(pick.design.objects.iter().any(|o| o.handwriting.is_some()));

    let bare = Shop::new("mat-12x12");
    let mut s = session(&bare.d);
    s.machines = b.s.machines.clone();
    let sheet = sheet::join(&s, std::slice::from_ref(&pick), PLAIN).unwrap();
    assert!(sheet.warnings.is_empty(), "{:?}", sheet.warnings);
    b.each_is_cut_as_alone(&sheet);
    for (_, ids) in &sheet.pieces {
        for (id, o) in ids.iter().zip(&pick.design.objects) {
            let copy = sheet.document.get(*id).unwrap();
            assert_eq!((&copy.source, &copy.text), (&o.source, &o.text));
            assert_eq!(copy.handwriting, o.handwriting);
        }
    }
}

/// Shapes this computer cannot make as they were are said, not just cut.
#[test]
fn a_design_that_changed_on_this_computer_is_said() {
    let mut b = Shop::new("mat-12x12");
    b.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let pick = b.pick("Rocket", 2);
    let mut design = (*pick.design).clone();
    design.objects[0].local_bounds.x1 += 3.0;
    let design = Arc::new(design);
    let sheet = b.join(&[Pick { design, ..pick }], PLAIN);
    let says = "Rocket: r looks different on this computer (missing fonts?)";
    assert_eq!(sheet.warnings, [says]);
}

// ----------------------------------------------------------- the settings

#[test]
fn designs_that_do_not_fit_together_are_refused() {
    let mut b = Shop::new("mat-12x12");
    b.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let first = b.pick("a", 1);
    b.run("steps.set", json!({ "id": 1, "passes": 2 }));
    let other = b.pick("b", 1);
    assert_eq!(
        b.refusal(&[first.clone(), other], PLAIN),
        "Other passes: 2 instead of 1."
    );
    let mut gone = first.clone();
    gone.entry.machine = None;
    let says = flatcraft_engine::cut_list::fits::NO_MACHINE;
    assert_eq!(b.refusal(&[gone], PLAIN), says);
    let nothing = Pick { count: 0, ..first };
    let says = "No design is ticked, so there is nothing to cut.";
    assert_eq!(b.refusal(&[nothing], PLAIN), says);
    assert_eq!(b.refusal(&[], PLAIN), says);
}

/// The preset the machine writes, not the one the design was made for.
#[test]
fn the_sheet_has_the_preset_it_was_compared_with() {
    let mut b = Shop::new("mat-12x12");
    b.kitchen = b.s.machines.file_output(&b.s.profiles).unwrap().id.clone();
    b.run("job.set_plotter", json!({ "id": "file-output-hpgl" }));
    b.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let pick = b.pick("a", 1);
    let writes = "file-output-hpgl-lines";
    file_output_writes(&mut b.s, writes);
    let sheet = b.join(&[pick], PLAIN);
    assert_eq!(sheet.document.job.plotter_id, writes);
}

/// Values typed for another blade keep their warning, whichever design has
/// it.
#[test]
fn values_typed_for_another_blade_are_still_said() {
    let mut b = Shop::new("mat-12x12");
    let mut blade = |name: &str, angle_deg| {
        let new = NewTool::Blade {
            angle_deg,
            offset_mm: 0.4,
            numbered_cap: false,
            name: name.into(),
        };
        b.s.add_tool(&b.kitchen, new, None).unwrap()
    };
    let (deep, fine) = (blade("Deep", 60.0), blade("Fine", 30.0));
    b.rect("r", [30.0, 40.0, 20.0, 20.0]);
    let with = |b: &Shop, values_for: &str| {
        let mut p = b.pick("a", 1);
        let step = &mut p.entry.job.steps[0];
        step.tool_id = Some(deep.clone());
        step.tool_name = "Deep".into();
        (step.speed, step.force, step.passes) = (Some(4), Some(9), Some(1));
        step.values_for = Some(values_for.into());
        p
    };
    let (right, wrong) = (with(&b, &deep), with(&b, &fine));
    let values_for = |picks: &[Pick]| {
        let doc = b.join(picks, PLAIN).document;
        doc.job.steps[0].values_for.clone()
    };
    assert_eq!(values_for(std::slice::from_ref(&right)), Some(deep.clone()));
    assert_eq!(
        values_for(&[right.clone(), wrong.clone()]),
        Some(fine.clone())
    );
    assert_eq!(values_for(&[wrong, right]), Some(fine));
}

#[test]
fn only_what_is_cut_counts_for_the_size() {
    let mut b = Shop::new("mat-12x12");
    let back = b.rect("back", [40.0, 40.0, 30.0, 20.0]);
    b.mode(back, "visible_outline");
    let front = b.rect("front", [20.0, 45.0, 30.0, 5.0]);
    b.skip(front);
    let sheet = b.join(&[b.pick("a", 1)], PLAIN);
    let (w, h) = sheet.used_mm;
    assert!(close(w, 30.0, 0.01) && close(h, 20.0, 0.01), "{w} {h}");
    let uncut = |o: &&flatcraft_core::document::Object| !object_is_cut(&sheet.document, o);
    assert_eq!(sheet.document.objects.iter().filter(uncut).count(), 1);
}

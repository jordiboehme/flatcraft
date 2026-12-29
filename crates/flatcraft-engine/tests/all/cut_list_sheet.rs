//! Many designs of the cut list packed onto one sheet: where the pieces
//! lie, and that each is cut as it would be alone.

use std::sync::Arc;

use flatcraft_core::document::{Document, ObjectId};
use flatcraft_core::project;
use flatcraft_device::PresetInfo;
use flatcraft_engine::cut_list::sheet::{self, NoRoom, Options, Pick, Sheet};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{Entry, fits, store, take};
use flatcraft_engine::cutlog;
use flatcraft_engine::earlier::around::OnSheet;
use flatcraft_engine::jobs::{FrozenJob, freeze};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::offset::links::object_is_cut;
use flatcraft_engine::session::{CommandError, DocState, Session};
use flatcraft_path::plan::ToolpathKind;
use kurbo::{ParamCurveNearest, Point, Rect, Vec2};
use serde_json::{Value, json};

use crate::common::{Dirs, LETTER_O, dirs, file_output_writes, import_svg, run, session};

const CAMEO: &str = "silhouette-cameo-2";
const VINYL: &str = "adhesive-vinyl-permanent";
const IRON_ON: &str = "heat-transfer-vinyl";
const ROLL: &str = "no-mat";
pub(crate) const PLAIN: Options = Options {
    gap_mm: 5.0,
    may_turn: false,
    earlier: OnSheet::NOTHING,
};
const TURNING: Options = Options {
    gap_mm: 5.0,
    may_turn: true,
    earlier: OnSheet::NOTHING,
};

/// A session with the Cameo 2 "Kitchen".
pub(crate) struct Shop {
    pub(crate) d: Dirs,
    pub(crate) s: Session,
    pub(crate) kitchen: MachineId,
    preset: String,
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
    pub(crate) fn new(media: &str) -> Self {
        let d = dirs();
        let s = session(&d);
        Self::on(d, s, CAMEO, media)
    }

    /// [`Shop::new`] with the preset `preset` for the machine.
    pub(crate) fn on(d: Dirs, mut s: Session, preset: &str, media: &str) -> Self {
        let kitchen = add_machine(&mut s, preset, "Kitchen");
        s.machines.save(d.config.path()).unwrap();
        let preset = preset.to_string();
        let mut shop = Self {
            d,
            s,
            kitchen,
            preset,
        };
        shop.empty(media);
        shop
    }

    pub(crate) fn empty(&mut self, media: &str) {
        *self.s.doc_mut() = DocState::new(self.s.new_doc_state().document);
        self.run("job.set_plotter", json!({ "id": self.preset }));
        self.run("job.set_media", json!({ "id": media }));
        self.run("job.set_material", json!({ "id": VINYL }));
    }

    pub(crate) fn run(&mut self, id: &str, params: Value) -> Value {
        run(&mut self.s, id, params)
    }

    fn at(&mut self, id: u64, x: f64, y: f64) -> u64 {
        self.run("object.move", json!({ "ids": [id], "x_mm": x, "y_mm": y }));
        id
    }

    pub(crate) fn rect(&mut self, name: &str, [x, y, w, h]: [f64; 4]) -> u64 {
        self.shape(name, [x, y, w, h], &format!("M0 0H{w}V{h}H0Z"))
    }

    /// An "L", which shows a mirror and a turn.
    fn ell(&mut self, name: &str, [x, y, w, h]: [f64; 4]) -> u64 {
        let (a, b) = (w / 4.0, h * 0.75);
        self.shape(name, [x, y, w, h], &format!("M0 0H{a}V{b}H{w}V{h}H0Z"))
    }

    pub(crate) fn shape(&mut self, name: &str, [x, y, w, h]: [f64; 4], path: &str) -> u64 {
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
        let plotter = self.s.profiles.plotter(&self.preset).unwrap();
        plotter.cutting_area_for(media, None).unwrap()
    }

    /// The place in Layout counts, on a roll too.
    fn stay_put(&mut self, media: &str) {
        if media == ROLL {
            self.run("job.set_start_at_origin", json!({ "on": false }));
        }
    }

    pub(crate) fn weed(&mut self, params: Value) {
        self.run("job.set_weeding", params);
    }

    /// A stencil "O" at 20,20 with a bridge across its left side.
    pub(crate) fn bridged(&mut self) -> u64 {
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
    pub(crate) fn pick(&self, name: &str, count: u32) -> Pick {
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
            recent: false,
        }
    }

    pub(crate) fn join(&self, picks: &[Pick], o: Options) -> Sheet {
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
        s.profiles = self.s.profiles.clone();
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
                holder: t.runs().into_iter().flat_map(|r| r.points).collect(),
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

    /// Asserts that every piece of the entry `id` is cut as `design` alone,
    /// all steps together, and gives how many are turned.
    #[track_caller]
    fn is_cut_as_alone(&self, sheet: &Sheet, id: &Row, design: &Document) -> usize {
        let laps = |steps: &[Vec<Line>], ids: Option<&[ObjectId]>| -> Laps {
            let own = |l: &&Line| {
                l.kind == ToolpathKind::Cut && ids.is_none_or(|ids| ids.contains(&l.object))
            };
            let step = |(i, lines): (usize, &Vec<Line>)| -> Laps {
                let own = lines.iter().filter(own);
                own.map(|l| (i, l.lap.clone())).collect()
            };
            steps.iter().enumerate().flat_map(step).collect()
        };
        let joined = self.cut(&sheet.document);
        let alone = laps(&self.cut(design), None);
        let ways = [0.0, 90.0, -90.0].map(|deg| turned_by(&alone, deg));
        let mut turned = 0;
        for (_, ids) in sheet.pieces.iter().filter(|(of, _)| of == id) {
            let own = turned_by(&laps(&joined, Some(ids)), 0.0);
            let way = ways.iter().position(|way| same_laps(&own, way));
            let way = way.unwrap_or_else(|| panic!("{own:?}\nalone:\n{:?}", ways[0]));
            turned += usize::from(way > 0);
        }
        turned
    }
}

/// The laps of a design, each with the number of its step.
type Laps = Vec<(usize, Vec<Point>)>;

/// `laps` turned, with the top left of all of them at 0,0.
fn turned_by(laps: &Laps, deg: f64) -> Laps {
    let turn = kurbo::Affine::rotate(deg.to_radians());
    let turn = |p: &Point| turn * *p;
    let all = laps.iter().flat_map(|(_, lap)| lap).map(turn);
    let first = all.reduce(|a, b| Point::new(a.x.min(b.x), a.y.min(b.y)));
    let from = first.expect("it cuts something").to_vec2();
    let lap = |(step, lap): &(usize, Vec<Point>)| {
        let points = lap.iter().map(|p| turn(p) - from);
        (*step, points.collect())
    };
    laps.iter().map(lap).collect()
}

/// Whether two designs cut the same lines, wherever the knife starts.
fn same_laps(a: &Laps, b: &Laps) -> bool {
    let on = |p: &Point, lap: &[Point]| {
        let mut parts = lap.windows(2).map(|w| kurbo::Line::new(w[0], w[1]));
        parts.any(|part| part.nearest(*p, 1e-9).distance_sq < 0.03 * 0.03)
    };
    let covers = |a: &[Point], b: &[Point]| a.iter().all(|p| on(p, b));
    let mut rest: Vec<_> = b.iter().collect();
    a.len() == b.len()
        && a.iter().all(|(step, lap)| {
            let same = |(of, other): &&(usize, Vec<Point>)| {
                of == step && covers(lap, other) && covers(other, lap)
            };
            let found = rest.iter().position(same);
            found.map(|i| rest.swap_remove(i)).is_some()
        })
}

/// One toolpath.
#[derive(Debug, Clone)]
struct Line {
    object: ObjectId,
    kind: ToolpathKind,
    points: Vec<Point>,
    /// One lap of `points`.
    lap: Vec<Point>,
    /// Where the blade holder goes.
    holder: Vec<Point>,
}

#[track_caller]
fn of_points<'a>(lines: impl Iterator<Item = &'a Line>) -> Rect {
    let points = lines.flat_map(|l| &l.points);
    let boxes = points.map(|p| Rect::from_points(*p, *p));
    boxes.reduce(|a, b| a.union(b)).expect("it cuts something")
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

/// The row of an entry of the list.
fn on_list(entry: &Entry) -> Row {
    Row::Entry(entry.id.clone())
}

fn count_of(list: &[(Row, u32)], entry: &Entry) -> u32 {
    let own = list.iter().filter(|(row, _)| *row == on_list(entry));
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
        b.is_cut_as_alone(&sheet, &on_list(&behind.entry), &alone);
        b.is_cut_as_alone(&sheet, &on_list(&covered.entry), b.design());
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
        b.each_is_cut_as_alone(&b.join(&[b.pick("a", 12)], gap_0.clone()));
    }
    let mut b = Shop::new("mat-12x12");
    b.bridged();
    b.each_is_cut_as_alone(&b.join(&[b.pick("a", 12)], gap_0.clone()));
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

/// A pen draws without bridges and keeps no sheet.
#[test]
fn a_pen_step_holds_on_to_nothing() {
    let mut b = Shop::new("mat-12x12");
    b.run("steps.set", json!({ "id": 1, "tool": "pen" }));
    let r = b.rect("r", [20.0, 20.0, 20.0, 20.0]);
    let plain = b.pick("Star", 1);
    b.run("object.set_keep", json!({ "ids": [r], "keep": "stencil" }));
    let stencil = b.pick("Frame", 1);
    // A bridge comes to a pen step only with its shapes.
    let mut bridged = {
        b.run("object.set_keep", json!({ "ids": [r], "keep": "pieces" }));
        b.run("steps.set", json!({ "id": 1, "tool": "blade" }));
        b.rect("s", [50.0, 20.0, 20.0, 20.0]);
        let points = json!({ "points_mm": [[35.0, 30.0], [55.0, 30.0]] });
        b.run("object.add_bridge", points);
        b.pick("Rocket", 1)
    };
    bridged.entry.job = plain.entry.job.clone();
    let mut design = (*bridged.design).clone();
    design.job = plain.entry.job.clone();
    bridged.design = Arc::new(design);
    let sheet = b.join(&[bridged, stencil], PLAIN);
    assert_eq!(sheet.pieces.len(), 2);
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
            let sheet = b.join(
                &[a.clone(), c.clone()],
                Options {
                    gap_mm,
                    may_turn,
                    ..PLAIN
                },
            );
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

/// The holder of a steered blade runs ahead of the cut. It stays inside too,
/// and so does a whole weed box.
#[test]
fn the_blade_holder_stays_inside() {
    const HPGL: &str = "skycut-makercraft";
    // The offset of the blade and the room for rounding.
    let ahead = 0.25 + 0.05;
    for (media, at_origin) in [("mat", false), ("roll", false), ("roll", true)] {
        for margin in [None, Some(6.0)] {
            let d = dirs();
            let mut s = session(&d);
            // No shipped preset steers the blade on a mat.
            let mut p = s.profiles.plotter(HPGL).unwrap();
            let mut mat = flatcraft_device::Media {
                id: "mat".into(),
                kind: flatcraft_device::MediaKind::Mat,
                ..p.media[0].clone()
            };
            (mat.height_mm, mat.grid.height_mm) = (200.0, 200.0);
            p.media.push(mat);
            (p.id, p.name) = ("steered".into(), "Steered".into());
            s.profiles.save_user_plotter(&p, HPGL).unwrap();
            let mut b = Shop::on(d, s, "steered", media);
            let area = b.area(media);
            let what = format!("{media} {at_origin} {margin:?}");
            let mut design = |w: f64| {
                b.empty(media);
                b.run("steps.set", json!({ "id": 1, "speed": 5, "force": 10 }));
                if media == "roll" {
                    b.run("job.set_start_at_origin", json!({ "on": at_origin }));
                }
                if let Some(mm) = margin {
                    b.weed(json!({ "box": true, "margin_mm": mm }));
                }
                b.ell("l", [20.0, 20.0, w, 30.0]);
                b.pick("a", 2)
            };
            // At the origin the holder may use the edge of the roll.
            let beside = match (at_origin, margin) {
                (true, None) => 0.0,
                (_, margin) => margin.unwrap_or(0.0) + ahead,
            };
            let widest = area.width() - 2.0 * beside;
            let (fits, larger) = (design(widest), design(widest + 0.1));
            let sheet = b.join(&[fits], PLAIN);
            assert_eq!(sheet.pieces.len(), 2, "{what}");
            let job = b.job(&sheet.document);
            let mut warnings = job.steps[0].summary.warnings.iter();
            assert!(!warnings.any(|w| w.contains("weed")), "{what}");
            if !at_origin {
                let lines = b.cut(&sheet.document).remove(0);
                let holder = lines.iter().flat_map(|l| &l.holder);
                let holder = holder.map(|p| Rect::from_points(*p, *p));
                let holder = holder.reduce(|a, b| a.union(b)).unwrap();
                assert!(holds(area, holder), "{what}: {holder:?} {area:?}");
            }
            let sheet = b.join(&[larger], PLAIN);
            assert_eq!(sheet.too_large.len(), 1, "{what}");
        }
    }
}

/// A shape `w` mm wide with a bridge over a notch in its left edge. The
/// bridge sticks out by 1 mm.
fn notched(b: &mut Shop, w: f64) {
    let path = format!("M0 0H{w}V60H0V40H20V20H0Z");
    b.shape("r", [10.0, 10.0, w, 60.0], &path);
    let points = json!({ "points_mm": [[10.0, 20.0], [10.0, 60.0]] });
    b.run("object.add_bridge", points);
    let bridge = b.design().objects.iter().find_map(|o| o.bridge.as_ref());
    assert_eq!(bridge.unwrap().width_mm, 2.0);
}

/// A bridge over a notch in the left edge sticks out there, and at the right
/// once the whole layout is mirrored.
#[test]
fn a_mirrored_bridge_stays_inside() {
    let area = Shop::new("mat-12x12").area("mat-12x12");
    let join = |mirror: &str, less: f64| {
        let mut b = Shop::new("mat-12x12");
        notched(&mut b, area.width() - less);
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
    assert_eq!(sheet.placed, [(on_list(&big.entry), 6)]);
    assert_eq!(sheet.left, [(on_list(&big.entry), 2)]);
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
            let pieces = sheet
                .pieces
                .iter()
                .filter(|(row, _)| *row == on_list(&p.entry));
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
    assert_eq!(sheet.placed, [(on_list(&small.entry), 1)]);
    assert!(
        sheet.left.is_empty(),
        "never offered again: {:?}",
        sheet.left
    );
    let [t] = &sheet.too_large[..] else {
        panic!("{:?}", sheet.too_large);
    };
    assert_eq!(t.row, on_list(&long.entry));
    let near = |a: (f64, f64), b: (f64, f64)| close(a.0, b.0, 0.01) && close(a.1, b.1, 0.01);
    assert!(
        near(t.size_mm, (400.0, 50.0)) && near(t.free_mm, free),
        "{t:?}"
    );
    // It fits turned, and turning is off.
    assert_eq!(t.why, NoRoom::TurningOff);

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

/// Each reason has its own words, which say what to do. None is offered
/// again as "left".
#[test]
fn why_a_design_is_too_large() {
    let mut b = Shop::new("mat-12x24");
    let area = b.area("mat-12x24");
    let free = format!("{} x {} mm", area.width(), area.height());
    let mut wrong = Vec::new();
    let mut check = |sheet: Sheet, why: NoRoom, says: &str| {
        let [t] = &sheet.too_large[..] else {
            wrong.push(format!("{why:?}: {:?}", sheet.too_large));
            return;
        };
        let says = says.replace("FREE", &free);
        if t.why != why || t.text("Fox") != says || !sheet.left.is_empty() {
            wrong.push(format!("{why:?}: {:?} {}", t.why, t.text("Fox")));
        }
    };

    b.rect("r", [10.0, 10.0, 400.0, 320.5]);
    let says = "Fox is too large: 400 x 320.5 mm, and there is room for FREE. Make it smaller in Layout, or pick a larger mat or a wider roll in Prepare, and put it on the cut list again.";
    check(b.join(&[b.pick("a", 2)], TURNING), NoRoom::Size, says);
    check(b.join(&[b.pick("a", 2)], PLAIN), NoRoom::Size, says);

    b.empty("mat-12x24");
    b.rect("r", [10.0, 10.0, 400.0, 50.0]);
    let says = "Fox is 400 x 50 mm and there is room for FREE, so it fits only when it is turned. Turn on May turn the pieces.";
    check(b.join(&[b.pick("a", 2)], PLAIN), NoRoom::TurningOff, says);

    // Two loose parts, each mirrored where it is.
    b.empty("mat-12x24");
    b.rect("r", [10.0, 10.0, 200.0, 50.0]);
    b.rect("s", [220.0, 10.0, 190.0, 50.0]);
    b.mirror("each_group");
    let says = "Fox is 400 x 50 mm and there is room for FREE, so it fits only when it is turned. FlatCraft can't turn it, because its parts are each mirrored in place. Make all of it one group or turn it by 90 degrees in Layout, and put it on the cut list again.";
    for how in [TURNING, PLAIN] {
        check(b.join(&[b.pick("a", 1)], how), NoRoom::PartsInPlace, says);
    }

    // Only the blade step is mirrored.
    let says = "Fox is 320 x 50 mm and there is room for FREE, so it fits only when it is turned. FlatCraft can't turn it, because only some of its steps are mirrored. Turn it by 90 degrees in Layout, and put it on the cut list again.";
    b.empty("mat-12x24");
    pen_on_iron_on(&mut b, [10.0, 40.0, 320.0, 50.0]);
    b.mirror("layout");
    check(b.join(&[b.pick("a", 1)], TURNING), NoRoom::StepsApart, says);

    // A skipped front that reaches too far, either way round.
    b.empty("mat-12x24");
    let back = b.rect("back", [10.0, 10.0, 50.0, 50.0]);
    b.mode(back, "visible_outline");
    let front = b.rect("front", [10.0, 30.0, 700.0, 10.0]);
    b.skip(front);
    let says = "Fox cuts 50 x 50 mm and there is room for FREE, but something in it that is not cut, or a bridge, reaches further. Make that smaller or delete it in Layout, and put it on the cut list again.";
    check(b.join(&[b.pick("a", 1)], TURNING), NoRoom::NotCut, says);
    assert!(wrong.is_empty(), "{wrong:#?}");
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

/// An "L" of iron-on with a drawing at its top left.
fn pen_on_iron_on(b: &mut Shop, r: [f64; 4]) {
    b.run("job.set_material", json!({ "id": IRON_ON }));
    b.ell("l", r);
    let step = b.run("steps.add", json!({}))["id"].clone();
    b.run("steps.set", json!({ "id": step, "tool": "pen" }));
    let drawn = b.rect("r", [r[0] + 2.0, r[1] + 2.0, 5.0, 5.0]);
    b.run("object.set_step", json!({ "ids": [drawn], "step": step }));
}

/// The cut mirrors the whole sheet but not what the pen draws: a drawing
/// would land on another piece.
#[test]
fn a_mirror_that_takes_the_steps_of_a_piece_apart_is_refused() {
    let mut b = Shop::new("mat-12x12");
    pen_on_iron_on(&mut b, [30.0, 40.0, 40.0, 20.0]);
    b.mirror("layout");
    b.join(&[b.pick("a", 1)], TURNING);
    let says = "Whole layout mirrors only some of the steps here, so the steps of a design would no longer meet. Set Mirror to Each group in place in Prepare and put the designs on the cut list again, or cut one piece at a time.";
    assert_eq!(b.refusal(&[b.pick("a", 2)], PLAIN), says);
    b.mirror("each_group");
    let sheet = b.join(&[b.pick("a", 2)], TURNING);
    b.each_is_cut_as_alone(&sheet);
}

/// Five designs of 60 x 165 mm: four stand side by side, and there is room
/// for the fifth only when it is turned. Mirrored in place, only a design
/// that flips as one can be: loose parts would each land the other way round
/// than the design as a whole.
#[test]
fn a_piece_turns_only_when_it_is_cut_the_same() {
    type Build = fn(&mut Shop);
    fn loose(b: &mut Shop) -> [u64; 2] {
        let top = b.ell("top", [20.0, 20.0, 60.0, 100.0]);
        [top, b.ell("below", [20.0, 125.0, 60.0, 60.0])]
    }
    fn group(b: &mut Shop, ids: [u64; 2]) {
        b.run("object.group", json!({ "ids": ids }));
    }
    /// The lower part in a step of its own.
    fn two_steps(b: &mut Shop) -> [u64; 2] {
        let ids = loose(b);
        let step = b.run("steps.add", json!({}))["id"].clone();
        let params = json!({ "ids": [ids[1]], "step": step });
        b.run("object.set_step", params);
        ids
    }
    fn outline(b: &mut Shop) {
        let l = b.ell("l", [23.0, 23.0, 54.0, 159.0]);
        let params = json!({ "ids": [l], "distance_mm": 3, "cut_original": true });
        b.run("object.offset", params);
    }
    /// Two parts with a bridge from one to the other.
    fn bridge(b: &mut Shop) -> [u64; 2] {
        let ids = loose(b);
        let points = json!({ "points_mm": [[30.0, 110.0], [30.0, 135.0]] });
        let hosts = b.run("object.add_bridge", points)["hosts"].clone();
        assert_eq!(hosts, json!(ids));
        ids
    }
    /// A skipped front over the edge of the back.
    fn covered(b: &mut Shop) -> [u64; 2] {
        let back = b.ell("back", [26.0, 20.0, 54.0, 165.0]);
        b.mode(back, "visible_outline");
        let front = b.rect("front", [20.0, 50.0, 40.0, 30.0]);
        b.skip(front);
        [back, front]
    }
    // Whether it turns: right way round, whole layout, each group in place.
    let cases: [(&str, Build, [bool; 3]); 13] = [
        (
            "one shape",
            |b| {
                b.ell("l", [20.0, 20.0, 60.0, 165.0]);
            },
            [true; 3],
        ),
        (
            "loose parts",
            |b| {
                loose(b);
            },
            [true, true, false],
        ),
        (
            "one group",
            |b| {
                let ids = loose(b);
                group(b, ids);
            },
            [true; 3],
        ),
        (
            "loose, two steps",
            |b| {
                two_steps(b);
            },
            [true, true, false],
        ),
        (
            "an outline in another step",
            |b| {
                outline(b);
                let step = b.run("steps.add", json!({}))["id"].clone();
                let id = b.design().objects.iter().find(|o| o.offset.is_some());
                let params = json!({ "ids": [id.unwrap().id.0], "step": step });
                b.run("object.set_step", params);
            },
            [true; 3],
        ),
        ("an outline", outline, [true; 3]),
        (
            "an outline and a loose part",
            |b| {
                let l = b.ell("l", [23.0, 23.0, 54.0, 94.0]);
                let params = json!({ "ids": [l], "distance_mm": 3, "cut_original": true });
                b.run("object.offset", params);
                b.ell("below", [20.0, 125.0, 60.0, 60.0]);
            },
            [true, true, false],
        ),
        (
            "a bridge between loose parts",
            |b| {
                bridge(b);
            },
            [true, true, false],
        ),
        (
            "a bridge in a group",
            |b| {
                let ids = bridge(b);
                group(b, ids);
            },
            [true; 3],
        ),
        (
            "a bridge in one shape",
            |b| {
                let path = "M0 0H60V165H0V60H20V40H0Z";
                b.shape("notched", [20.0, 20.0, 60.0, 165.0], path);
                let points = json!({ "points_mm": [[30.0, 50.0], [30.0, 90.0]] });
                b.run("object.add_bridge", points);
            },
            [true; 3],
        ),
        (
            "a loose skipped front",
            |b| {
                covered(b);
            },
            [true, true, false],
        ),
        (
            "a skipped front in the group",
            |b| {
                let ids = covered(b);
                group(b, ids);
            },
            [true; 3],
        ),
        (
            "welded parts",
            |b| {
                let top = b.ell("top", [20.0, 20.0, 60.0, 100.0]);
                let below = b.ell("below", [20.0, 100.0, 60.0, 85.0]);
                b.mode(top, "merged_outline");
                b.mode(below, "merged_outline");
            },
            [true, true, false],
        ),
    ];
    let mut wrong = Vec::new();
    for (name, build, turns) in cases {
        for (mirror, turns) in ["off", "layout", "each_group"].into_iter().zip(turns) {
            let mut b = Shop::new("mat-12x12");
            build(&mut b);
            b.mirror(mirror);
            let pick = b.pick("a", 5);
            let sheet = b.join(std::slice::from_ref(&pick), TURNING);
            let same = || b.is_cut_as_alone(&sheet, &on_list(&pick.entry), b.design());
            let turned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(same));
            let (pieces, want) = (sheet.pieces.len(), usize::from(turns));
            match turned {
                Ok(turned) if (pieces, turned) == (4 + want, want) => {}
                Ok(turned) => wrong.push(format!("{name}, {mirror}: {pieces}, {turned} turned")),
                Err(_) => wrong.push(format!("{name}, {mirror}: cut otherwise than alone")),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Only the blade step is mirrored, so a turned piece would have its drawing
/// somewhere else on the shape. Too wide to fit as it lies.
#[test]
fn a_piece_with_a_step_that_is_not_mirrored_does_not_turn() {
    for (mirror, fits) in [("off", true), ("layout", false), ("each_group", false)] {
        let mut b = Shop::new("mat-12x24");
        pen_on_iron_on(&mut b, [10.0, 40.0, 320.0, 50.0]);
        b.mirror(mirror);
        let sheet = b.join(&[b.pick("a", 1)], TURNING);
        assert_eq!(sheet.pieces.len(), usize::from(fits), "{mirror}");
        assert_eq!(sheet.too_large.is_empty(), fits, "{mirror}");
    }
}

/// The other app mirrors an export, so nothing is mirrored here: nothing is
/// refused, the whole area is there, and loose parts turn.
#[test]
fn an_export_is_packed_as_nothing_flips() {
    for mirror in ["layout", "each_group"] {
        let d = dirs();
        let s = session(&d);
        let mut b = Shop::on(d, s, "cricut-design-space-svg", "mat-12x24");
        pen_on_iron_on(&mut b, [10.0, 40.0, 320.0, 50.0]);
        b.mirror(mirror);
        let sheet = b.join(&[b.pick("a", 2)], TURNING);
        assert_eq!(sheet.pieces.len(), 2, "{mirror}: {:?}", sheet.too_large);

        b.empty("mat-12x24");
        let w = b.area("mat-12x24").width() - 1.0;
        b.run("job.set_material", json!({ "id": IRON_ON }));
        notched(&mut b, w);
        b.mirror(mirror);
        let sheet = b.join(&[b.pick("a", 1)], PLAIN);
        assert_eq!(sheet.pieces.len(), 1, "{mirror}: {:?}", sheet.too_large);
    }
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

/// A Cameo 2 with the blades "Deep" and "Fine" and a design for "Deep".
/// `rated` puts good cuts with "Deep" in the cut log: one with 2 passes at
/// blade setting 4, then three with 1 pass at 2.
struct TwoBlades {
    b: Shop,
    deep: String,
    fine: String,
    base: Pick,
}

/// The speed, force, passes and blade setting typed for a step.
type Typed = (Option<u8>, Option<u8>, Option<u32>, Option<u8>);

impl TwoBlades {
    fn new(rated: bool) -> Self {
        let mut b = Shop::new("mat-12x12");
        let mut blade = |name: &str, angle_deg| {
            let new = NewTool::Blade {
                angle_deg,
                offset_mm: 0.4,
                numbered_cap: true,
                name: name.into(),
            };
            b.s.add_tool(&b.kitchen, new, None).unwrap()
        };
        let (deep, fine) = (blade("Deep", 60.0), blade("Fine", 30.0));
        if rated {
            let cuts = [(2, 4, 14), (1, 2, 8), (1, 2, 8), (1, 2, 8)];
            let line = |(i, (passes, depth, force)): (usize, (u32, u8, u8))| {
                let record = json!({
                    "schema": 1, "app": "0.5.0", "type": VINYL, "machine": CAMEO,
                    "blade": deep, "blade_depth": depth, "cut_intent": "kiss",
                    "date": "2026-12", "origin": "send",
                    "cut": [{ "speed": 5, "force": force, "passes": passes, "result": "worked" }],
                });
                let local = json!({
                    "id": format!("r-{i}"), "machine_id": b.kitchen, "material": VINYL,
                    "at": format!("2026-12-2{i}T10:00:00Z"),
                });
                json!({ "kind": "result", "record": record, "local": local }).to_string() + "\n"
            };
            let text: String = cuts.into_iter().enumerate().map(line).collect();
            std::fs::write(cutlog::path(b.d.config.path()), text).unwrap();
            let log = b.s.cut_log();
            assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
            assert_eq!(log.records().len(), 4);
        }
        b.rect("r", [30.0, 40.0, 20.0, 20.0]);
        let mut base = b.pick("a", 1);
        let step = &mut base.entry.job.steps[0];
        step.tool_id = Some(deep.clone());
        step.tool_name = "Deep".into();
        Self {
            b,
            deep,
            fine,
            base,
        }
    }

    /// The design with these values, typed for the blade `values_for`.
    fn typed(&self, (speed, force, passes, setting): Typed, values_for: &str) -> Pick {
        let mut p = self.base.clone();
        let step = &mut p.entry.job.steps[0];
        (step.speed, step.force, step.passes) = (speed, force, passes);
        step.blade_setting = setting;
        step.values_for = Some(values_for.into());
        p
    }

    /// The speed, force, passes and blade setting `p` is cut with.
    fn cut_with(&self, p: &Pick) -> (u8, u8, u32, Option<u8>) {
        let step = &p.entry.job.steps[0];
        let mut design = self.b.design().clone();
        design.job.plotter_id = CAMEO.into();
        let m = self.b.s.resolve_step(&design, step).unwrap();
        (
            step.speed.unwrap_or(m.speed),
            step.force.unwrap_or(m.force),
            step.passes.unwrap_or(m.passes),
            step.blade_setting.or(m.blade_depth),
        )
    }

    fn facts(&self, p: &Pick) -> fits::Facts {
        fits::facts(&self.b.s, &p.entry).unwrap()
    }

    /// Joins two that fit together. The sheet has to come to what both are.
    fn joins(&self, first: &Pick, other: &Pick) {
        let picks = [first.clone(), other.clone()];
        let what = || {
            let of = |p: &Pick| {
                let s = &p.entry.job.steps[0];
                (s.speed, s.force, s.passes, s.blade_setting)
            };
            format!("{:?} and {:?}", of(first), of(other))
        };
        let sheet = (self.b.try_join(&picks, PLAIN)).unwrap_or_else(|e| panic!("{}: {e}", what()));
        let mut own = first.clone();
        own.entry.job = sheet.document.job;
        let own = self.facts(&own);
        for p in [first, other] {
            assert_eq!(fits::differs(&self.facts(p), &own), None, "{}", what());
        }
    }
}

/// The values of a step come from one design. A mix can be of a pool of
/// cuts that neither design has.
#[test]
fn a_step_takes_its_values_from_one_design() {
    let t = TwoBlades::new(true);
    let open = t.typed((None, None, None, None), &t.deep);
    assert_eq!(t.cut_with(&open).2, 1, "1 pass is the strongest pool");
    let other = t.typed((Some(5), None, None, Some(4)), &t.fine);
    let (speed, force, passes, setting) = t.cut_with(&other);
    assert_eq!((passes, setting), (2, Some(4)));
    let first = t.typed((Some(speed), Some(force), Some(passes), None), &t.deep);
    assert_eq!(t.cut_with(&first), t.cut_with(&other));
    t.joins(&first, &other);
    t.joins(&other, &first);
    // The rest of the step stays that of the first design.
    let mut named = first.clone();
    let step = &mut named.entry.job.steps[0];
    (step.name, step.note) = ("Mine".into(), "Careful".into());
    let sheet = t.b.join(&[named, other], PLAIN);
    let step = &sheet.document.job.steps[0];
    assert_eq!(
        (step.name.as_str(), step.note.as_str()),
        ("Mine", "Careful")
    );
    assert_eq!((step.force, step.blade_setting), (None, Some(4)));
}

/// Whatever fits together can be joined, however its values came to be.
#[test]
fn what_fits_together_can_be_joined() {
    for rated in [false, true] {
        let t = TwoBlades::new(rated);
        let pools = [(Some(1), Some(2)), (Some(2), Some(4))];
        let [one, two] = pools
            .map(|(passes, setting)| t.cut_with(&t.typed((None, None, passes, setting), &t.deep)));
        let mut all: Vec<Typed> = Vec::new();
        for speed in [None, Some(two.0)] {
            for force in [None, Some(one.1), Some(two.1)] {
                for passes in [None, Some(1), Some(2)] {
                    for setting in [None, Some(2), Some(4)] {
                        all.push((speed, force, passes, setting));
                    }
                }
            }
        }
        for (of_first, of_other) in [(&t.deep, &t.fine), (&t.fine, &t.deep)] {
            let with = |blade: &str| -> Vec<(Pick, fits::Facts)> {
                let pick = |typed: &Typed| t.typed(*typed, blade);
                let picks = all.iter().map(pick);
                picks.map(|p| (p.clone(), t.facts(&p))).collect()
            };
            let mut joined = 0;
            for (first, a) in &with(of_first) {
                for (other, b) in &with(of_other) {
                    if fits::differs(a, b).is_none() {
                        t.joins(first, other);
                        joined += 1;
                    }
                }
            }
            // More than each one with itself.
            assert!(joined > 2 * all.len(), "{joined} of {}", all.len());
        }
    }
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

//! "The roll comes from behind / from the front": a machine that takes only
//! rolls turns its whole job by 180 degrees, and Prepare shows it.

use crate::common;
use common::RunPlan as _;

use std::path::Path;

use common::held::{add_machine, run, runner, send};
use common::{AppHarness, app, app_mut, session, wait_for_workers};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::cut::{START_LINE_UNKNOWN, start_line};
use flatcraft::ui::cut_bar::START;
use flatcraft::ui::machines::Tab;
use flatcraft::ui::prepare::Snapshot;
use flatcraft::ui::{Action, Workspace};
use flatcraft_device::{PlotterProfile, Protocol};
use flatcraft_engine::jobs::state::Payload;
use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_MARKED};
use flatcraft_engine::machines::{EjectReason, MachineId};
use flatcraft_engine::start::{Edge, RollFrom};
use flatcraft_mcp::SharedSession;
use kurbo::Point;
use serde_json::json;

const JINKA: &str = "jinka-xl-pro-1351";
const VEVOR: &str = "vevor-sk-720t";
const SKYCUT: &str = "skycut-makercraft";
const ROW: &str = "The roll comes";
const BEHIND: &str = "From behind";
const FRONT: &str = "From the front";
const IN_MENU: [&str; 2] = [
    "The roll comes from behind",
    "The roll comes from the front",
];
const WIDE: [f32; 2] = [1400.0, 900.0];

// ---------------------------------------------------------------- helpers

fn own_preset(dir: &Path, id: &str, name: &str, body: &str) {
    let plotters = dir.join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let text = format!("id = \"{id}\"\nname = \"{name}\"\n{body}");
    std::fs::write(plotters.join(format!("{id}.toml")), text).unwrap();
}

/// A design with one F, 30 mm wide and 40 mm high, on `preset`.
fn an_f(s: &SharedSession, preset: &str) {
    run(s, "job.set_plotter", json!({ "id": preset }));
    let g = s.lock().unwrap();
    let roll = g.profiles.plotter(preset).unwrap().media[0].id.clone();
    drop(g);
    run(s, "job.set_media", json!({ "id": roll }));
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="40mm" viewBox="0 0 30 40"><path d="M0 0H30V8H9V16H26V24H9V40H0Z"/></svg>"#;
    let id = run(s, "object.import_svg", json!({ "svg": svg, "name": "F" }))["id"].clone();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": 60, "y_mm": 300 }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

fn window(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let mut h = common::harness_sized(dir, s.clone(), WIDE, 8, |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    go(&mut h, Workspace::Prepare);
    h
}

fn go(h: &mut AppHarness, w: Workspace) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::SetWorkspace(w)]);
    wait_for_workers(h);
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true)
}

fn profile(s: &SharedSession, id: &MachineId) -> PlotterProfile {
    let g = s.lock().unwrap();
    let on = &g.machines.get(id).unwrap().profile_id;
    g.profiles.plotter(on).unwrap()
}

fn from(s: &SharedSession, id: &MachineId) -> Option<RollFrom> {
    RollFrom::of(&profile(s, id))
}

fn own_files(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("profiles/plotters")).map_or(0, Iterator::count)
}

type Lines = Vec<Vec<Point>>;

/// The lines `bytes` cut, as the head runs: across the cutter and along the
/// feed from the origin, mm. Read by hand from the HPGL, not with a decoder
/// of FlatCraft. Short ones (the warm-up cut) are left out.
fn cut_lines(bytes: &[u8], p: &PlotterProfile) -> Lines {
    let Protocol::Hpgl { swap_xy, .. } = p.protocol else {
        panic!("no HPGL")
    };
    let text: String = bytes.iter().map(|b| *b as char).collect();
    let (mut down, mut at) = (false, Point::ZERO);
    let mut lines: Lines = Vec::new();
    for command in text.split([';', '\r', '\n']) {
        let command = command.trim();
        let (name, rest) = command.split_at(command.len().min(2));
        match name {
            "PU" => down = false,
            "PD" => down = true,
            "PA" => {}
            _ => continue,
        }
        let numbers: Vec<f64> = rest
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        for pair in numbers.chunks(2) {
            let (a, b) = (pair[0] / p.units_per_mm, pair[1] / p.units_per_mm);
            let to = if swap_xy {
                Point::new(b, a)
            } else {
                Point::new(a, b)
            };
            if down {
                match lines.last_mut() {
                    Some(l) if l.last() == Some(&at) => l.push(to),
                    _ => lines.push(vec![at, to]),
                }
            }
            at = to;
        }
    }
    let long = |l: &Vec<Point>| l.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() > 20.0;
    lines.retain(long);
    assert!(!lines.is_empty(), "{text}");
    lines
}

/// `lines` about the middle of their box, `x` and `y` times `turn`.
fn centred(lines: &Lines, turn: (f64, f64)) -> Lines {
    let all = || lines.iter().flatten();
    let least = |f: fn(&Point) -> f64| all().map(f).fold(f64::INFINITY, f64::min);
    let most = |f: fn(&Point) -> f64| all().map(f).fold(f64::NEG_INFINITY, f64::max);
    let x = (least(|p| p.x) + most(|p| p.x)) / 2.0;
    let y = (least(|p| p.y) + most(|p| p.y)) / 2.0;
    let there = |p: &Point| Point::new((p.x - x) * turn.0, (p.y - y) * turn.1);
    lines
        .iter()
        .map(|l| l.iter().map(there).collect())
        .collect()
}

/// How far a point of one of the two is from the other, at most.
fn apart(a: &Lines, b: &Lines) -> f64 {
    let far = |a: &Lines, b: &Lines| {
        let parts: Vec<kurbo::Line> = b
            .iter()
            .flat_map(|l| l.windows(2).map(|w| kurbo::Line::new(w[0], w[1])))
            .collect();
        let points = a.iter().flat_map(|l| {
            l.windows(2)
                .flat_map(|w| (0..=20).map(move |i| w[0].lerp(w[1], f64::from(i) / 20.0)))
        });
        points
            .map(|p| {
                let near = parts.iter().map(|s| {
                    use kurbo::ParamCurveNearest as _;
                    s.nearest(p, 1e-6).distance_sq
                });
                near.fold(f64::INFINITY, f64::min).sqrt()
            })
            .fold(0.0, f64::max)
    };
    far(a, b).max(far(b, a))
}

/// What Prepare shows for the open design is what machine `id` gets, and the
/// start lies where its preset says. Returns the bytes.
fn agree(h: &mut AppHarness, s: &SharedSession, id: &MachineId, what: &str) -> Vec<u8> {
    wait_for_workers(h);
    let sn = snap(h);
    let p = profile(s, id);
    let machine = sn.choice.machine.as_ref().map(|m| &m.id);
    assert_eq!(machine, Some(id), "{what}: where it goes");
    let roll = sn.roll.expect("a roll");
    let edge = match RollFrom::of(&p) {
        Some(RollFrom::Behind) => Edge::Bottom,
        Some(RollFrom::Front) => Edge::Top,
        None => panic!("{what}: {} has no roll only", p.id),
    };
    assert_eq!(roll.edge, edge, "{what}");
    let (_, dot) = start_line(&sn).expect("a start line");
    let x = if p.axis.mirror_x { roll.width_mm } else { 0.0 };
    let y = if edge == Edge::Bottom {
        roll.length_mm
    } else {
        0.0
    };
    assert_eq!(dot, Point::new(x, y), "{what}");
    let plan = app(h).ui.cut.job().expect("a plan");
    let job = send(s, id);
    let r = runner(s);
    r.wait_settled(job);
    let frozen = r.frozen(job).expect("planned");
    assert_eq!(frozen.profile, p, "{what}");
    let Payload::Commands(sent) = &frozen.steps[0].payload else {
        panic!("no commands")
    };
    let bytes = sent.bytes.clone();
    r.cancel(job);
    r.wait_settled(job);
    assert!(bytes == plan.job.bytes, "{what}: the bytes of the plan");
    // The first cut lies 5 mm from the origin of the cutter, both ways.
    let all = cut_lines(&bytes, &p);
    for of in [|p: &Point| p.x, |p: &Point| p.y] {
        let first = all.iter().flatten().map(of).fold(f64::INFINITY, f64::min);
        assert!((4.4..5.4).contains(&first), "{what}: {first}");
    }
    bytes
}

fn click_undo(h: &mut AppHarness) {
    h.query_all_by_role_and_label(Role::Button, "Undo")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("a notice with Undo")
        .click();
    h.run_plan();
    wait_for_workers(h);
}

fn notices(h: &AppHarness, text: &str) -> usize {
    let all = &app(h).ui.toasts;
    all.iter().filter(|t| t.text == text).count()
}

// ---------------------------------------------------------------- the cut

/// From the bytes: the F comes out turned by 180 degrees, never mirrored, and
/// Prepare shows the F upright with the start at the other end.
#[test]
fn the_f_is_turned_and_never_mirrored() {
    let mixed = "axis = { mirror_x = true, mirror_y = false }\n";
    for (preset, body) in [
        ("user-jinka", Some(format!("inherits = \"{JINKA}\"\n"))),
        (JINKA, None),
        (SKYCUT, None),
        (VEVOR, None),
        ("vevor-eh-720ts", None),
        ("uscutter-mh-mk2", None),
        // One mirror: it keeps its handedness.
        (
            "user-mixed",
            Some(format!("inherits = \"{VEVOR}\"\n{mixed}")),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        if let Some(body) = &body {
            own_preset(dir.path(), preset, "Shop", body);
        }
        let s = session(&dir);
        let id = add_machine(&s, preset, "Shed", None);
        an_f(&s, preset);
        let mut h = window(&dir, &s);
        let was = from(&s, &id).expect("only rolls");
        let before = agree(&mut h, &s, &id, preset);
        let mirrors = profile(&s, &id).axis;
        let at = |h: &mut AppHarness| {
            let sn = snap(h);
            let o = sn.objects[0].id;
            flatcraft::ui::cut::placed_at(&sn, o).unwrap().as_coeffs()
        };
        let other = match was {
            RollFrom::Behind => RollFrom::Front,
            RollFrom::Front => RollFrom::Behind,
        };
        let shown = at(&mut h);
        assert!(app_mut(&mut h).turn_roll(&id, other), "{preset}");
        let after = agree(&mut h, &s, &id, preset);
        assert_eq!(from(&s, &id), Some(other));
        let now = profile(&s, &id).axis;
        assert_eq!(
            (now.mirror_x, now.mirror_y),
            (!mirrors.mirror_x, !mirrors.mirror_y)
        );
        // Upright in the picture, only moved.
        let there = at(&mut h);
        assert_eq!(there[..4], [1.0, 0.0, 0.0, 1.0], "{preset}");
        assert_ne!(there[4..], shown[4..], "{preset}");
        let p = profile(&s, &id);
        let (a, b) = (cut_lines(&before, &p), cut_lines(&after, &p));
        let b = centred(&b, (1.0, 1.0));
        let turned = apart(&centred(&a, (-1.0, -1.0)), &b);
        assert!(turned < 1.0, "{preset}: {turned}");
        for (what, as_it_was) in [
            ("not turned", (1.0, 1.0)),
            ("mirrored", (-1.0, 1.0)),
            ("mirrored", (1.0, -1.0)),
        ] {
            let d = apart(&centred(&a, as_it_was), &b);
            assert!(d > 5.0, "{preset}: {what}, {d}");
        }
        // And back: the same bytes.
        assert!(app_mut(&mut h).turn_roll(&id, was));
        assert!(agree(&mut h, &s, &id, preset) == before, "{preset}");
    }
}

// ---------------------------------------------------------------- presets

/// A built-in preset is copied for the machine, once; what it has already
/// makes nothing. The other machine of the model keeps its roll, also when
/// both are on one own preset.
#[test]
fn only_the_machine_that_was_meant_turns() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let shed = add_machine(&s, JINKA, "Shed", None);
    let attic = add_machine(&s, JINKA, "Attic", None);
    an_f(&s, JINKA);
    let mut h = window(&dir, &s);
    let both = |s: &SharedSession| [from(s, &shed).unwrap(), from(s, &attic).unwrap()];
    assert!(app_mut(&mut h).turn_roll(&shed, RollFrom::Behind));
    assert_eq!((own_files(dir.path()), app(&h).ui.toasts.len()), (0, 0));
    assert!(app_mut(&mut h).turn_roll(&shed, RollFrom::Front));
    assert_eq!(both(&s), [RollFrom::Front, RollFrom::Behind]);
    assert_eq!(own_files(dir.path()), 1);
    assert_eq!(notices(&h, "Shed: the roll comes from the front now."), 1);
    // Its own one changes in place.
    let own = profile(&s, &shed).id;
    assert!(app_mut(&mut h).turn_roll(&shed, RollFrom::Behind));
    assert_eq!(profile(&s, &shed).id, own);
    assert_eq!(own_files(dir.path()), 1);
    assert_eq!(notices(&h, "Shed: the roll comes from behind now."), 1);
    // Shared: the other machine keeps it.
    assert!(app_mut(&mut h).use_preset(&attic, &own, None));
    assert!(app_mut(&mut h).turn_roll(&attic, RollFrom::Front));
    assert_eq!(both(&s), [RollFrom::Behind, RollFrom::Front]);
    assert_eq!(profile(&s, &shed).id, own);
    agree(&mut h, &s, &shed, "the design stays with its machine");
}

/// The Undo of the notice takes back all of it. Cmd+Z of the design and a
/// second change, in any order: what shows is always what is cut.
#[test]
fn undo_in_any_order_keeps_picture_and_cut_together() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, VEVOR, "Shed", None);
    an_f(&s, VEVOR);
    let mut h = window(&dir, &s);
    let first = agree(&mut h, &s, &id, "first");
    assert!(app_mut(&mut h).turn_roll(&id, RollFrom::Behind));
    let turned = agree(&mut h, &s, &id, "turned");
    click_undo(&mut h);
    assert_eq!(profile(&s, &id).id, VEVOR);
    assert_eq!(own_files(dir.path()), 0, "no copy stays");
    assert!(agree(&mut h, &s, &id, "undone") == first);
    // Every order of the four, from the start.
    let edit = |s: &SharedSession, cmd: &str| {
        let origin = flatcraft_engine::session::Origin::User;
        let _ = s.lock().unwrap().execute(cmd, json!({}), origin);
    };
    let orders = [
        [0, 1, 2, 3],
        [0, 2, 1, 3],
        [0, 2, 3, 1],
        [2, 0, 1, 3],
        [0, 1, 1, 2],
        [1, 0, 3, 2],
    ];
    for order in orders {
        let mut trail = Vec::new();
        for what in order {
            match what {
                0 | 1 => {
                    let to = match from(&s, &id).unwrap() {
                        RollFrom::Behind => RollFrom::Front,
                        RollFrom::Front => RollFrom::Behind,
                    };
                    assert!(app_mut(&mut h).turn_roll(&id, to));
                }
                2 => edit(&s, "edit.undo"),
                _ => {
                    if app(&h).ui.toasts.iter().any(|t| t.action.is_some()) {
                        click_undo(&mut h);
                    }
                }
            }
            trail.push(what);
            wait_for_workers(&mut h);
            // An Undo may take the design's own steps back too.
            if s.lock().unwrap().doc().document.objects.is_empty() {
                edit(&s, "edit.redo");
            }
            let bytes = agree(&mut h, &s, &id, &format!("{order:?}: {trail:?}"));
            let from = from(&s, &id).unwrap();
            let same = if from == RollFrom::Front {
                &first
            } else {
                &turned
            };
            let doc = s.lock().unwrap().doc().document.objects[0]
                .transform
                .center_mm;
            // Where the F lies in Layout makes no difference on a roll.
            assert!(bytes == *same, "{order:?}: {trail:?} {doc:?}");
        }
    }
}

/// A job, a mark or changes that are not saved: it waits, and says why.
#[test]
fn a_machine_that_must_not_change_keeps_its_roll() {
    for own in [false, true] {
        for why in [PRESET_BUSY, PRESET_MARKED, SAVE_FIRST] {
            let dir = tempfile::tempdir().unwrap();
            own_preset(
                dir.path(),
                "user-shop",
                "Shop",
                &format!("inherits = \"{JINKA}\"\n"),
            );
            let s = session(&dir);
            let preset = if own { "user-shop" } else { JINKA };
            let id = add_machine(&s, preset, "Shed", None);
            an_f(&s, preset);
            if why == PRESET_BUSY {
                let job = send(&s, &id);
                runner(&s).wait_settled(job);
            } else if why == PRESET_MARKED {
                let mut g = s.lock().unwrap();
                let end = Some(EjectReason::EndNotSeen);
                g.machines.set_marks(dir.path(), &id, false, end).unwrap();
            }
            let mut h = window(&dir, &s);
            if why == SAVE_FIRST {
                machines(&mut h, Tab::Presets);
                let page = app_mut(&mut h).ui.profiles.plotter.as_mut().unwrap();
                assert_eq!(page.id, preset);
                page.edit.scale_x = 1.01;
                h.run_plan();
            }
            let files = own_files(dir.path());
            assert!(!app_mut(&mut h).turn_roll(&id, RollFrom::Front), "{why}");
            assert_eq!(from(&s, &id), Some(RollFrom::Behind));
            assert_eq!(own_files(dir.path()), files);
            assert_eq!(notices(&h, why), 1, "{why}");
            // The row and the menu are dimmed with the same words.
            app_mut(&mut h).ui.toasts.clear();
            machines(&mut h, Tab::Machine);
            assert!(dimmed(&h, Role::ComboBox, ROW), "{why}");
            assert!(card_says(&mut h, Role::ComboBox, ROW, why), "{why}");
            go(&mut h, Workspace::Prepare);
            if why == SAVE_FIRST {
                // Nobody leaves the page with them: FlatCraft asks first.
                assert!(h.query_by_label("Discard your changes?").is_some());
                continue;
            }
            menu(&mut h);
            for name in IN_MENU {
                assert!(dimmed(&h, Role::Button, name), "{why}: {name}");
            }
            assert!(card_says(&mut h, Role::Button, IN_MENU[1], why), "{why}");
        }
    }
}

const SAVE_FIRST: &str = "Save or revert your changes to this preset first.";

// ---------------------------------------------------------------- the window

fn machines(h: &mut AppHarness, tab: Tab) {
    go(h, Workspace::Machines);
    h.get_by_role_and_label(Role::Tab, tab.name()).click();
    h.run_plan();
    h.run_plan();
}

fn dimmed(h: &AppHarness, role: Role, name: &str) -> bool {
    h.get_by_role_and_label(role, name)
        .accesskit_node()
        .is_disabled()
}

fn card_says(h: &mut AppHarness, role: Role, name: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    let at = h.get_by_role_and_label(role, name).rect().center();
    h.hover_at(at + egui::vec2(1.0, 1.0));
    for _ in 0..4 {
        h.run_plan();
    }
    h.query_all_by_label_contains(text).next().is_some()
}

/// Opens the menu of the band at the start of the roll.
fn menu(h: &mut AppHarness) {
    let sn = snap(h);
    let (_, dot) = start_line(&sn).expect("a start line");
    let at = app(h).ui.cut.view.mm_to_screen(dot);
    h.hover_at(at);
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        // One frame: held for longer it is no click.
        h.step();
    }
    h.run_plan();
    let texts = common::painted_texts(h);
    let open = h.query_by_role_and_label(Role::Button, START).is_some();
    assert!(open, "{at:?} in {:?}: {texts:?}", app(h).ui.cut.canvas_rect);
}

#[test]
fn the_machine_tab_says_where_the_roll_comes_from() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let shed = add_machine(&s, JINKA, "Shed", None);
    let kitchen = add_machine(&s, "silhouette-cameo-2", "Kitchen", None);
    let file = s.lock().unwrap().machines.list[0].id.clone();
    an_f(&s, JINKA);
    let mut h = window(&dir, &s);
    machines(&mut h, Tab::Machine);
    for (id, has) in [(&kitchen, false), (&file, false), (&shed, true)] {
        app_mut(&mut h).ui.manage.selected = Some(id.clone());
        h.run_plan();
        h.run_plan();
        let row = h.query_by_role_and_label(Role::ComboBox, ROW);
        assert_eq!(row.is_some(), has, "{id:?}");
    }
    let card = "Where the roll hangs when you stand in front of the cutter. FlatCraft turns the whole job to match.\nIt turns by 180 degrees, so the cut looks like the picture in Prepare. It never mirrors anything.";
    assert!(card_says(&mut h, Role::ComboBox, ROW, card));
    let row = |h: &AppHarness| h.get_by_role_and_label(Role::ComboBox, ROW).value();
    assert_eq!(row(&h).as_deref(), Some(BEHIND));
    // One line under the Plotter preset.
    let top = |h: &AppHarness, name: &str| {
        let all = h.query_all_by_label_contains(name);
        all.map(|n| n.rect().top()).fold(f32::INFINITY, f32::min)
    };
    let below = top(&h, ROW) - top(&h, "Show its settings");
    assert!((15.0..45.0).contains(&below), "{below}");
    h.get_by_role_and_label(Role::ComboBox, ROW).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, FRONT).click();
    h.run_plan();
    h.run_plan();
    assert_eq!(row(&h).as_deref(), Some(FRONT));
    assert_eq!(from(&s, &shed), Some(RollFrom::Front));
    // It stays on this page.
    assert_eq!(app(&h).ui.manage.tab, Tab::Machine);
    go(&mut h, Workspace::Prepare);
    agree(&mut h, &s, &shed, "from the row");
}

#[test]
fn the_menu_of_the_band_turns_the_roll() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, JINKA, "Shed", None);
    an_f(&s, JINKA);
    let mut h = window(&dir, &s);
    // The words of a machine that says where the roll comes from.
    assert!(h.query_by_label("Start of the roll").is_some());
    assert!(h.query_by_label(START_LINE_UNKNOWN).is_none());
    let before = agree(&mut h, &s, &id, "before");
    menu(&mut h);
    let ticked = |h: &AppHarness| {
        IN_MENU.map(|name| {
            let n = h.get_by_role_and_label(Role::Button, name);
            n.accesskit_node().data().toggled() == Some(egui::accesskit::Toggled::True)
        })
    };
    assert_eq!(ticked(&h), [true, false]);
    h.get_by_role_and_label(Role::Button, IN_MENU[1]).click();
    h.run_plan();
    assert_eq!(notices(&h, "Shed: the roll comes from the front now."), 1);
    let after = agree(&mut h, &s, &id, "after");
    assert_ne!(before, after);
    // The view shows the band at the other end with its words.
    let words = h.get_by_label("Start of the roll").rect();
    assert!(app(&h).ui.cut.canvas_rect.contains_rect(words));
    menu(&mut h);
    assert_eq!(ticked(&h), [false, true]);
    // The one in use changes nothing.
    let toasts = app(&h).ui.toasts.len();
    h.get_by_role_and_label(Role::Button, IN_MENU[1]).click();
    h.run_plan();
    assert_eq!(app(&h).ui.toasts.len(), toasts);
    assert!(agree(&mut h, &s, &id, "again") == after);
}

/// Not on a Silhouette, not for a file, a simulator or a preset without a
/// machine.
#[test]
fn others_have_no_word_about_the_roll() {
    for (preset, machine) in [
        ("silhouette-cameo-2", true),
        ("file-output-gpgl-cameo2", false),
        ("simulator:jinka-xl-pro-1351", false),
        (JINKA, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        if machine {
            add_machine(&s, preset, "Kitchen", None);
        }
        an_f(&s, JINKA);
        run(&s, "job.set_plotter", json!({ "id": preset }));
        let jinka = preset.contains("jinka");
        let roll = if jinka { "roll" } else { "no-mat" };
        run(&s, "job.set_media", json!({ "id": roll }));
        let mut h = window(&dir, &s);
        assert!(h.query_by_label(START_LINE_UNKNOWN).is_some(), "{preset}");
        assert!(h.query_by_label("Start of the roll").is_none(), "{preset}");
        menu(&mut h);
        for name in IN_MENU {
            assert!(h.query_by_label(name).is_none(), "{preset}: {name}");
        }
    }
}

#[test]
fn the_mirror_cards_lead_to_the_row() {
    use flatcraft::ui::tools::Setting;
    let tip = "Test with a small F, seen from the cutter's front. Backwards: change Mirror x. Only upside down: change where the roll comes from, in Machines.";
    for s in [Setting::MirrorX, Setting::MirrorY] {
        assert!(s.card().ends_with(tip), "{}", s.card());
        assert!(
            s.card()
                .contains("Turn it on only when this plotter counts")
        );
    }
}

/// A job that waits was sent with the values of now: the Undo of a change in
/// place waits for it too, and its notice stays.
#[test]
fn the_undo_waits_for_a_job() {
    for of_another in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let body = format!("inherits = \"{JINKA}\"\n");
        own_preset(dir.path(), "user-shop", "Shop", &body);
        let s = session(&dir);
        let id = add_machine(&s, "user-shop", "Shed", None);
        let attic = add_machine(&s, JINKA, "Attic", None);
        an_f(&s, "user-shop");
        let mut h = window(&dir, &s);
        assert!(app_mut(&mut h).turn_roll(&id, RollFrom::Front));
        // Another machine that came on the preset meanwhile counts too.
        let busy = if of_another {
            let mut g = s.lock().unwrap();
            g.set_machine_preset(&attic, "user-shop").unwrap();
            drop(g);
            &attic
        } else {
            &id
        };
        let job = send(&s, busy);
        runner(&s).wait_settled(job);
        h.run_plan();
        click_undo(&mut h);
        assert_eq!(from(&s, &id), Some(RollFrom::Front), "{of_another}");
        assert_eq!(notices(&h, PRESET_BUSY), 1);
        assert_eq!(notices(&h, "Shed: the roll comes from the front now."), 1);
        runner(&s).cancel(job);
        runner(&s).wait_settled(job);
        app_mut(&mut h).ui.toasts.retain(|t| t.action.is_some());
        h.run_plan();
        click_undo(&mut h);
        assert_eq!(from(&s, &id), Some(RollFrom::Behind), "{of_another}");
        assert_eq!(notices(&h, "Shed: the roll comes from the front now."), 0);
    }
}

/// The band and its words need their room at the other end, also with the
/// switch off, when nothing else moves the view.
#[test]
fn the_view_fits_when_the_start_changes_ends() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = add_machine(&s, VEVOR, "Shed", None);
    an_f(&s, VEVOR);
    run(&s, "job.set_start_at_origin", json!({ "on": false }));
    let mut h = window(&dir, &s);
    let fitted = app(&h).ui.cut.view;
    app_mut(&mut h).ui.cut.view.offset.y += 5000.0;
    h.run_plan();
    assert!(h.query_by_label("Start of the roll").is_none());
    assert!(app_mut(&mut h).turn_roll(&id, RollFrom::Behind));
    wait_for_workers(&mut h);
    let words = h.get_by_label("Start of the roll").rect();
    assert!(app(&h).ui.cut.canvas_rect.contains_rect(words));
    assert_ne!(app(&h).ui.cut.view, fitted, "the room is at the other end");
}

/// Another FlatCraft put a machine with a waiting job on the preset: the
/// Undo sees it, as the change itself does.
#[test]
fn the_undo_sees_what_another_flatcraft_shares() {
    use flatcraft_engine::machines::Machines;
    let dir = tempfile::tempdir().unwrap();
    let body = format!("inherits = \"{JINKA}\"\n");
    own_preset(dir.path(), "user-shop", "Shop", &body);
    let s = session(&dir);
    let id = add_machine(&s, "user-shop", "Shed", None);
    let attic = add_machine(&s, JINKA, "Attic", None);
    an_f(&s, "user-shop");
    let mut h = window(&dir, &s);
    assert!(app_mut(&mut h).turn_roll(&id, RollFrom::Front));
    let job = send(&s, &attic);
    runner(&s).wait_settled(job);
    h.run_plan();
    let there = Machines::read(dir.path()).unwrap();
    let (_, written) = Machines::update(dir.path(), &there, |m| {
        m.put_profile(&attic, "user-shop");
    });
    written.unwrap();
    click_undo(&mut h);
    assert_eq!(from(&s, &id), Some(RollFrom::Front));
    assert_eq!(notices(&h, PRESET_BUSY), 1);
}

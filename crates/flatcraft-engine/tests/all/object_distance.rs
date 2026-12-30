//! "Distance between objects" in Settings: the distance of everything that
//! FlatCraft arranges, unless a command or a field has one of its own.

use flatcraft_core::document::ObjectId;
use flatcraft_engine::commands::{knife_of, meta, placed_bounds};
use flatcraft_engine::earlier;
use flatcraft_engine::machines::{self, Machines};
use flatcraft_engine::prefs::{Preferences, Theme};
use flatcraft_engine::registry;
use flatcraft_engine::session::{Origin, Session};
use kurbo::Rect;
use serde_json::{Value, json};

use crate::common::{dirs, session};
use crate::earlier::{key, now, shop};

const V010: &str = "theme = \"Dark\"\npanel_objects = \"collapsed\"\npanel_settings = \"open\"\npanel_cut = \"open\"\nribbon_pins = [\"zoom.fit\"]\nrecent_projects = [\"/tmp/a.flatcraft\"]\n\n[tool_cards]\n\"arrange.auto spacing_mm\" = \"7.5\"\n\"object.copies count\" = \"4\"\n\"object.copies gap_x_mm\" = \"5\"\n\"object.copies gap_y_mm\" = \"2.5\"\n";
const V050: &str = "theme = \"Dark\"\nroll_start_gap_mm = 7.5\nkeyboard_start = true\noffer_save = false\ncut_list_gap_mm = 12.5\nribbon_pins = [\"zoom.fit\"]\n\n[tool_cards]\n\"arrange.auto spacing_mm\" = \"7.5\"\n\"arrange.auto allow_turning\" = \"true\"\n";

fn load(text: &str) -> Preferences {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preferences.toml"), text).unwrap();
    Preferences::read(dir.path()).unwrap()
}

#[test]
fn preferences_of_0_1_0_and_0_5_0_get_5_and_keep_what_was_typed() {
    let mut wrong = Vec::new();
    for old in [V010, V050] {
        let p = load(old);
        assert_eq!(p.object_distance(), 5.0);
        assert_eq!(p.tool_cards["arrange.auto spacing_mm"], "7.5");
        for (value, mm) in [
            ("20", 20.0),
            ("2.5", 2.5),
            ("0", 0.0),
            ("100", 100.0),
            ("100.1", 5.0),
            ("-3", 5.0),
            ("nan", 5.0),
            ("inf", 5.0),
            ("\"x\"", 5.0),
            ("true", 5.0),
            ("[1]", 5.0),
        ] {
            let with = load(&format!("object_distance_mm = {value}\n{old}"));
            let is = with.object_distance();
            let rest = Preferences {
                object_distance_mm: p.object_distance_mm,
                ..with
            };
            if is != mm || rest != p {
                wrong.push(format!("{value}: {is}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let p = load(V010);
    assert_eq!(p.recent_projects.len(), 1);
    assert_eq!(p.cut_list_gap(), 5.0);
    let p = load(V050);
    assert_eq!((p.theme, p.roll_start_gap()), (Theme::Dark, 7.5));
    assert_eq!(p.cut_list_gap(), 12.5);

    // Another setting writes none of them, and all of it comes back.
    let dir = tempfile::tempdir().unwrap();
    p.save(dir.path()).unwrap();
    let (now, written) = Preferences::update(dir.path(), &p, |p| p.offer_save = true);
    written.unwrap();
    assert_eq!((now.cut_list_gap(), &now.tool_cards), (12.5, &p.tool_cards));
    assert_eq!(Preferences::read(dir.path()).unwrap(), now);
}

/// Whoever never touched the gap of the cut list gets the setting there.
#[test]
fn the_gap_of_the_cut_list_starts_with_the_setting() {
    let p = load("object_distance_mm = 20.0\ntheme = \"Dark\"\n");
    assert_eq!(p.cut_list_gap(), 20.0);
    let p = load("object_distance_mm = 20.0\ncut_list_gap_mm = \"x\"\n");
    assert_eq!(p.cut_list_gap(), 20.0);
    let p = load("object_distance_mm = 20.0\ncut_list_gap_mm = 5\n");
    assert_eq!(p.cut_list_gap(), 5.0);
}

#[test]
fn a_change_takes_the_remembered_distances_with_it() {
    for old in [V010, V050] {
        let mut p = load(old);
        let others = |p: &Preferences| {
            let mut cards = p.tool_cards.clone();
            cards.retain(|k, _| !k.contains("spacing") && !k.contains("gap"));
            cards
        };
        let kept = others(&p);
        assert!(!kept.is_empty());
        p.set_object_distance(20.0);
        assert_eq!((p.object_distance(), p.cut_list_gap()), (20.0, 20.0));
        assert_eq!(p.tool_cards, kept, "only the distances go");
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        assert_eq!(Preferences::read(dir.path()).unwrap(), p);
    }
}

/// `n` squares of 20 mm, on top of each other.
fn squares(s: &mut Session, n: usize) -> Vec<u64> {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;
    let one = json!({ "svg": svg, "name": "square" });
    let add = |_| {
        let done = agent(s, "object.import_svg", one.clone());
        done["id"].as_u64().unwrap()
    };
    (0..n).map(add).collect()
}

fn agent(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params.clone(), Origin::Agent)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn box_of(s: &Session, id: u64) -> Rect {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    placed_bounds(o, knife_of(s)).unwrap()
}

/// How far apart two boxes beside or under each other are.
fn gap(a: Rect, b: Rect) -> f64 {
    let x = (b.x0 - a.x1).max(a.x0 - b.x1);
    let y = (b.y0 - a.y1).max(a.y0 - b.y1);
    (x.max(y) * 1000.0).round() / 1000.0
}

/// The least distance between the objects of the design.
fn least(s: &Session) -> f64 {
    let ids: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
    let mut least = f64::INFINITY;
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[..i] {
            least = least.min(gap(box_of(s, *a), box_of(s, *b)));
        }
    }
    least
}

/// Every command that arranges, without a distance and with one of 3 mm.
#[test]
fn a_command_takes_the_setting_unless_it_has_a_distance() {
    let frame = json!({ "x": 5.0, "y": 5.0, "w": 150.0, "h": 150.0 });
    type Params = fn(&[u64], &Value) -> Value;
    let ids: Params = |ids, _| json!({ "ids": ids });
    let commands: [(&str, usize, Params, &[&str]); 7] = [
        ("arrange.auto", 3, ids, &["spacing_mm"]),
        (
            "object.place_beside",
            2,
            |ids, _| json!({ "ids": [ids[1]] }),
            &["spacing_mm"],
        ),
        (
            "group.auto_arrange",
            3,
            |ids, f| json!({ "ids": ids, "frame": f }),
            &["spacing_mm"],
        ),
        (
            "group.auto_copy",
            1,
            |ids, f| json!({ "id": ids[0], "frame": f, "count": 3 }),
            &["spacing_mm"],
        ),
        (
            "object.copies",
            1,
            |ids, _| json!({ "id": ids[0], "count": 2 }),
            &["gap_mm"],
        ),
        (
            "object.copies",
            1,
            |ids, _| json!({ "id": ids[0], "count": 3, "layout": { "grid": { "columns": 2 } } }),
            &["gap_x_mm", "gap_y_mm"],
        ),
        ("arrange.side_by_side", 3, ids, &[]),
    ];
    let mut wrong = Vec::new();
    for (command, n, params, fields) in commands {
        for setting in [5.0, 20.0, 0.0] {
            for own in [None, Some(Value::Null), Some(json!(3.0))] {
                if own.is_some() && fields.is_empty() {
                    continue;
                }
                let d = dirs();
                let mut s = session(&d);
                s.prefs.object_distance_mm = setting;
                let ids = squares(&mut s, n);
                let mut p = params(&ids, &frame);
                if let Some(own) = &own {
                    fields.iter().for_each(|f| p[*f] = own.clone());
                }
                agent(&mut s, command, p);
                let typed = own.as_ref().and_then(Value::as_f64);
                let (is, should) = (least(&s), typed.unwrap_or(setting));
                if (is - should).abs() > 0.01 {
                    wrong.push(format!("{command} own {own:?}: {is}, not {should}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A file that comes beside the design.
#[test]
fn an_import_lands_at_the_distance_of_the_setting() {
    for mm in [5.0, 20.0] {
        let d = dirs();
        let mut s = session(&d);
        s.prefs.object_distance_mm = mm;
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;
        let file = d.config.path().join("square.svg");
        std::fs::write(&file, svg).unwrap();
        for _ in 0..2 {
            let p = json!({ "path": file, "place": "beside" });
            s.execute("object.import", p, Origin::User).unwrap();
        }
        assert!((least(&s) - mm).abs() < 0.01, "{mm}: {}", least(&s));
    }
}

/// A group that is there stays as it is, saved or not. A new one takes the
/// setting.
#[test]
fn a_group_that_is_there_does_not_move() {
    let d = dirs();
    let mut s = session(&d);
    let ids = squares(&mut s, 3);
    let frame = json!({ "x": 5.0, "y": 5.0, "w": 150.0, "h": 150.0 });
    let p = json!({ "ids": ids, "frame": frame });
    let made = agent(&mut s, "group.auto_arrange", p);
    let design = |s: &Session| format!("{:?}", s.doc().document);
    let before = design(&s);
    let were: Vec<Rect> = ids.iter().map(|id| box_of(&s, *id)).collect();
    let undo = s.doc().undo.undo_len();
    s.update_prefs(|p| p.set_object_distance(20.0)).unwrap();
    earlier::follow_setting(&mut s).unwrap();
    assert_eq!(design(&s), before);
    assert_eq!(s.doc().undo.undo_len(), undo);
    let folder = tempfile::tempdir().unwrap();
    let path = json!({ "path": folder.path().join("group.flatcraft") });
    agent(&mut s, "project.save", path.clone());
    agent(&mut s, "project.open", path);
    let boxes = |s: &Session| ids.iter().map(|id| box_of(s, *id)).collect::<Vec<_>>();
    assert_eq!(boxes(&s), were, "saved and opened again");
    // It arranges again, with its own distance.
    let one = json!({ "ids": [ids[0]] });
    agent(&mut s, "object.delete", one);
    assert!((least(&s) - 5.0).abs() < 0.01, "{}", least(&s));
    let g = ObjectId(made["group_id"].as_u64().unwrap());
    let spacing = |s: &Session, g| {
        let node = s.doc().document.group_node(g).unwrap();
        node.auto_arrange.as_ref().unwrap().spacing_mm
    };
    assert_eq!(spacing(&s, g), 5.0);
    let more = squares(&mut s, 2);
    let p = json!({ "ids": more, "frame": { "x": 5.0, "y": 170.0, "w": 150.0, "h": 60.0 } });
    let made = agent(&mut s, "group.auto_arrange", p);
    let g = ObjectId(made["group_id"].as_u64().unwrap());
    assert_eq!(spacing(&s, g), 20.0);
}

#[test]
fn an_agent_reads_where_the_distance_comes_from_and_cannot_change_it() {
    for c in registry::all() {
        let schema = serde_json::to_string(&c.params_schema()).unwrap();
        assert!(!schema.contains("object_distance"), "{}", c.id());
    }
    const SAYS: &str = "the distance set in Settings";
    for (command, fields) in [
        ("arrange.auto", &["spacing_mm"][..]),
        ("object.place_beside", &["spacing_mm"]),
        ("group.auto_arrange", &["spacing_mm"]),
        ("group.auto_copy", &["spacing_mm"]),
        ("object.copies", &["gap_mm"]),
        ("cut_list.cut_together", &["gap_mm"]),
        ("arrange.side_by_side", &[]),
        ("object.import", &[]),
    ] {
        let c = registry::get(command).unwrap();
        let text = c.description();
        if command != "cut_list.cut_together" {
            assert!(text.contains(SAYS), "{command}: {text}");
        }
        for old in [
            "default 5)",
            "spacing of 5 mm",
            "less than 5 mm",
            "5 mm apart",
        ] {
            assert!(!text.contains(old), "{command}: {old}");
        }
        for f in fields {
            let info = meta::param_info(command, f).unwrap();
            assert!(info.description.contains(SAYS), "{command} {f}");
            assert!(info.default.is_none_or(|d| d.is_null()), "{command} {f}");
            assert_eq!((info.min, info.max.is_some()), (Some(0.0), true), "{f}");
        }
    }
}

fn machines_text(s: &Session) -> String {
    std::fs::read_to_string(s.config_dir.join(machines::FILE_NAME)).unwrap()
}

/// Earlier cuts keep the setting away until the person types a distance for
/// a machine. A new setting takes those back, on every machine.
#[test]
fn earlier_cuts_follow_the_setting() {
    let (mut shop, _) = shop();
    let s = &mut shop.s;
    let key = key(s);
    let set = |s: &mut Session, mm: f64| {
        s.update_prefs(|p| p.set_object_distance(mm)).unwrap();
        earlier::follow_setting(s)
    };
    let before = machines_text(s);
    set(s, 20.0).unwrap();
    assert_eq!(now(s).distance_mm, 20.0);
    assert_eq!(machines_text(s), before, "nothing was kept there");

    // Every machine of the file has one of its own, as an older one wrote it.
    let mut all = Machines::read(&s.config_dir).unwrap();
    assert!(all.list.len() > 1);
    all.list
        .iter_mut()
        .for_each(|m| m.remembered.earlier.on = true);
    let text = toml::to_string(&all).unwrap();
    let on = "[machine.remembered.earlier]\non = true\n";
    assert!(text.contains(on), "{text}");
    let text = text.replace(on, &format!("{on}distance_mm = 5.0\n"));
    let path = s.config_dir.join(machines::FILE_NAME);
    std::fs::write(&path, &text).unwrap();
    s.take_machines(Machines::read(&s.config_dir).unwrap());
    assert_eq!(now(s).distance_mm, 5.0, "a kept 5 stays");
    s.update_prefs(|p| p.offer_save = false).unwrap();
    assert_eq!(machines_text(s), text);

    set(s, 30.0).unwrap();
    assert_eq!(now(s).distance_mm, 30.0);
    let stored = Machines::read(&s.config_dir).unwrap();
    for m in &stored.list {
        assert!(m.remembered.earlier.on, "the rest stays");
        let one = earlier::SheetKey {
            machine: m.id.clone(),
            ..key.clone()
        };
        assert_eq!(earlier::sheet(s, &one).distance_mm, 30.0, "{}", m.name);
    }
    assert!(!machines_text(s).contains("distance_mm"));

    // One that is typed counts there.
    earlier::set_distance(s, &key, 8.0).unwrap();
    assert_eq!(now(s).distance_mm, 8.0);
    let told = agent(s, "earlier.get", json!({}));
    assert_eq!(told["distance_mm"], 8.0, "{told}");
    set(s, 12.0).unwrap();
    let told = agent(s, "earlier.get", json!({}));
    assert_eq!(told["distance_mm"], 12.0, "{told}");
}

/// The setting is saved, the file of the machines is not: that is said, and
/// the distance there stays.
#[test]
fn machines_that_cannot_be_saved_keep_theirs() {
    let (mut shop, _) = shop();
    let s = &mut shop.s;
    let key = key(s);
    earlier::set_distance(s, &key, 8.0).unwrap();
    std::fs::write(s.config_dir.join(machines::FILE_NAME), "machine = 3").unwrap();
    s.update_prefs(|p| p.set_object_distance(20.0)).unwrap();
    let why = earlier::follow_setting(s).unwrap_err();
    assert!(
        why.starts_with("The machines could not be saved: "),
        "{why}"
    );
    assert_eq!(now(s).distance_mm, 8.0);
    let stored = Preferences::read(&s.config_dir).unwrap();
    assert_eq!(stored.object_distance(), 20.0);
}

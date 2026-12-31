//! The design rules of `docs/design/ui-rules.md` on the side panels and
//! the workspace tile: one row height and one padding in both panels,
//! value widgets that fill their column, no reserved empty slot, no
//! selection block on the left, and the tile's foot on the footers' line.

use crate::common;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::metrics;
use flatcraft_engine::prefs::PanelUser;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

/// A Prepare window with both panels open and the sections `open` open;
/// `setup` runs on the session (one square is imported first).
fn window(
    dir: &tempfile::TempDir,
    open: &[&str],
    setup: impl FnOnce(&SharedSession, u64),
) -> AppHarness {
    let s = session(dir);
    {
        let mut st = s.lock().unwrap();
        st.prefs.panel_settings = PanelUser::Open;
        st.prefs.panel_objects = PanelUser::Open;
        for id in open {
            st.prefs.panel_sections.insert((*id).into(), true);
        }
    }
    let a = import_square(&s);
    setup(&s, a);
    let mut h = harness_sized(dir, s, [1400.0, 1200.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h
}

fn rect(h: &AppHarness, label: &str) -> egui::Rect {
    let c = app(h).ui.prepare.canvas_rect;
    let found: Vec<_> = h
        .query_all_by_label(label)
        .filter(|n| n.rect().left() >= c.right() && n.rect().top() >= c.top())
        .map(|n| n.rect())
        .collect();
    assert_eq!(found.len(), 1, "{label} in the inspector");
    found[0]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.5
}

/// The rows of one section: each control is `CONTROL` tall, centred in
/// its row, and the rows follow each other at the `ROW` pitch.
fn assert_rows(h: &AppHarness, labels: &[&str]) {
    let rects: Vec<_> = labels.iter().map(|l| rect(h, l)).collect();
    for (r, l) in rects.iter().zip(labels) {
        assert!(near(r.height(), metrics::CONTROL), "{l}: {r:?}");
    }
    for w in rects.windows(2) {
        assert!(near(w[1].top() - w[0].top(), metrics::ROW), "{w:?}");
    }
}

#[test]
fn inspector_rows_share_one_height() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(&dir, &["object.position"], |_, _| {});
    assert_rows(
        &h,
        &["Line mode", "Keep", "Strokes", "Line style", "Overcut"],
    );
    assert_rows(&h, &["X", "Y", "Width", "Height", "Scale", "Angle"]);
    // Headers are one height too.
    for l in ["Lines", "Position and size", "Hints"] {
        assert!(near(rect(&h, l).height(), metrics::SECTION_HEADER), "{l}");
    }
    // The header of the Lines section's Advanced part follows its last row at once.
    let advanced = rect(&h, "Advanced");
    assert!(near(advanced.height(), metrics::SUB_HEADER), "{advanced:?}");
    let overcut = rect(&h, "Overcut");
    assert!(
        near(
            advanced.top() - overcut.bottom(),
            (metrics::ROW - metrics::CONTROL) / 2.0
        ),
        "{advanced:?} {overcut:?}"
    );
    // The Job panel's rows, through the same blocks.
    run_select(&mut h, &[]);
    assert_rows(&h, &["Machine", "Mat", "Material"]);
    assert_rows(&h, &["Speed", "Force", "Passes"]);
}

fn run_select(h: &mut AppHarness, ids: &[u64]) {
    let s = app(h).session.clone();
    run(&s, "object.select", json!({ "ids": ids }));
    h.run_plan();
    wait_for_workers(h);
}

#[test]
fn value_widgets_fill_the_value_column() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(&dir, &["object.position"], |_, _| {});
    // The column ends before the reset slot, at the same x in every row.
    let header = rect(&h, "Lines");
    let end = header.right() - metrics::CONTROL - metrics::SPACE_4;
    let check = |h: &AppHarness, full: &[&str]| {
        let left = rect(h, full[0]).left();
        for l in full {
            let r = rect(h, l);
            assert!(near(r.left(), left), "{l} starts with the column: {r:?}");
            assert!(near(r.right(), end), "{l} fills the column: {r:?} {end}");
        }
    };
    check(&h, &["Line mode", "Strokes", "Line style"]);
    // Overcut starts with the column; its unit "mm" ends it.
    assert!(near(
        rect(&h, "Overcut").left(),
        rect(&h, "Line mode").left()
    ));
    assert!(rect(&h, "Overcut").right() < end);
    // Keep shares its row with the pick button, which ends the column.
    let keep = rect(&h, "Keep");
    let pick = rect(&h, "Pick on the mat...");
    assert!(near(keep.left(), rect(&h, "Line mode").left()));
    assert!(near(pick.right(), end), "{pick:?}");
    assert!(near(pick.left() - keep.right(), metrics::SPACE_4));
    check(&h, &["X", "Y", "Width", "Height", "Scale", "Angle"]);
    run_select(&mut h, &[]);
    check(&h, &["Machine", "Mat"]);
    // The material shares its row with the button that opens it in the
    // Materials window, which ends the column.
    let material = rect(&h, "Material");
    let open = rect(&h, flatcraft::ui::materials_window::text::OPEN_IN);
    assert!(near(material.left(), rect(&h, "Machine").left()));
    assert!(near(open.right(), end), "{open:?}");
    assert!(near(open.left() - material.right(), metrics::SPACE_4));
    check(&h, &["Speed", "Force", "Passes"]);
    check(&h, &["Strategy"]);
    // The exception: a Words box goes over the whole width, below its label.
    let doc = app(&h).session.lock().unwrap().doc().id();
    let drafts = &mut app_mut(&mut h).ui.prepare.handwriting.drafts;
    drafts.place(doc, [50.0, 50.0]);
    settle(&mut h);
    let words = rect(&h, "Words");
    let all = rect(&h, "Handwriting section");
    assert!(words.left() - all.left() < metrics::SPACE_4, "{words:?}");
    assert!(all.right() - words.right() < metrics::SPACE_4, "{words:?}");
    check(&h, &["Line spacing", "Align"]);
    // The label column fits the section's longest label.
    let col = rect(&h, "Machine").left() - header.left() - metrics::DOT_SLOT;
    assert!(
        (metrics::LABEL_MIN..=metrics::LABEL_MAX).contains(&col),
        "{col}"
    );
}

#[test]
fn no_reserved_empty_slot_in_cut() {
    let dir = tempfile::tempdir().unwrap();
    let mut copy = 0;
    let mut h = window(&dir, &[], |s, a| {
        let d = run(s, "object.duplicate", json!({ "ids": [a] }));
        copy = d["ids"][0].as_u64().or_else(|| d["id"].as_u64()).unwrap();
        run(s, "object.link", json!({ "ids": [a, copy] }));
        run(s, "object.select", json!({ "ids": [a] }));
    });
    // The next header follows Cut's last line, the header of its folded
    // Advanced part, at once, also for a linked copy (its note is in the
    // heading and the card).
    let gap = |h: &AppHarness| rect(h, "Position and size").top() - rect(h, "Advanced").bottom();
    let linked = gap(&h);
    assert!(near(linked, 0.0), "{linked}");
    let s = app(&h).session.clone();
    let lone = import_square(&s);
    run_select(&mut h, &[lone]);
    assert!(near(gap(&h), linked));
}

#[test]
fn panels_share_row_height_and_padding() {
    let dir = tempfile::tempdir().unwrap();
    let h = window(&dir, &[], |s, a| {
        let b = import_square(s);
        run(s, "object.rename", json!({ "id": a, "name": "alpha" }));
        run(s, "object.rename", json!({ "id": b, "name": "beta" }));
        run(s, "object.select", json!({ "ids": [a] }));
    });
    let c = app(&h).ui.prepare.canvas_rect;
    // Objects rows are panel rows.
    let row = h.get_by_role_and_label(Role::Button, "beta").rect();
    assert!(near(row.height(), metrics::ROW), "{row:?}");
    let alpha = h.get_by_role_and_label(Role::Button, "alpha").rect();
    assert!(near(row.top() - alpha.top(), metrics::ROW));
    // The same padding on the canvas side of both panels.
    let left_pad = c.left() - row.right();
    // The Machines rail sits between the canvas and the right panel.
    let rail = app(&h).ui.machines.rail.expect("the Machines rail");
    assert!(near(rail.left(), c.right()), "{rail:?} {c:?}");
    let right_pad = rect(&h, "Lines").left() - rail.right();
    assert!(near(left_pad, right_pad), "{left_pad} {right_pad}");
    assert!(
        (metrics::PANEL_PAD_X..=metrics::PANEL_PAD_X + 1.0).contains(&left_pad),
        "{left_pad}"
    );
    // The panels' headers are a row high, with the same compact button.
    let objects = h
        .get_by_role_and_label(Role::Button, "Collapse the Objects panel")
        .rect();
    let job = h
        .get_by_role_and_label(Role::Button, "Collapse the Object and Job panel")
        .rect();
    assert!(near(objects.height(), metrics::ICON_BUTTON), "{objects:?}");
    let line = h.get_by_label_contains("Job: ").rect();
    assert!(near(line.height(), metrics::ROW), "{line:?}");
    // The job line and its collapse button are one element: side by side,
    // one row high.
    assert!(near(job.top(), line.top()) && near(job.bottom(), line.bottom()));
    assert!(near(job.left(), line.right()), "{job:?} {line:?}");
}

#[test]
fn left_panel_has_no_selection_info_block() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(&dir, &[], |s, a| {
        run(s, "object.select", json!({ "ids": [a] }));
    });
    let c = app(&h).ui.prepare.canvas_rect;
    let left_texts = |h: &AppHarness| -> Vec<String> {
        painted(h)
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) if t.pos.x < c.left() => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect()
    };
    let texts = left_texts(&h);
    for gone in ["Not linked to a file", "Linked file", "50.0 x 50.0 mm"] {
        assert!(!texts.iter().any(|t| t.contains(gone)), "{gone}: {texts:?}");
    }
    // A group: no "Group of 2 objects" block either.
    let s = app(&h).session.clone();
    let b = import_square(&s);
    run(&s, "object.group", json!({ "ids": [1, b] }));
    run_select(&mut h, &[1, b]);
    let texts = left_texts(&h);
    assert!(
        !texts.iter().any(|t| t.starts_with("Group of")),
        "{texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("It moves, turns")),
        "{texts:?}"
    );
    // The Notes stay.
    h.get_by_role_and_label(Role::Button, "Notes");
}

/// The top of the first glyph of the painted text `text`, its size and
/// its colour.
fn glyph_top(h: &AppHarness, text: &str) -> Option<(f32, f32, egui::Color32)> {
    painted(h).into_iter().find_map(|s| match s {
        egui::Shape::Text(t) if t.galley.text() == text => {
            let row = &t.galley.rows[0];
            let g = row.row.glyphs.first()?;
            let colour = t.galley.job.sections.first()?.format.color;
            Some((t.pos.y + row.pos.y + g.pos.y, g.font_face_height, colour))
        }
        _ => None,
    })
}

/// Like [`glyph_top`], for the lowest of the texts that read `text`.
fn glyph_footer(h: &AppHarness, text: &str) -> Option<(f32, f32, egui::Color32)> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text => {
                let row = &t.galley.rows[0];
                let g = row.row.glyphs.first()?;
                let colour = t.galley.job.sections.first()?.format.color;
                Some((t.pos.y + row.pos.y + g.pos.y, g.font_face_height, colour))
            }
            _ => None,
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

#[test]
fn workspace_tile_aligns_with_group_footers() {
    for w in [900.0f32, 1400.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        s.lock()
            .unwrap()
            .execute("object.select", json!({ "ids": [] }), Origin::User)
            .unwrap();
        let mut h = harness_sized(&dir, s, [w, 900.0], 8, |a| a);
        to_layout(&mut h);
        settle(&mut h);
        let tile = glyph_top(&h, "Workspace").expect("the tile's foot");
        let footer = glyph_top(&h, "Files").expect("a group footer");
        assert!(
            near(tile.0, footer.0),
            "Prepare at {w}: {tile:?} {footer:?}"
        );
        assert!(near(tile.1, footer.1), "same size at {w}");
        // At rest (nothing hovered) in the footers' colour.
        assert_eq!(tile.2, footer.2, "same colour at {w}");
        // Cut: the same line, on the Cut bar's group footers (Machine
        // never folds to a tile).
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        settle(&mut h);
        let tile = glyph_top(&h, "Workspace").expect("the tile's foot");
        // The group's footer, below the Machine field's own label.
        let f = glyph_footer(&h, "Machine").expect("a Cut bar footer");
        assert!(near(tile.0, f.0), "Cut at {w}: {tile:?} {f:?}");
        assert!(near(tile.1, f.1), "same size at {w}");
        assert_eq!(tile.2, f.2, "same colour at {w}");
    }
}

// ------------------------------------------------------------ the guard

/// Calls and assignments that set layout or text size. Their numbers must
/// come from `ui/metrics.rs`.
const CALLS: [&str; 16] = [
    ".spacing(",
    "medium(",
    "FontId::monospace(",
    "FontId::new(",
    ".size(",
    "add_space(",
    "Margin::same(",
    "Margin::symmetric(",
    "FontId::proportional(",
    "semibold(",
    ".min_size(",
    "set_height(",
    "set_min_height(",
    "inner_margin(",
    "outer_margin(",
    "min_row_height(",
];
/// Calls that take a size: a number in a `vec2` or an array given to
/// them is a layout size (`allocate_exact_size(vec2(18.0, h), ..)`).
const SIZED: [&str; 2] = ["allocate_exact_size(", "add_sized("];
const SIZE_ARGS: [&str; 7] = [
    "[",
    "vec2(",
    "egui::vec2(",
    "Vec2::new(",
    "egui::Vec2::new(",
    "Vec2::splat(",
    "egui::Vec2::splat(",
];
const ASSIGNED: [&str; 3] = ["item_spacing", "button_padding", "interact_size"];

/// The source with its `/* */` comments removed.
fn strip_block_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        match rest[at..].find("*/") {
            Some(end) => {
                // Keep the line count.
                let gone = &rest[at..at + end + 2];
                out.extend(gone.chars().filter(|c| *c == '\n'));
                rest = &rest[at + end + 2..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The source with its `//` comments blanked out (strings kept).
fn strip_comments(src: &str) -> String {
    let src = strip_block_comments(src);
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let b = line.as_bytes();
        let mut in_str = false;
        let mut cut = b.len();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'\\' if in_str => i += 1,
                b'"' => in_str = !in_str,
                b'\'' if !in_str && i + 2 < b.len() && b[i + 2] == b'\'' => i += 2,
                b'/' if !in_str && b.get(i + 1) == Some(&b'/') => {
                    cut = i;
                    break;
                }
                _ => {}
            }
            i += 1;
        }
        out.push_str(&line[..cut]);
        out.push('\n');
    }
    out
}

/// The non-zero number literals of `expr`, leaving out the halving idiom
/// of centring (`/ 2.0`) and digits inside names (`SPACE_8`, `vec2`, `i8`).
fn numbers(expr: &str) -> Vec<String> {
    let b = expr.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let starts = b[i].is_ascii_digit()
            && (i == 0
                || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'.'));
        if !starts {
            i += 1;
            continue;
        }
        let s = i;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.' || b[i] == b'_') {
            i += 1;
        }
        let lit = expr[s..i].trim_end_matches('.');
        let zero = lit.parse::<f64>().is_ok_and(|v| v == 0.0);
        let halving =
            lit.parse::<f64>().is_ok_and(|v| v == 2.0) && expr[..s].trim_end().ends_with('/');
        if !zero && !halving {
            found.push(lit.to_string());
        }
    }
    found
}

/// The index of the bracket that closes the one opened just before `open`.
fn closing(src: &str, open: usize, open_c: char, close_c: char) -> usize {
    let mut depth = 1;
    for (j, c) in src[open..].char_indices() {
        if c == open_c {
            depth += 1;
        } else if c == close_c {
            depth -= 1;
        }
        if depth == 0 {
            return open + j;
        }
    }
    src.len()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every layout call or assignment in `src` with a number literal, as
/// one-line snippets (`add_space(3.0)`, `item_spacing.y = 2.0`).
fn layout_literals(src: &str) -> Vec<String> {
    let src = strip_comments(src);
    let mut hits = Vec::new();
    for call in CALLS {
        let mut from = 0;
        while let Some(at) = src[from..].find(call) {
            let start = from + at;
            let open = start + call.len();
            let args = &src[open..closing(&src, open, '(', ')')];
            // `fn semibold(size: f32)` and friends declare, they do not call.
            let declares = src[..start].trim_end().ends_with("fn");
            // A margin built inside is scanned on its own.
            let nested = call.ends_with("margin(") && args.contains("Margin");
            if !declares && !nested && !numbers(args).is_empty() {
                hits.push(squash(&format!("{call}{args})")));
            }
            from = open;
        }
    }
    for call in SIZED {
        let mut from = 0;
        while let Some(at) = src[from..].find(call) {
            let open = from + at + call.len();
            let args = &src[open..closing(&src, open, '(', ')')];
            let sized = SIZE_ARGS.iter().any(|a| args.trim_start().starts_with(a));
            if sized && !numbers(args).is_empty() {
                hits.push(squash(&format!("{call}{args})")));
            }
            from = open;
        }
    }
    let mut from = 0;
    while let Some(at) = src[from..].find("Margin {") {
        let open = from + at + "Margin {".len();
        let fields = &src[open..closing(&src, open, '{', '}')];
        if !numbers(fields).is_empty() {
            hits.push(squash(&format!("Margin {{{fields}}}")));
        }
        from = open;
    }
    for name in ASSIGNED {
        let mut from = 0;
        while let Some(at) = src[from..].find(name) {
            let start = from + at;
            let rest = &src[start + name.len()..];
            let field = rest
                .find(|c: char| !(c == '.' || c == 'x' || c == 'y'))
                .unwrap_or(0);
            let after = rest[field..].trim_start();
            let op = ["+=", "-=", "*=", "="]
                .into_iter()
                .find(|op| after.starts_with(op) && !after.starts_with("=="));
            if let Some(op) = op {
                let end = after.find(';').unwrap_or(after.len());
                let rhs = &after[op.len()..end];
                if !numbers(rhs).is_empty() {
                    hits.push(squash(&format!(
                        "{name}{} {op} {}",
                        &rest[..field],
                        rhs.trim()
                    )));
                }
            }
            from = start + name.len();
        }
    }
    hits
}

/// The allow-list: `file | snippet | reason`, one per line.
fn allowed() -> Vec<(String, String, String)> {
    let text = include_str!("../design_rules_allow.txt");
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let parts: Vec<&str> = l.splitn(3, '|').map(str::trim).collect();
            assert_eq!(
                parts.len(),
                3,
                "allow-list line needs file | snippet | reason: {l}"
            );
            assert!(parts[2].len() > 10, "allow-list entry needs a reason: {l}");
            (parts[0].into(), squash(parts[1]), parts[2].into())
        })
        .collect()
}

fn ui_sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            ui_sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn the_guard_finds_layout_literals() {
    // One line per pattern that must be found, then lines that must not.
    let src = "grid.spacing([16.0, 4.0]);\n\
               grid.spacing(vec2(16.0, 4.0));\n\
               grid.spacing(egui::vec2(16.0, 4.0));\n\
               fonts::medium(10.0);\n\
               egui::FontId::monospace(11.0);\n\
               egui::FontId::new(13.0, family);\n\
               RichText::new(\"x\").size(11.0);\n\
               ui.add_space(3.0);\n\
               egui::Margin::same(6);\n\
               .inner_margin(egui::Margin::symmetric(\n    6,\n    metrics::SPACE_4 as i8,\n))\n\
               egui::FontId::proportional(12.0);\n\
               RichText::new(\"a // b\").font(fonts::semibold(15.0));\n\
               egui::Button::new(\"+\").min_size(vec2(24.0, 22.0));\n\
               ui.set_height(30.0);\n\
               ui.set_min_height(30.0);\n\
               frame.inner_margin(10.0);\n\
               frame.outer_margin(2.0);\n\
               grid.min_row_height(20.0);\n\
               ui.allocate_exact_size(vec2(18.0, h), sense);\n\
               ui.allocate_exact_size(egui::vec2(w, 18.0), sense);\n\
               ui.allocate_exact_size(Vec2::new(14.0, 20.0), sense);\n\
               ui.allocate_exact_size(egui::Vec2::new(10.0, 18.0), sense);\n\
               ui.allocate_exact_size(Vec2::splat(16.0), sense);\n\
               ui.add_sized(egui::Vec2::splat(24.0), widget);\n\
               ui.add_sized(\n    [120.0, h],\n    widget,\n);\n\
               ui.add_sized(egui::vec2(120.0, h), widget);\n\
               egui::Margin { left: 4, ..m };\n\
               ui.spacing_mut().item_spacing = vec2(metrics::SPACE_4, 2.0 * pad);\n\
               ui.spacing_mut().item_spacing.x += 2.0;\n\
               ui.spacing_mut().button_padding.y -= 1.0;\n\
               ui.spacing_mut().interact_size.y = 20.0;\n\
               ui.spacing_mut().item_spacing *= 2.0;\n\
               ui.spacing_mut().button_padding.x *= 1.5;\n\
               // not found:\n\
               ui.add_space(metrics::SPACE_8); // add_space(9.0)\n\
               /* ui.add_space(5.0); */\n\
               ui.add_space((w - x) / 2.0);\n\
               ui.spacing_mut().item_spacing.y = 0.0;\n\
               ui.allocate_exact_size(vec2(w, metrics::ROW), sense);\n\
               ui.allocate_exact_size(galley.size() + vec2(2.0, 0.0), sense);\n\
               ui.allocate_exact_size(Vec2::splat(metrics::ICON), sense);\n\
               ui.spacing_mut().item_spacing *= scale;\n\
               egui::Margin { left: metrics::SPACE_8 as i8, ..m };\n\
               pub fn semibold(size: f32) -> FontId {}\n";
    assert_eq!(
        layout_literals(src),
        vec![
            ".spacing([16.0, 4.0])",
            ".spacing(vec2(16.0, 4.0))",
            ".spacing(egui::vec2(16.0, 4.0))",
            "medium(10.0)",
            "FontId::monospace(11.0)",
            "FontId::new(13.0, family)",
            ".size(11.0)",
            "add_space(3.0)",
            "Margin::same(6)",
            "Margin::symmetric( 6, metrics::SPACE_4 as i8, )",
            "FontId::proportional(12.0)",
            "semibold(15.0)",
            ".min_size(vec2(24.0, 22.0))",
            "set_height(30.0)",
            "set_min_height(30.0)",
            "inner_margin(10.0)",
            "outer_margin(2.0)",
            "min_row_height(20.0)",
            "allocate_exact_size(vec2(18.0, h), sense)",
            "allocate_exact_size(egui::vec2(w, 18.0), sense)",
            "allocate_exact_size(Vec2::new(14.0, 20.0), sense)",
            "allocate_exact_size(egui::Vec2::new(10.0, 18.0), sense)",
            "allocate_exact_size(Vec2::splat(16.0), sense)",
            "add_sized(egui::Vec2::splat(24.0), widget)",
            "add_sized( [120.0, h], widget, )",
            "add_sized(egui::vec2(120.0, h), widget)",
            "Margin { left: 4, ..m }",
            "item_spacing = vec2(metrics::SPACE_4, 2.0 * pad)",
            "item_spacing.x += 2.0",
            "item_spacing *= 2.0",
            "button_padding.y -= 1.0",
            "button_padding.x *= 1.5",
            "interact_size.y = 20.0",
        ]
    );
}

/// Layout spacing, sizes and text sizes in `ui/` come from `ui/metrics.rs`
/// (docs/design/ui-rules.md). A number typed into a layout call fails
/// here unless the allow-list names it with a reason.
#[test]
fn ui_layout_numbers_come_from_metrics() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
    let mut files = Vec::new();
    ui_sources(&root, &mut files);
    assert!(files.len() > 30, "scanned {} files", files.len());
    let allow = allowed();
    let mut used = vec![false; allow.len()];
    let mut bad = Vec::new();
    for f in &files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "metrics.rs" {
            continue;
        }
        let src = std::fs::read_to_string(f).unwrap();
        for hit in layout_literals(&src) {
            match allow
                .iter()
                .position(|(file, snip, _)| *file == rel && *snip == hit)
            {
                Some(i) => used[i] = true,
                None => bad.push(format!("{rel}: {hit}")),
            }
        }
    }
    let stale: Vec<_> = allow
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|((f, s, _), _)| format!("{f}: {s}"))
        .collect();
    assert!(
        bad.is_empty(),
        "layout numbers outside ui/metrics.rs (use a metrics constant, or add an allow-list entry with a reason):\n{}",
        bad.join("\n")
    );
    assert!(
        stale.is_empty(),
        "allow-list entries that match nothing:\n{}",
        stale.join("\n")
    );
}

/// Every line of many points is drawn by `ui::lines`: egui's own closed
/// line shoots out of its sharp corners, far over the window.
#[test]
fn lines_are_drawn_by_one_helper() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
    let mut files = Vec::new();
    ui_sources(&root, &mut files);
    assert!(files.len() > 30, "scanned {} files", files.len());
    let bad: Vec<_> = files
        .iter()
        .filter(|f| **f != root.join("lines.rs"))
        .filter(|f| {
            let src = squash(&strip_comments(&std::fs::read_to_string(f).unwrap()));
            src.contains("Shape::line(") || src.contains("Shape::closed_line(")
        })
        .collect();
    assert!(bad.is_empty(), "use ui::lines::line in {bad:?}");
}

/// The image buttons built outside `ui::icon_button`, each with the reason
/// it is not an icon button of the app bar or a panel.
const IMAGE_BUTTONS: [(&str, usize, &str); 5] = [
    (
        "groups.rs",
        2,
        "the ribbon's own big and compact tool buttons",
    ),
    (
        "dialog.rs",
        1,
        "a window's close x: CLOSE_BUTTON with a 16 pt icon",
    ),
    (
        "settings_window.rs",
        1,
        "a window's close x: CLOSE_BUTTON with a 16 pt icon",
    ),
    (
        "inspector/blocks.rs",
        2,
        "a row's reset arrow and a hint's close, drawn in the row",
    ),
    (
        "inspector/object.rs",
        2,
        "the compact ICON_BUTTON actions of the object inspector",
    ),
];

/// Every icon-only button with a bar icon comes from one helper,
/// `ui::icon_button`, in one of its two looks (boxed in panels, flat in the
/// app bar). No file builds a second one by hand.
#[test]
fn icon_buttons_come_from_one_helper() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
    let mut files = Vec::new();
    ui_sources(&root, &mut files);
    let mut bad = Vec::new();
    for f in &files {
        let rel = f
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let src = strip_comments(&std::fs::read_to_string(f).unwrap());
        let n = src.matches("Button::image(").count();
        let allowed = match rel.as_str() {
            "mod.rs" => 1,
            other => IMAGE_BUTTONS
                .iter()
                .find(|(file, _, _)| *file == other)
                .map_or(0, |(_, n, _)| *n),
        };
        if n != allowed {
            bad.push(format!("{rel}: {n} image buttons, {allowed} allowed"));
        }
    }
    assert!(
        bad.is_empty(),
        "build icon buttons with ui::icon_button (or list the file in IMAGE_BUTTONS with a reason):\n{}",
        bad.join("\n")
    );
    let src = std::fs::read_to_string(root.join("mod.rs")).unwrap();
    assert!(src.contains("pub fn icon_button("));
    assert!(src.contains("pub enum IconLook"));
}

/// The comment text of each line of `src`: what follows `//`, and what
/// lies inside `/* ... */`, also over several lines and nested.
fn comment_text(src: &str) -> Vec<String> {
    let mut depth = 0usize;
    let mut out = Vec::new();
    for line in src.lines() {
        let b = line.as_bytes();
        let mut text = String::new();
        let mut i = 0;
        while i < b.len() {
            if b[i..].starts_with(b"/*") {
                depth += 1;
                i += 2;
            } else if depth > 0 && b[i..].starts_with(b"*/") {
                depth -= 1;
                text.push(' ');
                i += 2;
            } else if depth > 0 {
                let c = line[i..].chars().next().unwrap_or(' ');
                text.push(c);
                i += c.len_utf8();
            } else if b[i..].starts_with(b"//") {
                text.push_str(&line[i..]);
                break;
            } else {
                i += 1;
            }
        }
        out.push(text);
    }
    out
}

/// A word like `M1`, `M2` or `M3` (a milestone name) in comment text, also
/// in prose like "M2-era" or "M1, and". Ruling ids (`M2-P13`) and G-code
/// (`M1,1`) are not.
fn names_a_milestone(comment: &str) -> bool {
    let b = comment.as_bytes();
    (0..b.len().saturating_sub(1)).any(|i| {
        let next = b.get(i + 2).copied();
        b[i] == b'M'
            && matches!(b[i + 1], b'1'..=b'3')
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && match next {
                None => true,
                Some(b'-') => b.get(i + 3) != Some(&b'P'),
                Some(b',') => !b.get(i + 3).is_some_and(u8::is_ascii_digit),
                Some(c) => !c.is_ascii_alphanumeric(),
            }
    })
}

/// The lines (1-based) of `src` that name a milestone: the word
/// "milestone" anywhere (a test that checks a text for the word writes it
/// as the string `"milestone"`), or `M1` to `M3` in a comment.
fn milestone_lines(src: &str) -> Vec<usize> {
    let comments = comment_text(src);
    src.lines()
        .enumerate()
        .filter(|(n, line)| {
            let word = line
                .to_lowercase()
                .replace("\"milestone\"", "")
                .contains("milestone");
            word || names_a_milestone(&comments[*n])
        })
        .map(|(n, _)| n + 1)
        .collect()
}

#[test]
fn the_milestone_guard_finds_what_it_looks_for() {
    let src = "// done in M2\n\
               let x = 1; // M3 adds USB\n\
               /* an M1 leftover */\n\
               /*\n\
                  the M2 way\n\
               */\n\
               // the M2-era layout\n\
               // M1, and later\n\
               let t = \"next milestone\";\n\
               // ruling M2-P13\n\
               // G-code M1,1 stops\n\
               let m2 = M2;\n\
               assert!(!t.contains(\"milestone\"));\n\
               // SM1 and M10 and M2X\n\
               /* outer /* inner */ still M3 */\n";
    assert_eq!(milestone_lines(src), vec![1, 2, 3, 5, 7, 8, 9, 15]);
}

#[test]
fn no_source_names_a_milestone() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for e in std::fs::read_dir(&crates).unwrap() {
        let krate = e.unwrap().path();
        for dir in ["src", "tests", "benches", "examples"] {
            if krate.join(dir).is_dir() {
                ui_sources(&krate.join(dir), &mut files);
            }
        }
    }
    // The scan reaches every crate's sources and tests: a few files each
    // of them must have.
    for known in [
        "flatcraft/src/ui/mod.rs",
        "flatcraft/tests/all/common/mod.rs",
        "flatcraft-engine/src/lib.rs",
        "flatcraft-path/src/lib.rs",
        "flatcraft-device/src/lib.rs",
    ] {
        assert!(
            files.iter().any(|f| f.ends_with(known)),
            "{known} was not scanned"
        );
    }
    let mut bad = Vec::new();
    for f in &files {
        // This file names milestones to test the guard.
        if f.ends_with("flatcraft/tests/all/design_rules.rs") {
            continue;
        }
        let text = std::fs::read_to_string(f).unwrap();
        for n in milestone_lines(&text) {
            bad.push(format!("{}:{n}", f.display()));
        }
    }
    assert!(bad.is_empty(), "milestone names: {bad:#?}");
}

/// The materials guide is read by people who never saw the plan: it says
/// what the presets are, not which milestone brought them.
#[test]
fn the_materials_guide_names_no_milestone() {
    let guide = include_str!("../../../../docs/materials.md");
    let bad: Vec<usize> = guide
        .lines()
        .enumerate()
        .filter(|(_, l)| l.to_lowercase().contains("milestone") || names_a_milestone(l))
        .map(|(n, _)| n + 1)
        .collect();
    assert!(
        bad.is_empty(),
        "docs/materials.md names a milestone on lines {bad:?}"
    );
}

// ---------------------------------------------------------------- colour

/// Accent colours are fills; text in an accent uses its ink
/// (`layout_ink`, `cut_ink`). The guard fails on an accent token passed
/// as a text colour: `.color(t.accent_..)` or a galley, a layout or a
/// painted text in `t.accent_..`.
#[test]
fn accent_fills_are_never_text() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
    let mut files = Vec::new();
    ui_sources(&root, &mut files);
    let mut bad = Vec::new();
    for f in &files {
        let src = strip_comments(&std::fs::read_to_string(f).unwrap());
        for (n, line) in src.lines().enumerate() {
            let text_call = [".color(", "layout_no_wrap(", ".galley(", ".text("]
                .iter()
                .any(|c| line.contains(c));
            if text_call && (line.contains("t.accent_cut") || line.contains("t.accent_layout")) {
                bad.push(format!("{}:{}: {}", f.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "accent as text, use the ink:\n{}",
        bad.join("\n")
    );
}

/// A field shows its edge in the window: the Job panel's Speed field is
/// outlined in `field_border`, in both themes.
#[test]
fn fields_show_their_three_to_one_edge() {
    for theme in [
        flatcraft_engine::prefs::Theme::Dark,
        flatcraft_engine::prefs::Theme::Light,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let h = window(&dir, &["job.cut_values"], |s, _| {
            s.lock().unwrap().prefs.theme = theme;
            run(s, "object.select", json!({ "ids": [] }));
        });
        let t = app(&h).tokens;
        assert_eq!(t.is_dark(), theme == flatcraft_engine::prefs::Theme::Dark);
        let speed = rect(&h, "Speed");
        let edged = painted(&h).iter().any(|s| match s {
            egui::Shape::Rect(r) => {
                // On the Speed row, right of its label: the field.
                r.stroke.color == t.field_border
                    && r.rect.y_range().contains(speed.center().y)
                    && r.rect.left() >= speed.left()
            }
            _ => false,
        });
        assert!(edged, "{theme:?}: no field_border edge at the Speed field");
        assert_ne!(
            t.field_border, t.border,
            "edges are not the decorative line"
        );
    }
}

/// Every rule ui-rules.md adds with this colour and layout round names a
/// test that exists: the rule and its guard stay together.
#[test]
fn the_rules_name_tests_that_exist() {
    let rules = include_str!("../../../../docs/design/ui-rules.md");
    let design = include_str!("../../../../DESIGN.md");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut all = String::new();
    let mut files = Vec::new();
    ui_sources(&root.join("src"), &mut files);
    ui_sources(&root.join("tests"), &mut files);
    for f in files {
        all.push_str(&std::fs::read_to_string(f).unwrap());
    }
    for name in [
        "theme_matches_design_md",
        "site_css_uses_the_brand",
        "cut_accent_is_no_status_colour",
        "accent_text_reaches_four_and_a_half_on_light",
        "control_boundaries_reach_three_to_one",
        "the_main_action_is_visible_at_the_smallest_window",
        "small_windows_collapse_the_panels_on_their_own",
        "the_list_fits_under_the_tile_in_the_smallest_window",
        "a_low_window_scrolls_to_every_workspace",
        "the_arrow_keys_move_the_focus_and_escape_gives_it_back",
        "a_mouse_pick_leaves_the_keys_to_the_canvas",
        "a_resting_pointer_does_not_move_the_mark",
        "a_key_brings_the_mark_back_after_the_scroll_bar",
        "a_field_or_a_dialog_keeps_the_keys_from_the_list",
        "a_pick_by_key_gives_the_focus_back_to_the_tile",
        "escape_leaves_no_focus_when_the_mouse_opened_the_list",
        "the_rail_names_the_picked_machine",
        "each_row_tells_a_screen_reader_what_it_is_for",
        "materials_is_a_workspace_of_its_own",
        "every_way_leads_to_materials",
        "the_way_from_settings_closes_it",
        "the_material_details_fold_in_a_narrow_window",
        "the_rail_names_the_picked_material",
        "the_materials_bar_fits_at_every_width",
        "the_materials_bar_folds_yours_first",
        "the_bar_makes_a_copy_of_the_picked_material",
        "nothing_is_planned_for_materials",
        "materials_from_jobs_works_on_the_design",
        "materials_from_home_only_looks_around",
        "a_click_never_writes_to_the_step_of_before",
        "the_line_names_the_step_and_the_design",
        "the_line_and_the_click_agree_after_an_agents_change",
        "use_this_material_stays_and_can_be_undone",
        "using_a_material_over_values_set_by_hand_says_so_once",
        "back_leads_where_the_person_came_from",
        "a_ladder_leads_back_to_the_design",
        "a_refused_ladder_stays_in_materials",
        "a_double_click_acts_on_one_cut",
        "the_plan_panel_compares_with_a_cut_of_this_machine",
        "the_check_compares_with_a_cut_of_this_machine",
        "an_hpgl_cutter_compares_its_passes_and_no_force",
        "a_double_click_on_a_way_in_hits_nothing_there",
        "a_double_click_on_a_way_in_changes_no_view",
        "a_double_click_on_use_this_sets_no_other_force",
        "a_click_that_counts_takes_the_old_notice_away",
        "a_cuts_button_acts_on_the_cut_the_person_saw",
        "a_ladder_squares_setting_is_of_the_square_the_person_saw",
        "unlink_acts_on_the_copy_the_person_saw",
        "an_open_menu_stays_with_its_cut",
        "a_click_that_does_not_count_says_so_once",
        "missing_details_say_the_true_reason",
        "a_system_quit_waits_for_notes_that_cannot_be_saved",
        "only_a_design_that_opened_is_picked",
        "a_design_without_its_plotter_asks_for_a_machine",
        "a_dialog_keeps_the_keys_from_the_list",
        "the_materials_bar_unfolds_after_a_longer_name",
        "the_filters_follow_new_data",
        "the_notes_are_saved_on_exit",
        "notes_that_cannot_be_saved_hold_the_window_once",
        "notes_go_only_with_a_material_that_is_gone",
        "a_value_an_agent_set_meanwhile_is_never_taken",
        "a_machine_an_agent_picked_meanwhile_is_never_taken",
        "a_suggestion_that_moved_meanwhile_is_never_taken",
        "a_click_out_of_the_notes_counts",
        "the_list_keys_wait_for_a_field_or_an_open_list",
        "no_form_stays_behind_when_materials_is_left",
        "leaving_materials_saves_the_notes",
        "notes_that_cannot_be_saved_stay_in_the_field",
        "materials_keeps_its_place",
        "machines_is_a_workspace_of_its_own",
        "every_way_leads_to_machines",
        "the_way_from_settings_closes_settings",
        "the_tabs_have_names_and_cards",
        "a_click_on_the_picked_machine_shows_its_preset",
        "a_deleted_preset_gives_way_to_the_machines",
        "a_number_that_cannot_be_read_is_said",
        "the_picked_machine_is_in_view",
        "a_mark_makes_the_dots_amber_without_the_preset_too",
        "quitting_keeps_a_typed_name",
        "a_refused_name_is_said_once",
        "the_remove_question_follows_to_every_workspace",
        "removing_a_marked_machine_asks_first",
        "a_mark_that_comes_late_is_asked_about_too",
        "a_machine_another_flatcraft_sends_to_stays",
        "a_machine_with_an_eject_mark_keeps_its_plotter",
        "picking_a_machine_shows_its_preset",
        "a_machine_without_its_preset_changes_no_tab",
        "the_reading_guide_opens_the_preset",
        "every_preset_stays_reachable_and_none_shows_twice",
        "none_yet_says_it_only_without_an_own_preset",
        "presets_are_built_in_or_yours",
        "presets_are_called_built_in_or_yours",
        "another_machine_with_preset_changes_asks_first",
        "the_question_over_the_tabs_goes_with_the_changes",
        "leaving_with_preset_changes_asks",
        "the_question_waits_for_another_dialog",
        "a_number_still_being_typed_is_not_dropped",
        "no_preset_question_stays_behind_when_machines_is_left",
        "settings_has_no_preset_pages",
        "preset_words_find_the_machines_row",
        "no_dock_in_machines_and_the_card_says_why",
        "the_pick_starts_on_the_machine_of_the_design",
        "the_machine_tab_shows_the_eject_mark_and_clears_it",
        "a_running_job_is_one_click_from_jobs",
        "a_machine_without_its_preset_keeps_its_reset",
        "no_mark_shows_while_its_job_is_sent",
        "machines_without_a_machine_says_how_to_add_one",
        "the_plotters_are_listed_when_machines_opens",
        "leaving_machines_keeps_a_typed_name",
        "an_idle_frame_walks_no_cut_log",
        "send_is_the_one_filled_button_in_cut",
        "an_empty_document_is_a_quiet_card_and_send_stays_dimmed",
        "the_test_cut_card_folds_after_the_first_send",
        "uncalibrated_mat_warns_only_in_the_band",
        "the_show_group_is_icon_toggles",
        "active_states_in_cut_use_the_cut_accent",
        "material_leads_its_group_with_the_larger_label",
        "ribbon_labels_and_footers_are_at_least_text_small",
        "the_firmware_card_compares_with_flatcrafts_correction",
        "double_click_goes_one_level_deeper",
        "escape_leaves_at_once_and_keeps_the_object_selected",
        "a_click_on_another_object_leaves_and_selects_it",
        "every_dimmed_action_inside_says_why",
        "break_apart_sits_in_the_edit_list_and_selects_the_parts",
        "split_by_colour_sits_in_the_edit_list_and_the_menus",
        "split_by_colour_makes_the_steps_and_shows_them_all",
        "split_by_colour_says_why_it_is_dimmed",
        "the_window_and_the_engine_agree",
        "the_search_finds_split_by_colour",
        "a_part_never_lands_in_a_step_nobody_sees",
        "a_hint_of_the_split_stays_until_it_is_closed",
        "a_split_runs_in_the_background_and_only_once",
        "a_design_that_goes_meanwhile_is_not_split",
        "a_design_of_three_colours_offers_a_step_per_colour",
        "the_offer_splits_with_one_click",
        "the_offer_splits_once_with_the_keyboard_and_a_double_click",
        "fourteen_colours_say_that_some_share",
        "the_offer_goes_when_the_design_goes",
        "the_offer_goes_when_the_file_has_other_colours",
        "the_offer_waits_with_its_reason",
        "an_offer_does_not_hide_issues",
        "the_offer_stands_above_place_beside",
        "the_question_follows_the_free_steps",
        "a_reload_or_relink_after_the_split_has_its_report",
        "a_long_material_name_keeps_the_square_at_its_last_word",
        "the_groups_of_layout_run_files_create_edit_size_transform_arrange",
        "the_create_group_follows_files",
        "t_starts_the_tool_with_its_hint_and_cursor",
        "t_in_a_field_types_a_t",
        "a_drag_with_the_text_tool_moves_and_selects_nothing",
        "click_and_type_makes_one_text",
        "one_editing_session_is_one_undo_step",
        "keys_while_typing_go_to_the_words",
        "up_and_down_keep_the_screen_column",
        "arrows_follow_the_line_direction_inside_an_opposite_run",
        "the_ime_window_follows_the_caret",
        "the_shortcuts_page_lists_the_typing_keys",
        "a_press_elsewhere_on_the_canvas_ends_typing_and_selects_there",
        "a_new_text_with_nothing_to_draw_is_removed_with_a_note",
        "a_missing_font_gives_a_toast_instead_of_a_caret",
        "the_text_section_sits_above_cut",
        "draw_as_dims_its_partners",
        "a_missing_font_dims_the_fields_and_says_why",
        "several_texts_share_their_settings",
        "the_centre_line_preview_draws_the_letters_faint",
        "convert_to_paths_in_the_section",
        "the_picker_filters_single_line_fonts",
        "the_picker_says_it_is_looking",
        "picking_a_family_keeps_the_weight",
        "rows_are_rendered_only_in_view",
        "a_text_has_its_icon_and_its_words_as_name",
        "convert_to_paths_is_in_both_menus",
        "convert_to_paths_waits_inside_an_auto_copy_group",
        "edit_shapes_and_reload_are_dimmed_for_text",
        "a_handle_drag_stops_at_the_size_limits",
        "the_create_group_has_the_bridge_split_button",
        "b_starts_the_tool_with_its_hint_and_cursor",
        "b_in_a_field_types_a_b",
        "a_drag_draws_one_straight_bridge",
        "clicks_and_enter_draw_a_bent_bridge",
        "shift_gives_15_degree_steps_and_ctrl_stops_snapping",
        "esc_drops_the_line_then_leaves_the_tool",
        "the_preview_shows_used_spans_in_the_accent_colour",
        "auto_bridges_has_no_pin_toggle_of_its_own",
        "the_tool_draws_right_on_a_panned_and_zoomed_view",
        "undo_with_a_line_in_progress_drops_a_point",
        "a_selected_bridge_has_point_handles",
        "dragging_a_point_handle_moves_that_point",
        "the_cut_section_shows_width_and_status",
        "a_mixed_selection_keeps_its_cut_rows",
        "typing_a_width_is_one_step",
        "an_unused_bridge_says_so",
        "the_width_for_new_bridges_is_remembered",
        "a_bridge_has_its_icon_and_name_in_the_layers",
        "clicking_on_the_band_picks_the_bridge",
        "bridge_actions_that_do_not_apply_are_dimmed",
        "the_h_of_a_straight_bridge_is_dimmed",
        "a_point_drag_on_a_rotated_bridge_and_on_a_linked_copy",
        "enter_on_a_selected_bridge_does_not_go_inside",
        "a_shown_bridge_draws_its_band_and_a_hidden_one_nothing",
        "the_chevron_opens_auto_bridges_with_a_preview",
        "one_per_island_changes_the_preview",
        "ok_adds_the_bridges_in_one_step",
        "replace_shows_only_when_there_are_auto_bridges",
        "join_separate_pieces_starts_on_for_pieces",
        "the_preview_never_builds_in_a_frame",
        "the_stencil_card_offers_add_bridges_and_auto_bridges",
        "every_bridge_row_is_reachable",
        "the_stencil_card_asks_the_worker_for_its_fix_after_a_change",
        "undo_is_on_while_a_bridge_line_is_drawn",
        "the_arrange_once_preview_never_packs_a_bridge_or_packs_around_one",
        // Copy to and paste from other apps.
        "a_pdf_object_is_named_pdf_and_reconnects_to_a_pdf",
        "the_import_filter_takes_pdf",
        "copy_writes_marker_svg_pdf_png_and_text_in_one_write",
        "cut_writes_the_same_before_the_objects_go",
        "a_refused_cut_writes_nothing",
        "copy_without_a_plotter_still_writes_the_marker",
        "an_agents_copy_writes_nothing",
        "an_unavailable_clipboard_gets_no_bytes_made",
        "outgoing_runs_only_on_the_clipboard_worker",
        "the_harness_never_builds_a_native_clipboard",
        "copy_in_flatcraft_then_cmd_v_pastes_the_objects",
        "a_marker_from_another_flatcraft_pastes_its_svg",
        "a_copy_in_another_flatcraft_window_lands_where_it_was",
        "copy_all_and_paste_into_a_new_tab_keeps_everything_in_place",
        "a_newer_copy_in_another_app_wins_over_the_object_clipboard",
        "an_empty_clipboard_falls_back_to_the_object_clipboard",
        "an_unreadable_clipboard_falls_back_to_the_object_clipboard",
        "nothing_readable_from_another_app_never_pastes_the_older_objects",
        "an_svg_that_cannot_be_read_gives_way_to_the_text",
        "shapes_with_no_cut_lines_give_way_to_the_picture_next_to_them",
        "a_copy_that_missed_the_clipboard_still_pastes_the_objects",
        "a_copy_that_lands_ends_the_fallback_to_the_objects",
        "a_paste_as_row_whose_kind_is_gone_says_the_clipboard_changed",
        "cmd_v_of_an_svg_keeps_its_place_on_the_page_as_import_does",
        "cmd_v_of_a_picture_lands_centred_in_the_view_at_true_size",
        "own_objects_pasted_inside_an_entered_group_land_centred_in_the_view",
        "an_external_paste_inside_an_entered_group_joins_it",
        "paste_in_place_of_a_picture_lands_like_paste",
        "paste_in_place_inside_an_entered_group_keeps_the_page_place",
        "paste_here_puts_the_pasted_svg_top_left_at_the_click",
        "an_external_paste_is_one_undo_step",
        "a_paste_from_another_app_selects_what_came_in",
        "a_pasted_picture_gets_the_card_of_an_imported_one",
        "the_paste_card_title_reads_naturally",
        "a_text_in_a_font_that_is_not_installed_says_so",
        "nothing_usable_shows_the_card_and_changes_nothing",
        "cmd_v_reaches_the_card_while_paste_is_dimmed",
        "the_clipboard_cards_name_other_apps",
        "right_click_copy_writes_too",
        "no_test_touches_the_real_clipboard",
        "a_file_link_next_to_a_picture_pastes_the_picture",
        "only_a_link_to_a_file_import_takes_gives_the_file",
        "a_link_to_nothing_import_takes_gives_the_card",
        "the_marker_comes_first_with_the_token",
        "without_shapes_only_the_marker_and_the_text_go",
        "the_png_is_300_dpi_at_true_size",
        "a_big_selection_is_capped_at_4096_px",
        "a_panic_on_the_worker_is_an_error_and_the_worker_goes_on",
        "a_panic_while_reading_is_unavailable",
        "read_picks_by_the_order_and_builds_the_params",
        "read_of_a_picture_takes_its_encoded_bytes_first",
        "read_of_rich_text_sends_the_font_facts",
        "rich_text_whose_rtf_cannot_be_read_goes_as_plain_text",
        "unreadable_rich_text_goes_as_plain_text",
        "svg_as_text_is_read_from_the_text",
        "an_unreadable_svg_gives_way_to_the_text",
        "shapes_with_no_cut_lines_give_way_to_the_picture",
        "a_panic_in_the_shape_check_passes_the_shapes_on",
        "a_slow_clipboard_owner_gets_more_tries",
        "the_offer_follows_the_last_look",
        "paste_as_waits_for_two_kinds",
        "the_view_centre_stays_on_the_mat",
        "the_nothing_usable_card_names_what_was_found",
        "what_cannot_be_pasted_says_why",
        "the_detail_wraps_between_words",
        "a_long_path_still_breaks_and_is_shown_whole",
        "paste_as_lists_only_the_kinds_on_the_clipboard_in_order",
        "paste_as_is_dimmed_with_one_kind_or_nothing",
        "paste_as_pdf_when_svg_is_also_there",
        "paste_as_svg_on_the_empty_mat_keeps_its_page_place",
        "paste_as_plain_text_ignores_the_font",
        "every_paste_as_row_has_a_card",
        "paste_special_on_objects_has_paste_in_place_then_the_kinds",
        "a_pixelmator_copy_pastes_the_picture_not_the_file_link",
        "a_finder_copy_of_an_svg_imports_it_like_a_drop",
        "a_file_link_to_nothing_import_takes_gives_the_card",
        "the_empty_mat_menu_has_paste_as_after_the_pastes",
        "the_object_menu_fits_a_900_pt_window_with_a_row_to_spare",
        "source_file_is_dimmed_with_a_reason_when_none_of_its_rows_applies",
        "the_edit_menu_has_paste_as_under_paste",
        "the_paste_row_names_other_apps",
        // Steps.
        "one_step_draws_as_before",
        "one_step_job_panel_looks_as_before",
        "one_step_cut_panel_looks_as_before",
        "step_colours_read_on_mat_and_paper",
        "step_colours_match_design_md",
        "active_step_draws_on_top",
        "other_steps_are_dimmed",
        "hidden_steps_are_not_drawn_or_picked",
        "click_prefers_the_active_step",
        "click_on_another_step_makes_it_active",
        "cut_preview_draws_each_step_in_its_colour",
        "pause_is_dimmed_with_a_note",
        "pen_dims_blade_only_settings",
        // The release review: rating, Go to Prepare, Machine, Simulate.
        "a_file_output_cut_can_be_rated_but_is_not_asked_about",
        "rate_opens_the_outcome_dialog_for_that_job",
        "the_cut_screen_offers_rating_after_a_job_ended",
        "the_rate_offer_waits_for_the_job_to_end",
        "go_to_prepare_is_pinned_at_the_foot_of_layout",
        "prepare_lists_your_machines_like_the_cut_bar",
        "simulate_beside_play_opens_the_simulation",
        "the_view_menu_opens_the_simulation",
        "without_a_setting_only_the_suggestion_line",
        "by_hand_without_a_setting_use_this_works",
        "use_this_says_in_use_without_a_setting",
        "start_here_is_short_and_has_a_backing",
    ] {
        assert!(rules.contains(name), "ui-rules.md does not name {name}");
        assert!(all.contains(&format!("fn {name}(")), "no test {name}");
    }
    assert!(rules.contains("DESIGN.md") && design.contains("field_border"));
    // Every name in backticks that looks like a test (lower case, two or
    // more underscores) is a function of the workspace, or a method the
    // code calls: a renamed or removed test leaves no stale name behind.
    let workspace = root.join("../..");
    let mut files = Vec::new();
    ui_sources(&workspace.join("crates"), &mut files);
    ui_sources(&workspace.join("xtask"), &mut files);
    files.push(workspace.join("docs/images/readme_shots.rs"));
    let code: String = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    let stale: Vec<&str> = rules
        .split('`')
        .skip(1)
        .step_by(2)
        .map(|t| t.strip_suffix("()").unwrap_or(t))
        .filter(|t| {
            t.matches('_').count() >= 2
                && t.starts_with(|c: char| c.is_ascii_lowercase())
                && t.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .filter(|t| !code.contains(&format!("fn {t}(")) && !code.contains(&format!(".{t}(")))
        .collect();
    assert!(
        stale.is_empty(),
        "ui-rules.md names no such function: {stale:?}"
    );
}

/// OKLCH lightness (0 to 1) and hue (degrees) of an sRGB colour.
fn oklch(c: egui::Color32) -> (f64, f64) {
    let lin = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(c.r()), lin(c.g()), lin(c.b()));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    let lightness = 0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s;
    let a = 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s;
    let bb = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s;
    (lightness, bb.atan2(a).to_degrees().rem_euclid(360.0))
}

/// The step colours read on the mat and on paper in both themes: each at
/// least 3:1 against the light and the dark theme's mat and every paper
/// colour, and no two alike (at least 20 degrees of OKLCH hue or 0.1 of
/// lightness apart). Colour 0 is the cut colour the canvas draws on the
/// theme's mat today.
#[test]
fn step_colours_read_on_mat_and_paper() {
    use flatcraft::ui::theme::{Tokens, brand};
    use flatcraft_core::colour::{contrast_ratio, cut_colour};
    let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
    let light_mat = flatcraft_device::DEFAULT_MAT_COLOR_LIGHT;
    let dark_mat = flatcraft_device::DEFAULT_MAT_COLOR_DARK;
    let grounds = [
        ("light mat", light_mat),
        ("dark mat", dark_mat),
        ("light paper", rgb(Tokens::light().kept_paper)),
        ("dark paper", rgb(Tokens::dark().kept_paper)),
        ("paper", rgb(brand::PAPER)),
    ];
    for (theme, t, mat) in [
        ("light", Tokens::light(), light_mat),
        ("dark", Tokens::dark(), dark_mat),
    ] {
        let first = cut_colour(mat);
        assert_eq!(
            rgb(t.step_colours[0]),
            first,
            "{theme}: colour 0 is the cut colour"
        );
        assert!(t.other_step_alpha > 0.0 && t.other_step_alpha < 1.0);
        for (i, c) in t.step_colours.iter().enumerate() {
            for (name, ground) in grounds {
                let ratio = contrast_ratio(rgb(*c), ground);
                assert!(
                    ratio >= 3.0,
                    "{theme} step colour {i} {c:?} on the {name}: {ratio:.2}"
                );
            }
        }
        for i in 0..t.step_colours.len() {
            for j in i + 1..t.step_colours.len() {
                let (li, hi) = oklch(t.step_colours[i]);
                let (lj, hj) = oklch(t.step_colours[j]);
                let dh = (hi - hj).abs();
                let dh = dh.min(360.0 - dh);
                assert!(
                    dh >= 20.0 || (li - lj).abs() >= 0.1,
                    "{theme} step colours {i} and {j} are too alike: {dh:.1} deg, {:.3} L",
                    (li - lj).abs()
                );
            }
        }
    }
}

/// The texts the release review found untrue or unclear say what is true
/// now: no "Devices" page, no "preset" for a beginner, Send's line says
/// what the file is for, the machine is a machine, and plain words
/// instead of statistics and figures of speech.
#[test]
fn the_release_texts_say_what_is_true() {
    use flatcraft::ui::{cut, cut_bar, home, materials_window::text, settings_window, simulate};
    let mat = settings_window::row("mat_color_light").card.text();
    assert!(
        !mat.contains("Devices") && mat.contains("Machines under Mats"),
        "{mat}"
    );
    let device = settings_window::row("default_plotter").card.text();
    assert!(!device.contains("preset"), "{device}");
    assert!(
        cut::READY_FILE.contains("To cut today"),
        "{}",
        cut::READY_FILE
    );
    assert!(!cut::NO_PLOTTER.contains("plotter"), "{}", cut::NO_PLOTTER);
    assert!(
        !cut_bar::PICK_FIRST.contains("plotter"),
        "{}",
        cut_bar::PICK_FIRST
    );
    assert!(
        !cut_bar::ADD_CARD.contains("sends this job"),
        "{}",
        cut_bar::ADD_CARD
    );
    assert!(!home::NEW_CARDS[0].hint.contains("start document"));
    assert!(simulate::NOT_GRADED_CARD.starts_with("Your plotter"));
    assert_eq!(
        simulate::FIRMWARE_COMPARE_NOTE.split_whitespace().next(),
        Some("Your")
    );
    assert_eq!(text::LEAVE_OUT, "Do not count this cut");
    assert_eq!(text::PUT_BACK, "Count this cut again");
    assert!(!text::A_FEW_CUTS_HINT.contains("window"));
    assert!(!text::LADDER_HINT.contains("lives"));
    let open = flatcraft::ui::troubleshoot::OPEN_HINT;
    assert!(open.split_whitespace().count() < 40, "{open}");
    assert!(flatcraft::ui::troubleshoot::TEST_CUT_CARD.contains("Simulator"));
    // The troubleshooter's Last good card names the places to rate.
    let last_good = flatcraft_engine::troubleshoot::LAST_GOOD_CARD;
    assert!(!last_good.contains("job settings"), "{last_good}");
    assert!(last_good.contains("Rate this cut") && last_good.contains("in Jobs"));
    for t in [
        mat,
        device,
        cut::READY_FILE,
        cut::NO_PLOTTER,
        cut_bar::PICK_FIRST,
        cut_bar::ADD_CARD,
        home::NEW_CARDS[0].hint,
        simulate::NOT_GRADED_CARD,
        simulate::FIRMWARE_COMPARE_NOTE,
        text::A_FEW_CUTS_HINT,
        text::LADDER_HINT,
        open,
        flatcraft::ui::troubleshoot::TEST_CUT_CARD,
    ] {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
}

/// Exports can be rated, but the other app set their values: the cards of
/// rating say a worked cut becomes your setting only for a job FlatCraft
/// wrote for your plotter, and that an export changes no setting.
#[test]
fn the_rating_cards_tell_exports_apart() {
    use flatcraft::ui::{jobs, outcome};
    for t in [outcome::ASK_HINT, outcome::SAVE_HINT, jobs::RATE_HINT] {
        assert!(t.contains("export"), "{t}");
        assert!(t.contains("changes no setting"), "{t}");
        assert!(!t.contains('\u{2014}'), "{t}");
    }
}

// ---------------------------------------------------------------- workspace names

/// Phrases that name the 0.3 workspaces and can no longer be right.
#[test]
fn no_text_names_the_old_workspaces() {
    // Each phrase is wrong in every 0.4.0 context ("Prepare workspace" is
    // right again, so it is not here).
    const OLD: [&str; 7] = [
        "Cut workspace",
        "Cut bar",
        "Go to Cut",
        "Cut screen",
        "Cmd+3 Cut",
        "Cmd+2 Prepare",
        "Prepare and Cut",
    ];
    let bad = lines_with(&OLD, |_, _| false);
    assert!(bad.is_empty(), "texts name the old workspaces: {bad:#?}");
}

/// The jobs live in Jobs, and a start check is a card there: no text and
/// no doc comment names the jobs list window or the start check dialog
/// that 0.3 had. The Job list of the Debug panel keeps its "All jobs"
/// entry: it shows the bytes of every job and names no window.
#[test]
fn no_text_names_the_jobs_list_window_or_the_start_check_dialog() {
    const OLD: [&str; 5] = [
        "Jobs list",
        "jobs list",
        "All jobs",
        "start check dialog",
        "Jobs window",
    ];
    let bad = lines_with(&OLD, |file, line| {
        file.ends_with("flatcraft/src/ui/debug.rs")
            && matches!(
                line.trim(),
                "/// The \"All jobs\" entry of the Job list."
                    | "pub const ALL_JOBS: &str = \"All jobs\";"
            )
    });
    assert!(bad.is_empty(), "texts name the old jobs list: {bad:#?}");
}

/// The Journal is a workspace: no text and no comment calls it a window.
#[test]
fn no_text_names_the_journal_window() {
    const OLD: [&str; 4] = [
        "Journal window",
        "journal window",
        "JournalWindow",
        "Journal in the Window menu",
    ];
    let bad = lines_with(&OLD, |_, _| false);
    assert!(bad.is_empty(), "texts name the Journal's window: {bad:#?}");
}

/// A name is neutral when it is about any job: it says "cut" or "draw"
/// only where the app knows the tool, so FlatCraft fits a pen plotter
/// too. No text (and no comment) holds a name that was only for a knife.
/// Prose that is about a blade ("kiss cut", "it is cut again") stays.
#[test]
fn no_shared_name_is_only_for_a_knife() {
    // The longer names: nowhere, comments included.
    const OLD: [&str; 26] = [
        "Cut selected only",
        "Cut Selected Only",
        "Skip cutting",
        "Skip Cutting",
        "skip cutting",
        "\"Cut again",
        "Cut Again\"",
        "Cut panel",
        "Cut and Job",
        "Cut section",
        "Cut mode",
        "Ready to cut",
        "Nothing to cut",
        "There is nothing to cut",
        "A job is cutting",
        "a machine is cutting",
        "Agent cuts",
        "agent cuts",
        "agents to start cuts",
        "agents may not start cuts",
        "Settings > Cutting",
        "Settings, Cutting",
        "starts as Cut",
        "{n} cutting",
        "Your cutting plotter",
        "set it to Cut.",
    ];
    let bad = lines_with(&OLD, |_, _| false);
    assert!(bad.is_empty(), "names only for a knife: {bad:#?}");

    // The short ones, in the code (a comment may name `CutMode`). The
    // allowed lines: the clipboard's Cut, the words of a blade (through or
    // kiss cut, the log's kinds), the shared tool word itself, and what
    // saved files hold.
    const SHORT: [&str; 8] = [
        "\"Cut\"",
        // Skipped objects come back with "Include it again".
        "\"Cut it\"",
        "\"Cut them\"",
        "\"cut again\"",
        "\"Cutting\"",
        "\"Cutting, ",
        "cut mode",
        "Cut and None",
    ];
    let bad = lines_with(&SHORT, |file, line| {
        let line = line.trim();
        let is = |f: &str, l: &str| file.ends_with(f) && line == l;
        line.starts_with("//")
            || (file.ends_with("ui-rules.md") && line.starts_with("- **Clipboard.**"))
            || is("ui/context_menu.rs", "const CUT: &str = \"Cut\";")
            || is("ui/menu_model.rs", "\"Cut\",")
            || is("commands/clipboard.rs", "title: \"Cut\",")
            || is(
                "materials_window/text.rs",
                "pub const FACT_CUT: &str = \"Cut\";",
            )
            || is(
                "materials_window/text.rs",
                "pub const FORM_CUT: &str = \"Cut\";",
            )
            || is(
                "ui/mod.rs",
                "\"Cut\" | RECENT_PREPARE => Some(Workspace::Prepare),",
            )
            // The step of a logged cut from before steps were logged.
            || is("flatcraft-engine/src/journal.rs", "name: \"Cut\".into(),")
            // The legend row of the cuts in the plan of a design.
            || is("ui/cut.rs", "\"Cut\",")
            // An earlier job with a blade step; one of a pen says "Drawn".
            || is("earlier/pick.rs", "pub const CUT: &str = \"Cut\";")
            || is("ui/machines_panel.rs", "Some(Tool::Blade) => \"Cutting\",")
    });
    assert!(bad.is_empty(), "names only for a knife: {bad:#?}");
}

/// The start check, the Jobs list and the agents' texts are about any
/// job, a pen's too: they never say that a knife moves or that the job
/// cut. (Comments may.)
#[test]
fn no_job_text_tells_a_pen_about_a_knife() {
    const KNIFE: [&str; 9] = [
        "before the knife moves",
        "The knife moves right after",
        "the knife moves only after",
        "To halt the knife",
        "the knife at the origin",
        "touchscreen while it cut",
        "no finished cut",
        "has the whole job and cuts it",
        "the plotter cuts what it already holds",
    ];
    let bad = lines_with(&KNIFE, |_, line| line.trim().starts_with("//"));
    assert!(bad.is_empty(), "a pen job is told of a knife: {bad:#?}");
}

/// Every line of the sources and the design docs that holds one of
/// `phrases`, as "file:line: phrase", but for those `allowed` lets pass.
fn lines_with(phrases: &[&str], allowed: impl Fn(&std::path::Path, &str) -> bool) -> Vec<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    ui_sources(&root.join("crates/flatcraft/src"), &mut files);
    ui_sources(&root.join("crates/flatcraft-engine/src"), &mut files);
    ui_sources(&root.join("crates/flatcraft-core/src"), &mut files);
    ui_sources(&root.join("crates/flatcraft-mcp/src"), &mut files);
    ui_sources(&root.join("crates/flatcraft-device/src"), &mut files);
    files.push(root.join("docs/design/ui-rules.md"));
    files.push(root.join("DESIGN.md"));
    files.push(root.join("assets/icons/README.md"));
    // The scan reaches every crate named here and the docs.
    for known in [
        "flatcraft/src/ui/mod.rs",
        "flatcraft-engine/src/lib.rs",
        "flatcraft-core/src/document.rs",
        "flatcraft-mcp/src/lib.rs",
        "flatcraft-device/src/store.rs",
        "DESIGN.md",
        "assets/icons/README.md",
    ] {
        assert!(
            files.iter().any(|f| f.ends_with(known)),
            "{known} was not scanned"
        );
    }
    let mut bad = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        for (n, line) in text.lines().enumerate() {
            for p in phrases {
                if line.contains(p) && !allowed(f, line) {
                    bad.push(format!("{}:{}: {p}", f.display(), n + 1));
                }
            }
        }
    }
    bad
}

/// Ways to say where the presets, the mats, the machines and the materials
/// were before they got the workspaces Machines and Materials.
const OLD_PLACES: [&str; 13] = [
    "under Profiles",
    "in Profiles",
    "Settings, Plotters",
    "Settings, in the pre",
    "Settings, in the plotter",
    "plotter in Settings",
    "Settings under Mats",
    "in Manage machines",
    "Use Manage machines",
    "Open Settings to fix",
    "Materials window",
    "Use in this job",
    "in the plotter profile",
];

/// The guides under `dir`, but for the plans.
fn guides_in(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if !path.ends_with("docs/superpowers") {
                guides_in(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "md") {
            out.push(path);
        }
    }
}

/// Every text, card, refusal and agent description leads to where a thing
/// is now, and so do the comments and the guides.
#[test]
fn no_text_names_an_old_place() {
    let mut bad = lines_with(&OLD_PLACES, |_, _| false);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut guides = Vec::new();
    for dir in ["docs", "materials"] {
        guides_in(&root.join(dir), &mut guides);
    }
    for known in ["docs/materials.md", "materials/README.md"] {
        assert!(guides.contains(&root.join(known)), "{known} was not read");
    }
    for guide in guides {
        let text = std::fs::read_to_string(&guide).unwrap();
        for (n, line) in text.lines().enumerate() {
            let old = OLD_PLACES.iter().filter(|p| line.contains(**p));
            bad.extend(old.map(|p| format!("{}:{}: {p}", guide.display(), n + 1)));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A preset that comes with FlatCraft is built-in, the others are the
/// person's: no text a person reads says it another way. Comments do not
/// count, and ids and code names stay.
#[test]
fn presets_are_built_in_or_yours() {
    let old = [
        "system preset",
        "System preset",
        "System Preset",
        "SYSTEM PRESET",
        "user preset",
        "User preset",
        "User Preset",
        "USER PRESET",
    ];
    let texts = ["crates/flatcraft/src/", "crates/flatcraft-device/src/"];
    let found = lines_with(&old, |file, line| {
        let file = file.to_string_lossy().replace('\\', "/");
        !texts.iter().any(|t| file.contains(t)) || line.trim_start().starts_with("//")
    });
    assert!(found.is_empty(), "{found:#?}");
}

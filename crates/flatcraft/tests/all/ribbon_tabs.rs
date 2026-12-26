//! The ribbon's look (Task 40): folder tabs that open into the ribbon
//! panel, one tools row at the same place on every tab, big buttons for
//! every pinned action and compact switches inside their group.

use crate::common;
use common::RunPlan;

use common::*;
use egui::Rect;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::metrics::{BIG_HEIGHT, COMPACT_HEIGHT, TOOLS_ROW as ROW_HEIGHT};
use flatcraft::ui::prepare::RibbonTab;
use flatcraft::ui::ribbon::Layout;
use flatcraft::ui::tools::{self, GroupId};
use flatcraft_engine::prefs::RIBBON_PIN_IDS;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const WIDTHS: [f32; 4] = [900.0, 1100.0, 1400.0, 1920.0];

fn rig(dir: &tempfile::TempDir, s: SharedSession, width: f32) -> AppHarness {
    let height = if width <= 900.0 { 600.0 } else { 900.0 };
    let mut h = harness_sized(dir, s, [width, height], 8, |app| app);
    to_layout(&mut h);
    h
}

fn select_all(s: &SharedSession, ids: &[u64]) {
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": ids }), Origin::User)
        .unwrap();
}

fn show_tab(h: &mut AppHarness, tab: RibbonTab) {
    h.get_by_role_and_label(Role::Tab, tab.name()).click();
    h.run_plan();
}

fn layout(h: &AppHarness) -> Layout {
    app(h)
        .ui
        .prepare
        .ribbon_layout
        .expect("the ribbon was drawn")
}

fn node_rect(h: &AppHarness, role: Role, name: &str) -> Rect {
    let found: Vec<_> = h
        .query_all_by_role(role)
        .filter(|n| n.accesskit_node().label().as_deref() == Some(name))
        .collect();
    assert_eq!(found.len(), 1, "{name}");
    found[0].rect()
}

#[test]
fn the_tools_row_has_the_same_top_and_height_on_every_tab() {
    for width in WIDTHS {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = import_square(&s);
        select_all(&s, &[a]);
        let mut h = rig(&dir, s, width);
        let mut rows = Vec::new();
        for tab in RibbonTab::ALL {
            show_tab(&mut h, tab);
            let l = layout(&h);
            // Structural: the layout records the row at its fixed height.
            assert_eq!(l.tools.height(), ROW_HEIGHT, "{width} {tab:?}");
            // The group buttons and tiles end at the bottom of the row.
            for g in tools::GROUPS
                .iter()
                .filter(|g| g.tab == tab && g.id != GroupId::Size)
            {
                let r = node_rect(&h, Role::Button, g.title);
                assert!(
                    (r.bottom() - l.tools.bottom()).abs() < 0.5,
                    "{width} {tab:?}: {} ends at {} not {}",
                    g.title,
                    r.bottom(),
                    l.tools.bottom()
                );
            }
            // The tools start right under the tab row: no extra gap.
            assert!(
                l.tools.top() - l.tab_row.bottom() <= 4.0,
                "{width} {tab:?}: {l:?}"
            );
            rows.push((l.tab_row, l.tools, l.panel));
        }
        assert!(
            rows.windows(2).all(|w| w[0] == w[1]),
            "{width}: the rows move between the tabs: {rows:?}"
        );
    }
}

#[test]
fn the_active_tab_touches_the_ribbon_panel() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = rig(&dir, s, 1400.0);
    for tab in RibbonTab::ALL {
        show_tab(&mut h, tab);
        let l = layout(&h);
        let r = node_rect(&h, Role::Tab, tab.name());
        // Structural (both come from the same layout): the tab's own rect
        // ends where the panel starts, and the folder tab reaches over the
        // panel's top border. The painted check is
        // `the_painted_active_tab_opens_into_the_panel`.
        assert_eq!(r.bottom(), l.panel.top(), "{tab:?}");
        assert!(l.active_tab.bottom() > l.panel.top(), "{tab:?}: {l:?}");
        assert!(l.active_tab.left() >= l.panel.left() && l.active_tab.right() <= l.panel.right());
        // Inactive tabs sit on the same line.
        for other in RibbonTab::ALL.into_iter().filter(|o| *o != tab) {
            assert_eq!(
                node_rect(&h, Role::Tab, other.name()).bottom(),
                l.panel.top()
            );
        }
    }
}

#[test]
fn every_pinned_action_of_the_files_create_and_edit_groups_is_a_big_button() {
    for width in WIDTHS {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = import_square(&s);
        select_all(&s, &[a]);
        let h = rig(&dir, s, width);
        let l = layout(&h);
        let mut seen = 0;
        for t in tools::TOOLS
            .iter()
            .filter(|t| matches!(t.group, GroupId::Files | GroupId::Create | GroupId::Edit))
        {
            let found: Vec<Rect> = h
                .query_all_by_role(Role::Button)
                .filter(|n| n.accesskit_node().label().as_deref() == Some(&t.button_name()))
                .map(|n| n.rect())
                .collect();
            for r in found {
                seen += 1;
                assert_eq!(r.height(), BIG_HEIGHT, "{width}: {}", t.id);
                assert_eq!(
                    r.top(),
                    l.tools.top(),
                    "{width}: {} is not at the top",
                    t.id
                );
            }
        }
        // At 900 pt groups may be tiles; at 1400 pt and wider every pin
        // shows: Import, Trace and Reload, Text, Handwriting, the Shapes chevron, Test
        // pattern and the Bridge split button (its two parts), and the
        // five Edit pins.
        if width >= 1400.0 {
            assert_eq!(seen, 14, "{width}");
        }
    }
}

#[test]
fn the_switches_are_compact_and_inside_their_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    select_all(&s, &[a, b]);
    // Every pin: the Transform group is at its widest.
    s.lock()
        .unwrap()
        .update_prefs(|p| p.ribbon_pins = RIBBON_PIN_IDS.iter().map(|s| s.to_string()).collect())
        .unwrap();
    for width in [1920.0, 2400.0] {
        let mut h = rig(&dir, s.clone(), width);
        show_tab(&mut h, RibbonTab::Layout);
        let l = layout(&h);
        let group = node_rect(&h, Role::Button, "Transform");
        let each = node_rect(&h, Role::CheckBox, "Each object");
        assert_eq!(each.height(), COMPACT_HEIGHT);
        assert!(
            each.left() >= group.left() && each.right() <= group.right(),
            "{width}: Each object {each:?} is outside its group {group:?}"
        );
        // Centred in the row of pins.
        let pins_mid = l.tools.top() + BIG_HEIGHT / 2.0;
        assert!(
            (each.center().y - pins_mid).abs() <= 0.5,
            "{width}: {each:?}"
        );
        let keep = node_rect(&h, Role::CheckBox, "Keep aspect");
        // Both are icon toggles, even with all the room in the world.
        assert!(each.width() < 24.0, "{width}: {each:?}");
        assert!(keep.width() < 24.0, "{width}: {keep:?}");
    }
}

#[test]
fn the_painted_active_tab_opens_into_the_panel() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = rig(&dir, s, 1400.0);
    for tab in RibbonTab::ALL {
        show_tab(&mut h, tab);
        let t = app(&h).tokens;
        let tab_rect = node_rect(&h, Role::Tab, tab.name());
        let shapes = painted(&h);
        let panel_fills: Vec<Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.fill == t.panel => Some(r.rect),
                _ => None,
            })
            .collect();
        // The ribbon panel: a panel-coloured fill that starts under the tabs.
        assert!(
            panel_fills
                .iter()
                .any(|r| r.top() == tab_rect.bottom() && r.width() > 600.0),
            "{tab:?}: no panel fill under the tab row: {panel_fills:?}"
        );
        // The active tab: a panel-coloured fill over the tab that reaches
        // below the line where the panel starts.
        assert!(
            panel_fills.iter().any(|r| r.left() <= tab_rect.left() + 0.5
                && r.right() >= tab_rect.right() - 0.5
                && r.top() < tab_rect.bottom()
                && r.bottom() > tab_rect.bottom()),
            "{tab:?}: the active tab does not reach into the panel"
        );
        // No border line runs under the active tab: the folder opens there.
        let border_y = tab_rect.bottom() + 0.5;
        for s in &shapes {
            if let egui::Shape::LineSegment { points, stroke } = s
                && stroke.color == t.border
                && (points[0].y - border_y).abs() < 0.01
                && (points[1].y - border_y).abs() < 0.01
            {
                let (a, b) = (points[0].x.min(points[1].x), points[0].x.max(points[1].x));
                assert!(
                    b <= tab_rect.left() + 0.5 || a >= tab_rect.right() - 0.5,
                    "{tab:?}: a border line {a}..{b} runs under the tab {tab_rect:?}"
                );
            }
        }
    }
}

#[test]
fn the_position_and_size_group_has_three_columns_and_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select_all(&s, &[a]);
    for width in [900.0, 1400.0] {
        let mut h = rig(&dir, s.clone(), width);
        show_tab(&mut h, RibbonTab::Layout);
        let l = layout(&h);
        let x = node_rect(&h, Role::TextInput, "X (mm)");
        let y = node_rect(&h, Role::TextInput, "Y (mm)");
        let w = node_rect(&h, Role::TextInput, "Width (mm)");
        let hh = node_rect(&h, Role::TextInput, "Height (mm)");
        let pct = node_rect(&h, Role::TextInput, "Scale (%)");
        let angle = node_rect(&h, Role::TextInput, "Angle (degrees)");
        let keep = node_rect(&h, Role::CheckBox, "Keep aspect");
        // Column 1: X above Y, the fields lined up.
        assert!(x.bottom() <= y.top(), "{width}: {x:?} {y:?}");
        assert_eq!(x.left(), y.left(), "{width}");
        // Column 2, right of it: W above H.
        assert!(w.left() > x.right(), "{width}");
        assert!(w.bottom() <= hh.top(), "{width}: {w:?} {hh:?}");
        assert_eq!(w.left(), hh.left(), "{width}");
        // Column 3: % above the Angle, the fields lined up.
        assert!(pct.left() > w.right(), "{width}");
        assert!(pct.bottom() <= angle.top(), "{width}: {pct:?} {angle:?}");
        assert_eq!(angle.left(), pct.left(), "{width}");
        // The Keep aspect lock and its bracket: one toggle between X/Y and
        // the W/H labels, from W down to H, never over a field.
        let wl = h.get_by_label("W").rect();
        assert!(
            keep.left() >= x.right() && keep.right() <= wl.left(),
            "{width}: {keep:?}"
        );
        assert!(
            keep.top() <= w.center().y && keep.bottom() >= hh.center().y,
            "{width}: {keep:?}"
        );
        let middle = (w.center().y + hh.center().y) / 2.0;
        assert!((keep.center().y - middle).abs() < 1.0, "{width}: {keep:?}");
        assert!(keep.width() < 24.0, "{width}: an icon only, {keep:?}");
        // The labels line up too.
        let wl = h.get_by_label("W").rect();
        let hl = h.get_by_label("H").rect();
        assert_eq!(wl.left(), hl.left(), "{width}");
        let xl = h.get_by_label("X").rect();
        let yl = h.get_by_label("Y").rect();
        assert_eq!(xl.left(), yl.left(), "{width}");
        let pl = h.get_by_label("%").rect();
        let al = h.get_by_role_and_label(Role::Label, "Angle").rect();
        assert_eq!(pl.left(), al.left(), "{width}");
        // Everything inside the pins row, above the group's title.
        for r in [x, y, w, hh, pct, angle, keep] {
            assert!(
                r.top() >= l.tools.top() && r.bottom() <= l.tools.top() + BIG_HEIGHT,
                "{width}: {r:?} not in the pins row of {:?}",
                l.tools
            );
        }
    }
}

#[test]
fn small_pins_sit_in_the_middle_of_the_row_of_pins() {
    // One row (Arrange's Group pin, a new install) and two rows
    // (Transform's quarter turns and mirrors): both are centred like the
    // big buttons beside them.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    select_all(&s, &[a, b]);
    let h = rig(&dir, s, 1920.0);
    let l = layout(&h);
    let mid = l.tools.top() + BIG_HEIGHT / 2.0;
    let group = node_rect(&h, Role::Button, "Group");
    assert!((group.center().y - mid).abs() <= 1.0, "{group:?} vs {mid}");
    let top = node_rect(&h, Role::Button, "Rotate -90");
    let bottom = node_rect(&h, Role::Button, "Mirror horizontally");
    let block = (top.top() + bottom.bottom()) / 2.0;
    assert!((block - mid).abs() <= 1.0, "{top:?} {bottom:?} vs {mid}");
}

/// The text painted last frame inside `rect`.
fn texts_in(h: &AppHarness, rect: Rect) -> Vec<String> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if rect.contains(t.visual_bounding_rect().center()) => {
                Some(t.galley.text().to_string())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn tab_row_aligns_with_ribbon() {
    for width in WIDTHS {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = import_square(&s);
        select_all(&s, &[a]);
        let mut h = rig(&dir, s, width);
        for tab in RibbonTab::ALL {
            show_tab(&mut h, tab);
            let l = layout(&h);
            // The first tab's outline starts on the ribbon box's left edge:
            // the tab merges into the box, it is not indented.
            let tab_left = node_rect(&h, Role::Tab, RibbonTab::Layout.name()).left();
            assert!(
                (tab_left - l.panel.left()).abs() < 0.5,
                "{width} {tab:?}: the tab starts at {tab_left}, the box at {}",
                l.panel.left()
            );
            if tab == RibbonTab::Layout {
                assert!(
                    (l.active_tab.left() - l.panel.left()).abs() < 0.5,
                    "{width}: the painted tab {:?}, the box {:?}",
                    l.active_tab,
                    l.panel
                );
            }
        }
        // The Cut workspace has no tabs: its stage bar fills the box.
    }
}

#[test]
fn ribbon_is_lower_than_before() {
    // A regression guard at the measured height: the tab row and the
    // panel were 98 pt before the polish (Task 63c) and are 88 pt now.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    select_all(&s, &[a]);
    let mut h = rig(&dir, s, 1400.0);
    for tab in RibbonTab::ALL {
        show_tab(&mut h, tab);
        let l = layout(&h);
        let height = l.panel.bottom() - l.tab_row.top();
        assert!(height <= 88.0, "{tab:?}: the ribbon is {height} pt tall");
    }
}

#[test]
fn long_titles_have_short_ribbon_labels() {
    use flatcraft::ui::ribbon::{Hit, fuzzy_score, search};
    use flatcraft::ui::tools::Style;
    let big = || tools::TOOLS.iter().filter(|t| t.style == Style::Big);
    // The table: one or two short words on the ribbon, and typing what
    // the ribbon shows finds the action.
    for t in big() {
        let label = t.ribbon_label();
        // An empty label is an icon-only button; its card names it.
        if label.is_empty() {
            continue;
        }
        assert!(
            label.chars().count() <= 12,
            "{}: {label:?} is too long",
            t.id
        );
        assert!(fuzzy_score(label, &t.full_title()).is_some(), "{}", t.id);
        assert!(
            search(label, 1)
                .iter()
                .any(|h| matches!(h, Hit::Tool(x) if x.id == t.id)),
            "{}: searching {label:?} does not find it",
            t.id
        );
    }
    // No two labels in one group clash: none is another plus "...", or a
    // prefix of it ("Arrange..." beside "Arrange once" would be one).
    for a in big() {
        for b in big().filter(|b| b.group == a.group && b.id != a.id) {
            let (la, lb) = (a.ribbon_label(), b.ribbon_label());
            if la.is_empty() || lb.is_empty() {
                continue;
            }
            let bare = |l: &str| l.trim_end_matches("...").to_lowercase();
            let (x, y) = (bare(la), bare(lb));
            assert!(
                !y.starts_with(&x) && !x.ends_with(&y) && !y.ends_with(&x),
                "{la:?} and {lb:?} clash in {:?}",
                a.group
            );
        }
    }
    let label = |id| tools::by_id(id).unwrap().ribbon_label();
    assert_eq!(label("pattern.rectangular"), "Pattern");
    assert_eq!(label("pattern.circular"), "Circular");

    // On screen, with every action pinned and room for all: the ribbon
    // paints the short label, the card shows the full title.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    select_all(&s, &[a, b]);
    s.lock()
        .unwrap()
        .update_prefs(|p| p.ribbon_pins = RIBBON_PIN_IDS.iter().map(|s| s.to_string()).collect())
        .unwrap();
    let mut h = rig(&dir, s, 2600.0);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    for tab in RibbonTab::ALL {
        show_tab(&mut h, tab);
        let l = layout(&h);
        let texts = texts_in(&h, l.panel);
        for t in big().filter(|t| t.group.def().tab == tab) {
            // The Shapes split button paints the last shape's name, not
            // its title (tests/all/layout_tab.rs checks it).
            if matches!(t.act, tools::Act::Shapes | tools::Act::ShapesMenu) {
                continue;
            }
            let label = t.ribbon_label();
            // An empty label: icon only, nothing painted.
            assert!(
                label.is_empty() || texts.iter().any(|x| x == label),
                "{tab:?}: {label:?} in {texts:?}"
            );
            if label != t.short_title() {
                assert!(
                    !texts.iter().any(|x| x == t.short_title()),
                    "{tab:?}: the long title {:?} is painted",
                    t.short_title()
                );
            }
            // The hover card names the action in full.
            let at = node_rect(&h, Role::Button, &t.button_name()).center();
            h.hover_at(at);
            h.run_plan();
            h.run_plan();
            assert!(
                h.query_all_by_role(Role::Label).any(|n| n
                    .accesskit_node()
                    .value()
                    .is_some_and(|x| x.starts_with(&t.full_title()))),
                "{}: no card with {:?}",
                t.id,
                t.full_title()
            );
        }
    }
}

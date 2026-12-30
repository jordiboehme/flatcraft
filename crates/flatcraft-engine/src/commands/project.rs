//! Document and project file commands.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::document::{CutOptions, GroupId, Object, ObjectId, Source, StrokeMode};
use flatcraft_core::geometry::{CutPath, bounds};
use flatcraft_core::project::{self, ProjectError};
use flatcraft_core::test_pattern::TestPattern;
use flatcraft_device::MediaKind;
use kurbo::Rect;
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::limit_offset_in;
use super::sources::{project_dir, relink_for_save, restore_links};
use super::{NoParams, command, ids_json, point_arr, rect_json, used_area};
use crate::offset::links::Links;
use crate::session::{CommandError, DocState, Origin, Session};
use crate::shapes::Reset;

// ---------------------------------------------------------------- document.state

fn object_json(
    o: &Object,
    bounds: Option<Rect>,
    links: &Links,
    fonts: &flatcraft_import::text::library::FontLibrary,
    cut: Option<&crate::cutgeom::CutGeometry>,
    hands: &crate::handwriting::hands::Hands,
    names: &crate::handwriting::hands::Names,
) -> Value {
    let kind = match (&o.bridge, &o.text, &o.test_pattern, &o.offset, &o.source) {
        _ if o.basic_shape.is_some() => "basic_shape",
        _ if o.handwriting.is_some() => "handwriting",
        (Some(_), _, _, _, _) => "bridge",
        (None, Some(_), _, _, _) => "text",
        (None, None, Some(_), _, _) => "test_pattern",
        (None, None, None, Some(_), _) => "offset",
        (None, None, None, None, Source::Svg { .. }) => "svg",
        (None, None, None, None, Source::Raster { .. }) => "raster",
        (None, None, None, None, Source::Pdf { .. }) => "pdf",
        (None, None, None, None, Source::Dxf { .. }) => "dxf",
    };
    let t = &o.transform;
    let mut v = json!({
        "id": o.id.0,
        "name": o.name,
        "kind": kind,
        "visible": o.visible,
        "cut_enabled": o.cut_enabled,
        "bounds_mm": bounds.map(rect_json).unwrap_or(Value::Null),
        "transform": {
            "center_mm": point_arr(t.center_mm),
            "scale_x": t.scale_x,
            "scale_y": t.scale_y,
            "rotation_deg": t.rotation_deg,
            "mirror": t.mirror,
        },
        "cut": super::object::cut_json(&o.cut),
        "keep": o.keep.key(),
        "link": o.link.as_ref().map(|l| json!({ "path": l.path, "relative": l.relative })),
        "link_group": o.link_group.map(|g| g.0),
        "group": o.parent.map(|g| g.0),
        "step": o.step.0,
        "projection": o.projection.map(|p| p.source.0),
        "line_style": super::line_styles::mat_json(o, &o.line_style),
        "line_styles": super::line_styles::exceptions_json(o),
    });
    if let Some(b) = &o.bridge {
        let layer = cut.map(|c| c.bridges.as_deref());
        v["bridge"] = json!({
            "points_mm": crate::bridge::object::placed_points(o),
            "width_mm": b.width_mm,
            "auto": b.auto,
            "hosts": ids_json(&b.hosts),
            "spans_used": layer.map(|l| l.map_or(0, |l| l.spans_used(o.id))),
            "status": layer.map(|l| {
                let status = l.map_or(crate::bridge::Status::NoWaste, |l| l.status(o.id));
                super::bridge::status_key(status)
            }),
        });
    }
    if let Some(t) = &o.text {
        v["text"] = super::text::text_json(t, fonts);
    }
    if let Some(h) = &o.handwriting {
        v["handwriting"] = super::handwriting::handwriting_json(o, &names.of(h), hands);
    }
    if let Some(b) = &o.basic_shape {
        v["basic_shape"] = serde_json::to_value(b).unwrap_or(Value::Null);
    }
    if let Some(p) = &o.test_pattern {
        v["test_pattern"] = test_pattern_json(o, p);
    }
    if o.cut_alone {
        // Only while true: a test a one-off send cut, left out of the job.
        v["cut_alone"] = json!(true);
    }
    if let Some(f) = &o.offset {
        v["offset"] = json!({
            "sources": ids_json(&f.source_ids()),
            "distance_mm": f.distance_mm,
            "side": f.side.key(),
            "corners": f.corners.key(),
            "ends": f.ends_shown().key(),
            "fill_holes": f.fill_holes,
            "cut_original": f.cut_original,
            "vanished": f.basis.0.as_ref().is_some_and(|b| b.facts.vanished),
        });
    }
    if let Some(shapes) = &o.shapes {
        let index = crate::shapes::view::index_now(o);
        v["shapes"] = json!({
            "count": index.shapes.len(),
            "edited": shapes.edits.len(),
            "hidden": crate::shapes::apply::hidden_count(&index, &shapes.edits),
        });
    }
    if let Some(outlines) = links.by_source.get(&o.id) {
        v["outlines"] = ids_json(outlines);
        v["cut_by_outline"] = links.greyed.contains_key(&o.id).into();
    }
    v
}

/// The pattern of a test pattern object for `document.state`: its tests,
/// the side that was set, its page and the smallest page its tests allow.
fn test_pattern_json(o: &Object, p: &TestPattern) -> Value {
    let f = crate::patterns::frontier(&p.tests, &p.ladder);
    json!({
        "tests": p.tests,
        "size": p.size,
        "width_mm": o.frame.width(),
        "height_mm": o.frame.height(),
        "min_width_mm": f.min_width(),
        "min_height_mm": f.min_height(),
        "ladder": p.ladder,
    })
}

/// The groups of a document for `document.state`: each with its name,
/// parent, own angle, direct members and every object in it, an
/// Auto-arrange group with its frame and settings, and an Auto-copy group
/// with its own value.
fn groups_json(doc: &flatcraft_core::document::Document) -> Value {
    let tree = doc.tree();
    Value::Array(
        doc.groups
            .iter()
            .map(|g| {
                let mut v = json!({
                    "id": g.id.0,
                    "name": g.name,
                    "parent": g.parent.map(|p| p.0),
                    "rotation_deg": g.rotation_deg,
                    "members": ids_json(&tree.children(Some(g.id))),
                    "objects": ids_json(&tree.leaves_of(g.id)),
                });
                match &g.auto_arrange {
                    Some(a) if a.copies.is_some() => {
                        v["auto_copy"] = auto_copy_json(a, tree.children(Some(g.id)).len());
                    }
                    Some(a) => {
                        v["auto_arrange"] = auto_arrange_json(a);
                        super::auto_group::fit_json(a, &mut v["auto_arrange"]);
                    }
                    None => {}
                }
                v
            })
            .collect(),
    )
}

/// The Auto-arrange value of a group for `document.state`.
fn auto_arrange_json(a: &flatcraft_core::auto_arrange::AutoArrange) -> Value {
    json!({
        "frame": {
            "x": a.frame.x0,
            "y": a.frame.y0,
            "w": a.frame.width(),
            "h": a.frame.height(),
        },
        "layout": a.layout.key(),
        "across": a.across.key(),
        "down": a.down.key(),
        "spacing_mm": a.spacing_mm,
        "allow_turning": a.allow_turning,
        "around_others": a.around_others,
        "turned": ids_json(&a.turned),
        "overflow": ids_json(&a.overflow),
    })
}

/// The Auto-copy value of a group with `members` units for
/// `document.state`.
fn auto_copy_json(a: &flatcraft_core::auto_arrange::AutoArrange, members: usize) -> Value {
    let mut v = auto_arrange_json(a);
    v["source"] = json!(a.copies.map(|c| c.source.0));
    v["count"] = json!(a.copies.and_then(|c| c.count));
    v["filled_to_limit"] = json!(crate::auto_group::copies::filled_to_limit(a, members));
    v
}

/// The mat the document uses (see `effective_media`) and the warning when
/// it is not the document's own mat. Null when the plotter is unknown.
fn mat_json(s: &Session) -> (Value, Option<String>) {
    let job = &s.doc().document.job;
    let Ok(plotter) = s.plan_plotter() else {
        return (Value::Null, None);
    };
    let Ok((m, warning)) = super::effective_media(&plotter, job) else {
        return (Value::Null, None);
    };
    let shown = crate::prefs::resolved_mat_colour(m, &s.prefs, false);
    let mut mat = json!({
        "id": m.id,
        "name": m.name,
        "kind": match m.kind {
            MediaKind::Mat => "mat",
            MediaKind::Roll => "roll",
        },
        "width_mm": m.width_mm,
        "height_mm": m.height_mm,
        "grid": {
            "origin_x_mm": m.grid.origin_x_mm,
            "origin_y_mm": m.grid.origin_y_mm,
            "width_mm": m.grid.width_mm,
            "height_mm": m.grid.height_mm,
        },
        "calibrated": m.calibrated,
        "color": format!("#{:02X}{:02X}{:02X}", shown[0], shown[1], shown[2]),
        "custom_color": m.color.is_some(),
    });
    if m.is_roll() {
        let width = plotter
            .cutting_area_for(&m.id, job.roll_width_mm)
            .map_or(m.grid.width_mm, |a| a.width() + 2.0 * a.x0);
        mat["roll"] = json!({
            "width_mm": width,
            "max_width_mm": m.grid.width_mm,
            "longest_feed_mm": m.grid.height_mm,
            "start_at_origin": crate::start::state_json(s),
        });
    }
    (mat, warning)
}

fn run_state(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    let (mat, mat_warning) = mat_json(s);
    let used = used_area(s).ok();
    let area = used.map(rect_json).unwrap_or(Value::Null);
    let limit = super::cutting_area(s)
        .ok()
        .map(rect_json)
        .unwrap_or(Value::Null);
    let mut mat = mat;
    if let (Some(roll), Some(u)) = (mat.get_mut("roll"), used) {
        roll["used_length_mm"] = json!(match crate::start::on_roll_now(s) {
            Some(crate::start::OnRoll::Fits(start)) => start.used_mm(),
            _ => u.y1,
        });
    }
    let mw = super::knife_of(s);
    let bounds = s.doc_mut().placed_bounds_all(mw);
    let st = s.doc();
    let job = &st.document.job;
    let selection: Vec<_> = st.selection.iter().copied().collect();
    let links = crate::offset::links::links(&st.document);
    let fonts = s.fonts();
    let (hands, names) = (s.hands(), s.names(st.id()));
    // What the bridges hold, cut as the commands cut it: no usable
    // plotter or material is needed.
    let cut = st
        .document
        .objects
        .iter()
        .any(|o| o.bridge.is_some())
        .then(|| super::bridge::bridged_cut(&st.document, mw, st.cached_cut_geometry()));
    Ok(json!({
        "index": s.active,
        "documents": s.docs.len(),
        "doc_id": st.id(),
        "doc_ids": s.docs.iter().map(|d| d.id()).collect::<Vec<_>>(),
        "objects": st
            .document
            .objects
            .iter()
            .zip(bounds)
            .map(|(o, b)| object_json(o, b, &links, &fonts, cut.as_deref(), &hands, &names))
            .collect::<Vec<_>>(),
        "groups": groups_json(&st.document),
        "steps": super::steps::steps_json(s, &st.document),
        "selection": ids_json(&selection),
        "hands": super::handwriting::hands_json(&hands),
        "job": {
            "plotter_id": job.plotter_id,
            "material_id": job.primary().material_id,
            "media_id": job.media_id,
            "speed": job.primary().speed,
            "force": job.primary().force,
            "passes": job.primary().passes,
            "strategy": job.primary().strategy,
            "weed": super::profiles::weed_json(&job.primary().weed),
        },
        "mat": mat,
        "cutting_area_mm": area,
        "limit_area_mm": limit,
        "description": st.document.description,
        "notes": st.document.notes,
        "dirty": st.dirty,
        "path": st.path,
        "can_undo": st.undo.can_undo(),
        "can_redo": st.undo.can_redo(),
        "warnings": mat_warning.into_iter().collect::<Vec<_>>(),
        "clipboard": s.clipboard_info().map(|c| json!({ "count": c.count, "from_doc_id": c.from_doc_id })),
    }))
}

command!(
    DocumentState,
    id: "document.state",
    title: "Document state",
    mutates: false,
    params: NoParams,
    run: run_state,
    description: "Describes the active document. All lengths are mm; the origin is the 0,0 of the grid printed on the mat, x right, y down; rotation is degrees clockwise. Returns {index, documents, doc_id (stable id of the active document), doc_ids (stable ids of all open documents, in index order), objects: [{id, name, kind: svg|pdf|dxf|raster|test_pattern|offset|text|handwriting|bridge|basic_shape (pdf: one page of a PDF, read as a vector file; dxf: a DXF drawing, read as a vector file; offset: a linked outline, see object.offset; text: words set in a font, see object.text; handwriting: words written by hand as pen strokes, see object.handwriting; bridge: a strip that keeps the waste it crosses, see object.add_bridge; basic_shape: a line, rectangle, ellipse, polygon, star or heart made from its settings, see object.add_basic_shape), visible, cut_enabled (false: the object is skipped and not cut, see object.set_cut), cut_alone (only when true: a test pattern a job.send with ids cut on its own already, left out of the full job until job.put_back), bounds_mm: {x0,y0,x1,y1} of what is cut (the cut geometry per the cut options, stroke outlines included), transform: {center_mm: [x,y], scale_x, scale_y, rotation_deg, mirror}, cut: {mode: all_lines|object_outlines|merged_outline|visible_outline, strokes: auto|centre_line|outline, auto_threshold_mm (mm, or \"blade\": the minimum feature size of the plotter's blade)} (see object.set_cut_options), keep: pieces|stencil|both (what is kept after cutting, see object.set_keep), link: {path (last known absolute path of the imported file), relative (to the project file, or null)} or null when the object has no linked file, link_group (its linked copies, or null), group (the group it is in, or null), step (the id of the step it is in, see steps.list), projection (the id of the object it is a live copy of in another step, or null), line_style: {kind: cut|fold|tear_off|dashed|none, and its lengths: cut_mm and gap_mm (fold, tear_off), pattern_mm and offset_mm (dashed)} (how its lines are cut, see object.set_line_style), line_styles: [{shape: {shape, hole?}, style: {kind, ...}}] (the lines with a style of their own, named as object.shapes numbers them, see shape.set_line_style; empty when none), offset (only on a linked outline): {sources: [id] (the objects it follows), distance_mm, side: outside|inside|both, corners: round|sharp, ends: round|square|flat (of lines), fill_holes, cut_original (true: its sources are cut too), vanished (true: nothing is left of it, see object.offset)}, outlines (only on an object that linked outlines follow): [id], cut_by_outline (with outlines: true while one of its outlines leaves it uncut, its cut_original being false), text (only on a text, see object.text): {text (the words), font: {family, style, postscript_name}, font_installed (true, false when the font is not on this computer: the text still cuts, moves and resizes, but its words and other settings cannot change; null while FlatCraft is still looking for the fonts on this computer), size_mm (the height of a capital letter), letter_spacing_mm, line_spacing, align: left|centre|right, draw: outline|centre_line, join_letters, trim_branches (\"auto\" or a percentage), missing_chars: [character] (the characters the font has no letter for), wide_letters (letters too bold for a centre line, drawn around their edge), single_line (true for a single-line pen font)}, handwriting (only on a handwriting, see object.handwriting): {hand: {id, name, here (false: it is not on this computer, so its lines stay as they are until you name another hand)} (whose handwriting it is, null when it is not known), lines: [text] (the words of each line), size_mm (the height of a capital letter as it is now, after a resize too), line_spacing (at 1 the lines are two letter heights apart), align: left|centre|right, neatness (0 wild to 1 neat), models: [name] (what wrote its lines: the name of the built-in model, or the id of a hand the person added), hard_to_read: [line] (the lines that may be hard to read, counted from 1)}, basic_shape (only on a basic shape, see object.add_basic_shape): {kind: line|rectangle|ellipse|polygon|star|heart, and its settings: length_mm (a line), width_mm and height_mm (every other kind), corner_radius_mm (a rectangle or polygon), sides (a polygon), points and depth (a star)} (its scale stays 1: a resize changes these settings), shapes (only on an object with shape edits): {count, edited, hidden} (how many shapes it has, how many shapes and holes have a change of their own, how many are hidden; object.shapes lists them), bridge (only on a bridge, see object.add_bridge): {points_mm: [[x, y]] (the points of its line on the mat), width_mm, auto (true while Auto bridges placed it, false once it was drawn or changed by hand), hosts: [id] (the objects it held when it was placed or last changed), spans_used (how many places it holds now: stretches of waste it crosses from kept material to kept material), status: holds|no_waste|both|visible_outline|test_pattern (holds: it holds at least one place; no_waste: it crosses no waste, so it does nothing; both: the objects under it keep both sides, so there is no waste to bridge; visible_outline: an object under it is in visible outline, which is not bridged yet; test_pattern: test patterns are never bridged; a hidden or skipped bridge is no_waste)} (spans_used and status are null only when the cut cannot be worked out); a bridge cuts nothing of its own, has no cut options or keep mode of its own, and its scale stays 1}], groups: [{id, name, parent (the group it is in, or null), rotation_deg (its own angle, 0 when made), members: [id] (objects and groups right in it), objects: [id] (every object in it, at any depth), auto_arrange (only on an Auto-arrange group, see group.auto_arrange): {frame: {x, y, w, h} (mm), layout: pack|grid, across: left|centre|right|spread, down: top|middle|bottom|spread, spacing_mm, allow_turning, around_others, turned: [id] (members the group turned by 90 degrees), overflow: [id] (members that do not fit: they wait under the frame and are not cut), fit: boxes|shapes (what Pack tight packs by), and with shapes fit_used: boxes|shapes, why_boxes (the reason, when the last arrange was by boxes), turned_180: [id] and turned_270: [id] (members turned by that)}, auto_copy (only on an Auto-copy group, instead of auto_arrange, see group.auto_copy): {frame: {x, y, w, h} (mm), source (the unit it copies: an object or a nested group), count (the set count of units, the source included, or null: as many as fit; the number it holds now is the length of members), filled_to_limit (true when as many as fit stopped at 500), layout, across, down, spacing_mm, allow_turning, around_others, turned: [id], overflow: [id] (copies that do not fit a set count: they wait under the frame and are not cut)}}] (see object.group; a group id works wherever object ids do), steps: [step] (the steps in cut order, as steps.list lists them), selection: [id] (objects; a selected group lists all its objects), hands: [{id, name, last (true for the one a new handwriting gets when none is named)}] (the hands that write by hand on this computer, see object.handwriting; only the person adds, renames or removes one), job: {plotter_id, material_id, media_id, speed, force, passes, strategy, weed: {box, margin_mm, per_object, lines, spacing_mm}} (the first step's; null overrides mean the material value), mat: {id, name, kind: mat|roll, width_mm, height_mm (physical), grid: {origin_x_mm, origin_y_mm, width_mm, height_mm}, calibrated, color: \"#RRGGBB\" (the mat's own colour, else the light theme default from Settings, white unless changed: the colour the previews draw), custom_color (true when the mat has a colour of its own, false when it follows the Settings default), and on a roll roll: {width_mm (the job's roll width, see job.set_roll_width), max_width_mm, used_length_mm (how much of the roll the job uses: with start_at_origin on, from the edge where the cut starts, else from the top edge to the end of cutting_area_mm), longest_feed_mm, start_at_origin: {on, distance_mm, default_mm, corner, moved_by_mm: {x, y}, true_distance_mm: {along, across}, why} (where the job is cut on the roll, see job.set_start_at_origin)}} (null when unknown; when the plotter no longer lists job.media_id, hidden or deleted, this is the plotter's first mat, which jobs then use too), cutting_area_mm: {x0,y0,x1,y1} (the grid, minus a 5 mm safety margin while the mat is not calibrated; objects must stay inside it, but not on a roll while start_at_origin is on: then only the size of the whole job counts; on a roll the part the design uses: the roll width by the lowest object plus 10 mm, at least 50 mm), limit_area_mm: {x0,y0,x1,y1} (how far the cutting area may grow: on a roll the roll width by the longest feed; on a mat the same as cutting_area_mm), description (one line, empty when none), notes (the person's project notes, empty when none; see document.notes), dirty, path, can_undo, can_redo, warnings: [text] (for example a mat that is no longer available), clipboard: {count (objects), from_doc_id (the document they were copied or cut from, which may be closed by now)} or null when nothing was copied or cut yet; see object.copy}.",
);

// ---------------------------------------------------------------- document.new / switch / close

fn run_new(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    let st = s.new_doc_state();
    s.docs.push(st);
    s.active = s.docs.len() - 1;
    Ok(json!({ "index": s.active, "documents": s.docs.len() }))
}

command!(
    DocumentNew,
    id: "document.new",
    title: "New document",
    mutates: false,
    session: true,
    params: NoParams,
    run: run_new,
    description: "Opens a new empty document with the default plotter, material and the 12x12 inch mat, and makes it the active document. Returns {index, documents}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IndexParams {
    /// Index of the open document, starting at 0 (see document.state). Give index or doc_id.
    pub index: Option<usize>,
    /// Stable id of the open document (see document.state). Give index or doc_id.
    pub doc_id: Option<u64>,
}

fn check_index(s: &Session, index: usize) -> Result<(), CommandError> {
    if index < s.docs.len() {
        Ok(())
    } else {
        Err(CommandError::NotFound(format!(
            "no open document with index {index}; there are {}",
            s.docs.len()
        )))
    }
}

/// The index of the document an index or a stable id names. Exactly one
/// of the two must be given.
fn target(s: &Session, index: Option<usize>, doc_id: Option<u64>) -> Result<usize, CommandError> {
    match (index, doc_id) {
        (Some(index), None) => check_index(s, index).map(|()| index),
        (None, Some(id)) => s.doc_index(id),
        _ => Err(CommandError::InvalidParams(
            "give exactly one of index and doc_id".into(),
        )),
    }
}

fn run_switch(s: &mut Session, p: IndexParams, _: Origin) -> Result<Value, CommandError> {
    s.active = target(s, p.index, p.doc_id)?;
    Ok(json!({ "index": s.active, "documents": s.docs.len() }))
}

command!(
    DocumentSwitch,
    id: "document.switch",
    title: "Switch document",
    mutates: false,
    session: true,
    params: IndexParams,
    run: run_switch,
    description: "Makes an open document the active one, named by index (starting at 0) or by its stable doc_id; give exactly one. Commands work on the active document. Returns {index, documents}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloseParams {
    /// Index of the open document, starting at 0. Give index or doc_id.
    pub index: Option<usize>,
    /// Stable id of the open document (see document.state). Give index or doc_id.
    pub doc_id: Option<u64>,
    /// Close even if the document has unsaved changes (default false).
    #[serde(default)]
    pub discard_changes: bool,
}

fn run_close(s: &mut Session, p: CloseParams, _: Origin) -> Result<Value, CommandError> {
    let index = target(s, p.index, p.doc_id)?;
    if s.docs[index].dirty && !p.discard_changes {
        return Err(CommandError::Refused(format!(
            "document {index} has unsaved changes. Save it with project.save, or pass discard_changes: true"
        )));
    }
    s.docs.remove(index);
    if s.docs.is_empty() {
        let st = s.new_doc_state();
        s.docs.push(st);
    }
    if index < s.active || s.active >= s.docs.len() {
        s.active = s.active.saturating_sub(1);
    }
    Ok(json!({ "index": s.active, "documents": s.docs.len() }))
}

command!(
    DocumentClose,
    id: "document.close",
    title: "Close document",
    mutates: false,
    session: true,
    params: CloseParams,
    run: run_close,
    description: "Closes an open document, named by index (starting at 0) or by its stable doc_id; give exactly one. A document with unsaved changes is only closed with discard_changes: true. Closing the last document opens a new empty one. Returns {index (the active document), documents}.",
);

// ---------------------------------------------------------------- project.save / open

/// Removes `.` and resolves `..` without touching the file system.
pub(crate) fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// The path with symlinks resolved as far as the file system allows: a link
/// at the path itself is followed even when it dangles, because a save
/// writes through it (`fsio::write_atomic`); then the longest part that
/// exists is resolved and the rest is appended. Lenient: what cannot be
/// resolved stays lexical. Only for the config dir itself; paths an agent
/// writes to go through [`resolve_strict`].
pub(crate) fn resolved(path: &Path) -> PathBuf {
    let linked = flatcraft_device::fsio::resolve_links(path).unwrap_or_else(|_| path.to_path_buf());
    let mut base = linked.as_path();
    let mut tail = Vec::new();
    loop {
        if let Ok(mut p) = base.canonicalize() {
            p.extend(tail.iter().rev());
            return p;
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                base = parent;
            }
            _ => return lexical(&linked),
        }
    }
}

/// The path with the links at it followed and the folders above resolved
/// by the file system. The part that does not exist yet must be plain
/// names, at most `missing` of them: a `..` after a folder that does not
/// exist, or a link loop, is an error, never a lexical guess (which could
/// walk through a linked folder somewhere else).
pub(crate) fn resolve_strict(path: &Path, missing: usize) -> std::io::Result<PathBuf> {
    resolve_strict_linked(&flatcraft_device::fsio::resolve_links(path)?, missing)
}

fn resolve_strict_linked(linked: &Path, missing: usize) -> std::io::Result<PathBuf> {
    let mut base = linked;
    let mut tail = Vec::new();
    loop {
        match base.canonicalize() {
            Ok(mut p) => {
                p.extend(tail.iter().rev());
                return Ok(p);
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            Err(_) => {}
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) if tail.len() < missing => {
                tail.push(name);
                base = parent;
            }
            (Some(_), Some(_)) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "the folder does not exist",
                ));
            }
            _ => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "the path cannot be resolved (a '..' after a folder that does not exist)",
                ));
            }
        }
    }
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// True if the resolved `target` or the `given` path (both absolute) lies
/// in the config dir.
pub(crate) fn in_config(target: &Path, given: &Path, config_dir: &Path) -> bool {
    let cfg = absolute(config_dir);
    target.starts_with(resolved(&cfg)) || lexical(given).starts_with(lexical(&cfg))
}

/// The file a command writes, checked: its folder opened once (see
/// [`fsio::Dir`]) and the file name in it. Every write goes through the
/// folder's handle and never follows links again, so neither a link
/// planted at the name nor a folder on the path swapped for a link after
/// the check can redirect it.
#[derive(Debug)]
pub(crate) struct CheckedTarget {
    dir: flatcraft_device::fsio::Dir,
    name: std::ffi::OsString,
    /// The resolved file, as it was checked.
    path: PathBuf,
}

impl CheckedTarget {
    /// The resolved file, as it was checked.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Writes `bytes` crash-safely to the checked file.
    pub(crate) fn write(&self, bytes: &[u8]) -> std::io::Result<()> {
        self.dir.write_atomic(&self.name, bytes)
    }
}

/// The file a command's write to `path` replaces, resolved once (links at
/// the path followed, folders resolved by the file system; its folder must
/// exist), opened (the folder, see [`CheckedTarget`]) and checked against
/// the agent limit. The command writes through the returned handle, so a
/// change of the path after the check cannot redirect the write.
pub(crate) fn write_target(
    path: &Path,
    config_dir: &Path,
    origin: Origin,
) -> Result<CheckedTarget, CommandError> {
    let given = absolute(path);
    let refused = || {
        // No path: it would show the account name.
        CommandError::Refused("agents may not write into the FlatCraft config directory".into())
    };
    let failed =
        |e: std::io::Error| CommandError::Failed(format!("cannot write {}: {e}", path.display()));
    let target = match resolve_strict(&given, 1) {
        Ok(target) => target,
        // Never written, but an agent aiming at the config dir hears why.
        Err(_) if origin == Origin::Agent && in_config(&resolved(&given), &given, config_dir) => {
            return Err(refused());
        }
        Err(e) => return Err(failed(e)),
    };
    if origin == Origin::Agent && in_config(&target, &given, config_dir) {
        return Err(refused());
    }
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(failed(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the path has no file name",
        )));
    };
    #[cfg(test)]
    tests::between_check_and_open();
    // Opened along the checked path without following links: the handle is
    // the folder that was checked, or the open fails.
    let dir = flatcraft_device::fsio::Dir::open(folder).map_err(failed)?;
    let checked = CheckedTarget {
        dir,
        name: name.to_os_string(),
        path: target.clone(),
    };
    #[cfg(test)]
    tests::between_check_and_write();
    Ok(checked)
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveParams {
    /// File to write, usually ending in .flatcraft. Default: the path the document was opened from or last saved to.
    pub path: Option<PathBuf>,
    /// Stable id of the open document to save (see document.state). Default: the active document.
    pub doc_id: Option<u64>,
}

fn run_save(s: &mut Session, p: SaveParams, origin: Origin) -> Result<Value, CommandError> {
    // The session lock is held: never wait for the gate here, an unlocked
    // save that holds it needs the lock to finish.
    let gate = s.save_gate();
    let _turn = match gate.try_lock() {
        Ok(turn) => turn,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            return Err(CommandError::Refused(
                "another save is still being written. Try again in a moment.".into(),
            ));
        }
    };
    let job = begin_save(s, p, origin)?;
    let written = job.write();
    finish_save(s, job, written)
}

/// A save in three steps, so the slow middle (drawing the thumbnail,
/// packing and writing the archive) can run without the session lock:
/// [`begin_save`] under the lock, [`SaveJob::write`] without it,
/// [`finish_save`] under it again. [`save_unlocked`] does all three.
#[derive(Debug)]
pub struct SaveJob {
    doc_id: u64,
    path: PathBuf,
    target: CheckedTarget,
    /// The document as it is saved (shapes and sources are shared `Arc`s),
    /// with the names the hands have now.
    document: flatcraft_core::document::Document,
    plotter: Option<flatcraft_device::PlotterProfile>,
    /// The light theme's default mat colour (preferences), for the thumbnail.
    mat_light: [u8; 3],
    /// The document's revision when the save began.
    revision: u64,
    /// The document's revision before the links were moved for the save:
    /// [`crate::session::DocState::saved_from`] once it is written.
    from_revision: u64,
    /// The links before `relink_for_save`, to put back if the save fails.
    previous: Vec<(
        flatcraft_core::document::ObjectId,
        Option<flatcraft_core::document::SourceLink>,
    )>,
    hook: Option<crate::session::SaveWriteHook>,
    /// The document's cached cut geometry, to draw the thumbnail from.
    cut_seed: Option<std::sync::Arc<crate::cutgeom::CutGeometry>>,
    /// The profiles' revision when the save began.
    profiles_revision: u64,
    /// The material data's revision when the save began.
    materials_revision: u64,
    /// The cut geometry the thumbnail was drawn from, given to the
    /// document's cache when it was built here (see [`finish_save`]).
    built_cut: std::sync::OnceLock<std::sync::Arc<crate::cutgeom::CutGeometry>>,
    /// The new file reserved for this save, if any: kept once written,
    /// removed when the save fails.
    pub(crate) reserved: Option<crate::save_offer::Reserved>,
}

/// The first step of a save: checks the target, refreshes the paths of
/// linked files for the new place of the project and takes a snapshot.
pub fn begin_save(s: &mut Session, p: SaveParams, origin: Origin) -> Result<SaveJob, CommandError> {
    s.settle_moves();
    let index = match p.doc_id {
        Some(id) => s.doc_index(id)?,
        None => s.active,
    };
    let path = p
        .path
        .or_else(|| s.docs[index].path.clone())
        .ok_or_else(|| {
            CommandError::InvalidParams(
                "no path: this document was never saved, so give a path".into(),
            )
        })?;
    let target = write_target(&path, &s.config_dir, origin)?;
    // Another window may have given a hand another name just now.
    s.refresh_prefs_now();
    let names = s.names(s.docs[index].id());
    let plotter = s
        .profiles
        .plotter(&s.docs[index].document.job.plotter_id)
        .ok();
    // Linked files: refresh their paths for the new place of the project.
    // Only metadata, so it is not an undo step; a failed save puts it back.
    let hook = s.save_write_hook.clone();
    let profiles_revision = s.profiles.revision();
    let materials_revision = s.materials.revision;
    let st = &mut s.docs[index];
    let from_revision = st.revision();
    let previous = relink_for_save(&mut st.document, st.path.as_deref(), &path);
    if !previous.is_empty() {
        st.touch();
    }
    // The snapshot is the new reference: a nudge while it is written is a
    // step of its own and never gives back the old dirty flag.
    st.end_burst();
    let revision = st.revision();
    let mut document = st.document.clone();
    names.put_into(&mut document);
    Ok(SaveJob {
        doc_id: st.id(),
        path,
        target,
        document,
        plotter,
        mat_light: s.prefs.mat_color_light,
        revision,
        from_revision,
        previous,
        hook,
        cut_seed: st.cached_cut_geometry(),
        profiles_revision,
        materials_revision,
        built_cut: std::sync::OnceLock::new(),
        reserved: None,
    })
}

impl SaveJob {
    /// The slow step, without the session lock: draws the thumbnail and
    /// writes the archive crash-safely.
    pub fn write(&self) -> Result<(), CommandError> {
        let thumbnail = self.plotter.as_ref().and_then(|plotter| {
            let cut = self.built_cut.get_or_init(|| {
                crate::preview::document_cut_geometry(
                    plotter,
                    &self.document,
                    self.cut_seed.as_ref(),
                )
            });
            crate::preview::render_document_png_cut(
                plotter,
                &self.document,
                cut,
                project::THUMBNAIL_PX,
                self.mat_light,
            )
            .ok()
        });
        if let Some(hook) = &self.hook {
            (hook.0)(self.target.path());
        }
        let bytes = project::to_archive(&self.document, thumbnail.as_deref())
            .and_then(|a| a.to_bytes())
            .map_err(|e| CommandError::Failed(e.to_string()))?;
        self.target
            .write(&bytes)
            .map_err(|e| CommandError::Failed(project::ProjectError::from(e).to_string()))
    }
}

/// The last step of a save: the document gets its path and, if nothing
/// changed it while it was written, is no longer dirty. A failed write
/// puts the old links back (unless the document changed meanwhile).
pub fn finish_save(
    s: &mut Session,
    job: SaveJob,
    written: Result<(), CommandError>,
) -> Result<Value, CommandError> {
    let mut job = job;
    // Written: the reserved file is the project now. Else it goes when
    // `job` is dropped.
    if written.is_ok()
        && let Some(reserved) = job.reserved.take()
    {
        reserved.keep();
    }
    let st = s.docs.iter_mut().find(|d| d.id() == job.doc_id);
    let unchanged = st.as_ref().is_some_and(|d| d.revision() == job.revision);
    if let Err(e) = written {
        if let Some(st) = st
            && unchanged
        {
            let relinked = !job.previous.is_empty();
            restore_links(&mut st.document, job.previous);
            if relinked {
                // Views keyed on the revision show the old links again.
                st.touch();
            }
        }
        return Err(e);
    }
    if let Some(st) = st {
        st.path = Some(job.path.clone());
        // Changed while it was written: the file holds the older state.
        st.dirty = !unchanged;
        st.saved_from = unchanged.then_some(job.from_revision);
        // The cut geometry the thumbnail built goes into the cache, so the
        // next preview or job does not cut it again. Only while the
        // document, the profiles and the material data are as they were.
        if let (Some(cut), Some(plotter)) = (job.built_cut.get(), job.plotter.as_ref())
            && unchanged
            && s.profiles.revision() == job.profiles_revision
            && s.materials.revision == job.materials_revision
            && !job
                .cut_seed
                .as_ref()
                .is_some_and(|seed| std::sync::Arc::ptr_eq(seed, cut))
        {
            let key = crate::session::CacheKey {
                doc_revision: job.revision,
                profiles_revision: job.profiles_revision,
                materials_revision: job.materials_revision,
                plotter_id: plotter.id.clone(),
                material_id: job.document.job.primary().material_id.clone(),
                tol: plotter.flatten_tolerance_mm,
                min_width_mm: crate::report::min_width_mm(plotter.limit_offset_mm()),
            };
            if let Some(st) = s.docs.iter().find(|d| d.id() == job.doc_id) {
                st.store_cut_geometry(key, cut.clone());
            }
        }
    }
    Ok(json!({ "path": job.path }))
}

/// `project.save` with the slow part outside the lock: an agent's or the
/// window's save does not hold up the other while the thumbnail is drawn
/// and the file written. `params` as for `project.save`.
pub fn save_unlocked(
    session: &std::sync::Mutex<Session>,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    let p: SaveParams =
        serde_json::from_value(params).map_err(|e| CommandError::InvalidParams(e.to_string()))?;
    let mut p = Some(p);
    save_with(session, &mut |s| {
        if origin == Origin::Agent {
            s.mark_agent_activity();
        }
        begin_save(s, p.take().expect("runs once"), origin)
    })
}

/// A save with the slow part outside the lock, begun by `begin` (which
/// runs once, under the session lock, and usually ends in [`begin_save`]):
/// one save at a time (the save gate), then `begin` under the lock, the
/// write without it and [`finish_save`] under it again. A panic in any
/// step is a plain error and puts the session back as it was before
/// that step.
pub fn save_with(
    session: &std::sync::Mutex<Session>,
    begin: &mut dyn FnMut(&mut Session) -> Result<SaveJob, CommandError>,
) -> Result<Value, CommandError> {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let lock = || session.lock().unwrap_or_else(|e| e.into_inner());
    // One save at a time, taken before the session lock and never while
    // holding it; other commands go on while the file is written.
    let gate = lock().save_gate();
    let _turn = gate.lock().unwrap_or_else(|e| e.into_inner());
    // A panic in any step is a plain error, never a dead window or server:
    // the session goes back to how it was before that step.
    let caught =
        |s: &mut Session, step: &mut dyn FnMut(&mut Session) -> Result<Value, CommandError>| {
            let snapshot = s.snapshot();
            match catch_unwind(AssertUnwindSafe(|| step(s))) {
                Ok(r) => r,
                Err(_) => {
                    s.roll_back(snapshot);
                    Err(crate::session::internal_error("project.save"))
                }
            }
        };
    let mut job = None;
    {
        let mut s = lock();
        s.refresh_prefs(std::time::Instant::now());
        let begun = caught(&mut s, &mut |s| {
            job = Some(begin(s)?);
            Ok(Value::Null)
        });
        begun?;
    }
    let job = job.expect("begun");
    let written = catch_unwind(AssertUnwindSafe(|| job.write()))
        .unwrap_or_else(|_| Err(crate::session::internal_error("project.save")));
    let mut s = lock();
    let mut job = Some(job);
    let mut written = Some(written);
    caught(&mut s, &mut |s| {
        finish_save(
            s,
            job.take().expect("runs once"),
            written.take().expect("runs once"),
        )
    })
}

/// The picture a project file carries (`thumbnail.png`): the canvas view
/// of the mat with its objects, drawn by the same renderer as
/// `document.preview`. `None` when it cannot be drawn (an unknown plotter):
/// the project is still saved, without a picture.
pub fn thumbnail_png(
    profiles: &flatcraft_device::ProfileStore,
    doc: &flatcraft_core::document::Document,
    mat_light: [u8; 3],
) -> Option<Vec<u8>> {
    let plotter = profiles.plotter(&doc.job.plotter_id).ok()?;
    crate::preview::render_document_png(&plotter, doc, project::THUMBNAIL_PX, mat_light).ok()
}

command!(
    ProjectSave,
    id: "project.save",
    title: "Save project",
    mutates: false,
    session: true,
    params: SaveParams,
    run: run_save,
    description: "Saves an open document (the active one, or the one with doc_id) as a project file: a zip archive with project.json (the readable project), the original imported files under sources/ and thumbnail.png (a 512 px picture of the mat). Without path it uses the document's current path; a document that was never saved needs a path. Linked files (see object.reload) keep pointing at the same files; their paths relative to the project file are updated. Agents may not write inside the FlatCraft config directory. Returns {path}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenParams {
    /// Project file to open.
    pub path: PathBuf,
}

/// Saved and rebuilt local bounds further apart than this, mm, on any
/// side, mean the source draws differently here.
const BOUNDS_CHANGED_MM: f64 = 0.01;

fn bounds_differ(a: Rect, b: Rect) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)]
        .iter()
        .any(|(p, q)| (p - q).abs() > BOUNDS_CHANGED_MM)
}

fn run_open(s: &mut Session, p: OpenParams, _: Origin) -> Result<Value, CommandError> {
    let (document, notes) = load_open(&s.profiles, &p.path)?;
    Ok(install_open(s, Some(p.path), document, notes))
}

/// The slow part of `project.open`, which needs no session: reads the
/// file and rebuilds its shapes (an SVG import or a trace per source)
/// with the limit offset of the document's plotter in `profiles`.
/// Returns the document, ready to open, and what to say about it.
pub(crate) fn load_open(
    profiles: &flatcraft_device::ProfileStore,
    path: &Path,
) -> Result<(flatcraft_core::document::Document, LoadNotes), CommandError> {
    let (mut document, unlinked) = project::load_report(path).map_err(|e| match e {
        ProjectError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            CommandError::NotFound(format!("file {}", path.display()))
        }
        // Say which file: the person may have several open.
        other => CommandError::Failed(format!(
            "cannot open {}: {other}",
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned()
            )
        )),
    })?;
    let blade = limit_offset_in(profiles, &document.job.plotter_id);
    let notes = rebuild_loaded(&mut document, &unlinked, blade, &path.display().to_string())?;
    // A relative path in a project file is relative to that file.
    let anchor = project_dir(Some(path));
    for link in document.objects.iter_mut().filter_map(|o| o.link.as_mut()) {
        link.anchor_dir = anchor.clone();
    }
    Ok((document, notes))
}

/// The quick part of `project.open`: the loaded document becomes the
/// active one. It replaces the active document only if that one is
/// pristine at this moment. A document from bytes ([`open_bytes`]) has
/// no path, and its result names none. Shape edits not found again are
/// listed under `shape_edits_reset`.
pub(crate) fn install_open(
    s: &mut Session,
    path: Option<PathBuf>,
    document: flatcraft_core::document::Document,
    notes: LoadNotes,
) -> Value {
    let objects = document.objects.len();
    let mut st = DocState::new(document);
    st.path = path.clone();
    if s.may_be_replaced() {
        *s.doc_mut() = st;
    } else {
        s.docs.push(st);
        s.active = s.docs.len() - 1;
    }
    let mut out = json!({
        "index": s.active,
        "objects": objects,
        "warnings": notes.warnings,
    });
    if let Some(path) = path {
        out["path"] = json!(path);
    }
    crate::shapes::rebuild::add_to_reply(&mut out, &notes.resets);
    out
}

/// Opens a project file's bytes that are not a file (a sample built into
/// the window) as a new untitled document, like `project.open` does with a
/// file: it replaces the active document only if that one is pristine.
/// The document has no path, so a save asks where to put it and the
/// bytes themselves are never written. `what` names it in errors. Not a
/// registry command: only the window offers samples. Returns {index,
/// objects, warnings} like `project.open`.
pub fn open_bytes(s: &mut Session, bytes: &[u8], what: &str) -> Result<Value, CommandError> {
    let (document, notes) = load_open_bytes(&s.profiles, bytes, what)?;
    Ok(install_open(s, None, document, notes))
}

/// The slow part of [`open_bytes`], which needs no session.
pub(crate) fn load_open_bytes(
    profiles: &flatcraft_device::ProfileStore,
    bytes: &[u8],
    what: &str,
) -> Result<(flatcraft_core::document::Document, LoadNotes), CommandError> {
    let (mut document, unlinked) =
        project::load_report_bytes(bytes).map_err(|e| CommandError::Failed(e.to_string()))?;
    let blade = limit_offset_in(profiles, &document.job.plotter_id);
    let notes = rebuild_loaded(&mut document, &unlinked, blade, what)?;
    Ok((document, notes))
}

/// Loads a project file and rebuilds its shapes without opening it, for
/// a picture of it (the Home page's thumbnails). Warnings are dropped.
pub fn load_rebuilt(
    profiles: &flatcraft_device::ProfileStore,
    path: &Path,
) -> Result<flatcraft_core::document::Document, CommandError> {
    let (document, unlinked) = project::load_report(path).map_err(|e| match e {
        ProjectError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            CommandError::NotFound(format!("file {}", path.display()))
        }
        other => CommandError::Failed(other.to_string()),
    })?;
    rebuilt(profiles, document, &unlinked, &path.display().to_string())
}

/// [`load_rebuilt`] for a project file's bytes. `what` names it in errors.
pub fn load_rebuilt_bytes(
    profiles: &flatcraft_device::ProfileStore,
    bytes: &[u8],
    what: &str,
) -> Result<flatcraft_core::document::Document, CommandError> {
    let (document, unlinked) =
        project::load_report_bytes(bytes).map_err(|e| CommandError::Failed(e.to_string()))?;
    rebuilt(profiles, document, &unlinked, what)
}

fn rebuilt(
    profiles: &flatcraft_device::ProfileStore,
    mut document: flatcraft_core::document::Document,
    unlinked: &[ObjectId],
    what: &str,
) -> Result<flatcraft_core::document::Document, CommandError> {
    let blade = profiles
        .plotter(&document.job.plotter_id)
        .map(|p| p.limit_offset_mm())
        .unwrap_or(0.25);
    rebuild_loaded(&mut document, unlinked, blade, what)?;
    Ok(document)
}

/// A damaged file: every group whose Auto-arrange or Auto-copy value
/// cannot be used (see `AutoArrange::is_valid`) becomes a plain group,
/// and a warning names it and its kind. Its members stay where they are.
fn plain_broken_auto_groups(
    document: &mut flatcraft_core::document::Document,
    warnings: &mut Vec<String>,
) {
    let mut broken = false;
    for g in &mut document.groups {
        if let Some(a) = g.auto_arrange.take_if(|a| !a.is_valid()) {
            broken = true;
            let kind = match crate::auto_group::Kind::of(&a) {
                crate::auto_group::Kind::Arrange => "Auto-arrange",
                crate::auto_group::Kind::Copy => "Auto-copy",
            };
            warnings.push(format!(
                "Group '{}' had broken {kind} settings and is a plain group now.",
                g.name
            ));
        }
    }
    if broken {
        // A plain group of one member dissolves.
        document.normalize_groups();
    }
}

/// Handwriting with shape changes, which only an edit of the file by hand
/// can make, becomes a plain drawing: what is seen stays, and the next
/// writing cannot mix with the changes.
fn plain_edited_handwriting(
    document: &mut flatcraft_core::document::Document,
    warnings: &mut Vec<String>,
) {
    let mut told: Vec<GroupId> = Vec::new();
    for o in &mut document.objects {
        if o.shapes.is_none() || o.handwriting.take().is_none() {
            continue;
        }
        if let Source::Svg { name, .. } = &mut o.source {
            *name = format!("{}.svg", o.name);
        }
        let first = o.link_group.is_none_or(|g| {
            let first = !told.contains(&g);
            told.push(g);
            first
        });
        if first {
            warnings.push(format!(
                "'{}' had both handwriting and shape changes, so it is now a plain drawing with those changes.",
                o.name
            ));
        }
    }
}

/// What [`rebuild_loaded`] says about a loaded document: the warnings
/// and the objects whose shape edits were not found again.
#[derive(Debug, Default)]
pub(crate) struct LoadNotes {
    pub warnings: Vec<String>,
    pub resets: Vec<(ObjectId, Reset)>,
}

/// Rebuilds the shapes of a loaded document from its embedded sources and
/// checks its placement. `unlinked` are the linked copies loading split
/// off; `what` names the project in errors. Shape edits are built on the
/// rebuilt base before linked outlines, as the end of every command does,
/// so the first command after an open has nothing left to build.
pub(crate) fn rebuild_loaded(
    document: &mut flatcraft_core::document::Document,
    unlinked: &[ObjectId],
    blade: f64,
    what: &str,
) -> Result<LoadNotes, CommandError> {
    // Many objects can be pages of one PDF.
    crate::memo::keep_pdf_open(|| rebuild_loaded_here(document, unlinked, blade, what))
}

fn rebuild_loaded_here(
    document: &mut flatcraft_core::document::Document,
    unlinked: &[ObjectId],
    blade: f64,
    what: &str,
) -> Result<LoadNotes, CommandError> {
    for o in &document.objects {
        if !o.transform.is_valid() {
            return Err(CommandError::Failed(format!(
                "cannot open {what}: the transform of '{}' is broken (its position, scale or rotation is not a usable number, or beyond 1 km). Fix or remove that object in the project file.",
                o.name
            )));
        }
        // A shape is built from its settings: broken ones cannot be.
        if let Some(Err(why)) = o.basic_shape.as_ref().map(|b| b.check()) {
            return Err(CommandError::Failed(format!(
                "cannot open {what}: the shape settings of '{}' are broken: {why} Fix or remove that object in the project file.",
                o.name
            )));
        }
    }
    let mut warnings: Vec<String> = unlinked
        .iter()
        .filter_map(|id| document.get(*id))
        .map(|o| project::unlinked_warning(&o.name))
        .collect();
    plain_broken_auto_groups(document, &mut warnings);
    // A linked outline is built from its sources after the loop; one that
    // cannot be is a plain shape from here on and rebuilt from its bytes.
    crate::offset::links::detach_broken_on_open(document, &mut warnings);
    keep_usable_edits(document, &mut warnings);
    plain_edited_handwriting(document, &mut warnings);
    drop_damaged_bridges(document, &mut warnings);
    // Linked copies share one source: it is rebuilt once per group, and the
    // members share the geometry `Arc`. The first member's shape edits are
    // built once too; the others take the result.
    let mut groups: Vec<(GroupId, Option<Shared>)> = Vec::new();
    let mut leads: Vec<Object> = Vec::new();
    let mut resets: Vec<(ObjectId, Reset)> = Vec::new();
    let mut bridge_leads: Vec<Object> = Vec::new();
    let mut shape_leads: Vec<Object> = Vec::new();
    for o in &mut document.objects {
        // A test pattern is always made from its own tests, never from a
        // group's geometry.
        let known = o
            .link_group
            .filter(|_| o.test_pattern.is_none())
            .and_then(|g| groups.iter().find(|(id, _)| *id == g).cloned());
        // Members after the first say nothing the first did not say.
        let first = known.is_none();
        if !o.cut.is_valid() {
            o.cut = CutOptions::default();
            if first {
                warnings.push(format!(
                    "{}: the cut options were broken and are back to the defaults",
                    o.name
                ));
            }
        }
        if let Some(t) = &o.text {
            // A text's paths are cut once along their middle, whatever the
            // file says, and a Centre line text along its lines. Its
            // geometry comes from its saved outlines below, never from its
            // font: nothing is shaped again on open.
            o.cut.strokes = StrokeMode::CentreLine;
            o.cut.auto_threshold_mm = None;
            if t.draw == flatcraft_core::text::Draw::CentreLine {
                o.cut.mode = flatcraft_core::document::CutMode::AllLines;
            }
        }
        if o.handwriting.is_some() {
            // Its strokes are drawn once, whatever the file says.
            o.cut.mode = flatcraft_core::document::CutMode::AllLines;
            o.cut.strokes = StrokeMode::CentreLine;
            o.cut.auto_threshold_mm = None;
        }
        if o.offset.is_some() {
            // Built from its sources below, never from its cache SVG.
            continue;
        }
        if let Some(shape) = &o.basic_shape {
            // A line is cut along itself, whatever the file says.
            if matches!(shape, flatcraft_core::basic_shape::BasicShape::Line { .. }) {
                o.cut.mode = flatcraft_core::document::CutMode::AllLines;
                o.cut.strokes = StrokeMode::CentreLine;
            }
            // Built from its settings, never from its cache SVG. Linked
            // copies take the first one's, so they stay linked.
            match o
                .link_group
                .and_then(|g| shape_leads.iter().find(|l| l.link_group == Some(g)))
            {
                Some(lead) => o.take_shared(lead),
                None => {
                    crate::basic_shape::build(o);
                    if o.link_group.is_some() {
                        shape_leads.push(o.clone());
                    }
                }
            }
            continue;
        }
        if o.bridge.is_some() {
            // Built from its points, never from its cache SVG, which holds
            // its band. Linked copies take the first one's, so they stay
            // linked.
            match o
                .link_group
                .and_then(|g| bridge_leads.iter().find(|l| l.link_group == Some(g)))
            {
                Some(lead) => o.take_shared(lead),
                None => {
                    crate::bridge::object::build(o);
                    if o.link_group.is_some() {
                        bridge_leads.push(o.clone());
                    }
                }
            }
            continue;
        }
        let rebuilt = match known {
            Some((_, shared)) => shared,
            None => {
                let shared = rebuild_shared(o, blade, &mut warnings);
                if let Some(g) = o.link_group {
                    groups.push((g, shared.clone()));
                }
                shared
            }
        };
        // What the file says, for the fonts check once the edits are built.
        let saved_bounds = o.local_bounds;
        let mut fonts_check = false;
        if let Some((geometry, local_bounds, frame)) = rebuilt {
            let saved = o.local_bounds != Rect::ZERO || o.frame != Rect::ZERO;
            let mut anchored = None;
            if saved && rect_is_sane(o.local_bounds) && rect_is_sane(o.frame) {
                // The saved bounds and frame are what the transform was
                // made against: keep the frame in place, as reload does.
                // Shape edits are in the local mm of their saved frame
                // (set by the first edit, maybe to the base's box), so the
                // base keeps that frame and its local mm.
                let frame = if o.shapes.is_some() { o.frame } else { frame };
                let mut a = o.clone();
                a.share_geometry_anchored(geometry.clone(), local_bounds, frame);
                let c = a.transform.center_mm;
                if c.x.is_finite() && c.y.is_finite() {
                    anchored = Some(a);
                }
            }
            match anchored {
                Some(a) => {
                    *o = a;
                    fonts_check = true;
                }
                None => {
                    if saved && first {
                        warnings.push(format!(
                            "{}: the saved position data is broken; the object is placed by its shapes, as in older projects",
                            o.name
                        ));
                    }
                    // A project from before the saved bounds: the
                    // transform was made against the rebuilt bounds.
                    o.geometry = geometry;
                    o.local_bounds = local_bounds;
                    o.frame = frame;
                }
            }
        }
        if o.shapes.is_some() {
            match o
                .link_group
                .and_then(|g| leads.iter().find(|l| l.link_group == Some(g)))
            {
                Some(lead) if !first => o.take_shared(lead),
                _ => {
                    if let Some(reset) = crate::shapes::rebuild(o) {
                        warnings.push(format!(
                            "'{}': {} shape changes no longer fit its shapes on this computer, so those shapes are back as imported.",
                            o.name, reset.reset
                        ));
                        resets.push((o.id, reset));
                    }
                    if o.link_group.is_some() {
                        leads.push(o.clone());
                    }
                }
            }
        }
        // Text in an SVG is set with the fonts of this computer; other
        // fonts give other shapes. A PDF's text arrives as outlines, so it
        // needs no fonts and is left out. A test pattern is made of paths only,
        // from its tests, and a text object's source holds its outlines as
        // paths, as handwriting holds its strokes. A member unlinked on load was edited by hand; its saved
        // bounds may belong to another source. The saved bounds are those
        // of the edited shapes.
        let svg = matches!(o.source, Source::Svg { .. })
            && o.test_pattern.is_none()
            && o.text.is_none()
            && o.handwriting.is_none();
        if fonts_check
            && first
            && svg
            && !unlinked.contains(&o.id)
            && saved_bounds != Rect::ZERO
            && bounds_differ(saved_bounds, o.local_bounds)
        {
            warnings.push(format!(
                "{} looks different on this computer (missing fonts?)",
                o.name
            ));
        }
    }
    // Members share their edits, so they lost the same ones.
    let mut resets: Vec<(ObjectId, Reset)> = resets
        .into_iter()
        .flat_map(|(id, reset)| crate::shapes::rebuild::for_members(document, id, reset))
        .collect();
    // Every source has its shapes now, wherever it is in the file.
    // Projections share their originals' shapes (an outline of a
    // projection is built from that), and once more after the outlines,
    // so a projection of an outline has its shape too: the first command
    // finds nothing to catch up with.
    resets.extend(crate::projection::follow(document).resets);
    crate::offset::links::rebuild_on_open(document);
    let after = crate::projection::follow(document);
    let changed = after.changed;
    resets.extend(after.resets);
    // A chain (an outline of a projection of an outline) catches up now.
    if changed {
        resets.extend(
            crate::projection::follow_chain(document, None, None)
                .0
                .resets,
        );
    }
    // What every bridge stands on now, so the first move carries it.
    let bridges: Vec<ObjectId> = document
        .objects
        .iter()
        .filter(|o| o.bridge.is_some())
        .map(|o| o.id)
        .collect();
    for id in bridges {
        crate::bridge::follow::record(document, id, None);
    }
    // Loading already unlinked members whose own fields differ, so the
    // members agree. Should the rebuild still leave one apart, it is
    // unlinked too and keeps its own design: open never overwrites it.
    for id in document.unlink_mismatched() {
        if let Some(o) = document.get(id) {
            warnings.push(project::unlinked_warning(&o.name));
        }
    }
    if let Some(o) = document.objects.iter().find(|o| !o.placement_is_valid()) {
        return Err(CommandError::Failed(format!(
            "cannot open {what}: '{}' is placed beyond 1 km. Fix or remove that object in the project file.",
            o.name
        )));
    }
    Ok(LoadNotes { warnings, resets })
}

/// Removes every bridge whose value is out of range (too few or too many
/// points, a point that is not a number, a width out of range): its
/// shapes cannot be made, and nothing is clamped. A warning names each.
fn drop_damaged_bridges(
    document: &mut flatcraft_core::document::Document,
    warnings: &mut Vec<String>,
) {
    let damaged: Vec<ObjectId> = document
        .objects
        .iter()
        .filter(|o| o.bridge.as_ref().is_some_and(|b| b.check().is_err()))
        .map(|o| o.id)
        .collect();
    if damaged.is_empty() {
        return;
    }
    for id in damaged {
        if let Some(o) = document.remove(id) {
            warnings.push(format!("'{}' was damaged and was removed.", o.name));
        }
    }
    document.normalize_groups();
}

/// Cuts every object's saved shape edits down to the ones it can use
/// ([`flatcraft_core::shapes::ShapeEdits::keep_usable`]); the shapes of
/// the others are back as imported, and a warning says so once per group
/// of linked copies. Nothing else about the object changes.
fn keep_usable_edits(
    document: &mut flatcraft_core::document::Document,
    warnings: &mut Vec<String>,
) {
    let mut told: Vec<GroupId> = Vec::new();
    for o in &mut document.objects {
        let Some(shapes) = o.shapes.as_mut() else {
            continue;
        };
        let dropped = shapes.keep_usable();
        if shapes.edits.is_empty() {
            o.shapes = None;
        }
        let first = match o.link_group {
            Some(g) if told.contains(&g) => false,
            Some(g) => {
                told.push(g);
                true
            }
            None => true,
        };
        if dropped > 0 && first {
            warnings.push(format!(
                "'{}': {dropped} saved shape changes could not be read, so those shapes are back as imported.",
                o.name
            ));
        }
    }
}

/// Geometry rebuilt from a source: the paths, their local bounds and the
/// page frame.
type Shared = (Arc<Vec<CutPath>>, Rect, Rect);

/// Rebuilds the geometry of `o` from its embedded source. A failure is a
/// warning and `None`: the object opens without shapes. A test pattern is
/// made again from its pattern, never from the saved bytes: its source
/// bytes are replaced by the pattern's SVG, and its cut mode, strokes,
/// threshold, scale, rotation, mirror and link group are set back to what
/// a pattern always is.
fn rebuild_shared(o: &mut Object, blade: f64, warnings: &mut Vec<String>) -> Option<Shared> {
    if let Some(p) = &o.test_pattern {
        let mut built = o.clone();
        crate::patterns::object::build(&mut built, p.clone());
        o.source = built.source;
        // What a pattern always is, whatever the file says. The caller
        // anchors the page with this transform.
        o.cut.mode = built.cut.mode;
        o.cut.strokes = built.cut.strokes;
        o.cut.auto_threshold_mm = built.cut.auto_threshold_mm;
        o.transform.scale_x = built.transform.scale_x;
        o.transform.scale_y = built.transform.scale_y;
        o.transform.rotation_deg = built.transform.rotation_deg;
        o.transform.mirror = built.transform.mirror;
        o.link_group = None;
        return Some((built.geometry, built.local_bounds, built.frame));
    }
    // `svg`: an SVG, whose import warnings are said again; `shape`: a
    // vector source (SVG, PDF or DXF), for the text of a failure.
    let (svg, shape, bytes) = match &o.source {
        Source::Svg { bytes, .. } => (true, true, bytes),
        Source::Pdf { bytes, .. } | Source::Dxf { bytes, .. } => (false, true, bytes),
        Source::Raster { bytes, .. } => (false, false, bytes),
    };
    // The same build as a reload: an SVG import, the page of a PDF, or a
    // trace with the stored settings.
    match super::sources::rebuild(&o.source, bytes, blade) {
        Ok(r) => {
            // SVG import warnings depend on this computer (fonts), so they
            // are said again. A PDF's or DXF's warnings and a
            // trace's warnings do not change between computers: the owner
            // saw them on import, and they would repeat on every open.
            if svg {
                for w in r.warnings {
                    warnings.push(format!("{}: {w}", o.name));
                }
            }
            let local_bounds = bounds(&r.paths).unwrap_or(Rect::ZERO);
            Some((r.paths, local_bounds, r.frame))
        }
        Err(e) => {
            let what = if shape {
                "cannot rebuild the shape"
            } else {
                "cannot trace the image"
            };
            warnings.push(format!("{}: {what}: {}", o.name, joined(&e.to_string())));
            None
        }
    }
}

/// A sentence joined after a colon: its first letter in lower case, unless
/// it starts an abbreviation like "DXF".
fn joined(text: &str) -> String {
    let mut chars = text.chars();
    if text.chars().nth(1).is_some_and(char::is_uppercase) {
        return text.to_string();
    }
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A saved `local_bounds` or `frame`: finite, ordered and within 1 km.
fn rect_is_sane(r: Rect) -> bool {
    [r.x0, r.y0, r.x1, r.y1]
        .iter()
        .all(|v| v.is_finite() && v.abs() <= flatcraft_core::transform::MAX_PLACEMENT_MM)
        && r.x0 <= r.x1
        && r.y0 <= r.y1
}

command!(
    ProjectOpen,
    id: "project.open",
    title: "Open project",
    mutates: false,
    session: true,
    params: OpenParams,
    run: run_open,
    description: "Opens a project file and makes it the active document. It replaces the active document only if that one is empty and untouched; otherwise it opens as an extra document. The cut shapes are rebuilt from the embedded sources, so a project opens even when the imported files are gone; use document.check_sources to see which linked files changed or are missing. Shape edits (see shape.move) are saved and built again on the rebuilt shapes; an edit that cannot be read, or whose shape is no longer found (other fonts can change text shapes), is dropped, its shape is back as imported and a warning says so. A group whose Auto-arrange or Auto-copy settings are broken (a frame that is too small or not usable, a spacing out of range, or a copy count of 0 or above 500) opens as a plain group, and a warning names it and its kind (\"Group '<name>' had broken Auto-arrange settings and is a plain group now.\", or Auto-copy for an Auto-copy group). Returns {index, path, objects (count), warnings: [text], shape_edits_reset: [{id, reset (edits reset), kept (edits kept)}] (only when an edit was reset; one entry per object, linked copies included)}.",
);

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::cutgeom::tests::CUT_BOUNDS_CALLS;
    use std::cell::RefCell;

    thread_local! {
        /// Runs once between the agent path check and the write.
        static BETWEEN: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
        /// Runs once between the agent path check and the folder open.
        static BEFORE_OPEN: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
    }

    /// Runs `f` once between the next path check and its folder open.
    #[cfg(unix)]
    pub(crate) fn set_before_open(f: impl FnOnce() + 'static) {
        BEFORE_OPEN.with(|b| *b.borrow_mut() = Some(Box::new(f)));
    }

    pub(crate) fn between_check_and_open() {
        if let Some(f) = BEFORE_OPEN.with(|b| b.borrow_mut().take()) {
            f();
        }
    }

    /// Runs `f` once between the next agent path check and its write.
    #[cfg(unix)]
    pub(crate) fn set_between(f: impl FnOnce() + 'static) {
        BETWEEN.with(|b| *b.borrow_mut() = Some(Box::new(f)));
    }

    pub(crate) fn between_check_and_write() {
        if let Some(f) = BETWEEN.with(|b| b.borrow_mut().take()) {
            f();
        }
    }

    /// A session on `config` (the tests that use it need symlinks).
    #[cfg(unix)]
    fn session(config: &Path) -> Session {
        let profiles = flatcraft_device::ProfileStore::load(config).unwrap();
        // A send never makes the folder: it is there.
        std::fs::create_dir_all(config.join("output")).unwrap();
        crate::machines::Machines::seeded(Some(config.join("output")))
            .save(config)
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        Session::new(profiles, prefs, false, config.to_path_buf())
    }

    /// A link loop at the file name still leaves the folder links above it
    /// resolved, so a linked folder into the config dir is seen.
    #[cfg(unix)]
    #[test]
    fn a_link_loop_below_a_linked_folder_is_inside() {
        let config = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let folder = elsewhere.path().join("folder");
        std::os::unix::fs::symlink(config.path(), &folder).unwrap();
        let looped = config.path().join("x");
        std::os::unix::fs::symlink(&looped, &looped).unwrap();
        let mut s = session(config.path());
        let e = s
            .execute(
                "project.save",
                json!({ "path": folder.join("x") }),
                Origin::Agent,
            )
            .unwrap_err();
        assert!(matches!(e, CommandError::Refused(_)), "{e}");
        assert!(std::fs::symlink_metadata(&looped).unwrap().is_symlink());
    }

    /// A link planted at the target after the check but before the write
    /// is not followed: the write goes to the file that was checked.
    #[cfg(unix)]
    #[test]
    fn a_link_planted_after_the_check_is_not_followed() {
        let config = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let prefs = config.path().join("preferences.toml");
        std::fs::write(&prefs, "theme = \"Light\"\n").unwrap();
        let mut s = session(config.path());
        for (id, file, params) in [
            ("project.save", "x.flatcraft", "path"),
            ("tools.test_patterns", "x.svg", "svg_path"),
        ] {
            let target = elsewhere.path().join(file);
            let (link_to, at) = (prefs.clone(), target.clone());
            BETWEEN.with(|b| {
                *b.borrow_mut() = Some(Box::new(move || {
                    std::os::unix::fs::symlink(link_to, at).unwrap();
                }));
            });
            let r = s.execute(id, json!({ params: target }), Origin::Agent);
            assert!(r.is_ok(), "{id}: {r:?}");
            assert_eq!(
                std::fs::read_to_string(&prefs).unwrap(),
                "theme = \"Light\"\n",
                "{id} wrote through the planted link"
            );
            assert!(
                !std::fs::symlink_metadata(&target)
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "{id}: the write replaced the link"
            );
        }
    }

    /// The config dir's names, sorted, to see that nothing was added.
    #[cfg(unix)]
    fn listing(d: &Path) -> Vec<std::ffi::OsString> {
        let mut names: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        names
    }

    /// A real folder on the resolved path that is moved away and replaced
    /// by a link to the config dir after the check does not redirect the
    /// write: it lands in the folder that was checked (now `moved`).
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_after_the_check_does_not_redirect_writes() {
        let config = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let mut s = session(config.path());
        s.execute(
            "object.import_svg",
            json!({ "svg": SVG, "name": "sq" }),
            Origin::User,
        )
        .unwrap();
        for (n, (id, file, params)) in [
            ("project.save", "x.flatcraft", json!({})),
            (
                "tools.test_patterns",
                "x.svg",
                json!({ "add_to_document": false }),
            ),
            (
                "document.export",
                "x.dxf",
                json!({ "format": "dxf", "scope": "all" }),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let before = listing(config.path());
            let real = elsewhere.path().join(format!("real{n}"));
            let moved = elsewhere.path().join(format!("moved{n}"));
            std::fs::create_dir(&real).unwrap();
            let (from, to, cfg) = (real.clone(), moved.clone(), config.path().to_path_buf());
            set_between(move || {
                std::fs::rename(&from, &to).unwrap();
                std::os::unix::fs::symlink(&cfg, &from).unwrap();
            });
            let key = if id == "tools.test_patterns" {
                "svg_path"
            } else {
                "path"
            };
            let mut params = params;
            params[key] = json!(real.join(file));
            let r = s.execute(id, params, Origin::Agent);
            assert!(r.is_ok(), "{id}: {r:?}");
            assert_eq!(
                listing(config.path()),
                before,
                "{id} wrote into the config dir through the swapped folder"
            );
            assert!(
                moved.join(file).is_file(),
                "{id}: the checked folder got the file"
            );
        }
    }

    /// A real folder swapped for a link to the config dir after the check
    /// but before the folder is opened: the open sees the link and fails,
    /// and nothing is written anywhere.
    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_before_the_open_fails_the_write() {
        let config = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let mut s = session(config.path());
        s.execute(
            "object.import_svg",
            json!({ "svg": SVG, "name": "sq" }),
            Origin::User,
        )
        .unwrap();
        let cases = [
            ("project.save", "x.flatcraft", json!({})),
            (
                "tools.test_patterns",
                "x.svg",
                json!({ "add_to_document": false }),
            ),
            (
                "document.export",
                "x.dxf",
                json!({ "format": "dxf", "scope": "all" }),
            ),
        ];
        for (n, (id, file, params)) in cases.into_iter().enumerate() {
            let before = listing(config.path());
            let real = elsewhere.path().join(format!("real{n}"));
            let moved = elsewhere.path().join(format!("moved{n}"));
            std::fs::create_dir(&real).unwrap();
            let (from, to, cfg) = (real.clone(), moved.clone(), config.path().to_path_buf());
            set_before_open(move || {
                std::fs::rename(&from, &to).unwrap();
                std::os::unix::fs::symlink(&cfg, &from).unwrap();
            });
            let mut params = params;
            match id {
                "tools.test_patterns" => params["svg_path"] = json!(real.join(file)),
                _ => params["path"] = json!(real.join(file)),
            }
            let r = s.execute(id, params, Origin::Agent);
            assert!(moved.is_dir(), "{id}: the swap ran before the open");
            assert!(r.is_err(), "{id}: {r:?}");
            let mut after = listing(config.path());
            after.retain(|n| n != crate::cutlog::FILE && n != crate::cutlog::LOCK_FILE);
            assert_eq!(after, before, "{id} wrote into the config dir");
            assert_eq!(
                std::fs::read_dir(&moved).unwrap().count(),
                0,
                "{id}: nothing is written after a failed open"
            );
        }
    }

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect x="2" y="2" width="5" height="5"/></svg>"#;

    fn calls() -> usize {
        CUT_BOUNDS_CALLS.with(std::cell::Cell::get)
    }

    #[test]
    fn state_computes_cut_bounds_once_per_object_change() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        // A send never makes the folder: it is there.
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(dir.path())
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        let mut s = Session::new(profiles, prefs, false, dir.path().to_path_buf());
        let mut ids = Vec::new();
        for _ in 0..2 {
            let r = s
                .execute(
                    "object.import_svg",
                    json!({ "svg": SVG, "name": "sq" }),
                    Origin::User,
                )
                .unwrap();
            ids.push(r["id"].as_u64().unwrap());
        }
        let state = |s: &mut Session| {
            s.execute("document.state", json!({}), Origin::User)
                .unwrap()
        };
        let first = state(&mut s);
        let before = calls();
        assert_eq!(state(&mut s), first);
        assert_eq!(calls(), before, "nothing changed, nothing is recomputed");
        s.execute(
            "object.move",
            json!({ "ids": [ids[0]], "dx_mm": 1.0 }),
            Origin::User,
        )
        .unwrap();
        let before = calls();
        let moved = state(&mut s);
        assert_eq!(calls(), before + 1, "only the moved object is recomputed");
        assert_eq!(
            moved["objects"][0]["bounds_mm"]["x0"].as_f64().unwrap(),
            first["objects"][0]["bounds_mm"]["x0"].as_f64().unwrap() + 1.0
        );
    }
}

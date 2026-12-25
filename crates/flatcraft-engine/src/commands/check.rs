//! `document.check`: the geometry checks of the import report, again.

use flatcraft_core::document::{IgnoredPair, ObjectId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{command, expand_ids};
use crate::job::JobInput;
use crate::report;
use crate::session::{CommandError, Origin, Session};
use crate::start::OnRoll;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckParams {
    /// The objects (or groups) to check. Omitted or empty: every object of the document (not the selection).
    #[serde(default)]
    pub ids: Vec<u64>,
}

fn run_check(s: &mut Session, p: CheckParams, _: Origin) -> Result<Value, CommandError> {
    // A group id checks every object of the group, each on its own.
    let ids: Vec<ObjectId> = expand_ids(&s.doc().document, &p.ids)?;
    let mut input = JobInput::of(s)?;
    if let Some(OnRoll::TooLarge(t)) = crate::start::on_roll_now(s) {
        input.too_large = Some(t);
    }
    let only = (!ids.is_empty()).then_some(ids.as_slice());
    Ok(report::check(&input, only).to_json())
}

command!(
    DocumentCheck,
    id: "document.check",
    title: "Check objects",
    mutates: false,
    params: CheckParams,
    run: run_check,
    description: "Checks objects for what keeps them from cutting well: the geometry part of the import report, which object.import and object.import_svg return as report. Run it again after a fix to see what is left. Returns {shapes (cut shapes, closed or open), issues: [issue]}. The same issue format is used by the import commands (report.issues) and by job.preview (issues). An issue is {code, severity (info | warning | error), object_ids: [id], paths (how many paths or shapes, 0 when it does not count), message (plain text, the same the window shows), hint (what to do, in plain words), fixes: [{label, description, command, args}]}. A fix is a registry command with ready arguments: run it with execute {command, params: args}; the window's buttons run exactly these. Fixes use absolute sizes and positions, so running one twice does no harm. An empty fixes list means there is no automatic fix; follow the hint. A fix is never offered when running it would raise another issue whose fix undoes it (object outlines versus all lines, scale up versus scale to fit), so applying offered fixes always comes to an end. Cut options and scale are shared by linked copies: an issue whose fix changes them lists every member in object_ids (once for the group), and the fix description says so. object.reload, object.relink and object.retrace return the same report for the objects they read again. Codes found by document.check: open_paths (warning: filled paths cut as lines, or outlines with a small gap, so the piece stays on the sheet; fix object.set_cut_options mode object_outlines when that closes them), hairline (warning: strokes cut around both edges that are thinner than the minimum feature size, 1.5 mm on a Silhouette; fix object.set_cut_options strokes centre_line; the default auto_threshold_mm, \"blade\", is that size for the plotter's blade, so a stroke outlined by Auto is never a hairline unless the object has a smaller threshold of its own), below_min_feature (warning: closed shapes smaller than the minimum feature size; fix object.scale when every shape of the object is that small), fill_ignored (warning, error when nothing else is cut: filled paths without area that object_outlines cuts nothing of; fix object.set_cut_options mode all_lines), thin_slivers (warning, error when nothing else is cut: filled shapes too thin to cut around, thinner than 0.125 mm on a Silhouette, which the cut drops because the blade cannot follow both edges; no fix, make them wider or give them a stroke so they are cut once along their middle; in all_lines, object_outlines and visible_outline it also counts strips thinner than the minimum feature size (1.5 mm by default, as objects_close) between two closed paths of one object, like a hole path close to the outline path of a traced design, with kept material between them by the object's keep mode (pieces: inside, stencil: the sheet outside, both: either side), which are cut along both edges and may tear when cut or weeded; paths counts slivers and strips together; for strips move the shapes apart, in the drawing app or with shape.move; for a text, whose own letters with their holes are one shape each, so only strips between letters or lines count, the hint names its own settings instead: more letter_spacing_mm or line_spacing, or a bigger size_mm), outside_area (error: the object fits but is not inside the cutting area; fix object.move x_mm, y_mm), larger_than_area (error: the object is larger than the cutting area; fix object.scale to fit, about an anchor that keeps it inside when possible; no fix for test patterns, which are cut only at their true size: the hint asks for a bigger mat or a wider material), job_too_large (error, on a roll with Start at the origin on, where the place of the objects does not matter: all that is cut is together larger than the roll allows; object_ids are the ones too large on their own, else every object that is cut; fix object.scale when one object is the reason; it comes instead of outside_area, and of larger_than_area for what is cut; a skipped or hidden object gets neither there), floating_islands (warning, never blocks the cut: on a material without a backing sheet, like paper or cardstock, parts of an object fall out: the middle of an O in a stencil object, or a piece inside a hole of another piece of a pieces object, like a dot inside a ring; read on the cut with its bridges, so a bridged middle is no longer counted; separate pieces, like a sheet of stickers, are never counted; paths is how many parts fall out; fix object.auto_bridges \"Add bridges\" with ids (the object and its linked copies), width_mm (the minimum feature size, at least 2), direction shortest, per_island 2 and replace true, offered only when it places a bridge: running it again replaces the bridges it made before, and bridges drawn by hand stay), strokes_cut_once (info: strokes 0.5 mm or wider that the stroke mode auto cuts once along their middle because they are thinner than the object's auto_threshold_mm (by default the blade's minimum feature size), so their width is not cut; no fix, since outline would make a hairline whose fix undoes it: set strokes outline with object.set_cut_options if the width matters), objects_close (warning, never blocks the cut, the send or an export: two cut objects, hidden and skipped ones left out, whose cut lines come closer than the minimum feature size without overlapping, so the strip between them is too thin to cut cleanly or to weed; object_ids names both; fixes object.move \"Move apart\", which moves the second one, with its group when the two are not in the same group, right, left, down or up, whichever is the smallest move that brings the gap to the minimum, keeps it in the cutting area and brings it close to (or over) no object it was not close to before, offered only when one direction does all that, and document.ignore_issue \"Ignore for this object pair\"), objects_overlap (info, never blocks: two cut objects whose cut lines cross or touch, or one lies in the other, so the knife cuts through both, or the pen draws both; this code, objects_close and group_objects_close are only about objects on one sheet: not two blade steps with another material or material colour while the mat comes out between them, and not a pen step beside another step; objects_close and group_objects_close never come for a pen step; fixes object.set_cut_options mode merged_outline on both \"Merge into one outline\", offered only when the two would weld (both shown and cut, the same keep mode, painted shapes that overlap), which cuts them as one piece and clears the hint, never when either is in visible_outline, and document.ignore_issue; not reported when the object behind is in visible_outline and the one in front has painted area (a fill or an outlined stroke), since its cut stops at the edge of the one in front; a front object that leaves a seen strip of such a visible outline thinner than the minimum feature size gives objects_close for the pair instead, with document.ignore_issue as its only fix). A merged outline is named as \"the merged outline of 'X'\" after its backmost object. Objects in merged_outline that weld are one shape: the weld belongs to its backmost object and pairs inside it are never reported. group_objects_close (info, never blocks: pairs of objects inside one top-level group that are close or overlap, like letters set as separate objects, come as one hint per group instead of one per pair; object_ids names the objects of those pairs, paths the number of pairs; fix document.ignore_group_hint \"Ignore for this group\"; pairs across groups or with a loose object stay objects_close and objects_overlap), weld_split (info, never blocks: in a merged outline, parts that meet only along a strip too thin to cut around (as thin_slivers), which the knife cannot cut, so they are cut as separate pieces, each in full; object_ids names the backmost object of the weld; no fix, move the objects so they overlap more if they should stay one piece). offset_vanished (warning: nothing is left of a linked outline made with Inside or Both because its original is too thin for the distance, so the original is not cut either; fix object.delete on the outline, or use a smaller distance or Outside), offset_parts_lost (info: parts of the originals thinner than twice the distance have no outline; no fix, use a smaller distance if you need them), offset_band_thin (info: the band of a Both sides outline is narrower than the minimum feature size, so it may tear while weeding; no fix, use a bigger distance), shapes_cross (warning: shape edits inside the object (shape.move, shape.scale, shape.rotate) make lines of its shapes cross where the file's did not, or move a hole out of its shape or into another one, so the cut gives extra pieces; fix shape.reset {id, shapes} \"Reset these shapes\" with the shapes and holes whose edits do it), shapes_hidden (info: shapes of the object are hidden with shape.hide, so they are not cut, exported or weeded; paths is how many are hidden themselves; fix shape.show {id} \"Show them\", which shows every hidden one). Linked copies share their shapes, so these two name every member once. auto_arrange_overflow (warning: objects of an Auto-arrange group (see group.auto_arrange) that do not fit its frame; they wait in a row under the frame and are not cut, exported or weeded, and outside_area and objects_close leave them out; one issue per group, object_ids names every object that does not fit; no fix: make the frame bigger, take objects out of the group, or switch layout to pack). auto_copy_overflow (warning: the same for the copies of an Auto-copy group (see group.auto_copy) that do not fit its frame with a set count; the message counts copies, object_ids names every object of them; no fix: make the frame bigger, set a smaller count, or lower the spacing); bridge_thin (info: a bridge (see object.add_bridge) narrower than the minimum feature size, so it may tear; fix object.set_bridge width_mm, the minimum feature size rounded up to 0.5 mm, \"Make it wider\"), bridge_unused (info: a shown, cut bridge that crosses no waste, so it holds nothing; fix object.delete \"Delete the bridge\"). Bridges get only these two codes. Line styles (see object.set_line_style): dash_too_short (warning: a fold, tear_off or dashed style the object cuts with, its own, one of a single line or a dash pattern from its file (scaled with the object), has cuts shorter than the minimum dash (1 mm on a Silhouette); they are made that long when cut; fix object.set_line_style \"Make the dashes longer\" with the minimum as cut_mm and the same gap_mm, offered only for the object's own fold or tear_off style; a single line's style or a pattern is changed by hand), line_styles_unused (info: an object in merged_outline or visible_outline has lines with a style of their own, which those modes do not use (only the object's own style applies); fix object.set_cut_options mode object_outlines \"Use object outlines\", offered only when the object meets no other shown, cut object (its own projections and original do not count), so it welds with none and overlaps none afterwards), lines_cut_nowhere (warning: lines of an object that are none in it and in every projection of it (see shape.move_to_step), so no step cuts them, like after its projection or the step it was in was deleted; one issue per object, or per group of linked copies with the same lines; paths is how many lines; hidden lines are left out; fix object.set_line_style {ids, style cut} \"Cut it here\" when the object and its projections are none as a whole with no line of a style of its own (also for a text or a linked outline), else shape.set_line_style {id, shapes, style object} \"Cut them here\" (style cut when the object's own style is none), which cuts them in the object's own step; no fix for a text or linked outline with other styles, and none when a linked copy of the object cuts one of these lines in another step, since linked copies share their styles and the line would then be cut through in that copy's step too), handwriting_blade (info: handwriting, see object.handwriting, that is cut itself in a step with a blade, which only cuts along its strokes; one issue per step for all of it; no fix: use a pen, or object.offset to cut the words out of vinyl). objects_overlap offers no \"Merge into one outline\" when either object has lines with a style of their own, since a merged outline would not use them. An outline and its own original are never reported as close or overlapping. For an outline outside_area has the fix object.move (it moves the originals, the outline follows) and larger_than_area has no fix: move the original or use a smaller distance. Close and overlapping objects can be the design: these hints are never fixed on their own, and an ignored pair stays ignored (stored in the project). Codes only the import commands report, from the file itself: missing_font (warning: text whose font is not installed was not drawn), clip_ignored, images_skipped, dashes_unusable (warning: dashed lines in the file with a dash pattern FlatCraft cannot cut, a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths, so they are cut as whole lines; the other dashed lines of a file keep their pattern as the line style Dashed), no_paths (warning), and for traced images nothing_traced (warning), trace_downscaled, dpi_ignored, shapes_dropped (info). Codes only job.preview reports, as reasons there is nothing to cut (all error except empty_document, which is info: an empty document is the start of a project, not a fault, but it still stops the cut): empty_document (no fix), hidden (fix object.set_visible visible true), skipped (fix object.set_cut cut true), cut_alone (test patterns a job.send with ids cut on their own already, left out of the job until they are put back; fix job.put_back \"Put it back\"), auto_arrange_overflow and auto_copy_overflow (warning, as in document.check), fill_ignored, thin_slivers, no_paths, too_small (every cut is shorter than half a plotter step; fix object.scale). Unknown ids are refused.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IgnoreParams {
    /// The hint about two objects: objects_close or objects_overlap.
    pub code: String,
    /// The two objects of the pair, in any order: the hint's object_ids. Object ids only, not groups.
    pub object_ids: [u64; 2],
    /// False shows the hint again. Default: true.
    #[serde(default = "yes")]
    pub ignore: bool,
}

fn yes() -> bool {
    true
}

fn run_ignore(s: &mut Session, p: IgnoreParams, _: Origin) -> Result<Value, CommandError> {
    let pair_codes = [
        report::Code::ObjectsClose.as_str(),
        report::Code::ObjectsOverlap.as_str(),
    ];
    if !pair_codes.contains(&p.code.as_str()) {
        return Err(CommandError::InvalidParams(format!(
            "code must be one of {}; only hints about a pair of objects can be ignored",
            pair_codes.join(", ")
        )));
    }
    let [a, b] = p.object_ids;
    if a == b {
        return Err(CommandError::InvalidParams(
            "ids must name two different objects".into(),
        ));
    }
    let doc = &s.doc().document;
    for id in [a, b] {
        if doc.get(ObjectId(id)).is_none() {
            return Err(CommandError::NotFound(format!(
                "no object with id {id} (a hint names two objects, never a group)"
            )));
        }
    }
    let pair = IgnoredPair::new(&p.code, a, b);
    let doc = &mut s.doc_mut().document;
    let listed = doc.ignored_pairs.contains(&pair);
    if p.ignore && !listed {
        doc.ignored_pairs.push(pair.clone());
        doc.ignored_pairs.sort();
    } else if !p.ignore && listed {
        doc.ignored_pairs.retain(|x| *x != pair);
    }
    Ok(json!({ "code": pair.code, "object_ids": pair.ids, "ignored": p.ignore }))
}

command!(
    DocumentIgnoreIssue,
    id: "document.ignore_issue",
    title: "Ignore a hint for a pair of objects",
    mutates: true,
    params: IgnoreParams,
    run: run_ignore,
    description: "Turns a hint about two objects off for that pair (or on again with ignore false): objects_close or objects_overlap from document.check. Close and overlapping objects can be the design, so these hints never block the cut; once ignored, document.check and the import report leave that pair out. Stored in the project, one undo step; nothing in the design changes. object_ids are the hint's two objects (pass its object_ids); group ids are refused, since a hint is about two objects. Running it twice does no harm. Returns {code, object_ids, ignored}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IgnoreGroupParams {
    /// The top-level group of the hint (its group_objects_close fix names it).
    pub group_id: u64,
    /// False shows the hint again. Default: true.
    #[serde(default = "yes")]
    pub ignore: bool,
}

fn run_ignore_group(
    s: &mut Session,
    p: IgnoreGroupParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let id = ObjectId(p.group_id);
    let doc = &s.doc().document;
    match doc.group_node(id) {
        None => {
            return Err(CommandError::NotFound(format!(
                "no group with id {} (document.state lists the groups)",
                p.group_id
            )));
        }
        Some(g) if g.parent.is_some() => {
            return Err(CommandError::InvalidParams(format!(
                "group {} is inside another group; the hint is about the top-level group",
                p.group_id
            )));
        }
        Some(_) => {}
    }
    let doc = &mut s.doc_mut().document;
    let listed = doc.ignored_groups.contains(&id);
    if p.ignore && !listed {
        doc.ignored_groups.push(id);
        doc.ignored_groups.sort();
    } else if !p.ignore && listed {
        doc.ignored_groups.retain(|g| *g != id);
    }
    Ok(json!({ "group_id": p.group_id, "ignored": p.ignore }))
}

command!(
    DocumentIgnoreGroupHint,
    id: "document.ignore_group_hint",
    title: "Ignore the close-objects hint of a group",
    mutates: true,
    params: IgnoreGroupParams,
    run: run_ignore_group,
    description: "Turns the group_objects_close hint of a top-level group off (or on again with ignore false): its members may sit close or overlap, like letters of one word. Stored in the project, one undo step, forgotten when the group is gone; nothing in the design changes. Running it twice does no harm. Returns {group_id, ignored}.",
);

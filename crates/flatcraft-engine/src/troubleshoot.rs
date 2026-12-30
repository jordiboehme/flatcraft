//! "It didn't cut right": what to check, in order, for what went wrong.
//!
//! The person (or an agent) names the [`Symptom`]; [`checklist`] gives the
//! ordered [`Item`]s for it, worded for this job: the speed, force and
//! passes it cuts with now, the material's blade depth hint, the preset
//! notes, the last cut with this material that went well, the mirror
//! state of the objects and the mat. Items that FlatCraft can change carry
//! fixes in the shape of the import report ([`crate::report::Fix`]): one
//! registry command with absolute arguments, so the window's button and an
//! agent's `execute` do exactly the same, a stale click does no harm, and
//! each one is one undo step. Speed, force and passes fixes change the
//! job's overrides, never the material. A fix that cannot run now
//! is listed in `blocked` with the reason, so the window can dim it and
//! say why.
//!
//! `job.troubleshoot` returns the same checklist to agents.

use flatcraft_core::document::{CutStrategy, Tool};
use flatcraft_device::MediaKind;
use flatcraft_materials::MaterialProfile;
use kurbo::{Rect, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cutlog::{CutEntry, CutLanguage};
use crate::job::{JobInput, JobObject};
use crate::patterns::{PEEL_SQUARE_MM, peel_page};
use crate::report::{self, Code, Fix};

/// How far a free spot keeps from every object, mm: the Peel test placed
/// with `place: free_spot` and the offset series.
pub const FREE_SPOT_GAP_MM: f64 = 5.0;
/// How much "Force +2" and "Force -2" change the force.
pub const FORCE_STEP: u32 = 2;
/// How much "Slower" lowers the speed.
pub const SPEED_STEP: u32 = 2;

/// What went wrong. The names are stable: agents pass them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Symptom {
    /// The knife left lines, but the pieces do not come out.
    NotThrough,
    /// Ragged edges, torn corners, or the knife pulled the material.
    #[serde(rename = "tore_or_dragged")]
    TornOrDragged,
    /// The material or pieces shifted or lifted during the cut.
    PiecesMoved,
    /// The cut landed in the wrong place, at the wrong size, or backwards.
    WrongPlaceOrSize,
}

impl Symptom {
    pub const ALL: [Symptom; 4] = [
        Symptom::NotThrough,
        Symptom::TornOrDragged,
        Symptom::PiecesMoved,
        Symptom::WrongPlaceOrSize,
    ];

    /// The name agents use, like `not_through`.
    pub fn as_str(self) -> &'static str {
        match self {
            Symptom::NotThrough => "not_through",
            Symptom::TornOrDragged => "tore_or_dragged",
            Symptom::PiecesMoved => "pieces_moved",
            Symptom::WrongPlaceOrSize => "wrong_place_or_size",
        }
    }

    /// The button text.
    pub fn label(self) -> &'static str {
        match self {
            Symptom::NotThrough => "It did not cut through",
            Symptom::TornOrDragged => "It tore or dragged",
            Symptom::PiecesMoved => "Pieces moved",
            Symptom::WrongPlaceOrSize => "Wrong place or size",
        }
    }

    /// What the symptom looks like, for the button's hover card.
    pub fn description(self) -> &'static str {
        match self {
            Symptom::NotThrough => {
                "The knife left lines, but the pieces do not come out, or only in places."
            }
            Symptom::TornOrDragged => {
                "The edges are ragged, corners ripped, or the knife pulled the material along."
            }
            Symptom::PiecesMoved => {
                "The material or small pieces shifted or lifted while it cut, so later lines miss."
            }
            Symptom::WrongPlaceOrSize => {
                "The cut sits in the wrong spot on the material, has the wrong size, or comes out backwards."
            }
        }
    }
}

impl Symptom {
    /// [`Symptom::label`] for a step that `tool` works on.
    pub fn label_for(self, tool: Tool) -> &'static str {
        match (self, tool) {
            (Symptom::NotThrough, Tool::Pen) => "The line is faint or has gaps",
            _ => self.label(),
        }
    }

    /// [`Symptom::description`] for a step that `tool` works on.
    pub fn description_for(self, tool: Tool) -> &'static str {
        if tool == Tool::Blade {
            return self.description();
        }
        match self {
            Symptom::NotThrough => "The pen skips, draws too light or draws only in places.",
            Symptom::TornOrDragged => {
                "The pen scratched or tore the material, smeared, or pulled the material along."
            }
            Symptom::PiecesMoved => {
                "The material shifted or lifted while it drew, so later lines miss."
            }
            Symptom::WrongPlaceOrSize => {
                "The drawing sits in the wrong spot on the material, has the wrong size, or comes out backwards."
            }
        }
    }

    /// The symptom with this name, as `job.troubleshoot` takes it.
    pub fn parse(name: &str) -> Option<Symptom> {
        Symptom::ALL.into_iter().find(|s| s.as_str() == name)
    }
}

/// What an item checks. The names are stable: agents match on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// The person's notes on the plotter and the material.
    Notes,
    /// The last cut with this material that went well, from the cut log.
    LastGood,
    /// The blade depth against the material's depth (a hint only: it is
    /// set by hand and never sent).
    BladeDepth,
    Force,
    Passes,
    Speed,
    /// A worn or dirty blade.
    Blade,
    /// The pen of a pen step: its cap, its ink and its height.
    Pen,
    /// The mat's grip (or the rollers without a mat).
    Mat,
    /// Which side of the material faces up, and which way it goes in.
    MaterialFace,
    /// Shapes and strips too small for the blade.
    TinyDetails,
    /// The cut order: holes and inner pieces before their outline.
    CutOrder,
    /// Mirror for material cut from the back (iron-on).
    Mirror,
    /// The size of the design and the plotter's scale.
    Scale,
    /// Where 0,0 is, and the mat's calibration.
    Position,
    /// Cut a test first: the peel test, on its own.
    TestCut,
}

impl Check {
    /// The name agents see, like `blade_depth`.
    pub fn as_str(self) -> &'static str {
        match self {
            Check::Notes => "notes",
            Check::LastGood => "last_good",
            Check::BladeDepth => "blade_depth",
            Check::Force => "force",
            Check::Passes => "passes",
            Check::Speed => "speed",
            Check::Blade => "blade",
            Check::Pen => "pen",
            Check::Mat => "mat",
            Check::MaterialFace => "material_face",
            Check::TinyDetails => "tiny_details",
            Check::CutOrder => "cut_order",
            Check::Mirror => "mirror",
            Check::Scale => "scale",
            Check::Position => "position",
            Check::TestCut => "test_cut",
        }
    }
}

/// A fix that cannot run now, and why: the window shows it dimmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blocked {
    pub label: String,
    pub reason: String,
}

/// One line of the checklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub check: Check,
    /// A short title, like "Force".
    pub title: String,
    /// What to check, with this job's values, in plain words.
    pub message: String,
    /// Why it matters and any term explained, for the hover card.
    pub hint: String,
    /// True when FlatCraft sees that this is probably the cause (material
    /// cut from the back that is not mirrored, tiny shapes in the design).
    pub likely: bool,
    /// The objects it is about, for "Show me" (empty for the job).
    pub object_ids: Vec<u64>,
    /// What FlatCraft can change, ready to run.
    pub fixes: Vec<Fix>,
    /// Fixes that cannot run now, with the reason.
    pub blocked: Vec<Blocked>,
}

/// The last cut with this material that the person rated good.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastGood {
    /// The cut log entry.
    pub entry: String,
    /// When it was cut, RFC 3339 UTC.
    pub date: String,
    pub plotter_id: String,
    pub plotter: String,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    /// The person's note on it (may be empty).
    pub note: String,
    /// "hpgl" when that cutter was sent no force and no speed of these.
    #[serde(default, skip_serializing_if = "CutLanguage::is_gpgl")]
    pub language: CutLanguage,
    /// The name of the blade it was cut with, when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade: Option<String>,
    /// The name of the blade of the step, when that is another one.
    #[serde(skip)]
    pub step_blade: Option<String>,
}

impl LastGood {
    /// Without its blade: [`Session::last_good_of`](crate::Session::last_good_of)
    /// knows that.
    pub(crate) fn of(e: &CutEntry) -> Self {
        Self {
            entry: e.id.clone(),
            date: e.date.clone(),
            plotter_id: e.plotter_id.clone(),
            plotter: e.plotter.clone(),
            speed: e.speed,
            force: e.force,
            passes: e.passes,
            note: e
                .rating
                .as_ref()
                .map(|r| r.note.clone())
                .unwrap_or_default(),
            language: e.language,
            blade: None,
            step_blade: None,
        }
    }
}

/// The values the job cuts with now, and what the plotter takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// The step they are of.
    pub step: u32,
    pub step_name: String,
    /// What the step works with: a pen gets no checks of a blade.
    pub tool: Tool,
    pub material_id: String,
    pub material: String,
    pub plotter_id: String,
    pub plotter: String,
    pub speed: u32,
    pub force: u32,
    pub passes: u32,
    /// The material's own values, before the job overrides.
    pub material_speed: u32,
    pub material_force: u32,
    pub material_passes: u32,
    pub speed_range: [u32; 2],
    pub force_range: [u32; 2],
    pub passes_range: [u32; 2],
    /// The blade cap setting the step cuts at: its own, else the
    /// material's; `None` when not known.
    pub blade_depth: Option<u8>,
}

/// The checklist for one symptom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checklist {
    pub symptom: Symptom,
    /// The symptom's label, like "It did not cut through".
    pub title: String,
    /// One line on how to use the list.
    pub lead: String,
    pub settings: Settings,
    pub last_good: Option<LastGood>,
    /// What to check, the most likely first.
    pub items: Vec<Item>,
}

/// The mirror item's hint for a mixed layout on material that is not
/// cut from the back.
pub const MIXED_MIRROR_PLAIN: &str = "Some objects are mirrored and some are not. Turn the mirrored ones back with Mirror horizontally.";
/// Why the mirror fix waits while the flipped design would land on a
/// test pattern: a test pattern never flips, and it may be cut already.
pub const PATTERN_IN_THE_WAY: &str = "The flipped design would land on the test pattern, where the material may be cut already. Move the test pattern out of the design's way in Layout first.";

/// Why the mirror fix waits while the flipped design would land on a
/// test pattern that was cut on its own already: moving the pattern on
/// screen does not move the spot that was cut.
pub const CUT_TEST_IN_THE_WAY: &str = "The flipped design would land where the test was cut already. Move the design in Layout so it misses that spot, or use a fresh sheet.";

/// Why the mirror fix waits while part of the layout is off the mat.
pub const OFF_MAT_MIRROR: &str =
    "Part of the design is outside the cutting area. Move it onto the mat in Layout first.";

/// The lead line of every checklist.
pub const LEAD: &str = "Work from the top: the first things are the most likely. Change one thing at a time, then cut a test.";
/// The lead line for a pen step.
pub const LEAD_PEN: &str = "Work from the top: the first things are the most likely. Change one thing at a time, then draw a test on scrap paper.";

/// The words every override fix ends with.
const OVERRIDE_TAIL: &str = "Only this job changes, not the material. Undo takes it back.";

/// The checks for `symptom` of a step that `tool` works on, in the order
/// to work through them. Notes and the last good cut come first when there
/// are any. A pen has no blade to set, loosens no pieces and is not rated,
/// so its lists are shorter.
pub fn order(symptom: Symptom, tool: Tool) -> &'static [Check] {
    use Check::*;
    if tool == Tool::Pen {
        return match symptom {
            Symptom::NotThrough => &[Notes, Pen, Force, Speed, Mat],
            Symptom::TornOrDragged => &[Notes, Pen, Force, Speed, TinyDetails, Mat],
            Symptom::PiecesMoved => &[Notes, Mat, Speed, Pen],
            Symptom::WrongPlaceOrSize => &[Notes, Scale, Position, Mirror, Mat],
        };
    }
    match symptom {
        Symptom::NotThrough => &[
            Notes,
            LastGood,
            BladeDepth,
            Force,
            Passes,
            Blade,
            Speed,
            Mat,
            MaterialFace,
            TestCut,
        ],
        Symptom::TornOrDragged => &[
            Notes,
            LastGood,
            BladeDepth,
            Force,
            Speed,
            Blade,
            TinyDetails,
            Mat,
            MaterialFace,
            TestCut,
        ],
        Symptom::PiecesMoved => &[
            Notes,
            LastGood,
            Mat,
            Speed,
            CutOrder,
            TinyDetails,
            Blade,
            TestCut,
        ],
        Symptom::WrongPlaceOrSize => &[Notes, Scale, Position, Mirror, MaterialFace, Mat, TestCut],
    }
}

/// The settings the job cuts with: the same rule as the job build (the
/// override, else the material for this plotter).
pub fn settings(input: &JobInput) -> Settings {
    let (job, m, p) = (&input.job, &input.material, &input.plotter);
    Settings {
        step: job.primary().id.0,
        step_name: job.primary().name.clone(),
        tool: job.primary().tool,
        material_id: m.id.clone(),
        material: m.name.clone(),
        plotter_id: p.id.clone(),
        plotter: p.name.clone(),
        speed: u32::from(crate::materials::speed_of(job.primary(), m)),
        force: u32::from(crate::materials::force_of(job.primary(), m)),
        passes: job.primary().passes.unwrap_or(m.passes),
        material_speed: u32::from(m.speed),
        material_force: u32::from(m.force),
        material_passes: m.passes,
        speed_range: p.speed_range.map(u32::from),
        force_range: p.force_range.map(u32::from),
        passes_range: [p.passes_range[0].max(1), p.passes_range[1]],
        blade_depth: crate::materials::step_depth(job.primary(), m),
    }
}

/// True for material cut from the back, face down on the mat, like
/// heat transfer (iron-on) vinyl: its type says so
/// ([`MaterialProfile::cut_from_back`]).
pub fn iron_on(m: &MaterialProfile) -> bool {
    m.cut_from_back
}

/// The refusal when there is no free spot for `what` (like "the peel
/// test") on a page `page` mm: `tools.test_patterns` with `place:
/// free_spot` and the test cut item's dimmed fix say it alike.
pub fn no_free_spot(what: &str, page: Vec2) -> String {
    format!(
        "There is no free spot for {what}: it needs {} x {} with {} around it. Move your design closer together, or pick a larger mat.",
        report::mm(page.x).trim_end_matches(" mm"),
        report::mm(page.y),
        report::mm(FREE_SPOT_GAP_MM)
    )
}

/// The top-left of the first free spot of `size` in the cutting area,
/// read from the top-left row by row, [`FREE_SPOT_GAP_MM`] away from every
/// box in `taken` (the caller's cut-aware object boxes; hidden, skipped
/// and cut-alone objects count too, they may be cut later). `None` when
/// there is no room or no cutting area.
pub fn free_spot_for(
    plotter: &flatcraft_device::PlotterProfile,
    job: &flatcraft_core::document::JobSettings,
    taken: &[Rect],
    size: Vec2,
) -> Option<kurbo::Point> {
    let area = cutting_area(plotter, job)?;
    crate::placement::free_spot(area, taken, size, FREE_SPOT_GAP_MM)
}

pub(crate) fn cutting_area(
    plotter: &flatcraft_device::PlotterProfile,
    job: &flatcraft_core::document::JobSettings,
) -> Option<Rect> {
    crate::commands::effective_media(plotter, job)
        .ok()
        .and_then(|(m, _)| plotter.cutting_area_for(&m.id, job.roll_width_mm))
}

/// "1 pass", "3 passes".
fn passes_text(n: u32) -> String {
    if n == 1 {
        "1 pass".into()
    } else {
        format!("{n} passes")
    }
}

/// The name of a cut strategy, as the window shows it.
pub fn strategy_name(s: CutStrategy) -> &'static str {
    match s {
        CutStrategy::Quality => "Quality",
        CutStrategy::Fast => "Fast",
        CutStrategy::OutlinesLast => "Outlines last",
    }
}

fn item(check: Check, title: &str, message: String, hint: &str) -> Item {
    Item {
        check,
        title: title.to_string(),
        message,
        hint: hint.to_string(),
        likely: false,
        object_ids: Vec::new(),
        fixes: Vec::new(),
        blocked: Vec::new(),
    }
}

fn override_fix(label: &str, field: &str, value: u32, what: &str) -> Fix {
    Fix {
        label: label.to_string(),
        description: format!("Sets the {what} of this job to {value}. {OVERRIDE_TAIL}"),
        command: "job.set_overrides".into(),
        args: json!({ field: value }),
    }
}

fn blocked(label: &str, reason: String) -> Blocked {
    Blocked {
        label: label.to_string(),
        reason,
    }
}

/// The checklist for `symptom` on the first step of `input` (a design of
/// several steps: [`JobInput::about`] its active one). `last_good` is the newest cut
/// with this material rated good on the job's machine
/// ([`Session::last_good`](crate::Session::last_good)).
pub fn checklist(input: &JobInput, symptom: Symptom, last_good: Option<&LastGood>) -> Checklist {
    let set = settings(input);
    let mut items: Vec<Item> = order(symptom, set.tool)
        .iter()
        .filter_map(|c| make(*c, symptom, input, &set, last_good))
        .collect();
    // A cut from the back that is not mirrored, or mirrored twice, is the
    // most likely cause of a design that comes out backwards: it goes
    // first.
    if symptom == Symptom::WrongPlaceOrSize
        && (!input.mirror.back.is_empty() || !input.mirror.mirrored().is_empty())
        && let Some(i) = items
            .iter()
            .position(|it| it.check == Check::Mirror && it.likely)
    {
        let it = items.remove(i);
        items.insert(0, it);
    }
    let several = input.job.steps.len() > 1;
    // The step may not be the active one any more when a fix runs.
    let of_the_step = ["job.set_overrides", "job.set_strategy"];
    for fix in items.iter_mut().flat_map(|it| &mut it.fixes) {
        if of_the_step.contains(&fix.command.as_str()) {
            fix.args["step"] = json!(set.step);
            if several {
                fix.description = of_this_step(&fix.description);
            }
        }
    }
    for b in items
        .iter_mut()
        .filter(|_| several)
        .flat_map(|it| &mut it.blocked)
    {
        b.reason = of_this_step(&b.reason);
    }
    Checklist {
        symptom,
        title: symptom.label_for(set.tool).to_string(),
        lead: match set.tool {
            Tool::Blade => LEAD,
            Tool::Pen => LEAD_PEN,
        }
        .to_string(),
        settings: set,
        last_good: last_good.cloned(),
        items,
    }
}

/// `text` about a job of one step, said of one step of several.
pub fn of_this_step(text: &str) -> String {
    text.replace("this job", "this step")
        .replace("This job", "This step")
        .replace("strategy of this document", "strategy of this step")
        .replace("This document already uses", "This step already uses")
}

fn make(
    check: Check,
    symptom: Symptom,
    input: &JobInput,
    set: &Settings,
    last_good: Option<&LastGood>,
) -> Option<Item> {
    Some(match check {
        Check::Notes => notes(input)?,
        Check::LastGood => last_good_item(set, last_good?),
        Check::BladeDepth => blade_depth(symptom, set),
        Check::Force if set.tool == Tool::Pen => pen_force(symptom, set),
        Check::Force => force(symptom, set),
        Check::Passes => passes(set),
        Check::Speed => speed(symptom, set),
        Check::Blade => item(
            Check::Blade,
            "Blade worn or dirty",
            "Take the blade out and look at the tip. Bits of material in the cap stop it from turning, and a worn tip drags and tears. Clean it, or put in a new blade.".into(),
            "FlatCraft cannot see the blade, so this one is up to you. A blade that cannot turn freely cuts like a butter knife.",
        ),
        Check::Pen => item(
            Check::Pen,
            "The pen",
            "Take the cap off, try the pen on paper and check that its tip touches the material when it is down.".into(),
            "FlatCraft cannot see the pen, so this one is up to you. The plotter lowers the pen only a little: a pen that sits too high in its holder writes in the air, and one that sits too low also draws on the way to the next line.",
        ),
        Check::Mat => mat(input),
        Check::MaterialFace => item(
            Check::MaterialFace,
            "Material face and direction",
            "Put the material on the right side up: vinyl with its colour up, heat transfer vinyl with the shiny carrier sheet down. The top edge of the mat, where the grid's 0,0 is, goes into the plotter first, and the canvas shows the mat the same way up.".into(),
            "The face is the side the knife meets first. Cut from the wrong side, the knife goes into the backing or the carrier sheet instead of the material.",
        ),
        Check::TinyDetails if set.tool == Tool::Pen => item(
            Check::TinyDetails,
            "Tiny details",
            "Shapes and gaps about as small as the tip of the pen fill up with ink. Make them bigger, or take a finer pen.".into(),
            "A pen draws a line as wide as its tip. FlatCraft does not know how wide yours is.",
        ),
        Check::TinyDetails => tiny_details(input),
        Check::CutOrder => cut_order(input),
        Check::Mirror if set.tool == Tool::Pen => of_a_pen(mirror(input)),
        Check::Mirror => mirror(input),
        Check::Scale => scale(input),
        Check::Position => position(input),
        Check::TestCut => test_cut(input)?,
    })
}

fn notes(input: &JobInput) -> Option<Item> {
    let mut lines = Vec::new();
    let clean = |n: Option<&str>| {
        n.map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
    };
    if let Some(n) = clean(Some(input.material.notes.as_str())) {
        lines.push(format!("Your notes on {}: {n}", input.material.name));
    }
    if let Some(n) = clean(input.plotter.notes.as_deref()) {
        lines.push(format!("Your notes on {}: {n}", input.plotter.name));
    }
    if lines.is_empty() {
        return None;
    }
    Some(item(
        Check::Notes,
        "Your notes",
        lines.join("\n"),
        "What you wrote on the plotter and the material. Plotter notes change in Machines, under Presets; notes on a material change in Materials, under Your notes.",
    ))
}

fn last_good_item(set: &Settings, g: &LastGood) -> Item {
    // An HPGL cutter gets neither the force nor the speed: only the passes
    // are known, and only they can go back.
    let hpgl = g.language == CutLanguage::Hpgl;
    let values = if hpgl {
        passes_text(g.passes)
    } else {
        format!(
            "force {}, {}, speed {}",
            g.force,
            passes_text(g.passes),
            g.speed
        )
    };
    let mut message = format!("Last good cut with this material: {values}.");
    // The names of both blades, when the step has another one.
    let blades = g.blade.as_ref().zip(g.step_blade.as_ref());
    if let Some((was, _)) = blades {
        message.push_str(&format!(" That was with {was}."));
    }
    if !g.note.trim().is_empty() {
        message.push_str(&format!(" You noted: {}", g.note.trim()));
    }
    let mut it = item(Check::LastGood, "Last good cut", message, LAST_GOOD_CARD);
    let label = "Use these settings";
    let (s, f, p) = (u32::from(g.speed), u32::from(g.force), g.passes);
    let within = |v: u32, r: [u32; 2]| v >= r[0] && v <= r[1];
    if let Some((was, now)) = blades {
        it.blocked.push(blocked(
            label,
            format!("The job cut with {was}, this step cuts with {now}. The values of one blade do not fit another."),
        ));
    } else if p == set.passes && (hpgl || (s == set.speed && f == set.force)) {
        it.blocked.push(blocked(
            label,
            "This job already cuts with these settings.".into(),
        ));
    } else if !(within(p, set.passes_range)
        && (hpgl || (within(s, set.speed_range) && within(f, set.force_range))))
    {
        it.blocked.push(blocked(
            label,
            format!(
                "They do not fit {}: it takes speed {} to {}, force {} to {} and {} to {} passes.",
                set.plotter,
                set.speed_range[0],
                set.speed_range[1],
                set.force_range[0],
                set.force_range[1],
                set.passes_range[0],
                set.passes_range[1]
            ),
        ));
    } else {
        let (to, args) = if hpgl {
            (passes_text(p), json!({ "passes": p }))
        } else {
            (
                format!("speed {s}, force {f} and {}", passes_text(p)),
                json!({ "speed": s, "force": f, "passes": p }),
            )
        };
        it.fixes.push(Fix {
            label: label.into(),
            description: format!(
                "Sets this job to {to}, as in your last good cut with {}. {OVERRIDE_TAIL}",
                set.material
            ),
            command: "job.set_overrides".into(),
            args,
        });
    }
    it
}

fn blade_depth(symptom: Symptom, set: &Settings) -> Item {
    let mut message = match set.blade_depth {
        Some(d) => format!(
            "{} cuts at blade {d}. Check the number on your blade's cap.",
            set.material
        ),
        None => format!(
            "{} has no blade depth yet. Start low and go up one step at a time.",
            set.material
        ),
    };
    message.push_str(match symptom {
        Symptom::TornOrDragged => " Too deep, and the tip tears thin material and drags.",
        _ => " Too shallow, and the tip never gets through.",
    });
    item(
        Check::BladeDepth,
        "Blade depth",
        message,
        "The blade depth is how far the tip sticks out of the blade. You set it by hand on the blade: FlatCraft cannot set it and sends nothing about it. The material's blade depth is where to start.",
    )
}

fn force(symptom: Symptom, set: &Settings) -> Item {
    let [lo, hi] = set.force_range;
    let now = format!(
        "Force is {} now (the material says {}, this plotter takes {lo} to {hi}).",
        set.force, set.material_force
    );
    let hint = "Force is how hard the blade presses. Too little and the cut does not go through; too much and it cuts into the backing and tears thin material.";
    if symptom == Symptom::TornOrDragged {
        let mut it = item(
            Check::Force,
            "Force",
            format!("{now} Too much force tears and drags. Lower it by {FORCE_STEP}."),
            hint,
        );
        let label = "Force -2";
        if set.force <= lo {
            it.blocked.push(blocked(
                label,
                format!("Force is at this plotter's minimum, {lo}. Check the blade depth: a blade set too deep tears even with little force."),
            ));
        } else {
            let v = set.force.saturating_sub(FORCE_STEP).max(lo);
            it.fixes.push(override_fix(label, "force", v, "force"));
        }
        it
    } else {
        let mut it = item(
            Check::Force,
            "Force",
            format!("{now} Raise it by {FORCE_STEP} and cut a test."),
            hint,
        );
        let label = "Force +2";
        if set.force >= hi {
            it.blocked.push(blocked(
                label,
                format!("Force is at this plotter's maximum, {hi}. Add a pass, or check the blade depth."),
            ));
        } else {
            let v = (set.force + FORCE_STEP).min(hi);
            it.fixes.push(override_fix(label, "force", v, "force"));
        }
        it
    }
}

/// The force of a pen: how hard its tip presses on the material.
fn pen_force(symptom: Symptom, set: &Settings) -> Item {
    let [lo, hi] = set.force_range;
    let harder = symptom != Symptom::TornOrDragged;
    let mut it = item(
        Check::Force,
        "Force",
        format!(
            "Force is {} now (this plotter takes {lo} to {hi}). {}",
            set.force,
            if harder {
                format!("A pen that presses too lightly skips. Raise it by {FORCE_STEP}.")
            } else {
                format!(
                    "A pen that presses too hard scratches and smears. Lower it by {FORCE_STEP}."
                )
            }
        ),
        "Force is how hard the pen presses. A pen needs far less than cutting does: only enough that its tip keeps touching the material.",
    );
    let (label, end, v) = if harder {
        ("Force +2", hi, set.force.saturating_add(FORCE_STEP).min(hi))
    } else {
        ("Force -2", lo, set.force.saturating_sub(FORCE_STEP).max(lo))
    };
    let at_the_end = if harder {
        set.force >= end
    } else {
        set.force <= end
    };
    if at_the_end {
        let word = if harder { "maximum" } else { "minimum" };
        it.blocked.push(blocked(
            label,
            format!("Force is at this plotter's {word}, {end}. Try another pen, or set it at another height in its holder."),
        ));
    } else {
        it.fixes.push(override_fix(label, "force", v, "force"));
    }
    it
}

fn passes(set: &Settings) -> Item {
    let [_, hi] = set.passes_range;
    let mut it = item(
        Check::Passes,
        "Passes",
        format!(
            "Cutting {} now (the material says {}). Thick material often needs 2 or 3: each pass cuts deeper in the same line.",
            passes_text(set.passes),
            set.material_passes
        ),
        "A pass is one trip of the knife along every line. More passes cut deeper without pressing harder, so thin details tear less than with more force.",
    );
    let label = "Add a pass";
    if set.passes >= hi {
        it.blocked.push(blocked(
            label,
            format!("This plotter takes at most {hi} passes."),
        ));
    } else {
        it.fixes.push(override_fix(
            label,
            "passes",
            set.passes + 1,
            "number of passes",
        ));
    }
    it
}

fn speed(symptom: Symptom, set: &Settings) -> Item {
    let [lo, hi] = set.speed_range;
    let pen = set.tool == Tool::Pen;
    let why = match symptom {
        Symptom::NotThrough if pen => "The ink needs time to flow: a slower pen leaves fewer gaps.",
        Symptom::PiecesMoved if pen => {
            "A fast pen can pull light material along. Slower is gentler."
        }
        _ if pen => "Slower lines smear less and turn cleaner at corners.",
        Symptom::NotThrough => "Thick or dense material cuts deeper when the blade moves slower.",
        Symptom::PiecesMoved => {
            "A fast blade can push light material and small pieces around. Slower holds them better."
        }
        _ => "Slower cuts tear less at corners and small details.",
    };
    let mut it = item(
        Check::Speed,
        "Speed",
        format!(
            "Speed is {} now ({}this plotter takes {lo} to {hi}). {why}",
            set.speed,
            // A material's speed is for cutting it.
            if pen {
                String::new()
            } else {
                format!("the material says {}, ", set.material_speed)
            }
        ),
        if pen {
            "Speed is how fast the pen moves while it draws. Slower takes longer but is gentler and more exact."
        } else {
            "Speed is how fast the blade moves while it cuts. Slower takes longer but is gentler and more exact."
        },
    );
    let label = "Slower";
    if set.speed <= lo {
        it.blocked.push(blocked(
            label,
            format!("Speed is at this plotter's slowest, {lo}."),
        ));
    } else {
        let v = set.speed.saturating_sub(SPEED_STEP).max(lo);
        it.fixes.push(override_fix(label, "speed", v, "speed"));
    }
    it
}

fn media_name_kind(input: &JobInput) -> Option<(String, MediaKind, bool)> {
    crate::commands::effective_media(&input.plotter, &input.job)
        .ok()
        .map(|(m, _)| (m.name.clone(), m.kind, m.calibrated))
}

fn mat(input: &JobInput) -> Item {
    let hint = if input.job.primary().tool == Tool::Pen {
        "The mat's grip (its tack) is what holds the material still while the pen moves over it."
    } else {
        "The mat's grip (its tack) is what holds the material still while the knife pulls on it."
    };
    match media_name_kind(input) {
        Some((_, MediaKind::Roll, _)) => item(
            Check::Mat,
            "Rollers",
            "This is a roll: the rollers move the sheet itself. Feed it in straight and check that both rollers sit on the material.".into(),
            "Without a mat nothing sticks the material down, so only the rollers hold it.",
        ),
        Some((name, MediaKind::Mat, _)) => item(
            Check::Mat,
            "Mat grip",
            format!("Press the material flat onto the {name}. If it lifts at a corner or slides, the mat has lost its grip: clean it, or use a new one."),
            hint,
        ),
        None => item(
            Check::Mat,
            "Mat grip",
            "Press the material flat onto the mat. If it lifts at a corner or slides, the mat has lost its grip: clean it, or use a new one.".into(),
            hint,
        ),
    }
}

fn tiny_details(input: &JobInput) -> Item {
    let min = report::min_feature_mm(input.plotter.limit_offset_mm());
    let step = input.job.primary().id;
    let own = input.objects.iter().filter(|o| o.step == step);
    let own: Vec<_> = own.map(|o| o.id).collect();
    let place = match input.job.steps.len() {
        1 => "design",
        _ => "step",
    };
    let found: Vec<report::Issue> = report::check_light(input, Some(&own))
        .issues
        .into_iter()
        .filter(|i| matches!(i.code, Code::Hairline | Code::BelowMinFeature))
        .collect();
    let base = format!(
        "Shapes smaller than {} and strips thinner than that tear or stay stuck with this blade.",
        report::mm(min)
    );
    let message = match found.as_slice() {
        [] => format!("{base} FlatCraft finds none in this {place}."),
        list => {
            let lines: Vec<&str> = list.iter().map(|i| i.message.as_str()).collect();
            format!("{base} FlatCraft finds these: {}", lines.join(" "))
        }
    };
    let mut it = item(
        Check::TinyDetails,
        "Tiny details",
        message,
        "The smallest shape a blade cuts cleanly depends on how far its tip sits from the middle of the blade (the blade offset). Make tiny parts bigger, or cut thin lines as single lines.",
    );
    it.likely = !found.is_empty();
    for i in found {
        for id in &i.object_ids {
            if !it.object_ids.contains(id) {
                it.object_ids.push(*id);
            }
        }
        it.fixes.extend(i.fixes);
    }
    it
}

fn cut_order(input: &JobInput) -> Item {
    let strategy = input.job.primary().strategy;
    let mut message = format!(
        "FlatCraft cuts the holes and inner pieces of a shape before its outline, so a piece is still held while its inside is cut. This document cuts with the strategy {}.",
        strategy_name(strategy)
    );
    if strategy != CutStrategy::OutlinesLast {
        message.push_str(" The Outlines last strategy cuts every outline after every hole and inner piece on a mat, so the whole sheet holds together until the end; without a mat it does this per 50 mm feed band.");
    }
    let mut it = item(
        Check::CutOrder,
        "Cut order",
        message,
        "The strategy decides the order of the cuts. The Prepare workspace shows the order with numbers on every line.",
    );
    let label = "Cut outlines last";
    if strategy == CutStrategy::OutlinesLast {
        it.blocked.push(blocked(
            label,
            "This document already uses Outlines last: every outline is cut after the holes and inner pieces.".into(),
        ));
    } else {
        it.fixes.push(Fix {
            label: label.into(),
            description: format!(
                "Sets the strategy of this document to Outlines last: on a mat every outline comes after every hole and inner piece; without a mat, per 50 mm feed band. It was {}. New documents still start with the strategy in Settings, Jobs. Undo takes it back.",
                strategy_name(strategy)
            ),
            command: "job.set_strategy".into(),
            args: json!({ "strategy": "outlines_last" }),
        });
    }
    it
}

/// The mirror item in the words of a pen step: what is flipped is drawn.
/// The material is still one that is cut from the back.
fn of_a_pen(mut it: Item) -> Item {
    let words = |text: &str| {
        text.replace(
            "Nothing is mirrored. Only material cut from the back, like iron-on vinyl, is cut mirrored.",
            "Nothing is mirrored.",
        )
        .replace(
            "Nothing is set to cut yet. Material cut from the back, like iron-on vinyl, is cut mirrored; everything else is not.",
            "Nothing is set to draw yet.",
        )
        .replace("Nothing is set to cut yet", "Nothing is set to draw yet")
        .replace("The cut is mirrored", "The drawing is mirrored")
        .replace("so the cut reads", "so the drawing reads")
        .replace("Only the cut is flipped", "Only what is drawn is flipped")
        .replace("only the cut flips", "only the plotter flips")
        .replace("Cuts the material", "Draws on the material")
    };
    it.message = words(&it.message);
    it.hint = "Mirror flips a design left and right. On material that is cut from the back, like iron-on vinyl, a drawing has to be mirrored like the cut around it. The Layout canvas stays the right way round: the Prepare bar's Mirror group says how.".into();
    for f in &mut it.fixes {
        f.description = words(&f.description);
    }
    for b in &mut it.blocked {
        b.reason = words(&b.reason);
    }
    it
}

fn mirror(input: &JobInput) -> Item {
    use flatcraft_core::document::Mirror;
    let facts = &input.mirror;
    let flipped = facts.mirrored();
    // A test pattern is always cut the right way round: it never counts.
    let cut: Vec<&JobObject> = input
        .objects
        .iter()
        .filter(|o| o.visible && o.cut_enabled && o.test_pattern.is_none() && o.bridge.is_none())
        .collect();
    let n = cut.len();
    let hot = !facts.back.is_empty();
    // The materials named: those of the steps cut from the back, and of
    // the steps whose objects are mirrored by hand.
    let (back_name, back_several) = facts
        .material_names(&facts.back)
        .unwrap_or_else(|| (input.material.name.clone(), false));
    let back_is = if back_several { "are" } else { "is" };
    let ids = |f: &dyn Fn(&JobObject) -> bool| -> Vec<u64> {
        cut.iter().filter(|o| f(o)).map(|o| o.id.0).collect()
    };
    // Mirrored by hand where the cut mirrors again.
    let twice = ids(&|o| flipped.contains(&o.step) && o.transform.mirror);
    // Cut from the back, but neither the cut nor the person mirrors it.
    let plain_back =
        ids(&|o| facts.back.contains(&o.step) && !flipped.contains(&o.step) && !o.transform.mirror);
    // Mirrored by hand on a material that is not cut from the back.
    let by_hand =
        ids(&|o| !facts.back.contains(&o.step) && !flipped.contains(&o.step) && o.transform.mirror);
    let objects = |k: usize| {
        if k == 1 {
            "1 object".to_string()
        } else {
            format!("{k} objects")
        }
    };
    let how = match facts.choice {
        Some(Mirror::EachGroup) => "each group in place",
        _ => "whole layout",
    };
    let mut it = item(
        Check::Mirror,
        "Mirror",
        String::new(),
        "Mirror flips a design left and right. Material cut from the back, like iron-on vinyl, lies face down on the mat, so its cut must be mirrored to read right once it is ironed on. FlatCraft mirrors it when it cuts, and the Layout canvas stays the right way round: the Prepare bar's Mirror group says how.",
    );
    let set_mirror = |label: &str, mirror: Mirror, what: &str| Fix {
        label: label.into(),
        description: format!(
            "Cuts {what} mirrored ({}). Only the cut is flipped: the design in Layout stays the right way round. Undo takes it back.",
            if mirror == Mirror::EachGroup {
                "each group in place"
            } else {
                "whole layout"
            }
        ),
        command: "job.set_mirror".into(),
        args: json!({ "mirror": mirror.key() }),
    };
    if n == 0 {
        it.message = "Nothing is set to cut yet. Material cut from the back, like iron-on vinyl, is cut mirrored; everything else is not.".into();
        it.blocked.push(blocked(
            "Mirror the whole layout",
            "Nothing is set to cut yet.".into(),
        ));
        return it;
    }
    if facts.asks() {
        it.likely = true;
        it.message = format!(
            "{back_name} {back_is} cut from the back, and FlatCraft does not know yet how to mirror {}. Pick Whole layout in the Prepare bar's Mirror group, or Each group in place for designs on separate scraps.",
            if back_several { "them" } else { "it" }
        );
        it.object_ids = ids(&|o| facts.back.contains(&o.step));
        it.fixes.push(set_mirror(
            "Mirror the whole layout",
            Mirror::Layout,
            "the material cut from the back",
        ));
        return it;
    }
    if !twice.is_empty() {
        it.likely = true;
        it.message = crate::mirror::twice_line(twice.len());
        it.object_ids = twice.clone();
        let label = "Turn them back";
        // A layout mirrored by hand as a whole goes back as a whole, in
        // place (else a word of separate letters would keep its letters
        // swapped); a few objects mirrored on their own go back each in
        // its own place.
        let design: Vec<&JobObject> = input
            .objects
            .iter()
            .filter(|o| o.visible && o.test_pattern.is_none() && flipped.contains(&o.step))
            .collect();
        if design.iter().all(|o| o.transform.mirror) {
            let ids: Vec<u64> = design.iter().map(|o| o.id.0).collect();
            let description = format!(
                "Mirrors the whole layout ({}) back as one group, in place, so only the cut flips it. A second click changes nothing. Undo takes it back.",
                objects(ids.len())
            );
            group_back(input, &mut it, &design, label, description);
        } else {
            it.fixes.push(Fix {
                label: label.into(),
                description: format!(
                    "Mirrors {} back, each in its own place, so only the cut flips {}. A second click changes nothing. Undo takes it back.",
                    objects(twice.len()),
                    if twice.len() == 1 { "it" } else { "them" }
                ),
                command: "object.mirror".into(),
                args: json!({
                    "ids": twice,
                    "axis": "horizontal",
                    "about": "each",
                    "mirrored": false,
                }),
            });
        }
        return it;
    }
    if !plain_back.is_empty() {
        let k = plain_back.len();
        it.likely = true;
        it.message = format!(
            "{back_name} {back_is} cut from the back, but Mirror is Off, so {} {} backwards when you iron {} on. Pick Whole layout in the Prepare bar's Mirror group.",
            if k == n && n == 1 {
                "the object".to_string()
            } else {
                objects(k)
            },
            if k == 1 { "comes out" } else { "come out" },
            if k == 1 { "it" } else { "them" },
        );
        it.fixes.push(set_mirror(
            "Mirror the whole layout",
            Mirror::Layout,
            "the material cut from the back",
        ));
        it.object_ids = plain_back;
        return it;
    }
    if by_hand.is_empty() {
        it.message = if !flipped.is_empty() && hot {
            format!("The cut is mirrored ({how}), as material cut from the back needs.")
        } else if !flipped.is_empty() {
            format!("The cut is mirrored ({how}), as you chose in the Prepare bar's Mirror group.")
        } else if hot {
            "Every object is mirrored by hand and Mirror is Off, so the cut reads right once ironed on. Easier next time: leave the design as it is and pick Whole layout in the Prepare bar's Mirror group.".into()
        } else {
            "Nothing is mirrored. Only material cut from the back, like iron-on vinyl, is cut mirrored.".into()
        };
        return it;
    }
    // Mirrored by hand on a material that is cut the right way round:
    // the whole layout goes back as one group, in place.
    let hand_steps: std::collections::BTreeSet<_> = cut
        .iter()
        .filter(|o| by_hand.contains(&o.id.0))
        .map(|o| o.step)
        .collect();
    let (plain_name, plain_several) = facts
        .material_names(&hand_steps)
        .unwrap_or_else(|| (input.material.name.clone(), false));
    let m = by_hand.len();
    it.likely = true;
    it.message = format!(
        "{m} of {n} {} mirrored. {plain_name} {} not cut from the back, so a mirrored design comes out backwards.",
        if m == 1 { "is" } else { "are" },
        if plain_several { "are" } else { "is" },
    );
    let design: Vec<&JobObject> = input
        .objects
        .iter()
        .filter(|o| {
            o.visible
                && o.test_pattern.is_none()
                && !facts.back.contains(&o.step)
                && !flipped.contains(&o.step)
        })
        .collect();
    it.object_ids = by_hand;
    if !design.iter().all(|o| o.transform.mirror) {
        it.message.push(' ');
        it.message.push_str(MIXED_MIRROR_PLAIN);
        it.blocked
            .push(blocked("Mirror back", MIXED_MIRROR_PLAIN.into()));
        return it;
    }
    // Only the person's skips: a greyed original goes with its outline,
    // an object that does not fit its Auto-arrange group waits for it, a
    // test cut on its own is left out, not skipped.
    let skipped = design
        .iter()
        .filter(|o| {
            !o.cut_enabled && o.greyed_by.is_none() && o.overflow_of.is_none() && !o.cut_alone
        })
        .count();
    let extra = if skipped > 0 {
        ", skipped ones too"
    } else {
        ""
    };
    let description = format!(
        "Mirrors the whole layout ({}{extra}) back as one group, in place, so the design reads right on {}. A second click changes nothing. Undo takes it back.",
        objects(design.len()),
        plain_name
    );
    group_back(input, &mut it, &design, "Mirror back", description);
    it
}

/// Offers the fix `label` that mirrors `design` (every one mirrored)
/// back as one group, in place, or says why it waits: part of it is off
/// the mat, or the flipped design would land on a test pattern, which
/// never flips. Show me then points at what has to move.
fn group_back(
    input: &JobInput,
    it: &mut Item,
    design: &[&JobObject],
    label: &str,
    description: String,
) {
    // The group mirrors in place (its box stays), so the result is inside
    // the cutting area exactly when the objects are now.
    let off_ids: Vec<u64> = cutting_area(&input.plotter, &input.job)
        .filter(|_| !crate::start::only_size_counts(&input.plotter, &input.job))
        .map(|area| {
            design
                .iter()
                .filter(|o| {
                    report::object_bounds(input, o)
                        .is_some_and(|b| !crate::commands::inside(b, area))
                })
                .map(|o| o.id.0)
                .collect()
        })
        .unwrap_or_default();
    let in_the_way = patterns_in_the_way(input, design);
    if !off_ids.is_empty() {
        it.blocked.push(blocked(label, OFF_MAT_MIRROR.into()));
        it.object_ids = off_ids;
    } else if !in_the_way.is_empty() {
        let cut_already = input
            .objects
            .iter()
            .any(|o| o.cut_alone && in_the_way.contains(&o.id.0));
        let why = if cut_already {
            CUT_TEST_IN_THE_WAY
        } else {
            PATTERN_IN_THE_WAY
        };
        it.blocked.push(blocked(label, why.into()));
        it.object_ids = in_the_way;
    } else {
        let ids: Vec<u64> = design.iter().map(|o| o.id.0).collect();
        it.fixes.push(Fix {
            label: label.into(),
            description,
            command: "object.mirror".into(),
            args: json!({ "ids": ids, "axis": "horizontal", "mirrored": false }),
        });
    }
}

/// The shown test patterns the design would land on when it flips left
/// and right as one group across the middle of its combined box, which
/// stays in place (the mirror fix). Touching is fine.
fn patterns_in_the_way(input: &JobInput, design: &[&JobObject]) -> Vec<u64> {
    let boxes: Vec<Rect> = design
        .iter()
        .filter_map(|o| report::object_bounds(input, o))
        .collect();
    let Some(whole) = boxes.iter().copied().reduce(|a, b| a.union(b)) else {
        return Vec::new();
    };
    let flip = whole.x0 + whole.x1;
    let flipped: Vec<Rect> = boxes
        .iter()
        .map(|b| Rect::new(flip - b.x1, b.y0, flip - b.x0, b.y1))
        .collect();
    input
        .objects
        .iter()
        .filter(|o| o.visible && o.test_pattern.is_some())
        .filter(|o| {
            report::object_bounds(input, o).is_some_and(|p| {
                flipped.iter().any(|f| {
                    let x = p.intersect(*f);
                    x.width() > 1e-6 && x.height() > 1e-6
                })
            })
        })
        .map(|o| o.id.0)
        .collect()
}

fn scale(input: &JobInput) -> Item {
    let p = &input.plotter;
    let pen = input.job.primary().tool == Tool::Pen;
    let mut message = "Check the size of your design in Layout, on the Layout tab. Some apps save SVG files at 72 or 96 dots per inch, so a design can come in at another size.".to_string();
    if !pen {
        message.push_str(&format!(
            " Then cut the peel test and measure it: each of its two squares is {} wide.",
            report::mm(PEEL_SQUARE_MM)
        ));
    }
    if (p.scale_x - 1.0).abs() > 1e-9 || (p.scale_y - 1.0).abs() > 1e-9 {
        message.push_str(&format!(
            " {} stretches x by {} and y by {}.",
            p.name, p.scale_x, p.scale_y
        ));
    }
    message.push_str(if pen {
        " For an exact check, draw a square of 100 mm and measure it: 1 mm off there is 1 % off. If the plotter draws a little too long or too short, change Scale x or Scale y of the plotter in Machines, under Presets (save it as your own preset first)."
    } else {
        " For an exact check, make a test pattern (Home, Test patterns), pick Everything in its Test pattern section so it holds both 100 mm rulers, cut it and measure them: 1 mm off there is 1 % off. If the plotter cuts a little too long or too short, change Scale x or Scale y of the plotter in Machines, under Presets (save it as your own preset first)."
    });
    item(
        Check::Scale,
        "Size",
        message,
        if pen {
            "Scale x and Scale y stretch every line by a factor: 1 is true size, 1.01 is 1 % longer. Change them only after measuring a test."
        } else {
            "Scale x and Scale y stretch every cut by a factor: 1 is true size, 1.01 is 1 % longer. Change them only after measuring a test cut."
        },
    )
}

fn position(input: &JobInput) -> Item {
    let hint = "FlatCraft measures every position from the 0,0 of the grid printed on the mat, x to the right and y down.";
    match media_name_kind(input) {
        Some((_, MediaKind::Roll, _)) => item(
            Check::Position,
            "Position",
            format!(
                "This is a roll: the rollers move the sheet, so a sheet that goes in at a slant {} at a slant. Feed it in straight.",
                match input.job.primary().tool {
                    Tool::Blade => "cuts",
                    Tool::Pen => "draws",
                }
            ),
            hint,
        ),
        other => {
            let name = other
                .as_ref()
                .map_or("mat".to_string(), |(n, _, _)| n.clone());
            let mut message = format!(
                "FlatCraft places everything from the 0,0 of the grid printed on the {name}, not from the edge of the mat. Line your material up with the grid."
            );
            if other.as_ref().is_some_and(|(_, _, calibrated)| !calibrated) {
                message.push_str(
                    " This mat is not calibrated yet, so FlatCraft keeps 5 mm inside the grid.",
                );
            }
            item(Check::Position, "Position", message, hint)
        }
    }
}

/// The hint of the test cut item.
pub const TEST_CUT_HINT: &str = "Then send only the test: in the window, Send's menu has Send selected only; an agent gives job.send the pattern's id in ids. Skip stays as it is.";

/// The test cut item; none while a test pattern on the mat that is shown
/// and cut (not skipped, not greyed, not cut on its own already) holds
/// the peel test.
fn test_cut(input: &JobInput) -> Option<Item> {
    if input.objects.iter().any(|o| {
        crate::patterns::brings_peel(
            o.visible,
            o.cut_enabled && !o.cut_alone && o.greyed_by.is_none(),
            o.test_pattern.as_ref(),
        )
    }) {
        return None;
    }
    let mut it = item(
        Check::TestCut,
        "Cut a test first",
        format!(
            "Put the peel test (two {} squares, one with a triangle and one with a circle inside) on a free spot of the mat, away from your design, and cut it first: {}, is it the right size?",
            report::mm(PEEL_SQUARE_MM),
            // On a backing sheet the blade must not go through it.
            if input.material.backing {
                "do the squares peel off the backing cleanly while the triangle and the circle stay behind, is the backing only lightly marked and not cut through"
            } else {
                "do the squares come out, do the triangle and the circle drop out"
            }
        ),
        TEST_CUT_HINT,
    );
    let label = "Add a peel test";
    let page = peel_page();
    let taken = input.taken_boxes();
    if free_spot_for(&input.plotter, &input.job, &taken, page).is_some() {
        it.fixes.push(Fix {
            label: label.into(),
            description: format!(
                "Adds a test pattern with the peel test only (two {} squares, one with a triangle and one with a circle inside, on a {} x {} page) on the first free spot of the mat, at least {} away from every object, and selects it. Undo takes it back.",
                report::mm(PEEL_SQUARE_MM),
                report::mm(page.x).trim_end_matches(" mm"),
                report::mm(page.y),
                report::mm(FREE_SPOT_GAP_MM)
            ),
            command: "tools.test_patterns".into(),
            args: json!({ "preset": "peel_test", "place": "free_spot" }),
        });
    } else {
        it.blocked
            .push(blocked(label, no_free_spot("the peel test", page)));
    }
    Some(it)
}

/// The card of the "Last good cut" item: where it comes from, and where
/// a cut is rated.
pub const LAST_GOOD_CARD: &str = "From the cut log on this computer: the newest cut with this material on this machine that you rated as good. Rate a cut with Rate this cut in Prepare, under Cut values in Layout or with Rate... in Jobs.";

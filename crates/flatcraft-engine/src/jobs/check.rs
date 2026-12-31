//! The start check of a step: what the person does by hand, what
//! FlatCraft changes on its own, and its lines.

use crate::step_tools::plain;
use flatcraft_core::colour;
use flatcraft_core::document::{CutStrategy, Step, Tool};

use flatcraft_materials::ValueSource;

use super::state::{
    Change, ChangeKind, Check, CheckReason, FrozenJob, FrozenStep, Setup, ToolLine,
};

/// The mat line of a step whose step before keeps the mat loaded. It is
/// said only along with another hand action: alone it asks nothing.
pub const LEAVE_MAT: &str = "Leave the mat in the machine.";

/// The first hand action after a job or a step whose end the plotter did
/// not confirm (no ready answer after the job's end, or a send-only link),
/// in this process or saved as the Eject mark "end not seen": the knife may
/// still move, or the job was cancelled on the plotter unseen.
pub const END_NOT_SEEN: &str = "FlatCraft did not see the end of the last job on this plotter. Is it done? If you cancelled it on the plotter, press Eject and load the mat again first.";

/// A USB send to a machine with an Eject mark of a cancel on the plotter
/// or a stop before the job's end: the plotter may still hold the mat, and
/// the head stopped where the job ended. The start check asks it first and
/// clears the mark once the person confirms, so a send fails with it only
/// when it skipped the check.
pub const EJECT_FIRST: &str = "Press Eject on the plotter, then load the mat again. Or switch it off and on. The head stopped where the job ended, not at home.";

/// The text both ready lines share, as a literal for `concat!`.
macro_rules! ready_head_left {
    () => {
        "Is the plotter ready, head on the left? FlatCraft may not be able to ask the plotter here, so check it yourself: the mat or the material is loaded and the head is parked on the left."
    };
}

/// The first hand action of the start check of a USB job when the link
/// may turn out to be send-only (Windows, spec answer 2): FlatCraft may not
/// be able to ask the plotter, so the person looks.
pub const READY_HEAD_LEFT: &str = concat!(
    ready_head_left!(),
    " If you cancelled a job on the plotter, press Eject first."
);

/// [`READY_HEAD_LEFT`] without its Eject sentence, for a check whose first
/// line already asks about Eject ([`EJECT_FIRST`], [`END_NOT_SEEN`]).
pub const READY_HEAD_LEFT_PLAIN: &str = ready_head_left!();

/// The text both ready lines of a send-only cutter share.
macro_rules! ready_at_origin {
    () => {
        "Is the plotter ready, the media loaded and the knife or pen at the origin? This cutter never answers FlatCraft, so check it yourself: the last job is done and the knife or pen waits where this job starts."
    };
}

/// The first hand action of every step on a send-only cutter (an HPGL
/// cutter over USB, `driving-hpgl.md`): it never answers, so FlatCraft
/// cannot see a job end or ask whether the cutter is ready. It is the only
/// such line there: never [`READY_HEAD_LEFT`], [`END_NOT_SEEN`] or
/// [`EJECT_FIRST`].
pub const READY_AT_ORIGIN: &str = ready_at_origin!();

/// [`READY_AT_ORIGIN`] before the first step of a job on a roll. The job
/// before it stopped behind its last cut (hpgl.md section 5), and what the
/// cutter takes as the origin then differs. A later step of the job may have
/// to fit the one before it, so it must not say this.
pub const READY_AT_ORIGIN_ROLL: &str = concat!(
    ready_at_origin!(),
    " On a roll, set the origin on the cutter again after each job. Some cutters go back to the old one."
);

/// The ready line of step `i` of `job` on a send-only cutter:
/// [`READY_AT_ORIGIN_ROLL`] before the first step on a roll, else
/// [`READY_AT_ORIGIN`].
pub(crate) fn ready_at_origin(job: &FrozenJob, i: usize) -> &'static str {
    if i == 0 && job.steps[i].media().is_some_and(|m| m.is_roll()) {
        READY_AT_ORIGIN_ROLL
    } else {
        READY_AT_ORIGIN
    }
}

/// The line of the check between the steps of a USB job: the job holds
/// its connection across the steps, and a plotter switched off and on
/// breaks it.
pub const STAY_ON: &str = "Keep the plotter switched on until the job ends. Switching it off between the steps ends the job.";

/// What a machine holds after step `i` of `job` ran.
pub fn setup_after(job: &FrozenJob, i: usize) -> Setup {
    let s = &job.steps[i];
    Setup {
        tool: Some(s.tool.tool()),
        tool_id: s.tool_id.clone(),
        tool_name: s.tool.name().map(str::to_string),
        blade: s.tool.setting().map(str::to_string),
        material_id: Some(s.step.material_id.clone()),
        material: Some(s.material.clone()),
        material_colour: s.step.material_colour,
        mat_id: Some(job.mat_id.clone()),
        mat: Some(job.mat.clone()),
        speed: Some(s.speed),
        force: Some(s.force),
        passes: Some(s.passes),
        strategy: Some(s.step.strategy),
    }
}

/// The step a list of hand actions is worked out for.
pub(crate) struct Next<'a> {
    pub note: &'a str,
    pub tool: &'a ToolLine,
    /// The id of that tool in the list of the machine.
    pub tool_id: Option<&'a str>,
    pub material_id: &'a str,
    /// The material's name.
    pub material: &'a str,
    /// The colour of its sheet, or of its pen.
    pub material_colour: Option<[u8; 3]>,
    pub swap: Swap<'a>,
    pub mat_id: &'a str,
    /// The mat's name.
    pub mat: &'a str,
    /// Whether the step before keeps the mat loaded; `None` for the first
    /// step.
    pub mat_kept: Option<bool>,
}

/// What the colours of the steps before a step say about its sheet, or
/// about its pen.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Swap<'a> {
    /// Another one than the last one known has to go in, or the first one
    /// with a known colour.
    another: bool,
    twin: Twin<'a>,
    /// The step's name when it holds the "Mixed colours" of a split: nobody
    /// knows which sheet or pen the person takes for it.
    mixed: Option<&'a str>,
}

/// Whether the name of a step's colour alone would send the person to the
/// wrong sheet or pen: one before has another colour of the same name.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Twin<'a> {
    #[default]
    None,
    /// The step's own was not in yet.
    New,
    /// It was in before, in the step of this name.
    Of(&'a str),
}

/// The [`Swap`] of `step` after the steps `before` of the same job, for the
/// sentences only. A step without a colour in between hides nothing: the
/// last known one before it counts, and when none is known, a known colour
/// is asked for. For a sheet only as far back as the material is the same,
/// since a change of the material asks for the sheet anyway.
///
/// It says what is not in now, not what never was: after red and blue it
/// asks for red again. Where a cut must stay clear of what lies on a sheet,
/// ask [`crate::steps::surely_another_sheet`], never this.
pub(crate) fn swap<'a>(before: &[&'a Step], step: &'a Step) -> Swap<'a> {
    let pen = step.tool == Tool::Pen;
    let known = |s: &Step| s.material_colour.is_some() || crate::colours::is_mixed(s);
    let last = || {
        before
            .iter()
            .rev()
            .take_while(|s| pen || s.material_id == step.material_id)
            .filter(|s| s.tool == step.tool)
    };
    let another = match last().find(|s| known(s)) {
        Some(s) => crate::steps::other_colour(s, step),
        None => known(step) && last().next().is_some(),
    };
    let twin = step.material_colour.map_or(Twin::None, |c| {
        let all = || {
            before
                .iter()
                .filter(|s| s.tool == step.tool && (pen || s.material_id == step.material_id))
                .filter_map(|s| Some((s.name.as_str(), s.material_colour?)))
        };
        if !all().any(|(_, b)| colour::name(b) == colour::name(c) && !colour::same(b, c)) {
            return Twin::None;
        }
        all()
            .find(|(_, b)| colour::same(*b, c))
            .map_or(Twin::New, |(name, _)| Twin::Of(name))
    });
    Swap {
        another,
        twin,
        mixed: crate::colours::is_mixed(step).then_some(step.name.as_str()),
    }
}

/// "red": the name of a colour inside a sentence.
fn word(c: [u8; 3]) -> String {
    colour::name(c).to_lowercase()
}

/// "Vinyl in red"; the name alone without a colour, or when it already has
/// the colour's word in it.
pub fn in_colour(material: &str, colour: Option<[u8; 3]>) -> String {
    match colour_word(material, colour) {
        Some(c) => format!("{material} in {c}"),
        None => material.to_string(),
    }
}

/// "red", unless `text` says that colour already or there is none.
pub(crate) fn colour_word(text: &str, colour: Option<[u8; 3]>) -> Option<String> {
    colour.map(word).filter(|c| !says(text, c))
}

/// Whether `text` has the colour name `name` in it as words of its own:
/// "Vinyl Red" says "red", "Redwood" and "Vinyl Dark Red" do not.
fn says(text: &str, name: &str) -> bool {
    let text = text.to_lowercase();
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let name: Vec<&str> = name.split(' ').collect();
    (0..words.len()).any(|i| {
        words[i..].starts_with(&name) && !(i > 0 && matches!(words[i - 1], "dark" | "light"))
    })
}

/// What kind of thing a hand action asks of the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    /// The step's note.
    Note,
    /// Another tool goes in: the pen and the blade swap places, or another
    /// blade or pen of the machine is the step's.
    Tool,
    /// The blade cap turns to another setting.
    BladeCap,
    /// Another pen: the pen steps have different colours.
    Pen,
    /// Another material or another colour of it, or the sheet changed on
    /// the mat.
    Material,
    /// The mat comes out and goes in again.
    ReloadMat,
    /// The mat stays in (said only along with another action).
    LeaveMat,
}

impl ActionKind {
    /// The short phrase of the refusal to turn the pause off
    /// ([`pause_reason`]).
    pub fn phrase(self) -> &'static str {
        match self {
            Self::Note => "do what the step's note says",
            Self::Tool => "swap the tool",
            Self::BladeCap => "turn the blade cap",
            Self::Pen => "swap the pen",
            Self::Material => "change the material",
            Self::ReloadMat => "reload the mat",
            Self::LeaveMat => "leave the mat in the machine",
        }
    }
}

/// "This step needs you to {phrase of the first hand action} first, so
/// FlatCraft has to pause.", or `None` without hand actions.
pub fn pause_reason(actions: &[(ActionKind, String)]) -> Option<String> {
    let (kind, _) = actions.first()?;
    Some(format!(
        "This step needs you to {} first, so FlatCraft has to pause.",
        kind.phrase()
    ))
}

/// Whether the step needs another tool of the same kind than the one that is
/// in. Nothing is said about a blade nobody knows; a pen without a name is
/// any pen, so a step that needs a certain one asks for it.
fn another_tool(before: &Setup, next: &Next<'_>) -> bool {
    let tool = next.tool.tool();
    if before.tool != Some(tool) {
        return false;
    }
    let other_name = || {
        let is_in = before.tool_name.as_deref().map(plain);
        (next.tool.name()).is_none_or(|n| is_in != Some(plain(n)))
    };
    match (before.tool_id.as_deref(), next.tool_id) {
        (Some(is_in), Some(wanted)) => is_in != wanted,
        (None, Some(_)) => tool == Tool::Pen && other_name(),
        // A pen of another computer, known by its name only.
        (_, None) => tool == Tool::Pen && next.tool.name().is_some() && other_name(),
    }
}

/// A tool inside a sentence: "the 60° blade", "Fineliner 0.4", and without a
/// name "the blade" or "the pen".
fn called(tool: Tool, name: Option<&str>) -> String {
    match (tool, name) {
        (Tool::Blade, Some(name)) => format!("the {name}"),
        (Tool::Blade, None) => "the blade".to_string(),
        (Tool::Pen, Some(name)) => name.to_string(),
        (Tool::Pen, None) => "the pen".to_string(),
    }
}

/// The hand actions of `next` after `before`, in order, each with its
/// kind: the note as written, the tool swap, the blade cap or another pen,
/// the material and the mat. A blade that goes in says its cap setting with
/// the swap: the cap line is for the blade that stays. Only those that apply; nothing is said about what
/// `before` does not know.
pub(crate) fn actions(before: &Setup, next: &Next<'_>) -> Vec<(ActionKind, String)> {
    let mut out = Vec::new();
    let note = next.note.trim();
    if !note.is_empty() {
        out.push((ActionKind::Note, note.to_string()));
    }
    let tool = next.tool.tool();
    let tool_changed = before.tool.is_some_and(|t| t != tool) || another_tool(before, next);
    let swap = &next.swap;
    // The colour of what is in now, of the sheet or of the pen.
    let is_in = before.material_colour.filter(|_| before.tool == Some(tool));
    // "the red pen", as far as FlatCraft knows it.
    let pen = || match (next.material_colour, swap.mixed) {
        (Some(c), _) if let Twin::Of(step) = swap.twin => {
            format!("the {} pen of '{step}' again", word(c))
        }
        (Some(c), _) if swap.twin == Twin::New => format!("the other {} pen", word(c)),
        (Some(c), _) => format!("the {} pen", word(c)),
        (None, Some(step)) if swap.another => format!("the pen for {step}"),
        _ => "the pen".to_string(),
    };
    if tool_changed {
        let out_goes = called(before.tool.unwrap_or(tool), before.tool_name.as_deref());
        let goes_in = match next.tool {
            ToolLine::Blade { setting, name } => {
                let blade = called(Tool::Blade, name.as_deref());
                match setting {
                    Some(n) => format!("{blade} (set to {n})"),
                    None => blade,
                }
            }
            // The name says which pen, and the colour what to expect of it.
            ToolLine::Pen { name: Some(name) } => in_colour(name, next.material_colour),
            ToolLine::Pen { name: None } => pen(),
        };
        let text = format!("Take out {out_goes} and put in {goes_in}.");
        out.push((ActionKind::Tool, text));
    }
    if !tool_changed
        && tool == Tool::Blade
        && let (Some(a), Some(b)) = (before.blade.as_deref(), next.tool.setting())
        && a != b
    {
        out.push((
            ActionKind::BladeCap,
            format!("Turn the blade cap from {a} to {b}."),
        ));
    }
    if !tool_changed && tool == Tool::Pen && swap.another {
        let text = match (is_in, next.material_colour) {
            (_, Some(_)) if matches!(swap.twin, Twin::Of(_)) => format!("Put in {}.", pen()),
            // "the other red pen" says it already.
            (Some(a), Some(b)) if colour::name(a) != colour::name(b) => {
                format!("Put in {} instead of the {} one.", pen(), word(a))
            }
            _ => format!("Put in {}.", pen()),
        };
        out.push((ActionKind::Pen, text));
    }
    let other_material = before
        .material_id
        .as_ref()
        .is_some_and(|a| a != next.material_id);
    if other_material || tool == Tool::Blade && swap.another {
        out.push((ActionKind::Material, sheet(before, next, other_material)));
    }
    let reload = || {
        (
            ActionKind::ReloadMat,
            format!("Unload the mat, then load it again with {}.", next.mat),
        )
    };
    match next.mat_kept {
        Some(true) if !out.is_empty() => {
            out.push((ActionKind::LeaveMat, LEAVE_MAT.to_string()));
        }
        Some(false) => out.push(reload()),
        // The first step: another mat than the machine remembers.
        None if before.mat_id.as_deref().is_some_and(|m| m != next.mat_id) => {
            out.push(reload());
        }
        _ => {}
    }
    out
}

/// The sentence that asks for the sheet of `next` after `before`: another
/// material (`other_material`), or the same one in another colour. It names
/// the sheet that is in now only when FlatCraft knows it, and a pen's colour
/// never.
fn sheet(before: &Setup, next: &Next<'_>, other_material: bool) -> String {
    let blade = next.tool.tool() == Tool::Blade;
    let kept = next.mat_kept == Some(true);
    if let (false, Some(step)) = (other_material, next.swap.mixed) {
        return if kept {
            format!("The sheet is now the one for {step}.")
        } else {
            format!("Load the sheet for {step}.")
        };
    }
    let mut to = in_colour(next.material, next.material_colour.filter(|_| blade));
    match next.swap.twin {
        Twin::Of(step) if blade && kept => {
            return format!("The sheet is now {to} again, the one of '{step}'.");
        }
        Twin::Of(step) if blade => return format!("Load {to} again, the sheet of '{step}'."),
        Twin::New if blade => to = format!("another {to}"),
        _ => {}
    }
    if kept {
        return format!("The sheet is now {to}.");
    }
    let is_in = before
        .material_colour
        .filter(|_| blade && before.tool == Some(Tool::Blade));
    let name = |c| colour::name(c);
    let known =
        other_material || is_in.is_some_and(|a| next.material_colour.map(name) != Some(name(a)));
    let from = before.material.as_deref().or(before.material_id.as_deref());
    match from.filter(|_| known) {
        Some(from) => match (in_colour(from, is_in), next.material_colour, is_in) {
            // "Red and black vinyl" says both colours: name them anyway.
            (was, Some(b), Some(a)) if was == to => {
                format!("Load {to} in {} instead of {from} in {}.", word(b), word(a))
            }
            (was, ..) => format!("Load {to} instead of {was}."),
        },
        None => format!("Load {to}."),
    }
}

/// The sentences of `actions`.
pub(crate) fn sentences(actions: Vec<(ActionKind, String)>) -> Vec<String> {
    actions.into_iter().map(|(_, t)| t).collect()
}

/// The hand actions of step `i` of `job` with their kinds.
fn kinds(before: &Setup, job: &FrozenJob, i: usize) -> Vec<(ActionKind, String)> {
    let step = &job.steps[i];
    let earlier: Vec<&Step> = job.steps[..i].iter().map(|s| &s.step).collect();
    actions(
        before,
        &Next {
            note: &step.step.note,
            tool: &step.tool,
            tool_id: step.tool_id.as_deref(),
            material_id: &step.step.material_id,
            material: &step.material,
            material_colour: step.step.material_colour,
            swap: swap(&earlier, &step.step),
            mat_id: &job.mat_id,
            mat: &job.mat,
            mat_kept: (i > 0).then(|| job.steps[i - 1].step.mat_stays_loaded),
        },
    )
}

/// What the person does by hand before step `i` of `job`, with `before`
/// what the machine holds then ([`actions`]).
pub fn hand_actions(before: &Setup, job: &FrozenJob, i: usize) -> Vec<String> {
    sentences(kinds(before, job, i))
}

/// What FlatCraft changes on its own from `before` to step `i` of `job`:
/// force, speed, passes and strategy, in that order, only those that
/// differ and that `before` knows.
pub fn machine_changes(before: &Setup, job: &FrozenJob, i: usize) -> Vec<Change> {
    let step = &job.steps[i];
    let mut out = Vec::new();
    let mut put = |what, from: Option<String>, to: String| {
        if let Some(from) = from
            && from != to
        {
            out.push(Change { what, from, to });
        }
    };
    put(
        ChangeKind::Force,
        before.force.map(|v| v.to_string()),
        step.force.to_string(),
    );
    put(
        ChangeKind::Speed,
        before.speed.map(|v| v.to_string()),
        step.speed.to_string(),
    );
    put(
        ChangeKind::Passes,
        before.passes.map(|v| v.to_string()),
        step.passes.to_string(),
    );
    put(
        ChangeKind::Strategy,
        before.strategy.map(strategy),
        strategy(step.step.strategy),
    );
    out
}

fn strategy(s: CutStrategy) -> String {
    crate::troubleshoot::strategy_name(s).to_string()
}

/// True when step `i` (after the first) of `job` starts by itself after
/// the step before: its pause is off and it asks nothing of the person.
pub fn starts_by_itself(job: &FrozenJob, i: usize) -> bool {
    i > 0
        && !job.steps[i].step.pause_before
        && hand_actions(&setup_after(job, i - 1), job, i).is_empty()
}

/// Where a run of a force ladder takes its values from, after them on the
/// start check: the ladder sets each run's force.
pub const FORCE_LADDER_WORD: &str = "force ladder";

/// The material line of the start check: "{material}: speed {s}, force
/// {f}, {n} pass(es), blade {d} ({source})", where a run of a force
/// ladder says "force ladder" instead of "set by hand". A pen step and a
/// step whose depth is not known leave the blade out; a source without a
/// word leaves the brackets out. On an export machine (no material machine, R3) only
/// the material's name: the other app sets the values.
pub fn values_line(step: &FrozenStep) -> String {
    if step.source == ValueSource::NoMachine {
        return step.material.clone();
    }
    let passes = if step.passes == 1 {
        "1 pass".to_string()
    } else {
        format!("{} passes", step.passes)
    };
    let mut line = format!(
        "{}: speed {}, force {}, {passes}",
        step.material, step.speed, step.force
    );
    if let Some(d) = step.blade_depth.filter(|_| step.tool.tool() == Tool::Blade) {
        line.push_str(&format!(", blade {d}"));
    }
    // A run of a force ladder sets its square's force: that is the
    // ladder's doing, not the person's hand.
    // The speed and force of a picked pen are its own: nobody typed them.
    let word = match step.source {
        ValueSource::Override if step.pen_values => "",
        ValueSource::Override if step.ladder.is_some() => FORCE_LADDER_WORD,
        other => other.word(),
    };
    if !word.is_empty() {
        line.push_str(&format!(" ({word})"));
    }
    line
}

/// "{name} is hidden in the window, but it is still cut."
pub fn hidden_line(name: &str) -> String {
    format!("{name} is hidden in the window, but it is still cut.")
}

/// The start check's line on an export machine when the job holds runs
/// of the force ladder: the file has a layer per force, and the force is
/// set in the other app.
pub const LADDER_EXPORT_LINE: &str = "Design Space and Studio take the force per layer: set each Force ladder layer to the force in its name.";

/// "{name} has nothing to cut, so it is left out."
pub fn left_out_line(name: &str) -> String {
    format!("{name} has nothing to cut, so it is left out.")
}

/// The start check's line of a job that moved to the origin of the roll.
pub const STARTS_AT_ORIGIN: &str = "This job starts at the origin, not where Layout shows it. Is something cut there already? Then move the roll to a clean spot first.";

/// The same for a part whose whole job is too large for the roll.
pub const STARTS_ON_ITS_OWN: &str = "The whole job is too large for the roll, so this part starts at the origin on its own. Other parts will not line up with it. Is something cut there already? Then move the roll to a clean spot first.";

/// The same for a part of a job that fits: it lies beside the other parts.
pub const PART_OF_A_JOB: &str = "This part has its place in the whole job. Did you cut another part of it before? Then leave the roll where it is, and they fit together. If you cut the same part again, move the roll to a clean spot first.";

/// The same for such a part after a test the job has no place for.
pub const PART_AFTER_A_TEST: &str = "A test was cut on this roll already. Move the roll to a clean spot before the first part of this job, then leave it there, and the parts fit together.";

/// The same for a part that holds such a test itself.
pub const PART_WITH_A_TEST: &str = "This part starts at the origin on its own, so other parts will not line up with it. Is something cut there already? Then move the roll to a clean spot first.";

/// The same for a job that fits only without a test that was cut already.
pub const STARTS_ON_A_TEST: &str = "A test was cut on this roll already, and this job starts at the origin too. Move the roll to a clean spot first.";

/// The start check's line of a whole job that lies on a roll where Layout
/// has it, when the head goes back to the origin after it
/// ([`FrozenJob::goes_back`]).
pub const GOES_BACK: &str = "The head goes back to the start after this job. Sending the same design again cuts over it, so move the design or the roll first.";

/// What the start check says of where `job` starts on a roll.
fn start_line(job: &FrozenJob) -> Option<&'static str> {
    match (job.on_its_own, job.part_of_a_job, job.without_a_test) {
        (true, _, true) => Some(PART_WITH_A_TEST),
        (true, _, false) => Some(STARTS_ON_ITS_OWN),
        (false, true, true) => Some(PART_AFTER_A_TEST),
        (false, true, false) => Some(PART_OF_A_JOB),
        (false, false, true) => Some(STARTS_ON_A_TEST),
        (false, false, false) if job.goes_back => Some(GOES_BACK),
        (false, false, false) => job.moved.then_some(STARTS_AT_ORIGIN),
    }
}

/// What the start check says of the tool of step `i` of `job`, named when
/// the job has several steps. In a list of `all` steps the runs of a force
/// ladder do not say again what a step before them said.
fn tool_lines(job: &FrozenJob, i: usize, all: bool) -> Vec<String> {
    let step = &job.steps[i];
    let said = |note: &String| {
        all && step.ladder.is_some()
            && job.steps[..i]
                .iter()
                .any(|s| [&s.values_note, &s.tool_note].contains(&&Some(note.clone())))
    };
    [&step.values_note, &step.tool_note]
        .into_iter()
        .flatten()
        .filter(|note| !said(note))
        .map(|note| match job.steps.len() {
            1 => note.clone(),
            _ => format!("{}: {note}", step.step.name),
        })
        .collect()
}

/// The check before step `i` of `job` on the machine `machine` (its name),
/// with `before` what the machine held before the job (for step 0).
pub fn build(
    reason: CheckReason,
    job: &FrozenJob,
    machine: &str,
    connected: bool,
    i: usize,
    before: &Setup,
) -> Check {
    let step = &job.steps[i];
    let before = if i == 0 {
        // A machine remembers no colour, and what this run of FlatCraft
        // happens to know makes no difference.
        Setup {
            material_colour: None,
            ..before.clone()
        }
    } else {
        setup_after(job, i - 1)
    };
    let export = matches!(
        job.profile.protocol,
        flatcraft_device::Protocol::Export { .. }
    );
    // The start check names every hidden step and every step left out;
    // a later check its own step when it is hidden. A cut past the edge of the
    // roll comes first, once for the whole job.
    let tools: Vec<String> = if i == 0 {
        crate::reach::note_of(job)
            .into_iter()
            .chain((0..job.steps.len()).flat_map(|i| tool_lines(job, i, true)))
            .collect()
    } else {
        tool_lines(job, i, false)
    };
    let tool_notes = tools.len();
    let info = if i == 0 {
        (tools.into_iter())
            .chain(
                (job.steps.iter())
                    .filter(|s| s.hidden)
                    .map(|s| hidden_line(&s.step.name)),
            )
            .chain(job.left_out.iter().map(|n| left_out_line(n)))
            .chain(start_line(job).map(str::to_string))
            .chain(
                (export && job.steps.iter().any(|s| s.ladder.is_some()))
                    .then(|| LADDER_EXPORT_LINE.to_string()),
            )
            .chain((job.mirrored_twice > 0).then(|| crate::mirror::twice_line(job.mirrored_twice)))
            .chain(
                (export
                    && job
                        .steps
                        .iter()
                        .any(|s| s.mirror.is_some_and(|m| m.flips())))
                .then(|| crate::mirror::EXPORT_LINE.to_string()),
            )
            .collect()
    } else {
        let usb = matches!(
            job.profile.transport,
            flatcraft_device::TransportSpec::Usb { .. }
        );
        // A USB job holds its connection across the steps.
        (tools.into_iter())
            .chain((step.hidden).then(|| hidden_line(&step.step.name)))
            .chain(usb.then(|| STAY_ON.to_string()))
            .collect()
    };
    Check {
        // The runner counts.
        number: 0,
        reason,
        job: job.name.clone(),
        machine: machine.to_string(),
        model: job.profile.model.clone(),
        connected,
        blocked: None,
        untested: matches!(
            job.profile.transport,
            flatcraft_device::TransportSpec::Usb { .. }
        ) && !job.profile.tested,
        test_machine: job.profile.transport == flatcraft_device::TransportSpec::Test,
        send_only: job.profile.is_send_only(),
        step_index: i,
        step_count: job.steps.len(),
        step_name: step.step.name.clone(),
        mat: job.mat.clone(),
        mat_stays_loaded: i > 0 && job.steps[i - 1].step.mat_stays_loaded,
        material: step.material.clone(),
        material_colour: step.step.material_colour,
        values: values_line(step),
        panel: step.panel.clone(),
        source: step.source,
        speed: step.speed,
        force: step.force,
        passes: step.passes,
        tool: step.tool.clone(),
        names_tool: step.tool.tool() != Tool::Blade
            || step.tool.name().is_some()
            || step.tool.setting().is_some()
            || !crate::materials::caps_only_if_said(&job.profile),
        hand_actions: hand_actions(&before, job, i),
        machine_changes: machine_changes(&before, job, i),
        note: step.step.note.clone(),
        hidden: step.hidden,
        info,
        tool_notes,
        // An export is written the right way round: its line says how to
        // mirror it in the other app instead.
        mirror: step.mirror.filter(|m| m.flips() && !export),
        changed_since: Vec::new(),
    }
}

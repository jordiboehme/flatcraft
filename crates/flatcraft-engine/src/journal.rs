//! The Journal's filters, text search and sort over the entries of
//! [`cutlog::read_all`], and "Use these settings" ([`use_plan`]). No
//! clock, no file: nothing here reads the clock, the time zone or a file;
//! the caller passes `now` and the zone, and `use_plan` reads only the
//! session it is given.

use crate::cutlog::{CutEntry, CutLanguage, JobEnd, LoggedStep, Target};
use crate::jobs::StepState;
use crate::session::Session;
use flatcraft_core::document::{Document, StepId, Tool};
use flatcraft_materials::record::CutResult;
use std::cmp::Ordering;

/// When a job was sent, by its day in the caller's time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum When {
    #[default]
    Any,
    Today,
    /// This week, which starts on Monday.
    ThisWeek,
    ThisMonth,
    ThisYear,
    /// Both days count.
    Range {
        from: jiff::civil::Date,
        to: jiff::civil::Date,
    },
}

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndKind {
    Done,
    Failed,
    Stopped,
    CancelledAtPlotter,
}

/// How a job was rated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RatingKind {
    /// At least one step or square was rated.
    Rated,
    NotRated,
    /// Rated, and every rated step of the design worked.
    Good,
    /// Rated, and a rated step of the design did not work.
    NotGood,
}

/// A cut of a design, or a test cut (an offset series or a force ladder).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Designs,
    Calibration,
}

/// What to sort by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    When,
    Document,
    Machine,
    /// By the entry's material name only, not its steps' materials.
    Material,
    End,
    Rating,
}

/// A sort: the column and its direction. The default is newest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub by: SortBy,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort {
            by: SortBy::When,
            descending: true,
        }
    }
}

/// What the Journal shows: an entry must pass every part that is set.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Every word must be found, in any case, in the document name, a
    /// material name (the entry's or a step's), the machine name, the
    /// rating note, the recipe name or a note.
    pub text: String,
    pub when: When,
    /// A [`machine_name`].
    pub machine: Option<String>,
    /// A material id, the entry's or a step's.
    pub material: Option<String>,
    pub end: Option<EndKind>,
    pub rating: Option<RatingKind>,
    pub kind: Option<Kind>,
    /// Jobs on the test machine show only when true.
    pub developer: bool,
    /// Only the jobs kept as a recipe.
    pub recipes_only: bool,
}

/// How the job ended. An entry without `end` counts as Done: 0.1.0 wrote
/// no `end` and logged only a send that finished, and every entry the job
/// runner writes since 0.2.0 has one.
pub fn end_kind(e: &CutEntry) -> EndKind {
    match e.end {
        Some(JobEnd::Stopped) => EndKind::Stopped,
        Some(JobEnd::CancelledAtPlotter) => EndKind::CancelledAtPlotter,
        Some(JobEnd::Failed { .. }) => EndKind::Failed,
        Some(JobEnd::Done) | None => EndKind::Done,
    }
}

/// The machine's name then, else the plotter's.
pub fn machine_name(e: &CutEntry) -> &str {
    e.machine.as_deref().unwrap_or(&e.plotter)
}

/// The entry's material id, then each step's, without repeats.
pub fn material_ids(e: &CutEntry) -> Vec<&str> {
    let mut ids: Vec<&str> = Vec::new();
    for id in std::iter::once(e.material_id.as_str())
        .chain(e.steps.iter().map(|s| s.material_id.as_str()))
    {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// A calibration cut, or a job whose every step is a run of a force
/// ladder.
pub fn kind(e: &CutEntry) -> Kind {
    if e.is_calibration() || (!e.steps.is_empty() && (0..e.steps.len()).all(|i| e.of_a_ladder(i))) {
        Kind::Calibration
    } else {
        Kind::Designs
    }
}

/// Whether the job's cut worked: `Some(true)` when it was rated and every
/// rated step that is not a ladder run worked. `None` when it was not
/// rated, or only ladder squares were (those are tries, not the cut).
pub fn good(e: &CutEntry) -> Option<bool> {
    let rating = e.rating.as_ref()?;
    let mut rated = rating
        .steps
        .iter()
        .filter(|(i, _)| !e.of_a_ladder(*i as usize))
        .peekable();
    rated.peek()?;
    Some(rated.all(|(_, r)| *r == CutResult::Worked))
}

/// The steps of the job as the Journal shows them: a force ladder counts
/// once (its first run). An entry without steps (the old shape) gives one
/// step built from its own fields.
///
/// The values are as logged. For an HPGL job (`language`) the speed and
/// force are the material's, not what was sent.
pub fn logged_steps(e: &CutEntry) -> Vec<LoggedStep> {
    if e.steps.is_empty() {
        return vec![LoggedStep {
            name: "Cut".into(),
            tool: flatcraft_core::document::Tool::Blade,
            material_id: e.material_id.clone(),
            material: e.material.clone(),
            speed: e.speed,
            force: e.force,
            passes: e.passes,
            state: match end_kind(e) {
                EndKind::Failed => StepState::Failed,
                EndKind::Stopped | EndKind::CancelledAtPlotter => StepState::Stopped,
                EndKind::Done => StepState::Done,
            },
            blade: e.blade.clone(),
            blade_depth: e.blade_depth,
            cut_intent: e.cut_intent,
            ladder: None,
            step_id: None,
            material_type: String::new(),
            bounds: None,
            material_colour: None,
            cut_mm: None,
            blade_cut_m: None,
            blade_name: None,
        }];
    }
    let mut seen: Vec<u32> = Vec::new();
    e.steps
        .iter()
        .filter(|s| match (s.ladder, s.step_id) {
            (Some(_), Some(id)) => {
                let first = !seen.contains(&id);
                seen.push(id);
                first
            }
            _ => true,
        })
        .cloned()
        .collect()
}

/// The indexes into `entries` that pass `filter`, in `sort` order, the
/// recipes first (each group in `sort` order). `now` and `tz` give
/// "today"; an entry's day is its date in `tz`.
pub fn select(
    entries: &[CutEntry],
    filter: &Filter,
    sort: Sort,
    now: jiff::Timestamp,
    tz: &jiff::tz::TimeZone,
) -> Vec<usize> {
    let today = tz.to_datetime(now).date();
    let words: Vec<String> = filter
        .text
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let mut picked: Vec<usize> = (0..entries.len())
        .filter(|&i| passes(&entries[i], filter, &words, today, tz))
        .collect();
    picked.sort_by(|&a, &b| {
        let (a, b) = (&entries[a], &entries[b]);
        // Recipes first, whatever the direction.
        let recipes = b.recipe.is_some().cmp(&a.recipe.is_some());
        let primary = compare(a, b, sort.by);
        let primary = if sort.descending {
            primary.reverse()
        } else {
            primary
        };
        // The tie-break does not flip with the direction.
        recipes
            .then(primary)
            .then_with(|| b.date.cmp(&a.date))
            .then_with(|| a.id.cmp(&b.id))
    });
    picked
}

fn passes(
    e: &CutEntry,
    f: &Filter,
    words: &[String],
    today: jiff::civil::Date,
    tz: &jiff::tz::TimeZone,
) -> bool {
    (f.developer || e.target != Target::Test)
        && when_matches(e, f.when, today, tz)
        && f.machine.as_deref().is_none_or(|m| machine_name(e) == m)
        && f.material
            .as_deref()
            .is_none_or(|m| material_ids(e).contains(&m))
        // A job that was only saved as a file did not end on a plotter.
        && f.end.is_none_or(|k| end_kind(e) == k && !e.is_saved_file())
        && f.rating.is_none_or(|k| rating_matches(e, k))
        && f.kind.is_none_or(|k| kind(e) == k)
        && (!f.recipes_only || e.recipe.is_some())
        && text_matches(e, words)
}

fn when_matches(
    e: &CutEntry,
    when: When,
    today: jiff::civil::Date,
    tz: &jiff::tz::TimeZone,
) -> bool {
    if when == When::Any {
        return true;
    }
    let Ok(ts) = e.date.parse::<jiff::Timestamp>() else {
        return false;
    };
    let day = tz.to_datetime(ts).date();
    match when {
        When::Any => true,
        When::Today => day == today,
        When::ThisWeek => {
            let back = i64::from(today.weekday().to_monday_zero_offset());
            let Ok(monday) = today.checked_sub(jiff::Span::new().days(back)) else {
                return false;
            };
            let sunday = monday
                .checked_add(jiff::Span::new().days(6))
                .unwrap_or(today);
            (monday..=sunday).contains(&day)
        }
        When::ThisMonth => day.year() == today.year() && day.month() == today.month(),
        When::ThisYear => day.year() == today.year(),
        When::Range { from, to } => (from..=to).contains(&day),
    }
}

fn rated(e: &CutEntry) -> bool {
    e.rating.as_ref().is_some_and(|r| !r.steps.is_empty())
}

fn rating_matches(e: &CutEntry, k: RatingKind) -> bool {
    match k {
        RatingKind::Rated => rated(e),
        RatingKind::NotRated => !rated(e),
        RatingKind::Good => good(e) == Some(true),
        RatingKind::NotGood => good(e) == Some(false),
    }
}

/// What a design without a file is called, never [`crate::job::DEFAULT_NAME`].
pub const UNSAVED: &str = "Unsaved design";

/// What follows the engine's name of a job of a design without a file
/// ([`crate::job::DEFAULT_NAME`]): "" or "-selection" (Send selected only);
/// `None` for a job named after its file.
pub fn default_rest(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(crate::job::DEFAULT_NAME)?;
    (rest.is_empty() || rest == "-selection").then_some(rest)
}

/// [`UNSAVED`] for the engine's name `rest` follows ([`default_rest`]).
pub fn unsaved_name(rest: &str) -> String {
    if rest.is_empty() {
        UNSAVED.to_string()
    } else {
        format!("{UNSAVED} (selection)")
    }
}

/// The name a person sees for a job of the design `name`: [`UNSAVED`] for
/// the engine's own name of a design without a file, else `name`.
pub fn person_name(name: &str, has_file: bool) -> String {
    match default_rest(name) {
        Some(rest) if !has_file => unsaved_name(rest),
        _ => name.to_string(),
    }
}

/// The name of the design of `e` ([`person_name`]).
pub fn design_name(e: &CutEntry) -> String {
    person_name(&e.document, e.path.is_some())
}

fn text_matches(e: &CutEntry, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let mut hay = String::new();
    let mut add = |t: &str| {
        hay.push_str(&t.to_lowercase());
        hay.push('\n');
    };
    // As the person sees it, and as the log has it.
    add(&design_name(e));
    add(&e.document);
    add(&e.material);
    for s in &e.steps {
        add(&s.material);
    }
    add(machine_name(e));
    if let Some(r) = &e.rating {
        add(&r.note);
    }
    if let Some(name) = &e.recipe {
        add(name);
    }
    for n in &e.notes {
        add(&n.text);
    }
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// The order of `a` and `b` by one column, ascending.
fn compare(a: &CutEntry, b: &CutEntry, by: SortBy) -> Ordering {
    match by {
        SortBy::When => a.date.cmp(&b.date),
        SortBy::Document => design_name(a)
            .to_lowercase()
            .cmp(&design_name(b).to_lowercase()),
        SortBy::Machine => machine_name(a)
            .to_lowercase()
            .cmp(&machine_name(b).to_lowercase()),
        SortBy::Material => a.material.to_lowercase().cmp(&b.material.to_lowercase()),
        SortBy::End => end_rank(a).cmp(&end_rank(b)),
        SortBy::Rating => rating_rank(a).cmp(&rating_rank(b)),
    }
}

fn end_rank(e: &CutEntry) -> u8 {
    match end_kind(e) {
        EndKind::Done => 0,
        EndKind::Failed => 1,
        EndKind::Stopped => 2,
        EndKind::CancelledAtPlotter => 3,
    }
}

/// Not rated (and rated only on ladder squares), then not good, then
/// Worked.
fn rating_rank(e: &CutEntry) -> u8 {
    match good(e) {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }
}

// ---------------------------------------------------------------- use

/// What "Use these settings" does to the open document: `params` for
/// `steps.apply`, the settings it leaves out (one plain line each, for the
/// toast) and how many steps it changes.
#[derive(Debug, Clone, PartialEq)]
pub struct UsePlan {
    /// `{steps: [{id, material_id?, speed?, force?, passes?,
    /// blade_setting?}]}`; a step that gets nothing is not in it.
    pub params: serde_json::Value,
    pub left_out: Vec<String>,
    /// The items in `params`.
    pub applied: usize,
}

/// The steps of `doc` a send would run, in cut order, by the rule of
/// [`crate::jobs::freeze`]: a step that is empty, or holds only bridges or
/// hidden, skipped or greyed objects, is left out. With no step to run,
/// the primary step.
pub fn cutting_steps(doc: &Document) -> Vec<StepId> {
    let left = crate::offset::links::left_out(doc);
    let run: Vec<StepId> = doc
        .job
        .steps
        .iter()
        .filter(|st| crate::jobs::freeze::holds_a_cut(doc, &left, st))
        .map(|st| st.id)
        .collect();
    if run.is_empty() {
        vec![doc.job.primary().id]
    } else {
        run
    }
}

/// Plans the settings of the job `entry` for the active document: logged
/// step `i` goes onto `cutting_steps(doc)[i]` (step ids are not used: every
/// document starts at step 1). Per step: the material when the material
/// database still knows it; speed, force and passes when inside the
/// plotter's ranges; the blade depth as the blade setting only where the
/// document's step has one (never on a pen step). An HPGL job's speed and
/// force are never put back: the cutter's panel sets them. Nor are those of
/// a step the job ran with the other tool, and of a force ladder the force:
/// it had several. Speed, force, passes and blade setting of another blade than the
/// step has now stay out too, as in [`crate::recall::use_params`].
/// Everything left out gets a line that names it.
///
/// Refused when the job and the document have a different number of steps.
pub fn use_plan(s: &Session, entry: &CutEntry) -> Result<UsePlan, String> {
    let doc = &s.doc().document;
    let logged = logged_steps(entry);
    let steps = cutting_steps(doc);
    if logged.len() != steps.len() {
        return Err(format!(
            "This job had {} steps and the open document has {}, so FlatCraft cannot tell which settings go where.",
            logged.len(),
            steps.len()
        ));
    }
    let plotter = s.plan_plotter().map_err(|e| e.to_string())?;
    let machine = s
        .destination(s.doc().id())
        .ok()
        .and_then(|to| to.machine_id().cloned());
    let hpgl = entry.language == CutLanguage::Hpgl;
    let [passes_lo, passes_hi] = plotter.passes_range;
    let passes_range = [passes_lo.max(1), passes_hi];
    let mut items = Vec::new();
    let mut left_out = Vec::new();
    for (l, id) in logged.iter().zip(steps) {
        let step = doc
            .job
            .step(id)
            .expect("cutting_steps gives ids of doc.job.steps");
        let mut item = serde_json::Map::new();
        let mut put = |what: &str, value: u32, [lo, hi]: [u32; 2], left_out: &mut Vec<String>| {
            if (lo..=hi).contains(&value) {
                item.insert(what.into(), value.into());
            } else {
                left_out.push(format!(
                    "{what} {value} on step {} (this plotter takes {lo} to {hi})",
                    l.name
                ));
            }
        };
        let range = |r: [u8; 2]| [u32::from(r[0]), u32::from(r[1])];
        // The values of one blade do not carry over to another.
        let blades = (l.tool == Tool::Blade && step.tool == Tool::Blade)
            .then(|| s.blade_of_cut(step, &plotter, machine.as_ref()))
            .flatten()
            .zip(l.blade.as_ref())
            .and_then(|(now, was)| {
                s.two_blades((entry.machine_id.as_ref(), was), (machine.as_ref(), &now))
            })
            .map(|(was, now)| format!("the job cut with {was}, this step cuts with {now}"));
        let depth = l
            .blade_depth
            .filter(|_| step.tool != Tool::Pen && step.blade_setting.is_some())
            .filter(|_| s.numbered_cap(step, &plotter, machine.as_ref()))
            .filter(|_| l.blade.is_some());
        if hpgl {
            // The VS belongs to the preset, and the step's speed is
            // another unit.
            left_out.push(format!(
                "speed and force on step {} (set on the cutter's panel)",
                l.name
            ));
        } else if l.tool != step.tool {
            let tools = match l.tool {
                Tool::Pen => "the job drew it with a pen, this design cuts it with a blade",
                Tool::Blade => "the job cut it with a blade, this design draws it with a pen",
            };
            left_out.push(format!("speed and force on step {} ({tools})", l.name));
        } else if let Some(blades) = &blades {
            let what = match depth {
                Some(_) => "speed, force, passes and blade setting",
                None => "speed, force and passes",
            };
            left_out.push(format!("{what} on step {} ({blades})", l.name));
        } else {
            put(
                "speed",
                u32::from(l.speed),
                range(plotter.speed_range),
                &mut left_out,
            );
            if l.ladder.is_some() {
                left_out.push(format!(
                    "force on step {} (a force ladder tries several, so there is no one force to put back)",
                    l.name
                ));
            } else {
                put(
                    "force",
                    u32::from(l.force),
                    range(plotter.force_range),
                    &mut left_out,
                );
            }
        }
        match &blades {
            None => put("passes", l.passes, passes_range, &mut left_out),
            // Named with speed and force, which an HPGL job has not.
            Some(blades) if hpgl => {
                let what = match depth {
                    Some(_) => "passes and blade setting",
                    None => "passes",
                };
                left_out.push(format!("{what} on step {} ({blades})", l.name));
            }
            Some(_) => {}
        }
        if !l.material_id.is_empty() {
            if s.materials.data.material_ref(&l.material_id).is_some() {
                item.insert("material_id".into(), l.material_id.clone().into());
            } else {
                let name = if l.material.is_empty() {
                    &l.material_id
                } else {
                    &l.material
                };
                left_out.push(format!("material {name} (not there any more)"));
            }
        }
        if let Some(depth) = depth.filter(|_| blades.is_none()) {
            if (1..=10).contains(&depth) {
                item.insert("blade_setting".into(), depth.into());
            } else {
                left_out.push(format!(
                    "blade {depth} on step {} (this plotter takes 1 to 10)",
                    l.name
                ));
            }
        }
        if !item.is_empty() {
            item.insert("id".into(), id.0.into());
            items.push(serde_json::Value::Object(item));
        }
    }
    Ok(UsePlan {
        applied: items.len(),
        params: serde_json::json!({ "steps": items }),
        left_out,
    })
}

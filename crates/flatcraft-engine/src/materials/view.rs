//! The material database as Materials and agents read it: the
//! list rows, one material's detail, the type envelopes of the graph, and
//! the force ladder (spec Part 5 and Part 8).

use std::collections::BTreeSet;

use flatcraft_core::document::{ObjectId, Step, StepId, Tool};
use flatcraft_core::test_pattern::{Ladder, PatternSize, PatternTest, TestPattern};
use flatcraft_device::profile::PlotterProfile;
use flatcraft_materials::facts::{Band, CutIntent, MatTack, MaterialGroup};
use flatcraft_materials::layers::{Kind, MaterialRef};
use flatcraft_materials::mapping::Mapping;
use flatcraft_materials::observe::{ObsContext, ObsSource, Observation, PoolKey, observations};
use flatcraft_materials::record::{CutResult, OwnRecord, RecordCut, RecordOrigin, ResultRecord};
use flatcraft_materials::resolved::pool_weights;
use flatcraft_materials::setting::{Setting, SettingState, type_setting_hint};
use flatcraft_materials::suggest::{
    Confidence, EnvelopeRect, Suggestion, envelope, ladder_bounds, ladder_step,
};
use flatcraft_materials::{Materials, Timestamp};
use kurbo::Point;
use serde::Serialize;

use super::Target;
use crate::commands::profile_error;
use crate::commands::tools::PlaceParam;
use crate::destination::Destination;
use crate::machines::MachineId;
use crate::session::{CommandError, Session};

/// Why a force ladder cannot be added: the job's plotter is an export.
pub const LADDER_NEEDS_MACHINE: &str =
    "A force ladder needs a machine FlatCraft drives. Pick a machine in the job first.";

/// The name of the step a force ladder goes into.
pub const LADDER_STEP: &str = "Force ladder";

/// Which rows the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    Everything,
    /// Only materials with "Your setting" on the machine.
    HasMySetting,
    /// Only materials with an own worked cut on the machine.
    TriedHere,
    /// Only materials whose suggestion is still the starting guess.
    StartingGuessesOnly,
}

/// What the list is asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowQuery {
    /// Matches brand, product, type, aliases, region and datasheet id,
    /// ignoring case and accents ([`Materials::matches`]). Empty: all.
    pub query: String,
    /// Only this type and its products.
    pub type_id: Option<String>,
    /// Only products of this brand (case and accents ignored).
    pub brand: Option<String>,
    /// The person's machine the values are for; `None`: the machine of the
    /// active document's plotter.
    pub machine: Option<MachineId>,
    pub shown: Shown,
}

/// One row of the list: a type or a product.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub id: String,
    pub kind: Kind,
    /// Made by the person.
    pub own: bool,
    /// A product's brand; `None` for a type ("Any").
    pub brand: Option<String>,
    /// A product's name for people ("ORACAL 651 (EU)"); `None` for a type.
    pub product: Option<String>,
    pub type_id: String,
    pub type_name: String,
    pub group: MaterialGroup,
    /// The name of the blade the numbers are for
    /// ([`Session::blade_of_material`]), on a machine with several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blade: Option<String>,
    /// "Your setting" on the machine.
    pub setting: Option<Setting>,
    /// FlatCraft's suggestion on the machine (main pool).
    pub suggestion: Option<Suggestion>,
    /// The suggestion wants more (or less) than the machine can do.
    pub clipped: bool,
    pub thickness: Option<Band>,
    pub backing: bool,
    pub mat_tack: MatTack,
}

/// One rated cut of a material, for the detail panel and the graph.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CutPoint {
    pub source: ObsSource,
    pub own: bool,
    /// "YYYY-MM".
    pub month: String,
    /// Own cuts only: the exact time (RFC 3339), for the hover day.
    pub at: Option<String>,
    /// Own cuts only: the name of the machine it was cut on.
    pub machine_name: Option<String>,
    /// The machine model's short name ("Cameo 2"), else its id.
    pub machine_model: String,
    pub raw: RecordCut,
    pub blade_depth: Option<u8>,
    pub intent: CutIntent,
    pub grams: Option<f64>,
    pub mm_s: Option<f64>,
    /// Cut on another machine model: its force came through grams.
    pub translated: bool,
    /// The force lies outside the measured anchors.
    pub extrapolated: bool,
    /// Comparable to the main pool: it goes into its fit.
    pub in_pool: bool,
    /// The person left it out of the fit.
    pub hidden: bool,
    pub origin: RecordOrigin,
}

/// One material with everything the detail panel shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Detail {
    pub material: MaterialRef,
    pub tips: String,
    /// The person's notes on it.
    pub notes: String,
    /// The name of the blade the numbers are for
    /// ([`Session::blade_of_material`]), on a machine with several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blade: Option<String>,
    /// "Your setting" on the machine.
    pub setting: SettingState,
    /// On a cutter whose panel sets the force: what to set there
    /// ([`Session::panel_line`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
    /// A product without a setting whose type has one: "You have a setting
    /// for Adhesive vinyl (permanent): speed 5, force 10."
    pub type_hint: Option<String>,
    /// The suggestion per pool, the main pool (the one a job uses) first.
    pub pools: Vec<(PoolKey, Option<Suggestion>)>,
    /// Own cuts that contradict each other, as one line.
    pub disagree: Option<String>,
    /// An own product a shipped one matches: the offer to link it.
    pub link_offer: Option<String>,
    /// Own first, then reports, the hidden ones at the end.
    pub cuts: Vec<CutPoint>,
    /// How many cuts are hidden.
    pub hidden: usize,
}

fn unknown_machine(id: &MachineId) -> CommandError {
    CommandError::NotFound(format!(
        "There is no machine \"{}\". machines.list lists the machines.",
        id.0
    ))
}

/// The material `id`, or NotFound with the pointer to `materials.list`.
pub fn material_or_not_found(s: &Session, id: &str) -> Result<MaterialRef, CommandError> {
    s.materials.data.material_ref(id).ok_or_else(|| {
        CommandError::NotFound(format!(
            "There is no material \"{id}\". materials.list lists the materials."
        ))
    })
}

/// The plotter a view is for: the plotter preset of `machine`, else the one
/// of [`view_of`]. An unknown machine is NotFound.
pub fn plotter_for(
    s: &Session,
    machine: Option<&MachineId>,
) -> Result<PlotterProfile, CommandError> {
    Ok(view_of(s, machine)?.plotter)
}

/// What a view is for: `machine` with its own preset, else where the job of
/// the active document goes ([`Session::destination`]), also when that is
/// `machine`.
fn view_of(s: &Session, machine: Option<&MachineId>) -> Result<Destination, CommandError> {
    let doc = s.doc().id();
    let goes = s.goes_to(doc).machine;
    let Some(id) = machine.filter(|m| goes.as_ref() != Some(*m)) else {
        return s.destination(doc);
    };
    let m = s.machines.get(id).ok_or_else(|| unknown_machine(id))?;
    Ok(Destination {
        machine: Some(m.clone()),
        plotter: s.profiles.plotter(&m.profile_id).map_err(profile_error)?,
    })
}

/// True when an own record of the cut log has a worked cut of `material`
/// on the person's machine `machine_id` ("Tried on this machine").
pub(super) fn worked_here(
    m: &Materials,
    records: &[OwnRecord],
    material: &str,
    machine_id: &str,
) -> bool {
    !machine_id.is_empty()
        && records.iter().any(|r| {
            r.local.machine_id == machine_id
                && m.canonical(&r.local.material) == m.canonical(material)
                && r.record.cut.iter().any(|c| c.result == CutResult::Worked)
        })
}

/// The blade the rows and the details of the material `id` on `machine` are
/// for ([`Session::blade_of_material`]). `None` when FlatCraft has no numbers
/// for it.
pub fn blade_shown(s: &Session, id: &str, machine: &MachineId) -> Option<super::MaterialBlade> {
    let to = view_of(s, Some(machine)).ok()?;
    s.blade_of_material(id, &to.plotter, to.machine_id())
}

/// The rows of the list for `q`, in the order of the window: the type
/// groups in their order, then the type, the type before its products,
/// then brand and product. Linked own products are left out: they count
/// as their shipped product.
pub fn rows(s: &Session, q: &RowQuery) -> Vec<Row> {
    let data = &s.materials.data;
    let to = view_of(s, q.machine.as_ref()).ok();
    let machine = to.as_ref().and_then(Destination::machine_id);
    let plotter = to.as_ref().map(|to| &to.plotter);
    let own_id = plotter.and_then(|p| s.target(p, machine)?.own);
    let log = s.cut_log();
    let types = data.types();
    let brand = q.brand.as_deref().map(flatcraft_materials::layers::fold);
    let mut out: Vec<Row> = types
        .iter()
        .cloned()
        .chain(data.products())
        .filter(|m| !(m.own && data.own.links.contains_key(&m.id)))
        .filter(|m| q.type_id.as_ref().is_none_or(|t| &m.type_id == t))
        .filter(|m| {
            brand.as_ref().is_none_or(|b| {
                m.brand
                    .as_deref()
                    .is_some_and(|x| flatcraft_materials::layers::fold(x) == *b)
            })
        })
        .filter(|m| data.matches(&m.id, &q.query))
        .map(|m| {
            let target = plotter.and_then(|p| s.material_target(&m.id, p, machine));
            let setting = (target.as_ref())
                .and_then(|t| Some(s.setting_with(&m.id, t.own.as_ref()?, &t.blade, None)))
                .and_then(|st| match st {
                    SettingState::Active(set) => Some(set),
                    _ => None,
                });
            let suggestion = plotter.and_then(|p| s.suggestion(&m.id, machine, p, None));
            let type_name = types
                .iter()
                .find(|t| t.id == m.type_id)
                .map_or_else(|| m.type_id.clone(), |t| t.name.clone());
            Row {
                product: (m.kind == Kind::Product).then(|| m.display_name()),
                clipped: suggestion.as_ref().is_some_and(|x| x.clip.is_some()),
                thickness: m.facts.thickness_um,
                backing: m.facts.backing,
                mat_tack: m.facts.mat_tack,
                id: m.id,
                kind: m.kind,
                own: m.own,
                brand: m.brand,
                type_id: m.type_id,
                type_name,
                group: m.group,
                blade: target.as_ref().and_then(|t| s.name_among_several(t)),
                setting,
                suggestion,
            }
        })
        .filter(|r| match q.shown {
            Shown::Everything => true,
            Shown::HasMySetting => r.setting.is_some(),
            Shown::TriedHere => worked_here(
                data,
                log.records(),
                &r.id,
                own_id.as_ref().map_or("", |o| o.0.as_str()),
            ),
            Shown::StartingGuessesOnly => r
                .suggestion
                .as_ref()
                .is_some_and(|x| x.confidence == Confidence::StartingGuess),
        })
        .collect();
    let group_index = |g: MaterialGroup| MaterialGroup::ALL.iter().position(|x| *x == g);
    out.sort_by(|a, b| {
        (
            group_index(a.group),
            &a.type_name,
            a.kind == Kind::Product,
            &a.brand,
            &a.product,
        )
            .cmp(&(
                group_index(b.group),
                &b.type_name,
                b.kind == Kind::Product,
                &b.brand,
                &b.product,
            ))
    });
    out
}

/// "once", "twice", "3 times".
fn times(n: usize) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

/// The line when the person's own cuts in the pool contradict each other:
/// one force that worked and was too shallow (or too deep). The lowest
/// such force is named.
fn disagree(cuts: &[Observation]) -> Option<String> {
    let own: Vec<&Observation> = cuts.iter().filter(|o| o.own && !o.hidden).collect();
    let forces: BTreeSet<u8> = own.iter().map(|o| o.raw.force).collect();
    forces.into_iter().find_map(|f| {
        let count = |r: CutResult| {
            own.iter()
                .filter(|o| o.raw.force == f && o.result == r)
                .count()
        };
        let worked = count(CutResult::Worked);
        let (n, how) = match (count(CutResult::TooShallow), count(CutResult::TooDeep)) {
            (0, 0) => return None,
            (n, 0) => (n, "shallow"),
            (0, n) => (n, "deep"),
            (a, b) if a >= b => (a, "shallow"),
            (_, b) => (b, "deep"),
        };
        (worked > 0).then(|| {
            format!(
                "Your cuts disagree: force {f} worked {} and was too {how} {}. A new blade, a different roll?",
                times(worked),
                times(n)
            )
        })
    })
}

/// The record an observation came from: an own record of the cut log or
/// a report of a read-only tree.
fn record_of<'a>(
    data: &'a Materials,
    own: &'a [OwnRecord],
    source: &ObsSource,
) -> Option<(&'a ResultRecord, Option<&'a OwnRecord>)> {
    match source {
        ObsSource::Own { record_id, .. } => own
            .iter()
            .find(|r| r.local.id == *record_id)
            .map(|r| (&r.record, Some(r))),
        ObsSource::Report { file_id, .. } => data
            .read_only
            .iter()
            .flat_map(|d| d.reports.iter())
            .find(|r| r.file_id == *file_id)
            .map(|r| (&r.record, None)),
    }
}

impl Session {
    fn cut_point(
        &self,
        o: &Observation,
        in_pool: bool,
        own: &[OwnRecord],
        t: &Target,
    ) -> Option<CutPoint> {
        let data = &self.materials.data;
        let (record, mine) = record_of(data, own, &o.source)?;
        let machine_name = match &o.source {
            ObsSource::Own { machine_id, .. } => self
                .machines
                .get(&MachineId(machine_id.clone()))
                .map(|m| m.name.clone()),
            ObsSource::Report { .. } => None,
        };
        Some(CutPoint {
            source: o.source.clone(),
            own: o.own,
            month: record.date.clone(),
            at: mine.map(|r| r.local.at.clone()),
            machine_name,
            machine_model: data
                .machine(&o.machine)
                .map_or_else(|| o.machine.clone(), |m| m.short_name().to_string()),
            raw: o.raw.clone(),
            blade_depth: record.blade_depth,
            intent: record.cut_intent,
            grams: Some(o.x.exp()),
            mm_s: o.speed_mm_s,
            translated: o.machine != t.file.id,
            extrapolated: o.extrapolated,
            in_pool,
            hidden: o.hidden,
            origin: record.origin,
        })
    }
}

/// One material on the person's `machine` (else the machine of the active
/// document's plotter): its facts, tips and notes, "Your setting", the
/// suggestion per pool and the rated cuts, all for the blade a job without a
/// picked one cuts it with. On an export plotter only the
/// facts, tips and notes.
pub fn detail(s: &Session, id: &str, machine: Option<&MachineId>) -> Result<Detail, CommandError> {
    let data = &s.materials.data;
    let material = material_or_not_found(s, id)?;
    let to = view_of(s, machine)?;
    let (machine, plotter) = (to.machine_id(), &to.plotter);
    let link_offer = (material.own && material.kind == Kind::Product)
        .then(|| data.link_offer(&material.id))
        .flatten()
        .and_then(|shipped| data.material_ref(&shipped))
        .map(|m| {
            format!(
                "Good news: {} is now in the database. Link yours to it? Your cuts then count for it, and your notes stay.",
                m.display_name()
            )
        });
    let mut d = Detail {
        tips: material.facts.tips.clone(),
        notes: data
            .own
            .notes
            .get(&material.id)
            .cloned()
            .unwrap_or_default(),
        material,
        blade: None,
        setting: SettingState::None,
        panel: s.panel_line(id, plotter),
        type_hint: None,
        pools: Vec::new(),
        disagree: None,
        link_offer,
        cuts: Vec::new(),
        hidden: 0,
    };
    let Some(t) = s.material_target(id, plotter, machine) else {
        return Ok(d);
    };
    d.blade = s.name_among_several(&t);
    // What counts here: its own, or taken over from another model.
    let data = &s.materials.data;
    d.material.start = data.starts_on(t.file, &d.material.start);
    let Some(fm) = s.fit_material(id) else {
        return Ok(d);
    };
    let log = s.cut_log();
    let own_id = t.own.as_ref().map_or("", |o| o.0.as_str());
    if let Some(o) = &t.own {
        d.setting = s.setting_with(id, o, &t.blade, None);
    }
    if d.material.kind == Kind::Product && !matches!(d.setting, SettingState::Active(_)) {
        let type_name = data
            .material_ref(&d.material.type_id)
            .map_or_else(|| d.material.type_id.clone(), |m| m.name);
        d.type_hint = type_setting_hint(
            &crate::materials::setting_records(&log),
            &d.material.type_id,
            &type_name,
            own_id,
            &t.blade,
        );
    }
    let main = s.pool_of(&fm, &t, None, None);
    d.pools
        .push((main.clone(), s.suggestion_in(&fm, &t, &main)));
    let known = s.known(&log, &fm, &t);
    let input = s.fit_input(&known, &t);
    for (key, _) in pool_weights(&input, &fm, &t.blade, fm.facts.cut_intent) {
        if key != main {
            let sug = s.suggestion_in(&fm, &t, &key);
            d.pools.push((key, sug));
        }
    }
    let ctx = ObsContext {
        materials: data,
        own: &known.records,
        hidden: &data.own.hidden,
        this_machine_id: own_id,
        this_model: &t.file.id,
        now: Timestamp::now(),
    };
    let pool = observations(&ctx, &fm, &main);
    d.disagree = disagree(&pool.comparable);
    let mut cuts: Vec<CutPoint> = pool
        .comparable
        .iter()
        .map(|o| (o, true))
        .chain(pool.other.iter().map(|o| (o, false)))
        .filter_map(|(o, in_pool)| s.cut_point(o, in_pool, log.records(), &t))
        .collect();
    // Own first, then reports; the hidden ones at the end.
    cuts.sort_by_key(|c| (c.hidden, !c.own));
    d.hidden = cuts.iter().filter(|c| c.hidden).count();
    d.cuts = cuts;
    Ok(d)
}

/// The graph's envelope of every type on the person's `machine` (else the
/// machine of the active document's plotter), in plot coordinates (mm/s,
/// ln grams): per material of the type (the type and its products) a
/// rectangle from its working range in grams and the speeds of its worked
/// cuts (else its suggested speed plus or minus 10 mm/s), then their hull.
/// Empty for a plotter without a force mapping.
pub fn envelopes(s: &Session, machine: Option<&MachineId>) -> Vec<(String, Vec<(f64, f64)>)> {
    let Ok(to) = view_of(s, machine) else {
        return Vec::new();
    };
    let Some(t) = s.target(&to.plotter, to.machine_id()) else {
        return Vec::new();
    };
    let Some(force) = t.file.force.as_ref().and_then(|a| Mapping::force(a).ok()) else {
        return Vec::new();
    };
    let speed = t.file.speed.as_ref().and_then(|a| Mapping::speed(a).ok());
    let data = &s.materials.data;
    let log = s.cut_log();
    let own_id = t.own.as_ref().map_or("", |o| o.0.as_str());
    let products = data.products();
    data.types()
        .into_iter()
        .map(|ty| {
            let members = std::iter::once(ty.clone())
                .chain(products.iter().filter(|p| p.type_id == ty.id).cloned());
            let rects: Vec<EnvelopeRect> = members
                .filter_map(|m| {
                    let fm = s.fit_material(&m.id)?;
                    let t = s.material_target(&m.id, &to.plotter, to.machine_id())?;
                    let key = s.pool_of(&fm, &t, None, None);
                    let sug = s.suggestion_in(&fm, &t, &key)?;
                    let known = s.known(&log, &fm, &t);
                    let ctx = ObsContext {
                        materials: data,
                        own: &known.records,
                        hidden: &data.own.hidden,
                        this_machine_id: own_id,
                        this_model: &t.file.id,
                        now: Timestamp::now(),
                    };
                    let worked: Vec<f64> = observations(&ctx, &fm, &key)
                        .comparable
                        .iter()
                        .filter(|o| !o.hidden && o.result == CutResult::Worked)
                        .filter_map(|o| o.speed_mm_s)
                        .collect();
                    let (speed_lo, speed_hi) = if worked.is_empty() {
                        let v = sug.speed_mm_s.or_else(|| {
                            speed
                                .as_ref()
                                .map(|m| m.forward(f64::from(sug.speed)).value)
                        })?;
                        ((v - 10.0).max(0.0), v + 10.0)
                    } else {
                        (
                            worked.iter().copied().fold(f64::INFINITY, f64::min),
                            worked.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                        )
                    };
                    let x = |u: u8| force.forward(f64::from(u)).value.ln();
                    Some(EnvelopeRect {
                        speed_lo,
                        speed_hi,
                        x_lo: x(sug.range.0),
                        x_hi: x(sug.range.1),
                    })
                })
                .collect();
            (ty.id, envelope(&rects))
        })
        .collect()
}

/// Why a force ladder cannot use the machine asked for: it is not a
/// machine of the job's plotter.
pub const LADDER_OTHER_MACHINE: &str = "That machine is not the plotter of this job. Pick its plotter in the job first, or leave the machine out.";

/// The plotter a force ladder in the active document is for: the job's
/// plotter, when FlatCraft drives it (it has a material machine), the job
/// has room for one more step, and `machine` (when given) is the one the
/// job goes to. [`add_force_ladder`] and the troubleshooter's ladder fix
/// both ask this.
pub fn ladder_plotter(
    s: &Session,
    machine: Option<&MachineId>,
) -> Result<PlotterProfile, CommandError> {
    let plotter = s.plan_plotter()?;
    if let Some(id) = machine {
        s.machines.get(id).ok_or_else(|| unknown_machine(id))?;
        if s.values_machine(s.doc().id()).as_ref() != Some(id) {
            return Err(CommandError::Refused(LADDER_OTHER_MACHINE.into()));
        }
    }
    if s.target(&plotter, machine).is_none() {
        return Err(CommandError::Refused(LADDER_NEEDS_MACHINE.into()));
    }
    if s.doc().document.job.steps.len() >= flatcraft_core::document::MAX_STEPS {
        return Err(CommandError::Refused(crate::steps::TOO_MANY.into()));
    }
    Ok(plotter)
}

/// [`Ladder::around`] `force` held inside `range`: when the step is too
/// big for the range even with two squares, it shrinks until every
/// square fits ([`Ladder::check`]). Refused with the check's reason when
/// no ladder fits (a range of one force).
pub fn ladder_in_range(force: u8, step: u8, range: [u8; 2]) -> Result<Ladder, CommandError> {
    let mut why = String::new();
    for st in (1..=step.max(1)).rev() {
        let ladder = Ladder::around(force, st, range);
        match ladder.check(range) {
            Ok(()) => return Ok(ladder),
            Err(e) => why = e,
        }
    }
    Err(CommandError::Refused(why))
}

/// The force ladder of [`add_force_ladder`] before it has a place.
struct LadderPlan {
    label: crate::commands::profiles::MaterialLabel,
    pattern: TestPattern,
    /// The page it needs, mm.
    page: kurbo::Vec2,
    /// The step's speed, when the material gives none.
    speed: Option<u8>,
}

/// The page of the force ladder [`add_force_ladder`] would add, mm,
/// refused for the same reasons, except that the mat has no room.
pub fn ladder_page(
    s: &Session,
    id: &str,
    machine: Option<&MachineId>,
    narrow: bool,
) -> Result<kurbo::Vec2, CommandError> {
    plan_ladder(s, id, machine, narrow).map(|p| p.page)
}

/// Adds a force ladder for the material `id` to the active document: a new
/// step named "Force ladder" at the end, with this material and no
/// overrides, its blade picked when the machine has several (the forces are
/// made for it), holding a test pattern with the force ladder alone (test
/// 10) at `place`. The ladder is [`Ladder::around`] the suggestion on the
/// person's `machine` (else the machine of the active document's plotter);
/// without one, [`Ladder::default_for`] the middle of the force range, cut
/// at the lowest speed. With `narrow` it is [`super::narrow_ladder`]'s
/// ladder ("Narrow it down"), refused when there is none. Refused for a
/// plotter without a material machine. Run through the
/// `materials.force_ladder` command it is one undo step.
pub fn add_force_ladder(
    s: &mut Session,
    id: &str,
    machine: Option<&MachineId>,
    place: PlaceParam,
    narrow: bool,
) -> Result<(ObjectId, Ladder), CommandError> {
    let LadderPlan {
        label,
        pattern,
        page,
        speed,
    } = plan_ladder(s, id, machine, narrow)?;
    let ladder = pattern.ladder;
    // Found before anything changes, so a refusal adds nothing.
    let at = match place {
        PlaceParam::FreeSpot => crate::commands::tools::free_spot(s, &pattern, page)?,
        PlaceParam::TopLeft => {
            let area = crate::commands::cutting_area(s)?;
            Point::new(area.x0, area.y0)
        }
    };
    let doc = &s.doc().document;
    let last = doc
        .job
        .steps
        .last()
        .map_or_else(|| doc.job.primary().id, |st| st.id);
    let mut step = doc.job.new_step(last);
    step.name = LADDER_STEP.into();
    crate::commands::profiles::put_label(&mut step, &label);
    step.tool = Tool::Blade;
    ladder_tool(s, &mut step);
    crate::commands::steps::pick_used_blade(s, &mut step)?;
    step.speed = speed;
    step.force = None;
    step.passes = None;
    step.blade_setting = None;
    // The speed is FlatCraft's own for the ladder's blade.
    step.values_for = s.typed_for(&step).filter(|_| step.speed.is_some());
    let step_id = step.id;
    let active = doc.active_step();
    let st = s.doc_mut();
    let document = &mut st.document;
    document.job.steps.push(step);
    // Step ids are used again: the new step starts shown, and the active
    // step stays the one that was active.
    document.step_view.hidden.remove(&step_id);
    document.step_view.active = active;
    let new = document.take_id();
    let mut o = crate::patterns::object::new_object(new, pattern, at);
    o.step = step_id;
    document.objects.push(o);
    st.selection.clear();
    st.selection.insert(new);
    Ok((new, ladder))
}

/// Gives the step `ladder` of a force ladder its blade: the one the person
/// picked for the active step when that one cuts the same material, else none,
/// so its material leads to one ([`Session::tool_of`]).
fn ladder_tool(s: &Session, ladder: &mut Step) {
    let doc = &s.doc().document;
    let active = doc.job.step(doc.active_step());
    let data = &s.materials.data;
    let same =
        |step: &Step| data.canonical(&step.material_id) == data.canonical(&ladder.material_id);
    let picks = |step: &Step| step.tool == Tool::Blade && step.tool_id.is_some();
    match active.filter(|step| picks(step) && same(step)) {
        Some(from) => ladder.take_tool(from),
        None => ladder.forget_tool(),
    }
}

/// The blade id a force ladder of the material `id` in the active document on
/// the person's `machine` is for. Caches of [`super::narrow_ladder`] key on
/// it.
pub fn ladder_blade(s: &Session, id: &str, machine: &MachineId) -> Option<String> {
    let plotter = s.plan_plotter().ok()?;
    ladder_target(s, id, &plotter, Some(machine)).map(|t| t.blade)
}

/// The name of the blade of [`ladder_blade`] when the numbers of the material
/// are for another one ([`Session::blade_of_material`]).
pub fn ladder_other_blade(s: &Session, id: &str, machine: &MachineId) -> Option<String> {
    let plotter = s.plan_plotter().ok()?;
    let t = ladder_target(s, id, &plotter, Some(machine))?;
    let shown = s.material_target(id, &plotter, Some(machine))?;
    (t.blade != shown.blade)
        .then(|| s.name_among_several(&t))
        .flatten()
}

/// A blade a result the person types in can be of ([`result_blades`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ResultBlade {
    /// By the id its cuts have.
    pub id: String,
    pub name: String,
    /// It has no numbered cap to turn.
    pub without_cap: bool,
    /// What FlatCraft suggests for the material with it.
    pub suggestion: Option<Suggestion>,
}

/// The blades of `machine` a result of the material `id` can be of, in the
/// order of its list. Without a list the one that is there.
pub fn result_blades(s: &Session, id: &str, machine: &MachineId) -> Vec<ResultBlade> {
    let Ok(to) = view_of(s, Some(machine)) else {
        return Vec::new();
    };
    let Some(fm) = s.fit_material(id) else {
        return Vec::new();
    };
    let listed = s.machines.get(machine).into_iter().flat_map(|m| &m.tools);
    let mut picks: Vec<Option<String>> = listed
        .filter(|t| t.is_blade())
        .map(|t| Some(t.id.clone()))
        .collect();
    if picks.is_empty() {
        picks.push(None);
    }
    picks
        .into_iter()
        .filter_map(|pick| {
            let mut step = Step::new(StepId(0), "", id);
            step.tool_id = pick;
            let t = s.target_of(&step, &to.plotter, to.machine_id())?;
            Some(ResultBlade {
                name: s.blade_name(Some(machine), &t.blade),
                without_cap: s.cap_range(Some(machine), &t.blade).is_none(),
                suggestion: s.suggestion_in(&fm, &t, &s.pool_of(&fm, &t, None, None)),
                id: t.blade,
            })
        })
        .collect()
}

/// Where the values of a force ladder of the material `id` come from: the
/// machine with the blade the ladder is cut with ([`ladder_tool`]).
pub(super) fn ladder_target<'a>(
    s: &'a Session,
    id: &str,
    plotter: &PlotterProfile,
    machine: Option<&MachineId>,
) -> Option<Target<'a>> {
    let mut step = Step::new(StepId(0), LADDER_STEP, id);
    ladder_tool(s, &mut step);
    s.target_of(&step, plotter, machine)
}

/// The ladder for [`add_force_ladder`] and [`ladder_page`].
fn plan_ladder(
    s: &Session,
    id: &str,
    machine: Option<&MachineId>,
    narrow: bool,
) -> Result<LadderPlan, CommandError> {
    let label = crate::commands::profiles::material_label(s, id)?;
    let plotter = ladder_plotter(s, machine)?;
    let goes = s.goes_to(s.doc().id());
    let machine = machine.or(goes.machine.as_ref());
    let Some(t) = ladder_target(s, &label.id, &plotter, machine) else {
        return Err(CommandError::Refused(LADDER_NEEDS_MACHINE.into()));
    };
    let force = t.file.force.as_ref().and_then(|a| Mapping::force(a).ok());
    let range = plotter.force_range;
    let (ladder, speed) = if narrow {
        // "Narrow it down": step 1 around the less certain edge.
        let ladder = t
            .own
            .clone()
            .and_then(|m| super::narrow_ladder(s, &label.id, &m).ok())
            .ok_or_else(|| CommandError::Refused(super::NOTHING_TO_NARROW.into()))?;
        (ladder, None)
    } else {
        let suggestion = s.fit_material(&label.id).and_then(|m| {
            let key = s.pool_of(&m, &t, None, None);
            s.suggestion_in(&m, &t, &key)
        });
        match (suggestion, force) {
            (Some(sug), Some(map)) => {
                let (lo, hi) = ladder_bounds(sug.grams.ln(), &map);
                (
                    ladder_in_range(sug.force, ladder_step(lo, hi), range)?,
                    None,
                )
            }
            _ => {
                let middle = ((u16::from(range[0]) + u16::from(range[1])) / 2) as u8;
                let ladder = Ladder::default_for(middle, range);
                ladder.check(range).map_err(CommandError::Refused)?;
                (ladder, Some(plotter.speed_range[0]))
            }
        }
    };
    let mut pattern = TestPattern {
        tests: [PatternTest::ForceLadder].into(),
        size: PatternSize::Width(0.0),
        ladder,
    };
    pattern.size = PatternSize::Height(
        crate::patterns::frontier(&pattern.tests, &pattern.ladder).min_height(),
    );
    let (_, layout) = crate::patterns::pattern_svg(&pattern);
    Ok(LadderPlan {
        label,
        pattern,
        page: layout.page,
        speed,
    })
}

/// What the Job card's material lines show for a step: "Your setting" and
/// FlatCraft's suggestion for the step's material on its own (the pool a
/// step without its own passes and blade setting uses, the same as
/// `Snapshot.material_default`), the type's setting for a product without
/// one, and the person's machine they are for.
#[derive(Debug, Clone, PartialEq)]
pub struct JobCardLines {
    pub setting: SettingState,
    pub suggestion: Option<Suggestion>,
    /// "You have a setting for {type}: speed 5, force 10." for a product
    /// without an active setting whose type has one.
    pub type_hint: Option<String>,
    /// The person's machine of `plotter`; `None` on a plotter FlatCraft
    /// does not drive (an export) or without a machine.
    pub machine: Option<MachineId>,
    /// The blade of the step there, by the id its cuts have.
    pub blade: Option<String>,
}

/// [`JobCardLines`] of `step` on `plotter`, resolved as
/// [`Session::resolve_material`] does: the material `step` names here (or
/// its fallback) on the person's `machine`, else on the one of `plotter`.
pub fn job_card_lines(
    s: &Session,
    step: &Step,
    plotter: &PlotterProfile,
    machine: Option<&MachineId>,
) -> JobCardLines {
    let data = &s.materials.data;
    let mut out = JobCardLines {
        setting: SettingState::None,
        suggestion: None,
        type_hint: None,
        machine: None,
        blade: None,
    };
    let Some(m) = crate::materials::step_material(data, step, &s.prefs.default_material) else {
        return out;
    };
    let Some(t) = s.target_of(step, plotter, machine) else {
        return out;
    };
    out.machine = t.own.clone();
    out.blade = t.own.as_ref().map(|_| t.blade.clone());
    let plain = crate::materials::plain_step(step);
    if let Some(own) = &t.own {
        out.setting = s.setting_with(&m.id, own, &t.blade, Some(&plain));
    }
    let key = s.pool_of(&m, &t, None, None);
    out.suggestion = s.suggestion_in(&m, &t, &key);
    if m.kind == Kind::Product && !matches!(out.setting, SettingState::Active(_)) {
        let log = s.cut_log();
        let type_name = data
            .material_ref(&m.type_id)
            .map_or_else(|| m.type_id.clone(), |t| t.name);
        out.type_hint = type_setting_hint(
            &crate::materials::setting_records(&log),
            &m.type_id,
            &type_name,
            t.own.as_ref().map_or("", |o| o.0.as_str()),
            &t.blade,
        );
    }
    out
}

/// "Your setting" (only while it is active) and the suggestion (main pool)
/// of the material `id` with the blade of `step` on the person's `machine`,
/// else the machine of `plotter`. Both `None` on a plotter without a material machine.
pub fn setting_and_suggestion(
    s: &Session,
    id: &str,
    step: &Step,
    plotter: &PlotterProfile,
    machine: Option<&MachineId>,
) -> (Option<Setting>, Option<Suggestion>) {
    let Some(t) = s.target_of(step, plotter, machine) else {
        return (None, None);
    };
    let setting = t
        .own
        .as_ref()
        .and_then(|o| match s.setting_with(id, o, &t.blade, None) {
            SettingState::Active(set) => Some(set),
            _ => None,
        });
    let suggestion = s.fit_material(id).and_then(|m| {
        let key = s.pool_of(&m, &t, None, None);
        s.suggestion_in(&m, &t, &key)
    });
    (setting, suggestion)
}

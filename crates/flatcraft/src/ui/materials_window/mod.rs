//! The Materials window (spec Part 5): every material with its best
//! settings for one of the person's machines. A `WINDOW_BAR` header with
//! the title, the List | Graph switch and the ×; a filter bar (Machine,
//! search, Units, Type, Brand, Shown); the list on the left and the
//! detail panel (`RIGHT_PANEL_W`) on the right; a `WINDOW_BAR` footer
//! with what the database holds and "New material...".
//!
//! It opens from Window > Materials (Cmd+Shift+M), the last entry of
//! every material picker, the Job card's material row, the Materials row
//! in Settings and the troubleshooter's force item, over Settings and the
//! troubleshooter. It counts as a dialog for the one-dialog rule.
//!
//! The rows are the engine's ([`materials::rows`]) and are built again
//! only when the material data, the cut log, the presets, the machine,
//! the job's plotter, the search or a filter changed; sorting them is the
//! window's. Double-click or Enter on a row puts that material into the
//! active step of the open document (`job.set_material`, one undo step);
//! on Home there is no document, and the row's card says so.
//!
//! The detail panel ([`detail`]) shows the selected material from
//! [`materials::detail`], built again on the same changes. Its buttons
//! for the job's values (Use this, Lower / Standard / Higher, Save as my
//! setting) act only while the active step cuts that material on the
//! window's machine; "Cut a force ladder" on Home, or with no room on the
//! mat, makes a new document.
//!
//! "New material...", "Make my own copy", Edit..., Delete..., Link to...
//! and Add a result... open small [`forms`] over the window, one at a
//! time; they write through the session's own methods (GUI only).
//!
//! The Graph switch shows the [`graph`] in the list's place: every type's
//! envelope, and the marks of the selected and the pinned material. A
//! click there selects; nothing on the graph sets a job's values.

mod detail;
mod forms;
pub mod graph;
pub mod list;
pub mod text;

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::machines::{self, MachineId, MachineKind};
use flatcraft_engine::materials::{
    self, CutValues, Detail, HiddenPoint, NarrowWhy, Row, RowQuery, Shown,
};
use flatcraft_engine::session::Session;
use flatcraft_engine::test_project::{MatTest, TestRoom};
use flatcraft_materials::facts::MaterialGroup;
use flatcraft_materials::mapping::Mapping;
use serde_json::json;

use self::detail::{JobContext, NotesEdit, Panel};
use self::list::{Column, Conv, Units};
use super::LadderIn;
use super::groups::card;
use super::icons::{self, Icon};
use super::materials::{LadderPages, MachineFor, TestCutCache};
use super::metrics;
use super::prepare::Snapshot;
use super::theme::Tokens;
use super::{Action, FlatCraftApp, IconLook, icon_button, lock, person_text};

// ---------------------------------------------------------------- sizes

/// The window's size on a large screen (a fixed size, see
/// docs/design/ui-rules.md).
pub const SIZE: Vec2 = vec2(1040.0, 760.0);
/// Room between the window and the screen's edge.
const MARGIN: f32 = metrics::SPACE_16;
const PAD: f32 = metrics::WINDOW_PAD;
const BAR: f32 = metrics::WINDOW_BAR;
/// The height of a row of the list.
const ROW_H: f32 = metrics::ROW;
/// The filter bar's combos (fixed sizes, see docs/design/ui-rules.md).
const MACHINE_W: f32 = 184.0;
const SEARCH_W: f32 = 240.0;
const TYPE_W: f32 = 168.0;
const BRAND_W: f32 = 120.0;
const SHOWN_W: f32 = 168.0;

/// The window's size on a screen of `screen`.
pub fn window_size(screen: Vec2) -> Vec2 {
    SIZE.min(screen - vec2(2.0 * MARGIN, 2.0 * MARGIN))
}

// ---------------------------------------------------------------- state

/// What the window shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    List,
    Graph,
}

/// The Materials window's state.
#[derive(Debug, Default)]
pub struct MaterialsWindowState {
    pub open: bool,
    pub view: View,
    /// The person's machine the values are for; `None`: the machine of
    /// the active document's plotter.
    pub machine: Option<MachineId>,
    pub query: String,
    pub type_filter: Option<String>,
    pub brand_filter: Option<String>,
    pub shown: Shown,
    pub units: Units,
    /// The column and whether reversed; `None`: the engine's order (type
    /// group, type, brand).
    pub sort: Option<(Column, bool)>,
    /// The material whose details show.
    pub selected: Option<String>,
    /// The material the graph keeps shown while searching.
    pub pinned: Option<String>,
    /// Where the window was drawn last frame.
    pub rect: Option<Rect>,
    /// At the end of the last frame a text field or a menu had the keys:
    /// that Escape or Enter was theirs.
    keys_taken: bool,
    /// Scroll the selected row into view on the next frame.
    scroll_to_selected: bool,
    /// The rows of the list shown last frame, first and past the last.
    drawn: std::ops::Range<usize>,
    /// The columns shown last frame.
    columns: Vec<Column>,
    /// The notes field of the detail panel.
    notes: Option<NotesEdit>,
    /// The graph's view and what it drew last frame.
    graph: graph::GraphState,
    /// The form open over the window (one at a time).
    form: Option<forms::Form>,
    cache: Cache,
}

/// The rows and what they were built from.
#[derive(Debug, Default)]
struct Cache {
    key: Option<Key>,
    /// The engine's rows in the window's sort.
    rows: Vec<Row>,
    conv: Option<Conv>,
    builds: u64,
    /// The selected material's details.
    detail: Option<DetailData>,
    /// The graph's envelopes, one per type (mm/s, ln grams), and what
    /// they were built from (the key's id is empty).
    envelopes: Option<(DetailKey, Vec<graph::Envelope>)>,
    /// The pinned material's details for the graph, while it is not the
    /// selected one.
    pinned: Option<(DetailKey, Option<Detail>)>,
    /// The pages of the two ladders and where they can go.
    ladder_pages: LadderPages,
    rooms: TestCutCache,
    /// The machine of the active document's plotter.
    doc_machine: MachineFor,
}

/// The selected material's details and what they were built from.
#[derive(Debug)]
struct DetailData {
    key: DetailKey,
    detail: Option<Detail>,
    /// Why "Narrow it down" has no ladder; `None`: it has one.
    narrow: Option<NarrowWhy>,
    type_name: String,
    canonical: String,
    /// Own products linked to it: id and name.
    linked: Vec<(String, String)>,
    /// Worked ladder squares that cannot become the setting for the
    /// machine's blade now, by record id, and why.
    save_cut_why: std::collections::BTreeMap<String, String>,
    /// The built-in product an own product matches: id and name.
    offer: Option<(String, String)>,
    /// An own product has built-in products of its type to link to.
    can_link: bool,
}

/// What a material's details were built from.
#[derive(Debug, Clone, PartialEq)]
struct DetailKey {
    id: String,
    materials: u64,
    profiles: u64,
    plotter: String,
    machine: Option<MachineId>,
    blade: Option<String>,
    /// When the machine got its new blade.
    new_blade_at: Option<String>,
}

/// What the rows were built from.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    materials: u64,
    profiles: u64,
    /// The active document's plotter: the machine a `None` machine means.
    plotter: String,
    /// The blade in the machine now: "Your setting" is per blade.
    blade: Option<String>,
    query: RowQuery,
    sort: Option<(Column, bool)>,
}

impl MaterialsWindowState {
    /// How often the ladders' pages and their room were worked out
    /// (tests).
    pub fn room_builds(&self) -> (u64, u64) {
        (self.cache.ladder_pages.builds, self.cache.rooms.builds)
    }

    /// Opens the window; `select` picks that material and scrolls to it.
    /// The search and the filters are cleared then, so the material shows
    /// in the list and in the detail panel.
    pub fn show(&mut self, select: Option<String>) {
        self.open = true;
        self.keys_taken = false;
        if select.is_some() {
            self.query.clear();
            self.type_filter = None;
            self.brand_filter = None;
            self.shown = Shown::Everything;
            self.selected = select;
            self.scroll_to_selected = true;
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.notes = None;
        self.form = None;
        self.rect = None;
        self.keys_taken = false;
    }

    /// The ids of the rows the list shows, in its order (tests: the list
    /// draws only the rows in view).
    #[doc(hidden)]
    pub fn shown_ids(&self) -> Vec<String> {
        self.cache.rows.iter().map(|r| r.id.clone()).collect()
    }

    /// The text of the cell of the row `id` in `col`, in the units shown.
    #[doc(hidden)]
    pub fn cell_text(&self, id: &str, col: Column) -> Option<String> {
        let row = self.cache.rows.iter().find(|r| r.id == id)?;
        Some(list::cell(row, col, self.units, self.cache.conv.as_ref()))
    }

    /// The columns the list showed last frame.
    #[doc(hidden)]
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// The selected material's details as the panel shows them.
    #[doc(hidden)]
    pub fn detail(&self) -> Option<&Detail> {
        self.cache.detail.as_ref()?.detail.as_ref()
    }

    /// The part of the plane the graph shows (tests).
    #[doc(hidden)]
    pub fn graph_view(&self) -> Option<graph::PlotView> {
        self.graph.view
    }

    /// The marks the graph drew last frame (tests).
    #[doc(hidden)]
    pub fn graph_points(&self) -> &[graph::Drawn] {
        &self.graph.drawn
    }

    /// The look of each type's envelope last frame, by type id (tests).
    #[doc(hidden)]
    pub fn envelope_looks(&self) -> &[(String, graph::Look)] {
        &self.graph.looks
    }

    /// How often the rows were built (tests: not on every frame).
    #[doc(hidden)]
    pub fn builds(&self) -> u64 {
        self.cache.builds
    }
}

// ---------------------------------------------------------------- one frame

/// What the window needs from the session each frame (cheap: the rows
/// themselves are in the cache).
struct Frame {
    /// The person's machines for the combo: id and name.
    machines: Vec<(MachineId, String)>,
    /// The machine the values are for, and its name.
    machine: Option<MachineId>,
    machine_name: String,
    /// The machine is an export for another app: no force numbers.
    export: bool,
    /// The types for the Type filter: id and name, in list order.
    types: Vec<(String, String)>,
    /// The brands of the products, for the Brand filter.
    brands: Vec<String>,
    /// Types, products, reports and own cuts.
    counts: (usize, usize, usize, usize),
    /// The force range of the machine's plotter.
    force_range: [u8; 2],
    /// The person has a machine FlatCraft drives (Add a result).
    driven: bool,
    /// The default material (Settings): it cannot be deleted.
    default_material: String,
    /// Why the machine never asks for Steady feed, which dims the
    /// switch of the material form.
    steady_why: Option<&'static str>,
    /// The workspace the window opened over: without a job, it says why
    /// (Home has no document, Jobs does not show it).
    workspace: crate::ui::Workspace,
}

/// The person's machine a job on the active document's plotter cuts on
/// ([`flatcraft_engine::machines::Machines::for_plotter`]), kept in `memo`.
fn job_machine(s: &Session, memo: &mut MachineFor) -> Option<MachineId> {
    memo.get(s, &s.doc().document.job.plotter_id)
}

/// The machine model's mappings for the plotter preset `profile_id`.
fn conv_of(s: &Session, profile_id: &str) -> Option<Conv> {
    let model = materials::material_machine_of(&s.profiles, profile_id)?;
    let file = s.materials.data.machine(&model)?;
    let force = file.force.as_ref();
    Some(Conv {
        model: file.id.clone(),
        short: file.short_name().to_string(),
        force: force.and_then(|a| Mapping::force(a).ok()),
        speed: file.speed.as_ref().and_then(|a| Mapping::speed(a).ok()),
        word: force.map_or_else(|| "force".into(), |a| a.word.clone()),
        range: force.map_or([1, 33], |a| a.range),
    })
}

/// `doc_machine` is [`job_machine`].
fn frame(
    s: &Session,
    st: &MaterialsWindowState,
    doc_machine: Option<MachineId>,
    workspace: crate::ui::Workspace,
) -> Frame {
    let developer = s.prefs.developer;
    let kind = |profile: &str| s.profiles.plotter(profile).ok().map(|p| machines::kind(&p));
    let machines_list: Vec<(MachineId, String)> = s
        .machines
        .list
        .iter()
        .filter(|m| developer || kind(&m.profile_id) != Some(MachineKind::Test))
        .map(|m| (m.id.clone(), m.name.clone()))
        .collect();
    let machine = st
        .machine
        .clone()
        .filter(|id| s.machines.get(id).is_some())
        .or(doc_machine);
    let profile = machine
        .as_ref()
        .and_then(|id| s.machines.get(id))
        .map_or_else(
            || s.doc().document.job.plotter_id.clone(),
            |m| m.profile_id.clone(),
        );
    let machine_name = machine
        .as_ref()
        .and_then(|id| s.machines.get(id))
        .map_or_else(
            || {
                s.profiles
                    .plotter(&profile)
                    .map_or_else(|_| profile.clone(), |p| p.name.clone())
            },
            |m| m.name.clone(),
        );
    let plotter = s.profiles.plotter(&profile).ok();
    let export = plotter.as_ref().map(machines::kind) == Some(MachineKind::Export);
    let force_range = plotter.as_ref().map_or([1, 33], |p| p.force_range);
    // A machine whose preset is gone cannot be asked for it either.
    let steady_why = plotter.as_ref().map_or(
        Some(materials::STEADY_NO_CAPABILITY),
        materials::steady_feed_why,
    );
    let data = &s.materials.data;
    let mut types: Vec<(MaterialGroup, String, String)> = data
        .types()
        .into_iter()
        .map(|t| (t.group, t.name.clone(), t.id))
        .collect();
    let group = |g: MaterialGroup| MaterialGroup::ALL.iter().position(|x| *x == g);
    types.sort_by(|a, b| (group(a.0), &a.1).cmp(&(group(b.0), &b.1)));
    let products = data.products();
    let mut brands: Vec<String> = products.iter().filter_map(|p| p.brand.clone()).collect();
    brands.sort_by_key(|b| b.to_lowercase());
    brands.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let reports = data.read_only.iter().map(|d| d.reports.len()).sum();
    let own_cuts = s
        .cut_log()
        .records()
        .iter()
        .map(|r| r.record.cut.len())
        .sum();
    Frame {
        machines: machines_list,
        machine,
        machine_name,
        export,
        counts: (types.len(), products.len(), reports, own_cuts),
        force_range,
        driven: !forms::driven_machines(s).is_empty(),
        default_material: s.prefs.default_material.clone(),
        steady_why,
        workspace,
        types: types.into_iter().map(|(_, name, id)| (id, name)).collect(),
        brands,
    }
}

/// Builds the rows again when what they come from changed.
fn refresh(s: &Session, st: &mut MaterialsWindowState, f: &Frame) {
    let query = RowQuery {
        query: st.query.clone(),
        type_id: st.type_filter.clone(),
        brand: st.brand_filter.clone(),
        machine: f.machine.clone(),
        shown: st.shown,
    };
    let key = Key {
        materials: s.materials_revision(),
        profiles: s.profiles.revision(),
        plotter: s.doc().document.job.plotter_id.clone(),
        blade: f.machine.as_ref().and_then(|m| s.machine_blade(m)),
        query,
        sort: st.sort,
    };
    if st.cache.key.as_ref() == Some(&key) {
        return;
    }
    let mut rows = materials::rows(s, &key.query);
    if let Some((by, reverse)) = key.sort {
        list::sort_rows(&mut rows, by, reverse);
    }
    let profile = f
        .machine
        .as_ref()
        .and_then(|id| s.machines.get(id))
        .map_or_else(
            || s.doc().document.job.plotter_id.clone(),
            |m| m.profile_id.clone(),
        );
    st.cache.conv = conv_of(s, &profile);
    st.cache.rows = rows;
    st.cache.builds += 1;
    st.cache.key = Some(key);
}

/// Builds the selected material's details again when what they come
/// from changed.
fn refresh_detail(s: &Session, st: &mut MaterialsWindowState, f: &Frame) {
    let Some(id) = st.selected.clone() else {
        st.cache.detail = None;
        return;
    };
    let key = detail_key(s, id, f);
    if st.cache.detail.as_ref().is_some_and(|d| d.key == key) {
        return;
    }
    let data = &s.materials.data;
    let detail = materials::detail(s, &key.id, f.machine.as_ref()).ok();
    let narrow = match &f.machine {
        Some(m) => materials::narrow_ladder(s, &key.id, m).err(),
        None => Some(NarrowWhy::NoData),
    };
    let type_name = detail.as_ref().map_or_else(String::new, |d| {
        data.material_ref(&d.material.type_id)
            .map_or_else(|| d.material.type_id.clone(), |t| t.name)
    });
    let canonical = data.canonical(&key.id).to_string();
    let linked = data
        .own
        .links
        .iter()
        .filter(|(_, shipped)| **shipped == key.id)
        .map(|(own, _)| {
            let name = data
                .material_ref(own)
                .map_or_else(|| own.clone(), |m| m.display_name());
            (own.clone(), name)
        })
        .collect();
    let save_cut_why = detail
        .as_ref()
        .map(|d| save_cut_why(s, d, &key))
        .unwrap_or_default();
    let offer = forms::link_offer(s, &key.id);
    let can_link = !forms::link_targets(s, &key.id).is_empty();
    st.cache.detail = Some(DetailData {
        key,
        detail,
        narrow,
        type_name,
        canonical,
        linked,
        save_cut_why,
        offer,
        can_link,
    });
}

/// What the details of `id` on the window's machine are built from.
fn detail_key(s: &Session, id: String, f: &Frame) -> DetailKey {
    DetailKey {
        id,
        materials: s.materials_revision(),
        profiles: s.profiles.revision(),
        plotter: s.doc().document.job.plotter_id.clone(),
        machine: f.machine.clone(),
        blade: f.machine.as_ref().and_then(|m| s.machine_blade(m)),
        new_blade_at: f
            .machine
            .as_ref()
            .and_then(|m| s.machines.get(m))
            .and_then(|m| m.new_blade_at.clone()),
    }
}

/// Builds the graph's envelopes and the pinned material's details again
/// when what they come from changed; only while the graph shows (the
/// envelopes ask for every material's suggestion).
fn refresh_graph(s: &Session, st: &mut MaterialsWindowState, f: &Frame) {
    if st.view != View::Graph {
        return;
    }
    let key = detail_key(s, String::new(), f);
    if st.cache.envelopes.as_ref().is_none_or(|(k, _)| *k != key) {
        let env = materials::envelopes(s, f.machine.as_ref());
        st.cache.envelopes = Some((key, env));
    }
    match st
        .pinned
        .clone()
        .filter(|p| st.selected.as_ref() != Some(p))
    {
        None => st.cache.pinned = None,
        Some(id) => {
            let key = detail_key(s, id, f);
            if st.cache.pinned.as_ref().is_none_or(|(k, _)| *k != key) {
                let d = materials::detail(s, &key.id, f.machine.as_ref()).ok();
                st.cache.pinned = Some((key, d));
            }
        }
    }
}

/// The graph view in the rest of `ui`: the selected and the pinned
/// material's marks over every type's envelope. Returns the material a
/// click selected.
fn graph_ui(
    ui: &mut Ui,
    st: &mut MaterialsWindowState,
    f: &Frame,
    t: &Tokens,
    out: &mut Vec<Do>,
) -> Option<String> {
    let searching = !st.query.trim().is_empty()
        || st.type_filter.is_some()
        || st.brand_filter.is_some()
        || st.shown != Shown::Everything;
    let matching = searching.then(|| {
        st.cache
            .rows
            .iter()
            .map(|r| r.type_id.clone())
            .collect::<std::collections::BTreeSet<_>>()
    });
    let mut shown: Vec<&Detail> = Vec::new();
    if let Some(d) = st.cache.detail.as_ref().and_then(|d| d.detail.as_ref()) {
        shown.push(d);
    }
    if let Some((_, Some(d))) = &st.cache.pinned
        && st.pinned.as_deref() == Some(d.material.id.as_str())
    {
        shown.push(d);
    }
    // The envelopes come with the next frame after switching to the
    // graph: fit the view to them, not to the marks alone.
    let Some((_, envelopes)) = st.cache.envelopes.as_ref() else {
        ui.ctx().request_repaint();
        return None;
    };
    let input = graph::Input {
        envelopes,
        type_names: &f.types,
        shown,
        pinned: st.pinned.as_deref(),
        matching,
        conv: st.cache.conv.as_ref(),
        units: if f.export { Units::GramsMmS } else { st.units },
        export: f.export,
        machine: f.machine.as_ref(),
        machine_name: &f.machine_name,
    };
    graph::show(ui, &mut st.graph, &input, t, out)
}

/// The worked ladder squares of `d` that cannot become the setting for
/// the blade in the machine now (F19): cut with another blade, or before
/// the new blade went in. By record id, with the reason.
fn save_cut_why(
    s: &Session,
    d: &Detail,
    key: &DetailKey,
) -> std::collections::BTreeMap<String, String> {
    use flatcraft_materials::observe::ObsSource;
    use flatcraft_materials::record::{CutResult, RecordOrigin};
    let log = s.cut_log();
    let since = key
        .new_blade_at
        .as_deref()
        .and_then(|t| t.parse::<jiff::Timestamp>().ok());
    let mut out = std::collections::BTreeMap::new();
    for c in &d.cuts {
        let ObsSource::Own { record_id, .. } = &c.source else {
            continue;
        };
        if c.origin != RecordOrigin::Ladder || c.raw.result != CutResult::Worked {
            continue;
        }
        let Some(r) = log.records().iter().find(|r| &r.local.id == record_id) else {
            continue;
        };
        let why = if key.blade.as_deref() != Some(r.record.blade.as_str()) {
            Some(text::CUT_OTHER_BLADE)
        } else if let Some(since) = since
            && r.local
                .at
                .parse::<jiff::Timestamp>()
                .is_ok_and(|at| at < since)
        {
            Some(text::CUT_OLD_BLADE)
        } else {
            None
        };
        if let Some(why) = why {
            out.insert(record_id.clone(), why.to_string());
        }
    }
    out
}

/// The active step of the open document, for the job's buttons;
/// `doc_machine` is [`job_machine`].
fn job_context(
    s: &Session,
    doc_id: u64,
    step: flatcraft_core::document::StepId,
    doc_machine: Option<MachineId>,
) -> Option<JobContext> {
    let doc = &s.doc().document;
    let st = doc.job.steps.iter().find(|x| x.id == step)?;
    let m = s.resolve_step(doc, st).ok()?;
    Some(JobContext {
        doc_id,
        step: st.id.0,
        material: s.materials.data.canonical(&m.id).to_string(),
        material_name: m.name.clone(),
        machine_name: doc_machine
            .as_ref()
            .and_then(|id| s.machines.get(id).map(|m| m.name.clone()))
            .unwrap_or_else(|| {
                let id = &s.doc().document.job.plotter_id;
                s.profiles
                    .plotter(id)
                    .map_or_else(|_| id.clone(), |p| p.name.clone())
            }),
        machine: doc_machine,
        values: CutValues {
            speed: st.speed.unwrap_or(m.speed),
            force: st.force.unwrap_or(m.force),
            passes: st.passes.unwrap_or(m.passes),
            blade_depth: materials::step_depth(st, &m),
        },
        invented: materials::invented_values(st, &m),
        force_typed: st.force.is_some(),
        pen: st.tool == flatcraft_core::document::Tool::Pen,
    })
}

/// What the person asked for this frame.
enum Do {
    Close,
    /// Put this material into the active step of the open document.
    Use(String),
    /// "New material...": open its form.
    NewMaterial,
    /// Speed, force and passes overrides on the active step (Use this,
    /// Lower / Standard / Higher).
    SetValues {
        speed: u8,
        force: u8,
        passes: u32,
    },
    /// "Save as my setting": the active step's values for the selected
    /// material on the window's machine.
    SaveSetting,
    /// "Save as my setting" on a worked ladder square: its values and the
    /// own record that holds it (the fit counts that cut once).
    SaveCut(CutValues, String),
    /// "Cut a force ladder", or "Narrow it down" with `narrow`.
    ForceLadder {
        narrow: bool,
    },
    /// The notes field was left with new text.
    Notes {
        material: String,
        text: String,
    },
    /// Leave a point out of the fit, or let it count again.
    Hide {
        point: HiddenPoint,
        hidden: bool,
    },
    /// "Delete this result": an added or saved record.
    DeleteResult(String),
    /// "Unlink" on a linked own product.
    Unlink(String),
    /// "Link yours" on the offer: link the shown own product to this
    /// built-in one.
    LinkTo(String),
    /// Open the form of each.
    AddResult,
    Copy,
    Edit,
    Delete,
    Link,
}

// ---------------------------------------------------------------- drawing

/// A cell of `w` points in a row.
/// It never takes more than `w`: what does not fit is cut off, so the
/// columns stay in line.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let rect = Rect::from_min_size(ui.cursor().min, vec2(w, ROW_H));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let r = add(&mut child);
    ui.advance_cursor_after_rect(rect);
    r
}

/// A text in a cell, cut short with "..." when it is too long.
fn label(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).truncate().selectable(false))
}

/// A labelled combo of the filter bar: `None` picks `all`.
#[allow(clippy::too_many_arguments)]
fn filter_combo(
    ui: &mut Ui,
    name: &str,
    hint: &str,
    width: f32,
    all: &str,
    choices: &[(String, String)],
    value: &mut Option<String>,
    t: &Tokens,
) {
    let l = ui.label(RichText::new(name).color(t.text_dim));
    card(&l, name, hint, None, false);
    let shown = value
        .as_ref()
        .and_then(|v| choices.iter().find(|(id, _)| id == v))
        .map_or(all, |(_, n)| n.as_str())
        .to_string();
    let r = egui::ComboBox::from_id_salt(("flatcraft-materials-filter", name))
        .selected_text(shown)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            if ui.selectable_label(value.is_none(), all).clicked() {
                *value = None;
            }
            for (id, n) in choices {
                let on = value.as_deref() == Some(id.as_str());
                if ui.selectable_label(on, n).clicked() {
                    *value = Some(id.clone());
                }
            }
        });
    super::settings::set_name(ui, &r.response, name);
    card(&r.response, name, hint, None, false);
}

fn shown_label(s: Shown) -> (&'static str, &'static str) {
    match s {
        Shown::Everything => (text::EVERYTHING, text::EVERYTHING_HINT),
        Shown::HasMySetting => (text::HAS_MY_SETTING, text::HAS_MY_SETTING_HINT),
        Shown::TriedHere => (text::TRIED_HERE, text::TRIED_HERE_HINT),
        Shown::StartingGuessesOnly => (text::STARTING_ONLY, text::STARTING_ONLY_HINT),
    }
}

/// The filter bar: Machine, search and Units, then Type, Brand and Shown.
fn filters(ui: &mut Ui, st: &mut MaterialsWindowState, f: &Frame, t: &Tokens) {
    ui.horizontal_wrapped(|ui| {
        let l = ui.label(RichText::new(text::MACHINE).color(t.text_dim));
        card(&l, text::MACHINE, text::MACHINE_HINT, None, false);
        let r = egui::ComboBox::from_id_salt("flatcraft-materials-machine")
            .selected_text(&f.machine_name)
            .width(MACHINE_W)
            .truncate()
            .show_ui(ui, |ui| {
                for (id, name) in &f.machines {
                    let on = f.machine.as_ref() == Some(id);
                    if ui.selectable_label(on, name).clicked() {
                        st.machine = Some(id.clone());
                    }
                }
            });
        super::settings::set_name(ui, &r.response, text::MACHINE);
        card(&r.response, text::MACHINE, text::MACHINE_HINT, None, false);
        let r = ui.add(
            egui::TextEdit::singleline(&mut st.query)
                .hint_text(text::SEARCH_PLACEHOLDER)
                .desired_width(SEARCH_W),
        );
        super::settings::set_name(ui, &r, text::SEARCH);
        card(&r, text::SEARCH, text::SEARCH_HINT, None, false);
        // Units: the machine's numbers or grams and mm/s; an export
        // machine has grams only.
        let why = f.export.then_some(text::UNITS_EXPORT_WHY);
        let l = ui.label(RichText::new(text::UNITS).color(t.text_dim));
        card(&l, text::UNITS, text::UNITS_HINT, why, false);
        let machine_units = st
            .cache
            .conv
            .as_ref()
            .map_or(text::MACHINE_UNITS.to_string(), |c| c.short.clone());
        let units = if f.export { Units::GramsMmS } else { st.units };
        for (u, name) in [
            (Units::Machine, machine_units.as_str()),
            (Units::GramsMmS, text::GRAMS),
        ] {
            let r = ui.add_enabled(why.is_none(), egui::Button::selectable(units == u, name));
            card(&r, text::UNITS, text::UNITS_HINT, why, false);
            if r.clicked() {
                st.units = u;
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        filter_combo(
            ui,
            text::TYPE,
            text::TYPE_HINT,
            TYPE_W,
            text::ALL_TYPES,
            &f.types,
            &mut st.type_filter,
            t,
        );
        let brands: Vec<(String, String)> =
            f.brands.iter().map(|b| (b.clone(), b.clone())).collect();
        filter_combo(
            ui,
            text::BRAND,
            text::BRAND_HINT,
            BRAND_W,
            text::ALL_BRANDS,
            &brands,
            &mut st.brand_filter,
            t,
        );
        let l = ui.label(RichText::new(text::SHOWN).color(t.text_dim));
        card(&l, text::SHOWN, text::SHOWN_HINT, None, false);
        let r = egui::ComboBox::from_id_salt("flatcraft-materials-shown")
            .selected_text(shown_label(st.shown).0)
            .width(SHOWN_W)
            .show_ui(ui, |ui| {
                for s in [
                    Shown::Everything,
                    Shown::HasMySetting,
                    Shown::TriedHere,
                    Shown::StartingGuessesOnly,
                ] {
                    let (name, hint) = shown_label(s);
                    let r = ui.selectable_label(st.shown == s, name);
                    card(&r, name, hint, None, true);
                    if r.clicked() {
                        st.shown = s;
                    }
                }
            });
        super::settings::set_name(ui, &r.response, text::SHOWN);
        card(&r.response, text::SHOWN, text::SHOWN_HINT, None, false);
    });
}

/// The column heads: a click sorts, a second click reverses.
fn heads(ui: &mut Ui, st: &mut MaterialsWindowState, cols: &[Column], t: &Tokens) {
    ui.horizontal(|ui| {
        for &c in cols {
            cell(ui, c.width(), |ui| {
                let r = ui.add(
                    egui::Button::new(
                        RichText::new(c.label())
                            .font(metrics::caption())
                            .color(t.text_dim),
                    )
                    .frame(false),
                );
                card(
                    &r,
                    c.label(),
                    &format!("{} {}", c.hint(), text::SORT_HINT),
                    None,
                    false,
                );
                if let Some((by, reverse)) = st.sort
                    && by == c
                {
                    // A small triangle: up while ascending, down reversed.
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::splat(metrics::ICON_SMALL), Sense::hover());
                    let m = rect.center();
                    let h = metrics::ICON_SMALL / 4.0;
                    let pts = if reverse {
                        vec![
                            pos2(m.x - h, m.y - h),
                            pos2(m.x + h, m.y - h),
                            pos2(m.x, m.y + h),
                        ]
                    } else {
                        vec![
                            pos2(m.x - h, m.y + h),
                            pos2(m.x + h, m.y + h),
                            pos2(m.x, m.y - h),
                        ]
                    };
                    ui.painter().add(egui::Shape::convex_polygon(
                        pts,
                        t.text_dim,
                        egui::Stroke::NONE,
                    ));
                }
                if r.clicked() {
                    // Up, down, then back to the grouped order.
                    st.sort = match st.sort {
                        Some((by, false)) if by == c => Some((c, true)),
                        Some((by, true)) if by == c => None,
                        _ => Some((c, false)),
                    };
                }
            });
        }
    });
}

/// The accessible name of a row: a product with its brand, a type for
/// any brand.
fn row_name(row: &Row) -> String {
    match (&row.product, &row.brand) {
        (Some(p), Some(b)) => format!("{p} by {b}"),
        (Some(p), None) => p.clone(),
        _ => format!("{}, any brand", row.type_name),
    }
}

/// One row: its cells over a click area that selects it.
#[allow(clippy::too_many_arguments)]
fn row_ui(
    ui: &mut Ui,
    row: &Row,
    cols: &[Column],
    units: Units,
    conv: Option<&Conv>,
    selected: bool,
    hint: &'static str,
    export: bool,
    t: &Tokens,
) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let name = row_name(row);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, &name));
    let fill = if selected {
        Some(ui.visuals().selection.bg_fill)
    } else if r.hovered() {
        Some(ui.visuals().widgets.hovered.weak_bg_fill)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, t.radius, fill);
    }
    card(&r, &name, hint, None, false);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            for &c in cols {
                cell(ui, c.width(), |ui| {
                    let ink = match c {
                        Column::Brand | Column::Product | Column::Type => t.text,
                        _ => t.text_dim,
                    };
                    let shown = list::cell(row, c, units, conv);
                    let none = shown == text::NONE;
                    let ink = if none { t.text_dim } else { ink };
                    let badge = match c {
                        Column::Product => row.own && row.product.is_some(),
                        Column::Type => row.own && row.product.is_none(),
                        _ => false,
                    };
                    // The "yours" badge keeps its room: the name is cut
                    // short before it.
                    let room = if badge {
                        let g = ui.painter().layout_no_wrap(
                            text::YOURS.to_string(),
                            metrics::caption(),
                            t.text_dim,
                        );
                        g.size().x + ui.spacing().item_spacing.x
                    } else {
                        0.0
                    };
                    let l = ui
                        .scope(|ui| {
                            ui.set_max_width(ui.available_width() - room);
                            label(ui, RichText::new(shown).color(ink))
                        })
                        .inner;
                    let value = matches!(
                        c,
                        Column::YourSetting | Column::Suggests | Column::Blade | Column::Confidence
                    );
                    if export && none && value {
                        card(&l, c.label(), text::EXPORT_NO_VALUES, None, false);
                    }
                    if badge {
                        let b = ui.add(
                            egui::Label::new(
                                RichText::new(text::YOURS)
                                    .font(metrics::caption())
                                    .color(t.text_dim),
                            )
                            .selectable(false),
                        );
                        card(&b, text::YOURS, text::YOURS_HINT, None, false);
                    }
                    if c == Column::Suggests
                        && let Some(why) = list::clip_text(row, conv)
                    {
                        let tex = icons::texture(ui.ctx(), Icon::Warning, metrics::ICON_SMALL);
                        let w = ui.add(
                            egui::Image::from_texture(egui::load::SizedTexture::new(
                                tex.id(),
                                Vec2::splat(metrics::ICON_SMALL),
                            ))
                            .tint(t.warn)
                            .sense(Sense::hover()),
                        );
                        w.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Image, true, text::CLIP_TITLE)
                        });
                        card(&w, text::CLIP_TITLE, &why, None, false);
                    }
                });
            }
        },
    );
    r
}

/// Draws the window and returns what the person asked for.
fn draw(
    ctx: &egui::Context,
    st: &mut MaterialsWindowState,
    f: &Frame,
    job: Option<&JobContext>,
    (ladder_why, rooms): (Option<&str>, [TestRoom; 2]),
    t: &Tokens,
) -> Vec<Do> {
    let home = job.is_none();
    let mut out = Vec::new();
    let idle = !st.keys_taken && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(ctx);
    let size = window_size(ctx.content_rect().size());
    let units = if f.export { Units::GramsMmS } else { st.units };
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.ribbon_radius * 3)
        .inner_margin(0);
    let modal = egui::Modal::new(egui::Id::unique("flatcraft-materials-window"))
        .frame(frame)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            st.rect = Some(rect);
            let header = Rect::from_min_size(rect.min, vec2(size.x, BAR));
            let foot = Rect::from_min_max(pos2(rect.left(), rect.bottom() - BAR), rect.max);
            let body = Rect::from_min_max(
                pos2(rect.left(), header.bottom()),
                pos2(rect.right(), foot.top()),
            );
            let side = Rect::from_min_max(
                pos2(rect.right() - metrics::RIGHT_PANEL_W, body.top()),
                body.max,
            );
            let table = Rect::from_min_max(body.min, pos2(side.left(), body.bottom()));
            let stroke = egui::Stroke::new(metrics::HAIRLINE, t.border);
            ui.painter().hline(rect.x_range(), header.bottom(), stroke);
            ui.painter().hline(rect.x_range(), foot.top(), stroke);
            ui.painter().vline(side.left(), body.y_range(), stroke);
            // The header: title, List | Graph, ×.
            ui.painter().text(
                pos2(header.left() + PAD, header.center().y),
                egui::Align2::LEFT_CENTER,
                text::TITLE,
                metrics::title(),
                t.text,
            );
            let title = ui.interact(
                header,
                egui::Id::unique("flatcraft-materials-title"),
                Sense::hover(),
            );
            title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text::TITLE));
            let x_rect = Rect::from_center_size(
                pos2(
                    header.right() - metrics::CLOSE_INSET - metrics::CLOSE_BUTTON / 2.0,
                    header.center().y,
                ),
                Vec2::splat(metrics::CLOSE_BUTTON),
            );
            let switch = Rect::from_min_max(
                pos2(header.left() + PAD, header.top()),
                pos2(x_rect.left() - metrics::SPACE_12, header.bottom()),
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(switch)
                    .layout(Layout::right_to_left(Align::Center)),
                |ui| {
                    // Right to left: Graph first.
                    for (v, name) in [(View::Graph, text::GRAPH), (View::List, text::LIST)] {
                        let r = ui.add(egui::Button::selectable(st.view == v, name));
                        card(&r, name, text::VIEW_HINT, None, false);
                        if r.clicked() {
                            st.view = v;
                        }
                    }
                },
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(x_rect), |ui| {
                let x = icon_button(
                    ui,
                    Icon::Close,
                    IconLook::Flat,
                    text::CLOSE_NAME,
                    text::CLOSE_HINT,
                    None,
                );
                if x.clicked() {
                    out.push(Do::Close);
                }
            });
            // The footer: what the database holds, New material...
            let (types, products, reports, own) = f.counts;
            let line = text::footer(types, products, reports, own);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(foot.shrink2(vec2(PAD, 0.0)))
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    let r = ui.label(RichText::new(&line).color(t.text_dim));
                    card(&r, text::TITLE, text::FOOTER_HINT, None, false);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let r = ui.button(text::NEW_MATERIAL);
                        card(&r, text::NEW_MATERIAL, text::NEW_MATERIAL_HINT, None, false);
                        if r.clicked() {
                            out.push(Do::NewMaterial);
                        }
                    });
                },
            );
            // The detail panel.
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(side.shrink2(vec2(metrics::PANEL_PAD_X, metrics::SPACE_12)))
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(side);
                    let data = st.cache.detail.take();
                    match data.as_ref().and_then(|d| Some((d, d.detail.as_ref()?))) {
                        None => {
                            ui.add(
                                egui::Label::new(RichText::new(text::PICK_ONE).color(t.text_dim))
                                    .wrap(),
                            );
                        }
                        Some((d, detail)) => {
                            let conv = st.cache.conv.clone();
                            let p = Panel {
                                detail,
                                type_name: &d.type_name,
                                canonical: &d.canonical,
                                narrow: d.narrow,
                                linked: &d.linked,
                                machine: f.machine.as_ref(),
                                machine_name: &f.machine_name,
                                export: f.export,
                                conv: conv.as_ref(),
                                units: if f.export { Units::GramsMmS } else { st.units },
                                save_cut_why: &d.save_cut_why,
                                offer: d.offer.as_ref(),
                                can_link: d.can_link,
                                driven: f.driven,
                                is_default: f.default_material == detail.material.id,
                                force_range: f.force_range,
                                job,
                                no_job: text::no_job_why(f.workspace),
                                ladder_why,
                                rooms,
                            };
                            egui::ScrollArea::vertical()
                                .id_salt("flatcraft-materials-detail")
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    detail::detail_panel(
                                        ui,
                                        &p,
                                        &mut st.notes,
                                        &mut st.pinned,
                                        t,
                                        &mut out,
                                    );
                                });
                        }
                    }
                    st.cache.detail = data;
                },
            );
            // The filters and the list.
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(table.shrink2(vec2(PAD, metrics::SPACE_12)))
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(table);
                    filters(ui, st, f, t);
                    ui.add_space(metrics::SPACE_8);
                    if st.view == View::Graph {
                        if let Some(id) = graph_ui(ui, st, f, t, &mut out) {
                            st.selected = Some(id);
                        }
                        return;
                    }
                    let cols = list::visible_columns(ui.available_width());
                    st.columns = cols.to_vec();
                    heads(ui, st, cols, t);
                    let line = ui.cursor().top();
                    ui.painter().hline(ui.max_rect().x_range(), line, stroke);
                    if st.cache.rows.is_empty() {
                        ui.add_space(metrics::SPACE_8);
                        ui.label(RichText::new(text::NO_ROWS).color(t.text_dim));
                        return;
                    }
                    let mut area = egui::ScrollArea::vertical()
                        .id_salt("flatcraft-materials-rows")
                        .auto_shrink([false, false]);
                    if std::mem::take(&mut st.scroll_to_selected)
                        && let Some(i) = st
                            .selected
                            .as_ref()
                            .and_then(|id| st.cache.rows.iter().position(|r| &r.id == id))
                        && !st.drawn.contains(&i)
                    {
                        area = area.vertical_scroll_offset(i as f32 * ROW_H);
                    }
                    let conv = st.cache.conv.clone();
                    let rows = std::mem::take(&mut st.cache.rows);
                    // No room between rows, set before `show_rows`: it
                    // counts a row as ROW_H plus this spacing, so the
                    // rows it draws and the scroll offset above stay on
                    // the rows.
                    ui.spacing_mut().item_spacing.y = 0.0;
                    area.show_rows(ui, ROW_H, rows.len(), |ui, range| {
                        st.drawn = range.clone();
                        for row in &rows[range] {
                            let on = st.selected.as_deref() == Some(row.id.as_str());
                            let r = ui
                                .push_id(&row.id, |ui| {
                                    row_ui(
                                        ui,
                                        row,
                                        cols,
                                        units,
                                        conv.as_ref(),
                                        on,
                                        if home {
                                            text::row_hint_away(f.workspace)
                                        } else {
                                            text::ROW_HINT
                                        },
                                        f.export,
                                        t,
                                    )
                                })
                                .inner;
                            if r.clicked() {
                                st.selected = Some(row.id.clone());
                            }
                            if r.double_clicked() && !home {
                                out.push(Do::Use(row.id.clone()));
                            }
                        }
                    });
                    st.cache.rows = rows;
                },
            );
        });
    let keys = idle && modal.is_top_modal;
    if keys && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        out.push(Do::Close);
    }
    if keys && st.view == View::List {
        // Up and Down move the selection, Enter uses it.
        let at = st
            .selected
            .as_ref()
            .and_then(|id| st.cache.rows.iter().position(|r| &r.id == id));
        let n = st.cache.rows.len();
        let moved = if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown))
        {
            Some(at.map_or(0, |i| (i + 1).min(n.saturating_sub(1))))
        } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
            Some(at.map_or(0, |i| i.saturating_sub(1)))
        } else {
            None
        };
        if let Some(i) = moved.filter(|_| n > 0) {
            st.selected = Some(st.cache.rows[i].id.clone());
            st.scroll_to_selected = true;
            ctx.request_repaint();
        }
        if !home
            && let Some(id) = at.map(|i| st.cache.rows[i].id.clone())
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        {
            out.push(Do::Use(id));
        }
    }
    st.keys_taken = ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
    out
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Draws the Materials window while it is open and does what the
    /// person asked for. `snap` is the open document; `None` where it
    /// does not show (Home, Jobs).
    pub(crate) fn materials_window(
        &mut self,
        ctx: &egui::Context,
        snap: Option<&Snapshot>,
        actions: &mut Vec<Action>,
    ) {
        if !self.ui.materials.open {
            return;
        }
        let (f, job, ladder_why, pages) = {
            let s = lock(&self.session);
            let doc_machine = job_machine(&s, &mut self.ui.materials.cache.doc_machine);
            let f = frame(
                &s,
                &self.ui.materials,
                doc_machine.clone(),
                self.ui.workspace,
            );
            refresh(&s, &mut self.ui.materials, &f);
            refresh_detail(&s, &mut self.ui.materials, &f);
            refresh_graph(&s, &mut self.ui.materials, &f);
            if let Some(forms::Form::Material(m)) = self.ui.materials.form.as_mut() {
                m.refill(&s);
            }
            let job =
                snap.and_then(|snap| job_context(&s, snap.doc_id, snap.active_step, doc_machine));
            let ladder_why = ladder_why(&s, &f, job.as_ref());
            // The room counts only where a ladder could go otherwise.
            let shown = self.ui.materials.detail().map(|d| d.material.id.clone());
            let pages = shown
                .filter(|_| job.is_some() && ladder_why.is_none())
                .map(|id| {
                    let memo = &mut self.ui.materials.cache.ladder_pages;
                    [false, true].map(|narrow| memo.get(&s, &id, f.machine.as_ref(), narrow))
                });
            (f, job, ladder_why, pages)
        };
        let rooms = match (snap, pages) {
            (Some(snap), Some(pages)) => {
                let settled = !self.ui.prepare.cache.building_for(snap.doc_id);
                self.ui.materials.cache.rooms.rooms(snap, pages, settled)
            }
            _ => [TestRoom::Here; 2],
        };
        let t = self.tokens;
        let asked = draw(
            ctx,
            &mut self.ui.materials,
            &f,
            job.as_ref(),
            (ladder_why.as_deref(), rooms),
            &t,
        );
        // The form over the window, drawn after it so it is on top.
        let submit = self
            .ui
            .materials
            .form
            .as_mut()
            .and_then(|form| forms::show(ctx, form, &f.types, f.steady_why, &t));
        // The material the detail panel shows, and its name.
        let shown = self
            .ui
            .materials
            .detail()
            .map(|d| (d.material.id.clone(), d.material.display_name()));
        for a in asked {
            match a {
                Do::Close => {
                    self.save_notes(actions);
                    self.ui.materials.close();
                }
                Do::Use(id) => {
                    if let Some(snap) = snap {
                        actions.push(Action::run(
                            snap.doc_id,
                            "job.set_material",
                            json!({ "id": id, "step": snap.active_step.0 }),
                        ));
                        let name = self
                            .ui
                            .materials
                            .cache
                            .rows
                            .iter()
                            .find(|r| r.id == id)
                            .map(|r| r.product.clone().unwrap_or_else(|| r.type_name.clone()))
                            .or_else(|| shown.as_ref().filter(|s| s.0 == id).map(|s| s.1.clone()))
                            .unwrap_or_else(|| id.clone());
                        actions.push(Action::Info(text::used(&name)));
                    }
                }
                Do::NewMaterial => {
                    self.ui.materials.form =
                        Some(forms::Form::Material(forms::MaterialForm::new_material()));
                }
                Do::SetValues {
                    speed,
                    force,
                    passes,
                } => {
                    if let Some(j) = &job {
                        actions.push(Action::run(
                            j.doc_id,
                            "job.set_overrides",
                            json!({ "step": j.step, "speed": speed, "force": force, "passes": passes }),
                        ));
                    }
                }
                Do::SaveSetting => {
                    if let (Some(j), Some(m), Some((id, name))) = (&job, &f.machine, &shown) {
                        let from = materials::SaveFrom::Job {
                            force_typed: j.force_typed,
                        };
                        let r = lock(&self.session).save_as_my_setting(id, m, j.values, from);
                        actions.push(match r {
                            Ok(_) => Action::Info(text::saved_setting(name)),
                            Err(e) => Action::Error(e),
                        });
                    }
                }
                Do::SaveCut(v, record) => {
                    if let (Some(m), Some((id, name))) = (&f.machine, &shown) {
                        let from = materials::SaveFrom::Cut { record };
                        let r = lock(&self.session).save_as_my_setting(id, m, v, from);
                        actions.push(match r {
                            Ok(_) => Action::Info(text::saved_setting(name)),
                            Err(e) => Action::Error(e),
                        });
                    }
                }
                Do::ForceLadder { narrow } => {
                    let Some((id, name)) = &shown else { continue };
                    let test = MatTest::Ladder {
                        material: id.clone(),
                        machine: f.machine.clone(),
                        narrow,
                    };
                    let i = usize::from(narrow);
                    let done = match snap {
                        Some(snap) if rooms[i] == TestRoom::NewProject => self
                            .test_in_new_project(snap.doc_id, &test)
                            .then_some(LadderIn::NewProject),
                        Some(snap) => self.cut_the_ladder(snap.doc_id, &test),
                        // On Home a new untitled document takes it (or the
                        // empty one that is open).
                        None => self.ladder_from_home(&test).then_some(LadderIn::Home),
                    };
                    if let Some(done) = done {
                        match done {
                            LadderIn::Document => {
                                actions.push(Action::Info(text::ladder_added(name)));
                            }
                            LadderIn::Home => {
                                actions.push(Action::Info(text::ladder_project(name)));
                            }
                            // It has its own notice.
                            LadderIn::NewProject => {}
                        }
                        self.save_notes(actions);
                        self.ui.materials.close();
                    }
                }
                Do::Notes { material, text } => {
                    if let Err(e) = lock(&self.session).set_notes(&material, &text) {
                        actions.push(Action::Error(e));
                    }
                }
                Do::Hide { point, hidden } => {
                    if let Err(e) = lock(&self.session).set_hidden(point, hidden) {
                        actions.push(Action::Error(e));
                    }
                }
                Do::DeleteResult(id) => {
                    if let Err(e) = lock(&self.session).remove_result(&id) {
                        actions.push(Action::Error(e));
                    }
                }
                Do::Unlink(own) => {
                    if let Err(e) = lock(&self.session).unlink(&own) {
                        actions.push(Action::Error(e));
                    }
                }
                Do::LinkTo(target) => {
                    let Some((own, _)) = &shown else { continue };
                    match lock(&self.session).link(own, &target) {
                        Ok(()) => self.ui.materials.show(Some(target)),
                        Err(e) => actions.push(Action::Error(e)),
                    }
                }
                Do::Copy => {
                    let Some((id, _)) = &shown else { continue };
                    let made = lock(&self.session).copy_material(id);
                    match made {
                        Ok(copy) => {
                            self.ui.materials.show(Some(copy.clone()));
                            let s = lock(&self.session);
                            self.ui.materials.form =
                                forms::MaterialForm::edit(&s, &copy).map(forms::Form::Material);
                        }
                        Err(e) => actions.push(Action::Error(e)),
                    }
                }
                Do::Edit | Do::Delete | Do::Link | Do::AddResult => {
                    let Some((id, _)) = &shown else { continue };
                    let s = lock(&self.session);
                    let form = match a {
                        Do::Edit => forms::MaterialForm::edit(&s, id).map(forms::Form::Material),
                        Do::Delete => forms::DeleteAsk::new(&s, id).map(forms::Form::Delete),
                        Do::Link => Some(forms::Form::Link(forms::LinkForm::new(&s, id))),
                        _ => forms::ResultForm::new(&s, id, f.machine.as_ref())
                            .map(forms::Form::AddResult),
                    };
                    drop(s);
                    self.ui.materials.form = form;
                }
            }
            ctx.request_repaint();
        }
        if let Some(sub) = submit {
            self.form_submit(sub, actions);
            ctx.request_repaint();
        }
    }

    /// Does what the open form asks for. A refusal of the engine keeps the
    /// form open with its words; a success closes it and shows the
    /// material in the list.
    fn form_submit(&mut self, sub: forms::Submit, actions: &mut Vec<Action>) {
        use forms::Form;
        let Some(form) = self.ui.materials.form.take() else {
            return;
        };
        if sub == forms::Submit::Cancel {
            return;
        }
        let st = &mut self.ui.materials;
        match form {
            Form::Material(mut f) => {
                let done = f.request().and_then(|req| {
                    let mut s = lock(&self.session);
                    match &f.editing {
                        None => s.new_material(req),
                        Some(id) => s.edit_material(id, req).map(|()| id.clone()),
                    }
                });
                match done {
                    Ok(id) => st.show(Some(id)),
                    Err(e) => {
                        f.error = Some(e);
                        st.form = Some(Form::Material(f));
                    }
                }
            }
            Form::Delete(mut d) => {
                // Notes typed for it go with it.
                if st.notes.as_ref().is_some_and(|n| n.id == d.id) {
                    st.notes = None;
                }
                match lock(&self.session).delete_material(&d.id) {
                    Ok(()) => {
                        if st.selected.as_ref() == Some(&d.id) {
                            st.selected = None;
                        }
                        if st.pinned.as_ref() == Some(&d.id) {
                            st.pinned = None;
                        }
                    }
                    Err(e) => {
                        d.error = Some(e);
                        st.form = Some(Form::Delete(d));
                    }
                }
            }
            Form::Link(mut f) => {
                let Some(pick) = f.pick.clone() else {
                    st.form = Some(Form::Link(f));
                    return;
                };
                match lock(&self.session).link(&f.own, &pick) {
                    Ok(()) => st.show(Some(pick)),
                    Err(e) => {
                        f.error = Some(e);
                        st.form = Some(Form::Link(f));
                    }
                }
            }
            Form::AddResult(mut f) => {
                let done = f.request().and_then(|r| lock(&self.session).add_result(r));
                match done {
                    Ok(()) => actions.push(Action::Info(if f.also {
                        text::saved_setting(&f.material_name)
                    } else {
                        text::ADDED.to_string()
                    })),
                    Err(e) => {
                        f.error = Some(e);
                        st.form = Some(Form::AddResult(f));
                    }
                }
            }
        }
    }

    /// Saves what the notes field holds and was not saved yet (the window
    /// closes).
    fn save_notes(&mut self, actions: &mut Vec<Action>) {
        if let Some(n) = self.ui.materials.notes.take()
            && n.unsaved()
            && let Err(e) = lock(&self.session).set_notes(&n.id, &n.text)
        {
            actions.push(Action::Error(e));
        }
    }
}

/// Why no force ladder can go into the job now: the machine is an
/// export, it is not the job's machine, or the job is full. On Home a
/// new document takes it.
fn ladder_why(s: &Session, f: &Frame, job: Option<&JobContext>) -> Option<String> {
    if f.export {
        return Some(materials::LADDER_NEEDS_MACHINE.to_string());
    }
    let job = job?;
    if job.machine != f.machine {
        return Some(text::other_machine(&f.machine_name, &job.machine_name));
    }
    materials::ladder_plotter(s, f.machine.as_ref())
        .err()
        .map(|e| person_text(&e))
}

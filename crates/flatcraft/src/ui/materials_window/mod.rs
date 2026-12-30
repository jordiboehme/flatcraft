//! Materials, a workspace: every material with its best settings for one
//! of the person's machines. The bar ([`bar`]) has List and Graph, the
//! machine and the units, the search and the filters, and the person's own
//! materials; the list ([`list`]) or the graph ([`graph`]) fills the middle
//! with what the database holds at its foot; the details of the picked
//! material ([`detail`]) stand in a panel on the right.
//!
//! Materials shows no design, but it works on one: the active step of the
//! open design, from a snapshot of its own ([`FlatCraftApp::pump_materials`]),
//! without a plan. A person who came from Home ([`crate::ui::UiState::place`])
//! only looks around, and everything on the job is dimmed. A click counts
//! only for what the person saw when they pressed ([`Seen`]): the design, its
//! step, all of the job's values and the numbers of the details. When a tab,
//! an agent or a closed design changed any of it in between, nothing is
//! written.
//!
//! The rows are the engine's ([`materials::rows`]) and are built again
//! only when the material data, the cut log, the presets, the machine,
//! the job's plotter, the search or a filter changed; the details are built
//! again on the same changes. Double-click or Enter on a row puts that
//! material into the step (`job.set_material`, one undo step).
//!
//! "New material...", "Make my own copy", Edit..., Delete..., Link to...
//! and Add a result... open small [`forms`], one at a time, drawn after the
//! frame; an open form counts as a dialog. They write through the
//! session's own methods (GUI only).
//!
//! The person finds it as they left it: the search, the filters, the pick,
//! the view, the units and the scroll place stay while FlatCraft runs.
//! Notes that were typed are saved when the person goes elsewhere or
//! quits, and an open form is dropped.

pub mod bar;
mod detail;
mod forms;
pub mod graph;
pub mod list;
mod parts;
pub mod text;

use std::sync::Arc;

use egui::{Rect, Ui};
use flatcraft_engine::machine_tools::MachineTool;
use flatcraft_engine::machines::{self, MachineId, MachineKind};
use flatcraft_engine::materials::{
    self, CutValues, Detail, HiddenPoint, MaterialBlade, NarrowWhy, Row, RowQuery,
};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::test_project::{MatTest, TestRoom};
use flatcraft_materials::facts::MaterialGroup;
use flatcraft_materials::mapping::Mapping;
use serde_json::json;

use self::detail::{JobContext, NotesEdit};
use self::list::{Column, Conv, Units};
use super::LadderIn;
use super::frame::FrameCx;
use super::materials::{LadderPages, TestCutCache};
use super::prepare::{self, Snapshot};
use super::toasts::{Toast, ToastAction, UNDO_USED_CARD};
use super::{
    Action, FlatCraftApp, OTHER_DOC_ACTIVE, Workspace, cut, cut_bar, lock, person_text,
    settings_window,
};

pub(crate) use self::detail::{content as detail_content, summary as detail_summary};
pub(crate) use self::parts::view;

// ---------------------------------------------------------------- state

/// What the main view shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    List,
    Graph,
}

/// The state of Materials.
#[derive(Debug, Default)]
pub struct MaterialsWindowState {
    pub view: View,
    /// The person's machine the values are for; `None`: the machine of
    /// the active document's plotter.
    pub machine: Option<MachineId>,
    pub query: String,
    pub type_filter: Option<String>,
    pub brand_filter: Option<String>,
    pub shown: materials::Shown,
    pub units: Units,
    /// The column and whether reversed; `None`: the engine's order (type
    /// group, type, brand).
    pub sort: Option<(Column, bool)>,
    /// The material whose details show.
    pub selected: Option<String>,
    /// The material the graph keeps shown while searching.
    pub pinned: Option<String>,
    /// Where the main view was drawn last frame.
    pub rect: Option<Rect>,
    /// Materials showed in the last frame.
    here: bool,
    /// At the start of this frame no field and no menu had the keys: an
    /// Enter that ends the typing in the search field is the field's.
    keys_free: bool,
    /// What this frame draws from, and the design it works on; only
    /// between [`FlatCraftApp::pump_materials`] and
    /// [`FlatCraftApp::materials_workspace`].
    drawn_from: Option<(Shown, Option<Snapshot>)>,
    /// What the person asked for in this frame.
    asked: Vec<Do>,
    /// What the person saw in the last frame, and when they pressed.
    seen: Option<Seen>,
    aimed: Option<Seen>,
    /// The buttons of the details the last frame drew, and the one the person
    /// pressed.
    spots: Vec<detail::Spot>,
    pressed: Option<detail::Spot>,
    /// When the person came here, in seconds of egui's clock.
    came_at: f64,
    /// This frame has the second click of a double-click that led here: it
    /// means nothing here ([`keep_off`]).
    stray: bool,
    /// Scroll the selected row into view on the next frame.
    scroll_to_selected: bool,
    /// The scroll place of the list last frame, in points.
    scrolled: f32,
    /// The columns shown last frame.
    columns: Vec<Column>,
    /// The notes field of the detail panel.
    notes: Option<NotesEdit>,
    /// Typed notes that could not be saved, by material: the field shows
    /// them again, so nothing typed is lost.
    unsaved_notes: std::collections::BTreeMap<String, String>,
    /// The frame in which such notes last kept a close waiting, and whether
    /// the window stayed. It stays once: the next close goes through.
    held_open: Option<(u64, bool)>,
    /// The graph's view and what it drew last frame.
    graph: graph::GraphState,
    /// The open form (one at a time).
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
    /// The lists of the filters and what the database holds, by the
    /// revision of the material data and the cut log they are from.
    lists: Option<(u64, Arc<Lists>)>,
    list_builds: u64,
}

/// What the person saw in one frame that a click in Materials works on or
/// takes values from.
#[derive(Debug, Clone)]
struct Seen {
    /// The design and its active step; `None`: they came from Home.
    design: Option<(u64, u32)>,
    /// The job of that step: its material, its machine and its values.
    job: Option<JobContext>,
    /// The details with the numbers the buttons set, and what they are for.
    numbers: Option<(DetailKey, Arc<Detail>)>,
}

impl Seen {
    fn of(s: &Shown, snap: Option<&Snapshot>, detail: Option<&DetailData>) -> Self {
        Self {
            design: snap.map(|x| (x.doc_id, x.active_step.0)),
            job: s.job.clone(),
            numbers: detail.and_then(|d| Some((d.key.clone(), d.detail.clone()?))),
        }
    }

    fn same_job(&self, other: &Self) -> bool {
        self.design == other.design && self.job == other.job
    }

    /// Whether the details have the same numbers for the same machine and
    /// blade. The notes and the tips are no numbers.
    fn same_numbers(&self, other: &Self) -> bool {
        let (Some((a, x)), Some((b, y))) = (&self.numbers, &other.numbers) else {
            return self.numbers.is_none() && other.numbers.is_none();
        };
        a.same_place(b)
            && (Arc::ptr_eq(x, y)
                || (x.setting == y.setting && x.pools == y.pools && x.cuts == y.cuts))
    }

    /// Whether the details are of the same material on the same machine with
    /// the same blade.
    fn same_place(&self, other: &Self) -> bool {
        match (&self.numbers, &other.numbers) {
            (Some((a, _)), Some((b, _))) => a.same_place(b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// The selected material's details and what they were built from.
#[derive(Debug)]
struct DetailData {
    key: DetailKey,
    detail: Option<Arc<Detail>>,
    /// The material is on this computer.
    known: bool,
    /// Why "Narrow it down" has no ladder; `None`: it has one.
    narrow: Option<NarrowWhy>,
    /// The blade a force ladder uses, when it is not the one the numbers are
    /// for.
    ladder_blade: Option<String>,
    type_name: String,
    canonical: String,
    /// Own products linked to it: id and name.
    linked: Vec<(String, String)>,
    /// Worked ladder squares that cannot become the setting for the
    /// blade the numbers are for, by record id, and why.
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
    /// The blade the numbers are for.
    blade: Option<MaterialBlade>,
    /// The machine's list: other materials may lead to another blade of it.
    tools: Vec<MachineTool>,
    /// The blade a force ladder is for: that of the active step, when one
    /// is picked there for this material, else the one the material leads to.
    ladder_blade: Option<String>,
}

impl DetailKey {
    fn same_place(&self, other: &Self) -> bool {
        self.id == other.id
            && self.plotter == other.plotter
            && self.machine == other.machine
            && self.blade == other.blade
    }
}

/// What the rows were built from.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    materials: u64,
    profiles: u64,
    /// The active document's plotter: the machine a `None` machine means.
    plotter: String,
    /// The blade in the machine now and the list it is on: the numbers are
    /// per blade.
    blade: Option<String>,
    tools: Vec<MachineTool>,
    query: RowQuery,
    sort: Option<(Column, bool)>,
}

impl MaterialsWindowState {
    /// How often the ladders' pages and their room were worked out
    /// (tests).
    pub fn room_builds(&self) -> (u64, u64) {
        (self.cache.ladder_pages.builds, self.cache.rooms.builds)
    }

    /// Whether a form is open. It counts as a dialog.
    pub fn form_open(&self) -> bool {
        self.form.is_some()
    }

    /// Picks the material `select` and scrolls to it. The search and the
    /// filters are cleared then, so it shows in the list and in the
    /// details.
    pub fn show(&mut self, select: Option<String>) {
        if select.is_some() {
            self.query.clear();
            self.type_filter = None;
            self.brand_filter = None;
            self.shown = materials::Shown::Everything;
            self.selected = select;
            self.scroll_to_selected = true;
        }
    }

    /// The person went elsewhere: an open form goes, so no dialog that
    /// does not show locks the window. The rest waits for them.
    fn leave(&mut self) {
        self.form = None;
        self.rect = None;
        self.drawn_from = None;
        self.asked.clear();
        self.seen = None;
        self.aimed = None;
        self.spots.clear();
        self.pressed = None;
        self.stray = false;
    }

    /// Remembers what the person saw when they pressed the mouse: a click
    /// counts for that, not for what shows when they let go.
    fn aim(&mut self, ctx: &egui::Context) {
        let held = ctx.input(|i| {
            let p = &i.pointer;
            !p.any_pressed() && (p.any_down() || p.any_released())
        });
        if !held {
            self.aimed = self.seen.clone();
        }
    }

    /// Notes a click that is the second (or third) one of a double-click
    /// whose first click led here: whatever it falls on is not what the
    /// person meant.
    fn note_stray(&mut self, ctx: &egui::Context) {
        let apart = ctx.options(|o| o.input_options.max_double_click_delay);
        let left = egui::PointerButton::Primary;
        self.stray = ctx.input(|i| {
            let p = &i.pointer;
            let since = i.time - self.came_at;
            (p.button_double_clicked(left) && since <= apart)
                || (p.button_triple_clicked(left) && since <= 2.0 * apart)
        });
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
        self.cache.detail.as_ref()?.detail.as_deref()
    }

    /// Why there are no details: nothing is picked, the material is not on
    /// this computer, or a plotter preset is gone.
    fn no_detail(&self) -> &'static str {
        match &self.cache.detail {
            Some(d) if self.selected.is_some() => match &d.key.machine {
                _ if !d.known => text::NOT_HERE,
                Some(_) => text::NO_NUMBERS_MACHINE,
                None => text::NO_NUMBERS,
            },
            _ => text::PICK_ONE,
        }
    }

    /// The name of the picked material, also when there are no details of it.
    fn picked_name(&self) -> Option<String> {
        if let Some(d) = self.detail() {
            return Some(d.material.display_name());
        }
        let id = self.selected.as_ref()?;
        let row = self.cache.rows.iter().find(|r| &r.id == id)?;
        Some(row.product.clone().unwrap_or_else(|| row.type_name.clone()))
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

    /// How often the lists of the filters were worked out (tests).
    #[doc(hidden)]
    pub fn list_builds(&self) -> u64 {
        self.cache.list_builds
    }

    /// How often the rows were built (tests: not on every frame).
    #[doc(hidden)]
    pub fn builds(&self) -> u64 {
        self.cache.builds
    }
}

// ---------------------------------------------------------------- one frame

/// The choices of the filters, and what the database holds.
#[derive(Debug)]
struct Lists {
    /// The types for the Type filter: id and name, in list order.
    types: Vec<(String, String)>,
    /// The brands of the products, for the Brand filter.
    brands: Vec<String>,
    /// Types, products, reports and own cuts.
    counts: (usize, usize, usize, usize),
}

/// What Materials needs from the session each frame (cheap: the rows and
/// the lists are in the cache).
#[derive(Debug)]
struct Frame {
    /// The person's machines for the combo: id and name.
    machines: Vec<(MachineId, String)>,
    /// The machine the values are for, and its name.
    machine: Option<MachineId>,
    machine_name: String,
    /// The machine is an export for another app: no force numbers.
    export: bool,
    lists: Arc<Lists>,
    /// The force range of the machine's plotter.
    force_range: [u8; 2],
    /// The person has a machine FlatCraft drives (Add a result).
    driven: bool,
    /// The default material (Settings): it cannot be deleted.
    default_material: String,
    /// Why the machine never asks for Steady feed, which dims the
    /// switch of the material form.
    steady_why: Option<&'static str>,
}

impl Frame {
    /// The units the values show in: an export machine has grams only.
    fn units(&self, picked: Units) -> Units {
        if self.export { Units::GramsMmS } else { picked }
    }
}

/// What one frame of the materials draws from, worked out before drawing.
#[derive(Debug)]
struct Shown {
    pub frame: Frame,
    pub job: Option<JobContext>,
    /// The design and the step a material goes on, as the line at the top
    /// names them; `None`: the person came from Home.
    pub target: Option<String>,
    /// Why no force ladder can be added now.
    pub ladder_why: Option<String>,
    /// Where the ladder and the narrow one can go.
    pub rooms: [TestRoom; 2],
}

impl Shown {
    /// Why nothing can be done with the job while there is none: the person
    /// came from Home, or the plotter preset of the design is gone.
    fn no_job(&self) -> &'static str {
        if self.target.is_some() {
            cut::NO_PLOTTER
        } else {
            text::NO_DOCUMENT
        }
    }
}

/// The person's machine whose blade and settings the active design's job
/// uses ([`Session::values_machine`]).
fn job_machine(s: &Session) -> Option<MachineId> {
    s.values_machine(s.doc().id())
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

/// [`Lists`], kept in `cache` until the material data or the cut log
/// changes.
fn lists(s: &Session, cache: &mut Cache) -> Arc<Lists> {
    let revision = s.materials_revision();
    if let Some((at, lists)) = &cache.lists
        && *at == revision
    {
        return Arc::clone(lists);
    }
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
    let lists = Arc::new(Lists {
        counts: (types.len(), products.len(), reports, own_cuts),
        types: types.into_iter().map(|(_, name, id)| (id, name)).collect(),
        brands,
    });
    cache.lists = Some((revision, Arc::clone(&lists)));
    cache.list_builds += 1;
    lists
}

/// `doc_machine` is [`job_machine`].
fn frame(
    s: &Session,
    st: &MaterialsWindowState,
    doc_machine: Option<MachineId>,
    lists: Arc<Lists>,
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
        .map_or_else(|| s.goes_to(s.doc().id()).preset, |m| m.profile_id.clone());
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
    Frame {
        machines: machines_list,
        machine,
        machine_name,
        export,
        lists,
        force_range,
        driven: !forms::driven_machines(s).is_empty(),
        default_material: s.prefs.default_material.clone(),
        steady_why,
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
        plotter: s.goes_to(s.doc().id()).preset,
        blade: f.machine.as_ref().and_then(|m| s.machine_blade(m)),
        tools: tools_of(s, f),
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
        .map_or_else(|| s.goes_to(s.doc().id()).preset, |m| m.profile_id.clone());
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
        None => Some(NarrowWhy::NoMachine),
    };
    let ladder_blade =
        (f.machine.as_ref()).and_then(|m| materials::ladder_other_blade(s, &key.id, m));
    let type_name = detail.as_ref().map_or_else(String::new, |d| {
        data.material_ref(&d.material.type_id)
            .map_or_else(|| d.material.type_id.clone(), |t| t.name)
    });
    let known = data.material_ref(&key.id).is_some();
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
        detail: detail.map(Arc::new),
        known,
        narrow,
        ladder_blade,
        type_name,
        canonical,
        linked,
        save_cut_why,
        offer,
        can_link,
    });
}

/// The list of tools of the window's machine.
fn tools_of(s: &Session, f: &Frame) -> Vec<MachineTool> {
    let m = f.machine.as_ref().and_then(|m| s.machines.get(m));
    m.map_or_else(Vec::new, |m| m.tools.clone())
}

/// What the details of `id` on the window's machine are built from.
fn detail_key(s: &Session, id: String, f: &Frame) -> DetailKey {
    let machine = f.machine.as_ref();
    let ladder_blade = machine.and_then(|m| materials::ladder_blade(s, &id, m));
    let blade = machine.and_then(|m| materials::blade_shown(s, &id, m));
    DetailKey {
        id,
        materials: s.materials_revision(),
        profiles: s.profiles.revision(),
        plotter: s.goes_to(s.doc().id()).preset,
        machine: f.machine.clone(),
        blade,
        tools: tools_of(s, f),
        ladder_blade,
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

/// The worked ladder squares of `d` that cannot become the setting for
/// the blade the numbers are for (F19): cut with another blade, or before
/// the new blade went in. By record id, with the reason.
fn save_cut_why(
    s: &Session,
    d: &Detail,
    key: &DetailKey,
) -> std::collections::BTreeMap<String, String> {
    use flatcraft_materials::observe::ObsSource;
    use flatcraft_materials::record::{CutResult, RecordOrigin};
    let log = s.cut_log();
    let blade = key.blade.as_ref();
    let since = blade
        .and_then(|b| b.new_at.as_deref())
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
        let why = if blade.map(|b| b.id.as_str()) != Some(r.record.blade.as_str()) {
            let several = blade.and_then(|b| b.name.as_deref());
            Some(several.map_or_else(|| text::CUT_OTHER_BLADE.into(), text::cut_other_blade))
        } else if let Some(since) = since
            && r.local
                .at
                .parse::<jiff::Timestamp>()
                .is_ok_and(|at| at < since)
        {
            Some(text::CUT_OLD_BLADE.to_string())
        } else {
            None
        };
        if let Some(why) = why {
            out.insert(record_id.clone(), why);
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
        goes: s.goes_to(doc_id),
        step: st.id.0,
        material: s.materials.data.canonical(&m.id).to_string(),
        material_name: m.name.clone(),
        machine_name: doc_machine
            .as_ref()
            .and_then(|id| s.machines.get(id).map(|m| m.name.clone()))
            .unwrap_or_else(|| {
                let id = s.goes_to(doc_id).preset;
                s.profiles
                    .plotter(&id)
                    .map_or_else(|_| id.clone(), |p| p.name.clone())
            }),
        blade: (s.destination(doc_id).ok())
            .and_then(|to| s.blade_of_step(st, &to.plotter, to.machine_id())),
        other_blade: s.destination(doc_id).ok().and_then(|to| {
            let shown = s
                .blade_of_material(&m.id, &to.plotter, doc_machine.as_ref())?
                .id;
            let step = s.blade_of_step(st, &to.plotter, to.machine_id())?;
            let machine = doc_machine.as_ref();
            let (shown, step) = s.two_blades((machine, &shown), (machine, &step))?;
            Some(text::other_blade(&shown, &step))
        }),
        save_why: s.destination(doc_id).ok().and_then(|to| {
            let unsettled = s.unsettled_values(st, &to.plotter, to.machine_id())?;
            Some(unsettled.save_why())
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
#[derive(Debug, Clone, PartialEq)]
enum Do {
    /// A click on something that changed or went under the pointer.
    Missed,
    /// The way back to where the person came from.
    Back,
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

impl Do {
    /// It acts on one cut or one linked copy, which it names by its id.
    fn names_its_thing(&self) -> bool {
        matches!(
            self,
            Do::Hide { .. } | Do::DeleteResult(_) | Do::SaveCut(..) | Do::Unlink(_)
        )
    }

    /// It writes to the job, or takes values of it or of the details.
    fn reads_the_job(&self) -> bool {
        matches!(
            self,
            Do::Use(_)
                | Do::SetValues { .. }
                | Do::SaveSetting
                | Do::SaveCut(..)
                | Do::ForceLadder { .. }
        )
    }
}

// ---------------------------------------------------------------- app

/// Keeps a stray click ([`MaterialsWindowState::note_stray`]) from all that
/// `ui` draws in this frame, which looks as in any other one.
fn keep_off(ui: &mut Ui, st: &MaterialsWindowState) {
    if st.stray {
        ui.visuals_mut().disabled_alpha = 1.0;
        ui.disable();
    }
}

/// Before the panels draw: the keys of the list, unless a dialog
/// (`cx.modal`), a text field or an open list has them, also one of the
/// bar's footers ([`cut_bar::list_open`]).
pub(crate) fn before_panels(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    keep_off(ui, &cx.app.ui.materials);
    let ctx = ui.ctx();
    let st = &mut cx.app.ui.materials;
    let list_open = egui::Popup::is_any_open(ctx) || cut_bar::list_open(ctx);
    if cx.modal || !st.keys_free || ctx.egui_wants_keyboard_input() || list_open {
        return;
    }
    let Some(now) = st.drawn_from.take() else {
        return;
    };
    let mut asked = Vec::new();
    parts::list_keys(ctx, st, &now.0, &mut asked);
    st.asked.extend(asked);
    st.drawn_from = Some(now);
}

impl FlatCraftApp {
    /// Keeps [`super::UiState::place`]: the last of Home, Layout and
    /// Prepare the person was in.
    pub(crate) fn note_place(&mut self) {
        let w = self.ui.workspace;
        if matches!(w, Workspace::Home | Workspace::Layout | Workspace::Prepare) {
            self.ui.place = w;
        }
    }

    /// The person said which design they mean, by its tab or a new one:
    /// Materials works on it, also after Home.
    pub(crate) fn means_this_design(&mut self) {
        if self.ui.workspace == Workspace::Materials && self.ui.place == Workspace::Home {
            self.ui.place = Workspace::Layout;
        }
    }

    /// Goes to Materials, with `select` picked, and closes Settings and the
    /// troubleshooter (`Action::OpenMaterials`).
    pub(crate) fn show_materials(&mut self, select: Option<String>) {
        self.note_place();
        self.ui.troubleshoot.open = false;
        settings_window::leave(self);
        self.ui.materials.show(select);
        self.ui.workspace = Workspace::Materials;
    }

    /// Before the app bar draws: works out what Materials shows. In another
    /// workspace: saves typed notes and drops an open form. Never call it
    /// while holding the session lock.
    pub(crate) fn pump_materials(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let here = self.ui.workspace == Workspace::Materials;
        let was = std::mem::replace(&mut self.ui.materials.here, here);
        if !here {
            if was {
                self.save_typed_notes(actions);
                self.ui.materials.leave();
            }
            return;
        }
        let snap =
            (self.ui.place != Workspace::Home).then(|| prepare::snapshot_with(self, ctx, false));
        let shown = self.materials_shown(snap.as_ref());
        let st = &mut self.ui.materials;
        // The picked row is in view on every visit.
        st.scroll_to_selected |= !was;
        if !was {
            st.came_at = ctx.input(|i| i.time);
        }
        st.note_stray(ctx);
        st.keys_free = !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(ctx);
        st.aim(ctx);
        st.drawn_from = Some((shown, snap));
    }

    /// After the frame: does what was asked and draws the open form. Never
    /// call it while holding the session lock.
    pub(crate) fn materials_workspace(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let st = &mut self.ui.materials;
        let Some((s, snap)) = st.drawn_from.take() else {
            return;
        };
        let mut asked = std::mem::take(&mut st.asked);
        if std::mem::take(&mut st.stray) {
            asked.clear();
        }
        let t = self.tokens;
        let (types, steady_why) = (&s.frame.lists.types, s.frame.steady_why);
        let form = st.form.as_mut();
        let submit = form.and_then(|form| forms::show(ctx, form, types, steady_why, &t));
        let now = Seen::of(&s, snap.as_ref(), self.ui.materials.cache.detail.as_ref());
        self.do_materials(ctx, asked, (&s, &now), snap.as_ref(), actions);
        if let Some(sub) = submit {
            self.form_submit(sub, actions);
            ctx.request_repaint();
        }
        let st = &mut self.ui.materials;
        st.seen = Some(now);
    }

    /// Refreshes rows, details and graph and works out [`Shown`]. `snap`:
    /// the design whose active step the buttons act on.
    fn materials_shown(&mut self, snap: Option<&Snapshot>) -> Shown {
        let (f, job, ladder_why, pages) = {
            let s = lock(&self.session);
            let doc_machine = job_machine(&s);
            let lists = lists(&s, &mut self.ui.materials.cache);
            let f = frame(&s, &self.ui.materials, doc_machine.clone(), lists);
            refresh(&s, &mut self.ui.materials, &f);
            refresh_detail(&s, &mut self.ui.materials, &f);
            refresh_graph(&s, &mut self.ui.materials, &f);
            if let Some(forms::Form::Material(m)) = self.ui.materials.form.as_mut() {
                m.refill(&s);
            }
            let job =
                snap.and_then(|snap| job_context(&s, snap.doc_id, snap.active_step, doc_machine));
            let ladder_why = match (snap, &job) {
                (Some(_), None) => Some(cut::NO_PLOTTER.to_string()),
                _ => ladder_why(&s, &f, job.as_ref()),
            };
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
        let target = snap.map(|snap| self.target_name(snap));
        Shown {
            frame: f,
            job,
            target,
            ladder_why,
            rooms,
        }
    }

    /// The name of what a material goes on: the design of `snap`, with the
    /// name of its active step, as Prepare shows it, when it has several.
    /// Steps of the same name get their place in the job.
    fn target_name(&self, snap: &Snapshot) -> String {
        let steps = &snap.steps;
        let at = steps.iter().position(|x| x.id == snap.active_step.0);
        let step = at.filter(|_| steps.len() > 1).map(|i| {
            let name = steps[i].name.as_str();
            let alone = steps.iter().filter(|x| x.name == name).count() == 1;
            (name, (!alone).then_some((i + 1, steps.len())))
        });
        text::target(step, &self.doc_name(snap.doc_id))
    }

    /// Whether what the person pressed on is still so: `now`, what this
    /// frame drew, is what they saw when they pressed, and the design has not
    /// changed since. A material names itself, so only the job counts for
    /// it, and a ladder square brings its own values; the other buttons take
    /// numbers from the details, too.
    fn still_aimed(&mut self, a: &Do, now: &Seen, snap: Option<&Snapshot>) -> bool {
        let Some(aimed) = &self.ui.materials.aimed else {
            return false;
        };
        let same = match a {
            Do::Use(_) => true,
            Do::SaveCut(..) => aimed.same_place(now),
            _ => aimed.same_numbers(now),
        };
        if !same || !aimed.same_job(now) {
            return false;
        }
        let Some(snap) = snap else {
            return true;
        };
        let g = lock(&self.session);
        if g.doc().id() != snap.doc_id || g.doc().document.active_step() != snap.active_step {
            return false;
        }
        let machine = job_machine(&g);
        job_context(&g, snap.doc_id, snap.active_step, machine) == now.job
    }

    /// Does what the person asked for. What writes to the job or reads it is
    /// done only while all of it is still what the person saw
    /// ([`Self::still_aimed`]); else nothing is written and the next frame
    /// shows what is there now.
    fn do_materials(
        &mut self,
        ctx: &egui::Context,
        asked: Vec<Do>,
        (s, now): (&Shown, &Seen),
        snap: Option<&Snapshot>,
        actions: &mut Vec<Action>,
    ) {
        let (f, job, rooms) = (&s.frame, &s.job, s.rooms);
        // The material the detail panel shows, and its name.
        let shown = self
            .ui
            .materials
            .detail()
            .map(|d| (d.material.id.clone(), d.material.display_name()));
        // The blade its numbers are for.
        let shown_blade = (self.ui.materials.cache.detail.as_ref())
            .and_then(|d| Some(d.key.blade.as_ref()?.id.clone()));
        for a in asked {
            if a.reads_the_job() && !self.still_aimed(&a, now, snap) {
                self.click_missed();
                ctx.request_repaint();
                continue;
            }
            // Something is done: the notice that nothing was is old.
            if !matches!(a, Do::Notes { .. }) {
                self.ui.toasts.retain(|t| t.text != text::MISSED);
            }
            match a {
                Do::Use(id) => {
                    if let (Some(snap), Some(target)) = (snap, &s.target) {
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
                        self.use_material(snap, &id, &name, target);
                    }
                }
                Do::Missed => self.click_missed(),
                Do::Back => self.ui.workspace = self.ui.place,
                Do::NewMaterial => {
                    self.ui.materials.form =
                        Some(forms::Form::Material(forms::MaterialForm::new_material()));
                }
                Do::SetValues {
                    speed,
                    force,
                    passes,
                } => {
                    if let Some(j) = job {
                        actions.push(Action::run(
                            j.doc_id,
                            "job.set_overrides",
                            json!({ "step": j.step, "speed": speed, "force": force, "passes": passes }),
                        ));
                    }
                }
                Do::SaveSetting => {
                    if let (Some(j), Some(m), Some((id, name))) = (job, &f.machine, &shown) {
                        let from = materials::SaveFrom::Job {
                            force_typed: j.force_typed,
                        };
                        let r = lock(&self.session).save_step_setting(
                            id,
                            m,
                            j.blade.as_deref(),
                            j.values,
                            from,
                        );
                        actions.push(match r {
                            Ok(_) => Action::Info(text::saved_setting(name)),
                            Err(e) => Action::Error(e),
                        });
                    }
                }
                Do::SaveCut(v, record) => {
                    if let (Some(m), Some((id, name))) = (&f.machine, &shown) {
                        let from = materials::SaveFrom::Cut { record };
                        let r = lock(&self.session).save_step_setting(
                            id,
                            m,
                            shown_blade.as_deref(),
                            v,
                            from,
                        );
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
                        // To the ladder: back to the design it is in now.
                        // A new project shows itself.
                        match done {
                            LadderIn::Document => {
                                self.ui.workspace = self.ui.place;
                                actions.push(Action::Info(text::ladder_added(name)));
                            }
                            LadderIn::Home => {
                                actions.push(Action::Info(text::ladder_project(name)));
                            }
                            // It has its own notice.
                            LadderIn::NewProject => {}
                        }
                    }
                }
                Do::Notes { material, text } => {
                    self.write_notes(material, text, actions);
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
    }

    /// Puts the material `id` on the active step of `snap` and says so with
    /// an Undo. When values set by hand went with the old material, the
    /// notice about them stands alone ([`Self::material_is_set`]). The command
    /// and both revisions are of one lock, so the Undo never takes back what
    /// an agent did right after.
    fn use_material(&mut self, snap: &Snapshot, id: &str, name: &str, target: &str) {
        let doc_id = snap.doc_id;
        let params = json!({ "id": id, "step": snap.active_step.0 });
        let done = {
            let mut s = lock(&self.session);
            if s.doc().id() == doc_id {
                let before = s.doc().revision();
                let done = s.execute("job.set_material", params, Origin::User);
                Some(done.map(|v| (v, before, s.doc().revision())))
            } else {
                None
            }
        };
        let (done, before, revision) = match done {
            Some(Ok(done)) => done,
            Some(Err(e)) => return self.toast(Toast::error(person_text(&e))),
            None => return self.toast(Toast::warning(OTHER_DOC_ACTIVE)),
        };
        if self.material_is_set(doc_id, &done, Some(revision)) {
            return;
        }
        if revision == before {
            // Nothing changed, so there is nothing to take back.
            self.toast(Toast::info(text::USE_IN_JOB_ALREADY));
            return;
        }
        let undo = ToastAction::Undo {
            doc_id,
            revision,
            card: UNDO_USED_CARD,
        };
        self.toast(Toast::info(text::used(name, target)).with_action(undo));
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
                match lock(&self.session).delete_material(&d.id) {
                    Ok(()) => {
                        // Notes typed for it go with it.
                        st.unsaved_notes.remove(&d.id);
                        if st.notes.as_ref().is_some_and(|n| n.id == d.id) {
                            st.notes = None;
                        }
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

    /// Saves the notes `text` of `material`. When that fails they are kept
    /// for the field ([`MaterialsWindowState::unsaved_notes`]).
    fn write_notes(&mut self, material: String, text: String, actions: &mut Vec<Action>) {
        let saved = lock(&self.session).set_notes(&material, &text);
        let Err(e) = saved else { return };
        // Tried again and again while it fails, but said once.
        let says = |a: &Action| matches!(a, Action::Error(x) if *x == e);
        if !self.ui.toasts.iter().any(|t| t.text == e) && !actions.iter().any(says) {
            actions.push(Action::Error(e));
        }
        let st = &mut self.ui.materials;
        if st.notes.as_ref().is_some_and(|n| n.id == material) {
            st.notes = None;
        }
        st.unsaved_notes.insert(material, text);
    }

    /// The window is asked to close: saves the typed notes. Whether it has
    /// to stay open because some could not be saved, so the person can read
    /// why. The same request may ask twice in one frame (`logic` and
    /// [`super::shell`]).
    pub(crate) fn notes_hold_the_window(&mut self, ctx: &egui::Context) -> bool {
        let frame = ctx.cumulative_frame_nr();
        let last = self.ui.materials.held_open;
        if let Some((_, stays)) = last.filter(|(at, _)| *at == frame) {
            return stays;
        }
        let mut said = Vec::new();
        self.save_typed_notes(&mut said);
        if self.ui.materials.unsaved_notes.is_empty() {
            self.ui.materials.held_open = None;
            return false;
        }
        let stays = last.is_none();
        self.ui.materials.held_open = Some((frame, stays));
        // The second time the person has read it.
        if stays {
            self.apply(ctx, said);
        }
        stays
    }

    /// Whether notes wait that could not be written, and the person has not
    /// been stopped for them yet: a quit has to ask first.
    pub(crate) fn notes_hold_a_quit(&self) -> bool {
        let st = &self.ui.materials;
        let refused = |n: &NotesEdit| n.refused && n.unsaved();
        st.held_open.is_none()
            && (!st.unsaved_notes.is_empty() || st.notes.as_ref().is_some_and(refused))
    }

    /// Writes the notes that are being typed, for a quit from the system,
    /// which gives the window no frame to do it ([`crate::os_quit`]). False
    /// when that fails, so the window asks; not again once the person was
    /// stopped for it. A session in use right now counts as failed: the
    /// window writes them then and closes by itself.
    pub(crate) fn typed_notes_saver(&self) -> Option<crate::os_quit::Save> {
        let st = &self.ui.materials;
        let n = st.notes.as_ref().filter(|n| n.unsaved())?;
        let (id, text) = (n.id.clone(), n.text.clone());
        let session = self.session.clone();
        let was_told = st.held_open.is_some();
        Some(Box::new(move || {
            let saved = session
                .try_lock()
                .is_ok_and(|mut s| s.set_notes(&id, &text).is_ok());
            saved || was_told
        }))
    }

    /// Says that a click did not count, in one notice however often.
    fn click_missed(&mut self) {
        self.ui.toasts.retain(|t| t.text != text::MISSED);
        self.toast(Toast::info(text::MISSED));
    }

    /// Saves the notes that were typed and not saved yet: the person goes
    /// elsewhere, or the window closes. Never call it while holding the
    /// session lock.
    pub(crate) fn save_typed_notes(&mut self, actions: &mut Vec<Action>) {
        let st = &mut self.ui.materials;
        let mut left = std::mem::take(&mut st.unsaved_notes);
        if let Some(n) = st.notes.take().filter(NotesEdit::unsaved) {
            left.insert(n.id, n.text);
        }
        for (id, text) in left {
            self.write_notes(id, text, actions);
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

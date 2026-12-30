//! The material picker: the types of the material database in groups,
//! each with its products under it, then the person's own; a hover card
//! per material with its tips and the values it cuts with on the active
//! plotter, and the "Start with a test cut" hint for a material never cut.

use crate::ui::metrics;
use egui::{RichText, Ui};
use flatcraft_device::PlotterProfile;
use flatcraft_engine::cutlog::CutLog;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{JobCardLines, ladder_blade, ladder_page};
use flatcraft_engine::session::Session;
use flatcraft_engine::test_project::{MatTest, TestRoom, room_for};
use flatcraft_materials::facts::{MatTack, MaterialGroup};
use flatcraft_materials::layers::{Kind, MaterialRef};
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::{MaterialProfile, ValueSource};

use super::Action;
use super::inspector::blocks::HintButton;
use super::prepare::Snapshot;
use super::theme::Tokens;

/// One entry of the material picker.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialCard {
    pub id: String,
    pub name: String,
    /// Shipped with FlatCraft (not one of the person's own).
    pub system: bool,
    /// A product: it is listed under its type.
    pub product: bool,
    pub group: MaterialGroup,
    /// What it cuts with on the active plotter
    /// ([`Session::resolve_material`]); `None` without a plotter.
    pub profile: Option<MaterialProfile>,
    /// What to set on the panel of the active plotter, when that sets the
    /// force: the card says it in place of the values.
    pub panel: Option<String>,
    /// The cut log has a cut with this material.
    pub cut_before: bool,
    /// What the picker's search looks in (`Materials::search_text`).
    pub search: String,
}

/// The picker entries in picker order: by group, each shipped type
/// (by name) with its shipped products under it (by name), then the
/// person's own types and products of that group by name. The values are
/// resolved for `plotter`, the active document's.
pub fn cards(
    s: &Session,
    plotter: Option<&PlotterProfile>,
    machine: Option<&MachineId>,
    log: &CutLog,
) -> Vec<MaterialCard> {
    let data = &s.materials.data;
    let types = data.types();
    let products = data.products();
    let by_name = |v: &mut Vec<&MaterialRef>| {
        v.sort_by_key(|m| m.display_name().to_lowercase());
    };
    let mut order: Vec<&MaterialRef> = Vec::new();
    for group in MaterialGroup::ALL {
        let mut shipped: Vec<&MaterialRef> = types
            .iter()
            .filter(|t| t.group == group && !t.own)
            .collect();
        by_name(&mut shipped);
        for t in shipped {
            order.push(t);
            let mut under: Vec<&MaterialRef> = products
                .iter()
                .filter(|p| p.type_id == t.id && !p.own)
                .collect();
            by_name(&mut under);
            order.extend(under);
        }
        let mut own: Vec<&MaterialRef> = types
            .iter()
            .chain(&products)
            .filter(|m| m.group == group && m.own)
            .collect();
        by_name(&mut own);
        order.extend(own);
    }
    let base = active_step(s);
    order
        .into_iter()
        .map(|m| {
            let mut step = base.clone();
            step.material_id = m.id.clone();
            step.material_type = m.type_id.clone();
            step.material_name = m.display_name();
            step.speed = None;
            step.force = None;
            step.passes = None;
            step.blade_setting = None;
            MaterialCard {
                id: m.id.clone(),
                name: m.display_name(),
                system: !m.own,
                product: m.kind == Kind::Product,
                group: m.group,
                profile: plotter.and_then(|p| s.resolve_material(&step, p, machine).ok()),
                panel: plotter.and_then(|p| s.panel_line(&m.id, p)),
                cut_before: log.has_cut(&s.materials.data, &m.id),
                search: data.search_text(&m.id),
            }
        })
        .collect()
}

/// The picker entries, built again only when the plotter, the presets
/// (their store revision), the material data or the cut log change, not
/// on every frame. The same goes for Recent and Tried on this machine,
/// and for the Job card's lines.
#[derive(Debug, Clone, Default)]
pub struct CardsCache {
    key: Option<CardsKey>,
    cards: Vec<MaterialCard>,
    picks: Option<(PicksKey, Picks)>,
    lines: Option<(LinesKey, JobCardLines)>,
    /// How often the entries were built (for tests).
    pub builds: u64,
}

/// "Recent" and "Tried on this machine" of the picker, as canonical ids.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Picks {
    /// The last five materials cut, on any machine.
    pub recent: Vec<String>,
    /// The materials with an own worked cut on the job's machine.
    pub tried_here: Vec<String>,
}

/// How many materials "Recent" lists.
pub const RECENT_COUNT: usize = 5;

/// The plotter, the machine, the presets' revision, the materials revision
/// the cut log and the blade of the active step the entries were made with.
type CardsKey = (
    Option<String>,
    Option<MachineId>,
    u64,
    u64,
    std::sync::Arc<CutLog>,
    Option<String>,
);

/// The machine, the materials revision and the cut log [`Picks`] were
/// read with.
type PicksKey = (Option<MachineId>, u64, std::sync::Arc<CutLog>);

/// What [`JobCardLines`] were read with: the plotter, the presets'
/// revision, the materials revision, the cut log, the default material,
/// the step's material (id, type and name), the machine of the plotter
/// and the blade of the step.
type LinesKey = (
    Option<String>,
    u64,
    u64,
    std::sync::Arc<CutLog>,
    String,
    [String; 3],
    Option<MachineId>,
    Option<String>,
);

/// The step on the card, whose blade the values are for.
fn active_step(s: &Session) -> &flatcraft_core::document::Step {
    let doc = &s.doc().document;
    let active = doc.job.step(doc.active_step());
    active.unwrap_or_else(|| doc.job.primary())
}

impl CardsCache {
    pub fn get(
        &mut self,
        s: &Session,
        plotter: Option<&PlotterProfile>,
        machine: Option<&MachineId>,
        log: &std::sync::Arc<CutLog>,
    ) -> Vec<MaterialCard> {
        let plotter_id = plotter.map(|p| p.id.clone());
        let (profiles, materials) = (s.profiles.revision(), s.materials_revision());
        let blade = plotter.and_then(|p| s.blade_of_step(active_step(s), p, machine));
        let fresh = self.key.as_ref().is_some_and(|(p, on, r, m, l, b)| {
            *p == plotter_id
                && on.as_ref() == machine
                && *r == profiles
                && *m == materials
                && std::sync::Arc::ptr_eq(l, log)
                && *b == blade
        });
        if !fresh {
            self.cards = cards(s, plotter, machine, log);
            self.builds += 1;
            self.key = Some((
                plotter_id,
                machine.cloned(),
                profiles,
                materials,
                log.clone(),
                blade,
            ));
        }
        self.cards.clone()
    }

    /// Recent and Tried on `machine`.
    pub fn picks(
        &mut self,
        s: &Session,
        machine: Option<&MachineId>,
        log: &std::sync::Arc<CutLog>,
    ) -> Picks {
        let key: PicksKey = (machine.cloned(), s.materials_revision(), log.clone());
        if let Some((k, p)) = &self.picks
            && k.0 == key.0
            && k.1 == key.1
            && std::sync::Arc::ptr_eq(&k.2, &key.2)
        {
            return p.clone();
        }
        let picks = Picks {
            recent: flatcraft_engine::materials::recent_materials(s, RECENT_COUNT),
            tried_here: machine
                .map(|m| flatcraft_engine::materials::tried_here(s, m))
                .unwrap_or_default(),
        };
        self.picks = Some((key, picks.clone()));
        picks
    }

    /// The Job card's lines for `step` on `plotter` and `machine`
    /// ([`flatcraft_engine::materials::job_card_lines`]).
    pub fn lines(
        &mut self,
        s: &Session,
        step: &flatcraft_core::document::Step,
        plotter: Option<&PlotterProfile>,
        machine: Option<&MachineId>,
        log: &std::sync::Arc<CutLog>,
    ) -> JobCardLines {
        let key: LinesKey = (
            plotter.map(|p| p.id.clone()),
            s.profiles.revision(),
            s.materials_revision(),
            log.clone(),
            s.prefs.default_material.clone(),
            [
                step.material_id.clone(),
                step.material_type.clone(),
                step.material_name.clone(),
            ],
            machine.cloned(),
            plotter.and_then(|p| s.blade_of_step(step, p, machine)),
        );
        if let Some((k, l)) = &self.lines
            && std::sync::Arc::ptr_eq(&k.3, &key.3)
            && (&k.0, k.1, k.2, &k.4, &k.5, &k.6, &k.7)
                == (&key.0, key.1, key.2, &key.4, &key.5, &key.6, &key.7)
        {
            return l.clone();
        }
        let lines = match plotter {
            Some(p) => flatcraft_engine::materials::job_card_lines(s, step, p, machine),
            None => JobCardLines {
                setting: SettingState::None,
                suggestion: None,
                type_hint: None,
                machine: None,
                blade: None,
            },
        };
        self.lines = Some((key, lines.clone()));
        lines
    }
}

/// What a mat tack means for this material, with the term explained.
pub fn tack_text(t: MatTack) -> &'static str {
    match t {
        MatTack::Light => {
            "Mat: light grip. The mat's tack is how sticky it is; a light one lets thin paper go without tearing."
        }
        MatTack::Standard => {
            "Mat: standard grip. The mat's tack is how sticky it is; the standard one holds most materials."
        }
        MatTack::Strong => {
            "Mat: strong grip. The mat's tack is how sticky it is; a strong one keeps stiff sheets from shifting."
        }
    }
}

/// What the backing sheet means for this material.
pub fn backing_text(backing: bool) -> &'static str {
    if backing {
        "It sits on a backing sheet: small loose parts stay on it until you lift them (with transfer tape for vinyl)."
    } else {
        "It has no backing sheet, so small loose parts, like the middle of an O, fall out."
    }
}

/// The sentence on mirroring material cut from the back.
pub const MIRROR_TEXT: &str = "This material is cut from the back, so the cut is mirrored (flipped left to right): it reads right once ironed on. Prepare asks how.";

/// The hint for a material never cut.
pub const NEVER_CUT_TEXT: &str = "Never cut on this computer: start with a test cut.";

/// What the blade number of [`values_text`] is.
const BLADE_IS: &str = " (the number you turn the blade cap to by hand)";
/// [`BLADE_IS`] as a sentence of its own.
pub const BLADE_CAP: &str = "The blade number is what you turn the blade cap to by hand.";
/// [`MIRROR_TEXT`] in a few words, which show at once.
pub const MIRROR_NOW: &str = "Cut from the back, mirrored.";

/// The values line of a card: "Your setting: speed 5, force 10, 1 pass,
/// blade 1." (or "FlatCraft suggests ...", or "Starts at ..." on an
/// export machine), or the no-data line.
pub fn values_text(m: &MaterialProfile) -> String {
    let passes = if m.passes == 1 {
        "1 pass".to_string()
    } else {
        format!("{} passes", m.passes)
    };
    let blade = m
        .blade_depth
        .map(|d| format!(", blade {d}{BLADE_IS}"))
        .unwrap_or_default();
    let values = format!("speed {}, force {}, {passes}{blade}.", m.speed, m.force);
    match m.source {
        ValueSource::Setting => format!("Your setting: {values}"),
        ValueSource::Suggestion | ValueSource::Override => format!("FlatCraft suggests {values}"),
        ValueSource::NoMachine => format!("Starts at {values}"),
        ValueSource::NoData => flatcraft_materials::resolved::NO_DATA.to_string(),
    }
}

/// The hover card of a picker entry: the tips, the values it cuts with on
/// this plotter, the mat, the backing sheet, mirroring for iron-on, and
/// the test cut hint.
pub fn card_text(c: &MaterialCard) -> String {
    card_parts(c).0.join("\n\n")
}

/// [`card_text`] as the card of a picker entry: the values are its short
/// part, with what to watch out for now behind them (the plotter cannot do
/// these values, the material is cut mirrored or was never cut). All else is
/// its rest.
pub fn entry_text(c: &MaterialCard) -> String {
    let (values, now, rest) = at_once(c);
    let rest: String = rest.iter().map(|p| format!("\n\n{p}")).collect();
    let text = match rest.as_str() {
        "" => values,
        rest => format!("{values}\n{}", super::groups::kept(rest)),
    };
    with_warnings(text, &now)
}

/// The card of the picker while `c` is picked: its name, its values and what
/// to watch out for show at once, all else is the rest.
pub fn picked_text(c: &MaterialCard) -> String {
    use super::groups::{kept, with_state};
    let (values, now, mut rest) = at_once(c);
    let short = values.replace(BLADE_IS, "");
    if short != values {
        rest.insert(0, BLADE_CAP.to_string());
    }
    let rest: String = rest.iter().map(|p| format!("\n\n{p}")).collect();
    // With a warning about the values there is room for the first words.
    let warned = c.profile.as_ref().is_some_and(|m| m.clip.is_some());
    let head = if warned { PICKER_WARNED } else { PICKER_PICKED };
    let text = format!("{head}{}", kept(&rest));
    let text = with_state(&text, &format!("{}: {short}", c.name));
    with_warnings(text, &now)
}

fn with_warnings(text: String, now: &[String]) -> String {
    now.iter().fold(text, |text, w| {
        super::groups::with_note(&text, &format!("\n\n{w}"))
    })
}

/// The parts of [`card_text`]: the values, what to watch out for now, and
/// all else.
fn at_once(c: &MaterialCard) -> (String, Vec<String>, Vec<String>) {
    let (mut parts, values) = card_parts(c);
    let values = super::groups::kept(&parts.remove(values));
    let clip = c.profile.as_ref().and_then(|m| m.clip.as_deref());
    let warns = |p: &String| clip == Some(p.as_str()) || p == NEVER_CUT_TEXT;
    let mirrored = parts.iter().any(|p| p == MIRROR_TEXT);
    let (mut now, rest): (Vec<String>, Vec<String>) = parts.into_iter().partition(warns);
    if mirrored {
        now.insert(0, MIRROR_NOW.to_string());
    }
    (values, now, rest)
}

/// The parts of [`card_text`], and which of them says the values.
fn card_parts(c: &MaterialCard) -> (Vec<String>, usize) {
    let Some(m) = &c.profile else {
        let pick = "Pick a machine first: the values depend on the machine that cuts.";
        return (vec![pick.into()], 0);
    };
    let mut parts = Vec::new();
    if !m.tips.trim().is_empty() {
        parts.push(m.tips.trim().to_string());
    }
    let values = parts.len();
    parts.push(c.panel.clone().unwrap_or_else(|| values_text(m)));
    if let Some(note) = &m.note
        && m.source != ValueSource::NoData
    {
        parts.push(note.clone());
    }
    if let Some(clip) = &m.clip {
        parts.push(clip.clone());
    }
    parts.push(tack_text(m.mat_tack).to_string());
    parts.push(backing_text(m.backing).to_string());
    if flatcraft_engine::troubleshoot::iron_on(m) {
        parts.push(MIRROR_TEXT.to_string());
    }
    if !c.cut_before && m.source != ValueSource::NoData {
        parts.push(NEVER_CUT_TEXT.to_string());
    }
    (parts, values)
}

/// The card of a group heading in the picker.
pub fn group_hint(g: MaterialGroup) -> &'static str {
    match g {
        MaterialGroup::Vinyl => {
            "Self-adhesive vinyl on a backing sheet, for decals, signs and labels. You lift the finished design with transfer tape."
        }
        MaterialGroup::IronOn => {
            "Heat transfer vinyl that you iron onto fabric. It is cut from the back, so the design is cut mirrored (flipped left to right)."
        }
        MaterialGroup::PaperAndCard => {
            "Paper, card, kraft, vellum and sticker paper. Most have no backing sheet, so small loose parts fall out."
        }
        MaterialGroup::Other => {
            "Stencil film, window cling, magnet sheets, and your own materials that have no group."
        }
    }
}

/// The card of the picker with the values of the picked material on it
/// ([`picked_text`]): no need to look for them in the list.
const PICKER_PICKED: &str = "What you cut. It sets the speed, force and passes.\nThey come from your own setting that worked, else from FlatCraft's suggestion.";
/// The same while a warning about its values has to show at once, too.
const PICKER_WARNED: &str = "What you cut.\nIt sets the speed, force and passes. They come from your own setting that worked, else from FlatCraft's suggestion.";
/// The card of the picker itself.
pub const PICKER_HINT: &str = "What you cut. It sets the speed, force and passes.\nThey come from your own setting that worked, else from FlatCraft's suggestion. The card of each material says which side goes up and which mat to use. Hover a material in the list to read it.";

/// What the person picked in a material picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// Another material, by id.
    Material(String),
    /// "Browse materials...": the way to Materials.
    Browse,
}

impl Pick {
    /// The action of a pick in a picker whose current material is
    /// `current`: "Browse materials..." goes to Materials with it picked;
    /// `None` for a material (the caller sets it).
    pub fn browse_action(&self, current: &str) -> Option<Action> {
        (*self == Pick::Browse).then(|| Action::OpenMaterials {
            select: Some(current.to_string()),
        })
    }
}

/// The material picker: a combo grouped by kind of material, with
/// Recent and Tried on this machine first. Returns the combo and what
/// was picked: a material other than the document's, or "Browse
/// materials...". Its card is [`picker_card`]; the row that holds it
/// shows it.
pub fn picker(ui: &mut Ui, snap: &Snapshot, t: &Tokens) -> (egui::Response, Option<Pick>) {
    let current = &snap.step().material_id;
    let text = snap
        .material
        .as_ref()
        .map_or(current.as_str(), |m| m.name.as_str());
    grouped_combo(
        ui,
        egui::IdSalt::new("Material"),
        current,
        text,
        &snap.material_cards,
        &snap.picks,
        t,
        ui.available_width(),
        true,
    )
}

/// The heading over the last materials cut.
pub const RECENT: &str = "Recent";
/// Its card.
pub const RECENT_HINT: &str = "The last materials you cut, on any machine, newest first. Back to an old favourite in one click.";
/// The heading over the materials that worked on this machine (the same
/// words as the filter in Materials).
pub const TRIED_HERE: &str = super::materials_window::text::TRIED_HERE;
/// Its card.
pub const TRIED_HERE_HINT: &str = "Materials that cut well on this machine before: a cut you rated as worked, or values you saved as your setting.";
/// The picker's search field: its accessible name, the text it shows
/// while empty, and its card.
pub const PICKER_SEARCH: &str = "Find a material";
pub const PICKER_SEARCH_PLACEHOLDER: &str = "Type to find...";
pub const PICKER_SEARCH_HINT: &str = "Finds a material by a few letters of a brand, a product or a type, like oracal, 651 or card.\nUpper and lower case do not matter. Enter picks the first one that is left.";
/// The list while the search finds nothing.
pub const PICKER_NOTHING: &str =
    "Nothing matches. Try fewer letters, or Browse materials... for the whole database.";

/// The grouped combo itself, for any place that picks a material: a
/// search field, "Recent" and "Tried on this machine" from `picks` (left
/// out while empty), the group headings with a card each and one entry
/// per material with its card, and with `browse` "Browse materials..."
/// last (the job's pickers; the window can put a material into the job,
/// not into a setting). Typing filters every part. An entry's card opens
/// beside the list, never over it. `id_salt` keeps the popups of two
/// pickers apart. Returns the combo and what was picked: a material
/// other than `current`, or "Browse materials...".
#[allow(clippy::too_many_arguments)]
pub fn grouped_combo(
    ui: &mut Ui,
    id_salt: egui::IdSalt,
    current: &str,
    text: &str,
    cards: &[MaterialCard],
    picks: &Picks,
    t: &Tokens,
    width: f32,
    browse: bool,
) -> (egui::Response, Option<Pick>) {
    let mut picked = None;
    // The combo's own id, as egui makes it (it wraps the salt once more).
    let button_id = ui.make_persistent_id(egui::IdSalt::new(id_salt));
    let query_id = button_id.with("query");
    let shown_id = button_id.with("shown");
    let r = egui::ComboBox::from_id_salt(id_salt)
        .selected_text(text)
        .width(width)
        .truncate()
        .height(600.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let ctx = ui.ctx().clone();
            // A new look starts with an empty search, ready to type.
            // The list is new when it was not drawn in the pass before,
            // however it closed (a pick, Escape, a click outside, or the
            // place that holds it no longer drawn).
            let pass = ctx.cumulative_pass_nr();
            let last = ctx.data(|d| d.get_temp::<u64>(shown_id));
            let just_opened = last.is_none_or(|l| l + 1 < pass);
            ctx.data_mut(|d| d.insert_temp(shown_id, pass));
            let mut query: String = if just_opened {
                String::new()
            } else {
                ctx.data(|d| d.get_temp(query_id)).unwrap_or_default()
            };
            let search = ui.add(
                egui::TextEdit::singleline(&mut query)
                    .hint_text(PICKER_SEARCH_PLACEHOLDER)
                    .desired_width(f32::INFINITY),
            );
            super::settings::set_name(ui, &search, PICKER_SEARCH);
            super::groups::card(&search, PICKER_SEARCH, PICKER_SEARCH_HINT, None, true);
            // Ready to type: the combo's own button takes the focus with
            // the click that opened it, so the field asks again.
            if just_opened {
                // A new look starts at the top, with Recent first.
                search.scroll_to_me(Some(egui::Align::TOP));
            }
            let focus = ctx.memory(|m| m.focused());
            if just_opened || focus.is_none() || focus == Some(button_id) {
                search.request_focus();
            }
            let enter = search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ctx.data_mut(|d| d.insert_temp(query_id, query.clone()));
            let fits =
                |c: &&MaterialCard| flatcraft_materials::layers::text_matches(&c.search, &query);
            let by_id = |id: &String| cards.iter().find(|c| &c.id == id);
            // The list's own width: a card opens beside it.
            let list = ui.max_rect();
            // The first entry left, for Enter.
            let mut first: Option<String> = None;
            let mut entry = |ui: &mut Ui, c: &MaterialCard, indent: bool| {
                let r = ui
                    .horizontal(|ui| {
                        if indent {
                            ui.add_space(metrics::INDENT);
                        }
                        ui.selectable_label(c.id == current, &c.name)
                    })
                    .inner;
                entry_card(&r, c, list);
                first.get_or_insert_with(|| c.id.clone());
                if r.clicked() {
                    if c.id != current {
                        picked = Some(Pick::Material(c.id.clone()));
                    }
                    ui.close();
                }
            };
            let lists = [
                (RECENT, RECENT_HINT, &picks.recent),
                (TRIED_HERE, TRIED_HERE_HINT, &picks.tried_here),
            ];
            for (heading, hint, ids) in lists {
                let entries: Vec<&MaterialCard> =
                    ids.iter().filter_map(by_id).filter(fits).collect();
                if entries.is_empty() {
                    continue;
                }
                group_heading(ui, heading, hint, t);
                for c in entries {
                    entry(ui, c, false);
                }
            }
            for group in MaterialGroup::ALL {
                let entries: Vec<&MaterialCard> = cards
                    .iter()
                    .filter(|c| c.group == group)
                    .filter(fits)
                    .collect();
                if entries.is_empty() {
                    continue;
                }
                group_heading(ui, group.label(), group_hint(group), t);
                for c in entries {
                    entry(ui, c, c.product);
                }
            }
            if first.is_none() {
                ui.add(
                    egui::Label::new(
                        RichText::new(PICKER_NOTHING)
                            .font(metrics::secondary())
                            .color(t.text_dim),
                    )
                    .wrap(),
                );
            }
            if enter && let Some(id) = first {
                if id != current {
                    picked = Some(Pick::Material(id));
                }
                ui.close();
            }
            if !browse {
                return;
            }
            ui.separator();
            let r = ui.selectable_label(false, super::materials_window::text::BROWSE);
            super::groups::card(
                &r,
                super::materials_window::text::BROWSE,
                super::materials_window::text::BROWSE_HINT,
                None,
                true,
            );
            if r.clicked() {
                picked = Some(Pick::Browse);
                ui.close();
            }
        });
    if r.inner.is_none() {
        // Closed: the next look starts fresh.
        ui.ctx().data_mut(|d| d.remove::<u64>(shown_id));
    }
    (r.response, picked)
}

/// A heading of the picker's list, with its card.
fn group_heading(ui: &mut Ui, heading: &str, hint: &str, t: &Tokens) {
    let h = ui.label(
        RichText::new(heading)
            .font(metrics::subsection_title())
            .color(t.text_dim),
    );
    super::groups::card(&h, heading, hint, None, true);
}

/// The card of a picker entry, beside the list: it is anchored on the
/// whole row of the list (`list` is the list's rect), so a short
/// or indented name never puts it over the other entries.
fn entry_card(r: &egui::Response, c: &MaterialCard, list: egui::Rect) {
    let row = egui::Rect::from_x_y_ranges(list.x_range(), r.rect.y_range());
    let mut anchor = r.clone();
    anchor.rect = row;
    anchor.interact_rect = row;
    super::groups::card(&anchor, &c.name, &entry_text(c), None, true);
}

/// The notice after a new material cleared the values set by hand.
/// `cleared` are the names in the order they went back ("force", "passes").
pub fn material_toast(cleared: &[&str], material: &str) -> String {
    let names = match cleared {
        [] => String::new(),
        [a] => (*a).to_string(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    };
    format!(
        "Fresh material, fresh settings: the {names} you set by hand went back to {material}'s values."
    )
}

/// The card of the material picker, with the picked material's card.
pub fn picker_card(snap: &Snapshot) -> String {
    let current = &snap.step().material_id;
    match snap.material_cards.iter().find(|c| &c.id == current) {
        Some(c) => picked_text(c),
        None => PICKER_HINT.to_string(),
    }
}

/// The test cut hint's heading.
pub const TEST_CUT_TITLE: &str = "Start with a test cut";
/// The id of the test cut hint, for hiding it (`Preferences.hidden_tips`).
pub const TEST_CUT_TIP: &str = "job.test_cut";
/// The test cut hint's button (and the troubleshooter's test cut item's).
pub const TEST_CUT_BUTTON: &str = "Cut the test";
/// The card of [`TEST_CUT_BUTTON`].
pub const TEST_CUT_CARD: &str = "Puts the peel test on a free spot of the mat and cuts only that. Your design is not cut yet.\nThe test is two 20 mm squares, one with a triangle and one with a circle inside, away from your design. Peel it, look, then send the rest.";

/// The card of the test cut hint. What a good test cut looks like
/// depends on the backing sheet: on one, the blade must not go through it.
/// Without `values` nothing is known about the material: then the ladder
/// comes first.
pub fn test_cut_text(material: &str, backing: bool, values: bool) -> String {
    let material = super::groups::kept(material);
    let good = if backing {
        "Good: both squares peel off cleanly, triangle and circle stay, the backing shows only a light line. If it is cut through, lower the force."
    } else {
        "Good: both squares come free, triangle and circle drop out. If a corner still hangs on, raise the force a little or cut again."
    };
    if !values {
        return format!(
            "FlatCraft has no values for {material} yet. Cut a force ladder: a row of small squares that finds the force.\nOr type a force and cut the peel test. {good}"
        );
    }
    format!(
        "You have not cut {material} here yet. Cut the peel test first: it is cheaper than a ruined sheet.\nThese are starting values, not your values. {good}"
    )
}

/// [`TEST_CUT_BUTTON`] while the mat has no room for the peel test.
pub const TEST_NEW_BUTTON: &str = "Test in a new project";
/// The card of [`TEST_NEW_BUTTON`].
pub const TEST_NEW_CARD: &str = "Opens a new project with the peel test, as this mat has no free spot for it. Nothing is cut before you press Send there.\nIt has the same machine, mat and material, and the same cut settings. Load a spare piece there, then press Send. Your design stays open in its tab.";
/// Why a test button is dimmed: not even the empty mat can hold the test.
pub const MAT_TOO_SMALL: &str =
    "This mat is too small for the test, even when it is empty. Pick a larger mat.";

/// The button of a test that can go to `room`: `here` with room (and for
/// any other refusal, which the click explains), `new` when only a new
/// project has room, dimmed when no mat of this size has.
pub fn test_button<'a>(
    room: TestRoom,
    here: HintButton<'a>,
    new: HintButton<'a>,
) -> HintButton<'a> {
    match room {
        TestRoom::Here => here,
        TestRoom::NewProject => new,
        TestRoom::Nowhere => HintButton {
            why: here.why.or(Some(MAT_TOO_SMALL)),
            ..here
        },
    }
}

/// [`test_button`] of the peel test, with `card` for the one that cuts it
/// on this mat.
pub fn peel_button(room: TestRoom, card: &str) -> HintButton<'_> {
    test_button(
        room,
        HintButton {
            label: TEST_CUT_BUTTON,
            card,
            why: None,
        },
        HintButton {
            label: TEST_NEW_BUTTON,
            card: TEST_NEW_CARD,
            why: None,
        },
    )
}

/// What a click on [`peel_button`] does.
pub fn peel_action(room: TestRoom, doc_id: u64) -> Action {
    match room {
        TestRoom::NewProject => Action::TestInNewProject {
            doc_id,
            test: MatTest::Peel,
        },
        _ => Action::CutTheTest { doc_id },
    }
}

/// The notice after a test went into a new project.
pub fn in_new_project(test: &MatTest, material: &str) -> String {
    let what = match test {
        MatTest::Peel => "peel test",
        MatTest::Ladder { .. } => "force ladder",
    };
    format!("The {what} for {material} is in a new project. Load a spare piece, then press Send.")
}

/// The id that folds the test cut card of `material` to its one-line
/// hint (in `Preferences.hidden_tips`, like a hidden tip): set by the
/// card's X and by the first Send.
pub fn test_cut_fold_id(material: &str) -> String {
    format!("{TEST_CUT_TIP}.folded/{material}")
}

/// Folds the test cut card of `material` to its one-line hint.
pub fn fold_test_cut(ctx: &egui::Context, material: &str) {
    let id = test_cut_fold_id(material);
    if !super::inspector::blocks::tip_hidden(ctx, &id) {
        super::inspector::blocks::hide_tip(ctx, &id);
    }
}

/// True once a real send with `material` folded its test cut card.
pub fn test_cut_was_folded(ctx: &egui::Context, material: &str) -> bool {
    super::inspector::blocks::tip_hidden(ctx, &test_cut_fold_id(material))
}

/// The one-line hint the test cut card folds to.
pub fn test_cut_line(material: &str) -> String {
    format!("First time on {material}?")
}

/// Whether a test cut is due: the material is new to the cut log, the
/// document has something on the mat (an empty one has nothing to test
/// the cut for yet), your setting is not active ("Save as my setting"
/// promised no test cut then) and the person did not hide the tip.
pub fn test_cut_due(ctx: &egui::Context, snap: &Snapshot) -> bool {
    snap.test_cut.is_some()
        && !snap.objects.is_empty()
        && !matches!(snap.setting, SettingState::Active(_))
        && !super::inspector::blocks::tip_hidden(ctx, TEST_CUT_TIP)
}

/// The line the Job card's Material row adds to its card while a test cut
/// is due: the card itself is in the Plan panel only, so Layout stays calm.
pub const TEST_CUT_NOTE: &str = "Never cut on this computer: the Plan panel has a test cut.";

/// `card` with [`TEST_CUT_NOTE`], in place of the sentence that asks for a
/// test cut when it has that already.
pub fn with_test_cut(card: &str) -> String {
    if card.contains(NEVER_CUT_TEXT) {
        return card.replace(NEVER_CUT_TEXT, TEST_CUT_NOTE);
    }
    super::groups::with_note(card, &format!("\n\n{TEST_CUT_NOTE}"))
}

/// "Start with a test cut" in the Plan panel, for a material the cut log has never
/// seen, while the document has something on the mat. The full card shows
/// once per material; its X or the first Send folds it to one line with
/// the same button, and that line's X hides the tip for good (Settings
/// shows it again). The button is Cut the test ([`Action::CutTheTest`]);
/// when the mat has no room for a test, its button opens a new project
/// for it ([`Action::TestInNewProject`]) and says so.
pub fn test_cut_hint(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let ctx = ui.ctx().clone();
    if !test_cut_due(&ctx, snap) {
        return;
    }
    let Some(tc) = &snap.test_cut else {
        return;
    };
    let name = snap
        .material
        .as_ref()
        .map_or(snap.step().material_id.as_str(), |m| m.name.as_str());
    let fold = test_cut_fold_id(&snap.step().material_id);
    let mut button = peel_button(tc.peel, TEST_CUT_CARD);
    let material = snap.material.as_ref();
    let backing = material.is_none_or(|m| m.backing);
    let values = material.is_none_or(|m| m.source != ValueSource::NoData);
    if material.is_some_and(|m| flatcraft_engine::materials::invented_values(snap.step(), m)) {
        // The engine would refuse it: no force to cut it with.
        button.why = button.why.or(Some(flatcraft_materials::resolved::NO_DATA));
    }
    if super::inspector::blocks::tip_hidden(&ctx, &fold) {
        let text = test_cut_text(name, backing, values);
        if test_cut_folded(ui, name, &text, button, t) {
            actions.push(peel_action(tc.peel, snap.doc_id));
        }
        return;
    }
    let text = test_cut_text(name, backing, values);
    ui.add_space(metrics::SPACE_4);
    let first = match values {
        true => "the peel test",
        false => "a force ladder",
    };
    let issue = format!("You have not cut {name} yet. Cut {first} first, then the design.");
    // The force ladder finds the force itself; an export machine has no
    // force to find.
    let export = snap
        .material
        .as_ref()
        .is_some_and(|m| m.source == ValueSource::NoMachine);
    let ladder = super::materials_window::text::ladder_button(
        tc.ladder,
        export.then_some(flatcraft_engine::materials::LADDER_NEEDS_MACHINE),
    );
    let clicked = super::inspector::blocks::hint_card(
        ui,
        t,
        Some(super::inspector::blocks::Dismiss::Tip(&fold)),
        Some((TEST_CUT_TITLE, &text)),
        &issue,
        &[button, ladder],
    );
    match clicked {
        Some(0) => actions.push(peel_action(tc.peel, snap.doc_id)),
        Some(1) if !export => {
            let doc_id = snap.doc_id;
            let test = MatTest::Ladder {
                material: snap
                    .material
                    .as_ref()
                    .map_or_else(|| snap.step().material_id.clone(), |m| m.id.clone()),
                machine: None,
                narrow: false,
            };
            actions.push(match tc.ladder {
                TestRoom::NewProject => Action::TestInNewProject { doc_id, test },
                _ => Action::CutTheLadder { doc_id, test },
            });
        }
        _ => {}
    }
}

/// The folded test cut hint: one dimmed line with the button as a link
/// and an X that hides the tip for good. Returns whether the link was
/// clicked.
fn test_cut_folded(
    ui: &mut Ui,
    name: &str,
    card: &str,
    button: HintButton<'_>,
    t: &Tokens,
) -> bool {
    use super::inspector::blocks;
    ui.add_space(metrics::SPACE_4);
    let mut clicked = false;
    ui.horizontal(|ui| {
        // The short name keeps the line short in a narrow panel; the card
        // has the whole name.
        let line = test_cut_line(super::inspector::blocks::short_name(name));
        let r = ui.label(
            RichText::new(&line)
                .font(metrics::secondary())
                .color(t.text_dim),
        );
        super::groups::card(&r, TEST_CUT_TITLE, card, None, false);
        let link = ui.add_enabled(
            button.why.is_none(),
            egui::Button::new(
                RichText::new(button.label)
                    .font(metrics::secondary())
                    .color(t.layout_ink),
            )
            .frame(false),
        );
        super::settings::set_name(ui, &link, button.label);
        super::groups::card(&link, button.label, button.card, button.why, false);
        clicked = link.clicked();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if blocks::hide_tip_button(ui, t) {
                blocks::hide_tip(ui.ctx(), TEST_CUT_TIP);
            }
        });
    });
    clicked
}

/// The page of the peel test, laid out once.
static PEEL_PAGE: std::sync::LazyLock<kurbo::Vec2> =
    std::sync::LazyLock::new(flatcraft_engine::patterns::peel_page);

/// What the page of a force ladder depends on: the document and its
/// revision, the material data, the presets, the blade the ladder is for, the
/// material and the machine asked for.
type LadderKey = (
    u64,
    u64,
    u64,
    u64,
    Option<String>,
    String,
    Option<MachineId>,
);

/// The pages of the force ladders the engine would add to the active
/// document (the plain one and "Narrow it down"), laid out again only when
/// what they depend on changed: it is too much for every frame.
#[derive(Debug, Clone, Default)]
pub struct LadderPages {
    memo: [Option<(LadderKey, Option<kurbo::Vec2>)>; 2],
    /// How often a page was laid out (for tests).
    pub builds: u64,
}

impl LadderPages {
    /// The page, mm; `None` when the engine refuses the ladder for another
    /// reason than room.
    pub fn get(
        &mut self,
        s: &Session,
        material: &str,
        machine: Option<&MachineId>,
        narrow: bool,
    ) -> Option<kurbo::Vec2> {
        let doc = s.doc();
        let doc_machine = match machine {
            Some(_) => None,
            None => s.values_machine(doc.id()),
        };
        let cuts_on = machine.or(doc_machine.as_ref());
        let key = (
            doc.id(),
            doc.revision(),
            s.materials_revision(),
            s.profiles.revision(),
            cuts_on.and_then(|m| ladder_blade(s, material, m)),
            material.to_string(),
            machine.cloned(),
        );
        let memo = &mut self.memo[usize::from(narrow)];
        if let Some((k, page)) = memo
            && *k == key
        {
            return *page;
        }
        let page = ladder_page(s, material, machine, narrow).ok();
        self.builds += 1;
        *memo = Some((key, page));
        page
    }
}

/// The key of [`TestCutCache`]: the document, its revision, the plotter
/// and material the room is measured with, and the pages of the tests.
type RoomKey = (
    u64,
    u64,
    Option<PlotterProfile>,
    Option<MaterialProfile>,
    [Option<kurbo::Vec2>; 2],
);

/// Where two tests can go from the open document, measured once per
/// document revision, plotter, material and page: the search is too much
/// for every frame.
#[derive(Debug, Clone, Default)]
pub struct TestCutCache {
    memo: Option<(RoomKey, [TestRoom; 2])>,
    /// How often the room was measured (for tests).
    pub builds: u64,
}

impl TestCutCache {
    /// Where the tests on `pages` can go. Without a page, a plotter or a
    /// material the answer is [`TestRoom::Here`]: the button says why when
    /// it runs. While the shapes are still built (not `settled`) their
    /// boxes may be old, so that answer is not kept.
    pub fn rooms(
        &mut self,
        snap: &Snapshot,
        pages: [Option<kurbo::Vec2>; 2],
        settled: bool,
    ) -> [TestRoom; 2] {
        if settled
            && let Some(((d, r, p, m, pg), rooms)) = &self.memo
            && *d == snap.doc_id
            && *r == snap.doc_rev
            && *p == snap.plotter
            && *m == snap.material
            && *pg == pages
        {
            return *rooms;
        }
        let rooms = match &snap.plotter {
            Some(p) if snap.material.is_some() => {
                let taken = snap.taken_boxes();
                pages.map(|page| {
                    page.map_or(TestRoom::Here, |page| room_for(p, &snap.job, &taken, page))
                })
            }
            _ => [TestRoom::Here; 2],
        };
        if settled {
            self.builds += 1;
            self.memo = Some((
                (
                    snap.doc_id,
                    snap.doc_rev,
                    snap.plotter.clone(),
                    snap.material.clone(),
                    pages,
                ),
                rooms,
            ));
        }
        rooms
    }
}

/// Whether the Job card offers a test cut (see [`test_cut_hint`]), and
/// where each test can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestCut {
    pub peel: TestRoom,
    pub ladder: TestRoom,
}

impl TestCut {
    /// Measures both tests, the ladder on its `page`.
    pub fn of(
        snap: &Snapshot,
        ladder: Option<kurbo::Vec2>,
        cache: &mut TestCutCache,
        settled: bool,
    ) -> Self {
        let [peel, ladder] = cache.rooms(snap, [Some(*PEEL_PAGE), ladder], settled);
        Self { peel, ladder }
    }
}

/// The left-out card's heading.
pub const LEFT_OUT_TITLE: &str = "Test cut done";
/// The left-out card's button.
pub const LEFT_OUT_BUTTON: &str = "Put it back";
/// The card of that button.
pub const LEFT_OUT_BUTTON_CARD: &str =
    "Puts the test back into the job, so the next Send cuts it too.";

/// The left-out card's text for the test `name`.
pub fn left_out_text(name: &str) -> String {
    format!(
        "'{name}' was cut on its own, so Send leaves it out and cuts the rest. Put it back to cut it with the next Send."
    )
}

/// The left-out card's text for the tests `names` (at least one): the
/// spec's text for one, and for more the first name and how many more
/// ("'Peel test' and 2 more tests were cut on their own, ...").
pub fn left_out_text_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => left_out_text(one),
        [a, b] => left_out_many(&format!("'{a}' and '{b}'")),
        [first, rest @ ..] => left_out_many(&format!("'{first}' and {} more tests", rest.len())),
    }
}

/// [`left_out_text_of`] for several tests, named by `who`.
fn left_out_many(who: &str) -> String {
    format!(
        "{who} were cut on their own, so Send leaves them out and cuts the rest. Put them back to cut them with the next Send."
    )
}

/// The Plan panel's card while a test was cut on its own with Send selected
/// only (`Object::cut_alone`): Send leaves it out, and Put it back
/// (`job.put_back`) brings every such test back into the next Send. It
/// names the first of them and says how many more there are.
pub fn left_out_card(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let names: Vec<String> = snap
        .objects
        .iter()
        .filter(|o| o.cut_alone)
        .map(|o| o.name.clone())
        .collect();
    if names.is_empty() {
        return;
    }
    let text = left_out_text_of(&names);
    let button = HintButton {
        label: LEFT_OUT_BUTTON,
        card: LEFT_OUT_BUTTON_CARD,
        why: None,
    };
    ui.add_space(metrics::SPACE_4);
    let clicked = super::inspector::blocks::tone_card(
        ui,
        t,
        None,
        Some((LEFT_OUT_TITLE, &super::groups::by_sentence(&text))),
        &text,
        &[],
        None,
        super::inspector::blocks::Tone::Info,
        &[button],
    );
    if clicked == Some(0) {
        actions.push(Action::PutBack {
            doc_id: snap.doc_id,
        });
    }
}

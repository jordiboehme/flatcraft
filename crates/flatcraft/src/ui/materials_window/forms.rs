//! The small forms of Materials (spec Part 5 "Own materials"
//! and "Add a result"): New material and Edit (one form), the Delete
//! question, Link to... and Add a result. One shows at a time and
//! counts as the one dialog open.
//!
//! A form only draws and says what the person asked for ([`Submit`]);
//! Materials does it with the session's own methods and keeps the form
//! open with the engine's refusal in red when one comes back. The forms
//! check only what they need to build a request (a name, a type, the
//! answers, numbers that are numbers); ranges and the rest are the
//! engine's, so its words are the ones the person reads.

use egui::{Align, Layout, RichText, Sense, Ui, vec2};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{
    self, AddedResult, Backing, Cleared, MaterialUsers, NewMaterial, Through,
};
use flatcraft_engine::session::Session;
use flatcraft_materials::facts::{Band, CutIntent, MatTack, MaterialGroup};
use flatcraft_materials::layers::{Kind, MaterialFacts};
use flatcraft_materials::model::FactsOverride;

use super::text;
use crate::ui::dialog::{Answer, Dialog, Kind as DialogKind};
use crate::ui::groups::card;
use crate::ui::metrics;
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::tools::Setting;

/// The open form.
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    /// New material (`editing` is `None`) or Edit.
    Material(MaterialForm),
    Delete(DeleteAsk),
    Link(LinkForm),
    AddResult(ResultForm),
}

/// What the person did with the form this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submit {
    Cancel,
    /// Save, Delete, Link or Add.
    Confirm,
}

// ---------------------------------------------------------------- facts

/// The facts as the form's fields hold them.
#[derive(Debug, Clone, PartialEq)]
pub struct FactFields {
    pub cut_intent: CutIntent,
    /// The measure field is the grammage (paper and card), else the
    /// thickness.
    pub grammage: bool,
    pub measure: String,
    pub backing: bool,
    pub mat_tack: MatTack,
    pub overcut: String,
    pub cut_from_back: bool,
    /// Steady feed: the plotter's track enhancing for this material.
    pub track_enhancing: bool,
}

/// A number as a field shows it: "0.5", "80".
fn num(v: f64) -> String {
    format!("{v}")
}

fn band_text(b: Option<Band>) -> String {
    match b {
        None => String::new(),
        Some(Band::One(v)) => num(v),
        Some(Band::Range([lo, hi])) => format!("{}-{}", num(lo), num(hi)),
    }
}

/// "80" or "70-90"; empty is `Some(None)`; anything else `None`.
fn parse_band(s: &str) -> Option<Option<Band>> {
    let s = s.trim();
    if s.is_empty() {
        return Some(None);
    }
    let n = |x: &str| x.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    match s.split_once('-') {
        None => Some(Some(Band::One(n(s)?))),
        Some((lo, hi)) => Some(Some(Band::Range([n(lo)?, n(hi)?]))),
    }
}

impl FactFields {
    fn of(f: &MaterialFacts, group: MaterialGroup) -> Self {
        let grammage = group == MaterialGroup::PaperAndCard;
        FactFields {
            cut_intent: f.cut_intent,
            grammage,
            measure: band_text(if grammage {
                f.grammage_gsm
            } else {
                f.thickness_um
            }),
            backing: f.backing,
            mat_tack: f.mat_tack,
            overcut: num(f.overcut_mm),
            cut_from_back: f.cut_from_back,
            track_enhancing: f.track_enhancing,
        }
    }

    /// The fields the person did not change follow `new` (another type
    /// was picked); `old` is what they showed before.
    fn follow(&mut self, old: &FactFields, new: &FactFields) {
        if self.cut_intent == old.cut_intent {
            self.cut_intent = new.cut_intent;
        }
        if self.grammage != new.grammage || self.measure.trim() == old.measure.trim() {
            self.grammage = new.grammage;
            self.measure = new.measure.clone();
        }
        if self.backing == old.backing {
            self.backing = new.backing;
        }
        if self.mat_tack == old.mat_tack {
            self.mat_tack = new.mat_tack;
        }
        if self.overcut.trim() == old.overcut.trim() {
            self.overcut = new.overcut.clone();
        }
        if self.cut_from_back == old.cut_from_back {
            self.cut_from_back = new.cut_from_back;
        }
        if self.track_enhancing == old.track_enhancing {
            self.track_enhancing = new.track_enhancing;
        }
    }
}

// ---------------------------------------------------------------- New / Edit

/// The New material and Edit form.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialForm {
    /// The own material being edited; `None`: a new one.
    pub editing: Option<String>,
    /// Editing a new kind (an own type): its type is itself.
    pub own_type: bool,
    pub name: String,
    pub brand: String,
    pub type_id: Option<String>,
    pub new_kind: bool,
    /// The fields now and what they showed when they were filled; `None`
    /// until a type is picked.
    pub facts: Option<(FactFields, FactFields)>,
    /// The type the facts were filled from.
    filled_for: Option<String>,
    /// The facts of the material's own file (an edited product): they
    /// stay unless the person changes them.
    base: FactsOverride,
    pub error: Option<String>,
}

impl MaterialForm {
    /// "New material...": empty, no type yet.
    pub fn new_material() -> Self {
        MaterialForm {
            editing: None,
            own_type: false,
            name: String::new(),
            brand: String::new(),
            type_id: None,
            new_kind: false,
            facts: None,
            filled_for: None,
            base: FactsOverride::default(),
            error: None,
        }
    }

    /// "Edit..." of the own material `id`, filled from its file.
    pub fn edit(s: &Session, id: &str) -> Option<Self> {
        let data = &s.materials.data;
        let m = data.material_ref(id).filter(|m| m.own)?;
        let own_type = m.kind == Kind::Type;
        let base = data
            .own
            .products
            .get(id)
            .map(|p| p.facts.clone())
            .unwrap_or_default();
        let shown = FactFields::of(&m.facts, m.group);
        Some(MaterialForm {
            editing: Some(id.to_string()),
            own_type,
            name: m.name.clone(),
            brand: m.brand.clone().unwrap_or_default(),
            type_id: Some(m.type_id.clone()),
            new_kind: own_type,
            facts: Some((shown.clone(), shown)),
            filled_for: Some(m.type_id),
            base,
            error: None,
        })
    }

    /// Fills the facts from the type picked, when it changed: the facts of
    /// the type with the file's own over them. Fields the person changed
    /// stay as they are.
    pub fn refill(&mut self, s: &Session) {
        if self.type_id == self.filled_for {
            return;
        }
        let Some(t) = self
            .type_id
            .as_deref()
            .and_then(|id| s.materials.data.material_ref(id))
        else {
            return;
        };
        let mut f = t.facts.clone();
        f.overlay(&self.base);
        let new = FactFields::of(&f, t.group);
        self.facts = Some(match self.facts.take() {
            None => (new.clone(), new),
            Some((mut now, old)) => {
                now.follow(&old, &new);
                (now, new)
            }
        });
        self.filled_for = self.type_id.clone();
    }

    /// Why Save cannot run yet (the engine's words).
    fn blocked(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            Some(materials::NEEDS_A_NAME)
        } else if self.type_id.is_none() {
            Some(materials::PICK_A_TYPE)
        } else {
            None
        }
    }

    /// The facts the person set: the file's own, with every field the
    /// person changed over them. Untouched fields keep following the type.
    fn changes(&self) -> Result<FactsOverride, String> {
        let mut o = self.base.clone();
        let Some((now, shown)) = &self.facts else {
            return Ok(o);
        };
        if now.cut_intent != shown.cut_intent {
            o.cut_intent = Some(now.cut_intent);
        }
        if now.measure.trim() != shown.measure.trim() {
            let what = if now.grammage {
                "grammage"
            } else {
                "thickness"
            };
            let b = parse_band(&now.measure).ok_or_else(|| text::band_format(what))?;
            if now.grammage {
                o.grammage_gsm = b;
            } else {
                o.thickness_um = b;
            }
        }
        if now.backing != shown.backing {
            o.backing = Some(now.backing);
        }
        if now.mat_tack != shown.mat_tack {
            o.mat_tack = Some(now.mat_tack);
        }
        if now.overcut.trim() != shown.overcut.trim() {
            let v = now
                .overcut
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| text::decimal("overcut", "0.5"))?;
            o.overcut_mm = Some(v);
        }
        if now.cut_from_back != shown.cut_from_back {
            o.cut_from_back = Some(now.cut_from_back);
        }
        if now.track_enhancing != shown.track_enhancing {
            o.track_enhancing = Some(now.track_enhancing);
        }
        Ok(o)
    }

    /// What the engine gets.
    pub fn request(&self) -> Result<NewMaterial, String> {
        let brand = self.brand.trim();
        Ok(NewMaterial {
            name: self.name.clone(),
            brand: (!self.new_kind && !brand.is_empty()).then(|| brand.to_string()),
            type_id: self.type_id.clone().unwrap_or_default(),
            facts: self.changes()?,
            new_kind: self.new_kind,
            cleared: self.cleared(),
        })
    }

    /// The thickness or grammage the person emptied (a new kind then has
    /// none; a product goes back to its type's).
    fn cleared(&self) -> Cleared {
        let Some((now, shown)) = &self.facts else {
            return Cleared::default();
        };
        let emptied = now.measure.trim().is_empty() && !shown.measure.trim().is_empty();
        Cleared {
            thickness: emptied && !now.grammage,
            grammage: emptied && now.grammage,
        }
    }
}

// ---------------------------------------------------------------- Delete, Link

/// The question before an own material is deleted.
#[derive(Debug, Clone, PartialEq)]
pub struct DeleteAsk {
    pub id: String,
    pub name: String,
    pub users: MaterialUsers,
    pub error: Option<String>,
}

impl DeleteAsk {
    pub fn new(s: &Session, id: &str) -> Option<Self> {
        let m = s.materials.data.material_ref(id).filter(|m| m.own)?;
        Some(DeleteAsk {
            id: id.to_string(),
            name: m.display_name(),
            users: s.material_users(id),
            error: None,
        })
    }
}

/// Link to...: the built-in product an own product is the same roll as.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkForm {
    pub own: String,
    /// Built-in products of its type: id and name, the offer first.
    pub targets: Vec<(String, String)>,
    pub pick: Option<String>,
    pub error: Option<String>,
}

/// The built-in products an own product can link to: those of its type,
/// the one [`flatcraft_materials::Materials::link_offer`] finds first.
pub fn link_targets(s: &Session, own: &str) -> Vec<(String, String)> {
    let data = &s.materials.data;
    let Some(m) = data
        .material_ref(own)
        .filter(|m| m.own && m.kind == Kind::Product)
    else {
        return Vec::new();
    };
    let offer = link_offer(s, own).map(|(id, _)| id);
    let mut out: Vec<(String, String)> = data
        .products()
        .into_iter()
        .filter(|p| !p.own && p.type_id == m.type_id)
        .map(|p| (p.id.clone(), p.display_name()))
        .collect();
    out.sort_by(|a, b| {
        (Some(&b.0) == offer.as_ref())
            .cmp(&(Some(&a.0) == offer.as_ref()))
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    out
}

/// The built-in product that matches the own product `own` (brand, name
/// and region), when it is of the same type: id and name.
pub fn link_offer(s: &Session, own: &str) -> Option<(String, String)> {
    let data = &s.materials.data;
    let m = data.material_ref(own)?;
    let id = data.link_offer(own)?;
    let p = data.material_ref(&id).filter(|p| p.type_id == m.type_id)?;
    Some((id, p.display_name()))
}

impl LinkForm {
    pub fn new(s: &Session, own: &str) -> Self {
        let targets = link_targets(s, own);
        let pick = link_offer(s, own).map(|(id, _)| id);
        LinkForm {
            own: own.to_string(),
            targets,
            pick,
            error: None,
        }
    }
}

// ---------------------------------------------------------------- Add a result

/// One of the person's machines FlatCraft drives, for Add a result.
#[derive(Debug, Clone, PartialEq)]
pub struct Driven {
    pub id: MachineId,
    pub name: String,
    /// The blades a result of the form's material can be of.
    blades: Vec<BladeChoice>,
    /// The one the numbers of the material are for.
    shown: Option<String>,
}

/// A blade of a [`Driven`] machine.
#[derive(Debug, Clone, PartialEq)]
struct BladeChoice {
    id: String,
    name: String,
    /// Why the blade depth field is dimmed: the blade has no cap to turn.
    depth_why: Option<String>,
    /// What its suggestion fills in: blade depth, speed, force and passes.
    values: [String; 4],
}

impl Driven {
    /// With what a result of the material `id` needs.
    fn for_material(mut self, s: &Session, id: &str) -> Self {
        self.shown = materials::blade_shown(s, id, &self.id).map(|b| b.id);
        self.blades = materials::result_blades(s, id, &self.id)
            .into_iter()
            .map(|b| BladeChoice {
                depth_why: b.without_cap.then(|| text::depth_auto(&b.name)),
                values: b.suggestion.map_or_else(Default::default, |sg| {
                    [
                        sg.blade_depth.map(|d| d.to_string()).unwrap_or_default(),
                        sg.speed.to_string(),
                        sg.force.to_string(),
                        sg.passes.to_string(),
                    ]
                }),
                id: b.id,
                name: b.name,
            })
            .collect();
        self
    }
}

/// The person's machines whose plotter FlatCraft has force numbers for
/// (a material machine with its mapping), without test machines unless
/// developer mode is on.
pub fn driven_machines(s: &Session) -> Vec<Driven> {
    let developer = s.prefs.developer;
    s.machines
        .list
        .iter()
        .filter(|m| {
            developer
                || s.profiles
                    .plotter(&m.profile_id)
                    .ok()
                    .map(|p| flatcraft_engine::machines::kind(&p))
                    != Some(flatcraft_engine::machines::MachineKind::Test)
        })
        .filter(|m| {
            materials::material_machine_of(&s.profiles, &m.profile_id)
                .is_some_and(|model| s.materials.data.machine(&model).is_some())
        })
        .map(|m| Driven {
            id: m.id.clone(),
            name: m.name.clone(),
            blades: Vec::new(),
            shown: None,
        })
        .collect()
}

/// The Add a result form.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultForm {
    pub material: String,
    pub material_name: String,
    /// The material is cut all the way through: the second question asks
    /// about the mat.
    pub through_cut: bool,
    pub machines: Vec<Driven>,
    pub machine: Option<MachineId>,
    /// The blade it was cut with, by id.
    pub blade: Option<String>,
    pub depth: String,
    pub speed: String,
    pub force: String,
    pub passes: String,
    pub through: Option<Through>,
    pub backing: Option<Backing>,
    pub month: String,
    pub also: bool,
    pub error: Option<String>,
}

impl ResultForm {
    /// The form for the material `id`, on the window's `machine` when
    /// FlatCraft drives it, else on the first machine it drives. The
    /// machine's suggestion fills in the values, again when another
    /// machine is picked.
    pub fn new(s: &Session, id: &str, machine: Option<&MachineId>) -> Option<Self> {
        let m = s.materials.data.material_ref(id)?;
        let machines: Vec<Driven> = (driven_machines(s).into_iter())
            .map(|d| d.for_material(s, id))
            .collect();
        let here = machine.filter(|w| machines.iter().any(|d| &d.id == *w));
        let pick = here.or_else(|| machines.first().map(|d| &d.id))?.clone();
        let mut form = ResultForm {
            material: id.to_string(),
            material_name: m.display_name(),
            through_cut: m.facts.cut_intent == CutIntent::Through,
            machines,
            machine: None,
            blade: None,
            depth: String::new(),
            speed: String::new(),
            force: String::new(),
            passes: String::new(),
            through: None,
            backing: None,
            month: flatcraft_engine::cutlog::now()
                .get(..7)
                .unwrap_or_default()
                .to_string(),
            also: false,
            error: None,
        };
        form.pick(pick);
        Some(form)
    }

    /// Cuts on `machine`, with the blade the material's numbers are for: the
    /// values become its suggestion's.
    pub fn pick(&mut self, machine: MachineId) {
        self.machine = Some(machine);
        let driven = self.driven();
        self.blade = driven.and_then(|d| d.shown.clone());
        if let Some(blade) = self.choice() {
            [self.depth, self.speed, self.force, self.passes] = blade.values.clone();
        }
    }

    /// Cuts with `blade`: the values the person did not type follow it.
    fn pick_blade(&mut self, blade: String) {
        let before = self.choice().map(|b| b.values.clone());
        self.blade = Some(blade);
        let now = self.choice().map(|b| b.values.clone());
        let (Some(before), Some(now)) = (before, now) else {
            return;
        };
        let fields = [
            &mut self.depth,
            &mut self.speed,
            &mut self.force,
            &mut self.passes,
        ];
        for ((field, was), new) in fields.into_iter().zip(before).zip(now) {
            if *field == was {
                *field = new;
            }
        }
    }

    /// The blade picked now.
    fn choice(&self) -> Option<&BladeChoice> {
        let blades = &self.driven()?.blades;
        blades.iter().find(|b| Some(&b.id) == self.blade.as_ref())
    }

    fn driven(&self) -> Option<&Driven> {
        let id = self.machine.as_ref()?;
        self.machines.iter().find(|d| &d.id == id)
    }

    /// Why Add cannot run yet: the two questions are not answered.
    fn blocked(&self) -> Option<&'static str> {
        match (self.through, self.backing) {
            (None, _) => Some(text::ANSWER_FIRST),
            (Some(Through::No), _) => None,
            (Some(_), None) => Some(text::ANSWER_FIRST),
            _ => None,
        }
    }

    /// What the engine gets. Numbers that are no numbers are refused
    /// here; whether they fit the machine is the engine's call.
    pub fn request(&self) -> Result<AddedResult, String> {
        let whole = |v: &str, what: &str, example: &str| {
            v.trim()
                .parse::<u32>()
                .map_err(|_| text::whole_number(what, example))
        };
        // A number too big for the machine's numbers still goes to the
        // engine, so its range message is the one shown.
        let small = |v: u32| u8::try_from(v).unwrap_or(u8::MAX);
        let depth_off = self.choice().is_none_or(|b| b.depth_why.is_some());
        let blade_depth = if depth_off || self.depth.trim().is_empty() {
            None
        } else {
            Some(small(whole(&self.depth, "blade depth", "2")?))
        };
        let through = self.through.ok_or(text::ANSWER_FIRST)?;
        Ok(AddedResult {
            material: self.material.clone(),
            machine: self.machine.clone().ok_or(text::ADD_NO_MACHINE)?,
            blade: self.blade.clone(),
            blade_depth,
            speed: small(whole(&self.speed, "speed", "5")?),
            force: small(whole(&self.force, "force", "10")?),
            passes: whole(&self.passes, "number of passes", "1")?,
            through,
            backing: if through == Through::No {
                None
            } else {
                self.backing
            },
            month: self.month.trim().to_string(),
            also_my_setting: self.also,
        })
    }
}

// ---------------------------------------------------------------- drawing

/// A row: the label in a `LABEL_MAX` column (only painted, so the
/// control is the one node with the name) and the control in the rest.
fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (slot, _) =
            ui.allocate_exact_size(vec2(metrics::LABEL_MAX, metrics::CONTROL), Sense::hover());
        let color = ui.visuals().text_color();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let galley = ui.painter().layout_no_wrap(label.to_string(), font, color);
        let at = egui::pos2(slot.left(), slot.center().y - galley.size().y / 2.0);
        ui.painter().with_clip_rect(slot).galley(at, galley, color);
        add(ui)
    })
    .inner
}

/// A one-line text field named `name`, dimmed with `why`.
fn text_field(
    ui: &mut Ui,
    name: &str,
    hint: &str,
    value: &mut String,
    why: Option<&str>,
) -> egui::Response {
    row(ui, name, |ui| {
        let r = ui.add_enabled(
            why.is_none(),
            egui::TextEdit::singleline(value).desired_width(ui.available_width()),
        );
        set_name(ui, &r, name);
        card(&r, name, hint, why, false);
        r
    })
}

/// A combo named `name` showing `shown`; its accessible value is what it
/// shows. `items` draws the list.
fn combo(
    ui: &mut Ui,
    name: &str,
    hint: &str,
    shown: &str,
    why: Option<&str>,
    items: impl FnOnce(&mut Ui),
) {
    row(ui, name, |ui| {
        let w = ui.available_width();
        let inner = ui.add_enabled_ui(why.is_none(), |ui| {
            egui::ComboBox::from_id_salt(("flatcraft-materials-form", name))
                .selected_text(shown)
                .width(w)
                .truncate()
                .show_ui(ui, items)
                .response
        });
        let r = inner.inner;
        ui.ctx().accesskit_node_builder(r.id, |node| {
            node.clear_labelled_by();
            node.set_label(name);
            node.set_value(shown);
        });
        card(&r, name, hint, why, false);
    });
}

/// A tick box with its card, dimmed with `why`.
fn tick(ui: &mut Ui, label: &str, hint: &str, value: &mut bool, why: Option<&str>) {
    let r = ui.add_enabled(why.is_none(), egui::Checkbox::new(value, label));
    card(&r, label, hint, why, false);
}

/// The form's window: its title, the fields, the refusal in red, and
/// Cancel and the primary action (dimmed with `blocked`) at the bottom
/// right. Escape cancels while it is the top dialog and no list is open.
fn form_modal(
    ctx: &egui::Context,
    id: &'static str,
    title: &str,
    primary: (&str, &str),
    t: &Tokens,
    fields: impl FnOnce(&mut Ui) -> (Option<String>, Option<String>),
) -> Option<Submit> {
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.ribbon_radius * 3)
        .inner_margin(egui::Margin::same(metrics::WINDOW_PAD as i8));
    let mut out = None;
    // A list open when the frame began takes Escape for itself.
    let list_open = egui::Popup::is_any_open(ctx);
    let modal = egui::Modal::new(egui::Id::unique(("flatcraft-materials-form", id)))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(metrics::SMALL_DIALOG_W);
            ui.label(RichText::new(title).font(metrics::title()).color(t.text));
            ui.add_space(metrics::SPACE_8);
            let (error, blocked) = fields(ui);
            if let Some(e) = &error {
                ui.add_space(metrics::SPACE_4);
                ui.add(egui::Label::new(RichText::new(e).color(t.danger)).wrap());
            }
            ui.add_space(metrics::SPACE_12);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // Right to left: the primary action is last.
                let (fill, ink) = t.prepare_button();
                let b = egui::Button::new(RichText::new(primary.0).color(ink).strong()).fill(fill);
                let r = ui.add_enabled(blocked.is_none(), b);
                card(&r, primary.0, primary.1, blocked.as_deref(), false);
                if r.clicked() {
                    out = Some(Submit::Confirm);
                }
                let c = ui.button(text::FORM_CANCEL);
                card(&c, text::FORM_CANCEL, text::FORM_CANCEL_HINT, None, false);
                if c.clicked() {
                    out = Some(Submit::Cancel);
                }
            });
        });
    if out.is_none()
        && modal.is_top_modal
        && !list_open
        && !egui::Popup::is_any_open(ctx)
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        out = Some(Submit::Cancel);
    }
    out
}

/// Draws the form; `types` are the types for the type combo (id, name).
/// `steady_why` dims the Steady feed switch: why the window's machine
/// never asks for it ([`materials::steady_feed_why`]).
pub fn show(
    ctx: &egui::Context,
    form: &mut Form,
    types: &[(String, String)],
    steady_why: Option<&str>,
    t: &Tokens,
) -> Option<Submit> {
    match form {
        Form::Material(f) => material_form(ctx, f, types, steady_why, t),
        Form::Delete(d) => delete_question(ctx, d, t),
        Form::Link(f) => link_form(ctx, f, t),
        Form::AddResult(f) => result_form(ctx, f, t),
    }
}

fn material_form(
    ctx: &egui::Context,
    f: &mut MaterialForm,
    types: &[(String, String)],
    steady_why: Option<&str>,
    t: &Tokens,
) -> Option<Submit> {
    let title = if f.editing.is_some() {
        text::EDIT_TITLE
    } else {
        text::NEW_TITLE
    };
    form_modal(
        ctx,
        "material",
        title,
        (text::FORM_SAVE, text::FORM_SAVE_HINT),
        t,
        |ui| {
            text_field(ui, text::FORM_NAME, text::FORM_NAME_HINT, &mut f.name, None);
            let brand_why = f.new_kind.then_some(text::FORM_BRAND_NEW_KIND);
            text_field(
                ui,
                text::FORM_BRAND,
                text::FORM_BRAND_HINT,
                &mut f.brand,
                brand_why,
            );
            // Next to the brand it dims.
            let kind_why = f.editing.is_some().then_some(materials::KIND_STAYS);
            tick(
                ui,
                text::FORM_NEW_KIND,
                text::FORM_NEW_KIND_HINT,
                &mut f.new_kind,
                kind_why,
            );
            let shown = f
                .type_id
                .as_ref()
                .and_then(|id| types.iter().find(|(t, _)| t == id))
                .map_or(text::FORM_TYPE_PICK, |(_, n)| n.as_str())
                .to_string();
            let type_hint = if f.editing.is_some() && !f.own_type {
                format!("{}\n{}", text::FORM_TYPE_EDIT_HINT, materials::PICK_A_TYPE)
            } else {
                materials::PICK_A_TYPE.to_string()
            };
            let type_why = f.own_type.then_some(text::FORM_TYPE_OWN_WHY);
            let mut picked = f.type_id.clone();
            combo(ui, text::FORM_TYPE, &type_hint, &shown, type_why, |ui| {
                for (id, name) in types {
                    // A new kind is never the type of another material here.
                    if f.editing.as_ref() == Some(id) {
                        continue;
                    }
                    let on = picked.as_ref() == Some(id);
                    if ui.selectable_label(on, name).clicked() {
                        picked = Some(id.clone());
                    }
                }
            });
            if picked != f.type_id {
                f.type_id = picked;
                ui.ctx().request_repaint();
            }
            if let Some((now, _)) = f.facts.as_mut() {
                facts_fields(ui, now, steady_why);
            }
            (f.error.clone(), f.blocked().map(str::to_string))
        },
    )
}

/// The facts of the form, prefilled from the type. Steady feed is dimmed
/// with `steady_why` and still shows the material's value.
fn facts_fields(ui: &mut Ui, now: &mut FactFields, steady_why: Option<&str>) {
    let cut = match now.cut_intent {
        CutIntent::Kiss => text::KISS,
        CutIntent::Through => text::THROUGH,
    };
    combo(ui, text::FORM_CUT, text::FACT_CUT_HINT, cut, None, |ui| {
        for (c, name) in [
            (CutIntent::Kiss, text::KISS),
            (CutIntent::Through, text::THROUGH),
        ] {
            ui.selectable_value(&mut now.cut_intent, c, name);
        }
    });
    let (name, hint) = if now.grammage {
        (text::FORM_GRAMMAGE, text::FACT_GRAMMAGE_HINT)
    } else {
        (text::FORM_THICKNESS, text::THICKNESS_COL_HINT)
    };
    let hint = crate::ui::groups::with_more(hint, text::FORM_MEASURE_HINT);
    text_field(ui, name, &hint, &mut now.measure, None);
    tick(
        ui,
        text::FORM_BACKING,
        text::FORM_BACKING_HINT,
        &mut now.backing,
        None,
    );
    combo(
        ui,
        text::FORM_MAT_TACK,
        text::FORM_MAT_TACK_HINT,
        now.mat_tack.label(),
        None,
        |ui| {
            for m in MatTack::ALL {
                ui.selectable_value(&mut now.mat_tack, m, m.label());
            }
        },
    );
    text_field(
        ui,
        text::FORM_OVERCUT,
        text::FACT_OVERCUT_HINT,
        &mut now.overcut,
        None,
    );
    tick(
        ui,
        text::FORM_FROM_BACK,
        text::FACT_FROM_BACK_HINT,
        &mut now.cut_from_back,
        None,
    );
    let steady_hint = format!(
        "{} {}",
        Setting::TrackEnhancing.card(),
        text::FORM_STEADY_HINT
    );
    tick(
        ui,
        text::FORM_STEADY,
        &steady_hint,
        &mut now.track_enhancing,
        steady_why,
    );
}

/// The delete question, in the house dialog: Enter and Escape keep the
/// material, only a click deletes it.
fn delete_question(ctx: &egui::Context, d: &mut DeleteAsk, t: &Tokens) -> Option<Submit> {
    let mut dialog = Dialog::new(
        "flatcraft-materials-delete",
        DialogKind::Warning,
        text::delete_title(&d.name),
    )
    .body(text::delete_body(&d.users.fallback));
    if let Some(users) = text::delete_users(d.users.projects_open, d.users.records) {
        dialog = dialog.body(users);
    }
    let error = d.error.clone();
    let answer = dialog
        .safe_default()
        .primary(text::DELETE_CONFIRM)
        .primary_hint(text::DELETE_CONFIRM_HINT)
        .cancel(text::KEEP)
        .cancel_hint(text::KEEP_HINT)
        .show(ctx, t, |ui| {
            if let Some(e) = &error {
                ui.add_space(metrics::SPACE_4);
                ui.add(egui::Label::new(RichText::new(e).color(t.danger)).wrap());
            }
        })?;
    Some(match answer {
        Answer::Primary => Submit::Confirm,
        _ => Submit::Cancel,
    })
}

fn link_form(ctx: &egui::Context, f: &mut LinkForm, t: &Tokens) -> Option<Submit> {
    form_modal(
        ctx,
        "link",
        text::LINK_TITLE,
        (text::LINK_CONFIRM, text::LINK_CONFIRM_HINT),
        t,
        |ui| {
            ui.add(egui::Label::new(RichText::new(text::LINK_BODY).color(t.text_dim)).wrap());
            ui.add_space(metrics::SPACE_4);
            let shown = f
                .pick
                .as_ref()
                .and_then(|id| f.targets.iter().find(|(t, _)| t == id))
                .map_or(text::LINK_PICK, |(_, n)| n.as_str())
                .to_string();
            let mut picked = f.pick.clone();
            combo(
                ui,
                text::LINK_FIELD,
                text::LINK_FIELD_HINT,
                &shown,
                None,
                |ui| {
                    for (id, name) in &f.targets {
                        let on = picked.as_ref() == Some(id);
                        if ui.selectable_label(on, name).clicked() {
                            picked = Some(id.clone());
                        }
                    }
                },
            );
            f.pick = picked;
            let blocked = f.pick.is_none().then(|| text::LINK_PICK_FIRST.to_string());
            (f.error.clone(), blocked)
        },
    )
}

/// A row of radio buttons for one question.
fn answers<T: Copy + PartialEq>(
    ui: &mut Ui,
    value: &mut Option<T>,
    choices: &[(T, &str)],
    title: &str,
    hint: &str,
    why: Option<&str>,
) {
    ui.horizontal_wrapped(|ui| {
        for (v, label) in choices {
            let on = *value == Some(*v);
            let r = ui.add_enabled(why.is_none(), egui::RadioButton::new(on, *label));
            card(&r, title, hint, why, false);
            if r.clicked() {
                *value = Some(*v);
            }
        }
    });
}

fn result_form(ctx: &egui::Context, f: &mut ResultForm, t: &Tokens) -> Option<Submit> {
    form_modal(
        ctx,
        "add-result",
        text::ADD_TITLE,
        (text::ADD_CONFIRM, text::ADD_CONFIRM_HINT),
        t,
        |ui| {
            row(ui, text::ADD_MATERIAL, |ui| {
                let r = ui.add(
                    egui::Label::new(RichText::new(&f.material_name).color(t.text))
                        .truncate()
                        .selectable(false),
                );
                card(&r, text::ADD_MATERIAL, text::ADD_MATERIAL_HINT, None, false);
            });
            let shown = f.driven().map_or_else(String::new, |d| d.name.clone());
            let mut picked = f.machine.clone();
            combo(
                ui,
                text::ADD_MACHINE,
                text::ADD_MACHINE_HINT,
                &shown,
                None,
                |ui| {
                    for d in &f.machines {
                        let on = picked.as_ref() == Some(&d.id);
                        if ui.selectable_label(on, &d.name).clicked() {
                            picked = Some(d.id.clone());
                        }
                    }
                },
            );
            if let Some(m) = picked.filter(|m| f.machine.as_ref() != Some(m)) {
                f.pick(m);
            }
            let blades = f.driven().map_or(&[][..], |d| &d.blades);
            if blades.len() > 1 {
                let mut picked = None;
                let shown = f.choice().map_or("", |b| &b.name);
                combo(
                    ui,
                    text::ADD_BLADE,
                    text::ADD_BLADE_HINT,
                    shown,
                    None,
                    |ui| {
                        for b in blades {
                            let on = f.blade.as_ref() == Some(&b.id);
                            if ui.selectable_label(on, &b.name).clicked() && !on {
                                picked = Some(b.id.clone());
                            }
                        }
                    },
                );
                if let Some(blade) = picked {
                    f.pick_blade(blade);
                }
            }
            let depth_why = f.choice().and_then(|b| b.depth_why.clone());
            text_field(
                ui,
                text::ADD_DEPTH,
                text::ADD_DEPTH_HINT,
                &mut f.depth,
                depth_why.as_deref(),
            );
            text_field(
                ui,
                text::ADD_SPEED,
                text::ADD_SPEED_HINT,
                &mut f.speed,
                None,
            );
            text_field(
                ui,
                text::ADD_FORCE,
                text::ADD_FORCE_HINT,
                &mut f.force,
                None,
            );
            text_field(
                ui,
                text::ADD_PASSES,
                text::ADD_PASSES_HINT,
                &mut f.passes,
                None,
            );
            ui.add_space(metrics::SPACE_4);
            let q = ui.label(text::THROUGH_Q);
            card(&q, text::THROUGH_Q, text::THROUGH_Q_HINT, None, false);
            answers(
                ui,
                &mut f.through,
                &[
                    (Through::Yes, text::THROUGH_YES),
                    (Through::Places, text::THROUGH_PLACES),
                    (Through::No, text::THROUGH_NO),
                ],
                text::THROUGH_Q,
                text::THROUGH_Q_HINT,
                None,
            );
            let second = if f.through_cut {
                text::MAT_Q
            } else {
                text::BACKING_Q
            };
            let backing_why = (f.through == Some(Through::No)).then_some(text::BACKING_NOT_ASKED);
            let q = ui.add_enabled(backing_why.is_none(), egui::Label::new(second));
            let second_hint = if f.through_cut {
                text::MAT_Q_HINT
            } else {
                text::BACKING_Q_HINT
            };
            card(&q, second, second_hint, backing_why, false);
            answers(
                ui,
                &mut f.backing,
                &[
                    (Backing::No, text::BACKING_NO),
                    (Backing::Yes, text::BACKING_YES),
                ],
                second,
                second_hint,
                backing_why,
            );
            ui.add_space(metrics::SPACE_4);
            text_field(
                ui,
                text::ADD_MONTH,
                text::ADD_MONTH_HINT,
                &mut f.month,
                None,
            );
            tick(
                ui,
                text::ALSO_SETTING,
                text::ALSO_SETTING_HINT,
                &mut f.also,
                None,
            );
            (f.error.clone(), f.blocked().map(str::to_string))
        },
    )
}

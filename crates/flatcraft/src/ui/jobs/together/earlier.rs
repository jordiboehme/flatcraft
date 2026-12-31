//! "Place next to earlier cuts" for the ticked designs: the box is the one of
//! Layout ([`crate::ui::earlier::box_ui`]), about the sheets the designs are
//! cut from. The packing reads what is ticked there
//! ([`super::packing::Earlier`]); what is set is read in every frame.

use std::sync::Arc;

use flatcraft_device::Media;
use flatcraft_engine::CommandError;
use flatcraft_engine::cut_list::Entry;
use flatcraft_engine::cut_list::sheet::Sheet;
use flatcraft_engine::earlier::{self as engine, SheetKey};
use flatcraft_engine::prefs::resolved_mat_colour;
use flatcraft_engine::session::Session;

use super::packing::Packed;
use super::{NO_ROOM_EACH, NO_ROOM_NEXT, NOTHING_FITS, PACKING, Row, Together, no_room_on};
use crate::ui::earlier::{Ask, Place, SheetView};
use crate::ui::jobs::JobsState;
use crate::ui::{FlatCraftApp, Workspace, lock};

/// The name of the list of sheets.
pub const SHEET: &str = "Sheet";
pub const SHEET_CARD: &str = "The ticked designs are cut from more than one sheet. Pick the one you want to look at here.\nEach sheet has its own ticked jobs. The pieces keep clear of the earlier cuts of all of them.";

/// What the box shows.
pub(super) enum EarlierBox {
    /// There is no sheet to ask about.
    Dimmed { on: bool, why: String },
    Of {
        view: Box<SheetView>,
        place: Box<Place>,
        /// With `place`, all sheets of the designs.
        all: Vec<Place>,
        /// Why nothing of it can be changed now.
        why: Option<String>,
    },
}

impl Together {
    /// Nothing of the sheet shown fits next to the earlier cuts, and
    /// something would without them.
    pub(super) fn no_room_next(&self) -> bool {
        let earlier = self.shown.as_ref().and_then(|p| p.earlier.as_ref());
        let none = |sheet: &Sheet| sheet.placed.is_empty() && !sheet.left.is_empty();
        earlier.is_some_and(|e| !e.on_sheet.boxes.is_empty())
            && self.made().is_some_and(|m| none(&m.sheet))
    }

    /// What to say then. "New sheet" empties only the sheet of the box.
    pub(super) fn no_room_text(&self) -> Option<String> {
        let earlier = self.shown.as_ref()?.earlier.as_ref()?;
        if !self.no_room_next() {
            return None;
        }
        let (places, taken) = (&earlier.places, &earlier.on_sheet.taken);
        if places.len() < 2 {
            return Some(NO_ROOM_NEXT.into());
        }
        let name = |key: &SheetKey| {
            let mut own = places.iter().filter(|(p, _)| p.key == *key);
            own.next().map(|(p, _)| p.sheet())
        };
        let only = match taken.as_slice() {
            [one] => name(one),
            _ => None,
        };
        Some(only.map_or_else(|| NO_ROOM_EACH.into(), |sheet| no_room_on(&sheet)))
    }

    /// The first sheet of the designs with its mat. All lie on the same one.
    pub(super) fn first_mat(&self) -> Option<&(Place, Media)> {
        self.shown.as_ref()?.earlier.as_ref()?.places.first()
    }

    /// The place of a ticked job was not known when the sheet was packed.
    fn lacks_a_job(&self) -> bool {
        let earlier = self.shown.as_ref().and_then(|p| p.earlier.as_ref());
        earlier.is_some_and(|e| !e.on_sheet.missing.is_empty())
    }

    /// The designs of the sheet shown are those that are ticked now, however
    /// many of each.
    fn same_designs(&self) -> bool {
        let rows =
            |wants: &[super::Want]| -> Vec<Row> { wants.iter().map(|w| w.row.clone()).collect() };
        let (key, shown) = (self.key.as_ref(), self.shown.as_ref());
        key.zip(shown)
            .is_some_and(|(key, shown)| rows(&key.wants) == rows(&shown.wants))
    }
}

/// The first ticked design.
fn first(st: &JobsState) -> Option<&Entry> {
    match st.cut.ticks.ticked().first()? {
        Row::Entry(id) => st.cut.entries().iter().find(|e| e.id == *id),
        Row::Recent(id) => st.kept.designs.get(id)?.as_ref().ok().map(|e| &**e),
    }
}

impl FlatCraftApp {
    /// The person is back in the window: the outline of a ticked job may be
    /// there now.
    pub(super) fn earlier_again(&mut self, ctx: &egui::Context) {
        let back = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(true));
        if ctx.input(|i| i.raw.events.iter().any(back)) && self.ui.jobs.together.lacks_a_job() {
            let now = (self.clock)();
            self.ui.jobs.together.ask(now);
        }
    }

    /// Brings the box up to this moment. Quick: it reads no file.
    pub(super) fn follow_earlier(&mut self, ctx: &egui::Context) {
        let st = &self.ui.jobs;
        if self.ui.workspace != Workspace::Jobs || st.cut.ticks.ticked().is_empty() {
            self.ui.jobs.together.earlier = None;
            return;
        }
        let dark = ctx.global_style().visuals.dark_mode;
        let tg = &st.together;
        let known = tg.shown.as_ref().and_then(|p| p.earlier.clone());
        let s = lock(&self.session);
        let at = |about: &Option<SheetKey>, places: &[(Place, _)]| {
            let own = |key: &SheetKey| places.iter().position(|(p, _)| p.key == *key);
            about.as_ref().and_then(own).unwrap_or(0)
        };
        let known = known.filter(|k| !k.places.is_empty());
        let new = match known {
            Some(known) => {
                let why = match &tg.blocked {
                    Some(why) => Some(why.clone()),
                    None if !tg.same_designs() => Some(PACKING.to_string()),
                    None => None,
                };
                let all: Vec<Place> = (known.places.iter())
                    .map(|(place, mat)| {
                        let mut place = place.clone();
                        place.media.mat_rgb = resolved_mat_colour(mat, &s.prefs, dark);
                        place
                    })
                    .collect();
                let place = all[at(&tg.about, &known.places)].clone();
                let several = all.len() > 1;
                let mut view = (self.ui.earlier).sheet_view(&s, place.key.clone(), several);
                let others = all.iter().filter(|p| p.key != place.key);
                let others = others.map(|p| (p.key.clone(), p.sheet()));
                self.ui.earlier.others_moved(&s, &mut view, others);
                view.unread = why.is_none() && view.now.on && !known.on_sheet.is_current(&s);
                EarlierBox::Of {
                    view: Box::new(view),
                    place: Box::new(place),
                    all,
                    why,
                }
            }
            None => {
                let not = || {
                    tg.shown
                        .as_ref()?
                        .earlier
                        .as_ref()?
                        .on_sheet
                        .why_not
                        .clone()
                };
                let why = match (&tg.blocked, tg.fresh()) {
                    (Some(why), _) => why.clone(),
                    (None, false) => PACKING.to_string(),
                    (None, true) => not()
                        .or_else(|| tg.error().map(str::to_string))
                        .unwrap_or_else(|| NOTHING_FITS.to_string()),
                };
                // On a roll it does nothing, so it is not on, as in Layout.
                let on = first(st).is_some_and(|design| {
                    let machine = design.machine.as_ref();
                    if engine::why_not(&s, machine, &design.job).is_some() {
                        return false;
                    }
                    let Some(machine) = machine.cloned() else {
                        return false;
                    };
                    // The machine says it for all its sheets.
                    let key = SheetKey {
                        machine,
                        mat_id: String::new(),
                        material_id: String::new(),
                        colour: None,
                    };
                    engine::sheet(&s, &key).on
                });
                EarlierBox::Dimmed { on, why }
            }
        };
        drop(s);
        self.ui.jobs.together.earlier = Some(new);
    }

    /// What the person asked for in the box.
    pub(super) fn ask_earlier(&mut self, ctx: &egui::Context, ask: Ask) {
        if matches!(ask, Ask::Pick(_)) && self.ui.jobs.together.lacks_a_job() {
            let now = (self.clock)();
            self.ui.jobs.together.ask(now);
        }
        self.earlier_ask(ctx, ask);
    }
}

/// Refuses with `note` when something else is set for earlier cuts than what
/// `packed` was packed with, as when a job ended or another window changed it
/// in this moment.
pub(super) fn as_packed(
    packed: &Arc<Packed>,
    note: &'static str,
) -> impl Fn(&Session) -> Result<(), CommandError> + Send + use<> {
    let earlier = packed.earlier.clone();
    move |s| match earlier.as_ref().is_none_or(|e| e.on_sheet.is_current(s)) {
        true => Ok(()),
        false => Err(CommandError::Refused(note.into())),
    }
}

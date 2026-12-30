//! The Export dialog (the shared [`super::dialog`]): the format, which
//! objects, whether skipped objects come along, and what the layers are. Export asks where to
//! save with the native dialog and then runs `document.export` as the
//! person. What is exported is what will be cut: the shapes as placed on
//! the mat, without overcut, passes or blade moves.
//!
//! File > Export... (menu bar and the app bar's File menu) opens it on the
//! selection when there is one, else on all objects; the object
//! right-click menu's "Export selected..." opens it on the selection.

use crate::ui::metrics;
use egui::{RichText, Ui};
use flatcraft_engine::export::{ExportFormat, ExportLayers, ExportScope};

use super::Action;
use super::dialog::{Answer, Dialog, Kind};
use super::groups;
use super::prepare::Snapshot;
use super::settings::set_name;
use super::theme::Tokens;

/// The dialog's title.
pub const TITLE: &str = "Export what will be cut";
/// The primary button.
pub const EXPORT: &str = "Export...";
/// The checkbox for skipped objects.
pub const INCLUDE_SKIPPED: &str = "Include objects that are not cut";
/// The scope choices.
pub const SELECTED: &str = "Selected objects";
pub const ALL: &str = "All objects";

/// The choices of what the layers are.
pub const PER_STEP: &str = "One per step, in colour";
pub const PER_OBJECT: &str = "One per object, in black";

/// What the dialog says under its title.
pub const BODY: &str = "Saves the shapes the blade will cut, placed as on the mat, in millimetres. No overcut, passes or blade moves, just the shapes.";

/// The card of the Export button.
pub const EXPORT_HINT: &str = "Asks where to save the file, then writes the shapes into it.";
/// The card of Cancel.
pub const CANCEL_HINT: &str = "Closes this dialog without exporting anything.";

/// The hover card of File > Export... and the menu items.
pub const MENU_HINT: &str = "Saves the shapes that will be cut, placed as on the mat, as SVG, DXF or PDF, for other apps or to print 1:1.";

/// The hover card of "Export selected...".
pub const SELECTED_HINT: &str =
    "Saves the shapes of the selected objects as SVG, DXF or PDF, placed as on the mat.";

/// Why Export is dimmed: no document is open (Home).
pub const NO_DOCUMENT: &str =
    "Open a project or start a new one first. Export works on the document you are working on.";
/// Why Export is dimmed in Jobs, which does not show the document.
pub const NOT_SHOWN: &str =
    "Export works on the document in Layout or Prepare. Go to one of them first.";

/// Why Export is dimmed in a workspace that does not show the document:
/// on Home there is none to work on, in Jobs it is not shown. `None`
/// where it shows.
pub fn away_why(w: super::Workspace) -> Option<&'static str> {
    w.away_why(NO_DOCUMENT, NOT_SHOWN)
}
/// Why: the document has no objects.
pub const NO_OBJECTS: &str = "There is nothing to export yet. Import a design first.";
/// Why: every object in scope is hidden.
pub const ALL_HIDDEN: &str =
    "Hidden objects are never exported, as they are never cut. Show them first.";
/// Why: every visible object in scope is an original its linked outline
/// greys. Including the skipped ones does not change that.
pub const ALL_GREYED: &str = "These originals are greyed out by their outline, so they are not cut and not exported. Switch on 'Cut the original too' on the outline to export them as well.";
/// Why: every visible object in scope does not fit its Auto-arrange
/// group. Including the skipped ones does not change that. Objects of an
/// Auto-copy group, or of both kinds, get the text of their kind
/// (`auto_group::overflow_only`).
pub use flatcraft_engine::auto_group::OVERFLOW_ONLY as ALL_OVERFLOW;
/// Why: every visible object in scope is skipped and the box is off.
pub const ALL_SKIPPED: &str = "These objects are set to Skip. Tick \"Include objects that are not cut\" to export them anyway.";
/// Why the checkbox is dimmed.
pub const NOTHING_SKIPPED: &str =
    "No object here is set to Skip, so there is nothing more to include.";
/// Why "Selected objects" is dimmed.
pub const NOTHING_SELECTED: &str = "Select objects on the mat first to export only those.";

/// What the hover card of each format says.
pub fn format_hint(f: ExportFormat) -> &'static str {
    match f {
        ExportFormat::Svg => {
            "A vector drawing for Inkscape, Illustrator, Affinity, the web and FlatCraft itself. Sizes are in mm, so it imports at the right size."
        }
        ExportFormat::Dxf => {
            "A CAD drawing, the kind programs for technical drawings save. DXF opens in Silhouette Studio's free edition, laser and CAD tools.\nDXF has a fixed list of colours, so a layer in colour gets the closest one."
        }
        ExportFormat::Pdf => {
            "One page the size of the mat at 1:1, to print or to look at.\nPrint at 100% (not \"fit to page\") and a ruler agrees with the cut. With one layer per step, apps that know PDF layers, like Acrobat, can switch each step on and off."
        }
    }
}

/// The hover card of the scope choices.
pub fn scope_hint(s: ExportScope) -> &'static str {
    match s {
        ExportScope::Selected => "Only the objects you selected on the mat.",
        ExportScope::All => "Every object on the mat that will be cut.",
    }
}

/// The label of a choice of layers.
pub fn layers_label(l: ExportLayers) -> &'static str {
    match l {
        ExportLayers::Steps => PER_STEP,
        ExportLayers::Objects => PER_OBJECT,
    }
}

/// The hover card of a choice of layers.
pub fn layers_hint(l: ExportLayers) -> &'static str {
    match l {
        ExportLayers::Steps => {
            "Puts each step on a layer of its own. Layers are like clear sheets that other apps show, hide or pick one by one.\nThey come in cut order, with the number, name and colour of the step, so you see which line belongs to it. A weed box and weed lines get their own layer next to it."
        }
        ExportLayers::Objects => {
            "All lines are black. Good for a design with one step, or to pick single objects in the other app.\nIn a DXF every object gets a layer of its own, in an SVG a group of its own: lines the other app picks and moves as one. A PDF has neither."
        }
    }
}

/// The hover card of the checkbox.
pub const INCLUDE_HINT: &str = "Also export objects you set to Skip, for example a print you only cut around. Hidden objects are never exported.";

/// The open Export dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportDialog {
    pub doc_id: u64,
    pub format: ExportFormat,
    pub scope: ExportScope,
    pub include_skipped: bool,
    /// The layers the person picked while this window is open; `None`
    /// follows the steps ([`ExportLayers::default_for`]).
    pub picked: Option<ExportLayers>,
    /// The layers the window shows, set on every frame: what is written,
    /// also when the project changes before the file has a name.
    pub layers: ExportLayers,
}

impl ExportDialog {
    /// The dialog for the document `doc_id`: on the selection when there
    /// is one, else on all objects.
    pub fn new(doc_id: u64, has_selection: bool) -> Self {
        Self {
            doc_id,
            format: ExportFormat::Svg,
            scope: ExportScope::default_for(has_selection),
            include_skipped: false,
            picked: None,
            layers: ExportLayers::Objects,
        }
    }
}

/// One object as export sees it: shown, its Cut switch (the person's,
/// which "Include objects that are not cut" overrides), greyed by a
/// linked outline, and left over by its auto group (both never exported),
/// as `export::is_exported` takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exportable {
    pub visible: bool,
    pub cut_enabled: bool,
    pub greyed: bool,
    /// It does not fit its auto group, or outlines only such objects:
    /// never exported, as it is not cut.
    pub overflow: bool,
    /// The kind of that group, when `overflow`.
    pub overflow_kind: Option<flatcraft_engine::auto_group::Kind>,
}

impl Exportable {
    pub fn of(o: &super::prepare::ObjView) -> Self {
        Self {
            visible: o.visible,
            cut_enabled: o.cut_enabled,
            greyed: o.greyed_by.is_some(),
            overflow: o.overflow,
            overflow_kind: o.overflow_kind,
        }
    }

    /// Set to Skip by the person: the box would export it.
    fn skipped(self) -> bool {
        self.visible && !self.cut_enabled && !self.greyed
    }

    /// Whether it is exported, with the skipped ones or without.
    fn exported(self, include_skipped: bool) -> bool {
        flatcraft_engine::export::is_exported(
            self.visible,
            self.cut_enabled,
            include_skipped,
            self.greyed || self.overflow,
        )
    }
}

/// The objects of `snap` in `scope`.
fn in_scope(snap: &Snapshot, scope: ExportScope) -> Vec<Exportable> {
    snap.objects
        .iter()
        .filter(|o| scope == ExportScope::All || snap.selection.contains(&o.id))
        .map(Exportable::of)
        .collect()
}

/// On how many steps the objects lie that an export of `scope` writes. A
/// bridge and an object with only None lines write nothing of their own.
fn steps_in(snap: &Snapshot, scope: ExportScope, include_skipped: bool) -> usize {
    use flatcraft_core::line_style::LineStyle;
    let draws = |o: &super::prepare::ObjView| {
        let lines = o.line_styles.as_ref().map(|s| s.per_path.iter().flatten());
        o.bridge.is_none()
            && lines.is_none_or(|mut l| l.any(|(_, style)| *style != LineStyle::None))
    };
    let steps: std::collections::BTreeSet<u32> = snap
        .objects
        .iter()
        .filter(|o| scope == ExportScope::All || snap.selection.contains(&o.id))
        .filter(|o| Exportable::of(o).exported(include_skipped) && draws(o))
        .map(|o| o.step)
        .collect();
    steps.len()
}

/// Why nothing of these objects would be exported, or `None` when
/// something would.
pub fn why_nothing(objects: &[Exportable], include_skipped: bool) -> Option<&'static str> {
    if objects.is_empty() {
        return Some(NO_OBJECTS);
    }
    if objects.iter().any(|o| o.exported(include_skipped)) {
        return None;
    }
    if objects.iter().all(|o| !o.visible) {
        Some(ALL_HIDDEN)
    } else if objects.iter().all(|o| !o.visible || o.overflow) {
        // The kinds present; with none known, the Auto-arrange text.
        Some(flatcraft_engine::auto_group::overflow_only(
            objects
                .iter()
                .filter(|o| o.visible)
                .filter_map(|o| o.overflow_kind),
        ))
    } else if objects.iter().all(|o| !o.visible || o.greyed) {
        Some(ALL_GREYED)
    } else {
        Some(ALL_SKIPPED)
    }
}

/// Why File > Export... is dimmed: no document, or no object to export
/// at all (even with the skipped ones). The dialog says more.
pub fn menu_why(snap: Option<&Snapshot>) -> Option<&'static str> {
    let Some(snap) = snap else {
        return Some(NO_DOCUMENT);
    };
    if snap.busy {
        return Some(super::long::BUSY_CARD);
    }
    why_nothing(&in_scope(snap, ExportScope::All), true)
}

/// Why "Export selected..." is dimmed for the objects `ids`.
pub fn selected_why(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    let objects: Vec<Exportable> = ids
        .iter()
        .filter_map(|id| snap.object(*id))
        .map(Exportable::of)
        .collect();
    why_nothing(&objects, true)
}

/// Shows the dialog in `slot`. It closes when its document is no longer
/// shown. Export pushes [`Action::Export`]; Escape, × and Cancel close it.
pub fn show(
    ctx: &egui::Context,
    slot: &mut Option<ExportDialog>,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(d) = slot else {
        return;
    };
    if d.doc_id != snap.doc_id {
        *slot = None;
        return;
    }
    let has_selection = !snap.selection.is_empty();
    if !has_selection {
        d.scope = ExportScope::All;
    }
    let dialog = Dialog::new("export", Kind::Info, TITLE)
        .about(d.doc_id)
        .body(BODY)
        .primary(EXPORT)
        .primary_hint(EXPORT_HINT)
        .cancel_hint(CANCEL_HINT);
    let answer = dialog.show_with(ctx, t, |ui| {
        ui.add_space(metrics::SPACE_8);
        controls(ui, d, snap, has_selection, t).map(String::from)
    });
    match answer {
        Some(Answer::Primary) => {
            actions.push(Action::Export(d.clone()));
            *slot = None;
        }
        Some(_) => *slot = None,
        None => {}
    }
}

/// The format, scope, checkbox and layers; returns why Export cannot run, or
/// `None` when it can.
fn controls(
    ui: &mut Ui,
    d: &mut ExportDialog,
    snap: &Snapshot,
    has_selection: bool,
    t: &Tokens,
) -> Option<&'static str> {
    ui.label(RichText::new("Format").strong());
    ui.horizontal(|ui| {
        for f in ExportFormat::ALL {
            let r = ui.radio_value(&mut d.format, f, f.label());
            set_name(ui, &r, f.label());
            groups::card(&r, f.label(), format_hint(f), None, false);
        }
    });
    ui.add_space(metrics::SPACE_4);
    ui.label(RichText::new("Objects").strong());
    ui.horizontal(|ui| {
        for (s, label) in [(ExportScope::Selected, SELECTED), (ExportScope::All, ALL)] {
            let why = (s == ExportScope::Selected && !has_selection).then_some(NOTHING_SELECTED);
            let r = ui.add_enabled(why.is_none(), egui::RadioButton::new(d.scope == s, label));
            set_name(ui, &r, label);
            if r.clicked() {
                d.scope = s;
            }
            groups::card(&r, label, scope_hint(s), why, false);
        }
    });
    ui.add_space(metrics::SPACE_4);
    let objects = in_scope(snap, d.scope);
    let any_skipped = objects.iter().any(|o| o.skipped());
    let why = (!any_skipped).then_some(NOTHING_SKIPPED);
    let r = ui.add_enabled(
        why.is_none(),
        egui::Checkbox::new(&mut d.include_skipped, INCLUDE_SKIPPED),
    );
    set_name(ui, &r, INCLUDE_SKIPPED);
    groups::card(&r, INCLUDE_SKIPPED, INCLUDE_HINT, why, false);
    let include = d.include_skipped && any_skipped;
    ui.add_space(metrics::SPACE_4);
    ui.label(RichText::new("Layers").strong());
    d.layers = d
        .picked
        .unwrap_or_else(|| ExportLayers::default_for(steps_in(snap, d.scope, include)));
    ui.horizontal(|ui| {
        for l in [ExportLayers::Steps, ExportLayers::Objects] {
            let label = layers_label(l);
            let r = ui.radio(d.layers == l, label);
            set_name(ui, &r, label);
            if r.clicked() {
                d.picked = Some(l);
            }
            groups::card(&r, label, layers_hint(l), None, false);
        }
    });
    let blocked = why_nothing(&objects, include);
    if let Some(why) = blocked {
        ui.add_space(metrics::SPACE_4);
        ui.add(egui::Label::new(RichText::new(why).color(t.warn_text)).wrap());
    }
    blocked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_says_why() {
        let o = |v: bool, c: bool, g: bool| Exportable {
            visible: v,
            cut_enabled: c,
            greyed: g,
            overflow: false,
            overflow_kind: None,
        };
        let over = Exportable {
            visible: true,
            cut_enabled: true,
            greyed: false,
            overflow: true,
            overflow_kind: Some(flatcraft_engine::auto_group::Kind::Arrange),
        };
        // Objects that do not fit their Auto-arrange group: never, also
        // with the skipped ones, and their own reason.
        assert_eq!(why_nothing(&[over], true), Some(ALL_OVERFLOW));
        assert_eq!(
            why_nothing(&[over, o(false, true, false)], false),
            Some(ALL_OVERFLOW)
        );
        assert_eq!(
            ALL_OVERFLOW,
            "These objects don't fit their Auto-arrange group. Make the frame bigger, or take them out of the group."
        );
        assert_eq!(why_nothing(&[over, o(true, true, false)], false), None);
        // Copies of an Auto-copy group, and both kinds together, get the
        // text of their kind.
        use flatcraft_engine::auto_group::{Kind, OVERFLOW_ONLY_MIXED, texts};
        let copy = Exportable {
            overflow_kind: Some(Kind::Copy),
            ..over
        };
        assert_eq!(
            why_nothing(&[copy], true),
            Some(texts(Kind::Copy).overflow_only)
        );
        assert_eq!(why_nothing(&[copy, over], true), Some(OVERFLOW_ONLY_MIXED));
        // No kind known: the Auto-arrange text.
        let unknown = Exportable {
            overflow_kind: None,
            ..over
        };
        assert_eq!(why_nothing(&[unknown], true), Some(ALL_OVERFLOW));
        assert_eq!(why_nothing(&[], false), Some(NO_OBJECTS));
        assert_eq!(
            why_nothing(&[o(false, true, false)], true),
            Some(ALL_HIDDEN)
        );
        assert_eq!(
            why_nothing(&[o(true, false, false)], false),
            Some(ALL_SKIPPED)
        );
        assert_eq!(why_nothing(&[o(true, false, false)], true), None);
        assert_eq!(
            why_nothing(&[o(false, true, false), o(true, true, false)], false),
            None
        );
        // A greyed original is never exported, also with the skipped ones.
        assert_eq!(why_nothing(&[o(true, true, true)], true), Some(ALL_GREYED));
        assert_eq!(
            why_nothing(&[o(true, true, true), o(false, true, false)], true),
            Some(ALL_GREYED)
        );
        // A skipped one beside it: the box exports that one.
        assert_eq!(
            why_nothing(&[o(true, true, true), o(true, false, false)], false),
            Some(ALL_SKIPPED)
        );
        assert_eq!(
            why_nothing(&[o(true, true, true), o(true, false, false)], true),
            None
        );
        assert!(!o(true, false, true).skipped(), "greyed, not skipped");
    }

    #[test]
    fn texts_have_no_em_dash() {
        let mut all = vec![
            TITLE,
            EXPORT,
            INCLUDE_SKIPPED,
            SELECTED,
            ALL,
            BODY,
            MENU_HINT,
            SELECTED_HINT,
            EXPORT_HINT,
            CANCEL_HINT,
            NO_DOCUMENT,
            NO_OBJECTS,
            ALL_HIDDEN,
            ALL_SKIPPED,
            ALL_GREYED,
            NOTHING_SKIPPED,
            NOTHING_SELECTED,
            INCLUDE_HINT,
        ];
        all.extend(ExportFormat::ALL.map(format_hint));
        all.extend([ExportScope::Selected, ExportScope::All].map(scope_hint));
        for l in [ExportLayers::Steps, ExportLayers::Objects] {
            all.extend([layers_label(l), layers_hint(l)]);
        }
        for s in all {
            assert!(!s.contains('\u{2014}'), "{s}");
        }
    }
}

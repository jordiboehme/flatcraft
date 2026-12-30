//! The Text section of the object inspector: shown above Cut while the
//! selection holds only texts. It holds the words (for one text), the
//! font, its style, the size, the spacing, the alignment, how the text is
//! drawn, its notes and Convert to paths. Several texts get the settings
//! they share. Every change is one `object.set_text` per text (a linked
//! copy shares its text, so it is sent once per link group), so one step
//! to undo for one text.
//!
//! What does not apply stays visible and dimmed: without its font a
//! text keeps its outlines but cannot be shaped again, so only Font and
//! Size work; Trim branches is for Centre line and Join touching letters
//! for Outline.

use egui::{Ui, vec2};
use flatcraft_core::numexpr::{Field, Kind};
use flatcraft_core::text::{Align, Draw, LINE_SPACING, MAX_CHARS, SIZE_MM, Text, Trim};
use flatcraft_engine::text::{FONT_MISSING, SINGLE_LINE_OUTLINE, TOO_MANY_CHARS, font_name};
use serde_json::{Value, json};

use super::super::calc::{self, Number};
use super::super::prepare::Snapshot;
use super::super::settings::set_name;
use super::super::text_edit::{self, LOOKING};
use super::super::theme::Tokens;
use super::super::{Action, groups, metrics, tools};
use super::blocks;
use super::font_picker;
use super::job;

pub use super::super::text_edit::missing_note;

/// The section's id (its open state is remembered under it).
pub const SECTION: &str = "object.text_section";

/// The section's title.
pub const TITLE: &str = "Text";

/// The accessible name of the section's header: the ribbon's Text button
/// is named "Text" already.
pub const NAME: &str = "Text section";

/// The section's hover card.
pub const SECTION_CARD: &str = "The words of the text and how they are set: font, size, spacing and how it is cut or drawn. Each change is one step to undo. Convert to paths at the end makes plain shapes of it.";

/// The card's sentence when linked copies are selected.
pub const LINKED_CARD: &str =
    "Linked copies share their words and settings, so a change here changes all of them.";

/// The labels of the section's rows, in their order.
pub const ROWS: [&str; 11] = [
    WORDS,
    "Font",
    "Style",
    "Size",
    "Letter spacing",
    "Line spacing",
    "Align",
    "Draw as",
    "Trim branches",
    JOIN,
    CONVERT,
];

/// The label of the Words field.
pub const WORDS: &str = "Words";
/// The label of the Join switch.
pub const JOIN: &str = "Join touching letters";
/// The name of the Convert to paths button.
pub const CONVERT: &str = "Convert to paths";

/// The rows' cards.
pub const WORDS_CARD: &str =
    "The words of the text. Enter starts a new line. You can also type on the mat.";
pub const FONT_CARD: &str =
    "Every font installed on this computer. Each name is drawn in its own letters.";
pub const STYLE_CARD: &str = "The weights and styles of this font, like Bold or Italic.";
pub const SIZE_CARD: &str = "The height of the capital letters, in millimetres.";
pub const LETTER_SPACING_CARD: &str =
    "Extra room between letters, in millimetres. Below zero pulls them together.";
pub const LINE_SPACING_CARD: &str =
    "How far the lines are apart, as a share of the font's own line height.";
pub const ALIGN_CARD: &str =
    "Which end of the lines stays put when the words change: left, centre or right.";
pub const DRAW_CARD: &str = "Outline cuts around each letter, for vinyl and stencils. Centre line draws one line through the middle of each stroke, for a pen. Single-line fonts are made for this.";
pub const TRIM_CARD: &str = "Cuts off short side lines of the centre line, like the feet of serif letters. Auto suits most fonts.";
pub const JOIN_CARD: &str = "Letters that touch are cut as one piece, as script fonts need. Turn it off to cut every letter on its own.";
pub const CONVERT_CARD: &str = "Turns the text into plain shapes. You can then edit single letters as shapes, but not the words any more. Undo brings the text back.";

/// The Size card's sentence while the font is missing.
pub const SIZE_MISSING_CARD: &str =
    "The font is not installed, so the saved letters are scaled, and the letter spacing with them.";

/// The cards of the Draw as choices.
const OUTLINE_CHOICE: &str = "Cuts around each letter, for vinyl and stencils.";
const CENTRE_CHOICE: &str = "Draws one line through the middle of each stroke, for a pen.";

/// The sentence of a number row's card while the texts differ.
pub const MIXED_CARD: &str = "The selected texts have different values here, so the field is empty. A typed value sets it for all of them.";

/// Why a row is dimmed.
pub const CENTRE_ONLY: &str =
    "Only for Centre line. Switch Draw as to Centre line to trim branches.";
pub const OUTLINE_ONLY: &str = "Only for Outline. Centre line draws every letter on its own.";
pub const FONT_MISSING_FIELD: &str = "The font of this text is not installed, so its words cannot be shaped again. Pick another font, or install it.";
/// Why Style is dimmed while the texts use different fonts.
pub const MIXED_FONTS: &str =
    "The selected texts use different fonts. Pick one font for all of them first.";

/// The rows of the Words field.
const WORDS_ROWS: usize = metrics::TEXT_LINES;

/// The Trim branches choices: Auto, then a share of the size.
const TRIMS: [f64; 5] = [5.0, 10.0, 20.0, 30.0, 50.0];

/// The value all `values` share, or `None` when they differ.
fn common<T: PartialEq + Clone>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

/// The texts among `ids`, with their ids.
pub fn texts<'a>(snap: &'a Snapshot, ids: &[u64]) -> Vec<(u64, &'a Text)> {
    ids.iter()
        .filter_map(|id| Some((*id, snap.object(*id)?.text.as_ref()?)))
        .collect()
}

/// True when the selection is only texts, so the section shows.
pub fn shows(snap: &Snapshot, ids: &[u64]) -> bool {
    !ids.is_empty() && snap.inside.is_none() && texts(snap, ids).len() == ids.len()
}

/// "IBM Plex Sans SemiBold · 10 mm", or "3 texts".
pub fn summary(texts: &[(u64, &Text)]) -> String {
    match texts {
        [(_, t)] => format!(
            "{} · {} mm",
            font_name(&t.font),
            tools::trim_number((t.size_mm * 10.0).round() / 10.0)
        ),
        many => format!("{} texts", many.len()),
    }
}

pub(super) fn align_name(a: Align) -> &'static str {
    match a {
        Align::Left => "Left",
        Align::Centre => "Centre",
        Align::Right => "Right",
    }
}

fn align_key(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Centre => "centre",
        Align::Right => "right",
    }
}

fn draw_name(d: Draw) -> &'static str {
    match d {
        Draw::Outline => "Outline",
        Draw::CentreLine => "Centre line",
    }
}

fn draw_key(d: Draw) -> &'static str {
    match d {
        Draw::Outline => "outline",
        Draw::CentreLine => "centre_line",
    }
}

fn trim_name(t: Trim) -> String {
    match t {
        Trim::Auto => "Auto".into(),
        Trim::Percent(p) => format!("{} %", tools::trim_number(p)),
    }
}

fn trim_value(t: Trim) -> Value {
    match t {
        Trim::Auto => "auto".into(),
        Trim::Percent(p) => p.into(),
    }
}

/// The notes on the texts, in their order: the characters the font has
/// no letter for, the letters too bold for a centre line, Outline in a
/// single-line font, the 2000 characters, the missing font.
pub fn notes(snap: &Snapshot, texts: &[(u64, &Text)]) -> Vec<String> {
    let mut out = Vec::new();
    let mut missing: Vec<char> = Vec::new();
    for (_, t) in texts {
        for c in &t.missing_chars {
            if !missing.contains(c) {
                missing.push(*c);
            }
        }
    }
    if !missing.is_empty() {
        out.push(missing_note(&missing));
    }
    let wide: u32 = texts.iter().map(|(_, t)| t.wide_letters).sum();
    if wide > 0 {
        out.push(flatcraft_engine::text::wide_note(wide));
    }
    if texts
        .iter()
        .any(|(_, t)| t.single_line && t.draw == Draw::Outline)
    {
        out.push(SINGLE_LINE_OUTLINE.to_string());
    }
    if texts
        .iter()
        .any(|(_, t)| t.string.chars().count() >= MAX_CHARS)
    {
        out.push(TOO_MANY_CHARS.to_string());
    }
    let mut fonts = Vec::new();
    for (_, t) in texts {
        let name = font_name(&t.font);
        if snap.fonts.has(&t.font) == Some(false) && !fonts.contains(&name) {
            out.push(FONT_MISSING.replace("{font}", &name));
            fonts.push(name);
        }
    }
    out
}

/// The section, for the texts `ids` (the selection, all texts).
pub fn section(
    ui: &mut Ui,
    words_edit: &mut Option<text_edit::WordsEdit>,
    snap: &Snapshot,
    ids: &[u64],
    actions: &mut Vec<Action>,
) {
    let texts = texts(snap, ids);
    if texts.is_empty() {
        return;
    }
    let card = if texts.iter().any(|(id, _)| {
        snap.object(*id)
            .and_then(|o| o.link_group)
            .is_some_and(|g| snap.group_size(g) > 1)
    }) {
        crate::ui::groups::with_note(SECTION_CARD, &format!(" {LINKED_CARD}"))
    } else {
        SECTION_CARD.to_string()
    };
    blocks::section_named(
        ui,
        SECTION,
        TITLE,
        NAME,
        &card,
        &summary(&texts),
        true,
        |ui| body(ui, words_edit, snap, &texts, actions),
        None,
    );
}

/// What is sent for a change: one `object.set_text` for all the texts
/// (the engine counts linked copies once), so one step to undo, and a
/// refusal for any of them changes none.
struct Send {
    doc_id: u64,
    ids: Vec<u64>,
}

impl Send {
    fn new(snap: &Snapshot, texts: &[(u64, &Text)]) -> Self {
        Self {
            doc_id: snap.doc_id,
            ids: texts.iter().map(|(id, _)| *id).collect(),
        }
    }

    /// `params` for all the texts, with one undo key for this change.
    fn set(&self, params: &Value, actions: &mut Vec<Action>) {
        let mut p = params.clone();
        p["ids"] = json!(self.ids);
        p["coalesce_key"] = json!(text_edit::session_key(self.doc_id));
        actions.push(Action::run(self.doc_id, "object.set_text", p));
    }
}

#[allow(clippy::too_many_lines)]
fn body(
    ui: &mut Ui,
    words_edit: &mut Option<text_edit::WordsEdit>,
    snap: &Snapshot,
    texts: &[(u64, &Text)],
    actions: &mut Vec<Action>,
) {
    let tk = Tokens::of(ui.visuals());
    let send = Send::new(snap, texts);
    let doc_id = snap.doc_id;
    let ids: Vec<u64> = texts.iter().map(|(id, _)| *id).collect();
    // The rows with a label column: Join is a switch, Convert a button.
    blocks::labels(ui, &ROWS[..ROWS.len() - 2]);

    // While a font is still being looked for nothing can be sent; without
    // its font a text keeps its outlines and only the font and the size
    // change.
    let found: Vec<Option<bool>> = texts.iter().map(|(_, t)| snap.fonts.has(&t.font)).collect();
    let looking = found.iter().any(Option::is_none);
    let missing = found.contains(&Some(false));
    let field_why = if looking {
        Some(LOOKING)
    } else if missing {
        Some(FONT_MISSING_FIELD)
    } else {
        None
    };
    let open_why = looking.then_some(LOOKING);

    if let [(id, t)] = texts {
        words_row(ui, words_edit, snap, *id, t, field_why, actions);
    }

    // Font: the picker of the families of this computer, as loaded so
    // far, each name in its own letters.
    let families = snap.fonts.families_now();
    let family = common(texts.iter().map(|(_, t)| t.font.family.clone()));
    let mut picked = None;
    blocks::row_dimmed(ui, "Font", FONT_CARD, open_why, None, |ui| {
        ui.add_enabled_ui(open_why.is_none(), |ui| {
            font_picker::show(ui, snap, &texts[0].1.font, family.is_none(), &mut picked)
        })
        .inner
    });
    if let Some(font) = picked
        && common(texts.iter().map(|(_, t)| &t.font)) != Some(&font)
    {
        send.set(&json!({ "font": font_param(&font) }), actions);
    }

    // Style: the styles of the one family the texts use.
    // Another style of an installed family works even when this style is
    // gone.
    let family_here = family
        .as_ref()
        .is_some_and(|name| families.iter().any(|f| &f.name == name));
    let style_why = open_why
        .or_else(|| family.is_none().then_some(MIXED_FONTS))
        .or_else(|| (!family_here).then_some(FONT_MISSING_FIELD));
    let styles: Vec<(String, String)> = family
        .as_ref()
        .and_then(|name| families.iter().find(|f| &f.name == name))
        .map(|f| {
            f.styles
                .iter()
                .map(|s| (s.id.style.clone(), s.id.style.clone()))
                .collect()
        })
        .unwrap_or_default();
    let style = common(texts.iter().map(|(_, t)| t.font.style.clone()));
    let mut picked = None;
    blocks::row_dimmed(ui, "Style", STYLE_CARD, style_why, None, |ui| {
        let (r, p) = job::combo(
            ui,
            "text-style",
            style.as_deref().unwrap_or("Mixed"),
            &styles,
            &[],
            style.as_ref(),
            style.as_ref(),
            style_why.is_none(),
        );
        picked = p;
        r
    });
    if let Some(s) = picked
        && let Some(e) = family
            .as_ref()
            .and_then(|name| families.iter().find(|f| &f.name == name))
            .and_then(|f| f.styles.iter().find(|e| e.id.style == s))
    {
        send.set(&json!({ "font": font_param(&e.id) }), actions);
    }

    // Size: works without the font too, it scales the saved letters.
    // Texts that differ show an empty field: a typed value sets them all.
    let mixed_card = |card: String, mixed: bool| {
        if mixed {
            crate::ui::groups::with_note(&card, &format!(" {MIXED_CARD}"))
        } else {
            card
        }
    };
    let size = texts[0].1.size_mm;
    let size_mixed = common(texts.iter().map(|(_, t)| t.size_mm)).is_none();
    let size_card = if missing {
        calc::with_hint(
            &crate::ui::groups::with_note(SIZE_CARD, &format!(" {SIZE_MISSING_CARD}")),
            Kind::Length,
        )
    } else {
        format!("{SIZE_CARD} {}", calc::hint(Kind::Length))
    };
    if let Some(v) = mm_row(
        ui,
        "Size",
        &mixed_card(size_card, size_mixed),
        (doc_id, &ids, "size"),
        (size, size_mixed),
        Field::length()
            .positive()
            .range(*SIZE_MM.start(), *SIZE_MM.end()),
        open_why,
    ) {
        send.set(&json!({ "size_mm": v }), actions);
    }
    let spacing = texts[0].1.letter_spacing_mm;
    let spacing_mixed = common(texts.iter().map(|(_, t)| t.letter_spacing_mm)).is_none();
    if let Some(v) = mm_row(
        ui,
        "Letter spacing",
        &mixed_card(
            format!("{LETTER_SPACING_CARD} {}", calc::hint(Kind::Length)),
            spacing_mixed,
        ),
        (doc_id, &ids, "letter"),
        (spacing, spacing_mixed),
        Field::length(),
        field_why,
    ) {
        send.set(&json!({ "letter_spacing_mm": v }), actions);
    }
    let lines = texts[0].1.line_spacing;
    let lines_mixed = common(texts.iter().map(|(_, t)| t.line_spacing)).is_none();
    let mut v = lines;
    let mut typed = false;
    blocks::row_dimmed(
        ui,
        "Line spacing",
        &mixed_card(
            format!("{LINE_SPACING_CARD} {}", calc::hint(Kind::Plain)),
            lines_mixed,
        ),
        field_why,
        None,
        |ui| {
            let spec = Number::new(
                Field::plain()
                    .positive()
                    .range(*LINE_SPACING.start(), *LINE_SPACING.end()),
            )
            .decimals(0, 2)
            .mixed(lines_mixed)
            .width(ui.available_width());
            let (r, t) = calc::number(
                ui,
                ("flatcraft-text", (doc_id, &ids), "lines"),
                field_why.is_none(),
                &mut v,
                &spec,
            );
            typed = t;
            r
        },
    );
    if typed && (v != lines || lines_mixed) {
        send.set(&json!({ "line_spacing": v }), actions);
    }

    let align = common(texts.iter().map(|(_, t)| t.align));
    let kinds = [Align::Left, Align::Centre, Align::Right];
    if let Some(a) = choice_row(
        ui,
        "Align",
        ALIGN_CARD,
        "text-align",
        &kinds.map(|a| (a, align_name(a).to_string())),
        &[],
        align,
        field_why,
    ) {
        send.set(&json!({ "align": align_key(a) }), actions);
    }

    let draw = common(texts.iter().map(|(_, t)| t.draw));
    let kinds = [Draw::Outline, Draw::CentreLine];
    if let Some(d) = choice_row(
        ui,
        "Draw as",
        DRAW_CARD,
        "text-draw",
        &kinds.map(|d| (d, draw_name(d).to_string())),
        &[OUTLINE_CHOICE, CENTRE_CHOICE],
        draw,
        field_why,
    ) {
        send.set(&json!({ "draw": draw_key(d) }), actions);
    }

    // The missing font is the first reason: it is the one to fix.
    let all_centre = texts.iter().all(|(_, t)| t.draw == Draw::CentreLine);
    let any_centre = texts.iter().any(|(_, t)| t.draw == Draw::CentreLine);
    let trim_why = field_why.or_else(|| (!all_centre).then_some(CENTRE_ONLY));
    let trim = common(texts.iter().map(|(_, t)| t.trim));
    let mut trims: Vec<(Trim, String)> = vec![(Trim::Auto, trim_name(Trim::Auto))];
    trims.extend(TRIMS.map(|p| (Trim::Percent(p), trim_name(Trim::Percent(p)))));
    let mut picked = None;
    blocks::row_dimmed(ui, "Trim branches", TRIM_CARD, trim_why, None, |ui| {
        let (r, p) = job::combo(
            ui,
            "text-trim",
            &trim.map_or_else(|| "Mixed".into(), trim_name),
            &trims,
            &[],
            trim.as_ref(),
            trim.as_ref(),
            trim_why.is_none(),
        );
        picked = p;
        r
    });
    if let Some(t) = picked {
        send.set(&json!({ "trim_branches": trim_value(t) }), actions);
    }

    let join_why = field_why.or_else(|| any_centre.then_some(OUTLINE_ONLY));
    let joined = texts.iter().all(|(_, t)| t.join_letters);
    if blocks::switch_row(ui, JOIN, JOIN_CARD, joined, join_why).clicked() && join_why.is_none() {
        send.set(&json!({ "join_letters": !joined }), actions);
    }

    // Notes are secondary text: always text_dim (ui-rules, Type).
    for note in notes(snap, texts) {
        blocks::note(ui, &note, tk.text_dim);
    }

    // Dimmed as the menus dim it (inside an Auto-copy group).
    let convert_why = super::super::tools::by_act(super::super::tools::Act::ConvertToPaths)
        .blocked_for(snap, &ids);
    blocks::actions_row(ui, "", SECTION_CARD, |ui| {
        let r = ui.add_enabled(convert_why.is_none(), egui::Button::new(CONVERT));
        set_name(ui, &r, CONVERT);
        groups::card(&r, CONVERT, CONVERT_CARD, convert_why, false);
        if r.clicked() && convert_why.is_none() {
            actions.push(super::super::tools::convert_to_paths_action(doc_id, &ids));
        }
    });
}

/// A font as `object.set_text` takes it.
fn font_param(f: &flatcraft_core::text::FontId) -> Value {
    if f.postscript_name.is_empty() {
        json!({ "family": f.family, "style": f.style })
    } else {
        json!({ "postscript_name": f.postscript_name })
    }
}

/// A combo row of `choices` showing `now` ("Mixed" when the texts
/// differ); the picked choice when it differs.
#[allow(clippy::too_many_arguments)]
pub(super) fn choice_row<T: Clone + PartialEq>(
    ui: &mut Ui,
    label: &str,
    card: &str,
    salt: &str,
    choices: &[(T, String)],
    cards: &[&str],
    now: Option<T>,
    why: Option<&str>,
) -> Option<T> {
    let text = now
        .as_ref()
        .and_then(|n| choices.iter().find(|(v, _)| v == n))
        .map_or("Mixed", |(_, s)| s.as_str());
    let mut picked = None;
    blocks::row_dimmed(ui, label, card, why, None, |ui| {
        let (r, p) = job::combo(
            ui,
            salt,
            text,
            choices,
            cards,
            now.as_ref(),
            now.as_ref(),
            why.is_none(),
        );
        picked = p;
        r
    });
    picked
}

/// A row with a millimetre field named `label`, showing `value`; the
/// typed value when it changed. The edit is kept per document and texts,
/// so it never lands on another selection.
fn mm_row(
    ui: &mut Ui,
    label: &str,
    card: &str,
    salt: (u64, &[u64], &str),
    (value, mixed): (f64, bool),
    field: Field,
    why: Option<&str>,
) -> Option<f64> {
    let mut v = value;
    let mut typed = false;
    blocks::row_dimmed(ui, label, card, why, None, |ui| {
        let w = ui.available_width() - unit_width(ui, "mm") - ui.spacing().item_spacing.x;
        let spec = Number::new(field)
            .decimals(0, 2)
            .unit("mm")
            .mixed(mixed)
            .width(w);
        let (r, t) = calc::number(ui, ("flatcraft-text", salt), why.is_none(), &mut v, &spec);
        typed = t;
        r
    });
    (typed && (v != value || mixed)).then_some(v)
}

/// How wide `unit` is after a field.
pub(super) fn unit_width(ui: &Ui, unit: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(unit.into(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x
        .ceil()
}

/// A field of several lines: the label has a row of its own, and the box
/// goes over the whole width of the panel, the reset slot too.
pub(super) struct WordsField<'a> {
    pub id: egui::Id,
    pub label: &'a str,
    /// The accessible name of the field.
    pub name: &'a str,
    pub card: &'a str,
    /// How many lines it has room for before it grows.
    pub rows: usize,
    pub max_chars: usize,
    /// Why it is dimmed.
    pub why: Option<&'a str>,
}

/// The most lines a Words box shows in a panel that shows `height`, with
/// lines `line` tall.
fn most_lines(height: f32, line: f32) -> usize {
    let fit = (height * metrics::WORDS_SHARE / line).floor() as usize;
    fit.clamp(metrics::WORDS_MIN_LINES, metrics::WORDS_MAX_LINES)
}

/// Scrolls the words along while a selection in `r` is pulled over the
/// edge of the box, the faster the further.
fn pull(ui: &Ui, r: &egui::Response) {
    let area = ui.clip_rect();
    let Some(at) = r.interact_pointer_pos().filter(|_| r.dragged()) else {
        return;
    };
    let over = (at.y - area.top()).min(0.0) + (at.y - area.bottom()).max(0.0);
    if over != 0.0 {
        // Points a second, ten for each point over the edge.
        let time = ui.input(|i| i.stable_dt).min(0.1);
        let by = vec2(0.0, -over * 10.0 * time);
        ui.scroll_with_delta_animation(by, egui::style::ScrollAnimation::none());
        ui.ctx().request_repaint();
    }
}

/// Draws `f` with `words`.
pub(super) fn words_field(ui: &mut Ui, f: &WordsField<'_>, words: &mut String) -> egui::Response {
    let width = ui.available_width();
    let (label, over) = ui.allocate_exact_size(vec2(width, metrics::ROW), egui::Sense::hover());
    ui.painter().text(
        label.left_center(),
        egui::Align2::LEFT_CENTER,
        f.label,
        metrics::body(),
        Tokens::of(ui.visuals()).text_dim,
    );
    groups::card(&over, f.label, f.card, f.why, false);

    // Whole lines, so none is cut in half at the edge. What the panel
    // shows of itself is the clip of its scroll area.
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let most = most_lines(ui.clip_rect().height(), line);
    let margin = metrics::FIELD_MARGIN;
    let visuals = ui.visuals().clone();
    let faded = |c: egui::Color32| match f.why {
        Some(_) => visuals.disable(c),
        None => c,
    };
    // The frame stays while the words scroll in it, so it is drawn here
    // and not by the text field.
    let shown = egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(0, margin.y as i8))
        .corner_radius(visuals.widgets.inactive.corner_radius)
        .fill(faded(visuals.text_edit_bg_color()))
        .show(ui, |ui| {
            // The scroll bar has the margin at the right.
            ui.spacing_mut().scroll.bar_outer_margin = metrics::SPACE_2;
            egui::ScrollArea::vertical()
                .id_salt(f.id.with("scroll"))
                .max_height(most as f32 * line)
                .show(ui, |ui| {
                    let inside = egui::Margin {
                        left: margin.x as i8,
                        right: metrics::SPACE_12 as i8,
                        ..egui::Margin::ZERO
                    };
                    let r = ui.add_enabled(
                        f.why.is_none(),
                        egui::TextEdit::multiline(words)
                            .id(f.id)
                            .desired_rows(f.rows.min(most))
                            .desired_width(width)
                            .char_limit(f.max_chars)
                            .frame(egui::Frame::new().inner_margin(inside)),
                    );
                    pull(ui, &r);
                    r
                })
                .inner
        });
    let r = shown.inner;
    let look = visuals.widgets.style(&r);
    let stroke = if r.has_focus() {
        visuals.selection.stroke
    } else {
        look.bg_stroke
    };
    ui.painter().rect_stroke(
        shown.response.rect,
        look.corner_radius,
        egui::Stroke::new(stroke.width, faded(stroke.color)),
        egui::StrokeKind::Inside,
    );
    ui.add_space(metrics::ROW_GAP);
    set_name(ui, &r, f.name);
    groups::card(&r, f.name, f.card, f.why, false);
    r
}

/// The Words field of the one text `id`: several lines, the same words
/// as on the mat. Its edits while it has the keys are one undo step. Left
/// with nothing to draw, the text is removed in that step, as on the mat.
fn words_row(
    ui: &mut Ui,
    edit: &mut Option<text_edit::WordsEdit>,
    snap: &Snapshot,
    id: u64,
    t: &Text,
    why: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let edit_id = egui::Id::unique(("flatcraft-text-words", doc_id, id));
    let mut words = t.string.clone();
    let field = WordsField {
        id: edit_id,
        label: WORDS,
        name: WORDS,
        card: WORDS_CARD,
        rows: WORDS_ROWS,
        max_chars: MAX_CHARS,
        why,
    };
    let r = words_field(ui, &field, &mut words);
    // The edit lives in Layout's state: it ends first in a frame where
    // the field has no keys, however it went away.
    if r.has_focus() && edit.as_ref().is_none_or(|e| e.field != edit_id) {
        *edit = Some(text_edit::WordsEdit {
            doc_id,
            id,
            field: edit_id,
            key: text_edit::session_key(doc_id),
            start: t.string.clone(),
            words: t.string.clone(),
            font: t.font.clone(),
            fonts: snap.fonts.clone(),
            shared: None,
        });
    }
    if let Some(e) = edit.as_mut().filter(|e| e.field == edit_id) {
        e.shared = text_edit::shared(snap, Some(id));
        e.font = t.font.clone();
        if r.changed() {
            e.words.clone_from(&words);
            actions.push(Action::run(
                doc_id,
                "object.set_text",
                json!({ "id": id, "text": words, "coalesce_key": e.key }),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_words_box_leaves_room_below_but_shows_four_lines() {
        assert_eq!(most_lines(2000.0, 17.0), metrics::WORDS_MAX_LINES);
        assert_eq!(most_lines(480.0, 17.0), 10);
        assert_eq!(most_lines(100.0, 17.0), metrics::WORDS_MIN_LINES);
        assert_eq!(most_lines(0.0, 17.0), metrics::WORDS_MIN_LINES);
    }
}

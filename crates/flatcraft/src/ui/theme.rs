//! FlatCraft's own colour and size tokens, and how they map onto egui.
//!
//! The colour values come from `DESIGN.md` at the repository root, the one
//! source of FlatCraft's colours for the app, the icon and the website;
//! `tests::theme_matches_design_md` keeps the two the same.

use egui::{Color32, CornerRadius, Stroke, Visuals};

use super::metrics;

/// The brand layer of DESIGN.md: the same in both themes and on the
/// website, the icon and the About banner.
pub mod brand {
    use egui::Color32;

    /// The cutting mat.
    pub const MAT: Color32 = Color32::from_rgb(0x0E, 0x35, 0x33);
    /// The mat in its shadow: the website's dark page.
    pub const MAT_DEEP: Color32 = Color32::from_rgb(0x0A, 0x21, 0x20);
    /// The printed grid of the mat.
    pub const MAT_LINE: Color32 = Color32::from_rgb(0x7F, 0xE0, 0xD2);
    /// Paper on the mat.
    pub const PAPER: Color32 = Color32::from_rgb(0xF3, 0xEC, 0xDD);
    /// Bright paper: the website's light page.
    pub const PAPER_BRIGHT: Color32 = Color32::from_rgb(0xFB, 0xF8, 0xF1);
    /// Neon magenta: the cut, the main button, "Craft" in the wordmark.
    pub const CUT: Color32 = Color32::from_rgb(0xFF, 0x3D, 0x8B);
    /// Teal: Layout.
    pub const PREPARE: Color32 = Color32::from_rgb(0x2B, 0xB3, 0xA3);
}

/// The design tokens of one theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    /// Window background.
    pub bg: Color32,
    /// App bar, ribbon and side panels.
    pub panel: Color32,
    /// Cards, buttons and fields on top of a panel.
    pub surface: Color32,
    /// The collapsed side panels' rails, recessed against the panels. The
    /// title bar and the ribbon's tab bar use it too.
    pub rail: Color32,
    /// The thin line around the ribbon panel and its active tab.
    pub border: Color32,
    /// The edge of a control (a field, a button, a combo box): 3:1 against
    /// the panel, so a control shows where it starts without a fill.
    pub field_border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    /// Teal, the colour of the Layout workspace. Fills, bars and icons;
    /// text in teal is `layout_ink`.
    pub accent_layout: Color32,
    /// Neon magenta, the colour of the Prepare workspace and of the main
    /// button. Fills, bars and icons, used with restraint; text in magenta
    /// is `cut_ink`, text on a magenta fill is `on_cut`. Never a status
    /// colour.
    pub accent_cut: Color32,
    /// Teal for text and thin lines: links, badges. 4.5:1 on the panels.
    pub layout_ink: Color32,
    /// Magenta for text and thin lines. 4.5:1 on the panels.
    pub cut_ink: Color32,
    /// Violet, the colour of the Jobs workspace. Fills, bars and icons;
    /// text in violet is `jobs_ink`. Provisional: the colorize pass picks
    /// the final value.
    pub accent_jobs: Color32,
    /// Violet for text and thin lines. 4.5:1 on the panels. Provisional.
    pub jobs_ink: Color32,
    /// Leather brown, the colour of the Journal. Fills, bars and icons;
    /// text in brown is `journal_ink`. Provisional, as `accent_jobs`.
    pub accent_journal: Color32,
    /// Brown for text and thin lines, 4.5:1 on the panels. Provisional.
    pub journal_ink: Color32,
    /// Steel blue, the colour of Machines. Fills, bars and icons; text in
    /// blue is `machines_ink`. Provisional, as `accent_jobs`.
    pub accent_machines: Color32,
    /// Steel blue for text and thin lines, 4.5:1 on the panels.
    /// Provisional.
    pub machines_ink: Color32,
    /// Olive, the colour of Materials. Fills, bars and icons; text in olive
    /// is `materials_ink`. Provisional, as `accent_jobs`.
    pub accent_materials: Color32,
    /// Olive for text and thin lines, 4.5:1 on the panels. Provisional.
    pub materials_ink: Color32,
    /// Text on a magenta fill (the Send button): a deep magenta, never
    /// white.
    pub on_cut: Color32,
    pub danger: Color32,
    /// Weed paths (the weed box and weed lines) in the Prepare workspace. A
    /// blue, not the Layout teal; see `colour::weed_colour` for the mat.
    pub weed_path: Color32,
    /// Kept material on the canvas (the kept and waste overlay): solid
    /// paper.
    pub kept_paper: Color32,
    /// The light hatch over waste on the canvas, with its alpha.
    pub waste_hatch: Color32,
    /// The rail dot of a job that is ready to cut.
    pub ok: Color32,
    /// The rail dot of a job with warnings.
    pub warn: Color32,
    /// Warning text on a panel, a card or a dialog: an amber dark enough
    /// (light) or bright enough (dark) for 4.5:1. `warn` is for dots,
    /// icons and lines only.
    pub warn_text: Color32,
    /// The dot beside a value that differs from its source (the material
    /// or plotter preset): orange, for the dot only, never for text. A
    /// status colour, not the cut accent.
    pub changed: Color32,
    /// The simulation grade on a panel (not on the mat: the mat picks its
    /// own colours, `colour::deviation_colours`): within the limit,
    /// within twice the limit, beyond.
    pub quality_good: Color32,
    pub quality_warn: Color32,
    pub quality_bad: Color32,
    /// The band at the start of a roll in Prepare, and its arrows and edge.
    /// It says where the cut begins and warns of nothing.
    pub start_band: Color32,
    pub start_band_ink: Color32,
    /// Icons: the paper shapes (the things that get cut) are filled with
    /// `icon_paper` and outlined with `icon_cut`, the part that tells what
    /// happens is `icon_accent`, the rest `icon_ink`.
    pub icon_paper: Color32,
    pub icon_cut: Color32,
    pub icon_accent: Color32,
    pub icon_ink: Color32,
    /// The colours of the steps on the canvas, by
    /// `flatcraft_core::document::StepColour` index. Colour 0 is the cut
    /// colour on the theme's default mat (`colour::CUT_DEEP`); the canvas
    /// draws it with `colour::cut_colour` of the mat in use, so a project
    /// of one step looks as it always did. Each reads at 3:1 on the
    /// default mats and on paper, apart from the selection teal and the
    /// warning amber (`tests/design_rules.rs`).
    pub step_colours: [Color32; flatcraft_core::document::STEP_COLOURS],
    /// The colours the person can pick for the sheet a step is cut from
    /// (`flatcraft_core::document::Step::material_colour`), named by
    /// [`MATERIAL_COLOUR_NAMES`]. The same in both themes. Provisional.
    pub material_colours: [[u8; 3]; 8],
    /// The opacity of the lines of the steps other than the active one,
    /// unless "All steps" shows them all.
    pub other_step_alpha: f32,
    /// Corner radius of the ribbon's buttons, groups and lists, in points.
    pub ribbon_radius: u8,
    /// Corner radius in points.
    pub radius: u8,
}

/// The yellow band at the start of a roll and its ink: the same in both
/// themes.
const START_BAND: Color32 = Color32::from_rgb(0xFF, 0xDA, 0x1F);
const START_BAND_INK: Color32 = Color32::from_rgb(0x14, 0x16, 0x1A);

const fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// The step colours of both themes: both draw on light default mats and
/// light paper, so one set reads in either. Magenta (the cut), blue,
/// green, orange, violet, olive, sky blue, plum and brown.
const STEP_COLOURS: [Color32; flatcraft_core::document::STEP_COLOURS] = [
    rgb(flatcraft_core::colour::CUT_DEEP),
    Color32::from_rgb(0x1E, 0x40, 0xAF),
    Color32::from_rgb(0x2E, 0x7D, 0x32),
    Color32::from_rgb(0xB4, 0x53, 0x09),
    Color32::from_rgb(0x7C, 0x3A, 0xED),
    Color32::from_rgb(0x6B, 0x6B, 0x00),
    Color32::from_rgb(0x03, 0x69, 0xA1),
    Color32::from_rgb(0xA2, 0x1C, 0xAF),
    Color32::from_rgb(0x6B, 0x3A, 0x12),
];

/// The material colours of both themes: the colours sheets of material
/// usually come in. Provisional: the set may change once people use it.
const MATERIAL_COLOURS: [[u8; 3]; 8] = [
    [0xF5, 0xF5, 0xF2],
    [0x1C, 0x1C, 0x1C],
    [0xD6, 0x28, 0x28],
    [0xF4, 0xC4, 0x30],
    [0x2A, 0x9D, 0x4B],
    [0x25, 0x63, 0xC9],
    [0xC9, 0xA4, 0x3A],
    [0xA8, 0xAD, 0xB4],
];

/// The names of the material colours, by index of
/// [`Tokens::material_colours`].
pub const MATERIAL_COLOUR_NAMES: [&str; 8] = [
    "White", "Black", "Red", "Yellow", "Green", "Blue", "Gold", "Silver",
];

/// How strong the other steps' lines are while one step is active.
const OTHER_STEP_ALPHA: f32 = 0.45;

impl Tokens {
    pub const fn dark() -> Self {
        Self {
            bg: Color32::from_rgb(0x0A, 0x0F, 0x14),
            panel: Color32::from_rgb(0x13, 0x18, 0x1E),
            surface: Color32::from_rgb(0x1E, 0x23, 0x2A),
            rail: Color32::from_rgb(0x0F, 0x13, 0x19),
            border: Color32::from_rgb(0x27, 0x2C, 0x32),
            field_border: Color32::from_rgb(0x6B, 0x75, 0x81),
            text: Color32::from_rgb(0xE5, 0xE8, 0xEC),
            text_dim: Color32::from_rgb(0xA0, 0xA5, 0xAC),
            accent_layout: Color32::from_rgb(0x2B, 0xB3, 0xA3),
            accent_cut: Color32::from_rgb(0xFF, 0x3D, 0x8B),
            layout_ink: Color32::from_rgb(0x2B, 0xB3, 0xA3),
            cut_ink: Color32::from_rgb(0xFF, 0x8D, 0xBB),
            accent_jobs: Color32::from_rgb(0x8B, 0x7C, 0xF6),
            jobs_ink: Color32::from_rgb(0xB4, 0xA8, 0xFF),
            accent_journal: Color32::from_rgb(0xB0, 0x89, 0x68),
            journal_ink: Color32::from_rgb(0xD9, 0xB3, 0x8C),
            accent_machines: Color32::from_rgb(0x4F, 0xA8, 0xD8),
            machines_ink: Color32::from_rgb(0x7C, 0xC4, 0xEA),
            accent_materials: Color32::from_rgb(0xA9, 0xB0, 0x4A),
            materials_ink: Color32::from_rgb(0xC4, 0xCB, 0x6B),
            on_cut: Color32::from_rgb(0x2B, 0x06, 0x16),
            danger: Color32::from_rgb(0xE5, 0x48, 0x4D),
            weed_path: rgb(flatcraft_core::colour::WEED_DARK),
            // A very light grey, a touch lighter than the dark default mat,
            // so kept paper stays apart from the mat.
            kept_paper: Color32::from_rgb(0xF6, 0xF7, 0xF9),
            waste_hatch: Color32::from_rgba_unmultiplied_const(0x25, 0x2B, 0x33, 0x66),
            ok: Color32::from_rgb(0x46, 0xC2, 0x7A),
            warn: Color32::from_rgb(0xE8, 0xB2, 0x3A),
            warn_text: Color32::from_rgb(0xF2, 0xB4, 0x5A),
            changed: Color32::from_rgb(0xF0, 0x8A, 0x3C),
            quality_good: Color32::from_rgb(0x3F, 0xB9, 0x50),
            quality_warn: Color32::from_rgb(0xE8, 0xB2, 0x3A),
            quality_bad: Color32::from_rgb(0xE5, 0x48, 0x4D),
            start_band: START_BAND,
            start_band_ink: START_BAND_INK,
            icon_paper: Color32::from_rgb(0xED, 0xF0, 0xF4),
            icon_cut: Color32::from_rgb(0xFF, 0x3D, 0x8B),
            icon_accent: Color32::from_rgb(0x35, 0xC9, 0xB9),
            icon_ink: Color32::from_rgb(0xD2, 0xD8, 0xDF),
            step_colours: STEP_COLOURS,
            material_colours: MATERIAL_COLOURS,
            other_step_alpha: OTHER_STEP_ALPHA,
            ribbon_radius: 2,
            radius: 6,
        }
    }

    pub const fn light() -> Self {
        Self {
            bg: Color32::from_rgb(0xF0, 0xF4, 0xF8),
            panel: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            surface: Color32::from_rgb(0xE9, 0xED, 0xF2),
            rail: Color32::from_rgb(0xEC, 0xF0, 0xF6),
            border: Color32::from_rgb(0xD8, 0xDD, 0xE3),
            field_border: Color32::from_rgb(0x79, 0x80, 0x8A),
            text: Color32::from_rgb(0x17, 0x1B, 0x20),
            text_dim: Color32::from_rgb(0x56, 0x5B, 0x63),
            accent_layout: Color32::from_rgb(0x2B, 0xB3, 0xA3),
            accent_cut: Color32::from_rgb(0xFF, 0x3D, 0x8B),
            layout_ink: Color32::from_rgb(0x0A, 0x74, 0x68),
            cut_ink: Color32::from_rgb(0xB0, 0x14, 0x5A),
            accent_jobs: Color32::from_rgb(0x8B, 0x7C, 0xF6),
            jobs_ink: Color32::from_rgb(0x5B, 0x47, 0xD6),
            accent_journal: Color32::from_rgb(0xB0, 0x89, 0x68),
            journal_ink: Color32::from_rgb(0x7A, 0x52, 0x30),
            accent_machines: Color32::from_rgb(0x4F, 0xA8, 0xD8),
            machines_ink: Color32::from_rgb(0x1B, 0x6B, 0x94),
            accent_materials: Color32::from_rgb(0xA9, 0xB0, 0x4A),
            materials_ink: Color32::from_rgb(0x62, 0x68, 0x0F),
            on_cut: Color32::from_rgb(0x2B, 0x06, 0x16),
            danger: Color32::from_rgb(0xC8, 0x2E, 0x34),
            weed_path: rgb(flatcraft_core::colour::WEED_LIGHT),
            kept_paper: Color32::from_rgb(0xEE, 0xF0, 0xF3),
            waste_hatch: Color32::from_rgba_unmultiplied_const(0x4A, 0x52, 0x5C, 0x80),
            ok: Color32::from_rgb(0x2F, 0x9E, 0x5B),
            warn: Color32::from_rgb(0xD9, 0x9A, 0x1E),
            warn_text: Color32::from_rgb(0x94, 0x52, 0x00),
            changed: Color32::from_rgb(0xC8, 0x5A, 0x0A),
            // Deeper than the dark theme's, so they reach 3:1 on white.
            quality_good: Color32::from_rgb(0x1A, 0x7F, 0x45),
            quality_warn: Color32::from_rgb(0xA8, 0x6A, 0x00),
            quality_bad: Color32::from_rgb(0xC8, 0x2E, 0x34),
            start_band: START_BAND,
            start_band_ink: START_BAND_INK,
            icon_paper: Color32::from_rgb(0xF4, 0xF7, 0xFB),
            icon_cut: Color32::from_rgb(0xB0, 0x14, 0x5A),
            icon_accent: Color32::from_rgb(0x0F, 0x8A, 0x7E),
            icon_ink: Color32::from_rgb(0x35, 0x3E, 0x49),
            step_colours: STEP_COLOURS,
            material_colours: MATERIAL_COLOURS,
            other_step_alpha: OTHER_STEP_ALPHA,
            ribbon_radius: 2,
            radius: 6,
        }
    }

    /// The tokens for a preference value. `system` is the operating
    /// system's appearance, when the window knows it; it only matters for
    /// `Theme::System`, which is dark until the system says otherwise.
    pub const fn for_theme(
        theme: flatcraft_engine::prefs::Theme,
        system: Option<egui::Theme>,
    ) -> Self {
        use flatcraft_engine::prefs::Theme;
        match (theme, system) {
            (Theme::Light, _) | (Theme::System, Some(egui::Theme::Light)) => Self::light(),
            (Theme::Dark, _) | (Theme::System, _) => Self::dark(),
        }
    }

    /// The tokens of the theme `visuals` belong to.
    pub fn of(visuals: &Visuals) -> Self {
        if visuals.dark_mode {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn is_dark(&self) -> bool {
        self.bg.r() < 0x80
    }

    /// The fill and the text of a teal main button (a dialog's OK): the
    /// teal with dark text in the dark theme, the teal ink with white
    /// text in the light one, 4.5:1 either way.
    pub fn prepare_button(&self) -> (Color32, Color32) {
        if self.is_dark() {
            (self.accent_layout, self.bg)
        } else {
            (self.layout_ink, Color32::WHITE)
        }
    }

    /// The fill and the text of the magenta main button (Send).
    pub fn cut_button(&self) -> (Color32, Color32) {
        (self.accent_cut, self.on_cut)
    }
}

/// Installs the tokens as the egui style of the context. Both themes get
/// their style, so a system appearance change restyles at once. With
/// `follow_system` egui's own preference is System too, so the window
/// frame follows the operating system and reports its changes; otherwise
/// the theme of `t` is forced.
pub fn apply(ctx: &egui::Context, t: &Tokens, follow_system: bool) {
    let other = if t.is_dark() {
        Tokens::light()
    } else {
        Tokens::dark()
    };
    install(ctx, &other);
    let theme = install(ctx, t);
    if follow_system {
        ctx.set_theme(egui::ThemePreference::System);
    } else {
        ctx.set_theme(theme);
    }
}

/// Sets the visuals and spacing of the theme that `t` belongs to.
fn install(ctx: &egui::Context, t: &Tokens) -> egui::Theme {
    let mut visuals = if t.is_dark() {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    let radius = CornerRadius::same(t.radius);
    visuals.panel_fill = t.panel;
    visuals.window_fill = t.panel;
    visuals.extreme_bg_color = t.bg;
    visuals.faint_bg_color = t.surface;
    visuals.override_text_color = Some(t.text);
    visuals.hyperlink_color = t.layout_ink;
    visuals.error_fg_color = t.danger;
    visuals.warn_fg_color = t.warn_text;
    visuals.selection.bg_fill = t.accent_layout.gamma_multiply(0.45);
    // The ink, not the fill: the stroke is the text of a selected item
    // and the outline of a focused field.
    visuals.selection.stroke = Stroke::new(1.0, t.layout_ink);
    visuals.window_corner_radius = radius;
    visuals.menu_corner_radius = radius;
    for w in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        w.corner_radius = radius;
    }
    visuals.widgets.noninteractive.bg_fill = t.panel;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, t.text);
    visuals.widgets.inactive.bg_fill = t.surface;
    visuals.widgets.inactive.weak_bg_fill = t.surface;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, t.text);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5, t.text);
    visuals.widgets.active.fg_stroke = Stroke::new(2.0, t.text);
    // Control edges at 3:1, so a field or a button shows where it starts;
    // a hovered or pressed one gets a stronger edge, never a weaker one.
    // The non-interactive stroke stays: separators and windows use it.
    edges(&mut visuals, &t);

    let theme = if t.is_dark() {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_visuals_of(theme, visuals);
    ctx.style_mut_of(theme, |style| {
        style.spacing.item_spacing = metrics::ITEM_SPACING;
        style.spacing.button_padding = metrics::BUTTON_PADDING;
        style.spacing.window_margin = egui::Margin::same(metrics::WINDOW_MARGIN as i8);
        style.spacing.menu_margin = egui::Margin::same(metrics::WINDOW_MARGIN as i8);
        style
            .text_styles
            .insert(egui::TextStyle::Small, metrics::small());
    });
    theme
}

fn edges(visuals: &mut Visuals, t: &Tokens) {
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, t.field_border);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, t.field_border);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, t.text_dim);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, t.text);
}

/// The control edges for a field in a list: egui's menu style takes them
/// away.
pub fn field_edges(visuals: &mut Visuals) {
    edges(visuals, &Tokens::of(visuals));
}

/// The Prepare workspace's active states: a selected toggle, a picked list
/// entry and a focused field take the cut magenta, not the Layout teal.
pub fn cut_selection(visuals: &mut Visuals) {
    let t = Tokens::of(visuals);
    visuals.selection.bg_fill = t.accent_cut.gamma_multiply(0.30);
    visuals.selection.stroke = Stroke::new(1.0, t.cut_ink);
}

/// The ribbon's tighter look: small corners and less padding, so the
/// groups use their room. Applied to the ribbon and to its lists.
pub fn tight(style: &mut egui::Style) {
    let t = Tokens::of(&style.visuals);
    let radius = CornerRadius::same(t.ribbon_radius);
    let v = &mut style.visuals;
    v.menu_corner_radius = radius;
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = radius;
    }
    style.spacing.button_padding = metrics::TIGHT_BUTTON_PADDING;
}

/// [`tight`] on top of egui's menu style, for the ribbon's lists.
pub fn tight_menu(style: &mut egui::Style) {
    egui::containers::menu::menu_style(style);
    tight(style);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance.
    fn luminance(c: Color32) -> f64 {
        let ch = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn icon_colours_keep_contrast_in_both_themes() {
        for t in [Tokens::dark(), Tokens::light()] {
            // Lines against the panel the icons sit on: 3:1 for graphics.
            for c in [t.icon_ink, t.icon_accent, t.icon_cut] {
                assert!(contrast(c, t.panel) >= 3.0, "{c:?} on {:?}", t.panel);
            }
            // The cut line must show against the paper it outlines.
            assert!(contrast(t.icon_cut, t.icon_paper) >= 2.0);
        }
    }

    /// The arrows read on the band at the start of a roll, and the band
    /// stands apart from what lies around it (the canvas, the default mats
    /// and their margin) and from the warning amber.
    #[test]
    fn the_start_band_reads_and_stands_apart() {
        use flatcraft_core::colour::{difference, margin_colour};
        let of = |c: Color32| [c.r(), c.g(), c.b()];
        let prefs = flatcraft_engine::prefs::Preferences::default();
        for (t, mat) in [
            (Tokens::dark(), prefs.mat_color_dark),
            (Tokens::light(), prefs.mat_color_light),
        ] {
            assert!(contrast(t.start_band_ink, t.start_band) >= 7.0);
            for ground in [of(t.bg), mat, margin_colour(mat)] {
                let d = difference(of(t.start_band), ground);
                assert!(d >= 25.0, "on {ground:?}: {d:.1}");
            }
            for warn in [t.warn, t.warn_text, t.quality_warn, t.changed] {
                let d = difference(of(t.start_band), of(warn));
                assert!(d >= 10.0, "beside {warn:?}: {d:.1}");
            }
        }
    }

    /// The change dot reads at 3:1 (graphics) on the panel and the
    /// surface in both themes.
    #[test]
    fn the_change_dot_reads_on_the_panel() {
        for t in [Tokens::dark(), Tokens::light()] {
            for bg in [t.panel, t.surface] {
                let c = contrast(t.changed, bg);
                assert!(c >= 3.0, "{:?} on {bg:?}: {c:.2}", t.changed);
            }
        }
    }

    /// Warning text reads at 4.5:1 (WCAG AA for text) on the window, the
    /// panels and the cards in both themes.
    #[test]
    fn warning_text_reads_on_every_surface() {
        for t in [Tokens::dark(), Tokens::light()] {
            for bg in [t.bg, t.panel, t.surface] {
                let c = contrast(t.warn_text, bg);
                assert!(c >= 4.5, "{:?} on {bg:?}: {c:.2}", t.warn_text);
            }
        }
    }

    /// The grade dots read at 3:1 (graphics) on the panel and on the
    /// card fill of the compare row in use, in both themes. Grade text is
    /// drawn in the text colour.
    #[test]
    fn quality_colours_read_on_the_panel() {
        for t in [Tokens::dark(), Tokens::light()] {
            for c in [t.quality_good, t.quality_warn, t.quality_bad] {
                for bg in [t.panel, t.surface] {
                    assert!(contrast(c, bg) >= 3.0, "{c:?} on {bg:?}");
                }
            }
        }
    }

    /// Weed paths read at 3:1 or better on the paper mat, a dark vinyl
    /// mat and the canvas of their theme, in the colour the canvas picks
    /// (`weed_colour`), and they are blue: neither the Layout teal nor
    /// the cut magenta.
    #[test]
    fn weed_paths_read_on_the_mats_and_the_canvas() {
        use flatcraft_core::colour::{cut_colour, weed_colour};
        let paper = flatcraft_device::DEFAULT_MAT_COLOR_LIGHT;
        // A dark vinyl backing used as a mat colour (no preset has one).
        let vinyl = [0x33, 0x37, 0x3C];
        let raw = |c: Color32| [c.r(), c.g(), c.b()];
        for t in [Tokens::dark(), Tokens::light()] {
            let own = raw(t.weed_path);
            for mat in [
                paper,
                flatcraft_device::DEFAULT_MAT_COLOR_LIGHT,
                flatcraft_device::DEFAULT_MAT_COLOR_DARK,
                [0xFB, 0xF4, 0xE4],
                vinyl,
            ] {
                let c = super::rgb(weed_colour(mat, own));
                assert!(contrast(c, super::rgb(mat)) >= 3.0, "{c:?} on {mat:?}");
                assert_ne!(c, super::rgb(cut_colour(mat)));
            }
            // The theme's own blue on the paper mat and on its canvas.
            assert_eq!(weed_colour(paper, own), own);
            assert!(
                contrast(t.weed_path, t.bg) >= 3.0,
                "{:?} on {:?}",
                t.weed_path,
                t.bg
            );
            // Blue: blue leads.
            assert!(t.weed_path.b() > t.weed_path.g() && t.weed_path.b() > t.weed_path.r());
            // Hue in degrees: the teal sits near 173, the blues past 210.
            let hue = |c: Color32| {
                let (r, g, b) = (f64::from(c.r()), f64::from(c.g()), f64::from(c.b()));
                let (max, min) = (r.max(g).max(b), r.min(g).min(b));
                let h = if max == b {
                    4.0 + (r - g) / (max - min)
                } else if max == g {
                    2.0 + (b - r) / (max - min)
                } else {
                    ((g - b) / (max - min)).rem_euclid(6.0)
                };
                h * 60.0
            };
            let apart = (hue(t.weed_path) - hue(t.accent_layout)).abs();
            assert!(apart >= 30.0, "only {apart} degrees from the Layout teal");
        }
    }

    /// The icons keep their own cool paper white; the mat is white (light) or a dimmed
    /// grey (dark) by default, and kept paper stays apart from either.
    #[test]
    fn kept_paper_differs_from_white_mat() {
        use flatcraft_device::{DEFAULT_MAT_COLOR_DARK, DEFAULT_MAT_COLOR_LIGHT};
        let raw = |c: Color32| [c.r(), c.g(), c.b()];
        assert_ne!(DEFAULT_MAT_COLOR_LIGHT, [0xF4, 0xF7, 0xFB]);
        for (t, mat) in [
            (Tokens::light(), DEFAULT_MAT_COLOR_LIGHT),
            (Tokens::dark(), DEFAULT_MAT_COLOR_DARK),
        ] {
            let kept = raw(t.kept_paper);
            assert_ne!(kept, mat);
            // Visible next to the mat, not only different: a ratio the eye sees.
            let ratio = contrast(t.kept_paper, super::rgb(mat));
            assert!(
                ratio >= 1.08,
                "kept paper only {ratio:.3}:1 against the mat"
            );
        }
        assert_eq!(
            Tokens::light().icon_paper,
            Color32::from_rgb(0xF4, 0xF7, 0xFB)
        );
    }

    #[test]
    fn corner_radii() {
        // Fields and cards 6 pt, the ribbon 2 pt, in both themes.
        for t in [Tokens::dark(), Tokens::light()] {
            assert_eq!(t.radius, 6);
            assert_eq!(t.ribbon_radius, 2);
        }
    }

    /// The provisional Jobs violet: its ink reads at 4.5:1 on the panels,
    /// and its accent is no other workspace's colour, no weed blue and no
    /// status colour.
    #[test]
    fn the_jobs_colours_read_and_stand_apart() {
        for t in [Tokens::dark(), Tokens::light()] {
            assert!(
                contrast(t.jobs_ink, t.panel) >= 4.5,
                "{:?} on {:?}",
                t.jobs_ink,
                t.panel
            );
            for other in [
                t.accent_layout,
                t.accent_cut,
                t.weed_path,
                t.danger,
                t.ok,
                t.warn,
                t.warn_text,
                t.changed,
                t.quality_good,
                t.quality_warn,
                t.quality_bad,
            ] {
                assert_ne!(t.accent_jobs, other);
            }
        }
    }

    /// The provisional leather brown of the Journal, as the Jobs violet: the
    /// ink reads on the panels, and the accent is nobody else's colour.
    #[test]
    fn the_journal_colours_read_and_stand_apart() {
        for t in [Tokens::dark(), Tokens::light()] {
            assert_eq!(t.accent_journal, Color32::from_rgb(0xB0, 0x89, 0x68));
            assert!(
                contrast(t.journal_ink, t.panel) >= 4.5,
                "{:?} on {:?}",
                t.journal_ink,
                t.panel
            );
            for other in [
                t.accent_layout,
                t.accent_cut,
                t.accent_jobs,
                t.weed_path,
                t.danger,
                t.ok,
                t.warn,
                t.warn_text,
                t.changed,
                t.quality_good,
                t.quality_warn,
                t.quality_bad,
            ] {
                assert_ne!(t.accent_journal, other);
            }
        }
    }

    /// The provisional steel blue of Machines, as the Jobs violet: the ink
    /// reads on the panels, and the accent is nobody else's colour.
    #[test]
    fn the_machines_colours_read_and_stand_apart() {
        for t in [Tokens::dark(), Tokens::light()] {
            assert_eq!(t.accent_machines, Color32::from_rgb(0x4F, 0xA8, 0xD8));
            assert!(
                contrast(t.machines_ink, t.panel) >= 4.5,
                "{:?} on {:?}",
                t.machines_ink,
                t.panel
            );
            for other in [
                t.accent_layout,
                t.accent_cut,
                t.accent_jobs,
                t.accent_journal,
                t.weed_path,
                t.danger,
                t.ok,
                t.warn,
                t.warn_text,
                t.changed,
                t.quality_good,
                t.quality_warn,
                t.quality_bad,
            ] {
                assert_ne!(t.accent_machines, other);
            }
        }
    }

    /// The provisional olive of Materials, as the Jobs violet: the ink
    /// reads on the panels, and the accent stands apart from every other
    /// accent and every status colour.
    #[test]
    fn the_materials_colours_read_and_stand_apart() {
        for t in [Tokens::dark(), Tokens::light()] {
            assert_eq!(t.accent_materials, Color32::from_rgb(0xA9, 0xB0, 0x4A));
            assert!(
                contrast(t.materials_ink, t.panel) >= 4.5,
                "{:?} on {:?}",
                t.materials_ink,
                t.panel
            );
            for other in [
                t.accent_layout,
                t.accent_cut,
                t.accent_jobs,
                t.accent_journal,
                t.accent_machines,
                t.weed_path,
                t.danger,
                t.ok,
                t.warn,
                t.warn_text,
                t.changed,
                t.quality_good,
                t.quality_warn,
                t.quality_bad,
            ] {
                let away = |i: usize| t.accent_materials[i].abs_diff(other[i]);
                assert!((0..3).any(|i| away(i) >= 0x20), "too near {other:?}");
            }
        }
    }

    #[test]
    fn token_values() {
        let d = Tokens::dark();
        assert_eq!(d.bg, Color32::from_rgb(0x0A, 0x0F, 0x14));
        assert_eq!(d.accent_layout, brand::PREPARE);
        assert_eq!(d.accent_cut, brand::CUT);
        assert_eq!(Tokens::light().accent_cut, brand::CUT);
        assert_eq!(d.radius, 6);
        assert!(d.is_dark());
        assert!(!Tokens::light().is_dark());
    }

    /// Every colour token by its name in DESIGN.md. The pattern names
    /// every field, so a new token does not compile until it is listed
    /// here, and then the test asks for its row in DESIGN.md.
    fn named(t: &Tokens) -> Vec<(&'static str, Color32)> {
        let Tokens {
            bg,
            panel,
            surface,
            rail,
            border,
            field_border,
            text,
            text_dim,
            accent_layout,
            accent_cut,
            layout_ink,
            cut_ink,
            accent_jobs,
            jobs_ink,
            accent_journal,
            journal_ink,
            accent_machines,
            machines_ink,
            accent_materials,
            materials_ink,
            on_cut,
            danger,
            weed_path,
            kept_paper,
            waste_hatch,
            ok,
            warn,
            warn_text,
            changed,
            quality_good,
            quality_warn,
            quality_bad,
            start_band,
            start_band_ink,
            icon_paper,
            icon_cut,
            icon_accent,
            icon_ink,
            // A palette of its own: the step colour table of DESIGN.md.
            step_colours: _,
            // A palette of its own: the material colour table of DESIGN.md.
            material_colours: _,
            other_step_alpha: _,
            ribbon_radius: _,
            radius: _,
        } = *t;
        vec![
            ("bg", bg),
            ("panel", panel),
            ("surface", surface),
            ("rail", rail),
            ("border", border),
            ("field_border", field_border),
            ("text", text),
            ("text_dim", text_dim),
            ("accent_layout", accent_layout),
            ("accent_cut", accent_cut),
            ("layout_ink", layout_ink),
            ("cut_ink", cut_ink),
            ("accent_jobs", accent_jobs),
            ("jobs_ink", jobs_ink),
            ("accent_journal", accent_journal),
            ("journal_ink", journal_ink),
            ("accent_machines", accent_machines),
            ("machines_ink", machines_ink),
            ("accent_materials", accent_materials),
            ("materials_ink", materials_ink),
            ("on_cut", on_cut),
            ("danger", danger),
            ("weed_path", weed_path),
            ("kept_paper", kept_paper),
            ("waste_hatch", waste_hatch),
            ("ok", ok),
            ("warn", warn),
            ("warn_text", warn_text),
            ("changed", changed),
            ("quality_good", quality_good),
            ("quality_warn", quality_warn),
            ("quality_bad", quality_bad),
            ("start_band", start_band),
            ("start_band_ink", start_band_ink),
            ("icon_paper", icon_paper),
            ("icon_cut", icon_cut),
            ("icon_accent", icon_accent),
            ("icon_ink", icon_ink),
        ]
    }

    const DESIGN_MD: &str = include_str!("../../../../DESIGN.md");
    const SITE_CSS: &str = include_str!("../../../../site/assets/css/site.css");

    /// "#RRGGBB" or "#RRGGBBAA" (unmultiplied alpha).
    fn hex(s: &str) -> Color32 {
        let s = s.trim().trim_start_matches('#');
        let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap();
        match s.len() {
            6 => Color32::from_rgb(b(0), b(2), b(4)),
            8 => Color32::from_rgba_unmultiplied(b(0), b(2), b(4), b(6)),
            _ => panic!("not a colour: {s}"),
        }
    }

    /// The rows of the DESIGN.md table whose head starts with `head`: the
    /// token name (without its backticks) and the other cells.
    fn table(head: &str) -> Vec<(String, Vec<String>)> {
        let mut rows = Vec::new();
        let mut inside = false;
        for line in DESIGN_MD.lines() {
            let line = line.trim();
            if !line.starts_with('|') {
                inside = false;
                continue;
            }
            let cells: Vec<String> = line
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect();
            if cells[0] == head {
                inside = true;
                continue;
            }
            if inside && !cells[0].starts_with("---") {
                rows.push((cells[0].trim_matches('`').to_string(), cells[1..].to_vec()));
            }
        }
        assert!(!rows.is_empty(), "no table {head} in DESIGN.md");
        rows
    }

    /// DESIGN.md is the one source of the colours: every token of both
    /// themes has its row there with the same value, every row names a
    /// token, and the brand rows are the brand constants, the core's cut
    /// colours and the themes' accents.
    #[test]
    fn theme_matches_design_md() {
        let rows = table("App token");
        let (dark, light) = (named(&Tokens::dark()), named(&Tokens::light()));
        for ((name, d), (_, l)) in dark.iter().zip(&light) {
            let Some((_, cells)) = rows.iter().find(|(n, _)| n == name) else {
                panic!("DESIGN.md has no row for {name}");
            };
            assert_eq!(hex(&cells[0]), *d, "dark {name}");
            assert_eq!(hex(&cells[1]), *l, "light {name}");
        }
        for (name, _) in &rows {
            assert!(
                dark.iter().any(|(n, _)| n == name),
                "DESIGN.md row {name} is no token"
            );
        }
        let rgb = |c: [u8; 3]| super::rgb(c);
        let brand: [(&str, Color32); 9] = [
            ("mat", brand::MAT),
            ("mat-deep", brand::MAT_DEEP),
            ("mat-line", brand::MAT_LINE),
            ("paper", brand::PAPER),
            ("paper-bright", brand::PAPER_BRIGHT),
            ("cut", brand::CUT),
            ("prepare", brand::PREPARE),
            ("cut-on-mat", rgb(flatcraft_core::colour::CUT_BRIGHT)),
            ("cut-on-paper", rgb(flatcraft_core::colour::CUT_DEEP)),
        ];
        let rows = table("Brand token");
        assert_eq!(rows.len(), brand.len(), "DESIGN.md brand rows");
        for (name, c) in brand {
            let Some((_, cells)) = rows.iter().find(|(n, _)| n == name) else {
                panic!("DESIGN.md has no brand row {name}");
            };
            assert_eq!(hex(&cells[0]), c, "brand {name}");
        }
        // The cut on a light mat is the light theme's magenta ink.
        assert_eq!(
            rgb(flatcraft_core::colour::CUT_DEEP),
            Tokens::light().cut_ink
        );
    }

    /// The step colours are the ones DESIGN.md lists, in both themes.
    #[test]
    fn step_colours_match_design_md() {
        let rows = table("Step colour");
        assert_eq!(rows.len(), flatcraft_core::document::STEP_COLOURS);
        for t in [Tokens::dark(), Tokens::light()] {
            for (i, (name, cells)) in rows.iter().enumerate() {
                assert_eq!(*name, i.to_string());
                assert_eq!(hex(&cells[0]), t.step_colours[i], "step colour {i}");
            }
        }
    }

    /// The swatches in Manage materials and the steps of a split design call
    /// the same colour by the same name.
    #[test]
    fn the_swatches_have_the_names_of_the_colours() {
        for t in [Tokens::dark(), Tokens::light()] {
            for (c, want) in t.material_colours.into_iter().zip(MATERIAL_COLOUR_NAMES) {
                assert_eq!(flatcraft_core::colour::name(c), want, "{c:?}");
            }
        }
    }

    /// The material colours are the ones DESIGN.md lists, with their
    /// names, in both themes.
    #[test]
    fn material_colours_match_design_md() {
        let rows = table("Material colour");
        assert_eq!(rows.len(), super::MATERIAL_COLOUR_NAMES.len());
        for t in [Tokens::dark(), Tokens::light()] {
            assert_eq!(t.material_colours.len(), rows.len());
            for (i, (name, cells)) in rows.iter().enumerate() {
                assert_eq!(*name, super::MATERIAL_COLOUR_NAMES[i], "name {i}");
                assert_eq!(
                    hex(&cells[0]),
                    super::rgb(t.material_colours[i]),
                    "material colour {name}"
                );
            }
        }
    }

    /// The website uses the same brand values.
    #[test]
    fn site_css_uses_the_brand() {
        let l = Tokens::light();
        let d = Tokens::dark();
        let css = |c: Color32| format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
        for (var, c) in [
            ("--cut", brand::CUT),
            ("--on-cut", l.on_cut),
            ("--cut-ink", l.cut_ink),
            ("--cut-ink", d.cut_ink),
            ("--accent", l.layout_ink),
            ("--accent", brand::MAT_LINE),
            ("--accent-fill", brand::PREPARE),
            ("--mat-line", brand::MAT_LINE),
            // The pages use the app's slate neutrals.
            ("--bg", l.bg),
            ("--bg", d.bg),
            ("--surface-alt", l.surface),
            ("--surface", d.panel),
            ("--line", l.border),
            ("--line", d.border),
            ("--text", l.text),
            ("--text", d.text),
            ("--text-dim", l.text_dim),
            ("--text-dim", d.text_dim),
            ("--cut-on-mat", rgb_c(flatcraft_core::colour::CUT_BRIGHT)),
            ("--border", l.field_border),
            ("--border", d.field_border),
        ] {
            let line = format!("{var}: {};", css(c));
            assert!(SITE_CSS.contains(&line), "site.css has no `{line}`");
        }
    }

    fn rgb_c(c: [u8; 3]) -> Color32 {
        super::rgb(c)
    }

    /// A control's edge reads at 3:1 (WCAG non-text contrast) against the
    /// panel, the window and the card it sits on, in both themes, and egui
    /// draws the resting, hovered and pressed edges with it.
    #[test]
    fn control_boundaries_reach_three_to_one() {
        let ctx = egui::Context::default();
        for t in [Tokens::dark(), Tokens::light()] {
            for bg in [t.panel, t.bg, t.surface] {
                let c = contrast(t.field_border, bg);
                assert!(c >= 3.0, "{:?} on {bg:?}: {c:.2}", t.field_border);
            }
            install(&ctx, &t);
            let theme = if t.is_dark() {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            };
            let style = ctx.style_of(theme);
            let w = &style.visuals.widgets;
            for (what, v) in [
                ("inactive", &w.inactive),
                ("hovered", &w.hovered),
                ("active", &w.active),
                ("open", &w.open),
            ] {
                let c = contrast(v.bg_stroke.color, t.panel);
                assert!(c >= 3.0, "{what} edge {:?}: {c:.2}", v.bg_stroke.color);
                assert!(v.bg_stroke.width >= 1.0, "{what} edge width");
            }
        }
    }

    /// Accent text (links, badges, magenta words) and the text on the
    /// accent buttons read at 4.5:1 in the light theme, and in the dark
    /// one too. The cut magenta on a dark mat reads at 4.5:1 there.
    #[test]
    fn accent_text_reaches_four_and_a_half_on_light() {
        for t in [Tokens::light(), Tokens::dark()] {
            for ink in [t.layout_ink, t.cut_ink] {
                for bg in [t.bg, t.panel, t.surface] {
                    let c = contrast(ink, bg);
                    assert!(c >= 4.5, "{ink:?} on {bg:?}: {c:.2}");
                }
            }
            for (fill, ink) in [t.cut_button(), t.prepare_button()] {
                let c = contrast(ink, fill);
                assert!(c >= 4.5, "{ink:?} on {fill:?}: {c:.2}");
            }
        }
        let on_mat = rgb_c(flatcraft_core::colour::CUT_BRIGHT);
        for mat in [brand::MAT, brand::MAT_DEEP] {
            let c = contrast(on_mat, mat);
            assert!(c >= 4.5, "cut on the mat {mat:?}: {c:.2}");
        }
        // Links in egui's own widgets use the teal ink.
        let ctx = egui::Context::default();
        for t in [Tokens::light(), Tokens::dark()] {
            let theme = install(&ctx, &t);
            assert_eq!(ctx.style_of(theme).visuals.hyperlink_color, t.layout_ink);
        }
    }

    /// The cut magenta means the cut and the main action, never a status:
    /// no status colour of either theme is a magenta token, and egui's own
    /// warning colour is the warning amber.
    #[test]
    fn cut_accent_is_no_status_colour() {
        let ctx = egui::Context::default();
        for t in [Tokens::dark(), Tokens::light()] {
            let status = [
                t.ok,
                t.warn,
                t.warn_text,
                t.changed,
                t.danger,
                t.quality_good,
                t.quality_warn,
                t.quality_bad,
            ];
            for cut in [t.accent_cut, t.cut_ink, t.icon_cut, t.accent_layout] {
                assert!(!status.contains(&cut), "{cut:?} is a status colour");
            }
            assert_ne!(t.quality_warn, t.accent_cut);
            let theme = install(&ctx, &t);
            let v = &ctx.style_of(theme).visuals;
            assert_eq!(v.warn_fg_color, t.warn_text);
            assert_eq!(v.error_fg_color, t.danger);
        }
    }
}

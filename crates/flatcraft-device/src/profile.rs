//! Plotter profile types.

use flatcraft_core::geometry::RingDirection;
use kurbo::{Point, Rect};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpglDialect {
    Cameo12,
    Cameo3Plus,
    Cameo4Plus,
}

/// The HPGL flavour a machine reads. All write the core commands `IN`,
/// `SP`, `PU`, `PD` and `PA` (see `docs/protocol/hpgl.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HpglVariant {
    /// No pen select.
    Plain,
    /// Selects pen 1 with `SP1;` at the start.
    PenSelect,
    /// One command per line, each ending with LF.
    LinePerCommand,
    /// The Jinka page form: `PU` and `PD` with one point each, ending with
    /// the `PU` of the end, `PG;` and CR LF. Takes no speed.
    JinkaPage,
    /// One command per line, each ending with CR LF.
    LinePerCommandCrLf,
    /// One command per line (LF), ending with the Vevor padding.
    LinePerCommandPadded,
}

impl HpglVariant {
    /// Every form, in the order the window lists them.
    pub const ALL: [HpglVariant; 6] = [
        HpglVariant::Plain,
        HpglVariant::PenSelect,
        HpglVariant::LinePerCommand,
        HpglVariant::JinkaPage,
        HpglVariant::LinePerCommandCrLf,
        HpglVariant::LinePerCommandPadded,
    ];

    /// The name of the form in the window.
    pub fn label(self) -> &'static str {
        match self {
            HpglVariant::Plain => "Plain",
            HpglVariant::PenSelect => "With pen select",
            HpglVariant::LinePerCommand => "One command per line",
            HpglVariant::JinkaPage => "Jinka form (ends with PG)",
            HpglVariant::LinePerCommandCrLf => "One command per line, CR LF",
            HpglVariant::LinePerCommandPadded => "One command per line, Vevor end",
        }
    }
}

/// How an HPGL job is cut into USB writes (`driving-hpgl.md` section 3):
/// at most `max_write` bytes a write, and `pause_ms` between writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HpglPacing {
    pub max_write: u16,
    pub pause_ms: u16,
}

impl Default for HpglPacing {
    /// One full-speed USB packet, no pause (hpgl.md section 10).
    fn default() -> Self {
        HpglPacing {
            max_write: 64,
            pause_ms: 0,
        }
    }
}

impl HpglPacing {
    /// True for the default pacing, which a saved preset leaves out.
    pub fn is_default(&self) -> bool {
        *self == HpglPacing::default()
    }
}

/// The write sizes a preset may give its pacing, in bytes.
pub const HPGL_MAX_WRITE_RANGE: [u16; 2] = [1, 4096];
/// The pauses a preset may give its pacing, in ms.
pub const HPGL_PAUSE_MS_RANGE: [u16; 2] = [0, 1000];

/// HPGL device units per millimetre (0.025 mm a unit).
pub const HPGL_UNITS_PER_MM: f64 = 40.0;

/// The refusal of an HPGL profile whose units per mm are not
/// [`HPGL_UNITS_PER_MM`].
pub(crate) fn hpgl_units_error(got: f64) -> String {
    format!(
        "an HPGL machine has 40 device units per mm (got {got}); calibrate with the x and y scale"
    )
}

/// The range FlatCraft allows for the HPGL speed (`VS`).
pub const HPGL_SPEED_RANGE: [u16; 2] = [1, 1000];

/// Checks the HPGL speed (hpgl.md sections 5 and 10): the Jinka form takes
/// none; a `vs_range` lies in [`HPGL_SPEED_RANGE`], low end first; a speed
/// lies in [`HPGL_SPEED_RANGE`] and in the `vs_range` when there is one;
/// over USB (`usb`) a speed needs a `vs_range`. Never clamps.
fn check_hpgl_speed(
    variant: HpglVariant,
    speed: Option<u16>,
    vs_range: Option<[u16; 2]>,
    usb: bool,
) -> Result<(), String> {
    let [min, max] = HPGL_SPEED_RANGE;
    if variant == HpglVariant::JinkaPage
        && let Some(v) = speed
    {
        return Err(format!(
            "the Jinka form takes its speed from the cutter's panel: remove the speed (VS) (got {v})"
        ));
    }
    if let Some([lo, hi]) = vs_range
        && !(min <= lo && lo <= hi && hi <= max)
    {
        return Err(format!(
            "the HPGL speed range (vs_range) must lie within {min} to {max}, low end first (got [{lo}, {hi}])"
        ));
    }
    let Some(v) = speed else {
        return Ok(());
    };
    if !(min..=max).contains(&v) {
        return Err(format!(
            "the HPGL speed (VS) must be {min} to {max} (got {v})"
        ));
    }
    match vs_range {
        Some([lo, hi]) if !(lo..=hi).contains(&v) => Err(format!(
            "the HPGL speed (VS) must be {lo} to {hi} on this cutter (got {v})"
        )),
        None if usb => Err(format!(
            "an HPGL speed (VS) over USB needs the speed range of the cutter (vs_range): remove the speed or set vs_range (got {v})"
        )),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Protocol {
    Gpgl {
        dialect: GpglDialect,
    },
    /// HPGL, written to a `.plt` file or sent over USB to a printer-class
    /// cutter. `speed` is the optional `VS` value; without it no `VS` is
    /// written. `swap_xy` writes each point `Y,X`; `pacing` cuts a USB job
    /// into writes; `vs_range` is the speed range the cutter takes, needed
    /// for a speed over USB. Presets of 0.2 have none of the three.
    Hpgl {
        variant: HpglVariant,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speed: Option<u16>,
        #[serde(default, skip_serializing_if = "is_false")]
        swap_xy: bool,
        #[serde(default, skip_serializing_if = "HpglPacing::is_default")]
        pacing: HpglPacing,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vs_range: Option<[u16; 2]>,
    },
    /// A file for another program's cutting software (SVG or DXF), not a
    /// plotter language.
    Export {
        format: ExportFile,
        flavour: ExportFlavour,
    },
}

/// The plotter language a job is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobLanguage {
    Gpgl(GpglDialect),
    Hpgl(HpglVariant),
}

impl Protocol {
    /// The plotter language of this protocol; `None` for an export file.
    pub fn language(&self) -> Option<JobLanguage> {
        match *self {
            Protocol::Gpgl { dialect } => Some(JobLanguage::Gpgl(dialect)),
            Protocol::Hpgl { variant, .. } => Some(JobLanguage::Hpgl(variant)),
            Protocol::Export { .. } => None,
        }
    }
}

/// The file format an export machine writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFile {
    Svg,
    Dxf,
}

/// What the exported shapes are: thin outlines to cut along, or filled
/// shapes (Cricut Design Space cuts the edge of a filled shape).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFlavour {
    Outlines,
    FilledShapes,
}

/// How jobs reach the plotter. A `File` transport writes to the output
/// folder of the preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum TransportSpec {
    Usb {
        vid: u16,
        pid: u16,
    },
    File {
        extension: String,
    },
    /// The test machine: a developer-only machine that plays the job
    /// without writing or cutting anything. Shipped in `test-machine.toml`.
    Test,
    /// The simulator: the job is planned and simulated, never written or
    /// cut. Only the synthetic `simulator:<id>` profiles of the store have
    /// it ([`simulator_id`]); a preset file that sets it is refused and it
    /// is never saved.
    Simulator,
}

/// The id prefix of the synthetic simulator profiles: `simulator:<plotter id>`
/// imitates the plotter `<plotter id>`. Preset ids never contain `:`, so it
/// cannot clash with a saved preset.
pub const SIMULATOR_PREFIX: &str = "simulator:";

/// The id of the simulator that imitates the plotter `plotter_id`.
pub fn simulator_id(plotter_id: &str) -> String {
    format!("{SIMULATOR_PREFIX}{plotter_id}")
}

/// The id of the plotter the simulator `id` imitates; `None` when `id` is
/// not a simulator id.
pub fn imitated(id: &str) -> Option<&str> {
    id.strip_prefix(SIMULATOR_PREFIX)
        .filter(|rest| !rest.is_empty())
}

/// The plotter behind `id`: the imitated plotter of a simulator, else `id`
/// itself. Whatever is keyed by plotter (your settings, presets to
/// edit, the last good cut) treats a simulator as its plotter.
pub fn imitated_or_self(id: &str) -> &str {
    imitated(id).unwrap_or(id)
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum KnifeCompensation {
    Firmware {
        fc: u16,
    },
    Host {
        offset_mm: f64,
        pivot_threshold_deg: f64,
    },
    #[default]
    None,
}

impl KnifeCompensation {
    /// The FC value for the emitter. Only firmware compensation sends one.
    pub fn fc_value(&self) -> u16 {
        match self {
            KnifeCompensation::Firmware { fc } => *fc,
            KnifeCompensation::Host { .. } | KnifeCompensation::None => 0,
        }
    }

    /// Checks the values of host compensation: the offset is a number
    /// above 0 and at most [`MAX_HOST_OFFSET_MM`], the pivot threshold 0
    /// to [`MAX_PIVOT_THRESHOLD_DEG`]. Firmware and none always pass. The
    /// text says what to fix.
    ///
    /// [`MAX_HOST_OFFSET_MM`]: flatcraft_core::limits::MAX_HOST_OFFSET_MM
    /// [`MAX_PIVOT_THRESHOLD_DEG`]: flatcraft_core::limits::MAX_PIVOT_THRESHOLD_DEG
    pub fn validate(&self) -> Result<(), String> {
        use flatcraft_core::limits::{MAX_HOST_OFFSET_MM, MAX_PIVOT_THRESHOLD_DEG};
        if let KnifeCompensation::Host {
            offset_mm,
            pivot_threshold_deg,
        } = *self
        {
            if !(offset_mm.is_finite() && offset_mm > 0.0 && offset_mm <= MAX_HOST_OFFSET_MM) {
                return Err(format!(
                    "the host blade offset must be above 0 and at most {MAX_HOST_OFFSET_MM} mm (got {offset_mm})"
                ));
            }
            if !(0.0..=MAX_PIVOT_THRESHOLD_DEG).contains(&pivot_threshold_deg) {
                return Err(format!(
                    "the pivot threshold must be 0 to {MAX_PIVOT_THRESHOLD_DEG} deg (got {pivot_threshold_deg})"
                ));
            }
        }
        Ok(())
    }
}

/// Largest physical or grid size of a mat, in mm.
pub const MAX_SIZE_MM: f64 = 10_000.0;

/// Distance kept free inside the grid of a mat that is not calibrated yet.
pub const UNCALIBRATED_MARGIN_MM: f64 = 5.0;

/// Distance kept free inside the grid of a mat that a cross showed to be
/// lined up. As much as without a cross until it is measured how far apart
/// the same mat lies from load to load.
pub const CHECKED_FREE_EDGE_MM: f64 = UNCALIBRATED_MARGIN_MM;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MediaKind {
    /// A sticky cutting mat with a printed grid.
    #[default]
    Mat,
    /// Material fed from a roll or as a loose sheet, without a mat. Its
    /// grid is the widest roll and the longest feed the machine takes; the
    /// job sets the width it uses. Files of 0.1 call it `NoMat`.
    #[serde(alias = "NoMat")]
    Roll,
}

/// The narrowest roll a job may set, in mm.
pub const ROLL_MIN_WIDTH_MM: f64 = 10.0;

/// The grid printed on a mat. Its origin is measured in mm from the mat's top-left corner in
/// the unmirrored physical frame (before any axis mirror).
/// FlatCraft's 0,0 is the grid's 0,0, and the grid is the area you can cut in.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub origin_x_mm: f64,
    pub origin_y_mm: f64,
    pub width_mm: f64,
    pub height_mm: f64,
}

/// Why `code` cannot be the `TG` code of a medium of `kind`: it must be one of the mat codes, and
/// 0 is the roll's code, so a mat never has it.
fn check_mat_code(kind: MediaKind, code: u8) -> Result<(), String> {
    if !crate::gpgl::command::MAT_CODES.contains(&code) {
        return Err(format!("the mat code must be 1, 2, 8 or 9 (got {code})"));
    }
    if code == 0 && kind != MediaKind::Roll {
        return Err("the mat code 0 is the roll's, a mat has 1, 2, 8 or 9".into());
    }
    Ok(())
}

/// The mat field a [`MediaError`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaField {
    Width,
    Height,
    OriginX,
    OriginY,
    GridWidth,
    GridHeight,
    MatCode,
}

/// Why a mat is invalid, and which field to fix. `reason` reads on its own
/// ("the grid size must be above 0"); the full text names the mat.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("mat '{id}': {reason}")]
pub struct MediaError {
    pub id: String,
    pub field: MediaField,
    pub reason: String,
}

impl Media {
    /// Checks the sizes: all finite, physical size above 0, grid origin from 0, grid size above
    /// 0, and the grid inside the physical mat. The error names the first field to fix.
    /// This is for presets; [`Self::validate_lined_up`] is for a mat where it lies.
    pub fn validate(&self) -> Result<(), MediaError> {
        self.check_sizes(false)
    }

    /// Checks a mat of [`lined_up`](crate::ProfileStore::lined_up): as [`Self::validate`],
    /// but the grid of a mat that is lined up may start left of or above the zero of the
    /// plotter and stick out of the mat size. Refused is a mat whose values leave no room to
    /// cut. Without both values, and on a roll, nothing moved the grid.
    pub fn validate_lined_up(&self) -> Result<(), MediaError> {
        let lined_up = !self.is_roll() && self.lies.is_some_and(|l| l.is_lined_up());
        let err = |field, reason: String| {
            Err(MediaError {
                id: self.id.clone(),
                field,
                reason,
            })
        };
        // First, so that an origin worked out from it does not take the blame.
        let zero = self.lies.and_then(|l| l.plotter_mm);
        if zero.iter().flatten().any(|v| !v.is_finite()) {
            return err(
                MediaField::OriginX,
                "the zero of the plotter must be two finite numbers".into(),
            );
        }
        self.check_sizes(lined_up)?;
        if self
            .free_edge_mm
            .is_some_and(|mm| !(mm.is_finite() && mm >= 0.0))
        {
            return err(
                MediaField::GridWidth,
                "the free edge must be a number from 0".into(),
            );
        }
        let Some(lies) = &self.lies else {
            return Ok(());
        };
        let known = [
            lies.mat_mm,
            lies.outline_mm,
            lies.hold_mm,
            Some(lies.reach_mm),
        ];
        if known.iter().flatten().flatten().any(|v| !v.is_finite()) {
            return err(
                MediaField::OriginX,
                "every measured value must be a finite number".into(),
            );
        }
        // A job may use a part of a roll, so its reach can be longer.
        if self.is_roll() {
            return Ok(());
        }
        let [reach_x, reach_y] = lies.reach_mm;
        if reach_x > self.width_mm || reach_y > self.height_mm {
            return err(
                MediaField::Width,
                format!(
                    "the plotter cannot reach {reach_x:.1} x {reach_y:.1} mm on a mat of {:.1} x {:.1} mm",
                    self.width_mm, self.height_mm
                ),
            );
        }
        // A tiny mat never had room. Its values are not to blame when they
        // end nothing.
        let room = self.usable();
        let ended = Media {
            lies: None,
            ..self.clone()
        }
        .usable()
            != room;
        if !(lined_up || ended) {
            return Ok(());
        }
        let why = match (lies.plotter_mm, lies.mat_mm) {
            (Some([px, py]), Some([mx, my])) => format!(
                "the zero of the plotter lies {px:.1} x {py:.1} mm from the corner of the mat, the printed zero {mx:.1} x {my:.1} mm. Check these values and the sizes of the mat"
            ),
            _ => "the printed grid or the glue is too small. Check the sizes of the mat".into(),
        };
        if room.width() <= 0.0 {
            return err(
                MediaField::OriginX,
                format!("nothing is left to cut from left to right: {why}"),
            );
        }
        if room.height() <= 0.0 {
            return err(
                MediaField::OriginY,
                format!("nothing is left to cut from top to bottom: {why}"),
            );
        }
        Ok(())
    }

    /// `moved`: the origin may be anywhere.
    fn check_sizes(&self, moved: bool) -> Result<(), MediaError> {
        use MediaField as F;
        let g = &self.grid;
        let fields = [
            (F::Width, self.width_mm),
            (F::Height, self.height_mm),
            (F::OriginX, g.origin_x_mm),
            (F::OriginY, g.origin_y_mm),
            (F::GridWidth, g.width_mm),
            (F::GridHeight, g.height_mm),
        ];
        let err = |field, reason: String| {
            Err(MediaError {
                id: self.id.clone(),
                field,
                reason,
            })
        };
        let sizes = [F::Width, F::Height, F::GridWidth, F::GridHeight];
        if let Some((f, _)) = fields
            .iter()
            .find(|(f, v)| sizes.contains(f) && *v > MAX_SIZE_MM)
        {
            return err(
                *f,
                format!("sizes above {MAX_SIZE_MM} mm are not supported"),
            );
        }
        if let Some((f, _)) = fields.iter().find(|(_, v)| !v.is_finite()) {
            return err(*f, "every size and origin must be a finite number".into());
        }
        if self.width_mm <= 0.0 {
            return err(F::Width, "the physical size must be above 0".into());
        }
        if self.height_mm <= 0.0 {
            return err(F::Height, "the physical size must be above 0".into());
        }
        if !moved && g.origin_x_mm < 0.0 {
            return err(F::OriginX, "the grid origin must not be negative".into());
        }
        if !moved && g.origin_y_mm < 0.0 {
            return err(F::OriginY, "the grid origin must not be negative".into());
        }
        if g.width_mm <= 0.0 {
            return err(F::GridWidth, "the grid size must be above 0".into());
        }
        if g.height_mm <= 0.0 {
            return err(F::GridHeight, "the grid size must be above 0".into());
        }
        if let Some(code) = self.mat_code
            && let Err(reason) = check_mat_code(self.kind, code)
        {
            return err(F::MatCode, reason);
        }
        let outside = "the grid (origin plus size) must lie inside the physical mat";
        if !moved && g.origin_x_mm + g.width_mm > self.width_mm {
            return err(F::GridWidth, outside.into());
        }
        if !moved && g.origin_y_mm + g.height_mm > self.height_mm {
            return err(F::GridHeight, outside.into());
        }
        Ok(())
    }
}

/// A mat (or "no mat") of a plotter. `width_mm` and `height_mm` are the physical size.
///
/// In a user preset an entry with the same id as an inherited mat replaces that mat as a
/// whole, so it must be a complete mat (all fields, not just the changed ones).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "MediaFile")]
pub struct Media {
    pub id: String,
    pub name: String,
    pub kind: MediaKind,
    pub width_mm: f64,
    pub height_mm: f64,
    pub grid: Grid,
    /// True once the grid origin was measured on the real mat.
    pub calibrated: bool,
    /// The mat's own colour on the canvas, `#RRGGBB` in files. `None` means
    /// "use the default from Settings" for the theme in use; resolve it with
    /// `resolved_mat_colour` (in the engine's preferences), never read it raw
    /// to draw.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "hex_color::serialize_opt"
    )]
    pub color: Option<[u8; 3]>,
    /// The `TG` mat code (Cameo 3 and later) when the grid size cannot give it, for example
    /// a 15 in mat whose grid is only as wide as the machine cuts. `None` (also in every file
    /// of 0.1.0): the code comes from the grid size in whole inches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mat_code: Option<u8>,
    /// What stays free inside the grid of a mat, when that is not what
    /// `calibrated` says: a cross showed that the grid lies where FlatCraft
    /// thinks, or a ticked mat moved. Ignored on a roll. Worked out
    /// by [`lined_up`](crate::ProfileStore::lined_up) like `lies`, so only
    /// stored jobs have it, never a preset file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_edge_mm: Option<f64>,
    /// What is known of where the mat lies in the plotter. `None`: nothing.
    /// It limits the area ([`Media::usable`]) but shapes no byte of a job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lies: Option<Lies>,
}

/// How a mat or a roll lies in a plotter, from the measured values. All in
/// mm, sideways and down.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Lies {
    /// Where the zero of the plotter lands, from the corner of the mat.
    /// `None`: not known, or not used because somebody set the start of the
    /// grid by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plotter_mm: Option<[f64; 2]>,
    /// The printed zero, from the corner of the mat. A roll has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mat_mm: Option<[f64; 2]>,
    /// The whole mat from edge to edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_mm: Option<[f64; 2]>,
    /// How far from the printed zero material is held
    /// ([`mat_hold_mm`](crate::ProfileStore::mat_hold_mm)).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_mm: Option<[f64; 2]>,
    /// How far a job may go from the zero of the plotter: what the preset
    /// allows, nobody measured it.
    pub reach_mm: [f64; 2],
}

impl Lies {
    /// True when both values are known: the origin of the grid is the
    /// printed zero minus the zero of the plotter.
    pub fn is_lined_up(&self) -> bool {
        self.mat_mm.is_some() && self.plotter_mm.is_some()
    }
}

impl Media {
    /// The area a job may use on this medium, for blade and pen alike, in app
    /// coordinates: the grid less the free edge. On a mat with measured
    /// values it ends where the mat holds no material any more, and where
    /// the plotter does not reach. When they leave no room it is empty, never
    /// turned inside out.
    pub fn usable(&self) -> Rect {
        self.usable_of(self.grid.width_mm)
    }

    /// [`Self::usable`] for a grid `width_mm` wide: a job may use a narrower
    /// roll.
    fn usable_of(&self, width_mm: f64) -> Rect {
        let (width, height) = (width_mm, self.grid.height_mm);
        let edge = match self.free_edge_mm {
            Some(mm) if !self.is_roll() => mm,
            _ if self.calibrated => 0.0,
            _ => UNCALIBRATED_MARGIN_MM,
        };
        let area = Rect::new(edge, edge, width - edge, height - edge);
        let Some(lies) = self.lies.filter(|_| !self.is_roll()) else {
            return area;
        };
        let Rect {
            mut x0,
            mut y0,
            mut x1,
            mut y1,
        } = area;
        if let Some([w, h]) = lies.hold_mm {
            x1 = x1.min(w - edge);
            y1 = y1.min(h - edge);
        }
        if !lies.is_lined_up() && (x1, y1) == (area.x1, area.y1) {
            return area;
        }
        if lies.is_lined_up() {
            // The plotter goes from its own zero to its reach.
            let (x, y) = (self.grid.origin_x_mm, self.grid.origin_y_mm);
            x0 = x0.max(-x).min(width);
            y0 = y0.max(-y).min(height);
            x1 = x1.min(lies.reach_mm[0] - x);
            y1 = y1.min(lies.reach_mm[1] - y);
        }
        Rect::new(x0, y0, x1.max(x0), y1.max(y0))
    }

    /// True for material fed without a mat (a roll).
    pub fn is_roll(&self) -> bool {
        self.kind == MediaKind::Roll
    }

    /// The mat's own colour, or `default` when it has none.
    pub fn color_or(&self, default: [u8; 3]) -> [u8; 3] {
        self.color.unwrap_or(default)
    }
}

/// Default mat colour in the light theme: white.
pub const DEFAULT_MAT_COLOR_LIGHT: [u8; 3] = [0xFF, 0xFF, 0xFF];
/// Default mat colour in the dark theme: a light grey, dimmed so it does not glare.
pub const DEFAULT_MAT_COLOR_DARK: [u8; 3] = [0xE8, 0xE9, 0xEB];
/// A colour from `#RRGGBB`, or the reason it is not one. The one parser
/// of the app (the profile files, the preferences and the windows).
pub fn parse_hex_colour(s: &str) -> Result<[u8; 3], String> {
    hex_color::parse(s)
}

/// A colour as `#RRGGBB`.
pub fn hex_colour(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Colours as `#RRGGBB` strings.
mod hex_color {
    use serde::Serializer;

    pub fn parse(s: &str) -> Result<[u8; 3], String> {
        let bad = || format!("'{s}' is not a colour, use #RRGGBB");
        let hex = s.strip_prefix('#').ok_or_else(bad)?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let v = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
        Ok([(v >> 16) as u8, (v >> 8) as u8, v as u8])
    }

    pub fn serialize_opt<S: Serializer>(c: &Option<[u8; 3]>, s: S) -> Result<S::Ok, S::Error> {
        match c {
            Some(c) => s.serialize_str(&super::hex_colour(*c)),
            None => s.serialize_none(),
        }
    }
}

/// The file form of [`Media`]: `kind`, `grid`, `calibrated` and `color` are optional, for
/// media that have no printed grid or colour (a plain sheet). A missing grid is the whole
/// physical size from the mat's top-left corner (unmirrored physical frame, before any axis
/// mirror); a missing kind is a mat, and a missing `calibrated` is false.
#[derive(Deserialize)]
struct MediaFile {
    id: String,
    name: String,
    #[serde(default)]
    kind: MediaKind,
    width_mm: f64,
    height_mm: f64,
    #[serde(default)]
    grid: Option<Grid>,
    #[serde(default)]
    calibrated: bool,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    mat_code: Option<u8>,
    #[serde(default)]
    free_edge_mm: Option<f64>,
    #[serde(default)]
    lies: Option<Lies>,
}

impl TryFrom<MediaFile> for Media {
    type Error = String;

    fn try_from(f: MediaFile) -> Result<Self, String> {
        let color = match &f.color {
            Some(c) => Some(hex_color::parse(c)?),
            None => None,
        };
        if let Some(code) = f.mat_code {
            check_mat_code(f.kind, code).map_err(|r| format!("mat '{}': {r}", f.id))?;
        }
        let grid = f.grid.unwrap_or(Grid {
            origin_x_mm: 0.0,
            origin_y_mm: 0.0,
            width_mm: f.width_mm,
            height_mm: f.height_mm,
        });
        Ok(Media {
            id: f.id,
            name: f.name,
            kind: f.kind,
            width_mm: f.width_mm,
            height_mm: f.height_mm,
            grid,
            calibrated: f.calibrated,
            color,
            mat_code: f.mat_code,
            free_edge_mm: f.free_edge_mm,
            lies: f.lies,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AxisMapping {
    pub mirror_x: bool,
    pub mirror_y: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Capabilities {
    pub track_enhancing: bool,
    pub registration_marks: bool,
    pub auto_blade: bool,
}

/// Why a plotter cannot slow down at corners
/// ([`PlotterProfile::corner_speed_why`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoCornerSpeed {
    /// The plotter steers the blade: a speed change inside a cut would
    /// disturb it.
    FirmwareKnife,
    /// Nobody steers the blade.
    NoKnifeCompensation,
    /// The preset sends no speed (`VS`), so there is none to go back to.
    /// The person can set one.
    NoSpeedSent,
    /// The same, but the person cannot set one: a cutter over USB whose
    /// speed unit nobody knows (no `vs_range`).
    UnknownSpeedUnit,
    /// The form of the job has no speed command (the Jinka page form).
    FixedSpeedForm,
    /// A file for another program carries no speed.
    Export,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlotterProfile {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherits: Option<String>,
    pub protocol: Protocol,
    pub transport: TransportSpec,
    pub media: Vec<Media>,
    // The plotter-language fields below only matter for a GPGL machine; an
    // export preset leaves them out.
    #[serde(default = "one")]
    pub units_per_mm: f64,
    #[serde(default)]
    pub axis: AxisMapping,
    #[serde(default = "one")]
    pub scale_x: f64,
    #[serde(default = "one")]
    pub scale_y: f64,
    #[serde(default)]
    pub knife_compensation: KnifeCompensation,
    /// Slow down at corners. Kept while it cannot apply
    /// ([`Self::corner_speed_why`]). A file of 0.3 and older has no such
    /// key: a copy takes the value of its parent, a preset without a parent
    /// and a stored job have it off.
    #[serde(default)]
    pub corner_speed: bool,
    /// The direction closed shapes are cut in.
    pub ring_direction: RingDirection,
    /// How far the blade tip trails behind the middle of its holder. What
    /// compensates, simulates or shows the blade takes this one.
    #[serde(default)]
    pub blade_offset_mm: f64,
    /// The offset the size limits count from; `None`: the blade offset
    /// ([`Self::limit_offset_mm`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_offset_mm: Option<f64>,
    #[serde(default = "default_speed_range")]
    pub speed_range: [u8; 2],
    #[serde(default = "default_force_range")]
    pub force_range: [u8; 2],
    /// True for a model that someone has cut with and confirmed. Only a shipped
    /// preset says so: a user preset takes the value of the shipped preset it inherits from
    /// (the store ignores a `tested` key in a user file), and a file without the key is
    /// untested.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tested: bool,
    /// How many tool holders the plotter has, 1 or 2. On a two-holder plotter a Cameo3+ or
    /// Cameo4+ job picks holder 1 with `J1` (gpgl.md section 10). Files of 0.1 have no such
    /// key: 1.
    #[serde(default = "one_holder")]
    pub holders: u8,
    /// The pass counts a job may use.
    #[serde(default = "default_passes_range")]
    pub passes_range: [u32; 2],
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default = "default_flatten_tolerance")]
    pub flatten_tolerance_mm: f64,
    /// How to bring an exported file into the other program: one sentence,
    /// shown after an export. Export machines only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_hint: Option<String>,
    /// The id of the machine file in `materials/machines/` whose force and
    /// speed mapping this plotter uses. Inherited like every field; an
    /// export-only preset leaves it out and has no mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_machine: Option<String>,
    /// The person's notes on this plotter. Never inherited. A system
    /// preset gets them from the user-side annotation file
    /// ([`crate::store::PRESET_NOTES_FILE`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

fn is_false(b: &bool) -> bool {
    !*b
}
fn one() -> f64 {
    1.0
}
fn one_holder() -> u8 {
    1
}
fn default_speed_range() -> [u8; 2] {
    [1, 10]
}
fn default_force_range() -> [u8; 2] {
    [1, 33]
}
fn default_passes_range() -> [u32; 2] {
    [1, 20]
}
fn default_flatten_tolerance() -> f64 {
    0.01
}

impl PlotterProfile {
    /// Checks the values against sane limits ([`flatcraft_core::limits`]):
    /// device units per mm (above 0), the x and y scale ([`SCALE_RANGE`]),
    /// the flatten tolerance, the detail offset, the number of tool holders (1 or 2), and the
    /// blade offset and pivot threshold of host knife compensation. The text says what to fix.
    ///
    /// [`SCALE_RANGE`]: flatcraft_core::limits::SCALE_RANGE
    pub fn validate_values(&self) -> Result<(), String> {
        use flatcraft_core::limits::*;
        if !(MIN_TOLERANCE_MM..=MAX_TOLERANCE_MM).contains(&self.flatten_tolerance_mm) {
            return Err(format!(
                "the flatten tolerance must be {MIN_TOLERANCE_MM} to {MAX_TOLERANCE_MM} mm (got {})",
                self.flatten_tolerance_mm
            ));
        }
        if let Some(mm) = self.detail_offset_mm
            && !(0.0..=MAX_HOST_OFFSET_MM).contains(&mm)
        {
            return Err(format!(
                "the detail offset must be 0 to {MAX_HOST_OFFSET_MM} mm (got {mm})"
            ));
        }
        // The rest is plotter language: an export machine has none of it.
        if matches!(self.protocol, Protocol::Export { .. }) {
            return Ok(());
        }
        if matches!(self.protocol, Protocol::Gpgl { .. }) && !(1..=2).contains(&self.holders) {
            return Err(format!(
                "a plotter has 1 or 2 tool holders (got {})",
                self.holders
            ));
        }
        if !(self.units_per_mm.is_finite() && self.units_per_mm > 0.0) {
            return Err(format!(
                "the device units per mm must be a number above 0 (got {})",
                self.units_per_mm
            ));
        }
        for (axis, scale) in [("x", self.scale_x), ("y", self.scale_y)] {
            if !SCALE_RANGE.contains(&scale) {
                return Err(format!(
                    "the {axis} scale must be {} to {} (got {scale})",
                    SCALE_RANGE.start(),
                    SCALE_RANGE.end()
                ));
            }
        }
        if let Protocol::Hpgl {
            variant,
            speed,
            pacing,
            vs_range,
            ..
        } = self.protocol
        {
            if self.units_per_mm != HPGL_UNITS_PER_MM {
                return Err(hpgl_units_error(self.units_per_mm));
            }
            if matches!(self.knife_compensation, KnifeCompensation::Firmware { .. }) {
                return Err(
                    "HPGL has no blade offset command: use host compensation or none".to_string(),
                );
            }
            check_hpgl_speed(variant, speed, vs_range, self.is_send_only())?;
            let [lo, hi] = HPGL_MAX_WRITE_RANGE;
            if !(lo..=hi).contains(&pacing.max_write) {
                return Err(format!(
                    "the HPGL write size (pacing.max_write) must be {lo} to {hi} bytes (got {})",
                    pacing.max_write
                ));
            }
            let [lo, hi] = HPGL_PAUSE_MS_RANGE;
            if !(lo..=hi).contains(&pacing.pause_ms) {
                return Err(format!(
                    "the HPGL pause (pacing.pause_ms) must be {lo} to {hi} ms (got {})",
                    pacing.pause_ms
                ));
            }
        }
        self.knife_compensation.validate()
    }

    /// Why corner speed cannot apply here, whatever the switch says; `None`
    /// when it can. What the person cannot change comes first.
    pub fn corner_speed_why(&self) -> Option<NoCornerSpeed> {
        let sends_speed = match self.protocol {
            Protocol::Export { .. } => return Some(NoCornerSpeed::Export),
            Protocol::Hpgl {
                variant: HpglVariant::JinkaPage,
                ..
            } => return Some(NoCornerSpeed::FixedSpeedForm),
            Protocol::Hpgl {
                speed: None,
                vs_range: None,
                ..
            } if self.is_send_only() => return Some(NoCornerSpeed::UnknownSpeedUnit),
            Protocol::Hpgl { speed, .. } => speed.is_some(),
            Protocol::Gpgl { .. } => true,
        };
        match self.knife_compensation {
            KnifeCompensation::Firmware { .. } => Some(NoCornerSpeed::FirmwareKnife),
            KnifeCompensation::None => Some(NoCornerSpeed::NoKnifeCompensation),
            KnifeCompensation::Host { .. } if !sends_speed => Some(NoCornerSpeed::NoSpeedSent),
            KnifeCompensation::Host { .. } => None,
        }
    }

    /// The offset the size limits count from (smallest detail, narrowest
    /// strip, shortest dash): the detail offset, else the blade offset. 0
    /// for a tool without an offset.
    pub fn limit_offset_mm(&self) -> f64 {
        if self.blade_offset_mm == 0.0 {
            return 0.0;
        }
        self.detail_offset_mm.unwrap_or(self.blade_offset_mm)
    }

    /// This preset with the blade offset `mm`, in `blade_offset_mm` and in
    /// Host compensation. The size limits stay: `detail_offset_mm` is pinned
    /// to what [`Self::limit_offset_mm`] was. `None` or the same offset gives
    /// an unchanged copy.
    pub fn with_blade_offset(&self, mm: Option<f64>) -> Self {
        let mut p = self.clone();
        let Some(mm) = mm else { return p };
        p.blade_offset_mm = mm;
        if let KnifeCompensation::Host { offset_mm, .. } = &mut p.knife_compensation {
            *offset_mm = mm;
        }
        if p != *self {
            p.detail_offset_mm = Some(self.limit_offset_mm());
        }
        p
    }

    /// True for a cutter FlatCraft only sends to and never reads from: an
    /// HPGL machine over USB (`driving-hpgl.md`).
    pub fn is_send_only(&self) -> bool {
        matches!(self.protocol, Protocol::Hpgl { .. })
            && matches!(self.transport, TransportSpec::Usb { .. })
    }

    /// The mat `media_id`, or the plotter's first mat when it no longer
    /// lists that one (hidden or deleted in a user preset, or a project
    /// from elsewhere). The flag is true for that fallback; `None` only for
    /// a plotter without any mat.
    pub fn media_or_first(&self, media_id: &str) -> Option<(&Media, bool)> {
        match self.media.iter().find(|m| m.id == media_id) {
            Some(m) => Some((m, false)),
            None => self.media.first().map(|m| (m, true)),
        }
    }

    /// The device home (device 0,0, the media corner the plotter homes to)
    /// in app millimetres: minus the grid origin, or the far media edge on a
    /// mirrored axis. Travel to the first cut starts here.
    pub fn home_mm(&self, media: &Media) -> Point {
        let x = if self.axis.mirror_x {
            media.width_mm - media.grid.origin_x_mm
        } else {
            -media.grid.origin_x_mm
        };
        let y = if self.axis.mirror_y {
            media.height_mm - media.grid.origin_y_mm
        } else {
            -media.grid.origin_y_mm
        };
        Point::new(x, y)
    }

    /// The area objects may use, in app coordinates (origin = the grid's 0,0): the whole
    /// grid for a calibrated mat, the grid minus [`UNCALIBRATED_MARGIN_MM`] on every side
    /// otherwise, and less where a mat is lined up ([`Media::usable`]).
    pub fn cutting_area(&self, media_id: &str) -> Option<Rect> {
        self.cutting_area_for(media_id, None)
    }

    /// The cutting area of `media_id` for a job that cuts a roll
    /// `roll_width_mm` wide: on a roll the grid width becomes that width,
    /// held between [`ROLL_MIN_WIDTH_MM`] and the widest roll; `None` is the
    /// widest roll. A mat ignores the width.
    pub fn cutting_area_for(&self, media_id: &str, roll_width_mm: Option<f64>) -> Option<Rect> {
        let m = self.media.iter().find(|m| m.id == media_id)?;
        let width = match roll_width_mm {
            Some(w) if m.is_roll() && w.is_finite() => {
                w.clamp(ROLL_MIN_WIDTH_MM.min(m.grid.width_mm), m.grid.width_mm)
            }
            _ => m.grid.width_mm,
        };
        Some(m.usable_of(width))
    }
}

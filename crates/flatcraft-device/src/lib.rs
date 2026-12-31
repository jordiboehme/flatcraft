//! FlatCraft device crate: plotter profiles, GPGL emitter, HPGL check,
//! byte log and transports.

pub mod bytelog;
pub mod capture;
pub mod driver;
pub mod facts;
/// Crash-safe writes; they live in `flatcraft-core` so project files use them too.
pub use flatcraft_core::fsio;
pub mod gpgl;
pub mod hpgl;
pub mod job;
pub mod lining_up;
pub mod link;
pub mod presets;
pub mod profile;
pub mod store;
#[cfg(test)]
mod test_support;
pub mod transport;

pub use bytelog::{ByteLog, Dir, LogEntry};
pub use facts::{FirstLine, JobFacts};
/// The direction closed shapes are cut in (a plotter setting).
pub use flatcraft_core::geometry::RingDirection;
pub use job::JobEnd;
pub use lining_up::{
    CATALOGUE_PREFIX, MATS_FILE, MatField, MatType, OwnValue, PlotterZero, ValueFrom, catalogue_id,
};
pub use profile::{
    AxisMapping, CHECKED_FREE_EDGE_MM, Capabilities, DEFAULT_MAT_COLOR_DARK,
    DEFAULT_MAT_COLOR_LIGHT, GpglDialect, Grid, HPGL_MAX_WRITE_RANGE, HPGL_PAUSE_MS_RANGE,
    HPGL_SPEED_RANGE, HPGL_UNITS_PER_MM, HpglPacing, HpglVariant, JobLanguage, KnifeCompensation,
    Lies, Media, MediaError, MediaField, MediaKind, NoCornerSpeed, PlotterProfile, Protocol,
    ROLL_MIN_WIDTH_MM, SIMULATOR_PREFIX, TransportSpec, UNCALIBRATED_MARGIN_MM, hex_colour,
    imitated, imitated_or_self, parse_hex_colour, simulator_id,
};
pub use store::{
    HPGL_USB_IDS_ONLY, PRESET_NOTES_FILE, PresetDiagnostic, PresetInfo, ProfileError, ProfileStore,
};
pub use transport::{
    Checkpoint, Clock, FileTransport, MachineTransport, NoControl, RealClock, RunControl,
    SendReport, TestTransport, Transport, TransportError,
};

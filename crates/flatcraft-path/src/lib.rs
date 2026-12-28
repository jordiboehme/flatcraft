//! FlatCraft path crate: turns placed vector paths into ordered toolpaths.
//!
//! The pipeline is a chain of small pure functions, one per module, in
//! pipeline order: `flatten`, `clean`, `order`, `overcut`, `passes`,
//! `align`, `knife`, `speed`. `plan` wires them together. `feed` holds the feed bands the
//! order can work in. `containment` holds the ring geometry they share: the
//! containment tree, the kept side of each ring and the job's kept
//! material. `weed` adds the weed box and weed lines after the design.
//! `touching` finds the outlines drawn as several open lines.
//! `rings` holds the ring direction, entry candidates and exit
//! states the order uses, and `strategy` what the order optimises for.
//! `skeleton` finds the middle of a thin shape, and `redraw` draws the
//! skeleton of a letter again from its edges.

pub mod align;
pub mod clean;
pub mod containment;
mod curve;
pub mod dots;
pub mod feed;
pub mod flatten;
pub mod grid;
pub mod knife;
pub mod model;
pub mod order;
pub mod overcut;
pub mod passes;
pub mod plan;
pub mod quantize;
pub mod redraw;
pub mod rings;
pub mod skeleton;
pub mod speed;
pub mod stop;
pub mod strategy;
pub mod touching;
pub mod weed;

pub use align::{Alignment, OtherStep, StartStrip};
pub use clean::Polyline;
pub use containment::{KeepMode, KeptMaterial, Region, RegionHit, Regions, keep_for};
pub use dots::PenDots;
pub use knife::{Compensation, CornerMode, HostSettings};
pub use plan::{
    ASSUMED_START_HEADING, AlignmentStroke, AppliedCompensation, AxisRun, CORNER_DEG, CutPlan,
    KeepSide, PathRef, PipelineSettings, PlacedPath, PlanError, SettingsField, Toolpath,
    ToolpathKind, WASTE_SEG, plan, plan_with_regions, shape_lines,
};
pub use quantize::DeviceGrid;
pub use speed::{CornerFeel, CornerSpeed};
pub use strategy::StrategySettings;

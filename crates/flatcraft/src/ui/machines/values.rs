//! The values of a plotter preset and of its mats, one by one: what each
//! one is, whether it changed, and how it goes back. The pages Presets and
//! Mats draw a row for each ([`super::super::profiles_window`]), and the
//! save bar counts them ([`super::save_bar`]).

use flatcraft_device::{
    GpglDialect, KnifeCompensation, Media, MediaField, MediaKind, PlotterProfile, Protocol,
    RingDirection, TransportSpec,
};

/// One value of a `T`.
pub(crate) trait Part<T>: Copy + PartialEq + 'static {
    /// The value as the page says it; `None` where `of` has no such value
    /// (the FC value while FlatCraft steers the blade).
    fn shown(self, of: &T) -> Option<String>;
    /// Gives `to` the value of `from`.
    fn put(self, to: &mut T, from: &T);
}

/// How many of `all` differ between `a` and `b`. A value only one of them
/// has came with the choice above it and counts with that.
fn differing<T, P: Part<T>>(all: &[P], a: &T, b: &T) -> usize {
    let differs = |p: &&P| matches!((p.shown(a), p.shown(b)), (Some(x), Some(y)) if x != y);
    all.iter().filter(differs).count()
}

/// The groups of the Presets page, from top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Blade,
    Speed,
    Size,
    Direction,
    Connection,
}

impl Group {
    /// The id its folded state is stored by.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Group::Blade => "preset.blade",
            Group::Speed => "preset.speed",
            Group::Size => "preset.size",
            Group::Direction => "preset.direction",
            Group::Connection => "preset.connection",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Group::Blade => "Blade",
            Group::Speed => "Speed and force",
            Group::Size => "Size",
            Group::Direction => "Direction",
            Group::Connection => "Connection",
        }
    }

    pub(crate) fn card(self) -> &'static str {
        match self {
            Group::Blade => "How the blade gets around corners.",
            Group::Speed => {
                "How fast and how hard this plotter may cut, and how often it may go over a line."
            }
            Group::Size => "For cuts that come out a little too big or too small.",
            Group::Direction => {
                "Which way this plotter counts, and which way round it cuts a closed shape."
            }
            Group::Connection => {
                "How FlatCraft talks to this plotter, and what the plotter can do. You rarely need it."
            }
        }
    }
}

/// A value of a plotter preset. What belongs to a choice comes before the
/// choice, so [`Value::culprit`] names it first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Value {
    Name,
    Vendor,
    Model,
    Notes,
    Fc,
    HostOffset,
    Pivot,
    Knife,
    BladeOffset,
    Corners,
    SpeedMin,
    SpeedMax,
    ForceMin,
    ForceMax,
    PassesMin,
    PassesMax,
    SentSpeed,
    SendSpeed,
    SteadyFeed,
    ScaleX,
    ScaleY,
    MirrorX,
    MirrorY,
    Ring,
    Language,
    Dialect,
    HpglForm,
    UsbVendor,
    UsbProduct,
    Extension,
    Transport,
    Units,
    Marks,
    AutoBlade,
    Flatten,
}

fn on_off(on: bool) -> Option<String> {
    Some(if on { "on" } else { "off" }.to_string())
}

fn number(v: f64) -> Option<String> {
    Some(v.to_string())
}

impl Value {
    pub(crate) const ALL: [Value; 35] = [
        Value::Name,
        Value::Vendor,
        Value::Model,
        Value::Notes,
        Value::Fc,
        Value::HostOffset,
        Value::Pivot,
        Value::Knife,
        Value::BladeOffset,
        Value::Corners,
        Value::SpeedMin,
        Value::SpeedMax,
        Value::ForceMin,
        Value::ForceMax,
        Value::PassesMin,
        Value::PassesMax,
        Value::SentSpeed,
        Value::SendSpeed,
        Value::SteadyFeed,
        Value::ScaleX,
        Value::ScaleY,
        Value::MirrorX,
        Value::MirrorY,
        Value::Ring,
        Value::Language,
        Value::Dialect,
        Value::HpglForm,
        Value::UsbVendor,
        Value::UsbProduct,
        Value::Extension,
        Value::Transport,
        Value::Units,
        Value::Marks,
        Value::AutoBlade,
        Value::Flatten,
    ];

    /// The group its row is in; `None` for what stands outside of them.
    pub(crate) fn group(self) -> Option<Group> {
        use Value as V;
        Some(match self {
            V::Name | V::Notes => return None,
            V::Fc | V::HostOffset | V::Pivot | V::Knife | V::BladeOffset | V::Corners => {
                Group::Blade
            }
            V::SpeedMin
            | V::SpeedMax
            | V::ForceMin
            | V::ForceMax
            | V::PassesMin
            | V::PassesMax
            | V::SentSpeed
            | V::SendSpeed
            | V::SteadyFeed => Group::Speed,
            V::ScaleX | V::ScaleY => Group::Size,
            V::MirrorX | V::MirrorY | V::Ring => Group::Direction,
            V::Vendor
            | V::Model
            | V::Language
            | V::Dialect
            | V::HpglForm
            | V::UsbVendor
            | V::UsbProduct
            | V::Extension
            | V::Transport
            | V::Units
            | V::Marks
            | V::AutoBlade
            | V::Flatten => Group::Connection,
        })
    }

    /// The value of `p` that its check complains about: the first one that
    /// changes the complaint when it goes back to that of `good`.
    pub(crate) fn culprit(p: &PlotterProfile, good: &PlotterProfile) -> Option<Self> {
        let wrong = p.validate_values().err()?;
        Self::ALL.into_iter().find(|v| {
            let mut q = p.clone();
            v.put(&mut q, good);
            q.validate_values().err().as_ref() != Some(&wrong)
        })
    }
}

impl Part<PlotterProfile> for Value {
    fn shown(self, p: &PlotterProfile) -> Option<String> {
        let knife = p.knife_compensation;
        let usb = match p.transport {
            TransportSpec::Usb { vid, pid } => Some((vid, pid)),
            _ => None,
        };
        match self {
            Value::Name => Some(p.name.clone()),
            Value::Vendor => Some(p.vendor.clone()),
            Value::Model => Some(p.model.clone()),
            Value::Notes => Some(p.notes.clone().unwrap_or_default()),
            Value::Fc => match knife {
                KnifeCompensation::Firmware { fc } => Some(fc.to_string()),
                _ => None,
            },
            Value::HostOffset => match knife {
                KnifeCompensation::Host { offset_mm, .. } => number(offset_mm),
                _ => None,
            },
            Value::Pivot => match knife {
                KnifeCompensation::Host {
                    pivot_threshold_deg,
                    ..
                } => number(pivot_threshold_deg),
                _ => None,
            },
            Value::Knife => Some(
                match knife {
                    KnifeCompensation::Firmware { .. } => "Firmware",
                    KnifeCompensation::Host { .. } => "Host",
                    KnifeCompensation::None => "None",
                }
                .to_string(),
            ),
            Value::BladeOffset => number(p.blade_offset_mm),
            Value::Corners => on_off(p.corner_speed),
            Value::SpeedMin => Some(p.speed_range[0].to_string()),
            Value::SpeedMax => Some(p.speed_range[1].to_string()),
            Value::ForceMin => Some(p.force_range[0].to_string()),
            Value::ForceMax => Some(p.force_range[1].to_string()),
            Value::PassesMin => Some(p.passes_range[0].to_string()),
            Value::PassesMax => Some(p.passes_range[1].to_string()),
            Value::SentSpeed => match p.protocol {
                Protocol::Hpgl { speed, .. } => speed.map(|s| s.to_string()),
                _ => None,
            },
            Value::SendSpeed => match p.protocol {
                Protocol::Hpgl { speed, .. } => on_off(speed.is_some()),
                _ => None,
            },
            Value::SteadyFeed => on_off(p.capabilities.track_enhancing),
            Value::ScaleX => number(p.scale_x),
            Value::ScaleY => number(p.scale_y),
            Value::MirrorX => on_off(p.axis.mirror_x),
            Value::MirrorY => on_off(p.axis.mirror_y),
            Value::Ring => Some(ring(p.ring_direction).to_string()),
            Value::Language => Some(
                match p.protocol {
                    Protocol::Gpgl { .. } => "GPGL",
                    Protocol::Hpgl { .. } => "HPGL",
                    Protocol::Export { .. } => "Export",
                }
                .to_string(),
            ),
            Value::Dialect => match p.protocol {
                Protocol::Gpgl { dialect } => Some(dialect_name(dialect).to_string()),
                _ => None,
            },
            Value::HpglForm => match p.protocol {
                Protocol::Hpgl { variant, .. } => Some(variant.label().to_string()),
                _ => None,
            },
            Value::UsbVendor => usb.map(|(vid, _)| format!("{vid:04X}")),
            Value::UsbProduct => usb.map(|(_, pid)| format!("{pid:04X}")),
            Value::Extension => match &p.transport {
                TransportSpec::File { extension } => Some(extension.clone()),
                _ => None,
            },
            Value::Transport => Some(
                match p.transport {
                    TransportSpec::Usb { .. } => "USB",
                    TransportSpec::File { .. } => "File",
                    _ => "Test",
                }
                .to_string(),
            ),
            Value::Units => number(p.units_per_mm),
            Value::Marks => on_off(p.capabilities.registration_marks),
            Value::AutoBlade => on_off(p.capabilities.auto_blade),
            Value::Flatten => number(p.flatten_tolerance_mm),
        }
    }

    /// A value of a choice `from` does not have takes what picking that
    /// choice starts with.
    fn put(self, to: &mut PlotterProfile, from: &PlotterProfile) {
        match self {
            Value::Name => to.name.clone_from(&from.name),
            Value::Vendor => to.vendor.clone_from(&from.vendor),
            Value::Model => to.model.clone_from(&from.model),
            Value::Notes => to.notes.clone_from(&from.notes),
            Value::Fc => {
                if let KnifeCompensation::Firmware { fc } = &mut to.knife_compensation {
                    *fc = match from.knife_compensation {
                        KnifeCompensation::Firmware { fc } => fc,
                        _ => 18,
                    };
                }
            }
            Value::HostOffset => {
                if let KnifeCompensation::Host { offset_mm, .. } = &mut to.knife_compensation {
                    *offset_mm = match from.knife_compensation {
                        KnifeCompensation::Host { offset_mm, .. } => offset_mm,
                        _ => from.blade_offset_mm,
                    };
                }
            }
            Value::Pivot => {
                if let KnifeCompensation::Host {
                    pivot_threshold_deg,
                    ..
                } = &mut to.knife_compensation
                {
                    *pivot_threshold_deg = match from.knife_compensation {
                        KnifeCompensation::Host {
                            pivot_threshold_deg,
                            ..
                        } => pivot_threshold_deg,
                        _ => 0.0,
                    };
                }
            }
            Value::Knife => to.knife_compensation = from.knife_compensation,
            Value::BladeOffset => to.blade_offset_mm = from.blade_offset_mm,
            Value::Corners => to.corner_speed = from.corner_speed,
            Value::SpeedMin => to.speed_range[0] = from.speed_range[0],
            Value::SpeedMax => to.speed_range[1] = from.speed_range[1],
            Value::ForceMin => to.force_range[0] = from.force_range[0],
            Value::ForceMax => to.force_range[1] = from.force_range[1],
            Value::PassesMin => to.passes_range[0] = from.passes_range[0],
            Value::PassesMax => to.passes_range[1] = from.passes_range[1],
            Value::SentSpeed | Value::SendSpeed => {
                if let (Protocol::Hpgl { speed: a, .. }, Protocol::Hpgl { speed: b, .. }) =
                    (&mut to.protocol, &from.protocol)
                {
                    *a = *b;
                }
            }
            Value::SteadyFeed => {
                to.capabilities.track_enhancing = from.capabilities.track_enhancing;
            }
            Value::ScaleX => to.scale_x = from.scale_x,
            Value::ScaleY => to.scale_y = from.scale_y,
            Value::MirrorX => to.axis.mirror_x = from.axis.mirror_x,
            Value::MirrorY => to.axis.mirror_y = from.axis.mirror_y,
            Value::Ring => to.ring_direction = from.ring_direction,
            // Nobody can change it.
            Value::Language => {}
            Value::Dialect => {
                if let (Protocol::Gpgl { dialect: a }, Protocol::Gpgl { dialect: b }) =
                    (&mut to.protocol, &from.protocol)
                {
                    *a = *b;
                }
            }
            Value::HpglForm => {
                if let (Protocol::Hpgl { variant: a, .. }, Protocol::Hpgl { variant: b, .. }) =
                    (&mut to.protocol, &from.protocol)
                {
                    *a = *b;
                }
            }
            Value::UsbVendor => {
                if let (TransportSpec::Usb { vid: a, .. }, TransportSpec::Usb { vid: b, .. }) =
                    (&mut to.transport, &from.transport)
                {
                    *a = *b;
                }
            }
            Value::UsbProduct => {
                if let (TransportSpec::Usb { pid: a, .. }, TransportSpec::Usb { pid: b, .. }) =
                    (&mut to.transport, &from.transport)
                {
                    *a = *b;
                }
            }
            Value::Extension => {
                if let (
                    TransportSpec::File { extension: a, .. },
                    TransportSpec::File { extension: b, .. },
                ) = (&mut to.transport, &from.transport)
                {
                    a.clone_from(b);
                }
            }
            Value::Transport => to.transport = from.transport.clone(),
            Value::Units => to.units_per_mm = from.units_per_mm,
            Value::Marks => {
                to.capabilities.registration_marks = from.capabilities.registration_marks;
            }
            Value::AutoBlade => to.capabilities.auto_blade = from.capabilities.auto_blade,
            Value::Flatten => to.flatten_tolerance_mm = from.flatten_tolerance_mm,
        }
    }
}

/// The words of the choices, for the lists and the cards.
pub(crate) fn ring(r: RingDirection) -> &'static str {
    match r {
        RingDirection::Ccw => "Counter-clockwise",
        RingDirection::Cw => "Clockwise",
    }
}

pub(crate) fn dialect_name(d: GpglDialect) -> &'static str {
    match d {
        GpglDialect::Cameo12 => "Cameo 1 and 2",
        GpglDialect::Cameo3Plus => "Cameo 3",
        GpglDialect::Cameo4Plus => "Cameo 4",
    }
}

/// A value of a mat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatValue {
    Name,
    Kind,
    Width,
    Height,
    OriginX,
    OriginY,
    GridWidth,
    GridHeight,
    Calibrated,
    Colour,
}

impl MatValue {
    const ALL: [MatValue; 10] = [
        MatValue::Name,
        MatValue::Kind,
        MatValue::Width,
        MatValue::Height,
        MatValue::OriginX,
        MatValue::OriginY,
        MatValue::GridWidth,
        MatValue::GridHeight,
        MatValue::Calibrated,
        MatValue::Colour,
    ];

    /// The value a check of a mat names.
    pub(crate) fn of(f: MediaField) -> Option<Self> {
        Some(match f {
            MediaField::Width => Self::Width,
            MediaField::Height => Self::Height,
            MediaField::OriginX => Self::OriginX,
            MediaField::OriginY => Self::OriginY,
            MediaField::GridWidth => Self::GridWidth,
            MediaField::GridHeight => Self::GridHeight,
            // Its row is none: nobody types a code.
            MediaField::MatCode => return None,
        })
    }
}

impl Part<Media> for MatValue {
    fn shown(self, m: &Media) -> Option<String> {
        match self {
            Self::Name => Some(m.name.clone()),
            Self::Kind => Some(
                match m.kind {
                    MediaKind::Mat => "Mat",
                    MediaKind::Roll => "Roll",
                }
                .to_string(),
            ),
            Self::Width => number(m.width_mm),
            Self::Height => number(m.height_mm),
            Self::OriginX => number(m.grid.origin_x_mm),
            Self::OriginY => number(m.grid.origin_y_mm),
            Self::GridWidth => number(m.grid.width_mm),
            Self::GridHeight => number(m.grid.height_mm),
            Self::Calibrated => on_off(m.calibrated),
            Self::Colour => Some(
                m.color
                    .map_or("the default colour".into(), flatcraft_device::hex_colour),
            ),
        }
    }

    fn put(self, to: &mut Media, from: &Media) {
        match self {
            Self::Name => to.name.clone_from(&from.name),
            Self::Kind => to.kind = from.kind,
            Self::Width => to.width_mm = from.width_mm,
            Self::Height => to.height_mm = from.height_mm,
            Self::OriginX => to.grid.origin_x_mm = from.grid.origin_x_mm,
            Self::OriginY => to.grid.origin_y_mm = from.grid.origin_y_mm,
            Self::GridWidth => to.grid.width_mm = from.grid.width_mm,
            Self::GridHeight => to.grid.height_mm = from.grid.height_mm,
            Self::Calibrated => to.calibrated = from.calibrated,
            Self::Colour => to.color = from.color,
        }
        // Its code belongs to the size of its grid: with that it is back.
        if matches!(self, Self::GridWidth | Self::GridHeight)
            && (to.grid.width_mm, to.grid.height_mm) == (from.grid.width_mm, from.grid.height_mm)
        {
            to.mat_code = from.mat_code;
        }
    }
}

/// True when a row of the mat `now` differs from that of `base`.
pub(crate) fn mat_differs(base: &Media, now: &Media) -> bool {
    differing(&MatValue::ALL, base, now) > 0
}

/// The place of the mat `id` in `of`.
fn mat(of: &PlotterProfile, id: &str) -> Option<usize> {
    of.media.iter().position(|m| m.id == id)
}

/// How many values of `now` differ from `stored`: a mat that is new,
/// deleted or hidden is one.
pub(crate) fn changes(stored: &PlotterProfile, now: &PlotterProfile) -> usize {
    let mats: usize = (now.media.iter())
        .map(|m| match mat(stored, &m.id) {
            Some(i) => differing(&MatValue::ALL, &stored.media[i], m),
            None => 1,
        })
        .sum();
    let gone = (stored.media.iter())
        .filter(|m| mat(now, &m.id).is_none())
        .count();
    differing(&Value::ALL, stored, now) + mats + gone
}

/// Gives every mat of `mine` that is new since `old` a fresh id when `theirs`
/// has another new mat with the same one.
fn free_mat_ids(mine: &mut PlotterProfile, old: &PlotterProfile, theirs: &PlotterProfile) {
    for i in 0..mine.media.len() {
        let id = mine.media[i].id.clone();
        let other = mat(theirs, &id).map(|k| &theirs.media[k]);
        if mat(old, &id).is_some() || other.is_none_or(|m| *m == mine.media[i]) {
            continue;
        }
        let all = mine.media.iter().chain(&old.media).chain(&theirs.media);
        let taken: Vec<&str> = all.map(|m| m.id.as_str()).collect();
        let fresh = crate::ui::profiles_window::fresh_mat_id(&id, &taken);
        mine.media[i].id = fresh;
    }
}

/// Types what differs between `saved` and `typed` into `now`, the preset as
/// it is stored by now.
pub(crate) fn type_onto(
    now: &mut PlotterProfile,
    saved: &PlotterProfile,
    mut typed: PlotterProfile,
) {
    free_mat_ids(&mut typed, saved, now);
    follow(now, saved, &typed);
}

/// Brings what changed from `old` to `new` on disk into the open edit of
/// it; every other value of the edit stays.
pub(crate) fn follow(edit: &mut PlotterProfile, old: &PlotterProfile, new: &PlotterProfile) {
    for v in Value::ALL {
        if v.shown(old) != v.shown(new) {
            v.put(edit, new);
        }
    }
    // It has no row, but it is stored with them.
    if old.detail_offset_mm != new.detail_offset_mm {
        edit.detail_offset_mm = new.detail_offset_mm;
    }
    free_mat_ids(edit, old, new);
    edit.media
        .retain(|m| mat(new, &m.id).is_some() || mat(old, &m.id).is_none());
    for m in &new.media {
        let before = mat(old, &m.id).map(|i| &old.media[i]);
        if before == Some(m) {
            continue;
        }
        match (mat(edit, &m.id), before) {
            (None, None) => edit.media.push(m.clone()),
            // It was deleted in the edit.
            (None, Some(_)) => {}
            (Some(i), Some(before)) if edit.media[i] != *before => {
                for v in MatValue::ALL {
                    if v.shown(before) != v.shown(m) {
                        v.put(&mut edit.media[i], m);
                    }
                }
            }
            (Some(i), _) => edit.media[i] = m.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What changed in one mat goes into an edit of the same mat and of
    /// others, value by value; a mat the edit deleted stays away.
    #[test]
    fn mats_follow_value_by_value() {
        let store = flatcraft_device::ProfileStore::system();
        let old = store.plotter("silhouette-cameo-2").unwrap();
        assert!(old.media.len() > 2);
        let mut edit = old.clone();
        edit.media[0].width_mm += 1.0;
        let gone = edit.media.remove(2).id;
        let mut new = old.clone();
        new.media[0].height_mm += 2.0;
        new.media[1].name = "Better".into();
        new.media[2].name = "Gone there".into();
        let mut own = new.media[1].clone();
        own.id = "own".into();
        new.media.push(own);
        follow(&mut edit, &old, &new);
        let first = &edit.media[0];
        let was = &old.media[0];
        assert_eq!(first.width_mm, was.width_mm + 1.0);
        assert_eq!(first.height_mm, was.height_mm + 2.0);
        assert_eq!(edit.media[1].name, "Better");
        assert_eq!(mat(&edit, &gone), None);
        assert!(mat(&edit, "own").is_some());
        // A new mat behind the page with the id of a new one in it: the
        // stored one keeps the id, the page's takes the next.
        let mut page = old.clone();
        let mut mine = new.media[0].clone();
        mine.id = "own".into();
        mine.name = "Typed".into();
        page.media.push(mine);
        follow(&mut page, &old, &new);
        let name = |id| mat(&page, id).map(|i| page.media[i].name.as_str());
        assert_eq!(
            (name("own"), name("own-2")),
            (Some("Better"), Some("Typed"))
        );
        // Deleted behind it: gone here too.
        let mut less = new.clone();
        less.media.remove(1);
        follow(&mut edit, &new, &less);
        assert_eq!(mat(&edit, &old.media[1].id), None);
    }
}

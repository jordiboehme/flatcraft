//! Builds a complete HPGL job in each of the six forms (hpgl.md sections 5 to 7).
//!
//! Every check runs before the first byte is built, so an error never leaves
//! partial output (hpgl.md section 6).

use super::command::{HpPoint, HpglCommand};
use super::{points_per_command, trailer};
use crate::gpgl::EmitError;
use crate::gpgl::quantize::device_grid;
use crate::job::{EmitPath, EmittedJob, GeometryKind, JobEnd, ListingLine, at_one_speed};
use crate::profile::{
    HPGL_SPEED_RANGE, HPGL_UNITS_PER_MM, HpglVariant, JobLanguage, KnifeCompensation, Media,
    PlotterProfile, Protocol, hpgl_units_error,
};

/// How close the offset of host axis paths must be to the profile's offset
/// (hpgl.md section 6).
const OFFSET_MATCH_MM: f64 = 1e-9;

/// Checks that `geometry` fits the knife compensation of the profile
/// (hpgl.md section 6): tip paths need "none", host axis paths a host
/// profile with the same offset, a host calibration pattern a host profile.
/// Firmware compensation is refused before this by the profile check.
fn check_compensation(k: KnifeCompensation, geometry: GeometryKind) -> Result<(), EmitError> {
    let profile = match k {
        KnifeCompensation::Firmware { .. } => "firmware",
        KnifeCompensation::Host { .. } => "host",
        KnifeCompensation::None => "no",
    };
    let fits = match (k, geometry) {
        (KnifeCompensation::None, GeometryKind::Tip) => true,
        (KnifeCompensation::Host { offset_mm, .. }, GeometryKind::HostAxis { offset_mm: g }) => {
            // NaN never matches.
            (offset_mm - g).abs() <= OFFSET_MATCH_MM
        }
        (KnifeCompensation::Host { .. }, GeometryKind::HostCalibration) => true,
        _ => false,
    };
    if !fits {
        return Err(EmitError::CompensationMismatch {
            profile,
            geometry: geometry.describe(),
        });
    }
    Ok(())
}

/// The largest number of [`super::MAX_DIGITS`] digits (hpgl.md section 8).
const MAX_NUMBER: f64 = (10_u32.pow(super::MAX_DIGITS as u32) - 1) as f64;

/// The media size on one axis in units: the largest coordinate allowed
/// (hpgl.md section 2, both ends included). A size past [`super::MAX_DIGITS`]
/// digits is refused (hpgl.md section 8).
fn media_limit(mm: f64, what: &str) -> Result<i32, EmitError> {
    let u = (mm * HPGL_UNITS_PER_MM).round();
    if !u.is_finite() || !(1.0..=MAX_NUMBER).contains(&u) {
        return Err(EmitError::InvalidProfile {
            reason: format!("media {what} {mm} mm gives {u} HPGL units"),
        });
    }
    Ok(u as i32)
}

/// One axis of one point: the written value, its limit, and the mm values
/// for the message.
struct Axis {
    name: &'static str,
    value: f64,
    max: i32,
    mm: f64,
    origin_mm: f64,
    max_mm: f64,
}

/// Refuses a value outside `0..=max`; never clamps (hpgl.md section 2).
fn check_coordinate(a: Axis, note: &str) -> Result<i32, EmitError> {
    if !a.value.is_finite() || a.value < 0.0 || a.value > f64::from(a.max) {
        return Err(EmitError::CoordinateOutOfRange {
            note: note.to_string(),
            axis: a.name,
            mm: a.mm,
            origin_mm: a.origin_mm,
            max_mm: a.max_mm,
            value: a.value,
            max: a.max.into(),
        });
    }
    Ok(a.value as i32)
}

/// The written points of `path`: each absolute point transformed and
/// rounded on its own (hpgl.md section 2), then range checked against the
/// limit of its own app axis. With `swap_xy` the two numbers then change
/// places, so the first written number is the app y.
fn quantize_path(
    path: &EmitPath,
    plotter: &PlotterProfile,
    media: &Media,
    width: i32,
    height: i32,
    swap_xy: bool,
) -> Result<Vec<HpPoint>, EmitError> {
    let grid = device_grid(plotter, media);
    path.points
        .iter()
        .map(|p| {
            let u = grid.rounded_units(*p);
            let x = Axis {
                name: "x",
                value: u.x,
                max: width,
                mm: p.x,
                origin_mm: media.grid.origin_x_mm,
                max_mm: media.width_mm,
            };
            let y = Axis {
                name: "y",
                value: u.y,
                max: height,
                mm: p.y,
                origin_mm: media.grid.origin_y_mm,
                max_mm: media.height_mm,
            };
            let (x, y) = (
                check_coordinate(x, &path.note)?,
                check_coordinate(y, &path.note)?,
            );
            Ok(if swap_xy {
                HpPoint { x: y, y: x }
            } else {
                HpPoint { x, y }
            })
        })
        .collect()
}

/// One command of the job and the note of its listing line (`None` for
/// setup and end lines, which carry their description).
type Line<'a> = (HpglCommand, Option<&'a str>);

/// One path to cut: its points, each with the speed of the move to it, and
/// its note.
type Cut<'a> = (Vec<(HpPoint, u16)>, &'a str);

/// The end of a job that cuts `cut` on `media` (hpgl.md section 5, "The end
/// of a job on a roll"). Behind the last cut means the largest feed number
/// the job wrote, so it never goes further than the job already was, and the
/// carriage number 0. A mat always goes back to 0,0.
fn end_command(cut: &[Cut], media: &Media, swap_xy: bool, end: JobEnd) -> HpglCommand {
    if end == JobEnd::Origin || !media.is_roll() {
        return HpglCommand::EndAtOrigin;
    }
    let points = cut.iter().flat_map(|(points, _)| points);
    let feed = points.map(|(p, _)| if swap_xy { p.x } else { p.y }).max();
    HpglCommand::EndBehindLastCut(match (feed.unwrap_or(0), swap_xy) {
        (feed, true) => HpPoint { x: feed, y: 0 },
        (feed, false) => HpPoint { x: 0, y: feed },
    })
}

/// The commands of the five PA forms (hpgl.md section 5). `set` is the speed
/// of a move without one of its own; without a `speed` every move has it.
fn pa_commands<'a>(
    cut: &[Cut<'a>],
    variant: HpglVariant,
    speed: Option<u16>,
    set: u16,
    end: HpglCommand,
) -> Vec<Line<'a>> {
    let pen_select = variant == HpglVariant::PenSelect;
    let chunk = points_per_command(variant);
    let mut commands: Vec<Line<'a>> = vec![(HpglCommand::Init, None)];
    if pen_select {
        commands.push((HpglCommand::SelectPen(1), None));
    }
    if let Some(v) = speed {
        commands.push((HpglCommand::Speed(v), None));
    }
    // The speed sent last, also across lifts: a `VS` goes out only where the
    // speed changes, before the path's `PU;` or between two draws (hpgl.md
    // section 6).
    let mut sent = set;
    for (points, note) in cut {
        let note = Some(*note);
        let mut start = Some(points[0].0);
        for (speed, to) in at_one_speed(&points[1..]) {
            if speed != sent {
                commands.push((HpglCommand::Speed(speed), note));
                sent = speed;
            }
            if let Some(start) = start.take() {
                commands.push((HpglCommand::PenUp, note));
                commands.push((HpglCommand::PlotAbsolute(vec![start]), note));
                commands.push((HpglCommand::PenDown, note));
            }
            for c in to.chunks(chunk) {
                commands.push((HpglCommand::PlotAbsolute(c.to_vec()), note));
            }
        }
    }
    // A `VS` holds until the next one, also after the job (hpgl.md section 6).
    if sent != set {
        commands.push((HpglCommand::Speed(set), None));
    }
    commands.push((end, None));
    if pen_select {
        commands.push((HpglCommand::SelectPen(0), None));
    }
    commands
}

/// The commands of the Jinka page form (hpgl.md section 5): `IN;`, each
/// path as `PU` to its first point and one `PD` per further point, then
/// the `PU` of the end and `PG;` with its CR LF. The form has no `VS`; [`emit_job`]
/// refuses speeds for it.
fn jinka_commands<'a>(cut: &[Cut<'a>], end: HpglCommand) -> Vec<Line<'a>> {
    let mut commands: Vec<Line<'a>> = vec![(HpglCommand::Init, None)];
    for (points, note) in cut {
        let note = Some(*note);
        commands.push((HpglCommand::PenUpTo(points[0].0), note));
        for (p, _) in &points[1..] {
            commands.push((HpglCommand::PenDownTo(*p), note));
        }
    }
    commands.push((end, None));
    commands.push((HpglCommand::Page, None));
    commands
}

/// Emits the whole HPGL job for `paths` on the media `media_id` of `plotter`.
///
/// `geometry` says what the points are; it must fit the plotter's knife
/// compensation (hpgl.md section 6). Within a path, a point that rounds to
/// the same `X,Y` as the one before it is left out; a path with fewer than 2
/// points left is reported in `collapsed`. The speeds of a path
/// ([`EmitPath::speeds`]) need host compensation and a speed in the preset;
/// without them, and in the Jinka page form, they are an error. The trailer
/// of the form (the padding space, the Vevor padding, or the CR LF after
/// `PG;`) ends `bytes` and has no listing line. Listing lines hold no `;` and
/// no line end.
pub fn emit_job(
    paths: &[EmitPath],
    geometry: GeometryKind,
    plotter: &PlotterProfile,
    media_id: &str,
) -> Result<EmittedJob, EmitError> {
    emit_job_ending(paths, geometry, plotter, media_id, JobEnd::Origin)
}

/// [`emit_job`] with the end the caller asks for. On a mat it is always
/// `PU0,0;` (hpgl.md section 5, "The end of a job on a roll").
pub fn emit_job_ending(
    paths: &[EmitPath],
    geometry: GeometryKind,
    plotter: &PlotterProfile,
    media_id: &str,
    end: JobEnd,
) -> Result<EmittedJob, EmitError> {
    let Protocol::Hpgl {
        variant,
        speed,
        swap_xy,
        pacing,
        vs_range,
    } = plotter.protocol
    else {
        return Err(EmitError::NotHpgl);
    };
    if plotter.units_per_mm != HPGL_UNITS_PER_MM {
        return Err(EmitError::InvalidProfile {
            reason: hpgl_units_error(plotter.units_per_mm),
        });
    }
    // The scale, firmware compensation and host values. A speed is left
    // out here, as it is checked below as a range error of its own, except
    // in the Jinka form, which takes none (hpgl.md sections 5 and 6).
    let jinka = variant == HpglVariant::JinkaPage;
    PlotterProfile {
        protocol: Protocol::Hpgl {
            variant,
            speed: if jinka { speed } else { None },
            swap_xy,
            pacing,
            vs_range,
        },
        ..plotter.clone()
    }
    .validate_values()
    .map_err(|reason| EmitError::InvalidProfile { reason })?;
    check_compensation(plotter.knife_compensation, geometry)?;
    let media = plotter
        .media
        .iter()
        .find(|m| m.id == media_id)
        .ok_or_else(|| EmitError::UnknownMedia {
            id: media_id.to_string(),
        })?;
    if let Some(v) = speed {
        // The cutter's own range when the preset gives one (hpgl.md
        // section 10), never clamped.
        let [min, max] = vs_range.unwrap_or(HPGL_SPEED_RANGE);
        if !(min..=max).contains(&v) {
            return Err(EmitError::OutOfRange {
                field: "speed",
                value: v.into(),
                min: min.into(),
                max: max.into(),
            });
        }
    }
    let width = media_limit(media.width_mm, "width")?;
    let height = media_limit(media.height_mm, "height")?;

    let slowest = vs_range.unwrap_or(HPGL_SPEED_RANGE)[0];
    // Without a speed no path has speeds of its own (checked below), so this
    // value reaches no command.
    let set = speed.unwrap_or_default();

    let mut cut: Vec<Cut> = Vec::new();
    let mut collapsed = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        if speed.is_none() && !path.speeds.is_empty() {
            return Err(EmitError::SpeedInPath {
                reason: format!(
                    "{} has speeds of its own, but this preset sends no speed",
                    path.note
                ),
            });
        }
        path.check_speeds(plotter.knife_compensation, slowest, set)?;
        let points = quantize_path(path, plotter, media, width, height, swap_xy)?;
        let points = path.with_speeds(points, set);
        if points.len() >= 2 {
            cut.push((points, &path.note));
        } else {
            collapsed.push(i);
        }
    }
    if cut.is_empty() {
        return Err(EmitError::EmptyJob);
    }

    let end = end_command(&cut, media, swap_xy, end);
    let commands = if jinka {
        jinka_commands(&cut, end)
    } else {
        pa_commands(&cut, variant, speed, set, end)
    };

    let mut bytes = Vec::new();
    let mut listing = Vec::with_capacity(commands.len());
    for (cmd, note) in &commands {
        let b = cmd.to_bytes(variant);
        // The command without its `;` and what follows it.
        let text = b.split(|c| *c == b';').next().unwrap_or(&b);
        listing.push(ListingLine {
            command: String::from_utf8_lossy(text).into_owned(),
            note: note.map_or_else(|| cmd.describe(), str::to_string),
        });
        bytes.extend_from_slice(&b);
    }
    if !jinka {
        // The Jinka form's trailer, the CR LF, is part of its `PG;`.
        bytes.extend_from_slice(trailer(variant));
    }
    Ok(EmittedJob {
        bytes,
        listing,
        collapsed,
        language: JobLanguage::Hpgl(variant),
    })
}

#[cfg(test)]
mod tests {
    use kurbo::Point;

    use super::*;
    use crate::hpgl::check_safe;
    use crate::profile::{Grid, MediaKind};
    use crate::store::ProfileStore;

    fn mat(w: f64, h: f64, ox: f64, oy: f64) -> Media {
        Media {
            id: "m".into(),
            name: "m".into(),
            kind: MediaKind::Mat,
            width_mm: w,
            height_mm: h,
            grid: Grid {
                origin_x_mm: ox,
                origin_y_mm: oy,
                width_mm: w - ox,
                height_mm: h - oy,
            },
            calibrated: false,
            color: None,
            mat_code: None,
            free_edge_mm: None,
            lies: None,
        }
    }

    /// The File Output (GPGL Cameo 2) preset as an HPGL machine of `variant`
    /// with the 400 x 600 mm medium of hpgl.md section 7.
    fn plotter(variant: HpglVariant) -> PlotterProfile {
        let mut p = ProfileStore::system()
            .plotter("file-output-gpgl-cameo2")
            .unwrap();
        p.protocol = Protocol::Hpgl {
            variant,
            speed: None,
            swap_xy: false,
            pacing: Default::default(),
            vs_range: None,
        };
        p.units_per_mm = 40.0;
        p.knife_compensation = KnifeCompensation::None;
        p.media = vec![mat(400.0, 600.0, 7.5, 12.5)];
        p
    }

    fn path(points: &[(f64, f64)], note: &str) -> EmitPath {
        EmitPath {
            points: points.iter().copied().map(Point::from).collect(),
            note: note.into(),
            speeds: Vec::new(),
        }
    }

    /// Emits with tip geometry; every job that comes out must pass the
    /// safety check of its variant.
    fn emit(paths: &[EmitPath], p: &PlotterProfile) -> Result<EmittedJob, EmitError> {
        emit_as(paths, GeometryKind::Tip, p)
    }

    fn emit_as(
        paths: &[EmitPath],
        g: GeometryKind,
        p: &PlotterProfile,
    ) -> Result<EmittedJob, EmitError> {
        let job = emit_job(paths, g, p, "m")?;
        let Protocol::Hpgl { variant, .. } = p.protocol else {
            unreachable!()
        };
        assert_eq!(check_safe(&job.bytes, variant), Ok(()), "{:?}", text(&job));
        Ok(job)
    }

    fn text(job: &EmittedJob) -> String {
        String::from_utf8(job.bytes.clone()).unwrap()
    }

    fn pa_counts(job: &EmittedJob) -> Vec<usize> {
        job.listing
            .iter()
            .filter_map(|l| l.command.strip_prefix("PA"))
            .map(|args| args.split(',').count() / 2)
            .collect()
    }

    #[test]
    fn negative_coordinate_is_refused_before_any_byte() {
        let p = plotter(HpglVariant::Plain);
        let r = emit(&[path(&[(-8.0, 0.0), (10.0, 0.0)], "a")], &p);
        assert!(
            matches!(r, Err(EmitError::CoordinateOutOfRange { axis: "x", value, .. }) if value == -20.0),
            "{r:?}"
        );
        let mut m = p.clone();
        m.axis.mirror_x = true;
        let r = emit(&[path(&[(0.0, 0.0), (400.0, 0.0)], "a")], &m);
        assert!(
            matches!(r, Err(EmitError::CoordinateOutOfRange { axis: "x", .. })),
            "{r:?}"
        );
    }

    #[test]
    fn a_point_past_the_far_edge_is_refused() {
        // (393 + 7.5) * 40 = 16020 > 400 * 40 = 16000.
        let p = plotter(HpglVariant::Plain);
        let r = emit(&[path(&[(0.0, 0.0), (393.0, 0.0)], "far")], &p);
        assert!(
            matches!(r, Err(EmitError::CoordinateOutOfRange { axis: "x", value, max: 16000, .. }) if value == 16020.0),
            "{r:?}"
        );
    }

    #[test]
    fn the_scale_moves_a_point_out_of_range() {
        // (390 + 7.5) * 40 = 15900 fits; at scale 1.01 it is 16059.
        let a = path(&[(0.0, 0.0), (390.0, 0.0)], "a");
        let p = plotter(HpglVariant::Plain);
        let job = emit(std::slice::from_ref(&a), &p).unwrap();
        assert!(text(&job).contains("PA15900,500;"), "{}", text(&job));
        let mut s = p.clone();
        s.scale_x = 1.01;
        let r = emit(std::slice::from_ref(&a), &s);
        assert!(
            matches!(r, Err(EmitError::CoordinateOutOfRange { axis: "x", value, .. }) if value == 16059.0),
            "{r:?}"
        );
        // x stays 7.5 * 40 = 300; y is (0 + 12.5) * 40 * 1.01 = 505.
        let b = path(&[(0.0, 0.0), (0.0, 10.0)], "b");
        let mut s = p.clone();
        s.scale_y = 1.01;
        let job = emit(&[b], &s).unwrap();
        assert!(
            text(&job).contains("PA300,505;PD;PA300,909;"),
            "{}",
            text(&job)
        );
    }

    #[test]
    fn media_past_seven_digits_is_refused_before_any_byte() {
        // 250 000 mm * 40 = 10 000 000 units: 8 digits (hpgl.md section 8).
        let mut p = plotter(HpglVariant::Plain);
        p.media = vec![mat(250_000.0, 600.0, 7.5, 12.5)];
        let r = emit_job(
            &[path(&[(0.0, 0.0), (10.0, 0.0)], "a")],
            GeometryKind::Tip,
            &p,
            "m",
        );
        assert!(matches!(r, Err(EmitError::InvalidProfile { .. })), "{r:?}");
        // 249 999.975 mm gives 9 999 999 units, the largest that fits.
        p.media = vec![mat(249_999.975, 600.0, 7.5, 12.5)];
        emit(&[path(&[(0.0, 0.0), (10.0, 0.0)], "a")], &p).unwrap();
    }

    #[test]
    fn points_are_written_x_first() {
        let mut p = plotter(HpglVariant::Plain);
        p.media = vec![mat(400.0, 600.0, 0.0, 0.0)];
        let job = emit(&[path(&[(0.0, 0.0), (1.0, 2.0)], "a")], &p).unwrap();
        assert!(text(&job).contains("PA0,0;PD;PA40,80;"), "{}", text(&job));
    }

    #[test]
    fn a_long_path_is_split_into_pa_of_16() {
        let points: Vec<(f64, f64)> = (0..41).map(|i| (f64::from(i), 1.0)).collect();
        let long = [path(&points, "long")];
        for v in [HpglVariant::Plain, HpglVariant::PenSelect] {
            let job = emit(&long, &plotter(v)).unwrap();
            assert_eq!(pa_counts(&job), [1, 16, 16, 8], "{v:?}");
        }
        let job = emit(&long, &plotter(HpglVariant::LinePerCommand)).unwrap();
        assert_eq!(pa_counts(&job), [1; 41]);
    }

    #[test]
    fn line_form_lines_stay_short_at_the_far_corner() {
        let mut p = plotter(HpglVariant::LinePerCommand);
        let mut roll = mat(1200.0, 5000.0, 0.0, 0.0);
        roll.kind = MediaKind::Roll;
        p.media = vec![roll];
        let job = emit(&[path(&[(0.0, 0.0), (1200.0, 5000.0)], "a")], &p).unwrap();
        let t = text(&job);
        assert!(t.contains("PA48000,200000;\n"), "{t}");
        for line in job.bytes.split(|b| *b == b'\n') {
            assert!(line.len() <= 20, "{:?}", String::from_utf8_lossy(line));
        }
    }

    #[test]
    fn firmware_compensation_is_refused() {
        let mut p = plotter(HpglVariant::Plain);
        p.knife_compensation = KnifeCompensation::Firmware { fc: 18 };
        let r = emit(&[path(&[(0.0, 0.0), (1.0, 0.0)], "a")], &p);
        match r {
            Err(EmitError::InvalidProfile { reason }) => {
                assert!(reason.contains("blade offset command"), "{reason}")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn compensation_must_fit_the_geometry() {
        let mut p = plotter(HpglVariant::Plain);
        p.knife_compensation = KnifeCompensation::Host {
            offset_mm: 0.25,
            pivot_threshold_deg: 0.0,
        };
        let paths = [path(&[(0.0, 0.0), (1.0, 0.0)], "a")];
        assert!(matches!(
            emit(&paths, &p),
            Err(EmitError::CompensationMismatch { .. })
        ));
        assert!(emit_as(&paths, GeometryKind::HostAxis { offset_mm: 0.25 }, &p).is_ok());
        assert!(emit_as(&paths, GeometryKind::HostCalibration, &p).is_ok());
        assert!(matches!(
            emit_as(&paths, GeometryKind::HostAxis { offset_mm: 0.3 }, &p),
            Err(EmitError::CompensationMismatch { .. })
        ));
        let none = plotter(HpglVariant::Plain);
        for g in [
            GeometryKind::HostAxis { offset_mm: 0.25 },
            GeometryKind::HostCalibration,
        ] {
            assert!(matches!(
                emit_as(&paths, g, &none),
                Err(EmitError::CompensationMismatch { .. })
            ));
        }
    }

    #[test]
    fn a_speed_outside_the_cutters_vs_range_is_refused_never_clamped() {
        let paths = [path(&[(0.0, 0.0), (1.0, 0.0)], "a")];
        let with = |v: u16| {
            let mut p = plotter(HpglVariant::Plain);
            p.protocol = Protocol::Hpgl {
                variant: HpglVariant::Plain,
                speed: Some(v),
                swap_xy: false,
                pacing: Default::default(),
                vs_range: Some([20, 400]),
            };
            p
        };
        for v in [19, 401] {
            assert_eq!(
                emit(&paths, &with(v)),
                Err(EmitError::OutOfRange {
                    field: "speed",
                    value: v.into(),
                    min: 20,
                    max: 400
                })
            );
        }
        let job = emit(&paths, &with(400)).unwrap();
        assert!(text(&job).starts_with("IN;VS400;PU;"), "{}", text(&job));
    }

    fn with_protocol(variant: HpglVariant, speed: Option<u16>, swap_xy: bool) -> PlotterProfile {
        let mut p = plotter(variant);
        p.protocol = Protocol::Hpgl {
            variant,
            speed,
            swap_xy,
            pacing: Default::default(),
            vs_range: None,
        };
        p
    }

    #[test]
    fn swap_writes_feed_first_and_checks_each_axis_against_its_own_limit() {
        let mut p = with_protocol(HpglVariant::Plain, None, true);
        let mut roll = mat(300.0, 1000.0, 0.0, 0.0);
        roll.kind = MediaKind::Roll;
        p.media = vec![roll];
        // x = 290 * 40 = 11600 (limit 12000), y = 900 * 40 = 36000 (limit 40000): y first.
        let job = emit(&[path(&[(0.0, 0.0), (290.0, 900.0)], "a")], &p).unwrap();
        assert!(text(&job).contains("PD;PA36000,11600;"), "{}", text(&job));
        // 310 * 40 = 12400 is past the width, though it would fit the first number's limit.
        let r = emit(&[path(&[(0.0, 0.0), (310.0, 0.0)], "a")], &p);
        assert!(
            matches!(r, Err(EmitError::CoordinateOutOfRange { axis: "x", value, max: 12000, .. }) if value == 12400.0),
            "{r:?}"
        );
        // A y past the height is still refused as y.
        let r = emit(&[path(&[(0.0, 0.0), (0.0, 1001.0)], "a")], &p);
        assert!(
            matches!(
                r,
                Err(EmitError::CoordinateOutOfRange {
                    axis: "y",
                    max: 40000,
                    ..
                })
            ),
            "{r:?}"
        );
    }

    #[test]
    fn jinka_form_has_one_point_per_command_and_no_padding() {
        let points: Vec<(f64, f64)> = (0..20).map(|i| (f64::from(i), 1.0)).collect();
        let paths = [
            path(&points, "long"),
            path(&[(50.0, 5.0), (80.0, 5.0)], "b"),
        ];
        let job = emit(&paths, &plotter(HpglVariant::JinkaPage)).unwrap();
        let t = text(&job);
        assert!(t.starts_with("IN;PU300,540;PD340,540;"), "{t}");
        assert!(t.ends_with("PD3500,700;PU0,0;PG;\r\n"), "{t}");
        assert!(
            !t.contains("PA") && !t.contains("PU;") && !t.contains("PD;"),
            "{t}"
        );
        assert_eq!(t.matches("\r\n").count(), 1, "{t}");
        for l in &job.listing {
            assert!(!l.command.contains([';', '\r', '\n']), "{l:?}");
            if let Some(args) = l
                .command
                .strip_prefix("PU")
                .or(l.command.strip_prefix("PD"))
            {
                assert_eq!(args.split(',').count(), 2, "{l:?}");
            }
        }
        let rows: Vec<(&str, &str)> = job
            .listing
            .iter()
            .map(|l| (l.command.as_str(), l.note.as_str()))
            .collect();
        assert_eq!(rows[0], ("IN", "Initialize"));
        assert_eq!(rows[1], ("PU300,540", "long"));
        assert_eq!(rows[2], ("PD340,540", "long"));
        assert_eq!(
            rows[rows.len() - 4..],
            [
                ("PU2300,700", "b"),
                ("PD3500,700", "b"),
                ("PU0,0", "Lift and go back to 0,0"),
                ("PG", "End the page (Jinka)"),
            ]
        );
        assert_eq!(job.listing.len(), 1 + 20 + 2 + 2);
    }

    #[test]
    fn a_jinka_preset_with_a_speed_is_refused_before_any_byte() {
        let paths = [path(&[(0.0, 0.0), (1.0, 0.0)], "a")];
        let r = emit(
            &paths,
            &with_protocol(HpglVariant::JinkaPage, Some(20), false),
        );
        match r {
            Err(EmitError::InvalidProfile { reason }) => {
                assert!(reason.contains("Jinka"), "{reason}")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn swap_writes_feed_first_in_the_line_forms_too() {
        let paths = [path(&[(10.0, 20.0), (40.0, 20.0)], "a")];
        for (variant, end) in [
            (HpglVariant::LinePerCommand, "\n"),
            (HpglVariant::LinePerCommandCrLf, "\r\n"),
            (HpglVariant::LinePerCommandPadded, "\n"),
        ] {
            let plain = text(&emit(&paths, &with_protocol(variant, None, false)).unwrap());
            let swapped = emit(&paths, &with_protocol(variant, None, true)).unwrap();
            let t = text(&swapped);
            // x = 10 mm + 7.5 mm origin = 700, y = 20 mm + 12.5 mm origin = 1300.
            assert!(
                plain.contains(&format!("PU;{end}PA700,1300;{end}")),
                "{plain}"
            );
            assert!(
                t.contains(&format!("PU;{end}PA1300,700;{end}")),
                "{variant:?}: {t}"
            );
            assert!(
                t.contains(&format!("PD;{end}PA1300,1900;{end}")),
                "{variant:?}: {t}"
            );
            assert!(t.contains(&format!("PU0,0;{end}")), "{variant:?}: {t}");
            assert_eq!(check_safe(&swapped.bytes, variant), Ok(()), "{variant:?}");
        }
    }

    #[test]
    fn padded_form_ends_with_vevor_padding() {
        use crate::hpgl::VEVOR_PADDING;
        let paths = [path(&[(10.0, 20.0), (40.0, 20.0), (40.0, 30.0)], "a")];
        let job = emit(&paths, &plotter(HpglVariant::LinePerCommandPadded)).unwrap();
        assert!(job.bytes.ends_with(VEVOR_PADDING), "{}", text(&job));
        let body = &job.bytes[..job.bytes.len() - VEVOR_PADDING.len()];
        assert!(body.ends_with(b"PU0,0;\n"), "{}", text(&job));
        assert_eq!(
            check_safe(&job.bytes, HpglVariant::LinePerCommandPadded),
            Ok(())
        );
        assert_eq!(pa_counts(&job), [1, 1, 1]);
        assert!(job.listing.iter().all(|l| !l.command.contains(['@', ' '])));
    }

    #[test]
    fn crlf_form_ends_every_command_with_cr_lf() {
        let paths = [path(&[(10.0, 20.0), (40.0, 20.0), (40.0, 30.0)], "a")];
        let job = emit(&paths, &plotter(HpglVariant::LinePerCommandCrLf)).unwrap();
        let t = text(&job);
        assert!(t.ends_with("PU0,0;\r\n "), "{t}");
        assert_eq!(t.matches(';').count(), t.matches(";\r\n").count(), "{t}");
        assert_eq!(pa_counts(&job), [1, 1, 1]);
        assert!(
            job.listing
                .iter()
                .all(|l| !l.command.contains(['\r', '\n', ';']))
        );
    }

    #[test]
    fn speed_out_of_range_is_refused() {
        let paths = [path(&[(0.0, 0.0), (1.0, 0.0)], "a")];
        for v in [0, 1001] {
            let mut p = plotter(HpglVariant::Plain);
            p.protocol = Protocol::Hpgl {
                variant: HpglVariant::Plain,
                speed: Some(v),
                swap_xy: false,
                pacing: Default::default(),
                vs_range: None,
            };
            assert_eq!(
                emit(&paths, &p),
                Err(EmitError::OutOfRange {
                    field: "speed",
                    value: v.into(),
                    min: 1,
                    max: 1000
                })
            );
        }
        for v in [1, 1000] {
            let mut p = plotter(HpglVariant::PenSelect);
            p.protocol = Protocol::Hpgl {
                variant: HpglVariant::PenSelect,
                speed: Some(v),
                swap_xy: false,
                pacing: Default::default(),
                vs_range: None,
            };
            let job = emit(&paths, &p).unwrap();
            assert!(text(&job).starts_with(&format!("IN;SP1;VS{v};PU;")));
        }
    }

    #[test]
    fn wrong_units_are_refused() {
        let mut p = plotter(HpglVariant::Plain);
        p.units_per_mm = 20.0;
        let r = emit(&[path(&[(0.0, 0.0), (1.0, 0.0)], "a")], &p);
        assert!(matches!(r, Err(EmitError::InvalidProfile { .. })), "{r:?}");
    }

    #[test]
    fn a_scale_out_of_range_is_refused() {
        let mut p = plotter(HpglVariant::Plain);
        p.scale_x = 0.0;
        let r = emit(&[path(&[(0.0, 0.0), (1.0, 0.0)], "a")], &p);
        assert!(matches!(r, Err(EmitError::InvalidProfile { .. })), "{r:?}");
    }

    #[test]
    fn a_job_of_collapsed_paths_is_an_error() {
        let c = path(&[(60.0, 30.0), (60.004, 30.0)], "c");
        let p = plotter(HpglVariant::Plain);
        assert_eq!(emit(&[c], &p), Err(EmitError::EmptyJob));
        assert_eq!(
            emit(&[path(&[(1.0, 1.0)], "one")], &p),
            Err(EmitError::EmptyJob)
        );
    }

    #[test]
    fn unknown_media_is_refused() {
        let p = plotter(HpglVariant::Plain);
        let r = emit_job(
            &[path(&[(0.0, 0.0), (1.0, 0.0)], "a")],
            GeometryKind::Tip,
            &p,
            "nope",
        );
        assert!(matches!(r, Err(EmitError::UnknownMedia { .. })), "{r:?}");
    }

    #[test]
    fn a_gpgl_profile_is_not_hpgl() {
        let p = ProfileStore::system()
            .plotter("file-output-gpgl-cameo2")
            .unwrap();
        let id = p.media[0].id.clone();
        let r = emit_job(
            &[path(&[(0.0, 0.0), (1.0, 0.0)], "a")],
            GeometryKind::Tip,
            &p,
            &id,
        );
        assert_eq!(r, Err(EmitError::NotHpgl));
        assert_eq!(
            EmitError::NotHpgl.to_string(),
            "internal error: this machine does not write HPGL"
        );
    }

    #[test]
    fn listing_names_the_paths() {
        let mut p = plotter(HpglVariant::PenSelect);
        p.protocol = Protocol::Hpgl {
            variant: HpglVariant::PenSelect,
            speed: Some(20),
            swap_xy: false,
            pacing: Default::default(),
            vs_range: None,
        };
        let paths = [
            path(&[(10.0, 20.0), (40.0, 20.0)], "path A"),
            path(&[(50.0, 5.0), (80.0, 5.0), (80.0, 9.0)], "path B"),
        ];
        let job = emit(&paths, &p).unwrap();
        let rows: Vec<(&str, &str)> = job
            .listing
            .iter()
            .map(|l| (l.command.as_str(), l.note.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("IN", "Initialize"),
                ("SP1", "Select pen 1 (the knife)"),
                ("VS20", "Speed 20 (in your cutter's own unit)"),
                ("PU", "path A"),
                ("PA700,1300", "path A"),
                ("PD", "path A"),
                ("PA1900,1300", "path A"),
                ("PU", "path B"),
                ("PA2300,700", "path B"),
                ("PD", "path B"),
                ("PA3500,700,3500,860", "path B"),
                ("PU0,0", "Lift and go back to 0,0"),
                ("SP0", "Put the pen away"),
            ]
        );
        assert_eq!(job.bytes.last(), Some(&b' '));
    }

    #[test]
    fn line_form_listing_has_no_lf() {
        let job = emit(
            &[path(&[(10.0, 20.0), (40.0, 20.0)], "a")],
            &plotter(HpglVariant::LinePerCommand),
        )
        .unwrap();
        assert!(job.listing.iter().all(|l| !l.command.contains(['\n', ';'])));
        assert_eq!(job.listing.len(), 6);
        assert!(text(&job).ends_with("PU0,0;\n "));
    }
}

//! Auto-copy groups: a group that fills its frame with linked copies of
//! one unit (an object or a plain group). This module holds the count
//! search, the plan of a group's units and the texts the commands and the
//! window share.
//!
//! The count is a pure function of the settings, the source's layout
//! member and the obstacles near the frame. It never depends on the count
//! the group had before.

use flatcraft_core::auto_arrange::{AutoArrange, Layout, MAX_AUTO_COPIES};
use flatcraft_core::document::ObjectId;
use kurbo::Rect;

use super::layout::{Arranged, Member, arrange, grid_layout, pack_layout};
use super::pass::{touches, zone};

/// Why a copy of an Auto-copy group cannot be deleted or taken out.
pub const COPIES_SELF: &str =
    "The Auto-copy group makes its copies itself. Set a count or change the frame.";

/// Why nothing else can go into an Auto-copy group.
pub const ONLY_OWN: &str = "An Auto-copy group only holds copies of its own object.";

/// Why the copies of an Auto-copy group cannot be unlinked or linked anew.
pub const LINKS_STAY: &str = "The copies of an Auto-copy group stay linked. Turn it into a normal group or ungroup it first to unlink them.";

/// Why a count above the limit is refused.
pub const TOO_MANY: &str = "An Auto-copy group holds at most 500 copies.";

/// What the inspector says when "as many as fit" stopped at the limit.
pub const LIMIT_NOTE: &str = "Filled to the limit of 500 copies.";

/// Why an Auto-copy group cannot be made from the selection.
pub const ONE_UNIT: &str = "Select one object or one group first.";

/// Why a whole copy of a group source cannot be turned, mirrored or
/// scaled, or one object inside it moved.
pub const UNIT_SHAPE: &str = "Change the objects inside a copy one at a time, and every copy follows. To change a whole copy, turn the group into a normal group first.";

/// Why a test pattern or an outline cannot be the source.
pub const NOT_THIS_KIND: &str = "Test patterns and outlines cannot be copied this way.";

/// The answer of [`fill`]: how many units fit, and whether the search
/// stopped at [`MAX_AUTO_COPIES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub count: u32,
    pub filled_to_limit: bool,
}

/// The units of an Auto-copy group: how many, whether that is the limit
/// reached by "as many as fit", and their places. The keys of `arranged`
/// are unit indices 0..count in group order.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyPlan {
    pub count: u32,
    pub filled_to_limit: bool,
    pub arranged: Arranged<u32>,
}

#[cfg(test)]
thread_local! {
    /// The `pack_layout` and `grid_layout` runs [`fill`] made on this thread.
    static LAYOUT_RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts one layout run of [`fill`] (in tests only).
fn counted() {
    #[cfg(test)]
    LAYOUT_RUNS.with(|c| c.set(c.get() + 1));
}

/// `count` units, each the size of `source`.
fn units(source: &Member<ObjectId>, count: u32) -> Vec<Member<u32>> {
    (0..count)
        .map(|k| Member {
            key: k,
            size: source.size,
            turned_size: source.turned_size,
        })
        .collect()
}

/// The obstacles that can change the layout of `settings`' frame: those
/// that touch its zone (the frame grown by the spacing).
fn near(settings: &AutoArrange, obstacles: &[Rect]) -> Vec<Rect> {
    let z = zone(settings);
    obstacles
        .iter()
        .copied()
        .filter(|o| touches(*o, z))
        .collect()
}

/// As many units like `source` as fit the frame of `settings`, at least 1
/// and at most [`MAX_AUTO_COPIES`]; `settings.copies` is not looked at.
/// `obstacles` are filtered like for [`arrange`] (empty when Arrange
/// around others is off).
///
/// Pack tight packs [`MAX_AUTO_COPIES`] alike units once: alike boxes take
/// their spots in key order and the free space only shrinks, so the number
/// placed is the number that counting up from 1 finds. Grid bisects on
/// "all n fit" (at most 11 layouts): the answer n always fits (or is 1)
/// and n + 1 does not (or n is the limit). Where fitting only grows with
/// n, as with no obstacle near or with Left and Top, that is the count
/// that counting up finds.
pub fn fill(settings: &AutoArrange, source: &Member<ObjectId>, obstacles: &[Rect]) -> Fill {
    let near = near(settings, obstacles);
    fill_near(settings, source, &near)
}

/// [`fill`] with the obstacles already cut down to the zone.
fn fill_near(settings: &AutoArrange, source: &Member<ObjectId>, near: &[Rect]) -> Fill {
    let members = units(source, MAX_AUTO_COPIES);
    let (frame, spacing) = (settings.frame, settings.spacing_mm);
    let limit = |count: u32| Fill {
        count,
        filled_to_limit: count == MAX_AUTO_COPIES,
    };
    match settings.layout {
        Layout::Pack => {
            counted();
            let placed = pack_layout(frame, spacing, settings.allow_turning, &members, near)
                .places
                .len();
            limit((placed as u32).clamp(1, MAX_AUTO_COPIES))
        }
        Layout::Grid => {
            let fits = |n: u32| {
                counted();
                grid_layout(
                    frame,
                    spacing,
                    settings.across,
                    settings.down,
                    &members[..n as usize],
                    near,
                )
                .overflow
                .is_empty()
            };
            if !fits(1) {
                return limit(1);
            }
            if fits(MAX_AUTO_COPIES) {
                return limit(MAX_AUTO_COPIES);
            }
            let (mut lo, mut hi) = (1, MAX_AUTO_COPIES);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if fits(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            limit(lo)
        }
    }
}

/// The units of an Auto-copy group with `settings`: its set count, or
/// [`fill`] when none is set, arranged with the obstacles near the frame.
/// A unit that does not fit is in the overflow.
pub fn plan(settings: &AutoArrange, source: &Member<ObjectId>, obstacles: &[Rect]) -> CopyPlan {
    let near = near(settings, obstacles);
    let set = settings.copies.as_ref().and_then(|c| c.count);
    let (count, filled_to_limit) = match set {
        Some(n) => (n.clamp(1, MAX_AUTO_COPIES), false),
        None => {
            let f = fill_near(settings, source, &near);
            (f.count, f.filled_to_limit)
        }
    };
    CopyPlan {
        count,
        filled_to_limit,
        arranged: arrange(settings, &units(source, count), &near),
    }
}

/// The count badge next to the pointer: "1 copy", "12 copies", "500
/// copies, the limit", "9 copies, 2 don't fit".
pub fn badge(plan: &CopyPlan) -> String {
    let n = plan.count;
    let copies = if n == 1 {
        "1 copy".to_string()
    } else {
        format!("{n} copies")
    };
    match plan.arranged.overflow.len() {
        0 if plan.filled_to_limit => format!("{copies}, the limit"),
        0 => copies,
        1 => format!("{copies}, 1 doesn't fit"),
        left => format!("{copies}, {left} don't fit"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::PACK_ORDER_RUNS;
    use flatcraft_core::auto_arrange::{Across, AutoCopies, Down};
    use kurbo::Size;

    fn member(w: f64, h: f64, turning: bool) -> Member<ObjectId> {
        Member {
            key: ObjectId(1),
            size: Size::new(w, h),
            turned_size: turning.then(|| Size::new(h, w)),
        }
    }

    fn settings(frame: Rect, layout: Layout, spacing: f64) -> AutoArrange {
        AutoArrange {
            layout,
            spacing_mm: spacing,
            ..AutoArrange::new(frame)
        }
    }

    fn frame(w: f64, h: f64) -> Rect {
        Rect::new(10.0, 20.0, 10.0 + w, 20.0 + h)
    }

    /// A 30x30 box inside `f`, 3 mm in from its left and 5 mm from its top.
    fn the_box(f: Rect) -> Rect {
        Rect::from_origin_size((f.x0 + 3.0, f.y0 + 5.0), (30.0, 30.0))
    }

    fn overflows(s: &AutoArrange, m: &Member<ObjectId>, obstacles: &[Rect], n: u32) -> bool {
        !arrange(s, &units(m, n), obstacles).overflow.is_empty()
    }

    /// The reference: count up from 1 until one more does not fit.
    fn count_up(s: &AutoArrange, m: &Member<ObjectId>, obstacles: &[Rect]) -> u32 {
        let mut last = 1;
        for n in 1..=MAX_AUTO_COPIES {
            if overflows(s, m, obstacles, n) {
                break;
            }
            last = n;
        }
        last
    }

    const FRAMES: [(f64, f64); 3] = [(100.0, 100.0), (37.0, 83.0), (250.0, 40.0)];

    fn members() -> [Member<ObjectId>; 3] {
        [
            member(20.0, 10.0, true),
            member(20.0, 10.0, false),
            member(9.5, 9.5, true),
        ]
    }

    fn runs() -> (u64, u64) {
        (
            LAYOUT_RUNS.with(std::cell::Cell::get),
            PACK_ORDER_RUNS.with(std::cell::Cell::get),
        )
    }

    #[test]
    fn pack_counts_like_counting_up() {
        for (w, h) in FRAMES {
            let f = frame(w, h);
            for m in members() {
                for spacing in [0.0, 5.0] {
                    let s = settings(f, Layout::Pack, spacing);
                    for obstacles in [vec![], vec![the_box(f)]] {
                        assert_eq!(
                            fill(&s, &m, &obstacles).count,
                            count_up(&s, &m, &obstacles),
                            "{w}x{h} {m:?} spacing {spacing} {obstacles:?}"
                        );
                    }
                }
            }
        }
    }

    const ACROSS: [Across; 4] = [Across::Left, Across::Centre, Across::Right, Across::Spread];
    const DOWN: [Down; 4] = [Down::Top, Down::Middle, Down::Bottom, Down::Spread];

    fn grid(f: Rect, spacing: f64, across: Across, down: Down) -> AutoArrange {
        AutoArrange {
            across,
            down,
            ..settings(f, Layout::Grid, spacing)
        }
    }

    #[test]
    fn grid_counts_like_counting_up_where_fitting_only_grows() {
        for (w, h) in FRAMES {
            let f = frame(w, h);
            for m in members() {
                for spacing in [0.0, 5.0] {
                    for across in ACROSS {
                        for down in DOWN {
                            let s = grid(f, spacing, across, down);
                            assert_eq!(
                                fill(&s, &m, &[]).count,
                                count_up(&s, &m, &[]),
                                "{w}x{h} {m:?} spacing {spacing} {across:?} {down:?}"
                            );
                        }
                    }
                    let s = grid(f, spacing, Across::Left, Down::Top);
                    let obstacles = [the_box(f)];
                    assert_eq!(
                        fill(&s, &m, &obstacles).count,
                        count_up(&s, &m, &obstacles),
                        "{w}x{h} {m:?} spacing {spacing} Left Top with the box"
                    );
                }
            }
        }
    }

    #[test]
    fn grid_with_an_obstacle_finds_a_count_where_one_more_does_not_fit() {
        for (w, h) in FRAMES {
            let f = frame(w, h);
            let obstacles = [the_box(f)];
            for m in members() {
                for spacing in [0.0, 5.0] {
                    for across in ACROSS {
                        for down in DOWN {
                            let s = grid(f, spacing, across, down);
                            let n = fill(&s, &m, &obstacles).count;
                            let why = format!("{w}x{h} {m:?} {spacing} {across:?} {down:?}: {n}");
                            assert!(n == 1 || !overflows(&s, &m, &obstacles, n), "{why}");
                            assert!(
                                n == MAX_AUTO_COPIES || overflows(&s, &m, &obstacles, n + 1),
                                "{why}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn nothing_fits_keeps_one_in_overflow() {
        let m = member(50.0, 50.0, true);
        for layout in [Layout::Pack, Layout::Grid] {
            let p = plan(&settings(frame(20.0, 20.0), layout, 5.0), &m, &[]);
            assert_eq!(p.count, 1, "{layout:?}");
            assert!(!p.filled_to_limit);
            assert_eq!(p.arranged.overflow, vec![0], "{layout:?}");
            assert_eq!(badge(&p), "1 copy, 1 doesn't fit");
        }
    }

    #[test]
    fn a_big_frame_fills_to_the_limit() {
        let m = member(5.0, 5.0, true);
        for layout in [Layout::Pack, Layout::Grid] {
            let s = settings(frame(1000.0, 1000.0), layout, 5.0);
            assert_eq!(
                fill(&s, &m, &[]),
                Fill {
                    count: 500,
                    filled_to_limit: true
                }
            );
            let p = plan(&s, &m, &[]);
            assert!(p.arranged.overflow.is_empty());
            assert_eq!(badge(&p), "500 copies, the limit");
        }
    }

    #[test]
    fn a_count_is_kept_and_the_rest_overflows() {
        let m = member(20.0, 20.0, true);
        for layout in [Layout::Pack, Layout::Grid] {
            let mut s = settings(frame(60.0, 40.0), layout, 0.0);
            assert_eq!(fill(&s, &m, &[]).count, 6, "{layout:?}");
            s.copies = Some(AutoCopies {
                source: ObjectId(1),
                count: Some(9),
            });
            let p = plan(&s, &m, &[]);
            assert_eq!(p.count, 9);
            assert!(!p.filled_to_limit);
            assert_eq!(p.arranged.overflow.len(), 3);
            assert_eq!(p.arranged.places.len(), 9, "overflow row included");
            assert_eq!(badge(&p), "9 copies, 3 don't fit");
        }
    }

    #[test]
    fn the_badge_counts() {
        let p = |count, overflow: Vec<u32>| CopyPlan {
            count,
            filled_to_limit: false,
            arranged: Arranged {
                places: Vec::new(),
                overflow,
            },
        };
        assert_eq!(badge(&p(1, vec![])), "1 copy");
        assert_eq!(badge(&p(12, vec![])), "12 copies");
        assert_eq!(badge(&p(9, vec![8])), "9 copies, 1 doesn't fit");
        assert_eq!(badge(&p(9, vec![7, 8])), "9 copies, 2 don't fit");
    }

    #[test]
    fn far_obstacles_are_not_looked_at() {
        let m = member(12.0, 7.0, true);
        let f = frame(100.0, 80.0);
        let far: Vec<Rect> = (0..1000)
            .map(|i| Rect::from_origin_size((5000.0 + 20.0 * f64::from(i), 3000.0), (10.0, 10.0)))
            .collect();
        for layout in [Layout::Pack, Layout::Grid] {
            let s = settings(f, layout, 5.0);
            assert_eq!(plan(&s, &m, &far), plan(&s, &m, &[]), "{layout:?}");
            assert_eq!(near(&s, &far), Vec::<Rect>::new());
        }
        // One near box among them is kept.
        let mut some = far.clone();
        some.push(the_box(f));
        assert_eq!(
            near(&settings(f, Layout::Pack, 5.0), &some),
            vec![the_box(f)]
        );
    }

    #[test]
    fn one_search_on_500_members_stays_small() {
        let m = member(5.0, 5.0, true);
        let s = settings(frame(1000.0, 1000.0), Layout::Pack, 5.0);
        let (l0, p0) = runs();
        assert!(fill(&s, &m, &[]).filled_to_limit);
        let (l1, p1) = runs();
        assert_eq!((l1 - l0, p1 - p0), (1, 1), "one layout, one pack order");

        // The limit, and a count in the middle that bisects.
        for f in [frame(1000.0, 1000.0), frame(160.0, 150.0)] {
            let s = settings(f, Layout::Grid, 5.0);
            let (l0, _) = runs();
            let n = fill(&s, &m, &[]).count;
            let (l1, _) = runs();
            assert!(l1 - l0 <= 11, "{} grid layouts for {n}", l1 - l0);
        }
        let n = fill(&settings(frame(160.0, 150.0), Layout::Grid, 5.0), &m, &[]).count;
        assert_eq!(n, 240, "16 across, 15 down");
    }
}

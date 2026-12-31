//! Reading the rings and shapes of a base geometry, and a small cache of
//! the result.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use flatcraft_core::geometry::CutPath;
use flatcraft_core::shapes::{Ring, RingKey, Shape, ShapeIndex};
use flatcraft_path::containment::{point_in_ring, signed_area};
use flatcraft_path::plan::DEFAULT_TOLERANCE_MM as TOL;
use kurbo::{BezPath, PathEl, Point, Rect};

/// Below this area in mm² a closed ring has no centroid of its own; its
/// box centre stands in.
const MIN_AREA_MM2: f64 = 1e-12;

/// The subpaths of `path` with their real curves, and whether each is
/// closed. A new subpath starts at every `MoveTo`, and after a `ClosePath`
/// that more segments follow without a `MoveTo`: that one starts at the
/// closing point. A subpath with no segment (a lone `MoveTo`) is left out.
pub fn subpaths(path: &BezPath) -> Vec<(BezPath, bool)> {
    let mut out = Vec::new();
    let mut current = BezPath::new();
    let mut start = Point::ORIGIN;
    let mut segments = 0usize;
    let mut finish = |current: &mut BezPath, segments: &mut usize, closed: bool| {
        let part = std::mem::take(current);
        if *segments > 0 {
            out.push((part, closed));
        }
        *segments = 0;
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                finish(&mut current, &mut segments, false);
                start = p;
                current.move_to(p);
            }
            PathEl::LineTo(_) | PathEl::QuadTo(..) | PathEl::CurveTo(..) => {
                if current.elements().is_empty() {
                    current.move_to(start);
                }
                current.push(*el);
                segments += 1;
            }
            PathEl::ClosePath => {
                if !current.elements().is_empty() {
                    current.close_path();
                }
                finish(&mut current, &mut segments, true);
            }
        }
    }
    finish(&mut current, &mut segments, false);
    out
}

/// One ring before nesting: where it is and its flattened points.
struct Flat {
    path: usize,
    sub: usize,
    closed: bool,
    points: Vec<Point>,
    bounds: Rect,
    area: f64,
}

/// The flattened points of one subpath; a closed ring without a last point
/// that repeats its start.
fn flatten(part: &BezPath, closed: bool) -> Vec<Point> {
    let mut points = Vec::new();
    flatcraft_path::flatten::lines(part, TOL, |el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => points.push(p),
        _ => {}
    });
    if closed {
        while points.len() > 1 && points.last() == points.first() {
            points.pop();
        }
    }
    points
}

/// The rings and shapes of `base`: every subpath of every path in base
/// order is a ring. A closed ring's depth is the number of other closed
/// rings that hold its first point; an open ring has depth 0 and is a
/// shape of its own.
pub fn compute(base: &[CutPath]) -> ShapeIndex {
    let mut flats = Vec::new();
    for (path, cut) in base.iter().enumerate() {
        for (sub, (part, closed)) in subpaths(&cut.path).into_iter().enumerate() {
            let points = flatten(&part, closed);
            let Some(&first) = points.first() else {
                continue;
            };
            let bounds = points
                .iter()
                .fold(Rect::from_points(first, first), |r, p| r.union_pt(*p));
            let area = if closed { signed_area(&points) } else { 0.0 };
            flats.push(Flat {
                path,
                sub,
                closed,
                points,
                bounds,
                area,
            });
        }
    }

    // The closed rings that hold each ring's first point.
    let can_hold = |f: &Flat| f.closed && f.points.len() > 2;
    let holders: Vec<Vec<usize>> = (0..flats.len())
        .map(|i| {
            if !flats[i].closed {
                return Vec::new();
            }
            let q = flats[i].points[0];
            (0..flats.len())
                .filter(|&j| j != i && can_hold(&flats[j]) && flats[j].bounds.contains(q))
                .filter(|&j| point_in_ring(q, &flats[j].points) == Some(true))
                .collect()
        })
        .collect();
    let depth: Vec<usize> = holders.iter().map(Vec::len).collect();

    // The nearest holder: one level up, the smallest. Overlapping rings can
    // make the depths disagree; then the smallest holder further out.
    let smallest = |cands: &mut dyn Iterator<Item = usize>| {
        cands.min_by(|&a, &b| flats[a].area.abs().total_cmp(&flats[b].area.abs()))
    };
    let parent: Vec<Option<usize>> = (0..flats.len())
        .map(|i| {
            let d = depth[i];
            if d == 0 {
                return None;
            }
            let hs = &holders[i];
            smallest(&mut hs.iter().copied().filter(|&h| depth[h] + 1 == d))
                .or_else(|| smallest(&mut hs.iter().copied().filter(|&h| depth[h] < d)))
        })
        .collect();

    // A ring is a hole when its depth is odd and its parent is an outer
    // ring. Parents are shallower, so they are decided first.
    let mut order: Vec<usize> = (0..flats.len()).collect();
    order.sort_by_key(|&i| depth[i]);
    let mut hole = vec![false; flats.len()];
    for &i in &order {
        hole[i] = depth[i] % 2 == 1 && parent[i].is_some_and(|p| !hole[p]);
    }

    // Shapes in base order of their outer ring, holes in base order.
    let mut shape_of = vec![usize::MAX; flats.len()];
    let mut shapes: Vec<Shape> = Vec::new();
    for i in 0..flats.len() {
        if !hole[i] {
            shape_of[i] = shapes.len();
            shapes.push(Shape {
                outer: i,
                holes: Vec::new(),
            });
        }
    }
    for i in 0..flats.len() {
        if hole[i] {
            let outer = parent[i].expect("a hole has a parent");
            shape_of[i] = shape_of[outer];
            shapes[shape_of[outer]].holes.push(i);
        }
    }

    let rings = flats
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            let key = key_of(&f, hole[i]);
            Ring {
                path: f.path,
                sub: f.sub,
                closed: f.closed,
                hole: hole[i],
                depth: depth[i],
                parent: parent[i],
                shape: shape_of[i],
                key,
                flat: f.points,
                bounds: f.bounds,
            }
        })
        .collect();
    ShapeIndex { rings, shapes }
}

/// The key of a ring: the area centroid and area of a closed one, the box
/// centre and length of an open one, and its box sides.
fn key_of(f: &Flat, hole: bool) -> RingKey {
    let b = f.bounds;
    let box_centre = [b.center().x, b.center().y];
    let (centre_mm, measure) = if f.closed {
        let centre = if f.area.abs() > MIN_AREA_MM2 {
            centroid(&f.points, f.area)
        } else {
            box_centre
        };
        (centre, f.area.abs())
    } else {
        let length = f.points.windows(2).map(|w| w[0].distance(w[1])).sum();
        (box_centre, length)
    };
    RingKey {
        hole,
        closed: f.closed,
        centre_mm,
        size_mm: [b.width(), b.height()],
        measure,
    }
}

/// The area centroid of the polygon `ring` whose signed area is `area`.
/// The points are taken relative to the first one, so far-off rings keep
/// their precision.
fn centroid(ring: &[Point], area: f64) -> [f64; 2] {
    let o = ring[0];
    let n = ring.len();
    let (mut cx, mut cy) = (0.0, 0.0);
    for i in 0..n {
        let a = ring[i] - o;
        let b = ring[(i + 1) % n] - o;
        let cross = a.x * b.y - b.x * a.y;
        cx += (a.x + b.x) * cross;
        cy += (a.y + b.y) * cross;
    }
    [o.x + cx / (6.0 * area), o.y + cy / (6.0 * area)]
}

/// How many indexes the cache keeps.
const CACHE_LEN: usize = 16;

/// The last indexes, the newest first, by the base they were read from.
/// Holding the base's `Arc` keeps its address from being reused. Shared by
/// every session in the process.
type Cache = VecDeque<(Arc<Vec<CutPath>>, Arc<ShapeIndex>)>;
static CACHE: Mutex<Cache> = Mutex::new(VecDeque::new());

#[cfg(feature = "build-counters")]
thread_local! {
    static COMPUTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many indexes [`index_of`] computed on this thread (not taken from
/// its cache). Per thread, so tests running at the same time do not count.
/// Test instrumentation: only with the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn computed_here() -> u64 {
    COMPUTED.with(std::cell::Cell::get)
}

/// The index of `base`: from the cache when the same base (the same `Arc`)
/// was read lately, else computed and kept. The lock is not held while
/// computing.
pub fn index_of(base: &Arc<Vec<CutPath>>) -> Arc<ShapeIndex> {
    if let Some(found) = take_hit(&mut CACHE.lock().unwrap_or_else(|e| e.into_inner()), base) {
        return found;
    }
    let computed = Arc::new(compute(base));
    #[cfg(feature = "build-counters")]
    COMPUTED.with(|n| n.set(n.get() + 1));
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    // Another thread may have read the same base meanwhile.
    if let Some(found) = take_hit(&mut cache, base) {
        return found;
    }
    cache.push_front((base.clone(), computed.clone()));
    cache.truncate(CACHE_LEN);
    computed
}

/// The index of `base` in `cache`, moved to the front.
fn take_hit(cache: &mut Cache, base: &Arc<Vec<CutPath>>) -> Option<Arc<ShapeIndex>> {
    let k = cache.iter().position(|(b, _)| Arc::ptr_eq(b, base))?;
    let hit = cache.remove(k)?;
    let found = hit.1.clone();
    cache.push_front(hit);
    Some(found)
}

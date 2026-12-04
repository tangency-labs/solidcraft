//! Whether a plate can sit flat on a body's face, and what a bolt hole square to that face would
//! pass through ([`wall_scan`]): rays along the face's inward normal through points of its
//! plane, each answered exactly on the B-rep by the body's probe ([`Probe`]): which face the ray
//! enters by, how that face bends, where the material it enters ends and on what face, and
//! whether the space after a wall is a tube's enclosed hollow. Along scan lines the places where
//! the answer changes are found by bisection to the body's zone tolerance.

use crate::affine::{direction_cosine, parallelogram_point};
use crate::form_curves::selection_normal;
use crate::measure::{point_along_line, point_distance};
use crate::probe::Probe;

/// The most points one query judges.
pub const MAX_POINTS: usize = 4096;
/// The most scan lines one query takes.
pub const MAX_LINES: usize = 256;
/// The deepest a query looks past the face, mm.
pub const MAX_REACH: f64 = 2000.0;
/// The cosine of a 14% slope, `1 / sqrt(1 + 0.14²)`: a wall's far face tilted up to this from
/// the face's plane is still a wall a plate's bolts can pass (taper washers take the slope).
pub const TAPER_COS: f64 = 0.990_341_746_674_330_2;
/// The cosine below which a far face is sloped, not parallel.
const PARALLEL_COS: f64 = 0.999_999_999;
/// The cosine below which a hit is a graze: the ray neither enters nor leaves there.
const GRAZE_COS: f64 = 1e-9;
/// The curvature (1/mm) at or below which a face is flat.
const FLAT_CURVATURE: f64 = 1e-6;
/// The segments each scan line is sampled in before its boundaries are bisected.
const LINE_SEGMENTS: usize = 64;
/// The most bisection steps per boundary.
const BISECTION_STEPS: usize = 64;
/// The most boundaries looked for between two samples of a scan line.
const BOUNDARIES_PER_SEGMENT: usize = 8;
/// The most hits one ray reads.
const MAX_HITS: usize = 256;

/// What [`wall_scan`] is asked: points and lines in the plane of one face of the probed body.
#[derive(Clone, Debug, PartialEq)]
pub struct WallQuery {
    /// The mating face, by its record index.
    pub face: usize,
    /// A point on the face's plane: the plane's coordinates start there.
    pub origin: [f64; 3],
    /// Unit, in the face's plane.
    pub x: [f64; 3],
    /// Unit, in the face's plane; `z = x × y` points into the member.
    pub y: [f64; 3],
    /// The member's axis: the tube test runs in the plane square to it.
    pub section_axis: [f64; 3],
    /// How deep to look past the face, mm (at most [`MAX_REACH`]).
    pub reach: f64,
    /// How far in front of the plane material counts as proud, mm (at most [`MAX_REACH`]).
    pub front: f64,
    /// The plane points to judge (hole centres and rims, the plate's region); at most
    /// [`MAX_POINTS`].
    pub points: Vec<[f64; 2]>,
    /// The scan segments, from their first point to their second; at most [`MAX_LINES`].
    pub lines: Vec<([f64; 2], [f64; 2])>,
}

/// What a ray along `z` through one point of the plane meets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallVerdict {
    /// It enters by the face and passes one wall (or, for a tube, a wall, the enclosed hollow
    /// and one more wall), whose far faces are parallel to the plane within a 14% slope.
    Flat,
    /// It enters by a concave curved face: a root radius (material outside its circle).
    RootRadius,
    /// It enters by a convex curved face: a corner radius.
    CornerRadius,
    /// It enters by the face, but the material goes on deeper than the wall (a web, a
    /// stiffener) or ends on a face that is not parallel to the plane.
    Behind,
    /// It misses the face, outside its outer boundary.
    Off,
    /// It misses the face inside its outer boundary: one of its holes.
    Open,
    /// Material stands in front of the plane, within `front`.
    Proud,
}

/// Where a scan line's verdict starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallRun {
    /// Where the run starts along its line, 0 at the line's first point and 1 at its second.
    pub from: f64,
    /// The verdict from there to the next run.
    pub verdict: WallVerdict,
}

/// What [`wall_scan`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct WallScan {
    /// The first wall's thickness: the thinnest wall the query's points and lines passed
    /// through; 0 when they passed none.
    pub thickness: f64,
    /// A second wall across an enclosed hollow: the member is a tube.
    pub tube: bool,
    /// A wall's far face slopes (up to 14%): taper washers.
    pub taper: bool,
    /// One verdict per query point.
    pub points: Vec<WallVerdict>,
    /// One list per query line, its runs in order along it.
    pub lines: Vec<Vec<WallRun>>,
}

/// The face's frame and the query's numbers, checked.
struct Frame {
    face: usize,
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    /// Into the member.
    z: [f64; 3],
    /// Across the member's section, square to `z`: `None` when the member's axis runs along `z`.
    w: Option<[f64; 3]>,
    front: f64,
    /// How far along a ray from `front` in front of the plane the scan reads hits.
    far: f64,
    tol: f64,
}

/// Where a ray enters or leaves the body's material.
struct Crossing {
    face: usize,
    point: [f64; 3],
    distance: f64,
    entering: bool,
    /// The cosine between the face's outward normal and the ray.
    cos: f64,
}

/// One point's ray, before the first wall's thickness is known.
#[derive(Clone, Copy)]
enum Column {
    Verdict(WallVerdict),
    /// It enters by the face and passes a wall `t` thick (and, for a tube, one more).
    Wall {
        t: f64,
        sloped: bool,
        tube: bool,
    },
}

/// What a ray along the hole axis meets in the probed body at `q`'s points and along `q`'s
/// lines: per point a [`WallVerdict`], per line the runs where its verdict holds (boundaries
/// bisected to the body's zone tolerance), the first wall's thickness and whether the member is
/// a tube or its wall tapers. A wall is the material entered by the face and left by a face
/// parallel to the plane within a 14% slope; it is the first wall where it is no thicker than
/// the thinnest such wall the query meets, else the material goes on behind it.
///
/// `None` for a query the kernel refuses: a number not finite, a face the body does not have,
/// `x` and `y` along one line, a reach or front past [`MAX_REACH`], more than [`MAX_POINTS`]
/// points or [`MAX_LINES`] lines, or a ray the kernel cannot cast.
pub fn wall_scan(p: &mut Probe<'_>, q: &WallQuery) -> Option<WallScan> {
    let f = frame(p, q)?;
    let mut first = Vec::with_capacity(q.points.len());
    for &at in &q.points {
        first.push(column(p, &f, at)?);
    }
    let mut samples = Vec::with_capacity(q.lines.len());
    for &(a, b) in &q.lines {
        let mut line = Vec::with_capacity(LINE_SEGMENTS + 1);
        for i in 0..=LINE_SEGMENTS {
            let s = fraction(i, LINE_SEGMENTS);
            line.push((s, column(p, &f, lerp(a, b, s))?));
        }
        samples.push(line);
    }
    let walls = first
        .iter()
        .chain(samples.iter().flatten().map(|(_, c)| c))
        .filter_map(|c| match *c {
            Column::Wall { t, sloped, tube } => Some((t, sloped, tube)),
            Column::Verdict(_) => None,
        });
    let (mut thickness, mut taper, mut tube) = (None::<f64>, false, false);
    for (t, sloped, through) in walls {
        thickness = Some(thickness.map_or(t, |m| m.min(t)));
        taper |= sloped;
        tube |= through;
    }
    let thickness = thickness.unwrap_or(0.0);
    let points = first
        .iter()
        .map(|c| verdict(*c, thickness, f.tol))
        .collect();
    let mut lines = Vec::with_capacity(q.lines.len());
    for (&(a, b), line) in q.lines.iter().zip(&samples) {
        lines.push(runs(p, &f, (a, b), line, thickness)?);
    }
    Some(WallScan {
        thickness,
        tube,
        taper,
        points,
        lines,
    })
}

/// `q` checked, with its frame.
fn frame(p: &mut Probe<'_>, q: &WallQuery) -> Option<Frame> {
    let finite = |v: &[f64]| v.iter().all(|c| c.is_finite());
    let numbers_ok = finite(&q.origin)
        && finite(&q.x)
        && finite(&q.y)
        && finite(&q.section_axis)
        && q.points.iter().all(|v| finite(v))
        && q.lines.iter().all(|(a, b)| finite(a) && finite(b));
    let ranges_ok = q.reach > 0.0
        && q.reach <= MAX_REACH
        && q.front >= 0.0
        && q.front <= MAX_REACH
        && q.points.len() <= MAX_POINTS
        && q.lines.len() <= MAX_LINES;
    if !(numbers_ok && ranges_ok && p.has_face(q.face)) {
        return None;
    }
    let z = selection_normal(q.x.into(), q.y.into())?;
    let z = [z.x, z.y, z.z];
    let w = selection_normal(q.section_axis.into(), z.into()).map(|w| [w.x, w.y, w.z]);
    Some(Frame {
        face: q.face,
        origin: q.origin,
        x: q.x,
        y: q.y,
        z,
        w,
        front: q.front,
        far: sum(q.front, q.reach),
        tol: p.zone_tolerance(),
    })
}

/// The ray along `z` through plane point `at`, from `front` in front of the plane.
fn column(p: &mut Probe<'_>, f: &Frame, at: [f64; 2]) -> Option<Column> {
    let on = parallelogram_point(f.origin, f.x, f.y, at[0], at[1]);
    let start = point_along_line(on, f.z, minus(f.front))?;
    let hits = crossings(p, start, f.z, f.far)?;
    let Some(first) = hits.first() else {
        return open_or_off(p, f, on);
    };
    if !first.entering {
        return Some(Column::Verdict(WallVerdict::Proud));
    }
    let depth = less(first.distance, f.front);
    if depth < minus(f.tol) {
        return Some(Column::Verdict(
            bend(p, first, depth).unwrap_or(WallVerdict::Proud),
        ));
    }
    if depth > f.tol {
        return match bend(p, first, depth) {
            Some(v) => Some(Column::Verdict(v)),
            None => open_or_off(p, f, on),
        };
    }
    if first.face != f.face && !p.lies_on_face(f.face, on, f.tol) {
        return Some(Column::Verdict(
            bend(p, first, depth).unwrap_or(WallVerdict::Off),
        ));
    }
    Some(wall(p, f, start, &hits))
}

/// The wall entered at the plane by `hits[0]` of the ray from `start`.
fn wall(p: &mut Probe<'_>, f: &Frame, start: [f64; 3], hits: &[Crossing]) -> Column {
    let behind = Column::Verdict(WallVerdict::Behind);
    let Some(exit) = hits.get(1) else {
        return behind;
    };
    if exit.cos < TAPER_COS || !flat(p, exit) {
        return behind;
    }
    let t = less(exit.distance, f.front);
    let sloped = exit.cos < PARALLEL_COS;
    let open = Column::Wall {
        t,
        sloped,
        tube: false,
    };
    let Some(next) = hits.get(2) else {
        return open;
    };
    let hollow = point_along_line(start, f.z, middle(exit.distance, next.distance));
    if !hollow.is_some_and(|h| enclosed(p, f, h)) {
        return open;
    }
    // a tube: the far wall the same way, entered and left by faces parallel to the plane
    let Some(far) = hits.get(3) else {
        return behind;
    };
    if next.cos > minus(TAPER_COS) || far.cos < TAPER_COS || !flat(p, next) || !flat(p, far) {
        return behind;
    }
    Column::Wall {
        t,
        sloped: sloped || next.cos > minus(PARALLEL_COS) || far.cos < PARALLEL_COS,
        tube: true,
    }
}

/// Where the ray from `from` along `dir` enters and leaves the material within `far` of
/// `from`, nearest first; a graze, or a hit that neither enters from outside nor leaves from
/// inside, is passed over. `None` when the kernel refuses the ray.
fn crossings(p: &mut Probe<'_>, from: [f64; 3], dir: [f64; 3], far: f64) -> Option<Vec<Crossing>> {
    let mut hits = p.ray_hits(from, dir)?;
    hits.retain(|h| h.distance >= 0.0 && h.distance <= far);
    hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    let mut out: Vec<Crossing> = Vec::new();
    for h in hits.iter().take(MAX_HITS) {
        let Some(face) = h.face else {
            continue;
        };
        let Some(cos) = p
            .outward_normal(face, h.point)
            .and_then(|n| direction_cosine(n, dir))
        else {
            continue;
        };
        let inside = out.last().is_some_and(|c| c.entering);
        let entering = cos < minus(GRAZE_COS);
        let leaving = cos > GRAZE_COS;
        // the first crossing may leave: the ray started in the material
        if (entering && !inside) || (leaving && (inside || out.is_empty())) {
            out.push(Crossing {
                face,
                point: h.point,
                distance: h.distance,
                entering,
                cos,
            });
        }
    }
    Some(out)
}

/// Whether the face the ray crosses at `c` is flat there.
fn flat(p: &mut Probe<'_>, c: &Crossing) -> bool {
    p.principal_curvatures(c.face, c.point)
        .is_some_and(|(k1, k2)| k1.abs() <= FLAT_CURVATURE && k2.abs() <= FLAT_CURVATURE)
}

/// A radius entered at `c`, `depth` from the plane: concave a root radius, convex a corner
/// radius; `None` for a flat face, or one farther from the plane than its own radius (not a
/// radius at the face's edge).
fn bend(p: &mut Probe<'_>, c: &Crossing, depth: f64) -> Option<WallVerdict> {
    let (k1, k2) = p.principal_curvatures(c.face, c.point)?;
    let (verdict, k) = if k2 < minus(FLAT_CURVATURE) {
        (WallVerdict::RootRadius, k2.abs())
    } else if k1 > FLAT_CURVATURE {
        (WallVerdict::CornerRadius, k1)
    } else {
        return None;
    };
    within_radius(depth, k).then_some(verdict)
}

/// A point the ray misses the face at: in one of the face's holes when rays along the plane,
/// just behind it, meet the body every way, else off the face.
fn open_or_off(p: &mut Probe<'_>, f: &Frame, on: [f64; 3]) -> Option<Column> {
    let behind = point_along_line(on, f.z, skin(f.tol))?;
    for (s, t) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let dir = parallelogram_point([0.0; 3], f.x, f.y, s, t);
        if !p.ray_hits(behind, dir)?.iter().any(|h| h.distance > 0.0) {
            return Some(Column::Verdict(WallVerdict::Off));
        }
    }
    Some(Column::Verdict(WallVerdict::Open))
}

/// Whether the space at `at` is enclosed by the body in the member's section plane: rays
/// across it, along `z`, along `w` and between them, all meet the body.
fn enclosed(p: &mut Probe<'_>, f: &Frame, at: [f64; 3]) -> bool {
    let Some(w) = f.w else {
        return false;
    };
    let ways = [
        (0.0, 1.0),
        (0.0, -1.0),
        (1.0, 1.0),
        (1.0, -1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
    ];
    ways.into_iter().all(|(s, t)| {
        let dir = parallelogram_point([0.0; 3], f.z, w, s, t);
        p.ray_hits(at, dir)
            .is_some_and(|hits| hits.iter().any(|h| h.distance > 0.0))
    })
}

/// A sample's verdict once the first wall's `thickness` is known.
fn verdict(c: Column, thickness: f64, tol: f64) -> WallVerdict {
    match c {
        Column::Verdict(v) => v,
        Column::Wall { t, sloped, .. } if sloped || t <= sum(thickness, tol) => WallVerdict::Flat,
        Column::Wall { .. } => WallVerdict::Behind,
    }
}

/// The runs along line `(a, b)` from its samples: where neighbouring samples differ, each
/// change between them bisected to the zone tolerance.
fn runs(
    p: &mut Probe<'_>,
    f: &Frame,
    (a, b): ([f64; 2], [f64; 2]),
    samples: &[(f64, Column)],
    thickness: f64,
) -> Option<Vec<WallRun>> {
    let length = point_distance(
        parallelogram_point(f.origin, f.x, f.y, a[0], a[1]),
        parallelogram_point(f.origin, f.x, f.y, b[0], b[1]),
    )
    .ok()?
    .value;
    let mut verdicts = samples
        .iter()
        .map(|&(s, c)| (s, verdict(c, thickness, f.tol)));
    let (mut from, mut now) = verdicts.next()?;
    let mut out = vec![WallRun {
        from: 0.0,
        verdict: now,
    }];
    for (to, next) in verdicts {
        // ponytail: a verdict narrower than a sample step can be missed; sample finer if needed
        for _ in 0..BOUNDARIES_PER_SEGMENT {
            if now == next {
                break;
            }
            let (mut lo, mut hi, mut after) = (from, to, next);
            for _ in 0..BISECTION_STEPS {
                if !wider(lo, hi, length, f.tol) {
                    break;
                }
                let mid = middle(lo, hi);
                let v = verdict(column(p, f, lerp(a, b, mid))?, thickness, f.tol);
                if v == now {
                    lo = mid;
                } else {
                    (hi, after) = (mid, v);
                }
            }
            push_run(&mut out, hi, after, length, f.tol);
            (from, now) = (hi, after);
        }
        (from, now) = (to, next);
    }
    Some(out)
}

/// `out` with a run of `verdict` from `from`: a run before it narrower than ten zone
/// tolerances (a ray grazing a face's edge, within the edge's own tolerance band) takes
/// `verdict` instead, and a run repeating the one before it is folded into that one.
fn push_run(out: &mut Vec<WallRun>, from: f64, verdict: WallVerdict, length: f64, tol: f64) {
    match out.last_mut() {
        Some(last) if !wider(last.from, from, length, skin(tol)) => last.verdict = verdict,
        _ => out.push(WallRun { from, verdict }),
    }
    let n = out.len();
    if n >= 2 && out.get(n - 2).map(|r| r.verdict) == Some(verdict) {
        out.pop();
    }
}

// The scalar steps below are a search's bookkeeping on the query's and the kernel's numbers
// (parameters along a line, distances along a ray, tolerances), not geometric quantities
// (docs/layers.md): every point and direction comes from the kernel.

#[allow(
    clippy::float_arithmetic,
    reason = "a distance along a ray reversed, not a geometric quantity (docs/layers.md)"
)]
fn minus(a: f64) -> f64 {
    -a
}

#[allow(
    clippy::float_arithmetic,
    reason = "two distances added, not a geometric quantity (docs/layers.md)"
)]
fn sum(a: f64, b: f64) -> f64 {
    a + b
}

#[allow(
    clippy::float_arithmetic,
    reason = "a distance along a ray from the plane, not a geometric quantity (docs/layers.md)"
)]
fn less(a: f64, b: f64) -> f64 {
    a - b
}

#[allow(
    clippy::float_arithmetic,
    reason = "the middle of a bisection's bracket, not a geometric quantity (docs/layers.md)"
)]
fn middle(a: f64, b: f64) -> f64 {
    a + (b - a) / 2.0
}

#[allow(
    clippy::float_arithmetic,
    clippy::cast_precision_loss,
    reason = "a sample's parameter along a scan line, not a geometric quantity (docs/layers.md)"
)]
fn fraction(i: usize, n: usize) -> f64 {
    i as f64 / n as f64
}

#[allow(
    clippy::float_arithmetic,
    reason = "a parameter along a scan line to the plane coordinates the query gives, not a geometric quantity (docs/layers.md)"
)]
fn lerp(a: [f64; 2], b: [f64; 2], s: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]
}

#[allow(
    clippy::float_arithmetic,
    reason = "a bisection's bracket compared with the zone tolerance, not a geometric quantity (docs/layers.md)"
)]
fn wider(lo: f64, hi: f64, length: f64, tol: f64) -> bool {
    (hi - lo) * length > tol
}

#[allow(
    clippy::float_arithmetic,
    reason = "a depth compared with the kernel's radius of curvature, not a geometric quantity (docs/layers.md)"
)]
fn within_radius(depth: f64, curvature: f64) -> bool {
    depth.abs() * curvature <= 1.0 + 1e-9
}

#[allow(
    clippy::float_arithmetic,
    reason = "the zone tolerance scaled for a probe depth or a sliver width, not a geometric quantity (docs/layers.md)"
)]
fn skin(tol: f64) -> f64 {
    10.0 * tol
}

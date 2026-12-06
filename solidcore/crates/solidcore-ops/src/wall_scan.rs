//! Whether a plate can sit flat on a body's face, and what a bolt hole square to that face would
//! pass through ([`wall_scan`]): rays along the face's inward normal through points of its
//! plane, each answered exactly on the B-rep by the body's probe ([`Probe`]): which face the ray
//! enters by, how that face bends, where the material it enters ends and on what face, and
//! whether the space after a wall is a tube's enclosed hollow. Along scan lines the places where
//! the answer changes are found by bisection to [`LINE_TOLERANCE`].

use std::collections::HashMap;

use crate::affine::{direction_cosine, parallelogram_point, span_along};
use crate::form_curves::selection_normal;
use crate::lines::plane_crossing;
use crate::measure::{point_along_line, point_distance};
use crate::probe::Probe;

/// The most points one query judges.
pub const MAX_POINTS: usize = 4096;
/// The most scan lines one query takes.
pub const MAX_LINES: usize = 256;
/// The most faces one query's mating face has.
pub const MAX_FACES: usize = 64;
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
/// How closely a scan line's boundaries are bisected, mm (drawing precision): the body's zone
/// tolerance when that is coarser.
pub const LINE_TOLERANCE: f64 = 0.01;
/// The segments each scan line is sampled in before its boundaries are bisected.
const LINE_SEGMENTS: usize = 64;
/// The most bisection steps per boundary.
const BISECTION_STEPS: usize = 64;
/// The most boundaries looked for between two samples of a scan line.
const BOUNDARIES_PER_SEGMENT: usize = 8;
/// The most hits one ray reads.
const MAX_HITS: usize = 256;
/// The rays across the face's box, each way, that look for its back faces.
const BACK_GRID: usize = 12;

/// What [`wall_scan`] is asked: points and lines in the plane of the probed body's mating face.
#[derive(Clone, Debug, PartialEq)]
pub struct WallQuery {
    /// The mating face, by the record indices of its faces: one face, or coplanar faces of the
    /// body (an I-section's two flange toes); at least one and at most [`MAX_FACES`].
    pub faces: Vec<usize>,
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
    /// It enters by the face, but the material goes on past the wall's back face (a web, a
    /// stiffener), or ends on a face that is not parallel to the plane within a 14% slope.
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
    /// The first wall's thickness at the plane's origin: the distance along `z` from the plane
    /// to the nearest back face there (a taper's, measured at the origin). A back face is a
    /// planar face of the body facing `z` within a 14% slope, behind the face and overlapping
    /// it in the plane. 0 when the face has no back face.
    pub thickness: f64,
    /// A second wall across an enclosed hollow: the member is a tube.
    pub tube: bool,
    /// The back face nearest the origin slopes (up to 14%): taper washers.
    pub taper: bool,
    /// One verdict per query point.
    pub points: Vec<WallVerdict>,
    /// Per query point, how deep a [`WallVerdict::Flat`] ray leaves the member (the first
    /// wall's back face, or for a tube the far wall's outside), mm from the plane; 0 for any
    /// other verdict.
    pub exits: Vec<f64>,
    /// One list per query line, its runs in order along it.
    pub lines: Vec<Vec<WallRun>>,
}

/// The face's frame and the query's numbers, checked.
struct Frame {
    /// The mating face's faces.
    faces: Vec<usize>,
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
    /// The face's back faces.
    backs: Vec<Back>,
    /// The face is a plane and the query's plane is its plane (every grid ray of [`backs`] that
    /// entered by it did so within `tol` of the plane): a point the ray misses the face at is
    /// judged by the face's outer loop.
    outline: bool,
    /// The faces met so far: a planar one's outward normal, `None` for a curved one.
    planes: HashMap<usize, Option<[f64; 3]>>,
    /// Whether the space between a wall's back face and the next face entered is enclosed, by
    /// that pair of faces: for the points, and for each line on its own.
    hollows: HashMap<(usize, usize), bool>,
}

/// A back face of the mating face: a planar face of the body facing `z` within a 14% slope,
/// behind the face and overlapping it in the plane, by a point of it and its outward normal.
struct Back {
    face: usize,
    point: [f64; 3],
    normal: [f64; 3],
    /// The cosine between the normal and `z`.
    cos: f64,
}

/// Where a ray enters or leaves the body's material.
struct Crossing {
    face: usize,
    point: [f64; 3],
    distance: f64,
    entering: bool,
    /// The face's outward normal there.
    normal: [f64; 3],
    /// The cosine between the face's outward normal and the ray.
    cos: f64,
}

/// One ray's verdict, whether it crossed a tube's hollow, and for a flat one how deep it
/// leaves the member.
#[derive(Clone, Copy)]
struct Column {
    verdict: WallVerdict,
    tube: bool,
    exit: f64,
}

/// `verdict`, no tube, no exit.
fn only(verdict: WallVerdict) -> Column {
    Column {
        verdict,
        tube: false,
        exit: 0.0,
    }
}

/// What a ray along the hole axis meets in the probed body at `q`'s points and along `q`'s
/// lines: per point a [`WallVerdict`], per line the runs where its verdict holds (boundaries
/// bisected to [`LINE_TOLERANCE`]), the first wall's thickness and whether the member is
/// a tube or its wall tapers. The wall is the body's own: a ray that enters by the face is
/// [`WallVerdict::Flat`] when its material ends on the face's nearest back face there (a planar
/// face facing `z` within a 14% slope, behind the face and overlapping it in the plane, found by
/// a grid of rays across the face), and [`WallVerdict::Behind`] when it goes on past it. The
/// reading is conservative: a wall thicker than the nearest back face's plane, extended to the
/// point (a stepped wall, a pad behind), reads Behind.
///
/// `None` for a query the kernel refuses: a number not finite, a face the body does not have,
/// `x` and `y` along one line, a reach or front past [`MAX_REACH`], no faces or more than
/// [`MAX_FACES`], more than [`MAX_POINTS`] points or [`MAX_LINES`] lines, or a ray the kernel
/// cannot cast.
pub fn wall_scan(p: &mut Probe<'_>, q: &WallQuery) -> Option<WallScan> {
    let mut f = frame(p, q)?;
    f.backs = backs(p, &mut f)?;
    // the faces the back faces' rays met: where every line starts from
    let met = f.planes.clone();
    let wall = nearest_back(&f, f.origin);
    let thickness = wall.map_or(0.0, |(d, _)| d);
    let taper = wall.is_some_and(|(_, b)| b.cos < PARALLEL_COS);
    let mut tube = false;
    let mut points = Vec::with_capacity(q.points.len());
    let mut exits = Vec::with_capacity(q.points.len());
    for &at in &q.points {
        let c = column(p, &mut f, at)?;
        tube |= c.tube;
        points.push(c.verdict);
        exits.push(c.exit);
    }
    let mut lines = Vec::with_capacity(q.lines.len());
    for &line in &q.lines {
        // each line its own: the hollows and faces the points or the lines before it met decide
        // nothing of it, so lines scanned in any grouping (shares on several threads) read alike
        f.planes.clone_from(&met);
        f.hollows.clear();
        lines.push(runs(p, &mut f, line, &mut tube)?);
    }
    Some(WallScan {
        thickness,
        tube,
        taper,
        points,
        exits,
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
        && q.lines.len() <= MAX_LINES
        && !q.faces.is_empty()
        && q.faces.len() <= MAX_FACES;
    if !(numbers_ok && ranges_ok && q.faces.iter().all(|&i| p.has_face(i))) {
        return None;
    }
    let z = selection_normal(q.x.into(), q.y.into())?;
    let z = [z.x, z.y, z.z];
    let w = selection_normal(q.section_axis.into(), z.into()).map(|w| [w.x, w.y, w.z]);
    Some(Frame {
        faces: q.faces.clone(),
        origin: q.origin,
        x: q.x,
        y: q.y,
        z,
        w,
        front: q.front,
        far: sum(q.front, q.reach),
        tol: p.zone_tolerance(),
        backs: Vec::new(),
        outline: false,
        planes: HashMap::new(),
        hollows: HashMap::new(),
    })
}

/// The face's back faces, found by a grid of rays across the box of each of its faces: the
/// planar faces facing `z` within a 14% slope by which the rays that enter by one of its faces
/// leave material behind it. `None` when the kernel refuses a box or a ray.
fn backs(p: &mut Probe<'_>, f: &mut Frame) -> Option<Vec<Back>> {
    let mut out: Vec<Back> = Vec::new();
    let mut on_plane = f.faces.iter().all(|&i| p.planar(i)).then_some(false);
    // each face's own box, so a narrow face beside a wide gap (a flange toe) is not missed
    for face in f.faces.clone() {
        let (lo, hi) = p.face_box(face)?;
        let sx = span_along(lo, hi, f.origin, f.x).ok()?;
        let sy = span_along(lo, hi, f.origin, f.y).ok()?;
        // ponytail: a back face narrower than a grid cell can be missed; a finer grid if one is
        // ever missed in practice.
        for i in 0..BACK_GRID {
            for j in 0..BACK_GRID {
                let s = fraction(2 * i + 1, 2 * BACK_GRID);
                let t = fraction(2 * j + 1, 2 * BACK_GRID);
                let on = parallelogram_point(f.origin, f.x, f.y, along(sx, s), along(sy, t));
                let start = point_along_line(on, f.z, minus(f.front))?;
                let hits = crossings(p, f, start)?;
                let Some(entry) = hits
                    .first()
                    .filter(|c| c.entering && f.faces.contains(&c.face))
                else {
                    continue;
                };
                let level = less(entry.distance, f.front).abs() <= f.tol;
                on_plane = on_plane.filter(|_| level).map(|_| true);
                for c in hits.iter().skip(1) {
                    let back = !c.entering
                        && c.cos >= TAPER_COS
                        && less(c.distance, f.front) > f.tol
                        && !out.iter().any(|b| b.face == c.face);
                    if back && flat(p, f, c) {
                        out.push(Back {
                            face: c.face,
                            point: c.point,
                            normal: c.normal,
                            cos: c.cos,
                        });
                    }
                }
            }
        }
    }
    f.outline = on_plane == Some(true);
    Some(out)
}

/// The back face nearest the plane at plane point `on`, along `z` (a sloped one's plane taken
/// at `on`), with its distance there.
fn nearest_back(f: &Frame, on: [f64; 3]) -> Option<(f64, &Back)> {
    f.backs
        .iter()
        .filter_map(|b| {
            plane_crossing(on, f.z, b.point, b.normal)
                .filter(|&d| d > f.tol)
                .map(|d| (d, b))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// The ray along `z` through plane point `at`, from `front` in front of the plane.
fn column(p: &mut Probe<'_>, f: &mut Frame, at: [f64; 2]) -> Option<Column> {
    let on = parallelogram_point(f.origin, f.x, f.y, at[0], at[1]);
    let start = point_along_line(on, f.z, minus(f.front))?;
    let hits = crossings(p, f, start)?;
    let Some(first) = hits.first() else {
        return open_or_off(p, f, on, None);
    };
    if !first.entering {
        return Some(only(WallVerdict::Proud));
    }
    let depth = less(first.distance, f.front);
    // in front of the plane only a root radius rises out of the face (anything else standing
    // there, a round bar or a lug, is proud); behind it only a corner radius falls away
    if depth < minus(f.tol) {
        return Some(only(match bend(p, f, first, depth) {
            Some(WallVerdict::RootRadius) => WallVerdict::RootRadius,
            _ => WallVerdict::Proud,
        }));
    }
    if depth > f.tol {
        return match bend(p, f, first, depth) {
            Some(WallVerdict::CornerRadius) => Some(only(WallVerdict::CornerRadius)),
            _ => open_or_off(p, f, on, Some(depth)),
        };
    }
    let on_face =
        f.faces.contains(&first.face) || f.faces.iter().any(|&i| p.lies_on_face(i, on, f.tol));
    if !on_face {
        return Some(only(bend(p, f, first, depth).unwrap_or(WallVerdict::Off)));
    }
    Some(wall(p, f, on, start, &hits))
}

/// The wall entered at plane point `on` by `hits[0]` of the ray from `start`: flat when its
/// material ends on the nearest back face there.
fn wall(
    p: &mut Probe<'_>,
    f: &mut Frame,
    on: [f64; 3],
    start: [f64; 3],
    hits: &[Crossing],
) -> Column {
    let behind = only(WallVerdict::Behind);
    let Some(exit) = hits.get(1) else {
        return behind;
    };
    if exit.cos < TAPER_COS || !flat(p, f, exit) {
        return behind;
    }
    let Some((depth, _)) = nearest_back(f, on) else {
        return behind;
    };
    if less(exit.distance, f.front) > sum(depth, f.tol) {
        return behind;
    }
    let open = Column {
        exit: less(exit.distance, f.front),
        ..only(WallVerdict::Flat)
    };
    let Some(next) = hits.get(2) else {
        return open;
    };
    // the hollow between one pair of faces is tested once for the points and once a line
    let pair = (exit.face, next.face);
    let enclosed = match f.hollows.get(&pair) {
        Some(&e) => e,
        None => {
            let hollow = point_along_line(start, f.z, middle(exit.distance, next.distance));
            let e = hollow.is_some_and(|h| enclosed(p, f, h));
            f.hollows.insert(pair, e);
            e
        }
    };
    if !enclosed {
        return open;
    }
    // a tube: the far wall the same way, entered and left by faces parallel to the plane
    let Some(far) = hits.get(3) else {
        return behind;
    };
    if next.cos > minus(TAPER_COS) || far.cos < TAPER_COS || !flat(p, f, next) || !flat(p, f, far) {
        return behind;
    }
    Column {
        verdict: WallVerdict::Flat,
        tube: true,
        exit: less(far.distance, f.front),
    }
}

/// Where the ray from `from` along `z` enters and leaves the material within `far` of `from`,
/// nearest first; a graze, or a hit that neither enters from outside nor leaves from inside, is
/// passed over. `None` when the kernel refuses the ray.
fn crossings(p: &mut Probe<'_>, f: &mut Frame, from: [f64; 3]) -> Option<Vec<Crossing>> {
    let dir = f.z;
    let mut hits = p.ray_hits(from, dir)?;
    hits.retain(|h| h.distance >= 0.0 && h.distance <= f.far);
    hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    let mut out: Vec<Crossing> = Vec::new();
    for h in hits.iter().take(MAX_HITS) {
        let Some(face) = h.face else {
            continue;
        };
        let Some(normal) = outward(p, f, face, h.point) else {
            continue;
        };
        let Some(cos) = direction_cosine(normal, dir) else {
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
                normal,
                cos,
            });
        }
    }
    Some(out)
}

/// The outward normal of `face` at `at`: a planar face's asked once a scan.
fn outward(p: &mut Probe<'_>, f: &mut Frame, face: usize, at: [f64; 3]) -> Option<[f64; 3]> {
    if let Some(&Some(n)) = f.planes.get(&face) {
        return Some(n);
    }
    let n = p.outward_normal(face, at)?;
    if !f.planes.contains_key(&face) {
        let plane = p.planar(face).then_some(n);
        f.planes.insert(face, plane);
    }
    Some(n)
}

/// Whether `c`'s face is a plane, as [`outward`] found it.
fn plane(f: &Frame, c: &Crossing) -> bool {
    matches!(f.planes.get(&c.face), Some(Some(_)))
}

/// Whether the face the ray crosses at `c` is flat there.
fn flat(p: &mut Probe<'_>, f: &Frame, c: &Crossing) -> bool {
    plane(f, c)
        || p.principal_curvatures(c.face, c.point)
            .is_some_and(|(k1, k2)| k1.abs() <= FLAT_CURVATURE && k2.abs() <= FLAT_CURVATURE)
}

/// A radius entered at `c`, `depth` from the plane: concave a root radius, convex a corner
/// radius; `None` for a flat face, or one farther from the plane than its own radius (not a
/// radius at the face's edge).
fn bend(p: &mut Probe<'_>, f: &Frame, c: &Crossing, depth: f64) -> Option<WallVerdict> {
    if plane(f, c) {
        return None;
    }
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

/// A point the ray misses the face at: in one of the face's holes when it lies inside the outer
/// loop of one of its faces, else off the face (between two coplanar faces, off). When the loop can't say (the query's plane is not the face's,
/// the kernel refuses), in one of its holes when rays along the plane, halfway through the wall
/// there (just behind the plane when the face has no back face), meet the body every way, else
/// off the face. Halfway, the rays keep clear of the face itself and the radii tangent to it,
/// which the kernel's ray query is slow to graze. When the ray first meets the body `entry`
/// behind the plane (a chamfer, a lower step), they start no deeper than halfway to it, outside
/// the material: from inside it every ray would meet the body.
fn open_or_off(p: &mut Probe<'_>, f: &Frame, on: [f64; 3], entry: Option<f64>) -> Option<Column> {
    if let Some(inside) = f.outline.then(|| within_outlines(p, f, on)).flatten() {
        return Some(only(if inside {
            WallVerdict::Open
        } else {
            WallVerdict::Off
        }));
    }
    let wall = nearest_back(f, on).map_or(skin(f.tol), |(d, _)| middle(0.0, d));
    let depth = entry.map_or(wall, |e| wall.min(middle(0.0, e)));
    let behind = point_along_line(on, f.z, depth)?;
    for (s, t) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let dir = parallelogram_point([0.0; 3], f.x, f.y, s, t);
        if !p.ray_hits(behind, dir)?.iter().any(|h| h.distance > 0.0) {
            return Some(only(WallVerdict::Off));
        }
    }
    Some(only(WallVerdict::Open))
}

/// Whether `on` lies inside the outer loop of any of the face's faces: `None` when none takes
/// it and the kernel can't say for one.
fn within_outlines(p: &mut Probe<'_>, f: &Frame, on: [f64; 3]) -> Option<bool> {
    let mut out = Some(false);
    for &face in &f.faces {
        match p.within_outline(face, on, f.tol) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => out = None,
        }
    }
    out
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

/// The runs along line `(a, b)`, sampled in [`LINE_SEGMENTS`] and each change between
/// neighbouring samples bisected to [`LINE_TOLERANCE`]; `tube` set when a sample crossed a
/// tube's hollow.
fn runs(
    p: &mut Probe<'_>,
    f: &mut Frame,
    (a, b): ([f64; 2], [f64; 2]),
    tube: &mut bool,
) -> Option<Vec<WallRun>> {
    let length = point_distance(
        parallelogram_point(f.origin, f.x, f.y, a[0], a[1]),
        parallelogram_point(f.origin, f.x, f.y, b[0], b[1]),
    )
    .ok()?
    .value;
    let bracket = LINE_TOLERANCE.max(f.tol);
    let first = column(p, f, a)?;
    *tube |= first.tube;
    let (mut from, mut now) = (0.0, first.verdict);
    let mut out = vec![WallRun {
        from: 0.0,
        verdict: now,
    }];
    // ponytail: a verdict narrower than a sample step can be missed; sample finer if needed
    for i in 1..=LINE_SEGMENTS {
        let to = fraction(i, LINE_SEGMENTS);
        let sample = column(p, f, lerp(a, b, to))?;
        *tube |= sample.tube;
        let next = sample.verdict;
        for _ in 0..BOUNDARIES_PER_SEGMENT {
            if now == next {
                break;
            }
            let (mut lo, mut hi, mut after) = (from, to, next);
            for _ in 0..BISECTION_STEPS {
                if !wider(lo, hi, length, bracket) {
                    break;
                }
                let mid = middle(lo, hi);
                let v = column(p, f, lerp(a, b, mid))?.verdict;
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
    reason = "a bisection's bracket compared with a tolerance, not a geometric quantity (docs/layers.md)"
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

#[allow(
    clippy::float_arithmetic,
    reason = "a parameter across a span of the plane to its plane coordinate, not a geometric quantity (docs/layers.md)"
)]
fn along(span: [f64; 2], s: f64) -> f64 {
    span[0] + (span[1] - span[0]) * s
}

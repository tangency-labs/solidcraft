//! The flat shape of a cut through a panel of a sheet made from surfaces whose walls are not
//! square to it (#6748): the region of the panel's parameters whose fibers, square through the
//! sheet's thickness, meet the material the cut took, read from the faces the cut left (its
//! walls), exactly. Its outline is made of:
//!
//! - a wall's edge on the panel's face, where the wall narrows the hole going into the material
//!   (a wall edge-on to the fibers counts as narrowing: its two edges lie on one line of the flat);
//! - a wall's edge on the face one thickness in, where the wall widens it;
//! - a wall's fold, where it turns edge-on to the fibers, followed on its own surface;
//! - the edge between two walls, where one narrows the hole and the other widens it.
//!
//! These meet end to end at corners found exactly on the edges, where a wall's leaning changes
//! along them, so the outline is put together from how its pieces meet, never by joining
//! overlapping shapes: a fold meets an edge tangent to it in the flat, where a union of the two
//! could not tell them apart. An edge piece on flat material is the line or the arc it is,
//! exactly; elsewhere a curve is put through its points.
//!
//! A cut whose walls cross a joint is read the same way in the sheet as a whole ([`Folded`]):
//! each point in whichever piece of the flat holds its fiber (a panel, a tab, or a bend's zone,
//! unwrapped round its axis), its outline drawn in the flat, one curve across tangent lines and
//! seams. Where such a folded sheet's walls reach its outline (#21602, #24897), each open piece of
//! the outline is closed along the outline of the flat, round the hole's side. An opening the sheet
//! had parts such a cut's walls where they meet it (#41519): one stretch of them runs from the
//! outer outline to the opening, the next on from there, and neither closes alone
//! ([`Unread::Open`]); read together, they close along both. So it is on a single
//! roll, along the roll's own outline, where each wall that reaches it runs square through the
//! roll: a plane square to its axis, or one holding the axis. Refused: walls that
//! don't run through the thickness from face to face (a rounded or chamfered face edge, a drill
//! point, a recess, a cut that stops inside a bend), walls that reach the sheet's outline on a
//! single flat panel at a slant, on a cone, leaning on a roll, laid out flat, or at a slant to
//! every flat panel, and walls whose shapes in the flat overlap.

use cad_geom::cylinder::plane_square_through_wall;
use cad_geom::det::DetMath;
use cad_geom::loop_close::{OpenChain, close_chains, on_turn_near, orient_open_chain as orient_chain, unhook_ends, without_doubling_back};
use cad_geom::vector::square_or_parallel_to_any;
use solidcraft_geom::prelude::*;
use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_sheet_metal::{Bent, Fold, Query, Rigid2, Rigid3, Surface, curve_through};
use solidcraft_kernel::FaceExact;
use solidcraft_kernel::api::eval::{CurveEval as _, RecordEval as _, SurfaceEval as _};
use solidcraft_kernel::api::topology::{TopoLoop, TopoShell};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, RecordCurve, RecordEvaluator, RecordSurface, face_surface, planar_regions_boolean};

use crate::Result as DocResult;
use crate::sheet_surface::entry;
use crate::sheet_surface_cuts::{holds, region_holds};

/// Entry `i` of `list`, the `what` an id or index names, as [`entry`] reads it, with its error
/// ([`crate::DocError::Missing`]) as this module's text.
fn nth<'a, T>(list: &'a [T], i: usize, what: &'static str) -> Result<&'a T, String> {
    entry(list, i, what).map_err(|e| e.to_string())
}

/// A wall leaning less than this (the cosine of its normal's angle to the fibers) is edge-on to
/// them: above the rounding of a wall square to them.
const EDGE_ON: f64 = 1e-12;

/// A wall leaning more than this either way leans that way plainly, away from any fold.
const PLAIN: f64 = 1e-6;

/// Points of a fold followed at most.
const MAX_FOLD_POINTS: usize = 20_000;

/// A panel's material where the fold puts it: its surface at `place`, `t` deep.
pub(crate) struct Slab<'a> {
    surface: &'a Surface,
    place: Rigid3,
    from: Rigid3,
    t: f64,
    /// A roll's outline in its parameters, for a cut that runs out through it.
    outline: Option<&'a Region2>,
}

/// A roll whose outline can close a cut that runs out through it: the outline in the roll's
/// parameters, and a point and the direction of its axis.
pub(crate) struct Roll<'a> {
    outline: &'a Region2,
    origin: Vec3,
    axis: Vec3,
}

/// A point of space in a panel's slab: how deep it lies into the material from the panel's face,
/// the way deeper (the fiber's way, a unit vector), and the panel's parameters its fiber starts
/// from (a roll's angle within half a turn of 0).
#[derive(Clone, Copy)]
pub(crate) struct Depth {
    pub(crate) w: f64,
    deeper: Vec3,
    pub(crate) at: Vec2,
}

/// The sheet's material as a shadow is read in it: for a point of space, how deep it lies into
/// the material, the way deeper, and where its fiber starts in the chart the shadow is drawn in.
pub(crate) trait Fibers {
    fn depth(&self, p: Vec3) -> Option<Depth>;
    /// Whether the chart's second coordinate is an angle round a roll.
    fn angular(&self) -> bool;
    fn thickness(&self) -> f64;
    /// Where the fiber through `p` starts in a plane the chart takes rigidly: the plane's frame in
    /// space, and where the chart lays the frame's `x`, `y`. `None` where the material there is
    /// curved.
    fn rigid(&self, p: Vec3) -> Option<(Rigid3, Rigid2)>;
    /// Flat pieces and panel normals when the sheet's outer boundary can close an open cut
    /// path across a bend. `None` on an isolated panel (`at a slant` or `on a roll`).
    fn boundary_closure(&self) -> Option<(&[(Carrier<'_>, Region2)], Vec<Vec3>)> {
        None
    }
    /// The roll read, when it is one whose outline can close a cut that runs out through it.
    fn roll(&self) -> Option<Roll<'_>> {
        None
    }
}

fn turned(v: f64, inward: bool) -> f64 {
    if inward { v } else { -v }
}

impl<'a> Slab<'a> {
    pub(crate) fn new(surface: &'a Surface, place: Rigid3, t: f64) -> Slab<'a> {
        Slab { surface, place, from: place.inverse(), t, outline: None }
    }

    /// The same slab, of a panel whose outline in its parameters is `outline`.
    pub(crate) fn within_outline(self, outline: &'a Region2) -> Slab<'a> {
        Slab { outline: Some(outline), ..self }
    }
}

impl Fibers for Slab<'_> {
    fn depth(&self, p: Vec3) -> Option<Depth> {
        let q = self.from.point(p);
        let side = |inward: bool| if inward { -1.0 } else { 1.0 };
        let rho = q.x.det_hypot(q.y);
        let radial = Vec3::new(q.x / rho, q.y / rho, 0.0);
        let (w, deeper, at) = match *self.surface {
            Surface::Plane => (q.z, Vec3::Z, Vec2::new(q.x, q.y)),
            Surface::Cylinder { radius, material_inward } => {
                let s = side(material_inward);
                ((rho - radius) * s, radial * s, Vec2::new(q.z, turned(q.y.det_atan2(q.x), material_inward)))
            }
            Surface::Cone { half_angle, material_inward } => {
                // In the half plane through the axis: along the ruling, and off it.
                let (sin, cos) = half_angle.det_sin_cos();
                let s = side(material_inward);
                (
                    (rho * cos - q.z * sin) * s,
                    (radial * cos - Vec3::Z * sin) * s,
                    Vec2::new(rho * sin + q.z * cos, turned(q.y.det_atan2(q.x), material_inward)),
                )
            }
        };
        (w.is_finite() && deeper.len().is_finite() && at.x.is_finite() && at.y.is_finite()).then(|| Depth {
            w,
            deeper: self.place.vector(deeper),
            at,
        })
    }

    fn angular(&self) -> bool {
        !matches!(self.surface, Surface::Plane)
    }

    fn thickness(&self) -> f64 {
        self.t
    }

    fn rigid(&self, _: Vec3) -> Option<(Rigid3, Rigid2)> {
        matches!(self.surface, Surface::Plane).then_some((self.place, Rigid2::IDENTITY))
    }

    fn roll(&self) -> Option<Roll<'_>> {
        let outline = self.outline.filter(|_| matches!(self.surface, Surface::Cylinder { .. }))?;
        Some(Roll { outline, origin: self.place.shift, axis: self.place.vector(Vec3::Z) })
    }
}

/// What carries a piece of a folded sheet's flat material into space.
pub(crate) enum Carrier<'a> {
    /// Panel `.0`, its surface in the slab `.1`: its own material, or a tab riding with it.
    Panel(usize, Slab<'a>),
    /// A bend's zone.
    Bend(&'a Bent),
    /// The sheet laid out flat, the flat's frame in the slab's plane.
    Flat(Slab<'a>),
}

/// A sheet's material round a cut that crosses its joints, read as one: a point of space is read
/// in whichever piece of the flat holds its fiber (a panel, a tab with its panel, or a bend's
/// zone), and its fiber's start is given in the flat, so that one outline runs on across tangent
/// lines and seams.
pub(crate) struct Folded<'a> {
    /// Each carrier, and the piece's flat material.
    pieces: Vec<(Carrier<'a>, Region2)>,
    fold: Option<&'a Fold>,
    t: f64,
}

impl<'a> Folded<'a> {
    /// The sheet's pieces as `fold` carries them (`None`: laid out flat), `t` thick.
    pub(crate) fn new(pieces: Vec<(Carrier<'a>, Region2)>, fold: Option<&'a Fold>, t: f64) -> Folded<'a> {
        Folded { pieces, fold, t }
    }

    /// The piece that holds the fiber through `p`, and `p`'s depth in it: the piece whose flat
    /// material holds the fiber's start with `p` within the thickness, or else comes nearest.
    pub(crate) fn read(&self, p: Vec3) -> Option<(usize, Depth)> {
        let mut best: Option<(f64, usize, Depth)> = None;
        for (k, (carrier, region)) in self.pieces.iter().enumerate() {
            let got = match carrier {
                Carrier::Panel(i, slab) => slab.depth(p).and_then(|d| Some(Depth { at: self.fold?.flat_point(*i, d.at)?, ..d })),
                Carrier::Bend(bent) => bent.unwrapped(p).map(|(at, w, deeper)| Depth { w, deeper, at }),
                Carrier::Flat(slab) => slab.depth(p),
            };
            let Some(d) = got.filter(|d| d.at.x.is_finite() && d.at.y.is_finite() && d.w.is_finite()) else { continue };
            let off = if region_holds(region, d.at) { 0.0 } else { outline_distance(region, d.at) };
            let off = off + (-d.w).max(0.0) + (d.w - self.t).max(0.0);
            if best.as_ref().is_none_or(|b| off < b.0) {
                best = Some((off, k, d));
            }
        }
        best.map(|(_, k, d)| (k, d))
    }
}

impl Fibers for Folded<'_> {
    fn depth(&self, p: Vec3) -> Option<Depth> {
        self.read(p).map(|(_, d)| d)
    }

    fn angular(&self) -> bool {
        false
    }

    fn thickness(&self) -> f64 {
        self.t
    }

    fn rigid(&self, p: Vec3) -> Option<(Rigid3, Rigid2)> {
        let (k, _) = self.read(p)?;
        match &self.pieces.get(k)?.0 {
            Carrier::Panel(i, slab) if matches!(slab.surface, Surface::Plane) => Some((slab.place, self.fold?.placement(*i)?)),
            Carrier::Flat(slab) => Some((slab.place, Rigid2::IDENTITY)),
            _ => None,
        }
    }

    fn boundary_closure(&self) -> Option<(&[(Carrier<'_>, Region2)], Vec<Vec3>)> {
        let normals = self
            .pieces
            .iter()
            .filter_map(|(c, _)| match c {
                Carrier::Panel(_, slab) if matches!(slab.surface, Surface::Plane) => Some(slab.place.vector(Vec3::Z)),
                _ => None,
            })
            .collect();
        Some((&self.pieces, normals))
    }
}

/// How far (mm) an edge's points may lie off the line or the circle it is taken for: a rounding.
const ON_FORM: f64 = 1e-9;

/// The flat segments of an edge's piece from its parameter `a` to `b`, where it lies in the plane
/// of `frame`, which the chart takes rigidly by `place`: a line or a circular arc where the piece
/// is one (its points within [`ON_FORM`] of it, whatever form its record holds it in), else none.
fn exact(curve: &RecordCurve, a: f64, b: f64, frame: &Rigid3, place: &Rigid2) -> Vec<Seg2> {
    const N: usize = 16;
    let from = frame.inverse();
    let pts: Option<Vec<Vec2>> = (0..=N)
        .map(|k| {
            let q = from.point(curve.point(a + (b - a) * k as f64 / N as f64)?);
            Some(place.point(Vec2::new(q.x, q.y)))
        })
        .collect();
    let Some(pts) = pts else { return Vec::new() };
    // `pts` holds N + 1 points.
    let (Some(&s), Some(&e), Some(&q), Some(&r)) = (pts.first(), pts.get(N), pts.get(N / 3), pts.get(2 * N / 3)) else { return Vec::new() };
    let on = ON_FORM + 1e-12 * s.dist(e);
    let off_line = |p: Vec2| {
        let d = e - s;
        let t = if d.len2() > 0.0 { ((p - s).dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
        p.dist(s + d * t)
    };
    if s.dist(e) > on && pts.iter().all(|p| off_line(*p) <= on) {
        return vec![Seg2::Line { a: s, b: e }];
    }
    // The circle through three points a third of the piece apart.
    let p = s;
    let (u, v) = (q - p, r - p);
    let den = 2.0 * u.cross(v);
    if !(den.abs() > 1e-12) {
        return Vec::new();
    }
    let center = p + Vec2::new(v.y * u.len2() - u.y * v.len2(), u.x * v.len2() - v.x * u.len2()) * (1.0 / den);
    let radius = p.dist(center);
    if !pts.iter().all(|x| (x.dist(center) - radius).abs() <= on) {
        return Vec::new();
    }
    let angle = |x: Vec2| (x - center).y.det_atan2((x - center).x);
    let sweep: f64 = pts.iter().zip(pts.iter().skip(1)).map(|(a, b)| (angle(*b) - angle(*a) + PI).rem_euclid(TAU) - PI).sum();
    // Past a half turn, in halves: an arc's ends stay well apart.
    let n = if sweep.abs() > PI { 2 } else { 1 };
    (0..n).map(|k| Seg2::Arc { center, radius, start: angle(s) + sweep * k as f64 / n as f64, sweep: sweep / n as f64 }).collect()
}

/// `walls` in groups that meet each other along edges: each the walls of one cut through the
/// sheet. A wall that isn't a face of `q`'s record is [`crate::DocError::Missing`].
pub(crate) fn components(q: &Query, walls: &[usize]) -> DocResult<Vec<Vec<usize>>> {
    // `group` holds a place in `walls` for each wall, each naming a place in it.
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while let Some(&up) = group.get(i)
            && up != i
        {
            // In range: `i` was read from `group` just above, and every entry names a place in it.
            let grand = group.get(up).copied().unwrap_or(up);
            if let Some(g) = group.get_mut(i) {
                *g = grand;
            }
            i = grand;
        }
        i
    }
    let mut group: Vec<usize> = (0..walls.len()).collect();
    for (i, &f) in walls.iter().enumerate() {
        for l in &face_loops(q, f)? {
            let TopoLoop::Edges(edges) = l else { continue };
            for oe in edges {
                for g in q.edge_faces(oe.0 as usize) {
                    if let Some(j) = walls.iter().position(|w| *w == g && g != f) {
                        let (a, b) = (root(&mut group, i), root(&mut group, j));
                        // In range: `root` returns a place in `group`.
                        if let Some(slot) = group.get_mut(a) {
                            *slot = b;
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, &f) in walls.iter().enumerate() {
        let r = root(&mut group, i);
        match out.iter_mut().find(|(k, _)| *k == r) {
            Some((_, list)) => list.push(f),
            None => out.push((r, vec![f])),
        }
    }
    Ok(out.into_iter().map(|(_, list)| list).collect())
}

/// Face `f`'s loops through the router Query (no record made of a body another kernel holds); a
/// face the body does not have is [`crate::DocError::Missing`].
fn face_loops(q: &Query, f: usize) -> DocResult<Vec<TopoLoop>> {
    q.face_loops(f).ok_or(crate::DocError::Missing { what: "face", index: f, count: q.face_count() })
}

/// Per face of `body`, whether the first shell that has it uses it forward: with its normal its
/// surface's natural normal. `None` for a face in no shell.
fn used_forward(body: &Body) -> Vec<Option<bool>> {
    let topology = body.topology();
    let mut out = vec![None; topology.face_count()];
    for shell in topology.shells() {
        let TopoShell::Faces { faces, .. } = shell else { continue };
        for (f, forward) in faces {
            if let Some(used) = out.get_mut(f as usize) {
                used.get_or_insert(forward);
            }
        }
    }
    out
}

/// Which of `folded`'s pieces the edges of `walls` lie in, by their places in its list. A wall
/// that isn't a face of `q`'s record is [`crate::DocError::Missing`].
pub(crate) fn reached(q: &Query, folded: &Folded, walls: &[usize], sag: f64) -> DocResult<BTreeSet<usize>> {
    let mut out = BTreeSet::new();
    for &f in walls {
        for l in &face_loops(q, f)? {
            let TopoLoop::Edges(edges) = l else { continue };
            for oe in edges {
                for (_, p) in q.edge_points(oe.0 as usize, sag).unwrap_or_default() {
                    if let Some((k, _)) = folded.read(p) {
                        out.insert(k);
                    }
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
thread_local! {
    /// How many outline edges [`walls`] has sampled on this thread.
    static SAMPLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The faces of `now` a cut made: those not within the faces of `was` on their surface. A cut only
/// takes material away, so a face it left lies within a face it was part of; a face it made may
/// lie on a surface `was` has (a slot beside an earlier one, its end on the same plane), but not
/// within a face of it. A face's edges that run along edges of those faces are their outline; its
/// others are read at their inner points (a line at its middle), where a face it left holds them
/// apart from its outline, which its loops draw only to their pcurves' rounding.
pub(crate) fn walls(was: &Body, now: &Body, tol: f64) -> Vec<usize> {
    // Each body's loops, exact surfaces and queries through the router and Body::face_exact:
    // no record is made of a body another kernel holds.
    let (qa, qb) = (Query::of(was), Query::of(now));
    let (sag, accept) = ((was.size() * 1e-4).max(1e-4), tol * 10.0);
    let bounds = |b: &Body| b.exact_bounds().unwrap_or_else(|_| b.outline_bounds());
    let region = bounds(was).union(&bounds(now));
    let edges_of = |loops: &[TopoLoop]| -> Vec<usize> {
        loops
            .iter()
            .filter_map(|l| match l {
                TopoLoop::Edges(edges) => Some(edges),
                TopoLoop::Vertex(_) => None,
            })
            .flatten()
            .map(|&(e, _)| e as usize)
            .collect()
    };
    // A face's analytic surface, or its exact one when it has none (compared exactly).
    let surfaces = |b: &Body| -> Vec<(Option<FaceSurface>, Option<FaceExact>)> {
        (0..b.face_count())
            .map(|f| match face_surface(b, f) {
                Some(s) => (Some(s), None),
                None => (None, b.face_exact(f)),
            })
            .collect()
    };
    let same = |a: &(Option<FaceSurface>, Option<FaceExact>), b: &(Option<FaceSurface>, Option<FaceExact>)| match (a, b) {
        ((Some(x), _), (Some(y), _)) => solidcraft_kernel::same_surface(x, y, tol, &region),
        ((None, Some(x)), (None, Some(y))) => solidcraft_kernel::same_exact_surface(x, y, tol),
        _ => false,
    };
    let old: Vec<((Option<FaceSurface>, Option<FaceExact>), Vec<TopoLoop>)> =
        surfaces(was).into_iter().enumerate().map(|(f, s)| (s, qa.face_loops(f).unwrap_or_default())).collect();
    surfaces(now)
        .into_iter()
        .enumerate()
        .filter(|(f, here)| {
            let under: Vec<(usize, &[TopoLoop])> =
                old.iter().enumerate().filter(|(_, (o, _))| same(here, o)).map(|(o, (_, loops))| (o, loops.as_slice())).collect();
            if under.is_empty() {
                return true;
            }
            let outline: Vec<usize> = under.iter().flat_map(|(_, loops)| edges_of(loops)).collect();
            // Each outline edge is sampled once, when first measured from, not once per edge of
            // the face: the points `edge_distance` would take, so the same distances. A body
            // another kernel holds is asked of that kernel, as `edge_distance` asks it.
            let sampled: Vec<OnceCell<Vec<(f64, Vec3)>>> = outline.iter().map(|_| OnceCell::new()).collect();
            let near = |o: usize, points: &OnceCell<Vec<(f64, Vec3)>>, p: Vec3| {
                let points = points.get_or_init(|| {
                    #[cfg(test)]
                    SAMPLED.with(|n| n.set(n.get() + 1));
                    qa.edge_points(o, sag).unwrap_or_default()
                });
                qa.edge_distance_from(o, points, p, sag).is_some_and(|d| d <= sag)
            };
            edges_of(&qb.face_loops(*f).unwrap_or_default()).into_iter().any(|e| {
                let Some([t0, t1]) = qb.edge_interval(e) else { return false };
                let Some((middle, _)) = qb.edge_at(e, 0.5 * (t0 + t1)) else { return false };
                if outline.iter().zip(&sampled).any(|(o, points)| near(*o, points, middle)) {
                    return false;
                }
                let points = qb.edge_points(e, sag).unwrap_or_default();
                let inner: Vec<Vec3> = match points.get(1..points.len().saturating_sub(1)) {
                    Some(inner) if !inner.is_empty() => inner.iter().map(|(_, p)| *p).collect(),
                    _ => vec![middle],
                };
                !inner.iter().all(|p| under.iter().any(|(o, _)| qa.face_contains(*o, *p, accept)))
            })
        })
        .map(|(f, _)| f)
        .collect()
}

/// What an edge of a wall is to the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// On the panel's face (`far` false) or the face one thickness in, bounding this wall.
    Rim { far: bool, wall: usize },
    /// Between two walls.
    Between(usize, usize),
    /// On an existing boundary edge wall of the sheet, not at either face.
    Boundary { wall: usize },
}

impl Kind {
    fn walls(&self) -> Vec<usize> {
        match *self {
            Kind::Rim { wall, .. } | Kind::Boundary { wall } => vec![wall],
            Kind::Between(a, b) => vec![a, b],
        }
    }

    fn wall(&self) -> Option<usize> {
        match *self {
            Kind::Rim { wall, .. } | Kind::Boundary { wall } => Some(wall),
            Kind::Between(a, _) => Some(a),
        }
    }

    /// Whether a piece of the edge where its walls widen the hole as `wide` says lies on the
    /// shadow's outline.
    fn outline(&self, wide: &[bool]) -> bool {
        match (*self, wide) {
            (Kind::Rim { far, .. }, [w]) => *w == far,
            (Kind::Between(..), [a, b]) => a != b,
            _ => false,
        }
    }
}

/// An edge of the walls: its curve, its interval, and the corners found on it (each with the
/// wall whose leaning changes there).
struct Edge {
    e: usize,
    kind: Kind,
    curve: RecordCurve,
    span: [f64; 2],
    corners: Vec<(f64, usize)>,
}

/// Where a fold ends.
enum End {
    /// At the corner of this index among those it was looking for.
    Known(usize),
    /// At a corner it found: on this edge (of the list), at this parameter.
    Found(usize, f64),
}

/// A wall's surface as its producer names it (a sphere's own, in closed form, not its NURBS
/// form, whose pole a projection can't settle near), and whether its natural normal turns
/// against the wall's out of the material.
struct Wall {
    surface: RecordSurface,
    sign: f64,
}

/// Reads one panel's shadow from the body a cut left.
struct Reader<'a> {
    q: &'a Query<'a>,
    slab: &'a dyn Fibers,
    surfaces: Vec<Option<Wall>>,
    /// Per face, whether the first shell that has it uses it forward; `None` where none does.
    forward: Vec<Option<bool>>,
    /// Points this near are one.
    tol: f64,
    /// Edges and folds are read within this of their chords.
    sag: f64,
    /// How far a fold steps at most.
    step: f64,
    name: &'a str,
}

impl Reader<'_> {
    /// The point of wall `f`'s surface nearest `p`, within `reach`, and the wall's normal there
    /// out of the material (into the hole).
    fn onto(&self, f: usize, p: Vec3, reach: f64) -> Option<(Vec3, Vec3)> {
        let w = self.surfaces.get(f)?.as_ref()?;
        let uv = w.surface.project(p, None, reach)?;
        let normal = |uv: [f64; 2]| w.surface.derivs(uv[0], uv[1]).and_then(|(_, su, sv)| su.cross(sv).normalized());
        let n = normal(uv).or_else(|| {
            // A pole: the normal a hair toward the middle of the surface's box.
            let r = w.surface.domain().range;
            let mid = [0, 1].map(|k| r[k].map_or(uv[k], |(lo, hi)| 0.5 * (lo + hi)));
            normal([uv[0] + (mid[0] - uv[0]) * 1e-7, uv[1] + (mid[1] - uv[1]) * 1e-7])
        })?;
        Some((w.surface.point(uv)?, n * w.sign))
    }

    /// Points this near are one in the outline: within the edges' tolerance.
    fn join(&self) -> f64 {
        self.tol.max(self.q.tolerance()) * 10.0
    }

    /// Whether `p`, a step `step` on from a point of wall `f`, is still on it: on it as the
    /// body tells, or else too far from all its edges to have crossed one (a seam, which the
    /// wall has on both sides, it crosses staying on it).
    fn inside(&self, f: usize, p: Vec3, step: f64) -> bool {
        let seam = |e: usize| self.q.edge_faces(e).iter().all(|g| *g == f);
        self.q.face_contains(f, p, self.tol * 10.0)
            || self.q.face_loops(f).is_some_and(|loops| {
                loops.iter().all(|l| match l {
                    TopoLoop::Edges(edges) => edges
                        .iter()
                        .map(|oe| oe.0 as usize)
                        .filter(|e| !seam(*e))
                        .all(|e| self.q.edge_distance(e, p, self.sag).is_some_and(|d| d > step * 2.0)),
                    TopoLoop::Vertex(_) => true,
                })
            })
    }

    /// How wall `f` leans at its point `p`: its normal into the hole along the fiber, above
    /// [`EDGE_ON`] where the hole widens going deeper.
    fn lean(&self, f: usize, p: Vec3) -> Option<f64> {
        let (_, n) = self.onto(f, p, self.tol * 10.0)?;
        Some(n.dot(self.slab.depth(p)?.deeper) - EDGE_ON)
    }

    fn widens(&self, f: usize, p: Vec3) -> Result<bool, String> {
        self.lean(f, p).map(|h| h > 0.0).ok_or_else(|| format!("a wall of the cut on {} can't be read", self.name))
    }

    /// Where wall `f`'s leaning changes along `curve` between parameters `a`, where it widens
    /// the hole as `wa` says, and `b`.
    fn corner(&self, curve: &RecordCurve, f: usize, (mut a, wa): (f64, bool), mut b: f64) -> Result<f64, String> {
        for _ in 0..64 {
            let m = 0.5 * (a + b);
            let p = curve.point(m).ok_or_else(|| format!("an edge of the cut on {} can't be read", self.name))?;
            if self.widens(f, p)? == wa {
                a = m;
            } else {
                b = m;
            }
        }
        Ok(0.5 * (a + b))
    }

    /// The corners along `edge`: wherever one of its walls' leaning changes between its points.
    fn corners(&self, edge: &mut Edge) -> Result<(), String> {
        let samples = self.q.edge_points(edge.e, self.sag).ok_or_else(|| format!("an edge of the cut on {} can't be read", self.name))?;
        for f in edge.kind.walls() {
            let wide: Vec<bool> = samples.iter().map(|(_, p)| self.widens(f, *p)).collect::<Result<_, _>>()?;
            let mut found: Vec<f64> = Vec::new();
            for (pair, ts) in wide.windows(2).zip(samples.windows(2)) {
                if let ([a, b], [(ta, _), (tb, _)]) = (pair, ts)
                    && a != b
                {
                    found.push(self.corner(&edge.curve, f, (*ta, *a), *tb)?);
                }
            }
            edge.corners.extend(found.into_iter().map(|t| (t, f)));
        }
        Ok(())
    }

    /// How wall `f` leans along `edge` past its corner at `t`, away from the end of the edge the
    /// corner is nearer to: halfway to the wall's next of `corners` there, or to the other end.
    fn beyond(&self, edge: &Edge, corners: &[(f64, usize)], t: f64, f: usize) -> Option<f64> {
        let [a, b] = edge.span;
        let others = corners.iter().filter(|c| c.1 == f).map(|c| c.0);
        let next =
            if (t - a).abs() <= (b - t).abs() { others.filter(|u| *u > t).fold(b, f64::min) } else { others.filter(|u| *u < t).fold(a, f64::max) };
        self.lean(f, edge.curve.point(0.5 * (t + next))?)
    }

    /// Takes out, in pairs, the corners of one wall that the outline would join into one point:
    /// there a fold only touches the wall's edge, its leaning dipping past edge-on and back. The
    /// two may lie on one edge, at the two ends of a closed edge, or on the two edges that meet at
    /// a vertex where the fold touches.
    ///
    /// Two edges that meet where the leaning changes for good can both show that one corner: the
    /// wall is edge-on at their vertex, and each reads its leaning there to a rounding (a hole's
    /// rim that runs from a bend onto the flat). Their wall then leans one way along the one edge
    /// and the other way along the other, and the corner stays, once (#41632).
    fn touches(&self, edges: &mut [Edge]) {
        // Each corner's wall, point, edge and parameter, and how the wall leans past it.
        let mut kept: Vec<(usize, Vec3, usize, f64, Option<f64>)> = Vec::new();
        for (i, edge) in edges.iter_mut().enumerate() {
            let corners = std::mem::take(&mut edge.corners);
            for &(t, f) in &corners {
                let Some(p) = edge.curve.point(t) else { continue };
                let here = (f, p, i, t, self.beyond(edge, &corners, t, f));
                let Some(k) = kept.iter().rposition(|k| k.0 == f && k.1.dist(p) <= self.join()) else {
                    kept.push(here);
                    continue;
                };
                let there = kept.remove(k);
                if there.2 != i
                    && let (Some(a), Some(b)) = (there.4, here.4)
                    && (a > 0.0) != (b > 0.0)
                {
                    // The one on the edge that leaves the vertex leaning more clearly.
                    kept.push(if b.abs() > a.abs() { here } else { there });
                }
            }
        }
        for (f, _, i, t, _) in kept {
            if let Some(edge) = edges.get_mut(i) {
                edge.corners.push((t, f));
            }
        }
        for edge in edges {
            edge.corners.sort_by(|x, y| x.0.total_cmp(&y.0));
        }
    }

    /// Wall `f`'s surface at `p`: its normal into the hole, and the way along the surface the
    /// leaning grows fastest, scaled by how fast.
    fn slope(&self, f: usize, p: Vec3) -> Option<(Vec3, Vec3)> {
        let (_, n) = self.onto(f, p, self.tol * 10.0)?;
        let pick = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let e1 = (pick - n * pick.dot(n)).normalized()?;
        let e2 = n.cross(e1);
        let d = (self.step * 1e-4).max(self.tol);
        let h = |x: Vec3| self.onto(f, x, d * 4.0).and_then(|(on, _)| self.lean(f, on));
        let du = (h(p + e1 * d)? - h(p - e1 * d)?) / (2.0 * d);
        let dv = (h(p + e2 * d)? - h(p - e2 * d)?) / (2.0 * d);
        Some((n, e1 * du + e2 * dv))
    }

    /// `p` moved onto wall `f`'s fold, from near it (Newton's method across the fold).
    fn settle(&self, f: usize, mut p: Vec3) -> Option<Vec3> {
        for _ in 0..30 {
            let h = self.lean(f, p)?;
            if h.abs() <= 1e-12 {
                return Some(p);
            }
            let (_, g) = self.slope(f, p)?;
            let gg = g.dot(g);
            if !(gg > 1e-300) {
                return None;
            }
            p = self.onto(f, p - g * (h / gg), self.step * 4.0)?.0;
        }
        (self.lean(f, p)?.abs() <= 1e-9).then_some(p)
    }

    /// The way into wall `f` from its point `p` on `edge`, at the edge's parameter `t`: square to
    /// the edge on the wall, toward the wall, which lies on the left of its loop seen from its
    /// parameters' natural normal.
    fn into(&self, f: usize, edge: &Edge, t: f64, p: Vec3) -> Option<Vec3> {
        let forward = self.q.face_loops(f)?.iter().find_map(|l| match l {
            TopoLoop::Edges(edges) => edges.iter().find(|oe| oe.0 as usize == edge.e).map(|oe| oe.1),
            TopoLoop::Vertex(_) => None,
        })?;
        let used = (*self.forward.get(f)?)?;
        let h = 1e-6 * (edge.span[1] - edge.span[0]).abs();
        let (a, b) = (edge.curve.point((t - h).max(edge.span[0]))?, edge.curve.point((t + h).min(edge.span[1]))?);
        let along = (b - a).normalized()? * if forward { 1.0 } else { -1.0 };
        let natural = self.q.face_normal(f, self.q.face_uv(f, p, self.tol * 10.0)?)? * if used { 1.0 } else { -1.0 };
        natural.cross(along).normalized()
    }

    /// Wall `f`'s fold from `from`, a corner on its edge `at` (an edge of `edges`, and its
    /// parameter there), to where it leaves the wall: at one of `ends`, or at a corner it finds on
    /// one of `edges`. A fold round the wall from a point inside it (no edge; `ends` that point
    /// alone) ends where it started.
    fn fold(&self, f: usize, from: Vec3, at: Option<(usize, f64)>, ends: &[Vec3], edges: &[Edge]) -> Result<(Vec<Vec3>, End), String> {
        let lost = || format!("a fold of a wall of the cut on {} can't be followed", self.name);
        let way = |p: Vec3, prev: Option<Vec3>| -> Option<Vec3> {
            let (n, g) = self.slope(f, p)?;
            let w = n.cross(g).normalized()?;
            Some(match prev {
                Some(v) if w.dot(v) < 0.0 => -w,
                _ => w,
            })
        };
        // Into the wall from the corner: toward the wall's side of its edge, where the fold leaves
        // it plainly; else (inside the wall, or leaving the edge along it) whichever way a step
        // stays on the wall.
        let w0 = way(from, None).ok_or_else(lost)?;
        let side = at.and_then(|(i, t)| self.into(f, edges.get(i)?, t, from)).map(|m| w0.dot(m)).filter(|d| d.abs() > 1e-9);
        let probe = |w: Vec3| self.onto(f, from + w * (self.step * 0.1), self.step).is_some_and(|(p, _)| self.q.face_contains(f, p, self.tol * 10.0));
        let mut dir = if let Some(d) = side {
            w0 * d.signum()
        } else if probe(w0) {
            w0
        } else if probe(-w0) {
            -w0
        } else {
            return Err(lost());
        };
        let (mut path, mut p, mut step) = (vec![from], from, self.step);
        while path.len() < MAX_FOLD_POINTS {
            // A corner it was looking for, close ahead (not the one it started at, at the start).
            let away = path.len() > 3;
            let on = |e: &Vec3| (*e - p).dot(dir);
            let close = |e: &Vec3| e.dist(p) <= step * 1.5 && on(e) > 0.0 && (away || e.dist(from) > self.tol);
            // Across a small hole the wall's other fold starts as near, square to the side, and
            // rounding would tell whether it lies ahead: a shorter step passes it by.
            let ahead = |e: &Vec3| on(e) > 0.5 * e.dist(p) || step <= self.tol * 10.0;
            if let Some((i, e)) = ends.iter().enumerate().filter(|(_, e)| close(e) && ahead(e)).min_by(|a, b| a.1.dist(p).total_cmp(&b.1.dist(p))) {
                path.push(*e);
                return Ok((path, End::Known(i)));
            }
            if ends.iter().any(close) {
                step *= 0.5;
                continue;
            }
            let next = self.onto(f, p + dir * step, step * 4.0).and_then(|(g, _)| self.settle(f, g));
            let turned = next.and_then(|x| way(x, Some(dir)).map(|w| (x, w)));
            let Some((x, w)) = turned.filter(|(_, w)| w.dot(dir) >= (TAU / 40.0).det_cos()) else {
                if step <= self.tol * 10.0 {
                    return Err(lost());
                }
                step *= 0.5;
                continue;
            };
            if !self.inside(f, x, step) {
                // Off the wall between `p` and `x`: the corner there, on the wall's edge nearest,
                // unless the wall leans one way all along there, where the fold only touches
                // the edge and goes on.
                let near = edges
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.kind.walls().contains(&f))
                    .filter_map(|(i, e)| self.q.edge_distance(e.e, x, self.sag).map(|d| (d, i, e)))
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((_, i, edge)) = near else { return Err(lost()) };
                if let Some(t) = self.crossing(edge, f, x)? {
                    let at = edge.curve.point(t).ok_or_else(lost)?;
                    path.push(at);
                    return Ok((path, End::Found(i, t)));
                }
            }
            path.push(x);
            if w.dot(dir) > (TAU / 160.0).det_cos() {
                step = (step * 1.5).min(self.step);
            }
            (p, dir) = (x, w);
        }
        Err(lost())
    }

    /// A point of wall `f`'s fold between its points `a` (where the wall widens the hole) and
    /// `b` (where it narrows it): along the chord between them laid on the wall.
    fn seed(&self, f: usize, a: Vec3, b: Vec3) -> Result<Vec3, String> {
        let lost = || format!("a fold of a wall of the cut on {} can't be found", self.name);
        let at = |s: f64| self.onto(f, a + (b - a) * s, a.dist(b)).map(|x| x.0);
        let n = 64;
        let mut prev: Option<(f64, bool)> = None;
        for k in 0..=n {
            let s = k as f64 / n as f64;
            let Some(p) = at(s).filter(|p| self.inside(f, *p, a.dist(b) / n as f64)) else { continue };
            let wide = self.widens(f, p)?;
            if let Some((s0, w0)) = prev
                && w0 != wide
            {
                let (mut lo, mut hi) = (s0, s);
                for _ in 0..64 {
                    let m = 0.5 * (lo + hi);
                    let x = at(m).ok_or_else(lost)?;
                    if self.widens(f, x)? == w0 {
                        lo = m;
                    } else {
                        hi = m;
                    }
                }
                return at(0.5 * (lo + hi)).and_then(|x| self.settle(f, x)).ok_or_else(lost);
            }
            prev = Some((s, wide));
        }
        Err(lost())
    }

    /// Where wall `f`'s leaning changes on `edge` near `x`: between the edge's points either side
    /// of its point nearest `x`; none where it leans one way all along there.
    fn crossing(&self, edge: &Edge, f: usize, x: Vec3) -> Result<Option<f64>, String> {
        let unread = || format!("an edge of the cut on {} can't be read", self.name);
        let samples = self.q.edge_points(edge.e, self.sag).ok_or_else(unread)?;
        // An edge read as no points has none nearest `x`.
        let (k, _) = samples.iter().enumerate().min_by(|a, b| a.1.1.dist(x).total_cmp(&b.1.1.dist(x))).ok_or_else(unread)?;
        let (lo, hi) = (k.saturating_sub(3), (k + 3).min(samples.len().saturating_sub(1)));
        let near = samples.get(lo..=hi).ok_or_else(unread)?;
        let wide: Vec<bool> = near.iter().map(|(_, p)| self.widens(f, *p)).collect::<Result<_, _>>()?;
        let found = wide.windows(2).zip(near.windows(2)).find_map(|pair| match pair {
            ([a, b], [(ta, _), (tb, _)]) if a != b => Some((*a, *ta, *tb)),
            _ => None,
        });
        let Some((wa, ta, tb)) = found else { return Ok(None) };
        self.corner(&edge.curve, f, (ta, wa), tb).map(Some)
    }
}

/// A piece of the outline: its points in space, in order, its exact segments in the chart where
/// known, and a wall face bounding it (for orienting open boundary chains).
struct Piece(Vec<Vec3>, Vec<Seg2>, Option<usize>);

/// Why a shadow is not read.
pub(crate) enum Unread {
    /// The walls' open outline does not close along the flat's outlines by itself: it may with the
    /// cut's other walls that reach an outline.
    Open(String),
    /// Anything else.
    Refused(String),
}

impl Unread {
    /// The reason, for the user.
    pub(crate) fn why(self) -> String {
        match self {
            Unread::Open(why) | Unread::Refused(why) => why,
        }
    }
}

impl From<String> for Unread {
    fn from(why: String) -> Unread {
        Unread::Refused(why)
    }
}

/// Whether `walls` run out through an outline the sheet had: an edge of theirs borders a face that
/// is none of them and lies on neither side of the sheet. A wall that isn't a face of `q`'s record
/// is [`crate::DocError::Missing`].
pub(crate) fn opens(q: &Query, fibers: &dyn Fibers, walls: &[usize], tol: f64, sag: f64) -> DocResult<bool> {
    let mine: BTreeSet<usize> = walls.iter().copied().collect();
    for &f in walls {
        for l in &face_loops(q, f)? {
            let TopoLoop::Edges(edges) = l else { continue };
            for oe in edges {
                let e = oe.0 as usize;
                if q.edge_faces(e).iter().all(|g| mine.contains(g)) {
                    continue;
                }
                let depths: Vec<f64> =
                    q.edge_points(e, sag).unwrap_or_default().into_iter().filter_map(|(_, p)| fibers.depth(p).map(|d| d.w)).collect();
                let on = |level: f64| depths.iter().all(|w| (w - level).abs() <= tol * 10.0);
                if !on(0.0) && !on(fibers.thickness()) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether round wall `f`, run on along its axis or round it past its ends through what an older
/// cut left empty, comes out of the sheet at depth `side`: the hole goes through there, and would show it
/// had it been cut first.
fn runs_on_to(now: &Body, q: &Query, slab: &dyn Fibers, f: usize, side: f64, tol: f64, sag: f64) -> Result<bool, String> {
    let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(now, f) else { return Ok(false) };
    let axis = axis.vec();
    // The wall's point `s` on from `p`, along the axis or round it.
    let on = |p: Vec3, round: bool, s: f64| {
        if round { cad_geom::path::rotate_about(p, origin, axis, s / radius) } else { p + axis * s }
    };
    let t = slab.thickness();
    let step = t / 16.0;
    let outside = |p: Vec3| now.classify_point(p).map(|c| c == solidcraft_kernel::PointClass::Outside).map_err(|e| e.to_string());
    for l in &face_loops(q, f).map_err(|e| e.to_string())? {
        let TopoLoop::Edges(edges) = l else { continue };
        for (_, p) in edges.iter().flat_map(|oe| q.edge_points(oe.0 as usize, sag).unwrap_or_default()) {
            // An end on the older cut lies within the thickness.
            if slab.depth(p).is_none_or(|d| d.w <= tol * 10.0 || d.w >= t - tol * 10.0) {
                continue;
            }
            for (round, way) in [(false, step), (false, -step), (true, step), (true, -step)] {
                let on = |k: f64| on(p, round, k * way);
                let mut last = 0.0;
                for k in 1..=128 {
                    let at = f64::from(k);
                    let Some(d) = slab.depth(on(at)) else { break };
                    if (d.w - side).abs() > tol * 10.0 && d.w > 0.0 && d.w < t {
                        last = at;
                        continue;
                    }
                    // Out of the sheet: at the face looked for, with nothing but the gap before it.
                    let reaches = if side > 0.0 { d.w >= t - tol * 10.0 } else { d.w <= tol * 10.0 };
                    if reaches && last > 0.0 && outside(on(0.5))? && outside(on(0.5 * last))? && outside(on(last))? {
                        return Ok(true);
                    }
                    break;
                }
            }
        }
    }
    Ok(false)
}

/// Whether `now` has material between wall `f` and the panel's face at depth `side`: on the
/// fibers through the wall's edges, halfway from the edge to that face. A bore that leaves a skin
/// there does not go through.
fn metal_beyond(now: &Body, q: &Query, slab: &dyn Fibers, f: usize, side: f64, tol: f64, sag: f64) -> Result<bool, String> {
    for l in &face_loops(q, f).map_err(|e| e.to_string())? {
        let TopoLoop::Edges(edges) = l else { continue };
        for oe in edges {
            for (_, p) in q.edge_points(oe.0 as usize, sag).unwrap_or_default() {
                let Some(d) = slab.depth(p) else { continue };
                let on = 0.5 * (side - d.w);
                if on.abs() > tol * 10.0 && now.classify_point(p + d.deeper * on).map_err(|e| e.to_string())? == solidcraft_kernel::PointClass::Inside
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// [`read_shadow`], its refusal as text.
pub(crate) fn shadow(
    now: &Body,
    q: &Query,
    slab: &dyn Fibers,
    walls: &[usize],
    name: &str,
    around: f64,
    tol: f64,
    sag: f64,
) -> Result<Vec<Region2>, String> {
    read_shadow(now, q, slab, walls, name, around, tol, sag).map_err(Unread::why)
}

/// The shadow on the panel `name` in `slab` of what a cut took through it, from the body `now`
/// it left and the faces it made there (`walls`, faces of `now`), as regions of the panel's
/// parameters within a half turn of `around` round a roll. `tol`: points this near are one;
/// `sag`: edges are read within this of their chords.
pub(crate) fn read_shadow(
    now: &Body,
    q: &Query,
    slab: &dyn Fibers,
    walls: &[usize],
    name: &str,
    around: f64,
    tol: f64,
    sag: f64,
) -> Result<Vec<Region2>, Unread> {
    let mine: BTreeSet<usize> = walls.iter().copied().collect();
    let wall = |f: usize| -> Option<Wall> {
        let surface = RecordEvaluator::default().surface(&now.face_exact(f)?.surface).ok()?;
        // Its side from a point of its edges where the body's own normal is had.
        let sign = q.face_loops(f)?.iter().find_map(|l| {
            let TopoLoop::Edges(edges) = l else { return None };
            edges.iter().find_map(|oe| {
                q.edge_points(oe.0 as usize, sag)?.into_iter().find_map(|(_, p)| {
                    let given = q.face_normal(f, q.face_uv(f, p, tol * 10.0)?)?;
                    let uv = surface.project(p, None, tol * 10.0)?;
                    let (_, su, sv) = surface.derivs(uv[0], uv[1])?;
                    let natural = su.cross(sv).normalized()?;
                    (given.dot(natural).abs() > 0.5).then(|| given.dot(natural).signum())
                })
            })
        })?;
        Some(Wall { surface, sign })
    };
    let surfaces = (0..q.face_count()).map(|f| if mine.contains(&f) { wall(f) } else { None }).collect();
    let r = Reader { q, slab, surfaces, forward: used_forward(now), tol, sag, step: (now.size() * 0.01).min(1.0).max(sag * 10.0), name };
    let unread = || format!("a wall of the cut on {name} can't be read");
    // The walls' edges, each once, and what each is.
    let mut edges: Vec<Edge> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut has_boundary = false;
    let mut stops_short: Option<String> = None;
    for &f in walls {
        let (mut near, mut far, mut ends, mut depths) = (false, false, false, Vec::new());
        for l in &face_loops(q, f).map_err(|e| e.to_string())? {
            let TopoLoop::Edges(used) = l else { continue };
            for oe in used {
                let e = oe.0 as usize;
                let Some(other) = q.edge_faces(e).into_iter().find(|g| *g != f) else { continue };
                let points = q.edge_points(e, sag).ok_or_else(unread)?;
                let ws: Vec<f64> = points.iter().map(|(_, p)| slab.depth(*p).map(|d| d.w)).collect::<Option<_>>().ok_or_else(unread)?;
                depths.extend(ws.iter().copied());
                let kind = if mine.contains(&other) {
                    Kind::Between(f.min(other), f.max(other))
                } else if ws.iter().all(|w| w.abs() <= tol * 10.0) {
                    near = true;
                    Kind::Rim { far: false, wall: f }
                } else if ws.iter().all(|w| (w - slab.thickness()).abs() <= tol * 10.0) {
                    far = true;
                    Kind::Rim { far: true, wall: f }
                } else {
                    (has_boundary, ends) = (true, true);
                    Kind::Boundary { wall: f }
                };
                if seen.insert(e) {
                    let missing = || crate::DocError::Missing { what: "edge", index: e, count: now.topology().edge_count() }.to_string();
                    let edge = now.edge_exact(e).ok_or_else(missing)?;
                    let curve = RecordEvaluator::default().curve(edge.parameters()).map_err(|_| unread())?;
                    edges.push(Edge { e, kind, curve, span: edge.interval, corners: Vec::new() });
                }
            }
        }
        if !(near && far) {
            let level = depths.first().is_none_or(|d0| depths.iter().all(|w| (w - d0).abs() <= tol * 10.0));
            if level {
                return Err(format!("leaves a recess in {name}: not supported yet at a slant, on a roll or in a bend").into());
            }
            let short = format!(
                "{} and don't run through it on {name}: not supported yet (a rounded or chamfered face edge, a drill point)",
                crate::sheet_surface_cuts::NOT_SQUARE
            );
            // A square wall that ends on an older cut's wall may reach one of the panel's faces
            // only: the older cut took all that lay between it and the other, or the stretch where
            // it reached the other (#41033).
            let other = if near { slab.thickness() } else { 0.0 };
            let went_through =
                ends && near != far && (runs_on_to(now, q, slab, f, other, tol, sag)? || !metal_beyond(now, q, slab, f, other, tol, sag)?);
            if !went_through {
                return Err(short.into());
            }
            stops_short.get_or_insert(short);
        }
    }
    let slanted =
        || stops_short.clone().unwrap_or_else(|| format!("reaches the edge of {name}: not supported yet at a slant, on a roll or across a bend"));
    // The outline a cut that runs out through it is closed along.
    let sheet_outline: Option<Vec<Region2>> = if !has_boundary {
        None
    } else if let Some(roll) = r.slab.roll() {
        // The walls that reach it; the others lie inside the roll and may lean.
        let at_outline = edges.iter().filter_map(|e| match e.kind {
            Kind::Boundary { wall } => Some(wall),
            _ => None,
        });
        if !square_through_roll(now, at_outline, &roll, tol * 10.0) {
            return Err(slanted().into());
        }
        Some(vec![roll.outline.clone()])
    } else {
        let Some((sheet_pieces, panel_normals)) = r.slab.boundary_closure() else {
            return Err(slanted().into());
        };
        if !walls_aligned(now, walls, &panel_normals) {
            return Err(slanted().into());
        }
        Some(sheet_pieces.iter().map(|(_, region)| region.clone()).collect())
    };
    for edge in &mut edges {
        r.corners(edge)?;
    }
    r.touches(&mut edges);
    // Each wall's folds, from the corners where its leaning changes, to the next such corner.
    let mut folds: Vec<Piece> = Vec::new();
    for &f in walls {
        let mut open: Vec<(Vec3, usize, f64)> = edges
            .iter()
            .enumerate()
            .flat_map(|(i, e)| e.corners.iter().filter(|c| c.1 == f).filter_map(move |c| e.curve.point(c.0).map(|p| (p, i, c.0))))
            .collect();
        while let Some((from, i, t)) = open.pop() {
            let ends: Vec<Vec3> = open.iter().map(|o| o.0).collect();
            let (path, end) = r.fold(f, from, Some((i, t)), &ends, &edges)?;
            match end {
                End::Known(i) => {
                    nth(&open, i, "fold corner")?;
                    open.remove(i);
                }
                End::Found(i, t) => {
                    let count = edges.len();
                    let edge = edges.get_mut(i).ok_or_else(|| crate::DocError::Missing { what: "wall edge", index: i, count }.to_string())?;
                    edge.corners.push((t, f));
                    edge.corners.sort_by(|x, y| x.0.total_cmp(&y.0));
                }
            }
            folds.push(Piece(path, Vec::new(), Some(f)));
        }
    }
    // A wall whose edges lean both ways with no corner on them has a fold all round inside it.
    for &f in walls {
        if edges.iter().any(|e| e.corners.iter().any(|c| c.1 == f)) {
            continue;
        }
        let (mut wide, mut narrow) = (Vec::new(), Vec::new());
        for e in edges.iter().filter(|e| e.kind.walls().contains(&f)) {
            for (_, p) in q.edge_points(e.e, sag).ok_or_else(unread)? {
                match r.lean(f, p).ok_or_else(unread)? {
                    h if h > PLAIN => wide.push(p),
                    h if h < -PLAIN => narrow.push(p),
                    _ => {}
                }
            }
        }
        // From the nearest two points that lean apart.
        let pair = wide.iter().flat_map(|a| narrow.iter().map(move |b| (*a, *b))).min_by(|x, y| x.0.dist(x.1).total_cmp(&y.0.dist(y.1)));
        if let Some((a, b)) = pair {
            let from = r.seed(f, a, b)?;
            let (path, _) = r.fold(f, from, None, &[from], &edges)?;
            folds.push(Piece(path, Vec::new(), Some(f)));
        }
    }
    // The edges' pieces on the outline: between corners, where their walls lean as the outline
    // asks.
    let mut pieces = folds;
    for edge in &edges {
        let samples = q.edge_points(edge.e, sag).ok_or_else(unread)?;
        let mut cuts: Vec<f64> = std::iter::once(edge.span[0]).chain(edge.corners.iter().map(|c| c.0)).chain(std::iter::once(edge.span[1])).collect();
        cuts.dedup_by(|a, b| (*a - *b).abs() <= 1e-12 * (edge.span[1] - edge.span[0]).abs());
        for pair in cuts.windows(2) {
            let &[a, b] = pair else { continue };
            let mid = edge.curve.point(0.5 * (a + b)).ok_or_else(unread)?;
            // How a wall leans on the piece is read where it leans most clearly: its middle may
            // be where a fold only touches it, edge-on. A piece edge-on all along does not widen.
            let inner: Vec<Vec3> = std::iter::once(mid).chain(samples.iter().filter(|(t, _)| *t > a && *t < b).map(|(_, p)| *p)).collect();
            let wide: Vec<bool> = edge
                .kind
                .walls()
                .iter()
                .map(|f| {
                    let leans = inner.iter().map(|p| r.lean(*f, *p).ok_or_else(unread)).collect::<Result<Vec<_>, _>>()?;
                    Ok(leans.into_iter().max_by(|x, y| x.abs().total_cmp(&y.abs())).is_some_and(|h| h > 0.0))
                })
                .collect::<Result<_, String>>()?;
            if !edge.kind.outline(&wide) {
                continue;
            }
            let on = |t: f64| Some((t, edge.curve.point(t)?));
            let mut along = vec![on(a).ok_or_else(unread)?];
            along.extend(samples.iter().filter(|(t, _)| *t > a && *t < b));
            along.push(on(b).ok_or_else(unread)?);
            spread_ends(&mut along, r.join(), on).ok_or_else(unread)?;
            let pts: Vec<Vec3> = along.into_iter().map(|(_, p)| p).collect();
            // On flat material the chart takes rigidly, a line or a circle is one exactly: within
            // one piece of it, or across pieces the chart takes alike (laid out flat, a hole across
            // a tangent line).
            let inside = [0.25, 0.5, 0.75].map(|u| edge.curve.point(a + (b - a) * u).and_then(|p| r.slab.rigid(p)));
            let segs = match inside {
                [Some(k), Some(l), Some(m)] if k == l && l == m => exact(&edge.curve, a, b, &k.0, &k.1),
                _ => Vec::new(),
            };
            pieces.push(Piece(pts, segs, edge.kind.wall()));
        }
    }
    let loops = assemble(&r, pieces, around, sheet_outline.as_deref())?;
    let regions = nest(loops)?;
    // The holes the walls leave in both faces lie within the shadow, or, where a wall is one face
    // with an older cut's, along an edge the sheet already had (#40692).
    let mut before: Option<Vec<Region2>> = None;
    let near_rim = if has_boundary { (tol * 100.0).max(sag * 2.0) } else { tol * 100.0 };
    for edge in &edges {
        if let Kind::Rim { .. } = edge.kind {
            for (_, p) in q.edge_points(edge.e, sag).ok_or_else(unread)? {
                let at = slab.depth(p).ok_or_else(unread)?.at;
                let at = Vec2::new(at.x, at.y + if slab.angular() { ((around - at.y) / TAU).round() * TAU } else { 0.0 });
                let near = regions.iter().any(|g| region_holds(g, at) || outline_distance(g, at) <= near_rim);
                let mut on_an_old_edge = || {
                    let old = before.get_or_insert_with(|| {
                        sheet_outline.as_deref().and_then(|regions| flat_outline(&r, regions, &String::new).ok()).unwrap_or_default()
                    });
                    old.iter().any(|g| outline_distance(g, at) <= near_rim)
                };
                if !near && !on_an_old_edge() {
                    return Err(format!("its walls on {name} overlap in the flat: not supported yet").into());
                }
            }
        }
    }
    Ok(regions)
}

/// The middle of a region's turn round a roll: the mean angle of its outline's points.
pub(crate) fn around(region: &Region2) -> f64 {
    let ys: Vec<f64> = region.outer.segs.iter().map(|s| s.start().y).collect();
    ys.iter().sum::<f64>() / ys.len().max(1) as f64
}

/// Those of `walls` that lie in the panel `region` of `slab`: every point read of their edges within
/// the thickness and on the region, or on its outline within `near`. A wall that isn't a face of
/// `q`'s record is [`crate::DocError::Missing`].
pub(crate) fn within(q: &Query, slab: &Slab, region: &Region2, walls: &[usize], near: f64, sag: f64) -> DocResult<Vec<usize>> {
    let mid = around(region);
    let on = |p: Vec3| {
        slab.depth(p).is_some_and(|d| {
            let at = Vec2::new(d.at.x, d.at.y + if slab.angular() { ((mid - d.at.y) / TAU).round() * TAU } else { 0.0 });
            d.w >= -near && d.w <= slab.thickness() + near && (region_holds(region, at) || outline_distance(region, at) <= near)
        })
    };
    let mut out = Vec::new();
    for &f in walls {
        let inside = face_loops(q, f)?.iter().all(|l| match l {
            // A straight edge's points are its ends: its middle says whether it runs across a
            // corner outside the region (#37307).
            TopoLoop::Edges(edges) => edges.iter().all(|oe| {
                let e = oe.0 as usize;
                let middle = q.edge_interval(e).and_then(|[a, b]| q.edge_at(e, 0.5 * (a + b)));
                middle.is_none_or(|(p, _)| on(p)) && q.edge_points(e, sag).is_some_and(|pts| pts.iter().all(|(_, p)| on(*p)))
            }),
            TopoLoop::Vertex(_) => true,
        });
        if inside {
            out.push(f);
        }
    }
    Ok(out)
}

fn outline_distance(g: &Region2, p: Vec2) -> f64 {
    std::iter::once(&g.outer)
        .chain(&g.holes)
        .flat_map(|l| &l.segs)
        .map(|s| s.point_at(s.closest_param(p).clamp(0.0, 1.0)).dist(p))
        .fold(f64::INFINITY, f64::min)
}

/// How far (radians) a wall's direction may be off square or parallel to what it is read against.
const ALIGN_TOL: f64 = 1e-4;

/// Whether each of `walls` is a plane that runs square through `roll`: square to its axis, or
/// holding it, within `near`.
fn square_through_roll(now: &Body, mut walls: impl Iterator<Item = usize>, roll: &Roll, near: f64) -> bool {
    let at = |v: Vec3| [v.x, v.y, v.z];
    walls.all(|f| match face_surface(now, f) {
        Some(FaceSurface::Plane { normal, point }) => {
            plane_square_through_wall(at(point), at(normal.vec()), at(roll.origin), at(roll.axis), ALIGN_TOL, near)
        }
        _ => false,
    })
}

/// Whether every cut wall is aligned with at least one flat panel's normal (either square to
/// it or parallel to it), distinguishing prism/extrude notches across bends from genuinely
/// slanted 3D cuts across a bend edge. Each wall's direction (a plane's normal, a cylinder's
/// axis) is tested by [`square_or_parallel_to_any`].
fn walls_aligned(now: &Body, walls: &[usize], panel_normals: &[Vec3]) -> bool {
    if panel_normals.is_empty() {
        return false;
    }
    let normals: Vec<[f64; 3]> = panel_normals.iter().map(|n| [n.x, n.y, n.z]).collect();
    let aligned = |u: Vec3| square_or_parallel_to_any([u.x, u.y, u.z], &normals, ALIGN_TOL);
    walls.iter().all(|&f| match face_surface(now, f) {
        Some(FaceSurface::Plane { normal, .. }) => aligned(normal.vec()),
        Some(FaceSurface::Cylinder { axis, .. }) => aligned(axis.vec()),
        _ => false,
    })
}

/// The pieces joined end to end into closed outlines in the panel's parameters, closing open
/// chains reaching the sheet's outer boundary when `sheet_outline` is given.
fn assemble(r: &Reader, pieces: Vec<Piece>, around: f64, sheet_outline: Option<&[Region2]>) -> Result<Vec<Loop2>, Unread> {
    let name = r.name;
    let broken = || format!("the cut's outline on {name} can't be followed round");
    // The pieces' ends, as points one within the edges' tolerance; a piece all within it is a
    // point (an edge's bit between a vertex and a touch beside it).
    let join = r.join();
    let pieces: Vec<Piece> = pieces.into_iter().filter(|Piece(p, ..)| p.first().is_some_and(|p0| p.iter().any(|x| x.dist(*p0) > join))).collect();
    let mut nodes: Vec<Vec3> = Vec::new();
    let mut ends: Vec<[usize; 2]> = Vec::new();
    for Piece(p, ..) in &pieces {
        let mut end = [0; 2];
        let (Some(&first), Some(&last)) = (p.first(), p.last()) else { return Err(broken().into()) };
        for (slot, x) in end.iter_mut().zip([first, last]) {
            *slot = match nodes.iter().position(|n| n.dist(x) <= join) {
                Some(i) => i,
                None => {
                    nodes.push(x);
                    nodes.len() - 1
                }
            };
        }
        ends.push(end);
    }
    let mut degree = vec![0usize; nodes.len()];
    for [a, b] in &ends {
        for node in [*a, *b] {
            let count = degree.len();
            *degree.get_mut(node).ok_or_else(|| crate::DocError::Missing { what: "outline node", index: node, count }.to_string())? += 1;
        }
    }
    let valid_degrees = if sheet_outline.is_some() { degree.iter().all(|d| matches!(*d, 1 | 2)) } else { degree.iter().all(|d| *d == 2) };
    if !valid_degrees {
        return Err(broken().into());
    }
    let mut used = vec![false; pieces.len()];
    let (mut loops, mut junctions) = (Vec::new(), Vec::new());
    // Each open path: its segments, its junctions and a point of the hole beside it.
    let mut open_chains: Vec<(Vec<Seg2>, Vec<Vec2>, Vec2)> = Vec::new();

    // Open paths starting at degree-1 endpoints (ending at another degree-1 endpoint).
    if let Some(regions) = sheet_outline.filter(|_| degree.contains(&1)) {
        let outline = flat_outline(r, regions, &broken)?;
        for start_node in 0..nodes.len() {
            if degree.get(start_node) != Some(&1) {
                continue;
            }
            let Some(start_piece) = (0..pieces.len()).find(|j| used.get(*j) == Some(&false) && ends.get(*j).is_some_and(|e| e.contains(&start_node)))
            else {
                continue;
            };
            let (cycle, _) = walk_chain(start_piece, start_node, &ends, &mut used, &broken)?;
            if let Some((mut segs, mut chain_juncs)) = cycle_to_segs(r, &pieces, &cycle, false, around, &broken)? {
                // What of it runs along an edge the sheet already had is no part of this cut's
                // outline (a wall in one plane with an older cut's is one face with it, #40692).
                segs = cad_geom::loop_close::without_runs_along(segs, &outline, r.tol);
                let probe = orient_open_chain(r, &pieces, &cycle, &mut segs, around, &broken)?;
                chain_juncs.extend(segs.first().map(Seg2::start));
                chain_juncs.extend(segs.last().map(Seg2::end));
                open_chains.push((segs, chain_juncs, probe));
            }
        }
        if !open_chains.is_empty() {
            let (mut boundary_loops, mut b_juncs) = close_open_chains(r, &outline, open_chains, &broken)?;
            loops.append(&mut boundary_loops);
            junctions.append(&mut b_juncs);
        }
    }

    // Closed cycles among the remaining degree-2 pieces.
    for start in 0..pieces.len() {
        if *nth(&used, start, "outline piece")? {
            continue;
        }
        let [first, _] = *nth(&ends, start, "outline piece")?;
        let (cycle, at) = walk_chain(start, first, &ends, &mut used, &broken)?;
        if at != first {
            return Err(broken().into());
        }
        if let Some((segs, mut c_juncs)) = cycle_to_segs(r, &pieces, &cycle, true, around, &broken)? {
            junctions.append(&mut c_juncs);
            loops.push(Loop2 { segs });
        }
    }
    crossed(&loops, &junctions, r.tol).map_or(Ok(loops), |_| Err(format!("its walls on {name} overlap in the flat: not supported yet").into()))
}

/// Walk connected pieces starting from piece `start` entering at node `first`, returning the
/// ordered `(piece_index, reversed)` pairs and the terminal node reached.
fn walk_chain(
    start: usize,
    first: usize,
    ends: &[[usize; 2]],
    used: &mut [bool],
    broken: &dyn Fn() -> String,
) -> Result<(Vec<(usize, bool)>, usize), String> {
    let (mut cycle, mut k, mut at) = (Vec::new(), start, first);
    loop {
        let [a, b] = *nth(ends, k, "outline piece")?;
        if let Some(u) = used.get_mut(k) {
            *u = true;
        }
        let back = a != at;
        cycle.push((k, back));
        at = if back { a } else { b };
        if at == first {
            break;
        }
        let Some(next) = (0..ends.len()).find(|j| used.get(*j) == Some(&false) && ends.get(*j).is_some_and(|e| e.contains(&at))) else {
            break;
        };
        k = next;
    }
    if cycle.is_empty() {
        return Err(broken());
    }
    Ok((cycle, at))
}

/// Moves the point next to either end of a piece halfway, along the edge, to the point after it,
/// where it is within `join` of that end: a corner the piece is cut at fell on one of the edge's
/// samples, and the two are one point of the outline. A point further on stays, for the outline
/// has to pass through it: a curve that misses it can leave the rim outside the cut. What the
/// curve does between the end and such a point is [`unhook_ends`]'s. `on` gives the edge's point
/// at a parameter.
fn spread_ends(along: &mut [(f64, Vec3)], join: f64, on: impl Fn(f64) -> Option<(f64, Vec3)>) -> Option<()> {
    for _ in 0..2 {
        if let [a, b, c, ..] = along
            && a.1.dist(b.1) <= join
        {
            *b = on(0.5 * (a.0 + c.0))?;
        }
        // The other end next, and then the points are the way round they came.
        along.reverse();
    }
    Some(())
}

/// Convert an ordered chain of pieces into 2D segments and junction points.
fn cycle_to_segs(
    r: &Reader,
    pieces: &[Piece],
    cycle: &[(usize, bool)],
    closed: bool,
    around: f64,
    broken: &dyn Fn() -> String,
) -> Result<Option<(Vec<Seg2>, Vec<Vec2>)>, String> {
    let mut runs: Vec<Run> = Vec::new();
    let mut last: Option<Vec2> = None;
    for (k, back) in cycle {
        let Piece(points, exact, _) = nth(pieces, *k, "outline piece")?;
        if !exact.is_empty() {
            let segs: Vec<Seg2> = if *back { exact.iter().rev().map(Seg2::reversed).collect() } else { exact.clone() };
            last = segs.last().map(Seg2::end);
            runs.push(Run::Exact(segs));
            continue;
        }
        let mut pts: Vec<Vec3> = points.clone();
        if *back {
            pts.reverse();
        }
        let mut run = Vec::new();
        for p in pts {
            let mut c = r.slab.depth(p).ok_or_else(broken)?.at;
            if r.slab.angular()
                && let Some(prev) = last
            {
                c.y += ((prev.y - c.y) / TAU).round() * TAU;
            }
            last = Some(c);
            run.push(c);
        }
        runs.push(Run::Points(run));
    }
    let scale = if r.slab.angular() { 1e-3 } else { 1.0 };
    runs.retain(|run| run.extent() > r.tol * 1e-3 * scale);
    if runs.is_empty() {
        return if closed { Err(broken()) } else { Ok(None) };
    }
    for i in 1..runs.len() {
        let (before, after) = runs.split_at_mut(i);
        let (Some(prev_run), Some(next_run)) = (before.last_mut(), after.first_mut()) else { continue };
        let (end, start) = (prev_run.end(), next_run.start());
        match (prev_run, next_run) {
            (Run::Points(prev), Run::Exact(_)) => {
                if let (Some(p), Some(s)) = (prev.last_mut(), start) {
                    *p = s;
                }
            }
            (_, Run::Points(next)) => {
                if let (Some(p), Some(e)) = (next.first_mut(), end) {
                    *p = e;
                }
            }
            (Run::Exact(_), Run::Exact(_)) => {}
        }
    }
    let first = runs.first().and_then(Run::start).ok_or_else(broken)?;
    let finish = runs.last().and_then(Run::end).ok_or_else(broken)?;
    // An open chain ends on the outline, at whatever angle of a roll; a closed one back where it
    // started, or a turn on from there.
    if closed && r.slab.angular() && (first.y - finish.y).abs() > 1.0 {
        return Err(format!("cuts all round {}: not supported yet", r.name));
    }
    if closed {
        match runs.as_mut_slice() {
            [.., Run::Points(tail)] => {
                if let Some(l) = tail.last_mut() {
                    *l = first;
                }
            }
            [Run::Points(head), ..] => {
                if let Some(f) = head.first_mut() {
                    *f = finish;
                }
            }
            _ => {}
        }
    }
    if r.slab.angular() {
        let pts = || runs.iter().filter_map(|run| if let Run::Points(v) = run { Some(v) } else { None }).flatten();
        let mean = pts().map(|p| p.y).sum::<f64>() / pts().count().max(1) as f64;
        let shift = ((around - mean) / TAU).round() * TAU;
        for run in &mut runs {
            if let Run::Points(v) = run {
                for p in v {
                    p.y += shift;
                }
            }
        }
    }
    let runs: Vec<Run> = if closed {
        runs.into_iter()
            .flat_map(|run| match run {
                Run::Points(run) => {
                    let n = run.len();
                    let is_loop = n > 2 && run.first().zip(run.last()).is_some_and(|(a, b)| a.dist(*b) <= r.tol * 1e-3);
                    match (is_loop, run.get(..=n / 2), run.get(n / 2..)) {
                        (true, Some(head), Some(tail)) => vec![Run::Points(head.to_vec()), Run::Points(tail.to_vec())],
                        _ => vec![Run::Points(run)],
                    }
                }
                exact => vec![exact],
            })
            .collect()
    } else {
        runs
    };
    let mut junctions: Vec<Vec2> = runs.iter().filter_map(Run::start).collect();
    let segs: Vec<Seg2> = runs
        .iter()
        .flat_map(|run| match run {
            Run::Points(v) => {
                let mut segs = curve_through(v);
                unhook_ends(&mut segs);
                segs
            }
            Run::Exact(segs) => segs.clone(),
        })
        .collect();
    if segs.is_empty() {
        return Err(broken());
    }
    // A wall edge-on to the fibers has both its rims on one line of the flat. Where the wall it
    // meets ends on the farther rim, their edge leads back over that line to the nearer one, and
    // the rim out over it again: the outline has no side there (#41391).
    let near = Vec2::new(r.tol, r.tol * scale);
    let left = without_doubling_back(segs.clone(), closed, near);
    if left.is_empty() {
        // Run out and back whole, an open piece bounds nothing; a closed one stays as it is.
        return Ok(closed.then_some((segs, junctions)));
    }
    if left.len() != segs.len() {
        let on = |j: Vec2, s: &Seg2| {
            let off = s.point_at(s.closest_param(j).clamp(0.0, 1.0)) - j;
            off.x.abs() <= near.x && off.y.abs() <= near.y
        };
        junctions.retain(|j| left.iter().any(|s| on(*j, s)));
    }
    Ok(Some((left, junctions)))
}

/// Orients an open chain of the outline so that the hole lies on its left, as a boundary loop
/// run counter-clockwise has its material, and gives a point of the hole beside it. The sheet's
/// part is the steps: an interior point of the chain's walls moved a step into the hole along the
/// wall's normal, both read in the flat (a wall square to the sheet moves the whole step). Which
/// of them gives the probe, and the side it lies on, is [`orient_chain`]'s.
fn orient_open_chain(
    r: &Reader,
    pieces: &[Piece],
    cycle: &[(usize, bool)],
    segs: &mut Vec<Seg2>,
    around: f64,
    broken: &dyn Fn() -> String,
) -> Result<Vec2, String> {
    let h = (r.step * 0.05).max(r.tol * 100.0).min(0.05);
    let mut steps: Vec<[Vec2; 2]> = Vec::new();
    for &(k, _) in cycle {
        let Piece(pts, _, wall) = nth(pieces, k, "outline piece")?;
        let Some(f) = *wall else { continue };
        let interior: Vec<Vec3> = if pts.len() >= 3 {
            [pts.len() / 2, pts.len() / 4, (3 * pts.len()) / 4]
                .into_iter()
                .filter(|&i| i > 0 && i + 1 < pts.len())
                .filter_map(|i| pts.get(i).copied())
                .collect()
        } else if let [a, b] = pts.as_slice() {
            vec![(*a + *b) * 0.5]
        } else {
            Vec::new()
        };
        let reach = if pts.len() >= 3 { r.tol * 10.0 } else { r.sag.max(r.tol * 10.0) * 2.0 };
        for pt in interior {
            let Some((on, n)) = r.onto(f, pt, reach) else { continue };
            let (Some(from), Some(to)) = (r.slab.depth(on), r.slab.depth(on + n * h)) else { continue };
            // Round a roll, on the turn the chain is drawn on.
            let turn = |at: Vec2| if r.slab.angular() { on_turn_near(at, around) } else { at };
            steps.push([turn(from.at), turn(to.at)]);
        }
    }
    // A step from a stretch taken off the chain lies in an older cut, and tells nothing of this one.
    let beside = |[from, _]: &[Vec2; 2]| segs.iter().any(|s| s.point_at(s.closest_param(*from).clamp(0.0, 1.0)).dist(*from) <= h);
    if steps.iter().any(beside) {
        steps.retain(beside);
    }
    orient_chain(segs, &steps, h).map_err(|_| broken())
}

/// The sheet's outline in the chart: the union of `regions` (the flat's pieces, or one roll's own).
fn flat_outline(r: &Reader, regions: &[Region2], broken: &dyn Fn() -> String) -> Result<Vec<Region2>, String> {
    let raw: Vec<Region2> = regions.iter().filter(|reg| !reg.outer.segs.is_empty()).cloned().collect();
    if raw.is_empty() {
        return Err(broken());
    }
    if raw.len() == 1 { Ok(raw) } else { planar_regions_boolean(&raw[..1], &raw[1..], BoolOp::Union, r.tol).map_err(|_| broken()) }
}

/// Close open chains ending on the sheet's outlines, its outer one and its openings', along
/// `outline` in the chart, its loops walked by [`close_chains`]. Each chain comes with a
/// point of the hole beside it, which the outline it closes must hold: else the chain was closed
/// round the material. Chains that do not close so are [`Unread::Open`].
fn close_open_chains(
    r: &Reader,
    outline: &[Region2],
    chains: Vec<(Vec<Seg2>, Vec<Vec2>, Vec2)>,
    broken: &dyn Fn() -> String,
) -> Result<(Vec<Loop2>, Vec<Vec2>), Unread> {
    let max_snap = (r.tol * 100.0).max(r.sag * 2.0);
    let mut junctions: Vec<Vec2> = chains.iter().flat_map(|(_, juncs, _)| juncs.iter().copied()).collect();
    let open: Vec<OpenChain> = chains.into_iter().map(|(segs, _, probe)| OpenChain { segs, probe }).collect();
    let closed = close_chains(&open, outline, max_snap).map_err(|_| Unread::Open(broken()))?;
    junctions.extend(closed.ends.iter().flatten().copied());
    Ok((closed.loops, junctions))
}

/// A run of an outline in the chart: points a curve is put through, or exact segments.
enum Run {
    Points(Vec<Vec2>),
    Exact(Vec<Seg2>),
}

impl Run {
    fn start(&self) -> Option<Vec2> {
        match self {
            Run::Points(v) => v.first().copied(),
            Run::Exact(segs) => segs.first().map(Seg2::start),
        }
    }

    fn end(&self) -> Option<Vec2> {
        match self {
            Run::Points(v) => v.last().copied(),
            Run::Exact(segs) => segs.last().map(Seg2::end),
        }
    }

    /// How far it reaches from its start: a run that reaches no further is a point.
    fn extent(&self) -> f64 {
        match self {
            Run::Points(v) => {
                let Some(v0) = v.first().filter(|_| v.len() >= 2) else { return 0.0 };
                v.iter().map(|p| p.dist(*v0)).fold(0.0, f64::max)
            }
            Run::Exact(segs) => segs.iter().map(Seg2::length).sum(),
        }
    }
}

/// A point where the outlines cross themselves or each other, away from the points where their
/// pieces meet (`joints`), which may touch there.
fn crossed(loops: &[Loop2], joints: &[Vec2], tol: f64) -> Option<Vec2> {
    let lines: Vec<Vec<Vec2>> = loops.iter().map(|l| (&l.polyline(tol.max(1e-6) * 10.0)).into_iter().copied().collect()).collect();
    let near_joint = |p: Vec2, reach: f64| joints.iter().any(|j| j.dist(p) <= reach);
    // Each segment of a closed polyline: each point and the next, round to the first.
    fn segs(l: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> + '_ {
        l.iter().copied().zip(l.iter().copied().cycle().skip(1))
    }
    for (a, la) in lines.iter().enumerate() {
        for (b, lb) in lines.iter().enumerate().skip(a) {
            for (i, (p0, p1)) in segs(la).enumerate() {
                for (j, (q0, q1)) in segs(lb).enumerate() {
                    if a == b && (j <= i + 1 || (i == 0 && j + 1 == la.len())) {
                        continue;
                    }
                    let (d1, d2) = (p1 - p0, q1 - q0);
                    let den = d1.cross(d2);
                    if den.abs() <= 1e-15 * d1.len() * d2.len() {
                        continue;
                    }
                    let (s, t) = ((q0 - p0).cross(d2) / den, (q0 - p0).cross(d1) / den);
                    if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
                        let x = p0 + d1 * s;
                        let reach = 4.0 * d1.len().max(d2.len());
                        if !near_joint(x, reach) {
                            return Some(x);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Closed outlines as regions: each inside another is a hole of the smallest around it.
fn nest(loops: Vec<Loop2>) -> Result<Vec<Region2>, String> {
    let mut loops: Vec<Loop2> = loops.into_iter().map(|l| l.ccw()).collect();
    loops.sort_by(|a, b| b.signed_area().abs().total_cmp(&a.signed_area().abs()));
    let mut regions: Vec<Region2> = Vec::new();
    for l in loops {
        let p = l.segs.first().ok_or("an outline of the cut has no segments")?.mid();
        match regions.iter_mut().rev().find(|g| holds(&g.outer, p)) {
            Some(g) if !g.holes.iter().any(|h| holds(h, p)) => g.holes.push(l.reversed()),
            _ => regions.push(Region2 { outer: l, holes: Vec::new() }),
        }
    }
    Ok(regions)
}

#[cfg(test)]
pub(crate) mod tests {
    use cad_values::{Loop2, Region2, Vec2, Vec3};
    use solidcraft_feature_sheet_metal::{Query, Rigid3, Surface};
    use solidcraft_kernel::api::eval::RecordEval as _;

    use super::{Edge, Folded, Kind, Reader, Slab, components, reached, shadow, within};
    use crate::DocError;

    /// A plate 10 × 10 × 2 mm, its faces the record's only faces.
    fn plate() -> solidcraft_kernel::Body {
        solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).expect("plate")
    }

    /// A wall id read from a stale record, past the body's faces, is a typed error naming the
    /// face, never a panic: grouping walls, finding the pieces they reach, keeping those in a
    /// panel, and reading their shadow.
    #[test]
    fn a_stale_wall_id_is_a_missing_face() {
        let body = plate();
        let q = Query::new(body.try_record().unwrap());
        let count = body.try_record().unwrap().faces.len();
        let stale = count + 3;
        let missing = DocError::Missing { what: "face", index: stale, count };
        assert_eq!(components(&q, &[0, stale]), Err(missing.clone()));
        let folded = Folded::new(Vec::new(), None, 2.0);
        assert_eq!(reached(&q, &folded, &[stale], 1e-3), Err(missing.clone()));
        let surface = Surface::Plane;
        let slab = Slab::new(&surface, Rigid3::IDENTITY, 2.0);
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: Vec::new(),
        };
        assert_eq!(within(&q, &slab, &region, &[stale], 1e-4, 1e-3), Err(missing.clone()));
        let read = shadow(&body, &q, &slab, &[stale], "the panel", 0.0, 1e-6, 1e-3);
        assert_eq!(read.err(), Some(missing.to_string()));
    }

    /// An edge the record can't read gives the edge's typed refusal from `crossing`, never a
    /// panic. (`Query::edge_points` returns at least two points or none, so the old
    /// `samples.len() - 1`, which underflowed on none, is now guarded on both paths.)
    #[test]
    fn crossing_an_unreadable_edge_is_refused() {
        let body = plate();
        let q = Query::new(body.try_record().unwrap());
        let surface = Surface::Plane;
        let slab = Slab::new(&surface, Rigid3::IDENTITY, 2.0);
        let rec = body.try_record().unwrap();
        let first = rec.edges.first().expect("a box has edges");
        let curve = solidcraft_kernel::RecordEvaluator::default().curve(first.parameters()).expect("a box's edge");
        let r = Reader { q: &q, slab: &slab, surfaces: Vec::new(), forward: Vec::new(), tol: 1e-6, sag: 1e-3, step: 0.1, name: "the panel" };
        let stale = Edge { e: rec.edges.len() + 3, kind: Kind::Rim { far: false, wall: 0 }, curve, span: first.interval, corners: Vec::new() };
        assert_eq!(r.crossing(&stale, 0, Vec3::ZERO), Err("an edge of the cut on the panel can't be read".to_string()));
    }

    /// Walls that are faces of the record still group as before: the fix reads them, it doesn't
    /// change what they are.
    #[test]
    fn walls_of_the_record_still_group() {
        let body = plate();
        let q = Query::new(body.try_record().unwrap());
        let all: Vec<usize> = (0..body.try_record().unwrap().faces.len()).collect();
        let groups = components(&q, &all).expect("faces of the record");
        assert_eq!(groups.len(), 1, "a box's faces all meet: {groups:?}");
        assert_eq!(groups.iter().map(Vec::len).sum::<usize>(), all.len());
    }

    /// The walls a cut leaves, each outline edge sampled once per face, not once per edge of the
    /// face measured from it (#28830).
    #[cfg(feature = "solidcore")]
    pub(crate) mod sampled_once {
        use super::super::{Reader, SAMPLED, Slab, shadow, used_forward, walls};
        use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
        use solidcraft_feature_sheet_metal::{Query, Rigid3, Surface as PanelSurface};
        use solidcraft_geom::prelude::*;
        use solidcraft_kernel::api::eval::{CurveEval as _, RecordEval as _};
        use solidcraft_kernel::api::query::{AxialExtent, OutlineStretch, QueryRefused};
        use solidcraft_kernel::api::record::brep::{Brep, Curve, Shell, Surface};
        use solidcraft_kernel::api::topology::TopoLoop;
        use solidcraft_kernel::api::{
            BackendError, BackendId, EdgeExact, Exported, HeldBody, HeldCurve, HeldCurveKind, HeldQueries, HeldSurface, HeldTopology,
        };
        use solidcraft_kernel::{
            Body, BoolOp, EdgeCurveKind, FaceExact, FaceSurface, RecordEvaluator, boolean, box_solid, cylinder, extrude, face_surface,
        };

        /// [`walls`] before #28830, every distance sampling its outline edge again; with how many
        /// edges it sampled.
        fn walls_before(was: &Body, now: &Body, tol: f64) -> (Vec<usize>, usize) {
            let (qa, qb) = (Query::of(was), Query::of(now));
            let (sag, accept) = ((was.size() * 1e-4).max(1e-4), tol * 10.0);
            let bounds = |b: &Body| b.exact_bounds().unwrap_or_else(|_| b.outline_bounds());
            let region = bounds(was).union(&bounds(now));
            let edges_of = |loops: &[TopoLoop]| -> Vec<usize> {
                let edges = loops.iter().filter_map(|l| if let TopoLoop::Edges(edges) = l { Some(edges) } else { None });
                edges.flatten().map(|&(e, _)| e as usize).collect()
            };
            let surfaces = |b: &Body| -> Vec<(Option<FaceSurface>, Option<FaceExact>)> {
                (0..b.face_count())
                    .map(|f| match face_surface(b, f) {
                        Some(s) => (Some(s), None),
                        None => (None, b.face_exact(f)),
                    })
                    .collect()
            };
            let same = |a: &(Option<FaceSurface>, Option<FaceExact>), b: &(Option<FaceSurface>, Option<FaceExact>)| match (a, b) {
                ((Some(x), _), (Some(y), _)) => solidcraft_kernel::same_surface(x, y, tol, &region),
                ((None, Some(x)), (None, Some(y))) => solidcraft_kernel::same_exact_surface(x, y, tol),
                _ => false,
            };
            let old: Vec<_> = surfaces(was).into_iter().enumerate().map(|(f, s)| (s, qa.face_loops(f).unwrap_or_default())).collect();
            let sampled = std::cell::Cell::new(0);
            let made = surfaces(now).into_iter().enumerate().filter(|(f, here)| {
                let under: Vec<usize> = (0..old.len()).filter(|o| same(here, &old[*o].0)).collect();
                if under.is_empty() {
                    return true;
                }
                let outline: Vec<usize> = under.iter().flat_map(|o| edges_of(&old[*o].1)).collect();
                edges_of(&qb.face_loops(*f).unwrap_or_default()).into_iter().any(|e| {
                    let Some([t0, t1]) = qb.edge_interval(e) else { return false };
                    let Some((middle, _)) = qb.edge_at(e, 0.5 * (t0 + t1)) else { return false };
                    let near = |o: &usize| {
                        sampled.set(sampled.get() + 1);
                        qa.edge_distance(*o, middle, sag).is_some_and(|d| d <= sag)
                    };
                    if outline.iter().any(near) {
                        return false;
                    }
                    let points = qb.edge_points(e, sag).unwrap_or_default();
                    let inner: Vec<Vec3> = match points.get(1..points.len().saturating_sub(1)) {
                        Some(inner) if !inner.is_empty() => inner.iter().map(|(_, p)| *p).collect(),
                        _ => vec![middle],
                    };
                    !inner.iter().all(|p| under.iter().any(|o| qa.face_contains(*o, *p, accept)))
                })
            });
            (made.map(|(f, _)| f).collect(), sampled.get())
        }

        /// A body another kernel holds, in the record's own indices, answering each query, exact
        /// surface and exact curve as the record does, but for what `gives` leaves out.
        #[derive(Debug)]
        struct Held {
            body: Body,
            record: Brep,
            gives: Gives,
        }

        /// What the kernel holding a [`Held`] gives of it.
        #[derive(Clone, Copy, Debug)]
        pub(crate) struct Gives {
            /// Points along its edges.
            pub points: bool,
            /// Its queries. Without them the record answers those, and the kernel's circles run by their
            /// angle, a parameter of its own, not by the record's.
            pub queries: bool,
            /// The exact curves of its edges.
            pub curves: bool,
            /// Where its vertices are.
            pub vertices: bool,
            /// Its record.
            pub record: bool,
        }

        impl Gives {
            pub(crate) const ALL: Gives = Gives { points: true, queries: true, curves: true, vertices: true, record: true };
        }

        /// `b` held by [`Held`]: the router asks its queries, not its record.
        pub(crate) fn hold(b: &Body, points: bool) -> Body {
            hold_giving(b, Gives { points, ..Gives::ALL })
        }

        /// `b` held by a kernel that gives only this of it.
        pub(crate) fn hold_giving(b: &Body, gives: Gives) -> Body {
            Body::held(std::sync::Arc::new(Held { body: b.clone(), record: b.record().clone(), gives }))
        }

        impl HeldBody for Held {
            fn backend(&self) -> BackendId {
                BackendId("held")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                if !self.gives.record {
                    return Err(BackendError::Failed("this kernel gives no record".into()));
                }
                Ok(Exported { record: self.record.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
                Some(Ok(solidcraft_kernel::api::topology::of_record(&self.record)))
            }
            fn tolerance(&self) -> Option<f64> {
                Some(self.record.tolerance)
            }
            fn queries(&self) -> Option<Result<Box<dyn HeldQueries + '_>, BackendError>> {
                self.gives.queries.then(|| Ok(Box::new(Asked(Query::new(&self.record), self.gives.points)) as Box<dyn HeldQueries + '_>))
            }
            // With the edges' curves, what the body's size is measured from.
            fn vertex_point(&self, vertex: u64) -> Option<Result<[f64; 3], BackendError>> {
                Some(Ok(self.record.vertices.get(ix(vertex)?).filter(|_| self.gives.vertices)?.point))
            }
            fn face_exact(&self, face: u64) -> Option<Result<FaceExact, BackendError>> {
                let face = self.record.faces.get(ix(face)?)?;
                Some(Ok(FaceExact { surface: face.surface.clone(), form: face.nurbs.as_deref().cloned() }))
            }
            fn face_surface(&self, face: u64) -> Option<Result<HeldSurface, BackendError>> {
                let axis = |a: solidcraft_geom::UnitVec3| arr(Vec3::from(a));
                let f = ix(face).filter(|f| *f < self.record.faces.len())?;
                Some(Ok(match face_surface(&self.body, f) {
                    Some(FaceSurface::Plane { normal, point }) => HeldSurface::Plane { point: arr(point), normal: axis(normal) },
                    Some(FaceSurface::Cylinder { origin, axis: a, radius }) => HeldSurface::Cylinder { origin: arr(origin), axis: axis(a), radius },
                    Some(FaceSurface::Cone { apex, axis: a, half_angle }) => HeldSurface::Cone { apex: arr(apex), axis: axis(a), half_angle },
                    Some(FaceSurface::Sphere { center, radius }) => HeldSurface::Sphere { center: arr(center), radius },
                    Some(FaceSurface::Torus { center, axis: a, major, minor }) => {
                        HeldSurface::Torus { center: arr(center), axis: axis(a), major, minor }
                    }
                    None => HeldSurface::Spline,
                }))
            }
            fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn HeldCurve>, BackendError>> {
                let e = ix(edge)?;
                let of = self.record.edges.get(e)?;
                let exact = match solidcraft_kernel::curves::edge_curve_interval(of) {
                    Some(interval) if !self.gives.queries && matches!(of.curve, Curve::Circle { .. }) => {
                        EdgeExact { curve: of.curve.clone(), form: None, interval }
                    }
                    _ => EdgeExact { curve: of.curve.clone(), form: of.nurbs.as_deref().cloned(), interval: of.interval },
                };
                let kind = match self.body.edge_curve(e)?.kind() {
                    EdgeCurveKind::Line => HeldCurveKind::Line,
                    EdgeCurveKind::Polyline => HeldCurveKind::Polyline,
                    EdgeCurveKind::Circle { center, axis, radius, span } => {
                        HeldCurveKind::Circle { center: arr(center), axis: arr(Vec3::from(axis)), radius, span }
                    }
                    EdgeCurveKind::Ellipse => HeldCurveKind::Ellipse,
                    EdgeCurveKind::Spline => HeldCurveKind::Spline,
                    EdgeCurveKind::Other => HeldCurveKind::Other,
                };
                Some(Ok(Box::new(Along { edge: exact, kind, gives_exact: self.gives.curves })))
            }
            fn edge_tolerance(&self, edge: u64) -> Option<Result<f64, BackendError>> {
                Some(Ok(self.record.edges.get(ix(edge)?)?.tolerance))
            }
            fn vertex_tolerance(&self, vertex: u64) -> Option<Result<f64, BackendError>> {
                Some(Ok(self.record.vertices.get(ix(vertex)?)?.tolerance))
            }
        }

        /// [`Held`]'s curve of one edge: the record's.
        #[derive(Debug)]
        struct Along {
            edge: EdgeExact,
            kind: HeldCurveKind,
            gives_exact: bool,
        }

        impl HeldCurve for Along {
            fn interval(&self) -> [f64; 2] {
                self.edge.interval
            }
            fn point(&self, t: f64) -> Option<[f64; 3]> {
                RecordEvaluator::default().curve(self.edge.parameters()).ok()?.point(t).map(arr)
            }
            fn tangent(&self, _: f64) -> Option<[f64; 3]> {
                None
            }
            fn kind(&self) -> HeldCurveKind {
                self.kind
            }
            fn exact(&self) -> Option<EdgeExact> {
                self.gives_exact.then(|| self.edge.clone())
            }
        }

        /// [`Held`]'s queries: the record's.
        struct Asked<'a>(Query<'a>, bool);

        fn ix(id: u64) -> Option<usize> {
            usize::try_from(id).ok()
        }

        fn v(p: [f64; 3]) -> Vec3 {
            Vec3::new(p[0], p[1], p[2])
        }

        fn arr(p: Vec3) -> [f64; 3] {
            [p.x, p.y, p.z]
        }

        impl HeldQueries for Asked<'_> {
            fn edge_at(&self, edge: u64, t: f64) -> Option<([f64; 3], [f64; 3])> {
                self.0.edge_at(ix(edge)?, t).map(|(p, d)| (arr(p), arr(d)))
            }
            fn edge_interval(&self, edge: u64) -> Option<[f64; 2]> {
                self.0.edge_interval(ix(edge)?)
            }
            fn edge_faces(&self, edge: u64) -> Vec<u64> {
                ix(edge).map(|e| self.0.edge_faces(e).into_iter().map(|f| f as u64).collect()).unwrap_or_default()
            }
            fn edge_is_line(&self, edge: u64) -> bool {
                ix(edge).is_some_and(|e| self.0.edge_is_line(e))
            }
            fn edge_points(&self, edge: u64, sag: f64) -> Option<Vec<(f64, [f64; 3])>> {
                let points = self.0.edge_points(ix(edge)?, sag)?;
                self.1.then(|| points.into_iter().map(|(t, p)| (t, arr(p))).collect())
            }
            fn outline_stretches(&self, view: [f64; 3], size: f64) -> Result<Vec<OutlineStretch>, QueryRefused> {
                self.0.outline_stretches(v(view), size)
            }
            fn edge_distance(&self, edge: u64, point: [f64; 3], sag: f64) -> Option<f64> {
                self.0.edge_distance(ix(edge)?, v(point), sag)
            }
            fn face_uv(&self, face: u64, point: [f64; 3], accept: f64) -> Option<[f64; 2]> {
                self.0.face_uv(ix(face)?, v(point), accept)
            }
            fn face_normal(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
                self.0.face_normal(ix(face)?, uv).map(arr)
            }
            fn face_contains(&self, face: u64, point: [f64; 3], accept: f64) -> bool {
                ix(face).is_some_and(|f| self.0.face_contains(f, v(point), accept))
            }
            fn faces_at(&self, point: [f64; 3], accept: f64) -> Vec<(f64, u64)> {
                self.0.faces_at(v(point), accept).into_iter().map(|(d, f)| (d, f as u64)).collect()
            }
            fn faces_against(&self, normal: [f64; 3], samples: &[([f64; 3], [f64; 3])], accept: f64) -> Vec<u64> {
                let samples: Vec<(Vec3, Vec3)> = samples.iter().map(|(p, d)| (v(*p), v(*d))).collect();
                self.0.faces_against(v(normal), &samples, accept).into_iter().map(|f| f as u64).collect()
            }
            fn ray(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> Result<Vec<(f64, u64, [f64; 3])>, u64> {
                let hits = self.0.ray(v(origin), v(direction), accept, reach).map_err(|f| f as u64)?;
                Ok(hits.into_iter().map(|(t, f, p)| (t, f as u64, arr(p))).collect())
            }
            fn ray_known(&self, origin: [f64; 3], direction: [f64; 3], accept: f64, reach: f64) -> (Vec<(f64, u64, [f64; 3])>, Option<u64>) {
                let (hits, untested) = self.0.ray_known(v(origin), v(direction), accept, reach);
                (hits.into_iter().map(|(t, f, p)| (t, f as u64, arr(p))).collect(), untested.map(|f| f as u64))
            }
            fn cylinder_angle_in_v(&self, face: u64) -> Option<bool> {
                self.0.cylinder_angle_in_v(ix(face)?)
            }
            fn cylinder_axial_extent(&self, face: u64, tolerance: f64) -> Option<AxialExtent> {
                self.0.cylinder_axial_extent(ix(face)?, tolerance)
            }
            fn face_point(&self, face: u64, uv: [f64; 2]) -> Option<[f64; 3]> {
                self.0.face_point(ix(face)?, uv).map(arr)
            }
            fn closest_in_ball_known(&self, center: [f64; 3], radius: f64, accept: f64) -> (Option<(f64, u64, [f64; 3])>, Vec<u64>) {
                let (closest, untested) = self.0.closest_in_ball_known(v(center), radius, accept);
                (closest.map(|(d, f, p)| (d, f as u64, arr(p))), untested.into_iter().map(|f| f as u64).collect())
            }
            fn sharp_edge_side(&self, edge: u64, min_angle_rad: f64, accept: f64) -> Option<bool> {
                self.0.sharp_edge_side(ix(edge)?, min_angle_rad, accept)
            }
            fn sharp_convex_edges(&self, min_angle_rad: f64, accept: f64) -> Vec<(u64, [f64; 2])> {
                self.0.sharp_convex_edges(min_angle_rad, accept).into_iter().map(|(e, span)| (e as u64, span)).collect()
            }
            fn point_near_edges(&self, edges: &[(u64, [f64; 2])], p: [f64; 3], margin: f64) -> bool {
                let mapped: Vec<(usize, [f64; 2])> = edges.iter().filter_map(|&(e, span)| Some((ix(e)?, span))).collect();
                !mapped.is_empty() && self.0.point_near_edges(&mapped, v(p), margin)
            }
        }

        /// A 2 mm plate with a row of eight holes, then eight more beside them: the walls found are
        /// the ones found before, the new holes' and no others, for a fraction of the samplings.
        /// Bodies another kernel holds give the same walls, asked of that kernel, its edge points
        /// or none.
        #[test]
        fn walls_sample_each_outline_edge_once() {
            let cut = |a: Body, x: f64, y: f64| {
                let tool = cylinder(Vec3::new(x, y, -1.0), Vec3::Z, 2.0, 4.0).expect("a hole");
                boolean(&a, &tool, BoolOp::Cut).expect("the cut").expect("a plate is left")
            };
            let xs: Vec<f64> = (1..=8).map(|i| f64::from(i) * 10.0).collect();
            let plate = box_solid(Vec3::ZERO, Vec3::new(90.0, 20.0, 2.0)).expect("plate");
            let was = xs.iter().fold(plate, |b, x| cut(b, *x, 6.0));
            let now = xs.iter().fold(was.clone(), |b, x| cut(b, *x, 14.0));
            let tol = (was.size() * 1e-7).clamp(1e-7, 1e-3);
            let (before, sampled_before) = walls_before(&was, &now, tol);
            SAMPLED.with(|n| n.set(0));
            let found = walls(&was, &now, tol);
            let sampled = SAMPLED.with(std::cell::Cell::get);
            assert_eq!(found, before);
            let plane = |f: &usize| matches!(now.record().faces[*f].surface, Surface::Plane { .. } | Surface::PlaneThrough { .. });
            assert!(!found.is_empty() && !found.iter().any(plane), "{found:?}");
            println!("walls: {sampled} outline edges sampled, {sampled_before} before");
            assert!(sampled * 3 <= sampled_before, "sampled {sampled}, before {sampled_before}");
            assert_eq!(walls(&hold(&was, true), &hold(&now, true), tol), found, "held");
            assert_eq!(walls(&hold(&was, false), &now, tol), found, "held, with no edge points");
        }

        /// The shadow of a hole at a slant through a 2 mm plate, a round one, whose wall folds, and
        /// a square one: its area is the one worked out by hand, and a body another kernel holds
        /// gives the same outline to the last digit with no record made of it (#42580).
        #[test]
        fn a_held_bodys_shadow_is_read_without_its_record() {
            // 3 across to 4 down: over the thickness the hole moves 1.5 mm.
            let way = Vec3::new(0.6, 0.0, 0.8);
            let across = Plane { origin: Vec3::ZERO, x: Vec3::new(0.8, 0.0, -0.6), y: Vec3::Y };
            let side = Region2 {
                outer: Loop2::polygon(&[Vec2::new(-2.0, -2.0), Vec2::new(2.0, -2.0), Vec2::new(2.0, 2.0), Vec2::new(-2.0, 2.0)]),
                holes: Vec::new(),
            };
            let round = cylinder(way * -10.0, way, 2.0, 25.0).expect("a round tool");
            let square = extrude(&across, &[side], -10.0, 15.0).expect("a square tool").remove(0);
            // An ellipse of radii 2.5 and 2, or a rectangle of 5 by 4, drawn 1.5 mm along x.
            // Each with a point of its wall between the plate's faces, and the way off the wall there.
            let round = (round, 5.0 * std::f64::consts::PI + 6.0, Vec3::new(1.198, 1.92, 0.664), Vec3::new(0.224, 0.96, -0.168));
            let square = (square, 26.0, Vec3::new(0.75, 2.0, 1.0), Vec3::Y);
            for (what, (tool, area, on, off)) in [("round", round), ("square", square)] {
                let was = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 2.0)).expect("plate");
                let now = boolean(&was, &tool, BoolOp::Cut).expect("the cut").expect("a plate is left");
                let cut = walls(&was, &now, 1e-6);
                let read = |b: &Body| {
                    let slab = Slab::new(&PanelSurface::Plane, Rigid3::IDENTITY, 2.0);
                    shadow(b, &Query::of(b), &slab, &cut, "the panel", 0.0, 1e-6, 1e-3)
                };
                let shape = read(&now).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(shape.len(), 1, "{what}");
                assert!((shape[0].area() - area).abs() < 1e-2, "{what}: {} mm², not {area}", shape[0].area());
                let held = hold(&now, true);
                assert_eq!(read(&held), Ok(shape), "{what}, held");
                assert_eq!(held.held_record_reads(), Some((false, 0)), "{what}: {:?}", solidcraft_kernel::record_reads().sites);

                // A step that lands just off a wall is still on it when the wall's edges are far for
                // the step, and not when it may have crossed one.
                let stays = |b: &Body, step: f64| {
                    let (q, slab) = (Query::of(b), Slab::new(&PanelSurface::Plane, Rigid3::IDENTITY, 2.0));
                    let wall = cut.iter().copied().find(|f| q.face_contains(*f, on, 1e-5)).expect("the point's wall");
                    let p = on + off * 0.01;
                    assert!(!q.face_contains(wall, p, 1e-5), "{what}: off the wall");
                    let r = Reader { q: &q, slab: &slab, surfaces: Vec::new(), forward: Vec::new(), tol: 1e-6, sag: 1e-3, step, name: "the panel" };
                    r.inside(wall, p, step)
                };
                let held = hold(&now, true);
                for b in [&now, &held] {
                    assert_eq!((stays(b, 0.1), stays(b, 1.0)), (true, false), "{what}");
                }
                assert_eq!(held.held_record_reads(), Some((false, 0)), "{what}, a step: {:?}", solidcraft_kernel::record_reads().sites);

                // The sense of every face, as its record's first shell that has it gives it.
                let sense = |f: usize| {
                    now.record().shells.iter().find_map(|s| match s {
                        Shell::Faces { faces, .. } => faces.iter().find(|of| of.face as usize == f).map(|of| of.forward),
                        _ => None,
                    })
                };
                let senses: Vec<Option<bool>> = (0..now.face_count()).map(sense).collect();
                assert_eq!((used_forward(&now), used_forward(&held)), (senses.clone(), senses), "{what}");
            }
        }
    }
}

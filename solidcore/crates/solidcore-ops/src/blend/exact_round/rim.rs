//! Whole circular rims, any number at once, chamfered or rounded in closed form, with the
//! straight edges and tangent chains picked beside them, put into the body's record from the
//! kernel's closed forms
//! ([`solidcore::blend::exact_round::rim`]): each rim's circle becomes its two contact circles,
//! the two faces' seams are cut back to them, and one cone, cylinder or torus (for a
//! curvature-continuous round, one turned net) with its own seam
//! goes in between. Nothing is traced, intersected or stitched; every face, edge and vertex the
//! blends leave keeps its place in the input, so the kernel's attributes carry over to it.
//!
//! The rims go into the record first ([`rims`]), then the other picks on that record: rounds by
//! [`super::round`] and [`super::chain`], chamfers by [`bevels`] and [`super::chain`]. The
//! kernel's body is built once, of the last record.
//!
//! A chamfer is of one distance, of two, or of a distance and an angle. Its first distance runs
//! along the face told for each edge ([`Pick::first`]), which is side 0 of its rim here, so the
//! definition its face keeps has its sizes on the faces they were asked on.
//!
//! Where strips are not clear of each other, [`no_room`] says whether the sessions are sure to
//! refuse them; then nothing else is tried.
//!
//! All or nothing: `None` where one pick is not covered. A rim is covered where it is one whole
//! circle on its form between two faces of revolution about its axis, no edge but the faces' own
//! seams meets it, each contact circle keeps clear of every other loop and contact of its face
//! ([`clear_on_net`], [`clear_on_plane`]), and the ring of material taken away or added keeps
//! clear of every other face and ring ([`clear_of_the_body`]). Contacts of two rims, or of a rim
//! and a chain, may touch at a point of a plane face: they are split there last ([`touch`]).
//!
//! No recursion. Every search over pairs is a sweep over sorted intervals ([`meeting`]).

use super::touch::{self, Touch};
use super::{chain, left, on_kernel, read, record_of, Input, Made, Rounded};
use crate::attempts::run_some;
use crate::blend::Blend;
use solidcore::blend::exact_round::rim::{
    in_parameter, into_plane, mitred, near, one_offset, overlaps, parameter_at, planes_meet,
    put_on_iso_line, runs_past, same_weight, seam_axis, seam_run, square_setbacks, sure_depth,
    touching, unweighted, widened, Bevel, OnPlane, Rim, RimFace, RimSize, Ring,
};
use solidcore::blend::exact_round::{self as x, Side};
use solidcore::curve::curve::{Curve, CurveKind};
use solidcore::eval as k;
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::{edge, face, vertex, EdgeId, FaceId};
use solidcore::{Brep, Kernel};
use solidcore_convert::{curve2, record_curve, record_curve2, record_surface};
use solidcore_record::brep::{
    self as r, Curve2, Edge, Face, Loop, OrientedEdge, OrientedFace, Shell, Vertex,
};
use std::collections::{BTreeMap, BTreeSet};

fn idx(n: usize) -> Option<u32> {
    u32::try_from(n).ok()
}

/// A straight pcurve from `a` at `lo` to `b` at `hi`.
fn straight([lo, hi]: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Curve2 {
    Curve2::Spline {
        knots: vec![lo, lo, hi, hi],
        points: vec![a, b],
    }
}

/// A pcurve's control points.
fn points2(c: &Curve2) -> Option<Vec<[f64; 2]>> {
    match c {
        Curve2::Spline { points, .. } => Some(points.clone()),
        Curve2::RationalSpline { homogeneous, .. } => {
            homogeneous.iter().map(|h| unweighted(*h)).collect()
        }
    }
}

/// The least and the greatest of the (u, v) `points` along axis `a`.
fn range(points: &[[f64; 2]], a: usize) -> Option<[f64; 2]> {
    points.iter().try_fold(
        [f64::INFINITY, f64::NEG_INFINITY],
        |[lo, hi], p| -> Option<[f64; 2]> {
            let t = *p.get(a)?;
            Some([lo.min(t), hi.max(t)])
        },
    )
}

/// The pcurve `c`, on an iso-line at one value of axis `a`, moved to the iso-line at `to`.
fn on_iso_line(c: &Curve2, a: usize, to: f64) -> Option<Curve2> {
    let mut c = c.clone();
    match &mut c {
        Curve2::Spline { points, .. } => {
            for p in points {
                *p.get_mut(a)? = to;
            }
        }
        Curve2::RationalSpline { homogeneous, .. } => {
            for h in homogeneous {
                put_on_iso_line(h, a, to)?;
            }
        }
    }
    Some(c)
}

/// Whether the net runs straight and evenly along axis `a`: degree 1 on two control points of
/// one weight.
fn straight_along(net: &k::Surface, a: usize) -> bool {
    match net {
        k::Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => {
            let ends = |knots: &[f64]| knots.len() == 4;
            if a == 0 {
                matches!(homogeneous.as_slice(), [p, q] if ends(u_knots)
                    && p.len() == q.len()
                    && p.iter().zip(q).all(|(p, q)| same_weight(p[3], q[3])))
            } else {
                ends(v_knots)
                    && homogeneous
                        .iter()
                        .all(|row| matches!(row.as_slice(), [p, q] if same_weight(p[3], q[3])))
            }
        }
        _ => false,
    }
}

/// A rim's place on a curved face: the face's seam from it, and the iso-lines of the rim and of
/// its contact on the face's net.
#[derive(Clone, Copy)]
struct OnNet {
    seam: u32,
    /// The seam's end at the rim.
    at: usize,
    /// The axis of the net's (u, v) along the seam.
    along: usize,
    from: f64,
    to: f64,
    /// What a millimetre along the seam is in that parameter.
    per: f64,
}

/// A picked edge.
#[derive(Clone, Copy)]
struct Pick {
    edge: u32,
    size: RimSize,
    /// The face a chamfer's first size is along; `None` where either may take it.
    first: Option<u32>,
}

/// The two uses of an edge, that on the face `first` first; `None` where it is neither's face.
fn led<T>([a, b]: [T; 2], face: impl Fn(&T) -> u32, first: Option<u32>) -> Option<[T; 2]> {
    match first {
        Some(f) if f == face(&b) => Some([b, a]),
        Some(f) if f != face(&a) => None,
        _ => Some([a, b]),
    }
}

/// A picked rim.
struct One {
    edge: u32,
    faces: [u32; 2],
    /// Each use's (loop, position) in its face.
    places: [(usize, usize); 2],
    /// Whether the material's boundary runs along the rim on side 0 (against it on side 1).
    along: bool,
    rim: Rim,
    nets: [Option<OnNet>; 2],
}

/// A use of an edge: its face, loop and position, and its direction.
type Place = (u32, usize, usize, bool);

/// Each edge's uses.
fn places(rec: &r::Brep) -> Option<Vec<Vec<Place>>> {
    let mut out: Vec<Vec<Place>> = vec![Vec::new(); rec.edges.len()];
    for (fi, f) in rec.faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            if let Loop::Edges { edges } = l {
                for (p, u) in edges.iter().enumerate() {
                    out.get_mut(u.edge as usize)?
                        .push((idx(fi)?, li, p, u.forward));
                }
            }
        }
    }
    Some(out)
}

pub(super) fn use_at(rec: &r::Brep, (f, l, p): (u32, usize, usize)) -> Option<&OrientedEdge> {
    match rec.faces.get(f as usize)?.loops.get(l)? {
        Loop::Edges { edges } => edges.get(p),
        Loop::Vertex { .. } => None,
    }
}

fn use_at_mut(rec: &mut r::Brep, (f, l, p): (u32, usize, usize)) -> Option<&mut OrientedEdge> {
    match rec.faces.get_mut(f as usize)?.loops.get_mut(l)? {
        Loop::Edges { edges } => edges.get_mut(p),
        Loop::Vertex { .. } => None,
    }
}

fn is_line(rec: &r::Brep, e: u32) -> bool {
    rec.edges
        .get(e as usize)
        .is_some_and(|e| matches!(e.curve, r::Curve::Line { .. }) && e.nurbs.is_none())
}

/// Whether the rim of `edge` is one vertex's closed curve.
fn closed(rec: &r::Brep, edge: u32) -> Option<bool> {
    let [s, t] = rec.edges.get(edge as usize)?.vertices;
    Some(s == t)
}

/// The rim `pick` with its blend, `None` where it is not covered.
fn one(input: &Input<'_>, places: &[Vec<Place>], pick: Pick) -> Option<One> {
    let Pick {
        edge: e,
        size,
        first,
    } = pick;
    let rec = input.rec;
    let edge = rec.edges.get(e as usize)?;
    let v = edge.vertices[0];
    let p = input.point(v)?;
    let &[u0, u1] = places.get(e as usize)?.as_slice() else {
        return None;
    };
    if u0.0 == u1.0 {
        return None;
    }
    let [u0, u1] = led([u0, u1], |u| u.0, first)?;
    let curve = input.curves.get(e as usize)?.as_ref()?;
    let form = input.forms.get(e as usize)?.as_ref()?;
    // the other edges at the rim's vertex: the curved faces' seams, one each
    let others: Vec<u32> = input
        .at_vertex
        .get(v as usize)?
        .iter()
        .copied()
        .filter(|o| *o != e)
        .collect();
    let mut seams = 0;
    let mut into = [[0.0; 3]; 2];
    let mut nets = [None; 2];
    for ((into, on_net), (f, l, at, forward)) in into.iter_mut().zip(&mut nets).zip([u0, u1]) {
        if let Some((plane, outward)) = input.plane(f) {
            *into = into_plane(
                form,
                Side {
                    plane,
                    outward,
                    forward,
                },
            )?;
            continue;
        }
        let net = input.nets.get(f as usize)?.as_ref()?;
        let mut own = others
            .iter()
            .copied()
            .filter(|o| input.faces_of(*o) == Some([f, f]));
        let (Some(seam), None) = (own.next(), own.next()) else {
            return None;
        };
        seams += 1;
        let s = rec.edges.get(seam as usize)?;
        if !is_line(rec, seam) || s.vertices[0] == s.vertices[1] {
            return None;
        }
        let end = usize::from(s.vertices[1] == v);
        *into = x::rim::between(p, input.point(*s.vertices.get(1 - end)?)?);
        // the rim on an iso-line of the net, the seam square to it, both ways round
        let rim_uv = points2(&use_at(rec, (f, l, at))?.pcurve)?;
        let along = seam_axis([range(&rim_uv, 0)?, range(&rim_uv, 1)?]);
        if !straight_along(net, along) {
            return None;
        }
        let mut ends = Vec::new();
        for &(sf, sl, sp, _) in places.get(seam as usize)? {
            let c = curve2(&use_at(rec, (sf, sl, sp))?.pcurve);
            let here = c.eval(*s.interval.get(end)?)?;
            let there = c.eval(*s.interval.get(1 - end)?)?;
            ends.push([*here.get(along)?, *there.get(along)?]);
        }
        let [from, per] = seam_run(range(&rim_uv, along)?, &ends, *into, rec.tolerance)?;
        *on_net = Some(OnNet {
            seam,
            at: end,
            along,
            from,
            to: from,
            per,
        });
    }
    if others.len() != seams {
        return None;
    }
    let side = |f: u32, into: x::V3| -> Option<RimFace<'_>> {
        Some(RimFace {
            surface: input.surfaces.get(f as usize)?.as_ref()?,
            into,
        })
    };
    let rim = Rim::new(
        curve,
        form,
        edge.interval,
        [side(u0.0, into[0])?, side(u1.0, into[1])?],
        size,
        rec.tolerance,
    )?;
    if !near(p, rim.start_point(), rec.tolerance) {
        return None;
    }
    for (n, setback) in nets.iter_mut().zip(rim.setbacks()) {
        if let Some(n) = n {
            n.to = parameter_at(n.from, setback, n.per);
        }
    }
    // the two faces' material runs along the rim opposite ways
    let along = [u0, u1].map(|(f, _, _, fwd)| Some(input.outward.get(f as usize)? == &fwd));
    let [Some(a0), Some(a1)] = along else {
        return None;
    };
    (a0 != a1).then_some(One {
        edge: e,
        faces: [u0.0, u1.0],
        places: [(u0.1, u0.2), (u1.1, u1.2)],
        along: a0,
        rim,
        nets,
    })
}

/// The pairs `(i, j)` of `spans` that come within `margin` of each other, handed to `clear`:
/// whether it answers `true` for all.
fn meeting(
    spans: &[[f64; 2]],
    margin: f64,
    mut clear: impl FnMut(usize, usize) -> Option<bool>,
) -> Option<bool> {
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|a, b| {
        let lo = |i: &usize| spans.get(*i).map_or(0.0, |s| s[0]);
        lo(a).total_cmp(&lo(b)).then(a.cmp(b))
    });
    for (n, &i) in order.iter().enumerate() {
        let end = widened(spans.get(i)?[1], margin);
        for &j in order.iter().skip(n + 1) {
            if spans.get(j)?[0] > end {
                break;
            }
            if !clear(i, j)? {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Whether on the curved face `f` the bands between the rims of `here` (each a rim and its side)
/// and their contacts keep clear of each other and of every other edge's pcurve but the seams'.
fn clear_on_net(input: &Input<'_>, ones: &[One], here: &[(usize, usize)], f: u32) -> Option<bool> {
    let first = here
        .iter()
        .find_map(|&(i, s)| ones.get(i)?.nets.get(s).copied()?)?;
    let mut margin = 0.0f64;
    // (the span, whether it is a rim's band)
    let mut spans: Vec<([f64; 2], bool)> = Vec::new();
    for &(i, s) in here {
        let o = ones.get(i)?;
        let n = (*o.nets.get(s)?)?;
        if n.along != first.along {
            return None;
        }
        let m = x::margin(o.rim.largest_setback(), input.rec.tolerance);
        margin = margin.max(in_parameter(m, n.per));
        spans.push(([n.from.min(n.to), n.from.max(n.to)], true));
    }
    let rims: Vec<u32> = here
        .iter()
        .map(|&(i, _)| ones.get(i).map(|o| o.edge))
        .collect::<Option<_>>()?;
    for l in &input.rec.faces.get(f as usize)?.loops {
        let Loop::Edges { edges } = l else {
            return None;
        };
        for u in edges {
            if rims.binary_search(&u.edge).is_ok() || input.faces_of(u.edge) == Some([f, f]) {
                continue;
            }
            spans.push((range(&points2(&u.pcurve)?, first.along)?, false));
        }
    }
    spans.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    let (mut any, mut band) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for ([lo, hi], rim) in spans {
        if lo <= widened(if rim { any } else { band }, margin) {
            return Some(false);
        }
        any = any.max(hi);
        if rim {
            band = band.max(hi);
        }
    }
    Some(true)
}

/// What an edge or a rim's sweep is on a plane face.
enum Flat {
    Rim(Ring, f64),
    Circle(Ring),
    Hull(Vec<x::V3>),
}

/// Two rims (by their places, in order) whose contacts touch.
type Touching = ([usize; 2], Touch);

/// Whether on the plane face `f` the rings the blends of `here` sweep keep clear of each other
/// and of every other edge, or two of them touch at a point, which goes to `touching`.
fn clear_on_plane(
    input: &Input<'_>,
    ones: &[One],
    here: &[(usize, usize)],
    f: u32,
    touching: &mut Vec<Touching>,
) -> Option<bool> {
    let rec = input.rec;
    let mut flats: Vec<Flat> = Vec::new();
    let mut rims: Vec<u32> = Vec::new();
    let mut margin = 0.0f64;
    for &(i, s) in here {
        let o = ones.get(i)?;
        let m = x::margin(o.rim.largest_setback(), rec.tolerance);
        margin = margin.max(m);
        rims.push(o.edge);
        flats.push(Flat::Rim(o.rim.swept(s)?, m));
    }
    for l in &rec.faces.get(f as usize)?.loops {
        let Loop::Edges { edges } = l else {
            return None;
        };
        for u in edges {
            if rims.binary_search(&u.edge).is_ok() {
                continue;
            }
            let e = rec.edges.get(u.edge as usize)?;
            let curve = input.curves.get(u.edge as usize)?.as_ref()?;
            let form = input.forms.get(u.edge as usize)?.as_ref();
            flats.push(match curve {
                k::Curve::Circle { frame, radius } if e.vertices[0] == e.vertices[1] => {
                    Flat::Circle(Ring {
                        centre: frame.origin,
                        radii: [*radius; 2],
                    })
                }
                _ => Flat::Hull(x::curve_points(curve, form, e.interval)?),
            });
        }
    }
    let boxes: Vec<x::Bounds> = flats
        .iter()
        .map(|f| match f {
            Flat::Rim(r, _) | Flat::Circle(r) => Some(r.bounds()),
            Flat::Hull(points) => x::bounds(points),
        })
        .collect::<Option<_>>()?;
    let a = longest(&boxes);
    let spans = along_axis(&boxes, a)?;
    meeting(&spans, margin, |i, j| {
        Some(match (flats.get(i)?, flats.get(j)?) {
            (Flat::Rim(a, m), Flat::Rim(b, n)) => {
                a.clear_of(b, m.max(*n)) || {
                    // (the rims come first in the list)
                    let (&(p, s), &(q, t)) = (here.get(i)?, here.get(j)?);
                    let (one, other) = (&ones.get(p)?.rim, &ones.get(q)?.rim);
                    let at = one.touches(other, [s, t], rec.tolerance);
                    if let Some(at) = at {
                        touching.push(([p.min(q), p.max(q)], Touch { face: f, at }));
                    }
                    at.is_some()
                }
            }
            (Flat::Rim(a, m), Flat::Circle(b)) | (Flat::Circle(b), Flat::Rim(a, m)) => {
                a.clear_of(b, *m)
            }
            (Flat::Rim(a, m), Flat::Hull(b)) | (Flat::Hull(b), Flat::Rim(a, m)) => {
                a.clear_of_hull(b, *m)
            }
            _ => true,
        })
    })
}

/// The axis the finite boxes `boxes` spread the most along.
fn longest(boxes: &[x::Bounds]) -> usize {
    let mut all = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for [lo, hi] in boxes {
        if lo.iter().chain(hi).all(|t| t.is_finite()) {
            let [least, most] = &mut all;
            for (m, t) in least.iter_mut().zip(lo) {
                *m = m.min(*t);
            }
            for (m, t) in most.iter_mut().zip(hi) {
                *m = m.max(*t);
            }
        }
    }
    let [lo, hi] = all;
    let spread = x::rim::between(lo, hi);
    (0..3)
        .max_by(|&a, &b| {
            let d = |i: usize| spread.get(i).copied().unwrap_or(0.0);
            d(a).total_cmp(&d(b))
        })
        .unwrap_or(0)
}

fn along_axis(boxes: &[x::Bounds], a: usize) -> Option<Vec<[f64; 2]>> {
    boxes
        .iter()
        .map(|[lo, hi]| Some([*lo.get(a)?, *hi.get(a)?]))
        .collect()
}

/// Whether each rim's ring of material keeps clear of every face but its two, and of every
/// other rim's ring but one it only touches (`touching`): by their boxes, else
/// ([`Rim::clear_of_face`], [`Rim::clear_of_rim`], [`Rim::clear_of_wall`]) by a plane beside it,
/// in the half-plane of an axis they share or seen along the axis.
fn clear_of_the_body(input: &Input<'_>, ones: &[One], touching: &[Touching]) -> Option<bool> {
    let everywhere = [[f64::NEG_INFINITY; 3], [f64::INFINITY; 3]];
    let mut boxes: Vec<x::Bounds> = ones.iter().map(|o| o.rim.reach()).collect();
    for f in 0..input.rec.faces.len() {
        boxes.push(input.face_box(f).unwrap_or(everywhere));
    }
    let margins: Vec<f64> = ones
        .iter()
        .map(|o| x::margin(o.rim.largest_setback(), input.rec.tolerance))
        .collect();
    let margin = margins.iter().copied().fold(0.0, f64::max);
    let spans = along_axis(&boxes, longest(&boxes))?;
    meeting(&spans, margin, |i, j| {
        let (i, j) = (i.min(j), i.max(j));
        let Some(o) = ones.get(i) else {
            return Some(true);
        };
        let m = margins.get(j).copied().unwrap_or(0.0).max(*margins.get(i)?);
        if !x::overlap(boxes.get(i)?, boxes.get(j)?, m) {
            return Some(true);
        }
        if let Some(other) = ones.get(j) {
            let touch = || touching.iter().any(|(two, _)| *two == [i, j]);
            return Some(o.rim.clear_of_rim(&other.rim, m) || touch());
        }
        let f = j - ones.len();
        if o.faces.iter().any(|g| *g as usize == f) {
            return Some(true);
        }
        let points = input
            .nets
            .get(f)?
            .as_ref()
            .and_then(|n| x::surface_points(n, None))
            .unwrap_or_default();
        Some(input.surfaces.get(f)?.as_ref().is_some_and(|s| {
            o.rim.clear_of_face(s, &points, m)
                || input
                    .boundary_points(f)
                    .is_some_and(|edges| o.rim.clear_of_wall(s, &edges, m))
        }))
    })
}

/// The record with the closed edges `picks` blended, `None` where one is not covered (see the
/// module docs). Where contacts touch, the touches go to `touches`, and the record is only whole
/// once it is split there.
#[allow(clippy::too_many_lines)]
fn rims(input: &Input<'_>, picks: &[Pick], touches: &mut Vec<Touch>) -> Option<Rounded> {
    let rec = input.rec;
    let places = places(rec)?;
    let mut ones: Vec<One> = picks
        .iter()
        .map(|&pick| one(input, &places, pick).or_else(|| left(&"a rim of another kind")))
        .collect::<Option<_>>()?;
    // (in the edges' order: the checks below look the rims of a face up by their edge)
    ones.sort_by_key(|o| o.edge);
    let mut on_face: BTreeMap<u32, Vec<(usize, usize)>> = BTreeMap::new();
    for (i, o) in ones.iter().enumerate() {
        for (s, f) in o.faces.iter().enumerate() {
            on_face.entry(*f).or_default().push((i, s));
        }
    }
    let mut touching = Vec::new();
    for (&f, here) in &on_face {
        let clear = if input.plane(f).is_some() {
            clear_on_plane(input, &ones, here, f, &mut touching)?
        } else {
            clear_on_net(input, &ones, here, f)?
        };
        if !clear {
            return left(&"a rim's contact is not clear on its face");
        }
    }
    if !clear_of_the_body(input, &ones, &touching)? {
        return left(&"a rim is not clear of the body");
    }
    touches.extend(touching.into_iter().map(|(_, touch)| touch));

    let mut out = rec.clone();
    let tol = x::made_tolerance(rec.tolerance);
    let mut made = Vec::with_capacity(ones.len());
    let mut made_as = Vec::with_capacity(ones.len());
    // the seams cut back: at each end, the net's parameter there
    let mut cut: BTreeMap<u32, (usize, [Option<f64>; 2])> = BTreeMap::new();
    for o in &ones {
        let old = rec.edges.get(o.edge as usize)?;
        let [t0, t1] = old.interval;
        let edge_tolerance = tol.max(o.rim.moved_tolerance(old.tolerance));
        let mut ends = [0u32; 2];
        let mut contacts = [0u32; 2];
        let mut uv = [None; 2];
        for (side, (((&f, &(l, p)), on_net), (end, contact))) in o
            .faces
            .iter()
            .zip(&o.places)
            .zip(&o.nets)
            .zip(ends.iter_mut().zip(&mut contacts))
            .enumerate()
        {
            let q = o.rim.foot(side)?;
            *end = idx(out.vertices.len())?;
            out.vertices.push(Vertex {
                point: q,
                tolerance: tol,
            });
            let (circle, form) = o.rim.contact(side)?;
            let old_use = use_at(rec, (f, l, p))?;
            let pcurve = if let Some(n) = on_net {
                // the seam ends at the contact now
                let line = input.curves.get(n.seam as usize)?.as_ref()?;
                let t = x::line_parameter(line, q)?;
                if !near(q, *x::curve_points(line, None, [t, t])?.first()?, tol) {
                    return None;
                }
                let seam = out.edges.get_mut(n.seam as usize)?;
                *seam.interval.get_mut(n.at)? = t;
                *seam.vertices.get_mut(n.at)? = *end;
                let (_, at) = cut.entry(n.seam).or_insert((n.along, [None; 2]));
                *at.get_mut(n.at)? = Some(n.to);
                let moved = on_iso_line(&old_use.pcurve, n.along, n.to)?;
                *uv.get_mut(side)? = points2(&moved)?.first().copied();
                moved
            } else {
                let (plane, _) = input.plane(f)?;
                let (pcurve, points) = x::plane_pcurve(plane, &circle, Some(&form), [t0, t1])?;
                let face = out.faces.get_mut(f as usize)?;
                face.domain = x::grown(face.domain, &points);
                record_curve2(pcurve)
            };
            *contact = idx(out.edges.len())?;
            out.edges.push(Edge {
                curve: record_curve(circle).ok()?,
                nurbs: Some(record_curve(form).ok()?),
                interval: [t0, t1],
                vertices: [*end; 2],
                tolerance: edge_tolerance,
                uses: Vec::new(),
            });
            let u = use_at_mut(&mut out, (f, l, p))?;
            u.edge = *contact;
            u.pcurve = pcurve;
        }
        let (seam, form) = o.rim.seam()?;
        let seam_edge = idx(out.edges.len())?;
        out.edges.push(Edge {
            curve: record_curve(seam).ok()?,
            nurbs: match form {
                Some(form) => Some(record_curve(form).ok()?),
                None => None,
            },
            interval: [0.0, 1.0],
            vertices: ends,
            tolerance: tol,
            uses: Vec::new(),
        });
        let (label, net) = o.rim.face()?;
        let fi = idx(out.faces.len())?;
        let used =
            |edge: u32, forward: bool, over: [f64; 2], a: [f64; 2], b: [f64; 2]| OrientedEdge {
                edge,
                forward,
                pcurve: straight(over, a, b),
            };
        // counter-clockwise in (u, v): along the contact at v = 0, up the seam at the rim's end,
        // back along the contact at v = 1, down the seam at its start
        let nurbs = match &label {
            // (the label is the net)
            k::Surface::RationalSpline { .. } => None,
            _ => Some(record_surface(net).ok()?),
        };
        out.faces.push(Face {
            surface: record_surface(label).ok()?,
            nurbs,
            domain: [[t0, t1], [0.0, 1.0]],
            loops: vec![Loop::Edges {
                edges: vec![
                    used(contacts[0], true, [t0, t1], [t0, 0.0], [t1, 0.0]),
                    used(seam_edge, true, [0.0, 1.0], [t1, 0.0], [t1, 1.0]),
                    used(contacts[1], false, [t0, t1], [t0, 1.0], [t1, 1.0]),
                    used(seam_edge, false, [0.0, 1.0], [t0, 0.0], [t0, 1.0]),
                ],
            }],
        });
        // the new face runs along the contact on side 0 against that side's face
        put_in_shell(&mut out, fi, !o.along)?;
        made.push(fi);
        made_as.push(Made::Blend {
            supports: o.faces,
            size: o.rim.size(),
            wedge: o.rim.wedge(),
            centre: o.rim.ball(),
            arc: true,
            uv,
        });
    }
    // the cut seams' pcurves, between their new ends
    for (&seam, &(along, at)) in &cut {
        let was = rec.edges.get(seam as usize)?.interval;
        let now = out.edges.get(seam as usize)?.interval;
        if !x::interval_has_length(now) || now[0] < was[0] || now[1] > was[1] {
            return None;
        }
        for &(f, l, p, _) in places.get(seam as usize)? {
            let old = curve2(&use_at(rec, (f, l, p))?.pcurve);
            let (mut a, mut b) = (old.eval(now[0])?, old.eval(now[1])?);
            for (q, v) in [&mut a, &mut b].into_iter().zip(at) {
                if let Some(v) = v {
                    *q.get_mut(along)? = v;
                }
            }
            use_at_mut(&mut out, (f, l, p))?.pcurve = straight(now, a, b);
        }
    }
    chain::finish(rec, out, &[], &made, made_as)
}

/// Puts face `f` into the solid's one shell.
fn put_in_shell(out: &mut r::Brep, face: u32, forward: bool) -> Option<()> {
    let Shell::Faces { faces, .. } = out.shells.first_mut()? else {
        return None;
    };
    faces.push(OrientedFace { face, forward });
    Some(())
}

/// The record with the straight edges `picks` chamfered, where every edge at
/// each of their vertices is picked, three convex ones between three planes: each face cut back
/// to the chamfers' lines, the chamfer planes run on until they meet in one point at each
/// vertex. `None` for any other.
#[allow(clippy::too_many_lines)]
fn bevels(input: &Input<'_>, picks: &[Pick]) -> Option<Rounded> {
    struct Cut {
        edge: u32,
        vertices: [u32; 2],
        faces: [u32; 2],
        /// The material's boundary runs along the edge on side 0.
        along: bool,
        bevel: Bevel,
        size: RimSize,
    }
    let rec = input.rec;
    let tolerance = rec.tolerance;
    let tol = x::made_tolerance(tolerance);
    let mut cuts: Vec<Cut> = Vec::with_capacity(picks.len());
    let mut cut_of: BTreeMap<u32, usize> = BTreeMap::new();
    for pick in picks {
        let (e, RimSize::Chamfer(size)) = (pick.edge, pick.size) else {
            return None;
        };
        if !is_line(rec, e) || cut_of.insert(e, cuts.len()).is_some() {
            return None;
        }
        let vertices = rec.edges.get(e as usize)?.vertices;
        let &[u0, u1] = input.uses.get(e as usize)?.as_slice() else {
            return None;
        };
        let [u0, u1] = led([u0, u1], |u| u.face, pick.first)?;
        let side = |u: super::Use| -> Option<Side<'_>> {
            let (plane, outward) = input.plane(u.face)?;
            Some(Side {
                plane,
                outward,
                forward: u.forward,
            })
        };
        let sides = [side(u0)?, side(u1)?];
        let [a0, a1] = sides.map(|s| s.forward == s.outward);
        if u0.face == u1.face || a0 == a1 {
            return None;
        }
        cuts.push(Cut {
            edge: e,
            vertices,
            faces: [u0.face, u1.face],
            along: a0,
            bevel: Bevel::new(
                input.point(vertices[0])?,
                input.point(vertices[1])?,
                sides,
                size,
            )?,
            size: pick.size,
        });
    }
    let largest = cuts
        .iter()
        .fold(0.0, |m: f64, c| m.max(c.bevel.largest_setback()));
    let margin = x::margin(largest, tolerance);
    let mut out = rec.clone();
    // each vertex's point on each of its faces, and where its three chamfers meet
    let mut on_face: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    let mut apex: BTreeMap<u32, u32> = BTreeMap::new();
    let mut around: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let new_vertex = |out: &mut r::Brep, point: x::V3| -> Option<u32> {
        let i = idx(out.vertices.len())?;
        out.vertices.push(Vertex {
            point,
            tolerance: tol,
        });
        Some(i)
    };
    for v in cuts.iter().flat_map(|c| c.vertices).collect::<Vec<_>>() {
        if apex.contains_key(&v) {
            continue;
        }
        let here: Vec<&Cut> = input
            .at_vertex
            .get(v as usize)?
            .iter()
            .map(|e| cut_of.get(e).and_then(|i| cuts.get(*i)))
            .collect::<Option<_>>()?;
        let [a, b, c] = here.as_slice() else {
            return None;
        };
        let p = input.point(v)?;
        let plane = |c: &Cut| (x::rim::stepped(p, c.bevel.steps[0]), c.bevel.normal);
        let top = planes_meet([plane(a), plane(b), plane(c)])?;
        let mut faces: Vec<u32> = here.iter().flat_map(|c| c.faces).collect();
        faces.sort_unstable();
        faces.dedup();
        if faces.len() != 3 {
            return None;
        }
        apex.insert(v, new_vertex(&mut out, top)?);
        for &f in &faces {
            let (surface, outward) = input.plane(f)?;
            let normal = x::outward_normal(surface, outward)?;
            let two: Vec<&&Cut> = here.iter().filter(|c| c.faces.contains(&f)).collect();
            let third = here.iter().find(|c| !c.faces.contains(&f))?;
            let [i, j] = two.as_slice() else {
                return None;
            };
            let q = planes_meet([(p, normal), plane(i), plane(j)])?;
            // the point stays on the face and the meeting point under it
            let (at, m) = plane(third);
            if !x::rim::under(q, at, m, margin) || !x::rim::under(top, p, normal, margin) {
                return None;
            }
            on_face.insert((v, f), new_vertex(&mut out, q)?);
        }
        around.insert(v, faces);
    }
    // nothing else of the body in a chamfer's reach
    let hulls: Vec<Vec<x::V3>> = cuts
        .iter()
        .map(|c| {
            let ends = [input.point(c.vertices[0])?, input.point(c.vertices[1])?];
            Some(
                ends.iter()
                    .flat_map(|p| {
                        let [a, b] = c.bevel.steps;
                        [*p, x::rim::stepped(*p, a), x::rim::stepped(*p, b)]
                    })
                    .collect(),
            )
        })
        .collect::<Option<_>>()?;
    let boxes: Vec<x::Bounds> = hulls.iter().map(|h| x::bounds(h)).collect::<Option<_>>()?;
    let face_boxes: Vec<Option<x::Bounds>> =
        (0..rec.faces.len()).map(|f| input.face_box(f)).collect();
    for (i, (c, (hull, reach))) in cuts.iter().zip(hulls.iter().zip(&boxes)).enumerate() {
        let own = |f: u32| {
            c.vertices
                .iter()
                .any(|v| around.get(v).is_some_and(|l| l.contains(&f)))
        };
        for (f, fb) in face_boxes.iter().enumerate() {
            let f = idx(f)?;
            let clear = own(f)
                || fb.as_ref().is_some_and(|fb| !x::overlap(reach, fb, margin))
                || input
                    .plane(f)
                    .is_some_and(|(plane, _)| x::plane_clear_of(plane, hull, margin));
            if !clear {
                return None;
            }
        }
        for (d, other) in cuts.iter().zip(&boxes).skip(i + 1) {
            let meet = c.vertices.iter().any(|v| d.vertices.contains(v));
            if !meet && x::overlap(reach, other, margin) {
                return None;
            }
        }
    }

    let line = |out: &mut r::Brep, [s, t]: [u32; 2]| -> Option<u32> {
        let ends = [
            out.vertices.get(s as usize)?.point,
            out.vertices.get(t as usize)?.point,
        ];
        let i = idx(out.edges.len())?;
        out.edges.push(Edge {
            curve: r::Curve::Line {
                start: ends[0],
                end: ends[1],
            },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [s, t],
            tolerance: tol,
            uses: Vec::new(),
        });
        Some(i)
    };
    // the ridge from each vertex's point on a face to its meeting point
    let mut ridge: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for (&(v, f), &q) in &on_face {
        ridge.insert((v, f), line(&mut out, [q, *apex.get(&v)?])?);
    }
    let mut new_edge: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    let mut made = Vec::with_capacity(cuts.len());
    let mut made_as = Vec::with_capacity(cuts.len());
    for c in &cuts {
        let [v0, v1] = c.vertices;
        let [fa, fb] = c.faces;
        let (p0, p1) = (input.point(v0)?, input.point(v1)?);
        let mut contact = [0u32; 2];
        for (e, f) in contact.iter_mut().zip(c.faces) {
            let ends = [*on_face.get(&(v0, f))?, *on_face.get(&(v1, f))?];
            let [a, b] = ends.map(|v| out.vertices.get(v as usize).map(|v| v.point));
            // it still runs the edge's way
            if !x::rim::runs_on(a?, b?, p0, p1, margin) {
                return None;
            }
            *e = line(&mut out, ends)?;
            new_edge.insert((c.edge, f), *e);
        }
        let tops = [*apex.get(&v0)?, *apex.get(&v1)?]
            .map(|v| out.vertices.get(v as usize).map(|v| v.point));
        if !x::rim::runs_on(tops[0]?, tops[1]?, p0, p1, margin) {
            return None;
        }
        // against side 0's face along its line, over the far meeting point, back along side 1's
        let forward = !c.along;
        let [s, t] = if forward { [v0, v1] } else { [v1, v0] };
        let walk = [
            (contact[0], forward),
            (*ridge.get(&(t, fa))?, true),
            (*ridge.get(&(t, fb))?, false),
            (contact[1], !forward),
            (*ridge.get(&(s, fb))?, true),
            (*ridge.get(&(s, fa))?, false),
        ];
        let at = x::rim::stepped(p0, c.bevel.steps[0]);
        let plane = c.bevel.plane(at, x::rim::between(p0, p1))?;
        let mut domain = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        let mut uses = Vec::with_capacity(walk.len());
        for (e, forward) in walk {
            let edge = out.edges.get(e as usize)?;
            let curve = solidcore_convert::curve(&edge.curve).ok()?;
            let (pcurve, points) = x::plane_pcurve(&plane, &curve, None, edge.interval)?;
            domain = x::grown(domain, &points);
            uses.push(OrientedEdge {
                edge: e,
                forward,
                pcurve: record_curve2(pcurve),
            });
        }
        let fi = idx(out.faces.len())?;
        out.faces.push(Face {
            surface: record_surface(plane).ok()?,
            nurbs: None,
            domain,
            loops: vec![Loop::Edges { edges: uses }],
        });
        put_in_shell(&mut out, fi, true)?;
        made.push(fi);
        made_as.push(Made::Blend {
            supports: c.faces,
            size: c.size,
            wedge: c.bevel.wedge,
            centre: x::rim::stepped(x::rim::middle(p0, p1), c.bevel.ball),
            arc: false,
            uv: [None; 2],
        });
    }
    // the plane faces cut back: their picked edges' uses on the new lines, their pcurves anew
    let changed: Vec<bool> = (0..out.edges.len()).map(|e| e >= rec.edges.len()).collect();
    let mut faces: Vec<u32> = cuts.iter().flat_map(|c| c.faces).collect();
    faces.sort_unstable();
    faces.dedup();
    for f in faces {
        let mut face = out.faces.get(f as usize)?.clone();
        for l in &mut face.loops {
            if let Loop::Edges { edges } = l {
                for u in edges {
                    if cut_of.contains_key(&u.edge) {
                        u.edge = *new_edge.get(&(u.edge, f))?;
                    }
                }
            }
        }
        let (plane, _) = input.plane(f)?;
        super::replane(
            &mut face,
            plane,
            &out.edges,
            &out.vertices,
            &changed,
            tolerance,
        )?;
        *out.faces.get_mut(f as usize)? = face;
    }
    chain::finish(rec, out, &[], &made, made_as)
}

/// Each source of `list` as its place there.
fn inverse(list: &[Option<u32>]) -> BTreeMap<u32, u32> {
    list.iter()
        .enumerate()
        .filter_map(|(i, s)| Some(((*s)?, idx(i)?)))
        .collect()
}

/// `b` (built on `a`'s record) as built on `a`'s input.
fn then(a: &Rounded, b: Rounded) -> Option<Rounded> {
    let through = |list: &[Option<u32>], from: &[Option<u32>]| -> Vec<Option<u32>> {
        list.iter()
            .map(|s| s.and_then(|s| from.get(s as usize).copied().flatten()))
            .collect()
    };
    let faces = inverse(&b.faces);
    let mut made: Vec<u32> = a
        .made
        .iter()
        .map(|f| faces.get(f).copied())
        .collect::<Option<_>>()?;
    made.extend(&b.made);
    let of_input = |f: u32| a.faces.get(f as usize).copied().flatten();
    let mut made_as = a.made_as.clone();
    for m in b.made_as {
        let mut m = m;
        match &mut m {
            Made::Round { supports, .. } | Made::Blend { supports, .. } => {
                for s in supports {
                    *s = of_input(*s)?;
                }
            }
            Made::Corner { .. } => {}
        }
        made_as.push(m);
    }
    // the uses `a` leaves to the kernel, where `b`'s record has them
    let mut bare = b.bare;
    for &(f, l, p) in &a.bare {
        let edge = use_at(&a.record, (f, l as usize, p as usize))?.edge;
        let nf = *faces.get(&f)?;
        for (li, l) in b.record.faces.get(nf as usize)?.loops.iter().enumerate() {
            if let Loop::Edges { edges } = l {
                for (p, u) in edges.iter().enumerate() {
                    if b.edges.get(u.edge as usize) == Some(&Some(edge)) {
                        bare.push((nf, idx(li)?, idx(p)?));
                    }
                }
            }
        }
    }
    bare.sort_unstable();
    bare.dedup();
    Some(Rounded {
        faces: through(&b.faces, &a.faces),
        edges: through(&b.edges, &a.edges),
        vertices: through(&b.vertices, &a.vertices),
        record: b.record,
        made,
        made_as,
        bare,
    })
}

/// The picks `rest` that are not rims, as the closed forms take them: each chain with an arc on
/// its own, then every straight edge with no arc on its chain together.
fn groups(rec: &r::Brep, rest: &[Pick]) -> Option<Vec<Vec<Pick>>> {
    let mut at: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (i, pick) in rest.iter().enumerate() {
        for v in rec.edges.get(pick.edge as usize)?.vertices {
            at.entry(v).or_default().push(i);
        }
    }
    let mut seen = vec![false; rest.len()];
    let (mut lines, mut chains) = (Vec::new(), Vec::new());
    for first in 0..rest.len() {
        if *seen.get(first)? {
            continue;
        }
        let mut group = vec![first];
        *seen.get_mut(first)? = true;
        let mut next = 0;
        while let Some(&i) = group.get(next) {
            next += 1;
            for v in rec.edges.get(rest.get(i)?.edge as usize)?.vertices {
                for &j in at.get(&v)? {
                    if !std::mem::replace(seen.get_mut(j)?, true) {
                        group.push(j);
                    }
                }
            }
        }
        let group: Vec<Pick> = group
            .iter()
            .map(|i| rest.get(*i).copied())
            .collect::<Option<_>>()?;
        if group.iter().all(|p| is_line(rec, p.edge)) {
            lines.extend(group);
        } else {
            chains.push(group);
        }
    }
    if !lines.is_empty() {
        chains.push(lines);
    }
    Some(chains)
}

/// The centre and radius of an edge that is one whole circle.
fn rim_circle(input: &Input<'_>, e: u32) -> Option<(x::V3, f64)> {
    match input.curves.get(e as usize)?.as_ref()? {
        k::Curve::Circle { frame, radius } if closed(input.rec, e)? => {
            Some((frame.origin, *radius))
        }
        _ => None,
    }
}

/// Points whose hull holds an edge.
fn edge_points(input: &Input<'_>, e: u32) -> Option<Vec<x::V3>> {
    let edge = input.rec.edges.get(e as usize)?;
    let curve = input.curves.get(e as usize)?.as_ref()?;
    x::curve_points(curve, input.forms.get(e as usize)?.as_ref(), edge.interval)
}

/// The contacts of the chamfer of the straight edge `pick` on its two plane faces, `most` the
/// largest setback of the call.
fn lines(input: &Input<'_>, pick: Pick, most: f64) -> Option<[(u32, OnPlane); 2]> {
    let RimSize::Chamfer(size) = pick.size else {
        return None;
    };
    let e = pick.edge;
    let vertices = input.rec.edges.get(e as usize)?.vertices;
    let [p, q] = [input.point(vertices[0])?, input.point(vertices[1])?];
    let &[u0, u1] = input.uses.get(e as usize)?.as_slice() else {
        return None;
    };
    let uses = led([u0, u1], |u| u.face, pick.first)?;
    let side = |u: super::Use| -> Option<Side<'_>> {
        let (plane, outward) = input.plane(u.face)?;
        Some(Side {
            plane,
            outward,
            forward: u.forward,
        })
    };
    let bevel = Bevel::new(p, q, [side(uses[0])?, side(uses[1])?], size)?;
    // what the corner with the next edge of the face takes at `v`, the edge running `into` there
    let cut = |f: u32, v: u32, p: x::V3, into: x::V3| -> Option<f64> {
        let mut others = input
            .at_vertex
            .get(v as usize)?
            .iter()
            .copied()
            .filter(|o| *o != e && input.faces_of(*o).is_some_and(|l| l.contains(&f)));
        let (Some(o), None) = (others.next(), others.next()) else {
            return None;
        };
        let points = edge_points(input, o)?;
        let next = if near(*points.first()?, p, input.rec.tolerance) {
            points.get(1)?
        } else {
            points.iter().rev().nth(1)?
        };
        Some(mitred(into, x::rim::between(p, *next), most))
    };
    let on = |n: usize| -> Option<(u32, OnPlane)> {
        let f = uses.get(n)?.face;
        Some((
            f,
            OnPlane::Line {
                ends: [p, q],
                step: *bevel.steps.get(n)?,
                cut: [
                    cut(f, vertices[0], p, x::rim::between(p, q))?,
                    cut(f, vertices[1], q, x::rim::between(q, p))?,
                ],
            },
        ))
    };
    Some([on(0)?, on(1)?])
}

/// A blend's edge, its contact on a plane face, and how far that is from the edge.
type Contact = (u32, OnPlane, f64);

/// A plane face's contacts, and the rims among them (each a rim and its side).
type Contacts = (Vec<Contact>, Vec<(usize, usize)>);

/// Whether the sessions may name a size when they refuse the chamfers of the rims `ones` and of the
/// other picks `open` for strips that overlap, `most` the largest setback of the call. They look at
/// every pair on one face, overlapping or not (`creation_bands_meet`), and find one
///
/// - by a ball, for two chamfers that each have one offset for both faces ([`one_offset`]). It is
///   sought at 32 places along the edge, so what it names, or that it names none, depends on
///   where those fall;
/// - in closed form, for two edges between planes, unless an arc beside a cylinder or a cone is
///   picked at an end of one of them.
///
/// `true` too for a pick that is not told to be one or the other, `None` where it cannot be read.
fn may_be_sized(input: &Input<'_>, ones: &[One], open: &[Pick], most: f64) -> Option<bool> {
    if ones.iter().any(|o| one_offset(o.rim.setbacks())) {
        return Some(true);
    }
    let mut at_arcs: BTreeSet<u32> = BTreeSet::new();
    let mut straight = Vec::new();
    for &pick in open {
        let RimSize::Chamfer(size) = pick.size else {
            return Some(true);
        };
        let vertices = input.rec.edges.get(pick.edge as usize)?.vertices;
        let faces = input.faces_of(pick.edge)?;
        let line = is_line(input.rec, pick.edge);
        let planes = faces.map(|f| input.plane(f).is_some());
        let [mut cylinder, mut cone] = [false; 2];
        for f in faces {
            match input.rec.faces.get(f as usize)?.surface {
                r::Surface::Cylinder { .. }
                | r::Surface::Cone {
                    half_angle: 0.0, ..
                } => cylinder = true,
                r::Surface::Cone { .. } => cone = true,
                _ => {}
            }
        }
        let circle = matches!(
            input.curves.get(pick.edge as usize)?,
            Some(k::Curve::Circle { .. })
        );
        let setbacks = match size {
            ChamferSize::Distances(setbacks) => setbacks,
            _ if line => {
                let [(_, a), (_, b)] = lines(input, pick, most)?;
                let (OnPlane::Line { step: a, .. }, OnPlane::Line { step: b, .. }) = (a, b) else {
                    return None;
                };
                [x::rim::length(a), x::rim::length(b)]
            }
            // (a plane cuts a cylinder in a circle only square to it)
            _ if circle && cylinder => square_setbacks(size)?,
            _ => return Some(true),
        };
        if one_offset(setbacks) {
            return Some(true);
        }
        match (line, planes) {
            (true, [true, true]) => straight.push((faces, vertices)),
            (false, [true, false] | [false, true]) if cylinder || cone => at_arcs.extend(vertices),
            _ => return Some(true),
        }
    }
    // the faces of the straight edges with no arc at an end: two on one face may be sized
    let mut seen = BTreeSet::new();
    let sized = straight
        .iter()
        .filter(|(_, ends)| !ends.iter().any(|v| at_arcs.contains(v)))
        .any(|(faces, _)| faces.iter().any(|f| !seen.insert(*f)));
    Some(sized)
}

/// Whether the fillet sessions are sure to refuse the chamfers `picks`, naming no size, because a
/// chamfer's contact runs inside the strip another takes off a plane face, that of a hole's whole
/// rim: `None` where that is not proved (then nothing is said).
///
/// Every pass of the sessions over these picks, whatever it does before and however often it is
/// tried, runs the band check over all pairs before it builds a face, and refuses on the first
/// overlap ([`Rim::holds`]: one the check is sure to see). A pass leaves a chamfer out only for
/// bands that cross past a free end of an edge: here each open pick meets another at both ends, and
/// a rim has none. Where the refusal may name a size ([`may_be_sized`]) it is the sessions' to give;
/// two rounds of one radius always may.
#[allow(clippy::too_many_lines)]
fn no_room(input: &Input<'_>, picks: &[Pick]) -> Option<()> {
    if !picks.iter().all(|p| matches!(p.size, RimSize::Chamfer(_))) {
        return None;
    }
    let rec = input.rec;
    let places = places(rec)?;
    let mut ones: Vec<One> = Vec::new();
    let mut open: Vec<Pick> = Vec::new();
    let mut ends: BTreeMap<u32, usize> = BTreeMap::new();
    let mut tolerance = rec.tolerance;
    for &pick in picks {
        let edge = rec.edges.get(pick.edge as usize)?;
        tolerance = tolerance.max(edge.tolerance);
        if closed(rec, pick.edge)? {
            ones.push(one(input, &places, pick)?);
        } else {
            open.push(pick);
            for v in edge.vertices {
                *ends.entry(v).or_default() += 1;
            }
        }
    }
    let slack = touching(rec.tolerance);
    if ends.values().any(|n| *n < 2) {
        return None;
    }
    ones.sort_by_key(|o| o.edge);
    let reach = |p: &Pick| match p.size {
        RimSize::Round(r) | RimSize::Curvature(r) => r,
        RimSize::Chamfer(size) => size.right_wedge_reach(),
    };
    let most = ones
        .iter()
        .map(|o| o.rim.largest_setback())
        .chain(open.iter().map(reach))
        .fold(0.0, f64::max);
    if may_be_sized(input, &ones, &open, most)? {
        return None;
    }
    // (the check's own tolerance is a quarter of the edges', all of it in a looser try)
    let depth = sure_depth(most, tolerance);

    let mut on_face: BTreeMap<u32, Contacts> = BTreeMap::new();
    for (i, o) in ones.iter().enumerate() {
        for (s, &f) in o.faces.iter().enumerate() {
            if input.plane(f).is_some() {
                let (contacts, rims) = on_face.entry(f).or_default();
                let setback = o.rim.setbacks().get(s).copied()?;
                contacts.push((o.edge, o.rim.on_plane(s)?, setback));
                rims.push((i, s));
            }
        }
    }
    for &pick in &open {
        if !is_line(rec, pick.edge) {
            continue;
        }
        for (f, line) in lines(input, pick, most).into_iter().flatten() {
            let OnPlane::Line { step, .. } = line else {
                continue;
            };
            let setback = x::rim::length(step);
            on_face
                .entry(f)
                .or_default()
                .0
                .push((pick.edge, line, setback));
        }
    }
    for (&f, (contacts, rims)) in &on_face {
        let loops = &rec.faces.get(f as usize)?.loops;
        for &(i, s) in rims {
            let o = ones.get(i)?;
            let own = o.rim.setbacks().get(s).copied()?;
            for &(edge, contact, setback) in contacts {
                if edge == o.edge {
                    continue;
                }
                let Some(land) = o.rim.land(&contact) else {
                    continue;
                };
                if !overlaps(land, [own, setback], depth) {
                    continue;
                }
                let Some(held) = o.rim.holds(s, &contact, depth, slack) else {
                    continue;
                };
                // nothing else of the face's boundary there
                let proved = loops.iter().all(|l| {
                    let Loop::Edges { edges } = l else {
                        return false;
                    };
                    edges
                        .iter()
                        .filter(|u| u.edge != edge && u.edge != o.edge)
                        .all(|u| match rim_circle(input, u.edge) {
                            Some((centre, radius)) => held.off_circle(centre, radius, slack),
                            None => edge_points(input, u.edge)
                                .is_some_and(|points| held.off_box(&points, slack)),
                        })
                });
                if proved {
                    return Some(());
                }
            }
        }
    }
    None
}

/// The most chains built one after another on the record; more go to the sessions.
const MOST_CHAINS: usize = 16;

/// The sizes `each` of the blends `kind`, `None` for a kind that is not built here.
pub(in crate::blend) fn sizes(kind: Blend, each: &[f64]) -> Option<Vec<RimSize>> {
    each.iter()
        .map(|&s| {
            Some(match kind {
                Blend::Chamfer => RimSize::Chamfer(ChamferSize::Distances([s; 2])),
                Blend::Round => RimSize::Round(s),
                Blend::Curvature => RimSize::Curvature(s),
                Blend::Chord => return None,
            })
        })
        .collect()
}

/// The record with the edges `picked` (record indices) blended with `sizes` (one each), chamfers
/// or constant rounds, a chamfer's first size along its face of `first` (record indices, one
/// each, or none: either). `None` where one is not covered (beside a curvature-continuous round,
/// every pick that is no rim), and where no pick is a whole rim, but for the chamfers of a chain
/// with an arc.
#[allow(clippy::too_many_lines)]
pub(super) fn blend(
    k: &Kernel,
    rec: &r::Brep,
    picked: &[u32],
    sizes: &[RimSize],
    first: &[u32],
) -> Option<Rounded> {
    if picked.len() != sizes.len() || !(first.is_empty() || first.len() == picked.len()) {
        return None;
    }
    let input = read(rec).or_else(|| left(&"not one solid"))?;
    let (mut whole, mut rest): (Vec<Pick>, Vec<Pick>) = (Vec::new(), Vec::new());
    for pick in picks(picked, sizes, first) {
        if closed(rec, pick.edge)? {
            whole.push(pick);
        } else {
            rest.push(pick);
        }
    }
    let mut once: Vec<u32> = whole.iter().map(|p| p.edge).collect();
    once.sort_unstable();
    once.dedup();
    if once.len() != whole.len() {
        return None;
    }
    let groups = groups(rec, &rest)?;
    if groups.len() > MOST_CHAINS {
        return left(&"too many chains");
    }
    if whole.is_empty() {
        let arc_chamfer = groups.first().is_some_and(|g| {
            g.iter().any(|p| !is_line(rec, p.edge))
                && g.iter().all(|p| matches!(p.size, RimSize::Chamfer(_)))
        });
        if !arc_chamfer {
            return left(&"no whole rim");
        }
    }
    let mut touches = Vec::new();
    let mut made = run_some("ops.exact_rims.rims", || rims(&input, &whole, &mut touches))?;
    for group in groups {
        let (place, faces) = (inverse(&made.edges), inverse(&made.faces));
        let group: Vec<Pick> = group
            .iter()
            .map(|p| {
                Some(Pick {
                    edge: *place.get(&p.edge)?,
                    size: p.size,
                    first: match p.first {
                        Some(f) => Some(*faces.get(&f)?),
                        None => None,
                    },
                })
            })
            .collect::<Option<_>>()?;
        let at: Vec<u32> = group.iter().map(|p| p.edge).collect();
        let size = group.first()?.size;
        let one_size = group.iter().all(|p| p.size == size);
        let lines = at.iter().all(|e| is_line(&made.record, *e));
        let next = match (size, lines) {
            (RimSize::Round(_), true) => {
                let radii: Vec<f64> = group
                    .iter()
                    .map(|p| match p.size {
                        RimSize::Round(r) => Some(r),
                        _ => None,
                    })
                    .collect::<Option<_>>()?;
                run_some("ops.exact_rims.rounds", || {
                    super::round(k, &made.record, &at, &radii)
                })?
            }
            (RimSize::Chamfer(_), true) => run_some("ops.exact_rims.bevels", || {
                bevels(&read(&made.record)?, &group)
            })?,
            (_, false) if one_size => {
                let first: Vec<Option<u32>> = group.iter().map(|p| p.first).collect();
                let mut here = Vec::new();
                let next = run_some("ops.exact_rims.chain", || {
                    chain::round_chain(
                        &read(&made.record)?,
                        &at,
                        size,
                        &first,
                        &made.made,
                        &mut here,
                    )
                })?;
                for t in here {
                    let face = made.faces.get(t.face as usize).copied().flatten()?;
                    touches.push(Touch { face, at: t.at });
                }
                next
            }
            _ => return left(&"a chain of several sizes, or curvature-continuous"),
        };
        made = then(&made, next)?;
    }
    if !touches.is_empty() {
        let split = run_some("ops.exact_rims.touches", || {
            touch::split(k, &made, &touches)
        })?;
        made = then(&made, split)?;
    }
    Some(made)
}

fn picks(picked: &[u32], sizes: &[RimSize], first: &[u32]) -> Vec<Pick> {
    let each = picked.iter().zip(sizes).enumerate();
    each.map(|(i, (&edge, &size))| Pick {
        edge,
        size,
        first: first.get(i).copied(),
    })
    .collect()
}

/// Whether the sessions are sure to refuse the blends [`blend`] was asked and did not build
/// ([`no_room`]).
fn refused(rec: &r::Brep, picked: &[u32], sizes: &[RimSize], first: &[u32]) -> Option<()> {
    no_room(&read(rec)?, &picks(picked, sizes, first))
}

/// Whether [`blend`] is sure not to cover `picked`, asked of the kernel's body before it is copied
/// and recorded, and [`no_room`] sure to say nothing: one of them a rim whose blend runs past the
/// far end of the cone or cylinder beside it ([`past_its_seam`]), and no two of them on one face
/// that is neither, the only faces [`no_room`] finds an overlap on.
fn past_a_seam(b: &Brep, picked: &[EdgeId], sizes: &[RimSize]) -> solidcore::Result<bool> {
    let mut others: Vec<FaceId> = Vec::new();
    let mut past = false;
    for (&e, &size) in picked.iter().zip(sizes) {
        for f in edge::faces(b, e, None)? {
            let turned =
                face::p2::surface(b, f)?.is_some_and(|s| matches!(s.kind(), SurfaceKind::Cone(_)));
            if !turned {
                if others.contains(&f) {
                    return Ok(false);
                }
                others.push(f);
            }
        }
        past = past || past_its_seam(b, e, size)?;
    }
    Ok(past)
}

/// Whether the blend `size` of the rim `e` reaches further along a cone or cylinder beside it than
/// that face's seam does: its band then covers the seam's far end, where the face's other boundary
/// is, and [`clear_on_net`] finds the two in each other's way ([`runs_past`]); `false` too where
/// that cannot be read.
fn past_its_seam(b: &Brep, e: EdgeId, size: RimSize) -> solidcore::Result<bool> {
    let (Some(v), Some(end)) = edge::start_end_vertices(b, e)? else {
        return Ok(false);
    };
    let Some(CurveKind::Ellipse(rim)) = edge::curve(b, e)?.map(Curve::kind) else {
        return Ok(false);
    };
    if v != end {
        return Ok(false);
    }
    let p = vertex::point(b, v)?;
    // into each face from the rim (to its far end for a cone), and whether it is a plane
    let mut into = Vec::new();
    for f in edge::faces(b, e, None)? {
        match face::p2::surface(b, f)?.map(Surface::kind) {
            Some(SurfaceKind::Plane(_)) => into.push((p - rim.position().origin(), true)),
            Some(SurfaceKind::Cone(_)) => {
                let mut seams = Vec::new();
                for x in vertex::edges(b, v, None)? {
                    if x != e && edge::faces(b, x, None)? == [f] {
                        seams.push(x);
                    }
                }
                let &[seam] = seams.as_slice() else {
                    return Ok(false);
                };
                let line =
                    edge::curve(b, seam)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
                let (Some(s), Some(t)) = edge::start_end_vertices(b, seam)? else {
                    return Ok(false);
                };
                if !line || s == t {
                    return Ok(false);
                }
                into.push((vertex::point(b, if s == v { t } else { s })? - p, false));
            }
            _ => return Ok(false),
        }
    }
    let &[i, j] = into.as_slice() else {
        return Ok(false);
    };
    Ok(runs_past([i, j], size))
}

/// What [`blend_on`] makes of its picks.
pub(in crate::blend) enum Tried {
    /// The body, and the faces the blends made.
    Built(Box<(Brep, Vec<FaceId>)>),
    /// Two of the chamfers' strips overlap, which the sessions refuse naming no size.
    NoRoom,
    /// Not covered.
    Left,
}

/// Whether [`blend`] may cover `picked`, asked of the kernel's body before it is copied and
/// recorded: at least one whole rim, each between faces held as planes, cylinders or cones, or
/// chamfers that may be a chain round a plane, not of lines alone. Only a sieve.
fn may_be_rims(b: &Brep, picked: &[EdgeId], sizes: &[RimSize]) -> solidcore::Result<bool> {
    let (mut any, mut arc, mut on_planes) = (false, false, true);
    for &e in picked {
        let (start, end) = edge::start_end_vertices(b, e)?;
        if start.is_none() || start != end {
            arc =
                arc || !edge::curve(b, e)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
            let mut on_plane = false;
            for f in edge::faces(b, e, None)? {
                on_plane = on_plane || super::may_be_plane(b, f)?;
            }
            on_planes = on_planes && on_plane;
            continue;
        }
        any = true;
        for f in edge::faces(b, e, None)? {
            let held = face::p2::surface(b, f)?
                .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_) | SurfaceKind::Cone(_)));
            if !held {
                return Ok(false);
            }
        }
    }
    let chamfers = sizes.iter().all(|s| matches!(s, RimSize::Chamfer(_)));
    Ok(any || (chamfers && arc && on_planes))
}

/// [`blend`] on the kernel's body `b`, `picked` its edges with `sizes` (one each) and `first` the
/// faces their first sizes are along (one each, or none), put back into the kernel
/// as [`super::round_on`]'s rounds are, or whether the sessions are sure to refuse them; `b`
/// untouched.
///
/// # Errors
/// A cancellation, and the kernel's failures copying `b` or putting attributes on the result.
pub(in crate::blend) fn blend_on(
    k: &mut Kernel,
    b: &Brep,
    picked: &[EdgeId],
    sizes: &[RimSize],
    first: &[FaceId],
) -> solidcore::Result<Tried> {
    #[cfg(test)]
    if tests::LEFT_TO_THE_SESSIONS.with(std::cell::Cell::get) {
        return Ok(Tried::Left);
    }
    if !may_be_rims(b, picked, sizes)? || past_a_seam(b, picked, sizes)? {
        let _: Option<()> = left(&"no rims of this kind, or one past its seam's end");
        return Ok(Tried::Left);
    }
    let Some((copy, rec, order, at)) = record_of(k, b, picked)? else {
        let _: Option<()> = left(&"no record");
        return Ok(Tried::Left);
    };
    k.check_cancelled("blend rims")?;
    // (the copy lists its faces as `b` does, as its edges: [`super::record_of`])
    let first: Option<Vec<u32>> = first
        .iter()
        .map(|f| {
            let place = b.face_list().iter().position(|x| x == f)?;
            let copied = copy.face_list().get(place)?;
            order.faces.iter().position(|x| x == copied).and_then(idx)
        })
        .collect();
    let Some(first) = first else {
        return Ok(Tried::Left);
    };
    let Some(made) = blend(k, &rec, &at, sizes, &first) else {
        return Ok(match refused(&rec, &at, sizes, &first) {
            Some(()) => Tried::NoRoom,
            None => Tried::Left,
        });
    };
    Ok(match on_kernel(k, &copy, &order, &made)? {
        Some(built) => Tried::Built(Box::new(built)),
        None => Tried::Left,
    })
}

#[cfg(test)]
thread_local! {
    /// How many blends of this thread came out in closed form, checked and taken.
    pub(in crate::blend) static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // a test measures the blends by hand
mod tests;

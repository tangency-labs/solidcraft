//! Which face of an edge a chamfer's first size is along: the outward normals of the edge's
//! two faces at its middle, as how far each leans along a direction, for an application that
//! chooses the face (a chamfer whose first distance is along the face facing up most).
//!
//! Not upstream (solidcore's). The normals are the faces' surfaces' at the binormal points of
//! the edge's blend edge use and its radial mate at the middle of the edge's interval, signed
//! by the face's outer face use (its side facing the body's outside). Evaluated, not
//! certified: the leans are for a preference between the two faces, not a decision at a
//! tolerance.
//!
//! [`wedge_at_middle`] is the angle between those two normals, evaluated the same way.
//!
//! [`sides_kept_along_chains`] keeps that choice on one side along a tangent chain of edges, so
//! a chamfer's sizes never change sides where one of its edges runs on into the next.
//!
//! [`widest_wedge_bound`] is enclosed, not evaluated: an upper bound on the wedge between an
//! edge's faces anywhere along it, by interval enclosures of the faces' normals along their
//! trim curves, branch and bound over the edge's parameter. No recursion: the pieces are a
//! list, at most [`MAX_WEDGE_PIECES`]. [`narrowest_wedge_station`] runs the same search for
//! the least wedge and gives the parameter where it was proved, for a chamfer measured where
//! its edge's wedge is narrowest (#25530).

use crate::math::det;
use std::collections::{BinaryHeap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::blend::fillet_section::certificate::{
    curve_derivs_over, nurbs_partials_over_box_about, nurbs_partials_over_box_centred, NurbsCurve,
};
use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::{as_b_spline, Nurbs};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, SectionProof};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::evaluate_surface_normal;
use crate::query::edge_turn::turn_at;
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p2::outer_faceuse;
use crate::topology::{edge, EdgeId, EdgeuseId, FaceId, VertexId};
use crate::{Brep, Kernel, Result, SolidError, Vec3};

const OP: &str = "blend::chamfer_side::faces_along";

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// The face edge use `u` bounds and its outward unit normal at parameter `t` of its edge.
pub(crate) fn outward(k: &Kernel, b: &mut Brep, u: EdgeuseId, t: f64) -> Result<(FaceId, Vec3)> {
    let face = match eu1::faceuse(b, u)? {
        Some(fu) => b.faceuse(fu)?.face,
        None => None,
    }
    .ok_or_else(|| invalid("an edge use of the edge bounds no face"))?;
    let fu =
        outer_faceuse(b, face)?.ok_or_else(|| invalid("a face of the edge has no face use"))?;
    let at = evaluate_binormal(k, b, u, t, false, &BinormalOptions::default())?;
    let surface = b.face(face)?.surface.as_ref();
    // a flat face joined of pieces a line split keeps one piece's plane, which the face runs on
    // past the domain of: its normal is one all over
    let uv = match surface {
        Some(s) if matches!(s.kind(), SurfaceKind::Plane(_)) => {
            s.natural_uv_domain_with_nurb(k)?.clamp_point(at.uv)
        }
        _ => at.uv,
    };
    let normal = evaluate_surface_normal(k, surface, uv)?;
    let len = normal.length();
    if !(len > 0.0 && len.is_finite()) {
        return Err(invalid("a face's normal vanishes at the edge's middle"));
    }
    let sign = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    Ok((face, normal * (sign / len)))
}

/// The two faces of `e`, the face of its blend edge use first (a chamfer's support 1) and its
/// radial mate's second, each with how far its outward unit normal at the middle of the edge
/// leans along `dir` (the normal's dot with `dir`).
///
/// # Errors
/// [`SolidError::InvalidInput`] for a direction that is not finite, an edge without a blend
/// edge use or its mate (not between two faces), or a face whose normal vanishes there; the
/// evaluators' errors.
pub fn faces_along(k: &Kernel, b: &mut Brep, e: EdgeId, dir: Vec3) -> Result<[(FaceId, f64); 2]> {
    if !(dir.x.is_finite() && dir.y.is_finite() && dir.z.is_finite()) {
        return Err(invalid("the direction is finite"));
    }
    let u0 =
        edge::blend_edgeuse(k, b, e)?.ok_or_else(|| invalid("the edge has no blend edge use"))?;
    let u1 = eu1::radial(b, u0)?.ok_or_else(|| invalid("the edge lies on one face only"))?;
    let t = b.edge(e)?.interval.evaluate(0.5);
    let (f0, n0) = outward(k, b, u0, t)?;
    let (f1, n1) = outward(k, b, u1, t)?;
    Ok([(f0, n0.dot(dir)), (f1, n1.dot(dir))])
}

/// The wedge between the two faces of `e` at the middle of its interval: the angle, in radians
/// from 0 to pi, between their outward unit normals there (the normals [`faces_along`] leans,
/// at the binormal points of the edge's blend edge use and its radial mate). Evaluated, not
/// certified, as [`faces_along`]: for telling whether edges share a wedge, not for a decision
/// at a tolerance.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge without a blend edge use or its mate (not between
/// two faces), or a face whose normal vanishes there; the evaluators' errors.
pub fn wedge_at_middle(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<f64> {
    let t = b.edge(e)?.interval.evaluate(0.5);
    wedge_at(k, b, e, t)
}

/// [`wedge_at_middle`] at parameter `t` of the edge.
///
/// # Errors
/// As [`wedge_at_middle`].
pub(crate) fn wedge_at(k: &Kernel, b: &mut Brep, e: EdgeId, t: f64) -> Result<f64> {
    let u0 =
        edge::blend_edgeuse(k, b, e)?.ok_or_else(|| invalid("the edge has no blend edge use"))?;
    let u1 = eu1::radial(b, u0)?.ok_or_else(|| invalid("the edge lies on one face only"))?;
    let (_, n0) = outward(k, b, u0, t)?;
    let (_, n1) = outward(k, b, u1, t)?;
    Ok(det::acos(n0.dot(n1).clamp(-1.0, 1.0)))
}

/// How far (radians) one of a chamfer's edges may turn from running straight on into another at
/// a vertex they share for [`sides_kept_along_chains`] to take it as running on from it: 2
/// degrees, the angle within which SolidCraft's tangent chain runs an edge on into the next.
pub const SIDES_CHAIN_TURN: f64 = crate::math::PI / 90.0;

/// How far apart an edge's two leans must be for [`sides_kept_along_chains`] to let that edge
/// set its chain's side: far above the rounding of a unit normal, so that the face that leans
/// more is the same on every copy of the body.
pub const SIDES_LEAN_APART: f64 = 1e-9;

/// [`faces_along`] for a direction that was carried from one frame to another, whose last digits
/// are not the same in every frame: the leans along `dir` as a unit vector, and where they differ
/// by no more than [`SIDES_LEAN_APART`] both the first face's. Rounding then never says which face
/// leans more: a near tie takes the edge's first face, as an exact one does.
///
/// # Errors
/// As [`faces_along`]; [`SolidError::InvalidInput`] for a direction with no length.
pub fn faces_along_steady(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    dir: Vec3,
) -> Result<[(FaceId, f64); 2]> {
    // By its largest component first, so that no square overflows or vanishes.
    let largest = dir.x.abs().max(dir.y.abs()).max(dir.z.abs());
    if !(largest > 0.0 && largest.is_finite()) {
        return Err(invalid("the direction is finite and has a length"));
    }
    let scaled = Vec3::new(dir.x / largest, dir.y / largest, dir.z / largest);
    let [(f0, l0), (f1, l1)] = faces_along(k, b, e, scaled * (1.0 / scaled.length()))?;
    let apart = (l1 - l0).abs() > SIDES_LEAN_APART;
    Ok([(f0, l0), (f1, if apart { l1 } else { l0 })])
}

/// The face of each of `edges` a two-sided chamfer's first size is along, `leans` each edge's
/// two faces with how far each leans along the chooser's direction ([`faces_along`]), kept on
/// one side along every tangent chain the edges make.
///
/// Each edge on its own takes the face that leans more (the first where both lean alike). But
/// where an edge runs on into another (they share a vertex, one turns less than
/// [`SIDES_CHAIN_TURN`] from running straight on into the other there) and they share a face,
/// their chamfers are one chamfer, and its sizes cannot change sides at that vertex: the two
/// bevels would not meet there at any size. So along such a chain the side is set once, by its
/// first edge in `edges` whose leans differ by more than [`SIDES_LEAN_APART`] (its first edge
/// where none does), and carried on from edge to edge: an edge whose faces include the face the
/// previous one takes its first size on takes it on that face too, and one whose faces include
/// the face the previous one takes its second size on takes its first on its other face. A notch
/// cut through a rounded rim: its edge in the top face, on the round and down the side all share
/// the notch's wall, which keeps the second size all along, though on the side both faces are
/// vertical and lean alike (#24995).
///
/// # Errors
/// [`SolidError::InvalidInput`] for `leans` not one per edge; the topology's and the edge
/// directions' errors ([`crate::query::edge_turn::turn_at`]).
pub fn sides_kept_along_chains(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    leans: &[[(FaceId, f64); 2]],
) -> Result<Vec<FaceId>> {
    sides_kept_along_chains_tied(k, b, edges, leans).map(|(first, _)| first)
}

/// [`sides_kept_along_chains`], with whether each edge's face was set by a tie: no edge whose
/// leans differ by more than [`SIDES_LEAN_APART`] set it, through its tangent chain, so the
/// faces' order did (kept across the faces tied edges share, #25844).
///
/// # Errors
/// As [`sides_kept_along_chains`].
pub fn sides_kept_along_chains_tied(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    leans: &[[(FaceId, f64); 2]],
) -> Result<(Vec<FaceId>, Vec<bool>)> {
    if edges.len() != leans.len() {
        return Err(invalid("one pair of leaning faces per edge"));
    }
    let mut first: Vec<FaceId> = leans
        .iter()
        .map(|&[(f0, l0), (f1, l1)]| if l1 > l0 { f1 } else { f0 })
        .collect();
    let mut ends: Vec<[Option<VertexId>; 2]> = Vec::new();
    for &e in edges {
        ends.push([edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]);
    }
    let apart = |i: &usize| {
        leans
            .get(*i)
            .is_some_and(|&[(_, l0), (_, l1)]| (l1 - l0).abs() > SIDES_LEAN_APART)
    };
    let roots = (0..edges.len())
        .filter(apart)
        .chain((0..edges.len()).filter(|i| !apart(i)));
    let mut set = vec![false; edges.len()];
    let mut from_apart = vec![false; edges.len()];
    for root in roots {
        match set.get_mut(root) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        let rooted_apart = apart(&root);
        if let Some(slot) = from_apart.get_mut(root) {
            *slot = rooted_apart;
        }
        let mut queue = vec![root];
        let mut next = 0;
        while let Some(&i) = queue.get(next) {
            next += 1;
            let (Some(&e), Some(&[(f0, _), (f1, _)]), Some(&fi), Some(at)) =
                (edges.get(i), leans.get(i), first.get(i), ends.get(i))
            else {
                continue;
            };
            let second = if fi == f0 { f1 } else { f0 };
            for (j, (&g, other)) in edges.iter().zip(&ends).enumerate() {
                if j == i || set.get(j) != Some(&false) {
                    continue;
                }
                let Some(&[(g0, _), (g1, _)]) = leans.get(j) else {
                    continue;
                };
                let side = if g0 == fi || g1 == fi {
                    fi
                } else if g0 == second {
                    g1
                } else if g1 == second {
                    g0
                } else {
                    continue;
                };
                if !runs_on(k, b, e, g, at, other)? {
                    continue;
                }
                if let (Some(f), Some(s), Some(a)) =
                    (first.get_mut(j), set.get_mut(j), from_apart.get_mut(j))
                {
                    *f = side;
                    *s = true;
                    *a = rooted_apart;
                }
                queue.push(j);
            }
        }
    }
    // (#25844) Tied-lean edges not already placed by a leaning tangent chain keep a consistent
    // side across any face they share (for instance, the two vertical edges on either side of
    // an extruded lobe or box face, whose edgeuses otherwise orient the shared face oppositely).
    let mut tied_set = vec![false; edges.len()];
    for root in 0..edges.len() {
        if apart(&root) || from_apart.get(root) == Some(&true) || tied_set.get(root) != Some(&false)
        {
            continue;
        }
        if let Some(s) = tied_set.get_mut(root) {
            *s = true;
        }
        let mut queue = vec![root];
        let mut next = 0;
        while let Some(&i) = queue.get(next) {
            next += 1;
            let (Some(&[(f0, _), (f1, _)]), Some(&fi)) = (leans.get(i), first.get(i)) else {
                continue;
            };
            let second = if fi == f0 { f1 } else { f0 };
            for j in 0..edges.len() {
                if j == i
                    || apart(&j)
                    || from_apart.get(j) == Some(&true)
                    || tied_set.get(j) != Some(&false)
                {
                    continue;
                }
                let Some(&[(g0, _), (g1, _)]) = leans.get(j) else {
                    continue;
                };
                let side = if g0 == fi || g1 == fi {
                    fi
                } else if g0 == second {
                    g1
                } else if g1 == second {
                    g0
                } else {
                    continue;
                };
                if let (Some(f), Some(s)) = (first.get_mut(j), tied_set.get_mut(j)) {
                    *f = side;
                    *s = true;
                }
                queue.push(j);
            }
        }
    }
    let tied = from_apart.iter().map(|a| !a).collect();
    Ok((first, tied))
}

/// Whether edge `g` (ends `other`) runs on from edge `e` (ends `at`) at a vertex they share,
/// turning less than [`SIDES_CHAIN_TURN`] from straight on there.
fn runs_on(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    g: EdgeId,
    at: &[Option<VertexId>; 2],
    other: &[Option<VertexId>; 2],
) -> Result<bool> {
    for &v in at.iter().flatten() {
        if other.contains(&Some(v)) && turn_at(k, b, e, g, v)?.is_some_and(|t| t < SIDES_CHAIN_TURN)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// An upper bound on the widest wedge along an edge ([`widest_wedge_bound`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WedgeBound {
    /// The bound, radians.
    pub wedge: f64,
    /// The pieces of the edge's parameter enclosed when the bound was taken.
    pub pieces: usize,
}

/// The most pieces [`widest_wedge_bound`] splits an edge into. A piece's enclosure narrows in
/// proportion to its length, so a bound that has not met its gap by then is taken as it is:
/// still proved, only less tight.
pub const MAX_WEDGE_PIECES: usize = 1 << 12;

/// The B-spline a trim curve is (a line, a conic and the like are B-splines with a kind);
/// `None` for one that is not.
fn trim_b_spline(c: &Curve) -> Option<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Line(l) => Some(l.base()),
        CurveKind::Ellipse(e) => Some(e.base()),
        CurveKind::Hyperbola(h) => Some(h.base()),
        CurveKind::Parabola(p) => Some(p.base()),
        CurveKind::Hermite(_)
        | CurveKind::Projected(_)
        | CurveKind::Iso(_)
        | CurveKind::Offset(_)
        | CurveKind::Conic(_)
        | CurveKind::CrvInVolume(_)
        | CurveKind::CrvOnSurf(_)
        | CurveKind::TangentField(_)
        | CurveKind::Composite(_) => None,
    }
}

/// A piece `[a, z]` of an edge's parameter with the upper end `hi` of its normals' cosine,
/// ordered by `hi` (then by `a`) so the piece to halve next is the greatest.
#[derive(Debug, Clone, Copy)]
struct Piece {
    hi: f64,
    a: f64,
    z: f64,
}

impl PartialEq for Piece {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for Piece {}

impl PartialOrd for Piece {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Piece {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.hi
            .total_cmp(&other.hi)
            .then(other.a.total_cmp(&self.a))
    }
}

/// One face of an edge as [`widest_wedge_bound`] encloses it: its trim curve, its surface's
/// net, the range its uv is clamped to, the centre of the sphere its surface is (if it is
/// one) and the sign that turns its normal outward.
#[derive(PartialEq)]
struct Side {
    trim: NurbsCurve,
    net: Nurbs,
    u: Ivl,
    v: Ivl,
    centre: Option<Vec3>,
    sign: f64,
}

fn cross(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

fn dot(a: V3<Ivl>, b: V3<Ivl>) -> Ivl {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// `a` over the size of its component farthest from 0: that one is then exactly 1 or -1, and the
/// others no longer vary with the speed the curve through them runs at. The direction is `a`'s;
/// `a` itself where every component's enclosure holds 0.
fn by_its_largest(a: V3<Ivl>) -> V3<Ivl> {
    let (x, y, z) = (a.x.mig(), a.y.mig(), a.z.mig());
    let most = x.max(y).max(z);
    if !(most > 0.0 && most.is_finite()) {
        return a;
    }
    let one = |c: Ivl| Ivl::from(if c.lo > 0.0 { 1.0 } else { -1.0 });
    let over = |c: Ivl| {
        let by = one(c) / c;
        V3 {
            x: a.x * by,
            y: a.y * by,
            z: a.z * by,
        }
    };
    // (the component over its own size is one number, which interval division forgets)
    if x == most {
        V3 {
            x: one(a.x),
            ..over(a.x)
        }
    } else if y == most {
        V3 {
            y: one(a.y),
            ..over(a.y)
        }
    } else {
        V3 {
            z: one(a.z),
            ..over(a.z)
        }
    }
}

/// `x` clamped to `[r.lo, r.hi]`, end by end: holds the clamp of every number in `x`.
fn clamped(x: Ivl, r: Ivl) -> Ivl {
    let c = |t: f64| t.max(r.lo).min(r.hi);
    Ivl::new(c(x.lo), c(x.hi))
}

impl Side {
    /// A normal of the face over the trim curve's points for every parameter in `t`,
    /// enclosed: `S - c` on a sphere of centre `c`, else `S_u x S_v`. A sphere's net is its
    /// definition exactly (a quadric's rational form), so `S - c` is its normal at every
    /// point, of length its radius; `S_u x S_v` vanishes at its poles, where a piece's
    /// cosine would be the whole line however far it is halved.
    fn normal_over(&self, t: Ivl) -> Result<V3<Ivl>> {
        Ok(self.normals_over(t)?.0)
    }

    /// [`Self::normal_over`], and over a stretch the same direction by another way: `S_u` and
    /// `S_v` first taken [`by_its_largest`] component. Along an iso-line whose partials keep
    /// their directions while its parameter's speed changes, only that one is constant.
    fn normals_over(&self, t: Ivl) -> Result<(V3<Ivl>, Option<V3<Ivl>>)> {
        let at = curve_derivs_over(&self.trim, t, 0, None)?;
        let p = at
            .first()
            .copied()
            .ok_or_else(|| invalid("a trim curve has no point"))?;
        let (u, v) = (clamped(p.x, self.u), clamped(p.y, self.v));
        let s = Ivl::from(self.sign);
        let signed = |n: V3<Ivl>| V3 {
            x: n.x * s,
            y: n.y * s,
            z: n.z * s,
        };
        let mut direction = None;
        let n = if let Some(c) = self.centre {
            // `S - c` taken about `c` before the rational quotient avoids coordinate
            // amplification on a sphere far from the origin.
            let partials = nurbs_partials_over_box_about(
                &self.net,
                u.lo,
                u.hi,
                v.lo,
                v.hi,
                0,
                0,
                [c.x, c.y, c.z],
            )?;
            partials.at(0, 0)
        } else {
            // Centre each rational piece about its own middle before the quotient so
            // `S_u` and `S_v` stay narrow far from the origin (#29954).
            let partials =
                nurbs_partials_over_box_centred(&self.net, u.lo, u.hi, v.lo, v.hi, 1, 0)?;
            let (du, dv) = (partials.at(1, 0), partials.at(0, 1));
            if t.lo < t.hi {
                direction = Some(signed(cross(by_its_largest(du), by_its_largest(dv))));
            }
            cross(du, dv)
        };
        Ok((signed(n), direction))
    }
}

/// The face of edge use `u` as [`widest_wedge_bound`] encloses it, its sign read against the
/// outward normal at parameter `t` of the edge.
fn side(k: &Kernel, b: &mut Brep, u: EdgeuseId, t: f64) -> Result<Side> {
    let (face, outward_n) = outward(k, b, u, t)?;
    let trim = eu1::uv_trim_curve(b, u)?
        .0
        .and_then(trim_b_spline)
        .ok_or_else(|| invalid("an edge use's trim curve is no B-spline"))?;
    let trim = NurbsCurve::of(trim)?;
    let rec = b.face(face)?;
    let surface = rec
        .surface
        .as_ref()
        .ok_or_else(|| invalid("a face of the edge has no surface"))?;
    // an offset surface's normal is its base's at the same (u, v) (an offset is built only
    // where it does not fold, so the direction is kept up to the sign the probe below reads):
    // its base's net encloses it
    let mut surface = surface;
    for _ in 0..=crate::surface::offset_surface::MAX_SURFACE_NESTING {
        match surface.kind() {
            SurfaceKind::OffsetSurface(o) => surface = o.base_surface(),
            _ => break,
        }
    }
    let centre = match surface.kind() {
        SurfaceKind::Sphere(s) => Some(s.base().position().origin()),
        _ => None,
    };
    let net = as_b_spline(k, surface)?.ok_or_else(|| invalid("a face of the edge has no net"))?;
    let net = Nurbs::of(&net)?;
    let domain = rec.uv_domain;
    let first = |knots: &[f64], deg: usize| knots.get(deg).copied().unwrap_or(f64::NAN);
    let last = |knots: &[f64], deg: usize| {
        knots
            .len()
            .checked_sub(deg + 1)
            .and_then(|i| knots.get(i))
            .copied()
            .unwrap_or(f64::NAN)
    };
    let u = Ivl::new(
        domain.min().x.max(first(&net.u, net.p)),
        domain.max().x.min(last(&net.u, net.p)),
    );
    let v = Ivl::new(
        domain.min().y.max(first(&net.v, net.q)),
        domain.max().y.min(last(&net.v, net.q)),
    );
    let mut probe = Side {
        trim,
        net,
        u,
        v,
        centre,
        sign: 1.0,
    };
    let n = probe.normal_over(Ivl::from(t))?;
    let lean = dot(n, V3::from_vec3(outward_n));
    probe.sign = if lean.lo > 0.0 {
        1.0
    } else if lean.hi < 0.0 {
        -1.0
    } else {
        return Err(invalid("a face's normal cannot be told from its net's"));
    };
    Ok(probe)
}

/// The squares of the numbers in `x`, enclosed: never below 0. `x * x` takes its two factors
/// as independent numbers, so where `x` holds 0 its lower end is the negative `x.lo x.hi`.
fn squared(x: Ivl) -> Ivl {
    let (least, most) = (x.mig(), x.mag());
    Ivl::checked(least * least, most * most)
}

/// The squared length of `a`, enclosed: the sum of its components' [`squared`].
fn length_squared(a: V3<Ivl>) -> Ivl {
    squared(a.x) + squared(a.y) + squared(a.z)
}

/// The cosine of the angle between the faces' outward normals, enclosed for every parameter
/// in `t`; the whole line where a normal's enclosure holds 0. The lengths are enclosed by
/// [`length_squared`]: `dot(n, n)` would let a component's enclosure that holds 0 (one wide
/// across a knot of the face's net) pull the length's lower end to 0 or below, and the cosine
/// to the whole line, though the normal is nowhere near 0 (#19691). Over a stretch, what both
/// ways [`Side::normals_over`] has of the normals say, so never wider than the first alone.
fn normals_cos_over(sides: &[Side; 2], t: Ivl) -> Result<Ivl> {
    let [a, b] = sides;
    let ((na, da), (nb, db)) = (a.normals_over(t)?, b.normals_over(t)?);
    let cos = |na: V3<Ivl>, nb: V3<Ivl>| {
        dot(na, nb) / (length_squared(na).sqrt() * length_squared(nb).sqrt())
    };
    let c = cos(na, nb);
    if da.is_none() && db.is_none() {
        return Ok(c);
    }
    // (both hold every cosine there is over `t`: they share it)
    let d = cos(da.unwrap_or(na), db.unwrap_or(nb));
    Ok(Ivl::new(c.lo.max(d.lo), c.hi.min(d.hi)))
}

/// An upper bound on the wedge between the faces of edge `e` anywhere along it (radians, the
/// angle between the directions into the faces, as [`faces_along`]'s binormals give it), with
/// the enclosure of its cosine's least value within `gap` of its upper end where
/// [`MAX_WEDGE_PIECES`] allows.
///
/// The wedge is `pi` less the angle between the outward normals, so its widest is where their
/// cosine `c` is largest. Each piece of the edge's parameter encloses `c` by the faces' normals
/// `S_u x S_v` over the uv their trim curves reach there (interval and Bernstein enclosures,
/// `blend::fillet_section::certificate`); the piece with the highest upper end is halved until
/// that end is within `gap` of the largest `c` enclosed at a single parameter. The bound is that
/// upper end, so it holds wherever along the edge the widest wedge lies.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge without a blend edge use or its mate, a trim curve
/// that is no B-spline, a face with no net or one whose normal's side cannot be told; those of
/// the enclosures.
pub fn widest_wedge_bound(k: &Kernel, b: &mut Brep, e: EdgeId, gap: f64) -> Result<WedgeBound> {
    let (sides, t0, t1, t_mid) = edge_sides(k, b, e)?;
    let asked = Asked {
        sides,
        range: (t0, t1),
        seeds: vec![t_mid],
        sign: 1.0,
    };
    let (top, _, pieces) = cosine_search(k, asked, gap, MAX_WEDGE_PIECES)?;
    // the wedge is pi less the normals' angle: acos(-c), rounded up; a cosine enclosed at 1 or
    // above (or not at all) is clamped to -1, a wedge of pi
    Ok(WedgeBound {
        wedge: round_up(det::acos((-top).max(-1.0))).min(crate::math::PI),
        pieces,
    })
}

/// How many even points of each piece of an edge [`widest_wedge_at_points`] reads, the piece's
/// ends included.
const WEDGE_POINTS: usize = 17;

/// The widest wedge between the faces of edge `e` (radians, as [`widest_wedge_bound`] measures
/// it) among `WEDGE_POINTS` even points of each piece of the edge between the knots of its trim
/// curves, both ends of each piece included. Read at points, not enclosed: a wedge wider between
/// two of them is not seen. For an edge [`widest_wedge_bound`] cannot bound, where a reading is
/// better than none. A point where a face has no normal (a pole) is passed over.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an edge without a blend edge use or its mate, or one that
/// can be read at none of the points; a cancellation.
pub fn widest_wedge_at_points(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<f64> {
    let u0 =
        edge::blend_edgeuse(k, b, e)?.ok_or_else(|| invalid("the edge has no blend edge use"))?;
    let u1 = eu1::radial(b, u0)?.ok_or_else(|| invalid("the edge lies on one face only"))?;
    let interval = b.edge(e)?.interval;
    let (t0, t1) = (interval.evaluate(0.0), interval.evaluate(1.0));
    let (t0, t1) = (t0.min(t1), t0.max(t1));
    let mut breaks = vec![t0, t1];
    for u in [u0, u1] {
        let trim = eu1::uv_trim_curve(b, u)?.0.and_then(trim_b_spline);
        if let Some(net) = trim.and_then(|c| c.nurb.as_ref()) {
            breaks.extend(net.knots().iter().copied().filter(|&t| t0 < t && t < t1));
        }
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();
    let mut widest: Option<f64> = None;
    for piece in breaks.windows(2) {
        let &[a, z] = piece else {
            continue;
        };
        k.check_cancelled(OP)?;
        for i in 0..WEDGE_POINTS {
            let f = i as f64 / (WEDGE_POINTS - 1) as f64;
            // the normals' angle is the supplement of the wedge
            match wedge_at(k, b, e, (a + (z - a) * f).min(z)) {
                Ok(normals) => {
                    let w = crate::math::PI - normals;
                    widest = Some(widest.map_or(w, |x| x.max(w)));
                }
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => {}
            }
        }
    }
    widest.ok_or_else(|| invalid("the edge's wedge can be read at none of its points"))
}

/// The parameter of edge `e` at which its faces' wedge is narrowest, to within `gap` of the
/// least cosine of their outward normals along it where [`NARROWEST_PIECES`] allows: the
/// station at which the least cosine was proved at a single parameter (the edge's middle and
/// its ends among those tried). The search is [`widest_wedge_bound`]'s on the cosine's
/// negative. A station, not a bound: where a piece's enclosure is the whole line (a normal
/// that vanishes, a cone's apex) or the pieces run out, the station is still one the faces
/// have, so the wedge measured there is one the edge has. Where the search meets its gap, the
/// wedge there does not depend on where the edge's vertices lie, which a closed face's seam
/// places (#25530); where the pieces run out, only as far as the pieces do.
///
/// # Errors
/// As [`widest_wedge_bound`].
pub fn narrowest_wedge_station(k: &Kernel, b: &mut Brep, e: EdgeId, gap: f64) -> Result<f64> {
    let (sides, t0, t1, t_mid) = edge_sides(k, b, e)?;
    let asked = Asked {
        sides,
        range: (t0, t1),
        seeds: vec![t_mid, t0, t1],
        sign: -1.0,
    };
    let (_, at, _) = cosine_search(k, asked, gap, NARROWEST_PIECES)?;
    Ok(at)
}

/// The parameter of edge `e` at which its faces' wedge is widest: [`narrowest_wedge_station`]'s
/// search for the largest cosine. A station, not [`widest_wedge_bound`]'s bound, so the wedge
/// measured there is one the edge has.
///
/// # Errors
/// As [`widest_wedge_bound`].
pub fn widest_wedge_station(k: &Kernel, b: &mut Brep, e: EdgeId, gap: f64) -> Result<f64> {
    let (sides, t0, t1, t_mid) = edge_sides(k, b, e)?;
    let asked = Asked {
        sides,
        range: (t0, t1),
        seeds: vec![t_mid, t0, t1],
        sign: 1.0,
    };
    let (_, at, _) = cosine_search(k, asked, gap, NARROWEST_PIECES)?;
    Ok(at)
}

/// The gap on the cosine and the most pieces [`wedge_stays_open`] proves with: a wedge of 42
/// degrees or more all along its edge is seen open in a few pieces.
const OPEN_GAP: f64 = 0.25;
const OPEN_PIECES: usize = 32;

/// Whether the wedge of edge `e` is proved to be nowhere 0: the greatest cosine it has along the
/// edge, bounded as [`widest_wedge_bound`] bounds the least, stays under 1. `false` proves nothing.
///
/// # Errors
/// As [`widest_wedge_bound`].
pub fn wedge_stays_open(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    let (sides, t0, t1, t_mid) = edge_sides(k, b, e)?;
    // the wedge's cosine is the normals' cosine turned over
    let asked = Asked {
        sides,
        range: (t0, t1),
        seeds: vec![t_mid],
        sign: -1.0,
    };
    let (top, _, _) = cosine_search(k, asked, OPEN_GAP, OPEN_PIECES)?;
    Ok(top < 1.0 - 1.0e-6)
}

/// The most pieces [`narrowest_wedge_station`] splits an edge into: fewer than a bound's, as
/// a station only measures the wedge, which is flat in the parameter at its least, and a
/// constant wedge on faces whose enclosures are loose (a rim on a tilted cylinder) would
/// otherwise halve to [`MAX_WEDGE_PIECES`] on every edge chamfered.
pub const NARROWEST_PIECES: usize = 1 << 8;

/// The two faces of `e` as [`widest_wedge_bound`] encloses them, and the ends and the middle
/// of its parameter interval.
fn edge_sides(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<([Side; 2], f64, f64, f64)> {
    let u0 =
        edge::blend_edgeuse(k, b, e)?.ok_or_else(|| invalid("the edge has no blend edge use"))?;
    let u1 = eu1::radial(b, u0)?.ok_or_else(|| invalid("the edge lies on one face only"))?;
    let interval = b.edge(e)?.interval;
    let t_mid = interval.evaluate(0.5);
    let sides = [side(k, b, u0, t_mid)?, side(k, b, u1, t_mid)?];
    let (t0, t1) = (interval.evaluate(0.0), interval.evaluate(1.0));
    Ok((sides, t0.min(t1), t0.max(t1), t_mid))
}

/// A search for the largest value along an edge of `sign` times its faces' normals' cosine: the
/// faces, the range, the parameters tried first and the sign.
#[derive(PartialEq)]
struct Asked {
    sides: [Side; 2],
    range: (f64, f64),
    seeds: Vec<f64>,
    sign: f64,
}

impl Asked {
    /// How many numbers its faces' nets hold.
    fn numbers(&self) -> usize {
        let of = |s: &Side| s.net.pw.len() + s.net.u.len() + s.net.v.len();
        self.sides.iter().map(of).sum()
    }

    /// `sign` times the cosine, enclosed over `t`.
    fn over(&self, t: Ivl) -> Result<Ivl> {
        let c = match normals_cos_over(&self.sides, t) {
            Ok(c) => c,
            // a stretch too long to prove a rational face's weights positive over says nothing
            // yet: it is halved, as one whose normals' enclosure holds 0 is
            Err(e)
                if t.lo < t.hi
                    && matches!(
                        e.blend_failure(),
                        Some(BlendFailure::SectionNotProved(
                            SectionProof::FaceWeightPositive
                        ))
                    ) =>
            {
                Ivl::whole()
            }
            Err(e) => return Err(e),
        };
        Ok(if self.sign < 0.0 {
            Ivl::new(-c.hi, -c.lo)
        } else {
            c
        })
    }
}

/// A search before one of its halvings, all its end is read from.
#[derive(Clone, Copy)]
struct Step {
    /// The upper end of the piece to halve next, and of all of them.
    hi: f64,
    top: f64,
    /// The largest value proved at one parameter, and that parameter.
    least: f64,
    at: f64,
    /// Whether that piece's middle splits it.
    splits: bool,
}

/// A search as far as it was run. The piece halved next is the same whatever the gap: the gap and
/// the most pieces only say where the search ends, so one search answers for each of them.
struct Search {
    steps: Vec<Step>,
    pieces: BinaryHeap<Piece>,
}

impl Search {
    fn begin(asked: &Asked) -> Result<Search> {
        let (t0, t1) = asked.range;
        // the largest value proved at one parameter: a lower bound on the largest of all
        let mut least = f64::NEG_INFINITY;
        let mut at = asked.seeds.first().copied().unwrap_or(t0);
        for &t in &asked.seeds {
            let lo = asked.over(Ivl::from(t))?.lo;
            if lo > least {
                (least, at) = (lo, t);
            }
        }
        let mut search = Search {
            steps: Vec::new(),
            pieces: BinaryHeap::new(),
        };
        search.pieces.push(Piece {
            hi: asked.over(Ivl::new(t0, t1))?.hi,
            a: t0,
            z: t1,
        });
        search.note(least, at);
        Ok(search)
    }

    /// Adds the step the search is before.
    fn note(&mut self, least: f64, at: f64) {
        let Some(&Piece { hi, a, z }) = self.pieces.peek() else {
            return;
        };
        let m = 0.5 * (a + z);
        // (the greatest piece's end, but for one that is no number)
        let top = if hi.is_nan() {
            let ends = self.pieces.iter().map(|p| p.hi);
            ends.fold(f64::NEG_INFINITY, f64::max)
        } else {
            hi
        };
        self.steps.push(Step {
            hi,
            top,
            least,
            at,
            splits: a < m && m < z,
        });
    }

    /// Halves the greatest piece.
    fn halve(&mut self, asked: &Asked) -> Result<()> {
        let (Some(last), Some(piece)) = (self.steps.last().copied(), self.pieces.pop()) else {
            return Err(invalid("a search along an edge has no piece left"));
        };
        let Step {
            mut least, mut at, ..
        } = last;
        let Piece { a, z, .. } = piece;
        let m = 0.5 * (a + z);
        let lo = asked.over(Ivl::from(m))?.lo;
        if lo > least {
            (least, at) = (lo, m);
        }
        for (a, z) in [(a, m), (m, z)] {
            let hi = asked.over(Ivl::new(a, z))?.hi;
            self.pieces.push(Piece { hi, a, z });
        }
        self.note(least, at);
        Ok(())
    }

    /// Where the search ends for `gap` and `max_pieces`, run on from where it is.
    fn end(&mut self, asked: &Asked, gap: f64, max_pieces: usize) -> Result<(f64, f64, usize)> {
        let mut pieces = 0;
        loop {
            let Some(&step) = self.steps.get(pieces) else {
                self.halve(asked)?;
                continue;
            };
            pieces += 1;
            // halved while it is past the gap and its middle splits it
            let halved = step.hi - step.least > gap && step.splits;
            if pieces > max_pieces || !halved {
                return Ok((step.top, step.at, pieces));
            }
        }
    }
}

/// A search kept with what it was asked of; `None` until it begins, and after it failed.
struct Kept {
    asked: Asked,
    search: Mutex<Option<Search>>,
    /// The numbers it holds: its faces' nets and its steps (its trims are left out).
    size: AtomicUsize,
}

/// How many searches are kept whatever their size: two a side of each edge of a chain of eight.
const KEPT_SEARCHES: usize = 32;

/// The numbers the searches kept may hold between them past the last [`KEPT_SEARCHES`]: 32 MB. A
/// chamfer of hundreds of rims asks for all their searches again at every size it is tried at.
const KEPT_NUMBERS: usize = 1 << 22;

/// Lets go of the oldest of `all` until the next one has room.
fn make_room(all: &mut VecDeque<Arc<Kept>>) {
    let size = |kept: &Arc<Kept>| kept.size.load(Ordering::Relaxed);
    let mut held: usize = all.iter().map(size).sum();
    while all.len() >= KEPT_SEARCHES && held > KEPT_NUMBERS {
        let Some(oldest) = all.pop_front() else {
            return;
        };
        held = held.saturating_sub(size(&oldest));
    }
}

/// The searches run last. A chamfer is tried several times on one body (held at every station, with
/// one offset, at a looser tolerance, at another size), and none of that moves its faces or edges.
static SEARCHES: Mutex<VecDeque<Arc<Kept>>> = Mutex::new(VecDeque::new());

/// Works out beside each other the searches [`narrowest_wedge_station`] and
/// [`widest_wedge_bound`] make for each of `edges` at the gaps given with it, for those calls to
/// take up ([`cosine_search`] keeps them). An edge they cannot be asked for is passed over: the
/// call says why.
///
/// # Errors
/// A cancellation.
pub(crate) fn search_wedges_ahead(
    k: &Kernel,
    b: &mut Brep,
    edges: &[(EdgeId, Option<f64>, f64)],
) -> Result<()> {
    if !k.memoize_curve_caches || solidcore_kernel::works_alone(k) {
        return Ok(());
    }
    let mut asked = Vec::new();
    for &(e, narrowest, widest) in edges {
        let mut ask = |sign: f64, gap: f64, most: usize| -> Result<()> {
            if !(gap.is_finite() && gap > 0.0) {
                return Ok(());
            }
            let (sides, t0, t1, t_mid) = match edge_sides(k, b, e) {
                Err(e) if e.is_cancelled() => return Err(e),
                Err(_) => return Ok(()),
                Ok(found) => found,
            };
            let mut seeds = vec![t_mid];
            if sign < 0.0 {
                seeds.extend([t0, t1]);
            }
            let search = Asked {
                sides,
                range: (t0, t1),
                seeds,
                sign,
            };
            asked.push(Mutex::new(Some((search, gap, most))));
            Ok(())
        };
        if let Some(gap) = narrowest {
            ask(-1.0, gap, NARROWEST_PIECES)?;
        }
        ask(1.0, widest, MAX_WEDGE_PIECES)?;
    }
    if asked.len() > 1 {
        let _ = solidcore_kernel::work_out_beside(k, asked.len(), |wk, i| {
            let mut slot = asked.get(i)?.lock().unwrap_or_else(PoisonError::into_inner);
            let (search, gap, most) = slot.take()?;
            cosine_search(wk, search, gap, most).ok()
        });
    }
    Ok(())
}

/// The branch and bound of [`widest_wedge_bound`] on `asked`: the upper end of its enclosure,
/// within `gap` of the largest value proved at a single parameter where `max_pieces` allows; that
/// parameter (the first of the seeds at the start, which are tried first); and the pieces
/// enclosed. A search asked before, whatever its gap, is taken up where it ended: by the content
/// of its faces and trims, so the answer is the one a new search gives.
fn cosine_search(
    k: &Kernel,
    asked: Asked,
    gap: f64,
    max_pieces: usize,
) -> Result<(f64, f64, usize)> {
    crate::profile::profile_scope!(k, "blend::chamfer_side::cosine_search");
    if !k.memoize_curve_caches {
        return Search::begin(&asked)?.end(&asked, gap, max_pieces);
    }
    let kept = {
        let mut all = SEARCHES.lock().unwrap_or_else(PoisonError::into_inner);
        let found = all.iter().find(|kept| kept.asked == asked).cloned();
        found.unwrap_or_else(|| {
            let new = Arc::new(Kept {
                size: AtomicUsize::new(asked.numbers()),
                asked,
                search: Mutex::new(None),
            });
            make_room(&mut all);
            all.push_back(Arc::clone(&new));
            new
        })
    };
    // (another thread's same search is waited for, not run twice)
    let mut slot = kept.search.lock().unwrap_or_else(PoisonError::into_inner);
    let mut search = match slot.take() {
        Some(search) => search,
        None => Search::begin(&kept.asked)?,
    };
    let end = search.end(&kept.asked, gap, max_pieces)?;
    // (a step and the piece it adds: eight numbers)
    let size = kept.asked.numbers() + 8 * search.steps.len();
    kept.size.store(size, Ordering::Relaxed);
    *slot = Some(search);
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::query::api_queries::edge_closest_point;

    /// A unit box's top front edge: its top face leans 1 along +z, its front face 0.
    #[test]
    fn the_top_face_of_a_box_edge_leans_up() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let p = Vec3::new(0.5, 0.0, 1.0);
        let e = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| edge_closest_point(&k, &b, e, p).unwrap().closest.distance < 1e-12)
            .unwrap();
        let leans = faces_along(&k, &mut b, e, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let mut ups: Vec<f64> = leans.iter().map(|(_, l)| *l).collect();
        ups.sort_by(f64::total_cmp);
        assert!(
            ups[0].abs() < 1e-12 && (ups[1] - 1.0).abs() < 1e-12,
            "{ups:?}"
        );
        assert_ne!(leans[0].0, leans[1].0);
        assert!(faces_along(&k, &mut b, e, Vec3::new(f64::NAN, 0.0, 0.0)).is_err());
    }

    /// Small searches are kept past the last few, and big ones make the oldest give way to them.
    #[test]
    fn searches_are_kept_by_what_they_hold() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let e = b.edge_list()[0];
        let mut kept = |size: usize| {
            let (sides, t0, t1, t_mid) = edge_sides(&k, &mut b, e).unwrap();
            Arc::new(Kept {
                asked: Asked {
                    sides,
                    range: (t0, t1),
                    seeds: vec![t_mid],
                    sign: 1.0,
                },
                search: Mutex::new(None),
                size: AtomicUsize::new(size),
            })
        };
        let mut all = VecDeque::new();
        for _ in 0..4 * KEPT_SEARCHES {
            make_room(&mut all);
            all.push_back(kept(100));
        }
        assert_eq!(all.len(), 4 * KEPT_SEARCHES);
        for _ in 0..2 * KEPT_SEARCHES {
            make_room(&mut all);
            all.push_back(kept(KEPT_NUMBERS));
        }
        assert_eq!(all.len(), KEPT_SEARCHES);
    }

    /// A box edge's wedge is square all along: proved to be nowhere 0.
    #[test]
    fn a_box_edge_s_wedge_is_proved_open() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        for e in b.edge_list().to_vec() {
            assert!(wedge_stays_open(&k, &mut b, e).unwrap());
        }
    }

    /// The top front edge of a unit box again: its top leans z along a direction (0, -y, z), its
    /// front y. At 45 degrees the two are alike, and a last digit either way leaves them so
    /// (#38421); 44 and 46 degrees are no tie, and neither is a difference of 1e-8. A direction
    /// of any length says the same, and one that is none is refused.
    #[test]
    fn a_direction_off_by_rounding_leaves_a_tie_a_tie() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let p = Vec3::new(0.5, 0.0, 1.0);
        let e = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| edge_closest_point(&k, &b, e, p).unwrap().closest.distance < 1e-12)
            .unwrap();
        let up = faces_along(&k, &mut b, e, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let top = if up[0].1 > up[1].1 { up[0].0 } else { up[1].0 };
        let half = 0.5_f64.sqrt();
        for (y, z) in [
            (half, half),
            (half, half + 3e-16),
            (half + 3e-16, half),
            (half + 1e-11, half),
            (3.0, 3.0),
            (1e300, 1e300),
            (1e-300, 1e-300),
        ] {
            let [(f0, l0), (f1, l1)] =
                faces_along_steady(&k, &mut b, e, Vec3::new(0.0, -y, z)).unwrap();
            assert_eq!([f0, f1], [up[0].0, up[1].0], "{y} {z}");
            assert!(l0 == l1 && (l0 - half).abs() < 1e-9, "{y} {z}: {l0} {l1}");
        }
        let (s, c) = (
            det::sin(crate::math::PI * 44.0 / 180.0),
            det::cos(crate::math::PI * 44.0 / 180.0),
        );
        for (y, z, top_leans_more) in [(s, c, true), (c, s, false), (half - 1e-8, half, true)] {
            let leans = faces_along_steady(&k, &mut b, e, Vec3::new(0.0, -y, z)).unwrap();
            let more = if leans[1].1 > leans[0].1 {
                leans[1].0
            } else {
                leans[0].0
            };
            assert_eq!(more == top, top_leans_more, "{y} {z}: {leans:?}");
        }
        for bad in [0.0, f64::NAN, f64::INFINITY] {
            assert!(
                faces_along_steady(&k, &mut b, e, Vec3::new(0.0, 0.0, bad)).is_err(),
                "{bad}"
            );
        }
    }

    /// [`sides_kept_along_chains`] carries a side on only where an edge runs on into the next:
    /// the box's top front edge and its front right upright meet square, so the upright keeps
    /// its own choice, the first of its faces where they lean alike (given here as the front,
    /// which the top front edge takes its second size on, so a side carried on would be the
    /// right). Leans not one per edge are refused.
    #[test]
    fn a_square_corner_carries_no_side_on() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let near = |b: &Brep, p: Vec3| {
            b.edge_list()
                .iter()
                .copied()
                .find(|&e| edge_closest_point(&k, b, e, p).unwrap().closest.distance < 1e-12)
                .unwrap()
        };
        let top_front = near(&b, Vec3::new(0.5, 0.0, 1.0));
        let upright = near(&b, Vec3::new(1.0, 0.0, 0.5));
        let up = Vec3::new(0.0, 0.0, 1.0);
        let top_leans = faces_along(&k, &mut b, top_front, up).unwrap();
        let [(a, la), (c, lc)] = top_leans;
        let (top, front) = if la > lc { (a, c) } else { (c, a) };
        let [(u0, _), (u1, _)] = faces_along(&k, &mut b, upright, up).unwrap();
        let right = if u0 == front { u1 } else { u0 };
        let upright_leans = [(front, 0.0), (right, 0.0)];
        let first =
            sides_kept_along_chains(&k, &b, &[top_front, upright], &[top_leans, upright_leans])
                .unwrap();
        assert_eq!(first, vec![top, front]);
        assert!(sides_kept_along_chains(&k, &b, &[top_front, upright], &[top_leans]).is_err());
    }

    /// (#25844) Vertical edges on either side of the same vertical face both have tied leans
    /// along +z, yet their blend edge uses orient the shared face oppositely. Keeping tied-lean
    /// edges consistent across shared faces assigns the shared face to the same side on both
    /// edges, and assigns opposite faces of a box consistently around all four vertical edges.
    #[test]
    fn tied_edges_sharing_a_face_keep_that_face_on_one_side() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(-10.0, 0.0, 0.0), 20.0, 10.0, 10.0).unwrap();
        let near = |b: &Brep, p: Vec3| {
            b.edge_list()
                .iter()
                .copied()
                .find(|&e| edge_closest_point(&k, b, e, p).unwrap().closest.distance < 1e-12)
                .unwrap()
        };
        let fl = near(&b, Vec3::new(-10.0, 0.0, 5.0));
        let fr = near(&b, Vec3::new(10.0, 0.0, 5.0));
        let br = near(&b, Vec3::new(10.0, 10.0, 5.0));
        let bl = near(&b, Vec3::new(-10.0, 10.0, 5.0));
        let up = Vec3::new(0.0, 0.0, 1.0);

        let pair = [fl, fr];
        let pair_leans: Vec<_> = pair
            .iter()
            .map(|&e| faces_along(&k, &mut b, e, up).unwrap())
            .collect();
        let shared = [pair_leans[0][0].0, pair_leans[0][1].0]
            .into_iter()
            .find(|f| *f == pair_leans[1][0].0 || *f == pair_leans[1][1].0)
            .unwrap();
        let pair_first = sides_kept_along_chains(&k, &b, &pair, &pair_leans).unwrap();
        assert_eq!(
            pair_first[0] == shared,
            pair_first[1] == shared,
            "shared front face must get the same chamfer distance on both vertical edges: {pair_first:?}"
        );

        let all = [fl, fr, br, bl];
        let all_leans: Vec<_> = all
            .iter()
            .map(|&e| faces_along(&k, &mut b, e, up).unwrap())
            .collect();
        let all_first = sides_kept_along_chains(&k, &b, &all, &all_leans).unwrap();
        let back_shared = [all_leans[2][0].0, all_leans[2][1].0]
            .into_iter()
            .find(|f| *f == all_leans[3][0].0 || *f == all_leans[3][1].0)
            .unwrap();
        assert_eq!(all_first[0] == shared, all_first[1] == shared);
        assert_eq!(all_first[2] == back_shared, all_first[3] == back_shared);
        assert_eq!(
            all_first[0] == shared,
            all_first[2] == back_shared,
            "opposite faces of the box must stay symmetric: {all_first:?}"
        );
    }

    /// The faces of every edge of a box meet square: the wedge at its middle is a right angle.
    #[test]
    fn the_wedge_at_a_box_edge_s_middle_is_a_right_angle() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 2.0, 3.0).unwrap();
        for e in b.edge_list().to_vec() {
            let w = wedge_at_middle(&k, &mut b, e).unwrap();
            assert!((w - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{w}");
        }
    }

    /// Every edge of a box, and a cylinder's closed rims, meet square all along: the station
    /// where the wedge is narrowest lies on the edge, and the wedge there is a right angle.
    #[test]
    fn the_narrowest_wedge_of_a_square_edge_is_a_right_angle() {
        let mut k = Kernel::default();
        let mut boxed = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 2.0, 3.0).unwrap();
        let mut can = create_cylinder(&mut k, Vec3::new(0.0, 0.0, 0.0), 2.0, 5.0).unwrap();
        for b in [&mut boxed, &mut can] {
            for e in b.edge_list().to_vec() {
                let u0 = edge::blend_edgeuse(&k, b, e).unwrap();
                let Some(u0) = u0 else { continue };
                let Some(u1) = eu1::radial(b, u0).unwrap() else {
                    continue;
                };
                let t = narrowest_wedge_station(&k, b, e, 1e-9).unwrap();
                let on = b.edge(e).unwrap().interval;
                assert!(on.min() <= t && t <= on.max(), "{t} off {on:?}");
                let mut w = |u| {
                    evaluate_binormal(&k, b, u, t, false, &BinormalOptions::default())
                        .unwrap()
                        .binormal
                        .unitize()
                        .unwrap()
                };
                let (a, z) = (w(u0), w(u1));
                let wedge = det::acos(a.dot(z).clamp(-1.0, 1.0));
                assert!(
                    (wedge - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
                    "{wedge}"
                );
            }
        }
    }

    /// A box edge's faces meet square all along it: the bound is a right angle, from above,
    /// within the gap asked (`c` within 1e-9 of 0: the wedge within about 1e-9 of pi / 2).
    #[test]
    fn a_box_edge_s_widest_wedge_is_a_right_angle_from_above() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let p = Vec3::new(0.5, 0.0, 1.0);
        let e = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| edge_closest_point(&k, &b, e, p).unwrap().closest.distance < 1e-12)
            .unwrap();
        // the binormals the trim curves are read with
        faces_along(&k, &mut b, e, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let w = widest_wedge_bound(&k, &mut b, e, 1e-9).unwrap().wedge;
        let right = 0.5 * crate::math::PI;
        assert!(w >= right && w - right < 2e-9, "{w}");
    }

    /// Read at points, a box edge's widest wedge is its right angle, and so is a cylinder's
    /// closed rim's: the supplement of the normals' angle, as the bound measures it.
    #[test]
    fn the_widest_wedge_read_at_points_is_a_square_edge_s_right_angle() {
        let mut k = Kernel::default();
        let right = 0.5 * crate::math::PI;
        let (mut b, e) = box_top_front(&mut k);
        let w = widest_wedge_at_points(&k, &mut b, e).unwrap();
        assert!((w - right).abs() < 1e-12, "{w}");
        let mut can = create_cylinder(&mut k, Vec3::new(0.0, 0.0, 0.0), 2.0, 5.0).unwrap();
        let p = Vec3::new(2.0, 0.0, 5.0);
        let rim = can
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                let near = |p| edge_closest_point(&k, &can, e, p).unwrap().closest.distance;
                near(p) < 1e-9 && near(Vec3::new(-2.0, 0.0, 5.0)) < 1e-9
            })
            .unwrap();
        let w = widest_wedge_at_points(&k, &mut can, rim).unwrap();
        assert!((w - right).abs() < 1e-9, "{w}");
    }

    /// The box's top front edge.
    fn box_top_front(k: &mut Kernel) -> (Brep, EdgeId) {
        let b = create_box(k, Vec3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let p = Vec3::new(0.5, 0.0, 1.0);
        let e = b
            .edge_list()
            .iter()
            .copied()
            .find(|&e| edge_closest_point(k, &b, e, p).unwrap().closest.distance < 1e-12)
            .unwrap();
        (b, e)
    }

    /// A vector over its largest component keeps its direction at every value it holds, and one
    /// that only changes its length has one direction.
    #[test]
    fn a_vector_over_its_largest_component_is_free_of_its_length() {
        let v = V3 {
            x: Ivl::new(-6.0, -2.0),
            y: Ivl::from(0.0),
            z: Ivl::new(0.5, 1.0),
        };
        let n = by_its_largest(v);
        assert_eq!((n.x.lo, n.x.hi), (-1.0, -1.0));
        assert!(n.y.mag() < 1e-200, "{n:?}");
        for (x, z) in [(-6.0, 0.5), (-2.0, 1.0), (-3.0, 0.7)] {
            assert!(n.z.lo <= z / -x && z / -x <= n.z.hi, "{n:?}");
        }
        let flat = V3 {
            x: Ivl::new(-1.0, 1.0),
            ..v
        };
        assert_eq!(by_its_largest(flat).z, Ivl::from(1.0));
        let none = V3 { z: flat.x, ..flat };
        assert_eq!(by_its_largest(none), none);
    }

    /// A gap no enclosure meets: the pieces stop at the cap, and the bound stands, from above.
    #[test]
    fn a_gap_never_met_stops_at_the_cap_with_a_bound_from_above() {
        let mut k = Kernel::default();
        let (mut b, e) = box_top_front(&mut k);
        faces_along(&k, &mut b, e, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let w = widest_wedge_bound(&k, &mut b, e, -1.0).unwrap();
        assert!(w.pieces > MAX_WEDGE_PIECES, "{w:?}");
        assert!(w.wedge >= 0.5 * crate::math::PI, "{w:?}");
    }

    /// A face whose surface is an offset surface is enclosed by its base's net: the top made
    /// the offset by 0 of its own plane meets the front square, as before.
    #[test]
    fn an_offset_surface_face_is_enclosed_by_its_base() {
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::surface::Surface;
        let mut k = Kernel::default();
        let (mut b, e) = box_top_front(&mut k);
        let [(f0, l0), (f1, _)] = faces_along(&k, &mut b, e, Vec3::new(0.0, 0.0, 1.0)).unwrap();
        let top = if l0 > 0.5 { f0 } else { f1 };
        let plane = b.face(top).unwrap().surface.clone().unwrap();
        let offset = OffsetSurface::new(&k, 0.0, plane, true, 0).unwrap();
        b.face_mut(top).unwrap().surface = Some(Surface::from(offset));
        let w = widest_wedge_bound(&k, &mut b, e, 1e-9).unwrap().wedge;
        let right = 0.5 * crate::math::PI;
        assert!(w >= right && w - right < 2e-9, "{w}");
    }

    /// #19691: a normal enclosed over a piece of an edge can hold 0 in a component (one wide
    /// across a knot of a face's net) and still be far from 0; its squared length stays at
    /// least the other components' squares, where `dot(n, n)` reaches below 0.
    #[test]
    fn a_normal_s_squared_length_never_reaches_below_its_components_squares() {
        let n = V3 {
            x: Ivl::new(0.48, 0.56),
            y: Ivl::new(-58.0, 60.0),
            z: Ivl::new(-1e-11, 1e-11),
        };
        assert!(dot(n, n).lo < 0.0);
        let l = length_squared(n);
        assert!(l.lo >= 0.48 * 0.48 * (1.0 - 1e-15), "{l:?}");
        assert!(l.hi >= 0.56 * 0.56 + 60.0 * 60.0, "{l:?}");
        assert_eq!(squared(Ivl::new(-2.0, 3.0)), Ivl::checked(0.0, 9.0));
        assert_eq!(squared(Ivl::new(-3.0, -2.0)), Ivl::checked(4.0, 9.0));
    }

    /// #19691: a small cylinder's rims meet their faces square all round (a plane and the
    /// cylinder). The bound is a right angle from above within the gap, never the whole half
    /// turn a length enclosed at 0 or below gave.
    #[test]
    fn a_small_cylinder_s_rims_widest_wedge_is_a_right_angle() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::new(500.0, 0.0, 0.0), 0.24, 0.5).unwrap();
        let right = 0.5 * crate::math::PI;
        let mut rims = 0;
        for e in b.edge_list().to_vec() {
            let Ok(w) = widest_wedge_bound(&k, &mut b, e, 1e-9) else {
                continue;
            };
            if (wedge_at_middle(&k, &mut b, e).unwrap() - right).abs() > 1e-9 {
                continue;
            }
            rims += 1;
            assert!(w.wedge >= right && w.wedge - right < 1e-6, "{e:?}: {w:?}");
        }
        assert_eq!(rims, 2);
    }

    /// A search taken up where an earlier one ended, for a wider gap or a narrower one, gives what
    /// a search of its own gives.
    #[test]
    fn a_wedge_search_taken_up_again_ends_as_a_new_one() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Vec3::new(3.0, 1.0, 0.0), 0.7, 0.5).unwrap();
        for e in b.edge_list().to_vec() {
            for gap in [1e-3, 1e-9, 1e-5, 0.1, 1e-9] {
                k.memoize_curve_caches = true;
                let kept = (
                    widest_wedge_bound(&k, &mut b, e, gap).ok(),
                    narrowest_wedge_station(&k, &mut b, e, gap).ok(),
                );
                k.memoize_curve_caches = false;
                let new = (
                    widest_wedge_bound(&k, &mut b, e, gap).ok(),
                    narrowest_wedge_station(&k, &mut b, e, gap).ok(),
                );
                assert_eq!(format!("{kept:?}"), format!("{new:?}"), "{e:?} at {gap}");
            }
        }
    }

    /// #29954: a cylinder standing far from the origin in both X and Y (`(100000, -200000, 50000)`)
    /// keeps a tight right-angle `widest_wedge_bound` on both rims instead of blowing up to `PI`
    /// from unshifted rational-quotient interval width.
    #[test]
    fn a_cylinder_far_from_origin_in_x_and_y_keeps_a_right_angle_widest_wedge() {
        let mut k = Kernel::default();
        let mut b =
            create_cylinder(&mut k, Vec3::new(100000.0, -200000.0, 50000.0), 20.0, 30.0).unwrap();
        let right = 0.5 * crate::math::PI;
        let mut rims = 0;
        for e in b.edge_list().to_vec() {
            let Ok(w) = widest_wedge_bound(&k, &mut b, e, 1e-6) else {
                continue;
            };
            if (wedge_at_middle(&k, &mut b, e).unwrap() - right).abs() > 1e-9 {
                continue;
            }
            rims += 1;
            assert!(
                w.wedge >= right && w.wedge - right < 1e-5,
                "{e:?}: widest_wedge_bound blew up: {w:?}"
            );
        }
        assert_eq!(rims, 2);
    }
}

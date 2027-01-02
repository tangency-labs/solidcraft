//! Whether a shell wall's offset, run straight on past the edge where the wall runs smoothly
//! into an open face, crosses that face's surface on the open face's side of the edge.
//!
//! Not upstream. A shell copies its open faces where they are and offsets every other face.
//! Along an edge where a wall is tangent to an open face, the wall's offset is one wall
//! from the edge, and the step between the edge and its offset is bridged by a cap: the
//! wall ends square, one wall thick. That is the construction for a round beside a flat
//! open face, whether the round's offset turns away from the face's plane (a convex round)
//! or curls back through it (a concave one, moved into the material): a round is not
//! continued past its own tangent line.
//!
//! A wall that is straight across the edge is different: a plane, or a cone or cylinder
//! whose rulings cross the edge, continues as itself, and where the open face bends towards
//! the material (a cylinder running into an open half sphere, the flat side of a slot
//! running into its open round end) the wall's offset run on meets the open face a way in.
//! The wall then ends on the open face, as it does at an edge where the two meet at an
//! angle, and the open face keeps the zone between the edge and the crossing.
//!
//! The rule: bridge, unless the wall's offset is a plane, cone or cylinder whose straight
//! lines across the edge are certified here to cross the open face's surface, for every
//! point along the whole edge, more than the body's tolerance inside the open face's side,
//! and the open face's other boundary edges are clear of that crossing ([`holds`]) or the walls
//! beyond the edge's ends cut it off there ([`super::opening_sides`]). Anything else, and
//! anything undecided, keeps the bridge. The case is decided from the input's
//! geometry before anything is built: nothing is built, found refused and built again.
//!
//! The certificate is a line's meeting with a quadric ([`along_line`], [`plan_of`]), in
//! rounded interval arithmetic over pieces of the edge's parameters, never at samples. The
//! line through each edge point `p` lies on the wall's offset:
//!
//! - a plane's trace in the edge's normal section at `p` ([`plane_trace`]);
//! - a cone's or cylinder's ruling in the meridian half-plane of `p` ([`ruling`]);
//!
//! and it is met with the open face's surface, a cone, cylinder or sphere. A real root on
//! the quadric's own nappe, with a positive discriminant on the whole piece, is a
//! transverse crossing of that line with the open surface. The root must lie on the open
//! face's side: its displacement from `p` along `±(n × t)` (`n` the open surface's gradient
//! at `p`, `t` the edge's tangent, the sign the open face's own binormal at the edge's
//! middle) is certified larger than the tolerance. That direction is across the edge, so a
//! ruling that runs along the edge (a round's) certifies nothing. A flat open face (the
//! wall's offset is parallel to it or a round), a sphere's offset, a torus, a net and any
//! class [`exact_class`] does not name are not decided.
//!
//! ARGUED, not checked by a certificate: a ruling is built from the stored axis taken as a
//! unit vector, so the line lies on its cone only within the rounding of that axis; the
//! crossing it proves is of that line. And [`holds`] takes an edge of the open face that
//! starts on the tangent edge for a side of the strip between the edge and the crossing,
//! from where its other end lies, not from its whole course. The body the mated edge makes
//! is checked by the shell as any other.
//!
//! Bounds: no recursion; the pieces are halved by [`interval_maximum`] under its caps.

use std::collections::BTreeSet;

use super::opening_sides::{cut_off_at_both_ends, one_surface, parted_by_the_offset, InsetOf};
use super::{
    along_line, edge_nurbs, edge_pieces, euclidean, exact_class, interval_maximum, mean_value,
    plan_of, plane_trace, point_and_tangent, quadric, roots, round_up, sqrt, Di, Dv, Exact,
    Implicit, Ivl, PieceBound, Plan, Slack, Trace,
};
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::ellipse::Ellipse;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::nurbs::curve_enclosure::NurbsCurve;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2, p3 as eu3};
use crate::topology::face::p2 as face2;
use crate::topology::{
    edge, loopuse, vertex, Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, VertexId,
};

const OP: &str = "offset::offset_executive::reach::opening_crossing";

/// The ruling of the cone (a cylinder for `tan_angle = 0`) `cone` in the meridian half-plane
/// of `p`, on the nappe of positive radius: the line through
/// `y = origin + z a + (r + t z) e` along `a + t e`, with `z` the height of `p` along the
/// axis `a` and `e` the unit direction of `p` off the axis; as a [`Trace`], its point
/// nearest `p`. `None` for another kind, for `p` not certified off the axis or a radius not
/// certified positive there.
fn ruling(p: Dv, cone: &Implicit) -> Option<Trace> {
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = *cone
    else {
        return None;
    };
    let one = Di::constant(1.0);
    let a = Dv::constant(axis);
    let o = Dv::constant(origin);
    let v = p.sub(o);
    let z = v.dot(a);
    let off = v.sub(a.scale(z));
    let rho2 = off.dot(off);
    if rho2.v.lo <= 0.0 {
        return None;
    }
    let e = off.scale(one / rho2.sqrt());
    let t = Di::constant(tan_angle);
    let r = Di::constant(radius) + t * z;
    if r.v.lo <= 0.0 {
        return None;
    }
    let y = o.add(a.scale(z)).add(e.scale(r));
    let u = a.add(e.scale(t));
    let uu = u.dot(u);
    if uu.v.lo <= 0.0 {
        return None;
    }
    let x0 = y.add(u.scale(p.sub(y).dot(u) / uu));
    let foot = x0.sub(p);
    Some(Trace {
        x0,
        foot2: foot.dot(foot),
        u: u.scale(one / uu.sqrt()),
        rises: None,
    })
}

/// A box holding edge `e`: its Bézier pieces' control points, each grown by the error it
/// may carry (the convex hull property); `None` for an edge whose curve has no such pieces
/// or a weight not certified positive.
fn edge_box(b: &Brep, e: EdgeId) -> Result<Option<([f64; 3], [f64; 3])>> {
    let Some(pieces) = edge_pieces(b, e)? else {
        return Ok(None);
    };
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for piece in &pieces {
        let Some(points) = euclidean(piece) else {
            return Ok(None);
        };
        for (p, err) in points {
            for ((l, h), c) in lo.iter_mut().zip(hi.iter_mut()).zip([p.x, p.y, p.z]) {
                *l = l.min(c - err);
                *h = h.max(c + err);
            }
        }
    }
    Ok(lo.iter().zip(&hi).all(|(l, h)| l <= h).then_some((lo, hi)))
}

/// The distance between two boxes: no two points, one in each, are nearer.
fn box_gap(a: &([f64; 3], [f64; 3]), b: &([f64; 3], [f64; 3])) -> f64 {
    let mut sum = 0.0;
    for (((al, ah), bl), bh) in a.0.iter().zip(&a.1).zip(&b.0).zip(&b.1) {
        let gap = (al - bh).max(bl - ah).max(0.0);
        sum += gap * gap;
    }
    sqrt(sum)
}

/// What [`holds`] finds of the strip between a tangent edge and the crossing.
enum Strip {
    /// Every other edge of the open face is clear of it.
    Clear,
    /// Edges may run into it: the faces beyond them, and the edges.
    Near(BTreeSet<FaceId>, BTreeSet<EdgeId>),
    /// An edge may run into it that has no face beyond it, or no enclosure.
    Cut,
}

/// Whether the open face `face` holds the strip between its tangent edge `e` (the edge of
/// `open_use`) and the crossing found `reach` from it: every point of that strip is within
/// `reach` of the edge, so the strip is clear of every other edge of the face that stays
/// farther than `reach` and the tolerance from the edge's box. Decided on boxes of control
/// points, from below:
///
/// - the face's own seam (both its uses on the face) bounds nothing;
/// - an edge that shares no vertex with `e` must be clear of it as a whole (a dome cut off
///   below the crossing, or split there into a second face, is not: the wall's offset would
///   be mated to a surface whose face ends before the crossing; where the second face is open
///   too and on the same surface, the two are joined before, `open_splits`);
/// - an edge that starts on `e` is a side of the strip (a slot's round end between its two
///   flat faces): its other end must be clear, unless it has the same wall beyond;
/// - another piece of the tangent edge ([`rim_pieces`]) bounds the strip of its own piece only,
///   whether it meets `e` or not: a whole rim in four pieces (the seams of the wall and of the
///   open face, and a split's two ends) has one across from each that does not. In a rim that a
///   notch breaks, a piece that does not meet `e` is still in the way, and so is any where the
///   kernel does not take such rims whole ([`crate::kernel::WholeRims`]).
///
/// [`Strip::Cut`] where an edge has no box, so the edge is bridged. An edge that is not clear
/// but has a face beyond it is [`Strip::Near`] with that face: where it is a wall whose inset
/// cuts the crossing off, the edge is no hindrance ([`super::opening_sides`]), nor where it is a
/// split that ends the rim ([`SplitAt::end_the_rim`]).
fn holds(
    k: &Kernel,
    b: &Brep,
    open_use: EdgeuseId,
    e: EdgeId,
    face: FaceId,
    reach: f64,
    tolerance: f64,
) -> Result<Strip> {
    let (Some(of_e), Some(faceuse)) = (edge_box(b, e)?, eu::faceuse(b, open_use)?) else {
        return Ok(Strip::Cut);
    };
    let wall = match eu::radial(b, open_use)? {
        Some(r) if r != open_use => eu::face(b, r)?,
        _ => None,
    };
    let rim = match wall {
        Some(wall) if k.whole_rims.taken() => rim_pieces(k, b, faceuse, e, face, wall)?,
        _ => BTreeSet::new(),
    };
    let (mut near, mut in_the_way) = (BTreeSet::new(), BTreeSet::new());
    let (e0, e1) = edge::start_end_vertices(b, e)?;
    let clear = reach + tolerance;
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        for u in loopuse::edgeuses(b, lu, None, None)? {
            let Some(g) = eu::edge(b, u)? else {
                continue;
            };
            if g == e {
                continue;
            }
            let beyond = match eu::radial(b, u)? {
                Some(r) if r != u => eu::face(b, r)?,
                _ => None,
            };
            if beyond == Some(face) {
                continue;
            }
            let mut clear_of_it = true;
            let ends = edge::start_end_vertices(b, g)?;
            let on_e = |v: Option<VertexId>| v.is_some() && (v == e0 || v == e1);
            if on_e(ends.0) || on_e(ends.1) {
                for v in [ends.0, ends.1] {
                    if on_e(v) {
                        continue;
                    }
                    let Some(v) = v else {
                        return Ok(Strip::Cut);
                    };
                    let p = vertex::point(b, v)?;
                    let at = ([p.x, p.y, p.z], [p.x, p.y, p.z]);
                    clear_of_it &= box_gap(&at, &of_e) > clear;
                }
            } else {
                let Some(of_g) = edge_box(b, g)? else {
                    return Ok(Strip::Cut);
                };
                clear_of_it = box_gap(&of_g, &of_e) > clear;
            }
            if !clear_of_it {
                // another piece of the tangent edge itself is no edge in the way: one that meets
                // `e` with the same wall beyond, or one of a rim that goes all the way round.
                // One on the wall elsewhere, past a notch, still is.
                let meets = beyond.is_some() && beyond == wall && (on_e(ends.0) || on_e(ends.1));
                if meets {
                    continue;
                }
                if rim.contains(&g) {
                    k.whole_rims.note();
                    continue;
                }
                match beyond {
                    Some(beyond) => near.insert(beyond),
                    None => return Ok(Strip::Cut),
                };
                in_the_way.insert(g);
            }
        }
    }
    Ok(if near.is_empty() {
        Strip::Clear
    } else {
        Strip::Near(near, in_the_way)
    })
}

/// The pieces of the rim that the edge `e` between the open face `face`, of face use `faceuse`,
/// and the wall `wall` is one of, where that rim goes all the way round: the edges between `face`
/// and that wall, or another face on the wall's surface, that `e` leads to from vertex to vertex.
/// Every edge at each of those vertices lies between those faces, as where a seam or a split of
/// the wall or the open face cuts the rim. None where another face comes in at one of them (a
/// notch, a flat, the next open face): the rim ends there, and the pieces past it would be
/// reached the long way round.
///
/// # Errors
///
/// Those of [`follow_rim`].
fn rim_pieces(
    k: &Kernel,
    b: &Brep,
    faceuse: FaceuseId,
    e: EdgeId,
    face: FaceId,
    wall: FaceId,
) -> Result<BTreeSet<EdgeId>> {
    follow_rim(k, b, faceuse, e, [face, wall], &mut |_, _, _| Ok(false))
}

/// Whether a rim may end at a vertex, asked with the piece of it that leads there, the vertex and
/// its edges.
type RimEnds<'a> = dyn FnMut(EdgeId, VertexId, &[EdgeId]) -> Result<bool> + 'a;

/// The edges between the open face `face`, of face use `faceuse`, and `wall`, or another face on
/// the wall's surface, that `e` leads to from vertex to vertex. Where an edge of another face comes
/// in at one of those vertices, `ends` says whether the rim may end there, asked with the piece
/// that leads to it, the vertex and its edges: none where it may not.
///
/// Bounds: no recursion; each round takes an edge of the face or is the last.
///
/// # Errors
///
/// Those of the topology, of the surfaces' comparison and of `ends`.
fn follow_rim(
    k: &Kernel,
    b: &Brep,
    faceuse: FaceuseId,
    e: EdgeId,
    [face, wall]: [FaceId; 2],
    ends: &mut RimEnds<'_>,
) -> Result<BTreeSet<EdgeId>> {
    let mut walls = BTreeSet::from([wall]);
    let mut beside = Vec::new();
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        for u in loopuse::edgeuses(b, lu, None, None)? {
            let Some(g) = eu::edge(b, u)? else {
                continue;
            };
            let beyond = match eu::radial(b, u)? {
                Some(r) if r != u => eu::face(b, r)?,
                _ => None,
            };
            let Some(beyond) = beyond.filter(|&f| f != face) else {
                continue;
            };
            if walls.contains(&beyond) || one_surface(k, b, beyond, wall)? {
                walls.insert(beyond);
                beside.push(g);
            }
        }
    }
    let mut pieces = BTreeSet::from([e]);
    let mut reached = vec![e];
    while let Some(from) = reached.pop() {
        let (start, end) = edge::start_end_vertices(b, from)?;
        for v in [start, end].into_iter().flatten() {
            let at = vertex::edges(b, v, None)?;
            let mut leads_on = true;
            for &x in &at {
                leads_on &= edge::faces(b, x, None)?
                    .iter()
                    .all(|f| *f == face || walls.contains(f));
            }
            if !leads_on && !ends(from, v, &at)? {
                return Ok(BTreeSet::new());
            }
            for x in at {
                if beside.contains(&x) && pieces.insert(x) {
                    reached.push(x);
                }
            }
        }
    }
    Ok(pieces)
}

/// What is asked of a split that ends the rim between an open face and a wall
/// (solidcraft#46125).
struct SplitAt<'a> {
    /// The open face.
    face: FaceId,
    /// The open faces that may go on past a split.
    open: &'a [FaceId],
    /// The sections along the rim, or a piece of it.
    section: &'a Section,
    inset: InsetOf<'a>,
    tolerance: f64,
}

impl SplitAt<'_> {
    /// Whether nothing is in the way of the strip along `e`, the edge of `open_use`, but the ends of
    /// its rim: every edge of `in_the_way` ([`Strip::Near`]) is a split of the open face that the
    /// rim ends at ([`Self::ends`]), or another piece of that rim.
    ///
    /// A split that ends the rim is a side of the strip. How far its other end is from `e` in a
    /// straight line says less: the top of a half ball is as far from the rim as the ball's radius,
    /// and for a wall of half that the crossing is too, though it lies well below
    /// (solidcraft#46125).
    ///
    /// # Errors
    ///
    /// Those of [`follow_rim`] and of [`Self::ends`].
    fn end_the_rim(
        &self,
        k: &Kernel,
        b: &Brep,
        open_use: EdgeuseId,
        e: EdgeId,
        in_the_way: &BTreeSet<EdgeId>,
    ) -> Result<bool> {
        let wall = match eu::radial(b, open_use)? {
            Some(r) if r != open_use => eu::face(b, r)?,
            _ => None,
        };
        let (Some(faceuse), Some(wall)) = (eu::faceuse(b, open_use)?, wall) else {
            return Ok(false);
        };
        let mut splits: BTreeSet<EdgeId> = BTreeSet::new();
        let mut ends = |piece: EdgeId, v: VertexId, edges: &[EdgeId]| -> Result<bool> {
            let found = self.ends(k, b, wall, piece, v, edges)?;
            splits.extend(&found);
            Ok(!found.is_empty())
        };
        let rim = follow_rim(k, b, faceuse, e, [self.face, wall], &mut ends)?;
        // (a rim with no end goes all the way round, and one that ends otherwise has no pieces)
        Ok(!rim.is_empty()
            && !splits.is_empty()
            && in_the_way
                .iter()
                .all(|g| splits.contains(g) || rim.contains(g)))
    }

    /// The splits of the open face that end its rim with `wall` at the vertex `v` of `piece`, a
    /// piece of it; `edges` are those at the vertex. None unless all of this holds there:
    ///
    /// - only the open face's surface and the wall's come to the vertex, and every other face on
    ///   the open face's surface is in `open` or a wall with an inset of its own;
    /// - beside the split no edge lies between two open faces. Where the wall ends at the split as
    ///   the open face does, and both go on open, nothing past it bounds the strip;
    /// - the split runs to the other side of the wall's offset ([`parted_by_the_offset`]), so it
    ///   meets the crossing, and it runs square to the rim ([`square_to`]), so it does where the
    ///   wall's offset ends. A dome split beside its axis runs past that point
    ///   (solidcraft#46154).
    ///
    /// # Errors
    ///
    /// Those of the topology, of the surfaces' comparison, of the insets and of the edges'
    /// enclosures.
    fn ends(
        &self,
        k: &Kernel,
        b: &Brep,
        wall: FaceId,
        piece: EdgeId,
        v: VertexId,
        edges: &[EdgeId],
    ) -> Result<Vec<EdgeId>> {
        let none = Ok(Vec::new());
        let mut splits = Vec::new();
        for &x in edges {
            let faces = edge::faces(b, x, None)?;
            let mut goes_on = false;
            for &f in &faces {
                if f == self.face || one_surface(k, b, f, wall)? {
                    continue;
                }
                let bounded = self.open.contains(&f) || (self.inset)(b, f)?.is_some();
                if !(bounded && one_surface(k, b, f, self.face)?) {
                    return none;
                }
                goes_on = true;
            }
            if goes_on && faces.contains(&self.face) {
                splits.push(x);
            } else if faces.len() > 1 && faces.iter().all(|f| self.open.contains(f)) {
                return none;
            }
        }
        for &split in &splits {
            let end = match edge::start_end_vertices(b, split)? {
                (Some(s), Some(z)) if s == v && z != v => z,
                (Some(s), Some(z)) if z == v && s != v => s,
                _ => return none,
            };
            if !(parted_by_the_offset(b, self.section, v, end, self.tolerance)?
                && square_to(b, piece, v, split, self.tolerance)?)
            {
                return none;
            }
        }
        Ok(splits)
    }
}

/// Whether the edge `split` from the vertex `v` lies in the plane square there to the edge `piece`,
/// which ends at `v` too: every control point of it within `tolerance` of that plane, and so the
/// whole edge (the convex hull property). `false` where either has no enclosure.
///
/// # Errors
///
/// Those of the edges' curves and of the vertex.
fn square_to(b: &Brep, piece: EdgeId, v: VertexId, split: EdgeId, tolerance: f64) -> Result<bool> {
    let interval = edge::interval(b, piece)?;
    let at = if edge::start_end_vertices(b, piece)?.0 == Some(v) {
        interval.min()
    } else {
        interval.max()
    };
    let (Some(curve), Some(pieces)) = (edge_nurbs(b, piece)?, edge_pieces(b, split)?) else {
        return Ok(false);
    };
    let Some((_, along)) = point_and_tangent(&curve, Ivl::from(at))? else {
        return Ok(false);
    };
    let pace = along.dot(along).v.lo;
    if !(pace.is_finite() && pace > 0.0) {
        return Ok(false);
    }
    let foot = Dv::constant(vertex::point(b, v)?);
    for points in &pieces {
        let Some(points) = euclidean(points) else {
            return Ok(false);
        };
        for (p, err) in points {
            let off = Dv::constant(p).sub(foot).dot(along).v;
            let most = (tolerance - err) * sqrt(pace);
            if !(off.hi <= most && off.lo >= -most) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// One piece of the edge ([`opening_crossing`]): the line `trace` gives through each of its
/// points meets `target` at a root on the open face's side, `into` the direction into that
/// face across the edge (not unit). A value where a root is certified more than `tolerance`
/// inside that side for every parameter of the piece: the farthest such root's distance from
/// the edge point, by its mean-value form about the piece's middle. Apart where every root
/// is certified on the other side or off the nappe, or the line passes `target` by; unknown
/// otherwise.
fn piece(
    over: (Dv, Dv),
    mid: (Dv, Dv),
    dt: Ivl,
    trace: &dyn Fn(Dv, Dv) -> Option<Trace>,
    target: &Implicit,
    into: &dyn Fn(Dv, Dv) -> Option<Dv>,
    tolerance: f64,
) -> PieceBound {
    let at = |(p, t): (Dv, Dv)| {
        let line = trace(p, t)?;
        let q = along_line(target, &line)?;
        Some((line, q))
    };
    let (Some((line, q)), Some((mline, mq)), Some(w)) = (at(over), at(mid), into(over.0, over.1))
    else {
        return PieceBound::Unknown;
    };
    let q = q.centred(&mq, dt);
    let (positive, which) = match plan_of(&line, &q, target, tolerance) {
        Plan::Roots { positive, roots } => (positive, roots),
        Plan::Apart => return PieceBound::Apart,
        Plan::Touch | Plan::Cover | Plan::Unknown => return PieceBound::Unknown,
    };
    // the length of `into`, from above: the side is measured along its unit direction
    let scale = w.dot(w).v.hi.max(0.0);
    let scale = round_up(sqrt(scale));
    if !(scale.is_finite() && scale > 0.0) {
        return PieceBound::Unknown;
    }
    let (taus, mtaus) = (roots(&q, positive), roots(&mq, positive));
    let (unit, munit) = (line.u.dot(line.u), mline.u.dot(mline.u));
    let mut upper: Option<f64> = None;
    let mut lower = 0.0_f64;
    let mut undecided = which.len() < 2;
    for &i in &which {
        let (Some(tau), Some(mtau)) = (
            taus.get(i).copied().flatten(),
            mtaus.get(i).copied().flatten(),
        ) else {
            return PieceBound::Unknown;
        };
        let side = line.x0.add(line.u.scale(tau)).sub(over.0).dot(w).v;
        if side.hi <= 0.0 {
            // on the wall's own side of the edge: no crossing inside the open face
            continue;
        }
        if side.lo <= tolerance * scale {
            undecided = true;
            continue;
        }
        let far = mean_value(
            line.foot2 + tau * tau * unit,
            mline.foot2 + mtau * mtau * munit,
            dt,
        );
        if !far.hi.is_finite() {
            return PieceBound::Unknown;
        }
        let far = round_up(sqrt(far.hi.max(0.0)));
        upper = Some(upper.map_or(far, |u| u.max(far)));
        let near = (mline.foot2 + mtau * mtau * munit).v.lo.max(0.0);
        lower = lower.max(sqrt(near));
    }
    match upper {
        Some(upper) => PieceBound::Value {
            upper,
            lower: lower.min(upper),
            crosses: true,
        },
        None if undecided => PieceBound::Unknown,
        None => PieceBound::Apart,
    }
}

/// The normal sections of a tangent edge between an open face and a wall: the edge's curve, the
/// open face's surface, the wall's offset, and which way the open face lies.
pub(super) struct Section {
    cn: NurbsCurve,
    /// For an arc, the rest of its circle, on from the curve's last point to its first.
    rest: Option<NurbsCurve>,
    interval: Extent1d,
    moved: Exact,
    target: Implicit,
    sign: Di,
}

impl Section {
    /// The sections along the edge of `open_use`, whose wall has the offset `moved`; `None`
    /// where they are not decided: a surface of a class not decided here, a flat open face, or
    /// the open face's side of the edge not told at its middle.
    ///
    /// # Errors
    ///
    /// Those of [`opening_crossing`].
    pub(super) fn of(
        k: &Kernel,
        b: &mut Brep,
        open_use: EdgeuseId,
        moved: &Surface,
    ) -> Result<Option<Self>> {
        let tolerance = b.tolerance();
        let (Some(e), Some(face)) = (eu::edge(b, open_use)?, eu::face(b, open_use)?) else {
            return Ok(None);
        };
        let interval = edge::interval(b, e)?;
        let middle = interval.evaluate(0.5);
        // the open face's own side of the edge, at the edge's middle
        let binormal = eu3::evaluate_binormal(
            k,
            b,
            open_use,
            middle,
            false,
            &eu3::BinormalOptions::default(),
        )?
        .binormal;
        if !(binormal.x.is_finite() && binormal.y.is_finite() && binormal.z.is_finite()) {
            return Ok(None);
        }
        let Some(open) = face2::surface(b, face)? else {
            return Ok(None);
        };
        let (Some(open), Some(moved)) = (
            exact_class(k, open, tolerance)?,
            exact_class(k, moved, tolerance)?,
        ) else {
            return Ok(None);
        };
        let Some(cn) = edge_nurbs(b, e)? else {
            return Ok(None);
        };
        // a flat open face is met by no wall straight across the edge: its offset is parallel
        let Exact::Quadric(target) = open else {
            return Ok(None);
        };
        // which way round `n × t` points into the open face: decided once, at the middle
        let Some((pm, tm)) = point_and_tangent(&cn, Ivl::from(middle))? else {
            return Ok(None);
        };
        let Some(across) = quadric::gradient(&target, pm).map(|n| n.cross(tm)) else {
            return Ok(None);
        };
        let across =
            crate::geom::vector3d::Vec3::new(across.x.v.mid(), across.y.v.mid(), across.z.v.mid());
        let along = across.dot(binormal);
        // the binormal is across the edge in the open surface's tangent plane, as `n × t` is
        if !(along.is_finite() && along.abs() > 0.5 * across.length() * binormal.length()) {
            return Ok(None);
        }
        let sign = Di::constant(if along > 0.0 { 1.0 } else { -1.0 });
        match moved {
            Exact::Plane(_) | Exact::Quadric(Implicit::Cone { .. }) => Ok(Some(Self {
                rest: rest_of_circle(k, b, e, &cn, tolerance)?,
                cn,
                interval,
                moved,
                target,
                sign,
            })),
            Exact::Quadric(_) | Exact::Net(_) | Exact::Torus(_) => Ok(None),
        }
    }

    /// The edge's parameters.
    pub(super) const fn interval(&self) -> Extent1d {
        self.interval
    }

    /// The open face's surface.
    pub(super) const fn target(&self) -> &Implicit {
        &self.target
    }

    /// The wall's offset.
    pub(super) const fn moved(&self) -> &Exact {
        &self.moved
    }

    /// The edge's curve, or (`past`) the rest of its circle.
    pub(super) const fn curve(&self, past: bool) -> Option<&NurbsCurve> {
        if past {
            self.rest.as_ref()
        } else {
            Some(&self.cn)
        }
    }

    /// The line of the wall's offset straight across the edge at the point `p` with the
    /// tangent `t`.
    pub(super) fn trace(&self, p: Dv, t: Dv) -> Option<Trace> {
        match &self.moved {
            Exact::Plane(plane) => plane_trace(p, t, plane.point, plane.raw),
            Exact::Quadric(cone) => ruling(p, cone),
            Exact::Net(_) | Exact::Torus(_) => None,
        }
    }

    /// The direction into the open face across the edge there (not unit).
    pub(super) fn open_side(&self, p: Dv, t: Dv) -> Option<Dv> {
        quadric::gradient(&self.target, p).map(|n| n.cross(t).scale(self.sign))
    }
}

/// Where the curve `cn` of edge `e` is an arc of a circle, the rest of that circle: on from the
/// arc's last point, the way the arc runs, to its first. It is the arc's own circle, with its
/// placement and radius, over the angles the arc leaves out, and is proved to go on from the arc
/// within `tolerance` at both ends and the same way round. `None` where it is not, for another
/// curve, and for a whole circle.
///
/// What the certificate reads of it ([`super::opening_sides`]) carries no error of its own: a
/// point of the crossing is where a line of the wall's offset meets the open face's surface, so
/// it lies on both, wherever near the circle the line was drawn from.
///
/// # Errors
///
/// Those of the curves' enclosures; a failure to make the rest is `None`.
fn rest_of_circle(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    cn: &NurbsCurve,
    tolerance: f64,
) -> Result<Option<NurbsCurve>> {
    let Some(CurveKind::Ellipse(arc)) = edge::curve(b, e)?.map(Curve::kind) else {
        return Ok(None);
    };
    let (start, end) = (arc.start_angle_deg(), arc.end_angle_deg());
    let round = arc.radius_x.to_bits() == arc.radius_y.to_bits();
    let left = 360.0 - (end - start);
    if !(round && start < end && left > k.tolerances.ang_tol_deg) {
        return Ok(None);
    }
    let made = Ellipse::create_canonical_circle(
        k,
        arc.position(),
        arc.radius_x,
        Some(&Extent1d::from_min_max(end, start + 360.0)),
        Some(arc.inside_out()),
    );
    let Some(made) = crate::error::ignored(made)? else {
        return Ok(None);
    };
    let Some(rest) = crate::error::ignored(NurbsCurve::of(made.base()))? else {
        return Ok(None);
    };
    let ends = |curve: &NurbsCurve| -> Result<Option<[(Dv, Dv); 2]>> {
        let (Some(&first), Some(&last)) = (curve.u.get(curve.p), curve.u.get(curve.n)) else {
            return Ok(None);
        };
        let first = point_and_tangent(curve, Ivl::from(first))?;
        let last = point_and_tangent(curve, Ivl::from(last))?;
        Ok(first.zip(last).map(|(first, last)| [first, last]))
    };
    let (Some([first, last]), Some([from, to])) = (ends(cn)?, ends(&rest)?) else {
        return Ok(None);
    };
    let goes_on = |(p, t): (Dv, Dv), (q, u): (Dv, Dv)| {
        let gap = q.sub(p);
        gap.dot(gap).v.hi <= tolerance * tolerance && t.dot(u).v.lo > 0.0
    };
    Ok((goes_on(last, from) && goes_on(to, first)).then_some(rest))
}

/// A certified crossing of a wall's offset with the open face's surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::offset) struct Crossing {
    /// Its largest distance from the edge, certified from above.
    pub(in crate::offset) reach: f64,
    /// Whether the open face holds it.
    pub(in crate::offset) held: Held,
}

/// Whether an open face holds a wall's crossing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::offset) enum Held {
    /// Its other edges are clear of the strip up to it ([`holds`]).
    Clear,
    /// The walls beyond the tangent edge's ends cut it off there
    /// ([`super::opening_sides::cut_off_at_both_ends`]).
    CutOff,
    /// Nothing but the splits at the rim's ends and the rim's other pieces is in the way of that
    /// strip ([`SplitAt::end_the_rim`]). Said only where the kernel asks for such rims
    /// ([`crate::kernel::SplitRims`]).
    BySplits,
    /// Not proved either way: the edge is bridged.
    No,
}

/// Whether the surface `moved`, the offset of the wall beside the open face of edge use
/// `open_use`, run straight on across the edge, crosses that face's surface on the open
/// face's side all along the edge (module docs): the certified largest distance from the
/// edge of the crossing, or `None` where the crossing is not certified (the wall's offset
/// has no straight lines across the edge, they never meet the open surface there or meet
/// it only within the body's tolerance of the edge, the surfaces are of classes not decided
/// here, a piece stayed undecided under the caps, or the open face does not hold the strip
/// up to the crossing: [`holds`], and the insets `inset` gives of the walls beyond the
/// edge's ends do not cut the crossing off, [`cut_off_at_both_ends`]). The last is a crossing
/// that is not [`Crossing::held`].
///
/// `open` are the open faces that may take the crossing on from this one past a split
/// ([`Held::BySplits`]), each holding the strip of its own pieces of the rim: all the shell keeps
/// open, or none where the question is whether this face holds it alone.
///
/// # Errors
///
/// Those of the surfaces' exact classes ([`exact_class`]), of the edge use's binormal, of
/// the edge's enclosures and of `inset`; a cancel; [`crate::error::SolidError::NotFound`] for
/// a dangling id.
pub(in crate::offset) fn opening_crossing(
    k: &Kernel,
    b: &mut Brep,
    open_use: EdgeuseId,
    moved: &Surface,
    open: &[FaceId],
    inset: InsetOf<'_>,
) -> Result<Option<Crossing>> {
    let tolerance = b.tolerance();
    let (Some(e), Some(face)) = (eu::edge(b, open_use)?, eu::face(b, open_use)?) else {
        return Ok(None);
    };
    let Some(section) = Section::of(k, b, open_use, moved)? else {
        return Ok(None);
    };
    let trace = |p: Dv, t: Dv| section.trace(p, t);
    let into = |p: Dv, t: Dv| section.open_side(p, t);
    let f = |over: (Dv, Dv), mid: (Dv, Dv), dt: Ivl| {
        k.check_cancelled(OP)?;
        Ok(piece(
            over,
            mid,
            dt,
            &trace,
            &section.target,
            &into,
            tolerance,
        ))
    };
    let found = interval_maximum(
        k,
        &section.cn,
        section.interval,
        &f,
        tolerance,
        Slack::Tolerance,
    )?;
    let reach = match found {
        Some((reach, false, true)) if reach.is_finite() => reach,
        _ => return Ok(None),
    };
    let held = match holds(k, b, open_use, e, face, reach, tolerance)? {
        Strip::Clear => Held::Clear,
        Strip::Near(near, _) if cut_off_at_both_ends(k, b, open_use, moved, &near, inset)? => {
            Held::CutOff
        }
        Strip::Near(_, in_the_way) if k.split_rims.sought() => {
            let at = SplitAt {
                face,
                open,
                section: &section,
                inset,
                tolerance,
            };
            match crate::error::ignored(at.end_the_rim(k, b, open_use, e, &in_the_way))? {
                Some(true) => Held::BySplits,
                _ => Held::No,
            }
        }
        Strip::Near(..) | Strip::Cut => Held::No,
    };
    Ok(Some(Crossing { reach, held }))
}

/// An edge where a wall of a shell runs smoothly into a face it keeps open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::offset) struct SmoothOpening {
    /// The open face's use of the edge.
    pub(in crate::offset) open_use: EdgeuseId,
    /// The edge.
    pub(in crate::offset) edge: EdgeId,
    /// The open face.
    pub(in crate::offset) open: FaceId,
    /// The wall.
    pub(in crate::offset) wall: FaceId,
}

/// The edges of `b` between a face of `open` and one outside it that is tangent to it there,
/// within `tangency` degrees: each edge once, in the order of `open`.
///
/// # Errors
///
/// Those of the tangency test; [`crate::error::SolidError::NotFound`] for a dangling id.
pub(in crate::offset) fn smooth_openings(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    tangency: f64,
) -> Result<Vec<SmoothOpening>> {
    let mut seen: BTreeSet<EdgeId> = BTreeSet::new();
    let mut found = Vec::new();
    for &face in open {
        let (primary, mate) = face2::faceuses(b, face)?;
        for faceuse in [primary, mate].into_iter().flatten() {
            for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
                for open_use in loopuse::edgeuses(b, lu, None, None)? {
                    let Some(e) = eu::edge(b, open_use)? else {
                        continue;
                    };
                    let wall = match eu::radial(b, open_use)? {
                        Some(r) if r != open_use => eu::face(b, r)?,
                        _ => None,
                    };
                    let Some(wall) = wall else {
                        continue;
                    };
                    if wall == face || open.contains(&wall) || !seen.insert(e) {
                        continue;
                    }
                    if eu2::is_tangent_sector(k, b, open_use, tangency, false, true)? {
                        found.push(SmoothOpening {
                            open_use,
                            edge: e,
                            open: face,
                            wall,
                        });
                    }
                }
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;

    fn mid(v: Dv) -> [f64; 3] {
        [v.x.v.mid(), v.y.v.mid(), v.z.v.mid()]
    }

    fn near(got: [f64; 3], want: [f64; 3]) -> bool {
        got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12)
    }

    /// The ruling of the cylinder r 4 about z in the meridian half-plane of (5, 0, 10) is
    /// the line x = 4, y = 0: its foot (4, 0, 10) is 1 from the point, and it runs along z.
    #[test]
    fn a_cylinders_ruling_is_the_line_beside_the_point() {
        let cylinder = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 4.0,
            tan_angle: 0.0,
        };
        let line = ruling(Dv::constant(Vec3::new(5.0, 0.0, 10.0)), &cylinder).unwrap();
        assert!(near(mid(line.x0), [4.0, 0.0, 10.0]), "{:?}", mid(line.x0));
        assert!(near(mid(line.u), [0.0, 0.0, 1.0]), "{:?}", mid(line.u));
        assert!(line.foot2.v.lo <= 1.0 && 1.0 <= line.foot2.v.hi);
        // it meets the sphere r 5 about (0, 0, 10) at z = 7 and z = 13: tau = -3, 3
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 10.0),
            radius: 5.0,
        };
        let q = along_line(&sphere, &line).unwrap();
        let Plan::Roots {
            positive,
            roots: which,
        } = plan_of(&line, &q, &sphere, 1e-6)
        else {
            panic!("the ruling crosses the sphere");
        };
        let mut taus: Vec<f64> = roots(&q, positive)
            .into_iter()
            .flatten()
            .map(|t| t.v.mid())
            .collect();
        taus.sort_by(f64::total_cmp);
        assert_eq!(which.len(), 2);
        assert!(
            matches!(taus.as_slice(), [a, b] if (a + 3.0).abs() < 1e-12 && (b - 3.0).abs() < 1e-12),
            "{taus:?}"
        );
    }

    /// Two boxes 3 apart along x and 4 along z are 5 apart; boxes that overlap are 0 apart.
    #[test]
    fn the_gap_between_boxes_is_their_nearest_distance() {
        let a = ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        let b = ([4.0, 0.5, 5.0], [6.0, 2.0, 7.0]);
        assert!((box_gap(&a, &b) - 5.0).abs() < 1e-15 && (box_gap(&b, &a) - 5.0).abs() < 1e-15);
        let c = ([0.5, 0.5, 0.5], [3.0, 3.0, 3.0]);
        assert!(box_gap(&a, &c).abs() < 1e-15);
    }

    /// A cone's ruling: the cone r 2 at z = 0 widening by 1 per unit of z, about z. Beside
    /// the point (3, 0, 0) its ruling runs through (2, 0, 0) along (1, 0, 1) / sqrt 2; the
    /// point's foot on it is (2.5, 0, 0.5), sqrt 0.5 away. No ruling on the axis, where the
    /// meridian is not defined, nor for a sphere.
    #[test]
    fn a_cones_ruling_runs_along_its_slope() {
        let cone = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 2.0,
            tan_angle: 1.0,
        };
        let line = ruling(Dv::constant(Vec3::new(3.0, 0.0, 0.0)), &cone).unwrap();
        assert!(near(mid(line.x0), [2.5, 0.0, 0.5]), "{:?}", mid(line.x0));
        let s = 0.5_f64.sqrt();
        assert!(near(mid(line.u), [s, 0.0, s]), "{:?}", mid(line.u));
        assert!((line.foot2.v.mid() - 0.5).abs() < 1e-12);
        assert!(ruling(Dv::constant(Vec3::new(0.0, 0.0, 1.0)), &cone).is_none());
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 0.0),
            radius: 1.0,
        };
        assert!(ruling(Dv::constant(Vec3::new(3.0, 0.0, 0.0)), &sphere).is_none());
    }
}

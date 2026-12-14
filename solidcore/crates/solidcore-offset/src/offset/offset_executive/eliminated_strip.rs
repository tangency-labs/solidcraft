//! Not upstream: a plane strip between two plane faces (a chamfer) whose inset is empty,
//! taken out of the offset with its two neighbours' offsets mated across it.
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`rails`] | none |
//! | [`band`] | none |
//!
//! **The event.** A plane face P of one loop, each edge shared with one other face,
//! has two edges (its rails) on plane faces N1 and N2, both convex, the three planes
//! parallel to one direction: a chamfer between N1 and N2. Inset by d, P' is bounded by the lines L1 = P' ∩ N1' and
//! L2 = P' ∩ N2', parallel to the rails, and holds the points of its plane between them.
//! Each line moves towards the other at a constant rate, so at one distance they meet and
//! past it they have changed sides: no point of P' lies between them, whatever the strip's
//! ends do, and P' is empty. In the section across the strip this is the edge event of the
//! straight skeleton's wavefront (Aichholzer et al. 1995: "an edge shrinks to zero, making
//! its neighboring edges adjacent now"), an edge of a polyhedron's wavefront between two
//! face planes shrinking to nothing (Barequet et al. 2008): past it N1' and N2' meet each
//! other directly along N1' ∩ N2', as they would had the edge between N1 and N2 never been
//! chamfered.
//!
//! **How it is decided**, from the three planes alone, before anything is built. The planes
//! are parallel to the rail, so with unit outward normals n = a n1 + b n2, and the strip is
//! a chamfer of the wedge of N1 and N2 only where a > 0 and b > 0: n between n1 and n2, the
//! ridge N1 ∩ N2 outside P. (A base between two flanks that lean towards each other has
//! a < 0 and b < 0: the flanks' ridge is on the far side of the body, the base's inset is
//! not what closes, and it is no such strip.) Only with a and b positive does the half-space
//! of P' hold the wedge of N1' and N2' once their ridge is in it. Every point r of
//! the ridge N1' ∩ N2' then has n · r = a (n1 · o1 - d) + b (n2 · o2 - d) (o1, o2 points of
//! N1 and N2), and the ridge stands
//! `h(d) = a n1 · (o1 - o) + b n2 · (o2 - o) - d (a + b - 1)` outside P' (o a point of P):
//! linear in d, and the same all along the ridge. Where h(d) <= 0 the ridge is on P' or on
//! its material side, L1 and L2 have met or changed sides, and P' is empty. The strip is
//! eliminated where h(d) is at most the body's tolerance: left out up to there, the cavity
//! passes P' by at most the tolerance, at the ridge. (The distance of L1 from N2' does not
//! bound that: between neighbours nearly parallel to each other the ridge is far from P'
//! while L1 is still close to N2'.) The rails are convex where each lies inside the other
//! neighbour's material half-space at d = 0: a point x of P ∩ N1 has `n2 · (x - o2) < 0`,
//! and the same with N1 and N2 exchanged.
//!
//! N1 and N2 must not be parallel within the tangency tolerance: between parallel walls
//! (a rib's top) N1' ∩ N2' does not exist, and that event is the walls meeting across the
//! rib, not this one.
//!
//! **What is built.** The face joins the executive's collapsed faces: it gets no offset
//! face, its rails' offsets on N1' and N2' are mated across it and its end edges squeezed
//! out, as for a round inset by its radius or more.
//! Where another bevel clips an end, the straight-edged strip can have more than four edges.
//! Its rails are the unique edge pair that bounds the trimmed loop and whose offset
//! wedge lies inside the strip's inset over the body's box.
//! An end on a surviving face can leave an edge on a rail neighbour's inset. The ordinary
//! offset merge clips that end run along the intersection of the two surviving planes.
//!
//! **Bands of revolution** (solidcraft#29963). A plane square to an axis, a cylinder and a
//! cone about it are the revolutions of lines of the half-plane (r, z) through the axis, r
//! the distance from it and z the height along it, and inset by d each is the revolution of
//! its line moved d in that half-plane, as long as the line's part in question stays at
//! r > 0. A face P on such a surface whose edges but its seams lie on two faces N1 and N2 of
//! such surfaces about the same axis (a cylinder's rim chamfer: a cone between the top and
//! the side) is a band between two circles, and P' is bounded by the circles P' ∩ N1' and
//! P' ∩ N2': the points where the moved lines cross. That is the section of the strip above
//! at every angle round the axis, so the event is the same edge event and it is decided the
//! same way, on the three meridian lines in place of the three planes ([`band`]): the two
//! circles convex, and the ridge N1' ∩ N2', now a circle, on P' or on its material side,
//! h(d) at most the tolerance. The circles of P and the ridge at 0 and at d must stand more
//! than the tolerance off the axis (the ridge moves on a line of the half-plane, so then it
//! does all the way). The band's sides are then mated arc by arc
//! (`OffsetExecutive::eliminate_closed_bands`).
//!
//! **Sectors of a band** (solidcraft#31609). Where the chamfer between a side and a bottom
//! runs on round a rounded corner, the corner's piece is a sector of such a cone: one loop of
//! four edges, two opposite arcs on N1 (the corner's cylinder) and N2 (the bottom), and two
//! ends on the plane strips beside it. Its section is the band's, so it closes at the same
//! distance as the strips, and it is mated and its ends squeezed out as theirs are
//! ([`rails`]). Unlike a whole band's neighbours, a sector's need not meet each other: once
//! the lines' part between N1' and N2' is empty, so is any part of it off the axis, and where
//! the ridge has passed the axis N1, a cylinder, has no inset. Then nothing is mated along
//! the sector's arcs: the planes beside N1 are mated across it and the arc on N2 shrinks to
//! their corner.
//!
//! Deviations: none (no upstream counterpart). No recursion.
//!
//! References: O. Aichholzer, F. Aurenhammer, D. Alberts, B. Gärtner, "A novel type of
//! skeleton for polygons", J. UCS 1(12) (1995) 752–761; G. Barequet, D. Eppstein,
//! M. T. Goodrich, A. Vaxman, "Straight skeletons of three-dimensional polyhedra",
//! Proc. ESA 2008, LNCS 5193, 148–160.

use std::collections::{BTreeMap, BTreeSet};

use super::consumed::{plane, Plane};
use super::p1::OffsetExecutive;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::query::api_queries::{brep_bounding_box, edge_bounding_box};
use crate::surface::implicit::AnalyticSupport;
use crate::topology::brep::local_operation::Meridian;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu, p2 as eu2};
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};
use solidcore_kernel::eval::ray_tensor::{curve_value, Interval};

const OP: &str = "offset::eliminated_strip";

/// Where the rail of `p` on `near` stands from `far`: the signed distance of the line
/// P ∩ `near` from `far`'s plane, negative on its material side. `None` where P and `near`
/// are parallel or the value is not finite.
fn rail_from(p: Plane, near: Plane, far: Plane) -> Option<f64> {
    let c = p.normal.dot(near.normal);
    let along = near.normal - p.normal * c;
    let across = 1.0 - c * c;
    if across.is_nan() || across <= 0.0 {
        return None;
    }
    // a point of P ∩ `near`: P's origin moved within P onto `near`
    let x = p.origin + along * (near.normal.dot(near.origin - p.origin) / across);
    let value = far.normal.dot(x - far.origin);
    value.is_finite().then_some(value)
}

/// Positive weights for the strip's normal in the span of its neighbours' normals.
fn wedge_weights(p: Plane, n1: Plane, n2: Plane) -> Option<[f64; 2]> {
    let g = n1.normal.dot(n2.normal);
    let across = 1.0 - g * g;
    if across.is_nan() || across <= 0.0 {
        return None;
    }
    let (c1, c2) = (p.normal.dot(n1.normal), p.normal.dot(n2.normal));
    // n = a n1 + b n2
    let a = (c1 - g * c2) / across;
    let b = (c2 - g * c1) / across;
    (a.is_finite() && b.is_finite() && a > 0.0 && b > 0.0).then_some([a, b])
}

/// `h(d)` of the module notes: how far the ridge N1' ∩ N2' of the insets by `d` of `n1` and
/// `n2` stands outside the inset of `p`, negative on its material side. `None` where N1 and
/// N2 are parallel, where the normal of `p` is not strictly between theirs, or the value is
/// not finite.
fn ridge_outside(p: Plane, n1: Plane, n2: Plane, d: f64) -> Option<f64> {
    let [a, b] = wedge_weights(p, n1, n2)?;
    let value = a * n1.normal.dot(n1.origin - p.origin) + b * n2.normal.dot(n2.origin - p.origin)
        - d * (a + b - 1.0);
    value.is_finite().then_some(value)
}

fn plane_pair_closes(strip: Plane, n1: Plane, n2: Plane, d: f64, tol: f64, parallel: f64) -> bool {
    let cross = n1.normal.cross(n2.normal);
    strip.normal.dot(cross).abs() <= gamma(64)
        && cross.length() > parallel
        && rail_from(strip, n1, n2).is_some_and(|r| r < -tol)
        && rail_from(strip, n2, n1).is_some_and(|r| r < -tol)
        && ridge_outside(strip, n1, n2, d).is_some_and(|r| r <= tol)
}

fn coords(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn coordinate_box(x: f64, error: f64) -> Interval {
    Interval::point(x).add(Interval {
        lo: -error,
        hi: error,
    })
}

fn point_box(p: Point3, error: f64) -> [Interval; 3] {
    coords(p).map(|x| coordinate_box(x, error))
}

fn position_box(extent: Extent3d) -> [Interval; 3] {
    let (min, max) = (extent.min(), extent.max());
    let interval = |lo, hi| Interval { lo, hi };
    [
        interval(min.x, max.x),
        interval(min.y, max.y),
        interval(min.z, max.z),
    ]
}

fn plane_value(p: Plane, point: [Interval; 3]) -> Interval {
    coords(p.normal)
        .into_iter()
        .zip(coords(p.origin))
        .zip(point)
        .fold(Interval::ZERO, |sum, ((normal, origin), x)| {
            sum.add(Interval::point(normal).mul(x.sub(Interval::point(origin))))
        })
}

fn line_trim(b: &Brep, e: EdgeId) -> Result<Option<[(Point3, f64); 2]>> {
    let Some(CurveKind::Line(line)) = edge::curve(b, e)?.map(Curve::kind) else {
        return Ok(None);
    };
    Ok(line.segment_over(&edge::interval(b, e)?))
}

/// Bound the strip's plane value by a nonnegative combination of the two rails' values.
/// Interval arithmetic retains the normal component along the ridge, even on a long body
/// whose three normals are coplanar only to rounding.
fn wedge_closes_in_box(p: Plane, n1: Plane, n2: Plane, d: f64, bounds: Extent3d, tol: f64) -> bool {
    let Some([a, b]) = wedge_weights(p, n1, n2) else {
        return false;
    };
    let (a, b, d) = (Interval::point(a), Interval::point(b), Interval::point(d));
    let origin = point_box(p.origin, 0.0);
    let at_origin = d
        .sub(a.mul(plane_value(n1, origin).add(d)))
        .sub(b.mul(plane_value(n2, origin).add(d)));
    let residual = coords(p.normal)
        .into_iter()
        .zip(coords(n1.normal))
        .zip(coords(n2.normal));
    let domain = position_box(bounds).into_iter().zip(origin);
    let upper = residual
        .zip(domain)
        .fold(at_origin, |sum, (((n, x), y), (span, at))| {
            let slope = Interval::point(n)
                .sub(a.mul(Interval::point(x)))
                .sub(b.mul(Interval::point(y)));
            sum.add(slope.mul(span.sub(at)))
        });
    upper.hi <= tol
}

/// A planar chamfer whose end was cut by other faces can keep its two rails even when
/// the loop is no longer a quadrilateral. Check both ends of each straight trim.
fn clipped_plane_rails(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    uses: &[EdgeuseId],
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<Eliminated>> {
    let Some(strip) = plane(b, p)? else {
        return Ok(None);
    };
    let mut trim_ends = Vec::new();
    let mut candidates = Vec::new();
    for &u in uses {
        k.check_cancelled(OP)?;
        let Some((id, adjacent)) = neighbour(b, p, u)? else {
            return Ok(None);
        };
        let Some(segment) = line_trim(b, id)? else {
            return Ok(None);
        };
        trim_ends.extend(segment.map(|(point, error)| point_box(point, error)));
        if unmoved.contains(&adjacent) {
            continue;
        }
        let Some(rail) = plane(b, adjacent)? else {
            continue;
        };
        if !eu2::is_tangent_sector(k, b, u, tan_tol_deg, false, true)? {
            candidates.push((id, rail));
        }
    }
    let tol = b.tolerance();
    let parallel = det::sin(tan_tol_deg.to_radians());
    let mut eligible = Vec::new();
    for (id, rail) in candidates {
        let mut inside = true;
        for &point in &trim_ends {
            k.check_cancelled(OP)?;
            let in_halfspace = plane_value(rail, point).hi <= tol;
            if !in_halfspace {
                inside = false;
                break;
            }
        }
        if inside {
            eligible.push((id, rail));
        }
    }
    let mut result = None;
    let mut bounds = None;
    for (i, &(e1, n1)) in eligible.iter().enumerate() {
        for &(e2, n2) in eligible.iter().skip(i + 1) {
            k.check_cancelled(OP)?;
            if !plane_pair_closes(strip, n1, n2, d, tol, parallel) {
                continue;
            }
            let domain = if let Some(input) = bounds {
                input
            } else {
                if !crate::topology::brep::p2::is_manifold_solid(b)? {
                    return Ok(None);
                }
                let input = brep_bounding_box(k, b, false)?;
                bounds = Some(input);
                input
            };
            if !wedge_closes_in_box(strip, n1, n2, d, domain, tol) {
                continue;
            }
            if result.is_some() {
                return Ok(None);
            }
            result = Some(Eliminated::Mated([e1, e2]));
        }
    }
    Ok(result)
}

/// The face beyond edge use `u` of face `p`, where its edge lies on `p` and that one other
/// face only.
fn neighbour(b: &Brep, p: FaceId, u: EdgeuseId) -> Result<Option<(EdgeId, FaceId)>> {
    let Some(e) = eu::edge(b, u)? else {
        return Ok(None);
    };
    let faces = edge::faces(b, e, None)?;
    let [f, g] = faces.as_slice() else {
        return Ok(None);
    };
    let n = if *f == p { *g } else { *f };
    Ok((n != p && (*f == p || *g == p)).then_some((e, n)))
}

/// Whether face `f` lies on a cylinder.
fn is_cylinder(b: &Brep, f: FaceId) -> Result<bool> {
    let support = face2::surface(b, f)?.and_then(AnalyticSupport::of);
    Ok(matches!(support, Some(AnalyticSupport::Cylinder { .. })))
}

/// What an inset makes of a strip ([`rails`]) that is empty between its rails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Eliminated {
    /// The neighbours' offsets meet across it: mated along these rails.
    Mated([EdgeId; 2]),
    /// A sector on a cylinder as thin as the wall, which has no offset either: the corner is
    /// its other neighbours', and no edge runs along the strip's rails.
    WithItsCylinder,
}

/// A mapped edge on the face at the end of an eliminated planar strip, together with the
/// surviving rail faces that could bound it.
struct StripEnd {
    points: [Point3; 2],
    trim: EndTrim,
    normal: Vec3,
    rails: Vec<FaceId>,
}

enum EndTrim {
    Segment([[Interval; 3]; 2]),
    CurveBox([Interval; 3]),
}

impl EndTrim {
    fn boxes(&self) -> &[[Interval; 3]] {
        match self {
            Self::Segment(ends) => ends,
            Self::CurveBox(bounds) => std::slice::from_ref(bounds),
        }
    }
}

fn end_trim(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<EndTrim>> {
    if let Some(curve) = edge::curve(b, e)? {
        match curve.kind() {
            CurveKind::Line(line) => {
                let interval = edge::interval(b, e)?;
                let at = |t| {
                    let [x, y, z] = coords(line.evaluate_point(t));
                    let [dx, dy, dz] = line.point_coordinate_errors(t)?;
                    Some([(x, dx), (y, dy), (z, dz)].map(|(p, err)| coordinate_box(p, err)))
                };
                return Ok(at(interval.min())
                    .zip(at(interval.max()))
                    .map(|(a, b)| EndTrim::Segment([a, b])));
            }
            // The offset can store a straight trim as a single linear spline span.
            CurveKind::BSpline(spline)
                if spline.degree()? == 1 && spline.number_control_points()? == 2 =>
            {
                return Ok(linear_spline_ends(spline, edge::interval(b, e)?)?.map(EndTrim::Segment));
            }
            _ => {}
        }
    }
    Ok(Some(EndTrim::CurveBox(position_box(edge_bounding_box(
        k, b, e, false,
    )?))))
}

/// A degree-one spline with two controls is one rational Bézier segment over its
/// active knot span, including with unclamped outer knots. Enclose each coordinate
/// separately so a large coordinate along the plane need not widen the other two.
fn linear_spline_ends(spline: &BSplineCurve, trim: Extent1d) -> Result<Option<[[Interval; 3]; 2]>> {
    let nurbs = spline.nurb_ref()?;
    let (&[a, b], &[_, start, end, _]) = (nurbs.cpts(), nurbs.knots()) else {
        return Ok(None);
    };
    if !(start <= trim.min() && trim.max() <= end && start < end) {
        return Ok(None);
    }
    let weight = |w| if w == NOW { 1.0 } else { w };
    if !(weight(a.w) > 0.0 && weight(b.w) > 0.0) {
        return Ok(None);
    }
    let controls = [a, b]
        .map(|p| [p.x, p.y, if p.z == NOZ { 0.0 } else { p.z }, weight(p.w)].map(Interval::point));
    let start = Interval::point(start);
    let span = Interval::point(end).sub(start);
    let at = |parameter| {
        let t = Interval::point(parameter).sub(start).div(span);
        // Two controls, one interpolation over at most two parameter bounds.
        let mut work = 64;
        let [x, y, z, w] = curve_value(&controls, t, &mut work).ok()?;
        Some([x.div(w), y.div(w), z.div(w)])
    };
    Ok(at(trim.min()).zip(at(trim.max())).map(|(a, b)| [a, b]))
}

impl OffsetExecutive {
    /// The end runs that meet the inset of a surviving rail face at two distinct points.
    /// A run can have an interior corner outside that inset, where two strips ended on the
    /// same face. In either case the merge trims the end face back to the common rail plane.
    pub(super) fn strip_ends_to_merge(
        &self,
        k: &Kernel,
        original: &Brep,
        mapped: &[EdgeuseId],
    ) -> Result<BTreeSet<EdgeuseId>> {
        let mut keep = BTreeSet::new();
        if self.eliminated_strips.is_empty() || !self.merge_results() {
            return Ok(keep);
        }
        if !crate::topology::brep::p2::is_manifold_solid(original)? {
            return Ok(keep);
        }
        let offset = self.required_offset_brep()?;
        let tolerance = original.tolerance().max(offset.tolerance());
        let mut ends = BTreeMap::new();
        let mut loops = BTreeSet::new();
        for &u in mapped {
            k.check_cancelled(OP)?;
            let Some(end) = self.planar_strip_end(k, original, offset, u, tolerance)? else {
                continue;
            };
            let Some(lu) = eu::loopuse(original, u)? else {
                continue;
            };
            ends.insert(u, end);
            loops.insert(lu);
        }
        let mut run = Vec::new();
        for lu in loops {
            let uses = eu::loopuse_edgeuses(original, lu)?;
            let Some(other) = uses.iter().position(|u| !ends.contains_key(u)) else {
                continue;
            };
            for &u in uses.iter().cycle().skip(other + 1).take(uses.len()) {
                k.check_cancelled(OP)?;
                if let Some(end) = ends.get(&u) {
                    run.push((u, end));
                    continue;
                }
                if retains_end_run(k, original, &run, self.offset_distance(), tolerance)? {
                    keep.extend(run.iter().map(|(u, _)| *u));
                }
                run.clear();
            }
        }
        Ok(keep)
    }

    fn planar_strip_end(
        &self,
        k: &Kernel,
        original: &Brep,
        offset: &Brep,
        u: EdgeuseId,
        tolerance: f64,
    ) -> Result<Option<StripEnd>> {
        let (Some(radial), Some(source), Some(id)) = (
            eu::radial(original, u)?,
            eu::face(original, u)?,
            eu::edge(original, u)?,
        ) else {
            return Ok(None);
        };
        let Some(strip) = eu::face(original, radial)? else {
            return Ok(None);
        };
        let Some(rails) = self.eliminated_strips.get(&strip) else {
            return Ok(None);
        };
        if rails.contains(&id)
            || plane(original, strip)?.is_none()
            || self.shell_faces().contains(&source)
            || !edge::curve(original, id)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)))
        {
            return Ok(None);
        }
        let (Some(end_plane), Some(off)) = (plane(original, source)?, self.offset_edgeuse(u))
        else {
            return Ok(None);
        };
        let Some(mate) = eu::mate(offset, off)? else {
            return Ok(None);
        };
        let (Some(from), Some(to)) = (end_point(offset, off)?, end_point(offset, mate)?) else {
            return Ok(None);
        };
        let Some(off_edge) = eu::edge(offset, off)? else {
            return Ok(None);
        };
        let points = [from, to];
        let inset = Interval::point(self.offset_distance());
        if !points.iter().all(|&p| {
            within_plane(
                plane_value(end_plane, point_box(p, 0.0)).add(inset),
                tolerance,
            )
        }) {
            return Ok(None);
        }
        // The provisional trim and its new topological ends can lie apart. Bound the
        // curve itself: a plane value on a segment takes its extrema at the trim ends.
        let Some(trim) = end_trim(k, offset, off_edge)? else {
            return Ok(None);
        };
        if !trim.boxes().iter().flatten().all(|i| i.is_finite()) {
            return Ok(None);
        }
        let mut neighbours = Vec::new();
        for &rail in rails {
            for face in edge::faces(original, rail, None)? {
                if face != strip
                    && !self.is_collapsed_face(face)
                    && !self.shell_faces().contains(&face)
                {
                    neighbours.push(face);
                }
            }
        }
        Ok(Some(StripEnd {
            points,
            trim,
            normal: end_plane.normal,
            rails: neighbours,
        }))
    }
}

fn end_point(b: &Brep, u: EdgeuseId) -> Result<Option<Point3>> {
    let Some(vertexuse) = eu::vertexuse(b, u)? else {
        return Ok(None);
    };
    let Some(vertex) = b.vertexuse(vertexuse)?.vertex else {
        return Ok(None);
    };
    Ok(Some(b.vertex(vertex)?.point))
}

fn within_plane(value: Interval, tolerance: f64) -> bool {
    value.lo >= -tolerance && value.hi <= tolerance
}

fn retains_end_run(
    k: &Kernel,
    original: &Brep,
    run: &[(EdgeuseId, &StripEnd)],
    d: f64,
    tol: f64,
) -> Result<bool> {
    let (Some((_, first)), Some((_, last))) = (run.first(), run.last()) else {
        return Ok(false);
    };
    let (from, to) = (first.points[0], last.points[1]);
    let length = from.distance(to);
    if !length.is_finite()
        || length <= tol
        || !run
            .iter()
            .zip(run.iter().skip(1))
            .all(|((_, prev), (_, next))| prev.points[1].distance(next.points[0]) <= tol)
    {
        return Ok(false);
    }
    for &rail in &first.rails {
        if !run.iter().all(|(_, end)| end.rails.contains(&rail)) {
            continue;
        }
        let Some(wall) = plane(original, rail)? else {
            continue;
        };
        let signed = |p| plane_value(wall, p).add(Interval::point(d));
        if first.normal.cross(wall.normal).length() <= gamma(64)
            || !within_plane(signed(point_box(from, 0.0)), tol)
            || !within_plane(signed(point_box(to, 0.0)), tol)
        {
            continue;
        }
        let mut outside = true;
        for (_, end) in run {
            k.check_cancelled(OP)?;
            if !end.trim.boxes().iter().all(|&p| signed(p).lo >= -tol)
                || !end
                    .points
                    .iter()
                    .all(|&p| signed(point_box(p, 0.0)).lo >= -tol)
            {
                outside = false;
                break;
            }
        }
        if outside {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The two rails of original face `p`, a plane strip or a sector of a band of revolution,
/// where its inset by `d` is empty between them (the module notes), `tan_tol_deg` the
/// tangency tolerance and `unmoved` the faces the offset leaves in place. `None` for any
/// other face.
///
/// # Errors
///
/// Those of the topology queries and the tangency test.
pub(super) fn rails(
    k: &Kernel,
    b: &mut Brep,
    p: FaceId,
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
    merge_results: bool,
) -> Result<Option<Eliminated>> {
    // the face is on the body's outside: `plane` gives its normal out of the material
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    if !outside {
        return Ok(None);
    }
    let loopuses = b.faceuse(fu)?.loopuses.clone();
    let [lu] = loopuses.as_slice() else {
        return Ok(None);
    };
    let uses = eu::loopuse_edgeuses(b, *lu)?;
    let [u0, u1, u2, u3] = uses.as_slice() else {
        if uses.len() > 4 && merge_results {
            return clipped_plane_rails(k, b, p, &uses, d, tan_tol_deg, unmoved);
        }
        return Ok(None);
    };
    // every edge is shared with one other face: no open edge to leave the offset open at
    for &u in &uses {
        if neighbour(b, p, u)?.is_none() {
            return Ok(None);
        }
    }
    let tolerance = b.tolerance();
    let parallel = det::sin(tan_tol_deg.to_radians());
    for (ua, ub) in [(*u0, *u2), (*u1, *u3)] {
        let (Some((e1, f1)), Some((e2, f2))) = (neighbour(b, p, ua)?, neighbour(b, p, ub)?) else {
            continue;
        };
        if e1 == e2 || f1 == f2 || unmoved.contains(&f1) || unmoved.contains(&f2) {
            continue;
        }
        let (Some(strip), Some(n1), Some(n2)) = (plane(b, p)?, plane(b, f1)?, plane(b, f2)?) else {
            let Some(ridge) = closed_section(k, b, [p, f1, f2], d, tan_tol_deg)? else {
                continue;
            };
            if ridge > tolerance {
                return Ok(Some(Eliminated::Mated([e1, e2])));
            }
            // past the axis only a cylinder is gone; a cone goes on above its new apex
            if is_cylinder(b, f1)? || is_cylinder(b, f2)? {
                return Ok(Some(Eliminated::WithItsCylinder));
            }
            continue;
        };
        if plane_pair_closes(strip, n1, n2, d, tolerance, parallel)
            && !eu2::is_tangent_sector(k, b, ua, tan_tol_deg, false, true)?
            && !eu2::is_tangent_sector(k, b, ub, tan_tol_deg, false, true)?
        {
            return Ok(Some(Eliminated::Mated([e1, e2])));
        }
    }
    Ok(None)
}

/// The line of face `f`'s meridian about the axis through `origin` along the unit `axis`,
/// as a [`Plane`] of the half-plane (x the distance from the axis, z the height along it, y
/// zero) with its normal out of the material; `None` for a face that is no plane, cylinder
/// or cone about that axis ([`Meridian`]), or whose surface at the middle of its parameters
/// is not on that line at a positive distance from the axis (a cone's other nappe).
fn meridian_plane(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    origin: Point3,
    axis: Vec3,
) -> Result<Option<Plane>> {
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(None);
    };
    let Some(line) = Meridian::of(surface, origin, axis, b.tolerance()) else {
        return Ok(None);
    };
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
        Ok(n) => n,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let sense = if b.faceuse(fu)?.orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    let from = at - origin;
    let height = from.dot(axis);
    let radial = from - axis * height;
    let r = radial.length();
    // off the line by no more than the tolerance; a plane's point may lie on the axis
    let off = (line.n.0 * r + line.n.1 * height - line.c).abs();
    if off.is_nan() || off > b.tolerance() {
        return Ok(None);
    }
    let away = if r > 0.0 { normal.dot(radial) / r } else { 0.0 };
    let out = (line.n.0 * away + line.n.1 * normal.dot(axis)) * sense;
    if out.is_nan() || out == 0.0 {
        return Ok(None);
    }
    let sign = out.signum();
    Ok(Some(Plane {
        origin: Point3::new(line.n.0 * line.c, 0.0, line.n.1 * line.c),
        normal: Vec3::new(sign * line.n.0, 0.0, sign * line.n.1),
    }))
}

/// The distance from the axis of the point where the insets by `d` of the meridian lines
/// `a` and `b` ([`meridian_plane`]) cross; `None` where they are parallel or it is not
/// finite.
fn crossing_radius(a: Plane, b: Plane, d: f64) -> Option<f64> {
    let det = a.normal.x * b.normal.z - a.normal.z * b.normal.x;
    let (ca, cb) = (a.normal.dot(a.origin) - d, b.normal.dot(b.origin) - d);
    let r = (ca * b.normal.z - cb * a.normal.z) / det;
    r.is_finite().then_some(r)
}

/// Where the first of `faces` is a surface of revolution between the other two, all three
/// planes, cylinders or cones about one axis, and its inset by `d` is empty between theirs
/// (the module notes, "Bands of revolution"): the distance from the axis of the ridge of the
/// neighbours' insets, zero or less where it has passed the axis. `None` for any other faces.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
fn closed_section(
    k: &Kernel,
    b: &Brep,
    faces: [FaceId; 3],
    d: f64,
    tan_tol_deg: f64,
) -> Result<Option<f64>> {
    let [p, f1, f2] = faces;
    // the axis: the first cylinder's or cone's of the three
    let mut axis = None;
    for f in faces {
        if let Some(
            AnalyticSupport::Cylinder { placement, .. } | AnalyticSupport::Cone { placement, .. },
        ) = face2::surface(b, f)?.and_then(AnalyticSupport::of)
        {
            axis = Some((placement.origin(), placement.z_axis()));
            break;
        }
    }
    let Some((origin, axis)) = axis else {
        return Ok(None);
    };
    let (Some(strip), Some(n1), Some(n2)) = (
        meridian_plane(k, b, p, origin, axis)?,
        meridian_plane(k, b, f1, origin, axis)?,
        meridian_plane(k, b, f2, origin, axis)?,
    ) else {
        return Ok(None);
    };
    // N1' and N2' meet, and neither meets the band within the tangency tolerance
    let parallel = det::sin(tan_tol_deg.to_radians());
    if [(n1, n2), (strip, n1), (strip, n2)].iter().any(|(a, b)| {
        let sine = a.normal.cross(b.normal).length();
        sine.is_nan() || sine <= parallel
    }) {
        return Ok(None);
    }
    let tolerance = b.tolerance();
    // the face's two circles, and the neighbours' ridge before the inset, lie off the axis
    let off_axis = [
        crossing_radius(strip, n1, 0.0),
        crossing_radius(strip, n2, 0.0),
        crossing_radius(n1, n2, 0.0),
    ]
    .iter()
    .all(|r| r.is_some_and(|r| r > tolerance));
    if !off_axis {
        return Ok(None);
    }
    let (Some(rail_1), Some(rail_2), Some(ridge)) = (
        rail_from(strip, n1, n2),
        rail_from(strip, n2, n1),
        ridge_outside(strip, n1, n2, d),
    ) else {
        return Ok(None);
    };
    // both circles convex, and the neighbours' ridge on the face's inset or inside it
    if rail_1 < -tolerance && rail_2 < -tolerance && ridge <= tolerance {
        return Ok(crossing_radius(n1, n2, d));
    }
    Ok(None)
}

/// The two neighbours of original face `p` where it is a band of revolution whose inset by
/// `d` is empty between them (the module notes, "Bands of revolution"), `tan_tol_deg` the
/// tangency tolerance and `unmoved` the faces the offset leaves in place. `None` for any
/// other face.
///
/// # Errors
///
/// Those of the topology queries and the surface evaluations.
pub(super) fn band(
    k: &Kernel,
    b: &Brep,
    p: FaceId,
    d: f64,
    tan_tol_deg: f64,
    unmoved: &[FaceId],
) -> Result<Option<[FaceId; 2]>> {
    // the face is on the body's outside, as a strip is
    let Some(fu) = face2::outer_faceuse(b, p)? else {
        return Ok(None);
    };
    let outside = match (b.faceuse(fu)?.shell, b.infinite_region()) {
        (Some(shell), Some(infinite)) => b.shell(shell)?.region == Some(infinite),
        _ => false,
    };
    if !outside {
        return Ok(None);
    }
    // every edge but a seam is shared with one other face, and those are two faces
    let mut beside: Vec<FaceId> = Vec::new();
    for e in face4::edges(b, p, None, false, None)? {
        let across = edge::faces(b, e, None)?;
        if across.iter().all(|&f| f == p) {
            continue;
        }
        let [f, g] = across.as_slice() else {
            return Ok(None);
        };
        let other = if *f == p { *g } else { *f };
        if other == p || (*f != p && *g != p) || !edge::is_manifold(b, e)? {
            return Ok(None);
        }
        if !beside.contains(&other) {
            beside.push(other);
        }
    }
    let &[f1, f2] = beside.as_slice() else {
        return Ok(None);
    };
    if unmoved.contains(&f1) || unmoved.contains(&f2) {
        return Ok(None);
    }
    // the neighbours' circle after the inset lies off the axis too: the ridge moves on a
    // line, so it does all the way
    let ridge = closed_section(k, b, [p, f1, f2], d, tan_tol_deg)?;
    Ok(ridge.is_some_and(|r| r > b.tolerance()).then_some([f1, f2]))
}

#[cfg(test)]
mod tests {
    use super::{
        crossing_radius, linear_spline_ends, plane_value, position_box, rail_from, ridge_outside,
        wedge_closes_in_box, within_plane, Plane,
    };
    use crate::geom::extent1d::Extent1d;
    use crate::geom::extent3d::Extent3d;
    use crate::math::{Point3, Vec3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;

    #[test]
    fn a_straight_chamfer_trim_lies_on_an_oblique_rail_even_when_its_box_crosses_it() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let rail = Plane {
            origin: Point3::ZERO,
            normal: Vec3::new(s, s, 0.0),
        };
        let z = 1e9;
        let controls = [
            CPoint::new(-2.0, 2.0, z, 1.0),
            CPoint::new(2.0, -2.0, z, 1.0),
        ];
        let trim = BSplineCurve::from_data(3, 1, 3, 1, &controls, &[0.0, 1.0, 3.0, 4.0]).unwrap();
        let interval = Extent1d::from_min_max(1.5, 2.5);
        let ends = linear_spline_ends(&trim, interval).unwrap().unwrap();

        // The active span is [1, 3]. The trimmed endpoints are (-1, 1, z) and
        // (1, -1, z), both on x + y = 0. The box adds a corner at (-1, -1, z).
        for (bounds, x) in ends.into_iter().zip([-1.0, 1.0]) {
            assert!(bounds[0].lo <= x && x <= bounds[0].hi);
            assert!(within_plane(plane_value(rail, bounds), 1e-12));
        }
        let bounds = Extent3d::from_points(Point3::new(-1.0, -1.0, z), Point3::new(1.0, 1.0, z));
        assert!(plane_value(rail, position_box(bounds)).lo < -1.0);
    }

    /// With the walls inset to x = y = 2, the strip's signed plane value on their
    /// ridge is `(1.17156 - 4 + 4e-15 z) / sqrt(2) + 2` to rounding. It is below
    /// the tolerance at z = 0 and above it at z = 1e10, even though the angle
    /// between the ridge and strip is smaller than the normal's roundoff bound.
    #[test]
    fn a_long_ridge_can_leave_a_nearly_parallel_chamfer_inset_nonempty() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let strip = Plane {
            origin: Point3::new(1.17156, 0.0, 0.0),
            normal: Vec3::new(-s, -s, 4e-15 * s),
        };
        let x = Plane {
            origin: Point3::ZERO,
            normal: Vec3::new(-1.0, 0.0, 0.0),
        };
        let y = Plane {
            origin: Point3::ZERO,
            normal: Vec3::new(0.0, -1.0, 0.0),
        };
        let bounds = |z| Extent3d::from_points(Point3::ZERO, Point3::new(4.0, 4.0, z));
        assert!(wedge_closes_in_box(strip, x, y, 2.0, bounds(10.0), 1e-5));
        assert!(!wedge_closes_in_box(strip, x, y, 2.0, bounds(1e10), 1e-5));
    }

    /// A 0.5 chamfer between the wall x = 0 (material at x > 0) and the top z = 0
    /// (material below): its plane through (0, 0, -0.5) and (0.5, 0, 0). Each rail is 0.5
    /// inside the other face. The faces meet in the line x = z = 0, 0.5 / √2 outside the
    /// chamfer; inset by d that ridge is at (d, -d) and the chamfer's plane has moved d, so
    /// the ridge stands 0.5 / √2 - d (√2 - 1) outside it: on it at d = 0.5 / (2 - √2), the
    /// distance at which the chamfer, 0.5 √2 wide and narrowing by 2 d tan 22.5°, closes.
    #[test]
    fn a_chamfers_ridge_reaches_its_inset_where_the_strip_closes() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let strip = Plane {
            origin: Point3::new(0.25, 3.0, -0.25),
            normal: Vec3::new(-s, 0.0, s),
        };
        let wall = Plane {
            origin: Point3::new(0.0, 1.0, -4.0),
            normal: Vec3::new(-1.0, 0.0, 0.0),
        };
        let top = Plane {
            origin: Point3::new(7.0, -2.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        for (near, far) in [(wall, top), (top, wall)] {
            let got = rail_from(strip, near, far).unwrap();
            assert!((got + 0.5).abs() < 1e-14, "{got}");
        }
        let closes = 0.5 / (2.0 - std::f64::consts::SQRT_2);
        for d in [0.0, 0.5, closes, 1.0, 2.0] {
            let want = 0.5 * s - d * (std::f64::consts::SQRT_2 - 1.0);
            for (n1, n2) in [(wall, top), (top, wall)] {
                let got = ridge_outside(strip, n1, n2, d).unwrap();
                assert!((got - want).abs() < 1e-14, "{d}: {got} {want}");
            }
        }
    }

    /// Between neighbours nearly parallel to each other the ridge is far outside the
    /// strip's inset while the rails' insets are still close: the strip z = 0 between the
    /// planes through (-1, 0, 0) and (1, 0, 0) with normals (-c, 0, s) and (c, 0, s),
    /// c = 9999 / 10001, s = 200 / 10001 (c² + s² = 1). Inset by d the neighbours are
    /// ∓c x + s z = c - d and meet at x = 0, z = (c - d) / s, which is
    /// (c - d (1 - s)) / s outside the strip's inset z = -d. At d = (c - τ / 4) / (1 - s)
    /// that is τ / (4 s) = 12.5025 τ, though each rail's inset is only τ / 2 from the other
    /// neighbour's: the strip is not eliminated there.
    #[test]
    fn a_ridge_far_outside_a_strip_between_nearly_parallel_faces_is_measured_as_such() {
        let (c, s) = (9999.0 / 10001.0, 200.0 / 10001.0);
        let strip = Plane {
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let left = Plane {
            origin: Point3::new(-1.0, 0.0, 0.0),
            normal: Vec3::new(-c, 0.0, s),
        };
        let right = Plane {
            origin: Point3::new(1.0, 0.0, 0.0),
            normal: Vec3::new(c, 0.0, s),
        };
        let tau = 1e-6;
        let d = (c - tau / 4.0) / (1.0 - s);
        let got = ridge_outside(strip, left, right, d).unwrap();
        let want = tau / (4.0 * s);
        assert!((got - want).abs() < 1e-12, "{got} {want}");
        assert!(got > 12.0 * tau);
        // and it reaches the inset at d = c / (1 - s)
        let closed = ridge_outside(strip, left, right, c / (1.0 - s)).unwrap();
        assert!(closed.abs() < 1e-12, "{closed}");
    }

    /// A base between two flanks that lean towards each other is no chamfer of their wedge:
    /// the base y = 0 (material above, normal (0, -1, 0)) of a section 20 wide whose flanks
    /// rise through (∓10, 0) to (∓1, 10), normals (∓10, 9, 0) / √181. Then
    /// n = a n1 + b n2 needs 9 (a + b) / √181 = -1 with a = b: a = b = -√181 / 18, both
    /// negative, at every distance.
    #[test]
    fn a_base_between_flanks_leaning_together_is_no_strip_of_their_wedge() {
        let r = 181f64.sqrt();
        let base = Plane {
            origin: Point3::new(0.0, 0.0, 15.0),
            normal: Vec3::new(0.0, -1.0, 0.0),
        };
        let left = Plane {
            origin: Point3::new(-10.0, 0.0, 0.0),
            normal: Vec3::new(-10.0 / r, 9.0 / r, 0.0),
        };
        let right = Plane {
            origin: Point3::new(10.0, 0.0, 0.0),
            normal: Vec3::new(10.0 / r, 9.0 / r, 0.0),
        };
        for d in [0.0, 1.5, 3.0, 50.0] {
            assert!(ridge_outside(base, left, right, d).is_none(), "{d}");
            assert!(ridge_outside(base, right, left, d).is_none(), "{d}");
        }
        // each rail is 200 / √181 inside the other flank: both convex
        let inside = rail_from(base, left, right).unwrap();
        assert!((inside + 200.0 / r).abs() < 1e-12, "{inside}");
    }

    /// A cylinder's rim chamfer in its meridian: the top z = 30, the side r = 20 and the
    /// cone through (17, 30) and (20, 26), 4 r + 3 z = 158. Its normal is 3/5 of the top's
    /// and 4/5 of the side's, the side is 3 beyond the cone's point (17, 30) and the top on
    /// it, so the ridge stands 12/5 - 2 d / 5 outside the cone's inset: on it at d = 6, where
    /// the circles at r = 17 - d / 2 (on the top's inset) and r = 20 - d (on the side's)
    /// are one, of radius 14.
    #[test]
    fn a_rim_chamfers_ridge_reaches_its_inset_where_its_circles_are_one() {
        let cone = Plane {
            origin: Point3::new(17.0, 0.0, 30.0),
            normal: Vec3::new(0.8, 0.0, 0.6),
        };
        let top = Plane {
            origin: Point3::new(0.0, 0.0, 30.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let side = Plane {
            origin: Point3::new(20.0, 0.0, 0.0),
            normal: Vec3::new(1.0, 0.0, 0.0),
        };
        for d in [0.0, 5.9, 6.0, 6.5, 10.0] {
            for (n1, n2) in [(top, side), (side, top)] {
                let got = ridge_outside(cone, n1, n2, d).unwrap();
                assert!((got - (2.4 - 0.4 * d)).abs() < 1e-13, "{d}: {got}");
            }
            let on_top = crossing_radius(cone, top, d).unwrap();
            let on_side = crossing_radius(cone, side, d).unwrap();
            let ridge = crossing_radius(top, side, d).unwrap();
            assert!((on_top - (17.0 - d / 2.0)).abs() < 1e-13, "{d}: {on_top}");
            assert!((on_side - (20.0 - d)).abs() < 1e-13, "{d}: {on_side}");
            assert!((ridge - (20.0 - d)).abs() < 1e-13, "{d}: {ridge}");
        }
        assert!((rail_from(cone, top, side).unwrap() + 3.0).abs() < 1e-13);
        assert!((rail_from(cone, side, top).unwrap() + 4.0).abs() < 1e-13);
        // parallel lines do not cross
        assert!(crossing_radius(top, top, 1.0).is_none());
    }
}

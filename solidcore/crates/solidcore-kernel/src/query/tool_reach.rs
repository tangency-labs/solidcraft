//! Which sides of a bounded tool surface's box a cut by it would end inside a target at: the B-rep
//! half of continuing a face tool past its edges (#32917; Split Body's #15508). The surface half,
//! the continuation itself and its proofs, is [`crate::surface::reach`].
//!
//! - **Which sides** ([`sides_meeting`]): side `s` of the box is continued when its iso-curve
//!   meets the target's inside: it meets a target face off that face's boundary, or (a solid)
//!   it lies inside the solid. A side that meets a sheet only on its rim (its border, or a hole's) is
//!   told apart from those, with where it does ([`RimSide`]).
//! - **On the rim** ([`sides_to_continue`]): such a side is left where the cut that ends there parts
//!   the sheet, and continued where it doesn't: where no cut runs up to the rim there (the tool
//!   comes over a hole or a gap), or where the piece of the cut that does has one region of the sheet on
//!   both its sides (it runs from the border to a hole, or from hole to hole). The regions are read
//!   from the sheet with the tool's cut, as far as the tool reaches, imprinted on a copy of it: faces
//!   joined across every edge the cut did not make. Of a cut that hangs between two rims, the side
//!   on the smaller goes first and the other is asked again: past a hole there is more of the sheet
//!   to cut, past its border there need be none.
//! - **The rim, after a split:** a point where the side meets the rim on an edge that lies on
//!   the tool's own surface counts as inside. After a split by the continued tool the cut's
//!   edges lie on the tool, and the side meets the target where the cut's edge inside the box
//!   meets the one past it (one edge, joined there, or two meeting at a vertex), so the rule
//!   answers after the split as it did before (a side test that remakes the tool from the split
//!   body takes the same tool). The edge is asked from that junction on, by its exact parameter
//!   there: a run of it each way, so the part on the tool's side of the junction is asked
//!   whatever the rest of the edge does.
//! - **Inside a sheet:** an edge inside a sheet target (joining two of its faces, or a seam:
//!   each face uses its edges from both its sides, so four uses or more by the target's faces) is
//!   no rim, and nor is a vertex all of whose edges among the target's faces are inside: the cut
//!   runs on across them. A side closed to a point counts where the point is inside the target,
//!   so that it is refused there.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::Vec3;
use crate::intersect::api_intersectors::{curve_crossings, curve_face_contacts, Contact};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::query::api_queries::edge_bounding_box;
use crate::query::brep::BrepClassifier;
use crate::query::face::calculate_bounding_box;
use crate::query::face::p1::{point_inside_face, point_on_face};
use crate::surface::reach::side_curve;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::topology::brep::sheet::sheet_on;
use crate::topology::face::curve_on::curve_lies_on_face;
use crate::topology::{Brep, EdgeId, FaceId, VertexId};
use crate::EntityRef;

/// The runs an edge is cut into, the length of each run asked beside where a side meets it
/// (`edge_on`).
const EDGE_RUNS: usize = 64;

/// An edge of the cut ends where a side meets the rim when its vertex is within this many
/// tolerances of there ([`sides_to_continue`]): the vertex is found along the cut and the meeting
/// along the side, up to the tolerance over the sine of the angle between them apart.
const APART: f64 = 100.0;

/// What a surface is continued into ([`sides_meeting`]): faces of a B-rep, and with `solid`
/// the solid they bound.
pub struct Target<'a> {
    /// The B-rep.
    pub brep: &'a mut Brep,
    /// The faces a cut is made in (every face of a solid for Split Body).
    pub faces: &'a [FaceId],
    /// Whether the B-rep is a solid whose inside counts.
    pub solid: bool,
}

/// How the sides of a tool's box meet a target ([`sides_meeting`]).
#[derive(Debug, Default)]
pub struct Sides {
    /// Those that meet its inside, in [`BoxSide::ALL`]'s order.
    pub inside: Vec<BoxSide>,
    /// Those that meet a sheet only on its rim, in the same order.
    pub on_rim: Vec<RimSide>,
}

/// A side of a tool's box that meets a sheet only on its rim.
#[derive(Debug)]
pub struct RimSide {
    /// The side.
    pub side: BoxSide,
    /// Where it meets the rim (both ends of a stretch it runs along it).
    pub at: Vec<Vec3>,
    /// The size of the rim it meets, the sheet's whole border or one whole hole's: the diagonal of
    /// its box, the least where it meets several.
    pub rim: f64,
}

/// What a tool has to part, beyond cutting something ([`sides_to_continue`]): the vertices at `far`
/// from the faces' pieces the points `near` are on.
#[derive(Clone, Copy, Debug)]
pub struct Apart<'a> {
    /// Points on the faces, or on their edges.
    pub near: &'a [Vec3],
    /// Vertices of the faces.
    pub far: &'a [Vec3],
}

/// The box of faces `faces` of `brep`, the region a continuation has to leave; `None` for no
/// faces.
///
/// # Errors
///
/// Those of the faces' boxes.
pub fn faces_box(k: &Kernel, brep: &mut Brep, faces: &[FaceId]) -> Result<Option<Extent3d>> {
    let mut region: Option<Extent3d> = None;
    for &f in faces {
        let bx = calculate_bounding_box(k, &mut *brep, f, false)?;
        region = Some(region.map_or(bx, |r| r.union(&bx)));
    }
    Ok(region)
}

/// The sides of `s`'s natural box whose iso-curve meets `target`'s inside (module docs), in
/// [`BoxSide::ALL`]'s order: a side that meets a face of `target.faces` off its boundary, at an
/// edge or a vertex inside the sheet they make, or at one point on the boundary where an edge
/// through it lies on `s` (within `tol`); with `target.solid`, also one that runs inside the
/// solid between where it meets faces. Apart from them, those that meet a sheet only on its rim. A
/// side at an unbounded parameter, or of no length, is not asked.
///
/// # Errors
///
/// Those of the iso-curves, the curve/face solve and classification, the solid's point
/// classification, the curve crossings, and of making a sheet on `s` for the edge test.
pub fn sides_meeting(
    k: &mut Kernel,
    s: &Surface,
    target: &mut Target<'_>,
    tol: f64,
) -> Result<Sides> {
    let dom = s.natural_uv_domain_with_nurb(k)?;
    let mut sheet: Option<(Brep, FaceId)> = None;
    let mut out = Sides::default();
    for side in BoxSide::ALL {
        if !side.at(&dom).is_finite() {
            continue;
        }
        if s.side_diameter(k, &dom, side)?.upper <= 0.0 {
            // A side closed to a point: asked when the point is inside the target, where a cut
            // ends at it, so that it is refused for closing there
            // ([`crate::surface::reach::continued_across`]). The pole of a surface closed round
            // it (a dome) is no edge, and is not asked.
            let along = if side.is_u() {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            if !s.is_closed(k, &dom, along, None, false)?.0
                && point_meets(k, s, &dom, side, target, tol)?
            {
                out.inside.push(side);
            }
            continue;
        }
        let curve = side_curve(k, s, &dom, side)?;
        match side_meets(k, s, &curve, target, &mut sheet, tol)? {
            Met::Inside => out.inside.push(side),
            Met::Rim { at, rim } => out.on_rim.push(RimSide { side, at, rim }),
            Met::Not => {}
        }
    }
    Ok(out)
}

/// Whether side `side` of `s`'s box `dom`, closed to a point, has that point inside `target`:
/// inside one of its faces (off their edges), or inside the solid.
fn point_meets(
    k: &mut Kernel,
    s: &Surface,
    dom: &Extent2d,
    side: BoxSide,
    target: &mut Target<'_>,
    tol: f64,
) -> Result<bool> {
    let at = side.at(dom);
    let uv = if side.is_u() {
        Point2::new(at, 0.5 * (dom.v_min() + dom.v_max()))
    } else {
        Point2::new(0.5 * (dom.u_min() + dom.u_max()), at)
    };
    let p = s.evaluate_point(k, uv)?;
    for &f in target.faces {
        if point_inside_face(k, target.brep, f, p, tol)? {
            return Ok(true);
        }
    }
    if !target.solid {
        return Ok(false);
    }
    let zone = brep_zone_tol_3d(k, target.brep, SmallTopoType::NormalSize);
    let brep: &Brep = target.brep;
    let mut classifier = BrepClassifier::of_brep(brep);
    let pc = classifier.point_3d_classify(k, p, zone, true)?;
    if let (PointClassType::Region, Some(EntityRef::Region(r))) = (pc.point_class(), pc.object()) {
        return region_material(classifier.brep(), r);
    }
    Ok(false)
}

/// Where a side meets an edge, for [`edge_on`].
enum Meets<'a> {
    /// The side `side` meets the edge inside it, at the side's parameter `t`.
    Along {
        /// The side's iso-curve.
        side: &'a Curve,
        /// Its parameter where it meets the edge.
        t: f64,
    },
    /// The side meets the edge at an end of it, the vertex at this point.
    End(Vec3),
}

/// How a side of the tool meets the target ([`side_meets`]).
enum Met {
    /// Its inside.
    Inside,
    /// Only a sheet's rim: [`RimSide::at`] and [`RimSide::rim`].
    Rim {
        /// Where.
        at: Vec<Vec3>,
        /// The rim's size.
        rim: f64,
    },
    /// Neither.
    Not,
}

/// How `curve`, a side of `s`, meets `target` ([`sides_meeting`]).
fn side_meets(
    k: &mut Kernel,
    s: &Surface,
    curve: &Curve,
    target: &mut Target<'_>,
    sheet: &mut Option<(Brep, FaceId)>,
    tol: f64,
) -> Result<Met> {
    let mut at: Vec<f64> = Vec::new();
    // the edges of the target the side meets, all of them on its rim if none is found inside
    let mut rim: Vec<EdgeId> = Vec::new();
    for &f in target.faces {
        for c in curve_face_contacts(k, curve, target.brep, f, tol)? {
            at.extend(c.t);
            let point = c.t[0] == c.t[1];
            match c.contact {
                Contact::Edge(e) => rim.push(e),
                Contact::Vertex(v) => {
                    rim.extend(crate::topology::vertex::edges(target.brep, v, Some(f))?);
                }
                _ => {}
            }
            match c.contact {
                Contact::Inside => return Ok(Met::Inside),
                // an edge or a vertex inside a sheet target (every use of it on the listed faces
                // paired, a seam included) is no rim: the cut runs on across it
                Contact::Edge(e) if !target.solid && inner_edge(target.brep, e, target.faces)? => {
                    return Ok(Met::Inside)
                }
                Contact::Vertex(v)
                    if !target.solid && inner_vertex(target.brep, v, target.faces)? =>
                {
                    return Ok(Met::Inside)
                }
                Contact::Edge(e) if point => {
                    let meets = Meets::Along {
                        side: curve,
                        t: c.t[0],
                    };
                    if edge_on(k, target.brep, e, &meets, s, sheet, tol)? {
                        return Ok(Met::Inside);
                    }
                }
                Contact::Vertex(v) if point => {
                    let meets = Meets::End(curve.evaluate_point(k, c.t[0])?);
                    for e in crate::topology::vertex::edges(target.brep, v, Some(f))? {
                        if edge_on(k, target.brep, e, &meets, s, sheet, tol)? {
                            return Ok(Met::Inside);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if !target.solid {
        if at.is_empty() {
            return Ok(Met::Not);
        }
        let at = at
            .iter()
            .map(|&t| curve.evaluate_point(k, t))
            .collect::<Result<Vec<_>>>()?;
        let rim = rim_size(k, target, rim)?;
        return Ok(Met::Rim { at, rim });
    }
    // Between where it meets the faces (and its ends) the curve is wholly inside the solid or
    // wholly outside it: one point of each run says which.
    let ivl = curve.natural_interval();
    at.push(ivl.min());
    at.push(ivl.max());
    at.sort_by(f64::total_cmp);
    at.dedup();
    let zone = brep_zone_tol_3d(k, target.brep, SmallTopoType::NormalSize);
    let points = at
        .windows(2)
        .filter_map(|w| match w {
            [a, b] if b > a => Some(curve.evaluate_point(k, 0.5 * (a + b))),
            _ => None,
        })
        .collect::<Result<Vec<_>>>()?;
    let brep: &Brep = target.brep;
    let mut classifier = BrepClassifier::of_brep(brep);
    for p in points {
        let pc = classifier.point_3d_classify(k, p, zone, true)?;
        if let (PointClassType::Region, Some(EntityRef::Region(r))) =
            (pc.point_class(), pc.object())
        {
            if region_material(classifier.brep(), r)? {
                return Ok(Met::Inside);
            }
        }
    }
    Ok(Met::Not)
}

/// The size of the rim of the sheet `target` the edges `on` are on ([`RimSide::rim`]): each edge's
/// whole rim, walked through the rim's vertices.
fn rim_size(k: &Kernel, target: &Target<'_>, on: Vec<EdgeId>) -> Result<f64> {
    let mut seen: BTreeSet<EdgeId> = BTreeSet::new();
    let mut least = f64::INFINITY;
    for first in on {
        let mut next = vec![first];
        let mut whole: Option<Extent3d> = None;
        while let Some(e) = next.pop() {
            if !on_rim(target.brep, e, target.faces)? || !seen.insert(e) {
                continue;
            }
            let bx = edge_bounding_box(k, target.brep, e, false)?;
            whole = Some(whole.map_or(bx, |w| w.union(&bx)));
            for v in crate::topology::edge::vertices(target.brep, e, None)?
                .into_iter()
                .flatten()
            {
                next.extend(crate::topology::vertex::edges(target.brep, v, None)?);
            }
        }
        if let Some(w) = whole {
            least = least.min(w.size().length());
        }
    }
    Ok(least)
}

/// Of the sides `on_rim` of a tool, those its cut has to be continued past next (module docs), none
/// where it parts the sheet as it is. `cut` is the sheet with the tool's cut imprinted on it as far
/// as the tool reaches: its faces, and the edges the cut made. In turn, the first of these there are:
/// - the sides that no edge of the cut runs up to, at some point where they meet the rim;
/// - those where one does with one region on both its sides, on the smaller rims, or on the one rim
///   they are all on;
/// - with `apart`, every side, where the cut has not yet parted what it names.
///
/// # Errors
///
/// Those of the topology's queries and of classifying the points of `apart`.
pub fn sides_to_continue(
    k: &Kernel,
    cut: &mut Target<'_>,
    made: &[EdgeId],
    on_rim: &[RimSide],
    apart: Option<Apart<'_>>,
    tol: f64,
) -> Result<Vec<BoxSide>> {
    let made: BTreeSet<EdgeId> = made
        .iter()
        .copied()
        .filter(|&e| cut.brep.edge(e).is_ok())
        .collect();
    let region = regions(cut.brep, cut.faces, &made)?;
    let (mut bare, mut hanging) = (Vec::new(), Vec::new());
    for r in on_rim {
        let (mut none, mut hangs) = (false, false);
        for &p in &r.at {
            let ends = edges_ending_at(cut.brep, &made, p, tol)?;
            none |= ends.is_empty();
            for e in ends {
                let beside: BTreeSet<FaceId> = crate::topology::edge::faces(cut.brep, e, None)?
                    .iter()
                    .filter_map(|f| region.get(f).copied())
                    .collect();
                hangs |= beside.len() < 2;
            }
        }
        if none {
            bare.push(r.side);
        } else if hangs {
            hanging.push(r);
        }
    }
    if !bare.is_empty() {
        return Ok(bare);
    }
    if !hanging.is_empty() {
        let largest = hanging.iter().fold(0.0_f64, |m, r| m.max(r.rim));
        let smaller: Vec<BoxSide> = hanging
            .iter()
            .filter(|r| r.rim < largest)
            .map(|r| r.side)
            .collect();
        return Ok(if smaller.is_empty() {
            hanging.iter().map(|r| r.side).collect()
        } else {
            smaller
        });
    }
    match apart {
        Some(a) if !parted(k, cut, &region, a, tol)? => Ok(on_rim.iter().map(|r| r.side).collect()),
        _ => Ok(Vec::new()),
    }
}

/// The region each of `faces` of `b` is in, named by one of its faces: faces are in one region where
/// they share an edge that is not in `made`.
fn regions(
    b: &Brep,
    faces: &[FaceId],
    made: &BTreeSet<EdgeId>,
) -> Result<BTreeMap<FaceId, FaceId>> {
    let mut at_edge: BTreeMap<EdgeId, Vec<FaceId>> = BTreeMap::new();
    let mut edges_of: BTreeMap<FaceId, Vec<EdgeId>> = BTreeMap::new();
    for &f in faces {
        let edges = crate::topology::face::p4::edges(b, f, None, false, None)?;
        for &e in edges.iter().filter(|e| !made.contains(e)) {
            at_edge.entry(e).or_default().push(f);
        }
        edges_of.insert(f, edges);
    }
    let mut region = BTreeMap::new();
    for &first in faces {
        let mut next = vec![first];
        while let Some(f) = next.pop() {
            if region.contains_key(&f) {
                continue;
            }
            region.insert(f, first);
            for e in edges_of.get(&f).into_iter().flatten() {
                next.extend(at_edge.get(e).into_iter().flatten().copied());
            }
        }
    }
    Ok(region)
}

/// The edges of `made` with an end at `p` ([`APART`]).
fn edges_ending_at(b: &Brep, made: &BTreeSet<EdgeId>, p: Vec3, tol: f64) -> Result<Vec<EdgeId>> {
    let mut out = Vec::new();
    for &e in made {
        for v in crate::topology::edge::vertices(b, e, None)?
            .into_iter()
            .flatten()
        {
            let near = APART * tol.max(crate::topology::vertex::tolerance(b, v)?);
            if crate::topology::vertex::point(b, v)?.distance(p) <= near {
                out.push(e);
                break;
            }
        }
    }
    Ok(out)
}

/// Whether the regions `region` of `cut` part what `a` names: no vertex at a point of `a.far` is on
/// a region a point of `a.near` is on. A far vertex no longer there is parted; a near point on no
/// face leaves it untold, so not parted.
fn parted(
    k: &Kernel,
    cut: &mut Target<'_>,
    region: &BTreeMap<FaceId, FaceId>,
    a: Apart<'_>,
    tol: f64,
) -> Result<bool> {
    let mut held: BTreeSet<FaceId> = BTreeSet::new();
    for &p in a.near {
        let mut found = false;
        for (&f, &r) in region {
            if point_on_face(k, cut.brep, f, p, tol)?.is_some() {
                held.insert(r);
                found = true;
            }
        }
        if !found {
            return Ok(false);
        }
    }
    for (&f, _) in region.iter().filter(|(_, r)| held.contains(r)) {
        for v in crate::topology::face::p4::vertices(cut.brep, f, None, false, None)? {
            let at = crate::topology::vertex::point(cut.brep, v)?;
            if a.far.iter().any(|q| q.distance(at) <= tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// How many uses of edge `e` of `b` are on faces of `faces`: a face uses each edge of its boundary
/// from both its sides, so two for each face at the edge, and four for a seam's.
fn listed_uses(b: &Brep, e: EdgeId, faces: &[FaceId]) -> Result<usize> {
    let mut uses = 0usize;
    for eu in crate::topology::edge::edgeuses(b, e, None, None)? {
        if !crate::topology::edgeuse::p1::is_loop_edgeuse(b, eu)? {
            continue;
        }
        if crate::topology::edgeuse::p1::face(b, eu)?.is_some_and(|f| faces.contains(&f)) {
            uses += 1;
        }
    }
    Ok(uses)
}

/// The uses an edge inside a sheet has at least ([`listed_uses`]): two faces', or a seam's.
const INNER_USES: usize = 4;

/// Whether edge `e` of `b` joins two of `faces`, or is a seam of one: inside the sheet they make,
/// not on its rim. (Not [`crate::topology::edgeuse::p1::edge_is_lamina`]: the rim of some faces of
/// a larger body joins them to its others.)
fn inner_edge(b: &Brep, e: EdgeId, faces: &[FaceId]) -> Result<bool> {
    Ok(listed_uses(b, e, faces)? >= INNER_USES)
}

/// Whether edge `e` of `b` is on the rim of the sheet `faces` make: used by them, and not inside it.
fn on_rim(b: &Brep, e: EdgeId, faces: &[FaceId]) -> Result<bool> {
    Ok((1..INNER_USES).contains(&listed_uses(b, e, faces)?))
}

/// Whether vertex `v` of `b` is inside the sheet `faces` make: some edge through it is used by
/// them, and every such edge is inside the sheet ([`inner_edge`]). A corner of the sheet has an
/// edge of its rim through it.
fn inner_vertex(b: &Brep, v: VertexId, faces: &[FaceId]) -> Result<bool> {
    let mut used = false;
    for e in crate::topology::vertex::edges(b, v, None)? {
        match listed_uses(b, e, faces)? {
            0 => {}
            1..INNER_USES => return Ok(false),
            _ => used = true,
        }
    }
    Ok(used)
}

/// Whether edge `e` of `b` lies on `s` over its box (within `tol`) beside where a side of `s`
/// meets it, by a one-face sheet on `s` made once ([`curve_lies_on_face`]). The edge's own
/// parameter there is taken exactly (where the side crosses it, or the end at the vertex), and
/// a run of the edge from it each way is asked, a [`EDGE_RUNS`]th of the edge long and cut at
/// the edge's ends: an edge a split by the continued tool made may run on past the box over the
/// continuation, off `s`, joined into one with the cut's piece on it at exactly that point, so
/// the run on the piece's side lies on `s` whatever the run past it does.
fn edge_on(
    k: &mut Kernel,
    b: &Brep,
    e: EdgeId,
    meets: &Meets<'_>,
    s: &Surface,
    sheet: &mut Option<(Brep, FaceId)>,
    tol: f64,
) -> Result<bool> {
    let Some(curve) = crate::topology::edge::curve(b, e)? else {
        return Ok(false);
    };
    let curve = curve.copy(k)?;
    let interval = crate::topology::edge::interval(b, e)?;
    let (t0, t1) = (interval.min(), interval.max());
    if !(t0.is_finite() && t1.is_finite() && t1 > t0) {
        return Ok(false);
    }
    let ats: Vec<f64> = match meets {
        // where the side crosses the edge, the crossing nearest the contact along the side
        Meets::Along { side, t } => curve_crossings(
            k,
            side,
            &side.natural_interval(),
            &curve,
            &interval,
            None,
            tol,
        )?
        .into_iter()
        .min_by(|x, y| (x.0 - t).abs().total_cmp(&(y.0 - t).abs()))
        .map(|(_, on_edge)| vec![on_edge])
        .unwrap_or_default(),
        // the end at the vertex (both, for an edge closed there)
        Meets::End(at) => {
            let d0 = curve.evaluate_point(k, t0)?.distance(*at);
            let d1 = curve.evaluate_point(k, t1)?.distance(*at);
            let mut ends = Vec::new();
            if d0 <= d1 || d0 <= tol {
                ends.push(t0);
            }
            if d1 < d0 || d1 <= tol {
                ends.push(t1);
            }
            ends
        }
    };
    if ats.is_empty() {
        return Ok(false);
    }
    if sheet.is_none() {
        *sheet = Some(sheet_on(k, s.copy(k)?, tol)?);
    }
    let Some((sb, sf)) = sheet.as_mut() else {
        return Ok(false);
    };
    let step = (t1 - t0) / EDGE_RUNS as f64;
    for a in ats {
        for (lo, hi) in [((a - step).max(t0), a), (a, (a + step).min(t1))] {
            if hi > lo
                && curve_lies_on_face(k, sb, *sf, &curve, Extent1d::from_min_max(lo, hi), tol)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as Net;

    /// A bilinear (degree 1 × 1) patch through four corners: the first pair the row u = 0 (v
    /// running from the first corner to the second), the second pair the row u = 1.
    fn bilinear(c: [[f64; 3]; 4]) -> Surface {
        let p = |q: [f64; 3]| CPoint::new(q[0], q[1], q[2], NOW);
        let rows = vec![vec![p(c[0]), p(c[1])], vec![p(c[2]), p(c[3])]];
        let n = Net::new(
            rows,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_gw_nurb(&n))
    }

    /// A wall on y = 0 (x −10…30.9, z −10…10) stands on the rim y = 0 of a floor (z = 0, x and
    /// y 0…100), its side x = 30.9 meeting that rim edge at (30.9, 0, 0): the edge lies on the
    /// wall for x 0…30.9 and runs on past it. The side counts (the edge lies on the wall on its
    /// side of the junction), and no other side meets the floor. The junction is not where the
    /// edge's 64 runs part it: the nearest of their ends, x = 31.25, is past it, so a run from a
    /// sample beside it would cross the junction either way.
    #[test]
    fn a_side_meets_a_rim_edge_lying_on_the_tool_up_to_where_it_crosses() {
        let mut k = Kernel::default();
        let floor = bilinear([
            [0.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            [100.0, 0.0, 0.0],
            [100.0, 100.0, 0.0],
        ]);
        let wall = bilinear([
            [-10.0, 0.0, -10.0],
            [-10.0, 0.0, 10.0],
            [30.9, 0.0, -10.0],
            [30.9, 0.0, 10.0],
        ]);
        let (mut b, f) = sheet_on(&mut k, floor, 1e-6).unwrap();
        let sides = sides_meeting(
            &mut k,
            &wall,
            &mut Target {
                brep: &mut b,
                faces: &[f],
                solid: false,
            },
            1e-6,
        )
        .unwrap();
        assert_eq!(sides.inside, vec![BoxSide::UMax]);
    }

    /// The sides of the upright wall y = 50, z −10…10, x `x0…x1` that meet the inside of the floor
    /// z = 0, x and y 0…100, and those that meet its rim.
    fn sides_across_the_floor(x0: f64, x1: f64) -> [Vec<BoxSide>; 2] {
        let mut k = Kernel::default();
        let floor = bilinear([
            [0.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            [100.0, 0.0, 0.0],
            [100.0, 100.0, 0.0],
        ]);
        let wall = bilinear([
            [x0, 50.0, -10.0],
            [x0, 50.0, 10.0],
            [x1, 50.0, -10.0],
            [x1, 50.0, 10.0],
        ]);
        let (mut b, f) = sheet_on(&mut k, floor, 1e-6).unwrap();
        let mut target = Target {
            brep: &mut b,
            faces: &[f],
            solid: false,
        };
        let sides = sides_meeting(&mut k, &wall, &mut target, 1e-6).unwrap();
        // the one rim there is: the border, 100 by 100 (the edges' boxes are loose)
        assert!(sides
            .on_rim
            .iter()
            .all(|r| (r.rim - 100.0 * 2.0_f64.sqrt()).abs() < 10.0 && !r.at.is_empty()));
        [sides.inside, sides.on_rim.iter().map(|r| r.side).collect()]
    }

    /// A wall as wide as the floor ends on its rim at both sides, one that runs past it meets nothing
    /// with its sides, and one that ends inside at x = 50 meets the inside there only.
    #[test]
    fn a_side_that_ends_on_the_rim_is_told_from_one_that_ends_inside() {
        use BoxSide::{UMax, UMin};
        assert_eq!(
            sides_across_the_floor(0.0, 100.0),
            [vec![], vec![UMin, UMax]]
        );
        assert_eq!(sides_across_the_floor(-1.0, 101.0), [vec![], vec![]]);
        assert_eq!(sides_across_the_floor(0.0, 50.0), [vec![UMax], vec![UMin]]);
        assert_eq!(sides_across_the_floor(-1.0, 50.0), [vec![UMax], vec![]]);
        assert_eq!(
            sides_across_the_floor(50.0, 100.0),
            [vec![UMin], vec![UMax]]
        );
    }
}

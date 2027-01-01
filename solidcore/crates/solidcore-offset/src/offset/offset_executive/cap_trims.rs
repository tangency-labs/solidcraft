//! Defer trims where a transverse cylinder cuts a planar opening and its side.
//!
//! Upstream: none. Mating a cap edge independently loses its branch when
//! the cap shrinks to a point. The opposite chord still has two ends on
//! the inset side, so it wins over the tangent or missing chord. That
//! produces a simple loop on the wrong side. Crossing-loop resolution
//! cannot tell it from a surviving cap. At a cylinder contact even the
//! number of side pieces changes, so there is no pair of old edges to mate.
//!
//! Continue the adjacent rulings across the cut on the private offset
//! source. The ordinary executive offsets those walls and every other
//! feature together. Trim that offset by the cap and bore supports as a
//! set, so the same intersection bounds both walls even at a tangency.
//! No recursion. One section and one trim per bore and closed cap at most.

use std::collections::BTreeSet;

use super::cancel::privately;
use super::clip::{cutter_beyond, face_hull, projection};
use super::consumed::{plane, Plane};
use crate::boolean::api_brep::boolean_difference;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::offset::offset_faces::OffsetFacesExecutive;
use crate::offset::thin_features::oriented_cylinder;
use crate::primitive::api_primitives::{create_box, create_cylinder_on};
use crate::topology::brep::{p1 as bp1, p2 as bp2, p5 as bp5};
use crate::topology::edge;
use crate::topology::face::{p2 as face2, p4 as face4};
use crate::topology::loopuse::notify_ref;
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::offset_executive::cap_trims";

struct Cylinder {
    origin: Point3,
    axis: Vec3,
    radius: f64,
    faces: Vec<FaceId>,
}

impl Cylinder {
    fn same(&self, q: Point3, axis: Vec3, r: f64) -> bool {
        let delta = q - self.origin;
        let rounding = gamma(64) * (delta.length() + self.radius + r);
        self.axis.cross(axis).length() <= gamma(64)
            && delta.cross(self.axis).length() <= rounding
            && (self.radius - r).abs() <= rounding
    }
}

struct Rim {
    side: Cylinder,
    bores: Vec<Cylinder>,
    top: Point3,
    normal: Vec3,
    caps: BTreeSet<FaceId>,
    lower: Vec<FaceId>,
}

fn neighbours(b: &Brep, f: FaceId) -> Result<BTreeSet<FaceId>> {
    let mut adjacent = BTreeSet::new();
    for e in face4::edges(b, f, None, false, None)? {
        adjacent.extend(edge::faces(b, e, None)?);
    }
    adjacent.remove(&f);
    Ok(adjacent)
}

/// Start at the opening. Only the walls at this rim need to continue
/// along the opening normal. Other faces bound how far down we may
/// section the input without disturbing a separate feature.
fn rim(k: &Kernel, b: &Brep, opening: FaceId, end: Plane) -> Result<Option<Rim>> {
    let n = end.normal;
    let adjacent = neighbours(b, opening)?;
    let mut side = None;
    let mut bores: Vec<Cylinder> = Vec::new();
    for &f in &adjacent {
        let Some((origin, axis, radius, outward)) = oriented_cylinder(k, b, f)? else {
            continue;
        };
        let cylinder = Cylinder {
            origin,
            axis,
            radius,
            faces: Vec::new(),
        };
        if outward && axis.cross(n).length() <= gamma(64) {
            side = Some(cylinder);
        } else if !outward
            && axis.cross(n).length() > gamma(64)
            && !bores.iter().any(|c| c.same(origin, axis, radius))
        {
            bores.push(cylinder);
        }
    }
    let Some(mut side) = side else {
        return Ok(None);
    };
    if bores.is_empty() {
        return Ok(None);
    }
    let mut caps = BTreeSet::new();
    let mut lower = Vec::new();
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if f == opening {
            continue;
        }
        if let Some(p) = plane(b, f)? {
            if on_plane(p, end, b.tolerance()) {
                caps.insert(f);
                continue;
            }
            if adjacent.contains(&f) && p.normal.dot(n).abs() <= gamma(64) {
                continue;
            }
        } else if let Some((q, a, r, outward)) = oriented_cylinder(k, b, f)? {
            if outward && side.same(q, a, r) {
                side.faces.push(f);
                continue;
            }
            if !outward {
                if let Some(hole) = bores.iter_mut().find(|c| c.same(q, a, r)) {
                    hole.faces.push(f);
                    continue;
                }
            }
        }
        lower.push(f);
    }
    let top = side.origin + n * (end.origin - side.origin).dot(n);
    Ok(Some(Rim {
        side,
        bores,
        top,
        normal: n,
        caps,
        lower,
    }))
}

fn on_plane(p: Plane, end: Plane, tolerance: f64) -> bool {
    p.normal.dot(end.normal) > 0.0
        && p.normal.cross(end.normal).length() <= gamma(64)
        && (p.origin - end.origin).dot(end.normal).abs() <= tolerance
}

struct Cut {
    centre: Point3,
    across: Vec3,
    cap: Option<FaceId>,
    deepest: f64,
}

/// The bore must open on the selected face and the cylindrical side.
/// A closed piece of the end is identified by its common edge with the
/// bore, even when the drill is centred and its axis is reversed.
fn cut(
    k: &Kernel,
    b: &mut Brep,
    rim: &Rim,
    hole: &Cylinder,
    opening: FaceId,
    wall: f64,
) -> Result<Option<Cut>> {
    let n = rim.normal;
    let a = hole.axis;
    let cos = n.cross(a).length();
    if !cos.is_finite() || cos <= gamma(64) {
        return Ok(None);
    }
    let mut y = n.cross(a).unitize()?;
    let x = y.cross(n);
    let q = hole.origin;
    let centre = q + a * ((rim.top - q).dot(x) / cos);
    let mut cap = None;
    let mut side = false;
    for &f in &hole.faces {
        for e in face4::edges(b, f, None, false, None)? {
            for other in edge::faces(b, e, None)? {
                if rim.side.faces.contains(&other) {
                    side = true;
                } else if rim.caps.contains(&other) {
                    if cap.is_some_and(|c| c != other) {
                        return Ok(None);
                    }
                    cap = Some(other);
                } else if other != opening && !hole.faces.contains(&other) {
                    return Ok(None);
                }
            }
        }
    }
    if !side {
        return Ok(None);
    }
    if let Some(face) = cap {
        // At tangency the entire shared edge lies in the bore's middle
        // plane. Orient the step once, from inside the piece that stays.
        let inside =
            face2::calculate_an_internal_point(k, b, face).map_err(|e| failure(e, face))?;
        let (lo, hi) = projection(inside, centre, y);
        let tol = b.tolerance().max(face2::tolerance(b, face)?);
        if !lo.is_finite() || !hi.is_finite() || (lo <= tol && hi >= -tol) {
            return Err(SolidError::offset(
                OP,
                OffsetFailure::LoopGapUncertified { face: Some(face) },
            ));
        }
        if hi < -tol {
            y = -y;
        }
    }
    let radius = rim.side.radius - wall;
    let d = (centre - rim.top).dot(y);
    let depth = (rim.top - centre).dot(n);
    let sin = a.dot(n).abs();
    // Bound the distance from the drill axis over the whole vertical
    // step. Its ends are on the inset circle at x² = radius² - d².
    let span = (radius * radius - d * d).max(0.0).sqrt();
    let reach = depth.abs().max((depth - wall).abs()) * cos + span * sin;
    let enlarged = hole.radius + wall;
    // The drill can clip the inset floor, or meet the inset side even
    // with its axis outside. Only the closed side needs a step then,
    // and only where the plane through the axis cuts the inset disc.
    if !(d > -radius && d < radius + enlarged) {
        return Ok(None);
    }
    if let Some(face) = cap {
        // The auxiliary cut must leave no vertical face. Once the bore
        // separates the two end faces, losing its wall is not a valid trim.
        if d < radius && (!reach.is_finite() || reach + b.tolerance() >= enlarged) {
            return Err(SolidError::offset(
                OP,
                OffsetFailure::LoopGapUncertified { face: Some(face) },
            ));
        }
    } else if sin <= gamma(64) || radius - d.abs() > enlarged + b.tolerance() {
        // A leaning bore can leave one connected end face even though
        // the enlarged bore splits the opening. There is no step then.
        return Ok(None);
    }
    Ok(Some(Cut {
        centre,
        across: y,
        cap,
        deepest: depth + (rim.side.radius * sin + hole.radius) / cos,
    }))
}

/// Merge the contributors through their registered handlers. Attaching a
/// second copy with the same id would hide it from the attribute reader.
/// The normal offset marks the continued supports. Trims made afterwards
/// need a fresh role of their own, independent of any previous operation.
fn carry(
    b: &Brep,
    sources: &[FaceId],
    target: &mut Brep,
    face: FaceId,
    offset: bool,
) -> Result<()> {
    let mut store = crate::geom::attribute::AttributeStore::default();
    let out = super::attributes::result_key(EntityRef::Face(face)).key;
    for &f in sources {
        let from = notify_ref(EntityRef::Face(f)).key;
        for (_, attr) in b.entity_attributes(EntityRef::Face(f)) {
            if attr.behavior().is_copy() && attr.attribute_id() != ids::OFFSET_ROLE {
                let h = store.insert(attr.make_copy())?;
                store.add_attribute(from, h)?;
                store.merge(h, from, out, out)?;
            }
        }
    }
    for h in store.attributes(out) {
        if let Some(a) = store.get(h) {
            target.add_attribute(EntityRef::Face(face), a.make_copy())?;
        }
    }
    if offset {
        target.add_attribute(
            EntityRef::Face(face),
            Attribute::long(ids::OFFSET_ROLE, ids::OFFSET_ROLE_COPY, Behavior::Copy),
        )?;
    }
    Ok(())
}

/// Section below the original intersections, before moving any faces.
/// The enlarged bore can therefore meet a floor or another offset wall.
fn split_depth(k: &Kernel, b: &Brep, rim: &Rim, cuts: &[Cut]) -> Result<Option<f64>> {
    let upper = cuts.iter().fold(0.0_f64, |h, cut| h.max(cut.deepest));
    let mut lower = f64::INFINITY;
    for &f in &rim.lower {
        k.check_cancelled(OP)?;
        if !face_hull(k, b, f, &mut |q| {
            let (depth, _) = projection(q, rim.top, -rim.normal);
            lower = lower.min(depth);
            depth.is_finite()
        })? {
            return Ok(None);
        }
    }
    Ok((lower.is_finite() && upper + 2.0 * b.tolerance() < lower).then_some(0.5 * (upper + lower)))
}

fn section(b: &Brep, end: Plane) -> Result<FaceId> {
    let mut found = None;
    for f in bp1::faces(b, None)? {
        if plane(b, f)?.is_some_and(|p| on_plane(p, end, b.tolerance()))
            && found.replace(f).is_some()
        {
            return Err(SolidError::invalid_input(OP, "disconnected section"));
        }
    }
    found.ok_or_else(|| SolidError::invalid_input(OP, "missing section"))
}

/// Extend the section of the original walls up to the opening. A piece
/// separated by contact with a bore can end above the section entirely.
fn continue_walls(
    k: &mut Kernel,
    b: &Brep,
    rim: &Rim,
    opening: FaceId,
    h: f64,
) -> Result<(Brep, FaceId)> {
    let end = Plane {
        origin: rim.top,
        normal: rim.normal,
    };
    let split = Plane {
        origin: end.origin - end.normal * h,
        ..end
    };
    let cutter = cutter_beyond(k, b, split)?
        .ok_or_else(|| SolidError::invalid_input(OP, "unbounded rim cut"))?;
    let mut base = boolean_difference(k, b.clone_standing_for_self_keeping_definitions()?, cutter)?;
    base.refresh_cached_topology();
    let cut = section(&base, split)?;
    OffsetFacesExecutive::new().offset_faces(k, &mut base, &[cut], h)?;
    let open = section(&base, end)?;
    carry(b, &[opening], &mut base, open, false)?;
    for f in neighbours(&base, open)? {
        if let Some((q, a, r, true)) = oriented_cylinder(k, &base, f)? {
            if rim.side.same(q, a, r) {
                // Extending a short wall can leave an intermediate vertex
                // on its chart seam. Offset the whole ruling so a moved
                // end cannot overtake that artificial split.
                let mut splits = Vec::new();
                for v in face4::vertices(&base, f, None, false, None)? {
                    if crate::topology::vertex::faces(&base, v)?.as_slice() == [f] {
                        splits.push(v);
                    }
                }
                if !splits.is_empty() {
                    crate::topology::brep::seam_turn::join_split_ends(k, &mut base, f, &splits)?;
                }
                base.clear_attributes(EntityRef::Face(f))?;
                carry(b, &rim.side.faces, &mut base, f, false)?;
            }
        }
    }
    Ok((base, open))
}

pub(super) struct Trims {
    tools: Vec<Brep>,
    bores: Vec<Cylinder>,
    wall: f64,
    opening: FaceId,
}

fn tools(k: &mut Kernel, b: &Brep, rim: &Rim, cuts: &[Cut], wall: f64) -> Result<Vec<Brep>> {
    let n = rim.normal;
    let r = rim.side.radius - wall;
    let mut tools = Vec::new();
    for (hole, cut) in rim.bores.iter().zip(cuts) {
        k.check_cancelled(OP)?;
        let y = cut.across;
        let d = (cut.centre - rim.top).dot(y);
        if let Some(cap) = cut.cap.filter(|_| d < r) {
            let mut step = create_box(
                k,
                Point3::new(-2.0 * r, d, -wall),
                4.0 * r,
                2.0 * r - d,
                2.0 * wall,
            )?;
            let place = Axis2Placement::from_stored(rim.top, y.cross(n), y);
            bp5::transform(k, &mut step, &place, None, false)?;
            bp2::set_tolerance(k, &mut step, b.tolerance(), false, true)?;
            for f in bp1::faces(&step, None)? {
                if plane(&step, f)?.is_some_and(|p| p.normal.dot(n) < -0.5) {
                    carry(b, &[cap], &mut step, f, true)?;
                }
            }
            tools.push(step);
        }
        // Project along the opening. Even the closest point on an
        // end disc lies beyond the side by the projected radius bound.
        let length = (rim.side.radius + hole.radius + wall) / n.cross(hole.axis).length();
        let a = hole.axis;
        let up = (n - a * n.dot(a)).unitize()?;
        let frame = Axis2Placement::from_stored(cut.centre - a * length, up, a.cross(up));
        let mut tool = create_cylinder_on(k, &frame, hole.radius + wall, 2.0 * length)?;
        bp2::set_tolerance(k, &mut tool, b.tolerance(), false, true)?;
        for f in bp1::faces(&tool, None)? {
            if plane(&tool, f)?.is_none() {
                carry(b, &hole.faces, &mut tool, f, true)?;
            }
        }
        tools.push(tool);
    }
    Ok(tools)
}

impl Trims {
    pub(super) fn apply(self, k: &mut Kernel, mut inside: Brep) -> Result<Brep> {
        privately(k, |k| {
            for tool in self.tools {
                k.check_cancelled(OP)?;
                inside = boolean_difference(k, inside, tool)?;
            }
            inside.refresh_cached_topology();
            // A missing wall can still leave a closed manifold. Check the actual
            // supports after all cuts, including those sharing the same side.
            let mut missing = self.bores;
            for f in bp1::faces(&inside, None)? {
                if let Some((q, axis, radius, false)) = oriented_cylinder(k, &inside, f)? {
                    missing.retain(|bore| !bore.same(q, axis, radius - self.wall));
                }
            }
            if let Some(bore) = missing.first() {
                return Err(SolidError::offset(
                    OP,
                    OffsetFailure::LoopGapUncertified {
                        face: bore.faces.first().copied(),
                    },
                ));
            }
            Ok(inside)
        })
        .map_err(|e| failure(e, self.opening))
    }
}

fn failure(e: SolidError, opening: FaceId) -> SolidError {
    if e.is_unported_or_cancelled() || e.offset_failure().is_some() {
        return e;
    }
    Failure::new(
        OP,
        OffsetFailure::LoopGapUncertified {
            face: Some(opening),
        },
    )
    .caused_by(e)
    .into_error()
}

/// Remove the rim intersections from the private source and keep their
/// offset supports for simultaneous trimming with the other offset faces.
pub(super) fn defer(
    k: &mut Kernel,
    b: &mut Brep,
    open: &mut [FaceId],
    wall: f64,
) -> Result<Option<Trims>> {
    let [selected] = open else { return Ok(None) };
    let opening = *selected;
    let Some(end) = plane(b, opening)? else {
        return Ok(None);
    };
    let Some(rim) = rim(k, b, opening, end)? else {
        return Ok(None);
    };
    if rim.side.radius <= wall {
        return Ok(None);
    }
    let mut caps = BTreeSet::new();
    let mut cuts = Vec::new();
    for bore in &rim.bores {
        let Some(c) = cut(k, b, &rim, bore, opening, wall)? else {
            return Ok(None);
        };
        if let Some(f) = c.cap {
            if !caps.insert(f) {
                return Ok(None);
            }
        }
        cuts.push(c);
    }
    if caps != rim.caps {
        return Ok(None);
    }
    let Some(h) = split_depth(k, b, &rim, &cuts)? else {
        return Ok(None);
    };
    let (source, face, tools) = privately(k, |k| {
        let (source, face) = continue_walls(k, b, &rim, opening, h)?;
        Ok((source, face, tools(k, b, &rim, &cuts, wall)?))
    })
    .map_err(|e| failure(e, opening))?;
    *b = source;
    *selected = face;
    Ok(Some(Trims {
        tools,
        bores: rim.bores,
        wall,
        opening,
    }))
}

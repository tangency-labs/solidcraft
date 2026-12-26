//! An inward shell of round stock cut through its open end by transverse bores.
//!
//! Upstream: none. A cap of the end plane beyond a bore can shrink to a point
//! or disappear as the side moves in and the bore grows. Its boundary can also
//! span several faces across a seam or a contact between the cylinders. Mating
//! the original edges individually can then trim both sides to the same chord.
//!
//! Form the cavity from the offset supports together. Lower each closed cap
//! by the wall, terminating its plane inside the enlarged bore. The cylinder
//! difference trims both planes and the side by the same intersection, including
//! at tangency. No original edge or intermediate face id has to survive a cut.
//! Where another feature lies below the enlarged bores, split the stock
//! across a clear cylindrical band and offset the lower part with the cut
//! plane open. Unite the cavities on that plane before shell subtraction.
//! No recursion. At most one cut per cap and bore and one separating plane.

use std::collections::BTreeSet;

use super::cancel::privately;
use super::clip::{cutter_beyond, face_hull, projection};
use super::consumed::{plane, Plane};
use super::isolated;
use super::p2::ShellOptions;
use super::step_gaps::LoopGaps;
use crate::boolean::api_brep::{boolean_difference, boolean_union};
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::math::gamma;
use crate::offset::thin_features::oriented_cylinder;
use crate::primitive::api_primitives::{create_box, create_cylinder_on};
use crate::topology::brep::{p1 as bp1, p2 as bp2, p5 as bp5};
use crate::topology::edge;
use crate::topology::face::p4 as face4;
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::offset_executive::rim_bores";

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

struct Bar {
    side: Cylinder,
    bores: Vec<Cylinder>,
    top: Point3,
    normal: Vec3,
    height: f64,
    bottom: FaceId,
    caps: BTreeSet<FaceId>,
    lower: Vec<FaceId>,
}

/// Group cylinder pieces across seams and contacts. Only holes touching
/// the opening belong to the rim. Other features must clear it below.
fn bar(k: &Kernel, b: &Brep, opening: FaceId, end: Plane) -> Result<Option<Bar>> {
    let n = end.normal;
    let mut side: Option<Cylinder> = None;
    let mut bores: Vec<Cylinder> = Vec::new();
    let mut caps = BTreeSet::new();
    let mut base = None;
    let mut lower = Vec::new();
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if f == opening {
            continue;
        }
        if let Some(p) = plane(b, f)? {
            if p.normal.cross(n).length() > gamma(64) {
                return Ok(None);
            }
            let h = (end.origin - p.origin).dot(n);
            if p.normal.dot(n) > 0.0 && h.abs() <= b.tolerance() {
                caps.insert(f);
            } else if p.normal.dot(n) < 0.0 && h > 0.0 && base.is_none() {
                base = Some((f, h));
            } else {
                return Ok(None);
            }
            continue;
        }
        let Some((origin, axis, radius, outward)) = oriented_cylinder(k, b, f)? else {
            lower.push(f);
            continue;
        };
        let cylinder = Cylinder {
            origin,
            axis,
            radius,
            faces: vec![f],
        };
        if outward {
            if axis.cross(n).length() > gamma(64) {
                return Ok(None);
            }
            if let Some(s) = &mut side {
                if !s.same(origin, axis, radius) {
                    return Ok(None);
                }
                s.faces.push(f);
            } else {
                side = Some(cylinder);
            }
        } else if let Some(hole) = bores.iter_mut().find(|c| c.same(origin, axis, radius)) {
            hole.faces.push(f);
        } else {
            bores.push(cylinder);
        }
    }
    let (Some((bottom, height)), Some(side)) = (base, side) else {
        return Ok(None);
    };
    let mut rim = BTreeSet::new();
    for e in face4::edges(b, opening, None, false, None)? {
        rim.extend(edge::faces(b, e, None)?);
    }
    bores.retain(|hole| {
        if hole.faces.iter().any(|f| rim.contains(f)) {
            true
        } else {
            lower.extend(&hole.faces);
            false
        }
    });
    if bores.is_empty() {
        return Ok(None);
    }
    let top = side.origin + n * (end.origin - side.origin).dot(n);
    Ok(Some(Bar {
        side,
        bores,
        top,
        normal: n,
        height,
        bottom,
        caps,
        lower,
    }))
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
fn cut(b: &Brep, bar: &Bar, hole: &Cylinder, opening: FaceId, wall: f64) -> Result<Option<Cut>> {
    let n = bar.normal;
    let a = hole.axis;
    let cos = n.cross(a).length();
    if !cos.is_finite() || cos <= gamma(64) {
        return Ok(None);
    }
    let mut y = n.cross(a).unitize()?;
    let x = y.cross(n);
    let q = hole.origin;
    let centre = q + a * ((bar.top - q).dot(x) / cos);
    let mut cap = None;
    let mut side = false;
    for &f in &hole.faces {
        for e in face4::edges(b, f, None, false, None)? {
            for other in edge::faces(b, e, None)? {
                if bar.side.faces.contains(&other) {
                    side = true;
                } else if bar.caps.contains(&other) {
                    if cap.is_some_and(|c| c != other) {
                        return Ok(None);
                    }
                    let Some(v) = edge::start_vertex(b, e)? else {
                        return Ok(None);
                    };
                    if (b.vertex(v)?.point - q).dot(y) < 0.0 {
                        y = -y;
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
    let radius = bar.side.radius - wall;
    let d = (centre - bar.top).dot(y);
    let depth = (bar.top - centre).dot(n);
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
        deepest: depth + (bar.side.radius * sin + enlarged) / cos,
    }))
}

fn carry(b: &Brep, source: FaceId, target: &mut Brep, face: FaceId) -> Result<()> {
    for (_, attribute) in b.entity_attributes(EntityRef::Face(source)) {
        if attribute.behavior().is_copy() {
            target.add_attribute(EntityRef::Face(face), attribute.make_copy())?;
        }
    }
    Ok(())
}

/// A plane in the clear band. The bore reaches at most `deepest` below
/// the opening over the entire stock. Each lower face can move up by at
/// most the wall along its normal. Bound it over its whole control hull.
fn split_depth(k: &Kernel, b: &Brep, bar: &Bar, cuts: &[Cut], wall: f64) -> Result<Option<f64>> {
    let upper = cuts.iter().fold(wall, |h, cut| h.max(cut.deepest));
    let mut lower = bar.height;
    for &f in &bar.lower {
        k.check_cancelled(OP)?;
        if !face_hull(k, b, f, &mut |q| {
            let (depth, _) = projection(q, bar.top, -bar.normal);
            lower = lower.min(depth);
            depth.is_finite()
        })? {
            return Ok(None);
        }
    }
    lower -= wall;
    Ok((upper + 2.0 * b.tolerance() < lower).then_some(0.5 * (upper + lower)))
}

fn lower_cavity(k: &mut Kernel, b: &Brep, split: Plane, options: ShellOptions) -> Result<Brep> {
    let cutter = cutter_beyond(k, b, split)?
        .ok_or_else(|| SolidError::invalid_input(OP, "unbounded rim cut"))?;
    let mut base = boolean_difference(k, b.clone_standing_for_self_keeping_definitions()?, cutter)?;
    base.refresh_cached_topology();
    let mut open = Vec::new();
    for f in bp1::faces(&base, None)? {
        if plane(&base, f)?.is_some_and(|p| {
            p.normal.dot(split.normal) > 0.0
                && p.normal.cross(split.normal).length() <= gamma(64)
                && (p.origin - split.origin).dot(split.normal).abs() <= b.tolerance()
        }) {
            open.push(f);
        }
    }
    if open.len() != 1 || !bp2::is_manifold_solid(&base)? {
        return Err(SolidError::invalid_input(OP, "missing section of bar"));
    }
    isolated::private_cavity(k, &mut base, options, &open, false, LoopGaps::default())
}

fn build(
    k: &mut Kernel,
    b: &Brep,
    bar: &Bar,
    opening: FaceId,
    cuts: &[Cut],
    options: ShellOptions,
    h: f64,
) -> Result<Brep> {
    let wall = -options.offset.distance;
    let n = bar.normal;
    let y = cuts
        .first()
        .ok_or_else(|| SolidError::invalid_input(OP, "missing bore"))?
        .across;
    let r = bar.side.radius - wall;
    let frame = Axis2Placement::from_stored(bar.top - n * h, y.cross(n), y);
    let mut inside = create_cylinder_on(k, &frame, r, h)?;
    bp2::set_tolerance(k, &mut inside, b.tolerance(), false, true)?;
    for f in bp1::faces(&inside, None)? {
        let source = match plane(&inside, f)? {
            Some(p) if p.normal.dot(n) > 0.0 => opening,
            Some(_) if bar.lower.is_empty() => bar.bottom,
            Some(_) => continue,
            None => *bar
                .side
                .faces
                .first()
                .ok_or_else(|| SolidError::invalid_input(OP, "missing side"))?,
        };
        carry(b, source, &mut inside, f)?;
    }
    for (hole, cut) in bar.bores.iter().zip(cuts) {
        k.check_cancelled(OP)?;
        let y = cut.across;
        let d = (cut.centre - bar.top).dot(y);
        if let Some(cap) = cut.cap.filter(|_| d < r) {
            let mut step = create_box(
                k,
                Point3::new(-2.0 * r, d, -wall),
                4.0 * r,
                2.0 * r - d,
                2.0 * wall,
            )?;
            let place = Axis2Placement::from_stored(bar.top, y.cross(n), y);
            bp5::transform(k, &mut step, &place, None, false)?;
            bp2::set_tolerance(k, &mut step, b.tolerance(), false, true)?;
            for f in bp1::faces(&step, None)? {
                if plane(&step, f)?.is_some_and(|p| p.normal.dot(n) < -0.5) {
                    carry(b, cap, &mut step, f)?;
                }
            }
            inside = boolean_difference(k, inside, step)?;
        }
        // By the triangle inequality both drill ends lie beyond the
        // entire bar, including when the axis slopes towards the opening.
        let length = bar.height + bar.side.radius + (cut.centre - bar.top).length();
        let a = hole.axis;
        let up = (n - a * n.dot(a)).unitize()?;
        let frame = Axis2Placement::from_stored(cut.centre - a * length, up, a.cross(up));
        let mut tool = create_cylinder_on(k, &frame, hole.radius + wall, 2.0 * length)?;
        bp2::set_tolerance(k, &mut tool, b.tolerance(), false, true)?;
        for f in bp1::faces(&tool, None)? {
            if plane(&tool, f)?.is_none() {
                for &source in &hole.faces {
                    carry(b, source, &mut tool, f)?;
                }
            }
        }
        inside = boolean_difference(k, inside, tool)?;
    }
    if !bar.lower.is_empty() {
        let split = Plane {
            origin: bar.top - n * h,
            normal: n,
        };
        let base = lower_cavity(k, b, split, options)?;
        inside = boolean_union(k, base, inside)?;
    }
    inside.refresh_cached_topology();
    // A missing wall can still leave a closed manifold. Check the actual
    // supports after all cuts, including those sharing the same side.
    let mut missing: Vec<_> = bar.bores.iter().collect();
    for f in bp1::faces(&inside, None)? {
        if let Some((q, axis, radius, false)) = oriented_cylinder(k, &inside, f)? {
            missing.retain(|bore| !bore.same(q, axis, radius - wall));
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
}

/// The private cavity of a bar with an opening at a transverse bore.
/// Other arrangements keep the general shell construction.
pub(super) fn cavity(
    k: &mut Kernel,
    b: &Brep,
    open: &[FaceId],
    options: ShellOptions,
) -> Result<Option<Brep>> {
    let wall = -options.offset.distance;
    let &[opening] = open else { return Ok(None) };
    let Some(end) = plane(b, opening)? else {
        return Ok(None);
    };
    let Some(bar) = bar(k, b, opening, end)? else {
        return Ok(None);
    };
    if !(bar.side.radius > wall && bar.height > wall) {
        return Ok(None);
    }
    let mut caps = BTreeSet::new();
    let mut cuts = Vec::new();
    for bore in &bar.bores {
        let Some(c) = cut(b, &bar, bore, opening, wall)? else {
            return Ok(None);
        };
        if let Some(f) = c.cap {
            if !caps.insert(f) {
                return Ok(None);
            }
        }
        cuts.push(c);
    }
    if caps != bar.caps {
        return Ok(None);
    }
    let h = if bar.lower.is_empty() {
        bar.height - wall
    } else if let Some(h) = split_depth(k, b, &bar, &cuts, wall)? {
        h
    } else {
        return Ok(None);
    };
    let result = privately(k, |k| build(k, b, &bar, opening, &cuts, options, h));
    match result {
        Ok(inside) => Ok(Some(inside)),
        Err(e) if e.is_unported_or_cancelled() || e.offset_failure().is_some() => Err(e),
        Err(e) => Err(Failure::new(
            OP,
            OffsetFailure::LoopGapUncertified {
                face: Some(opening),
            },
        )
        .caused_by(e)
        .into_error()),
    }
}

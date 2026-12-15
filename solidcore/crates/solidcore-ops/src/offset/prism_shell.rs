//! The shell of a uniform prism with one end face opened, by a recipe of exact kernel calls: the
//! body less the prism of its section moved in by the wall. Not upstream.
//!
//! **When it is taken.** The kernel proves the body a uniform prism along the opened face's
//! normal ([`measure::section`]), with the opened face one of its two end faces and a section of
//! one outer loop the closed-form inset covers ([`inset_convex_loop`]: a convex loop of lines and
//! arcs, every segment keeping its length and radius at the wall), a wall thinner than the prism
//! is tall, and each side face found as exactly one section segment's. Anything else is `None`,
//! and the caller takes the general shell ([`super::shell_with`]) as before.
//!
//! **What it makes.** For such a prism, the material within the wall of the faces left closed is
//! the body less the prism of the inset section from the wall above the closed end face to past
//! the opened one: every inner wall is a side face's offset (a plane moved along its normal, a
//! cylinder about the same axis with the wall less radius) and the floor is the closed end
//! face's, as the general shell makes them. The cut is the kernel's boolean.
//!
//! **History.** Each face of the cut prism is given the application attributes (an application's
//! provenance, [`crate::provenance`]) of the face it is the offset of, so the result's inner walls
//! and floor carry what the general shell's carry: the face each came from.
//!
//! Deviations: none (no upstream counterpart). Recursion: none.

use solidcore::boolean::api_brep as sm;
use solidcore::boolean::operand_tolerances::{matched_tolerances, sized_tolerances};
use solidcore::eval::Frame;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::tol::zone_tol3d;
use solidcore::intersect::point_class::{PointClassType, PointClassification};
use solidcore::math::{Point2, Vec2};
use solidcore::prism::extrude::extrude_region;
use solidcore::prism::inset::inset_convex_loop;
use solidcore::prism::measure;
use solidcore::prism::profile::{Loop2, Region2, Seg2};
use solidcore::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::p3::brep_copy;
use solidcore::{Brep, EntityRef, FaceId, Kernel, Vec3};

use crate::provenance::FIRST_ID;

/// The most section segments the route takes: it classifies one point per segment against each
/// face, so its cost grows with their product.
const MAX_SEGMENTS: usize = 64;

/// The shell of `b` with the face `open` opened and a wall of `wall` (> 0) inward from the rest,
/// when `b` is a prism the route covers (see the module): `None` otherwise, `b` untouched.
///
/// # Errors
/// The kernel's, from the section, the inset prism, the classification or the boolean.
pub(super) fn prism_shell(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> solidcore::Result<Option<Brep>> {
    let &[open] = open else { return Ok(None) };
    if !(wall.is_finite() && wall > 0.0) || !is_manifold_solid(b)? {
        return Ok(None);
    }
    let Some(frame) = frame_of(b, open)? else {
        return Ok(None);
    };
    let Some(s) = measure::section(k, b, &frame) else {
        return Ok(None);
    };
    let tol = s.tolerance.max(b.tolerance());
    if !s.region.holes.is_empty()
        || s.region.outer.segs.is_empty()
        || s.region.outer.segs.len() > MAX_SEGMENTS
        || !(wall < s.hi - s.lo - tol)
    {
        return Ok(None);
    }
    // The opened face lies on the frame's plane: level 0, the section's top or bottom.
    let (from, to, floor) = if s.hi.abs() <= tol {
        (s.lo + wall, s.hi + wall, s.lo)
    } else if s.lo.abs() <= tol {
        (s.lo - wall, s.hi - wall, s.hi)
    } else {
        return Ok(None);
    };
    let Some(inner) = inset_convex_loop(&s.region.outer, wall, tol) else {
        return Ok(None);
    };
    let place = Place { frame: &frame };
    // The faces each section segment and the floor lie on, in the body; none or several for any
    // of them and the route is not taken.
    let mid = (s.lo + s.hi) / 2.0;
    let inside = centre(&s.region.outer);
    let mut sources = Vec::with_capacity(inner.segs.len() + 1);
    for seg in &s.region.outer.segs {
        let Some(f) = only_face(k, b, place.at(seg.point_at(0.5), mid), tol)? else {
            return Ok(None);
        };
        sources.push(f);
    }
    let Some(bottom) = only_face(k, b, place.at(inside, floor), tol)? else {
        return Ok(None);
    };
    sources.push(bottom);
    let mut sorted = sources.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != sources.len()
        || sorted.contains(&open)
        || sorted.len() + 1 != b.face_list().len()
    {
        return Ok(None);
    }
    let region = Region2 {
        outer: inner.clone(),
        holes: Vec::new(),
    };
    let mut tool = extrude_region(k, &frame, &region, from, to)?;
    // Each face of the cut prism takes the provenance of the face it is the offset of.
    let level = (from + to) / 2.0;
    let inner_floor = if floor < 0.0 { from } else { to };
    let mut targets = Vec::with_capacity(sources.len());
    for seg in &inner.segs {
        let Some(g) = only_face(k, &mut tool, place.at(seg.point_at(0.5), level), tol)? else {
            return Ok(None);
        };
        targets.push(g);
    }
    let Some(g) = only_face(k, &mut tool, place.at(centre(&inner), inner_floor), tol)? else {
        return Ok(None);
    };
    targets.push(g);
    for (&f, &g) in sources.iter().zip(&targets) {
        let carried: Vec<_> = b
            .entity_attributes(EntityRef::Face(f))
            .into_iter()
            .filter(|(_, a)| a.attribute_id() >= FIRST_ID)
            .map(|(_, a)| a.make_copy())
            .collect();
        for a in carried {
            tool.add_attribute(EntityRef::Face(g), a)?;
        }
    }
    let mut body = brep_copy(k, b)?;
    sized_tolerances(k, &mut body, &mut tool)?;
    matched_tolerances(k, &mut body, &mut tool)?;
    let made = sm::boolean(k, body, tool, BooleanOperation::Difference)?.result;
    // The shell has the body's faces but the opened one, an inner wall for each side and the
    // floor: anything else is not the shell this route stands for.
    if made.face_list().len() != 2 * sources.len() || !is_manifold_solid(&made)? {
        return Ok(None);
    }
    Ok(Some(made))
}

/// The frame on the plane of face `f` of `b`, its normal the plane's: `None` for a face that is
/// not planar.
fn frame_of(b: &Brep, f: FaceId) -> solidcore::Result<Option<Frame>> {
    let Some(surface) = solidcore::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let (origin, normal, _) = plane.is_planar();
    let Ok(n) = normal.unitize() else {
        return Ok(None);
    };
    // Any axis square to the normal: the one from the axis it leans on least.
    let lean = if n.x.abs() <= n.y.abs() && n.x.abs() <= n.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if n.y.abs() <= n.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let Ok(x) = n.cross(lean).unitize() else {
        return Ok(None);
    };
    let y = n.cross(x);
    Ok(Some(Frame {
        origin: [origin.x, origin.y, origin.z],
        x_axis: [x.x, x.y, x.z],
        y_axis: [y.x, y.y, y.z],
    }))
}

/// Points of a frame in 3D.
struct Place<'a> {
    frame: &'a Frame,
}

impl Place<'_> {
    /// The point at `p` in the frame's plane, `level` along its normal.
    fn at(&self, p: Point2, level: f64) -> Vec3 {
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let (o, x, y) = (
            v(self.frame.origin),
            v(self.frame.x_axis),
            v(self.frame.y_axis),
        );
        o + x * p.x + y * p.y + x.cross(y) * level
    }
}

/// A point inside the convex loop `lp`: the mean of its segments' middles.
fn centre(lp: &Loop2) -> Point2 {
    let n = lp.segs.len().max(1);
    let sum = lp
        .segs
        .iter()
        .map(|s: &Seg2| s.point_at(0.5))
        .fold(Vec2::new(0.0, 0.0), |a, p| a + p);
    sum * (1.0 / n as f64)
}

/// The one face of `b` that `p` lies on, inside its boundary, when exactly one does.
fn only_face(k: &Kernel, b: &mut Brep, p: Vec3, tol: f64) -> solidcore::Result<Option<FaceId>> {
    let mut found = None;
    for f in b.face_list().to_vec() {
        let mut pc = PointClassification::new(zone_tol3d(k, tol));
        let Some(uv) = point_3d_classify_at(
            k,
            b,
            f,
            p,
            tol,
            true,
            &mut pc,
            Point3dClassifyOptions::default(),
        )?
        else {
            continue;
        };
        // (the classification drops the point onto the face's surface: it lies on the face only
        // where that drop moved it no further than the tolerance)
        let Some(surface) = solidcore::topology::face::p2::surface(b, f)? else {
            continue;
        };
        if surface.evaluate_point(k, uv)?.distance(p) > tol {
            continue;
        }
        if pc.point_class() == PointClassType::Face {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(f);
        }
    }
    Ok(found)
}

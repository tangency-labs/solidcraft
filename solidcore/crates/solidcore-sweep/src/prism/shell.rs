//! The shell of a uniform prism with one end face opened, by a recipe of exact kernel calls: the
//! body less the prism of its section moved in by the wall. Not upstream.
//!
//! **When it is taken.** The kernel proves the body a uniform prism along the opened face's
//! normal ([`measure::section`]), with the opened face one of its two end faces and a section of
//! one outer loop the closed-form inset covers ([`inset_convex_loop`]: a convex loop of lines and
//! arcs, every segment keeping its length and radius at the wall), a wall thinner than the prism
//! is tall, and each side face found as exactly one section segment's. Anything else is `None`,
//! and the caller takes the general shell as before.
//!
//! **What it makes.** For such a prism, the material within the wall of the faces left closed is
//! the body less the prism of the inset section from the wall above the closed end face to past
//! the opened one: every inner wall is a side face's offset (a plane moved along its normal, a
//! cylinder about the same axis with the wall less radius) and the floor is the closed end
//! face's, as the general shell makes them. The cut is the kernel's boolean.
//!
//! **History.** As the offset executive does, no face of the body keeps an offset role an earlier
//! offset left on it, each face of the cut prism is marked the offset copy of the face it is
//! the offset of (`ids::OFFSET_ROLE_COPY`) and carries that face's tags (ops' operand tag and an
//! application's provenance, ids at or above `ids::USER_1`), and each inner and rim edge and
//! vertex carries the propagating tags of the source edge or vertex it is the offset of: the
//! result's inner walls, floor, edges and vertices match the general shell's provenance.
//!
//! Deviations: none (no upstream counterpart). Recursion: none.

use std::collections::{BTreeMap, BTreeSet};

use super::extrude::extrude_region;
use super::inset::inset_convex_loop;
use super::measure;
use super::profile::{Loop2, Region2, Seg2};
use crate::eval::Frame;
use crate::geom::a_object::BooleanOperation;
use crate::geom::attribute::{ids, Attribute, AttributeValue, Behavior};
use crate::geom::tol::zone_tol3d;
use crate::geom::vector3d::Vec3;
use crate::math::{Point2, Vec2};
use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::p3::brep_copy;
use crate::topology::{edge, vertex, EdgeId, VertexId};
use crate::{Brep, FaceId, Kernel, SolidError};
use solidcore_kernel::boolean::api_brep as sm;
use solidcore_kernel::boolean::operand_tolerances::{
    matched_tolerances_or_other_clearance, sized_tolerances,
};
use solidcore_kernel::intersect::point_class::{PointClassType, PointClassification};
use solidcore_kernel::EntityRef;

/// The most section segments the route takes: it classifies one point per segment against each
/// face, so its cost grows with their product.
const MAX_SEGMENTS: usize = 64;

/// The shell of `b` with the face `open` opened and a wall of `wall` (> 0) inward from the rest,
/// when `b` is a prism the route covers (see the module): `None` otherwise, `b`'s shape
/// untouched. A route that fails on the way (the section, the inset prism, a classification or
/// the boolean refusing) is `None` too, so the caller's general shell builds what it built
/// before: the route only ever makes a shell sooner, never refuses one.
///
/// # Errors
/// Only a stop: the kernel's [`SolidError::Cancelled`] or [`SolidError::OutOfFuel`], which the
/// general shell would meet too.
pub fn prism_shell(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> crate::Result<Option<Brep>> {
    match route(k, b, open, wall) {
        Ok(Ok(made)) => {
            ROUTES_TAKEN.with(|n| n.set(n.get().saturating_add(1)));
            Ok(Some(made))
        }
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Ok(Err(_)) | Err(_) => Ok(None),
    }
}

thread_local! {
    /// How many shells [`prism_shell`] has built on this thread ([`routes_taken`]).
    static ROUTES_TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many shells [`prism_shell`] has built on this thread: a test that the route, not the
/// general shell after it, made a shell reads it before and after.
#[must_use]
pub fn routes_taken() -> usize {
    ROUTES_TAKEN.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    /// Tests only: the route fails with a kernel error once it has proved the prism, to show the
    /// failure falls through to the general shell.
    static FAIL_AFTER_SECTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`prism_shell`], with why the route is not taken where it is not.
pub(crate) fn route(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> crate::Result<Result<Brep, &'static str>> {
    let &[open] = open else {
        return Ok(Err("not one opened face"));
    };
    if !wall.is_finite() || wall <= 0.0 || !is_manifold_solid(b)? {
        return Ok(Err("no wall or not a manifold solid"));
    }
    let Some(frame) = frame_of(b, open)? else {
        return Ok(Err("the opened face is not planar"));
    };
    let Some(s) = measure::section(k, b, &frame) else {
        return Ok(Err("not proved a uniform prism along the opened face"));
    };
    #[cfg(test)]
    if FAIL_AFTER_SECTION.with(std::cell::Cell::get) {
        return Err(SolidError::invalid_input(
            "prism::shell",
            "a failure the test forces",
        ));
    }
    let tol = s.tolerance.max(b.tolerance());
    if !s.region.holes.is_empty()
        || s.region.outer.segs.is_empty()
        || s.region.outer.segs.len() > MAX_SEGMENTS
        || wall.partial_cmp(&(s.hi - s.lo - tol)) != Some(std::cmp::Ordering::Less)
    {
        return Ok(Err(
            "a section with holes, none, or too many segments; or a wall as tall as the prism",
        ));
    }
    // The opened face lies on the frame's plane: level 0, the section's top or bottom.
    let (from, to, floor) = if s.hi.abs() <= tol {
        (s.lo + wall, s.hi + wall, s.lo)
    } else if s.lo.abs() <= tol {
        (s.lo - wall, s.hi - wall, s.hi)
    } else {
        return Ok(Err("the opened face is no end face"));
    };
    let Some(inner) = inset_convex_loop(&s.region.outer, wall, tol) else {
        return Ok(Err("the inset does not cover the section"));
    };
    let place = Place { frame: &frame };
    // The faces each section segment and the floor lie on, in the body; none or several for any
    // of them and the route is not taken.
    let mid = (s.lo + s.hi) / 2.0;
    let inside = centre(&s.region.outer);
    let mut sources = Vec::new();
    for seg in &s.region.outer.segs {
        let Some(f) = only_face(k, b, place.at(seg.point_at(0.5), mid), tol)? else {
            return Ok(Err("a section segment on no one face"));
        };
        sources.push(f);
    }
    let Some(bottom) = only_face(k, b, place.at(inside, floor), tol)? else {
        return Ok(Err("the floor on no one face"));
    };
    sources.push(bottom);
    let mut sorted = sources.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != sources.len()
        || sorted.contains(&open)
        || sorted.len() + 1 != b.face_list().len()
    {
        return Ok(Err("the faces do not match the section one for one"));
    }
    let region = Region2 {
        outer: inner.clone(),
        holes: Vec::new(),
    };
    let mut tool = extrude_region(k, &frame, &region, from, to)?;
    // Each face of the cut prism takes the provenance of the face it is the offset of.
    let level = (from + to) / 2.0;
    let inner_floor = if floor < 0.0 { from } else { to };
    let mut targets = Vec::new();
    for seg in &inner.segs {
        let Some(g) = only_face(k, &mut tool, place.at(seg.point_at(0.5), level), tol)? else {
            return Ok(Err("an inner wall on no one face of the cut prism"));
        };
        targets.push(g);
    }
    let Some(g) = only_face(k, &mut tool, place.at(centre(&inner), inner_floor), tol)? else {
        return Ok(Err("the inner floor on no one face of the cut prism"));
    };
    targets.push(g);
    // Each inner wall and the floor on the same kind of surface as the face it is the offset of
    // (a cylinder's a cylinder, never a spline put in its place): else the general shell.
    for (&f, &g) in sources.iter().zip(&targets) {
        let kind = |b: &Brep,
                    f: FaceId|
         -> crate::Result<Option<std::mem::Discriminant<SurfaceKind>>> {
            Ok(crate::topology::face::p2::surface(b, f)?.map(|s| std::mem::discriminant(s.kind())))
        };
        if kind(b, f)?.is_none() || kind(b, f)? != kind(&tool, g)? {
            return Ok(Err(
                "the cut prism's walls are not on the body's kinds of surface",
            ));
        }
    }
    // As the offset executive marks its faces (`mark_offset_roles`): no face of the body or the
    // result keeps the role an earlier offset left on it, and each face of the cut prism is the
    // offset copy of its source face, carrying that face's tags (the callers' provenance and
    // ops' own operand tag) so its history reads `OffsetOf` that face.
    for (&f, &g) in sources.iter().zip(&targets) {
        copy_carried_attributes(b, EntityRef::Face(f), &mut tool, EntityRef::Face(g))?;
        tool.add_attribute(
            EntityRef::Face(g),
            Attribute::long(ids::OFFSET_ROLE, ids::OFFSET_ROLE_COPY, Behavior::Copy),
        )?;
    }
    let mut body = brep_copy(k, b)?;
    clear_offset_roles(&mut body)?;
    sized_tolerances(k, &mut body, &mut tool)?;
    let cut = BooleanOperation::Difference;
    matched_tolerances_or_other_clearance(k, &mut body, &mut tool, cut)?;
    let mut made = sm::boolean(k, body, tool, cut)?.result;
    // The shell has the body's faces but the opened one, an inner wall for each side and the
    // floor: anything else is not the shell this route stands for.
    if made.face_list().len() != 2 * sources.len() + 1 || !is_manifold_solid(&made)? {
        return Ok(Err("the cut is not the expected shell"));
    }
    if let Err(why) = propagate_inner_edge_and_vertex_attributes(
        k,
        b,
        &mut made,
        open,
        &sources,
        &s.region.outer,
        &inner,
        &place,
        inner_floor,
        tol,
    )? {
        return Ok(Err(why));
    }
    Ok(Ok(made))
}

/// Copies caller provenance (`ids::USER_1` and above) and ops' operand tags (`ids::OPS_HISTORY`),
/// skipping non-propagating [`Behavior::Temp`] attributes, from `source` in `from` onto `target`
/// in `to`. Copy behaviors delegate to [`Attribute::make_copy`]; reference behaviors preserve
/// their [`Behavior`] across `Long`, `Vector3d`, and `Color` attributes.
fn copy_carried_attributes(
    from: &Brep,
    source: EntityRef,
    to: &mut Brep,
    target: EntityRef,
) -> crate::Result<()> {
    let carried: Vec<_> = from
        .entity_attributes(source)
        .into_iter()
        .filter(|(_, a)| {
            a.behavior() != Behavior::Temp
                && (a.attribute_id() >= ids::USER_1 || a.attribute_id() == ids::OPS_HISTORY)
        })
        .map(|(_, a)| clone_propagated(a))
        .collect();
    for a in carried {
        to.add_attribute(target, a)?;
    }
    Ok(())
}

/// Clones a propagating attribute for placement in a destination B-rep without downgrading
/// reference behaviors to [`Behavior::Copy`] on `Long`, `Vector3d`, and `Color` attributes.
pub(super) fn clone_propagated(a: &Attribute) -> Attribute {
    if a.behavior().is_reference() {
        let id = a.attribute_id();
        let behavior = a.behavior();
        match a.value() {
            AttributeValue::Long(v) => Attribute::long(id, *v, behavior),
            AttributeValue::Vector3d(v) => Attribute::vector3d(id, *v, behavior),
            AttributeValue::Color(v) => Attribute::color(id, *v, behavior),
            _ => a.make_copy(),
        }
    } else {
        a.make_copy()
    }
}

/// Propagates [`ids::USER_1`]+ and [`ids::OPS_HISTORY`] attributes from `b`'s edges and vertices
/// onto the corresponding inner and rim edges and vertices of `made`, matching the general shell.
#[allow(clippy::too_many_arguments)]
fn propagate_inner_edge_and_vertex_attributes(
    k: &Kernel,
    b: &Brep,
    made: &mut Brep,
    open: FaceId,
    sources: &[FaceId],
    outer_loop: &Loop2,
    inner_loop: &Loop2,
    place: &Place<'_>,
    inner_floor: f64,
    tol: f64,
) -> crate::Result<Result<(), &'static str>> {
    let match_tol = tol.max(made.tolerance());
    let inner_mid = inner_floor * 0.5;
    let Some((&bottom, side_sources)) = sources.split_last() else {
        return Ok(Err("prism sources missing floor face"));
    };
    if side_sources.len() != inner_loop.segs.len() {
        return Ok(Err("inner loop segment count does not match source walls"));
    }

    let mut inner_to_source: BTreeMap<FaceId, FaceId> = BTreeMap::new();
    for (seg, &src_face) in inner_loop.segs.iter().zip(side_sources) {
        let Some(mf) = only_face(k, made, place.at(seg.point_at(0.5), inner_mid), match_tol)?
        else {
            return Ok(Err("an inner wall on no one face of the shelled prism"));
        };
        inner_to_source.insert(mf, src_face);
    }
    let Some(mfloor) = only_face(
        k,
        made,
        place.at(centre(inner_loop), inner_floor),
        match_tol,
    )?
    else {
        return Ok(Err("the inner floor on no one face of the shelled prism"));
    };
    inner_to_source.insert(mfloor, bottom);
    if inner_to_source.len() != sources.len() {
        return Ok(Err("inner faces are not one for one with source faces"));
    }

    // The opened rim face is the unique face outside the cavity that shares an edge with an inner
    // wall.
    let mut made_open_candidates: BTreeSet<FaceId> = BTreeSet::new();
    for &me in made.edge_list() {
        let mfs = edge::faces(made, me, None)?;
        if mfs.iter().any(|f| inner_to_source.contains_key(f)) {
            for f in mfs {
                if !inner_to_source.contains_key(&f) {
                    made_open_candidates.insert(f);
                }
            }
        }
    }
    let mut open_iter = made_open_candidates.into_iter();
    let (Some(made_open), None) = (open_iter.next(), open_iter.next()) else {
        return Ok(Err("the shelled prism has no unique opened rim face"));
    };

    let mut made_to_source = inner_to_source.clone();
    made_to_source.insert(made_open, open);

    // Index source edges and vertices by the set of faces incident to them.
    let mut src_edges: BTreeMap<BTreeSet<FaceId>, Vec<EdgeId>> = BTreeMap::new();
    for &se in b.edge_list() {
        let sfs: BTreeSet<FaceId> = edge::faces(b, se, None)?.into_iter().collect();
        src_edges.entry(sfs).or_default().push(se);
    }
    let mut src_verts: BTreeMap<BTreeSet<FaceId>, Vec<VertexId>> = BTreeMap::new();
    for (sv, _) in b.vertices().iter() {
        let sfs: BTreeSet<FaceId> = vertex::faces(b, sv)?.into_iter().collect();
        src_verts.entry(sfs).or_default().push(sv);
    }

    let mut edge_pairs: Vec<(EdgeId, EdgeId)> = Vec::new();
    for &me in made.edge_list() {
        let mfs = edge::faces(made, me, None)?;
        if !mfs.iter().any(|f| inner_to_source.contains_key(f)) {
            continue;
        }
        let mut sfs = BTreeSet::new();
        for f in mfs {
            let Some(&sf) = made_to_source.get(&f) else {
                return Ok(Err("an inner edge touches an unexpected face"));
            };
            sfs.insert(sf);
        }
        let Some(candidates) = src_edges.get(&sfs) else {
            return Ok(Err("an inner edge has no matching source edge"));
        };
        let se = match candidates.as_slice() {
            [only] => *only,
            many => {
                let Some(mid) = edge_mid_point(made, me)? else {
                    return Ok(Err("an inner edge has no endpoints"));
                };
                let Some(idx) = match_corner_index(&inner_loop.segs, place.project(mid), match_tol)
                else {
                    return Ok(Err("an inner vertical edge matches no unique corner"));
                };
                let Some(outer_seg) = outer_loop.segs.get(idx) else {
                    return Ok(Err("outer loop missing matched corner"));
                };
                let target_xy = outer_seg.start();
                let mut found = None;
                for &cand in many {
                    let Some(c_mid) = edge_mid_point(b, cand)? else {
                        continue;
                    };
                    if (place.project(c_mid) - target_xy).length() <= match_tol {
                        if found.is_some() {
                            return Ok(Err("ambiguous source edge at matched corner"));
                        }
                        found = Some(cand);
                    }
                }
                let Some(matched) = found else {
                    return Ok(Err("no source edge at matched corner"));
                };
                matched
            }
        };
        edge_pairs.push((se, me));
    }

    let mut vert_pairs: Vec<(VertexId, VertexId)> = Vec::new();
    for (mv, _) in made.vertices().iter() {
        let mfs = vertex::faces(made, mv)?;
        if !mfs.iter().any(|f| inner_to_source.contains_key(f)) {
            continue;
        }
        let mut sfs = BTreeSet::new();
        for f in mfs {
            let Some(&sf) = made_to_source.get(&f) else {
                return Ok(Err("an inner vertex touches an unexpected face"));
            };
            sfs.insert(sf);
        }
        let Some(candidates) = src_verts.get(&sfs) else {
            return Ok(Err("an inner vertex has no matching source vertex"));
        };
        let sv = match candidates.as_slice() {
            [only] => *only,
            many => {
                let mp = vertex::point(made, mv)?;
                let Some(idx) = match_corner_index(&inner_loop.segs, place.project(mp), match_tol)
                else {
                    return Ok(Err("an inner vertex matches no unique corner"));
                };
                let Some(outer_seg) = outer_loop.segs.get(idx) else {
                    return Ok(Err("outer loop missing matched corner"));
                };
                let target_xy = outer_seg.start();
                let mut found = None;
                for &cand in many {
                    let cp = vertex::point(b, cand)?;
                    if (place.project(cp) - target_xy).length() <= match_tol {
                        if found.is_some() {
                            return Ok(Err("ambiguous source vertex at matched corner"));
                        }
                        found = Some(cand);
                    }
                }
                let Some(matched) = found else {
                    return Ok(Err("no source vertex at matched corner"));
                };
                matched
            }
        };
        vert_pairs.push((sv, mv));
    }

    for (se, me) in edge_pairs {
        copy_carried_attributes(b, EntityRef::Edge(se), made, EntityRef::Edge(me))?;
    }
    for (sv, mv) in vert_pairs {
        copy_carried_attributes(b, EntityRef::Vertex(sv), made, EntityRef::Vertex(mv))?;
    }
    Ok(Ok(()))
}

/// The midpoint of `e`'s two end vertices in `b`, when both exist.
pub(super) fn edge_mid_point(b: &Brep, e: EdgeId) -> crate::Result<Option<Vec3>> {
    let Some(v0) = edge::start_vertex(b, e)? else {
        return Ok(None);
    };
    let Some(v1) = edge::other_vertex(b, e, Some(v0))? else {
        return Ok(None);
    };
    Ok(Some((vertex::point(b, v0)? + vertex::point(b, v1)?) * 0.5))
}

/// The unique segment index in `segs` whose start point lies within `tol` of `p`.
fn match_corner_index(segs: &[Seg2], p: Point2, tol: f64) -> Option<usize> {
    let mut found = None;
    for (i, seg) in segs.iter().enumerate() {
        if (seg.start() - p).length() <= tol {
            if found.is_some() {
                return None;
            }
            found = Some(i);
        }
    }
    found
}

/// Every [`ids::OFFSET_ROLE`] on `b`'s faces removed (the executive's `clear_offset_roles`).
fn clear_offset_roles(b: &mut Brep) -> crate::Result<()> {
    for f in b.face_list().to_vec() {
        let e = EntityRef::Face(f);
        let roles: Vec<_> = b
            .entity_attributes(e)
            .into_iter()
            .filter(|(_, a)| a.attribute_id() == ids::OFFSET_ROLE)
            .map(|(h, _)| h)
            .collect();
        for h in roles {
            b.remove_attribute(e, h)?;
        }
    }
    Ok(())
}

/// The frame on the plane of face `f` of `b`, its normal the plane's: `None` for a face that is
/// not planar.
pub(super) fn frame_of(b: &Brep, f: FaceId) -> crate::Result<Option<Frame>> {
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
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
pub(super) struct Place<'a> {
    pub(super) frame: &'a Frame,
}

impl Place<'_> {
    /// The point at `p` in the frame's plane, `level` along its normal.
    pub(super) fn at(&self, p: Point2, level: f64) -> Vec3 {
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let (o, x, y) = (
            v(self.frame.origin),
            v(self.frame.x_axis),
            v(self.frame.y_axis),
        );
        o + x * p.x + y * p.y + x.cross(y) * level
    }

    /// The 2D coordinates of `p` projected onto the frame's plane.
    pub(super) fn project(&self, p: Vec3) -> Point2 {
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let d = p - v(self.frame.origin);
        Point2::new(d.dot(v(self.frame.x_axis)), d.dot(v(self.frame.y_axis)))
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
pub(super) fn only_face(
    k: &Kernel,
    b: &mut Brep,
    p: Vec3,
    tol: f64,
) -> crate::Result<Option<FaceId>> {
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
        let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mass::integrator::properties::brep_volume_default;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn xy() -> Frame {
        Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line {
            a: Point2::new(a.0, a.1),
            b: Point2::new(b.0, b.1),
        }
    }

    fn arc(c: (f64, f64), radius: f64, start: f64) -> Seg2 {
        Seg2::Arc {
            center: Point2::new(c.0, c.1),
            radius,
            start,
            sweep: FRAC_PI_2,
        }
    }

    /// The rectangle `[0, w] x [0, h]` with its corners rounded to `r` (square at 0).
    fn section(w: f64, h: f64, r: f64) -> Region2 {
        let segs = if r == 0.0 {
            vec![
                line((0.0, 0.0), (w, 0.0)),
                line((w, 0.0), (w, h)),
                line((w, h), (0.0, h)),
                line((0.0, h), (0.0, 0.0)),
            ]
        } else {
            vec![
                line((r, 0.0), (w - r, 0.0)),
                arc((w - r, r), r, -FRAC_PI_2),
                line((w, r), (w, h - r)),
                arc((w - r, h - r), r, 0.0),
                line((w - r, h), (r, h)),
                arc((r, h - r), r, FRAC_PI_2),
                line((0.0, h - r), (0.0, r)),
                arc((r, r), r, PI),
            ]
        };
        Region2 {
            outer: Loop2 { segs },
            holes: Vec::new(),
        }
    }

    /// A `w x d x h` block, its vertical edges rounded to `r`, shelled with its top open and a
    /// wall of `t`: the route takes it, with the outer faces, the inner walls and floor, and the
    /// volume `A(w, d, r) h - A(w - 2t, d - 2t, r - t)(h - t)`, `A` the rounded rectangle's area.
    fn shelled(w: f64, d: f64, h: f64, r: f64, t: f64) -> (usize, usize, f64) {
        let mut k = Kernel::default();
        // (as SolidCraft's kernel runs: an arc swept square to its plane is a cylinder)
        k.fixes.linear_sweep_arc_is_cylinder = true;
        let mut b = extrude_region(&mut k, &xy(), &section(w, d, r), 0.0, h).unwrap();
        let faces = b.face_list().len();
        let top = only_face(&k, &mut b, Vec3::new(w / 2.0, d / 2.0, h), 1e-6)
            .unwrap()
            .unwrap();
        let made = route(&mut k, &mut b, &[top], t).unwrap().unwrap();
        let mut made = made;
        let volume = brep_volume_default(&k, &mut made, 1e-9).unwrap();
        (faces, made.face_list().len(), volume)
    }

    fn area(w: f64, d: f64, r: f64) -> f64 {
        w * d - (4.0 - PI) * r * r
    }

    #[test]
    fn a_box_opened_at_the_top_is_shelled_by_the_route() {
        let (w, d, h, t) = (100.0, 100.0, 50.0, 2.0);
        let (faces, made, volume) = shelled(w, d, h, 0.0, t);
        assert_eq!((faces, made), (6, 11));
        let want = area(w, d, 0.0) * h - area(w - 2.0 * t, d - 2.0 * t, 0.0) * (h - t);
        assert!(
            (volume - want).abs() < 1e-6 * want,
            "{volume} against {want}"
        );
    }

    #[test]
    fn a_box_with_rounded_vertical_edges_is_shelled_by_the_route() {
        let (w, d, h, r, t) = (95.0, 66.0, 24.0, 6.0, 2.0);
        let (faces, made, volume) = shelled(w, d, h, r, t);
        assert_eq!((faces, made), (10, 19));
        let want = area(w, d, r) * h - area(w - 2.0 * t, d - 2.0 * t, r - t) * (h - t);
        assert!(
            (volume - want).abs() < 1e-6 * want,
            "{volume} against {want}"
        );
    }

    /// A wall that closes the rounding, or one as tall as the block, is not the route's.
    #[test]
    fn a_wall_the_route_does_not_cover_falls_through() {
        let mut k = Kernel::default();
        k.fixes.linear_sweep_arc_is_cylinder = true;
        let mut b = extrude_region(&mut k, &xy(), &section(20.0, 20.0, 3.0), 0.0, 10.0).unwrap();
        let top = only_face(&k, &mut b, Vec3::new(10.0, 10.0, 10.0), 1e-6)
            .unwrap()
            .unwrap();
        assert_eq!(
            route(&mut k, &mut b, &[top], 3.0).unwrap().err(),
            Some("the inset does not cover the section")
        );
        assert!(route(&mut k, &mut b, &[top], 10.0).unwrap().is_err());
        let side = only_face(&k, &mut b, Vec3::new(10.0, 0.0, 5.0), 1e-6)
            .unwrap()
            .unwrap();
        assert!(route(&mut k, &mut b, &[side], 1.0).unwrap().is_err());
    }
    /// A route that fails on the way (here forced, once the prism is proved) is no shell and no
    /// error: the caller's general shell then builds as before.
    #[test]
    fn a_route_that_fails_falls_through_to_the_general_shell() {
        let mut k = Kernel::default();
        k.fixes.linear_sweep_arc_is_cylinder = true;
        let mut b = extrude_region(&mut k, &xy(), &section(20.0, 20.0, 3.0), 0.0, 10.0).unwrap();
        let top = only_face(&k, &mut b, Vec3::new(10.0, 10.0, 10.0), 1e-6)
            .unwrap()
            .unwrap();
        assert!(
            prism_shell(&mut k, &mut b, &[top], 1.0).unwrap().is_some(),
            "the route takes it"
        );
        FAIL_AFTER_SECTION.with(|f| f.set(true));
        let forced = prism_shell(&mut k, &mut b, &[top], 1.0);
        FAIL_AFTER_SECTION.with(|f| f.set(false));
        assert!(matches!(forced, Ok(None)), "{forced:?}");
        assert!(
            matches!(route(&mut k, &mut b, &[top], 1.0), Ok(Ok(_))),
            "nothing was left changed"
        );
    }
}

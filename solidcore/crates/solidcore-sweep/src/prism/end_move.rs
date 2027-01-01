//! An end of a uniform prism moved along its own normal, built again from the prism's section.
//! Not upstream.
//!
//! **When it is taken.** A caller asks after its general face move has refused. The kernel
//! proves the body a uniform prism along the moved face's normal ([`measure::section_simple`]):
//! two flat caps square to that normal, and every other face a wall that runs straight along it
//! between them. The section is one outline of lines and arcs, with or without holes of lines and
//! arcs. The moved faces are one cap or both, and the prism keeps a height. Anything
//! else is `None`.
//!
//! **What it makes.** The same section extruded between the new levels. No two surfaces are
//! intersected, so the angle at which neighbouring walls meet does not matter. The whole body is
//! the prism, so nothing lies in the way of a moved cap. The extrusion is straight, where a wall
//! may lean within what the proof admits over the old height: `None` where that lean, carried
//! over the new levels, is past the body's tolerance.
//!
//! **History.** Each face, edge and vertex of the result carries the attributes of the one it
//! stands for, matched one for one; where they do not match so, the answer is `None`.
//!
//! Deviations: none (no upstream counterpart). Recursion: none.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use super::extrude::extrude_region;
use super::measure::{self, PrismSection};
use super::profile::{height, Seg2};
use super::shell::{clone_propagated, edge_mid_point, frame_of, only_face, Place};
use crate::geom::attribute::Behavior;
use crate::geom::vector3d::Vec3;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::{edge, vertex};
use crate::{Brep, FaceId, Kernel, SolidError};
use solidcore_kernel::EntityRef;

/// The most section segments the route takes: it classifies one point per segment against each
/// face, so its cost grows with their product.
const MAX_SEGMENTS: usize = 256;

/// `b` with the faces `moved` moved `distance` along their outward normals, when `b` is a prism
/// and they are its ends (see the module): `None` otherwise, `b`'s shape untouched. A step that
/// fails on the way is `None` too, so the caller's refusal stands; a query that answers nothing
/// because it was stopped is the stop.
///
/// # Errors
/// Only a stop: the kernel's [`SolidError::Cancelled`] or [`SolidError::OutOfFuel`].
pub fn prism_end_move(
    k: &mut Kernel,
    b: &mut Brep,
    moved: &[FaceId],
    distance: f64,
) -> crate::Result<Option<Brep>> {
    match route(k, b, moved, distance) {
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Ok(Some(made)) => Ok(Some(made)),
        // the section's proof answers a stop as it answers no proof
        Ok(None) | Err(_) => {
            k.check_cancelled("prism::end_move::prism_end_move")?;
            Ok(None)
        }
    }
}

fn route(
    k: &mut Kernel,
    b: &mut Brep,
    moved: &[FaceId],
    distance: f64,
) -> crate::Result<Option<Brep>> {
    let Some(&first) = moved.first() else {
        return Ok(None);
    };
    if moved.len() > 2 || !distance.is_finite() || distance == 0.0 || !is_manifold_solid(b)? {
        return Ok(None);
    }
    let Some(frame) = frame_of(b, first)? else {
        return Ok(None);
    };
    let Some(mut s) = measure::section_simple(k, b, &frame) else {
        return Ok(None);
    };
    let segments: usize = s.region.loops().map(|lp| lp.segs.len()).sum();
    if segments == 0 || segments > MAX_SEGMENTS {
        return Ok(None);
    }
    let tol = s.tolerance.max(b.tolerance());
    let place = Place { frame: &frame };
    join_closed_circles(k, b, &mut s, &place, tol)?;
    let Some(old) = faces_in_order(k, b, &s, &place, (s.lo, s.hi), tol)? else {
        return Ok(None);
    };
    let [.., bottom, top] = old.as_slice() else {
        return Ok(None);
    };
    let (mut lo, mut hi) = (s.lo, s.hi);
    let (mut raised, mut lowered) = (false, false);
    for f in moved {
        if f == top && !raised {
            hi = s.hi + distance;
            raised = true;
        } else if f == bottom && !lowered {
            lo = s.lo - distance;
            lowered = true;
        } else {
            return Ok(None);
        }
    }
    // a wall of no height, or less, is no wall
    if (hi - lo).partial_cmp(&tol) != Some(std::cmp::Ordering::Greater) {
        return Ok(None);
    }
    // the walls go on along their own direction; the section is the one at `s.hi`
    let reach = (lo - s.hi).abs().max((hi - s.hi).abs());
    if (s.lean * reach).partial_cmp(&tol) == Some(std::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let mut made = extrude_region(k, &frame, &s.region, lo, hi)?;
    if made.face_list().len() != b.face_list().len()
        || made.edge_list().len() != b.edge_list().len()
        || made.vertices().iter().count() != b.vertices().iter().count()
        || !is_manifold_solid(&made)?
    {
        return Ok(None);
    }
    let Some(new) = faces_in_order(k, &mut made, &s, &place, (lo, hi), tol)? else {
        return Ok(None);
    };
    if !carry_attributes(b, &mut made, &old, &new, &place, tol)? {
        return Ok(None);
    }
    Ok(Some(made))
}

/// Makes each circle of the section `s` that is one closed edge of `b` one segment again: the
/// section reads such an edge as two halves, which lie on one wall. A circle of two edges has a
/// wall for each and keeps its halves.
fn join_closed_circles(
    k: &Kernel,
    b: &mut Brep,
    s: &mut PrismSection,
    place: &Place<'_>,
    tol: f64,
) -> crate::Result<()> {
    let mid = (s.lo + s.hi) / 2.0;
    for lp in std::iter::once(&mut s.region.outer).chain(&mut s.region.holes) {
        let &[first @ Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        }, second @ Seg2::Arc {
            center: c,
            radius: r,
            ..
        }] = lp.segs.as_slice()
        else {
            continue;
        };
        if c != center || r != radius {
            continue;
        }
        let wall = only_face(k, b, place.at(first.point_at(0.5), mid), tol)?;
        if wall.is_some() && wall == only_face(k, b, place.at(second.point_at(0.5), mid), tol)? {
            lp.segs = vec![Seg2::Arc {
                center,
                radius,
                start,
                sweep: TAU.copysign(sweep),
            }];
        }
    }
    Ok(())
}

/// The faces of the prism `b` between `levels`: a wall for each section segment, in the section's
/// order, then the bottom cap, then the top cap. `None` unless they are all of `b`'s faces, each
/// found once.
fn faces_in_order(
    k: &Kernel,
    b: &mut Brep,
    s: &PrismSection,
    place: &Place<'_>,
    levels: (f64, f64),
    tol: f64,
) -> crate::Result<Option<Vec<FaceId>>> {
    let (lo, hi) = levels;
    let mid = (lo + hi) / 2.0;
    let mut faces = Vec::new();
    for seg in s.region.loops().flat_map(|lp| &lp.segs) {
        let Some(f) = only_face(k, b, place.at(seg.point_at(0.5), mid), tol)? else {
            return Ok(None);
        };
        faces.push(f);
    }
    let walls: BTreeSet<FaceId> = faces.iter().copied().collect();
    if walls.len() != faces.len() {
        return Ok(None);
    }
    let (mut bottom, mut top) = (None, None);
    for &f in b.face_list() {
        if walls.contains(&f) {
            continue;
        }
        let Some(cap) = frame_of(b, f)? else {
            return Ok(None);
        };
        let [x, y, z] = cap.origin;
        let level = height(place.frame, Vec3::new(x, y, z));
        let slot = if (level - lo).abs() <= tol {
            &mut bottom
        } else if (level - hi).abs() <= tol {
            &mut top
        } else {
            return Ok(None);
        };
        if slot.replace(f).is_some() {
            return Ok(None);
        }
    }
    let (Some(bottom), Some(top)) = (bottom, top) else {
        return Ok(None);
    };
    faces.push(bottom);
    faces.push(top);
    Ok(Some(faces))
}

/// Puts on `made` the attributes of `b`'s faces, edges and vertices, `old[i]` standing for
/// `new[i]`: an edge or a vertex is matched by the faces it lies between, and where several lie
/// between the same faces, by its place in the section. `false` where that is not one for one.
/// A reference attribute that several of them share is one attribute on `made` too.
fn carry_attributes(
    b: &Brep,
    made: &mut Brep,
    old: &[FaceId],
    new: &[FaceId],
    place: &Place<'_>,
    tol: f64,
) -> crate::Result<bool> {
    let map: BTreeMap<FaceId, FaceId> = old.iter().copied().zip(new.iter().copied()).collect();
    let mapped = |faces: Vec<FaceId>| -> Option<BTreeSet<FaceId>> {
        faces.iter().map(|f| map.get(f).copied()).collect()
    };
    let mut pairs: Vec<(EntityRef, EntityRef)> = old
        .iter()
        .zip(new)
        .map(|(&f, &g)| (EntityRef::Face(f), EntityRef::Face(g)))
        .collect();

    let mut edges: BTreeMap<BTreeSet<FaceId>, Vec<_>> = BTreeMap::new();
    for &e in made.edge_list() {
        let faces: BTreeSet<FaceId> = edge::faces(made, e, None)?.into_iter().collect();
        edges.entry(faces).or_default().push(e);
    }
    let mut taken = BTreeSet::new();
    for &e in b.edge_list() {
        let Some(faces) = mapped(edge::faces(b, e, None)?) else {
            return Ok(false);
        };
        let Some(candidates) = edges.get(&faces) else {
            return Ok(false);
        };
        let found = match candidates.as_slice() {
            [only] => *only,
            many => {
                let Some(at) = edge_mid_point(b, e)? else {
                    return Ok(false);
                };
                let mut near = Vec::new();
                for &c in many {
                    if let Some(mid) = edge_mid_point(made, c)? {
                        if place.project(mid).distance(place.project(at)) <= tol {
                            near.push(c);
                        }
                    }
                }
                let &[only] = near.as_slice() else {
                    return Ok(false);
                };
                only
            }
        };
        if !taken.insert(found) {
            return Ok(false);
        }
        pairs.push((EntityRef::Edge(e), EntityRef::Edge(found)));
    }

    let mut vertices: BTreeMap<BTreeSet<FaceId>, Vec<_>> = BTreeMap::new();
    for (v, _) in made.vertices().iter() {
        let faces: BTreeSet<FaceId> = vertex::faces(made, v)?.into_iter().collect();
        vertices.entry(faces).or_default().push(v);
    }
    let mut taken = BTreeSet::new();
    for (v, _) in b.vertices().iter() {
        let Some(faces) = mapped(vertex::faces(b, v)?) else {
            return Ok(false);
        };
        let Some(candidates) = vertices.get(&faces) else {
            return Ok(false);
        };
        let found = match candidates.as_slice() {
            [only] => *only,
            many => {
                let at = place.project(vertex::point(b, v)?);
                let mut near = Vec::new();
                for &c in many {
                    if place.project(vertex::point(made, c)?).distance(at) <= tol {
                        near.push(c);
                    }
                }
                let &[only] = near.as_slice() else {
                    return Ok(false);
                };
                only
            }
        };
        if !taken.insert(found) {
            return Ok(false);
        }
        pairs.push((EntityRef::Vertex(v), EntityRef::Vertex(found)));
    }

    // each shared attribute of `b` to the one that stands for it on `made`
    let mut shared = BTreeMap::new();
    for (from, to) in pairs {
        for (h, a) in b.entity_attributes(from) {
            if a.behavior() == Behavior::Temp {
                continue;
            }
            if let Some(&held) = shared.get(&h) {
                made.attach_attribute(to, held)?;
                continue;
            }
            let held = made.add_attribute(to, clone_propagated(a))?;
            if a.behavior().is_reference() {
                shared.insert(h, held);
            }
        }
    }
    Ok(true)
}

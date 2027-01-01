//! What stands on the end face of a round that the whole body cuts.
//!
//! Not upstream (tangency-labs/solidcraft#46261). Where a round's end face runs on smoothly into
//! the next face before the rail ends ([`FilletVertex::end_face_run_on`], solidcraft#23834), its
//! End has no rib and no cap: the executive's global merge cuts the round's faces, which go on
//! past the end face as far as they were traced. A pin standing partly on what the round takes
//! off is in their way too. One taller than they reach makes the trim leak, which refuses the
//! blend. A lower one was cut with the rest, and nothing said so. An End on one face leaves the
//! pin whole, standing out over the round, so a blend that would cut it is refused here as the one
//! that leaks is.
//!
//! [`FilletVertex::end_face_run_on`]: crate::blend::fillet_geom::p1::FilletVertex::end_face_run_on

use std::collections::BTreeSet;

use super::original_trim::{edge_is_concave_readonly, material_uses};
use super::{FilletObject, FilletSession};
use crate::blend::fillet_cliff_overflow::plane_of;
use crate::blend::fillet_geom::p1::FilletSolverId;
use crate::error::Result;
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::fillet_executive::session::stands_on_end";

impl FilletSession<'_> {
    /// Whether a blend that takes material off takes a face that stands on its end face, where the
    /// global merge cuts that End ([`something_stands_at`]). `deleted_by` holds the faces of the
    /// body the blends take off, each with the solver of the blend.
    ///
    /// # Errors
    /// Those of the topology walks; a cancellation.
    pub(super) fn takes_what_stands_on_an_end(
        &mut self,
        k: &Kernel,
        deleted_by: &[(FaceId, FilletSolverId)],
    ) -> Result<bool> {
        if !self.executive.options.global_merge {
            return Ok(false);
        }
        let mut ends = Vec::new();
        for corner in &self.objects.corners {
            // an End that kept its rib is not the merge's to cut
            if !corner.edges.is_empty() {
                continue;
            }
            let mut runs_on = false;
            for &v in &corner.vertices {
                let record = self.objects.pseudo.fillet_vertex(v)?;
                runs_on |= record.end_face_run_on().is_some();
            }
            if runs_on {
                ends.extend(corner.filleted_vertex());
            }
        }
        if ends.is_empty() {
            return Ok(false);
        }
        let mut blended = BTreeSet::new();
        let mut take_off = BTreeSet::new();
        for &solver in &self.executive.solvers {
            let FilletObject::Solver(id) = solver else {
                continue;
            };
            let Some(eu) = self.objects.solver(id)?.base().edgeuse(0)? else {
                continue;
            };
            let Some(e) = eu1::edge(self.objects.target, eu)? else {
                continue;
            };
            blended.insert(e);
            if meet(k, self.objects.target, e)? == Some(Meet::Convex) {
                take_off.insert(id);
            }
        }
        // what a blend that fills covers stays in the part
        let deleted: BTreeSet<FaceId> = deleted_by
            .iter()
            .filter_map(|&(f, id)| take_off.contains(&id).then_some(f))
            .collect();
        for end in ends {
            k.check_cancelled(OP)?;
            if something_stands_at(k, self.objects.target, end, &blended, &deleted)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Whether one of the faces `deleted` stands on the end face at `end`, the vertex where one of the
/// edges `blended` ends, or on a face the end face runs on into.
///
/// Two kinds do. One meets the end face with the material around their edge (a pin's side, or a
/// step's). The other lies past a round at such a foot. That round itself leaves the end face
/// smoothly, and the blend takes its sliver as it takes the sliver of a rib's foot round
/// (solidcraft#23834).
///
/// Neither kind counts where the face that rises reaches the blended edge's own faces: one of them
/// then runs on up it, as at the end of a rib flush with the wall, and the round with it. What
/// sinks into the end face, a hole or a notch, stands on nothing.
fn something_stands_at(
    k: &Kernel,
    target: &mut Brep,
    end: VertexId,
    blended: &BTreeSet<EdgeId>,
    deleted: &BTreeSet<FaceId>,
) -> Result<bool> {
    // the blended edge's own faces, over the lines and seams that split them, up to the end face
    let mut walls: BTreeSet<FaceId> = BTreeSet::new();
    for e in vertex::edges(target, end, None)? {
        if blended.contains(&e) {
            walls.extend(edge::faces(target, e, None)?);
        }
    }
    if walls.is_empty() {
        return Ok(false);
    }
    let mut ends: BTreeSet<FaceId> = vertex::faces(target, end)?
        .into_iter()
        .filter(|f| deleted.contains(f) && !walls.contains(f))
        .collect();
    let mut visit: Vec<FaceId> = walls.iter().copied().collect();
    while let Some(f) = visit.pop() {
        for (e, g) in beside(target, f, deleted)? {
            let met = walls.contains(&g) || ends.contains(&g);
            if !met && meet(k, target, e)? == Some(Meet::Smooth) {
                walls.insert(g);
                visit.push(g);
            }
        }
    }
    // the end face, over those it runs on into: its own plane beyond a line, and whatever it runs
    // on into along the blended edge's faces
    visit.extend(ends.iter().copied());
    while let Some(f) = visit.pop() {
        for (e, g) in beside(target, f, deleted)? {
            let met = walls.contains(&g) || ends.contains(&g);
            if met || meet(k, target, e)? != Some(Meet::Smooth) {
                continue;
            }
            let level = is_flat(k, target, f)? && is_flat(k, target, g)?;
            if level || reaches(target, g, &walls)? {
                ends.insert(g);
                visit.push(g);
            }
        }
    }
    let mut feet: BTreeSet<FaceId> = BTreeSet::new();
    for &f in &ends {
        for (e, g) in beside(target, f, deleted)? {
            if walls.contains(&g) || ends.contains(&g) || blended.contains(&e) {
                continue;
            }
            match meet(k, target, e)? {
                Some(Meet::Concave) if !reaches(target, g, &walls)? => return Ok(true),
                Some(Meet::Smooth) if rises(k, target, e, f, g)? => {
                    feet.insert(g);
                }
                _ => {}
            }
        }
    }
    for &foot in &feet {
        for (_, g) in beside(target, foot, deleted)? {
            if !walls.contains(&g) && !ends.contains(&g) && !feet.contains(&g) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The faces among `deleted` across the edges of `f`, each with the edge.
fn beside(target: &Brep, f: FaceId, deleted: &BTreeSet<FaceId>) -> Result<Vec<(EdgeId, FaceId)>> {
    let mut found = Vec::new();
    for e in face::p4::edges(target, f, None, false, None)? {
        for g in edge::faces(target, e, None)? {
            if g != f && deleted.contains(&g) {
                found.push((e, g));
            }
        }
    }
    Ok(found)
}

/// Whether `f` shares an edge with one of `walls`.
fn reaches(target: &Brep, f: FaceId, walls: &BTreeSet<FaceId>) -> Result<bool> {
    Ok(!beside(target, f, walls)?.is_empty())
}

/// Whether the face `f` is flat.
fn is_flat(k: &Kernel, target: &Brep, f: FaceId) -> Result<bool> {
    Ok(match face::p2::surface(target, f)? {
        Some(surface) => plane_of(k, surface)?.is_some(),
        None => false,
    })
}

/// How two faces of the body meet at an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meet {
    /// They run on into each other.
    Smooth,
    /// The material is inside the angle between them, as at a box's edge.
    Convex,
    /// It is around it, as at a pin's foot.
    Concave,
}

/// How the two faces of `e` meet. They run on into each other within the kernel's angle tolerance,
/// the most an end is taken across
/// (`crate::blend::blend_corner::end::side_edgeuse_across_end_face_run_on`), read half way along
/// `e`. `None` where nothing can be read there, or `e` bounds no material: what stands there is
/// then not seen, and the blend is merged as it was before this was asked.
///
/// # Errors
/// A cancellation.
fn meet(k: &Kernel, target: &mut Brep, e: EdgeId) -> Result<Option<Meet>> {
    let mut read = || -> Result<Option<Meet>> {
        let Some([first, second]) = sides_at_middle(k, target, e)? else {
            return Ok(None);
        };
        if (first.inward - second.inward).length() <= ANG_TOL_RAD {
            return Ok(Some(Meet::Smooth));
        }
        let concave = edge_is_concave_readonly(k, target, e)?;
        Ok(concave.map(|concave| if concave { Meet::Concave } else { Meet::Convex }))
    };
    match read() {
        Err(error) if !error.is_cancelled() => Ok(None),
        answer => answer,
    }
}

/// A face beside an edge, at a point of the edge.
struct Side {
    face: Option<FaceId>,
    at: Point3,
    /// The unit normal, into the material.
    inward: Vec3,
}

/// The two faces of `e` half way along it. `None` where `e` bounds no material.
fn sides_at_middle(k: &Kernel, target: &mut Brep, e: EdgeId) -> Result<Option<[Side; 2]>> {
    let Some([first, second]) = material_uses(target, e)? else {
        return Ok(None);
    };
    let middle = edge::interval(target, e)?.evaluate(0.5);
    // (as [`edge_is_concave_readonly`]: nothing is made on the body during the trim)
    let options = eu2::StepOffOptions {
        ok_to_make_uv_trim_curve: false,
        ..eu2::StepOffOptions::default()
    };
    let mut side = |eu| -> Result<Side> {
        let read = eu2::evaluate_binormal_step_off(k, target, eu, middle, 0.0, &options)?;
        Ok(Side {
            face: eu1::face(target, eu)?,
            at: read.point,
            inward: read.face_normal.unitize()?,
        })
    };
    Ok(Some([side(first)?, side(second)?]))
}

/// Whether `g`, which `f` runs on into at `e`, turns up from `f`, as the round at a pin's foot does
/// and the one at a hole's mouth does not: whether the point of `g`'s edges farthest from the plane
/// that touches `f` half way along `e` lies on the plane's outer side.
///
/// # Errors
/// Those of the topology walk and the evaluations; a cancellation.
fn rises(k: &Kernel, target: &mut Brep, e: EdgeId, f: FaceId, g: FaceId) -> Result<bool> {
    const PIECES: u32 = 4;
    let Some(sides) = sides_at_middle(k, target, e)? else {
        return Ok(false);
    };
    let Some(on_f) = sides.iter().find(|side| side.face == Some(f)) else {
        return Ok(false);
    };
    let mut farthest = 0.0_f64;
    for rim in face::p4::edges(target, g, None, false, None)? {
        let Some(curve) = edge::curve(target, rim)? else {
            continue;
        };
        let span = edge::interval(target, rim)?;
        for i in 0..=PIECES {
            let t = span.evaluate(f64::from(i) / f64::from(PIECES));
            let out = (on_f.at - curve.evaluate_point(k, t)?).dot(on_f.inward);
            if out.abs() > farthest.abs() {
                farthest = out;
            }
        }
    }
    Ok(farthest > 0.0)
}

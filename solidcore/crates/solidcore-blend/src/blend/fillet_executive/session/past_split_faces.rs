//! A blend whose End lies past a line that splits its wall and its end face together.
//!
//! Not upstream (tangency-labs/solidcraft#46261). Such an End lies on both pieces of the end face,
//! and the executive's global merge cuts it: the blend's faces go on past the end face as far as
//! they were traced, and take whatever is in their way. A pin standing there would lose a part
//! that an End on one face leaves, and nothing would say so. So a session makes this End only
//! where its caller asks for it ([`FilletSession::set_ends_past_split_faces`]), to build again a
//! blend that was refused, and the blend is then refused again unless every face it takes off the
//! body is one of its own walls or end faces, or a face one of them runs on into
//! ([`FilletSession::takes_its_own_faces_only`]).

use std::collections::BTreeSet;

use super::{FilletObject, FilletSession};
use crate::blend::fillet_cliff_overflow::plane_of;
use crate::error::Result;
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::{edge, face, vertex, Brep, EdgeId, EdgeuseId, FaceId};

impl FilletSession<'_> {
    /// Not upstream (tangency-labs/solidcraft#46261): whether a convex blend's End may lie past a
    /// vertex where a line splits its wall and its end face together. Off by default: a caller
    /// turns it on only to build again a blend that failed after [`Self::met_split_faces`], so
    /// every blend that builds without it keeps its faces. Set it before
    /// [`Self::do_filleting`].
    pub fn set_ends_past_split_faces(&mut self, on: bool) {
        self.objects.pseudo.set_ends_past_split_faces(on);
    }

    /// Whether an End of this session's blends came to a vertex that
    /// [`Self::set_ends_past_split_faces`] may take it past, whatever the session's outcome.
    #[must_use]
    pub fn met_split_faces(&self) -> bool {
        self.objects.pseudo.met_split_faces()
    }

    /// Whether the blends may take the faces `deleted` off the body: always where no End went past
    /// such a vertex, as before; otherwise only where each of the faces is the blends' own. Those
    /// are the blended edges' faces (the walls) and the face each End is on, and the faces they run
    /// on into ([`run_on`]): past a line, or into a bend or a round along the wall.
    ///
    /// Anything else there is refused, also where the merge would cut it right: a pin, whatever is
    /// at its foot, a hole, a rib.
    ///
    /// # Errors
    /// Those of the topology walks and the evaluations; a cancellation.
    pub(super) fn takes_its_own_faces_only(
        &mut self,
        k: &Kernel,
        deleted: &[FaceId],
    ) -> Result<bool> {
        let pseudo = &self.objects.pseudo;
        if !(pseudo.ends_past_split_faces() && pseudo.met_split_faces()) {
            return Ok(true);
        }
        let mut left: BTreeSet<FaceId> = deleted.iter().copied().collect();
        let mut walls = BTreeSet::new();
        for &solver in &self.executive.solvers {
            let FilletObject::Solver(id) = solver else {
                continue;
            };
            let Some(eu) = self.objects.solver(id)?.base().edgeuse(0)? else {
                continue;
            };
            if let Some(e) = eu1::edge(self.objects.target, eu)? {
                walls.extend(edge::faces(self.objects.target, e, None)?);
            }
        }
        left.retain(|f| !walls.contains(f));
        run_on(k, self.objects.target, &mut walls, &mut left, None)?;
        let mut ends = BTreeSet::new();
        for corner in &self.objects.corners {
            let Some(v) = corner.filleted_vertex() else {
                continue;
            };
            // one, as an End has: the other faces at the vertex are its walls
            let at_end = vertex::faces(self.objects.target, v)?;
            if let Some(f) = at_end.into_iter().find(|f| left.contains(f)) {
                left.remove(&f);
                ends.insert(f);
            }
        }
        run_on(k, self.objects.target, &mut ends, &mut left, Some(&walls))?;
        Ok(left.is_empty())
    }
}

/// Moves from `left` to `own` the faces that those of `own` run on into, and so on from these:
/// over a smooth edge onto the same plane, or over a straight one into a face that bends away, as
/// at a sheet's bend. With `along`, a face that bends away must share an edge with one of those
/// faces: an end face runs on with the wall beside it, and the round at the foot of a post that
/// stands clear of the wall is not it.
fn run_on(
    k: &Kernel,
    target: &mut Brep,
    own: &mut BTreeSet<FaceId>,
    left: &mut BTreeSet<FaceId>,
    along: Option<&BTreeSet<FaceId>>,
) -> Result<()> {
    let mut visit: Vec<FaceId> = own.iter().copied().collect();
    while let Some(f) = visit.pop() {
        for e in face::p4::edges(target, f, None, false, None)? {
            let Some(g) = edge::faces(target, e, None)?
                .into_iter()
                .find(|g| left.contains(g))
            else {
                continue;
            };
            let goes_on = (is_flat(k, target, f)? && is_flat(k, target, g)?)
                || (is_straight(k, target, e)?
                    && along.map_or(Ok(true), |along| touches(target, g, along))?);
            if goes_on && is_smooth(k, target, e)? {
                left.remove(&g);
                own.insert(g);
                visit.push(g);
            }
        }
    }
    Ok(())
}

/// Whether `f` shares an edge with one of `others`.
fn touches(target: &Brep, f: FaceId, others: &BTreeSet<FaceId>) -> Result<bool> {
    for e in face::p4::edges(target, f, None, false, None)? {
        if edge::faces(target, e, None)?
            .iter()
            .any(|g| *g != f && others.contains(g))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the face `f` is flat.
fn is_flat(k: &Kernel, target: &Brep, f: FaceId) -> Result<bool> {
    Ok(match face::p2::surface(target, f)? {
        Some(surface) => plane_of(k, surface)?.is_some(),
        None => false,
    })
}

/// Whether the edge `e` is straight, within its own tolerance.
fn is_straight(k: &Kernel, target: &Brep, e: EdgeId) -> Result<bool> {
    Ok(match edge::curve(target, e)? {
        Some(curve) => {
            curve
                .is_linear(k, edge::tolerance(target, e)?, false)?
                .linear
        }
        None => false,
    })
}

/// Whether the two faces of `e` run on into each other half way along it, within the kernel's
/// angle tolerance. Read without making anything on the body, whose faces are being selected.
fn is_smooth(k: &Kernel, target: &mut Brep, e: EdgeId) -> Result<bool> {
    if !edge::is_manifold(target, e)? {
        return Ok(false);
    }
    let Some(eu) = eu1::primary_edgeuse(target, e)? else {
        return Ok(false);
    };
    let Some(across) = eu1::radial(target, eu)? else {
        return Ok(false);
    };
    let middle = edge::interval(target, e)?.evaluate(0.5);
    let options = eu2::StepOffOptions {
        ok_to_make_uv_trim_curve: false,
        ..eu2::StepOffOptions::default()
    };
    let mut normal = |eu: EdgeuseId| -> Result<Vec3> {
        eu2::evaluate_binormal_step_off(k, target, eu, middle, 0.0, &options)?
            .face_normal
            .unitize()
    };
    Ok((normal(eu)? - normal(across)?).length() <= ANG_TOL_RAD)
}

//! Blends traced beside each other ahead of the executive's loop (not upstream).
//!
//! The loop (`FilletExecutive::calculate_solver_geometry`) traces one solver after another, each
//! on the session's one target and pseudo B-rep. A trace that neither splits its geometry nor
//! adds one writes its solver, its geometry, that geometry's rails and the uses at their ends
//! ([`Island`]); of the rest it only reads, as the corners left it, the vertices its rails end
//! at. So the traces run on copies, and the loop takes each answer in its own turn: the solver
//! and its island put in place of the session's.
//!
//! What a trace may write is not taken on trust. Nothing is taken from a copy that a trace wrote
//! to elsewhere, added a record to or wrote to the target of, that stopped on a knot line, or
//! where any trace noted something for the tries round this one; nor where what the trace read
//! has changed when its turn comes. The loop then traces that solver itself, as it does one
//! whose trace failed, so a refusal, its notes and its order are the loop's own.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use super::{live_solver_ops, FilletObject, SessionGeometryContext, SessionObjects, SolverObject};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_executive::p3::{ErrorInfo, FilletExecutive};
use crate::blend::fillet_geom::p1::{
    FilletBrep, FilletGeomId, FilletSolverId, FilletVertex, FilletVertexuse,
};
use crate::blend::fillet_solver::p1::FilletSolver;
use crate::blend::fillet_solver::p2::SolverErrorObject;
use crate::error::Result;
use crate::intersect::surface_intersector::p3::noting_knot_stops;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, VertexId, VertexuseId};

/// The most copies of the B-reps made for one call, each traced on by one worker: traces past it
/// share a copy. A constant, so that the copies do not depend on the machine.
const MOST_SHARES: usize = 16;

/// The fewest solvers traced ahead where the rounds are proved: the proof is most of such a
/// trace, and works its own spans and pieces out on the workers unless it runs on one itself, so
/// fewer edges are done sooner in turn. A constant, as [`MOST_SHARES`].
const FEWEST_PROVED: usize = 4;

/// The solvers traced ahead and not yet taken.
#[derive(Debug, Default)]
pub(super) struct TracesAhead {
    traces: BTreeMap<FilletSolverId, Trace>,
    /// The pseudo B-reps they were traced on.
    pseudos: Vec<FilletBrep>,
    /// The records the session's pseudo B-rep had then.
    counts: [usize; 6],
}

#[derive(Debug)]
struct Trace {
    /// The solver as traced.
    solver: SolverObject,
    note: ErrorInfo<SolverErrorObject>,
    island: Island,
    /// What the trace started from in the pseudo B-rep.
    from: Start,
    /// Which of `pseudos` holds its island.
    pseudo: usize,
}

/// The records of the pseudo B-rep one solver's trace writes.
#[derive(Debug)]
struct Island {
    geom: FilletGeomId,
    edges: BTreeSet<EdgeId>,
    edgeuses: BTreeSet<EdgeuseId>,
    vertexuses: BTreeSet<VertexuseId>,
}

/// The vertices the rails of an [`Island`] end at and the uses there.
#[derive(Debug, PartialEq)]
struct Start {
    vertices: Vec<(VertexId, FilletVertex, Point3)>,
    vertexuses: Vec<(VertexuseId, FilletVertexuse)>,
}

impl Island {
    /// The island of `solver`'s one geometry; `None` for a solver with none or more, or whose
    /// geometry is to be split.
    fn of(pseudo: &FilletBrep, solver: &FilletSolver) -> Result<Option<Self>> {
        let &[geom] = solver.fillet_geoms.as_slice() else {
            return Ok(None);
        };
        let b = pseudo.brep();
        let record = pseudo.geom(geom)?;
        if record.split_flag() {
            return Ok(None);
        }
        let mut edges = BTreeSet::new();
        edges.extend(record.rails.iter().flatten());
        edges.extend(&record.other_rails1);
        edges.extend(&record.other_rails2);
        let mut edgeuses = BTreeSet::new();
        for &e in &edges {
            edgeuses.extend(edge::edgeuses(b, e, None, None)?);
        }
        let mut vertexuses = BTreeSet::new();
        for &eu in &edgeuses {
            vertexuses.extend(b.edgeuse(eu)?.vertexuse);
        }
        Ok(Some(Self {
            geom,
            edges,
            edgeuses,
            vertexuses,
        }))
    }

    fn start(&self, pseudo: &FilletBrep) -> Result<Start> {
        let b = pseudo.brep();
        let mut ends = BTreeSet::new();
        for &e in &self.edges {
            let (start, end) = vertex::edge_vertex_pair(b, e)?;
            ends.extend(start.into_iter().chain(end));
        }
        Ok(Start {
            vertices: ends
                .into_iter()
                .map(|v| Ok((v, pseudo.fillet_vertex(v)?.clone(), b.vertex(v)?.point)))
                .collect::<Result<_>>()?,
            vertexuses: self
                .vertexuses
                .iter()
                .map(|&vu| Ok((vu, pseudo.fillet_vertexuse(vu)?.clone())))
                .collect::<Result<_>>()?,
        })
    }

    /// These records of `ours` and `theirs` exchanged, by move: a copied curve would lose its
    /// owner.
    fn exchange(&self, ours: &mut FilletBrep, theirs: &mut FilletBrep) -> Result<()> {
        use std::mem::swap;
        swap(ours.geom_mut(self.geom)?, theirs.geom_mut(self.geom)?);
        for &e in &self.edges {
            swap(ours.brep_mut().edge_mut(e)?, theirs.brep_mut().edge_mut(e)?);
            swap(ours.fillet_edge_mut(e)?, theirs.fillet_edge_mut(e)?);
        }
        for &eu in &self.edgeuses {
            swap(
                ours.brep_mut().edgeuse_mut(eu)?,
                theirs.brep_mut().edgeuse_mut(eu)?,
            );
        }
        for &vu in &self.vertexuses {
            swap(
                ours.brep_mut().vertexuse_mut(vu)?,
                theirs.brep_mut().vertexuse_mut(vu)?,
            );
            swap(
                ours.fillet_vertexuse_mut(vu)?,
                theirs.fillet_vertexuse_mut(vu)?,
            );
        }
        Ok(())
    }
}

/// A copy of `pseudo` a trace runs on in its place: the same ids, geometry and records. The
/// knees noted on it stay behind: no trace reads them.
fn standing_copy(pseudo: &FilletBrep) -> Result<FilletBrep> {
    let mut copy = FilletBrep::new();
    *copy.brep_mut() = pseudo.brep().clone_for_trial_keeping_definitions()?;
    let b = pseudo.brep();
    for (v, record) in pseudo.fillet_vertices() {
        copy.insert_fillet_vertex(v, record.clone());
    }
    for e in b.edges().ids() {
        if let Ok(record) = pseudo.fillet_edge(e) {
            copy.insert_fillet_edge(e, record.clone());
        }
    }
    for eu in b.edgeuses().ids() {
        if let Ok(record) = pseudo.fillet_edgeuse(eu) {
            copy.insert_fillet_edgeuse(eu, *record);
        }
    }
    for vu in b.vertexuses().ids() {
        if let Ok(record) = pseudo.fillet_vertexuse(vu) {
            copy.insert_fillet_vertexuse(vu, record.clone());
        }
    }
    for &e in pseudo.edge_list() {
        copy.add_edge(e);
    }
    for geom in pseudo.geoms() {
        copy.add_geom(geom.clone());
    }
    Ok(copy)
}

/// How many records of each kind `pseudo` has: a trace that adds one is left to the loop, whose
/// ids follow its order.
fn record_counts(pseudo: &FilletBrep) -> [usize; 6] {
    let b = pseudo.brep();
    [
        b.edges().len(),
        b.vertices().len(),
        b.edgeuses().len(),
        b.vertexuses().len(),
        pseudo.edge_list().len(),
        pseudo.geoms().len(),
    ]
}

/// Whether `copy` has every vertex as `pseudo` has it, and every edge outside `written`.
fn alike_outside(
    copy: &FilletBrep,
    pseudo: &FilletBrep,
    written: &BTreeSet<EdgeId>,
) -> Result<bool> {
    let (b, c) = (pseudo.brep(), copy.brep());
    for (v, record) in pseudo.fillet_vertices() {
        if copy.fillet_vertex(v)? != record
            || c.vertex(v)?.point != b.vertex(v)?.point
            || vertex::tolerance(c, v)? != vertex::tolerance(b, v)?
        {
            return Ok(false);
        }
    }
    for e in b.edges().ids().filter(|e| !written.contains(e)) {
        if copy.fillet_edge(e).ok() != pseudo.fillet_edge(e).ok()
            || edge::curve(c, e)?.is_some() != edge::curve(b, e)?.is_some()
            || edge::interval(c, e)? != edge::interval(b, e)?
            || edge::tolerance(c, e)? != edge::tolerance(b, e)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The solvers one worker traces one after another, on B-reps of its own.
struct Share {
    solvers: Vec<(FilletSolverId, SolverObject, Island)>,
    target: Brep,
    pseudo: FilletBrep,
    corners: Vec<FilletCorner>,
}

/// One solver traced, what it noted and its island.
struct Made {
    id: FilletSolverId,
    solver: SolverObject,
    island: Island,
    note: ErrorInfo<SolverErrorObject>,
}

/// What a [`Share`] made of its solvers, up to the first the loop must trace itself.
struct Traced {
    solvers: Vec<Made>,
    pseudo: FilletBrep,
}

impl Share {
    /// `None` where a trace wrote outside its island.
    fn trace(
        mut self,
        k: &Kernel,
        solvers: &[Option<SolverObject>],
        pseudo: &FilletBrep,
        executive: &FilletExecutive<FilletObject>,
    ) -> Option<Traced> {
        let target_before = self.target.write_stamps();
        let records_before = record_counts(&self.pseudo);
        let mut written = BTreeSet::new();
        let mut traced = Vec::new();
        for (id, mut solver, island) in self.solvers {
            let index = id.0 as usize;
            let mut note = ErrorInfo::default();
            let mut context = SessionGeometryContext {
                current: id,
                before: solvers.get(..index).unwrap_or(&[]),
                after: solvers.get(index + 1..).unwrap_or(&[]),
                executive,
                corners: &mut self.corners,
            };
            let made = FilletSolver::calc_fillet_geom_with_context(
                live_solver_ops(&mut solver),
                k,
                &mut self.target,
                &mut self.pseudo,
                &mut context,
                &mut note,
            );
            written.extend(island.edges.iter().copied());
            if made.is_err()
                || self.target.write_stamps() != target_before
                || record_counts(&self.pseudo) != records_before
            {
                break;
            }
            traced.push(Made {
                id,
                solver,
                island,
                note,
            });
        }
        alike_outside(&self.pseudo, pseudo, &written)
            .ok()?
            .then_some(Traced {
                solvers: traced,
                pseudo: self.pseudo,
            })
    }
}

impl SessionObjects<'_> {
    /// The solvers to trace ahead, with their islands: a constant radius or distance beside at
    /// least one spline face (the exact round between two analytic faces costs less than a
    /// copy), with an island no other solver shares. None where an end is planned, whose pieces
    /// are made from the traced geometry between the loop's turns, or a solver has not its one
    /// geometry, and may read past its rails.
    fn traces_apart(&self) -> Result<Vec<(FilletSolverId, Island)>> {
        let mut islands = Vec::new();
        let mut owners: BTreeMap<EdgeId, usize> = BTreeMap::new();
        for (index, slot) in (0_u32..).zip(&self.solvers) {
            let Some(solver) = slot else { continue };
            let base = solver.base();
            if base.end_plans.iter().any(Option::is_some) {
                return Ok(Vec::new());
            }
            let Some(island) = Island::of(&self.pseudo, base)? else {
                return Ok(Vec::new());
            };
            for &e in &island.edges {
                *owners.entry(e).or_default() += 1;
            }
            let id = FilletSolverId(index);
            if matches!(
                solver,
                SolverObject::ConstantRadius(_) | SolverObject::ConstantDistance(_)
            ) && self.tight_corner_bridge_for_solver(id).is_none()
                && beside_a_spline(base)?
            {
                islands.push((id, island));
            }
        }
        islands.retain(|(_, island)| island.edges.iter().all(|e| owners.get(e) == Some(&1)));
        Ok(islands)
    }

    /// Traces the solvers that stand apart beside each other, for the loop to take
    /// ([`Self::take_trace_ahead`]). Where anything is in doubt nothing is kept, and the loop
    /// traces as without it.
    pub(super) fn trace_ahead(
        &mut self,
        k: &mut Kernel,
        executive: &FilletExecutive<FilletObject>,
    ) {
        self.traces_ahead = TracesAhead::default();
        if self.solvers.len() < 2 || solidcore_kernel::works_alone(k) {
            return;
        }
        crate::profile::profile_scope!(k, "blend::session::trace_ahead");
        let mut tried = solidcore_kernel::attempts::begin("blend.trace_ahead");
        let Ok(apart) = self.traces_apart() else {
            tried.none("solvers not read");
            return;
        };
        if apart.len() < 2 {
            tried.none("fewer than two apart");
            return;
        }
        if apart.len() < FEWEST_PROVED && !k.uncertified() {
            tried.none("few and proved");
            return;
        }
        // The UV trim of its first edge use is the first thing a trace makes on the target, of
        // that edge and its face alone: made here, so that the copies have it. (One that fails
        // fails again in its solver's turn.)
        for (id, _) in &apart {
            let first = self.solver(*id).and_then(|solver| solver.base().edgeuse(0));
            let Ok(Some(eu)) = first else { continue };
            if eu3::get_or_create_uv_trim_curve(k, self.target, eu, false, false, true).is_err() {
                tried.none("a trim not made");
                return;
            }
        }
        let asked = apart.len();
        let Ok(shares) = self.shares(apart) else {
            tried.none("not copied");
            return;
        };
        let (solvers, pseudo) = (self.solvers.as_slice(), &self.pseudo);
        let (made, noted) = k.noting_apart(|k| {
            solidcore_kernel::work_out_beside(k, shares.len(), |wk, i| {
                let share = shares.get(i)?.lock().ok()?.take()?;
                let (traced, stopped) =
                    noting_knot_stops(|| share.trace(wk, solvers, pseudo, executive));
                traced.filter(|_| !stopped)
            })
        });
        if noted {
            tried.none("noted");
            return;
        }
        let mut ahead = TracesAhead {
            counts: record_counts(&self.pseudo),
            ..TracesAhead::default()
        };
        for traced in made.into_iter().flatten() {
            let Some(traced) = traced.take(k) else {
                continue;
            };
            let pseudo = ahead.pseudos.len();
            for made in traced.solvers {
                let Ok(from) = made.island.start(&self.pseudo) else {
                    continue;
                };
                ahead.traces.insert(
                    made.id,
                    Trace {
                        solver: made.solver,
                        note: made.note,
                        island: made.island,
                        from,
                        pseudo,
                    },
                );
            }
            ahead.pseudos.push(traced.pseudo);
        }
        tried.note("asked", &asked);
        tried.note("kept", &ahead.traces.len());
        tried.built();
        self.traces_ahead = ahead;
    }

    /// The solvers `apart` dealt out in turn, each share with copies of the B-reps.
    fn shares(&self, apart: Vec<(FilletSolverId, Island)>) -> Result<Vec<Mutex<Option<Share>>>> {
        let count = apart.len().clamp(1, MOST_SHARES);
        let mut dealt: Vec<Vec<_>> = (0..count).map(|_| Vec::new()).collect();
        for (i, (id, island)) in apart.into_iter().enumerate() {
            let solver = self.solver(id)?.clone();
            if let Some(share) = dealt.get_mut(i % count) {
                share.push((id, solver, island));
            }
        }
        dealt
            .into_iter()
            .map(|solvers| {
                Ok(Mutex::new(Some(Share {
                    solvers,
                    target: self.target.clone_for_trial_keeping_definitions()?,
                    pseudo: standing_copy(&self.pseudo)?,
                    corners: self.corners.clone(),
                })))
            })
            .collect()
    }

    /// Puts the solver `id` traced ahead in the session, as its own trace would have left it;
    /// what it noted, or `None` where the loop is to trace it.
    pub(super) fn take_trace_ahead(
        &mut self,
        id: FilletSolverId,
    ) -> Result<Option<ErrorInfo<SolverErrorObject>>> {
        let Some(trace) = self.traces_ahead.traces.remove(&id) else {
            return Ok(None);
        };
        if self.traces_ahead.counts != record_counts(&self.pseudo)
            || trace.island.start(&self.pseudo)? != trace.from
        {
            return Ok(None);
        }
        let (Some(slot), Some(traced)) = (
            self.solvers.get_mut(id.0 as usize),
            self.traces_ahead.pseudos.get_mut(trace.pseudo),
        ) else {
            return Ok(None);
        };
        trace.island.exchange(&mut self.pseudo, traced)?;
        *slot = Some(trace.solver);
        Ok(Some(trace.note))
    }
}

/// Whether one of the two faces `solver` blends is a spline.
fn beside_a_spline(solver: &FilletSolver) -> Result<bool> {
    let mut spline = false;
    for rail in 0..2 {
        let Some(slot) = solver.surface(rail)? else {
            return Ok(false);
        };
        spline |= matches!(
            slot.surface.base_surface().kind(),
            SurfaceKind::BSpline(_) | SurfaceKind::ProceduralBlend(_)
        );
    }
    Ok(spline)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    /// A copy a trace wrote to outside its island is told from the pseudo B-rep it was made of.
    #[test]
    fn a_write_outside_the_island_is_seen() {
        let k = Kernel::default();
        let mut pseudo = FilletBrep::new();
        let v = pseudo.brep_mut().add_vertex(Vec3::ZERO).unwrap();
        pseudo.insert_fillet_vertex(v, FilletVertex::new(&k, None));
        let none = BTreeSet::new();
        let mut copy = standing_copy(&pseudo).unwrap();
        assert!(alike_outside(&copy, &pseudo, &none).unwrap());
        copy.brep_mut().vertex_mut(v).unwrap().point = Vec3::X;
        assert!(!alike_outside(&copy, &pseudo, &none).unwrap());
    }
}

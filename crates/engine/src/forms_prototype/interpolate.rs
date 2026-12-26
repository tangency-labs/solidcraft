//! Interpolate: the Form's points move until its surface passes through where they were.
//!
//! An unrefined Form is solved by the kernel, which asks for the surface a few dozen times and
//! takes any number of points. A refined Form goes through the solve that surface points use
//! (`set_hierarchical`), with its limit of points. Either way the result is measured on the
//! surface the Form then shows, and one that does not pass through the points is not kept.
//!
//! Only the given points move. On a refined Form a control of a coarser level moves at its own
//! level and would carry the controls beside it part of the way. Those, frozen or not, are put
//! back where they showed, by details of the last level, which carry nothing along, and the solve
//! reckons with them there. The points of the surface's net that are no controls follow as in any
//! edit, so the surface keeps a small unevenness beside a control that was put back.
use super::freeze::SOLVED;
use super::*;
use crate::doc::forms::{editable_control, frozen_closure};
use crate::schema::forms_prototype::InterpolateReply;
use solidcraft_feature_forms::hierarchy::Hierarchy;

/// The surface passes through a point that lies no farther than this from it, in mm.
pub(crate) const THROUGH: f64 = 1e-6;

/// The largest of `distances`; infinite where one of them is no number.
fn farthest(distances: impl Iterator<Item = f64>) -> f64 {
    distances.fold(0.0, |most, distance| if distance.is_nan() { f64::INFINITY } else { most.max(distance) })
}
/// The refusal of a result that would leave the surface `deviation` mm off one of the points.
fn off_by(deviation: f64) -> EngineError {
    error(format!("Interpolate cannot bring the surface through these points: it would stay {deviation:.6} mm off one of them; select fewer points"))
}

/// The controls of `h` that an Interpolate of `requested` leaves where they show: every one an
/// edit can move but the requested ones. The frozen ones are among them: held at their own
/// level they would carry the controls beside them along in turn.
pub(super) fn left_in_place(h: &Hierarchy, requested: &[usize]) -> Vec<usize> {
    let moving: BTreeSet<usize> = requested.iter().copied().collect();
    h.controls.keys().copied().filter(|id| !moving.contains(id) && editable_control(Some(h), *id)).collect()
}

impl Form {
    /// `h` with the controls `kept` back where this Form shows them. They go back by details of
    /// the last level, which move no other point of the Form's net.
    pub(super) fn put_back(&self, h: Hierarchy, kept: &[usize]) -> Result<Hierarchy> {
        let mut cage = h.evaluate().map_err(error)?;
        let mut carried = false;
        for &id in kept {
            let (Some(now), Some(&was)) = (cage.points.get_mut(id), self.cage.points.get(id)) else {
                return Err(error("invalid hierarchical control"));
            };
            if *now != was {
                *now = was;
                carried = true;
            }
        }
        if carried { h.with_evaluator(&cage).map_err(error) } else { Ok(h) }
    }

    /// Move `vertices` (every point when empty) so that the surface passes through where they are
    /// now, as one undo step. Symmetry partners go along. Frozen points stay, and the surface is
    /// not asked to pass through those.
    pub fn interpolate(&mut self, vertices: &[usize]) -> Result<InterpolateReply> {
        if self.edit_face.is_some() {
            return Err(error("Interpolate solves the surface of a Form; Edit Face moves the face's own control net: move its points, or Cancel"));
        }
        if self.matching.is_some() {
            return Err(error("detach Match before Interpolate"));
        }
        if self.profile.is_some() {
            return Err(error("a Form Surface passes through its guide points already"));
        }
        // A point's copies move as it does, so the surface passes through them too. The rim of a
        // trim wall is no point of the cage: the Form derives it, and it is left out.
        let cage = self.cage.points.len();
        let asked: Vec<usize> = frozen_closure(self.editable_points(vertices)?, self.symmetry.as_ref()).into_iter().filter(|&id| id < cage).collect();
        // Frozen points stay, and the surface is not asked to pass through them.
        let ids: Vec<usize> = asked.iter().copied().filter(|id| !self.frozen.contains(id)).collect();
        let held = asked.len() - ids.len();
        if ids.is_empty() {
            return Err(error("nothing to interpolate: the points are frozen, or the Form derives them"));
        }
        // A Form's placement turns and moves it and keeps every length, so the distances in the
        // Form's own frame are the distances in the design.
        let point = |points: &[Vec3], id: usize| points.get(id).copied().ok_or_else(|| error("invalid Form point"));
        let targets = ids.iter().map(|&id| point(&self.logical.points, id)).collect::<Result<Vec<_>>>()?;
        let off = |form: &Form| -> Result<f64> {
            let distances = ids.iter().zip(&targets).map(|(&id, &target)| Ok(point(&form.local_vertices, id)?.dist(target)));
            Ok(farthest(distances.collect::<Result<Vec<_>>>()?.into_iter()))
        };
        let before = off(&*self)?;
        if before <= THROUGH {
            return Err(error("the surface passes through these points already"));
        }
        let mut next = self.clone();
        if self.hierarchy.is_some() {
            if ids.len() > SOLVED {
                return Err(error(format!(
                    "Interpolate solves at most {SOLVED} points of a refined Form at a time, and {} would move: select fewer points",
                    ids.len()
                )));
            }
            let positions: Vec<_> = targets.iter().map(|p| [p.x, p.y, p.z]).collect();
            next.set_hierarchical(&ids, &positions, true, Placed::SurfaceAlone)
                .map_err(|e| error(format!("{e}; {} points would move", ids.len())))?;
        } else {
            let wanted: Vec<_> = ids.iter().copied().zip(targets.iter().copied()).collect();
            let solved = solidcraft_feature_forms::interpolate::interpolate(&self.cage, &wanted).map_err(error)?;
            // What the solve could not reach is told before the Form's surface is built anew.
            if solved.deviation.is_nan() || solved.deviation > THROUGH {
                return Err(off_by(solved.deviation));
            }
            let (solved, positions): (Vec<_>, Vec<_>) = solved.points.into_iter().map(|(id, p)| (id, [p.x, p.y, p.z])).unzip();
            next.set_local(&solved, &positions, true)?;
        }
        let deviation = off(&next)?;
        if deviation > THROUGH {
            return Err(off_by(deviation));
        }
        // A refined Form's net has points that are no controls, and the rim of a trim wall follows
        // its edge: what moved is told of the controls an edit can move.
        let hierarchy = self.hierarchy.as_ref();
        let shown = self.logical.points.iter().zip(&next.logical.points).enumerate().filter(|(id, _)| editable_control(hierarchy, *id));
        let moves: Vec<f64> = shown.map(|(_, (&from, &to))| from.dist(to)).collect();
        let reply = InterpolateReply {
            points: ids.len(),
            held,
            moved: moves.iter().filter(|&&by| by > THROUGH).count(),
            largest_move: farthest(moves.iter().copied()),
            before,
            deviation,
        };
        *self = next;
        Ok(reply)
    }
}

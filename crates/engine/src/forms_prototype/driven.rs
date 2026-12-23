//! Edit Face in Form mode: moves whose displacement is given as expressions. The cage shows each
//! with the value its expressions have as it is made; Finish keeps the expressions with the points
//! they move, so the edit follows the design's parameters.
use super::{Form, error};
use crate::Result;
use crate::doc::{self, Expr};
use solidcraft_kernel::api::Vec3;

/// Shares nearer to 0 or 1 than this are rounding of the subdivision solve.
const SHARE_ROUNDING: f64 = 1e-12;

/// A move of the open Edit Face given as expressions.
#[derive(Clone, Debug)]
pub struct DrivenShift {
    /// The displacement along the axes of the edited body.
    pub by: [Expr; 3],
    /// What `by` came to as the move was made: the cage holds this.
    pub value: Vec3,
    /// Each cage point that moves, and how much of the displacement it takes.
    pub shares: Vec<(usize, f64)>,
}

impl Form {
    /// Move `vertices` by `by` (length expressions along `axes`, in the world), each by its
    /// weight of it, and keep the expressions. `control` moves the cage's own points; else the
    /// points on the surface move, as a drag moves them. One undo step.
    pub(crate) fn move_by_expressions(
        &mut self,
        document: &doc::Document,
        vertices: &[usize],
        weights: &[f64],
        mut by: [Expr; 3],
        axes: [Vec3; 3],
        control: bool,
    ) -> Result<()> {
        let source = self.edit_face.as_ref().ok_or_else(|| error("only Edit Face keeps a move's expressions"))?;
        if self.symmetry.is_some() {
            return Err(error("turn symmetry off to move points by an expression"));
        }
        let [x, y, z] = axes.map(|a| [a.x, a.y, a.z, 0.0]);
        let into_body = doc::mat_inverse(&source.frame.matrix()).ok_or_else(|| error("the body's placement has no inverse"))?;
        let turn = doc::mat_mul(&into_body, &[x, y, z, [0.0, 0.0, 0.0, 1.0]]);
        // Along the body's own axes the expressions stay as they were typed.
        if turn[..3] != doc::IDENTITY[..3] {
            doc::map_vector_expr(&turn, &mut by);
        }
        let value = document.eval_point(&by).map_err(error)?;
        let world = source.frame.vector(value);
        let shares = self.shares(vertices, weights, control)?;
        let now = self.control_positions();
        let mut ids = Vec::with_capacity(shares.len());
        let mut positions = Vec::with_capacity(shares.len());
        for &(id, share) in &shares {
            let p = *now.get(id).ok_or_else(|| error("invalid control vertex"))? + world * share;
            ids.push(id);
            positions.push([p.x, p.y, p.z]);
        }
        let mut moved = self.clone();
        moved.checkpoint();
        moved.redo.clear();
        moved.set(&ids, &positions, false)?;
        moved.driven.push(DrivenShift { by, value, shares });
        moved.revision = moved.revision.wrapping_add(1);
        *self = moved;
        Ok(())
    }

    /// How much of a displacement each cage point takes when `vertices` move by it, each by its
    /// weight. The moves are linear, so one unit step tells.
    fn shares(&self, vertices: &[usize], weights: &[f64], control: bool) -> Result<Vec<(usize, f64)>> {
        if vertices.is_empty() || vertices.len() != weights.len() || weights.iter().any(|w| !(0.0..=1.0).contains(w)) {
            return Err(error("select points, each with a weight from 0 to 1"));
        }
        let before = self.control_positions();
        let from = if control { &before } else { &self.surface.vertices };
        let targets = vertices
            .iter()
            .zip(weights)
            .map(|(&id, &w)| from.get(id).map(|&p| p + Vec3::X * w).map(|p| [p.x, p.y, p.z]).ok_or_else(|| error("invalid control vertex")))
            .collect::<Result<Vec<_>>>()?;
        let mut probe = self.clone();
        if control {
            probe.set(vertices, &targets, false)?;
        } else {
            probe.set_surface(vertices, &targets, false)?;
        }
        let shares: Vec<(usize, f64)> = probe
            .control_positions()
            .iter()
            .zip(&before)
            .map(|(a, b)| (*a - *b).x)
            .map(|share| if (share - 1.0).abs() < SHARE_ROUNDING { 1.0 } else { share })
            .enumerate()
            .filter(|(_, share)| share.abs() >= SHARE_ROUNDING)
            .collect();
        if shares.is_empty() {
            return Err(error("the move moves no point"));
        }
        Ok(shares)
    }

    /// How far the kept expressions have moved cage point `id`, along the edited body's axes.
    pub(crate) fn driven_offset(&self, id: usize) -> Vec3 {
        let mut sum = Vec3::ZERO;
        for shift in &self.driven {
            for &(_, share) in shift.shares.iter().filter(|(point, _)| *point == id) {
                sum += shift.value * share;
            }
        }
        sum
    }
}

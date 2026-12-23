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
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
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
    /// points on the surface move, as a drag moves them. `first` puts the points somewhere else
    /// before that (the turn or scale made beside the move). One undo step; a refusal of either
    /// changes nothing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn move_by_expressions(
        &mut self,
        document: &doc::Document,
        vertices: &[usize],
        weights: &[f64],
        mut by: [Expr; 3],
        axes: [Vec3; 3],
        control: bool,
        first: Option<&[[f64; 3]]>,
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
        let mut moved = self.clone();
        moved.checkpoint();
        moved.redo.clear();
        match first {
            Some(first) if control => moved.set(vertices, first, false)?,
            Some(first) => moved.set_surface(vertices, first, false)?,
            None => {}
        }
        let shares = moved.shares(vertices, weights, control)?;
        let now = moved.control_positions();
        let mut ids = Vec::with_capacity(shares.len());
        let mut positions = Vec::with_capacity(shares.len());
        for &(id, share) in &shares {
            let p = *now.get(id).ok_or_else(|| error("invalid control vertex"))? + world * share;
            ids.push(id);
            positions.push([p.x, p.y, p.z]);
        }
        moved.set(&ids, &positions, false)?;
        moved.driven.push(DrivenShift { by, value, shares });
        moved.revision = moved.revision.wrapping_add(1);
        *self = moved;
        Ok(())
    }

    /// How much of a displacement each cage point takes when `vertices` move by it, each by its
    /// weight. The moves are linear, so one unit step tells: any step, so where a point is at the
    /// end of its reach one that goes back in is taken.
    fn shares(&self, vertices: &[usize], weights: &[f64], control: bool) -> Result<Vec<(usize, f64)>> {
        if vertices.is_empty() || vertices.len() != weights.len() || weights.iter().any(|w| !(0.0..=1.0).contains(w)) {
            return Err(error("select points, each with a weight from 0 to 1"));
        }
        let mut told = self.shares_along(0, 1.0, vertices, weights, control);
        for (axis, way) in [(0, -1.0), (1, 1.0), (1, -1.0), (2, 1.0), (2, -1.0)] {
            if told.is_ok() {
                break;
            }
            told = self.shares_along(axis, way, vertices, weights, control).or(told);
        }
        let shares = told?;
        if shares.is_empty() {
            return Err(error("the move moves no point"));
        }
        Ok(shares)
    }

    /// [`Form::shares`] told by a unit step along `axis` (0 to 2), forward (`way` 1) or back (-1).
    fn shares_along(&self, axis: usize, way: f64, vertices: &[usize], weights: &[f64], control: bool) -> Result<Vec<(usize, f64)>> {
        let step = Vec3::from([0, 1, 2].map(|a| if a == axis { way } else { 0.0 }));
        let before = self.control_positions();
        let from = if control { &before } else { &self.surface.vertices };
        let targets = vertices
            .iter()
            .zip(weights)
            .map(|(&id, &w)| from.get(id).map(|&p| p + step * w).map(|p| [p.x, p.y, p.z]).ok_or_else(|| error("invalid control vertex")))
            .collect::<Result<Vec<_>>>()?;
        let mut probe = self.clone();
        if control {
            probe.set(vertices, &targets, false)?;
        } else {
            probe.set_surface(vertices, &targets, false)?;
        }
        Ok(probe
            .control_positions()
            .iter()
            .zip(&before)
            .filter_map(|(a, b)| <[f64; 3]>::from(*a - *b).get(axis).map(|along| along * way))
            .map(|share| if (share - 1.0).abs() < SHARE_ROUNDING { 1.0 } else { share })
            .enumerate()
            .filter(|(_, share)| share.abs() >= SHARE_ROUNDING)
            .collect())
    }

    /// The kept expressions, those of the accepted Form behind an open tool and of every Undo and
    /// Redo state included, with each reference `lookup` knows renamed. Returns how many changed;
    /// a refusal changes nothing.
    pub(crate) fn rename_driven<'a>(&mut self, lookup: &dyn Fn(&str) -> Option<&'a str>) -> Result<usize> {
        let mut renamed = self.clone();
        let mut n = rename_shifts(&mut renamed.driven, lookup)?;
        if let Some(original) = &mut renamed.tool_original {
            n += std::sync::Arc::make_mut(original).rename_driven(lookup)?;
        }
        for state in renamed.undo.iter_mut().chain(&mut renamed.redo).filter(|state| !state.driven.is_empty()) {
            n += rename_shifts(&mut std::sync::Arc::make_mut(state).driven, lookup)?;
        }
        if n > 0 {
            renamed.revision = renamed.revision.wrapping_add(1);
            *self = renamed;
        }
        Ok(n)
    }

    /// Whether a kept expression, in this state or one Undo or Redo brings back, names `parameter`.
    pub(crate) fn driven_uses(&self, parameter: &str) -> bool {
        let uses = |shifts: &[DrivenShift]| {
            shifts.iter().flat_map(|shift| &shift.by).any(|by| doc::expr::references(by).iter().any(|name| name == parameter))
        };
        uses(&self.driven)
            || self.undo.iter().chain(&self.redo).any(|state| uses(&state.driven))
            || self.tool_original.as_deref().is_some_and(|form| form.driven_uses(parameter))
    }

    /// A parameter the kept expressions name that `next` doesn't have, or has in another's place
    /// (two names swapped), where `now` is the design as it is.
    pub(crate) fn driven_name_lost(&self, now: &doc::Document, next: &doc::Document) -> Option<String> {
        if !self.keeps_expressions() {
            return None;
        }
        let swapped = |name: &str| {
            let place = |document: &doc::Document| document.params.iter().position(|p| p.name == name);
            now.params.len() == next.params.len() && place(now) != place(next)
        };
        now.params
            .iter()
            .map(|p| p.name.clone())
            .chain(now.features.iter().flat_map(|f| f.param_names.iter().cloned()))
            .find(|name| (!next.has_parameter(name) || swapped(name)) && self.driven_uses(name))
    }

    /// Whether this Form, or a state Undo or Redo brings back, keeps a move's expressions.
    pub(crate) fn keeps_expressions(&self) -> bool {
        !self.driven.is_empty()
            || self.undo.iter().chain(&self.redo).any(|state| !state.driven.is_empty())
            || self.tool_original.as_deref().is_some_and(Self::keeps_expressions)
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

/// The most bytes of one kept expression.
pub(super) const MAX_EXPRESSION: usize = 4096;

fn rename_shifts<'a>(shifts: &mut [DrivenShift], lookup: &dyn Fn(&str) -> Option<&'a str>) -> Result<usize> {
    let mut n = 0;
    for by in shifts.iter_mut().flat_map(|shift| &mut shift.by) {
        let updated = doc::expr::rename_references(by, lookup);
        if updated.len() > MAX_EXPRESSION {
            return Err(error("renaming would make an expression of the open Edit Face longer than 4096 bytes"));
        }
        if updated != by.as_str() {
            *by = updated.into();
            n += 1;
        }
    }
    Ok(n)
}

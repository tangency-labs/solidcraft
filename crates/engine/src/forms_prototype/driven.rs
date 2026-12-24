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
    /// Redo state included, each as `rewrite` gives it (`None` leaves it). Returns how many
    /// changed; a refusal changes nothing.
    fn rewrite_driven(&mut self, rewrite: &dyn Fn(&Expr) -> Result<Option<Expr>>) -> Result<usize> {
        let mut rewritten = self.clone();
        let mut n = rewrite_shifts(&mut rewritten.driven, rewrite)?;
        if let Some(original) = &mut rewritten.tool_original {
            n += std::sync::Arc::make_mut(original).rewrite_driven(rewrite)?;
        }
        for state in rewritten.undo.iter_mut().chain(&mut rewritten.redo).filter(|state| !state.driven.is_empty()) {
            n += rewrite_shifts(&mut std::sync::Arc::make_mut(state).driven, rewrite)?;
        }
        if n > 0 {
            rewritten.revision = rewritten.revision.wrapping_add(1);
            *self = rewritten;
        }
        Ok(n)
    }

    /// Every kept expression with each reference `lookup` knows renamed. Returns how many changed;
    /// a refusal changes nothing.
    pub(crate) fn rename_driven<'a>(&mut self, lookup: &dyn Fn(&str) -> Option<&'a str>) -> Result<usize> {
        self.rewrite_driven(&|by| {
            let updated = doc::expr::rename_references(by, lookup);
            if updated.len() > MAX_EXPRESSION {
                return Err(error("renaming would make an expression of the open Edit Face longer than 4096 bytes"));
            }
            Ok((updated != by.as_str()).then(|| updated.into()))
        })
    }

    /// Every kept expression with the size it had in `was`, now that the design is `now`, in
    /// another unit: a number the design's unit gave its size gets that unit, as the features'
    /// numbers do. Refused, with nothing changed, where it can't be written in (`max(w, 1)`).
    pub(crate) fn keep_driven_units(&mut self, was: &doc::Document, now: &doc::Document) -> Result<()> {
        use doc::expr::{Kind, eval_with_units_given, is_literal, length_unit_or_mm, unit_info};
        let unit = length_unit_or_mm(&was.units);
        let Some((_, scale)) = unit_info(unit).filter(|_| self.keeps_expressions()) else { return Ok(()) };
        let (values, before, after) = (now.param_values().0, was.evaluation_values(), now.evaluation_values());
        let look = |name: &str| values.get(name).copied().ok_or_else(|| doc::DocError::Expr(format!("unknown parameter `{name}`")));
        self.rewrite_driven(&|by| {
            // One that doesn't read is left for Finish to report.
            let Some(size) = doc::Document::eval_as_features(&before, by, Kind::Length).ok().filter(|_| !is_literal(by)) else {
                return Ok(None);
            };
            let written = crate::cmd::length_with_unit(by, unit, scale, &values);
            let kept = written.as_deref().unwrap_or(by);
            let same = |mm: f64| (mm - size).abs() <= 1e-9 * size.abs().max(1.0);
            if eval_with_units_given(kept, &look).is_none() || !doc::Document::eval_as_features(&after, kept, Kind::Length).is_ok_and(same) {
                return Err(error(format!(
                    "the open Edit Face moves points by `{by}`, where a number is read in the design's unit: undo that move and give the number its unit, or finish or cancel Edit Face first"
                )));
            }
            Ok(written.map(Expr::from))
        })?;
        Ok(())
    }

    /// A kept expression with a number read in the design's unit, where `next` has another unit
    /// than `now`.
    pub(crate) fn driven_unit_lost(&self, now: &doc::Document, next: &doc::Document) -> Option<String> {
        use doc::expr::{eval_with_units_given, is_literal, length_unit_or_mm};
        if !self.keeps_expressions() || length_unit_or_mm(&now.units) == length_unit_or_mm(&next.units) {
            return None;
        }
        let values = next.param_values().0;
        let look = |name: &str| values.get(name).copied().ok_or_else(|| doc::DocError::Expr(format!("unknown parameter `{name}`")));
        self.find_driven(&|by| !is_literal(by) && eval_with_units_given(by, &look).is_none_or(|value| value.unitless()))
    }

    /// The first kept expression, in this state or one Undo or Redo brings back, that `test` holds for.
    fn find_driven(&self, test: &dyn Fn(&Expr) -> bool) -> Option<String> {
        let find = |shifts: &[DrivenShift]| shifts.iter().flat_map(|shift| &shift.by).find(|by| test(by)).map(|by| by.to_string());
        find(&self.driven)
            .or_else(|| self.undo.iter().chain(&self.redo).find_map(|state| find(&state.driven)))
            .or_else(|| self.tool_original.as_deref().and_then(|form| form.find_driven(test)))
    }

    /// Whether a kept expression, in this state or one Undo or Redo brings back, names `parameter`.
    pub(crate) fn driven_uses(&self, parameter: &str) -> bool {
        self.find_driven(&|by| doc::expr::references(by).iter().any(|name| name == parameter)).is_some()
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
            .chain(now.linked_params().map(|(_, p)| p.name.clone()))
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

fn rewrite_shifts(shifts: &mut [DrivenShift], rewrite: &dyn Fn(&Expr) -> Result<Option<Expr>>) -> Result<usize> {
    let mut n = 0;
    for by in shifts.iter_mut().flat_map(|shift| &mut shift.by) {
        if let Some(updated) = rewrite(by)? {
            *by = updated;
            n += 1;
        }
    }
    Ok(n)
}

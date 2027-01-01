//! Constraints that can only just be met (#44849): a point 10 mm from the origin on a line 10 mm
//! away, links stretched to their length. Off the one place left for them the residual goes with
//! the square of the way, so LM, which stops at a residual of [`TOL`], stops 1.4e-4 mm beside it.
//!
//! LM shows such a place by how it ends: a step halves the way to it, so the residual falls to a
//! quarter, where it falls a thousandfold and more next to any other solution. Only a component
//! that ends so ([`crawls`]) is taken further, by [`turning_point::settle`]; the others cost
//! nothing more.

use cad_geom::turning_point::{self, Equations, Stopped};

use super::{Block, Layout, TOL, cancelled, local_system, residual_work, system};
use crate::model::Sketch;

/// The residual of a component LM crawled to is above this. Its last step began above [`TOL`] and
/// divided it by four, and it may be shared by the constraints of a chain.
pub(super) const LANDED: f64 = TOL / 64.0;

/// Whether a few more iterations took a residual from `before` to `after` as slowly as beside a
/// place that can only just be reached. (Constraints that are only weakly tied together do so as
/// well: [`settle`] tells them apart by their gradients.)
pub(super) fn crawls(before: f64, after: f64) -> bool {
    after >= LANDED && before < 8.0 * after
}

/// One component's constraints as equations of its unknowns.
struct Component<'a, 'b> {
    sk: &'a Sketch,
    lay: &'a Layout,
    blocks: &'a [(Block<'b>, Vec<usize>)],
    vars: &'a [usize],
    col: &'a [usize],
    /// Every value of the sketch; those of `vars` are set for each pose.
    x: Vec<f64>,
    spend: &'a mut dyn FnMut(usize) -> bool,
}

impl Component<'_, '_> {
    fn go_to(&mut self, pose: &[f64]) {
        for (&v, value) in self.vars.iter().zip(pose) {
            if let Some(slot) = self.x.get_mut(v) {
                *slot = *value;
            }
        }
    }

    /// Ask for the work of `evaluations` of the residuals, counted as LM's is.
    fn charge(&mut self, evaluations: usize) -> Result<(), Stopped> {
        let work = residual_work(self.lay, self.blocks).saturating_mul(evaluations);
        if (self.spend)(work) && !cancelled() { Ok(()) } else { Err(Stopped) }
    }
}

impl Equations for Component<'_, '_> {
    fn residuals(&mut self, pose: &[f64]) -> Result<Vec<f64>, Stopped> {
        self.charge(1)?;
        self.go_to(pose);
        Ok(system(self.sk, self.lay, self.blocks, &mut self.x, false).0)
    }

    fn gradients(&mut self, pose: &[f64]) -> Result<Vec<Vec<f64>>, Stopped> {
        let n = self.vars.len();
        self.charge(n.saturating_mul(2).saturating_add(1))?;
        self.go_to(pose);
        let j = local_system(self.sk, self.lay, self.blocks, &mut self.x, self.col, n).1;
        Ok(j.data.chunks(n.max(1)).map(<[f64]>::to_vec).collect())
    }
}

/// Take the unknowns `vars` of a component LM crawled to on to the place its constraints can only
/// just be met at, if it is one. `col` gives their columns. `spend` is asked for each piece of
/// work, and the component is left as it is when it refuses one. Whether anything moved.
pub(super) fn settle(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    spend: &mut dyn FnMut(usize) -> bool,
) -> bool {
    if vars.len() > super::redundancy::MAX_REDUNDANCY_VARS {
        return false;
    }
    let pose: Vec<f64> = vars.iter().map(|v| x.get(*v).copied().unwrap_or(f64::NAN)).collect();
    let mut component = Component { sk, lay, blocks, vars, col, x: x.to_vec(), spend };
    let Some(settled) = turning_point::settle(&mut component, &pose, TOL) else { return false };
    for (&v, value) in vars.iter().zip(settled) {
        if let Some(slot) = x.get_mut(v) {
            *slot = value;
        }
    }
    true
}

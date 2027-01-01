//! The pieces of a planned end (`support_plan`), made after the solver's trace.
//!
//! Not upstream. A round whose side rail crosses a smooth edge onto another surface before
//! its End is traced as upstream traces it, on its edge's two faces. Where the end has a
//! support plan, the traced geometry is then split at each ball section the plan holds for a
//! crossing, each piece beyond a crossing is built on the face its balls reach, and the last
//! piece runs on past the end face; the End itself holds the two rail ends only, and the end
//! face cuts the pieces in the merge (the executive's global merge, as for an End at a vertex
//! of more than three edges).

use super::{live_solver_ops, FilletExecutive, FilletObject, SessionObjects, SessionRollOver};
use crate::blend::fillet_geom::p1::FilletSolverId;
use crate::blend::fillet_solver::p1::{FilletSolver, RetainedRailOwnership};
use crate::error::Result;
use crate::kernel::Kernel;

impl SessionObjects<'_> {
    /// The pieces of solver `id`'s planned end, after its trace
    /// ([`FilletSolver::apply_end_plans_with_ops`]); nothing for a solver without a plan.
    ///
    /// # Errors
    ///
    /// Those of the pieces' construction.
    pub(super) fn apply_end_plans(
        &mut self,
        k: &mut Kernel,
        id: FilletSolverId,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let Some(solver) = self.solvers.get_mut(id.0 as usize).and_then(Option::as_mut) else {
            return Ok(());
        };
        if solver.base().end_plans.iter().all(Option::is_none) {
            return Ok(());
        }
        let mut context = SessionRollOver {
            corners: &mut self.corners,
            faces: &mut self.rail_faces,
            executive,
            extended: None,
        };
        RetainedRailOwnership::with_context(
            k,
            &mut self.pseudo,
            &mut self.attributes,
            |k, pseudo, ownership| {
                FilletSolver::apply_end_plans_with_ops(
                    live_solver_ops(solver),
                    k,
                    self.target,
                    pseudo,
                    &mut context,
                    ownership,
                )
            },
        )
    }
}

//! The fit Finish gives a Form: whether it can have one tangent plane at each smooth star point,
//! settled before the Form is saved (#23996), so the saved mark says what the body has.
use super::{ConversionReport, Definition, Result};
use crate::kernel::{self, Body, result_versions};
use std::sync::{Mutex, PoisonError};

/// The body [`Definition::settle_star_points`] made, for the evaluation right after it.
struct Settled {
    definition: Definition,
    tolerance: f64,
    rigor: kernel::rigor::Rigor,
    heals: bool,
    made: (Body, ConversionReport),
    /// The kernel families making it used, which the saved result names.
    used: result_versions::Used,
}
static SETTLED: Mutex<Option<Settled>> = Mutex::new(None);

impl Definition {
    /// This definition as Finish saves it: marked smooth at its star points only where that fit
    /// holds at `tolerance`. A Form without a star point, or whose fit falls back to each patch on
    /// its own, has no mark. The body this makes is kept for [`convert_settled`], so finishing
    /// fits the Form once.
    pub fn settle_star_points(mut self, tolerance: f64) -> Result<Self> {
        self.smooth_star_points &= self.has_its_own_cage_fit() && !matches!(self.cage.star_fit_counts(), Ok(None));
        if !self.smooth_star_points {
            return Ok(self);
        }
        let before = result_versions::take_used();
        let made = super::convert(&self, tolerance);
        let used = result_versions::take_used();
        result_versions::mark_used(before);
        let made = made?;
        self.smooth_star_points = made.1.shared_star_planes;
        let settled =
            Settled { definition: self.clone(), tolerance, rigor: kernel::rigor::rigor(), heals: kernel::heals_tolerance_defects(), made, used };
        let dropped = SETTLED.lock().unwrap_or_else(PoisonError::into_inner).replace(settled);
        drop(dropped);
        Ok(self)
    }
}

/// [`super::convert`], or the body Finish has just made of the same definition the same way.
pub(crate) fn convert_settled(definition: &Definition, tolerance: f64) -> Result<(Body, ConversionReport)> {
    let kept = SETTLED.lock().unwrap_or_else(PoisonError::into_inner).take_if(|s| {
        s.tolerance == tolerance && s.rigor == kernel::rigor::rigor() && s.heals == kernel::heals_tolerance_defects() && s.definition == *definition
    });
    match kept {
        Some(settled) => {
            result_versions::mark_used(settled.used);
            Ok(settled.made)
        }
        None => super::convert(definition, tolerance),
    }
}

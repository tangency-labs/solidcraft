//! The fit Finish gives a Form: whether it can have one tangent plane at each smooth star point,
//! settled before the Form is saved (#23996), so the saved mark says what the body has.
use super::{ConversionReport, Definition, Result};
use crate::DocError;
use crate::kernel::{self, Body, result_versions};
use std::cell::Cell;
use std::sync::{Mutex, PoisonError};

/// A body [`Definition::settle_star_points`] made, for the evaluation right after it.
struct Settled {
    /// As [`in_its_own_axes`] gives it, and so is the body.
    definition: Definition,
    tolerance: f64,
    rigor: kernel::rigor::Rigor,
    heals: bool,
    made: (Body, ConversionReport),
    /// The kernel families making it used, which the saved result names.
    used: result_versions::Used,
}
/// Each is taken by the evaluation it is for. A few, so Forms finished at once keep their own;
/// the oldest goes first.
static SETTLED: Mutex<Vec<Settled>> = Mutex::new(Vec::new());
const SETTLED_KEPT: usize = 8;

thread_local! {
    static FITS: Cell<usize> = const { Cell::new(0) };
}
/// How often this thread has fitted a Form to settle its mark or to evaluate it. Finish does it
/// once, which a test of the command reads here.
#[doc(hidden)]
pub fn fits_on_this_thread() -> usize {
    FITS.get()
}
fn fitted(definition: &Definition, tolerance: f64) -> Result<(Body, ConversionReport)> {
    FITS.set(FITS.get() + 1);
    super::convert(definition, tolerance)
}

/// `definition` without its placement and its pipe's path. Finish settles a Form in the design's axes
/// and saves it in its component's, which changes both; neither changes the fit of its cage.
fn in_its_own_axes(definition: &Definition) -> Definition {
    Definition { placement: Default::default(), pipe: None, ..definition.clone() }
}

impl Definition {
    /// Whether this is the Form `saved` is, whichever fit that was saved with.
    pub fn is_unchanged_from(&self, saved: &Self) -> bool {
        Self { smooth_star_points: saved.smooth_star_points, smooth_star_seams: saved.smooth_star_seams, ..self.clone() } == *saved
    }
    /// This definition as Finish saves it: marked smooth at its star points only where that fit
    /// holds at `tolerance`. A Form without a star point, or whose fit falls back to each patch on
    /// its own, has no mark. The body this makes is kept for [`convert_settled`], so finishing
    /// fits the Form once: call it at the rigor the design is evaluated at
    /// ([`kernel::rigor::for_design`]), as a body made at another is not used again.
    ///
    /// It refuses no Form. One that cannot be fitted here has no mark, and its evaluation, which may
    /// try once more with the proofs, builds it or says why not.
    ///
    /// # Errors
    /// The work was cancelled ([`crate::progress`]).
    pub fn settle_star_points(mut self, tolerance: f64) -> Result<Self> {
        self.smooth_star_points &= self.has_its_own_cage_fit() && !matches!(self.cage.star_fit_counts(), Ok(None));
        self.smooth_star_seams &= self.smooth_star_points;
        if !self.smooth_star_points {
            return Ok(self);
        }
        let before = result_versions::take_used();
        let own = in_its_own_axes(&self);
        let made = kernel::guard("Finish Form", || Ok(super::validate_definition(&self).and_then(|()| fitted(&own, tolerance))));
        let used = result_versions::take_used();
        result_versions::mark_used(before);
        if crate::progress::cancelled() {
            return Err(DocError::Invalid("finishing the Form was cancelled".into()));
        }
        let Ok(Ok(made)) = made else {
            self.smooth_star_points = false;
            self.smooth_star_seams = false;
            return Ok(self);
        };
        self.smooth_star_points = made.1.shared_star_planes;
        self.smooth_star_seams = made.1.tied_star_seams;
        let definition = Definition { smooth_star_points: self.smooth_star_points, smooth_star_seams: self.smooth_star_seams, ..own };
        let settled = Settled { definition, tolerance, rigor: kernel::rigor::rigor(), heals: kernel::heals_tolerance_defects(), made, used };
        let mut kept = SETTLED.lock().unwrap_or_else(PoisonError::into_inner);
        let dropped = (kept.len() >= SETTLED_KEPT).then(|| kept.remove(0));
        kept.push(settled);
        // Dropped after the lock.
        drop(kept);
        drop(dropped);
        Ok(self)
    }
}

/// [`super::convert`], or the body Finish has just made of the same definition the same way.
pub(crate) fn convert_settled(definition: &Definition, tolerance: f64) -> Result<(Body, ConversionReport)> {
    let (rigor, heals) = (kernel::rigor::rigor(), kernel::heals_tolerance_defects());
    let own = in_its_own_axes(definition);
    let kept = {
        let mut kept = SETTLED.lock().unwrap_or_else(PoisonError::into_inner);
        let at = kept.iter().position(|s| s.tolerance == tolerance && s.rigor == rigor && s.heals == heals && s.definition == own);
        at.map(|at| kept.remove(at))
    };
    match kept {
        Some(settled) => {
            super::validate_definition(definition)?;
            result_versions::mark_used(settled.used);
            let (body, report) = settled.made;
            Ok((super::placed(body, &definition.placement)?, report))
        }
        None => fitted(definition, tolerance),
    }
}

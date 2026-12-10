//! Thin portable ordered-solve façade for the fill assemblers.
use crate::bspline::SplineError;
use solidcore_nurbs::ordered_solve::LinearSolveFailure as Failure;
pub(crate) use solidcore_nurbs::ordered_solve::{Band, Normal};
impl From<Failure> for SplineError {
    fn from(error: Failure) -> Self {
        let text = match error {
            Failure::InvalidShape => "the fit's equations are out of shape",
            Failure::FitSingular => "the fit's equations are singular",
            Failure::FitNonFinite => "the fit is not finite",
            Failure::PatchSingular => "the patch's equations are singular",
            Failure::PatchNonFinite => "the patch's equations have no finite solution",
            Failure::BlocksNonFinite => "the patches' equations have no finite solution",
            Failure::SharedLimit { given } => {
                return SplineError::TooLarge(format!("{given} unknowns shared by the patches about the centre (at most 4000)"));
            }
            Failure::TooLarge => return SplineError::TooLarge("the ordered solve dimension exceeds its limit".into()),
            Failure::Allocation => return SplineError::TooLarge("the ordered solve storage cannot be allocated".into()),
        };
        SplineError::Invalid(text.into())
    }
}

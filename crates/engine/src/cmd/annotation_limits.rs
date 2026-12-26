//! The smallest and largest value a toleranced plane dimension allows, for `annotation.list`. They
//! are worked out when the list is read, from what the dimension measures on the model now and the
//! tolerance it keeps: nothing is saved, so the limits of a ± tolerance follow the model.

use solidcraft_sketch::{Constraint, DimensionTolerance};

use crate::schema::annotation::{LimitsFrom, LimitsResult};

/// The limits of plane dimension `c`, which measures `measured` on the model now: `None` when that
/// isn't known, as the sketch of a plane or link that is lost keeps its last geometry. No limits
/// for a dimension without a tolerance of its own, nor for an exact or auxiliary one, which takes
/// none.
pub(super) fn limits(c: &Constraint, measured: Option<f64>) -> Option<LimitsResult> {
    let tolerance = c.tolerance.as_ref().filter(|_| c.role.is_normal())?;
    let angle = c.kind.is_angle();
    // Degrees before any sum, so 90° -0.25° is 89.75° and not a rounding away from it.
    let shown = |v: f64| if angle { v.to_degrees() } else { v };
    let (from, found) = match tolerance {
        DimensionTolerance::PlusMinus { plus, minus } => (
            LimitsFrom::PlusMinus,
            measured
                .map(|nominal| [shown(nominal) - shown(*minus), shown(nominal) + shown(*plus)])
                .ok_or_else(|| "what it measures on the model now isn't known, so there is no value to add its deviations to".to_owned()),
        ),
        DimensionTolerance::Limits { upper, lower } => (LimitsFrom::Limits, Ok([shown(*lower), shown(*upper)])),
        DimensionTolerance::Fit { fit } => (LimitsFrom::Fit, Err(format!("not supported yet: there is no table of limits for fit {fit}"))),
    };
    let mut result = LimitsResult { lower_mm: None, upper_mm: None, lower_deg: None, upper_deg: None, from, why: None };
    match tolerance.validate(angle).and(found) {
        Ok([lower, upper]) if angle => (result.lower_deg, result.upper_deg) = (Some(lower), Some(upper)),
        Ok([lower, upper]) => (result.lower_mm, result.upper_mm) = (Some(lower), Some(upper)),
        Err(why) => result.why = Some(why),
    }
    Some(result)
}

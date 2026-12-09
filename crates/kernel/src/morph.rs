//! A morph's checks the router answers before a morph is built, as `solidcraft_kernel::morph`:
//! whether a direction is one a morph projects along ([`direction_valid`]), in every build; and
//! how a morph carries a body ([`MorphOptions`], [`MorphProjection`], [`MorphMapMode`]), the
//! options [`crate::morph_surface`] takes, plain data with the same fields and cases as
//! solidcore's.
//!
//! The router asks the kernel that runs the call ([`crate::which`]). solidcore's check is the one
//! implementation: the solidcore build asks it through its adapter. The stub build has no kernel to
//! ask, so it refuses ("this build has no geometry kernel") rather than guess an answer. A morph
//! another kernel holds still checks the direction it is given as it builds (`HeldKernel::morph`).
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;

#[cfg(not(feature = "solidcore"))]
use crate::KernelError;
#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Result, Which, which};

/// How points of the target body are projected onto the base surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MorphProjection {
    /// Closest-point (normal) projection onto the base surface.
    Normal,
    /// Parallel projection along a fixed direction.
    Direction([f64; 3]),
}

/// How offsets from the base surface are carried onto the target surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MorphMapMode {
    /// The signed distance along the target surface's unit normal is kept.
    NormalToNormal,
    /// The 3D offset is kept as it is (`P + (S_target - S_base)`).
    Translate,
}

/// How a morph carries a body from one surface onto another ([`crate::morph_surface`]).
#[derive(Clone, Debug, PartialEq)]
pub struct MorphOptions {
    /// Projection onto the base surface.
    pub projection: MorphProjection,
    /// Mapping from the base surface to the target surface.
    pub map_mode: MorphMapMode,
    /// How far the deformation goes: 1 the full target surface, 0 none.
    pub scale: f64,
    /// Reverse the normalised `u` between the base and target surfaces.
    pub flip_u: bool,
    /// Reverse the normalised `v` between them.
    pub flip_v: bool,
    /// Swap the normalised `(u, v)` between them.
    pub swap_uv: bool,
    /// The refitting tolerance, in mm.
    pub tolerance: f64,
    /// The target's faces to deform, by index; `None` or empty: the whole body.
    pub faces: Option<Vec<usize>>,
}

impl Default for MorphOptions {
    /// solidcore's defaults: normal projection, normal-to-normal, the full deformation, no flips,
    /// a 0.01 mm refit.
    fn default() -> Self {
        Self {
            projection: MorphProjection::Normal,
            map_mode: MorphMapMode::NormalToNormal,
            scale: 1.0,
            flip_u: false,
            flip_v: false,
            swap_uv: false,
            tolerance: 1e-2,
            faces: None,
        }
    }
}

/// `options` as solidcore's morph takes them: the same fields and cases.
#[cfg(feature = "solidcore")]
pub(crate) fn solidcore_options(options: &MorphOptions) -> solidcraft_kernel_solidcore::services::morph::MorphOptions {
    use solidcraft_kernel_solidcore::services::morph as sc;
    sc::MorphOptions {
        projection: match options.projection {
            MorphProjection::Normal => sc::MorphProjection::Normal,
            MorphProjection::Direction(d) => sc::MorphProjection::Direction(d),
        },
        map_mode: match options.map_mode {
            MorphMapMode::NormalToNormal => sc::MorphMapMode::NormalToNormal,
            MorphMapMode::Translate => sc::MorphMapMode::Translate,
        },
        scale: options.scale,
        flip_u: options.flip_u,
        flip_v: options.flip_v,
        swap_uv: options.swap_uv,
        tolerance: options.tolerance,
        faces: options.faces.clone(),
    }
}

/// Whether `dir` is a direction a morph projects along (finite and not zero, at any scale), as the
/// kernel that runs the call says.
///
/// # Errors
/// [`crate::KernelError::Failed`]: no kernel answers it; always in the stub build.
pub fn direction_valid(dir: [f64; 3]) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(solidcraft_kernel_solidcore::services::morph::is_valid_direction(dir)),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(KernelError::Failed(format!("checking a morph direction: {NO_KERNEL}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// solidcore's check answers: any finite direction that is not zero, however short or long;
    /// zero and non-finite ones are not.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_shipped_kernel_answers_a_morph_direction() {
        assert_eq!(direction_valid([0.0, 0.0, 1.0]), Ok(true));
        assert_eq!(direction_valid([0.0, 0.0, 1e-13]), Ok(true), "a short direction is still one");
        assert_eq!(direction_valid([1e200, 0.0, 0.0]), Ok(true), "a long direction is still one");
        assert_eq!(direction_valid([0.0, 0.0, 0.0]), Ok(false));
        assert_eq!(direction_valid([f64::NAN, 0.0, 1.0]), Ok(false));
        assert_eq!(direction_valid([0.0, f64::INFINITY, 0.0]), Ok(false));
    }

    /// The options are solidcore's, field for field and case for case, defaults included.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_options_are_solidcores() {
        use solidcraft_kernel_solidcore::services::morph as sc;
        assert_eq!(solidcore_options(&MorphOptions::default()), sc::MorphOptions::default());
        let options = MorphOptions {
            projection: MorphProjection::Direction([0.0, 1.0, 0.0]),
            map_mode: MorphMapMode::Translate,
            scale: 0.5,
            flip_u: true,
            flip_v: false,
            swap_uv: true,
            tolerance: 0.05,
            faces: Some(vec![2, 0]),
        };
        let want = sc::MorphOptions {
            projection: sc::MorphProjection::Direction([0.0, 1.0, 0.0]),
            map_mode: sc::MorphMapMode::Translate,
            scale: 0.5,
            flip_u: true,
            flip_v: false,
            swap_uv: true,
            tolerance: 0.05,
            faces: Some(vec![2, 0]),
        };
        assert_eq!(solidcore_options(&options), want);
    }

    /// The stub build has no kernel to ask, so it refuses rather than answer.
    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_refuses_a_morph_direction() {
        let refused = direction_valid([0.0, 0.0, 1.0]).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("morph direction") && refused.contains(NO_KERNEL), "{refused}");
    }
}

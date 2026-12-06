//! Which continuity orders each construction builds, asked of the active kernel.
//!
//! The vocabulary (`Continuity`, `Construction`, `ContinuityLevels`) is kernel-api's. What a
//! construction builds is a kernel's capability ([`HeldKernel::continuity_levels`]):
//! [`continuity_levels`] asks the active kernel, and solidcore answers with [`solidcore_levels`]
//! when no other kernel is active. A dialog offers what the active kernel builds
//! ([`Builds::offered`]). A saved design's order outside it goes to solidcore, counted as a
//! fallback, and only an order solidcore does not build either is refused, naming the kernel and
//! the order ([`BuiltBy::built_by`]). Never a silent downgrade.
//!
//! [`HeldKernel::continuity_levels`]: solidcraft_kernel_api::HeldKernel::continuity_levels

use crate::{KernelError, Result};
pub use solidcraft_kernel_api::{Construction, Continuity, ContinuityLevels};

/// The orders solidcore builds for each construction.
///
/// HAND-OFF POINT: when solidcore learns a higher order for a construction, raise its `highest`
/// here; every command, dialog and kernel entry point reads it through [`continuity_levels`].
pub fn solidcore_levels(by: Construction) -> ContinuityLevels {
    let (lowest, highest) = match by {
        Construction::Patch => (Continuity::G0, Continuity::G4),
        Construction::Bridge => (Continuity::G0, Continuity::G3),
        Construction::Network => (Continuity::G0, Continuity::G2),
        Construction::Match => (Continuity::G1, Continuity::G3),
        Construction::BlendCurve => (Continuity::G1, Continuity::G4),
    };
    ContinuityLevels::new(lowest, highest)
}

/// The orders the active kernel builds exactly for `by`: the registered kernel's answer, else
/// solidcore's.
pub fn continuity_levels(by: Construction) -> ContinuityLevels {
    crate::route::held_kernel::active_continuity_levels(by).unwrap_or_else(|| solidcore_levels(by))
}

/// The active kernel's orders for a construction, as methods on it.
pub trait Builds {
    /// The lowest and the highest order the active kernel builds.
    fn orders(self) -> (Continuity, Continuity);
    /// Whether the active kernel builds `g`.
    fn builds(self, g: Continuity) -> bool;
    /// The orders it builds, from its lowest up: what a dialog offers.
    fn offered(self) -> Vec<Continuity>;
}

impl Builds for Construction {
    fn orders(self) -> (Continuity, Continuity) {
        let levels = continuity_levels(self);
        (levels.lowest, levels.highest)
    }

    fn builds(self, g: Continuity) -> bool {
        continuity_levels(self).builds(g)
    }

    fn offered(self) -> Vec<Continuity> {
        continuity_levels(self).offered()
    }
}

/// The check every command and kernel entry point makes before building to an order.
pub trait BuiltBy: Sized {
    /// This order if it can be built for `by`: by the active kernel, or else by solidcore, which
    /// then builds it and counts the fallback. Otherwise a refusal naming the kernel and the order.
    fn built_by(self, by: Construction) -> Result<Self>;
}

impl BuiltBy for Continuity {
    fn built_by(self, by: Construction) -> Result<Continuity> {
        let Some((kernel, levels)) = crate::route::held_kernel::active_kernel_levels(by) else {
            return solidcore_levels(by).check(self, by, "solidcore").map_err(KernelError::Invalid);
        };
        if levels.builds(self) {
            return Ok(self);
        }
        if solidcore_levels(by).builds(self) {
            crate::route::held_kernel::fell_back(&format!("{} at {}: {kernel} does not build it", by.what(), self.as_str()));
            return Ok(self);
        }
        levels.check(self, by, &kernel).map_err(KernelError::Invalid)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_words_and_tips_are_their_own() {
        let ids: Vec<&str> = Continuity::ALL.iter().flat_map(|g| [g.label_id(), g.tip_id()]).collect();
        for (i, id) in ids.iter().enumerate() {
            assert!(id.starts_with("ui.continuity_"), "{id}");
            assert!(!ids[..i].contains(id), "{id} twice");
            assert!(!id.contains("_g"), "a message id names its word, not its code: {id}");
        }
    }

    /// With no other kernel active, solidcore's table: the same orders and refusals as before
    /// the query moved to the kernel.
    #[test]
    fn solidcore_refuses_what_it_does_not_build_and_names_what_it_does() {
        assert_eq!(Continuity::words(Continuity::G0, Continuity::G2), "g0, g1 or g2");
        assert_eq!(Continuity::words(Continuity::G4, Continuity::G4), "g4");
        assert_eq!(Continuity::G4.built_by(Construction::Patch).unwrap(), Continuity::G4);
        let e = Continuity::G3.built_by(Construction::Network).unwrap_err().to_string();
        assert!(e.contains("not supported yet") && e.contains("g0, g1 or g2") && e.contains("g3") && e.contains("solidcore"), "{e}");
        let e = Continuity::G0.built_by(Construction::Match).unwrap_err().to_string();
        assert!(e.contains("g1, g2 or g3"), "{e}");
        assert!(Continuity::G4.built_by(Construction::Bridge).is_err());
        assert!(Continuity::G4.built_by(Construction::BlendCurve).is_ok());
        assert_eq!(Construction::Patch.offered(), Continuity::ALL.to_vec());
        assert_eq!(Construction::Network.offered(), vec![Continuity::G0, Continuity::G1, Continuity::G2]);
        assert_eq!(Construction::BlendCurve.offered().first(), Some(&Continuity::G1));
    }
}

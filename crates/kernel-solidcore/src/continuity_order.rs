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

use crate::Result;
pub use solidcraft_kernel_api::{Construction, Continuity, ContinuityLevels};

/// The orders solidcore builds for each construction: kernel-api's table of what the kernel we
/// ship builds ([`solidcraft_kernel_api::continuity::shipped_levels`], the hand-off point).
pub fn solidcore_levels(by: Construction) -> ContinuityLevels {
    solidcraft_kernel_api::continuity::shipped_levels(by)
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

/// The check every command and kernel entry point makes before building to an order, as a
/// `KernelError`. `Continuity::built_by` (kernel-api's, an inherent method) is the same check and
/// wins in method calls; this trait stays for callers that name it, until the next cleanup.
pub trait BuiltBy: Sized {
    /// This order if it can be built for `by`: by the active kernel, or else by solidcore, which
    /// then builds it and counts the fallback. Otherwise a refusal naming the kernel and the order.
    fn built_by(self, by: Construction) -> Result<Self>;
}

impl BuiltBy for Continuity {
    fn built_by(self, by: Construction) -> Result<Continuity> {
        Ok(Continuity::built_by(self, by)?)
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
        // The trait (named by callers) is the same check as kernel-api's method, as a KernelError.
        let e = BuiltBy::built_by(Continuity::G3, Construction::Network).unwrap_err();
        assert!(matches!(&e, crate::KernelError::Invalid(why) if why.contains("not supported yet")), "{e}");
        assert_eq!(Construction::Patch.offered(), Continuity::ALL.to_vec());
        assert_eq!(Construction::Network.offered(), vec![Continuity::G0, Continuity::G1, Continuity::G2]);
        assert_eq!(Construction::BlendCurve.offered().first(), Some(&Continuity::G1));
        // A fillet's round and its corners, and a surface extension: tangent or curvature, the
        // levels their dialogs offered before they asked the kernel.
        for by in [Construction::Fillet, Construction::FilletCorner, Construction::Extend] {
            assert_eq!(by.offered(), [Continuity::G1, Continuity::G2], "{by:?}");
        }
        // A loft's ends: free to curvature change, square to the section, what Loft and Surface
        // Loft offered when they counted under Bridge.
        assert_eq!(Construction::LoftEnds.offered(), [Continuity::G0, Continuity::G1, Continuity::G2, Continuity::G3]);
        assert_eq!(Construction::LoftEnds.offered(), Construction::Bridge.offered());
        let e = Continuity::G4.built_by(Construction::LoftEnds).unwrap_err().to_string();
        assert!(e.contains("a loft's ends") && e.contains("g0, g1, g2 or g3"), "{e}");
    }
}

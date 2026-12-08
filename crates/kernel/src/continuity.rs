//! Which continuity orders each construction builds: what a dialog offers and what a command
//! checks before it builds to an order.
//!
//! The router asks the active kernel ([`solidcraft_kernel_api::asked::active`],
//! [`HeldKernel::continuity_levels`]) and falls back to the kernel we ship, whose table its adapter
//! holds (`solidcraft_kernel_solidcore::solidcore_levels`; `docs/design/kernel-layer.md` §3, step
//! 6). A build without solidcore (the stub build) has no kernel to fall back to: it offers what a
//! kernel that says nothing builds and refuses every order no active kernel builds. Never a silent
//! downgrade.
//!
//! [`HeldKernel::continuity_levels`]: solidcraft_kernel_api::HeldKernel::continuity_levels

use solidcraft_kernel_api::{Construction, Continuity, ContinuityLevels, NotBuilt, Shipped};

/// The kernel we ship as the fallback for `by`: solidcore, through its adapter.
#[cfg(feature = "solidcore")]
fn shipped(by: Construction) -> Option<Shipped> {
    Some(solidcraft_kernel_solidcore::solidcore_shipped(by))
}

/// No kernel is shipped in the stub build.
#[cfg(not(feature = "solidcore"))]
fn shipped(_by: Construction) -> Option<Shipped> {
    None
}

/// The orders the active kernel builds exactly for `by`: the registered kernel's answer, else the
/// kernel we ship's.
pub fn continuity_levels(by: Construction) -> ContinuityLevels {
    ContinuityLevels::asked(by, shipped(by))
}

/// `g` if it can be built for `by`: by the active kernel, or else by the kernel we ship, which
/// then builds it and counts the fallback. Otherwise a refusal naming the kernel and the order.
pub fn built_by(g: Continuity, by: Construction) -> Result<Continuity, NotBuilt> {
    g.built_by(by, shipped(by))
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

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use std::sync::Arc;

    use solidcraft_kernel_api::{BackendId, HeldKernel};

    use super::*;
    use crate::held_kernel::{fallbacks, with};

    #[derive(Debug)]
    struct Named(&'static str);

    impl HeldKernel for Named {
        fn backend(&self) -> BackendId {
            BackendId(self.0)
        }
    }

    /// The orders a construction offers come from the active kernel. A kernel that says nothing
    /// builds up to tangent (G1), so a dialog offers G0 and G1. A saved order it does not build
    /// goes to solidcore, counted as a fallback; one solidcore does not build either is refused,
    /// naming the kernel and the order. With no kernel active it is solidcore's table.
    #[test]
    fn continuity_levels_come_from_the_active_kernel() {
        assert_eq!(Construction::Bridge.offered().last(), Some(&Continuity::G3), "solidcore's table");
        assert_eq!(Construction::Patch.offered(), Continuity::ALL.to_vec());
        with(Arc::new(Named("probe")), || {
            assert_eq!(Construction::Bridge.offered(), [Continuity::G0, Continuity::G1]);
            assert_eq!(Construction::Match.offered(), [Continuity::G1]);
            assert_eq!(Construction::Fillet.offered(), [Continuity::G1], "a fillet's G2 round is solidcore's");
            assert_eq!(Construction::Extend.offered(), [Continuity::G1]);
            assert!(built_by(Continuity::G1, Construction::Bridge).is_ok());
            assert!(built_by(Continuity::G3, Construction::Bridge).is_ok(), "solidcore builds it");
            assert!(fallbacks().iter().any(|(what, _)| what.contains("at g3: probe does not build it")), "{:?}", fallbacks());
            let refused = built_by(Continuity::G4, Construction::Bridge).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(refused.contains("probe") && refused.contains("g4") && refused.contains("not supported yet"), "{refused}");
        });
    }
}

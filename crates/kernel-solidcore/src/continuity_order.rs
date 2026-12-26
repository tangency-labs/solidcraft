//! The continuity orders solidcore builds for each construction, and the check solidcore's own
//! entry points make before building to an order.
//!
//! The vocabulary (`Continuity`, `Construction`, `ContinuityLevels`) and the check itself
//! (`Continuity::built_by`) are kernel-api's; what a construction builds is a kernel's capability
//! ([`HeldKernel::continuity_levels`]). This table is solidcore's, here in its adapter
//! (`docs/design/kernel-layer.md` §3, step 6): the router asks the active kernel and falls back to
//! it (`solidcraft_kernel::continuity`), and so does [`built_by`]. Never a silent downgrade.
//!
//! [`HeldKernel::continuity_levels`]: solidcraft_kernel_api::HeldKernel::continuity_levels

use solidcraft_kernel_api::Shipped;
pub use solidcraft_kernel_api::{Construction, Continuity, ContinuityLevels};

/// The orders solidcore builds for each construction.
///
/// HAND-OFF POINT: when solidcore learns a higher order for a construction, raise its `highest`
/// here; every command, dialog and kernel entry point reads it through the kernel query.
pub fn solidcore_levels(by: Construction) -> ContinuityLevels {
    let (lowest, highest) = match by {
        Construction::Patch => (Continuity::G0, Continuity::G4),
        Construction::Bridge | Construction::LoftEnds => (Continuity::G0, Continuity::G3),
        Construction::Network | Construction::TsplineAttach => (Continuity::G0, Continuity::G2),
        Construction::Match => (Continuity::G1, Continuity::G3),
        Construction::BlendCurve => (Continuity::G1, Continuity::G4),
        Construction::Fillet | Construction::FilletCorner | Construction::Extend => (Continuity::G1, Continuity::G2),
    };
    ContinuityLevels::new(lowest, highest)
}

/// solidcore as the kernel an order falls back to: its name and its orders for `by`.
pub fn solidcore_shipped(by: Construction) -> Shipped {
    Shipped { kernel: "solidcore", levels: solidcore_levels(by) }
}

/// `g` if it can be built for `by`: by the active kernel, or else by solidcore, which then builds
/// it and counts the fallback. Otherwise a refusal naming the kernel and the order, as invalid
/// input. The check solidcore's own entry points make before building to an order.
pub(crate) fn built_by(g: Continuity, by: Construction) -> crate::Result<Continuity> {
    Ok(g.built_by(by, Some(solidcore_shipped(by)))?)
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

    /// With no other kernel active, solidcore's table: the same orders and refusals as when the
    /// table was kernel-api's.
    #[test]
    fn solidcore_refuses_what_it_does_not_build_and_names_what_it_does() {
        assert_eq!(Continuity::words(Continuity::G0, Continuity::G2), "g0, g1 or g2");
        assert_eq!(Continuity::words(Continuity::G4, Continuity::G4), "g4");
        assert_eq!(built_by(Continuity::G4, Construction::Patch).unwrap(), Continuity::G4);
        let e = built_by(Continuity::G3, Construction::Network).unwrap_err().to_string();
        assert!(e.contains("not supported yet") && e.contains("g0, g1 or g2") && e.contains("g3") && e.contains("solidcore"), "{e}");
        let e = built_by(Continuity::G0, Construction::Match).unwrap_err().to_string();
        assert!(e.contains("g1, g2 or g3"), "{e}");
        assert!(built_by(Continuity::G4, Construction::Bridge).is_err());
        assert!(built_by(Continuity::G4, Construction::BlendCurve).is_ok());
        // A refusal is invalid input as a KernelError, in the same words.
        let e = built_by(Continuity::G3, Construction::Network).unwrap_err();
        assert!(matches!(&e, crate::KernelError::Invalid(why) if why.contains("not supported yet")), "{e}");
        assert_eq!(solidcore_levels(Construction::Patch).offered(), Continuity::ALL.to_vec());
        assert_eq!(solidcore_levels(Construction::Network).offered(), vec![Continuity::G0, Continuity::G1, Continuity::G2]);
        assert_eq!(solidcore_levels(Construction::BlendCurve).offered().first(), Some(&Continuity::G1));
        // A fillet's round and its corners, and a surface extension: tangent or curvature, the
        // levels their dialogs offered before they asked the kernel.
        for by in [Construction::Fillet, Construction::FilletCorner, Construction::Extend] {
            assert_eq!(solidcore_levels(by).offered(), [Continuity::G1, Continuity::G2], "{by:?}");
        }
        // A loft's ends: free to curvature change, square to the section, what Loft and Surface
        // Loft offered when they counted under Bridge.
        assert_eq!(solidcore_levels(Construction::LoftEnds).offered(), [Continuity::G0, Continuity::G1, Continuity::G2, Continuity::G3]);
        assert_eq!(solidcore_levels(Construction::LoftEnds), solidcore_levels(Construction::Bridge));
        let e = built_by(Continuity::G4, Construction::LoftEnds).unwrap_err().to_string();
        assert!(e.contains("a loft's ends") && e.contains("g0, g1, g2 or g3"), "{e}");
        // A T-spline side attached to edges: touching, tangent or curvature, no higher.
        assert_eq!(solidcore_levels(Construction::TsplineAttach).offered(), [Continuity::G0, Continuity::G1, Continuity::G2]);
    }
}

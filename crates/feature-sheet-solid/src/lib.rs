//! A sheet metal part's solid, built from its masters in space (#6748; `docs/design/sheet-kinds.md`,
//! "The sheet metal plan").
//!
//! The solid is never made from the flat. This crate can't reach the flat: `cargo xtask layers` fails if
//! it depends on the flat's crate, or if its source calls anything that flattens.
//!
//! It is never told what kind of surface a panel is either, and the same check fails if it asks. A plane,
//! a tube, a sphere and a free-form panel go through the same lines. A shape that fails is fixed here for
//! every shape, or refused.
//!
//! What it doesn't build yet it refuses by name: rips come with step 56 of the plan, and bends with step
//! 57. Until step 59 the app still builds its sheets with the older builder, which folds the flat
//! (`crates/doc/src/sheet_surface_fold.rs`), and step 59 deletes that one.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use solidcraft_feature_sheet_masters::{Joint, Masters};
use solidcraft_kernel::{Body, KernelError};

/// One piece of a sheet's metal.
#[derive(Clone, Debug)]
pub struct Piece {
    /// The panels it is made of, by their place in the masters.
    pub panels: Vec<usize>,
    pub solid: Body,
}

/// Why the masters' solid is not built.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum SolidRefused {
    #[error("the edge between {0} and {1} is a rip, which this builder doesn't cut yet")]
    Rip(String, String),
    #[error("the edge between {0} and {1} is a bend, which this builder doesn't round yet")]
    Bend(String, String),
    #[error("{panels}: {why}")]
    Kernel { panels: String, why: KernelError },
}

/// The solid of each piece of `masters`, in the order of [`Masters::pieces`]: its panels, given the
/// sheet's thickness on the side they face, each free edge cut square to its panel.
///
/// # Errors
/// A rip or a bend, which this builder doesn't make yet, and the kernel's refusal of a piece.
pub fn solid(masters: &Masters) -> Result<Vec<Piece>, SolidRefused> {
    let name = |p: usize| masters.panels().get(p).cloned().unwrap_or_default();
    for e in masters.edges() {
        let [a, b] = e.panels.map(name);
        match e.joint {
            Joint::Seam => {}
            Joint::Rip { .. } => return Err(SolidRefused::Rip(a, b)),
            Joint::Bend { .. } => return Err(SolidRefused::Bend(a, b)),
        }
    }
    masters
        .pieces()
        .into_iter()
        .map(|panels| match thickened(masters, &panels) {
            Ok(solid) => Ok(Piece { panels, solid }),
            Err(why) => Err(SolidRefused::Kernel { panels: panels.iter().map(|p| name(*p)).collect::<Vec<_>>().join(", "), why }),
        })
        .collect()
}

/// The faces `panels` of the masters' surface, thickened.
fn thickened(masters: &Masters, panels: &[usize]) -> Result<Body, KernelError> {
    let others: Vec<usize> = (0..masters.panels().len()).filter(|p| !panels.contains(p)).collect();
    if others.is_empty() {
        return solidcraft_kernel::thicken(masters.surface(), masters.thickness(), false);
    }
    let piece = solidcraft_kernel::remove_faces(masters.surface(), &others)?;
    solidcraft_kernel::thicken(&piece, masters.thickness(), false)
}

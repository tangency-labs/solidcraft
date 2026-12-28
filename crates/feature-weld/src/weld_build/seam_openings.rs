//! A seam over a hole or a notch in one of its flat sheets (B35-9): the run stops before it and starts
//! again after it, as a fillet and a butt weld do.

/// Why a seam or a length of it that lies all over openings is refused.
pub(super) const ALL_OPEN: &str = "a hole or a notch interrupts the seam all along the length set: nothing is left to weld there";

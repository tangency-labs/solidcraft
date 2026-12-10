//! The colours the Kernel Debug view (`--kernel-debug`) gives each kind of face, by the surface
//! label the kernel stores it on.

/// One colour per kind of face, straight sRGB, in the order of the kernel's `FaceKind::ALL`:
/// plane, plane through three points, cylinder, cone, sphere, ball patch, torus, B-spline, NURBS,
/// revolution, blend, sweep, mesh, other. `None` draws the face in the body's own colour: a plane
/// keeps the stock grey.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelKindColors(pub [Option<[u8; 3]>; 14]);

impl KernelKindColors {
    /// The colours every theme uses. Neighbouring kinds that meet on one body (a cylinder and the
    /// torus or sphere that rounds its end, a blend and the spline next to it) differ in hue and
    /// in lightness, so they stay apart with hue lost too.
    pub const DEFAULT: KernelKindColors = KernelKindColors([
        None,
        None,
        Some([58, 120, 222]),
        Some([0, 170, 190]),
        Some([136, 66, 178]),
        Some([214, 160, 232]),
        Some([245, 130, 20]),
        Some([62, 168, 72]),
        Some([182, 190, 40]),
        Some([234, 72, 140]),
        Some([206, 40, 40]),
        Some([128, 88, 60]),
        Some([90, 94, 100]),
        Some([255, 0, 255]),
    ]);

    /// The colour of the kind at `index` in `FaceKind::ALL` order; `None` for the body's own
    /// colour or an index past the kinds.
    #[must_use]
    pub fn of(&self, index: usize) -> Option<[u8; 3]> {
        self.0.get(index).copied().flatten()
    }
}

impl Default for KernelKindColors {
    fn default() -> Self {
        KernelKindColors::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No two kinds share a colour, so the view never shows two kinds as one.
    #[test]
    fn every_coloured_kind_has_its_own_colour() {
        let colours: Vec<[u8; 3]> = KernelKindColors::DEFAULT.0.iter().flatten().copied().collect();
        let distinct: std::collections::BTreeSet<[u8; 3]> = colours.iter().copied().collect();
        assert_eq!(distinct.len(), colours.len());
        assert_eq!(KernelKindColors::DEFAULT.of(0), None, "a plane keeps the body's colour");
        assert_eq!(KernelKindColors::DEFAULT.of(14), None);
    }
}

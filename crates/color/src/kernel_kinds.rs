//! The colours the Surface Types view (`inspect.surface_types`) gives each kind of face, by the
//! surface label the kernel stores it on. They are the component colours' palette
//! ([`IDENTIFICATION_PALETTE`]), one entry a kind, so the two views read alike in every theme.

use crate::IDENTIFICATION_PALETTE as P;

/// One colour per kind of face, straight sRGB, in the order of the kernel's `FaceKind::ALL`:
/// plane, plane through three points, cylinder, cone, sphere, ball patch, torus, B-spline, NURBS,
/// revolution, blend, sweep, mesh, other. `None` draws the face in the theme's body colour, so
/// planes, most of any model, stay quiet and the curved faces stand out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelKindColors(pub [Option<[u8; 3]>; 14]);

impl KernelKindColors {
    /// The first twelve identification colours, one a kind. Analytic surfaces take the cool and
    /// violet hues; B-spline and NURBS faces take red and rose, so a face that became a spline
    /// where an analytic one was expected is the one that stands out.
    pub const DEFAULT: KernelKindColors = KernelKindColors([
        None,        // plane
        None,        // plane through three points
        Some(P[4]),  // cylinder: blue
        Some(P[8]),  // cone: cyan
        Some(P[2]),  // sphere: violet
        Some(P[10]), // ball patch: magenta
        Some(P[0]),  // torus: orange
        Some(P[11]), // B-spline: red
        Some(P[5]),  // NURBS: rose
        Some(P[3]),  // revolution: lime
        Some(P[1]),  // blend: mint
        Some(P[7]),  // sweep: green
        Some(P[9]),  // mesh: indigo
        Some(P[6]),  // other: yellow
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

    /// Every coloured kind takes its own entry of the identification palette, so the view never
    /// shows two kinds as one and never a colour the component colours lack.
    #[test]
    fn every_coloured_kind_has_its_own_identification_colour() {
        let colours: Vec<[u8; 3]> = KernelKindColors::DEFAULT.0.iter().flatten().copied().collect();
        let distinct: std::collections::BTreeSet<[u8; 3]> = colours.iter().copied().collect();
        assert_eq!(distinct.len(), colours.len());
        assert!(colours.iter().all(|c| P.contains(c)), "{colours:?}");
        assert_eq!(KernelKindColors::DEFAULT.of(0), None, "a plane keeps the body's colour");
        assert_eq!(KernelKindColors::DEFAULT.of(14), None);
    }
}

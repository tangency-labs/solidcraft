//! The grid's spacing and reach for a view: one rule for every app that draws a grid on a plane,
//! so their grids step and reach alike as the view zooms.

/// How zoom steps are chosen relative to [`GridLadder::base_unit`] (level `0`).
///
/// Step 1 uses [`Self::Uniform`] only. Step 2 can add an advanced variant with separate
/// subdivision and multiple sequences below and above level `0`, plus a tail fallback factor.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum GridLadderMode {
    /// The same factor `N` subdivides on zoom in (levels `-1`, `-2`, …) and multiplies on zoom out
    /// (levels `+1`, `+2`, …), without bound.
    Uniform { factor: u32 },
}

/// Level-indexed spacing anchor at [`Self::base_unit`] (level `0`).
///
/// Integer level `k`: negative levels subdivide (finer) from the anchor, positive levels multiply
/// (coarser). At each level, `minor` is the line spacing and `major = minor ×` the multiple to the
/// next level, so major lines never shift off minor lines as the view zooms.
///
/// The renderer picks a level from view height, then may cross-fade with neighbours; it only needs
/// [`minor_at_level`], [`spacing_at_level`], and the step factors below.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLadder {
    /// Spacing at level `0` (default one design unit, e.g. 1 mm).
    pub base_unit: f64,
    pub mode: GridLadderMode,
}

impl Default for GridLadder {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl GridLadder {
    pub const DEFAULT: Self = Self { base_unit: 1.0, mode: GridLadderMode::Uniform { factor: 10 } };

    /// Default uniform ladder from preferences (`base_unit`, subdivision/multiple factor `N`).
    pub fn sanitized(base_unit: f64, uniform_factor: u32) -> Self {
        let base_unit = if base_unit.is_finite() && base_unit > 0.0 { base_unit.clamp(1e-12, 1e12) } else { 1.0 };
        let factor = uniform_factor.clamp(2, 10_000);
        Self { base_unit, mode: GridLadderMode::Uniform { factor } }
    }

    /// Step 1 uniform factor `N` (major/minor subdivision count); hostile mode values are not stored.
    pub fn uniform_factor(&self) -> u32 {
        match self.mode {
            GridLadderMode::Uniform { factor } => factor,
        }
    }

    /// Factor applied when moving from level `k` to `k - 1` (zoom in, finer lines).
    ///
    /// Step 2 advanced mode can return a per-level entry from a subdivision sequence (and a tail
    /// fallback past its end).
    pub fn subdivision_factor_at(&self, _k: i32) -> f64 {
        match self.mode {
            GridLadderMode::Uniform { factor } => f64::from(factor),
        }
    }

    /// Factor applied when moving from level `k` to `k + 1` (zoom out, coarser lines).
    ///
    /// Step 2 advanced mode can return a per-level entry from a multiple sequence (and a tail
    /// fallback past its end).
    pub fn multiple_factor_at(&self, _k: i32) -> f64 {
        match self.mode {
            GridLadderMode::Uniform { factor } => f64::from(factor),
        }
    }

    /// Minor line spacing at integer level `k` (`0` = [`base_unit`], negative subdivides, positive multiplies).
    pub fn minor_at_level(&self, k: i32) -> f64 {
        match self.mode {
            GridLadderMode::Uniform { factor } => {
                let n = f64::from(factor);
                let minor = self.base_unit * n.powi(k);
                if minor.is_finite() && minor > 0.0 { minor } else { self.base_unit.max(1e-12) }
            }
        }
    }

    /// Minor and major spacing at level `k` (`major` is one multiple step above `minor` at the same level).
    pub fn spacing_at_level(&self, k: i32) -> (f64, f64) {
        let minor = self.minor_at_level(k);
        let major = minor * self.multiple_factor_at(k);
        (minor, major)
    }

    /// Level whose minor step best matches about a tenth of the view half-height.
    pub fn level_for_view(&self, half_height: f64) -> i32 {
        let raw = half_height / 10.0;
        if !half_height.is_finite() || !raw.is_finite() || raw <= 0.0 {
            return 0;
        }
        let ratio = raw / self.base_unit;
        if !ratio.is_finite() || ratio <= 0.0 {
            return 0;
        }
        let n = f64::from(self.uniform_factor());
        ratio.log(n).floor() as i32
    }

    /// Grid spacing (minor, major) for a view of the given half height.
    pub fn grid_step(&self, half_height: f64) -> (f64, f64) {
        self.spacing_at_level(self.level_for_view(half_height))
    }

    /// How strongly to draw minor lines from their spacing in screen pixels: full strength from
    /// 4 px apart upward, gone by 2 px, smooth between.
    pub fn minor_screen_fade(&self, minor: f64, half_height: f64, viewport_height_px: f64) -> f32 {
        if viewport_height_px <= 0.0 || !half_height.is_finite() || !minor.is_finite() || minor <= 0.0 {
            return 1.0;
        }
        let world_per_px = (2.0 * half_height) / viewport_height_px;
        if !world_per_px.is_finite() || world_per_px <= 0.0 {
            return 1.0;
        }
        let px = minor / world_per_px;
        if px >= 4.0 {
            return 1.0;
        }
        if px <= 2.0 {
            return 0.0;
        }
        let t = ((px - 2.0) / 2.0).clamp(0.0, 1.0);
        (t * t * (3.0 - 2.0 * t)) as f32
    }
}

/// Grid spacing (minor, major) with the default nested ladder (`1 mm` at level 0, uniform factor `10`).
pub fn grid_step(half_height: f64) -> (f64, f64) {
    GridLadder::DEFAULT.grid_step(half_height)
}

/// The grid's half size for a view of the given half height, seen at the given slant (the cosine
/// of the angle between the view and the grid's plane): the grid reaches as far on its plane as
/// the view is wide, which stretches as the plane is seen at a slant (#3087).
///
/// The picture and the window share it, so that they draw the same grid (#4214).
pub fn grid_ext(half_height: f64, major: f64, slant: f64) -> f64 {
    let major = major.max(1e-3);
    let ext = (half_height * 3.0 / major).ceil() * major;
    (ext / slant.abs().max(0.25) / major).ceil() * major
}

/// The stretch `(from, to)` of the straight line `at + s * along` a picture can show. A piece of the
/// line that ends before `from` or begins after `to` lies wholly beyond one edge of the picture, so
/// leaving it out changes no pixel. Both are in clip space, before the division by `w`, where the
/// line is straight also behind the eye: a piece that passes there is judged like any other.
/// `margin` is how far a line reaches past its own middle, as a share of the picture's half width
/// and half height. Where the line only passes a corner of the picture, `from` is after `to`, and a
/// piece that spans both stays, as does any piece of a line that is not finite.
pub fn stretch_in_picture(at: [f64; 4], along: [f64; 4], margin: [f64; 2]) -> (f64, f64) {
    let (mut from, mut to) = (f64::NEG_INFINITY, f64::INFINITY);
    for axis in 0..2 {
        for side in [-1.0, 1.0] {
            // How far inside this edge the line is at 0, and how that grows along it.
            let inside = |p: [f64; 4]| p[3] * (1.0 + margin[axis]) - side * p[axis];
            let (start, slope) = (inside(at), inside(along));
            if slope > 0.0 {
                from = from.max(-start / slope);
            } else if slope < 0.0 {
                to = to.min(-start / slope);
            } else if start < 0.0 {
                // All of it is beyond this edge, which it runs along.
                from = f64::INFINITY;
            }
        }
    }
    (from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the piece between two points of a line is left out.
    fn left_out(a: [f64; 4], b: [f64; 4], margin: [f64; 2]) -> bool {
        let (from, to) = stretch_in_picture(a, std::array::from_fn(|i| b[i] - a[i]), margin);
        1.0 < from || 0.0 > to
    }

    /// A piece goes only when both its ends are past the same edge, by more than the margin.
    #[test]
    fn only_a_piece_past_one_edge_is_beyond_the_picture() {
        let at = |x: f64, y: f64| [x, y, 0.0, 1.0];
        let m = [0.01, 0.02];
        assert!(left_out(at(1.02, -5.0), at(1.5, 5.0), m), "right of the picture");
        assert!(left_out(at(1.02, -5.0), at(1.02, 5.0), m), "right of it, along its edge");
        assert!(left_out(at(-1.02, 0.0), at(-9.0, 0.0), m), "left of it");
        assert!(left_out(at(0.0, 1.03), at(0.5, 2.0), m), "above it");
        assert!(left_out(at(0.0, -1.03), at(0.5, -2.0), m), "below it");
        assert!(!left_out(at(1.005, 0.0), at(1.5, 0.0), m), "a line's width still reaches in");
        assert!(!left_out(at(1.005, -5.0), at(1.005, 5.0), m), "also along the edge");
        assert!(!left_out(at(-2.0, 0.0), at(2.0, 0.0), m), "across the picture");
        assert!(!left_out(at(-2.0, 0.0), at(0.0, 2.0), m), "past a corner: in doubt it stays");
        assert!(!left_out(at(f64::NAN, 0.0), at(2.0, 0.0), m), "in doubt it stays");
    }

    /// A piece that passes behind the eye is judged before the division: the part in front of the
    /// eye counts, not where the division would throw the end behind it.
    #[test]
    fn a_piece_that_passes_behind_the_eye_is_kept() {
        // From the middle of the picture to a point behind the eye, whose divided place (3, 0) is
        // right of the picture; and one whose both ends divide to the right of it.
        assert!(!left_out([0.0, 0.0, 0.0, 1.0], [-3.0, 0.0, 0.0, -1.0], [0.0; 2]));
        assert!(!left_out([2.0, 0.0, 0.0, 1.0], [-2.0, 0.0, 0.0, -1.0], [0.0; 2]), "it crosses the picture in front of the eye");
        // Wholly to the right on both sides of the eye.
        assert!(left_out([2.0, 0.0, 0.0, 1.0], [2.0, 0.0, 0.0, -1.0], [0.0; 2]));
    }

    /// Level 0 is the anchor; negative levels subdivide, positive levels multiply by `N`.
    #[test]
    fn levels_are_symmetric_modules_around_base_unit() {
        let ladder = GridLadder::DEFAULT;
        assert_eq!(ladder.minor_at_level(0), 1.0);
        assert!((ladder.minor_at_level(-1) - 0.1).abs() < 1e-12);
        assert!((ladder.minor_at_level(-2) - 0.01).abs() < 1e-12);
        assert!((ladder.minor_at_level(1) - 10.0).abs() < 1e-12);
        assert!((ladder.minor_at_level(2) - 100.0).abs() < 1e-12);
        assert_eq!(ladder.subdivision_factor_at(0), 10.0);
        assert_eq!(ladder.multiple_factor_at(0), 10.0);
        assert!((ladder.minor_at_level(-1) * ladder.subdivision_factor_at(-1) - ladder.minor_at_level(0)).abs() < 1e-12);
        assert!((ladder.minor_at_level(0) * ladder.multiple_factor_at(0) - ladder.minor_at_level(1)).abs() < 1e-12);
    }

    /// Major lines sit one multiple above minor at the same level.
    #[test]
    fn nested_major_lines_stay_on_minor_multiples() {
        let ladder = GridLadder::DEFAULT;
        for k in -2..5 {
            let (minor, major) = ladder.spacing_at_level(k);
            assert!((major / minor - 10.0).abs() < 1e-9);
            assert!((minor - ladder.minor_at_level(k)).abs() < 1e-12 * minor.max(1.0));
        }
    }

    /// The minor step tracks the view; major is always one multiple above minor.
    #[test]
    fn the_grid_steps_with_the_view_on_a_nested_ladder() {
        let ladder = GridLadder::DEFAULT;
        assert_eq!(ladder.grid_step(1000.0), (100.0, 1000.0));
        assert_eq!(ladder.grid_step(300.0), (10.0, 100.0));
        assert_eq!(ladder.grid_step(600.0), (10.0, 100.0));
        assert_eq!(ladder.grid_step(10.0), (1.0, 10.0));
        let (minor, major) = ladder.grid_step(0.0);
        assert!(minor > 0.0 && (major / minor - 10.0).abs() < 1e-9);
    }

    /// Minor lines fade between 2 and 4 pixels on screen.
    #[test]
    fn minor_lines_fade_by_screen_spacing() {
        let ladder = GridLadder::DEFAULT;
        let hh = 50.0;
        let h_px = 1000.0;
        let world_per_px = 2.0 * hh / h_px;
        let full = ladder.minor_screen_fade(world_per_px * 5.0, hh, h_px);
        let gone = ladder.minor_screen_fade(world_per_px * 1.0, hh, h_px);
        let mid = ladder.minor_screen_fade(world_per_px * 3.0, hh, h_px);
        assert_eq!(full, 1.0);
        assert_eq!(gone, 0.0);
        assert!(mid > 0.2 && mid < 0.8);
    }

    /// Hostile ladder inputs are clamped without panicking.
    #[test]
    fn hostile_ladder_inputs_are_sanitized() {
        let l = GridLadder::sanitized(f64::NAN, 0);
        assert_eq!(l.base_unit, 1.0);
        assert_eq!(l.uniform_factor(), 2);
        let l = GridLadder::sanitized(-1.0, 1);
        assert_eq!(l.base_unit, 1.0);
        assert_eq!(l.uniform_factor(), 2);
    }

    /// #4214: the grid's half size, the one the picture and the window share: the grid reaches as
    /// far on its plane as the view is wide, and further as the plane is seen at a slant.
    #[test]
    fn the_grid_reaches_further_as_its_plane_is_seen_at_a_slant() {
        let major = grid_step(40.0).1;
        let flat = grid_ext(40.0, major, 1.0);
        assert_eq!(flat, (40.0 * 3.0 / major).ceil() * major, "seen face on, the grid reaches as far as the view is wide");
        assert!(grid_ext(40.0, major, 0.5) > flat, "seen at a slant, the grid reaches further on its plane");
        assert!(grid_ext(40.0, major, 0.0).is_finite());
    }
}

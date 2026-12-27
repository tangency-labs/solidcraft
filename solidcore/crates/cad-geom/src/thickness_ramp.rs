//! A thickness that changes at a constant rate along a line (tangency-labs/solidcraft#34045):
//! `from_thickness` at `from`, `to_thickness` at `to`, and at any point `p` the thickness at the
//! foot of `p` on the line through them, `t(p) = t_from + g·(p − from)` with the gradient
//! `g = (t_to − t_from)·(to − from)/|to − from|²`. Past the two points it changes at the same
//! rate, so `t` is affine in space.
//!
//! A sheet thickened by it is `{ p + s·n : p on the sheet, s between 0 and t(p) }`. On a flat
//! sheet (one plane, unit normal `n`) the skin `{ p + c·t(p)·n }` (`c = 1`, or `±½` for half
//! each way) is itself a plane, [`ThicknessRamp::skin_plane`], because `t` is affine.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// A thickness `from_thickness` at `from` changing at a constant rate to `to_thickness` at `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThicknessRamp {
    from: Vec3,
    from_thickness: f64,
    /// The thickness's change per unit move, along `to − from`.
    gradient: Vec3,
}

impl ThicknessRamp {
    /// The ramp from `from_thickness` at `from` to `to_thickness` at `to`; `None` when a point or
    /// a thickness is not finite, or the two points are one (no line to change along).
    #[must_use]
    pub fn new(
        from: Vec3,
        from_thickness: f64,
        to: Vec3,
        to_thickness: f64,
    ) -> Option<ThicknessRamp> {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if !(finite(from) && finite(to) && from_thickness.is_finite() && to_thickness.is_finite()) {
            return None;
        }
        let along = to - from;
        let len2 = along.dot(along);
        if !(len2 > 0.0 && len2.is_finite()) {
            return None;
        }
        let gradient = along * ((to_thickness - from_thickness) / len2);
        finite(gradient).then_some(ThicknessRamp {
            from,
            from_thickness,
            gradient,
        })
    }

    /// The point the thickness is given at first.
    #[must_use]
    pub fn from(&self) -> Vec3 {
        self.from
    }

    /// The thickness at `p`.
    #[must_use]
    pub fn at(&self, p: Vec3) -> f64 {
        self.from_thickness + self.gradient.dot(p - self.from)
    }

    /// The unit direction the thickness grows along and how much it grows per unit length along
    /// it; `None` when it is the same everywhere (equal thicknesses).
    #[must_use]
    pub fn slope(&self) -> Option<(Vec3, f64)> {
        // Not `normalized`, whose floor is for lengths in mm: a rate of 5e-10 per mm is 1e-6 over 2 m.
        let rate = self.gradient.dot(self.gradient).sqrt();
        (rate > 0.0).then(|| (self.gradient * (1.0 / rate), rate))
    }

    /// The thickness's least and greatest values over a set that reaches `[low, high]` along
    /// [`ThicknessRamp::slope`]'s direction, measured from [`ThicknessRamp::from`]: the
    /// thickness there is `t_from + rate·level`, which grows with the level. Equal thicknesses
    /// give `[t_from, t_from]` whatever the reach.
    #[must_use]
    pub fn range(&self, reach: [f64; 2]) -> [f64; 2] {
        match self.slope() {
            Some((_, rate)) => [
                self.from_thickness + rate * reach[0],
                self.from_thickness + rate * reach[1],
            ],
            None => [self.from_thickness, self.from_thickness],
        }
    }

    /// The ramp that is this one at every point of the plane through `origin` with unit normal
    /// `normal`, and the same all along that normal: its gradient is the part of this one's in the
    /// plane, and it is given at the foot of [`ThicknessRamp::from`] on the plane. Its slope lies in
    /// the plane, so what a flat sheet's thickness runs over is read there, however steep this ramp
    /// is across it: 1 at the origin to 1e13 at (−1e-12, 0, 10) is 1 − x/10 on XY.
    #[must_use]
    pub fn over_plane(&self, origin: Vec3, normal: Vec3) -> ThicknessRamp {
        let from = self.from - normal * (self.from - origin).dot(normal);
        ThicknessRamp {
            from,
            from_thickness: self.at(from),
            gradient: self.gradient - normal * self.gradient.dot(normal),
        }
    }

    /// The skin over a flat sheet: the sheet's plane through `origin` with unit normal `normal`,
    /// each of its points `p` moved to `p + c·t(p)·normal`. Those points are a plane: writing
    /// `g = g_n·normal + g_P` (`g_P` in the sheet's plane), `t(p) = t(origin) + g_P·(p − origin)`
    /// for `p` in the plane, and a point `q = p + s·normal` is on the skin exactly when
    /// `(q − origin)·(normal − c·g_P) = c·t(origin)`. So the skin is the plane through
    /// `origin + c·t(origin)·normal` with normal `normal − c·g_P` (not of unit length; never zero,
    /// since its part along `normal` is 1). Returns that point and that normal.
    #[must_use]
    pub fn skin_plane(&self, origin: Vec3, normal: Vec3, c: f64) -> (Vec3, Vec3) {
        let in_plane = self.gradient - normal * self.gradient.dot(normal);
        (
            origin + normal * (c * self.at(origin)),
            normal - in_plane * c,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// 1 at the origin to 1e13 at (−1e-12, 0, 10): the gradient is (−1e-12, 0, 10)·1e13/100 =
    /// (−0.1, 0, 1e12), so on XY it is 1 − x/10, 1 to −1 over 0 to 20. On the plane z = 2 with the
    /// line from (0, 0, 2) the same. A ramp in the plane is itself there.
    #[test]
    fn a_ramp_over_a_plane_keeps_its_part_along_it() {
        let up = v(0.0, 0.0, 1.0);
        for z in [0.0, 2.0] {
            let steep =
                ThicknessRamp::new(v(0.0, 0.0, z), 1.0, v(-1e-12, 0.0, z + 10.0), 1e13).unwrap();
            let on = steep.over_plane(v(5.0, 5.0, z), up);
            let (dir, rate) = on.slope().unwrap();
            assert!(
                (dir + v(1.0, 0.0, 0.0)).len() < 1e-15 && (rate - 0.1).abs() < 1e-12,
                "{dir} {rate}"
            );
            assert!((on.at(v(20.0, 7.0, z)) + 1.0).abs() < 1e-11);
        }
        let along = ThicknessRamp::new(v(0.0, 0.0, 0.0), 1.0, v(20.0, 0.0, 0.0), 3.0).unwrap();
        assert_eq!(along.over_plane(v(5.0, 5.0, 0.0), up), along);
    }

    /// The issue's ramp: 1 at x = 0 rising to 3 at x = 20 grows by 2/20 = 0.1 per unit along +X,
    /// so it is 2 at x = 10, 5 at x = 40 and 1 at (0, 7, −3) (square to the line).
    #[test]
    fn a_ramp_changes_at_a_constant_rate_along_its_line() {
        let r = ThicknessRamp::new(v(0.0, 0.0, 0.0), 1.0, v(20.0, 0.0, 0.0), 3.0).unwrap();
        assert_eq!(r.at(v(10.0, 0.0, 0.0)), 2.0);
        assert_eq!(r.at(v(40.0, 0.0, 0.0)), 5.0);
        assert_eq!(r.at(v(0.0, 7.0, -3.0)), 1.0);
        let (dir, rate) = r.slope().unwrap();
        assert!(
            (dir - v(1.0, 0.0, 0.0)).len() < 1e-15 && (rate - 0.1).abs() < 1e-15,
            "{dir} {rate}"
        );
        // A sheet reaching 0..20 along +X from `from`: 1..3.
        let [low, high] = r.range([0.0, 20.0]);
        assert!(
            (low - 1.0).abs() < 1e-14 && (high - 3.0).abs() < 1e-14,
            "{low} {high}"
        );
    }

    /// One point twice, or a point not finite, gives no ramp; equal thicknesses a flat one.
    #[test]
    fn a_ramp_needs_two_points_and_finite_values() {
        assert_eq!(
            ThicknessRamp::new(v(1.0, 2.0, 3.0), 1.0, v(1.0, 2.0, 3.0), 3.0),
            None
        );
        assert_eq!(
            ThicknessRamp::new(v(f64::NAN, 0.0, 0.0), 1.0, v(1.0, 0.0, 0.0), 3.0),
            None
        );
        assert_eq!(
            ThicknessRamp::new(v(0.0, 0.0, 0.0), 1.0, v(1.0, 0.0, 0.0), f64::INFINITY),
            None
        );
        let flat = ThicknessRamp::new(v(0.0, 0.0, 0.0), 2.0, v(5.0, 0.0, 0.0), 2.0).unwrap();
        assert_eq!(flat.slope(), None);
        assert_eq!(flat.range([-4.0, 9.0]), [2.0, 2.0]);
    }

    /// A slight ramp over a long sheet still varies: 1 at x = 0 to 1.000001 at x = 2000 grows by
    /// 1e-6/2000 = 5e-10 per unit, below the floor a length is normalized with, and runs 1 to
    /// 1.000001 over the sheet.
    #[test]
    fn a_slight_ramp_over_a_long_sheet_keeps_its_slope() {
        let r = ThicknessRamp::new(v(0.0, 0.0, 0.0), 1.0, v(2000.0, 0.0, 0.0), 1.000001).unwrap();
        let (dir, rate) = r.slope().unwrap();
        assert!(
            (dir - v(1.0, 0.0, 0.0)).len() < 1e-15 && (rate - 5e-10).abs() < 1e-18,
            "{dir} {rate}"
        );
        let [low, high] = r.range([0.0, 2000.0]);
        assert!(
            (low - 1.0).abs() < 1e-15 && (high - 1.000001).abs() < 1e-15,
            "{low} {high}"
        );
    }

    /// The issue's ramp over the sheet on XY (normal +Z): the skin `p + t(p)·Z` is the plane
    /// through (0, 0, 1) with normal (−0.1, 0, 1); (20, 0, 3) and (20, 20, 3) lie on it
    /// ((20, 0, 2)·(−0.1, 0, 1) = 0). Half each way (c = ½): through (0, 0, 0.5), normal
    /// (−0.05, 0, 1), and (20, 0, 1.5) on it.
    #[test]
    fn the_skin_over_a_flat_sheet_is_a_plane() {
        let r = ThicknessRamp::new(v(0.0, 0.0, 0.0), 1.0, v(20.0, 0.0, 0.0), 3.0).unwrap();
        let (o, m) = r.skin_plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0);
        assert_eq!((o, m), (v(0.0, 0.0, 1.0), v(-0.1, 0.0, 1.0)));
        for q in [v(20.0, 0.0, 3.0), v(20.0, 20.0, 3.0), v(10.0, 5.0, 2.0)] {
            assert!((q - o).dot(m).abs() < 1e-15, "{q}");
        }
        let (o, m) = r.skin_plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 0.5);
        assert_eq!((o, m), (v(0.0, 0.0, 0.5), v(-0.05, 0.0, 1.0)));
        assert!((v(20.0, 0.0, 1.5) - o).dot(m).abs() < 1e-15);
    }

    /// A ramp whose line is square to the sheet changes nothing on it: from z = 0 (1) to z = 10
    /// (3) the gradient (0, 0, 0.2) has no part in XY, so the skin over XY is z = 1, normal +Z.
    /// A ramp at 45° between the sheet and its normal acts on the sheet by its part in the
    /// plane alone: from the origin (1) to (10, 0, 10) (3), g = (0.1, 0, 0.1), the skin over
    /// the plane z = 0 has normal (−0.1, 0, 1) and passes through (20, 0, 3) (t = 3 there).
    #[test]
    fn only_the_ramps_part_along_the_sheet_tilts_the_skin() {
        let square = ThicknessRamp::new(v(0.0, 0.0, 0.0), 1.0, v(0.0, 0.0, 10.0), 3.0).unwrap();
        assert_eq!(
            square.skin_plane(v(4.0, 4.0, 0.0), v(0.0, 0.0, 1.0), 1.0),
            (v(4.0, 4.0, 1.0), v(0.0, 0.0, 1.0))
        );
        let slant = ThicknessRamp::new(v(0.0, 0.0, 0.0), 1.0, v(10.0, 0.0, 10.0), 3.0).unwrap();
        let (o, m) = slant.skin_plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0);
        assert_eq!(m, v(-0.1, 0.0, 1.0));
        assert!((v(20.0, 0.0, 3.0) - o).dot(m).abs() < 1e-15);
    }
}

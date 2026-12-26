//! How a solid's material lies round its centre of mass: what tells solids of one volume apart,
//! and one that turned about its centre from one that did not.
//!
//! Not upstream (SolidCraft's comparison of clashes over time).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::eigen::{Eigen3, symmetric3};
use crate::rigid::Rigid3;
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

type Matrix = [[f64; 3]; 3];

/// The mean products of the offsets of a solid's material from its centre of mass, one per pair of
/// axes (mm²): its second moments by its volume.
///
/// They tell every turn but one that maps them onto themselves: any turn of a round solid about its
/// axis, half a turn, and for a solid that repeats three or more times round an axis every turn
/// about that axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread(Matrix);

/// `m` with each entry the mean of itself and its mirror, by `scale`.
fn even([a, b, c]: Matrix, scale: f64) -> Matrix {
    let mean = |x: f64, y: f64| 0.5 * (x + y) * scale;
    let (xy, xz, yz) = (mean(a[1], b[0]), mean(a[2], c[0]), mean(b[2], c[1]));
    [
        [a[0] * scale, xy, xz],
        [xy, b[1] * scale, yz],
        [xz, yz, c[2] * scale],
    ]
}

fn row(r: [f64; 3], m: &Matrix) -> [f64; 3] {
    let [x, y, z] = m.map(Vec3::from);
    (x * r[0] + y * r[1] + z * r[2]).into()
}

fn product(a: &Matrix, b: &Matrix) -> Matrix {
    a.map(|r| row(r, b))
}

/// The symmetric matrix whose square is the one `e` was made of; an eigenvalue below 0 is rounding.
fn root(e: &Eigen3) -> Matrix {
    let [r0, r1, r2] = e.values.map(|v| v.max(0.0).sqrt());
    let scaled = e.vectors.map(|[a, b, c]| Vec3::new(a * r0, b * r1, c * r2));
    let back = e.vectors.map(Vec3::from);
    scaled.map(|s| back.map(|b| s.dot(b)))
}

impl Spread {
    /// Of a solid with this volume and this inertia tensor about its centre of mass at unit
    /// density (row by row, the products negated). `None` without a volume, or for numbers that are
    /// none.
    #[must_use]
    pub fn of_inertia(volume: f64, inertia: [[f64; 3]; 3]) -> Option<Spread> {
        let [x, y, z] = inertia;
        // The tensor is ∫(r²·E - r·rᵀ), so its trace is twice ∫r².
        let half = 0.5 * (x[0] + y[1] + z[2]);
        let moments = [
            [half - x[0], -x[1], -x[2]],
            [-y[0], half - y[1], -y[2]],
            [-z[0], -z[1], half - z[2]],
        ];
        let spread = Spread(even(moments, volume.recip()));
        (volume > 0.0 && spread.size() >= 0.0 && spread.is_finite()).then_some(spread)
    }

    /// From what [`Self::lengths`] gave. `None` for numbers no solid has, or none.
    #[must_use]
    pub fn from_lengths(lengths: [f64; 6]) -> Option<Spread> {
        let [xx, yy, zz, yz, zx, xy] = lengths.map(|l| l * l.abs());
        let spread = Spread([[xx, xy, zx], [xy, yy, yz], [zx, yz, zz]]);
        (xx >= 0.0 && yy >= 0.0 && zz >= 0.0 && spread.is_finite()).then_some(spread)
    }

    /// The products for xx, yy, zz, yz, zx and xy as lengths (mm): each one's root with its sign,
    /// so none is larger than the solid.
    #[must_use]
    pub fn lengths(&self) -> [f64; 6] {
        let [x, y, z] = self.0;
        [x[0], y[1], z[2], y[2], x[2], x[1]].map(|v| v.abs().sqrt().copysign(v))
    }

    /// The same solid as seen from `frame`.
    #[must_use]
    pub fn seen_from(&self, frame: &Rigid3) -> Spread {
        let axes = [frame.x, frame.y, frame.z];
        let along = axes.map(|a| Vec3::from(row(a.into(), &self.0)));
        Spread(even(along.map(|v| axes.map(|a| v.dot(a))), 1.0))
    }

    /// The root mean square distances of the material from the three principal planes, smallest
    /// first (mm): the same wherever the solid is and however it is turned. `None` for numbers that
    /// are none.
    #[must_use]
    pub fn radii(&self) -> Option<[f64; 3]> {
        let size = self.size();
        if size == 0.0 {
            return Some([0.0; 3]);
        }
        let e = symmetric3(even(self.0, size.recip())).ok()?;
        Some(e.values.map(|v| (v.max(0.0) * size).sqrt()))
    }

    /// The least root mean square way that takes material spread as this to one spread as `other`
    /// round the same centre (mm; Gelbrich's bound). It is the way itself for two lumps on opposite
    /// sides that turn about the middle. `None` for numbers that are none.
    #[must_use]
    pub fn apart(&self, other: &Spread) -> Option<f64> {
        let size = self.size().max(other.size());
        if size == 0.0 {
            return Some(0.0);
        }
        let scaled = |s: &Spread| even(s.0, size.recip());
        let (a, b) = (scaled(self), scaled(other));
        let half = root(&symmetric3(a).ok()?);
        let shared = symmetric3(even(product(&product(&half, &b), &half), 1.0)).ok()?;
        let common: f64 = shared.values.iter().map(|v| v.max(0.0).sqrt()).sum();
        let way = (self.size() + other.size()) / size - 2.0 * common;
        Some((way.max(0.0) * size).sqrt())
    }

    /// The mean square distance from the centre of mass.
    fn size(&self) -> f64 {
        self.0[0][0] + self.0[1][1] + self.0[2][2]
    }

    fn is_finite(&self) -> bool {
        self.size().is_finite() && self.0.iter().flatten().all(|v| v.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::{cos, sin};

    /// A box of `a` x `b` x `c` with its sides along the axes.
    fn block([a, b, c]: [f64; 3]) -> Spread {
        let volume = a * b * c;
        let side = |p: f64, q: f64| volume * (p * p + q * q) / 12.0;
        Spread::of_inertia(
            volume,
            [
                [side(b, c), 0.0, 0.0],
                [0.0, side(c, a), 0.0],
                [0.0, 0.0, side(a, b)],
            ],
        )
        .unwrap()
    }

    /// The frame turned by `angle` about the axis (1, 2, 2) / 3.
    fn turned(angle: f64) -> Rigid3 {
        let axis = Vec3::new(1.0, 2.0, 2.0) / 3.0;
        let turn = |v: Vec3| {
            v * cos(angle) + axis.cross(v) * sin(angle) + axis * (axis.dot(v) * (1.0 - cos(angle)))
        };
        Rigid3::frame(Vec3::ZERO, turn(Vec3::X), turn(Vec3::Y)).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-7
    }

    /// Two plates of 24 000 mm³ are not the same shape; one plate is from wherever it is seen.
    #[test]
    fn the_radii_are_those_of_the_shape_and_not_of_its_place() {
        let plate = block([60.0, 40.0, 10.0]);
        let radii = plate.radii().unwrap();
        for (r, side) in radii.into_iter().zip([10.0, 40.0, 60.0]) {
            assert!(near(r, side / 12f64.sqrt()), "{radii:?}");
        }
        assert!(!near(
            block([80.0, 30.0, 10.0]).radii().unwrap()[2],
            radii[2]
        ));
        for angle in [0.3, 1.0, 2.5] {
            let seen = plate.seen_from(&turned(angle)).radii().unwrap();
            assert!(
                seen.iter().zip(radii).all(|(a, b)| near(*a, b)),
                "{angle}: {seen:?}"
            );
        }
    }

    #[test]
    fn the_lengths_read_back() {
        let seen = block([60.0, 40.0, 10.0]).seen_from(&turned(1.0));
        assert!(seen.lengths().iter().any(|l| *l < 0.0), "{seen:?}");
        let back = Spread::from_lengths(seen.lengths()).unwrap();
        assert!(back.apart(&seen).unwrap() < 1e-5, "{back:?} {seen:?}");
        assert!(
            back.lengths()
                .iter()
                .zip(seen.lengths())
                .all(|(a, b)| near(*a, b))
        );
    }

    /// A thin bar that turns: its material goes 2·r·sin(angle / 2), with r = length / √12.
    #[test]
    fn a_turned_bar_is_as_far_away_as_its_material_went() {
        let bar = block([50.0, 1e-3, 1e-3]);
        let about_z = |angle: f64| {
            Rigid3::frame(
                Vec3::ZERO,
                Vec3::new(cos(angle), sin(angle), 0.0),
                Vec3::new(-sin(angle), cos(angle), 0.0),
            )
            .unwrap()
        };
        for angle in [0.01, 0.5, std::f64::consts::FRAC_PI_2] {
            let way = 2.0 * 50.0 / 12f64.sqrt() * sin(angle / 2.0);
            let apart = bar.apart(&bar.seen_from(&about_z(angle))).unwrap();
            assert!((apart - way).abs() < 1e-3, "{angle}: {apart}, not {way}");
        }
        assert!(
            bar.apart(&bar.seen_from(&about_z(std::f64::consts::PI)))
                .unwrap()
                < 1e-5,
            "half a turn"
        );
    }

    /// A round solid turned about its axis is where it was; a plate that grew by 1 mm is not.
    #[test]
    fn what_turns_into_itself_is_not_apart() {
        let round = block([20.0, 20.0, 50.0]);
        let about_z = Rigid3::frame(
            Vec3::ZERO,
            Vec3::new(0.6, 0.8, 0.0),
            Vec3::new(-0.8, 0.6, 0.0),
        )
        .unwrap();
        assert!(round.apart(&round.seen_from(&about_z)).unwrap() < 1e-5);
        let grown = block([20.0, 20.0, 51.0]).apart(&round).unwrap();
        assert!(near(grown, 1.0 / 12f64.sqrt()), "{grown}");
    }

    #[test]
    fn numbers_that_are_none_give_no_spread() {
        let eye = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for volume in [0.0, -1.0, f64::NAN] {
            assert_eq!(Spread::of_inertia(volume, eye), None, "{volume}");
        }
        assert_eq!(Spread::of_inertia(1.0, [[f64::NAN; 3]; 3]), None);
        assert_eq!(Spread::from_lengths([1e300; 6]), None);
        assert_eq!(Spread::from_lengths([-3.0, 1.0, 1.0, 0.0, 0.0, 0.0]), None);
        // A point, and products larger than any solid of this size has.
        let point = Spread::from_lengths([0.0; 6]).unwrap();
        assert_eq!(
            (point.radii(), point.apart(&point)),
            (Some([0.0; 3]), Some(0.0))
        );
        let odd = Spread::from_lengths([1.0, 1.0, 1e-150, 9.0, 0.0, 1e150]).unwrap();
        assert!(
            odd.apart(&point).is_none_or(f64::is_finite)
                && odd.radii().is_none_or(|r| r.iter().all(|v| v.is_finite())),
            "{odd:?}"
        );
    }
}

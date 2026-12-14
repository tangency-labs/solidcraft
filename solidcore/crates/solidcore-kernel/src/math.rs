//! Small `f64` linear-algebra types: [`Vec3`]/[`Point3`], [`Vec2`]/[`Point2`],
//! [`Transform`], and the numeric constants of `SmMath.h`.
//!
//! Upstream: `source/SMLib/inc/SmVector3d.h`, `SmVector2d.h`, `SmCoreTypes.h`,
//! `SmMath.h`, `SmTransform.h` / `src/SmTransform.cpp`, and `smgu_4x4Mult` in
//! `src/SmGeomUtility.cpp`.
//!
//! | Rust                         | Upstream                                       |
//! |------------------------------|------------------------------------------------|
//! | [`Vec3`] / [`Point3`]        | `SmVector3d` / `SmPoint3d` (re-exported from [`crate::geom::vector3d`]) |
//! | [`Vec2`] / [`Point2`]        | `SmVector2d` / `SmPoint2d` (re-exported from [`crate::geom::vector2d`]) |
//! | [`Transform`]                | `SmTransform` (`m_adT[4][4]`)                  |
//! | [`Transform::concat`]        | `SmTransform::ConcatTransform` / `smgu_4x4Mult`|
//! | [`Transform::transform_point`]  | `SmTransform::TransformPoint`               |
//! | [`Transform::transform_vector`] | `SmTransform::TransformVector`              |
//! | [`Transform::rotation`], [`Transform::uniform_scaling`], [`Transform::reflection`] | (not upstream) |
//! | [`EFF_ZERO`] etc.            | `SM_EFF_ZERO` etc.                             |
//! | [`is_infinite_param`]        | `SM_IS_INFINITE`                               |
//! | [`max2`], [`min2`], [`max3`], [`min3`], [`max4`], [`min4`] | `smos_Max`, `smos_Min`, `smos_3Max`, `smos_3Min`, `smos_4Max`, `smos_4Min` |
//! | [`rad_to_deg`]               | `SM_RAD2DEG`                                   |
//! | [`det`]                      | the C library's `sin`, `cos`, `atan2`, `pow`, ... |
//!
//! ## Why not `glam`/`nalgebra`
//!
//! The correctness gate compares against the C++ to `1e-9` relative, and the port keeps
//! upstream operation order. Third-party vector crates may reassociate sums, use SIMD
//! lanes or fused multiply-add, and do not match upstream degenerate-case behaviour
//! (e.g. `Unitize` of a zero vector). These hand-written types spell every expression
//! in upstream order, so results are bit-identical to the C++ (built with
//! `-ffp-contract=off`).

/// The transcendental functions, called through one module: cad-geom's, so a kernel and an
/// application without one get the same bits.
pub use cad_geom::det;

pub use crate::geom::vector2d::{Point2, Vec2};
pub use crate::geom::vector3d::{Point3, Vec3};

/// `SM_PI` (the upstream literal rounds to exactly this `f64`).
pub const PI: f64 = core::f64::consts::PI;
/// `SM_HALFPI`.
pub const HALF_PI: f64 = core::f64::consts::FRAC_PI_2;
/// `SM_3HALFPI`.
pub const THREE_HALF_PI: f64 = 4.7123889803846897576939650749192543262957530990626;
/// `SM_2PI`.
pub const TWO_PI: f64 = core::f64::consts::TAU;
/// `SM_SQRT3`.
pub const SQRT3: f64 = 1.7320508075688772935274463415058723669428052538104;
/// `SM_EFF_ZERO`: numeric zero tolerance.
pub const EFF_ZERO: f64 = 1.0e-12;
/// `SM_EFF_ZERO_SQ`: `EFF_ZERO` squared.
pub const EFF_ZERO_SQ: f64 = cad_geom::vector::EFF_ZERO_SQ;
/// `SM_EFF_ZERO_SQRT`: square root of `EFF_ZERO`.
pub const EFF_ZERO_SQRT: f64 = 1.0e-6;
/// `SM_EFF_ZERO_PARAM`: numeric zero tolerance for knot/parameter values.
pub const EFF_ZERO_PARAM: f64 = 1.2e-8;
/// `SM_EFF_ZERO_DEG`: numeric zero tolerance for angles in degrees.
pub const EFF_ZERO_DEG: f64 = 1.0e-4;
/// `SM_EFF_ZERO_RAD`: numeric zero tolerance for angles in radians.
pub const EFF_ZERO_RAD: f64 = EFF_ZERO_DEG * PI / 180.0;
/// `SM_UNDEF_DOUBLE`: upstream's sentinel for an unset double.
pub const UNDEF_DOUBLE: f64 = 1.23456e-61;
/// `SM_BIG_DOUBLE`: a value larger than any coordinate (used for "inside out" extents).
pub const BIG_DOUBLE: f64 = 1.0e20;
/// `SM_INFINITE_PARAMETER`: the value that marks an unbounded interval end.
pub const INFINITE_PARAMETER: f64 = 1234567.0;
/// `SM_INFINITE_PARAMETER_SQRT`: unbounded marker for representations that square it.
pub const INFINITE_PARAMETER_SQRT: f64 = 1111.111;
/// `SM_BOUNDED_INFINITE_PARAM`: half size used to approximate an unbounded interval.
pub const BOUNDED_INFINITE_PARAM: f64 = 33.0;

/// `SM_IS_INFINITE(a)`: true when `a` is `±INFINITE_PARAMETER` or
/// `±INFINITE_PARAMETER_SQRT` (exact comparison, as upstream).
#[must_use]
pub fn is_infinite_param(a: f64) -> bool {
    a == INFINITE_PARAMETER
        || a == -INFINITE_PARAMETER
        || a == INFINITE_PARAMETER_SQRT
        || a == -INFINITE_PARAMETER_SQRT
}

/// `smos_Max(a, b)`: `a > b ? a : b`.
///
/// Unlike [`f64::max`], the result for a NaN operand follows the comparison
/// (`b` when either is NaN), as upstream's macro does.
#[must_use]
pub fn max2(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min(a, b)`: `a < b ? a : b` (NaN handling as [`max2`]).
#[must_use]
pub fn min2(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `smos_3Max(a, b, c)`, with upstream's comparison order.
#[must_use]
pub fn max3(a: f64, b: f64, c: f64) -> f64 {
    if a > b {
        if a > c {
            a
        } else {
            c
        }
    } else if b > c {
        b
    } else {
        c
    }
}

/// `smos_3Min(a, b, c)`, with upstream's comparison order.
#[must_use]
pub fn min3(a: f64, b: f64, c: f64) -> f64 {
    if a < b {
        if a < c {
            a
        } else {
            c
        }
    } else if b < c {
        b
    } else {
        c
    }
}

/// `smos_4Max(a, b, c, d)` = `smos_Max(smos_Max(a, b), smos_Max(c, d))`.
#[must_use]
pub fn max4(a: f64, b: f64, c: f64, d: f64) -> f64 {
    max2(max2(a, b), max2(c, d))
}

/// `smos_4Min(a, b, c, d)` = `smos_Min(smos_Min(a, b), smos_Min(c, d))`.
#[must_use]
pub fn min4(a: f64, b: f64, c: f64, d: f64) -> f64 {
    min2(min2(a, b), min2(c, d))
}

/// `x` held to `[lo, hi]`, as `f64::clamp` holds it (a NaN stays one), without its panic when
/// `lo > hi`: then `lo` wins below it and `hi` above it.
#[must_use]
pub fn clamp_to(x: f64, lo: f64, hi: f64) -> f64 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

/// The Cartesian point of the homogeneous point `h` = `[x w, y w, z w, w]`, where its weight is
/// usable.
#[must_use]
pub fn project_homogeneous(h: &[f64; 4]) -> Option<Vec3> {
    let p = Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    (h[3].abs() > f64::MIN_POSITIVE && p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
        .then_some(p)
}

/// `SM_RAD2DEG(a)` = `a * (180.0 / SM_PI)`: radians to degrees.
#[must_use]
pub fn rad_to_deg(a: f64) -> f64 {
    a * (180.0 / PI)
}

/// The determinant of the 3×3 matrix of the first three entries of `m`'s rows, expanded
/// along the first row.
#[must_use]
pub(crate) fn det3(m: &[[f64; 4]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// The axis and radians of a turn followed by a turn about a fixed world axis.
/// Collinear turns retain the first axis and the full signed angle (including winding).
pub fn compose_turn(first: Vec3, radians: f64, world: Vec3, turn: f64) -> Option<(Vec3, f64)> {
    if !radians.is_finite() || !turn.is_finite() {
        return None;
    }
    let (_, a) = first.length_and_unit()?;
    let (_, b) = world.length_and_unit()?;
    if a == b || a == -b {
        let sum = radians + if a == b { turn } else { -turn };
        return sum.is_finite().then_some((a, sum));
    }
    if radians == 0.0 {
        return Some((b, turn));
    }
    // Quaternion product: the new world turn acts last, hence multiplies on the left.
    let (s, c) = det::sin_cos(radians * 0.5);
    let (t, d) = det::sin_cos(turn * 0.5);
    let (u, v) = (a * s, b * t);
    let vector = u * d + v * c + v.cross(u);
    Some(match vector.length_and_unit() {
        Some((len, axis)) => (axis, 2.0 * det::atan2(len, c * d - v.dot(u))),
        None => (b, 0.0),
    })
}

/// An affine 3D transform stored as upstream's row-vector 4×4 matrix
/// (`SmTransform::m_adT`): `out = [p.x p.y p.z 1] * m`.
///
/// Rows 0..3 are the images of the X, Y, Z axes; row 3 is the translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// The 4×4 matrix, `m[row][col]`.
    pub m: [[f64; 4]; 4],
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    /// Signed volume scale of the linear part. A reflection reverses its sign.
    #[must_use]
    pub fn linear_determinant(&self) -> f64 {
        cad_geom::affine::linear_determinant(&self.m)
    }

    /// The identity transform.
    pub const IDENTITY: Self = Self {
        m: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    /// A pure translation by `d`.
    #[must_use]
    pub const fn translation(d: Vec3) -> Self {
        let mut t = Self::IDENTITY;
        t.m[3] = [d.x, d.y, d.z, 1.0];
        t
    }

    /// The translation that brings `from` to `to`, if the displacement is finite.
    ///
    /// # Errors
    /// Returns an invalid-input error if the displacement has a non-finite component.
    pub fn translation_between(from: Point3, to: Point3) -> Result<Self, crate::SolidError> {
        cad_geom::affine::translation_between(from.to_array(), to.to_array())
            .map(|m| Self { m })
            .map_err(|_| {
                crate::SolidError::invalid_input(
                    "math::Transform::translation_between",
                    "non-finite displacement",
                )
            })
    }

    /// Builds a transform from the images of the axes and the origin
    /// (`SetToXAxis`/`SetToYAxis`/`SetToZAxis`/`SetToDisp`).
    #[must_use]
    pub const fn from_axes(x: Vec3, y: Vec3, z: Vec3, origin: Point3) -> Self {
        Self {
            m: [
                [x.x, x.y, x.z, 0.0],
                [y.x, y.y, y.z, 0.0],
                [z.x, z.y, z.z, 0.0],
                [origin.x, origin.y, origin.z, 1.0],
            ],
        }
    }

    /// Image of the X axis (`GetToXAxis`).
    #[must_use]
    pub const fn x_axis(&self) -> Vec3 {
        Vec3::new(self.m[0][0], self.m[0][1], self.m[0][2])
    }

    /// Image of the Y axis (`GetToYAxis`).
    #[must_use]
    pub const fn y_axis(&self) -> Vec3 {
        Vec3::new(self.m[1][0], self.m[1][1], self.m[1][2])
    }

    /// Image of the Z axis (`GetToZAxis`).
    #[must_use]
    pub const fn z_axis(&self) -> Vec3 {
        Vec3::new(self.m[2][0], self.m[2][1], self.m[2][2])
    }

    /// Translation part (`GetToDisp` / `GetToOrigin`).
    #[must_use]
    pub const fn translation_part(&self) -> Vec3 {
        Vec3::new(self.m[3][0], self.m[3][1], self.m[3][2])
    }

    /// `self * next`: apply `self`, then `next` (`ConcatTransform`, `smgu_4x4Mult`,
    /// same summation order).
    #[must_use]
    pub fn concat(&self, next: &Self) -> Self {
        Self {
            m: cad_geom::affine::concat(&self.m, &next.m),
        }
    }

    /// Maps a point (`SmTransform::TransformPoint`).
    #[must_use]
    pub fn transform_point(&self, p: Point3) -> Point3 {
        let [x, y, z] = cad_geom::affine::apply_point(&self.m, p.to_array());
        Vec3::new(x, y, z)
    }

    /// Maps a list of point coordinates in place, preserving their order.
    /// Each point uses [`Self::transform_point`]'s row-vector convention and rounding.
    pub fn transform_points(&self, points: &mut [[f64; 3]]) {
        for point in points {
            let [x, y, z] = *point;
            let image = self.transform_point(Point3::new(x, y, z));
            *point = [image.x, image.y, image.z];
        }
    }

    /// The axis-aligned box around the eight corners of the box `lo`..`hi` mapped by
    /// [`Self::transform_point`]: it holds the exact image of every point of the box, and for
    /// a map that turns it is larger than the image itself. An empty box (`lo` above `hi` on
    /// any axis) maps to itself.
    ///
    /// Rounding: each mapped coordinate `t + x a + y b + z c` is four terms summed in order,
    /// within `gamma_4` of the sum of their sizes; the sizes' sum is itself rounded, so each
    /// side moves out by `gamma_5` of it, plus the smallest normal number for products that
    /// underflow, and then by one more double for the subtraction or addition.
    #[must_use]
    pub fn transformed_box(&self, lo: Point3, hi: Point3) -> (Point3, Point3) {
        use crate::geom::certified::{next_down, next_up};
        use crate::nurbs::math::gamma;
        if lo.x > hi.x || lo.y > hi.y || lo.z > hi.z {
            return (lo, hi);
        }
        let (tx, ty, tz, td) = (
            self.x_axis(),
            self.y_axis(),
            self.z_axis(),
            self.translation_part(),
        );
        let g = gamma(5);
        let mut min = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut max = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for i in 0..8 {
            let corner = Point3::new(
                if i & 1 == 0 { lo.x } else { hi.x },
                if i & 2 == 0 { lo.y } else { hi.y },
                if i & 4 == 0 { lo.z } else { hi.z },
            );
            let p = self.transform_point(corner);
            let size = |t: f64, a: f64, b: f64, c: f64| {
                g * (t.abs() + (corner.x * a).abs() + (corner.y * b).abs() + (corner.z * c).abs())
                    + f64::MIN_POSITIVE
            };
            let e = Vec3::new(
                size(td.x, tx.x, ty.x, tz.x),
                size(td.y, tx.y, ty.y, tz.y),
                size(td.z, tx.z, ty.z, tz.z),
            );
            min = Vec3::new(
                min.x.min(next_down(p.x - e.x)),
                min.y.min(next_down(p.y - e.y)),
                min.z.min(next_down(p.z - e.z)),
            );
            max = Vec3::new(
                max.x.max(next_up(p.x + e.x)),
                max.y.max(next_up(p.y + e.y)),
                max.z.max(next_up(p.z + e.z)),
            );
        }
        (min, max)
    }

    /// The rigid placement `p` as a transform: its axes' images and its origin (the
    /// z axis as the placement derives it).
    #[must_use]
    pub fn of_placement(p: &crate::geom::axis2_placement::Axis2Placement) -> Self {
        Self::from_axes(p.x_axis(), p.y_axis(), p.z_axis(), p.origin())
    }

    /// The lengths of the linear part's rows (the images of the axes), each within
    /// `gamma_4` of exact, relatively.
    #[must_use]
    pub fn row_lengths(&self) -> [f64; 3] {
        let len = |c: &[f64; 4]| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        [len(&self.m[0]), len(&self.m[1]), len(&self.m[2])]
    }

    /// Whether the transform is a regular affine map, proved: every entry finite, the
    /// last column `(0, 0, 0, 1)`, and its linear part's conditioning, the ratio of its
    /// smallest scale to its largest (singular values `s_min / s_max`), above `ratio`.
    /// `ratio` of 0 asks only for a non-zero determinant; a uniform scale of any size has
    /// conditioning 1, a map that flattens one direction against the others (a scale of
    /// `(1e-300, 1, 1)`) conditioning that small.
    ///
    /// The conditioning is bounded below without a solve. With `r_i` the rows (the images
    /// of the axes), `F = sum |r_i|^2` and `C = sum_{i<j} |r_i|^2 |r_j|^2`:
    /// `s_max <= |A|_F = sqrt F`, and `s_max s_mid` is the largest singular value of the
    /// cofactor matrix, whose rows are the cross products `r_i x r_j` with
    /// `|r_i x r_j| <= |r_i| |r_j|`, so `s_max s_mid <= sqrt C`. Then
    /// `s_min = |det| / (s_max s_mid) >= |det| / sqrt C`, and
    /// `s_min / s_max >= |det| / sqrt(F C)`: the map is proved regular when `|det|` is
    /// proved above `ratio sqrt(F C)`. (The bound is within a factor 3 of the conditioning
    /// for a rigid motion; a stretch `(2, 3, 4)`, of conditioning 0.5, proves 0.28.)
    ///
    /// Rounding: the linear part is first scaled by one power of two, so its largest entry
    /// is in `[1, 2)` (exact, the ratio unchanged; a subnormal largest entry in two exact
    /// steps). The determinant's six products round within `gamma_5` of the sum of their
    /// sizes; `F` and `C` are sums of non-negative terms within `gamma_9` each, the root
    /// and the product with `ratio` two more roundings (`gamma_15` in all). Entries far
    /// below the largest underflow:
    /// - a scaled entry below `1e-100` (judged from the source entry, so an entry flushed
    ///   to 0 by the scaling, in a row spanning more than `2^1074`, is counted too) moves
    ///   each product of the determinant by a few subnormal units at most, which an absolute
    ///   term of 256 of them covers (the cofactors are at most 8, an entry moves by half a
    ///   unit);
    /// - a 2x2 minor that cancels to a subnormal, times an entry of at least `1e-100`, rounds
    ///   by at most half a subnormal unit, far inside `gamma_5 size` (that term of `size` is at
    ///   least `1e-300`);
    /// - `size` is itself computed: the exact one is within `(1 - u)^-5` of it, and the bound's
    ///   own sum rounds, which `gamma_5 size (1 + gamma_8)` covers;
    /// - squares below the smallest normal double move `F` and `C` by under `1e-320`
    ///   absolutely, so `sqrt(F C)` by under `1e-159` (`F` is at most 12), which the
    ///   absolute term `ratio * 1e-150` covers.
    ///
    /// Not upstream (SolidCraft's station-map check, `maps_ok`).
    #[must_use]
    pub fn is_regular(&self, ratio: f64) -> crate::geom::certified::Verdict {
        use crate::geom::certified::{gamma, Bounded, Verdict};
        let finite = self.m.iter().flatten().all(|x| x.is_finite());
        let affine = self.m[0][3] == 0.0
            && self.m[1][3] == 0.0
            && self.m[2][3] == 0.0
            && self.m[3][3] == 1.0;
        if !finite || !affine || ratio.is_nan() || ratio < 0.0 || ratio.is_infinite() {
            return Verdict::No;
        }
        let big = self
            .m
            .iter()
            .take(3)
            .flat_map(|r| r.iter().take(3))
            .fold(0.0_f64, |b, v| b.max(v.abs()));
        if big == 0.0 {
            return Verdict::No;
        }
        // One power of two for the whole linear part (exact; two steps for a subnormal
        // largest entry, whose inverse power alone would overflow).
        let pre = if big < f64::MIN_POSITIVE {
            det::powi(2.0_f64, 600)
        } else {
            1.0
        };
        #[allow(clippy::cast_possible_truncation)] // an exponent of a finite double
        let scale = det::powi(2.0_f64, -(det::log2(big * pre).floor() as i32));
        let mut m = [[0.0_f64; 3]; 3];
        let mut tiny_entry = false;
        for (row, src) in m.iter_mut().zip(&self.m) {
            for (r, &v) in row.iter_mut().zip(src) {
                *r = (v * pre) * scale;
                // from the source entry: one the scaling flushes to 0 counts too
                tiny_entry |= v != 0.0 && (v * pre).abs() < 1e-100 / scale;
            }
        }
        let det = m[0][0] * (m[1][1] * m[2][2] - m[2][1] * m[1][2])
            - m[1][0] * (m[0][1] * m[2][2] - m[2][1] * m[0][2])
            + m[2][0] * (m[0][1] * m[1][2] - m[1][1] * m[0][2]);
        let size = m[0][0].abs() * ((m[1][1] * m[2][2]).abs() + (m[2][1] * m[1][2]).abs())
            + m[1][0].abs() * ((m[0][1] * m[2][2]).abs() + (m[2][1] * m[0][2]).abs())
            + m[2][0].abs() * ((m[0][1] * m[1][2]).abs() + (m[1][1] * m[0][2]).abs());
        let q = |c: &[f64; 3]| c[0] * c[0] + c[1] * c[1] + c[2] * c[2];
        let (q0, q1, q2) = (q(&m[0]), q(&m[1]), q(&m[2]));
        let f = q0 + q1 + q2;
        let c = q0 * q1 + q0 * q2 + q1 * q2;
        let floor = ratio * (f * c).sqrt();
        let value = det.abs() - floor;
        let tiny = if tiny_entry {
            256.0 * f64::from_bits(1)
        } else {
            0.0
        };
        let lower = Bounded {
            value,
            bound: gamma(5) * size * (1.0 + gamma(8))
                + gamma(15) * floor
                + ratio * 1e-150
                + gamma(1) * value.abs()
                + tiny,
        }
        .above(0.0);
        if lower == Verdict::Yes {
            return Verdict::Yes;
        }
        // Proved not regular: every product of the determinant exactly 0 (no entry
        // underflowed), or the conditioning's upper bound `|r_min| / |r_max|` (each row is
        // the image of a unit vector, between `s_min` and `s_max` long) at most `ratio`,
        // the squares' rounding and underflow counted against it.
        let (q_min, q_max) = (q0.min(q1).min(q2), q0.max(q1).max(q2));
        let flat = size == 0.0 && !tiny_entry;
        let thin =
            ratio * ratio * q_max * (1.0 - gamma(8)) - 1e-320 > q_min * (1.0 + gamma(4)) + 1e-320;
        if flat || thin {
            Verdict::No
        } else {
            Verdict::Undecided
        }
    }

    /// Whether this finite affine map is a rotation or reflection and a translation.
    /// Axis lengths and mutual dot products use `axis_tol`; the homogeneous entries use
    /// `affine_tol`. Both tolerances must be finite and positive.
    #[must_use]
    pub fn is_rigid(&self, axis_tol: f64, affine_tol: f64) -> bool {
        let [x, y, z, t] = &self.m;
        let (a, b, c) = (self.x_axis(), self.y_axis(), self.z_axis());
        axis_tol.is_finite()
            && axis_tol > 0.0
            && affine_tol.is_finite()
            && affine_tol > 0.0
            && self.m.iter().flatten().all(|v| v.is_finite())
            && [x, y, z].iter().all(|r| r[3].abs() < affine_tol)
            && (t[3] - 1.0).abs() < affine_tol
            && [a, b, c]
                .iter()
                .all(|v| (v.length() - 1.0).abs() < axis_tol)
            && a.dot(b).abs() < axis_tol
            && b.dot(c).abs() < axis_tol
            && c.dot(a).abs() < axis_tol
    }

    /// The orientation-preserving 2D map induced on an orthonormal plane frame.
    /// Translation normal to the plane is discarded, as for an orthogonal projection.
    /// Returns none for an identity within `identity_tol`, a changed normal, or a 2D
    /// determinant differing from one by at least `tol`. The caller establishes rigidity.
    #[must_use]
    pub fn plane_motion(
        &self,
        origin: Point3,
        x: Vec3,
        y: Vec3,
        tol: f64,
        identity_tol: f64,
    ) -> Option<([[f64; 2]; 2], Vec2)> {
        if !(tol.is_finite()
            && tol > 0.0
            && identity_tol.is_finite()
            && identity_tol > 0.0
            && finite3(origin)
            && finite3(x)
            && finite3(y)
            && self.m.iter().flatten().all(|v| v.is_finite()))
            || self
                .m
                .iter()
                .flatten()
                .zip(Self::IDENTITY.m.iter().flatten())
                .all(|(a, b)| (a - b).abs() < identity_tol)
        {
            return None;
        }
        let n = x.cross(y);
        if (self.transform_vector(n) - n).length() > tol {
            return None;
        }
        let (rx, ry) = (self.transform_vector(x), self.transform_vector(y));
        let shift = self.transform_point(origin) - origin;
        let a = [[rx.dot(x), ry.dot(x)], [rx.dot(y), ry.dot(y)]];
        let det = a[0][0] * a[1][1] - a[0][1] * a[1][0];
        let b = Vec2::new(shift.dot(x), shift.dot(y));
        ((det - 1.0).abs() < tol && b.x.is_finite() && b.y.is_finite()).then_some((a, b))
    }

    /// The unit, orthogonal frame axes nearest to `x` and `y`: `x` normalized, and `y` made
    /// perpendicular to it and normalized (the kernel picks a perpendicular when `y` is parallel to
    /// `x` or has no length). Restores a frame carried through a rigid motion to exactly unit and
    /// orthogonal axes.
    ///
    /// # Errors
    /// Non-finite coordinates or an `x` of no length.
    pub fn orthonormal_frame(x: Vec3, y: Vec3) -> crate::error::Result<[Vec3; 2]> {
        let [x, y, _] = x.make_unit_ortho_vectors(Some(y))?;
        Ok([x, y])
    }

    /// Not upstream: plane axes `x` and `y` with each coordinate smaller than `noise` dropped,
    /// each made unit again. A flat face's plane read back from a body comes tilted by rounding
    /// (about 2e-15); a cut by that plane meets the face only nearly, where the same plane with
    /// the rounding dropped meets it exactly. Axes with nothing to drop come back unit and
    /// otherwise unchanged. `None` when a coordinate or `noise` is not finite, `noise` is
    /// negative, an axis has no length once cleaned, or the cleaned axes are parallel: the
    /// caller then keeps the axes it has.
    #[must_use]
    pub fn axis_squared_frame(x: Vec3, y: Vec3, noise: f64) -> Option<[Vec3; 2]> {
        let [x, y] = cad_geom::affine::axis_squared_axes(x.to_array(), y.to_array(), noise)?;
        Some([Vec3::from_array(x), Vec3::from_array(y)])
    }

    /// Not upstream: the axes `x` and `y` of a frame whose normal runs along `d`: `x` is the unit
    /// cross product of `v`'s part square to `d` with `d`, and `y = d × x`; so `x`, `y` and `d` are
    /// unit and square to each other within a few ulps for any `v` taken, `x × y` runs along `d`,
    /// and `y` runs along `v`'s part square to `d`. `d` and `v` are made unit first, at any finite
    /// length (nothing is squared before it is scaled). `None` when a coordinate is not finite, `d`
    /// or `v` has no length, or `v`'s part square to `d` is no longer than its own rounding
    /// ([`FRAME_LEAN`]): `y` would then follow the rounding, not `v`. Otherwise `y`'s direction is
    /// off `v`'s part square to `d` by about `4ε / sin`, `sin` the sine of the angle between `v`
    /// and `d`; a caller that needs it closer compares that sine itself.
    #[must_use]
    pub fn frame_axes(d: Vec3, v: Vec3) -> Option<[Vec3; 2]> {
        let [x, y] = cad_geom::affine::frame_axes(d.to_array(), v.to_array())?;
        Some([Vec3::from_array(x), Vec3::from_array(y)])
    }

    /// Carry a plane's axes by a rigid motion, preserving its UV scales and orthogonality.
    /// Source axes square to the same dot-product rounding as the plane constructor are
    /// reconstructed as an orthogonal pair after the move. Genuinely skew axes keep their
    /// parametrisation and are mapped directly. Call this only for a rigid motion.
    ///
    /// This prevents the rounding of successive rotations from accumulating into a skew
    /// plane. It does not widen the plane constructor's rounding bound.
    ///
    /// # Errors
    /// Non-finite coordinates, axes of no length, or a degenerate mapped pair.
    pub fn rigid_plane_axes(&self, u: Vec3, v: Vec3) -> crate::error::Result<[Vec3; 2]> {
        use crate::error::SolidError;
        use crate::nurbs::math::gamma;
        let (a, b) = (u.length(), v.length());
        if !(finite3(u)
            && finite3(v)
            && a > 0.0
            && b > 0.0
            && (a * b).is_finite()
            && self.m.iter().flatten().all(|x| x.is_finite()))
        {
            return Err(SolidError::invalid_input(
                OP_MAPS,
                "invalid plane axes or motion",
            ));
        }
        let (mu, mv) = (self.transform_vector(u), self.transform_vector(v));
        if !(finite3(mu) && finite3(mv)) {
            return Err(SolidError::invalid_input(
                OP_MAPS,
                "non-finite mapped plane axes",
            ));
        }
        if u.dot(v).abs() > gamma(3) * a * b {
            return Ok([mu, mv]);
        }
        let [x, y, _] = mu.make_unit_ortho_vectors(Some(mv.unitize()?))?;
        Ok([x * a, y * b])
    }

    /// Carry a plane given by three points through a rigid motion, returning its origin
    /// and axes. Keeping axes instead of reconstructing endpoints avoids cancellation when
    /// the plane's parametrisation is read back.
    ///
    /// # Errors
    /// Those of [`Self::rigid_plane_axes`], or a non-finite origin.
    pub fn rigid_plane_through(
        &self,
        origin: Point3,
        u: Point3,
        v: Point3,
    ) -> crate::error::Result<(Point3, [Vec3; 2])> {
        let axes = self.rigid_plane_axes(u - origin, v - origin)?;
        let origin = self.transform_point(origin);
        if !finite3(origin) {
            return Err(crate::error::SolidError::invalid_input(
                OP_MAPS,
                "non-finite plane origin",
            ));
        }
        Ok((origin, axes))
    }

    /// Maps a vector, ignoring translation (`SmTransform::TransformVector`).
    #[must_use]
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        let (tx, ty, tz) = (self.x_axis(), self.y_axis(), self.z_axis());
        Vec3::new(
            v.x * tx.x + v.y * ty.x + v.z * tz.x,
            v.x * tx.y + v.y * ty.y + v.z * tz.y,
            v.x * tx.z + v.y * ty.z + v.z * tz.z,
        )
    }

    /// Map a point on a line and its direction. Translation affects only the point.
    #[must_use]
    pub fn transform_line(&self, point: Point3, direction: Vec3) -> (Point3, Vec3) {
        (
            self.transform_point(point),
            self.transform_vector(direction),
        )
    }

    /// Map an undirected axis to this frame and orient its unit direction here.
    ///
    /// # Errors
    /// Refuses a non-finite point or a direction with length at most 1e-9.
    pub fn transform_canonical_axis(
        &self,
        point: Point3,
        direction: Vec3,
    ) -> crate::Result<(Point3, Vec3)> {
        let (point, direction) = self.transform_line(point, direction);
        let length = direction.length();
        if !finite3(point) || !length.is_finite() || length <= 1e-9 {
            return Err(crate::SolidError::InvalidInput {
                operation: OP_MAPS,
                reason: "the axis has no finite point and direction",
            });
        }
        Ok((point, (direction / length).canonical_axis_direction()))
    }

    /// Not upstream: how far the linear part of this map (its rows 0 to 2, no translation) takes
    /// the point `pivot` from where it was, as the move it adds to the map's turn about `pivot`:
    /// `pivot - transform_vector(pivot)`. A turn about the origin followed by this move is the
    /// same turn about `pivot`.
    #[must_use]
    pub fn pivot_displacement(&self, pivot: Vec3) -> Vec3 {
        pivot - self.transform_vector(pivot)
    }
}

/// The operation name of the refusals of the maps built from their numbers.
const OP_MAPS: &str = "math::Transform";

/// The remainder [`Transform::frame_axes`] refuses: taking the unit `v`'s part along the unit `d`
/// out leaves a remainder of length `sin` (the sine of the angle between them) but for its
/// rounding. For a `v` along `d` (or against it) the computed remainder is at most about 10 ulps:
/// `|1 - |d|²|` for `d` unit within 2 ulps (4), the three-term `v · d` (`γ₃`, 3), and the product,
/// the difference and the length (an ulp each). So a remainder no longer than 16 ulps is
/// rounding, not `v`, and gives no direction (brett19 on #22066).
pub const FRAME_LEAN: f64 = cad_geom::affine::FRAME_LEAN;

/// Whether every coordinate of `v` is finite.
fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The sine of the angle to a plane's normal below which [`plane_onto_line`] takes a line as
/// square to the plane: nearer than that, which way the plane tilts would come from rounding in
/// the line's direction.
pub const PLANE_ONTO_LINE_SQUARE_SIN: f64 = cad_geom::affine::PLANE_ONTO_LINE_SQUARE_SIN;

/// Not upstream: the plane through `origin` with the unit, square axes `x` and `y` brought onto
/// the line through `at` along the unit direction `dir`, as a plane at an angle through an axis
/// starts from its base: tilted by the least turn that makes it parallel to the line (about the
/// axis square to both its normal `x × y` and the line), then moved along its normal until it
/// holds the line. A plane that already holds the line comes back unchanged. Returns the new
/// origin and axes; `None` for a number not finite or a line within
/// [`PLANE_ONTO_LINE_SQUARE_SIN`] of the normal, which no tilt makes the plane hold.
#[must_use]
pub fn plane_onto_line(
    origin: Point3,
    x: Vec3,
    y: Vec3,
    at: Point3,
    dir: Vec3,
) -> Option<(Point3, Vec3, Vec3)> {
    let (o, x, y) = cad_geom::affine::plane_onto_line(
        origin.to_array(),
        x.to_array(),
        y.to_array(),
        at.to_array(),
        dir.to_array(),
    )?;
    Some((
        Vec3::from_array(o),
        Vec3::from_array(x),
        Vec3::from_array(y),
    ))
}

/// Not upstream: the corners of a parallelogram on a plane, such as a reference image pinned to
/// points of a sketch. Its bottom edge runs from `bl` to `br`; its top-left corner is
/// `top_left` when the shape may stretch, and otherwise lies `aspect` (height over
/// width) times the bottom edge's length from `bl`, square to the edge and on its left looking
/// down `normal` (a unit normal of the plane). Returns bottom-left, bottom-right, top-right and
/// top-left; `None` when the corners give no area: an edge not finite or shorter than a
/// nanometre, or the two edges within a microradian of one line.
#[must_use]
pub fn rect_of_aspect(
    bl: Point3,
    br: Point3,
    top_left: Option<Point3>,
    normal: Vec3,
    aspect: f64,
) -> Option<[Point3; 4]> {
    cad_geom::affine::rect_of_aspect(
        bl.to_array(),
        br.to_array(),
        top_left.map(Vec3::to_array),
        normal.to_array(),
        aspect,
    )
    .map(|c| c.map(Vec3::from_array))
}

/// Not upstream: the opposite corner of an axis-aligned rectangle, from its anchor and cursor.
/// Width and height are full side lengths, including when the anchor is the centre. A square
/// uses the larger cursor extent, or the single supplied size. Two supplied sizes take priority
/// over `square`. Cursor coordinates equal to the anchor choose the positive direction.
/// A normal rectangle may have a collapsed extent while the cursor is still being placed.
/// Returns `None` for non-finite numbers, non-positive sizes, overflow or a collapsed square.
#[must_use]
pub fn rectangle_corner(
    a: [f64; 2],
    h: [f64; 2],
    centered: bool,
    square: bool,
    width: Option<f64>,
    height: Option<f64>,
) -> Option<[f64; 2]> {
    cad_geom::planar::rectangle_corner(a, h, centered, square, width, height)
}

/// Not upstream: a three-point rectangle's base length and signed perpendicular cursor height.
/// A cursor on the base may have zero height. Callers can compare these lengths with their own
/// minimum sizes. Returns `None` for a zero base, non-finite input or overflowing arithmetic.
#[must_use]
pub fn rectangle_three_point_dimensions(
    a: [f64; 2],
    b: [f64; 2],
    h: [f64; 2],
) -> Option<(f64, f64)> {
    cad_geom::planar::rectangle_three_point_dimensions(a, b, h)
}

/// Not upstream: the rectangle on the edge from `a` to `b`, with the cursor `h` choosing its
/// perpendicular height. A square keeps the edge and uses its quarter turn as the other side;
/// otherwise the height is the cursor's orthogonal projection onto that quarter turn. The
/// cursor chooses the side of the edge; a cursor on the edge chooses its left for a square.
/// The sign of the represented edge vectors' cross product uses the kernel's exact product
/// predicate, so normalising the edge cannot flip the square at a collinear cursor. Products
/// need not fit in a double: only their sign is needed to choose the cursor's side.
/// Returns corners in order `[a, b, far_from_b, far_from_a]`, or `None` for non-finite,
/// overflowing or collapsed geometry. No unit-dependent tolerance is imposed here.
#[must_use]
pub fn rectangle_three_point(
    a: [f64; 2],
    b: [f64; 2],
    h: [f64; 2],
    square: bool,
) -> Option<[[f64; 2]; 4]> {
    cad_geom::planar::rectangle_three_point(a, b, h, square)
}

/// Not upstream: how a rectangle `aspect` (height over width) times as high as wide fits a frame
/// pinned at `bl`, `br` and `tl`: its width (the bottom edge's length), and whether `tl` lies off
/// the rectangle's own top-left corner, square to the bottom edge on the frame's plane, by more
/// than a millionth of (1 + its larger side): the frame stretches it. `None` when the frame gives
/// no area, as [`rect_of_aspect`] refuses it.
#[must_use]
pub fn fit_aspect(bl: Point3, br: Point3, tl: Point3, aspect: f64) -> Option<(f64, bool)> {
    cad_geom::affine::fit_aspect(bl.to_array(), br.to_array(), tl.to_array(), aspect)
}

/// Not upstream: a quad offset from its own plane on both sides, such as a decal drawn just off
/// the face it lies on so the face never hides it. `corners` are bottom-left, bottom-right,
/// top-right and top-left; the normal is the unit cross product of the bottom edge with the left
/// one. Returns that normal, the corners moved `lift` along it and the corners moved `lift`
/// against it; `None` for a coordinate or lift not finite, or corners whose edges give no normal.
#[must_use]
pub fn offset_quad(corners: [Point3; 4], lift: f64) -> Option<(Vec3, [Point3; 4], [Point3; 4])> {
    let (n, front, back) = cad_geom::affine::offset_quad(corners.map(Vec3::to_array), lift)?;
    Some((
        Vec3::from_array(n),
        front.map(Vec3::from_array),
        back.map(Vec3::from_array),
    ))
}

/// Not upstream: the point `s` along the edge `u` and `t` along the edge `v` of the
/// parallelogram with a corner at `corner`, `corner + s u + t v`, as a picture's texture
/// coordinates place a point on the quad it is drawn on.
#[must_use]
pub fn parallelogram_point(corner: Point3, u: Vec3, v: Vec3, s: f64, t: f64) -> Point3 {
    Vec3::from_array(cad_geom::affine::parallelogram_point(
        corner.to_array(),
        u.to_array(),
        v.to_array(),
        s,
        t,
    ))
}

/// Not upstream: the most turns [`nearest_in_plane`] takes to slide a surface's point back onto
/// the plane: one settles a flat face; the rest are for curved ones.
pub const NEAREST_IN_PLANE_TURNS: usize = 8;

/// Not upstream: the most turns [`nearest_in_plane`] takes each surface's point nearest the
/// other's before it calls their distance unsettled: two settle two flat faces whose sections
/// are parallel; the rest are for points that close in slowly and steadily (a pipe over a plate
/// closes in by R / (R + gap) a turn, a 5° vee by cos² 5° = 0.992: about 2000 turns to 1e-6).
pub const NEAREST_IN_PLANE_GAP_TURNS: u32 = 4096;

/// Not upstream: what [`nearest_in_plane`] finds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NearestInPlane {
    /// Each surface's point, within `tol` of the plane, and their distance. The points have
    /// stopped moving, or move so much less each turn that what they still have to go, at the
    /// slower of the last two turns' rates, is no more than `tol`.
    Found {
        /// Surface 0's point, then surface 1's.
        points: [Point3; 2],
        /// Their distance.
        gap: f64,
    },
    /// A surface with no nearest point, or no normal where one is needed.
    NoAnswer,
    /// A surface whose point does not come within `tol` of the plane: the surface does not reach
    /// the plane there (it lies parallel to the plane off it, or is trimmed short of it).
    OffPlane,
    /// The points not settled, and not closing in fast enough to settle within
    /// [`NEAREST_IN_PLANE_GAP_TURNS`] turns: the nearest distance is not established (the
    /// surfaces' sections may meet farther off). A distance that only shrinks slowly is not
    /// taken for settled: two sections at a shallow angle shrink it slowly.
    Unsettled,
    /// An input it cannot take: `origin` or `along` not finite, `along` zero, `tol` not finite
    /// and positive.
    Invalid,
}

/// Not upstream: the nearest points of two surfaces held to a plane, and their distance. The
/// plane runs through `origin` square to `along`, any length but zero (it is made a unit
/// direction first). Surface `k` (0 or 1) is read through `nearest(k, p)`, its point nearest `p`,
/// and `normal(k, p)`, its unit normal at its point `p`; either answers `None` where it has none.
///
/// A surface's point nearest `p` in the plane is its nearest point, slid along the surface (to
/// first order: `along` laid in the surface's tangent plane) back onto the plane until it lies
/// within `tol` of it; on a flat face that is the nearest point of the face's line in the plane.
/// A point that does not come within `tol` of the plane (a surface parallel to the plane, or
/// trimmed short of it) is [`NearestInPlane::OffPlane`], never projected onto the plane, which
/// could take it off its surface. From `origin`, each surface's point is taken so, then by turns
/// surface 1's point nearest surface 0's and 0's nearest 1's, until the points stop moving (to
/// within rounding of their coordinates), or move less each turn by a rate at which what they still have to go is no more than `tol`
/// (`moved * rate / (1 - rate)`, `rate` the slower of the last two turns' rates; the first
/// turn's move, from anywhere, gives none). A small change of their distance is not enough: at
/// a shallow angle the sections close slowly and far.
///
/// That bound holds where each turn shrinks the points' move by a rate that does not grow as they
/// close in: two lines (a constant rate, cos² of their angle), a circle and a line or two
/// circles (a rate falling to R / (R + gap)): the sections of planes, of spheres, and of
/// cylinders cut square to their axis. A section whose curvature changes along it (an ellipse
/// from a cylinder cut aslant, a spline, a blend, a corner) can speed up and then slow down
/// again; there the two rates are a check, not a proof. Points that stop closing in, or close in too slowly
/// to settle within twice the turns left of [`NEAREST_IN_PLANE_GAP_TURNS`], are
/// [`NearestInPlane::Unsettled`] at once; not settled when the turns run out is too, never the
/// last distance.
///
/// # Errors
/// The first error `nearest` or `normal` gives. Inputs it cannot take (a direction or point that
/// is not finite or a zero direction, a NaN or non-positive `tol`) are
/// [`NearestInPlane::Invalid`], read before any call.
pub fn nearest_in_plane<E>(
    origin: Point3,
    along: Vec3,
    tol: f64,
    mut nearest: impl FnMut(usize, Point3) -> Result<Option<Point3>, E>,
    mut normal: impl FnMut(usize, Point3) -> Result<Option<Vec3>, E>,
) -> Result<NearestInPlane, E> {
    let finite = origin
        .to_array()
        .into_iter()
        .chain(along.to_array())
        .all(f64::is_finite);
    if !finite || !tol.is_finite() || tol <= 0.0 {
        return Ok(NearestInPlane::Invalid);
    }
    // a unit direction: as it is when it is one already, else made one; a direction too short or
    // too long for its squared length is divided by its largest component first (divided, not
    // multiplied by its reciprocal, which overflows for a subnormal component)
    let unit = |v: Vec3| {
        v.unitize()
            .ok()
            .filter(|u| (u.length_squared() - 1.0).abs() <= 1e-9)
    };
    let big = along
        .to_array()
        .into_iter()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let scaled = || {
        if big > 0.0 {
            unit(Vec3::new(along.x / big, along.y / big, along.z / big))
        } else {
            None
        }
    };
    let Some(along) = unit(along).or_else(scaled) else {
        return Ok(NearestInPlane::Invalid);
    };
    // a surface's point in the plane, or why there is none
    let mut in_plane = |k: usize, p: Point3| -> Result<Result<Point3, NearestInPlane>, E> {
        let Some(mut foot) = nearest(k, p)? else {
            return Ok(Err(NearestInPlane::NoAnswer));
        };
        for turn in 0..=NEAREST_IN_PLANE_TURNS {
            let off = foot.distance_along(origin, along);
            if off.abs() <= tol {
                return Ok(Ok(foot));
            }
            if turn == NEAREST_IN_PLANE_TURNS {
                break;
            }
            let Some(n) = normal(k, foot)? else {
                return Ok(Err(NearestInPlane::NoAnswer));
            };
            let laid = along - n * along.dot(n);
            let rate = along.dot(laid);
            if rate <= tol {
                // the surface lies parallel to the plane here: sliding along it does not reach it
                return Ok(Err(NearestInPlane::OffPlane));
            }
            let Some(next) = nearest(k, foot - laid * (off / rate))? else {
                return Ok(Err(NearestInPlane::NoAnswer));
            };
            foot = next;
        }
        Ok(Err(NearestInPlane::OffPlane))
    };
    let mut a = match in_plane(0, origin)? {
        Ok(a) => a,
        Err(why) => return Ok(why),
    };
    let mut b = match in_plane(1, origin)? {
        Ok(b) => b,
        Err(why) => return Ok(why),
    };
    // how far the points moved the turn before, and the turn before that; none yet
    let mut moves_before: [Option<f64>; 2] = [None, None];
    for turn in 0..NEAREST_IN_PLANE_GAP_TURNS {
        let b_next = match in_plane(1, a)? {
            Ok(b) => b,
            Err(why) => return Ok(why),
        };
        let a_next = match in_plane(0, b_next)? {
            Ok(a) => a,
            Err(why) => return Ok(why),
        };
        let moved = a.distance(a_next).max(b.distance(b_next));
        (a, b) = (a_next, b_next);
        // A small change of the distance bounds nothing: at a shallow angle the sections close
        // slowly and far. The points' moves do: shrinking by `rate` a turn, they have at most
        // `moved * rate / (1 - rate)` still to go. Unmoved, they are each other's nearest (a
        // point on a face's edge too, where the line between them need not be square to it).
        let found = NearestInPlane::Found {
            points: [a, b],
            gap: a.distance(b),
        };
        // a move within rounding of the points' coordinates is none: on parts turned off the
        // axes the points shake by that much at their nearest, now further, now nearer
        let size = a
            .to_array()
            .into_iter()
            .chain(b.to_array())
            .fold(1.0_f64, |m, v| m.max(v.abs()));
        if moved <= 64.0 * f64::EPSILON * size {
            return Ok(found);
        }
        if let [Some(before), earlier] = moves_before {
            let rate = moved / before;
            // Settled by the slower of the last two rates, never by one alone: a jump onto a
            // corner of a section followed by a slow drift along it reads as a fast rate once.
            let slower = earlier.map(|earlier| rate.max(before / earlier));
            if slower.is_some_and(|r| r < 1.0 && moved * r <= tol * (1.0 - r)) {
                return Ok(found);
            }
            // Points that stop closing in, or close in too slowly to settle in twice the turns
            // left, are refused now: at a shallow angle far off, the rate is all but 1. A slow
            // but steady rate (a pipe over a plate, R / (R + gap); a narrow vee, cos² of its
            // angle) runs on.
            let left = f64::from(NEAREST_IN_PLANE_GAP_TURNS - turn);
            let needed = || det::ln(tol * (1.0 - rate) / (moved * rate)) / det::ln(rate);
            if rate >= 1.0 || needed() > 2.0 * left {
                return Ok(NearestInPlane::Unsettled);
            }
        }
        // the first turn's move starts from each surface's point nearest `origin`, anywhere:
        // no rate is read from it
        if turn > 0 {
            moves_before = [Some(moved), moves_before[0]];
        }
    }
    Ok(NearestInPlane::Unsettled)
}

/// Why [`box_extent_along`], [`axis_along_own_axes`] and [`plane_offset_square_to`] refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisRefusal {
    /// A number of the map, the axis or the box is not finite.
    NotFinite,
    /// The axis has no direction (it is zero, or too short to unitize).
    ZeroAxis,
    /// The map flattens space, so it has no inverse.
    FlatMap,
}

/// `axis` (a direction in the outer frame) as the placed body's own frame sees it, unit: the
/// linear part of the inverse of `placement` applied to it, unitized.
fn own_direction(placement: &Transform, axis: Vec3) -> Result<Vec3, AxisRefusal> {
    if !placement.m.iter().flatten().all(|v| v.is_finite()) || !finite3(axis) {
        return Err(AxisRefusal::NotFinite);
    }
    let inverse = placement.inverse().map_err(|_| AxisRefusal::FlatMap)?;
    let own = inverse
        .transform_vector(axis)
        .unitize()
        .map_err(|_| AxisRefusal::ZeroAxis)?;
    if finite3(own) {
        Ok(own)
    } else {
        Err(AxisRefusal::NotFinite)
    }
}

/// Not upstream: ray `i` (0, 1 or 2) of the three skew rays a closed shell's facing is read by
/// ([`faces_against_ray`]): its start and unit direction, aimed at the middle of the box
/// `min`..`max` from outside it (one diagonal and one beyond from the middle). The directions
/// are skew to the axes, so a ray along a box's edge or face is unlikely. `None` for `i` past 2
/// or a box not finite.
#[must_use]
pub fn skew_ray_at_box(min: Point3, max: Point3, i: usize) -> Option<(Point3, Vec3)> {
    const SKEW: [[f64; 3]; 3] = [
        [0.5773, 0.5774, 0.5776],
        [-0.6123, 0.3141, 0.7254],
        [0.2718, -0.8414, 0.4673],
    ];
    let [x, y, z] = *SKEW.get(i)?;
    if !finite3(min) || !finite3(max) {
        return None;
    }
    let dir = Vec3::new(x, y, z).unitize().ok()?;
    let middle = (min + max) * 0.5;
    let reach = (max - min).length() + 1.0;
    Some((middle - dir * reach, dir))
}

/// Not upstream: the point `t` along the ray from `origin` with unit direction `dir`.
#[must_use]
pub fn ray_point(origin: Point3, dir: Vec3, t: f64) -> Point3 {
    origin + dir * t
}

/// Not upstream: whether a face whose outward unit normal is `normal` (within `bound` of the
/// exact one) faces against the unit direction `dir` (`Some(true)`) or along it
/// (`Some(false)`), clear of grazing it by `1e-3` past the bound; `None` where it is within that
/// of grazing.
#[must_use]
pub fn faces_against_ray(normal: Vec3, bound: f64, dir: Vec3) -> Option<bool> {
    let along = normal.dot(dir);
    let clear = 1e-3 + bound;
    if along < -clear {
        Some(true)
    } else if along > clear {
        Some(false)
    } else {
        None
    }
}

/// Not upstream: how far a body's box `min`..`max` (in the body's own frame), placed in the outer
/// frame by `placement`, reaches along the outer direction `axis` (any length): the box's
/// [`crate::geom::extent3d::Extent3d::span_along`] along the unit direction that `axis` is in the
/// body's own frame, high less low. Tight when `axis` runs along one of the body's own axes
/// ([`axis_along_own_axes`]).
///
/// # Errors
/// [`AxisRefusal`]: a number not finite (also the box's, or an extent not finite), a zero
/// `axis`, or a `placement` that flattens space.
pub fn box_extent_along(
    min: Point3,
    max: Point3,
    placement: &Transform,
    axis: Vec3,
) -> Result<f64, AxisRefusal> {
    let own = own_direction(placement, axis)?;
    if !finite3(min) || !finite3(max) {
        return Err(AxisRefusal::NotFinite);
    }
    let [low, high] =
        crate::geom::extent3d::Extent3d::from_bounds(min.x, min.y, min.z, max.x, max.y, max.z)
            .span_along(Point3::ZERO, own);
    let extent = high - low;
    if extent.is_finite() {
        Ok(extent)
    } else {
        Err(AxisRefusal::NotFinite)
    }
}

/// Not upstream: whether the outer direction `axis` runs along one of the own axes of a body
/// placed by `placement` (so a box of the body is tight along it): the unit direction `axis` is
/// in the body's own frame has a component of at least `1 - 1e-9` in size.
///
/// # Errors
/// [`AxisRefusal`] for a number not finite, a zero `axis`, or a `placement` that flattens space.
pub fn axis_along_own_axes(placement: &Transform, axis: Vec3) -> Result<bool, AxisRefusal> {
    let own = own_direction(placement, axis)?;
    Ok([own.x, own.y, own.z].iter().any(|c| c.abs() >= 1.0 - 1e-9))
}

/// Not upstream: where a flat face, a plane through `origin` with normal `normal` in a body's own
/// frame, cuts the outer direction `axis` once the body is placed by `placement`, if it is square
/// to it: `Some` of the offset of the placed `origin` along the unit `axis` from the outer
/// origin when the placed normal is parallel to `axis` (the unit vectors' cross product no
/// longer than `1e-9`), `None` when it is not, or when `origin` or `normal` is not finite or the
/// placed normal has no direction.
///
/// # Errors
/// [`AxisRefusal`] for a `placement` or `axis` with a number not finite, or a zero `axis`.
pub fn plane_offset_square_to(
    placement: &Transform,
    origin: Point3,
    normal: Vec3,
    axis: Vec3,
) -> Result<Option<f64>, AxisRefusal> {
    if !placement.m.iter().flatten().all(|v| v.is_finite()) || !finite3(axis) {
        return Err(AxisRefusal::NotFinite);
    }
    let axis = axis.unitize().map_err(|_| AxisRefusal::ZeroAxis)?;
    if !finite3(origin) || !finite3(normal) {
        return Ok(None);
    }
    let Ok(placed) = placement.transform_vector(normal).unitize() else {
        return Ok(None);
    };
    if placed.cross(axis).length() > 1e-9 {
        return Ok(None);
    }
    Ok(Some(
        placement
            .transform_point(origin)
            .distance_along(Point3::ZERO, axis),
    ))
}

/// The operation name of the refusals of [`centroid_and_mean_radius`].
const OP_CENTROID: &str = "math::centroid_and_mean_radius";

/// A point set's arithmetic centroid and mean Euclidean distance from that centroid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointSetSummary {
    /// The arithmetic mean of the input points.
    pub centroid: Point2,
    /// The arithmetic mean of each point's distance from `centroid`.
    pub mean_distance: f64,
}

/// Not upstream: the arithmetic centroid and mean radial distance of a non-empty point set.
///
/// # Errors
/// [`crate::error::SolidError::InvalidInput`] for an empty set, a non-finite point, or a
/// non-finite intermediate or result.
pub fn centroid_and_mean_radius(points: &[Point2]) -> crate::error::Result<PointSetSummary> {
    use crate::error::SolidError;
    if points.is_empty() {
        return Err(SolidError::invalid_input(OP_CENTROID, "empty point set"));
    }
    if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return Err(SolidError::invalid_input(OP_CENTROID, "non-finite point"));
    }

    let (mut x, mut y) = (0.0, 0.0);
    for point in points {
        x += point.x;
        y += point.y;
        if !x.is_finite() || !y.is_finite() {
            return Err(SolidError::invalid_input(
                OP_CENTROID,
                "point centroid overflows",
            ));
        }
    }
    let count = points.len() as f64;
    let centroid = Point2::new(x / count, y / count);
    if !centroid.x.is_finite() || !centroid.y.is_finite() {
        return Err(SolidError::invalid_input(
            OP_CENTROID,
            "point centroid is not finite",
        ));
    }

    let mut total_distance = 0.0;
    for point in points {
        let distance = point.distance(centroid);
        if !distance.is_finite() {
            return Err(SolidError::invalid_input(
                OP_CENTROID,
                "point distance overflows",
            ));
        }
        total_distance += distance;
        if !total_distance.is_finite() {
            return Err(SolidError::invalid_input(
                OP_CENTROID,
                "mean point distance overflows",
            ));
        }
    }
    let mean_distance = total_distance / count;
    if !mean_distance.is_finite() {
        return Err(SolidError::invalid_input(
            OP_CENTROID,
            "mean point distance is not finite",
        ));
    }
    Ok(PointSetSummary {
        centroid,
        mean_distance,
    })
}

/// Not upstream: the rigid motions and scalings an application asks for by their numbers
/// (a turn about a line, a scale about a point, a mirror in a plane), built here so the
/// layers above the kernel only pass the numbers on. Each is in the row-vector convention
/// of [`Transform`]: rows 0 to 2 the images of x, y and z, row 3 the translation.
impl Transform {
    /// The linear map whose rows are `x`, `y` and `z`, about the point `fixed`, which it
    /// keeps: `p' = (p - fixed) A + fixed`, its translation `fixed - fixed A`.
    fn about(fixed: Point3, x: Vec3, y: Vec3, z: Vec3) -> Self {
        Self {
            m: cad_geom::affine::about(fixed.to_array(), x.to_array(), y.to_array(), z.to_array()),
        }
    }

    /// The turn by `angle` radians, right-handed about `axis`, about the line through
    /// `point` along `axis` (any length, made unit here): Rodrigues' rotation formula,
    /// `R = c I + s [k]x + (1 - c) k kᵀ` with `k` the unit axis, `c` and `s` the cosine and
    /// sine of the angle, transposed for the row-vector convention.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a point, axis or angle not finite, or an axis whose squared
    /// length is below [`EFF_ZERO_SQ`].
    pub fn rotation(point: Point3, axis: Vec3, angle: f64) -> crate::error::Result<Self> {
        use crate::error::SolidError;
        use cad_geom::affine::TurnRefused;
        cad_geom::affine::rotation(point.to_array(), axis.to_array(), angle)
            .map(|m| Self { m })
            .map_err(|refused| match refused {
                TurnRefused::NotFinite => {
                    SolidError::invalid_input(OP_MAPS, "a turn's numbers not finite")
                }
                TurnRefused::NoAxis => {
                    SolidError::invalid_input(OP_MAPS, "a turn's axis of no length")
                }
            })
    }

    /// The scale by `factor` in every direction about `centre`, which it keeps. A negative
    /// factor turns the scale through the centre as well.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a centre or factor not finite, or a factor of zero (a map with
    /// no inverse).
    pub fn uniform_scaling(centre: Point3, factor: f64) -> crate::error::Result<Self> {
        use crate::error::SolidError;
        if !(finite3(centre) && factor.is_finite()) || factor == 0.0 {
            return Err(SolidError::invalid_input(
                OP_MAPS,
                "a scale's numbers not finite, or a factor of zero",
            ));
        }
        Ok(Self::about(
            centre,
            Vec3::new(factor, 0.0, 0.0),
            Vec3::new(0.0, factor, 0.0),
            Vec3::new(0.0, 0.0, factor),
        ))
    }

    /// The mirror in the plane through `origin` square to `normal` (any length, made unit
    /// here): `p' = p - 2 ((p - origin)·n) n`, its linear part `I - 2 n nᵀ` (symmetric, so
    /// the same in either convention) and its translation `2 (origin·n) n`. For a normal
    /// along an axis every entry is exact, so the mirror twice is the identity exactly.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an origin or normal not finite, or a normal whose squared length
    /// is below [`EFF_ZERO_SQ`].
    pub fn reflection(origin: Point3, normal: Vec3) -> crate::error::Result<Self> {
        use crate::error::SolidError;
        if !(finite3(origin) && finite3(normal)) {
            return Err(SolidError::invalid_input(
                OP_MAPS,
                "a mirror's numbers not finite",
            ));
        }
        let n = normal
            .unitize()
            .map_err(|_| SolidError::invalid_input(OP_MAPS, "a mirror's normal of no length"))?;
        let row = |e: Vec3, ni: f64| e - n * (2.0 * ni);
        Ok(Self::from_axes(
            row(Vec3::X, n.x),
            row(Vec3::Y, n.y),
            row(Vec3::Z, n.z),
            n * (2.0 * origin.dot(n)),
        ))
    }

    /// The rigid map from world coordinates into the frame of the plane through `origin` with
    /// x axis along `x` and y axis on `y`'s side in the plane of the two (each any length):
    /// the unit axes `x̂`, `n = unit(x̂ × y)` and `ŷ = n × x̂` become X, Z and Y, and `origin`
    /// the origin. A point's Z after the map is its level above the plane along its normal.
    /// The linear part's columns are `x̂`, `ŷ` and `n` (the transpose of the frame's rows),
    /// its translation `-(origin·x̂, origin·ŷ, origin·n)`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an origin or axis not finite, or an `x` or `x̂ × y` whose squared
    /// length is below [`EFF_ZERO_SQ`] (an axis of no length, or axes along one line).
    pub fn into_plane_frame(origin: Point3, x: Vec3, y: Vec3) -> crate::error::Result<Self> {
        use crate::error::SolidError;
        if !(finite3(origin) && finite3(x) && finite3(y)) {
            return Err(SolidError::invalid_input(
                OP_MAPS,
                "a plane's numbers not finite",
            ));
        }
        let none =
            |_| SolidError::invalid_input(OP_MAPS, "a plane's axes of no length or along one line");
        let x = x.unitize().map_err(none)?;
        let n = x.cross(y).unitize().map_err(none)?;
        let y = n.cross(x);
        Ok(Self::from_axes(
            Vec3::new(x.x, y.x, n.x),
            Vec3::new(x.y, y.y, n.y),
            Vec3::new(x.z, y.z, n.z),
            Vec3::new(-origin.dot(x), -origin.dot(y), -origin.dot(n)),
        ))
    }

    /// The map that undoes this one: `p = (p' - t) A⁻¹`, its linear part `A⁻¹` (the adjugate
    /// over the determinant: with `a`, `b`, `c` the rows of `A`, row `i` holds the `i`-th
    /// components of `b × c`, `c × a` and `a × b`, over `a · (b × c)`) and its translation
    /// `-t A⁻¹`. A mirror in a plane through the origin square to an axis is its own inverse
    /// exactly.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a map not proved regular ([`Transform::is_regular`] at ratio 0: an
    /// entry not finite, a fourth column that is not `(0, 0, 0, 1)`, a determinant not
    /// proved apart from 0).
    pub fn inverse(&self) -> crate::error::Result<Self> {
        if !self.is_regular(0.0).is_yes() {
            return Err(crate::error::SolidError::invalid_input(
                OP_MAPS,
                "a map not proved regular has no inverse",
            ));
        }
        let (a, b, c) = (self.x_axis(), self.y_axis(), self.z_axis());
        let (bc, ca, ab) = (b.cross(c), c.cross(a), a.cross(b));
        let s = 1.0 / a.dot(bc);
        let linear = Self::from_axes(
            Vec3::new(bc.x, ca.x, ab.x) * s,
            Vec3::new(bc.y, ca.y, ab.y) * s,
            Vec3::new(bc.z, ca.z, ab.z) * s,
            Point3::ZERO,
        );
        let t = linear.transform_vector(self.translation_part());
        Ok(Self::from_axes(
            linear.x_axis(),
            linear.y_axis(),
            linear.z_axis(),
            -t,
        ))
    }
}

// ---- Not upstream: the 2D arithmetic of a sketch's arc snaps -------------------------------
//
// Plain `[f64; 2]` points and directions, for the applications' arc tools: the circle through
// three points, the arc a typed radius or sweep gives, the tangent arc, the perpendicular
// bisector. Each is written in the order the application wrote it, so a move changes no result.

/// `a - b`.
fn sub_2d([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> [f64; 2] {
    [ax - bx, ay - by]
}

/// The dot product.
fn dot_2d([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> f64 {
    ax * bx + ay * by
}

/// The length.
fn length_2d([x, y]: [f64; 2]) -> f64 {
    det::hypot(x, y)
}

/// `v` turned a quarter turn counter-clockwise.
fn left_2d([x, y]: [f64; 2]) -> [f64; 2] {
    [-y, x]
}

/// `at + along * k`.
fn along_2d([x, y]: [f64; 2], [dx, dy]: [f64; 2], k: f64) -> [f64; 2] {
    [x + dx * k, y + dy * k]
}

/// The point halfway between `a` and `b`.
fn midpoint_2d([ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> [f64; 2] {
    [(ax + bx) * 0.5, (ay + by) * 0.5]
}

/// Not upstream: `v` made unit, `None` for a vector no longer than `1e-9` or not finite.
#[must_use]
pub fn unit_2d(v: [f64; 2]) -> Option<[f64; 2]> {
    let [x, y] = v;
    let length = length_2d(v);
    (length > 1e-9 && length.is_finite()).then_some([x / length, y / length])
}

/// Not upstream: the unit direction from `from` to `to`, `None` where they coincide.
#[must_use]
pub fn unit_between_2d(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    unit_2d(sub_2d(to, from))
}

/// Not upstream: the unit direction from `from` to `to` turned a quarter turn counter-clockwise,
/// `None` where they coincide.
#[must_use]
pub fn left_normal_between_2d(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    unit_between_2d(from, to).map(left_2d)
}

/// Not upstream: the centre and radius of the circle through `from` and `other` that touches the
/// unit direction `dir` at `from`. `None` when the points are within `1e-9` or `dir` runs along the
/// chord (no such circle).
#[must_use]
pub fn tangent_arc_centre_2d(
    from: [f64; 2],
    other: [f64; 2],
    dir: [f64; 2],
) -> Option<([f64; 2], f64)> {
    let w = sub_2d(from, other);
    let length = length_2d(w);
    if length <= 1e-9 {
        return None;
    }
    // The centre lies on the normal at `from`, as far from it as it is from `other`:
    // |from + n t - other|^2 = t^2.
    let n = left_2d(dir);
    let k = dot_2d(n, w);
    if k.abs() <= 1e-9 * length {
        return None;
    }
    let t = -dot_2d(w, w) / (2.0 * k);
    Some((along_2d(from, n, t), t.abs()))
}

/// Not upstream: the point of the perpendicular bisector of the chord `start`-`end` nearest `p`
/// (the centre of the arc through both ends that has it). `None` when the ends coincide.
#[must_use]
pub fn bisector_centre_2d(start: [f64; 2], end: [f64; 2], p: [f64; 2]) -> Option<[f64; 2]> {
    let mid = midpoint_2d(start, end);
    let n = left_2d(unit_between_2d(start, end)?);
    Some(along_2d(mid, n, dot_2d(n, sub_2d(p, mid))))
}

/// Not upstream: whether the unit direction `dir` at `p` is square to the radius from `centre`
/// (within a millionth). `false` where `p` is on `centre`.
#[must_use]
pub fn is_square_to_radius_2d(centre: [f64; 2], p: [f64; 2], dir: [f64; 2]) -> bool {
    unit_between_2d(centre, p).is_some_and(|radial| dot_2d(dir, radial).abs() <= 1e-6)
}

/// Not upstream: whether `p` lies on the line through `origin` along `dir`, within `tol` of it.
/// `false` where `dir` is of no length or not finite.
#[must_use]
pub fn on_line_2d(p: [f64; 2], origin: [f64; 2], dir: [f64; 2], tol: f64) -> bool {
    unit_2d(dir).is_some_and(|u| dot_2d(left_2d(u), sub_2d(p, origin)).abs() <= tol)
}

/// Not upstream: the centre of the circle through `a`, `b` and `c`. `None` for points on one
/// line (or not finite).
#[must_use]
pub fn circumcentre_2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<[f64; 2]> {
    let [abx, aby] = sub_2d(b, a);
    let [acx, acy] = sub_2d(c, a);
    let ab2 = abx * abx + aby * aby;
    let ac2 = acx * acx + acy * acy;
    let d = 2.0 * (abx * acy - aby * acx);
    if !d.is_finite() || d.abs() < 1e-12 {
        return None;
    }
    let [ax, ay] = a;
    let centre = [
        ax + (acy * ab2 - aby * ac2) / d,
        ay + (abx * ac2 - acx * ab2) / d,
    ];
    centre.iter().all(|v| v.is_finite()).then_some(centre)
}

/// Not upstream: the circle through `s`, `e` and `t`: its centre, radius and the sweep (radians)
/// of the arc from `s` to `e` that passes through `t`. `None` for points on one line, a radius
/// under `1e-9` or coincident ends.
#[must_use]
pub fn three_point_circle_2d(
    s: [f64; 2],
    e: [f64; 2],
    t: [f64; 2],
) -> Option<([f64; 2], f64, f64)> {
    let centre = circumcentre_2d(s, t, e)?;
    let r = length_2d(sub_2d(centre, s));
    let chord = sub_2d(e, s);
    let n = left_2d(unit_2d(chord)?);
    if !r.is_finite() || r <= 1e-9 {
        return None;
    }
    let mid = midpoint_2d(s, e);
    let minor = 2.0 * det::asin((length_2d(chord) / (2.0 * r)).clamp(-1.0, 1.0));
    // The arc through `t` is the long one when `t` is on the centre's side of the chord.
    let long = dot_2d(n, sub_2d(t, mid)) * dot_2d(n, sub_2d(centre, mid)) > 0.0;
    Some((
        centre,
        r,
        if long {
            core::f64::consts::TAU - minor
        } else {
            minor
        },
    ))
}

/// Not upstream: the third point of the arc from `s` to `e` for the cursor `h` with a radius or a
/// sweep (radians; the sweep wins when both are given): on the arc of that size whose middle is
/// nearest the cursor. A radius picks among the minor and major arcs on either side of the chord;
/// a sweep takes the cursor's side. `None`: no such arc (a radius under half the chord, a sweep
/// outside `(0, 2 pi)`, neither given, or coincident ends).
#[must_use]
pub fn arc_third_point_2d(
    s: [f64; 2],
    e: [f64; 2],
    h: [f64; 2],
    radius: Option<f64>,
    sweep: Option<f64>,
) -> Option<[f64; 2]> {
    let chord = sub_2d(e, s);
    let len = length_2d(chord);
    let n = left_2d(unit_2d(chord)?);
    let mid = midpoint_2d(s, e);
    if let Some(sweep) = sweep {
        if !(sweep > 1e-9 && sweep < core::f64::consts::TAU - 1e-9) {
            return None;
        }
        let half = sweep * 0.5;
        let r = len / (2.0 * det::sin(half));
        let side = if dot_2d(n, sub_2d(h, mid)) < 0.0 {
            -1.0
        } else {
            1.0
        };
        return Some(along_2d(
            mid,
            n,
            side * r * 2.0 * det::powi(det::sin(half * 0.5), 2),
        ));
    }
    let r = radius?;
    if !r.is_finite() || r * 2.0 < len - 1e-9 {
        return None;
    }
    let k = (r * r - len * len * 0.25).max(0.0).sqrt();
    [k + r, k - r, r - k, -k - r]
        .into_iter()
        .map(|d| along_2d(mid, n, d))
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .min_by(|x, y| length_2d(sub_2d(*x, h)).total_cmp(&length_2d(sub_2d(*y, h))))
}

/// Not upstream: the distance between two points.
#[must_use]
pub fn distance_2d(a: [f64; 2], b: [f64; 2]) -> f64 {
    length_2d(sub_2d(b, a))
}

/// Not upstream: the circle the short lines `lines` (each its two ends) all lie on, as a curve
/// drawn as its chords does: its centre and radius. The circle is the one through three ends
/// far apart: the first, the end furthest from it, and the end furthest from both. `None`
/// unless there are at least three lines, every end lies on that circle within `tol` times one
/// more than the distance between the first two of those ends, and no line is longer than the
/// radius (a sixth of the circle), so that a few lines meeting at corners that lie on one
/// circle (two lines, three sides of a rectangle) are no arc; `None` too for a `tol` or an end
/// that is not finite.
#[must_use]
pub fn lines_on_circle_2d(lines: &[[[f64; 2]; 2]], tol: f64) -> Option<([f64; 2], f64)> {
    if lines.len() < 3 || !(tol.is_finite() && tol >= 0.0) {
        return None;
    }
    let ends = || lines.iter().flatten().copied();
    let furthest =
        |from: &dyn Fn([f64; 2]) -> f64| ends().max_by(|p, q| from(*p).total_cmp(&from(*q)));
    let a = ends().next()?;
    let b = furthest(&|p| distance_2d(p, a))?;
    let c = furthest(&|p| distance_2d(p, a).min(distance_2d(p, b)))?;
    let centre = circumcentre_2d(a, b, c)?;
    let radius = distance_2d(centre, a);
    let near = tol * (1.0 + distance_2d(a, b));
    let on_circle = ends().all(|p| (distance_2d(p, centre) - radius).abs() <= near);
    let short = lines.iter().all(|[p, q]| distance_2d(*p, *q) <= radius);
    (radius.is_finite() && near.is_finite() && on_circle && short).then_some((centre, radius))
}

/// Not upstream: the side of the line from `p` to `q` the region lies on that is on the left
/// of the piece from `a` to `b` (a piece of a counter-clockwise loop lying on that line):
/// `Some(true)` left of the line seen from `p` towards `q`, `Some(false)` right. `None` when
/// an end of the piece lies further from the line than `tol` times the line's size, the line
/// or the piece has no length, or a value is not finite.
#[must_use]
pub fn left_side_along_line_2d(
    a: [f64; 2],
    b: [f64; 2],
    p: [f64; 2],
    q: [f64; 2],
    tol: f64,
) -> Option<bool> {
    let u = sub_2d(q, p);
    let len = length_2d(u);
    let size = 1.0 + len + length_2d(p);
    // Whether the line has a length is its own matter; how far a piece may lie off it grows
    // with where it is, as rounding does.
    if !(tol.is_finite()
        && tol >= 0.0
        && len.is_finite()
        && size.is_finite()
        && len > tol * (1.0 + len))
    {
        return None;
    }
    let off = |x: [f64; 2]| {
        let [dx, dy] = sub_2d(x, p);
        (dx * u[1] - dy * u[0]).abs()
    };
    if !(off(a) <= tol * size * len && off(b) <= tol * size * len) {
        return None;
    }
    let along = dot_2d(sub_2d(b, a), u);
    if along > 0.0 {
        Some(true)
    } else if along < 0.0 {
        Some(false)
    } else {
        None
    }
}

/// Not upstream: whether the region on the left of an arc piece (a piece of a counter-clockwise
/// loop, about `centre` with `radius`, sweeping `sweep` radians, positive counter-clockwise)
/// lies inside the circle about `c` of radius `r` the piece lies on: `Some(true)` inside,
/// `Some(false)` outside. `None` when the piece's centre or radius is further from the circle's
/// than `tol` times its size, the piece has no sweep, or a value is not finite.
#[must_use]
pub fn left_side_inside_circle_2d(
    centre: [f64; 2],
    radius: f64,
    sweep: f64,
    c: [f64; 2],
    r: f64,
    tol: f64,
) -> Option<bool> {
    let size = 1.0 + r.abs() + length_2d(c);
    if !(tol.is_finite() && tol >= 0.0 && size.is_finite() && sweep.is_finite() && sweep != 0.0) {
        return None;
    }
    let on = distance_2d(centre, c) <= tol * size && (radius.abs() - r.abs()).abs() <= tol * size;
    on.then_some(sweep > 0.0)
}

/// Not upstream: the middle of the shorter piece the circle about `c` of radius `r` is cut into by
/// a crossing `x` and its mirror image across the line from `c` towards `toward`: the piece that
/// faces `toward` when the crossings lie within a right angle of it (two pieces as long included),
/// else the one facing away. Where two circles cross, the piece of one inside the other faces the
/// other's centre. `None` where `toward` is on `c`.
#[must_use]
pub fn shorter_piece_middle_2d(
    c: [f64; 2],
    r: f64,
    toward: [f64; 2],
    x: [f64; 2],
) -> Option<[f64; 2]> {
    let u = unit_between_2d(c, toward)?;
    let k = if dot_2d(sub_2d(x, c), u) >= 0.0 {
        r
    } else {
        -r
    };
    Some(along_2d(c, u, k))
}

/// Not upstream: a planar curve over its whole drawn extent, as [`planar_curves_contact_2d`]
/// reads it: a finite line segment, or a circle about `centre` of `radius` swept counter-clockwise
/// (or clockwise, for a negative sweep) from the angle `start` by `sweep` radians; a sweep of a
/// whole turn or more is the full circle, which has no ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PlanarCurve2d {
    /// The segment from `a` to `b`.
    Line {
        /// Its start.
        a: [f64; 2],
        /// Its end.
        b: [f64; 2],
    },
    /// An arc or a full circle.
    Round {
        /// Its centre.
        centre: [f64; 2],
        /// Its radius.
        radius: f64,
        /// The angle of its start, in radians.
        start: f64,
        /// Its sweep, in radians.
        sweep: f64,
    },
}

/// Not upstream: how two planar curves touch, over the whole of each ([`planar_curves_contact_2d`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanarContact {
    /// They are apart, or they meet only where an end of one is an end of the other.
    OnlyEnds,
    /// They cross, touch inside one of them (a tangent included), end in the middle of the other
    /// or run along each other.
    Forbidden,
    /// A value is not finite or a curve has no length: it cannot be told.
    Unknown,
}

/// One planar curve as the contact test reads it: a line (unit direction, length) or a round
/// (swept counter-clockwise from `start` by `sweep`, `closed` for the full circle).
enum ContactShape {
    Line {
        a: [f64; 2],
        u: [f64; 2],
        len: f64,
    },
    Round {
        c: [f64; 2],
        r: f64,
        start: f64,
        sweep: f64,
        closed: bool,
    },
}

fn contact_shape(curve: &PlanarCurve2d, tol: f64) -> Option<ContactShape> {
    match *curve {
        PlanarCurve2d::Line { a, b } => {
            let d = sub_2d(b, a);
            let len = length_2d(d);
            (len.is_finite() && len > tol).then(|| ContactShape::Line {
                a,
                u: [d[0] / len, d[1] / len],
                len,
            })
        }
        PlanarCurve2d::Round {
            centre,
            radius,
            start,
            sweep,
        } => {
            if !(radius.is_finite()
                && radius > tol
                && start.is_finite()
                && sweep.is_finite()
                && sweep != 0.0
                && centre[0].is_finite()
                && centre[1].is_finite())
            {
                return None;
            }
            let (start, sweep) = if sweep < 0.0 {
                (start + sweep, -sweep)
            } else {
                (start, sweep)
            };
            let tau = 2.0 * PI;
            let closed = sweep >= tau - 1e-12;
            Some(ContactShape::Round {
                c: centre,
                r: radius,
                start: start.rem_euclid(tau),
                sweep: sweep.min(tau),
                closed,
            })
        }
    }
}

/// The point of an arc at `angle`.
fn round_point(c: [f64; 2], r: f64, angle: f64) -> [f64; 2] {
    let (sin, cos) = det::sin_cos(angle);
    [c[0] + r * cos, c[1] + r * sin]
}

/// Whether `p`, on the carrier of the curve, lies on the curve itself, within `tol`.
fn on_contact_shape(shape: &ContactShape, p: [f64; 2], tol: f64) -> bool {
    match *shape {
        ContactShape::Line { a, u, len } => {
            let s = dot_2d(sub_2d(p, a), u);
            s >= -tol && s <= len + tol
        }
        ContactShape::Round {
            c,
            r,
            start,
            sweep,
            closed,
        } => {
            if closed {
                return true;
            }
            let tau = 2.0 * PI;
            let [dx, dy] = sub_2d(p, c);
            let offset = (det::atan2(dy, dx) - start).rem_euclid(tau);
            let slack = tol / r;
            offset <= sweep + slack || offset >= tau - slack
        }
    }
}

/// Whether `p` is within `tol` of an end of the curve (a circle has none).
fn is_contact_end(shape: &ContactShape, p: [f64; 2], tol: f64) -> bool {
    match *shape {
        ContactShape::Line { a, u, len } => {
            distance_2d(p, a) <= tol || distance_2d(p, along_2d(a, u, len)) <= tol
        }
        ContactShape::Round {
            c,
            r,
            start,
            sweep,
            closed,
        } => {
            !closed
                && (distance_2d(p, round_point(c, r, start)) <= tol
                    || distance_2d(p, round_point(c, r, start + sweep)) <= tol)
        }
    }
}

/// How far two arcs on one circle (the angular spans `[start, start + sweep]`, `r` the radius)
/// run along each other, as arc length.
fn shared_arc_length(r: f64, first: (f64, f64), second: (f64, f64)) -> f64 {
    let tau = 2.0 * PI;
    let (s1, w1) = first;
    let (s2, w2) = second;
    let o = (s2 - s1).rem_euclid(tau);
    let piece = |from: f64| (w1.min(from + w2) - 0.0_f64.max(from)).max(0.0);
    (piece(o) + piece(o - tau)) * r
}

/// Where the carriers of two curves meet, each point once (two within `tol` count as one).
/// `None` for two arcs of one circle, whose carriers meet along their length.
fn carrier_roots(first: &ContactShape, second: &ContactShape, tol: f64) -> Option<Vec<[f64; 2]>> {
    let mut roots: Vec<[f64; 2]> = Vec::new();
    let mut push = |p: [f64; 2]| {
        if !roots.iter().any(|q| distance_2d(*q, p) <= tol) {
            roots.push(p);
        }
    };
    match (first, second) {
        (ContactShape::Line { .. }, ContactShape::Line { .. }) => return Some(roots),
        (ContactShape::Line { a, u, .. }, ContactShape::Round { c, r, .. })
        | (ContactShape::Round { c, r, .. }, ContactShape::Line { a, u, .. }) => {
            let foot = dot_2d(sub_2d(*c, *a), *u);
            let h = (u[0] * (c[1] - a[1]) - u[1] * (c[0] - a[0])).abs();
            if h <= r + tol {
                if (h - r).abs() <= tol {
                    push(along_2d(*a, *u, foot));
                } else {
                    let half = (r * r - h * h).max(0.0).sqrt();
                    push(along_2d(*a, *u, foot - half));
                    push(along_2d(*a, *u, foot + half));
                }
            }
        }
        (ContactShape::Round { c: c1, r: r1, .. }, ContactShape::Round { c: c2, r: r2, .. }) => {
            let d = distance_2d(*c1, *c2);
            if d <= tol {
                return ((r1 - r2).abs() > tol).then_some(roots);
            }
            if d > r1 + r2 + tol || d < (r1 - r2).abs() - tol {
                return Some(roots);
            }
            let dir = [(c2[0] - c1[0]) / d, (c2[1] - c1[1]) / d];
            let a = (d * d + r1 * r1 - r2 * r2) / (2.0 * d);
            let tangent = (d - (r1 + r2)).abs() <= tol || (d - (r1 - r2).abs()).abs() <= tol;
            let h = if tangent {
                0.0
            } else {
                (r1 * r1 - a * a).max(0.0).sqrt()
            };
            let base = along_2d(*c1, dir, a);
            push(along_2d(base, [-dir[1], dir[0]], h));
            push(along_2d(base, [-dir[1], dir[0]], -h));
        }
    }
    Some(roots)
}

/// Not upstream: how two planar curves, each over its whole drawn extent (the whole segment, the
/// whole sweep of the arc, the whole circle), touch within `tol`. [`PlanarContact::OnlyEnds`] when
/// they are apart or their only contacts are isolated points that are an end of both; any
/// crossing, tangent touch inside either curve, end in the middle of the other, stretch where
/// they run together, or touch of a circle (which has no ends, its seam is none) is
/// [`PlanarContact::Forbidden`]. A carrier that crosses where a curve does not reach is no
/// contact. [`PlanarContact::Unknown`] for a value that is not finite or a curve of no length.
#[must_use]
pub fn planar_curves_contact_2d(
    first: &PlanarCurve2d,
    second: &PlanarCurve2d,
    tol: f64,
) -> PlanarContact {
    if !(tol.is_finite() && tol >= 0.0) {
        return PlanarContact::Unknown;
    }
    let (Some(one), Some(two)) = (contact_shape(first, tol), contact_shape(second, tol)) else {
        return PlanarContact::Unknown;
    };
    if let (
        ContactShape::Line {
            a: a1,
            u: u1,
            len: l1,
        },
        ContactShape::Line {
            a: a2,
            u: u2,
            len: l2,
        },
    ) = (&one, &two)
    {
        let ends = |a: [f64; 2], u: [f64; 2], len: f64| (a, along_2d(a, u, len));
        return if segments_meet_end_to_end(ends(*a1, *u1, *l1), ends(*a2, *u2, *l2), tol) {
            PlanarContact::OnlyEnds
        } else {
            PlanarContact::Forbidden
        };
    }
    // Two arcs on one circle: their angular spans.
    if let (
        ContactShape::Round {
            c: c1,
            r: r1,
            start: s1,
            sweep: w1,
            closed: k1,
        },
        ContactShape::Round {
            c: c2,
            r: r2,
            start: s2,
            sweep: w2,
            closed: k2,
        },
    ) = (&one, &two)
    {
        if distance_2d(*c1, *c2) <= tol && (r1 - r2).abs() <= tol {
            if *k1 || *k2 {
                return PlanarContact::Forbidden;
            }
            let shared = shared_arc_length(r1.max(*r2), (*s1, *w1), (*s2, *w2));
            return if shared > 1e-9 * (1.0 + r1.max(*r2)) {
                PlanarContact::Forbidden
            } else {
                PlanarContact::OnlyEnds
            };
        }
    }
    let Some(roots) = carrier_roots(&one, &two, tol) else {
        return PlanarContact::OnlyEnds;
    };
    for p in roots {
        if on_contact_shape(&one, p, tol)
            && on_contact_shape(&two, p, tol)
            && !(is_contact_end(&one, p, tol) && is_contact_end(&two, p, tol))
        {
            return PlanarContact::Forbidden;
        }
    }
    PlanarContact::OnlyEnds
}

/// Whether two line segments, each over its full length, meet only end to end: they may share an
/// end of both, but neither crosses the other, ends in the middle of it or lies along it.
fn segments_meet_end_to_end(
    first: ([f64; 2], [f64; 2]),
    second: ([f64; 2], [f64; 2]),
    tol: f64,
) -> bool {
    let near = |p: [f64; 2], (a, b): ([f64; 2], [f64; 2])| {
        let d = sub_2d(b, a);
        let l2 = dot_2d(d, d);
        let t = if l2 > 1e-24 {
            (dot_2d(sub_2d(p, a), d) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        distance_2d(along_2d(a, d, t), p) <= tol
    };
    let is_end = |p: [f64; 2], (a, b): ([f64; 2], [f64; 2])| {
        distance_2d(p, a) <= tol || distance_2d(p, b) <= tol
    };
    let ends = [first.0, first.1];
    let others = [second.0, second.1];
    // One end of a line on the other, away from that line's own ends: a T meeting or a line along.
    if ends.iter().any(|p| near(*p, second) && !is_end(*p, second))
        || others.iter().any(|p| near(*p, first) && !is_end(*p, first))
    {
        return false;
    }
    // Both ends on the other line: the two lie on each other.
    if ends.iter().all(|p| near(*p, second)) || others.iter().all(|p| near(*p, first)) {
        return false;
    }
    // A crossing inside both.
    let (r, s) = (sub_2d(first.1, first.0), sub_2d(second.1, second.0));
    let cross = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - p[1] * q[0];
    let den = cross(r, s);
    let (lr, ls) = (length_2d(r), length_2d(s));
    if den.abs() < 1e-12 * lr * ls {
        return true;
    }
    let offset = sub_2d(second.0, first.0);
    let t = cross(offset, s) / den;
    let u = cross(offset, r) / den;
    let inside = |value: f64, length: f64| value * length > tol && (1.0 - value) * length > tol;
    !(inside(t, lr) && inside(u, ls))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_between_brings_the_first_point_to_the_second() {
        let from = Vec3::new(4.0, 5.0, -10.0);
        let to = Vec3::new(5.0, -1.0, 20.0);
        let translation = Transform::translation_between(from, to).unwrap();
        let mut points = [from.to_array()];
        translation.transform_points(&mut points);
        assert_eq!(points, [to.to_array()]);
        assert!(
            Transform::translation_between(Vec3::ZERO, Vec3::new(f64::INFINITY, 0.0, 0.0)).is_err()
        );
    }

    #[test]
    fn nearest_points_held_to_a_plane_stay_in_it_where_a_face_slopes() {
        // surface 0: the plane z = 0; surface 1: the plane z = 8 + x / 4, sloping along X; held
        // to the plane x = 0, their nearest points are (0, 0, 0) and (0, 0, 8), not the
        // unconstrained pair that drifts to negative x
        let m = Vec3::new(-0.25, 0.0, 1.0) * (1.0 / 1.0625_f64.sqrt());
        let on_one = Point3::new(0.0, 0.0, 8.0);
        let nearest = |k: usize, p: Point3| -> Result<Option<Point3>, ()> {
            Ok(Some(match k {
                0 => Point3::new(p.x, p.y, 0.0),
                _ => p - m * p.distance_along(on_one, m),
            }))
        };
        let normal = |k: usize, _: Point3| -> Result<Option<Vec3>, ()> {
            Ok(Some(if k == 0 { Vec3::Z } else { m }))
        };
        let origin = Point3::new(0.0, 0.0, 4.0);
        // `along` of any length but zero is the same plane: 1e-12 X, 1e12 X and the smallest
        // subnormal X are X
        let subnormal = Vec3::new(f64::from_bits(1), 0.0, 0.0);
        for along in [Vec3::X, Vec3::X * 1e-12, Vec3::X * 1e12, subnormal] {
            let Ok(NearestInPlane::Found {
                points: [a, b],
                gap,
            }) = nearest_in_plane(origin, along, 1e-9, nearest, normal)
            else {
                panic!("{along:?}: no points found");
            };
            assert!((a - Point3::ZERO).length() < 1e-9, "{along:?}: {a:?}");
            assert!((b - on_one).length() < 1e-9, "{along:?}: {b:?}");
            assert!((gap - 8.0).abs() < 1e-9, "{along:?}: {gap}");
        }
        // a surface with no normal where one is needed gives no answer
        let none = |_: usize, _: Point3| -> Result<Option<Vec3>, ()> { Ok(None) };
        assert_eq!(
            nearest_in_plane(origin, Vec3::X, 1e-9, nearest, none),
            Ok(NearestInPlane::NoAnswer)
        );
    }

    #[test]
    fn nearest_points_held_to_a_plane_close_in_on_slow_steady_joints() {
        let flat = |z: f64| move |p: Point3| Point3::new(p.x, p.y, z);
        // an R10 pipe along X under the plane z = 10.5, from y = 1: closing in by 10 / 10.5 a
        // turn, its points settle at the top of the pipe, 0.5 under the plane
        let pipe = |k: usize, p: Point3| -> Result<Option<Point3>, ()> {
            let r = Vec3::new(0.0, p.y, p.z).length();
            Ok(match k {
                0 if r > 0.0 => Some(Point3::new(p.x, 10.0 * p.y / r, 10.0 * p.z / r)),
                0 => None,
                _ => Some(flat(10.5)(p)),
            })
        };
        let radial = |k: usize, p: Point3| -> Result<Option<Vec3>, ()> {
            Ok(Some(if k == 0 {
                Vec3::new(0.0, p.y / 10.0, p.z / 10.0)
            } else {
                Vec3::new(0.0, 0.0, -1.0)
            }))
        };
        let origin = Point3::new(0.0, 1.0, 10.25);
        let Ok(NearestInPlane::Found {
            points: [a, b],
            gap,
        }) = nearest_in_plane(origin, Vec3::X, 1e-6, pipe, radial)
        else {
            panic!("the pipe's gap is not found");
        };
        assert!((gap - 0.5).abs() < 1e-6, "{gap}");
        assert!((a - Point3::new(0.0, 0.0, 10.0)).length() < 1e-5, "{a:?}");
        assert!((b - Point3::new(0.0, 0.0, 10.5)).length() < 1e-5, "{b:?}");
        // a 10° vee (z = 0 and z = y tan 10°), from 0.5 off its root: closing in by cos² 10° a
        // turn, its points settle at the root
        // sin 10°, cos 10°
        let m = Vec3::new(0.0, -0.173_648_177_666_930_3, 0.984_807_753_012_208);
        let vee = |k: usize, p: Point3| -> Result<Option<Point3>, ()> {
            Ok(Some(if k == 0 {
                flat(0.0)(p)
            } else {
                p - m * p.dot(m)
            }))
        };
        let up = |k: usize, _: Point3| -> Result<Option<Vec3>, ()> {
            Ok(Some(if k == 0 { Vec3::Z } else { m }))
        };
        let Ok(NearestInPlane::Found {
            points: [a, b],
            gap,
        }) = nearest_in_plane(Point3::new(0.0, 0.5, 0.0), Vec3::X, 1e-6, vee, up)
        else {
            panic!("the vee's root is not found");
        };
        assert!(gap < 1e-5, "{gap}");
        assert!(a.length() < 1e-5 && b.length() < 1e-5, "{a:?} {b:?}");
        // z = 0 and z = 1 + y / 4, from the origin: closing in by 16 / 17 a turn, they settle
        // where they meet, (0, -4, 0)
        let m = Vec3::new(0.0, -0.25, 1.0) * (1.0 / 1.0625_f64.sqrt());
        let on_one = Point3::new(0.0, 0.0, 1.0);
        let meeting = |k: usize, p: Point3| -> Result<Option<Point3>, ()> {
            Ok(Some(match k {
                0 => flat(0.0)(p),
                _ => p - m * p.distance_along(on_one, m),
            }))
        };
        let up = |k: usize, _: Point3| -> Result<Option<Vec3>, ()> {
            Ok(Some(if k == 0 { Vec3::Z } else { m }))
        };
        let Ok(NearestInPlane::Found {
            points: [a, _],
            gap,
        }) = nearest_in_plane(Point3::ZERO, Vec3::X, 1e-9, meeting, up)
        else {
            panic!("where the planes meet is not found");
        };
        assert!(gap < 1e-8, "{gap}");
        assert!((a - Point3::new(0.0, -4.0, 0.0)).length() < 1e-8, "{a:?}");
    }

    #[test]
    fn nearest_points_held_to_a_plane_refuse_what_they_cannot_establish() {
        // surfaces parallel to the plane x = 0 and off it (x = 1, x = 2): neither reaches it
        let parallel = |k: usize, p: Point3| -> Result<Option<Point3>, ()> {
            let x = if k == 0 { 1.0 } else { 2.0 };
            Ok(Some(Point3::new(x, p.y, p.z)))
        };
        let across = |k: usize, _: Point3| -> Result<Option<Vec3>, ()> {
            Ok(Some(Vec3::new(if k == 0 { 1.0 } else { -1.0 }, 0.0, 0.0)))
        };
        assert_eq!(
            nearest_in_plane(Point3::ZERO, Vec3::X, 1e-9, parallel, across),
            Ok(NearestInPlane::OffPlane)
        );
        let on_one = Point3::new(0.0, 0.0, 1.0);
        // z = 0 and z = 1 + y / 100000 meet at (0, -100000, 0); each turn shrinks the distance by
        // about 1e-10 only, less than `tol`, yet the sections close to nothing far off: no
        // distance is reported rather than about 1
        let s = Vec3::new(0.0, -1e-5, 1.0);
        let m = s * (1.0 / s.length());
        let shallow = |k: usize, p: Point3| -> Result<Option<Point3>, ()> {
            Ok(Some(match k {
                0 => Point3::new(p.x, p.y, 0.0),
                _ => p - m * p.distance_along(on_one, m),
            }))
        };
        let up = |k: usize, _: Point3| -> Result<Option<Vec3>, ()> {
            Ok(Some(if k == 0 { Vec3::Z } else { m }))
        };
        assert_eq!(
            nearest_in_plane(Point3::ZERO, Vec3::X, 1e-9, shallow, up),
            Ok(NearestInPlane::Unsettled)
        );
        // CodeRabbit's corner on #27176: z = 0 and z = f(y), a section steep for y > 0 and shallow
        // for y < 0, rounded over 1e-9 at (0, 0.001); they meet near y = -1. From (0, 0.011,
        // 100) the points jump onto the corner, then drift along the shallow side by about 1e-6
        // a turn: read from those two turns alone, the rate (about 0.1) settled a gap of 0.001
        let f = |y: f64| 0.001 + 0.001 * y + 4.9995 * (y + det::sqrt(y * y + 1e-18));
        let df = |y: f64| 0.001 + 4.9995 * (1.0 + y / det::sqrt(y * y + 1e-18));
        let cornered = |k: usize, p: Point3| -> Result<Option<Point3>, ()> {
            if k == 0 {
                return Ok(Some(Point3::new(p.x, p.y, 0.0)));
            }
            // f is convex: below it, the distance's slope along y rises through one zero
            let (mut lo, mut hi) = (-10.0, 10.0);
            for _ in 0..200 {
                let y = 0.5 * (lo + hi);
                if (y - p.y) + (f(y) - p.z) * df(y) > 0.0 {
                    hi = y;
                } else {
                    lo = y;
                }
            }
            let y = 0.5 * (lo + hi);
            Ok(Some(Point3::new(p.x, y, f(y))))
        };
        let across = |k: usize, p: Point3| -> Result<Option<Vec3>, ()> {
            Ok(Some(if k == 0 {
                Vec3::Z
            } else {
                Vec3::new(0.0, -df(p.y), 1.0) * (1.0 / det::sqrt(1.0 + df(p.y) * df(p.y)))
            }))
        };
        let got = nearest_in_plane(
            Point3::new(0.0, 0.011, 100.0),
            Vec3::X,
            1e-6,
            cornered,
            across,
        );
        assert!(
            !matches!(got, Ok(NearestInPlane::Found { gap, .. }) if gap > 1e-4),
            "{got:?}"
        );
        // a zero or not finite direction, a point that is not finite, and a tolerance that is not
        // finite and positive are refused before any surface is read
        let unread = |_: usize, _: Point3| -> Result<Option<Point3>, ()> { Err(()) };
        let no_normal = |_: usize, _: Point3| -> Result<Option<Vec3>, ()> { Err(()) };
        for (origin, along, tol) in [
            (Point3::ZERO, Vec3::ZERO, 1e-9),
            (Point3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0), 1e-9),
            (Point3::ZERO, Vec3::new(f64::INFINITY, 0.0, 0.0), 1e-9),
            (Point3::new(0.0, f64::NAN, 0.0), Vec3::X, 1e-9),
            (Point3::ZERO, Vec3::X, f64::INFINITY),
            (Point3::ZERO, Vec3::X, f64::NAN),
            (Point3::ZERO, Vec3::X, 0.0),
            (Point3::ZERO, Vec3::X, -1e-9),
        ] {
            assert_eq!(
                nearest_in_plane(origin, along, tol, unread, no_normal),
                Ok(NearestInPlane::Invalid),
                "{origin:?} {along:?} {tol}"
            );
        }
    }

    #[test]
    fn transform_face_turn_composition_respects_world_order_and_winding() {
        let (axis, angle) = compose_turn(Vec3::X, HALF_PI, Vec3::Y, HALF_PI).unwrap();
        let combined = Transform::rotation(Point3::ZERO, axis, angle).unwrap();
        // X takes Y to Z, then Y takes Z to X. Reversing the two turns gives Z.
        assert!((combined.transform_vector(Vec3::Y) - Vec3::X).length() < 1e-10);
        assert_eq!(
            compose_turn(Vec3::Z, TWO_PI, -Vec3::Z, HALF_PI),
            Some((Vec3::Z, TWO_PI - HALF_PI))
        );
        assert_eq!(compose_turn(Vec3::X, 0.0, Vec3::ZERO, HALF_PI), None);
    }

    #[test]
    fn square_rectangle_corners_keep_the_cursor_quadrant_and_the_larger_extent() {
        for (cursor, corner) in [
            ([4.0, 2.0], [4.0, 4.0]),
            ([-4.0, 2.0], [-4.0, 4.0]),
            ([-4.0, -2.0], [-4.0, -4.0]),
            ([4.0, -2.0], [4.0, -4.0]),
            ([0.0, -2.0], [2.0, -2.0]),
        ] {
            assert_eq!(
                rectangle_corner([0.0, 0.0], cursor, false, true, None, None),
                Some(corner)
            );
        }
        assert_eq!(
            rectangle_corner([10.0, 20.0], [14.0, 22.0], false, false, None, None),
            Some([14.0, 22.0])
        );
    }

    #[test]
    fn one_typed_side_defines_the_square_and_two_sizes_take_priority() {
        assert_eq!(
            rectangle_corner([0.0, 0.0], [20.0, 0.0], false, false, Some(10.0), None),
            Some([10.0, 0.0])
        );
        assert_eq!(
            rectangle_corner([0.0, 0.0], [20.0, 0.0], true, false, Some(10.0), None),
            Some([5.0, 0.0])
        );
        assert_eq!(
            rectangle_corner([0.0, 0.0], [0.0, 20.0], false, false, None, Some(10.0)),
            Some([0.0, 10.0])
        );
        assert_eq!(
            rectangle_corner([10.0, 20.0], [14.0, 18.0], false, true, Some(6.0), None),
            Some([16.0, 14.0])
        );
        assert_eq!(
            rectangle_corner([10.0, 20.0], [14.0, 18.0], true, true, None, Some(6.0)),
            Some([13.0, 17.0])
        );
        assert_eq!(
            rectangle_corner(
                [10.0, 20.0],
                [14.0, 18.0],
                false,
                true,
                Some(6.0),
                Some(8.0)
            ),
            Some([16.0, 12.0])
        );
        assert_eq!(
            rectangle_corner([10.0, 20.0], [14.0, 18.0], true, true, Some(6.0), Some(8.0)),
            Some([13.0, 16.0])
        );
    }

    #[test]
    fn three_point_squares_keep_the_base_and_choose_the_cursors_side() {
        // A (3,4) base has length 5; its left quarter turn is (-4,3), also length 5.
        let (a, b) = ([0.0, 0.0], [3.0, 4.0]);
        assert_eq!(
            rectangle_three_point(a, b, [-8.0, 6.0], true),
            Some([a, b, [-1.0, 7.0], [-4.0, 3.0]])
        );
        assert_eq!(
            rectangle_three_point(a, b, [8.0, -6.0], true),
            Some([a, b, [7.0, 1.0], [4.0, -3.0]])
        );
        assert_eq!(
            rectangle_three_point(a, b, a, true),
            Some([a, b, [-1.0, 7.0], [-4.0, 3.0]])
        );
        assert_eq!(
            rectangle_three_point(a, b, b, true),
            Some([a, b, [-1.0, 7.0], [-4.0, 3.0]])
        );
        // The cursor is 10 from a horizontal base; its along-edge component is discarded.
        assert_eq!(
            rectangle_three_point([2.0, 3.0], [7.0, 3.0], [20.0, -7.0], false),
            Some([[2.0, 3.0], [7.0, 3.0], [7.0, -7.0], [2.0, -7.0]])
        );
    }

    #[test]
    fn three_point_squares_keep_the_cursors_side_across_product_ranges() {
        // (1,1) crossed with (tiny,1) is positive: the left quarter turn is (-1,1).
        for tiny in [1e-300, f64::from_bits(1)] {
            assert_eq!(
                rectangle_three_point([0.0, 0.0], [1.0, 1.0], [tiny, 1.0], true),
                Some([[0.0, 0.0], [1.0, 1.0], [0.0, 2.0], [-1.0, 1.0]])
            );
            assert_eq!(
                rectangle_three_point([0.0, 0.0], [1.0, 1.0], [1.0, tiny], true),
                Some([[0.0, 0.0], [1.0, 1.0], [2.0, 0.0], [1.0, -1.0]])
            );
        }
        // The cross product overflows, but the square's represented corners stay finite.
        assert_eq!(
            rectangle_three_point([0.0, 0.0], [1e150, 1e150], [1e200, 0.0], true),
            Some([[0.0, 0.0], [1e150, 1e150], [2e150, 0.0], [1e150, -1e150]])
        );
        // The products round to the same double, but (1+e)(1-e)-1 is exactly -e².
        let e = f64::EPSILON;
        assert_eq!(
            rectangle_three_point([0.0, 0.0], [1.0 + e, 1.0], [1.0, 1.0 - e], true),
            Some([[0.0, 0.0], [1.0 + e, 1.0], [2.0 + e, -e], [1.0, -1.0 - e]])
        );
    }

    #[test]
    fn three_point_rectangle_dimensions_keep_the_signed_cursor_height() {
        // The 3-4-5 base has unit left normal (-4/5,3/5): dot((-4/5,3/5),(-8,6))=10.
        assert_eq!(
            rectangle_three_point_dimensions([0.0, 0.0], [3.0, 4.0], [-8.0, 6.0]),
            Some((5.0, 10.0))
        );
        assert_eq!(
            rectangle_three_point_dimensions([0.0, 0.0], [3.0, 4.0], [8.0, -6.0]),
            Some((5.0, -10.0))
        );
        assert_eq!(
            rectangle_three_point_dimensions([0.0, 0.0], [5.0, 0.0], [3.0, 0.0]),
            Some((5.0, 0.0))
        );
        assert_eq!(
            rectangle_three_point_dimensions([0.0, 0.0], [0.0, 0.0], [3.0, 0.0]),
            None
        );
        assert_eq!(
            rectangle_three_point_dimensions([0.0, 0.0], [5.0, 0.0], [f64::NAN, 0.0]),
            None
        );
    }

    #[test]
    fn rectangle_construction_refuses_bad_numbers_and_collapsed_geometry() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                rectangle_corner([0.0, 0.0], [bad, 1.0], false, true, None, None),
                None
            );
            assert_eq!(
                rectangle_corner([0.0, 0.0], [1.0, 1.0], false, true, Some(bad), None),
                None
            );
            assert_eq!(
                rectangle_three_point([0.0, 0.0], [1.0, 0.0], [bad, 1.0], true),
                None
            );
        }
        for bad in [0.0, -1.0] {
            assert_eq!(
                rectangle_corner([0.0, 0.0], [1.0, 1.0], false, true, None, Some(bad)),
                None
            );
        }
        assert_eq!(
            rectangle_corner([0.0, 0.0], [0.0, 0.0], false, true, None, None),
            None
        );
        assert_eq!(
            rectangle_three_point([0.0, 0.0], [0.0, 0.0], [1.0, 1.0], true),
            None
        );
        assert_eq!(
            rectangle_three_point([0.0, 0.0], [1.0, 0.0], [2.0, 0.0], false),
            None
        );
        assert_eq!(
            rectangle_corner([f64::MAX, 0.0], [-f64::MAX, 1.0], false, true, None, None),
            None
        );
        assert_eq!(
            rectangle_three_point([f64::MAX, 0.0], [-f64::MAX, 0.0], [0.0, 1.0], true),
            None
        );
        assert_eq!(
            rectangle_three_point(
                [0.0, 0.0],
                [f64::MAX, f64::MAX],
                [-f64::MAX, f64::MAX],
                true
            ),
            None
        );
        assert_eq!(
            rectangle_three_point([0.0, 0.0], [1.0, 1.0], [-1e20, 1e20], false),
            None
        );
    }

    /// Rounding below `noise` along a world axis is dropped and the axes come back unit; a plane
    /// tilted for real, and one with nothing to drop, keep their axes; parallel, empty or
    /// non-finite axes and a bad `noise` give `None`.
    #[test]
    fn an_axis_squared_frame_drops_only_the_rounding() {
        let tilted = Transform::axis_squared_frame(
            Vec3::new(1.0, 2e-15, 0.0),
            Vec3::new(-3e-16, 1.0, 1e-15),
            1e-12,
        );
        assert_eq!(tilted, Some([Vec3::X, Vec3::Y]));
        let (s, c) = (det::sin(0.3_f64), det::cos(0.3_f64));
        let real = [Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0)];
        assert_eq!(
            Transform::axis_squared_frame(real[0], real[1], 1e-12),
            Some(real)
        );
        assert_eq!(
            Transform::axis_squared_frame(Vec3::X, Vec3::new(1.0, 1e-15, 0.0), 1e-12),
            None,
            "parallel once cleaned"
        );
        assert_eq!(
            Transform::axis_squared_frame(Vec3::new(1e-13, 0.0, 0.0), Vec3::Y, 1e-12),
            None,
            "no length once cleaned"
        );
        assert_eq!(
            Transform::axis_squared_frame(Vec3::new(f64::NAN, 0.0, 0.0), Vec3::Y, 1e-12),
            None
        );
        for noise in [-1.0, f64::INFINITY, f64::NAN] {
            assert_eq!(Transform::axis_squared_frame(Vec3::X, Vec3::Y, noise), None);
        }
    }

    #[test]
    fn rigid_maps_include_reflections_but_reject_scale_shear_and_hostile_entries() {
        let rigid = |m: Transform| m.is_rigid(1e-6, 1e-12);
        assert!(rigid(Transform::IDENTITY));
        assert!(rigid(Transform::translation(Vec3::new(3.0, -4.0, 5.0))));
        assert!(rigid(
            Transform::rotation(Point3::ZERO, Vec3::Z, 0.7).unwrap()
        ));
        assert!(rigid(Transform::reflection(Point3::ZERO, Vec3::X).unwrap()));
        for (row, col, value) in [
            (0, 0, 2.0),
            (1, 0, 0.01),
            (0, 3, 1e-6),
            (3, 3, 0.0),
            (3, 0, f64::INFINITY),
            (2, 1, f64::NAN),
        ] {
            let mut m = Transform::IDENTITY;
            m.m[row][col] = value;
            assert!(!rigid(m), "{row} {col} {value}");
        }
        assert!(!Transform::IDENTITY.is_rigid(f64::NAN, 1e-12));
        assert!(!Transform::IDENTITY.is_rigid(1e-6, 0.0));
    }

    #[test]
    fn plane_motion_uses_the_plane_origin_and_axes_and_rejects_tilts_and_reflections() {
        // Plane normal X, with local axes Y and Z, away from the world origin.
        // A quarter turn about X maps (10, 20, 30) to (10, -30, 20).
        let origin = Point3::new(10.0, 20.0, 30.0);
        let motion = |m: Transform| m.plane_motion(origin, Vec3::Y, Vec3::Z, 1e-9, 1e-12);
        let turn = Transform::from_axes(Vec3::X, Vec3::Z, -Vec3::Y, Vec3::ZERO);
        let (a, b) = motion(turn).unwrap();
        assert_eq!(a, [[0.0, -1.0], [1.0, 0.0]]);
        assert_eq!(b, Vec2::new(-50.0, -10.0));
        assert!(motion(Transform::IDENTITY).is_none());
        assert!(motion(Transform::rotation(Point3::ZERO, Vec3::Y, 0.2).unwrap()).is_none());
        assert!(motion(Transform::reflection(Point3::ZERO, Vec3::Y).unwrap()).is_none());
        // A normal displacement leaves every projected coordinate unchanged.
        let (a, b) = motion(Transform::translation(Vec3::X * 5.0)).unwrap();
        assert_eq!(a, [[1.0, 0.0], [0.0, 1.0]]);
        assert_eq!(b, Vec2::ZERO);
        assert!(motion(Transform::translation(Vec3::new(f64::NAN, 0.0, 0.0))).is_none());
    }

    #[test]
    fn point_arrays_keep_their_order_under_an_affine_map() {
        let map = Transform {
            m: [
                [2.0, 0.0, 0.0, 0.0],
                [1.0, -1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [10.0, 20.0, 30.0, 1.0],
            ],
        };
        let mut points = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]];
        map.transform_points(&mut points);
        assert_eq!(points, [[14.0, 18.0, 33.0], [23.0, 15.0, 36.0]]);
        map.transform_points(&mut []);
    }

    #[test]
    fn transformed_box_holds_its_moved_corners_and_an_empty_box_stays_empty() {
        // A quarter turn about z, then a move by (10, 20, 30): x goes to y, y to -x.
        let map = Transform {
            m: [
                [0.0, 1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [10.0, 20.0, 30.0, 1.0],
            ],
        };
        let (lo, hi) = map.transformed_box(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 2.0, 3.0));
        let (want_lo, want_hi) = (Point3::new(8.0, 20.0, 30.0), Point3::new(10.0, 21.0, 33.0));
        for (got, want, out) in [
            (lo.x, want_lo.x, -1.0),
            (lo.y, want_lo.y, -1.0),
            (lo.z, want_lo.z, -1.0),
            (hi.x, want_hi.x, 1.0),
            (hi.y, want_hi.y, 1.0),
            (hi.z, want_hi.z, 1.0),
        ] {
            // outside the exact image, by no more than its rounding
            assert!((got - want) * out > 0.0 && (got - want).abs() < 1e-13);
        }
        let empty = (Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, 1.0, 1.0));
        assert_eq!(map.transformed_box(empty.0, empty.1), empty);
        // 1 + 2^-53 rounds to 1: the box still holds it.
        let tiny = det::powi(2f64, -53);
        let shift = Transform::translation(Vec3::new(1.0, 0.0, 0.0));
        let p = Point3::new(tiny, 0.0, 0.0);
        let (lo, hi) = shift.transformed_box(p, p);
        assert!(lo.x < 1.0 && hi.x > 1.0 && hi.x - lo.x < 1e-14);
    }

    #[test]
    fn repeated_rigid_turns_keep_plane_axes_square_and_keep_uv_scales() {
        use crate::nurbs::math::gamma;
        let tilt = Transform::rotation(Point3::ZERO, Vec3::X, 1.5e-6).unwrap();
        let turn = Transform::rotation(Point3::ZERO, Vec3::Z, 1_f64.to_radians()).unwrap();
        let [mut u, mut v] = tilt.rigid_plane_axes(Vec3::X * 2.0, Vec3::Y * 3.0).unwrap();
        for _ in 0..360 {
            [u, v] = turn.rigid_plane_axes(u, v).unwrap();
            assert!(u.dot(v).abs() <= gamma(3) * u.length() * v.length());
            assert!((u.length() - 2.0).abs() < 1e-12);
            assert!((v.length() - 3.0).abs() < 1e-12);
        }
    }

    #[test]
    fn a_rigid_turn_preserves_a_skew_plane_parametrisation() {
        let turn =
            Transform::rotation(Point3::ZERO, Vec3::Z, core::f64::consts::FRAC_PI_2).unwrap();
        let [u, v] = turn
            .rigid_plane_axes(Vec3::new(2.0, 0.0, 0.0), Vec3::new(1.0, 3.0, 0.0))
            .unwrap();
        assert!((u - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-14);
        assert!((v - Vec3::new(-3.0, 1.0, 0.0)).length() < 1e-14);
        assert!((u.dot(v) - 2.0).abs() < 1e-14);
    }

    /// The largest difference between two matrices' entries.
    fn apart(a: &Transform, b: &Transform) -> f64 {
        a.m.iter()
            .flatten()
            .zip(b.m.iter().flatten())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_quarter_turn_about_z_takes_x_to_y_and_keeps_its_line() {
        use crate::geom::certified::Verdict;
        let q = core::f64::consts::FRAC_PI_2;
        let turn = Transform::rotation(Point3::ZERO, Vec3::new(0.0, 0.0, 2.0), q).unwrap();
        let want = Transform::from_axes(Vec3::Y, -Vec3::X, Vec3::Z, Point3::ZERO);
        assert!(apart(&turn, &want) <= 1e-15, "{turn:?}");
        // about the line through (10, 0, 0) along z: that point stays, (11, 0, 0) goes to
        // (10, 1, 0)
        let p = Point3::new(10.0, 0.0, 0.0);
        let turn = Transform::rotation(p, Vec3::Z, q).unwrap();
        assert!(turn.transform_point(p).distance(p) <= 1e-14);
        let image = turn.transform_point(Point3::new(11.0, 0.0, 0.0));
        assert!(
            image.distance(Point3::new(10.0, 1.0, 0.0)) <= 1e-14,
            "{image:?}"
        );
        // a turn about a skew axis keeps lengths and its axis
        let axis = Vec3::new(1.0, 2.0, 2.0);
        let turn = Transform::rotation(p, axis, 0.7).unwrap();
        assert!(
            turn.transform_point(p + axis * 3.0)
                .distance(p + axis * 3.0)
                <= 1e-12
        );
        for r in turn.row_lengths() {
            assert!((r - 1.0).abs() <= 1e-14);
        }
        assert_eq!(turn.is_regular(1e-9), Verdict::Yes);
    }

    #[test]
    fn a_scale_keeps_its_centre_and_a_mirror_twice_is_the_identity() {
        let c = Point3::new(1.0, -2.0, 3.0);
        let scale = Transform::uniform_scaling(c, 2.5).unwrap();
        assert!(scale.transform_point(c).distance(c) <= 1e-14);
        let p = scale.transform_point(c + Vec3::X);
        assert!(p.distance(c + Vec3::X * 2.5) <= 1e-14, "{p:?}");
        // the mirror in y = 5, an axis normal of any length: every entry exact
        let mirror =
            Transform::reflection(Point3::new(7.0, 5.0, -1.0), Vec3::new(0.0, 3.0, 0.0)).unwrap();
        assert_eq!(
            mirror.transform_point(Point3::new(1.0, 2.0, 3.0)),
            Point3::new(1.0, 8.0, 3.0)
        );
        assert_eq!(mirror.concat(&mirror), Transform::IDENTITY);
        // a slanted mirror keeps its plane's points and reverses its normal
        let n = Vec3::new(1.0, 1.0, 0.0);
        let mirror = Transform::reflection(c, n).unwrap();
        assert!(mirror.transform_point(c).distance(c) <= 1e-14);
        let back = mirror.transform_point(c + n);
        assert!(back.distance(c - n) <= 1e-14, "{back:?}");
    }

    #[test]
    fn a_map_after_its_inverse_is_the_identity_and_a_singular_one_has_none() {
        // a turn about a line off the origin, then a move and a scale
        let turn = Transform::rotation(Point3::new(1.0, 2.0, 3.0), Vec3::new(1.0, -2.0, 2.0), 0.7)
            .unwrap();
        let map = turn
            .concat(&Transform::translation(Vec3::new(4.0, -5.0, 6.0)))
            .concat(&Transform::uniform_scaling(Point3::new(-1.0, 0.5, 2.0), 2.5).unwrap());
        let inv = map.inverse().unwrap();
        let size = map.m.iter().flatten().fold(1.0_f64, |a, x| a.max(x.abs()));
        for (p, q) in [(map, inv), (inv, map)] {
            let back = p.concat(&q);
            assert!(
                apart(&back, &Transform::IDENTITY) <= 1e-15 * size,
                "{back:?}"
            );
        }
        // a mirror in a plane square to an axis is its own inverse, exactly
        let mirror = Transform::reflection(Point3::new(7.0, 5.0, -1.0), Vec3::Y).unwrap();
        assert_eq!(mirror.inverse().unwrap(), mirror);
        // a flattening and a projective map have none
        let mut flat = Transform::IDENTITY;
        flat.m[2] = [0.0; 4];
        let mut projective = Transform::IDENTITY;
        projective.m[0][3] = 1.0;
        for m in [flat, projective] {
            assert!(matches!(
                m.inverse(),
                Err(crate::error::SolidError::InvalidInput { operation, .. }) if operation == OP_MAPS
            ));
        }
    }

    #[test]
    fn maps_from_numbers_refuse_what_is_not_finite_or_has_no_size() {
        let bad = |r: crate::error::Result<Transform>| matches!(r, Err(crate::error::SolidError::InvalidInput { operation, .. }) if operation == OP_MAPS);
        assert!(bad(Transform::rotation(Point3::ZERO, Vec3::ZERO, 1.0)));
        assert!(bad(Transform::rotation(Point3::ZERO, Vec3::Z, f64::NAN)));
        assert!(bad(Transform::rotation(
            Point3::new(f64::INFINITY, 0.0, 0.0),
            Vec3::Z,
            1.0
        )));
        assert!(bad(Transform::uniform_scaling(Point3::ZERO, 0.0)));
        assert!(bad(Transform::uniform_scaling(Point3::ZERO, f64::NAN)));
        assert!(bad(Transform::reflection(Point3::ZERO, Vec3::ZERO)));
        assert!(bad(Transform::reflection(
            Point3::ZERO,
            Vec3::new(f64::NAN, 1.0, 0.0)
        )));
        assert!(bad(Transform::into_plane_frame(
            Point3::ZERO,
            Vec3::ZERO,
            Vec3::Y
        )));
        assert!(bad(Transform::into_plane_frame(
            Point3::ZERO,
            Vec3::X,
            Vec3::new(-3.0, 0.0, 0.0)
        )));
        assert!(bad(Transform::into_plane_frame(
            Point3::new(f64::NAN, 0.0, 0.0),
            Vec3::X,
            Vec3::Y
        )));
    }

    /// Into a plane's frame: the plane's origin goes to the origin, a point along its x axis
    /// to X, along its normal to Z (its level above the plane), and the map is rigid. The
    /// plane through (3, 4, 5) with x = 2Z and y = (1, -1, 0) has the unit normal
    /// x̂ × ŷ = (1, 1, 0)/√2; a skew `y` in that plane gives the same frame.
    #[test]
    fn into_a_planes_frame_its_normal_is_z() {
        let o = Point3::new(3.0, 4.0, 5.0);
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let n = Vec3::new(s, s, 0.0);
        let skew = Vec3::new(1.0, -1.0, 7.0);
        for y in [Vec3::new(1.0, -1.0, 0.0), skew] {
            let t = Transform::into_plane_frame(o, Vec3::new(0.0, 0.0, 2.0), y).unwrap();
            let near = |a: Point3, b: Point3| (a - b).length() < 1e-12;
            assert!(near(t.transform_point(o), Point3::ZERO));
            assert!(near(
                t.transform_point(o + Vec3::Z * 2.5),
                Point3::new(2.5, 0.0, 0.0)
            ));
            assert!(near(
                t.transform_point(o + n * 4.0),
                Point3::new(0.0, 0.0, 4.0)
            ));
            assert!(near(
                t.transform_point(o + Vec3::new(s, -s, 0.0)),
                Point3::new(0.0, 1.0, 0.0)
            ));
            assert!(t.is_regular(0.0).is_yes());
        }
    }

    /// Onto a line: the top plane brought onto a line 30° above it through (1, 2, 3) along
    /// (0, cos 30°, sin 30°) tilts 30° about X (its x axis stays) and holds the line; onto a
    /// line it lies parallel to it only moves; a line square to it, or within
    /// [`PLANE_ONTO_LINE_SQUARE_SIN`] of square, and numbers not finite are refused.
    #[test]
    fn a_plane_brought_onto_a_line_tilts_the_least_and_holds_it() {
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-12;
        let (c, s) = (det::cos(30f64.to_radians()), det::sin(30f64.to_radians()));
        let (at, dir) = (Point3::new(1.0, 2.0, 3.0), Vec3::new(0.0, c, s));
        let (o, x, y) = plane_onto_line(Point3::ZERO, Vec3::X, Vec3::Y, at, dir).unwrap();
        let n = x.cross(y);
        assert!(near(x, Vec3::X), "{x:?}");
        assert!(near(y, dir), "{y:?}");
        assert!((n.dot(Vec3::Z) - c).abs() < 1e-12 && n.dot(dir).abs() < 1e-12);
        assert!((at - o).dot(n).abs() < 1e-12 && (at + dir * 7.0 - o).dot(n).abs() < 1e-12);

        let (o, x, y) = plane_onto_line(
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            Point3::new(0.0, 3.0, 2.0),
            Vec3::X,
        )
        .unwrap();
        assert_eq!((x, y), (Vec3::X, Vec3::Y));
        assert!(near(o, Point3::new(0.0, 0.0, 2.0)), "{o:?}");

        let tilt = 1e-8;
        let steep = Vec3::new(0.0, tilt, (1.0 - tilt * tilt).sqrt());
        for dir in [Vec3::Z, -Vec3::Z, steep] {
            assert_eq!(
                plane_onto_line(Point3::ZERO, Vec3::X, Vec3::Y, at, dir),
                None
            );
        }
        assert_eq!(
            plane_onto_line(
                Point3::new(f64::NAN, 0.0, 0.0),
                Vec3::X,
                Vec3::Y,
                at,
                Vec3::X
            ),
            None
        );
    }

    #[test]
    fn a_rigid_motion_is_regular_and_a_flattening_is_not() {
        use crate::geom::certified::Verdict;
        let turn = Transform::from_axes(
            Vec3::new(0.6, 0.8, 0.0),
            Vec3::new(-0.8, 0.6, 0.0),
            Vec3::Z,
            Vec3::new(1.0, 2.0, 3.0),
        );
        assert_eq!(turn.is_regular(1e-9), Verdict::Yes);
        // Scaled by 2, 3, 4: conditioning 0.5; the lower bound proves 24 / sqrt(29 * 244)
        // = 0.285, the rows' lengths cap it at 2 / 4.
        let stretch = Transform::from_axes(
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::new(0.0, 0.0, 4.0),
            Vec3::ZERO,
        );
        assert_eq!(stretch.is_regular(0.28), Verdict::Yes);
        assert_eq!(stretch.is_regular(0.29), Verdict::Undecided);
        assert_eq!(stretch.is_regular(0.5), Verdict::Undecided);
        assert_eq!(stretch.is_regular(0.51), Verdict::No);
        // The identity's bound is 1 / 3 exactly: not proved above it.
        assert_eq!(
            Transform::IDENTITY.is_regular(1.0 / 3.0),
            Verdict::Undecided
        );
        // Every product of its determinant is exactly 0: proved singular.
        let flat = Transform::from_axes(Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0), Vec3::ZERO);
        assert_eq!(flat.is_regular(0.0), Verdict::No);
        assert_eq!(flat.is_regular(1e-9), Verdict::No);
        // Nearly flat: a determinant of 1e-300 rounds relatively, so it is proved non-zero.
        let thin = Transform::from_axes(Vec3::X, Vec3::Y, Vec3::new(0.3, 0.7, 1e-300), Vec3::ZERO);
        assert_eq!(thin.is_regular(0.0), Verdict::Yes);
        let mut nan = Transform::IDENTITY;
        nan.m[3][0] = f64::NAN;
        assert_eq!(nan.is_regular(0.0), Verdict::No);
        let mut projective = Transform::IDENTITY;
        projective.m[0][3] = 1.0;
        assert_eq!(projective.is_regular(0.0), Verdict::No);
        let mut zero_row = Transform::IDENTITY;
        zero_row.m[1] = [0.0; 4];
        assert_eq!(zero_row.is_regular(0.0), Verdict::No);
    }

    /// A map that flattens one direction against the others is not regular however its
    /// determinant compares with its rows' lengths (each row's scale apart, `(1e-300, 1, 1)`
    /// was proved regular); one that flattens by less than the ratio is.
    #[test]
    fn a_flattening_against_the_other_directions_is_refused() {
        use crate::geom::certified::Verdict;
        let diag = |a: f64, b: f64, c: f64| {
            Transform::from_axes(
                Vec3::new(a, 0.0, 0.0),
                Vec3::new(0.0, b, 0.0),
                Vec3::new(0.0, 0.0, c),
                Vec3::ZERO,
            )
        };
        assert_eq!(diag(1e-300, 1.0, 1.0).is_regular(1e-9), Verdict::No);
        assert_eq!(diag(1.0, 1e-10, 1.0).is_regular(1e-9), Verdict::No);
        assert_eq!(diag(1.0, 1.0, 1e-5).is_regular(1e-9), Verdict::Yes);
        // A row spanning more than 2^1022: the scaling flushes its small entry and the other
        // rows' products underflow; never a wrong answer (conditioning about 1e-300).
        let wide =
            Transform::from_axes(Vec3::new(1e300, 1e-300, 0.0), Vec3::Y, Vec3::Z, Vec3::ZERO);
        assert_eq!(wide.is_regular(1e-9), Verdict::No);
        assert_ne!(wide.is_regular(0.0), Verdict::No);
    }

    /// A uniform scale is regular however small or large, subnormal included: its
    /// conditioning is 1, which no underflow or overflow of the products may hide (a
    /// subnormal scale was `Undecided`: its row scale overflowed).
    #[test]
    fn a_tiny_or_huge_uniform_scale_is_regular() {
        for s in [1e-110, 1e110, 1e-300, 1e300, 1e-310, f64::from_bits(1)] {
            let mut m = Transform::IDENTITY;
            for (i, row) in m.m.iter_mut().enumerate().take(3) {
                row[i] = s;
            }
            assert_eq!(
                m.is_regular(1e-9),
                crate::geom::certified::Verdict::Yes,
                "{s}"
            );
        }
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn constants_match_upstream_literals() {
        // Upstream SmMath.h literals round to the std constants bit for bit.
        assert_eq!(PI, 3.1415926535897932384626433832795028841971693993751);
        assert_eq!(HALF_PI, 1.5707963267948965192313216916397514420985846996875);
        assert_eq!(TWO_PI, 6.2831853071795864769252867665590057683943387987502);
    }

    #[test]
    fn dot_cross_length() {
        let a = Vec3::new(1.0, 2.0, 3.0);
        let b = Vec3::new(-4.0, 5.0, 0.5);
        assert_eq!(a.dot(b), -4.0 + 10.0 + 1.5);
        assert_eq!(
            a.cross(b),
            Vec3::new(2.0 * 0.5 - 3.0 * 5.0, 3.0 * -4.0 - 0.5, 5.0 + 8.0)
        );
        assert_eq!(Vec3::X.cross(Vec3::Y), Vec3::Z);
        assert_eq!(Vec3::new(3.0, 4.0, 12.0).length(), 13.0);
        assert_eq!(a.cross(b).dot(a), 0.0);
    }

    #[test]
    fn transform_point_vector_concat() {
        let rot_z = Transform::from_axes(Vec3::Y, -Vec3::X, Vec3::Z, Vec3::ZERO);
        let tr = Transform::translation(Vec3::new(1.0, 2.0, 3.0));
        let p = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(rot_z.transform_point(p), Vec3::new(0.0, 1.0, 0.0));
        // concat applies self first, then the argument.
        let both = rot_z.concat(&tr);
        assert_eq!(both.transform_point(p), Vec3::new(1.0, 3.0, 3.0));
        assert_eq!(both.transform_vector(p), Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(Transform::IDENTITY.concat(&both), both);
        assert_eq!(Transform::default(), Transform::IDENTITY);
    }

    #[test]
    fn pivot_displacement_makes_a_turn_about_the_origin_a_turn_about_the_pivot() {
        let rot_z = Transform::from_axes(Vec3::Y, -Vec3::X, Vec3::Z, Vec3::ZERO);
        let pivot = Vec3::new(0.0, 10.0, 0.0);
        let d = rot_z.pivot_displacement(pivot);
        assert_eq!(d, Vec3::new(10.0, 10.0, 0.0));
        // The pivot stays where it is under the turn followed by the displacement.
        assert_eq!(rot_z.transform_vector(pivot) + d, pivot);
        // No turn, no displacement; a translation in the map is not read as a turn.
        assert_eq!(Transform::IDENTITY.pivot_displacement(pivot), Vec3::ZERO);
        let tr = Transform::translation(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(tr.pivot_displacement(pivot), Vec3::ZERO);
    }

    #[test]
    fn centroid_and_mean_radius_uses_the_arithmetic_mean_radius() {
        let points = [
            Point2::new(0.0, 0.0),
            Point2::new(6.0, 0.0),
            Point2::new(0.0, 6.0),
        ];
        let summary = centroid_and_mean_radius(&points).unwrap();
        assert_eq!(summary.centroid, Point2::new(2.0, 2.0));
        let expected = (2.0 * 2.0_f64.sqrt() + 4.0 * 5.0_f64.sqrt()) / 3.0;
        assert!((summary.mean_distance - expected).abs() <= 2.0 * f64::EPSILON * expected);
        assert_ne!(
            summary.mean_distance, 4.0,
            "the RMS radius is not the mean radius"
        );

        let moved = [
            Point2::new(0.0, 0.0),
            Point2::new(6.0, 0.0),
            Point2::new(0.0, 12.0),
        ];
        let moved_summary = centroid_and_mean_radius(&moved).unwrap();
        assert_eq!(moved_summary.centroid, Point2::new(2.0, 4.0));
        let moved_expected =
            (2.0 * 5.0_f64.sqrt() + 4.0 * 2.0_f64.sqrt() + 2.0 * 17.0_f64.sqrt()) / 3.0;
        assert!(
            (moved_summary.mean_distance - moved_expected).abs()
                <= 2.0 * f64::EPSILON * moved_expected
        );
    }

    #[test]
    fn centroid_and_mean_radius_accepts_single_and_duplicate_points() {
        let one = Point2::new(3.0, -4.0);
        assert_eq!(
            centroid_and_mean_radius(&[one]).unwrap(),
            PointSetSummary {
                centroid: one,
                mean_distance: 0.0,
            }
        );
        assert_eq!(
            centroid_and_mean_radius(&[one, one, one]).unwrap(),
            PointSetSummary {
                centroid: one,
                mean_distance: 0.0,
            }
        );
    }

    #[test]
    fn centroid_and_mean_radius_refuses_empty_non_finite_and_overflowing_sets() {
        assert!(centroid_and_mean_radius(&[]).is_err());
        assert!(centroid_and_mean_radius(&[Point2::new(f64::NAN, 0.0)]).is_err());
        assert!(centroid_and_mean_radius(&[Point2::new(0.0, f64::INFINITY)]).is_err());
        assert!(centroid_and_mean_radius(&[
            Point2::new(f64::MAX, 0.0),
            Point2::new(f64::MAX, 0.0),
        ])
        .is_err());
        assert!(centroid_and_mean_radius(&[
            Point2::new(-f64::MAX, 0.0),
            Point2::new(f64::MAX, 0.0),
        ])
        .is_err());
    }

    /// A piece running along its line has the region on the line's left, one running against it
    /// on its right; a piece off the line, a line or piece with no length and bad numbers give
    /// none.
    #[test]
    fn a_piece_on_a_line_tells_the_side_its_region_is_on() {
        let (p, q) = ([0.0, 1.0], [0.0, 21.0]);
        assert_eq!(
            left_side_along_line_2d([0.0, 5.0], [0.0, 9.0], p, q, 1e-9),
            Some(true)
        );
        assert_eq!(
            left_side_along_line_2d([0.0, 9.0], [0.0, 5.0], p, q, 1e-9),
            Some(false)
        );
        // Past the line's ends, on its carrier, still on it.
        assert_eq!(
            left_side_along_line_2d([0.0, 30.0], [0.0, 25.0], p, q, 1e-9),
            Some(false)
        );
        assert_eq!(
            left_side_along_line_2d([1e-6, 5.0], [0.0, 9.0], p, q, 1e-9),
            None
        );
        assert_eq!(
            left_side_along_line_2d([0.0, 5.0], [0.0, 5.0], p, q, 1e-9),
            None
        );
        assert_eq!(
            left_side_along_line_2d([0.0, 5.0], [0.0, 9.0], p, p, 1e-9),
            None
        );
        assert_eq!(
            left_side_along_line_2d([0.0, 5.0], [0.0, 9.0], p, q, f64::NAN),
            None
        );
        assert_eq!(
            left_side_along_line_2d([f64::NAN, 5.0], [0.0, 9.0], p, q, 1e-9),
            None
        );
        assert_eq!(distance_2d([1.0, 1.0], [4.0, 5.0]), 5.0);
        // A short line far from the origin tells the same side as at the origin.
        for x in [0.0, 5e5] {
            let (p, q) = ([x, 0.0], [x, 4e-4]);
            assert_eq!(
                left_side_along_line_2d([x, 1e-4], [x, 3e-4], p, q, 1e-9),
                Some(true),
                "{x}"
            );
            assert_eq!(
                left_side_along_line_2d([x, 3e-4], [x, 1e-4], p, q, 1e-9),
                Some(false),
                "{x}"
            );
        }
    }

    /// A counter-clockwise arc piece has the region inside its circle, a clockwise one outside;
    /// a piece on another circle, with no sweep or bad numbers gives none.
    #[test]
    fn an_arc_piece_tells_whether_its_region_is_inside_the_circle() {
        let c = [0.0, 19.4];
        assert_eq!(
            left_side_inside_circle_2d(c, 3.04, 1.2, c, 3.04, 1e-9),
            Some(true)
        );
        assert_eq!(
            left_side_inside_circle_2d(c, 3.04, -1.2, c, 3.04, 1e-9),
            Some(false)
        );
        assert_eq!(
            left_side_inside_circle_2d([0.0, 20.0], 3.04, 1.2, c, 3.04, 1e-9),
            None
        );
        assert_eq!(
            left_side_inside_circle_2d(c, 3.05, 1.2, c, 3.04, 1e-9),
            None
        );
        assert_eq!(
            left_side_inside_circle_2d(c, 3.04, 0.0, c, 3.04, 1e-9),
            None
        );
        assert_eq!(
            left_side_inside_circle_2d(c, 3.04, f64::NAN, c, 3.04, 1e-9),
            None
        );
    }

    /// Two circles of radius 10 with centres 15 apart cross at (7.5, +-6.61): the piece of each
    /// inside the other is the shorter and faces the other's centre. A small circle mostly inside
    /// a large one has its longer piece inside, so its shorter piece faces away. No direction, no
    /// piece.
    #[test]
    fn the_shorter_piece_of_a_crossed_circle_faces_the_crossings() {
        let y = (100.0_f64 - 56.25).sqrt();
        assert_eq!(
            shorter_piece_middle_2d([0.0, 0.0], 10.0, [15.0, 0.0], [7.5, y]),
            Some([10.0, 0.0])
        );
        assert_eq!(
            shorter_piece_middle_2d([15.0, 0.0], 10.0, [0.0, 0.0], [7.5, -y]),
            Some([5.0, 0.0])
        );
        // Radius 3 about (8, 0) crosses radius 10 about the origin at x = 155/16, past its centre.
        let x = (100.0 - 9.0 + 64.0) / 16.0;
        let h = (100.0_f64 - x * x).sqrt();
        assert!(x < 10.0);
        assert_eq!(
            shorter_piece_middle_2d([8.0, 0.0], 3.0, [0.0, 0.0], [x, h]),
            Some([11.0, 0.0])
        );
        assert_eq!(
            shorter_piece_middle_2d([1.0, 2.0], 3.0, [1.0, 2.0], [4.0, 2.0]),
            None
        );
    }

    /// Short lines along a circle, as a curve drawn as its chords is, give its centre and radius:
    /// a quarter of a fillet in 1000 lines, a whole circle in 64, a slight bend of a big arc,
    /// three lines, and pieces in any order. Lines along an ellipse give none, nor do a few lines
    /// meeting at corners that lie on one circle (two lines, three sides of a rectangle, a
    /// square), a bad tolerance or an end that is not finite.
    #[test]
    fn short_lines_on_a_circle_give_its_centre_and_radius() {
        use core::f64::consts::{FRAC_PI_2, PI, TAU};
        let centre = [127.0, 183.0];
        let lines = |at: &dyn Fn(f64) -> [f64; 2], from: f64, to: f64, n: usize| {
            let t = |i: usize| from + (to - from) * i as f64 / n as f64;
            (0..n).map(|i| [at(t(i)), at(t(i + 1))]).collect::<Vec<_>>()
        };
        let ellipse = |rx: f64, ry: f64| {
            move |t: f64| {
                let (s, c) = det::sin_cos(t);
                [centre[0] + rx * c, centre[1] + ry * s]
            }
        };
        let circle = |r: f64| ellipse(r, r);
        let mut reordered = lines(&circle(2.0), 0.0, PI, 40);
        reordered.reverse();
        reordered.swap(3, 17);
        for (path, r) in [
            (lines(&circle(2.0), FRAC_PI_2, PI, 1000), 2.0),
            (lines(&circle(2.0), 0.0, TAU, 64), 2.0),
            (lines(&circle(500.0), 0.0, 0.1, 50), 500.0),
            (lines(&circle(2.0), 0.0, FRAC_PI_2, 3), 2.0),
            (reordered, 2.0),
        ] {
            let found = lines_on_circle_2d(&path, 1e-6);
            assert!(
                found.is_some_and(
                    |(c, radius)| distance_2d(c, centre) < 1e-6 && (radius - r).abs() < 1e-6
                ),
                "{found:?} for {} lines of radius {r}",
                path.len()
            );
        }
        // An end may lie off the circle by `tol` times one more than the span between the first
        // end and the one furthest from it: 1e-6 * (1 + 2 * sqrt(2)), about 3.83e-6, for a
        // quarter of radius 2. One end of the 100 is pushed out by a little less, then more.
        for (by, fits) in [(3.7e-6, true), (3.9e-6, false)] {
            let mut path = lines(&circle(2.0), 0.0, FRAC_PI_2, 100);
            let (s, c) = det::sin_cos(FRAC_PI_2 * 0.2);
            path[20][0] = [centre[0] + (2.0 + by) * c, centre[1] + (2.0 + by) * s];
            assert_eq!(
                lines_on_circle_2d(&path, 1e-6).is_some(),
                fits,
                "pushed out by {by}"
            );
        }
        let corners = |at: &[[f64; 2]]| at.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>();
        let quarter = lines(&circle(2.0), 0.0, FRAC_PI_2, 100);
        let mut bad_end = quarter.clone();
        bad_end[50][1][0] = f64::NAN;
        for (path, tol) in [
            (lines(&ellipse(2.0, 1.9), 0.0, FRAC_PI_2, 100), 1e-6),
            (corners(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]), 1e-6),
            (
                corners(&[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0]]),
                1e-6,
            ),
            (
                corners(&[
                    [0.0, 0.0],
                    [10.0, 0.0],
                    [10.0, 10.0],
                    [0.0, 10.0],
                    [0.0, 0.0],
                ]),
                1e-6,
            ),
            (lines(&circle(2.0), 0.0, FRAC_PI_2, 2), 1e-6),
            (quarter.clone(), f64::NAN),
            (quarter, -1e-6),
            (bad_end, 1e-6),
        ] {
            assert_eq!(
                lines_on_circle_2d(&path, tol),
                None,
                "{path:?} within {tol}"
            );
        }
    }

    #[test]
    fn vec2_basics() {
        let a = Vec2::new(3.0, 4.0);
        assert_eq!(a.length(), 5.0);
        assert_eq!((a - a + a * 2.0).dot(-a), -50.0);
    }
}

/// cad-geom's placement maths against the kernel code it came from (kept here verbatim as the
/// oracle): bit-identical results and the same refusals on random and edge-case inputs.
#[cfg(test)]
mod cad_geom_pins {
    use super::*;

    /// The bits of `x`, every NaN alike: Rust promises no NaN's sign or payload (LLVM may swap
    /// the operands of `+` and `*`), so equal results are equal values with NaN as one value.
    trait Canon {
        fn canon(self) -> u64;
    }

    impl Canon for f64 {
        // Not inlined, and the value behind a black box: what is compared is the value the code
        // under test returned, never one the optimiser reasons about across the call.
        #[inline(never)]
        fn canon(self) -> u64 {
            let x = std::hint::black_box(self);
            if x.is_nan() {
                u64::MAX
            } else {
                x.to_bits()
            }
        }
    }

    /// The kernel's code before it called cad-geom, verbatim on its own types.
    mod before {
        use super::{Point3, Transform, Vec3};
        use crate::math::det;

        pub fn triple_product(a: Vec3, b: Vec3, c: Vec3) -> f64 {
            a.x * ((b.y * c.z) - (b.z * c.y))
                + a.y * ((b.z * c.x) - (b.x * c.z))
                + a.z * ((b.x * c.y) - (b.y * c.x))
        }

        pub fn linear_determinant(t: &Transform) -> f64 {
            triple_product(t.x_axis(), t.y_axis(), t.z_axis())
        }

        pub fn concat(a: &Transform, next: &Transform) -> Transform {
            let mut r = [[0.0; 4]; 4];
            for (r_row, a_row) in r.iter_mut().zip(a.m.iter()) {
                for (a_val, b_row) in a_row.iter().zip(next.m.iter()) {
                    for (r_val, b_val) in r_row.iter_mut().zip(b_row.iter()) {
                        *r_val += a_val * b_val;
                    }
                }
            }
            Transform { m: r }
        }

        pub fn transform_point(t: &Transform, p: Point3) -> Point3 {
            let (tx, ty, tz, td) = (t.x_axis(), t.y_axis(), t.z_axis(), t.translation_part());
            Vec3::new(
                td.x + p.x * tx.x + p.y * ty.x + p.z * tz.x,
                td.y + p.x * tx.y + p.y * ty.y + p.z * tz.y,
                td.z + p.x * tx.z + p.y * ty.z + p.z * tz.z,
            )
        }

        pub fn translation_between(from: Point3, to: Point3) -> Option<Transform> {
            let displacement = to - from;
            if !displacement.to_array().into_iter().all(f64::is_finite) {
                return None;
            }
            Some(Transform::translation(displacement))
        }

        pub fn distance_along(p: Vec3, origin: Vec3, direction: Vec3) -> f64 {
            (p - origin).dot(direction)
        }

        fn finite(v: &[f64]) -> bool {
            v.iter().all(|x| x.is_finite())
        }

        /// `sm_sqrt` before it called cad-geom.
        pub fn sm_sqrt(x: f64) -> f64 {
            if x <= 0.0 {
                0.0
            } else {
                det::sqrt(x)
            }
        }

        pub fn length_squared(v: Vec3) -> f64 {
            (v.x * v.x) + (v.y * v.y) + (v.z * v.z)
        }

        pub fn max_dimension(v: Vec3) -> f64 {
            let mut d = if v.x.abs() > v.y.abs() {
                v.x.abs()
            } else {
                v.y.abs()
            };
            if v.z.abs() > d {
                d = v.z.abs();
            }
            d
        }

        pub fn cross(a: Vec3, o: Vec3) -> Vec3 {
            Vec3::new(
                (a.y * o.z) - (a.z * o.y),
                (a.z * o.x) - (a.x * o.z),
                (a.x * o.y) - (a.y * o.x),
            )
        }

        fn unitize_nonzero(v: Vec3, len_sq: f64) -> Vec3 {
            if (len_sq - 1.0).abs() > 1.0e-24 {
                let len = sm_sqrt(len_sq);
                Vec3::new(v.x / len, v.y / len, v.z / len)
            } else {
                v
            }
        }

        pub fn unitize(v: Vec3) -> Option<Vec3> {
            let len_sq = length_squared(v);
            if len_sq < 1.0e-24 {
                return None;
            }
            Some(unitize_nonzero(v, len_sq))
        }

        pub fn length_and_unit(v: Vec3) -> Option<(f64, Vec3)> {
            let finite = v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
            let scale = max_dimension(v);
            if !(finite && scale > 0.0) {
                return None;
            }
            let scaled = v / scale;
            let len_sq = length_squared(scaled);
            Some((scale * sm_sqrt(len_sq), unitize_nonzero(scaled, len_sq)))
        }

        fn about(fixed: Point3, x: Vec3, y: Vec3, z: Vec3) -> Transform {
            let image = x * fixed.x + y * fixed.y + z * fixed.z;
            Transform::from_axes(x, y, z, fixed - image)
        }

        fn finite3(v: Vec3) -> bool {
            v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
        }

        /// `Err(true)` for numbers not finite, `Err(false)` for an axis of no length.
        pub fn rotation(point: Point3, axis: Vec3, angle: f64) -> Result<Transform, bool> {
            if !(finite3(point) && finite3(axis) && angle.is_finite()) {
                return Err(true);
            }
            let k = unitize(axis).ok_or(false)?;
            let (s, c) = det::sin_cos(angle);
            let v = 1.0 - c;
            let (x, y, z) = (k.x, k.y, k.z);
            Ok(about(
                point,
                Vec3::new(c + x * x * v, x * y * v + z * s, x * z * v - y * s),
                Vec3::new(x * y * v - z * s, c + y * y * v, y * z * v + x * s),
                Vec3::new(x * z * v + y * s, y * z * v - x * s, c + z * z * v),
            ))
        }

        pub fn frame_axes(d: Vec3, v: Vec3) -> Option<[Vec3; 2]> {
            if !(finite3(d) && finite3(v)) {
                return None;
            }
            let (_, d) = length_and_unit(d)?;
            let (_, v) = length_and_unit(v)?;
            let (square, y) = length_and_unit(v - d * v.dot(d))?;
            if square <= 16.0 * f64::EPSILON {
                return None;
            }
            let (_, x) = length_and_unit(cross(y, d))?;
            Some([x, cross(d, x)])
        }

        /// solidcore-ops' `then` before it called cad-geom.
        pub fn then(first: &[[f64; 4]; 4], second: &[[f64; 4]; 4]) -> Option<[[f64; 4]; 4]> {
            if !finite(first.as_flattened()) || !finite(second.as_flattened()) {
                return None;
            }
            let both = concat(&Transform { m: *first }, &Transform { m: *second }).m;
            finite(both.as_flattened()).then_some(both)
        }

        /// solidcore-ops' `translation` before it called cad-geom.
        pub fn translation(by: [f64; 3]) -> Option<[[f64; 4]; 4]> {
            finite(&by).then(|| Transform::translation(Vec3::new(by[0], by[1], by[2])).m)
        }

        /// solidcore-ops' `translated_point` before it called cad-geom.
        pub fn translated_point(point: [f64; 3], by: [f64; 3]) -> [f64; 3] {
            (Vec3::new(point[0], point[1], point[2]) + Vec3::new(by[0], by[1], by[2])).to_array()
        }
    }

    /// A small deterministic generator (`SplitMix64`).
    struct Gen(u64);

    impl Gen {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        /// A number: mostly ordinary sizes, often an edge case (zeros of both signs, the
        /// smallest and largest doubles, subnormals, infinities, NaN, near-equal pairs' parts).
        fn f(&mut self) -> f64 {
            const EDGE: [f64; 14] = [
                0.0,
                -0.0,
                1.0,
                -1.0,
                1e-300,
                -1e-300,
                5e-324,
                f64::MIN_POSITIVE,
                1e300,
                -1e300,
                f64::MAX,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NAN,
            ];
            let r = self.next();
            match r % 8 {
                0 => EDGE[(r >> 8) as usize % EDGE.len()],
                1 => f64::from_bits(self.next()),
                2 => 1.0 + ((r >> 11) as f64 / (1u64 << 53) as f64) * 1e-12,
                _ => {
                    const SCALE: [f64; 13] = [
                        1e-6, 1e-5, 1e-4, 1e-3, 1e-2, 1e-1, 1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6,
                    ];
                    ((r >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * SCALE[((r >> 3) % 13) as usize]
                }
            }
        }

        fn v(&mut self) -> [f64; 3] {
            [self.f(), self.f(), self.f()]
        }

        /// A map: often a near-rigid one (rows nearly parallel when asked), else random numbers.
        fn m(&mut self) -> [[f64; 4]; 4] {
            let mut m = [[0.0; 4]; 4];
            for row in &mut m {
                *row = [self.f(), self.f(), self.f(), self.f()];
            }
            if self.next() % 3 == 0 {
                // near-parallel axes: the second and third rows a hair off the first
                m[1] = [m[0][0], m[0][1] * (1.0 + 1e-15), m[0][2], 0.0];
                m[2] = [m[0][0] * (1.0 - 1e-15), m[0][1], m[0][2], 0.0];
                m[0][3] = 0.0;
                m[3][3] = 1.0;
            }
            m
        }
    }

    fn bits3(v: [f64; 3]) -> [u64; 3] {
        v.map(Canon::canon)
    }

    fn bits16(m: [[f64; 4]; 4]) -> [[u64; 4]; 4] {
        m.map(|r| r.map(Canon::canon))
    }

    const N: usize = 20_000;

    #[test]
    fn cad_geom_placement_maths_is_bit_identical_to_the_kernels() {
        let mut g = Gen(0x5EED_CAD6);
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        for _ in 0..N {
            let (a, b, c) = (g.v(), g.v(), g.v());
            assert_eq!(
                cad_geom::vector::triple_product(a, b, c).canon(),
                before::triple_product(v(a), v(b), v(c)).canon(),
                "{a:?} {b:?} {c:?}"
            );
            assert_eq!(
                cad_geom::vector::distance_along(a, b, c).canon(),
                before::distance_along(v(a), v(b), v(c)).canon(),
                "{a:?} {b:?} {c:?}"
            );
            assert_eq!(
                bits3(cad_geom::affine::translated_point(a, b)),
                bits3(before::translated_point(a, b))
            );
            assert_eq!(
                cad_geom::affine::translation(a).ok().map(bits16),
                before::translation(a).map(bits16),
                "{a:?}"
            );
            assert_eq!(
                cad_geom::affine::translation_between(a, b).ok().map(bits16),
                before::translation_between(v(a), v(b)).map(|t| bits16(t.m)),
                "{a:?} {b:?}"
            );
            let (m, n) = (g.m(), g.m());
            let (tm, tn) = (Transform { m }, Transform { m: n });
            assert_eq!(
                cad_geom::affine::linear_determinant(&m).canon(),
                before::linear_determinant(&tm).canon(),
                "{m:?}"
            );
            assert_eq!(
                bits16(cad_geom::affine::concat(&m, &n)),
                bits16(before::concat(&tm, &tn).m),
                "{m:?} {n:?}"
            );
            assert_eq!(
                cad_geom::affine::then(&m, &n).ok().map(bits16),
                before::then(&m, &n).map(bits16),
                "{m:?} {n:?}"
            );
            assert_eq!(
                bits3(cad_geom::affine::apply_point(&m, a)),
                bits3(before::transform_point(&tm, v(a)).to_array()),
                "{m:?} {a:?}"
            );
            // The kernel's own entry points, now over cad-geom, answer as before too.
            assert_eq!(
                tm.linear_determinant().canon(),
                before::linear_determinant(&tm).canon()
            );
            assert_eq!(bits16(tm.concat(&tn).m), bits16(before::concat(&tm, &tn).m));
            assert_eq!(
                bits3(tm.transform_point(v(a)).to_array()),
                bits3(before::transform_point(&tm, v(a)).to_array())
            );
            assert_eq!(
                v(a).triple_product(v(b), v(c)).canon(),
                before::triple_product(v(a), v(b), v(c)).canon()
            );
            assert_eq!(
                v(a).distance_along(v(b), v(c)).canon(),
                before::distance_along(v(a), v(b), v(c)).canon()
            );
            assert_eq!(
                Transform::translation_between(v(a), v(b))
                    .ok()
                    .map(|t| bits16(t.m)),
                before::translation_between(v(a), v(b)).map(|t| bits16(t.m))
            );
        }
    }

    /// Slice 2: lengths, units, cross products, turns and frames, against the kernel's code.
    #[test]
    fn cad_geom_units_turns_and_frames_are_bit_identical_to_the_kernels() {
        let mut g = Gen(0x00F4_A3E5);
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let opt3 = |o: Option<Vec3>| o.map(|p| bits3(p.to_array()));
        for _ in 0..N {
            let (a, b, c) = (g.v(), g.v(), g.v());
            // near-parallel pairs, for frames
            let b = if g.next() % 4 == 0 {
                [a[0] * (1.0 + 1e-15), a[1], a[2] * (1.0 - 1e-15)]
            } else {
                b
            };
            let x = g.f();
            assert_eq!(
                cad_geom::vector::non_negative_sqrt(x).canon(),
                before::sm_sqrt(x).canon(),
                "{x}"
            );
            assert_eq!(
                crate::geom::vector3d::sqrt(x).canon(),
                before::sm_sqrt(x).canon(),
                "{x}"
            );
            assert_eq!(
                cad_geom::vector::length_squared(a).canon(),
                before::length_squared(v(a)).canon()
            );
            assert_eq!(
                cad_geom::vector::max_dimension(a).canon(),
                before::max_dimension(v(a)).canon()
            );
            assert_eq!(
                bits3(cad_geom::vector::cross(a, b)),
                bits3(before::cross(v(a), v(b)).to_array())
            );
            assert_eq!(
                bits3(v(a).cross(v(b)).to_array()),
                bits3(before::cross(v(a), v(b)).to_array())
            );
            assert_eq!(
                cad_geom::vector::unit(a).map(bits3),
                opt3(before::unitize(v(a))),
                "{a:?}"
            );
            assert_eq!(
                v(a).unitize().ok().map(|p| bits3(p.to_array())),
                opt3(before::unitize(v(a))),
                "{a:?}"
            );
            let lu = |o: Option<(f64, Vec3)>| o.map(|(l, p)| (l.canon(), bits3(p.to_array())));
            assert_eq!(
                cad_geom::vector::length_and_unit(a).map(|(l, p)| (l.canon(), bits3(p))),
                lu(before::length_and_unit(v(a))),
                "{a:?}"
            );
            assert_eq!(
                lu(v(a).length_and_unit()),
                lu(before::length_and_unit(v(a))),
                "{a:?}"
            );
            assert_eq!(
                cad_geom::affine::directed_unit(a).map(bits3),
                before::length_and_unit(v(a)).map(|(_, p)| bits3(p.to_array()))
            );
            let angle = g.f();
            let old = before::rotation(v(c), v(a), angle);
            let new = cad_geom::affine::rotation(c, a, angle);
            match (&new, &old) {
                (Ok(m), Ok(t)) => assert_eq!(bits16(*m), bits16(t.m), "{c:?} {a:?} {angle}"),
                (Err(cad_geom::affine::TurnRefused::NotFinite), Err(true))
                | (Err(cad_geom::affine::TurnRefused::NoAxis), Err(false)) => {}
                _ => panic!("{c:?} {a:?} {angle}: {new:?} vs {old:?}"),
            }
            assert_eq!(
                Transform::rotation(v(c), v(a), angle)
                    .ok()
                    .map(|t| bits16(t.m)),
                old.ok().map(|t| bits16(t.m))
            );
            let fa =
                |o: Option<[Vec3; 2]>| o.map(|[p, q]| [bits3(p.to_array()), bits3(q.to_array())]);
            assert_eq!(
                cad_geom::affine::frame_axes(a, b).map(|[p, q]| [bits3(p), bits3(q)]),
                fa(before::frame_axes(v(a), v(b))),
                "{a:?} {b:?}"
            );
            assert_eq!(
                fa(Transform::frame_axes(v(a), v(b))),
                fa(before::frame_axes(v(a), v(b))),
                "{a:?} {b:?}"
            );
        }
    }

    /// Slice 3's kernel code from before it called cad-geom, verbatim.
    #[allow(clippy::all, clippy::pedantic)]
    mod before3 {
        use crate::math::finite3;
        use crate::math::{Point3, Vec3};

        pub fn diff_products_sign(a1: f64, b1: f64, a2: f64, b2: f64) -> Option<i32> {
            fn product_key(a: f64, b: f64) -> (i32, (i32, u128)) {
                let (sa, ea) = significand_exponent(a);
                let (sb, eb) = significand_exponent(b);
                let product = u128::from(sa) * u128::from(sb);
                if product == 0 {
                    return (0, (0, 0));
                }
                let sign = if a.is_sign_negative() == b.is_sign_negative() {
                    1
                } else {
                    -1
                };
                // Nonzero u128 has 0..=127 leading zeros, so the shift cannot overflow.
                let shift = product.leading_zeros();
                (sign, (ea + eb + 127 - shift as i32, product << shift))
            }

            if ![a1, b1, a2, b2].into_iter().all(f64::is_finite) {
                return None;
            }

            let (s1, p1) = product_key(a1, b1);
            let (s2, p2) = product_key(a2, b2);
            Some(match s1.cmp(&s2) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Greater => 1,
                std::cmp::Ordering::Equal => match p1.cmp(&p2) {
                    std::cmp::Ordering::Less => -s1,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => s1,
                },
            })
        }

        pub fn significand_exponent(value: f64) -> (u64, i32) {
            let bits = value.to_bits();
            let fraction = bits & ((1_u64 << 52) - 1);
            let exponent = ((bits >> 52) & 0x7ff) as i32;
            if exponent == 0 {
                (fraction, -1074)
            } else {
                (fraction | (1_u64 << 52), exponent - 1075)
            }
        }

        struct RectangleFrame {
            edge: [f64; 2],
            cursor: [f64; 2],
            normal: [f64; 2],
            length: f64,
            height: f64,
        }

        fn rectangle_frame(a: [f64; 2], b: [f64; 2], h: [f64; 2]) -> Option<RectangleFrame> {
            if !a.iter().chain(&b).chain(&h).all(|v| v.is_finite()) {
                return None;
            }
            let ([ax, ay], [bx, by], [hx, hy]) = (a, b, h);
            let (dx, dy, vx, vy) = (bx - ax, by - ay, hx - ax, hy - ay);
            let length = crate::math::det::hypot(dx, dy);
            if !(length.is_finite() && length > 0.0 && vx.is_finite() && vy.is_finite()) {
                return None;
            }
            let (nx, ny) = (-dy / length, dx / length);
            let height = nx * vx + ny * vy;
            height.is_finite().then_some(RectangleFrame {
                edge: [dx, dy],
                cursor: [vx, vy],
                normal: [nx, ny],
                length,
                height,
            })
        }

        pub fn plane_onto_line(
            origin: Point3,
            x: Vec3,
            y: Vec3,
            at: Point3,
            dir: Vec3,
        ) -> Option<(Point3, Vec3, Vec3)> {
            if ![origin, x, y, at, dir].into_iter().all(finite3) {
                return None;
            }
            let n = x.cross(y);
            let along = n - dir * dir.dot(n);
            if along.length() <= 1e-6 {
                return None;
            }
            let to = along.unitize().ok()?;
            let k = n.cross(to);
            let (sin, cos) = (k.length(), n.dot(to));
            let (x, y) = match k.unitize() {
                Ok(k) if sin > 1e-12 => {
                    let tilt = |v: Vec3| v * cos + k.cross(v) * sin + k * (k.dot(v) * (1.0 - cos));
                    (tilt(x), tilt(y))
                }
                _ => (x, y),
            };
            Some((origin - to * to.dot(origin - at), x, y))
        }

        pub fn rect_of_aspect(
            bl: Point3,
            br: Point3,
            top_left: Option<Point3>,
            normal: Vec3,
            aspect: f64,
        ) -> Option<[Point3; 4]> {
            let along = br - bl;
            let up = match top_left {
                Some(tl) => tl - bl,
                None => normal.cross(along) * aspect,
            };
            let (width, height) = (along.length(), up.length());
            let ok = width > 1e-9
                && height > 1e-9
                && width.is_finite()
                && height.is_finite()
                && along.cross(up).length() > 1e-6 * width * height;
            if !ok {
                return None;
            }
            Some([bl, br, br + up, bl + up])
        }

        pub fn rectangle_corner(
            [ax, ay]: [f64; 2],
            [hx, hy]: [f64; 2],
            centered: bool,
            square: bool,
            width: Option<f64>,
            height: Option<f64>,
        ) -> Option<[f64; 2]> {
            if ![ax, ay, hx, hy].iter().all(|v| v.is_finite())
                || !width
                    .into_iter()
                    .chain(height)
                    .all(|v| v.is_finite() && v > 0.0)
            {
                return None;
            }
            let (dx, dy) = (hx - ax, hy - ay);
            if !(dx.is_finite() && dy.is_finite()) {
                return None;
            }
            let scale = if centered { 0.5 } else { 1.0 };
            let (mut x, mut y) = (
                width.map_or_else(|| dx.abs(), |w| w * scale),
                height.map_or_else(|| dy.abs(), |h| h * scale),
            );
            if square && !(width.is_some() && height.is_some()) {
                let side = width.or(height).map_or_else(|| x.max(y), |s| s * scale);
                (x, y) = (side, side);
            }
            let corner = [
                ax + if dx < 0.0 { -x } else { x },
                ay + if dy < 0.0 { -y } else { y },
            ];
            let [cx, cy] = corner;
            (corner.iter().all(|v| v.is_finite()) && (!square || (cx != ax && cy != ay)))
                .then_some(corner)
        }

        pub fn rectangle_three_point_dimensions(
            a: [f64; 2],
            b: [f64; 2],
            h: [f64; 2],
        ) -> Option<(f64, f64)> {
            rectangle_frame(a, b, h).map(|frame| (frame.length, frame.height))
        }

        pub fn rectangle_three_point(
            a: [f64; 2],
            b: [f64; 2],
            h: [f64; 2],
            square: bool,
        ) -> Option<[[f64; 2]; 4]> {
            let RectangleFrame {
                edge: [dx, dy],
                cursor: [vx, vy],
                normal: [nx, ny],
                height,
                ..
            } = rectangle_frame(a, b, h)?;
            let ([ax, ay], [bx, by]) = (a, b);
            // For a square the unnormalised quarter turn is exact when the base coordinates are exact.
            let (ox, oy) = if square {
                let sign = if diff_products_sign(dx, vy, dy, vx)? < 0 {
                    -1.0
                } else {
                    1.0
                };
                (-dy * sign, dx * sign)
            } else {
                if height == 0.0 {
                    return None;
                }
                (nx * height, ny * height)
            };
            let far_b = [bx + ox, by + oy];
            let far_a = [ax + ox, ay + oy];
            let corners = [a, b, far_b, far_a];
            (corners.iter().flatten().all(|v| v.is_finite())
                && far_b != b
                && far_a != a
                && far_b != far_a)
                .then_some(corners)
        }

        pub fn fit_aspect(bl: Point3, br: Point3, tl: Point3, aspect: f64) -> Option<(f64, bool)> {
            let (along, up) = (br - bl, tl - bl);
            let normal = along.cross(up).unitize().ok()?;
            rect_of_aspect(bl, br, Some(tl), normal, aspect)?;
            let width = along.length();
            let height = width * aspect;
            let own = bl + normal.cross(along) * aspect;
            let stretched = (tl - own).length() > 1e-6 * (1.0 + width.max(height));
            Some((width, stretched))
        }

        pub fn offset_quad(
            corners: [Point3; 4],
            lift: f64,
        ) -> Option<(Vec3, [Point3; 4], [Point3; 4])> {
            if !(corners.iter().all(|p| finite3(*p)) && lift.is_finite()) {
                return None;
            }
            let [bl, br, _, tl] = corners;
            let normal = (br - bl).cross(tl - bl).unitize().ok()?;
            let off = normal * lift;
            Some((normal, corners.map(|p| p + off), corners.map(|p| p - off)))
        }

        pub fn parallelogram_point(corner: Point3, u: Vec3, v: Vec3, s: f64, t: f64) -> Point3 {
            corner + u * s + v * t
        }
    }

    /// Slice 3: rectangles, pinned pictures, decals and planes onto lines, against the kernel's
    /// code; and the exact sign of a difference of products.
    #[test]
    fn cad_geom_rectangles_and_planes_are_bit_identical_to_the_kernels() {
        let mut g = Gen(0x0003_CAD6);
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let b3 = |p: [f64; 3]| bits3(p);
        let b2 = |p: [f64; 2]| p.map(Canon::canon);
        for _ in 0..N {
            let (a, b, c, d, e) = (g.v(), g.v(), g.v(), g.v(), g.v());
            let (s, t, w) = (g.f(), g.f(), g.f());
            let (p2, q2, r2) = ([a[0], a[1]], [b[0], b[1]], [c[0], c[1]]);
            assert_eq!(
                cad_geom::exact::diff_products_sign(s, t, w, a[0]),
                before3::diff_products_sign(s, t, w, a[0])
            );
            assert_eq!(
                cad_geom::exact::significand_exponent(s),
                before3::significand_exponent(s)
            );
            let flags = g.next();
            let (centered, square) = (flags & 1 == 1, flags & 2 == 2);
            let (wid, hei) = (
                if flags & 4 == 4 { Some(t) } else { None },
                if flags & 8 == 8 { Some(w) } else { None },
            );
            assert_eq!(
                cad_geom::planar::rectangle_corner(p2, q2, centered, square, wid, hei).map(b2),
                before3::rectangle_corner(p2, q2, centered, square, wid, hei).map(b2)
            );
            assert_eq!(
                cad_geom::planar::rectangle_three_point_dimensions(p2, q2, r2)
                    .map(|(l, h)| (l.canon(), h.canon())),
                before3::rectangle_three_point_dimensions(p2, q2, r2)
                    .map(|(l, h)| (l.canon(), h.canon()))
            );
            assert_eq!(
                cad_geom::planar::rectangle_three_point(p2, q2, r2, square).map(|c| c.map(b2)),
                before3::rectangle_three_point(p2, q2, r2, square).map(|c| c.map(b2))
            );
            let tl = if flags & 16 == 16 { Some(c) } else { None };
            assert_eq!(
                cad_geom::affine::rect_of_aspect(a, b, tl, d, s).map(|c| c.map(b3)),
                before3::rect_of_aspect(v(a), v(b), tl.map(v), v(d), s)
                    .map(|c| c.map(|p| b3(p.to_array())))
            );
            assert_eq!(
                cad_geom::affine::fit_aspect(a, b, c, s).map(|(x, y)| (x.canon(), y)),
                before3::fit_aspect(v(a), v(b), v(c), s).map(|(x, y)| (x.canon(), y))
            );
            let quad = [a, b, c, d];
            assert_eq!(
                cad_geom::affine::offset_quad(quad, s).map(|(n, f, k)| (
                    b3(n),
                    f.map(b3),
                    k.map(b3)
                )),
                before3::offset_quad(quad.map(v), s).map(|(n, f, k)| (
                    b3(n.to_array()),
                    f.map(|p| b3(p.to_array())),
                    k.map(|p| b3(p.to_array()))
                ))
            );
            assert_eq!(
                b3(cad_geom::affine::parallelogram_point(a, b, c, s, t)),
                b3(before3::parallelogram_point(v(a), v(b), v(c), s, t).to_array())
            );
            // planes onto lines: unit square axes and a unit direction, often near the normal
            let x = cad_geom::vector::unit(b).unwrap_or([1.0, 0.0, 0.0]);
            let y =
                cad_geom::vector::unit(cad_geom::vector::cross(x, c)).unwrap_or([0.0, 1.0, 0.0]);
            let dir = if flags & 32 == 32 {
                cad_geom::vector::unit([
                    x[1] * y[2] - x[2] * y[1] + 1e-7 * s,
                    x[2] * y[0] - x[0] * y[2],
                    x[0] * y[1] - x[1] * y[0],
                ])
                .unwrap_or(e)
            } else {
                cad_geom::vector::unit(e).unwrap_or(e)
            };
            assert_eq!(
                cad_geom::affine::plane_onto_line(a, x, y, d, dir).map(|(o, p, q)| (
                    b3(o),
                    b3(p),
                    b3(q)
                )),
                before3::plane_onto_line(v(a), v(x), v(y), v(d), v(dir)).map(|(o, p, q)| (
                    b3(o.to_array()),
                    b3(p.to_array()),
                    b3(q.to_array())
                ))
            );
            // and the kernel's entry points, now over cad-geom
            assert_eq!(
                rectangle_three_point(p2, q2, r2, square).map(|c| c.map(b2)),
                before3::rectangle_three_point(p2, q2, r2, square).map(|c| c.map(b2))
            );
            assert_eq!(
                plane_onto_line(v(a), v(x), v(y), v(d), v(dir)).map(|(o, p, q)| (
                    b3(o.to_array()),
                    b3(p.to_array()),
                    b3(q.to_array())
                )),
                before3::plane_onto_line(v(a), v(x), v(y), v(d), v(dir)).map(|(o, p, q)| (
                    b3(o.to_array()),
                    b3(p.to_array()),
                    b3(q.to_array())
                ))
            );
        }
    }

    /// Slice 4's kernel code from before it called cad-geom, verbatim.
    mod before4 {
        use crate::math::Vec3;

        pub fn canonical_axis_direction(v: Vec3) -> Vec3 {
            let s = v;
            let coordinates = s.to_array();
            let largest = coordinates
                .iter()
                .fold(0.0_f64, |size, coordinate| size.max(coordinate.abs()));
            match coordinates
                .iter()
                .find(|coordinate| coordinate.abs() >= largest * (1.0 - 1e-9))
            {
                Some(coordinate) if *coordinate < 0.0 => -s,
                _ => s,
            }
        }

        pub fn unit_axis_direction(s: Vec3, min_length: f64) -> Option<Vec3> {
            let length = s.length();
            (length > min_length && length.is_finite())
                .then(|| canonical_axis_direction(s / length))
        }

        pub fn axis_squared_frame(x: Vec3, y: Vec3, noise: f64) -> Option<[Vec3; 2]> {
            if !(crate::math::finite3(x)
                && crate::math::finite3(y)
                && noise.is_finite()
                && noise >= 0.0)
            {
                return None;
            }
            let clean = |v: Vec3| {
                let c = |a: f64| if a.abs() < noise { 0.0 } else { a };
                Vec3::new(c(v.x), c(v.y), c(v.z)).unitize().ok()
            };
            let (x, y) = (clean(x)?, clean(y)?);
            x.cross(y).unitize().ok()?;
            Some([x, y])
        }
    }

    /// Slice 4: an axis's canonical sense, unit axis directions and axis-squared plane axes.
    #[test]
    fn cad_geom_axis_directions_are_bit_identical_to_the_kernels() {
        let mut g = Gen(0x0004_CAD6);
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let b3 = |p: [f64; 3]| bits3(p);
        for _ in 0..N {
            let (a, b) = (g.v(), g.v());
            // ties for the largest coordinate, and axes a hair off the world axes
            let a = match g.next() % 4 {
                0 => [a[0], -a[0], a[2]],
                1 => [1.0, 1e-13 * a[1], -1e-14 * a[2]],
                _ => a,
            };
            let (min, noise) = (g.f(), g.f().abs() * 1e-6);
            assert_eq!(
                b3(cad_geom::affine::canonical_axis_direction(a)),
                b3(before4::canonical_axis_direction(v(a)).to_array())
            );
            assert_eq!(
                b3(v(a).canonical_axis_direction().to_array()),
                b3(before4::canonical_axis_direction(v(a)).to_array())
            );
            assert_eq!(
                cad_geom::affine::unit_axis_direction(a, min).map(b3),
                before4::unit_axis_direction(v(a), min).map(|p| b3(p.to_array()))
            );
            assert_eq!(
                v(a).unit_axis_direction(min).map(|p| b3(p.to_array())),
                before4::unit_axis_direction(v(a), min).map(|p| b3(p.to_array()))
            );
            let fa = |o: Option<[Vec3; 2]>| o.map(|[p, q]| [b3(p.to_array()), b3(q.to_array())]);
            assert_eq!(
                cad_geom::affine::axis_squared_axes(a, b, noise).map(|[p, q]| [b3(p), b3(q)]),
                fa(before4::axis_squared_frame(v(a), v(b), noise))
            );
            assert_eq!(
                fa(Transform::axis_squared_frame(v(a), v(b), noise)),
                fa(before4::axis_squared_frame(v(a), v(b), noise))
            );
        }
    }

    /// Slice 5's kernel code from before it called cad-geom, verbatim on free functions.
    mod before5 {
        use crate::math::{det, Vec3, EFF_ZERO_SQ, PI};

        /// `Err(true)` for no length, `Err(false)` for no perpendicular.
        pub fn make_unit_ortho_vectors(
            v: Vec3,
            y_reference: Option<Vec3>,
        ) -> Result<[Vec3; 3], bool> {
            let x_axis = v.unitize().map_err(|_| true)?;
            if let Some(y_ref) = y_reference {
                let z_axis = x_axis.cross(y_ref);
                let len_sq = z_axis.length_squared();
                if len_sq > EFF_ZERO_SQ {
                    let z_axis = z_axis.unitize_or_z();
                    let y_axis = z_axis.cross(x_axis).unitize_or_z();
                    return Ok([x_axis, y_axis, z_axis]);
                }
            }
            let mut z_axis = x_axis.cross(Vec3::new(0.0, 1.0, 0.0));
            let len_sq = z_axis.length_squared();
            if len_sq < EFF_ZERO_SQ {
                z_axis = x_axis.cross(Vec3::new(0.0, 0.0, 1.0));
                if z_axis.length_squared() < EFF_ZERO_SQ {
                    return Err(false);
                }
            }
            let z_axis = z_axis.unitize_or_z();
            let y_axis = z_axis.cross(x_axis).unitize_or_z();
            Ok([x_axis, y_axis, z_axis])
        }

        pub fn signed_unit_angle(n: Vec3, start: Vec3, end: Vec3) -> Option<f64> {
            if ![n, start, end]
                .iter()
                .all(|v| (v.length_squared() - 1.0).abs() <= 1e-9)
                || n.dot(start).abs() > 1e-9
                || n.dot(end).abs() > 1e-9
            {
                return None;
            }
            let sin = n.dot(start.cross(end));
            let cos = start.dot(end).clamp(-1.0, 1.0);
            Some(if cos < 0.0 && sin.abs() < 1e-12 {
                PI
            } else {
                det::atan2(sin, cos)
            })
        }
    }

    /// Slice 5: orthonormal frames and signed angles between unit directions.
    #[test]
    fn cad_geom_frames_and_signed_angles_are_bit_identical_to_the_kernels() {
        let mut g = Gen(0x0005_CAD6);
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let b3 = |p: [f64; 3]| bits3(p);
        let fr = |r: Result<[Vec3; 3], bool>| r.map(|f| f.map(|p| b3(p.to_array())));
        for _ in 0..N {
            let (a, b) = (g.v(), g.v());
            // references along the vector, and vectors along the y axis
            let a = if g.next() % 5 == 0 {
                [1e-9 * a[0], a[1], 0.0]
            } else {
                a
            };
            let y_ref = match g.next() % 3 {
                0 => None,
                1 => Some([a[0] * 2.0, a[1] * 2.0, a[2] * 2.0]),
                _ => Some(b),
            };
            let new = cad_geom::vector::unit_ortho_vectors(a, y_ref)
                .map(|f| f.map(b3))
                .map_err(|e| e == cad_geom::vector::OrthoRefused::NoLength);
            assert_eq!(
                new,
                fr(before5::make_unit_ortho_vectors(v(a), y_ref.map(v))),
                "{a:?} {y_ref:?}"
            );
            assert_eq!(
                v(a).make_unit_ortho_vectors(y_ref.map(v))
                    .ok()
                    .map(|f| f.map(|p| b3(p.to_array()))),
                before5::make_unit_ortho_vectors(v(a), y_ref.map(v))
                    .ok()
                    .map(|f| f.map(|p| b3(p.to_array())))
            );
            // unit directions square to a unit normal, from random frames
            if let Ok([n, s, _]) = cad_geom::vector::unit_ortho_vectors(a, Some(b)) {
                let t = g.f();
                let (sn, cs) = (det::sin(t), det::cos(t));
                let e = cad_geom::vector::unit_or_z([s[0] * cs, s[1] * cs, s[2] * cs]);
                for (start, end) in [
                    (s, e),
                    (s, [-s[0], -s[1], -s[2]]),
                    (s, s),
                    (n, s),
                    (s, [s[0] * sn, s[1], s[2]]),
                ] {
                    assert_eq!(
                        cad_geom::vector::signed_unit_angle(n, start, end).map(Canon::canon),
                        before5::signed_unit_angle(v(n), v(start), v(end)).map(Canon::canon),
                        "{n:?} {start:?} {end:?}"
                    );
                    assert_eq!(
                        v(n).signed_unit_angle(v(start), v(end))
                            .ok()
                            .map(Canon::canon),
                        before5::signed_unit_angle(v(n), v(start), v(end)).map(Canon::canon)
                    );
                }
            }
        }
    }

    /// Slice 6's kernel code from before it called cad-geom, verbatim on free functions.
    mod before6 {
        use crate::geom::tol;
        use crate::math::{det, Vec3, EFF_ZERO_SQ, PI};

        fn sqrt(x: f64) -> f64 {
            if x <= 0.0 {
                0.0
            } else {
                det::sqrt(x)
            }
        }

        pub fn acos(x: f64) -> f64 {
            if x >= 1.0 {
                return 0.0;
            }
            if x <= -1.0 {
                return PI;
            }
            det::acos(x)
        }

        pub fn asin(x: f64) -> f64 {
            if x >= 1.0 {
                return PI / 2.0;
            }
            if x <= -1.0 {
                return -PI / 2.0;
            }
            det::asin(x)
        }

        pub fn angle_between(a: Vec3, o: Vec3) -> Option<f64> {
            let v1_len_sq = a.length_squared();
            let v2_len_sq = o.length_squared();
            if tol::is_zero_squared(v1_len_sq) || tol::is_zero_squared(v2_len_sq) {
                return None;
            }
            let dot_prep = a.dot(o);
            let dot_sign = if dot_prep < 0.0 { -1.0 } else { 1.0 };
            let dot_squared = (dot_prep * dot_prep) / v1_len_sq / v2_len_sq;
            let dot = dot_sign * sqrt(dot_squared);
            if dot_squared < 0.81 {
                Some(acos(dot))
            } else {
                let crs = a.cross(o);
                let crs_norm = crs.length_squared();
                let mag = sqrt(crs_norm / v1_len_sq / v2_len_sq);
                Some(if dot < 0.0 { PI - asin(mag) } else { asin(mag) })
            }
        }

        pub fn parallel_sense(a: Vec3, o: Vec3, ang_tol_deg: f64) -> (bool, Option<bool>) {
            let mut parallel = false;
            let mut anti = None;
            if a.length_squared() > EFF_ZERO_SQ && o.length_squared() > EFF_ZERO_SQ {
                let mut ang = angle_between(a, o).unwrap_or(0.0);
                if ang > PI / 2.0 {
                    ang = PI - ang;
                    anti = Some(true);
                } else {
                    anti = Some(false);
                }
                if ang < ang_tol_deg * (PI / 180.0) {
                    parallel = true;
                }
            }
            (parallel, anti)
        }

        pub fn with_sense_of(v: Vec3, like: Vec3) -> Option<Vec3> {
            let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
            if !finite(v) || !finite(like) {
                return None;
            }
            if v.length_squared() <= EFF_ZERO_SQ || like.length_squared() <= EFF_ZERO_SQ {
                return None;
            }
            let scaled = |v: Vec3| v * (1.0 / v.x.abs().max(v.y.abs()).max(v.z.abs()));
            let anti = parallel_sense(scaled(v), scaled(like), 0.0).1?;
            Some(if anti { -v } else { v })
        }
    }

    /// Slice 6: angles between vectors and their sense, with the kernel's tolerance passed in.
    #[test]
    fn cad_geom_angles_and_senses_are_bit_identical_to_the_kernels() {
        let mut g = Gen(0x0006_CAD6);
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        let zero_sq = crate::geom::tol::scaled_zero_sq();
        for _ in 0..N {
            let (a, b) = (g.v(), g.v());
            // near parallel and near antiparallel pairs, and tiny vectors
            let b = match g.next() % 5 {
                0 => [a[0] * (1.0 + 1e-12), a[1], -a[2] * 1e-13 + a[2]],
                1 => [-a[0], -a[1] * (1.0 - 1e-12), -a[2]],
                2 => [b[0] * 1e-13, b[1] * 1e-13, b[2] * 1e-13],
                _ => b,
            };
            let x = g.f();
            assert_eq!(
                cad_geom::vector::clamped_acos(x).canon(),
                before6::acos(x).canon(),
                "{x}"
            );
            assert_eq!(
                cad_geom::vector::clamped_asin(x).canon(),
                before6::asin(x).canon(),
                "{x}"
            );
            assert_eq!(
                cad_geom::vector::angle_between(a, b, zero_sq).map(Canon::canon),
                before6::angle_between(v(a), v(b)).map(Canon::canon),
                "{a:?} {b:?}"
            );
            assert_eq!(
                v(a).angle_between(v(b)).ok().map(Canon::canon),
                before6::angle_between(v(a), v(b)).map(Canon::canon)
            );
            let tol_deg = g.f().abs() % 10.0;
            assert_eq!(
                cad_geom::vector::parallel_sense(a, b, tol_deg, zero_sq),
                before6::parallel_sense(v(a), v(b), tol_deg),
                "{a:?} {b:?} {tol_deg}"
            );
            assert_eq!(
                v(a).parallel_sense(v(b), tol_deg),
                before6::parallel_sense(v(a), v(b), tol_deg)
            );
            assert_eq!(
                cad_geom::vector::with_sense_of(a, b, zero_sq).map(bits3),
                before6::with_sense_of(v(a), v(b)).map(|p| bits3(p.to_array())),
                "{a:?} {b:?}"
            );
            assert_eq!(
                v(a).with_sense_of(v(b)).map(|p| bits3(p.to_array())),
                before6::with_sense_of(v(a), v(b)).map(|p| bits3(p.to_array()))
            );
        }
    }

    /// The clamped arc functions at and one ulp either side of ±1, at ±0, and at NaN and the
    /// infinities: the old clamps and NaN behaviour exactly.
    #[test]
    fn clamped_arc_functions_keep_their_edges() {
        let up = |x: f64| f64::from_bits(x.to_bits() + 1);
        let down = |x: f64| f64::from_bits(x.to_bits() - 1);
        let edges = [
            1.0,
            up(1.0),
            down(1.0),
            -1.0,
            up(-1.0),
            down(-1.0),
            0.0,
            -0.0,
            f64::NAN,
            -f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for x in edges {
            assert_eq!(
                cad_geom::vector::clamped_acos(x).canon(),
                before6::acos(x).canon(),
                "{x}"
            );
            assert_eq!(
                cad_geom::vector::clamped_asin(x).canon(),
                before6::asin(x).canon(),
                "{x}"
            );
            assert_eq!(
                crate::geom::vector3d::acos(x).canon(),
                before6::acos(x).canon(),
                "{x}"
            );
            assert_eq!(
                crate::geom::vector3d::asin(x).canon(),
                before6::asin(x).canon(),
                "{x}"
            );
        }
        // NaN stays NaN; past ±1 the clamps answer exactly (a negative's bits grow with its size,
        // so `up(-1.0)` is one ulp below -1)
        assert!(cad_geom::vector::clamped_acos(f64::NAN).is_nan());
        assert!(cad_geom::vector::clamped_asin(f64::NAN).is_nan());
        assert_eq!(cad_geom::vector::clamped_acos(up(1.0)), 0.0);
        assert_eq!(cad_geom::vector::clamped_acos(up(-1.0)), PI);
        assert_eq!(cad_geom::vector::clamped_asin(up(1.0)), PI / 2.0);
        assert_eq!(cad_geom::vector::clamped_asin(up(-1.0)), -PI / 2.0);
    }

    /// cad-geom's refusal reads as the kernel interface's refusal of the same input did.
    #[test]
    fn a_refusal_reads_invalid_argument() {
        assert_eq!(cad_geom::Refused.to_string(), "invalid argument");
    }
}

#[cfg(test)]
mod planar_contact_tests {
    use super::*;

    const TOL: f64 = 1e-4;
    fn line(a: [f64; 2], b: [f64; 2]) -> PlanarCurve2d {
        PlanarCurve2d::Line { a, b }
    }
    fn arc(centre: [f64; 2], radius: f64, from_deg: f64, to_deg: f64) -> PlanarCurve2d {
        PlanarCurve2d::Round {
            centre,
            radius,
            start: from_deg.to_radians(),
            sweep: (to_deg - from_deg).to_radians(),
        }
    }
    fn circle(centre: [f64; 2], radius: f64) -> PlanarCurve2d {
        PlanarCurve2d::Round {
            centre,
            radius,
            start: 0.0,
            sweep: 2.0 * PI,
        }
    }
    fn contact(a: &PlanarCurve2d, b: &PlanarCurve2d) -> PlanarContact {
        let (forward, back) = (
            planar_curves_contact_2d(a, b, TOL),
            planar_curves_contact_2d(b, a, TOL),
        );
        assert_eq!(
            forward, back,
            "the order of the two curves changes the answer"
        );
        forward
    }

    #[test]
    fn lines_meet_only_at_shared_ends() {
        assert_eq!(
            contact(&line([0., 0.], [4., 0.]), &line([4., 0.], [4., 3.])),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&line([0., 0.], [4., 0.]), &line([2., -1.], [2., 1.])),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&line([0., 0.], [4., 0.]), &line([2., 0.], [2., 3.])),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&line([0., 0.], [4., 0.]), &line([2., 0.], [6., 0.])),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&line([0., 0.], [4., 0.]), &line([4., 0.], [8., 0.])),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&line([0., 0.], [4., 0.]), &line([0., 1.], [4., 1.])),
            PlanarContact::OnlyEnds
        );
    }

    /// A common end is allowed, but not when a second contact lies inside both.
    #[test]
    fn a_shared_end_does_not_hide_a_second_crossing() {
        let long_arc = arc([0., 0.], 5., 0., 270.);
        assert_eq!(
            contact(&long_arc, &line([5., 0.], [-6., 0.])),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&long_arc, &line([5., 0.], [5., 4.])),
            PlanarContact::OnlyEnds
        );
    }

    #[test]
    fn two_arcs_that_cross_are_forbidden_with_no_line_in_sight() {
        assert_eq!(
            contact(&arc([0., 0.], 5., -90., 90.), &arc([6., 0.], 5., 90., 270.)),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(
                &arc([0., 0.], 5., -90., 90.),
                &arc([20., 0.], 5., 90., 270.)
            ),
            PlanarContact::OnlyEnds
        );
    }

    #[test]
    fn arcs_on_one_circle_overlap_across_the_seam_or_stay_apart() {
        assert_eq!(
            contact(
                &arc([0., 0.], 5., 300., 420.),
                &arc([0., 0.], 5., 350., 370.)
            ),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&arc([0., 0.], 5., 0., 60.), &arc([0., 0.], 5., 120., 180.)),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&arc([0., 0.], 5., 0., 90.), &arc([0., 0.], 5., 90., 180.)),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&arc([0., 0.], 5., 0., 90.), &circle([0., 0.], 5.)),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&circle([0., 0.], 5.), &circle([0., 0.], 6.)),
            PlanarContact::OnlyEnds
        );
    }

    #[test]
    fn a_carrier_that_crosses_where_a_curve_does_not_reach_is_no_contact() {
        assert_eq!(
            contact(&line([-4., 0.], [4., 0.]), &arc([0., 0.], 5., 30., 150.)),
            PlanarContact::OnlyEnds
        );
    }

    #[test]
    fn a_circle_has_no_ends_its_seam_is_none() {
        assert_eq!(
            contact(&circle([0., 0.], 5.), &line([5., 0.], [8., 0.])),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&circle([0., 0.], 5.), &line([-6., 5.], [6., 5.])),
            PlanarContact::Forbidden
        );
        assert_eq!(
            contact(&circle([0., 0.], 5.), &line([6., 0.], [9., 0.])),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&circle([0., 0.], 5.), &circle([20., 0.], 5.)),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&circle([0., 0.], 5.), &circle([8., 0.], 5.)),
            PlanarContact::Forbidden
        );
    }

    #[test]
    fn a_tangent_common_end_is_a_round_corner_not_a_touch() {
        assert_eq!(
            contact(&arc([0., 0.], 5., 0., 90.), &line([0., 5.], [-5., 5.])),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&arc([0., 0.], 5., 0., 90.), &line([-2., 5.], [2., 5.])),
            PlanarContact::Forbidden
        );
    }

    #[test]
    fn a_clockwise_sweep_is_the_same_arc() {
        let clockwise = PlanarCurve2d::Round {
            centre: [0., 0.],
            radius: 5.,
            start: 90f64.to_radians(),
            sweep: -(90f64.to_radians()),
        };
        assert_eq!(
            contact(&clockwise, &line([5., 0.], [5., 4.])),
            PlanarContact::OnlyEnds
        );
        assert_eq!(
            contact(&clockwise, &line([0., 0.], [8., 8.])),
            PlanarContact::Forbidden
        );
    }

    #[test]
    fn what_cannot_be_read_is_unknown() {
        assert_eq!(
            planar_curves_contact_2d(&line([0., 0.], [0., 0.]), &line([0., 0.], [1., 0.]), TOL),
            PlanarContact::Unknown
        );
        assert_eq!(
            planar_curves_contact_2d(
                &line([f64::NAN, 0.], [1., 0.]),
                &line([0., 0.], [1., 0.]),
                TOL
            ),
            PlanarContact::Unknown
        );
        assert_eq!(
            planar_curves_contact_2d(&arc([0., 0.], 0., 0., 90.), &line([0., 0.], [1., 0.]), TOL),
            PlanarContact::Unknown
        );
        assert_eq!(
            planar_curves_contact_2d(&circle([0., 0.], 5.), &line([0., 0.], [1., 0.]), f64::NAN),
            PlanarContact::Unknown
        );
    }
}

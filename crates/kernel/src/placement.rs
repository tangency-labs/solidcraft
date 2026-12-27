//! A rigid motion: a rotation and a translation, read from a column-major 4x4 matrix. Bodies
//! move in scx (`Draft::transform`); this says whether a matrix is one.

/// A rotation (rows of an orthonormal matrix with determinant +1) and a translation:
/// `p ↦ rotation · p + translation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid {
    pub rotation: [[f64; 3]; 3],
    pub translation: [f64; 3],
}

/// Whether a column-major affine matrix keeps lengths: a rigid motion or a reflection (an
/// orthonormal linear part with determinant −1, with any translation).
pub(crate) fn keeps_lengths(m: &[[f64; 4]; 4]) -> bool {
    // A reflection is a rigid motion after a mirror in the plane x = 0.
    let mut mirrored = *m;
    mirrored[0] = [-m[0][0], -m[0][1], -m[0][2], m[0][3]];
    Rigid::of_matrix(m).is_some() || Rigid::of_matrix(&mirrored).is_some()
}

/// How far the rotation may be from orthonormal (per entry of RᵀR − I) and its determinant from 1.
const ORTHONORMAL: f64 = 1e-9;

impl Rigid {
    /// The rigid motion of a column-major affine matrix (columns 0–2 the images of x, y and z,
    /// column 3 the translation), or `None` when its linear part scales, shears or reflects.
    pub fn of_matrix(m: &[[f64; 4]; 4]) -> Option<Rigid> {
        if m.iter().flatten().any(|x| !x.is_finite()) || m[0][3] != 0.0 || m[1][3] != 0.0 || m[2][3] != 0.0 || m[3][3] != 1.0 {
            return None;
        }
        let rotation = [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]];
        let column = |j: usize| [rotation[0][j], rotation[1][j], rotation[2][j]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for i in 0..3 {
            for j in 0..3 {
                let want = if i == j { 1.0 } else { 0.0 };
                if (dot(column(i), column(j)) - want).abs() > ORTHONORMAL {
                    return None;
                }
            }
        }
        let [a, b, c] = rotation;
        let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
        ((det - 1.0).abs() <= ORTHONORMAL).then_some(Rigid { rotation, translation: [m[3][0], m[3][1], m[3][2]] })
    }

    /// `d` turned by the rotation.
    #[must_use]
    pub fn direction(&self, d: [f64; 3]) -> [f64; 3] {
        self.rotation.map(|row| row[0] * d[0] + row[1] * d[1] + row[2] * d[2])
    }

    /// `p` moved.
    #[must_use]
    pub fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let r = self.direction(p);
        [r[0] + self.translation[0], r[1] + self.translation[1], r[2] + self.translation[2]]
    }

    /// Whether the rotation part is a signed permutation of the coordinate axes (pure translation
    /// or 90°/180°/270° turns about coordinate axes), so transforming an exact AABB yields the
    /// exact AABB of the moved body with no rotational expansion.
    pub(crate) fn is_axis_aligned(&self) -> bool {
        // What rounding a quarter turn leaves: a few ulps of 1.
        let rounding = 4.0 * f64::EPSILON;
        let mut col_used = [false; 3];
        for row in self.rotation {
            let mut pivot = None;
            for (j, v) in row.iter().enumerate() {
                if (v.abs() - 1.0).abs() <= rounding {
                    if pivot.is_some() || col_used[j] {
                        return false;
                    }
                    pivot = Some(j);
                } else if v.abs() > rounding {
                    return false;
                }
            }
            let Some(j) = pivot else { return false };
            col_used[j] = true;
        }
        true
    }

    /// The tight AABB of `bb` moved by this rigid motion (Arvo's method): exact when
    /// [`Self::is_axis_aligned`], and a conservative enclosing AABB for arbitrary rotations.
    pub(crate) fn transform_aabb(&self, bb: solidcraft_geom::Aabb3) -> Option<solidcraft_geom::Aabb3> {
        let lo = [bb.min.x, bb.min.y, bb.min.z];
        let hi = [bb.max.x, bb.max.y, bb.max.z];
        if bb.is_empty() || !lo.into_iter().chain(hi).all(f64::is_finite) {
            return None;
        }
        let mut out_min = self.translation;
        let mut out_max = self.translation;
        for i in 0..3 {
            for j in 0..3 {
                let a = self.rotation[i][j] * lo[j];
                let b = self.rotation[i][j] * hi[j];
                out_min[i] += a.min(b);
                out_max[i] += a.max(b);
            }
        }
        if !out_min.into_iter().chain(out_max).all(f64::is_finite) {
            return None;
        }
        Some(solidcraft_geom::Aabb3 {
            min: solidcraft_kernel_api::Vec3::new(out_min[0], out_min[1], out_min[2]),
            max: solidcraft_kernel_api::Vec3::new(out_max[0], out_max[1], out_max[2]),
        })
    }

    /// The column-major affine matrix of this motion.
    #[must_use]
    pub fn matrix(&self) -> [[f64; 4]; 4] {
        let (r, t) = (self.rotation, self.translation);
        [[r[0][0], r[1][0], r[2][0], 0.0], [r[0][1], r[1][1], r[2][1], 0.0], [r[0][2], r[1][2], r[2][2], 0.0], [t[0], t[1], t[2], 1.0]]
    }
}

/// SolidCraft's own ceiling on a coordinate: finite, at most 1e10 mm from the origin along each
/// axis. At 1e12 (solidcore's record limit) the gap between neighbouring doubles is 1.2e-4 mm,
/// coarser than the kernel's 1e-5 mm resolution, so a curved body cannot be held there; at 1e10
/// the gap is 1.9e-6 mm.
pub const COORDINATE_CEILING: f64 = 1e10;

/// Whether `body` moved by the column-major affine matrix `m` stays within
/// [`COORDINATE_CEILING`]: each corner of scx's box of the body (every face, edge and vertex grown
/// by its accuracy) moved by `m`. The moved box holds the moved body, so a body this passes fits.
/// A body that reaches infinity does not fit; an empty body does.
pub(crate) fn within_coordinate_ceiling(body: &scx_brep::Brep, m: &[[f64; 4]; 4]) -> bool {
    let Some(b) = body.bounding_box() else { return body.vertices().next().is_none() && body.faces().next().is_none() };
    let (lo, hi) = (b.min(), b.max());
    (0..8).all(|c: u8| {
        let p = [if c & 1 == 0 { lo.x } else { hi.x }, if c & 2 == 0 { lo.y } else { hi.y }, if c & 4 == 0 { lo.z } else { hi.z }];
        (0..3).all(|r| {
            let x = m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r];
            x.is_finite() && x.abs() <= COORDINATE_CEILING
        })
    })
}

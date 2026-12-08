//! Geometry certificates for indexed triangle fixtures at their submitted precision.
//! A certificate does not repair or change the submitted surface.

/// Whether a perspective ray rectangle reaches the upper Z direction, including
/// the finite slab witness's angular tolerance. The camera basis points backward.
#[must_use]
pub fn frustum_reaches_upper_z(
    right: cad_values::Vec3,
    up: cad_values::Vec3,
    back: cad_values::Vec3,
    horizontal: f64,
    height: f64,
) -> bool {
    back.z <= right.z.abs() * horizontal + up.z.abs() * height + 1e-4
}

/// The low side of the selected Cartesian axis is the receiver front.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis3 {
    /// Use the minimum X face as the front.
    X,
    /// Use the minimum Y face as the front.
    Y,
    /// Use the minimum Z face as the front.
    Z,
}

impl Axis3 {
    fn index(self) -> usize {
        match self {
            Self::X => 0,
            Self::Y => 1,
            Self::Z => 2,
        }
    }
}

/// Why an indexed surface could not be certified as an axis-aligned box.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoxCertificateError {
    /// A bound was non-finite, inverted, or too close for the tolerance.
    InvalidBounds,
    /// A vertex was not within tolerance of a box corner.
    InvalidCorner,
    /// A triangle referred to a vertex that does not exist.
    InvalidIndex,
    /// Two triangle vertices classified as the same corner.
    DegenerateTriangle,
    /// The triangle was not on exactly one face of the box.
    NonFaceTriangle,
    /// The triangle winding did not face outward.
    InwardFace,
    /// A face did not cover all four corners with exactly two triangles.
    IncompleteFace,
    /// The triangles did not share the face diagonal.
    NotDiagonal,
}

/// Certify a literal axis-aligned box and identify the front triangles in input order.
///
/// Vertices may be duplicated across faces. Each of the six faces must be exactly
/// two outward-wound triangles sharing a diagonal, not an edge. Coordinates are
/// snapped only to classify corners inside the specified tolerance.
pub fn certify_box_front(
    positions: impl IntoIterator<Item = [f64; 3]>,
    triangles: &[[u32; 3]],
    min: [f64; 3],
    max: [f64; 3],
    tolerance: f64,
    front_axis: Axis3,
) -> Result<[usize; 2], BoxCertificateError> {
    use BoxCertificateError as Error;
    if !(tolerance >= 0. && tolerance.is_finite())
        || (0..3).any(|axis| {
            !min[axis].is_finite()
                || !max[axis].is_finite()
                || max[axis] - min[axis] <= 2. * tolerance
        })
    {
        return Err(Error::InvalidBounds);
    }
    let mut corners = Vec::new();
    for p in positions {
        let mut bits = 0u8;
        for (dim, x) in p.into_iter().enumerate() {
            if (x - min[dim]).abs() <= tolerance {
                continue;
            }
            if (x - max[dim]).abs() > tolerance || !x.is_finite() {
                return Err(Error::InvalidCorner);
            }
            bits |= 1 << dim;
        }
        corners.push(bits);
    }
    let mut faces: [Vec<u8>; 6] = Default::default();
    let mut front = [0; 2];
    let front_axis = front_axis.index();
    for (index, tri) in triangles.iter().enumerate() {
        let mut m = [0u8; 3];
        for (dst, i) in m.iter_mut().zip(tri) {
            *dst = *corners.get(*i as usize).ok_or(Error::InvalidIndex)?;
        }
        if m[0] == m[1] || m[1] == m[2] || m[0] == m[2] {
            return Err(Error::DegenerateTriangle);
        }
        let common = (!((m[0] ^ m[1]) | (m[0] ^ m[2]))) & 7;
        if common.count_ones() != 1 {
            return Err(Error::NonFaceTriangle);
        }
        let axis = common.trailing_zeros() as usize;
        let high = usize::from(m[0] & common != 0);
        let v = m.map(|mask| std::array::from_fn(|d| f32::from((mask >> d) & 1)));
        let n = cross(sub(v[1], v[0]), sub(v[2], v[0]));
        if (if high == 1 { n[axis] } else { -n[axis] }) <= 0. {
            return Err(Error::InwardFace);
        }
        if axis == front_axis
            && high == 0
            && let Some(slot) = front.get_mut(faces[2 * axis].len())
        {
            *slot = index;
        }
        faces[2 * axis + high].push(m.iter().fold(0u8, |bits, c| bits | (1 << c)));
    }
    for parts in &faces {
        if parts.len() != 2 || (parts[0] | parts[1]).count_ones() != 4 {
            return Err(Error::IncompleteFace);
        }
        let diagonal = parts[0] & parts[1];
        if diagonal.count_ones() != 2
            || (diagonal.trailing_zeros() ^ (7 - diagonal.leading_zeros())).count_ones() != 2
        {
            return Err(Error::NotDiagonal);
        }
    }
    Ok(front)
}

/// Acceptance thresholds at the precision of the submitted raster coordinates.
#[derive(Clone, Copy, Debug)]
pub struct PlanarCapTolerance {
    /// Strict lower bound on twice the triangle area.
    pub min_double_area: f32,
    /// Strict lower bound on the cosine between the triangle and cap normals.
    pub min_alignment: f32,
    /// Strict upper bound on the unsigned distance from each vertex to the plane.
    pub plane_distance: f32,
    /// Allowed signed edge-test error when classifying the authored center.
    pub edge_slack: f32,
}

/// A candidate cap plane, orientation, and precision thresholds.
#[derive(Clone, Copy, Debug)]
pub struct PlanarCap {
    center: [f32; 3],
    normal: [f32; 3],
    tolerance: PlanarCapTolerance,
}

/// Why a unique indexed cap face could not be certified.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlanarCapError<E> {
    /// The face labels did not match the triangle count or exceed the supported count.
    InvalidFaceLabels,
    /// The caller could not retrieve a triangle vertex.
    Vertex(E),
    /// More than one face label matched the oriented plane.
    AmbiguousFace,
    /// No matching triangle contained the authored center.
    CenterOutside,
    /// A triangle carrying the cap label failed the plane or orientation test.
    NonCapTriangle(usize),
}

impl PlanarCap {
    /// Use the authored outward unit normal without renormalizing raster data.
    pub fn new(center: [f32; 3], normal: [f32; 3], tolerance: PlanarCapTolerance) -> Self {
        Self {
            center,
            normal,
            tolerance,
        }
    }

    /// Test planarity and outward orientation with strict tolerance boundaries.
    pub fn contains_oriented_triangle(self, verts: [[f32; 3]; 3]) -> bool {
        let n = cross(sub(verts[1], verts[0]), sub(verts[2], verts[0]));
        let len = dot(n, n).sqrt();
        len > self.tolerance.min_double_area
            && dot(n, self.normal) / len > self.tolerance.min_alignment
            && verts.iter().all(|v| {
                dot(sub(*v, self.center), self.normal).abs() < self.tolerance.plane_distance
            })
    }

    /// Find exactly one coplanar B-rep face label, containing the authored center,
    /// and verify that none of its triangles belongs to a non-cap surface.
    pub fn certify_indexed_face<E>(
        self,
        triangles: &[[u32; 3]],
        face_labels: &[u32],
        triangle_limit: usize,
        mut position: impl FnMut(u32) -> Result<[f32; 3], E>,
    ) -> Result<u32, PlanarCapError<E>> {
        use PlanarCapError as Error;
        if face_labels.len() != triangles.len() || triangles.len() > triangle_limit {
            return Err(Error::InvalidFaceLabels);
        }
        let mut face = None;
        let mut interior = false;
        for (&label, &[a, b, c]) in face_labels.iter().zip(triangles) {
            let p = [
                position(a).map_err(Error::Vertex)?,
                position(b).map_err(Error::Vertex)?,
                position(c).map_err(Error::Vertex)?,
            ];
            if !self.contains_oriented_triangle(p) {
                continue;
            }
            if face.is_some_and(|last| last != label) {
                return Err(Error::AmbiguousFace);
            }
            face = Some(label);
            if [0, 1, 2].into_iter().all(|j| {
                dot(
                    cross(sub(p[(j + 1) % 3], p[j]), sub(self.center, p[j])),
                    self.normal,
                ) >= -self.tolerance.edge_slack
            }) {
                interior = true;
            }
        }
        let face = face.filter(|_| interior).ok_or(Error::CenterOutside)?;
        for (index, (&label, &[a, b, c])) in face_labels.iter().zip(triangles).enumerate() {
            if label == face {
                let p = [
                    position(a).map_err(Error::Vertex)?,
                    position(b).map_err(Error::Vertex)?,
                    position(c).map_err(Error::Vertex)?,
                ];
                if !self.contains_oriented_triangle(p) {
                    return Err(Error::NonCapTriangle(index));
                }
            }
        }
        Ok(face)
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_corners() -> [[f64; 3]; 8] {
        std::array::from_fn(|m| std::array::from_fn(|axis| f64::from(((m >> axis) & 1) as u8)))
    }

    fn outward_box() -> [[u32; 3]; 12] {
        [
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
            [0, 2, 3],
            [0, 3, 1],
            [4, 5, 7],
            [4, 7, 6],
        ]
    }

    #[test]
    fn exact_front_indices_survive_input_order_and_duplicate_positions() {
        let corners = box_corners();
        let triangles = outward_box();
        assert_eq!(
            certify_box_front(corners, &triangles, [0.; 3], [1.; 3], 2e-6, Axis3::Y),
            Ok([4, 5])
        );
        let reversed = std::array::from_fn::<_, 12, _>(|i| triangles[11 - i].map(|j| j + 8));
        assert_eq!(
            certify_box_front(
                corners.into_iter().chain(corners),
                &reversed,
                [0.; 3],
                [1.; 3],
                2e-6,
                Axis3::Y
            ),
            Ok([6, 7])
        );
    }

    #[test]
    fn refuses_bad_winding_and_corner_coverage() {
        let mut triangles = outward_box();
        triangles[0].swap(1, 2);
        let test =
            |t: &[[u32; 3]]| certify_box_front(box_corners(), t, [0.; 3], [1.; 3], 2e-6, Axis3::X);
        assert_eq!(test(&triangles), Err(BoxCertificateError::InwardFace));
        triangles[0] = triangles[1];
        assert_eq!(test(&triangles), Err(BoxCertificateError::IncompleteFace));
        triangles[0] = [4, 6, 2];
        assert_eq!(test(&triangles), Err(BoxCertificateError::NotDiagonal));
        let mut corners = box_corners();
        corners[0][0] = f64::NAN;
        assert_eq!(
            certify_box_front(corners, &outward_box(), [0.; 3], [1.; 3], 2e-6, Axis3::X),
            Err(BoxCertificateError::InvalidCorner)
        );
    }

    #[test]
    fn cap_refuses_ambiguous_faces_wrong_winding_and_mixed_face_ownership() {
        let points = [
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0., 1., 1.],
        ];
        let at = |i: u32| points.get(i as usize).copied().ok_or(i);
        let tolerance = PlanarCapTolerance {
            min_double_area: 1e-10,
            min_alignment: 0.99999,
            plane_distance: 2e-5,
            edge_slack: 1e-5,
        };
        let cap = PlanarCap::new([0.5, 0.5, 0.], [0., 0., 1.], tolerance);
        let triangles = [[0, 1, 2], [0, 2, 3]];
        assert_eq!(cap.certify_indexed_face(&triangles, &[7, 7], 2, at), Ok(7));
        assert_eq!(
            cap.certify_indexed_face(&triangles, &[7, 8], 2, at),
            Err(PlanarCapError::AmbiguousFace)
        );
        assert_eq!(
            cap.certify_indexed_face(&[[0, 2, 1]], &[7], 2, at),
            Err(PlanarCapError::CenterOutside)
        );
        assert_eq!(
            cap.certify_indexed_face(&[[0, 1, 2], [0, 2, 4]], &[7, 7], 2, at),
            Err(PlanarCapError::NonCapTriangle(1))
        );
        assert_eq!(
            cap.certify_indexed_face(&[[0, 1, 9]], &[7], 2, at),
            Err(PlanarCapError::Vertex(9))
        );
        assert_eq!(
            cap.certify_indexed_face(&triangles, &[7, 7], 1, at),
            Err(PlanarCapError::InvalidFaceLabels)
        );
    }
}

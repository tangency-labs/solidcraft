//! Coordinate frames and borrowed profile geometry for interchange.

use super::math::Vec3Math;
use super::mesh::{Mesh, Refusal};
use solidcraft_kernel::api::Vec3;

/// Signed polygon area, computed about a source corner to avoid cancelling world-scale products.
pub fn signed_area(points: &[[f64; 2]]) -> f64 {
    let Some(&origin) = points.first() else {
        return 0.;
    };
    let local: Vec<_> = points.iter().map(|p| [p[0] - origin[0], p[1] - origin[1]]).collect();
    local.iter().zip(local.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>() / 2.
}

/// Closed planar loops (`loops` ranges of `points`, in order) filled through the kernel's router,
/// the largest loop the outline and the others its holes: counter-clockwise triangles naming
/// `points` by index. `None` where the fill refuses the loops, adds points of its own (loops that
/// cross), or covers other than the outline less its holes (a hole outside it or inside another).
pub(crate) fn fill_loops(points: &[[f64; 2]], loops: &[std::ops::Range<usize>]) -> Option<Vec<[u32; 3]>> {
    let rings = loops.iter().map(|ring| points.get(ring.clone())).collect::<Option<Vec<_>>>()?;
    let owned: Vec<Vec<[f64; 2]>> = rings.iter().map(|ring| ring.to_vec()).collect();
    let (filled, triangles) = solidcraft_kernel::tessellate::triangulate_planar(&owned).ok()?;
    if filled != points {
        return None;
    }
    let areas: Vec<f64> = rings.iter().map(|ring| signed_area(ring).abs()).collect();
    let total: f64 = areas.iter().sum();
    let expected = 2. * areas.iter().copied().fold(0., f64::max) - total;
    let origin = *points.first()?;
    let at = |i: u32| points.get(usize::try_from(i).ok()?).map(|p| [p[0] - origin[0], p[1] - origin[1]]);
    let mut area = 0.;
    for &[a, b, c] in &triangles {
        let (a, b, c) = (at(a)?, at(b)?, at(c)?);
        area += ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])) / 2.;
    }
    ((area - expected).abs() <= 1e-9 * total).then_some(triangles)
}

/// Opposite corners of the axis-aligned bounding box, in source coordinates.
pub type Bounds = ([f64; 3], [f64; 3]);

/// Bounds of actual source corners, without making a display mesh.
pub fn bounds_of(points: impl IntoIterator<Item = [f64; 3]>) -> Option<Bounds> {
    let mut points = points.into_iter();
    let first = points.next()?;
    let (mut low, mut high) = (first, first);
    for p in points {
        for i in 0..3 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }
    Some((low, high))
}

/// Positive overlap on every axis, excluding contacts within `tolerance` millimetres.
pub fn boxes_overlap((lo, hi): Bounds, (other_lo, other_hi): Bounds, tolerance: f64) -> bool {
    lo.into_iter().zip(hi).zip(other_lo.into_iter().zip(other_hi)).all(|((a, b), (c, d))| c < b - tolerance && d > a + tolerance)
}

/// Unit direction corresponding to a planar heading in radians, measured from positive X.
pub fn heading_direction(radians: f64) -> (f64, f64) {
    (radians.cos(), radians.sin())
}

/// Origin and reference axes of an interchange placement. Lengths are in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// Origin in parent coordinates.
    pub origin: [f64; 3],
    /// Positive local X in parent coordinates.
    pub x_axis: [f64; 3],
    /// Positive local Z in parent coordinates.
    pub z_axis: [f64; 3],
}

impl Default for Placement {
    fn default() -> Self {
        Self { origin: [0.; 3], x_axis: [1., 0., 0.], z_axis: [0., 0., 1.] }
    }
}

impl Placement {
    /// Local Y completes the right-handed basis.
    pub fn y_axis(&self) -> [f64; 3] {
        Vec3::from(self.z_axis).cross(self.x_axis.into()).to_array()
    }

    /// Whether this frame coincides with the parent frame.
    pub fn is_identity(&self) -> bool {
        self == &Self::default()
    }

    /// Map a point (including the origin's translation) to parent coordinates.
    pub fn transform_point(&self, point: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = point;
        (Vec3::from(self.origin) + Vec3::from(self.x_axis) * x + Vec3::from(self.y_axis()) * y + Vec3::from(self.z_axis) * z).to_array()
    }

    /// Map a direction, without translation, to parent coordinates.
    pub fn transform_dir(&self, direction: [f64; 3]) -> [f64; 3] {
        let [x, y, z] = direction;
        (Vec3::from(self.x_axis) * x + Vec3::from(self.y_axis()) * y + Vec3::from(self.z_axis) * z).to_array()
    }

    /// Express `child` in the frame that contains `parent`.
    pub fn compose(parent: &Self, child: &Self) -> Self {
        Self { origin: parent.transform_point(child.origin), x_axis: parent.transform_dir(child.x_axis), z_axis: parent.transform_dir(child.z_axis) }
    }
}

/// A point relative to a translated origin, with the axes unchanged.
pub fn relative(point: [f64; 3], origin: [f64; 3]) -> [f64; 3] {
    (Vec3::from(point) - Vec3::from(origin)).to_array()
}

/// A source extrusion borrowed without copying the profile's rings.
#[derive(Clone, Copy)]
pub struct ProfileExtrusion<'a> {
    /// Outer polygon in placement coordinates.
    pub profile: &'a [[f64; 2]],
    /// Inner polygons in the same frame.
    pub holes: &'a [Vec<[f64; 2]>],
    /// Whether each ring (outer first) came from an analytic circle.
    pub analytic_rings: &'a [bool],
    /// Distance along the sweep direction.
    pub depth_mm: f64,
    /// Sweep direction in the placement frame.
    pub direction: [f64; 3],
    /// Profile plane and origin.
    pub placement: &'a Placement,
}

impl ProfileExtrusion<'_> {
    /// Vector between corresponding source corners on the two ends of the extrusion.
    pub fn sweep_vector(&self) -> [f64; 3] {
        let length = Vec3::from(self.direction).length().max(1e-12);
        self.direction.map(|c| c / length * self.depth_mm)
    }

    /// Bounds of the source polygon and its swept image, not its triangulation.
    pub fn bounds(&self) -> Option<Bounds> {
        let [dx, dy, dz] = self.sweep_vector();
        let corners = self.profile.iter().chain(self.holes.iter().filter(|h| h.len() >= 3).flatten());
        bounds_of(corners.flat_map(|&[x, y]| [[x, y, 0.], [x + dx, y + dy, dz]].map(|p| self.placement.transform_point(p))))
    }

    /// Polygon area less the voids, multiplied by the perpendicular distance travelled.
    pub fn volume_mm3(&self) -> f64 {
        let [x, y, z] = self.direction;
        let length = x.hypot(y).hypot(z);
        if !length.is_finite() || length <= 1e-12 {
            return 0.;
        }
        let voids: f64 = self.holes.iter().map(|h| signed_area(h).abs()).sum();
        (signed_area(self.profile).abs() - voids) * self.depth_mm * (z / length).abs()
    }

    /// A straight, non-degenerate sweep; `true` for the negative profile normal.
    pub fn is_straight(&self) -> Option<bool> {
        let [x, y, z] = self.direction;
        let len = Vec3::from(self.direction).length();
        (len.is_finite() && len > 1e-12 && x == 0. && y == 0. && self.profile.len() >= 3).then_some(z < 0.)
    }

    /// The solid as a closed triangle mesh in parent coordinates, its faces looking outwards.
    /// Refuses invalid rings, placements or sweeps instead of returning walls without their caps.
    pub fn to_mesh(self) -> Result<Mesh, Refusal> {
        let mut rings = Vec::new();
        for source in std::iter::once(self.profile).chain(self.holes.iter().map(Vec::as_slice)) {
            if !source.iter().flatten().all(|x| x.is_finite()) {
                return Err(Refusal::Invalid);
            }
            let mut ring = source.to_vec();
            ring.dedup();
            if ring.len() > 1 && ring.first() == ring.last() {
                ring.pop();
            }
            if ring.len() < 3 {
                return Err(Refusal::Invalid);
            }
            rings.push(ring);
        }
        let mut points = Vec::new();
        let mut loops = Vec::new();
        for ring in &rings {
            let start = points.len();
            points.extend_from_slice(ring);
            loops.push(start..points.len());
        }
        let caps = fill_loops(&points, &loops).ok_or(Refusal::Invalid)?;
        let [dx, dy, dz] = self.sweep_vector();
        if !self.depth_mm.is_finite() || self.depth_mm <= 0. || !dz.is_finite() || dz == 0. {
            return Err(Refusal::Invalid);
        }
        let n = u32::try_from(points.len()).map_err(|_| Refusal::Limit)?;
        n.checked_mul(2).ok_or(Refusal::Limit)?;
        let place = |p: [f64; 3]| self.placement.transform_point(p);
        let mut positions: Vec<[f64; 3]> = points.iter().map(|&[x, y]| place([x, y, 0.])).collect();
        positions.extend(points.iter().map(|&[x, y]| place([x + dx, y + dy, dz])));
        let mut triangles = Vec::new();
        // Caps face away from the solid: the far one keeps the profile's turn, the near one is
        // flipped (and both swap for a sweep down).
        let up = dz >= 0.0;
        for &[a, b, c] in &caps {
            let (near, far) = ([a, c, b], [a + n, b + n, c + n]);
            if up {
                triangles.extend([near, far]);
            } else {
                let flip = |[a, b, c]: [u32; 3]| [a, c, b];
                triangles.extend([flip(near), flip(far)]);
            }
        }
        // Walls: the outer ring runs counter-clockwise, holes clockwise, so one rule turns every
        // wall outwards.
        let mut start = 0u32;
        for (index, ring) in rings.iter().enumerate() {
            let count = ring.len() as u32;
            let outward = (index == 0) == (signed_area(ring) > 0.0);
            for k in 0..count {
                let (a, b) = (start + k, start + (k + 1) % count.max(1));
                let [p, q, r, s] = if outward == up { [a, b, b + n, a + n] } else { [b, a, a + n, b + n] };
                triangles.extend([[p, q, r], [p, r, s]]);
            }
            start += count;
        }
        let mesh = Mesh::new(positions, triangles);
        if !mesh.positions().iter().flatten().all(|x| x.is_finite()) || !super::mend::shown_closed(&mesh) {
            return Err(Refusal::Invalid);
        }
        Ok(mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translated_profiles_keep_their_area_and_outward_caps() {
        let placement = Placement::default();
        for offset in [0., 100_000_000., 1_073_741_824.] {
            let profile = [[offset, offset], [offset, offset + 1.], [offset + 1., offset + 1.], [offset + 1., offset]];
            assert_eq!(signed_area(&profile), -1.);
            let extrusion =
                ProfileExtrusion { profile: &profile, holes: &[], analytic_rings: &[], depth_mm: 2., direction: [0., 0., 1.], placement: &placement };
            assert_eq!(extrusion.volume_mm3(), 2.);
            let mesh = extrusion.to_mesh().unwrap();
            assert!(super::super::mend::shown_closed(&mesh));
            assert!((mesh.volume_mm3() - 2.).abs() < 1e-12);
        }
    }

    #[test]
    fn sweep_caps_keep_long_thin_and_collinear_boundaries() {
        let placement = Placement::default();
        for profile in
            [vec![[0., 0.], [20_000_000., 0.], [20_000_000., 0.01], [0., 0.01]], vec![[0., 0.], [0.005, 0.], [10., 0.], [10., 1.], [0., 1.]]]
        {
            let extrusion =
                ProfileExtrusion { profile: &profile, holes: &[], analytic_rings: &[], depth_mm: 1., direction: [0., 0., 1.], placement: &placement };
            let mesh = extrusion.to_mesh().unwrap();
            assert!(super::super::mend::shown_closed(&mesh), "{profile:?}");
            assert!((mesh.volume_mm3() - extrusion.volume_mm3()).abs() < 1e-8);
        }
    }

    #[test]
    fn loops_are_filled_on_their_own_points_or_refused() {
        let square = |x: f64, y: f64, side: f64| vec![[x, y], [x + side, y], [x + side, y + side], [x, y + side]];
        let fill = |rings: &[Vec<[f64; 2]>]| {
            let points: Vec<[f64; 2]> = rings.concat();
            let loops: Vec<_> = rings
                .iter()
                .scan(0, |start, ring| {
                    let range = *start..*start + ring.len();
                    *start = range.end;
                    Some(range)
                })
                .collect();
            fill_loops(&points, &loops).map(|triangles| (points, triangles))
        };
        let (points, triangles) = fill(&[square(0., 0., 1.), square(-4., -4., 10.)]).unwrap();
        let area: f64 = triangles.iter().map(|t| signed_area(&t.map(|i| points[i as usize]))).sum();
        assert_eq!(area, 99.);
        assert!(fill(&[square(0., 0., 10.), square(20., 0., 1.)]).is_none(), "a hole outside the outline");
        assert!(fill(&[square(0., 0., 10.), square(1., 1., 5.), square(2., 2., 1.)]).is_none(), "a hole inside another");
        assert!(fill(&[square(0., 0., 10.), vec![[5., -1.], [6., -1.], [6., 1.], [5., 1.]]]).is_none(), "a hole across the outline");
    }

    #[test]
    fn placement_composes_and_transforms() {
        let parent = Placement { origin: [100., 0., 3000.], x_axis: [0., 1., 0.], ..Placement::default() };
        let child = Placement { origin: [2., 3., 4.], ..Placement::default() };
        let placed = Placement::compose(&parent, &child);
        assert_eq!(placed.origin, [97., 2., 3004.]);
        assert_eq!(placed.transform_point([1., 2., 3.]), [95., 3., 3007.]);
        assert_eq!(placed.transform_dir([1., 2., 3.]), [-2., 1., 3.]);
    }

    #[test]
    fn oblique_sweep_has_placed_bounds_and_perpendicular_height() {
        let frame = Placement { origin: [100., 200., 300.], x_axis: [0., 1., 0.], ..Placement::default() };
        let profile = ProfileExtrusion {
            profile: &[[0., 0.], [10., 0.], [10., 6.], [0., 6.]],
            holes: &[vec![[1., 1.], [1., 3.], [4., 3.], [4., 1.]]],
            analytic_rings: &[],
            direction: [3., 0., -4.],
            depth_mm: 10.,
            placement: &frame,
        };
        let bounds = profile.bounds().unwrap();
        assert_eq!(bounds, ([94., 200., 292.], [100., 216., 300.]));
        assert_eq!(profile.volume_mm3(), 432.);
        assert!(!boxes_overlap(bounds, ([100., 202., 294.], [102., 209., 299.]), 1e-6));
        assert!(boxes_overlap(bounds, ([99., 202., 294.], [102., 209., 299.]), 1e-6));
    }

    #[test]
    fn an_extrusion_with_a_hole_meshes_to_its_own_volume() {
        // An L-shaped (concave) outline with a square hole, swept up and down.
        let outline = [[0.0, 0.0], [400.0, 0.0], [400.0, 100.0], [100.0, 100.0], [100.0, 300.0], [0.0, 300.0]];
        let holes = [vec![[20.0, 20.0], [60.0, 20.0], [60.0, 60.0], [20.0, 60.0]]];
        let frame = Placement { origin: [10.0, 20.0, 30.0], ..Placement::default() };
        for direction in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            let extrusion = ProfileExtrusion { profile: &outline, holes: &holes, analytic_rings: &[], depth_mm: 50.0, direction, placement: &frame };
            let expected = (400.0 * 100.0 + 100.0 * 200.0 - 40.0 * 40.0) * 50.0;
            assert!((extrusion.volume_mm3() - expected).abs() < 1e-6);
            let mesh = extrusion.to_mesh().unwrap();
            assert!(mesh.is_closed());
            assert!((mesh.volume_mm3() - expected).abs() < 1e-6, "closed and outward");
        }
    }
}

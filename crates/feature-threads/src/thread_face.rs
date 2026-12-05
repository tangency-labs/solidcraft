//! Exact axial measurements of round faces and of a cone continuing a cylindrical shank.

use std::collections::BTreeSet;

use cad_values::Vec3;
use solidcraft_kernel::topology::TopoLoop;
use solidcraft_kernel::{Body, CylinderFace};
use solidcraft_kernel_api::record::brep::Surface;
use solidcraft_math::{Vec3Geom as _, line_point_distance};

use crate::ThreadError;

/// The radial profile of a cylinder or of a cone, measured from its apex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Profile {
    /// A constant cylinder radius.
    Cylinder(f64),
    /// The cone's half-angle in radians, with its input axis pointing away from the apex.
    Cone(f64),
}

/// A round face's axis, axial trim and linear radial profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxialFace {
    /// A point on the axis. For cones it is the apex.
    pub origin: [f64; 3],
    /// The unit axis, oriented consistently across faces.
    pub axis: [f64; 3],
    /// The lowest and highest distances along the axis from `origin`.
    pub extent: [f64; 2],
    /// Radius at the wide end, or the constant cylinder radius.
    pub radius: f64,
    /// Signed change in radius per unit along the axis.
    pub slope: f64,
    /// Whether material is on the outside of the face.
    pub internal: bool,
}

/// Why a neighbouring conical face cannot continue the shank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointGeometryError {
    /// The two axes do not coincide.
    NonCoaxial,
    /// The cone is internal or widens away from the selected end.
    Widens,
    /// The two surfaces do not meet at the shank's radius.
    RadiusMismatch,
}

/// Whether a direction must reverse to match the canonical orientation of a round face.
#[must_use]
pub fn reverses_axis([x, y, z]: [f64; 3]) -> bool {
    x + y * 1e-3 + z * 1e-6 < 0.0
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

impl AxialFace {
    /// Measure a round face bounded by rims normal to its axis and straight generators.
    /// Axial extremes occur at the vertices, including an apex if present.
    #[must_use]
    pub fn measure(origin: [f64; 3], axis: [f64; 3], profile: Profile, internal: bool, vertices: impl IntoIterator<Item = [f64; 3]>) -> Option<Self> {
        let raw_axis = Vec3::from(axis);
        let length = raw_axis.length();
        if !length.is_finite() || length == 0.0 {
            return None;
        }
        let original = raw_axis / length;
        let direction = if reverses_axis(arr(original)) { -original } else { original };
        let origin_point = Vec3::from(origin);
        let [start, end] = vertices
            .into_iter()
            .map(|p| (Vec3::from(p) - origin_point).dot(direction))
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], z| [lo.min(z), hi.max(z)]);
        let (radius, slope) = match profile {
            Profile::Cylinder(radius) => (radius, 0.0),
            Profile::Cone(half_angle) => {
                let slope = original.dot(direction) * half_angle.tan();
                (wide_end([start, end], slope) * slope, slope)
            }
        };
        (start.is_finite() && end > start && radius.is_finite() && radius > 0.0).then_some(Self {
            origin,
            axis: arr(direction),
            extent: [start, end],
            radius,
            slope,
            internal,
        })
    }

    /// Project a point into the face's axial coordinates.
    #[must_use]
    pub fn project(self, point: [f64; 3]) -> f64 {
        self.project_vec(Vec3::from(point))
    }

    fn project_vec(self, point: Vec3) -> f64 {
        (point - Vec3::from(self.origin)).dot(Vec3::from(self.axis))
    }

    /// Index of the end of the face that is closest in axial coordinates to a point.
    #[must_use]
    pub fn nearest_end(self, point: [f64; 3]) -> usize {
        let z = self.project(point);
        let [start, end] = self.extent;
        usize::from((z - start).abs() > (z - end).abs())
    }

    /// Evaluate the face's radial profile at an axial coordinate.
    fn radius_at(self, z: f64) -> f64 {
        self.radius + self.slope * (z - wide_end(self.extent, self.slope))
    }

    /// Measure a cone continuing this shank at the given rim in shank coordinates.
    ///
    /// Returns `(far_end, slope)` in shank coordinates. `None` means this cone ends at that
    /// rim and lies entirely towards the other end. The caller establishes edge adjacency.
    ///
    /// # Errors
    ///
    /// Returns the geometric reason the cone cannot continue the shank.
    pub fn point_at_end(self, cone: Self, low_end: bool, tol: f64) -> Result<Option<(f64, f64)>, PointGeometryError> {
        let axis = Vec3::from(self.axis);
        let cone_axis = Vec3::from(cone.axis);
        let cone_origin = Vec3::from(cone.origin);
        let offset = cone_origin - Vec3::from(self.origin);
        let axis_gap = line_point_distance(Vec3::ZERO, axis, offset);
        let origin_along = offset.dot(axis);
        let direction = cone_axis.dot(axis);
        if direction.abs() < 1.0 - 1e-9 || axis_gap > tol {
            return Err(PointGeometryError::NonCoaxial);
        }
        let [lo, hi] = cone.extent.map(|z| self.project_vec(cone_origin + cone_axis * z));
        let [start, end] = self.extent;
        let (end, far) = if low_end { (start, lo.min(hi)) } else { (end, lo.max(hi)) };
        if (far - end).abs() <= tol {
            return Ok(None);
        }
        let slope = direction * cone.slope;
        if (far - end) * slope >= 0.0 || cone.internal {
            return Err(PointGeometryError::Widens);
        }
        if (cone.radius_at((end - origin_along) / direction) - self.radius).abs() > tol {
            return Err(PointGeometryError::RadiusMismatch);
        }
        Ok(Some((far, slope)))
    }
}

fn wide_end([start, end]: [f64; 2], slope: f64) -> f64 {
    if slope < 0.0 { start } else { end }
}

/// A picked cylinder or cone, with the radius at the wider end and the signed change in
/// radius per unit along its axis. A cylinder has zero slope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadFace {
    pub index: usize,
    pub axis: CylinderFace,
    pub slope: f64,
}

impl ThreadFace {
    fn of(b: &Body, index: usize) -> Option<Self> {
        let exact = b.face_exact(index)?;
        let internal = !b.face_sense(index)?;
        let (origin, direction, profile) = match exact.surface {
            Surface::Cylinder { frame, radius } => {
                let z = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)).normalized()?;
                (Vec3::from(frame.origin), z, Profile::Cylinder(radius))
            }
            Surface::Cone { frame, radius_at_origin, half_angle } => {
                if !half_angle.is_finite() || half_angle == 0.0 {
                    return None;
                }
                let o = Vec3::from(frame.origin);
                let z = Vec3::from(frame.x_axis).cross(Vec3::from(frame.y_axis)).normalized()?;
                let apex = o + z * (-radius_at_origin / half_angle.tan());
                let dir = if half_angle > 0.0 { z } else { -z };
                (apex, dir, Profile::Cone(half_angle.abs()))
            }
            _ => return None,
        };
        let topo = b.topology();
        let mut vertices = Vec::new();
        for l in topo.face_loops(index)? {
            match l {
                TopoLoop::Edges(edges) => {
                    for (e, _) in edges {
                        if let Some([v0, v1]) = topo.edge_vertices(e as usize) {
                            for v in [v0, v1] {
                                if let Some(pt) = b.vertex_point(v as usize) {
                                    vertices.push(arr(pt));
                                }
                            }
                        }
                    }
                }
                TopoLoop::Vertex(v) => {
                    if let Some(pt) = b.vertex_point(v as usize) {
                        vertices.push(arr(pt));
                    }
                }
            }
        }
        let AxialFace { axis, extent: [start, end], radius, slope, .. } =
            AxialFace::measure(arr(origin), arr(direction), profile, internal, vertices)?;
        let axis = Vec3::from(axis).unit()?;
        Some(Self { index, axis: CylinderFace { axis_point: origin, axis, radius, start, end, internal }, slope })
    }

    fn geometry(self) -> AxialFace {
        let CylinderFace { axis_point, axis, radius, start, end, internal } = self.axis;
        AxialFace { origin: arr(axis_point), axis: arr(*axis), extent: [start, end], radius, slope: self.slope, internal }
    }

    /// Whether the radius changes enough across this face to thread it as a cone.
    #[must_use]
    pub fn is_conical(self, b: &Body) -> bool {
        self.slope.abs() * (self.axis.end - self.axis.start) > thread_point_tolerance(b)
    }
}

/// Find the exact trimmed face under a point before deciding whether it can be threaded.
#[must_use]
pub fn thread_face_at(b: &Body, p: Vec3) -> Option<(f64, ThreadFace)> {
    if b.is_mesh() {
        return None;
    }
    let (distance, index) = b.nearest_face(p)?;
    if distance > (b.size() * 0.05).max(1e-3) {
        return None;
    }
    Some((distance, ThreadFace::of(b, index)?))
}

/// A conical face across a round shank rim, reported in the shank's axial coordinates.
/// Return the rim's side (0 for the low end), the small or far end, and its signed slope.
///
/// # Errors
///
/// Refuses when no unique valid conical point adjoins the chosen shank end.
pub fn thread_point(b: &Body, shank: ThreadFace, from: Option<Vec3>) -> Result<(usize, f64, f64), ThreadError> {
    thread_point_at(b, shank, from.map(|p| shank.geometry().nearest_end(arr(p))))
}

/// Whether this pick has a point the thread can follow at either rim. A shank with two
/// points still qualifies: the user can pick the rim of the one to follow.
#[must_use]
pub fn has_thread_point(b: &Body, p: Vec3) -> bool {
    thread_face_at(b, p)
        .is_some_and(|(_, shank)| !shank.axis.internal && !shank.is_conical(b) && (0..2).any(|side| thread_point_at(b, shank, Some(side)).is_ok()))
}

fn thread_point_tolerance(b: &Body) -> f64 {
    (b.size() * 1e-7).max(1e-7)
}

fn thread_point_at(b: &Body, shank: ThreadFace, requested: Option<usize>) -> Result<(usize, f64, f64), ThreadError> {
    use std::collections::BTreeMap;

    let invalid = |why: &str| ThreadError::Invalid(why.into());
    let geometry = shank.geometry();
    let tol = thread_point_tolerance(b);
    let topo = b.topology();
    let mut face_edges = BTreeSet::new();
    for l in topo.face_loops(shank.index).unwrap_or_default() {
        if let TopoLoop::Edges(edges) = l {
            for (e, _) in edges {
                face_edges.insert(e);
            }
        }
    }
    let mut candidates = BTreeMap::new();
    for e in face_edges {
        let Some([v0, v1]) = topo.edge_vertices(e as usize) else { continue };
        let at = [v0, v1].into_iter().filter_map(|v| b.vertex_point(v as usize)).map(|pt| geometry.project(arr(pt)));
        for (side, end) in geometry.extent.into_iter().enumerate() {
            if requested.is_some_and(|s| s != side) || !at.clone().any(|z| (z - end).abs() <= tol) {
                continue;
            }
            for index in topo.edge_faces(e as usize).into_iter().filter(|&i| i != shank.index) {
                let Some(cone) = ThreadFace::of(b, index).filter(|c| c.slope != 0.0) else { continue };
                let Some((far, slope)) = geometry.point_at_end(cone.geometry(), side == 0, tol).map_err(|error| {
                    invalid(match error {
                        PointGeometryError::NonCoaxial => "the screw point is not on the shank's axis",
                        PointGeometryError::Widens => "the screw point widens away from the shank",
                        PointGeometryError::RadiusMismatch => "the screw point does not meet the shank at its radius",
                    })
                })?
                else {
                    continue;
                };
                if let Some((other, _)) = candidates.insert(side, (far, slope))
                    && (far - other).abs() > tol
                {
                    return Err(invalid("the shank end meets more than one screw point"));
                }
            }
        }
    }
    match candidates.len() {
        0 => Err(invalid("there is no conical screw point at the end of the shank")),
        1 => candidates.into_iter().next().map(|(side, (far, slope))| (side, far, slope)).ok_or_else(|| invalid("no screw point")),
        _ => Err(invalid("both ends meet a conical point: use `from` to choose an end")),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn measures_point_at_either_end_of_the_shank() {
        let origin = [0.0, 0.0, 0.0];
        let shank = AxialFace::measure(origin, [0.0, 0.0, -1.0], Profile::Cylinder(4.0), false, [[4.0, 0.0, 0.0], [4.0, 0.0, 3.0]]).unwrap();

        for (end, tip, direction, low_end) in [(0.0, -8.0, 1.0, true), (3.0, 11.0, -1.0, false)] {
            let apex = [0.0, 0.0, tip];
            let cone = AxialFace::measure(apex, [0.0, 0.0, direction], Profile::Cone(0.5_f64.atan()), false, [apex, [4.0, 0.0, end]]).unwrap();
            assert_eq!(shank.nearest_end(apex), usize::from(!low_end));
            let (far, slope) = shank.point_at_end(cone, low_end, 1e-7).unwrap().unwrap();
            assert_eq!(far, tip);
            assert!((slope - direction * 0.5).abs() < 1e-12);
            let offset = AxialFace { origin: [1.0, 0.0, tip], ..cone };
            assert_eq!(shank.point_at_end(offset, low_end, 1e-7), Err(PointGeometryError::NonCoaxial));
            let narrow = AxialFace { radius: 3.0, ..cone };
            assert_eq!(shank.point_at_end(narrow, low_end, 1e-7), Err(PointGeometryError::RadiusMismatch));
        }
    }
}

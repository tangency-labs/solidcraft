//! Geometry-only mask qualification for millimetre-scale opaque surface aging.
//! This is an opt-in CPU component, not a material or GPU executor selector.
use crate::ProductMesh;
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::Vec3;
use std::collections::BTreeMap;

const MAX_TRIANGLES: usize = 250_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CadWearError {
    InvalidOccurrence,
    NonOpaque,
    InvalidAngle,
    InvalidMesh,
    UnprovenShell,
    InvalidQuery,
}

impl std::fmt::Display for CadWearError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(match self {
            Self::InvalidOccurrence => "CAD wear requires one exact occurrence name",
            Self::NonOpaque => "CAD wear requires a wholly opaque body",
            Self::InvalidAngle => "CAD wear requires a minimum angle between zero and 180 degrees",
            Self::InvalidMesh => "CAD wear requires finite, nondegenerate indexed triangles and CAD face IDs within its budget",
            Self::UnprovenShell => "CAD wear requires one closed consistently outward shell",
            Self::InvalidQuery => "CAD wear requires finite coordinates and a positive width in millimetres",
        })
    }
}
impl std::error::Error for CadWearError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CadWearKind {
    ConvexEdge,
    ConcaveRecess,
}

#[derive(Clone, Copy)]
struct Segment {
    kind: CadWearKind,
    a: Vec3,
    b: Vec3,
}

#[derive(Clone, Copy)]
struct EdgeUse {
    a: usize,
    b: usize,
    face: u32,
    triangle: usize,
    normal: Vec3,
}

/// Immutable, occurrence-local CPU masks derived from a `ProductMesh`'s
/// captured world-space corners. Face identities, not tessellation diagonals,
/// own every classified edge. This assumes trusted CAD tessellation without
/// self intersections; it is not a general mesh repair or a topology oracle.
pub struct CadWearField {
    occurrence: String,
    faces: BTreeMap<u32, Vec<Segment>>,
}

fn root(set: &mut [usize], mut x: usize) -> usize {
    while x != set[x] {
        set[x] = set[set[x]];
        x = set[x];
    }
    x
}

fn unit(v: Vec3) -> Result<Vec3, CadWearError> {
    let len = v.x.hypot(v.y).hypot(v.z);
    if len <= 1e-14 || !len.is_finite() {
        return Err(CadWearError::InvalidMesh);
    }
    Ok(v / len)
}

impl CadWearField {
    pub fn from_opaque_body(
        body: &ProductMesh,
        min_angle_degrees: f64,
    ) -> Result<Self, CadWearError> {
        if body.name.is_empty() || body.name.starts_with("__render_stage__/") {
            return Err(CadWearError::InvalidOccurrence);
        }
        if body.opacity != 1.0
            || body.transmission.is_some()
            || body
                .faces
                .iter()
                .any(|f| f.opacity != 1.0 || f.transmission.is_some())
        {
            return Err(CadWearError::NonOpaque);
        }
        if !min_angle_degrees.is_finite() || !(0. < min_angle_degrees && min_angle_degrees < 180.) {
            return Err(CadWearError::InvalidAngle);
        }
        let mesh = body.mesh.as_ref();
        let triangles = mesh.triangles.len();
        if !(4..=MAX_TRIANGLES).contains(&triangles) || mesh.tri_face.len() != triangles {
            return Err(CadWearError::InvalidMesh);
        }
        let origin = mesh
            .positions
            .get(mesh.triangles[0][0] as usize)
            .copied()
            .ok_or(CadWearError::InvalidMesh)?;
        let mut keys = BTreeMap::new();
        let mut points = Vec::new();
        let mut weld = |i: u32| -> Result<usize, CadWearError> {
            let p = mesh
                .positions
                .get(i as usize)
                .copied()
                .ok_or(CadWearError::InvalidMesh)?;
            if !p.is_finite() {
                return Err(CadWearError::InvalidMesh);
            }
            // Per-corner rendering buffers legitimately duplicate CAD
            // vertices. Weld exactly (canonicalizing signed zero) only.
            let k = [p.x, p.y, p.z].map(|x| if x == 0. { 0 } else { x.to_bits() });
            Ok(*keys.entry(k).or_insert_with(|| {
                points.push(p);
                points.len() - 1
            }))
        };
        let mut corners = Vec::with_capacity(triangles);
        for &[a, b, c] in &mesh.triangles {
            corners.push([weld(a)?, weld(b)?, weld(c)?]);
        }
        let mut edges = BTreeMap::<[usize; 2], [Option<EdgeUse>; 2]>::new();
        let (mut volume, mut volume_sum) = (0., 0.);
        for (i, (&[a, b, c], &face)) in corners.iter().zip(&mesh.tri_face).enumerate() {
            if a == b || b == c || a == c {
                return Err(CadWearError::InvalidMesh);
            }
            let [p, q, r] = [points[a], points[b], points[c]];
            let n = unit((q - p).cross(r - p))?;
            let dv = (p - origin).dot((q - origin).cross(r - origin));
            volume += dv;
            volume_sum += dv.abs();
            for (a, b) in [(a, b), (b, c), (c, a)] {
                let key = [a.min(b), a.max(b)];
                let pair = edges.entry(key).or_default();
                let slot = pair
                    .iter_mut()
                    .find(|p| p.is_none())
                    .ok_or(CadWearError::UnprovenShell)?;
                *slot = Some(EdgeUse {
                    a,
                    b,
                    face,
                    triangle: i,
                    normal: n,
                });
            }
        }
        // Positive signed volume is required in addition to pair winding.
        // Reject multiple components instead of attributing one component's
        // orientation evidence to another (e.g. a reversed inner shell).
        let margin = volume_sum * f64::EPSILON * 32. * triangles as f64;
        if !volume.is_finite() || !(volume > margin) {
            return Err(CadWearError::UnprovenShell);
        }
        let minimum = min_angle_degrees.to_radians();
        let mut components: Vec<_> = (0..triangles).collect();
        let mut faces = BTreeMap::<u32, Vec<Segment>>::new();
        for pair in edges.into_values() {
            let [Some(a), Some(b)] = pair else {
                return Err(CadWearError::UnprovenShell);
            };
            if a.a != b.b || a.b != b.a {
                return Err(CadWearError::UnprovenShell);
            }
            let r = root(&mut components, a.triangle);
            let s = root(&mut components, b.triangle);
            components[r.max(s)] = r.min(s);
            if a.face == b.face {
                continue;
            }
            let tangent = unit(points[a.b] - points[a.a])?;
            let sine = tangent.dot(a.normal.cross(b.normal));
            let cosine = a.normal.dot(b.normal);
            if sine.abs() <= 1e-12 && cosine < 0. {
                return Err(CadWearError::UnprovenShell);
            }
            let angle = sine.atan2(cosine);
            if angle.abs() >= minimum {
                let kind = if angle > 0. {
                    CadWearKind::ConvexEdge
                } else {
                    CadWearKind::ConcaveRecess
                };
                let segment = Segment {
                    kind,
                    a: points[a.a],
                    b: points[a.b],
                };
                faces.entry(a.face).or_default().push(segment);
                faces.entry(b.face).or_default().push(segment);
            }
        }
        let first = root(&mut components, 0);
        if (1..triangles).any(|i| root(&mut components, i) != first) {
            return Err(CadWearError::UnprovenShell);
        }
        Ok(Self {
            occurrence: body.name.clone(),
            faces,
        })
    }

    /// Return the strongest local smoothstep mask for this verified CAD face.
    /// The caller must pass the actual hit point on the face. The field can
    /// be reused only for the same captured occurrence and geometry revision.
    pub fn mask(
        &self,
        occurrence: &str,
        face: u32,
        kind: CadWearKind,
        point_mm: Vec3,
        width_mm: f64,
    ) -> Result<f64, CadWearError> {
        if !point_mm.is_finite() || !width_mm.is_finite() || !(1e-9..=1e6).contains(&width_mm) {
            return Err(CadWearError::InvalidQuery);
        }
        if occurrence != self.occurrence {
            return Ok(0.);
        }
        let Some(edges) = self.faces.get(&face) else {
            return Ok(0.);
        };
        let mut value = 0_f64;
        for e in edges.iter().filter(|e| e.kind == kind) {
            let direction = e.b - e.a;
            let position = point_mm - e.a;
            let along = (position.dot(direction) / direction.dot(direction)).clamp(0., 1.);
            let delta = position - direction * along;
            let distance = delta.x.hypot(delta.y).hypot(delta.z);
            if !distance.is_finite() {
                return Err(CadWearError::InvalidQuery);
            }
            let t = (1. - distance / width_mm).max(0.);
            value = value.max(t * t * (3. - 2. * t));
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::Mesh;
    use std::sync::Arc;

    fn l_coupon(duplicate_corners: bool, shift: Vec3) -> ProductMesh {
        let footprint = [(0., 0.), (2., 0.), (2., 1.), (1., 1.), (1., 2.), (0., 2.)];
        let mut positions = Vec::new();
        for z in [0., 1.] {
            positions.extend(footprint.map(|(x, y)| Vec3::new(x, y, z) + shift));
        }
        let mut triangles = Vec::new();
        let mut tri_face = Vec::new();
        let mut add = |t, face| {
            triangles.push(t);
            tri_face.push(face);
        };
        for i in 1..5 {
            add([0, i + 1, i], 0);
            add([6, 6 + i, 7 + i], 1);
        }
        for i in 0..6 {
            let j = (i + 1) % 6;
            add([i, j, j + 6], 2 + i);
            add([i, j + 6, i + 6], 2 + i);
        }
        if duplicate_corners {
            let mut corners = Vec::new();
            for t in &mut triangles {
                *t = t.map(|i| {
                    corners.push(positions[i as usize]);
                    (corners.len() - 1) as u32
                });
            }
            positions = corners;
        }
        ProductMesh {
            name: "L bracket /#42".into(),
            mesh: Arc::new(Mesh {
                positions,
                triangles,
                tri_face,
                ..Default::default()
            }),
            color: [128; 3],
            opacity: 1.,
            surface: None,
            transmission: None,
            faces: Vec::new(),
        }
    }

    #[test]
    fn exact_render_corner_weld_preserves_mm_mask_and_sign() {
        for duplicate in [false, true] {
            for shift in [Vec3::ZERO, Vec3::new(1e8, -1e8, 1e8)] {
                let body = l_coupon(duplicate, shift);
                let field = CadWearField::from_opaque_body(&body, 12.).unwrap();
                let p = Vec3::new(1.25, 1., 0.5) + shift;
                let cv = |name, face, kind| field.mask(name, face, kind, p, 0.5).unwrap();
                assert_eq!(cv(&body.name, 4, CadWearKind::ConcaveRecess), 0.5);
                assert_eq!(cv(&body.name, 4, CadWearKind::ConvexEdge), 0.);
                assert_eq!(cv(&body.name, 5, CadWearKind::ConcaveRecess), 0.5);
                assert_eq!(cv(&body.name, 0, CadWearKind::ConcaveRecess), 0.);
                assert_eq!(cv("L bracket /#43", 4, CadWearKind::ConcaveRecess), 0.);
                // The center of a rectangular side is on its tessellation
                // diagonal. A fictitious triangle seam must not trigger.
                assert_eq!(
                    field
                        .mask(
                            &body.name,
                            4,
                            CadWearKind::ConvexEdge,
                            Vec3::new(1.5, 1., 0.5) + shift,
                            0.1
                        )
                        .unwrap(),
                    0.
                );
                assert_eq!(
                    field
                        .mask(
                            &body.name,
                            2,
                            CadWearKind::ConvexEdge,
                            Vec3::new(1., 0., 0.25) + shift,
                            0.5
                        )
                        .unwrap(),
                    0.5
                );
            }
        }
    }

    #[test]
    fn open_flipped_unmatched_or_optical_geometry_fails_closed() {
        let build = |b| CadWearField::from_opaque_body(b, 12.).err();
        let mut open = l_coupon(true, Vec3::ZERO);
        let mesh = Arc::make_mut(&mut open.mesh);
        mesh.triangles.pop();
        mesh.tri_face.pop();
        assert_eq!(build(&open), Some(CadWearError::UnprovenShell));
        let mut flipped = l_coupon(false, Vec3::ZERO);
        for tri in &mut Arc::make_mut(&mut flipped.mesh).triangles {
            tri.swap(1, 2);
        }
        assert_eq!(build(&flipped), Some(CadWearError::UnprovenShell));
        let mut crack = l_coupon(true, Vec3::ZERO);
        Arc::make_mut(&mut crack.mesh).positions[0].x += 1e-9;
        assert_eq!(build(&crack), Some(CadWearError::UnprovenShell));
        let mut absent_face = l_coupon(false, Vec3::ZERO);
        Arc::make_mut(&mut absent_face.mesh).tri_face.pop();
        assert_eq!(build(&absent_face), Some(CadWearError::InvalidMesh));
        let mut glass = l_coupon(false, Vec3::ZERO);
        glass.transmission =
            Some(crate::transmission::Transmission::new(Vec3::ZERO, None).unwrap());
        assert_eq!(build(&glass), Some(CadWearError::NonOpaque));
    }
}

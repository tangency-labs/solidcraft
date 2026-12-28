//! Which edges of a closed body its own faces hide from an eye, whatever the distance. Display
//! only: a renderer leaves such an edge out rather than trust its depth, which says little about
//! an edge a millimetre behind a wall when a pixel is ten millimetres across.
//!
//! Near a point of an edge, the outside of the body is the wedge its two faces open. Where the
//! wedge is less than half a turn (an inner corner: a boss on a plate), the eye must be in front
//! of both faces to see the edge; where it is more (an outer corner), in front of one of them.
//! Only flat faces are used: one tells the first case, both are needed for the second.

use crate::vec_geom::Vec3Geom as _;
use cad_mesh::Mesh;
use cad_values::Vec3;

/// How far a face must turn away from the eye to count (the sine of the angle between its plane
/// and the view, about 6°): more than the rounding of a normal stored in a few bits.
pub const TURNED_AWAY: f64 = 0.1;

/// The most vertices of a face that are looked at for one of its edges: a face with more is left
/// undecided, so a round face with thousands of edges on it stays cheap.
const MOST_VERTICES: usize = 4096;

/// The flat faces beside an edge that tell whether the body hides it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSides {
    /// Their outward normals; zero for a face that is not flat.
    pub normals: [Vec3; 2],
    /// An inner corner: one of them turned away hides the edge. Else both must be.
    pub inner: bool,
}

impl EdgeSides {
    /// Whether the body hides the edge from an eye in direction `toward` (a unit vector) of it.
    #[must_use]
    pub fn hidden_from(&self, toward: Vec3) -> bool {
        let away = self.normals.map(|n| n.dot(toward) < -TURNED_AWAY);
        if self.inner {
            away[0] || away[1]
        } else {
            away[0] && away[1]
        }
    }

    /// The same with the normals changed by `turn` (the body placed elsewhere).
    #[must_use]
    pub fn turned(&self, turn: impl Fn(Vec3) -> Vec3) -> EdgeSides {
        EdgeSides {
            normals: self.normals.map(turn),
            inner: self.inner,
        }
    }
}

/// For each edge of `mesh`, the display mesh of a closed body, its [`EdgeSides`]; `None` where they
/// can't tell. Empty when the mesh does not enclose a volume with its faces outward.
#[must_use]
pub fn edge_sides(mesh: &Mesh) -> Vec<Option<EdgeSides>> {
    if mesh.edge_faces.is_empty() {
        return Vec::new();
    }
    let at = |k: u32| mesh.positions.get(k as usize).copied();
    let origin = mesh.positions.first().copied().unwrap_or(Vec3::ZERO);
    let volume: f64 = mesh
        .triangles
        .iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(at);
            Some((a? - origin).dot((b? - origin).cross(c? - origin)))
        })
        .sum();
    if volume.is_nan() || volume <= 0.0 || mesh.tri_face.len() != mesh.triangles.len() {
        return Vec::new();
    }
    let faces = mesh
        .edge_faces
        .iter()
        .flatten()
        .copied()
        .max()
        .map_or(0, |f| f as usize + 1);
    // A label past the triangles there are is no face of this mesh.
    if faces > mesh.triangles.len() {
        return Vec::new();
    }
    let mut vertices: Vec<Vec<u32>> = vec![Vec::new(); faces];
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if let Some(list) = vertices.get_mut(*f as usize) {
            list.extend_from_slice(t);
        }
    }
    for list in &mut vertices {
        list.sort_unstable();
        list.dedup();
    }
    let size = mesh
        .positions
        .iter()
        .map(|p| (*p - origin).len())
        .fold(0.0, f64::max);
    let slack = 1e-6 * size;
    // The heights of a face's vertices over the plane through `p` square to `n`: the least and the most.
    let heights = |list: &[u32], p: Vec3, n: Vec3| {
        list.iter()
            .filter_map(|k| at(*k))
            .map(|q| (q - p).dot(n))
            .fold((0.0f64, 0.0f64), |(lo, hi), h| (lo.min(h), hi.max(h)))
    };
    let flat: Vec<Option<(Vec3, Vec3)>> = vertices
        .iter()
        .map(|list| {
            let first = *list.first()?;
            let (p, n) = (at(first)?, mesh.normals.get(first as usize)?.normalized()?);
            let alike = list.iter().all(|k| {
                mesh.normals
                    .get(*k as usize)
                    .is_some_and(|m| (*m - n).len() < 1e-6)
            });
            let (lo, hi) = heights(list, p, n);
            (alike && hi - lo <= slack).then_some((p, n))
        })
        .collect();
    let flat_at = |f: u32| flat.get(f as usize).copied().flatten();
    let count = |f: u32| vertices.get(f as usize).map_or(usize::MAX, Vec::len);
    mesh.edge_faces
        .iter()
        .map(|beside| {
            let &[f, g] = beside.as_slice() else {
                return None;
            };
            if f == g {
                return None;
            }
            // The other face over the plane of a flat one: above it all round the edge is an inner
            // corner, below it an outer one.
            let (flat_face, other) = match (flat_at(f), flat_at(g)) {
                (Some(_), Some(_)) if count(f) < count(g) => (g, f),
                (Some(_), _) => (f, g),
                (None, Some(_)) => (g, f),
                (None, None) => return None,
            };
            let (p, n) = flat_at(flat_face)?;
            let list = vertices
                .get(other as usize)
                .filter(|l| l.len() <= MOST_VERTICES)?;
            let (lo, hi) = heights(list, p, n);
            let inner = match (lo < -slack, hi > slack) {
                (false, true) => true,
                (true, false) => false,
                _ => return None,
            };
            let across = flat_at(other).map(|(_, m)| m);
            // At an outer corner a face that is not flat could still turn toward the eye.
            if !inner && across.is_none() {
                return None;
            }
            Some(EdgeSides {
                normals: [n, across.unwrap_or(Vec3::ZERO)],
                inner,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "edge_sides_tests.rs"]
mod tests;

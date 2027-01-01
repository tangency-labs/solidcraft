//! Conservative reconstruction of mechanical meshes from certified straight-extrusion parts.
//! Geometry is inferred from closed, manifold input, never from a display mesh.
//!
//! Deviations: no upstream counterpart. No recursion.

use solidcore_kernel::math::det;
use std::collections::{BTreeMap, VecDeque};

use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{Vec2, Vec3};
use solidcore_kernel::prism::profile::{Loop2, Region2, Seg2};
use solidcore_kernel::{Brep, FaceId, Result, SolidError};

use self::faceted::Folds;
use self::geometry::{
    MeshPlane, PlanarVector, circle, corners, distance_to_segment, nest_regions, normalize,
    polygon, ring_at_sharpest_corner, segment_length,
};

mod cap;
mod crossed;
mod curves;
mod faceted;
mod geometry;
mod native;
mod overlap;
mod parts;
mod topology;

#[cfg(test)]
mod tests;

/// Owned source triangles used only by mesh reconstruction, never a solid's display mesh.
#[derive(Clone, Debug, Default)]
struct TriMesh {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
}

impl TriMesh {
    fn size(&self) -> f64 {
        mesh_size(&self.positions)
    }

    /// Signed source volume about a source point, avoiding cancellation from world translation.
    fn volume(&self) -> f64 {
        let origin = self.positions.first().copied().unwrap_or(Vec3::ZERO);
        let mut volume = solidcore_faceted::mesh_reduce::volume::Volume::new(origin);
        for &[a, b, c] in &self.triangles {
            if let (Some(a), Some(b), Some(c)) = (
                self.positions.get(a as usize),
                self.positions.get(b as usize),
                self.positions.get(c as usize),
            ) {
                volume.add([*a, *b, *c]);
            }
        }
        volume.value()
    }
}

/// Diagonal of the bounding box, used to scale the certification tolerances.
fn mesh_size(positions: &[Vec3]) -> f64 {
    let Some(&first) = positions.first() else {
        return 0.;
    };
    let (lo, hi) = positions.iter().fold((first, first), |(lo, hi), p| {
        (
            Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z)),
            Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z)),
        )
    });
    (hi - lo).length()
}

/// Maximum input triangle count. A mesh may also carry up to three vertices per triangle of this limit.
pub const MAX_TRIANGLES: usize = 200_000;
/// Fitting compares source triangles with profile segments, so it keeps its own, smaller budget
/// than the faceted conversion, whose cost grows only with the mesh's topology.
const MAX_ANALYTIC_TRIANGLES: usize = 50_000;
const MAX_BOUNDARY: usize = 8192;
/// Nesting certification runs two planar booleans per pair of boundary loops,
/// so the loop count (not the segment count) bounds its cost: 50 loops (an
/// outline with 49 holes) is at most 1225 pairs and 2450 booleans.
const MAX_LOOPS: usize = 50;
/// Point and segment tests of a source against a fitted section, for the wall checks.
const MAX_WALL_WORK: usize = 32_000_000;

/// A malformed mesh or a reconstruction that fails a certificate.
fn invalid(message: &'static str) -> SolidError {
    SolidError::invalid_input("reconstruct mesh", message)
}

/// Version of this producer's face, edge and vertex construction order.
/// Bump this when either representation changes that order; applications include the
/// version in source-bound geometry identities rather than assuming an unstated order.
pub const FACE_ORDER_VERSION: u32 = 1;

/// How the converter represented the source mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconstructionKind {
    /// Certified planes and circular cylinders, including planar shoulders.
    Analytic,
    /// The source mesh's planar facets, with adjacent coplanar triangles joined.
    Faceted,
}

/// A converted solid and the representation selected from its source geometry.
#[derive(Debug)]
pub struct MeshReconstruction {
    /// The closed reconstructed solid.
    pub body: Brep,
    /// Whether analytic reconstruction was certified or the source facets were retained.
    pub kind: ReconstructionKind,
    /// The faces with their numbers, where those are not their places in the body's record (`None`):
    /// where the sides of a fold were joined into one face, or parts of the mesh were united. The
    /// numbers are those of the mesh's facets without either, in [`FACE_ORDER_VERSION`]'s order. A
    /// face may have several, and pieces of one facet share its number; a facet that is gone has
    /// no face.
    pub face_numbers: Option<Vec<(FaceId, u32)>>,
    /// The representation whose faces the numbers count: `kind`, but the facets for united parts.
    pub numbered: ReconstructionKind,
    /// Parts of the mesh may still run through each other in `body`: they share material and
    /// could not be united, or were too many triangles to tell. Its volume may count the shared
    /// material twice.
    pub overlapping: bool,
    /// For a mesh whose parts were united, the solid whose faces' places in its record name the
    /// faces in designs SolidCraft 0.72.0 saved.
    pub united: Option<PlacesIn>,
}

/// The solid 0.72.0 made of a mesh whose parts are united now. It named the faces of united parts
/// by their places in the solid, kept both sides of a fold, and did not unite parts that meet
/// along an edge alone.
#[derive(Debug)]
pub enum PlacesIn {
    /// The solid itself.
    Body,
    /// The mesh's facets, whose places are [`MeshReconstruction::face_numbers`].
    Facets,
    /// The united parts with both sides of every fold.
    Unfolded {
        /// That solid.
        body: Box<Brep>,
        /// Its faces, each with the face of [`MeshReconstruction::body`] it is or is part of.
        faces: Vec<(FaceId, FaceId)>,
    },
}

/// Why [`reconstruct_with_diagnostics`] gave no solid: a kernel failure, or the faceted
/// representation failing a validity check, named with its detail.
#[derive(Debug)]
pub enum ReconstructionError {
    /// The kernel's own failure.
    Kernel(SolidError),
    /// The faceted solid failed the validity check `check`, with its detail when it gave one.
    FacetedValidity {
        /// The check that failed.
        check: &'static str,
        /// What it found, when it said.
        detail: Option<String>,
    },
}

impl From<SolidError> for ReconstructionError {
    fn from(error: SolidError) -> Self {
        Self::Kernel(error)
    }
}

/// Convert a closed indexed source mesh to certified analytic geometry or its own facets.
/// Analytic work limits and failed certificates select the faceted representation of the
/// unchanged welded source; they never refuse a closed mesh solely because it is complex.
///
/// # Errors
/// Malformed source geometry, an invalid tolerance, an original input over its hard budget,
/// cancellation, or a kernel failure while constructing or exporting the solid.
pub fn reconstruct(
    k: &mut Kernel,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> Result<MeshReconstruction> {
    reconstruct_with_diagnostics(k, positions, triangles, tolerance).map_err(|error| match error {
        ReconstructionError::Kernel(error) => error,
        ReconstructionError::FacetedValidity { check, .. } => invalid(check),
    })
}

/// [`reconstruct`], with a failed faceted validity check named apart from other failures.
///
/// # Errors
/// As [`reconstruct`].
pub fn reconstruct_with_diagnostics(
    k: &mut Kernel,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> std::result::Result<MeshReconstruction, ReconstructionError> {
    convert(
        k,
        positions,
        triangles,
        tolerance,
        Strips::Close,
        Overlaps::Unite,
    )
}

/// [`reconstruct_with_diagnostics`] of a mesh a repair changed: [`Strips::LeaveOpen`].
///
/// # Errors
/// As [`reconstruct`].
pub fn reconstruct_leaving_strips_open(
    k: &mut Kernel,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> std::result::Result<MeshReconstruction, ReconstructionError> {
    convert(
        k,
        positions,
        triangles,
        tolerance,
        Strips::LeaveOpen,
        Overlaps::Unite,
    )
}

/// What becomes of the sides that strips of zero-area triangles leave open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strips {
    /// They are split at the strip's corners, so both sides of the strip share them.
    Close,
    /// They stay open, and the mesh is refused for them. For a mesh a repair changed: the repair
    /// can cut a notch where both sides of a strip share a split point, and the strip's triangles
    /// still join the notch's sides, so closed along them the notch would become part of the solid
    /// without a word (#38555).
    LeaveOpen,
}

/// What becomes of parts of a mesh that run through each other, where the source's own facets
/// are kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overlaps {
    /// They are united into one solid.
    #[default]
    Unite,
    /// Each keeps its own closed shell, and the shared volume counts twice: the solid built
    /// before parts were united (#37394), with a face per facet in the source's order, for a
    /// caller that refers to its faces by that order.
    Keep,
}

/// [`reconstruct_with_diagnostics`], with what becomes of open strips and of parts that run
/// through each other.
///
/// # Errors
/// As [`reconstruct`].
pub fn convert(
    k: &mut Kernel,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
    strips: Strips,
    overlaps: Overlaps,
) -> std::result::Result<MeshReconstruction, ReconstructionError> {
    if !tolerance.is_finite() || !(1e-6..=1.).contains(&tolerance) {
        return Err(invalid("tolerance must be between 0.000001 and 1 mm").into());
    }
    let mesh = weld(positions, triangles, tolerance, strips)?;
    let mut edges: BTreeMap<(u32, u32), (usize, i32)> = BTreeMap::new();
    for &[a, b, c] in &mesh.triangles {
        let (Some(pa), Some(pb), Some(pc)) = (
            mesh.positions.get(a as usize),
            mesh.positions.get(b as usize),
            mesh.positions.get(c as usize),
        ) else {
            return Err(invalid("triangle refers to a missing vertex").into());
        };
        // Welding dropped the triangles of no area.
        if normalize((*pb - *pa).cross(*pc - *pa)).is_none() {
            return Err(invalid("degenerate triangle").into());
        }
        for (a, b) in [(a, b), (b, c), (c, a)] {
            let entry = edges.entry((a.min(b), a.max(b))).or_default();
            entry.0 += 1;
            entry.1 += if a < b { 1 } else { -1 };
        }
    }
    check_edge_uses(&mesh, &edges)?;
    if let Some(body) = analytic(k, &mesh, tolerance)? {
        return Ok(MeshReconstruction {
            body,
            kind: ReconstructionKind::Analytic,
            face_numbers: None,
            numbered: ReconstructionKind::Analytic,
            overlapping: false,
            united: None,
        });
    }
    // The fitted solids above hold the source's volume or are unions; only the source's own
    // facets keep parts that run through each other apart.
    let overlapping = match overlap::resolve(k, &mesh, tolerance, overlaps)? {
        overlap::Shells::United(made) => return Ok(*made),
        overlap::Shells::Apart => false,
        overlap::Shells::Overlapping => true,
    };
    // Parts kept apart are kept as they were, with both sides of a fold.
    let folds = if overlapping && overlaps == Overlaps::Keep {
        Folds::Apart
    } else {
        Folds::Joined
    };
    let (made, _) = faceted::build_traced(k, &mesh, folds)?;
    Ok(MeshReconstruction {
        overlapping,
        ..made
    })
}

/// The certified planes and cylinders of a welded, closed mesh; `None` when no certificate
/// holds, or the mesh is past the analytic work bound.
fn analytic(k: &mut Kernel, mesh: &TriMesh, tolerance: f64) -> Result<Option<Brep>> {
    if mesh.triangles.len() > MAX_ANALYTIC_TRIANGLES {
        return Ok(None);
    }
    for (axis, _) in parts::axes(mesh) {
        if let Some(body) = extrusion(k, mesh, axis, tolerance)? {
            return Ok(Some(body));
        }
    }
    if let Some(body) = parts::reconstruct(k, mesh, tolerance)? {
        return Ok(Some(body));
    }
    Ok(crossed::reconstruct(k, mesh, tolerance)?.ok())
}

/// Count every invalid edge use and give one deterministic example in mesh coordinates.
fn check_edge_uses(mesh: &TriMesh, edges: &BTreeMap<(u32, u32), (usize, i32)>) -> Result<()> {
    let (mut open, mut nonmanifold, mut inconsistent) = (0, 0, 0);
    let mut first = None;
    for (&edge, &(count, balance)) in edges {
        match count {
            1 => open += 1,
            2 if balance == 0 => continue,
            2 => inconsistent += 1,
            _ => nonmanifold += 1,
        }
        first.get_or_insert(edge);
    }
    if let Some((a, b)) = first {
        let point = |i: u32| {
            mesh.positions
                .get(i as usize)
                .map(|p| [p.x, p.y, p.z])
                .ok_or_else(|| invalid("triangle refers to a missing vertex"))
        };
        return Err(SolidError::MeshTopology {
            open,
            nonmanifold,
            inconsistent,
            start: point(a)?,
            end: point(b)?,
        });
    }
    Ok(())
}

fn check_budget(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<()> {
    if triangles.len() > MAX_TRIANGLES {
        return Err(invalid(
            "mesh exceeds the conversion limit of 200000 triangles",
        ));
    }
    if positions.len() > MAX_TRIANGLES * 3 {
        return Err(invalid(
            "mesh exceeds the conversion limit of 600000 vertices",
        ));
    }
    Ok(())
}

/// Merge nearby source vertices, discard degenerate triangles and unused vertices, and enforce bounded welding work.
fn weld(
    source_positions: &[Vec3],
    source_triangles: &[[u32; 3]],
    tolerance: f64,
    strips: Strips,
) -> Result<TriMesh> {
    check_budget(source_positions, source_triangles)?;
    let size = mesh_size(source_positions);
    let epsilon = (size.max(1.) * 1e-7).min(tolerance * 0.01).max(1e-9);
    if !epsilon.is_finite()
        || source_positions.iter().any(|p| {
            [p.x, p.y, p.z]
                .iter()
                .any(|v| !v.is_finite() || (v / epsilon).abs() > 1e15)
        })
    {
        return Err(invalid("mesh coordinates exceed the conversion budget"));
    }
    let key = |p: Vec3| {
        (
            (p.x / epsilon).floor() as i64,
            (p.y / epsilon).floor() as i64,
            (p.z / epsilon).floor() as i64,
        )
    };
    let mut grid = BTreeMap::<_, Vec<u32>>::new();
    let mut positions: Vec<Vec3> = Vec::new();
    let mut remap = Vec::new();
    let mut comparisons = 0usize;
    for &p in source_positions {
        let k = key(p);
        let mut found = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &i in grid
                        .get(&(k.0 + dx, k.1 + dy, k.2 + dz))
                        .into_iter()
                        .flatten()
                    {
                        comparisons += 1;
                        if comparisons > 8_000_000 {
                            return Err(invalid("vertex welding exceeds its work budget"));
                        }
                        if positions
                            .get(i as usize)
                            .is_some_and(|q| q.distance(p) <= epsilon)
                        {
                            found = Some(i);
                            break;
                        }
                    }
                }
            }
        }
        let i = if let Some(i) = found {
            i
        } else {
            let i = u32::try_from(positions.len()).map_err(|_| invalid("too many vertices"))?;
            positions.push(p);
            grid.entry(k).or_default().push(i);
            i
        };
        remap.push(i);
    }
    // Preserve a closed collinear sliver's T-junction by splitting the sole triangle on
    // its long edge. Other zero-area triangles add no surface and are discarded.
    // A sliver is a triangle whose third corner lies within the weld distance of its long
    // side: the distance at which two corners are one vertex. Kept as a face, such a needle
    // runs its short sides back along its long one, closer than the kernel's tolerance, and
    // the solid fails the check booleans run (#18259).
    let mut kept = Vec::new();
    let mut slivers = Vec::new();
    for &[a, b, c] in source_triangles {
        let (Some(&a), Some(&b), Some(&c)) = (
            remap.get(a as usize),
            remap.get(b as usize),
            remap.get(c as usize),
        ) else {
            return Err(invalid("missing triangle vertex"));
        };
        let (Some(&pa), Some(&pb), Some(&pc)) = (
            positions.get(a as usize),
            positions.get(b as usize),
            positions.get(c as usize),
        ) else {
            return Err(invalid("missing triangle vertex"));
        };
        let cross = (pb - pa).cross(pc - pa);
        let long = [
            (pa.distance(pb), c, a, b),
            (pb.distance(pc), a, b, c),
            (pc.distance(pa), b, c, a),
        ]
        .into_iter()
        .max_by(|x, y| x.0.total_cmp(&y.0));
        let thin = long.is_some_and(|(length, ..)| cross.length() <= epsilon * length);
        if normalize(cross).is_some() && !thin {
            kept.push([a, b, c]);
        } else if a != b && b != c && c != a {
            // A needle with area keeps its triangle, for when no kept triangle runs its long side.
            let source = normalize(cross).is_some().then_some([a, b, c]);
            slivers.extend(long.map(|(_, middle, u, v)| (u, v, middle, source)));
        }
    }
    remove_fins(&mut kept);
    resolve_slivers(&mut kept, &slivers)?;
    if strips == Strips::Close {
        close_strips(&mut kept, &slivers, &positions, epsilon)?;
    }
    let mut used: Vec<Option<u32>> = vec![None; positions.len()];
    let mut kept_positions = Vec::new();
    let mut triangles = Vec::new();
    for [a, b, c] in kept {
        let mut keep = |i: u32| -> Result<u32> {
            let slot = used
                .get_mut(i as usize)
                .ok_or_else(|| invalid("missing triangle vertex"))?;
            if let Some(k) = *slot {
                return Ok(k);
            }
            let k =
                u32::try_from(kept_positions.len()).map_err(|_| invalid("too many vertices"))?;
            kept_positions.push(
                positions
                    .get(i as usize)
                    .copied()
                    .ok_or_else(|| invalid("missing triangle vertex"))?,
            );
            *slot = Some(k);
            Ok(k)
        };
        triangles.push([keep(a)?, keep(b)?, keep(c)?]);
    }
    if triangles.is_empty() {
        return Err(invalid("the mesh has no triangle of any area"));
    }
    let mut mesh = TriMesh {
        positions: kept_positions,
        triangles,
    };
    // Welding can join formerly separate patches, so make their winding consistent
    // before testing manifoldness and orient a closed shell outward.
    parts::orient(&mut mesh);
    Ok(mesh)
}

/// Remove fins: two triangles on the same three corners that run opposite ways. Their signed
/// areas and volumes cancel, so the pair bounds nothing and adds no surface to the solid; it
/// only puts four triangles on an edge. A triangle given twice the same way is not a fin and
/// stays, for the closed-mesh check to refuse.
fn remove_fins(kept: &mut Vec<[u32; 3]>) {
    let mut ways = BTreeMap::<[u32; 3], (Vec<usize>, Vec<usize>)>::new();
    for (i, &[a, b, c]) in kept.iter().enumerate() {
        let mut corners = [a, b, c];
        corners.sort_unstable();
        // The corners run in ascending cyclic order exactly when two of the three steps rise.
        let rising = usize::from(a < b) + usize::from(b < c) + usize::from(c < a);
        let entry = ways.entry(corners).or_default();
        if rising == 2 {
            entry.0.push(i);
        } else {
            entry.1.push(i);
        }
    }
    let mut fin = vec![false; kept.len()];
    for (forward, backward) in ways.values() {
        for i in forward.iter().zip(backward).flat_map(|(&f, &b)| [f, b]) {
            if let Some(slot) = fin.get_mut(i) {
                *slot = true;
            }
        }
    }
    let mut fin = fin.into_iter();
    kept.retain(|_| !fin.next().unwrap_or(false));
}

/// Resolve the source's collinear slivers without inventing surface or losing edge subdivisions.
/// A sliver splits the one kept triangle on its long side. Where that side is instead a short side
/// of another sliver, no kept triangle runs it until the other has split its own neighbour, so the
/// sliver waits on the side and is taken again when a split makes it, whatever order they came in.
/// Needles still waiting at the end, such as two that share their long side, are kept as their own
/// triangles only where that closes the mesh ([`restore_closing_needles`]); the rest are dropped.
fn resolve_slivers(
    kept: &mut Vec<[u32; 3]>,
    slivers: &[(u32, u32, u32, Option<[u32; 3]>)],
) -> Result<()> {
    let edge = |a: u32, b: u32| (a.min(b), a.max(b));
    let sides = |[a, b, c]: [u32; 3]| [(a, b, c), (b, c, a), (c, a, b)];
    let mut users = BTreeMap::<(u32, u32), Vec<usize>>::new();
    for (i, &t) in kept.iter().enumerate() {
        for (a, b, _) in sides(t) {
            users.entry(edge(a, b)).or_default().push(i);
        }
    }
    let mut ready: VecDeque<_> = slivers.iter().copied().collect();
    // Kept triangles a sliver cancelled, taken out once the indices in `users` are done with.
    let mut gone = Vec::new();
    // The split points such a cancelled triangle had for a corner.
    let mut cancelled_at = std::collections::BTreeSet::new();
    let mut waiting = BTreeMap::<(u32, u32), Vec<(u32, u32, u32, Option<[u32; 3]>)>>::new();
    while let Some((u, v, middle, source)) = ready.pop_front() {
        let Some(&[i]) = users.get(&edge(u, v)).map(Vec::as_slice) else {
            waiting
                .entry(edge(u, v))
                .or_default()
                .push((u, v, middle, source));
            continue;
        };
        let t = kept
            .get(i)
            .copied()
            .ok_or_else(|| invalid("missing sliver neighbour"))?;
        let Some((x, y, z)) = sides(t)
            .into_iter()
            .find(|&(a, b, _)| edge(a, b) == edge(u, v))
        else {
            continue;
        };
        for (a, b, _) in sides(t) {
            if let Some(list) = users.get_mut(&edge(a, b)) {
                list.retain(|&j| j != i);
            }
        }
        if z == middle {
            // The triangle on the long side is the sliver's own three corners: the half an
            // earlier split left of a neighbour, where the split point lies on two sides at
            // once (a part smaller than the weld distance is across). Splitting it at its own
            // corner would make two triangles of two corners each. The two run opposite ways
            // over the same corners and bound nothing, so both go, as a fin does.
            gone.push(i);
            cancelled_at.insert(middle);
            for side in [edge(x, y), edge(y, z), edge(z, x)] {
                ready.extend(waiting.remove(&side).into_iter().flatten());
            }
            continue;
        }
        let j = kept.len();
        let left = [x, middle, z];
        let right = [middle, y, z];
        *kept
            .get_mut(i)
            .ok_or_else(|| invalid("missing sliver neighbour"))? = left;
        kept.push(right);
        for (index, tri) in [(i, left), (j, right)] {
            for (a, b, _) in sides(tri) {
                users.entry(edge(a, b)).or_default().push(index);
            }
        }
        // The split's two halves of the long side are the only sides it newly makes for others.
        for side in [edge(x, middle), edge(middle, y)] {
            ready.extend(waiting.remove(&side).into_iter().flatten());
        }
    }
    let needles = waiting
        .into_values()
        .flatten()
        .filter_map(|(.., source)| source)
        .collect();
    restore_closing_needles(kept, &users, needles);
    if !gone.is_empty() {
        gone.sort_unstable();
        let mut index = 0;
        kept.retain(|_| {
            let stays = gone.binary_search(&index).is_err();
            index += 1;
            stays
        });
        remove_pairs_at(kept, &cancelled_at);
    }
    Ok(())
}

/// Remove what a cancelled half leaves behind at its split point: the split's other half, lying
/// back on the triangle behind it. The two are on the same three corners and bound nothing,
/// whichever way each runs: a part this small need not be wound one way, and the winding is
/// only made consistent after the weld. Taking out two triangles on the same corners changes
/// the use of each of their sides by two, so a mesh that is closed without them was closed by
/// the rest alone, and the closed-mesh check still refuses any other.
fn remove_pairs_at(kept: &mut Vec<[u32; 3]>, points: &std::collections::BTreeSet<u32>) {
    let mut on = BTreeMap::<[u32; 3], Vec<usize>>::new();
    for (i, &triangle) in kept.iter().enumerate() {
        if triangle.iter().any(|corner| points.contains(corner)) {
            let mut corners = triangle;
            corners.sort_unstable();
            on.entry(corners).or_default().push(i);
        }
    }
    let mut paired = vec![false; kept.len()];
    for pair in on.values().flat_map(|list| list.as_chunks::<2>().0) {
        for &i in pair {
            if let Some(slot) = paired.get_mut(i) {
                *slot = true;
            }
        }
    }
    let mut paired = paired.into_iter();
    kept.retain(|_| !paired.next().unwrap_or(false));
}

/// Close the sides a strip of slivers leaves open. A strip says only in what order points lie on
/// one straight edge. Where both its sides split that edge, at different points, two slivers can
/// share a long side that no kept triangle runs, so neither splits a neighbour and
/// [`resolve_slivers`] leaves the two sides of the strip with different points (#38555). Each
/// side still open that a sliver runs is split at every corner of its strip (the slivers joined
/// to it by shared sides) that lies on it, within the weld distance. Sides two triangles already
/// share are not touched, so a mesh that was closed without this is left as it is.
fn close_strips(
    kept: &mut Vec<[u32; 3]>,
    slivers: &[(u32, u32, u32, Option<[u32; 3]>)],
    positions: &[Vec3],
    epsilon: f64,
) -> Result<()> {
    let edge = |a: u32, b: u32| (a.min(b), a.max(b));
    let sides = |[a, b, c]: [u32; 3]| [(a, b, c), (b, c, a), (c, a, b)];
    let mut uses = BTreeMap::<(u32, u32), usize>::new();
    for &t in kept.iter() {
        for (a, b, _) in sides(t) {
            *uses.entry(edge(a, b)).or_default() += 1;
        }
    }
    let mut on_side = BTreeMap::<(u32, u32), Vec<usize>>::new();
    for (i, &(u, v, middle, _)) in slivers.iter().enumerate() {
        for (a, b, _) in sides([u, v, middle]) {
            on_side.entry(edge(a, b)).or_default().push(i);
        }
    }
    // Each open side a strip runs, with that strip's place in `strips`.
    let mut open = BTreeMap::<(u32, u32), usize>::new();
    let mut strips: Vec<Vec<u32>> = Vec::new();
    let mut seen = vec![false; slivers.len()];
    for start in 0..slivers.len() {
        match seen.get_mut(start) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        let mut corners = Vec::new();
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let Some(&(u, v, middle, _)) = slivers.get(i) else {
                continue;
            };
            corners.extend([u, v, middle]);
            for (a, b, _) in sides([u, v, middle]) {
                if uses.get(&edge(a, b)) == Some(&1) {
                    open.insert(edge(a, b), strips.len());
                }
                // Every sliver on a side joins the strip the first time the side is read.
                for j in on_side.remove(&edge(a, b)).into_iter().flatten() {
                    if let Some(s) = seen.get_mut(j).filter(|s| !**s) {
                        *s = true;
                        stack.push(j);
                    }
                }
            }
        }
        corners.sort_unstable();
        corners.dedup();
        strips.push(corners);
    }
    if open.is_empty() {
        return Ok(());
    }
    let mut tests = 0usize;
    let mut todo = std::mem::take(kept);
    todo.reverse();
    while let Some(t) = todo.pop() {
        let mut cut = None;
        for (a, b, apex) in sides(t) {
            let Some(corners) = open.get(&edge(a, b)).and_then(|&s| strips.get(s)) else {
                continue;
            };
            let (Some(&p), Some(&q)) = (positions.get(a as usize), positions.get(b as usize))
            else {
                return Err(invalid("missing triangle vertex"));
            };
            let along = q - p;
            let length = along.length();
            tests = tests.saturating_add(corners.len());
            if tests > 8_000_000 {
                return Err(invalid(
                    "closing strips of zero-area triangles exceeds its work budget",
                ));
            }
            let mut on: Vec<(f64, u32)> = corners
                .iter()
                .filter(|&&c| c != a && c != b && c != apex)
                .filter_map(|&c| {
                    let from = *positions.get(c as usize)? - p;
                    let at = from.dot(along);
                    let margin = epsilon * length;
                    (at > margin
                        && at < length * length - margin
                        && from.cross(along).length() <= margin)
                        .then_some((at, c))
                })
                .collect();
            if !on.is_empty() {
                on.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
                cut = Some((a, b, apex, on));
                break;
            }
        }
        let Some((a, b, apex, on)) = cut else {
            kept.push(t);
            continue;
        };
        // The pieces run round the way the triangle did; each is looked at again for its other
        // sides.
        let mut from = a;
        for c in on.into_iter().map(|(_, c)| c).chain([b]) {
            todo.push([from, c, apex]);
            from = c;
        }
    }
    Ok(())
}

/// Keep the waiting needles that close a gap, and drop the rest. Needles that share a side form a
/// group. A group is kept when every side it touches has at most one kept triangle and ends with
/// exactly two, at least one of them a kept triangle's: two needles on the long side no kept
/// triangle runs (#26804). A group on sides the kept triangles already close, such as a stray
/// needle, a duplicate of one that has split its neighbour, or a fin pair, is dropped as it was
/// before needles were kept, so a mesh that closed without them converts as it did.
fn restore_closing_needles(
    kept: &mut Vec<[u32; 3]>,
    users: &BTreeMap<(u32, u32), Vec<usize>>,
    mut needles: Vec<[u32; 3]>,
) {
    let edge = |a: u32, b: u32| (a.min(b), a.max(b));
    let sides = |[a, b, c]: [u32; 3]| [edge(a, b), edge(b, c), edge(c, a)];
    // The same needle given twice counts once; a fin pair bounds nothing.
    for needle in &mut needles {
        if let Some(first) = needle
            .iter()
            .enumerate()
            .min_by_key(|&(_, &v)| v)
            .map(|(i, _)| i)
        {
            needle.rotate_left(first);
        }
    }
    needles.sort_unstable();
    needles.dedup();
    remove_fins(&mut needles);
    let mut on_side = BTreeMap::<(u32, u32), Vec<usize>>::new();
    for (i, &needle) in needles.iter().enumerate() {
        for side in sides(needle) {
            on_side.entry(side).or_default().push(i);
        }
    }
    let mut seen = vec![false; needles.len()];
    for start in 0..needles.len() {
        match seen.get_mut(start) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        let mut group = Vec::new();
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let Some(&needle) = needles.get(i) else {
                continue;
            };
            group.push(needle);
            for side in sides(needle) {
                // Every needle on a side joins the group the first time the side is read.
                for j in on_side.remove(&side).into_iter().flatten() {
                    if let Some(s) = seen.get_mut(j).filter(|s| !**s) {
                        *s = true;
                        stack.push(j);
                    }
                }
            }
        }
        let mut added = BTreeMap::<(u32, u32), usize>::new();
        for &needle in &group {
            for side in sides(needle) {
                *added.entry(side).or_default() += 1;
            }
        }
        let before = |side: &(u32, u32)| users.get(side).map_or(0, Vec::len);
        let closes = added
            .iter()
            .all(|(side, &n)| before(side) <= 1 && before(side) + n == 2)
            && added.keys().any(|side| before(side) == 1);
        if closes {
            kept.extend(group);
        }
    }
}

/// What a mesh may hold between the two caps of a [`prism`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sides {
    /// Only the straight walls of the caps' section: the mesh is the extrusion.
    Walls,
    /// Anything: the mesh is at most the extrusion, which [`crossed`] intersects with others.
    Any,
}

/// The straight extrusion of a mesh's two matching end caps along an axis.
struct Prism {
    body: Brep,
    /// The unit extrusion direction, `plane`'s normal.
    axis: Vec3,
    /// The source's rounding: a point within it of a cap's plane is on the cap.
    epsilon: f64,
    plane: MeshPlane,
    lo: f64,
    hi: f64,
    /// The fitted section loops, in `plane`'s coordinates.
    loops: Vec<Loop2>,
    /// The same loops nested: each outline with its holes.
    regions: Vec<Region2>,
}

/// Certify matching caps and straight walls before building an analytic prism with valid nesting and volume.
fn extrusion(k: &mut Kernel, mesh: &TriMesh, axis: Vec3, tolerance: f64) -> Result<Option<Brep>> {
    let Some(mut prism) = prism(k, mesh, axis, tolerance, Sides::Walls)? else {
        return Ok(None);
    };
    let (size, epsilon) = (mesh.size(), prism.epsilon);
    let height = prism.hi - prism.lo;
    let perimeter: f64 = prism
        .loops
        .iter()
        .flat_map(|lp| &lp.segs)
        .map(segment_length)
        .sum();
    let original = mesh.volume();
    let Some(rebuilt) = native::volume(k, &mut prism.body)? else {
        return Ok(None);
    };
    if !original.is_finite()
        || original <= 0.
        || (rebuilt - original).abs()
            > perimeter * height * tolerance + epsilon * det::powi(size, 2)
    {
        return Ok(None);
    }
    Ok(Some(prism.body))
}

/// Read the mesh's two end caps along `axis`, certify that they match and, for [`Sides::Walls`],
/// that every other triangle is a straight wall of their section; build the section's valid
/// extrusion between them.
fn prism(
    k: &mut Kernel,
    mesh: &TriMesh,
    axis: Vec3,
    tolerance: f64,
    sides: Sides,
) -> Result<Option<Prism>> {
    type Boundary = BTreeMap<(i64, i64), Vec<(i64, i64)>>;
    let (lo, hi) = mesh
        .positions
        .iter()
        .map(|p| p.dot(axis))
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
            (lo.min(h), hi.max(h))
        });
    let height = hi - lo;
    let size = mesh.size();
    let epsilon = (size.max(1.) * 1e-7).min(tolerance * 0.01).max(1e-9);
    if height <= epsilon {
        return Ok(None);
    }
    let Some(plane) = MeshPlane::from_normal(axis * lo, axis) else {
        return Ok(None);
    };
    let mut caps = [BTreeMap::<(u32, u32), usize>::new(), BTreeMap::new()];
    for triangle in &mesh.triangles {
        let [a, b, c] = *triangle;
        let (Some(pa), Some(pb), Some(pc)) = (
            mesh.positions.get(a as usize),
            mesh.positions.get(b as usize),
            mesh.positions.get(c as usize),
        ) else {
            return Err(invalid("missing triangle vertex"));
        };
        let hs = [pa.dot(axis), pb.dot(axis), pc.dot(axis)];
        let cap = if hs.iter().all(|h| (h - lo).abs() <= epsilon) {
            0
        } else if hs.iter().all(|h| (h - hi).abs() <= epsilon) {
            1
        } else if sides == Sides::Any {
            continue;
        } else {
            // STL stores coordinates as f32. Test the projected triangle's
            // distance from a line rather than amplifying that rounding into
            // an angular error on narrow side triangles.
            let [a, b, c] = [
                plane.to_local(*pa),
                plane.to_local(*pb),
                plane.to_local(*pc),
            ];
            let length = a.dist(b).max(b.dist(c)).max(c.dist(a));
            if (b - a).cross(c - a).abs() > epsilon * 3. * length {
                return Ok(None);
            }
            continue;
        };
        let Some(edges) = caps.get_mut(cap) else {
            return Ok(None);
        };
        for (a, b) in [(a, b), (b, c), (c, a)] {
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    // No cap at either end: nothing to project (the empty boundary below refuses it too).
    if caps.iter().any(BTreeMap::is_empty) {
        return Ok(None);
    }
    let raw_key = |p: Vec2| {
        (
            (p.x / epsilon).floor() as i64,
            (p.y / epsilon).floor() as i64,
        )
    };
    let mut positions = BTreeMap::<(i64, i64), Vec2>::new();
    let mut projected = Vec::new();
    for p in &mesh.positions {
        let p = plane.to_local(*p);
        let k = raw_key(p);
        let mut canonical = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                let candidate = (k.0 + dx, k.1 + dy);
                if positions
                    .get(&candidate)
                    .is_some_and(|q| q.distance(p) <= epsilon)
                {
                    canonical = Some(candidate);
                }
            }
        }
        let canonical = canonical.unwrap_or(k);
        positions.entry(canonical).or_insert(p);
        projected.push(canonical);
    }
    let boundary = |cap: usize| -> Option<Boundary> {
        let mut adjacency = Boundary::new();
        for (&(a, b), &count) in caps.get(cap)? {
            if count == 2 {
                continue;
            }
            if count != 1 {
                return None;
            }
            let (a, b) = (*projected.get(a as usize)?, *projected.get(b as usize)?);
            if a == b {
                return None;
            }
            adjacency.entry(a).or_default().push(b);
            adjacency.entry(b).or_default().push(a);
        }
        for neighbours in adjacency.values_mut() {
            neighbours.sort_unstable();
        }
        Some(adjacency)
    };
    let (Some(mut adjacency), Some(mut other)) = (boundary(0), boundary(1)) else {
        return Ok(None);
    };
    // Clipping a triangle at a shoulder can introduce different collinear nodes
    // on the two caps. Compare their actual polygon edges, not tessellation counts.
    let simplify = |graph: &mut Boundary| -> Option<()> {
        if graph.len() > MAX_BOUNDARY || graph.values().any(|v| v.len() != 2) {
            return None;
        }
        let mut pending: VecDeque<_> = graph.keys().copied().collect();
        while let Some(key) = pending.pop_front() {
            let Some(neighbours) = graph.get(&key) else {
                continue;
            };
            let (Some(&a), Some(&b)) = (neighbours.first(), neighbours.get(1)) else {
                return None;
            };
            if a == b {
                return None;
            }
            let (pa, pb, p) = (
                *positions.get(&a)?,
                *positions.get(&b)?,
                *positions.get(&key)?,
            );
            if distance_to_segment(&Seg2::Line { a: pa, b: pb }, p) > epsilon * 3. {
                continue;
            }
            if graph.get(&a)?.contains(&b) {
                continue;
            }
            graph.remove(&key);
            for (from, to) in [(a, b), (b, a)] {
                let adjacent = graph.get_mut(&from)?;
                let slot = adjacent.iter_mut().find(|v| **v == key)?;
                *slot = to;
                adjacent.sort_unstable();
                pending.push_back(from);
            }
        }
        Some(())
    };
    if simplify(&mut adjacency).is_none() || simplify(&mut other).is_none() {
        return Ok(None);
    }
    if adjacency != other
        || adjacency.is_empty()
        || adjacency.len() > MAX_BOUNDARY
        || adjacency.values().any(|n| n.len() != 2)
    {
        return Ok(None);
    }
    // With walls only, every side vertex must lie on an unchanged straight extrusion of the
    // cap. This excludes twisted, tapered and stepped meshes before fitting any circles.
    let walls = sides == Sides::Walls;
    let point = |k: (i64, i64)| Vec2::new(k.0 as f64 * epsilon, k.1 as f64 * epsilon);
    let boundary_segments: Vec<_> = adjacency
        .iter()
        .flat_map(|(&a, bs)| {
            bs.iter()
                .filter(move |&&b| a < b)
                .map(move |&b| (point(a), point(b)))
        })
        .collect();
    if walls && mesh.positions.len().saturating_mul(boundary_segments.len()) > MAX_WALL_WORK {
        return Ok(None);
    }
    for p in mesh.positions.iter().filter(|_| walls) {
        let h = p.dot(axis);
        if (h - lo).abs() <= epsilon || (h - hi).abs() <= epsilon {
            continue;
        }
        let p = plane.to_local(*p);
        if !boundary_segments
            .iter()
            .any(|&(a, b)| distance_to_segment(&Seg2::Line { a, b }, p) <= epsilon * 3.)
        {
            return Ok(None);
        }
    }
    let mut loops = Vec::new();
    let mut raw_loops = Vec::new();
    while let Some((&start, _)) = adjacency.first_key_value() {
        let mut current = start;
        let mut previous = None;
        let mut chain = Vec::new();
        for _ in 0..=MAX_BOUNDARY {
            let Some(neighbours) = adjacency.remove(&current) else {
                return Ok(None);
            };
            chain.push(
                positions
                    .get(&current)
                    .copied()
                    .unwrap_or_else(|| point(current)),
            );
            let next = neighbours.into_iter().find(|n| Some(*n) != previous);
            let Some(next) = next else { return Ok(None) };
            if next == start {
                break;
            }
            previous = Some(current);
            current = next;
        }
        if chain.len() < 3 || current == start {
            return Ok(None);
        }
        raw_loops.push(polygon(&chain));
        loops.push(fit_loop(&chain, tolerance, epsilon));
    }
    if !certify_nesting(k, &raw_loops, &loops, epsilon, size)? {
        return Ok(None);
    }
    // Nest by the original polygon, so smoothing cannot change which loop is a hole.
    let Some(regions) = nest_regions(&raw_loops, &loops)? else {
        return Ok(None);
    };
    let Some(mut body) = native::extrude(k, &plane.frame(), &regions, height)? else {
        return Ok(None);
    };
    if !native::is_valid(k, &mut body)? {
        return Ok(None);
    }
    Ok(Some(Prism {
        body,
        axis,
        epsilon,
        plane,
        lo,
        hi,
        loops,
        regions,
    }))
}

/// Whether fitted boundaries keep containment, within the bounded pairwise Boolean work.
fn certify_nesting(
    k: &mut Kernel,
    raw: &[Loop2],
    fitted: &[Loop2],
    epsilon: f64,
    size: f64,
) -> Result<bool> {
    if raw.len() > MAX_LOOPS || raw.len() != fitted.len() {
        return Ok(false);
    }
    let mut work = 0usize;
    for (i, a) in raw.iter().enumerate() {
        for (j, b) in raw.iter().enumerate().skip(i + 1) {
            work = work.saturating_add(a.segs.len().saturating_mul(b.segs.len()));
            if work > 16_000_000 {
                return Ok(false);
            }
            let (Some(ab), Some(ba)) =
                (geometry::contains_loop(a, b), geometry::contains_loop(b, a))
            else {
                return Ok(false);
            };
            if ab && ba {
                return Ok(false);
            }
            for (a, b) in [
                (a, b),
                (
                    fitted
                        .get(i)
                        .ok_or_else(|| invalid("missing fitted loop"))?,
                    fitted
                        .get(j)
                        .ok_or_else(|| invalid("missing fitted loop"))?,
                ),
            ] {
                let region = |l: &Loop2| -> Result<Region2> {
                    Ok(Region2 {
                        outer: geometry::ccw(l)?,
                        holes: Vec::new(),
                    })
                };
                let Some(area) = native::intersection_area(
                    k,
                    &region(a)?,
                    &region(b)?,
                    epsilon.clamp(1e-9, 1.),
                )?
                else {
                    return Ok(false);
                };
                let expected = if ab {
                    b.signed_area()?.value.abs()
                } else if ba {
                    a.signed_area()?.value.abs()
                } else {
                    0.
                };
                if (area - expected).abs() > epsilon * size.max(1.) * 10. {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// Recover full circles or partial arcs only after sample and chord checks; otherwise retain polygon corners.
fn fit_loop(points: &[Vec2], tolerance: f64, epsilon: f64) -> Loop2 {
    // Fit a complete circular boundary only with enough samples to distinguish it
    // from a polygon. Certify the chord deviation, not just the vertex residual.
    if points.len() >= 12 {
        let (Some(&a), Some(&b), Some(&c)) = (
            points.first(),
            points.get(points.len() / 3),
            points.get(2 * points.len() / 3),
        ) else {
            return polygon(points);
        };
        let u = b - a;
        let v = c - a;
        let d = 2. * u.cross(v);
        if d.abs() > epsilon * epsilon {
            let center = a + Vec2::new(
                v.y * u.len2() - u.y * v.len2(),
                u.x * v.len2() - v.x * u.len2(),
            )
            .divided_by(d);
            let radius = center.dist(a);
            if radius.is_finite()
                && radius > epsilon
                && points
                    .iter()
                    .all(|p| (center.dist(*p) - radius).abs() <= epsilon * 3.)
            {
                let mut sweep = 0.;
                let mut direction = 0f64;
                let valid = points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .all(|(a, b)| {
                        let signed = det::atan2(
                            (*a - center).cross(*b - center),
                            (*a - center).dot(*b - center),
                        );
                        if direction == 0. {
                            direction = signed.signum();
                        }
                        if signed * direction <= 0. {
                            return false;
                        }
                        sweep += signed;
                        let angle = signed.abs();
                        angle <= std::f64::consts::PI / 6. + 1e-8
                            && radius * (1. - det::cos(angle * 0.5)) + epsilon * 10. <= tolerance
                    });
                if valid && (sweep.abs() - std::f64::consts::TAU).abs() <= 1e-7 {
                    return circle(center, radius);
                }
            }
        }
    }
    let points = straight_corners(points, epsilon);
    fit_partial_arcs(&points, tolerance, epsilon)
}

/// Remove only the source's straight subdivisions, with the same bounded total displacement.
fn straight_corners(points: &[Vec2], epsilon: f64) -> Vec<Vec2> {
    let mut points = points.to_vec();
    let linear_tolerance = epsilon / points.len().max(1) as f64;
    loop {
        let n = points.len();
        if n <= 3 {
            break;
        }
        let remove = corners(&points).position(|(a, b, c)| {
            distance_to_segment(&Seg2::Line { a, b: c }, b) <= linear_tolerance
        });
        let Some(index) = remove else { break };
        let mut at = 0;
        points.retain(|_| {
            let keep = at != index;
            at += 1;
            keep
        });
    }
    points
}

/// A circular arc through both actual endpoints, independently certified against every
/// source vertex and chord. Short polygon corners and coarse facets are not rounded.
fn partial_arc(points: &[Vec2], tolerance: f64, epsilon: f64) -> Option<Seg2> {
    if points.len() < 5 {
        return None;
    }
    let first = *points.first()?;
    let last = *points.last()?;
    let chord = last - first;
    let length = chord.len();
    if length <= epsilon * 10. {
        return None;
    }
    let mean = points
        .iter()
        .copied()
        .fold(Vec2::ZERO, |a, b| a + b)
        .divided_by(points.len() as f64);
    let (mut xx, mut xy, mut yy, mut xq, mut yq) = (0., 0., 0., 0., 0.);
    for p in points {
        let d = *p - mean;
        let q = d.len2();
        xx += d.x * d.x;
        xy += d.x * d.y;
        yy += d.y * d.y;
        xq += d.x * q;
        yq += d.y * q;
    }
    let determinant = xx * yy - xy * xy;
    if determinant.abs() <= det::powi(xx + yy, 2) * 1e-10 {
        return None;
    }
    let seed = mean + Vec2::new(yy * xq - xy * yq, xx * yq - xy * xq).divided_by(2. * determinant);
    let normal = Vec2::new(-chord.y, chord.x).divided_by(length);
    let middle = (first + last) * 0.5;
    let center = middle + normal * (seed - middle).dot(normal);
    let radius = center.dist(first);
    if !radius.is_finite() || radius <= epsilon {
        return None;
    }
    let residual = points
        .iter()
        .map(|p| (p.dist(center) - radius).abs())
        .fold(0., f64::max);
    if residual > epsilon * 5. {
        return None;
    }
    let mut sweep = 0.;
    let mut direction = 0.;
    for (&a, &b) in points.iter().zip(points.iter().skip(1)) {
        let (a, b) = (a - center, b - center);
        let angle = det::atan2(a.cross(b), a.dot(b));
        if direction == 0. {
            direction = angle.signum();
        }
        if angle * direction <= 0.
            || angle.abs() > std::f64::consts::PI / 6. + 1e-8
            || radius * (1. - det::cos(angle * 0.5)) + residual + epsilon * 10. > tolerance
        {
            return None;
        }
        sweep += angle;
    }
    if sweep.abs() < 0.04 || sweep.abs() > std::f64::consts::TAU - 0.01 {
        return None;
    }
    let start = det::atan2((first - center).y, (first - center).x);
    Some(Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    })
}

/// Replace certified circular runs while keeping their actual endpoints and the remaining polygon edges.
fn fit_partial_arcs(points: &[Vec2], tolerance: f64, epsilon: f64) -> Loop2 {
    let n = points.len();
    if n < 5 {
        return polygon(points);
    }
    let ring = ring_at_sharpest_corner(points);
    let mut at = 0;
    let mut work = 0usize;
    let mut segs = Vec::new();
    while at < n {
        let mut fitted = None;
        for end in at + 4..=n {
            work = work.saturating_add((end - at + 1) * 2);
            if work > 4_000_000 {
                return polygon(points);
            }
            let Some(run) = ring.get(at..=end) else { break };
            let Some(arc) = partial_arc(run, tolerance, epsilon) else {
                break;
            };
            fitted = Some((end, arc));
        }
        if let Some((end, arc)) = fitted {
            segs.push(arc);
            at = end;
        } else {
            let (Some(&a), Some(&b)) = (ring.get(at), ring.get(at + 1)) else {
                return polygon(points);
            };
            segs.push(Seg2::Line { a, b });
            at += 1;
        }
    }
    Loop2 { segs }
}

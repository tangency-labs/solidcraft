//! Open triangle patches from samples of a single-valued height field.
//! Delaunay neighbours are chosen in the projection, lengths and areas in the scan.
//!
//! Deviations: no upstream counterpart. No recursion.

use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{Vec2, Vec3};
use solidcore_kernel::{Result, SolidError};
use spade::handles::DirectedEdgeHandle;
use spade::{DelaunayTriangulation, HasPosition, Point2, Triangulation};

/// Bounds the size of the planar triangulation (fewer than two faces per sample).
pub const MAX_SAMPLES: usize = 2_000_000;
const OP: &str = "scan_mesh::mesh_heights";

/// One edge-connected set of retained triangles. All indices refer to the original
/// sample slice, starting at zero. No interpolated vertices or caps are added.
#[derive(Debug, Default)]
pub struct Patch {
    /// Each triangle faces the supplied direction.
    pub triangles: Vec<[u32; 3]>,
    /// Sum of the 3D triangle areas in square millimetres.
    pub area: f64,
    /// Oriented boundary walks with the patch on the left. The closing edge
    /// runs from the last row to the first, so each row stands for one edge.
    pub boundaries: Vec<Vec<u32>>,
}

/// A scan may give no triangles, for instance when the edge limit is too small.
#[derive(Debug, Default)]
pub struct ScanMesh {
    /// Components sharing only a vertex stay separate.
    pub patches: Vec<Patch>,
    /// Number of candidate triangles discarded by the edge limit. A triangle that covers nothing in
    /// the projection, of samples in one row, is no candidate.
    pub discarded: usize,
    /// Zero-based rows absent from all retained triangles, including duplicates.
    pub unused: Vec<u32>,
    /// Exact repeat measurements. Only the first row at each position participates.
    pub duplicates: Vec<u32>,
}

/// A scan indexed by its used vertices, for storing or exporting an open mesh.
#[derive(Debug, Default)]
pub struct IndexedScan {
    /// Original row of each vertex, in order of first use.
    pub vertex_rows: Vec<u32>,
    /// Three vertex indices per face in patch order, with the original winding.
    pub indices: Vec<u32>,
    /// Upper median of the shortest incident edge at each used vertex, in mm.
    pub spacing: Option<f64>,
}

impl Patch {
    /// Number of faces this patch contributes to the indexed mesh.
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }
}

impl ScanMesh {
    /// Index the retained faces against their original samples without welding
    /// close points or carrying unused points into the bounds of the mesh.
    ///
    /// # Errors
    /// Cancelled, an oversized scan or a face that names a missing sample.
    pub fn indexed(&self, k: &Kernel, points: &[Vec3]) -> Result<IndexedScan> {
        k.check_cancelled(OP)?;
        if points.len() > MAX_SAMPLES {
            return Err(invalid("too many scan samples"));
        }
        let mut indexed = IndexedScan::default();
        let mut vertices = vec![None; points.len()];
        let mut nearest = vec![f64::INFINITY; points.len()];
        for &[a, b, c] in self.patches.iter().flat_map(|p| &p.triangles) {
            k.check_cancelled(OP)?;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let length = point(points, u)?.distance(point(points, v)?);
                for end in [u, v] {
                    let distance = nearest
                        .get_mut(end as usize)
                        .ok_or_else(|| invalid("missing scan row"))?;
                    *distance = distance.min(length);
                }
                let slot = vertices
                    .get_mut(u as usize)
                    .ok_or_else(|| invalid("missing scan row"))?;
                let vertex = *slot.get_or_insert_with(|| {
                    // There is at most one vertex per row, bounded by MAX_SAMPLES.
                    let vertex = indexed.vertex_rows.len() as u32;
                    indexed.vertex_rows.push(u);
                    vertex
                });
                indexed.indices.push(vertex);
            }
        }
        nearest.retain(|d| d.is_finite());
        if !nearest.is_empty() {
            let middle = nearest.len() / 2;
            indexed.spacing = Some(*nearest.select_nth_unstable_by(middle, f64::total_cmp).1);
        }
        k.check_cancelled(OP)?;
        Ok(indexed)
    }
}

/// Why this scan could not be meshed.
#[derive(Debug)]
pub enum ScanMeshError {
    /// Invalid parameters, unsupported coordinates or cancellation.
    Kernel(SolidError),
    /// The input exceeds [`MAX_SAMPLES`] before duplicate removal.
    TooManySamples {
        /// Number of rows supplied.
        count: usize,
    },
    /// Two distinct samples cannot be separated in the chosen projection.
    ConflictingHeights {
        /// Zero-based input rows.
        rows: [u32; 2],
    },
}

impl From<SolidError> for ScanMeshError {
    fn from(error: SolidError) -> Self {
        Self::Kernel(error)
    }
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    xy: Point2<f64>,
    /// The largest sum of absolute products a coordinate of `xy` was added up from. The coordinate
    /// is right to a few units in the last place of this, not of itself.
    reach: f64,
    row: u32,
}

impl HasPosition for Sample {
    type Scalar = f64;

    fn position(&self) -> Point2<f64> {
        self.xy
    }
}

fn point(points: &[Vec3], row: u32) -> Result<Vec3> {
    points
        .get(row as usize)
        .copied()
        .ok_or_else(|| invalid("missing scan row"))
}

type Planar = DelaunayTriangulation<Sample>;

/// Mesh a scan with one height per projected location. Coordinates and the inclusive
/// `max_edge` are in millimetres. Long edges remove whole triangles, with no retriangulation.
/// Cancellation is checked between stages (including the sort and Spade's bulk load)
/// and while visiting samples, edges and triangles. A failure returns no partial result.
pub fn mesh_heights(
    k: &Kernel,
    points: &[Vec3],
    direction: Vec3,
    max_edge: f64,
) -> std::result::Result<ScanMesh, ScanMeshError> {
    k.check_cancelled(OP)?;
    if points.len() > MAX_SAMPLES {
        return Err(ScanMeshError::TooManySamples {
            count: points.len(),
        });
    }
    if !max_edge.is_finite() || max_edge <= 0.0 {
        return Err(invalid("edge limit must be finite and positive").into());
    }
    let (_, unit) = direction
        .length_and_unit()
        .ok_or_else(|| invalid("expected a finite nonzero direction"))?;
    let [normal, u, v] = unit.make_unit_ortho_vectors(None)?;
    // Centre the projection on a measured point to avoid carrying a large world
    // offset into the dot products. Use the same origin for every row order.
    let origin = points
        .iter()
        .copied()
        .min_by(|a, b| {
            a.x.total_cmp(&b.x)
                .then_with(|| a.y.total_cmp(&b.y))
                .then_with(|| a.z.total_cmp(&b.z))
        })
        .unwrap_or(Vec3::ZERO);
    let mut samples = Vec::new();
    for (row, &p) in points.iter().enumerate() {
        k.check_cancelled(OP)?;
        // Apply the triangulator's coordinate bound also to heights. This keeps
        // products up to the squared length of a 3D cross product representable.
        if !p.to_array().into_iter().all(f64::is_finite)
            || p.max_dimension() > spade::MAX_ALLOWED_VALUE
        {
            return Err(invalid("scan point outside the supported coordinate range").into());
        }
        // Canonical zeros keep the total order consistent with equality.
        let local = p - origin;
        let xy = Point2::new(local.dot(u) + 0.0, local.dot(v) + 0.0);
        let terms = |axis: Vec3| {
            (local.x * axis.x).abs() + (local.y * axis.y).abs() + (local.z * axis.z).abs()
        };
        samples.push(Sample {
            xy,
            reach: terms(u).max(terms(v)),
            row: row as u32,
        });
    }
    // A coordinate order fixes even cocircular ties independently of file order.
    samples.sort_unstable_by(|a, b| {
        a.xy.x
            .total_cmp(&b.xy.x)
            .then_with(|| a.xy.y.total_cmp(&b.xy.y))
            .then_with(|| a.row.cmp(&b.row))
    });
    k.check_cancelled(OP)?;
    let mut duplicates = Vec::new();
    for pair in samples.windows(2) {
        k.check_cancelled(OP)?;
        if let [a, b] = pair
            && a.xy == b.xy
        {
            if point(points, a.row)? != point(points, b.row)? {
                return Err(ScanMeshError::ConflictingHeights {
                    rows: [a.row, b.row],
                });
            }
            duplicates.push(b.row);
        }
    }
    samples.dedup_by(|a, b| a.xy == b.xy);
    k.check_cancelled(OP)?;
    let unique = samples.len();
    let planar = Planar::bulk_load(samples)
        .map_err(|_| invalid("projection outside the supported coordinate range"))?;
    k.check_cancelled(OP)?;
    if planar.num_vertices() != unique {
        return Err(invalid("triangulation lost a distinct scan point").into());
    }
    // With an oblique direction, two equal projections can round to slightly
    // different coordinates. Refuse an edge parallel to the normal within the
    // rounding error of normalization and the two products in each cross term.
    for edge in planar.undirected_edges() {
        k.check_cancelled(OP)?;
        let rows = edge.vertices().map(|v| v.data().row);
        let [a, b] = rows;
        let delta = point(points, b)? - point(points, a)?;
        if delta.cross(normal).max_dimension() <= 4.0 * f64::EPSILON * delta.max_dimension() {
            return Err(ScanMeshError::ConflictingHeights { rows });
        }
    }
    let mesh = collect_patches(k, &planar, points, max_edge, duplicates)?;
    k.check_cancelled(OP)?;
    Ok(mesh)
}

fn marked(flags: &[bool], index: usize) -> Result<bool> {
    flags
        .get(index)
        .copied()
        .ok_or_else(|| invalid("missing triangulation element"))
}

fn collect_patches(
    k: &Kernel,
    planar: &Planar,
    points: &[Vec3],
    limit: f64,
    duplicates: Vec<u32>,
) -> Result<ScanMesh> {
    let mut mesh = ScanMesh {
        duplicates,
        ..ScanMesh::default()
    };
    // A straight outer row can round to a line that isn't quite straight in an oblique projection.
    // The triangles between that line and the hull cover nothing but rounding, and there is no
    // surface there: they are left out before any patch or outline is followed. What counts is the
    // rounding of the projected coordinates, so neither the scan's place in the world nor a height
    // that the projection leaves out makes a real triangle look like one of these.
    // The outer face and the triangles left out are outside the mesh.
    let mut kept = vec![false; planar.num_all_faces()];
    for face in planar.inner_faces() {
        k.check_cancelled(OP)?;
        let samples = face.vertices().map(|v| *v.data());
        let [a, b, c] = samples.map(|sample| Vec2::new(sample.xy.x, sample.xy.y));
        let (ab, ac) = (b - a, c - a);
        let covered = (ab.x * ac.y) - (ab.y * ac.x);
        let across = ab.length().max(ac.length()).max(b.distance(c));
        let reach = samples
            .iter()
            .fold(0.0_f64, |reach, sample| reach.max(sample.reach));
        if covered <= 16.0 * f64::EPSILON * reach * across {
            continue;
        }
        let [a, b, c] = samples.map(|sample| sample.row);
        let (p, q, r) = (point(points, a)?, point(points, b)?, point(points, c)?);
        let longest = p.distance(q).max(q.distance(r)).max(r.distance(p));
        if longest <= limit {
            *kept
                .get_mut(face.index())
                .ok_or_else(|| invalid("missing face"))? = true;
        } else {
            mesh.discarded += 1;
        }
    }
    let mut used = vec![false; points.len()];
    let mut seen = vec![false; planar.num_all_faces()];
    let mut traced = vec![false; planar.num_directed_edges()];
    for seed in planar.inner_faces() {
        if !marked(&kept, seed.index())? || marked(&seen, seed.index())? {
            continue;
        }
        let mut patch = Patch::default();
        let mut stack = vec![seed];
        while let Some(face) = stack.pop() {
            k.check_cancelled(OP)?;
            let visited = seen
                .get_mut(face.index())
                .ok_or_else(|| invalid("missing face"))?;
            if *visited {
                continue;
            }
            *visited = true;
            let rows = face.vertices().map(|v| v.data().row);
            for row in rows {
                *used
                    .get_mut(row as usize)
                    .ok_or_else(|| invalid("missing scan row"))? = true;
            }
            let [a, b, c] = rows;
            let p = point(points, a)?;
            let cross = (point(points, b)? - p).cross(point(points, c)? - p);
            patch.area += 0.5 * cross.length();
            patch.triangles.push(rows);
            for edge in face.adjacent_edges() {
                let other = edge.rev().face();
                if let Some(next) = other.as_inner()
                    && marked(&kept, next.index())?
                {
                    if !marked(&seen, next.index())? {
                        stack.push(next);
                    }
                } else if !marked(&traced, edge.index())? {
                    patch
                        .boundaries
                        .push(boundary(k, edge, &kept, &mut traced)?);
                }
            }
        }
        mesh.patches.push(patch);
    }
    mesh.unused = used
        .iter()
        .enumerate()
        .filter_map(|(row, &used)| (!used).then_some(row as u32))
        .collect();
    Ok(mesh)
}

// Follow the fan of kept faces at each vertex until the next boundary edge.
// A vertex alone is no reason to switch to a different fan, even within a patch.
// Every step consumes a fresh directed edge, so even a broken walk is bounded.
fn boundary(
    k: &Kernel,
    start: DirectedEdgeHandle<'_, Sample, (), (), ()>,
    kept: &[bool],
    traced: &mut [bool],
) -> Result<Vec<u32>> {
    let mut edge = start;
    let mut rows = Vec::new();
    loop {
        k.check_cancelled(OP)?;
        let visited = traced
            .get_mut(edge.index())
            .ok_or_else(|| invalid("missing edge"))?;
        if *visited {
            return Err(invalid("boundary revisits an edge before closing"));
        }
        *visited = true;
        if marked(kept, edge.rev().face().index())? {
            edge = edge.rev().next();
        } else {
            rows.push(edge.from().data().row);
            edge = edge.next();
        }
        if edge == start {
            return Ok(rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_kernel::CancelToken;

    fn tiles() -> Vec<Vec3> {
        (2..=6)
            .chain(18..=22)
            .flat_map(|x| (2..=6).map(move |y| Vec3::new(f64::from(x), f64::from(y), 10.0)))
            .collect()
    }

    fn check_tiles(mesh: &ScanMesh) {
        assert_eq!(mesh.discarded, 8);
        assert!(mesh.unused.is_empty());
        assert_eq!(mesh.patches.len(), 2);
        for patch in &mesh.patches {
            assert_eq!(patch.triangles.len(), 32);
            assert_eq!(patch.area, 16.0);
            assert_eq!(patch.boundaries.len(), 1);
            assert_eq!(patch.boundaries[0].len(), 16);
        }
    }

    #[test]
    fn indexing_keeps_winding_and_omits_unused_rows() {
        let k = Kernel::default();
        let mut points = tiles();
        points.push(points[0]);
        points.push(Vec3::new(100., 100., 10.));
        let mesh = mesh_heights(&k, &points, Vec3::Z, 1.5).unwrap();
        let indexed = mesh.indexed(&k, &points).unwrap();
        assert_eq!(indexed.vertex_rows.len(), 50);
        assert_eq!(indexed.indices.len(), 64 * 3);
        assert_eq!(indexed.spacing, Some(1.));
        let rows = indexed
            .indices
            .iter()
            .map(|&i| indexed.vertex_rows[i as usize]);
        assert!(
            rows.eq(mesh
                .patches
                .iter()
                .flat_map(|p| p.triangles.iter().flatten().copied()))
        );
    }

    #[test]
    fn the_section_through_both_tiles_has_two_four_mm_runs() {
        let points = tiles();
        let k = Kernel::default();
        let mesh = mesh_heights(&k, &points, Vec3::Z, 1.5).unwrap();
        check_tiles(&mesh);
        // Y = 4 runs along interior edges. Count each in its positive X direction only.
        let mut starts = Vec::new();
        for patch in &mesh.patches {
            for triangle in &patch.triangles {
                let [a, b, c] = triangle.map(|row| points[row as usize]);
                assert!((b - a).cross(c - a).z > 0.0);
                for (p, q) in [(a, b), (b, c), (c, a)] {
                    assert!(p.distance(q) <= 1.5);
                    if p.y == 4.0 && q.y == 4.0 && p.x < q.x {
                        assert_eq!(q.x - p.x, 1.0);
                        starts.push(p.x);
                    }
                }
            }
        }
        starts.sort_by(f64::total_cmp);
        assert_eq!(starts, [2., 3., 4., 5., 18., 19., 20., 21.]);

        let empty = mesh_heights(&k, &points, Vec3::Z, 1.4).unwrap();
        assert_eq!(empty.discarded, 72);
        assert!(empty.patches.is_empty());
        assert_eq!(empty.unused.len(), 50);
    }

    #[test]
    fn ties_follow_coordinates_and_the_direction_follows_the_scan() {
        let k = Kernel::default();
        let mut points = tiles();
        let triangles = |samples: &[Vec3]| {
            let mesh = mesh_heights(&k, samples, Vec3::Z, 1.5).unwrap();
            check_tiles(&mesh);
            mesh.patches
                .iter()
                .flat_map(|p| &p.triangles)
                .map(|t| t.map(|row| samples[row as usize]))
                .collect::<Vec<_>>()
        };
        let before = triangles(&points);
        points.reverse();
        points.rotate_left(7);
        assert_eq!(triangles(&points), before);

        for p in &mut points {
            *p = Vec3::new(p.z + 100., p.x - 12., p.y + 5.);
        }
        check_tiles(&mesh_heights(&k, &points, Vec3::X * 3.0, 1.5).unwrap());
    }

    #[test]
    fn repeated_measurements_are_named_and_distinct_heights_are_refused() {
        let k = Kernel::default();
        let mut points = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ZERO];
        let mesh = mesh_heights(&k, &points, Vec3::Z, 2.0).unwrap();
        assert_eq!(mesh.duplicates, [3]);
        assert_eq!(mesh.unused, [3]);
        assert_eq!(mesh.patches[0].triangles.len(), 1);
        points[3] = Vec3::Z;
        assert!(matches!(
            mesh_heights(&k, &points, Vec3::Z, 2.0),
            Err(ScanMeshError::ConflictingHeights { rows: [0, 3] })
        ));

        let axis = Vec3::new(1., 2., 3.);
        points[3] = axis;
        assert!(matches!(
            mesh_heights(&k, &points, axis, 2.0),
            Err(ScanMeshError::ConflictingHeights {
                rows: [0, 3] | [3, 0]
            })
        ));
    }

    /// Along (1, 2, 3) the straight outer rows of a grid round to lines that aren't quite straight,
    /// and the triangulation has triangles of samples in one row there. They are no surface.
    #[test]
    fn straight_outer_rows_seen_at_an_angle_add_no_triangles() {
        let axis = Vec3::new(1., 2., 3.);
        let grid = |height: fn(i32) -> f64| -> Vec<Vec3> {
            (0..20)
                .flat_map(|x| (0..20).map(move |y| (x, y)))
                .map(|(x, y)| Vec3::new(f64::from(x), f64::from(y), 0.) + axis * height(x + y))
                .collect()
        };
        // Flat, and with every other sample raised along the direction: the rows are then upright
        // zigzags, whose triangles have an area in space. 19 x 19 cells of two triangles each, and
        // 4 x 19 edges around them.
        for (points, limit) in [
            (grid(|_| 0.), 2.5),
            (grid(|n| f64::from(n.rem_euclid(2))), 100.),
        ] {
            let mesh = mesh_heights(&Kernel::default(), &points, axis, limit).unwrap();
            assert_eq!((mesh.patches.len(), mesh.discarded), (1, 0));
            assert!(mesh.unused.is_empty());
            let patch = &mesh.patches[0];
            assert_eq!(patch.triangles.len(), 722);
            let outlines: Vec<_> = patch.boundaries.iter().map(Vec::len).collect();
            assert_eq!(outlines, [76]);
            if limit < 100. {
                assert_eq!(patch.area, 361.);
            }
        }

        // The middle one of three samples in a row is on the outline, not cut off from it.
        let points = [Vec3::ZERO, Vec3::X, Vec3::X * 5.0, Vec3::Y];
        let mesh = mesh_heights(&Kernel::default(), &points, axis, 6.).unwrap();
        assert_eq!(mesh.patches.len(), 1);
        assert_eq!(mesh.patches[0].triangles.len(), 2);
        assert_eq!(mesh.patches[0].area, 2.5);
        assert_eq!(mesh.patches[0].boundaries[0].len(), 4);
    }

    /// Where the scan is in the world changes nothing, as long as its coordinates are exact there:
    /// at 1e15 mm they still hold every eighth of a millimetre.
    #[test]
    fn a_small_face_far_from_the_origin_is_kept() {
        for away in [0., 1e6, 1e15] {
            for offset in [Vec3::X, Vec3::Z, Vec3::new(1., 1., 1.)].map(|along| along * away) {
                let points = [Vec3::ZERO, Vec3::X, Vec3::Y].map(|p| p + offset);
                let mesh = mesh_heights(&Kernel::default(), &points, Vec3::Z, 2.).unwrap();
                assert_eq!((mesh.patches.len(), mesh.discarded), (1, 0), "{offset:?}");
                assert_eq!(mesh.patches[0].area, 0.5, "{offset:?}");
                assert!(mesh.unused.is_empty(), "{offset:?}");
            }
        }
    }

    /// Two samples far above the third make a steep face that covers as much as a flat one, seen
    /// along the direction.
    #[test]
    fn a_steep_face_is_kept_however_high_it_reaches() {
        for (direction, height) in [
            (Vec3::Z, 33_554_432.),
            (Vec3::Z, 1e14),
            (Vec3::new(1., 2., 3.), 1e6),
        ] {
            let up = direction * height;
            let points = [Vec3::ZERO, Vec3::X + up, Vec3::Y + up];
            let limit = 2. * up.length();
            let mesh = mesh_heights(&Kernel::default(), &points, direction, limit).unwrap();
            assert_eq!((mesh.patches.len(), mesh.discarded), (1, 0), "{up:?}");
            assert_eq!(mesh.patches[0].triangles.len(), 1, "{up:?}");
            assert!(mesh.unused.is_empty(), "{up:?}");
        }
    }

    #[test]
    fn lengths_and_area_are_measured_before_projection() {
        let k = Kernel::default();
        let points = [Vec3::ZERO, Vec3::new(3., 0., 4.), Vec3::new(0., 4., 0.)];
        // The projected hypotenuse measures 5 mm. The lifted one measures sqrt(41) mm.
        let short = mesh_heights(&k, &points, Vec3::Z, 5.).unwrap();
        assert_eq!(short.discarded, 1);
        assert_eq!(short.unused, [0, 1, 2]);
        let mesh = mesh_heights(&k, &points, Vec3::Z, 41_f64.sqrt()).unwrap();
        assert_eq!(mesh.patches[0].area, 10.0);
    }

    #[test]
    fn an_unmeasured_centre_has_its_own_open_boundary() {
        let points: Vec<_> = tiles()
            .into_iter()
            .filter(|p| p.x < 10. && (p.x != 4. || p.y != 4.))
            .collect();
        let mesh = mesh_heights(&Kernel::default(), &points, Vec3::Z, 1.5).unwrap();
        assert_eq!(mesh.patches.len(), 1);
        assert_eq!(mesh.patches[0].area, 14.0);
        let mut lengths: Vec<_> = mesh.patches[0].boundaries.iter().map(Vec::len).collect();
        lengths.sort_unstable();
        assert_eq!(lengths, [4, 16]);
    }

    #[test]
    fn a_shared_vertex_does_not_splice_two_boundaries_together() {
        let points = [
            Vec3::ZERO,
            Vec3::new(2., 0., 0.),
            Vec3::new(1., 1., 0.),
            Vec3::new(-2., 0., 0.),
            Vec3::new(-1., -1., 0.),
        ];
        let mesh = mesh_heights(&Kernel::default(), &points, Vec3::Z, 2.).unwrap();
        assert_eq!(mesh.patches.len(), 2);
        for patch in mesh.patches {
            assert_eq!(patch.boundaries.len(), 1);
            assert_eq!(patch.boundaries[0].len(), 3);
            assert_eq!(patch.area, 1.);
        }
    }

    #[test]
    fn a_line_without_support_stays_unused() {
        let empty = mesh_heights(&Kernel::default(), &[], Vec3::Z, 20.).unwrap();
        assert!(empty.patches.is_empty());
        assert!(empty.unused.is_empty());
        let points = [Vec3::ZERO, Vec3::X, Vec3::X * 10.0];
        let mesh = mesh_heights(&Kernel::default(), &points, Vec3::Z, 20.).unwrap();
        assert!(mesh.patches.is_empty());
        assert_eq!(mesh.unused, [0, 1, 2]);
        assert_eq!(mesh.discarded, 0);
    }

    #[test]
    fn malformed_inputs_and_cancellation_give_no_partial_mesh() {
        let mut k = Kernel::default();
        let points = tiles();
        for invalid in [0., -1., f64::INFINITY, f64::NAN] {
            assert!(mesh_heights(&k, &points, Vec3::Z, invalid).is_err());
        }
        assert!(mesh_heights(&k, &points, Vec3::ZERO, 1.5).is_err());
        assert!(mesh_heights(&k, &[Vec3::new(1., 2., f64::NAN)], Vec3::Z, 1.5).is_err());
        k.set_cancel_token(CancelToken::after_polls(160));
        assert!(matches!(
            mesh_heights(&k, &points, Vec3::Z, 1.5),
            Err(ScanMeshError::Kernel(SolidError::Cancelled { .. }))
        ));
    }
}

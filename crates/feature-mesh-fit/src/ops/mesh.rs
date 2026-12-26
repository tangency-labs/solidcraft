//! The mesh reconstruction and repair operations at the crate boundary: positions in, the
//! reconstructed solid (a kernel body) or the repaired mesh out.

pub use crate::mesh_reconstruction::{FACE_ORDER_VERSION, ReconstructionKind};
use crate::mesh_reconstruction::{MAX_TRIANGLES, ReconstructionError, Strips, reconstruct_with};
use scx_interchange::RepairRefusal;
pub use scx_interchange::repair::RepairReport;
use scx_num::vector3d::Point3;
pub use solidcraft_kernel::mesh_fit::{ConvertedMesh, Overlaps, SourceMesh};
use solidcraft_values::Vec3;

/// Why a mesh operation gave no result.
#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    /// The mesh (or the tolerance) is refused, in words for the user.
    #[error("{0}")]
    Mesh(String),
    /// The caller stopped the work.
    #[error("cancelled")]
    Cancelled,
    /// The kernel failed while building the result.
    #[error("{0}")]
    Kernel(String),
}

/// A mesh operation's answer.
pub type Result<T> = std::result::Result<T, Error>;

/// A converted source mesh.
#[derive(Clone, Debug)]
pub struct MeshReconstruction {
    /// The reconstructed solid.
    pub body: solidcraft_kernel::Body,
    /// The representation certified by the kernel.
    pub kind: ReconstructionKind,
    /// Parts of the mesh may still run through each other in `body`, their shared volume
    /// counted twice. Never so here: scx unites them, or refuses the mesh.
    pub overlapping: bool,
}

/// Refuse a mesh past the conversion's size limits, with its counts.
fn check_size((positions, triangles): SourceMesh<'_>) -> Result<()> {
    if triangles.len() > MAX_TRIANGLES {
        return Err(Error::Mesh(format!(
            "the mesh has {} triangles, more than the {MAX_TRIANGLES} conversion can take; reduce the mesh to {MAX_TRIANGLES} triangles or fewer before converting",
            triangles.len()
        )));
    }
    let max_vertices = MAX_TRIANGLES * 3;
    if positions.len() > max_vertices {
        return Err(Error::Mesh(format!("the mesh has {} vertices, more than the {max_vertices} conversion can take", positions.len())));
    }
    Ok(())
}

/// The reconstruction's own answer, or the kernel call's failure.
fn convert(
    (positions, triangles): SourceMesh<'_>,
    tolerance: f64,
    strips: Strips,
) -> Result<std::result::Result<MeshReconstruction, ReconstructionError>> {
    let made = solidcraft_kernel::guard("reconstruct mesh", || Ok(reconstruct_with(positions, triangles, tolerance, strips)))
        .map_err(|e| Error::Kernel(e.to_string()))?;
    Ok(made.map(|made| MeshReconstruction { body: made.body, kind: made.kind, overlapping: false }))
}

/// A reconstruction's refusal or failure in this module's words.
fn refusal(error: ReconstructionError) -> Error {
    match error {
        ReconstructionError::Invalid(reason) => Error::Mesh(reason),
        ReconstructionError::Cancelled => Error::Cancelled,
        // A mesh that does not close is refused as the pin's mesh conversion worded it
        // ("mesh conversion: …", its `Error::Mesh`), so the user reads which step refused it.
        error @ ReconstructionError::MeshTopology { .. } => Error::Mesh(format!("mesh conversion: {error}")),
        error @ ReconstructionError::Kernel(_) => Error::Kernel(error.to_string()),
    }
}

/// Convert a source triangle mesh within the length tolerance, retaining its facets when
/// analytic reconstruction is inapplicable. Source normals and display settings are unused.
///
/// # Errors
/// Malformed source meshes, invalid tolerances, cancellation and failures during construction.
///
/// `overlaps` is main's option for designs saved before 0.72.0. scx has no body whose parts run
/// through each other, so both of its values unite them ([`Overlaps::Keep`]).
pub fn reconstruct_mesh(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64, _overlaps: Overlaps) -> Result<MeshReconstruction> {
    check_size((positions, triangles))?;
    convert((positions, triangles), tolerance, Strips::Close)?.map_err(refusal)
}

/// Convert `repaired`, what [`repair_mesh`] made of the source mesh `given`, as
/// [`reconstruct_mesh`] does, but refuse it where strips of zero-area triangles leave its sides
/// open instead of closing them: where both sides of a strip share a split point the repair can
/// cut a notch, which those triangles would close into the solid (#38555). Where it is refused
/// for its open edges, and for nothing else, `given` is converted by [`reconstruct_mesh`]'s rules
/// instead. Also says which of the two the solid is made of.
///
/// # Errors
/// As [`reconstruct_mesh`], of `repaired`; where both are refused, the refusal of `repaired`.
pub fn reconstruct_repaired_mesh(
    repaired: SourceMesh<'_>,
    given: SourceMesh<'_>,
    tolerance: f64,
    _overlaps: Overlaps,
) -> Result<(MeshReconstruction, ConvertedMesh)> {
    check_size(repaired)?;
    let open = match convert(repaired, tolerance, Strips::LeaveOpen)? {
        Ok(made) => return Ok((made, ConvertedMesh::Repaired)),
        Err(open @ ReconstructionError::MeshTopology { open: 1.., .. }) => open,
        Err(other) => return Err(refusal(other)),
    };
    // A cancelled call must not start over.
    if solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled()) {
        return Err(Error::Cancelled);
    }
    if check_size(given).is_err() {
        return Err(refusal(open));
    }
    match convert(given, tolerance, Strips::Close) {
        Ok(Ok(made)) => Ok((made, ConvertedMesh::Given)),
        Ok(Err(ReconstructionError::Cancelled)) | Err(Error::Cancelled) => Err(Error::Cancelled),
        Ok(Err(_)) | Err(_) => Err(refusal(open)),
    }
}

/// A source mesh repaired toward the closed boundary of a solid, with what was done to it.
#[derive(Clone, Debug)]
pub struct MeshRepair {
    /// The repaired mesh's corners (mm).
    pub positions: Vec<Vec3>,
    /// Its triangles over them.
    pub triangles: Vec<[u32; 3]>,
    /// What the repair did, and the edges it left open or crowded.
    pub report: RepairReport,
    /// The repair could not close the mesh, and the mesh as given is closed, consistently wound
    /// shells that share edges ([`crate::ops::shells::shells_sharing_edges`]). No shell
    /// separation was attempted.
    pub shells_sharing_edges: bool,
}

/// Repair a damaged source mesh (holes, flipped, doubled and stray facets, corners a hair apart,
/// edges of more than two facets, slivers, folds) keeping its shape (no triangle uses a corner
/// more than 10 µm from where its own was), under the stop of the kernel work it runs under
/// (Cancel in the app) and within its work budget: `scx_interchange::repair`. A mesh it cannot close comes back as far as
/// it got; its report counts what is still open.
///
/// # Errors
/// A malformed or too large mesh, and cancellation.
pub fn repair_mesh(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<MeshRepair> {
    let points: Vec<Point3> = positions.iter().map(|p| Point3::new(p.x, p.y, p.z)).collect();
    let token = solidcraft_kernel::stop_token();
    let own = scx_num::budget::Stop::new();
    let stop = token.as_ref().map_or(&own, solidcraft_kernel::runtime::CancelToken::scx_stop);
    // The operation's own work budget (the token's work limit, scx PF4625): a repair past it is
    // refused `Exhausted`, and the doc layer reads the spent token as cancelled.
    let mut budget = solidcraft_kernel::scx::budget();
    let repaired = scx_interchange::repair::repair(&points, triangles, &mut budget, stop).map_err(|error| match error {
        RepairRefusal::Cancelled => Error::Cancelled,
        other => Error::Mesh(other.to_string()),
    })?;
    let report = repaired.report;
    let shells_sharing_edges = if !report.closed() && (report.facets_unhooked > 0 || report.crowded_edges > 0) {
        let given: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
        let cancelled = || token.as_ref().is_some_and(solidcraft_kernel::runtime::CancelToken::is_cancelled);
        crate::ops::shells::shells_sharing_edges(&given, triangles, &cancelled).ok_or(Error::Cancelled)?
    } else {
        false
    };
    let (points, triangles) = repaired.mesh.into_parts();
    Ok(MeshRepair { positions: points.into_iter().map(|p| Vec3::new(p.x, p.y, p.z)).collect(), triangles, report, shells_sharing_edges })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_meshes_export_analytic_and_faceted_records() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [2., 3., 0.], [0., 3., 0.], [0., 0., 4.], [2., 0., 4.], [2., 3., 4.], [0., 3., 4.]]
            .map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles =
            [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        let analytic = reconstruct_mesh(&positions, &triangles, 0.05, Overlaps::Unite).unwrap();
        assert_eq!(analytic.kind, ReconstructionKind::Analytic);
        assert_eq!(analytic.body.face_count(), 6);
        let body = analytic.body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        assert!((solidcraft_kernel::measure_mass(&body).unwrap().volume - 24.).abs() < 1e-7);
        let points = [[1., 0., 0.], [0., 1., 0.], [-1., 0., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]].map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles = [[4, 0, 1], [4, 1, 2], [4, 2, 3], [4, 3, 0], [5, 1, 0], [5, 2, 1], [5, 3, 2], [5, 0, 3]];
        let faceted = reconstruct_mesh(&points, &triangles, 0.05, Overlaps::Unite).unwrap();
        assert_eq!(faceted.kind, ReconstructionKind::Faceted);
        assert_eq!(faceted.body.face_count(), 8);
        assert!((faceted.body.faceted_volume().unwrap() - 4. / 3.).abs() < 1e-10);
        let body = faceted.body;
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        assert!((solidcraft_kernel::measure_mass(&body).unwrap().volume - 4. / 3.).abs() < 1e-7);
    }

    /// An axis box from the origin to `size`: 12 triangles.
    fn box_mesh([x, y, z]: [f64; 3]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let positions =
            [[0., 0., 0.], [x, 0., 0.], [x, y, 0.], [0., y, 0.], [0., 0., z], [x, 0., z], [x, y, z], [0., y, z]].map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles =
            [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        (positions.to_vec(), triangles.to_vec())
    }

    /// The mesh as given is converted only where the repaired one is refused for open edges, and
    /// the refusal of two refused meshes is the repaired one's. The two boxes, 2 x 3 x 4 = 24 mm3
    /// and 2 x 3 x 5 = 30 mm3, tell which was converted. A box without its last triangle has that
    /// triangle's three edges open; one with a triangle twice has three edges of three triangles.
    #[test]
    fn a_repaired_mesh_gives_way_to_the_given_one_only_for_its_open_edges() {
        let (repaired, triangles) = box_mesh([2., 3., 4.]);
        let (given, _) = box_mesh([2., 3., 5.]);
        let open = triangles[..11].to_vec();
        let mut doubled = triangles.clone();
        doubled.push(triangles[0]);
        let convert = |of_repaired: &[[u32; 3]], of_given: &[[u32; 3]], tolerance: f64| {
            let (repaired, given) = (repaired.as_slice(), given.as_slice());
            reconstruct_repaired_mesh((repaired, of_repaired), (given, of_given), tolerance, Overlaps::Unite)
        };
        let volume = |made: &MeshReconstruction| {
            assert_eq!(made.body.face_count(), 6);
            solidcraft_kernel::measure_mass(&made.body).unwrap().volume
        };
        let refused = |answer: Result<(MeshReconstruction, ConvertedMesh)>| match answer {
            Err(Error::Mesh(why)) => why,
            other => panic!("expected a mesh refusal, got {other:?}"),
        };

        let (made, of) = convert(&triangles, &triangles, 0.05).unwrap();
        assert_eq!(of, ConvertedMesh::Repaired);
        assert!((volume(&made) - 24.).abs() < 1e-7);

        let (made, of) = convert(&open, &triangles, 0.05).unwrap();
        assert_eq!(of, ConvertedMesh::Given);
        assert!((volume(&made) - 30.).abs() < 1e-7);

        // Crowded edges alone, and a tolerance out of range, are no open edges.
        let why = refused(convert(&doubled, &triangles, 0.05));
        assert!(why.contains("found 0 open edges, 3 non-manifold edges"), "{why}");
        let why = refused(convert(&open, &triangles, 2.));
        assert!(why.contains("tolerance"), "{why}");

        let why = refused(convert(&open, &doubled, 0.05));
        assert!(why.contains("found 3 open edges, 0 non-manifold edges"), "{why}");
    }

    /// Cancelled work is cancelled, not refused for the mesh's edges.
    #[test]
    fn a_cancelled_conversion_of_a_repaired_mesh_is_cancelled() {
        let (positions, triangles) = box_mesh([2., 3., 4.]);
        let stop = solidcraft_kernel::Stop::new();
        stop.stop();
        let answer = stop.within(|| {
            let (positions, triangles) = (positions.as_slice(), triangles.as_slice());
            reconstruct_repaired_mesh((positions, &triangles[..11]), (positions, triangles), 0.05, Overlaps::Unite)
        });
        assert!(matches!(answer, Err(Error::Cancelled)), "{answer:?}");
    }

    #[test]
    fn oversized_mesh_refusal_names_the_reduction_target() {
        let error = reconstruct_mesh(&[], &vec![[0, 0, 0]; MAX_TRIANGLES + 1], 0.05, Overlaps::Unite).unwrap_err().to_string();
        assert!(error.contains(&format!("{} triangles", MAX_TRIANGLES + 1)), "{error}");
        assert!(error.contains(&format!("reduce the mesh to {MAX_TRIANGLES} triangles or fewer before converting")), "{error}");
    }

    #[test]
    fn a_folded_sliver_refusal_names_the_failed_check() {
        // A closed pyramid with a base folded over a narrow triangle on the base plane.
        let positions = [[0., 0., 0.], [5., 8., 0.], [10., 0., 0.], [5., 1e-5, 0.], [5., 4., 6.]].map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles = [[0, 2, 3], [0, 1, 2], [1, 0, 4], [2, 1, 4], [3, 2, 4], [0, 3, 4]];
        // Test change (round 25, scx sc-911 G14 [182], PF4610): the pin refused the sliver (its
        // check failed on the folded base). The two base triangles lie in one plane and face
        // opposite ways, so where they overlap they cancel: the base is the large triangle
        // (area 40) less the sliver (area 10 x 1e-5 / 2 = 5e-5), a concave quadrilateral, and
        // the solid is the pyramid on it, apex 6 above. scx cancels the fold exactly and builds
        // that valid body (best for users over the pin's refusal). Its volume is the base's
        // area times 6 / 3: 80 less at most the sliver's 1e-4 (the sliver's tip lies within the
        // model's resolution of the base edge, so it may be kept or merged).
        let fitted = reconstruct_mesh(&positions, &triangles, 0.05, Overlaps::Unite).unwrap();
        assert!(fitted.body.validity().is_empty(), "{:?}", fitted.body.validity());
        let volume = solidcraft_kernel::measure_mass(&fitted.body).unwrap().volume;
        assert!((80.0 - 1e-4 - 1e-9..=80.0 + 1e-9).contains(&volume), "{volume}");
    }

    #[test]
    fn public_mesh_conversion_preserves_malformed_and_original_budget_refusals() {
        let positions = [Vec3::ZERO, Vec3::new(1., 0., 0.), Vec3::new(0., 1., 0.)];
        assert!(matches!(reconstruct_mesh(&positions, &[[0, 1, 2]], 0.05, Overlaps::Unite), Err(Error::Mesh(_))));
        assert!(matches!(reconstruct_mesh(&positions, &[[0, 1, u32::MAX]], 0.05, Overlaps::Unite), Err(Error::Mesh(_))));
        let triangles = reconstruct_mesh(&[], &vec![[0, 0, 0]; MAX_TRIANGLES + 1], 0.05, Overlaps::Unite).unwrap_err().to_string();
        assert!(triangles.contains("50001 triangles") && triangles.contains("50000"), "{triangles}");
        let vertices = reconstruct_mesh(&vec![Vec3::ZERO; MAX_TRIANGLES * 3 + 1], &[], 0.05, Overlaps::Unite).unwrap_err().to_string();
        assert!(vertices.contains("150001 vertices") && vertices.contains("150000"), "{vertices}");
        for tolerance in [f64::NAN, f64::INFINITY, 0., -1., 2.] {
            assert!(matches!(reconstruct_mesh(&positions, &[[0, 1, 2]], tolerance, Overlaps::Unite), Err(Error::Mesh(_))));
        }
    }
}

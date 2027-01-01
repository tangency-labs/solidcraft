//! Open patches from height samples ([`mesh_heights`]).
//!
//! Convert Mesh's rebuild at the record boundary: a source triangle mesh fitted by the kernel
//! ([`solidcore::mesh_reconstruction`]) and its solid written as a record, and a damaged source
//! mesh repaired toward a closed one ([`crate::faceted_exchange::repair`]). This module converts
//! positions on the way in and the solid on the way out; the fitting and certification are the
//! kernel's.

use solidcore::mesh_reconstruction::{
    convert, MeshReconstruction as KernelReconstruction, PlacesIn, ReconstructionError, Strips,
    MAX_TRIANGLES,
};
pub use solidcore::mesh_reconstruction::{Overlaps, ReconstructionKind, FACE_ORDER_VERSION};
use solidcore::scan_mesh::{self, ScanMeshError};
use solidcore::SolidError;
use solidcore_convert::vec3;
use solidcore_record::{brep::Brep, Vec3};

use crate::body::Body;
pub use crate::faceted_exchange::repair::RepairReport;
use crate::faceted_exchange::repair::{self, RepairError};
use crate::session::run;
use crate::{Error, Result};

/// Maximum number of input rows before duplicate removal.
pub const MAX_HEIGHT_SAMPLES: usize = scan_mesh::MAX_SAMPLES;

/// One edge-connected patch of the measured surface.
#[derive(Debug)]
pub struct HeightPatch {
    /// Number of consecutive triangles in the patch.
    pub faces: usize,
    /// Oriented boundary walks over the original sample rows.
    pub boundaries: Vec<Vec<u32>>,
    /// Surface area in square millimetres.
    pub area: f64,
}

/// An indexed open mesh or the rows that disagree in the chosen projection.
#[derive(Debug)]
pub enum HeightMesh {
    /// Two different heights at one projected point.
    Conflict([u32; 2]),
    /// Triangles retained after checking their edges in 3D.
    Patches {
        /// Connected patches in triangle order.
        patches: Vec<HeightPatch>,
        /// Number of candidate triangles over the edge limit.
        discarded: usize,
        /// Input rows unused by any triangle, including duplicates.
        unused: Vec<u32>,
        /// Exact repeat measurements.
        duplicates: Vec<u32>,
        /// Original sample row of each vertex.
        vertex_rows: Vec<u32>,
        /// Three vertex indices per triangle in patch order.
        indices: Vec<u32>,
        /// Upper median of the shortest incident edges in millimetres.
        spacing: Option<f64>,
    },
}

/// Mesh height samples along `direction` with an edge limit in millimetres.
///
/// # Errors
/// Invalid or oversized input, cancellation or a failure to triangulate or index the scan.
pub fn mesh_heights(points: &[Vec3], direction: Vec3, max_edge: f64) -> Result<HeightMesh> {
    let too_many = |count: usize| {
        Error::Mesh(format!("{count} samples exceed the limit of {MAX_HEIGHT_SAMPLES}").into())
    };
    if points.len() > MAX_HEIGHT_SAMPLES {
        return Err(too_many(points.len()));
    }
    run("mesh height samples", |kernel| {
        let samples = native_points(points);
        let mesh = match scan_mesh::mesh_heights(kernel, &samples, vec3(direction), max_edge) {
            Err(ScanMeshError::Kernel(error)) => return Err(error),
            Err(ScanMeshError::TooManySamples { count }) => return Ok(Err(too_many(count))),
            Err(ScanMeshError::ConflictingHeights { rows }) => {
                return Ok(Ok(HeightMesh::Conflict(rows)));
            }
            Ok(mesh) => mesh,
        };
        let indexed = mesh.indexed(kernel, &samples)?;
        let patches = mesh
            .patches
            .into_iter()
            .map(|p| HeightPatch {
                faces: p.triangle_count(),
                boundaries: p.boundaries,
                area: p.area,
            })
            .collect();
        Ok(Ok(HeightMesh::Patches {
            patches,
            discarded: mesh.discarded,
            unused: mesh.unused,
            duplicates: mesh.duplicates,
            vertex_rows: indexed.vertex_rows,
            indices: indexed.indices,
            spacing: indexed.spacing,
        }))
    })?
}

/// A converted source mesh at the record boundary.
#[derive(Clone, Debug)]
pub struct MeshReconstruction {
    /// The reconstructed solid as a geometry record.
    pub body: Brep,
    /// The representation certified by the kernel.
    pub kind: ReconstructionKind,
    /// The numbers of each face of `body`, by which applications name it. A face's number is its
    /// place in `body` in the order of [`FACE_ORDER_VERSION`], except where a fold's sides were
    /// joined into one face or parts of the mesh were united: there the faces have the numbers of
    /// the mesh's facets without either. A face made of several facets has all their numbers,
    /// pieces of one facet share its number, and the number of a facet that is gone is on no face.
    /// A curved face fitted to a united part has a number past the facets'.
    pub face_numbers: Vec<Vec<u32>>,
    /// The representation whose faces the numbers count: `kind`, but the facets for united parts.
    pub numbered: ReconstructionKind,
    /// Parts of the mesh may still run through each other in `body`, their shared volume
    /// counted twice.
    pub overlapping: bool,
    /// For a mesh whose parts were united, what 0.72.0 numbered its faces by.
    pub united: Option<UnitedPlaces>,
}

/// The numbers SolidCraft 0.72.0 gave the faces of a mesh whose parts are united: their places in
/// the solid it made, with both sides of every fold, or the numbers of the mesh's facets where it
/// did not unite the parts. Designs it saved name the faces by them.
#[derive(Clone, Debug)]
pub struct UnitedPlaces {
    /// The representation of that solid.
    pub kind: ReconstructionKind,
    /// 0.72.0 left the parts as shells of their own, their shared volume counted for each.
    pub apart: bool,
    /// The numbers of each face of [`MeshReconstruction::body`], in ascending order; none for a
    /// face that solid had not.
    pub places: Vec<Vec<u32>>,
}

/// A source mesh as it is handed in: its corners (mm), and its triangles over them.
pub type SourceMesh<'a> = (&'a [Vec3], &'a [[u32; 3]]);

/// Which mesh [`reconstruct_repaired_mesh`] made its solid of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertedMesh {
    /// The repaired mesh.
    Repaired,
    /// The mesh as it was given: the repaired one was refused for its open edges.
    Given,
}

/// Convert a source triangle mesh within the length tolerance, retaining its facets when
/// analytic reconstruction is inapplicable. Source normals and display settings are unused.
///
/// # Errors
/// Malformed source meshes, invalid tolerances and failures during construction or record export.
pub fn reconstruct_mesh(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> Result<MeshReconstruction> {
    reconstruct_mesh_with(positions, triangles, tolerance, Overlaps::Unite)
}

/// [`reconstruct_mesh`], with what becomes of parts of the mesh that run through each other.
///
/// # Errors
/// As [`reconstruct_mesh`].
pub fn reconstruct_mesh_with(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tolerance: f64,
    overlaps: Overlaps,
) -> Result<MeshReconstruction> {
    check_size((positions, triangles))?;
    let native = native_points(positions);
    let fitted = run("reconstruct mesh", |k| {
        answered(convert(
            k,
            &native,
            triangles,
            tolerance,
            Strips::Close,
            overlaps,
        ))
    })??;
    exported(fitted)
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
) -> Result<(MeshReconstruction, ConvertedMesh)> {
    reconstruct_repaired_mesh_with(repaired, given, tolerance, Overlaps::Unite)
}

/// [`reconstruct_repaired_mesh`], with what becomes of parts of the mesh that run through each
/// other.
///
/// # Errors
/// As [`reconstruct_repaired_mesh`].
pub fn reconstruct_repaired_mesh_with(
    repaired: SourceMesh<'_>,
    given: SourceMesh<'_>,
    tolerance: f64,
    overlaps: Overlaps,
) -> Result<(MeshReconstruction, ConvertedMesh)> {
    check_size(repaired)?;
    let native = native_points(repaired.0);
    let (fitted, converted) = run("reconstruct mesh", |k| {
        let refusal = match convert(
            k,
            &native,
            repaired.1,
            tolerance,
            Strips::LeaveOpen,
            overlaps,
        ) {
            Err(ReconstructionError::Kernel(
                refusal @ SolidError::MeshTopology { open: 1.., .. },
            )) => refusal,
            other => {
                return Ok(answered(other)?.map(|fitted| (fitted, ConvertedMesh::Repaired)));
            }
        };
        // Refused before anything was built: the kernel is as it was. A cancelled call must not
        // start over.
        k.check_cancelled("reconstruct mesh")?;
        if check_size(given).is_err() {
            return Err(refusal);
        }
        let native = native_points(given.0);
        match convert(k, &native, given.1, tolerance, Strips::Close, overlaps) {
            Ok(fitted) => Ok(Ok((fitted, ConvertedMesh::Given))),
            Err(ReconstructionError::Kernel(stopped @ SolidError::Cancelled { .. })) => {
                Err(stopped)
            }
            Err(_) => Err(refusal),
        }
    })??;
    Ok((exported(fitted)?, converted))
}

/// Refuse a mesh past the conversion's size limits, with its counts.
fn check_size((positions, triangles): SourceMesh<'_>) -> Result<()> {
    if triangles.len() > MAX_TRIANGLES {
        return Err(Error::Mesh(
            format!(
                "the mesh has {} triangles, more than the {MAX_TRIANGLES} conversion can take; reduce the mesh to {MAX_TRIANGLES} triangles or fewer before converting",
                triangles.len()
            )
            .into(),
        ));
    }
    let max_vertices = MAX_TRIANGLES * 3;
    if positions.len() > max_vertices {
        return Err(Error::Mesh(
            format!(
                "the mesh has {} vertices, more than the {max_vertices} conversion can take",
                positions.len()
            )
            .into(),
        ));
    }
    Ok(())
}

/// The mesh's corners as the kernel's points.
fn native_points(positions: &[Vec3]) -> Vec<solidcore::Vec3> {
    positions.iter().copied().map(vec3).collect()
}

/// The kernel's answer as a kernel call's ([`run`]): a refusal of the mesh in its own words, any
/// other failure as the kernel's error.
fn answered(
    answer: std::result::Result<KernelReconstruction, ReconstructionError>,
) -> solidcore::Result<Result<KernelReconstruction>> {
    match answer {
        Err(ReconstructionError::FacetedValidity { check, detail }) => {
            let reason = detail.map_or_else(
                || check.into(),
                |detail| format!("{check}: {detail}").into(),
            );
            Ok(Err(Error::Mesh(reason)))
        }
        Err(ReconstructionError::Kernel(SolidError::InvalidInput {
            operation: "reconstruct mesh",
            reason,
        })) => Ok(Err(Error::Mesh(reason.into()))),
        Err(ReconstructionError::Kernel(error)) => Err(error),
        Ok(fitted) => Ok(Ok(fitted)),
    }
}

/// The kernel's solid written as a record.
fn exported(fitted: KernelReconstruction) -> Result<MeshReconstruction> {
    let (kind, numbered, overlapping) = (fitted.kind, fitted.numbered, fitted.overlapping);
    let (kept, united) = (fitted.face_numbers, fitted.united);
    let (body, order) = Body::new(fitted.body).to_record()?;
    let places = order.record_faces();
    let face_numbers = if let Some(kept) = kept {
        let mut numbers = vec![Vec::new(); body.faces.len()];
        for (face, number) in kept {
            if let Some(list) = places
                .get(&face)
                .and_then(|&place| numbers.get_mut(place as usize))
            {
                list.push(number);
            }
        }
        numbers
    } else {
        (0..).take(body.faces.len()).map(|n| vec![n]).collect()
    };
    let united = match united {
        None => None,
        Some(PlacesIn::Body) => Some(UnitedPlaces {
            kind,
            apart: false,
            places: (0..).take(body.faces.len()).map(|n| vec![n]).collect(),
        }),
        Some(PlacesIn::Facets) => Some(UnitedPlaces {
            kind: ReconstructionKind::Faceted,
            apart: true,
            places: face_numbers.clone(),
        }),
        Some(PlacesIn::Unfolded { body: was, faces }) => {
            let was = match Body::new(*was).to_record() {
                Ok((_, order)) => order.record_faces(),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                // No design can name the faces of a solid that has no record.
                Err(_) => std::collections::BTreeMap::new(),
            };
            let mut numbers = vec![Vec::new(); body.faces.len()];
            for (unfolded, face) in faces {
                let list = places.get(&face);
                let list = list.and_then(|&place| numbers.get_mut(place as usize));
                if let (Some(list), Some(&number)) = (list, was.get(&unfolded)) {
                    list.push(number);
                }
            }
            for list in &mut numbers {
                list.sort_unstable();
            }
            Some(UnitedPlaces {
                kind,
                apart: false,
                places: numbers,
            })
        }
    };
    Ok(MeshReconstruction {
        body,
        kind,
        face_numbers,
        numbered,
        overlapping,
        united,
    })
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
}

/// Repair a damaged source mesh (holes, flipped, doubled and stray facets, corners a hair apart,
/// edges of more than two facets, slivers, folds) keeping its shape (no triangle uses a corner
/// more than 10 µm from where its own was), under the current cooperative
/// cancellation context and `stop`, the stop of the work it runs under (Cancel in an app):
/// [`repair::repair`]. A mesh it cannot close comes back as far as it got;
/// its report counts what is still open.
///
/// # Errors
/// A malformed or too large mesh, and cancellation.
pub fn repair_mesh(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    stop: &dyn Fn() -> bool,
) -> Result<MeshRepair> {
    let points: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let stopped = || crate::cancel::is_cancelled() || stop();
    let repaired = repair::repair(&points, triangles, &stopped).map_err(|error| match error {
        RepairError::Cancelled => Error::Cancelled,
        RepairError::Limit => Error::Mesh(limit_refusal(triangles.len()).into()),
        invalid @ RepairError::Invalid => Error::Mesh(invalid.to_string().into()),
    })?;
    let (points, triangles) = repaired.mesh.into_parts();
    Ok(MeshRepair {
        positions: points
            .into_iter()
            .map(|[x, y, z]| Vec3::new(x, y, z))
            .collect(),
        triangles,
        report: repaired.report,
    })
}

/// Whether [`repair_mesh`] would close the mesh, asked with a small part of its work limit:
/// `None` where that is not enough to tell.
///
/// # Errors
/// A malformed mesh, and cancellation.
pub fn repair_closes(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    stop: &dyn Fn() -> bool,
) -> Result<Option<bool>> {
    let points: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let stopped = || crate::cancel::is_cancelled() || stop();
    repair::closes(&points, triangles, &stopped).map_err(|error| match error {
        RepairError::Cancelled => Error::Cancelled,
        other => Error::Mesh(other.to_string().into()),
    })
}

/// What the repair's [`RepairError::Limit`] means for a mesh of `triangles` (#36058): more
/// triangles than [`repair::MOST_TRIANGLES`], with the size conversion takes after it (counted on
/// the repaired mesh, which gains triangles where holes are filled, so the source must stay under
/// it with room to spare: "fewer than", not "or fewer", #36110 review); under that
/// size, more work than the repair allows in one of the stages that share its work limit
/// (splitting edges where corners meet them part way, pairing the triangles of edges that more
/// than two share, filling holes, turning each closed shell by the shells it lies inside), too
/// many rounds to set aside closed pieces, more
/// points than a facet's index can number (2^32: indices 0 to `u32::MAX`, the points the repair
/// adds included), or,
/// at any size, memory it could not reserve (each failed reservation also ends in `Limit`). The
/// repair does not say which stopped it, so under that size the words name the work's five
/// stages, the point limit and the memory. The repair's own words say none of this.
fn limit_refusal(triangles: usize) -> String {
    if triangles > repair::MOST_TRIANGLES {
        format!(
            "the mesh has {triangles} triangles, more than the {} the repair can take; reduce the mesh to fewer than {MAX_TRIANGLES} triangles before converting: conversion takes at most {MAX_TRIANGLES} after the repair, which adds triangles where it fills holes",
            repair::MOST_TRIANGLES
        )
    } else {
        format!(
            "the mesh, of {triangles} triangles, needs more repair work than the repair's limit allows, more points than the repair can number ({}), or more memory than the repair could get: the work is to split edges where corners meet them part way, to sort out edges that more than two triangles share, to fill holes, to set aside closed pieces too small to repair, or to turn each closed shell by the shells it lies inside; fix those in the program that made the mesh, or free some memory, before converting again",
            u64::from(u32::MAX) + 1
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_meshes_export_analytic_and_faceted_records() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [2., 3., 0.],
            [0., 3., 0.],
            [0., 0., 4.],
            [2., 0., 4.],
            [2., 3., 4.],
            [0., 3., 4.],
        ]
        .map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let analytic = reconstruct_mesh(&positions, &triangles, 0.05).unwrap();
        assert_eq!(analytic.kind, ReconstructionKind::Analytic);
        assert_eq!(analytic.body.faces.len(), 6);
        assert_eq!(analytic.face_numbers, [0, 1, 2, 3, 4, 5].map(|n| vec![n]));
        analytic.body.validate_built().unwrap();
        let (body, _) = Body::from_record(&analytic.body, true).unwrap();
        assert!((body.mass_properties(1e-7).unwrap().volume - 24.).abs() < 1e-7);
        let points = [
            [1., 0., 0.],
            [0., 1., 0.],
            [-1., 0., 0.],
            [0., -1., 0.],
            [0., 0., 1.],
            [0., 0., -1.],
        ]
        .map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles = [
            [4, 0, 1],
            [4, 1, 2],
            [4, 2, 3],
            [4, 3, 0],
            [5, 1, 0],
            [5, 2, 1],
            [5, 3, 2],
            [5, 0, 3],
        ];
        let faceted = reconstruct_mesh(&points, &triangles, 0.05).unwrap();
        assert_eq!(faceted.kind, ReconstructionKind::Faceted);
        assert_eq!(faceted.body.faces.len(), 8);
        assert_eq!(
            faceted.face_numbers,
            [0, 1, 2, 3, 4, 5, 6, 7].map(|n| vec![n])
        );
        faceted.body.validate_built().unwrap();
        assert!(
            (crate::faceted::faceted_volume(&faceted.body)
                .unwrap()
                .unwrap()
                - 4. / 3.)
                .abs()
                < 1e-10
        );
        let (body, _) = Body::from_record(&faceted.body, true).unwrap();
        assert!((body.mass_properties(1e-7).unwrap().volume - 4. / 3.).abs() < 1e-7);
    }

    /// A pyramid on a flat base with a fold, 6 mm high: its triangle `[0, 2, 3]` lies on `[0, 1, 2]`
    /// and faces up, into the solid. No two triangles lie on one plane and share an edge but at the
    /// fold, so without the join each is a face, numbered by its place in the mesh; a cavity's
    /// faces come after the outer shell's also where the mesh lists them first. With the join a
    /// number names the face its triangle is part of, and the number of the triangle facing up
    /// names none. In the second base another triangle, `[3, 2, 5]`, folds back down below that
    /// one: the base has the numbers of both that face down.
    #[test]
    fn a_joined_fold_leaves_every_face_the_number_it_had() {
        let corners = [
            [0., 0., 0.],
            [5., 8., 0.],
            [10., 0., 0.],
            [5., 2., 0.],
            [5., 4., 6.],
            [6., 1., 0.],
            // The cavity's.
            [4.8, 4.4, 1.],
            [5.2, 4.4, 1.],
            [5., 4.8, 1.],
            [5., 4.5, 1.4],
        ];
        let up = [0, 2, 3];
        let once: &[[u32; 3]] = &[up, [0, 1, 2], [1, 0, 4], [2, 1, 4], [3, 2, 4], [0, 3, 4]];
        let twice: &[[u32; 3]] = &[
            up,
            [0, 1, 2],
            [3, 2, 5],
            [1, 0, 4],
            [2, 1, 4],
            [5, 2, 4],
            [3, 5, 4],
            [0, 3, 4],
        ];
        let cavity: &[[u32; 3]] = &[[6, 7, 8], [7, 6, 9], [8, 7, 9], [6, 8, 9]];
        for (outer, inner, faces) in [(once, &[][..], 5), (twice, &[], 6), (once, cavity, 9)] {
            for first in 0..outer.len() {
                let mut outer = outer.to_vec();
                outer.rotate_left(first);
                let mesh = [inner, &outer].concat();
                let used: Vec<u32> = (0..10)
                    .filter(|v| mesh.iter().flatten().any(|u| u == v))
                    .collect();
                let positions: Vec<_> = used
                    .iter()
                    .map(|&v| Vec3::from(corners[v as usize]))
                    .collect();
                let place =
                    |v: u32| u32::try_from(used.iter().position(|&u| u == v).unwrap()).unwrap();
                let triangles: Vec<_> = mesh.iter().map(|t| t.map(place)).collect();
                let made = reconstruct_mesh(&positions, &triangles, 0.05).unwrap();
                assert_eq!(made.kind, ReconstructionKind::Faceted);
                assert_eq!(made.body.faces.len(), faces);
                // The one face with all three corners of a triangle.
                let face_of = |t: [u32; 3]| {
                    let mut on = (0..made.body.faces.len() as u32).filter(|&f| {
                        let bounds =
                            |e: &&solidcore_record::brep::Edge| e.uses.iter().any(|u| u.face == f);
                        let ends: Vec<_> = made
                            .body
                            .edges
                            .iter()
                            .filter(bounds)
                            .flat_map(|e| e.vertices.map(|v| made.body.vertices[v as usize].point))
                            .collect();
                        t.iter().all(|&v| {
                            let corner = corners[v as usize];
                            let apart = |(a, b): (f64, f64)| (a - b).abs() > 1e-9;
                            ends.iter()
                                .any(|end| !end.iter().copied().zip(corner).any(apart))
                        })
                    });
                    let face = on
                        .next()
                        .unwrap_or_else(|| panic!("no face at {t:?}: {mesh:?}"));
                    assert_eq!(on.next(), None, "{t:?}: {mesh:?}");
                    face
                };
                let mut numbers = vec![Vec::new(); faces];
                for (number, t) in (0..).zip([&outer, inner].concat()) {
                    if t != up {
                        numbers[face_of(t) as usize].push(number);
                    }
                }
                assert_eq!(made.face_numbers, numbers, "{mesh:?}");
            }
        }
    }

    /// A post through a part, listed before or after it: a square one through the pyramid of
    /// `a_joined_fold_leaves_every_face_the_number_it_had`, whose triangle `[0, 2, 3]` faces up into
    /// it, and a twelve-sided one through a plate. The facets are numbered shell by shell as the
    /// mesh lists them, and no two lie on one plane but the fold's. In the united solid every face
    /// has the number of the facet on its plane: one face for each, two for each of the post's
    /// walls, which the part cuts in two, and none for the triangle facing up. The plate and its
    /// post are both analytic, and their faces still have the facets' numbers.
    ///
    /// 0.72.0 counted the places of the faces instead: of the same solid, or of one of 16 faces
    /// with the triangle facing up as a face of its own, whose place no face has now.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own planes, not ops geometry
    fn united_parts_keep_the_numbers_of_the_meshs_facets() {
        type Part = (Vec<Vec3>, Vec<[u32; 3]>);
        // The ends, then a wall on each side of the outline.
        let prism = |outline: &[[f64; 2]], low: f64, high: f64| -> Part {
            let n = u32::try_from(outline.len()).unwrap();
            let level = |z: f64| outline.iter().map(move |&[x, y]| Vec3::new(x, y, z));
            let mut triangles: Vec<_> = (2..n).map(|i| [0, i, i - 1]).collect();
            triangles.extend((2..n).map(|i| [n, n + i - 1, n + i]));
            for i in 0..n {
                let j = (i + 1) % n;
                triangles.extend([[i, j, n + j], [i, n + j, n + i]]);
            }
            (level(low).chain(level(high)).collect(), triangles)
        };
        let pyramid: Part = (
            [
                [0., 0., 0.],
                [5., 8., 0.],
                [10., 0., 0.],
                [5., 2., 0.],
                [5., 4., 6.],
            ]
            .map(Vec3::from)
            .to_vec(),
            vec![
                [0, 2, 3],
                [0, 1, 2],
                [1, 0, 4],
                [2, 1, 4],
                [3, 2, 4],
                [0, 3, 4],
            ],
        );
        let square = prism(&[[5.2, 4.6], [6., 4.6], [6., 5.4], [5.2, 5.4]], -2., 8.);
        let plate = prism(
            &[[-10., -10.], [10., -10.], [10., 10.], [-10., 10.]],
            0.,
            2.,
        );
        let h = 27f64.sqrt();
        let quarter = [[6., 0.], [h, 3.], [3., h]];
        let turned = quarter.map(|[x, y]: [f64; 2]| [-y, x]);
        let half = [quarter, turned].concat();
        let twelve = [half.clone(), half.iter().map(|&[x, y]| [-x, -y]).collect()].concat();
        let round = prism(&twelve, -1., 7.);
        for (part, post, folded) in [(pyramid, square, true), (plate, round, false)] {
            for post_first in [false, true] {
                let what = format!("folded {folded}, post first {post_first}");
                let (first, second) = if post_first {
                    (&post, &part)
                } else {
                    (&part, &post)
                };
                let offset = u32::try_from(first.0.len()).unwrap();
                let positions = [first.0.clone(), second.0.clone()].concat();
                let moved = second.1.iter().map(|t| t.map(|i| i + offset));
                let triangles: Vec<_> = first.1.iter().copied().chain(moved).collect();
                // Each facet's plane: a triangle of the pyramid, those of one side of a prism.
                let mut facets: Vec<[solidcore::math::Vec3; 2]> = Vec::new();
                for t in &triangles {
                    let [a, b, c] = t.map(|i| vec3(positions[i as usize]));
                    let normal = (b - a).cross(c - a).unitize().unwrap();
                    if facets.last().is_none_or(|last| last[1].dot(normal) < 0.999) {
                        facets.push([a, normal]);
                    }
                }
                let made = reconstruct_mesh(&positions, &triangles, 0.05).unwrap();
                assert!(!made.overlapping, "{what}");
                assert_eq!(made.numbered, ReconstructionKind::Faceted, "{what}");
                let kind = if folded {
                    ReconstructionKind::Faceted
                } else {
                    ReconstructionKind::Analytic
                };
                assert_eq!(made.kind, kind, "{what}");
                let mut found = vec![0; facets.len()];
                for (f, numbers) in (0..).zip(&made.face_numbers) {
                    let ends: Vec<_> = made
                        .body
                        .edges
                        .iter()
                        .filter(|e| e.uses.iter().any(|u| u.face == f))
                        .flat_map(|e| e.vertices.map(|v| made.body.vertices[v as usize].point))
                        .map(|end| vec3(Vec3::from(end)))
                        .collect();
                    let &[number] = numbers.as_slice() else {
                        panic!("{what}: face {f} has the numbers {numbers:?}");
                    };
                    let [at, normal] = facets[number as usize];
                    for end in ends {
                        let off = normal.dot(end - at).abs();
                        assert!(off < 1e-9, "{what}: face {f} is {off} off facet {number}");
                    }
                    found[number as usize] += 1;
                }
                // The post's ends, then its walls; the pyramid's triangle facing up, or the plate.
                let mut post = vec![2; facets.len() - 6];
                post[..2].fill(1);
                let part = vec![usize::from(!folded), 1, 1, 1, 1, 1];
                let wanted = if post_first {
                    [post, part]
                } else {
                    [part, post]
                };
                assert_eq!(found, wanted.concat(), "{what}");
                let united = made.united.unwrap();
                assert_eq!(united.kind, made.kind, "{what}");
                assert!(!united.apart, "{what}");
                let mut places = united.places.concat();
                assert!(united.places.iter().all(|p| p.len() == 1), "{what}");
                if !folded {
                    assert!((0..).zip(&places).all(|(n, &place)| n == place), "{what}");
                }
                places.sort_unstable();
                places.dedup();
                assert_eq!(places.len(), made.body.faces.len(), "{what}");
                let past = places.len() + usize::from(folded);
                assert!((places[places.len() - 1] as usize) < past, "{what}");
            }
        }
    }

    /// A 20 x 20 x 2 plate whose top and bottom are fans of four triangles about (-60, -40), far outside
    /// it, with a twelve-sided post through it. On the top those on the sides x = 10 and y = 10 face up and
    /// cover the plate and all from there to (-60, -40), and the other two face down over what lies past the
    /// plate: `700 + 500 - 300 - 500 = 400` = 20 x 20. The middles of the two facing up, (-13.3, -13.3) and
    /// (-20, -6.7), lie off the plate, yet its top has the number of the facet they are, and its bottom too.
    #[test]
    #[allow(clippy::disallowed_methods)] // the test's own post, not ops geometry
    fn a_face_whose_triangles_reach_far_past_it_keeps_its_number() {
        let square = |z: f64| {
            [[-10., -10.], [10., -10.], [10., 10.], [-10., 10.]].map(|[x, y]| Vec3::new(x, y, z))
        };
        let mut positions = [square(0.), square(2.)].concat();
        positions.push(Vec3::new(-60., -40., 2.));
        positions.push(Vec3::new(-60., -40., 0.));
        let mut triangles = Vec::new();
        for i in 0..4 {
            let j = (i + 1) % 4;
            triangles.extend([[i, j, 4 + j], [i, 4 + j, 4 + i]]);
            triangles.extend([[8, 4 + i, 4 + j], [9, j, i]]);
        }
        // Radius 6 from z = -1 to 7: the ends, then the walls.
        let h = 27f64.sqrt();
        let quarter = [[6., 0.], [h, 3.], [3., h]];
        let half = [quarter, quarter.map(|[x, y]| [-y, x])].concat();
        for z in [-1., 7.] {
            positions.extend(half.iter().map(|&[x, y]| Vec3::new(x, y, z)));
            positions.extend(half.iter().map(|&[x, y]| Vec3::new(-x, -y, z)));
        }
        triangles.extend((2..12).map(|i| [10, 10 + i, 9 + i]));
        triangles.extend((2..12).map(|i| [22, 21 + i, 22 + i]));
        for i in 0..12 {
            let j = (i + 1) % 12;
            triangles.extend([[10 + i, 10 + j, 22 + j], [10 + i, 22 + j, 22 + i]]);
        }
        let made = reconstruct_mesh(&positions, &triangles, 0.05).unwrap();
        assert!(!made.overlapping);
        assert!(made.united.is_some());
        assert_eq!(made.kind, ReconstructionKind::Analytic);
        assert_eq!(made.numbered, ReconstructionKind::Faceted);
        let (body, _) = Body::from_record(&made.body, true).unwrap();
        // 800, and 6 mm of the post, whose section is 12 / 2 x 6 x 6 x sin 30 = 108.
        assert!((body.mass_properties(1e-7).unwrap().volume - 1448.).abs() < 1e-6);
        // The facets: on the plate its four walls and on each end one up and one down, 8, and the post's 14.
        // A face that is none of them gets a number past them.
        assert!(
            made.face_numbers.iter().flatten().all(|&n| n < 22),
            "{:?}",
            made.face_numbers
        );
    }

    /// An axis box from the origin to `size`: 12 triangles.
    fn box_mesh([x, y, z]: [f64; 3]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let positions = [
            [0., 0., 0.],
            [x, 0., 0.],
            [x, y, 0.],
            [0., y, 0.],
            [0., 0., z],
            [x, 0., z],
            [x, y, z],
            [0., y, z],
        ]
        .map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        (positions.to_vec(), triangles.to_vec())
    }

    /// A 10 mm cube with the faults of a decimated scan: one triangle missing (a hole of three
    /// edges), one triangle given twice, one triangle of no area, and beside the cube a closed
    /// speck 0.12 mm long and 3.6e-6 mm across (its corners as in solidcore-meshfit's
    /// `a_speck_whose_corner_lies_on_two_of_its_sides_is_dropped_in_either_order`). The repair
    /// fills the hole and drops the repeated triangle; the speck is closed, so it stays in the
    /// repaired mesh, and conversion refused that mesh with "degenerate triangle". The speck
    /// bounds no volume: the solid is the cube, 1000 mm3.
    #[test]
    fn a_cube_with_the_faults_of_a_decimated_scan_converts_after_repair() {
        let (mut positions, mut triangles) = box_mesh([10., 10., 10.]);
        triangles.remove(11);
        triangles.push(triangles[0]);
        triangles.push([4, 5, 5]);
        let (c, a, d, m) = (8, 9, 10, 11);
        positions.extend([
            Vec3::new(20., 0., 0.),
            Vec3::new(20.1, 3.6e-6, 0.),
            Vec3::new(20.12, 0., 0.),
            Vec3::new(20.05, 0., 0.),
        ]);
        triangles.extend([[a, c, d], [a, d, m], [a, m, c], [c, m, d]]);
        assert!(reconstruct_mesh(&positions, &triangles, 0.05).is_err());

        let repaired = repair_mesh(&positions, &triangles, &|| false).unwrap();
        assert!(repaired.report.closed(), "{:?}", repaired.report);
        assert_eq!(repaired.report.holes_filled, 1, "{:?}", repaired.report);
        assert_eq!(repaired.report.facets_doubled, 1, "{:?}", repaired.report);
        let (made, of) = reconstruct_repaired_mesh(
            (&repaired.positions, &repaired.triangles),
            (&positions, &triangles),
            0.05,
        )
        .unwrap();
        assert_eq!(of, ConvertedMesh::Repaired);
        assert_eq!(made.body.faces.len(), 6);
        made.body.validate_built().unwrap();
        let (body, _) = Body::from_record(&made.body, true).unwrap();
        assert!((body.mass_properties(1e-7).unwrap().volume - 1000.).abs() < 1e-7);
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
            reconstruct_repaired_mesh((repaired, of_repaired), (given, of_given), tolerance)
        };
        let volume = |made: &MeshReconstruction| {
            assert_eq!(made.body.faces.len(), 6);
            let (body, _) = Body::from_record(&made.body, true).unwrap();
            body.mass_properties(1e-7).unwrap().volume
        };
        let refused = |answer: Result<(MeshReconstruction, ConvertedMesh)>| match answer {
            Err(Error::Mesh(why)) => why.to_string(),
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
        assert!(
            why.contains("found 0 open edges, 3 non-manifold edges"),
            "{why}"
        );
        let why = refused(convert(&open, &triangles, 2.));
        assert!(why.contains("tolerance"), "{why}");

        let why = refused(convert(&open, &doubled, 0.05));
        assert!(
            why.contains("found 3 open edges, 0 non-manifold edges"),
            "{why}"
        );
    }

    /// Cancelled work is cancelled, not refused for the mesh's edges.
    #[test]
    fn a_cancelled_conversion_of_a_repaired_mesh_is_cancelled() {
        let (positions, triangles) = box_mesh([2., 3., 4.]);
        let token = crate::cancel::CancelToken::new();
        token.cancel();
        let answer = crate::cancel::within(&token, || {
            let (positions, triangles) = (positions.as_slice(), triangles.as_slice());
            reconstruct_repaired_mesh((positions, &triangles[..11]), (positions, triangles), 0.05)
        });
        assert!(matches!(answer, Err(Error::Cancelled)), "{answer:?}");
    }

    #[test]
    fn oversized_mesh_refusal_names_the_reduction_target() {
        let error = reconstruct_mesh(&[], &vec![[0, 0, 0]; MAX_TRIANGLES + 1], 0.05)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("{} triangles", MAX_TRIANGLES + 1)),
            "{error}"
        );
        assert!(
            error.contains(&format!(
                "reduce the mesh to {MAX_TRIANGLES} triangles or fewer before converting"
            )),
            "{error}"
        );
    }

    #[test]
    fn a_sliver_refusal_names_the_failed_check() {
        // A closed pyramid with an upright triangle 1e-5 mm high along one side of its base: a face
        // of its own, thinner than the kernel tells two edges apart.
        let positions = [
            [0., 0., 0.],
            [5., 8., 0.],
            [10., 0., 0.],
            [5., 0., 1e-5],
            [5., 4., 6.],
        ]
        .map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles = [
            [0, 2, 3],
            [0, 1, 2],
            [1, 0, 4],
            [2, 1, 4],
            [3, 2, 4],
            [0, 3, 4],
        ];
        let Err(Error::Mesh(reason)) = reconstruct_mesh(&positions, &triangles, 0.05) else {
            panic!("the sliver must be refused by the faceted validity check");
        };
        assert!(
            reason.starts_with("faceted solid failed geometry validation: "),
            "{reason}"
        );
        assert!(
            reason.contains("Open surface has partially coincident boundaries"),
            "{reason}"
        );
        assert!(!reason.contains("rebuilt face"), "{reason}");
    }

    #[test]
    fn public_mesh_conversion_preserves_malformed_and_current_budget_refusals() {
        let positions = [Vec3::ZERO, Vec3::new(1., 0., 0.), Vec3::new(0., 1., 0.)];
        assert!(matches!(
            reconstruct_mesh(&positions, &[[0, 1, 2]], 0.05),
            Err(Error::Mesh(_))
        ));
        assert!(matches!(
            reconstruct_mesh(&positions, &[[0, 1, u32::MAX]], 0.05),
            Err(Error::Mesh(_))
        ));
        let triangles = reconstruct_mesh(&[], &vec![[0, 0, 0]; MAX_TRIANGLES + 1], 0.05)
            .unwrap_err()
            .to_string();
        assert!(
            triangles.contains(&format!("{} triangles", MAX_TRIANGLES + 1)),
            "{triangles}"
        );
        assert!(
            triangles.contains(&format!(
                "reduce the mesh to {MAX_TRIANGLES} triangles or fewer"
            )),
            "{triangles}"
        );
        let vertices = reconstruct_mesh(&vec![Vec3::ZERO; MAX_TRIANGLES * 3 + 1], &[], 0.05)
            .unwrap_err()
            .to_string();
        let max_vertices = MAX_TRIANGLES * 3;
        assert!(
            vertices.contains(&format!("{} vertices", max_vertices + 1)),
            "{vertices}"
        );
        assert!(
            vertices.contains(&format!("more than the {max_vertices} conversion can take")),
            "{vertices}"
        );
        for tolerance in [f64::NAN, f64::INFINITY, 0., -1., 2.] {
            assert!(matches!(
                reconstruct_mesh(&positions, &[[0, 1, 2]], tolerance),
                Err(Error::Mesh(_))
            ));
        }
    }

    /// #36058: a mesh past the repair's size is refused with its count, the repair's limit and
    /// the size to reduce it under (conversion's, the smaller), not "the mesh is too large to
    /// repair". Conversion counts the repaired mesh, which gains triangles where holes are
    /// filled, so the words ask for fewer than that size and say why (#36110 review): a source
    /// of exactly that size could still be refused after the repair.
    #[test]
    fn a_mesh_too_large_to_repair_is_refused_with_its_size_the_limit_and_the_route() {
        let most = repair::MOST_TRIANGLES;
        let corners = [
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let refused = match repair_mesh(&corners, &vec![[0, 1, 2]; most + 1], &|| false) {
            Err(Error::Mesh(why)) => why.to_string(),
            other => panic!("expected a mesh refusal, got {other:?}"),
        };
        for words in [
            format!("{} triangles", most + 1),
            format!("more than the {most} the repair can take"),
            format!("reduce the mesh to fewer than {MAX_TRIANGLES} triangles"),
            format!("conversion takes at most {MAX_TRIANGLES} after the repair"),
            "adds triangles where it fills holes".to_string(),
        ] {
            assert!(refused.contains(&words), "{refused}");
        }
    }

    /// #36058 review: under the size limit, the repair's work limit is not only the holes': it is
    /// shared by splitting edges, pairing the triangles of crowded edges, filling holes and turning
    /// closed shells by their nesting, so the refusal names the work and the four stages, never
    /// only the holes; and, since the repair ends a failed memory reservation the same way, it
    /// names the memory and the advice to free some too. 25,000 closed
    /// tetrahedra share one edge, each with one triangle running along it each way and no other
    /// defect, so pairing that edge weighs 25,000 x 25,000 pairs, past the limit, before any hole
    /// is looked at (there is none).
    #[test]
    fn a_work_limit_reached_before_any_hole_is_filled_names_the_work_not_the_holes() {
        let mut points = vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
        let mut triangles: Vec<[u32; 3]> = Vec::new();
        for i in 0..25_000_u32 {
            let z = 0.5 + f64::from(i) * 0.1;
            let (a, b) = (2 + 2 * i, 3 + 2 * i);
            points.push(Vec3::new(5.0, 1.0, z));
            points.push(Vec3::new(5.0, -1.0, z));
            // a tetrahedron on the shared edge 0-1, every other edge shared by two of its faces
            triangles.extend([[0, 1, a], [1, 0, b], [0, a, b], [1, b, a]]);
        }
        let refused = match repair_mesh(&points, &triangles, &|| false) {
            Err(Error::Mesh(why)) => why.to_string(),
            other => panic!("expected a mesh refusal, got {other:?}"),
        };
        for words in [
            "100000 triangles",
            "needs more repair work than the repair's limit allows",
            "more points than the repair can number (4294967296)",
            "to sort out edges that more than two triangles share",
            "to turn each closed shell by the shells it lies inside",
            "or more memory than the repair could get",
            "or free some memory",
        ] {
            assert!(refused.contains(words), "{refused}");
        }
        assert!(!refused.contains("holes too large"), "{refused}");
    }
}

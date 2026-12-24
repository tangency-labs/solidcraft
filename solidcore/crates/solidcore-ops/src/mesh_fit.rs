//! Convert Mesh's rebuild at the record boundary: a source triangle mesh fitted by the kernel
//! ([`solidcore::mesh_reconstruction`]) and its solid written as a record, and a damaged source
//! mesh repaired toward a closed one ([`crate::faceted_exchange::repair`]). This module converts
//! positions on the way in and the solid on the way out; the fitting and certification are the
//! kernel's.

use solidcore::mesh_reconstruction::{
    reconstruct_with_diagnostics, ReconstructionError, MAX_TRIANGLES,
};
pub use solidcore::mesh_reconstruction::{ReconstructionKind, FACE_ORDER_VERSION};
use solidcore::SolidError;
use solidcore_convert::vec3;
use solidcore_record::{brep::Brep, Vec3};

use crate::body::Body;
pub use crate::faceted_exchange::repair::RepairReport;
use crate::faceted_exchange::repair::{self, RepairError};
use crate::session::run;
use crate::{Error, Result};

/// A converted source mesh at the record boundary.
#[derive(Clone, Debug)]
pub struct MeshReconstruction {
    /// The reconstructed solid as a geometry record.
    pub body: Brep,
    /// The representation certified by the kernel.
    pub kind: ReconstructionKind,
    /// The face of `body` each number names, by number. A face's number is its place in `body`
    /// in the order of [`FACE_ORDER_VERSION`], except where a fold's sides were joined into one
    /// face: the faces keep the numbers they have without the join, so `None` stands for a side
    /// that is gone, and a joined face may have several numbers. Applications name faces by these
    /// numbers.
    pub face_numbers: Vec<Option<u32>>,
    /// Parts of the mesh may still run through each other in `body`, their shared volume
    /// counted twice.
    pub overlapping: bool,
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
    let native = positions.iter().copied().map(vec3).collect::<Vec<_>>();
    let body = run("reconstruct mesh", |k| {
        match reconstruct_with_diagnostics(k, &native, triangles, tolerance) {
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
            Ok(body) => Ok(Ok(body)),
        }
    })??;
    let (kind, overlapping) = (body.kind, body.overlapping);
    let kept = body.face_numbers;
    let (body, order) = Body::new(body.body).to_record()?;
    let face_numbers = if let Some(kept) = kept {
        let places = order.record_faces();
        kept.into_iter()
            .map(|face| face.and_then(|face| places.get(&face).copied()))
            .collect()
    } else {
        (0..).take(body.faces.len()).map(Some).collect()
    };
    Ok(MeshReconstruction {
        body,
        kind,
        face_numbers,
        overlapping,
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

/// What the repair's [`RepairError::Limit`] means for a mesh of `triangles` (#36058): more
/// triangles than [`repair::MOST_TRIANGLES`], with the size conversion takes after it (counted on
/// the repaired mesh, which gains triangles where holes are filled, so the source must stay under
/// it with room to spare: "fewer than", not "or fewer", #36110 review); under that
/// size, more work than the repair allows in one of the stages that share its work limit
/// (splitting edges where corners meet them part way, pairing the triangles of edges that more
/// than two share, filling holes, turning each closed shell by the shells it lies inside), more
/// points than a facet's index can number (2^32: indices 0 to `u32::MAX`, the points the repair
/// adds included), or,
/// at any size, memory it could not reserve (each failed reservation also ends in `Limit`). The
/// repair does not say which stopped it, so under that size the words name the work's four
/// stages, the point limit and the memory. The repair's own words say none of this.
fn limit_refusal(triangles: usize) -> String {
    if triangles > repair::MOST_TRIANGLES {
        format!(
            "the mesh has {triangles} triangles, more than the {} the repair can take; reduce the mesh to fewer than {MAX_TRIANGLES} triangles before converting: conversion takes at most {MAX_TRIANGLES} after the repair, which adds triangles where it fills holes",
            repair::MOST_TRIANGLES
        )
    } else {
        format!(
            "the mesh, of {triangles} triangles, needs more repair work than the repair's limit allows, more points than the repair can number ({}), or more memory than the repair could get: the work is to split edges where corners meet them part way, to sort out edges that more than two triangles share, to fill holes, or to turn each closed shell by the shells it lies inside; fix those in the program that made the mesh, or free some memory, before converting again",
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
        assert_eq!(analytic.face_numbers, [0, 1, 2, 3, 4, 5].map(Some));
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
        assert_eq!(faceted.face_numbers, [0, 1, 2, 3, 4, 5, 6, 7].map(Some));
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
                let numbers: Vec<_> = [&outer, inner]
                    .concat()
                    .into_iter()
                    .map(|t| (t != up).then(|| face_of(t)))
                    .collect();
                assert_eq!(made.face_numbers, numbers, "{mesh:?}");
            }
        }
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

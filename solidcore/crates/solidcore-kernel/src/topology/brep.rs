//! The B-rep object (`SmBrep`): construction from serialized data, editing and
//! queries, split into the units `topology.brep_p1` .. `topology.brep_p10`.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`.
//!
//! | Rust      | Upstream                                                        |
//! |-----------|-----------------------------------------------------------------|
//! | [`cutting`] | `SmBrepCutting`, `SmPlaneCutter`, `SmApiCut` (unit `topology.brep_cutting`) |
//! | [`local_operation`] | `LocalOperation`                                     |
//! | [`mirror`]| `Mirror` (unit `topology.brep_mirror`)                          |
//! | [`p1`]    | see the module                                                  |
//! | [`p2`]    | see the module                                                  |
//! | [`p4`]    | `~SmBrep`, `DeleteEdge`, `DeleteVertex`, `StitchFaces`, `ShrinkGeometry` |
//! | [`p5`]    | B-rep editing and transformation operations, part 5             |
//! | [`p6`]    | see the module                                                  |
//! | [`p7`]    | see the module                                                  |
//! | [`planar_section`] | `CreatePlanarSectionCurves` (unit `topology.brep_planar_section`) |
//! | [`primitive_outward`] | (not upstream) a primitive's volume sign from its closed form |
//! | [`p8`]    | making faces from surfaces and from loops of curves              |
//! | [`vertex_fans`] | `SplitVertexByFans`, `JoinVertexFans` (the fork's, `4ecfbab`) |
//! | [`p10`]   | `MakeTopologyFromData`, `ProjectAndTrim`, `RemoveAllTopology`, `TestClosureSplitRegion` (edge version) |
//! | [`is_outward_solid`] | (not upstream) a valid closed solid facing out             |
//!
//! Deviations: the B-rep records are the arenas of [`crate::topology::Brep`].

pub mod cavity_shells;
mod cone_tip;
pub mod cutting;
pub mod dome;
pub mod enclosing;
pub mod flat_corners_off;
mod loop_samples;
pub mod mirror;
pub mod outer_shells;
pub mod p1;
pub mod p10;
pub mod p2;
pub mod p3;
pub mod p4;
pub mod p5;
pub mod p6;
pub mod p7;
pub mod p8;
pub mod p9;
pub mod planar_section;
pub mod primitive_outward;
pub mod seam_turn;
pub mod sheet;
pub mod side_extend;
pub mod touching_cavities;
pub mod trim_extend;
pub mod validation;
pub mod vertex_fans;

// Supported public paths; numbered modules are implementation partitions.
pub use p1::{create_parallel_projection_curves, edges, faces, regions, ParallelProjectionOptions};
pub use p10::{
    make_topology_from_data, merge_curves_on_surface_through_surface, MakeTopologyOptions,
    TopologyEnv, HEALER_VERSION,
};
pub use p2::{
    create_missing_uv_trim_curves, is_manifold_solid, is_sheet, shell_vertices, ArenaNotifyState,
};
pub use p3::{
    api_brep_copy, delete_face, new_brep, orient_trimmed_surfaces, topology_ref,
    with_kernel_callbacks, DeleteFaceOptions,
};
pub use p4::stitch_faces;
pub use p5::{
    make_edge_in_face, remove_topological_edges_and_vertices, stitch_and_orient, EdgeInFace,
    StitchAndOrientOptions,
};
pub use p7::copy_faces;
pub use p8::{
    create_face_from_surface, create_faces_with_curves, create_planar_face_with_3d_curves,
    create_planar_faces_with_3d_curves, FaceBuildEnv,
};
pub use p9::{make_vertex_loop, orient_sheet_surfaces, OrientSheetNote};

/// Whether `b` is a valid closed solid facing out (not upstream): one closed manifold solid
/// ([`is_manifold_solid`]), passed by the kernel's validity check (its pointer check and
/// `AssertValid`, [`validation::check_brep`] at `Level0`), and its volume proved positive by
/// its certified enclosure ([`crate::mass::enclosure::volume_sign`]; an undecided sign is
/// not).
///
/// The two guard the faceuse orientation together. A body with every face flipped
/// (`FlipFaceOrientation`, which leaves a face invalid) is still manifold and keeps a
/// positive volume (the integrator reads the loops and surfaces, not the uses' orientation):
/// the pointer check is what refuses it. A valid body turned inside out (its loops and
/// surfaces reversed with its uses) has a negative volume.
///
/// A sign the enclosure leaves undecided (its interval still holds 0 when refinement ends:
/// a gap between faces as large as the volume, or the cell budget spent) is "not a solid" on
/// purpose: a solid is what is proved one, so ops' `finish` refuses the body as
/// `NotSolidBecause(VolumeUndecided)`.
/// A body the enclosure cannot read at all is an error, not `false`: a face with no NURBS form
/// (an offset surface, as the offset of a round keeps; a curve-bounded or in-volume surface),
/// a face without trim loops, or weights not proved positive.
///
/// A region the kernel is unsure of is [`crate::SolidError::UnsureRegion`], not "not a solid":
/// the volume's sign would read it as void.
///
/// # Errors
///
/// Those of the manifold test, the validity check and the volume
/// ([`crate::mass::enclosure::volume_sign`]: [`crate::SolidError::Unsupported`] for a body
/// it cannot read); [`crate::SolidError::UnsureRegion`].
pub fn is_outward_solid(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<bool> {
    Ok(outward_solid_failure(k, b)?.is_none())
}

/// Which test a body fails to be a closed solid facing out ([`outward_solid_failure`] and its
/// siblings), in the order the tests run: the first one that fails is the one named. More tests
/// may be named, so a caller outside the kernel matches it with a wildcard or says it by its
/// `Display`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SolidTest {
    /// The body is not one closed manifold solid ([`is_manifold_solid`]).
    NotManifold,
    /// The body is neither one closed manifold solid nor closed solids touching along edges or
    /// at vertices ([`crate::query::api_queries::brep_is_closed_touching_solids`]): the test of
    /// [`is_outward_touching_solids`].
    NotClosedSolids,
    /// The validity check's pointer check failed ([`validation::check_brep`] at `Level0`: its
    /// status, or a report that leaves `AssertValid` unrun): a body with every face flipped
    /// (`FlipFaceOrientation`), or a vertex whose tolerance is 1000 times the body's.
    PointersInvalid,
    /// The pointer check passed but the validity check's `AssertValid` did not: a B-spline
    /// face whose surface has an internal pole, for one.
    Invalid,
    /// A loop's certified area leaves its orientation undecided. No test of the solid check
    /// decides a loop's orientation by its area yet, so none of the checks here returns it;
    /// it is named so a caller's match already covers it when one does.
    LoopOrientationUndecided,
    /// The volume's certified enclosure lies below 0: the body is proved inside out.
    VolumeNegative,
    /// The volume's certified enclosure still holds 0 when refinement ends: its sign is not
    /// proved ([`crate::mass::enclosure::VolumeSign::Undecided`]).
    VolumeUndecided,
}

impl core::fmt::Display for SolidTest {
    /// What the body fails, as a clause: "it is inside out".
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            SolidTest::NotManifold => "it is not one closed manifold solid",
            SolidTest::NotClosedSolids => {
                "it is not closed solids, even ones touching along edges or at vertices"
            }
            SolidTest::PointersInvalid => "its pointer check fails",
            SolidTest::Invalid => "its validity check fails",
            SolidTest::LoopOrientationUndecided => "a loop's orientation is undecided",
            SolidTest::VolumeNegative => "it is inside out",
            SolidTest::VolumeUndecided => "its volume's sign is undecided",
        })
    }
}

/// As [`is_outward_solid`], naming the test the body fails: `None` where it is a valid closed
/// solid facing out, else the first test that fails ([`SolidTest::NotManifold`],
/// [`SolidTest::PointersInvalid`], [`SolidTest::Invalid`], [`SolidTest::VolumeNegative`],
/// [`SolidTest::VolumeUndecided`]). The tests and their order are [`is_outward_solid`]'s.
///
/// # Errors
///
/// As [`is_outward_solid`].
pub fn outward_solid_failure(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<Option<SolidTest>> {
    if !is_manifold_solid(b)? {
        return Ok(Some(SolidTest::NotManifold));
    }
    valid_and_outward_failure(k, b)
}

/// One `AssertValid` finding by its label's typed code: `(type code, list index, test index)`
/// ([`crate::geom::assert_array::labels`]) and the label's short name, for a refusal to say
/// which check failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The label's `(type code, list index, test index)`.
    pub code: (i64, u64, u64),
    /// The label's short name (`m_pName`), `"?"` for a code with no label.
    pub name: &'static str,
}

impl Finding {
    fn of(r: &crate::geom::assert_array::AssertReport) -> Self {
        let name = crate::geom::assert_array::labels::label_list(r.reporting_type, r.list_index)
            .get(usize::try_from(r.test_index).unwrap_or(usize::MAX))
            .map_or("?", |l| l.name);
        Finding {
            code: (r.reporting_type, r.list_index, r.test_index),
            name,
        }
    }
}

/// What the body check (`check_brep` at level 0) finds of a body, kinks allowed
/// ([`validity_allowing_kinks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KinkedValidity {
    /// The pointer check failed, so `AssertValid` did not run.
    PointersInvalid,
    /// `AssertValid` failed with these findings that are not kinks (empty: it failed with no
    /// failing report).
    Invalid(Vec<Finding>),
    /// Valid but for these kink findings (none where `AssertValid` passed).
    Valid(Vec<Finding>),
}

/// The body check of `b` with `AssertValid`'s kink findings allowed: a curve kinked at an
/// interior knot, or a surface G1 or C0 discontinuous across a knot, decided by their reports'
/// typed codes ([`crate::geom::assert_array::labels::KINKS`]). A kink is a legitimate shape for
/// a face or edge: a control-point move kinks a circle's net at its joints (solidcraft#32569),
/// and a net given with a crease has one (solidcraft#32924). Any other `AssertValid` failure, or
/// a failed `AssertValid` with no failing report, is [`KinkedValidity::Invalid`]. The one
/// implementation of the rule, for a solid ([`solid_allowing_kinks_failure`]) and a sheet alike.
///
/// # Errors
///
/// The check's.
pub fn validity_allowing_kinks(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<KinkedValidity> {
    let c = validation::check_brep(k, b, validation::CheckLevel::Level0)?;
    // `AssertValid` does not run (`None`) where a pointer report failed
    if !c.pointers.is_passed() || c.assert_valid.is_none() {
        return Ok(KinkedValidity::PointersInvalid);
    }
    let failing: Vec<&crate::geom::assert_array::AssertReport> = c
        .reports
        .reports()
        .iter()
        .filter(|r| !r.ok && !r.is_warning())
        .collect();
    let (kinks, others): (Vec<_>, Vec<_>) = failing.into_iter().partition(|r| r.is_kink());
    let kinks: Vec<Finding> = kinks.into_iter().map(Finding::of).collect();
    if c.assert_valid == Some(true) {
        return Ok(KinkedValidity::Valid(kinks));
    }
    if kinks.is_empty() || !others.is_empty() {
        return Ok(KinkedValidity::Invalid(
            others.into_iter().map(Finding::of).collect(),
        ));
    }
    Ok(KinkedValidity::Valid(kinks))
}

/// As [`outward_solid_failure`], with `AssertValid`'s kink findings allowed
/// ([`validity_allowing_kinks`]). Any other `AssertValid` failure, or a failed `AssertValid`
/// with no failing report, is still [`SolidTest::Invalid`]; the other tests, and their order,
/// are [`outward_solid_failure`]'s.
///
/// # Errors
///
/// As [`outward_solid_failure`].
pub fn solid_allowing_kinks_failure(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<Option<SolidTest>> {
    if !is_manifold_solid(b)? {
        return Ok(Some(SolidTest::NotManifold));
    }
    valid_and_outward_allowing_kinks_failure(k, b)
}

/// As [`valid_and_outward_failure`], with `AssertValid`'s kink findings allowed
/// ([`validity_allowing_kinks`]): the part of [`solid_allowing_kinks_failure`] after its
/// topology test, for a caller that made its own (solids touching along edges or at vertices,
/// say).
///
/// # Errors
///
/// As [`solid_allowing_kinks_failure`], after its manifold test.
pub fn valid_and_outward_allowing_kinks_failure(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<Option<SolidTest>> {
    match validity_allowing_kinks(k, b)? {
        KinkedValidity::PointersInvalid => return Ok(Some(SolidTest::PointersInvalid)),
        KinkedValidity::Invalid(_) => return Ok(Some(SolidTest::Invalid)),
        KinkedValidity::Valid(_) => {}
    }
    crate::mass::integrator::properties::no_unsure_region(b)?;
    Ok(match crate::mass::enclosure::volume_sign(k, b)? {
        crate::mass::enclosure::VolumeSign::Positive(_) => None,
        crate::mass::enclosure::VolumeSign::Negative(_) => Some(SolidTest::VolumeNegative),
        crate::mass::enclosure::VolumeSign::Undecided(_) => Some(SolidTest::VolumeUndecided),
    })
}

/// As [`is_outward_solid`], the body allowed to be closed solids touching along edges or at
/// vertices ([`crate::query::api_queries::brep_is_closed_touching_solids`]), as a boolean's
/// result may be.
///
/// # Errors
///
/// As [`is_outward_solid`], and those of the touching-solids test.
pub fn is_outward_touching_solids(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<bool> {
    Ok(outward_touching_solids_failure(k, b)?.is_none())
}

/// As [`is_outward_touching_solids`], naming the test the body fails:
/// [`SolidTest::NotClosedSolids`] for its topology test, else as [`outward_solid_failure`].
///
/// # Errors
///
/// As [`is_outward_touching_solids`].
pub fn outward_touching_solids_failure(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<Option<SolidTest>> {
    if !is_manifold_solid(b)? && !crate::query::api_queries::brep_is_closed_touching_solids(b)? {
        return Ok(Some(SolidTest::NotClosedSolids));
    }
    valid_and_outward_failure(k, b)
}

/// The validity check, no unsure region, and the volume's sign, for a closed body: the part
/// of [`is_outward_solid`] and [`is_outward_touching_solids`] after their topology tests,
/// which both share. `true` only where the check passes (pointers and `AssertValid`, at
/// `Level0`), no region is unsure, and the volume is proved positive. A caller that holds
/// this proof for a body it has not changed since may take it for the body again under the
/// same kernel settings (solidcore-ops' proof reuse, #14830).
///
/// # Errors
///
/// As [`is_outward_solid`]'s, after its manifold test.
pub fn is_valid_and_outward(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<bool> {
    Ok(valid_and_outward_failure(k, b)?.is_none())
}

/// As [`is_valid_and_outward`], naming the test the body fails: [`SolidTest::PointersInvalid`],
/// [`SolidTest::Invalid`], [`SolidTest::VolumeNegative`] or [`SolidTest::VolumeUndecided`], in
/// that order; `None` where every one passes.
///
/// # Errors
///
/// As [`is_valid_and_outward`].
pub fn valid_and_outward_failure(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<Option<SolidTest>> {
    if let Some(test) = validity_failure(k, b)? {
        return Ok(Some(test));
    }
    crate::mass::integrator::properties::no_unsure_region(b)?;
    Ok(match crate::mass::enclosure::volume_sign(k, b)? {
        crate::mass::enclosure::VolumeSign::Positive(_) => None,
        crate::mass::enclosure::VolumeSign::Negative(_) => Some(SolidTest::VolumeNegative),
        crate::mass::enclosure::VolumeSign::Undecided(_) => Some(SolidTest::VolumeUndecided),
    })
}

/// The validity check alone, the first tests of [`valid_and_outward_failure`]:
/// [`SolidTest::PointersInvalid`] where the pointer check fails or leaves `AssertValid` unrun,
/// [`SolidTest::Invalid`] where `AssertValid` fails (at `Level0`), `None` where both pass. No
/// volume is computed, so its sign never decides the answer.
///
/// # Errors
///
/// The validity check's.
pub fn validity_failure(
    k: &mut crate::kernel::Kernel,
    b: &mut crate::topology::Brep,
) -> crate::Result<Option<SolidTest>> {
    let c = validation::check_brep(k, b, validation::CheckLevel::Level0)?;
    // `AssertValid` does not run (`None`) where a pointer report failed
    if !c.pointers.is_passed() || c.assert_valid.is_none() {
        return Ok(Some(SolidTest::PointersInvalid));
    }
    Ok((c.assert_valid != Some(true)).then_some(SolidTest::Invalid))
}

/// Whether an edge or a vertex lies on two faces whose exact plane supports have no common
/// point: a thin wall between them was squeezed away. Squeezing a strip can remove its face and
/// leave one edge, or leave the face with two of its corners identified, so both are read. No
/// edge or vertex has a point on both supports, even where the volume is right. A finding, not a
/// test of the solid: parts that build today carry such corners, so nothing is refused for it.
///
/// # Errors
///
/// A dangling topology id.
pub fn pinched_parallel_walls(b: &crate::topology::Brep) -> crate::Result<bool> {
    let incident = b
        .edge_list()
        .iter()
        .map(|&e| crate::topology::edge::faces(b, e, None))
        .chain(
            b.vertex_list()
                .iter()
                .map(|&v| crate::topology::vertex::faces(b, v)),
        );
    for faces in incident {
        let faces = faces?;
        for (i, &a) in faces.iter().enumerate() {
            for &c in faces.iter().skip(i + 1) {
                if crate::topology::edge::separate_plane_supports(b, a, c)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::is_outward_solid;
    use crate::kernel::{Kernel, KernelOptions};
    use crate::math::Vec3;
    use crate::primitive::api_primitives::{create_box, create_plane};
    use crate::topology::face::p1::flip_face_orientation;

    /// The kink codes are the kink checks' labels, and no other check is one: a surface's
    /// internal pole (`SmBSplineSurface` test 2) or a curve that kinks back on itself
    /// (`SmBSplineCurve` tests 9 and 10, a cusp) still fails [`super::solid_allowing_kinks_failure`].
    #[test]
    fn the_kink_codes_are_the_kink_checks_and_no_others() {
        use crate::geom::assert_array::labels::{
            is_kink, label_list, B_SPLINE_CURVE_TYPE, B_SPLINE_SURFACE_TYPE, KINKS, SURFACE_TYPE,
        };
        for &(t, list, test) in KINKS {
            let label = &label_list(t, list)[usize::try_from(test).unwrap()];
            assert!(
                matches!(label.name, "Bad CurveKink" | "Bad Surf Discontinuity"),
                "{t} {list} {test}: {}",
                label.name
            );
        }
        assert_eq!(
            label_list(B_SPLINE_SURFACE_TYPE, 0)[2].name,
            "Bad Internal Pole"
        );
        assert!(!is_kink(B_SPLINE_SURFACE_TYPE, 0, 2));
        assert_eq!(label_list(B_SPLINE_CURVE_TYPE, 0)[9].name, "Bad CurveCusp");
        assert!(!is_kink(B_SPLINE_CURVE_TYPE, 0, 9) && !is_kink(B_SPLINE_CURVE_TYPE, 0, 10));
        assert!(is_kink(SURFACE_TYPE, 0, 4));
    }

    /// A box faces out; the same box with every face flipped (still manifold, its volume still
    /// positive) does not, nor does a sheet.
    #[test]
    fn a_box_faces_out_and_its_flip_does_not() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_box(&mut k, Vec3::ZERO, 20.0, 20.0, 20.0).unwrap();
        assert!(is_outward_solid(&mut k, &mut b).unwrap());
        for f in b.face_list().to_vec() {
            flip_face_orientation(&mut b, f).unwrap();
        }
        assert!(crate::topology::brep::p2::is_manifold_solid(&b).unwrap());
        assert!(!is_outward_solid(&mut k, &mut b).unwrap());
        let mut sheet = create_plane(&mut k, Vec3::ZERO, 1.0, 1.0).unwrap();
        assert!(!is_outward_solid(&mut k, &mut sheet).unwrap());
        // and so for the solid test that allows kinks: a box has none, its flip is no solid
        let mut b = create_box(&mut k, Vec3::ZERO, 20.0, 20.0, 20.0).unwrap();
        assert_eq!(
            super::solid_allowing_kinks_failure(&mut k, &mut b).unwrap(),
            None
        );
        for f in b.face_list().to_vec() {
            flip_face_orientation(&mut b, f).unwrap();
        }
        assert!(super::solid_allowing_kinks_failure(&mut k, &mut b)
            .unwrap()
            .is_some());
    }
}

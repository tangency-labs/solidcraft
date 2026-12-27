//! Thickening a closed single-shell sheet into a hollow two-shell solid (tangency-labs/solidcraft#2693).
//!
//! A closed sheet has no open boundary edges, so sheet thickening cannot add side walls along a rim.
//! Instead, thickening produces a hollow solid bounded by two closed shells:
//! - one-sided: the sheet and its offset (the outer shell facing outward, the inner shell facing into
//!   the cavity), reusing the shell executive's offset + Boolean difference path;
//! - symmetric: two independent offsets of the sheet (`+t/2` and `-t/2`) so neither is an offset of an
//!   offset, combined by Boolean difference into one hollow solid.
//!
//! If the closed sheet's faces point inward (negative certified volume), its two shells are swapped
//! between the infinite and bounded regions so the offset executive sees an outward solid while the
//! requested thickness sign is inverted to stay along the sheet's original normals.

use crate::boolean::api_brep::boolean;
use crate::error::offset::{OffsetFailure, Unsoundness};
use crate::error::{EntityRef, Failure, Result};
use crate::geom::a_object::BooleanOperation;
use crate::geom::attribute::AttributeStore;
use crate::kernel::Kernel;
use crate::mass::enclosure::{volume_sign, VolumeSign};
use crate::offset::offset_geometry_creation::make_edges_on_analytics_exact;
use crate::query::api_queries::{brep_is_closed_manifold, brep_is_manifold_solid};
use crate::surface::surface::Surface;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::brep::validation::validate_and_update_tolerances;
use crate::topology::edge::NotificationStores;
use crate::topology::shell::{region_post_insert_shell, region_remove_shell};
use crate::topology::{Brep, BrepId, FaceId, RegionId, ShellId};

use super::attributes;
use super::p1::{seamed_faces_onto_nets, OffsetExecutive};
use super::p2::{offset_brep_simple, OffsetOptions};

const OP: &str = "offset::closed_thicken";

/// The infinite region, its shell, the single bounded material region, and its shell when `b` is a
/// closed manifold single-shell body (no existing cavities and no multiple lumps); `None` otherwise.
fn single_closed_shell(b: &Brep) -> Result<Option<(RegionId, ShellId, RegionId, ShellId)>> {
    if !is_manifold_solid(b)? {
        return Ok(None);
    }
    let Some(infinite) = b.infinite_region() else {
        return Ok(None);
    };
    let all_regions = bp1::regions(b, None)?;
    if all_regions.len() != 2 {
        return Ok(None);
    }
    let Some(&bounded) = all_regions.iter().find(|&&r| r != infinite) else {
        return Ok(None);
    };
    if b.region(bounded)?.is_void() != 0 {
        return Ok(None);
    }
    let inf_shells = &b.region(infinite)?.shells;
    let mat_shells = &b.region(bounded)?.shells;
    let (&[s_inf], &[s_mat]) = (inf_shells.as_slice(), mat_shells.as_slice()) else {
        return Ok(None);
    };
    if !b.shell(s_inf)?.is_faceuse_shell() || !b.shell(s_mat)?.is_faceuse_shell() {
        return Ok(None);
    }
    Ok(Some((infinite, s_inf, bounded, s_mat)))
}

/// Returns an outward-facing working copy of the closed single-shell body `b` together with whether
/// its orientation had to be reversed (`true` when `b`'s faces originally pointed inward).
/// Returns `Ok(None)` when `b` is not a closed manifold single-shell body.
///
/// # Errors
///
/// Returns `Unsoundness::VolumeUndecided` when the kernel's certified enclosure cannot decide the
/// shell's volume sign, or any underlying kernel error.
pub fn orient_closed_sheet_outward(k: &mut Kernel, b: &Brep) -> Result<Option<(Brep, bool)>> {
    let Some((infinite, s_inf, bounded, s_mat)) = single_closed_shell(b)? else {
        return Ok(None);
    };
    let mut work = b.clone_standing_for_self_keeping_definitions()?;
    match volume_sign(k, &mut work)? {
        VolumeSign::Positive(_) => Ok(Some((work, false))),
        VolumeSign::Negative(_) => {
            region_remove_shell(&mut work, infinite, s_inf)?;
            region_remove_shell(&mut work, bounded, s_mat)?;
            region_post_insert_shell(&mut work, infinite, s_mat)?;
            region_post_insert_shell(&mut work, bounded, s_inf)?;
            work.refresh_cached_topology();
            Ok(Some((work, true)))
        }
        VolumeSign::Undecided(_) => Err(Failure::new(
            OP,
            OffsetFailure::Unsound {
                what: Unsoundness::VolumeUndecided,
            },
        )
        .into_error()),
    }
}

/// `run` on `brep` with notification stores of its own, for a caller that keeps none: `brep`'s
/// attributes are seeded into them and written back after `run` succeeds, and its key is
/// restored.
fn with_own_stores(
    k: &mut Kernel,
    brep: &mut Brep,
    run: impl FnOnce(&mut Kernel, &mut Brep, &mut NotificationStores<'_>) -> Result<()>,
) -> Result<()> {
    let saved_key = brep.key();
    brep.set_key(attributes::result_key(EntityRef::Brep(BrepId::from_index(0))).key);
    let mut records = attributes::simple_records(brep);
    let mut store = AttributeStore::default();
    attributes::seed_attributes(brep, &attributes::result_key, &mut store)?;
    let result = {
        let mut stores = NotificationStores {
            records: &mut records,
            attributes: &mut store,
            key_of: &attributes::result_key,
        };
        run(k, brep, &mut stores)
    };
    if result.is_ok() {
        attributes::write_back_attributes(brep, &attributes::result_key, &store)?;
        attributes::record_result_owners(brep, &attributes::result_key)?;
        brep.refresh_cached_topology();
    }
    brep.set_key(saved_key);
    result
}

/// Replaces any implicit offset surfaces on `brep` with certified B-spline nets, preserving
/// `brep`'s own attributes.
fn replace_implicit_offsets_simple(k: &mut Kernel, brep: &mut Brep, tolerance: f64) -> Result<()> {
    with_own_stores(k, brep, |k, brep, stores| {
        OffsetExecutive::replace_implicit_offsets(k, brep, tolerance, stores)
    })
}

/// (not upstream) [`seamed_faces_onto_nets`] with notification identities of its own, preserving
/// `brep`'s own attributes: for a caller that keeps no notification stores.
///
/// # Errors
///
/// Those of [`seamed_faces_onto_nets`] and of carrying the attributes.
pub fn seamed_faces_onto_nets_simple(
    k: &mut Kernel,
    brep: &mut Brep,
    nets: Vec<(FaceId, Surface)>,
) -> Result<()> {
    with_own_stores(k, brep, |k, brep, stores| {
        seamed_faces_onto_nets(k, brep, nets, stores)
    })
}

/// Makes edges lying on analytic surfaces exact on `brep`, preserving its attributes.
fn make_edges_exact_simple(k: &mut Kernel, brep: &mut Brep) -> Result<()> {
    with_own_stores(k, brep, make_edges_on_analytics_exact)
}

/// Symmetrically thickens an outward-facing closed single-shell body `work` by `half` (`> 0`)
/// in both directions: builds `offset(work, +half)` and `offset(work, -half)` independently and
/// subtracts the inner solid from the outer solid into one hollow two-shell solid.
///
/// # Errors
///
/// Refuses when either offset collapses, folds, leaves no cavity, or fails to produce a closed
/// manifold solid, or when the Boolean difference fails to produce a closed manifold solid.
pub fn thicken_closed_symmetric(k: &mut Kernel, work: &Brep, half: f64) -> Result<Brep> {
    let tolerance = work.tolerance();
    let outer_opts = OffsetOptions {
        distance: half,
        extend_convex_edges: true,
        merge_results: true,
    };
    let inner_opts = OffsetOptions {
        distance: -half,
        extend_convex_edges: true,
        merge_results: true,
    };

    let mut work_out = work.clone_standing_for_self_keeping_definitions()?;
    let mut outer = offset_brep_simple(k, &mut work_out, outer_opts)?;
    if bp1::num_faces(&outer) == 0 || !brep_is_manifold_solid(&outer)? {
        return Err(Failure::new(
            OP,
            OffsetFailure::Unsound {
                what: Unsoundness::NotManifoldSolid,
            },
        )
        .into_error());
    }
    replace_implicit_offsets_simple(k, &mut outer, tolerance)?;

    let mut work_in = work.clone_standing_for_self_keeping_definitions()?;
    let mut inner = offset_brep_simple(k, &mut work_in, inner_opts)?;
    if bp1::num_faces(&inner) == 0 {
        return Err(
            Failure::new(OP, OffsetFailure::ShellLeavesNoCavity { distance: -half }).into_error(),
        );
    }
    if !brep_is_manifold_solid(&inner)? {
        return Err(Failure::new(
            OP,
            OffsetFailure::Unsound {
                what: Unsoundness::NotManifoldSolid,
            },
        )
        .into_error());
    }
    replace_implicit_offsets_simple(k, &mut inner, tolerance)?;

    let mut hollow = boolean(k, outer, inner, BooleanOperation::Difference)?.result;
    if bp1::num_faces(&hollow) == 0 || !brep_is_closed_manifold(&hollow)? {
        return Err(Failure::new(
            OP,
            OffsetFailure::Unsound {
                what: Unsoundness::NotManifoldSolid,
            },
        )
        .into_error());
    }
    make_edges_exact_simple(k, &mut hollow)?;
    validate_and_update_tolerances(k, &mut hollow, false, None, 0)?;
    hollow.refresh_cached_topology();
    Ok(hollow)
}

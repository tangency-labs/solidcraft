//! Offset a regularized source without aliasing the untouched outer operand.
//!
//! Private notifications carry the source's attributes through construction. Only
//! the finished cavity is registered in the caller's reserved result namespace.
//! Geometry owners are rebound from their proven private identities. No recursion.
//!
//! Upstream: none (regularized inner offsets).

use std::collections::BTreeMap;

use super::attributes;
use super::p2::{
    configured_shell_executive, OffsetNotifications, ShellOptions, SolidOffsetOptions,
};
use super::step_gaps::LoopGaps;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Result};
use crate::geom::attribute::AttributeStore;
use crate::kernel::Kernel;
use crate::topology::brep::p3;
use crate::topology::{Brep, BrepId, FaceId, NamingScheme};

#[allow(clippy::too_many_arguments)]
pub(super) fn shell_offset(
    kernel: &mut Kernel,
    source: &mut Brep,
    options: ShellOptions,
    open: &[FaceId],
    recharted_shell_triangles: bool,
    splits: &super::closing_strips::Splits,
    loop_gaps: LoopGaps,
    grown: &mut bool,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Brep> {
    let cavity = private_cavity(
        kernel,
        source,
        options,
        open,
        recharted_shell_triangles,
        splits,
        loop_gaps,
        grown,
    )?;
    adopt(cavity, caller)
}

/// The cavity of `source` (`open` kept) under private notifications: it carries the
/// source's attributes and names its geometry by its own private identities, and is not
/// yet registered with any caller ([`adopt`]). `grown` is set where a corner was grown over a
/// short gap ([`OffsetExecutive::corner_grown_over_gap`](super::OffsetExecutive)), also where the
/// offset is then refused.
///
/// # Errors
///
/// Those of the offset and of the attribute stores.
#[allow(clippy::too_many_arguments)]
pub(super) fn private_cavity(
    kernel: &mut Kernel,
    source: &mut Brep,
    options: ShellOptions,
    open: &[FaceId],
    recharted_shell_triangles: bool,
    splits: &super::closing_strips::Splits,
    loop_gaps: LoopGaps,
    grown: &mut bool,
) -> Result<Brep> {
    let (mut cavity, passed_a_foot) = cavity_as_made(
        kernel,
        source,
        options,
        open,
        recharted_shell_triangles,
        splits,
        loop_gaps,
        grown,
    )?;
    let wall = -options.offset.distance;
    // (not upstream, solidcraft#34749 review) with a strip left out, the cavity has to keep the wall
    // from it and from every face that stays; and so with a foot in parts left out, which is found
    // passed at points of its edges only (#40645 review)
    if (!splits.closed.is_empty() || passed_a_foot)
        && !super::closing_strips::keeps_wall(kernel, source, &mut cavity, open, wall)?
    {
        let near = OffsetFailure::LoopGapUncertified { face: None };
        return Err(Failure::new(super::closing_strips::OP, near).into_error());
    }
    Ok(cavity)
}

/// [`private_cavity`] without its check of the wall, and whether a round's foot in parts was left out of
/// it, which its caller then checks: walls put back later are missing from it still
/// ([`super::lost_bores`], #35649 review).
///
/// # Errors
///
/// Those of the offset.
#[allow(clippy::too_many_arguments)]
pub(super) fn cavity_as_made(
    kernel: &mut Kernel,
    source: &mut Brep,
    options: ShellOptions,
    open: &[FaceId],
    recharted_shell_triangles: bool,
    splits: &super::closing_strips::Splits,
    loop_gaps: LoopGaps,
    grown: &mut bool,
) -> Result<(Brep, bool)> {
    let source_owners: BTreeMap<_, _> = attributes::live_entities(source)
        .into_iter()
        .map(|entity| (entity, source.owner_identity(entity)))
        .collect();
    p3::rebind_geometry_owners(
        source,
        |entity| {
            source_owners
                .get(&entity)
                .copied()
                .unwrap_or_else(|| attributes::original_key(entity))
        },
        attributes::original_key,
    )?;
    source.set_naming(NamingScheme::Caller);
    let saved_key = source.key();
    source.set_key(attributes::original_key(EntityRef::Brep(BrepId::from_index(0))).key);
    let mut records = attributes::simple_records(source);
    let mut store = AttributeStore::default();
    let mut private = OffsetNotifications {
        records: &mut records,
        attributes: &mut store,
        original_key_of: &attributes::original_key,
        result_key_of: &attributes::result_key,
        original_curve_ref: &attributes::original_curve,
        result_curve_ref: &attributes::result_curve,
        boolean_source_lists: &attributes::source_lists,
        result_brep: attributes::result_key(EntityRef::Brep(BrepId::from_index(0))),
        merge_identities: Some(&attributes::SimpleIdentities),
    };
    let mut passed_a_foot = false;
    let outcome: Result<Brep> = (|| {
        attributes::seed_attributes(source, private.original_key_of, private.attributes)?;
        attributes::clear_offset_roles_in_store(
            source,
            private.original_key_of,
            private.attributes,
        )?;
        let mut executive = configured_shell_executive(source, options, open);
        executive.recharted_shell_triangles = recharted_shell_triangles;
        executive.loop_gaps = loop_gaps;
        executive.use_creator_tangency_tol(kernel);
        executive.set_closed_strips(splits);
        let made = executive.do_solid_offset(
            kernel,
            Some(&mut *source),
            SolidOffsetOptions::default(),
            &mut private,
        );
        *grown |= executive.corner_grown_over_gap;
        passed_a_foot = executive.round_ends.passed_a_foot;
        made
    })();
    source.set_key(saved_key);
    let mut cavity = outcome?;
    attributes::write_back_attributes(&mut cavity, &attributes::result_key, &store)?;
    attributes::record_result_owners(&mut cavity, &attributes::result_key)?;
    Ok((cavity, passed_a_foot))
}

/// Registers the finished private `cavity` in `caller`'s reserved result namespace: its
/// geometry owners are rebound from the identities it names them by, and its records and
/// attributes are seeded under the caller's result keys.
///
/// # Errors
///
/// Those of the attribute stores.
pub(super) fn adopt(mut cavity: Brep, caller: &mut OffsetNotifications<'_>) -> Result<Brep> {
    let owners: BTreeMap<_, _> = attributes::live_entities(&cavity)
        .into_iter()
        .map(|entity| (entity, cavity.owner_identity(entity)))
        .collect();
    p3::rebind_geometry_owners(
        &mut cavity,
        |entity| {
            owners
                .get(&entity)
                .copied()
                .unwrap_or_else(|| attributes::result_key(entity))
        },
        caller.result_key_of,
    )?;
    cavity.set_naming(NamingScheme::Caller);
    cavity.set_key(caller.result_brep.key);
    p3::seed_records(caller.records, &cavity, caller.result_key_of);
    attributes::seed_attributes(&cavity, caller.result_key_of, caller.attributes)?;
    Ok(cavity)
}

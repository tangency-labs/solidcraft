//! Not upstream (solidcraft#32919): an offset's result finished with certified sheets. Each
//! face the executive leaves on an implicit offset surface gets its certified net, which keeps
//! its definition (the base, the distance and the bound;
//! [`crate::surface::offset_definition`]), so the body's writer stores the face as that
//! definition rather than a fitted net of no stated kind. The shell does it inside the
//! executive ([`OffsetExecutive::replace_implicit_offsets`]); a closed thicken and a sheet
//! offset asked to keep its definitions do it here, on the executive's result, through one function.

use crate::error::{EntityRef, Result};
use crate::geom::attribute::AttributeStore;
use crate::kernel::Kernel;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1 as bp1;
use crate::topology::edge::NotificationStores;
use crate::topology::{Brep, BrepId};

use super::attributes;
use super::p1::{OffsetExecutive, Uncertifiable};

/// Replaces the implicit offset surfaces on `brep` with certified B-spline nets within
/// `tolerance` ([`OffsetExecutive::replace_implicit_offsets_where`], under the kernel's
/// "Certify geometry"), a face with no certified sheet handled as `uncertifiable` says,
/// preserving `brep`'s own attributes. Under [`Uncertifiable::KeepImplicit`] a body with no
/// implicit offset surface (its faces all planes and analytic surfaces, offset exactly) is left
/// as it is, its geometry not shrunk.
///
/// # Errors
///
/// Those of [`OffsetExecutive::replace_implicit_offsets_where`] and of carrying the attributes.
pub fn replace_implicit_offsets_simple(
    k: &mut Kernel,
    brep: &mut Brep,
    tolerance: f64,
    uncertifiable: Uncertifiable,
) -> Result<()> {
    if uncertifiable == Uncertifiable::KeepImplicit && !has_implicit_offset(brep)? {
        return Ok(());
    }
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
        OffsetExecutive::replace_implicit_offsets_where(
            k,
            brep,
            tolerance,
            uncertifiable,
            &mut stores,
        )
    };
    if result.is_ok() {
        attributes::write_back_attributes(brep, &attributes::result_key, &store)?;
        attributes::record_result_owners(brep, &attributes::result_key)?;
        brep.refresh_cached_topology();
    }
    brep.set_key(saved_key);
    result
}

/// Whether a face of `brep` is on an implicit offset surface.
///
/// # Errors
///
/// [`crate::error::SolidError::NotFound`] for a dangling face.
pub fn has_implicit_offset(brep: &Brep) -> Result<bool> {
    for f in bp1::faces(brep, None)? {
        if brep
            .face(f)?
            .surface
            .as_ref()
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::OffsetSurface(_)))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

//! A floating fillet or groove weld laid in its passes (B27-U3), as [`super::passes_of`] lays one on
//! parts: the same layouts, limits and notices, each pass carried along the sketch path as the weld
//! itself is ([`FloatRun`]), round its corners and to its shaped ends.
use cad_values::{Plane, Region2, Vec2};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Body;

use super::{Result, WeldNotice, passes_of};

use crate::weld::WeldSettings;
use crate::weld_float::{FloatRun, FloatSection};
use crate::weld_passes::Section;

/// The passes the floating weld of `section`, filled as `region`, is laid in along `run`; none where it is
/// one pass, or an edge weld.
pub(super) fn laid(
    s: &WeldSettings,
    section: &FloatSection,
    region: &Region2,
    run: FloatRun,
    notices: &mut Vec<WeldNotice>,
) -> Result<Option<Vec<Body>>> {
    if s.weld_type == "edge" {
        return Ok(None);
    }
    // the passes' frame: y the way out of the joint, its normal the path's direction
    let (from, out) = run.start()?;
    let across = Vec2::new(out.y, -out.x);
    let frame = Plane { origin: from.origin, x: from.dir_to_world(across), y: from.dir_to_world(out) };
    let leg = match section {
        FloatSection::Fillet { legs: [z1, z2], .. } => Some(z1.max(*z2)),
        FloatSection::Groove { .. } => None,
    };
    passes_of(s, &frame, &|frame| Ok(Section::floating(frame, &from, region, run.clone())), leg, notices)
}

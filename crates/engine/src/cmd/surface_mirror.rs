//! An edge in a mirror plane (#40202): the `mirror` continuity and its `plane`, read the same way
//! by every surface command that takes them. The surface leaves the plane square along the edge,
//! so that its mirror image carries on from it with no visible line. The kernel finds the plane
//! where none is picked and checks that the edge lies in it.

use serde_json::Value;
use solidcraft_doc::MirrorSide;

use super::features::plane_param_named;
use crate::params::bad;
use crate::{Result, Session};

/// The mirror plane `o` (called `name` in messages) asks for with `mirror` under `key`; `None`
/// where its continuity is another one.
pub(super) fn mirror_side(s: &Session, o: &Value, key: &str, name: &str, cmd: &str) -> Result<Option<MirrorSide>> {
    if !crate::schema::surface_mirror::mirror(o, key, name).map_err(|m| bad(cmd, m))? {
        return Ok(None);
    }
    let plane = match o.get("plane").filter(|v| !v.is_null()) {
        Some(v) => Some(plane_param_named(s, Some(v), cmd, &format!("{name}.plane"))?),
        None => None,
    };
    Ok(Some(MirrorSide { plane }))
}

//! An edge in a mirror plane (#40202): the `mirror` continuity and its `plane`, read the same way
//! by every surface command that takes them. The surface leaves the plane square along the edge,
//! so that its mirror image carries on from it with no visible line. The kernel finds the plane
//! where none is picked and checks that the edge lies in it.

use serde_json::Value;
use solidcraft_doc::{FeatureKind, Mat, MirrorSide, PlaneRef};

use super::features::plane_param_named;
use super::sketch::face::{IndexMode, capture_positions, capture_with};
use crate::params::bad;
use crate::{Result, Session};

/// The mirror plane `o` (called `name` in messages) asks for with `mirror` under `key`; `None`
/// where its continuity is another one. In the world, as the command's points are: `add_feature`
/// takes both into the active component's frame.
pub(super) fn mirror_side(s: &Session, o: &Value, key: &str, name: &str, cmd: &str) -> Result<Option<MirrorSide>> {
    if !crate::schema::surface_mirror::mirror(o, key, name).map_err(|m| bad(cmd, m))? {
        return Ok(None);
    }
    let plane = match o.get("plane").filter(|v| !v.is_null()) {
        // Found in the active component's frame. An edit's pick has its number from the finished
        // design, where a later feature can have numbered the faces anew.
        Some(v) if v.get("face").is_some() => {
            let mut plane = capture_with(s, v, cmd, IndexMode::MayBeStale)?;
            if super::component::moves_into_active_frame(s) {
                solidcraft_doc::map_plane_ref(&s.active_component_frame(), &mut plane);
            }
            Some(plane)
        }
        Some(v) => Some(plane_param_named(s, Some(v), cmd, &format!("{name}.plane"))?),
        None => None,
    };
    Ok(Some(MirrorSide { plane }))
}

/// Keep the moves shown but not captured yet that the faces picked for `kind`'s mirror planes were
/// picked at, as every feature on a face does.
pub(super) fn keep_positions(s: &mut Session, kind: &FeatureKind) -> Result<()> {
    for plane in kind.mirror_planes() {
        if matches!(plane, PlaneRef::Face { .. }) {
            capture_positions(s, plane)?;
        }
    }
    Ok(())
}

/// `plane`, as [`mirror_side`] gives it, taken along by `m` ([`super::surface::pick_on_body`]) with
/// the picks on a body that is shown elsewhere than the active component is. A plane that belongs
/// to the active component, or a face, is kept as it lies on that body now: followed from the
/// component's frame, it would leave the edge when either part moves.
pub(super) fn onto_body(s: &Session, plane: &mut PlaneRef, m: &Mat, cmd: &str) -> Result<()> {
    let shown = match plane {
        PlaneRef::Custom { .. } | PlaneRef::Placed { .. } => {
            solidcraft_doc::map_plane_ref(m, plane);
            return Ok(());
        }
        PlaneRef::Face { plane, .. } => *plane,
        ref named => {
            let doc = s.placed_document();
            let vals = doc.evaluation_values();
            let own = solidcraft_doc::plane_in_component(&doc, &vals, &s.model.state(), s.active_component, named)
                .map_err(|e| bad(cmd, format!("the mirror plane: {e}")))?;
            placed(&s.active_component_frame(), &own, cmd)?
        }
    };
    *plane = PlaneRef::Custom { plane: placed(m, &shown, cmd)? };
    Ok(())
}

fn placed(m: &Mat, plane: &cad_values::Plane, cmd: &str) -> Result<cad_values::Plane> {
    solidcraft_doc::map_plane(m, plane).ok_or_else(|| bad(cmd, "the mirror plane cannot be placed on the body"))
}

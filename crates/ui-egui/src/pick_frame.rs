//! A pick as a frame: a position and a direction. One conversion for every field that places
//! something by both ([`crate::selection::SelInput::frame`]), so a component, a named joint
//! origin, a datum, a face, an edge or a point means the same frame in each of them (#39314).
//! The frame itself comes from the engine and the kernel. This only says which one a pick means.
use crate::SolveApp;
use crate::dialogs::{Dialog, Vec3, construct_ref};
use crate::dialogs_align::is_circle;
use crate::dialogs_assembly::{self as assembly, SnapKind, SnapPt};
use crate::selection::{Accept, SelInput, point_value as pt};
use serde_json::{Value, json};
use solidcraft_engine::doc::{Mat, joints};
use solidcraft_engine::{Sel, Session};

/// Is the active field one for a frame?
pub(crate) fn picking(d: &Dialog) -> bool {
    d.active_input().is_some_and(SelInput::is_frame)
}

/// Is the active field one for a frame, or one of Move/Copy's points, that takes picks of `kind`?
/// For the picks only such a field takes from the Browser: a component's row, a named joint
/// origin's.
pub(crate) fn takes(d: &Dialog, kind: Accept) -> bool {
    d.active_input().is_some_and(|i| (i.is_frame() || i.is_move_point()) && i.accept & kind != 0)
}

/// The placement a pick belongs to, where the pick itself says it. For Align it is kept until
/// after the moving paths have been determined: a frame in world coordinates no longer has it.
pub(crate) fn owner(s: &Session, pick: &Sel) -> Option<Vec<u64>> {
    match pick {
        Sel::Occurrence { path } => Some(path.clone()),
        Sel::JointOrigin { name } => {
            let origin = s.joint_origin_for_alignment(&json!(name)).ok()?;
            let mut path = s.doc.occurrence_path(origin.occurrence)?;
            path.extend(origin.inside);
            Some(path)
        }
        Sel::ConstructionPoint { name, feature: None } | Sel::Axis { name, feature: None } | Sel::Plane { name, feature: None } => {
            solidcraft_engine::origins::datum(name).map(|d| d.path)
        }
        Sel::ConstructionPoint { feature: Some(id), .. } | Sel::Axis { feature: Some(id), .. } | Sel::Plane { feature: Some(id), .. } => {
            Some(s.feature_path(s.doc.feature(*id)?.component))
        }
        Sel::PlacedSketchPoint { path, .. } => Some(path.clone()),
        // Picked across sketches as "<sketch id>:<point id>".
        Sel::SketchPoint { id } => Some(s.feature_path(s.doc.feature(id.split_once(':')?.0.parse().ok()?)?.component)),
        _ => None,
    }
}

fn placement(m: Mat) -> Value {
    let v = |[x, y, z, _]: [f64; 4]| [x, y, z];
    json!({"occurrence":0,"frame":{"origin":v(m[3]),"x":v(m[0]),"z":v(m[2])}})
}

/// The frame `pick` stands for in the field `input`, in the world as it is shown: what a command
/// makes of [`reference`].
pub(crate) fn world(app: &SolveApp, input: &SelInput, pick: &Sel) -> Option<Mat> {
    let s = &app.session;
    let origin = s.joint_origin_for_alignment(&reference(app, input, pick).ok()?).ok()?;
    joints::resolve_for_align(&s.placed_document(), &s.model.state(), &origin, true).ok()
}

/// Where the view shows a pick that is a whole frame by itself: a component, its origin point or
/// a named joint origin. `None` for any other pick, or where the design no longer has it.
fn shown(s: &Session, pick: &Sel) -> Option<Mat> {
    match pick {
        Sel::Occurrence { path } => Some(s.occurrence_placement(path).ok()?.world),
        Sel::ConstructionPoint { name, .. } => {
            s.origin_point(name)?;
            Some(s.occurrence_placement(&solidcraft_engine::origins::datum(name)?.path).ok()?.world)
        }
        Sel::JointOrigin { name } => assembly::origins_world(s).into_iter().find(|(n, _)| n == name).map(|(_, m)| m),
        _ => None,
    }
}

/// A pick that is a whole frame by itself ([`shown`]), as a joint holds it: kept on its part, so
/// it moves with it. A named joint origin goes by its name; a component is the frame its own
/// origin has where the design places it.
pub(crate) fn attached(s: &Session, pick: &Sel) -> Option<SnapPt> {
    let world = shown(s, pick)?;
    let v = |[x, y, z, _]: [f64; 4]| Vec3::new(x, y, z);
    let param = match pick {
        Sel::JointOrigin { name } => json!(name),
        _ => {
            let path = owner(s, pick)?;
            let mut param = placement(s.doc.path_placement(&path)?.1);
            param["occurrence"] = json!(path.last()?);
            param["path"] = json!(path);
            param
        }
    };
    Some(SnapPt { at: v(world[3]), z: v(world[2]), kind: SnapKind::Vertex, param })
}

/// The frame `pick` stands for in the field `input`, as the joint origin parameter a command
/// takes: a name, or an object with the kind of place it lies on.
pub(crate) fn reference(app: &SolveApp, input: &SelInput, pick: &Sel) -> Result<Value, String> {
    let s = &app.session;
    let placed = |path: &[u64]| s.occurrence_placement(path).map(|p| placement(p.world)).map_err(|e| e.to_string());
    Ok(match pick {
        Sel::Occurrence { path } => placed(path)?,
        Sel::JointOrigin { name } => json!(name),
        Sel::ConstructionPoint { name, .. } if s.origin_point(name).is_some() => {
            let (path, _) = solidcraft_engine::origins::item(name).ok_or(tr!("align.frame_pick"))?;
            placed(&path)?
        }
        Sel::Vertex { body, point } if body.is_empty() => json!({"occurrence":0,"frame":{"origin":pt(*point),"x":[1,0,0],"z":[0,0,1]}}),
        Sel::SketchPoint { .. } | Sel::SketchCurve { .. } => construct_ref(app, pick)?,
        // Let the exact joint resolver decide the edge's middle or circle center.
        Sel::Edge { body, index, point } => {
            let path = assembly::placement_of_body(s, body).ok_or(tr!("align.frame_pick"))?;
            let key = if is_circle(s, body, *index) { "circle" } else { "edge" };
            let mut value = json!({"occurrence":path.last().copied().unwrap_or(0)});
            value[key] = pt(*point);
            if !path.is_empty() {
                value["path"] = json!(path);
            }
            value
        }
        _ => assembly::snap_in(app, input, pick).ok_or(tr!("align.frame_pick"))?.param,
    })
}

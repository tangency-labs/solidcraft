//! Flatten Surface (`sketch.flatten_surface`): a body's face laid flat without stretch into the
//! active sketch, as linked curves that follow the face (#29493, #1431). A flat, cylindrical or
//! conical face and any other face that is straight one way lie flat exactly; the kernel lays them
//! (`solidcraft_kernel::developables::flatten_face`), reached through the link's resolution in the
//! document (`solidcraft_doc::project::face_laid_flat`). A face that curves both ways is refused, or with
//! `stretch` laid flat with the least stretch, and the reply says how much that is.

use serde_json::Value;
use solidcraft_sketch::{LinkKind, LinkSource};

use super::sketch_project::one_link;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, bool_, direction3, str_, vec3};
use crate::schema::sketch_flatten::{FaceStretch, FlattenSurfaceParams, FlattenSurfaceResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const FLATTEN_CONTRACT: TypedContract<FlattenSurfaceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    "sketch.flatten_surface",
    "Flatten Surface",
    crate::checked!("sketch.flatten_surface", flatten),
)
.at("SKETCH", "REFERENCE")
.icon("unfold")
.enabled(in_sketch)
.contract(&FLATTEN_CONTRACT)
.output(output_schema_for::<FlattenSurfaceResult>)
.params(concat!(
    "face: [x,y,z] (a point on a flat, cylindrical or conical face, or another face that is straight one way: an extruded curve), body? (default: the body nearest the point); direction?: [x,y,z] (a direction along the face at the point, which becomes the sketch's x direction; default: the sketch's own x direction stays where it is); inside?: bool (default false: the face as seen from outside the body); stretch?: bool (default false: a face that curves both ways is refused; true lays it flat with the least stretch and returns `stretch`: {least, most, area} as ratios, 1.02 is 2 % more in the flat). The point stays where the sketch plane is nearest it, and lengths, angles and areas are the face's own. A full round of a cylinder or a cone is cut open at its seam. Needs an active sketch: linked curves that follow the face",
    created_doc!()
))];

/// The link the parameters ask for.
fn source(cmd: &str, p: &Value) -> Result<LinkSource> {
    let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on the face"))?;
    let body = str_(p, "body").unwrap_or("").to_string();
    let along = match p.get("direction") {
        None | Some(Value::Null) => None,
        Some(v) => Some(direction3(v).ok_or_else(|| bad(cmd, "`direction` must be a direction [x,y,z]"))?),
    };
    Ok(LinkSource::Flattened { body, at, along, inside: bool_(p, "inside").unwrap_or(false), stretch: bool_(p, "stretch").unwrap_or(false) })
}

/// The flat as the link `src` will resolve it in sketch `id`, from the model the link reads: the one
/// before the sketch, in the sketch's frame.
fn laid(s: &Session, cmd: &str, id: u64, src: &LinkSource) -> Result<solidcraft_doc::project::LaidFlat> {
    let before = s.model.state_before(id);
    let doc = super::sketch_project::placed_candidate(s, &s.doc);
    let named: Vec<&str> = src.bodies().into_iter().filter(|b| !b.is_empty()).collect();
    let st = super::sketch_project::state_for_sketch(s, &doc, id, &before, &named).map_err(|e| bad(cmd, e.to_string()))?;
    let plane = super::sketch_project::sketch_plane(&doc, id, &st)?;
    solidcraft_doc::project::face_laid_flat(&st, &plane, src).map_err(|e| bad(cmd, e.to_string()))
}

fn flatten(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.flatten_surface";
    let src = source(cmd, p)?;
    let allowed = matches!(src, LinkSource::Flattened { stretch: true, .. });
    let stretch = match super::sketch_store::active(s) {
        Some(id) if allowed => laid(s, cmd, id, &src)?.stretch.map(|k| FaceStretch { least: k.least, most: k.most, area: k.area }),
        _ => None,
    };
    let made = one_link(s, cmd, LinkKind::Project, src)?;
    serde_json::to_value(FlattenSurfaceResult { made, stretch, created: None, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

impl Session {
    /// The face that `sketch.flatten_surface` with these parameters would stretch, in small pieces,
    /// each with its own stretch, for a picture of where it stretches: with the active sketch, whose
    /// component's frame they are in. `None` for a face that lies flat as it is and a refused one.
    #[must_use]
    pub fn flatten_stretch_pieces(&self, params: &Value) -> Option<(u64, Vec<solidcraft_kernel::developables::StretchPiece>)> {
        let cmd = "sketch.flatten_surface";
        let id = super::sketch_store::active(self)?;
        let src = source(cmd, params).ok().filter(|s| matches!(s, LinkSource::Flattened { stretch: true, .. }))?;
        let pieces = laid(self, cmd, id, &src).ok()?.pieces;
        (!pieces.is_empty()).then_some((id, pieces))
    }
}

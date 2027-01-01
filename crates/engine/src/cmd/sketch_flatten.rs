//! Flatten Surface (`sketch.flatten_surface`): a body's face laid flat without stretch into the
//! active sketch, as linked curves that follow the face (#29493, #1431). A flat, cylindrical or
//! conical face and any other face that is straight one way lie flat exactly; the kernel lays them
//! (`solidcraft_kernel::developables::flatten_face`), reached through the link's resolution in the
//! document (`solidcraft_doc::project::face_laid_flat`). A face that curves both ways is refused.

use serde_json::Value;
use solidcraft_sketch::{LinkKind, LinkSource};

use super::sketch_project::one_link;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, bool_, direction3, str_, vec3};
use crate::schema::sketch_flatten::{FlattenSurfaceParams, FlattenSurfaceResult};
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
    "face: [x,y,z] (a point on a flat, cylindrical or conical face, or another face that is straight one way: an extruded curve), body? (default: the body nearest the point); direction?: [x,y,z] (a direction along the face at the point, which becomes the sketch's x direction; default: the sketch's own x direction stays where it is); inside?: bool (default false: the face as seen from outside the body). The point stays where the sketch plane is nearest it, and lengths, angles and areas are the face's own. A full round of a cylinder or a cone is cut open at its seam. Needs an active sketch: linked curves that follow the face",
    created_doc!()
))];

fn flatten(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.flatten_surface";
    let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on the face"))?;
    let body = str_(p, "body").unwrap_or("").to_string();
    let along = match p.get("direction") {
        None | Some(Value::Null) => None,
        Some(v) => Some(direction3(v).ok_or_else(|| bad(cmd, "`direction` must be a direction [x,y,z]"))?),
    };
    let inside = bool_(p, "inside").unwrap_or(false);
    let made = one_link(s, cmd, LinkKind::Project, LinkSource::Flattened { body, at, along, inside })?;
    serde_json::to_value(FlattenSurfaceResult { made, created: None, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}

//! Wrap to Face (`sketch.wrap_to_face`): the flat curves of a sketch wrapped round a cylindrical or
//! conical face at their true size, added to the active sketch as linked 3D curves (as Helix and
//! Project To Surface add theirs). The link's resolution in the document
//! (`solidcraft_doc::project::wrap_on_face`) reads the sketch and the face; the curves are the
//! kernel's.
//!
//! Where the sketch lies on the face is what the command was given (`anchor`, `from`, `angle`,
//! `flip`), saved with the link and written here alone.

use serde_json::Value;
use solidcraft_sketch::{LinkKind, LinkSource, WrapPlace};

use super::sketch_project::{one_link, relink};
use super::{CommandSpec, in_sketch};
use crate::params::{bad, num, str_, vec2, vec3};
use crate::schema::sketch_wrap::{WrapParams, WrapResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const WRAP_CONTRACT: TypedContract<WrapParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("sketch.wrap_to_face", "Wrap to Face", crate::checked!("sketch.wrap_to_face", wrap_to_face))
        .at("SKETCH", "REFERENCE")
        .icon("wrap_to_face")
        .enabled(in_sketch)
        .contract(&WRAP_CONTRACT)
        .output(output_schema_for::<WrapResult>)
        .params(concat!(
            "source: an earlier flat sketch, by id or name, curves?: [ids] (default: all but construction, also those drawn later), face: [x,y,z] (a point on a cylindrical or conical face), body? (default: the body nearest the point), anchor?: [x,y,z] (where on the face the sketch's `from` point lies; default the face point), from?: [x,y] (default the sketch's origin), angle?: degrees from the way round the face to the sketch's X (default 0: its Y runs along the face, up where it can), flip?: bool (read from behind the face), link?: id (a wrapped sketch's link in the active sketch: change it to these values, keeping its ids). The curves keep their drawn lengths and angles along the face and follow the sketch and the face. Needs an active sketch: one linked 3D curve for each chain; the reply gives how many turns round they reach, how close they are, whether they run past the face's edges and what was left out",
            created_doc!()
        ))];

fn wrap_to_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.wrap_to_face";
    let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on a cylindrical or conical face"))?;
    let sketch = super::features::sketch_id(s, p.get("source"), cmd, "source")?;
    let active = super::sketch_store::active(s).ok_or_else(|| EngineError::Other("no sketch is being edited".into()))?;
    if sketch == active {
        return Err(bad(cmd, "a sketch can't hold its own curves wrapped: make another sketch and wrap this one from there"));
    }
    let before = s.model.state_before(active);
    if before.sketch(sketch).is_none() && s.model.state().sketch(sketch).is_some() {
        return Err(bad(cmd, format!("sketch {sketch} comes after the sketch being edited in the timeline: wrap it from a later sketch")));
    }
    let curves = match p.get("curves") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => {
            let ids = v.as_array().map(|ids| ids.iter().map(|id| id.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>());
            ids.flatten().filter(|ids| !ids.is_empty()).ok_or_else(|| bad(cmd, "`curves` must list the ids of curves of the sketch"))?
        }
    };
    let anchor = match p.get("anchor") {
        None | Some(Value::Null) => at,
        Some(v) => vec3(v).ok_or_else(|| bad(cmd, "`anchor` must be a point [x,y,z] on the face"))?,
    };
    let from = match p.get("from") {
        None | Some(Value::Null) => cad_values::Vec2::ZERO,
        Some(v) => vec2(v).ok_or_else(|| bad(cmd, "`from` must be a point [x,y] of the wrapped sketch"))?,
    };
    let angle = match p.get("angle") {
        None | Some(Value::Null) => 0.0,
        Some(_) => num(p, "angle").filter(|a| a.is_finite() && a.abs() < 1e9).ok_or_else(|| bad(cmd, "`angle` must be a number of degrees"))?,
    };
    let flip = match p.get("flip") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`flip` must be true or false"))?,
    };
    let link = match p.get("link") {
        None | Some(Value::Null) => None,
        Some(v) => {
            Some(v.as_str().filter(|l| !l.is_empty()).ok_or_else(|| bad(cmd, "`link` must be the id of a wrapped sketch's link"))?.to_string())
        }
    };
    let body = str_(p, "body").unwrap_or("").to_string();
    let src = LinkSource::WrappedOnFace { sketch, curves, body, at, place: Box::new(WrapPlace { anchor, from, angle, flip }), made: Vec::new() };
    let report = |st: &solidcraft_doc::ModelState, src: &LinkSource| -> std::result::Result<_, solidcraft_doc::DocError> {
        let wrap = solidcraft_doc::project::wrap_on_face(st, src)?;
        let past_face = wrap.past_face(st);
        Ok((wrap, past_face))
    };
    let (made, (wrap, past_face)) = match link {
        None => {
            // The curves as the link will resolve them, and their refusal word for word, from the
            // model the link reads: the one before the active sketch, in the sketch's frame.
            let doc = super::sketch_project::placed_candidate(s, &s.doc);
            let named: Vec<&str> = src.bodies().into_iter().filter(|b| !b.is_empty()).collect();
            let st = super::sketch_project::state_for_sketch(s, &doc, active, &before, &named).map_err(|e| bad(cmd, e.to_string()))?;
            let r = report(&st, &src).map_err(|e| bad(cmd, e.to_string()))?;
            drop(st);
            drop(doc);
            (one_link(s, cmd, LinkKind::Include, src)?, r)
        }
        Some(link) => relink(s, cmd, &link, src, |old| matches!(old, LinkSource::WrappedOnFace { .. }), |st, _, src| report(st, src))?,
    };
    serde_json::to_value(WrapResult {
        made,
        turns: wrap.turns,
        bound: wrap.bound,
        past_face,
        left_out: wrap.left_out,
        notes: wrap.notes,
        created: None,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

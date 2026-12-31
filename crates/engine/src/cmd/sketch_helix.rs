//! Helix (`sketch.helix`): a helix wound on a cylindrical or conical face, added to the active
//! sketch as a linked 3D curve (as Offset Curve and Isoparametric Curve add theirs). Where it
//! lies is solved by `cad_geom::helix::place_helix` and the curve is the kernel's
//! (`solidcraft_kernel::helix_curve`), both reached through the link's resolution in the document
//! (`solidcraft_doc::project::helix_on_face`).
//!
//! The helix winds on the face's whole cylinder or cone, not on the face as trimmed: its extent
//! along the axis is the face's (where the face's generator through the pick meets its edges),
//! but about the axis it is not limited. On a face that covers only part of a turn, the helix
//! runs on past the face's side edges, on the same surface.

use serde_json::Value;
use solidcraft_sketch::{HelixDirection, HelixEnd, HelixInput, HelixSpec, LinkKind, LinkSource};

use super::sketch_project::{one_link, relink};
use super::{CommandSpec, in_sketch};
use crate::params::{bad, num, str_, vec3};
use crate::schema::sketch_helix::{HelixParams, HelixResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const HELIX_CONTRACT: TypedContract<HelixParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("sketch.helix", "Helix", crate::checked!("sketch.helix", helix))
    .at("SKETCH", "CREATE")
    .icon("helix")
    .enabled(in_sketch)
    .contract(&HELIX_CONTRACT)
    .output(output_schema_for::<HelixResult>)
    .params(concat!(
        "face: [x,y,z] (a point on a cylindrical or conical face), body? (default: the body nearest the point); input?: turns|pitch|turns_and_pitch (default turns); turns?: number (> 0, at most 124; with turns and turns_and_pitch); pitch?: mm per turn (> 0; with pitch and turns_and_pitch); start?: {angle: degrees} | {point: [x,y,z]} (default {angle: 0}; angles are about the face's axis from the world axis X, Y or Z least aligned with it; a start at an angle is on the face's end along the axis); end?: {angle} | {point} (default {angle: 0}; turns_and_pitch needs an angle); direction?: clockwise|counterclockwise (default clockwise, seen from the start looking along the axis toward the end: a right-hand helix); link?: id (a helix's link in the active sketch: change it to these values, keeping its ids). The turns are a target: the helix makes the nearest number of turns that ends at the end angle. With turns the helix runs the face's height (or to the end point); with pitch, to the end point, or the most turns of that pitch that stay on the face (refused when not even the fewest that end at the end angle do). Needs an active sketch: a linked 3D curve that follows the face; the reply gives the turns, pitch, height, start and end made",
        created_doc!()
    ))];

/// A start or end condition from its JSON: `{angle}` or `{point}`, `None` when left out.
fn end_of(p: &Value, key: &str, cmd: &str) -> Result<HelixEnd> {
    let msg = || bad(cmd, format!("`{key}` must be {{angle: degrees, below 1e9 either way}} or {{point: [x,y,z]}}"));
    match p.get(key) {
        None | Some(Value::Null) => Ok(HelixEnd::Angle(0.0)),
        Some(v) => match (v.get("angle"), v.get("point")) {
            (Some(a), None) => a.as_f64().filter(|a| a.is_finite() && a.abs() < 1e9).map(HelixEnd::Angle).ok_or_else(msg),
            (None, Some(pt)) => vec3(pt).map(HelixEnd::Point).ok_or_else(msg),
            _ => Err(msg()),
        },
    }
}

fn request(p: &Value) -> Result<(LinkSource, Option<String>)> {
    let cmd = "sketch.helix";
    let at = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x,y,z] on a cylindrical or conical face"))?;
    let body = str_(p, "body").unwrap_or("").to_string();
    let input = match str_(p, "input") {
        None => HelixInput::Turns,
        Some("turns") => HelixInput::Turns,
        Some("pitch") => HelixInput::Pitch,
        Some("turns_and_pitch") => HelixInput::TurnsAndPitch,
        Some(_) => return Err(bad(cmd, "`input` must be turns, pitch or turns_and_pitch")),
    };
    let positive = |key: &str, what: &str| -> Result<f64> {
        num(p, key).filter(|x| x.is_finite() && *x > 0.0).ok_or_else(|| bad(cmd, format!("`{key}` must be {what} more than 0")))
    };
    let turns = match input {
        HelixInput::Turns | HelixInput::TurnsAndPitch => positive("turns", "a number")?,
        HelixInput::Pitch => 0.0,
    };
    if turns > solidcraft_kernel::HELIX_CURVE_MAX_TURNS {
        return Err(bad(cmd, format!("`turns` must be at most {}", solidcraft_kernel::HELIX_CURVE_MAX_TURNS)));
    }
    let pitch = match input {
        HelixInput::Pitch | HelixInput::TurnsAndPitch => positive("pitch", "a number of mm")?,
        HelixInput::Turns => 0.0,
    };
    let start = end_of(p, "start", cmd)?;
    let end = end_of(p, "end", cmd)?;
    if input == HelixInput::TurnsAndPitch && matches!(end, HelixEnd::Point(_)) {
        return Err(bad(cmd, "turns and pitch fix where the helix ends: give `end` as {angle}, or give only the turns or only the pitch"));
    }
    let direction = match str_(p, "direction") {
        None | Some("clockwise") => HelixDirection::Clockwise,
        Some("counterclockwise") => HelixDirection::Counterclockwise,
        Some(_) => return Err(bad(cmd, "`direction` must be clockwise or counterclockwise")),
    };
    let link = match p.get("link") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().filter(|l| !l.is_empty()).ok_or_else(|| bad(cmd, "`link` must be the id of a helix's link"))?.to_string()),
    };
    let spec = HelixSpec { input, turns, pitch, start, end, direction };
    Ok((LinkSource::Helix { body, at, helix: Box::new(spec) }, link))
}

impl Session {
    /// Where the active sketch's stored link points are shown, including an explicit author path.
    pub fn helix_frame(&self) -> Option<solidcraft_doc::Mat> {
        let doc = super::sketch_project::placed_candidate(self, &self.doc);
        Some(super::sketch_project::sketch_frame(self, &doc, self.active_sketch?)?.1)
    }

    /// The angle handles use the command's local face, before the sketch. In particular the
    /// direction for zero degrees is chosen in that frame, never from a rotated world axis.
    pub fn helix_turns(&self, params: &Value) -> Option<cad_geom::helix::HelixAsk> {
        let id = self.active_sketch?;
        let local = crate::frames::to_local(self, "sketch.helix", params).ok()?;
        let (src, _) = request(local.as_ref().unwrap_or(params)).ok()?;
        let doc = super::sketch_project::placed_candidate(self, &self.doc);
        let before = self.model.state_before(id);
        let named: Vec<&str> = src.bodies().into_iter().filter(|b| !b.is_empty()).collect();
        let st = super::sketch_project::state_for_sketch(self, &doc, id, &before, &named).ok()?;
        let (_, _, ask) = solidcraft_doc::project::helix_request(&st, &src).ok()?;
        Some(ask)
    }
}

fn helix(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.helix";
    let (src, link) = request(p)?;
    let report = |st: &solidcraft_doc::ModelState, src: &LinkSource| solidcraft_doc::project::helix_on_face(st, src).map(|r| r.2);
    let (made, placed) = match link {
        None => {
            // The helix as the link will resolve it, and its refusal word for word, from the model
            // the link reads: the one before the active sketch, in the sketch's frame.
            let r = match super::sketch_store::active(s) {
                Some(id) => {
                    let before = s.model.state_before(id);
                    let doc = super::sketch_project::placed_candidate(s, &s.doc);
                    let named: Vec<&str> = src.bodies().into_iter().filter(|b| !b.is_empty()).collect();
                    let st = super::sketch_project::state_for_sketch(s, &doc, id, &before, &named).map_err(|e| bad(cmd, e.to_string()))?;
                    report(&st, &src)
                }
                None => report(&s.model.state(), &src),
            }
            .map_err(|e| bad(cmd, e.to_string()))?;
            (one_link(s, cmd, LinkKind::Include, src)?, r)
        }
        Some(link) => relink(s, cmd, &link, src, |old| matches!(old, LinkSource::Helix { .. }), |st, _, src| report(st, src))?,
    };
    serde_json::to_value(HelixResult {
        made,
        turns: placed.turns,
        pitch: placed.pitch,
        height: placed.height,
        start: placed.start,
        end: placed.end,
        created: None,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

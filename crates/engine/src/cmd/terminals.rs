//! Terminals (`inspect.terminals`, #32651): where wires, plugs and probes meet a part, read from
//! the exact faces of its bodies as they are placed now, imported parts included. The kernel
//! finds them ([`solidcraft_kernel::terminals`]: small plane faces bounded by convex edges only,
//! tips such as a pad's top or a pin's end, or by concave edges only, floors such as a socket's;
//! and [`solidcraft_kernel::like_features`]: whole round pins and sockets). Here the bodies are
//! chosen, round features are kept up to a diameter, and the reply is put together. Nothing in the design changes.
use serde_json::Value;

use super::CommandSpec;
use crate::params::{bad, string_list};
use crate::schema::terminals::{
    BodyTerminals, DEFAULT_AREA, DEFAULT_DIAMETER, RoundTerminal, TerminalFace, Terminals, TerminalsParams, TerminalsUnchecked,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "inspect.terminals";
const CONTRACT: TypedContract<TerminalsParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Find Terminals", crate::checked!("inspect.terminals", terminals))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<Terminals>)
    .params(
        "bodies?: [names] (default every solid body); max_area?: mm² (above 0, default 25: the largest flat face that counts); max_diameter?: mm (above 0, default 5: the widest round pin or socket that counts) \
         → bodies: [{body, tips: [{face, center (the centroid of its area; can lie outside an L-shaped or ring-shaped face), point_inside (somewhere in the face), normal, area_mm2}] (small plane faces bounded by convex edges only: a pad's top, a pin's end, a plug's tip; smallest first), \
         floors: [same] (bounded by concave edges only: a socket's or a pocket's floor), pins: [{faces, origin, axis, radius_mm, length_mm}] (whole round bosses), \
         sockets: [same] (whole round holes)}] (each body with a terminal, world coordinates), max_area_mm2, max_diameter_mm, unchecked: [{body, reason}] (mesh bodies, bodies the kernel refused). \
         Found on the exact faces; a pad joined flush to its trace is listed as one face with its trace, if the two together are within `max_area`; \
         each sloped face of a chamfered end is a tip of its own, and the end is the one facing along the pin",
    )];

fn terminals(s: &mut Session, p: &Value) -> Result<Value> {
    let max_area = match p.get("max_area") {
        None | Some(Value::Null) => DEFAULT_AREA,
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x > 0.0 && *x <= crate::schema::terminals::MAX_AREA)
            .ok_or_else(|| bad(CMD, "`max_area` must be a number of mm² above 0 and at most 1000000"))?,
    };
    let max_diameter = match p.get("max_diameter") {
        None | Some(Value::Null) => DEFAULT_DIAMETER,
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && *x > 0.0 && *x <= crate::schema::terminals::MAX_DIAMETER)
            .ok_or_else(|| bad(CMD, "`max_diameter` must be a number of mm above 0 and at most 1000"))?,
    };
    let world = s.world_state()?;
    let named = match p.get("bodies") {
        None | Some(Value::Null) => None,
        Some(_) => Some(string_list(CMD, p, "bodies")?),
    };
    if let Some(n) = named.iter().flatten().find(|n| world.body(n).is_none()) {
        return Err(bad(CMD, format!("no body `{n}`")));
    }
    let face = |t: &solidcraft_kernel::Terminal| TerminalFace {
        face: t.face,
        center: t.centroid,
        point_inside: t.point,
        normal: t.normal,
        area_mm2: t.area,
    };
    let mut bodies = Vec::new();
    let mut unchecked = Vec::new();
    // by default every solid body; a surface body only when named
    for b in world.bodies.iter().filter(|b| match &named {
        Some(n) => n.contains(&b.name),
        None => !b.body.is_surface(),
    }) {
        if b.body.is_mesh() {
            unchecked.push(TerminalsUnchecked { body: b.name.clone(), reason: "a mesh body has no exact faces".into() });
            continue;
        }
        let found = match solidcraft_kernel::terminals(&b.body, max_area) {
            Ok(found) => found,
            Err(e) => {
                unchecked.push(TerminalsUnchecked { body: b.name.clone(), reason: e.to_string() });
                continue;
            }
        };
        let rounds = match solidcraft_kernel::like_features(&b.body) {
            Ok(groups) => groups,
            Err(e) => {
                unchecked.push(TerminalsUnchecked { body: b.name.clone(), reason: e.to_string() });
                continue;
            }
        };
        let mut tips: Vec<TerminalFace> = found.iter().filter(|t| t.kind == solidcraft_kernel::TerminalKind::Tip).map(face).collect();
        let mut floors: Vec<TerminalFace> = found.iter().filter(|t| t.kind == solidcraft_kernel::TerminalKind::Floor).map(face).collect();
        for list in [&mut tips, &mut floors] {
            list.sort_by(|x, y| x.area_mm2.total_cmp(&y.area_mm2).then(x.face.cmp(&y.face)));
        }
        let (mut pins, mut sockets) = (Vec::new(), Vec::new());
        for r in rounds.into_iter().flatten() {
            if 2.0 * r.radius > max_diameter {
                continue;
            }
            let round = RoundTerminal { faces: r.faces, origin: r.origin, axis: r.axis, radius_mm: r.radius, length_mm: r.length };
            if r.inward { sockets.push(round) } else { pins.push(round) }
        }
        if !(tips.is_empty() && floors.is_empty() && pins.is_empty() && sockets.is_empty()) {
            bodies.push(BodyTerminals { body: b.name.clone(), tips, floors, pins, sockets });
        }
    }
    let reply = Terminals { bodies, max_area_mm2: max_area, max_diameter_mm: max_diameter, unchecked, param_warnings: Vec::new() };
    solidcraft_doc::json_layout::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

#[cfg(test)]
#[path = "terminals_tests.rs"]
mod tests;

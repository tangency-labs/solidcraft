//! Undercuts (`inspect.undercuts`, #39288): which areas of a body can't come free along a pull
//! direction, how large they are and which faces block them. The areas come from
//! [`solidcraft_feature_fabrication::undercut`]; this is the command layer: the body, the pull,
//! the limit on the work and the wording of the reply. Read-only: the design is not touched.

use std::num::NonZeroU64;

use serde_json::Value;
use solidcraft_feature_fabrication::undercut as fabrication;
use solidcraft_kernel::KernelError;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::undercuts::{CoarserFace, UncheckedFace, UncheckedReason, UndercutAreas, UndercutFace, Undercuts, UndercutsParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<UndercutsParams> = TypedContract::new();

const CMD: &str = "inspect.undercuts";

/// Steps a check may take where it holds up the window: in the browser, and on the desktop's
/// window thread. About half a second of a release build on a desktop, where a plate of 256 posts
/// takes 513 million steps and about 3 s; a browser is assumed to be several times slower.
const WINDOW_WORK: u64 = 100_000_000;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Find Undercuts", crate::checked!("inspect.undercuts", undercuts))
    .icon("measure")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<Undercuts>)
    .params(
        "body?: name (default: the only visible solid body); pull?: [x,y,z] (default [0,0,1]; the part is pulled both ways along it); max_steps?: whole number above 0 \
         → body, pull, areas_mm2: {side_a, side_b, straight, undercut, possible_undercut, sealed, unchecked, approximate}, \
         undercuts: [{face (as in model.faces), area_mm2, face_area_mm2, at: [x,y,z] (picks the face), blocked_by: [faces], approximate, error_estimate_mm2}], \
         possible_undercuts: [the same], sealed: [faces], unchecked: [{face, area_mm2 (null: not known), reason: unreadable | not_covered | \
         behind_unchecked | work_limit}], free_tolerance_mm, \
         coarser_faces: [{face, free_tolerance_mm}], steps, limit_reached, complete, clear. \
         Reports what no parting surface can release. A part can be free here and still lock in a mold split at a flat plane. \
         Free means free down to `free_tolerance_mm`. That is the finest promise, always 0.004, not one for the whole body: on each face in `coarser_faces` free is only \
         promised down to the size given there, so read that list too. In it are cones, balls, rings and free-form faces, \
         what lies near them, and tall walls that lean a little. One with nothing free isn't listed there. It is not a proof. Beside a sharp inner corner or a round face a wider strip of a wall can be missed. \
         A face, or a part of a curved face, counts as running along the pull only within 0.000001 radians, so with a pull slightly off, one side of an upright wall can be an undercut: \
         give `pull` with all its digits. \
         The part is free of undercuts only when `clear` is true. Look at every place in `possible_undercuts`: it may be a real undercut or the method's own error. \
         An undercut under 1% of a cone, ball, ring or free-form face is listed there too, as the areas of such a face are always approximate. \
         `approximate` areas come with `error_estimate_mm2`, an estimate and not a bound. \
         It is null when it could not be worked out, and on every cone, ball, ring and free-form face: beside the line where such a face turns over, a few percent of it can be told as free where they are stuck. \
         A curved face that would need too many flat pieces, such as a whole ball of several metres, is listed under `unchecked` as `unreadable`. \
         `max_steps` ends a long check early and lists the rest under `unchecked`. Use it from a script, where nobody can press Stop. The faces' own areas and boxes are read first and are not counted, \
         so a body of many thousand faces can take some seconds whatever the limit. \
         Then all faces are read before the first one is judged, and that counts, for a cone, ball, ring or free-form face with millions of steps: \
         a limit that ends while they are read leaves every face that isn't `sealed` unchecked. \
         In the browser, and when the check runs on the window's own thread, a long check ends early and lists the rest there too. \
         When `limit_reached` is true `unchecked` may still be empty, because the limit can also end the work on the errors: read `complete`. \
         Every face of a hollow without a way out is listed under `sealed`.",
    )];

/// The lower of the two, where both are given.
/// `held`: the check holds up the window.
fn work_limit(asked: Option<NonZeroU64>, held: bool) -> Option<u64> {
    let asked = asked.map(NonZeroU64::get);
    if held { Some(asked.map_or(WINDOW_WORK, |n| n.min(WINDOW_WORK))) } else { asked }
}

fn reason(r: fabrication::Reason) -> UncheckedReason {
    match r {
        fabrication::Reason::Unreadable => UncheckedReason::Unreadable,
        fabrication::Reason::NotCovered => UncheckedReason::NotCovered,
        fabrication::Reason::BehindUnchecked => UncheckedReason::BehindUnchecked,
        fabrication::Reason::WorkLimit => UncheckedReason::WorkLimit,
    }
}

/// The reply for what was found of the body `name`.
fn reply(name: &str, pull: [f64; 3], found: &fabrication::Undercuts) -> Undercuts {
    let mut areas = UndercutAreas {
        side_a: 0.0,
        side_b: 0.0,
        straight: 0.0,
        undercut: 0.0,
        possible_undercut: 0.0,
        sealed: 0.0,
        unchecked: 0.0,
        approximate: false,
    };
    let (mut undercuts, mut possible, mut sealed, mut unchecked) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut coarser_faces = Vec::new();
    for (face, f) in found.faces.iter().enumerate() {
        areas.side_a += f.side_a;
        areas.side_b += f.side_b;
        areas.straight += f.straight;
        areas.sealed += f.sealed;
        areas.approximate |= f.approximate;
        if f.sealed > 0.0 {
            sealed.push(face);
        }
        // Of a face without a free area it would say nothing.
        if f.side_a + f.side_b + f.straight > 0.0 && f.free_tolerance > fabrication::FREE_TOLERANCE {
            coarser_faces.push(CoarserFace { face, free_tolerance_mm: f.free_tolerance });
        }
        let mut unknown = f.unchecked;
        for (area, list, total) in [(f.undercut, &mut undercuts, &mut areas.undercut), (f.possible, &mut possible, &mut areas.possible_undercut)] {
            if !(area > 0.0) {
                continue;
            }
            // An undercut without its place or its face's area can't be told: unknown, not free.
            let (Some(at), Some(face_area_mm2)) = (f.at, f.area) else {
                unknown += area;
                continue;
            };
            *total += area;
            list.push(UndercutFace {
                face,
                area_mm2: area,
                face_area_mm2,
                at,
                blocked_by: f.blocked_by.clone(),
                approximate: f.approximate,
                error_estimate_mm2: f.error,
            });
        }
        if unknown > 0.0 || f.area.is_none() {
            areas.unchecked += unknown;
            let why = f.reason.map_or(UncheckedReason::Unreadable, reason);
            unchecked.push(UncheckedFace { face, area_mm2: f.area.map(|_| unknown), reason: why });
        }
    }
    let complete = unchecked.is_empty() && !found.limit_reached;
    let clear = complete && undercuts.is_empty() && possible.is_empty() && sealed.is_empty();
    Undercuts {
        body: name.to_string(),
        pull,
        areas_mm2: areas,
        undercuts,
        possible_undercuts: possible,
        sealed,
        unchecked,
        free_tolerance_mm: fabrication::FREE_TOLERANCE,
        coarser_faces,
        steps: found.steps,
        limit_reached: found.limit_reached,
        complete,
        clear,
    }
}

fn undercuts(s: &mut Session, p: &Value) -> Result<Value> {
    let raw = if p.is_null() { serde_json::json!({}) } else { p.clone() };
    // Told here by name: the reading of the parameters doesn't say which one it refused.
    let wrong = |key: &str, ok: fn(&Value) -> bool| raw.get(key).is_some_and(|v| !v.is_null() && !ok(v));
    if wrong("body", Value::is_string) {
        return Err(bad(CMD, "`body` must be the name of a body"));
    }
    if wrong("pull", |v| crate::params::direction3(v).is_some()) {
        return Err(bad(CMD, "`pull` must be a direction [x, y, z] of numbers"));
    }
    if wrong("max_steps", |v| v.as_u64().is_some_and(|n| n > 0)) {
        return Err(bad(CMD, "`max_steps` must be a whole number above 0"));
    }
    let params: UndercutsParams = serde_json::from_value(raw).map_err(|e| bad(CMD, e.to_string()))?;
    let pull = params.pull.map_or([0.0, 0.0, 1.0], |d| [d.0.x, d.0.y, d.0.z]);
    let Some((_, unit)) = cad_geom::vector::length_and_unit(pull) else {
        return Err(bad(CMD, "`pull` must be a direction with a length: [0, 0, 0] points nowhere"));
    };
    // The bodies as the view shows them: a moved occurrence's where it stands.
    let st = s.world_state()?;
    let body = match &params.body {
        Some(name) => st.body(name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?,
        None => {
            let mut shown = st.bodies.iter().filter(|b| s.body_visible(&b.name) && !b.body.is_mesh() && !b.is_surface());
            match (shown.next(), shown.next()) {
                (Some(only), None) => only,
                (None, _) => return Err(bad(CMD, "there is no visible solid body to check: name a `body`")),
                _ => return Err(bad(CMD, "more than one solid body is shown: name the `body` to check")),
            }
        }
    };
    let name = &body.name;
    if body.body.is_mesh() {
        return Err(bad(CMD, format!("`body` `{name}` is a mesh body; this check reads exact faces")));
    }
    if body.is_surface() {
        return Err(bad(CMD, format!("`body` `{name}` is a surface body; it has no inside")));
    }
    let held = cfg!(target_arch = "wasm32") || crate::on_window_thread();
    let found = fabrication::report_body(&body.body, pull, work_limit(params.max_steps, held)).map_err(|e| match e {
        KernelError::Stopped(_) => EngineError::Cancelled(CMD.into()),
        KernelError::Internal(m) => EngineError::Internal(CMD.into(), m),
        e => bad(CMD, format!("`body` `{name}`: {e}")),
    })?;
    serde_json::to_value(reply(name, unit, &found)).map_err(|e| bad(CMD, e.to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn steps(n: u64) -> Option<NonZeroU64> {
        NonZeroU64::new(n)
    }

    /// A report of these faces.
    fn found(faces: Vec<fabrication::FaceUndercut>, limit_reached: bool) -> fabrication::Undercuts {
        fabrication::Undercuts { faces, steps: 7, limit_reached }
    }

    fn free(area: f64) -> fabrication::FaceUndercut {
        fabrication::FaceUndercut { side_a: area, area: Some(area), free_tolerance: 0.004, ..Default::default() }
    }

    #[test]
    fn a_possible_undercut_is_never_clear() {
        let face = fabrication::FaceUndercut {
            side_a: 1.5,
            possible: 0.5,
            area: Some(2.0),
            approximate: true,
            error: Some(0.6),
            at: Some([1.0, 2.0, 3.0]),
            blocked_by: vec![0],
            ..Default::default()
        };
        let r = reply("Block", [0.0, 0.0, 1.0], &found(vec![free(4.0), face], false));
        assert_eq!((r.clear, r.complete), (false, true));
        assert!(r.undercuts.is_empty() && r.areas_mm2.approximate);
        let [only] = &r.possible_undercuts[..] else { panic!("{r:?}") };
        assert_eq!((only.face, only.area_mm2, only.face_area_mm2, only.error_estimate_mm2), (1, 0.5, 2.0, Some(0.6)));
        assert_eq!((r.areas_mm2.possible_undercut, r.areas_mm2.undercut), (0.5, 0.0));
    }

    #[test]
    fn only_faces_with_a_coarser_free_are_named() {
        let coarse = fabrication::FaceUndercut { free_tolerance: 0.2, ..free(2.0) };
        let sealed = fabrication::FaceUndercut { side_a: 0.0, sealed: 3.0, free_tolerance: 0.0, ..free(3.0) };
        // Nothing of these two is free.
        let stuck = fabrication::FaceUndercut { side_a: 0.0, undercut: 2.0, at: Some([0.0; 3]), blocked_by: vec![0], ..coarse.clone() };
        let unknown = fabrication::FaceUndercut { side_a: 0.0, unchecked: 2.0, ..coarse.clone() };
        let r = reply("Block", [0.0, 0.0, 1.0], &found(vec![free(4.0), coarse, sealed, stuck, unknown], false));
        assert_eq!(r.free_tolerance_mm, 0.004);
        assert_eq!(serde_json::to_value(&r.coarser_faces).ok(), Some(json!([{"face": 1, "free_tolerance_mm": 0.2}])));
    }

    #[test]
    fn a_face_of_unknown_area_is_listed() {
        let unknown = fabrication::FaceUndercut { reason: Some(fabrication::Reason::Unreadable), ..Default::default() };
        let r = reply("Block", [0.0, 0.0, 1.0], &found(vec![free(4.0), unknown], false));
        assert_eq!((r.clear, r.complete), (false, false));
        assert_eq!(serde_json::to_value(&r.unchecked).ok(), Some(json!([{"face": 1, "area_mm2": null, "reason": "unreadable"}])));
    }

    /// The area of an undercut without a place isn't dropped.
    #[test]
    fn an_undercut_without_a_place_is_unchecked() {
        let face = fabrication::FaceUndercut { undercut: 0.5, side_a: 1.5, area: Some(2.0), ..Default::default() };
        let r = reply("Block", [0.0, 0.0, 1.0], &found(vec![face], false));
        assert_eq!((r.clear, r.complete, r.undercuts.len()), (false, false, 0));
        assert_eq!((r.areas_mm2.undercut, r.areas_mm2.unchecked), (0.0, 0.5));
        assert_eq!(serde_json::to_value(&r.unchecked).ok(), Some(json!([{"face": 0, "area_mm2": 0.5, "reason": "unreadable"}])));
    }

    #[test]
    fn a_limit_in_the_error_pass_is_never_complete() {
        let r = reply("Block", [0.0, 0.0, 1.0], &found(vec![free(4.0)], true));
        assert_eq!((r.clear, r.complete, r.limit_reached, r.unchecked.len()), (false, false, true, 0));
    }

    /// A plate with `side` × `side` posts, each with a cap, as one body.
    fn posts(side: u32) -> Session {
        let mut s = Session::default();
        for (id, p) in [
            ("solid.box", json!({"length": 300, "width": 300, "height": 5, "body_name": "Plate"})),
            ("solid.cylinder", json!({"base": [17, 17, 4], "radius": 2, "height": 11, "body_name": "Post"})),
            ("solid.cylinder", json!({"base": [17, 17, 15], "radius": 5, "height": 3, "operation": "join", "targets": ["Post"]})),
            (
                "solid.pattern.rectangular",
                json!({"bodies": ["Post"], "dir1": [1, 0, 0], "count1": side, "spacing1": 14, "dir2": [0, 1, 0], "count2": side, "spacing2": 14}),
            ),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let names: Vec<String> = s.world_state().unwrap_or_else(|e| panic!("{e}")).bodies.iter().map(|b| b.name.clone()).collect();
        let tools: Vec<&String> = names.iter().filter(|n| *n != "Plate").collect();
        assert_eq!(tools.len(), (side * side) as usize);
        s.execute("solid.combine", &json!({"target": "Plate", "tools": tools, "operation": "join"})).unwrap_or_else(|e| panic!("{e}"));
        s
    }

    #[test]
    fn the_limit_is_on_wherever_the_window_would_wait() {
        assert_eq!(work_limit(None, false), None);
        assert_eq!(work_limit(None, true), Some(WINDOW_WORK));
        for held in [false, true] {
            assert_eq!(work_limit(steps(5), held), Some(5));
        }
        assert_eq!(work_limit(steps(WINDOW_WORK + 1), true), Some(WINDOW_WORK));
        assert_eq!(work_limit(steps(WINDOW_WORK + 1), false), Some(WINDOW_WORK + 1));

        let mut s = posts(20);
        let run = move || {
            crate::mark_window_thread();
            s.execute("inspect.undercuts", &json!({})).unwrap_or_else(|e| panic!("{e}"))
        };
        let r = match std::thread::Builder::new().stack_size(8 << 20).spawn(run).map(std::thread::JoinHandle::join) {
            Ok(Ok(r)) => r,
            other => panic!("the window thread ended: {other:?}"),
        };
        let used = r["steps"].as_u64().unwrap_or(u64::MAX);
        assert!(r["limit_reached"] == true || used <= WINDOW_WORK, "{used}");
        assert_eq!(r["complete"], json!(r["limit_reached"] == false), "{}", r["steps"]);
    }
}

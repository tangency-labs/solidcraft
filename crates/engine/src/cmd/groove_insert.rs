//! Check Groove Insert (`inspect.groove_insert`, #45010): whether a square-ended grooving insert
//! goes into a groove turned into a shaft, beside the milling check of `inspect.machinability`. The
//! groove is read off the shaft's own exact faces, so an imported part is checked as a modelled
//! one; [`solidcraft_feature_fabrication::groove_insert`] measures it. This is the command layer:
//! the pick, the axis and the reply. Nothing is added to the design.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_feature_fabrication::groove_insert::{self as check, Reach};

use super::CommandSpec;
use crate::params::{bad, vec3};
use crate::schema::groove_insert::{
    Clearance, GrooveInsert, GrooveInsertParams, GrooveMeasured, Holder, HolderResult, InsertResult, MAX_SIZE, ShaftAxis, Shoulder, WidthFit,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "inspect.groove_insert";
const CONTRACT: TypedContract<GrooveInsertParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Check Groove Insert", crate::checked!("inspect.groove_insert", groove_insert))
    .icon("measure")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<GrooveInsert>)
    .params(
        "groove: [x,y,z] (a point on the groove's floor or on one of its two shoulders); insert_width: mm (a square-ended insert's cutting width); \
         axis?: the shaft's axis: X | Y | Z | a construction axis | {edge: [x,y,z]} | {face: [x,y,z]} | {origin, dir} (default: the axis the picked face is turned about); \
         offset?: mm along the axis from the middle of the groove to the insert's (default 0); \
         holder?: {shank_width: mm along the axis, setback: mm the shank starts behind the cutting edge} (left out: its clearance is unchecked); \
         body?: name (where bodies touch at the point) \
         → body, axis: {origin, direction}, groove: {width_mm, radial_depth_mm, root_radius_mm, center, shoulders: [{faces, point, on_axis, outer_radius_mm, root_corner_mm, \
         clearance_mm (0 where the insert meets it, < 0 where it cuts into it), root_clearance_mm, conflict} ×2, in order along the axis]}, \
         insert: {width_mm, offset_mm, center, width_fit: wider | same | narrower (than the groove), clearance: clear | blocked | unchecked (where it stands), \
         travel_mm (its room to move along the floor between the shoulders), travel_clearance?: clear | blocked | unchecked (over the whole of that way: clear, it can cover the whole floor), \
         material_radius_mm?, reason?}, holder: {clearance: clear | blocked | unchecked, shank_width_mm?, setback_mm?, clearance_mm?, depth_reached_mm?, travel_clearance?, material_radius_mm?, reason?}. \
         Measured on the exact faces of a solid body, imported or modelled; grooves in a bore, sides not square to the axis and mesh bodies are refused. \
         The holder is checked against the shaft's own body. For milling, see inspect.machinability. Nothing is added to the design",
    )];

fn array(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// `p[key]` in mm where `takes` holds for it, refused with `range` otherwise.
fn length(p: &Value, key: &str, named: &str, takes: impl Fn(f64) -> bool, range: &str) -> Result<f64> {
    crate::params::num(p, key).filter(|x| takes(*x)).ok_or_else(|| bad(CMD, format!("`{named}` must be a length in mm {range}")))
}

fn groove_insert(s: &mut Session, p: &Value) -> Result<Value> {
    let size = |x: f64| x > 0.0 && x <= MAX_SIZE;
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let pick = given("groove").and_then(vec3).ok_or_else(|| bad(CMD, "`groove` must be a point [x, y, z] on the groove's floor or a shoulder"))?;
    let width = length(p, "insert_width", "insert_width", size, "above 0 and at most 10000")?;
    let offset = match given("offset") {
        Some(_) => length(p, "offset", "offset", |x| x.abs() <= MAX_SIZE, "from -10000 to 10000")?,
        None => 0.0,
    };
    let holder = given("holder")
        .map(|h| {
            Ok::<_, crate::EngineError>(Holder {
                shank_width: length(h, "shank_width", "holder.shank_width", size, "above 0 and at most 10000")?,
                setback: length(h, "setback", "holder.setback", |x| (0.0..=MAX_SIZE).contains(&x), "from 0 to 10000")?,
            })
        })
        .transpose()?;
    let only = given("body").map(|b| b.as_str().ok_or_else(|| bad(CMD, "`body` must be a body's name"))).transpose()?;
    let axis = given("axis").map(|axis| super::component::inertia_about::line(s, axis, CMD, "axis")).transpose()?;

    // The bodies where they show, as the axis is found.
    let st = s.world_state()?;
    if let Some(name) = only.filter(|n| st.body(n).is_none()) {
        return Err(bad(CMD, format!("no body `{name}`")));
    }
    let hit = super::face::face_at_state(&st, pick, only)
        .map_err(|names| bad(CMD, format!("bodies touch at `groove` ({}): name the shaft's in `body`", names.join(", "))))?
        .filter(super::face::FaceHit::near)
        .ok_or_else(|| bad(CMD, "no face of a body at `groove`"))?;
    let shaft = st.body(&hit.body).ok_or_else(|| bad(CMD, format!("no body `{}`", hit.body)))?;
    if shaft.body.is_mesh() {
        return Err(bad(CMD, format!("`{}` is a mesh body: a groove is measured on the exact faces of a solid body", hit.body)));
    }
    let insert = check::Insert { width, offset, shank: holder.map(|h| check::Shank { width: h.shank_width, behind: h.setback }) };
    let found = check::check(&shaft.body, hit.face as usize, pick, axis, &insert).map_err(|e| bad(CMD, e.to_string()))?;
    serde_json::to_value(reply(hit.body, &found, &insert)).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The reply for what `found` says of `insert` in a groove of `body`.
fn reply(body: String, found: &check::Checked, insert: &check::Insert) -> GrooveInsert {
    let on_axis = |level: f64| array(found.on_axis(level));
    let shoulders = found.sides().map(|side| Shoulder {
        faces: side.faces.to_vec(),
        point: array(side.point),
        on_axis: on_axis(side.shoulder.level),
        outer_radius_mm: side.shoulder.outer_radius,
        root_corner_mm: side.shoulder.corner,
        clearance_mm: side.room.shoulder,
        root_clearance_mm: side.room.corner,
        conflict: side.room.cuts(),
    });
    let over_floor = |reach: &Reach| cleared(reach, |r| !found.groove.above_root(r));
    let (clearance, material_radius_mm, reason) = match &found.under_insert {
        None => (Clearance::Blocked, None, None),
        Some(Reach::Radius(r)) if found.groove.above_root(*r) => (Clearance::Blocked, Some(*r), None),
        Some(Reach::Radius(_)) => (Clearance::Clear, None, None),
        Some(Reach::Unknown(why)) => (Clearance::Unchecked, None, Some(format!("what stands over the groove's floor could not be measured: {why}"))),
    };
    GrooveInsert {
        body,
        axis: ShaftAxis { origin: array(found.origin), direction: array(found.axis) },
        groove: GrooveMeasured {
            width_mm: found.groove.width(),
            radial_depth_mm: found.groove.depth(),
            root_radius_mm: found.groove.root_radius,
            center: on_axis(found.groove.middle()),
            shoulders,
        },
        insert: InsertResult {
            width_mm: insert.width,
            offset_mm: insert.offset,
            center: on_axis(found.groove.middle() + insert.offset),
            width_fit: match found.insert.width {
                check::WidthFit::Wider => WidthFit::Wider,
                check::WidthFit::Same => WidthFit::Same,
                check::WidthFit::Narrower => WidthFit::Narrower,
            },
            clearance,
            travel_mm: found.insert.travel,
            travel_clearance: found.way.as_ref().map(over_floor),
            material_radius_mm,
            reason,
        },
        holder: holder_reply(found, insert),
    }
}

/// Whether material that reaches as far as `reach` leaves a tool its way, as `clears` says of a
/// radius.
fn cleared(reach: &Reach, clears: impl Fn(f64) -> bool) -> Clearance {
    match reach {
        Reach::Radius(radius) if clears(*radius) => Clearance::Clear,
        Reach::Radius(_) => Clearance::Blocked,
        Reach::Unknown(_) => Clearance::Unchecked,
    }
}

fn holder_reply(found: &check::Checked, insert: &check::Insert) -> HolderResult {
    let unchecked = |reason: String| HolderResult {
        clearance: Clearance::Unchecked,
        shank_width_mm: insert.shank.map(|s| s.width),
        setback_mm: insert.shank.map(|s| s.behind),
        clearance_mm: None,
        depth_reached_mm: None,
        travel_clearance: None,
        material_radius_mm: None,
        reason: Some(reason),
    };
    let (Some(shank), Some(given)) = (&found.shank, &insert.shank) else { return unchecked("no holder given".into()) };
    let over_way = |reach: &Reach| cleared(reach, |r| found.groove.shank(r, given.behind).room >= 0.0);
    match (&shank.reach, shank.fit) {
        (Reach::Radius(radius), Some(fit)) => HolderResult {
            clearance: if fit.room < 0.0 { Clearance::Blocked } else { Clearance::Clear },
            clearance_mm: Some(fit.room),
            depth_reached_mm: Some(fit.depth),
            travel_clearance: shank.way.as_ref().map(over_way),
            material_radius_mm: Some(*radius),
            reason: None,
            ..unchecked(String::new())
        },
        (Reach::Unknown(why), _) => unchecked(format!("the material under the shank could not be measured: {why}")),
        (Reach::Radius(_), None) => unchecked("the material under the shank could not be measured".into()),
    }
}

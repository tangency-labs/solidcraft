//! Manufacture: the tool library, setups and their milling and drilling operations, the
//! toolpaths worked out from them, and G-code programs. Operations cut where a sketch's
//! profiles are; toolpaths are never stored, so they follow the design.

use cad_geom::det::DetMath;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_cam::{
    self as cam, ContourParams, Cut, DrillParams, Feeds, Heights, PocketParams, Post, Side, Tool, ToolKind, Toolpath, VCarveParams,
};
use solidcraft_doc::Expr;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::manufacture::{Anchor, BoxOf, CamGeometry, CamOperation, CamOperationKind, FaceRef, InlayMode, Setup, SetupOrigin, StockDef};
use solidcraft_doc::sketch::{LinkGeom, LinkKind};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use crate::params::{bad, bool_, expr, num, req_expr, str_, vec3};
use crate::schema::manufacture::{
    CamEngagementDrivenParams, CamEngagementDrivenResult, CamEngagementParams, CamEngagementResult, MoveEngagementReply, OpCopyParams, OpCopyResult,
    OpSetEnabledParams, OpSetEnabledResult, OperationEngagementReply, VCarveResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session, toollib};

const MAX_TOOLS: usize = toollib::MAX_TOOLS;
const MAX_SETUPS: usize = 100;
const MAX_OPERATIONS: usize = 1000;
const MAX_NAME: usize = 128;
/// Chord error allowed where spline profiles are followed (mm).
const TOLERANCE: f64 = 0.01;
/// Most toolpath points `cam.toolpath` returns for one operation.
const MAX_POINTS: usize = 500_000;
const OP_SET_ENABLED_CONTRACT: TypedContract<OpSetEnabledParams> = TypedContract::new();
const OP_COPY_CONTRACT: TypedContract<OpCopyParams> = TypedContract::new();

/// Parameter documentation of an operation: its own inputs, then what every operation takes, and
/// what the command returns. A command whose reply differs from the usual one gives it as a
/// second argument.
macro_rules! op_doc {
    ($own:literal) => {
        op_doc!($own, "operation: id, name, and its toolpath's cut_length, rapid_length, cut_minutes")
    };
    ($own:literal, $reply:literal) => {
        concat!(
            $own,
            "; library?: the machine's tool library file (default: this machine's); sketch: id or name, with profiles?: as solid.extrude (default all) — or faces: [{body?, point: [x, y, z]}], planar faces square to Z (a pocket's floor, a part's top; their holes are islands, or what a drill drills); tool: number, from this design or the machine's library (the design then keeps a copy); spindle_rpm?, feed?: mm/min, plunge_feed?: mm/min \
             (defaults: the tool's own; plunge_feed else feed/3); bottom?, top?: exprs in the setup's Z (a sketch gives the top and needs `bottom`; faces give both from the face and its body); \
             retract?: expr (default top + 2 mm); clearance?: expr (default 10 mm above the top and the body); stepdown?: expr (default: the tool's own, else half its diameter); coolant?: bool; \
             setup?: id or name (default: the only setup); name? → ",
            $reply
        )
    };
}

const SETUP_DOC: &str = "name?; axis?: +x|-x|+y|-y|+z|-z or [x, y, z], the direction the tool comes from: the setup's +Z (default +z); \
     stock?: {side?, top?, bottom?}: lengths added to the box around the bodies, seen along the axis (default 0); origin?: the work origin: \
     [x, y, z] in the world, or {of?: stock|part, x?, y?, z?: min|center|max} on the stock's or the part's box in the setup's axes (default of \
     the object: the stock's top at its lowest X and Y; default without `origin`: the world origin); post?: rs274|grbl|lnc|lnc_atc (default \
     rs274) → setup: id, name";

const VCARVE_CONTRACT: TypedContract<crate::schema::manufacture::VCarveParams> = TypedContract::new();

/// The parameters `cam.engagement` takes (see `schema::manufacture`).
const ENGAGEMENT_CONTRACT: TypedContract<CamEngagementParams> = TypedContract::new();

/// The parameters `cam.op.engagement_driven` takes (see `schema::manufacture`).
const ENGAGEMENT_DRIVEN_CONTRACT: TypedContract<CamEngagementDrivenParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("cam.tool.define", "Define Tool", tool_define).icon("cam_tool")
        .params(
            "number: 1–9999; kind: flat|ball|drill|v; diameter: expr; flute_length?: expr (default 3 × diameter; a V bit derives the longest flute its cone allows); included_angle?: degrees (a V bit; default 90); tip_diameter?: mm (a V bit's flat tip; default 0); description?; flutes?: 1–100 \
             (default 2); spindle_rpm?, feed?, plunge_feed?: mm/min, stepdown?, stepover?: mm — the cutting data operations with this tool start \
             from (null clears one); chip_load?: mm per tooth, instead of feed: feed = spindle_rpm × flutes × chip_load (listings report it) — adds the tool to this design or replaces its tool of that number (cam.library.define: the machine's library)",
        ),
    CommandSpec::new("cam.tool.update", "Update Design Tools", tool_update).icon("cam_tool")
        .params("number?: one tool (default: every tool) — replaces this design's copy with the machine library's tool of that number where they differ; library? → updated: tool numbers"),
    CommandSpec::new("cam.library.list", "Tool Library", library_list)
        .at("MANUFACTURE", "SETUP")
        .icon("cam_tool")
        .noundo()
        .params("library?: file (default: the machine's library) → path, tools (each with design: absent|same|differs, this design's copy against it), only_in_design"),
    CommandSpec::new("cam.library.define", "Define Library Tool", library_define).icon("cam_tool")
        .noundo()
        .params("as cam.tool.define, into the machine's library: tools every design on this machine can use; library?: file"),
    CommandSpec::new("cam.library.remove", "Remove Library Tool", library_remove).noundo().params("number; library? (designs keep their copies)").icon("delete"),
    CommandSpec::new("cam.library.add", "Add To Library", library_add).noundo().params("number: a tool of this design to put in the machine's library — or all: true; library?").icon("library"),
    CommandSpec::new("cam.library.export", "Export Library", library_export).noundo().params("path: a file to write the machine's library to; library?").icon("export"),
    CommandSpec::new("cam.library.import", "Import Library", library_import).icon("import")
        .noundo()
        .params("path: a tool library file; replace?: bool (default false: tools whose number is taken are skipped); library? → added, replaced, skipped"),
    CommandSpec::new("cam.tool.export", "Export Tools", tool_export).noundo().params("path: a JSON file to write the tool library to").icon("export"),
    CommandSpec::new("cam.tool.import", "Import Tools", tool_import).icon("import")
        .params("path: a tool library written by cam.tool.export; replace?: bool (default false: tools whose number is taken are skipped) → added, replaced, skipped: tool numbers"),
    CommandSpec::new("cam.tool.remove", "Remove Tool", tool_remove).params("number (refused while an operation uses it)").icon("delete"),
    CommandSpec::new("cam.setup.create", "New Setup", setup_create)
        .at("MANUFACTURE", "SETUP")
        .icon("cam_setup")
        .params(SETUP_DOC),
    CommandSpec::new("cam.setup.edit", "Edit Setup", setup_edit).params("setup: id or name; then any of name, axis, origin, stock, post as in cam.setup.create (stock offsets left out stay as they are)").icon("edit"),
    CommandSpec::new("cam.setup.remove", "Remove Setup", setup_remove).params("setup: id or name").icon("delete"),
    CommandSpec::new("cam.op.face", "Face", op_face).at("MANUFACTURE", "MILLING").icon("cam_face").params(op_doc!("stepover?: expr (default: the tool's own, else half its diameter; at most the diameter); faces the box around the profiles or faces — or, without them, boundary?: stock|part (default stock), from the stock's top down to the part's; limit?: over|inside the boundary (default over); margin?: expr, how far over or inside (default: over by the tool's radius, inside by 0)")),
    CommandSpec::new("cam.op.contour", "2D Contour", op_contour).at("MANUFACTURE", "MILLING").icon("cam_contour").params(op_doc!("side?: outside|inside|on (default outside: the profiles are the part); climb?: bool (default true); stock_to_leave?: expr; ramp_angle?: angle expr (default 3 deg; 0 plunges straight down)")),
    CommandSpec::new("cam.op.pocket", "2D Pocket", op_pocket).at("MANUFACTURE", "MILLING").icon("cam_pocket").params(op_doc!("stepover?: expr (default: the tool's own, else 40% of its diameter; at most the diameter); climb?: bool (default true); stock_to_leave?: expr; ramp_angle?: angle expr (default 3 deg; 0 plunges straight down); inner profiles are islands")),
    CommandSpec::new("cam.op.engagement_driven", "Engagement-Driven", crate::checked!("cam.op.engagement_driven", op_engagement_driven))
        .at("MANUFACTURE", "MILLING")
        .icon("cam_clearing")
        .contract(&ENGAGEMENT_DRIVEN_CONTRACT)
        .output(output_schema_for::<CamEngagementDrivenResult>)
        .params(op_doc!(
            "max_arc?: angle expr, the engaged arc above which a step is refused (default 90 deg; above 0 and at most 360 deg); min_cut?: expr, the shortest cut worth taking (default: a tenth of the tool's diameter); wall_allowance?, floor_allowance?: expr (default 0); tolerance?: expr, the chord error on curved boundaries (default 0.01 mm; above 0 and at most 1 mm); climb?: bool (default true); max_steps?: number, the most passes generated (default 5000; 1 to 20000); max_feed?: expr, the most any move runs at (default: the operation's cutting feed); ramp_angle?: angle expr (default 3 deg; 0 plunges straight down); inner profiles are islands; creating checks the parameters, the tool and that the tool fits, and stores the operation without working out its path, so it is quick; the path is worked out by cam.list and cam.toolpath, which measure each step against the material still there and take tens of seconds on a part-sized pocket; whether the limit can be held is reported there, not here",
            "operation: id and name only — no path is worked out here; its cut stats and rest come from cam.list and cam.toolpath, which run off the window thread"
        )),
    CommandSpec::new("cam.op.drill", "Drill", op_drill).at("MANUFACTURE", "DRILLING").icon("cam_drill").params(op_doc!("peck?: expr (depth per peck; default one pass); dwell?: seconds at the bottom; drills at the centre of each profile at the plunge feed")),
    CommandSpec::new("cam.op.vcarve", "V-Carve", crate::checked!("cam.op.vcarve", op_vcarve))
        .at("MANUFACTURE", "MILLING")
        .icon("cam_vcarve")
        .contract(&VCARVE_CONTRACT)
        .output(output_schema_for::<VCarveResult>)
        .params(op_doc!("depth_limit: expr (required; the flat floor depth, at most the flute length); step?: expr (default 0.2 mm; the distance between the V rings — stepdown is not used by the V rings) — the rings step in until they run out, so the middle of a wide stroke is cleared flat at the depth limit, while a sharp corner stays shallow: a V bit that reached the limit inside an apex would cut outside the stroke")),
    CommandSpec::new("cam.op.edit", "Edit Operation", op_edit).icon("edit").params(
        "op: id or name; setup?: id or name; then any input of the operation's own command to change it (name, tool, spindle_rpm, feed, \
         plunge_feed, coolant, stepdown, sketch with profiles?, faces, boundary, limit, margin, stepover, side, climb, stock_to_leave, ramp_angle, peck, dwell, depth_limit, step, \
         max_arc, min_cut, wall_allowance, floor_allowance, tolerance, max_steps, max_feed); a height \
         (top, bottom, retract, clearance) or peck given as null goes back to automatic → the operation's toolpath lengths and time, except an engagement-driven one, which replies id, name and setup only (its path and rest come from cam.list and cam.toolpath)",
    ),
    CommandSpec::new("cam.op.move", "Move Operation", op_move).icon("move")
        .params("op: id or name; to: position in the setup's order (0 is cut first) — or by: places later (negative: earlier); setup?: id or name → order: the setup's operation names"),
    CommandSpec::new("cam.op.remove", "Remove Operation", op_remove).params("op: id or name; setup?: id or name").icon("delete"),
    CommandSpec::new("cam.op.copy", "Copy Operation", crate::checked!("cam.op.copy", op_copy))
        .icon("copy")
        .contract(&OP_COPY_CONTRACT)
        .output(output_schema_for::<OpCopyResult>)
        .params("op: id or name; name?: the copy's name (default: `<name> copy`); setup?: id or name → operation: the copy's id, name and setup, with its toolpath's cut_length, rapid_length, cut_minutes, lowest_z and moves"),
    CommandSpec::new("cam.op.set_enabled", "Enable or Disable Operation", crate::checked!("cam.op.set_enabled", op_set_enabled))
        .doc_only()
        .icon("edit")
        .contract(&OP_SET_ENABLED_CONTRACT)
        .output(output_schema_for::<OpSetEnabledResult>)
        .params("op: id or name; enabled: bool; setup?: id or name → operation, name, enabled"),
    CommandSpec::new("cam.list", "Manufacture", list)
        .at("MANUFACTURE", "ACTIONS")
        .icon("list")
        .noundo()
        .params("→ tools and setups with their operations; each operation with its toolpath's lengths and time, or the error that stops it; heights: {clearance, retract, top, bottom} in work coordinates; warnings: [line, …], one line per warning (a v-carve's, or each level an engagement-driven clearing left material at), and rest_area: the engagement-driven clearing's uncut area in mm²"),
    CommandSpec::new("cam.toolpath", "Show Toolpaths", toolpath).at("MANUFACTURE", "ACTIONS").icon("cam_toolpath").noundo().params(
        "setup?: id or name; op?: id or name (default every enabled operation); points?: bool (default true) → operations: [{id, name, cut_length, \
         rapid_length, cut_minutes, lowest_z, heights: {clearance, retract, top, bottom} in work coordinates, disabled?: true when a disabled operation is named, warnings: [line, …] (a v-carve's, or each level an engagement-driven clearing left material at), rest_area: the engagement-driven clearing's uncut area in mm², points: [[x, y, z, cutting]] in world coordinates}]",
    ),
    CommandSpec::new("cam.engagement", "Engagement Check", crate::checked!("cam.engagement", engagement_check))
        .at("MANUFACTURE", "ACTIONS")
        .icon("measure")
        .noundo()
        .contract(&ENGAGEMENT_CONTRACT)
        .output(output_schema_for::<CamEngagementResult>)
        .params(
            "op?: id or name (default: every operation of the setup); setup?: id or name (default: the only setup); \
             limit?: angle, the engaged arc above which a move is reported (default 90 deg); step?: length between samples \
             along a move (default: half the tool's radius); samples?: 1 to 200000 (default 20000); moves?: bool, also list \
             every cutting move (default true) → per operation its largest engaged arc, the radial depth that reads as, its \
             chip thickness and how many moves are over the limit, and each move's own; checked: engagement-checked",
        ),
    CommandSpec::new("cam.simulate", "Simulate", simulate).at("MANUFACTURE", "ACTIONS").icon("play").noundo().params(
        "setup?: id or name; stock?: {min: [x, y, z], max: [x, y, z]} in the setup's work coordinates (default: the setup's stock); cell?: column \
         width in mm (default: the stock's longer side / 300) → per enabled operation removed_volume, rapid_collisions, max_engagement and warnings; and \
         against the bodies: max_gouge, gouge_area (cut into the part), max_leftover, leftover_volume (left on it); field?: bool, also the cut stock as columns {frame, origin, cell, nx, ny, floor, z: [nx × ny heights], \
         deviation: [per column: below 0 cut into the part, above 0 left on it]} in work coordinates, with the frame that places them. Top-down: undercuts are not seen",
    ),
    CommandSpec::new("cam.post", "Post Process", post).at("MANUFACTURE", "ACTIONS").icon("cam_post").noundo().params(
        "setup?: id or name; op?: id or name, to write that enabled operation alone (default: every enabled operation, in order); post?: rs274|grbl|lnc|lnc_atc or a post definition object (default: the setup's); path?: file to write → lines, extension, \
         cut_minutes, and gcode (the program text) when no path is given",
    ),
];

fn cam_error(e: cam::CamError) -> EngineError {
    EngineError::Other(e.to_string())
}

/// A length as an expression, to the nanometre (so 6 × 0.4 reads `2.4 mm`).
fn mm(v: f64) -> String {
    format!("{} mm", (v * 1e6).round() / 1e6)
}

fn length(s: &Session, cmd: &str, key: &str, e: &str) -> Result<f64> {
    s.doc.eval(e, Kind::Length).map_err(|e| bad(cmd, format!("{key}: {e}")))
}

fn name_param(p: &Value, cmd: &str) -> Result<Option<String>> {
    match str_(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.len() <= MAX_NAME && !n.chars().any(char::is_control) => Ok(Some(n.to_string())),
        Some(_) => Err(bad(cmd, "`name` is too long or has control characters")),
        None => Ok(None),
    }
}

/// A key that names something by id or by name.
fn key(p: &Value, k: &str) -> Option<String> {
    match p.get(k)? {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

fn setup_index(s: &Session, p: &Value, cmd: &str) -> Result<usize> {
    let setups = &s.doc.manufacture.setups;
    match key(p, "setup") {
        Some(k) => setups
            .iter()
            .position(|x| x.id.to_string() == k)
            .or_else(|| setups.iter().position(|x| x.name.eq_ignore_ascii_case(&k)))
            .ok_or_else(|| bad(cmd, format!("no setup `{k}`"))),
        None if setups.len() == 1 => Ok(0),
        None if setups.is_empty() => Err(bad(cmd, "there is no setup yet (cam.setup.create first)")),
        None => Err(bad(cmd, "`setup` is required: the design has several setups")),
    }
}

fn setup<'a>(s: &'a Session, p: &Value, cmd: &str) -> Result<&'a Setup> {
    let i = setup_index(s, p, cmd)?;
    s.doc.manufacture.setups.get(i).ok_or_else(|| bad(cmd, "no such setup"))
}

fn next_id(s: &mut Session) -> u64 {
    let d = s.doc_mut();
    let id = d.next_id.max(1);
    d.next_id = id + 1;
    id
}

/// A tool from a command's inputs. Number, kind and diameter are always given; the rest, left
/// out, keeps what the tool `was`. Cutting data: a number sets it, null clears it.
fn tool_param(s: &Session, p: &Value, cmd: &str, was: Option<&Tool>) -> Result<Tool> {
    let number =
        p.get("number").and_then(Value::as_u64).filter(|n| (1..=9999).contains(n)).ok_or_else(|| bad(cmd, "`number` must be 1 to 9999"))? as u32;
    let kind = match str_(p, "kind").map(|k| k.trim().to_ascii_lowercase()).as_deref() {
        Some("flat" | "flat_endmill" | "endmill") => ToolKind::FlatEndmill,
        Some("ball" | "ball_endmill") => ToolKind::BallEndmill,
        Some("drill") => ToolKind::Drill,
        Some("v" | "v_bit" | "vbit") => ToolKind::VBit,
        _ => return Err(bad(cmd, "`kind` must be flat, ball, drill or v")),
    };
    let diameter = length(s, cmd, "diameter", &req_expr(cmd, p, "diameter")?)?;
    // A V bit's included angle and tip diameter; only a V bit has them.
    let included_angle = match kind {
        ToolKind::VBit => match p.get("included_angle") {
            None | Some(Value::Null) => Some(was.and_then(|t| t.included_angle).unwrap_or(90.0)),
            Some(_) => Some(
                num(p, "included_angle")
                    .filter(|v| *v > 1.0 && *v < 179.0)
                    .ok_or_else(|| bad(cmd, "`included_angle` must be between 1 and 179 degrees"))?,
            ),
        },
        _ => {
            if p.get("included_angle").is_some_and(|v| !v.is_null()) {
                return Err(bad(cmd, "only a V bit has an `included_angle`"));
            }
            None
        }
    };
    let tip_diameter = match kind {
        ToolKind::VBit => match p.get("tip_diameter") {
            None | Some(Value::Null) => Some(was.and_then(|t| t.tip_diameter).unwrap_or(0.0)),
            Some(_) => Some(
                num(p, "tip_diameter")
                    .filter(|v| *v >= 0.0 && *v < diameter)
                    .ok_or_else(|| bad(cmd, "`tip_diameter` must be 0 or more and below the diameter"))?,
            ),
        },
        _ => {
            if p.get("tip_diameter").is_some_and(|v| !v.is_null()) {
                return Err(bad(cmd, "only a V bit has a `tip_diameter`"));
            }
            None
        }
    };
    // What is not named stays as the tool had it; a new V bit derives the longest flute its cone
    // allows (diameter − tip) / (2 · tan(half angle)).
    let flute_length = match expr(p, "flute_length") {
        Some(e) => length(s, cmd, "flute_length", &e)?,
        None => was.map_or_else(
            || {
                if kind == ToolKind::VBit {
                    let tip = tip_diameter.unwrap_or(0.0);
                    (diameter - tip) / (2.0 * (included_angle.unwrap_or(90.0) * 0.5).to_radians().det_tan())
                } else {
                    diameter * 3.0
                }
            },
            |t| t.flute_length,
        ),
    };
    let description: String = match p.get("description") {
        None => was.map(|t| t.description.clone()).unwrap_or_default(),
        Some(_) => str_(p, "description").unwrap_or("").chars().filter(|c| !c.is_control()).take(MAX_NAME).collect(),
    };
    let data = |k: &str, was: Option<f64>| match p.get(k) {
        None => Ok(was),
        Some(Value::Null) => Ok(None),
        Some(_) => num(p, k).filter(|v| *v > 0.0 && *v <= 1.0e6).map(Some).ok_or_else(|| bad(cmd, format!("`{k}` must be above 0"))),
    };
    let flutes = match p.get("flutes") {
        None => was.map_or(2, |t| t.flutes),
        Some(v) => v.as_u64().filter(|n| (1..=100).contains(n)).ok_or_else(|| bad(cmd, "`flutes` must be 1 to 100"))? as u32,
    };
    let spindle_rpm = data("spindle_rpm", was.and_then(|t| t.spindle_rpm))?;
    let mut feed = data("feed", was.and_then(|t| t.feed))?;
    // Chip load (feed per tooth) ties the feed to the speed and the flutes: feed = speed × flutes × chip load.
    if p.get("chip_load").is_some_and(|v| !v.is_null()) {
        let chip = num(p, "chip_load").filter(|c| *c > 0.0 && *c <= 100.0).ok_or_else(|| bad(cmd, "`chip_load` must be above 0 (mm per tooth)"))?;
        let rpm = spindle_rpm.ok_or_else(|| bad(cmd, "`chip_load` needs a `spindle_rpm` to work the feed out from"))?;
        let from_chip = (rpm * f64::from(flutes) * chip * 1e6).round() / 1e6;
        match p.get("feed").filter(|v| !v.is_null()).and(feed) {
            Some(given) if (given - from_chip).abs() > from_chip * 0.005 => {
                return Err(bad(
                    cmd,
                    format!("`feed` {given} and `chip_load` {chip} disagree: at {rpm} rev/min with {flutes} flutes the chip load gives {from_chip}"),
                ));
            }
            Some(_) => {}
            None => feed = Some(from_chip),
        }
    }
    let tool = Tool {
        number,
        kind,
        diameter,
        flute_length,
        description,
        flutes,
        spindle_rpm,
        feed,
        plunge_feed: data("plunge_feed", was.and_then(|t| t.plunge_feed))?,
        stepdown: data("stepdown", was.and_then(|t| t.stepdown))?,
        stepover: data("stepover", was.and_then(|t| t.stepover))?,
        included_angle,
        tip_diameter,
    };
    tool.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(tool)
}

/// A tool for a listing: itself, and its chip load (mm per tooth) when its speed and feed say what it is.
fn tool_json(tool: &Tool) -> Value {
    let mut v = json!(tool);
    if let (Some(rpm), Some(feed)) = (tool.spindle_rpm, tool.feed) {
        v["chip_load"] = json!(feed / (rpm * f64::from(tool.flutes)));
    }
    v
}

fn tool_define(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.tool.define";
    let number = p.get("number").and_then(Value::as_u64).unwrap_or(0);
    let was = s.doc.manufacture.tools.iter().find(|t| u64::from(t.number) == number).cloned();
    let tool = tool_param(s, p, cmd, was.as_ref())?;
    if was.is_none() && s.doc.manufacture.tools.len() >= MAX_TOOLS {
        return Err(bad(cmd, "the tool library is full"));
    }
    let tools = &mut s.doc_mut().manufacture.tools;
    tools.retain(|t| t.number != tool.number);
    tools.push(tool.clone());
    tools.sort_by_key(|t| t.number);
    Ok(json!({ "tool": tool_json(&tool) }))
}

/// The machine's library file a command works on: `library`, else the default.
fn library_path(p: &Value, cmd: &str) -> Result<std::path::PathBuf> {
    match str_(p, "library").filter(|d| !d.trim().is_empty() && d.len() < 4096) {
        Some(d) => Ok(d.into()),
        None => toollib::default_path().ok_or_else(|| bad(cmd, "no place for a tool library on this system (give `library`)")),
    }
}

/// The machine library's tool `number`, if the library can be read and has it.
fn library_tool(p: &Value, number: u64) -> Option<Tool> {
    let path = library_path(p, "").ok()?;
    toollib::load(&path).ok()?.into_iter().find(|t| u64::from(t.number) == number)
}

fn library_list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.library.list";
    let path = library_path(p, cmd)?;
    let tools: Vec<Value> = toollib::load(&path)?
        .iter()
        .map(|tool| {
            let mut v = tool_json(tool);
            // How this design's copy of the tool stands: none, the same, or changed since.
            v["design"] = json!(match s.doc.manufacture.tool(tool.number) {
                None => "absent",
                Some(copy) if copy == tool => "same",
                Some(_) => "differs",
            });
            v
        })
        .collect();
    let numbers: Vec<u32> = tools.iter().filter_map(|t| t["number"].as_u64()).map(|n| n as u32).collect();
    let only_in_design: Vec<Value> = s.doc.manufacture.tools.iter().filter(|t| !numbers.contains(&t.number)).map(tool_json).collect();
    Ok(json!({"path": path, "tools": tools, "only_in_design": only_in_design}))
}

fn library_define(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.library.define";
    let path = library_path(p, cmd)?;
    let mut tools = toollib::load(&path)?;
    let number = p.get("number").and_then(Value::as_u64).unwrap_or(0);
    let was = tools.iter().find(|t| u64::from(t.number) == number).cloned();
    let tool = tool_param(s, p, cmd, was.as_ref())?;
    if was.is_none() && tools.len() >= toollib::MAX_TOOLS {
        return Err(bad(cmd, "the tool library is full"));
    }
    tools.retain(|t| t.number != tool.number);
    tools.push(tool.clone());
    tools.sort_by_key(|t| t.number);
    toollib::save(&path, &tools)?;
    Ok(json!({ "tool": tool_json(&tool), "path": path }))
}

fn library_remove(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.library.remove";
    let path = library_path(p, cmd)?;
    let number = p.get("number").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`number` is required"))?;
    let mut tools = toollib::load(&path)?;
    if !tools.iter().any(|t| u64::from(t.number) == number) {
        return Err(bad(cmd, format!("no tool {number} in the library")));
    }
    tools.retain(|t| u64::from(t.number) != number);
    toollib::save(&path, &tools)?;
    Ok(json!({ "removed": number }))
}

/// Puts a design's tool into the machine library (`number`), or every tool of the design (`all: true`).
fn library_add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.library.add";
    let path = library_path(p, cmd)?;
    let number = p.get("number").and_then(Value::as_u64);
    if number.is_none() && !bool_(p, "all").unwrap_or(false) {
        return Err(bad(cmd, "give `number`, or `all`: true"));
    }
    let chosen: Vec<Tool> = s.doc.manufacture.tools.iter().filter(|t| number.is_none_or(|n| u64::from(t.number) == n)).cloned().collect();
    if chosen.is_empty() {
        return Err(bad(cmd, "the design has no such tool"));
    }
    let mut tools = toollib::load(&path)?;
    tools.retain(|t| !chosen.iter().any(|c| c.number == t.number));
    tools.extend(chosen.iter().cloned());
    if tools.len() > toollib::MAX_TOOLS {
        return Err(bad(cmd, "the tool library would be too large"));
    }
    tools.sort_by_key(|t| t.number);
    toollib::save(&path, &tools)?;
    Ok(json!({ "added": chosen.iter().map(|t| t.number).collect::<Vec<_>>() }))
}

/// Brings this design's copies of library tools up to date: `number`, or every copy that differs.
fn tool_update(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.tool.update";
    let path = library_path(p, cmd)?;
    let library = toollib::load(&path)?;
    let number = p.get("number").and_then(Value::as_u64);
    let mut updated = Vec::new();
    let mut tools = s.doc.manufacture.tools.clone();
    for copy in tools.iter_mut().filter(|t| number.is_none_or(|n| u64::from(t.number) == n)) {
        if let Some(tool) = library.iter().find(|t| t.number == copy.number).filter(|t| *t != copy) {
            *copy = tool.clone();
            updated.push(tool.number);
        }
    }
    if let Some(n) = number.filter(|n| !tools.iter().any(|t| u64::from(t.number) == *n)) {
        return Err(bad(cmd, format!("the design has no tool {n}")));
    }
    if !updated.is_empty() {
        s.doc_mut().manufacture.tools = tools;
    }
    Ok(json!({ "updated": updated }))
}

/// Reads a library file a command was pointed at.
fn read_library(path: &str, cmd: &str) -> Result<Vec<Tool>> {
    let bytes = solidcraft_io::vfs::read(path, 16 << 20).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    toollib::parse(&bytes).map_err(|e| bad(cmd, format!("{path}: {e}")))
}

/// `incoming` merged into `library`: tools whose number is taken replace it or are skipped. → added, replaced, skipped.
fn merge_tools(library: &mut Vec<Tool>, incoming: Vec<Tool>, replace: bool, cmd: &str) -> Result<Value> {
    let (mut added, mut replaced, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for tool in incoming {
        match library.iter_mut().find(|t| t.number == tool.number) {
            Some(_) if !replace => skipped.push(tool.number),
            Some(slot) => {
                replaced.push(tool.number);
                *slot = tool;
            }
            None => {
                added.push(tool.number);
                library.push(tool);
            }
        }
    }
    if library.len() > MAX_TOOLS {
        return Err(bad(cmd, "the tool library would be too large"));
    }
    library.sort_by_key(|t| t.number);
    Ok(json!({"added": added, "replaced": replaced, "skipped": skipped}))
}

fn tool_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.tool.export";
    let path = str_(p, "path").ok_or_else(|| bad(cmd, "`path` is required"))?;
    let tools = &s.doc.manufacture.tools;
    solidcraft_io::vfs::write(path, toollib::text(tools)?.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    Ok(json!({"path": path, "tools": tools.len()}))
}

fn tool_import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.tool.import";
    let path = str_(p, "path").ok_or_else(|| bad(cmd, "`path` is required"))?;
    let incoming = read_library(path, cmd)?;
    let mut library = s.doc.manufacture.tools.clone();
    let out = merge_tools(&mut library, incoming, bool_(p, "replace").unwrap_or(false), cmd)?;
    s.doc_mut().manufacture.tools = library;
    Ok(out)
}

fn library_export(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.library.export";
    let path = str_(p, "path").ok_or_else(|| bad(cmd, "`path` is required"))?;
    let tools = toollib::load(&library_path(p, cmd)?)?;
    solidcraft_io::vfs::write(path, toollib::text(&tools)?.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    Ok(json!({"path": path, "tools": tools.len()}))
}

fn library_import(_: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.library.import";
    let path = str_(p, "path").ok_or_else(|| bad(cmd, "`path` is required"))?;
    let incoming = read_library(path, cmd)?;
    let file = library_path(p, cmd)?;
    let mut library = toollib::load(&file)?;
    let out = merge_tools(&mut library, incoming, bool_(p, "replace").unwrap_or(false), cmd)?;
    toollib::save(&file, &library)?;
    Ok(out)
}

fn tool_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.tool.remove";
    let number = p.get("number").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`number` is required"))?;
    let m = &s.doc.manufacture;
    if !m.tools.iter().any(|t| u64::from(t.number) == number) {
        return Err(bad(cmd, format!("no tool {number}")));
    }
    if let Some(op) = m.setups.iter().flat_map(|x| &x.operations).find(|o| u64::from(o.tool) == number) {
        return Err(bad(cmd, format!("tool {number} is used by operation `{}`", op.name)));
    }
    s.doc_mut().manufacture.tools.retain(|t| u64::from(t.number) != number);
    Ok(json!({ "removed": number }))
}

fn setup_create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.setup.create";
    let setups = &s.doc.manufacture.setups;
    if setups.len() >= MAX_SETUPS {
        return Err(bad(cmd, "too many setups"));
    }
    let name = match name_param(p, cmd)? {
        Some(n) if setups.iter().any(|x| x.name.eq_ignore_ascii_case(&n)) => return Err(bad(cmd, format!("there is already a setup `{n}`"))),
        Some(n) => n,
        None => (setups.len() + 1..).map(|k| format!("Setup{k}")).find(|n| !setups.iter().any(|x| x.name == *n)).unwrap_or_default(),
    };
    let origin = match p.get("origin") {
        Some(v) => origin_param(v, cmd)?,
        None => SetupOrigin::Point { at: Vec3::ZERO },
    };
    let axis = match p.get("axis") {
        Some(v) => axis_param(v, cmd)?,
        None => Vec3::new(0.0, 0.0, 1.0),
    };
    let stock = match p.get("stock") {
        Some(v) => stock_param(s, v, &StockDef::default(), cmd)?,
        None => StockDef::default(),
    };
    let post = str_(p, "post").unwrap_or("rs274");
    let post = Post::builtin(post).ok_or_else(|| bad(cmd, format!("unknown post `{post}` (known: {})", Post::BUILTIN.join(", "))))?.name;
    let mut setup = Setup { id: 0, name: name.clone(), axis, origin, stock, post, operations: Vec::new() };
    resolve(s, &setup).map_err(|e| bad(cmd, e))?;
    setup.id = next_id(s);
    let id = setup.id;
    s.doc_mut().manufacture.setups.push(setup);
    Ok(json!({ "setup": id, "name": name }))
}

/// Changes what is given of a setup: name, post, tool axis, origin, stock.
fn setup_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.setup.edit";
    let i = setup_index(s, p, cmd)?;
    let mut setup = s.doc.manufacture.setups.get(i).cloned().ok_or_else(|| bad(cmd, "no such setup"))?;
    if let Some(n) = name_param(p, cmd)? {
        if s.doc.manufacture.setups.iter().enumerate().any(|(j, x)| j != i && x.name.eq_ignore_ascii_case(&n)) {
            return Err(bad(cmd, format!("there is already a setup `{n}`")));
        }
        setup.name = n;
    }
    if let Some(post) = p.get("post") {
        let post = post.as_str().unwrap_or_default();
        setup.post = Post::builtin(post).ok_or_else(|| bad(cmd, format!("unknown post `{post}` (known: {})", Post::BUILTIN.join(", "))))?.name;
    }
    if let Some(v) = p.get("axis") {
        setup.axis = axis_param(v, cmd)?;
    }
    if let Some(v) = p.get("origin") {
        setup.origin = origin_param(v, cmd)?;
    }
    if let Some(v) = p.get("stock") {
        setup.stock = stock_param(s, v, &setup.stock, cmd)?;
    }
    resolve(s, &setup).map_err(|e| bad(cmd, e))?;
    let (id, name) = (setup.id, setup.name.clone());
    if let Some(slot) = s.doc_mut().manufacture.setups.get_mut(i) {
        *slot = setup;
    }
    Ok(json!({ "setup": id, "name": name }))
}

/// The tool axis from `"+z"`, `"-x"`… or a direction `[x, y, z]`.
fn axis_param(v: &Value, cmd: &str) -> Result<Vec3> {
    let named = v.as_str().map(|a| a.trim().to_ascii_lowercase()).and_then(|a| {
        let (sign, letter) = match a.strip_prefix('-') {
            Some(rest) => (-1.0, rest.to_string()),
            None => (1.0, a.trim_start_matches('+').to_string()),
        };
        match letter.as_str() {
            "x" => Some(Vec3::new(sign, 0.0, 0.0)),
            "y" => Some(Vec3::new(0.0, sign, 0.0)),
            "z" => Some(Vec3::new(0.0, 0.0, sign)),
            _ => None,
        }
    });
    named.or_else(|| vec3(v).and_then(|d| d.normalized())).ok_or_else(|| bad(cmd, "`axis` must be +x, -x, +y, -y, +z, -z or a direction [x, y, z]"))
}

/// The work origin from a world point `[x, y, z]` or `{of?: stock|part, x?, y?, z?: min|center|max}`.
fn origin_param(v: &Value, cmd: &str) -> Result<SetupOrigin> {
    if let Some(at) = vec3(v).filter(|o| o.x.abs() <= 1e6 && o.y.abs() <= 1e6 && o.z.abs() <= 1e6) {
        return Ok(SetupOrigin::Point { at });
    }
    let wrong =
        || bad(cmd, "`origin` must be [x, y, z] or {of?: stock|part, x?, y?, z?: min|center|max} (default: the stock's top, at its lowest X and Y)");
    let o = v.as_object().ok_or_else(wrong)?;
    if o.keys().any(|k| !matches!(k.as_str(), "of" | "x" | "y" | "z")) {
        return Err(wrong());
    }
    let of = match o.get("of").map(|x| x.as_str().unwrap_or_default().to_ascii_lowercase()).as_deref() {
        None | Some("stock") => BoxOf::Stock,
        Some("part") => BoxOf::Part,
        _ => return Err(wrong()),
    };
    let anchor = |k: &str, default: Anchor| match o.get(k).map(|x| x.as_str().unwrap_or_default().to_ascii_lowercase()).as_deref() {
        None => Ok(default),
        Some("min") => Ok(Anchor::Min),
        Some("center" | "centre" | "mid" | "middle") => Ok(Anchor::Center),
        Some("max") => Ok(Anchor::Max),
        _ => Err(wrong()),
    };
    Ok(SetupOrigin::Box { of, x: anchor("x", Anchor::Min)?, y: anchor("y", Anchor::Min)?, z: anchor("z", Anchor::Max)? })
}

/// Stock offsets from `{side?, top?, bottom?}`; what is left out keeps its value in `was`.
fn stock_param(s: &Session, v: &Value, was: &StockDef, cmd: &str) -> Result<StockDef> {
    if !v.is_object() {
        return Err(bad(cmd, "`stock` must be {side?, top?, bottom?}: lengths added to the box around the bodies"));
    }
    let offset = |k: &str, was: &str| -> Result<String> {
        match v.get(k) {
            None => Ok(was.to_string()),
            Some(_) => {
                let e = req_expr(cmd, v, k)?;
                let d = length(s, cmd, k, &e)?;
                if (0.0..=1.0e6).contains(&d) { Ok(e.into_string()) } else { Err(bad(cmd, format!("the stock's `{k}` offset must be 0 or more"))) }
            }
        }
    };
    Ok(StockDef { side: offset("side", &was.side)?, top: offset("top", &was.top)?, bottom: offset("bottom", &was.bottom)? })
}

/// A setup's work coordinates: origin and axes in the world.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    o: Vec3,
    x: Vec3,
    y: Vec3,
    z: Vec3,
}

impl Frame {
    /// A world point in work coordinates.
    fn local(&self, p: Vec3) -> Vec3 {
        let d = p - self.o;
        Vec3::new(d.dot(self.x), d.dot(self.y), d.dot(self.z))
    }
    fn world(&self, q: Vec3) -> Vec3 {
        self.o + self.x * q.x + self.y * q.y + self.z * q.z
    }
    fn json(&self) -> Value {
        json!({"origin": self.o, "x": self.x, "y": self.y, "z": self.z})
    }
}

/// Work X and Y for a tool axis. Along a world axis they are world axes too: for +Z, world X
/// and Y; for −Z, X and −Y; for ±X, ±Y and Z; for +Y, X and −Z; for −Y, X and Z. For any other
/// direction X is level (square to world Z).
fn axes(axis: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
    let z = axis.normalized().filter(|z| z.is_finite())?;
    let x = if z.z.abs() > 1.0 - 1e-9 || z.y.abs() > 1.0 - 1e-9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else if z.x.abs() > 1.0 - 1e-9 {
        Vec3::new(0.0, z.x.signum(), 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0).cross(z).normalized()?
    };
    Some((x, z.cross(x), z))
}

/// A box in work coordinates.
type Box3 = (Vec3, Vec3);

/// A setup worked out against the model: its frame, and the boxes round the bodies and the stock.
pub(crate) struct Resolved {
    frame: Frame,
    part: Option<Box3>,
    stock: Option<Box3>,
}

/// The eight corners of a body's exact box.
fn corners(b: &solidcraft_geom::Aabb3) -> [Vec3; 8] {
    let (lo, hi) = (b.min, b.max);
    [
        Vec3::new(lo.x, lo.y, lo.z),
        Vec3::new(hi.x, lo.y, lo.z),
        Vec3::new(lo.x, hi.y, lo.z),
        Vec3::new(hi.x, hi.y, lo.z),
        Vec3::new(lo.x, lo.y, hi.z),
        Vec3::new(hi.x, lo.y, hi.z),
        Vec3::new(lo.x, hi.y, hi.z),
        Vec3::new(hi.x, hi.y, hi.z),
    ]
}

fn resolve(s: &Session, setup: &Setup) -> std::result::Result<Resolved, String> {
    let (x, y, z) = axes(setup.axis).ok_or("the setup's tool axis is not a direction")?;
    // The bodies' extent along the setup's axes, measured from the world origin.
    let state = s.model.state();
    let mut part: Option<Box3> = None;
    for body in &state.bodies {
        let Ok(measured) = body.measure() else { continue };
        for p in corners(&measured.bbox) {
            let q = Vec3::new(p.dot(x), p.dot(y), p.dot(z));
            part = Some(part.map_or((q, q), |(lo, hi)| (lo.min(q), hi.max(q))));
        }
    }
    let offset = |what: &str, e: &str| s.doc.eval(e, Kind::Length).map_err(|e| format!("the stock's {what} offset: {e}")).map(|d| d.max(0.0));
    let (side, top, bottom) = (offset("side", &setup.stock.side)?, offset("top", &setup.stock.top)?, offset("bottom", &setup.stock.bottom)?);
    let stock = part.map(|(lo, hi)| (lo - Vec3::new(side, side, bottom), hi + Vec3::new(side, side, top)));
    let o = match &setup.origin {
        SetupOrigin::Point { at } => *at,
        SetupOrigin::Box { of, x: ax, y: ay, z: az } => {
            let (lo, hi) = match of {
                BoxOf::Stock => stock,
                BoxOf::Part => part,
            }
            .ok_or("the setup's origin is on the box round the bodies, and there is no body")?;
            let at = |a: &Anchor, lo: f64, hi: f64| match a {
                Anchor::Min => lo,
                Anchor::Center => (lo + hi) * 0.5,
                Anchor::Max => hi,
            };
            x * at(ax, lo.x, hi.x) + y * at(ay, lo.y, hi.y) + z * at(az, lo.z, hi.z)
        }
    };
    let shift = Vec3::new(o.dot(x), o.dot(y), o.dot(z));
    let moved = |b: Box3| (b.0 - shift, b.1 - shift);
    Ok(Resolved { frame: Frame { o, x, y, z }, part: part.map(moved), stock: stock.map(moved) })
}

fn setup_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.setup.remove";
    if key(p, "setup").is_none() {
        return Err(bad(cmd, "`setup` is required"));
    }
    let i = setup_index(s, p, cmd)?;
    let removed = s.doc_mut().manufacture.setups.remove(i);
    Ok(json!({ "removed": removed.id, "name": removed.name }))
}

/// Sketch-plane regions in a setup's XY. The sketch plane must face along the tool axis.
fn to_setup(plane: &Plane, frame: &Frame, regions: &[Region2]) -> Result<Vec<Region2>> {
    let facing = plane.normal().dot(frame.z);
    if !(facing.abs() > 1.0 - 1e-9) {
        return Err(EngineError::Other("not supported yet: operations on a sketch or face that is not square to the setup's tool axis".into()));
    }
    let mirrored = facing < 0.0;
    let x_axis = plane.dir_to_world(Vec2::new(1.0, 0.0));
    let turn = x_axis.dot(frame.y).det_atan2(x_axis.dot(frame.x));
    let point = |p: Vec2| {
        let w = frame.local(plane.to_world(p));
        Vec2::new(w.x, w.y)
    };
    let seg = |s: &Seg2| match *s {
        Seg2::Line { a, b } => Seg2::Line { a: point(a), b: point(b) },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc {
            center: point(center),
            radius,
            start: if mirrored { turn - start } else { turn + start },
            sweep: if mirrored { -sweep } else { sweep },
        },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: point(p0), p1: point(p1), p2: point(p2), p3: point(p3) },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: point(a), apex: point(apex), b: point(b), w },
        Seg2::Bezier { n, p } => Seg2::Bezier { n, p: p.map(point) },
    };
    let lp = |l: &Loop2| Loop2 { segs: l.segs.iter().map(seg).collect() };
    Ok(regions.iter().map(|r| Region2 { outer: lp(&r.outer), holes: r.holes.iter().map(lp).collect() }).collect())
}

/// Closed loops out of projected face edges: the largest is the outline, the others its holes.
fn outline(geom: &[LinkGeom]) -> std::result::Result<Region2, String> {
    let mut loops: Vec<Loop2> = Vec::new();
    let mut open: Vec<Seg2> = Vec::new();
    for g in geom {
        match *g {
            LinkGeom::Point(_) => {}
            LinkGeom::Line(a, b) => open.push(Seg2::Line { a, b }),
            LinkGeom::Circle(c, r) => loops.push(Loop2::circle(c, r)),
            LinkGeom::Arc { c, a, b } => {
                let (start, end) = ((a - c).angle(), (b - c).angle());
                let sweep = (end - start).rem_euclid(std::f64::consts::TAU);
                open.push(Seg2::Arc { center: c, radius: a.dist(c), start, sweep: if sweep > 1e-12 { sweep } else { std::f64::consts::TAU } });
            }
            LinkGeom::Conic { a, apex, b, rho } if rho > 1e-6 && rho < 1.0 - 1e-6 => open.push(Seg2::Conic { a, apex, b, w: rho / (1.0 - rho) }),
            _ => return Err("not supported yet: faces with elliptical or spline edges".into()),
        }
    }
    if open.len() > 20_000 {
        return Err("the face has too many edges".into());
    }
    // Edges come in no order and either direction: follow them end to end.
    const JOIN: f64 = 1e-3;
    let mut used = vec![false; open.len()];
    for first in 0..open.len() {
        if used.get(first).copied().unwrap_or(true) {
            continue;
        }
        let Some(seed) = open.get(first).copied() else { continue };
        if let Some(flag) = used.get_mut(first) {
            *flag = true;
        }
        let mut chain = vec![seed];
        let origin = seed.start();
        let mut end = seed.end();
        while end.dist(origin) > JOIN {
            let next = open.iter().zip(&used).enumerate().filter(|(_, (_, taken))| !**taken).find_map(|(i, (seg, _))| {
                if seg.start().dist(end) <= JOIN {
                    Some((i, *seg))
                } else if seg.end().dist(end) <= JOIN {
                    Some((i, seg.reversed()))
                } else {
                    None
                }
            });
            let Some((i, seg)) = next else { return Err("the face's edges do not form closed loops".into()) };
            if let Some(flag) = used.get_mut(i) {
                *flag = true;
            }
            end = seg.end();
            chain.push(seg);
        }
        loops.push(Loop2 { segs: chain });
    }
    let outer = loops
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.signed_area().abs().total_cmp(&b.1.signed_area().abs()))
        .map(|(i, _)| i)
        .ok_or("the face has no outline")?;
    let outer = loops.remove(outer);
    Ok(Region2 { outer, holes: loops })
}

/// The centre and radius of a loop that is one circle.
fn round_hole(lp: &Loop2) -> Option<(Vec2, f64)> {
    let Some(Seg2::Arc { center, radius, .. }) = lp.segs.first().copied() else { return None };
    let same = |s: &Seg2| matches!(*s, Seg2::Arc { center: c, radius: r, .. } if c.dist(center) <= 1e-6 && (r - radius).abs() <= 1e-6);
    let turned: f64 = lp.segs.iter().map(|s| if let Seg2::Arc { sweep, .. } = s { sweep.abs() } else { 0.0 }).sum();
    (lp.segs.iter().all(same) && (turned - std::f64::consts::TAU).abs() < 1e-6).then_some((center, radius))
}

/// The areas an operation cuts: the selected profiles with the ones a kept profile already
/// carries as a hole dropped. That hole is where the operation leaves the area uncut, so the
/// profile is not a second area. A profile that is not a hole of a kept region is an area of
/// its own and stays — a sketch draws the loose parts inside a plate's holes as profiles too,
/// and a washer in a hole is material. Largest first, so a profile inside a region that is
/// itself dropped is judged against the profile that survives: an island in the hole of a
/// dropped hole is still a part.
fn cut_regions(regions: Vec<Region2>) -> Vec<Region2> {
    if regions.len() < 2 {
        return regions;
    }
    let area = |r: Option<&Region2>| r.map_or(0.0, |r| r.outer.signed_area().abs());
    let mut order: Vec<usize> = (0..regions.len()).collect();
    order.sort_by(|&a, &b| area(regions.get(b)).total_cmp(&area(regions.get(a))));
    let mut kept: Vec<Region2> = Vec::with_capacity(regions.len());
    for i in order {
        let Some(r) = regions.get(i) else { continue };
        if kept.iter().any(|k| k.holes.iter().any(|h| same_loop(h, &r.outer))) {
            continue;
        }
        kept.push(r.clone());
    }
    kept
}

/// A sketch's regions as [`cut_regions`] leaves them. A drill skips it: it still takes every
/// profile it selects, each one a hole to drill.
fn keep_cut_regions(g: &mut Geometry, op: &CamOperation) {
    if matches!(op.geometry, CamGeometry::Sketch { .. }) && !matches!(op.kind, CamOperationKind::Drill { .. }) {
        g.regions = cut_regions(std::mem::take(&mut g.regions));
    }
}

/// Whether two loops are the same boundary, whichever way round each runs and wherever each
/// starts: the same enclosed area, and every segment's ends and middle lie on the other loop.
fn same_loop(a: &Loop2, b: &Loop2) -> bool {
    const TOL: f64 = 1e-6;
    let length: f64 = a.segs.iter().map(|s| s.length()).sum();
    if (a.signed_area().abs() - b.signed_area().abs()).abs() > TOL * (1.0 + length) {
        return false;
    }
    let on = |q: Vec2, lp: &Loop2| lp.segs.iter().map(|s| s.point_at(s.closest_param(q)).dist(q)).fold(f64::INFINITY, f64::min) <= TOL;
    a.segs.iter().all(|s| on(s.start(), b) && on(s.mid(), b)) && b.segs.iter().all(|s| on(s.start(), a) && on(s.mid(), a))
}

/// Where an operation cuts, in its setup's work coordinates.
struct Geometry {
    regions: Vec<Region2>,
    /// Height of the sketch plane or the picked faces.
    z: f64,
    /// Lowest and highest point of the picked faces' bodies.
    body_z: Option<(f64, f64)>,
    /// A picked face looks away from the tool (the far side of the part).
    facing_away: bool,
}

fn geometry(s: &Session, at: &Resolved, source: &CamGeometry) -> std::result::Result<Geometry, String> {
    let state = s.model.state();
    let frame = &at.frame;
    match source {
        CamGeometry::Stock | CamGeometry::Part => {
            let (lo, hi) = if *source == CamGeometry::Part { at.part } else { at.stock }.ok_or("there is no body to take the boundary from")?;
            let outer = Loop2::polygon(&[Vec2::new(lo.x, lo.y), Vec2::new(hi.x, lo.y), Vec2::new(hi.x, hi.y), Vec2::new(lo.x, hi.y)]);
            Ok(Geometry {
                regions: vec![Region2 { outer, holes: Vec::new() }],
                // Either box is faced from the top of the stock.
                z: at.stock.map_or(hi.z, |(_, top)| top.z),
                body_z: at.part.map(|(lo, hi)| (lo.z, hi.z)),
                facing_away: false,
            })
        }
        CamGeometry::Sketch { sketch, profiles } => {
            let sketch =
                state.sketches.iter().find(|k| k.feature == *sketch).ok_or("its sketch is not built (deleted, rolled back, suppressed or failed)")?;
            let regions = solidcraft_doc::select_profiles(sketch, profiles).map_err(|e| e.to_string())?;
            let regions = to_setup(&sketch.plane, frame, &regions).map_err(|e| e.to_string())?;
            Ok(Geometry { regions, z: frame.local(sketch.plane.origin).z, body_z: None, facing_away: false })
        }
        CamGeometry::Faces { faces } => {
            let mut regions = Vec::new();
            let mut z: Option<f64> = None;
            let mut body_z: Option<(f64, f64)> = None;
            let mut facing_away = false;
            for face in faces {
                let body = state.body(&face.body).ok_or_else(|| format!("body `{}` is gone", face.body))?;
                let (index, ..) =
                    solidcraft_doc::naming::face_on_body(body, &face.name, face.at).ok_or_else(|| format!("its face on `{}` is gone", face.body))?;
                let plane = body.body.planar_face(index).ok_or("a picked face is not planar")?;
                let resolved = solidcraft_doc::project::resolve_face_indices(
                    &state,
                    &plane,
                    LinkKind::Project,
                    &face.body,
                    &[index],
                    &Default::default(),
                    None,
                    false,
                )
                .map_err(|e| e.to_string())?;
                let region = outline(&resolved.geom)?;
                regions.extend(to_setup(&plane, frame, &[region]).map_err(|e| e.to_string())?);
                facing_away |= plane.normal().dot(frame.z) < 0.0;
                let height = frame.local(plane.origin).z;
                if z.is_some_and(|other| (other - height).abs() > 1e-6) {
                    return Err("the picked faces are at different heights; use one operation per height".into());
                }
                z = Some(height);
                let measured = body.measure().map_err(|e| e.to_string())?;
                let (lo, hi) = corners(&measured.bbox)
                    .into_iter()
                    .map(|p| frame.local(p).z)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |m, z| (m.0.min(z), m.1.max(z)));
                body_z = Some(body_z.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))));
            }
            Ok(Geometry { regions, z: z.ok_or("no face is picked")?, body_z, facing_away })
        }
    }
}

/// The toolpath of `op` in its setup's work coordinates, from the model as it is now.
///
/// Heights the operation leaves out follow its geometry. A sketch gives the top (its plane).
/// Picked faces give: for a pocket, the bottom (the face: the pocket's floor) and the top (the
/// top of its body); for a contour, top and bottom of the body; for facing, a single pass at
/// the face, and likewise down to a sketch's plane (from the stock's top when that is higher);
/// for drilling, the top (the face) and the bottom (the bottom of its body). Retract
/// and clearance are 2 mm and 10 mm above the top (clearance above the whole body and the
/// stock). Facing without a sketch or faces covers the stock, from its top to the part's.
/// A worked-out toolpath and what its cut reports beyond the path.
struct BuildOut {
    path: Toolpath,
    /// The work-coordinate heights the path was cut between, as resolved: an operation that left
    /// one of them out gets it from its geometry or its tool.
    heights: Heights,
    /// The warnings the cut leaves, as text for every operation kind: a v-carve's narrow stroke or
    /// uncut middle, and every level an engagement-driven plan stopped at with material left.
    warnings: Vec<String>,
    /// The area an engagement-driven plan leaves uncut over every depth level (mm²). A pocket the
    /// tool reaches everywhere still reports the exact offset round-trip's hairline rim — a fraction
    /// of a square millimetre on a small pocket — beside the sharp corners no cutter reaches, which
    /// dominate it. Absent for every other operation.
    rest_area: Option<f64>,
}

pub(crate) fn build(s: &Session, setup: &Setup, op: &CamOperation) -> Result<Toolpath> {
    build_report(s, setup, op).map(|out| out.path)
}

/// [`build`] with what a plan reports beyond its path: `cam.list` and `cam.toolpath` return every
/// operation's warnings as lines, and an engagement-driven clearing's rest as its own field.
fn build_report(s: &Session, setup: &Setup, op: &CamOperation) -> Result<BuildOut> {
    let at = resolve(s, setup).map_err(|e| EngineError::Other(format!("setup `{}`: {e}", setup.name)))?;
    build_in(s, &at, op)
}

/// The cheap part of building an operation: its tool, its regions and heights, and the feeds and
/// stepdown. Working out a toolpath starts here; checking that an operation can be stored without
/// one stops after this.
struct Prepared {
    tool: Tool,
    geometry: Geometry,
    cut: Cut,
}

fn prepare(s: &Session, at: &Resolved, op: &CamOperation) -> Result<Prepared> {
    let fail = |why: String| EngineError::Other(format!("operation `{}`: {why}", op.name));
    let tool = s.doc.manufacture.tool(op.tool).ok_or_else(|| fail(format!("there is no tool {} in the library", op.tool)))?.clone();
    let len = |what: &str, e: &str| s.doc.eval(e, Kind::Length).map_err(|e| fail(format!("{what}: {e}")));
    let mut g = geometry(s, at, &op.geometry).map_err(fail)?;
    keep_cut_regions(&mut g, op);
    let picked = matches!(op.geometry, CamGeometry::Faces { .. });
    // Only a contour can use the outline of a face on the far side.
    if g.facing_away && !matches!(op.kind, CamOperationKind::Contour { .. }) {
        return Err(fail("a picked face points away from the tool; machine it in a setup whose axis faces it".into()));
    }
    let stock_top = at.stock.map(|(_, hi)| hi.z);
    let (auto_top, auto_bottom) = match (&op.kind, g.body_z) {
        (CamOperationKind::Pocket { .. } | CamOperationKind::EngagementDriven { .. }, Some((_, hi))) if picked => (Some(hi), Some(g.z)),
        (CamOperationKind::Contour { .. }, Some((lo, hi))) if picked => (Some(hi), Some(lo)),
        (CamOperationKind::Drill { .. }, Some((lo, _))) if picked => (Some(g.z), Some(lo)),
        (CamOperationKind::Face { .. }, _) if picked => (Some(g.z), Some(g.z)),
        // Facing a sketch's box: down to the sketch's plane, from the top of the stock if that is above it.
        (CamOperationKind::Face { .. }, _) if matches!(op.geometry, CamGeometry::Sketch { .. }) => {
            (Some(at.stock.map_or(g.z, |(_, hi)| hi.z.max(g.z))), Some(g.z))
        }
        // Facing the stock: from its top down to the top of the part.
        (CamOperationKind::Face { .. }, Some((_, hi))) if matches!(op.geometry, CamGeometry::Stock | CamGeometry::Part) => (Some(g.z), Some(hi)),
        _ => (Some(g.z), None),
    };
    let height = |what: &str, given: &Option<String>, auto: Option<f64>| match given {
        Some(e) => len(what, e),
        None => auto.ok_or_else(|| fail(format!("`{what}` is required"))),
    };
    let top = height("top", &op.top, auto_top)?;
    // A v-carve's flat floor is always `top − depth_limit`; an explicit `bottom` that disagrees
    // is refused so the height ordering the path verifier checks stays true.
    let bottom = match &op.kind {
        CamOperationKind::VCarve { depth_limit, .. } => {
            let wanted = top - len("depth_limit", depth_limit)?;
            if let Some(e) = &op.bottom {
                let given = len("bottom", e)?;
                if (given - wanted).abs() > 1e-6 {
                    return Err(fail("`bottom` must be top − depth_limit for a v-carve operation".into()));
                }
            }
            wanted
        }
        _ => height("bottom", &op.bottom, auto_bottom)?,
    };
    let heights = Heights {
        clearance: height("clearance", &op.clearance, Some(g.body_z.map_or(top, |(_, hi)| hi.max(top)).max(stock_top.unwrap_or(top)) + 10.0))?,
        retract: height("retract", &op.retract, Some(top + 2.0))?,
        top,
        bottom,
    };
    let cut = Cut { heights, feeds: Feeds { cut: op.cut_feed, plunge: op.plunge_feed }, stepdown: len("stepdown", &op.stepdown)? };
    Ok(Prepared { tool, geometry: g, cut })
}

/// The engagement-driven parameters, evaluated and validated: the plan and the cheap check that
/// a creating or editing command runs share the same limits.
struct EngagementValues {
    max_arc: f64,
    ramp_angle: f64,
    wall_allowance: f64,
    floor_allowance: f64,
    min_cut: f64,
    tolerance: f64,
    max_steps: usize,
    max_feed: f64,
}

fn engagement_values(s: &Session, kind: &CamOperationKind) -> Result<EngagementValues> {
    let CamOperationKind::EngagementDriven {
        max_arc,
        min_cut,
        wall_allowance,
        floor_allowance,
        tolerance,
        climb: _,
        max_steps,
        max_feed,
        ramp_angle,
    } = kind
    else {
        return Err(EngineError::Other("not an engagement-driven operation".into()));
    };
    let len = |what: &str, e: &str| s.doc.eval(e, Kind::Length).map_err(|e| EngineError::Other(format!("{what}: {e}")));
    let angle = |what: &str, e: &str| s.doc.eval(e, Kind::Angle).map_err(|e| EngineError::Other(format!("{what}: {e}")));
    let number = |what: &str, e: &str| s.doc.eval(e, Kind::Unitless).map_err(|e| EngineError::Other(format!("{what}: {e}")));
    let max_arc = angle("max_arc", max_arc)?;
    if !(max_arc > 0.0) || max_arc > std::f64::consts::TAU || !max_arc.is_finite() {
        return Err(EngineError::Other("`max_arc` must be above 0 and at most 360 deg".into()));
    }
    let min_cut = len("min_cut", min_cut)?;
    if !(min_cut > 0.0) || !min_cut.is_finite() {
        return Err(EngineError::Other("`min_cut` must be above 0".into()));
    }
    let tolerance = len("tolerance", tolerance)?;
    if !(tolerance > 0.0) || tolerance > 1.0 || !tolerance.is_finite() {
        return Err(EngineError::Other("`tolerance` must be above 0 and at most 1 mm".into()));
    }
    let wall_allowance = len("wall_allowance", wall_allowance)?;
    if !(wall_allowance >= 0.0) || !wall_allowance.is_finite() {
        return Err(EngineError::Other("`wall_allowance` must be 0 or more".into()));
    }
    let floor_allowance = len("floor_allowance", floor_allowance)?;
    if !(floor_allowance >= 0.0) || !floor_allowance.is_finite() {
        return Err(EngineError::Other("`floor_allowance` must be 0 or more".into()));
    }
    let ramp_angle = angle("ramp_angle", ramp_angle)?;
    if !(ramp_angle >= 0.0) || ramp_angle > std::f64::consts::FRAC_PI_2 || !ramp_angle.is_finite() {
        return Err(EngineError::Other("`ramp_angle` must be between 0 and 90 degrees".into()));
    }
    let max_steps = number("max_steps", max_steps)?;
    let cap = cam::MAX_STEPS;
    if !max_steps.is_finite() || max_steps.fract() != 0.0 || !(1.0..=cap as f64).contains(&max_steps) {
        return Err(EngineError::Other(format!("`max_steps` must be a whole number from 1 to {cap}")));
    }
    let max_feed = number("max_feed", max_feed)?;
    if !(max_feed > 0.0) || max_feed > 1.0e6 || !max_feed.is_finite() {
        return Err(EngineError::Other("`max_feed` must be above 0 and at most 1e6 mm/min".into()));
    }
    Ok(EngagementValues { max_arc, ramp_angle, wall_allowance, floor_allowance, min_cut, tolerance, max_steps: max_steps as usize, max_feed })
}

/// Whether an engagement-driven operation can be stored without planning it: every parameter, the
/// tool, and whether the tool's centre has anywhere to go (the area inset by its radius and the
/// wall allowance). What only a plan can answer — whether the limit holds — is left to the reads.
fn check_engagement(s: &Session, setup: &Setup, op: &CamOperation) -> Result<()> {
    let at = resolve(s, setup).map_err(|e| EngineError::Other(format!("setup `{}`: {e}", setup.name)))?;
    check_engagement_in(s, &at, op)
}

fn check_engagement_in(s: &Session, at: &Resolved, op: &CamOperation) -> Result<()> {
    let fail = |why: String| EngineError::Other(format!("operation `{}`: {why}", op.name));
    let prepared = prepare(s, at, op)?;
    let values = engagement_values(s, &op.kind).map_err(|e| fail(e.to_string()))?;
    let radius = prepared.tool.radius();
    // An empty region has two causes, named apart: no room for the tool itself, or no room once
    // the wall allowance is left standing.
    let reachable = cam::offset_regions(&prepared.geometry.regions, radius, values.tolerance).map_err(|e| fail(e.to_string()))?;
    if reachable.is_empty() {
        return Err(fail("the tool does not fit the profile".into()));
    }
    let allowed =
        cam::offset_regions(&prepared.geometry.regions, radius + values.wall_allowance, values.tolerance).map_err(|e| fail(e.to_string()))?;
    if allowed.is_empty() {
        return Err(fail("the wall allowance leaves no room to cut".into()));
    }
    Ok(())
}

/// [`build_report`] in a setup already worked out.
fn build_in(s: &Session, at: &Resolved, op: &CamOperation) -> Result<BuildOut> {
    let Prepared { tool, geometry: g, cut } = prepare(s, at, op)?;
    let fail = |why: String| EngineError::Other(format!("operation `{}`: {why}", op.name));
    let len = |what: &str, e: &str| s.doc.eval(e, Kind::Length).map_err(|e| fail(format!("{what}: {e}")));
    let angle = |what: &str, e: &str| s.doc.eval(e, Kind::Angle).map_err(|e| fail(format!("{what}: {e}")));
    let picked = matches!(op.geometry, CamGeometry::Faces { .. });
    let regions = &g.regions;
    let mut rest_area: Option<f64> = None;
    let (path, warnings) = match &op.kind {
        CamOperationKind::Face { stepover, inside, margin } => {
            let (mut min, mut max) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
            for p in regions.iter().flat_map(|r| r.outer.polyline(TOLERANCE)) {
                (min, max) = (Vec2::new(min.x.min(p.x), min.y.min(p.y)), Vec2::new(max.x.max(p.x), max.y.max(p.y)));
            }
            // Left out: over the boundary by the tool's radius (its nose clear of the ends), inside it by nothing.
            let margin = match margin {
                Some(e) => len("margin", e)?,
                None if *inside => 0.0,
                None => tool.radius(),
            };
            cam::face(min, max, &tool, &cam::FaceParams { stepover: len("stepover", stepover)?, inside: *inside, margin }, &cut)
                .map_err(|e| fail(e.to_string()))
                .map(|path| (path, Vec::new()))
        }
        CamOperationKind::Contour { side, climb, stock_to_leave, ramp_angle } => {
            let params = ContourParams {
                side: *side,
                climb: *climb,
                stock_to_leave: len("stock_to_leave", stock_to_leave)?,
                tolerance: TOLERANCE,
                ramp_angle: angle("ramp_angle", ramp_angle)?,
            };
            // Round a picked face means round the part: its holes are other operations' work.
            let outer: Vec<Region2>;
            let regions = if picked && *side == Side::Outside {
                outer = regions.iter().map(|r| Region2 { outer: r.outer.clone(), holes: Vec::new() }).collect();
                &outer
            } else {
                regions
            };
            cam::contour(regions, &tool, &params, &cut).map_err(|e| fail(e.to_string())).map(|path| (path, Vec::new()))
        }
        CamOperationKind::Pocket { stepover, climb, stock_to_leave, ramp_angle } => {
            let params = PocketParams {
                stepover: len("stepover", stepover)?,
                climb: *climb,
                stock_to_leave: len("stock_to_leave", stock_to_leave)?,
                tolerance: TOLERANCE,
                ramp_angle: angle("ramp_angle", ramp_angle)?,
            };
            cam::pocket(regions, &tool, &params, &cut).map_err(|e| fail(e.to_string())).map(|path| (path, Vec::new()))
        }
        CamOperationKind::EngagementDriven { climb, .. } => {
            let values = engagement_values(s, &op.kind)?;
            let params = cam::AdaptiveParams {
                cut,
                max_arc: values.max_arc,
                ramp_angle: values.ramp_angle,
                wall_allowance: values.wall_allowance,
                floor_allowance: values.floor_allowance,
                min_cut: values.min_cut,
                tolerance: values.tolerance,
                climb: *climb,
                max_steps: values.max_steps,
                max_feed: values.max_feed,
            };
            // The profiles' inner loops are the region's own holes, which the plan takes as islands.
            let plan = cam::plan(regions, &[], &tool, &params).map_err(|e| fail(e.to_string()))?;
            rest_area = Some(plan.rest.iter().map(|r| r.area).sum());
            let warnings = plan.warnings.iter().map(cam::Warning::message).collect();
            Ok((plan.path, warnings))
        }
        CamOperationKind::Drill { peck, dwell } => {
            let peck = peck.as_ref().map(|e| len("peck", e)).transpose()?;
            // A sketch's profiles are the holes; a picked face's round inner loops are, those a
            // drill of this size can make (not the round opening of a pocket in the face).
            let fits = |r: f64| 2.0 * r <= tool.diameter * 1.1 + 1e-9;
            let points: Vec<Vec2> = if picked {
                regions.iter().flat_map(|r| r.holes.iter().filter_map(round_hole)).filter(|(_, r)| fits(*r)).map(|(c, _)| c).collect()
            } else {
                regions.iter().map(|r| r.outer.centroid()).collect()
            };
            if points.is_empty() {
                return Err(fail(format!("the picked faces have no round holes a {} mm drill can make", tool.diameter)));
            }
            cam::drill(&points, &tool, &DrillParams { peck, dwell: *dwell }, &cut).map_err(|e| fail(e.to_string())).map(|path| (path, Vec::new()))
        }
        CamOperationKind::VCarve { depth_limit, step, clearance_tool, clearance_stock, clearance_stepover, clearance_stepdown, inlay, gap } => {
            // Phase 1 cuts only the V rings; the clearance tool and inlay arrive later.
            if clearance_tool.is_some()
                || clearance_stepover.is_some()
                || clearance_stepdown.is_some()
                || *inlay != InlayMode::None
                || gap.is_some()
                || (len("clearance_stock", clearance_stock)? - 0.0).abs() > 1e-9
            {
                return Err(fail("clearance roughing and inlay are not supported yet".into()));
            }
            let depth_limit = len("depth_limit", depth_limit)?;
            let step = step.as_ref().map(|e| len("step", e)).transpose()?.unwrap_or(0.2);
            let report =
                cam::vcarve(regions, &tool, &VCarveParams { depth_limit, step, tolerance: TOLERANCE, ramp_angle: 3.0_f64.to_radians() }, &cut)
                    .map_err(|e| fail(e.to_string()))?;
            Ok((report.path, report.warnings))
        }
    }?;
    Ok(BuildOut { path, heights: cut.heights, warnings, rest_area })
}

/// The faces an operation is to cut, from `faces: [{body?, point}]`: each the face holding the point.
fn faces_param(s: &Session, v: &Value, cmd: &str) -> Result<Vec<FaceRef>> {
    let items = v
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 256)
        .ok_or_else(|| bad(cmd, "`faces` must be a list of 1 to 256 {body?, point: [x, y, z]}"))?;
    let state = s.model.state();
    let mut out = Vec::new();
    for item in items {
        let at = item.get("point").and_then(vec3).ok_or_else(|| bad(cmd, "each face needs `point`: [x, y, z], a point on it"))?;
        let wanted = item.get("body").and_then(Value::as_str);
        let found = state
            .bodies
            .iter()
            .filter(|b| wanted.is_none_or(|w| b.name.eq_ignore_ascii_case(w)))
            .find_map(|b| solidcraft_doc::naming::face_name_at_body(b, at).map(|name| FaceRef { body: b.name.clone(), name, at }));
        out.push(found.ok_or_else(|| bad(cmd, format!("no face at [{}, {}, {}]", at.x, at.y, at.z)))?);
    }
    Ok(out)
}

fn stats_json(path: &Toolpath) -> Value {
    let st = path.stats();
    json!({"cut_length": st.cut_length, "rapid_length": st.rapid_length, "cut_minutes": st.cut_minutes, "lowest_z": st.lowest_z, "moves": path.moves.len()})
}

/// Whether adding an operation works out its toolpath (as every operation but the engagement-driven
/// clearing does) or only checks that it can be stored without one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AddPath {
    Plan,
    Check,
}

/// Reads what every operation takes and adds the operation once its toolpath has been worked out.
fn add_op(s: &mut Session, p: &Value, cmd: &str, label: &str, kind: impl FnOnce(&Tool) -> CamOperationKind) -> Result<Value> {
    add_op_with(s, p, cmd, label, AddPath::Plan, kind)
}

/// [`add_op`], with the expensive path optionally left to the reads: a check only works out what
/// [`prepare`] needs and never plans.
fn add_op_with(s: &mut Session, p: &Value, cmd: &str, label: &str, path: AddPath, kind: impl FnOnce(&Tool) -> CamOperationKind) -> Result<Value> {
    let si = setup_index(s, p, cmd)?;
    let setup = s.doc.manufacture.setups.get(si).ok_or_else(|| bad(cmd, "no such setup"))?.clone();
    if setup.operations.len() >= MAX_OPERATIONS {
        return Err(bad(cmd, "the setup has too many operations"));
    }
    let geometry = match (p.get("faces"), p.get("sketch")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give either `sketch` or `faces`, not both")),
        (Some(faces), None) => CamGeometry::Faces { faces: faces_param(s, faces, cmd)? },
        (None, None) if cmd == "cam.op.face" => boundary_param(p, cmd)?,
        _ => CamGeometry::Sketch {
            sketch: super::features::sketch_id(s, p.get("sketch"), cmd, "sketch")?,
            profiles: super::features::profiles(p, cmd)?,
        },
    };
    let number = p.get("tool").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`tool` must be a tool number"))?;
    // The design's own copy of the tool, else the machine library's, which the design then keeps a copy of.
    let own = s.doc.manufacture.tools.iter().find(|t| u64::from(t.number) == number).cloned();
    let from_library = own.is_none();
    let tool = own.or_else(|| library_tool(p, number)).ok_or_else(|| bad(cmd, format!("no tool {number} (define it in the tool library first)")))?;
    let positive = |k: &str| num(p, k).filter(|v| *v > 0.0 && *v <= 1.0e6);
    // Speed and feeds left out are the tool's own.
    let given = |k: &str, what: &str, tools: Option<f64>| match p.get(k) {
        Some(_) => positive(k).ok_or_else(|| bad(cmd, format!("`{k}` must be above 0{what}"))),
        None => tools.ok_or_else(|| bad(cmd, format!("`{k}` is required: tool {} has none of its own", tool.number))),
    };
    let spindle_rpm = given("spindle_rpm", "", tool.spindle_rpm)?;
    let cut_feed = given("feed", " (mm/min)", tool.feed)?;
    let plunge_feed = given("plunge_feed", " (mm/min)", Some(tool.plunge_feed.unwrap_or(cut_feed / 3.0)))?;
    // A height left out follows the geometry (see `build`).
    let heights = ["clearance", "retract", "top", "bottom"].map(|k| match p.get(k) {
        Some(_) => req_expr(cmd, p, k).and_then(|e| length(s, cmd, k, &e).map(|_| Some(e.into_string()))),
        None => Ok(None),
    });
    let [clearance, retract, top, bottom] = heights;
    let (clearance, retract, top, bottom) = (clearance?, retract?, top?, bottom?);
    let stepdown = expr(p, "stepdown").map(Expr::into_string).unwrap_or_else(|| mm(tool.stepdown.unwrap_or(tool.diameter * 0.5)));
    let name = match name_param(p, cmd)? {
        Some(n) if setup.operations.iter().any(|o| o.name.eq_ignore_ascii_case(&n)) => {
            return Err(bad(cmd, format!("the setup already has an operation `{n}`")));
        }
        Some(n) => n,
        None => (1..).map(|k| format!("{label}{k}")).find(|n| !setup.operations.iter().any(|o| o.name == *n)).unwrap_or_default(),
    };
    let kind = kind(&tool);
    let mut op = CamOperation {
        id: 0,
        name,
        disabled: false,
        tool: tool.number,
        spindle_rpm,
        coolant: bool_(p, "coolant").unwrap_or(false),
        cut_feed,
        plunge_feed,
        clearance,
        retract,
        top,
        bottom,
        stepdown,
        geometry,
        kind,
    };
    // An operation that cannot be cut is not added.
    if from_library {
        let tools = &mut s.doc_mut().manufacture.tools;
        tools.push(tool.clone());
        tools.sort_by_key(|t| t.number);
    }
    let built = match path {
        AddPath::Plan => build_report(s, &setup, &op).map(Some),
        AddPath::Check => check_engagement(s, &setup, &op).map(|()| None),
    };
    let built = match built {
        Ok(built) => built,
        Err(e) => {
            if from_library {
                s.doc_mut().manufacture.tools.retain(|t| t.number != tool.number);
            }
            return Err(bad(cmd, e.to_string()));
        }
    };
    op.id = next_id(s);
    let (id, name) = (op.id, op.name.clone());
    if let Some(target) = s.doc_mut().manufacture.setups.get_mut(si) {
        target.operations.push(op);
    }
    let mut out = match &built {
        Some(done) => stats_json(&done.path),
        None => json!({}),
    };
    out["operation"] = json!(id);
    out["name"] = json!(name);
    out["setup"] = json!(setup.id);
    if let Some(done) = built {
        if let Some(rest) = done.rest_area {
            out["rest_area"] = json!(rest);
        }
        if !done.warnings.is_empty() {
            out["warnings"] = json!(done.warnings);
        }
    }
    Ok(out)
}

fn ramp_angle(p: &Value) -> String {
    expr(p, "ramp_angle").map(Expr::into_string).unwrap_or_else(|| "3 deg".into())
}

fn stock_to_leave(p: &Value) -> String {
    expr(p, "stock_to_leave").map(Expr::into_string).unwrap_or_else(|| mm(0.0))
}

fn op_face(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.face";
    let stepover = expr(p, "stepover");
    let inside = limit_param(p, cmd)?;
    let margin = match p.get("margin") {
        Some(v) if !v.is_null() => Some(margin_param(s, p, cmd)?),
        _ => None,
    };
    add_op(s, p, cmd, "Face", |tool| CamOperationKind::Face {
        stepover: stepover.map(Expr::into_string).unwrap_or_else(|| mm(tool.stepover.unwrap_or(tool.diameter * 0.5))),
        inside,
        margin,
    })
}

/// Whether a facing operation's tool stays inside its boundary (`limit`: over|inside; default over).
fn limit_param(p: &Value, cmd: &str) -> Result<bool> {
    match (p.get("limit"), str_(p, "limit").map(|k| k.trim().to_ascii_lowercase()).as_deref()) {
        (None, _) | (_, Some("over")) => Ok(false),
        (_, Some("inside")) => Ok(true),
        _ => Err(bad(cmd, "`limit` must be over or inside")),
    }
}

/// How far inside or over its boundary a facing operation cuts: a length of 0 or more.
fn margin_param(s: &Session, p: &Value, cmd: &str) -> Result<String> {
    let e = req_expr(cmd, p, "margin")?;
    if length(s, cmd, "margin", &e)? >= 0.0 { Ok(e.into_string()) } else { Err(bad(cmd, "`margin` must be 0 or more")) }
}

/// The box a facing operation covers when no sketch or faces are given (`boundary`: stock|part; default stock).
fn boundary_param(p: &Value, cmd: &str) -> Result<CamGeometry> {
    match (p.get("boundary"), str_(p, "boundary").map(|k| k.trim().to_ascii_lowercase()).as_deref()) {
        (None, _) | (_, Some("stock")) => Ok(CamGeometry::Stock),
        (_, Some("part" | "body" | "bodies")) => Ok(CamGeometry::Part),
        _ => Err(bad(cmd, "`boundary` must be stock or part (or give `sketch` or `faces`)")),
    }
}

fn side_param(p: &Value, cmd: &str) -> Result<Side> {
    match (p.get("side"), str_(p, "side").map(|k| k.trim().to_ascii_lowercase()).as_deref()) {
        (None, _) | (_, Some("outside")) => Ok(Side::Outside),
        (_, Some("inside")) => Ok(Side::Inside),
        (_, Some("on")) => Ok(Side::On),
        _ => Err(bad(cmd, "`side` must be outside, inside or on")),
    }
}

fn op_contour(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.contour";
    let side = side_param(p, cmd)?;
    let kind =
        CamOperationKind::Contour { side, climb: bool_(p, "climb").unwrap_or(true), stock_to_leave: stock_to_leave(p), ramp_angle: ramp_angle(p) };
    add_op(s, p, cmd, "Contour", |_| kind)
}

fn op_pocket(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.pocket";
    let (stepover, climb, leave, ramp) = (expr(p, "stepover"), bool_(p, "climb").unwrap_or(true), stock_to_leave(p), ramp_angle(p));
    add_op(s, p, cmd, "Pocket", |tool| CamOperationKind::Pocket {
        stepover: stepover.map(Expr::into_string).unwrap_or_else(|| mm(tool.stepover.unwrap_or(tool.diameter * 0.4))),
        climb,
        stock_to_leave: leave,
        ramp_angle: ramp,
    })
}

/// A plain number (a feed, a count) as an expression.
fn number_expr(v: f64) -> Expr {
    Expr::new(format!("{}", (v * 1e6).round() / 1e6))
}

/// An engagement-driven clearing. Its parameters are stored as expressions and only checked here:
/// working out the path is left to `cam.list` and `cam.toolpath`, which run off the window thread,
/// because planning a part-sized pocket takes the generator tens of seconds.
fn op_engagement_driven(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.engagement_driven";
    // A key given as `null` is left out; one that is not an expression at all is refused, not
    // ignored, so a misspelt value cannot silently fall back to a default.
    let own = |k: &str| -> Result<Option<Expr>> {
        match p.get(k) {
            Some(v) if !v.is_null() => req_expr(cmd, p, k).map(Some),
            _ => Ok(None),
        }
    };
    let (max_arc, min_cut) = (own("max_arc")?, own("min_cut")?);
    let (wall_allowance, floor_allowance, tolerance) = (own("wall_allowance")?, own("floor_allowance")?, own("tolerance")?);
    let (max_steps, max_feed, ramp) = (own("max_steps")?, own("max_feed")?, own("ramp_angle")?);
    let climb = match p.get("climb") {
        None | Some(Value::Null) => true,
        Some(_) => bool_(p, "climb").ok_or_else(|| bad(cmd, "`climb` must be true or false"))?,
    };
    add_op_with(s, p, cmd, "Engagement", AddPath::Check, |tool| CamOperationKind::EngagementDriven {
        max_arc: max_arc.unwrap_or_else(|| "90 deg".into()),
        min_cut: min_cut.unwrap_or_else(|| mm(tool.diameter * 0.1).into()),
        wall_allowance: wall_allowance.unwrap_or_else(|| mm(0.0).into()),
        floor_allowance: floor_allowance.unwrap_or_else(|| mm(0.0).into()),
        tolerance: tolerance.unwrap_or_else(|| mm(TOLERANCE).into()),
        climb,
        max_steps: max_steps.unwrap_or_else(|| number_expr(5000.0)),
        max_feed: max_feed.unwrap_or_else(|| number_expr(num(p, "feed").or(tool.feed).unwrap_or(1.0))),
        ramp_angle: ramp.unwrap_or_else(|| "3 deg".into()),
    })
}

fn op_drill(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.drill";
    let dwell = match p.get("dwell") {
        Some(_) => num(p, "dwell").filter(|d| (0.0..=3600.0).contains(d)).ok_or_else(|| bad(cmd, "`dwell` must be 0 to 3600 seconds"))?,
        None => 0.0,
    };
    let peck = expr(p, "peck").map(Expr::into_string);
    add_op(s, p, cmd, "Drill", |_| CamOperationKind::Drill { peck, dwell })
}

fn op_vcarve(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.vcarve";
    let depth_limit = req_expr(cmd, p, "depth_limit")?;
    if length(s, cmd, "depth_limit", &depth_limit)? <= 0.0 {
        return Err(bad(cmd, "`depth_limit` must be above 0"));
    }
    let step = expr(p, "step");
    add_op(s, p, cmd, "V-Carve", |_| CamOperationKind::VCarve {
        depth_limit,
        step,
        clearance_tool: None,
        clearance_stock: Expr::new(mm(0.0)),
        clearance_stepover: None,
        clearance_stepdown: None,
        inlay: InlayMode::None,
        gap: None,
    })
}

fn op_position(setup: &Setup, k: &str) -> Option<usize> {
    setup.operations.iter().position(|o| o.id.to_string() == k).or_else(|| setup.operations.iter().position(|o| o.name.eq_ignore_ascii_case(k)))
}

/// Changes the inputs of an operation that are given; the change is kept only if the operation can still be cut.
fn op_edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.edit";
    let k = key(p, "op").ok_or_else(|| bad(cmd, "`op` is required"))?;
    let si = setup_index(s, p, cmd)?;
    let setup = s.doc.manufacture.setups.get(si).ok_or_else(|| bad(cmd, "no such setup"))?.clone();
    let oi = op_position(&setup, &k).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?;
    let mut op = setup.operations.get(oi).cloned().ok_or_else(|| bad(cmd, "no such operation"))?;
    let positive = |k: &str| num(p, k).filter(|v| *v > 0.0 && *v <= 1.0e6).ok_or_else(|| bad(cmd, format!("`{k}` must be above 0")));
    let has = |k: &str| p.get(k).is_some();
    // An expression checked now, so that a bad one names its input.
    let checked = |k: &str, kind: Kind| -> Result<String> {
        let e = req_expr(cmd, p, k)?;
        s.doc.eval(&e, kind).map_err(|err| bad(cmd, format!("{k}: {err}")))?;
        Ok(e.into_string())
    };
    // `null` puts an optional expression back to automatic.
    let optional =
        |k: &str| -> Result<Option<String>> { if p.get(k).is_some_and(Value::is_null) { Ok(None) } else { checked(k, Kind::Length).map(Some) } };
    if let Some(n) = name_param(p, cmd)? {
        if setup.operations.iter().enumerate().any(|(i, o)| i != oi && o.name.eq_ignore_ascii_case(&n)) {
            return Err(bad(cmd, format!("the setup already has an operation `{n}`")));
        }
        op.name = n;
    }
    if has("tool") {
        let number = p.get("tool").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`tool` must be a tool number"))?;
        op.tool = s
            .doc
            .manufacture
            .tools
            .iter()
            .find(|t| u64::from(t.number) == number)
            .map(|t| t.number)
            .ok_or_else(|| bad(cmd, format!("no tool {number}")))?;
    }
    if has("spindle_rpm") {
        op.spindle_rpm = positive("spindle_rpm")?;
    }
    if has("feed") {
        op.cut_feed = positive("feed")?;
    }
    if has("plunge_feed") {
        op.plunge_feed = positive("plunge_feed")?;
    }
    if has("coolant") {
        op.coolant = bool_(p, "coolant").ok_or_else(|| bad(cmd, "`coolant` must be true or false"))?;
    }
    if has("stepdown") {
        op.stepdown = checked("stepdown", Kind::Length)?;
    }
    for (k, slot) in [("clearance", &mut op.clearance), ("retract", &mut op.retract), ("top", &mut op.top), ("bottom", &mut op.bottom)] {
        if has(k) {
            *slot = optional(k)?;
        }
    }
    match (p.get("faces"), p.get("sketch")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give either `sketch` or `faces`, not both")),
        (Some(faces), None) => op.geometry = CamGeometry::Faces { faces: faces_param(s, faces, cmd)? },
        (None, Some(sketch)) => {
            op.geometry = CamGeometry::Sketch {
                sketch: super::features::sketch_id(s, Some(sketch), cmd, "sketch")?,
                profiles: super::features::profiles(p, cmd)?,
            }
        }
        (None, None) => {
            if p.get("boundary").is_some() {
                if !matches!(op.kind, CamOperationKind::Face { .. }) {
                    return Err(bad(cmd, format!("a {} operation has no `boundary`", op.kind.label())));
                }
                op.geometry = boundary_param(p, cmd)?;
            }
        }
    }
    let unknown = |k: &str| bad(cmd, format!("a {} operation has no `{k}`", op.kind.label()));
    let mut kind = op.kind.clone();
    for k in [
        "stepover",
        "side",
        "climb",
        "stock_to_leave",
        "ramp_angle",
        "peck",
        "dwell",
        "limit",
        "margin",
        "depth_limit",
        "step",
        "max_arc",
        "min_cut",
        "wall_allowance",
        "floor_allowance",
        "tolerance",
        "max_steps",
        "max_feed",
    ] {
        if !has(k) {
            continue;
        }
        match (&mut kind, k) {
            (CamOperationKind::Face { stepover, .. } | CamOperationKind::Pocket { stepover, .. }, "stepover") => {
                *stepover = checked(k, Kind::Length)?
            }
            (CamOperationKind::Face { inside, .. }, "limit") => *inside = limit_param(p, cmd)?,
            (CamOperationKind::Face { margin, .. }, "margin") => {
                *margin = if p.get(k).is_some_and(Value::is_null) { None } else { Some(margin_param(s, p, cmd)?) }
            }
            (CamOperationKind::Contour { side, .. }, "side") => *side = side_param(p, cmd)?,
            (
                CamOperationKind::Contour { climb, .. } | CamOperationKind::Pocket { climb, .. } | CamOperationKind::EngagementDriven { climb, .. },
                "climb",
            ) => *climb = bool_(p, k).ok_or_else(|| bad(cmd, "`climb` must be true or false"))?,
            (CamOperationKind::Contour { stock_to_leave, .. } | CamOperationKind::Pocket { stock_to_leave, .. }, "stock_to_leave") => {
                *stock_to_leave = checked(k, Kind::Length)?
            }
            (CamOperationKind::Contour { ramp_angle, .. } | CamOperationKind::Pocket { ramp_angle, .. }, "ramp_angle") => {
                *ramp_angle = checked(k, Kind::Angle)?
            }
            (CamOperationKind::EngagementDriven { ramp_angle, .. }, "ramp_angle") => *ramp_angle = checked(k, Kind::Angle)?.into(),
            (CamOperationKind::EngagementDriven { max_arc, .. }, "max_arc") => *max_arc = checked(k, Kind::Angle)?.into(),
            (CamOperationKind::EngagementDriven { min_cut, .. }, "min_cut") => *min_cut = checked(k, Kind::Length)?.into(),
            (CamOperationKind::EngagementDriven { wall_allowance, .. }, "wall_allowance") => *wall_allowance = checked(k, Kind::Length)?.into(),
            (CamOperationKind::EngagementDriven { floor_allowance, .. }, "floor_allowance") => *floor_allowance = checked(k, Kind::Length)?.into(),
            (CamOperationKind::EngagementDriven { tolerance, .. }, "tolerance") => *tolerance = checked(k, Kind::Length)?.into(),
            (CamOperationKind::EngagementDriven { max_steps, .. }, "max_steps") => *max_steps = checked(k, Kind::Unitless)?.into(),
            (CamOperationKind::EngagementDriven { max_feed, .. }, "max_feed") => *max_feed = checked(k, Kind::Unitless)?.into(),
            (CamOperationKind::Drill { peck, .. }, "peck") => *peck = optional(k)?,
            (CamOperationKind::Drill { dwell, .. }, "dwell") => {
                *dwell = num(p, k).filter(|d| (0.0..=3600.0).contains(d)).ok_or_else(|| bad(cmd, "`dwell` must be 0 to 3600 seconds"))?
            }
            (CamOperationKind::VCarve { depth_limit, .. }, "depth_limit") => *depth_limit = checked(k, Kind::Length)?.into(),
            (CamOperationKind::VCarve { step, .. }, "step") => {
                *step = if p.get(k).is_some_and(Value::is_null) { None } else { Some(checked(k, Kind::Length)?.into()) }
            }
            _ => return Err(unknown(k)),
        }
    }
    op.kind = kind;
    // The engagement-driven plan is slow: editing its parameters checks them and the tool fit and
    // leaves the path to the reads, as creating it does.
    let mut out = if matches!(op.kind, CamOperationKind::EngagementDriven { .. }) {
        check_engagement(s, &setup, &op).map_err(|e| bad(cmd, e.to_string()))?;
        json!({})
    } else {
        let path = build(s, &setup, &op).map_err(|e| bad(cmd, e.to_string()))?;
        stats_json(&path)
    };
    let (id, name) = (op.id, op.name.clone());
    if let Some(slot) = s.doc_mut().manufacture.setups.get_mut(si).and_then(|x| x.operations.get_mut(oi)) {
        *slot = op;
    }
    out["operation"] = json!(id);
    out["name"] = json!(name);
    out["setup"] = json!(setup.id);
    Ok(out)
}

/// Operations are cut in their setup's order; this moves one within it.
fn op_move(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.move";
    let k = key(p, "op").ok_or_else(|| bad(cmd, "`op` is required"))?;
    let si = setup_index(s, p, cmd)?;
    let setup = s.doc.manufacture.setups.get(si).ok_or_else(|| bad(cmd, "no such setup"))?;
    let from = op_position(setup, &k).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?;
    let last = setup.operations.len().saturating_sub(1) as i64;
    let to = match (p.get("to").and_then(Value::as_i64), p.get("by").and_then(Value::as_i64)) {
        (Some(to), None) => to,
        (None, Some(by)) => (from as i64).saturating_add(by),
        _ => return Err(bad(cmd, "give `to` (a position) or `by` (a number of places), as whole numbers")),
    }
    .clamp(0, last) as usize;
    let Some(setup) = s.doc_mut().manufacture.setups.get_mut(si) else { return Err(bad(cmd, "no such setup")) };
    let op = setup.operations.remove(from);
    setup.operations.insert(to.min(setup.operations.len()), op);
    Ok(json!({ "order": setup.operations.iter().map(|o| o.name.clone()).collect::<Vec<_>>() }))
}

fn op_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.remove";
    let k = key(p, "op").ok_or_else(|| bad(cmd, "`op` is required"))?;
    let si = setup_index(s, p, cmd)?;
    let oi = s.doc.manufacture.setups.get(si).and_then(|x| op_position(x, &k)).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?;
    let removed = s.doc_mut().manufacture.setups.get_mut(si).map(|x| x.operations.remove(oi));
    Ok(json!({ "removed": removed.map(|o| o.id) }))
}

/// Copies an operation, with a new id and name, right after the original.
fn op_copy(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.copy";
    let k = key(p, "op").ok_or_else(|| bad(cmd, "`op` is required"))?;
    let si = setup_index(s, p, cmd)?;
    let setup = s.doc.manufacture.setups.get(si).ok_or_else(|| bad(cmd, "no such setup"))?.clone();
    let oi = op_position(&setup, &k).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?;
    let mut op = setup.operations.get(oi).cloned().ok_or_else(|| bad(cmd, "no such operation"))?;
    if setup.operations.len() >= MAX_OPERATIONS {
        return Err(bad(cmd, "the setup has too many operations"));
    }
    op.name = match name_param(p, cmd)? {
        Some(n) => {
            if setup.operations.iter().any(|o| o.name.eq_ignore_ascii_case(&n)) {
                return Err(bad(cmd, format!("the setup already has an operation `{n}`")));
            }
            n
        }
        None => {
            let base = format!("{} copy", op.name);
            (0..)
                .map(|n| if n == 0 { base.clone() } else { format!("{base} {n}") })
                .find(|n| !setup.operations.iter().any(|o| o.name.eq_ignore_ascii_case(n)))
                .ok_or_else(|| bad(cmd, "the setup has too many operations"))?
        }
    };
    op.id = next_id(s);
    // The copy must still be cuttable: the geometry may have changed since the original was made.
    let built = build_report(s, &setup, &op).map_err(|e| bad(cmd, e.to_string()))?;
    let (id, name) = (op.id, op.name.clone());
    if let Some(target) = s.doc_mut().manufacture.setups.get_mut(si) {
        target.operations.insert(oi + 1, op);
    }
    let mut out = stats_json(&built.path);
    out["operation"] = json!(id);
    out["name"] = json!(name);
    out["setup"] = json!(setup.id);
    if !built.warnings.is_empty() {
        out["warnings"] = json!(built.warnings);
    }
    Ok(out)
}

fn op_set_enabled(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.op.set_enabled";
    let k = key(p, "op").ok_or_else(|| bad(cmd, "`op` is required"))?;
    let enabled = p.get("enabled").and_then(Value::as_bool).ok_or_else(|| bad(cmd, "`enabled` must be a boolean"))?;
    let si = setup_index(s, p, cmd)?;
    let oi = s.doc.manufacture.setups.get(si).and_then(|x| op_position(x, &k)).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?;
    let op = s
        .doc_mut()
        .manufacture
        .setups
        .get_mut(si)
        .and_then(|setup| setup.operations.get_mut(oi))
        .ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?;
    op.disabled = !enabled;
    Ok(json!(OpSetEnabledResult { operation: op.id, name: op.name.clone(), enabled }))
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let m = &s.doc.manufacture;
    let setups: Vec<Value> = m
        .setups
        .iter()
        .map(|setup| {
            let ops: Vec<Value> = setup
                .operations
                .iter()
                .map(|op| {
                    let mut v = json!(op);
                    // The kind's own inputs (stepover, side…) beside its name.
                    v["inputs"] = v["kind"].take();
                    v["kind"] = json!(op.kind.label());
                    match build_report(s, setup, op) {
                        Ok(out) => {
                            v["toolpath"] = stats_json(&out.path);
                            v["heights"] = json!(out.heights);
                            if let Some(rest) = out.rest_area {
                                v["rest_area"] = json!(rest);
                            }
                            if !out.warnings.is_empty() {
                                v["warnings"] = json!(out.warnings);
                            }
                        }
                        Err(e) => v["error"] = json!(e.to_string()),
                    }
                    v
                })
                .collect();
            let mut v = json!({"id": setup.id, "name": setup.name, "axis": setup.axis, "origin": setup.origin, "stock": setup.stock,
                "post": setup.post, "operations": ops});
            // Worked out against the model: the work frame in the world, and the boxes in work coordinates.
            match resolve(s, setup) {
                Ok(at) => {
                    let boxed = |b: Option<Box3>| b.map(|(min, max)| json!({"min": min, "max": max}));
                    v["frame"] = at.frame.json();
                    v["stock_box"] = json!(boxed(at.stock));
                    v["part_box"] = json!(boxed(at.part));
                }
                Err(e) => v["error"] = json!(e),
            }
            v
        })
        .collect();
    Ok(json!({ "tools": m.tools.iter().map(tool_json).collect::<Vec<_>>(), "setups": setups, "posts": Post::BUILTIN }))
}

fn toolpath(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.toolpath";
    let setup = setup(s, p, cmd)?;
    let only = match key(p, "op") {
        Some(k) => Some(op_position(setup, &k).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?),
        None => None,
    };
    let with_points = bool_(p, "points").unwrap_or(true);
    let at = resolve(s, setup).map_err(|e| bad(cmd, e))?;
    let mut out = Vec::new();
    for (i, op) in setup.operations.iter().enumerate() {
        if only.map_or(op.disabled, |o| o != i) {
            continue;
        }
        let built = build_in(s, &at, op)?;
        let path = &built.path;
        let mut v = stats_json(path);
        v["heights"] = json!(built.heights);
        v["id"] = json!(op.id);
        v["name"] = json!(op.name);
        v["kind"] = json!(op.kind.label());
        v["tool"] = json!(op.tool);
        if op.disabled {
            v["disabled"] = json!(true);
        }
        if let Some(rest) = built.rest_area {
            v["rest_area"] = json!(rest);
        }
        if !built.warnings.is_empty() {
            v["warnings"] = json!(built.warnings);
        }
        if with_points {
            let points = path.points(TOLERANCE);
            if points.len() > MAX_POINTS {
                v["points_omitted"] = json!(points.len());
            } else {
                v["points"] = points
                    .iter()
                    .map(|(q, cutting)| {
                        let w = at.frame.world(*q);
                        json!([w.x, w.y, w.z, cutting])
                    })
                    .collect();
            }
        }
        out.push(v);
    }
    Ok(json!({ "setup": setup.id, "operations": out }))
}

/// Most exact ray casts when the bodies are sampled for the comparison: a stock column against
/// a body is one, and each is a B-rep query.
const MAX_PART_WORK: u64 = 500_000;

/// The engaged arc of every cutting move of an operation, against the material it still has to
/// cut: exact at each sample (see `solidcraft_cam::engagement`), sampled along each move.
fn engagement_check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.engagement";
    let setup = setup(s, p, cmd)?;
    if setup.operations.is_empty() {
        return Err(bad(cmd, format!("setup `{}` has no operation", setup.name)));
    }
    let only = match key(p, "op") {
        Some(k) => Some(op_position(setup, &k).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?),
        None => None,
    };
    let limit = match expr(p, "limit") {
        Some(e) => s.doc.eval(&e, Kind::Angle).map_err(|e| bad(cmd, format!("limit: {e}")))?,
        None => std::f64::consts::FRAC_PI_2,
    };
    let step = expr(p, "step");
    let max_samples = match num(p, "samples") {
        Some(v) if v.fract() == 0.0 && (1.0..=cam::MAX_SAMPLES as f64).contains(&v) => v as usize,
        Some(_) => return Err(bad(cmd, format!("`samples` must be a whole number from 1 to {}", cam::MAX_SAMPLES))),
        None => 20_000,
    };
    let with_moves = bool_(p, "moves").unwrap_or(true);
    let at = resolve(s, setup).map_err(|e| bad(cmd, e))?;
    let mut operations = Vec::new();
    for (i, op) in setup.operations.iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let fail = |why: String| EngineError::Other(format!("operation `{}`: {why}", op.name));
        let tool = s.doc.manufacture.tool(op.tool).cloned().ok_or_else(|| fail(format!("there is no tool {} in the library", op.tool)))?;
        let path = build_in(s, &at, op)?.path;
        let material = engagement_material(s, &at, op, &tool)?;
        let step = match &step {
            Some(e) => s.doc.eval(e, Kind::Length).map_err(|e| bad(cmd, format!("step: {e}")))?,
            None => (tool.radius() * 0.5).clamp(0.05, 5.0),
        };
        let report = cam::engagement(&material, &tool, &path, &cam::EngagementParams { limit, step, max_samples, rpm: Some(op.spindle_rpm) })
            .map_err(cam_error)?;
        let moves = report
            .moves
            .iter()
            .map(|m| {
                let w = at.frame.world(m.at);
                MoveEngagementReply {
                    index: m.index,
                    kind: match m.kind {
                        cam::MoveKind::Cut => "cut",
                        cam::MoveKind::Plunge => "plunge",
                        cam::MoveKind::Ramp => "ramp",
                    }
                    .to_string(),
                    samples: m.samples,
                    max_arc_deg: m.max_arc.to_degrees(),
                    max_depth: m.max_depth,
                    max_chip: m.max_chip,
                    at: [w.x, w.y, w.z],
                    over: m.over,
                }
            })
            .collect();
        operations.push(OperationEngagementReply {
            id: op.id,
            name: op.name.clone(),
            kind: op.kind.label().to_string(),
            tool: op.tool,
            cut_moves: report.cut_moves,
            samples: report.samples,
            max_arc_deg: report.max_arc.to_degrees(),
            max_depth: cam::radial_depth(report.max_arc, tool.radius()),
            over_limit: report.over_limit,
            moves: if with_moves { moves } else { Vec::new() },
        });
    }
    let result = CamEngagementResult { setup: setup.id, checked: "engagement-checked".into(), limit_deg: limit.to_degrees(), operations };
    serde_json::to_value(result).map_err(|e| EngineError::Other(e.to_string()))
}

/// The material an operation leaves to cut: the area its profiles enclose, holes as islands.
///
/// A pocket and an inside contour cut that area itself, and facing cuts the rectangle round it,
/// so all three can be measured. A contour outside its profiles and a drill cut material on the
/// other side of the profiles, which this analysis does not model yet.
fn engagement_material(s: &Session, at: &Resolved, op: &CamOperation, tool: &Tool) -> Result<Vec<Region2>> {
    let fail = |why: String| EngineError::Other(format!("operation `{}`: {why}", op.name));
    let outside = fail(
        "engagement is measured on pockets, on contours inside their profiles and on facing; a contour outside its profiles or a drill cuts material outside them".into(),
    );
    if matches!(op.kind, CamOperationKind::Contour { side: Side::Outside | Side::On, .. } | CamOperationKind::Drill { .. }) {
        return Err(outside);
    }
    let mut g = geometry(s, at, &op.geometry).map_err(fail)?;
    keep_cut_regions(&mut g, op);
    let CamOperationKind::Face { inside, margin, .. } = &op.kind else {
        return Ok(g.regions);
    };
    let (mut min, mut max) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for q in g.regions.iter().flat_map(|r| r.outer.polyline(TOLERANCE)) {
        (min, max) = (Vec2::new(min.x.min(q.x), min.y.min(q.y)), Vec2::new(max.x.max(q.x), max.y.max(q.y)));
    }
    let margin = match margin {
        Some(e) => s.doc.eval(e, Kind::Length).map_err(|e| fail(format!("margin: {e}")))?,
        None if *inside => 0.0,
        None => tool.radius(),
    };
    let grow = if *inside { -margin } else { margin };
    let (lo, hi) = (Vec2::new(min.x - grow, min.y - grow), Vec2::new(max.x + grow, max.y + grow));
    Ok(vec![Region2 {
        outer: Loop2::polygon(&[Vec2::new(lo.x, lo.y), Vec2::new(hi.x, lo.y), Vec2::new(hi.x, hi.y), Vec2::new(lo.x, hi.y)]),
        holes: Vec::new(),
    }])
}

fn simulate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.simulate";
    let setup = setup(s, p, cmd)?;
    if setup.operations.iter().all(|op| op.disabled) {
        return Err(bad(cmd, format!("setup `{}` has no enabled operation", setup.name)));
    }
    let at = resolve(s, setup).map_err(|e| bad(cmd, e))?;
    let state = s.model.state();
    let bodies: Vec<_> = state.bodies.iter().collect();
    let (min, max) = match p.get("stock") {
        Some(v) => {
            let corner = |k: &str| v.get(k).and_then(vec3).ok_or_else(|| bad(cmd, "`stock` must be {min: [x, y, z], max: [x, y, z]}"));
            (corner("min")?, corner("max")?)
        }
        None => at.stock.ok_or_else(|| bad(cmd, "there is no body to take the stock from; give `stock`"))?,
    };
    let cell = match p.get("cell") {
        Some(_) => num(p, "cell").filter(|c| *c > 0.0).ok_or_else(|| bad(cmd, "`cell` must be above 0"))?,
        None => ((max.x - min.x).max(max.y - min.y) / 300.0).max(0.02),
    };
    let mut stock = cam::HeightField::block(min, max, cell).map_err(|e| bad(cmd, e.to_string()))?;
    let mut ops = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut removed = 0.0;
    for op in setup.operations.iter().filter(|op| !op.disabled) {
        let built = build_in(s, &at, op)?;
        let path = &built.path;
        let tool = s.doc.manufacture.tool(op.tool).ok_or_else(|| bad(cmd, format!("no tool {}", op.tool)))?;
        let report = cam::simulate(&mut stock, path, tool).map_err(cam_error)?;
        removed += report.removed_volume;
        let mut own: Vec<String> = built.warnings.clone();
        if report.rapid_collisions > 0 {
            own.push(format!("{} rapid move(s) run into material", report.rapid_collisions));
        }
        if report.max_engagement > tool.flute_length + 1e-6 {
            own.push(format!("the tool is buried {:.2} mm deep but its flutes are {:.2} mm long", report.max_engagement, tool.flute_length));
        }
        warnings.extend(own.iter().map(|w| format!("{}: {w}", op.name)));
        ops.push(json!({"id": op.id, "name": op.name, "removed_volume": report.removed_volume, "rapid_collisions": report.rapid_collisions,
            "max_engagement": report.max_engagement, "flute_length": tool.flute_length, "warnings": own}));
    }
    let mut out = json!({"setup": setup.id, "cell": cell, "columns": [stock.nx, stock.ny], "operations": ops, "removed_volume": removed});
    // The bodies seen from above, on the stock's columns.
    let mut deviation: Option<Vec<f64>> = None;
    if bodies.is_empty() {
        warnings.push("there is no body to compare the result with".into());
    } else if (bodies.len() as u64).saturating_mul((stock.nx * stock.ny) as u64) > MAX_PART_WORK {
        warnings.push("the bodies are too detailed to compare at this cell size; use a larger `cell`".into());
    } else {
        let mut part = stock.clone();
        let above = max.z + 1.0;
        for j in 0..part.ny {
            for i in 0..part.nx {
                let c = part.centre(i, j);
                let from = at.frame.world(Vec3::new(c.x, c.y, above));
                let top = bodies.iter().filter_map(|b| b.body.raycast_face(from, -at.frame.z)).map(|(t, _)| above - t).fold(part.floor, f64::max);
                if let Some(z) = part.z.get_mut(j * part.nx + i) {
                    *z = top;
                }
            }
        }
        let c = cam::compare(&stock, &part).map_err(cam_error)?;
        // A column's width of error is expected at walls; less than that is not reported.
        if c.max_gouge > 1e-3 {
            warnings.push(format!("the program cuts up to {:.3} mm into the part, over {:.1} mm²", c.max_gouge, c.gouge_area));
        }
        out["max_gouge"] = json!(c.max_gouge);
        out["gouge_area"] = json!(c.gouge_area);
        out["max_leftover"] = json!(c.max_leftover);
        out["leftover_volume"] = json!(c.leftover_volume);
        deviation = Some(cam::deviations(&stock, &part).map_err(cam_error)?);
    }
    if bool_(p, "field").unwrap_or(false) {
        // Columns in work coordinates, with the frame that puts them in the world; `deviation`
        // per column: below 0 cut into the part, above 0 left on it.
        out["field"] = json!({
            "frame": at.frame.json(),
            "origin": [stock.origin.x, stock.origin.y],
            "cell": stock.cell,
            "nx": stock.nx,
            "ny": stock.ny,
            "floor": stock.floor,
            "z": stock.z,
            "deviation": deviation,
        });
    }
    out["warnings"] = json!(warnings);
    Ok(out)
}

fn post(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "cam.post";
    let setup = setup(s, p, cmd)?;
    let post = match p.get("post") {
        None => Post::builtin(&setup.post).ok_or_else(|| bad(cmd, format!("the setup's post `{}` is not known to this build", setup.post)))?,
        Some(Value::String(n)) => Post::builtin(n).ok_or_else(|| bad(cmd, format!("unknown post `{n}` (known: {})", Post::BUILTIN.join(", "))))?,
        Some(v @ Value::Object(_)) => serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("post definition: {e}")))?,
        Some(_) => return Err(bad(cmd, "`post` must be a post name or a post definition object")),
    };
    // One operation on its own, or the setup's whole program.
    let only = match key(p, "op") {
        Some(k) => Some(op_position(setup, &k).ok_or_else(|| bad(cmd, format!("no operation `{k}`")))?),
        None => None,
    };
    let name = match only.and_then(|i| setup.operations.get(i)) {
        Some(op) if op.disabled => return Err(bad(cmd, format!("operation `{}` is disabled", op.name))),
        Some(op) => format!("{} {} {}", s.doc.name, setup.name, op.name),
        None if setup.operations.iter().all(|op| op.disabled) => {
            return Err(bad(cmd, format!("setup `{}` has no enabled operation", setup.name)));
        }
        None => format!("{} {}", s.doc.name, setup.name),
    };
    let mut program = cam::Program { name, operations: Vec::new() };
    let mut minutes = 0.0;
    let at = resolve(s, setup).map_err(|e| bad(cmd, e))?;
    let mut all_warnings: Vec<String> = Vec::new();
    for (_, op) in setup.operations.iter().enumerate().filter(|(i, op)| !op.disabled && only.is_none_or(|o| o == *i)) {
        let built = build_in(s, &at, op)?;
        minutes += built.path.stats().cut_minutes;
        all_warnings.extend(built.warnings.iter().map(|w| format!("{}: {w}", op.name)));
        let tool = s.doc.manufacture.tool(op.tool).cloned().ok_or_else(|| bad(cmd, format!("no tool {}", op.tool)))?;
        program.operations.push(cam::Operation { name: op.name.clone(), tool, spindle_rpm: op.spindle_rpm, coolant: op.coolant, path: built.path });
    }
    let text = cam::emit(&program, &post).map_err(cam_error)?;
    let mut out = json!({"lines": text.lines().count(), "extension": post.extension, "post": post.name, "cut_minutes": minutes});
    if !all_warnings.is_empty() {
        out["warnings"] = json!(all_warnings);
    }
    match str_(p, "path") {
        Some(path) => {
            solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
            out["path"] = json!(path);
        }
        None => out["gcode"] = json!(text),
    }
    Ok(out)
}

#[cfg(test)]
#[path = "cam_tests.rs"]
mod tests;

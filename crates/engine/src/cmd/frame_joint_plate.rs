//! Joint plates over frame members meeting at joints, and their checks (#21885).
use super::{CommandSpec, not_in_sketch};
use crate::params::bad;
use crate::schema::features::FeatureResult;
use crate::schema::joint_plate::{
    CheckLevel, Edges, FoundJoint, JointPlateCheck, JointPlateCheckParams, JointPlateChecks, JointPlateJoints, JointPlateJointsParams,
    JointPlateParams, Lines, Pattern, Sides,
};
use crate::schema::{Contract, TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::{Value, json};
use solidcraft_doc::{FeatureKind, gusset, joint_plate};
const CONTRACT: TypedContract<JointPlateParams> = TypedContract::new();
const CHECK_CONTRACT: TypedContract<JointPlateCheckParams> = TypedContract::new();
const JOINTS_CONTRACT: TypedContract<JointPlateJointsParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("frame.joint_plate", "Joint Plate", crate::checked!("frame.joint_plate", joint_plate_cmd))
        .contract(&CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .at("WELDMENTS", "CREATE")
        .icon("joint_plate")
        .enabled(not_in_sketch)
        .params("joints: [{face: {face:[x,y,z],body,index,path?} a planar face of a member, on the plate's side; members: [{body, reach?}] the 2–6 frame member bodies meeting there}] (1–64); reach: length along each member from the joint; fit_holes?: 1–60, fit each member's reach to that many holes instead; edges?: straight|arc (default straight); thickness: length; sides?: one|both (default one); cutback?: corner cut-back (default 0 mm); setback?: edge set-back (default 0 mm); lines?: none|one|two hole lines along each member (default none); pattern?: opposite|staggered (default opposite); hole_diameter? (default 22 mm), edge_distance? (default 30 mm), pitch? (default 60 mm), gauge? (default 55 mm), end_clearance? (default 30 mm): lengths. Members must be rectangular hollow sections. Makes `Joint plate`, `Joint plate (2)`… and a `Joint plate packer N` under each member whose face stops short of a plate. Common name/body_name fields supported."),
    CommandSpec::new("frame.joint_plate.check", "Joint Plate Checks", crate::checked!("frame.joint_plate.check", check))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&CHECK_CONTRACT)
        .output(output_schema_for::<JointPlateChecks>)
        .params("feature: a Joint Plate feature's id or name → checks: [{level: info|warn|error, text}]: what the layout changed or couldn't do, and the packers it adds. Changes nothing."),
    CommandSpec::new("frame.joint_plate.joints", "Joint Plate Joints", crate::checked!("frame.joint_plate.joints", joints))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&JOINTS_CONTRACT)
        .output(output_schema_for::<JointPlateJoints>)
        .params("face: {face:[x,y,z],body,index,path?} a planar face of a frame member → joints: [{members: [body]}]: every joint of 2–6 members of the frame in that face's plane (members within the picked member's depth of it), nearest the picked point first, each member a body `frame.joint_plate` takes. Changes nothing."),
];

fn joint_plate_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.joint_plate";
    let args: JointPlateParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let allowed = CONTRACT.allowed_keys();
    if let Some(key) = p.as_object().and_then(|object| object.keys().find(|key| !allowed.contains(key.as_str()))) {
        return Err(bad(cmd, format!("unknown parameter `{key}`")));
    }
    if !(1..=joint_plate::MAX_JOINTS).contains(&args.joints.len()) {
        return Err(bad(cmd, format!("a joint plate takes 1 to {} joints", joint_plate::MAX_JOINTS)));
    }
    if let Some(n) = args.fit_holes
        && !(1..=joint_plate::MAX_HOLES_PER_RUN).contains(&n)
    {
        return Err(bad(cmd, format!("`fit_holes` must be 1 to {}", joint_plate::MAX_HOLES_PER_RUN)));
    }
    if args.joints.iter().any(|j| !(2..=joint_plate::MAX_MEMBERS).contains(&j.members.len())) {
        return Err(bad(cmd, format!("a joint takes 2 to {} members", joint_plate::MAX_MEMBERS)));
    }
    let mut joints = Vec::with_capacity(args.joints.len());
    // Each joint's members as a set, to refuse one joint listed twice.
    let mut seen: Vec<Vec<(u64, String)>> = Vec::with_capacity(args.joints.len());
    for joint in args.joints {
        let mut members = Vec::with_capacity(joint.members.len());
        for m in joint.members {
            let (feature, line) = super::frame::member_body(s, &m.body, cmd)?;
            let member = gusset::Member { feature: feature.into(), line };
            if members.iter().any(|j: &joint_plate::JointMember| j.member == member) {
                return Err(bad(cmd, format!("`{}` is listed twice in one joint", m.body.trim())));
            }
            members.push(joint_plate::JointMember { member, reach: m.reach.map(|r| r.0) });
        }
        let mut set: Vec<_> = members.iter().map(|m| (m.member.feature.0, m.member.line.clone())).collect();
        set.sort();
        if seen.contains(&set) {
            return Err(bad(cmd, "the same joint is listed twice"));
        }
        seen.push(set);
        let pick = joint.face;
        let mut value = json!({"face": pick.face.0, "body": pick.body, "index": pick.index});
        if let Some(path) = pick.path {
            value["path"] = json!(path);
        }
        let plane = super::sketch::face::capture(s, &value, cmd)?;
        super::sketch::face::capture_positions(s, &plane)?;
        joints.push(joint_plate::Joint { plane, members });
    }
    let length = |e: Option<crate::schema::LengthExpr>, default: &str| e.map(|v| v.0).unwrap_or_else(|| default.into());
    let kind = FeatureKind::FrameJointPlate {
        joints,
        reach: args.reach.0,
        fit_holes: args.fit_holes,
        edges: match args.edges {
            Edges::Straight => joint_plate::Edges::Straight,
            Edges::Arc => joint_plate::Edges::Arc,
        },
        thickness: args.thickness.0,
        sides: match args.sides {
            Sides::One => joint_plate::Sides::One,
            Sides::Both => joint_plate::Sides::Both,
        },
        cutback: length(args.cutback, "0 mm"),
        setback: length(args.setback, "0 mm"),
        lines: match args.lines {
            Lines::None => joint_plate::Lines::None,
            Lines::One => joint_plate::Lines::One,
            Lines::Two => joint_plate::Lines::Two,
        },
        pattern: match args.pattern {
            Pattern::Opposite => joint_plate::Pattern::Opposite,
            Pattern::Staggered => joint_plate::Pattern::Staggered,
        },
        hole_diameter: length(args.hole_diameter, "22 mm"),
        edge_distance: length(args.edge_distance, "30 mm"),
        pitch: length(args.pitch, "60 mm"),
        gauge: length(args.gauge, "55 mm"),
        end_clearance: length(args.end_clearance, "30 mm"),
    };
    for (label, expr, kind) in kind.inputs() {
        super::features::check_expr(s, &expr, kind, cmd, label)?;
    }
    super::features::add_feature_in(s, p, kind, false)
}

/// The checks of a joint plate, read from the state before it: nothing is built or changed.
fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.joint_plate.check";
    let args: JointPlateCheckParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let id = s.doc.resolve_feature_name(&args.feature.0).map_err(|e| bad(cmd, e.to_string()))?.id;
    let f = s
        .doc
        .feature(id)
        .filter(|f| matches!(f.kind, FeatureKind::FrameJointPlate { .. }))
        .ok_or_else(|| bad(cmd, "`feature` must be a Joint Plate"))?;
    let checks = joint_plate::checks(&s.doc, &s.doc.evaluation_values(), f, &s.model.state_before(id))?
        .into_iter()
        .map(|c| JointPlateCheck {
            level: match c.level {
                joint_plate::Level::Info => CheckLevel::Info,
                joint_plate::Level::Warn => CheckLevel::Warn,
                joint_plate::Level::Error => CheckLevel::Error,
            },
            text: c.text,
        })
        .collect();
    serde_json::to_value(JointPlateChecks { checks }).map_err(|e| bad(cmd, e.to_string()))
}

/// The joints of the frame in a picked face's plane, as `frame.joint_plate`'s member bodies.
fn joints(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.joint_plate.joints";
    let allowed = JOINTS_CONTRACT.allowed_keys();
    if let Some(key) = p.as_object().and_then(|object| object.keys().find(|key| !allowed.contains(key.as_str()))) {
        return Err(bad(cmd, format!("unknown parameter `{key}`")));
    }
    let args: JointPlateJointsParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let pick = args.face;
    let mut value = json!({"face": pick.face.0, "body": pick.body, "index": pick.index});
    if let Some(path) = pick.path {
        value["path"] = json!(path);
    }
    let plane = super::sketch::face::capture(s, &value, cmd)?;
    let st = s.model.state();
    // A refusal is the pick's fault; kernel faults keep their kind.
    let found = joint_plate::joints_in_plane(&s.doc, &s.doc.evaluation_values(), &st, s.active_component, &plane).map_err(|e| match e {
        solidcraft_doc::DocError::Invalid(why) => bad(cmd, why),
        e => e.into(),
    })?;
    // Each member by its body's name, which `frame.joint_plate` finds the member by.
    let name = |m: &gusset::Member| joint_plate::line_body(&st, m.feature.0, &m.line).map(|b| b.name.clone());
    let joints = found.iter().map(|j| FoundJoint { members: j.iter().filter_map(name).collect() }).collect();
    serde_json::to_value(JointPlateJoints { joints }).map_err(|e| bad(cmd, e.to_string()))
}

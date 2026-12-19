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
use solidcraft_doc::joint_plate::Fixing;
use solidcraft_doc::joint_rules::{self, BoltGrade, EdgeGrade, Exc, HoleMaking, Mode, Preset, Set};
use solidcraft_doc::{FeatureKind, frame, gusset, joint_plate};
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
        .params("joints: [{face: {face:[x,y,z],body,index,path?} a planar face of a member, on the plate's side; members: [{body, reach?}] the 2–6 frame member bodies meeting there}] (1–64); reach: length along each member from the joint; fit_holes?: 1–60, fit each member's reach to that many holes instead; edges?: straight|arc (default straight); thickness: length; sides?: one|both (default one); cutback?: corner cut-back (default 0 mm); setback?: edge set-back (default 0 mm); lines?: none|one|two hole lines along each member (default none); pattern?: opposite|staggered (default opposite); hole_diameter? (default 22 mm), edge_distance? (default 30 mm), pitch? (default 60 mm), gauge? (default 55 mm), end_clearance? (default 30 mm): lengths; fixing?: bolt|rivet|setscrew|plug_weld (default bolt): a bolt goes through the plates and both member walls, a rivet through the plate and the near wall at the typed hole_diameter (required), a setscrew through the plate's clearance hole into the near wall tapped (with sides: both a rivet also goes through, and a setscrew also taps, the far wall under the far plate), a plug weld's hole (hole_diameter, the plug's Ø, required) through the plate only; thread?: a setscrew's thread without a rule set, required then, an ISO metric coarse size M3–M36 such as M12 (a setscrew also needs hole_diameter then); rules?: {set: none|eurocode (eurocode is a draft, not yet signed off against the standards), mode?: enforce|warn (default enforce: a value breaking a limit is refused; warn keeps it and marks it), preset?: minimum|typical|custom (default typical, the minimum × 1.25 up to a whole 5 mm; custom takes every spacing as given: all are required, but a plug weld's left out are the defaults above), bolt: M12|M14|M16|M18|M20|M22|M24|M27|M30|M36, bolt_grade?: 4.6|5.6|8.8|10.9 (default 8.8), exc?: exc1–exc4 (default exc2), edge_grade?: p1|p2|p3 (default p1), holes?: drilled|punched (default drilled), exposed?: bool (default true), steel?: s235|s275|s355|s420|s460 the members' steel (default s355), company?: {name, base: eurocode, edge_factor: 1–5, pitch_factor: 1–5, bolts: [M12…M36], thicknesses: [mm], punching: bool} (every field required; empty lists allow any) a company set, the base set only stricter, given in full; `set` must be its base}: with a set a bolt's or setscrew's hole is the bolt's normal round hole (hole_diameter is refused; a setscrew's thread is `bolt`, so `thread` is refused) and spacings left out come from the preset; a rivet or plug weld takes no `bolt` and no minimum or typical preset: a rivet's spacings are all required, a plug weld's left out are the defaults above. Members must be rectangular hollow sections. Makes `Joint plate`, `Joint plate (2)`… and a `Joint plate packer N` under each member whose face stops short of a plate. Common name/body_name fields supported."),
    CommandSpec::new("frame.joint_plate.check", "Joint Plate Checks", crate::checked!("frame.joint_plate.check", check))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&CHECK_CONTRACT)
        .output(output_schema_for::<JointPlateChecks>)
        .params("feature: a Joint Plate feature's id or name, or params: `frame.joint_plate`'s parameters (the plate they would make in the active component), one of them → checks: [{level: ok|info|warn|error, text, clause?, edition?, confidence?: checked|unconfirmed}]: the rule set's limits, met or broken, each with its clause, then what the layout changed or couldn't do, and the packers it adds. Changes nothing."),
    CommandSpec::new("frame.joint_plate.joints", "Joint Plate Joints", crate::checked!("frame.joint_plate.joints", joints))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&JOINTS_CONTRACT)
        .output(output_schema_for::<JointPlateJoints>)
        .params("face: {face:[x,y,z],body,index,path?} a planar face of a frame member → joints: [{members: [body]}]: every joint of 2–6 members of the frame in that face's plane (members within the picked member's depth of it), nearest the picked point first, each member a body `frame.joint_plate` takes. Changes nothing."),
];

fn joint_plate_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = plate_kind(s, p, "frame.joint_plate", true)?;
    super::features::add_feature_in(s, p, kind, false)
}

/// The joint plate `frame.joint_plate` makes of `p`, refused as `cmd`. `commit` takes in the
/// pending moves of the picked faces' parts, as making the plate does; a check leaves them.
fn plate_kind(s: &mut Session, p: &Value, cmd: &str, commit: bool) -> Result<FeatureKind> {
    let args: JointPlateParams = crate::schema::read(cmd, p)?;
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
        if commit {
            super::sketch::face::capture_positions(s, &plane)?;
        }
        joints.push(joint_plate::Joint { plane, members });
    }
    let length = |e: Option<crate::schema::LengthExpr>, default: &str| e.map(|v| v.0).unwrap_or_else(|| default.into());
    let staggered = matches!(args.pattern, Pattern::Staggered);
    // A company set tightens the set it names, so `set: none` with one is refused, not ignored.
    if let Some(r) = &args.rules
        && let Some(c) = &r.company
    {
        c.validate().map_err(|e| bad(cmd, format!("`rules.company`: {e}")))?;
        if c.base != r.set {
            return Err(bad(cmd, "`rules.set` must be the company set's `base` (`rules.company.base`)"));
        }
    }
    // Rulings 2–4: what holds the hole's size, and where a setscrew's thread comes from, depend
    // on the fixing and the rule set.
    let fixing = args.fixing;
    let what = match fixing {
        Fixing::Bolt => "a bolt",
        Fixing::Rivet => "a rivet",
        Fixing::Setscrew => "a setscrew",
        Fixing::PlugWeld => "a plug weld",
    };
    if args.thread.is_some() && fixing != Fixing::Setscrew {
        return Err(bad(cmd, format!("`thread` is for setscrews only: leave it out for {what}")));
    }
    let typed_hole = |hole: Option<crate::schema::LengthExpr>, of: &str| {
        hole.map(|h| h.0).ok_or_else(|| bad(cmd, format!("`hole_diameter` ({of}) is required for {what}")))
    };
    let (rules, hole, spacing) = match args.rules.filter(|r| r.set != Set::None) {
        None => match fixing {
            Fixing::Bolt => (None, length(args.hole_diameter, "22 mm"), None),
            Fixing::Setscrew if args.thread.is_none() => {
                return Err(bad(cmd, "`thread` is required for a setscrew without a rule set, such as M12"));
            }
            Fixing::Setscrew => (None, typed_hole(args.hole_diameter, "the plate's clearance hole")?, None),
            Fixing::Rivet => (None, typed_hole(args.hole_diameter, "the rivet hole")?, None),
            Fixing::PlugWeld => (None, typed_hole(args.hole_diameter, "the plug's diameter")?, None),
        },
        Some(r) => {
            let snapshot = match &r.company {
                Some(c) => joint_rules::resolve(c).map_err(|e| bad(cmd, format!("`rules.company`: {e}")))?,
                None => joint_rules::snapshot(r.set).ok_or_else(|| bad(cmd, "`rules.set` has no limits"))?,
            };
            let (bolt, preset, hole, spacing) = match fixing {
                Fixing::Bolt | Fixing::Setscrew => {
                    if args.thread.is_some() {
                        return Err(bad(cmd, "`thread` comes from `rules.bolt` under a rule set: leave it out"));
                    }
                    let names = || joint_rules::BOLTS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
                    let bolt = r.bolt.ok_or_else(|| bad(cmd, format!("`rules.bolt` is required with a rule set: one of {}", names())))?;
                    let d =
                        joint_rules::bolt(&bolt).ok_or_else(|| bad(cmd, format!("unknown bolt `{bolt:.20}` in `rules.bolt`: one of {}", names())))?;
                    if args.hole_diameter.is_some() {
                        return Err(bad(cmd, "`hole_diameter` comes from the bolt under a rule set: leave it out"));
                    }
                    let preset = r.preset.unwrap_or(Preset::Typical);
                    let hole = format!("{} mm", frame::short(snapshot.hole(d))).into();
                    (bolt, preset, hole, joint_rules::preset(&snapshot, d, preset, staggered))
                }
                // A rivet's or plug's hole is typed and no bolt's: the presets, worked out from a
                // bolt's hole, don't apply. A rivet's spacings are all typed (Custom); a plug
                // weld's have no limits yet (stage 6), so stage 2's defaults fill them.
                Fixing::Rivet | Fixing::PlugWeld => {
                    if r.bolt.is_some() {
                        return Err(bad(cmd, format!("`rules.bolt` is for bolts and setscrews: leave it out for {what}")));
                    }
                    if r.preset.is_some_and(|p| p != Preset::Custom) {
                        return Err(bad(cmd, format!("`rules.preset` minimum and typical are a bolt's spacings: leave it out for {what}")));
                    }
                    let of = if fixing == Fixing::Rivet { "the rivet hole" } else { "the plug's diameter" };
                    (String::new(), Preset::Custom, typed_hole(args.hole_diameter, of)?, None)
                }
            };
            if spacing.is_none() && fixing != Fixing::PlugWeld {
                let given =
                    [("edge_distance", &args.edge_distance), ("pitch", &args.pitch), ("gauge", &args.gauge), ("end_clearance", &args.end_clearance)];
                if let Some((key, _)) = given.iter().find(|(_, v)| v.is_none()) {
                    return Err(bad(
                        cmd,
                        match fixing {
                            Fixing::Rivet => format!("`{key}` is required for a rivet under a rule set"),
                            _ => format!("`{key}` is required with `rules.preset` custom"),
                        },
                    ));
                }
            }
            let rules = joint_rules::Use {
                snapshot,
                mode: r.mode.unwrap_or(Mode::Enforce),
                preset,
                bolt,
                bolt_grade: r.bolt_grade.unwrap_or(BoltGrade::G8_8),
                exc: r.exc.unwrap_or(Exc::Exc2),
                edge_grade: r.edge_grade.unwrap_or(EdgeGrade::P1),
                holes: r.holes.unwrap_or(HoleMaking::Drilled),
                exposed: r.exposed.unwrap_or(true),
                steel: r.steel.unwrap_or_default(),
            };
            (Some(rules), hole, spacing)
        }
    };
    // A length typed is kept; one left out comes from the preset, else stage 2's default.
    let spaced = |e: Option<crate::schema::LengthExpr>, preset: Option<f64>, default: &str| match (e, preset) {
        (Some(v), _) => v.0,
        (None, Some(v)) => format!("{} mm", frame::short(v)).into(),
        (None, None) => default.into(),
    };
    let mut kind = FeatureKind::FrameJointPlate {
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
        hole_diameter: hole,
        edge_distance: spaced(args.edge_distance, spacing.map(|v| v.edge), "30 mm"),
        pitch: spaced(args.pitch, spacing.map(|v| v.pitch), "60 mm"),
        gauge: spaced(args.gauge, spacing.map(|v| v.gauge), "55 mm"),
        end_clearance: spaced(args.end_clearance, spacing.map(|v| v.end), "30 mm"),
        fixing,
        thread: args.thread,
        rules: rules.map(Box::new),
    };
    // A setscrew's thread: an ISO metric coarse size, refused by name as evaluation would, and
    // stored by its own name ("M20x2.5" is M20), as the dialog lists it.
    let (_, tapped) = joint_plate::fixing_of(&kind).map_err(|e| match e {
        solidcraft_doc::DocError::Invalid(why) => bad(cmd, why),
        e => e.into(),
    })?;
    if let (FeatureKind::FrameJointPlate { thread: Some(typed), .. }, Some(t)) = (&mut kind, tapped) {
        *typed = t.designation;
    }
    for (label, expr, kind) in kind.inputs() {
        super::features::check_expr(s, &expr, kind, cmd, label)?;
    }
    Ok(kind)
}

/// The checks of a joint plate, read from the state before it, or of the plate `params` would
/// make, read from the state now: nothing is built or changed.
fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.joint_plate.check";
    let args: JointPlateCheckParams = crate::schema::read(cmd, p)?;
    let vals = s.doc.evaluation_values();
    let checks = match (args.feature, args.params) {
        (Some(_), None) => {
            // A number is an id and a name is looked up in the active component, as the timeline
            // commands do.
            let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
            let f = s
                .doc
                .feature(id)
                .filter(|f| matches!(f.kind, FeatureKind::FrameJointPlate { .. }))
                .ok_or_else(|| bad(cmd, "`feature` must be a Joint Plate"))?;
            joint_plate::checks(&s.doc, &vals, f, &s.model.state_before(id))?
        }
        (None, Some(params)) => {
            let mut kind = plate_kind(s, &params, cmd, false)?;
            super::features::in_design_units(s, &mut kind);
            joint_plate::checks_for(&s.doc, &vals, &kind, s.active_component, &s.model.state())?
        }
        _ => return Err(bad(cmd, "give one of `feature` and `params`")),
    };
    let checks = checks
        .into_iter()
        .map(|c| JointPlateCheck {
            level: match c.level {
                joint_plate::Level::Ok => CheckLevel::Ok,
                joint_plate::Level::Info => CheckLevel::Info,
                joint_plate::Level::Warn => CheckLevel::Warn,
                joint_plate::Level::Error => CheckLevel::Error,
            },
            text: c.text,
            clause: c.clause,
            edition: c.edition,
            confidence: c.confidence,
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

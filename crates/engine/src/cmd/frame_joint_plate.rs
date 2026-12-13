//! Joint plates over frame members meeting at joints, and their checks (#21885).
use super::{CommandSpec, not_in_sketch};
use crate::params::bad;
use crate::schema::features::FeatureResult;
use crate::schema::joint_plate::{
    CheckLevel, Edges, FoundJoint, JointPlateCheck, JointPlateCheckParams, JointPlateChecks, JointPlateJoints, JointPlateJointsParams,
    JointPlateParams, JointPlateWeld, Lines, Pattern, Sides,
};
use crate::schema::{Contract, LengthExpr, TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::joint_plate::{Fixing, Prep};
use solidcraft_doc::joint_rules::{self, BoltGrade, EdgeGrade, Exc, HoleMaking, Mode, Preset, Set, SteelGrade};
use solidcraft_doc::{Expr, FeatureKind, frame, gusset, joint_plate};
const CONTRACT: TypedContract<JointPlateParams> = TypedContract::new();
/// A wood screw's size under the Timber rule set when `rules.bolt` is left out.
const TIMBER_SCREW: &str = "6 mm";
const CHECK_CONTRACT: TypedContract<JointPlateCheckParams> = TypedContract::new();
const JOINTS_CONTRACT: TypedContract<JointPlateJointsParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("frame.joint_plate", "Joint Plate", crate::checked!("frame.joint_plate", joint_plate_cmd))
        .contract(&CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .at("WELDMENTS", "CREATE")
        .icon("joint_plate")
        .enabled(not_in_sketch)
        .params("joints: [{face: {face:[x,y,z],body,index,path?} a planar face of a member, on the plate's side; members: [{body, reach?, loaded?}] the 2–6 frame member bodies meeting there}] (1–64); reach: length along each member from the joint; loaded?: whether a member's end at the joint is loaded (default true: a timber member's end distance follows it); fit_holes?: 1–60, fit each member's reach to that many holes instead; edges?: straight|arc (default straight); thickness: length; sides?: one|both (default one); cutback?: corner cut-back (default 0 mm); setback?: edge set-back (default 0 mm); sharp_corner_angle?: angle threshold (0°–under 180°, default 0 deg = disabled) below which convex corners use sharp_corner_cutback; sharp_corner_cutback?: cut-back length for sharp corners (default 0 mm); lines?: none|one|two hole lines along each member (default none); pattern?: opposite|staggered (default opposite); hole_diameter? (default 22 mm), member_hole_diameter? (optional hole Ø cut into the frame members for bolts and rivets; defaults to hole_diameter; warns if smaller), edge_distance? (default 30 mm), pitch? (default 60 mm), gauge? (default 55 mm), end_clearance? (default 30 mm): lengths; fixing?: bolt|rivet|setscrew|plug_weld|wood_screw (default bolt): a bolt goes through the plates and both member walls (through timber, the whole timber), a rivet through the plate and the near wall at the typed hole_diameter (required), a setscrew through the plate's clearance hole into the near wall tapped (with sides: both a rivet also goes through, and a setscrew also taps, the far wall under the far plate), a plug weld's hole (hole_diameter, the plug's Ø, required) through the plate only, a wood screw (timber only) through the plate's clearance hole (hole_diameter, required without a rule set) into a pilot hole in the timber from each plated side, starting at the timber's face; pilot_depth?: a wood screw's pilot depth, required, under the timber's depth (and under half of it with sides: both); pilot_diameter?: a wood screw's pilot Ø without a rule set, required then (under timber 0.7 d, so refused); thread?: a setscrew's thread without a rule set, required then, an ISO metric coarse size M3–M36 such as M12 (a setscrew also needs hole_diameter then); rules?: {set: none|eurocode|aisc|as|timber (each a draft, not yet signed off against the standards; aisc: AISC 360-22 + AWS D1.1, as: AS 4100 + AS/NZS 5131, timber: EN 1995-1-1, for timber members, with wood screws or bolts; the others for steel members), mode?: enforce|warn (default enforce: a value breaking a limit is refused; warn keeps it and marks it), preset?: minimum|typical|custom (default typical, the minimum × 1.25 up to a whole 5 mm; custom takes every spacing as given: all are required, but a plug weld's left out are the defaults above), bolt: one of the set's (eurocode, as: M12|M14|M16|M18|M20|M22|M24|M27|M30|M36; aisc: M12|M16|M20|M22|M24|M27|M30|M36 or 1/2 in|5/8 in|3/4 in|7/8 in|1 in|1-1/8 in|1-1/4 in|1-3/8 in|1-1/2 in; a setscrew takes a metric bolt; timber: a wood screw's 4 mm|5 mm|6 mm|8 mm|10 mm|12 mm (default 6 mm, so optional) or a bolt's M12|M14|M16|M18|M20|M22|M24|M27|M30|M36), plate?: steel|plywood what the plate is made of (default steel; plywood under timber only), bolt_grade?: one of the set's (timber checks none: kept, default 8.8; eurocode 4.6|5.6|8.8|10.9, default 8.8; aisc a307|a325|a490, default a325; as 4.6/s|8.8/s|8.8/tb|8.8/tf, default 8.8/s), exc?: exc1–exc4 (default exc2; Eurocode only, kept under the others), edge_grade?: p1|p2|p3 (default p1), holes?: drilled|punched (default drilled), exposed?: bool (default true), steel?: the members' steel, one of the set's (timber checks none: kept, default s355; eurocode s235|s275|s355|s420|s460, default s355; aisc a500c|a1085|a847 (bare weathering), default a500c; as c250l0|c350l0|c450l0, default c350l0), edge_cut?: sheared|machine|rolled how the plate's edges are cut, setting AS 4100 9.5.2's least edge distance (default sheared; kept under the other sets), company?: {name, base: eurocode|aisc|as|timber, edge_factor: 1–5, pitch_factor: 1–5, bolts: [the base set's bolts (timber: also its wood screws)], thicknesses: [mm], punching: bool} (every field required; empty lists allow any) a company set, the base set only stricter, given in full; `set` must be its base}: with a set a bolt's, setscrew's or wood screw's hole is the bolt's normal round hole (timber: a screw's ISO 273 medium, a bolt's d + 1; hole_diameter is refused; a setscrew's thread is `bolt`, so `thread` is refused) and spacings left out come from the preset; a rivet or plug weld takes no `bolt` and no minimum or typical preset: a rivet's spacings are all required, a plug weld's left out are the defaults above; weld?: {prep?: square|bevel_top|bevel_under (default square: a fillet weld; the bevels are cut from the plate's outer face or the face against the members, only along the stretches of edge on a member's face), leg?: the fillet's leg with square, 2 mm to the thickness, the thickness on a plate under 2 mm (default min(6 mm, thickness), under aisc min(6 mm, J2.2b's thickness − 2 mm from 6 mm)), angle?: the bevel's angle from the plate's normal, over 0° to 70° (default 45°), land?: the bevel's land, 0 or 0.01 mm to under the thickness (default 2 mm), top_chamfer?: a chamfer round the outline's outer edges, 0 (none, the default) to a third of the thickness, overhang?: flare|none (default flare: a flare-bevel weld along each member's side edge under the plate's overhang), process?: gmaw|smaw (default gmaw: GMAW or FCAW-G; smaw: SMAW, FCAW-S or SAW), finish?: paint|galvanized (default paint)} (every key optional, a key that doesn't apply to prep is kept; the weld runs are drawn, not modelled); hole_chamfer?: a chamfer on the holes' outer edges, 0 (none, the default) to a third of the thickness and at most 5 mm, refused with lines: none or a plug weld. Members must be rectangular hollow sections, or bars whose body's material is wood (Oak, or a design material of the wood family): timber, which takes wood screws or bolts, hole lines (`lines: none` is refused: timber takes no welds), square edges and no steel rule set; a joint's members are all steel or all timber. Makes `Joint plate`, `Joint plate (2)`… and a `Joint plate packer N` under each member whose face stops short of a plate. Common name/body_name fields supported."),
    CommandSpec::new("frame.joint_plate.check", "Joint Plate Checks", crate::checked!("frame.joint_plate.check", check))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&CHECK_CONTRACT)
        .output(output_schema_for::<JointPlateChecks>)
        .params("feature: a Joint Plate feature's id or name, or params: `frame.joint_plate`'s parameters (the plate they would make in the active component), one of them → checks: [{level: ok|info|warn|error, text, clause?, edition?, confidence?: checked|unconfirmed}]: the rule set's limits, met or broken, each with its clause, ending with its weld checks (P3's top edge chamfer, the fillet's throat, the run length, the fillet's toe, the bevel, the flare guide and the finish's sealing), then the weld checks under every set (the fillet leg's limits, the weld runs' lengths, and a member with no weld on a plate without hole lines), then what the layout changed or couldn't do, and the packers it adds. Changes nothing."),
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
    // Whether some joint's members are all timber: bars of wood (ruling 1).
    let mut on_timber = false;
    for joint in args.joints {
        let mut members = Vec::with_capacity(joint.members.len());
        let mut timber = true;
        for m in joint.members {
            let (feature, line) = super::frame::member_body(s, &m.body, cmd)?;
            let bar = matches!(s.doc.feature(feature).map(|f| &f.kind),
                Some(FeatureKind::FrameMember { profile: frame::MemberProfile::Library { profile }, .. }) if profile.kind == "bar");
            timber &= bar && s.doc.is_wood(m.body.trim());
            let member = gusset::Member { feature: feature.into(), line };
            if members.iter().any(|j: &joint_plate::JointMember| j.member == member) {
                return Err(bad(cmd, format!("`{}` is listed twice in one joint", m.body.trim())));
            }
            members.push(joint_plate::JointMember { member, reach: m.reach.map(|r| r.0), loaded: m.loaded.unwrap_or(true) });
        }
        on_timber |= timber;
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
    let (thickness, holes) = (args.thickness.0.clone(), !matches!(args.lines, Lines::None));
    // Ruling 3: timber takes no welds, so a plate on it without holes would be held by nothing.
    if on_timber && !holes {
        return Err(bad(cmd, joint_plate::TIMBER_NEEDS_HOLES));
    }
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
        Fixing::WoodScrew => "a wood screw",
    };
    if args.member_hole_diameter.is_some() && !matches!(fixing, Fixing::Bolt | Fixing::Rivet) {
        return Err(bad(cmd, format!("`member_hole_diameter` is for bolts and rivets only: leave it out for {what}")));
    }
    if args.thread.is_some() && fixing != Fixing::Setscrew {
        return Err(bad(cmd, format!("`thread` is for setscrews only: leave it out for {what}")));
    }
    // Ruling 5: a wood screw's pilot goes as deep as typed; its diameter is typed without a rule
    // set and comes from the screw under Timber.
    let screw = fixing == Fixing::WoodScrew;
    for (key, given) in [("pilot_depth", args.pilot_depth.is_some()), ("pilot_diameter", args.pilot_diameter.is_some())] {
        if given && !screw {
            return Err(bad(cmd, format!("`{key}` is for wood screws only: leave it out for {what}")));
        }
    }
    if screw && args.pilot_depth.is_none() {
        return Err(bad(cmd, "`pilot_depth` is required for a wood screw: how deep its pilot goes into the timber"));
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
            Fixing::WoodScrew if args.pilot_diameter.is_none() => {
                return Err(bad(cmd, "`pilot_diameter` is required for a wood screw without a rule set"));
            }
            Fixing::WoodScrew => (None, typed_hole(args.hole_diameter, "the plate's clearance hole")?, None),
        },
        Some(r) => {
            let snapshot = match &r.company {
                Some(c) => joint_rules::resolve(c).map_err(|e| bad(cmd, format!("`rules.company`: {e}")))?,
                None => joint_rules::snapshot(r.set).ok_or_else(|| bad(cmd, "`rules.set` has no limits"))?,
            };
            // A grade or steel left out is the set's (ruling 13); one from another set is refused,
            // listing the set's own.
            let set = joint_plate::set_name(r.set);
            // Ruling 2: timber takes wood screws or bolts, and wood screws go into timber only.
            let timber = snapshot.timber.as_ref();
            match (timber, fixing) {
                (Some(_), Fixing::WoodScrew | Fixing::Bolt) | (None, Fixing::Bolt | Fixing::Rivet | Fixing::Setscrew | Fixing::PlugWeld) => {}
                (Some(_), _) => return Err(bad(cmd, format!("the {set} rule set takes wood screws or bolts, not {what}"))),
                (None, Fixing::WoodScrew) => {
                    return Err(bad(
                        cmd,
                        format!("a wood screw goes into timber: the {set} rule set is for steel members; use `rules.set` timber or none"),
                    ));
                }
            }
            if let (Some(t), true) = (timber, args.pilot_diameter.is_some()) {
                let f = frame::short(t.pilot.value);
                return Err(bad(cmd, format!("`pilot_diameter` comes from the screw under the {set} rule set ({f} d): leave it out")));
            }
            let plate = r.plate.unwrap_or_default();
            if timber.is_none() && plate != joint_rules::PlateMaterial::Steel {
                return Err(bad(cmd, format!("`rules.plate` plywood is for the Timber rule set: the {set} rule set takes a steel plate")));
            }
            let edge_cut = r.edge_cut.unwrap_or_default();
            let bolt_grade = r.bolt_grade.unwrap_or(BoltGrade::default_for(r.set));
            let steel = r.steel.unwrap_or(SteelGrade::default_for(r.set));
            // The value refused by its JSON name, as a script typed it, like the alternatives.
            // Timber checks neither: whatever is given is kept, with no effect.
            for (key, name, of, list) in [
                (
                    "bolt_grade",
                    json_names(std::iter::once(bolt_grade)),
                    bolt_grade.set(),
                    json_names(BoltGrade::ALL.iter().filter(|g| g.set() == r.set)),
                ),
                ("steel", json_names(std::iter::once(steel)), steel.set(), json_names(SteelGrade::ALL.iter().filter(|g| g.set() == r.set))),
            ] {
                if of != r.set && timber.is_none() {
                    return Err(bad(
                        cmd,
                        format!("`rules.{key}` {name} belongs to the {} rule set, not {set}: one of {list}", joint_plate::set_name(of)),
                    ));
                }
            }
            let (bolt, preset, hole, spacing) = match fixing {
                Fixing::Bolt | Fixing::Setscrew | Fixing::WoodScrew => {
                    if args.thread.is_some() {
                        return Err(bad(cmd, "`thread` comes from `rules.bolt` under a rule set: leave it out"));
                    }
                    // Timber's wood screws and bolts are listed apart: each fixing takes its own.
                    let kind = if screw { "wood screw" } else { "bolt" };
                    let own: Vec<&joint_rules::BoltRow> = match timber {
                        Some(t) if screw => t.screws.iter().collect(),
                        _ => snapshot.bolts.iter().collect(),
                    };
                    let names = || own.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ");
                    let bolt = match r.bolt {
                        Some(bolt) => bolt,
                        None if screw => TIMBER_SCREW.into(),
                        None => return Err(bad(cmd, format!("`rules.bolt` is required with a rule set: one of {}", names()))),
                    };
                    let shown = joint_rules::MAX_BOLT_NAME_CHARS;
                    let row =
                        own.iter().copied().find(|b| b.name == bolt).ok_or_else(|| {
                            bad(cmd, format!("unknown {kind} `{bolt:.shown$}` in `rules.bolt`: the {set} rule set takes {}", names()))
                        })?;
                    // Ruling 11: a setscrew's tapped thread is ISO metric coarse, so no inch bolts.
                    if fixing == Fixing::Setscrew && !joint_rules::BOLTS.iter().any(|(n, _)| *n == bolt) {
                        // The metric bolts a company set allows, so the one suggested is taken.
                        let metric: Vec<&str> = snapshot
                            .bolts
                            .iter()
                            .map(|b| b.name.as_str())
                            .filter(|n| joint_rules::BOLTS.iter().any(|(m, _)| m == n) && snapshot.bolt_allowed(n))
                            .collect();
                        // An inch-only company set allows none: say so, not "one of " and nothing.
                        let offer = match (metric.is_empty(), &r.company) {
                            (false, _) => format!(": one of {}", metric.join(", ")),
                            (true, Some(c)) => format!(", and company set {} allows none", c.name),
                            (true, None) => format!(", and the {set} rule set takes none"),
                        };
                        return Err(bad(cmd, format!("`rules.bolt` {bolt}: a setscrew takes a metric bolt{offer}")));
                    }
                    if args.hole_diameter.is_some() {
                        return Err(bad(cmd, format!("`hole_diameter` comes from the {kind} under a rule set: leave it out")));
                    }
                    let preset = r.preset.unwrap_or(Preset::Typical);
                    let hole = format!("{} mm", frame::short(row.hole.value)).into();
                    let spacing = match timber {
                        Some(_) => joint_rules::timber_preset(&snapshot, row, preset, plate),
                        None => joint_rules::preset(&snapshot, row, preset, staggered, edge_cut),
                    };
                    (bolt, preset, hole, spacing)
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
                bolt_grade,
                exc: r.exc.unwrap_or(Exc::Exc2),
                edge_grade: r.edge_grade.unwrap_or(EdgeGrade::P1),
                holes: r.holes.unwrap_or(HoleMaking::Drilled),
                exposed: r.exposed.unwrap_or(true),
                steel,
                edge_cut,
                plate,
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
        sharp_corner_angle: args.sharp_corner_angle.map(|v| v.0).unwrap_or_else(joint_plate::no_sharp_angle),
        sharp_corner_cutback: length(args.sharp_corner_cutback, joint_plate::NO_CHAMFER),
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
        member_hole_diameter: args.member_hole_diameter.map(|e| e.0),
        edge_distance: spaced(args.edge_distance, spacing.map(|v| v.edge), "30 mm"),
        pitch: spaced(args.pitch, spacing.map(|v| v.pitch), "60 mm"),
        gauge: spaced(args.gauge, spacing.map(|v| v.gauge), "55 mm"),
        end_clearance: spaced(args.end_clearance, spacing.map(|v| v.end), "30 mm"),
        fixing,
        thread: args.thread,
        pilot_depth: args.pilot_depth.map(|e| e.0),
        pilot_diameter: args.pilot_diameter.map(|e| e.0),
        rules: rules.map(Box::new),
        weld: joint_plate::Weld::default(),
        hole_chamfer: joint_plate::no_chamfer(),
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
    // The weld's own refusals name their keys, before the inputs' generic check reads them. A
    // thickness that doesn't evaluate is left to that check.
    let t = s.doc.eval(&s.doc.with_design_unit(&thickness, Kind::Length), Kind::Length).ok();
    let (weld, chamfer, size) = weld_of(s, args.weld.unwrap_or_default(), args.hole_chamfer, t, cmd)?;
    if size != 0.0 && !holes {
        return Err(bad(cmd, "`hole_chamfer` is for hole lines: leave it out with `lines: none`"));
    }
    if size != 0.0 && fixing == Fixing::PlugWeld {
        return Err(bad(cmd, "`hole_chamfer` isn't for plug welds: leave it out for a plug weld"));
    }
    if let FeatureKind::FrameJointPlate { weld: w, hole_chamfer, .. } = &mut kind {
        (*w, *hole_chamfer) = (weld, chamfer);
    }
    for (label, expr, kind) in kind.inputs() {
        super::features::check_expr(s, &expr, kind, cmd, label)?;
    }
    Ok(kind)
}

/// `values`' JSON names, as a refusal lists them: "a307, a325, a490".
fn json_names<T: serde::Serialize>(values: impl Iterator<Item = T>) -> String {
    values.filter_map(|v| serde_json::to_value(v).ok()?.as_str().map(String::from)).collect::<Vec<_>>().join(", ")
}

/// `weld` and `hole_chamfer` as the plate stores them, the expressions typed (a key left out at
/// its default), with the hole chamfer's size in mm; refused by name past the hard limits every
/// rule set has on a plate `t` mm thick. A setting that doesn't apply to the preparation is kept,
/// held only to the limits that don't depend on `t`. A leg left out stays out: it follows the
/// set's default ([`joint_plate::default_leg`]). A thickness out of range (or none) is left to
/// evaluation, which refuses it first.
fn weld_of(s: &Session, w: JointPlateWeld, hole_chamfer: Option<LengthExpr>, t: Option<f64>, cmd: &str) -> Result<(joint_plate::Weld, Expr, f64)> {
    let mm = frame::short;
    // A length in the design's unit: 0, or 0.01 mm to 1e6 mm, as stage 2's sizes.
    let length = |e: &Expr, key: &str| -> Result<f64> {
        let v = s.doc.eval(&s.doc.with_design_unit(e, Kind::Length), Kind::Length).map_err(|err| bad(cmd, format!("`{key}`: {err}")))?;
        if v != 0.0 && !(0.01..=1e6).contains(&v) {
            return Err(bad(cmd, format!("`{key}` must be 0 or 0.01 mm to 1e6 mm, not {}", mm(v))));
        }
        Ok(v)
    };
    let d = joint_plate::Weld::default();
    let weld = joint_plate::Weld {
        prep: w.prep.unwrap_or(d.prep),
        leg: w.leg.map(|e| e.0),
        angle: w.angle.map_or(d.angle, |e| e.0),
        land: w.land.map_or(d.land, |e| e.0),
        top_chamfer: w.top_chamfer.map_or(d.top_chamfer, |e| e.0),
        overhang: w.overhang.unwrap_or(d.overhang),
        process: w.process.unwrap_or(d.process),
        finish: w.finish.unwrap_or(d.finish),
    };
    let chamfer = hole_chamfer.map_or_else(joint_plate::no_chamfer, |e| e.0);
    let leg = weld.leg.as_ref().map(|e| length(e, "weld.leg")).transpose()?;
    let land = length(&weld.land, "weld.land")?;
    let top_chamfer = length(&weld.top_chamfer, "weld.top_chamfer")?;
    let hole_chamfer = length(&chamfer, "hole_chamfer")?;
    // A bare number is degrees.
    let angle = s.doc.eval(&weld.angle, Kind::Angle).map_err(|err| bad(cmd, format!("`weld.angle`: {err}")))?;
    // Every rounding of 70° in radians passes, as evaluation's limit does.
    if !(angle > 0.0 && angle <= 70f64.to_radians() + 1e-12) {
        return Err(bad(cmd, format!("`weld.angle` must be over 0° and at most 70°, not {}°", mm(angle.to_degrees()))));
    }
    let t = t.filter(|t| (0.01..=1e6).contains(t));
    let square = weld.prep == Prep::Square;
    if let Some(z) = leg {
        match t {
            // A plate under 2 mm takes its thickness.
            Some(t) if square && t < joint_plate::LEG_MIN && (z - t).abs() > 1e-9 => {
                let thin = mm(joint_plate::LEG_MIN);
                return Err(bad(
                    cmd,
                    format!("`weld.leg` must be the plate's thickness {} mm on a plate under {thin} mm thick, not {} mm", mm(t), mm(z)),
                ));
            }
            Some(t) if square && t >= joint_plate::LEG_MIN && !(joint_plate::LEG_MIN - 1e-9..=t + 1e-9).contains(&z) => {
                return Err(bad(cmd, format!("`weld.leg` must be 2 mm to the plate's thickness {} mm, not {} mm", mm(t), mm(z))));
            }
            _ => {
                let least = t.map_or(joint_plate::LEG_MIN, joint_plate::leg_floor);
                if z < least - 1e-9 {
                    return Err(bad(cmd, format!("`weld.leg` must be at least {} mm, not {} mm", mm(least), mm(z))));
                }
            }
        }
    }
    if let Some(t) = t {
        if !square && land >= t {
            return Err(bad(cmd, format!("`weld.land` must be 0 or 0.01 mm to under the plate's thickness {} mm, not {} mm", mm(t), mm(land))));
        }
        for (key, c, most, of) in
            [("weld.top_chamfer", top_chamfer, t / 3.0, ""), ("hole_chamfer", hole_chamfer, (t / 3.0).min(5.0), ", at most 5 mm")]
        {
            if c > most {
                return Err(bad(
                    cmd,
                    format!("`{key}` must be 0 (none) or 0.01 mm to a third of the plate's thickness{of}: {} mm, not {} mm", mm(most), mm(c)),
                ));
            }
        }
    }
    Ok((weld, chamfer, hole_chamfer))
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

//! Assembly constraints (`assembly.constraint.create`, `assembly.constraint.edit`): a geometric rule
//! between a reference on each of two parts (a mate, a flush, concentric holes…), in the words of the
//! Constrain dialog.
//! Each rule is kept as a joint of the kind it needs, made where the parts are and tagged with the
//! rule (`Joint::constraint`), so the one joint solver places, counts and checks it with the
//! others: several constraints between one pair add up, and b keeps every motion they leave free.

use serde_json::{Map, Value, json};
use solidcraft_doc::joints::{Constraint, Fit, Joint, JointKind, JointOrigin, RefShape, Snap};

use super::{CommandSpec, add_joint, joint_id, new_joint, origin_param, value};
use crate::params::{bad, bool_, str_};
use crate::schema::joints::{CONSTRAINT_MESSAGE, CreateConstraintParams, EditConstraintParams, EditJointResult, JointAddedResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CREATE_CONTRACT: TypedContract<CreateConstraintParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<EditConstraintParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("assembly.constraint.create", "Constrain", crate::checked!("assembly.constraint.create", create))
        .at("SOLID", "ASSEMBLE")
        .icon("constrain")
        .contract(&CREATE_CONTRACT)
        .output(output_schema_for::<JointAddedResult>)
        .params(
            "type: mate|flush|distance|concentric|insert|parallel|perpendicular|angle|tangent|point_on_axis|center (a between-faces reference midway between two faces); a, b: references, as joint.create's \
         origins (a planar face or a datum plane for a plane, a round face, circle or axis for an axis, a point; b moves); offset?: the gap (mm or an expression; needed for distance); \
         angle?: deg or an expression (needed for angle); flip?: turn b over; lock_rotation?: for concentric mates, keep the current twist and allow only axial sliding; rigid_subassemblies?: anchor picked child geometry to its containing subassembly so it moves as one unit; name? (default: the rule and a number, Mate1); quiet?. \
         Kept as a joint of the kind the rule needs (mate, flush and center planar, distance planar or point on plane, concentric cylindrical, \
         insert revolute, tangent line on plane, point on axis point on line), made where the parts are, so b moves no further than the \
         rule needs → joint, name, dof, conflicts, fixed as joint.create",
        ),
    CommandSpec::new("assembly.constraint.edit", "Edit Constraint", crate::checked!("assembly.constraint.edit", edit))
        .icon("edit")
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<EditJointResult>)
        .params(
            "constraint: id|name (a joint made with assembly.constraint.create); type?: a rule as assembly.constraint.create takes it \
             (the references it has must fit it; the gap carries over); offset?: the gap (mm or an expression); angle?: an angle \
             rule's angle; flip?: true turns b over (from the new rule's way after a type change, else from how it faces now); \
             lock_rotation?: set a concentric mate to locked or free rotation; name?; suppressed?; quiet?. Changed as joint.edit changes a joint: its values start again where its parts are \
             → conflicts, errors, dof, fixed as joint.edit",
        ),
];

/// How rule `c` is kept between these references, or why it is refused.
fn kept(c: Constraint, a: &JointOrigin, b: &JointOrigin, cmd: &str) -> Result<Fit> {
    if c == Constraint::Center && !matches!((&a.snap, &b.snap), (Snap::BetweenFaces { .. }, _) | (_, Snap::BetweenFaces { .. })) {
        return Err(bad(cmd, "center takes a between-faces reference: two faces of one part, as `faces`"));
    }
    c.fit(RefShape::of(&a.snap), RefShape::of(&b.snap)).ok_or_else(|| bad(cmd, format!("{} needs {}", c.name(), needs(c))))
}

/// A plain joint edit that keeps the Center tag must also keep valid Center references.
pub(super) fn check_center_sides(a: &JointOrigin, b: &JointOrigin, cmd: &str) -> Result<()> {
    kept(Constraint::Center, a, b, cmd).map(|_| ())
}

/// The references a rule takes, for its refusal.
fn needs(c: Constraint) -> &'static str {
    match c {
        Constraint::Mate => "two planar faces, a planar face and a point, or two points",
        Constraint::Flush => "two planar faces",
        Constraint::Distance => "two planar faces, or a planar face and a point",
        Constraint::Concentric => "two round faces, round edges or axes",
        Constraint::Insert => "two round edges",
        Constraint::Parallel | Constraint::Perpendicular | Constraint::Angle => "two faces, edges or axes (a point has no direction)",
        Constraint::Tangent => "a planar face and a round face",
        Constraint::PointOnAxis => "a round face or edge (its axis) or an axis, and a point",
        Constraint::Center => "a between-faces reference (two faces of one part, as `faces`) and a plane",
    }
}

/// Whether b's reference faces along a's now (true) or against it.
fn along(s: &Session, a: &JointOrigin, b: &JointOrigin, cmd: &str) -> Result<bool> {
    let st = s.model.state();
    let za = s.doc.origin_world(&st, a).map_err(|e| bad(cmd, e.to_string()))?;
    let zb = s.doc.origin_world(&st, b).map_err(|e| bad(cmd, e.to_string()))?;
    Ok((0..3).map(|i| za[2][i] * zb[2][i]).sum::<f64>() > 0.0)
}

/// The joint's `flip` for a rule: the way the rule fixes (a mate against, a flush along), or for a
/// rule that fixes neither, the way the parts face now, so b is not turned over; `turn` turns it.
fn facing(s: &Session, rule: &Fit, a: &JointOrigin, b: &JointOrigin, turn: bool, cmd: &str) -> Result<bool> {
    let f = match rule.flip {
        Some(f) => f,
        None => along(s, a, b, cmd)?,
    };
    Ok(f != turn)
}

/// A cylinder resting on a plane needs its round face's radius: refused when b's reference has none.
fn check_round(s: &Session, c: Constraint, b: &JointOrigin, cmd: &str) -> Result<()> {
    if c == Constraint::Tangent {
        s.doc.origin_radius(&s.model.state(), b).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(())
}

/// The gap a constraint keeps when its rule changes: its offset's expression where it has one (a
/// tangent's gap always is: its offset adds the radius), else its offset.
fn gap(j: &Joint) -> Value {
    j.exprs.offset.clone().map(Value::String).unwrap_or_else(|| json!(j.offset))
}

/// Keep the current twist about a concentric axis while leaving axial sliding free.
fn concentric_turn(s: &Session, j: &Joint, cmd: &str) -> Result<f64> {
    let round = Joint { kind: JointKind::Cylindrical, ..j.clone() };
    let relative = solidcraft_doc::joints::relation_values(&s.doc, &s.model.state(), &round)
        .and_then(|values| values.first().copied())
        .ok_or_else(|| bad(cmd, "could not resolve the current rotation of the concentric mate"))?;
    Ok(j.angle + relative)
}

/// Change a constraint in place: its rule, gap, angle, facing, name or suppression. The new rule is
/// mapped onto a joint kind as `create` maps it, and the change goes through `joint.edit`, so the
/// values start again where the parts are and the joint is solved as any edited joint is.
fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.constraint.edit";
    // Its key read as the contract reads it, then found as joint.edit finds a joint.
    let id = match p.get("constraint") {
        None => return Err(bad(cmd, "`constraint` is required")),
        Some(v @ (Value::Number(_) | Value::String(_))) => joint_id(s, Some(v), cmd)?,
        Some(_) => return Err(bad(cmd, "`constraint` must be an id or name")),
    };
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id).cloned().ok_or_else(|| bad(cmd, "constraint"))?;
    let Some(was) = j.constraint else {
        return Err(bad(cmd, format!("{} was made as a joint, not as a constraint: change it with joint.edit", j.name)));
    };
    let c = match str_(p, "type") {
        Some(t) => Some(Constraint::parse(t).ok_or_else(|| bad(cmd, CONSTRAINT_MESSAGE))?),
        None => None,
    };
    if c.is_none() && was == Constraint::Mate && j.kind == JointKind::Ball && p.get("offset").is_some() {
        return Err(bad(cmd, "a point-to-point mate cannot have an offset"));
    }
    for (key, angle) in [("offset", false), ("angle", true)] {
        if let Some(v) = p.get(key) {
            value(s, v, angle, cmd)?;
        }
    }
    // joint.edit's params: what is given, and what the rule means.
    let mut q = Map::new();
    q.insert("joint".into(), json!(id));
    for key in ["offset", "angle", "name", "suppressed", "quiet"] {
        if let Some(v) = p.get(key) {
            q.insert(key.into(), v.clone());
        }
    }
    let next = c.unwrap_or(was);
    let locked = was == Constraint::Concentric && j.kind == JointKind::Slider;
    let lock = bool_(p, "lock_rotation");
    if lock == Some(true) && next != Constraint::Concentric {
        return Err(bad(cmd, "lock_rotation requires a concentric mate"));
    }
    let lock_next = next == Constraint::Concentric && lock.unwrap_or(locked);
    if was == Constraint::Concentric
        && next == Constraint::Concentric
        && locked != lock_next
        && (j.limits.iter().any(Option::is_some)
            || j.exprs.values.iter().any(Option::is_some)
            || !j.dynamics.is_empty()
            || s.doc.assembly.links.iter().any(|link| link.a == id || link.b == id))
    {
        return Err(bad(cmd, "remove motion links, limits and driven joint values before changing Lock Rotation"));
    }
    let turn = bool_(p, "flip") == Some(true);
    let mut swap = false;
    let mut kind = j.kind;
    if let Some(c) = c {
        let rule = kept(c, &j.a, &j.b, cmd)?;
        kind = rule.kind;
        let (a, b) = if rule.swap { (&j.b, &j.a) } else { (&j.a, &j.b) };
        if rule.kind == JointKind::Ball && p.get("offset").is_some() {
            return Err(bad(cmd, "a point-to-point mate cannot have an offset"));
        }
        if c == Constraint::Angle && p.get("angle").is_none() && j.kind != JointKind::Angle {
            return Err(bad(cmd, "angle needs `angle`"));
        }
        check_round(s, c, b, cmd)?;
        let flip = facing(s, &rule, a, b, turn, cmd)?;
        q.insert("type".into(), serde_json::to_value(rule.kind).map_err(|e| bad(cmd, e.to_string()))?);
        q.insert("flip".into(), json!(flip));
        // A point-to-point mate has no gap; other rules keep the previous gap when omitted.
        if rule.kind == JointKind::Ball {
            // A previous planar mate's gap must not survive when the joint becomes point-to-point.
            q.insert("offset".into(), json!(0.0));
        } else if p.get("offset").is_none() {
            q.insert("offset".into(), gap(&j));
        }
        swap = rule.swap;
    } else if turn {
        q.insert("flip".into(), json!(!j.flip));
    }
    if next == Constraint::Concentric {
        kind = if lock_next { JointKind::Slider } else { JointKind::Cylindrical };
        if c.is_some() || j.kind != kind {
            q.insert("type".into(), serde_json::to_value(kind).map_err(|e| bad(cmd, e.to_string()))?);
        }
        if lock_next && (!locked || q.contains_key("flip")) {
            let mut joint = j.clone();
            joint.flip = q.get("flip").and_then(Value::as_bool).unwrap_or(j.flip);
            q.insert("angle".into(), json!(concentric_turn(s, &joint, cmd)?.to_degrees()));
        }
    }
    // The rule (and the side order it wants) is written first, so joint.edit restarts and keeps the
    // gap as this rule's joint. A refusal after this leaves the design as it was (the session's undo).
    if let Some(jj) = s.doc_mut().assembly.joints.iter_mut().find(|j| j.id == id) {
        if swap {
            std::mem::swap(&mut jj.a, &mut jj.b);
        }
        jj.constraint = Some(c.unwrap_or(was));
    }
    // As joint.edit changes a joint, keeping the rule just set through a change of kind.
    super::edit_joint(s, &Value::Object(q), false)
}

/// Constraints one Combine placement takes at most (#23542).
pub(crate) const MAX_COMBINE_PLACEMENT: usize = 32;

/// A Combine's `placement` (#23542): its rules between a reference on the target (`target`, side a
/// as `assembly.constraint.create` takes it) and one on the tool (`tool`, side b, which moves),
/// checked and faced as `create` checks and faces a constraint. Each joint's facing is kept as
/// `create` keeps it: the rule's (a mate against, a flush along) or the way the references face now,
/// turned over by `flip`. `None` when no placement is given.
pub(crate) fn combine_placement(s: &Session, p: &Value, target: &str, tools: &[String], cmd: &str) -> Result<Vec<solidcraft_doc::CombineConstraint>> {
    let Some(v) = p.get("placement").filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let items = v
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= MAX_COMBINE_PLACEMENT)
        .ok_or_else(|| bad(cmd, format!("`placement` must list 1…{MAX_COMBINE_PLACEMENT} constraints")))?;
    let [tool_body] = tools else {
        return Err(bad(cmd, format!("`placement` places one tool, and `tools` lists {}: combine each tool on its own", tools.len())));
    };
    let state = s.model.state();
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let at = |e: String| bad(cmd, format!("placement {}: {e}", i + 1));
        if !item.is_object() {
            return Err(at("a constraint must be an object".into()));
        }
        let c = str_(item, "type").and_then(Constraint::parse).ok_or_else(|| at(CONSTRAINT_MESSAGE.into()))?;
        // A saved reference (`{occurrence, inside?, snap}`, as the feature saves it: a Redefine
        // sends its placement back) is taken as it is; a pick is read as `joint.create` reads it.
        // Each is told apart on its own: a between-faces pick has `faces`, and can have a `snap`.
        let reference = |key: &str| -> Result<JointOrigin> {
            let r = item.get(key);
            let o = match r {
                Some(r) if saved_reference(r) => saved_origin(s, r).map_err(|e| at(format!("`{key}`: {e}")))?,
                r => origin_param(s, r, cmd).map_err(|e| at(e.to_string()))?,
            };
            // A reference on a body's face must be on the body it is named for: one picked on a
            // third body would place the tool against that body instead.
            let body = if key == "target" { target } else { tool_body.as_str() };
            if let Some(other) = state.origin_bodies(&o).into_iter().find(|b| *b != body) {
                return Err(at(format!("`{key}` is on the body `{other}`, not on the {key} body `{body}`")));
            }
            Ok(o)
        };
        let saved = ["target", "tool"].iter().all(|k| item.get(*k).is_some_and(saved_reference));
        let (target, tool) = (reference("target")?, reference("tool")?);
        let rule = kept(c, &target, &tool, cmd).map_err(|e| at(e.to_string()))?;
        if c == Constraint::Distance && item.get("offset").is_none_or(Value::is_null) {
            return Err(at("distance needs `offset`".into()));
        }
        if c == Constraint::Angle && item.get("angle").is_none_or(Value::is_null) {
            return Err(at("angle needs `angle`".into()));
        }
        // An expression is kept as it was typed; a number as its text, which the feature reads as
        // its other lengths are (in the design's unit), and an angle in degrees.
        let typed = |key: &str, angle: bool| -> Result<Option<solidcraft_doc::Expr>> {
            match item.get(key).filter(|v| !v.is_null()) {
                None => Ok(None),
                Some(v) => {
                    value(s, v, angle, cmd).map_err(|e| at(e.to_string()))?;
                    Ok(Some(match v {
                        Value::String(t) => t.trim().into(),
                        Value::Number(n) if !angle => crate::params::number_text(n).unwrap_or_else(|| n.to_string()).into(),
                        n => format!("{n} deg").into(),
                    }))
                }
            }
        };
        let (offset, angle) = (typed("offset", false)?, typed("angle", true)?);
        let flip = match item.get("flip") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(at("`flip` must be true or false".into())),
        };
        let (a, b) = if rule.swap { (&tool, &target) } else { (&target, &tool) };
        check_round(s, c, b, cmd).map_err(|e| at(e.to_string()))?;
        // A saved rule keeps the facing it was saved with.
        let flip = if saved { flip } else { facing(s, &rule, a, b, flip, cmd).map_err(|e| at(e.to_string()))? };
        out.push(solidcraft_doc::CombineConstraint { rule: c, target: Box::new(target), tool: Box::new(tool), offset, angle, flip });
    }
    Ok(out)
}

/// Whether a placement reference is one the feature saved (`{occurrence, inside?, snap}` with an
/// object `snap`) rather than a pick: a between-faces pick names its `faces`, and its `snap`, when
/// it has one, is the point it centres.
pub(crate) fn saved_reference(v: &Value) -> bool {
    v.get("faces").is_none() && v.get("snap").is_some_and(Value::is_object)
}

/// A reference as a Combine's placement saves it: on an occurrence the design has (0, the root),
/// its snap finite and its `inside` path no longer than the design is deep.
fn saved_origin(s: &Session, v: &Value) -> std::result::Result<JointOrigin, String> {
    let o: JointOrigin = serde_json::from_value(v.clone()).map_err(|e| format!("not a saved reference ({e})"))?;
    let known = |occ: u64| occ == 0 || s.doc.occurrences.iter().any(|x| x.id == occ);
    if !o.occurrences().all(known) {
        return Err("its occurrence is not in the design".into());
    }
    if !o.snap.is_finite() || o.inside.len() > s.doc.occurrences.len() {
        return Err("a saved reference needs a finite snap".into());
    }
    Ok(o)
}

/// The rule's default name: `Mate1`, `Point on axis2`…, the first number no joint's name has.
/// Anchor a selected child reference to the enclosing placement so the whole subassembly moves as one.
fn anchor_to_subassembly(s: &Session, value: Option<&Value>, origin: &mut JointOrigin) {
    let Some(path) = value.and_then(|v| v.get("path")).and_then(Value::as_array) else { return };
    let Some(path) = path.iter().map(Value::as_u64).collect::<Option<Vec<_>>>() else { return };
    if path.last() != Some(&origin.part()) || s.occurrence_placement(&path).is_err() {
        return;
    }
    let scope = s.active_occurrence_path.clone().unwrap_or_else(|| s.doc.first_path(s.active_component));
    let Some(children) = path.strip_prefix(scope.as_slice()) else { return };
    if children.is_empty() {
        return;
    }
    // A shared copy of the active parent has no single unambiguous child placement to anchor to.
    if !scope.is_empty() && scope != s.doc.first_path(s.active_component) {
        return;
    }
    let (parent, inside) = if let Some(parent) = scope.last() {
        (*parent, children.to_vec())
    } else {
        let Some((parent, inside)) = children.split_first() else { return };
        (*parent, inside.to_vec())
    };
    // A direct child of the design root is not a nested subassembly; only anchor a real child.
    if inside.is_empty() {
        return;
    }
    origin.occurrence = parent;
    origin.inside = inside;
}

fn default_name(s: &Session, c: Constraint) -> String {
    let word = c.name().replace('_', " ");
    let mut label = word.clone();
    if let Some(first) = label.get(..1) {
        label = first.to_ascii_uppercase() + label.get(1..).unwrap_or("");
    }
    let names: std::collections::BTreeSet<&str> = s.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
    let n = (1..=s.doc.assembly.joints.len().saturating_add(1)).find(|n| !names.contains(format!("{label}{n}").as_str())).unwrap_or(1);
    format!("{label}{n}")
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.constraint.create";
    let c = str_(p, "type").and_then(Constraint::parse).ok_or_else(|| bad(cmd, CONSTRAINT_MESSAGE))?;
    let lock_rotation = bool_(p, "lock_rotation") == Some(true);
    if lock_rotation && c != Constraint::Concentric {
        return Err(bad(cmd, "lock_rotation requires a concentric mate"));
    }
    let mut a = origin_param(s, p.get("a"), cmd)?;
    let mut b = origin_param(s, p.get("b"), cmd)?;
    if bool_(p, "rigid_subassemblies") == Some(true) {
        anchor_to_subassembly(s, p.get("a"), &mut a);
        anchor_to_subassembly(s, p.get("b"), &mut b);
    }
    // The numbers are read before the references are checked, in the order the contract reads them.
    for (key, angle) in [("offset", false), ("angle", true)] {
        if let Some(v) = p.get(key) {
            value(s, v, angle, cmd)?;
        }
    }
    let rule = kept(c, &a, &b, cmd)?;
    if rule.kind == JointKind::Ball && p.get("offset").is_some() {
        return Err(bad(cmd, "a point-to-point mate cannot have an offset"));
    }
    let (a, b) = if rule.swap { (b, a) } else { (a, b) };
    if c == Constraint::Distance && p.get("offset").is_none() {
        return Err(bad(cmd, "distance needs `offset`"));
    }
    if c == Constraint::Angle && p.get("angle").is_none() {
        return Err(bad(cmd, "angle needs `angle`"));
    }
    let flip = facing(s, &rule, &a, &b, bool_(p, "flip") == Some(true), cmd)?;
    check_round(s, c, &b, cmd)?;
    // The joint's own params: the kind and facing the rule needs, the rest as given.
    let mut q = p.clone();
    if let Some(m) = q.as_object_mut() {
        m.remove("type");
        m.remove("flip");
        m.remove("values");
        m.remove("value");
        m.remove("limits");
        m.remove("offset_x");
        m.remove("offset_y");
        m.insert("flip".into(), Value::Bool(flip));
        // No name, `null` or blank text: the rule's own name (`Mate1`), not a joint's.
        if !m.get("name").and_then(Value::as_str).is_some_and(|n| !n.trim().is_empty()) {
            m.insert("name".into(), Value::String(default_name(s, c)));
        }
    }
    let mut j = new_joint(s, &q, rule.kind, a, b, cmd)?;
    if lock_rotation {
        j.angle = concentric_turn(s, &j, cmd)?;
        j.exprs.angle = None;
        j.kind = JointKind::Slider;
        j.values.truncate(1);
        j.limits.truncate(1);
    }
    if c == Constraint::Tangent {
        // The gap is kept as the offset's expression; the radius is added to it whenever the joints
        // are solved (`reexpress`, which `add_joint`'s solve runs), so the part follows its face.
        j.exprs.offset = Some(j.exprs.offset.take().unwrap_or_else(|| format!("{} mm", j.offset)));
    }
    if j.offset != 0.0 && !j.offset.is_finite() {
        return Err(bad(cmd, "`offset` must be finite"));
    }
    j.constraint = Some(c);
    add_joint(s, j, &q)
}

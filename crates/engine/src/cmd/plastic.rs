//! Plastic (enclosure) features: Boss, Lip / Groove, Snap Fit and Rest, and plastic rules.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::BodyName;
use solidcraft_doc::FeatureKind;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::plastic::PlasticRule;
use solidcraft_doc::{Dir, FacePick, Position};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use super::features::{add_feature, check_expr};
use crate::params::{bad, bool_, direction3, expr, req_expr, str_, string_list, vec3};
use crate::schema::features::FeatureResult;
use crate::schema::plastic::{
    AssignRuleParams, AssignRuleResult, BossParams, CoreCavityParams, LipParams, ManageRulesParams, ManageRulesResult, RestParams, RuleExpressions,
    RuleInfo, RuleValuesOrError, RulesParams, RulesResult, SnapFitParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const MANAGE_RULES_CONTRACT: TypedContract<ManageRulesParams> = TypedContract::new();
const ASSIGN_RULE_CONTRACT: TypedContract<AssignRuleParams> = TypedContract::new();
const RULES_CONTRACT: TypedContract<RulesParams> = TypedContract::new();
const BOSS_CONTRACT: TypedContract<BossParams> = TypedContract::new();
const LIP_CONTRACT: TypedContract<LipParams> = TypedContract::new();
const SNAP_FIT_CONTRACT: TypedContract<SnapFitParams> = TypedContract::new();
const REST_CONTRACT: TypedContract<RestParams> = TypedContract::new();
const CORE_CAVITY_CONTRACT: TypedContract<CoreCavityParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("plastic.boss", "Boss", crate::checked!("plastic.boss", boss)).begins_edit()
        .at("PLASTIC", "CREATE")
        .icon("boss")
        .contract(&BOSS_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "position: [x,y,z] on a face; direction? (default: out of the face); diameter, height; hole_diameter?, hole_depth? (default: to the face); \
             draft? (angle), fillet? (root radius); ribs? (count), rib_thickness?, rib_length? (out from the wall), rib_offset? (below the top); body?",
            feature_common_doc!(),
        )),
    CommandSpec::new("plastic.lip", "Lip", crate::checked!("plastic.lip", lip)).begins_edit()
        .at("PLASTIC", "CREATE")
        .icon("lip")
        .contract(&LIP_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "face: [x,y,z] on the rim face of a shelled body; width, height; type?: lip|groove; gap? (groove clearance); side?: inside|outside (which rim edge); body?",
            feature_common_doc!(),
        )),
    CommandSpec::new("plastic.snap_fit", "Snap Fit", crate::checked!("plastic.snap_fit", snap_fit)).begins_edit()
        .at("PLASTIC", "CREATE")
        .icon("snap_fit")
        .contract(&SNAP_FIT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "position: [x,y,z] on a face; direction? (default: out of the face); hook: [x,y,z] (the catch's direction); length, thickness, width, catch_depth, catch_length; \
             base_height? (extends the base below the face); new_body?: bool (make a separate body instead of joining); body?",
            feature_common_doc!(),
        )),
    CommandSpec::new("plastic.rest", "Rest", crate::checked!("plastic.rest", rest)).begins_edit()
        .at("PLASTIC", "CREATE")
        .icon("rest")
        .contract(&REST_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "position: [x,y,z] on a face (the rest's centre); direction? (default: out of the face); width (round: the diameter); length? (a rectangle, along `along`); along?: [x,y,z]; \
             height; draft? (angle; default: the body's plastic rule); thickness? (wall of a hollow rest); body?",
            feature_common_doc!(),
        )),
    CommandSpec::new("plastic.core_cavity", "Core and Cavity", crate::checked!("plastic.core_cavity", core_cavity)).begins_edit()
        .at("PLASTIC", "CREATE")
        .icon("core_cavity")
        .contract(&CORE_CAVITY_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "Makes the two halves of a mold round a part, as two new bodies: the core, then the cavity (`body_names` names them in that order); \
             the part stays as it is, and what fills a hollow open only at the plane goes with the half it stands on. body? (the part; default: the only body); plane: the flat parting plane (XY|XZ|YZ|plane name|{origin?, normal}); \
             pull?: [x,y,z] (the way the cavity leaves the part; default: the plane's normal); flip?: bool (the pull the other way); \
             the stock is a box: margin? (past the part on every side, default 10 mm), or margins? [-X,+X,-Y,+Y,-Z,+Z], or corners? [[x,y,z],[x,y,z]] (opposite, square to the design; or one corner and its three neighbours, at any turn); \
             shrinkage? (percent the part's shape is larger in the mold, 0 to 50, default 0). \
             `warning` names the faces the pull cannot release (undercuts)",
            feature_common_doc!(),
        )),
    CommandSpec::new("plastic.manage_rules", "Manage Plastic Rules", crate::checked!("plastic.manage_rules", manage_rules))
        .at("PLASTIC", "SETUP")
        .icon("plastic_rule")
        .contract(&MANAGE_RULES_CONTRACT)
        .output(output_schema_for::<ManageRulesResult>)
        .params(
        "name (library or new rule; a new one starts from `from`, default ABS (1.5mm)); from?; material?; thickness?, nominal_radius?, clearance?, knife_edge?, \
         reveal_height?, thickness_variation?, draft?, max_thickness?, min_thickness?, min_draft? (expressions; `Thickness` is the rule's); active?: bool (rule for bodies without one); \
         delete?: bool (a design rule; a library rule goes back to the library values)",
    ),
    CommandSpec::new("plastic.assign_rule", "Assign Plastic Rule", crate::checked!("plastic.assign_rule", assign_rule))
        .at("PLASTIC", "SETUP")
        .icon("plastic_assign")
        .contract(&ASSIGN_RULE_CONTRACT)
        .output(output_schema_for::<AssignRuleResult>)
        .params(
        "bodies: [names]; rule: name (empty: no rule) — plastic features on these bodies take its draft and clearance as defaults",
    ),
    CommandSpec::new("plastic.rules", "List Plastic Rules", crate::checked!("plastic.rules", list_rules))
        .icon("plastic_rule")
        .noundo()
        .contract(&RULES_CONTRACT)
        .output(output_schema_for::<RulesResult>)
        .params("→ rules with their expressions and values, the active rule and the rules assigned to bodies"),
];

/// A rule as the rule commands give it back: its expressions, and its values evaluated against
/// the design's parameters (or why they don't evaluate).
fn rule_info(s: &Session, r: &PlasticRule) -> RuleInfo {
    let (vals, _) = s.doc.param_values();
    let values = match s.doc.plastic_values(&vals, r) {
        Ok(v) => RuleValuesOrError::Values(v.into()),
        Err(e) => RuleValuesOrError::Error { error: e.to_string() },
    };
    let library = PlasticRule::library().iter().any(|l| l.name == r.name);
    RuleInfo { name: r.name.clone(), material: r.material.clone(), library, expressions: RuleExpressions::from(r), values }
}

/// A reply built from its output schema's type (`schema::plastic`), so the two can't drift
/// apart.
fn typed_reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn manage_rules(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plastic.manage_rules";
    let given = str_(p, "name");
    let name = given
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.len() <= 128)
        .ok_or_else(|| bad(cmd, crate::schema::plastic::rule_name_refusal(given)))?
        .to_string();
    if bool_(p, "delete").unwrap_or(false) {
        let doc = s.doc_mut();
        let before = doc.plastic.rules.len();
        doc.plastic.rules.retain(|r| r.name != name);
        if doc.plastic.rules.len() == before {
            return Err(bad(cmd, format!("no design rule `{name}`")));
        }
        if doc.plastic_rule(&name).is_none() {
            if doc.plastic.active.as_deref() == Some(name.as_str()) {
                doc.plastic.active = None;
            }
            doc.plastic.assigned.retain(|_, r| *r != name);
        }
        return typed_reply(cmd, ManageRulesResult::Deleted { deleted: name, param_warnings: Vec::new() });
    }
    let mut rule = match s.doc.plastic_rule(&name) {
        Some(r) => r,
        None => {
            let from = str_(p, "from").unwrap_or("ABS (1.5mm)");
            let base = s.doc.plastic_rule(from).ok_or_else(|| bad(cmd, format!("no plastic rule `{from}` to start from")))?;
            PlasticRule { name: name.clone(), ..base }
        }
    };
    let before: Vec<(&'static str, String)> = rule.fields().into_iter().map(|(k, e, _)| (k, e.clone())).collect();
    if let Some(m) = str_(p, "material") {
        rule.material = m.chars().take(128).collect();
    }
    for (k, _, kind) in PlasticRule::library()[0].fields() {
        if let Some(e) = expr(p, k) {
            // `Thickness` is the rule's own: check the others with it standing in.
            let probe = e.replace("Thickness", "(1 mm)");
            // The text the rule was saved with in this field stays, given again too (#38118).
            let saved = before.iter().find(|(at, _)| *at == k).map(|(_, old)| old.replace("Thickness", "(1 mm)"));
            let kept = super::features::SavedValues::keep(&s.doc, saved.as_deref());
            check_expr(s, &probe, kind, cmd, k)?;
            drop(kept);
            // A bare length is in the design's unit: `0.1` is `0.1 in` in an inch design.
            if let Some(slot) = rule.field_mut(k) {
                *slot = s.doc.with_design_unit(&e, kind);
            }
        }
    }
    let (units, written) = super::sheet::typed_rule_units(s, p, rule.fields(), &before, &rule.units).map_err(|why| bad(cmd, why))?;
    rule.units = units;
    for (k, e) in written {
        if let Some(slot) = rule.field_mut(k) {
            *slot = e;
        }
    }
    let (vals, _) = s.doc.param_values();
    s.doc.plastic_values(&vals, &rule).map_err(|e| bad(cmd, e.to_string()))?;
    let changed = s.doc.plastic_rule(&name).as_ref() != Some(&rule);
    let doc = s.doc_mut();
    if changed {
        match doc.plastic.rules.iter_mut().find(|r| r.name == name) {
            Some(r) => *r = rule.clone(),
            None => {
                if doc.plastic.rules.len() >= 1000 {
                    return Err(EngineError::Other("too many rules".into()));
                }
                doc.plastic.rules.push(rule.clone());
            }
        }
    }
    match bool_(p, "active") {
        Some(true) => doc.plastic.active = Some(name.clone()),
        Some(false) if doc.plastic.active.as_deref() == Some(name.as_str()) => doc.plastic.active = None,
        _ => {}
    }
    s.refresh();
    let reply = ManageRulesResult::Changed { rule: Box::new(rule_info(s, &rule)), active: s.doc.plastic.active.clone(), param_warnings: Vec::new() };
    typed_reply(cmd, reply)
}

fn assign_rule(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plastic.assign_rule";
    let bodies = string_list(cmd, p, "bodies")?;
    if bodies.is_empty() || bodies.len() > 10_000 {
        return Err(bad(cmd, "`bodies` must list bodies"));
    }
    // A placed copy's name means the body it shows (#9740); the rule is kept by that body's own
    // name. The placed bodies are named once for the whole list, not once per name.
    let st = s.model.state();
    let mut frames = None;
    let bodies = bodies
        .iter()
        .map(|b| {
            if st.body(b).is_some() {
                return Ok(b.clone());
            }
            let frames = frames.get_or_insert_with(|| s.body_frames());
            frames.iter().find(|(world, ..)| world == b).map(|(_, own, _)| own.clone()).ok_or_else(|| bad(cmd, format!("no body `{b}`")))
        })
        .collect::<Result<Vec<_>>>()?;
    let rule = str_(p, "rule").map(str::trim).unwrap_or_default().to_string();
    if !rule.is_empty() && s.doc.plastic_rule(&rule).is_none() {
        return Err(bad(cmd, format!("no plastic rule `{rule}` (plastic.rules lists them)")));
    }
    let doc = s.doc_mut();
    for b in &bodies {
        if rule.is_empty() {
            doc.plastic.assigned.remove(b);
        } else {
            doc.plastic.assigned.insert(b.clone(), rule.clone());
        }
    }
    s.refresh();
    typed_reply(cmd, AssignRuleResult { bodies, rule: (!rule.is_empty()).then_some(rule), param_warnings: Vec::new() })
}

fn list_rules(s: &mut Session, _p: &Value) -> Result<Value> {
    let rules = s.doc.plastic_rules().iter().map(|r| rule_info(s, r)).collect();
    let reply = RulesResult { rules, active: s.doc.plastic.active.clone(), assigned: s.doc.plastic.assigned.clone(), param_warnings: Vec::new() };
    typed_reply("plastic.rules", reply)
}

fn rest(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plastic.rest";
    let (position, direction) = placed(s, p, cmd)?;
    let along = match p.get("along") {
        Some(v) => Some(
            direction3(v)
                .and_then(|a| a.normalized())
                .filter(|a| a.cross(direction).len() > 1e-6)
                .ok_or_else(|| bad(cmd, "`along` must be a direction across the face"))?,
        ),
        None => None,
    };
    let kind = FeatureKind::Rest {
        position: FacePick(position),
        direction: Dir(direction),
        along: along.map(Dir),
        width: required(s, p, "width", Kind::Length, cmd)?,
        length: checked(s, p, "length", Kind::Length, cmd)?,
        height: required(s, p, "height", Kind::Length, cmd)?,
        draft: checked(s, p, "draft", Kind::Angle, cmd)?,
        thickness: checked(s, p, "thickness", Kind::Length, cmd)?,
        body: str_(p, "body").map(BodyName::from),
    };
    add_feature(s, p, kind)
}

fn core_cavity(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plastic.core_cavity";
    let state = s.model.state();
    let body = match str_(p, "body") {
        Some(name) if state.body(name).is_none() => return Err(bad(cmd, format!("no body `{name}`"))),
        Some(name) => name.to_string(),
        None => match state.bodies.as_slice() {
            [only] => only.name.clone(),
            [] => return Err(bad(cmd, "there is no part to make a mold of")),
            _ => return Err(bad(cmd, "there are several bodies: give `body`")),
        },
    };
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let plane = super::features::plane_param_named(s, given("plane"), cmd, "plane")?;
    let pull = match given("pull") {
        Some(v) => Some(direction3(v).and_then(solidcraft_doc::unit_direction).ok_or_else(|| bad(cmd, "`pull` must be a direction [x, y, z]"))?),
        None => None,
    };
    if ["margin", "margins", "corners"].into_iter().filter(|k| given(k).is_some()).count() > 1 {
        return Err(bad(cmd, "the stock takes one of `margin`, `margins` and `corners`"));
    }
    let margins = match given("margins") {
        Some(v) => {
            let sides = v.as_array().ok_or_else(|| bad(cmd, MARGINS))?;
            let sides = sides.iter().map(|side| {
                let one = serde_json::json!({ "margins": side });
                required(s, &one, "margins", Kind::Length, cmd)
            });
            let sides: Vec<solidcraft_doc::Expr> = sides.collect::<Result<_>>()?;
            Some(<[solidcraft_doc::Expr; 6]>::try_from(sides).map_err(|_| bad(cmd, MARGINS))?)
        }
        None => None,
    };
    let corners = match given("corners") {
        Some(v) => {
            let points: Option<Vec<Vec3>> = v.as_array().map(|a| a.iter().filter_map(vec3).collect());
            let points = points.filter(|points| v.as_array().is_some_and(|a| a.len() == points.len()));
            let stock = match points.as_deref() {
                // The box between two corners is square to the design, which its component may not be.
                Some([a, b]) => {
                    let frame = s.active_component_frame();
                    let back = solidcraft_doc::mat_inverse(&frame).ok_or_else(|| bad(cmd, "the component's placement cannot be inverted"))?;
                    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
                    bounds.add(solidcraft_doc::apply_point(&frame, *a));
                    bounds.add(solidcraft_doc::apply_point(&frame, *b));
                    cad_geom::corner_box::corners(&bounds).map(|p| solidcraft_doc::apply_point(&back, p))
                }
                Some([o, x, y, z]) => [*o, *x, *y, *z],
                _ => return Err(bad(cmd, CORNERS)),
            };
            if cad_geom::corner_box::corner_box(stock).is_none() {
                return Err(bad(cmd, "the `corners` do not make a box: the edges from the first must be square to each other and longer than 0"));
            }
            Some(stock.map(Position))
        }
        None => None,
    };
    let kind = FeatureKind::CoreCavity {
        body: BodyName(body),
        plane,
        pull: pull.map(Dir),
        flip: bool_(p, "flip").unwrap_or(false),
        margin: checked(s, p, "margin", Kind::Length, cmd)?
            .unwrap_or_else(|| if corners.is_some() || margins.is_some() { "0" } else { "10 mm" }.into()),
        margins,
        corners,
        shrinkage: checked(s, p, "shrinkage", Kind::Unitless, cmd)?,
    };
    add_feature(s, p, kind)
}

const MARGINS: &str = "`margins` must have six values: -X, +X, -Y, +Y, -Z, +Z";
const CORNERS: &str = "`corners` must be two opposite corners of the stock, or one corner and its three neighbours, each [x, y, z]";

fn checked(s: &Session, p: &Value, k: &str, kind: Kind, cmd: &str) -> Result<Option<solidcraft_doc::Expr>> {
    match expr(p, k) {
        Some(e) => {
            check_expr(s, &e, kind, cmd, k)?;
            Ok(Some(e))
        }
        None => Ok(None),
    }
}

fn required(s: &Session, p: &Value, k: &str, kind: Kind, cmd: &str) -> Result<solidcraft_doc::Expr> {
    let e = req_expr(cmd, p, k)?;
    check_expr(s, &e, kind, cmd, k)?;
    Ok(e)
}

/// A point on a face and the direction out of it.
fn placed(s: &Session, p: &Value, cmd: &str) -> Result<(Vec3, Vec3)> {
    let at = p.get("position").and_then(vec3).ok_or_else(|| bad(cmd, "`position` must be a point [x, y, z] on a face"))?;
    let dir = match p.get("direction") {
        Some(v) => direction3(v).and_then(|d| d.normalized()).ok_or_else(|| bad(cmd, "`direction` must be a non-zero [x, y, z]"))?,
        None => super::face::face_normal_in(s, at, str_(p, "body")).ok_or_else(|| bad(cmd, "no planar face there (give `direction`)"))?,
    };
    Ok((at, dir))
}

fn boss(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plastic.boss";
    let (position, direction) = placed(s, p, cmd)?;
    let kind = FeatureKind::Boss {
        position: FacePick(position),
        direction: Dir(direction),
        diameter: required(s, p, "diameter", Kind::Length, cmd)?,
        height: required(s, p, "height", Kind::Length, cmd)?,
        hole_diameter: checked(s, p, "hole_diameter", Kind::Length, cmd)?,
        hole_depth: checked(s, p, "hole_depth", Kind::Length, cmd)?,
        draft: checked(s, p, "draft", Kind::Angle, cmd)?,
        fillet: checked(s, p, "fillet", Kind::Length, cmd)?,
        ribs: checked(s, p, "ribs", Kind::Unitless, cmd)?,
        rib_thickness: checked(s, p, "rib_thickness", Kind::Length, cmd)?,
        rib_length: checked(s, p, "rib_length", Kind::Length, cmd)?,
        rib_offset: checked(s, p, "rib_offset", Kind::Length, cmd)?,
        body: str_(p, "body").map(BodyName::from),
    };
    add_feature(s, p, kind)
}

fn lip(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plastic.lip";
    let face = p.get("face").and_then(vec3).ok_or_else(|| bad(cmd, "`face` must be a point [x, y, z] on the rim face"))?;
    let groove = match str_(p, "type").map(str::to_ascii_lowercase).as_deref() {
        None | Some("lip") => false,
        Some("groove") => true,
        Some(o) => return Err(bad(cmd, format!("unknown type `{o}` (lip or groove)"))),
    };
    let outside = match str_(p, "side").map(str::to_ascii_lowercase).as_deref() {
        None | Some("inside") => false,
        Some("outside") => true,
        Some(o) => return Err(bad(cmd, format!("unknown side `{o}` (inside or outside)"))),
    };
    let kind = FeatureKind::Lip {
        face: FacePick(face),
        width: required(s, p, "width", Kind::Length, cmd)?,
        height: required(s, p, "height", Kind::Length, cmd)?,
        groove,
        gap: checked(s, p, "gap", Kind::Length, cmd)?,
        outside: outside || bool_(p, "outside").unwrap_or(false),
        body: str_(p, "body").map(BodyName::from),
    };
    add_feature(s, p, kind)
}

fn snap_fit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plastic.snap_fit";
    let (position, direction) = placed(s, p, cmd)?;
    let hook =
        p.get("hook").and_then(direction3).and_then(|h| h.normalized()).ok_or_else(|| bad(cmd, "`hook` must be the catch's direction [x, y, z]"))?;
    if hook.cross(direction).len() < 1e-6 {
        return Err(bad(cmd, "`hook` must point across the arm"));
    }
    let kind = FeatureKind::SnapFit {
        position: FacePick(position),
        direction: Dir(direction),
        hook: Dir(hook),
        length: required(s, p, "length", Kind::Length, cmd)?,
        thickness: required(s, p, "thickness", Kind::Length, cmd)?,
        width: required(s, p, "width", Kind::Length, cmd)?,
        catch_depth: required(s, p, "catch_depth", Kind::Length, cmd)?,
        catch_length: required(s, p, "catch_length", Kind::Length, cmd)?,
        base_height: checked(s, p, "base_height", Kind::Length, cmd)?,
        new_body: bool_(p, "new_body").unwrap_or(false),
        body: str_(p, "body").map(BodyName::from),
    };
    add_feature(s, p, kind)
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use solidcraft_geom::prelude::*;
    use std::f64::consts::PI;

    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-12)
    }

    /// A placed copy's body name (`KB (K:2)`, as inspect.measure lists it) means the body it
    /// shows: the rule goes on that body, under its own name, for every placement.
    #[test]
    fn a_rule_assigned_by_a_placed_copys_name_goes_on_the_body_it_shows() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "K"}));
        run(&mut s, "solid.box", json!({"body_name": "KB", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [30, 0, 0]}));
        run(&mut s, "plastic.manage_rules", json!({"name": "Thin", "thickness": "1.2 mm"}));
        let r = run(&mut s, "plastic.assign_rule", json!({"bodies": ["KB (K:2)"], "rule": "Thin"}));
        assert_eq!(r["bodies"], json!(["KB"]), "{r}");
        assert_eq!(s.doc.plastic.assigned.get("KB").map(String::as_str), Some("Thin"));
        let err = s.execute("plastic.assign_rule", &json!({"bodies": ["KB (K:9)"], "rule": "Thin"})).unwrap_err().to_string();
        assert!(err.contains("no body `KB (K:9)`"), "{err}");
    }

    #[test]
    fn boss_with_hole_fillet_and_ribs() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 3, "body_name": "Plate"}));
        run(&mut s, "plastic.boss", json!({"position": [30, 30, 3], "diameter": 10, "height": 12, "hole_diameter": 4}));
        let want = 10800.0 + PI * 25.0 * 12.0 - PI * 4.0 * 12.0;
        assert!(rel(volume(&mut s), want) < 1e-3, "{} {want}", volume(&mut s));
        assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], 1);
        // Ribs add t·l·h each.
        let mut t = Session::default();
        run(&mut t, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
        run(
            &mut t,
            "plastic.boss",
            json!({"position": [30, 30, 3], "diameter": 10, "height": 12, "ribs": 4, "rib_thickness": 1.5, "rib_length": 6, "rib_offset": 2}),
        );
        let ribs = 4.0 * 1.5 * 6.0 * 10.0;
        // Each rib also fills a sliver between its flat inner end and the round wall.
        let v = volume(&mut t) - 10800.0 - PI * 25.0 * 12.0;
        assert!(v > ribs && v < ribs * 1.05, "{v} {ribs}");
        let mut u = Session::default();
        run(&mut u, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
        run(&mut u, "plastic.boss", json!({"position": [30, 30, 3], "diameter": 10, "height": 12, "fillet": 2, "draft": 1}));
        assert!(volume(&mut u) > 10800.0 + PI * 25.0 * 10.0);
        assert!(u.execute("plastic.boss", &json!({"position": [30, 30, 3], "diameter": 10, "height": 12, "hole_diameter": 20})).is_err());
    }

    /// A drafted boss's ribs meet the post all the way up. They started half the post's radius
    /// at the face out from its axis, so where the draft narrows the post past that, near the top
    /// of a tall thin boss, each rib stood apart from it with a slot between.
    #[test]
    fn a_drafted_bosss_ribs_meet_the_post_up_to_its_top() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
        run(
            &mut s,
            "plastic.boss",
            json!({"position": [30, 30, 3], "diameter": 5, "height": 30, "draft": "3 deg", "ribs": 4, "rib_thickness": 1, "rib_length": 3}),
        );
        // 0.5 below the top the post's radius is 2.5 − 29.5·tan 3° = 0.954; the ribs started at 1.25.
        let (z, wall) = (3.0 + 29.5, 2.5 - 29.5 * 3f64.to_radians().det_tan());
        let between = 0.5 * (wall + 1.25);
        let st = s.model.state();
        let mesh = st.bodies[0].mesh();
        let ribs = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y];
        // The ribs stand along the axes: material 2 from the axis, past the post.
        assert!(ribs.iter().all(|d| mesh.contains(Vec3::new(30.0, 30.0, z) + *d * 2.0)), "the ribs stand along the axes");
        let filled: Vec<Vec3> = ribs.into_iter().map(|d| Vec3::new(30.0, 30.0, z) + d * between).filter(|p| !mesh.contains(*p)).collect();
        assert!(filled.is_empty(), "no material between the post and its ribs at {filled:?}");
        // A post that doesn't narrow past half its radius keeps its ribs' start: a rib wider than
        // the post gains no material at its end. Height 10: the top's radius 2.5 − 10·tan 3°
        // = 1.98 > 1.25; at 9.5, (1.1, 1.9) from the axis is outside the post (2.0) and the rib.
        let mut w = Session::default();
        run(&mut w, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
        run(
            &mut w,
            "plastic.boss",
            json!({"position": [30, 30, 3], "diameter": 5, "height": 10, "draft": "3 deg", "ribs": 1, "rib_thickness": 4, "rib_length": 3}),
        );
        let st = w.model.state();
        let mesh = st.bodies[0].mesh();
        let at = |along: Vec3, out: f64| Vec3::new(30.0, 30.0, 12.5) + along * out + Vec3::Z.cross(along) * 1.9;
        let rib = ribs.into_iter().find(|d| mesh.contains(at(*d, 2.0)));
        let rib = rib.unwrap_or_else(|| panic!("the rib stands along an axis"));
        assert!(!mesh.contains(at(rib, 1.1)), "the rib's end stays where it was");
    }

    /// A boss with ribs rounds its root between the ribs: its fillet was picked at angle 0, where
    /// the first rib stands, and rounded that rib's foot instead (one more cylinder face, 0.33 mm³).
    #[test]
    fn a_boss_with_ribs_rounds_its_root_between_them() {
        let faces = |s: &Session| {
            let st = s.model.state();
            let m = solidcraft_kernel::measure(&st.bodies[0].body).unwrap();
            (m.merged.face_types.get("cylinder").copied().unwrap_or(0), m.faces)
        };
        // The fillet of radius ρ round a post of radius R: section ρ²(1 − π/4), its centre
        // ρ(10 − 3π)/(12 − 3π) out from the wall.
        let (r, rho) = (5.0_f64, 0.5_f64);
        let ring = 2.0 * PI * (r + rho * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI)) * rho * rho * (1.0 - PI / 4.0);
        for ribs in [1, 3, 4] {
            let boss = json!({"position": [30, 30, 3], "diameter": 10, "height": 12, "ribs": ribs, "rib_thickness": 1.5, "rib_length": 6});
            let mut plain = Session::default();
            run(&mut plain, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
            run(&mut plain, "plastic.boss", boss.clone());
            let mut rounded = Session::default();
            run(&mut rounded, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
            let mut p = boss;
            p["fillet"] = json!(rho);
            run(&mut rounded, "plastic.boss", p);
            // Every piece of the root between ribs is rounded, no rib's straight foot.
            let ((plain_cylinders, plain_faces), (cylinders, rounded_faces)) = (faces(&plain), faces(&rounded));
            assert_eq!(cylinders, plain_cylinders, "{ribs} ribs: a straight edge was rounded");
            assert_eq!(rounded_faces, plain_faces + ribs, "{ribs} ribs: one round per piece of the root");
            // The ribs cover asin(t/2R) each side of each: the rest of the ring is rounded.
            let open = 1.0 - ribs as f64 * 2.0 * (0.75_f64 / r).det_asin() / (2.0 * PI);
            let added = volume(&mut rounded) - volume(&mut plain);
            assert!(rel(added, ring * open) < 0.1, "{ribs} ribs: {added} vs about {}", ring * open);
        }
    }

    /// A flared boss (a negative draft) is narrowest at its foot: a hole wider than the foot is
    /// refused, as on a drafted one, instead of cutting the post off the face. It was checked
    /// against the top only: a 10.4 mm hole in a post 10 mm at the face, 10.84 at the top, left
    /// the plate and a 23 mm³ ring apart.
    #[test]
    fn a_hole_wider_than_a_flared_bosss_foot_is_refused() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
        let v0 = volume(&mut s);
        let flared = json!({"position": [30, 30, 3], "diameter": 10, "height": 12, "draft": "-2 deg", "hole_diameter": 10.4});
        let e = s.execute("plastic.boss", &flared).unwrap_err().to_string();
        assert!(e.contains("the boss hole must fit inside the boss"), "{e}");
        assert!(rel(volume(&mut s), v0) < 1e-12, "the refused boss changed nothing");
        // 5 deep, the hole ends 7 up, where the post is 5 + 7·tan 2° = 5.24 wide: it fits.
        let mut p = flared;
        p["hole_depth"] = json!(5);
        run(&mut s, "plastic.boss", p);
        assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], 1);
    }

    #[test]
    fn lip_and_groove_on_a_shelled_box() {
        let shelled = || {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 30}));
            run(&mut s, "solid.shell", json!({"faces": [[40, 25, 30]], "thickness": 2}));
            s
        };
        let mut s = shelled();
        let v0 = volume(&mut s);
        run(&mut s, "plastic.lip", json!({"face": [1, 25, 30], "width": 1, "height": 2}));
        // Inside band 1 wide along the inner edge (76 x 46): (76+2)(46+2) − 76·46 = 248, 2 high.
        assert!(rel(volume(&mut s) - v0, 248.0 * 2.0) < 1e-6, "{}", volume(&mut s) - v0);
        let mut g = shelled();
        run(&mut g, "plastic.lip", json!({"face": [1, 25, 30], "width": 1, "height": 2, "type": "groove", "side": "outside"}));
        // Outside band along the outer edge (80 x 50): 80·50 − 78·48 = 256, 2 deep.
        assert!(rel(v0 - volume(&mut g), 256.0 * 2.0) < 1e-6, "{}", v0 - volume(&mut g));
        assert!(g.execute("plastic.lip", &json!({"face": [40, 25, 0], "width": 1, "height": 2})).is_err(), "a face without an inner edge");
    }

    #[test]
    fn plastic_lip_on_a_shallow_rim_ignores_nearby_bottom_faces() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 0.05}));
        run(&mut s, "solid.shell", json!({"faces": [[40, 25, 0.05]], "thickness": 0.02}));
        let before = volume(&mut s);
        run(&mut s, "plastic.lip", json!({"face": [0.01, 25, 0.05], "width": 0.01, "height": 1}));
        // Inner rectangle: (80 - 2*0.02) by (50 - 2*0.02).
        // A 0.01 wide band adds (79.98*49.98 - 79.96*49.96)*1 = 2.5988 mm³.
        // The former slice tolerance exceeds the entire 0.05 mm body height: it
        // includes the bottom and side triangles, hiding the rim's boundary loops.
        assert!(rel(volume(&mut s) - before, 2.5988) < 1e-6);
    }

    #[test]
    fn groove_on_bottom_rim_of_rounded_shell() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": cad_values::Plane::XY, "name": "Outline"}));
        run(
            &mut s,
            "sketch.rectangle.rounded",
            json!({"p0": [-25.263865881072945, -28.541660374585607], "p1": [25.263865881072945, 28.541660374585607], "radius": 3}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 10}));
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 0]], "thickness": 2}));
        let state = s.model.state();
        let shell = &state.body("Body1").unwrap().body;
        assert!(shell.validity().is_empty(), "shell: {:?}", shell.validity());
        let (plane, band) = solidcraft_feature_plastic::lip::rim_band(shell, Vec3::new(0.0, -27.541660374585607, 0.0), 1.5, 0.0, false).unwrap();
        let cutter = solidcraft_kernel::extrude(&plane, &[band], -2.0, 0.0).unwrap();
        for body in &cutter {
            assert!(body.validity().is_empty(), "cutter: {:?}", body.validity());
        }
        let before = volume(&mut s);
        let result = s.execute("plastic.lip", &json!({"face": [0, -27.541660374585607, 0], "width": 1.5, "height": 2, "type": "groove"}));
        assert!(result.is_ok(), "{result:?}");
        let area = |w: f64, h: f64, r: f64| w * h - (4.0 - PI) * r * r;
        let w = 50.52773176214589;
        let h = 57.083320749171214;
        let groove_area = area(w - 1.0, h - 1.0, 2.5) - area(w - 4.0, h - 4.0, 1.0);
        let removed = before - volume(&mut s);
        assert!((removed - groove_area * 2.0).abs() < 0.05, "removed {removed}, expected {}", groove_area * 2.0);
        assert!(s.model.state().body("Body1").unwrap().body.validity().is_empty());
    }

    /// A lip follows its rim face when a parameter moves it (#11209): it was kept by a point
    /// only, so a taller box left the point below the rim and the lip failed.
    #[test]
    fn a_lip_and_a_groove_follow_their_rim_when_a_parameter_moves_it() {
        for groove in [false, true] {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "h", "expression": "30 mm"}));
            run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": "h"}));
            run(&mut s, "solid.shell", json!({"faces": [[40, 25, 30]], "thickness": 2}));
            let kind = if groove { "groove" } else { "lip" };
            run(&mut s, "plastic.lip", json!({"face": [1, 25, 30], "width": 1, "height": 2, "type": kind}));
            let before = volume(&mut s);
            run(&mut s, "parameters.change", json!({"name": "h", "expression": "40 mm"}));
            let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
            assert!(failing.is_empty(), "{kind}: {failing:?}");
            // 10 mm more of the shell's walls: (80·50 − 76·46) · 10, and the same band on top.
            let walls = (80.0 * 50.0 - 76.0 * 46.0) * 10.0;
            assert!(rel(volume(&mut s) - before, walls) < 1e-6, "{kind}: {} {walls}", volume(&mut s) - before);
        }
    }

    #[test]
    fn round_rim_lips_and_grooves_keep_curved_walls() {
        for (obround, tilted) in [(false, false), (true, false), (true, true)] {
            for outside in [false, true] {
                for groove in [false, true] {
                    let mut s = Session::default();
                    let plane = if tilted {
                        cad_values::Plane::new(Vec3::new(7., -3., 5.), Vec3::new(1., -1., 0.), Vec3::new(1., 1., -2.)).unwrap()
                    } else {
                        cad_values::Plane::XY
                    };
                    if obround {
                        run(&mut s, "sketch.create", json!({"plane": plane, "name": "Rim"}));
                        run(&mut s, "sketch.slot.center_to_center", json!({"p0": [-20, 0], "p1": [20, 0], "width": 40}));
                        run(&mut s, "sketch.finish", json!({}));
                        run(&mut s, "solid.extrude", json!({"sketch": "Rim", "distance": 12, "body_name": "Case"}));
                    } else {
                        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 12, "body_name": "Case"}));
                    }
                    let top = plane.origin + plane.normal() * 12.0;
                    run(&mut s, "solid.shell", json!({"faces": [top], "thickness": 2}));
                    let before = volume(&mut s);
                    run(
                        &mut s,
                        "plastic.lip",
                        json!({"face": top + plane.y * 19.0, "width": 0.8, "height": 1.5,
                        "side": if outside { "outside" } else { "inside" }, "type": if groove { "groove" } else { "lip" }, "gap": 0.2}),
                    );
                    let width = if groove { 1.0 } else { 0.8 };
                    let area = if outside { PI * (400.0 - (20.0_f64 - width).det_powi(2)) } else { PI * ((18.0_f64 + width).det_powi(2) - 324.0) };
                    let area = area + if obround { 80.0 * width } else { 0.0 };
                    let want = before + if groove { -area * 1.7 } else { area * 1.5 };
                    let check = |s: &Session| {
                        let st = s.model.state();
                        let body = &st.body("Case").unwrap().body;
                        let m = solidcraft_kernel::measure(body).unwrap();
                        assert!(
                            (m.volume - want).abs() < 0.1,
                            "obround={obround} tilted={tilted} outside={outside} groove={groove}: {} vs {want}",
                            m.volume
                        );
                        assert!(m.faces < 32, "obround={obround} tilted={tilted} outside={outside} groove={groove}: polygonal walls: {m:?}");
                        assert!(m.merged.face_types.get("cylinder").copied().unwrap_or(0) >= 3, "{m:?}");
                        assert!(body.validity().is_empty());
                    };
                    check(&s);
                    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
                }
            }
        }
    }

    /// An outside lip on a shelled cylinder of radius 40 (#20625) left a body SMLib's check
    /// refused ("Edge endpoints within face domain"), so the next join failed. The join under
    /// the floor builds and adds its 20 × 10 × 1.
    #[test]
    fn a_join_after_an_outside_lip_on_a_shelled_cylinder_builds() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 40}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S1", "distance": 20, "body_name": "Body1"}));
        run(&mut s, "solid.shell", json!({"faces": [[0, 0, 20]], "thickness": 4}));
        run(&mut s, "plastic.lip", json!({"face": [38, 0, 20], "width": 2, "height": 4, "side": "outside"}));
        let before = volume(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S2"}));
        run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [10, 5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S2", "distance": 1, "direction": "negative", "operation": "join"}));
        assert!(s.model.state().body("Body1").is_some_and(|b| b.body.validity().is_empty()));
        let after = volume(&mut s);
        assert!(rel(after, before + 200.0) < 1e-6, "{after} vs {}", before + 200.0);
    }

    #[test]
    fn lip_on_a_face_that_is_not_a_rim_says_so() {
        // The Sample Plate's top face (#892): two holes through it and the boss standing on it.
        // The lip used to run round the boss's foot, against its wall, and the join failed in
        // the boolean; it is refused as no rim instead.
        let mut s = Session::default();
        s.run_script(&crate::sample::script()).unwrap();
        let lip = json!({"body": "Plate", "face": [51.89, 45.2, 8.0], "width": "1.5 mm", "height": "3.5 mm", "side": "inside", "type": "lip"});
        let e = s.execute("plastic.lip", &lip).unwrap_err().to_string();
        assert!(e.contains("one clear opening") && e.contains("2 openings alike"), "{e}");
        // The boss alone, no holes: its foot is not an opening either.
        let mut b = Session::default();
        run(&mut b, "solid.box", json!({"length": 80, "width": 50, "height": 8, "body_name": "Plate"}));
        run(&mut b, "solid.cylinder", json!({"base": [40, 25, 8], "axis": [0, 0, 1], "radius": 12, "height": 14, "operation": "join"}));
        let e = b.execute("plastic.lip", &lip).unwrap_err().to_string();
        assert!(e.contains("stand on it"), "{e}");
    }

    #[test]
    fn snap_fit_arm_and_catch() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 4}));
        let v0 = volume(&mut s);
        run(
            &mut s,
            "plastic.snap_fit",
            json!({"position": [20, 20, 4], "hook": [1, 0, 0], "length": 15, "thickness": 1.5, "width": 6, "catch_depth": 1, "catch_length": 3}),
        );
        let want = 1.5 * 15.0 * 6.0 + 0.5 * 1.0 * 3.0 * 6.0;
        assert!(rel(volume(&mut s) - v0, want) < 1e-6, "{}", volume(&mut s) - v0);
        let m = run(&mut s, "inspect.measure", json!({}));
        assert!((m["bodies"][0]["bbox"]["max"][0].as_f64().unwrap_or(0.0) - 40.0).abs() < 1e-9);
        assert!(s.execute("plastic.snap_fit", &json!({"position": [5, 5, 4], "direction": [0, 0, 1], "hook": [0, 0, 1], "length": 15, "thickness": 1.5, "width": 6, "catch_depth": 1, "catch_length": 3})).is_err());
    }

    #[test]
    fn snap_fit_base_height_and_new_body() {
        let snap =
            json!({"position": [20, 20, 4], "hook": [1, 0, 0], "length": 15, "thickness": 1.5, "width": 6, "catch_depth": 1, "catch_length": 3});
        let arm = 1.5 * 15.0 * 6.0 + 0.5 * 1.0 * 3.0 * 6.0;
        let snap_volume = |s: &mut Session| {
            let m = run(s, "inspect.measure", json!({}));
            m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).min_by(f64::total_cmp).unwrap_or(f64::NAN)
        };
        // New body: the snap fit stands on its own, its volume exact, so it can be arrayed or moved.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 4}));
        let mut p = snap.clone();
        p["new_body"] = json!(true);
        run(&mut s, "plastic.snap_fit", p);
        assert_eq!(run(&mut s, "inspect.measure", json!({}))["body_count"], 2);
        assert!(rel(snap_volume(&mut s), arm) < 1e-6);
        // Base height adds a t·w·base_height base below the face.
        let mut t = Session::default();
        run(&mut t, "solid.box", json!({"length": 40, "width": 40, "height": 4}));
        let mut p = snap.clone();
        p["new_body"] = json!(true);
        p["base_height"] = json!(4);
        run(&mut t, "plastic.snap_fit", p);
        assert!(rel(snap_volume(&mut t), arm + 1.5 * 6.0 * 4.0) < 1e-6);
        // Joined with a base height it still builds: the base bites into the wall, so the
        // total grows only by the arm above the face, and there is still one body.
        let mut u = Session::default();
        run(&mut u, "solid.box", json!({"length": 40, "width": 40, "height": 4}));
        let v0 = volume(&mut u);
        let mut p = snap.clone();
        p["base_height"] = json!(2);
        run(&mut u, "plastic.snap_fit", p);
        assert!(rel(volume(&mut u) - v0, arm) < 1e-6);
        assert_eq!(run(&mut u, "inspect.measure", json!({}))["body_count"], 1);
    }

    #[test]
    fn plastic_sizes_below_the_minimum_are_refused_by_name() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 4}));
        let v0 = volume(&mut s);
        let snap =
            json!({"position": [20, 20, 4], "hook": [1, 0, 0], "length": 15, "thickness": 1.5, "width": 6, "catch_depth": 1, "catch_length": 3});
        for (key, tiny) in
            [("thickness", 1e-9), ("thickness", 1e-320), ("length", 1e-5), ("width", 0.005), ("catch_depth", 1e-9), ("catch_length", 1e-9)]
        {
            let mut p = snap.clone();
            p[key] = json!(tiny);
            let e = s.execute("plastic.snap_fit", &p).unwrap_err().to_string();
            assert!(e.contains(&format!("snap fit's {key} must be at least 0.01 mm")), "{key}={tiny}: {e}");
        }
        let boss = json!({"position": [20, 20, 4], "diameter": 6, "height": 5});
        // A negative root fillet was dropped without a word, a tiny one left to the kernel.
        for (key, tiny) in
            [("diameter", 1e-9), ("height", 1e-9), ("hole_diameter", 1e-9), ("rib_thickness", 1e-9), ("fillet", -2.0), ("fillet", 1e-6)]
        {
            let mut p = boss.clone();
            p[key] = json!(tiny);
            if key == "rib_thickness" {
                p["ribs"] = json!(4);
            }
            let e = s.execute("plastic.boss", &p).unwrap_err().to_string();
            assert!(e.contains(&format!("boss's {key} must be at least 0.01 mm")), "{key}={tiny}: {e}");
        }
        let e = s.execute("plastic.rest", &json!({"position": [20, 20, 4], "width": 6, "height": 1e-9})).unwrap_err().to_string();
        assert!(e.contains("rest's height must be at least 0.01 mm"), "{e}");
        assert!(rel(volume(&mut s), v0) < 1e-9, "the refused features changed nothing");
        // The minimum itself still builds.
        let mut p = snap.clone();
        p["thickness"] = json!(0.01);
        run(&mut s, "plastic.snap_fit", p);
        // A root fillet of 0 is none: the plain post, π·3²·5.
        let mut b = Session::default();
        run(&mut b, "solid.box", json!({"length": 40, "width": 40, "height": 4}));
        let mut p = boss;
        p["fillet"] = json!(0);
        run(&mut b, "plastic.boss", p);
        assert!(rel(volume(&mut b) - 6400.0, PI * 9.0 * 5.0) < 1e-3, "{}", volume(&mut b));
    }

    /// A rule's name is 1 to 128 bytes once spaces at either end are dropped. A name over that says
    /// how long it is and what the limit is.
    #[test]
    fn a_rule_name_over_the_limit_says_how_long_it_is() {
        let mut s = Session::default();
        for (name, bytes) in [("n".repeat(129), 129), ("é".repeat(65), 130), (format!("  {}  ", "n".repeat(200)), 200)] {
            let error = s.execute("plastic.manage_rules", &json!({"name": name})).unwrap_err().to_string();
            assert!(error.contains(&format!("is {bytes} bytes")) && error.contains("at most 128"), "{bytes} bytes: {error}");
        }
    }

    /// A name that is empty, only spaces, or not text is still a name that was not given.
    #[test]
    fn an_empty_or_untextual_rule_name_is_still_required() {
        let mut s = Session::default();
        for name in [json!(""), json!("   "), json!(null), json!(true)] {
            let error = s.execute("plastic.manage_rules", &json!({"name": name})).unwrap_err().to_string();
            assert!(error.contains("`name` is required"), "{name}: {error}");
        }
    }

    /// 128 bytes are taken, as 128 letters or as 64 letters of two bytes each.
    #[test]
    fn a_rule_name_of_128_bytes_is_taken() {
        let mut s = Session::default();
        for name in ["n".repeat(128), "é".repeat(64)] {
            run(&mut s, "plastic.manage_rules", json!({"name": name}));
            assert!(s.doc.plastic_rule(&name).is_some(), "{name}");
        }
    }

    #[test]
    fn enclosure_snap_fit_follows_resized_front_wall() {
        let mut s = Session::default();
        let script: Value =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/examples/acceptance/sensor_enclosure.json"))).unwrap();
        s.run_script(&script).unwrap();
        let feature = s.doc.find_feature("SnapFit1").unwrap().clone();
        run(&mut s, "parameters.change", json!({"name":"board_d","expression":"50 mm"}));
        let before = s.model.state_before(feature.id);
        let name = feature.face_names.first().unwrap();
        let point = solidcraft_doc::naming::point_on_face(&before, name, Vec3::new(0., -28., 20.))
            .expect("the original wall identity survives merged pieces");
        assert!((point - Vec3::new(0., -33., 20.)).len() < 1e-8, "{point:?}");
        assert!(s.model.results.iter().all(|result| result.error.is_none()));
        let check = |session: &Session| {
            let before = session.model.state_before(feature.id);
            let after = &session.model.result(feature.id).unwrap().state;
            let old = before.body("Case").unwrap();
            let body = after.body("Case").unwrap();
            let added = solidcraft_kernel::measure(&body.body).unwrap().volume - solidcraft_kernel::measure(&old.body).unwrap().volume;
            // Rectangular arm + triangular catch; the small attachment overlap lies inside the wall.
            assert!((added - (8. * 1.2 + 0.8 * 1.5 / 2.) * 6.).abs() < 0.05, "{added}");
            let mesh = body.mesh();
            assert!(mesh.contains(Vec3::new(0., -29., 19.4)), "the arm follows the inner wall");
            assert!(mesh.contains(Vec3::new(0., -25.9, 20.2)), "the catch follows the arm");
            assert!(!mesh.contains(Vec3::new(0., -22., 19.4)), "the old arm placement is empty");
            assert!(!mesh.contains(Vec3::new(0., -24., 19.4)), "the arm ends at its specified length");
        };
        check(&s);
        let cold = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(cold.model.results.iter().all(|result| result.error.is_none()));
        check(&cold);
    }

    fn plate() -> (Session, f64) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 3}));
        let v0 = volume(&mut s);
        (s, v0)
    }

    #[test]
    fn rest_pads() {
        // Rectangle 20 x 10, 4 high: 800.
        let (mut s, v0) = plate();
        run(&mut s, "plastic.rest", json!({"position": [30, 30, 3], "width": 10, "length": 20, "along": [1, 0, 0], "height": 4}));
        assert!(rel(volume(&mut s) - v0, 800.0) < 1e-6, "{}", volume(&mut s) - v0);
        let m = run(&mut s, "inspect.measure", json!({}));
        assert!((m["bodies"][0]["bbox"]["max"][2].as_f64().unwrap_or(0.0) - 7.0).abs() < 1e-9);
        // Round, diameter 10: π·25·4.
        let (mut r, v0) = plate();
        run(&mut r, "plastic.rest", json!({"position": [30, 30, 3], "width": 10, "height": 4}));
        assert!(rel(volume(&mut r) - v0, PI * 25.0 * 4.0) < 1e-3, "{}", volume(&mut r) - v0);
        // Hollow, wall 1: (20·10 − 18·8)·4 = 224.
        let (mut h, v0) = plate();
        run(&mut h, "plastic.rest", json!({"position": [30, 30, 3], "width": 10, "length": 20, "height": 4, "thickness": 1}));
        assert!(rel(volume(&mut h) - v0, 224.0) < 1e-6, "{}", volume(&mut h) - v0);
        // Drafted 2°: the section shrinks by 2·s·tan 2° each way at height s.
        let (mut d, v0) = plate();
        run(&mut d, "plastic.rest", json!({"position": [30, 30, 3], "width": 10, "length": 20, "height": 4, "draft": "2 deg"}));
        let a = 2f64.to_radians().det_tan();
        let want = 800.0 - a * 30.0 * 16.0 + 4.0 / 3.0 * a * a * 64.0;
        assert!(rel(volume(&mut d) - v0, want) < 1e-6, "{} {want}", volume(&mut d) - v0);
        // A wall thicker than half the width, or a draft that closes the top, is refused.
        assert!(d.execute("plastic.rest", &json!({"position": [10, 10, 3], "width": 4, "height": 4, "thickness": 2})).is_err());
        assert!(d.execute("plastic.rest", &json!({"position": [10, 10, 3], "width": 4, "height": 40, "draft": 10})).is_err());
    }

    /// The part of #34016: 40 x 30 at z = 0, `height` high, every wall leaning in by 1/10 (atan 0.1 in degrees).
    fn leaning(height: f64) -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": height, "taper": -5.710593137499643, "name": "Pad", "body_name": "Part"}));
        s
    }

    /// The leaning part's volume, by the prismoidal rule.
    fn leaning_volume(height: f64) -> f64 {
        let section = |z: f64| (40.0 - 0.2 * z) * (30.0 - 0.2 * z);
        height / 6.0 * (section(0.0) + 4.0 * section(height / 2.0) + section(height))
    }

    fn body_volume(s: &mut Session, name: &str) -> f64 {
        let m = run(s, "inspect.measure", json!({"bodies": [name]}));
        m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    }

    fn mold_is(s: &mut Session, core: f64, cavity: f64) {
        let (c, v) = (body_volume(s, "Core"), body_volume(s, "Cavity"));
        assert!(rel(c, core) < 1e-9 && rel(v, cavity) < 1e-9, "core {c}, not {core}; cavity {v}, not {cavity}");
    }

    /// #34016: the core is the plain block under the plane and the cavity is the block above it
    /// less the part, whether the stock is given by its corners or by margins. The part stays,
    /// and the mold follows it.
    #[test]
    fn a_mold_is_the_stock_less_the_part_on_both_sides_of_the_plane() {
        let part = leaning_volume(20.0);
        assert!(rel(part, 63920.0 / 3.0) < 1e-12);
        let stocks = [json!({"corners": [[-10, -10, -20], [50, 40, 40]]}), json!({"margins": [10, "1 cm", 10, 10, 20, 20]})];
        for stock in stocks {
            let mut s = leaning(20.0);
            let mut p = stock.clone();
            p["plane"] = json!("XY");
            p["pull"] = json!([0, 0, 1]);
            p["name"] = json!("Mold");
            let r = run(&mut s, "plastic.core_cavity", p);
            assert_eq!(r["created_bodies"], json!(["Core", "Cavity"]), "{r}");
            assert!(r.get("warning").is_none_or(Value::is_null), "every wall leans the right way: {r}");
            mold_is(&mut s, 60000.0, 296_080.0 / 3.0);
            assert!(rel(body_volume(&mut s, "Part"), part) < 1e-9);

            let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
            let mut again = Session::new(doc);
            again.refresh();
            mold_is(&mut again, 60000.0, 296_080.0 / 3.0);

            // A part half as high: the corners stay, the margins move with it.
            run(&mut s, "timeline.edit", json!({"feature": "Pad", "set": {"extent.distance": 10}}));
            let above = if stock.get("corners").is_some() { 40.0 } else { 30.0 };
            mold_is(&mut s, 60000.0, 3000.0 * above - leaning_volume(10.0));
        }
    }

    /// The shrinkage (2 %, so 1.02³ the volume) makes the part's shape larger in the mold alone, and the parting line stays
    /// in the plane.
    #[test]
    fn a_molds_shrinkage_grows_the_shape_and_not_the_part() {
        let mut s = leaning(20.0);
        run(&mut s, "plastic.core_cavity", json!({"plane": "XY", "corners": [[-10, -10, -20], [50, 40, 40]], "shrinkage": 2}));
        mold_is(&mut s, 60000.0, 120_000.0 - leaning_volume(20.0) * 1.061208);
        assert!(rel(body_volume(&mut s, "Part"), leaning_volume(20.0)) < 1e-9);
    }

    /// A pull the other way changes which half is the cavity.
    #[test]
    fn a_reversed_pull_swaps_the_halves() {
        for pull in [json!({"flip": true}), json!({"pull": [0, 0, -1]})] {
            let mut s = leaning(20.0);
            let mut p = pull;
            p["plane"] = json!("XY");
            p["corners"] = json!([[50, 40, 40], [-10, -10, -20]]);
            run(&mut s, "plastic.core_cavity", p);
            mold_is(&mut s, 296_080.0 / 3.0, 60000.0);
        }
    }

    /// A part the pull cannot release still gets its mold, and the reply names the faces: the
    /// wall of a hole across the pull, and the leaning walls under a plane half way up.
    #[test]
    fn a_mold_names_the_faces_the_pull_cannot_release() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
        let r = run(&mut s, "plastic.core_cavity", json!({"plane": "XY"}));
        assert!(r.get("warning").is_none_or(Value::is_null), "upright walls slide out: {r}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "solid.hole", json!({"position": [40, 15, 10], "diameter": 6, "name": "Side"}));
        let hole = s.doc.features.last().unwrap().id;
        let r = run(&mut s, "plastic.core_cavity", json!({"plane": "XY"}));
        let warning = r["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("cannot release the part from the cavity") && warning.contains(&format!("F{hole}:")), "{r}");
        assert!(!warning.contains("from the core"), "{r}");

        // A round bar out of the +X side is held as the hole is; a groove open at the top is not.
        for (z, operation, held) in [(10, "join", true), (20, "cut", false)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
            run(&mut s, "sketch.circle.center", json!({"center": [15, z], "radius": 3, "id": "c"}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 60, "operation": operation}));
            let r = run(&mut s, "plastic.core_cavity", json!({"plane": "XY"}));
            let warning = r["warning"].as_str().unwrap_or_default();
            assert_eq!(warning.contains("cannot release the part from the cavity") && warning.contains(":side:c"), held, "{r}");
            assert_eq!(warning.is_empty(), !held, "{r}");
        }

        let mut s = leaning(20.0);
        let r = run(&mut s, "plastic.core_cavity", json!({"plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}}));
        let warning = r["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("cannot release the part from the core"), "{r}");
        assert_eq!(warning.matches(":side:").count(), 4, "the four walls: {r}");
        assert!(!warning.contains("from the cavity"), "{r}");
    }

    /// A 40 x 30 x 20 box, hollowed 2 mm inside its walls from `from` to `to` along z.
    fn hollowed(from: f64, to: f64) -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "name": "Block"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [2, 2, from], "length": 36, "width": 26, "height": to - from, "operation": "cut", "name": "Hollow"}),
        );
        s
    }

    /// What fills a lid's inside touches only the core, so the core has it and the mold opens:
    /// with the lid on the plane, larger in the mold, and under the plane, where the cavity has
    /// it. A cup open at the top needs no such piece.
    #[test]
    fn the_inside_of_a_lid_goes_with_the_half_it_stands_on() {
        let (block, plug) = (60.0 * 50.0, 36.0 * 26.0 * 18.0);
        let k: f64 = 1.02;
        let grown = (40.0 * k + 20.0) * (30.0 * k + 20.0);
        for (from, to, p, core, cavity) in [
            (-5.0, 18.0, json!({"plane": "XY"}), block * 10.0 + plug, block * 30.0 - 24000.0),
            (-5.0, 18.0, json!({"plane": "XY", "shrinkage": 2}), grown * 10.0 + plug * 1.061208, grown * (20.0 * k + 10.0) - 24000.0 * 1.061208),
            (2.0, 25.0, json!({"plane": {"origin": [0, 0, 20], "normal": [0, 0, 1]}}), block * 30.0 - 24000.0, block * 10.0 + plug),
            (2.0, 25.0, json!({"plane": "XY"}), block * 10.0, block * 30.0 - 24000.0 + plug),
        ] {
            let mut s = hollowed(from, to);
            let r = run(&mut s, "plastic.core_cavity", p.clone());
            assert!(r.get("warning").is_none_or(Value::is_null), "{p}: {r}");
            mold_is(&mut s, core, cavity);
        }

        // The lid's height changes, and the core's piece with it.
        let mut s = hollowed(-5.0, 18.0);
        run(&mut s, "plastic.core_cavity", json!({"plane": "XY"}));
        run(&mut s, "timeline.edit", json!({"feature": "Hollow", "set": {"height": 20}}));
        mold_is(&mut s, block * 10.0 + 36.0 * 26.0 * 15.0, block * 30.0 - 24000.0);

        // A ledge inside the lid holds the core, and not the cavity.
        let mut s = hollowed(-5.0, 18.0);
        run(&mut s, "solid.box", json!({"corner": [2, 2, 4], "length": 5, "width": 26, "height": 3, "operation": "join", "name": "Ledge"}));
        let ledge = s.doc.features.last().unwrap().id;
        let r = run(&mut s, "plastic.core_cavity", json!({"plane": "XY"}));
        let warning = r["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("cannot release the part from the core") && warning.contains(&format!("F{ledge}:")), "{r}");
        assert!(!warning.contains("from the cavity"), "{r}");
    }

    /// Nothing can take the filling out of a closed hollow: each half keeps its share, and the
    /// reply says that it is a piece of its own.
    #[test]
    fn the_filling_of_a_closed_hollow_stays_a_piece_of_its_own() {
        for (level, core, cavity) in [(0.0, 0.0, 36.0 * 26.0 * 16.0), (10.0, 36.0 * 26.0 * 8.0 - 12000.0, 36.0 * 26.0 * 8.0 + 12000.0)] {
            let mut s = hollowed(2.0, 18.0);
            let r = run(&mut s, "plastic.core_cavity", json!({"plane": {"origin": [0, 0, level], "normal": [0, 0, 1]}}));
            let warning = r["warning"].as_str().unwrap_or_default();
            assert!(warning.contains("the cavity comes out in 2 separate pieces"), "{r}");
            assert_eq!(warning.contains("the core comes out in 2 separate pieces"), level > 0.0, "{r}");
            let (below, above) = (3000.0 * (level + 10.0), 3000.0 * (30.0 - level));
            mold_is(&mut s, below + core, above - 24000.0 + cavity);
        }
    }

    /// A ball leaves both halves when it is parted at its middle, and holds the half its middle
    /// lies in when it is parted anywhere else. The rounds and corners of a part with rounded
    /// edges lean the way its walls do.
    #[test]
    fn a_mold_tells_a_ball_and_rounded_edges_that_come_free_from_those_that_do_not() {
        for (level, held) in [(0.0, None), (2.0, Some("core")), (-2.0, Some("cavity"))] {
            let mut s = Session::default();
            run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 10, "body_name": "Ball"}));
            let r = run(&mut s, "plastic.core_cavity", json!({"plane": {"origin": [0, 0, level], "normal": [0, 0, 1]}}));
            let warning = r["warning"].as_str().unwrap_or_default();
            match held {
                None => assert!(warning.is_empty(), "{r}"),
                Some(half) => {
                    assert!(warning.contains(&format!("cannot release the part from the {half}")), "at {level}: {r}");
                    assert_eq!(warning.matches("the part from the").count(), 1, "at {level}: {r}");
                    assert!(!warning.contains("not known"), "at {level}: {r}");
                }
            }
            // The cap over `level`, by its height.
            let cap = |h: f64| std::f64::consts::PI * h * h * (30.0 - h) / 3.0;
            let side = 40.0 * 40.0;
            mold_is(&mut s, side * (20.0 + level) - cap(10.0 + level), side * (20.0 - level) - cap(10.0 - level));
        }

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
        let edges = json!([[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10], [20, 0, 20], [40, 15, 20], [20, 30, 20], [0, 15, 20]]);
        run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 4}));
        run(&mut s, "solid.cylinder", json!({"base": [20, 15, 20], "radius": 6, "height": 8, "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": [[26, 15, 28], [26, 15, 20]], "radius": 1.5}));
        let r = run(&mut s, "plastic.core_cavity", json!({"plane": "XY"}));
        assert!(r.get("warning").is_none_or(Value::is_null), "every round leans the way its wall does: {r}");
    }

    /// In a component that was moved and turned, the plane, pull and corners are read where the
    /// design shows them.
    #[test]
    fn a_mold_in_a_moved_component_goes_round_the_part_where_it_is_shown() {
        let mut s = Session::default();
        let tool = run(&mut s, "component.create", json!({"name": "Tool"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
        // A quarter turn about X takes the part to y -20..0, z 0..30, then up 100.
        run(&mut s, "occurrence.ground", json!({"occurrence": tool["occurrence"], "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": tool["occurrence"], "translate": [5, 0, 100], "axis": [1, 0, 0], "angle": "90 deg"}));
        run(
            &mut s,
            "plastic.core_cavity",
            json!({"plane": {"origin": [0, 0, 100], "normal": [0, 0, 1]}, "pull": [0, 0, 1], "corners": [[-5, -30, 90], [55, 10, 140]]}),
        );
        mold_is(&mut s, 60.0 * 40.0 * 10.0, 60.0 * 40.0 * 40.0 - 24000.0);
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Core"]}));
        let max = &m["bodies"][0]["bbox"]["max"];
        assert!((max[2].as_f64().unwrap_or(f64::NAN) - 100.0).abs() < 1e-6, "{m}");
    }

    /// A stock given by its corners stays the box it is whatever its component's turn: two corners
    /// are read square to the design in a component turned by 30°, and once the component turns
    /// further, the four corners Edit Feature sends keep the box while the shrinkage changes.
    #[test]
    fn a_molds_stock_keeps_its_turn_with_its_component() {
        let mut s = Session::default();
        let tool = run(&mut s, "component.create", json!({"name": "Tool"}));
        run(&mut s, "occurrence.ground", json!({"occurrence": tool["occurrence"], "grounded": false}));
        let turn = |s: &mut Session, angle: &str| {
            run(s, "occurrence.move", json!({"occurrence": tool["occurrence"], "axis": [0, 0, 1], "angle": angle}));
        };
        turn(&mut s, "30 deg");
        run(&mut s, "solid.box", json!({"corner": [-20, -15, 0], "length": 40, "width": 30, "height": 20}));
        // Square to the design: 100 by 80, from z = -20 to 40.
        run(&mut s, "plastic.core_cavity", json!({"plane": "XY", "corners": [[60, 40, 40], [-40, -40, -20]], "name": "Mold"}));
        let (core, cavity) = (100.0 * 80.0 * 20.0, 100.0 * 80.0 * 40.0 - 24000.0);
        mold_is(&mut s, core, cavity);
        let m = run(&mut s, "inspect.measure", json!({"bodies": ["Core"]}));
        let max: Vec<f64> = m["bodies"][0]["bbox"]["max"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
        assert!((max[0] - 60.0).abs() < 1e-6 && (max[1] - 40.0).abs() < 1e-6, "square to the design: {m}");

        turn(&mut s, "45 deg");
        mold_is(&mut s, core, cavity);
        let frame = s.active_component_frame();
        let solidcraft_doc::FeatureKind::CoreCavity { corners: Some(saved), .. } = &s.doc.features.last().unwrap().kind else {
            panic!("the corners are kept")
        };
        let shown = saved.map(|c| solidcraft_doc::apply_point(&frame, c.0)).map(|p| [p.x, p.y, p.z]);
        let p = json!({"plane": "XY", "corners": shown, "shrinkage": 2});
        run(&mut s, "timeline.redefine", json!({"feature": "Mold", "command": "plastic.core_cavity", "params": p, "world": true}));
        mold_is(&mut s, core, 100.0 * 80.0 * 40.0 - 24000.0 * 1.061208);
        // As the timeline prints them, in the component's own coordinates.
        let solidcraft_doc::FeatureKind::CoreCavity { corners: Some(saved), .. } = &s.doc.features.last().unwrap().kind else {
            panic!("the corners are kept")
        };
        let p = json!({"plane": "XY", "corners": saved.map(|c| [c.0.x, c.0.y, c.0.z])});
        run(&mut s, "timeline.redefine", json!({"feature": "Mold", "command": "plastic.core_cavity", "params": p}));
        mold_is(&mut s, core, cavity);
    }

    /// A mold copied with its part into a component turned another way keeps its stock.
    #[test]
    fn a_mold_copied_into_a_turned_component_keeps_its_stock() {
        for angle in ["10 deg", "45 deg"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-10, -10, -10], "length": 20, "width": 20, "height": 20, "body_name": "Part", "name": "Pad"}));
            run(&mut s, "plastic.core_cavity", json!({"plane": "XY", "corners": [[-20, -20, -20], [20, 20, 20]], "name": "Mold"}));
            run(&mut s, "timeline.copy", json!({"features": ["Pad", "Mold"]}));
            let other = run(&mut s, "component.create", json!({"name": "Other"}));
            run(&mut s, "occurrence.ground", json!({"occurrence": other["occurrence"], "grounded": false}));
            run(&mut s, "occurrence.move", json!({"occurrence": other["occurrence"], "axis": [0, 0, 1], "angle": angle}));
            run(&mut s, "timeline.paste", json!({}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{angle}: {:?}", s.model.results.iter().find_map(|r| r.error.clone()));
            let m = run(&mut s, "inspect.measure", json!({}));
            let halves: Vec<f64> = m["bodies"].as_array().unwrap().iter().filter_map(|b| b["volume_mm3"].as_f64()).filter(|v| *v > 8001.0).collect();
            // Each half 40 by 40 by 20, less half the part.
            assert!(halves.len() == 4 && halves.iter().all(|v| rel(*v, 28000.0) < 1e-9), "{angle}: {m}");
        }
    }

    #[test]
    fn a_mold_that_cannot_be_made_says_why() {
        let mut s = leaning(20.0);
        let steps = s.doc.features.len();
        for (p, why) in [
            (json!({"plane": "XY", "pull": [1, 0, 0]}), "runs along the parting plane"),
            (json!({"plane": "XY", "margin": 0}), "reach past the part on every side"),
            (json!({"plane": "XY", "corners": [[-10, -10, 0], [50, 40, 40]]}), "it does not on -Z"),
            (json!({"plane": {"origin": [0, 0, 90], "normal": [0, 0, 1]}}), "leaves no stock for the cavity"),
            (json!({"plane": "XY", "shrinkage": 80}), "from 0 to 50 percent"),
            (json!({"plane": "XY", "margin": 5, "margins": [1, 1, 1, 1, 1, 1]}), "takes one of"),
            (json!({"plane": "XY", "margins": [1, 1, 1]}), "six values"),
            (json!({"plane": "XY", "corners": [[-10, -10, -20], [50, -10, -20], [-10, 40, -20]]}), "one corner and its three neighbours"),
            (json!({"plane": "XY", "corners": [[-10, -10, -20], [50, 0, -20], [-10, 40, -20], [-10, -10, 40]]}), "do not make a box"),
            (json!({"plane": "XY", "body": "Nope"}), "no body `Nope`"),
        ] {
            let error = s.execute("plastic.core_cavity", &p).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(error.contains(why), "{p}: {error}");
            assert_eq!(s.doc.features.len(), steps, "{p} leaves nothing behind");
        }
    }

    #[test]
    fn plastic_rules_library_edit_and_assign() {
        let (mut s, v0) = plate();
        let list = run(&mut s, "plastic.rules", json!({}));
        assert_eq!(list["rules"].as_array().map(Vec::len), Some(6));
        assert_eq!(list["rules"][0]["name"], "ABS (1.5mm)");
        assert_eq!(list["rules"][0]["values"]["nominal_radius"], 0.75);
        assert_eq!(list["rules"][3]["values"]["thickness"].as_f64().map(|t| (t - 2.54).abs() < 1e-9), Some(true));
        // A new rule from ABS: Thickness-based values follow its thickness.
        let r = run(&mut s, "plastic.manage_rules", json!({"name": "Thick ABS", "thickness": 3, "draft": "1.5 deg"}));
        assert_eq!(r["rule"]["values"]["nominal_radius"], 1.5);
        assert!(s.execute("plastic.manage_rules", &json!({"name": "Bad", "draft": "3 mm"})).is_err());
        // Assigned to the plate: a boss without a draft takes the rule's 1.5°.
        let body = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["name"].as_str().unwrap_or_default().to_string();
        run(&mut s, "plastic.assign_rule", json!({"bodies": [body], "rule": "Thick ABS"}));
        run(&mut s, "plastic.boss", json!({"position": [30, 30, 3], "diameter": 10, "height": 12}));
        let rt = 5.0 - 12.0 * 1.5f64.to_radians().det_tan();
        let want = PI * 12.0 / 3.0 * (25.0 + 5.0 * rt + rt * rt);
        assert!(rel(volume(&mut s) - v0, want) < 1e-3, "{} {want}", volume(&mut s) - v0);
        // Editing the rule rebuilds the boss.
        run(&mut s, "plastic.manage_rules", json!({"name": "Thick ABS", "draft": "0 deg"}));
        assert!(rel(volume(&mut s) - v0, PI * 25.0 * 12.0) < 1e-3, "{}", volume(&mut s) - v0);
        assert!(s.execute("plastic.assign_rule", &json!({"bodies": [body], "rule": "Nope"})).is_err());
        assert!(s.execute("plastic.assign_rule", &json!({"bodies": ["Nope"], "rule": "Thick ABS"})).is_err());
    }

    /// #9623: `Thickness` in a rule's expressions is the rule's thickness, also when the design
    /// has a parameter of that name; the rule's own `thickness` may still use that parameter.
    #[test]
    fn thickness_in_a_plastic_rule_is_the_rules_even_beside_a_parameter_of_that_name() {
        let values = |param: Option<&str>, thickness: &str| -> Value {
            let mut s = Session::default();
            if let Some(e) = param {
                run(&mut s, "parameters.add", json!({"name": "Thickness", "expression": e}));
            }
            run(&mut s, "plastic.manage_rules", json!({"name": "Thick ABS", "thickness": thickness, "clearance": "Thickness / 10"}))["rule"]["values"]
                .clone()
        };
        let want = values(None, "3 mm");
        assert_eq!((want["thickness"].as_f64(), want["nominal_radius"].as_f64()), (Some(3.0), Some(1.5)), "{want}");
        assert!(want["clearance"].as_f64().is_some_and(|c| (c - 0.3).abs() < 1e-12), "{want}");
        assert!(want["thickness_variation"].as_f64().is_some_and(|v| (v - 0.45).abs() < 1e-12), "{want}");
        assert_eq!(values(Some("10 mm"), "3 mm"), want);
        assert_eq!(values(Some("3 mm"), "Thickness"), want);
    }

    #[test]
    fn groove_takes_the_rule_clearance() {
        let mut g = Session::default();
        run(&mut g, "solid.box", json!({"length": 80, "width": 50, "height": 30}));
        run(&mut g, "solid.shell", json!({"faces": [[40, 25, 30]], "thickness": 2}));
        let v0 = volume(&mut g);
        run(&mut g, "plastic.manage_rules", json!({"name": "ABS (1.5mm)", "active": true}));
        run(&mut g, "plastic.lip", json!({"face": [1, 25, 30], "width": 1, "height": 2, "type": "groove", "side": "outside"}));
        // Width and depth grow by the 0.1 clearance: (80·50 − 77.8·47.8)·2.1.
        let want = (4000.0 - 77.8 * 47.8) * 2.1;
        assert!(rel(v0 - volume(&mut g), want) < 1e-6, "{} {want}", v0 - volume(&mut g));
    }

    /// A rule reads a bare number beside a parameter in the design's unit, as a feature does
    /// (#9015): in an inch design with `w` at 0.2 in, a clearance of `w - 0.19` is 0.01 in
    /// (0.254 mm), not 5.08 mm less 0.19 mm, and a groove widens by it.
    #[test]
    fn a_rule_reads_a_bare_number_beside_a_parameter_in_the_designs_unit() {
        let grooved = |thickness: &str, clearance: &str| {
            let mut s = Session::default();
            run(&mut s, "document.units", json!({"units": "in"}));
            run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
            let reply = run(&mut s, "plastic.manage_rules", json!({"name": "P", "thickness": thickness, "clearance": clearance, "active": true}));
            run(&mut s, "solid.box", json!({"length": "80 mm", "width": "50 mm", "height": "30 mm", "corner": [0, 0, 0]}));
            run(&mut s, "solid.shell", json!({"faces": [[40, 25, 30]], "thickness": "2 mm"}));
            let v0 = volume(&mut s);
            run(&mut s, "plastic.lip", json!({"face": [1, 25, 30], "width": "1 mm", "height": "2 mm", "type": "groove", "side": "outside"}));
            let values = &reply["rule"]["values"];
            (values["thickness"].as_f64().unwrap_or(f64::NAN), values["clearance"].as_f64().unwrap_or(f64::NAN), v0 - volume(&mut s))
        };
        let (thickness, clearance, cut) = grooved("w - 0.1", "w - 0.19");
        assert!((thickness - 2.54).abs() < 1e-9 && (clearance - 0.254).abs() < 1e-9, "{thickness} mm thick, clearance {clearance} mm");
        // Width and depth grow by the clearance: (80·50 − (78 − 2·0.254)(48 − 2·0.254))·(2 + 0.254).
        let want = (4000.0 - 77.492 * 47.492) * 2.254;
        assert!(rel(cut, want) < 1e-6, "{cut} {want}");
        let (_, _, explicit) = grooved("0.1 in", "0.01 in");
        assert!(rel(cut, explicit) < 1e-9, "{cut} {explicit}");
    }

    /// The Plastic Rules dialog sends every field on OK. An OK that changes only the material
    /// restates a 0.62 inch design's thickness `w - 0.15` as it was: it stays 4.93 mm.
    #[test]
    fn restating_an_old_rules_fields_while_changing_its_material_keeps_its_thickness() {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2 in"}));
        run(&mut s, "plastic.manage_rules", json!({"name": "P", "thickness": "w - 0.15", "active": true}));
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        for rule in saved["plastic"]["rules"].as_array_mut().unwrap() {
            rule.as_object_mut().unwrap().remove("units");
        }
        let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        let mut p = serde_json::Map::new();
        p.insert("name".into(), json!("P"));
        for (k, text, _) in old.doc.plastic_rule("P").unwrap().fields() {
            if !text.is_empty() {
                p.insert(k.into(), json!(text));
            }
        }
        p.insert("material".into(), json!("Nylon 6"));
        let reply = run(&mut old, "plastic.manage_rules", Value::Object(p));
        let thickness = reply["rule"]["values"]["thickness"].as_f64().unwrap_or(f64::NAN);
        assert!((thickness - 4.93).abs() < 1e-9, "{thickness} mm: {reply}");
        let rule = old.doc.plastic_rule("P").unwrap();
        assert_eq!((rule.material.as_str(), rule.units.as_str()), ("Nylon 6", ""));
    }

    /// What is typed into a rule reads in the design's unit, even when the rule was typed in
    /// another one: the thickness `w - 0.15` keeps its inches, now written, and a clearance of
    /// `w - 4` typed in millimetres is 1.08 mm.
    #[test]
    fn what_is_typed_into_a_rule_after_a_units_switch_reads_in_the_new_unit() {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2 in"}));
        run(&mut s, "plastic.manage_rules", json!({"name": "P", "thickness": "w - 0.15", "active": true}));
        run(&mut s, "document.units", json!({"units": "mm"}));
        let reply = run(&mut s, "plastic.manage_rules", json!({"name": "P", "thickness": "w - 0.15", "clearance": "w - 4"}));
        let values = &reply["rule"]["values"];
        let (thickness, clearance) = (values["thickness"].as_f64().unwrap_or(f64::NAN), values["clearance"].as_f64().unwrap_or(f64::NAN));
        assert!((thickness - 1.27).abs() < 1e-9 && (clearance - 1.08).abs() < 1e-9, "{reply}");
        let rule = s.doc.plastic_rule("P").unwrap();
        assert_eq!((rule.thickness.as_str(), rule.units.as_str()), ("w - 0.15 in", ""));
    }

    /// When two bodies touch flush, `plastic.boss`, `plastic.snap_fit`, and `plastic.rest` with
    /// `body` and no explicit `direction` must read the outward face normal from the named body,
    /// not an earlier touching body whose face normal points the opposite way.
    #[test]
    fn placed_plastic_features_respect_body_for_face_normal() {
        let make = || {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Bottom"}));
            run(
                &mut s,
                "solid.box",
                json!({"corner": [0, 0, 10], "length": 20, "width": 20, "height": 10, "operation": "new_body", "body_name": "Top"}),
            );
            s
        };

        // Boss on Top's z = 10 bottom face (outward normal -Z), flush with Bottom's z = 10 top face (+Z).
        let mut s = make();
        let before_bottom = s.model.state().body("Bottom").unwrap().body.clone();
        let reply = run(&mut s, "plastic.boss", json!({"position": [10, 10, 10], "body": "Top", "diameter": 6, "height": 5}));
        let fid = reply["feature"].as_u64().unwrap();
        match &s.doc.feature(fid).unwrap().kind {
            solidcraft_doc::FeatureKind::Boss { direction, .. } => {
                assert!(direction.0.z < -0.99, "boss direction should point along Top's -Z normal, got {:?}", direction.0);
            }
            other => panic!("expected Boss, got {other:?}"),
        }
        assert!(s.model.state().body("Bottom").unwrap().body.same(&before_bottom), "Bottom must stay untouched");
        let top_vol = solidcraft_kernel::measure(&s.model.state().body("Top").unwrap().body).unwrap().volume;
        let expected_top = 4000.0 + PI * 9.0 * 5.0;
        assert!(rel(top_vol, expected_top) < 1e-3, "Top volume {top_vol} != {expected_top}");

        // Snap fit on Top's z = 10 bottom face.
        let mut s = make();
        let reply = run(
            &mut s,
            "plastic.snap_fit",
            json!({"position": [10, 10, 10], "body": "Top", "hook": [1, 0, 0], "length": 6, "thickness": 1.5, "width": 4, "catch_depth": 1, "catch_length": 2}),
        );
        let fid = reply["feature"].as_u64().unwrap();
        match &s.doc.feature(fid).unwrap().kind {
            solidcraft_doc::FeatureKind::SnapFit { direction, .. } => {
                assert!(direction.0.z < -0.99, "snap_fit direction should point along Top's -Z normal, got {:?}", direction.0);
            }
            other => panic!("expected SnapFit, got {other:?}"),
        }

        // Rest on Top's z = 10 bottom face.
        let mut s = make();
        let reply = run(&mut s, "plastic.rest", json!({"position": [10, 10, 10], "body": "Top", "width": 8, "height": 4}));
        let fid = reply["feature"].as_u64().unwrap();
        match &s.doc.feature(fid).unwrap().kind {
            solidcraft_doc::FeatureKind::Rest { direction, .. } => {
                assert!(direction.0.z < -0.99, "rest direction should point along Top's -Z normal, got {:?}", direction.0);
            }
            other => panic!("expected Rest, got {other:?}"),
        }
    }

    /// A rule's bare lengths are in the design's unit, as the Plastic Rules dialog saves them: in an
    /// inch design a thickness of 0.1 is 0.1 in (2.54 mm), not 0.1 mm. An angle keeps degrees.
    #[test]
    fn a_rules_bare_lengths_are_in_the_designs_unit() {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        let reply = run(&mut s, "plastic.manage_rules", json!({"name": "Housing", "thickness": 0.1, "clearance": "0.02", "draft": 2}));
        let rule = &reply["rule"];
        assert_eq!((&rule["expressions"]["thickness"], &rule["expressions"]["clearance"]), (&json!("0.1 in"), &json!("0.02 in")), "{reply}");
        assert!((rule["values"]["thickness"].as_f64().unwrap_or(f64::NAN) - 2.54).abs() < 1e-9, "{reply}");
        assert!((rule["values"]["clearance"].as_f64().unwrap_or(f64::NAN) - 0.508).abs() < 1e-9, "{reply}");
        assert!((rule["values"]["draft_deg"].as_f64().unwrap_or(f64::NAN) - 2.0).abs() < 1e-9, "{reply}");
    }
}

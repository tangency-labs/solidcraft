//! Gussets between two exact planar face attachments.
use super::{CommandSpec, not_in_sketch};
use crate::params::bad;
use crate::schema::features::FeatureResult;
use crate::schema::gusset::{FacePick, GussetParams, Placement};
use crate::schema::{Contract, LengthExpr, TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::{Value, json};
use solidcraft_doc::{FeatureKind, expr::Kind, gusset};
use solidcraft_feature_frames::frame_data::Dimensions;

const CMD: &str = "frame.gusset";
const CONTRACT: TypedContract<GussetParams> = TypedContract::new();
pub static COMMANDS:&[CommandSpec]=&[
    CommandSpec::new("frame.gusset","Gusset",crate::checked!("frame.gusset",gusset))
    .contract(&CONTRACT).output(output_schema_for::<FeatureResult>).at("WELDMENTS","CREATE").icon("gusset").enabled(not_in_sketch)
    .params(concat!("supports: exactly two {face:[x,y,z],body,index,path?} planar face picks in world mm; leg1, leg2, thickness: lengths in design units or parameter expressions; relief?: inside-corner setback along each leg (default 0); clip?: equal-distance clipping at both outer tips (default 0: triangle); offset?: signed distance along the joint from the centre of the faces' overlapping span (default 0); placement?: center|positive|negative (default center). Ordered outward support normals define the positive joint/thickness direction by their cross product. Contact strips must fit entirely on both finite faces. Creates a separate body, named `Gusset`, `Gusset (2)`… unless body_name is given; does not join, drill or add a weld", feature_common_doc!())),
];
/// A picked face with its member identity, read without changing its producer.
fn support(s: &Session, pick: FacePick) -> Result<gusset::Support> {
    let mut value = json!({"face":pick.face.0,"body":pick.body,"index":pick.index});
    if let Some(path) = pick.path {
        value["path"] = json!(path);
    }
    let plane = super::sketch::face::capture(s, &value, CMD)?;
    let member = gusset::member(&s.doc, &s.model.state(), &plane).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(gusset::Support { plane, member })
}

fn side(placement: Placement) -> gusset::Placement {
    match placement {
        Placement::Center => gusset::Placement::Center,
        Placement::Positive => gusset::Placement::Positive,
        Placement::Negative => gusset::Placement::Negative,
    }
}

/// The first leg, second leg and thickness of a `frame.gusset` with these parameters, in mm, each
/// made no larger than fits on the picked faces: what the Gusset window starts with (#36486).
/// `None` when smaller ones don't help. Changes nothing.
pub fn gusset_largest_sizes(s: &Session, p: &Value) -> Result<Option<[f64; 3]>> {
    let args: GussetParams = crate::schema::read(CMD, p)?;
    let supports = args.supports.into_iter().take(3).map(|pick| support(s, pick)).collect::<Result<Vec<_>>>()?;
    let [first, second] = supports.as_slice() else { return Ok(None) };
    // As the feature will read them: a bare number is in the design's units.
    let length = |e: &str| super::features::built_length(s, &s.doc.with_design_unit(e, Kind::Length)).map_err(|e| bad(CMD, e.to_string()));
    let or_none = |e: Option<LengthExpr>| e.map_or(Ok(0.0), |e| length(&e.0));
    let wanted = Dimensions {
        leg1: length(&args.leg1.0)?,
        leg2: length(&args.leg2.0)?,
        thickness: length(&args.thickness.0)?,
        relief: or_none(args.relief)?,
        clip: or_none(args.clip)?,
        offset: or_none(args.offset)?,
    };
    // Where the picks were made: the command captures a move not captured yet before it builds.
    let fits = gusset::largest_sizes(&s.placed_document(), &s.model.state(), s.active_component, [first, second], wanted, side(args.placement))
        .map_err(|e| bad(CMD, e.to_string()))?;
    Ok(fits.map(|d| [d.leg1, d.leg2, d.thickness]))
}

/// Capture both exact picks and their member identities, and add the feature.
fn gusset(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = CMD;
    let args: GussetParams = crate::schema::read(cmd, p)?;
    let allowed = CONTRACT.allowed_keys();
    if let Some(key) = p.as_object().and_then(|object| object.keys().find(|key| !allowed.contains(key.as_str()))) {
        return Err(bad(cmd, format!("unknown parameter `{key}`")));
    }
    if args.supports.len() != 2 {
        return Err(bad(cmd, "exactly two planar support faces are required"));
    }
    let mut supports = Vec::new();
    for pick in args.supports {
        let support = support(s, pick)?;
        super::sketch::face::capture_positions(s, &support.plane)?;
        supports.push(support);
    }
    let kind = FeatureKind::FrameGusset {
        supports,
        leg1: args.leg1.0,
        leg2: args.leg2.0,
        thickness: args.thickness.0,
        relief: args.relief.map(|v| v.0).unwrap_or_else(|| "0 mm".into()),
        clip: args.clip.map(|v| v.0).unwrap_or_else(|| "0 mm".into()),
        offset: args.offset.map(|v| v.0).unwrap_or_else(|| "0 mm".into()),
        placement: side(args.placement),
    };
    for (label, expr, kind) in kind.inputs() {
        super::features::check_expr(s, &expr, kind, cmd, label)?;
    }
    super::features::add_feature_in(s, p, kind, false)
}

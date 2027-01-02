//! `material` and `entry` of `frame.member` and `frame.end_plate`: the material the step gives the
//! bodies that come from it ([`solidcraft_doc::Feature::material`]).

use serde_json::Value;
use solidcraft_doc::{DEFAULT_MATERIAL, Feature, FeatureKind, FeatureMaterial};

use crate::params::bad;
use crate::{Result, Session};

/// How a connector's plates are told to have their members' material.
pub(super) const MEMBER: &str = "member";

/// The name in `{"named": name}`, which is a material's whatever it is called: `member` too.
pub(crate) fn as_named(v: &Value) -> Option<&str> {
    v.as_object().filter(|o| o.len() == 1)?.get("named")?.as_str()
}

/// The setting `p` asks for: `None` when it is left out, `Some(None)` for not set. A library entry
/// is copied into the design here; a command that fails after leaves the design as it was.
fn given(s: &mut Session, cmd: &str, p: &Value, kind: &FeatureKind) -> Result<Option<Option<FeatureMaterial>>> {
    let entry = super::library_copy::entry_param(cmd, p)?;
    let connector = matches!(kind, FeatureKind::FrameEndPlate { .. });
    let named = |s: &Session, name: &str| {
        s.doc.material_name(name).ok_or_else(|| {
            let shown = super::materials::cut_name(name, super::materials::NAME_BYTES);
            bad(cmd, format!("unknown material `{shown}` (see material.list)"))
        })
    };
    let name = match (p.get("material"), entry) {
        (None, None) => return Ok(None),
        (None | Some(Value::Null), Some(id)) => super::library_copy::material(s, cmd, id)?.0,
        (Some(_), Some(_)) => return Err(bad(cmd, "give `material` or `entry`, not both")),
        (Some(Value::Null), None) => return Ok(Some(None)),
        (Some(Value::String(name)), None) if name.trim().eq_ignore_ascii_case(MEMBER) => {
            if connector {
                return Ok(Some(Some(FeatureMaterial::Member)));
            }
            return Err(bad(cmd, "`member` is for an Endplate Connector's plates; give a material of that name as {\"named\": \"member\"}"));
        }
        (Some(Value::String(name)), None) => named(s, name)?,
        (Some(v), None) => {
            let name = as_named(v).ok_or_else(|| bad(cmd, "`material` must be a material name, or null for none"))?;
            named(s, name)?
        }
    };
    Ok(Some((name != DEFAULT_MATERIAL).then_some(FeatureMaterial::Named(name))))
}

/// The setting of `f` as its command takes and gives it.
pub(super) fn text(f: &Feature) -> Option<String> {
    f.material.as_ref().map(|m| m.named().unwrap_or(MEMBER).to_string())
}

/// `add_feature_in` for a step with a material: a frame's is not set and a connector's plates have
/// their members' where `p` leaves it out. The reply gives it, with the library entry it is from.
pub(super) fn add_feature_in(s: &mut Session, cmd: &str, p: &Value, kind: FeatureKind, world: bool) -> Result<Value> {
    let left_out = matches!(kind, FeatureKind::FrameEndPlate { .. }).then_some(FeatureMaterial::Member);
    let material = given(s, cmd, p, &kind)?.unwrap_or(left_out);
    let mut out = super::features::add_feature_in(s, p, kind, world)?;
    let id = out.get("feature").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "the feature was not made"))?;
    if material.is_none() {
        return Ok(out);
    }
    let f = s.doc_mut().feature_mut(id).ok_or_else(|| bad(cmd, "the feature was not made"))?;
    f.material = material;
    if let (Some(o), Some(material)) = (out.as_object_mut(), text(f)) {
        o.insert("material".into(), material.into());
        if let Some(entry) = p.get("entry").and_then(Value::as_str) {
            o.insert("entry".into(), entry.into());
        }
    }
    Ok(out)
}

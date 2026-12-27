//! `solid.loft.handles` and `surface.loft.handles` (#16528): what the app draws to edit a loft's
//! shape, as the loft tools' own read-only queries, for scripts, the command line and tests. The
//! window's loft dialogs call the same code ([`crate::Session::loft_handles`],
//! [`crate::Session::loft_handles_of`]).

use serde_json::Value;
use solidcraft_doc::FeatureKind;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::loft_handles::{LoftHandles, LoftHandlesParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<LoftHandlesParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("solid.loft.handles", "Loft Handles", crate::checked!("solid.loft.handles", solid_loft_handles))
        .icon("loft")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<LoftHandles>)
        .params(concat!(
            "feature?: name (an existing loft) | params?: {…} (solid.loft's own parameters, as its window's preview has them): the loft's connector dots and end arrows ",
            "→ sections: [{outline: [{at: [x,y,z], curve, fraction, before?: {curve, fraction} (at a joint between two curves: the same point as the end of the curve before; curve and fraction are the start of the one after)}], lengths: [mm along the outline at each point], closed}]; connectors: [{stored: index | null (a vertex pair the loft finds by itself), points: [{at, curve, fraction}] (one a section), places: [each point's place along its outline, in its lengths]}]; ",
            "ends: [{foot: {at, curve, fraction}, leaving, speed, tangent, normal, outward (null where the kernel gives none), angle, strength, angle_refused, strength_refused (null, or why that end takes none), direction (the strength arrow's unit direction at angle 0), side (the unit direction a positive angle turns it towards)}] (the first section's, then the last's); proposed: {stored: null, points, places} | null; ",
            "at?: {section, curve, fraction} (a point of one section: the reply's proposed is a new connector through it, its point on every section where the loft's skin pairs that point); ",
            "problems: [why connectors are missing]. Points and directions are where the viewport draws them (through the loft's component placement); a point's curve is a sketch curve id and fraction the fraction of that curve's own parameter, as a connector point stores it. Nothing is made or changed",
        )),
    CommandSpec::new("surface.loft.handles", "Surface Loft Handles", crate::checked!("surface.loft.handles", surface_loft_handles))
        .icon("surface_loft")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<LoftHandles>)
        .params(concat!(
            "feature?: name (an existing surface loft) | params?: {…} (surface.loft's own parameters, as its window's preview has them): the loft's connector dots and end arrows ",
            "→ sections: [{outline: [{at: [x,y,z], curve, fraction, before?: {curve, fraction} (at a joint between two curves: the same point as the end of the curve before; curve and fraction are the start of the one after)}], lengths: [mm along the outline at each point], closed}]; connectors: [{stored: index | null (a vertex pair the loft finds by itself), points: [{at, curve, fraction}] (one a section), places: [each point's place along its outline, in its lengths]}]; ",
            "ends: [{foot: {at, curve, fraction}, leaving, speed, tangent, normal, outward (null where the kernel gives none), angle, strength, angle_refused, strength_refused (null, or why that end takes none), direction (the strength arrow's unit direction at angle 0), side (the unit direction a positive angle turns it towards)}] (the first section's, then the last's); proposed: {stored: null, points, places} | null; ",
            "at?: {section, curve, fraction} (a point of one section: the reply's proposed is a new connector through it, its point on every section where the loft's skin pairs that point); ",
            "problems: [why connectors are missing]. Points and directions are where the viewport draws them (through the loft's component placement); a point's curve is a sketch curve id and fraction the fraction of that curve's own parameter, as a connector point stores it. Nothing is made or changed",
        )),
];

fn solid_loft_handles(s: &mut Session, p: &Value) -> Result<Value> {
    loft_handles(s, p, "solid.loft.handles", "solid.loft")
}

fn surface_loft_handles(s: &mut Session, p: &Value) -> Result<Value> {
    loft_handles(s, p, "surface.loft.handles", "surface.loft")
}

/// The handles of an existing loft of the kind `loft` (`solid.loft` or `surface.loft`) makes, or
/// of the loft it would make with `params`; `cmd` is the query's own id.
fn loft_handles(s: &mut Session, p: &Value, cmd: &str, loft: &str) -> Result<Value> {
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let at = match given("at") {
        None => None,
        Some(v) => Some(
            serde_json::from_value::<solidcraft_doc::LoftHandleAt>(v.clone())
                .ok()
                .filter(|a| {
                    a.section < 50 && !a.curve.is_empty() && a.curve.len() <= 256 && a.fraction.is_finite() && (0.0..=1.0).contains(&a.fraction)
                })
                .ok_or_else(|| bad(cmd, "`at` must be {section: index from 0, curve: a curve id of that section's sketch, fraction: 0…1}"))?,
        ),
    };
    let handles = match (given("feature"), given("params")) {
        (Some(Value::String(name)), None) => {
            let f = s.doc.find_feature(name).ok_or_else(|| bad(cmd, format!("no feature `{name}`")))?;
            match (&f.kind, loft) {
                (FeatureKind::Loft { .. }, "solid.loft") | (FeatureKind::SurfaceLoft { .. }, "surface.loft") => {}
                (FeatureKind::Loft { .. }, _) => return Err(bad(cmd, format!("`{name}` is a loft: ask solid.loft.handles"))),
                (FeatureKind::SurfaceLoft { .. }, _) => return Err(bad(cmd, format!("`{name}` is a surface loft: ask surface.loft.handles"))),
                _ => return Err(bad(cmd, format!("`{name}` is not a {}", if loft == "solid.loft" { "loft" } else { "surface loft" }))),
            }
            s.loft_handles_of_at(name, at.as_ref())?
        }
        (None, Some(params @ Value::Object(_))) => s.loft_handles_at(loft, params, at.as_ref())?,
        (Some(_), Some(_)) => return Err(bad(cmd, "give `feature` or `params`, not both")),
        (None, None) => return Err(bad(cmd, format!("give `feature`: the name of a {loft} feature, or `params`: {loft}'s parameters"))),
        (Some(_), None) => return Err(bad(cmd, "`feature` must be a feature's name")),
        (None, Some(_)) => return Err(bad(cmd, format!("`params` must be {loft}'s parameters, an object"))),
    };
    solidcraft_doc::json_layout::to_value(LoftHandles::from(handles)).map_err(|e| crate::EngineError::Other(format!("{cmd}: {e}")))
}

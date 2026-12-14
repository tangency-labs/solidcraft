//! The open drawing's hatch for each material (#30410): a section view hatches each cut part of a
//! listed material with that material's pattern ([`solidcraft_doc::drawing::material_hatch`]).
use serde::Serialize;
use serde_json::Value;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::hatch::Pattern;
use solidcraft_doc::drawing::material_hatch::{self, MaterialHatch};
use solidcraft_doc::ids;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::drawing_material_hatch as contract;
use crate::schema::output_schema_for;
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("drawing.material_hatch.set", "Set Material Hatch", crate::checked!("drawing.material_hatch.set", set))
        .in_drawing().doc_only().icon("settings").contract(&contract::SET).output(output_schema_for::<contract::Readings>)
        .params("material: a material's name; pattern: a built-in pattern's name (drawing.material_hatch.list: WOOD_LONG_GRAIN, WOOD_PLYWOOD, WOOD_MDF, METAL_STEEL, GLASS, DIN_HOLZ_LAENGS, LINES_45, …) or one of the open drawing's patterns by id (drawing.pattern.import); scale?: 0.01 to 100 (1); angle_deg?: how far the pattern turns on paper (0). Each section view then hatches cut parts of that material with that pattern, a touching part of the same material turned a quarter turn. The pattern is copied, so deleting it later keeps the hatch. Replaces the material's hatch if it has one, in one drawing undo step."),
    CommandSpec::new("drawing.material_hatch.remove", "Remove Material Hatch", crate::checked!("drawing.material_hatch.remove", remove))
        .in_drawing().doc_only().icon("delete").contract(&contract::REMOVE).output(output_schema_for::<contract::Readings>)
        .params("material: a material's name. Its parts go back to plain section lines, in one drawing undo step."),
    CommandSpec::new("drawing.material_hatch.list", "List Material Hatches", crate::checked!("drawing.material_hatch.list", list))
        .in_drawing().doc_only().noundo().icon("inspect").contract(&contract::LIST).output(output_schema_for::<contract::Readings>)
        .params("→ the open drawing's hatch for each material: {material, pattern (its name), scale, angle_deg}, and the built-in patterns {name, description}. Read-only."),
];

fn reply(cmd: &str, value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|error| bad(cmd, error.to_string()))
}

fn readings(d: &Drawing) -> contract::Readings {
    let material_hatches = d
        .material_hatches
        .iter()
        .map(|h| contract::Reading { material: h.material.clone(), pattern: h.pattern.name.clone(), scale: h.scale, angle_deg: h.angle.to_degrees() })
        .collect();
    let patterns = builtin_patterns().iter().map(|p| contract::Builtin { name: p.name.clone(), description: p.description.clone() }).collect();
    contract::Readings { drawing: ids::encode(d.id), material_hatches, patterns }
}

/// The built-in section patterns: SolidCraft's own (assets/hatches/section-hatches.pat, in paper
/// millimetres: WOOD_LONG_GRAIN, WOOD_PLYWOOD, METAL_STEEL, GLASS, DIN_HOLZ_LAENGS, …), then the plain
/// presets. Every one reads (`solidcraft_io`'s test of that file), so none is missing here.
/// Read once.
pub fn builtin_patterns() -> &'static [Pattern] {
    static PATTERNS: std::sync::OnceLock<Vec<Pattern>> = std::sync::OnceLock::new();
    PATTERNS.get_or_init(|| {
        let source = include_str!("../../../../assets/hatches/section-hatches.pat");
        let read = solidcraft_io::read_pat(source.as_bytes(), solidcraft_io::PatImportOptions::default()).unwrap_or_default();
        read.into_iter().chain([Pattern::lines_45(), Pattern::cross_hatch()]).collect()
    })
}

/// The pattern `name` names in `d`: a built-in by name, ignoring case, or one of its patterns by id.
fn pattern(cmd: &str, d: &Drawing, name: &str) -> Result<Pattern> {
    if let Some(builtin) = builtin_patterns().iter().find(|p| p.name.eq_ignore_ascii_case(name.trim())) {
        return Ok(builtin.clone());
    }
    let id = ids::decode(name)
        .ok_or_else(|| bad(cmd, "pattern is a built-in pattern's name (drawing.material_hatch.list) or the id of one of the drawing's patterns"))?;
    d.hatch_pattern(id).map(|p| p.pattern.clone()).ok_or_else(|| bad(cmd, "the open drawing has no such pattern"))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.material_hatch.set";
    let p: contract::Set = crate::schema::read(cmd, p)?;
    let angle_deg = p.angle_deg.unwrap_or(0.0);
    if !angle_deg.is_finite() || angle_deg.abs() > 360.0 {
        return Err(bad(cmd, "angle_deg is from -360 to 360"));
    }
    let pattern = pattern(cmd, s.drawing(cmd)?, &p.pattern)?;
    let hatch = MaterialHatch { material: p.material.trim().to_string(), pattern, scale: p.scale.unwrap_or(1.0), angle: angle_deg.to_radians() };
    hatch.validate().map_err(|why| bad(cmd, why))?;
    let done = s.edit_drawing(cmd, |d| {
        match d.material_hatches.iter_mut().find(|own| material_hatch::same_material(&own.material, &hatch.material)) {
            Some(own) => *own = hatch,
            None => d.material_hatches.push(hatch),
        }
        material_hatch::validate_list(&d.material_hatches).map_err(|why| bad(cmd, why))?;
        Ok(readings(d))
    })?;
    reply(cmd, done)
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.material_hatch.remove";
    let p: contract::Remove = crate::schema::read(cmd, p)?;
    let done = s.edit_drawing(cmd, |d| {
        let at = d
            .material_hatches
            .iter()
            .position(|own| material_hatch::same_material(&own.material, &p.material))
            .ok_or_else(|| bad(cmd, "the open drawing gives that material no hatch"))?;
        d.material_hatches.remove(at);
        Ok(readings(d))
    })?;
    reply(cmd, done)
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "drawing.material_hatch.list";
    let _: contract::List = crate::schema::read(cmd, p)?;
    reply(cmd, readings(s.drawing(cmd)?))
}

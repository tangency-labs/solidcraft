//! Physical materials defined in a design (`material.create`, `material.edit`,
//! `material.delete`): a name, a density and optional visual and engineering records. They are assigned like the
//! built-in library's (`material.assign`), set masses (`component.properties`) and fill
//! configuration material cells. The design keeps them, so they are saved and undone like
//! features.

use cad_geom::surface_sample::Sample;
use serde_json::Value;
use solidcraft_doc::appearance::{Look, library};
use solidcraft_doc::config::Column;
use solidcraft_doc::{DEFAULT_MATERIAL, MATERIALS, MAX_USER_MATERIALS, UserMaterial, valid_density};

use super::CommandSpec;
use super::inspect::color_param;
use crate::params::{bad, str_};
use crate::schema::TypedContract;
use crate::schema::appearance::LookReply;
use crate::schema::materials::{
    DensityComparison, MaterialCreateParams, MaterialDeleteParams, MaterialDeleted, MaterialEditParams, MaterialInspectParams, MaterialInspected,
    MaterialReply,
};
use crate::schema::output_schema_for;
use crate::{Result, Session};

const CREATE_CONTRACT: TypedContract<MaterialCreateParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<MaterialEditParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<MaterialInspectParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<MaterialDeleteParams> = TypedContract::new();
const CONTACT_CONTRACT: TypedContract<crate::schema::materials::MaterialContactParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("material.create", "New Physical Material", crate::checked!("material.create", create))
        .icon("material")
        .contract(&CREATE_CONTRACT)
        .output(output_schema_for::<MaterialReply>)
        .params(
        "name (not a built-in material's); density_g_cm3: (0, 1000]; appearance?: library name (appearance.library) | color?: \"#rrggbb\" or [r, g, b] (0–255), opacity? (0–1), pbr?: {metallic:0..1, roughness:0.045..1, dielectric_ior:1..3} (all three required; opaque only, needs color/appearance): the default look. A named appearance keeps its preset response when pbr is omitted; pbr: null selects scalar shading. Optical edits do not change density. surface_sample?: redistributable RGB table (docs/surface-samples.md, null clears). physical_card?: validated SI candidate record (null/omitted means unknown); card density never changes assigned density. Assign it with material.assign",
    ),
    CommandSpec::new("material.edit", "Edit Physical Material", crate::checked!("material.edit", edit))
        .icon("material")
        .enabled(has_user_materials)
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<MaterialReply>)
        .params(
        "material: a material defined in this design; name? (bodies and configuration cells follow); density_g_cm3?; appearance? | color?, opacity?, pbr? (as material.create; color: null clears the look). surface_sample?: redistributable RGB table (docs/surface-samples.md, null clears). physical_card?: validated SI candidate record (omitted retains, null clears). Omitted appearance/color retains the entire current look; opacity? or pbr? alone change it (a PBR look made translucent needs pbr: null; a material without a look needs color)",
    ),
    CommandSpec::new("material.inspect", "Inspect Physical Material", crate::checked!("material.inspect", inspect))
        .icon("material")
        .noundo()
        .doc_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<MaterialInspected>)
        .params(
        "material: built-in or design-owned name. Returns assigned density, default appearance, contact (friction and restitution, null when it has none), optional surface_sample and surface_analysis, physical_card, validation and density comparison. Read-only; missing engineering data remains unknown and card density does not change mass",
    ),
    CommandSpec::new("material.contact", "Material Contact", crate::checked!("material.contact", contact))
        .icon("material")
        .contract(&CONTACT_CONTRACT)
        .output(output_schema_for::<crate::schema::materials::MaterialContactResult>)
        .params(
        "material: built-in or design-owned name; static_friction, dynamic_friction: 0–100; restitution? (0–1, default 0); or clear: true. How the material touches others in a simulation: the OpenUSD physics export writes it as a physics material on the colliders of the bodies made of it",
    ),
    CommandSpec::new("material.delete", "Delete Physical Material", crate::checked!("material.delete", delete))
        .icon("delete")
        .enabled(has_user_materials)
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<MaterialDeleted>)
        .params(
        "material: a material defined in this design; replace?: material for the bodies and configuration cells that use it (without it, a material in use is refused)",
    ),
];

fn has_user_materials(s: &Session) -> std::result::Result<(), String> {
    if s.doc.user_materials.is_empty() { Err("the design defines no physical materials (material.create)".into()) } else { Ok(()) }
}

/// The most bytes a material name has: what a material library carries (`library.export`,
/// `library.apply`).
pub(super) const NAME_BYTES: usize = 128;

/// `name` cut at a character to at most `max` bytes, without the space the cut may leave at its end.
pub(super) fn cut_name(name: &str, max: usize) -> &str {
    name.get(..name.floor_char_boundary(max)).unwrap_or(name).trim_end()
}

/// A new material name: 1–128 bytes, no control characters, not a built-in material's or another design
/// material's (`except`: the one being renamed).
pub(super) fn new_name(s: &Session, cmd: &str, name: &str, except: Option<&str>) -> Result<String> {
    let name = name.trim();
    // What `library.export` and `library.apply` carry: no control characters, `NAME_BYTES` bytes.
    if name.is_empty() || name.len() > NAME_BYTES || name.chars().any(char::is_control) {
        return Err(bad(cmd, "`name` must have 1–128 bytes and no control characters"));
    }
    if MATERIALS.iter().any(|(n, ..)| n.eq_ignore_ascii_case(name)) {
        return Err(bad(cmd, format!("`{name}` is a built-in material (material.list)")));
    }
    let taken = |m: &&UserMaterial| m.name.eq_ignore_ascii_case(name) && except.is_none_or(|e| !m.name.eq_ignore_ascii_case(e));
    if s.doc.user_materials.iter().any(|m| taken(&m)) {
        return Err(bad(cmd, format!("the design already has a material `{name}`")));
    }
    Ok(name.to_string())
}

/// Room for one more design material: a design defines at most [`MAX_USER_MATERIALS`].
pub(super) fn room(s: &Session, cmd: &str) -> Result<()> {
    if s.doc.user_materials.len() >= MAX_USER_MATERIALS {
        return Err(bad(cmd, format!("a design defines at most {MAX_USER_MATERIALS} materials")));
    }
    Ok(())
}

fn density(cmd: &str, p: &Value) -> Result<f64> {
    p.get("density_g_cm3")
        .and_then(Value::as_f64)
        .filter(|d| valid_density(*d))
        .ok_or_else(|| bad(cmd, "`density_g_cm3` must be a number above 0 and at most 1000"))
}

/// The look `appearance` / `color` / `opacity` / `pbr` give: `None` when none is given,
/// `Some(None)` to clear it (`color: null`). `opacity` or `pbr` without `appearance` or `color`
/// changes `current`, the material's look (`None` for a new material); a material without a look
/// is refused with the fix, as the colour its bodies show depends on the theme.
fn look(cmd: &str, p: &Value, material: &str, current: Option<&Look>) -> Result<Option<Option<Look>>> {
    let opacity = match p.get("opacity") {
        Some(o) => Some(o.as_f64().filter(|x| x.is_finite() && (0.0..=1.0).contains(x)).ok_or_else(|| bad(cmd, "`opacity` must be 0…1"))?),
        None => None,
    };
    let pbr = p.get("pbr").is_some();
    let mut l = match (str_(p, "appearance"), p.get("color")) {
        (Some(_), Some(c)) if !c.is_null() => return Err(bad(cmd, "give `appearance` or `color`, not both")),
        (Some(n), _) => library(n).ok_or_else(|| bad(cmd, format!("no appearance `{n}` in the library (appearance.library)")))?,
        (None, Some(Value::Null)) if pbr => return Err(bad(cmd, "`pbr` requires an appearance or color")),
        (None, Some(Value::Null)) => return Ok(Some(None)),
        (None, Some(c)) => {
            let mut l = Look::custom(color_param(c).ok_or_else(|| bad(cmd, "`color` must be \"#rrggbb\" or [r, g, b] with values 0–255"))?, 1.0);
            l.name = material.to_string();
            l
        }
        (None, None) if opacity.is_none() && !pbr => return Ok(None),
        (None, None) => {
            let key = if opacity.is_some() { "opacity" } else { "pbr" };
            let l = current.cloned().ok_or_else(|| {
                bad(cmd, format!("`{key}` alone changes the current look, and `{material}` has none yet: give `color` too, e.g. color: \"#b0bac6\""))
            })?;
            // As with `appearance` or `color`, a translucent look has scalar shading only.
            if !pbr && l.pbr.is_some() && opacity.is_some_and(|o| o != 1.0) {
                return Err(bad(cmd, format!("`{material}`'s look has an opaque PBR response: give `pbr: null` too for a translucent look")));
            }
            l
        }
    };
    if let Some(o) = opacity {
        l.opacity = o;
    }
    super::inspect::attach_pbr(cmd, p, &mut l)?;
    Ok(Some(Some(l)))
}

/// A design material as `material.create` and `material.edit` report it: with its card, the
/// card's check and how the card's measured density compares, when it has a card.
fn material_reply(cmd: &str, m: &UserMaterial) -> Result<MaterialReply> {
    let mut out = MaterialReply {
        name: m.name.clone(),
        density_g_cm3: m.density,
        appearance: m.appearance.as_ref().map(LookReply::from),
        user: true,
        physical_card: None,
        physical_validation: None,
        density_comparison: None,
        bodies: None,
        param_warnings: Vec::new(),
    };
    if let Some(record) = &m.physical_card {
        let card = record.card();
        out.physical_card = Some(serde_json::to_value(record).map_err(|e| bad(cmd, e.to_string()))?);
        out.physical_validation = Some(card.validate()?.into());
        let measured = card.properties.iter().find_map(|p| match p.data {
            solidcraft_doc::physical_material::PropertyData::Density { kg_m3 } => Some(kg_m3),
            _ => None,
        });
        out.density_comparison = measured.map(|measured| {
            let assigned = m.density * 1000.0;
            let relative_difference = (assigned - measured).abs() / assigned.max(measured);
            DensityComparison {
                assigned_density_kg_m3: assigned,
                card_density_kg_m3: measured,
                relative_difference,
                matches_within_relative_tolerance: relative_difference <= 1e-9,
                relative_tolerance: 1e-9,
            }
        });
    }
    Ok(out)
}

/// [`material_reply`] for `material.list` (`cmd/inspect.rs`).
pub(super) fn listed_material(m: &UserMaterial) -> Result<MaterialReply> {
    material_reply("material.list", m)
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn physical_card(cmd: &str, p: &Value) -> Result<Option<Option<solidcraft_doc::physical_material::ValidatedCard>>> {
    match p.get("physical_card") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(value) => {
            solidcraft_doc::physical_material::ValidatedCard::from_value(value).map(|card| Some(Some(card))).map_err(|e| bad(cmd, e.to_string()))
        }
    }
}

fn surface_sample(cmd: &str, p: &Value, current: Option<&Sample>) -> Result<Option<Sample>> {
    match p.get("surface_sample") {
        None => Ok(current.cloned()),
        Some(Value::Null) => Ok(None),
        Some(v) => serde_json::from_value::<Sample>(v.clone()).map(Some).map_err(|e| bad(cmd, format!("surface_sample: {e}"))),
    }
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "material.inspect";
    let name = str_(p, "material").ok_or_else(|| bad(cmd, "`material` must be a material name"))?;
    let canonical = s.doc.material_name(name).ok_or_else(|| bad(cmd, format!("unknown material `{name}` (see material.list)")))?;
    // The look a material's bodies show: its own, or a built-in material's default.
    let appearance = s.doc.material_look(&canonical).as_ref().map(LookReply::from);
    let contact = s.doc.material_contact(&canonical).map(crate::schema::materials::MaterialContact::from);
    let out = if let Some(material) = s.doc.user_materials.iter().find(|m| m.name == canonical) {
        let own = material_reply(cmd, material)?;
        let sample = s.doc.surface_samples.get(&canonical);
        MaterialInspected {
            surface_sample: sample.map(serde_json::to_value).transpose().map_err(|e| bad(cmd, e.to_string()))?,
            surface_analysis: sample.map(|s| serde_json::to_value(s.analyze())).transpose().map_err(|e| bad(cmd, e.to_string()))?,
            name: own.name,
            density_g_cm3: own.density_g_cm3,
            appearance,
            contact,
            user: true,
            physical_card: own.physical_card,
            physical_validation: own.physical_validation,
            density_comparison: own.density_comparison,
            param_warnings: Vec::new(),
        }
    } else {
        let density = MATERIALS
            .iter()
            .find(|(n, ..)| *n == canonical.as_str())
            .map(|(_, density, _)| *density)
            .ok_or_else(|| bad(cmd, "material is unavailable"))?;
        MaterialInspected {
            surface_sample: None,
            surface_analysis: None,
            name: canonical,
            density_g_cm3: density,
            appearance,
            contact,
            user: false,
            physical_card: None,
            physical_validation: None,
            density_comparison: None,
            param_warnings: Vec::new(),
        }
    };
    reply(cmd, out)
}

/// The index of the design material `material` names.
fn existing(s: &Session, cmd: &str, p: &Value) -> Result<usize> {
    let name = str_(p, "material").ok_or_else(|| bad(cmd, "`material` must be a material name"))?;
    s.doc
        .user_materials
        .iter()
        .position(|m| m.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| bad(cmd, format!("the design defines no material `{name}` (built-in materials cannot be changed)")))
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "material.create";
    let name = new_name(s, cmd, str_(p, "name").ok_or_else(|| bad(cmd, "`name` is required"))?, None)?;
    room(s, cmd)?;
    let material = UserMaterial {
        density: density(cmd, p)?,
        origin: None,
        appearance: look(cmd, p, &name, None)?.flatten(),
        name,
        physical_card: physical_card(cmd, p)?.flatten(),
    };
    let out = reply(cmd, material_reply(cmd, &material)?)?;
    if let Some(sample) = surface_sample(cmd, p, None)? {
        s.doc_mut().surface_samples.insert(material.name.clone(), sample);
    }
    s.doc_mut().user_materials.push(material);
    Ok(out)
}

/// Which configuration columns hold materials.
fn material_columns(s: &Session) -> Vec<bool> {
    s.doc.configs.columns.iter().map(|c| matches!(c, Column::Material(_))).collect()
}

/// Where material `name` is used: bodies, and configuration rows with a cell naming it.
fn uses(s: &Session, name: &str) -> (Vec<String>, Vec<String>) {
    let bodies = s.doc.materials.iter().filter(|(_, m)| m.eq_ignore_ascii_case(name)).map(|(b, _)| b.clone()).collect();
    let columns = material_columns(s);
    let rows = s
        .doc
        .configs
        .rows
        .iter()
        .filter(|r| r.cells.iter().zip(&columns).any(|(cell, material)| *material && cell.trim().eq_ignore_ascii_case(name)))
        .map(|r| r.name.clone())
        .collect();
    (bodies, rows)
}

/// Point every use of material `from` (body assignments, configuration cells) at `to`
/// ([`DEFAULT_MATERIAL`] removes the body assignments).
fn move_uses(s: &mut Session, from: &str, to: &str) {
    let columns = material_columns(s);
    let d = s.doc_mut();
    let bodies: Vec<String> = d.materials.iter().filter(|(_, m)| m.eq_ignore_ascii_case(from)).map(|(b, _)| b.clone()).collect();
    for b in bodies {
        if to == DEFAULT_MATERIAL && !d.has_copy_material_lineage(&b) {
            d.materials.remove(&b);
        } else {
            d.materials.insert(b, to.to_string());
        }
    }
    // Rows another snapshot shares are copied only when one of their cells names `from`.
    for row in &mut d.configs.rows {
        if !row.cells.iter().zip(&columns).any(|(cell, material)| *material && cell.trim().eq_ignore_ascii_case(from)) {
            continue;
        }
        let row = std::sync::Arc::make_mut(row);
        for (cell, material) in row.cells.iter_mut().zip(&columns) {
            if *material && cell.trim().eq_ignore_ascii_case(from) {
                *cell = to.to_string();
            }
        }
    }
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "material.edit";
    let i = existing(s, cmd, p)?;
    let old = s.doc.user_materials.get(i).cloned().ok_or_else(|| bad(cmd, "no such material"))?;
    let name = match str_(p, "name") {
        Some(n) => new_name(s, cmd, n, Some(&old.name))?,
        None => old.name.clone(),
    };
    let density = if p.get("density_g_cm3").is_some() { density(cmd, p)? } else { old.density };
    // A colour named after the material keeps following its name.
    let current = old.appearance.clone().map(|mut l| {
        if l.name == old.name {
            l.name = name.clone();
        }
        l
    });
    let appearance = match look(cmd, p, &name, current.as_ref())? {
        Some(l) => l,
        None => current,
    };
    let physical_card = physical_card(cmd, p)?.unwrap_or(old.physical_card);
    // An edited copy keeps its library receipt: `library.entry.status` then says it changed here.
    let material = UserMaterial { name: name.clone(), density, appearance, physical_card, origin: old.origin };
    let mut out = material_reply(cmd, &material)?;
    let sample = surface_sample(cmd, p, s.doc.surface_samples.get(&old.name))?;
    s.doc_mut().surface_samples.remove(&old.name);
    if let Some(sample) = sample {
        s.doc_mut().surface_samples.insert(name.clone(), sample);
    }
    if let Some(m) = s.doc_mut().user_materials.get_mut(i) {
        *m = material;
    }
    if name != old.name {
        move_uses(s, &old.name, &name);
        let d = s.doc_mut();
        if let Some(contact) = d.material_contacts.remove(&old.name) {
            d.material_contacts.insert(name.clone(), contact);
        }
        // Renamed, a material a file gave a body is still the file's (#25169); a material deleted
        // for another is not, so that one's look shows.
        for m in s.doc_mut().file_materials.values_mut().filter(|m| m.eq_ignore_ascii_case(&old.name)) {
            *m = name.clone();
        }
    }
    out.bodies = Some(uses(s, &name).0);
    reply(cmd, out)
}

/// Set or clear a material's contact properties.
fn contact(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "material.contact";
    let asked = str_(p, "material").ok_or_else(|| bad(cmd, "`material` is required"))?;
    let name = s.doc.material_name(asked).ok_or_else(|| bad(cmd, format!("unknown material `{asked}` (see material.list)")))?;
    let clear = p.get("clear").and_then(Value::as_bool).unwrap_or(false);
    let number =
        |k: &str| p.get(k).filter(|v| !v.is_null()).map(|v| v.as_f64().ok_or_else(|| bad(cmd, format!("`{k}` must be a number")))).transpose();
    let (stat, dynamic, restitution) = (number("static_friction")?, number("dynamic_friction")?, number("restitution")?);
    let d = s.doc_mut();
    d.material_contacts.retain(|n, _| !n.eq_ignore_ascii_case(&name));
    if clear {
        if stat.is_some() || dynamic.is_some() || restitution.is_some() {
            return Err(bad(cmd, "`clear` takes no friction or restitution"));
        }
        return Ok(serde_json::json!({"material": name, "contact": Value::Null}));
    }
    let (Some(static_friction), Some(dynamic_friction)) = (stat, dynamic) else {
        return Err(bad(cmd, "give `static_friction` and `dynamic_friction`, or `clear: true`"));
    };
    let contact = solidcraft_doc::ContactProperties { static_friction, dynamic_friction, restitution: restitution.unwrap_or(0.0) };
    if !contact.is_sane() {
        return Err(bad(cmd, format!("friction must be from 0 to {} and restitution from 0 to 1", solidcraft_doc::ContactProperties::MAX_FRICTION)));
    }
    d.material_contacts.insert(name.clone(), contact);
    Ok(
        serde_json::json!({"material": name, "contact": {"static_friction": static_friction, "dynamic_friction": dynamic_friction, "restitution": contact.restitution}}),
    )
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "material.delete";
    let i = existing(s, cmd, p)?;
    let name = s.doc.user_materials.get(i).map(|m| m.name.clone()).ok_or_else(|| bad(cmd, "no such material"))?;
    let (bodies, rows) = uses(s, &name);
    let replace = match str_(p, "replace") {
        Some(r) => {
            let r = s.doc.material_name(r).ok_or_else(|| bad(cmd, format!("unknown material `{r}` (see material.list)")))?;
            if r.eq_ignore_ascii_case(&name) {
                return Err(bad(cmd, "`replace` must be another material"));
            }
            Some(r)
        }
        None if bodies.is_empty() && rows.is_empty() => None,
        None => {
            let mut used: Vec<String> =
                bodies.iter().map(|b| format!("body `{b}`")).chain(rows.iter().map(|r| format!("configuration `{r}`"))).collect();
            if used.len() > 10 {
                let more = used.len() - 10;
                used.truncate(10);
                used.push(format!("{more} more"));
            }
            return Err(bad(cmd, format!("`{name}` is used by {}: give `replace` (a material for them)", used.join(", "))));
        }
    };
    if let Some(r) = &replace {
        move_uses(s, &name, r);
    }
    let d = s.doc_mut();
    d.user_materials.remove(i);
    d.surface_samples.remove(&name);
    // Its contact properties go with it: a material made later under the name starts without them.
    d.material_contacts.retain(|n, _| !n.eq_ignore_ascii_case(&name));
    reply(cmd, MaterialDeleted { deleted: name, replaced_by: replace, bodies, param_warnings: Vec::new() })
}

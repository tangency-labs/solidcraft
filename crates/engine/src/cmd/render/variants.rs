//! Apply sparse choices to the captured scene, after resolving the design looks.
use crate::schema::{
    TypedContract,
    render_shots::{VariantAction, VariantEdit, VariantInfo},
};
use crate::{Result, Session, params::bad};
use serde_json::Value;
use solidcraft_doc::{pbr_appearance::PbrParameters, render_finish::Finish, render_settings::RenderSettings};
use solidcraft_render::ProductScene;
use std::{collections::BTreeMap, sync::Arc};

const EDIT: &str = "render.variant.edit";
pub(super) const CONTRACT: TypedContract<VariantEdit> = TypedContract::new();

pub(super) fn list(s: &mut Session, params: &Value) -> Result<Value> {
    if !params.as_object().is_some_and(|p| p.is_empty()) {
        return Err(bad("render.variant.list", "expected an empty object"));
    }
    info(&s.doc.render)
}

fn info(settings: &RenderSettings) -> Result<Value> {
    let variants = settings
        .variants
        .iter()
        .map(|(name, v)| Ok((name.clone(), serde_json::to_value(v)?)))
        .collect::<serde_json::Result<_>>()
        .map_err(|e| bad(EDIT, e.to_string()))?;
    super::typed_reply(EDIT, VariantInfo { variants, param_warnings: vec![] })
}

pub(super) fn edit(s: &mut Session, params: &Value) -> Result<Value> {
    let VariantEdit { name, expected_revision, edit } = serde_json::from_value(params.clone()).map_err(|e| bad(EDIT, e.to_string()))?;
    if s.revision != expected_revision {
        return Err(bad(EDIT, "finish selection is stale, review the target again"));
    }
    RenderSettings::validate_name(&name).map_err(|e| bad(EDIT, e.to_string()))?;
    let mut settings = (*s.doc.render).clone();
    let variants = &mut settings.variants;
    let missing = || bad(EDIT, "unknown finish variant");
    match edit {
        VariantAction::Create {} | VariantAction::Duplicate { .. } => {
            if variants.contains_key(&name) {
                return Err(bad(EDIT, "finish variant already exists"));
            }
            let copy = match edit {
                VariantAction::Duplicate { source } => variants.get(&source).ok_or_else(missing)?.clone(),
                _ => Default::default(),
            };
            variants.insert(name, copy);
        }
        VariantAction::Delete {} => {
            variants.remove(&name).ok_or_else(missing)?;
        }
        VariantAction::Assign { shots } => variants.get_mut(&name).ok_or_else(missing)?.shots = shots,
        VariantAction::Reset {} => variants.get_mut(&name).ok_or_else(missing)?.finishes.clear(),
        VariantAction::Inherit { target } => {
            let rows = &mut variants.get_mut(&name).ok_or_else(missing)?.finishes;
            let at = rows.iter().position(|f| f.target == target).ok_or_else(|| bad(EDIT, "target has no finish"))?;
            rows.remove(at);
        }
        VariantAction::Paint { target, body, finish, color, pbr, keep_faces } => {
            let rows = &mut variants.get_mut(&name).ok_or_else(missing)?.finishes;
            let pbr = pbr.map(|[m, r, i]| PbrParameters::new(m, r, i)).transpose().map_err(|e| bad(EDIT, e.to_string()))?;
            let row = Finish { target, name: finish, color, pbr, keep_faces };
            let scene = crate::product_scene::extract(s)?;
            let position = rows.iter().position(|f| f.target == row.target).unwrap_or(rows.len());
            if let Some(old) = rows.get_mut(position) {
                *old = row;
            } else {
                rows.push(row);
            }
            let index = resolve(s, &scene, rows, EDIT)?;
            if index.get(position).and_then(|i| scene.meshes.get(*i)).is_none_or(|m| m.name != body) {
                return Err(bad(EDIT, "reviewed body no longer matches the occurrence"));
            }
        }
    }
    settings.validate().map_err(|e| bad(EDIT, e.to_string()))?;
    let reply = info(&settings)?;
    s.doc_mut().render = Arc::new(settings);
    Ok(reply)
}

pub(in crate::cmd) fn resolve(s: &Session, scene: &ProductScene, rows: &[Finish], command: &str) -> Result<Vec<usize>> {
    if rows.is_empty() {
        return Ok(vec![]);
    }
    solidcraft_doc::render_finish::validate_finishes(rows).map_err(|e| bad(command, e.to_string()))?;
    let identities = super::surface_bindings::targets(s, command)?;
    let mut wanted = BTreeMap::new();
    for row in rows {
        let name = identities.get(&row.target).ok_or_else(|| super::stale_target(command, "finish", &row.target, "changed"))?;
        if wanted.insert(name, None).is_some() {
            return Err(bad(command, "ambiguous finish occurrence"));
        }
    }
    for (target, name) in &identities {
        if wanted.contains_key(name) && !rows.iter().any(|r| &r.target == target) {
            return Err(bad(command, "ambiguous finish identity"));
        }
    }
    for (i, m) in scene.meshes.iter().enumerate() {
        if let Some(slot) = wanted.get_mut(&m.name)
            && slot.replace(i).is_some()
        {
            return Err(bad(command, "ambiguous captured finish target"));
        }
    }
    rows.iter()
        .map(|f| {
            identities
                .get(&f.target)
                .and_then(|name| wanted.get(name))
                .copied()
                .flatten()
                .ok_or_else(|| super::stale_target(command, "finish", &f.target, "is hidden or absent"))
        })
        .collect()
}

pub(in crate::cmd) fn apply(s: &Session, scene: &mut ProductScene, rows: &[Finish], command: &str) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    for (index, f) in resolve(s, scene, rows, command)?.into_iter().zip(rows) {
        let body = scene.meshes.get_mut(index).ok_or_else(|| bad(command, "finish target disappeared"))?;
        body.color = f.color;
        body.opacity = 1.0;
        body.surface = f.pbr.map(|p| p.surface(f.color)).transpose().map_err(|e| bad(command, e.to_string()))?;
        if !f.keep_faces {
            body.faces.clear();
        }
    }
    Ok(())
}

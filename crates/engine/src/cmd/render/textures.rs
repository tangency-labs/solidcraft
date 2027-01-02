//! Bounded immutable file capture; decoding is deferred to the admitted worker.
use crate::{Result, params::bad};
use serde::Deserialize;
use solidcraft_geom::MeshGeom;
use solidcraft_render::{
    ProductScene,
    job::textures::{BaseColorMode, MAX_TEXTURE_BINDINGS, MAX_TEXTURE_SOURCE_BYTES, PlanarFrame, RuntimeTextures, TextureBinding, TextureMap},
    texture_input::MapRole,
};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Override {
    body_index: usize,
    body_name: String,
    frame: PlanarFrame,
    #[serde(default)]
    base_color_srgb: Option<String>,
    #[serde(default)]
    normal_opengl: Option<String>,
    #[serde(default)]
    roughness_linear: Option<String>,
    #[serde(default)]
    metallic_linear: Option<String>,
    #[serde(default)]
    base_color_mode: BaseColorMode,
    #[serde(default)]
    flip_v: bool,
    #[serde(default = "normal_strength")]
    normal_strength: f64,
}
fn normal_strength() -> f64 {
    1.0
}
fn load(
    path: &str,
    role: MapRole,
    remaining: &mut u64,
    command: &str,
    captured: &mut std::collections::BTreeMap<(String, u8), TextureMap>,
    resources: Option<&solidcraft_doc::render_texture_resources::TextureResources>,
) -> Result<TextureMap> {
    if path.is_empty() || path.len() > 4096 || path.chars().any(char::is_control) {
        return Err(bad(command, "texture path must be a bounded local path"));
    }
    let role_key = match role {
        MapRole::BaseColor => 0,
        MapRole::NormalOpenGl => 1,
        MapRole::Roughness => 2,
        MapRole::Metallic => 3,
        MapRole::AmbientOcclusion => 4,
    };
    let key = (path.to_string(), role_key);
    if let Some(map) = captured.get(&key) {
        return Ok(map.clone());
    }
    let maximum = (*remaining).min(solidcraft_render::texture_input::MAX_TEXTURE_BYTES as u64);
    let bytes = if let Some(key) = path.strip_prefix("embedded://") {
        let id: solidcraft_doc::render_resources::HdrId = serde_json::from_value(serde_json::json!(key)).map_err(|e| bad(command, e.to_string()))?;
        let resource = resources
            .ok_or_else(|| bad(command, "embedded texture resources are unavailable"))?
            .required(&id)
            .map_err(|e| bad(command, e.to_string()))?;
        if resource.retained_bytes() as u64 > maximum {
            return Err(bad(command, "embedded texture exceeds captured source budget"));
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(resource.bytes().len()).map_err(|_| bad(command, "could not reserve captured texture"))?;
        bytes.extend_from_slice(resource.bytes());
        bytes
    } else if let Some(key) = path.strip_prefix("builtin://") {
        super::library::texture_bytes(key, role, maximum, command)?
    } else {
        solidcraft_io::vfs::read(path, maximum as usize).map_err(|e| bad(command, format!("could not capture texture: {e}")))?
    };
    if bytes.is_empty() {
        return Err(bad(command, "texture file must not be empty"));
    }
    let map = if path.starts_with("embedded://") { TextureMap::new_portable(bytes, role) } else { TextureMap::new(bytes, role) }
        .map_err(|e| bad(command, e.to_string()))?;
    *remaining = remaining.checked_sub(map.retained_bytes() as u64).ok_or_else(|| bad(command, "encoded texture capacity exceeds budget"))?;
    captured.insert(key, map.clone());
    Ok(map)
}
pub(super) fn validate_targets(scene: &ProductScene, overrides: &[Override], command: &str) -> Result<()> {
    if overrides.len() > MAX_TEXTURE_BINDINGS {
        return Err(bad(command, "at most 128 runtime texture bindings"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for input in overrides {
        input.frame.validate().map_err(|e| bad(command, e.to_string()))?;
        if !seen.insert(input.body_index) {
            return Err(bad(command, "duplicate texture target"));
        }
        let body = scene.meshes.get(input.body_index).filter(|b| b.name == input.body_name).ok_or_else(|| {
            bad(
                command,
                format!(
                    "texture ordinal and name must both match render.scene. Rebind `{}` (body {}) in a copy of the shot.",
                    input.body_name, input.body_index
                ),
            )
        })?;
        if body.transmission.is_some() || body.opacity != 1.0 || body.faces.iter().any(|f| f.transmission.is_some() || f.opacity != 1.0) {
            return Err(bad(
                command,
                format!(
                    "runtime maps support opaque bodies only. Remove maps from `{}` (body {}) in a copy of the shot.",
                    input.body_name, input.body_index
                ),
            ));
        }
        let bounds = body.mesh.bounds();
        for x in [bounds.min.x, bounds.max.x] {
            for y in [bounds.min.y, bounds.max.y] {
                for z in [bounds.min.z, bounds.max.z] {
                    input.frame.uv(solidcraft_kernel::api::record::Vec3::new(x, y, z)).map_err(|e| bad(command, e.to_string()))?;
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
pub(super) fn capture(scene: &ProductScene, overrides: &[Override], command: &str) -> Result<Option<Arc<RuntimeTextures>>> {
    capture_with_resources(scene, overrides, None, command)
}

#[cfg(test)]
pub(super) fn capture_with_resources(
    scene: &ProductScene,
    overrides: &[Override],
    resources: Option<&solidcraft_doc::render_texture_resources::TextureResources>,
    command: &str,
) -> Result<Option<Arc<RuntimeTextures>>> {
    capture_with_resources_and_filtering(scene, overrides, resources, command, false)
}

pub(super) fn capture_with_resources_and_filtering(
    scene: &ProductScene,
    overrides: &[Override],
    resources: Option<&solidcraft_doc::render_texture_resources::TextureResources>,
    command: &str,
    filtering: bool,
) -> Result<Option<Arc<RuntimeTextures>>> {
    if overrides.is_empty() {
        return Ok(None);
    }
    if overrides.len() > MAX_TEXTURE_BINDINGS {
        return Err(bad(command, "at most 128 runtime texture bodies are supported"));
    }
    validate_targets(scene, overrides, command)?;
    let mut remaining = MAX_TEXTURE_SOURCE_BYTES;
    let mut captured = std::collections::BTreeMap::new();
    let mut bindings = Vec::new();
    bindings.try_reserve_exact(overrides.len()).map_err(|_| bad(command, "could not reserve texture bindings"))?;
    for input in overrides {
        // validate_targets checked all identities and opacity before any source access.
        let mut channel = |path: &Option<String>, role| {
            path.as_ref()
                .map(|p| {
                    load(p, role, &mut remaining, command, &mut captured, resources).map_err(|error| {
                        bad(
                            command,
                            format!(
                                "Cannot load {role:?} for `{}` (body {}): {error}. Restore the source or remove the map in a copy of the shot.",
                                input.body_name, input.body_index
                            ),
                        )
                    })
                })
                .transpose()
        };
        let base_color = channel(&input.base_color_srgb, MapRole::BaseColor)?;
        let normal = channel(&input.normal_opengl, MapRole::NormalOpenGl)?;
        let roughness = channel(&input.roughness_linear, MapRole::Roughness)?;
        let metallic = channel(&input.metallic_linear, MapRole::Metallic)?;
        bindings.push(TextureBinding {
            body_index: input.body_index,
            body_name: input.body_name.clone(),
            frame: input.frame,
            normal_strength: input.normal_strength,
            base_color,
            normal,
            roughness,
            metallic,
            base_color_mode: input.base_color_mode,
            flip_v: input.flip_v,
        });
    }
    let resources = RuntimeTextures::new(bindings).map_err(|e| bad(command, e.to_string()))?.with_filtering(filtering);
    resources.validate_scene(scene).map_err(|e| bad(command, e.to_string()))?;
    Ok(Some(Arc::new(resources)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use solidcraft_geom::{Aabb3, Mesh};
    #[test]
    fn unsupported_or_stale_map_targets_fail_before_file_io() {
        let scene = ProductScene {
            bounds: Aabb3::EMPTY,
            meshes: vec![solidcraft_render::ProductMesh {
                name: "Glass".into(),
                mesh: Arc::new(Mesh { positions: vec![solidcraft_kernel::api::record::Vec3::ZERO], ..Default::default() }),
                color: [255; 3],
                opacity: 1.,
                surface: None,
                transmission: Some(solidcraft_render::transmission::Transmission::new(solidcraft_kernel::api::record::Vec3::ZERO, Some(1.)).unwrap()),
                faces: vec![],
            }],
        };
        let value =
            json!({"body_index":0,"body_name":"Glass","frame":{"origin":[0,0,0],"u":[1,0,0],"v":[0,1,0]},"base_color_srgb":"nonexistent-image.png"});
        let input: Override = serde_json::from_value(value.clone()).unwrap();
        assert!(capture(&scene, &[input], "render.start").unwrap_err().to_string().contains("opaque bodies"));
        let mut stale = value.clone();
        stale["body_name"] = json!("Stale");
        let input: Override = serde_json::from_value(stale).unwrap();
        assert!(capture(&scene, &[input], "render.start").unwrap_err().to_string().contains("ordinal and name"));
        let mut opaque = scene;
        opaque.meshes[0].transmission = None;
        let input: Override = serde_json::from_value(value.clone()).unwrap();
        let error = capture(&opaque, &[input], "render.preflight").unwrap_err().to_string();
        for phrase in ["Glass", "body 0", "BaseColor", "copy"] {
            assert!(error.contains(phrase), "{error}");
        }
        let mut unknown = value;
        unknown["metallic_map"] = json!("foo");
        assert!(serde_json::from_value::<Override>(unknown).is_err());
    }
}

//! Capture source maps atomically, retain exact bytes, and bind a local physical frame.
use crate::schema::render_surface_resources::{
    ImageInfo, ImportParams, ImportResult, ListParams, ListResult, RemoveParams, RemoveResult, ResourceInfo, TextureFile,
};
use crate::{Result, Session, params::bad, schema::TypedContract};
use serde_json::{Value, json};
use solidcraft_doc::{
    render_resources::HdrId,
    render_settings::RenderJob,
    render_surface::{EmbeddedSurfaceKind, EmbeddedSurfaceSource, MapRecipe, SavedSurface, SurfaceSource},
    render_texture_resources::{MAX_TEXTURE_RESOURCE_BYTES, TextureProvenance, TextureResource, TextureResources},
};
use solidcraft_geom::MeshGeom;
use solidcraft_render::job::textures::PlanarFrame;
use solidcraft_render::texture_input::MapRole;
use std::{collections::BTreeMap, sync::Arc};

pub(super) const IMPORT_CONTRACT: TypedContract<ImportParams> = TypedContract::new();
pub(super) const LIST_CONTRACT: TypedContract<ListParams> = TypedContract::new();
pub(super) const REMOVE_CONTRACT: TypedContract<RemoveParams> = TypedContract::new();

fn id(value: &str, command: &str) -> Result<HdrId> {
    serde_json::from_value(json!(value)).map_err(|e| bad(command, e.to_string()))
}
/// Keep the source untouched. Work on byte codes, without sRGB conversion.
fn remap(data: &mut [u8], channel: Option<char>, invert: bool, directx: bool) -> std::result::Result<(), &'static str> {
    if let Some(channel) = channel {
        let index = "rgba".find(channel).ok_or("unknown image channel")?;
        for pixel in data.as_chunks_mut::<4>().0 {
            let v = if invert { 255 - pixel[index] } else { pixel[index] };
            *pixel = [v, v, v, 255];
        }
    } else if directx {
        for [_, green, _, _] in data.as_chunks_mut::<4>().0 {
            *green = 255 - *green;
        }
    }
    Ok(())
}

// At most five distinct inputs, each admitted at 1024² or less before decoding.
// Share the validated decode across all channels, even if the file changes on disk.
struct Capture<'a> {
    resources: &'a mut TextureResources,
    provenance: TextureProvenance,
    files: BTreeMap<String, (HdrId, solidcraft_render::texture_input::DecodedTexture)>,
    recipes: Vec<MapRecipe>,
    inputs: BTreeMap<String, ImageInfo>,
}
impl Capture<'_> {
    fn map(&mut self, input: Option<&TextureFile>, role: MapRole) -> Result<Option<HdrId>> {
        use image::ImageEncoder;
        let command = "render.surface.import";
        let Some(input) = input else { return Ok(None) };
        let fail = |message: String| bad(command, format!("{role:?}: {message}"));
        let path = &input.path;
        if path.trim().is_empty() || path.len() > 4096 || path.chars().any(char::is_control) || path.to_ascii_lowercase().contains("<udim>") {
            return Err(fail("choose one local PNG or JPEG, not a tile pattern".into()));
        }
        let expected = input.expected_sha256.as_deref().map(|value| id(value, command)).transpose()?;
        if let std::collections::btree_map::Entry::Vacant(slot) = self.files.entry(path.clone()) {
            let bytes = solidcraft_io::vfs::read(path, solidcraft_render::texture_input::MAX_TEXTURE_BYTES)
                .map_err(|e| fail(format!("could not capture texture: {e}")))?;
            let (resource, pixels) = TextureResource::with_pixels(bytes, self.provenance.clone()).map_err(|e| fail(e.to_string()))?;
            let original = self.resources.insert(resource).map_err(|e| fail(e.to_string()))?;
            slot.insert((original, pixels));
        }
        let &(original, ref pixels) = self.files.get(path).ok_or_else(|| fail("missing captured image".into()))?;
        if expected.is_some_and(|id| id != original) {
            return Err(fail("texture file changed since selection; inspect and select it again".into()));
        }
        let resource = self.resources.required(&original).map_err(|e| fail(e.to_string()))?;
        resource.validate_role(role).map_err(|e| fail(e.to_string()))?;
        let [width, height] = resource.dimensions();
        let channels = "rgba".chars().filter(|&c| pixels.has_channel(c)).collect();
        let key = match role {
            MapRole::BaseColor => "base_color_srgb",
            MapRole::NormalOpenGl => "normal_opengl",
            MapRole::Roughness => "roughness_linear",
            MapRole::Metallic => "metallic_linear",
            MapRole::AmbientOcclusion => "occlusion_linear",
        };
        self.inputs.insert(key.into(), ImageInfo { sha256: original.to_string(), width, height, channels });
        let recipe = MapRecipe { role, original, channel: input.channel, invert: input.invert, directx: input.directx };
        recipe.validate().map_err(|e| fail(e.to_string()))?;
        if role == MapRole::NormalOpenGl && !pixels.has_channel('b') {
            return Err(fail("a tangent normal requires RGB".into()));
        }
        let prepare = input.channel.is_some() || input.directx || (input.portable_png && resource.validate_cpu_encoding().is_err());
        if !prepare {
            return Ok(Some(original));
        }
        if let Some(channel) = input.channel
            && !pixels.has_channel(channel)
        {
            return Err(fail(format!("image has no {channel} channel")));
        }
        let mut data = pixels.rgba().to_vec();
        remap(&mut data, input.channel, input.invert, input.directx).map_err(|e| fail(e.into()))?;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&data, width, height, image::ExtendedColorType::Rgba8)
            .map_err(|e| fail(e.to_string()))?;
        let prepared = TextureResource::new(png, self.provenance.clone()).map_err(|e| fail(e.to_string()))?;
        self.recipes.push(recipe);
        self.resources.insert(prepared).map(Some).map_err(|e| fail(e.to_string()))
    }
}

pub(super) fn import(s: &mut Session, params: &Value) -> Result<Value> {
    let command = "render.surface.import";
    let mut input: ImportParams = serde_json::from_value(params.clone()).map_err(|e| bad(command, e.to_string()))?;
    let mut setup = super::patched_settings(s, &input.name, &input.set, command)?;
    if !matches!(setup.job, Some(RenderJob::CpuRaytrace { .. } | RenderJob::GpuPath { .. })) {
        return Err(bad(command, "imported surface maps require an explicit CPU raytrace or GPU path setup"));
    }
    if s.doc.render.setups.get(&input.name).is_some_and(|previous| previous.surfaces != setup.surfaces) {
        return Err(bad(command, "setup patch cannot erase saved surface bindings; use explicit unbind"));
    }
    let frame = PlanarFrame { origin: input.frame.origin, u: input.frame.u, v: input.frame.v };
    frame.validate().map_err(|e| bad(command, e.to_string()))?;
    if !input.normal_strength.is_finite() || !(0.0..=1.0).contains(&input.normal_strength) {
        return Err(bad(command, "normal strength must be finite in 0..1"));
    }
    if let Some(orm) = input.maps.orm.take() {
        let maps = &mut input.maps;
        if orm.channel.is_some()
            || orm.invert
            || orm.directx
            || maps.roughness_linear.is_some()
            || maps.metallic_linear.is_some()
            || maps.occlusion_linear.is_some()
        {
            return Err(bad(command, "choose either ORM or individual scalar channels"));
        }
        let select = |channel| Some(TextureFile { channel: Some(channel), ..orm.clone() });
        maps.occlusion_linear = select('r');
        maps.roughness_linear = select('g');
        maps.metallic_linear = select('b');
    }
    if input.maps.base_color_srgb.is_none()
        && input.maps.normal_opengl.is_none()
        && input.maps.roughness_linear.is_none()
        && input.maps.metallic_linear.is_none()
        && input.maps.occlusion_linear.is_none()
    {
        return Err(bad(command, "import at least one explicitly typed surface map"));
    }
    let scene = crate::product_scene::extract(s)?;
    let body = scene
        .meshes
        .get(input.body_index)
        .filter(|body| body.name == input.body_name)
        .ok_or_else(|| bad(command, "body ordinal and name must both match render.scene"))?;
    if body.opacity != 1.0 || body.transmission.is_some() || body.faces.iter().any(|face| face.opacity != 1.0 || face.transmission.is_some()) {
        return Err(bad(command, "imported maps support opaque bodies only"));
    }
    let bounds = body.mesh.bounds();
    for x in [bounds.min.x, bounds.max.x] {
        for y in [bounds.min.y, bounds.max.y] {
            for z in [bounds.min.z, bounds.max.z] {
                frame.uv(solidcraft_kernel::api::record::Vec3::new(x, y, z)).map_err(|e| bad(command, e.to_string()))?;
            }
        }
    }
    let targets = super::surface_bindings::targets(s, command)?;
    let mut matching = targets.iter().filter(|(_, name)| **name == input.body_name);
    let target = matching.next().map(|(target, _)| target.clone()).ok_or_else(|| bad(command, "surface target has no stable identity"))?;
    if matching.next().is_some() {
        return Err(bad(command, "surface target has ambiguous identity"));
    }
    if !input.replace && setup.surfaces.iter().any(|binding| binding.target == target) {
        return Err(bad(command, "surface target already has a binding; explicit replacement required"));
    }
    let world = s.world_state()?;
    let computed = world.bodies.iter().find(|body| body.name == input.body_name).ok_or_else(|| bad(command, "surface world body disappeared"))?;
    let inverse = solidcraft_doc::mat_inverse(&computed.source_transform).ok_or_else(|| bad(command, "surface placement is not invertible"))?;
    let local_frame = super::surface_bindings::transform(frame, &inverse, command)?;
    let provenance = TextureProvenance { author: input.provenance.author, source: input.provenance.source, license: input.provenance.license };
    let mut settings = (*s.doc.render).clone();
    let mut capture =
        Capture { resources: &mut settings.texture_resources, provenance, files: BTreeMap::new(), recipes: Vec::new(), inputs: BTreeMap::new() };
    let source = EmbeddedSurfaceSource {
        kind: EmbeddedSurfaceKind::Embedded,
        base_color: capture.map(input.maps.base_color_srgb.as_ref(), MapRole::BaseColor)?,
        normal_open_gl: capture.map(input.maps.normal_opengl.as_ref(), MapRole::NormalOpenGl)?,
        roughness: capture.map(input.maps.roughness_linear.as_ref(), MapRole::Roughness)?,
        metallic: capture.map(input.maps.metallic_linear.as_ref(), MapRole::Metallic)?,
        occlusion: capture.map(input.maps.occlusion_linear.as_ref(), MapRole::AmbientOcclusion)?,
        recipes: capture.recipes,
        flip_v: input.flip_v,
    };
    let inputs = capture.inputs;
    setup
        .surfaces
        .set(
            SavedSurface { target, source: SurfaceSource::Embedded(source.clone()), local_frame, normal_strength: input.normal_strength },
            input.replace,
        )
        .map_err(|e| bad(command, e.to_string()))?;
    settings.setups.insert(input.name.clone(), setup.clone());
    settings.validate().map_err(|e| bad(command, e.to_string()))?;
    if settings.texture_resources.total_bytes() > MAX_TEXTURE_RESOURCE_BYTES {
        return Err(bad(command, "encoded texture resources exceed the design budget"));
    }
    let resources = source.resources().map(|digest| digest.to_string()).collect();
    let mut warnings = Vec::new();
    if source.occlusion.is_some() {
        warnings.push("Occlusion is saved separately. CPU and GPU ray tracing do not apply it.".into());
    }
    let result = ImportResult {
        warnings,
        inputs,
        name: input.name,
        setup: serde_json::to_value(setup).map_err(|e| bad(command, e.to_string()))?,
        resources,
        self_contained: true,
        mapping_space: "definition_local_mm".into(),
    };
    if settings != *s.doc.render {
        s.doc_mut().render = Arc::new(settings);
    }
    serde_json::to_value(result).map_err(|e| bad(command, e.to_string()))
}

fn users(s: &Session, id: HdrId) -> Vec<String> {
    s.doc
        .render
        .setups
        .iter()
        .filter(|(_, setup)| {
            setup.surfaces.iter().any(|binding| match &binding.source {
                SurfaceSource::Embedded(source) => source.resources().any(|resource| resource == id),
                SurfaceSource::Builtin(_) => false,
            })
        })
        .map(|(name, _)| name.clone())
        .collect()
}
pub(super) fn list(s: &mut Session, params: &Value) -> Result<Value> {
    let command = "render.texture.list";
    let _: ListParams = serde_json::from_value(params.clone()).map_err(|e| bad(command, e.to_string()))?;
    let resources = s
        .doc
        .render
        .texture_resources
        .iter()
        .map(|(id, resource)| {
            Ok(ResourceInfo {
                sha256: id.to_string(),
                encoded_bytes: resource.bytes().len(),
                dimensions: resource.dimensions(),
                provenance: serde_json::to_value(resource.provenance()).map_err(|e| bad(command, e.to_string()))?,
                users: users(s, *id),
            })
        })
        .collect::<Result<_>>()?;
    let encoded_bytes = s.doc.render.texture_resources.iter().map(|(_, resource)| resource.bytes().len()).sum();
    serde_json::to_value(ListResult { resources, encoded_bytes }).map_err(|e| bad(command, e.to_string()))
}
pub(super) fn remove(s: &mut Session, params: &Value) -> Result<Value> {
    let command = "render.texture.remove";
    let input: RemoveParams = serde_json::from_value(params.clone()).map_err(|e| bad(command, e.to_string()))?;
    let id = id(&input.sha256, command)?;
    let users = users(s, id);
    if !users.is_empty() {
        return Err(bad(command, format!("texture is referenced by render setups: {}; unbind it first", users.join(", "))));
    }
    let mut settings = (*s.doc.render).clone();
    let removed = settings.texture_resources.remove(&id).is_some();
    settings.validate().map_err(|e| bad(command, e.to_string()))?;
    if removed {
        s.doc_mut().render = Arc::new(settings);
    }
    serde_json::to_value(RemoveResult { sha256: input.sha256, removed }).map_err(|e| bad(command, e.to_string()))
}

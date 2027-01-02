//! Bounded planar appearance borrowed from the established native path atlas.
use super::{core::Device, invalid, scene_error};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    ProductScene,
    job::{CancelToken, JobOptions, Result, textures::RuntimeTextures},
};

const MAX_PACKED_BYTES: u64 = 16 << 20;
const MAX_DIMENSION: u32 = 1024;
const MAX_BINDINGS: usize = 16;
const BENCHMARK_MAX_PACKED_BYTES: u64 = 32 << 20;
const BENCHMARK_MAX_BINDINGS: usize = 32;
const EXTENDED_AUTHORED_MAX_PACKED_BYTES: u64 = 80 << 20;
const EXTENDED_AUTHORED_MAX_BINDINGS: usize = 104;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum AtlasPolicy {
    Standard,
    Benchmark,
    ExtendedAuthored,
}
impl AtlasPolicy {
    fn packed_bytes(self) -> u64 {
        match self {
            Self::Standard => MAX_PACKED_BYTES,
            Self::Benchmark => BENCHMARK_MAX_PACKED_BYTES,
            Self::ExtendedAuthored => EXTENDED_AUTHORED_MAX_PACKED_BYTES,
        }
    }
    fn bindings(self) -> (usize, &'static str) {
        match self {
            Self::Standard => (MAX_BINDINGS, "Penumbra planar map pilot accepts at most sixteen body bindings"),
            Self::Benchmark => (BENCHMARK_MAX_BINDINGS, "Penumbra large-atlas benchmark accepts at most thirty-two body bindings"),
            Self::ExtendedAuthored => (EXTENDED_AUTHORED_MAX_BINDINGS, "Penumbra extended authored benchmark accepts at most 104 body bindings"),
        }
    }
}
/// Keep the standard conventions for small jobs; the extended lane is
/// explicitly limited to its qualified 512-square legacy source textures.
pub(super) fn tiled_atlas_policy(maps: &RuntimeTextures) -> AtlasPolicy {
    if maps.bindings().len() > MAX_BINDINGS { AtlasPolicy::ExtendedAuthored } else { AtlasPolicy::Standard }
}

const LEGACY_SAMPLER: &str = include_str!("../path/textures.wgsl");

fn check_face_overrides(index: usize, name: &str, faces: usize, roughness: bool, metallic: bool) -> Result<()> {
    if faces > 0 && (roughness || metallic) {
        let role = match (roughness, metallic) {
            (true, true) => "roughness and metallic maps",
            (true, false) => "roughness map",
            _ => "metallic map",
        };
        return Err(invalid(format!(
            "Penumbra cannot use the {role} on `{name}` (body {index}) with face overrides. Remove the maps in a copy of the shot to retain the face finishes."
        )));
    }
    Ok(())
}

pub(super) fn validate(
    gpu: &Device,
    maps: &RuntimeTextures,
    scene: &ProductScene,
    origin: Vec3,
    options: JobOptions,
    policy: AtlasPolicy,
) -> Result<u64> {
    if !gpu.supports_texture_storage() {
        return Err(invalid("Penumbra texture maps require seven compute storage buffers"));
    }
    if options.texture_filtering || maps.filtering() || options.lens.is_some() {
        return Err(invalid("Penumbra planar maps do not yet support anisotropic filtering or lens blur"));
    }
    let (binding_limit, message) = policy.bindings();
    if maps.bindings().len() > binding_limit {
        return Err(invalid(message));
    }
    // Validate by bound body, not by scene. Independently certified glass
    // can share the film and BVH, but never owns an opaque texture slot.
    maps.validate_scene(scene)?;
    for b in maps.bindings() {
        let body = &scene.meshes[b.body_index];
        check_face_overrides(b.body_index, &b.body_name, body.faces.len(), b.roughness.is_some(), b.metallic.is_some())?;
        let conductor = body.surface.is_some_and(|s| s.metallic() == 1.0);
        let dielectric = body.surface.is_some_and(super::is_opaque_dielectric);
        if conductor && b.metallic.is_some() && body.surface.and_then(|s| s.clear_coat()).is_some_and(|coat| coat.weight() > 0.0 && coat.ior() != 1.0)
        {
            return Err(invalid(format!(
                "Penumbra coated conductor requires scalar metallic 1; mixed metallic maps are unsupported. Remove the metallic map from `{}` (body {}) in a copy of the shot.",
                b.body_name, b.body_index
            )));
        }
        // Dielectric maps initially admit only a certified zero metallic
        // channel, with no silent mixed closure or per-face PBR fallback.
        if (b.metallic.is_some() || b.roughness.is_some()) && !(conductor || dielectric) {
            let reason = if b.metallic.is_some() {
                "Penumbra metallic maps require a pure-conductor base without face overrides or a bounded opaque dielectric with zero metallic texels"
            } else {
                "Penumbra roughness maps require a pure conductor without face overrides or a bounded opaque dielectric"
            };
            return Err(invalid(format!("{reason}. Remove the maps from `{}` (body {}) in a copy of the shot.", b.body_name, b.body_index)));
        }
        let p = b.frame.origin;
        if (p[0] - origin.x).abs() > 10_000.0 || (p[1] - origin.y).abs() > 10_000.0 || (p[2] - origin.z).abs() > 10_000.0 {
            return Err(scene_error("Penumbra map origin is outside the camera-relative coordinate envelope"));
        }
        for m in [&b.base_color, &b.normal, &b.roughness, &b.metallic].into_iter().flatten() {
            if policy == AtlasPolicy::ExtendedAuthored && (m.gpu_mip_filtering() || m.dimensions() != [512, 512]) {
                return Err(invalid("Penumbra extended authored benchmark requires legacy 512x512 studio maps"));
            }
            if m.dimensions().into_iter().any(|d| d > MAX_DIMENSION) {
                return Err(invalid("Penumbra planar maps are limited to 1024 texels per axis"));
            }
        }
    }
    let (compact, plan) = atlas_layout(gpu, maps, scene.meshes.len(), policy)?;
    if compact { plan.compact_working_bytes(maps) } else { Ok(maps.working_bytes()) }
}

/// Check/Start both validate the one immutable content/role/policy identity
/// before doing transport. Use actual decoded values, not a catalog whitelist.
pub(super) fn certify_dielectric_metallic(maps: &RuntimeTextures, scene: &ProductScene, cancel: &CancelToken) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for b in maps.bindings() {
        cancel.check()?;
        if !scene.meshes[b.body_index].surface.is_some_and(super::is_opaque_dielectric) {
            continue;
        }
        let Some(map) = &b.metallic else { continue };
        if !seen.insert(map.identity()) {
            continue;
        }
        let decoded = map.decode_encoded(cancel)?;
        for chunk in decoded.rgba().chunks(64 * 1024) {
            cancel.check()?;
            if chunk.as_chunks::<4>().0.iter().any(|p| p[0] != 0 || p[1] != 0 || p[2] != 0) {
                return Err(invalid(format!(
                    "Penumbra opaque dielectric metallic maps have to encode zero in every RGB texel. Remove the metallic map from `{}` (body {}) in a copy of the shot.",
                    b.body_name, b.body_index
                )));
            }
        }
    }
    cancel.check()
}

fn atlas_layout(gpu: &Device, maps: &RuntimeTextures, count: usize, policy: AtlasPolicy) -> Result<(bool, crate::path::textures::AtlasPlan)> {
    let cap = policy.packed_bytes();
    let limit = cap.min(gpu.map_binding_limit());
    let float = crate::path::textures::atlas_plan(maps, count, false);
    if float.packed_bytes() <= limit {
        return Ok((false, float));
    }
    let compact = crate::path::textures::atlas_plan(maps, count, true);
    let bytes = compact.packed_bytes();
    if bytes > limit {
        return Err(invalid(format!(
            "Penumbra packed planar atlas exceeds its {} MiB/device binding limit ({bytes} > {limit} bytes after compact legacy packing)",
            cap >> 20
        )));
    }
    Ok((true, compact))
}

pub(super) fn pack(gpu: &Device, maps: &RuntimeTextures, count: usize, origin: Vec3, cancel: &CancelToken, policy: AtlasPolicy) -> Result<Vec<u8>> {
    let (compact, _) = atlas_layout(gpu, maps, count, policy)?;
    crate::path::textures::flatten_with_legacy_layout(Some(maps), count, origin, cancel, compact)
}

/// Reuse the production atlas fetch, repeat, sRGB, trilinear and local normal
/// code. Only the binding slot and ray-footprint adapter differ in Wavefront.
pub(super) fn shader(source: &str) -> super::core::Result<String> {
    let (sampling, _) = LEGACY_SAMPLER.split_once("fn texture_plane_differential").ok_or("missing shared texture sampling block")?;
    let (_, mapping) = LEGACY_SAMPLER.split_once("struct TextureSurface").ok_or("missing shared texture surface block")?;
    let (mapping, _) = mapping.split_once("@compute").ok_or("missing shared texture reference boundary")?;
    let sampling = sampling.replace("@group(0) @binding(5)", "@group(0) @binding(8)").replace("    if !HAS_TEXTURES {return 0u;}\n", "");
    let texel = "    let encoded=unpack4x8unorm(texture_words[offset+pixel]).xyz;";
    if sampling.matches(texel).count() != 1 {
        return Err("missing or duplicate shared legacy texture decode tail".into());
    }
    let sampling = sampling.replacen(texel, &format!("{}{texel}", include_str!("compact_texel.wgsl")), 1);
    let included = format!("{sampling}\nstruct TextureSurface{mapping}\n{}", include_str!("texture_footprint.wgsl"));
    Ok(source.replace("// PENUMBRA_TEXTURE_BINDING", &included).replace("    // PENUMBRA_TEXTURE_SHADE", include_str!("texture_shade.wgsl")))
}

#[test]
fn roughness_refusal_identifies_only_the_painted_occurrence() {
    check_face_overrides(0, "Cover.1", 0, true, false).unwrap();
    let error = check_face_overrides(1, "Cover.2", 1, true, false).unwrap_err().to_string();
    for phrase in ["Cover.2", "body 1", "roughness", "face overrides", "copy"] {
        assert!(error.contains(phrase), "{error}");
    }
    assert!(!error.contains("Cover.1"));
    check_face_overrides(1, "Cover.2", 1, false, false).unwrap();
    assert!(check_face_overrides(1, "Cover.2", 1, false, true).is_err());
}

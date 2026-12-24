//! Body lookup, planar records and linear mip chains. The quality policy packs
//! original RGBA8 source texels and linear RGBA16_UNORM mip tails.
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::job::{
    CancelToken, ErrorCode, JobError, Result,
    textures::{BaseColorMode, RuntimeTextures, TextureMap, normal_direction_variance, unit_normal_texel},
};
use solidcraft_render::texture_input::MapRole;
use solidcraft_viewport::surface::srgb8_to_linear;

// The compact legacy lane stores source bytes plus exact f32 decode tables.
// Its level count and sampler flags are identical to the float legacy lane.
const COMPACT_DECODE_WORDS: usize = 2 * 256;
use solidcraft_render::texture_sampling::{
    TextureView,
    mips::{MAX_MIP_TAIL_BYTES, MipChain},
};

fn vector(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}
fn write_word(bytes: &mut [u8], word: usize, value: u32) -> Result<()> {
    bytes
        .get_mut(word * 4..word * 4 + 4)
        .ok_or_else(|| JobError::new(ErrorCode::Internal, "texture record outside allocation"))?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}
fn pixels(
    bytes: &mut Vec<u8>,
    map: Option<&TextureMap>,
    cancel: &CancelToken,
    quality: bool,
    compact_legacy: bool,
    shared: &mut std::collections::BTreeMap<([u8; 32], u8), (u32, [u32; 2])>,
) -> Result<(u32, [u32; 2])> {
    let Some(map) = map else {
        return Ok((0, [0; 2]));
    };
    cancel.check()?;
    if let Some(record) = shared.get(&map.identity()) {
        return Ok(*record);
    }
    if compact_legacy && !quality && !map.gpu_mip_filtering() {
        let encoded = map.decode_encoded(cancel)?;
        let offset = bytes.len() / 4;
        bytes.resize(bytes.len() + 8 * 4, 0);
        let pixel_offset =
            u32::try_from(bytes.len() / 4).map_err(|_| JobError::new(ErrorCode::LimitExceeded, "compact texture buffer offset overflow"))?;
        let [width, height] = map.dimensions();
        let kind = if map.role() == MapRole::BaseColor { 6 } else { 7 };
        for (index, word) in [1, 2, 0, 0, pixel_offset, width, height, kind].into_iter().enumerate() {
            write_word(bytes, offset + index, word)?;
        }
        // Copy immutable normalized source RGBA8 without generating mips or
        // applying the quality lane's per-texel normal renormalization.
        for chunk in encoded.rgba().chunks(64 * 1024) {
            cancel.check()?;
            bytes.extend_from_slice(chunk);
        }
        let record =
            (u32::try_from(offset).map_err(|_| JobError::new(ErrorCode::LimitExceeded, "compact texture descriptor overflow"))?, [width, height]);
        shared.insert(map.identity(), record);
        return Ok(record);
    }
    let (encoded, mut rgba) = map.decode_with_source(cancel)?;
    let normal_variance = quality && map.role() == MapRole::NormalOpenGl;
    if normal_variance {
        for (index, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if index % 1024 == 0 {
                cancel.check()?;
            }
            let normal = unit_normal_texel([pixel[0], pixel[1], pixel[2]]);
            pixel[..3].copy_from_slice(&normal);
        }
    }
    let view = TextureView::new(&rgba, map.dimensions()).map_err(|error| JobError::new(ErrorCode::InvalidRequest, error.to_string()))?;
    // Decode roles before averaging: reflectance is linear sRGB; scalar and
    // tangent-normal channels remain linear data. Alpha never participates.
    // Portable inputs already use mips. The explicit quality policy also
    // filters legacy inputs, without altering their scalar-face precedence.
    let mips = if quality || map.gpu_mip_filtering() {
        Some(MipChain::prepare(view, MAX_MIP_TAIL_BYTES, || cancel.is_cancelled()).map_err(|error| {
            JobError::new(if cancel.is_cancelled() { ErrorCode::Cancelled } else { ErrorCode::InvalidRequest }, error.to_string())
        })?)
    } else {
        None
    };
    let level_count = mips.as_ref().map_or(1, MipChain::level_count);
    let offset = bytes.len() / 4;
    let descriptor_words = 4 + level_count * 4;
    bytes.resize(bytes.len() + descriptor_words * 4, 0);
    write_word(bytes, offset, level_count as u32)?;
    write_word(bytes, offset + 1, 2)?;
    write_word(bytes, offset + 2, u32::from(map.gpu_mip_filtering()))?;
    for level in 0..level_count {
        let (pixels, dimensions) = match &mips {
            Some(mips) => (
                mips.level(level).ok_or_else(|| JobError::new(ErrorCode::Internal, "missing prepared GPU mip pixels"))?,
                mips.dimensions(level).ok_or_else(|| JobError::new(ErrorCode::Internal, "missing prepared GPU mip dimensions"))?,
            ),
            None => (view, map.dimensions()),
        };
        let descriptor = offset + 4 + level * 4;
        let pixel_offset = u32::try_from(bytes.len() / 4).map_err(|_| JobError::new(ErrorCode::LimitExceeded, "GPU mip buffer offset overflow"))?;
        write_word(bytes, descriptor, pixel_offset)?;
        write_word(bytes, descriptor + 1, dimensions[0])?;
        write_word(bytes, descriptor + 2, dimensions[1])?;
        if quality {
            if level == 0 {
                let encoding = match map.role() {
                    MapRole::BaseColor => 1,
                    MapRole::NormalOpenGl => 4,
                    _ => 2,
                };
                write_word(bytes, descriptor + 3, encoding)?;
                bytes.extend_from_slice(encoded.rgba());
            } else {
                write_word(bytes, descriptor + 3, if normal_variance { 5 } else { 3 })?;
                for (index, pixel) in pixels.rgba().as_chunks::<4>().0.iter().enumerate() {
                    if index % 1024 == 0 {
                        cancel.check()?;
                    }
                    let [r, g, b, alpha] = pixel.map(f64::from);
                    // Recover the mean length independently of direction quantization.
                    // This alpha lane has no material-opacity meaning.
                    let alpha = if normal_variance { normal_direction_variance([r, g, b]) } else { alpha };
                    for value in [r, g, b, alpha] {
                        bytes.extend_from_slice(&((value.clamp(0.0, 1.0) * 65535.0).round() as u16).to_le_bytes());
                    }
                }
            }
        } else {
            for (index, value) in pixels.rgba().iter().enumerate() {
                if index % 4096 == 0 {
                    cancel.check()?;
                }
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    let record = (u32::try_from(offset).map_err(|_| JobError::new(ErrorCode::LimitExceeded, "texture buffer offset overflow"))?, map.dimensions());
    shared.insert(map.identity(), record);
    Ok(record)
}
/// Content identity of the packed buffer [`flatten`] builds for these inputs: every field it reads
/// (map content digests and roles, frames, strengths, filtering policy, body count) and the rebase
/// origin its frames are relative to. The packed bytes are a pure function of it, so equal keys
/// may share one device buffer. Hashes descriptors only, never pixels.
pub(super) fn cache_key(resources: &RuntimeTextures, body_count: usize, origin: Vec3) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for value in [origin.x, origin.y, origin.z] {
        hasher.update(value.to_bits().to_le_bytes());
    }
    for binding in resources.bindings() {
        let frame = [binding.frame.origin, binding.frame.u, binding.frame.v];
        for value in frame.into_iter().flatten().chain([binding.normal_strength]) {
            hasher.update(value.to_bits().to_le_bytes());
        }
    }
    hasher.update((body_count as u64).to_le_bytes());
    hasher.update([u8::from(resources.filtering())]);
    hasher.update((resources.bindings().len() as u64).to_le_bytes());
    for binding in resources.bindings() {
        hasher.update((binding.body_index as u64).to_le_bytes());
        hasher.update([u8::from(binding.flip_v), u8::from(binding.base_color_mode == BaseColorMode::Replace)]);
        for map in [&binding.base_color, &binding.normal, &binding.roughness, &binding.metallic] {
            match map {
                None => hasher.update([0u8]),
                Some(map) => {
                    let (digest, role) = map.identity();
                    hasher.update([1u8, role]);
                    hasher.update(digest);
                    for extent in map.dimensions() {
                        hasher.update(extent.to_le_bytes());
                    }
                }
            }
        }
    }
    hasher.finalize().into()
}

pub(crate) fn flatten(resources: Option<&RuntimeTextures>, body_count: usize, origin: Vec3, cancel: &CancelToken) -> Result<Vec<u8>> {
    flatten_with_legacy_layout(resources, body_count, origin, cancel, false)
}

pub(crate) fn flatten_with_legacy_layout(
    resources: Option<&RuntimeTextures>,
    body_count: usize,
    origin: Vec3,
    cancel: &CancelToken,
    compact_legacy: bool,
) -> Result<Vec<u8>> {
    let Some(resources) = resources else {
        return Ok(vec![0; 16]);
    };
    let header = (4 + body_count + 1).next_multiple_of(4);
    let record_words = resources.bindings().len() * 24;
    let capacity = usize::try_from(packed_bytes_with_legacy_layout(resources, body_count, compact_legacy))
        .map_err(|_| JobError::new(ErrorCode::LimitExceeded, "GPU mip buffer capacity overflow"))?;
    let mut bytes = super::scene::reserved(capacity)?;
    bytes.resize((header + record_words) * 4, 0);
    write_word(&mut bytes, 0, (body_count + 1) as u32)?;
    write_word(&mut bytes, 1, u32::from(resources.filtering()))?;
    if compact_legacy {
        let table = u32::try_from(bytes.len() / 4).map_err(|_| JobError::new(ErrorCode::LimitExceeded, "compact decode table offset overflow"))?;
        write_word(&mut bytes, 2, table)?;
        // Use the exact same formula and f64-to-f32 boundary as
        // TextureMap::decode_with_source, for all 256 entries of each role.
        for i in 0..=u8::MAX {
            bytes.extend_from_slice(&(srgb8_to_linear(i) as f32).to_le_bytes());
        }
        for i in 0..=u8::MAX {
            bytes.extend_from_slice(&((f64::from(i) / 255.0) as f32).to_le_bytes());
        }
    }
    let mut shared = std::collections::BTreeMap::new();
    for (index, binding) in resources.bindings().iter().enumerate() {
        cancel.check()?;
        let record = header + index * 24;
        write_word(&mut bytes, 4 + binding.body_index + 1, record as u32)?;
        let delta = vector(binding.frame.origin) - origin;
        if [delta.x, delta.y, delta.z].iter().any(|v| v.abs() > 1e7) {
            return Err(JobError::new(ErrorCode::InvalidScene, "texture frame must be within 1e7 mm of the scene centre (rebase origin)"));
        }
        let u = vector(binding.frame.u);
        let v = vector(binding.frame.v);
        for (offset, p) in [(0, delta), (4, u / u.len2()), (8, v / v.len2())] {
            for (k, c) in [p.x, p.y, p.z].into_iter().enumerate() {
                write_word(&mut bytes, record + offset + k, (c as f32).to_bits())?;
            }
        }
        let (base, base_size) = pixels(&mut bytes, binding.base_color.as_ref(), cancel, resources.filtering(), compact_legacy, &mut shared)?;
        let (normal, normal_size) = pixels(&mut bytes, binding.normal.as_ref(), cancel, resources.filtering(), compact_legacy, &mut shared)?;
        let (roughness, roughness_size) = pixels(&mut bytes, binding.roughness.as_ref(), cancel, resources.filtering(), compact_legacy, &mut shared)?;
        let (metallic, metallic_size) = pixels(&mut bytes, binding.metallic.as_ref(), cancel, resources.filtering(), compact_legacy, &mut shared)?;
        let roles = if metallic != 0 {
            4
        } else if roughness != 0 {
            3
        } else if normal != 0 {
            2
        } else {
            1
        };
        let flags = u32::from(binding.flip_v) | (u32::from(binding.base_color_mode == BaseColorMode::Replace) << 1);
        for (offset, value) in [
            (3, base),
            (7, base_size[0]),
            (11, base_size[1]),
            (12, normal),
            (13, normal_size[0]),
            (14, normal_size[1]),
            (15, (binding.normal_strength as f32).to_bits()),
            (16, roughness),
            (17, roughness_size[0]),
            (18, roughness_size[1]),
            (19, flags),
            (20, metallic),
            (21, metallic_size[0]),
            (22, metallic_size[1]),
            (23, roles),
        ] {
            write_word(&mut bytes, record + offset, value)?;
        }
    }
    cancel.check()?;
    if bytes.len() != capacity {
        return Err(JobError::new(ErrorCode::Internal, "GPU texture packing disagrees with its admitted size"));
    }
    Ok(bytes)
}

/// Exact packed storage admission for the admitted dimensions and filtering policy.
/// Count each content/role/policy once, including only level zero for legacy maps.
pub(crate) fn packed_bytes(resources: &RuntimeTextures, body_count: usize) -> u64 {
    packed_bytes_with_legacy_layout(resources, body_count, false)
}

pub(crate) fn packed_bytes_with_legacy_layout(resources: &RuntimeTextures, body_count: usize, compact_legacy: bool) -> u64 {
    atlas_plan(resources, body_count, compact_legacy).packed_bytes()
}

/// Logical byte counts, not RSS or VRAM. Packing owns only one decoded image
/// (and, for the float/quality lanes, its mip chain) at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AtlasPlan {
    pub records_bytes: u64,
    pub byte_texels: u64,
    pub float_or_mip_texels: u64,
    pub max_rgba8_bytes: u64,
    pub max_prepared_map_bytes: u64,
}

impl AtlasPlan {
    pub(crate) fn packed_bytes(self) -> u64 {
        self.records_bytes + self.byte_texels + self.float_or_mip_texels
    }

    /// Retained source/control memory, one bounded codec and one active
    /// prepared image, plus host Vec, mapped upload and device allocation.
    /// The sum intentionally overcharges non-overlapping phases. Driver,
    /// codec/allocator bookkeeping and transient metadata keep the old slack.
    pub(crate) fn compact_working_bytes(self, resources: &RuntimeTextures) -> Result<u64> {
        const SLACK: u64 = 10 << 20;
        Ok(resources.captured_bytes()?
            + TextureMap::CODEC_ALLOCATION_LIMIT
            + self.max_prepared_map_bytes.max(self.max_rgba8_bytes)
            + 3 * self.packed_bytes()
            + SLACK)
    }
}

pub(crate) fn atlas_plan(resources: &RuntimeTextures, body_count: usize, compact_legacy: bool) -> AtlasPlan {
    let bindings = resources.bindings().len() as u64;
    let quality = resources.filtering();
    let mut plan = AtlasPlan {
        records_bytes: 4 * ((5 + body_count as u64).next_multiple_of(4) + bindings * 24)
            + if compact_legacy { (COMPACT_DECODE_WORDS * 4) as u64 } else { 0 },
        ..AtlasPlan::default()
    };
    let mut seen = std::collections::BTreeSet::new();
    for binding in resources.bindings() {
        for map in [&binding.base_color, &binding.normal, &binding.roughness, &binding.metallic].into_iter().flatten() {
            if !seen.insert(map.identity()) {
                continue;
            }
            let [mut width, mut height] = map.dimensions().map(u64::from);
            let mut levels = 1;
            let rgba8 = width * height * 4;
            let compact_only = compact_legacy && !quality && !map.gpu_mip_filtering();
            if quality || compact_only {
                plan.byte_texels += rgba8;
            } else {
                plan.float_or_mip_texels += rgba8 * 4;
            }
            let mut prepared = rgba8 + if compact_only { 0 } else { rgba8 * 4 };
            if quality || map.gpu_mip_filtering() {
                while width > 1 || height > 1 {
                    width = (width / 2).max(1);
                    height = (height / 2).max(1);
                    plan.float_or_mip_texels += width * height * if quality { 8 } else { 16 };
                    prepared += width * height * 16;
                    levels += 1;
                }
            }
            plan.records_bytes += (4 + levels * 4) * 4;
            plan.max_rgba8_bytes = plan.max_rgba8_bytes.max(rgba8);
            plan.max_prepared_map_bytes = plan.max_prepared_map_bytes.max(prepared);
        }
    }
    plan
}

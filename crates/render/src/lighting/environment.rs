//! Captured runtime environment input and original exact-solid-angle importance tables.
//! The HDR decoder retains source primaries: admission below makes interpretation explicit.
use super::{HdrDecodeTask, HdrSource, HdrTaskPoll};
use crate::job::{CancelToken, ErrorCode, JobError, Result};
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    f64::consts::{PI, TAU},
    sync::{Arc, Mutex, OnceLock},
};

fn invalid(message: impl Into<String>) -> JobError {
    JobError::new(ErrorCode::InvalidRequest, message)
}
fn reserve<T>(count: usize) -> Result<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(count).map_err(|_| JobError::new(ErrorCode::AllocationFailed, "environment allocation failed"))?;
    Ok(v)
}

/// Original artistic gradient, not a calibrated atmosphere. No imported image assets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SkyGradient {
    pub zenith: [f32; 3],
    pub horizon: [f32; 3],
    pub ground: [f32; 3],
}
impl Default for SkyGradient {
    fn default() -> Self {
        Self { zenith: [0.16, 0.32, 0.7], horizon: [0.8, 0.9, 1.0], ground: [0.12, 0.1, 0.08] }
    }
}
impl SkyGradient {
    pub fn validate(self) -> Result<()> {
        if self.zenith.into_iter().chain(self.horizon).chain(self.ground).any(|v| !v.is_finite() || !(0.0..=1e6).contains(&v)) {
            return Err(invalid("sky radiance must be finite and within 0..1000000"));
        }
        Ok(())
    }
    pub(crate) fn evaluate(self, z: f64) -> [f32; 3] {
        let endpoint = if z >= 0.0 { self.zenith } else { self.ground };
        let blend = z.abs().sqrt() as f32;
        std::array::from_fn(|i| self.horizon[i] * (1.0 - blend) + endpoint[i] * blend)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct EnvironmentInfo {
    pub kind: &'static str,
    pub width: u32,
    pub height: u32,
    pub encoded_bytes: u64,
    pub source_sha256: String,
    pub color_policy: &'static str,
    pub rotation_rad: f64,
    pub intensity: f64,
    /// See [`EnvironmentSource::mirrored`].
    pub mirrored: bool,
}
#[derive(Clone)]
enum Source {
    Hdr(HdrSource),
    Sky(SkyGradient),
}
/// Immutable captured input. Preparation happens in the image worker, with cancellation.
#[derive(Clone)]
pub struct EnvironmentSource {
    source: Source,
    info: EnvironmentInfo,
    retained_bytes: u64,
    prepared: Arc<OnceLock<PreparedEnvironment>>,
}
impl std::fmt::Debug for EnvironmentSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvironmentSource").field("info", &self.info).finish()
    }
}
impl EnvironmentSource {
    pub fn hdr(bytes: Vec<u8>, rotation_rad: f64, intensity: f64, assume_linear_srgb: bool) -> Result<Self> {
        let source = HdrSource::new(bytes).map_err(|e| invalid(e.to_string()))?;
        Self::from_hdr(source, rotation_rad, intensity, assume_linear_srgb)
    }
    /// Reuse a document's immutable source without copying its encoded buffer. Admission
    /// still charges the full retained capacity, exactly as for a newly captured file.
    pub fn from_hdr(source: HdrSource, rotation_rad: f64, intensity: f64, assume_linear_srgb: bool) -> Result<Self> {
        let retained_bytes = source.retained_encoded_bytes();
        let primaries = [0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290];
        let color_policy = match source.info().primaries {
            Some(actual) if actual.iter().zip(primaries).all(|(a, b)| (a - b).abs() < 1e-5) => "declared_linear_srgb_d65",
            Some(_) => return Err(invalid("HDR primaries must be sRGB/D65; convert the source before rendering")),
            None if assume_linear_srgb => "explicit_assumed_linear_srgb_d65",
            None => {
                return Err(invalid("HDR primaries are unspecified: explicitly set assume_linear_srgb or supply a converted source with PRIMARIES"));
            }
        };
        let info = EnvironmentInfo {
            kind: "radiance_hdr",
            width: source.info().width,
            height: source.info().height,
            encoded_bytes: source.info().encoded_bytes,
            source_sha256: source.sha256_hex().to_owned(),
            color_policy,
            rotation_rad,
            intensity,
            mirrored: false,
        };
        let value = Self { source: Source::Hdr(source), info, retained_bytes, prepared: Arc::new(OnceLock::new()) };
        value.validate()?;
        Ok(value)
    }
    pub fn sky(sky: SkyGradient, rotation_rad: f64, intensity: f64) -> Result<Self> {
        sky.validate()?;
        let mut hash = Sha256::new();
        hash.update(b"solidcraft.original-gradient-sky/1");
        for v in sky.zenith.into_iter().chain(sky.horizon).chain(sky.ground) {
            hash.update(v.to_le_bytes());
        }
        let value = Self {
            source: Source::Sky(sky),
            retained_bytes: 0,
            prepared: Arc::new(OnceLock::new()),
            info: EnvironmentInfo {
                kind: "original_gradient_sky",
                width: 512,
                height: 256,
                encoded_bytes: 0,
                source_sha256: format!("{:x}", hash.finalize()),
                color_policy: "authored_linear_srgb_d65",
                rotation_rad,
                intensity,
                mirrored: false,
            },
        };
        value.validate()?;
        Ok(value)
    }
    /// How an HDR picture's columns go round. By default they go clockwise seen from above,
    /// from +X, as for someone standing inside the picture. `true` is the reading of earlier
    /// releases, towards +Y, which shows the picture left for right: saved setups keep it, and
    /// the built-in maps are authored for it. A sky has no columns and is not changed.
    pub fn mirrored(mut self, mirrored: bool) -> Self {
        if self.info.mirrored != mirrored && matches!(self.source, Source::Hdr(_)) {
            self.info.mirrored = mirrored;
            self.prepared = Arc::new(OnceLock::new());
        }
        self
    }
    pub fn info(&self) -> &EnvironmentInfo {
        &self.info
    }
    pub fn hdr_source(&self) -> Option<&HdrSource> {
        match &self.source {
            Source::Hdr(source) => Some(source),
            Source::Sky(_) => None,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if !self.info.rotation_rad.is_finite()
            || self.info.rotation_rad.abs() > 1e6
            || !self.info.intensity.is_finite()
            || !(0.0..=100.0).contains(&self.info.intensity)
        {
            return Err(invalid("environment rotation must be finite within +/-1000000 radians and intensity 0..100"));
        }
        Ok(())
    }
    /// Conservative additional peak: encoded bytes, decode/table/alias work, staging and GPU storage.
    pub fn admitted_bytes(&self) -> u64 {
        self.retained_bytes + u64::from(self.info.width) * u64::from(self.info.height) * 160 + 65536
    }
    pub fn prepare(&self, cancel: &CancelToken) -> Result<PreparedEnvironment> {
        self.validate()?;
        cancel.check()?;
        if let Some(cached) = self.prepared.get() {
            return Ok(cached.clone());
        }
        if let Some(cached) = cached_prepared_environment(&self.info) {
            let _ = self.prepared.set(cached.clone());
            return Ok(cached);
        }
        let pixels = match &self.source {
            Source::Hdr(source) => {
                let mut task = HdrDecodeTask::new(source.clone()).map_err(|e| invalid(e.to_string()))?.reversed_rows(!self.info.mirrored);
                let decoded = loop {
                    cancel.check()?;
                    match task.step(16384, || cancel.is_cancelled()).map_err(|e| {
                        if cancel.is_cancelled() {
                            JobError::new(ErrorCode::Cancelled, "environment preparation cancelled")
                        } else {
                            invalid(e.to_string())
                        }
                    })? {
                        HdrTaskPoll::Pending(_) => {}
                        HdrTaskPoll::Complete(decoded) => break decoded,
                    }
                };
                let mut out = reserve(decoded.pixels().len())?;
                out.extend_from_slice(decoded.pixels());
                out
            }
            Source::Sky(sky) => {
                let count = (self.info.width * self.info.height) as usize;
                let mut out = reserve(count)?;
                for y in 0..self.info.height {
                    cancel.check()?;
                    let z = (PI * (f64::from(y) + 0.5) / f64::from(self.info.height)).cos();
                    for _ in 0..self.info.width {
                        out.push(sky.evaluate(z));
                    }
                }
                out
            }
        };
        let prepared = PreparedEnvironment::new(self.info.width, self.info.height, pixels, cancel)?;
        let _ = self.prepared.set(prepared.clone());
        cache_prepared_environment(&self.info, &prepared);
        Ok(prepared)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EnvironmentTexel {
    pub rgb: [f32; 3],
    /// Density per steradian, not probability per texel.
    pub pdf: f32,
    pub threshold: f32,
    pub alias: u32,
}
#[derive(Clone)]
pub struct PreparedEnvironment {
    width: u32,
    height: u32,
    texels: Arc<Vec<EnvironmentTexel>>,
    preserves_positive_support: bool,
    luminance_integral: f64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum BuildStage {
    Masses,
    Black,
    Entries,
    Alias,
    Ready,
}

/// One bounded alias-table operation per step; source pixels remain owned by the caller.
/// CPU jobs charge these steps to the same ledger as decoding and transport.
pub(crate) struct EnvironmentBuilder {
    width: u32,
    height: u32,
    count: usize,
    cursor: usize,
    total: f64,
    preserves_positive_support: bool,
    luminance_integral: f64,
    stage: BuildStage,
    masses: Vec<f64>,
    small: Vec<usize>,
    large: Vec<usize>,
    texels: Vec<EnvironmentTexel>,
}
impl EnvironmentBuilder {
    fn count(width: u32, height: u32) -> Result<usize> {
        if width == 0
            || height == 0
            || width > super::MAX_HDR_WIDTH
            || height > super::MAX_HDR_HEIGHT
            || height.checked_mul(2) != Some(width)
            || u64::from(width) * u64::from(height) > super::MAX_HDR_PIXELS
        {
            return Err(invalid("environment table requires bounded 2:1 dimensions"));
        }
        usize::try_from(u64::from(width) * u64::from(height)).map_err(|_| invalid("environment table size overflow"))
    }
    pub(crate) fn admitted_bytes(width: u32, height: u32) -> Result<u64> {
        let count = Self::count(width, height)? as u64;
        count
            .checked_mul((std::mem::size_of::<EnvironmentTexel>() + std::mem::size_of::<f64>() + 2 * std::mem::size_of::<usize>()) as u64)
            .ok_or_else(|| invalid("environment table admission overflow"))
    }
    pub(crate) fn new(width: u32, height: u32) -> Result<Self> {
        let count = Self::count(width, height)?;
        let masses = reserve(count)?;
        let small = reserve(count)?;
        let large = reserve(count)?;
        let texels = reserve(count)?;
        if [masses.capacity(), small.capacity(), large.capacity(), texels.capacity()].into_iter().any(|capacity| capacity != count) {
            return Err(JobError::new(ErrorCode::LimitExceeded, "environment table capacity exceeds admission"));
        }
        Ok(Self {
            width,
            height,
            count,
            cursor: 0,
            total: 0.0,
            preserves_positive_support: true,
            luminance_integral: 0.0,
            stage: BuildStage::Masses,
            masses,
            small,
            large,
            texels,
        })
    }
    pub(crate) fn ready(&self) -> bool {
        self.stage == BuildStage::Ready
    }
    pub(crate) fn step(&mut self, pixels: &[[f32; 3]]) -> Result<()> {
        if pixels.len() != self.count {
            return Err(invalid("invalid environment storage"));
        }
        match self.stage {
            BuildStage::Masses => {
                let rgb = pixels.get(self.cursor).ok_or_else(|| invalid("environment mass index"))?;
                if rgb.iter().any(|v| !v.is_finite() || !(0.0..=1e8).contains(v)) {
                    return Err(invalid("invalid environment radiance"));
                }
                let mass = texel_luminance_mass(self.width, self.height, self.cursor, *rgb);
                self.total += mass;
                self.masses.push(mass);
                self.cursor += 1;
                if self.cursor == self.count {
                    self.cursor = 0;
                    self.luminance_integral = self.total;
                    self.stage = if self.total == 0.0 {
                        self.total = 4.0 * PI;
                        BuildStage::Black
                    } else {
                        BuildStage::Entries
                    };
                }
            }
            BuildStage::Black => {
                *self.masses.get_mut(self.cursor).ok_or_else(|| invalid("environment black mass index"))? =
                    row_solid_angle(self.width, self.height, self.cursor / self.width as usize);
                self.cursor += 1;
                if self.cursor == self.count {
                    self.cursor = 0;
                    self.stage = BuildStage::Entries;
                }
            }
            BuildStage::Entries => {
                let mass = self.masses.get_mut(self.cursor).ok_or_else(|| invalid("environment entry mass index"))?;
                let probability = *mass / self.total;
                let rgb = *pixels.get(self.cursor).ok_or_else(|| invalid("environment entry pixel index"))?;
                let pdf = (probability / row_solid_angle(self.width, self.height, self.cursor / self.width as usize)) as f32;
                // Subnormal packed probabilities lose relative precision. Keep
                // GPU table bytes unchanged and let the CPU use its full-support
                // legacy proposal for such extreme dynamic ranges.
                if !pdf.is_normal() && rgb.into_iter().any(|value| value > 0.0) {
                    self.preserves_positive_support = false;
                }
                self.texels.push(EnvironmentTexel { rgb, pdf, threshold: 1.0, alias: self.cursor as u32 });
                *mass = probability * self.count as f64;
                if *mass < 1.0 {
                    self.small.push(self.cursor);
                } else {
                    self.large.push(self.cursor);
                }
                self.cursor += 1;
                if self.cursor == self.count {
                    self.stage = BuildStage::Alias;
                }
            }
            BuildStage::Alias => {
                if self.small.is_empty() || self.large.is_empty() {
                    self.stage = BuildStage::Ready;
                    return Ok(());
                }
                let low = self.small.pop().ok_or_else(|| invalid("invalid alias table"))?;
                let high = self.large.pop().ok_or_else(|| invalid("invalid alias table"))?;
                let value = *self.masses.get(low).ok_or_else(|| invalid("invalid alias mass"))?;
                let entry = self.texels.get_mut(low).ok_or_else(|| invalid("invalid alias index"))?;
                entry.threshold = value as f32;
                if value > 0.0 && !entry.threshold.is_normal() {
                    self.preserves_positive_support = false;
                }
                entry.alias = high as u32;
                let remaining = self.masses.get_mut(high).ok_or_else(|| invalid("invalid alias mass"))?;
                *remaining = (*remaining + value - 1.0).max(0.0);
                if *remaining < 1.0 {
                    self.small.push(high);
                } else {
                    self.large.push(high);
                }
            }
            BuildStage::Ready => {}
        }
        Ok(())
    }
    pub(crate) fn finish(self) -> Result<PreparedEnvironment> {
        if !self.ready() {
            return Err(invalid("environment table is incomplete"));
        }
        Ok(PreparedEnvironment {
            width: self.width,
            height: self.height,
            texels: Arc::new(self.texels),
            preserves_positive_support: self.preserves_positive_support,
            luminance_integral: self.luminance_integral,
        })
    }
}
impl PreparedEnvironment {
    fn new(width: u32, height: u32, pixels: Vec<[f32; 3]>, cancel: &CancelToken) -> Result<Self> {
        cancel.check()?;
        let mut builder = EnvironmentBuilder::new(width, height)?;
        while !builder.ready() {
            cancel.check()?;
            for _ in 0..1024 {
                if builder.ready() {
                    break;
                }
                builder.step(&pixels)?;
            }
        }
        cancel.check()?;
        builder.finish()
    }
    #[cfg(any(feature = "raytrace-cpu", test))]
    pub(crate) fn preserves_positive_support(&self) -> bool {
        self.preserves_positive_support
    }
    /// Physical source integral, before intensity; black stays zero even when
    /// the sampling table uses its uniform fallback.
    pub fn luminance_integral(&self) -> f64 {
        self.luminance_integral
    }
    pub fn dimensions(&self) -> [u32; 2] {
        [self.width, self.height]
    }
    pub fn texels(&self) -> &[EnvironmentTexel] {
        &self.texels
    }
    /// CPU oracle of the same original piecewise-constant sphere mapping as WGSL.
    pub fn sample(&self, choice: f64, coin: f64, azimuth: f64, vertical: f64) -> Result<(Vec3, [f32; 3], f32)> {
        if [choice, coin, azimuth, vertical].into_iter().any(|v| !v.is_finite() || !(0.0..1.0).contains(&v)) {
            return Err(invalid("environment samples must be in [0,1)"));
        }
        let scaled = choice * self.texels.len() as f64;
        let index = scaled.floor() as usize;
        let entry = self.texels.get(index).ok_or_else(|| invalid("environment sample index"))?;
        let index = if coin < f64::from(entry.threshold) { index } else { entry.alias as usize };
        let selected = self.texels.get(index).ok_or_else(|| invalid("environment alias index"))?;
        let row = index / self.width as usize;
        let column = index % self.width as usize;
        let top = (PI * row as f64 / f64::from(self.height)).cos();
        let bottom = (PI * (row + 1) as f64 / f64::from(self.height)).cos();
        let z = top + (bottom - top) * vertical;
        let phi = TAU * (column as f64 + azimuth) / f64::from(self.width);
        let radius = (1.0 - z * z).max(0.0).sqrt();
        Ok((Vec3::new(radius * phi.cos(), radius * phi.sin(), z), selected.rgb, selected.pdf))
    }
    /// Two independent variates cover alias selection and the selected texel.
    /// The branch-conditional coin residual is uniform, including alias targets.
    pub(crate) fn sample_pair(&self, [choice, azimuth]: [f64; 2]) -> Result<(Vec3, [f32; 3], f32)> {
        if [choice, azimuth].into_iter().any(|v| !v.is_finite() || !(0.0..1.0).contains(&v)) {
            return Err(invalid("environment samples must be in [0,1)"));
        }
        if !self.preserves_positive_support {
            let z = 1.0 - 2.0 * choice;
            let radius = ((1.0 - z) * (1.0 + z)).max(0.0).sqrt();
            let phi = TAU * azimuth;
            let direction = Vec3::new(radius * phi.cos(), radius * phi.sin(), z);
            return Ok((direction, self.evaluate(direction)?.0, (1.0 / (4.0 * PI)) as f32));
        }
        let scaled = choice * self.texels.len() as f64;
        let column = scaled.floor() as usize;
        let coin = scaled - column as f64;
        let entry = self.texels.get(column).ok_or_else(|| invalid("environment sample index"))?;
        let threshold = f64::from(entry.threshold);
        let vertical = if coin < threshold { coin / threshold } else { (coin - threshold) / (1.0 - threshold) };
        let index = if coin < threshold { column } else { entry.alias as usize };
        let selected = self.texels.get(index).ok_or_else(|| invalid("environment alias index"))?;
        let row = index / self.width as usize;
        let column = index % self.width as usize;
        let top = (PI * row as f64 / f64::from(self.height)).cos();
        let bottom = (PI * (row + 1) as f64 / f64::from(self.height)).cos();
        // Keep finite-precision boundary samples inside their selected cell.
        // The margin covers normalization and the rotation/inverse-rotation
        // round trip, which otherwise can send a polar sample to a zero-PDF cell.
        let margin = 8.0 * f64::EPSILON;
        let z = (top + (bottom - top) * vertical).clamp(bottom + margin, top - margin);
        let left = TAU * column as f64 / f64::from(self.width);
        let right = TAU * (column + 1) as f64 / f64::from(self.width);
        let phi = (TAU * (column as f64 + azimuth) / f64::from(self.width)).clamp(left + margin * TAU, right - margin * TAU);
        let radius = ((1.0 - z) * (1.0 + z)).max(0.0).sqrt();
        Ok((Vec3::new(radius * phi.cos(), radius * phi.sin(), z), selected.rgb, selected.pdf))
    }
    pub(crate) fn pdf_at_uv(&self, [u, v]: [f64; 2]) -> Result<f32> {
        if [u, v].into_iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(&value)) {
            return Err(invalid("invalid environment coordinates"));
        }
        if !self.preserves_positive_support {
            return Ok((1.0 / (4.0 * PI)) as f32);
        }
        let column = ((u * f64::from(self.width)) as usize).min(self.width as usize - 1);
        let row = ((v * f64::from(self.height)) as usize).min(self.height as usize - 1);
        self.texels.get(row * self.width as usize + column).map(|texel| texel.pdf).ok_or_else(|| invalid("environment PDF index"))
    }
    pub fn evaluate(&self, direction: Vec3) -> Result<([f32; 3], f32)> {
        let d = solidcraft_viewport::surface::unit_direction(direction).map_err(|_| invalid("invalid environment direction"))?;
        let column = ((d.y.atan2(d.x).rem_euclid(TAU) / TAU * f64::from(self.width)) as usize).min(self.width as usize - 1);
        let row = ((d.z.clamp(-1.0, 1.0).acos() / PI * f64::from(self.height)) as usize).min(self.height as usize - 1);
        let texel = self.texels.get(row * self.width as usize + column).ok_or_else(|| invalid("environment lookup index"))?;
        Ok((texel.rgb, texel.pdf))
    }
}
pub(crate) fn texel_luminance_mass(width: u32, height: u32, index: usize, rgb: [f32; 3]) -> f64 {
    (0.2126 * f64::from(rgb[0]) + 0.7152 * f64::from(rgb[1]) + 0.0722 * f64::from(rgb[2])) * row_solid_angle(width, height, index / width as usize)
}
fn row_solid_angle(width: u32, height: u32, row: usize) -> f64 {
    // Stable difference of cosines at polar rows.
    let half = PI / (2.0 * f64::from(height));
    (TAU / f64::from(width)) * 2.0 * (PI * (row as f64 + 0.5) / f64::from(height)).sin() * half.sin()
}

/// Shared captured source, cheap to clone into queued jobs.
pub type EnvironmentResource = Arc<EnvironmentSource>;

const MAX_PREPARED_ENV_ENTRIES: usize = 4;
const MAX_PREPARED_ENV_BYTES: usize = 128 * 1024 * 1024;
const MAX_CACHED_ENV_ENTRY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
struct PreparedEnvKey {
    kind: &'static str,
    width: u32,
    height: u32,
    source_sha256: String,
    mirrored: bool,
}

impl PreparedEnvKey {
    fn from_info(info: &EnvironmentInfo) -> Self {
        Self { kind: info.kind, width: info.width, height: info.height, source_sha256: info.source_sha256.clone(), mirrored: info.mirrored }
    }
}

struct PreparedEnvEntry {
    key: PreparedEnvKey,
    bytes: usize,
    prepared: PreparedEnvironment,
}

#[derive(Default)]
struct PreparedEnvCache {
    entries: VecDeque<PreparedEnvEntry>,
    total_bytes: usize,
}

impl PreparedEnvCache {
    fn get(&mut self, key: &PreparedEnvKey) -> Option<PreparedEnvironment> {
        let index = self.entries.iter().position(|entry| &entry.key == key)?;
        let entry = self.entries.remove(index)?;
        let prepared = entry.prepared.clone();
        self.entries.push_back(entry);
        Some(prepared)
    }

    fn insert(&mut self, key: PreparedEnvKey, bytes: usize, prepared: PreparedEnvironment) {
        if bytes > MAX_CACHED_ENV_ENTRY_BYTES {
            return;
        }
        if let Some(existing) = self.entries.iter().position(|entry| entry.key == key)
            && let Some(removed) = self.entries.remove(existing)
        {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        }
        while self.entries.len() >= MAX_PREPARED_ENV_ENTRIES || self.total_bytes.saturating_add(bytes) > MAX_PREPARED_ENV_BYTES {
            let Some(evicted) = self.entries.pop_front() else {
                break;
            };
            self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.entries.push_back(PreparedEnvEntry { key, bytes, prepared });
    }
}

fn prepared_env_cache() -> &'static Mutex<PreparedEnvCache> {
    static CACHE: OnceLock<Mutex<PreparedEnvCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(PreparedEnvCache::default()))
}

fn cached_prepared_environment(info: &EnvironmentInfo) -> Option<PreparedEnvironment> {
    let key = PreparedEnvKey::from_info(info);
    let Ok(mut cache) = prepared_env_cache().lock() else {
        return None;
    };
    cache.get(&key)
}

fn cache_prepared_environment(info: &EnvironmentInfo, prepared: &PreparedEnvironment) {
    let bytes = prepared.texels.len().saturating_mul(std::mem::size_of::<EnvironmentTexel>());
    let key = PreparedEnvKey::from_info(info);
    if let Ok(mut cache) = prepared_env_cache().lock() {
        cache.insert(key, bytes, prepared.clone());
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod cache_tests {
    use super::*;

    fn sample_hdr(pixel: [u8; 4]) -> Vec<u8> {
        let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 2 +X 4\n".to_vec();
        for _ in 0..8 {
            bytes.extend_from_slice(&pixel);
        }
        bytes
    }

    #[test]
    fn prepared_environment_hits_cache_for_same_content_and_invalidates_on_change() {
        let bytes_a = sample_hdr([128, 64, 32, 130]);
        let src_a1 = EnvironmentSource::hdr(bytes_a.clone(), 0.1, 1.0, true).unwrap();
        let src_a2 = EnvironmentSource::hdr(bytes_a, 1.4, 2.5, true).unwrap();
        assert_eq!(src_a1.info().source_sha256, src_a2.info().source_sha256);

        let prep_a1 = src_a1.prepare(&CancelToken::default()).unwrap();
        let prep_a2 = src_a2.prepare(&CancelToken::default()).unwrap();
        assert!(std::ptr::eq(prep_a1.texels().as_ptr(), prep_a2.texels().as_ptr()));

        let cancelled = CancelToken::default();
        cancelled.cancel();
        assert_eq!(src_a1.prepare(&cancelled).err().map(|err| err.code), Some(ErrorCode::Cancelled));

        let bytes_b = sample_hdr([64, 128, 32, 130]);
        let src_b = EnvironmentSource::hdr(bytes_b, 0.1, 1.0, true).unwrap();
        let prep_b = src_b.prepare(&CancelToken::default()).unwrap();
        assert!(!std::ptr::eq(prep_a1.texels().as_ptr(), prep_b.texels().as_ptr()));

        let sky_a = EnvironmentSource::sky(SkyGradient::default(), 0.0, 1.0).unwrap();
        let sky_a_rot = EnvironmentSource::sky(SkyGradient::default(), 0.9, 3.0).unwrap();
        let sky_b = EnvironmentSource::sky(SkyGradient { zenith: [0.3, 0.4, 0.8], ..Default::default() }, 0.0, 1.0).unwrap();
        let prep_sky_a1 = sky_a.prepare(&CancelToken::default()).unwrap();
        let prep_sky_a2 = sky_a_rot.prepare(&CancelToken::default()).unwrap();
        let prep_sky_b = sky_b.prepare(&CancelToken::default()).unwrap();
        assert!(std::ptr::eq(prep_sky_a1.texels().as_ptr(), prep_sky_a2.texels().as_ptr()));
        assert!(!std::ptr::eq(prep_sky_a1.texels().as_ptr(), prep_sky_b.texels().as_ptr()));
    }

    #[test]
    fn prepared_env_cache_enforces_entry_and_byte_bounds() {
        let mut cache = PreparedEnvCache::default();
        let dummy = PreparedEnvironment::new(4, 2, vec![[1.0; 3]; 8], &CancelToken::default()).unwrap();
        for idx in 0..8u32 {
            let key = PreparedEnvKey { kind: "radiance_hdr", width: 4, height: 2, source_sha256: format!("{idx:064x}"), mirrored: false };
            cache.insert(key, 1024, dummy.clone());
        }
        assert_eq!(cache.entries.len(), MAX_PREPARED_ENV_ENTRIES);
        assert_eq!(cache.total_bytes, MAX_PREPARED_ENV_ENTRIES * 1024);

        let oversized_key = PreparedEnvKey { kind: "radiance_hdr", width: 4, height: 2, source_sha256: "f".repeat(64), mirrored: false };
        cache.insert(oversized_key.clone(), MAX_CACHED_ENV_ENTRY_BYTES + 1, dummy);
        assert!(cache.get(&oversized_key).is_none());
    }
}

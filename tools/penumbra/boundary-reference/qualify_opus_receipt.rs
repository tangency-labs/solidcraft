//! Producer-side contract for the private native Opus 8K qualification runner.
//! This reference does not dispatch GPU work or attach to the live Run; its
//! events must come from the trusted submission, wait and readback hooks.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const FRAME: [u32; 2] = [7680, 4320];
const TILE: [u32; 2] = [256, 128];
const SAMPLES: u32 = 64;
pub(crate) const SAMPLE_OFFSET: usize = 124;
// Camera dimensions at vec4 7, then optical_meta and 50 * nine vec4.
pub(crate) const TILE_DIMS_OFFSET: usize = 112;
pub(crate) const FILM_WINDOW_OFFSET: usize = (9 + 50 * 9) * 16;
pub(crate) const CAMERA_BYTES: usize = FILM_WINDOW_OFFSET + (1 + 40 + 1) * 16;
type Fallible<T> = Result<T, &'static str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub origin: [u32; 2],
    pub shape: [u32; 2],
}
impl Tile {
    pub fn from_origin(origin: [u32; 2]) -> Fallible<Self> {
        if (0..2).any(|k| origin[k] >= FRAME[k] || origin[k] % TILE[k] != 0) {
            return Err("invalid native tile origin");
        }
        let shape = std::array::from_fn(|k| TILE[k].min(FRAME[k] - origin[k]));
        Ok(Self { origin, shape })
    }
    fn pixels(self) -> u32 {
        self.shape[0] * self.shape[1]
    }
}

/// A private capture whose fields describe bound native data, not UI input.
/// Call after generating the ABI bytes and selecting the actual adapter.
pub struct CapturedJob<'a> {
    pub build_sha256: [u8; 32],
    pub scene_sha256: [u8; 32],
    pub adapter_name: &'a str,
    pub vulkan: bool,
    pub hardware: bool,
    pub camera_at_reset: &'a [u8],
    pub native_seed: u32,
    pub requested_samples: u32,
    pub supersampling: u32,
    pub adaptive: bool,
    /// Distinguish stale callbacks from previous tiles or resumed jobs.
    pub tile_epoch: u64,
    pub tile: Tile,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for b in bytes {
        write!(out, "{b:02x}").expect("writing to String cannot fail");
    }
    out
}

fn read_u32(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        data[offset..offset + 4]
            .try_into()
            .expect("checked camera ABI"),
    )
}

/// Captured native bytes across different tile origins, including clipped edge
/// tiles, must hash to the same full frame contract. The original origin and
/// clipped dimensions are validated before their normalization. No view,
/// seed, optical, lighting, aging, or extra bytes are silently masked.
fn canonical_camera(c: &CapturedJob<'_>) -> Fallible<[u8; 32]> {
    let a = c.camera_at_reset;
    if a.len() != CAMERA_BYTES || Tile::from_origin(c.tile.origin)? != c.tile {
        return Err("unexpected native camera ABI or tile shape");
    }
    let seed = read_u32(a, TILE_DIMS_OFFSET + 8);
    if seed != c.native_seed
        || read_u32(a, SAMPLE_OFFSET) != 0
        || (0..2).any(|k| {
            read_u32(a, TILE_DIMS_OFFSET + k * 4) != c.tile.shape[k]
                || read_u32(a, FILM_WINDOW_OFFSET + k * 4) != FRAME[k]
                || read_u32(a, FILM_WINDOW_OFFSET + 8 + k * 4) != c.tile.origin[k]
        })
    {
        return Err("wrong native camera alignment");
    }
    let mut canonical = a.to_vec();
    for (k, v) in FRAME.into_iter().enumerate() {
        canonical[TILE_DIMS_OFFSET + 4 * k..TILE_DIMS_OFFSET + 4 * k + 4]
            .copy_from_slice(&v.to_le_bytes());
    }
    canonical[FILM_WINDOW_OFFSET + 8..FILM_WINDOW_OFFSET + 16].fill(0);
    Ok(Sha256::digest(&canonical).into())
}

/// Only create from actual pass success, after queue wait and health checks.
#[derive(Clone, Copy)]
pub struct CompletedPass {
    pub epoch: u64,
    pub tile: Tile,
    /// The word uploaded to Camera.dims.w for this completed dispatch.
    pub uploaded_ordinal: u32,
    pub run_sample_after_wait: u32,
    pub submitted_pixels: u32,
}

/// Counters from the same epoch. Absence, unreadable counters, or any flag
/// refuses a receipt. Do not initialize a host placeholder to zero in lieu
/// of observing native diagnostics.
#[derive(Clone, Copy)]
pub struct NativeDiagnostics {
    pub observed_samples: u32,
    pub optical: u32,
    pub nonfinite: u32,
    pub sample: u32,
    pub alpha: u32,
    pub overflow: u32,
    pub out_of_bounds: u32,
}

pub struct NativeReadback<'a> {
    pub epoch: u64,
    pub tile: Tile,
    pub completed_samples: u32,
    pub pixels: &'a [[f32; 4]],
    pub diagnostics: Option<NativeDiagnostics>,
}

/// Raw mapped film read directly from the native staging buffer, before
/// the normal snapshot divides by the completed uniform sample count.
pub struct MappedNativeReadback<'a> {
    pub epoch: u64,
    pub tile: Tile,
    pub completed_samples: u32,
    pub accumulator: &'a [u8],
    pub diagnostics: Option<NativeDiagnostics>,
}

pub struct Evidence {
    // Owned, detached copies of the validated native readback and matching
    // JSON; write both into a protected private receipt directory.
    pub linear_bytes: Vec<u8>,
    pub receipt: Value,
}

pub struct Producer {
    epoch: u64,
    tile: Tile,
    complete: u32,
    failed: bool,
    job: Value,
    manifest_sha256: [u8; 32],
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

impl Producer {
    pub fn start(c: CapturedJob<'_>, manifest_sha256: [u8; 32]) -> Fallible<Self> {
        let adapter_ascii = c
            .adapter_name
            .bytes()
            .all(|b| b.is_ascii_graphic() || b == b' ');
        let device = c.adapter_name.to_ascii_lowercase();
        if !c.hardware
            || !c.vulkan
            || !c.adapter_name.contains("RX 9070 XT")
            || !adapter_ascii
            || c.adapter_name.len() > 160
            || device.contains("llvmpipe")
            || device.contains("software")
            || c.requested_samples != SAMPLES
            || c.supersampling != 1
            || c.adaptive
            || c.tile_epoch == 0
        {
            return Err("wrong native qualification profile or adapter");
        }
        let camera = canonical_camera(&c)?;
        let job = json!({
            "build_sha256":hex(&c.build_sha256),
            "scene_sha256":hex(&c.scene_sha256),
            "camera_lattice_sha256":hex(&camera),
            "seed":c.native_seed,
            "device":format!("{} Vulkan",c.adapter_name),
            "frame":FRAME,
            "tile":TILE,
            "samples":SAMPLES,
            "scale":1,
            "sampling":"uniform",
        });
        Ok(Self {
            epoch: c.tile_epoch,
            tile: c.tile,
            complete: 0,
            failed: false,
            job,
            manifest_sha256,
        })
    }

    pub fn job(&self) -> &Value {
        &self.job
    }

    /// Call on error, cancellation, lost device, reset or failed wait. The
    /// producer cannot subsequently succeed; resume must use a new epoch.
    pub fn failed(&mut self) {
        self.failed = true;
    }

    pub fn completed(&mut self, pass: CompletedPass) -> Fallible<()> {
        if self.failed
            || pass.epoch != self.epoch
            || pass.tile != self.tile
            || self.complete >= SAMPLES
            || pass.uploaded_ordinal != self.complete
            || pass.run_sample_after_wait != self.complete + 1
            || pass.submitted_pixels != self.tile.pixels()
        {
            self.failed();
            return Err("missing, stale, selective, duplicated or invalid native pass");
        }
        self.complete += 1;
        Ok(())
    }

    /// Reproduce the native snapshot exactly from little-endian mapped film,
    /// refusing sticky diagnostic sentinels independently of the supplied
    /// counters. The current native accumulation stores -state.w in R on
    /// error and leaves that first failure sticky until a new tile reset.
    pub fn finish_mapped(
        self,
        mapped: MappedNativeReadback<'_>,
        linear_basename: &str,
    ) -> Fallible<Evidence> {
        if mapped.accumulator.len() != self.tile.pixels() as usize * 16
            || self.complete != SAMPLES
            || self.failed
            || mapped.completed_samples != self.complete
            || mapped.epoch != self.epoch
            || mapped.tile != self.tile
        {
            return Err("missing, stale or partial mapped native film");
        }
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(self.tile.pixels() as usize)
            .map_err(|_| "mapped readback allocation failed")?;
        for bytes in mapped.accumulator.chunks_exact(16) {
            let rgba = std::array::from_fn::<_, 4, _>(|i| {
                f32::from_le_bytes(
                    bytes[i * 4..(i + 1) * 4]
                        .try_into()
                        .expect("checked mapped RGBA stride"),
                )
            });
            if !rgba.iter().all(|v| v.is_finite() && *v >= 0.) {
                return Err("sticky diagnostic or invalid mapped native pixel");
            }
            pixels.push(rgba.map(|v| v / self.complete as f32));
        }
        self.finish(
            NativeReadback {
                epoch: mapped.epoch,
                tile: mapped.tile,
                completed_samples: mapped.completed_samples,
                pixels: &pixels,
                diagnostics: mapped.diagnostics,
            },
            linear_basename,
        )
    }

    /// Consumes the single-use producer. A readback cannot produce a receipt
    /// without proof of a consecutive full-size pass for every ordinal.
    pub fn finish(self, readback: NativeReadback<'_>, linear_basename: &str) -> Fallible<Evidence> {
        if self.failed
            || self.complete != SAMPLES
            || readback.epoch != self.epoch
            || readback.tile != self.tile
            || readback.completed_samples != self.complete
            || readback.pixels.len() != self.tile.pixels() as usize
            || !safe_name(linear_basename)
        {
            return Err("missing, stale or partial native readback");
        }
        let d = readback.diagnostics.ok_or("missing native diagnostics")?;
        if d.observed_samples != self.complete
            || [
                d.optical,
                d.nonfinite,
                d.sample,
                d.alpha,
                d.overflow,
                d.out_of_bounds,
            ]
            .into_iter()
            .any(|n| n != 0)
        {
            return Err("incomplete or failed native diagnostics");
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(readback.pixels.len() * 16)
            .map_err(|_| "readback allocation failed")?;
        for p in readback.pixels {
            if !p.iter().all(|v| v.is_finite() && *v >= 0.)
                || p[3] > 1.
                || (p[3] == 0. && p[..3].iter().any(|v| *v != 0.))
            {
                return Err("invalid native linear pixel");
            }
            bytes.extend(p.iter().flat_map(|x| x.to_le_bytes()));
        }
        let receipt = json!({
            "schema":"penumbra-opus-v-tile-v1",
            "manifest_sha256":hex(&self.manifest_sha256),
            "job":self.job,
            "origin":self.tile.origin,
            "shape":self.tile.shape,
            "phase":"Completed",
            "pixel_format":"linear-rgba32f-le",
            "pixel_sample_count":self.complete*self.tile.pixels(),
            "sample_ordinals":(0..self.complete).collect::<Vec<_>>(),
            "diagnostics":{"optical":d.optical,"nonfinite":d.nonfinite,"sample":d.sample,
                "alpha":d.alpha,"overflow":d.overflow,"out_of_bounds":d.out_of_bounds},
            "linear_buffer":linear_basename,
            "linear_sha256":hex(&Sha256::digest(&bytes)),
        });
        Ok(Evidence {
            linear_bytes: bytes,
            receipt,
        })
    }
}

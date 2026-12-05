//! Qualification-only bridge: native per-pixel audit bytes into the already
//! gated Opus 8K region producer. Artifact content is not its provenance.
//! Bundle binding fields must originate from the trusted native copy/map
//! interaction for film + audit + bounds, not from request/default JSON.
#[allow(dead_code)]
#[path = "qualify_opus_receipt.rs"]
pub mod receipt;
#[path = "tile_sample_audit.rs"]
mod tile_sample_audit;

use receipt::{Evidence, NativeDiagnostics, NativeReadback, Producer, Tile};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NativeCopyId {
    pub device_epoch: u64,
    pub build_capture: [u8; 32],
    pub scene_capture: [u8; 32],
    pub camera_lattice: [u8; 32],
    pub tile_epoch: u64,
    pub submission: u64,
    pub tile: Tile,
    pub completed_samples: u32,
}

pub struct QualifiedFilmCopy<'a> {
    pub copied: NativeCopyId,
    pub linear: &'a [[f32; 4]],
}

pub struct NativeAuditCopy<'a> {
    pub copied: NativeCopyId,
    /// The standalone vec4<f32> per-pixel diagnostic lane, never RGBA.
    pub audit_lanes: &'a [u8],
}

pub struct NativeBoundsCopy<'a> {
    pub copied: NativeCopyId,
    /// A separately observed native little-endian u32 out-of-bounds count.
    /// The existing tile_sample_audit lane does not observe this. No host
    /// code may create a zero-valued word as a compatibility placeholder.
    pub counter: &'a [u8],
}

/// Consume all three bound observations, or refuse. In particular a clean
/// audit without a scope-matched observed bounds count does not qualify.
pub fn issue_from_copies(
    producer: Producer,
    expected_copy: NativeCopyId,
    film: QualifiedFilmCopy<'_>,
    audit: Option<NativeAuditCopy<'_>>,
    bounds: Option<NativeBoundsCopy<'_>>,
    basename: &str,
) -> Result<Evidence, &'static str> {
    if expected_copy.completed_samples != 64
        || expected_copy.device_epoch == 0
        || expected_copy.tile_epoch == 0
        || expected_copy.submission == 0
        || expected_copy.build_capture == [0; 32]
        || expected_copy.scene_capture == [0; 32]
        || expected_copy.camera_lattice == [0; 32]
        || Tile::from_origin(expected_copy.tile.origin)? != expected_copy.tile
        || film.copied != expected_copy
    {
        return Err("unbound or stale native film copy");
    }
    let job = producer.job();
    if job["build_sha256"].as_str() != Some(&hex(expected_copy.build_capture))
        || job["scene_sha256"].as_str() != Some(&hex(expected_copy.scene_capture))
        || job["camera_lattice_sha256"].as_str() != Some(&hex(expected_copy.camera_lattice))
    {
        return Err("native producer differs from copy build, scene or camera");
    }
    let wants = (expected_copy.tile.shape[0] * expected_copy.tile.shape[1]) as usize;
    if film.linear.len() != wants {
        return Err("incomplete copied native film");
    }
    let audit = audit.ok_or("missing native per-pixel audit copy")?;
    let bounds = bounds.ok_or("missing observed native bounds copy")?;
    if audit.copied != film.copied || bounds.copied != film.copied {
        return Err("film, audit and bounds were not copied together");
    }
    let counts =
        tile_sample_audit::audit(audit.audit_lanes, wants, expected_copy.completed_samples)
            .ok_or("malformed native per-pixel audit lanes")?;
    if counts.pixels != wants || counts.unknown != 0 {
        return Err("unrecognized or incomplete native per-pixel audit flags");
    }
    let convert = |n: usize| u32::try_from(n).map_err(|_| "native audit count overflow");
    let bounds = u32::from_le_bytes(
        bounds
            .counter
            .try_into()
            .map_err(|_| "invalid native bounds counter length")?,
    );
    let diagnostics = NativeDiagnostics {
        observed_samples: expected_copy.completed_samples,
        optical: convert(counts.optical)?,
        nonfinite: convert(counts.nonfinite)?,
        sample: convert(counts.sample)?,
        alpha: convert(counts.alpha)?,
        overflow: convert(counts.overflow)?,
        out_of_bounds: bounds,
    };
    producer.finish(
        NativeReadback {
            epoch: expected_copy.tile_epoch,
            tile: expected_copy.tile,
            completed_samples: expected_copy.completed_samples,
            pixels: film.linear,
            diagnostics: Some(diagnostics),
        },
        basename,
    )
}

fn hex(digest: [u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for b in digest {
        write!(out, "{b:02x}").expect("String formatting is infallible");
    }
    out
}

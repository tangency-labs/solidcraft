//! Opt-in private bridge from the actual wavefront Run into the 8K region gate.
//! Not wired into the production image route. Never exports or denoises.
#[path = "../../../../tools/penumbra/boundary-reference/qualify_opus_receipt.rs"]
mod producer;

use super::Run;
use producer::{CapturedJob, CompletedPass, NativeReadback, Producer, Tile};
use solidcraft_render::job::CancelToken;

pub(super) use producer::{Evidence, NativeDiagnostics};

pub(super) struct BoundTile<'a> {
    /// Immutable executor/scene identity furnished by the owner of the
    /// prepared Run, not from an editable job request.
    pub build_sha256: [u8; 32],
    pub scene_sha256: [u8; 32],
    pub manifest_sha256: [u8; 32],
    pub camera: &'a [u8],
    pub seed: u32,
    pub origin: [u32; 2],
    pub epoch: u64,
    pub samples: u32,
    pub scale: u32,
    pub adaptive: bool,
    pub linear_basename: &'a str,
}

/// Counter receipt observed and retained by the private native diagnostic
/// lane. The current general Wavefront Run has no such typed counter API;
/// a missing observation must never be treated as zero.
pub(super) struct DiagnosticReceipt {
    pub epoch: u64,
    pub origin: [u32; 2],
    pub successful_passes: u32,
    pub counters: NativeDiagnostics,
}

trait RegionRun {
    type Err;
    fn sample(&self) -> u32;
    fn pixels(&self) -> u32;
    fn reset(&mut self, camera: &[u8], pixels: u32) -> Result<(), Self::Err>;
    fn pass_wait(&mut self) -> Result<(), Self::Err>;
    fn normalized_readback(&self, tile: Tile) -> Result<Vec<[f32; 4]>, Self::Err>;
}

impl RegionRun for Run {
    type Err = Box<dyn std::error::Error + Send + Sync>;
    fn sample(&self) -> u32 {
        self.sample
    }
    fn pixels(&self) -> u32 {
        self.pixels
    }
    fn reset(&mut self, camera: &[u8], pixels: u32) -> Result<(), Self::Err> {
        self.reset_tile(camera, pixels)
    }
    fn pass_wait(&mut self) -> Result<(), Self::Err> {
        self.pass()
    }
    fn normalized_readback(&self, tile: Tile) -> Result<Vec<[f32; 4]>, Self::Err> {
        self.snapshot_in_tile(tile.origin[0], tile.origin[1], tile.shape[0], 1)
    }
}

fn collect<R: RegionRun>(
    run: &mut R,
    capture: CapturedJob<'_>,
    manifest: [u8; 32],
    name: &str,
    keep_running: impl Fn() -> bool,
    get_diagnostics: impl FnOnce() -> Option<DiagnosticReceipt>,
) -> Result<Evidence, &'static str> {
    let (camera, tile, epoch, samples) = (
        capture.camera_at_reset,
        capture.tile,
        capture.tile_epoch,
        capture.requested_samples,
    );
    let mut producer = Producer::start(capture, manifest)?;
    let pixels = tile.shape[0] * tile.shape[1];
    if !keep_running() {
        return Err("native region cancelled before reset");
    }
    run.reset(camera, pixels)
        .map_err(|_| "native region reset failed")?;
    if run.sample() != 0 || run.pixels() != pixels {
        return Err("native region reset left a stale sample counter");
    }
    for _ in 0..samples {
        if !keep_running() {
            producer.failed();
            return Err("native region cancelled before completion");
        }
        let uploaded = run.sample();
        if run.pass_wait().is_err() {
            producer.failed();
            return Err("native region dispatch or queue wait failed");
        }
        producer.completed(CompletedPass {
            epoch,
            tile,
            uploaded_ordinal: uploaded,
            run_sample_after_wait: run.sample(),
            submitted_pixels: run.pixels(),
        })?;
    }
    if !keep_running() {
        return Err("native region cancelled before readback");
    }
    // Real snapshot_in_tile refuses its sticky shader failure sentinels. It
    // yields the complete normalized tile, before downstream merge or EXR.
    let pixels = run
        .normalized_readback(tile)
        .map_err(|_| "native region readback or diagnostic failed")?;
    if !keep_running() {
        return Err("native region cancelled after readback");
    }
    let diagnostics =
        get_diagnostics().ok_or("no observed native counters for completed region")?;
    if diagnostics.epoch != epoch
        || diagnostics.origin != tile.origin
        || diagnostics.successful_passes != run.sample()
    {
        return Err("native diagnostic receipt refers to another tile or pass generation");
    }
    producer.finish(
        NativeReadback {
            epoch,
            tile,
            completed_samples: run.sample(),
            pixels: &pixels,
            diagnostics: Some(diagnostics.counters),
        },
        name,
    )
}

#[allow(
    dead_code,
    reason = "private qualification adapter pending observed diagnostic lane"
)]
pub(super) fn qualify_native_region(
    run: &mut Run,
    tile: BoundTile<'_>,
    cancel: &CancelToken,
    get_diagnostics: impl FnOnce() -> Option<DiagnosticReceipt>,
) -> Result<Evidence, &'static str> {
    let info = &run.gpu.info;
    let name = info.name.clone();
    if tile.adaptive != run.adaptive.is_some() {
        return Err("runtime adaptive mode disagrees with qualification");
    }
    // AdapterInfo is from the actual WGPU device chosen by the private host.
    let hardware = info.device_type == wgpu::DeviceType::DiscreteGpu;
    let vulkan = info.backend == wgpu::Backend::Vulkan;
    collect(
        run,
        CapturedJob {
            build_sha256: tile.build_sha256,
            scene_sha256: tile.scene_sha256,
            adapter_name: &name,
            vulkan,
            hardware,
            camera_at_reset: tile.camera,
            native_seed: tile.seed,
            requested_samples: tile.samples,
            supersampling: tile.scale,
            adaptive: tile.adaptive,
            tile_epoch: tile.epoch,
            tile: Tile::from_origin(tile.origin)?,
        },
        tile.manifest_sha256,
        tile.linear_basename,
        || cancel.check().is_ok(),
        get_diagnostics,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct NativeDouble {
        sample: u32,
        pixels: u32,
        rejected_at: Option<u32>,
        double_at: Option<u32>,
        lost_readback: bool,
        did_readback: Cell<bool>,
    }
    impl RegionRun for NativeDouble {
        type Err = ();
        fn sample(&self) -> u32 {
            self.sample
        }
        fn pixels(&self) -> u32 {
            self.pixels
        }
        fn reset(&mut self, _: &[u8], pixels: u32) -> Result<(), ()> {
            self.sample = 0;
            self.pixels = pixels;
            Ok(())
        }
        fn pass_wait(&mut self) -> Result<(), ()> {
            if self.rejected_at == Some(self.sample) {
                return Err(());
            }
            self.sample += if self.double_at == Some(self.sample) {
                2
            } else {
                1
            };
            Ok(())
        }
        fn normalized_readback(&self, _: Tile) -> Result<Vec<[f32; 4]>, ()> {
            self.did_readback.set(true);
            if self.lost_readback {
                return Err(());
            }
            Ok(vec![[0.125, 0.25, 0.5, 1.0]; self.pixels as usize])
        }
    }

    fn fixture_camera() -> Vec<u8> {
        let mut bytes = vec![0; 8016];
        for (off, block) in [(112, [256u32, 96, 7, 0]), (7344, [7680, 4320, 256, 4224])] {
            for (i, u) in block.into_iter().enumerate() {
                bytes[off + i * 4..off + i * 4 + 4].copy_from_slice(&u.to_le_bytes());
            }
        }
        bytes
    }
    fn capture(camera: &[u8]) -> CapturedJob<'_> {
        CapturedJob {
            build_sha256: [1; 32],
            scene_sha256: [2; 32],
            adapter_name: "AMD Radeon RX 9070 XT (mock)",
            vulkan: true,
            hardware: true,
            camera_at_reset: camera,
            native_seed: 7,
            requested_samples: 64,
            supersampling: 1,
            adaptive: false,
            tile_epoch: 99,
            tile: Tile::from_origin([256, 4224]).unwrap(),
        }
    }
    fn receipt() -> DiagnosticReceipt {
        DiagnosticReceipt {
            epoch: 99,
            origin: [256, 4224],
            successful_passes: 64,
            counters: NativeDiagnostics {
                observed_samples: 64,
                optical: 0,
                nonfinite: 0,
                sample: 0,
                alpha: 0,
                overflow: 0,
                out_of_bounds: 0,
            },
        }
    }
    #[test]
    fn directly_drives_every_native_call_before_generating_receipt() {
        let mut r = NativeDouble::default();
        let o = collect(
            &mut r,
            capture(&fixture_camera()),
            [3; 32],
            "linear.f32",
            || true,
            || Some(receipt()),
        )
        .unwrap();
        assert_eq!(r.sample, 64);
        assert!(r.did_readback.get());
        assert_eq!(o.receipt["pixel_sample_count"], 64 * 256 * 96);
        assert_eq!(o.linear_bytes.len(), 256 * 96 * 16);
    }
    #[test]
    fn failed_wait_and_skipped_native_pass_never_read_back() {
        for mut r in [
            NativeDouble {
                rejected_at: Some(16),
                ..Default::default()
            },
            NativeDouble {
                double_at: Some(16),
                ..Default::default()
            },
        ] {
            assert!(
                collect(
                    &mut r,
                    capture(&fixture_camera()),
                    [3; 32],
                    "linear.f32",
                    || true,
                    || Some(receipt())
                )
                .is_err()
            );
            assert!(!r.did_readback.get());
        }
    }
    #[test]
    fn missing_stale_or_failed_diagnostics_and_readback_refuse() {
        assert!(
            collect(
                &mut NativeDouble::default(),
                capture(&fixture_camera()),
                [3; 32],
                "x",
                || true,
                || None
            )
            .is_err()
        );
        assert!(
            collect(
                &mut NativeDouble::default(),
                capture(&fixture_camera()),
                [3; 32],
                "x",
                || true,
                || Some(DiagnosticReceipt {
                    epoch: 98,
                    ..receipt()
                })
            )
            .is_err()
        );
        assert!(
            collect(
                &mut NativeDouble::default(),
                capture(&fixture_camera()),
                [3; 32],
                "x",
                || true,
                || {
                    let mut r = receipt();
                    r.counters.out_of_bounds = 1;
                    Some(r)
                }
            )
            .is_err()
        );
        assert!(
            collect(
                &mut NativeDouble {
                    lost_readback: true,
                    ..Default::default()
                },
                capture(&fixture_camera()),
                [3; 32],
                "x",
                || true,
                || Some(receipt())
            )
            .is_err()
        );
    }
    #[test]
    fn cancellation_cannot_emit_receipt_after_native_readback() {
        let called = Cell::new(0);
        let mut r = NativeDouble::default();
        assert!(matches!(
            collect(
                &mut r,
                capture(&fixture_camera()),
                [3; 32],
                "x",
                || {
                    let n = called.get();
                    called.set(n + 1);
                    n <= 65
                },
                || panic!("must not request diagnostics for a cancelled scan")
            ),
            Err("native region cancelled after readback")
        ));
        assert!(r.did_readback.get());
    }
}

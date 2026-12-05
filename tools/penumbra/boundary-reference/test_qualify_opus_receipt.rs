#[path = "qualify_opus_receipt.rs"]
mod producer;
use producer::*;
use serde_json::json;
use sha2::{Digest, Sha256};

// These values describe a fabricated frame/adapter event stream only. The
// bytes use the actual native camera ABI. Do not mix with real receipts.
fn uniform(tile: Tile, seed: u32) -> Vec<u8> {
    let mut b = vec![0; 8016];
    for (offset, block) in [
        (112, [tile.shape[0], tile.shape[1], seed, 0]),
        (7344, [7680, 4320, tile.origin[0], tile.origin[1]]),
    ] {
        for (i, u) in block.into_iter().enumerate() {
            b[offset + 4 * i..offset + 4 * i + 4].copy_from_slice(&u.to_le_bytes());
        }
    }
    b
}
fn c<'a>(tile: Tile, data: &'a [u8], epoch: u64) -> CapturedJob<'a> {
    CapturedJob {
        tile,
        tile_epoch: epoch,
        camera_at_reset: data,
        build_sha256: [1; 32],
        scene_sha256: [2; 32],
        adapter_name: "AMD Radeon RX 9070 XT (unit fixture)",
        vulkan: true,
        hardware: true,
        native_seed: 17,
        requested_samples: 64,
        supersampling: 1,
        adaptive: false,
    }
}
fn step(tile: Tile, n: u32) -> CompletedPass {
    CompletedPass {
        epoch: 3,
        tile,
        uploaded_ordinal: n,
        run_sample_after_wait: n + 1,
        submitted_pixels: tile.shape[0] * tile.shape[1],
    }
}
fn complete(p: &mut Producer, tile: Tile) {
    for i in 0..64 {
        p.completed(step(tile, i)).unwrap();
    }
}
fn da() -> NativeDiagnostics {
    NativeDiagnostics {
        observed_samples: 64,
        optical: 0,
        nonfinite: 0,
        sample: 0,
        alpha: 0,
        overflow: 0,
        out_of_bounds: 0,
    }
}
fn snap(tile: Tile, pixels: &[[f32; 4]]) -> NativeReadback<'_> {
    NativeReadback {
        epoch: 3,
        tile,
        completed_samples: 64,
        pixels,
        diagnostics: Some(da()),
    }
}

#[test]
fn same_camera_after_exact_edge_tile_and_refuses_changed_basis() {
    let a = Tile::from_origin([0, 0]).unwrap();
    let z = Tile::from_origin([7424, 4224]).unwrap();
    let pa = Producer::start(c(a, &uniform(a, 17), 3), [9; 32]).unwrap();
    let pz = Producer::start(c(z, &uniform(z, 17), 4), [9; 32]).unwrap();
    assert_eq!(pa.job(), pz.job());
    let mut modified = uniform(z, 17);
    modified[24] = 1;
    let q = Producer::start(c(z, &modified, 4), [9; 32]).unwrap();
    assert_ne!(pa.job(), q.job());
    modified[7356] = 1;
    assert!(Producer::start(c(z, &modified, 4), [9; 32]).is_err());
    assert!(Producer::start(c(z, &uniform(z, 18), 4), [9; 32]).is_err());
    assert!(Tile::from_origin([5, 0]).is_err());
}

#[test]
fn sticky_failure_for_lost_order_epoch_or_partial_dispatch() {
    let t = Tile::from_origin([0, 0]).unwrap();
    for bad in [
        CompletedPass {
            uploaded_ordinal: 1,
            ..step(t, 0)
        },
        CompletedPass {
            epoch: 4,
            ..step(t, 0)
        },
        CompletedPass {
            submitted_pixels: 1,
            ..step(t, 0)
        },
        CompletedPass {
            run_sample_after_wait: 2,
            ..step(t, 0)
        },
    ] {
        let mut p = Producer::start(c(t, &uniform(t, 17), 3), [9; 32]).unwrap();
        assert!(p.completed(bad).is_err());
        assert!(p.completed(step(t, 0)).is_err());
    }
    let mut p = Producer::start(c(t, &uniform(t, 17), 3), [9; 32]).unwrap();
    p.completed(step(t, 0)).unwrap();
    assert!(p.completed(step(t, 0)).is_err());
    let mut p = Producer::start(c(t, &uniform(t, 17), 3), [9; 32]).unwrap();
    p.failed();
    assert!(p.completed(step(t, 0)).is_err());
}

#[test]
fn nothing_without_full_readback_and_actual_diagnostics() {
    let t = Tile::from_origin([0, 4224]).unwrap();
    let mut px = vec![[0.125_f32, 0.25, 0.5, 1.]; t.shape[0] as usize * t.shape[1] as usize];
    let start = || Producer::start(c(t, &uniform(t, 17), 3), [9; 32]).unwrap();
    assert!(start().finish(snap(t, &px), "tile.bin").is_err());
    for d in [
        None,
        Some(NativeDiagnostics { optical: 1, ..da() }),
        Some(NativeDiagnostics {
            observed_samples: 63,
            ..da()
        }),
    ] {
        let mut p = start();
        complete(&mut p, t);
        assert!(
            p.finish(
                NativeReadback {
                    diagnostics: d,
                    ..snap(t, &px)
                },
                "tile.bin"
            )
            .is_err()
        );
    }
    let mut p = start();
    complete(&mut p, t);
    assert!(p.finish(snap(t, &px[..px.len() - 1]), "tile.bin").is_err());
    px[0][3] = 0.;
    let mut p = start();
    complete(&mut p, t);
    assert!(p.finish(snap(t, &px), "tile.bin").is_err());
    px[0][3] = 1.;
    let mut p = start();
    complete(&mut p, t);
    assert!(p.finish(snap(t, &px), "../tile.bin").is_err());
    let mut p = start();
    complete(&mut p, t);
    let output = p.finish(snap(t, &px), "tile.bin").unwrap();
    assert_eq!(&output.linear_bytes[..4], &0.125_f32.to_le_bytes());
    assert_eq!(
        output.receipt["sample_ordinals"].as_array().unwrap().len(),
        64
    );
    assert_eq!(
        output.receipt["pixel_sample_count"],
        64 * t.shape[0] * t.shape[1]
    );
}

#[test]
fn sticky_native_mapped_film_never_issues_receipt_even_with_clean_other_counters() {
    let t = Tile::from_origin([0, 4224]).unwrap();
    let mut raw = vec![0; t.shape[0] as usize * t.shape[1] as usize * 16];
    for pix in raw.chunks_exact_mut(16) {
        for (i, v) in [8_f32, 16., 32., 64.].into_iter().enumerate() {
            pix[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    let fresh = || {
        let mut p = Producer::start(c(t, &uniform(t, 17), 3), [9; 32]).unwrap();
        complete(&mut p, t);
        p
    };
    let mapped = |buf| MappedNativeReadback {
        epoch: 3,
        tile: t,
        completed_samples: 64,
        accumulator: buf,
        diagnostics: Some(da()),
    };
    let o = fresh().finish_mapped(mapped(&raw), "f32.bin").unwrap();
    assert_eq!(&o.linear_bytes[..4], &0.125_f32.to_le_bytes());
    let mut poisoned = raw.clone();
    poisoned[..4].copy_from_slice(&(-8_f32).to_le_bytes());
    assert!(matches!(
        fresh().finish_mapped(mapped(&poisoned), "f32.bin"),
        Err("sticky diagnostic or invalid mapped native pixel")
    ));
}

fn hash(v: &[u8]) -> String {
    Sha256::digest(v)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// End-to-end synthetic producer/consumer protocol test at the real lattice.
/// Uses nine synthetic full-sized CPU buffers, including three clipped
/// edge tiles. No original Opus V census, geometry, or GPU is touched.
#[test]
fn python_gate_reads_native_size_producer_receipts() {
    let root = std::env::temp_dir().join(format!(
        "penumbra-synthetic-producer-test-{}",
        std::process::id()
    ));
    std::fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let originals = [
        [0, 0],
        [256, 0],
        [512, 0],
        [0, 128],
        [256, 128],
        [512, 128],
        [0, 4224],
        [256, 4224],
        [512, 4224],
    ];
    let write = |name: &str, value: serde_json::Value| {
        let b = serde_json::to_vec(&value).unwrap();
        std::fs::write(root.join(name), &b).unwrap();
        b
    };
    let census = write(
        "census.json",
        json!({
            "receipt":{"phase":"Failed"},"minimum_rejected_tiles":9,"export_permitted":false,
            "witnesses":originals.map(|t|json!({"tile":t,"samples":64}))
        }),
    );
    let t = Tile::from_origin(originals[0]).unwrap();
    let starting = Producer::start(c(t, &uniform(t, 17), 3), [9; 32]).unwrap();
    let m = write(
        "manifest.json",
        json!({
          "schema":"penumbra-opus-v-regions-v1","required_origins":originals,"job":starting.job(),
          "rejected_census":"census.json","rejected_census_sha256":hash(&census),
        }),
    );
    let manifest_hash = Sha256::digest(&m).into();
    let names = originals
        .iter()
        .enumerate()
        .map(|(i, &point)| {
            let t = Tile::from_origin(point).unwrap();
            let mut p = Producer::start(c(t, &uniform(t, 17), 3), manifest_hash).unwrap();
            complete(&mut p, t);
            let px = vec![[0.125, 0.25, 0.5, 1.]; (t.shape[0] * t.shape[1]) as usize];
            let raw = format!("tile-{i}.rgba");
            let o = p.finish(snap(t, &px), &raw).unwrap();
            std::fs::write(root.join(&raw), o.linear_bytes).unwrap();
            let name = format!("region-{i}.json");
            write(&name, o.receipt);
            name
        })
        .collect::<Vec<_>>();
    let output = std::process::Command::new("python3")
        .arg("qualify_opus_regions.py")
        .arg(root.join("manifest.json"))
        .args(names)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["qualified_regions"], 9);
    assert_eq!(v["full_8k_render_eligible"], true);
    assert_eq!(v["denoise_candidate_eligible"], false);
    assert_eq!(v["export_permitted"], false);
}

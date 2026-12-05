#[path = "qualify_opus_counter_bridge.rs"]
mod bridge;
use bridge::receipt::{CapturedJob, CompletedPass, Producer, Tile};
use bridge::{
    NativeAuditCopy, NativeBoundsCopy, NativeCopyId, QualifiedFilmCopy, issue_from_copies,
};

fn hex_arr(v: &str) -> [u8; 32] {
    std::array::from_fn(|i| u8::from_str_radix(&v[i * 2..i * 2 + 2], 16).unwrap())
}
fn complete() -> (Producer, NativeCopyId) {
    // All values are synthetic native-protocol test fixtures, not a Radeon
    // receipt or data from the real render. Include a clipped edge tile.
    let tile = Tile::from_origin([256, 4224]).unwrap();
    let mut camera = vec![0; 8016];
    for (offset, block) in [(112, [256u32, 96, 7, 0]), (7344, [7680, 4320, 256, 4224])] {
        for (i, u) in block.into_iter().enumerate() {
            camera[offset + i * 4..offset + i * 4 + 4].copy_from_slice(&u.to_le_bytes());
        }
    }
    let mut p = Producer::start(
        CapturedJob {
            build_sha256: [1; 32],
            scene_sha256: [2; 32],
            adapter_name: "AMD Radeon RX 9070 XT (unit mock)",
            vulkan: true,
            hardware: true,
            camera_at_reset: &camera,
            native_seed: 7,
            requested_samples: 64,
            supersampling: 1,
            adaptive: false,
            tile_epoch: 99,
            tile,
        },
        [3; 32],
    )
    .unwrap();
    for i in 0..64 {
        p.completed(CompletedPass {
            epoch: 99,
            tile,
            uploaded_ordinal: i,
            run_sample_after_wait: i + 1,
            submitted_pixels: 256 * 96,
        })
        .unwrap();
    }
    let c = NativeCopyId {
        device_epoch: 13,
        build_capture: [1; 32],
        scene_capture: [2; 32],
        camera_lattice: hex_arr(p.job()["camera_lattice_sha256"].as_str().unwrap()),
        tile_epoch: 99,
        submission: 719,
        tile,
        completed_samples: 64,
    };
    (p, c)
}
fn suite() -> (Vec<[f32; 4]>, Vec<u8>) {
    let count = 256 * 96;
    (
        vec![[0.125, 0.25, 0.5, 1.]; count],
        [64_f32, 0., 0., 0.]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>()
            .repeat(count),
    )
}
fn run(
    film: &[[f32; 4]],
    audit: Option<&[u8]>,
    bounds: Option<&[u8]>,
    changer: impl FnOnce(NativeCopyId) -> [NativeCopyId; 4],
) -> Result<bridge::receipt::Evidence, &'static str> {
    let (p, bound) = complete();
    let [plan, a, b, c] = changer(bound);
    issue_from_copies(
        p,
        plan,
        QualifiedFilmCopy {
            copied: a,
            linear: film,
        },
        audit.map(|raw| NativeAuditCopy {
            copied: b,
            audit_lanes: raw,
        }),
        bounds.map(|raw| NativeBoundsCopy {
            copied: c,
            counter: raw,
        }),
        "region.rgba",
    )
}
fn unmodified(p: NativeCopyId) -> [NativeCopyId; 4] {
    [p, p, p, p]
}

#[test]
fn observed_all_domains_produce_exact_receipt() {
    let (film, audit) = suite();
    let e = run(&film, Some(&audit), Some(&0_u32.to_le_bytes()), unmodified).unwrap();
    assert_eq!(e.receipt["diagnostics"].as_object().unwrap().len(), 6);
    assert_eq!(e.receipt["diagnostics"]["out_of_bounds"], 0);
    assert_eq!(e.receipt["sample_ordinals"].as_array().unwrap().len(), 64);
    assert_eq!(e.receipt["pixel_sample_count"], 64 * 256 * 96);
    assert_eq!(&e.linear_bytes[..4], &0.125_f32.to_le_bytes());
}
#[test]
fn unobserved_bounds_truncated_copies_and_wrong_epoch_never_qualify() {
    let (film, audit) = suite();
    let zero = 0_u32.to_le_bytes();
    assert!(matches!(
        run(&film, Some(&audit), None, unmodified),
        Err("missing observed native bounds copy")
    ));
    assert!(matches!(
        run(&film, None, Some(&zero), unmodified),
        Err("missing native per-pixel audit copy")
    ));
    assert!(
        run(
            &film[..film.len() - 1],
            Some(&audit),
            Some(&zero),
            unmodified
        )
        .is_err()
    );
    assert!(
        run(
            &film,
            Some(&audit[..audit.len() - 16]),
            Some(&zero),
            unmodified
        )
        .is_err()
    );
    assert!(run(&film, Some(&audit), Some(&zero[..3]), unmodified).is_err());
    for changer in [
        (|p| NativeCopyId {
            device_epoch: 14,
            ..p
        }) as fn(NativeCopyId) -> NativeCopyId,
        |p| NativeCopyId {
            tile_epoch: 101,
            ..p
        },
        |p| NativeCopyId {
            submission: 718,
            ..p
        },
        |p| NativeCopyId {
            build_capture: [8; 32],
            ..p
        },
        |p| NativeCopyId {
            scene_capture: [6; 32],
            ..p
        },
        |p| NativeCopyId {
            camera_lattice: [6; 32],
            ..p
        },
        |p| NativeCopyId {
            completed_samples: 63,
            ..p
        },
        |p| NativeCopyId {
            tile: Tile::from_origin([0, 4224]).unwrap(),
            ..p
        },
    ] {
        for recv in 1..4 {
            assert!(
                run(&film, Some(&audit), Some(&zero), |p| {
                    let mut a = [p; 4];
                    a[recv] = changer(p);
                    a
                })
                .is_err()
            );
        }
    }
    for changer in [
        (|p| NativeCopyId {
            build_capture: [8; 32],
            ..p
        }) as fn(NativeCopyId) -> NativeCopyId,
        (|p| NativeCopyId {
            scene_capture: [6; 32],
            ..p
        }) as fn(NativeCopyId) -> NativeCopyId,
        |p| NativeCopyId {
            camera_lattice: [6; 32],
            ..p
        },
    ] {
        assert!(matches!(
            run(&film, Some(&audit), Some(&zero), |p| [changer(p); 4]),
            Err("native producer differs from copy build, scene or camera")
        ));
    }
}

#[test]
fn every_native_counter_class_refuses_any_nonzero() {
    let (film, audit) = suite();
    let zero = 0_u32.to_le_bytes();
    for (offset, value) in [
        (0, 63_f32), // native pixel omitted a pass
        (4, 1.),     // overflow
        (4, 8.),     // optical
        (4, 128.),   // unknown native flag
        (8, 1.),     // nonfinite
        (8, 2.),     // alpha
        (8, 4.),     // sample order
        (8, 8.),     // negative RGB, refused as unrecognized by current decoder
        (12, 1.),    // reserved lane
        (0, f32::NAN),
    ] {
        let mut bad = audit.clone();
        bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(run(&film, Some(&bad), Some(&zero), unmodified).is_err());
    }
    assert!(run(&film, Some(&audit), Some(&1_u32.to_le_bytes()), unmodified).is_err());
}

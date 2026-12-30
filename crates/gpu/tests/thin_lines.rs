//! Lines thinner than a pixel (the grid's minor lines are 0.7 px) are drawn wherever they fall,
//! without multisampling (#2823). A quad narrower than a pixel covers no pixel centre when it
//! falls between two rows, so such lines came and went as the view zoomed. Skipped, with the
//! reason printed, without a GPU adapter (`SOLIDCRAFT_REQUIRE_GPU=1` makes that a failure).
// Test helpers outside #[test] functions print what they skip or measure; clippy.toml
// `allow-print-in-tests` covers only #[test] functions and #[cfg(test)] code.
#![allow(clippy::print_stderr)]

use solidcraft_kernel_api::Vec3;
use solidcraft_viewport::{Camera, Rgb, Scene, SceneLine, StandardView};
use solidcraft_viewport_gpu::GpuError;
use solidcraft_viewport_gpu::capture::Capturer;

const POSITIONS: usize = 40;

/// Disable multisampling so it cannot hide gaps in thin lines. Each scene sets its own
/// supersampling factor because the capture default depends on the adapter.
fn capturer() -> Option<&'static Capturer> {
    static SINGLE: std::sync::OnceLock<solidcraft_viewport_gpu::Result<Capturer>> = std::sync::OnceLock::new();
    match SINGLE.get_or_init(|| Capturer::headless_single_sample(solidcraft_gpu::env::policy().unwrap_or_else(|e| panic!("{e}")))).as_ref() {
        Ok(c) => {
            assert_eq!(c.samples(), 1);
            Some(c)
        }
        Err(e @ GpuError::NoAdapter(_)) if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() => {
            eprintln!("skipping: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// Draw each horizontal line alone, 0.23 mm apart to vary its subpixel position.
/// Return the positions where the line left no visible red stroke.
fn missing(c: &Capturer, width: f64, supersample: u32) -> Vec<usize> {
    // At 2× the filter can split a stroke across two rows. White keeps the background
    // gradient's blue tint out of the single-pixel red contrast check.
    const WHITE: Rgb = Rgb(255, 255, 255);
    let background = (supersample == 2).then_some((WHITE, WHITE));
    let mut cam = Camera { distance: 62.5, fov: 0.0, ..Default::default() };
    cam.set_view(StandardView::Front);
    (0..POSITIONS)
        .filter(|&i| {
            let z = -4.0 + i as f64 * 0.23;
            let line = SceneLine {
                points: vec![Vec3::new(-8.0, 0.0, z), Vec3::new(8.0, 0.0, z)],
                color: Rgb(255, 0, 0),
                alpha: 1.0,
                width,
                on_top: true,
                motion_slot: 0,
                sides: None,
            };
            let scene = Scene { lines: vec![line], radius: 30.0, background, supersample: Some(supersample), ..Default::default() };
            let (img, stats) = c.rgba_with_stats(&scene, &cam, 200, 200).unwrap();
            assert_eq!(stats.supersampled, supersample == 2, "requested {supersample}× supersampling");
            !img.as_chunks::<4>().0.iter().any(|p| p[0] > 60 && p[0] > p[1].saturating_add(40) && p[0] > p[2].saturating_add(40))
        })
        .collect()
}

fn check_lines(supersample: u32) {
    let Some(c) = capturer() else { return };
    for width in [0.4, 0.7, 1.0, 1.5] {
        let gone = missing(c, width, supersample);
        assert!(gone.is_empty(), "{width} px lines at {supersample}×: {} of {POSITIONS} missing ({gone:?})", gone.len());
    }
}

#[test]
fn lines_thinner_than_a_pixel_are_drawn_wherever_they_fall() {
    check_lines(1);
}

#[test]
fn lines_thinner_than_a_pixel_survive_supersampling() {
    check_lines(2);
}

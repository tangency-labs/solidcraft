use super::*;

fn run(options: Photographic, quantum: usize) -> Vec<u8> {
    let count = 32 * 24;
    let rgba = (0..count).flat_map(|i| [if i % 32 < 16 { 20 } else { 220 }, 100, 180, 255]).collect();
    let mut linear = vec![[0.4, 0.4, 0.4, 1.0]; count];
    linear[5 * 32 + 26] = [20.0, 10.0, 5.0, 1.0];
    let mut task = PhotographicTask::new(32, 24, rgba, linear, options, Default::default()).unwrap();
    while !task.step(quantum).unwrap() {}
    task.finish().unwrap()
}

#[test]
fn deterministic_filters_are_quantum_independent_and_checked_before_allocation() {
    let options = Photographic {
        grain: 0.08,
        chromatic_pixels: 2.0,
        radial_distortion: 0.06,
        soft_focus: 0.1,
        sharpening: 0.2,
        flare: Flare { strength: 0.7, ..Default::default() },
        seed: 42,
    };
    assert_eq!(run(options, 1), run(options, 16384));
    assert_ne!(run(options, 1024), run(Photographic { seed: 43, ..options }, 1024));
    assert_eq!(Photographic::default().scratch_bytes(3840, 2160).unwrap(), 0);
    for v in [f64::NAN, f64::INFINITY, -0.1, 12.1] {
        assert!(Photographic { chromatic_pixels: v, ..Default::default() }.validate().is_err());
    }
    assert!(PhotographicTask::new(0, 1, vec![], vec![], options, Default::default()).is_err());
}

#[test]
fn constants_survive_spatial_mapping_and_cancellation_preserves_source_contract() {
    let cancel = CancelToken::default();
    let options = Photographic { radial_distortion: 0.2, chromatic_pixels: 4.0, soft_focus: 0.5, sharpening: 0.2, ..Default::default() };
    let rgba = [77, 129, 201, 255].repeat(16);
    let mut task = PhotographicTask::new(4, 4, rgba.clone(), vec![[1.0; 4]; 16], options, cancel.clone()).unwrap();
    while !task.step(3).unwrap() {}
    assert_eq!(task.finish().unwrap(), rgba);
    let mut task = PhotographicTask::new(4, 4, rgba, vec![[1.0; 4]; 16], options, cancel.clone()).unwrap();
    cancel.cancel();
    assert!(task.step(1).is_err());
    assert!(task.finish().is_err());
}

#[test]
fn flare_uses_actual_highlights_and_refuses_transparent_output() {
    let options = Photographic { flare: Flare { strength: 1.0, ..Default::default() }, ..Default::default() };
    let rgba = [100, 100, 100, 255].repeat(16);
    let mut task = PhotographicTask::new(4, 4, rgba.clone(), vec![[0.1, 0.1, 0.1, 1.0]; 16], options, Default::default()).unwrap();
    while !task.step(16).unwrap() {}
    assert_eq!(task.finish().unwrap(), rgba);
    let mut task = PhotographicTask::new(1, 1, vec![0, 0, 0, 0], vec![[0.0; 4]], options, Default::default()).unwrap();
    assert!(!task.step(1).unwrap());
    assert!(task.step(1).is_err());
    assert!(serde_json::from_str::<Photographic>(r#"{"physical_lens":true}"#).is_err());
}

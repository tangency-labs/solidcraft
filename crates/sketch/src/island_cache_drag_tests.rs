//! What a drag costs on a sketch with more islands than the island cache holds: perforated
//! plates of 3,136 and 4,900 holes, one hole dragged a little on each frame.

use std::hash::{Hash, Hasher};

use cad_values::Vec2;

use crate::model::CurveKind;
use crate::{Sketch, find_profiles_checked};

/// A square plate of `side` x `side` holes 3 mm across at a 5 mm pitch, inside its outline.
/// Returns the sketch and the centre point of the first hole.
fn perforated_plate(side: u32) -> (Sketch, usize) {
    let mut sk = Sketch::new();
    let mut b = sk.batch();
    let w = f64::from(side + 1) * 5.0;
    let corners: Vec<usize> =
        [(0.0, 0.0), (w, 0.0), (w, w), (0.0, w)].into_iter().map(|(x, y)| b.add_point(Vec2::new(x, y), None).unwrap()).collect();
    for (k, &a) in corners.iter().enumerate() {
        b.add_curve(CurveKind::Line { a, b: corners[(k + 1) % 4] }, None).unwrap();
    }
    let mut first = None;
    for i in 0..side {
        for j in 0..side {
            let c = b.add_point(Vec2::new(5.0 + 5.0 * f64::from(i), 5.0 + 5.0 * f64::from(j)), None).unwrap();
            first.get_or_insert(c);
            b.add_curve(CurveKind::Circle { c, r: 1.5 }, None).unwrap();
        }
    }
    (sk, first.unwrap())
}

/// The first search of a plate of `side` x `side` holes (nothing of it cached) and the mean of
/// eight drag frames moving its first hole, in milliseconds; and the last frame's profiles.
fn drag(side: u32) -> (f64, f64, Vec<crate::Profile>) {
    let (mut sk, centre) = perforated_plate(side);
    let profiles = (side * side + 1) as usize;
    let started = std::time::Instant::now();
    let first = find_profiles_checked(&sk);
    let cold_ms = started.elapsed().as_secs_f64() * 1e3;
    assert_eq!(first.profiles.len(), profiles);
    let frames = 8_u32;
    let mut drag_ms = 0.0;
    let mut last = first;
    for frame in 1..=frames {
        sk.points[centre].pos.x = 5.0 + 0.01 * f64::from(frame);
        let started = std::time::Instant::now();
        last = find_profiles_checked(&sk);
        drag_ms += started.elapsed().as_secs_f64() * 1e3;
        assert_eq!(last.profiles.len(), profiles);
        assert!(!last.incomplete);
    }
    (cold_ms, drag_ms / f64::from(frames), last.profiles)
}

/// Run with `--ignored --nocapture`: for each plate, the first search, the mean drag frame and
/// their ratio, and a digest of both plates' last profiles (every float to the bit). A frame
/// that finds the holes it does not move in the cache costs a fraction of the first search;
/// one that finds none costs as much.
#[test]
#[ignore]
fn island_cache_drag_cost() {
    let (cold_56, frame_56, last_56) = drag(56);
    let (cold_70, frame_70, last_70) = drag(70);
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    format!("{last_56:?}{last_70:?}").hash(&mut digest);
    println!(
        "SKETCH_ISLAND_CACHE_DRAG digest={:016x} holes3136_cold_ms={cold_56:.1} holes3136_frame_ms={frame_56:.1} holes3136_frame_over_cold={:.3} holes4900_cold_ms={cold_70:.1} holes4900_frame_ms={frame_70:.1} holes4900_frame_over_cold={:.3}",
        digest.finish(),
        frame_56 / cold_56,
        frame_70 / cold_70
    );
}

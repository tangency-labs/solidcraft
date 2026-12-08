//! A hole's surface start asks each target body whether the spot lies in the air over a mouth of
//! it (#27943). A body whose exact box, grown by `mouth_reach`, is nowhere near the spot is not
//! classified: only the bodies the spot is near are, and the answer is the old scan's.

use super::*;
use crate::{Document, FeatureKind};
use solidcraft_math::det::DetMath;
use std::cell::Cell;

thread_local! {
    static CLASSIFIED: Cell<usize> = const { Cell::new(0) };
}

/// Counts one classification of a target body for the mouth test.
pub(super) fn count() {
    CLASSIFIED.with(|c| c.set(c.get() + 1));
}

fn classified(run: impl FnOnce()) -> usize {
    CLASSIFIED.with(|c| c.set(0));
    run();
    CLASSIFIED.with(Cell::get)
}

/// The scan before the box test: every target body is classified, then asked for a mouth.
fn old_mouth_scan(st: &ModelState, f: &Feature, p: Vec3) -> bool {
    p.is_finite()
        && hole_targets(st, f).iter().any(|b| {
            count();
            matches!(b.body.classify_point(p), Ok(kernel::PointClass::Outside)) && over_a_mouth(&b.body, p)
        })
}

fn new_mouth_scan(st: &ModelState, f: &Feature, p: Vec3) -> bool {
    p.is_finite() && hole_targets(st, f).iter().any(|b| over_a_mouth_of(b, p))
}

fn feature(json: serde_json::Value) -> FeatureKind {
    serde_json::from_value(json).unwrap()
}

/// A 100 x 100 x 10 plate bored through at its centre (radius 10), after `far` boxes 300 mm
/// and more away; the model and the probing hole.
fn plate_with_bore(far: usize) -> (Model, Document, u64) {
    let mut doc = Document::new("mouths");
    for i in 0..far {
        let corner = [300.0 + 30.0 * i as f64, 0.0, 0.0];
        doc.add_feature(
            feature(serde_json::json!({"type": "box", "corner": corner, "length": "20", "width": "20", "height": "20"})),
            Some(&format!("Far{i}")),
        )
        .unwrap();
    }
    let plate = serde_json::json!({"type": "box", "corner": [0, 0, 0], "length": "100", "width": "100", "height": "10"});
    let plate = doc.add_feature(feature(plate), Some("Plate")).unwrap();
    doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
    let bore = serde_json::json!({"type": "hole", "position": [50, 50, 10], "direction": [0, 0, -1], "diameter": "20", "depth": "10"});
    doc.add_feature(feature(bore), Some("Bore")).unwrap();
    let probe = serde_json::json!({"type": "hole", "position": [50, 50, 10], "direction": [0, 0, -1], "diameter": "3", "depth": "2"});
    let id = doc.add_feature(feature(probe), Some("Probe")).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    (model, doc, id)
}

struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn assert_parity(model: &Model, doc: &Document, id: u64, p: Vec3) -> bool {
    let st = model.state();
    let f = doc.feature(id).unwrap();
    let (old, new) = (old_mouth_scan(&st, f, p), new_mouth_scan(&st, f, p));
    assert_eq!(old, new, "{p:?}");
    new
}

#[test]
fn the_box_test_never_changes_the_mouth_answer_at_random_points() {
    let (model, doc, id) = plate_with_bore(4);
    let mut rng = Lcg(0x5eed);
    let mut over = 0;
    for _ in 0..400 {
        let p = Vec3::new(rng.unit() * 160.0 - 30.0, rng.unit() * 160.0 - 30.0, rng.unit() * 40.0 - 15.0);
        over += usize::from(assert_parity(&model, &doc, id, p));
    }
    // Points in the bore's mouth plane over the bore are over a mouth: the answer is not always no.
    for _ in 0..50 {
        let (a, r) = (rng.unit() * std::f64::consts::TAU, rng.unit() * 9.0);
        over += usize::from(assert_parity(&model, &doc, id, Vec3::new(50.0 + r * a.det_cos(), 50.0 + r * a.det_sin(), 10.0)));
    }
    assert!(over > 0, "some points are over the bore");
}

#[test]
fn edge_cases_agree_with_the_old_scan() {
    let (model, doc, id) = plate_with_bore(2);
    let st = model.state();
    let f = doc.feature(id).unwrap();
    let plate = st.bodies.iter().find(|b| b.name == "Plate").unwrap();
    let bb = plate.body.exact_bounds().unwrap();
    let pad = mouth_reach(plate);
    // On the box, exactly at the grown box, a hair beyond it, and far out, in and off the plane.
    for z in [10.0, 10.0 + 1e-7, 10.0 + pad, 10.0 + pad * 1.001, 50.0] {
        for x in [bb.min.x, bb.max.x, bb.max.x + pad, bb.max.x + pad * 1.001, 50.0, 1e300, -1e300] {
            assert_parity(&model, &doc, id, Vec3::new(x, 50.0, z));
        }
    }
    // Spots on the rim of the bore, on the plate's top edge and corner, and at the origin.
    for p in [Vec3::new(60.0, 50.0, 10.0), Vec3::new(0.0, 0.0, 10.0), Vec3::new(100.0, 100.0, 10.0), Vec3::ZERO] {
        assert_parity(&model, &doc, id, p);
    }
    // A spot that is not finite never reaches the test: both scans refuse it.
    for p in [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(f64::INFINITY, 0.0, 0.0), Vec3::new(0.0, f64::NEG_INFINITY, 0.0)] {
        assert!(!old_mouth_scan(&st, f, p) && !new_mouth_scan(&st, f, p));
    }
}

#[test]
fn a_start_in_the_air_over_the_bore_starts_where_it_is() {
    let (model, doc, id) = plate_with_bore(3);
    let st = model.state();
    let f = doc.feature(id).unwrap();
    let p = Vec3::new(50.0, 50.0, 10.0);
    assert_eq!(hole_surface_start(&st, f, p, Vec3::new(0.0, 0.0, -1.0)), (p, false));
}

/// The classifications of one probe among `far` distant boxes: (old, new).
fn counts(far: usize, p: Vec3) -> (usize, usize) {
    let (model, doc, id) = plate_with_bore(far);
    let st = model.state();
    let f = doc.feature(id).unwrap();
    let old = classified(|| {
        old_mouth_scan(&st, f, p);
    });
    let new = classified(|| {
        new_mouth_scan(&st, f, p);
    });
    (old, new)
}

#[test]
fn distant_bodies_are_not_classified() {
    // A spot beside the plate (not over any mouth) was classified in every body of the design.
    let (old, new) = counts(20, Vec3::new(50.0, 50.0, 40.0));
    assert!(old >= 21, "{old}");
    assert!(new <= 1, "{new}");
    assert!(old >= 10 * new.max(1), "{old} -> {new}");
}

#[test]
#[ignore = "prints the classification counts of a spot among many bodies"]
fn bench_hole_start_classifications() {
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    for far in [0, 10, 50, 200] {
        let (old, new) = counts(far, Vec3::new(50.0, 50.0, 40.0));
        println!("| spot in the air, {far} distant bodies | {old} | {new} | x{:.0} |", old as f64 / new.max(1) as f64);
    }
}

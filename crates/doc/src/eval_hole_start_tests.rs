//! A hole's surface start asks each target body whether the spot lies in the air over a mouth of
//! it (#27943). A body whose exact box, grown by `mouth_reach`, is nowhere near the spot is not
//! classified: only the bodies the spot is near are, and the answer is the old scan's.

use super::*;
use crate::{Document, FeatureKind};
use solidcraft_math::det::DetMath;
use std::cell::Cell;

thread_local! {
    static CLASSIFIED: Cell<usize> = const { Cell::new(0) };
    static KERNEL_CALLS: Cell<usize> = const { Cell::new(0) };
    static RUN_ON_COLUMNS: Cell<usize> = const { Cell::new(0) };
    static REFUSE_LEAVE_OUT: Cell<bool> = const { Cell::new(false) };
    static REFUSE_SITE: Cell<u8> = const { Cell::new(0) };
}

/// The sites of a hole's run-on search the kernel's answer is forced to fail at, for the tests
/// of their refusals: the intersect of a body with the run-on's column, the intersect with the
/// column over the entry's own rise, and the frame at the face a far seat comes out of.
pub(super) const RUN_ON_INTERSECT: u8 = 1;
pub(super) const RUN_ON_UPPER: u8 = 2;
pub(super) const FAR_PLANE: u8 = 3;

/// Whether `site` is to fail, as the kernel may fail there.
pub(super) fn refused_at(site: u8) -> bool {
    REFUSE_SITE.with(Cell::get) == site
}

/// Whether [`leave_out_above`] is to take its subtraction of the material over a hole's start as
/// refused, as the kernel may refuse it.
pub(super) fn leave_out_refused() -> bool {
    REFUSE_LEAVE_OUT.with(Cell::get)
}

/// Counts one classification of a target body for the mouth test.
pub(super) fn count() {
    CLASSIFIED.with(|c| c.set(c.get() + 1));
}

/// Counts one call of the kernel's classification for a hole's start, of one point or of many.
pub(super) fn count_class() {
    KERNEL_CALLS.with(|c| c.set(c.get() + 1));
}

/// Counts one run-on clearance column extruded by [`hole_run_on_clearing`].
pub(super) fn count_run_on_column() {
    RUN_ON_COLUMNS.with(|c| c.set(c.get() + 1));
}

fn run_on_columns(run: impl FnOnce()) -> usize {
    RUN_ON_COLUMNS.with(|c| c.set(0));
    run();
    RUN_ON_COLUMNS.with(Cell::get)
}

fn kernel_calls(run: impl FnOnce()) -> usize {
    KERNEL_CALLS.with(|c| c.set(0));
    run();
    KERNEL_CALLS.with(Cell::get)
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
    p.is_finite() && hole_targets(st, f).iter().any(|b| over_a_mouth_of(b, p, || b.body.classify_point(p)))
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

/// A drilled hole works out its spots once: its tools are drilled at the spots its evaluation
/// found, not at spots found again (#28866), and they are the same tools, bit for bit.
pub(super) mod spots_once {
    use super::*;
    use serde_json::json;
    use solidcraft_sketch::Sketch;

    thread_local! {
        static SPOTS: Cell<usize> = const { Cell::new(0) };
    }

    /// Counts one call of [`hole_spots`].
    pub(crate) fn count() {
        SPOTS.with(|c| c.set(c.get() + 1));
    }

    fn spot_calls(run: impl FnOnce()) -> usize {
        SPOTS.with(|c| c.set(0));
        run();
        SPOTS.with(Cell::get)
    }

    fn bits(v: Vec3) -> [u64; 3] {
        [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
    }

    /// A hole's spots, direction and report, and its tools (faces, exact box, point role, prism)
    /// with their slot stride.
    #[derive(Debug, PartialEq)]
    struct Drilled {
        spots: Vec<([u64; 3], Option<String>)>,
        dir: [u64; 3],
        report: StartReport,
        tools: Vec<(usize, Option<[u64; 6]>, Option<String>, bool)>,
        slots: usize,
    }

    /// The hole's spots, then its tools as the Hole arm makes them: at those spots (`reuse`), or
    /// at spots found again, as the old code did.
    fn drilled(doc: &Document, st: &ModelState, f: &Feature, reuse: bool) -> Result<Drilled> {
        let vals = evaluation_values(doc).0;
        let (spots, dir, mut report) = hole_spots(doc, &vals, st, f)?;
        let (tools, slots) = hole_feature_tools(doc, &vals, st, f, &mut report, reuse.then_some((spots.as_slice(), dir)))?;
        let tools = tools
            .iter()
            .map(|t| {
                let bounds = t.traced.body.exact_bounds().ok().map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits));
                (t.traced.body.face_count(), bounds, t.point_role.clone(), t.prism.is_some())
            })
            .collect();
        let spots = spots.iter().map(|s| (bits(s.at), s.point.map(str::to_owned))).collect();
        Ok(Drilled { spots, dir: bits(dir), report, tools, slots })
    }

    /// What [`drilled`] makes (its error as text) and the calls of [`hole_spots`] it took.
    fn drill(doc: &Document, st: &ModelState, f: &Feature, reuse: bool) -> (std::result::Result<Drilled, String>, usize) {
        let mut out = Err(String::new());
        let calls = spot_calls(|| out = drilled(doc, st, f, reuse).map_err(|e| format!("{e:?}")));
        (out, calls)
    }

    /// A 100 x 100 x 10 plate and a sketch of points on its top, evaluated; then holes of every
    /// kind, added after it so that the model is the one they are drilled in.
    fn plate_and_holes() -> (Model, Document, Vec<u64>) {
        let mut doc = Document::new("spots");
        let plate = json!({"type": "box", "corner": [0, 0, 0], "length": "100", "width": "100", "height": "10"});
        let plate = doc.add_feature(feature(plate), Some("Plate")).unwrap();
        doc.feature_mut(plate).unwrap().body_names = vec!["Plate".into()];
        let mut sk = Sketch::new();
        let ids: Vec<String> = [(20.0, 20.0), (80.0, 20.0), (50.0, 80.0), (150.0, 50.0)]
            .into_iter()
            .map(|(x, y)| {
                let i = sk.add_point(Vec2::new(x, y), None).unwrap();
                sk.points[i].id.clone()
            })
            .collect();
        let top = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "10 mm".into() };
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: top, sketch: sk }, Some("Points")).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let down = [0, 0, -1];
        let holes = [
            json!({"type": "hole", "position": [50, 50, 10], "direction": down, "diameter": "4", "depth": "5"}),
            // In the air over the plate (it moves onto the top), with a counterbore, free in its
            // component, from its position, off the plate, on its edge, and pointing away from it.
            json!({"type": "hole", "position": [30, 30, 25], "direction": down, "diameter": "4"}),
            json!({"type": "hole", "position": [20, 80, 10], "direction": down, "diameter": "5", "hole": {"type": "counterbore", "cb_diameter": "9", "cb_depth": "2"}}),
            json!({"type": "hole", "position": [70, 30, 15], "direction": down, "diameter": "6", "depth": "4", "position_in_component": true}),
            json!({"type": "hole", "position": [40, 60, 5], "direction": down, "diameter": "3", "depth": "2", "from_position": true}),
            json!({"type": "hole", "position": [150, 150, 10], "direction": down, "diameter": "4", "depth": "5"}),
            json!({"type": "hole", "position": [100, 50, 10], "direction": down, "diameter": "4", "depth": "5"}),
            json!({"type": "hole", "position": [60, 40, 10], "direction": [0, 0, 1], "diameter": "4", "depth": "5"}),
            // At the sketch's points (one off the plate), either way.
            json!({"type": "hole", "position": [0, 0, 0], "direction": down, "diameter": "5", "points": {"sketch": sketch, "ids": ids}}),
            json!({"type": "hole", "position": [0, 0, 0], "direction": down, "diameter": "5", "depth": "3", "points": {"sketch": sketch, "ids": ids, "flip": true}}),
            // Refused: a hole from its position at sketch points.
            json!({"type": "hole", "position": [0, 0, 0], "direction": down, "diameter": "5", "from_position": true, "points": {"sketch": sketch, "ids": ids}}),
        ];
        let holes = holes.into_iter().enumerate().map(|(i, h)| doc.add_feature(feature(h), Some(&format!("H{i}"))).unwrap()).collect();
        (model, doc, holes)
    }

    #[test]
    fn the_tools_are_drilled_at_the_spots_found_once() {
        let (model, doc, holes) = plate_and_holes();
        let st = model.state();
        let (mut cut, mut refused) = (0, 0);
        for id in holes {
            let f = doc.feature(id).unwrap();
            let (old, old_calls) = drill(&doc, &st, f, false);
            let (new, new_calls) = drill(&doc, &st, f, true);
            assert_eq!(old, new, "{}", f.name);
            assert_eq!(new_calls, 1, "{}", f.name);
            assert!(old_calls == 2 || old.is_err(), "{}: {old_calls}", f.name);
            match &new {
                Ok(d) => cut += usize::from(!d.tools.is_empty()),
                Err(_) => refused += 1,
            }
        }
        assert!(cut >= 3 && refused >= 1, "{cut} {refused}");
    }

    /// The spots are kept only while the model as the tools meet it is the model itself: a target
    /// placed differently is moved for them, and their spots are found again there.
    #[test]
    fn the_model_is_shown_in_place_only_when_no_target_is_moved() {
        let (model, doc, holes) = plate_and_holes();
        let st = model.state();
        let mut f = doc.feature(holes[0]).unwrap().clone();
        let in_place = |f: &Feature| {
            let shown = targets_as_shown(&st, f, &[]).unwrap();
            (targets_shown_in_place(&st, f, &[]), matches!(shown, std::borrow::Cow::Borrowed(_)))
        };
        assert_eq!(in_place(&f), (true, true));
        let before = TOOL_FRAMES.with(|t| std::mem::replace(&mut *t.borrow_mut(), vec![("Plate".into(), crate::IDENTITY)]));
        for (names, kept) in [(vec![], true), (vec!["Plate"], false), (vec!["*"], false), (vec!["Other"], true)] {
            f.participants = names.into_iter().map(str::to_owned).collect();
            assert_eq!(in_place(&f), (kept, kept), "{:?}", f.participants);
        }
        TOOL_FRAMES.with(|t| *t.borrow_mut() = before);
    }

    /// A plate drilled hole by hole works out each hole's spots once in a whole evaluation (twice
    /// before: in the Hole arm, then again for its tools).
    #[test]
    fn an_evaluation_finds_each_holes_spots_once() {
        let mut doc = Document::new("holes");
        let plate = json!({"type": "box", "corner": [0, 0, 0], "length": "100", "width": "100", "height": "5"});
        doc.add_feature(feature(plate), Some("Plate")).unwrap();
        let holes = 8;
        for i in 0..holes {
            let hole = json!({"type": "hole", "position": [10 + 10 * i, 50, 5], "direction": [0, 0, -1], "diameter": "4"});
            doc.add_feature(feature(hole), Some(&format!("H{i}"))).unwrap();
        }
        let mut model = Model::new();
        let calls = spot_calls(|| {
            model.evaluate(&doc);
        });
        assert_eq!(calls, holes);
    }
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

/// A hole's spots are classified against each body in one call, and a start's point once a body
/// (#28828): the spots and starts are the old ones, bit for bit.
mod classify_once {
    use super::*;

    fn bits(v: Vec3) -> [u64; 3] {
        [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
    }

    /// The old loop: each spot on its own, classified again in each body.
    fn old_spots(st: &ModelState, points: &[Vec3], dir: Vec3, scope: &[String], from_inside: bool) -> Vec<[u64; 3]> {
        points.iter().map(|&p| bits(hole_on_surface_in(st, p, dir, scope, from_inside))).collect()
    }

    fn new_spots(st: &ModelState, points: &[Vec3], dir: Vec3, scope: &[String], from_inside: bool) -> Vec<[u64; 3]> {
        holes_on_surface(st, points, dir, scope, from_inside).into_iter().map(bits).collect()
    }

    /// The old start of a hole in no component on a model with no mesh: the mouth test and each
    /// surface hit classify `p` again.
    fn old_surface_start(st: &ModelState, f: &Feature, p: Vec3, dir: Vec3) -> (Vec3, bool) {
        if new_mouth_scan(st, f, p) {
            return (p, false);
        }
        let (anywhere, on_boundary) = hole_on_surface_hit(st, p, dir, &[], true);
        if on_boundary || anywhere == p {
            return (anywhere, false);
        }
        if let Some((q, planar)) = brep_face_start(st, p, dir) {
            return (q, planar && ahead_of(p, dir, q));
        }
        let targets = hole_targets(st, f);
        let scope: Vec<String> = targets.iter().map(|b| b.name.clone()).collect();
        let at = if targets.len() == st.bodies.len() { anywhere } else { hole_on_surface(st, p, dir, &scope) };
        (at, ahead_of(p, dir, at))
    }

    fn random_points(seed: u64, n: usize) -> Vec<Vec3> {
        let mut rng = Lcg(seed);
        (0..n).map(|_| Vec3::new(rng.unit() * 140.0 - 20.0, rng.unit() * 140.0 - 20.0, rng.unit() * 30.0 - 10.0)).collect()
    }

    #[test]
    fn spots_land_where_they_did_at_random_and_edge_points() {
        let (model, _, _) = plate_with_bore(3);
        let st = model.state();
        let tol = st.bodies.iter().find(|b| b.name == "Plate").unwrap().body.tolerance();
        let mut points = random_points(0x28828, 120);
        // On the top face, its tolerance above it and twice that, on the bottom face, on the
        // bore's rim and in its air, over and in the far boxes, and the same spot twice.
        points.extend([10.0, 10.0 + tol, 10.0 + 2.0 * tol, 0.0].map(|z| Vec3::new(20.0, 30.0, z)));
        points.extend(
            [(60.0, 50.0, 10.0), (50.0, 50.0, 5.0), (310.0, 10.0, 30.0), (335.0, 5.0, 10.0), (20.0, 30.0, 10.0)].map(|(x, y, z)| Vec3::new(x, y, z)),
        );
        let check = |points: &[Vec3]| {
            for dir in [Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.6, 0.0, -0.8)] {
                for scope in [Vec::new(), vec!["Plate".to_owned()]] {
                    for from_inside in [true, false] {
                        assert_eq!(
                            old_spots(&st, points, dir, &scope, from_inside),
                            new_spots(&st, points, dir, &scope, from_inside),
                            "{dir:?} {scope:?}"
                        );
                    }
                }
            }
        };
        check(&points);
        // A spot the kernel cannot classify fails the one call: each spot then asks on its own.
        points.extend([Vec3::new(50.0, 20.0, f64::INFINITY), Vec3::new(f64::NAN, 20.0, 10.0)]);
        check(&points);
    }

    #[test]
    fn a_body_is_classified_once_for_all_the_spots() {
        let (model, _, _) = plate_with_bore(3);
        let st = model.state();
        let points: Vec<Vec3> = (0..48).map(|k| Vec3::new(10.0 + 10.0 * (k % 8) as f64, 10.0 + 12.0 * (k / 8) as f64, 10.0)).collect();
        let dir = Vec3::new(0.0, 0.0, -1.0);
        let old = kernel_calls(|| {
            old_spots(&st, &points, dir, &[], true);
        });
        let new = kernel_calls(|| {
            new_spots(&st, &points, dir, &[], true);
        });
        assert_eq!((old, new), (48, 1));
    }

    #[test]
    fn a_start_is_where_it_was_and_its_point_is_classified_once_a_body() {
        let (model, doc, id) = plate_with_bore(3);
        let st = model.state();
        let f = doc.feature(id).unwrap();
        let mut plate_only = f.clone();
        plate_only.participants = vec!["Plate".to_owned()];
        let dir = Vec3::new(0.0, 0.0, -1.0);
        let mut points = random_points(0x5eed, 80);
        points.extend(
            [(20.0, 30.0, 10.0), (50.0, 50.0, 10.0), (60.0, 50.0, 10.0), (310.0, 10.0, 30.0), (50.0, 50.0, f64::INFINITY)]
                .map(|(x, y, z)| Vec3::new(x, y, z)),
        );
        for g in [f, &plate_only] {
            for &p in &points {
                let (old, new) = (old_surface_start(&st, g, p, dir), hole_surface_start(&st, g, p, dir));
                assert_eq!((bits(old.0), old.1), (bits(new.0), new.1), "{p:?}");
            }
        }
        // A start on the plate's top face: the mouth test and the surface hit both ask the plate,
        // which the kernel classified twice and now once.
        let p = Vec3::new(20.0, 30.0, 10.0);
        let mut mouth = 0;
        let hit = kernel_calls(|| {
            mouth = classified(|| {
                let _ = old_surface_start(&st, f, p, dir);
            });
        });
        let new = kernel_calls(|| {
            let _ = hole_surface_start(&st, f, p, dir);
        });
        assert_eq!((mouth + hit, new), (2, 1));
    }

    #[test]
    fn a_body_only_one_spot_asks_keeps_no_classes_and_its_spot_asks_alone() {
        let (model, _, _) = plate_with_bore(4);
        let st = model.state();
        // One spot over each far box and one on the plate: each body has a single spot to classify.
        let points: Vec<Vec3> = [(310.0, 10.0, 30.0), (340.0, 10.0, 30.0), (370.0, 10.0, 30.0), (400.0, 10.0, 30.0), (20.0, 30.0, 10.0)]
            .map(|(x, y, z)| Vec3::new(x, y, z))
            .into();
        let dir = Vec3::new(0.0, 0.0, -1.0);
        let eps = hole_surface_eps(&st);
        for b in &st.bodies {
            assert!(hole_points_classes(b, &points, 0, dir, eps).is_empty(), "{}", b.name);
        }
        for from_inside in [true, false] {
            assert_eq!(old_spots(&st, &points, dir, &[], from_inside), new_spots(&st, &points, dir, &[], from_inside));
        }
        let old = kernel_calls(|| {
            old_spots(&st, &points, dir, &[], true);
        });
        let new = kernel_calls(|| {
            new_spots(&st, &points, dir, &[], true);
        });
        assert_eq!((old, new), (5, 5));
    }

    #[test]
    fn circular_hole_pattern_batches_surface_starts_and_skips_unused_run_on_columns() {
        let mut doc = Document::new("ring");
        let disc = FeatureKind::Cylinder {
            base: crate::point_expr(Vec3::ZERO),
            axis: crate::dir_expr(Vec3::Z),
            radius: "50".into(),
            height: "10".into(),
            operation: crate::Operation::NewBody,
            references: Vec::new(),
        };
        doc.add_feature(disc, Some("Disc")).unwrap();
        let drill = doc
            .add_feature(
                feature(serde_json::json!({
                    "type": "hole", "position": [35, 0, 10], "direction": [0, 0, -1], "diameter": "6", "depth": "15",
                })),
                Some("Drill"),
            )
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);

        doc.add_feature(
            feature(serde_json::json!({
                "type": "pattern",
                "features": [drill],
                "pattern": {"type": "circular", "axis": [0, 0, 1], "origin": [0, 0, 0], "count": "12", "angle": "360 deg"},
            })),
            Some("Ring"),
        )
        .unwrap();

        let mut classes = 0;
        let start = std::time::Instant::now();
        let columns = run_on_columns(|| {
            classes = kernel_calls(|| {
                model.evaluate(&doc);
            });
        });
        assert_eq!(classes, 2, "one source and one batch for all 11 copies");
        assert_eq!(columns, 0, "the disc does not rise above the entry plane");
        println!("PATTERN {:?} {classes} classifications {columns} columns", start.elapsed());
        assert!(model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", model.results);
        let state = model.state();
        assert_eq!(state.bodies.len(), 1);
        let b = &state.bodies[0];
        let measure = kernel::measure(&b.body).unwrap();
        let volume = measure.volume;
        println!("GEOMETRY {volume:?} {:?} {} {} {} {}", measure.area, measure.faces, measure.edges, measure.vertices, b.mesh().triangles.len());
        let pi = std::f64::consts::PI;
        let end = pi * (50.0 * 50.0 - 12.0 * 3.0 * 3.0);
        let area = 2.0 * end + 2.0 * pi * (50.0 + 12.0 * 3.0) * 10.0;
        assert!((volume - end * 10.0).abs() < 1e-6 * end * 10.0, "{volume}");
        assert!((measure.area - area).abs() < 1e-6 * area, "{} vs {area}", measure.area);
    }
}

#[test]
fn one_run_on_column_finds_the_nearest_overhang_across_bodies() {
    let mut state = ModelState::default();
    for (name, z) in [("Plate", -1.0), ("Far", 0.8), ("Near", 0.5)] {
        let body = kernel::box_solid(Vec3::new(-5.0, -5.0, z), Vec3::new(5.0, 5.0, z + 0.1)).unwrap();
        state.bodies.push(ModelBody::new(name.into(), body, 0));
    }
    let columns = run_on_columns(|| {
        let (top, near) = hole_run_on(&state, &Plane::XY, 3.0, 1.0, &[]).unwrap();
        assert!((top - 0.25).abs() < 1e-6, "top {top}");
        assert!(near.is_empty());
    });
    assert_eq!(columns, 1);
    // A nearer body outside the cut scope must not shorten the run-on.
    let (top, near) = hole_run_on(&state, &Plane::XY, 3.0, 1.0, &["Far".into()]).unwrap();
    assert!((top - 0.4).abs() < 1e-6, "top {top}");
    assert!(near.is_empty());
}

/// A wall standing on a plate beside a hole's start reaches into the hole's run-on (the hole of
/// radius 2 at x = 50, the wall from x = 51), so the wall is left out of the hole's tool. When the
/// kernel refuses that subtraction, the hole is refused, naming the cause, and neither body
/// changes: the whole tool once cut on with no word of it, leaving a pocket in the wall. Built
/// normally, the hole drills the plate and leaves the wall's 20 x 100 x 10 whole.
#[test]
fn a_refused_leave_out_refuses_the_hole_and_leaves_every_body_unchanged() {
    for refuse in [false, true] {
        let mut doc = Document::new("leave out");
        for (name, corner, length) in [("Plate", [0.0, 0.0, 0.0], "100"), ("Wall", [51.0, 0.0, 10.0], "20")] {
            let block =
                serde_json::json!({"type": "box", "corner": corner, "length": length, "width": "100", "height": "10", "operation": "new_body"});
            let id = doc.add_feature(feature(block), Some(name)).unwrap();
            doc.feature_mut(id).unwrap().body_names = vec![name.into()];
        }
        let hole = serde_json::json!({"type": "hole", "position": [50, 50, 10], "direction": [0, 0, -1], "diameter": "4", "depth": "5"});
        let id = doc.add_feature(feature(hole), Some("Hole")).unwrap();
        let mut model = Model::new();
        REFUSE_LEAVE_OUT.with(|r| r.set(refuse));
        model.evaluate(&doc);
        REFUSE_LEAVE_OUT.with(|r| r.set(false));
        let error = model.result(id).unwrap().error.clone();
        let state = model.state();
        let volume = |name: &str| kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
        assert!((volume("Wall") - 20_000.0).abs() < 1e-6, "refuse={refuse}: the wall lost {}", 20_000.0 - volume("Wall"));
        if refuse {
            let error = error.unwrap_or_default();
            assert!(error.contains("can't leave out the material over its start") && error.contains("refused for the test"), "{error}");
            assert!((volume("Plate") - 100_000.0).abs() < 1e-6, "the plate lost {}", 100_000.0 - volume("Plate"));
        } else {
            assert_eq!(error, None);
            // At least the bore's flat-bottomed cylinder, 4 pi x 5, whatever its tip.
            assert!(100_000.0 - volume("Plate") > 4.0 * std::f64::consts::PI * 5.0 - 1e-6, "{}", volume("Plate"));
        }
    }
}

/// Adds a box named `name` (a new body) to `doc`.
fn add_box(doc: &mut Document, name: &str, corner: [f64; 3], size: [&str; 3]) -> u64 {
    let block = serde_json::json!({"type": "box", "corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "new_body"});
    let id = doc.add_feature(feature(block), Some(name)).unwrap();
    doc.feature_mut(id).unwrap().body_names = vec![name.into()];
    id
}

/// Evaluates `doc` with the run-on search forced to fail at `site` (none when 0): the error of
/// feature `id`, and each body's volume.
fn evaluated_refusing(doc: &Document, id: u64, site: u8) -> (Option<String>, Vec<(String, f64)>) {
    let mut model = Model::new();
    REFUSE_SITE.with(|r| r.set(site));
    model.evaluate(doc);
    REFUSE_SITE.with(|r| r.set(0));
    let error = model.result(id).unwrap().error.clone();
    let state = model.state();
    let volumes = state.bodies.iter().map(|b| (b.name.clone(), kernel::measure(&b.body).unwrap().volume)).collect();
    (error, volumes)
}

fn volume_of(volumes: &[(String, f64)], name: &str) -> f64 {
    volumes.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no body {name}")).1
}

/// A wall standing on a plate beside a hole's start reaches into the run-on, as in the test
/// above. When the kernel can't intersect the wall with the run-on's column, the wall can't be
/// told from the part the hole is to leave alone; it used to be left unprotected and the tool cut
/// a pocket in it. Now the hole is refused, naming the cause, and the plate and wall keep their
/// volumes. Built normally the hole drills the plate and the wall stays 20 x 100 x 10.
#[test]
fn a_failed_run_on_intersect_refuses_the_hole_and_leaves_every_body_unchanged() {
    let mut doc = Document::new("run on intersect");
    add_box(&mut doc, "Plate", [0.0, 0.0, 0.0], ["100", "100", "10"]);
    add_box(&mut doc, "Wall", [51.0, 0.0, 10.0], ["20", "100", "10"]);
    let hole = serde_json::json!({"type": "hole", "position": [50, 50, 10], "direction": [0, 0, -1], "diameter": "4", "depth": "5"});
    let id = doc.add_feature(feature(hole), Some("Hole")).unwrap();
    let (error, volumes) = evaluated_refusing(&doc, id, 0);
    assert_eq!(error, None);
    assert!((volume_of(&volumes, "Wall") - 20_000.0).abs() < 1e-6, "{volumes:?}");
    assert!(volume_of(&volumes, "Plate") < 100_000.0 - 4.0 * std::f64::consts::PI * 5.0 + 1e-6, "{volumes:?}");
    let (error, volumes) = evaluated_refusing(&doc, id, RUN_ON_INTERSECT);
    let error = error.unwrap_or_default();
    assert!(
        error.contains("can't leave out the material over its start")
            && error.contains("what of Wall lies")
            && error.contains("refused for the test"),
        "{error}"
    );
    assert!((volume_of(&volumes, "Wall") - 20_000.0).abs() < 1e-6, "{volumes:?}");
    assert!((volume_of(&volumes, "Plate") - 100_000.0).abs() < 1e-6, "{volumes:?}");
}

/// A plate with a hole drilled 10 degrees off square: the entry's own rise (the face standing
/// above the slanted start plane) touches the start, so its lump is checked for material over the
/// rise. With the test standing in a re-entry there and the kernel unable to cut the column over
/// the rise out of the lump, the hole is refused, naming the cause, with the plate's volume
/// unchanged; it used to go on to the re-entry height with that material left in the run-on's
/// way. Built normally the hole drills the plate.
#[test]
fn a_failed_upper_column_refuses_the_hole_and_leaves_the_part_unchanged() {
    let mut doc = Document::new("upper column");
    add_box(&mut doc, "Part", [0.0, 0.0, 0.0], ["100", "100", "10"]);
    let (sin, cos) = 10f64.to_radians().det_sin_cos();
    let hole = serde_json::json!({"type": "hole", "position": [50, 50, 10], "direction": [sin, 0, -cos], "diameter": "4", "depth": "5"});
    let id = doc.add_feature(feature(hole), Some("Hole")).unwrap();
    let (error, volumes) = evaluated_refusing(&doc, id, 0);
    assert_eq!(error, None);
    assert!(volume_of(&volumes, "Part") < 100_000.0 - 1.0, "{volumes:?}");
    let (error, volumes) = evaluated_refusing(&doc, id, RUN_ON_UPPER);
    let error = error.unwrap_or_default();
    assert!(
        error.contains("can't leave out the material over its start")
            && error.contains("what of Part lies")
            && error.contains("refused for the test"),
        "{error}"
    );
    assert!((volume_of(&volumes, "Part") - 100_000.0).abs() < 1e-6, "{volumes:?}");
}

/// A through hole with a far-side counterbore, under which a wall hangs against the plate's
/// underside inside the seat's run-on. With no frame to place the far face in, the wall can't be
/// left out of the seat's tools: the hole is refused, naming the cause, and both bodies keep their
/// volumes; it used to keep the tools whole and cut a pocket in the wall. Built normally the wall
/// stays whole.
#[test]
fn a_far_seat_with_no_frame_refuses_the_hole_and_leaves_every_body_unchanged() {
    let mut doc = Document::new("far plane");
    add_box(&mut doc, "Plate", [0.0, 0.0, 0.0], ["100", "100", "10"]);
    add_box(&mut doc, "Wall", [51.0, 0.0, -10.0], ["20", "100", "10"]);
    let hole = serde_json::json!({
        "type": "hole", "position": [50, 50, 10], "direction": [0, 0, -1], "diameter": "4", "depth": "10",
        "far": {"type": "counterbore", "cb_diameter": "6", "cb_depth": "3"}
    });
    let id = doc.add_feature(feature(hole), Some("Hole")).unwrap();
    let (error, volumes) = evaluated_refusing(&doc, id, 0);
    assert_eq!(error, None);
    assert!((volume_of(&volumes, "Wall") - 20_000.0).abs() < 1e-6, "{volumes:?}");
    assert!(volume_of(&volumes, "Plate") < 100_000.0 - 1.0, "{volumes:?}");
    let (error, volumes) = evaluated_refusing(&doc, id, FAR_PLANE);
    let error = error.unwrap_or_default();
    assert!(error.contains("can't leave out the material over its far side"), "{error}");
    assert!((volume_of(&volumes, "Wall") - 20_000.0).abs() < 1e-6, "{volumes:?}");
    assert!((volume_of(&volumes, "Plate") - 100_000.0).abs() < 1e-6, "{volumes:?}");
}

#[test]
fn face_decisions_use_the_cylinder_instead_of_its_display_facets() {
    let body = kernel::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let mut state = ModelState::default();
    let p = Vec3::new(10.0, 0.0, 10.0);
    for chord in [1.0, 0.01] {
        let b = ModelBody::new("Cylinder".into(), body.clone(), 0);
        b.mesh.set(Arc::new(body.mesh(&kernel::MeshTolerance::chord(chord)).unwrap())).unwrap();
        state.bodies = vec![b];
        // The point is at radius 10; the cylinder radius is 5, so the wall is exactly 5 away.
        // Both caps are 10 away. At the seam, the inscribed facets have normals tilted
        // away from X by half their angular span. Changing the chord changes those
        // normals, whereas the exact closest point (5, 0, 10) always has normal X.
        let near = faces_near(&state, p, 5.0, &[]);
        assert_eq!(near.len(), 1);
        // Both are worked out in floating point at sizes of about 20: 1e-12 is far above their
        // rounding and far below the tilt of a display facet (about 0.6 rad at chord 1).
        assert!((near[0].0 - 5.0).abs() < 1e-12, "{}", near[0].0);
        assert!(near[0].3.dist(Vec3::X) < 1e-12, "{:?}", near[0].3);
        let b = &state.bodies[0];
        // Analytically sqrt(5² + 0²) - 5 = 0. The closest-point surface
        // evaluation and subtraction are floating point, so bit-exact zero is
        // not required. Allow 16 machine epsilons at the largest coordinate
        // scale (20 mm): 7.11e-14 mm, far below the pick tolerance.
        let (distance, face) = nearest_object_face(b, Vec3::new(5.0, 0.0, 10.0), None).unwrap();
        assert_eq!(face, near[0].2 as usize);
        assert!((0.0..=16.0 * f64::EPSILON * 20.0).contains(&distance), "distance {distance}");
        // Starting on the top cap, the ray passes that cap and reaches the bottom
        // exactly 20 below it, even when solid ray firing refuses the boundary start.
        let hit = ray_face(b, Vec3::new(0.0, 0.0, 20.0), -Vec3::Z).unwrap();
        assert!((hit.0 - 20.0).abs() < 1e-12, "{}", hit.0);
    }
}

#[test]
fn hole_reference_frame_ignores_display_tessellation() {
    let mut doc = Document::new("exact reference frame");
    doc.add_feature(feature(serde_json::json!({"type": "box", "corner": [0, 0, 0], "length": "20", "width": "16", "height": "10"})), Some("Plate"))
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let mut state = (*model.state()).clone();
    let at = Vec3::new(4.0, 6.0, 10.0);
    let references = [(Vec3::new(10.0, 0.0, 10.0), None), (Vec3::new(0.0, 8.0, 10.0), None)];
    // The top is z = 10; the two reference lines are y = 0 and x = 0, with
    // material in their positive half-planes. Thus (4, 6, 10) has distances
    // exactly [6, 4], and distances [3, 2] place the centre at (2, 3, 10).
    // An empty display tessellation has no edge polylines or triangles: the old
    // mesh search fails, whereas the exact frame must equal the ordinary one.
    let ordinary = crate::hole_reference::reference_frame(&state, at, -Vec3::Z, &references, true).unwrap();
    for body in &mut state.bodies {
        body.mesh = Arc::new(OnceLock::new());
        body.mesh.set(Arc::new(Mesh::default())).unwrap();
    }
    let exact = crate::hole_reference::reference_frame(&state, at, -Vec3::Z, &references, true).unwrap();
    assert_eq!(exact, ordinary);
    assert_eq!(exact.normal, Vec3::Z);
    assert_eq!(exact.distances(at), vec![6.0, 4.0]);
    assert_eq!(exact.place(at, &[3.0, 2.0]).unwrap(), Vec3::new(2.0, 3.0, 10.0));
}

#[test]
fn hole_reference_frame_straight_spline_on_loft() {
    let outline = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 16.0), Vec2::new(0.0, 16.0)]);
    let top = Plane { origin: Vec3::new(0.0, 0.0, 10.0), ..Plane::XY };
    let body = crate::kernel::loft(&[(Plane::XY, outline.clone()), (top, outline)]).unwrap();
    let pick = Vec3::new(0.0, 0.0, 5.0);
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Loft".into(), body, 1));
    // The loft joins the corners with straight splines, which count as straight edges.
    // On x=0 the vertical reference is y=0, so the distance is 6 mm.
    let at = Vec3::new(0.0, 6.0, 5.0);
    let frame = crate::hole_reference::reference_frame(&state, at, Vec3::X, &[(pick, None)], false).unwrap();
    assert_eq!(frame.distances(at), vec![6.0]);
    assert_eq!(frame.place(at, &[3.0]).unwrap(), Vec3::new(0.0, 3.0, 5.0));
}

#[test]
fn hole_reference_frame_d_plate_stored_pick() {
    use crate::kernel::profiles::{ProfileCurve, extrude_curves};
    let body = extrude_curves(
        &[
            ProfileCurve::Line { start: [-10.0, 0.0, 0.0], end: [10.0, 0.0, 0.0] },
            ProfileCurve::Arc {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 10.0,
                start: 0.0,
                end: std::f64::consts::PI,
            },
        ],
        [0.0, 0.0, 1.0],
        1.0,
        true,
    )
    .unwrap();
    let mut state = ModelState::default();
    state.bodies.push(ModelBody::new("Plate".into(), body, 1));
    // At y=4.989 the diameter is 4.989 mm away, the arc 5.011 mm.
    // The diameter must win; placing 3 mm from it keeps x=0 and z=1.
    let at = Vec3::new(0.0, 4.989, 1.0);
    let frame = crate::hole_reference::reference_frame(&state, at, -Vec3::Z, &[(at, None)], false).unwrap();
    assert_eq!(frame.distances(at), vec![4.989]);
    let placed = frame.place(at, &[3.0]).unwrap();
    assert!(placed.dist(Vec3::new(0.0, 3.0, 1.0)) < 1e-12, "{placed:?}");
}

/// A design of `n` plates 10 × 10 × 4, one every 30 mm along x from the origin, inside the box of
/// one large block that is first in the model.
fn plates_in_a_block(n: u32) -> ModelState {
    let mut state = ModelState::default();
    let block = kernel::box_solid(Vec3::new(-2000.0, -2000.0, -2000.0), Vec3::new(2000.0, 2000.0, 2000.0)).unwrap();
    state.bodies.push(ModelBody::new("Block".into(), block, 0));
    for k in 0..n {
        let x = 30.0 * f64::from(k);
        let plate = kernel::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, 4.0)).unwrap();
        state.bodies.push(ModelBody::new(format!("Plate {k}"), plate, 0));
    }
    state
}

#[test]
fn hole_reference_frame_measures_only_the_faces_at_the_hole() {
    // The hole is 3 from the edge x = 90 and 6 from the edge y = 0, on the top of the fourth
    // plate. Three questions ask for the nearest face there (which body is it, does another
    // tie with it, which of its faces), and the top alone answers each, whatever else the
    // design holds. Every face of every body was measured before (#39304): 6 × 21 + 6 and
    // 6 × 41 + 6 here.
    let at = Vec3::new(93.0, 6.0, 4.0);
    let edges = [(Vec3::new(90.0, 5.0, 4.0), None), (Vec3::new(95.0, 0.0, 4.0), None)];
    for n in [20, 40] {
        let state = plates_in_a_block(n);
        let mut frame = None;
        let work = cost_tests::counted(|| frame = crate::hole_reference::reference_frame(&state, at, -Vec3::Z, &edges, true).ok());
        let frame = frame.unwrap();
        assert_eq!(frame.body, "Plate 3");
        assert_eq!(frame.normal, Vec3::Z);
        let d = frame.distances(at);
        assert!(d.len() == 2 && (d[0] - 3.0).abs() < 1e-9 && (d[1] - 6.0).abs() < 1e-9, "{d:?}");
        assert_eq!(work.faces_alone, 3, "{n} plates");
    }
}

#[test]
fn hole_reference_frame_off_every_surface_takes_the_nearest_body() {
    // 1 above the top of the fourth plate, and more than 1900 inside every face of the block.
    let state = plates_in_a_block(6);
    let at = Vec3::new(93.0, 6.0, 5.0);
    let frame = crate::hole_reference::reference_frame(&state, at, -Vec3::Z, &[(Vec3::new(90.0, 5.0, 4.0), None)], true).unwrap();
    assert_eq!(frame.body, "Plate 3");
    let d = frame.distances(at);
    assert!(d.len() == 1 && (d[0] - 3.0).abs() < 1e-9, "{d:?}");
}

#[test]
fn hole_reference_frame_on_touching_parts_takes_the_one_with_the_edge() {
    // Two plates with flush tops touch at x = 10, and the hole is on that line: both are 0 away.
    // The edge x = 20 is the second one's alone, the edge x = 0 the first one's.
    let mut state = ModelState::default();
    for (name, x) in [("Left", 0.0), ("Right", 10.0)] {
        let plate = kernel::box_solid(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, 4.0)).unwrap();
        state.bodies.push(ModelBody::new(name.into(), plate, 0));
    }
    let at = Vec3::new(10.0, 6.0, 4.0);
    for (x, body) in [(20.0, "Right"), (0.0, "Left")] {
        let frame = crate::hole_reference::reference_frame(&state, at, -Vec3::Z, &[(Vec3::new(x, 5.0, 4.0), None)], true).unwrap();
        assert_eq!(frame.body, body);
        let d = frame.distances(at);
        assert!(d.len() == 1 && (d[0] - 10.0).abs() < 1e-9, "{d:?}");
    }
}

#[test]
fn hole_reference_frame_preserves_stop() {
    let mut doc = Document::new("stopped reference frame");
    doc.add_feature(feature(serde_json::json!({"type": "box", "corner": [0, 0, 0], "length": "20", "width": "16", "height": "10"})), Some("Plate"))
        .unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let stop = crate::kernel::Stop::new();
    stop.stop();
    let result = stop.within(|| {
        crate::hole_reference::reference_frame(&model.state(), Vec3::new(4.0, 6.0, 10.0), -Vec3::Z, &[(Vec3::new(10.0, 0.0, 10.0), None)], true)
    });
    assert!(matches!(result, Err(crate::DocError::Kernel(crate::kernel::KernelError::Stopped(_)))));
}

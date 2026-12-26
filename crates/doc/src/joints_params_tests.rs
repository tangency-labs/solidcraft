//! One evaluation of the design's parameters shared by every origin of a pass, not one for each
//! plane or axis origin (#27945). The "before" is a pass that gives each origin its own `Params`
//! (one `param_values()` for each origin that names a plane or a geometry axis); the "after" is
//! one `Params` for all of them, as `build` and the origin resolvers now do.

use super::*;
use crate::construct::GeoRef;

fn doc_with_params() -> Document {
    let mut doc = Document::default();
    doc.set_param("w", "7 mm", None, None).unwrap();
    doc.set_param("k", "2.5 mm", None, None).unwrap();
    doc
}

/// The origins an assembly's sides give: plane and axis origins, some naming a parameter.
fn origins(seed: u64, n: usize) -> Vec<JointOrigin> {
    let mut s = seed;
    let mut next = move || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (s >> 33) as f64 / (1u64 << 31) as f64
    };
    let names = ["XY", "XZ", "YZ"];
    let mut out = Vec::new();
    for i in 0..n {
        let pick = if next() < 0.5 {
            None
        } else {
            let mut c = [(next() - 0.5) * 200.0, (next() - 0.5) * 200.0, (next() - 0.5) * 200.0];
            match i % 9 {
                3 => c[0] = f64::NAN,
                5 => c[1] = f64::INFINITY,
                7 => c[2] = 1e300,
                _ => {}
            }
            Some(Vec3::new(c[0], c[1], c[2]))
        };
        let base = || Box::new(PlaneRef::Origin { name: names[i % 3].into() });
        let snap = match i % 6 {
            0 => Snap::Plane { plane: base(), pick, x: None },
            1 => Snap::Plane { plane: Box::new(PlaneRef::Offset { base: base(), distance: "w + k".into() }), pick, x: None },
            2 => Snap::Plane { plane: Box::new(PlaneRef::Offset { base: base(), distance: "w * 3".into() }), pick, x: None },
            // A parameter that is gone: the same error as before.
            3 => Snap::Plane { plane: Box::new(PlaneRef::Offset { base: base(), distance: "gone".into() }), pick, x: None },
            4 => Snap::Axis { axis: Box::new(AxisRef::geo(GeoRef::World { axis: ["X", "Y", "Z"][i % 3].into() })), pick, x: None },
            _ => Snap::Axis { axis: Box::new(AxisRef::geo(GeoRef::World { axis: "Q".into() })), pick, x: None },
        };
        out.push(JointOrigin::new(0, snap));
    }
    out
}

fn on_part(doc: &Document, st: &ModelState, o: &JointOrigin, params: &Params) -> Result<Mat> {
    resolve_on_part_with(doc, st, o, &|comp| component_bodies(doc, st, comp), params)
}

fn same(a: &Result<Mat>, b: &Result<Mat>) -> bool {
    match (a, b) {
        (Ok(a), Ok(b)) => a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| x.to_bits() == y.to_bits()),
        (Err(a), Err(b)) => a.to_string() == b.to_string(),
        _ => false,
    }
}

fn counts() -> (usize, usize) {
    (PARAM_USES.with(|n| n.get()), PARAM_EVALS.with(|n| n.get()))
}

fn reset() {
    PARAM_USES.with(|n| n.set(0));
    PARAM_EVALS.with(|n| n.set(0));
}

/// Resolves `list` the old way (an own `Params` for each) and the new way (one for all); the
/// frames and the errors must be the same to the bit. Returns the counts of each.
fn both_ways(doc: &Document, list: &[JointOrigin]) -> ((usize, usize), (usize, usize)) {
    let st = ModelState::default();
    reset();
    let old: Vec<_> = list.iter().map(|o| on_part(doc, &st, o, &Params::new(doc))).collect();
    let before = counts();
    reset();
    let shared = Params::new(doc);
    let new: Vec<_> = list.iter().map(|o| on_part(doc, &st, o, &shared)).collect();
    let after = counts();
    for (i, (a, b)) in old.iter().zip(&new).enumerate() {
        assert!(same(a, b), "origin {i} ({:?}): {a:?} against {b:?}", list[i].snap);
    }
    // The public resolvers (a `Params` of their own for one origin) give the same frames too.
    for (o, b) in list.iter().zip(&new) {
        assert!(same(&resolve_origin(doc, &st, o), b), "{:?}", o.snap);
    }
    (before, after)
}

#[test]
fn shared_parameter_values_give_the_frames_of_one_evaluation_each() {
    let doc = doc_with_params();
    for seed in [1, 2, 3, 0xC0FFEE, 99] {
        let list = origins(seed, 60);
        let (before, after) = both_ways(&doc, &list);
        assert!(after.0 > 0 && before.0 == after.0, "the same asks: {before:?} {after:?}");
        assert_eq!(after.1, 1, "one evaluation for the pass");
        assert_eq!(before.1, before.0, "one evaluation for each ask before");
    }
}

#[test]
fn the_axis_of_a_geometry_reference_reads_the_shared_values() {
    let doc = doc_with_params();
    let st = ModelState::default();
    let axis = AxisRef::geo(GeoRef::World { axis: "Y".into() });
    reset();
    let params = Params::new(&doc);
    let a = axis_ref(&doc, &st, 0, (0, &[]), &axis, &params).unwrap();
    let b = axis_ref(&doc, &st, 0, (0, &[]), &axis, &params).unwrap();
    assert_eq!(a, b);
    assert_eq!(counts().1, 1, "one evaluation for both");
    // The public resolver gives the same axis from a `Params` of its own.
    assert_eq!(a, resolve_axis_ref(&doc, &st, 0, &axis).unwrap());
    assert_eq!(counts().1, 2);
}

#[test]
fn the_values_are_those_of_the_document_and_follow_it_for_a_new_pass() {
    let mut doc = doc_with_params();
    let plane = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "w".into() };
    let o = JointOrigin::new(0, Snap::Plane { plane: Box::new(plane), pick: None, x: None });
    let st = ModelState::default();
    let at = |doc: &Document| resolve_origin(doc, &st, &o).unwrap()[3][2];
    assert_eq!(at(&doc), 7.0);
    // A change of the design is a new `Params` (the old one borrows the document).
    doc.set_param("w", "9 mm", None, None).unwrap();
    assert_eq!(at(&doc), 9.0);
    let (vals, _) = doc.param_values();
    assert_eq!(&vals, Params::new(&doc).values());
}

#[test]
fn the_evaluations_fall_by_the_number_of_origins() {
    let doc = doc_with_params();
    let list = origins(7, 600);
    let (before, after) = both_ways(&doc, &list);
    assert_eq!(after.1, 1);
    assert!(before.1 >= 100 * after.1, "{before:?} {after:?}");
}

/// The counts before and after, on a pass of 600 plane and axis origins:
/// `cargo test -p solidcraft-doc --lib joints::params_tests::bench -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_param_evaluations_for_a_pass() {
    let doc = doc_with_params();
    println!("| Scenario | Before | After | Speedup |\n|---|---|---|---|");
    for n in [10usize, 60, 600] {
        let (before, after) = both_ways(&doc, &origins(11, n));
        println!("| {n} plane/axis origins, evaluations of the parameters | {} | {} | x{:.0} |", before.1, after.1, before.1 as f64 / after.1 as f64);
    }
}

//! #41462: a blind hole that ends where its flat end touches a bore, whose wall ends a hair past the touch.

use super::*;

/// The volume, and the faces, edges and vertices of the one body.
fn measured(s: &mut Session) -> (f64, [u64; 3]) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{m}");
    let count = |of: &str| bodies[0][of].as_u64().unwrap();
    (bodies[0]["volume_mm3"].as_f64().unwrap(), ["faces", "edges", "vertices"].map(count))
}

/// The cut part's faces, edges and vertices by hand, seams that part nothing left out: the block's 6, 12 and
/// 8; the lip's 3 sides above the hole and below it, the bore's wall, the flat end in two and the hole's
/// wall, 10 faces; round the bore and the lip 4 edges at each end of the block and at each end of the hole's
/// opening, 8 lines along the bore, an arc and a line round each part of the flat end and the hole's circle in
/// the block's side, 29 edges; and 4 corners at each of the four ends, the touch above and below and one on the
/// circle, 19 vertices. The hole's wall runs all round, so its seam from the circle to the bore counts: it is an edge
/// and parts one, 2 edges and a vertex.
const CUT: [u64; 3] = [16, 43, 28];

/// The part without the hole: the block's 6, 12 and 8, the bore's wall and the lip's 3 sides, their 4 lines
/// along the bore, and 4 edges and 4 corners at each end.
const WHOLE: [u64; 3] = [10, 24, 16];

/// A block 40 x 40 x 60 mm with a bore of radius 8 along z, a lip in the bore that ends its wall at
/// y = `d`, and a hole of radius 9 along x that ends at x = 8. All of it `scale` times as large but `d`.
/// The volumes are integrated over the hole's width, without the kernel. Those whose `d` lies from 0.01
/// to where the wall's end is 2e-5 from the hole's flat end were refused; the others built.
#[test]
fn a_hole_that_touches_a_bore_a_hair_before_its_wall_ends_is_cut() {
    for (scale, d, want) in [
        (1.0, 0.0099, 80_150.704_617),
        (1.0, 0.01, 80_150.699_577),
        (1.0, 0.0125, 80_150.573_578),
        (1.0, 0.0175, 80_150.321_581),
        (1.0, 0.018, 80_150.296_381),
        (0.5, 0.0105, 10_018.768_148),
        (2.0, 0.0245, 641_204.689_422),
    ] {
        let at = |v: [f64; 3]| v.map(|x| x * scale);
        let long = |x: f64| x * scale;
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"corner": at([-20.0, -20.0, -30.0]), "length": long(40.0), "width": long(40.0), "height": long(60.0), "body_name": "B"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": at([0.0, 0.0, -60.0]), "axis": [0, 0, 1], "radius": long(8.0), "height": long(120.0), "operation": "cut", "targets": ["B"]}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [long(6.8), d, long(-30.0)], "length": long(2.2), "width": long(3.0) - d, "height": long(60.0), "operation": "join", "targets": ["B"]}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": at([-21.0, 0.0, 0.0]), "axis": [1, 0, 0], "radius": long(9.0), "height": long(29.0), "operation": "cut", "targets": ["B"]}),
        );
        let (got, counts) = measured(&mut s);
        assert!(rel(got, want) < 1e-8, "{scale} times, {d}: {got} against {want}");
        assert_eq!(counts, CUT, "{scale} times, {d}");
    }
}

/// `hole-touches-bore-refused-0.74.0.sc`: the part above at 0.0125, whose hole 0.74.0 refused; saved so
/// (`solidcraft-cli run --save --allow-errors`), without the hole. It opens as saved; the hole is now
/// cut and shown so, naming the Drill that builds now; Undo gives the saved body, kept beside the
/// timeline, and Redo the cut one again.
#[test]
fn a_hole_refused_by_0_74_0_is_cut_when_opened_and_keeps_the_saved_body() {
    let error = |s: &Session| {
        let id = s.doc.find_feature("Drill").unwrap().id;
        s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
    };
    let holds = |s: &mut Session, want: f64, counts: [u64; 3]| {
        let (got, has) = measured(s);
        assert!(rel(got, want) < 1e-8, "{got} against {want}");
        assert_eq!(has, counts);
    };
    let without = 84_116.883_884;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hole-touches-bore-refused-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = error(&s);
    assert!(refused.as_deref().is_some_and(|e| e.contains("keeps faces that bound no material")), "0.74.0 refused it: {refused:?}");
    holds(&mut s, without, WHOLE);
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(error(&s), None, "the hole is cut now");
    holds(&mut s, 80_150.573_578, CUT);
    crate::tests::rebuilt_then_undone(&mut s, &said, "B");
    assert!(s.doc.find_feature("B Saved Model").is_some(), "{said}");
    holds(&mut s, without, WHOLE);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(error(&s), None);
    holds(&mut s, 80_150.573_578, CUT);
}

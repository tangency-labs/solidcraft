//! Bodies into SMLib through their schema 4 records: the kernel's primitives keep their analytic
//! volume.
use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcore_record::Vec3;

use crate::{Body, box_solid, cylinder, sphere, torus};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// The body's SMLib volume, and whether SMLib finds it a manifold solid.
fn in_smlib(body: &Body) -> Result<(f64, bool), String> {
    let s = super::smlib_body(body).map_err(|e| e.to_string())?;
    Ok((s.volume(1e-7).map_err(|e| e.to_string())?, s.is_manifold_solid().unwrap_or(false)))
}

#[test]
fn primitives_keep_their_analytic_volume() {
    let (got, solid) = in_smlib(&box_solid(v(0., 0., 0.), v(10., 20., 30.)).unwrap()).unwrap();
    assert!(solid && (got - 6000.0).abs() <= 1e-9 * 6000.0, "box: SMLib volume {got}, manifold {solid}");
    let (got, solid) = in_smlib(&cylinder(v(1., 2., 3.), v(0., 0., 1.), 5.0, 10.0).unwrap()).unwrap();
    assert!(solid && (got - 250.0 * PI).abs() <= 1e-6 * 250.0 * PI, "cylinder: SMLib volume {got}, manifold {solid}");
    let (got, solid) = in_smlib(&cylinder(v(0., 0., 0.), v(1., 1., 1.), 2.0, 7.0).unwrap()).unwrap();
    assert!(solid && (got - 28.0 * PI).abs() <= 1e-6 * 28.0 * PI, "tilted cylinder: SMLib volume {got}, manifold {solid}");
}

/// Numbering an operand for a mirror or boolean works from its trusted import even at
/// a cylinder seam, where a canonical export can start its edge walk elsewhere.
#[test]
fn numbering_a_cylinder_operand_needs_no_geometry_export() {
    use solidcraft_smlib::trace::{Event, Run};

    let cylinder = cylinder(v(1., 2., 3.), Vec3::Z, 5., 10.).unwrap();
    let trace = Run::new();
    let (copy, order) = trace.within(|| super::smlib_body_ordered(&cylinder)).unwrap();
    let events = trace.take();
    assert_eq!(events.iter().filter(|e| matches!(e, Event::Call { op: "copy", .. })).count(), 1);
    assert!(!events.iter().any(|e| matches!(e, Event::Export { .. })));

    // Independently walk the copy's topology through its export and compare every index.
    let measured = super::numbering(cylinder.record(), &copy).unwrap();
    let known = order.unwrap();
    let index = |to: &[usize], i: usize| if to.is_empty() { i } else { to[i] };
    for (a, b, n) in [(&known.faces, &measured.faces, cylinder.face_count()), (&known.edges, &measured.edges, cylinder.edge_count())] {
        assert!((0..n).all(|i| index(a, i) == index(b, i)));
    }
    assert_eq!(known.pieces, measured.pieces);
}

/// Ordinary booleans tag the shared imported form. Its numbering must match a full
/// topology walk even when a previous boolean has introduced inner loops and seams.
#[test]
fn a_shared_boolean_operand_keeps_its_record_order_without_an_export() {
    use solidcraft_smlib::trace::{Event, Run};

    let block = box_solid(v(-6., -6., 0.), v(6., 6., 4.)).unwrap();
    let tool = cylinder(v(0., 0., -1.), Vec3::Z, 2., 6.).unwrap();
    let drilled = crate::boolean(&block, &tool, crate::BoolOp::Cut).unwrap().unwrap();
    for body in [&tool, &drilled] {
        let cached = body.smlib().unwrap();
        let trace = Run::new();
        let (operand, known) = trace.within(|| super::smlib_operand_ordered(body)).unwrap();
        assert!(std::sync::Arc::ptr_eq(&cached, &operand));
        assert!(!trace.take().iter().any(|e| matches!(e, Event::Export { .. } | Event::Call { op: "copy", .. })));

        // Run the old lookup on a disposable copy. An export can add missing trims.
        let measured = super::numbering(body.record(), &operand.try_clone().unwrap()).unwrap();
        let known = known.unwrap();
        let index = |to: &[usize], i: usize| if to.is_empty() { i } else { to[i] };
        for (a, b, n) in [(&known.faces, &measured.faces, body.face_count()), (&known.edges, &measured.edges, body.edge_count())] {
            assert!((0..n).all(|i| index(a, i) == index(b, i)));
        }
        assert_eq!(known.pieces, measured.pieces);
    }
}

/// Truck holds spheres and tori as revolutions (`PlacedRevolution`): SMLib gets them as its
/// analytic sphere and torus, faces turned over where the revolution's normal points inward.
#[test]
fn revolutions_keep_their_analytic_volume() {
    let cases = [
        ("sphere", sphere(v(1., 2., 3.), 5.0).unwrap(), 4.0 / 3.0 * PI * 125.0),
        ("torus", torus(v(0., 0., 0.), 10.0, 2.0).unwrap(), 2.0 * PI * PI * 10.0 * 4.0),
    ];
    for (name, body, exact) in cases {
        let s = super::smlib_body(&body).unwrap_or_else(|e| panic!("{name}: {e}"));
        let check = s.check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{name}: {check}");
        let got = s.volume(1e-7).unwrap();
        assert!(s.is_manifold_solid().unwrap_or(false) && (got - exact).abs() <= 1e-6 * exact, "{name}: SMLib volume {got}, exact {exact}");
    }
}

/// A body SMLib made (analytic faces) comes back as a record and goes into SMLib again as the
/// same analytic faces: a second boolean on a first one's result.
#[test]
fn smlib_results_go_back_into_smlib() {
    for (name, body, exact) in [
        ("cylinder", cylinder(v(1., 2., 3.), v(0., 0., 1.), 5.0, 10.0).unwrap(), 250.0 * PI),
        ("sphere", sphere(v(0., 0., 0.), 3.0).unwrap(), 36.0 * PI),
    ] {
        let first = super::smlib_body(&body).unwrap();
        let back = super::body_from_smlib(&first).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = super::smlib_body(&back).unwrap_or_else(|e| panic!("{name}: {e}"));
        let check = again.check(solidcraft_smlib::CheckLevel::All).unwrap();
        assert!(check.is_valid(), "{name}: {check}");
        let got = again.volume(1e-7).unwrap();
        assert!((got - exact).abs() <= 1e-6 * exact, "{name}: SMLib volume {got}, exact {exact}");
    }
}

/// Extruded circles go into SMLib as its cylinder, so a boolean with one intersects a plane with
/// a cylinder, not with a spline. The record holds the wall as the cylinder it is (one face,
/// closed along its seam).
#[test]
fn extruded_circles_go_as_cylinders() {
    use solidcraft_smlib::flat;
    let body = cylinder(v(0., 50., -60.), v(0., 0., 1.), 40.0, 120.0).unwrap();
    let record = super::brep_record(&body).unwrap();
    let walls = record.faces.iter().filter(|f| matches!(f.surface, solidcore_record::brep::Surface::Cylinder { .. })).count();
    assert_eq!((walls, record.faces.len()), (1, 3));
    let arrays = solidcraft_smlib::import::arrays(&record, true).unwrap();
    let kinds = &arrays.ints[&flat::FACE_SURFACE_TYPE];
    assert!(kinds.iter().all(|k| *k == i64::from(flat::SURFACE_PLANE) || *k == i64::from(flat::SURFACE_CYLINDER)), "{kinds:?}");
    assert_eq!(kinds.iter().filter(|k| **k == i64::from(flat::SURFACE_CYLINDER)).count(), record.faces.len() - 2);
    // A box cut by it is a valid SMLib solid (as a spline it had edges 0.78 mm off its faces).
    let block = box_solid(v(-14., 0., -14.), v(14., 20., 14.)).unwrap();
    let r = super::smlib_body(&block).unwrap().boolean(&super::smlib_body(&body).unwrap(), solidcraft_smlib::BooleanOp::Subtract).unwrap().unwrap();
    let check = r.check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
}

/// A cavity cut out of a block: SMLib's result lists the cavity's faces on the void's side with
/// mixed orientations, and every one of them comes back.
#[test]
fn a_cavity_comes_back_from_smlib() {
    let block = box_solid(v(0., 0., 0.), v(40., 40., 40.)).unwrap();
    let cavity = box_solid(v(25., 25., 25.), v(30., 30., 30.)).unwrap();
    let r = super::smlib_body(&block).unwrap().boolean(&super::smlib_body(&cavity).unwrap(), solidcraft_smlib::BooleanOp::Subtract).unwrap().unwrap();
    let back = super::body_from_smlib(&r).unwrap();
    assert_eq!((back.shell_count(), back.face_count()), (2, 12));
    let got = super::smlib_body(&back).unwrap().volume(1e-7).unwrap();
    assert!((got - (64_000.0 - 125.0)).abs() < 1e-6, "{got}");
}

/// A square revolved off the axis through three quarters of a turn: its flat ends are planes
/// square to the axis (annular sectors), its walls cylinders.
#[test]
fn a_revolved_annulus_goes_with_its_flat_faces() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let square =
        Region2 { outer: Loop2::polygon(&[Vec2::new(4., 12.), Vec2::new(12., 12.), Vec2::new(12., 20.), Vec2::new(4., 20.)]), holes: vec![] };
    let plane = Plane { y: v(0., 0., 1.), ..Plane::XZ };
    let body = crate::revolve(&plane, &[square], Vec2::ZERO, Vec2::Y, 1.5 * PI).unwrap().pop().unwrap();
    let s = super::smlib_body(&body).unwrap();
    let check = s.check(solidcraft_smlib::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
    let exact = 0.75 * PI * (144.0 - 16.0) * 8.0;
    let got = s.volume(1e-7).unwrap();
    assert!((got - exact).abs() <= 1e-6 * exact, "SMLib volume {got}, exact {exact}");
}
/// A drill point (a cone ending in its apex) through SMLib and back measures as it went in.
#[test]
fn a_cone_apex_comes_back_measuring_as_it_went() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let r = 3.4;
    let h = r / (59f64.to_radians()).det_tan();
    let profile =
        Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 3.0 - h), Vec2::new(r, 3.0), Vec2::new(r, 16.0), Vec2::new(0.0, 16.0)]), holes: vec![] };
    let plane = Plane { origin: v(20.0, 15.0, 0.0), x: v(1., 0., 0.), y: v(0., 0., 1.) };
    let tool = crate::revolve(&plane, &[profile], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
    let back = super::body_from_smlib(&super::smlib_body(&tool).unwrap()).unwrap();
    let (m0, m1) = (crate::measure(&tool).unwrap(), crate::measure(&back).unwrap());
    assert!((m1.area - m0.area).abs() < 1e-5 * m0.area, "area {} -> {}", m0.area, m1.area);
    assert!((m1.volume - m0.volume).abs() < 1e-5 * m0.volume, "volume {} -> {}", m0.volume, m1.volume);
}

/// A revolved cap's dome comes back from SMLib as a rational spline closed around the axis,
/// bounded by its rim, its seam both ways and the pole; a ball centred on the dome near the seam
/// cuts a hole in it. Opened at the pole the outer loop spans v in [-1, 0] while the hole
/// projects into [0, 1]: the mesh covered the hole as well (+1694 mm³) until the hole is moved
/// a period to lie inside the outer loop (tangency-labs/solidcore#433).
#[test]
fn a_hole_in_a_dome_by_its_seam_measures_as_smlib_cuts_it() {
    use solidcraft_smlib::sweeps::Curve;
    let a0 = 6.9f64.det_atan2(26.0);
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], 0.0, a[1]], end: [b[0], 0.0, b[1]] };
    let profile = [
        line([0., 0.], [7., 0.]),
        line([7., 0.], [7., 20.]),
        line([7., 20.], [26., 39.]),
        Curve::Arc { center: [0., 0., 32.1], axis: [0., -1., 0.], reference: [1., 0., 0.], radius: 26.9, start: a0, end: PI / 2.0 },
        line([0., 59.], [0., 0.]),
    ];
    // Turned about -z, as the engine revolves the sketch (its normal is -y): the dome's v runs
    // clockwise seen from above, which puts the hole at v near 1.
    let revolved = solidcraft_smlib::Brep::revolve(&profile, [0.; 3], [0., 0., -1.], std::f64::consts::TAU, true).unwrap();
    let cap = super::smlib_body(&super::body_from_smlib(&revolved).unwrap()).unwrap();
    let ball = super::smlib_body(&sphere(v(17.38629136, 4.658642729, 52.090595805), 4.0).unwrap()).unwrap();
    let cut = cap.tagged(0).unwrap().boolean(&ball.tagged(1).unwrap(), solidcraft_smlib::BooleanOp::Subtract).unwrap().unwrap();
    // The cap less the lens of two spheres, radii 4 and 26.9 at 26.9 apart.
    let (big, small) = (26.9f64, 4.0f64);
    let cap_volume = PI * (49.0 * 20.0 + (26f64.det_powi(3) - 343.0) / 3.0 + big * big * 20.0 - (big.det_powi(3) - 6.9f64.det_powi(3)) / 3.0);
    let lens = PI * small.det_powi(2) * (8.0 * big * small - 3.0 * small * small) / (12.0 * big);
    let exact = cap_volume - lens;
    let got = cut.volume(1e-7).unwrap();
    assert!((got - exact).abs() <= 1e-6 * exact, "SMLib volume {got}, exact {exact}");
    let back = super::body_from_smlib(&cut).unwrap();
    let m = crate::measure(&back).unwrap();
    assert!((m.volume - exact).abs() <= 2e-4 * exact, "mesh volume {} ({}), exact {exact}", m.volume, m.measured_by);
}

/// The operations that tag their operand's SMLib form, each on a block of its own.
fn tagging_operations() -> [(&'static str, fn(&Body) -> crate::Result<Body>); 5] {
    [
        ("fillet", |b| crate::fillet(b, &[v(20., 0., 20.)], 3.0)),
        ("chamfer", |b| crate::chamfer(b, &[v(40., 15., 20.)], 2.0)),
        ("shell", |b| crate::shell(b, &[v(20., 15., 20.)], 2.0)),
        ("draft", |b| crate::draft(b, &[v(40., 15., 10.)], &solidcore_record::Plane::XY, Vec3::Z, 5f64.to_radians())),
        ("offset faces", |b| crate::offset_faces(b, &[v(20., 15., 20.)], 2.0)),
    ]
}

fn block() -> Body {
    box_solid(v(0., 0., 0.), v(40., 30., 20.)).unwrap()
}

/// `op` on a new block, traced: the SMLib copies made, the bodies tagged, and how many of
/// those were such a copy.
fn traced_copies(name: &str, op: fn(&Body) -> crate::Result<Body>) -> (usize, usize, usize) {
    use solidcraft_smlib::trace::{Event, Run};
    let body = block();
    let trace = Run::new();
    trace.within(|| op(&body)).unwrap_or_else(|e| panic!("{name}: {e}"));
    let events = trace.take();
    let copies: std::collections::BTreeSet<u64> = events
        .iter()
        .filter_map(|e| match e {
            Event::Call { op: "copy", outputs: Ok(made), .. } => Some(made.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let tagged: Vec<u64> = events
        .iter()
        .filter_map(|e| match e {
            Event::Call { op: "tagged", inputs, .. } => Some(inputs.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let tagged_copies = tagged.iter().filter(|i| copies.contains(i)).count();
    (copies.len(), tagged.len(), tagged_copies)
}

/// A fillet, chamfer, shell, draft or offset of faces tags the SMLib form the body keeps, as a
/// boolean does: the tag is a copy itself, so no other copy is made first.
#[test]
fn tagging_operations_tag_the_kept_form_without_copying_it_first() {
    for (name, op) in tagging_operations() {
        let (_, tagged, tagged_copies) = traced_copies(name, op);
        assert!(tagged > 0, "{name}: nothing tagged");
        assert_eq!(tagged_copies, 0, "{name}: a copy of the body's SMLib form was tagged");
    }
}

/// Tagging the form the body keeps gives, bit for bit, what tagging a copy of it gave: the
/// tagged body, what an operation builds on it, and that result's history.
#[test]
fn tagging_the_kept_form_matches_tagging_a_copy_of_it() {
    use solidcraft_smlib::Brep;
    fn outcome(r: solidcraft_smlib::Result<Brep>) -> String {
        match r {
            Err(e) => format!("error: {e}"),
            Ok(b) => {
                let raw = b.history().map(|h| format!("{h:?}")).unwrap_or_else(|e| format!("no history: {e}"));
                let native = b
                    .to_native_ordered()
                    .map(|(record, order)| format!("{} {order:?}", serde_json::to_string(&record).unwrap_or_else(|e| e.to_string())))
                    .unwrap_or_else(|e| format!("no export: {e}"));
                format!("{raw}\n{native}")
            }
        }
    }
    let plain = block();
    let tool = cylinder(v(20., 15., -1.), Vec3::Z, 5., 30.).unwrap();
    let drilled = crate::boolean(&plain, &tool, crate::BoolOp::Cut).unwrap().unwrap();
    let rounded = crate::fillet(&plain, &[v(20., 0., 20.)], 3.0).unwrap();
    let stretch = [[1.5, 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 0.5, 0.], [0., 0., 0., 1.]];
    let ops: [(&str, &dyn Fn(&Brep) -> solidcraft_smlib::Result<Brep>); 5] = [
        ("tag", &|b| b.try_clone()),
        ("chamfer", &|b| b.chamfer(&[[40., 15., 20.]], 0.5, 2.0)),
        ("offset", &|b| b.offset_faces_by_index(&[0], 1.5).map(|(moved, _)| moved)),
        ("shell", &|b| b.shell_faces(&[0], -2.0)),
        ("stretch", &|b| b.transformed(&stretch)),
    ];
    let mut built = 0;
    for (body_name, body) in [("block", &plain), ("drilled", &drilled), ("rounded", &rounded)] {
        let (copy, copy_order) = super::smlib_body_ordered(body).unwrap();
        let (kept, kept_order) = super::smlib_operand_ordered(body).unwrap();
        assert_eq!(copy_order, kept_order, "{body_name}");
        for (op_name, op) in &ops {
            let before = outcome(copy.tagged(0).and_then(|t| op(&t)));
            let after = outcome(kept.tagged(0).and_then(|t| op(&t)));
            built += usize::from(!before.starts_with("error: "));
            assert!(before == after, "{body_name} {op_name}: tagging the kept form builds something else");
        }
    }
    assert!(built >= 5, "only {built} operations built");
}

/// Measurement: the SMLib copies the tagging operations make on a block, and a digest of
/// what they build (`SMLIBCOPY` line).
#[test]
#[ignore = "measurement: cargo test -p solidcraft-kernel-solidcore --lib -- smlib_copy_measure --ignored --nocapture"]
fn smlib_copy_measure() {
    use std::hash::{Hash, Hasher};
    let (mut copies, mut tagged, mut tagged_copies) = (0, 0, 0);
    for (name, op) in tagging_operations() {
        let (c, t, tc) = traced_copies(name, op);
        copies += c;
        tagged += t;
        tagged_copies += tc;
    }
    // untraced: what the operations build, and how long they take
    let mut digest = std::hash::DefaultHasher::new();
    let rounds = 3;
    let start = std::time::Instant::now();
    for _ in 0..rounds {
        for (name, op) in tagging_operations() {
            let out = op(&block()).unwrap_or_else(|e| panic!("{name}: {e}"));
            serde_json::to_string(out.record()).unwrap().hash(&mut digest);
        }
    }
    let ms = start.elapsed().as_secs_f64() * 1e3;
    println!(
        "SMLIBCOPY ops={} copies={copies} tagged={tagged} tagged_copies={tagged_copies} digest={:016x} ms={ms:.1}",
        tagging_operations().len(),
        digest.finish()
    );
}

/// What `body`'s kept SMLib form exports to, read on a copy so the export leaves the form as it
/// was.
fn kept_export(body: &Body) -> String {
    let (kept, order) = super::smlib_operand_ordered(body).unwrap();
    let copy = kept.try_clone().unwrap();
    let (record, exported) = copy.to_native_ordered().map_err(|e| e.to_string()).unwrap();
    format!("{} {order:?} {exported:?}", serde_json::to_string(&record).unwrap())
}

/// A blend whose result SMLib's check refuses checks its input to name it on a copy of the body's
/// kept form, which it tagged and which every later operation shares: the copy is made after the
/// result is imported for its check, and the kept form stays as it was.
#[test]
fn a_blend_whose_result_check_refuses_leaves_the_kept_form_as_it_was() {
    use solidcraft_smlib::trace::{Event, Run};
    let mut record = box_solid(v(0., 0., 0.), v(10., 10., 10.)).unwrap().record().clone();
    // a corner moved off its three edges: SMLib's check refuses the body and what is made from it
    record.vertices[0].point[2] += 0.5;
    let bad = Body::from_record(record).unwrap();
    let kept = bad.smlib().unwrap();
    let before = kept_export(&bad);
    let edge = [v(10., 5., 10.)];
    let trace = Run::new();
    let (round, _) = trace.within(|| crate::validation::validating(crate::Validation::EachStep, || crate::fillet(&bad, &edge, 1.0)));
    let e = round.unwrap_err().to_string();
    assert!(e.contains("SMLib's check refuses the result (the input already fails it)"), "{e}");
    let events = trace.take();
    // the kept form, as the blend tagged it
    let tagged: Vec<u64> = events
        .iter()
        .filter_map(|e| match e {
            Event::Call { op: "tagged", inputs, .. } => Some(inputs.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!tagged.is_empty(), "nothing tagged");
    let first_tag = events.iter().position(|e| matches!(e, Event::Call { op: "tagged", .. })).unwrap();
    // the result imported for its check, after the tag
    let result_import = events
        .iter()
        .enumerate()
        .skip(first_tag)
        .find(|(_, e)| matches!(e, Event::Import { id, .. } if !tagged.contains(id)))
        .map(|(i, _)| i)
        .expect("the result was not imported for its check");
    let input_copied = events
        .iter()
        .skip(result_import)
        .any(|e| matches!(e, Event::Call { op: "copy", inputs, .. } if !inputs.is_empty() && inputs.iter().all(|i| tagged.contains(i))));
    assert!(input_copied, "the input was checked on the body's kept form, not on a copy of it");
    assert!(std::sync::Arc::ptr_eq(&kept, &bad.smlib().unwrap()), "the body keeps another SMLib form");
    assert!(kept_export(&bad) == before, "the refused fillet changed the body's kept SMLib form");
}

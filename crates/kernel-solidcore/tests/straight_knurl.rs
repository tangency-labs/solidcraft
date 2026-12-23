//! Existing-stock acceptance for the hybrid straight-groove operation.

use std::f64::consts::TAU;

use cad_geom::det::DetMath;
use kernel::history::{BodyHistory, Change, EdgeOrigin, FaceOrigin};
use kernel::knurl::{Algorithm, Knurled, Request, SideOfGroove, straight};
use kernel::{Body, BoolOp, FaceSurface, PointClass, boolean, cylinder};
use solidcore_record::Vec3;
use solidcraft_kernel_solidcore as kernel;

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn stock() -> kernel::Result<Body> {
    cylinder(Vec3::ZERO, Vec3::Z, 15.0, 28.0)
}

fn change(a: &Body, b: &Body, op: BoolOp) -> TestResult<Body> {
    Ok(boolean(a, b, op)?.ok_or("fixture Boolean was empty")?)
}

fn ask(radius: f64, n: u32) -> Request {
    Request { pitch: TAU * radius / f64::from(n), depth: 0.2, angle_deg: 90.0, offset: 4.0, length: 16.0, reverse: false }
}

fn wall(body: &Body, r: f64) -> TestResult<usize> {
    (0..body.face_count())
        .find(|&i| matches!(kernel::face_surface(body,i),Some(FaceSurface::Cylinder { radius,.. }) if (radius-r).abs()<1e-7))
        .ok_or_else(|| format!("fixture has no radius-{r} wall").into())
}

fn actual(body: &Body, radius: f64, request: Request, algorithm: Algorithm, count: u32) -> TestResult<Knurled> {
    let face = wall(body, radius)?;
    let result = straight(body, face, request)?;
    assert_eq!(result.algorithm, algorithm);
    assert_eq!(result.groove_count, count);
    assert_eq!(result.body.lumps()?.len(), 1);
    assert!(result.body.validity().is_empty());
    result.body.history().ok_or("missing stock history")?.check(&result.body, &[body])?;
    // Independent numerical integration of the radial area between the flank
    // (r sin(a) / sin(a-theta)) and the outer circle. No expected value comes
    // from the production planner or a measured body.
    let a = request.angle_deg.to_radians() / 2.0;
    let root = radius - request.depth;
    let mouth = a - (root / radius * a.det_sin()).det_asin();
    let dx = mouth / 4096.0;
    let area = (0..4096)
        .map(|i| {
            let flank = root * a.det_sin() / (a - (f64::from(i) + 0.5) * dx).det_sin();
            (radius * radius - flank * flank) * dx
        })
        .sum::<f64>();
    let expected = area * request.length * f64::from(count);
    let removed = body.volume_at(1e-8).ok_or("missing initial volume")? - result.body.volume_at(1e-8).ok_or("missing final volume")?;
    assert!((removed - expected).abs() < 1e-5, "removed {removed}, expected {expected}");
    for i in 0..count {
        for side in [SideOfGroove::FirstFlank, SideOfGroove::SecondFlank] {
            assert_eq!(result.groove_faces.iter().flatten().filter(|f| f.count == count && f.index == i && f.side == side).count(), 1);
        }
    }
    Ok(result)
}

fn preserved(before: &Body, after: &Body, radius: f64) -> TestResult {
    let original = wall(before, radius)?;
    preserved_face(before, after, original)
}

fn preserved_face(before: &Body, after: &Body, original: usize) -> TestResult {
    let expected = before.face_area(original)?.ok_or("original area")?;
    let history = after.history().ok_or("no exact history")?;
    let kept: Vec<_> = history
        .faces
        .iter()
        .enumerate()
        .filter(|(_, p)| p.change == Change::Kept && p.origins == [FaceOrigin::Face { operand: 0, face: original }])
        .collect();
    let [(id, _)] = kept.as_slice() else { return Err(format!("stock face {original} lost its unique kept lineage").into()) };
    let area = after.face_area(*id)?.ok_or("result area")?;
    assert!((area - expected).abs() < 1e-5);
    for original_edge in kernel::face_edge_indices(before, original) {
        let count = history
            .edges
            .iter()
            .filter(|e| e.faces.contains(id) && e.origins.contains(&EdgeOrigin::Edge { operand: 0, edge: original_edge }))
            .count();
        assert_eq!(count, 1, "stock edge {original_edge} lost its unique lineage on face {original}");
    }
    Ok(())
}

#[test]
fn a_cancelled_knurl_leaves_the_stock_unchanged() -> TestResult {
    struct Cancelled;
    impl kernel::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }

    let stock = stock()?;
    let face = wall(&stock, 15.0)?;
    let original = serde_json::to_vec(stock.record())?;
    let error =
        kernel::watch::watching(std::sync::Arc::new(Cancelled), || straight(&stock, face, ask(15.0, 20))).err().ok_or("expected cancellation")?;
    assert!(error.to_string().contains("knurl cancelled"), "{error}");
    assert_eq!(serde_json::to_vec(stock.record())?, original);
    Ok(())
}

#[test]
fn complete_cylinders_are_built_directly_and_tubes_keep_their_bore() -> TestResult {
    let stock = stock()?;
    actual(&stock, 15.0, ask(15.0, 20), Algorithm::Direct, 20)?;
    let reference = actual(&stock, 15.0, Request { length: 20.0, pitch: 1.0, depth: 0.3, ..ask(15.0, 94) }, Algorithm::Direct, 94)?;
    assert!((reference.effective_pitch - 1.0026359532733382).abs() < 1e-12);
    actual(&stock, 15.0, Request { offset: 0.0, length: 28.0, pitch: 1.0, depth: 0.3, ..ask(15.0, 94) }, Algorithm::Direct, 94)?;
    let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 12.0, 30.0)?;
    let tube = change(&stock, &bore, BoolOp::Cut)?;
    let result = actual(&tube, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    preserved(&tube, &result.body, 12.0)?;
    let full = actual(&tube, 15.0, Request { offset: 0.0, length: 28.0, ..ask(15.0, 20) }, Algorithm::CompoundCut, 20)?;
    preserved(&tube, &full.body, 12.0)?;
    let [a, b] = [body_class(&result.body, Vec3::new(11.9, 0.0, 10.0))?, body_class(&result.body, Vec3::new(12.1, 0.0, 10.0))?];
    assert_eq!([a, b], [PointClass::Outside, PointClass::Inside]);
    assert!(straight(&tube, wall(&tube, 15.0)?, Request { depth: 3.1, ..ask(15.0, 20) }).is_err());
    let thin_bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 14.9, 30.0)?;
    let thin = change(&stock, &thin_bore, BoolOp::Cut)?;
    let error = straight(&thin, wall(&thin, 15.0)?, ask(15.0, 20)).err().ok_or("expected a wall clearance refusal")?;
    assert!(error.to_string().contains("wall"), "{error}");
    let moved = kernel::transform(&tube, Vec3::new(23.0, -11.0, 71.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 0.0), 0.6)?;
    let moved_result = actual(&moved, 15.0, Request { reverse: true, ..ask(15.0, 20) }, Algorithm::CompoundCut, 20)?;
    preserved(&moved, &moved_result.body, 12.0)?;
    let cylinder = kernel::transform(&stock, Vec3::new(23.0, -11.0, 71.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 0.0), 0.6)?;
    actual(&cylinder, 15.0, Request { reverse: true, ..ask(15.0, 20) }, Algorithm::Direct, 20)?;
    Ok(())
}

fn body_class(body: &Body, at: Vec3) -> TestResult<PointClass> {
    Ok(body.classify_point(at)?)
}

fn stepped() -> TestResult<Body> {
    let shoulder = cylinder(Vec3::new(0.0, 0.0, -6.0), Vec3::Z, 20.0, 6.0)?;
    change(&stock()?, &shoulder, BoolOp::Union)
}

#[test]
fn shoulders_ends_and_other_diameters_keep_stock_lineage() -> TestResult {
    let shaft = stepped()?;
    let result = actual(&shaft, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    preserved(&shaft, &result.body, 20.0)?;
    let other = actual(&shaft, 20.0, Request { offset: 1.0, length: 3.0, ..ask(20.0, 20) }, Algorithm::CompoundCut, 20)?;
    preserved(&shaft, &other.body, 15.0)?;
    for body in [kernel::chamfer(&stock()?, &[Vec3::new(15.0, 0.0, 28.0)], 1.0)?, kernel::fillet(&stock()?, &[Vec3::new(15.0, 0.0, 28.0)], 1.0)?] {
        let pick = wall(&body, 15.0)?;
        let result = actual(&body, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
        for face in (0..body.face_count()).filter(|&face| face != pick) {
            preserved_face(&body, &result.body, face)?;
        }
    }
    let moved = kernel::transform(&shaft, Vec3::new(23.0, -11.0, 71.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 0.0), 0.6)?;
    let result = actual(&moved, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    preserved(&moved, &result.body, 20.0)?;
    Ok(())
}

#[test]
fn remote_holes_are_preserved_and_intersecting_holes_are_refused() -> TestResult {
    let stock = stock()?;
    let drill = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 3.0, 10.0)?;
    let bored = change(&stock, &drill, BoolOp::Cut)?;
    let result = actual(&bored, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    preserved(&bored, &result.body, 3.0)?;
    // The floor at z=9 intersects the band axially. Its exact disk lies
    // within radius 12, even though the projection box reaches past 14.8.
    let drill = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 12.0, 10.0)?;
    let bored = change(&stock, &drill, BoolOp::Cut)?;
    let floor = (0..bored.face_count())
        .find(|&face| bored.planar_face(face).is_some_and(|plane| (plane.origin.z - 9.0).abs() < 1e-7))
        .ok_or("fixture has no blind bore floor")?;
    let result = actual(&bored, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    preserved(&bored, &result.body, 12.0)?;
    preserved_face(&bored, &result.body, floor)?;

    // A blind bore that reaches into the cutter's radial range remains unsafe.
    let drill = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 14.9, 10.0)?;
    let thin = change(&stock, &drill, BoolOp::Cut)?;
    let original = serde_json::to_vec(thin.record())?;
    let refusal = straight(&thin, wall(&thin, 15.0)?, ask(15.0, 20)).err().ok_or("expected a wall-clearance refusal")?;
    assert!(refusal.to_string().contains("wall clearance"), "{refusal}");
    assert_eq!(serde_json::to_vec(thin.record())?, original);

    let radial = |z| cylinder(Vec3::new(12.0, 0.0, z), Vec3::X, 1.0, 8.0);
    let remote = change(&stock, &radial(2.0)?, BoolOp::Cut)?;
    let result = actual(&remote, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    preserved(&remote, &result.body, 1.0)?;
    let crossing = change(&stock, &radial(12.0)?, BoolOp::Cut)?;
    let saved = serde_json::to_vec(crossing.record())?;
    let refusal = straight(&crossing, wall(&crossing, 15.0)?, ask(15.0, 20)).err().ok_or("expected a band refusal")?;
    assert!(refusal.to_string().contains("enters the requested band"), "{refusal}");
    assert_eq!(serde_json::to_vec(crossing.record())?, saved);
    Ok(())
}

#[test]
fn deterministic_rebuilds_change_count_and_route_explicitly() -> TestResult {
    let plain = stock()?;
    let advanced = stepped()?;
    let a = actual(&plain, 15.0, ask(15.0, 20), Algorithm::Direct, 20)?;
    let b = actual(&plain, 15.0, ask(15.0, 20), Algorithm::Direct, 20)?;
    assert_eq!(a.groove_faces, b.groove_faces);
    assert_eq!(a.body.history(), b.body.history());
    assert_eq!(a.body.record(), b.body.record());
    let c = actual(&plain, 15.0, ask(15.0, 21), Algorithm::Direct, 21)?;
    assert!(!c.groove_faces.iter().flatten().any(|f| a.groove_faces.contains(&Some(*f))));
    let d = actual(&advanced, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    let rerun = actual(&advanced, 15.0, ask(15.0, 20), Algorithm::CompoundCut, 20)?;
    assert_eq!(d.groove_faces, rerun.groove_faces);
    assert_eq!(d.body.history(), rerun.body.history());
    assert_eq!(d.body.record(), rerun.body.record());
    for role in a.groove_faces.iter().flatten() {
        assert!(d.groove_faces.contains(&Some(*role)));
    }
    actual(&plain, 15.0, Request { angle_deg: 70.0, ..ask(15.0, 20) }, Algorithm::Direct, 20)?;
    let end_band = actual(&plain, 15.0, Request { offset: 0.0, ..ask(15.0, 20) }, Algorithm::CompoundCut, 20)?;
    for role in end_band.groove_faces.iter().flatten() {
        assert!(a.groove_faces.contains(&Some(*role)));
    }
    for (body, n) in [(&plain, 501), (&advanced, 101)] {
        assert!(straight(body, wall(body, 15.0)?, ask(15.0, n)).err().is_some_and(|e| e.to_string().contains("pitch must give")));
    }
    for request in [
        Request { pitch: f64::NAN, ..ask(15.0, 20) },
        Request { offset: -1.0, ..ask(15.0, 20) },
        Request { length: 30.0, ..ask(15.0, 20) },
        Request { depth: 15.0, ..ask(15.0, 20) },
    ] {
        assert!(straight(&plain, wall(&plain, 15.0)?, request).is_err());
    }
    assert!(straight(&plain, usize::MAX, ask(15.0, 20)).is_err());
    Ok(())
}

#[test]
fn axial_route_changes_keep_logical_groove_flanks_and_the_far_cap() -> TestResult {
    let body = stock()?;
    let request = ask(15.0, 20);
    let interior = actual(&body, 15.0, request, Algorithm::Direct, 20)?;
    let one_end = actual(&body, 15.0, Request { offset: 0.0, ..request }, Algorithm::CompoundCut, 20)?;
    let full = actual(&body, 15.0, Request { offset: 0.0, length: 28.0, ..request }, Algorithm::Direct, 20)?;
    let far_cap = body.face_at_point(Vec3::new(0.0, 0.0, 28.0))?.ok_or("far cap missing")?;
    let stock_rims = kernel::face_edge_indices(&body, far_cap);
    let cap_area = std::f64::consts::PI * 15.0 * 15.0;
    let mut rim_edge_counts = Vec::new();
    for rebuilt in [&interior.body, &one_end.body] {
        let cap = rebuilt.face_at_point(Vec3::new(0.0, 0.0, 28.0))?.ok_or("rebuilt far cap missing")?;
        let history = rebuilt.history().ok_or("missing stock history")?;
        assert_eq!(history.faces[cap].origins, [FaceOrigin::Face { operand: 0, face: far_cap }]);
        assert!((rebuilt.face_area(cap)?.ok_or("missing cap area")? - cap_area).abs() < 1e-8);
        let rims = kernel::face_edge_indices(rebuilt, cap);
        let mut span = 0.0;
        for &edge in &rims {
            assert!(stock_rims.iter().any(|&index| history.edges[edge].origins.contains(&EdgeOrigin::Edge { operand: 0, edge: index })));
            let circle = kernel::edge_circle(rebuilt, edge).ok_or("expected a circular rim descendant")?;
            assert!((circle.radius - 15.0).abs() < 1e-8);
            assert!(circle.center.x.abs() < 1e-8 && circle.center.y.abs() < 1e-8 && (circle.center.z - 28.0).abs() < 1e-8);
            span += circle.angle.abs();
        }
        assert!((span - TAU).abs() < 1e-8);
        rim_edge_counts.push(rims.len());
    }
    assert_eq!(rim_edge_counts[0], 1, "periodic interior skin must keep the complete original rim");
    assert_eq!(interior.groove_faces.iter().flatten().count(), 80);
    assert_eq!(one_end.groove_faces.iter().flatten().count(), 60);
    assert_eq!(full.groove_faces.iter().flatten().count(), 40);
    for flank in full.groove_faces.iter().flatten() {
        assert!(interior.groove_faces.contains(&Some(*flank)));
        assert!(one_end.groove_faces.contains(&Some(*flank)));
    }

    let dense = Request { depth: 0.1, ..ask(15.0, 101) };
    let refusal = straight(&body, wall(&body, 15.0)?, Request { offset: 0.0, ..dense }).err().ok_or("the compound limit must refuse 101 grooves")?;
    assert!(refusal.to_string().contains("between 2 and 100 grooves"), "{refusal}");
    Ok(())
}

#[test]
fn intact_and_consumed_rims_have_distinct_coverage_of_their_exact_source_edge() -> TestResult {
    // The source rim moves and the groove count changes in the second fixture.
    // Find it on the rebuilt stock itself, with a different, equally round rim
    // on the other end of the cylinder.
    for (radius, height, pitch, count, base, axis) in
        [(15.0, 28.0, 4.7, 20, Vec3::ZERO, Vec3::Z), (16.0, 30.0, 4.0, 25, Vec3::new(50.0, 10.0, -20.0), Vec3::X)]
    {
        let body = cylinder(base, axis, radius, height)?;
        let top = base + axis * height;
        let cap = body.face_at_point(top)?.ok_or("stock top cap missing")?;
        let opposite = body.face_at_point(base)?.ok_or("stock bottom cap missing")?;
        let rim_edges = kernel::face_edge_indices(&body, cap);
        let [rim] = rim_edges.as_slice() else { return Err("stock has no single top rim".into()) };
        let rim = *rim;
        let opposite_rims = kernel::face_edge_indices(&body, opposite);
        let source = EdgeOrigin::Edge { operand: 0, edge: rim };
        let request = Request { pitch, ..ask(radius, count) };
        let untouched = actual(&body, radius, request, Algorithm::Direct, count)?;
        let consumed = actual(&body, radius, Request { offset: 0.0, length: height, ..request }, Algorithm::Direct, count)?;
        let half_mouth_angle = std::f64::consts::FRAC_PI_4 - ((radius - request.depth) * std::f64::consts::FRAC_1_SQRT_2 / radius).det_asin();
        let remaining_span = TAU - 2.0 * f64::from(count) * half_mouth_angle;
        for (result, expected_span, expected_cap_change) in [(&untouched.body, TAU, Change::Kept), (&consumed.body, remaining_span, Change::Modified)]
        {
            let cap_index = result.face_at_point(top)?.ok_or("knurled top cap missing")?;
            let history = result.history().ok_or("missing rim history")?;
            assert_eq!(history.faces[cap_index].origins, [FaceOrigin::Face { operand: 0, face: cap }]);
            assert_eq!(history.faces[cap_index].change, expected_cap_change);
            let topology = result.topology();
            let mut degrees = std::collections::BTreeMap::<u32, usize>::new();
            let mut pairs = Vec::new();
            let mut span = 0.0;
            for edge in kernel::face_edge_indices(result, cap_index) {
                let origins = &history.edges[edge].origins;
                assert!(opposite_rims.iter().all(|&other| !origins.contains(&EdgeOrigin::Edge { operand: 0, edge: other })));
                if origins.contains(&source) {
                    let circle = kernel::edge_circle(result, edge).ok_or("noncircular rim descendant")?;
                    let centre = circle.center - top;
                    assert!(centre.x.det_hypot(centre.y).det_hypot(centre.z) < 1e-8);
                    assert!((circle.radius - radius).abs() < 1e-8);
                    span += circle.angle.abs();
                    let vertices = topology.edge_vertices(edge).ok_or("rim edge vertices missing")?;
                    pairs.push(vertices);
                    for vertex in vertices {
                        *degrees.entry(vertex).or_default() += 1;
                    }
                }
            }
            assert!((span - expected_span).abs() < 1e-8, "{span} vs {expected_span}");
            if expected_cap_change == Change::Kept {
                assert_eq!(pairs.len(), 1, "a new seam must not split the stock circle");
                assert!(degrees.values().all(|&degree| degree == 2));
                let [start, mut end] = pairs.pop().ok_or("empty rim")?;
                while !pairs.is_empty() {
                    let next = pairs.iter().position(|pair| pair.contains(&end)).ok_or("disconnected rim arcs")?;
                    let [a, b] = pairs.swap_remove(next);
                    end = if a == end { b } else { a };
                }
                assert_eq!(end, start);
            } else {
                assert_eq!(degrees.values().filter(|&&degree| degree == 1).count(), 2 * count as usize);
            }
        }
    }
    Ok(())
}

/// Opt-in STEP and optimized timing sample. Automated geometry tests above
/// carry the assertions, so workstation load never decides a test result.
#[test]
fn export_and_measure_when_requested() -> TestResult {
    let Some(dir) = std::env::var_os("KNURL_PHASE3_ARTIFACTS") else { return Ok(()) };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir)?;
    let tube = change(&stock()?, &cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 12.0, 30.0)?, BoolOp::Cut)?;
    for (name, body, n, algorithm) in [
        ("direct-100", stock()?, 100, Algorithm::Direct),
        ("direct-500", stock()?, 500, Algorithm::Direct),
        ("compound-100", stepped()?, 100, Algorithm::CompoundCut),
        ("compound-tube-20", tube, 20, Algorithm::CompoundCut),
    ] {
        let face = wall(&body, 15.0)?;
        let request = Request { depth: TAU * 15.0 / f64::from(n) * 0.25, ..ask(15.0, n) };
        let mut times = Vec::new();
        let mut last = None;
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let result = straight(&body, face, request)?;
            times.push(t.elapsed().as_secs_f64());
            assert_eq!(result.algorithm, algorithm);
            last = Some(result.body);
        }
        times.sort_by(f64::total_cmp);
        let body = last.ok_or("no measured result")?;
        let step = kernel::step_export(&[&body], "SolidCraft")?;
        let path = dir.join(format!("{name}.step"));
        std::fs::write(&path, step)?;
        let read = kernel::step_import(&std::fs::read_to_string(&path)?)?;
        let [reopened] = read.bodies.as_slice() else { return Err("STEP lost its single solid".into()) };
        assert!(reopened.closed && kernel::validity(&reopened.body).ok());
        let before = body.volume_at(1e-8).ok_or("no original volume")?;
        let after = reopened.body.volume_at(1e-8).ok_or("no STEP volume")?;
        assert!((after - before).abs() < before * 1e-7);
        println!("{name} {times:?} seconds, {} faces, STEP volume {after:.9}", body.face_count());
    }
    Ok(())
}

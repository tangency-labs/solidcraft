#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use crate::find_profiles;
use cad_geom::det::DetMath;

fn rounded(radius: f64) -> (Sketch, Vec<(String, bool)>) {
    let mut sk = Sketch::new();
    let p = positions(radius);
    let nodes: Vec<_> = p.iter().enumerate().map(|(i, p)| sk.add_point(*p, Some(&format!("source-p{i}"))).unwrap()).collect();
    let centres = [Vec2::new(37., -32.), Vec2::new(37., 32.), Vec2::new(-37., 32.), Vec2::new(-37., -32.)];
    let mut sources = Vec::new();
    for i in 0..8 {
        let id = format!("source-edge{i}");
        if i % 2 == 0 {
            sk.add_line_pts(nodes[i], nodes[(i + 1) % 8], Some(&id)).unwrap();
        } else {
            sk.add_arc(centres[i / 2], p[i], p[(i + 1) % 8], [None, Some(nodes[i]), Some(nodes[(i + 1) % 8])], Some(&id)).unwrap();
        }
        sources.push((id, true));
    }
    for point in &mut sk.points {
        point.fixed = true;
    }
    (sk, sources)
}
fn positions(r: f64) -> [Vec2; 8] {
    [
        Vec2::new(-37., -32. - r),
        Vec2::new(37., -32. - r),
        Vec2::new(37. + r, -32.),
        Vec2::new(37. + r, 32.),
        Vec2::new(37., 32. + r),
        Vec2::new(-37., 32. + r),
        Vec2::new(-37. - r, 32.),
        Vec2::new(-37. - r, -32.),
    ]
}
fn resize(sk: &mut Sketch, r: f64) {
    for (i, value) in positions(r).into_iter().enumerate() {
        sk.points.iter_mut().find(|p| p.id == format!("source-p{i}")).unwrap().pos = value;
    }
}
fn json(sk: &Sketch) -> String {
    serde_json::to_string(sk).unwrap()
}
fn area(sk: &Sketch, ids: &[String]) -> f64 {
    let mut only = sk.clone();
    only.curves.retain(|c| ids.contains(&c.id));
    let profiles = find_profiles(&only);
    assert_eq!(profiles.len(), 1);
    profiles[0].area
}

#[test]
fn convex_extinction_material_ring_and_identity_resurrection() {
    let (mut sk, sources) = rounded(1.);
    let source_points = sk.points.clone();
    let outer = sk.add_convex_offset(sources.clone(), 0.2).unwrap();
    let inner = sk.add_convex_offset(sources, 1.4).unwrap();
    assert_eq!(inner.curves.len(), 4);
    assert!((area(&sk, &inner.curves) - 4626.24).abs() < 1e-8);
    let ring_area = area(&sk, &outer.curves) - area(&sk, &inner.curves);
    assert!((ring_area - 332.570619298295).abs() < 1e-8);
    assert_eq!(&sk.points[..source_points.len()], source_points.as_slice());
    let topology = sk.offsets[1].topology.clone().unwrap();
    let nodes: Vec<_> = topology.roles.iter().map(|r| (r.start.clone(), r.end.clone())).collect();
    let reserved: Vec<_> = topology.roles.iter().map(|r| r.output.clone()).collect();
    assert_eq!(sk.offset_boundary_for_reserved_curves(&reserved).unwrap(), Some(inner.association.clone()));
    let saved = json(&sk);
    sk = serde_json::from_str(&saved).unwrap();
    sk.validate_offset_topologies().unwrap();
    resize(&mut sk, 2.);
    sk.refresh_offsets().unwrap();
    assert_eq!(sk.offset_boundary(&inner.association).unwrap(), reserved);
    assert_eq!(sk.offsets[1].topology.as_ref().unwrap().roles.iter().map(|r| (r.start.clone(), r.end.clone())).collect::<Vec<_>>(), nodes);
    assert!(sk.offset_boundary_for_reserved_curves(&inner.curves).unwrap().is_none());
    assert!((area(&sk, &reserved) - (4. * 37.6 * 32.6 - (4. - std::f64::consts::PI) * 0.6 * 0.6)).abs() < 1e-8);
    resize(&mut sk, 1.);
    sk.refresh_offsets().unwrap();
    assert_eq!(sk.offset_boundary(&inner.association).unwrap(), inner.curves);
}

#[test]
fn convex_legacy_upgrade_preserves_all_reserved_curve_ids() {
    let (mut sk, sources) = rounded(2.);
    let made = sk.add_convex_offset(sources, 1.4).unwrap();
    let nodes = sk.points.clone();
    sk.offsets[0].topology = None;
    resize(&mut sk, 1.);
    sk.refresh_offsets().unwrap();
    let topology = sk.offsets[0].topology.as_ref().unwrap();
    assert_eq!(topology.roles.iter().map(|r| r.output.clone()).collect::<Vec<_>>(), made.curves);
    assert_eq!(sk.points.len(), nodes.len());
    assert_eq!(sk.offsets[0].outputs.len(), 4);
    resize(&mut sk, 2.);
    sk.refresh_offsets().unwrap();
    assert_eq!(sk.offsets[0].outputs, made.curves);
}

/// The right side leans, so it no longer runs smoothly into the arc below it, which ends
/// `angle` early.
fn lean(sk: &mut Sketch, r: f64, angle: f64) {
    let at = Vec2::new(37., -32.) + Vec2::from_angle(-angle) * r;
    sk.points.iter_mut().find(|p| p.id == "source-p2").unwrap().pos = at;
}

/// A corner in an outline that was rounded all the way round when it was offset refused the
/// whole sketch (#29482): the offset now follows it as one of any other outline does.
#[test]
fn convex_offset_follows_an_outline_that_got_a_corner() {
    // with room for every arc, and with the arcs left out at 1.4 mm inside a round of 1 mm; a
    // clear corner, and ones as slight as a solve or a projected edge may leave
    for (radius, curves, angle) in [2e-6, 1e-5, 1e-3, 0.2].into_iter().flat_map(|angle| [(2., 8, angle), (1., 4, angle)]) {
        let (mut sk, sources) = rounded(radius);
        let made = sk.add_convex_offset(sources.clone(), 1.4).unwrap();
        assert_eq!(made.curves.len(), curves);
        let round = area(&sk, &made.curves);
        // An end that slides is held straight across from its source's when the offset is released;
        // one at a corner is where two curves cross, and is not.
        let slides = |sk: &Sketch| sk.offset_sliding_ends(0).iter().any(|e| sk.points[e.from].id == "source-p2");
        assert_eq!(slides(&sk), curves == 8, "every joint is smooth while the arc between has a copy");
        lean(&mut sk, radius, angle);
        assert_eq!(sk.convex_offset_fit(&sources, 1.4).unwrap(), ConvexOffsetFit::Unsuitable);
        sk.refresh_offsets().unwrap();
        sk.validate_offset_topologies().unwrap();
        // a feature made of the offset finds it, by the same curves
        assert_eq!(sk.offset_boundary(&made.association).unwrap(), made.curves);
        for (role, (source, _)) in sk.offsets[0].topology.as_ref().unwrap().roles.iter().zip(&sources).filter(|(role, _)| !role.retired) {
            let output = &role.output;
            let ends = |id: &str| match sk.curves[sk.curve_index(id).unwrap()].kind {
                CurveKind::Line { a, b } => Some((sk.points[a].pos, sk.points[b].pos)),
                _ => None,
            };
            let (Some((a, b)), Some((p, q))) = (ends(source), ends(output)) else { continue };
            let left = (b - a).normalized().unwrap().perp();
            for end in [p, q] {
                assert!(((end - a).dot(left) - 1.4).abs() < 1e-9, "{source}: {}", (end - a).dot(left));
            }
        }
        assert!(!slides(&sk), "{radius} {angle}: the corner holds nothing");
        assert_eq!(sk.offset_sliding_ends(0).is_empty(), curves == 4, "the joints that are still smooth do");
        let leaning = area(&sk, &made.curves);
        assert!(leaning < round + 1e-8 && leaning > round - 2. * 32., "{angle}: {leaning} {round}");
        let again = sk.clone();
        sk.refresh_offsets().unwrap();
        assert_eq!(json(&sk), json(&again), "it stays so");

        resize(&mut sk, 2.);
        sk.refresh_offsets().unwrap();
        assert_eq!(sk.offset_boundary(&made.association).unwrap().len(), 8, "rounded again, with room for every arc");
        assert!(slides(&sk) && sk.offset_sliding_ends(0).len() == 8);
    }
}

#[test]
fn convex_break_detaches_arc_centres_and_preserves_released_geometry() {
    let (mut sk, sources) = rounded(2.);
    let made = sk.add_convex_offset(sources, 1.4).unwrap();
    sk.break_offset_topology(&made.association).unwrap();
    let output_points: BTreeSet<_> = sk.curves.iter().filter(|c| made.curves.contains(&c.id)).flat_map(|c| c.kind.point_ids()).collect();
    let frozen: Vec<_> = output_points.iter().map(|&p| (p, sk.points[p].pos)).collect();
    let source_points: BTreeSet<_> = sk.curves.iter().filter(|c| c.id.starts_with("source-edge")).flat_map(|c| c.kind.point_ids()).collect();
    assert!(output_points.is_disjoint(&source_points));
    for p in source_points {
        sk.points[p].pos += Vec2::new(7., -3.);
    }
    sk.refresh_offsets().unwrap();
    for (p, pos) in frozen {
        assert_eq!(sk.points[p].pos, pos);
    }
    assert!((area(&sk, &made.curves) - (4. * 37.6 * 32.6 - (4. - std::f64::consts::PI) * 0.36)).abs() < 1e-8);
}

#[test]
fn convex_clockwise_and_exact_radius_threshold_are_real_closed_regions() {
    let (mut sk, mut sources) = rounded(1.4);
    sources.reverse();
    for (_, forward) in &mut sources {
        *forward = false;
    }
    let made = sk.add_convex_offset(sources, -1.4).unwrap();
    assert_eq!(made.curves.len(), 4);
    assert!((area(&sk, &made.curves) - 4. * 37. * 32.).abs() < 1e-8);
}

#[test]
fn convex_retained_arc_dependencies_refuse_atomically() {
    let (mut sk, sources) = rounded(2.);
    let made = sk.add_convex_offset(sources, 1.4).unwrap();
    let arc = made.curves.iter().find(|id| matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Arc { .. })).unwrap();
    let index = sk.curve_index(arc).unwrap();
    sk.add_constraint(crate::ConstraintKind::Radius { c: index, value: 0.6 }, None).unwrap();
    resize(&mut sk, 1.);
    let before = json(&sk);
    assert!(sk.refresh_offsets().unwrap_err().to_string().contains("constraint"));
    assert_eq!(json(&sk), before);
}

#[test]
fn convex_reserved_identity_and_counter_bounds_are_enforced() {
    let (mut sk, sources) = rounded(1.);
    sk.add_convex_offset(sources, 1.4).unwrap();
    let retired = sk.offsets[0].topology.as_ref().unwrap().roles.iter().find(|r| r.retired).unwrap().output.clone();
    assert!(sk.add_line(Vec2::new(1., 2.), Vec2::new(2., 3.), None, None, Some(&retired)).is_err());
    let mut stored = serde_json::to_value(&sk).unwrap();
    stored["counters"]["o"] = serde_json::json!(u64::MAX);
    sk = serde_json::from_value(stored).unwrap();
    let before = json(&sk);
    assert!(sk.fresh("o").is_err());
    assert_eq!(json(&sk), before);
    let mut invalid = sk.clone();
    invalid.offsets[0].topology.as_mut().unwrap().roles[0].start = "source-p0".into();
    assert!(invalid.validate_offset_topologies().is_err());
    let mut wide = Sketch::new();
    for i in 1..=2048 {
        wide.add_point(Vec2::new(i as f64, 1.), Some(&format!("o{i}"))).unwrap();
    }
    assert_eq!(wide.fresh("o").unwrap(), "o2049");
}

#[test]
fn convex_retired_arc_flags_survive_reopen_and_resurrection() {
    let (mut sk, sources) = rounded(2.);
    let made = sk.add_convex_offset(sources, 1.4).unwrap();
    let arc = made.curves.iter().find(|id| matches!(sk.curves[sk.curve_index(id).unwrap()].kind, CurveKind::Arc { .. })).unwrap().clone();
    let index = sk.curve_index(&arc).unwrap();
    let curve = &mut sk.curves[index];
    curve.construction = true;
    curve.centerline = true;
    curve.reversed = true;
    curve.fixed = true;
    resize(&mut sk, 1.);
    sk.refresh_offsets().unwrap();
    sk = serde_json::from_str(&json(&sk)).unwrap();
    sk.validate_offset_topologies().unwrap();
    resize(&mut sk, 2.);
    sk.refresh_offsets().unwrap();
    let curve = &sk.curves[sk.curve_index(&arc).unwrap()];
    assert!(curve.construction && curve.centerline && curve.reversed && curve.fixed);
}

#[test]
fn convex_dependency_preflight_and_disappearing_region_are_atomic() {
    let (mut sk, sources) = rounded(1.);
    let before = json(&sk);
    assert!(sk.add_convex_offset(sources.clone(), 40.).is_err());
    assert_eq!(json(&sk), before);
    sk.add_convex_offset(sources, 1.4).unwrap();
    sk.offsets.push(OffsetChain {
        sources: vec![("unrelated".into(), true); MAX_WORK],
        outputs: Vec::new(),
        distance: 1.,
        closed: false,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    assert!(sk.validate_offset_topologies().unwrap_err().to_string().contains("work limit"));
}

#[test]
fn convex_rotated_translated_support_is_independent_of_world_origin() {
    let (mut sk, sources) = rounded(1.);
    let angle: f64 = 0.317;
    let offset = Vec2::new(1e6, -2e6);
    let map = |p: Vec2| Vec2::new(p.x * angle.det_cos() - p.y * angle.det_sin(), p.x * angle.det_sin() + p.y * angle.det_cos()) + offset;
    for p in &mut sk.points {
        p.pos = map(p.pos);
    }
    let made = sk.add_convex_offset(sources, 1.4).unwrap();
    for curve in sk.curves.iter().filter(|c| made.curves.contains(&c.id)) {
        let CurveKind::Line { a, b } = curve.kind else {
            panic!("collapsed boundary should be straight");
        };
        for i in 0..=10 {
            let world = sk.points[a].pos * (1. - i as f64 / 10.) + sk.points[b].pos * (i as f64 / 10.);
            let q = world - offset;
            let local = Vec2::new(q.x * angle.det_cos() + q.y * angle.det_sin(), -q.x * angle.det_sin() + q.y * angle.det_cos());
            assert!(local.x.abs() <= 36.6 + 1e-8 && local.y.abs() <= 31.6 + 1e-8);
        }
    }
}

/// The outline with 3 mm corners, the first arc's centre moved by (-e, e): as far from both of the
/// arc's ends as before, so only its two joints turn, by e/3 rad: outward for e > 0, inward for e < 0.
fn inexact(e: f64) -> (Sketch, Vec<(String, bool)>) {
    let (mut sk, sources) = rounded(3.);
    let CurveKind::Arc { c, .. } = sk.curves[sk.curve_index("source-edge1").unwrap()].kind else { panic!("the first corner is an arc") };
    sk.points[c].pos += Vec2::new(-e, e);
    (sk, sources)
}

/// The 80 x 70 outline of `inexact`, `out` further out on every side, with corners of 3 + `out`:
/// its area, and what the moved centre may change of it. That moves the corner by at most
/// sqrt(2) e and its radius by e, less than 2.5 e together, along a quarter circle.
fn moved_out(out: f64, e: f64) -> (f64, f64) {
    let r = 3. + out;
    ((80. + 2. * out) * (70. + 2. * out) - (4. - std::f64::consts::PI) * r * r, 2.5 * e.abs() * r * std::f64::consts::FRAC_PI_2 + 1e-8)
}

/// #37972: a convex offset whose distance grows past what its almost tangent joints let the exact
/// path certify is placed by the ordinary offset, with the same curves, and is exact again after.
#[test]
fn convex_offset_with_inexact_joints_keeps_its_curves_at_every_distance() {
    // The joints turn by 4.2e-7 rad: the copies part by 2.1e-8 mm at 0.05 mm, inside the
    // certificate's 1e-7 mm, by 1.26e-7 at 0.3 mm and by 1.26e-6 at 3 mm.
    let e = 1.26e-6;
    let (mut sk, sources) = inexact(e);
    let made = sk.add_convex_offset(sources.clone(), -0.05).unwrap();
    for out in [0.3, 3., 0.05, -0.3, -2.5, 0.05] {
        sk.offsets[0].distance = -out;
        sk.refresh_offsets().unwrap_or_else(|error| panic!("{out} mm out: {error}"));
        sk.validate_offset_topologies().unwrap();
        assert_eq!(sk.offset_boundary(&made.association).unwrap(), made.curves);
        let (expected, tolerance) = moved_out(out, e);
        let found = area(&sk, &made.curves);
        assert!((found - expected).abs() < tolerance, "{out} mm out: {found}, not {expected}");
        let fit = if out == 0.05 { ConvexOffsetFit::Certified } else { ConvexOffsetFit::Uncertified };
        assert_eq!(sk.convex_offset_fit(&sources, -out).unwrap(), fit, "{out} mm out");
    }
}

/// #37972: a corner bulging by a millionth turns its joints inward, so the far end of the 74 mm line
/// beside it lies 74 x 3.3e-7 = 2.5e-5 mm past the arc's support: no distance is certified.
#[test]
fn convex_outline_bulging_at_a_corner_takes_the_ordinary_offset() {
    let e = -1e-6;
    for out in [0.05, 0.3, 3., -0.05, -0.3, -2.5] {
        let (mut sk, sources) = inexact(e);
        assert_eq!(sk.convex_offset_fit(&sources, -out).unwrap(), ConvexOffsetFit::Uncertified, "{out} mm out");
        // The ordinary offset's curves, drawn on their sources: a refresh places them.
        let at = positions(3.);
        let nodes: Vec<_> = at.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        let outputs: Vec<_> = (0..8).map(|i| format!("out{i}")).collect();
        for (i, id) in outputs.iter().enumerate() {
            let j = (i + 1) % 8;
            let centre = match sk.curves[sk.curve_index(&sources[i].0).unwrap()].kind {
                CurveKind::Arc { c, .. } => Some(c),
                _ => None,
            };
            match centre {
                Some(c) => sk.add_arc(sk.points[c].pos, at[i], at[j], [Some(c), Some(nodes[i]), Some(nodes[j])], Some(id)).unwrap(),
                None => sk.add_line_pts(nodes[i], nodes[j], Some(id)).unwrap(),
            };
        }
        sk.offsets.push(OffsetChain {
            sources,
            outputs: outputs.clone(),
            distance: -out,
            closed: true,
            free_ends: false,
            topology: None,
            left_out: Vec::new(),
        });
        sk.refresh_offsets().unwrap_or_else(|error| panic!("{out} mm out: {error}"));
        assert!(sk.offsets[0].topology.is_none());
        let (expected, tolerance) = moved_out(out, e);
        let found = area(&sk, &outputs);
        assert!((found - expected).abs() < tolerance, "{out} mm out: {found}, not {expected}");
    }
}

/// 36 mm inside an 80 x 70 outline there is nothing left (70 - 72 < 0), however its joints are
/// drawn: the exact path refuses it itself, and does not pass it to the ordinary offset.
#[test]
fn convex_offset_without_a_region_stays_refused() {
    for e in [0., 1.26e-6, -1.26e-6] {
        let (mut sk, sources) = inexact(e);
        let before = json(&sk);
        for error in [sk.convex_offset_fit(&sources, 36.).unwrap_err(), sk.add_convex_offset(sources, 36.).unwrap_err()] {
            assert!(error.to_string().contains("convex offset fails whole-boundary normal support certificate"), "{e}: {error}");
        }
        assert_eq!(json(&sk), before);
    }
}

/// #28889: offsets of two polygons refreshed either side of a rounded convex one, which drops and
/// brings back its arcs and so moves the second polygon's curves along the list.
mod analytic_lookup {
    use super::*;
    use crate::tests::ID_SEARCHES;
    use std::cell::Cell;

    /// A closed polygon of `n` sides round (`x`, 0) and its offset by 2 inside, drawn on the
    /// sources: a refresh places it. Returns the outputs' ids.
    fn polygon_offset(sk: &mut Sketch, name: &str, n: usize, x: f64) -> Vec<String> {
        let at = |i: usize| {
            let t = i as f64 / n as f64 * TAU;
            Vec2::new(x + 30. * t.det_cos(), 30. * t.det_sin())
        };
        let nodes: Vec<_> = (0..n).map(|i| sk.add_point(at(i), Some(&format!("{name}-p{i}"))).unwrap()).collect();
        let sources: Vec<_> = (0..n).map(|i| (format!("{name}-edge{i}"), true)).collect();
        let outputs: Vec<_> = (0..n).map(|i| format!("{name}-out{i}")).collect();
        for i in 0..n {
            sk.add_line_pts(nodes[i], nodes[(i + 1) % n], Some(&sources[i].0)).unwrap();
        }
        for (i, output) in outputs.iter().enumerate() {
            let (p, q) = (sk.add_point(at(i), None).unwrap(), sk.add_point(at(i + 1), None).unwrap());
            sk.add_line_pts(p, q, Some(output)).unwrap();
        }
        sk.offsets.push(OffsetChain {
            sources,
            outputs: outputs.clone(),
            distance: 2.,
            closed: true,
            free_ends: false,
            topology: None,
            left_out: Vec::new(),
        });
        outputs
    }

    /// The rounded outline's sketch with polygon `a`'s offset before its convex offset and
    /// polygon `b`'s after it.
    fn around(n: usize) -> (Sketch, Vec<String>, Vec<String>) {
        let (mut sk, sources) = rounded(2.);
        let a = polygon_offset(&mut sk, "a", n, 120.);
        sk.add_convex_offset(sources, 1.4).unwrap();
        let b = polygon_offset(&mut sk, "b", n, 200.);
        (sk, a, b)
    }

    /// Where each curve starts and ends (`None` for a curve that is not there).
    fn ends(sk: &Sketch, ids: &[String]) -> Vec<Option<(Vec2, Vec2)>> {
        let at = |id: &String| match sk.curves.get(sk.curve_index(id)?)?.kind {
            CurveKind::Line { a, b } | CurveKind::Arc { a, b, .. } => Some((sk.points[a].pos, sk.points[b].pos)),
            _ => None,
        };
        ids.iter().map(at).collect()
    }

    /// The outputs of convex offset `i`, retired ones included.
    fn roles(sk: &Sketch, i: usize) -> Vec<String> {
        sk.offsets[i].topology.as_ref().unwrap().roles.iter().map(|r| r.output.clone()).collect()
    }

    #[test]
    fn polygon_offsets_beside_a_rounded_one_come_out_as_alone() {
        let (mut sk, a, b) = around(40);
        let (mut rounded_alone, sources) = rounded(2.);
        rounded_alone.add_convex_offset(sources, 1.4).unwrap();
        let mut polygons_alone = Sketch::new();
        polygon_offset(&mut polygons_alone, "a", 40, 120.);
        polygon_offset(&mut polygons_alone, "b", 40, 200.);
        polygons_alone.refresh_offsets().unwrap();
        let polygons = [a, b].concat();
        assert!(ends(&polygons_alone, &polygons).iter().all(Option::is_some));
        // The rounded offset drops four arcs at radius 1 and brings them back at the end of the
        // list at 2, after polygon b's curves.
        let mut counts = Vec::new();
        for r in [2., 1., 2.] {
            resize(&mut sk, r);
            resize(&mut rounded_alone, r);
            sk.refresh_offsets().unwrap();
            rounded_alone.refresh_offsets().unwrap();
            counts.push(sk.curves.len());
            assert_eq!(ends(&sk, &polygons), ends(&polygons_alone, &polygons), "radius {r}");
            assert_eq!(ends(&sk, &roles(&sk, 1)), ends(&rounded_alone, &roles(&rounded_alone, 0)), "radius {r}");
        }
        assert_eq!(counts, [176, 172, 176]);
        // A later curve of the same id is never the one read.
        let mut twins = sk.clone();
        for id in ["b-edge7", "b-out7"] {
            let mut twin = twins.curves[twins.curve_index(id).unwrap()].clone();
            twin.kind = CurveKind::Circle { c: twins.point_index("b-p7").unwrap(), r: 1. };
            twins.curves.push(twin);
        }
        twins.refresh_offsets().unwrap();
        assert_eq!(ends(&twins, &polygons), ends(&polygons_alone, &polygons));
        // An output gone is refused as before, and the sketch is left as it was.
        let mut gone = sk.clone();
        gone.curves.retain(|c| c.id != "b-out7");
        let before = json(&gone);
        assert!(gone.refresh_offsets().unwrap_err().to_string().contains("an offset source vanished or changed shape"));
        assert_eq!(json(&gone), before);
    }

    /// The refresh and the driven offset's reading find the polygons' curves without a search of
    /// the list (the old code made two per side): the searches left are the rounded offset's own,
    /// as many for 520 sides as for 700. Past `MAX_ROLES` sides the convex check, which searches
    /// once per side, passes a polygon by.
    #[test]
    fn polygon_offsets_search_for_no_curve() {
        let searches = |n: usize| {
            let (mut sk, _, b) = around(n);
            resize(&mut sk, 1.);
            ID_SEARCHES.with(|c| c.set(0));
            sk.refresh_offsets().unwrap();
            let refresh = ID_SEARCHES.with(Cell::get);
            sk.add_constraint(crate::ConstraintKind::OffsetDistance { output: b[0].clone(), value: 2., reverse: false }, None).unwrap();
            sk.constraints.last_mut().unwrap().driven = true;
            let expected: Vec<_> = (0..n).map(|i| sk.curve_index(&format!("b-edge{i}")).unwrap()).collect();
            ID_SEARCHES.with(|c| c.set(0));
            let driven = sk.driven_offsets();
            let reading = ID_SEARCHES.with(Cell::get);
            assert_eq!(driven.len(), 1);
            assert_eq!(driven[0].1.reads().1, expected, "the sources curve_index finds");
            ID_SEARCHES.with(|c| c.set(0));
            sk.refresh_offsets().unwrap();
            let driven_refresh = ID_SEARCHES.with(Cell::get);
            println!("{n} sides: searches in a refresh {refresh}, in the driven reading {reading}, in a refresh with it {driven_refresh}");
            (refresh, reading, driven_refresh)
        };
        let (small, large) = (searches(520), searches(700));
        assert_eq!(small, large, "searches for 520 and 700 sides");
        assert_eq!(large.1, 0);
        assert!(large.0 < 100 && large.2 < 100, "{large:?} searches");
    }
}

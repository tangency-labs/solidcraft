use super::*;
use crate::{ConstraintKind, solve};
use cad_geom::det::DetMath;

fn square(size: f64) -> Vec<LinkGeom> {
    let pts = [Vec2::new(-size, -size), Vec2::new(size, -size), Vec2::new(size, size), Vec2::new(-size, size)];
    (0..4).map(|i| LinkGeom::Line(pts[i], pts[(i + 1) % 4])).collect()
}

fn face() -> LinkSource {
    LinkSource::Face { body: "Case".into(), at: Vec3::ZERO }
}

/// #38476: a projected line that comes back from its other end, where the outline also gains an edge
/// and is laid out again, keeps the way it ran, as it does where the outline is only resized: what
/// turns about it or was offset from it stays on its side.
#[test]
fn a_projected_line_laid_out_again_from_its_other_end_keeps_its_direction() {
    let names = |n: usize| (0..n).map(|i| format!("e{i}")).collect::<Vec<_>>();
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &square(10.0)).unwrap();
    sk.set_link_curve_edges(&link, &square(10.0), &names(4));
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let ends = |sk: &Sketch, id: &str| match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Line { a, b } => (sk.points[a].pos, sk.points[b].pos),
        ref other => panic!("{other:?}"),
    };
    // Twice the size, a hole added, and the first edge given from its other end.
    let mut fresh = square(20.0);
    let LinkGeom::Line(a, b) = fresh[0] else { panic!() };
    fresh[0] = LinkGeom::Line(b, a);
    fresh.push(LinkGeom::Circle(Vec2::ZERO, 2.0));
    let update = sk.update_link_named_detail(&link, &fresh, &names(5)).unwrap();
    assert!(update.rebuilt, "another edge lays the outline out again");
    assert_eq!(ends(&sk, &ids[0]), (a, b), "from -X to +X, as before");
    assert_eq!(ends(&sk, &ids[1]), (b, Vec2::new(20.0, 20.0)));
    assert!(solve(&mut sk).ok());
    // The same outline again changes nothing.
    let update = sk.update_link_named_detail(&link, &fresh, &names(5)).unwrap();
    assert!(!update.rebuilt);
    assert_eq!(ends(&sk, &ids[0]), (a, b));
}

#[test]
fn named_projection_kind_changes_keep_ids_and_offset_direction_only_for_the_same_whole_edge() {
    for reverse in [false, true] {
        for change in ["same", "other edge", "split", "trimmed", "unnamed"] {
            let mut sk = Sketch::new();
            let mut points = vec![Vec2::new(1., 0.), Vec2::new(1., 1.), Vec2::new(0., 1.)];
            if reverse {
                points.reverse();
            }
            let saved = [LinkGeom::Spline {
                pts: points,
                control: true,
                degree: 2,
                periodic: false,
                nurbs: Some(crate::Nurbs { knots: vec![0., 0., 0., 1., 1., 1.], weights: vec![1., std::f64::consts::FRAC_1_SQRT_2, 1.] }),
            }];
            let link = sk.add_link(LinkKind::Project, LinkSource::Edge { body: "Cap".into(), at: Vec3::ZERO }, &saved).unwrap();
            if change != "unnamed" {
                sk.links[0].edge_name = Some("cap-edge".into());
            }
            let source = sk.curve_index("s1").unwrap();
            let made = sk.offset_freeform_chain(&[(source, true)], 0.2).unwrap();
            sk.record_freeform_chain_offset(&[(source, true)], &made, 0.2).unwrap();
            let outputs = sk.freeform_chain_offsets[0].outputs.clone();
            // A point of the sketch's own held on the saved spline (#20327 review).
            let held = sk.add_point(Vec2::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2), None).unwrap();
            let held_id = sk.points[held].id.clone();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: held, c: source }, None).unwrap();
            let arc = LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(1., 0.), b: Vec2::new(0., 1.) };
            let (fresh, names) = match change {
                "split" => (
                    vec![
                        LinkGeom::Arc {
                            c: Vec2::ZERO,
                            a: Vec2::new(1., 0.),
                            b: Vec2::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2),
                        },
                        LinkGeom::Arc {
                            c: Vec2::ZERO,
                            a: Vec2::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2),
                            b: Vec2::new(0., 1.),
                        },
                    ],
                    vec!["cap-edge".into(), "cap-edge".into()],
                ),
                "trimmed" => (
                    vec![LinkGeom::Arc {
                        c: Vec2::ZERO,
                        a: Vec2::new(1., 0.),
                        b: Vec2::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2),
                    }],
                    vec!["cap-edge".into()],
                ),
                "other edge" => (vec![arc], vec!["different-edge".into()]),
                _ => (vec![arc], vec!["cap-edge".into()]),
            };
            sk.update_link_named(&link, &fresh, &names).unwrap();
            assert_eq!(sk.freeform_chain_offsets.len(), 1, "a rebuild never silently breaks an offset");
            assert_eq!(sk.freeform_chain_offsets[0].outputs, outputs);
            if change == "same" {
                assert!(matches!(sk.curves[sk.curve_index("s1").unwrap()].kind, CurveKind::Arc { .. }));
                assert_eq!(sk.freeform_chain_offsets[0].sources, vec![("s1".into(), !reverse)]);
                let (held, s1) = (sk.point_index(&held_id).unwrap(), sk.curve_index("s1").unwrap());
                assert!(
                    sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::PointOnCurve { p, c } if p == held && c == s1)),
                    "a point held on the spline stays held on the arc it is again"
                );
                sk.refresh_offsets().unwrap();
                assert_eq!(sk.freeform_chain_offsets[0].outputs, outputs);
            } else {
                assert!(sk.curve_index("s1").is_none(), "{change} cannot claim the saved source");
                assert!(sk.refresh_offsets().unwrap_err().to_string().contains("source vanished"));
            }
        }
    }
}

fn ring(outer_first: bool, outer: f64, inner: f64) -> Vec<LinkGeom> {
    let (first, second) = if outer_first { (outer, inner) } else { (inner, outer) };
    square(first).into_iter().chain(square(second)).collect()
}

#[test]
fn saved_face_link_keeps_inner_ids_when_boundary_order_changes() {
    let mut sk = Sketch::new();
    // An older saved face may have enumerated its inner boundary first.
    let link = sk.add_link(LinkKind::Project, face(), &ring(false, 10.0, 8.0)).unwrap();
    let inner = sk.link_curves(&link)[0];
    let corner = match sk.curves[inner].kind {
        CurveKind::Line { a, .. } => a,
        _ => panic!(),
    };
    let free = sk.add_point(Vec2::new(-8.0, -8.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: free, q: corner }, None).unwrap();
    let serialized = serde_json::to_string(&sk).unwrap();
    let mut sk: Sketch = serde_json::from_str(&serialized).unwrap();
    let before = sk.clone();
    assert!(!sk.update_link(&link, &ring(true, 10.0, 8.0)).unwrap());
    assert_eq!(sk, before, "canonical outer-first enumeration must not reinterpret saved ids");
    assert!(solve(&mut sk).ok());
    assert_eq!(sk.points[free].pos, Vec2::new(-8.0, -8.0));
}

#[test]
fn resized_and_reordered_face_keeps_constraints_on_the_same_boundary() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &ring(false, 10.0, 8.0)).unwrap();
    let points = sk.link_points(&link);
    let original: Vec<Vec2> = points.iter().map(|p| sk.points[*p].pos).collect();
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let free = sk.add_point(Vec2::new(-8.0, -8.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: free, q: points[0] }, None).unwrap();
    let fresh: Vec<LinkGeom> = ring(true, 10.0, 8.0)
        .into_iter()
        .map(|g| match g {
            LinkGeom::Line(a, b) => LinkGeom::Line(Vec2::new(b.x * 2.0, b.y * 3.0), Vec2::new(a.x * 2.0, a.y * 3.0)),
            _ => panic!(),
        })
        .collect();
    assert!(!sk.update_link(&link, &fresh).unwrap());
    for (p, old) in points.iter().zip(original) {
        assert_eq!(sk.points[*p].pos, Vec2::new(old.x * 2.0, old.y * 3.0));
    }
    assert_eq!(ids, sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>());
    assert!(solve(&mut sk).ok());
    assert!(sk.points[free].pos.dist(Vec2::new(-16.0, -24.0)) < 1e-7);
}

#[test]
fn ambiguous_face_refresh_preserves_last_geometry_and_marks_link_lost() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &ring(true, 10.0, 9.9)).unwrap();
    let before = sk.clone();
    assert!(sk.update_link(&link, &ring(false, 10.0, 2.0)).is_err());
    assert_eq!(sk.points, before.points);
    assert_eq!(sk.curves, before.curves);
    assert!(sk.link(&link).unwrap().lost);
}

#[test]
fn large_face_permutation_is_bounded_and_preserves_geometry() {
    let mut sk = Sketch::new();
    let geom: Vec<LinkGeom> = (1..=129).flat_map(|i| square(i as f64)).collect();
    let link = sk.add_link(LinkKind::Project, face(), &geom).unwrap();
    assert!(!sk.update_link(&link, &geom).unwrap(), "ordered unchanged geometry needs no permutation scan");
    let before = sk.clone();
    let reversed: Vec<LinkGeom> = (1..=129).rev().flat_map(|i| square(i as f64)).collect();
    assert!(sk.update_link(&link, &reversed).is_err());
    assert_eq!(sk.points, before.points);
    assert_eq!(sk.curves, before.curves);
}

#[test]
fn a_small_ordered_move_of_a_large_face_updates_points_without_losing_identity() {
    let mut sk = Sketch::new();
    let geom: Vec<_> = (1..=129).flat_map(|i| square(f64::from(i))).collect();
    let link = sk.add_link(LinkKind::Project, face(), &geom).unwrap();
    let points = sk.link_points(&link);
    let ids: Vec<_> = sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect();
    let old: Vec<_> = points.iter().map(|i| sk.points[*i].pos).collect();
    let free = sk.add_point(Vec2::new(-129.0, -129.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: free, q: points[0] }, None).unwrap();
    let constraint = sk.constraints[0].clone();
    let shift = Vec2::new(1e-8, -1e-8);
    let fresh: Vec<_> = geom
        .iter()
        .map(|g| match g {
            LinkGeom::Line(a, b) => LinkGeom::Line(*a + shift, *b + shift),
            _ => panic!("line fixture"),
        })
        .collect();
    assert!(!sk.update_link(&link, &fresh).unwrap());
    assert!(!sk.link(&link).unwrap().lost);
    assert_eq!(points, sk.link_points(&link));
    assert_eq!(ids, sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect::<Vec<_>>());
    assert_eq!(sk.constraints, vec![constraint]);
    for (i, p) in points.iter().zip(&old) {
        assert_eq!(sk.points[*i].pos, *p + shift, "the change must be applied, not ignored");
    }
    let moved = sk.clone();
    let large_move: Vec<_> = fresh
        .iter()
        .map(|g| match g {
            LinkGeom::Line(a, b) => LinkGeom::Line(*a + Vec2::X, *b + Vec2::X),
            _ => panic!("line fixture"),
        })
        .collect();
    assert!(sk.update_link(&link, &large_move).is_err());
    assert_eq!(sk.points, moved.points);
    assert_eq!(sk.curves, moved.curves);
}

#[test]
fn small_moves_of_large_faces_use_relative_scale_and_apply_the_edit() {
    for (offset, delta) in [(0.0, 1e-8), (1000.0, 1e-5), (100_000.0, 1e-3)] {
        let origin = Vec2::new(offset, offset);
        let geom: Vec<_> = (1..=129)
            .flat_map(|i| square(f64::from(i)))
            .map(|g| match g {
                LinkGeom::Line(a, b) => LinkGeom::Line(a + origin, b + origin),
                _ => panic!("line fixture"),
            })
            .collect();
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &geom).unwrap();
        let points = sk.link_points(&link);
        let ids: Vec<_> = sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect();
        let old: Vec<_> = points.iter().map(|i| sk.points[*i].pos).collect();
        let free = sk.add_point(origin, None).unwrap();
        sk.add_constraint(ConstraintKind::Coincident { p: free, q: points[0] }, None).unwrap();
        let constraint = sk.constraints[0].clone();
        let shift = Vec2::new(delta, -delta);
        let fresh: Vec<_> = geom
            .into_iter()
            .map(|g| match g {
                LinkGeom::Line(a, b) => LinkGeom::Line(a + shift, b + shift),
                _ => panic!("line fixture"),
            })
            .collect();
        assert!(!sk.update_link(&link, &fresh).unwrap(), "offset={offset}");
        assert!(!sk.link(&link).unwrap().lost);
        assert_eq!(points, sk.link_points(&link));
        assert_eq!(ids, sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect::<Vec<_>>());
        assert_eq!(sk.constraints, vec![constraint]);
        for (id, old) in points.iter().zip(old) {
            assert_eq!(sk.points[*id].pos, old + shift, "offset={offset}: apply the geometry change");
        }
    }
}

#[test]
fn geometric_refresh_updates_conic_and_ellipse_scalar_values() {
    let mut sk = Sketch::new();
    let geom = |rho, minor| {
        vec![
            LinkGeom::Conic { a: Vec2::new(1.0, 1.0), apex: Vec2::new(2.0, 3.0), b: Vec2::new(4.0, 1.0), rho },
            LinkGeom::Ellipse { c: Vec2::new(10.0, 10.0), major: Vec2::new(14.0, 10.0), minor },
        ]
    };
    let link = sk.add_link(LinkKind::Project, LinkSource::Origin, &geom(0.4, 2.0)).unwrap();
    assert!(!sk.update_link(&link, &geom(0.6, 3.0)).unwrap());
    assert!(matches!(sk.curves[0].kind, CurveKind::Conic { rho, .. } if rho == 0.6));
    assert!(matches!(sk.curves[1].kind, CurveKind::Ellipse { r, .. } if r == 3.0));
}

#[test]
fn many_curves_sharing_few_points_do_not_enter_permutation_matching() {
    let mut sk = Sketch::new();
    let arc = |c: Vec2| LinkGeom::Arc { c, a: c + Vec2::X, b: c + Vec2::Y };
    let geom = vec![arc(Vec2::new(1.0, 1.0)); 513];
    let link = sk.add_link(LinkKind::Project, face(), &geom).unwrap();
    assert_eq!(sk.link_points(&link).len(), 3);
    let before = sk.clone();
    let shifted = vec![arc(Vec2::new(3.0, 3.0)); 513];
    assert!(sk.update_link(&link, &shifted).is_err());
    assert_eq!(sk.points, before.points);
    assert_eq!(sk.curves, before.curves);
    assert!(sk.link(&link).unwrap().lost);
}

#[test]
fn concentric_face_resize_keeps_inner_outer_circle_identity() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &[LinkGeom::Circle(Vec2::ZERO, 8.0), LinkGeom::Circle(Vec2::ZERO, 10.0)]).unwrap();
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect();
    assert!(!sk.update_link(&link, &[LinkGeom::Circle(Vec2::ZERO, 20.0), LinkGeom::Circle(Vec2::ZERO, 16.0)]).unwrap());
    assert!(matches!(sk.curves[0].kind, CurveKind::Circle { r, .. } if r == 16.0));
    assert!(matches!(sk.curves[1].kind, CurveKind::Circle { r, .. } if r == 20.0));
    assert_eq!(ids, sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect::<Vec<_>>());
    // Coincident circles do not have a unique boundary identity.
    let before = sk.clone();
    assert!(sk.update_link(&link, &[LinkGeom::Circle(Vec2::ZERO, 18.0), LinkGeom::Circle(Vec2::ZERO, 18.0)]).is_err());
    assert_eq!(sk.points, before.points);
    assert_eq!(sk.curves, before.curves);
}

#[test]
fn resized_dense_rim_matches_arc_centres_by_role_before_proximity() {
    let mut sk = Sketch::new();
    let geometry = |half_width: f64, x: f64| {
        let mut out = square(half_width);
        let c = Vec2::new(x, -16.5);
        let left = c - Vec2::X * 3.0;
        let right = c + Vec2::X * 3.0;
        out.push(LinkGeom::Arc { c, a: right, b: left });
        out.push(LinkGeom::Arc { c, a: left, b: right });
        out
    };
    let link = sk.add_link(LinkKind::Project, face(), &geometry(38.0, -26.5)).unwrap();
    let arcs: Vec<usize> = sk.link_curves(&link).into_iter().filter(|i| matches!(sk.curves[*i].kind, CurveKind::Arc { .. })).collect();
    let ids: Vec<String> = arcs.iter().map(|i| sk.curves[*i].id.clone()).collect();
    // The old centre is spatially closer in normalized space to a fresh endpoint.
    // Both semicircles must still keep the same shared centre and logical endpoints.
    assert!(!sk.update_link(&link, &geometry(43.0, -31.5)).unwrap());
    for i in &arcs {
        let CurveKind::Arc { c, a, b } = sk.curves[*i].kind else { panic!() };
        assert_eq!(sk.points[c].pos, Vec2::new(-31.5, -16.5));
        assert!((sk.points[a].pos.dist(sk.points[c].pos) - 3.0).abs() < 1e-9);
        assert!((sk.points[b].pos.dist(sk.points[c].pos) - 3.0).abs() < 1e-9);
    }
    assert_eq!(ids, arcs.iter().map(|i| sk.curves[*i].id.clone()).collect::<Vec<_>>());
}

#[test]
fn nested_face_resize_matches_each_loop_before_nearby_outer_vertices() {
    let rectangle = |x: f64, y: f64| {
        let p = [Vec2::new(-x, -y), Vec2::new(x, -y), Vec2::new(x, y), Vec2::new(-x, y)];
        (0..4).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 4])).collect::<Vec<_>>()
    };
    let mut sk = Sketch::new();
    let old: Vec<_> = rectangle(38.0, 28.0).into_iter().chain(rectangle(40.0, 30.0)).collect();
    let link = sk.add_link(LinkKind::Project, face(), &old).unwrap();
    let ids: Vec<_> = sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect();
    let points = sk.link_points(&link);
    let before: Vec<_> = points.iter().map(|i| sk.points[*i].pos).collect();
    let fresh: Vec<_> = rectangle(41.0, 36.0).into_iter().chain(rectangle(38.0, 33.0)).collect();
    assert!(!sk.update_link(&link, &fresh).unwrap());
    assert!(!sk.link(&link).unwrap().lost);
    for (i, p) in points.iter().zip(before) {
        let expected = if p.x.abs() == 38.0 { Vec2::new(p.x, p.y.signum() * 33.0) } else { Vec2::new(p.x.signum() * 41.0, p.y.signum() * 36.0) };
        assert_eq!(sk.points[*i].pos, expected);
    }
    assert_eq!(ids, sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect::<Vec<_>>());
}

#[test]
fn growing_face_retains_stationary_hole_arcs_and_shared_centre() {
    let geometry = |width: f64| {
        let p = [Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, 30.0), Vec2::new(0.0, 30.0)];
        let mut out: Vec<_> = (0..4).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 4])).collect();
        let c = Vec2::new(20.0, 15.0);
        out.extend([
            LinkGeom::Arc { c, a: c + Vec2::X * 5.0, b: c - Vec2::X * 5.0 },
            LinkGeom::Arc { c, a: c - Vec2::X * 5.0, b: c + Vec2::X * 5.0 },
        ]);
        out
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &geometry(40.0)).unwrap();
    let saved = sk.clone();
    assert!(!sk.update_link(&link, &geometry(50.0)).unwrap());
    assert!(!sk.link(&link).unwrap().lost);
    for i in sk.link_curves(&link) {
        assert_eq!(sk.curves[i].id, saved.curves[i].id);
        if matches!(sk.curves[i].kind, CurveKind::Arc { .. }) {
            assert_eq!(sk.curves[i], saved.curves[i]);
            for p in sk.curves[i].kind.point_ids() {
                assert_eq!(sk.points[p], saved.points[p]);
            }
        }
    }
}

#[test]
fn crossed_face_boundaries_refuse_without_retargeting_ids() {
    // A hole crossing the face's round edge from inside (9.5) and from outside (10.5).
    for x in [9.5, 10.5] {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &[LinkGeom::Circle(Vec2::ZERO, 10.0), LinkGeom::Circle(Vec2::ZERO, 1.0)]).unwrap();
        let saved = sk.clone();
        assert!(sk.update_link(&link, &[LinkGeom::Circle(Vec2::ZERO, 10.0), LinkGeom::Circle(Vec2::new(x, 0.0), 1.0)]).is_err());
        assert_eq!(sk.points, saved.points);
        assert_eq!(sk.curves, saved.curves);
        assert!(sk.link(&link).unwrap().lost);
    }
}

/// A hole whose circle is tangent to its face's outer edge touches the outer loop at one point
/// and crosses nothing (#34281): the face projects and its link stays current, for a straight
/// edge, a round one with the hole inside it, and a hole touching another hole from outside.
#[test]
fn a_hole_tangent_to_another_loop_projects_and_refreshes() {
    let rect = |x1: f64, y1: f64| {
        let p = [Vec2::ZERO, Vec2::new(x1, 0.0), Vec2::new(x1, y1), Vec2::new(0.0, y1)];
        (0..4).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 4])).collect::<Vec<_>>()
    };
    let with = |mut outer: Vec<LinkGeom>, holes: &[LinkGeom]| {
        outer.extend_from_slice(holes);
        outer
    };
    let faces = [
        with(rect(20.0, 30.0), &[LinkGeom::Circle(Vec2::new(15.0, 15.0), 5.0)]),
        with(vec![LinkGeom::Circle(Vec2::ZERO, 10.0)], &[LinkGeom::Circle(Vec2::new(9.0, 0.0), 1.0)]),
        with(rect(40.0, 30.0), &[LinkGeom::Circle(Vec2::new(10.0, 15.0), 5.0), LinkGeom::Circle(Vec2::new(20.0, 15.0), 5.0)]),
        // The edge's midpoint (20, 15), and the round edge's seam point (10, 0), lie within
        // rounding of the hole but a long way from the point of tangency: they decide nothing.
        with(rect(20.0, 30.0), &[LinkGeom::Circle(Vec2::new(15.0, 15.0001), 5.0)]),
        with(vec![LinkGeom::Circle(Vec2::ZERO, 10.0)], &[LinkGeom::Circle(Vec2::new(8.99999999955, 8.99999999985e-5), 1.0)]),
    ];
    for (n, geom) in faces.iter().enumerate() {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), geom).unwrap();
        assert_eq!(sk.link_curves(&link).len(), geom.len(), "face {n}");
        assert!(!sk.update_link(&link, geom).unwrap(), "face {n}");
        assert!(!sk.link(&link).unwrap().lost, "face {n}");
    }
    // The hole moved off the edge is followed; moved through it, it crosses and refuses.
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &faces[0]).unwrap();
    let off = with(rect(20.0, 30.0), &[LinkGeom::Circle(Vec2::new(14.0, 15.0), 5.0)]);
    sk.update_link(&link, &off).unwrap();
    assert!(!sk.link(&link).unwrap().lost);
    sk.update_link(&link, &faces[0]).unwrap();
    assert!(!sk.link(&link).unwrap().lost);
    let through = with(rect(20.0, 30.0), &[LinkGeom::Circle(Vec2::new(15.5, 15.0), 5.0)]);
    assert!(sk.update_link(&link, &through).is_err());
    assert!(sk.link(&link).unwrap().lost);
}

/// A hole tangent to its face's edge where the model has a corner point (#38026): the edge's arc
/// starts there, or the edge and the hole both end there. The link is current, for a round and a
/// straight edge, with the hole a rounding error short of the touch or past it.
#[test]
fn a_hole_tangent_to_an_edge_at_a_corner_point_projects() {
    let arc = |c: Vec2, a: Vec2, b: Vec2| LinkGeom::Arc { c, a, b };
    let circle = |c: Vec2, r: f64, seam: Vec2| {
        let far = c - (seam - c).normalized().unwrap() * r;
        [arc(c, seam, far), arc(c, far, seam)]
    };
    let mut faces = Vec::new();
    for turn in [0.0, 0.3, 2.0, 3.5] {
        let d = Vec2::from_angle(turn);
        for gap in [-5e-8, -1e-9, 0.0, 1e-9, 5e-8] {
            let (o, hole) = (Vec2::new(3.0, -7.0), Vec2::new(3.0, -7.0) + d * (9.0 + gap));
            let corner = o + d * 10.0;
            // The hole is a whole circle, and the edge's first arc starts a hair past the touch.
            let past = o + Vec2::from_angle(turn + 1e-10) * 10.0;
            faces.push([circle(o, 10.0, past).to_vec(), vec![LinkGeom::Circle(hole, 1.0)]].concat());
            // Both circles end at the corner.
            faces.push([circle(o, 10.0, corner), circle(hole, 1.0, corner)].concat());
            // A straight edge, split at the corner, that the hole ends at too.
            let (side, foot) = (d.perp() * 20.0, corner - d * 30.0);
            let p = [corner - side, corner, corner + side, foot + side, foot - side];
            let plate = (0..5).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 5])).collect::<Vec<_>>();
            faces.push([plate, circle(hole, 1.0, corner).to_vec()].concat());
        }
    }
    for (n, geom) in faces.iter().enumerate() {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), geom).unwrap();
        assert_eq!(sk.link_curves(&link).len(), geom.len(), "face {n}");
        assert!(sk.update_link(&link, geom).is_ok(), "face {n}");
        assert!(!sk.link(&link).unwrap().lost, "face {n}");
    }
}

/// Loops that share a corner and also cross, or touch at another place, are still refused
/// (#38026): only a tangency at the shared corner itself is a plain touch.
#[test]
fn loops_that_share_a_corner_and_meet_elsewhere_are_refused() {
    let arc = |c: Vec2, a: Vec2, b: Vec2| LinkGeom::Arc { c, a, b };
    let v = Vec2::new;
    let edge =
        [arc(Vec2::ZERO, v(10.0, 0.0), v(0.0, 10.0)), arc(Vec2::ZERO, v(0.0, 10.0), v(0.0, -10.0)), arc(Vec2::ZERO, v(0.0, -10.0), v(10.0, 0.0))];
    // A circle through the corner (10, 0) that crosses the edge there and once more.
    let crossing = [arc(v(10.0, 1.0), v(10.0, 0.0), v(10.0, 2.0)), arc(v(10.0, 1.0), v(10.0, 2.0), v(10.0, 0.0))];
    // A hole from the corner to the far side of the edge, touching it at (-10, 0).
    let touching =
        [LinkGeom::Line(v(10.0, 0.0), v(-9.0, 1.0)), arc(v(-9.0, 0.0), v(-9.0, 1.0), v(-9.0, -1.0)), LinkGeom::Line(v(-9.0, -1.0), v(10.0, 0.0))];
    for (name, hole) in [("crossing", &crossing[..]), ("touching elsewhere", &touching[..])] {
        let geom = [&edge[..], hole].concat();
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &geom).unwrap();
        assert!(sk.update_link(&link, &geom).is_err(), "{name}");
        assert!(sk.link(&link).unwrap().lost, "{name}");
    }
}

/// A plate with a block and a pad joined on it: the pad's corner meets the block's corner
/// (#20619). Both footprints are inner loops that share one vertex when `pad_x` is 30, and
/// overlap the block's edge when it is 29.
fn corner_face(pad_x: f64) -> Vec<LinkGeom> {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let p = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
        (0..4).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 4])).collect::<Vec<_>>()
    };
    let mut g = rect(0.0, 0.0, 50.0, 40.0);
    g.extend(rect(15.0, 10.0, 30.0, 25.0));
    g.extend(rect(pad_x, 25.0, pad_x + 6.0, 31.0));
    g
}

/// `geom` with every line moved by `by`, so shared corners stay shared.
fn moved(geom: Vec<LinkGeom>, by: Vec2) -> Vec<LinkGeom> {
    geom.into_iter()
        .map(|g| match g {
            LinkGeom::Line(a, b) => LinkGeom::Line(a + by, b + by),
            other => other,
        })
        .collect()
}

fn link_positions(sk: &Sketch, link: &str) -> Vec<Vec2> {
    sk.link_points(link).iter().map(|p| sk.points[*p].pos).collect()
}

#[test]
fn face_with_two_inner_loops_meeting_at_one_corner_projects_and_refreshes() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &corner_face(30.0)).unwrap();
    assert_eq!(sk.link_curves(&link).len(), 12);
    // The corner is one shared point: 11 points, not 12.
    assert_eq!(sk.link_points(&link).len(), 11);
    // Re-reading the same face is not refused and keeps the link current.
    assert!(!sk.update_link(&link, &corner_face(30.0)).unwrap());
    assert!(!sk.link(&link).unwrap().lost);
    // A pad that overlaps the block instead of touching it still refuses.
    let saved = sk.clone();
    assert!(sk.update_link(&link, &corner_face(29.0)).is_err());
    assert_eq!(sk.points, saved.points);
    assert_eq!(sk.curves, saved.curves);
    assert!(sk.link(&link).unwrap().lost);
}

#[test]
fn corner_face_with_a_hole_level_with_a_corner_refreshes_unchanged() {
    // A hole whose centre is level with the block's bottom edge (#21213): the circle's seam
    // point lies on that edge's line, which is no vertex of the circle and decides nothing.
    // A square hole with corners on that line has real vertices there: the other edges decide.
    let square = |x: f64, y: f64| {
        let p = [Vec2::new(x, y), Vec2::new(x + 4.0, y), Vec2::new(x + 4.0, y + 4.0), Vec2::new(x, y + 4.0)];
        (0..4).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 4])).collect::<Vec<_>>()
    };
    let holes = [vec![LinkGeom::Circle(Vec2::new(40.0, 10.0), 2.0)], vec![LinkGeom::Circle(Vec2::new(5.0, 35.0), 2.0)], square(38.0, 10.0)];
    for (n, hole) in holes.into_iter().enumerate() {
        let mut with_hole = corner_face(30.0);
        with_hole.extend(hole);
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &with_hole).unwrap();
        assert!(!sk.update_link(&link, &with_hole).unwrap(), "hole {n}");
        assert!(!sk.link(&link).unwrap().lost, "hole {n}");
    }
}

#[test]
fn corner_face_reread_within_rounding_keeps_its_saved_points_and_a_real_move_follows() {
    // The face of a sweep cut that two touching profiles made reads back a few billionths of a
    // millimetre off what the sketch saved, and the next feature (a sweep from that sketch,
    // #15049) is built from those coordinates: rounding is not a change there.
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &corner_face(30.0)).unwrap();
    let saved = link_positions(&sk, &link);
    let noise = Vec2::new(3e-9, -2e-9);
    assert!(!sk.update_link(&link, &moved(corner_face(30.0), noise)).unwrap());
    assert!(!sk.link(&link).unwrap().lost);
    assert_eq!(link_positions(&sk, &link), saved, "rounding leaves the saved points where they were");
    // A move beyond that is followed, as for any face.
    let shift = Vec2::new(5e-7, 0.0);
    assert!(!sk.update_link(&link, &moved(corner_face(30.0), shift)).unwrap());
    for (now, before) in link_positions(&sk, &link).into_iter().zip(&saved) {
        assert!(now.dist(*before + shift) < 1e-12, "{now:?} moved from {before:?}");
    }
    // A circle on that face still takes a new radius while its points stay as saved.
    let mut with_hole = corner_face(30.0);
    with_hole.push(LinkGeom::Circle(Vec2::new(5.0, 35.0), 2.0));
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &with_hole).unwrap();
    let saved = link_positions(&sk, &link);
    let mut resized = corner_face(30.0);
    resized.push(LinkGeom::Circle(Vec2::new(5.0, 35.0), 2.000002));
    assert!(!sk.update_link(&link, &resized).unwrap());
    assert_eq!(link_positions(&sk, &link), saved);
    assert!(sk.curves.iter().any(|c| matches!(c.kind, CurveKind::Circle { r, .. } if (r - 2.000002).abs() < 1e-12)), "the radius follows the face");
    // A face whose loops do not touch has no such exception: it takes what it is read as.
    let mut plain = Sketch::new();
    let rim = plain.add_link(LinkKind::Project, face(), &ring(true, 10.0, 8.0)).unwrap();
    let was = link_positions(&plain, &rim);
    assert!(!plain.update_link(&rim, &moved(ring(true, 10.0, 8.0), noise)).unwrap());
    for (now, before) in link_positions(&plain, &rim).into_iter().zip(&was) {
        assert!(now.dist(*before + noise) < 1e-12);
    }
}

#[test]
fn resized_rounded_rim_retains_inner_outer_roles_with_shared_arc_centres() {
    let rounded = |x: f64, y: f64, r: f64| {
        let centres = [Vec2::new(x - r, -y + r), Vec2::new(x - r, y - r), Vec2::new(-x + r, y - r), Vec2::new(-x + r, -y + r)];
        let mut out = Vec::new();
        for i in 0..4 {
            let start = -std::f64::consts::FRAC_PI_2 + i as f64 * std::f64::consts::FRAC_PI_2;
            let previous = centres[(i + 3) % 4] + Vec2::from_angle(start) * r;
            let a = centres[i] + Vec2::from_angle(start) * r;
            let b = centres[i] + Vec2::from_angle(start + std::f64::consts::FRAC_PI_2) * r;
            out.push(LinkGeom::Line(previous, a));
            out.push(LinkGeom::Arc { c: centres[i], a, b });
        }
        out
    };
    let mut sk = Sketch::new();
    let old: Vec<_> = rounded(38.0, 28.0, 2.0).into_iter().chain(rounded(40.0, 30.0, 4.0)).collect();
    let link = sk.add_link(LinkKind::Project, face(), &old).unwrap();
    let curves = sk.link_curves(&link);
    let ids: Vec<_> = curves.iter().map(|i| sk.curves[*i].id.clone()).collect();
    let fresh: Vec<_> = rounded(41.0, 36.0, 4.0).into_iter().chain(rounded(38.0, 33.0, 1.0)).collect();
    assert!(!sk.update_link(&link, &fresh).unwrap());
    assert!(!sk.link(&link).unwrap().lost);
    assert_eq!(ids, sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect::<Vec<_>>());
    for (old, fresh) in curves.iter().zip(rounded(38.0, 33.0, 1.0).into_iter().chain(rounded(41.0, 36.0, 4.0))) {
        match (&sk.curves[*old].kind, fresh) {
            (CurveKind::Line { a, b }, LinkGeom::Line(p, q)) => {
                assert!(sk.points[*a].pos.dist(p) < 1e-10);
                assert!(sk.points[*b].pos.dist(q) < 1e-10);
            }
            (CurveKind::Arc { c, a, b }, LinkGeom::Arc { c: p, a: q, b: r }) => {
                assert!(sk.points[*c].pos.dist(p) < 1e-10);
                assert!(sk.points[*a].pos.dist(q) < 1e-10);
                assert!(sk.points[*b].pos.dist(r) < 1e-10);
            }
            _ => panic!(),
        }
    }
}

#[test]
fn far_translated_small_hole_crossing_long_edge_is_not_certified_separate() {
    let mut sk = Sketch::new();
    let p = [Vec2::new(-1e8, 1.0), Vec2::new(1e8, 1.0), Vec2::new(1e8, 10.0), Vec2::new(-1e8, 10.0)];
    let mut old: Vec<_> = (0..4).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 4])).collect();
    old.push(LinkGeom::Circle(Vec2::new(1e6, 5.0), 2.0));
    let link = sk.add_link(LinkKind::Project, face(), &old).unwrap();
    let saved = sk.clone();
    let mut fresh: Vec<_> = (0..4).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 4])).collect();
    fresh.push(LinkGeom::Circle(Vec2::new(1e6, 0.0), 2.0));
    assert!(sk.update_link(&link, &fresh).is_err());
    assert_eq!(sk.points, saved.points);
    assert_eq!(sk.curves, saved.curves);
    assert!(sk.link(&link).unwrap().lost);
}

#[test]
fn equal_nested_sibling_candidates_remain_ambiguous_after_loop_classification() {
    let mut sk = Sketch::new();
    let link = sk
        .add_link(
            LinkKind::Project,
            face(),
            &[LinkGeom::Circle(Vec2::ZERO, 10.0), LinkGeom::Circle(Vec2::new(-2.0, 0.0), 1.0), LinkGeom::Circle(Vec2::new(2.0, 0.0), 1.0)],
        )
        .unwrap();
    let saved = sk.clone();
    assert!(
        sk.update_link(
            &link,
            &[LinkGeom::Circle(Vec2::ZERO, 10.0), LinkGeom::Circle(Vec2::new(0.0, -2.0), 1.0), LinkGeom::Circle(Vec2::new(0.0, 2.0), 1.0)]
        )
        .is_err()
    );
    assert_eq!(sk.points, saved.points);
    assert_eq!(sk.curves, saved.curves);
    assert!(sk.link(&link).unwrap().lost);
}

#[test]
fn tiny_circle_crossing_huge_round_boundary_is_not_certified_separate() {
    let mut sk = Sketch::new();
    let direction = Vec2::new(std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
    let link = sk.add_link(LinkKind::Project, face(), &[LinkGeom::Circle(Vec2::ZERO, 1e8), LinkGeom::Circle(direction * (1e8 + 10.0), 2.0)]).unwrap();
    let saved = sk.clone();
    assert!(sk.update_link(&link, &[LinkGeom::Circle(Vec2::ZERO, 1e8), LinkGeom::Circle(direction * (1e8 + 1.0), 2.0)]).is_err());
    assert_eq!(sk.points, saved.points);
    assert_eq!(sk.curves, saved.curves);
    assert!(sk.link(&link).unwrap().lost);
}

#[test]
fn huge_loop_does_not_make_nearby_bowtie_edges_topologically_adjacent() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &square(10.0)).unwrap();
    let saved = sk.clone();
    let p = [
        Vec2::ZERO,
        Vec2::new(0.04, 0.04),
        Vec2::new(0.0, 0.04),
        Vec2::new(0.04, 0.0),
        Vec2::new(9e8, 0.0),
        Vec2::new(9e8, 10.0),
        Vec2::new(0.0, 10.0),
    ];
    let crossed: Vec<_> = (0..p.len()).map(|i| LinkGeom::Line(p[i], p[(i + 1) % p.len()])).collect();
    assert!(sk.update_link(&link, &crossed).is_err());
    assert_eq!(sk.points, saved.points);
    assert_eq!(sk.curves, saved.curves);
    assert!(sk.link(&link).unwrap().lost);
}

#[test]
fn edge_on_face_lays_out_as_one_silhouette_line_and_stays_current() {
    let mut sk = Sketch::new();
    // A vertical wall seen from above: its top and bottom edges project onto the same segment,
    // its vertical edges onto points.
    let (a, b) = (Vec2::new(40.0, 0.0), Vec2::new(40.0, 30.0));
    let wall = vec![LinkGeom::Line(a, b), LinkGeom::Line(b, b), LinkGeom::Line(b, a), LinkGeom::Line(a, a)];
    let link = sk.add_link(LinkKind::Project, face(), &wall).unwrap();
    assert_eq!(sk.link_curves(&link).len(), 1);
    assert!(!sk.update_link(&link, &wall).unwrap(), "the same silhouette keeps its curve");
    assert!(!sk.link(&link).unwrap().lost);
    // A notched wall seen edge-on: overlapping pieces along one line, still one line end to end.
    let notched = [(0.0, 12.0), (8.0, 20.0), (18.0, 30.0), (5.0, 25.0)]
        .into_iter()
        .flat_map(|(y0, y1)| [LinkGeom::Line(Vec2::new(40.0, y0), Vec2::new(40.0, y1)), LinkGeom::Line(Vec2::new(40.0, y1), Vec2::new(40.0, y0))])
        .collect::<Vec<_>>();
    assert!(!sk.update_link(&link, &notched).unwrap(), "the same line keeps its curve");
    let [ci] = sk.link_curves(&link)[..] else { panic!("one line") };
    let CurveKind::Line { a, b } = sk.curves[ci].kind else { panic!("a line") };
    let ends = [sk.points[a].pos, sk.points[b].pos];
    assert!(ends.contains(&Vec2::new(40.0, 0.0)) && ends.contains(&Vec2::new(40.0, 30.0)), "{ends:?}");
    assert!(!sk.link(&link).unwrap().lost);
    // Turned to face the sketch, the wall is its rectangle again.
    assert!(sk.update_link(&link, &square(10.0)).unwrap());
    assert_eq!(sk.link_curves(&link).len(), 4);
    assert!(!sk.link(&link).unwrap().lost);
}

/// A face with a hole cut through the hole by the sketch plane: its section is two pieces on
/// one line, one each side of the hole. Only a projection seen edge-on is one line end to end;
/// a section keeps the gap (#14282).
#[test]
fn intersected_face_with_a_hole_keeps_both_pieces_on_one_line() {
    // A pipe's top ring (bore 10, outside 22) cut through its axis.
    let section = vec![LinkGeom::Line(Vec2::new(-22.0, 40.0), Vec2::new(-10.0, 40.0)), LinkGeom::Line(Vec2::new(10.0, 40.0), Vec2::new(22.0, 40.0))];
    let ends = |sk: &Sketch, link: &str| -> Vec<[Vec2; 2]> {
        sk.link_curves(link)
            .iter()
            .map(|c| match sk.curves[*c].kind {
                CurveKind::Line { a, b } => [sk.points[a].pos, sk.points[b].pos],
                _ => panic!("a line"),
            })
            .collect()
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Intersect, face(), &section).unwrap();
    let pieces = [[Vec2::new(-22.0, 40.0), Vec2::new(-10.0, 40.0)], [Vec2::new(10.0, 40.0), Vec2::new(22.0, 40.0)]];
    assert_eq!(ends(&sk, &link), pieces, "one line each side of the hole");
    assert!(!sk.update_link(&link, &section).unwrap(), "the same section keeps its curves");
    assert_eq!(ends(&sk, &link), pieces);
    assert!(!sk.link(&link).unwrap().lost);
    // Intersecting the same face again finds both pieces already there, so nothing is added.
    assert!(sk.link_geometry_or_points_present(&section, &face(), None), "the section is already linked");
    // Projected, the same ring seen edge-on is still one line end to end.
    let projected = sk.add_link(LinkKind::Project, face(), &section).unwrap();
    let [[a, b]] = ends(&sk, &projected)[..] else { panic!("one line") };
    assert!([a, b].contains(&Vec2::new(-22.0, 40.0)) && [a, b].contains(&Vec2::new(22.0, 40.0)), "{a:?} {b:?}");
}

/// A conic that comes with a link (projected geometry) takes the curve prefix `n` like a drawn
/// one, not the constraints' `k` (#6173).
#[test]
fn linked_conic_curves_take_the_n_prefix_not_the_constraints_k() {
    let mut sk = Sketch::new();
    let geom = vec![
        LinkGeom::Line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
        LinkGeom::Conic { a: Vec2::new(10.0, 0.0), apex: Vec2::new(15.0, 4.0), b: Vec2::new(20.0, 0.0), rho: 0.5 },
    ];
    let link = sk.add_link(LinkKind::Project, LinkSource::Origin, &geom).unwrap();
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(ids, vec!["l1".to_string(), "n1".to_string()], "linked curve ids");
}

/// A face seen edge-on was saved as two lines on the same two points, one each way, and is one
/// line now. Re-resolving it must not give the first line a new id: an offset names it as its
/// source, and lost it ("an offset source vanished or changed shape").
#[test]
fn edge_on_face_saved_as_a_line_pair_keeps_the_line_an_offset_follows() {
    let (a, b) = (Vec2::new(5.0, 5.0), Vec2::new(15.0, 5.0));
    let mut sk = Sketch::new();
    // `add_link` makes one line of a reversed pair, so lay the pair out the way a saved file has it.
    let link = "j1".to_string();
    let (pa, pb) = (sk.add_point(a, None).unwrap(), sk.add_point(b, None).unwrap());
    for (from, to, id) in [(pa, pb, "l1"), (pb, pa, "l2")] {
        let c = sk.add_line_pts(from, to, Some(id)).unwrap();
        sk.curves[c].link = Some(link.clone());
    }
    for point in [pa, pb] {
        sk.points[point].link = Some(link.clone());
    }
    sk.links.push(Link {
        sketch_placements: Vec::new(),
        id: link.clone(),
        kind: LinkKind::Project,
        source: face(),
        face_name: None,
        edge_name: None,
        vertex_name: None,
        curve_edges: Vec::new(),
        profile_boundary: Vec::new(),
        auto_face: false,
        lost: false,
        name_dropped: false,
        placement: None,
        frozen: false,
        hidden: false,
        omit_edges: Vec::new(),
        scan_fit: false,
        section: crate::SectionReading::Exact,
        read_planes: None,
    });
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(ids.len(), 2, "the saved link holds the pair");
    let (p, q) = (sk.add_point(Vec2::new(5.0, 3.0), None).unwrap(), sk.add_point(Vec2::new(15.0, 3.0), None).unwrap());
    let out = sk.add_line_pts(p, q, None).unwrap();
    let out_id = sk.curves[out].id.clone();
    sk.offsets.push(crate::offset::OffsetChain {
        sources: vec![(ids[0].clone(), true)],
        outputs: vec![out_id],
        distance: -2.0,
        closed: false,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    sk.refresh_offsets().unwrap();

    sk.update_link(&link, &[LinkGeom::Line(a, Vec2::new(17.0, 5.0))]).unwrap();

    let kept: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(kept, vec![ids[0].clone()], "the first line keeps its id");
    sk.refresh_offsets().unwrap();
    let end = sk.points[sk.link_points(&link)[1]].pos;
    assert_eq!(end, Vec2::new(17.0, 5.0), "the line moved to the new geometry");
}

/// #5388: a circle the user drew on a projected hole's centre survives when the face changes
/// shape and its projection is rebuilt (a second hole added to the face). It stays on that
/// hole's centre while the hole is there, and on a free point where it was once it is gone.
#[test]
fn rebuilt_face_keeps_a_users_circle_on_its_projected_centre() {
    let mut sk = Sketch::new();
    let hole = |c: Vec2| LinkGeom::Circle(c, 2.1);
    let face_with = |holes: &[Vec2]| square(15.0).into_iter().chain(holes.iter().map(|c| hole(*c))).collect::<Vec<_>>();
    let link = sk.add_link(LinkKind::Project, face(), &face_with(&[Vec2::ZERO])).unwrap();
    // The projected hole's centre point.
    let centre = sk
        .link_curves(&link)
        .into_iter()
        .find_map(|i| match sk.curves[i].kind {
            CurveKind::Circle { c, .. } => Some(c),
            _ => None,
        })
        .unwrap();
    let mine = sk.add_curve(CurveKind::Circle { c: centre, r: 5.25 }, Some("c_mine")).unwrap();
    assert!(sk.curves[mine].link.is_none());
    // The face gains two more holes: the projection's shape changes, so it is rebuilt.
    assert!(sk.update_link(&link, &face_with(&[Vec2::ZERO, Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0)])).unwrap());
    let centre_of_mine = |sk: &Sketch| {
        let kept = sk.curves.iter().find(|c| c.id == "c_mine").expect("the user's circle survives the rebuild");
        assert!(kept.link.is_none());
        match kept.kind {
            CurveKind::Circle { c, r } => {
                assert_eq!(r, 5.25);
                assert!(sk.points[c].pos.len() < 1e-9, "still at the hole's centre: {:?}", sk.points[c].pos);
                c
            }
            ref k => panic!("not a circle: {k:?}"),
        }
    };
    let c = centre_of_mine(&sk);
    assert_eq!(sk.points[c].link.as_deref(), Some(link.as_str()), "it stays on the hole's projected centre");
    assert_eq!(sk.link_curves(&link).len(), 4 + 3, "the projection is the new outline and holes");
    // The hole it was drawn on goes: the circle stays where it was, on a point of its own.
    assert!(sk.update_link(&link, &face_with(&[Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0)])).unwrap());
    let c = centre_of_mine(&sk);
    assert!(sk.points[c].link.is_none() && !sk.points[c].fixed, "it sits on a point of its own, not a projected one");
}

/// #12086: the bottom face of a holder, an arm 2 thick along a hole's ring, projected into a
/// sketch. The ring's diameter `d` drives the outline: the arm's end corners are 2 apart, at
/// (55 + s, -9 + s) and (55 + s, -7 + s), with `s` = (10 - d) / 2. Made smaller (d 10 to 8),
/// the outline's box shrinks with it, and in box-relative terms each end corner lands nearer
/// to where the other one goes. The lines leave the two corners in different directions, so they
/// are not confused: the projection follows, keeping its ids and a point drawn on a corner.
#[test]
fn a_face_with_a_thin_arm_follows_its_body_made_smaller() {
    let holder = |d: f64| -> Vec<LinkGeom> {
        let (r, s) = (d / 2.0, (10.0 - d) / 2.0);
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let hole = r - 2.0;
        vec![
            LinkGeom::Line(p(-r, 0.0), p(-r, -67.0 + s)),
            LinkGeom::Line(p(-r, -67.0 + s), p(-3.0 + s, -67.0 + s)),
            LinkGeom::Arc { c: Vec2::ZERO, a: p(r, 0.0), b: p(-r, 0.0) },
            LinkGeom::Line(p(-3.0 + s, -67.0 + s), p(-3.0 + s, -9.0 + s)),
            LinkGeom::Line(p(-3.0 + s, -9.0 + s), p(55.0 + s, -9.0 + s)),
            LinkGeom::Line(p(r, -7.0 + s), p(r, 0.0)),
            LinkGeom::Line(p(55.0 + s, -7.0 + s), p(r, -7.0 + s)),
            LinkGeom::Line(p(55.0 + s, -9.0 + s), p(55.0 + s, -7.0 + s)),
            LinkGeom::Arc { c: Vec2::ZERO, a: p(-hole, 0.0), b: p(hole, 0.0) },
            LinkGeom::Arc { c: Vec2::ZERO, a: p(hole, 0.0), b: p(-hole, 0.0) },
        ]
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &holder(10.0)).unwrap();
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let corner = |sk: &Sketch, at: Vec2| sk.link_points(&link).into_iter().find(|p| sk.points[*p].pos.dist(at) < 1e-9).unwrap();
    let upper = corner(&sk, Vec2::new(55.0, -7.0));
    let lower = corner(&sk, Vec2::new(55.0, -9.0));
    let free = sk.add_point(Vec2::new(55.0, -7.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: free, q: upper }, None).unwrap();

    assert_eq!(sk.update_link(&link, &holder(8.0)).map_err(|e| e.to_string()), Ok(false), "the same outline, moved");
    assert!(!sk.link(&link).unwrap().lost);
    assert_eq!(ids, sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>());
    assert!(sk.points[upper].pos.dist(Vec2::new(56.0, -6.0)) < 1e-9, "{:?}", sk.points[upper].pos);
    assert!(sk.points[lower].pos.dist(Vec2::new(56.0, -8.0)) < 1e-9, "{:?}", sk.points[lower].pos);
    assert!(solve(&mut sk).ok());
    assert!(sk.points[free].pos.dist(Vec2::new(56.0, -6.0)) < 1e-7, "{:?}", sk.points[free].pos);
}

/// #13471: a face taken with `Intersect` is the face's section with the sketch plane: an open
/// chain of segments, which no closed boundary describes. The refresh that follows closing the
/// sketcher must not read that chain as an ambiguous projected boundary and lose the link.
#[test]
fn an_intersected_face_section_keeps_its_link_across_a_refresh() {
    let section = vec![LinkGeom::Line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)), LinkGeom::Line(Vec2::new(10.0, 0.0), Vec2::new(10.0, 6.0))];
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Intersect, face(), &section).unwrap();
    assert_eq!(sk.update_link(&link, &section).map_err(|e| e.to_string()), Ok(false), "the same section keeps the link");
    assert!(!sk.link(&link).unwrap().lost, "the link is not lost");
}

/// #13471: the same section, bigger, as the body it comes from grows: the link follows it.
#[test]
fn an_intersected_face_section_follows_a_resized_body() {
    let section = |size: f64| -> Vec<LinkGeom> {
        vec![LinkGeom::Line(Vec2::new(0.0, 0.0), Vec2::new(size, 0.0)), LinkGeom::Line(Vec2::new(size, 0.0), Vec2::new(size, size * 0.6))]
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Intersect, face(), &section(10.0)).unwrap();
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let corner = sk.link_points(&link).into_iter().find(|p| sk.points[*p].pos.dist(Vec2::new(10.0, 0.0)) < 1e-9).unwrap();
    assert_eq!(sk.update_link(&link, &section(12.0)).map_err(|e| e.to_string()), Ok(false), "the grown section keeps the link");
    assert!(!sk.link(&link).unwrap().lost, "the link is not lost");
    assert_eq!(ids, sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>(), "the curves keep their ids");
    assert!(sk.points[corner].pos.dist(Vec2::new(12.0, 0.0)) < 1e-9, "{:?}", sk.points[corner].pos);
}

/// The lines at a point leave it the same ways only when each direction matches a different
/// one: two nearly parallel lines at a sharp corner don't both match one line while the other
/// line turned round.
#[test]
fn leaving_directions_match_one_to_one() {
    let (right, left, up) = (Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0), Vec2::new(0.0, 1.0));
    let near_right = Vec2::new(0.995, 0.0998);
    assert!(super::loops::same_leaving(&[right, up], &[up, right]), "the same lines, read in another order");
    assert!(super::loops::same_leaving(&[right, near_right], &[near_right, right]));
    assert!(!super::loops::same_leaving(&[right, near_right], &[right, left]), "one line turned round");
    assert!(!super::loops::same_leaving(&[right, up], &[right, up, left]));
    assert!(super::loops::same_leaving(&[], &[]));
}

/// #17732: a projected outline set to construction stays construction when the link is rebuilt
/// because the face changed shape (a notch splits its bottom edge). Were it to turn into
/// profile geometry, a circle drawn around the plate would extrude the disc minus the plate.
/// The hole's rim, saved as two halves, keeps them (#18250) and stays profile geometry.
#[test]
fn a_rebuilt_link_keeps_its_curves_set_to_construction() {
    let mut sk = Sketch::new();
    let (east, west) = (Vec2::new(5.0, 0.0), Vec2::new(-5.0, 0.0));
    let corners = [Vec2::new(-20.0, -10.0), Vec2::new(20.0, -10.0), Vec2::new(20.0, 10.0), Vec2::new(-20.0, 10.0)];
    let mut saved: Vec<LinkGeom> = (0..4).map(|k| LinkGeom::Line(corners[k], corners[(k + 1) % 4])).collect();
    saved.push(LinkGeom::Arc { c: Vec2::ZERO, a: east, b: west });
    saved.push(LinkGeom::Arc { c: Vec2::ZERO, a: west, b: east });
    let face = LinkSource::Edge { body: "Body1".into(), at: Vec3::new(5.0, 0.0, 0.0) };
    let link = sk.add_link(LinkKind::Project, face, &saved).unwrap();
    let outline: Vec<String> =
        sk.link_curves(&link).iter().filter(|c| matches!(sk.curves[**c].kind, CurveKind::Line { .. })).map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(outline.len(), 4);
    for c in sk.link_curves(&link) {
        if matches!(sk.curves[c].kind, CurveKind::Line { .. }) {
            sk.curves[c].construction = true;
        }
    }
    let notch = Vec2::new(0.0, -10.0);
    let mut now = vec![LinkGeom::Line(corners[0], notch), LinkGeom::Line(notch, corners[1])];
    now.extend((1..4).map(|k| LinkGeom::Line(corners[k], corners[(k + 1) % 4])));
    now.push(LinkGeom::Circle(Vec2::ZERO, 5.0));
    assert!(sk.update_link(&link, &now).unwrap());
    for id in &outline {
        let c = sk.curves.iter().find(|c| &c.id == id).unwrap_or_else(|| panic!("{id} is still in the sketch"));
        assert!(c.construction, "{id} is still construction after the rebuild");
    }
    let rim: Vec<usize> = sk.link_curves(&link).iter().copied().filter(|c| matches!(sk.curves[*c].kind, CurveKind::Arc { .. })).collect();
    assert_eq!(rim.len(), 2, "the rim's two halves");
    assert!(rim.iter().all(|c| !sk.curves[*c].construction));
}

/// #17172 made a fresh projection of a closed circular edge one circle, not its two halves. A
/// saved sketch's halves stay halves when the edge is read again as that circle (#18250):
/// others name each half by id. Both keep their ids, a dimension on the second half stays on
/// it, and a line drawn to a point where the halves meet keeps its end there.
#[test]
fn a_circle_saved_as_two_halves_keeps_its_halves_and_what_was_on_them() {
    let mut sk = Sketch::new();
    let (east, west) = (Vec2::new(5.0, 0.0), Vec2::new(-5.0, 0.0));
    let halves = [LinkGeom::Arc { c: Vec2::ZERO, a: east, b: west }, LinkGeom::Arc { c: Vec2::ZERO, a: west, b: east }];
    let rim = LinkSource::Edge { body: "Body1".into(), at: Vec3::new(5.0, 0.0, 0.0) };
    let link = sk.add_link(LinkKind::Project, rim, &halves).unwrap();
    let [first, second] = sk.link_curves(&link)[..] else { panic!("two halves") };
    let ids = [sk.curves[first].id.clone(), sk.curves[second].id.clone()];
    let CurveKind::Arc { b: split, .. } = sk.curves[first].kind else { panic!("an arc") };
    sk.add_constraint(ConstraintKind::Diameter { c: second, value: 10.0 }, None).unwrap();
    let start = sk.add_point(Vec2::new(-20.0, 0.0), None).unwrap();
    let line = sk.add_line_pts(start, split, None).unwrap();
    let line = sk.curves[line].id.clone();
    sk.update_link(&link, &[LinkGeom::Circle(Vec2::ZERO, 5.0)]).unwrap();
    let kept: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(kept, ids, "both halves keep their ids");
    let second = sk.curve_index(&ids[1]).unwrap();
    assert!(sk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::Diameter { c, .. } if c == second)), "{:?}", sk.constraints);
    let line = sk.curve_index(&line).unwrap();
    let CurveKind::Line { b: end, .. } = sk.curves[line].kind else { panic!("a line") };
    let CurveKind::Arc { b: split, .. } = sk.curves[sk.curve_index(&ids[0]).unwrap()].kind else { panic!("an arc") };
    assert_eq!(end, split, "the line still ends where the halves meet");
    assert!(solve(&mut sk).ok());
    assert!(sk.points[end].pos.dist(west) < 1e-9);
}

/// #18250: a saved sketch with a closed offset of a projected circle's two halves. Re-read as
/// one circle (#17175), the halves would fold into it and the offset lose its sources ("an
/// offset source vanished or changed shape"). The halves stay, split where they were, and the
/// offset follows the circle when it grows.
#[test]
fn halves_of_a_projected_circle_an_offset_follows_stay_halves() {
    let mut sk = Sketch::new();
    let (east, west) = (Vec2::new(5.0, 0.0), Vec2::new(-5.0, 0.0));
    let halves = [LinkGeom::Arc { c: Vec2::ZERO, a: east, b: west }, LinkGeom::Arc { c: Vec2::ZERO, a: west, b: east }];
    let rim = LinkSource::Edge { body: "Body1".into(), at: Vec3::new(5.0, 0.0, 0.0) };
    let link = sk.add_link(LinkKind::Project, rim, &halves).unwrap();
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(ids.len(), 2, "two halves");
    let (ie, iw) = (Vec2::new(4.0, 0.0), Vec2::new(-4.0, 0.0));
    let upper = sk.add_arc(Vec2::ZERO, ie, iw, [None; 3], None).unwrap();
    let CurveKind::Arc { c, a: e, b: w } = sk.curves[upper].kind else { panic!("an arc") };
    let lower = sk.add_arc(Vec2::ZERO, iw, ie, [Some(c), Some(w), Some(e)], None).unwrap();
    let outputs = vec![sk.curves[upper].id.clone(), sk.curves[lower].id.clone()];
    sk.offsets.push(crate::offset::OffsetChain {
        sources: vec![(ids[0].clone(), true), (ids[1].clone(), true)],
        outputs: outputs.clone(),
        distance: 1.0,
        closed: true,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    sk.refresh_offsets().unwrap();

    sk.update_link(&link, &[LinkGeom::Circle(Vec2::ZERO, 6.0)]).unwrap();

    let kept: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(kept, ids, "both halves keep their ids");
    sk.refresh_offsets().unwrap();
    for id in &outputs {
        let CurveKind::Arc { c, a, .. } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("an arc") };
        assert!((sk.points[c].pos.dist(sk.points[a].pos) - 5.0).abs() < 1e-9, "the offset follows the larger circle");
    }
}

/// #18250: a face's two concentric rims saved as halves, which a feature names as profile loops
/// by curve id. Read again as two circles, each rim keeps its two halves and their ids.
#[test]
fn concentric_rims_saved_as_halves_keep_their_ids_read_again_as_circles() {
    let mut sk = Sketch::new();
    let rim = |r: f64| {
        [
            LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(r, 0.0), b: Vec2::new(-r, 0.0) },
            LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(-r, 0.0), b: Vec2::new(r, 0.0) },
        ]
    };
    let saved: Vec<LinkGeom> = rim(10.0).into_iter().chain(rim(4.0)).collect();
    let link = sk.add_link(LinkKind::Project, face(), &saved).unwrap();
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(ids.len(), 4, "two rims of two halves");

    sk.update_link(&link, &[LinkGeom::Circle(Vec2::ZERO, 4.0), LinkGeom::Circle(Vec2::ZERO, 10.0)]).unwrap();

    let kept: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    assert_eq!(kept, ids, "every half keeps its id");
    let radius = |id: &str| match sk.curves[sk.curve_index(id).unwrap()].kind {
        CurveKind::Arc { c, a, .. } => sk.points[c].pos.dist(sk.points[a].pos),
        _ => f64::NAN,
    };
    assert!((radius(&ids[0]) - 10.0).abs() < 1e-9 && (radius(&ids[1]) - 10.0).abs() < 1e-9, "the outer rim");
    assert!((radius(&ids[2]) - 4.0).abs() < 1e-9 && (radius(&ids[3]) - 4.0).abs() < 1e-9, "the inner rim");
}

#[test]
fn a_projected_circle_read_again_a_hair_away_takes_the_fresh_reading() {
    // #12920: a hole's rim saved as it was fitted, 1.3e-6 small and off centre, read again as
    // the hole's circle exactly. It is the same circle (the same curve and point, so whatever
    // is drawn on it stays), now where the model puts it.
    let mut sk = Sketch::new();
    let edge = LinkSource::Edge { body: "Body3".into(), at: Vec3::ZERO };
    let fitted = [LinkGeom::Circle(Vec2::new(25.962298020754407, 4.500001583499248), 1.6999986845754604)];
    let link = sk.add_link(LinkKind::Project, edge, &fitted).unwrap();
    let curves = sk.link_curves(&link);
    let points = sk.link_points(&link);
    let exact = Vec2::new(25.96229670532913, 4.5);
    assert!(!sk.update_link(&link, &[LinkGeom::Circle(exact, 1.7)]).unwrap());
    assert_eq!((sk.link_curves(&link), sk.link_points(&link)), (curves.clone(), points));
    let Some(CurveKind::Circle { c, r }) = curves.first().map(|ci| sk.curves[*ci].kind.clone()) else { panic!("{:?}", sk.curves) };
    assert_eq!((sk.points[c].pos, r), (exact, 1.7));
}

/// #14249: a face with two round holes, saved with each hole split where an older build split
/// it. Read again, the holes come back split at other points and the outline is read in
/// another order: the projection is rebuilt. Its outline lines are where they were, so they
/// keep their ids, though no constraint holds them: an extrude picks its profile by them.
#[test]
fn a_rebuilt_face_keeps_the_ids_of_lines_that_did_not_move() {
    // A round hole about `c`, split into two arcs at `c + to` and `c - to`.
    let hole = |c: Vec2, to: Vec2| [LinkGeom::Arc { c, a: c + to, b: c - to }, LinkGeom::Arc { c, a: c - to, b: c + to }];
    let p = [Vec2::new(-96.0, 180.0), Vec2::new(-96.0, -6.0), Vec2::new(96.0, -6.0), Vec2::new(96.0, 180.0)];
    let (big, small) = (Vec2::new(0.0, 90.0), Vec2::new(-48.44, 41.56));
    let saved: Vec<LinkGeom> = [LinkGeom::Line(p[0], p[1]), LinkGeom::Line(p[1], p[2]), LinkGeom::Line(p[3], p[0]), LinkGeom::Line(p[2], p[3])]
        .into_iter()
        .chain(hole(big, Vec2::new(-57.0, 0.0)))
        .chain(hole(small, Vec2::new(-1.6, 1.2)))
        .collect();
    let fresh: Vec<LinkGeom> = [LinkGeom::Line(p[1], p[0]), LinkGeom::Line(p[1], p[2]), LinkGeom::Line(p[0], p[3]), LinkGeom::Line(p[2], p[3])]
        .into_iter()
        .chain(hole(big, Vec2::new(57.0, 0.0)))
        .chain(hole(small, Vec2::new(2.0, 0.0)))
        .collect();
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &saved).unwrap();
    // Each curve's id, with where it lies: a line by its two ends, an arc by its centre.
    let placed = |sk: &Sketch| -> Vec<(String, Vec<Vec2>)> {
        let mut out: Vec<(String, Vec<Vec2>)> = sk
            .link_curves(&link)
            .iter()
            .map(|c| {
                let at = |p: usize| sk.points[p].pos;
                let mut ends = match sk.curves[*c].kind {
                    CurveKind::Line { a, b } => vec![at(a), at(b)],
                    CurveKind::Arc { c, .. } => vec![at(c)],
                    ref k => panic!("not a line or an arc: {k:?}"),
                };
                ends.sort_by(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
                (sk.curves[*c].id.clone(), ends)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let before = placed(&sk);
    assert!(sk.update_link(&link, &fresh).unwrap(), "the holes are split at other points: the projection is rebuilt");
    assert!(!sk.link(&link).unwrap().lost);
    assert_eq!(placed(&sk), before, "each line keeps its id on the same two ends, each arc on the same hole");
    let picked: Vec<String> = before.iter().filter(|(_, ends)| ends.len() == 2).map(|(id, _)| id.clone()).collect();
    assert_eq!(picked.len(), 4);
    let profiles = crate::find_profiles(&sk);
    let outline = crate::profile_by_curves(&profiles, &picked).expect("the extrude's saved pick finds its profile");
    assert_eq!(profiles[outline].hole_curves.len(), 2, "with both holes in it");
}

/// #14249: matching the curves nothing holds never takes a match from one the sketch holds. A
/// face's rounded corner goes back to a sharp one. Both ends of the round are as near to the
/// new corner; a line of the sketch's own ends on one of them. That end becomes the corner, as
/// when only held points were matched; the other end, which nothing holds, goes.
#[test]
fn a_held_round_end_keeps_the_corner_its_free_neighbour_is_as_near_to() {
    let rounded = |round: bool| {
        let (o, x, y) = (Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(0.0, 100.0));
        let mut out = vec![LinkGeom::Line(o, x)];
        if round {
            let (a, b) = (Vec2::new(100.0, 95.0), Vec2::new(95.0, 100.0));
            out.extend([LinkGeom::Line(x, a), LinkGeom::Arc { c: Vec2::new(95.0, 95.0), a, b }, LinkGeom::Line(b, y)]);
        } else {
            let corner = Vec2::new(100.0, 100.0);
            out.extend([LinkGeom::Line(x, corner), LinkGeom::Line(corner, y)]);
        }
        out.push(LinkGeom::Line(y, o));
        out
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &rounded(true)).unwrap();
    let end = sk.link_points(&link).into_iter().find(|p| sk.points[*p].pos == Vec2::new(100.0, 95.0)).unwrap();
    let free = sk.add_point(Vec2::new(150.0, 95.0), None).unwrap();
    sk.add_curve(CurveKind::Line { a: end, b: free }, Some("l_mine")).unwrap();
    assert!(sk.update_link(&link, &rounded(false)).unwrap());
    let mine = sk.curves.iter().find(|c| c.id == "l_mine").expect("the sketch's line survives the rebuild");
    let CurveKind::Line { a, .. } = mine.kind else { panic!("not a line") };
    assert_eq!(sk.points[a].pos, Vec2::new(100.0, 100.0), "it ends on the new corner");
    assert_eq!(sk.points[a].link.as_deref(), Some(link.as_str()), "on the projected corner, not a point of its own");
}

/// #14249: among circles about one centre that nothing holds, one that kept its radius keeps
/// its id, even when an old circle listed before it is nearest to it too.
#[test]
fn a_rebuilt_face_gives_an_unchanged_concentric_circle_its_own_id() {
    let c = Vec2::new(0.0, 0.0);
    let rings = |radii: &[f64]| square(10.0).into_iter().chain(radii.iter().map(|r| LinkGeom::Circle(c, *r))).collect::<Vec<_>>();
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &rings(&[3.0, 4.0])).unwrap();
    let id_of = |sk: &Sketch, r: f64| {
        sk.link_curves(&link)
            .into_iter()
            .find(|i| matches!(sk.curves[*i].kind, CurveKind::Circle { r: s, .. } if s == r))
            .map(|i| sk.curves[i].id.clone())
    };
    let four = id_of(&sk, 4.0).unwrap();
    assert!(sk.update_link(&link, &rings(&[1.0, 4.0, 6.0])).unwrap());
    assert_eq!(id_of(&sk, 4.0), Some(four), "the circle of radius 4 is where it was");
}

/// #18711: a face recorded with the names of its edges, read again sheared far out of its old
/// box and with its edges in another order, is the same four lines: each keeps its id and goes
/// where its edge went, and a point held on a corner follows it. Without the names the reading is
/// matched by geometry alone, as before.
#[test]
fn a_face_read_by_its_edge_names_keeps_its_curves_through_any_order() {
    let names: Vec<String> = ["F1:side:a|F1:top", "F1:side:b|F1:top", "F1:side:c|F1:top", "F1:side:d|F1:top"].map(String::from).to_vec();
    let shear = |p: Vec2| Vec2::new(p.x + 3.0 * p.y, p.y);
    let sheared: Vec<LinkGeom> = square(10.0)
        .into_iter()
        .map(|g| match g {
            LinkGeom::Line(a, b) => LinkGeom::Line(shear(a), shear(b)),
            _ => panic!(),
        })
        .collect();
    // The same edges, the first one read last.
    let order = [1, 2, 3, 0];
    let fresh: Vec<LinkGeom> = order.iter().map(|i| sheared[*i].clone()).collect();
    let fresh_names: Vec<String> = order.iter().map(|i| names[*i].clone()).collect();

    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &square(10.0)).unwrap();
    sk.set_link_curve_edges(&link, &square(10.0), &names);
    assert_eq!(sk.link(&link).unwrap().curve_edges, names);
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let corner = sk.link_points(&link).into_iter().find(|p| sk.points[*p].pos == Vec2::new(10.0, 10.0)).unwrap();
    let free = sk.add_point(Vec2::new(10.0, 10.0), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: free, q: corner }, None).unwrap();
    let unnamed = sk.clone();

    assert_eq!(sk.update_link_named(&link, &fresh, &fresh_names).map_err(|e| e.to_string()), Ok(false));
    assert!(!sk.link(&link).unwrap().lost);
    assert_eq!(ids, sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>());
    assert_eq!(sk.link(&link).unwrap().curve_edges, names, "the names stay with their curves");
    assert_eq!(sk.points[corner].pos, shear(Vec2::new(10.0, 10.0)));
    assert_eq!(sk.constraints.len(), 1);
    assert!(solve(&mut sk).ok());
    assert!(sk.points[free].pos.dist(shear(Vec2::new(10.0, 10.0))) < 1e-7);

    // A link saved without the names is read as before: by geometry, and this reading is not one.
    let mut old = unnamed.clone();
    old.links.iter_mut().for_each(|l| l.curve_edges.clear());
    let mut plain = old.clone();
    let named = old.update_link_named(&link, &fresh, &fresh_names).map_err(|e| e.to_string());
    let geometric = plain.update_link(&link, &fresh).map_err(|e| e.to_string());
    assert_eq!(named, geometric);
    assert_eq!(old.points, plain.points);
    assert_eq!(old.curves, plain.curves);
    assert_eq!(old.constraints, plain.constraints);
}

/// #25219: a multi-loop face recorded with its persistent edge names (such as a thin-walled
/// hollow profile whose outer corner fillet centres coincide with the inner hole corners) keeps
/// every curve and point id across a large parameter jump where the inner loop's relative size
/// shifts by more than 0.1. An outer rim and hole that swap nesting depths, or edges rewired
/// across loops, are still refused, and an unnamed link still uses the conservative geometric bound.
#[test]
fn named_multi_loop_face_keeps_ids_across_large_relative_resize_and_refuses_depth_swap() {
    let hollow = |half: f64, wall: f64| {
        let out = half + wall;
        let corners = [Vec2::new(-half, half), Vec2::new(-half, -half), Vec2::new(half, -half), Vec2::new(half, half)];
        vec![
            LinkGeom::Arc { c: corners[0], a: Vec2::new(-half, out), b: Vec2::new(-out, half) },
            LinkGeom::Line(Vec2::new(-out, half), Vec2::new(-out, -half)),
            LinkGeom::Arc { c: corners[1], a: Vec2::new(-out, -half), b: Vec2::new(-half, -out) },
            LinkGeom::Line(Vec2::new(-half, out), Vec2::new(half, out)),
            LinkGeom::Line(Vec2::new(-half, -out), Vec2::new(half, -out)),
            LinkGeom::Arc { c: corners[3], a: Vec2::new(out, half), b: Vec2::new(half, out) },
            LinkGeom::Arc { c: corners[2], a: Vec2::new(half, -out), b: Vec2::new(out, -half) },
            LinkGeom::Line(Vec2::new(out, half), Vec2::new(out, -half)),
            LinkGeom::Line(corners[0], corners[1]),
            LinkGeom::Line(corners[0], corners[3]),
            LinkGeom::Line(corners[1], corners[2]),
            LinkGeom::Line(corners[3], corners[2]),
        ]
    };
    let names: Vec<String> = (0..12).map(|i| format!("F2:side:l11|e{i}")).collect();
    let mut sk = Sketch::new();
    let initial = hollow(12.5, 2.0);
    let link = sk.add_link(LinkKind::Project, face(), &initial).unwrap();
    sk.set_link_curve_edges(&link, &initial, &names);
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let corner = sk.link_points(&link).into_iter().find(|p| sk.points[*p].pos.dist(Vec2::new(12.5, 12.5)) < 1e-9).unwrap();
    let free = sk.add_point(Vec2::new(12.5, 12.5), None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: free, q: corner }, None).unwrap();
    let saved_unnamed = {
        let mut s = sk.clone();
        s.links.iter_mut().for_each(|l| l.curve_edges.clear());
        s
    };

    // Jump 25 -> 60 and 60 -> 150 (and 25 -> 150 directly) with edges arriving in reversed order.
    for half in [30.0, 75.0, 5.0, 75.0] {
        let g = hollow(half, 2.0);
        let fresh: Vec<LinkGeom> = g.iter().rev().cloned().collect();
        let fresh_names: Vec<String> = names.iter().rev().cloned().collect();
        assert_eq!(sk.update_link_named(&link, &fresh, &fresh_names).map_err(|e| e.to_string()), Ok(false), "half={half}");
        assert!(!sk.link(&link).unwrap().lost, "half={half}");
        assert_eq!(ids, sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>(), "half={half}");
        assert_eq!(sk.link(&link).unwrap().curve_edges, names, "half={half}");
        assert!(sk.points[corner].pos.dist(Vec2::new(half, half)) < 1e-9, "half={half}");
        assert!(solve(&mut sk).ok(), "half={half}");
        assert!(sk.points[free].pos.dist(Vec2::new(half, half)) < 1e-7, "half={half}");
    }

    // Without edge names, the same 25 -> 60 jump (relative inner-size shift ~0.107 >= 0.1) is still refused.
    let mut unnamed = saved_unnamed;
    assert!(unnamed.update_link(&link, &hollow(30.0, 2.0)).is_err());
    assert!(unnamed.link(&link).unwrap().lost);

    // Named concentric ring: large inner resize succeeds, while swapping outer and inner depths is refused.
    let ring_names: Vec<String> = (0..8).map(|i| format!("F1:face|e{i}")).collect();
    let mut rsk = Sketch::new();
    let r0 = ring(true, 10.0, 9.9);
    let rlink = rsk.add_link(LinkKind::Project, face(), &r0).unwrap();
    rsk.set_link_curve_edges(&rlink, &r0, &ring_names);
    let rids: Vec<String> = rsk.link_curves(&rlink).iter().map(|c| rsk.curves[*c].id.clone()).collect();
    // Reorder loops in the fresh reading while shrinking the inner hole from 9.9 to 2.0.
    let r1 = ring(false, 10.0, 2.0);
    let r1_names: Vec<String> = ring_names[4..8].iter().chain(&ring_names[0..4]).cloned().collect();
    assert_eq!(rsk.update_link_named(&rlink, &r1, &r1_names).map_err(|e| e.to_string()), Ok(false));
    assert_eq!(rids, rsk.link_curves(&rlink).iter().map(|c| rsk.curves[*c].id.clone()).collect::<Vec<_>>());
    // Swapping outer and inner names on a changed ring (depth 0 becomes depth 1 and vice versa) must still be refused.
    let swapped = rsk.clone();
    assert!(rsk.update_link_named(&rlink, &ring(false, 12.0, 4.0), &ring_names).is_err());
    assert!(rsk.link(&rlink).unwrap().lost);
    assert_eq!(rsk.points, swapped.points);
    assert_eq!(rsk.curves, swapped.curves);

    // A 180-degree rotated + resized re-read of a named rectangular ring keeps each edge's own
    // name and moves its points to the rotated coordinates instead of swapping opposite edges.
    let rot180 = |g: Vec<LinkGeom>| -> Vec<LinkGeom> {
        g.into_iter()
            .map(|c| match c {
                LinkGeom::Line(a, b) => LinkGeom::Line(a * -1.0, b * -1.0),
                other => other,
            })
            .collect()
    };
    let mut rot_sk = Sketch::new();
    let rot0 = ring(true, 10.0, 9.9);
    let rot_link = rot_sk.add_link(LinkKind::Project, face(), &rot0).unwrap();
    rot_sk.set_link_curve_edges(&rot_link, &rot0, &ring_names);
    let rot_first = rot_sk.link_curves(&rot_link)[0];
    let rot1 = rot180(ring(true, 12.0, 2.0));
    assert_eq!(rot_sk.update_link_named(&rot_link, &rot1, &ring_names).map_err(|e| e.to_string()), Ok(false));
    assert_eq!(rot_sk.link(&rot_link).unwrap().curve_edges, ring_names);
    let CurveKind::Line { a: ra, b: rb } = rot_sk.curves[rot_first].kind else { panic!() };
    let LinkGeom::Line(ea, eb) = rot1[0] else { panic!() };
    assert!(rot_sk.points[ra].pos.dist(ea) < 1e-9 && rot_sk.points[rb].pos.dist(eb) < 1e-9);

    // Two named sibling holes that rotate to new positions (ambiguous without names) keep their
    // respective identities.
    let hole_names: Vec<String> = ["o0", "o1", "o2", "o3", "h_left", "h_right"].map(String::from).to_vec();
    let plate = |c1: Vec2, c2: Vec2| {
        let mut g = square(10.0);
        g.push(LinkGeom::Circle(c1, 1.0));
        g.push(LinkGeom::Circle(c2, 1.0));
        g
    };
    let mut hsk = Sketch::new();
    let p0 = plate(Vec2::new(-3.0, 0.0), Vec2::new(3.0, 0.0));
    let hlink = hsk.add_link(LinkKind::Project, face(), &p0).unwrap();
    hsk.set_link_curve_edges(&hlink, &p0, &hole_names);
    let left_curve = hsk.link_curves(&hlink)[4];
    let right_curve = hsk.link_curves(&hlink)[5];
    let p1 = plate(Vec2::new(0.0, -3.0), Vec2::new(0.0, 3.0));
    assert_eq!(hsk.update_link_named(&hlink, &p1, &hole_names).map_err(|e| e.to_string()), Ok(false));
    let CurveKind::Circle { c: lc, .. } = hsk.curves[left_curve].kind else { panic!() };
    let CurveKind::Circle { c: rc, .. } = hsk.curves[right_curve].kind else { panic!() };
    assert!(hsk.points[lc].pos.dist(Vec2::new(0.0, -3.0)) < 1e-9);
    assert!(hsk.points[rc].pos.dist(Vec2::new(0.0, 3.0)) < 1e-9);
}

/// A square face with its corners cut (a chamfer added before the sketch's feature).
fn chamfered(size: f64, cut: f64) -> Vec<LinkGeom> {
    let (s, c) = (size, size - cut);
    let pts = [
        Vec2::new(-c, -s),
        Vec2::new(c, -s),
        Vec2::new(s, -c),
        Vec2::new(s, c),
        Vec2::new(c, s),
        Vec2::new(-c, s),
        Vec2::new(-s, c),
        Vec2::new(-s, -c),
    ];
    (0..8).map(|i| LinkGeom::Line(pts[i], pts[(i + 1) % 8])).collect()
}

#[test]
fn rebuilt_face_keeps_constraints_on_edges_that_survive_and_reports_the_rest() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &square(10.0)).unwrap();
    let top = sk
        .link_curves(&link)
        .into_iter()
        .find(|c| sk.curve_link_geom(*c) == Some(LinkGeom::Line(Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0))))
        .unwrap();
    let top_id = sk.curves[top].id.clone();
    let corner = sk.link_points(&link).into_iter().find(|p| sk.points[*p].pos == Vec2::new(10.0, -10.0)).unwrap();
    let on_edge = sk.add_point(Vec2::new(3.0, 10.0), None).unwrap();
    let at_corner = sk.add_point(Vec2::new(10.0, -10.0), None).unwrap();
    let on_edge_id = sk.points[on_edge].id.clone();
    let kept = sk.add_constraint(ConstraintKind::PointOnCurve { p: on_edge, c: top }, None).unwrap();
    let lost = sk.add_constraint(ConstraintKind::Coincident { p: at_corner, q: corner }, None).unwrap();

    let update = sk.update_link_detail(&link, &chamfered(10.0, 2.0)).unwrap();
    assert!(update.rebuilt);
    assert_eq!(update.dropped, vec![lost], "only the constraint on the cut-away corner goes");
    let top = sk.curve_index(&top_id).expect("the shortened top edge keeps its id");
    assert_eq!(sk.curve_link_geom(top), Some(LinkGeom::Line(Vec2::new(8.0, 10.0), Vec2::new(-8.0, 10.0))));
    let c = sk.constraints.iter().find(|c| c.id == kept).expect("point-on-edge survives the rebuild");
    let on_edge = sk.point_index(&on_edge_id).unwrap();
    assert!(matches!(c.kind, ConstraintKind::PointOnCurve { p, c } if p == on_edge && c == top));
    assert!(solve(&mut sk).ok());
}

/// A rebuild that takes a projected edge away releases the pieces cut from it (#8979): they stay
/// as ordinary curves of the sketch and no longer name a source.
#[test]
fn a_rebuild_that_loses_the_source_releases_its_pieces() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &chamfered(10.0, 2.0)).unwrap();
    let cut_edge = LinkGeom::Line(Vec2::new(10.0, 8.0), Vec2::new(8.0, 10.0));
    let source = sk.link_curves(&link).into_iter().find(|c| sk.curve_link_geom(*c) == Some(cut_edge.clone())).unwrap();
    let source_id = sk.curves[source].id.clone();
    let a = sk.add_point(Vec2::new(10.0, 8.0), None).unwrap();
    let b = sk.add_point(Vec2::new(9.0, 9.0), None).unwrap();
    let piece = sk.add_line_pts(a, b, None).unwrap();
    let piece_id = sk.curves[piece].id.clone();
    sk.curves[piece].cut_from = Some(source_id.clone());
    assert!(sk.cut_source_of(source));
    let update = sk.update_link_detail(&link, &square(10.0)).unwrap();
    assert!(update.rebuilt);
    assert!(sk.curve_index(&source_id).is_none(), "the chamfer edge is gone from the face");
    let piece = sk.curve_index(&piece_id).expect("the piece stays where it lies");
    assert!(sk.curves[piece].cut_from.is_none(), "and names no source");
}

/// A 0.5 mm chamfer cut into a corner of a 1000 mm face leaves two new points, each 0.5 mm from
/// the old corner: neither is clearly the nearer, so neither takes its id. The constraint on the
/// corner is reported dropped, not kept on one of the chamfer's ends. The other corners keep
/// their ids.
#[test]
fn a_small_chamfer_on_a_large_face_does_not_give_the_corner_id_to_either_end() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &square(500.0)).unwrap();
    let id_at =
        |sk: &Sketch, at: Vec2| sk.link_points(&link).into_iter().find(|p| sk.points[*p].pos.dist(at) < 1e-9).map(|p| sk.points[p].id.clone());
    let corner = Vec2::new(500.0, 500.0);
    let corner_id = id_at(&sk, corner).unwrap();
    let other_id = id_at(&sk, Vec2::new(-500.0, 500.0)).unwrap();
    let free = sk.add_point(corner, None).unwrap();
    let q = sk.point_index(&corner_id).unwrap();
    let on_corner = sk.add_constraint(ConstraintKind::Coincident { p: free, q }, None).unwrap();
    // The untouched corner is held too, so the rebuild carries its id over.
    let other = sk.add_point(Vec2::new(-500.0, 500.0), None).unwrap();
    let r = sk.point_index(&other_id).unwrap();
    let on_other = sk.add_constraint(ConstraintKind::Coincident { p: other, q: r }, None).unwrap();
    let (a, b) = (Vec2::new(500.0, 499.5), Vec2::new(499.5, 500.0));
    let chamfered = [
        LinkGeom::Line(Vec2::new(-500.0, -500.0), Vec2::new(500.0, -500.0)),
        LinkGeom::Line(Vec2::new(500.0, -500.0), a),
        LinkGeom::Line(a, b),
        LinkGeom::Line(b, Vec2::new(-500.0, 500.0)),
        LinkGeom::Line(Vec2::new(-500.0, 500.0), Vec2::new(-500.0, -500.0)),
    ];
    let update = sk.update_link_detail(&link, &chamfered).unwrap();
    assert!(update.rebuilt);
    assert_ne!(id_at(&sk, a).as_deref(), Some(corner_id.as_str()));
    assert_ne!(id_at(&sk, b).as_deref(), Some(corner_id.as_str()));
    assert!(update.dropped.contains(&on_corner), "{:?}", update.dropped);
    assert_eq!(id_at(&sk, Vec2::new(-500.0, 500.0)), Some(other_id), "an untouched corner keeps its id");
    assert!(!update.dropped.contains(&on_other) && sk.constraints.iter().any(|c| c.id == on_other));
}

/// #20280: a face's outer rim and a shelled wall's rim, concentric arcs saved on one centre point,
/// are read again with the two centres apart by more than the layout merges (5e-7) but within the
/// rebuild's matching tolerance. The old centre becomes only one of the new ones; the other arc
/// is still the same arc and keeps its id, which an offset names.
#[test]
fn concentric_arcs_read_with_centres_apart_keep_their_ids() {
    let (r3, s) = (5.0 * 3f64.sqrt(), 5.0 * std::f64::consts::FRAC_1_SQRT_2);
    let boundary = |inner: Vec2| {
        vec![
            LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(r3, -5.), b: Vec2::new(-r3, -5.) },
            LinkGeom::Line(Vec2::new(-r3, -5.), Vec2::new(r3, -5.)),
            LinkGeom::Arc { c: inner, a: Vec2::new(s, -s), b: Vec2::new(-s, -s) },
            LinkGeom::Line(Vec2::new(-s, -s), Vec2::new(s, -s)),
        ]
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &boundary(Vec2::ZERO)).unwrap();
    assert_eq!(sk.link_points(&link).len(), 5, "the saved arcs share one centre point");
    let ids: Vec<String> = sk.link_curves(&link).iter().map(|&i| sk.curves[i].id.clone()).collect();
    assert!(sk.update_link(&link, &boundary(Vec2::new(0., 5e-7))).unwrap());
    assert_eq!(sk.link_points(&link).len(), 6, "the fresh arcs have a centre each");
    for id in &ids {
        assert!(sk.curve_index(id).is_some_and(|i| sk.curves[i].link.as_deref() == Some(link.as_str())), "{id} kept");
    }
    let CurveKind::Arc { c, .. } = sk.curves[sk.curve_index(&ids[2]).unwrap()].kind else { panic!("the inner rim is an arc") };
    assert!(sk.points[c].pos.dist(Vec2::new(0., 5e-7)) < 1e-12, "the inner arc keeps its own centre");
}

/// A face's rim read again unchanged, but with its pieces numbered afresh (#22919: the pieces of
/// a cut rim are numbered by their exact centroids since 0.49.1, by their mesh's before), so the
/// names the link kept call its two splines by each other's names. The curves are where they
/// were, up to the rounding of a fresh fit, so they keep their ids (a profile picked by them still
/// finds it) and take their new names; only a spline that really moved is changed.
#[test]
fn a_face_whose_edge_pieces_are_numbered_afresh_keeps_its_curve_ids() {
    let v = Vec2::new;
    // A spline through `pts` (degree 2), its inner knots spread over `0..k`.
    let spline = |pts: Vec<Vec2>, k: f64| {
        let inner = pts.len() - 3;
        let mut knots = vec![0.; 3];
        knots.extend((1..=inner).map(|i| k * i as f64 / (inner + 1) as f64));
        knots.extend([k; 3]);
        LinkGeom::Spline { pts, control: true, degree: 2, periodic: false, nurbs: Some(crate::Nurbs { knots, weights: vec![] }) }
    };
    // Two bulging splines, of five and four control points as the two pieces of a cut rim have
    // as many as their lengths need, and two arcs of the unit circle closing one loop, in the
    // order a face's edges came in #22919: each arc ends where the next-but-one spline starts.
    // `e`: rounding in the last digits; `gap`: how far from the arc's end a fresh reading leaves
    // the first spline's start. A spline's ends are merged with other points only where they are
    // equal, so a rounding apart they are two points, and the arc's end takes the held one (as in
    // #22919), leaving the spline's start without it; `far`: how far a spline really moved.
    let read = |e: f64, gap: f64, far: f64| {
        vec![
            spline(vec![v(1., gap), v(1.4, 0.6 + e), v(1.5 + e + far, 1.5), v(0.6, 1.4), v(0., 1.)], 30.0 + e),
            LinkGeom::Arc { c: Vec2::ZERO, a: v(0., -1.), b: v(1., 0.) },
            spline(vec![v(-1., 0.), v(-1.4, -0.8), v(-0.8, -1.4 - e), v(0., -1.)], 20.0 - e),
            LinkGeom::Arc { c: Vec2::ZERO, a: v(0., 1.), b: v(-1., 0.) },
        ]
    };
    let names = |a: u8, b: u8| vec![format!("rim#{a}"), "rim#2".to_string(), format!("rim#{b}"), "rim#4".to_string()];
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &read(0., 0., 0.)).unwrap();
    assert!(!sk.update_link_named(&link, &read(0., 0., 0.), &names(1, 3)).unwrap());
    // Each curve's id with where it is (its geometry's spot), in id order.
    let ids = |sk: &Sketch| {
        let mut out: Vec<(String, Vec2)> =
            sk.link_curves(&link).into_iter().map(|c| (sk.curves[c].id.clone(), sk.curve_link_geom(c).unwrap().spot())).collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let same_ids =
        |a: &[(String, Vec2)], b: &[(String, Vec2)]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && x.1.dist(y.1) < 1e-6);
    let saved = ids(&sk);
    assert_eq!(sk.links[0].curve_edges, names(1, 3));

    // Read again: rounding in the last digits, and the splines' numbers the other way round.
    assert!(!sk.update_link_named(&link, &read(1e-12, 0., 0.), &names(3, 1)).unwrap(), "the same rim is not rebuilt");
    assert!(same_ids(&ids(&sk), &saved), "{:?}", ids(&sk));
    assert_eq!(sk.links[0].curve_edges, names(3, 1), "each curve takes the name its edge has now");
    // And with the first spline's start read a rounding off the arc's end as well: the link is
    // made again with the two points apart, each curve under its own id.
    sk.update_link_named(&link, &read(1e-12, 1e-14, 0.), &names(1, 3)).unwrap();
    assert!(same_ids(&ids(&sk), &saved), "{:?}", ids(&sk));
    let edge_of = |sk: &Sketch, id: &str| {
        let k = sk.link_curves(&link).into_iter().position(|c| sk.curves[c].id == id)?;
        sk.links[0].curve_edges.get(k).cloned()
    };
    let first_spline = &saved.iter().find(|(_, spot)| spot.dist(v(1.5, 1.5)) < 1e-6).unwrap().0;
    assert_eq!(edge_of(&sk, first_spline).as_deref(), Some("rim#1"), "{:?}", sk.links[0].curve_edges);

    // A spline that really moved is not taken for the one held: it follows.
    sk.update_link_named(&link, &read(0., 0., 0.1), &names(3, 1)).unwrap();
    let moved = sk.link_curves(&link).into_iter().find_map(|c| match &sk.curves[c].kind {
        CurveKind::Spline { pts, .. } if sk.points[pts[0]].pos.dist(v(1., 0.)) < 1e-9 => Some(sk.points[pts[2]].pos),
        _ => None,
    });
    assert!(moved.is_some_and(|p| p.dist(v(1.6, 1.5)) < 1e-9), "{moved:?}");
}

/// The floor and the roof of a channel layer, cut square to its axis: two circles a section
/// sketch holds an arc on each (concentric and equal). Where the layer's faces are cylinders,
/// cones and tori the fit puts both about one point; where they are splines, about centres some
/// 1e-5 mm apart.
fn layer_section(sk: &mut Sketch, geom: &[LinkGeom]) -> (String, [String; 2]) {
    let link = sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Layer".into() }, geom).unwrap();
    let circles = sk.link_curves(&link);
    assert_eq!(circles.len(), 2);
    let mut ids = Vec::new();
    for (k, c) in circles.into_iter().enumerate() {
        sk.curves[c].construction = true;
        let CurveKind::Circle { r, .. } = sk.curves[c].kind else { panic!("{:?}", sk.curves[c].kind) };
        let arc = sk.add_arc(Vec2::ZERO, Vec2::new(0.6, r), Vec2::new(-0.6, r), [None; 3], Some(["on_first", "on_second"][k])).unwrap();
        sk.add_constraint(ConstraintKind::Concentric { a: c, b: arc }, None).unwrap();
        sk.add_constraint(ConstraintKind::Equal { a: c, b: arc }, None).unwrap();
        ids.push(sk.curves[c].id.clone());
    }
    (link, [ids[0].clone(), ids[1].clone()])
}

/// The link read again as `geom`, rebuilt, with no constraint dropped; then each of its two
/// circles is the one of that id, of the radius given, still a construction curve and still
/// holding the arc drawn on it.
fn assert_layer_section(sk: &mut Sketch, link: &str, geom: &[LinkGeom], ids: &[String; 2], radii: [f64; 2]) {
    let update = sk.update_link_detail(link, geom).unwrap();
    assert!(update.rebuilt);
    assert!(update.dropped.is_empty(), "{:?}", update.dropped);
    assert_eq!(sk.constraints.len(), 4, "{:?}", sk.constraints);
    for ((id, radius), arc) in ids.iter().zip(radii).zip(["on_first", "on_second"]) {
        let c = sk.curve_index(id).unwrap_or_else(|| panic!("{id} is gone: {:?}", sk.curves));
        assert!(matches!(sk.curves[c].kind, CurveKind::Circle { r, .. } if r == radius), "{id}: {:?}", sk.curves[c].kind);
        assert!(sk.curves[c].construction, "{id} must stay out of the profiles");
        let arc = sk.curve_index(arc).unwrap();
        for kind in [ConstraintKind::Concentric { a: c, b: arc }, ConstraintKind::Equal { a: c, b: arc }] {
            assert!(sk.constraints.iter().any(|k| k.kind == kind), "{id}: {kind:?} is gone: {:?}", sk.constraints);
        }
    }
}

/// Two circles about one point read again about centres 1e-5 mm apart, the inner one first:
/// the point maps to the nearer centre, and both new circles are each one's own.
#[test]
fn concentric_section_circles_keep_their_identity_when_their_centres_split() {
    let mut sk = Sketch::new();
    let (link, ids) = layer_section(&mut sk, &[LinkGeom::Circle(Vec2::ZERO, 19.0), LinkGeom::Circle(Vec2::ZERO, 17.5)]);
    let split = [LinkGeom::Circle(Vec2::new(3.7e-6, 7.0e-8), 17.54), LinkGeom::Circle(Vec2::new(1.4e-5, 1.5e-7), 18.94)];
    assert_layer_section(&mut sk, &link, &split, &ids, [18.94, 17.54]);
}

/// Two circles about centres 1e-5 mm apart read again about one point: the circle whose centre
/// no new point stands for is still found, about the point the other centre became.
#[test]
fn concentric_section_circles_keep_their_identity_when_their_centres_merge() {
    let mut sk = Sketch::new();
    let apart = [LinkGeom::Circle(Vec2::new(1.4e-5, 1.5e-7), 18.94), LinkGeom::Circle(Vec2::new(3.7e-6, 7.0e-8), 17.54)];
    let (link, ids) = layer_section(&mut sk, &apart);
    let merged = [LinkGeom::Circle(Vec2::ZERO, 17.5), LinkGeom::Circle(Vec2::ZERO, 19.0)];
    assert_layer_section(&mut sk, &link, &merged, &ids, [19.0, 17.5]);
}

/// The same merge about an axis away from the origin: both old centres are found where they
/// were, so no new point stands for either, and both circles are found about where they were.
#[test]
fn concentric_section_circles_keep_their_identity_when_their_centres_merge_off_the_origin() {
    let mut sk = Sketch::new();
    let apart = [LinkGeom::Circle(Vec2::new(100.0 + 1.4e-5, 1.5e-7), 18.94), LinkGeom::Circle(Vec2::new(100.0 + 3.7e-6, 7.0e-8), 17.54)];
    let (link, ids) = layer_section(&mut sk, &apart);
    let merged = [LinkGeom::Circle(Vec2::new(100.0, 0.0), 17.5), LinkGeom::Circle(Vec2::new(100.0, 0.0), 19.0)];
    assert_layer_section(&mut sk, &link, &merged, &ids, [19.0, 17.5]);
}

/// The same split with other geometry in the link: the old centre is no new point, and both
/// circles are still found about where it was.
#[test]
fn concentric_section_circles_keep_their_identity_when_their_centres_split_beside_other_geometry() {
    let mut sk = Sketch::new();
    let (link, ids) = layer_section(&mut sk, &[LinkGeom::Circle(Vec2::ZERO, 19.0), LinkGeom::Circle(Vec2::ZERO, 17.5)]);
    let split = [
        LinkGeom::Circle(Vec2::new(3.7e-6, 7.0e-8), 17.54),
        LinkGeom::Circle(Vec2::new(1.4e-5, 1.5e-7), 18.94),
        LinkGeom::Point(Vec2::new(40.0, 0.0)),
    ];
    assert_layer_section(&mut sk, &link, &split, &ids, [18.94, 17.54]);
}

/// Both circles about one point shrink by more than half the distance between them, and a
/// point the section gained makes it a rebuild: the roof's new radius is nearer the floor's old
/// one than its own old one, and still the inner one is the floor.
#[test]
fn concentric_section_circles_keep_their_order_when_both_resize_past_each_other() {
    let mut sk = Sketch::new();
    let (link, ids) = layer_section(&mut sk, &[LinkGeom::Circle(Vec2::ZERO, 28.35), LinkGeom::Circle(Vec2::ZERO, 26.69)]);
    let after = [LinkGeom::Circle(Vec2::ZERO, 27.09), LinkGeom::Circle(Vec2::ZERO, 25.51), LinkGeom::Point(Vec2::new(40.0, 0.0))];
    assert_layer_section(&mut sk, &link, &after, &ids, [27.09, 25.51]);
}

/// Two concentric circles that change their radii get the same ids whether the link is
/// updated in place or, with a point the section gained, rebuilt: by their rank by radius, even
/// where one new radius is an old one (a tube of 10 and 8 that becomes 8 and 6).
#[test]
fn concentric_circles_get_the_same_ids_updated_in_place_or_rebuilt() {
    let before = [LinkGeom::Circle(Vec2::ZERO, 10.0), LinkGeom::Circle(Vec2::ZERO, 8.0)];
    let after = [LinkGeom::Circle(Vec2::ZERO, 8.0), LinkGeom::Circle(Vec2::ZERO, 6.0)];
    let mut in_place = Sketch::new();
    let (link, ids) = layer_section(&mut in_place, &before);
    assert!(!in_place.update_link(&link, &after).unwrap());
    let mut rebuilt = Sketch::new();
    assert_eq!(layer_section(&mut rebuilt, &before), (link.clone(), ids.clone()), "two fresh sketches give the same ids");
    let gained = [after[0].clone(), after[1].clone(), LinkGeom::Point(Vec2::new(40.0, 0.0))];
    assert_layer_section(&mut rebuilt, &link, &gained, &ids, [8.0, 6.0]);
    for (id, r) in ids.iter().zip([8.0, 6.0]) {
        let c = in_place.curve_index(id).unwrap();
        assert!(matches!(in_place.curves[c].kind, CurveKind::Circle { r: s, .. } if s == r), "{id}: {:?}", in_place.curves[c].kind);
    }
}

/// Of two concentric circles one is left, of the radius of one of them: that one keeps its id
/// (#14249), and the constraints on the other are reported as dropped.
#[test]
fn of_two_concentric_circles_the_one_that_kept_its_radius_is_left() {
    let mut sk = Sketch::new();
    let (link, ids) = layer_section(&mut sk, &[LinkGeom::Circle(Vec2::ZERO, 4.0), LinkGeom::Circle(Vec2::ZERO, 3.0)]);
    let on_three: Vec<String> = sk.constraints[2..].iter().map(|k| k.id.clone()).collect();
    let update = sk.update_link_detail(&link, &[LinkGeom::Circle(Vec2::ZERO, 4.0), LinkGeom::Point(Vec2::new(40.0, 0.0))]).unwrap();
    assert_eq!(update.dropped, on_three);
    let four = sk.curve_index(&ids[0]).expect("the circle of 4 keeps its id");
    assert!(matches!(sk.curves[four].kind, CurveKind::Circle { r, .. } if r == 4.0));
    assert!(sk.curve_index(&ids[1]).is_none());
}

/// One of two concentric circles is gone (the plane left the roof's face): the one that is left
/// is the old circle nearest to it, and the constraints on the other are reported as dropped.
#[test]
fn the_concentric_circle_left_is_the_nearest_old_one() {
    let mut sk = Sketch::new();
    let (link, ids) = layer_section(&mut sk, &[LinkGeom::Circle(Vec2::ZERO, 19.0), LinkGeom::Circle(Vec2::ZERO, 17.5)]);
    let on_roof: Vec<String> = sk.constraints[..2].iter().map(|k| k.id.clone()).collect();
    let update = sk.update_link_detail(&link, &[LinkGeom::Circle(Vec2::new(3.7e-6, 7.0e-8), 17.54)]).unwrap();
    assert_eq!(update.dropped, on_roof);
    assert_eq!(sk.link_curves(&link).len(), 1);
    let floor = sk.curve_index(&ids[1]).expect("the floor keeps its id");
    assert!(matches!(sk.curves[floor].kind, CurveKind::Circle { r, .. } if r == 17.54));
    assert!(sk.curve_index(&ids[0]).is_none(), "the roof's circle is gone");
    let arc = sk.curve_index("on_second").unwrap();
    assert_eq!(sk.constraints.len(), 2, "{:?}", sk.constraints);
    assert!(
        sk.constraints
            .iter()
            .all(|k| matches!(k.kind, ConstraintKind::Concentric { a, b } | ConstraintKind::Equal { a, b } if a == floor && b == arc))
    );
}

/// Two concentric circles read again as three about the same point, a new bore among them:
/// the two that keep the order and move the least are the old ones, the bore is new, and
/// nothing is dropped.
#[test]
fn two_concentric_circles_read_again_as_three_keep_their_order() {
    let mut sk = Sketch::new();
    let (link, ids) = layer_section(&mut sk, &[LinkGeom::Circle(Vec2::ZERO, 28.35), LinkGeom::Circle(Vec2::ZERO, 26.69)]);
    let three = [LinkGeom::Circle(Vec2::ZERO, 27.09), LinkGeom::Circle(Vec2::ZERO, 25.51), LinkGeom::Circle(Vec2::ZERO, 5.0)];
    assert_layer_section(&mut sk, &link, &three, &ids, [27.09, 25.51]);
    assert_eq!(sk.link_curves(&link).len(), 3);
}

/// Two circles about centres 1e-5 mm apart read again about one point, the section moved in its
/// plane: only one old centre becomes the new point, and both circles are still found about it.
#[test]
fn concentric_section_circles_keep_their_identity_when_their_centres_merge_and_move() {
    let mut sk = Sketch::new();
    let apart = [LinkGeom::Circle(Vec2::new(1.4e-5, 1.5e-7), 18.94), LinkGeom::Circle(Vec2::new(3.7e-6, 7.0e-8), 17.54)];
    let (link, ids) = layer_section(&mut sk, &apart);
    let moved = [LinkGeom::Circle(Vec2::new(5.0, 0.0), 17.5), LinkGeom::Circle(Vec2::new(5.0, 0.0), 19.0)];
    assert_layer_section(&mut sk, &link, &moved, &ids, [19.0, 17.5]);
}

/// A circle the sketch holds and one beside it that nothing holds, about one centre, read again
/// as one circle nearer the free one: the held one takes it (#14249), and keeps what it holds.
#[test]
fn a_held_concentric_circle_takes_the_one_left_before_a_free_one() {
    let mut sk = Sketch::new();
    let link = sk
        .add_link(
            LinkKind::Intersect,
            LinkSource::Body { body: "Layer".into() },
            &[LinkGeom::Circle(Vec2::ZERO, 19.0), LinkGeom::Circle(Vec2::ZERO, 18.95)],
        )
        .unwrap();
    let held = sk.link_curves(&link).into_iter().find(|c| matches!(sk.curves[*c].kind, CurveKind::Circle { r, .. } if r == 19.0)).unwrap();
    let id = sk.curves[held].id.clone();
    let arc = sk.add_arc(Vec2::ZERO, Vec2::new(0.6, 19.0), Vec2::new(-0.6, 19.0), [None; 3], Some("on_held")).unwrap();
    sk.add_constraint(ConstraintKind::Concentric { a: held, b: arc }, None).unwrap();
    let update = sk.update_link_detail(&link, &[LinkGeom::Circle(Vec2::ZERO, 18.97)]).unwrap();
    assert!(update.dropped.is_empty(), "{:?}", update.dropped);
    let c = sk.curve_index(&id).expect("the held circle keeps its id");
    assert!(matches!(sk.curves[c].kind, CurveKind::Circle { r, .. } if r == 18.97));
}

/// A large circle about the origin and a small hole 5 from it are not about one centre, however
/// large the circle: each keeps its own id through a rebuild.
#[test]
fn a_large_circle_and_a_hole_beside_its_centre_keep_their_ids() {
    let mut sk = Sketch::new();
    let (link, ids) = layer_section(&mut sk, &[LinkGeom::Circle(Vec2::ZERO, 1.0e6), LinkGeom::Circle(Vec2::new(5.0, 0.0), 1.0)]);
    let after = [LinkGeom::Circle(Vec2::new(5.0, 0.0), 1.5), LinkGeom::Circle(Vec2::ZERO, 1.1e6), LinkGeom::Point(Vec2::new(40.0, 0.0))];
    assert_layer_section(&mut sk, &link, &after, &ids, [1.1e6, 1.5]);
}

/// A circle of the profiles and a construction circle about one point, rebuilt with a point the
/// section gained: each keeps its id and its line type, the outer one in the profiles.
#[test]
fn concentric_circles_keep_their_line_type_through_a_rebuild() {
    let mut sk = Sketch::new();
    let link = sk
        .add_link(
            LinkKind::Intersect,
            LinkSource::Body { body: "Layer".into() },
            &[LinkGeom::Circle(Vec2::ZERO, 10.0), LinkGeom::Circle(Vec2::ZERO, 8.0)],
        )
        .unwrap();
    let circles = sk.link_curves(&link);
    sk.curves[circles[1]].construction = true;
    let ids: Vec<String> = circles.iter().map(|c| sk.curves[*c].id.clone()).collect();
    let after = [LinkGeom::Circle(Vec2::ZERO, 8.0), LinkGeom::Circle(Vec2::ZERO, 6.0), LinkGeom::Point(Vec2::new(40.0, 0.0))];
    assert!(sk.update_link(&link, &after).unwrap());
    for (id, (radius, construction)) in ids.iter().zip([(8.0, false), (6.0, true)]) {
        let c = &sk.curves[sk.curve_index(id).unwrap_or_else(|| panic!("{id} is gone"))];
        assert!(matches!(c.kind, CurveKind::Circle { r, .. } if r == radius), "{id}: {:?}", c.kind);
        assert_eq!(c.construction, construction, "{id}");
    }
}

/// A held circle and a free one about one point whose radii cannot be told apart, read again as
/// one circle and a point the section gained: the new circle is neither of them.
#[test]
fn a_free_circle_not_told_from_a_held_one_does_not_take_its_place() {
    let mut sk = Sketch::new();
    let link = sk
        .add_link(
            LinkKind::Intersect,
            LinkSource::Body { body: "Layer".into() },
            &[LinkGeom::Circle(Vec2::ZERO, 3.0), LinkGeom::Circle(Vec2::ZERO, 3.0 + 1e-8)],
        )
        .unwrap();
    let circles = sk.link_curves(&link);
    assert_eq!(circles.len(), 2);
    let ids: Vec<String> = circles.iter().map(|c| sk.curves[*c].id.clone()).collect();
    let arc = sk.add_arc(Vec2::ZERO, Vec2::new(0.6, 3.0), Vec2::new(-0.6, 3.0), [None; 3], Some("on_held")).unwrap();
    sk.add_constraint(ConstraintKind::Concentric { a: circles[0], b: arc }, None).unwrap();
    let update = sk.update_link_detail(&link, &[LinkGeom::Circle(Vec2::ZERO, 3.1), LinkGeom::Point(Vec2::new(40.0, 0.0))]).unwrap();
    assert!(update.rebuilt);
    assert!(ids.iter().all(|id| sk.curve_index(id).is_none()), "{:?}", sk.curves);
}

/// A circle that kept its radius keeps it beside one halfway between two new ones: of old 5 and
/// 9 and new 5, 8 and 10, the 5 is paired, the 9 is left unpaired rather than guessed.
#[test]
fn concentric_circles_pair_what_every_best_pairing_agrees_on() {
    let old = [(0, 5.0, true), (1, 9.0, true)];
    assert_eq!(pair_by_radius(&old, &[(0, 5.0), (1, 8.0), (2, 10.0)]), Some(vec![(0, 0)]));
    // old 3 and 4, new 1, 4 and 6: the order kept, the radii moved least (#14249).
    assert_eq!(pair_by_radius(&[(0, 3.0, false), (1, 4.0, false)], &[(0, 1.0), (1, 4.0), (2, 6.0)]), Some(vec![(0, 0), (1, 1)]));
    // one old circle halfway between two new ones: neither.
    assert_eq!(pair_by_radius(&[(0, 3.0, false)], &[(0, 2.0), (1, 4.0)]), Some(vec![]));
    // a held circle is paired before a free one nearer.
    assert_eq!(pair_by_radius(&[(0, 18.95, false), (1, 19.0, true)], &[(0, 18.97)]), Some(vec![(1, 0)]));
    // as many of each: by rank.
    assert_eq!(pair_by_radius(&[(0, 10.0, false), (1, 8.0, false)], &[(0, 6.0), (1, 8.0)]), Some(vec![(1, 0), (0, 1)]));
}

/// What cannot be told apart is not paired, and hostile input is no crash: radii not apart, not
/// numbers or infinite, an empty side, more than MAX_FAMILY circles a side.
#[test]
fn concentric_circles_that_cannot_be_told_apart_are_not_paired() {
    assert_eq!(pair_by_radius(&[(0, 3.0, false), (1, 3.0, false)], &[(0, 3.0)]), Some(vec![]));
    assert_eq!(pair_by_radius(&[(0, f64::NAN, false), (1, 3.0, false)], &[(0, 3.0)]), Some(vec![(1, 0)]));
    // two circles of one radius: the third is still paired.
    let old = [(0, 8.0, false), (1, 8.0, false), (2, 10.0, true)];
    assert_eq!(pair_by_radius(&old, &[(0, 8.2), (1, 8.2), (2, 10.3)]), Some(vec![(2, 2)]));
    assert_eq!(pair_by_radius(&[(0, f64::INFINITY, false)], &[(0, 3.0), (1, 4.0)]), Some(vec![]));
    assert_eq!(pair_by_radius(&[], &[(0, 3.0)]), Some(vec![]));
    assert_eq!(pair_by_radius(&[(0, 3.0, false)], &[]), Some(vec![]));
    let many: Vec<(usize, f64)> = (0..=MAX_FAMILY).map(|i| (i, 1.0 + i as f64)).collect();
    assert_eq!(pair_by_radius(&[(0, 3.0, false)], &many), None);
}

/// A section through a plate of 1500 holes, each held by the sketch, rebuilt with a point the
/// section gained: every hole keeps its id and nothing is dropped. The bound on the work of
/// matching circles does not cut off a large, ordinary link.
#[test]
fn a_rebuilt_link_of_many_held_holes_drops_nothing() {
    let mut holes: Vec<LinkGeom> = (0..1500).map(|i| LinkGeom::Circle(Vec2::new(f64::from(i % 50) * 3.0, f64::from(i / 50) * 3.0), 1.0)).collect();
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Plate".into() }, &holes).unwrap();
    let circles = sk.link_curves(&link);
    assert_eq!(circles.len(), 1500);
    for pair in circles.chunks(2) {
        if let [a, b] = pair {
            sk.add_constraint(ConstraintKind::Equal { a: *a, b: *b }, None).unwrap();
        }
    }
    let ids: Vec<String> = circles.iter().map(|c| sk.curves[*c].id.clone()).collect();
    holes.push(LinkGeom::Point(Vec2::new(1.5, 1.5)));
    let update = sk.update_link_detail(&link, &holes).unwrap();
    assert!(update.rebuilt);
    assert!(update.dropped.is_empty(), "{} dropped", update.dropped.len());
    assert!(ids.iter().all(|id| sk.curve_index(id).is_some()));
}

#[test]
fn a_saved_face_arc_keeps_its_two_curve_ids_when_read_whole() {
    let mut sketch = Sketch::new();
    let center = Vec2::new(0.0, 0.0);
    let start = Vec2::new(5.0, 0.0);
    let join = Vec2::new(-5.0, 0.0);
    let end = Vec2::new(0.0, -5.0);
    let chord = LinkGeom::Line(end, start);
    let saved = [LinkGeom::Arc { c: center, a: start, b: join }, LinkGeom::Arc { c: center, a: join, b: end }, chord.clone()];
    let link = sketch.add_link(LinkKind::Project, face(), &saved).unwrap();
    let ids = |sketch: &Sketch| sketch.link_curves(&link).iter().map(|index| sketch.curves[*index].id.clone()).collect::<Vec<_>>();
    let before = ids(&sketch);
    let mut changed_arc = sketch.clone();

    let fresh = [LinkGeom::Arc { c: center, a: start, b: end }, chord];
    sketch.update_link(&link, &fresh).unwrap();
    assert_eq!(ids(&sketch), before);
    let profiles = crate::find_profiles(&sketch);
    assert_eq!(profiles.len(), 1);
    let major_area = 12.5 * (3.0 * std::f64::consts::FRAC_PI_2 + 1.0);
    assert!((profiles[0].area - major_area).abs() < 1e-9);

    // Swapping the ends gives the complementary arc. The saved split is outside it.
    let other = [LinkGeom::Arc { c: center, a: end, b: start }, LinkGeom::Line(start, end)];
    changed_arc.update_link(&link, &other).unwrap();
    assert_eq!(ids(&changed_arc).len(), 2);
    let profiles = crate::find_profiles(&changed_arc);
    assert_eq!(profiles.len(), 1);
    let minor_area = 12.5 * (std::f64::consts::FRAC_PI_2 - 1.0);
    assert!((profiles[0].area - minor_area).abs() < 1e-9);
}

/// `build_link` before #28863, to compare with: each new point and curve id searched the whole
/// sketch (`add_point`, `fresh`).
fn build_link_one_id_at_a_time(sk: &mut Sketch, id: &str, lay: &Layout) -> Result<Vec<Option<usize>>> {
    if sk.curves.len().saturating_add(lay.curves.len()) > crate::limits::max_curves() {
        return Err(SketchError::TooLarge);
    }
    let mut idx: Vec<Option<usize>> = vec![None; lay.pts.len()];
    let mut point = |sk: &mut Sketch, li: usize| -> Result<usize> {
        if let Some(Some(i)) = idx.get(li) {
            return Ok(*i);
        }
        let p = lay.pts.get(li).copied().ok_or_else(|| SketchError::Invalid("link point".into()))?;
        let i = sk.add_point(p, None)?;
        if let Some(sp) = sk.points.get_mut(i) {
            sp.fixed = true;
            sp.link = Some(id.to_string());
        }
        if let Some(slot) = idx.get_mut(li) {
            *slot = Some(i);
        }
        Ok(i)
    };
    for c in &lay.curves {
        let (kind, prefix) = match *c {
            LCurve::Line(a, b) => (CurveKind::Line { a: point(sk, a)?, b: point(sk, b)? }, "l"),
            LCurve::Circle(c, r) => (CurveKind::Circle { c: point(sk, c)?, r }, "c"),
            LCurve::Arc(c, a, b) => (CurveKind::Arc { c: point(sk, c)?, a: point(sk, a)?, b: point(sk, b)? }, "a"),
            LCurve::Conic(a, b, x, rho) => (CurveKind::Conic { a: point(sk, a)?, b: point(sk, b)?, apex: point(sk, x)?, rho }, "n"),
            LCurve::Ellipse(c, m, r) => (CurveKind::Ellipse { c: point(sk, c)?, m: point(sk, m)?, r }, "e"),
            LCurve::Spline(a, b, f, n, control, degree, periodic, ref nurbs) => {
                let mut pts = vec![point(sk, a)?];
                for i in f..f + n {
                    pts.push(point(sk, i)?);
                }
                pts.push(point(sk, b)?);
                (CurveKind::Spline { pts, control, degree, periodic, nurbs: nurbs.clone(), handles: Vec::new() }, "s")
            }
        };
        let cid = sk.fresh(prefix)?;
        sk.curves.push(Curve {
            id: cid,
            kind,
            construction: false,
            reversed: false,
            link: Some(id.to_string()),
            centerline: false,
            fixed: false,
            infinite: false,
            spline_handle_of: None,
            spline_control_polygon_of: None,
            cut_from: None,
            cut_span: None,
            cut_order: None,
        });
    }
    for li in &lay.lone {
        point(sk, *li)?;
    }
    Ok(idx)
}

/// #28863: building a link searched the whole sketch for each new point and curve id, so a long
/// text took time in proportion to its size times the sketch's. A batch searches it for none and
/// gives the same entities, ids and counters as before, past ids the counters would reuse too.
#[test]
fn a_link_gets_the_ids_one_at_a_time_gave_without_searching_the_sketch_for_them() {
    let mut base = Sketch::new();
    for id in ["p1", "p2", "l1", "c1", "a1", "n1", "e1", "s1"] {
        base.add_point(Vec2::ZERO, Some(id)).unwrap();
    }
    let mut geom = crate::text_geometry("Ag8", Vec2::ZERO, 10.0, 0.0).unwrap();
    geom.extend([
        LinkGeom::Circle(Vec2::new(40.0, 0.0), 3.0),
        LinkGeom::Arc { c: Vec2::new(50.0, 0.0), a: Vec2::new(53.0, 0.0), b: Vec2::new(50.0, 3.0) },
        LinkGeom::Conic { a: Vec2::new(60.0, 0.0), apex: Vec2::new(62.0, 4.0), b: Vec2::new(64.0, 0.0), rho: 0.5 },
        LinkGeom::Ellipse { c: Vec2::new(70.0, 0.0), major: Vec2::new(74.0, 0.0), minor: 2.0 },
        LinkGeom::Spline {
            pts: vec![Vec2::new(80.0, 0.0), Vec2::new(82.0, 3.0), Vec2::new(84.0, 0.0)],
            control: false,
            degree: 3,
            periodic: false,
            nurbs: None,
        },
        LinkGeom::Point(Vec2::new(90.0, 5.0)),
    ]);
    let lay = layout(&geom, LinkKind::Project).unwrap();
    let (mut batched, mut one_by_one) = (base.clone(), base);
    crate::tests::take_id_scans();
    let made = batched.build_link("j1", &lay).unwrap();
    assert_eq!(crate::tests::take_id_scans(), 0, "searches of the whole sketch for an id");
    let before = build_link_one_id_at_a_time(&mut one_by_one, "j1", &lay).unwrap();
    assert!(crate::tests::take_id_scans() >= lay.curves.len() + lay.pts.len(), "one search per entity before");
    assert_eq!(made, before);
    assert_eq!(batched, one_by_one, "the same entities and ids");
    for prefix in ["p", "l", "c", "a", "n", "e", "s"] {
        assert_eq!(batched.fresh(prefix).unwrap(), one_by_one.fresh(prefix).unwrap(), "the counters carry on alike");
    }
}

/// The batch refuses the same point at the point limit, after the same entities.
#[test]
fn a_link_past_the_point_limit_is_refused_at_the_same_point_as_before() {
    let max = crate::limits::max_points();
    // With the origin, three points short of the limit: the square's first two sides fit, the
    // third side's new corner is refused.
    let mut base = Sketch::new();
    {
        let mut batch = base.batch();
        for _ in 4..max {
            batch.add_point(Vec2::ZERO, None).unwrap();
        }
    }
    let lay = layout(&square(1.0), LinkKind::Project).unwrap();
    let (mut batched, mut one_by_one) = (base.clone(), base);
    assert!(matches!(batched.build_link("j1", &lay), Err(SketchError::TooLarge)));
    assert!(matches!(build_link_one_id_at_a_time(&mut one_by_one, "j1", &lay), Err(SketchError::TooLarge)));
    assert_eq!((batched.points.len(), batched.curves.len()), (max, 2));
    assert_eq!(batched, one_by_one, "the same entities before the refusal");
}

/// #28652: `update_link_read` numbers the fresh layout's points with a table and finds the held
/// points by binary search, where it scanned `order` and the link's points for each use.
mod first_use {
    use super::*;
    use crate::tests::Lcg;

    /// The numbering before #28652, kept as the reference: `order` by `contains`, each place by
    /// `position`. `compared` counts the entries those scans read.
    fn old_numbering(lay: &Layout, probe: &[usize], compared: &mut usize) -> (Vec<usize>, Vec<usize>) {
        let mut order: Vec<usize> = Vec::new();
        let mut find = |order: &[usize], i: usize| {
            let hit = order.iter().position(|q| *q == i);
            *compared += hit.map_or(order.len(), |k| k + 1);
            hit
        };
        for c in &lay.curves {
            let used: Vec<usize> = match *c {
                LCurve::Line(a, b) => vec![a, b],
                LCurve::Circle(c, _) => vec![c],
                LCurve::Arc(c, a, b) => vec![c, a, b],
                LCurve::Conic(a, b, x, _) => vec![a, b, x],
                LCurve::Ellipse(c, m, _) => vec![c, m],
                LCurve::Spline(a, b, f, n, ..) => std::iter::once(a).chain(f..f + n).chain([b]).collect(),
            };
            for i in used {
                if find(&order, i).is_none() {
                    order.push(i);
                }
            }
        }
        for i in &lay.lone {
            if find(&order, *i).is_none() {
                order.push(*i);
            }
        }
        let places = probe.iter().map(|i| find(&order, *i).unwrap_or(usize::MAX)).collect();
        (order, places)
    }

    fn new_numbering(lay: &Layout, probe: &[usize]) -> (Vec<usize>, Vec<usize>) {
        let (order, place) = first_use_order(lay);
        (order, probe.iter().map(|i| place.get(i).copied().unwrap_or(usize::MAX)).collect())
    }

    /// Random geometry on a coarse grid, so points are shared, repeated and dropped: every kind
    /// of curve, lone points on curves and apart, repeated and degenerate lines, non-finite input.
    fn random_geom(rng: &mut Lcg, n: usize) -> Vec<LinkGeom> {
        let p = |rng: &mut Lcg| Vec2::new((rng.next() * 8.0).floor(), (rng.next() * 8.0).floor());
        (0..n)
            .map(|_| match (rng.next() * 9.0) as usize {
                0 => LinkGeom::Line(p(rng), p(rng)),
                1 => LinkGeom::Circle(p(rng), 1.0 + rng.next()),
                2 => {
                    let c = p(rng);
                    LinkGeom::Arc { c, a: c + Vec2::new(2.0, 0.0), b: c + Vec2::new(0.0, 2.0) }
                }
                3 => LinkGeom::Conic { a: p(rng), apex: p(rng) + Vec2::new(0.5, 0.5), b: p(rng), rho: 0.5 },
                4 => LinkGeom::Ellipse { c: p(rng), major: p(rng) + Vec2::new(0.25, 0.0), minor: 0.5 },
                5 => {
                    let pts = (0..2 + (rng.next() * 4.0) as usize).map(|_| p(rng) + Vec2::new(rng.next(), rng.next())).collect();
                    LinkGeom::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None }
                }
                6 => LinkGeom::Point(p(rng)),
                7 => LinkGeom::Line(Vec2::new(f64::NAN, 0.0), p(rng)),
                _ => LinkGeom::Line(Vec2::ZERO, Vec2::new(1.0, 0.0)),
            })
            .collect()
    }

    #[test]
    fn the_table_numbers_points_as_the_scans_did() {
        let mut rng = Lcg(28652);
        let mut layouts = 0;
        for round in 0..300 {
            let geom = random_geom(&mut rng, 1 + round % 40);
            for kind in [LinkKind::Project, LinkKind::Intersect] {
                let Ok(lay) = layout(&geom, kind) else { continue };
                // Every point, and indices past the end that neither numbering holds.
                let probe: Vec<usize> = (0..lay.pts.len() + 3).chain([usize::MAX]).collect();
                assert_eq!(new_numbering(&lay, &probe), old_numbering(&lay, &probe, &mut 0), "round {round} {kind:?}");
                layouts += 1;
            }
        }
        assert!(layouts > 500);
        let empty = Layout { pts: Vec::new(), lone: Vec::new(), curves: Vec::new() };
        assert_eq!(new_numbering(&empty, &[0]), (Vec::new(), vec![usize::MAX]));
    }

    /// A long chain of conics (a line of text's outline, say) moved: the link keeps its curves
    /// and points, each at its fresh place, and the numbering looks each use up once.
    #[test]
    fn a_moved_long_chain_keeps_its_entities_and_is_numbered_in_linear_work() {
        let chain = |by: Vec2| -> Vec<LinkGeom> {
            (0..4000)
                .map(|k| {
                    let x = f64::from(k);
                    LinkGeom::Conic { a: Vec2::new(x, 0.0) + by, apex: Vec2::new(x + 0.5, 0.5) + by, b: Vec2::new(x + 1.0, 0.0) + by, rho: 0.5 }
                })
                .collect()
        };
        let mut sk = Sketch::new();
        // A point of the sketch's own first, and a second link after: the link's points are a
        // run in the middle of the sketch's.
        sk.add_point(Vec2::new(-5.0, -5.0), None).unwrap();
        let link = sk.add_link(LinkKind::Project, LinkSource::Edge { body: "Label".into(), at: Vec3::ZERO }, &chain(Vec2::ZERO)).unwrap();
        sk.add_link(LinkKind::Project, LinkSource::Edge { body: "Other".into(), at: Vec3::ZERO }, &square(50.0)).unwrap();
        let points = sk.link_points(&link);
        assert_eq!(points.len(), 8001);
        for pi in 0..sk.points.len() {
            assert_eq!(points.binary_search(&pi).ok(), points.iter().position(|q| *q == pi));
        }
        let ids = |sk: &Sketch| sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>();
        let before = (ids(&sk), sk.link_points(&link));
        let by = Vec2::new(0.25, 0.75);
        let fresh = chain(by);
        ORDER_LOOKUPS.with(|n| n.set(0));
        let update = sk.update_link_detail(&link, &fresh).unwrap();
        let lookups = ORDER_LOOKUPS.with(std::cell::Cell::get);
        assert!(!update.rebuilt && update.dropped.is_empty());
        assert_eq!((ids(&sk), sk.link_points(&link)), before);
        for (ci, g) in sk.link_curves(&link).into_iter().zip(&fresh) {
            let (CurveKind::Conic { a, b, apex, .. }, LinkGeom::Conic { a: fa, apex: fx, b: fb, .. }) = (&sk.curves[ci].kind, g) else { panic!() };
            assert_eq!((sk.points[*a].pos, sk.points[*b].pos, sk.points[*apex].pos), (*fa, *fb, *fx));
        }
        // Three uses per conic, once each; the scans read about half the order per use.
        let lay = layout(&fresh, LinkKind::Project).unwrap();
        let mut compared = 0;
        let probe: Vec<usize> = lay.curves.iter().flat_map(curve_points).collect();
        assert_eq!(new_numbering(&lay, &probe), old_numbering(&lay, &probe, &mut compared));
        println!("first-use numbering of 4000 conics: {lookups} table lookups, the scans read {compared} entries");
        assert_eq!(lookups, 12_000);
        assert!(compared > 1000 * lookups, "{compared}");
    }
}

#[test]
fn renewing_a_face_link_refuses_curves_made_construction_or_followed_by_a_text() {
    // A reading the held one cannot be matched to (`ambiguous_face_refresh_preserves_last_geometry_and_marks_link_lost`).
    let (held, fresh) = (ring(true, 10.0, 9.9), ring(false, 10.0, 2.0));
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &held).unwrap();
    assert!(sk.renew_unheld_link(&link, &fresh, &[]).unwrap().rebuilt);
    assert!(!sk.link(&link).unwrap().lost);
    for hold in ["construction", "text path"] {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &held).unwrap();
        let first = sk.link_curves(&link)[0];
        if hold == "construction" {
            sk.curves.get_mut(first).unwrap().construction = true;
        } else {
            let style = crate::TextStyle { path: Some(sk.curves[first].id.clone()), ..Default::default() };
            let text = LinkSource::Text {
                text: "O".into(),
                at: Vec2::ZERO,
                height: 1.0,
                angle: 0.0,
                font: None,
                color: None,
                style,
                exprs: Default::default(),
            };
            sk.add_link(LinkKind::Text, text, &[LinkGeom::Circle(Vec2::new(30.0, 0.0), 0.5)]).unwrap();
        }
        let before = sk.clone();
        assert!(sk.renew_unheld_link(&link, &fresh, &[]).is_err(), "{hold}");
        assert_eq!(sk, before, "{hold}");
    }
}

/// #29086: a projected face whose `curve_edges` has unique persistent names for most edges and
/// empty names for a few unnamed curves (such as small corner fillets) must still match the face
/// across a parameter resize instead of discarding all names, rebuilding with fresh arc ids, and
/// dropping `PointOnCurve` constraints on the projected arcs.
#[test]
fn partially_named_face_keeps_arc_ids_and_constraints_across_resize_and_rebuild() {
    // Quarter-ring plate with two small corner arcs (radius 4) and two big concentric arcs
    // (inner radius `r_in`, outer radius `r_out`), plus connecting straight segments (12 curves).
    let quarter_ring = |r_in: f64, r_out: f64, flip_line: bool| -> (Vec<LinkGeom>, Vec<String>) {
        let cr = 4.0;
        let line = |a: Vec2, b: Vec2, flip: bool| if flip { LinkGeom::Line(b, a) } else { LinkGeom::Line(a, b) };
        let p0 = Vec2::new(r_in, 0.0);
        let p1 = Vec2::new(r_out - cr, 0.0);
        let p2 = Vec2::new(r_out, cr);
        let c_br = Vec2::new(r_out - cr, cr);
        let p3 = Vec2::new(r_out, 10.0);
        let p4 = Vec2::new(10.0, r_out);
        let p5 = Vec2::new(cr, r_out);
        let p6 = Vec2::new(0.0, r_out - cr);
        let c_tl = Vec2::new(cr, r_out - cr);
        let p7 = Vec2::new(0.0, r_in);
        let m_bot = Vec2::new((r_in + r_out - cr) * 0.5, 0.0);
        let m_top = Vec2::new(0.0, (r_in + r_out - cr) * 0.5);
        let geom = vec![
            LinkGeom::Arc { c: Vec2::ZERO, a: p3, b: p4 },
            LinkGeom::Arc { c: Vec2::ZERO, a: p0, b: p7 },
            LinkGeom::Arc { c: c_br, a: p1, b: p2 },
            LinkGeom::Arc { c: c_tl, a: p5, b: p6 },
            line(p0, m_bot, flip_line),
            LinkGeom::Line(m_bot, p1),
            LinkGeom::Line(p2, p3),
            LinkGeom::Line(p4, p5),
            LinkGeom::Line(p6, m_top),
            LinkGeom::Line(m_top, p7),
        ];
        let names = vec![
            "F8:side:a1|F8:top".into(),
            "F8:side:a2|F8:top".into(),
            String::new(),
            String::new(),
            "F8:side:l1|F8:top".into(),
            "F8:side:l2|F8:top".into(),
            "F8:side:l3|F8:top".into(),
            "F8:side:l4|F8:top".into(),
            "F8:side:l5|F8:top".into(),
            "F8:side:l6|F8:top".into(),
        ];
        (geom, names)
    };

    let (initial, initial_names) = quarter_ring(60.0, 80.0, false);
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &initial).unwrap();
    sk.set_link_curve_edges(&link, &initial, &initial_names);
    let initial_ids: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    let outer_arc = sk.link_curves(&link)[0];
    let inner_arc = sk.link_curves(&link)[1];

    // Tie 4 user points onto the two big projected arcs via PointOnCurve.
    let mut held_pts = Vec::new();
    for (arc_idx, r, ang) in [
        (outer_arc, 80.0_f64.det_hypot(10.0), 0.5_f64),
        (outer_arc, 80.0_f64.det_hypot(10.0), 1.0_f64),
        (inner_arc, 60.0_f64, 0.5_f64),
        (inner_arc, 60.0_f64, 1.0_f64),
    ] {
        let p = sk.add_point(Vec2::new(r * ang.det_cos(), r * ang.det_sin()), None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p, c: arc_idx }, None).unwrap();
        held_pts.push((sk.points[p].id.clone(), arc_idx == outer_arc));
    }
    assert_eq!(sk.constraints.len(), 4);

    // Case 1: shrink parameter strongly (60..80 -> 25..45) with curves arriving in a rotated order
    // and one named line reversed end-for-end. Must update in place with zero dropped constraints.
    let mut sk_resize = sk.clone();
    let (resized, resized_names) = quarter_ring(25.0, 45.0, true);
    let shift = 3;
    let fresh: Vec<LinkGeom> = (0..resized.len()).map(|i| resized[(i + shift) % resized.len()].clone()).collect();
    let fresh_names: Vec<String> = (0..resized_names.len()).map(|i| resized_names[(i + shift) % resized_names.len()].clone()).collect();
    let update = sk_resize.update_link_named_detail(&link, &fresh, &fresh_names).unwrap();
    assert!(!update.rebuilt, "partially named same-topology resize should update in place, not rebuild");
    assert!(update.dropped.is_empty(), "no constraints should be dropped: {:?}", update.dropped);
    let after_ids: Vec<String> = sk_resize.link_curves(&link).iter().map(|c| sk_resize.curves[*c].id.clone()).collect();
    assert_eq!(after_ids, initial_ids, "every curve (named and unnamed) keeps its id");
    assert_eq!(sk_resize.link(&link).unwrap().curve_edges, initial_names);
    assert_eq!(sk_resize.constraints.len(), 4);
    assert!(solve(&mut sk_resize).ok());
    let new_r_out = 45.0_f64.det_hypot(10.0);
    for (pid, is_outer) in &held_pts {
        let pos = sk_resize.points[sk_resize.point_index(pid).unwrap()].pos;
        let want = if *is_outer { new_r_out } else { 25.0 };
        assert!((pos.len() - want).abs() < 1e-6, "{pid}: radius {} vs {want}", pos.len());
    }

    // Case 2: genuine topology change (extra split on a named line -> 11 curves, forcing rebuild)
    // combined with the same large parameter resize (60..80 -> 25..45). The uniquely named arcs
    // must keep their ids and all 4 PointOnCurve constraints must survive the rebuild.
    let mut sk_rebuild = sk;
    let (mut changed, mut changed_names) = quarter_ring(25.0, 45.0, false);
    // Split line index 5 (`F8:side:l2|F8:top`) into two segments so curve count changes (10 -> 11).
    let LinkGeom::Line(la, lb) = changed[5] else { panic!() };
    let mid = la.lerp(lb, 0.5);
    changed[5] = LinkGeom::Line(la, mid);
    changed.push(LinkGeom::Line(mid, lb));
    changed_names[5] = "F8:side:l2a|F8:top".into();
    changed_names.push("F8:side:l2b|F8:top".into());
    let update = sk_rebuild.update_link_named_detail(&link, &changed, &changed_names).unwrap();
    assert!(update.rebuilt);
    assert!(update.dropped.is_empty(), "named resized arcs should keep PointOnCurve across rebuild: {:?}", update.dropped);
    assert!(sk_rebuild.curve_index(&initial_ids[0]).is_some(), "outer arc keeps id {}", initial_ids[0]);
    assert!(sk_rebuild.curve_index(&initial_ids[1]).is_some(), "inner arc keeps id {}", initial_ids[1]);
    assert_eq!(sk_rebuild.constraints.len(), 4);
    assert!(solve(&mut sk_rebuild).ok());

    // Case 3: safety control — two isolated unnamed sibling holes that both move ambiguously
    // (rotating 90 deg) must NOT be guessed by partial-name matching.
    let plate = |c1: Vec2, c2: Vec2| {
        let mut g = square(10.0);
        g.push(LinkGeom::Circle(c1, 1.0));
        g.push(LinkGeom::Circle(c2, 1.0));
        g
    };
    let partial_hole_names: Vec<String> = ["o0", "o1", "o2", "o3", "", ""].map(String::from).to_vec();
    let mut amb = Sketch::new();
    let h0 = plate(Vec2::new(-3.0, 0.0), Vec2::new(3.0, 0.0));
    let hlink = amb.add_link(LinkKind::Project, face(), &h0).unwrap();
    amb.set_link_curve_edges(&hlink, &h0, &partial_hole_names);
    let saved_amb = amb.clone();
    let h1 = plate(Vec2::new(0.0, -3.0), Vec2::new(0.0, 3.0));
    assert!(amb.update_link_named(&hlink, &h1, &partial_hole_names).is_err());
    assert!(amb.link(&hlink).unwrap().lost);
    assert_eq!(amb.points, saved_amb.points);
    assert_eq!(amb.curves, saved_amb.curves);

    // Case 4: stationary isolated unnamed hole alongside resized named outer edges IS matched
    // unambiguously by exact unchanged geometry.
    let mut stat = saved_amb;
    let h_resized = {
        let mut g = square(25.0);
        g.push(LinkGeom::Circle(Vec2::new(-3.0, 0.0), 1.0));
        g.push(LinkGeom::Circle(Vec2::new(3.0, 0.0), 1.0));
        g
    };
    let stat_ids: Vec<String> = stat.link_curves(&hlink).iter().map(|c| stat.curves[*c].id.clone()).collect();
    assert_eq!(stat.update_link_named(&hlink, &h_resized, &partial_hole_names).map_err(|e| e.to_string()), Ok(false));
    assert_eq!(stat.link_curves(&hlink).iter().map(|c| stat.curves[*c].id.clone()).collect::<Vec<_>>(), stat_ids);

    // Case 5: rounded-end quarter-ring slot — two named concentric arcs bridged directly by two
    // unnamed semicircular end-arcs. Arc start/end roles distinguish the two unnamed caps even
    // when both bridge the exact same pair of named arcs.
    let slot_ring = |r_in: f64, r_out: f64| -> (Vec<LinkGeom>, Vec<String>) {
        let r_mid = 0.5 * (r_in + r_out);
        let geom = vec![
            LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(r_out, 0.0), b: Vec2::new(0.0, r_out) },
            LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(r_in, 0.0), b: Vec2::new(0.0, r_in) },
            LinkGeom::Arc { c: Vec2::new(r_mid, 0.0), a: Vec2::new(r_in, 0.0), b: Vec2::new(r_out, 0.0) },
            LinkGeom::Arc { c: Vec2::new(0.0, r_mid), a: Vec2::new(0.0, r_out), b: Vec2::new(0.0, r_in) },
        ];
        let names = vec!["F8:side:a1|F8:top".into(), "F8:side:a2|F8:top".into(), String::new(), String::new()];
        (geom, names)
    };
    let (s0, s0_names) = slot_ring(60.0, 80.0);
    let mut ssk = Sketch::new();
    let slink = ssk.add_link(LinkKind::Project, face(), &s0).unwrap();
    ssk.set_link_curve_edges(&slink, &s0, &s0_names);
    let sids: Vec<String> = ssk.link_curves(&slink).iter().map(|c| ssk.curves[*c].id.clone()).collect();
    let (s1, s1_names) = slot_ring(20.0, 40.0);
    let s1_rev: Vec<LinkGeom> = s1.into_iter().rev().collect();
    let s1_names_rev: Vec<String> = s1_names.into_iter().rev().collect();
    let update = ssk.update_link_named_detail(&slink, &s1_rev, &s1_names_rev).unwrap();
    assert!(!update.rebuilt);
    assert!(update.dropped.is_empty());
    assert_eq!(ssk.link_curves(&slink).iter().map(|c| ssk.curves[*c].id.clone()).collect::<Vec<_>>(), sids);

    // Case 6: named circle A moves while a new unnamed circle B takes A's old centre in a rebuild.
    // Both the saved curve ID and constraints (PointOnCurve) must resolve consistently to A.
    let mut csk = Sketch::new();
    let c0 = vec![LinkGeom::Circle(Vec2::new(0.0, 0.0), 5.0)];
    let c0_names = vec!["hole-A".to_string()];
    let clink = csk.add_link(LinkKind::Project, face(), &c0).unwrap();
    csk.set_link_curve_edges(&clink, &c0, &c0_names);
    let old_a_idx = csk.link_curves(&clink)[0];
    let old_a_id = csk.curves[old_a_idx].id.clone();
    let rider = csk.add_point(Vec2::new(5.0, 0.0), None).unwrap();
    csk.add_constraint(ConstraintKind::PointOnCurve { p: rider, c: old_a_idx }, None).unwrap();
    let c1 = vec![LinkGeom::Circle(Vec2::new(0.0, 0.0), 5.0), LinkGeom::Circle(Vec2::new(30.0, 0.0), 5.0)];
    let c1_names = vec!["hole-B".to_string(), "hole-A".to_string()];
    let update = csk.update_link_named_detail(&clink, &c1, &c1_names).unwrap();
    assert!(update.rebuilt);
    assert!(update.dropped.is_empty());
    let new_a_idx = csk.curve_index(&old_a_id).expect("hole-A kept its saved curve id");
    let CurveKind::Circle { c: centre_a, .. } = csk.curves[new_a_idx].kind else { panic!("expected circle") };
    assert!(csk.points[centre_a].pos.dist(Vec2::new(30.0, 0.0)) < 1e-9, "saved id followed named hole-A");
    assert!(
        csk.constraints.iter().any(|k| matches!(k.kind, ConstraintKind::PointOnCurve { c, .. } if c == new_a_idx)),
        "PointOnCurve must point to the same curve as saved id (hole-A, not hole-B): {:?}",
        csk.constraints
    );

    // Case 7: a lone named line moves and reverses `(0,0)->(4,0)` to `(4,10)->(0,10)` in a
    // rebuild. Because its traversal direction is unknown, an offset referencing it is reported as
    // unresolved instead of silently flipping to the opposite side.
    let mut osk = Sketch::new();
    let l0 = vec![LinkGeom::Line(Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0))];
    let l0_names = vec!["edge-1".to_string()];
    let olink = osk.add_link(LinkKind::Intersect, face(), &l0).unwrap();
    osk.set_link_curve_edges(&olink, &l0, &l0_names);
    let src_id = osk.curves[osk.link_curves(&olink)[0]].id.clone();
    let out = osk.add_line(Vec2::new(0.0, 1.0), Vec2::new(4.0, 1.0), None, None, None).unwrap();
    let out_id = osk.curves[out].id.clone();
    osk.offsets.push(crate::offset::OffsetChain {
        sources: vec![(src_id.clone(), true)],
        outputs: vec![out_id],
        distance: 1.0,
        closed: false,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    osk.refresh_offsets().unwrap();
    let l1 = vec![LinkGeom::Line(Vec2::new(4.0, 10.0), Vec2::new(0.0, 10.0)), LinkGeom::Line(Vec2::new(20.0, 0.0), Vec2::new(24.0, 0.0))];
    let l1_names = vec!["edge-1".to_string(), "edge-2".to_string()];
    osk.update_link_named_detail(&olink, &l1, &l1_names).unwrap();
    assert!(osk.curve_index(&src_id).is_some(), "curve id itself is preserved");
    assert!(osk.refresh_offsets().is_err(), "offset must report unresolved when moved line direction is unknown");

    // Case 8: a named spline reversed with a different degree (or reversed with the same degree)
    // must NOT be updated in place by `named_point_map` so a constraint on its left end cannot
    // jump to the opposite end.
    let mut spl = Sketch::new();
    let sp0 = vec![LinkGeom::Spline {
        pts: vec![Vec2::new(0.0, 0.0), Vec2::new(5.0, 1.0), Vec2::new(10.0, 0.0)],
        control: true,
        degree: 2,
        periodic: false,
        nurbs: None,
    }];
    let sp_names = vec!["spl-1".to_string()];
    let splink = spl.add_link(LinkKind::Project, face(), &sp0).unwrap();
    spl.set_link_curve_edges(&splink, &sp0, &sp_names);
    let CurveKind::Spline { pts: ref sp_pts, .. } = spl.curves[spl.link_curves(&splink)[0]].kind else {
        panic!("expected spline");
    };
    let left_end = sp_pts[0];
    let pin = spl.add_point(Vec2::new(0.0, 0.0), None).unwrap();
    spl.add_constraint(ConstraintKind::Coincident { p: pin, q: left_end }, None).unwrap();
    let sp1 = vec![LinkGeom::Spline {
        pts: vec![Vec2::new(10.0, 0.0), Vec2::new(5.0, 2.0), Vec2::new(0.0, 0.0)],
        control: true,
        degree: 1,
        periodic: false,
        nurbs: None,
    }];
    let update = spl.update_link_named_detail(&splink, &sp1, &sp_names).unwrap();
    assert!(update.rebuilt, "reversed/re-degreed spline must take the rebuild path, not in-place index pairing");
    assert!(solve(&mut spl).ok());
    let pin_now = spl.points[pin].pos;
    assert!(pin_now.dist(Vec2::new(0.0, 0.0)) < 1e-6, "left-end constraint stayed at x=0, not x=10: {pin_now:?}");

    // Case 9: far from the origin (`x = 1_000_000`), two unnamed holes spaced 0.5 mm apart that
    // both shift 0.9 mm must NOT pass Pass B's exact-geometry fallback (unscaled tolerance).
    let far = |shift: f64, half: f64| {
        let cx = 1_000_000.0;
        vec![
            LinkGeom::Line(Vec2::new(cx - half, -half), Vec2::new(cx + half, -half)),
            LinkGeom::Line(Vec2::new(cx + half, -half), Vec2::new(cx + half, half)),
            LinkGeom::Line(Vec2::new(cx + half, half), Vec2::new(cx - half, half)),
            LinkGeom::Line(Vec2::new(cx - half, half), Vec2::new(cx - half, -half)),
            LinkGeom::Circle(Vec2::new(cx - 0.25 + shift, 0.0), 0.1),
            LinkGeom::Circle(Vec2::new(cx + 0.25 + shift, 0.0), 0.1),
        ]
    };
    let mut fsk = Sketch::new();
    let f0 = far(0.0, 2.0);
    let flink = fsk.add_link(LinkKind::Project, face(), &f0).unwrap();
    fsk.set_link_curve_edges(&flink, &f0, &partial_hole_names);
    let saved_fsk = fsk.clone();
    let f1 = far(0.9, 4.0);
    assert!(fsk.update_link_named(&flink, &f1, &partial_hole_names).is_err(), "0.9 mm shift at x=1e6 must not match as stationary");
    assert_eq!(fsk.points, saved_fsk.points);
    assert_eq!(fsk.curves, saved_fsk.curves);
}

#[test]
fn circular_face_repartition_keeps_saved_profile_curve_ids() {
    let c = Vec2::ZERO;
    let points = [Vec2::new(2., 0.), Vec2::new(0., 2.), Vec2::new(-2., 0.), Vec2::new(0., -2.)];
    let held: Vec<_> = (0..4).map(|i| LinkGeom::Arc { c, a: points[i], b: points[(i + 1) % 4] }).collect();
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &held).unwrap();
    let ids: Vec<_> = sk.link_curves(&link).iter().map(|&i| sk.curves[i].id.clone()).collect();
    // An arbitrary new seam, neither a saved vertex nor a half-turn split.
    let seam = Vec2::new(1.2, 1.6);
    let fresh = [LinkGeom::Arc { c, a: points[2], b: seam }, LinkGeom::Arc { c, a: seam, b: points[2] }];
    sk.update_link(&link, &fresh).unwrap();
    assert_eq!(sk.link_curves(&link).iter().map(|&i| sk.curves[i].id.clone()).collect::<Vec<_>>(), ids);
    for (index, expected) in sk.link_curves(&link).into_iter().zip(&held) {
        assert_eq!(sk.curve_link_geom(index).as_ref(), Some(expected));
    }
    let profiles = crate::find_profiles(&sk);
    assert_eq!(profiles.len(), 1);
    assert!((profiles[0].region.area() - 4. * std::f64::consts::PI).abs() < 1e-10);
    // Partial circles, duplicate coverage and a changed radius are not this recovery.
    assert!(sk.saved_circle_partition(&link, &fresh[..1]).is_none());
    assert!(sk.saved_circle_partition(&link, &[fresh[0].clone(), fresh[0].clone()]).is_none());
    let shifted: Vec<_> = fresh
        .iter()
        .map(|g| match *g {
            LinkGeom::Arc { c, a, b } => LinkGeom::Arc { c, a: a * 2., b: b * 2. },
            _ => panic!("arc fixture"),
        })
        .collect();
    assert!(sk.saved_circle_partition(&link, &shifted).is_none());
}

/// A tilted cylinder's Intersect saved as twenty chord lines, then drawn as its one exact
/// ellipse: the lines go, so a constraint held on one of them goes with them and is reported
/// (the sketch's warning names it), and the link holds only the ellipse.
#[test]
fn intersect_saved_as_chords_redrawn_as_one_ellipse_reports_the_constraint_on_a_chord() {
    let (c, a, b) = (Vec2::new(10.0, 0.0), 50f64.sqrt(), 5.0);
    let at = |k: usize| {
        let t = k as f64 * std::f64::consts::TAU / 20.0;
        Vec2::new(c.x + a * t.det_cos(), c.y + b * t.det_sin())
    };
    let chords: Vec<LinkGeom> = (0..20).map(|k| LinkGeom::Line(at(k), at(k + 1))).collect();
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Intersect, face(), &chords).unwrap();
    assert_eq!(sk.link_curves(&link).len(), 20);
    let first = sk.link_curves(&link).into_iter().find(|ci| sk.curve_link_geom(*ci) == Some(chords[0].clone())).unwrap();
    let mid = Vec2::new((at(0).x + at(1).x) / 2.0, (at(0).y + at(1).y) / 2.0);
    let on_chord = sk.add_point(mid, None).unwrap();
    let held = sk.add_constraint(ConstraintKind::PointOnCurve { p: on_chord, c: first }, None).unwrap();

    let CurveKind::Line { a: p, b: q } = sk.curves[first].kind else { panic!("saved chord") };
    // The dimension measures the chord between two analytically defined ellipse points,
    // rather than taking a measurement reported by a particular tessellator.
    let length = at(0).dist(at(1));
    let dimension = sk.add_constraint(ConstraintKind::Distance { p, q, value: length }, None).unwrap();
    let saved = serde_json::to_string(&sk).unwrap();
    let mut sk: Sketch = serde_json::from_str(&saved).unwrap();
    assert!(sk.constraints.iter().any(|k| k.id == dimension));

    let ellipse = [LinkGeom::Ellipse { c, major: Vec2::new(c.x + a, c.y), minor: b }];
    let update = sk.update_link_detail(&link, &ellipse).unwrap();
    assert!(update.rebuilt);
    assert_eq!(update.dropped.len(), 2, "both chord constraints are reported: {:?}", update.dropped);
    assert!(update.dropped.contains(&held));
    assert!(update.dropped.contains(&dimension));
    assert!(!sk.constraints.iter().any(|k| k.id == held));
    assert!(!sk.constraints.iter().any(|k| k.id == dimension));
    let curves = sk.link_curves(&link);
    assert_eq!(curves.len(), 1);
    assert!(matches!(sk.curves[curves[0]].kind, CurveKind::Ellipse { .. }));
    assert!(!sk.link(&link).unwrap().lost);
}

/// A 40 × 30 rectangle's edges, anticlockwise from the one on y = 0; those `turned` marks run
/// the other way, as an old design can hold them.
fn plate_edges(turned: [bool; 4]) -> Vec<LinkGeom> {
    let p = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 30.0), Vec2::new(0.0, 30.0)];
    [(p[0], p[1]), (p[1], p[2]), (p[2], p[3]), (p[3], p[0])]
        .into_iter()
        .zip(turned)
        .map(|((a, b), turn)| if turn { LinkGeom::Line(b, a) } else { LinkGeom::Line(a, b) })
        .collect()
}

/// `geom` and a hole's circle, which the next reading of the face no longer has.
fn with_hole(mut geom: Vec<LinkGeom>) -> Vec<LinkGeom> {
    geom.push(LinkGeom::Circle(Vec2::new(20.0, 15.0), 4.0));
    geom
}

/// Line `id` has its ends at `want`, whichever way it runs.
fn assert_line_at(sk: &Sketch, id: &str, want: [Vec2; 2]) {
    let CurveKind::Line { a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is not a line") };
    let (a, b) = (sk.points[a].pos, sk.points[b].pos);
    let at = |p: Vec2, q: Vec2| p.dist(want[0]) < 1e-6 && q.dist(want[1]) < 1e-6;
    assert!(at(a, b) || at(b, a), "{id} runs from {a:?} to {b:?}, not between {want:?}");
}

/// An offset of the link's first line, 2 mm towards -y: its source and output ids.
fn offset_below(sk: &mut Sketch, link: &str, forward: bool) -> (String, String) {
    let source = sk.curves[sk.link_curves(link)[0]].id.clone();
    let out = sk.add_line(Vec2::new(0.0, -1.0), Vec2::new(1.0, -1.0), None, None, None).unwrap();
    let output = sk.curves[out].id.clone();
    sk.offsets.push(crate::offset::OffsetChain {
        sources: vec![(source.clone(), forward)],
        outputs: vec![output.clone()],
        distance: -2.0,
        closed: false,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    sk.refresh_offsets().unwrap();
    (source, output)
}

/// The outward 2 mm offset of the plate's edges on y = 0 and x = 40, an open chain of two:
/// its sources and output ids. `turned` is how those two edges are saved.
fn offset_corner(sk: &mut Sketch, link: &str, turned: [bool; 2]) -> (Vec<(String, bool)>, Vec<String>) {
    let sources: Vec<(String, bool)> = sk.link_curves(link).into_iter().zip(turned).map(|(c, turn)| (sk.curves[c].id.clone(), !turn)).collect();
    let outputs: Vec<String> = [-10.0, -12.0]
        .into_iter()
        .map(|y| {
            let out = sk.add_line(Vec2::new(0.0, y), Vec2::new(1.0, y), None, None, None).unwrap();
            sk.curves[out].id.clone()
        })
        .collect();
    sk.offsets.push(crate::offset::OffsetChain {
        sources: sources.clone(),
        outputs: outputs.clone(),
        distance: -2.0,
        closed: false,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    sk.refresh_offsets().unwrap();
    (sources, outputs)
}

/// #36301: lines without edge names, matched by their place and read the other way round, keep
/// the offset of a chain on the side it was drawn, through this rebuild and the next one. With
/// both saved the other way the chain otherwise comes out as two 2 mm stubs, with no error.
#[test]
fn unnamed_lines_read_the_other_way_keep_a_chains_offset_on_its_side() {
    let corner = [Vec2::new(0.0, -2.0), Vec2::new(42.0, -2.0), Vec2::new(42.0, 30.0)];
    for (turned, held) in [([true, false], false), ([true, false], true), ([true, true], false), ([true, true], true)] {
        let old = with_hole(plate_edges([turned[0], turned[1], false, false]));
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &old).unwrap();
        let (sources, outputs) = offset_corner(&mut sk, &link, turned);
        if held {
            let (a, b) = (sk.curve_index(&sources[0].0).unwrap(), sk.curve_index(&outputs[0]).unwrap());
            sk.add_constraint(ConstraintKind::Parallel { a, b }, None).unwrap();
        }
        let check = |sk: &Sketch| {
            assert_line_at(sk, &outputs[0], [corner[0], corner[1]]);
            assert_line_at(sk, &outputs[1], [corner[1], corner[2]]);
        };
        check(&sk);

        for fresh in [plate_edges([false; 4]), with_hole(plate_edges([false; 4]))] {
            assert!(sk.update_link(&link, &fresh).unwrap(), "{turned:?}, held {held}: the hole comes or goes");
            sk.refresh_offsets().unwrap();
            assert!(sk.offsets[0].sources.iter().all(|s| s.1), "{turned:?}, held {held}");
            check(&sk);
        }
    }
}

#[test]
fn a_piece_of_an_unnamed_line_read_the_other_way_keeps_a_chains_offset_on_its_side() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &plate_edges([true, false, false, false])).unwrap();
    let (_, outputs) = offset_corner(&mut sk, &link, [true, false]);
    // The corner at (0, 0) is chamfered away: what is left of the edge starts at x = 8.
    let p = [Vec2::new(8.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 30.0), Vec2::new(0.0, 30.0), Vec2::new(0.0, 8.0)];
    let fresh: Vec<LinkGeom> = (0..5).map(|i| LinkGeom::Line(p[i], p[(i + 1) % 5])).collect();
    assert!(sk.update_link(&link, &fresh).unwrap());
    sk.refresh_offsets().unwrap();
    assert!(sk.offsets[0].sources.iter().all(|s| s.1));
    assert_line_at(&sk, &outputs[0], [Vec2::new(8.0, -2.0), Vec2::new(42.0, -2.0)]);
    assert_line_at(&sk, &outputs[1], [Vec2::new(42.0, -2.0), Vec2::new(42.0, 30.0)]);
}

#[test]
fn a_closed_offset_follows_unnamed_lines_read_the_other_way() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &with_hole(plate_edges([true, false, false, false]))).unwrap();
    let sources: Vec<(String, bool)> =
        sk.link_curves(&link)[..4].iter().zip([false, true, true, true]).map(|(c, f)| (sk.curves[*c].id.clone(), f)).collect();
    let outputs: Vec<String> = (0..4)
        .map(|i| {
            let y = -10.0 - f64::from(i);
            let out = sk.add_line(Vec2::new(0.0, y), Vec2::new(1.0, y), None, None, None).unwrap();
            sk.curves[out].id.clone()
        })
        .collect();
    sk.offsets.push(crate::offset::OffsetChain {
        sources,
        outputs: outputs.clone(),
        distance: -2.0,
        closed: true,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    let p = [Vec2::new(-2.0, -2.0), Vec2::new(42.0, -2.0), Vec2::new(42.0, 32.0), Vec2::new(-2.0, 32.0)];
    let check = |sk: &Sketch| {
        for (i, id) in outputs.iter().enumerate() {
            assert_line_at(sk, id, [p[i], p[(i + 1) % 4]]);
        }
    };
    sk.refresh_offsets().unwrap();
    check(&sk);

    assert!(sk.update_link(&link, &plate_edges([false; 4])).unwrap());
    sk.refresh_offsets().unwrap();
    assert!(sk.offsets[0].sources.iter().all(|s| s.1));
    check(&sk);
}

/// The inward offset of a plate with 5 mm rounds, with and without the record of its corners,
/// all four of its lines saved the other way round.
#[test]
fn a_rounded_offset_follows_unnamed_lines_read_the_other_way() {
    let v = Vec2::new;
    // Anticlockwise from the edge on y = 0: each line, then the round after it.
    let lines = [(v(5.0, 0.0), v(35.0, 0.0)), (v(40.0, 5.0), v(40.0, 25.0)), (v(35.0, 30.0), v(5.0, 30.0)), (v(0.0, 25.0), v(0.0, 5.0))];
    let centres = [v(35.0, 5.0), v(35.0, 25.0), v(5.0, 25.0), v(5.0, 5.0)];
    let geom = |turned: bool| -> Vec<LinkGeom> {
        (0..4)
            .flat_map(|i| {
                let (a, b) = lines[i];
                let line = if turned { LinkGeom::Line(b, a) } else { LinkGeom::Line(a, b) };
                [line, LinkGeom::Arc { c: centres[i], a: b, b: lines[(i + 1) % 4].0 }]
            })
            .collect()
    };
    let inset = [(v(5.0, 2.0), v(35.0, 2.0)), (v(38.0, 5.0), v(38.0, 25.0)), (v(35.0, 28.0), v(5.0, 28.0)), (v(2.0, 25.0), v(2.0, 5.0))];
    for recorded in [true, false] {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &with_hole(geom(true))).unwrap();
        let sources: Vec<(String, bool)> =
            sk.link_curves(&link)[..8].iter().enumerate().map(|(i, c)| (sk.curves[*c].id.clone(), i % 2 == 1)).collect();
        let outputs = sk.add_convex_offset(sources, 2.0).unwrap().curves;
        if !recorded {
            sk.offsets[0].topology = None;
        }

        assert!(sk.update_link(&link, &geom(false)).unwrap());
        sk.refresh_offsets().unwrap();
        assert!(sk.offsets[0].sources.iter().all(|s| s.1), "recorded {recorded}");
        for (i, id) in outputs.iter().step_by(2).enumerate() {
            assert_line_at(&sk, id, [inset[i].0, inset[i].1]);
        }
        for (i, id) in outputs.iter().skip(1).step_by(2).enumerate() {
            let CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("an arc") };
            assert!(sk.points[c].pos.dist(centres[i]) < 1e-9);
            assert!(sk.points[a].pos.dist(inset[i].1) < 1e-9 && sk.points[b].pos.dist(inset[(i + 1) % 4].0) < 1e-9);
        }
    }
}

#[test]
fn a_trimmed_chain_offset_follows_an_unnamed_line_read_the_other_way() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &with_hole(plate_edges([true, false, false, false]))).unwrap();
    let curves = sk.link_curves(&link);
    let order = [(curves[0], false), (curves[1], true)];
    let made = sk.offset_freeform_chain(&order, -2.0).unwrap();
    sk.record_freeform_chain_offset(&order, &made, -2.0).unwrap();
    let outputs = sk.freeform_chain_offsets[0].outputs.clone();
    // The two copies; a round about the corner joins them.
    let v = Vec2::new;
    let copies = [(v(0.0, -2.0), v(40.0, -2.0)), (v(42.0, 0.0), v(42.0, 30.0))];
    let check = |sk: &Sketch| {
        let lines: Vec<(Vec2, Vec2)> = outputs
            .iter()
            .filter_map(|id| match sk.curve_link_geom(sk.curve_index(id).unwrap()) {
                Some(LinkGeom::Line(a, b)) => Some((a, b)),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        for (p, q) in copies {
            let there = |&(a, b): &(Vec2, Vec2)| (a.dist(p) < 1e-6 && b.dist(q) < 1e-6) || (a.dist(q) < 1e-6 && b.dist(p) < 1e-6);
            assert!(lines.iter().any(there), "no copy from {p:?} to {q:?}: {lines:?}");
        }
    };
    check(&sk);

    assert!(sk.update_link(&link, &plate_edges([false; 4])).unwrap());
    sk.refresh_offsets().unwrap();
    assert!(sk.freeform_chain_offsets[0].sources.iter().all(|s| s.1));
    check(&sk);
}

/// An offset of one line saved the other way opens on the other side, and some were put back by
/// negating the distance, which keeps the saved line and direction. Turning the direction now
/// would move those, so a lone source matched by its place keeps it.
#[test]
fn a_lone_offset_put_back_by_its_distance_rebuilds_unchanged() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &with_hole(plate_edges([true, false, false, false]))).unwrap();
    let (source, output) = offset_below(&mut sk, &link, false);
    // As saved after the correction: on the other side of the saved line, right once it is read.
    sk.offsets[0].distance = 2.0;
    sk.refresh_offsets().unwrap();
    assert_line_at(&sk, &output, [Vec2::new(0.0, 2.0), Vec2::new(40.0, 2.0)]);

    for fresh in [plate_edges([false; 4]), with_hole(plate_edges([false; 4]))] {
        assert!(sk.update_link(&link, &fresh).unwrap());
        sk.refresh_offsets().unwrap();
        assert_eq!(sk.offsets[0].sources, vec![(source.clone(), false)]);
        assert_line_at(&sk, &output, [Vec2::new(0.0, -2.0), Vec2::new(40.0, -2.0)]);
    }
}

/// Guards for the side of a lone offset: a line read the same way keeps it. So does a line matched
/// by its edge's name and read the other way: it goes on running the way it did (#38476), so the
/// offset's direction must not turn as well.
#[test]
fn a_lone_offset_of_a_named_line_read_the_other_way_keeps_its_direction_and_side() {
    let names = |n: usize| -> Vec<String> { (0..n).map(|i| format!("edge-{i}")).collect() };
    let below = [Vec2::new(0.0, -2.0), Vec2::new(40.0, -2.0)];
    for (named, turned) in [(false, false), (true, false), (true, true)] {
        let old = with_hole(plate_edges([turned, false, false, false]));
        let fresh = plate_edges([false; 4]);
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &old).unwrap();
        if named {
            sk.set_link_curve_edges(&link, &old, &names(5));
        }
        let (source, output) = offset_below(&mut sk, &link, !turned);
        let rebuilt =
            if named { sk.update_link_named_detail(&link, &fresh, &names(4)).unwrap().rebuilt } else { sk.update_link(&link, &fresh).unwrap() };
        assert!(rebuilt);
        sk.refresh_offsets().unwrap();
        assert_eq!(sk.offsets[0].sources, vec![(source, !turned)], "named {named}, turned {turned}");
        assert_line_at(&sk, &output, below);
    }
}

/// #36558: a dimension from a corner of a projected face to the centre of a hole in it goes from the
/// outline when that is read without the hole. Kept, it reads what it last did, also when the face is
/// resized meanwhile. Once the hole is in the outline again, moved too, it is back on the projection by
/// the names of the edges it was on, and nothing of what was kept is left.
#[test]
fn a_kept_dimension_reads_its_last_geometry_until_its_edges_are_projected_again() {
    let names = |n: usize| -> Vec<String> { ["south", "east", "north", "west", "hole"].iter().take(n).map(|name| name.to_string()).collect() };
    let drilled = |size: f64, x: f64, y: f64| -> Vec<LinkGeom> { square(size).into_iter().chain([LinkGeom::Circle(Vec2::new(x, y), 3.0)]).collect() };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &drilled(10.0, 2.0, 4.0)).unwrap();
    sk.update_link_named(&link, &drilled(10.0, 2.0, 4.0), &names(5)).unwrap();
    let at = |x: f64, y: f64| sk.points.iter().position(|p| p.link.is_some() && p.pos.dist(Vec2::new(x, y)) < 1e-9).unwrap();
    let (p, q) = (at(10.0, 10.0), at(2.0, 4.0));
    let id = sk.add_constraint(ConstraintKind::Distance { p, q, value: 10.0 }, None).unwrap();
    sk.constraints[0].driven = true;
    // What the dimension measures, and the link of both its points.
    let reading = |sk: &Sketch| {
        let kind = &sk.constraints.iter().find(|c| c.id == id)?.kind;
        let links: Vec<_> = kind.indices().0.into_iter().map(|p| sk.points[p].link.clone().unwrap()).collect();
        assert_eq!(links[0], links[1]);
        Some((crate::measure_dimension(sk, kind).unwrap(), links[0].clone()))
    };
    let reads = |sk: &Sketch, length: f64, on: &str| reading(sk).is_some_and(|(v, link)| (v - length).abs() < 1e-9 && link == on);
    // From (10, 10) to (2, 4): 8 across and 6 up.
    assert!(reads(&sk, 10.0, &link), "{:?}", reading(&sk));

    for size in [10.0, 12.0] {
        let saved = sk.clone();
        sk.update_link_named(&link, &square(size), &names(4)).unwrap();
        sk.find_kept_dimensions(|_, _| None);
        assert!(reading(&sk).is_none(), "{size}: there is no hole to find it on");
        sk.keep_dimensions(&saved);
        assert!(reads(&sk, 10.0, &format!("{link}.kept")), "{size}: {:?}", reading(&sk));
        let kept: Vec<_> = sk.links.iter().map(|l| (l.kept_from(), l.frozen, l.hidden)).collect();
        assert_eq!(kept, [(None, false, false), (Some(link.as_str()), true, true)], "{size}");
    }

    // From (12, 12) to (0, -4): 12 across and 16 up.
    sk.update_link_named(&link, &drilled(12.0, 0.0, -4.0), &names(5)).unwrap();
    sk.find_kept_dimensions(|_, _| None);
    assert!(reads(&sk, 20.0, &link), "{:?}", reading(&sk));
    // The origin, four corners and the centre.
    assert_eq!((sk.links.len(), sk.curves.len(), sk.points.len()), (1, 5, 6));
}

/// #36558: a kept dimension goes back to the end of its edge it was on, or stays lost. It runs 15 from
/// the top of an upright edge 30 long down to the centre of a hole halfway up. When the hole is back
/// at 15 and the edge moved up by 100, its top is at 130: 115, and its foot would give 85. An edge
/// that went itself can come back read from its other end: only where it lies just as it did is that
/// not a part turned half way round.
#[test]
fn a_kept_dimension_never_goes_to_the_other_end_of_its_edge() {
    let line = |[x, y]: [f64; 2], [to_x, to_y]: [f64; 2]| LinkGeom::Line(Vec2::new(x, y), Vec2::new(to_x, to_y));
    let post = line([0.0, 0.0], [0.0, 30.0]);
    let hole = LinkGeom::Circle(Vec2::new(0.0, 15.0), 3.0);
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(|name| name.to_string()).collect() };
    let read = |sk: &mut Sketch, link: &str, geom: &[LinkGeom], edges: &[&str]| {
        sk.update_link_named(link, geom, &names(edges)).unwrap();
    };
    let length = |sk: &Sketch| sk.constraints.first().map(|c| crate::measure_dimension(sk, &c.kind).unwrap());
    let reads = |sk: &Sketch, wanted: Option<f64>| match (length(sk), wanted) {
        (Some(length), Some(wanted)) => (length - wanted).abs() < 1e-9,
        (length, wanted) => length == wanted,
    };
    let dimensioned = |sk: &mut Sketch| {
        let at = |y: f64| sk.points.iter().position(|p| p.link.is_some() && p.pos.dist(Vec2::new(0.0, y)) < 1e-9).unwrap();
        let (p, q) = (at(30.0), at(15.0));
        sk.add_constraint(ConstraintKind::Distance { p, q, value: 15.0 }, None).unwrap();
        sk.constraints[0].driven = true;
    };
    // The plane read again: what the dimension measures is looked for, and kept while it isn't there.
    let found = |sk: &mut Sketch, saved: &Sketch, wanted: Option<f64>, row: &str| {
        sk.find_kept_dimensions(|_, _| None);
        assert!(reads(sk, wanted), "{row}: {:?}", length(sk));
        sk.keep_dimensions(saved);
        assert!(reads(sk, wanted.or(Some(15.0))), "{row}: {:?}", length(sk));
    };

    // The hole goes from its plate and comes back, while the edge of another part stays.
    let plate: Vec<LinkGeom> = square(20.0).into_iter().chain([hole.clone()]).collect();
    let sides = ["south", "east", "north", "west", "hole"];
    for (from, to, wanted) in [
        ([0.0, 100.0], [0.0, 130.0], Some(115.0)),
        // Longer from its foot up: 70 less 15, where the foot is nearer to the old top.
        ([0.0, 0.0], [0.0, 70.0], Some(55.0)),
        // Lying down now, away from where it was: neither end says which it is.
        ([100.0, 0.0], [130.0, 0.0], None),
    ] {
        let row = format!("the hole went, the edge runs from {from:?} to {to:?}");
        let mut sk = Sketch::new();
        let edge = sk.add_link(LinkKind::Project, LinkSource::Edge { body: "Post".into(), at: Vec3::ZERO }, std::slice::from_ref(&post)).unwrap();
        read(&mut sk, &edge, std::slice::from_ref(&post), &["post"]);
        let outline = sk.add_link(LinkKind::Project, face(), &plate).unwrap();
        read(&mut sk, &outline, &plate, &sides);
        dimensioned(&mut sk);
        let saved = sk.clone();
        read(&mut sk, &outline, &plate[..4], &sides[..4]);
        found(&mut sk, &saved, None, &row);
        let saved = sk.clone();
        read(&mut sk, &edge, &[line(from, to)], &["post"]);
        read(&mut sk, &outline, &plate, &sides);
        found(&mut sk, &saved, wanted, &row);
    }

    // The edge goes itself, and comes back read from either end.
    for (from, to, wanted) in [
        ([0.0, 100.0], [0.0, 130.0], Some(115.0)),
        ([0.0, 30.0], [0.0, 0.0], Some(15.0)),
        ([0.0, 130.0], [0.0, 100.0], None),
        // Moved by its own length, one of its ends is where the other was.
        ([0.0, 60.0], [0.0, 30.0], None),
    ] {
        let row = format!("the edge went, and runs from {from:?} to {to:?}");
        let mut sk = Sketch::new();
        let both = [hole.clone(), post.clone()];
        let body = sk.add_link(LinkKind::Project, LinkSource::Body { body: "Post".into() }, &both).unwrap();
        read(&mut sk, &body, &both, &["hole", "post"]);
        dimensioned(&mut sk);
        let saved = sk.clone();
        read(&mut sk, &body, &both[..1], &["hole"]);
        found(&mut sk, &saved, None, &row);
        let saved = sk.clone();
        read(&mut sk, &body, &[hole.clone(), line(from, to)], &["hole", "post"]);
        found(&mut sk, &saved, wanted, &row);
    }
}

/// #36558: a kept diameter goes back to the edge of its name, wherever that is, and never to another
/// one that came to lie in its place. It is of a hole of radius 3 at x 0, which goes from its plate.
/// Then holes of the same size are read, each named or not. The one with the diameter's own name is
/// it, or the one the model says that name finds now: among pieces the one at x 0, since the name
/// tells no more. Only where one of the two names is missing does the place alone say.
#[test]
fn a_kept_dimension_goes_back_to_the_edge_of_its_name_and_not_to_one_in_its_place() {
    use crate::NameNow::{One, Pieces};
    let read = |sk: &mut Sketch, link: &str, holes: &[(&str, f64)], named: bool| {
        let plate: Vec<LinkGeom> = square(20.0).into_iter().chain(holes.iter().map(|(_, x)| LinkGeom::Circle(Vec2::new(*x, 15.0), 3.0))).collect();
        let edges = ["south", "east", "north", "west"].into_iter().chain(holes.iter().map(|(name, _)| *name));
        let names: Vec<String> = edges.filter(|_| named).map(str::to_owned).collect();
        sk.update_link_named(link, &plate, &names).unwrap();
    };
    // The link of the hole the diameter is on, and where that is.
    let on = |sk: &Sketch| {
        let ConstraintKind::Diameter { c, .. } = sk.constraints.first()?.kind else { panic!("{:?}", sk.constraints) };
        let CurveKind::Circle { c: center, .. } = sk.curves[c].kind else { panic!("{:?}", sk.curves[c]) };
        Some((sk.curves[c].link.clone().unwrap(), sk.points[center].pos.x))
    };
    let own = [("hole", 0.0)];
    let (a, b) = ("hole#[a]", "hole#[b]");
    for (saved_named, holes, named, finds, wanted) in [
        (true, &[("other", 0.0)][..], true, None, None),
        (true, &[("other", 0.0), ("hole", 10.0)][..], true, None, Some(10.0)),
        // Its edge has another name since.
        (true, &[("other", 0.0), (a, 10.0)][..], true, Some(One(a.into())), Some(10.0)),
        (true, &[(a, 0.0), (b, 10.0)][..], true, Some(Pieces(vec![a.into(), b.into()])), Some(0.0)),
        (true, &[(b, 10.0)][..], true, Some(Pieces(vec![b.into()])), None),
        // The hole has no exact name now, and the edges beside it have.
        (true, &[("", 0.0)][..], true, None, None),
        // A projection without names, and a dimension saved without one.
        (true, &own[..], false, None, Some(0.0)),
        (true, &[("hole", 10.0)][..], false, None, None),
        (false, &[("other", 0.0)][..], true, None, Some(0.0)),
        (false, &[("other", 10.0)][..], true, None, None),
    ] {
        let row = format!("saved with a name: {saved_named}; {holes:?}, named: {named}; {finds:?}");
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &square(20.0)).unwrap();
        let kept = (format!("{link}.kept"), 0.0);
        read(&mut sk, &link, &own, saved_named);
        let c = sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Circle { .. })).unwrap();
        sk.add_constraint(ConstraintKind::Diameter { c, value: 6.0 }, None).unwrap();
        sk.constraints[0].driven = true;
        let saved = sk.clone();
        read(&mut sk, &link, &[], saved_named);
        sk.keep_dimensions(&saved);
        assert_eq!(on(&sk), Some(kept.clone()), "{row}");

        let saved = sk.clone();
        read(&mut sk, &link, holes, named);
        sk.find_kept_dimensions(|from, name| {
            assert_eq!((from.id.as_str(), name), (link.as_str(), "hole"), "{row}");
            finds.clone()
        });
        assert_eq!(on(&sk), wanted.map(|x| (link.clone(), x)), "{row}");
        sk.keep_dimensions(&saved);
        assert_eq!(on(&sk), Some(wanted.map_or(kept, |x| (link.clone(), x))), "{row}");
    }
}

/// #36558: a slot cut into a hole leaves an arc of its rim, and without the slot that is a whole circle
/// again. What measures the whole circle, as a diameter does, reads on either: 10 on a hole of radius 5,
/// and 20 once it has radius 10. The arc's length and a distance to one of its ends need an arc with
/// ends, so they stay kept. The slot is 6 wide, from the centre up: at radius 5 it meets the rim 3 to
/// either side and 4 up. One right across leaves two arcs, and only on the same circle is either the rim.
/// Each time the hole is gone in between, or changes at once.
#[test]
fn a_kept_diameter_goes_from_a_circle_to_an_arc_and_back_and_what_needs_the_arcs_ends_stays() {
    use crate::NameNow::Pieces;
    let side = LinkGeom::Line(Vec2::new(-20.0, 0.0), Vec2::new(-20.0, 30.0));
    let whole = |x: f64, size: f64| LinkGeom::Circle(Vec2::new(x, 0.0), 5.0 * size);
    // The arc about (x, 0) that runs counter-clockwise between two points given from there.
    let arc = |x: f64, size: f64, from: [f64; 2], to: [f64; 2]| {
        let at = |[dx, dy]: [f64; 2]| Vec2::new(x + dx * size, dy * size);
        LinkGeom::Arc { c: at([0.0, 0.0]), a: at(from), b: at(to) }
    };
    let slotted = |x: f64, size: f64| arc(x, size, [-3.0, 4.0], [3.0, 4.0]);
    let halves = |x: f64| vec![("rim#a", arc(x, 1.0, [3.0, -4.0], [3.0, 4.0])), ("rim#b", arc(x, 1.0, [-3.0, 4.0], [-3.0, -4.0]))];
    let read = |sk: &mut Sketch, link: &str, rim: &[(&str, LinkGeom)]| {
        let geom: Vec<LinkGeom> = std::iter::once(side.clone()).chain(rim.iter().map(|(_, geom)| geom.clone())).collect();
        let names: Vec<String> = std::iter::once("side").chain(rim.iter().map(|(name, _)| *name)).map(str::to_owned).collect();
        sk.update_link_named(link, &geom, &names).unwrap();
    };
    let measuring = |sk: &Sketch, what: &str| {
        let c = sk.curves.iter().position(|c| matches!(c.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. })).unwrap();
        let at = |x: f64, y: f64| sk.points.iter().position(|p| p.link.is_some() && p.pos.dist(Vec2::new(x, y)) < 1e-9).unwrap();
        match what {
            "diameter" => ConstraintKind::Diameter { c, value: 10.0 },
            "radius" => ConstraintKind::Radius { c, value: 5.0 },
            "centre" => ConstraintKind::Distance { p: at(10.0, 0.0), q: at(-20.0, 0.0), value: 30.0 },
            "end" => ConstraintKind::DistanceX { p: at(13.0, 4.0), q: at(-20.0, 0.0), value: 33.0 },
            "length" => ConstraintKind::ArcLength { c, value: 25.0 },
            _ => panic!("{what}"),
        }
    };
    // What the dimension measures, and whether that is kept beside the projection.
    let reading = |sk: &Sketch| {
        let kind = &sk.constraints.first()?.kind;
        let (points, curves) = kind.indices();
        let mut links = points.iter().map(|p| &sk.points[*p].link).chain(curves.iter().map(|c| &sk.curves[*c].link));
        let kept = links.any(|link| link.as_deref().unwrap().ends_with(".kept"));
        Some((crate::measure_dimension(sk, kind).unwrap(), kept))
    };
    let reads = |sk: &Sketch, wanted: Option<(f64, bool)>| match (reading(sk), wanted) {
        (Some((value, kept)), Some((wanted, there))) => (value - wanted).abs() < 1e-9 && kept == there,
        (read, wanted) => read == wanted,
    };
    let one = |geom: LinkGeom| vec![("rim", geom)];
    let rows = [
        ("diameter", whole(10.0, 1.0), one(slotted(10.0, 1.0)), Some(10.0)),
        ("diameter", whole(10.0, 1.0), one(slotted(40.0, 2.0)), Some(20.0)),
        ("diameter", slotted(10.0, 1.0), one(whole(10.0, 1.0)), Some(10.0)),
        ("diameter", slotted(10.0, 1.0), one(whole(40.0, 2.0)), Some(20.0)),
        ("radius", whole(10.0, 1.0), one(slotted(40.0, 2.0)), Some(10.0)),
        // From x -20 to the centre, now at x 40.
        ("centre", whole(10.0, 1.0), one(slotted(40.0, 2.0)), Some(60.0)),
        ("centre", slotted(10.0, 1.0), one(whole(40.0, 2.0)), Some(60.0)),
        ("diameter", whole(10.0, 1.0), halves(10.0), Some(10.0)),
        ("diameter", whole(10.0, 1.0), halves(40.0), None),
        ("length", slotted(10.0, 1.0), one(whole(10.0, 1.0)), None),
        ("end", slotted(10.0, 1.0), one(whole(10.0, 1.0)), None),
    ];
    for (what, from, to, wanted) in &rows {
        for gone in [true, false] {
            let row = format!("{what} from {from:?} to {to:?}, gone in between: {gone}");
            let mut sk = Sketch::new();
            let geom = [side.clone(), from.clone()];
            let link = sk.add_link(LinkKind::Project, LinkSource::Body { body: "Plate".into() }, &geom).unwrap();
            read(&mut sk, &link, &one(from.clone()));
            let kind = measuring(&sk, what);
            sk.add_constraint(kind, None).unwrap();
            sk.constraints[0].driven = true;
            let (was, _) = reading(&sk).unwrap();
            if gone {
                let saved = sk.clone();
                read(&mut sk, &link, &[]);
                sk.keep_dimensions(&saved);
                assert!(reads(&sk, Some((was, true))), "{row}: {:?}", reading(&sk));
            }
            let saved = sk.clone();
            read(&mut sk, &link, to);
            sk.keep_dimensions(&saved);
            // The model says of a name the projection doesn't have what has its edge now.
            sk.find_kept_dimensions(|_, name| (name == "rim").then(|| Pieces(vec!["rim#a".into(), "rim#b".into()])));
            assert!(reads(&sk, wanted.map(|value| (value, false))), "{row}: {:?}", reading(&sk));
            sk.keep_dimensions(&saved);
            assert!(reads(&sk, Some(wanted.map_or((was, true), |value| (value, false)))), "{row}: {:?}", reading(&sk));
        }
    }
}

/// #36558: a kept point on no curve is a projected vertex wherever that is now. The one point a face
/// has left may be another of its points: it is the kept one only in its place. From the centre of a
/// hole at (0, 15) to a point at (30, 15) are 30, and 40 once that is at (40, 15).
#[test]
fn a_kept_lone_point_goes_to_another_place_only_with_its_vertex() {
    let vertex = || LinkSource::Vertex { body: "Post".into(), at: Vec3::ZERO };
    let plate: Vec<LinkGeom> = square(20.0).into_iter().chain([LinkGeom::Circle(Vec2::new(0.0, 15.0), 3.0)]).collect();
    let names: Vec<String> = ["south", "east", "north", "west", "hole"].map(str::to_owned).into();
    for (source, x, wanted) in [(vertex(), 30.0, Some(30.0)), (vertex(), 40.0, Some(40.0)), (face(), 30.0, Some(30.0)), (face(), 40.0, None)] {
        let row = format!("{source:?} at {x}");
        let mut sk = Sketch::new();
        let point = sk.add_link(LinkKind::Project, source, &[LinkGeom::Point(Vec2::new(30.0, 15.0))]).unwrap();
        let outline = sk.add_link(LinkKind::Project, face(), &plate).unwrap();
        sk.update_link_named(&outline, &plate, &names).unwrap();
        let at = |x: f64| sk.points.iter().position(|p| p.pos.dist(Vec2::new(x, 15.0)) < 1e-9).unwrap();
        let (p, q) = (at(0.0), at(30.0));
        sk.add_constraint(ConstraintKind::Distance { p, q, value: 30.0 }, None).unwrap();
        sk.constraints[0].driven = true;
        let saved = sk.clone();
        sk.update_link_named(&outline, &plate[..4], &names[..4]).unwrap();
        sk.keep_dimensions(&saved);
        assert_eq!(sk.links.iter().filter(|l| l.kept_from().is_some()).count(), 2, "{row}");

        sk.update_link(&point, &[LinkGeom::Point(Vec2::new(x, 15.0))]).unwrap();
        sk.update_link_named(&outline, &plate, &names).unwrap();
        sk.find_kept_dimensions(|_, _| None);
        let length = sk.constraints.first().map(|c| crate::measure_dimension(&sk, &c.kind).unwrap());
        assert_eq!(length.map(|length| (length * 1e9).round() / 1e9), wanted, "{row}");
    }
}

/// #37119: a ring (radii 5 and 3) with one slot. Its two edges were saved in three pieces each, cut
/// where the circles' halves met, and are read as one arc each now, in another order.
#[test]
fn a_saved_slotted_ring_keeps_all_six_arc_ids_when_both_edges_are_read_whole() {
    let c = Vec2::new(0.0, 0.0);
    let at = |r: f64, y: f64| Vec2::new((r * r - y * y).sqrt(), y);
    let arc = |a: Vec2, b: Vec2| LinkGeom::Arc { c, a, b };
    let [(outer_from, outer_to), (inner_from, inner_to)] = [5.0, 3.0].map(|r| (at(r, 1.0), at(r, -1.0)));
    let halves = |r: f64| [Vec2::new(0.0, r), Vec2::new(0.0, -r)];
    let pieces = |a: Vec2, b: Vec2, r: f64| {
        let [top, bottom] = halves(r);
        [arc(a, top), arc(top, bottom), arc(bottom, b)]
    };
    let sides = [LinkGeom::Line(inner_from, outer_from), LinkGeom::Line(outer_to, inner_to)];
    let saved = [&pieces(outer_from, outer_to, 5.0)[..], &sides, &pieces(inner_from, inner_to, 3.0)].concat();
    let mut sketch = Sketch::new();
    let link = sketch.add_link(LinkKind::Project, face(), &saved).unwrap();
    let ids = |sketch: &Sketch| sketch.link_curves(&link).iter().map(|index| sketch.curves[*index].id.clone()).collect::<Vec<_>>();
    let before = ids(&sketch);
    let area = |r: f64| r * r * (std::f64::consts::PI - (1.0 / r).det_asin()) - (r * r - 1.0).sqrt();
    let mut one_edge_moved = sketch.clone();

    let fresh = [arc(inner_from, inner_to), sides[1].clone(), arc(outer_from, outer_to), sides[0].clone()];
    sketch.update_link(&link, &fresh).unwrap();
    assert_eq!(ids(&sketch), before);
    let profiles = crate::find_profiles(&sketch);
    assert_eq!(profiles.len(), 1);
    assert!((profiles[0].area - (area(5.0) - area(3.0))).abs() < 1e-9, "{}", profiles[0].area);

    // The saved pieces of an inner edge that is another size now are not kept.
    let (from, to) = (at(3.5, 1.0), at(3.5, -1.0));
    let moved = [arc(from, to), LinkGeom::Line(outer_to, to), arc(outer_from, outer_to), LinkGeom::Line(from, outer_from)];
    one_edge_moved.update_link(&link, &moved).unwrap();
    let profiles = crate::find_profiles(&one_edge_moved);
    assert_eq!(profiles.len(), 1);
    assert!((profiles[0].area - (area(5.0) - area(3.5))).abs() < 1e-9, "{}", profiles[0].area);
}

/// #38882: the slotted ring's outer edge saved in three pieces, beside a round hole saved as its two
/// halves. Read as one arc and one circle now, both keep all their pieces.
#[test]
fn a_saved_slotted_edge_keeps_its_arc_ids_beside_a_hole_saved_in_halves() {
    let c = Vec2::new(0.0, 0.0);
    let (hole, r) = (Vec2::new(-2.0, 0.0), 1.0);
    let (from, to) = (Vec2::new(24f64.sqrt(), 1.0), Vec2::new(24f64.sqrt(), -1.0));
    let (top, bottom) = (Vec2::new(0.0, 5.0), Vec2::new(0.0, -5.0));
    let (left, right) = (hole - Vec2::new(r, 0.0), hole + Vec2::new(r, 0.0));
    let arc = |c: Vec2, a: Vec2, b: Vec2| LinkGeom::Arc { c, a, b };
    let chord = LinkGeom::Line(to, from);
    let saved = [arc(c, from, top), arc(c, top, bottom), arc(c, bottom, to), chord.clone(), arc(hole, right, left), arc(hole, left, right)];
    let mut sketch = Sketch::new();
    let link = sketch.add_link(LinkKind::Project, face(), &saved).unwrap();
    let ids = |sketch: &Sketch| sketch.link_curves(&link).iter().map(|index| sketch.curves[*index].id.clone()).collect::<Vec<_>>();
    let before = ids(&sketch);
    assert_eq!(before.len(), 6);

    sketch.update_link(&link, &[LinkGeom::Circle(hole, r), chord, arc(c, from, to)]).unwrap();
    assert_eq!(ids(&sketch), before);
    // The disc less what the chord cuts off, with the hole and without.
    let whole = 25.0 * (std::f64::consts::PI - 0.2f64.det_asin()) + 24f64.sqrt();
    let mut areas: Vec<f64> = crate::find_profiles(&sketch).iter().map(|p| p.area).collect();
    areas.sort_by(f64::total_cmp);
    assert_eq!(areas.len(), 2, "{areas:?}");
    assert!((areas[0] - std::f64::consts::PI).abs() < 1e-9 && (areas[1] - (whole - std::f64::consts::PI)).abs() < 1e-9, "{areas:?}");
}

/// A fit point spline as a projection of another sketch's spline reads it.
fn fit(points: &[[f64; 2]]) -> LinkGeom {
    LinkGeom::Spline { pts: points.iter().map(|p| Vec2::new(p[0], p[1])).collect(), control: false, degree: 3, periodic: false, nurbs: None }
}

fn sketch_curve(curve: &str) -> LinkSource {
    LinkSource::SketchCurve { sketch: 1, curve: curve.into() }
}

/// The arch the tests below refine: from (-30, 0) over (0, 14) to (30, 0).
const ARCH: [[f64; 2]; 3] = [[-30.0, 0.0], [0.0, 14.0], [30.0, 0.0]];

/// The projection of [`ARCH`], with a line of the sketch's own from its end back to its start, a
/// point held on it and one held on the line x = 0 too. Returns the sketch, the link, the
/// spline's id, the line's and the second point's.
fn projected_arch() -> (Sketch, String, String, String, String) {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, sketch_curve("s1"), &[fit(&ARCH)]).unwrap();
    let spline = sk.link_curves(&link)[0];
    let (start, end) = sk.curves[spline].kind.ends().unwrap();
    let line = sk.add_line_pts(end, start, None).unwrap();
    let free = sk.add_point(Vec2::new(-30.0, 0.0), None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: free, c: spline }, None).unwrap();
    let (low, high) = (sk.add_point(Vec2::new(0.0, -50.0), None).unwrap(), sk.add_point(Vec2::new(0.0, 90.0), None).unwrap());
    (sk.points[low].fixed, sk.points[high].fixed) = (true, true);
    let rail = sk.add_line_pts(low, high, None).unwrap();
    let held = sk.add_point(Vec2::new(0.0, 14.0), None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: held, c: spline }, None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p: held, c: rail }, None).unwrap();
    assert!(solve(&mut sk).ok());
    let ids = [sk.curves[spline].id.clone(), sk.curves[line].id.clone(), sk.points[held].id.clone()];
    let [spline, line, held] = ids;
    (sk, link, spline, line, held)
}

/// The two ends of curve `id`, start first.
fn ends_of(sk: &Sketch, id: &str) -> [Vec2; 2] {
    let (a, b) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
    [sk.points[a].pos, sk.points[b].pos]
}

/// A projected spline is its source however many points the source has now: the curve keeps its
/// id, runs as the source runs, and what is held on it stays held. A line on its ends stays joined
/// to them: by place where an end is found where it was in the link, as in 0.74.0. The other end is
/// then the one that is left, and where neither is found the start is the start. The point held on
/// the spline and on x = 0 goes to the fit point there.
#[test]
fn a_projected_spline_keeps_its_curve_and_constraints_when_its_source_gains_or_loses_a_point() {
    // What the source is now, whether the ends of the line go by place to the other ends, and the held Y.
    let cases: [(&str, &[[f64; 2]], bool, f64); 9] = [
        ("a point more", &[[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [30.0, 0.0]], false, 14.0),
        ("a point more, all moved up 20", &[[-30.0, 20.0], [-15.0, 29.0], [0.0, 34.0], [30.0, 20.0]], false, 34.0),
        // Far from its old place in the link's box, which matching by place gives up on.
        ("a point more, one end moved", &[[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [80.0, 30.0]], false, 14.0),
        // Half a turn puts the start 20 mm from where the end was: neither end is found by place.
        ("a point more, turned half round", &[[30.0, 20.0], [15.0, 11.0], [0.0, 6.0], [-30.0, 20.0]], false, 6.0),
        // Each end is exactly where the other was: a line on it stays there.
        ("a point more, turned half round in place", &[[30.0, 0.0], [15.0, -9.0], [0.0, -14.0], [-30.0, 0.0]], true, -14.0),
        ("a point more, reversed", &[[30.0, 0.0], [0.0, 14.0], [-15.0, 9.0], [-30.0, 0.0]], true, 14.0),
        ("a point more, reversed, one end moved", &[[30.0, 0.0], [0.0, 14.0], [-15.0, 9.0], [-80.0, 30.0]], true, 14.0),
        ("two points more", &[[-30.0, 0.0], [-20.0, 7.0], [-10.0, 12.0], [0.0, 14.0], [30.0, 0.0]], false, 14.0),
        ("a point less", &[[-30.0, 0.0], [30.0, 0.0]], false, 0.0),
    ];
    for (what, fresh, crossed, at_rail) in cases {
        let (mut sk, link, spline, line, held) = projected_arch();
        let constraints: Vec<String> = sk.constraints.iter().map(|k| k.id.clone()).collect();
        let update = sk.update_link_detail(&link, &[fit(fresh)]).unwrap();
        assert_eq!(update.dropped, Vec::<String>::new(), "{what}");
        assert_eq!(sk.constraints.iter().map(|k| k.id.clone()).collect::<Vec<_>>(), constraints, "{what}");
        assert_eq!(sk.link_curves(&link).len(), 1, "{what}");
        let (first, last) = (fresh[0], fresh[fresh.len() - 1]);
        let (start, end) = (Vec2::new(first[0], first[1]), Vec2::new(last[0], last[1]));
        assert_eq!(ends_of(&sk, &spline), [start, end], "{what}");
        let joined = if crossed { [start, end] } else { [end, start] };
        assert_eq!(ends_of(&sk, &line), joined, "{what}: the line still joins the ends");
        assert!(solve(&mut sk).ok(), "{what}");
        let held = sk.points[sk.point_index(&held).unwrap()].pos;
        assert!(held.dist(Vec2::new(0.0, at_rail)) < 1e-6, "{what}: {held:?}");
        // The same reading again changes nothing.
        assert!(!sk.update_link_detail(&link, &[fit(fresh)]).unwrap().rebuilt, "{what}");
    }
}

/// With as many points as before, a line on the start of a reversed source goes to the start as it is
/// now, and with another number of points it stays where it was, both as in 0.74.0. A point at a
/// quarter of the length is at a quarter of the curve as it runs now, from the other side, each time.
#[test]
fn a_line_on_a_reversed_source_stays_when_the_number_of_points_changes() {
    let as_many: &[[f64; 2]] = &[[30.0, 0.0], [0.0, 14.0], [-30.0, 0.0]];
    let more: &[[f64; 2]] = &[[30.0, 0.0], [15.0, 9.0], [0.0, 14.0], [-15.0, 9.0], [-30.0, 0.0]];
    for (fresh, rebuilt) in [(as_many, false), (more, true)] {
        let (mut sk, link, spline, line, _) = projected_arch();
        let c = sk.curve_index(&spline).unwrap();
        let p = sk.add_point(Vec2::new(-15.0, 9.0), None).unwrap();
        sk.add_constraint(ConstraintKind::PointAlong { p, c, at: 0.25 }, None).unwrap();
        assert!(solve(&mut sk).ok());
        assert!(sk.points[p].pos.x < -10.0);
        let id = sk.points[p].id.clone();
        let update = sk.update_link_detail(&link, &[fit(fresh)]).unwrap();
        assert!(update.rebuilt == rebuilt && update.dropped.is_empty(), "{update:?}");
        let (left, right) = (Vec2::new(-30.0, 0.0), Vec2::new(30.0, 0.0));
        assert_eq!(ends_of(&sk, &spline), [right, left]);
        assert_eq!(ends_of(&sk, &line), if rebuilt { [right, left] } else { [left, right] });
        assert!(solve(&mut sk).ok());
        assert!(sk.points[sk.point_index(&id).unwrap()].pos.x > 10.0);
    }
}

/// The ends that nothing in the sketch holds go the same way, and keep their ids there: a point of
/// another sketch may name them.
#[test]
fn the_ends_of_a_projected_spline_keep_their_ids_where_they_were() {
    let cases: [(&str, &[[f64; 2]], [[f64; 2]; 2]); 4] = [
        ("a point more", &[[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [30.0, 0.0]], [[-30.0, 0.0], [30.0, 0.0]]),
        ("reversed", &[[30.0, 0.0], [0.0, 14.0], [-15.0, 9.0], [-30.0, 0.0]], [[-30.0, 0.0], [30.0, 0.0]]),
        ("reversed, one end moved", &[[30.0, 0.0], [0.0, 14.0], [-15.0, 9.0], [-80.0, 30.0]], [[-80.0, 30.0], [30.0, 0.0]]),
        ("both ends far off", &[[30.0, 20.0], [15.0, 11.0], [0.0, 6.0], [-30.0, 20.0]], [[30.0, 20.0], [-30.0, 20.0]]),
    ];
    for (what, fresh, places) in cases {
        // Nothing on either end, and a line on the end alone.
        for line in [false, true] {
            let mut sk = Sketch::new();
            let link = sk.add_link(LinkKind::Project, sketch_curve("s1"), &[fit(&ARCH)]).unwrap();
            let (start, end) = sk.curves[sk.link_curves(&link)[0]].kind.ends().unwrap();
            let ids = [start, end].map(|p| sk.points[p].id.clone());
            if line {
                let far = sk.add_point(Vec2::new(50.0, -40.0), None).unwrap();
                sk.add_line_pts(end, far, None).unwrap();
            }
            assert!(sk.update_link_detail(&link, &[fit(fresh)]).unwrap().rebuilt, "{what}");
            let now = ids.map(|id| sk.points[sk.point_index(&id).unwrap()].pos);
            assert_eq!(now, places.map(|[x, y]| Vec2::new(x, y)), "{what}, {line}");
        }
    }
}

/// An offset of a projected spline follows it through a refinement: its ends are the distance
/// from the fresh ends, as the offset of a curve's end lies along the normal there. (The offset is
/// one fitted spline within 0.002 mm.)
#[test]
fn an_offset_of_a_projected_spline_follows_a_refined_source() {
    let (mut sk, link, spline, ..) = projected_arch();
    let source = sk.curve_index(&spline).unwrap();
    let made = sk.offset_freeform_chain(&[(source, true)], 2.0).unwrap();
    sk.record_freeform_chain_offset(&[(source, true)], &made, 2.0).unwrap();
    let outputs = sk.freeform_chain_offsets[0].outputs.clone();
    let fresh = [[-30.0, 20.0], [-15.0, 29.0], [0.0, 34.0], [30.0, 20.0]];
    sk.update_link_detail(&link, &[fit(&fresh)]).unwrap();
    sk.refresh_offsets().unwrap();
    assert_eq!(sk.freeform_chain_offsets[0].outputs, outputs);
    let [start, end] = ends_of(&sk, &outputs[0]);
    for (end, of) in [(start, Vec2::new(-30.0, 20.0)), (end, Vec2::new(30.0, 20.0))] {
        assert!((end.dist(of) - 2.0).abs() < 0.0021, "{end:?} from {of:?}");
    }
}

/// Only a link that follows one curve of another sketch says by itself which curve it is. A projected
/// model edge with no name may be another edge now, and a spline picked in place of the old one
/// (Repair Link) is another one. Of other points it is a new curve there, and the constraints on the
/// old one are reported, as in 0.74.0.
#[test]
fn a_refined_spline_of_an_unnamed_model_edge_or_of_another_pick_is_a_new_curve() {
    let refined = [fit(&[[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [30.0, 0.0]])];
    for picked in [false, true] {
        let (mut sk, link, spline, ..) = projected_arch();
        let update = if picked {
            sk.links[0].source = sketch_curve("s2");
            sk.relink(&link, &refined, &[])
        } else {
            sk.links[0].source = LinkSource::Edge { body: "Body1".into(), at: Vec3::ZERO };
            sk.update_link_detail(&link, &refined)
        }
        .unwrap();
        assert_eq!(update.dropped.len(), 2, "the two points held on the spline: {picked} {update:?}");
        assert!(sk.curve_index(&spline).is_none(), "{picked}");
    }
}

/// A closed spline has its start and its end at one point, before and after. Opened, it is still
/// the same curve and holds what was on it.
#[test]
fn a_closed_projected_spline_keeps_its_curve_when_refined_or_opened() {
    let ring = [[20.0, 0.0], [0.0, 10.0], [-20.0, 0.0], [0.0, -10.0], [20.0, 0.0]];
    let refined = [[20.0, 0.0], [0.0, 10.0], [-20.0, 0.0], [-14.0, -7.0], [0.0, -10.0], [20.0, 0.0]];
    let opened = [[20.0, 0.0], [0.0, 10.0], [-20.0, 0.0], [0.0, -10.0]];
    for (what, fresh) in [("refined", refined.as_slice()), ("opened", opened.as_slice())] {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, sketch_curve("s1"), &[fit(&ring)]).unwrap();
        let spline = sk.link_curves(&link)[0];
        let id = sk.curves[spline].id.clone();
        let held = sk.add_point(Vec2::new(0.0, 10.0), None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p: held, c: spline }, None).unwrap();
        let update = sk.update_link_detail(&link, &[fit(fresh)]).unwrap();
        assert!(update.dropped.is_empty(), "{what}: {update:?}");
        assert!(matches!(sk.constraints[0].kind, ConstraintKind::PointOnCurve { c, .. } if sk.curves[c].id == id), "{what}");
        assert_eq!(ends_of(&sk, &id)[0], Vec2::new(20.0, 0.0), "{what}");
        assert!(solve(&mut sk).ok(), "{what}");
    }
}

/// A spline that turns into a line, or a line into a spline, is another curve, with its ends in
/// place too: a constraint such as Parallel needs a line. It goes and is reported, as in 0.74.0,
/// and the sketch solves.
#[test]
fn a_projected_line_that_becomes_a_spline_or_back_is_a_new_curve() {
    let line = LinkGeom::Line(Vec2::new(0.0, -30.0), Vec2::new(0.0, 30.0));
    let bow = fit(&[[0.0, -30.0], [14.0, 0.0], [0.0, 30.0]]);
    for (what, first, then) in [("line to spline", &line, &bow), ("spline to line", &bow, &line)] {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, sketch_curve("s1"), std::slice::from_ref(first)).unwrap();
        let held = sk.link_curves(&link)[0];
        let id = sk.curves[held].id.clone();
        let own = sk.add_line(Vec2::new(40.0, -20.0), Vec2::new(40.0, 20.0), None, None, None).unwrap();
        let constraint = if matches!(first, LinkGeom::Line(..)) {
            ConstraintKind::Parallel { a: held, b: own }
        } else {
            let p = sk.add_point(Vec2::new(14.0, 0.0), None).unwrap();
            ConstraintKind::PointAlong { p, c: held, at: 0.5 }
        };
        let name = sk.add_constraint(constraint, None).unwrap();
        let update = sk.update_link_detail(&link, std::slice::from_ref(then)).unwrap();
        assert_eq!(update.dropped, [name], "{what}");
        assert!(sk.curve_index(&id).is_none(), "{what}: a new curve");
        assert!(solve(&mut sk).ok(), "{what}");
    }
}

/// A control point spline that loses a point keeps its curve too. Its one end is held to a line of
/// the sketch's own.
#[test]
fn a_projected_control_point_spline_keeps_its_curve_when_its_source_loses_a_point() {
    let control = |points: &[[f64; 2]]| LinkGeom::Spline {
        pts: points.iter().map(|p| Vec2::new(p[0], p[1])).collect(),
        control: true,
        degree: 3,
        periodic: false,
        nurbs: None,
    };
    let mut sk = Sketch::new();
    let link = sk
        .add_link(LinkKind::Project, sketch_curve("s1"), &[control(&[[-30.0, 0.0], [-10.0, 20.0], [0.0, 25.0], [10.0, 20.0], [30.0, 0.0]])])
        .unwrap();
    let spline = sk.link_curves(&link)[0];
    let id = sk.curves[spline].id.clone();
    let (_, end) = sk.curves[spline].kind.ends().unwrap();
    let far = sk.add_point(Vec2::new(50.0, 0.0), None).unwrap();
    let line = sk.add_line_pts(end, far, None).unwrap();
    let line = sk.curves[line].id.clone();
    let p = sk.add_point(Vec2::new(-30.0, 0.0), None).unwrap();
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c: spline }, None).unwrap();
    let update = sk.update_link_detail(&link, &[control(&[[-30.0, 0.0], [-10.0, 20.0], [10.0, 20.0], [30.0, 5.0]])]).unwrap();
    assert!(update.rebuilt && update.dropped.is_empty(), "{update:?}");
    assert_eq!(ends_of(&sk, &id), [Vec2::new(-30.0, 0.0), Vec2::new(30.0, 5.0)]);
    assert_eq!(ends_of(&sk, &line), [Vec2::new(30.0, 5.0), Vec2::new(50.0, 0.0)]);
}

/// Releases up to 0.74.0 gave a refined projection a new id each time the design was evaluated. A
/// design that names that id outside the sketch gets it still, with everything else as those
/// releases had it, and again for the next refinement of the same saved sketch. When the sketch is saved
/// with the new curve, that is the curve kept from then on. A name of anything else changes nothing.
#[test]
fn a_projection_whose_new_id_the_design_names_is_made_anew_as_before() {
    let fresh = [[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [30.0, 0.0]];
    let more = [[-30.0, 0.0], [-20.0, 7.0], [-10.0, 12.0], [0.0, 14.0], [30.0, 0.0]];
    let (saved, link, spline, ..) = projected_arch();
    let new = "s2";
    assert_eq!(spline, "s1");
    let named = |id: &str| {
        let mut sk = saved.clone();
        sk.named_outside.0.insert(id.into());
        sk
    };
    for points in [fresh.as_slice(), more.as_slice()] {
        let mut sk = named(new);
        let update = sk.update_link_detail(&link, &[fit(points)]).unwrap();
        assert_eq!(update.dropped.len(), 2, "as in 0.74.0: {update:?}");
        assert!(sk.curve_index(&spline).is_none() && sk.curve_index(new).is_some());
        // Saved with the new curve, which is the one held from now on.
        let (mut kept, next) = (sk.clone(), [[-30.0, 0.0], [0.0, 14.0], [30.0, 0.0]]);
        let c = kept.curve_index(new).unwrap();
        let p = kept.add_point(Vec2::new(-30.0, 0.0), None).unwrap();
        kept.add_constraint(ConstraintKind::PointOnCurve { p, c }, None).unwrap();
        let update = kept.update_link_detail(&link, &[fit(&next)]).unwrap();
        assert!(update.rebuilt && update.dropped.is_empty(), "{update:?}");
        assert!(kept.curve_index(new).is_some());
    }
    for other in ["s1", "s7", "l1"] {
        let mut sk = named(other);
        assert!(sk.update_link_detail(&link, &[fit(&fresh)]).unwrap().dropped.is_empty(), "{other}");
        assert!(sk.curve_index(&spline).is_some(), "{other}");
    }
}

/// A new fit point has the same id whether the projection keeps its curve or is made anew, so a
/// design that names it says nothing about the curve: it is kept, with what is constrained on it.
#[test]
fn a_projection_whose_new_fit_point_the_design_names_keeps_its_curve() {
    let fresh = [fit(&[[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [30.0, 0.0]])];
    let (saved, link, spline, ..) = projected_arch();
    let mut kept = saved.clone();
    assert!(kept.update_link_detail(&link, &fresh).unwrap().dropped.is_empty());
    let new = kept.points.iter().find(|p| p.pos == Vec2::new(-15.0, 9.0)).unwrap().id.clone();
    assert!(saved.point_index(&new).is_none(), "{new} is new");
    let mut named = saved.clone();
    named.named_outside.0.insert(new);
    assert!(named.update_link_detail(&link, &fresh).unwrap().dropped.is_empty());
    assert!(named.curve_index(&spline).is_some());
    assert_eq!(named, kept);
    assert!(named.named_outside.0.is_empty(), "the ids are for one update");
}

/// The same for the new point that 0.74.0 gave a projection whose end moved far: a construction
/// point on it names that point. All of the link is made as before, not only the point.
#[test]
fn a_projection_whose_new_end_the_design_names_is_made_anew_as_before() {
    let fresh = [fit(&[[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [80.0, 30.0]])];
    let (saved, link, ..) = projected_arch();
    let made = |name: &str| {
        let mut sk = saved.clone();
        sk.named_outside.0.insert(name.into());
        sk.update_link_detail(&link, &fresh).unwrap();
        sk
    };
    let as_before = made("s2");
    let (_, end) = as_before.curves[as_before.curve_index("s2").unwrap()].kind.ends().unwrap();
    let end = as_before.points[end].id.clone();
    assert!(saved.point_index(&end).is_none(), "{end} is new");
    assert_eq!(made(&end), as_before);
}

/// The S curve `y = x - x³/900` from (-30, 0) to (30, 0), as a control spline of `degree` with
/// knots at the `inner` values of x, each point put through `place`. Its control points are the
/// polar form of the cubic at `degree` neighbouring knots `t`: `x` their mean, `y` that mean less
/// the mean product of three of them over 900. So it is the same curve whatever the knots are,
/// and a control point or a knot that is wrong shows as a miss of the equation.
fn s_curve(degree: usize, inner: &[f64], place: impl Fn(Vec2) -> Vec2) -> LinkGeom {
    let at: Vec<f64> = std::iter::repeat_n(-30.0, degree + 1).chain(inner.iter().copied()).chain(std::iter::repeat_n(30.0, degree + 1)).collect();
    let pts = (0..=degree + inner.len())
        .map(|i| {
            let t = &at[i + 1..=i + degree];
            let (mut triples, mut count) = (0.0, 0.0);
            for a in 0..degree {
                for b in a + 1..degree {
                    for c in b + 1..degree {
                        triples += t[a] * t[b] * t[c];
                        count += 1.0;
                    }
                }
            }
            let mean = t.iter().sum::<f64>() / degree as f64;
            place(Vec2::new(mean, mean - triples / count / 900.0))
        })
        .collect();
    let nurbs = crate::Nurbs { knots: at.iter().map(|x| (x + 30.0) / 60.0).collect(), weights: Vec::new() };
    LinkGeom::Spline { pts, control: true, degree: degree as u8, periodic: false, nurbs: Some(nurbs) }
}

/// The point of the S curve at `x`.
fn on_s(x: f64) -> Vec2 {
    Vec2::new(x, x - x * x * x / 900.0)
}

/// `geom` in a sketch, as the projection of another sketch's curve. Returns the link and its curve.
fn projected(geom: LinkGeom) -> (Sketch, String, usize) {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, sketch_curve("s1"), &[geom]).unwrap();
    let source = sk.link_curves(&link)[0];
    (sk, link, source)
}

/// Cut a piece of `source` between two places, each a point and about its share of the length.
/// Returns the piece's id.
fn cut(sk: &mut Sketch, source: usize, from: (Vec2, f64), to: (Vec2, f64)) -> String {
    let p = sk.add_point(from.0, None).unwrap();
    let q = sk.add_point(to.0, None).unwrap();
    let piece = sk.add_cut_piece(source, [p, q], [from.1, to.1]).unwrap();
    sk.curves[piece].id.clone()
}

/// Seventeen points of the spline curve `id`, evenly spaced in its own parameter.
fn along(sk: &Sketch, id: &str) -> Vec<Vec2> {
    let CurveKind::Spline { pts, degree, nurbs: Some(nurbs), .. } = &sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id}") };
    let at: Vec<Vec2> = pts.iter().map(|p| sk.points[*p].pos).collect();
    (0..=16).map(|i| nurbs.point(&at, *degree, f64::from(i) / 16.0).unwrap()).collect()
}

fn assert_refreshed(sk: &Sketch, what: &str) {
    let mut again = sk.clone();
    assert_eq!(again.refresh_cut_pieces(), Vec::<String>::new(), "{what}");
    assert_eq!(&again, sk, "{what}: a second refresh changes nothing");
}

/// #40069: a piece cut from a projected curve is that curve between its two ends, exactly: every
/// point of it fulfils the curve's own equation, and it starts and ends where it was cut. How many
/// control points it has depends on the curve only, so all pieces of one curve have as many.
/// - The S curve, of degree 3 and 5 and with a knot inside the piece and without one.
/// - A conic with its ends at (±30, 0) and its apex at (0, 28), of weight `w = rho / (1 - rho)`:
///   with `b = y / 28` it is where `b² = w² ((1 - b)² - (x / 30)²)`. Its crown, at x = 0, is where
///   `b = w / (1 + w) = rho`. The same curve as a weighted spline of degree 2.
#[test]
fn a_piece_of_a_projected_spline_or_conic_is_that_curve_between_its_ends() {
    let same = |p: Vec2| p;
    for (degree, inner) in [(3, vec![]), (3, vec![-10.0, 5.0]), (3, vec![-25.0]), (5, vec![0.0])] {
        let what = format!("degree {degree}, knots at {inner:?}");
        let (mut sk, _, source) = projected(s_curve(degree, &inner, same));
        let pieces = [cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7)), cut(&mut sk, source, (on_s(30.0), 1.0), (on_s(12.0), 0.7))];
        for (id, [from, to]) in pieces.iter().zip([[-20.0, 12.0], [30.0, 12.0]]) {
            let at = along(&sk, id);
            assert!(at[0].dist(on_s(from)) < 1e-9 && at[16].dist(on_s(to)) < 1e-9, "{what}: {at:?}");
            assert!(at.iter().all(|p| p.dist(on_s(p.x)) < 1e-9), "{what}: {at:?}");
            assert!(at.windows(2).all(|w| (w[1].x - w[0].x) * (to - from) > 0.0), "{what}: one way along the curve: {at:?}");
            assert_eq!(sk.curves[sk.curve_index(id).unwrap()].kind.point_ids().len(), degree + 1 + inner.len(), "{what}");
        }
        assert_refreshed(&sk, &what);
    }
    let (a, apex, b, rho) = (Vec2::new(-30.0, 0.0), Vec2::new(0.0, 28.0), Vec2::new(30.0, 0.0), 0.4);
    let w: f64 = rho / (1.0 - rho);
    let nurbs = crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], weights: vec![1.0, w, 1.0] };
    let weighted = LinkGeom::Spline { pts: vec![a, apex, b], control: true, degree: 2, periodic: false, nurbs: Some(nurbs) };
    for (what, geom) in [("conic", LinkGeom::Conic { a, apex, b, rho }), ("weighted spline", weighted)] {
        let (mut sk, _, source) = projected(geom);
        let crown = Vec2::new(0.0, 28.0 * rho);
        let id = cut(&mut sk, source, (a, 0.0), (crown, 0.5));
        let at = along(&sk, &id);
        assert!(at[0].dist(a) < 1e-9 && at[16].dist(crown) < 1e-9, "{what}: {at:?}");
        for p in &at {
            let b = p.y / 28.0;
            let miss = b * b - w * w * ((1.0 - b) * (1.0 - b) - (p.x / 30.0) * (p.x / 30.0));
            assert!(miss.abs() < 1e-9 && p.x < 1e-9, "{what}: {p:?}");
        }
        assert_refreshed(&sk, what);
    }
}

/// The two halves of an ellipse with half axes 20 and 10, cut at its minor axis: one runs over the
/// start of the ellipse at (20, 0), the other doesn't. The quarters of an ellipse are equally
/// long, so the cuts are at 1/4 and 3/4 of it. Every point fulfils `(x/20)² + (y/10)² = 1` on its
/// own side of x = 0, and both have the same number of control points. The ellipse then gets twice
/// the size about (50, 0): the ends go to its quarters, as nothing else holds them. A place is found
/// from its length, here up to 145 mm, span by span and each to 1e-8 of it, so up to four spans of
/// 1.5e-6 mm off along the curve: within 1e-5.
#[test]
fn the_pieces_of_a_projected_ellipse_run_over_its_start_and_follow_it() {
    let ellipse = |c: Vec2, k: f64| LinkGeom::Ellipse { c, major: c + Vec2::new(20.0 * k, 0.0), minor: 10.0 * k };
    let (mut sk, link, source) = projected(ellipse(Vec2::ZERO, 1.0));
    let (low, high) = (Vec2::new(0.0, -10.0), Vec2::new(0.0, 10.0));
    let right = cut(&mut sk, source, (low, 0.75), (high, 1.25));
    let left = cut(&mut sk, source, (high, 0.25), (low, 0.75));
    let check = |sk: &Sketch, c: Vec2, k: f64, near: f64| {
        for (id, side, from) in [(&right, 1.0, low), (&left, -1.0, high)] {
            let at = along(sk, id);
            assert!(at[0].dist(c + from * k) < near && at[16].dist(c - from * k) < near, "{id}: {at:?}");
            for p in &at {
                let q = (*p - c) * (1.0 / k);
                let miss = (q.x / 20.0) * (q.x / 20.0) + (q.y / 10.0) * (q.y / 10.0) - 1.0;
                assert!(miss.abs() < 1e-9 && q.x * side > -near, "{id}: {p:?}");
            }
        }
        let count = |id: &str| sk.curves[sk.curve_index(id).unwrap()].kind.point_ids().len();
        assert_eq!(count(&right), count(&left));
        assert_refreshed(sk, "ellipse");
    };
    check(&sk, Vec2::ZERO, 1.0, 1e-6);
    let update = sk.update_link_detail(&link, &[ellipse(Vec2::new(50.0, 0.0), 2.0)]).unwrap();
    assert!(update.released.is_empty() && update.dropped.is_empty(), "{update:?}");
    check(&sk, Vec2::new(50.0, 0.0), 2.0, 1e-5);
    assert!(solve(&mut sk).ok());
}

/// A piece of a closed projected spline that runs over its start is the spline there too, as
/// measured to the spline's own Bézier spans. The spline has one fit point per span and is the same
/// after half a turn, so from the middle of its fifth span to that of its second is half of it, over
/// its start.
#[test]
fn a_piece_of_a_closed_projected_spline_runs_over_its_start() {
    let ring = [[20.0, 0.0], [14.0, 9.0], [-3.0, 12.0], [-20.0, 0.0], [-14.0, -9.0], [3.0, -12.0]];
    // A closed spline names its first fit point again as its last.
    let pts: Vec<Vec2> = ring.iter().chain(&ring[..1]).map(|p| Vec2::new(p[0], p[1])).collect();
    let (mut sk, _, source) = projected(LinkGeom::Spline { pts, control: false, degree: 3, periodic: true, nurbs: None });
    let segs = sk.exact_segs(source).unwrap();
    assert_eq!(segs.len(), 6);
    let (start, half) = (segs[0].point_at(0.0), segs[3].point_at(0.0));
    assert!(start.dist(half * -1.0) < 1e-9, "the same after half a turn: {start:?} {half:?}");
    let (quarter, three) = (segs[1].point_at(0.5), segs[4].point_at(0.5));
    let id = cut(&mut sk, source, (three, 0.75), (quarter, 1.25));
    let at = along(&sk, &id);
    assert!(at[0].dist(three) < 1e-9 && at[16].dist(quarter) < 1e-9, "{at:?}");
    assert!(at.iter().any(|p| p.dist(start) < 3.0) && at.iter().all(|p| p.dist(half) > 3.0), "over the start: {at:?}");
    for p in &at {
        let miss = segs.iter().map(|s| p.dist(s.point_at(s.closest_param(*p)))).fold(f64::MAX, f64::min);
        assert!(miss < 1e-8, "{p:?}: {miss}");
    }
    assert_refreshed(&sk, "closed");
}

/// The source of two pieces changes: of the S curve from its start to x = -20, and from x = 12 to
/// its end. An end stays at its share of the length. More knots don't change the curve, so nothing
/// moves; a moved or enlarged curve takes the ends along; one that runs the other way, too, leaves
/// them in place. The ends that were never cut stay at the curve's ends. Ids and constraints stay.
#[test]
fn the_free_ends_of_a_piece_stay_at_their_share_of_a_changed_projected_spline() {
    let same = |p: Vec2| p;
    let moved = |p: Vec2| p + Vec2::new(5.0, 20.0);
    let doubled = |p: Vec2| p * 2.0;
    let turned = |geom: LinkGeom| {
        let LinkGeom::Spline { mut pts, control, degree, periodic, nurbs } = geom else { panic!() };
        pts.reverse();
        LinkGeom::Spline { pts, control, degree, periodic, nurbs: nurbs.map(|n| n.reversed()) }
    };
    type Place = fn(Vec2) -> Vec2;
    let cases: [(&str, LinkGeom, Place); 5] = [
        ("more knots", s_curve(3, &[-15.0, -10.0, 5.0, 20.0], same), same),
        ("fewer knots, moved", s_curve(3, &[], moved), moved),
        ("moved", s_curve(3, &[-10.0, 5.0], moved), moved),
        ("doubled", s_curve(3, &[-10.0, 5.0], doubled), doubled),
        ("the other way round, with a knot more", turned(s_curve(3, &[-10.0, 0.0, 5.0], same)), same),
    ];
    for (what, fresh, place) in cases {
        let (mut sk, link, source) = projected(s_curve(3, &[-10.0, 5.0], same));
        let first = cut(&mut sk, source, (on_s(-30.0), 0.0), (on_s(-20.0), 0.2));
        let last = cut(&mut sk, source, (on_s(12.0), 0.7), (on_s(30.0), 1.0));
        // A line of the sketch's own from a fixed point to the second piece's cut end.
        let line = sk.add_line(Vec2::new(0.0, -40.0), on_s(12.0), None, None, None).unwrap();
        let line_id = sk.curves[line].id.clone();
        let (fixed, joined) = sk.curves[line].kind.ends().unwrap();
        sk.points[fixed].fixed = true;
        let (cut_end, _) = sk.curves[sk.curve_index(&last).unwrap()].kind.ends().unwrap();
        sk.add_constraint(ConstraintKind::Coincident { p: joined, q: cut_end }, None).unwrap();
        assert!(solve(&mut sk).ok());
        let held: Vec<String> = sk.constraints.iter().map(|k| k.id.clone()).collect();
        let named = |sk: &Sketch, id: &str| {
            let (a, b) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
            [sk.points[a].id.clone(), sk.points[b].id.clone()]
        };
        let ends = [named(&sk, &first), named(&sk, &last)];

        let update = sk.update_link_detail(&link, &[fresh]).unwrap();
        assert!(update.dropped.is_empty() && update.released.is_empty(), "{what}: {update:?}");
        assert!(sk.solve_holding_cut_ends(None), "{what}");
        assert!(solve(&mut sk).ok(), "{what}");
        sk.refresh_cut_pieces();
        assert_eq!([named(&sk, &first), named(&sk, &last)], ends, "{what}");
        assert_eq!(sk.constraints.iter().map(|k| k.id.clone()).collect::<Vec<_>>(), held, "{what}");
        for (id, [from, to]) in [(&first, [-30.0, -20.0]), (&last, [12.0, 30.0])] {
            let at = along(&sk, id);
            assert!(at[0].dist(place(on_s(from))) < 1e-5 && at[16].dist(place(on_s(to))) < 1e-5, "{what}, {id}: {at:?}");
            // Undone, `place` leaves a point of the S curve.
            let origin = place(Vec2::ZERO);
            let size = place(Vec2::new(1.0, 0.0)).dist(origin);
            for p in &at {
                let q = (*p - origin) * (1.0 / size);
                assert!(q.dist(on_s(q.x)) < 1e-8 && q.x > from - 1e-5 && q.x < to + 1e-5, "{what}, {id}: {p:?}");
            }
        }
        let [_, joined] = ends_of(&sk, &line_id);
        assert!(joined.dist(place(on_s(12.0))) < 1e-5, "{what}: the line follows the end: {joined:?}");
        assert_refreshed(&sk, what);
    }
}

/// Half a turn of the source about the middle between its ends puts each end where the other was,
/// as reversing it does. The pieces go round with a turned source and stay in place on a reversed
/// one, with as many points as before or one more, as its shape says which it is. The source is the
/// parabola `y = 14 - 14 (x / 30)²` of control points (-30, 0), (0, 28), (30, 0), cut from its start to
/// x = -10. One knot more in the middle gives the points (-30, 0), (-15, 14), (15, 14), (30, 0).
#[test]
fn a_piece_goes_round_with_a_source_turned_half_round_and_stays_on_a_reversed_one() {
    let arch = |points: &[[f64; 2]], side: f64| {
        let inner = std::iter::repeat_n(0.5, points.len() - 3);
        let knots = [0.0; 3].into_iter().chain(inner).chain([1.0; 3]).collect();
        LinkGeom::Spline {
            pts: points.iter().map(|p| Vec2::new(p[0], p[1]) * side).collect(),
            control: true,
            degree: 2,
            periodic: false,
            nurbs: Some(crate::Nurbs { knots, weights: Vec::new() }),
        }
    };
    // Each is the same from both sides, so half a turn of it is it upside down, from right to left.
    let few = [[-30.0, 0.0], [0.0, 28.0], [30.0, 0.0]];
    let more = [[-30.0, 0.0], [-15.0, 14.0], [15.0, 14.0], [30.0, 0.0]];
    let back = |points: &[[f64; 2]]| points.iter().rev().copied().collect::<Vec<_>>();
    let cases = [
        ("turned", arch(&few, -1.0), -1.0),
        ("turned, a knot more", arch(&more, -1.0), -1.0),
        ("reversed", arch(&back(&few), 1.0), 1.0),
        ("reversed, a knot more", arch(&back(&more), 1.0), 1.0),
    ];
    for (what, fresh, side) in cases {
        let (mut sk, link, source) = projected(arch(&few, 1.0));
        let cut_at = Vec2::new(-10.0, 14.0 - 14.0 / 9.0);
        let piece = cut(&mut sk, source, (Vec2::new(-30.0, 0.0), 0.0), (cut_at, 0.35));
        assert!(solve(&mut sk).ok(), "{what}");
        let update = sk.update_link_detail(&link, &[fresh]).unwrap();
        assert!(update.dropped.is_empty() && update.released.is_empty(), "{what}: {update:?}");
        assert!(sk.solve_holding_cut_ends(None) && solve(&mut sk).ok(), "{what}");
        sk.refresh_cut_pieces();
        let at = along(&sk, &piece);
        assert!(at[0].dist(Vec2::new(-30.0, 0.0) * side) < 1e-5 && at[16].dist(cut_at * side) < 1e-5, "{what}: {at:?}");
        for p in at.iter().map(|p| *p * side) {
            let u = p.x / 30.0;
            assert!((p.y - 14.0 + 14.0 * u * u).abs() < 1e-8, "{what}: {p:?}");
        }
        assert_refreshed(&sk, what);
    }
}

/// Each end of a piece can move along the projected curve and no other way, so it is one freedom;
/// a line that it is held on takes that away. A piece next to another has its end in common with
/// it (Break): three ends are three freedoms. Without the line the end stays on the curve. An end
/// on the line x = -10 is at (-10, -10 + 10/9), and at (-10, 20 - 10 + 10/9) with the curve 20 higher.
#[test]
fn the_ends_of_a_piece_have_one_freedom_each_and_stay_on_what_cut_them() {
    let (mut sk, link, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
    let id = cut(&mut sk, source, (on_s(-10.0), 0.35), (on_s(12.0), 0.7));
    assert_eq!(solve(&mut sk).dof, 2);
    let (start, end) = sk.curves[sk.curve_index(&id).unwrap()].kind.ends().unwrap();
    let far = sk.add_point(on_s(30.0), None).unwrap();
    sk.add_cut_piece(source, [end, far], [0.7, 1.0]).unwrap();
    assert_eq!(solve(&mut sk).dof, 3, "a break leaves one point for two pieces");
    let mut rails = Vec::new();
    for (p, x) in [(start, -10.0), (end, 12.0)] {
        let rail = sk.add_line(Vec2::new(x, -90.0), Vec2::new(x, 90.0), None, None, None).unwrap();
        let (a, b) = sk.curves[rail].kind.ends().unwrap();
        (sk.points[a].fixed, sk.points[b].fixed) = (true, true);
        rails.push(sk.add_constraint(ConstraintKind::PointOnCurve { p, c: rail }, None).unwrap());
    }
    assert_eq!(solve(&mut sk).dof, 1, "only the end that was never cut is free");
    let update = sk.update_link_detail(&link, &[s_curve(3, &[-10.0, 5.0], |p| p + Vec2::new(0.0, 20.0))]).unwrap();
    assert!(update.released.is_empty(), "{update:?}");
    assert!(solve(&mut sk).ok());
    sk.refresh_cut_pieces();
    let at = along(&sk, &id);
    for (p, x) in [(at[0], -10.0), (at[16], 12.0)] {
        assert!(p.dist(on_s(x) + Vec2::new(0.0, 20.0)) < 1e-6, "{p:?}");
    }
    // The rail at the start goes: the piece stays live, and its end is free again.
    sk.constraints.retain(|k| k.id != rails[0]);
    assert_eq!(sk.settle_cut_pieces(), Vec::<String>::new());
    assert_eq!(solve(&mut sk).dof, 2);
}

/// Without what holds an end on its curve, a piece is an ordinary spline where it is: nothing would
/// keep that end there. It is reported, its points are free, and no constraint of it is left. The
/// other piece at the same end stays on the curve.
#[test]
fn a_piece_whose_end_is_let_off_its_projected_curve_is_released_in_place() {
    let (mut sk, _, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
    let id = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
    let (start, end) = sk.curves[sk.curve_index(&id).unwrap()].kind.ends().unwrap();
    let far = sk.add_point(on_s(30.0), None).unwrap();
    let other = sk.add_cut_piece(source, [end, far], [0.7, 1.0]).unwrap();
    let other = sk.curves[other].id.clone();
    assert_eq!(sk.settle_cut_pieces(), Vec::<String>::new());
    let before = along(&sk, &id);
    sk.constraints.retain(|k| k.kind != ConstraintKind::PointOnCurve { p: start, c: source });
    assert_eq!(sk.settle_cut_pieces(), vec![id.clone()]);
    assert_eq!(along(&sk, &id), before);
    let curve = &sk.curves[sk.curve_index(&id).unwrap()];
    assert!(curve.cut_from.is_none() && curve.cut_span.is_none());
    assert!(curve.kind.point_ids().iter().all(|p| !sk.points[*p].fixed));
    let live = sk.curve_index(&other).unwrap();
    assert_eq!(sk.cut_splines(), vec![(live, source)]);
    assert_eq!(sk.constraints.len(), 2, "the two that hold the other piece");
}

/// What 0.72.0 may do to a piece, which it takes for a spline with fixed points: join a point to
/// an inner one, free it, draw a line from it and add the control polygon. All of it is put right
/// as the design is read, the drawn line with a point of its own where it was.
#[test]
fn a_piece_edited_by_a_release_that_does_not_know_it_is_put_right() {
    let (mut sk, _, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
    let id = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
    let sound = sk.clone();
    assert_eq!(sk.repair_cut_splines(), crate::CutRepair::default());
    assert_eq!(sk, sound, "nothing to put right");
    let inner = sk.curves[sk.curve_index(&id).unwrap()].kind.point_ids()[1];
    let at = sk.points[inner].pos;
    let polygon = sk.add_spline_control_polygon(sk.curve_index(&id).unwrap()).unwrap();
    let polygon: Vec<String> = polygon.iter().map(|c| sk.curves[*c].id.clone()).collect();
    let free = sk.add_point(at, None).unwrap();
    let joined = sk.add_constraint(ConstraintKind::Coincident { p: free, q: inner }, None).unwrap();
    let away = sk.add_point(Vec2::new(0.0, 60.0), None).unwrap();
    let line = sk.add_line_pts(inner, away, None).unwrap();
    let line = sk.curves[line].id.clone();
    sk.points[inner].fixed = false;
    sk.points[inner].pos = Vec2::new(1.0, 2.0);
    let repair = sk.repair_cut_splines();
    let want = crate::CutRepair { released: vec![], dropped: vec![joined], guides: polygon, parted: vec![line.clone()], restored: vec![id.clone()] };
    assert_eq!(repair, want);
    assert!(along(&sk, &id).iter().all(|p| p.dist(on_s(p.x)) < 1e-9));
    let inner = sk.curves[sk.curve_index(&id).unwrap()].kind.point_ids()[1];
    let (from, _) = sk.curves[sk.curve_index(&line).unwrap()].kind.ends().unwrap();
    assert!(sk.points[inner].fixed && from != inner && !sk.points[from].fixed);
    assert_eq!(sk.points[from].pos, Vec2::new(1.0, 2.0));
    assert_refreshed(&sk, "repaired");
    // One of these alone is told too, and an end that was moved along the curve: the rest follows.
    let (points, first) = (sound.curves[sound.curve_index(&id).unwrap()].kind.point_ids(), on_s(-15.0));
    let edits: [(&str, usize, Vec2, bool); 3] = [
        ("an inner point freed", points[1], sound.points[points[1]].pos, false),
        ("an inner point moved", points[1], Vec2::new(1.0, 2.0), true),
        ("an end moved", points[0], first, false),
    ];
    for (what, p, to, fixed) in edits {
        let mut sk = sound.clone();
        (sk.points[p].pos, sk.points[p].fixed) = (to, fixed);
        assert_eq!(sk.repair_cut_splines(), crate::CutRepair { restored: vec![id.clone()], ..Default::default() }, "{what}");
        assert_refreshed(&sk, what);
    }
}

/// A design with a piece of a projected spline in which something outside the sketch names the id
/// that 0.72.0 would give the projection when it gains a knot. The projection keeps its curve all
/// the same, and the piece its source: 0.72.0 cut no such spline, so no design of its own has both.
#[test]
fn a_projected_spline_with_a_piece_keeps_its_curve_whatever_the_design_names() {
    let (mut sk, link, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
    let id = sk.curves[source].id.clone();
    let piece = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
    // Every id a spline made anew could get.
    for n in 1..20 {
        let name = format!("s{n}");
        if sk.curve_index(&name).is_none() {
            sk.named_outside.0.insert(name);
        }
    }
    let update = sk.update_link_detail(&link, &[s_curve(3, &[-10.0, 0.0, 5.0], |p| p)]).unwrap();
    assert!(update.dropped.is_empty() && update.released.is_empty(), "{update:?}");
    let source = sk.curve_index(&id).expect("the same curve");
    assert!(sk.cut_source_of(source));
    assert_eq!(sk.curves[sk.curve_index(&piece).unwrap()].cut_from.as_deref(), Some(id.as_str()));
    assert!(along(&sk, &piece).iter().all(|p| p.dist(on_s(p.x)) < 1e-9));
    assert_refreshed(&sk, "refined");
}

/// A piece is saved with all that it is computed from: read again it is the same, and refreshing
/// it changes nothing. A curve that is no such piece has no `cut_span` in the file.
#[test]
fn a_piece_of_a_projected_spline_is_read_as_it_was_saved() {
    let (mut sk, _, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
    let piece = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
    let text = serde_json::to_string(&sk).unwrap();
    assert_eq!(text.matches("cut_span").count(), 1, "{text}");
    let read: Sketch = serde_json::from_str(&text).unwrap();
    assert_eq!(read, sk);
    assert!(read.curves[read.curve_index(&piece).unwrap()].cut_span.is_some());
    assert_refreshed(&read, "read again");
}

/// Ends less than 1e-6 mm apart along the curve have met, as the solver doesn't tell such points
/// apart: the piece keeps its shape and is reported. At x = 12 the curve has the slope
/// `1 - 12²/300 = 0.52`, so 4e-7 in x is 4.5e-7 along it, and 1e-3 is 1.1e-3: a short piece.
#[test]
fn a_piece_shorter_than_the_solver_tells_apart_has_no_length() {
    let (mut sk, _, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
    let id = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
    let (start, _) = sk.curves[sk.curve_index(&id).unwrap()].kind.ends().unwrap();
    let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    let mut met = sk.clone();
    met.points[start].pos = on_s(12.0 - 4e-7);
    assert!(met.cut_pieces_met(&before, &[]));
    assert!(!met.cut_pieces_met(&before, std::slice::from_ref(&id)), "a drag goes on where they had met before it");
    let inner = |sk: &Sketch| {
        let points = sk.curves[sk.curve_index(&id).unwrap()].kind.point_ids();
        points[1..points.len() - 1].iter().map(|p| sk.points[*p].pos).collect::<Vec<_>>()
    };
    assert_eq!(met.refresh_cut_pieces(), vec![id.clone()]);
    assert_eq!(inner(&met), inner(&sk), "it keeps its shape");
    sk.points[start].pos = on_s(12.0 - 1e-3);
    assert!(!sk.cut_pieces_met(&before, &[]));
    assert_eq!(sk.refresh_cut_pieces(), Vec::<String>::new());
    let at = along(&sk, &id);
    assert!(at.iter().all(|p| p.dist(on_s(p.x)) < 1e-9 && p.x > 12.0 - 1e-3 - 1e-9 && p.x < 12.0 + 1e-9), "{at:?}");
}

/// The source of a piece moves by 50 and gains or loses two knots, and with them the piece two
/// points. After a solve that failed the piece goes back whole: as many points as it had, with their
/// ids, places and flags, its knots and its span. No point is left over, and none is missing.
#[test]
fn a_piece_is_put_back_whole_when_its_source_has_another_number_of_points() {
    let up = |p: Vec2| p + Vec2::new(0.0, 50.0);
    for (what, had, has) in [("two more", vec![], vec![-10.0, 5.0]), ("two fewer", vec![-10.0, 5.0], vec![])] {
        let (mut sk, link, source) = projected(s_curve(3, &had, |p| p));
        let id = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
        let piece = |sk: &Sketch| {
            let curve = sk.curves[sk.curve_index(&id).unwrap()].clone();
            let CurveKind::Spline { pts, degree, nurbs, .. } = curve.kind else { panic!() };
            let points: Vec<_> = pts.iter().map(|p| &sk.points[*p]).map(|p| (p.id.clone(), p.pos, p.fixed)).collect();
            (points, degree, nurbs, curve.cut_span)
        };
        let own = |sk: &Sketch| sk.points.iter().filter(|p| p.link.is_none()).map(|p| p.id.clone()).collect::<std::collections::BTreeSet<_>>();
        let solved = sk.clone();
        sk.update_link_detail(&link, &[s_curve(3, &has, up)]).unwrap();
        assert_eq!(piece(&sk).0.len(), 4 + has.len(), "{what}: the piece follows");
        assert!(sk.restore_cut_pieces(&solved), "{what}");
        assert_eq!(piece(&sk), piece(&solved), "{what}");
        assert_eq!(own(&sk), own(&solved), "{what}");
        assert!(along(&sk, &id).iter().all(|p| p.dist(on_s(p.x)) < 1e-9), "{what}");
    }
}

/// Three pieces one after the other, whose source moves by 50 and gains two knots, and with them each
/// piece two points: six in all, after two for the source. In a sketch with room for those eight the
/// pieces follow. With room for seven none does, though two of them would fit: all three are ordinary
/// splines where they were, still joined. An end goes to its share of the length, which is measured to
/// about 1e-8 of some 80 mm for each of a few spans, so within 1e-5.
#[test]
fn pieces_with_shared_ends_follow_all_or_stay_all_where_the_sketch_is_full() {
    let up = |p: Vec2| p + Vec2::new(0.0, 50.0);
    for (room, follow) in [(8, true), (7, false)] {
        let (mut sk, link, source) = projected(s_curve(3, &[], |p| p));
        let xs = [-20.0, -5.0, 8.0, 20.0];
        let ends = xs.map(|x| sk.add_point(on_s(x), None).unwrap());
        let mut pieces = Vec::new();
        for (p, x) in ends.windows(2).zip(xs.windows(2)) {
            let ci = sk.add_cut_piece(source, [p[0], p[1]], [(x[0] + 30.0) / 60.0, (x[1] + 30.0) / 60.0]).unwrap();
            pieces.push(sk.curves[ci].id.clone());
        }
        {
            let free = crate::limits::max_points() - sk.points.len();
            let mut batch = sk.batch();
            for _ in room..free {
                batch.add_point(Vec2::new(0.0, -200.0), None).unwrap();
            }
        }
        let was = sk.clone();
        let update = sk.update_link_detail(&link, &[s_curve(3, &[-10.0, 5.0], up)]).unwrap();
        assert_eq!(update.released, if follow { Vec::new() } else { pieces.clone() }, "room for {room}");
        for (id, x) in pieces.iter().zip(xs.windows(2)) {
            let curve = &sk.curves[sk.curve_index(id).unwrap()];
            assert_eq!(curve.cut_from.is_some(), follow, "room for {room}: {id}");
            if follow {
                let (at, [from, to]) = (along(&sk, id), ends_of(&sk, id));
                assert!(at.iter().all(|p| p.dist(up(on_s(p.x))) < 1e-9), "{id}: {at:?}");
                assert!(from.dist(up(on_s(x[0]))) < 1e-5 && to.dist(up(on_s(x[1]))) < 1e-5, "{id} from {from:?} to {to:?}");
            } else {
                assert_eq!((along(&sk, id), ends_of(&sk, id)), (along(&was, id), ends_of(&was, id)), "{id} is as it was");
            }
        }
    }
}

/// A piece of a source that loses two knots, and with them two points, and one of another that gains
/// two, in a sketch that then has room for one more point. Put back together the second gives up the
/// two that the first takes, whichever of the curves comes first. Where the second source stayed as it
/// was there is no room for the two, and then nothing changes.
#[test]
fn pieces_are_put_back_where_there_is_room_for_all_of_them_in_any_order() {
    let up = |p: Vec2| p + Vec2::new(0.0, 50.0);
    for (grower_first, other_shrinks) in [(true, true), (false, true), (true, false)] {
        let what = format!("the one that grows first: {grower_first}, the other gives up: {other_shrinks}");
        let (more, fewer) = ([-10.0, 5.0], []);
        let (mut sk, link, source) = projected(s_curve(3, &more, |p| p));
        let other_link = sk.add_link(LinkKind::Project, sketch_curve("s2"), &[s_curve(3, &fewer, up)]).unwrap();
        let other = sk.link_curves(&other_link)[0];
        let mut ids = Vec::new();
        for grows in [grower_first, !grower_first] {
            let (of, by) = if grows { (source, Vec2::ZERO) } else { (other, Vec2::new(0.0, 50.0)) };
            ids.push(cut(&mut sk, of, (on_s(-20.0) + by, 0.2), (on_s(12.0) + by, 0.7)));
        }
        let solved = sk.clone();
        sk.update_link_detail(&link, &[s_curve(3, &fewer, |p| p)]).unwrap();
        if other_shrinks {
            sk.update_link_detail(&other_link, &[s_curve(3, &more, up)]).unwrap();
        }
        {
            let free = crate::limits::max_points() - sk.points.len();
            let mut batch = sk.batch();
            for _ in 1..free {
                batch.add_point(Vec2::new(0.0, -200.0), None).unwrap();
            }
        }
        let was = sk.clone();
        assert_eq!(sk.restore_cut_pieces(&solved), other_shrinks, "{what}");
        if !other_shrinks {
            assert_eq!(sk, was, "{what}");
            continue;
        }
        let piece = |sk: &Sketch, id: &str| {
            let curve = sk.curves[sk.curve_index(id).unwrap()].clone();
            let points: Vec<_> = curve.kind.point_ids().iter().map(|p| &sk.points[*p]).map(|p| (p.id.clone(), p.pos, p.fixed)).collect();
            (points, curve.cut_span)
        };
        for id in &ids {
            assert_eq!(piece(&sk, id), piece(&solved, id), "{what}: {id}");
        }
    }
}

/// A line from (-r, 0) to (r, 0) that becomes the spline through half a regular hexagon: with all
/// chords as long, the natural spline through the heights 0, h, h, 0 has the second derivative
/// `-6h/5` at the inner two, so the slope 3h/5 there, and the control points between them are
/// `h + h/5 = 1.2 h` high, while the points it is drawn through are no higher than h. The line has two
/// inner control points, the spline four, so each piece gets new points. With h = 0.75e9 all is in the
/// range of a sketch, which ends at 1e9, and both pieces follow. With 0.85e9 the points of the source
/// are too, but the piece over its middle would have points 1.02e9 high. It has no place there, and
/// the one that shares an end with it stays with it: both are as they were.
#[test]
fn a_piece_with_points_outside_the_range_is_released_with_the_one_that_shares_its_end() {
    for (h, follow) in [(0.75e9, true), (0.85e9, false)] {
        let r = h / 0.75_f64.sqrt();
        let (mut sk, link, source) = projected(fit(&[[-r, 0.0], [r, 0.0]]));
        let shares = [0.0, 0.2, 0.8];
        let ends = shares.map(|s| sk.add_point(Vec2::new(r * (2.0 * s - 1.0), 0.0), None).unwrap());
        let ids = [0, 1].map(|i| {
            let ci = sk.add_cut_piece(source, [ends[i], ends[i + 1]], [shares[i], shares[i + 1]]).unwrap();
            sk.curves[ci].id.clone()
        });
        let was = sk.clone();
        let hexagon = fit(&[[-r, 0.0], [-0.5 * r, h], [0.5 * r, h], [r, 0.0]]);
        let update = sk.update_link_detail(&link, &[hexagon]).unwrap();
        assert_eq!(update.released, if follow { Vec::new() } else { ids.to_vec() }, "{h}");
        for id in &ids {
            let points = |sk: &Sketch| sk.curves[sk.curve_index(id).unwrap()].kind.point_ids().len();
            if follow {
                assert_eq!((points(&was), points(&sk)), (4, 6), "{h}: {id}");
                assert!(ends_of(&sk, id)[1].y > 0.1 * h, "{h}: {id} went along");
            } else {
                assert_eq!((along(&sk, id), ends_of(&sk, id)), (along(&was, id), ends_of(&was, id)), "{h}: {id} is as it was");
            }
        }
    }
}

/// Pieces from x = -20 to 5 and from 5 to 12 with one end in common, to which a line of the sketch
/// is joined, and one from 15 to 25. The first one's ends are brought together at x = 6, and the
/// last one's start goes to x = 18. The first has no shape there, so it goes back, and with it the
/// second and the line's end: they stay joined. The last one stays where it went.
#[test]
fn a_piece_whose_ends_met_goes_back_with_what_is_joined_to_it() {
    let (mut sk, _, source) = projected(s_curve(3, &[-10.0, 9.0], |p| p));
    let [a, b, c, d, e] = [-20.0, 5.0, 12.0, 15.0, 25.0].map(|x| sk.add_point(on_s(x), None).unwrap());
    let ids = [([a, b], [0.2, 0.5]), ([b, c], [0.5, 0.7]), ([d, e], [0.75, 0.9])].map(|(ends, span)| {
        let ci = sk.add_cut_piece(source, ends, span).unwrap();
        sk.curves[ci].id.clone()
    });
    let line = sk.add_line(Vec2::new(0.0, -40.0), on_s(5.0), None, None, None).unwrap();
    let line_id = sk.curves[line].id.clone();
    let (_, joined) = sk.curves[line].kind.ends().unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: joined, q: b }, None).unwrap();
    let solved = sk.clone();
    for (p, x) in [(a, 6.0), (b, 6.0), (joined, 6.0), (d, 18.0)] {
        sk.points[p].pos = on_s(x);
    }
    let met = sk.refresh_cut_pieces();
    assert_eq!(met, ids[..1]);
    assert!(sk.restore_met_pieces(&solved, &met));
    for (id, [from, to]) in ids.iter().zip([[-20.0, 5.0], [5.0, 12.0], [18.0, 25.0]]) {
        let at = along(&sk, id);
        assert!(at[0].dist(on_s(from)) < 1e-9 && at[16].dist(on_s(to)) < 1e-9, "{id}: {at:?}");
        assert!(at.iter().all(|p| p.dist(on_s(p.x)) < 1e-9), "{id}: {at:?}");
    }
    assert_eq!(ends_of(&sk, &line_id)[1], on_s(5.0));
    assert_refreshed(&sk, "put back");
}

/// A piece from x = -20 to 12, with both ends held on fixed lines, and a point held on it that
/// starts on the hidden part of the curve, at x = 25. The point goes to the piece's end, as it does
/// on any open spline. Held at x = 0 as well it is there, and at x = 25 the sketch can't be solved.
/// Without the line at x = 12 that end is free, and the piece grows until the point is on it.
#[test]
fn a_point_on_a_piece_stays_between_its_ends() {
    for (held_at, end_held, want) in
        [(None, true, Some(12.0)), (Some(0.0), true, Some(0.0)), (Some(25.0), true, None), (Some(25.0), false, Some(25.0))]
    {
        let what = format!("held at {held_at:?}, end held: {end_held}");
        let (mut sk, _, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
        let id = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
        let piece = sk.curve_index(&id).unwrap();
        let (start, end) = sk.curves[piece].kind.ends().unwrap();
        let q = sk.add_point(on_s(25.0), None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p: q, c: piece }, None).unwrap();
        for (p, x) in [(start, Some(-20.0)), (end, end_held.then_some(12.0)), (q, held_at)] {
            let Some(x) = x else { continue };
            let rail = sk.add_line(Vec2::new(x, -90.0), Vec2::new(x, 90.0), None, None, None).unwrap();
            let (a, b) = sk.curves[rail].kind.ends().unwrap();
            (sk.points[a].fixed, sk.points[b].fixed) = (true, true);
            sk.add_constraint(ConstraintKind::PointOnCurve { p, c: rail }, None).unwrap();
        }
        let ok = solve(&mut sk).ok();
        assert_eq!(ok, want.is_some(), "{what}");
        if let Some(x) = want {
            let at = sk.points[q].pos;
            assert!(at.dist(on_s(x)) < 1e-5, "{what}: {at:?}");
            assert_eq!(sk.refresh_cut_pieces(), Vec::<String>::new(), "{what}");
            let to = ends_of(&sk, &id)[1];
            assert!(to.dist(on_s(to.x)) < 1e-5, "{what}: {to:?}");
            assert!(if end_held { (to.x - 12.0).abs() < 1e-5 } else { to.x > x - 1e-5 }, "{what}: {to:?}");
        }
    }
}

/// A horizontal line that touches the piece from x = -20 to 12 and starts at y = 11, just below the
/// curve's top at x = 17.3, where the piece doesn't run. The piece's highest place is its end at
/// x = 12, `12 - 12³/900 = 10.08` high, and the line goes there: with the piece as with the same
/// spline released.
#[test]
fn a_line_touches_a_piece_and_not_the_hidden_rest_of_its_curve() {
    let (mut sk, _, source) = projected(s_curve(3, &[-10.0, 5.0], |p| p));
    let id = cut(&mut sk, source, (on_s(-20.0), 0.2), (on_s(12.0), 0.7));
    let piece = sk.curve_index(&id).unwrap();
    for p in [sk.curves[piece].kind.ends().unwrap().0, sk.curves[piece].kind.ends().unwrap().1] {
        sk.points[p].fixed = true;
    }
    let line = sk.add_line(Vec2::new(-40.0, 11.0), Vec2::new(40.0, 11.0), None, None, None).unwrap();
    let line_id = sk.curves[line].id.clone();
    sk.add_constraint(ConstraintKind::Horizontal { l: line }, None).unwrap();
    sk.add_constraint(ConstraintKind::Tangent { a: line, b: piece }, None).unwrap();
    let mut released = sk.clone();
    released.release_cut_piece(piece);
    for p in released.curves[piece].kind.point_ids() {
        released.points[p].fixed = true;
    }
    for (what, sk) in [("piece", &mut sk), ("released", &mut released)] {
        assert!(solve(sk).ok(), "{what}");
        let [a, b] = ends_of(sk, &line_id);
        assert!((a.y - 10.08).abs() < 1e-6 && (b.y - 10.08).abs() < 1e-6, "{what}: {a:?} {b:?}");
    }
}

/// The curve x = 40s² - 10, y = 40s³ - 10s with s from -1 to 1 crosses itself at the origin, at
/// s = ±1/2, where it runs along (-2, 1) and then along (2, 1). A piece ends there, of the first
/// pass or of the second, and a line from that end tangent to the piece runs as that pass does.
#[test]
fn a_tangent_at_the_end_of_a_piece_reads_its_own_pass_of_a_curve_that_crosses_itself() {
    let third = 10.0 / 3.0;
    let ctrl = [[30.0, -30.0], [30.0 - 16.0 * third, 13.0 * third], [30.0 - 16.0 * third, -13.0 * third], [30.0, 30.0]];
    for (what, start, share, along) in [
        ("first pass", Vec2::new(30.0, -30.0), [0.0, 0.3], Vec2::new(-2.0, 1.0)),
        ("second pass", Vec2::new(30.0, 30.0), [1.0, 0.7], Vec2::new(2.0, 1.0)),
    ] {
        let nurbs = crate::Nurbs { knots: [0.0; 4].into_iter().chain([1.0; 4]).collect(), weights: Vec::new() };
        let pts = ctrl.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        let (mut sk, _, source) = projected(LinkGeom::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs) });
        let id = cut(&mut sk, source, (start, share[0]), (Vec2::ZERO, share[1]));
        let piece = sk.curve_index(&id).unwrap();
        let (_, end) = sk.curves[piece].kind.ends().unwrap();
        sk.points[end].fixed = true;
        let far = sk.add_point(Vec2::new(-10.0, 1.0), None).unwrap();
        let line = sk.add_line_pts(end, far, None).unwrap();
        sk.add_constraint(ConstraintKind::Tangent { a: line, b: piece }, None).unwrap();
        assert!(solve(&mut sk).ok(), "{what}");
        let to = sk.points[far].pos;
        assert!(to.len() > 1.0 && (to.cross(along) / to.len()).abs() < 1e-6, "{what}: {to:?}");
    }
}

/// Ten pieces of a projected spline of 200 control points, each from one shared end to the next. A
/// refresh where nothing moved, and an update of the link to the same curve, measure no length. Each
/// step of a drag of one shared end measures the curve once and the four ends of the two pieces
/// that meet there, not all twenty. The time of a hundred steps is printed.
#[test]
fn dragging_one_end_of_ten_pieces_of_a_long_spline_measures_two_of_them() {
    use crate::cut_piece::measured;
    let inner: Vec<f64> = (1..197).map(|i| f64::from(i) * 60.0 / 197.0 - 30.0).collect();
    let geom = s_curve(3, &inner, |p| p);
    let (mut sk, link, source) = projected(geom.clone());
    assert_eq!(sk.curves[source].kind.point_ids().len(), 200);
    let xs: Vec<f64> = (0..=10).map(|k| f64::from(k) * 6.0 - 30.0).collect();
    let ends: Vec<usize> = xs.iter().map(|x| sk.add_point(on_s(*x), None).unwrap()).collect();
    for (k, pair) in ends.windows(2).enumerate() {
        sk.add_cut_piece(source, [pair[0], pair[1]], [k as f64 / 10.0, (k + 1) as f64 / 10.0]).unwrap();
    }
    assert_refreshed(&sk, "cut");
    measured::taken();
    assert_eq!(sk.refresh_cut_pieces(), Vec::<String>::new());
    assert_eq!(measured::taken(), 0, "nothing moved");
    let was = sk.clone();
    sk.update_link_detail(&link, &[geom]).unwrap();
    assert_eq!(measured::taken(), 0, "the same curve");
    assert_eq!((&sk.points, &sk.curves), (&was.points, &was.curves));
    let t = solidcraft_testkit::CpuClock::start();
    for step in 1..=100 {
        let before: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
        sk.points[ends[5]].pos = on_s(f64::from(step) * 0.05);
        assert!(!sk.cut_pieces_met(&before, &[]), "step {step}");
        assert_eq!(sk.refresh_cut_pieces(), Vec::<String>::new(), "step {step}");
        assert!(measured::taken() <= 5, "step {step}");
    }
    let ms = t.elapsed().as_millis();
    eprintln!("ten pieces of a 200 point spline: {ms} ms for 100 steps");
    for (k, (ci, _)) in sk.cut_splines().into_iter().enumerate() {
        let piece = sk.curves[ci].id.clone();
        let (from, to) = (if k == 5 { 5.0 } else { xs[k] }, if k == 4 { 5.0 } else { xs[k + 1] });
        let at = along(&sk, &piece);
        assert!(at[0].dist(on_s(from)) < 1e-9 && at[16].dist(on_s(to)) < 1e-9, "{piece}: {at:?}");
        assert!(at.iter().all(|p| p.dist(on_s(p.x)) < 1e-9), "{piece}: {at:?}");
    }
}

/// A control point spline as a projection of another sketch's spline reads it.
fn control_spline(points: &[[f64; 2]]) -> LinkGeom {
    LinkGeom::Spline { pts: points.iter().map(|p| Vec2::new(p[0], p[1])).collect(), control: true, degree: 3, periodic: false, nurbs: None }
}

/// Ids for the points of the spline `geom`: `p1`, `p2` and so on, a closed one by fit points with its
/// first again at the end.
fn point_ids(geom: &LinkGeom) -> Vec<String> {
    let LinkGeom::Spline { pts, .. } = geom else { panic!("{geom:?}") };
    let mut ids: Vec<String> = (1..=pts.len()).map(|i| format!("p{i}")).collect();
    if pts.first() == pts.last() {
        *ids.last_mut().unwrap() = "p1".into();
    }
    ids
}

/// Says that the source of the only link runs through the points `ids` in the next reading.
fn note(sk: &mut Sketch, ids: &[String], closed: bool) {
    let link = sk.links[0].id.clone();
    sk.note_source_order(&link, Some(crate::SourceOrder { points: ids.to_vec(), closed, replaced: vec![0] }));
}

/// `geom` as it reads once its source is reversed: the curves in the other order, each from its other
/// end.
fn read_reversed(geom: &[LinkGeom]) -> Vec<LinkGeom> {
    let turned = |g: &LinkGeom| match g.clone() {
        LinkGeom::Spline { mut pts, control, degree, periodic, nurbs } => {
            pts.reverse();
            LinkGeom::Spline { pts, control, degree, periodic, nurbs: nurbs.map(|n| n.reversed()) }
        }
        other => panic!("{other:?}"),
    };
    geom.iter().rev().map(turned).collect()
}

fn shifted(geom: &[LinkGeom], by: Vec2) -> Vec<LinkGeom> {
    let shift = |g: &LinkGeom| match g.clone() {
        LinkGeom::Spline { pts, control, degree, periodic, nurbs } => {
            LinkGeom::Spline { pts: pts.iter().map(|p| *p + by).collect(), control, degree, periodic, nurbs }
        }
        other => panic!("{other:?}"),
    };
    geom.iter().map(shift).collect()
}

/// A piece is the same stretch of a source that is reversed, and goes along when that is moved by
/// (1, 2) too, in one update or in the next. All else goes by the start of the source, which is its
/// other end then. Of splines by fit points and by control points, open and closed, with a piece that
/// runs backwards and, on a closed one, one that runs over its start. Told by the ids of the points of
/// the source, and by the shapes where those are not known. The shares are measured to about 1e-8 of a
/// length of 60 to 100 mm for each of a few spans, so within 1e-5.
#[test]
fn a_piece_is_the_same_stretch_of_a_source_that_is_reversed_and_moved() {
    let kinds = [
        ("open", fit(&[[-30.0, 0.0], [-20.0, 16.0], [30.0, 0.0]])),
        ("closed", fit(&[[20.0, 0.0], [5.0, 12.0], [-20.0, 0.0], [0.0, -10.0], [20.0, 0.0]])),
        ("open, control points", control_spline(&[[-30.0, 0.0], [-25.0, 20.0], [0.0, 12.0], [10.0, 20.0], [30.0, 0.0]])),
        ("closed, control points", control_spline(&[[20.0, 0.0], [12.0, 18.0], [-10.0, 9.0], [-20.0, -4.0], [3.0, -12.0], [20.0, 0.0]])),
    ];
    for ((kind, geom), by_ids) in kinds.into_iter().flat_map(|kind| [(kind.clone(), true), (kind, false)]) {
        let what = format!("{kind}, by {}", if by_ids { "ids" } else { "shape" });
        let (closed, ids) = (kind.starts_with("closed"), point_ids(&geom));
        let back: Vec<String> = ids.iter().rev().cloned().collect();
        let say = |sk: &mut Sketch, ids: &[String]| {
            if by_ids {
                note(sk, ids, closed);
            }
        };
        let (mut sk, link, source) = projected(geom.clone());
        say(&mut sk, &ids);
        let place = |sk: &Sketch, share: f64| (crate::solver::point_along(sk, source, share.rem_euclid(1.0)).unwrap(), share);
        let mut spans = vec![[0.2, 0.6], [0.9, 0.5]];
        if closed {
            spans.push([0.8, 1.3]);
        }
        let pieces: Vec<String> = spans
            .iter()
            .map(|[a, b]| {
                let (from, to) = (place(&sk, *a), place(&sk, *b));
                cut(&mut sk, source, from, to)
            })
            .collect();
        assert_refreshed(&sk, &what);
        let before: Vec<Vec<Vec2>> = pieces.iter().map(|id| along(&sk, id)).collect();
        let is_at = |sk: &Sketch, by: Vec2, step: &str| {
            for (id, before) in pieces.iter().zip(&before) {
                assert!(sk.curves[sk.curve_index(id).unwrap()].cut_from.is_some(), "{what}, {step}: {id} is live");
                let miss = along(sk, id).iter().zip(before).map(|(p, q)| p.dist(*q + by)).fold(0.0, f64::max);
                assert!(miss < 1e-5, "{what}, {step}: {id} is {miss} off");
            }
            assert_refreshed(sk, &what);
        };
        let (drawn, by) = ([geom], Vec2::new(1.0, 2.0));
        let reversed = read_reversed(&drawn);
        let mut both = sk.clone();
        say(&mut both, &back);
        both.update_link_detail(&link, &shifted(&reversed, by)).unwrap();
        is_at(&both, by, "reversed and moved");
        say(&mut sk, &back);
        sk.update_link_detail(&link, &reversed).unwrap();
        is_at(&sk, Vec2::ZERO, "reversed");
        sk.update_link_detail(&link, &shifted(&reversed, by)).unwrap();
        is_at(&sk, by, "reversed, then moved");
        say(&mut sk, &ids);
        sk.update_link_detail(&link, &drawn).unwrap();
        is_at(&sk, Vec2::ZERO, "back");
    }
}

/// A source with one end moved past the other is not reversed: a piece at its start stays there with
/// the line on it, and one at its end goes along with that. Where the start moves too, nothing tells
/// which way it runs, so the pieces are released where they were, and named.
#[test]
fn a_piece_keeps_its_end_of_a_source_whose_other_end_moves_past_it() {
    let cases: [(&[[f64; 2]], [f64; 2]); 2] =
        [(&[[10.0, 0.0], [20.0, 16.0], [45.0, 14.0], [70.0, 0.0]], [0.0, 30.0]), (&[[-30.0, 0.0], [0.0, 14.0], [30.0, 0.0]], [-35.0, 30.0])];
    for (drawn, to) in cases {
        let (mut sk, link, curve) = projected(fit(drawn));
        let source = sk.curves[curve].id.clone();
        let place = |share: f64| (crate::solver::point_along(&sk, curve, share).unwrap(), share);
        let (whole, inner, last) = ([place(0.0), place(1.0)], place(0.4), place(0.7));
        let first = cut(&mut sk, curve, whole[0], inner);
        let end = cut(&mut sk, curve, last, whole[1]);
        let before = [&first, &end].map(|id| along(&sk, id));
        let mut fresh = drawn.to_vec();
        *fresh.last_mut().unwrap() = to;
        let mut moved = sk.clone();
        let update = moved.update_link_detail(&link, &[fit(&fresh)]).unwrap();
        assert!(update.dropped.is_empty() && update.released.is_empty(), "{update:?}");
        let at = |id: &str, share: f64| {
            let source = moved.curve_index(&source).unwrap();
            let [start, end] = ends_of(&moved, id);
            (start, end, crate::solver::point_along(&moved, source, share).unwrap())
        };
        // The shares are those of the exact length. `point_along` measures 64 chords to a span, which
        // is up to 0.0015 mm off here; the other part of the curve is tens of mm away.
        let (start, stop, want) = at(&first, 0.4);
        assert!(start.dist(whole[0].0) < 1e-6 && stop.dist(want) < 2e-3, "{start:?} {stop:?}");
        let (start, stop, want) = at(&end, 0.7);
        assert!(start.dist(want) < 2e-3 && stop.dist(Vec2::new(to[0], to[1])) < 1e-6, "{start:?} {stop:?}");
        assert_refreshed(&moved, "one end moved");
        fresh[0][0] += 3.0;
        let update = sk.update_link_detail(&link, &[fit(&fresh)]).unwrap();
        assert_eq!(update.released, [first.clone(), end.clone()]);
        for (id, before) in [&first, &end].into_iter().zip(&before) {
            let miss = along(&sk, id).iter().zip(before).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
            assert!(miss < 1e-6, "{id} is {miss} off");
        }
    }
}

/// Three pieces of a closed spline that is opened at its start: one over the start, which the open one
/// has no stretch for, one that shares the end (0, 10) with it, and one apart from both. The first is
/// released, and with it the second, which would take the shared end along and leave the first with
/// the inside of its old shape: both are as they were. The third follows.
#[test]
fn a_piece_that_shares_an_end_with_one_that_has_no_place_is_released_with_it() {
    let ring = [[20.0, 0.0], [0.0, 10.0], [-20.0, 0.0], [0.0, -10.0], [20.0, 0.0]];
    let (mut sk, link, source) = projected(fit(&ring));
    let ends = [[0.0, -10.0], [0.0, 10.0], [-20.0, 0.0]].map(|[x, y]| sk.add_point(Vec2::new(x, y), None).unwrap());
    let [over, beside] = [([ends[0], ends[1]], [0.75, 1.25]), ([ends[1], ends[2]], [0.25, 0.5])].map(|(ends, span)| {
        let ci = sk.add_cut_piece(source, ends, span).unwrap();
        sk.curves[ci].id.clone()
    });
    let [from, to] = [0.6, 0.7].map(|share| (crate::solver::point_along(&sk, source, share).unwrap(), share));
    let apart = cut(&mut sk, source, from, to);
    let was = sk.clone();
    let update = sk.update_link_detail(&link, &[fit(&ring[..4])]).unwrap();
    assert_eq!(update.released, [over.clone(), beside.clone()]);
    for id in [&over, &beside] {
        assert_eq!((along(&sk, id), ends_of(&sk, id)), (along(&was, id), ends_of(&was, id)), "{id} is as it was");
    }
    assert!(ends_of(&sk, &apart)[0].dist(from.0) > 0.1, "the last one follows");
    assert!(sk.curves[sk.curve_index(&apart).unwrap()].cut_from.is_some());
    assert_refreshed(&sk, "opened");
}

/// A piece of a figure eight with equal loops stays on its loop when the source is moved, reversed, or
/// both: the eight goes round neither way, and one drawn from its crossing is its own reversal after
/// half a turn. So does a piece of an open source that is reversed and moved by its own length, which
/// puts one end back where it was.
#[test]
fn a_piece_stays_on_its_loop_of_a_figure_eight_and_on_a_source_moved_by_its_length() {
    let crossing = [[0.0, 0.0], [20.0, 10.0], [40.0, 0.0], [20.0, -10.0], [0.0, 0.0], [-20.0, 10.0], [-40.0, 0.0], [-20.0, -10.0], [0.0, 0.0]];
    let tip = [[40.0, 0.0], [20.0, -10.0], [-20.0, 10.0], [-40.0, 0.0], [-20.0, -10.0], [20.0, 10.0], [40.0, 0.0]];
    let bent = [[10.0, 0.0], [20.0, 16.0], [45.0, 14.0], [70.0, 0.0]];
    let some = [[0.0, 0.0], [7.3, -11.9], [-31.7, 0.1], [100.0, 63.3]];
    let cases = [("crossing", fit(&crossing), &some[..]), ("tip", fit(&tip), &some[..]), ("open", fit(&bent), &[[-60.0, 0.0], [60.0, 0.0]][..])];
    for (what, geom, moves) in cases {
        let (mut sk, link, curve) = projected(geom.clone());
        let place = |share: f64| (crate::solver::point_along(&sk, curve, share).unwrap(), share);
        let (from, to) = (place(0.1), place(0.3));
        let piece = cut(&mut sk, curve, from, to);
        let before = along(&sk, &piece);
        for by in moves {
            let by = Vec2::new(by[0], by[1]);
            let drawn = [geom.clone()];
            for (way, fresh) in [("moved", shifted(&drawn, by)), ("reversed", shifted(&read_reversed(&drawn), by))] {
                let mut now = sk.clone();
                let update = now.update_link_detail(&link, &fresh).unwrap();
                assert!(update.released.is_empty(), "{what}, {way} by {by:?}: {update:?}");
                let miss = along(&now, &piece).iter().zip(&before).map(|(p, q)| p.dist(*q + by)).fold(0.0, f64::max);
                assert!(miss < 1e-5, "{what}, {way} by {by:?}: {miss} off");
            }
        }
    }
}

/// A spline with tangent handles reads as one curve per span, in the order it runs. Reversed, each
/// curve of the projection is the span from the other end, as in 0.74.0. A piece can't go with a curve
/// that is another part of the source now: it is released where it was, and named. Moved, it goes along.
#[test]
fn a_piece_of_a_spline_with_handles_is_released_in_place_when_that_is_reversed() {
    let chain = [
        control_spline(&[[-30.0, 0.0], [-28.0, 8.0], [-25.0, 14.0], [-20.0, 16.0]]),
        control_spline(&[[-20.0, 16.0], [-10.0, 20.0], [20.0, 9.0], [30.0, 0.0]]),
    ];
    let ids = ["p1", "p2", "p3"].map(String::from);
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, sketch_curve("s1"), &chain).unwrap();
    note(&mut sk, &ids, false);
    let first = sk.link_curves(&link)[0];
    let source = sk.curves[first].id.clone();
    let place = |share: f64| (crate::solver::point_along(&sk, first, share).unwrap(), share);
    let (from, to) = (place(0.2), place(0.6));
    let piece = cut(&mut sk, first, from, to);
    let before = along(&sk, &piece);
    let miss = |sk: &Sketch, by: Vec2| along(sk, &piece).iter().zip(&before).map(|(p, q)| p.dist(*q + by)).fold(0.0, f64::max);
    let up = Vec2::new(0.0, 5.0);
    let mut moved = sk.clone();
    let update = moved.update_link_detail(&link, &shifted(&chain, up)).unwrap();
    assert!(update.released.is_empty() && miss(&moved, up) < 1e-5, "{update:?}");
    note(&mut sk, &ids.iter().rev().cloned().collect::<Vec<_>>(), false);
    let update = sk.update_link_detail(&link, &read_reversed(&chain)).unwrap();
    assert_eq!(update.released, std::slice::from_ref(&piece));
    assert_eq!(ends_of(&sk, &source), [Vec2::new(30.0, 0.0), Vec2::new(-20.0, 16.0)]);
    assert!(miss(&sk, Vec2::ZERO) < 1e-9);
    assert_refreshed(&sk, "reversed");
}

/// A source that is mirrored (the plane of a sketch flipped) or turned half round runs as it did, so
/// a piece goes to the image of the stretch it was, and so does a line on the start of the curve:
/// both are the images of those of the source left where it was, with as many points or one more. An
/// arch that is mirrored and an S that is turned are the reversed curve, point for point, but the ids
/// of the points say that they weren't reversed.
#[test]
fn a_piece_goes_with_a_source_that_is_mirrored_or_turned() {
    let more = |points: &[[f64; 2]], at: usize, p: [f64; 2]| {
        let mut points = points.to_vec();
        points.insert(at, p);
        points
    };
    let hill = [[-30.0, 0.0], [-20.0, 16.0], [30.0, 0.0]];
    let ring = [[20.0, 0.0], [5.0, 12.0], [-20.0, 0.0], [0.0, -10.0], [20.0, 0.0]];
    let ess = [[-30.0, 0.0], [-15.0, 10.0], [0.0, 0.0], [15.0, -10.0], [30.0, 0.0]];
    let cases = [
        ("hill", hill.to_vec(), more(&hill, 2, [0.0, 11.0])),
        ("ring", ring.to_vec(), more(&ring, 3, [-14.0, -7.0])),
        ("arch", ARCH.to_vec(), more(&ARCH, 1, [-15.0, 9.0])),
        ("S", ess.to_vec(), more(&ess, 2, [-7.0, 6.0])),
    ];
    for (what, drawn, refined) in cases {
        let (mut sk, link, curve) = projected(fit(&drawn));
        let closed = drawn.first() == drawn.last();
        let ids = point_ids(&fit(&drawn));
        let mut one_more = ids.clone();
        one_more.insert(refined.iter().position(|p| !drawn.contains(p)).unwrap(), "p9".into());
        note(&mut sk, &ids, closed);
        let source = sk.curves[curve].id.clone();
        let place = |share: f64| (crate::solver::point_along(&sk, curve, share).unwrap(), share);
        let (from, to) = (place(0.1), place(0.4));
        let piece = cut(&mut sk, curve, from, to);
        let start = sk.curves[sk.curve_index(&source).unwrap()].kind.point_ids()[0];
        let far = sk.add_point(Vec2::new(0.0, -50.0), None).unwrap();
        let line = sk.add_line_pts(start, far, None).unwrap();
        let line = sk.curves[line].id.clone();
        for (points, fresh, ids) in [("as many points", &drawn, &ids), ("a point more", &refined, &one_more)] {
            let mut stays = sk.clone();
            note(&mut stays, ids, closed);
            stays.update_link_detail(&link, &[fit(fresh)]).unwrap();
            for (way, image) in [("mirrored", [-1.0, 1.0]), ("turned", [-1.0, -1.0])] {
                let of = |p: Vec2| Vec2::new(p.x * image[0], p.y * image[1]);
                let what = format!("{what}, {way}, {points}");
                let fresh: Vec<[f64; 2]> = fresh.iter().map(|p| [p[0] * image[0], p[1] * image[1]]).collect();
                let mut goes = sk.clone();
                note(&mut goes, ids, closed);
                let update = goes.update_link_detail(&link, &[fit(&fresh)]).unwrap();
                assert!(update.dropped.is_empty() && update.released.is_empty(), "{what}: {update:?}");
                let want: Vec<Vec2> = along(&stays, &piece).into_iter().map(of).collect();
                let miss = along(&goes, &piece).iter().zip(&want).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
                assert!(miss < 1e-5, "{what}: {miss} off");
                // With another number of points a line on an end goes by place, but for a closed
                // spline, which has the one end.
                let by_place = points == "a point more" && !closed;
                let want = if by_place { ends_of(&stays, &line)[0] } else { of(ends_of(&stays, &line)[0]) };
                assert!(ends_of(&goes, &line)[0].dist(want) < 1e-9, "{what}");
                assert_refreshed(&goes, &what);
            }
        }
    }
}

/// The hill over (-20, 16) with a piece from its start to x = 5, its plane flipped and then its inner
/// point moved: each reading is compared with the sketch as it was first, as an edit of the source
/// doesn't store this one. The curve starts at (30, 0) then, and so does the piece, wherever the point
/// is and in whichever order the spline was drawn. The shapes alone don't tell with the point from
/// y = 9.5 to -0.4: without the ids, or with ids that stand for other points now, the piece is released
/// where it was, and named, and it is never put on another part.
#[test]
fn a_piece_goes_with_a_flipped_source_that_is_reshaped_or_is_released_in_place() {
    let hill = [[-30.0, 0.0], [-20.0, 16.0], [30.0, 0.0]];
    let ids = ["p1", "p2", "p3"].map(String::from);
    let other = crate::SourceOrder { points: ids.to_vec(), closed: false, replaced: vec![1] };
    for drawn_back in [false, true] {
        let (points, start): (Vec<[f64; 2]>, f64) = if drawn_back { (hill.iter().rev().copied().collect(), 1.0) } else { (hill.to_vec(), -1.0) };
        let (mut sk, link, curve) = projected(fit(&points));
        note(&mut sk, &ids, false);
        let share = if drawn_back { 1.0 - 0.609309 } else { 0.609309 };
        let place = |share: f64| (crate::solver::point_along(&sk, curve, share).unwrap(), share);
        let (from, to) = (place(if drawn_back { 1.0 } else { 0.0 }), place(share));
        assert!(to.0.dist(Vec2::new(5.0, 14.988)) < 0.01, "{to:?}");
        let piece = cut(&mut sk, curve, from, to);
        let before = along(&sk, &piece);
        let saved: Sketch = serde_json::from_str(&serde_json::to_string(&sk).unwrap()).unwrap();
        assert_eq!(saved, sk);
        for (y, cut_at) in [
            (16.0, Some([-5.0, 14.988])),
            (10.0, None),
            (9.5, None),
            (8.0, Some([-6.221, 9.215])),
            (0.0, Some([-6.559, 0.0])),
            (-0.4, None),
            (-8.0, Some([-6.221, -9.215])),
            (-16.0, Some([-5.0, -14.988])),
        ] {
            let fresh: Vec<[f64; 2]> = points.iter().map(|p| [-p[0], if p[1] == 0.0 { 0.0 } else { y }]).collect();
            let what = format!("starts at x = {}, point at {y}", 30.0 * start);
            for from_file in [false, true] {
                let mut now = if from_file { saved.clone() } else { sk.clone() };
                note(&mut now, &ids, false);
                let update = now.update_link_detail(&link, &[fit(&fresh)]).unwrap();
                assert!(update.released.is_empty(), "{what}: {update:?}");
                let at = along(&now, &piece);
                assert!(at[0].dist(Vec2::new(30.0, 0.0)) < 1e-9, "{what}: {at:?}");
                if let Some([x, y]) = cut_at {
                    assert!(at[16].dist(Vec2::new(x, y)) < 0.01, "{what}: {at:?}");
                }
                assert_refreshed(&now, &what);
            }
            for order in [None, Some(other.clone())] {
                let mut now = sk.clone();
                now.note_source_order(&link, order);
                let update = now.update_link_detail(&link, &[fit(&fresh)]).unwrap();
                let told = !(-0.5..=9.75).contains(&y);
                assert_eq!(update.released, if told { Vec::new() } else { vec![piece.clone()] }, "{what}");
                let at = along(&now, &piece);
                let want = if told { Vec2::new(30.0, 0.0) } else { before[0] };
                assert!(at[0].dist(want) < 1e-9, "{what}: {at:?}");
            }
        }
    }
}

/// Which way the points of a spline say it runs: from its ends, or from the points still there where
/// one has gone, and for a closed one from any of them round. A projection of a projection, or a
/// sketch whose contents were replaced, has other numbers with it, and the same ids say nothing.
#[test]
fn the_points_of_a_source_say_whether_it_was_reversed() {
    let order = |points: &str, closed: bool, replaced: &[u32]| crate::SourceOrder {
        points: points.split_whitespace().map(String::from).collect(),
        closed,
        replaced: replaced.to_vec(),
    };
    for (was, now, closed, want) in [
        ("p1 p2 p3", "p1 p2 p3", false, Some(false)),
        ("p1 p2 p3", "p3 p2 p1", false, Some(true)),
        ("p1 p2 p3", "p1 p4 p2 p5 p3", false, Some(false)),
        ("p1 p2 p3", "p3 p1", false, Some(true)),
        ("p1 p2 p3 p4", "p4 p3 p2", false, Some(true)),
        ("p1 p2 p3 p4", "p2 p3", false, Some(false)),
        ("p1 p2 p3", "p2 p7", false, None),
        ("p1 p2 p3", "p7 p8 p9", false, None),
        ("p1 p2 p3 p4 p1", "p1 p4 p3 p2 p1", true, Some(true)),
        ("p1 p2 p3 p4 p1", "p2 p3 p4 p2", true, Some(false)),
        ("p1 p2 p3 p4", "p4 p3 p2 p1", true, Some(true)),
        ("p1 p2 p3 p4", "p3 p4 p1 p2", true, Some(false)),
    ] {
        let (was, now) = (order(was, closed, &[0]), order(now, closed, &[0]));
        assert_eq!(was.turned_to(&now), want, "{was:?} {now:?}");
        for other in [&[1][..], &[0, 0]] {
            let other = crate::SourceOrder { replaced: other.to_vec(), ..now.clone() };
            assert_eq!(was.turned_to(&other), None, "{was:?} {other:?}");
        }
    }
    // The ends of a closed one are neighbours: opened, those it has then say nothing by themselves.
    for (was, now, want) in [
        ("p1 p2 p3 p1", "p1 p2 p3", Some(false)),
        ("p1 p2 p3 p1", "p1 p3 p2", Some(true)),
        ("p1 p2 p3 p1", "p2 p3 p1", Some(false)),
        ("p1 p2 p3 p4", "p3 p2 p1 p4", Some(true)),
        ("p1 p2 p3 p4", "p3 p4 p1 p2", Some(false)),
        ("p1 p2 p3 p4", "p1 p4", None),
    ] {
        let (was, now) = (order(was, true, &[0]), order(now, false, &[0]));
        assert_eq!(was.turned_to(&now), want, "{was:?} {now:?}");
        assert_eq!(now.turned_to(&was), want, "{now:?} {was:?}");
    }
}

/// A spline of its own in a sketch with a projected one. Held to the projected points by two or more
/// of its points, by whatever constraint, it turns round with them when the source is reversed, though
/// its ids stay: they don't count then. They do beside a projection that it has nothing to do with,
/// and where one end only is held.
#[test]
fn the_ids_of_a_spline_count_unless_it_hangs_on_projected_points() {
    let far = [[100.0, 0.0], [110.0, 16.0], [130.0, 4.0]];
    let sketch = || {
        let (mut sk, _, source) = projected(fit(&ARCH));
        let CurveKind::Spline { pts: linked, .. } = sk.curves[source].kind.clone() else { panic!() };
        let own: Vec<usize> = far.iter().map(|p| sk.add_point(Vec2::new(p[0], p[1]), None).unwrap()).collect();
        let kind = CurveKind::Spline { pts: own.clone(), control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        let spline = sk.add_curve(kind, None).unwrap();
        (sk, linked, own, spline)
    };
    let counts = |sk: &Sketch, spline: usize| sk.point_order(&sk.curves[spline].id).is_some();
    let (sk, _, own, spline) = sketch();
    let ids: Vec<String> = own.iter().map(|p| sk.points[*p].id.clone()).collect();
    assert_eq!(sk.point_order(&sk.curves[spline].id).unwrap().points, ids);

    type Tie = fn(&mut Sketch, usize, usize);
    let ties: [(&str, Tie); 5] = [
        ("coincident", |sk, p, q| drop(sk.add_constraint(ConstraintKind::Coincident { p, q }, None).unwrap())),
        ("mirrored", |sk, p, q| {
            let axis = sk.add_line(Vec2::new(60.0, -40.0), Vec2::new(60.0, 40.0), None, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Symmetric { p, q, l: axis }, None).unwrap();
        }),
        ("at the middle", |sk, p, q| {
            let end = sk.add_point(Vec2::new(200.0, 0.0), None).unwrap();
            let line = sk.add_line_pts(q, end, None).unwrap();
            sk.add_constraint(ConstraintKind::Midpoint { p, l: line }, None).unwrap();
        }),
        ("through a third point", |sk, p, q| {
            let between = sk.add_point(Vec2::new(50.0, 50.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: between, q }, None).unwrap();
            sk.add_constraint(ConstraintKind::HorizontalPoints { p, q: between }, None).unwrap();
        }),
        ("at a distance", |sk, p, q| drop(sk.add_constraint(ConstraintKind::DistanceX { p: q, q: p, value: 120.0 }, None).unwrap())),
    ];
    for (what, tie) in ties {
        let (mut sk, linked, own, spline) = sketch();
        tie(&mut sk, own[0], linked[0]);
        assert!(counts(&sk, spline), "one end {what}");
        tie(&mut sk, own[2], linked[2]);
        assert!(!counts(&sk, spline), "both ends {what}");
    }

    // Drawn through the projected points themselves.
    let (mut sk, linked, _, _) = sketch();
    let kind = CurveKind::Spline { pts: linked, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
    let through = sk.add_curve(kind, None).unwrap();
    assert!(!counts(&sk, through));
}

/// Twelve points round a circle of radius 20, with a piece over the quarter from the fourth to the
/// seventh. Without the first point the spline starts a twelfth of the way on, and reversed as well it
/// runs from there the other way. The piece stays on its quarter, but for what the point less does to
/// the shape, 0.2 mm by calculation, where a twelfth of the way is 10. By control points nothing tells
/// where the start was, once its point is gone: the piece is released where it is.
#[test]
fn a_piece_of_a_closed_source_stays_when_the_point_it_starts_at_goes() {
    let far = 300.0_f64.sqrt();
    let quarter = [[20.0, 0.0], [far, 10.0], [10.0, far]];
    let turned = |[x, y]: [f64; 2], times: usize| (0..times).fold([x, y], |[x, y], _| [-y, x]);
    let points: Vec<[f64; 2]> = (0..12).map(|i| turned(quarter[i % 3], i / 3)).collect();
    let ring = |points: &[[f64; 2]], control: bool| {
        let mut points = points.to_vec();
        points.push(points[0]);
        if control { control_spline(&points) } else { fit(&points) }
    };
    for control in [false, true] {
        let geom = ring(&points, control);
        let ids = point_ids(&geom);
        let (mut sk, link, curve) = projected(geom);
        note(&mut sk, &ids, true);
        let place = |share: f64| (crate::solver::point_along(&sk, curve, share).unwrap(), share);
        let (from, to) = (place(3.0 / 12.0), place(6.0 / 12.0));
        let piece = cut(&mut sk, curve, from, to);
        let before = along(&sk, &piece);
        for reversed in [false, true] {
            let (mut fewer, mut left) = (points[1..].to_vec(), ids[1..12].to_vec());
            if reversed {
                fewer.reverse();
                left.reverse();
            }
            left.push(left[0].clone());
            let what = format!("control {control}, reversed {reversed}");
            let mut now = sk.clone();
            note(&mut now, &left, true);
            let update = now.update_link_detail(&link, &[ring(&fewer, control)]).unwrap();
            assert_eq!(update.released, if control { vec![piece.clone()] } else { Vec::new() }, "{what}");
            let miss = along(&now, &piece).iter().zip(&before).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
            assert!(miss < if control { 1e-9 } else { 1.0 }, "{what}: {miss} off");
        }
    }
}

/// The ids of a spline drawn in the sketch, in its order. One that ends where it starts is closed, and
/// has one id there, the same whichever way it runs, whether one point lies there or two. A periodic
/// one by control points is projected as an open spline from the first to the last, so it counts as
/// open.
#[test]
fn a_closed_spline_has_one_id_where_it_starts_and_ends() {
    let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|p| Vec2::new(p[0], p[1]));
    let order = |twice: bool, loop_of_controls: bool, reversed: bool| {
        let mut sk = Sketch::new();
        let mut pts: Vec<usize> = square.iter().map(|p| sk.add_point(*p, None).unwrap()).collect();
        if !loop_of_controls {
            pts.push(if twice { sk.add_point(square[0], None).unwrap() } else { pts[0] });
        }
        if reversed {
            pts.reverse();
        }
        let kind = CurveKind::Spline { pts, control: loop_of_controls, degree: 3, periodic: true, nurbs: None, handles: Vec::new() };
        let spline = sk.add_curve(kind, None).unwrap();
        sk.point_order(&sk.curves[spline].id).unwrap()
    };
    for twice in [false, true] {
        let (was, now) = (order(twice, false, false), order(twice, false, true));
        assert!(was.closed && now.closed);
        assert_eq!(was.points, ["p1", "p2", "p3", "p4", "p1"]);
        assert_eq!(now.points, ["p1", "p4", "p3", "p2", "p1"]);
        assert_eq!(was.turned_to(&now), Some(true));
    }
    let (was, now) = (order(false, true, false), order(false, true, true));
    assert!(!was.closed && !now.closed);
    assert_eq!(was.points, ["p1", "p2", "p3", "p4"]);
    assert_eq!(was.turned_to(&now), Some(true));
}

/// A release that keeps `cut_order` without knowing it can store the projection again from a source
/// that was reversed: the record is of the curve as it was, so it says nothing, and the shapes tell. The
/// piece stays on its part when the source is then moved. Moved with its link, the piece is a stretch
/// of the moved curve, and the record is of that.
#[test]
fn what_a_piece_keeps_of_its_source_holds_for_the_curve_it_was_taken_from() {
    let hill = [fit(&[[-30.0, 0.0], [-20.0, 16.0], [30.0, 0.0]])];
    let ids = ["p1", "p2", "p3"].map(String::from);
    let back: Vec<String> = ids.iter().rev().cloned().collect();
    let (mut sk, link, curve) = projected(hill[0].clone());
    note(&mut sk, &ids, false);
    let place = |share: f64| (crate::solver::point_along(&sk, curve, share).unwrap(), share);
    let (from, to) = (place(0.1), place(0.4));
    let piece = cut(&mut sk, curve, from, to);
    let before = along(&sk, &piece);
    let near = |sk: &Sketch, to: &dyn Fn(Vec2) -> Vec2| {
        let miss = along(sk, &piece).iter().zip(&before).map(|(p, q)| p.dist(to(*q))).fold(0.0, f64::max);
        assert!(miss < 1e-5, "{miss} off");
        assert_refreshed(sk, "moved");
    };
    let by = Vec2::new(1.0, 2.0);
    let mut stored = sk.clone();
    note(&mut stored, &back, false);
    stored.update_link_detail(&link, &read_reversed(&hill)).unwrap();
    let ci = stored.curve_index(&piece).unwrap();
    stored.curves[ci].cut_order.clone_from(&sk.curves[ci].cut_order);
    note(&mut stored, &back, false);
    stored.update_link_detail(&link, &shifted(&read_reversed(&hill), by)).unwrap();
    near(&stored, &|p| p + by);
    // A quarter turn about the origin, and then the source reversed.
    let turn = |p: Vec2| Vec2::new(-p.y, p.x);
    sk.move_link_points(&link, turn);
    sk.refresh_cut_pieces();
    near(&sk, &turn);
    assert!(sk.order_of_pieces(curve).is_some());
    let turned = [fit(&[[0.0, 30.0], [-16.0, -20.0], [0.0, -30.0]])];
    note(&mut sk, &back, false);
    let update = sk.update_link_detail(&link, &turned).unwrap();
    assert!(update.released.is_empty(), "{update:?}");
    near(&sk, &turn);
}

/// Repair Link to the same spline 40 higher, drawn the same way or the other way: the piece is the
/// same stretch of it, 40 higher. The S curve is the same after half a turn, so only its ends tell
/// which way it is drawn. With another number of points the picked spline is a new curve
/// ([`Sketch::relink`]): the piece stays where it was, an ordinary spline, and the update names it.
#[test]
fn a_piece_stays_on_its_part_when_its_link_is_repaired_to_a_spline_drawn_the_other_way() {
    let same = |p: Vec2| p;
    let cases = [
        ("S curve", s_curve(3, &[], same), s_curve(3, &[], same)),
        ("S curve, a knot more", s_curve(3, &[], same), s_curve(3, &[5.0], same)),
        ("hill", fit(&[[-30.0, 0.0], [-20.0, 16.0], [30.0, 0.0]]), fit(&[[-30.0, 0.0], [-20.0, 16.0], [30.0, 0.0]])),
    ];
    for (what, source, fresh) in cases {
        let one_way = shifted(&[fresh], Vec2::new(0.0, 40.0));
        for (way, fresh) in [("the same way", one_way.clone()), ("the other way", read_reversed(&one_way))] {
            let (mut sk, link, curve) = projected(source.clone());
            let place = |share: f64| (crate::solver::point_along(&sk, curve, share).unwrap(), share);
            let (from, to) = (place(0.1), place(0.4));
            let piece = cut(&mut sk, curve, from, to);
            let before = along(&sk, &piece);
            sk.links[0].source = sketch_curve("s2");
            let update = sk.relink(&link, &fresh, &[]).unwrap();
            let released = what == "S curve, a knot more";
            assert_eq!(update.released, if released { vec![piece.clone()] } else { Vec::new() }, "{what}, {way}");
            let up = Vec2::new(0.0, if released { 0.0 } else { 40.0 });
            let miss = along(&sk, &piece).iter().zip(&before).map(|(p, q)| p.dist(*q + up)).fold(0.0, f64::max);
            assert!(miss < 1e-5, "{what}, {way}: {miss} off");
            assert_refreshed(&sk, what);
        }
    }
}

/// Two projections in one sketch, both refined with an end moved far. 0.74.0 gave a line on the
/// moved end of the first a free point, `p11`, and so the second's new points were `p13` and `p15`
/// (measured with that release). The first keeps its curve and its end now, and the ids after it
/// are the same: a design that names `p15` gets it.
#[test]
fn a_projection_after_one_that_keeps_its_end_gets_the_ids_it_had_before() {
    let arch = |x: f64| [fit(&ARCH.map(|p| [p[0] + x, p[1]]))];
    let refined = |x: f64| [fit(&[[-30.0, 0.0], [-15.0, 9.0], [0.0, 14.0], [80.0, 30.0]].map(|p| [p[0] + x, p[1]]))];
    let mut saved = Sketch::new();
    let first = saved.add_link(LinkKind::Project, sketch_curve("s1"), &arch(0.0)).unwrap();
    let on = saved.point_index("p3").unwrap();
    let away = saved.add_point(Vec2::new(40.0, -40.0), Some("away")).unwrap();
    saved.add_line_pts(on, away, Some("hang")).unwrap();
    let second = saved.add_link(LinkKind::Project, sketch_curve("s2"), &arch(200.0)).unwrap();
    // `names` are what the design names when the first is updated, then when the second is.
    let made = |names: [&str; 2]| {
        let mut sk = saved.clone();
        for ((link, x), name) in [(&first, 0.0), (&second, 200.0)].into_iter().zip(names) {
            sk.named_outside.0.insert(name.into());
            assert!(sk.update_link_detail(link, &refined(x)).unwrap().rebuilt);
        }
        sk
    };
    let points = |sk: &Sketch, curve: &str| -> Vec<String> {
        sk.curves[sk.curve_index(curve).unwrap()].kind.point_ids().iter().map(|p| sk.points[*p].id.clone()).collect()
    };
    let as_before = made(["s3", "s4"]);
    assert_eq!(points(&as_before, "hang"), ["p11", "away"]);
    let now = made(["p15", "p15"]);
    assert!(now.curve_index("s1").is_some(), "the first keeps its curve");
    assert_eq!(points(&now, "hang"), ["p3", "away"], "and its end");
    for sk in [&as_before, &now] {
        assert_eq!(points(sk, "s4"), ["p4", "p13", "p5", "p15"]);
        assert_eq!(sk.points[sk.point_index("p15").unwrap()].pos, Vec2::new(280.0, 30.0));
    }
}

/// The ids are used up in the order of the points: a line on a fit point that is gone gets the same
/// free point whether the moved start before it is kept or not.
#[test]
fn a_free_point_after_a_kept_end_has_the_id_it_had_before() {
    let mut saved = Sketch::new();
    let link = saved.add_link(LinkKind::Project, sketch_curve("s1"), &[fit(&[[-30.0, 0.0], [-10.0, 30.0], [10.0, -30.0], [30.0, 0.0]])]).unwrap();
    for (at, id) in [([-30.0, 0.0], "on_start"), ([-10.0, 30.0], "on_second")] {
        let on = saved.points.iter().position(|p| p.pos == Vec2::new(at[0], at[1])).unwrap();
        let away = saved.add_point(Vec2::new(at[0], 90.0), Some(&format!("{id}_away"))).unwrap();
        saved.add_line_pts(on, away, Some(id)).unwrap();
    }
    let made = |name: &str| {
        let mut sk = saved.clone();
        sk.named_outside.0.insert(name.into());
        sk.update_link_detail(&link, &[fit(&[[-80.0, 30.0], [10.0, -30.0], [30.0, 0.0]])]).unwrap();
        sk
    };
    let start = |sk: &Sketch, id: &str| {
        let (a, _) = sk.curves[sk.curve_index(id).unwrap()].kind.ends().unwrap();
        (sk.points[a].id.clone(), sk.points[a].pos)
    };
    let (as_before, now) = (made("s2"), made(""));
    assert!(as_before.curve_index("s1").is_none() && now.curve_index("s1").is_some());
    assert_eq!(start(&as_before, "on_start").1, Vec2::new(-30.0, 0.0), "left where it was");
    assert_eq!(start(&now, "on_start").1, Vec2::new(-80.0, 30.0), "on the start");
    assert_eq!(start(&now, "on_second").1, Vec2::new(-10.0, 30.0));
    assert_eq!(start(&now, "on_second"), start(&as_before, "on_second"));
}

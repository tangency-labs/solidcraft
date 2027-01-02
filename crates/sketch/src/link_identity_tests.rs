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
        closed_control_spline: false,
        read_planes: None,
        numbered_piece: false,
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

/// #34064: a projected weighted spline drawn in chords, as a design saved before its spans had
/// rational pieces has it, stays in chords when the link is read again: its control points and
/// weights changed (the curve is kept), and the face changed shape (a notch splits its straight
/// edge, so the link is rebuilt and the new curve takes the old one's id). So do both pieces when
/// the curve itself is split: the halves of the cubic at t = 1/2, by de Casteljau on (w x, w y, w).
/// A projection made now is not in chords.
#[test]
fn a_projected_spline_in_chords_stays_so_when_its_link_is_read_again() {
    let (left, right) = (Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0));
    let spline = |top: f64, weight: f64| LinkGeom::Spline {
        pts: vec![left, Vec2::new(10.0, 14.0), Vec2::new(25.0, top), right],
        control: true,
        degree: 3,
        periodic: false,
        nurbs: Some(crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, weight, 1.0] }),
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &[LinkGeom::Line(right, left), spline(18.0, 2.5)]).unwrap();
    let marked = |sk: &Sketch, id: &str| sk.curves.iter().find(|c| c.id == id).map(|c| c.chords);
    assert_eq!(marked(&sk, "s1"), Some(false));
    let s1 = sk.curve_index("s1").unwrap();
    sk.curves[s1].chords = true;
    assert_eq!(sk.segs(s1).len(), 24);

    sk.update_link(&link, &[LinkGeom::Line(right, left), spline(20.0, 3.0)]).unwrap();
    assert_eq!(marked(&sk, "s1"), Some(true));

    let notch = Vec2::new(20.0, 0.0);
    let now = [LinkGeom::Line(right, notch), LinkGeom::Line(notch, left), spline(20.0, 3.0)];
    assert!(sk.update_link(&link, &now).unwrap());
    assert_eq!(marked(&sk, "s1"), Some(true));
    assert_eq!(sk.exact_segs(sk.curve_index("s1").unwrap()), None);

    let mid = |a: [f64; 3], b: [f64; 3]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, (a[2] + b[2]) / 2.0];
    let whole = [[0.0, 0.0, 1.0], [20.0, 28.0, 2.0], [75.0, 60.0, 3.0], [40.0, 0.0, 1.0]];
    let (ab, bc, cd) = (mid(whole[0], whole[1]), mid(whole[1], whole[2]), mid(whole[2], whole[3]));
    let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
    let top = mid(abc, bcd);
    let piece = |p: [[f64; 3]; 4]| LinkGeom::Spline {
        pts: p.iter().map(|h| Vec2::new(h[0] / h[2], h[1] / h[2])).collect(),
        control: true,
        degree: 3,
        periodic: false,
        nurbs: Some(crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: p.iter().map(|h| h[2]).collect() }),
    };
    let [line_a, line_b, _] = now;
    sk.update_link(&link, &[line_a, line_b, piece([whole[0], ab, abc, top]), piece([top, bcd, cd, whole[3]])]).unwrap();
    let splines: Vec<bool> = sk.curves.iter().filter(|c| matches!(c.kind, CurveKind::Spline { .. })).map(|c| c.chords).collect();
    assert_eq!(splines, [true, true]);
}

/// #34064 (review): a projected spline drawn in chords keeps its mark while its source gives it no
/// weights, equal ones, or makes the edge a conic, and is then in the same 24 chords again once the
/// weights are back: the sketch may have been saved in between. Meanwhile the mark changes nothing:
/// the spline is one exact piece, the same as without the mark. The link is rebuilt each time: a
/// notch splits the straight edge as the weights go, and an edge that becomes a conic is known by
/// its name.
#[test]
fn a_projected_spline_in_chords_stays_so_while_it_has_no_weights() {
    let (left, right) = (Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0));
    let spline = |weights: Option<Vec<f64>>| LinkGeom::Spline {
        pts: vec![left, Vec2::new(10.0, 14.0), Vec2::new(25.0, 18.0), right],
        control: true,
        degree: 3,
        periodic: false,
        nurbs: weights.map(|w| crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: w }),
    };
    let weighted = || spline(Some(vec![1.0, 2.0, 2.5, 1.0]));
    let straight = LinkGeom::Line(right, left);
    let marked = || {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &[straight.clone(), weighted()]).unwrap();
        let s1 = sk.curve_index("s1").unwrap();
        sk.curves[s1].chords = true;
        (sk, link)
    };
    // What a curve is drawn as; its profile has these only where it has no exact pieces.
    let walls = |sk: &Sketch| sk.segs(sk.curve_index("s1").unwrap());
    let is_in_the_same_chords = |sk: &Sketch, before: &[Seg2]| {
        assert_eq!(sk.exact_segs(sk.curve_index("s1").unwrap()), None);
        let now = walls(sk);
        assert_eq!((now.len(), before.len()), (24, 24));
        for (n, b) in now.iter().zip(before) {
            assert!(n.start().dist(b.start()) < 1e-12 && n.end().dist(b.end()) < 1e-12, "{n:?} against {b:?}");
        }
    };

    let before = walls(&marked().0);
    let notch = Vec2::new(20.0, 0.0);
    let cut = [LinkGeom::Line(right, notch), LinkGeom::Line(notch, left)];
    // No knots or weights, knots alone (as a projection of equal weights is read), equal weights.
    for weights in [None, Some(Vec::new()), Some(vec![2.0; 4])] {
        let (mut sk, link) = marked();
        assert!(sk.update_link(&link, &[cut[0].clone(), cut[1].clone(), spline(weights.clone())]).unwrap());
        let s1 = sk.curve_index("s1").unwrap();
        assert!(matches!(sk.curves[s1].kind, CurveKind::Spline { .. }) && sk.curves[s1].chords, "{weights:?}: {:?}", sk.curves[s1]);
        let exact = sk.exact_segs(s1).unwrap();
        assert_eq!(exact.len(), 1, "{weights:?}: {exact:?}");
        let mut plain = sk.clone();
        plain.curves[s1].chords = false;
        assert_eq!(plain.exact_segs(s1).unwrap(), exact, "{weights:?}");
        sk.update_link(&link, &[cut[0].clone(), cut[1].clone(), weighted()]).unwrap();
        is_in_the_same_chords(&sk, &before);
    }

    let (mut sk, link) = marked();
    let names = ["F1:face:1|F1:face:2".to_string(), "F1:face:0|F1:face:1".to_string()];
    sk.set_link_curve_edges(&link, &[straight.clone(), weighted()], &names);
    let conic = LinkGeom::Conic { a: left, apex: Vec2::new(18.0, 20.0), b: right, rho: 0.5 };
    assert!(sk.update_link_named(&link, &[straight.clone(), conic], &names).unwrap());
    let s1 = &sk.curves[sk.curve_index("s1").unwrap()];
    assert!(matches!(s1.kind, CurveKind::Conic { .. }) && s1.chords, "{s1:?}");
    assert!(sk.update_link_named(&link, &[straight.clone(), weighted()], &names).unwrap());
    is_in_the_same_chords(&sk, &before);
}

/// #34064 (review): a face that gains an edge beside one drawn in chords keeps that one in chords,
/// where it was, and its new weighted edge is exact: no wall was ever named after chords of it. It
/// stays exact when the link is rebuilt again, by a notch in the straight edge, beside the one
/// still in chords.
#[test]
fn a_new_edge_beside_a_projected_spline_in_chords_is_exact() {
    let (left, right) = (Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0));
    let spline = |a: Vec2, b: Vec2, up: f64| LinkGeom::Spline {
        pts: vec![a, Vec2::new(10.0, up), Vec2::new(25.0, up * 1.3), b],
        control: true,
        degree: 3,
        periodic: false,
        nurbs: Some(crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0, 2.0, 2.5, 1.0] }),
    };
    let (corner, end) = (Vec2::new(40.0, -5.0), Vec2::new(0.0, -5.0));
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &[LinkGeom::Line(right, left), spline(left, right, 14.0)]).unwrap();
    let old = sk.curve_index("s1").unwrap();
    sk.curves[old].chords = true;
    let marks = |sk: &Sketch| -> Vec<(String, bool)> {
        sk.curves.iter().filter(|c| matches!(c.kind, CurveKind::Spline { .. })).map(|c| (c.id.clone(), c.chords)).collect()
    };

    let sides = [LinkGeom::Line(right, corner), LinkGeom::Line(end, left)];
    let (top, bottom) = (spline(left, right, 14.0), spline(end, corner, -20.0));
    assert!(sk.update_link(&link, &[sides[0].clone(), bottom.clone(), sides[1].clone(), top.clone()]).unwrap());
    let mut now = marks(&sk);
    now.sort();
    let new = now.iter().find(|(id, _)| id != "s1").unwrap().0.clone();
    assert_eq!(now.len(), 2);
    assert!(now.contains(&("s1".into(), true)) && now.contains(&(new.clone(), false)), "{now:?}");
    assert_eq!(sk.exact_segs(sk.curve_index(&new).unwrap()).map(|s| s.len()), Some(1));

    let notch = Vec2::new(40.0, -2.0);
    let cut = [LinkGeom::Line(right, notch), LinkGeom::Line(notch, corner), bottom, sides[1].clone(), top];
    assert!(sk.update_link(&link, &cut).unwrap());
    let now = marks(&sk);
    assert!(now.contains(&("s1".into(), true)) && now.contains(&(new, false)) && now.len() == 2, "{now:?}");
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
            chords: false,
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

/// #26530: a projected edge held in pieces, cut where a curve's points run out, comes back moved and
/// in other pieces. The new curves keep their own ids, and each stands for all those of the same edge
/// that are gone, also over several readings. A curve that stays, and one of another edge, stands for
/// none; the pieces of one face in a section are no pieces of one edge.
#[test]
fn a_projected_edge_laid_out_anew_stands_for_the_curves_that_held_it() {
    let v = Vec2::new;
    // A half circle of radius `r` as `n` arcs, closed by a line on another edge.
    let read = |r: f64, n: usize| {
        let at = |k: usize| {
            let t = std::f64::consts::PI * k as f64 / n as f64;
            v(r * t.det_cos(), r * t.det_sin())
        };
        let mut geom: Vec<LinkGeom> = (0..n).map(|k| LinkGeom::Arc { c: Vec2::ZERO, a: at(k), b: at(k + 1) }).collect();
        geom.push(LinkGeom::Line(at(n), at(0)));
        let mut names = vec!["top|round".to_string(); n];
        names.push("top|flat".to_string());
        (geom, names)
    };
    let ids = |sk: &Sketch, link: &str| -> Vec<String> { sk.link_curves(link).iter().map(|c| sk.curves[*c].id.clone()).collect() };
    let earlier = |sk: &Sketch, id: &str| -> BTreeSet<String> { sk.earlier_curves.get(id).into_iter().flatten().cloned().collect() };
    let set = |ids: &[String]| -> BTreeSet<String> { ids.iter().cloned().collect() };

    let (geom, names) = read(10.0, 3);
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &geom).unwrap();
    sk.set_link_curve_edges(&link, &geom, &names);
    let first = ids(&sk, &link);
    assert_eq!(first.len(), 4);
    // The same reading again.
    sk.update_link_named(&link, &geom, &names).unwrap();
    assert_eq!(ids(&sk, &link), first);
    assert!(sk.earlier_curves.is_empty());

    // Three pieces, then one, then two.
    let (geom, names) = read(4.0, 1);
    sk.update_link_named(&link, &geom, &names).unwrap();
    let one = ids(&sk, &link);
    assert!(!first.contains(&one[0]), "{one:?}");
    assert_eq!(one[1], first[3], "the line is the one edge of its name");
    assert_eq!(earlier(&sk, &one[0]), set(&first[..3]));
    assert!(!sk.earlier_curves.contains_key(&one[1]));
    let (geom, names) = read(7.0, 2);
    sk.update_link_named(&link, &geom, &names).unwrap();
    let two = ids(&sk, &link);
    let gone = set(&[&first[..3], &one[..1]].concat());
    assert_eq!((earlier(&sk, &two[0]), earlier(&sk, &two[1])), (gone.clone(), gone.clone()));
    // Kept with the sketch.
    let saved: Sketch = serde_json::from_str(&serde_json::to_string(&sk).unwrap()).unwrap();
    assert_eq!(earlier(&saved, &two[1]), gone);
    // The latest come first: past the most that are kept, the oldest go.
    assert_eq!(sk.earlier_curves[&two[0]][0], one[0]);
    // A broken link leaves its curves, and what they stand for.
    sk.break_link(&link).unwrap();
    assert_eq!((earlier(&sk, &two[0]), ids(&sk, &link).len()), (gone.clone(), 0));

    // One of the two deleted, the other still took only a part of their place, also after another
    // projection was laid out anew.
    let (geom, names) = read(30.0, 2);
    let other = sk.add_link(LinkKind::Project, face(), &geom).unwrap();
    sk.set_link_curve_edges(&other, &geom, &names);
    let deleted = sk.curve_index(&two[1]).unwrap();
    sk.remove_curves(&[deleted]);
    let (geom, names) = read(35.0, 3);
    sk.update_link_named(&other, &geom, &names).unwrap();
    assert_eq!(sk.earlier_curves.len(), 5, "{:?}", sk.earlier_curves);
    assert_eq!((earlier(&sk, &two[0]), earlier(&sk, &two[1])), (gone.clone(), gone));

    // The curves of a link to one edge are all that edge, though such a link names no pieces.
    let edge = LinkSource::Edge { body: "Case".into(), at: Vec3::ZERO };
    let arcs = |n: usize| read(10.0 / n as f64, n).0[..n].to_vec();
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, edge, &arcs(2)).unwrap();
    let first = ids(&sk, &link);
    sk.update_link_named(&link, &arcs(3), &[]).unwrap();
    let three = ids(&sk, &link);
    assert!(three.iter().all(|c| !first.contains(c)), "{first:?} {three:?}");
    assert!(three.iter().all(|c| earlier(&sk, c) == set(&first)), "{:?}", sk.earlier_curves);
    // Another edge picked for the link is not the one its curves were made from.
    sk.relink(&link, &arcs(2), &[]).unwrap();
    assert!(ids(&sk, &link).iter().all(|c| !sk.earlier_curves.contains_key(c)), "{:?}", sk.earlier_curves);

    // A section's curves are named after the faces they lie on.
    let (geom, names) = read(10.0, 3);
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Intersect, face(), &geom).unwrap();
    sk.set_link_curve_edges(&link, &geom, &names);
    let (geom, names) = read(4.0, 1);
    sk.update_link_named(&link, &geom, &names).unwrap();
    assert!(sk.earlier_curves.is_empty());
}

/// #41430: an Intersect link holding splines whose control-point counts change when the body
/// resizes keeps their curve ids, construction flag, and offset direction where face names pair them
/// or only one is left to match, not where two without names could be either, and a
/// linked free-form offset recomputes when its source spline's span count changes unless a
/// constraint holds one of its output nodes.
#[test]
fn intersected_splines_keep_ids_and_offsets_when_control_point_count_changes() {
    let arc_spline = |r: f64, a0: f64, a1: f64, n: usize| -> LinkGeom {
        let pts: Vec<Vec2> = (0..=n)
            .map(|i| {
                let t = a0 + (a1 - a0) * (i as f64 / n as f64);
                Vec2::new(r * t.det_cos(), r * t.det_sin())
            })
            .collect();
        LinkGeom::Spline { pts, control: false, degree: 3, periodic: false, nurbs: None }
    };
    let closed_spline = |r: f64, n: usize, reverse: bool| -> LinkGeom {
        let mut pts: Vec<Vec2> = (0..n)
            .map(|i| {
                let t = std::f64::consts::TAU * (i as f64 / n as f64);
                Vec2::new(r * 1.4 * t.det_cos(), r * t.det_sin())
            })
            .collect();
        if reverse {
            pts[1..].reverse();
        }
        pts.push(pts[0]);
        LinkGeom::Spline { pts, control: false, degree: 3, periodic: true, nurbs: None }
    };

    // 1. Two open splines on one face, growing control-point count. With face names both keep their
    // ids and the offset follows. Without, which is which would be a guess: they are new curves, and
    // the offset says its source is gone.
    for named in [true, false] {
        let before = vec![arc_spline(4.0, 0.0, 1.0, 4), arc_spline(4.0, 1.0, std::f64::consts::TAU, 8)];
        let after = vec![arc_spline(5.0, 0.0, 1.0, 5), arc_spline(5.0, 1.0, std::f64::consts::TAU, 11)];
        let face_names = vec!["F1:side".to_string(), "F1:side".to_string()];
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Rod".into() }, &before).unwrap();
        if named {
            sk.set_link_curve_edges(&link, &before, &face_names);
        }
        let ids: Vec<String> = sk.link_curves(&link).iter().map(|&c| sk.curves[c].id.clone()).collect();
        for ci in sk.link_curves(&link) {
            sk.curves[ci].construction = true;
        }
        let order: Vec<(usize, bool)> = sk.link_curves(&link).into_iter().map(|c| (c, true)).collect();
        let made = sk.offset_freeform_chain(&order, -1.0).unwrap();
        sk.record_freeform_chain_offset(&order, &made, -1.0).unwrap();
        let out_ids: Vec<String> = made.iter().map(|&c| sk.curves[c].id.clone()).collect();

        let update =
            if named { sk.update_link_named_detail(&link, &after, &face_names).unwrap() } else { sk.update_link_detail(&link, &after).unwrap() };
        assert!(update.rebuilt, "named={named}: control-point count changed");
        let kept: Vec<String> = sk.link_curves(&link).iter().map(|&c| sk.curves[c].id.clone()).collect();
        if !named {
            assert!(kept.iter().all(|id| !ids.contains(id)), "no names: neither spline is guessed: {kept:?}");
            assert!(sk.refresh_offsets().is_err(), "no names: the offset's source is gone");
            continue;
        }
        assert_eq!(kept, ids, "named={named}: both splines keep their ids");
        assert!(sk.link_curves(&link).iter().all(|&c| sk.curves[c].construction), "named={named}: construction preserved");
        sk.refresh_offsets().unwrap();
        assert_eq!(sk.freeform_chain_offsets[0].outputs, out_ids);
        let out_area: f64 = out_ids.iter().flat_map(|id| sk.exact_pieces(sk.curve_index(id).unwrap())).map(|s| s.area_term()).sum::<f64>().abs();
        let expected = std::f64::consts::PI * 36.0;
        assert!((out_area - expected).abs() < 0.6, "named={named}: offset followed outer side (area {out_area} vs {expected})");
    }

    // 2. Closed spline on one face with a linked FreeformOffset: span count grows (8 -> 10) and
    // shrinks (10 -> 7), including a reversal when named by face.
    let mut sk = Sketch::new();
    let initial = vec![closed_spline(5.0, 8, false)];
    let face_names = vec!["F3:side:0".to_string()];
    let link = sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Wing".into() }, &initial).unwrap();
    sk.set_link_curve_edges(&link, &initial, &face_names);
    let src_id = sk.curves[sk.link_curves(&link)[0]].id.clone();
    let out = sk.add_freeform_offset(sk.curve_index(&src_id).unwrap(), true, -1.0).unwrap();
    let out_id = sk.curves[out].id.clone();
    let area_of = |sk: &Sketch, id: &str| sk.exact_segs(sk.curve_index(id).unwrap()).unwrap().iter().map(Seg2::area_term).sum::<f64>().abs();
    let area_5 = area_of(&sk, &out_id);

    // Grow radius and span count (8 -> 10), and reverse spline orientation: offset stays outward.
    let bigger = vec![closed_spline(6.0, 10, true)];
    sk.update_link_named(&link, &bigger, &face_names).unwrap();
    assert!(sk.curve_index(&src_id).is_some());
    sk.refresh_offsets().unwrap();
    assert!(sk.curve_index(&out_id).is_some());
    let area_6 = area_of(&sk, &out_id);
    assert!(area_6 > area_5 * 1.25, "reversed bigger closed spline keeps outward offset: {area_6} vs {area_5}");

    // Shrink radius and span count (10 -> 7): surplus output nodes are cleaned up cleanly.
    let smaller = vec![closed_spline(4.0, 7, false)];
    sk.update_link_named(&link, &smaller, &face_names).unwrap();
    sk.refresh_offsets().unwrap();
    let area_4 = area_of(&sk, &out_id);
    assert!(area_4 < area_5 * 0.8, "smaller closed spline shrinks offset: {area_4} vs {area_5}");
    sk.validate_freeform_offsets().unwrap();

    // Safety control: a constraint holding a node of the FreeformOffset output still refuses
    // non-dyadic span-count changes rather than silently shifting the constrained point.
    let out_idx = sk.curve_index(&out_id).unwrap();
    let node = sk.curves[out_idx].kind.point_ids()[1];
    let pin = sk.add_point(sk.points[node].pos, None).unwrap();
    sk.add_constraint(ConstraintKind::Coincident { p: pin, q: node }, None).unwrap();
    sk.update_link_named(&link, &bigger, &face_names).unwrap();
    assert!(sk.refresh_offsets().is_err(), "constrained output node must not silently change role");

    // 3. One spline without a name:
    // (a) Degree elevation changes control-point index n/2 from (10,10) to (5,10) while keeping
    // the exact on-curve midpoint (5, 7.5): the curve still keeps its id.
    let cubic = LinkGeom::Spline {
        pts: vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0), Vec2::new(10.0, 10.0), Vec2::new(10.0, 0.0)],
        control: true,
        degree: 3,
        periodic: false,
        nurbs: None,
    };
    let quartic = LinkGeom::Spline {
        pts: vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, 7.5), Vec2::new(5.0, 10.0), Vec2::new(7.5, 7.5), Vec2::new(10.0, 0.0)],
        control: true,
        degree: 4,
        periodic: false,
        nurbs: None,
    };
    let mut deg_sk = Sketch::new();
    let deg_link = deg_sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Deg".into() }, &[cubic]).unwrap();
    let deg_id = deg_sk.curves[deg_sk.link_curves(&deg_link)[0]].id.clone();
    deg_sk.update_link_detail(&deg_link, &[quartic]).unwrap();
    assert_eq!(deg_sk.curves[deg_sk.link_curves(&deg_link)[0]].id, deg_id, "on-curve midpoint matches across degree elevation");

    // (b) A small spline without a name beside a long line, read again from its other end and with
    // another number of points: it is the only one between its two ends, so it keeps its id, and what
    // is offset from it stays on its side, at its distance.
    let small_fwd = LinkGeom::Spline {
        pts: vec![Vec2::new(0.0, 0.0), Vec2::new(0.3, 1.0), Vec2::new(0.7, 1.0), Vec2::new(1.0, 0.0)],
        control: true,
        degree: 3,
        periodic: false,
        nurbs: Some(crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0; 4] }),
    };
    let small_rev = LinkGeom::Spline {
        pts: vec![Vec2::new(1.0, 0.0), Vec2::new(0.85, 0.5), Vec2::new(0.5, 1.0), Vec2::new(0.15, 0.5), Vec2::new(0.0, 0.0)],
        control: true,
        degree: 3,
        periodic: false,
        nurbs: Some(crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0], weights: vec![1.0; 5] }),
    };
    let long_line = LinkGeom::Line(Vec2::new(0.0, -10.0), Vec2::new(100.0, -10.0));
    let mut rev_sk = Sketch::new();
    let rev_link = rev_sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Rev".into() }, &[small_fwd, long_line.clone()]).unwrap();
    let small_idx = rev_sk.link_curves(&rev_link).into_iter().find(|&c| matches!(rev_sk.curves[c].kind, CurveKind::Spline { .. })).unwrap();
    let small_id = rev_sk.curves[small_idx].id.clone();
    let made = rev_sk.offset_freeform_chain(&[(small_idx, true)], 0.2).unwrap();
    rev_sk.record_freeform_chain_offset(&[(small_idx, true)], &made, 0.2).unwrap();
    rev_sk.update_link_detail(&rev_link, &[small_rev, long_line]).unwrap();
    let small = rev_sk.curve_index(&small_id).expect("the only spline keeps its id");
    rev_sk.refresh_offsets().unwrap();
    let parallel = rev_sk.curve_index(&rev_sk.freeform_chain_offsets[0].outputs[0]).unwrap();
    let (base, beside) = (rev_sk.exact_segs(small).unwrap(), rev_sk.exact_segs(parallel).unwrap());
    assert_eq!((base[0].start(), base[base.len() - 1].end()), (Vec2::new(1.0, 0.0), Vec2::ZERO), "it is read from the other end");
    // The strip between the two, counter-clockwise when the offset is above: the length of the spline
    // times 0.2, and 0.2 squared times half the angle it turns by.
    let from_left = |segs: &[Seg2]| {
        let mut pts: Vec<Vec2> = segs.iter().flat_map(|s| (0..200).map(|i| s.point_at(i as f64 / 200.0))).collect();
        pts.push(segs[segs.len() - 1].end());
        if pts[0].x > pts[pts.len() - 1].x {
            pts.reverse();
        }
        pts
    };
    let mut ring = from_left(&base);
    ring.extend(from_left(&beside).into_iter().rev());
    let strip = ring.iter().zip(ring.iter().cycle().skip(1)).map(|(p, q)| p.cross(*q)).sum::<f64>() / 2.0;
    let slope = |t: Vec2| t.y.det_atan2(t.x.abs());
    let turned = slope(base[0].start_tangent()).abs() + slope(base[base.len() - 1].end_tangent()).abs();
    let want = 0.2 * base.iter().map(Seg2::length).sum::<f64>() + 0.02 * turned;
    assert!((strip - want).abs() < 1e-3, "above the spline as before: {strip}, by hand {want}");
    for seg in [&beside[0], &beside[beside.len() / 2], &beside[beside.len() - 1]] {
        let away = base.iter().map(|s| s.distance_to(seg.mid())).fold(f64::INFINITY, f64::min);
        assert!((away - 0.2).abs() <= crate::freeform_offset::OFFSET_TOLERANCE, "{away} from the spline");
    }

    // (c) Two nearby held unnamed splines where one disappears must NOT both attach their
    // PointOnCurve constraints onto the single surviving spline.
    let sp_a = LinkGeom::Spline {
        pts: vec![Vec2::new(0.0, 0.0), Vec2::new(0.5, 1.0), Vec2::new(1.0, 0.0)],
        control: false,
        degree: 3,
        periodic: false,
        nurbs: None,
    };
    let sp_b = LinkGeom::Spline {
        pts: vec![Vec2::new(0.0, 0.5), Vec2::new(0.5, 1.5), Vec2::new(1.0, 0.5)],
        control: false,
        degree: 3,
        periodic: false,
        nurbs: None,
    };
    let frame = LinkGeom::Line(Vec2::new(0.0, -50.0), Vec2::new(100.0, -50.0));
    let mut two_sk = Sketch::new();
    let two_link = two_sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Two".into() }, &[sp_a.clone(), sp_b, frame.clone()]).unwrap();
    let spls: Vec<usize> = two_sk.link_curves(&two_link).into_iter().filter(|&c| matches!(two_sk.curves[c].kind, CurveKind::Spline { .. })).collect();
    assert_eq!(spls.len(), 2);
    let p_a = two_sk.add_point(Vec2::new(0.5, 1.0), None).unwrap();
    let p_b = two_sk.add_point(Vec2::new(0.5, 1.5), None).unwrap();
    let k_a = two_sk.add_constraint(ConstraintKind::PointOnCurve { p: p_a, c: spls[0] }, None).unwrap();
    let k_b = two_sk.add_constraint(ConstraintKind::PointOnCurve { p: p_b, c: spls[1] }, None).unwrap();
    let upd = two_sk.update_link_detail(&two_link, &[sp_a, frame]).unwrap();
    assert!(two_sk.constraints.iter().any(|k| k.id == k_a), "surviving spline keeps its exact constraint");
    assert!(!two_sk.constraints.iter().any(|k| k.id == k_b), "vanished spline's constraint must not jump to the surviving spline");
    assert!(upd.dropped.contains(&k_b));
}

/// A plate's section, `wide` by 60: four walls, and rounds of `radii` in three of its corners, each
/// a spline of `inner` points between its ends, which lie a hair off the walls' as in a section of
/// real faces, so they are points of their own. It is read from piece `first` on, and `turned`
/// runs every round the other way. The walls have their faces' names, the rounds have none.
fn rounded_section(wide: f64, radii: [f64; 3], inner: usize, first: usize, turned: bool) -> (Vec<LinkGeom>, Vec<String>) {
    let v = Vec2::new;
    let round = |from: Vec2, corner: Vec2, to: Vec2| {
        let steps = inner + 1;
        let mut pts: Vec<Vec2> = (0..=steps)
            .map(|i| i as f64 / steps as f64)
            .map(|t| from * ((1.0 - t) * (1.0 - t)) + corner * (2.0 * t * (1.0 - t)) + to * (t * t))
            .collect();
        pts[0].x += 2.5e-13;
        pts[steps].y -= 2.5e-13;
        if turned {
            pts.reverse();
        }
        LinkGeom::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None }
    };
    let [a, b, c] = radii;
    let pieces = [
        ("south", LinkGeom::Line(v(a, 0.0), v(wide, 0.0))),
        ("east", LinkGeom::Line(v(wide, 0.0), v(wide, 60.0 - b))),
        ("", round(v(wide, 60.0 - b), v(wide, 60.0), v(wide - b, 60.0))),
        ("north", LinkGeom::Line(v(wide - b, 60.0), v(c, 60.0))),
        ("", round(v(c, 60.0), v(0.0, 60.0), v(0.0, 60.0 - c))),
        ("west", LinkGeom::Line(v(0.0, 60.0 - c), v(0.0, a))),
        ("", round(v(0.0, a), v(0.0, 0.0), v(a, 0.0))),
    ];
    let names = pieces.iter().map(|(name, _)| (*name).to_string());
    let mut geom: Vec<LinkGeom> = pieces.iter().map(|(_, g)| g.clone()).collect();
    let mut names: Vec<String> = names.collect();
    geom.rotate_left(first);
    names.rotate_left(first);
    (geom, names)
}

/// The middle of each spline of `sk`, by the curve's id.
fn spline_middles(sk: &Sketch) -> std::collections::BTreeMap<String, Vec2> {
    let middle = |pts: &[usize]| pts.iter().fold(Vec2::ZERO, |sum, p| sum + sk.points[*p].pos * (1.0 / pts.len() as f64));
    let splines = sk.curves.iter().filter_map(|c| match &c.kind {
        CurveKind::Spline { pts, .. } => Some((c.id.clone(), middle(pts))),
        _ => None,
    });
    splines.collect()
}

/// #30888: the rounds of a body's section keep their ids when an edit gives them another size and
/// another number of points, however the section is read, and an offset of the outline goes on
/// round it the way it did. They had new ids, and the offset failed: "source vanished".
#[test]
fn nameless_rounds_of_a_section_keep_their_ids_with_another_number_of_points() {
    let corners = [Vec2::new(0.0, 0.0), Vec2::new(100.0, 60.0), Vec2::new(0.0, 60.0)];
    let edits = [
        (100.0, [9.0, 14.0, 7.0], 5, 0, false),
        (100.0, [9.0, 14.0, 7.0], 8, 3, true),
        (100.0, [28.0, 4.0, 22.0], 4, 2, false),
        (170.0, [3.0, 40.0, 30.0], 9, 5, true),
    ];
    for named in [true, false] {
        for (wide, radii, inner, first, turned) in edits {
            // Without any names only the ends tell, so a round that moved far is not looked for.
            if !named && radii[0] != 9.0 {
                continue;
            }
            let at = format!("named {named}, {wide} wide, {radii:?}, {inner} points, from {first}, turned {turned}");
            let mut sk = Sketch::new();
            let (geom, names) = rounded_section(100.0, [10.0, 12.0, 8.0], 6, 0, false);
            let link = sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Plate".into() }, &geom).unwrap();
            if named {
                sk.set_link_curve_edges(&link, &geom, &names);
                assert_eq!(sk.link(&link).unwrap().curve_edges, names);
            }
            let ids: std::collections::BTreeSet<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
            let was = spline_middles(&sk);
            // The outline taken once round, as an offset of it is recorded.
            let round: Vec<(usize, bool)> = sk.link_curves(&link).into_iter().map(|c| (c, true)).collect();
            let output = sk.add_line(Vec2::new(500.0, 0.0), Vec2::new(510.0, 0.0), None, None, None).unwrap();
            sk.record_freeform_chain_offset(&round, &[output], 1.0).unwrap();

            let (geom, names) = rounded_section(wide, radii, inner, first, turned);
            sk.update_link_named(&link, &geom, if named { &names } else { &[] }).unwrap();

            let now: std::collections::BTreeSet<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
            assert_eq!(now, ids, "{at}");
            for (id, middle) in spline_middles(&sk) {
                let nearest = |p: Vec2, wide: f64| {
                    let place = |c: &Vec2| Vec2::new(c.x * wide / 100.0, c.y).dist(p);
                    (0..3).min_by(|a, b| place(&corners[*a]).total_cmp(&place(&corners[*b])))
                };
                assert_eq!(nearest(middle, wide), nearest(was[&id], 100.0), "{id} is another round: {at}");
            }
            // Each source still ends where the next one starts.
            let sources = &sk.freeform_chain_offsets[0].sources;
            let ends = |(id, forward): &(String, bool)| {
                let (a, b) = match &sk.curves[sk.curve_index(id).unwrap()].kind {
                    CurveKind::Line { a, b } => (*a, *b),
                    CurveKind::Spline { pts, .. } => (pts[0], *pts.last().unwrap()),
                    other => panic!("{other:?}"),
                };
                let (a, b) = (sk.points[a].pos, sk.points[b].pos);
                if *forward { (a, b) } else { (b, a) }
            };
            for (k, source) in sources.iter().enumerate() {
                let gap = ends(source).1.dist(ends(&sources[(k + 1) % sources.len()]).0);
                assert!(gap < 1e-9, "{} runs the wrong way: {at}", source.0);
            }
        }
    }
}

/// Two nameless splines between the same two walls (a slot's lens) that change past what their
/// places tell: neither is taken for the other.
#[test]
fn nameless_section_curves_between_the_same_walls_are_not_guessed() {
    let v = Vec2::new;
    let read = |bulges: [f64; 2], inner: usize| {
        let bow = |y: f64| {
            let pts = (0..inner + 2).map(|i| i as f64 / (inner + 1) as f64).map(|t| v(10.0 + 20.0 * t, 4.0 * y * t * (1.0 - t))).collect();
            LinkGeom::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None }
        };
        vec![LinkGeom::Line(v(0.0, 0.0), v(10.0, 0.0)), bow(bulges[0]), bow(bulges[1]), LinkGeom::Line(v(30.0, 0.0), v(40.0, 0.0))]
    };
    let names: Vec<String> = ["left", "", "", "right"].map(String::from).to_vec();
    let mut sk = Sketch::new();
    let geom = read([5.0, -5.0], 6);
    let link = sk.add_link(LinkKind::Intersect, LinkSource::Body { body: "Slot".into() }, &geom).unwrap();
    sk.set_link_curve_edges(&link, &geom, &names);
    let was = spline_middles(&sk);
    sk.update_link_named(&link, &read([-9.0, 9.0], 4), &names).unwrap();
    assert!(spline_middles(&sk).keys().all(|id| !was.contains_key(id)), "{:?}", spline_middles(&sk));
}

/// A plate of 100 x 30 mm whose top is three shallow arcs, the middle one's centre `deep` below its
/// ends, with a hole: the outer edges and the hole's rim in the order a face was once read, with the
/// rim in halves, or in another order, with the rim whole.
fn arched_plate(deep: f64, once: bool) -> Vec<LinkGeom> {
    let p = Vec2::new;
    let arch = |from: f64, to: f64, deep: f64| LinkGeom::Arc { c: p((from + to) * 0.5, 30.0 - deep), a: p(from, 30.0), b: p(to, 30.0) };
    let (bottom, right, left) =
        (LinkGeom::Line(p(0.0, 0.0), p(100.0, 0.0)), LinkGeom::Line(p(100.0, 0.0), p(100.0, 30.0)), LinkGeom::Line(p(0.0, 30.0), p(0.0, 0.0)));
    let (east, middle, west) = (arch(100.0, 70.0, 100.0), arch(70.0, 30.0, deep), arch(30.0, 0.0, 100.0));
    if once {
        let hole = p(50.0, 12.0);
        let half = |r: f64| LinkGeom::Arc { c: hole, a: hole + p(r, 0.0), b: hole - p(r, 0.0) };
        vec![bottom, right, east, middle, west, left, half(3.0), half(-3.0)]
    } else {
        vec![LinkGeom::Circle(p(50.0, 12.0), 3.0), west, middle, east, right, bottom, left]
    }
}

/// #15447: the centre of a shallow arc moves far when the arc changes a little, here by 30 mm for
/// an arch 0.45 mm lower. The projected outline was then taken for another one, and the offset
/// made from it lost its sources ("offset source vanished").
#[test]
fn a_shallow_arc_whose_centre_moves_far_keeps_its_outline_and_the_offset_on_it() {
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &arched_plate(100.0, true)).unwrap();
    let ids = |sk: &Sketch| sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>();
    let before = ids(&sk);
    assert_eq!(before.len(), 8);
    // The outline offset by 2 mm to the inside: its curves take their places in the refresh.
    let copies: Vec<usize> = before[..6]
        .iter()
        .map(|id| match sk.curves[sk.curve_index(id).unwrap()].kind {
            CurveKind::Line { a, b } => (None, sk.points[a].pos, sk.points[b].pos),
            CurveKind::Arc { c, a, b } => (Some(c), sk.points[a].pos, sk.points[b].pos),
            ref other => panic!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|(c, a, b)| match c {
            Some(c) => sk.add_arc(sk.points[c].pos, a, b, [Some(c), None, None], None).unwrap(),
            None => sk.add_line(a, b, None, None, None).unwrap(),
        })
        .collect();
    let outputs: Vec<String> = copies.iter().map(|c| sk.curves[*c].id.clone()).collect();
    sk.offsets.push(crate::offset::OffsetChain {
        sources: before[..6].iter().map(|id| (id.clone(), true)).collect(),
        outputs: outputs.clone(),
        distance: 2.0,
        closed: true,
        free_ends: false,
        topology: None,
        left_out: Vec::new(),
    });
    sk.refresh_offsets().unwrap();

    for deep in [130.0, 100.0, 60.0, 400.0] {
        let update = sk.update_link_detail(&link, &arched_plate(deep, false)).unwrap();
        assert!(!update.rebuilt && update.dropped.is_empty(), "{deep}");
        assert_eq!(ids(&sk), before, "{deep}");
        sk.refresh_offsets().unwrap();
        for (id, inset) in [(&before[3], 0.0), (&outputs[3], 2.0)] {
            let CurveKind::Arc { c, a, .. } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("an arc") };
            let radius = sk.points[c].pos.dist(sk.points[a].pos);
            assert!((radius - ((400.0 + deep * deep).sqrt() - inset)).abs() < 1e-9, "{deep}: {radius}");
        }
    }
}

/// #15447: only the centre is looked up by the arc's ends. Where two arcs share both ends, as the two
/// sides of a lens do, each is told by the way it turns.
#[test]
fn the_two_arcs_of_a_lens_keep_their_sides_when_their_centres_move_far() {
    let lens = |deep: f64, swap: bool| {
        let (a, b) = (Vec2::new(20.0, 0.0), Vec2::new(-20.0, 0.0));
        let mut sides = vec![LinkGeom::Arc { c: Vec2::new(0.0, -deep), a, b }, LinkGeom::Arc { c: Vec2::new(0.0, deep), a: b, b: a }];
        if swap {
            sides.reverse();
        }
        sides
    };
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &lens(100.0, false)).unwrap();
    let before: Vec<String> = sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect();
    for deep in [130.0, 90.0] {
        sk.update_link(&link, &lens(deep, true)).unwrap();
        for (id, y) in before.iter().zip([-deep, deep]) {
            let CurveKind::Arc { c, .. } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("an arc") };
            assert!((sk.points[c].pos.y - y).abs() < 1e-12, "{deep}");
        }
    }
}

/// #15447: a plate with two holes of the same size, each saved as its halves. When both moved, neither
/// was the only circle of that size, so each was read as one circle with a new id.
#[test]
fn two_equal_holes_that_both_move_keep_their_halves() {
    let holes = [Vec2::new(-22.0, 8.0), Vec2::new(22.0, 8.0)];
    let half = |c: Vec2, r: f64| LinkGeom::Arc { c, a: c + Vec2::new(r, 0.0), b: c - Vec2::new(r, 0.0) };
    let mut saved = square(50.0);
    saved.extend(holes.iter().flat_map(|c| [half(*c, 3.5), half(*c, -3.5)]));
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &saved).unwrap();
    let ids = |sk: &Sketch| sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>();
    let before = ids(&sk);
    assert_eq!(before.len(), 8);
    for by in [Vec2::new(1.0, 0.5), Vec2::new(4.0, -3.0), Vec2::ZERO] {
        // The right-hand hole comes first now.
        let now = [holes[0] - by, holes[1] + by];
        let mut fresh = vec![LinkGeom::Circle(now[1], 3.5), LinkGeom::Circle(now[0], 3.5)];
        fresh.extend(square(50.0));
        sk.update_link(&link, &fresh).unwrap();
        assert_eq!(ids(&sk), before);
        for (k, id) in before[4..].iter().enumerate() {
            let CurveKind::Arc { c, a, b } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("an arc") };
            let side = Vec2::new(if k % 2 == 0 { 3.5 } else { -3.5 }, 0.0);
            assert!(sk.points[c].pos.dist(now[k / 2]) < 1e-12 && sk.points[a].pos.dist(now[k / 2] + side) < 1e-12);
            assert!(sk.points[b].pos.dist(now[k / 2] - side) < 1e-12);
        }
    }
}

/// #45331: two equal holes, each saved as its halves, in a plate that changes size as well. Where the
/// holes lie in the outline then changes by a tenth of it or more, so they were found again and
/// refused all the same: the sketch kept the old outline.
#[test]
fn two_equal_holes_keep_their_halves_in_a_plate_that_changes_size() {
    let p = Vec2::new;
    let plate = |height: f64| {
        let corners = [p(0.0, 0.0), p(0.0, -height), p(30.0, -height), p(30.0, 0.0)];
        (0..4).map(|i| LinkGeom::Line(corners[i], corners[(i + 1) % 4])).collect::<Vec<_>>()
    };
    let half = |c: Vec2, r: f64| LinkGeom::Arc { c, a: c + Vec2::new(r, 0.0), b: c - Vec2::new(r, 0.0) };
    let holes = [p(7.0, -7.0), p(23.0, -7.0)];
    for (name, height, now) in [
        ("both move", 37.0, [p(6.0, -7.0), p(24.0, -7.0)]),
        ("neither moves", 80.0, holes),
        ("one moves", 80.0, [p(7.0, -7.0), p(25.0, -9.0)]),
        ("a smaller plate", 10.0, [p(6.0, -7.0), p(24.0, -7.0)]),
    ] {
        let mut saved = plate(20.0);
        saved.extend(holes.iter().flat_map(|c| [half(*c, 2.0), half(*c, -2.0)]));
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &saved).unwrap();
        let ids = |sk: &Sketch| sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>();
        let before = ids(&sk);
        let mut fresh = plate(height);
        fresh.extend(now.map(|c| LinkGeom::Circle(c, 2.0)));
        let updated = sk.update_link(&link, &fresh);
        assert!(updated.is_ok(), "{name}: {updated:?}");
        assert_eq!(ids(&sk), before, "{name}");
        for (k, id) in before[4..].iter().enumerate() {
            let CurveKind::Arc { c, a, .. } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("an arc") };
            let side = p(if k % 2 == 0 { 2.0 } else { -2.0 }, 0.0);
            assert!(sk.points[c].pos.dist(now[k / 2]) < 1e-12 && sk.points[a].pos.dist(now[k / 2] + side) < 1e-12, "{name}: {id}");
        }
        assert_eq!(crate::find_profiles(&sk).len(), 3, "{name}: the plate and its two holes");
    }
}

/// #45331: of three equal holes two move together, so that one comes close to where the other was.
/// Halves may not end up at another hole, whether that one is saved as halves too or whole.
#[test]
fn halves_are_not_given_to_an_equal_hole_that_came_close() {
    let p = Vec2::new;
    let plate = |x: [f64; 2], y: [f64; 2]| {
        let corners = [p(x[0], y[0]), p(x[1], y[0]), p(x[1], y[1]), p(x[0], y[1])];
        (0..4).map(|i| LinkGeom::Line(corners[i], corners[(i + 1) % 4])).collect::<Vec<_>>()
    };
    let half = |c: Vec2, r: f64| LinkGeom::Arc { c, a: c + Vec2::new(r, 0.0), b: c - Vec2::new(r, 0.0) };
    for whole in [false, true] {
        let mut saved = plate([0.0, 100.0], [0.0, 20.0]);
        saved.extend([20.0, 60.0].iter().flat_map(|x| [half(p(*x, 10.0), 2.0), half(p(*x, 10.0), -2.0)]));
        if whole {
            saved.push(LinkGeom::Circle(p(54.0, 10.0), 2.0));
        } else {
            saved.extend([half(p(54.0, 10.0), 2.0), half(p(54.0, 10.0), -2.0)]);
        }
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &saved).unwrap();
        let before = sk.points.iter().map(|p| p.pos).collect::<Vec<_>>();
        // Both 5 to the right: the one from 54 is at 59 now, next to where the other was.
        let mut fresh = plate([0.0, 100.0], [-12.0, 20.0]);
        fresh.extend([20.0, 65.0, 59.0].map(|x| LinkGeom::Circle(p(x, 10.0), 2.0)));
        assert!(sk.update_link(&link, &fresh).is_err(), "whole {whole}");
        assert_eq!(sk.points.iter().map(|p| p.pos).collect::<Vec<_>>(), before, "whole {whole}: nothing moved");
    }
}

/// Each curve of a link by its id, with the centre and radius of its circle.
fn circles_of(sk: &Sketch, link: &str) -> Vec<(String, Vec2, f64)> {
    let circle = |i: &usize| match sk.curves[*i].kind {
        CurveKind::Arc { c, a, .. } => (sk.curves[*i].id.clone(), sk.points[c].pos, sk.points[c].pos.dist(sk.points[a].pos)),
        _ => panic!("only arcs are saved"),
    };
    sk.link_curves(link).iter().map(circle).collect()
}

/// #45331: a ring whose rim and hole both change size about the same centre. Either can then be as
/// large as the other was, so the halves are not told by their size: each loop is told by where it
/// lies, whichever was saved first.
#[test]
fn a_ring_saved_as_halves_follows_a_new_size() {
    let halves = |r: f64| [r, -r].map(|r| LinkGeom::Arc { c: Vec2::ZERO, a: Vec2::new(r, 0.0), b: Vec2::new(-r, 0.0) });
    let saved = [10.0, 5.0];
    for now in [[16.0, 8.0], [20.0, 10.0], [5.0, 2.5]] {
        for order in [[0, 1], [1, 0]] {
            let name = format!("{saved:?} to {now:?}, saved in the order {order:?}");
            let mut sk = Sketch::new();
            let link = sk.add_link(LinkKind::Project, face(), &order.map(|k: usize| halves(saved[k])).concat()).unwrap();
            let before = circles_of(&sk, &link);
            let updated = sk.update_link(&link, &now.map(|r| LinkGeom::Circle(Vec2::ZERO, r)));
            assert!(updated.is_ok(), "{name}: {updated:?}");
            let after = circles_of(&sk, &link);
            assert_eq!(after.len(), 4, "{name}");
            for (k, (was, is)) in before.iter().zip(&after).enumerate() {
                assert_eq!(was.0, is.0, "{name}");
                assert!((is.2 - now[order[k / 2]]).abs() < 1e-9, "{name}: {was:?} is {is:?}");
            }
        }
    }
}

/// #45331: a round plate, its rim saved whole and its two equal holes as halves, grows as the holes
/// move with it. The rim is of another size than the holes, so it need not keep its own.
#[test]
fn two_holes_saved_as_halves_move_in_a_round_plate_that_grows() {
    let p = Vec2::new;
    for rim_first in [true, false] {
        let mut saved = vec![LinkGeom::Circle(Vec2::ZERO, 20.0)];
        let halves = [8.0, 14.0].map(|x| [2.0, -2.0].map(|r| LinkGeom::Arc { c: p(x, 0.0), a: p(x + r, 0.0), b: p(x - r, 0.0) }));
        saved.splice(if rim_first { 1..1 } else { 0..0 }, halves.concat());
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &saved).unwrap();
        let ids = |sk: &Sketch| sk.link_curves(&link).iter().map(|i| sk.curves[*i].id.clone()).collect::<Vec<_>>();
        let before = ids(&sk);
        let now = [(Vec2::ZERO, 60.0), (p(9.0, 0.0), 2.0), (p(15.0, 0.0), 2.0)];
        let updated = sk.update_link(&link, &now.map(|(c, r)| LinkGeom::Circle(c, r)));
        assert!(updated.is_ok(), "rim first {rim_first}: {updated:?}");
        assert_eq!(ids(&sk), before, "rim first {rim_first}");
        let mut centres = Vec::new();
        for i in sk.link_curves(&link) {
            match sk.curves[i].kind {
                CurveKind::Arc { c, .. } => centres.push(sk.points[c].pos),
                CurveKind::Circle { r, .. } => assert_eq!(r, 60.0, "rim first {rim_first}"),
                _ => panic!("the rim and the halves of the holes"),
            }
        }
        assert_eq!(centres, [now[1].0, now[1].0, now[2].0, now[2].0], "rim first {rim_first}");
    }
}

/// #45331: two holes of a round plate trade their sizes and move a little. Each stays where it was:
/// the hole of its old size is at the other end of the plate, and one of another size is next to it.
#[test]
fn two_holes_that_trade_sizes_keep_their_places() {
    let p = Vec2::new;
    let halves = |(c, r): (Vec2, f64)| [r, -r].map(|r| LinkGeom::Arc { c, a: c + p(r, 0.0), b: c - p(r, 0.0) });
    let saved = [(Vec2::ZERO, 25.0), (p(18.0, 9.0), 2.0), (p(-19.0, 10.0), 3.0)];
    let now = [(Vec2::ZERO, 25.0), (p(21.0, 6.0), 3.0), (p(-19.0, 8.0), 2.0)];
    for order in [[0, 1, 2], [0, 2, 1], [2, 1, 0]] {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &order.map(|k: usize| halves(saved[k])).concat()).unwrap();
        let before = circles_of(&sk, &link);
        let updated = sk.update_link(&link, &now.map(|(c, r)| LinkGeom::Circle(c, r)));
        assert!(updated.is_ok(), "{order:?}: {updated:?}");
        let after = circles_of(&sk, &link);
        assert_eq!(after.len(), 6, "{order:?}");
        for (k, (was, is)) in before.iter().zip(&after).enumerate() {
            let (c, r) = now[order[k / 2]];
            assert_eq!(was.0, is.0, "{order:?}");
            assert!(is.1.dist(c) < 1e-9 && (is.2 - r).abs() < 1e-9, "{order:?}: {was:?} is {is:?}");
        }
    }
}

/// #15447: a moved hole is only told from others of its size when it is clearly the nearest, and
/// no other hole is about as near to where it is now.
#[test]
fn a_moved_hole_is_not_guessed_among_equal_ones() {
    let p = Vec2::new;
    let circles = [(7, p(5.0, 1.0)), (9, p(15.0, 1.0))];
    assert_eq!(clearly_nearest(p(4.0, 1.0), &circles, &[p(14.0, 1.0)]), Some(7));
    // The holes at 0 and 10 moved half their distance to the right: 5 is as near to the second.
    assert_eq!(clearly_nearest(p(0.0, 1.0), &circles, &[p(10.0, 1.0)]), None);
    assert_eq!(clearly_nearest(p(10.0, 1.0), &circles, &[p(0.0, 1.0)]), None);
    assert_eq!(clearly_nearest(p(400.0, 0.0), &circles[..1], &[]), Some(7), "the only one of its size");
    assert_eq!(clearly_nearest(Vec2::ZERO, &[], &[]), None);
    // The only circle left is not the hole's from 10 when one from 20 is as near to it.
    assert_eq!(clearly_nearest(p(10.0, 1.0), &circles[1..], &[p(20.0, 1.0)]), None);
}

/// #15447: of three equal holes, each saved as two halves, the middle one is taken away and the
/// other two move. Each of the two circles is cut where the halves of the hole it was met, in
/// whatever order the holes were saved: the middle hole claims neither.
#[test]
fn a_hole_taken_away_does_not_claim_an_equal_one_that_moved() {
    let half = |c: Vec2, r: Vec2| LinkGeom::Arc { c, a: c + r, b: c - r };
    // The halves of each hole meet at another angle, so that a mix-up shows.
    let turn = [Vec2::new(3.0, 0.0), Vec2::new(0.0, 3.0), Vec2::new(1.8, 2.4)];
    for (order, now) in [([0, 1, 2], [Some(1.0), None, Some(19.0)]), ([2, 1, 0], [Some(1.0), None, Some(19.0)])]
        .into_iter()
        // Two of the three taken away: the one circle left goes to the nearest hole.
        .chain([([0, 1, 2], [None, None, Some(16.0)]), ([2, 0, 1], [None, None, Some(16.0)])])
    {
        let saved: Vec<LinkGeom> = order
            .iter()
            .flat_map(|&k| {
                let at = Vec2::new(10.0 * k as f64, 0.0);
                [half(at, turn[k]), half(at, -turn[k])]
            })
            .collect();
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &saved).unwrap();
        let fresh: Vec<LinkGeom> = now.iter().flatten().map(|x| LinkGeom::Circle(Vec2::new(*x, 0.0), 3.0)).collect();
        let (cut, _) = sk.saved_halves(&link, &fresh).unwrap();
        let expected: Vec<(Vec2, Vec2)> = now
            .iter()
            .zip(turn)
            .filter_map(|(x, turn)| Some((Vec2::new((*x)?, 0.0), turn)))
            .flat_map(|(at, turn)| [(at, at + turn), (at, at - turn)])
            .collect();
        assert_eq!(cut.len(), expected.len(), "{order:?} {now:?}: {cut:?}");
        for (arc, (centre, start)) in cut.iter().zip(expected) {
            let LinkGeom::Arc { c, a, .. } = arc else { panic!("{order:?} {now:?}: {arc:?}") };
            assert!(c.dist(centre) < 1e-12 && a.dist(start) < 1e-12, "{order:?} {now:?}: {arc:?}, not from {start:?}");
        }
    }
}

/// A round wall seen along its axis projects both of its rims to one circle (#29732): the link
/// holds it twice, gives one profile, and follows the wall instead of being marked lost.
#[test]
fn a_round_wall_seen_along_its_axis_keeps_its_link() {
    let halves = |c: Vec2, r: f64| {
        let (a, b) = (c + Vec2::X * r, c - Vec2::X * r);
        vec![LinkGeom::Arc { c, a, b }, LinkGeom::Arc { c, a: b, b: a }]
    };
    let whole = |c: Vec2, r: f64| vec![LinkGeom::Circle(c, r)];
    let twice = |rim: Vec<LinkGeom>| [rim.clone(), rim].concat();
    let (at, moved_to) = (Vec2::new(30.0, 5.0), Vec2::new(31.0, 4.5));
    for (name, was, now) in [
        ("whole rims", twice(whole(at, 4.0)), twice(whole(moved_to, 4.3))),
        ("rims in halves", twice(halves(at, 4.0)), twice(halves(moved_to, 4.3))),
        // The second rim comes a rounding error off the first.
        ("rounding", [whole(at, 4.0), whole(at + Vec2::new(4e-15, 0.0), 4.0 - 4e-16)].concat(), twice(whole(moved_to, 4.3))),
    ] {
        let mut sk = Sketch::new();
        let link = sk.add_link(LinkKind::Project, face(), &was).unwrap();
        let ids = |sk: &Sketch| sk.link_curves(&link).iter().map(|c| sk.curves[*c].id.clone()).collect::<Vec<_>>();
        let before = ids(&sk);
        assert_eq!((before.len(), crate::find_profiles(&sk).len()), (was.len(), 1), "{name}");
        for (step, fresh) in [("read again", &was), ("moved and resized", &now)] {
            let updated = sk.update_link(&link, fresh);
            assert!(updated.is_ok(), "{name}, {step}: {updated:?}");
            assert!(!sk.link(&link).unwrap().lost, "{name}, {step}");
            assert_eq!(ids(&sk), before, "{name}, {step}");
        }
        for curve in sk.link_curves(&link) {
            let r = sk.radius(curve).unwrap();
            assert!((r - 4.3).abs() < 1e-9, "{name}: {r}");
        }
        assert_eq!(crate::find_profiles(&sk).len(), 1, "{name}");
    }
    // Two circles that really differ and cross are still refused.
    let mut sk = Sketch::new();
    let link = sk.add_link(LinkKind::Project, face(), &twice(whole(at, 4.0))).unwrap();
    assert!(sk.update_link(&link, &[whole(at, 4.0), whole(at + Vec2::X * 1e-3, 4.0)].concat()).is_err());
    assert!(sk.link(&link).unwrap().lost);
}

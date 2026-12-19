//! The `primitives` example's checks as a test: box, cylinder, cone, pyramid, sphere and
//! torus are closed manifold solids with the analytic Euler characteristic, volume, area
//! and bounding box.

#[path = "../examples/primitives/checks.rs"]
#[allow(dead_code)] // the example also uses its per-check detail (--json)
mod checks;

#[test]
fn complete_spheres_and_tori_have_analytic_properties() {
    let specs = checks::curved_specs();
    for name in ["sphere r3", "sphere r3 (no pole)", "torus R5 r1.5"] {
        let spec = specs.iter().find(|spec| spec.name == name).unwrap();
        checks::check(spec).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn primitives_are_closed_solids_with_analytic_properties() {
    let failures: Vec<String> = checks::specs()
        .iter()
        .filter_map(|s| checks::check(s).err().map(|e| format!("{}: {e}", s.name)))
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn precise_sphere_properties_scale_and_translate() {
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::mass::integrator::properties::{
        brep_properties, MassPropertyBehavior, PropertyAttributes,
    };
    use solidcore::primitive::api_primitives::{
        create_sphere, create_sphere_no_pole_with_tolerance,
    };
    use solidcore::query::brep::{calculate_bounding_box, BoundingBoxOptions};
    use solidcore::{math::Vec3, Kernel};

    // At radius 3 the analytic area and volume are equal, so also test radii
    // that distinguish the two properties and their different scaling laws.
    for (center, radius) in [(Vec3::ZERO, 2.0), (Vec3::new(1.0, -2.0, 0.5), 5.0)] {
        for no_pole in [false, true] {
            // 1.0.1's error scales cannot converge at 1e-10 on a sphere (WR-472)
            let mut k = Kernel::default();
            let mut b = if no_pole {
                create_sphere_no_pole_with_tolerance(&mut k, center, radius, 1e-9)
            } else {
                create_sphere(&mut k, center, radius)
            }
            .unwrap();
            let bbox = calculate_bounding_box(&k, &b, BoundingBoxOptions::default()).unwrap();
            let store = AttributeStore::default();
            let key_of = |_| ObjectKey(0);
            let properties = brep_properties(
                &k,
                &mut b,
                1e-10,
                bbox.mid(),
                MassPropertyBehavior::default(),
                &PropertyAttributes {
                    store: &store,
                    key_of: &key_of,
                },
            )
            .unwrap();
            let area = 4.0 * std::f64::consts::PI * radius * radius;
            let volume = area * radius / 3.0;
            assert!((properties.area - area).abs() <= checks::REL_TOL * area);
            assert!((properties.volume - volume).abs() <= checks::REL_TOL * volume);
        }
    }
}

#[test]
fn partial_spheres_and_tori_have_analytic_properties() {
    let specs = checks::curved_specs();
    for name in ["partial sphere r3 0..90", "partial torus R5 r1.5 0..90"] {
        let spec = specs.iter().find(|spec| spec.name == name).unwrap();
        checks::check(spec).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn pole_free_sphere_tolerance_is_explicit_and_validated() {
    use solidcore::primitive::api_primitives::{
        create_sphere_no_pole, create_sphere_no_pole_with_tolerance,
    };
    use solidcore::{Kernel, SolidError};
    let center = solidcore::math::Vec3::ZERO;
    let mut k = Kernel::default();
    for tolerance in [
        0.0,
        -1e-9,
        solidcore::math::EFF_ZERO,
        f64::NAN,
        f64::INFINITY,
    ] {
        assert!(matches!(
            create_sphere_no_pole_with_tolerance(&mut k, center, 3.0, tolerance),
            Err(SolidError::InvalidInput { .. })
        ));
    }
    let default = create_sphere_no_pole(&mut k, center, 3.0).unwrap();
    let explicit = create_sphere_no_pole_with_tolerance(&mut k, center, 3.0, 1e-9).unwrap();
    assert_eq!(default.tolerance(), 1e-5);
    assert_eq!(explicit.tolerance(), 1e-9);
    assert_eq!(default.face_list().len(), explicit.face_list().len());
    assert_eq!(default.edge_list().len(), explicit.edge_list().len());
    assert_eq!(default.vertex_list().len(), explicit.vertex_list().len());
    for (id, edgeuse) in explicit.edgeuses().iter() {
        let Some(face) = solidcore::topology::edgeuse::p1::face(&explicit, id).unwrap() else {
            continue;
        };
        let edge = explicit.edge(edgeuse.edge.unwrap()).unwrap();
        let curve = edge.curve.as_ref().unwrap();
        let trim = solidcore::topology::edgeuse::p1::uv_trim_curve(&explicit, id)
            .unwrap()
            .0
            .unwrap();
        let surface = explicit.face(face).unwrap().surface.as_ref().unwrap();
        for sample in 0..=32 {
            let t = edge.interval.evaluate(f64::from(sample) / 32.0);
            let uv = trim.evaluate_point(&k, t).unwrap();
            let on_surface = surface
                .evaluate_point(&k, solidcore::math::Point2::new(uv.x, uv.y))
                .unwrap();
            let on_edge = curve.evaluate_point(&k, t).unwrap();
            assert!(on_surface.distance(on_edge) <= 1e-9, "{id:?} at {t}");
        }
    }
    let next_default = create_sphere_no_pole(&mut k, center, 3.0).unwrap();
    assert_eq!(next_default.tolerance(), default.tolerance());
}

/// tangency-labs/solidcraft#18634: a box is judged by its size, not by its distance from
/// the origin. Each cube here is many times the B-rep tolerance (1e-5) on every side and
/// its far corner is exact in f64 (`c + s` rounds to within 1e-6 of the true sum at every
/// offset below), so it exists; before the fix `create_box` refused the rows at about
/// 1e-9 times the offset and below ("surface degenerates to a curve/point", whose floors
/// scaled with `1 + |coord|`), and built the rows between that and about
/// `sqrt(1e-12 * offset)` with faces the level-2 check reported as crossing or missing a
/// seam (`is_periodic`'s position test scaled the same way).
#[test]
fn boxes_far_from_the_origin_build_closed_and_valid() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_box, create_cylindrical_box};
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::Kernel;

    // sides from 2e-4 (above the level-2 check's degenerate-point tolerance, 1e-4, as at
    // the origin) to the 5e3 cube at 1e12 of the issue
    let rows: [(f64, &[f64]); 7] = [
        (1e3, &[2e-4, 1e-2, 1.0]),
        (1e4, &[2e-4, 1e-3]),
        (1e5, &[2e-4, 3e-4, 1e-2]),
        (1e6, &[2e-4, 1e-3, 1.5e-3]),
        (1e7, &[1e-3, 1e-2]),
        (1e8, &[1e-3, 1e-2, 1e-1]),
        (1e12, &[5e3]),
    ];
    let mut failures = Vec::new();
    for (c, sides) in rows {
        for &s in sides {
            let at = Point3::new(c, c, c);
            // the exact rounding error of the far corner `c + s` (Knuth's TwoSum)
            let sum = c + s;
            let back = sum - c;
            assert!(
                ((c - (sum - back)) + (s - back)).abs() < 1e-6,
                "{s:e} at {c:e}"
            );
            let k = &mut Kernel::default();
            match create_box(k, at, s, s, s) {
                Err(e) => failures.push(format!("box {s:e} at {c:e}: {e}")),
                Ok(mut b) => {
                    let counts = (
                        b.face_list().len(),
                        b.edge_list().len(),
                        b.vertex_list().len(),
                    );
                    let check = check_brep(k, &mut b, CheckLevel::Level2).unwrap();
                    if counts != (6, 12, 8) || !check.is_valid() {
                        failures.push(format!(
                            "box {s:e} at {c:e}: {counts:?} {:?}",
                            check.lines()
                        ));
                    }
                }
            }
        }
    }
    // quarter cylindrical boxes (length, inner and outer radius) at the same offsets: their
    // cylinder faces' tangent test scaled with the corner's position too
    for c in [1e3, 1e6, 1e8] {
        for (length, inner, outer) in [(1.0, 1.0, 2.0), (1e-3, 1.0, 2.0), (1.0, 1e-3, 2e-3)] {
            let at = Point3::new(c, c, c);
            let k = &mut Kernel::default();
            let row = format!("cylindrical box {length:e} x {inner:e}..{outer:e} at {c:e}");
            match create_cylindrical_box(k, at, length, inner, outer, 0.0, 90.0) {
                Err(e) => failures.push(format!("{row}: {e}")),
                Ok(mut b) => {
                    let faces = b.face_list().len();
                    let check = check_brep(k, &mut b, CheckLevel::Level2).unwrap();
                    if faces != 6 || !check.is_valid() {
                        failures.push(format!("{row}: {faces} {:?}", check.lines()));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// tangency-labs/solidcraft#18634, the issue's second table: cubes of 1e-4 and 5e-5 at
/// (1e4, 1e4, 1e4), at or below the level-2 check's degenerate-point tolerance (1e-4).
/// Their answer is the one the same cube gets at the origin (the same face, edge and
/// vertex counts and level-2 verdict, or the same refusal), so where the cube is does not
/// decide it.
#[test]
fn small_boxes_at_1e4_answer_as_at_the_origin() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::Kernel;

    let answer = |at: Point3, s: f64| -> Result<((usize, usize, usize), bool), String> {
        let k = &mut Kernel::default();
        let mut b = create_box(k, at, s, s, s).map_err(|e| e.to_string())?;
        let counts = (
            b.face_list().len(),
            b.edge_list().len(),
            b.vertex_list().len(),
        );
        Ok((
            counts,
            check_brep(k, &mut b, CheckLevel::Level2)
                .unwrap()
                .is_valid(),
        ))
    };
    for s in [1e-4, 5e-5] {
        let near = answer(Point3::new(0.0, 0.0, 0.0), s);
        let far = answer(Point3::new(1e4, 1e4, 1e4), s);
        assert_eq!(far, near, "{s:e}");
    }
}

/// Linear sweeps stitch walls and caps from identical profile curves, so pass 1 stitches at
/// `brep.tolerance()` (1e-5) rather than `2 * brep.tolerance()` (2e-5). Valid profile edges
/// and distinct parallel segments separated by `(1e-5, 2e-5]` must neither be squeezed out
/// (leaving an open solid) nor welded across the gap (`SmBrep::Test #2` / `SmFace::Test #33`).
#[test]
fn linear_sweep_preserves_edges_and_gaps_between_one_and_two_zone_tolerances() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::mass::integrator::properties::{
        brep_properties, MassPropertyBehavior, PropertyAttributes,
    };
    use solidcore::math::Vec3;
    use solidcore::query::brep::{calculate_bounding_box, BoundingBoxOptions};
    use solidcore::sweep::api_brep::create_linear_sweep;
    use solidcore::topology::brep::p2::is_manifold_solid;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::Kernel;

    let assert_solid = |label: &str,
                        k: &mut Kernel,
                        b: &mut solidcore::topology::Brep,
                        counts: [usize; 3],
                        expected_vol: f64| {
        let check = check_brep(k, b, CheckLevel::Level2).unwrap();
        assert!(
            is_manifold_solid(b).unwrap(),
            "{label}: not a closed solid (faces={}, edges={}, verts={}, check={:?})",
            b.face_list().len(),
            b.edge_list().len(),
            b.vertex_list().len(),
            check.lines()
        );
        assert!(check.is_valid(), "{label}: {:?}", check.lines());
        assert_eq!(
            [
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len()
            ],
            counts,
            "{label}: unexpected topology counts"
        );
        let bbox = calculate_bounding_box(k, &*b, BoundingBoxOptions::default()).unwrap();
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let props = brep_properties(
            k,
            b,
            1e-10,
            bbox.mid(),
            MassPropertyBehavior::default(),
            &PropertyAttributes {
                store: &store,
                key_of: &key_of,
            },
        )
        .unwrap();
        // Tolerance 1e-6 is >200x smaller than the narrow feature volume 20*d >= 2.2e-4.
        assert!(
            (props.volume - expected_vol).abs() < 1e-6,
            "{label}: volume={} expected={expected_vol}",
            props.volume
        );
    };

    let poly = |pts: &[[f64; 2]]| -> Vec<Curve> {
        pts.windows(2)
            .map(|w| {
                Curve::from(
                    Line::create_line_segment(
                        3,
                        Vec3::new(w[0][0], w[0][1], 0.0),
                        Vec3::new(w[1][0], w[1][1], 0.0),
                        None,
                    )
                    .unwrap(),
                )
            })
            .collect()
    };

    for d in [1.1e-5, 1.3169768e-5, 1.9e-5] {
        // (1) Profile with a micro-step of width d in (1e-5, 2e-5]:
        let step_curves = poly(&[
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 30.0],
            [0.0, 30.0],
            [0.0, 16.0],
            [-d, 16.0],
            [-d, 14.0],
            [0.0, 14.0],
            [0.0, 0.0],
        ]);
        let refs: Vec<Option<&Curve>> = step_curves.iter().map(Some).collect();
        let mut k = Kernel::default();
        let mut b = create_linear_sweep(&mut k, &refs, Vec3::Z, 10.0, true).unwrap();
        assert_solid(
            &format!("step d={d:e}"),
            &mut k,
            &mut b,
            [10, 24, 16],
            9000.0 + 20.0 * d,
        );

        // (2) Profile with an inner notch stopping d short of the outer wall (parallel edges d apart):
        let gap_curves = poly(&[
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 30.0],
            [0.0, 30.0],
            [0.0, 16.0],
            [30.0 - d, 16.0],
            [30.0 - d, 14.0],
            [0.0, 14.0],
            [0.0, 0.0],
        ]);
        let gap_refs: Vec<Option<&Curve>> = gap_curves.iter().map(Some).collect();
        let mut k = Kernel::default();
        let mut b = create_linear_sweep(&mut k, &gap_refs, Vec3::Z, 10.0, true).unwrap();
        assert_solid(
            &format!("gap d={d:e}"),
            &mut k,
            &mut b,
            [10, 24, 16],
            8400.0 + 20.0 * d,
        );

        // (3) Standalone narrow sliver rectangle of width d in (1e-5, 2e-5]:
        let sliver_curves = poly(&[
            [-14.625 - d, -1.0],
            [-14.625, -1.0],
            [-14.625, 1.0],
            [-14.625 - d, 1.0],
            [-14.625 - d, -1.0],
        ]);
        let sliver_refs: Vec<Option<&Curve>> = sliver_curves.iter().map(Some).collect();
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut b = create_linear_sweep(&mut k, &sliver_refs, Vec3::Z, 10.0, true).unwrap();
        assert_solid(
            &format!("sliver d={d:e}"),
            &mut k,
            &mut b,
            [6, 12, 8],
            20.0 * d,
        );

        // (4) Outer rectangle with a narrow sliver inner hole of width d in (1e-5, 2e-5]:
        let mut hole_curves = poly(&[
            [-16.5, -47.5],
            [16.5, -47.5],
            [16.5, 47.5],
            [-16.5, 47.5],
            [-16.5, -47.5],
        ]);
        hole_curves.extend(poly(&[
            [-14.625 - d, -1.0],
            [-14.625 - d, 1.0],
            [-14.625, 1.0],
            [-14.625, -1.0],
            [-14.625 - d, -1.0],
        ]));
        let hole_refs: Vec<Option<&Curve>> = hole_curves.iter().map(Some).collect();
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut b = create_linear_sweep(&mut k, &hole_refs, Vec3::Z, 10.0, true).unwrap();
        assert_solid(
            &format!("sliver hole d={d:e}"),
            &mut k,
            &mut b,
            [10, 24, 16],
            31350.0 - 20.0 * d,
        );
    }
}

/// A line swept along a direction that is neither square nor parallel to it sweeps a flat
/// parallelogram, so its wall is a plane (#31191). The rectangle `|a| <= 2`, `|b| <= 1.5` on
/// the plane through `(-2, -1, -8)` with the orthonormal axes `e1 = (2, 1, 2)/3` and
/// `e2 = (-2, 2, 1)/3`, swept by `d = (4, 2, 18)`: with `n = e1 x e2 = (-1, -2, 2)/3` the
/// prism's volume is `12 d.n = 12 * 28/3 = 112`, and its area is the two caps and the four
/// parallelograms, `24 + 2 |4 e1 x d| + 2 |3 e2 x d| = 24 + 112 sqrt(5)/3 + 20 sqrt(29)`
/// (`e1 x d = (14, -28, 0)/3`, `e2 x d = (34, 40, -12)/3`).
#[test]
fn an_oblique_linear_sweep_of_a_rectangle_is_a_prism_of_planes() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::geom::vector2d::Vec2;
    use solidcore::mass::integrator::properties::{
        brep_properties, MassPropertyBehavior, PropertyAttributes,
    };
    use solidcore::math::Vec3;
    use solidcore::query::brep::{
        calculate_bounding_box, evaluate_surface_normal, BoundingBoxOptions,
    };
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::sweep::api_brep::create_linear_sweep;
    use solidcore::topology::brep::p2::is_manifold_solid;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::topology::Brep;
    use solidcore::Kernel;

    let e1 = Vec3::new(2.0, 1.0, 2.0) / 3.0;
    let e2 = Vec3::new(-2.0, 2.0, 1.0) / 3.0;
    let origin = Vec3::new(-2.0, -1.0, -8.0);
    let at = |a: f64, b: f64| origin + e1 * a + e2 * b;
    let corners = [
        at(-2.0, -1.5),
        at(2.0, -1.5),
        at(2.0, 1.5),
        at(-2.0, 1.5),
        at(-2.0, -1.5),
    ];
    let curves: Vec<Curve> = corners
        .windows(2)
        .map(|w| Curve::from(Line::create_line_segment(3, w[0], w[1], None).unwrap()))
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let planes = |b: &Brep| {
        b.face_list()
            .iter()
            .filter(|&&f| {
                b.face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)))
            })
            .count()
    };
    let properties = |k: &mut Kernel, b: &mut Brep| {
        let bbox = calculate_bounding_box(k, &*b, BoundingBoxOptions::default()).unwrap();
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let props = brep_properties(
            k,
            b,
            1e-12,
            bbox.mid(),
            MassPropertyBehavior::default(),
            &PropertyAttributes {
                store: &store,
                key_of: &key_of,
            },
        )
        .unwrap();
        (props.volume, props.area)
    };
    let assert_prism = |label: &str, k: &mut Kernel, b: &mut Brep, volume: f64, area: f64| {
        let check = check_brep(k, b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{label}: {:?}", check.lines());
        assert!(is_manifold_solid(b).unwrap(), "{label}: not a closed solid");
        assert_eq!(
            [
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len()
            ],
            [6, 12, 8],
            "{label}"
        );
        assert_eq!(planes(b), 6, "{label}: every face of the prism is a plane");
        let (v, a) = properties(k, b);
        assert!((v - volume).abs() <= 1e-9 * volume, "{label}: volume {v}");
        assert!((a - area).abs() <= 1e-9 * area, "{label}: area {a}");
    };

    let d = Vec3::new(4.0, 2.0, 18.0);
    let volume = 112.0;
    let area = 24.0 + 112.0 * 5.0_f64.sqrt() / 3.0 + 20.0 * 29.0_f64.sqrt();

    // the capped sweep, with and against the given direction
    for (label, dir, dist) in [
        ("oblique", d, d.length()),
        ("oblique, negative distance", -d, -d.length()),
    ] {
        let mut k = Kernel::default();
        let mut b = create_linear_sweep(&mut k, &refs, dir, dist, true).unwrap();
        assert_prism(label, &mut k, &mut b, volume, area);
    }

    // far from the origin and a thousand times the size, the walls are planes as well
    {
        let far = Vec3::new(2.0e6, -3.0e6, 1.0e6);
        let big: Vec<Curve> = corners
            .windows(2)
            .map(|w| {
                Curve::from(
                    Line::create_line_segment(3, far + w[0] * 1e3, far + w[1] * 1e3, None).unwrap(),
                )
            })
            .collect();
        let big_refs: Vec<Option<&Curve>> = big.iter().map(Some).collect();
        let mut k = Kernel::default();
        let mut b = create_linear_sweep(&mut k, &big_refs, d, d.length() * 1e3, true).unwrap();
        assert_prism("far and large", &mut k, &mut b, volume * 1e9, area * 1e6);
    }

    // the profile swept square to its plane is the box it was: six planes, 4 x 3 x 5
    {
        let mut k = Kernel::default();
        let mut b = create_linear_sweep(&mut k, &refs, e1.cross(e2), 5.0, true).unwrap();
        assert_prism("square", &mut k, &mut b, 60.0, 94.0);
    }

    // A sliver wall wider than the B-rep's tolerance (1e-5) is a plane as well: the 30 x 30
    // square with a step 1.5e-5 deep, swept at 45 degrees in the plane of the step's two
    // short lines, whose parallelograms are 1.5e-5 sin 45 = 1.06e-5 wide. The 30 long lines
    // beside them are oblique too, the other four square to the sweep. The volume is the
    // profile's area times the rise, (900 + 2 * 1.5e-5) * 10.
    {
        let w = 1.5e-5;
        let step = [
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 30.0],
            [0.0, 30.0],
            [0.0, 16.0],
            [-w, 16.0],
            [-w, 14.0],
            [0.0, 14.0],
            [0.0, 0.0],
        ];
        let step: Vec<Curve> = step
            .windows(2)
            .map(|p| {
                Curve::from(
                    Line::create_line_segment(
                        3,
                        Vec3::new(p[0][0], p[0][1], 0.0),
                        Vec3::new(p[1][0], p[1][1], 0.0),
                        None,
                    )
                    .unwrap(),
                )
            })
            .collect();
        let step_refs: Vec<Option<&Curve>> = step.iter().map(Some).collect();
        let slant = Vec3::new(1.0, 0.0, 1.0);
        let mut k = Kernel::default();
        let mut b =
            create_linear_sweep(&mut k, &step_refs, slant, slant.length() * 10.0, true).unwrap();
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "sliver walls: {:?}", check.lines());
        assert!(
            is_manifold_solid(&b).unwrap(),
            "sliver walls: not a closed solid"
        );
        assert_eq!(b.face_list().len(), 10, "sliver walls");
        assert_eq!(planes(&b), 10, "sliver walls");
        let (v, _) = properties(&mut k, &mut b);
        let want = (900.0 + 2.0 * w) * 10.0;
        assert!((v - want).abs() <= 1e-9 * want, "sliver walls: volume {v}");
    }

    // A parallelogram no wider than the B-rep's tolerance (1e-5) either way is made no
    // plane, and is swept as before: a line of length 1 swept 5 at an angle whose sine is
    // 5e-6 (5e-6 between the lines its ends sweep), and a line of length 10 swept 1e-5 at
    // 45 degrees (7.1e-6 between the line and its far copy).
    for (label, end, dir, dist) in [
        (
            "nearly along the sweep",
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 5e-6, 0.0),
            5.0,
        ),
        (
            "a sweep shorter than the tolerance across",
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            1e-5,
        ),
    ] {
        let line =
            Curve::from(Line::create_line_segment(3, Vec3::new(0.0, 0.0, 0.0), end, None).unwrap());
        let mut k = Kernel::default();
        let b = create_linear_sweep(&mut k, &[Some(&line)], dir, dist, false).unwrap();
        assert_eq!(planes(&b), 0, "{label}: the sliver is made no plane");
    }

    // without caps the four walls are an open sheet of planes, each facing along
    // `t x d` (its line's direction crossed with the sweep's)
    {
        let mut k = Kernel::default();
        let mut b = create_linear_sweep(&mut k, &refs, d, d.length(), false).unwrap();
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "open: {:?}", check.lines());
        assert_eq!(b.face_list().len(), 4);
        assert_eq!(planes(&b), 4, "open: every wall is a plane");
        let mut seen = [false; 4];
        for &f in b.face_list() {
            let surface = b.face(f).unwrap().surface.as_ref();
            let normal = evaluate_surface_normal(&k, surface, Vec2::new(0.5, 0.5)).unwrap();
            // the wall whose line is square to this normal and whose plane holds the line
            let wall = corners
                .windows(2)
                .position(|w| {
                    let t = (w[1] - w[0]).unitize().unwrap();
                    let across = t.cross(d).unitize().unwrap();
                    (normal - across).length() < 1e-12
                })
                .unwrap_or_else(|| panic!("open: a wall faces {normal:?}, along no t x d"));
            assert!(
                !seen[wall],
                "open: two walls face along t x d of line {wall}"
            );
            seen[wall] = true;
        }
    }
}

/// Regression for #30032: spheres of radius 9900 mm or larger whose south pole sits at or within
/// 0.01 mm of the world origin must pass full Level-2 B-rep validation (`check_brep`) and match
/// the analytic volume `4/3 pi r^3`.
#[test]
fn large_spheres_with_south_pole_at_origin_pass_validation_and_match_volume() {
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::mass::integrator::properties::{
        brep_properties, MassPropertyBehavior, PropertyAttributes,
    };
    use solidcore::math::Vec3;
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use solidcore::primitive::api_primitives::create_sphere;
    use solidcore::query::brep::{calculate_bounding_box, BoundingBoxOptions};
    use solidcore::topology::brep::p2::is_manifold_solid;
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::Kernel;

    let cases = [
        ("r=9500 pole at origin", Vec3::new(0.0, 0.0, 9500.0), 9500.0),
        ("r=9900 pole at origin", Vec3::new(0.0, 0.0, 9900.0), 9900.0),
        (
            "r=10000 pole at origin",
            Vec3::new(0.0, 0.0, 10000.0),
            10000.0,
        ),
        (
            "r=40000 pole at origin",
            Vec3::new(0.0, 0.0, 40000.0),
            40000.0,
        ),
        (
            "r=10000 pole at z=-0.001",
            Vec3::new(0.0, 0.0, 9999.999),
            10000.0,
        ),
        (
            "r=10000 pole at z=+0.01",
            Vec3::new(0.0, 0.0, 10000.01),
            10000.0,
        ),
        (
            "r=10000 pole at x=+0.001",
            Vec3::new(0.001, 0.0, 10000.0),
            10000.0,
        ),
    ];

    for (label, center, radius) in cases {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut b = create_sphere(&mut k, center, radius)
            .unwrap_or_else(|e| panic!("{label}: create_sphere failed: {e:?}"));
        let f = b.faces().ids().next().unwrap();
        let loops = solidcore::topology::face::p2::loops(&b, f, false, None).unwrap();
        assert_eq!(loops.len(), 1, "{label}");
        let orient = solidcore::topology::face::p3::compute_loop_orientation(
            &k, &mut b, f, loops[0], None, false,
        )
        .unwrap();
        assert_eq!(orient, OrientType::Same, "{label}: bad loop orientation");

        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(
            check.is_valid(),
            "{label}: check_brep failed: {:?}",
            check.lines()
        );
        assert!(is_manifold_solid(&b).unwrap(), "{label}: not manifold");

        let bbox = calculate_bounding_box(&k, &b, BoundingBoxOptions::default()).unwrap();
        let store = AttributeStore::default();
        let key_of = |_| ObjectKey(0);
        let props = brep_properties(
            &k,
            &mut b,
            1e-9,
            bbox.mid(),
            MassPropertyBehavior::default(),
            &PropertyAttributes {
                store: &store,
                key_of: &key_of,
            },
        )
        .unwrap();
        let expected_vol = (4.0 / 3.0) * std::f64::consts::PI * radius * radius * radius;
        assert!(
            (props.volume - expected_vol).abs() <= 1e-8 * expected_vol,
            "{label}: volume {} != expected {}",
            props.volume,
            expected_vol
        );
    }
}

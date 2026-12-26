use super::super::*;
use super::*;
use crate::eval::Surface;
use crate::geom::certified::{next_down, next_up};

#[test]
fn screen_bounds_and_witnesses_preserve_a_sub_ulp_viewport_offset() {
    // At this viewport's centre, the exact screen x is world x. Adding 1
    // before cancelling the viewport origin rounds 2^-54 away.
    let mut proj = Proj {
        matrix: [
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.],
            [0., 0., 0., 1.],
        ],
        origin: [-1., -1.],
        size: [2., 2.],
    };
    let x = f64::EPSILON * 0.25;
    let world = HPoint::weighted(Vec3::new(x, 0., 0.), 1.);
    let bounds = screen::project_bounds(&proj, std::iter::once(enclosed_control(&world)))
        .unwrap()
        .unwrap();
    let includes = region(true, [x * 0.5, -1.], [1., 1.]);
    let misses = region(true, [-1., -1.], [x * 0.5, 1.]);
    assert!(bounds[0] <= x && x <= bounds[2]);
    assert!(!visibility_outside(&includes, bounds));
    assert!(witness_visible(
        &proj,
        &includes,
        world,
        enclosed_control(&world),
        &mut 100,
        &mut |_, _| Ok(true)
    )
    .unwrap());
    assert!(!witness_visible(
        &proj,
        &misses,
        world,
        enclosed_control(&world),
        &mut 100,
        &mut |_, _| panic!("out-of-region witness")
    )
    .unwrap());

    // A translated view puts this point at 1 + 2^-54, between adjacent
    // floats. Even the nearest rounded coordinate (1) is inside this box.
    proj.matrix[3][0] = 1.;
    let rounded_only = region(true, [0., -1.], [1., 1.]);
    assert!(!witness_visible(
        &proj,
        &rounded_only,
        world,
        enclosed_control(&world),
        &mut 100,
        &mut |_, _| panic!("ambiguous witness")
    )
    .unwrap());
}

#[test]
fn material_witness_keeps_tensor_evaluation_roundoff_before_projection() {
    // At u=1/2 the exact linear blend is 1/2 + 2^-56, which rounds to 1/2.
    let mut face = square_with_hole();
    let tile = &mut face.tiles[0];
    for (point, x) in tile
        .controls
        .iter_mut()
        .zip([1., f64::EPSILON / 8., 1., f64::EPSILON / 8.])
    {
        point.x = x;
    }
    let at = [0.5, 0.5];
    assert_eq!(eval_tile(tile, at).unwrap().x, 0.5);
    let [x, _, _, _] = enclosed_tile_value(tile, at).unwrap();
    assert!(x.lo <= 0.5 && x.hi > 0.5);
}

// These callbacks classify an occlusion hull in its XY plane. Use all of
// each original control enclosure just as the real display callback does.
fn hull_uv_bounds(controls: &[[[f64; 2]; 4]]) -> [f64; 4] {
    controls.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |mut bounds, control| {
            let [x, y, _, w] = control.map(|[lo, hi]| Interval { lo, hi });
            for (i, v) in [x, y].into_iter().enumerate() {
                let r = v.div(w);
                bounds[i] = bounds[i].min(r.lo);
                bounds[i + 2] = bounds[i + 2].max(r.hi);
            }
            bounds
        },
    )
}

#[test]
fn child_hull_and_occlusion_enclose_the_exact_half_blend() {
    let mut tile = square_with_hole().tiles.remove(0);
    for (point, x) in tile
        .controls
        .iter_mut()
        .zip([1., f64::EPSILON / 8., 1., f64::EPSILON / 8.])
    {
        point.x = x;
    }
    // In the right half, the largest x is precisely 1/2 + 2^-56.
    let [_, child] = split_tile(&tile, 0, &mut 1_000_000).unwrap();
    let control = child.bounded_controls().next().unwrap();
    assert!(control[0].lo <= 0.5 && control[0].hi > 0.5);
    let hull = child.occlusion_controls(&mut 1_000_000).unwrap();
    assert!(hull.iter().any(|point| point[0][1] > 0.5));
}

#[test]
fn lasso_parity_and_contact_survive_overflow_and_underflow() {
    for scale in [1e200, 1e-200] {
        let triangle = lasso(&[[0., 0.], [scale, scale], [0., scale]]);
        assert!(!contains(&triangle, [0.75 * scale, 0.25 * scale]));
        assert!(contains(&triangle, [0.25 * scale, 0.75 * scale]));
    }
    let huge = lasso(&[[0., 0.], [1e200, 1e200], [0., 1e200]]);
    assert!(!contains(&huge, [2e150, 1e150]));
    let (a, b) = ([1e308, 1.], [-1e308, -1.]);
    let rect = [-1., -0.1, 1., 0.1];
    let diagonal = lasso(&[a, b, [-1e308, 1.]]);
    assert!(segment_touches_box(a, b, rect));
    assert!(!visibility_outside(&diagonal, rect));
    assert!(!segment_touches_box(a, b, [-1., 0.2, 1., 0.3]));
}

#[test]
fn face_visibility_searches_interior_beyond_the_initial_hidden_witnesses() {
    let face = square_with_hole();
    for area in [
        region(false, [-1.0, -1.0], [21.0, 21.0]),
        region(true, [-1.0, -1.0], [21.0, 21.0]),
        lasso(&[
            pos2(-1.0, -1.0),
            pos2(21.0, -1.0),
            pos2(21.0, 21.0),
            pos2(-1.0, 21.0),
        ]),
    ] {
        let mut visible = |point: Vec3, budget: &mut usize| {
            spend(budget, 1)?;
            Ok(point.x > 4.9 && point.x < 5.1 && point.y > 9.9 && point.y < 10.1)
        };
        let mut uncertified = |_: &[[[f64; 2]; 4]], budget: &mut usize| {
            spend(budget, 1)?;
            Ok(false)
        };
        assert_eq!(
            face.has_visible(
                &projection(),
                &area,
                &mut 1_000_000,
                &mut visible,
                &mut uncertified
            ),
            Ok(true)
        );
    }
}
#[test]
fn root_corner_visibility_uses_exact_trimmed_material_before_depth_passes() {
    let mut face = square_with_hole();
    let area = region(false, [-1.0, -1.0], [21.0, 21.0]);
    let near_corner = |point: Vec3| {
        (0.00015..0.00016).contains(&point.x) && (0.00015..0.00016).contains(&point.y)
    };
    let mut visible = |point: Vec3, _: &mut usize| Ok(near_corner(point));
    let mut hull_calls = 0;
    let mut uncertified = |_: &[[[f64; 2]; 4]], _: &mut usize| {
        hull_calls += 1;
        Ok(false)
    };
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 64_000,
            &mut visible,
            &mut uncertified
        ),
        Ok(true)
    );
    assert_eq!(hull_calls, 1, "the root witness avoids subdivision");

    let mut cancelled = |point: Vec3, _: &mut usize| {
        if near_corner(point) {
            Err(QueryError::Cancelled)
        } else {
            Ok(false)
        }
    };
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 64_000,
            &mut cancelled,
            &mut |_, _| Ok(false)
        ),
        Err(QueryError::Cancelled)
    );

    face.trims.extend(wire(&[
        [0.00014, 0.00014],
        [0.00017, 0.00014],
        [0.00017, 0.00017],
        [0.00014, 0.00017],
    ]));
    assert_eq!(
        face.root_corner_visible(
            &projection(),
            &area,
            &face.tiles[0],
            &mut 64_000,
            &mut visible
        ),
        Ok(false)
    );
}
#[test]
fn face_visibility_holes_and_certificates_are_distinct_from_hidden_samples() {
    let face = square_with_hole();
    let mut visible = |_: Vec3, _: &mut usize| Ok(true);
    let mut uncertified = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(
            &projection(),
            &region(true, [9.0, 9.0], [11.0, 11.0]),
            &mut 1_000_000,
            &mut visible,
            &mut uncertified
        ),
        Ok(false)
    );
    let mut hidden = |_: Vec3, _: &mut usize| Ok(false);
    let area = region(false, [-1.0, -1.0], [21.0, 21.0]);
    assert!(face
        .has_visible(
            &projection(),
            &area,
            &mut 1_000_000,
            &mut hidden,
            &mut uncertified
        )
        .is_err());
    let mut certified = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(true);
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 1_000_000,
            &mut hidden,
            &mut certified
        ),
        Ok(false)
    );
}
#[test]
fn face_visibility_lasso_exclusion_does_not_query_outside_material() {
    let mut face = square_with_hole();
    for tile in &mut face.tiles {
        for point in &mut tile.controls {
            point.x = 9.0 * point.w + point.x * 0.1;
            point.y = 15.0 * point.w + point.y * 0.1;
        }
    }
    let lasso = lasso(&[
        pos2(0.0, 0.0),
        pos2(20.0, 0.0),
        pos2(20.0, 20.0),
        pos2(12.0, 20.0),
        pos2(12.0, 8.0),
        pos2(8.0, 8.0),
        pos2(8.0, 20.0),
        pos2(0.0, 20.0),
    ]);
    let mut never = |_: Vec3, _: &mut usize| -> Result<bool> {
        panic!("lasso-excluded face must not query visibility")
    };
    let mut uncertified = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(
            &projection(),
            &lasso,
            &mut 1_000_000,
            &mut never,
            &mut uncertified
        ),
        Ok(false)
    );
}
#[test]
fn face_visibility_finds_folded_interior_without_a_visible_trim_in_the_region() {
    let controls = (0..3)
        .flat_map(|j| {
            (0..3).map(move |i| {
                HPoint::weighted(
                    Vec3::new(
                        if i == 1 && j == 1 { 40.0 } else { 0.0 },
                        f64::from(j) * 10.0,
                        f64::from(i),
                    ),
                    1.0,
                )
            })
        })
        .collect();
    let face = PreparedFace {
        trim_bounds: BTreeMap::new(),
        native_face: 0,
        tiles: vec![Tile {
            enclosed: None,
            degree: [2, 2],
            uv: [[0.0, 1.0], [0.0, 1.0]],
            controls,
        }],
        joins: Vec::new(),
        trims: wire(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
    };
    let mut visible = |point: Vec3, _: &mut usize| Ok(point.x > 9.0);
    let mut uncertified = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(
            &projection(),
            &region(false, [9.0, 9.0], [11.0, 11.0]),
            &mut 1_000_000,
            &mut visible,
            &mut uncertified
        ),
        Ok(true)
    );
}
#[test]
fn face_visibility_propagates_callback_and_shared_budget_errors() {
    let mut face = square_with_hole();
    // The full tile's centre is an interior material witness in this square.
    face.trims = wire(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    let area = region(true, [9.0, 9.0], [11.0, 11.0]);
    let mut visible = |_: Vec3, _: &mut usize| Ok(true);
    let mut uncertified = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(&projection(), &area, &mut 1, &mut visible, &mut uncertified),
        Err(QueryError::Budget)
    );

    let mut visibility_calls = 0;
    let mut failed = |_: Vec3, _: &mut usize| {
        visibility_calls += 1;
        Err(QueryError::Callback("visibility probe".into()))
    };
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 1_000_000,
            &mut failed,
            &mut uncertified
        ),
        Err(QueryError::Callback("visibility probe".into()))
    );
    assert!(visibility_calls > 0);

    let mut occlusion_calls = 0;
    let mut hidden = |_: Vec3, _: &mut usize| Ok(false);
    let mut failed_hull = |_: &[[[f64; 2]; 4]], _: &mut usize| {
        occlusion_calls += 1;
        Err(QueryError::Callback("occlusion probe".into()))
    };
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 1_000_000,
            &mut hidden,
            &mut failed_hull
        ),
        Err(QueryError::Callback("occlusion probe".into()))
    );
    assert!(occlusion_calls > 0);
}
fn projection() -> Proj {
    Proj {
        matrix: [
            [0.02, 0., 0., 0.],
            [0., -0.02, 0., 0.],
            [0., 0., 1., 0.],
            [-1., 1., 0., 1.],
        ],
        origin: [0.; 2],
        size: [100.; 2],
    }
}
fn region(crossing: bool, a: [f64; 2], b: [f64; 2]) -> Region {
    Region {
        bounds: [a[0], a[1], b[0], b[1]],
        crossing,
        lasso: Vec::new(),
    }
}
fn pos2(x: f64, y: f64) -> [f64; 2] {
    [x, y]
}
fn lasso(points: &[[f64; 2]]) -> Region {
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for &[x, y] in points {
        bounds = [
            bounds[0].min(x),
            bounds[1].min(y),
            bounds[2].max(x),
            bounds[3].max(y),
        ];
    }
    Region {
        bounds,
        lasso: points.to_vec(),
        crossing: false,
    }
}
fn wire(points: &[[f64; 2]]) -> Vec<Vec<HPoint>> {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| {
            vec![
                HPoint::weighted(Vec3::new(a[0], a[1], 0.0), 1.0),
                HPoint::weighted(Vec3::new(b[0], b[1], 0.0), 1.0),
            ]
        })
        .collect()
}
fn square_with_hole() -> PreparedFace {
    let mut trims = wire(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    trims.extend(wire(&[[8.0, 8.0], [8.0, 12.0], [12.0, 12.0], [12.0, 8.0]]));
    PreparedFace {
        trim_bounds: BTreeMap::new(),
        native_face: 7,
        tiles: vec![Tile {
            enclosed: None,
            degree: [1, 1],
            uv: [[0.0, 20.0], [0.0, 20.0]],
            controls: vec![
                HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(20.0, 0.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(0.0, 20.0, 0.0), 1.0),
                HPoint::weighted(Vec3::new(20.0, 20.0, 0.0), 1.0),
            ],
        }],
        trims,
        joins: Vec::new(),
    }
}
#[test]
fn screen_line_crossings_certify_the_world_enclosure_and_respect_trim_holes() {
    let face = square_with_hole();
    for (a, b) in [([1.0, 3.0], [19.0, 3.0]), ([3.0, 1.0], [3.0, 19.0])] {
        let area = region(true, a, b);
        assert!(face
            .visible_line_crossing(&projection(), &area, &mut 100_000, &mut |world, _| {
                assert!(world[2][0] <= 0. && 0. <= world[2][1]);
                assert!(world[..2].iter().all(|&[lo, hi]| lo > 0. && hi < 20.));
                Ok(true)
            })
            .unwrap());
        assert!(!face
            .visible_line_crossing(&projection(), &area, &mut 100_000, &mut |_, _| Ok(false))
            .unwrap());
    }
    // The projected line crosses only the hole at this trace's station.
    assert!(!face
        .visible_line_crossing(
            &projection(),
            &region(true, [9., 10.], [11., 10.]),
            &mut 100_000,
            &mut |_, _| panic!("the trim hole has no material witness")
        )
        .unwrap());
    assert!(!face
        .visible_line_crossing(
            &projection(),
            &region(true, [30., 10.], [40., 10.]),
            &mut 100_000,
            &mut |_, _| panic!("the crossing is outside the drag segment")
        )
        .unwrap());
}

#[test]
fn face_regions_find_material_without_touching_an_outline_and_exclude_holes() {
    let face = square_with_hole();
    assert_eq!(face.native_face, 7);
    assert_eq!(face.inside([4.0, 4.0], &mut 1_000_000).unwrap(), Some(true));
    assert_eq!(
        face.inside([10.0, 10.0], &mut 1_000_000).unwrap(),
        Some(false)
    );
    assert_eq!(face.inside([8.0, 10.0], &mut 1_000_000).unwrap(), None);
    assert!(face
        .takes(
            &projection(),
            &region(true, [3.0, 3.0], [5.0, 5.0]),
            &mut 1_000_000
        )
        .unwrap());
    assert!(!face
        .takes(
            &projection(),
            &region(true, [9.0, 9.0], [11.0, 11.0]),
            &mut 1_000_000
        )
        .unwrap());
    assert!(face
        .takes(
            &projection(),
            &region(false, [-1.0, -1.0], [21.0, 21.0]),
            &mut 1_000_000
        )
        .unwrap());
    assert!(!face
        .takes(
            &projection(),
            &region(false, [-1.0, -1.0], [19.0, 21.0]),
            &mut 1_000_000
        )
        .unwrap());
}
#[test]
fn face_regions_account_for_silhouettes_inside_the_surface_parameter_domain() {
    let controls = (0..3)
        .flat_map(|j| {
            (0..3).map(move |i| {
                HPoint::weighted(
                    Vec3::new(
                        if i == 1 && j == 1 { 40.0 } else { 0.0 },
                        f64::from(j) * 10.0,
                        f64::from(i),
                    ),
                    1.0,
                )
            })
        })
        .collect();
    let face = PreparedFace {
        trim_bounds: BTreeMap::new(),
        native_face: 0,
        tiles: vec![Tile {
            enclosed: None,
            degree: [2, 2],
            uv: [[0.0, 1.0], [0.0, 1.0]],
            controls,
        }],
        joins: Vec::new(),
        trims: wire(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
    };
    // Every projected trim is on x=0. The material's interior reaches x=10.
    assert!(face
        .takes(
            &projection(),
            &region(true, [9.0, 9.0], [11.0, 11.0]),
            &mut 1_000_000
        )
        .unwrap());
    assert!(!face
        .takes(
            &projection(),
            &region(false, [-1.0, -1.0], [1.0, 21.0]),
            &mut 1_000_000
        )
        .unwrap());
}
#[test]
fn face_window_lasso_contains_the_material_and_rejects_a_concave_cutout() {
    let face = square_with_hole();
    let enclosing = lasso(&[
        pos2(-1.0, -1.0),
        pos2(21.0, -1.0),
        pos2(21.0, 21.0),
        pos2(-1.0, 21.0),
    ]);
    assert!(face
        .takes(&projection(), &enclosing, &mut 1_000_000)
        .unwrap());
    let notched = lasso(&[
        pos2(-1.0, -1.0),
        pos2(21.0, -1.0),
        pos2(21.0, 21.0),
        pos2(12.0, 21.0),
        pos2(12.0, 8.0),
        pos2(8.0, 8.0),
        pos2(8.0, 21.0),
        pos2(-1.0, 21.0),
    ]);
    assert!(!face.takes(&projection(), &notched, &mut 1_000_000).unwrap());
}
#[test]
fn straight_native_trim_stays_exact_on_and_beside_the_boundary() {
    let vertical =
        [[0.5, 0.0], [0.5, 1.0]].map(|[x, y]| HPoint::weighted(Vec3::new(x, y, 0.0), 1.0));
    let horizontal =
        [[0.0, 0.5], [1.0, 0.5]].map(|[x, y]| HPoint::weighted(Vec3::new(x, y, 0.0), 1.0));
    let left = next_down(0.5);
    let right = next_up(0.5);
    for controls in [vertical, [vertical[1], vertical[0]]] {
        assert_eq!(ray_crosses(&controls, [0.5, 0.5], &mut 3, 0).unwrap(), None);
        assert_eq!(
            ray_crosses(&controls, [left, 0.5], &mut 3, 0).unwrap(),
            Some(true)
        );
        assert_eq!(
            ray_crosses(&controls, [right, 0.5], &mut 3, 0).unwrap(),
            Some(false)
        );
        assert_eq!(
            ray_crosses(&controls, [left, 0.0], &mut 3, 0).unwrap(),
            Some(true)
        );
        assert_eq!(
            ray_crosses(&controls, [left, 1.0], &mut 3, 0).unwrap(),
            Some(false)
        );
        assert!(!curve_clear(&controls, [left, 0.25, right, 0.75], &mut 3, 0).unwrap());
        assert!(curve_clear(&controls, [right, 0.25, 0.9, 0.75], &mut 3, 0).unwrap());
    }
    assert_eq!(
        ray_crosses(&horizontal, [0.5, 0.5], &mut 3, 0).unwrap(),
        None
    );
    assert_eq!(
        ray_crosses(&horizontal, [0.5, right], &mut 3, 0).unwrap(),
        Some(false)
    );
    assert!(!curve_clear(&horizontal, [0.25, left, 0.75, right], &mut 3, 0).unwrap());
}
#[test]
fn collapsed_surface_side_is_a_certified_pole() {
    let raw = Surface::RationalSpline {
        u_knots: vec![0., 0., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        homogeneous: vec![
            vec![[0., 0., 0., 1.], [0., 1., 0., 1.]],
            vec![[0., 0., 0., 1.], [1., 1., 0., 1.]],
        ],
    };
    let eval = SurfaceEval::new(&raw).unwrap();
    let (_, pole) = surface_tiles(&eval, [[0., 1.]; 2], &mut 100_000).unwrap();
    assert!(closes_at_pole([0., 0.], [1., 0.], &eval, pole.as_ref(), &mut 100_000).unwrap());
    assert!(!closes_at_pole([0., 1.], [1., 1.], &eval, pole.as_ref(), &mut 100_000).unwrap());
    assert_eq!(
        closes_at_pole([0., 0.], [1., 0.], &eval, pole.as_ref(), &mut 0),
        Err(QueryError::Budget)
    );
}
#[test]
fn two_coordinates_rounding_to_the_same_value_do_not_make_a_pole() {
    let x = next_down(1.0);
    assert_eq!(1.0 / 3.0, x / 3.0);
    let raw = Surface::RationalSpline {
        u_knots: vec![0., 0., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        homogeneous: vec![
            vec![[1., 0., 0., 3.], [0., 3., 0., 3.]],
            vec![[x, 0., 0., 3.], [3., 3., 0., 3.]],
        ],
    };
    let surface = SurfaceEval::new(&raw).unwrap();
    assert!(!closes_at_pole([0., 0.], [1., 0.], &surface, Some(&[[0., 1.]; 2]), &mut 100).unwrap());
}

#[test]
fn joining_the_last_two_available_trim_coefficients_is_atomic() {
    let surface = SurfaceEval::new(&Surface::Plane {
        origin: [0.; 3],
        u_axis: [1., 0., 0.],
        v_axis: [0., 1., 0.],
    })
    .unwrap();
    let mut builder = FaceBuilder::new(surface, [[0., 1.]; 2], 0, &mut 1000).unwrap();
    let piece = vec![[0., 0., 0., 1.], [1., 0., 0., 1.]];
    builder
        .append(vec![TrimPiece::stored(piece); MAX_CONTROLS / 2 - 1])
        .unwrap();
    let join = |builder: &mut FaceBuilder| {
        builder.join([0., 0.], [1e-10, 0.], Vec3::ZERO, 1e-9, [0.; 2], &mut 1000)
    };
    join(&mut builder).unwrap();
    assert_eq!(builder.trim_controls, MAX_CONTROLS);
    assert_eq!(
        join(&mut builder),
        Err(QueryError::Geometry(
            "Form face trim extraction exceeds its coefficient budget".into()
        ))
    );
    assert_eq!(builder.face.joins.len(), 1);
}

#[test]
fn disjoint_trim_bounds_answer_before_refining_and_keep_tight_budget() {
    let curve = [
        HPoint::new(0., 0., 0., 1.),
        HPoint::new(1., 1., 0., 1.),
        HPoint::new(2., 0., 0., 1.),
    ];
    let mut work = 6;
    assert_eq!(
        ray_crosses(&curve, [3., 0.5], &mut work, 0),
        Ok(Some(false))
    );
    assert_eq!(work, 0);
}

#[test]
fn finishing_a_hidden_hull_does_not_require_memo_work() {
    let area = region(true, [-1., -1.], [21., 21.]);
    let mut work = 1_000_000;
    assert_eq!(
        square_with_hole().has_visible(
            &projection(),
            &area,
            &mut work,
            &mut |_, _| Ok(false),
            &mut |_, budget| {
                *budget = 0;
                Ok(true)
            }
        ),
        Ok(false)
    );
    assert_eq!(work, 0);
}

#[test]
fn rounded_nonplanar_native_joins_keep_full_preimage_and_recorded_world_uncertainty() {
    let raw = Surface::RationalSpline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        // Raw rows advance U, unlike the evaluator's U-fast flat array.
        // S(u,v) = (u * (1e-10 * (1-v) + v), v, 0.2*u*v).
        homogeneous: vec![
            vec![[0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]],
            vec![[1e-10, 0.0, 0.0, 1.0], [1.0, 1.0, 0.2, 1.0]],
        ],
    };
    let eval = SurfaceEval::new(&raw).unwrap();
    assert_eq!(eval.point([0.0, 0.0]), Some(Vec3::ZERO));
    assert_eq!(eval.point([1.0, 0.0]), Some(Vec3::new(1e-10, 0.0, 0.0)));
    assert_eq!(eval.point([0.0, 1.0]), Some(Vec3::new(0.0, 1.0, 0.0)));
    let (tiles, surface) = surface_tiles(&eval, [[0.0, 1.0], [0.0, 1.0]], &mut 1_000_000).unwrap();
    let SurfaceEval::Eval(EvalSurface::Nurbs(net), _) = &eval else {
        unreachable!()
    };
    let chart = enclosure::ChartSpan::new(net, tiles[0].uv).unwrap();
    let bounds = chart
        .bounds([[0.0, 1.0], [0.0, 0.0]], &mut 1_000_000)
        .unwrap();
    assert_eq!([bounds[0].lo, bounds[0].hi], [0.0, 1e-10]);
    assert!(bounds[1..].iter().all(|v| v.lo == 0.0 && v.hi == 0.0));
    assert!(
        !closes_at_pole(
            [0.0, 0.0],
            [1.0, 0.0],
            &eval,
            surface.as_ref(),
            &mut 1_000_000
        )
        .unwrap(),
        "rounded pole must not be called bit-exact"
    );
    let mut trims = vec![
        vec![
            HPoint::weighted(Vec3::new(1.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(1.0, 1.0, 0.0), 1.0),
        ],
        vec![
            HPoint::weighted(Vec3::new(1.0, 1.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(0.0, 1.0, 0.0), 1.0),
        ],
        vec![
            HPoint::weighted(Vec3::new(0.0, 1.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
        ],
    ];
    let mut joins = Vec::new();
    close_native_uv(
        [0.0, 0.0],
        [1.0, 0.0],
        &eval,
        surface.as_ref(),
        &NativeJoin {
            point: Vec3::ZERO,
            vertex_tolerance: 1e-7,
            edge_tolerances: [0.0; 2],
            tiles: &tiles,
        },
        JoinOutput {
            curves: &mut trims,
            joins: &mut joins,
        },
        &mut 4_000_000,
    )
    .unwrap();
    assert_eq!(joins.len(), 1);
    assert!(
        joins[0].uv[0][0] <= 0.0 && joins[0].uv[0][1] >= 1.0,
        "cover the complete collapsed-side preimage, not just one inverse point"
    );
    assert!(joins[0].uv[1][1] > 0.0 && joins[0].uv[1][1] < 0.01);
    assert!(joins[0].world[0][0] <= -1e-7 && joins[0].world[0][1] >= 1e-7);
    let face = PreparedFace {
        trim_bounds: BTreeMap::new(),
        native_face: 0,
        tiles: tiles.clone(),
        trims: trims.clone(),
        joins,
    };
    assert_eq!(face.inside([0.5, 0.0], &mut 1_000_000).unwrap(), None);
    assert_eq!(face.inside([0.5, 0.5], &mut 1_000_000).unwrap(), Some(true));
    assert!(face
        .takes(
            &projection(),
            &region(false, [-1.0, -1.0], [2.0, 2.0]),
            &mut 1_000_000
        )
        .unwrap());
    assert!(
        face.takes(
            &projection(),
            &region(true, [0.0, 0.0], [1.0, 1.0]),
            &mut 1_000_000
        )
        .is_err(),
        "screen boundary crossing the native uncertainty is unresolved"
    );
    let before = trims.clone();
    let mut output = Vec::new();
    assert!(close_native_uv(
        [0.0, 1.0],
        [1.0, 1.0],
        &eval,
        surface.as_ref(),
        &NativeJoin {
            point: Vec3::ZERO,
            vertex_tolerance: 1e-7,
            edge_tolerances: [0.0; 2],
            tiles: &tiles
        },
        JoinOutput {
            curves: &mut trims,
            joins: &mut output
        },
        &mut 4_000_000
    )
    .is_err());
    assert_eq!(trims, before);
    assert!(output.is_empty());
}
#[test]
fn grouped_face_visibility_finds_right_subtrees_later_tiles_and_later_native_pieces() {
    let mut face = square_with_hole();
    face.trims.truncate(4);
    let area = region(false, [-1.0, -1.0], [51.0, 21.0]);
    let mut visible = |point: Vec3, _: &mut usize| Ok(point.x == 15.0);
    let mut unknown = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 20_000,
            &mut visible,
            &mut unknown
        ),
        Ok(true)
    );
    let [left, right] = split_tile(&face.tiles[0], 0, &mut 1_000_000).unwrap();
    face.tiles = vec![left, right];
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 20_000,
            &mut visible,
            &mut unknown
        ),
        Ok(true)
    );
    let mut later = square_with_hole();
    later.trims.truncate(4);
    later.native_face = 8;
    for point in &mut later.tiles[0].controls {
        point.x += 30.0 * point.w;
    }
    let mut later_visible = |point: Vec3, _: &mut usize| Ok(point.x == 40.0);
    assert_eq!(
        PreparedFace::group_has_visible(
            &[face, later],
            &projection(),
            &area,
            &mut 20_000,
            &mut later_visible,
            &mut unknown
        ),
        Ok(true)
    );
    let face = square_with_hole();
    let mut hidden = |_: Vec3, _: &mut usize| Ok(false);
    let mut certified = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(true);
    assert_eq!(
        PreparedFace::group_has_visible(
            std::slice::from_ref(&face),
            &projection(),
            &area,
            &mut 20_000,
            &mut hidden,
            &mut certified
        ),
        Ok(false)
    );
    assert!(PreparedFace::group_has_visible(
        std::slice::from_ref(&face),
        &projection(),
        &area,
        &mut 20_000,
        &mut hidden,
        &mut unknown
    )
    .is_err());
    assert!(PreparedFace::group_has_visible(
        &[],
        &projection(),
        &area,
        &mut 20_000,
        &mut hidden,
        &mut certified
    )
    .is_err());
}

#[test]
fn face_visibility_deepens_without_dropping_wide_tensor_frontiers() {
    let mut face = square_with_hole();
    face.trims.truncate(4);
    let degree = MAX_DEGREE;
    face.tiles[0] = Tile {
        enclosed: None,
        degree: [degree; 2],
        uv: [[0.0, 20.0]; 2],
        controls: (0..=degree)
            .flat_map(|j| {
                (0..=degree).map(move |i| {
                    HPoint::weighted(
                        Vec3::new(
                            20.0 * i as f64 / degree as f64,
                            20.0 * j as f64 / degree as f64,
                            0.0,
                        ),
                        1.0,
                    )
                })
            })
            .collect(),
    };
    // Root/corner/center witnesses and both depth-one centers are hidden.
    // The depth-two upper-right center is exactly visible. A 4096-control
    // breadth-first frontier discards its parent's two 1089-control nets.
    let area = region(false, [-1.0, -1.0], [21.0, 21.0]);
    let mut witness = |point: Vec3, _: &mut usize| Ok(point.x == 15.0 && point.y == 15.0);
    let mut unknown = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 8_000_000,
            &mut witness,
            &mut unknown
        ),
        Ok(true)
    );

    let mut hidden = |_: Vec3, _: &mut usize| Ok(false);
    let mut small_hull = |controls: &[[[f64; 2]; 4]], _: &mut usize| {
        let bbox = hull_uv_bounds(controls);
        Ok(bbox[2] - bbox[0] <= 10.0 && bbox[3] - bbox[1] <= 10.0)
    };
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 8_000_000,
            &mut hidden,
            &mut small_hull
        ),
        Ok(false)
    );
    assert!(face
        .has_visible(
            &projection(),
            &area,
            &mut 1_000_000,
            &mut hidden,
            &mut unknown
        )
        .is_err());
}

#[test]
fn face_visibility_keeps_failed_branches_uncertain_while_searching_later_depths() {
    let mut face = square_with_hole();
    face.trims.truncate(4);
    let area = region(false, [-1.0, -1.0], [21.0, 21.0]);
    let mut later = |point: Vec3, _: &mut usize| {
        if point.x == 5.0 {
            Err(QueryError::Callback(
                "left native witness is unresolved".into(),
            ))
        } else {
            Ok(point.x == 15.0 && point.y == 15.0)
        }
    };
    let mut unknown = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(&projection(), &area, &mut 100_000, &mut later, &mut unknown),
        Ok(true)
    );
    let mut failed =
        |_: Vec3, _: &mut usize| Err(QueryError::Callback("native witness is unresolved".into()));
    let mut certified = |_: &[[[f64; 2]; 4]], _: &mut usize| Ok(true);
    assert!(face
        .has_visible(
            &projection(),
            &area,
            &mut 100_000,
            &mut failed,
            &mut certified
        )
        .is_err());
}

#[test]
fn face_visibility_reuses_exact_hidden_subtrees_and_split_proofs_across_depth_passes() {
    let mut face = square_with_hole();
    face.trims.truncate(4);
    let area = region(false, [-1.0, -1.0], [21.0, 21.0]);
    let mut visible = |point: Vec3, _: &mut usize| Ok(point.x == 12.5 && point.y == 17.5);
    let (mut root_calls, mut left_calls) = (0, 0);
    let mut certificate = |controls: &[[[f64; 2]; 4]], work: &mut usize| {
        // An expensive real occlusion query must not be repeated merely
        // because another branch needs one more subdivision level.
        spend(work, 1_000)?;
        let bbox = hull_uv_bounds(controls);
        root_calls += usize::from(bbox == [0.0, 0.0, 20.0, 20.0]);
        left_calls += usize::from(bbox == [0.0, 0.0, 10.0, 20.0]);
        Ok(bbox[2] <= 10.0 || bbox[3] <= 10.0)
    };
    assert_eq!(
        face.has_visible(
            &projection(),
            &area,
            &mut 50_000,
            &mut visible,
            &mut certificate
        ),
        Ok(true)
    );
    assert_eq!(
        root_calls, 1,
        "structural split must be reused, not reclassified on every complete pass"
    );
    assert_eq!(
        left_calls, 1,
        "a fully certified hidden subtree must be pruned on later passes"
    );
}

#[test]
fn face_visibility_memo_collisions_and_eviction_never_alias_root_path_or_depth() {
    let mut work = 100_000;
    let mut search = FaceVisibilitySearch {
        remaining: &mut work,
        pages: Vec::new(),
    };
    let first = FaceVisibilityVisit {
        root: 3,
        path: 1,
        depth: 0,
        limit: 0,
    };
    search.remember(first, FaceVisibilityProof::Hidden).unwrap();
    assert_eq!(
        search.get(first).unwrap(),
        Some(FaceVisibilityProof::Hidden)
    );
    let other = (4..100_000)
        .map(|root| FaceVisibilityVisit { root, ..first })
        .find(|&visit| FaceVisibilitySearch::slot(visit) == FaceVisibilitySearch::slot(first))
        .unwrap();
    assert_eq!(
        search.get(other).unwrap(),
        None,
        "a slot hit is not an identity match"
    );
    search.remember(other, FaceVisibilityProof::Split).unwrap();
    assert_eq!(
        search.get(first).unwrap(),
        None,
        "eviction permits only recomputation"
    );
    assert_eq!(search.get(other).unwrap(), Some(FaceVisibilityProof::Split));
    assert_eq!(
        search
            .get(FaceVisibilityVisit { path: 2, ..other })
            .unwrap(),
        None
    );
    assert_eq!(
        search
            .get(FaceVisibilityVisit { depth: 1, ..other })
            .unwrap(),
        None
    );
    // Tensor frontier storage was 4096 HPoints. The paged memo stays below
    // that same bound even when every compact slot has been allocated.
    let memo_bytes = FaceVisibilitySearch::SLOTS * size_of::<FaceVisibilityMemo>()
        + (FaceVisibilitySearch::SLOTS / FaceVisibilitySearch::PAGE)
            * size_of::<Option<Vec<FaceVisibilityMemo>>>();
    assert!(memo_bytes <= 4096 * size_of::<HPoint>());
    let mut tiny_work = 1;
    let mut tiny = FaceVisibilitySearch {
        remaining: &mut tiny_work,
        pages: Vec::new(),
    };
    tiny.remember(first, FaceVisibilityProof::Hidden).unwrap();
    assert!(
        tiny.pages.is_empty(),
        "memo initialization is optional for small exact queries"
    );
    assert_eq!(tiny.get(first).unwrap(), None);
    assert!(
        tiny.get(first).is_err(),
        "memo lookups share the original work account"
    );
}

#[test]
fn rounded_planar_native_joins_use_recorded_tolerance_and_keep_boundary_uncertainty() {
    let raw = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let surface = SurfaceEval::new(&raw).unwrap();
    let mut trims = Vec::new();
    let mut joins = Vec::new();
    close_native_uv(
        [0.0, 0.0],
        [1e-10, 0.0],
        &surface,
        None,
        &NativeJoin {
            point: Vec3::ZERO,
            vertex_tolerance: 1e-9,
            edge_tolerances: [0.0; 2],
            tiles: &[],
        },
        JoinOutput {
            curves: &mut trims,
            joins: &mut joins,
        },
        &mut 1_000_000,
    )
    .unwrap();
    assert_eq!(trims.len(), 1);
    assert_eq!(joins.len(), 1);
    let mut face = square_with_hole();
    face.joins = joins;
    assert_eq!(face.inside([5e-11, 0.0], &mut 1_000_000).unwrap(), None);
    assert!(face
        .takes(
            &projection(),
            &region(false, [-1.0, -1.0], [21.0, 21.0]),
            &mut 1_000_000
        )
        .unwrap());
    assert!(face
        .takes(
            &projection(),
            &region(true, [3.0, 3.0], [5.0, 5.0]),
            &mut 1_000_000
        )
        .unwrap());
    assert!(face
        .takes(
            &projection(),
            &region(true, [0.0, 0.0], [1.0, 1.0]),
            &mut 1_000_000
        )
        .is_err());
    assert!(close_native_uv(
        [0.0, 0.0],
        [1e-4, 0.0],
        &surface,
        None,
        &NativeJoin {
            point: Vec3::ZERO,
            vertex_tolerance: 1e-9,
            edge_tolerances: [0.0; 2],
            tiles: &[]
        },
        JoinOutput {
            curves: &mut trims,
            joins: &mut Vec::new()
        },
        &mut 1_000_000
    )
    .is_err());
}
#[test]
fn skew_native_join_bounds_enclose_the_dual_ellipse_and_near_singular_axes_refuse() {
    let raw = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [2.0, 0.0, 0.0],
        v_axis: [1.0, 3.0, 0.0],
    };
    let surface = SurfaceEval::new(&raw).unwrap();
    let mut trims = Vec::new();
    let mut joins = Vec::new();
    close_native_uv(
        [0.0, 0.0],
        [1e-10, 0.0],
        &surface,
        None,
        &NativeJoin {
            point: Vec3::ZERO,
            vertex_tolerance: 1e-9,
            edge_tolerances: [1e-10; 2],
            tiles: &[],
        },
        JoinOutput {
            curves: &mut trims,
            joins: &mut joins,
        },
        &mut 1_000_000,
    )
    .unwrap();
    let radius = 1e-9 + 2.0 * 1e-10;
    let u = radius * 10.0_f64.sqrt() / 6.0;
    let v = radius / 3.0;
    assert!(joins[0].uv[0][0] <= -u && joins[0].uv[0][1] >= u);
    assert!(joins[0].uv[1][0] <= -v && joins[0].uv[1][1] >= v);
    assert!(joins[0].world[0][0] <= -radius && joins[0].world[0][1] >= radius);
    let near = Surface::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [1.0, 1e-12, 0.0],
    };
    let surface = SurfaceEval::new(&near).unwrap();
    let before = trims.clone();
    let count = joins.len();
    assert!(close_native_uv(
        [0.0, 0.0],
        [1e-10, 0.0],
        &surface,
        None,
        &NativeJoin {
            point: Vec3::ZERO,
            vertex_tolerance: 1e-9,
            edge_tolerances: [0.0; 2],
            tiles: &[]
        },
        JoinOutput {
            curves: &mut trims,
            joins: &mut joins
        },
        &mut 1_000_000
    )
    .is_err());
    assert_eq!(trims, before);
    assert_eq!(joins.len(), count);
}
#[test]
fn containing_window_reuses_the_certified_surface_hulls() {
    let mut face = square_with_hole();
    // Two adjacent bilinear roots: four controls and one rectangle test each.
    face.tiles = Vec::from(split_tile(&face.tiles[0], 0, &mut 1_000).unwrap());
    let window = region(false, [-1., -1.], [21., 21.]);
    let mut remaining = 10;
    assert_eq!(face.takes(&projection(), &window, &mut remaining), Ok(true));
    assert_eq!(remaining, 0);
    assert_eq!(
        face.takes(&projection(), &window, &mut 9),
        Err(QueryError::Budget)
    );
}

#[test]
fn hostile_input_and_near_plane_cases_refuse_without_substituting_samples() {
    let face = square_with_hole();
    assert!(face
        .takes(&projection(), &region(true, [3.0, 3.0], [5.0, 5.0]), &mut 1)
        .is_err());
    let mut proj = projection();
    proj.matrix[3][3] = -1.0;
    assert!(!face
        .takes(
            &proj,
            &region(false, [-1.0, -1.0], [21.0, 21.0]),
            &mut 1_000_000
        )
        .unwrap());
    let mut proj = projection();
    proj.matrix[0][3] = 1.0;
    proj.matrix[3][3] = -10.0;
    assert!(face
        .takes(&proj, &region(true, [3.0, 3.0], [5.0, 5.0]), &mut 1_000_000)
        .is_err());
    let mut lasso = region(false, [-1.0, -1.0], [21.0, 21.0]);
    lasso.lasso = vec![pos2(f64::NAN, 0.0)];
    assert!(face.takes(&projection(), &lasso, &mut 1_000_000).is_err());
}

#[test]
fn multitile_surface_restrictions_retain_their_native_parameters_and_axes() {
    // Piecewise bilinear graph z=u+2v: either direction has an interior knot and the
    // stored face clips the first and last spans. Every local tensor must recover
    // this graph at its original UV, including along shared span boundaries.
    let us = [0., 0.25, 1.];
    let vs = [0., 0.75, 1.];
    let raw = Surface::Spline {
        u_knots: vec![0., 0., 0.25, 1., 1.],
        v_knots: vec![0., 0., 0.75, 1., 1.],
        points: us.map(|u| vs.map(|v| [u, v, u + 2. * v]).to_vec()).to_vec(),
    };
    let eval = SurfaceEval::new(&raw).unwrap();
    // Clip each outer span at its midpoint. Every degree-one knot insertion
    // and every local sample below is then a binary-exact affine blend.
    let domain = [[0.125, 0.625], [0.375, 0.875]];
    let (tiles, _) = surface_tiles(&eval, domain, &mut 1_000_000).unwrap();
    assert_eq!(tiles.len(), 4);
    for u in [[0.125, 0.25], [0.25, 0.625]] {
        for v in [[0.375, 0.75], [0.75, 0.875]] {
            assert!(tiles.iter().any(|tile| tile.uv == [u, v]));
        }
    }
    for tile in &tiles {
        for local in [[0., 0.], [0.5, 0.5], [1., 1.]] {
            let [u, v] = std::array::from_fn(|axis| {
                tile.uv[axis][0] * (1. - local[axis]) + tile.uv[axis][1] * local[axis]
            });
            let p = eval_tile(tile, local).unwrap().project().unwrap();
            assert_eq!(p, Vec3::new(u, v, u + 2. * v));
        }
    }
    assert!(surface_tiles(&eval, domain, &mut 1).is_err());
}
#[test]
fn dense_cubic_native_face_shares_extraction_and_encloses_its_bernstein_graph() {
    // The tight sphere contains 13x13 cubic nets with ten spans on each axis.
    // A degree-three B-spline with coefficients equal to the sum of its
    // three interior knots equals 3*t (Greville linear reproduction).
    let mut knots = vec![0.; 4];
    knots.extend((1..=9).map(|i| f64::from(i) / 16.));
    knots.extend([1.; 4]);
    let stations: Vec<f64> = knots
        .windows(3)
        .skip(1)
        .take(13)
        .map(|k| k.iter().sum())
        .collect();
    let c = 1_048_576.;
    let raw = Surface::Spline {
        u_knots: knots.clone(),
        v_knots: knots,
        points: stations
            .iter()
            .map(|&u| stations.iter().map(|&v| [c + u, v, u - 2. * v]).collect())
            .collect(),
    };
    let (tiles, _) = surface_tiles(
        &SurfaceEval::new(&raw).unwrap(),
        [[0., 1.]; 2],
        // The 10+10 stencils and both tensor transforms together use
        // 67,490 units. The remaining work covers input and tile storage.
        &mut 75_000,
    )
    .unwrap();
    assert_eq!(tiles.len(), 100);
    for tile in &tiles {
        let [[a, b], [d, e]] = tile.uv;
        // On this dyadic grid, the Bernstein ordinates of 3*t are exactly
        // 3*a + i*(b-a). Check all 1,600 homogeneous source coefficients.
        for (k, h) in tile.bounded_controls().enumerate() {
            let u = 3. * a + (k % 4) as f64 * (b - a);
            let v = 3. * d + (k / 4) as f64 * (e - d);
            for (bound, expected) in h.into_iter().zip([c + u, v, u - 2. * v, 1.]) {
                assert!(
                    bound.lo <= expected && expected <= bound.hi,
                    "{k}: {expected} outside {bound:?}"
                );
            }
        }
    }
}

#[test]
fn rational_multispan_extraction_preserves_dyadic_witnesses_and_closed_control_bounds() {
    let us = [0., 0.25, 1.];
    let vs = [0., 0.75, 1.];
    // This graph is bilinear in homogeneous space, with nonconstant weights.
    // Its exact restricted controls are its values at the four UV corners.
    let h = |u: f64, v: f64| [u + v, u - v, u * v, 1. + u + v];
    let raw = Surface::RationalSpline {
        u_knots: vec![0., 0., 0.25, 1., 1.],
        v_knots: vec![0., 0., 0.75, 1., 1.],
        homogeneous: us.map(|u| vs.map(|v| h(u, v)).to_vec()).to_vec(),
    };
    let eval = SurfaceEval::new(&raw).unwrap();
    let (tiles, _) = surface_tiles(&eval, [[0.125, 0.625], [0.375, 0.875]], &mut 10_000).unwrap();
    assert_eq!(tiles.len(), 4);
    for tile in &tiles {
        let expected = tile.uv[1]
            .into_iter()
            .flat_map(|v| tile.uv[0].map(|u| h(u, v)));
        for ((p, bounds), q) in tile
            .controls
            .iter()
            .zip(tile.bounded_controls())
            .zip(expected)
        {
            assert_eq!(p.to_array(), q);
            assert!(bounds
                .into_iter()
                .zip(q)
                .all(|(r, x)| r.lo <= x && x <= r.hi));
        }
    }
}

#[test]
fn elevated_diagonal_pcurve_has_half_open_parity_within_its_shared_budget() {
    // Bernstein coefficients i/n reproduce f(t)=t at every degree. A positive
    // horizontal ray at y=0.6 crosses the diagonal exactly once at x=0.6.
    let controls = (0..=MAX_DEGREE)
        .map(|i| {
            let t = i as f64 / MAX_DEGREE as f64;
            HPoint::new(t, t, 0., 1.)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        ray_crosses(&controls, [0.2, 0.6], &mut 1_000_000, 0),
        Ok(Some(true))
    );
    assert_eq!(
        ray_crosses(&controls, [0.8, 0.6], &mut 1_000_000, 0),
        Ok(Some(false))
    );
    assert!(ray_crosses(&controls, [0.2, 0.6], &mut 600, 0).is_err());
}

#[test]
fn exhausted_face_budget_does_not_visit_the_borrowed_lasso_or_call_visibility() {
    use std::cell::Cell;
    struct Lasso<'a>(&'a Cell<usize>);
    impl RegionBoundary for Lasso<'_> {
        fn crossing(&self) -> bool {
            false
        }
        fn rect_bounds(&self) -> [f64; 4] {
            [-1., -1., 21., 21.]
        }
        fn vertices(&self) -> impl ExactSizeIterator<Item = [f64; 2]> + Clone {
            [[-1., -1.], [21., -1.], [21., 21.], [-1., 21.]]
                .into_iter()
                .inspect(|_| self.0.set(self.0.get() + 1))
        }
    }
    let face = square_with_hole();
    let reads = Cell::new(0);
    let lasso = Lasso(&reads);
    for budget in [0, 1, 3] {
        let mut remaining = budget;
        assert!(face.takes(&projection(), &lasso, &mut remaining).is_err());
        let mut remaining = budget;
        assert!(face
            .has_visible(
                &projection(),
                &lasso,
                &mut remaining,
                &mut |_, _| panic!("unexpected point query"),
                &mut |_, _| panic!("unexpected hull query")
            )
            .is_err());
    }
    assert_eq!(reads.get(), 0);
}

#[test]
fn trim_clearance_keeps_subnormal_quadratic_crossings() {
    // All three x-coefficients equal the smallest positive number. The
    // curve lies on the rectangle's left side throughout its y-overlap.
    let s = f64::from_bits(1);
    let controls = [0.0, 0.5, 1.0].map(|y| HPoint::new(s, y, 0.0, 1.0));
    assert!(!curve_clear(&controls, [s, 0.375, 2.0 * s, 0.625], &mut 1_000_000, 0).unwrap());
    assert!(curve_clear(&controls, [s, 2.0, 2.0 * s, 3.0], &mut 1_000_000, 0).unwrap());
}

#[test]
fn native_chart_cut_keeps_parameter_and_half_net_in_step() {
    let mut tile = square_with_hole().tiles.remove(0);
    tile.uv[0] = [1.0, next_up(1.0)];
    assert!(split_tile(&tile, 0, &mut 1_000_000).is_err());
    tile.uv[0][1] = next_up(tile.uv[0][1]);
    let [a, b] = split_tile(&tile, 0, &mut 1_000_000).unwrap();
    assert_eq!(a.uv[0][1], next_up(1.0));
    assert_eq!(a.uv[0][1], b.uv[0][0]);
    // Three ulps have no exactly representable midpoint. The ties-to-even
    // cut is two ulps from the start, or 2/3 of the chart, rather than 1/2.
    tile.uv[0][1] = next_up(tile.uv[0][1]);
    let [a, b] = split_tile(&tile, 0, &mut 1_000_000).unwrap();
    assert_eq!(a.uv[0][1], next_up(next_up(1.0)));
    assert_eq!(b.uv[0][0], a.uv[0][1]);
    let expected = 20.0 * (2.0 / 3.0);
    let [x, _, _, w] = a.bounded_controls().nth(1).unwrap();
    let x = x.div(w);
    assert!(x.lo <= expected && expected <= x.hi && x.lo > 10.);
}

#[test]
fn single_trimmed_patch_excludes_the_discarded_near_plane_crossing() {
    let us = [0.0, 1.0];
    let ev = SurfaceEval::new(&Surface::Spline {
        u_knots: vec![0., 0., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: us.map(|u| us.map(|v| [u, v, 0.0]).to_vec()).to_vec(),
    })
    .unwrap();
    let uv = [[0.5, 1.0], [0.0, 1.0]];
    let mut builder = FaceBuilder::new(ev, uv, 0, &mut 1_000_000).unwrap();
    for piece in wire(&[[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0]]) {
        builder
            .append(vec![TrimPiece::stored(
                piece.iter().map(|p| p.to_array()).collect(),
            )])
            .unwrap();
    }
    let face = builder.finish().unwrap();
    assert_eq!(face.tiles[0].uv, uv);
    let mut proj = projection();
    proj.matrix[0][3] = 1.0;
    proj.matrix[3][3] = -0.25;
    assert!(face
        .takes(
            &proj,
            &region(false, [-1_000.0, -1_000.0], [1_000.0, 1_000.0]),
            &mut 1_000_000
        )
        .unwrap());
}

#[test]
fn native_join_encloses_the_subnormal_blend_before_weight_division() {
    // At u=1/2, Euclidean x is exactly 2^-53. Computing the numerator
    // at this midpoint in binary64 would round it to zero.
    let s = f64::from_bits(1);
    let w = f64::MIN_POSITIVE;
    let EvalSurface::Nurbs(net) = EvalSurface::nurbs_closed(
        [1, 1],
        [vec![0., 0., 1., 1.], vec![0., 0., 1., 1.]],
        [2, 2],
        vec![
            [0., 0., 0., w],
            [s, 0., 0., w],
            [0., 0., 0., w],
            [s, 0., 0., w],
        ],
        [false, false],
    ) else {
        unreachable!()
    };
    let chart = enclosure::ChartSpan::new(&net, [[0., 1.]; 2]).unwrap();
    let exact = 0.5 * (s / w);
    let sample = chart
        .bounds([[0.5, 0.5], [0., 1.]], &mut 1_000_000)
        .unwrap();
    assert!(sample[0].lo <= exact && sample[0].hi >= exact);
    for part in enclosure::children([[0., 1.]; 2], 0).unwrap() {
        let bounds = chart.bounds(part, &mut 1_000_000).unwrap();
        assert!(bounds[0].lo <= exact && bounds[0].hi >= exact);
    }
}

#[test]
fn source_trim_enclosures_keep_the_refined_wall_at_its_native_x() {
    // All x ordinates equal s. The y ordinates are the Greville abscissae,
    // so this degree-two curve is precisely (s,t), including its inner knot.
    let s = f64::from_bits(1);
    let uv = [[0., 1.]; 2];
    let plane = SurfaceEval::new(&Surface::Plane {
        origin: [0.; 3],
        u_axis: [1., 0., 0.],
        v_axis: [0., 1., 0.],
    })
    .unwrap();
    let mut work = 1_000_000;
    let mut builder = FaceBuilder::new(plane, uv, 0, &mut work).unwrap();
    let controls = [0., 0.25, 0.75, 1.].map(|y| [s, y, 0., 1.]);
    let knots = [0., 0., 0., 0.5, 1., 1., 1.];
    let wall = restrict_trim(&knots, &controls, [0., 1.], &mut work).unwrap();
    assert_eq!(wall.len(), 2);
    assert_eq!(wall[0].nominal.last().unwrap()[0], s);
    assert_eq!(wall[1].nominal.first().unwrap()[0], s);
    builder.append(wall).unwrap();
    for [a, b] in [
        [[s, 1.], [1., 1.]],
        [[1., 1.], [1., 0.]],
        [[1., 0.], [s, 0.]],
    ] {
        builder
            .append(vec![TrimPiece::stored(vec![
                [a[0], a[1], 0., 1.],
                [b[0], b[1], 0., 1.],
            ])])
            .unwrap();
    }
    let face = builder.finish().unwrap();
    assert!(!face
        .trim_clear([[s, 2. * s], [0.375, 0.625]], &mut work)
        .unwrap());
    assert_eq!(face.inside([s, 0.5], &mut work).unwrap(), None);
    assert_eq!(face.inside([0.25, 0.625], &mut work).unwrap(), Some(true));
    assert_eq!(face.inside([0.0, 0.625], &mut work).unwrap(), Some(false));

    // A native partial span remains valid even when it requires two non-knot cuts.
    assert_eq!(face.inside([0.0, 0.5], &mut work).unwrap(), Some(false));
    let partial = restrict_trim(&knots, &controls, [0.2, 0.8], &mut work).unwrap();
    let a = partial.first().unwrap().end(true).unwrap();
    let b = partial.last().unwrap().end(false).unwrap();
    for (end, y) in [(a, 0.2), (b, 0.8)] {
        assert_eq!(end.uv[0].pair(), [s, s]);
        assert!(end.uv[1].lo <= y && y <= end.uv[1].hi);
    }
}

#[test]
fn rounded_equal_trim_endpoints_require_a_certified_native_join() {
    // Distinct exact rational x coordinates both round to binary64's 1/3.
    let plane = SurfaceEval::new(&Surface::Plane {
        origin: [0.; 3],
        u_axis: [1., 0., 0.],
        v_axis: [0., 1., 0.],
    })
    .unwrap();
    let mut builder = FaceBuilder::new(plane, [[0., 1.]; 2], 0, &mut 10_000).unwrap();
    let mut work = 100_000;
    // Use the public source restriction, append and join entry points.
    let mut append = |h| {
        builder
            .append(restrict_trim(&[0., 0., 1., 1.], &[h; 2], [0., 1.], &mut work).unwrap())
            .unwrap()[0]
    };
    let a = append([1., 0., 0., 3.]);
    let b = append([next_down(1.0), 0., 0., 3.]);
    let same = append([2., 0., 0., 6.]);
    assert_eq!(a.nominal, b.nominal);
    assert!(!a.same(b));
    assert!(builder
        .join(a, b, Vec3::new(2., 0., 0.), 1e-14, [0.; 2], &mut 10_000)
        .is_err());
    assert_eq!(builder.face.trims.len(), 3);
    builder
        .join(
            a,
            b,
            Vec3::new(1. / 3., 0., 0.),
            1e-14,
            [0.; 2],
            &mut 10_000,
        )
        .unwrap();
    assert_eq!(builder.face.joins.len(), 1);
    assert!(builder.face.trim_bounds.contains_key(&3));
    // Projectively identical original endpoints still skip the connector.
    assert!(a.same(same));
    builder
        .join(a, same, Vec3::ZERO, 0., [0.; 2], &mut 0)
        .unwrap();
    assert_eq!(builder.face.trims.len(), 4);
}

#[test]
fn partial_native_trim_bounds_enclose_the_exact_blossom_in_both_orientations() {
    // At u=1, knot insertion gives K=(2P1+P2)/3. Half of the first
    // span [P0,P1,K] and half of the second [K,P2,P3] give these exact
    // rational Bernstein coordinates. Compare products, never rounded quotients.
    let knots = [0., 0., 0., 1., 3., 3., 3.];
    let input = [[0., 0.], [3., 3.], [4., -2.], [9., 3.]].map(|[u, v]| [u, v, 0., 1.]);
    let mut spans = restrict_trim(&knots, &input, [0.5, 2.], &mut 100_000).unwrap();
    let expected = [
        [
            [(7., 3.), (11., 6.)],
            [(19., 6.), (13., 6.)],
            [(10., 3.), (4., 3.)],
        ],
        [
            [(10., 3.), (4., 3.)],
            [(11., 3.), (-1., 3.)],
            [(61., 12.), (1., 12.)],
        ],
    ];
    for reverse in [false, true] {
        if reverse {
            spans.reverse();
            for span in &mut spans {
                span.reverse();
            }
        }
        for (i, piece) in spans.iter().enumerate() {
            let bounds = piece.bounds.as_ref().unwrap();
            for (j, h) in bounds.iter().enumerate() {
                let [x, y] =
                    expected[if reverse { 1 - i } else { i }][if reverse { 2 - j } else { j }];
                for (value, (numerator, denominator)) in h[..2].iter().zip([x, y]) {
                    let compare = |v| {
                        crate::geom::expansion::diff_products_sign(v, denominator, numerator, 1.)
                            .unwrap()
                    };
                    assert!(compare(value.lo) <= 0 && compare(value.hi) >= 0);
                }
            }
        }
    }
}

#[test]
fn unrepresentable_internal_trim_value_keeps_both_neighboring_numbers() {
    let s = f64::from_bits(1);
    let controls = [[0., 0.], [s, 0.25], [0., 0.75], [0., 1.]].map(|[u, v]| [u, v, 0., 1.]);
    let spans = restrict_trim(
        &[0., 0., 0., 0.5, 1., 1., 1.],
        &controls,
        [0., 1.],
        &mut 100_000,
    )
    .unwrap();
    // At t=1/2, x=s/2 is positive but smaller than any representable positive f64.
    for (piece, first) in [(&spans[0], false), (&spans[1], true)] {
        let end = piece.end(first).unwrap();
        assert!(end.uv[0].lo <= 0. && end.uv[0].hi >= s);
        assert!(!end.same([0., 0.5].into()));
        assert!(!enclosure::curve_clear(
            piece.bounds.as_ref().unwrap(),
            [0., 0.49, s, 0.51],
            &mut 1_000_000,
            0
        )
        .unwrap());
    }
}

#[test]
fn translated_collapsed_side_has_a_bounded_native_preimage_cover() {
    // S(u,v)=(c+u*v,c+v,0). Every u at v=0 belongs to the ball, while
    // v>r is excluded by y alone. A translated patch retains these same
    // native bounds and need not enumerate cells along the whole pole.
    let c = 1_048_576.;
    let r = 1. / 262_144.;
    let EvalSurface::Nurbs(net) = EvalSurface::nurbs_closed(
        [1, 1],
        [vec![0., 0., 1., 1.], vec![0., 0., 1., 1.]],
        [2, 2],
        vec![
            [c, c, 0., 1.],
            [c, c, 0., 1.],
            [c, c + 1., 0., 1.],
            [c + 1., c + 1., 0., 1.],
        ],
        [false, false],
    ) else {
        unreachable!()
    };
    let uv = [[0., 1.]; 2];
    let span = enclosure::ChartSpan::new(&net, uv).unwrap();
    let bounds = preimage_cover(
        &span,
        uv,
        [c, c, 0.].map(Interval::point),
        Interval::point(r).square(),
        // A 4x4 grid has four distinct U restrictions to evaluate.
        &mut 16_000,
    )
    .unwrap()
    .unwrap();
    assert_eq!(bounds[0], uv[0]);
    assert_eq!(bounds[1][0], 0.);
    assert!(bounds[1][1] >= r && bounds[1][1] < 2. * r, "{bounds:?}");
}

#[test]
fn close_nurbs_native_uv_rejects_non_finite_and_inverted_natural_bounds() {
    let EvalSurface::Nurbs(net) = EvalSurface::nurbs_closed(
        [1, 1],
        [vec![0., 0., 1., 1.], vec![0., 0., 1., 1.]],
        [2, 2],
        vec![
            [0., 0., 0., 1.],
            [0., 1., 0., 1.],
            [1., 0., 0., 1.],
            [1., 1., 0., 1.],
        ],
        [false, false],
    ) else {
        unreachable!()
    };
    let tile = Tile {
        enclosed: None,
        degree: [1, 1],
        uv: [[0.0, 1.0], [0.0, 1.0]],
        controls: vec![
            HPoint::weighted(Vec3::new(0.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(1.0, 0.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(0.0, 1.0, 0.0), 1.0),
            HPoint::weighted(Vec3::new(1.0, 1.0, 0.0), 1.0),
        ],
    };
    let tiles = [tile];
    let native = NativeJoin {
        point: Vec3::new(0.5, 0.5, 0.0),
        vertex_tolerance: 0.0,
        edge_tolerances: [0.0, 0.0],
        tiles: &tiles,
    };
    let endpoints = [
        TrimEndpoint::from([0.25, 0.25]),
        TrimEndpoint::from([0.75, 0.75]),
    ];

    for bad_domain in [
        [[f64::NAN, 1.0], [0.0, 1.0]],
        [[0.0, 1.0], [0.0, f64::NAN]],
        [[1.0, 0.0], [0.0, 1.0]],
    ] {
        let mut curves = Vec::new();
        let mut joins = Vec::new();
        let mut output = JoinOutput {
            curves: &mut curves,
            joins: &mut joins,
        };
        let err = close_nurbs_native_uv(
            endpoints,
            &net,
            &bad_domain,
            &native,
            Interval::point(2.0),
            &mut output,
            &mut 1000,
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("raw tensor domain"),
            "unexpected error for {bad_domain:?}: {err}"
        );
        assert!(curves.is_empty() && joins.is_empty());
    }

    let mut curves = Vec::new();
    let mut joins = Vec::new();
    let mut output = JoinOutput {
        curves: &mut curves,
        joins: &mut joins,
    };
    close_nurbs_native_uv(
        endpoints,
        &net,
        &[[0.0, 1.0], [0.0, 1.0]],
        &native,
        Interval::point(2.0),
        &mut output,
        &mut 1000,
    )
    .unwrap();
}

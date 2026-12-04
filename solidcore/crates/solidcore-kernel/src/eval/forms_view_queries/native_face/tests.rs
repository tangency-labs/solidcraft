use super::*;
use crate::eval::Surface;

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
        let mut uncertified = |_: &[HPoint], budget: &mut usize| {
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
    let mut uncertified = |_: &[HPoint], _: &mut usize| {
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
            Err(CANCELLED.into())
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
        Err(CANCELLED.into())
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
    let mut uncertified = |_: &[HPoint], _: &mut usize| Ok(false);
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
    let mut certified = |_: &[HPoint], _: &mut usize| Ok(true);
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
    let mut uncertified = |_: &[HPoint], _: &mut usize| Ok(false);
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
        native_face: 0,
        tiles: vec![Tile {
            degree: [2, 2],
            uv: [[0.0, 1.0], [0.0, 1.0]],
            controls,
        }],
        joins: Vec::new(),
        trims: wire(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
    };
    let mut visible = |point: Vec3, _: &mut usize| Ok(point.x > 9.0);
    let mut uncertified = |_: &[HPoint], _: &mut usize| Ok(false);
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
    let face = square_with_hole();
    let area = region(true, [3.0, 3.0], [5.0, 5.0]);
    let mut visible = |_: Vec3, _: &mut usize| Ok(true);
    let mut uncertified = |_: &[HPoint], _: &mut usize| Ok(false);
    assert!(face
        .has_visible(&projection(), &area, &mut 1, &mut visible, &mut uncertified)
        .is_err());
    let mut failed =
        |_: Vec3, _: &mut usize| Err("visibility callback exhausted its work".to_owned());
    assert!(face
        .has_visible(
            &projection(),
            &area,
            &mut 1_000_000,
            &mut failed,
            &mut uncertified
        )
        .is_err());
    let mut hidden = |_: Vec3, _: &mut usize| Ok(false);
    let mut failed_hull =
        |_: &[HPoint], _: &mut usize| Err("occlusion proof exhausted its work".to_owned());
    assert!(face
        .has_visible(
            &projection(),
            &area,
            &mut 1_000_000,
            &mut hidden,
            &mut failed_hull
        )
        .is_err());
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
        ]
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
        native_face: 7,
        tiles: vec![Tile {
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
        native_face: 0,
        tiles: vec![Tile {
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
    let left = 0.5_f64.next_down();
    let right = 0.5_f64.next_up();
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
    let (tiles, pole) = surface_tiles(&eval, [[0., 1.]; 2], &mut 100_000).unwrap();
    let mut trims = Vec::new();
    close_uv(
        [0., 0.],
        [1., 0.],
        pole.as_ref(),
        &tiles,
        &mut trims,
        &mut 100_000,
    )
    .unwrap();
    assert_eq!(trims.len(), 1);
    assert!(close_uv(
        [0., 1.],
        [1., 1.],
        pole.as_ref(),
        &tiles,
        &mut trims,
        &mut 100_000
    )
    .is_err());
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
    let pole_controls =
        tile_rectangle_controls(&tiles[0], [[0.0, 1.0], [0.0, 0.0]], &mut 1_000_000).unwrap();
    assert!(pole_controls.iter().all(|control| {
        let point = control.project().unwrap();
        // Normalizing the zero-width V side rounds its UV bound outward
        // by subnormal ulps; the true endpoint assertions above stay exact.
        point.x >= 0.0
            && point.x <= 1e-10
            && point.y >= 0.0
            && point.y < f64::MIN_POSITIVE
            && point.z >= 0.0
            && point.z < f64::MIN_POSITIVE
    }));
    assert!(
        close_uv(
            [0.0, 0.0],
            [1.0, 0.0],
            surface.as_ref(),
            &tiles,
            &mut Vec::new(),
            &mut 1_000_000
        )
        .is_err(),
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
        NativeJoin {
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
        NativeJoin {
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
    let mut unknown = |_: &[HPoint], _: &mut usize| Ok(false);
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
    let [left, right] = split_tile(&face.tiles[0], 0).unwrap();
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
    let mut certified = |_: &[HPoint], _: &mut usize| Ok(true);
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
    let mut unknown = |_: &[HPoint], _: &mut usize| Ok(false);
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
    let mut small_hull = |controls: &[HPoint], _: &mut usize| {
        let bbox = projected_bounds(controls)?;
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
            Err("left native witness is unresolved".to_owned())
        } else {
            Ok(point.x == 15.0 && point.y == 15.0)
        }
    };
    let mut unknown = |_: &[HPoint], _: &mut usize| Ok(false);
    assert_eq!(
        face.has_visible(&projection(), &area, &mut 100_000, &mut later, &mut unknown),
        Ok(true)
    );
    let mut failed = |_: Vec3, _: &mut usize| Err("native witness is unresolved".to_owned());
    let mut certified = |_: &[HPoint], _: &mut usize| Ok(true);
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
    let mut certificate = |controls: &[HPoint], work: &mut usize| {
        // An expensive real occlusion query must not be repeated merely
        // because another branch needs one more subdivision level.
        spend(work, 1_000)?;
        let bbox = projected_bounds(controls)?;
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
    let mut tiny_work = 2;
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
        NativeJoin {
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
        NativeJoin {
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
        NativeJoin {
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
        NativeJoin {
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

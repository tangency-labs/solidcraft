//! tangency-labs/solidcore#1794 (WR-619): two 4 mm cubes, B turned atan(0.1) (5.71 deg)
//! about z, whose faces y = 20 (A) and F1 (B's y' = 0) stay within 5e-6 of each other across
//! the strip x in [1.9999, 2]. On each of the coplanar bottoms and tops, a proto edge from one
//! proto vertex back to itself holds two definitions: one is imprinted between two distinct
//! vertices in each body, the other is a speck (a line 5e-6 long, within 2.6e-6 of the vertex)
//! that lands on one vertex in each body and becomes a closed edge on it (in B, inside B's
//! side face). A's bottom sliver
//! piece is classified at that edge against a flat radial sector, deleted as inside B, and
//! the union comes back with no solid region (as the pinned C++). solidcore (own design)
//! makes no edge for such a collapsed definition; that is the default (its opt-in flag,
//! `imprint_skips_collapsed_definition`, was retired).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::topology::brep::p1;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::edge;
use solidcore::topology::proto_topology::p1::api_transform::{
    api_rotate, api_translate, TransformObject,
};
use solidcore::{Brep, Kernel};

const SIDE: f64 = 4.0;
const SLOPE: f64 = 0.1;
/// The accuracy asked of the volume integrator.
const ACCURACY: f64 = 1e-6;

/// A: [-2, 2] x [16, 20] x [0, 4]. B: a 4 mm cube turned about z so that its face F1
/// crosses y = 20 at x = 2 - d / SLOPE, with its corner edge at x = 2 - 2 d / SLOPE, d below
/// y = 20 (the `wr614_coincident_strip.json` fixture's arithmetic).
fn strip_cubes(k: &mut Kernel, d: f64) -> (Brep, Brep) {
    let a = create_box(k, Point3::new(-2.0, 16.0, 0.0), SIDE, SIDE, SIDE).unwrap();
    let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), SIDE, SIDE, SIDE).unwrap();
    let o = Point3::new(0.0, 0.0, 0.0);
    let deg = det::atan(SLOPE).to_degrees();
    api_rotate(
        k,
        Some(TransformObject::Brep(&mut b)),
        o,
        Vec3::new(0.0, 0.0, 1.0),
        deg,
    )
    .unwrap();
    let half = d / SLOPE;
    let shift = Vec3::new((2.0 - half) - half, 20.0 - d, 0.0);
    api_translate(k, Some(TransformObject::Brep(&mut b)), shift).unwrap();
    (a, b)
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, ACCURACY, &attrs).unwrap()
}

/// Faces, edges, vertices, the regions other than the infinite one, and manifold.
fn shape(b: &Brep) -> (usize, usize, usize, usize, bool) {
    let solids = p1::regions(b, None)
        .unwrap()
        .into_iter()
        .filter(|&r| Some(r) != b.infinite_region())
        .count();
    (
        p1::faces(b, None).unwrap().len(),
        p1::edges(b, None).unwrap().len(),
        p1::vertices(b, None).unwrap().len(),
        solids,
        is_manifold_solid(b).unwrap(),
    )
}

/// Edges from a vertex back to itself along a curve whose ends lie apart (closed edges on a
/// speck or an open curve; a real closed curve's ends coincide).
fn collapsed_edges(k: &Kernel, b: &Brep) -> usize {
    let mut n = 0;
    for e in p1::edges(b, None).unwrap() {
        let ends = edge::vertices(b, e, None).unwrap();
        if ends[0].is_none() || ends[0] != ends[1] {
            continue;
        }
        let c = edge::curve(b, e).unwrap().unwrap();
        let ivl = edge::interval(b, e).unwrap();
        let p = c.evaluate_point(k, ivl.min()).unwrap();
        let q = c.evaluate_point(k, ivl.max()).unwrap();
        if p.distance(q) > 1e-9 {
            n += 1;
        }
    }
    n
}

fn assert_valid(k: &mut Kernel, b: &mut Brep, what: &str) {
    let check = check_brep(k, b, CheckLevel::Level2).unwrap();
    assert_eq!(check.failure_count(), 0, "{what}: {:?}", check.lines());
}

#[test]
fn wr_619_strip_union_is_one_solid() {
    let mut k = Kernel::default();
    let (mut a, mut b) = strip_cubes(&mut k, 5e-6);
    eprintln!("WR619 operands: A {:?} B {:?}", shape(&a), shape(&b));
    assert_valid(&mut k, &mut a, "A");
    assert_valid(&mut k, &mut b, "B");
    let mut u = boolean_union(&mut k, a, b).unwrap();
    eprintln!("WR619 union: {:?}", shape(&u));
    assert_eq!(shape(&u).3, 1, "one solid region");
    assert!(shape(&u).4, "manifold solid");
    assert_eq!(collapsed_edges(&k, &u), 0, "no closed edge on a speck");
    assert_valid(&mut k, &mut u, "union");
    let want = 2.0 * SIDE * SIDE * SIDE;
    let v = volume(&k, &mut u);
    assert!(
        (v - want).abs() <= ACCURACY * want,
        "volume {v}, want {want}"
    );
}

/// The failing union 1e-5 apart (WR-614): recorded, whatever it gives.
#[test]
fn wr_619_strip_union_1e5_is_recorded() {
    let mut k = Kernel::default();
    let (a, b) = strip_cubes(&mut k, 1e-5);
    match boolean_union(&mut k, a, b) {
        Ok(mut u) => {
            let check = check_brep(&mut k, &mut u, CheckLevel::Level2).unwrap();
            eprintln!(
                "WR619 d=1e-5: Ok {:?}, check failures {}",
                shape(&u),
                check.failure_count()
            );
        }
        Err(e) => eprintln!("WR619 d=1e-5: Err {e:?}"),
    }
}

/// A genuine closed edge on a vertex (a circle whose ends coincide, its samples leaving the
/// vertex) is imprinted: a cylinder on a box's top, at radius 1 and at radius 1e-3 (well above
/// the 1e-4 check tolerance; at 1.6e-5 its cap plane would be below it), gives one valid
/// manifold solid of volume 64 + pi r^2.
#[test]
fn wr_619_keeps_closed_edges_on_a_vertex() {
    for radius in [1.0, 1e-3] {
        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 4.0, 4.0, 4.0).unwrap();
        let b = create_cylinder(&mut k, Point3::new(2.0, 2.0, 4.0), radius, 1.0).unwrap();
        let mut u = boolean_union(&mut k, a, b).unwrap();
        assert_valid(&mut k, &mut u, "union");
        eprintln!("WR619 circle radius {radius}: {:?}", shape(&u));
        assert_eq!((shape(&u).3, shape(&u).4), (1, true), "radius {radius}");
        let want = 64.0 + std::f64::consts::PI * radius * radius;
        let v = volume(&k, &mut u);
        assert!(
            (v - want).abs() <= ACCURACY * want,
            "radius {radius}: volume {v}, want {want}"
        );
    }
}

/// WR-306 (#1058): a closed intersection curve on one vertex is absorbed into it only when
/// a certified hull of the curve lies within the vertex definition's tolerance. Circles of
/// radius 1e-3, 2e-3 and 3e-3 (circumferences 6.3e-3 to 1.9e-2) all lie inside the
/// Boolean's 0.01 capture ball, and the fork's bound (twice that ball's radius, 0.02) dropped
/// each of them, leaving the cylinder beside the box (9 faces, 2 solid regions). Each is
/// imprinted: 8 faces, 15 edges, 10 vertices, one valid manifold solid of volume
/// 64 + pi r^2.
#[test]
fn wr_306_keeps_small_closed_curves_inside_the_capture_ball() {
    for radius in [1e-3, 2e-3, 3e-3] {
        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 4.0, 4.0, 4.0).unwrap();
        let b = create_cylinder(&mut k, Point3::new(2.0, 2.0, 4.0), radius, 1.0).unwrap();
        let mut u = boolean_union(&mut k, a, b).unwrap();
        assert_valid(&mut k, &mut u, "union");
        assert_eq!(shape(&u), (8, 15, 10, 1, true), "radius {radius}");
        let want = 64.0 + std::f64::consts::PI * radius * radius;
        let v = volume(&k, &mut u);
        assert!(
            (v - want).abs() <= ACCURACY * want,
            "radius {radius}: volume {v}, want {want}"
        );
    }
}

/// 1.5e-5 apart the speck reaches 1.25e-5 from B-rep 1's vertex, past its definition's
/// tolerance (1e-5), so it is not skipped (skipping it there would leave edges 1.25e-5 from
/// the vertex, past half its tolerance). The union, difference and intersection are still
/// wrong there, as on the pinned C++ (open, tangency-labs/solidcore#1794; the
/// `boolean.api_brep` rows `wr614_strip_*_d1.5e-05` are known failing): recorded, whatever
/// they give, a refusal too (the intersection kept both faces of the strip the intersection
/// took for one coincident pair, bounded by the same edges, and is refused for it, #35697).
#[test]
fn wr_619_strip_1_5e5_is_recorded() {
    type Op = fn(&mut Kernel, Brep, Brep) -> solidcore::Result<Brep>;
    let ops: [(&str, Op); 3] = [
        ("union", boolean_union),
        ("difference", boolean_difference),
        ("intersection", boolean_intersection),
    ];
    for (name, op) in ops {
        let mut k = Kernel::default();
        let (a, b) = strip_cubes(&mut k, 1.5e-5);
        let mut r = match op(&mut k, a, b) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("WR619 1.5e-5 {name}: Err {e:?}");
                continue;
            }
        };
        let store = AttributeStore::default();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let v = brep_volume(&k, &mut r, ACCURACY, &attrs).ok();
        let check = check_brep(&mut k, &mut r, CheckLevel::Level2).unwrap();
        eprintln!(
            "WR619 1.5e-5 {name}: {:?} volume {v:?} check failures {}",
            shape(&r),
            check.failure_count()
        );
    }
}

/// A minus B, B touching A along the strip (their overlap is a wedge under 1e-8 mm^3):
/// box A as it was (upstream leaves a non-manifold body with a sheet), 1e-5 and 5e-6
/// apart.
#[test]
fn wr_619_strip_difference_is_box_a() {
    for d in [1e-5, 5e-6] {
        let mut k = Kernel::default();
        let (a, b) = strip_cubes(&mut k, d);
        let mut r = boolean_difference(&mut k, a, b).unwrap();
        assert_eq!(shape(&r), (6, 12, 8, 1, true), "d = {d}");
        assert_eq!(
            collapsed_edges(&k, &r),
            0,
            "d = {d}: no closed edge on a speck"
        );
        assert_valid(&mut k, &mut r, "difference");
        let want = SIDE * SIDE * SIDE;
        let v = volume(&k, &mut r);
        assert!(
            (v - want).abs() <= ACCURACY * want,
            "d = {d}: volume {v}, want {want}"
        );
    }
}

/// A and B touching along the strip: their intersection is empty (upstream
/// leaves two sheets of the strip), 1e-5 and 5e-6 apart.
#[test]
fn wr_619_strip_intersection_is_empty() {
    for d in [1e-5, 5e-6] {
        let mut k = Kernel::default();
        let (a, b) = strip_cubes(&mut k, d);
        let r = boolean_intersection(&mut k, a, b).unwrap();
        assert_eq!(shape(&r).0, 0, "d = {d}: no faces");
        assert_eq!(shape(&r).3, 0, "d = {d}: no solid region");
    }
}

/// An ordinary union of two boxes sharing their bottom plane: one manifold solid of volume
/// 64 + 16 - 8 = 72.
#[test]
fn wr_619_leaves_coplanar_bottoms_alone() {
    let mut k = Kernel::default();
    let a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 4.0, 4.0, 4.0).unwrap();
    let b = create_box(&mut k, Point3::new(2.0, 1.0, 0.0), 4.0, 2.0, 2.0).unwrap();
    let mut u = boolean_union(&mut k, a, b).unwrap();
    eprintln!("WR619 coplanar bottoms: {:?}", shape(&u));
    assert_eq!((shape(&u).3, shape(&u).4), (1, true));
    assert_valid(&mut k, &mut u, "union");
    let v = volume(&k, &mut u);
    assert!((v - 72.0).abs() <= ACCURACY * 72.0, "volume {v}");
}

/// tangency-labs/solidcraft#35136: a cut whose tool corner grazes the face its end face ends
/// in. The part is the box x in [0, 14.4], y in [0, 0.301], z in [-3, 0]; P is its top face
/// z = 0. The tool is a prism along +x from x = -13.6 to its end face F at x = 1.0636, whose
/// (y, z) section has its corner C at (0.17003, h): its wall W leaves C toward +y falling
/// 1.752e-4 per unit, its face A toward -y along a circular arc of radius 9.9 leaving C
/// falling 4.99e-4 per unit (or along that tangent line). Both bodies carry the tolerance
/// 3.6474e-6 of the reported part; the classification of the curve F meets P along works at
/// the intersection tolerance 2e-5 there (the sum of the edge zones).
///
/// With C a few tolerances above P, the line F cuts P along stays within that tolerance of
/// F's edge with A from where A crosses P up to C, and of F's edge with W from C on. Its
/// classification on F has those two runs, split at C. The case-2 heuristic of
/// `AreCoincidentMaybe` took the run along the A edge, short beside that long edge and
/// ending near C, for a mislabel and joined it to the W run across C; the joined run found
/// no vertex on the W edge at its start, its edge definition was dropped and the cut was
/// refused with the loop left open (`LoopLeftOpenAcrossCut`). A run proved within the
/// tolerance of its edge over its whole length is coincident, as a straight run along a
/// straight edge is (#15718); with A a plane the cut always built.
mod issue_35136_corner_grazing_the_face_the_cut_ends_in {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::curve::curve::Curve;
    use solidcore::curve::ellipse::Ellipse;
    use solidcore::error::SolidError;
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::kernel::UpstreamFixes;
    use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use solidcore::math::det;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;
    use solidcore::topology::brep::p1;
    use solidcore::topology::brep::p2::{is_manifold_solid, set_tolerance};
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::{Brep, Kernel};

    const YC: f64 = 0.17003;
    const W_SLOPE: f64 = 1.752e-4;
    const A_SLOPE: f64 = 4.99e-4;
    const R: f64 = 9.9;
    const ARC_DEG: f64 = 4.6;
    const Y_W_END: f64 = 0.80;
    const Z_BOTTOM: f64 = -3.5;
    const TOOL_X0: f64 = -13.6;
    const TOOL_X1: f64 = 1.0636;
    const PART_X: f64 = 14.4;
    const PART_Y: f64 = 0.301;
    const PART_Z: f64 = 3.0;
    const TOLERANCE: f64 = 3.647_421_593_368_220_8e-6;
    /// The intersection tolerance the curve classification works at here, the sum of the two
    /// edge zone tolerances of 1e-5.
    const XSECT_TOL: f64 = 2e-5;

    /// The volume bound: every face of the result lies on its exact surface, and an edge may
    /// lie up to the intersection tolerance off a face it bounds, so a face's boundary, and a
    /// sliver of material thinner than that tolerance kept or merged away, changes the
    /// volume by at most the tolerance times the part's width over the cut's length, twice.
    fn bound(cut_length: f64) -> f64 {
        2.0 * XSECT_TOL * PART_Y * cut_length
    }

    fn line(a: Point3, b: Point3) -> Curve {
        Curve::from(create_line_segment(a, b).unwrap())
    }

    fn sweep(k: &mut Kernel, cs: &[Curve], dist: f64) -> Brep {
        let refs: Vec<Option<&Curve>> = cs.iter().map(Some).collect();
        create_linear_sweep(k, &refs, Vec3::new(1.0, 0.0, 0.0), dist, true).unwrap()
    }

    fn part(k: &mut Kernel) -> Brep {
        let p = |y: f64, z: f64| Point3::new(0.0, y, z);
        let pts = [
            p(0.0, -PART_Z),
            p(PART_Y, -PART_Z),
            p(PART_Y, 0.0),
            p(0.0, 0.0),
        ];
        let cs: Vec<Curve> = (0..4).map(|i| line(pts[i], pts[(i + 1) % 4])).collect();
        sweep(k, &cs, PART_X)
    }

    /// The unit normal of A at C toward its centre (below), as (y, z).
    fn arc_normal() -> (f64, f64) {
        let n = (1.0 + A_SLOPE * A_SLOPE).sqrt();
        (A_SLOPE / n, -1.0 / n)
    }

    fn tool(k: &mut Kernel, h: f64, x1: f64, arc: bool) -> Brep {
        let p = |y: f64, z: f64| Point3::new(TOOL_X0, y, z);
        let corner = p(YC, h);
        let w_end = p(Y_W_END, h - W_SLOPE * (Y_W_END - YC));
        let n = (1.0 + A_SLOPE * A_SLOPE).sqrt();
        let (ty, tz) = (-1.0 / n, -A_SLOPE / n);
        let (my, mz) = arc_normal();
        let (a_end, a_curve) = if arc {
            let centre = p(YC + R * my, h + R * mz);
            let ux = Vec3::new(0.0, -my, -mz);
            let uy = Vec3::new(0.0, ty, tz);
            let th = ARC_DEG.to_radians();
            let end = centre + ux * (R * det::cos(th)) + uy * (R * det::sin(th));
            let frame = Axis2Placement::new(centre, ux, uy);
            let ivl = Extent1d::from_min_max(0.0, ARC_DEG);
            let a = Ellipse::create_canonical_circle(k, &frame, R, Some(&ivl), None).unwrap();
            (end, Curve::from(a))
        } else {
            let end = p(-0.62, h - A_SLOPE * (YC + 0.62));
            (end, line(corner, end))
        };
        let foot_a = p(a_end.y, Z_BOTTOM);
        let foot_w = p(Y_W_END, Z_BOTTOM);
        let cs = vec![
            a_curve,
            line(a_end, foot_a),
            line(foot_a, foot_w),
            line(foot_w, w_end),
            line(w_end, corner),
        ];
        sweep(k, &cs, x1 - TOOL_X0)
    }

    /// The closed-form volume of the part minus the tool, whose top over the part's width
    /// lies below P between y = 0 and where A crosses P, and between where W crosses P and
    /// y = `PART_Y`: the part's section less the area between P and the tool's top there.
    fn expected_volume(h: f64, x1: f64, arc: bool) -> f64 {
        // W: z = h - W_SLOPE (y - YC), below P from y_w on
        let y_w = YC + h / W_SLOPE;
        let below_w = if y_w < PART_Y {
            W_SLOPE / 2.0 * (PART_Y - y_w) * (PART_Y - y_w)
        } else {
            0.0
        };
        // A, from y = 0 up to where it crosses P
        let below_a = if arc {
            let (my, mz) = arc_normal();
            let (cy, cz) = (YC + R * my, h + R * mz);
            let y_a = cy - (R * R - cz * cz).sqrt();
            // the integral of sqrt(R^2 - u^2)
            let f = |u: f64| (u * (R * R - u * u).sqrt() + R * R * det::asin(u / R)) / 2.0;
            -(cz * y_a + f(y_a - cy) - f(-cy))
        } else {
            let y_a = YC - h / A_SLOPE;
            -(h - A_SLOPE * YC) * y_a / 2.0
        };
        let cut_x = x1.min(PART_X);
        PART_X * PART_Y * PART_Z - cut_x * (PART_Y * PART_Z - below_w - below_a)
    }

    /// The cut at C h above P: its solids, whether manifold, the level-2 check's failures
    /// and the volume, or the refusal.
    fn cut(h: f64, x1: f64, arc: bool) -> Result<(usize, bool, usize, f64), String> {
        cut_with(Some(TOLERANCE), h, x1, arc).map_err(|e| format!("{e:?}"))
    }

    /// [`cut`] with both bodies at `tolerance`, or at the default tolerance (1e-5) for `None`.
    fn cut_with(
        tolerance: Option<f64>,
        h: f64,
        x1: f64,
        arc: bool,
    ) -> Result<(usize, bool, usize, f64), SolidError> {
        let mut k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Default::default()
        };
        let mut a = part(&mut k);
        let mut b = tool(&mut k, h, x1, arc);
        if let Some(t) = tolerance {
            set_tolerance(&k, &mut a, t, false, true).unwrap();
            set_tolerance(&k, &mut b, t, false, true).unwrap();
        }
        let mut r = boolean_difference(&mut k, a, b)?;
        let solids = p1::regions(&r, None)
            .unwrap()
            .into_iter()
            .filter(|&x| Some(x) != r.infinite_region())
            .count();
        let manifold = is_manifold_solid(&r).unwrap();
        let failures = check_brep(&mut k, &mut r, CheckLevel::Level2)
            .unwrap()
            .failure_count();
        let store = AttributeStore::default();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        let v = brep_volume(&k, &mut r, 1e-9, &attrs).unwrap();
        Ok((solids, manifold, failures, v))
    }

    fn assert_one_solid_of_its_volume(what: &str, h: f64, x1: f64, arc: bool) {
        let got = cut(h, x1, arc);
        let (solids, manifold, failures, v) =
            got.unwrap_or_else(|e| panic!("{what}: the cut is refused: {e}"));
        assert_eq!((solids, manifold, failures), (1, true, 0), "{what}");
        let want = expected_volume(h, x1, arc);
        let b = bound(x1.min(PART_X));
        assert!(
            (v - want).abs() <= b,
            "{what}: volume {v}, closed form {want} +- {b}"
        );
    }

    /// C 6.64e-6 above P (the reported part's height), and 1.5e-5 above it: past the
    /// operands' tolerance, within the intersection tolerance.
    #[test]
    fn a_cut_whose_corner_grazes_the_face_it_ends_in_is_one_solid() {
        assert_one_solid_of_its_volume("C 6.64e-6 above P", 6.64e-6, TOOL_X1, true);
        assert_one_solid_of_its_volume("C 1.5e-5 above P", 1.5e-5, TOOL_X1, true);
    }

    /// The cuts that built before: C within the operands' tolerance of P, the tool run
    /// through the part, and A a plane.
    #[test]
    fn the_cuts_beside_it_still_build() {
        assert_one_solid_of_its_volume("C 2e-6 above P", 2e-6, TOOL_X1, true);
        assert_one_solid_of_its_volume("the tool through the part", 6.64e-6, 20.0, true);
        assert_one_solid_of_its_volume("A a plane", 6.64e-6, TOOL_X1, false);
    }

    /// tangency-labs/solidcraft#35697: the 2e-6 case above at the default tolerance 1e-5 (C
    /// 5.48e-6 above P, 0.55 of the tolerance). W crosses P at y = `YC + h / W_SLOPE`, about
    /// 0.2013, inside the part, and on either side of that line one of the two faces lies within
    /// the intersection tolerance 2e-5 of the other's plane over its whole extent (W at most
    /// 5.48e-6 below P on one side, P at most 1.75e-5 off W at y = `PART_Y` on the other). So the
    /// intersection takes their pieces there for one coincident pair and makes no edge where they
    /// cross. The merge kept a strip of each, bounded by the same four edges, which close a
    /// bow-tie sliver thinner than the tolerance between them, and returned it as a second solid
    /// that touches the first along two edges. A coincident pair bounds nothing between its two
    /// faces: the piece goes, and the cut is one solid of its closed-form volume.
    #[test]
    fn a_cut_whose_coincident_pair_closes_a_piece_of_its_own_is_one_solid() {
        for (what, x1) in [("the cut", TOOL_X1), ("the tool through the part", 20.0)] {
            let (solids, manifold, failures, v) = cut_with(None, 5.48e-6, x1, true)
                .unwrap_or_else(|e| panic!("{what}: refused: {e}"));
            assert_eq!((solids, manifold, failures), (1, true, 0), "{what}");
            let want = expected_volume(5.48e-6, x1, true);
            let b = bound(x1.min(PART_X));
            assert!(
                (v - want).abs() <= b,
                "{what}: volume {v}, closed form {want} +- {b}"
            );
        }
    }

    /// The cuts beside it at the default tolerance build one solid of the closed-form volume:
    /// C 1.82e-5 above P (the 6.64e-6 case above scaled to the tolerance), also with A a plane
    /// and with the tool run through the part, C 4.11e-5 above P (the 1.5e-5 case scaled), and C
    /// 2e-6 above P, where P at y = `PART_Y` lies 2.09e-5 off W's plane, past the intersection
    /// tolerance, so the crossing stays an edge.
    #[test]
    fn the_cuts_beside_it_at_the_default_tolerance_build() {
        for (what, h, x1, arc) in [
            ("C 1.82e-5 above P", 1.82e-5, TOOL_X1, true),
            ("C 1.82e-5 above P, A a plane", 1.82e-5, TOOL_X1, false),
            (
                "C 1.82e-5 above P, the tool through the part",
                1.82e-5,
                20.0,
                true,
            ),
            ("C 4.11e-5 above P", 4.11e-5, TOOL_X1, true),
            ("C 2e-6 above P", 2e-6, TOOL_X1, true),
        ] {
            let (solids, manifold, failures, v) = cut_with(None, h, x1, arc)
                .unwrap_or_else(|e| panic!("{what}: the cut is refused: {e}"));
            assert_eq!((solids, manifold, failures), (1, true, 0), "{what}");
            let want = expected_volume(h, x1, arc);
            let b = bound(x1.min(PART_X));
            assert!(
                (v - want).abs() <= b,
                "{what}: volume {v}, closed form {want} +- {b}"
            );
        }
    }

    /// tangency-labs/solidcraft#35742: the 5.48e-6 case above with A a plane, at the default
    /// tolerance. A crosses P at y = `YC - h / A_SLOPE`, about 0.159; the strip rule takes no
    /// pair of them (P lies 7.9e-5 off A's plane at y = 0), and W and P are one pair as above.
    /// The merge built the right solid but kept the tool's top above P, the A piece from its
    /// crossing with P to C and the W strip from C on, as two faces with the outside on both
    /// sides, hanging off the solid's edges: one solid, not manifold, returned as success. A
    /// face with the outside on both sides whose interior lies in open void without it bounds
    /// no solid of the regularized result and is removed, as a cone sheet is (#2963). So were
    /// C 1e-5 above P and the tool run through the part.
    #[test]
    fn a_planar_cut_whose_corner_grazes_the_face_it_ends_in_leaves_no_sheet() {
        for (what, h, x1) in [
            ("C 5.48e-6 above P", 5.48e-6, TOOL_X1),
            ("C 1e-5 above P", 1e-5, TOOL_X1),
            (
                "C 5.48e-6 above P, the tool through the part",
                5.48e-6,
                20.0,
            ),
        ] {
            let (solids, manifold, failures, v) = cut_with(None, h, x1, false)
                .unwrap_or_else(|e| panic!("{what}: the cut is refused: {e}"));
            assert_eq!((solids, manifold, failures), (1, true, 0), "{what}");
            let want = expected_volume(h, x1, false);
            let b = bound(x1.min(PART_X));
            assert!(
                (v - want).abs() <= b,
                "{what}: volume {v}, closed form {want} +- {b}"
            );
        }
    }
}

/// tangency-labs/solidcraft#35697: a cut whose main part is right and which leaves, beside it, a
/// crumb the two faces of one coincident pair close by themselves. The block is x in [0, 14.4],
/// y in [0, 2], z in [-3, 0]; each tool is a prism along x from -13.6 whose (y, z) section ends
/// in planes over the block's top P that cross it at 1e-6 to 1e-4. (The reported cut, with
/// SolidCraft's own bodies, is `a_cut_leaves_no_crumb_beside_the_block` in `solidcore-ops`.)
mod issue_35697_a_crumb_beside_the_body {
    use super::{boolean_difference, boolean_intersection, boolean_union, strip_cubes};
    use solidcore::curve::curve::Curve;
    use solidcore::error::boolean::BooleanFailure;
    use solidcore::error::SolidError;
    use solidcore::geom::attribute::{AttributeStore, ObjectKey};
    use solidcore::kernel::UpstreamFixes;
    use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::sweep::api_brep::create_linear_sweep;
    use solidcore::topology::brep::p1;
    use solidcore::topology::brep::p2::{is_manifold_solid, set_tolerance};
    use solidcore::topology::brep::validation::{check_brep, CheckLevel};
    use solidcore::{Brep, Kernel};

    const X: f64 = 14.4;
    const Y: f64 = 2.0;
    const Z: f64 = 3.0;
    const TOOL_X0: f64 = -13.6;
    /// The tolerance SolidCraft's bodies carry into a cut.
    const TOL: f64 = 2e-5;

    /// Where a tool ends along x, and its (y, z) corners over the block's top from high y to
    /// low.
    type Tool = (f64, &'static [(f64, f64)]);

    /// Cuts whose merge keeps both faces of a coincident pair, which close a piece of their own.
    const LEAVE_A_CRUMB: [Tool; 7] = [
        ONE,
        (
            6.639199475445384,
            &[
                (2.6, -1.89424291633408e-5),
                (0.9544083494564504, -1.4015626932558223e-5),
                (-0.6000000000000001, 2.4902945248344332e-5),
            ],
        ),
        (
            8.931644357451031,
            &[
                (2.6, 5.422002864654319e-5),
                (1.028580202957629, -2.7643987373285115e-5),
                (-0.6000000000000001, -5.71450710094238e-5),
            ],
        ),
        (
            0.7898922523920924,
            &[
                (2.6, -1.8706885619961264e-5),
                (0.8178512124051335, -1.882087141715567e-5),
                (-0.6000000000000001, 1.594676310394832e-5),
            ],
        ),
        (
            6.2874605274340585,
            &[
                (2.6, -2.627297424165783e-5),
                (1.6855386448205665, -2.6046521071533233e-5),
                (0.4807379639112329, 1.5013739705325228e-5),
                (-0.6000000000000001, 1.9019793561901465e-5),
            ],
        ),
        (
            8.136373234046241,
            &[
                (2.6, 2.758630946207671e-5),
                (1.2894799125461092, -1.4935594805271645e-5),
                (0.6636486955617826, -5.267213832561844e-5),
                (-0.6000000000000001, -5.262411388589287e-5),
            ],
        ),
        (
            5.682520272394959,
            &[
                (2.6, 6.116412589358424e-5),
                (1.513289301999067, -2.0285580155954337e-5),
                (1.0719900070391817, -6.071914343105869e-5),
                (-0.07246250080112748, 6.620442131937085e-5),
                (-0.6000000000000001, 2.521212057892925e-5),
            ],
        ),
    ];
    const ONE: Tool = (
        3.5262533672698546,
        &[
            (2.6, -1.7799065969371123e-5),
            (0.8471965652717691, -1.490972468777188e-5),
            (-0.6000000000000001, 1.4567352706334985e-5),
        ],
    );

    fn kernel() -> Kernel {
        Kernel {
            fixes: UpstreamFixes::all(),
            ..Default::default()
        }
    }

    fn prism(k: &mut Kernel, section: &[(f64, f64)], x0: f64, x1: f64) -> Brep {
        let at = |i: usize| {
            let (y, z) = section[i % section.len()];
            Point3::new(x0, y, z)
        };
        let cs: Vec<Curve> = (0..section.len())
            .map(|i| Curve::from(create_line_segment(at(i), at(i + 1)).unwrap()))
            .collect();
        let refs: Vec<Option<&Curve>> = cs.iter().map(Some).collect();
        create_linear_sweep(k, &refs, Vec3::new(1.0, 0.0, 0.0), x1 - x0, true).unwrap()
    }

    fn block(k: &mut Kernel) -> Brep {
        prism(k, &[(0.0, -Z), (Y, -Z), (Y, 0.0), (0.0, 0.0)], 0.0, X)
    }

    /// The tool under the corners `top`, flat at z = -3.5.
    fn tool(k: &mut Kernel, (x1, top): Tool) -> Brep {
        let mut s = vec![(top[top.len() - 1].0, -3.5), (top[0].0, -3.5)];
        s.extend_from_slice(top);
        prism(k, &s, TOOL_X0, x1)
    }

    /// `a` less `b`, both at [`TOL`].
    fn cut(k: &mut Kernel, mut a: Brep, mut b: Brep) -> Brep {
        set_tolerance(k, &mut a, TOL, false, true).unwrap();
        set_tolerance(k, &mut b, TOL, false, true).unwrap();
        boolean_difference(k, a, b).unwrap_or_else(|e| panic!("refused: {e:?}"))
    }

    fn volume(k: &Kernel, b: &mut Brep) -> f64 {
        let store = AttributeStore::default();
        let attrs = PropertyAttributes {
            store: &store,
            key_of: &|_| ObjectKey(0),
        };
        brep_volume(k, b, 1e-9, &attrs).unwrap()
    }

    /// The regions other than the infinite one, whether manifold, and the level-2 check's
    /// failures.
    fn shape(k: &mut Kernel, b: &mut Brep) -> (usize, bool, usize) {
        let regions = p1::regions(b, None)
            .unwrap()
            .into_iter()
            .filter(|&r| Some(r) != b.infinite_region())
            .count();
        let manifold = is_manifold_solid(b).unwrap();
        let failures = check_brep(k, b, CheckLevel::Level2)
            .unwrap()
            .failure_count();
        (regions, manifold, failures)
    }

    /// The area between the block's top and the polyline `top` where it runs below it, over the
    /// block's width: what the cut leaves there of each unit of its length.
    fn left_above(top: &[(f64, f64)]) -> f64 {
        let mut area = 0.0;
        for w in top.windows(2) {
            let ((y1, z1), (y0, z0)) = (w[0], w[1]);
            let z = |y: f64| z0 + (z1 - z0) * (y - y0) / (y1 - y0);
            let (a, b) = (y0.max(0.0), y1.min(Y));
            if a >= b {
                continue;
            }
            let (za, zb) = (z(a), z(b));
            let depth = (-za).max(-zb).max(0.0);
            area += if za * zb >= 0.0 {
                ((-za).max(0.0) + (-zb).max(0.0)) / 2.0 * (b - a)
            } else {
                // a triangle up to where it crosses the top
                depth * (b - a) * depth / (za - zb).abs() / 2.0
            };
        }
        area
    }

    /// `v` against the block less the tool's length of it, with what the tool leaves above
    /// itself: each face lies on its exact plane and an edge up to the intersection tolerance,
    /// the two bodies' 2e-5 together, off a face it bounds, so a sliver kept or merged away
    /// changes the volume by at most twice that over the cut's part of P.
    fn assert_volume(what: &str, v: f64, (x1, top): Tool) {
        let want = X * Y * Z - x1 * (Y * Z - left_above(top));
        let bound = 2.0 * (2.0 * TOL) * Y * x1;
        assert!(
            (v - want).abs() <= bound,
            "{what}: volume {v}, closed form {want} +- {bound}"
        );
    }

    /// The crumb goes and the block stays, one solid of the closed-form volume. Main returned
    /// the block and the crumb as two solids touching along edges.
    #[test]
    fn a_cut_that_leaves_a_crumb_is_one_solid() {
        for (i, t) in LEAVE_A_CRUMB.into_iter().enumerate() {
            let mut k = kernel();
            let a = block(&mut k);
            let b = tool(&mut k, t);
            let mut r = cut(&mut k, a, b);
            assert_eq!(shape(&mut k, &mut r), (1, true, 0), "cut {i}");
            let v = volume(&k, &mut r);
            assert_volume(&format!("cut {i}"), v, t);
        }
    }

    /// A sound part is kept however small: the block has a second lump, a cube of side 0.01,
    /// whose 1e-6 mm³ are less than the crumb's 2e-5. The crumb goes, the cube stays.
    #[test]
    fn a_sound_part_smaller_than_the_crumb_stays() {
        let mut k = kernel();
        let a = block(&mut k);
        let cube = create_box(&mut k, Point3::new(5.0, 5.0, 5.0), 0.01, 0.01, 0.01).unwrap();
        let a = boolean_union(&mut k, a, cube).unwrap();
        let b = tool(&mut k, ONE);
        let mut r = cut(&mut k, a, b);
        assert_eq!(shape(&mut k, &mut r), (2, true, 0));
        assert_eq!(p1::faces(&r, None).unwrap().len(), 12);
        let of_the_cube = p1::vertices(&r, None)
            .unwrap()
            .into_iter()
            .filter(|&v| r.vertex(v).unwrap().point.z > 1.0)
            .count();
        assert_eq!(of_the_cube, 8);
    }

    /// The tool's underside leans off the block's bottom too: a crumb on each side, and both go.
    #[test]
    fn two_crumbs_beside_one_body_both_go() {
        let (x1, top) = ONE;
        let bottom = [(2.5, -3e-5), (1.4, 2e-6), (-0.6, -6e-6)];
        let mut section = top.to_vec();
        section.extend(bottom.iter().rev().map(|&(y, z)| (y, -Z - z)));
        let mut k = kernel();
        let a = block(&mut k);
        let b = prism(&mut k, &section, TOOL_X0, x1);
        let mut r = cut(&mut k, a, b);
        assert_eq!(shape(&mut k, &mut r), (1, true, 0));
        let v = volume(&k, &mut r);
        let want = X * Y * Z - x1 * (Y * Z - left_above(top) - left_above(&bottom));
        assert!((v - want).abs() <= 8.0 * TOL * Y * x1, "{v}, want {want}");
    }

    fn kept_twice(e: &SolidError) -> bool {
        matches!(
            e.boolean_failure(),
            Some(BooleanFailure::CoincidentPairKeptTwice { .. })
        )
    }

    /// The sliver is part of the body where it lies on a face of it, here in the join of the
    /// block and a tool whose ridge at y = 1.8087 runs 4.6e-5 above P: one face of the pair
    /// lies between the sliver and the outside, the other between it and the rest of the body.
    /// Refused by its cause, as before the crumbs went.
    #[test]
    fn a_sliver_on_a_face_of_the_body_is_refused() {
        let mut k = kernel();
        let a = block(&mut k);
        let b = tool(
            &mut k,
            (
                4.338406989639693,
                &[
                    (2.6, -5.474184533004175e-6),
                    (1.8086615584312773, 4.6199883049968023e-5),
                    (0.41104689950028017, 6.169916455596241e-6),
                    (-0.6000000000000001, -3.419515637348e-5),
                ],
            ),
        );
        let e = boolean_union(&mut k, a, b).unwrap_err();
        assert!(kept_twice(&e), "{e:?}");
    }

    /// Where the pair's two faces are all there is, nothing is left without them, and the
    /// result is refused by its cause: the two cubes of `strip_cubes` 1.5e-5 deep in each other
    /// share a wedge of 4.5e-9 mm³.
    #[test]
    fn a_result_that_is_only_the_crumb_is_refused() {
        let mut k = Kernel::default();
        let (a, b) = strip_cubes(&mut k, 1.5e-5);
        let e = boolean_intersection(&mut k, a, b).unwrap_err();
        assert!(kept_twice(&e), "{e:?}");
    }

    /// The block x by y by z at the default tolerance, cut through along z by a bar 1 wide whose
    /// two ends stand `near` past y = 0 and `far` past y = `size[1]`, each at the bar's low x and
    /// high x, and which ends at z = `top`.
    fn barred(
        size: [f64; 3],
        x: f64,
        near: [f64; 2],
        far: [f64; 2],
        top: f64,
    ) -> Result<(usize, bool, usize, f64), SolidError> {
        let mut k = kernel();
        let [l, w, h] = size;
        // the sweep runs along x, so the block's x, y, z lie along y, z, x
        let a = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), h, l, w)?;
        let section = [
            (x, -near[0]),
            (x + 1.0, -near[1]),
            (x + 1.0, w + far[1]),
            (x, w + far[0]),
        ];
        let b = prism(&mut k, &section, -1.0, top);
        let mut r = boolean_difference(&mut k, a, b)?;
        let (solids, manifold, failures) = shape(&mut k, &mut r);
        Ok((solids, manifold, failures, volume(&k, &mut r)))
    }

    /// tangency-labs/solidcraft#35742, in review: a bar that divides the block and ends a few 1e-6
    /// past its far side at one corner and short of it at the other. The larger piece, open to the
    /// outside there, has the outside on both sides of each of its faces, as a stray sheet has;
    /// they were taken for sheets one by one, and the smaller piece was returned as one sound
    /// solid (36 mm³ of 234 in the first case). A result that is a manifold solid holds both.
    #[test]
    fn a_piece_open_to_the_outside_is_no_sheet() {
        for (size, x, near, far, top) in [
            ([14.0, 6.0, 3.0], 11.0, [1.0, 1.0], [-6e-6, 4e-6], 4.0),
            ([9.0, 6.0, 2.0], 2.0, [-7e-6, -1e-6], [-1e-5, 3e-6], 4.0),
            ([14.0, 6.0, 3.0], 8.0, [1.0, 1.0], [-9e-6, -1e-6], 3.000_006),
        ] {
            let Ok((solids, manifold, failures, v)) = barred(size, x, near, far, top) else {
                continue;
            };
            let [l, w, h] = size;
            let want = (l - 1.0) * w * h;
            // both ends within the intersection tolerance of the block's sides
            let bound = 2.0 * 2e-5 * (h + w);
            assert!(
                !manifold || ((solids, failures) == (2, 0) && (v - want).abs() <= bound),
                "bar at {x}, ends {near:?} {far:?}: {solids} solids of {v}, want 2 of {want}"
            );
        }
    }
}

/// #35699: a cut the Boolean refuses after it left out an edge of the intersection it could
/// not place on its faces names that edge as the cause, under the refusal it gave before.
/// The cuts are `boolean_api`'s cuts of a solid cone at its rim or apex by a 3 mm square
/// prism standing on Z (`a_cut_at_the_rim_or_apex_of_a_solid_cone_is_never_an_invalid_body`),
/// which may refuse.
mod issue_35699_a_cut_refused_after_an_edge_left_out {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::curve::curve::Curve;
    use solidcore::error::boolean::BooleanFailure;
    use solidcore::error::{Reason, SM_ERR};
    use solidcore::math::det;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::primitive::api_primitives::create_cone;
    use solidcore::sweep::api_brep::create_linear_sweep;
    use solidcore::{Kernel, SolidError};

    /// The difference of the cone (`frustum`: base radius 12, top radius 4, height 8; else
    /// base radius 4 and apex at height 8) less the square prism from z = -1 to 10 with a
    /// corner at radius `corner_r` on the ray at `deg` degrees (45 written as halves of
    /// sqrt 2), one side along that ray, the other square to it.
    fn cone_cut(frustum: bool, corner_r: f64, deg: f64) -> Result<(), SolidError> {
        let mut k = Kernel::default();
        let cone = if frustum {
            create_cone(&mut k, Point3::ZERO, 12.0, 4.0, 8.0).unwrap()
        } else {
            create_cone(&mut k, Point3::ZERO, 4.0, 0.0, 8.0).unwrap()
        };
        let ray = if deg == 45.0 {
            (
                std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
            )
        } else {
            (det::cos(deg.to_radians()), det::sin(deg.to_radians()))
        };
        let across = (-ray.1, ray.0);
        let c = (corner_r * ray.0, corner_r * ray.1);
        let q = [
            c,
            (c.0 + 3.0 * ray.0, c.1 + 3.0 * ray.1),
            (
                c.0 + 3.0 * (ray.0 + across.0),
                c.1 + 3.0 * (ray.1 + across.1),
            ),
            (c.0 + 3.0 * across.0, c.1 + 3.0 * across.1),
        ];
        let sides: Vec<Curve> = q
            .iter()
            .zip(q.iter().cycle().skip(1))
            .map(|(a, b)| {
                Curve::from(
                    create_line_segment(Point3::new(a.0, a.1, -1.0), Point3::new(b.0, b.1, -1.0))
                        .unwrap(),
                )
            })
            .collect();
        let srefs: Vec<_> = sides.iter().map(Some).collect();
        let tool = create_linear_sweep(&mut k, &srefs, Vec3::Z, 11.0, true).unwrap();
        boolean_difference(&mut k, cone, tool).map(|_| ())
    }

    /// The left-out edge in `e`'s chain of causes, if any.
    fn left_out(e: &SolidError) -> Option<&SolidError> {
        std::iter::successors(Some(e), |e| e.cause())
            .find(|c| c.boolean_failure() == Some(&BooleanFailure::IntersectionEdgeLeftOut))
    }

    /// The apex cone cut with the prism's side plane 1e-9 off its apex, on either side and
    /// with the square at 45 or 200 degrees: the Boolean leaves out an edge of the intersection
    /// whose end, continued to its vertex, would lie off its faces past their tolerance, then
    /// refuses where the merge finds the intersection's loop open across the cut. That refusal
    /// is kept as it was (operation, reason, status, class and words), and the left-out edge,
    /// with the imprint's error, ends its chain of causes.
    #[test]
    fn a_cone_cut_through_its_apex_names_the_edge_it_left_out() {
        const BEFORE: &str = "boolean::merge::p4::manifold_boolean: the intersection loop is \
            left open across the cut: the curves where the two bodies meet do not close within a \
            tolerance the result can carry, so the faces on either side of the gap cannot take \
            one class";
        for deg in [45.0, 200.0] {
            for r in [1e-9, -1e-9] {
                let what = format!("apex, r = {r}, square at {deg} degrees");
                let e = cone_cut(false, r, deg).expect_err(&what);
                assert_eq!(
                    e.operation(),
                    "boolean::merge::p4::manifold_boolean",
                    "{what}"
                );
                assert!(
                    matches!(
                        e.boolean_failure(),
                        Some(BooleanFailure::LoopLeftOpenAcrossCut { .. })
                    ),
                    "{what}: {e:?}"
                );
                assert_eq!(e.sm_status(), Some(SM_ERR), "{what}: {e}");
                assert!(!e.is_defect() && !e.is_refusal(), "{what}: {e}");
                let text = e.to_string();
                assert!(
                    text.starts_with(&format!(
                        "{BEFORE}; caused by boolean::merge::p4::manifold_boolean: an edge of \
                         the intersection could not be placed on the faces it lies in, so it \
                         was left out of the cut; caused by \
                         topology::proto_topology::p2::imprint_ends: an intersection edge \
                         continued "
                    )),
                    "{what}: {text}"
                );
                let left = left_out(&e).unwrap_or_else(|| panic!("{what}: {e}"));
                let dropped = left.cause().unwrap_or_else(|| panic!("{what}: {e}"));
                assert!(
                    matches!(
                        dropped.failure().map(|f| &f.reason),
                        Some(Reason::EdgeOffItsFaces { .. })
                    ),
                    "{what}: {dropped:?}"
                );
                assert_eq!(e.root_cause(), dropped, "{what}");
            }
        }
    }

    /// The cuts beside them that build still build: through the apex itself, and the frustum
    /// cut at its top rim.
    #[test]
    fn the_cone_cuts_that_build_still_build() {
        for deg in [45.0, 200.0] {
            cone_cut(false, 0.0, deg).unwrap();
            cone_cut(true, 4.0, deg).unwrap();
        }
    }
}

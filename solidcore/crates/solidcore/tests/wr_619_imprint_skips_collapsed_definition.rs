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
    use solidcore::error::boolean::BooleanFailure;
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
    /// bow-tie sliver thinner than the tolerance between them: two solids, not manifold, returned
    /// as success. A coincident pair leaves at most one face, so the result is refused, naming
    /// the cause; building it right needs the merge to treat the pair as the intersection
    /// declared it.
    #[test]
    fn a_cut_whose_coincident_pair_the_merge_keeps_twice_is_refused() {
        let got = cut_with(None, 5.48e-6, TOOL_X1, true);
        let e = match got {
            Ok(r) => panic!("the cut returned a body (solids, manifold, failures, volume) {r:?}"),
            Err(e) => e,
        };
        assert!(
            matches!(
                e.boolean_failure(),
                Some(BooleanFailure::CoincidentPairKeptTwice { .. })
            ),
            "{e:?}"
        );
        assert!(
            e.to_string()
                .ends_with(BooleanFailure::COINCIDENT_PAIR_KEPT_TWICE),
            "{e}"
        );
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

    /// The tool run through the part at the default tolerance with C 5.48e-6 above P keeps the
    /// pair twice the same way (it returned two solids, not manifold): refused alike.
    #[test]
    fn the_tool_through_the_part_keeping_the_pair_twice_is_refused() {
        let e = match cut_with(None, 5.48e-6, 20.0, true) {
            Ok(r) => panic!("the cut returned a body (solids, manifold, failures, volume) {r:?}"),
            Err(e) => e,
        };
        assert!(
            matches!(
                e.boolean_failure(),
                Some(BooleanFailure::CoincidentPairKeptTwice { .. })
            ),
            "{e:?}"
        );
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

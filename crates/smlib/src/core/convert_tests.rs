//! solidcore's primitives through the flat arrays: each exports to a valid record of the right
//! volume, and the record comes back to an equal body. A body with a sealed void crosses with each region's enclosing shell first,
//! whatever order its arrays list the shells in (the capi's `PutEnclosingShellsFirst`).

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcore_record::brep as b;

use super::boolean::boolean;
use super::{Body, counts, from_arrays, make_box, make_cone, make_cylinder, make_sphere, make_torus, to_arrays, volume};
use crate::BooleanOp;
use crate::export::native;
use crate::import::{self, Arrays};

/// A primitive: solidcore's body and its analytic volume.
struct Case {
    body: Body,
    volume: f64,
}

fn case(name: &str) -> Case {
    let (body, volume) = match name {
        "box" => (make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]), 6000.0),
        "cylinder" => (make_cylinder([1.0, 2.0, -3.0], 5.0, 12.0), PI * 25.0 * 12.0),
        "sphere" => (make_sphere([1.0, 2.0, 3.0], 7.0), 4.0 / 3.0 * PI * 343.0),
        "cone" => (make_cone([0.0, 1.0, 2.0], 6.0, 0.0, 9.0), PI * 36.0 * 9.0 / 3.0),
        "frustum" => (make_cone([0.0, 1.0, 2.0], 6.0, 2.0, 9.0), PI * 9.0 / 3.0 * (36.0 + 12.0 + 4.0)),
        "torus" => (make_torus([1.0, -1.0, 0.5], 10.0, 3.0), 2.0 * PI * PI * 10.0 * 9.0),
        _ => panic!("{name}"),
    };
    Case { body: body.unwrap(), volume }
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

/// The record of solidcore's arrays, validated and its geometry checked.
fn record(a: &Arrays) -> b::Brep {
    let (rec, _) = native(a).unwrap();
    solidcore_ops::record_check::validate(&rec).unwrap();
    solidcore_ops::record_check::agreement(&rec).unwrap();
    rec
}

/// Every number in `a` within `tol` (relative past 1) of `b`'s, everything else equal.
fn close(a: &serde_json::Value, b: &serde_json::Value, tol: f64, at: &str) {
    use serde_json::Value as V;
    match (a, b) {
        (V::Number(x), V::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            assert!((x - y).abs() <= tol * x.abs().max(1.0), "{at}: {x} vs {y}");
        }
        (V::Array(x), V::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{at}: length");
            for (i, (x, y)) in x.iter().zip(y).enumerate() {
                close(x, y, tol, &format!("{at}[{i}]"));
            }
        }
        (V::Object(x), V::Object(y)) => {
            assert_eq!(x.keys().collect::<Vec<_>>(), y.keys().collect::<Vec<_>>(), "{at}: keys");
            for (k, x) in x {
                close(x, &y[k], tol, &format!("{at}.{k}"));
            }
        }
        _ => assert_eq!(a, b, "{at}"),
    }
}

/// to_arrays gives a record that validates and whose geometry checks.
fn exports(name: &str) {
    record(&to_arrays(&case(name).body).unwrap());
}

/// solidcore's body measures its analytic volume.
fn measures(name: &str) {
    let c = case(name);
    let v = volume(&c.body, 1e-8).unwrap();
    assert!(rel(v, c.volume) < 1e-9, "{name}: solidcore volume {v} vs {}", c.volume);
}

/// record -> arrays -> from_arrays -> to_arrays -> record is the record, the volume exact.
fn round_trips(name: &str) {
    let c = case(name);
    let rec = record(&to_arrays(&c.body).unwrap());
    let back = from_arrays(&import::arrays(&rec, true).unwrap()).unwrap();
    let again = record(&to_arrays(&back).unwrap());
    close(&serde_json::to_value(&rec).unwrap(), &serde_json::to_value(&again).unwrap(), 1e-12, name);
    let v = volume(&back, 1e-8).unwrap();
    assert!(rel(v, c.volume) < 1e-9, "{name}: {v} vs {}", c.volume);
}

macro_rules! primitive {
    ($m:ident, $name:literal $(, volume: $vol:meta)? $(, round_trip: $rt:meta)?) => {
        mod $m {
            #[test]
            fn exports_a_valid_record() {
                super::exports($name);
            }
            #[test]
            $(#[$vol])?
            fn measures_its_volume() {
                super::measures($name);
            }
            #[test]
            $(#[$rt])?
            fn round_trips_through_the_record() {
                super::round_trips($name);
            }
        }
    };
}

primitive!(box_, "box");
primitive!(cylinder, "cylinder");
primitive!(sphere, "sphere");
primitive!(cone, "cone");
primitive!(frustum, "frustum");
primitive!(torus, "torus");

#[test]
fn hostile_arrays_are_refused() {
    let c = case("box");
    let good = to_arrays(&c.body).unwrap();
    assert!(from_arrays(&Arrays::default()).is_err());
    for id in good.ints.keys().copied().collect::<Vec<_>>() {
        let mut a = good.clone();
        if let Some(v) = a.ints.get_mut(&id) {
            v.push(7);
        }
        let _ = from_arrays(&a);
        let mut a = good.clone();
        if let Some(v) = a.ints.get_mut(&id).and_then(|v| v.first_mut()) {
            *v = i64::MAX;
        }
        let _ = from_arrays(&a);
    }
    for id in good.reals.keys().copied().collect::<Vec<_>>() {
        let mut a = good.clone();
        if let Some(v) = a.reals.get_mut(&id).and_then(|v| v.first_mut()) {
            *v = f64::NAN;
            assert!(from_arrays(&a).is_err(), "NaN in {id}");
        }
    }
}

/// `GetOrCreateGwNurbPointer` on a parabola: the one with its NURB gives it; one built over an
/// interval too small for two end tangents to cross has none and makes none, an error naming
/// `MakeNurb`.
#[test]
fn a_parabola_gives_its_nurb_or_says_it_cannot() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::parabola::Parabola;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::geom::vector3d::{Point3, Vec3};
    let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
    let part = |lo: f64, hi: f64| -> crate::Result<bool> {
        let c = Curve::from(Parabola::new(Point3::new(0.0, 0.0, 0.0), x, y, Extent1d::from_min_max(lo, hi), 1.0, 3));
        let k = solidcore::kernel::Kernel::default();
        Ok(super::convert::bspline_curve_part(&k, &c)?.is_some_and(|b| b.gw_nurb().is_some()))
    };
    assert_eq!(part(-1.0, 1.0), Ok(true));
    let none = part(0.5, 0.5);
    assert!(matches!(&none, Err(e) if e.to_string().contains("MakeNurb")), "{none:?}");
}

/// Each edge's and vertex's tolerance crosses the kernels as it is. One box edge given eight times
/// the box's tolerance, in arrays whose TOLERANCE is the largest (as SMLib's export wrote them),
/// keeps it round after round, and the B-rep and every other edge and vertex keep the box's. Every
/// crossing used to give every entity the largest, so a chain of blends on a mixed route grew the
/// whole body's tolerance fourfold per blend (fillets/2341).
#[test]
fn tolerances_cross_the_arrays_per_entity() {
    use crate::flat::{EDGE_TOLERANCE, TOLERANCE, VERTEX_TOLERANCE};
    let mut a = to_arrays(&case("box").body).unwrap();
    let base = a.reals[&TOLERANCE][0];
    assert!(a.reals[&EDGE_TOLERANCE].iter().chain(&a.reals[&VERTEX_TOLERANCE]).all(|&t| t == base), "{a:?}");
    a.reals.get_mut(&EDGE_TOLERANCE).unwrap()[0] = 8.0 * base;
    a.reals.get_mut(&TOLERANCE).unwrap()[0] = 8.0 * base;
    for round in 0..3 {
        let body = from_arrays(&a).unwrap();
        assert_eq!(body.kernel().tolerance(), base / 2.0, "round {round}");
        a = to_arrays(&body).unwrap();
        assert_eq!(a.reals[&TOLERANCE], [base], "round {round}");
        let edges = &a.reals[&EDGE_TOLERANCE];
        assert_eq!(edges[0], 8.0 * base, "round {round}");
        assert!(edges[1..].iter().chain(&a.reals[&VERTEX_TOLERANCE]).all(|&t| t == base), "round {round}: {a:?}");
    }
}

/// A 20 mm box minus a centred 10 mm box: a sealed void, so its solid region has two shells.
fn sealed_void() -> Body {
    boolean(&make_box([-10.0; 3], [20.0; 3]).unwrap(), &make_box([-5.0; 3], [10.0; 3]).unwrap(), BooleanOp::Subtract).unwrap().unwrap()
}

/// 20³ − 10³.
const SEALED_VOID_VOLUME: f64 = 8000.0 - 1000.0;

/// Each bounded region's shells, as each shell's reach: the largest |coordinate| of its vertices
/// (10 for the 20 mm box, 5 for the 10 mm one).
fn reaches(rec: &b::Brep) -> Vec<Vec<f64>> {
    let reach = |s: u32| {
        let Some(b::Shell::Faces { faces, .. }) = rec.shells.get(s as usize) else { panic!("shell {s}") };
        let mut r = 0.0f64;
        for f in faces {
            for l in &rec.faces[f.face as usize].loops {
                let b::Loop::Edges { edges } = l else { continue };
                for e in edges {
                    for &v in &rec.edges[e.edge as usize].vertices {
                        r = rec.vertices[v as usize].point.iter().fold(r, |r, c| r.max(c.abs()));
                    }
                }
            }
        }
        r
    };
    rec.regions.iter().skip(1).map(|r| r.shells.iter().map(|&s| reach(s)).collect()).collect()
}

/// The sealed void's record: the solid region lists the outer box first, then the void's box;
/// the void region its box alone.
fn outer_first(a: &Arrays, at: &str) {
    let mut got = reaches(&record(a));
    got.sort_by_key(|x| std::cmp::Reverse(x.len()));
    assert_eq!(got, [vec![10.0, 5.0], vec![5.0]], "{at}");
}

/// The arrays with every region's shells listed in reverse: each shell's block (its counts and
/// its face uses) moved, nothing else touched.
fn shells_reversed(a: &Arrays) -> Arrays {
    use crate::flat::{FACEUSE_FACE, FACEUSE_ORIENTATION, REGION_SHELL_COUNT, SHELL_FACEUSE_COUNT, SHELL_POINT_TYPE, SHELL_WIRE_EDGE_COUNT};
    let mut p = a.clone();
    let blocks = [SHELL_FACEUSE_COUNT, SHELL_WIRE_EDGE_COUNT, SHELL_POINT_TYPE, FACEUSE_FACE, FACEUSE_ORIENTATION];
    for id in blocks {
        p.ints.get_mut(&id).unwrap().clear();
    }
    let (mut shell, mut fu) = (0usize, 0usize);
    for &n in &a.ints[&REGION_SHELL_COUNT] {
        let mut region = Vec::new();
        for _ in 0..n {
            let uses = usize::try_from(a.ints[&SHELL_FACEUSE_COUNT][shell]).unwrap();
            region.push((shell, fu..fu + uses));
            shell += 1;
            fu += uses;
        }
        for (s, uses) in region.into_iter().rev() {
            for id in [SHELL_FACEUSE_COUNT, SHELL_WIRE_EDGE_COUNT, SHELL_POINT_TYPE] {
                let v = a.ints[&id][s];
                p.ints.get_mut(&id).unwrap().push(v);
            }
            for id in [FACEUSE_FACE, FACEUSE_ORIENTATION] {
                p.ints.get_mut(&id).unwrap().extend_from_slice(&a.ints[&id][uses.clone()]);
            }
        }
    }
    assert_ne!(p.ints, a.ints, "nothing to reverse");
    p
}

/// solidcore's sealed void exports with its outer shell first, comes back through the arrays
/// with it first, and keeps its volume.
#[test]
fn a_sealed_void_crosses_the_arrays_outer_shell_first() {
    let body = sealed_void();
    let v = volume(&body, 1e-9).unwrap();
    assert!(rel(v, SEALED_VOID_VOLUME) < 1e-9, "{v}");
    let a = to_arrays(&body).unwrap();
    outer_first(&a, "export");
    let back = from_arrays(&import::arrays(&record(&a), true).unwrap()).unwrap();
    outer_first(&to_arrays(&back).unwrap(), "round trip");
    let v = volume(&back, 1e-9).unwrap();
    assert!(rel(v, SEALED_VOID_VOLUME) < 1e-9, "round trip: {v}");
}

#[test]
fn an_import_with_a_sealed_void_reuses_its_proven_shell_order() {
    let unordered = shells_reversed(&to_arrays(&sealed_void()).unwrap());
    let imported = crate::Brep::from_arrays(&unordered).unwrap();
    let (record, _, prepared, _) = imported.to_native_prepared().unwrap();
    let prepared = prepared.expect("the exact containment test established the outer shell");
    let rebuilt = crate::Brep::from_record(&record, true).unwrap();
    assert_eq!(prepared.to_native_ordered().unwrap().0, rebuilt.to_native_ordered().unwrap().0);
    assert!(rel(prepared.volume(1e-9).unwrap(), SEALED_VOID_VOLUME) < 1e-9);
}

/// The containment tests made so far, each a ray cast through every face of the body.
fn tests() -> usize {
    super::convert::CONTAINMENT_TESTS.with(std::cell::Cell::get)
}

/// A body SMLib wrote lists its enclosing shell first, and that shell's box holds the others':
/// it comes back without a containment test, in the same order, and not proven. In any other
/// order, or from another modeller, its order is tested and proven, and comes out the same.
#[test]
fn a_body_smlib_wrote_outer_shell_first_is_read_without_a_containment_test() {
    let written = to_arrays(&sealed_void()).unwrap();
    let reversed = shells_reversed(&written);
    let mut foreign = written.clone();
    foreign.ints.insert(crate::flat::SOURCE, vec![0]);
    for (arrays, expected, at) in [(&written, 0, "written"), (&reversed, 1, "inner first"), (&foreign, 1, "foreign")] {
        let before = tests();
        let body = crate::Brep::from_arrays(arrays).unwrap();
        assert_eq!(tests() - before, expected, "{at}");
        assert_eq!(body.enclosing_shell_order_proven(), expected > 0, "{at}");
        outer_first(&to_arrays(body.core()).unwrap(), at);
    }
}

/// A 20 mm cube with a ball of radius 9.9 inside, turned by 35 and 45 degrees so the ball's
/// control-net bounding box sticks out past the cube: written outer-first, the ball's tight box
/// still leaves every cube corner outside so no containment test is cast; listed inner-first (or
/// from another modeller), the ball's pole vertices lie inside the cube's box so 2 containment
/// tests put the cube first and validate the record.
#[test]
fn a_turned_ball_cavity_leaves_the_cube_first_and_saves_rays_when_already_first() {
    let (s35, c35) = 35.0_f64.to_radians().det_sin_cos();
    let (s45, c45) = 45.0_f64.to_radians().det_sin_cos();
    let rx = [[1.0, 0.0, 0.0, 0.0], [0.0, c35, s35, 0.0], [0.0, -s35, c35, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let ry = [[c45, 0.0, -s45, 0.0], [0.0, 1.0, 0.0, 0.0], [s45, 0.0, c45, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let rot: [[f64; 4]; 4] = std::array::from_fn(|i| std::array::from_fn(|j| (0..4).map(|k| rx[i][k] * ry[k][j]).sum()));

    let cube = crate::Brep::make_box([-10.0; 3], [20.0; 3]).unwrap();
    let ball = crate::Brep::make_sphere([0.0; 3], 9.9).unwrap().transformed(&rot).unwrap();
    let cavity = cube.boolean(&ball, BooleanOp::Subtract).unwrap().unwrap();
    let want = 8000.0 - 4.0 / 3.0 * PI * (9.9 * 9.9 * 9.9);

    let written = to_arrays(cavity.core()).unwrap();
    let reversed = shells_reversed(&written);
    let mut foreign = written.clone();
    foreign.ints.insert(crate::flat::SOURCE, vec![0]);

    for (arrays, expected, at) in [(&written, 0, "written"), (&reversed, 2, "inner first"), (&foreign, 2, "foreign")] {
        let before = tests();
        let body = crate::Brep::from_arrays(arrays).unwrap();
        assert_eq!(tests() - before, expected, "{at}");
        assert_eq!(body.enclosing_shell_order_proven(), expected > 0, "{at}");
        let out = to_arrays(body.core()).unwrap();
        let mut got = reaches(&record(&out));
        got.sort_by_key(|x| std::cmp::Reverse(x.len()));
        assert_eq!(got.len(), 2, "{at}: {got:?}");
        assert_eq!(got[0].len(), 2, "{at}: {got:?}");
        assert_eq!(got[0][0], 10.0, "{at}: cube shell must be first");
        assert!(got[0][1] < 9.9, "{at}: ball pole reach {}", got[0][1]);
        assert_eq!(got[1], vec![got[0][1]], "{at}: void shell reach");
        assert!(rel(body.volume(1e-9).unwrap(), want) < 1e-9, "{at}");
    }
}

/// A record whose region lists its enclosing shell first, imported keeping that order: the same
/// body as one whose order SMLib proved, and said to be proven, so its export prepares the form
/// a saved design rebuilds, without a single containment test (each a ray cast through the
/// shells, the cost of a STEP part with many voids).
#[test]
fn a_record_with_its_enclosing_shell_first_keeps_its_order_proven() {
    let (record, _, _, _) = crate::Brep::from_arrays(&to_arrays(&sealed_void()).unwrap()).unwrap().to_native_prepared().unwrap();
    let before = tests();
    let proved = crate::Brep::from_record(&record, false).unwrap();
    assert!(tests() > before, "SMLib proves the order of another modeller's record it is not told");
    let before = tests();
    let kept = crate::Brep::from_record_enclosing_first(&record, true).unwrap();
    assert_eq!(tests(), before, "no containment test for an order given as proven");
    assert!(proved.enclosing_shell_order_proven());
    assert!(kept.enclosing_shell_order_proven());
    assert_eq!(kept.to_native_ordered().unwrap().0, proved.to_native_ordered().unwrap().0);
    assert!(rel(kept.volume(1e-9).unwrap(), SEALED_VOID_VOLUME) < 1e-9);
    assert!(kept.to_native_prepared().unwrap().2.is_some());
}

/// Arrays listing the solid region's void shell before the box around it import with the box
/// first (SMLib takes a region's first shell as its enclosing one), the volume unchanged.
#[test]
fn shells_listed_inner_first_import_outer_first() {
    let a = shells_reversed(&to_arrays(&sealed_void()).unwrap());
    let back = from_arrays(&a).unwrap();
    outer_first(&to_arrays(&back).unwrap(), "inner first");
    let v = volume(&back, 1e-9).unwrap();
    assert!(rel(v, SEALED_VOID_VOLUME) < 1e-9, "inner first: {v}");
}

/// A half torus of minor radius 0.1 at coordinates of about 200 (a fillet round a hole): its weights,
/// found from the points, differ from the rebuilt ones by rounding of the coordinates' size, not of 1.
#[test]
fn nurbs_weights_far_from_the_origin_compare_within_their_rounding() {
    use solidcore::Vec3 as P;
    let cv = [
        197.06,
        33.35,
        62.217999999999996,
        197.06,
        33.25,
        62.218,
        197.06,
        33.25,
        62.117999999999995,
        191.16000000000003,
        33.35,
        62.218,
        191.16000000000005,
        33.25,
        62.217999999999996,
        191.26,
        33.25,
        62.118,
        191.16000000000003,
        33.35,
        56.318,
        191.16000000000003,
        33.25,
        56.318000000000005,
        191.26000000000002,
        33.25,
        56.318,
        191.16000000000003,
        33.35,
        50.418,
        191.16000000000003,
        33.25,
        50.418,
        191.26,
        33.25,
        50.518,
        197.06,
        33.35,
        50.418,
        197.06,
        33.25,
        50.418,
        197.06,
        33.25,
        50.518,
    ];
    let pts: Vec<_> = cv.chunks(3).map(|c| P::new(c[0], c[1], c[2])).collect();
    let mut w = [
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        0.5000000000000001,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        0.5000000000000001,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
        std::f64::consts::FRAC_1_SQRT_2,
        1.0,
    ];
    let (uk, vk) = ([2.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0], [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    let make = |w: &[f64]| super::convert::bspline_surface_from_arrays(&pts, w, &uk, &vk, 2, 2).unwrap();
    let s = make(&w);

    // weights 4e-12 apart at coordinates of 200 are the same NURBS; 1e-9 apart are not
    w[1] += 4e-12;
    assert!(super::convert::same_nurbs(s.gw_nurb().unwrap(), make(&w).gw_nurb().unwrap(), 0.01));
    w[1] += 1e-9;
    assert!(!super::convert::same_nurbs(s.gw_nurb().unwrap(), make(&w).gw_nurb().unwrap(), 0.01));
}

/// A Ø1 × 1000 cylinder 1600 below the origin drafted 0.02° in about its base: its top circle (r
/// 0.15 at z = -600) is written as a circle whose NURBS lies about 3e-10 off it, rounding of the
/// coordinates' size that the export's own check allows. The import reads it back with the same
/// allowance instead of refusing "a conic NURBS off its conic", and the frustum keeps its volume.
#[test]
fn a_drafted_circle_far_from_the_origin_comes_back_as_written() {
    let (big, h, angle) = (0.5, 1000.0, 0.02f64.to_radians());
    let small = big - h * angle.det_tan();
    let cyl = make_cylinder([0.0, 0.0, -1600.0], big, h).unwrap();
    let drafted = super::offset::draft(&cyl, &[[big, 0.0, -1100.0]], 1e-5, [0.0, 0.0, -1600.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], angle).unwrap();
    let back = from_arrays(&to_arrays(&drafted).unwrap()).unwrap();
    let want = PI * h * (big * big + big * small + small * small) / 3.0;
    let v = volume(&back, 1e-9).unwrap();
    assert!(rel(v, want) < 1e-7, "{v} vs {want}");
}

/// A Ø3800 × Ø800 torus with a Ø96 hole cut 200 deep into its outer equator, the hole's rim
/// 0.005 across the torus's 0° seam (#19254). The rim meets the equator (radius 1900) at
/// -3.8e-5°, so the equator's piece up to the seam is an arc 1.27e-3 long, under 1e-6 of its
/// radius. The body comes back from its arrays with the same faces, edges, vertices and volume,
/// and so does the join of an 80 × 80 × 160 block wholly inside the tube, which leaves it as it is.
/// The equator's other piece, 96 long, is still written as a circle of radius 1900.
#[test]
fn a_hole_cut_a_hair_across_a_torus_seam_comes_back() {
    use crate::flat::{CURVE_CIRCLE, EDGE_CIRCLE_RADIUS, EDGE_CURVE_TYPE};
    let torus = make_torus([0.0; 3], 1500.0, 400.0).unwrap();
    let hole = make_cylinder([1899.3937162045017, 47.9949043425656, -200.0], 48.0, 200.0).unwrap();
    let cut = boolean(&torus, &hole, BooleanOp::Subtract).unwrap().unwrap();
    let want = volume(&cut, 1e-9).unwrap();
    let arrays = to_arrays(&cut).unwrap();
    let circles = arrays.ints[&EDGE_CURVE_TYPE].iter().filter(|&&t| t == i64::from(CURVE_CIRCLE)).count();
    let radii = &arrays.reals[&EDGE_CIRCLE_RADIUS];
    assert_eq!(radii.len(), circles);
    assert!(radii.iter().any(|r| (r - 1900.0).abs() <= 1e-9 * 1900.0), "no circle of radius 1900 among {radii:?}");
    let back = from_arrays(&arrays).unwrap();
    assert_eq!(counts(&back).unwrap(), counts(&cut).unwrap());
    let v = volume(&back, 1e-9).unwrap();
    assert!(rel(v, want) < 1e-9, "round trip: {v} vs {want}");

    let block = make_box([1460.0, 80.0, -160.0], [80.0, 80.0, 160.0]).unwrap();
    let joined = boolean(&back, &block, BooleanOp::Union).unwrap().unwrap();
    let again = from_arrays(&to_arrays(&joined).unwrap()).unwrap();
    assert_eq!(counts(&again).unwrap(), counts(&cut).unwrap());
    let v = volume(&again, 1e-9).unwrap();
    assert!(rel(v, want) < 1e-9, "joined: {v} vs {want}");
}

/// The tool that ends a tooth space in a cutter's curve: a section in the plane z = 40 whose floor
/// is `arc_deg` degrees of the circle of radius 13.725 about the z axis, with two walls up to 16
/// from that axis and a top, turned a quarter turn about a line in its plane `cutter_radius` above
/// the floor. The floor sweeps a torus of which the tube shows only those degrees.
fn run_out_tool(arc_deg: f64, cutter_radius: f64) -> Body {
    use std::f64::consts::FRAC_PI_2;

    use crate::sweeps::Curve;
    let (root, out_to, z) = (13.725_f64, 16.0_f64, 40.0);
    let half = (0.5 * arc_deg).to_radians();
    let at = |a: f64| [root * a.det_cos(), root * a.det_sin(), z];
    let (after, before) = (at(FRAC_PI_2 + half), at(FRAC_PI_2 - half));
    let (high_before, high_after) = ([before[0], out_to, z], [after[0], out_to, z]);
    let line = |start, end| Curve::Line { start, end };
    let profile = [
        // from the corner after the space to the one before it: clockwise seen from +z
        Curve::Arc {
            center: [0.0, 0.0, z],
            axis: [0.0, 0.0, -1.0],
            reference: [(FRAC_PI_2 + half).det_cos(), (FRAC_PI_2 + half).det_sin(), 0.0],
            radius: root,
            start: 0.0,
            end: 2.0 * half,
        },
        line(before, high_before),
        line(high_before, high_after),
        line(high_after, after),
    ];
    super::sweep::revolve(&profile, [0.0, root + cutter_radius, z], [1.0, 0.0, 0.0], FRAC_PI_2, true).unwrap()
}

/// What [`a_torus_showing_a_short_arc_of_its_tube_comes_back_a_valid_body`] says of the floor that
/// comes back, beside the body passing its own check.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Floor {
    /// Nothing more: the arc is near where one reading gives way to another.
    Any,
    /// The torus of the arrays' own frame and radii, to rounding.
    ItsOwnTorus,
    /// No torus but its own: its exact NURBS form (the arrays that come back name no torus), or the
    /// torus of the arrays' own frame and radii where the kernel can lay that one on the form.
    ItsFormOrItsOwnTorus,
}

/// A torus of which the tube shows a short arc comes back from its arrays as a body that passes its
/// own check, alone and cut out of a shaft, however short the arc. SMLib's test works a torus back
/// out of the NURBS form, which a short arc does not fix: a 1.2 degree arc came back 1e-10 to 1e-9
/// off its form and the check refused it in some places ("Bad Analytic and NURB Evaluate"), and one
/// under about 0.3 degrees was refused outright ("a NURBS form that is not its analytic surface").
/// Where the form is off the torus found (1.2 degrees), the face is the torus of the arrays' own
/// frame and radii, to rounding. Where none is found (0.05 degrees), the face is no torus but its
/// own: it is its exact form, or the arrays' torus where the kernel can lay that one on so short a
/// form.
#[test]
fn a_torus_showing_a_short_arc_of_its_tube_comes_back_a_valid_body() {
    use crate::check::CheckLevel;
    use crate::flat::{FACE_TORUS_AXIS, FACE_TORUS_MAJOR_RADIUS, FACE_TORUS_MINOR_RADIUS, FACE_TORUS_ORIGIN, FACE_TORUS_REF_DIRECTION};
    let cases = [
        (5.0, 25.0, Floor::Any),
        (2.0, 25.0, Floor::Any),
        (1.2, 25.0, Floor::ItsOwnTorus),
        (1.2, 40.0, Floor::ItsOwnTorus),
        (0.6, 25.0, Floor::Any),
        (0.3, 25.0, Floor::Any),
        (0.1, 25.0, Floor::Any),
        (0.05, 40.0, Floor::ItsFormOrItsOwnTorus),
    ];
    for (arc_deg, cutter_radius, floor) in cases {
        let at = format!("a {arc_deg} degree arc, cutter radius {cutter_radius}");
        let tool = run_out_tool(arc_deg, cutter_radius);
        let arrays = to_arrays(&tool).unwrap();
        let made = &arrays.reals[&FACE_TORUS_MAJOR_RADIUS];
        assert_eq!(made.len(), 1, "{at}: the floor is one torus");
        assert!(rel(made[0], 13.725 + cutter_radius) < 1e-12, "{at}: major radius {}", made[0]);
        let back = from_arrays(&arrays).unwrap();
        let again = to_arrays(&back).unwrap();
        // how many tori the arrays that come back name: the floor, or none where it is its form
        let named = again.reals.get(&FACE_TORUS_MAJOR_RADIUS).map_or(0, Vec::len);
        if floor == Floor::ItsOwnTorus || (floor == Floor::ItsFormOrItsOwnTorus && named > 0) {
            for id in [FACE_TORUS_ORIGIN, FACE_TORUS_AXIS, FACE_TORUS_REF_DIRECTION, FACE_TORUS_MAJOR_RADIUS, FACE_TORUS_MINOR_RADIUS] {
                let (was, is) = (&arrays.reals[&id], &again.reals[&id]);
                assert_eq!(was.len(), is.len(), "{at}: array {id}");
                for (a, b) in was.iter().zip(is) {
                    assert!((a - b).abs() <= 8.0 * f64::EPSILON * (1.0 + a.abs()), "{at}: array {id}: {a} came back {b}");
                }
            }
        }
        assert!(super::check(&back, CheckLevel::All).unwrap().is_valid(), "{at}: the tool");
        let shaft = make_cylinder([0.0; 3], 15.75, 60.0).unwrap();
        let cut = boolean(&shaft, &back, BooleanOp::Subtract).unwrap().unwrap();
        let cut = from_arrays(&to_arrays(&cut).unwrap()).unwrap();
        assert!(super::check(&cut, CheckLevel::All).unwrap().is_valid(), "{at}: the shaft cut with it");
    }
}

/// Arrays that name a torus a thousandth off its NURBS form do not put that torus on the form: the
/// body comes back with the torus its form is (major radius 10), as before.
#[test]
fn a_torus_named_off_its_form_is_not_put_on_the_form() {
    use crate::flat::FACE_TORUS_MAJOR_RADIUS;
    let mut arrays = to_arrays(&make_torus([1.0, -1.0, 0.5], 10.0, 3.0).unwrap()).unwrap();
    for r in arrays.reals.get_mut(&FACE_TORUS_MAJOR_RADIUS).unwrap() {
        *r += 1e-3;
    }
    let again = to_arrays(&from_arrays(&arrays).unwrap()).unwrap();
    let radii = &again.reals[&FACE_TORUS_MAJOR_RADIUS];
    assert!(!radii.is_empty() && radii.iter().all(|r| (r - 10.0).abs() < 1e-9), "{radii:?}");
}

/// What the record of `body` writes for each face on an implicit offset surface, which it cannot
/// hold (#21926).
#[derive(Debug)]
struct StandIn {
    /// The face's index.
    face: usize,
    /// The tolerance the record states for the face: the face's tolerance on its import.
    stated: f64,
    /// The farthest the written spline lies from the face's surface at the same parameters, on a
    /// 61 x 61 grid over the face's parameter box (at least its distance from the face there).
    sampled: f64,
    /// The certified bound of the distance from the offset of the kernel's certified net of it
    /// within half the stated tolerance, at every parameter; `None` unless that net is the
    /// spline written, coordinate for coordinate.
    certified: Option<f64>,
}

/// Each offset face of `body` and its spline in `body`'s record, read back as the app reads a
/// record ([`import::arrays`]).
fn offset_stand_ins(body: &Body) -> Vec<StandIn> {
    let rec = record(&to_arrays(body).unwrap());
    let back = from_arrays(&import::arrays(&rec, true).unwrap()).unwrap();
    let stated: Vec<f64> = super::with_body("face tolerances", &back, |_, b| {
        let mut t = Vec::new();
        for &f in b.face_list() {
            t.push(b.face(f)?.tolerance);
        }
        Ok(Some(t))
    })
    .unwrap()
    .unwrap();
    // each offset face's index, its certified net and bound, and its points on the grid
    let offsets = super::with_body("offset faces", body, |k, b| {
        let mut out = Vec::new();
        for (i, &f) in b.face_list().iter().enumerate() {
            let face = b.face(f)?;
            let (Some(s), Some(&t)) = (face.surface.as_ref(), stated.get(i)) else { continue };
            let Some((net, bound, _)) = solidcore_ops::offset::certified_offset_net(k, s, t / 2.0)? else { continue };
            let d = face.uv_domain;
            let mut grid = Vec::new();
            for a in 0..=60 {
                for c in 0..=60 {
                    let at = |lo: f64, hi: f64, n: i32| lo + (hi - lo) * f64::from(n) / 60.0;
                    let uv = solidcore::Point2::new(at(d.u_min(), d.u_max(), a), at(d.v_min(), d.v_max(), c));
                    grid.push((uv, s.evaluate_point(k, uv)?));
                }
            }
            out.push((i, net, bound, grid));
        }
        Ok(Some(out))
    })
    .unwrap()
    .unwrap();
    super::with_body("stand-ins", &back, |k, b| {
        let mut out = Vec::new();
        for (i, net, bound, grid) in &offsets {
            let written = b.face(b.face_list()[*i])?.surface.clone().unwrap();
            let mut sampled: f64 = 0.0;
            for (uv, p) in grid {
                sampled = sampled.max((written.evaluate_point(k, *uv)? - *p).length());
            }
            let nurb = |s| super::convert::bspline_surface_part(k, s).unwrap().and_then(|p| p.gw_nurb().cloned()).unwrap();
            let same = super::convert::same_nurbs(&nurb(&written), &nurb(net), 0.0);
            out.push(StandIn { face: *i, stated: stated[*i], sampled, certified: same.then_some(*bound) });
        }
        Ok(Some(out))
    })
    .unwrap()
    .unwrap()
}

/// The largest edge tolerance `body`'s record writes (EDGE_TOLERANCE is twice the tolerance).
fn largest_edge_tolerance(body: &Body) -> f64 {
    to_arrays(body).unwrap().reals[&crate::flat::EDGE_TOLERANCE].iter().fold(0.0, |m: f64, &t| m.max(t / 2.0))
}

/// #21926: the fin of `examples/regressions/fins_joined_into_their_hub.json` without its trim, a
/// sheet lofted between two straight sections that twist, thickened 1.2 about itself: six faces,
/// one of them on an implicit offset surface (the sheet moved back 0.6), every tolerance 1e-5. A
/// closed shell 0.2 inward (the kernel's, not through the record) keeps that face on it, with its
/// tolerance of 1e-5, and raises edge tolerances to about 3.2e-5. The record's spline for the
/// face was fitted to half the largest tolerance and came 1.56e-5 off the face. It is now the
/// kernel's net of the offset certified within half the face's own tolerance: within the 1e-5 the
/// record states for the face at every parameter, and so at every point sampled. The thickened
/// body, whose spline was within its face's tolerance before (1.8e-6 sampled), is the control.
#[test]
fn an_offset_face_is_written_within_the_tolerance_its_record_states() {
    use crate::sweeps::Curve;
    let line = |start: [f64; 3], end: [f64; 3]| vec![Curve::Line { start, end }];
    let sheet = super::sweep::loft(
        &[
            line([-9.641814145318946, 0.0, -16.68578720333266], [9.641814145300943, 0.0, 6.29554609021679]),
            line([-12.990381056768296, 30.0, -12.5], [12.9903810567683, 30.0, 2.5]),
        ],
        1,
        false,
        Default::default(),
    )
    .unwrap();
    let fin = super::offset::thicken(&sheet, 1.2, true).unwrap();
    // the kernel's shell with no face opened (`SmApiShellBrepFull`, convex edges extended, the
    // results merged)
    let shelled = Body::from_kernel(
        super::run("shell_brep", |k| {
            use solidcore::offset::offset_executive::p2::{OffsetOptions, ShellOptions};
            let offset = OffsetOptions { distance: -0.2, extend_convex_edges: true, merge_results: true };
            let options = ShellOptions { offset, create_offset_solid: true, merge_sheet_side_walls: true };
            solidcore::offset::thin_features::shell_brep(k, &fin.kernel(), options, &[])
        })
        .unwrap(),
    );
    let mut written = Vec::new();
    for (name, body, faces) in [("thickened", &fin, [6, 12, 8]), ("shelled", &shelled, [12, 24, 16])] {
        assert_eq!(counts(body).unwrap(), faces, "{name}");
        let stand_ins = offset_stand_ins(body);
        let [s] = stand_ins.as_slice() else { panic!("{name}: one offset face, not {stand_ins:?}") };
        assert_eq!((s.face, s.stated), (5, 1e-5), "{name}: {s:?}");
        assert!(s.sampled <= s.stated, "{name}: the spline is outside the face's tolerance: {s:?}");
        written.extend(stand_ins.into_iter().map(|s| (name, s)));
    }
    let mut thickened_bound = 0.0_f64;
    for (name, s) in written {
        let bound = s.certified.unwrap_or_else(|| panic!("{name}: the written spline is not the certified net: {s:?}"));
        assert!(bound <= s.stated / 2.0, "{name}: {s:?}");
        if name == "thickened" {
            thickened_bound = bound;
        }
    }
    // the shell raised edge tolerances past twice the face's: half the largest is past the face's.
    // The thickened body's edges keep the face's tolerance, plus at most the net's certified bound
    // where an edge's trim was kept across the swap onto the net (#27699: the trim's
    // image moves by at most that bound)
    let largest = largest_edge_tolerance(&shelled);
    let thickened = largest_edge_tolerance(&fin);
    assert!(largest > 2.0 * 1e-5, "{largest}");
    assert!(thickened >= 1e-5 && thickened <= 1e-5 + thickened_bound, "{thickened} (bound {thickened_bound})");
}

/// `z = 0.01 x² + 0.0003 x³ - 0.015 y²` over 40 x 30 about the origin as four bicubic patches that
/// meet smoothly, stitched, then thickened 2 half each way. The skin behind is four implicit
/// offsets, each of a patch extended past its neighbours. `ApproximateSurface` ends above the
/// tolerance on such a face, so its certified net is written, though its knots are not proved
/// smooth. The record is a valid solid. Its faces lie within 1e-5 of the wall's, and the skin
/// behind has an area below 2000 (1200 in plan, slopes at most 0.76 and 0.45, moved 1 with
/// curvatures below 0.05: 1200 x 1.34 x 1.05²), so its volume is within 0.02 of the wall's.
#[test]
fn a_sheet_of_smooth_patches_thickened_half_each_way_is_written() {
    // a cubic's control values over `[a, b]`: its blossom at (a, a, a) to (b, b, b)
    let control = |[a, b]: [f64; 2], square: f64, cube: f64| {
        [[a, a, a], [a, a, b], [a, b, b], [b, b, b]].map(|[p, q, r]| square * (p * q + p * r + q * r) / 3.0 + cube * p * q * r)
    };
    let thirds = |[a, b]: [f64; 2]| [a, a + (b - a) / 3.0, b - (b - a) / 3.0, b];
    let mut patches = Vec::new();
    for x in [[-20.0, 0.0], [0.0, 20.0]] {
        for y in [[-15.0, 0.0], [0.0, 15.0]] {
            let (f, g) = (control(x, 0.01, 3e-4), control(y, -0.015, 0.0));
            let points: Vec<Vec<[f64; 3]>> =
                thirds(x).iter().zip(f).map(|(&px, fx)| thirds(y).iter().zip(g).map(|(&py, gy)| [px, py, fx + gy]).collect()).collect();
            let (patch, _) = super::sheet_from_net([3, 3], None, &points, None).unwrap().unwrap();
            patches.push(patch);
        }
    }
    let sheet = solidcore_ops::stitch::sew(&patches.iter().collect::<Vec<_>>(), 1e-4).unwrap().body;
    assert_eq!(counts(&sheet).unwrap(), [4, 12, 9]);
    let wall = super::offset::thicken(&sheet, 2.0, true).unwrap();
    assert_eq!(counts(&wall).unwrap(), [16, 32, 18]);
    let back = from_arrays(&import::arrays(&record(&to_arrays(&wall).unwrap()), true).unwrap()).unwrap();
    assert_eq!(counts(&back).unwrap(), [16, 32, 18]);
    let report = super::check(&back, crate::CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let (written, built) = (volume(&back, 1e-8).unwrap(), volume(&wall, 1e-8).unwrap());
    assert!((written - built).abs() < 0.02, "{written} against {built}");
}

/// A rotated cuboid keeps its geometry when each plane origin moves within its plane.
/// Once imported, its record must be a fixed point, including the UV trims and domains.
#[test]
fn a_planar_body_record_stabilizes_after_one_import() {
    use crate::Brep;
    let (s, c) = 0.37_f64.det_sin_cos();
    let matrix = [[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
    let body = Brep::make_box([1., -2., 3.], [10., 20., 30.]).unwrap().transformed(&matrix).unwrap();
    let mut rec = body.to_native().unwrap();
    for f in &mut rec.faces {
        let b::Surface::Plane { origin, u_axis, v_axis } = &mut f.surface else { panic!("expected a plane") };
        // O' = O + 2U - 3V, (u',v') = (u-2,v+3): exactly the same affine surface.
        for i in 0..3 {
            origin[i] += 2.0 * u_axis[i] - 3.0 * v_axis[i];
        }
        f.domain[0] = f.domain[0].map(|t| t - 2.0);
        f.domain[1] = f.domain[1].map(|t| t + 3.0);
        for l in &mut f.loops {
            let b::Loop::Edges { edges } = l else { panic!("expected edges") };
            for e in edges {
                match &mut *e.pcurve {
                    b::Curve2::Spline { points, .. } => {
                        for p in points {
                            p[0] -= 2.0;
                            p[1] += 3.0;
                        }
                    }
                    b::Curve2::RationalSpline { homogeneous, .. } => {
                        for p in homogeneous {
                            p[0] -= 2.0 * p[2];
                            p[1] += 3.0 * p[2];
                        }
                    }
                }
            }
        }
    }
    let first = Brep::from_record(&rec, true).unwrap().to_native().unwrap();
    let first_bytes = serde_json::to_vec(&first).unwrap();
    rec = first;
    for round in 1..=8 {
        let back = Brep::from_record(&rec, true).unwrap();
        let next = back.to_native().unwrap();
        assert!(serde_json::to_vec(&next).unwrap() == first_bytes, "round {round}: record changed");
        assert_eq!(back.counts().unwrap(), [6, 12, 8]);
        let m = back.mass_properties(1e-8).unwrap();
        assert!(rel(m.volume, 6000.0) < 1e-9);
        assert!(rel(m.area, 2200.0) < 1e-9);
        let centroid = [6.0 * c - 8.0 * s, 6.0 * s + 8.0 * c, 18.0];
        let moments = [650000.0 * c * c + 500000.0 * s * s, 650000.0 * s * s + 500000.0 * c * c, 250000.0];
        let products = [0.0, 0.0, -150000.0 * c * s];
        for i in 0..3 {
            assert!((m.centroid[i] - centroid[i]).abs() < 1e-7);
            assert!((m.moments[i] - moments[i]).abs() / 650000.0 < 1e-9);
            assert!((m.products[i] - products[i]).abs() / 650000.0 < 1e-9);
        }
        let (lo, hi) = back.bounds().unwrap();
        let expected_lo = [c - 18.0 * s, s - 2.0 * c, 3.0];
        let expected_hi = [11.0 * c + 2.0 * s, 11.0 * s + 18.0 * c, 33.0];
        for i in 0..3 {
            assert!((lo[i] - expected_lo[i]).abs() < 1e-7);
            assert!((hi[i] - expected_hi[i]).abs() < 1e-7);
        }
        rec = next;
    }
}

/// Each use's trim with interior knots, as its direction and the bits of its knots and points,
/// sorted: what a later boolean must leave as it is.
fn fitted_trims(rec: &b::Brep) -> Vec<(bool, Vec<u64>)> {
    let mut out = Vec::new();
    for f in &rec.faces {
        for l in &f.loops {
            let b::Loop::Edges { edges } = l else { continue };
            for e in edges {
                let (knots, numbers): (&[f64], Vec<f64>) = match &*e.pcurve {
                    b::Curve2::Spline { knots, points } => (knots, points.iter().flatten().copied().collect()),
                    b::Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.iter().flatten().copied().collect()),
                };
                let n = numbers.len() / if matches!(&*e.pcurve, b::Curve2::Spline { .. }) { 2 } else { 3 };
                // order = knots − points; interior knots past the two end runs of `order`
                if knots.len() > 2 * (knots.len() - n) {
                    out.push((e.forward, knots.iter().chain(&numbers).map(|x| x.to_bits()).collect()));
                }
            }
        }
    }
    out.sort();
    out
}

/// A 4 mm block with a Ø8 hole and a square tooth screw-swept five turns through it into the hole's
/// wall (a modelled thread running out at both faces). The hole's wall meets the thread in helical
/// edges, whose UV trims have interior knots, on edge uses that run against their edges too. Each
/// boolean afterwards wrote the body back through the arrays, which reversed those trims about
/// their domain (a + b − t) on the way out and again into the record, and the reader mapped them
/// affinely onto the edge even where they already lay on it: three of the thread's trims moved by
/// an ulp with every later hole, so the check never found those faces unchanged (#11615). Once the
/// body has come back from its record (the first hole), each hole drilled far from the thread
/// leaves every one of its trims as it was, bit for bit.
#[test]
fn a_threads_trims_come_back_unchanged_from_each_later_hole() {
    use crate::Brep;
    use crate::sweeps::{Curve, ScrewSweepOptions};
    let block = Brep::make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 4.0]).unwrap();
    let hole = Brep::make_cylinder([0.0, 0.0, -1.0], 4.0, 6.0).unwrap();
    let corners = [[3.8, 0.0, 0.0], [4.4, 0.0, 0.0], [4.4, 0.0, 0.4], [3.8, 0.0, 0.4]];
    let tooth: Vec<Curve> = (0..4).map(|i| Curve::Line { start: corners[i], end: corners[(i + 1) % 4] }).collect();
    let options = ScrewSweepOptions { law: None, join_spline_walls: true, tolerance: 1e-4 };
    let coil = Brep::screw_sweep_with_options(&tooth, [0.0, 0.0, -0.7], [0.0, 0.0, 1.0], 1.0, 5.0, options).unwrap();
    let drilled = block.boolean(&hole, BooleanOp::Subtract).unwrap().unwrap();
    let threaded = drilled.boolean(&coil, BooleanOp::Subtract).unwrap().unwrap();
    let mut rec = threaded.to_native().unwrap();
    let mut trims = fitted_trims(&rec);
    assert!(trims.iter().any(|(forward, _)| !forward), "no use against its edge with a fitted trim: {}", trims.len());
    for (hole, [x, y]) in [[8.0, 8.0], [-8.0, 8.0], [-8.0, -8.0], [8.0, -8.0]].into_iter().enumerate() {
        let body = Brep::from_record(&rec, true).unwrap();
        let drill = Brep::make_cylinder([x, y, -1.0], 0.5, 6.0).unwrap();
        let next = body.boolean(&drill, BooleanOp::Subtract).unwrap().unwrap().to_native().unwrap();
        assert_eq!(next.faces.len(), rec.faces.len() + 1, "hole {hole}");
        let now = fitted_trims(&next);
        if hole > 0 {
            // Each trim of the body before the hole is still there, every bit of it; the hole adds its own.
            let gone = trims.iter().filter(|t| !now.contains(t)).count();
            assert_eq!(gone, 0, "hole {hole}: {gone} of the {} fitted trims before it changed", trims.len());
        }
        trims = now;
        rec = next;
    }
}

/// #24663: a frustum 3.6 m from the origin (a countersink's cone, as #22596's holes cut it) comes
/// back from the arrays the same once it has been read. The reader works the cone back out of its
/// written NURBS form and keeps it on that form, so the form is written again as it was; made
/// anew, its net walked by a few ulps on every round trip (35 to 50 of its numbers changed each
/// time), and SolidCraft, which reads the body back after every feature, met a new cone each time.
/// The record after the first import is a fixed point, and the frustum keeps its volume,
/// `pi h / 3 (R^2 + R r + r^2)`.
#[test]
fn a_cone_far_from_the_origin_record_stabilizes_after_one_import() {
    use crate::Brep;
    let (r, big, h) = (3.15, 6.5, 3.35);
    let body = Brep::make_cone([3620.0, 30.0, 5.65], r, big, h).unwrap();
    let first = Brep::from_record(&body.to_native().unwrap(), true).unwrap().to_native().unwrap();
    let first_bytes = serde_json::to_vec(&first).unwrap();
    let counts = Brep::from_record(&first, true).unwrap().counts().unwrap();
    let want = PI * h / 3.0 * (r * r + r * big + big * big);
    let mut rec = first;
    for round in 1..=6 {
        let back = Brep::from_record(&rec, true).unwrap();
        let next = back.to_native().unwrap();
        assert!(serde_json::to_vec(&next).unwrap() == first_bytes, "round {round}: record changed");
        assert_eq!(back.counts().unwrap(), counts);
        let v = back.volume(1e-9).unwrap();
        assert!(rel(v, want) < 1e-9, "round {round}: volume {v} vs {want}");
        rec = next;
    }
}

/// #27284: `validate` reports the exact failing face/edge and invariant inside `"flat arrays: ..."`
/// so callers (including STEP's `name_record_face`) can pinpoint the rejected entity.
#[test]
fn validate_reports_exact_face_and_edge_failure_reasons() {
    use crate::Error;
    use crate::flat::{EDGE_LINE_DIRECTION, EDGE_RANGE, FACE_NURBS_FORM, FACE_RANGE};
    use crate::import::Unsupported;

    // Analytic torus face with v bounds past 4π names face 0 and torus v bounds.
    let mut torus = to_arrays(&case("torus").body).unwrap();
    torus.ints.remove(&FACE_NURBS_FORM);
    let tr = torus.reals.get_mut(&FACE_RANGE).unwrap();
    tr[0] = 0.0;
    tr[2] = PI;
    tr[1] = 4.5 * PI;
    tr[3] = 5.0 * PI;
    let err = from_arrays(&torus).unwrap_err();
    assert!(matches!(err, Error::Record(Unsupported::Invalid(_))), "{err:?}");
    let msg = err.to_string();
    assert!(msg.contains("invalid B-rep record: flat arrays: face 0: torus v bounds out of range"), "{msg}");

    // Analytic torus face with v span past 2π names face 0 and torus v span.
    let tr = torus.reals.get_mut(&FACE_RANGE).unwrap();
    tr[1] = 0.0;
    tr[3] = 3.0 * PI;
    let msg = from_arrays(&torus).unwrap_err().to_string();
    assert!(msg.contains("flat arrays: face 0: torus v span exceeds 2*pi"), "{msg}");

    // Reversed face UV range on face 2 names face 2.
    let mut bx = to_arrays(&case("box").body).unwrap();
    {
        let r = bx.reals.get_mut(&FACE_RANGE).unwrap();
        r[4 * 2] = 10.0;
        r[4 * 2 + 2] = 0.0;
    }
    let msg = from_arrays(&bx).unwrap_err().to_string();
    assert!(msg.contains("flat arrays: face 2: empty or reversed UV range"), "{msg}");

    // Degenerate straight line direction on edge 0 names edge 0.
    let mut bx = to_arrays(&case("box").body).unwrap();
    {
        let d = bx.reals.get_mut(&EDGE_LINE_DIRECTION).unwrap();
        d[0] = 0.0;
        d[1] = 0.0;
        d[2] = 0.0;
    }
    let msg = from_arrays(&bx).unwrap_err().to_string();
    assert!(msg.contains("flat arrays: edge 0: line direction length <= 1e-12"), "{msg}");

    // Line range past SM_INFINITE_PARAMETER on edge 0 names edge 0.
    let mut bx = to_arrays(&case("box").body).unwrap();
    {
        let er = bx.reals.get_mut(&EDGE_RANGE).unwrap();
        er[0] = 0.0;
        er[1] = 2_000_000.0;
    }
    let msg = from_arrays(&bx).unwrap_err().to_string();
    assert!(msg.contains("flat arrays: edge 0: line range exceeds infinite parameter"), "{msg}");
}

/// #27284: `good_nurbs_curves` reports the original edge index (not the packed NURBS array index)
/// when non-NURBS edges precede a failing NURBS edge.
#[test]
fn validate_reports_original_edge_index_for_packed_nurbs_curves() {
    use crate::flat::{CURVE_NURBS, EDGE_CURVE_TYPE, EDGE_NURBS_CVS, EDGE_NURBS_KNOTS, EDGE_NURBS_ORDER, EDGE_NURBS_VERTEX_COUNT};

    let mut bx = to_arrays(&case("box").body).unwrap();
    // Edge 0 remains CURVE_LINE; turn edge 1 into the first packed NURBS curve (packed index 0).
    bx.ints.get_mut(&EDGE_CURVE_TYPE).unwrap()[1] = i64::from(CURVE_NURBS);
    bx.ints.insert(EDGE_NURBS_VERTEX_COUNT, vec![2]);
    bx.ints.insert(EDGE_NURBS_ORDER, vec![2]);
    bx.reals.insert(EDGE_NURBS_CVS, vec![0.0; 6]);
    // Non-monotonic knot vector triggers the per-curve knot diagnostic.
    bx.reals.insert(EDGE_NURBS_KNOTS, vec![0.0, 1.0, 0.5, 1.0]);
    let msg = from_arrays(&bx).unwrap_err().to_string();
    assert!(msg.contains("flat arrays: edge 1: invalid NURBS knot vector"), "{msg}");

    // Invalid order triggers the per-curve count/order diagnostic with the same original edge index.
    bx.ints.insert(EDGE_NURBS_ORDER, vec![1]);
    let msg = from_arrays(&bx).unwrap_err().to_string();
    assert!(msg.contains("flat arrays: edge 1: invalid NURBS count 2 or order 1"), "{msg}");
}

/// A chamfered hole's cones come back the same once the body has been read: a plate's hole
/// chamfered at its top rim (a cone), then the edge between that cone and the hole's wall (a
/// second cone), each written and read four times after its first import. The reader rebuilt a
/// chamfer's cone on its written NURBS form, which gives the generator's heights back only to
/// rounding, so it kept the cone it worked out of the form with a NURB made again from its
/// numbers: the next write wrote another form and the cone walked (its semi-angle 44.99999999999995,
/// ...87, ...82 degrees), and a body read back after every feature met its cones as new ones,
/// so its check tested every one again (a circular pattern of chamfers re-checked every earlier
/// copy's cones, about a third of the pattern's time). Kept on the written form, the record
/// after the first import is a fixed point, and the bodies keep their counts and volumes.
#[test]
fn a_chamfered_hole_record_stabilizes_after_one_import() {
    use crate::Brep;
    let plate = Brep::make_box([0.0, 0.0, 0.0], [40.0, 40.0, 10.0]).unwrap();
    let hole = Brep::make_cylinder([20.0, 20.0, -1.0], 5.0, 12.0).unwrap();
    let drilled = plate.boolean(&hole, BooleanOp::Subtract).unwrap().unwrap();
    // (picks off the rims' seam vertex, which two edges meet at)
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let rim = |x0: f64, z: f64| [x0 + 20.0 + 5.0 * c, 20.0 + 5.0 * c, z];
    let one = drilled.chamfer(&[rim(0.0, 10.0)], 1e-3, 1.0).unwrap();
    let two = one.chamfer(&[rim(0.0, 9.0)], 1e-3, 0.3).unwrap();
    // the same 3.6 m from the origin (#24663's countersinks)
    let far_plate = Brep::make_box([3600.0, 0.0, 0.0], [40.0, 40.0, 10.0]).unwrap();
    let far_hole = Brep::make_cylinder([3620.0, 20.0, -1.0], 5.0, 12.0).unwrap();
    let far = far_plate.boolean(&far_hole, BooleanOp::Subtract).unwrap().unwrap();
    let far = far.chamfer(&[rim(3600.0, 10.0)], 1e-3, 1.0).unwrap().chamfer(&[rim(3600.0, 9.0)], 1e-3, 0.3).unwrap();
    // a round on the rim (a torus) and a ball cut into the plate (a sphere)
    let torus = drilled.fillet(&[rim(0.0, 10.0)], 1e-3, 1.0).unwrap();
    let ball = Brep::make_sphere([8.0, 8.0, 10.0], 4.0).unwrap();
    let sphere = drilled.boolean(&ball, BooleanOp::Subtract).unwrap().unwrap();
    for (name, body) in
        [("rim chamfer", &one), ("cone to wall chamfer", &two), ("both chamfers 3.6 m out", &far), ("rim round", &torus), ("ball cut", &sphere)]
    {
        let first = Brep::from_record(&body.to_native().unwrap(), true).unwrap().to_native().unwrap();
        let first_bytes = serde_json::to_vec(&first).unwrap();
        let counts = body.counts().unwrap();
        let want = body.volume(1e-9).unwrap();
        let mut rec = first;
        for round in 1..=4 {
            let back = Brep::from_record(&rec, true).unwrap();
            let next = back.to_native().unwrap();
            let moved: Vec<usize> = rec
                .faces
                .iter()
                .zip(&next.faces)
                .enumerate()
                .filter(|(_, (a, b))| serde_json::to_vec(&a.surface).unwrap() != serde_json::to_vec(&b.surface).unwrap())
                .map(|(i, _)| i)
                .collect();
            assert!(moved.is_empty(), "{name}, round {round}: the surfaces of faces {moved:?} changed");
            assert!(serde_json::to_vec(&next).unwrap() == first_bytes, "{name}, round {round}: record changed");
            assert_eq!(back.counts().unwrap(), counts, "{name}, round {round}");
            let v = back.volume(1e-9).unwrap();
            assert!(rel(v, want) < 1e-9, "{name}, round {round}: volume {v} vs {want}");
            rec = next;
        }
    }
}

/// The bits of every circle and ellipse of a record: centre, axes and radii, sorted.
fn conic_bits(rec: &b::Brep) -> Vec<Vec<u64>> {
    let mut all: Vec<Vec<u64>> = rec
        .edges
        .iter()
        .filter_map(|e| {
            let (f, radii) = match &e.curve {
                b::Curve::Circle { frame, radius } => (frame, [*radius; 2]),
                b::Curve::Ellipse { frame, radii } => (frame, *radii),
                _ => return None,
            };
            Some(f.origin.iter().chain(&f.x_axis).chain(&f.y_axis).chain(&radii).map(|v| v.to_bits()).collect())
        })
        .collect();
    all.sort_unstable();
    all
}

/// A plate with bored holes, a boss and a slanted pin (circles and an ellipse), plain, turned and
/// 1 m out. The circles a boolean made came back from every read with the last digits of their
/// axes moved, some never settling, so all beside them was checked again after each Join (#29354).
/// They are written back to the bit from the first read on, and a Join elsewhere leaves them so.
#[test]
fn circles_and_ellipses_come_back_to_the_bit_from_every_read() {
    use crate::Brep;
    let turned = |b: &Brep, a: f64, at: f64| {
        let (s, c) = a.det_sin_cos();
        let (t, d) = (0.6 * a).det_sin_cos();
        b.transformed(&[[c, -s, 0., 0.], [s * d, c * d, -t, 0.], [s * t, c * t, d, 0.], [at, -at, 0.5 * at, 1.]]).unwrap()
    };
    for (angle, at) in [(0.0, 0.0), (0.7, 0.0), (0.7, 1000.0), (2.1, 35.3)] {
        let mut body = Brep::make_box([0.0; 3], [40.0, 20.0, 4.0]).unwrap();
        for (x, r) in [(5.0, 1.7), (12.0, 0.9), (19.3, 2.3)] {
            let hole = Brep::make_cylinder([x, 7.0, -1.0], r, 6.0).unwrap();
            body = body.boolean(&hole, BooleanOp::Subtract).unwrap().unwrap();
        }
        let boss = Brep::make_cylinder([27.0, 9.0, 3.0], 2.1, 5.0).unwrap();
        body = body.boolean(&boss, BooleanOp::Union).unwrap().unwrap();
        let (s, c) = 0.4_f64.det_sin_cos();
        let pin = Brep::make_cylinder([0.0, 0.0, -9.0], 1.3, 18.0).unwrap();
        let pin = pin.transformed(&[[c, 0., s, 0.], [0., 1., 0., 0.], [-s, 0., c, 0.], [34.0, 10.0, 2.0, 1.]]).unwrap();
        body = turned(&body.boolean(&pin, BooleanOp::Subtract).unwrap().unwrap(), angle, at);

        let (want, volume) = (body.counts().unwrap(), body.volume(1e-9).unwrap());
        let mut rec = Brep::from_record(&body.to_native().unwrap(), true).unwrap().to_native().unwrap();
        let fixed = conic_bits(&rec);
        assert!(rec.edges.iter().any(|e| matches!(e.curve, b::Curve::Ellipse { .. })) && fixed.len() >= 10, "{fixed:?}");
        // the plate is 45 mm across, so its circles are within that of where it was moved to
        let far = |c: &Vec<u64>| [at, -at, 0.5 * at].iter().zip(c).all(|(t, v)| (f64::from_bits(*v) - t).abs() < 50.0);
        assert!(fixed.iter().all(far), "{angle} rad: not {at} out");
        for round in 1..=4 {
            let back = Brep::from_record(&rec, true).unwrap();
            assert_eq!(back.counts().unwrap(), want, "{angle} rad, {at} out, round {round}");
            assert!(rel(back.volume(1e-9).unwrap(), volume) < 1e-9, "{angle} rad, {at} out, round {round}");
            rec = back.to_native().unwrap();
            assert!(conic_bits(&rec) == fixed, "{angle} rad, {at} out, round {round}: a circle or ellipse changed");
        }
        // a post on the far corner touches none of them
        let post = turned(&Brep::make_box([1.0, 15.0, 3.0], [2.0, 2.0, 5.0]).unwrap(), angle, at);
        let joined = Brep::from_record(&rec, true).unwrap().boolean(&post, BooleanOp::Union).unwrap().unwrap();
        assert!(conic_bits(&joined.to_native().unwrap()) == fixed, "{angle} rad, {at} out: changed by the Join");
    }
}

/// A conic's Y axis from the arrays counts only where it squares with the axis and reference
/// direction given beside it: any other, or none, gives the frame those two make.
#[test]
fn a_conic_y_axis_off_its_frame_is_made_again() {
    use crate::flat::{EDGE_CIRCLE_REF_DIRECTION, EDGE_CIRCLE_Y_AXIS};
    let plate = make_box([0.0; 3], [20.0, 20.0, 4.0]).unwrap();
    let hole = make_cylinder([8.0, 7.0, -1.0], 3.0, 6.0).unwrap();
    let a = to_arrays(&boolean(&plate, &hole, BooleanOp::Subtract).unwrap().unwrap()).unwrap();
    let y = a.reals[&EDGE_CIRCLE_Y_AXIS].clone();
    assert!(!y.is_empty() && y.len() == a.reals[&EDGE_CIRCLE_REF_DIRECTION].len());
    let want = volume(&from_arrays(&a).unwrap(), 1e-9).unwrap();
    let reversed: Vec<f64> = y.iter().map(|v| -v).collect();
    let skewed: Vec<f64> = y.iter().map(|v| v + 1e-6).collect();
    let along_x = a.reals[&EDGE_CIRCLE_REF_DIRECTION].clone();
    for (name, other) in [("none", Vec::new()), ("zero", vec![0.0; y.len()]), ("reversed", reversed), ("skewed", skewed), ("x", along_x)] {
        let mut changed = a.clone();
        changed.reals.insert(EDGE_CIRCLE_Y_AXIS, other);
        let back = from_arrays(&changed).unwrap();
        assert!(rel(volume(&back, 1e-9).unwrap(), want) < 1e-12, "{name}");
        for (i, (got, was)) in to_arrays(&back).unwrap().reals[&EDGE_CIRCLE_Y_AXIS].iter().zip(&y).enumerate() {
            assert!((got - was).abs() < 1e-12, "{name}: {i}: {got} against {was}");
        }
    }
    for (name, refused) in [("NaN", vec![f64::NAN; y.len()]), ("short", y[..y.len() - 1].to_vec())] {
        let mut changed = a.clone();
        changed.reals.insert(EDGE_CIRCLE_Y_AXIS, refused);
        assert!(from_arrays(&changed).is_err(), "{name}");
    }
}

/// The plane map and the modeled rectangle, independently of line-end reconstruction.
fn plane_record_parameters(record: &b::Brep) -> Vec<Vec<u64>> {
    record
        .faces
        .iter()
        .map(|face| {
            let b::Surface::Plane { origin, u_axis, v_axis } = &face.surface else { panic!("expected a plane") };
            origin.iter().chain(u_axis).chain(v_axis).chain(face.domain.iter().flatten()).map(|x| x.to_bits()).collect()
        })
        .collect()
}

fn plane_record_geometry(body: &crate::Brep, expected: &serde_json::Value, counts: [usize; 3]) {
    let mass = body.mass_properties(1e-8).unwrap();
    let bounds = body.bounds().unwrap();
    assert_eq!(body.counts().unwrap(), counts);
    let volume = expected["volume"].as_f64().unwrap_or(0.0);
    if volume == 0.0 {
        assert_eq!(mass.volume, 0.0);
    } else {
        assert!(rel(mass.volume, volume) < 1e-9);
    }
    assert!(rel(mass.area, expected["area"].as_f64().unwrap()) < 1e-9);
    let scale = expected["length_scale"].as_f64().unwrap();
    for i in 0..3 {
        assert!((mass.centroid[i] - expected["centroid"][i].as_f64().unwrap()).abs() <= 1e-9 * scale);
        assert!((bounds.0[i] - expected["bounds"][0][i].as_f64().unwrap()).abs() <= 1e-9 * scale);
        assert!((bounds.1[i] - expected["bounds"][1][i].as_f64().unwrap()).abs() <= 1e-9 * scale);
    }
}

/// Each stored coefficient is kept, including a rectangle wider than the boundary.
#[test]
fn plane_records_keep_both_axes_and_modeled_domains() {
    let expected: serde_json::Value = serde_json::from_str(include_str!("../../tests/fixtures/plane-record/expected.json")).unwrap();
    let cases = [
        ("axis_control", include_str!("../../tests/fixtures/plane-record/axis_control.json")),
        ("oblique", include_str!("../../tests/fixtures/plane-record/oblique.json")),
        ("origin_only", include_str!("../../tests/fixtures/plane-record/origin_only.json")),
    ];
    for (label, input) in cases {
        for loose in [false, true] {
            let mut record: b::Brep = serde_json::from_str(input).unwrap();
            if loose {
                record.faces[0].domain = [[-2.0, 18.0], [-3.0, 33.0]];
            }
            let parameters = plane_record_parameters(&record);
            for round in 1..=9 {
                solidcore_ops::record_check::validate(&record).unwrap();
                solidcore_ops::record_check::agreement(&record).unwrap();
                let body = crate::Brep::from_record(&record, true).unwrap();
                let next = body.to_native().unwrap();
                plane_record_geometry(&body, &expected[label], [1, 4, 4]);
                eprintln!("{label} loose={loose} round={round}: {:?}", next.faces[0].domain);
                assert_eq!(plane_record_parameters(&next), parameters, "{label}, loose={loose}, round={round}");
                solidcore_ops::record_check::agreement(&next).unwrap();
                record = next;
            }
        }
    }
}

/// Rodrigues' rotation about (1,2,3), with analytic cuboid mass and interval bounds.
#[test]
fn spatially_rotated_box_keeps_plane_parameters() {
    let (s, c) = 0.7_f64.det_sin_cos();
    let k = 1.0 - c;
    let n = 14.0_f64.sqrt();
    let a = [1.0 / n, 2.0 / n, 3.0 / n];
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = k * a[i] * a[j] + if i == j { c } else { 0.0 };
        }
    }
    r[0][1] -= s * a[2];
    r[0][2] += s * a[1];
    r[1][0] += s * a[2];
    r[1][2] -= s * a[0];
    r[2][0] -= s * a[1];
    r[2][1] += s * a[0];
    let matrix = [[r[0][0], r[1][0], r[2][0], 0.0], [r[0][1], r[1][1], r[2][1], 0.0], [r[0][2], r[1][2], r[2][2], 0.0], [0.0, 0.0, 0.0, 1.0]];
    let center: [f64; 3] = std::array::from_fn(|i| r[i][0] * 6.0 + r[i][1] * 8.0 + r[i][2] * 18.0);
    let half: [f64; 3] = std::array::from_fn(|i| r[i][0].abs() * 5.0 + r[i][1].abs() * 10.0 + r[i][2].abs() * 15.0);
    let lo: [f64; 3] = std::array::from_fn(|i| center[i] - half[i]);
    let hi: [f64; 3] = std::array::from_fn(|i| center[i] + half[i]);
    let expected = serde_json::json!({"volume":6000.0,"area":2200.0,"centroid":center,"bounds":[lo,hi],"length_scale":30.0});
    let body = crate::Brep::make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap().transformed(&matrix).unwrap();
    let mut record = body.to_native().unwrap();
    let parameters = plane_record_parameters(&record);
    for round in 1..=9 {
        let body = crate::Brep::from_record(&record, true).unwrap();
        let next = body.to_native().unwrap();
        plane_record_geometry(&body, &expected, [6, 12, 8]);
        assert_eq!(plane_record_parameters(&next), parameters, "round {round}");
        solidcore_ops::record_check::agreement(&next).unwrap();
        record = next;
    }
}

/// The first import changes a true scale or skew; its output frame is then idempotent.
#[test]
fn changed_plane_axes_settle_after_the_first_import() {
    let base: b::Brep = serde_json::from_str(include_str!("../../tests/fixtures/plane-record/axis_control.json")).unwrap();
    let oblique: b::Brep = serde_json::from_str(include_str!("../../tests/fixtures/plane-record/oblique.json")).unwrap();
    let b::Surface::Plane { origin, u_axis, v_axis } = &oblique.faces[0].surface else { panic!("expected plane") };
    let (origin, u_axis, v_axis) = (*origin, *u_axis, *v_axis);
    for skew in [false, true] {
        let mut u = u_axis;
        let mut v = v_axis;
        if skew {
            for i in 0..3 {
                v[i] += 1e-6 * u[i];
            }
        } else {
            for x in &mut u {
                *x *= 1.0 + 1e-9;
            }
        }
        let mut record = base.clone();
        record.faces[0].surface = b::Surface::Plane { origin, u_axis: u, v_axis: v };
        let uv = [[0.0, 0.0], [10.0, 0.0], [10.0, 30.0], [0.0, 30.0]];
        for (vertex, [s, t]) in record.vertices.iter_mut().zip(uv) {
            vertex.point = std::array::from_fn(|i| origin[i] + s * u[i] + t * v[i]);
        }
        for edge in &mut record.edges {
            edge.curve =
                b::Curve::Line { start: record.vertices[edge.vertices[0] as usize].point, end: record.vertices[edge.vertices[1] as usize].point };
        }
        let cross = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let area = 300.0 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
        let centroid: [f64; 3] = std::array::from_fn(|i| origin[i] + 5.0 * u[i] + 15.0 * v[i]);
        let lo: [f64; 3] = std::array::from_fn(|i| record.vertices.iter().map(|v| v.point[i]).fold(f64::INFINITY, f64::min));
        let hi: [f64; 3] = std::array::from_fn(|i| record.vertices.iter().map(|v| v.point[i]).fold(f64::NEG_INFINITY, f64::max));
        let expected = serde_json::json!({"area":area,"centroid":centroid,"bounds":[lo,hi],"length_scale":30.0});
        let original = plane_record_parameters(&record);
        let first = crate::Brep::from_record(&record, true).unwrap().to_native().unwrap();
        let fixed = plane_record_parameters(&first);
        assert_ne!(fixed, original);
        record = first;
        for round in 2..=9 {
            let body = crate::Brep::from_record(&record, true).unwrap();
            let next = body.to_native().unwrap();
            plane_record_geometry(&body, &expected, [1, 4, 4]);
            assert_eq!(plane_record_parameters(&next), fixed, "skew={skew}, round={round}");
            solidcore_ops::record_check::agreement(&next).unwrap();
            record = next;
        }
    }
}

#[test]
fn plane_y_axis_arrays_are_validated() {
    let a = to_arrays(&case("box").body).unwrap();
    let x = a.reals[&crate::flat::FACE_PLANE_REF_DIRECTION].clone();
    for bad in [Vec::new(), vec![0.0; x.len() - 1], vec![0.0; x.len()], vec![f64::NAN; x.len()], x] {
        let mut invalid = a.clone();
        invalid.reals.insert(crate::flat::FACE_PLANE_Y_AXIS, bad);
        assert!(from_arrays(&invalid).is_err());
    }
}

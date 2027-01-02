//! Untrim and extend on solidcore, against closed forms: areas and counts, and every result exports
//! to a record that validates.
//!
//! An untrim's body is a 20 x 20 x 5 plate with a 3 mm through hole at (10, 10), made on
//! solidcore; its top face is a square with a round hole. An extend's is a one-face sheet that is
//! its surface's whole parameter box: a 10 mm square, or a quarter of a cylinder of radius 10 and
//! height 10.

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

use super::trim::{extend_sheet_measured, untrim_face};
use super::{Body, area, counts, make_box, make_cylinder, to_arrays};
use crate::export::native;
use crate::trim::{Continuation, Measure};
use crate::{BooleanOp, Error, Result};

/// The sheet extended all along its edge, the note left out: what `Brep::extend_sheet` asks.
fn extend_sheet(sheet: &Body, point: [f64; 3], tol: f64, distance: f64, how: Continuation) -> Result<Body> {
    extend_sheet_measured(sheet, point, tol, distance, how, Measure::AllAlong).map(|(b, _)| b)
}

const TOL: f64 = 0.01;
/// A point on the top face, away from the hole.
const TOP: [f64; 3] = [2.0, 2.0, 5.0];
/// A point on the hole's rim on the top face.
const RIM: [f64; 3] = [13.0, 10.0, 5.0];

/// The plate's top as a sheet of its own: a 20 mm square at z = 0 with a 3 mm hole at (10, 10).
fn holed_sheet() -> Body {
    use crate::sweeps::Curve;
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let (a, b, c, d) = ([0.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 20.0, 0.0], [0.0, 20.0, 0.0]);
    let hole = Curve::Arc { center: [10.0, 10.0, 0.0], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 3.0, start: 0.0, end: 2.0 * PI };
    super::sweep::planar_faces(&[line(a, b), line(b, c), line(c, d), line(d, a), hole]).unwrap()
}

/// On the sheet: a point away from the hole, and one on the hole's rim.
const SHEET: [f64; 3] = [2.0, 2.0, 0.0];
const SHEET_RIM: [f64; 3] = [13.0, 10.0, 0.0];

/// The face of `body` that `point` lies on (within `TOL`), in the body's own order: where it lies
/// on none, one past its last face, which it doesn't have.
fn face_at(body: &Body, point: [f64; 3]) -> usize {
    let rows = body.face_distances_within(&body.own_order(), &[point], TOL).unwrap();
    rows.iter().position(|row| matches!(row.first(), Some(Some(d)) if *d <= TOL)).unwrap_or(rows.len())
}

#[derive(Clone, Copy, Debug)]
enum Input {
    Plate,
    Sheet,
}

impl Input {
    fn core(self) -> Body {
        match self {
            Input::Plate => plate(),
            Input::Sheet => holed_sheet(),
        }
    }
}

fn plate() -> Body {
    let block = make_box([0.0; 3], [20.0, 20.0, 5.0]).unwrap();
    let pin = make_cylinder([10.0, 10.0, -1.0], 3.0, 7.0).unwrap();
    super::boolean::boolean(&block, &pin, BooleanOp::Subtract).unwrap().unwrap()
}

#[derive(Clone, Copy, Debug)]
struct Case {
    input: Input,
    /// A point of the face ([`face_at`]).
    point: [f64; 3],
    /// `None`: every hole.
    holes: Option<&'static [[f64; 3]]>,
    outer: bool,
    in_place: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Expect {
    /// A sheet: its area and face count.
    Sheet(f64, usize),
    Fails(Error),
}

fn case(name: &str) -> (Case, Expect) {
    let c = |input, point, holes, outer, in_place| Case { input, point, holes, outer, in_place };
    let square = 400.0;
    let holed = 400.0 - 9.0 * PI;
    let (plate, sheet) = (Input::Plate, Input::Sheet);
    match name {
        // The plate's top face, alone.
        "every_hole_taken_away" => (c(plate, TOP, None, false, false), Expect::Sheet(square, 1)),
        "the_hole_at_a_point_taken_away" => (c(plate, TOP, Some(&[RIM]), false, false), Expect::Sheet(square, 1)),
        // The outer boundary back on the plane's box of the face's span, the hole kept.
        "outer_boundary_back_hole_kept" => (c(plate, TOP, Some(&[]), true, false), Expect::Sheet(holed, 1)),
        "outer_boundary_back_holes_gone" => (c(plate, TOP, None, true, false), Expect::Sheet(square, 1)),
        // In the solid, the hole's edges are the bore's too: no hole of a sheet.
        "a_hole_of_a_solid_in_place" => (c(plate, TOP, None, false, true), Expect::Fails(Error::Unsupported)),
        "a_face_the_body_has_not" => (c(plate, [50.0, 50.0, 50.0], None, false, false), Expect::Fails(Error::Argument)),
        // The holed sheet, in place.
        "sheet_every_hole_taken_away" => (c(sheet, SHEET, None, false, true), Expect::Sheet(square, 1)),
        "sheet_the_hole_at_a_point_taken_away" => (c(sheet, SHEET, Some(&[SHEET_RIM]), false, true), Expect::Sheet(square, 1)),
        "sheet_outer_boundary_back_hole_kept" => (c(sheet, SHEET, Some(&[]), true, true), Expect::Sheet(holed, 1)),
        "sheet_outer_boundary_back_holes_gone" => (c(sheet, SHEET, None, true, true), Expect::Sheet(square, 1)),
        "sheet_a_point_near_no_hole" => (c(sheet, SHEET, Some(&[SHEET]), false, true), Expect::Fails(Error::NoMatch { point: 0 })),
        _ => panic!("no case {name}"),
    }
}

#[derive(Debug, PartialEq)]
struct Measured {
    area: f64,
    counts: [usize; 3],
}

type Got = std::result::Result<Measured, Error>;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

fn judge(name: &str, who: &str, got: Got) -> Got {
    let (_, expect) = case(name);
    match (&expect, &got) {
        (Expect::Fails(e), Err(g)) => assert_eq!(g, e, "{name}: {who} failed otherwise"),
        (Expect::Fails(e), Ok(m)) => panic!("{name}: {who} gave {m:?}, expected {e:?}"),
        (_, Err(g)) => panic!("{name}: {who} failed: {g}"),
        (Expect::Sheet(a, faces), Ok(m)) => {
            assert!(rel(m.area, *a) < 1e-9, "{name}: {who} area {} vs analytic {a}", m.area);
            assert_eq!(m.counts[0], *faces, "{name}: {who} faces");
        }
    }
    got
}

fn solidcore_case(name: &str) -> Got {
    let (c, _) = case(name);
    let body = c.input.core();
    let got = untrim_face(&body, face_at(&body, c.point), TOL, c.holes, c.outer, c.in_place).map(|b| {
        let (rec, _) = native(&to_arrays(&b).unwrap()).unwrap_or_else(|e| panic!("{name}: record: {e:?}"));
        solidcore_ops::record_check::validate(&rec).unwrap_or_else(|e| panic!("{name}: record: {e}"));
        Measured { area: area(&b, 1e-8).unwrap(), counts: counts(&b).unwrap() }
    });
    judge(name, "solidcore", got)
}

macro_rules! cases {
    ($($m:ident $(: $ign:meta)?),* $(,)?) => {$(
        mod $m {
            #[test]
            $(#[$ign])?
            fn solidcore_matches_the_closed_form() {
                let _ = super::solidcore_case(stringify!($m));
            }
        }
    )*};
}

cases!(
    every_hole_taken_away,
    the_hole_at_a_point_taken_away,
    outer_boundary_back_hole_kept,
    outer_boundary_back_holes_gone,
    a_hole_of_a_solid_in_place,
    a_face_the_body_has_not,
    sheet_every_hole_taken_away,
    sheet_the_hole_at_a_point_taken_away,
    sheet_outer_boundary_back_hole_kept,
    sheet_outer_boundary_back_holes_gone,
    sheet_a_point_near_no_hole,
);

/// The capi's argument checks, before any kernel call.
#[test]
fn hostile_arguments_are_refused() {
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let p = [5.0, 5.0, 10.0];
    let f = face_at(&b, p);
    for past in [6, usize::MAX] {
        assert_eq!(untrim_face(&b, past, TOL, None, true, false).err(), Some(Error::Argument), "a box has six faces, not face {past}");
    }
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(untrim_face(&b, f, t, None, true, false).err(), Some(Error::Argument), "tolerance {t}");
    }
    assert_eq!(untrim_face(&b, f, TOL, Some(&[]), false, false).err(), Some(Error::Argument), "nothing to do");
    assert_eq!(untrim_face(&b, f, TOL, Some(&[[f64::INFINITY; 3]]), false, false).err(), Some(Error::Argument));
    let many = vec![p; 10_001];
    assert_eq!(untrim_face(&b, f, TOL, Some(&many), false, false).err(), Some(Error::Argument));
}

/// The body untrimmed is never changed.
#[test]
fn the_body_stays_as_it_was() {
    let b = plate();
    let was = counts(&b).unwrap();
    let top = face_at(&b, TOP);
    let _ = untrim_face(&b, top, TOL, None, true, false);
    let _ = untrim_face(&b, top, TOL, None, false, true);
    assert_eq!(counts(&b).unwrap(), was);
}

/// A one-face sheet on `surface` over `domain`, the face its whole box.
fn whole_face(surface: solidcore::surface::surface::Surface) -> Body {
    use solidcore::topology::brep::p3::new_brep;
    use solidcore::topology::brep::p8::create_face_from_surface;
    super::run("sheet", |k| {
        let mut b = new_brep(k, solidcore::geom::tol::USE_DEFAULT, solidcore::geom::tol::USE_DEFAULT)?;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        solidcore::sweep::segments::build_faces(&mut b, |b, fenv| create_face_from_surface(k, b, Some(surface), &domain, fenv))?;
        b.refresh_cached_topology();
        Ok(b)
    })
    .map(Body::from_kernel)
    .unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Sheet {
    /// [0, 10]^2 at z = 0.
    Square,
    /// Radius 10 about +Z, from 0 to 90 degrees, z from 0 to 10.
    QuarterCylinder,
}

impl Sheet {
    fn core(self) -> Body {
        use solidcore::geom::extent2d::Extent2d;
        use solidcore::geom::vector2d::Vec2;
        use solidcore::geom::vector3d::Vec3;
        use solidcore::surface::cone::p1::Cone;
        use solidcore::surface::plane::p1::Plane;
        use solidcore::surface::surface::Surface;
        let (o, x, y) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        match self {
            Sheet::Square => whole_face(Surface::from(Plane::new(o, x, y, Vec2::new(1.0, 1.0), &Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0)))),
            Sheet::QuarterCylinder => whole_face(Surface::from(Cone::new_cylinder_bounded(o, x, y, 10.0, 0.0, 90.0, 10.0, false, false, false))),
        }
    }
}

fn extend_case(name: &str) -> (Sheet, [f64; 3], f64, Continuation, Expect) {
    let quarter = 5.0 * PI;
    match name {
        "extend_a_square" => (Sheet::Square, [10.0, 5.0, 0.0], 5.0, Continuation::Natural, Expect::Sheet(150.0, 1)),
        "extend_a_square_tangent" => (Sheet::Square, [5.0, 10.0, 0.0], 5.0, Continuation::Tangent, Expect::Sheet(150.0, 1)),
        "extend_a_square_curvature" => (Sheet::Square, [0.0, 5.0, 0.0], 2.0, Continuation::Curvature, Expect::Sheet(120.0, 1)),
        "extend_a_cylinder_along_its_axis" => {
            (Sheet::QuarterCylinder, [FRAC_1_SQRT_2 * 10.0, FRAC_1_SQRT_2 * 10.0, 10.0], 5.0, Continuation::Natural, Expect::Sheet(quarter * 15.0, 1))
        }
        "extend_a_cylinder_round_its_axis" => {
            (Sheet::QuarterCylinder, [10.0, 0.0, 5.0], 5.0, Continuation::Natural, Expect::Sheet(10.0 * (quarter + 5.0), 1))
        }
        // Run-offs 5 long across the surface whatever their curvature: the strip stays its section
        // swept 10 along z. A circle's G2 run-off runs about 2.3 times what it is asked and more
        // than doubles with it (fork 0f7b209), so the ask must be solved for.
        "extend_a_cylinder_tangent_run_off" => {
            (Sheet::QuarterCylinder, [10.0, 0.0, 5.0], 5.0, Continuation::Tangent, Expect::Sheet(10.0 * (quarter + 5.0), 1))
        }
        "extend_a_cylinder_curvature_run_off" => {
            (Sheet::QuarterCylinder, [10.0, 0.0, 5.0], 5.0, Continuation::Curvature, Expect::Sheet(10.0 * (quarter + 5.0), 1))
        }
        "extend_picks_near_no_edge" => (Sheet::Square, [50.0, 50.0, 0.0], 5.0, Continuation::Natural, Expect::Fails(Error::NoMatch { point: 0 })),
        _ => panic!("no case {name}"),
    }
}

fn extend_judge(name: &str, who: &str, got: Got) -> Got {
    let (.., expect) = extend_case(name);
    match (&expect, &got) {
        (Expect::Fails(e), Err(g)) => assert_eq!(g, e, "{name}: {who} failed otherwise"),
        (Expect::Fails(e), Ok(m)) => panic!("{name}: {who} gave {m:?}, expected {e:?}"),
        (_, Err(g)) => panic!("{name}: {who} failed: {g}"),
        (Expect::Sheet(a, faces), Ok(m)) => {
            assert!(rel(m.area, *a) < 1e-6, "{name}: {who} area {} vs analytic {a}", m.area);
            assert_eq!(m.counts[0], *faces, "{name}: {who} faces");
        }
    }
    got
}

fn extend_solidcore(name: &str) -> Got {
    let (sheet, point, distance, how, _) = extend_case(name);
    let got = extend_sheet(&sheet.core(), point, TOL, distance, how).map(|b| {
        let (rec, _) = native(&to_arrays(&b).unwrap()).unwrap_or_else(|e| panic!("{name}: record: {e:?}"));
        solidcore_ops::record_check::validate(&rec).unwrap_or_else(|e| panic!("{name}: record: {e}"));
        Measured { area: area(&b, 1e-8).unwrap(), counts: counts(&b).unwrap() }
    });
    extend_judge(name, "solidcore", got)
}

macro_rules! extend_cases {
    ($($m:ident $(: $ign:meta)?),* $(,)?) => {$(
        mod $m {
            #[test]
            $(#[$ign])?
            fn solidcore_matches_the_closed_form() {
                let _ = super::extend_solidcore(stringify!($m));
            }
        }
    )*};
}

extend_cases!(
    extend_a_square,
    extend_a_square_tangent,
    extend_a_square_curvature,
    extend_a_cylinder_along_its_axis,
    extend_a_cylinder_round_its_axis,
    extend_a_cylinder_tangent_run_off,
    extend_a_cylinder_curvature_run_off,
    extend_picks_near_no_edge,
);

#[test]
fn a_sub_resolution_extension_is_not_reported_as_a_changed_sheet() {
    let sheet = Sheet::Square.core();
    let was = native(&to_arrays(&sheet).unwrap()).unwrap().0;
    for how in [Continuation::Natural, Continuation::Tangent, Continuation::Curvature] {
        assert_eq!(extend_sheet(&sheet, [10.0, 5.0, 0.0], TOL, 1e-14, how).err(), Some(Error::NoEffect));
        assert_eq!(native(&to_arrays(&sheet).unwrap()).unwrap().0, was);
    }
}

/// The quarter cylinder continued round its axis past its full turn (the rest of the turn is
/// 15 pi = 47.12 long, short of 50): too far, carried with the kernel's reason and the longest
/// distance that works when it names one (never past the rest of the turn), not folded into
/// `NotExact` (#32273: a search for a length shortens it).
#[test]
fn an_extension_past_a_full_turn_is_too_far_with_its_reason() {
    use solidcore_ops::extend::ExtendRefusal;
    match extend_sheet(&Sheet::QuarterCylinder.core(), [10.0, 0.0, 5.0], TOL, 50.0, Continuation::Natural) {
        Err(Error::ExtendTooFar { why: ExtendRefusal::OverATurn, largest }) => {
            assert!(largest.is_none_or(|l| l > 0.0 && l <= 15.0 * PI * (1.0 + 1e-9)), "{largest:?}");
        }
        other => panic!("{:?}", other.err()),
    }
}

/// The capi's argument checks for an extend, before any kernel call, and a body of more than
/// one face.
#[test]
fn hostile_extend_arguments_are_refused() {
    let s = Sheet::Square.core();
    let p = [10.0, 5.0, 0.0];
    assert_eq!(extend_sheet(&s, [f64::NAN; 3], TOL, 5.0, Continuation::Natural).err(), Some(Error::Argument));
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(extend_sheet(&s, p, t, 5.0, Continuation::Natural).err(), Some(Error::Argument), "tolerance {t}");
        assert_eq!(extend_sheet(&s, p, TOL, t, Continuation::Natural).err(), Some(Error::Argument), "distance {t}");
    }
    let cube = make_box([0.0; 3], [10.0; 3]).unwrap();
    // solidcore-ops' reason is carried, not dropped (#30989)
    assert_eq!(extend_sheet(&cube, p, TOL, 5.0, Continuation::Natural).err(), Some(Error::Unported("plane faces that do not merge into one")));
}

/// A plane face that is not its plane's whole box, a 20 mm square with a 3 mm hole, grows its trim
/// within the plane: the edge through (20, 5) moves 5 mm out, the hole is kept, so the area is
/// 25 x 20 less the hole.
#[test]
fn a_holed_plane_sheet_grows_its_trim() {
    let grown = extend_sheet(&holed_sheet(), [20.0, 5.0, 0.0], TOL, 5.0, Continuation::Natural).unwrap();
    let want = 25.0 * 20.0 - PI * 9.0;
    let got = area(&grown, 1e-8).unwrap();
    assert!(rel(got, want) < 1e-6, "area {got}, {want}");
    assert_eq!(counts(&grown).unwrap()[0], 1);
}

/// Every face of a box and of a holed plate yields an interior point on its boundary, strictly
/// inside its face span (for the box, one distinct point on each of the six faces), and a stopped
/// token still gets the same answer.
#[test]
fn face_points_lie_inside_every_face_of_a_box_and_holed_plate() {
    let b = make_box([1.0, -2.0, 3.0], [10.0, 20.0, 30.0]).unwrap();
    assert_eq!(counts(&b).unwrap(), [6, 12, 8]);
    let pts = super::trim::face_points(&b).unwrap();
    assert_eq!(pts.len(), 6);
    let lo = [1.0, -2.0, 3.0];
    let hi = [11.0, 18.0, 33.0];
    let mut sides = std::collections::BTreeSet::new();
    for &p in &pts {
        assert!(p.iter().all(|x| x.is_finite()), "{p:?}");
        assert_eq!(super::classify_point(&b, p).unwrap(), crate::measure::PointClass::OnBoundary, "{p:?}");
        let mut on = None;
        for axis in 0..3 {
            assert!(p[axis] >= lo[axis] - 1e-9 && p[axis] <= hi[axis] + 1e-9, "{p:?}");
            if (p[axis] - lo[axis]).abs() < 1e-9 {
                assert!(on.replace((axis, false)).is_none(), "edge/corner {p:?}");
            } else if (p[axis] - hi[axis]).abs() < 1e-9 {
                assert!(on.replace((axis, true)).is_none(), "edge/corner {p:?}");
            } else {
                assert!(p[axis] > lo[axis] + 1e-6 && p[axis] < hi[axis] - 1e-6, "too close to edge: {p:?}");
            }
        }
        assert!(sides.insert(on.expect("point must lie on a box face")), "duplicate face {p:?}");
    }
    assert_eq!(sides.len(), 6);

    let one_by_one: Vec<_> = (0..6).map(|f| super::trim::face_point(&b, f).unwrap().unwrap()).collect();
    assert_eq!(one_by_one, pts);
    assert_eq!(super::trim::face_point(&b, 6).unwrap(), None);

    let stop = crate::stop::Stop::new();
    stop.stop();
    assert_eq!(stop.within(|| super::trim::face_points(&b)).unwrap(), pts);
    assert_eq!(stop.within(|| super::trim::face_point(&b, 0)).unwrap(), Some(pts[0]));

    let p = plate();
    assert_eq!(counts(&p).unwrap(), [7, 15, 10]);
    let plate_pts = super::trim::face_points(&p).unwrap();
    assert_eq!(plate_pts.len(), 7);
    let one_by_one: Vec<_> = (0..7).map(|f| super::trim::face_point(&p, f).unwrap().unwrap()).collect();
    assert_eq!(one_by_one, plate_pts);
    let mut plate_faces = std::collections::BTreeSet::new();
    for &pt in &plate_pts {
        assert!(pt.iter().all(|x| x.is_finite()), "{pt:?}");
        assert_eq!(super::classify_point(&p, pt).unwrap(), crate::measure::PointClass::OnBoundary, "{pt:?}");
        let [x, y, z] = pt;
        let r = (x - 10.0).det_hypot(y - 10.0);
        let in_x = x > 1e-6 && x < 20.0 - 1e-6;
        let in_y = y > 1e-6 && y < 20.0 - 1e-6;
        let in_z = z > 1e-6 && z < 5.0 - 1e-6;
        let tag = if x.abs() < 1e-6 && in_y && in_z {
            0
        } else if (x - 20.0).abs() < 1e-6 && in_y && in_z {
            1
        } else if y.abs() < 1e-6 && in_x && in_z {
            2
        } else if (y - 20.0).abs() < 1e-6 && in_x && in_z {
            3
        } else if z.abs() < 1e-6 && in_x && in_y && r > 3.0 + 1e-6 {
            4
        } else if (z - 5.0).abs() < 1e-6 && in_x && in_y && r > 3.0 + 1e-6 {
            5
        } else if (r - 3.0).abs() < 1e-6 && in_z {
            6
        } else {
            panic!("point {pt:?} not strictly inside any face of the holed plate");
        };
        assert!(plate_faces.insert(tag), "duplicate plate face {tag}: {pt:?}");
    }
    assert_eq!(plate_faces.len(), 7);
}

/// A call out of the fuel its caller gave it is stopped work, told from a refusal by its type, for
/// the calls of every family of refusals; with fuel enough it answers. A plain failure of the
/// kernel stays the text it was, and a call made inside another is no stop.
#[test]
fn a_call_out_of_fuel_is_stopped_not_refused() {
    use solidcore_ops::Error as Ops;
    use solidcore_ops::fuel::{Fuel, within};
    let b = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
    let e = within(Fuel::Limit(0), || super::trim::face_points(&b)).unwrap_err();
    assert!(matches!(e, Error::Refused(Ops::OutOfFuel { op: "face_internal_points", limit: 0, .. })), "{e:?}");
    assert!(e.is_stopped());
    assert_eq!(within(Fuel::Limit(1 << 20), || super::trim::face_points(&b)).unwrap().len(), 6);

    let spent = || Ops::OutOfFuel { op: "copy", spent: 11, limit: 10 };
    for kind in [super::call::error, super::blend::refused] {
        for detail in [None, Some("copy: gave up".to_owned())] {
            assert_eq!(kind("smlib_copy", spent(), detail), Error::Refused(spent()));
        }
        assert_eq!(kind("smlib_copy", Ops::Cancelled, None), Error::Cancelled("smlib_copy"));
        let changed = kind("smlib_copy", Ops::ChangedMeanwhile, None);
        assert_eq!(changed, Error::Solidcore(format!("smlib_copy: {}", Ops::ChangedMeanwhile)));
        assert!(!changed.is_stopped() && !kind("smlib_copy", Ops::Reentered, None).is_stopped());
    }
    assert!(Error::Cancelled("smlib_copy").is_stopped());
    assert!(Error::RefusedWithDiagnostic { refusal: spent(), diagnostic: String::new() }.is_stopped());
    for e in [Error::Argument, Error::NotSolid, Error::Status(1001), Error::Refused(Ops::NoRoom), Error::Refused(Ops::Reentered)] {
        assert!(!e.is_stopped(), "{e:?}");
    }
}

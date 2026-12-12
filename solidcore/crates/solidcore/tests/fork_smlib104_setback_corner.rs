//! The setback corner of tangency-labs/smlib#104 (tangency-labs/solidcore#2310): the G1 fill
//! as a graph over the corner's axis, certified convex (`SmBlendSetback::FillHole`), and the
//! least scale of the setbacks that certifies (`SmBlendSetback::CertifiedScale`), on the box
//! corner of the fork's capi `setback_g1_fill_keeps_the_body_convex` cases.
//! #2344(a) uses 20b1c01's thousandth search. Changed volumes below are
//! native executive comparisons, extended to thirteen cases. Scales and
//! QP/attempt counts are compared to native in `blend_setback::scale::tests`.
//! Merged-head coordinate/snapshot failures are recorded in the two
//! finding `blend.fillet_corner--2344-main-refresh-*` findings.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::needless_range_loop
)] // test helpers

#[path = "support/volume_leak.rs"]
mod volume_leak;

use solidcore::blend::blend_setback::{
    certified_scale, containment, distances, fill_hole, Edge, Face, Round,
};
use solidcore::geom::vector2d::Point2;
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::b_spline_curve::KnotType;
use solidcore::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, SurfParamType,
};
use solidcore::surface::surface::Surface;

fn unit(i: usize) -> Vec3 {
    let mut d = [0.0; 3];
    d[i] = 1.0;
    Vec3::new(d[0], d[1], d[2])
}

/// The capi's `box_corner_faces`: `x, y, z >= 0`, face f where coordinate f is 0.
fn box_corner_faces() -> Vec<Face> {
    (0..3)
        .map(|f| Face {
            point: Point3::new(0.0, 0.0, 0.0),
            // n[f] = -1, the others +0 (as the capi builds it)
            normal: {
                let mut n = [0.0; 3];
                n[f] = -1.0;
                Vec3::new(n[0], n[1], n[2])
            },
            ..Face::default()
        })
        .collect()
}

/// The capi's `box_corner_edges`.
fn box_corner_edges(radii: [f64; 3]) -> Vec<Edge> {
    (0..3)
        .map(|a| Edge {
            away: unit(a),
            radius: radii[a],
            faces: [(a + 1) % 3, (a + 2) % 3],
        })
        .collect()
}

fn axis_point(a: usize, along: f64, f: usize, at_f: f64, g: usize, at_g: f64) -> Point3 {
    let mut p = [0.0; 3];
    p[a] = along;
    p[f] = at_f;
    p[g] = at_g;
    Point3::new(p[0], p[1], p[2])
}

/// The capi's `box_corner_round` of order 1: the ball's circle along axis a over
/// `[s, s + len]`.
fn box_corner_round(a: usize, r: f64, s: f64, len: f64) -> BSplineSurface {
    let (f, g) = ((a + 1) % 3, (a + 2) % 3);
    let mut pts = Vec::new();
    let mut w = Vec::new();
    for i in 0..2 {
        let t = s + f64::from(i) * len;
        pts.extend([
            axis_point(a, t, f, 0.0, g, r),
            axis_point(a, t, f, 0.0, g, 0.0),
            axis_point(a, t, f, r, g, 0.0),
        ]);
        w.extend([1.0, 0.5f64.sqrt(), 1.0]);
    }
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 1,
        v_degree: 2,
        control_points: &pts,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &[2, 2],
        v_multiplicities: &[3, 3],
        u_knots: &[s, s + len],
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&w),
        uv_domain: None,
    })
    .unwrap()
}

/// The fork driver's printout (bin/fork-driver/sb.cpp's format), for a local comparison.
fn dump(radii: [f64; 3], setback: f64) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let faces = box_corner_faces();
    let edges = box_corner_edges(radii);
    let mut setbacks = distances(&faces, &edges).unwrap().setbacks;
    if setback > 0.0 {
        setbacks = vec![setback; 3];
    }
    writeln!(
        out,
        "distances {:e} {:e} {:e}",
        setbacks[0], setbacks[1], setbacks[2]
    )
    .unwrap();
    let kernel = Kernel::default();
    let scale = certified_scale(&kernel, &faces, &edges, &setbacks, None);
    let k_scale = match &scale {
        Ok(s) => {
            writeln!(
                out,
                "scale {:e} solves {} why {:?}",
                s.scale, s.solves, s.reason
            )
            .unwrap();
            s.scale
        }
        Err(e) => {
            writeln!(out, "scale refused {:?}", e.reason).unwrap();
            0.0
        }
    };
    for pass in 0..2 {
        let k = if pass == 0 { 1.0 } else { k_scale };
        if pass == 1 && k_scale <= 0.0 {
            break;
        }
        let rs: Vec<Surface> = (0..3)
            .map(|a| Surface::from(box_corner_round(a, radii[a], setbacks[a] * k, 10.0)))
            .collect();
        let rounds: Vec<Round<'_>> = (0..3)
            .map(|a| Round {
                surface: &rs[a],
                along: SurfParamType::U,
                end: setbacks[a] * k,
                corner_above: false,
            })
            .collect();
        match fill_hole(&kernel, &faces, &rounds, 1, 1e-9) {
            Ok(fill) => {
                writeln!(
                    out,
                    "fill k {k:e} degree {} patches {}",
                    fill.degree,
                    fill.patches.len()
                )
                .unwrap();
                for (p, patch) in fill.patches.iter().enumerate() {
                    for i in 0..=4 {
                        for j in 0..=4 {
                            let q = patch
                                .evaluate_point(Point2::new(f64::from(i) / 4.0, f64::from(j) / 4.0))
                                .unwrap();
                            writeln!(out, "pt {p} {i} {j} {:e} {:e} {:e}", q.x, q.y, q.z).unwrap();
                        }
                    }
                }
                for (p, patch) in fill.patches.iter().enumerate() {
                    for (j, c) in patch.canonical().unwrap().control_points.iter().enumerate() {
                        writeln!(out, "cp {p} {j} {:e} {:e} {:e}", c.x, c.y, c.z).unwrap();
                    }
                }
                // the control net's bound, as the fork prints it (no tolerance to tighten it to)
                let worst = containment(&kernel, &fill, &faces, true, f64::INFINITY).unwrap();
                writeln!(out, "containment {worst:e}").unwrap();
            }
            Err(e) => writeln!(out, "fill k {k:e} refused {:?}", e.reason).unwrap(),
        }
    }
    out
}

#[test]
#[ignore = "prints the fills for a local comparison with the fork driver"]
fn dump_box_corners() {
    for (r, s) in [
        ([5.0, 5.0, 5.0], 8.0),
        ([2.0, 3.0, 4.0], 0.0),
        ([1.0, 1.5, 2.0], 0.0),
        ([3.0, 3.0, 3.0], 0.0),
    ] {
        println!("== {r:?} {s}");
        print!("{}", dump(r, s));
    }
}

// ---- the executive: the fork's capi `smlib_blend` / `smlib_blend_setback` on a box ----

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use solidcore::boolean::api_brep::boolean_difference;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::global_solver::SolverOperation;
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::BIG_DOUBLE;
use solidcore::primitive::api_primitives::create_box;
use solidcore::query::api_queries::{get_edges, get_faces};
use solidcore::topology::brep::p5::{stitch_and_orient, StitchAndOrientOptions};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::{edge, EdgeId, VertexId};
use solidcore::{Brep, Kernel};

/// Every fix but `fillet_exact_round_classes`. The pins are
/// the fork's; `fillet_exact_round_classes` carries a solidcore-native change the fork does
/// not have (#2419, WR-669 addendum: a line round's cylinder on its exact spine), which moves
/// the volumes by about 1e-10. `SmFace::SwapUV`'s exact transpose of a swapped face's trims
/// (WR-729, no longer a flag) moves them by at most 6e-12, within [`PIN_TOL`].
fn all_fixes() -> Kernel {
    let mut k = Kernel::default();
    let mut f = UpstreamFixes::default();
    for &name in UpstreamFixes::NAMES {
        if name != "fillet_exact_round_classes" {
            *f.flag_mut(name).unwrap() = true;
        }
    }
    k.fixes = f;
    k
}

fn pick(k: &Kernel, b: &Brep, at: [f64; 3]) -> EdgeId {
    let p = Point3::new(at[0], at[1], at[2]);
    let mut best: Option<(EdgeId, f64)> = None;
    for e in get_edges(b).unwrap() {
        let Some(c) = edge::curve(b, e).unwrap() else {
            continue;
        };
        let ivl = edge::interval(b, e).unwrap();
        let d = c
            .drop_point(
                k,
                &ivl,
                p,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )
            .unwrap();
        if d.success && d.distance < 0.1 && best.is_none_or(|(_, bd)| d.distance < bd) {
            best = Some((e, d.distance));
        }
    }
    best.unwrap().0
}

fn vertex_at(b: &Brep, at: [f64; 3]) -> VertexId {
    let p = Point3::new(at[0], at[1], at[2]);
    b.vertices()
        .ids()
        .find(|&v| b.vertex(v).unwrap().point.distance(p) < 1e-9)
        .unwrap()
}

/// The corner set back: its vertex, setback, ease and whether it is left open.
struct SetbackAsk {
    at: [f64; 3],
    setback: f64,
    ease: f64,
    open: bool,
}

/// What a blend made: the body (when built), the status and the fit.
struct Blended {
    body: Option<Brep>,
    code: i32,
    comment: String,
    fit: f64,
}

/// The fork capi's `smlib_blend_setback` on a box `dims`: the edges at `at` rounded at
/// `radii` (circular, G1, thumbweight 1), the corner `ask` set back and filled.
fn blend_box(
    k: &mut Kernel,
    dims: [f64; 3],
    at: &[[f64; 3]],
    radii: &[f64],
    ask: Option<&SetbackAsk>,
) -> Blended {
    let b = create_box(k, Point3::new(0.0, 0.0, 0.0), dims[0], dims[1], dims[2]).unwrap();
    blend_body(k, b, at, radii, ask)
}

/// The box `[0, 2c]^3` less `[c, 2c]^3` (the fork driver's `NOTCH=c`).
fn notched(k: &mut Kernel, c: f64) -> Brep {
    let part = create_box(k, Point3::new(0.0, 0.0, 0.0), 2.0 * c, 2.0 * c, 2.0 * c).unwrap();
    let cut = create_box(k, Point3::new(c, c, c), c, c, c).unwrap();
    boolean_difference(k, part, cut).unwrap()
}

/// [`blend_box`] on the body `b`.
fn blend_body(
    k: &mut Kernel,
    mut b: Brep,
    at: &[[f64; 3]],
    radii: &[f64],
    ask: Option<&SetbackAsk>,
) -> Blended {
    let edges: Vec<EdgeId> = at.iter().map(|&p| pick(k, &b, p)).collect();
    let xs = vec![FilletSurfaceGeneratorType::Circular; edges.len()];
    let vertex = ask.map(|a| vertex_at(&b, a.at));
    let (ok, code, comment, fit) = {
        let mut s = FilletSession::new(k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(k, &edges, radii, &xs, 1, 1.0)
            .unwrap();
        if let (Some(a), Some(v)) = (ask, vertex) {
            s.add_set_back_vertex(v);
            s.set_set_back_fill(v, a.setback, a.ease, a.open);
        }
        let mut ok = s.create_corners(k, None).is_ok();
        if ok {
            if let (Some(a), Some(v)) = (ask, vertex) {
                for c in s.fillet_corners().unwrap() {
                    if s.corner(c).unwrap().vertex == Some(v) {
                        s.set_corner_setback(c, a.setback).unwrap();
                        s.set_corner_ease(c, a.ease).unwrap();
                    }
                }
            }
            ok = s.do_filleting(k, None).is_ok();
        }
        let info = s.error_info();
        (ok, info.code, info.comment.clone(), s.fit_setback())
    };
    if !ok {
        return Blended {
            body: None,
            code,
            comment,
            fit,
        };
    }
    stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()).unwrap();
    Blended {
        body: Some(b),
        code,
        comment,
        fit,
    }
}

/// `SmApiBrepComputeVolume` at 1e-12, as the fork printed its values.
fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    volume_at(k, b, 1e-12)
}

/// `SmApiBrepComputeVolume` at `accuracy`.
fn volume_at(k: &Kernel, b: &mut Brep, accuracy: f64) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, accuracy, &attrs).unwrap()
}

/// The accuracy the regression cases' volumes are integrated at: at 1e-9 every body here
/// lands within 2.3e-12 (relative) of its value at the fork's 1e-12 (measured), in a
/// twentieth to a fiftieth of the time.
const PIN_ACCURACY: f64 = 1e-9;
/// How close (relative) each volume at [`PIN_ACCURACY`] must be to the fork's printed one:
/// forty times the integration's own spread above, and far below what a different fill,
/// setback or scale moves (the flag alone moves these by 1.2e-5 to 1.5e-3).
const PIN_TOL: f64 = 1e-10;

/// Faces, edges and vertices of `b`.
fn counts(b: &Brep) -> (usize, usize, usize) {
    let edges = get_edges(b).unwrap();
    (
        get_faces(b).unwrap().len(),
        edges.len(),
        b.vertices().ids().count(),
    )
}

/// Kernel settings for diagnostic dumps.
fn dump_kernel(exact_classes: bool) -> Kernel {
    let mut k = all_fixes();
    k.fixes.fillet_exact_round_classes = exact_classes;
    k
}

fn dump_blend(
    dims: [f64; 3],
    at: &[[f64; 3]],
    radii: &[f64],
    ask: Option<&SetbackAsk>,
    exact_classes: bool,
) -> String {
    let mut k = dump_kernel(exact_classes);
    let r = blend_box(&mut k, dims, at, radii, ask);
    dump_blended(k, r)
}

fn dump_blended(mut k: Kernel, mut r: Blended) -> String {
    use std::fmt::Write;
    let mut out = format!("code {} fit {:e} comment {}\n", r.code, r.fit, r.comment);
    if let Some(b) = r.body.as_mut() {
        let lines = check_brep(&mut k, b, CheckLevel::Level2).unwrap().lines();
        let v = volume(&k, b);
        let (f, e, n) = counts(b);
        writeln!(
            out,
            "check {lines:?} volume {v:.15e} faces {f} edges {e} vertices {n}"
        )
        .unwrap();
        for vid in b.vertices().ids() {
            let p = b.vertex(vid).unwrap().point;
            writeln!(out, "v {:e} {:e} {:e}", p.x, p.y, p.z).unwrap();
        }
    }
    out
}

#[test]
#[ignore = "prints the blends for a local comparison with the fork driver"]
fn dump_blends() {
    // Match #2491's fork-parity profile; the exact-spine redesign is not in this fork.
    dump_blend_matrix(false);
}

/// Isolate the class-dependent cylinder construction for the same thirteen inputs.
/// This enables the solidcore-native exact spine, outside #2491's fork-parity profile.
#[test]
#[ignore = "diagnostic only: exact-spine construction is outside the fork-parity profile"]
fn diagnose_class_dependent_executive() {
    dump_blend_matrix(true);
}

fn dump_blend_matrix(exact_classes: bool) {
    print!(
        "{}",
        dump_blend(
            [40.0, 30.0, 20.0],
            &UNEQUAL_AT,
            &[2.0, 3.0, 4.0],
            None,
            exact_classes
        )
    );
    for (sb, ease) in [(8.0, 0.0), (20.0, 0.0), (0.0, 0.0), (5.0, 0.0), (8.0, 2.0)] {
        println!("== setback {sb} ease {ease}");
        print!(
            "{}",
            dump_blend(
                [60.0, 40.0, 20.0],
                &ASKED_AT,
                &[5.0; 3],
                Some(&asked(sb, ease)),
                exact_classes
            )
        );
    }
    for sb in [4.25, 4.5, 4.6, 4.7175] {
        println!("== short {sb}");
        print!(
            "{}",
            dump_blend(
                [20.0; 3],
                &SHORT_AT,
                &[2.0, 3.0, 4.0],
                Some(&short(sb)),
                exact_classes
            )
        );
    }
    println!("== shrink");
    print!(
        "{}",
        dump_blend(
            [20.0, 20.0, 5.5],
            &SHRINK_AT,
            &[2.0, 3.0, 4.0],
            None,
            exact_classes
        )
    );
    println!("== concave");
    let mut k = dump_kernel(exact_classes);
    let b = notched(&mut k, 10.0);
    let r = blend_body(&mut k, b, &CONCAVE_AT, &[1.0, 1.5, 2.0], None);
    print!("{}", dump_blended(k, r));
    println!("== unequal dependency box");
    print!(
        "{}",
        dump_blend(
            [20.0; 3],
            &[[10.0, 0.0, 20.0], [20.0, 10.0, 20.0], [20.0, 0.0, 10.0]],
            &[2.0, 2.0, 3.0],
            None,
            exact_classes
        )
    );
}

// ---- regression cases: the fork's capi setback cases, run through the executive ----
//
// Each value is the fork's own (b5bb747 initially, 20b1c01 after #2344(a), run through
// `SmFilletExecutive` as these build the body): its status and comment, `GetFitSetBack`,
// face, edge and vertex counts, `SmApiBrepComputeVolume` at 1e-12 (printed to 15
// digits) and every vertex, which the port matched bit for bit. The volumes are checked at
// `PIN_ACCURACY`, to `PIN_TOL`.

/// The edges at the box corner (40, 30, 20) of a 40 x 30 x 20 box.
const UNEQUAL_AT: [[f64; 3]; 3] = [[20.0, 30.0, 20.0], [40.0, 15.0, 20.0], [40.0, 30.0, 10.0]];
/// The edges at the corner (60, 40, 20) of a 60 x 40 x 20 box.
const ASKED_AT: [[f64; 3]; 3] = [[30.0, 40.0, 20.0], [60.0, 20.0, 20.0], [60.0, 40.0, 10.0]];
/// The edges at the origin of the box `[0, 20]^3`.
const SHORT_AT: [[f64; 3]; 3] = [[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]];
/// The edges at the origin of the box `[0, 20]^2 x [0, 5.5]`.
const SHRINK_AT: [[f64; 3]; 3] = [[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 2.75]];
/// The notch's three concave edges at (10, 10, 10).
const CONCAVE_AT: [[f64; 3]; 3] = [[15.0, 10.0, 10.0], [10.0, 15.0, 10.0], [10.0, 10.0, 15.0]];

fn asked(setback: f64, ease: f64) -> SetbackAsk {
    SetbackAsk {
        at: [60.0, 40.0, 20.0],
        setback,
        ease,
        open: false,
    }
}

fn short(setback: f64) -> SetbackAsk {
    SetbackAsk {
        at: [0.0; 3],
        setback,
        ease: 0.0,
        open: false,
    }
}

/// A built blend: sound (no check lines), its counts and its volume to the fork's printed
/// value within [`PIN_TOL`]; the thousandth-search cases are compared by the native
/// executive gate.
fn built(k: &mut Kernel, r: Blended, counts_want: (usize, usize, usize), volume_want: f64) -> Brep {
    assert_eq!(r.code, 0, "{}", r.comment);
    let mut b = r.body.expect("a body");
    let lines = check_brep(k, &mut b, CheckLevel::Level2).unwrap().lines();
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(counts(&b), counts_want);
    let v = volume_at(k, &mut b, PIN_ACCURACY);
    println!("  volume {v:.17e}");
    assert!(
        (v - volume_want).abs() <= PIN_TOL * volume_want,
        "{v} against {volume_want}"
    );
    b
}

fn has_vertex(b: &Brep, p: [f64; 3]) -> bool {
    let p = Point3::new(p[0], p[1], p[2]);
    b.vertices()
        .ids()
        .any(|v| b.vertex(v).unwrap().point.distance(p) <= 1e-9)
}

/// Rounds r 2, 3 and 4 at a box corner (the capi's `scenario_three_unequal_rounds_at_a_corner`):
/// no ball touches all three, so the corner is the Setback, its rule's setbacks grown to the
/// least scale whose G1 fill is certified convex.
#[test]
fn three_unequal_rounds_are_the_certified_setback_fill() {
    let mut k = all_fixes();
    let r = blend_box(
        &mut k,
        [40.0, 30.0, 20.0],
        &UNEQUAL_AT,
        &[2.0, 3.0, 4.0],
        None,
    );
    // Local native executive: 23841.674295048841; also agrees with the handoff to 1e-9.
    let mut b = built(&mut k, r, (15, 36, 23), 23841.67429504884);
    let v = volume_at(&k, &mut b, PIN_ACCURACY);
    assert!((v - 23841.674296328).abs() <= 1e-9 * v.abs().max(23841.674296328));
}

/// Three rounds r 5 at a box corner set back 8 on request (`SetSetBackFill`): the Setback's
/// three rounds end at 8 along their edges, r from them; filled, 6 patches.
#[test]
fn asked_setback_is_the_setback_fill() {
    let mut k = all_fixes();
    let r = blend_box(
        &mut k,
        [60.0, 40.0, 20.0],
        &ASKED_AT,
        &[5.0; 3],
        Some(&asked(8.0, 0.0)),
    );
    let b = built(&mut k, r, (15, 36, 23), 47369.8443840603);
    for p in [
        [52.0, 40.0, 15.0],
        [52.0, 35.0, 20.0],
        [55.0, 32.0, 20.0],
        [60.0, 32.0, 15.0],
        [60.0, 35.0, 12.0],
        [55.0, 40.0, 12.0],
    ] {
        assert!(has_vertex(&b, p), "no end-section vertex at {p:?}");
    }
}

/// The same corner eased over 2 before its setback of 8.
#[test]
fn eased_asked_setback_is_the_setback_fill() {
    let ask = asked(8.0, 2.0);
    let mut k = all_fixes();
    let r = blend_box(&mut k, [60.0, 40.0, 20.0], &ASKED_AT, &[5.0; 3], Some(&ask));
    // The fork printed 47413.5259896674; `brep_volume` closing the tolerant edges' gaps
    // (#16735) moved it by 9.6e-5, within the old integrator's leak bound (MEASURED).
    let mut b = built(&mut k, r, (15, 36, 23), 47413.52608616617);
    volume_leak::assert_moved_by_the_old_leak(
        &k,
        &mut b,
        47413.5259896674,
        47413.52608616617,
        PIN_ACCURACY,
    );
}

/// A setback asked for that does not fit on the corner's edges (20, the upright edge's
/// length) is refused by the overlap check (#3145; at this Setback once the far corners are
/// placed, #13649) before its fill is built, naming the setback that fits (20 less a thousand of the edge's tolerances); one that stops short of
/// where the rails cross (0), or that ends at their crossing (5: the rails would cross at
/// their ends, with no corner region between them), is refused as not reaching past it (the
/// fork's `SM_FILERR_CORNER_UNSUPPORTED`, this port's 9).
#[test]
fn asked_setback_that_does_not_fit_is_refused() {
    let mut k = all_fixes();
    let r = blend_box(
        &mut k,
        [60.0, 40.0, 20.0],
        &ASKED_AT,
        &[5.0; 3],
        Some(&asked(20.0, 0.0)),
    );
    assert!(r.body.is_none());
    assert_eq!(r.code, 8);
    assert!(
        r.comment.starts_with(
            "Fillet Error: a setback of 20 reaches past an edge at its corner, or the far end's claim on it: a setback of at most 19.99"
        ) && r.comment.ends_with(" fits"),
        "{}",
        r.comment
    );
    assert!(r.fit < 0.0);
    let r = blend_box(
        &mut k,
        [60.0, 40.0, 20.0],
        &ASKED_AT,
        &[5.0; 3],
        Some(&asked(0.0, 0.0)),
    );
    assert_eq!(r.code, 9);
    assert_eq!(r.comment, "Fillet Error: a setback of 0 does not reach past where the rails of the rounds beside an edge cross it, 5 from the vertex");
    let r = blend_box(
        &mut k,
        [60.0, 40.0, 20.0],
        &ASKED_AT,
        &[5.0; 3],
        Some(&asked(5.0, 0.0)),
    );
    assert_eq!(r.code, 9);
    assert_eq!(r.comment, "Fillet Error: a setback of 5 does not reach past where the rails of the rounds beside an edge cross it, 5 from the vertex");
}

/// Rounds r 2, 3, 4 at a corner set back 4.25 on request: past the rails' crossings but too
/// short for a certified convex fill, so refused as no room, `GetFitSetBack` naming the
/// setback that builds (the certifying thousandth whose predecessor fails); at that setback it builds.
#[test]
fn asked_setback_too_short_names_what_builds() {
    let mut k = all_fixes();
    let r = blend_box(
        &mut k,
        [20.0; 3],
        &SHORT_AT,
        &[2.0, 3.0, 4.0],
        Some(&short(4.25)),
    );
    assert!(r.body.is_none());
    assert_eq!(r.code, 8);
    assert_eq!(r.fit.to_bits(), 4.7175f64.to_bits(), "{}", r.fit);
    assert_eq!(r.comment, "Fillet Error: a setback of 4.25 is too short for the setback corner's fill to stay convex: a setback of 4.7175 builds it");
    let r = blend_box(
        &mut k,
        [20.0; 3],
        &SHORT_AT,
        &[2.0, 3.0, 4.0],
        Some(&short(r.fit)),
    );
    // Native executive at the new fit: 7879.3005740352419.
    built(&mut k, r, (15, 36, 23), 7879.300574035242);
}

/// The rule's setback of the upright edge (6) is longer than the edge (5.5): it shrinks to
/// the edge's room less a quarter of its radius, the others growing to a certified fill
/// (the capi's `setback_default_shrinks_to_fit`).
#[test]
fn default_setback_shrinks_to_fit() {
    let mut k = all_fixes();
    let r = blend_box(
        &mut k,
        [20.0, 20.0, 5.5],
        &SHRINK_AT,
        &[2.0, 3.0, 4.0],
        None,
    );
    // Native executive with the upright held at its room: 2128.9749176154519.
    let b = built(&mut k, r, (15, 36, 23), 2128.9749176154523);
    // the upright round's end section at 4.5, r 4 from its edge on each face
    assert!(has_vertex(&b, [4.0, 0.0, 4.5]) && has_vertex(&b, [0.0, 4.0, 4.5]));
}

/// The reentrant corner of a notched box, its three concave edges rounded r 1, 1.5 and 2:
/// a concave Setback, 18 faces (the capi's `setback_concave_corner_rounds`).
#[test]
fn concave_corner_is_the_setback_fill() {
    let mut k = all_fixes();
    let b = notched(&mut k, 10.0);
    let r = blend_body(&mut k, b, &CONCAVE_AT, &[1.0, 1.5, 2.0], None);
    // Native executive at the new scale: 7015.230424090797.
    built(&mut k, r, (18, 45, 29), 7015.230424090796);
}

/// [`blend_box`] with the setback `ask` set on the made corner only (`add_set_back_vertex`,
/// then `set_corner_setback` and `set_corner_ease` once the corners are made: the door
/// SolidCraft and `solidcore-ops` use), no fill asked (`set_set_back_fill`).
fn blend_box_on_corner(
    k: &mut Kernel,
    dims: [f64; 3],
    at: &[[f64; 3]],
    radii: &[f64],
    ask: &SetbackAsk,
) -> Blended {
    let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), dims[0], dims[1], dims[2]).unwrap();
    let edges: Vec<EdgeId> = at.iter().map(|&p| pick(k, &b, p)).collect();
    let xs = vec![FilletSurfaceGeneratorType::Circular; edges.len()];
    let v = vertex_at(&b, ask.at);
    let (ok, code, comment, fit) = {
        let mut s = FilletSession::new(k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(k, &edges, radii, &xs, 1, 1.0)
            .unwrap();
        s.add_set_back_vertex(v);
        s.create_corners(k, None).unwrap();
        let mut set = 0;
        for c in s.fillet_corners().unwrap() {
            if s.corner(c).unwrap().vertex == Some(v) {
                // unequal rounds: the Setback already, before any setback is set on it
                assert!(s
                    .corner(c)
                    .unwrap()
                    .blend
                    .is_some_and(solidcore::blend::blend_corner::BlendCorner::is_setback));
                s.set_corner_setback(c, ask.setback).unwrap();
                s.set_corner_ease(c, ask.ease).unwrap();
                set += 1;
            }
        }
        assert_eq!(set, 1);
        let ok = s.do_filleting(k, None).is_ok();
        let info = s.error_info();
        (ok, info.code, info.comment.clone(), s.fit_setback())
    };
    if !ok {
        return Blended {
            body: None,
            code,
            comment,
            fit,
        };
    }
    stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()).unwrap();
    Blended {
        body: Some(b),
        code,
        comment,
        fit,
    }
}

/// #16408: rounds r 2, 3, 4 at a corner, which is the Setback by the rule (no ball touches
/// all three), with a setback set on the made corner, not asked as a fill. Before, the
/// Setback read only the asked fills, so it built the rule's setbacks and dropped the one
/// set. Now it is the setback asked: 4.25, too short for a certified convex fill, is refused
/// naming 4.7175, as through the fill's door (`asked_setback_too_short_names_what_builds`);
/// 4.7175 builds the fill door's body, to its volume; and eased (setback 8 over an ease of
/// 2, an order-2 fill) it builds the fill door's body too, sound, to the same volume.
#[test]
fn a_setback_set_on_a_corner_already_the_setback_builds_as_asked() {
    let mut k = all_fixes();
    let r = blend_box_on_corner(&mut k, [20.0; 3], &SHORT_AT, &[2.0, 3.0, 4.0], &short(4.25));
    assert!(r.body.is_none());
    assert_eq!(r.code, 8);
    assert_eq!(r.fit.to_bits(), 4.7175f64.to_bits(), "{}", r.fit);
    assert_eq!(r.comment, "Fillet Error: a setback of 4.25 is too short for the setback corner's fill to stay convex: a setback of 4.7175 builds it");
    let r = blend_box_on_corner(
        &mut k,
        [20.0; 3],
        &SHORT_AT,
        &[2.0, 3.0, 4.0],
        &short(r.fit),
    );
    built(&mut k, r, (15, 36, 23), 7879.300574035242);

    let eased = SetbackAsk {
        ease: 2.0,
        ..short(8.0)
    };
    let mut through_fill = {
        let r = blend_box(&mut k, [20.0; 3], &SHORT_AT, &[2.0, 3.0, 4.0], Some(&eased));
        assert_eq!(r.code, 0, "{}", r.comment);
        let mut b = r.body.unwrap();
        let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
            .unwrap()
            .lines();
        assert!(lines.is_empty(), "{lines:?}");
        b
    };
    let want = volume_at(&k, &mut through_fill, PIN_ACCURACY);
    let r = blend_box_on_corner(&mut k, [20.0; 3], &SHORT_AT, &[2.0, 3.0, 4.0], &eased);
    built(&mut k, r, counts(&through_fill), want);
}

/// #16408 (review of #20697): eased setbacks of 6 over 1 and of 6 over 0.5 at the corner of
/// [`a_setback_set_on_a_corner_already_the_setback_builds_as_asked`]. The G2 fill's interior
/// map at its least degree left a setback patch whose control net turns back, and was taken:
/// through the fill's door that body failed `check_brep` (`SmBSplineSurface` test #5), and
/// through the corner's door, once the setback set there was read, the same body. A net that
/// turns back is now not taken and the next degree is: both doors build one body, sound (no
/// check lines), the corner's to the fill's counts and volume (measured on the fill's door).
#[test]
fn an_eased_setback_whose_least_degree_net_turns_back_builds_sound() {
    let mut k = all_fixes();
    for ease in [1.0, 0.5] {
        let eased = SetbackAsk { ease, ..short(6.0) };
        let mut through_fill = {
            let r = blend_box(&mut k, [20.0; 3], &SHORT_AT, &[2.0, 3.0, 4.0], Some(&eased));
            assert_eq!(r.code, 0, "{}", r.comment);
            let mut b = r.body.unwrap();
            let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
                .unwrap()
                .lines();
            assert!(lines.is_empty(), "ease {ease}: {lines:?}");
            b
        };
        let want = volume_at(&k, &mut through_fill, PIN_ACCURACY);
        let r = blend_box_on_corner(&mut k, [20.0; 3], &SHORT_AT, &[2.0, 3.0, 4.0], &eased);
        built(&mut k, r, counts(&through_fill), want);
    }
}

//! Regression test for WR-570 (the fork's tangency-labs/smlib@b7ec55b, capi test
//! `knife_edge_rounds`): a knife edge (a cusp, two faces tangent along the edge that
//! fold back on each other) rounds to the ball touching both faces back from it.
//!
//! The part is a 62 1/6 x 21 plate whose corner is cut by a circle of radius 21 about
//! (TIP, -21), extruded 10: the arc wall meets the back face y = 0 tangentially at
//! x = TIP. Upstream `SmEdge::GetBlendEdgeuse` takes that edge for a smooth one and
//! the round fails. With `fillet_knife_edge_rounds` the ball of radius r, 2r wide,
//! touches the back face sqrt(4 R r) back from the tip and takes off the
//! quadrilateral tip / wall centre / ball centre / back contact, less the wall's
//! sector and the ball's, all the way up. The mirrored part (its edge uses reversed)
//! rounds the same. The volume is asserted to 1e-9 relative, as the fork asserts it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use std::f64::consts::PI;

use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_curves::{create_arc, create_line_segment};
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::edge;
use solidcore::topology::edgeuse::p1::{faceuse, mate, radial, shell};
use solidcore::topology::edgeuse::p2::{is_convex_radial_sector, CuspScope};
use solidcore::topology::EdgeId;
use solidcore::{Brep, Kernel};

const R: f64 = 21.0;
const TIP: f64 = 62.0 + 1.0 / 6.0;
const H: f64 = 10.0;

fn line(a: (f64, f64), b: (f64, f64)) -> Curve {
    Curve::from(create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap())
}

/// The knife-edge part, its tip at x = `s * TIP` (`s` = 1, or -1 for the mirror image),
/// the profile chained head to tail.
fn part(k: &mut Kernel, s: f64) -> Brep {
    let curves = if s > 0.0 {
        vec![
            line((0.0, 0.0), (TIP, 0.0)),
            // (TIP, 0) to (TIP - R, -R)
            Curve::from(create_arc(Vec3::new(TIP, -R, 0.0), R, 90.0, 180.0).unwrap()),
            line((TIP - R, -R), (0.0, -R)),
            line((0.0, -R), (0.0, 0.0)),
        ]
    } else {
        vec![
            line((0.0, 0.0), (0.0, -R)),
            line((0.0, -R), (-TIP + R, -R)),
            // (-TIP + R, -R) to (-TIP, 0)
            Curve::from(create_arc(Vec3::new(-TIP, -R, 0.0), R, 0.0, 90.0).unwrap()),
            line((-TIP, 0.0), (0.0, 0.0)),
        ]
    };
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_taper_extrude(k, &refs, H, 0.0, 3, false).unwrap()
}

/// `SmApiBrepComputeVolume` at an integration accuracy well below the 1e-9 the volume
/// is checked to.
fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-11, &attrs).unwrap()
}

/// The knife edge: the vertical edge at (`s * TIP`, 0).
fn knife_edge(k: &Kernel, b: &Brep, s: f64) -> EdgeId {
    let at_tip = |p: Point3| (p.x - s * TIP).abs() < 1e-6 && p.y.abs() < 1e-6;
    b.edge_list()
        .iter()
        .copied()
        .find(|&e| {
            let curve = edge::curve(b, e).unwrap().unwrap();
            let ivl = edge::interval(b, e).unwrap();
            let p = curve.evaluate_point(k, ivl.min()).unwrap();
            let q = curve.evaluate_point(k, ivl.max()).unwrap();
            at_tip(p) && at_tip(q) && (p.z - q.z).abs() > H / 2.0
        })
        .expect("the knife edge")
}

/// The volume the round of radius `r` takes off.
fn removed(r: f64) -> f64 {
    let beta = det::acos((R - r) / (R + r));
    let ox = TIP - (4.0 * R * r).sqrt();
    let quad = 0.5 * (TIP - ox) * (R + r);
    (quad - 0.5 * R * R * beta - 0.5 * r * r * (PI - beta)) * H
}

/// The knife edge of the part (mirrored when `s` is -1) rounded `r`: its face count and
/// volume, or the round's failure.
fn round(knife_edges: bool, s: f64, r: f64) -> solidcore::Result<(usize, f64, bool)> {
    let mut k = Kernel::default();
    k.fixes.fillet_knife_edge_rounds = knife_edges;
    let mut b = part(&mut k, s);
    let e = knife_edge(&k, &b, s);
    fillet_edges(&mut k, &mut b, &[e], r, 1, 1, 1.0)?;
    let faces = b.face_list().len();
    let manifold = is_manifold_solid(&b).unwrap();
    Ok((faces, volume(&k, &mut b), manifold))
}

#[test]
fn wr_570_knife_edge_rounds_to_the_ball_back_from_it() {
    let before = (TIP - R) * R * H + R * R * (1.0 - PI / 4.0) * H;
    for r in [0.5, 2.0, 5.0] {
        for s in [1.0, -1.0] {
            let (faces, v, manifold) = round(true, s, r)
                .unwrap_or_else(|e| panic!("r {r}, side {s}: the round failed: {e:?}"));
            let want = before - removed(r);
            assert_eq!(faces, 7, "r {r}, side {s}: faces");
            assert!(manifold, "r {r}, side {s}: not a manifold solid");
            assert!(
                (v - want).abs() <= 1e-9 * want,
                "r {r}, side {s}: volume {v}, expected {want}"
            );
        }
    }
}

/// Without the opt-in the knife edge is taken for a smooth one, as upstream does.
#[test]
fn wr_570_without_the_opt_in_the_knife_edge_is_refused() {
    for s in [1.0, -1.0] {
        assert!(round(false, s, 2.0).is_err(), "side {s}");
    }
}

/// A plate with a concave knife edge at `(0, R)` (mirrored in `x` when `s < 0`): a straight
/// wall along `y = R` meets a convex circular boss of radius `R` centred at `(0, 0)`
/// tangentially on the air side, so a concave fillet of radius `r` adds material into the
/// 0-degree air cusp.
fn concave_part(k: &mut Kernel, s: f64) -> Brep {
    let w = 25.0;
    let top = R + 10.0;
    let curves = if s > 0.0 {
        vec![
            line((-w, R), (0.0, R)),
            // (0, R) CCW 270 deg around origin to (R, 0)
            Curve::from(create_arc(Vec3::ZERO, R, 90.0, 360.0).unwrap()),
            line((R, 0.0), (R, top)),
            line((R, top), (-w, top)),
            line((-w, top), (-w, R)),
        ]
    } else {
        vec![
            line((w, R), (w, top)),
            line((w, top), (-R, top)),
            line((-R, top), (-R, 0.0)),
            // (-R, 0) CCW 270 deg around origin to (0, R)
            Curve::from(create_arc(Vec3::ZERO, R, -180.0, 90.0).unwrap()),
            line((0.0, R), (w, R)),
        ]
    };
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_taper_extrude(k, &refs, H, 0.0, 3, false).unwrap()
}

/// The vertical concave knife edge at `(0, R)`.
fn concave_knife_edge(k: &Kernel, b: &Brep) -> EdgeId {
    let at_tip = |p: Point3| p.x.abs() < 1e-6 && (p.y - R).abs() < 1e-6;
    b.edge_list()
        .iter()
        .copied()
        .find(|&e| {
            let curve = edge::curve(b, e).unwrap().unwrap();
            let ivl = edge::interval(b, e).unwrap();
            let p = curve.evaluate_point(k, ivl.min()).unwrap();
            let q = curve.evaluate_point(k, ivl.max()).unwrap();
            at_tip(p) && at_tip(q) && (p.z - q.z).abs() > H / 2.0
        })
        .expect("the concave knife edge")
}

#[test]
fn concave_knife_edge_rounds_into_the_air_cusp() {
    let w = 25.0;
    let top = R + 10.0;
    let before = ((w + R) * (top - R) + R * R + 0.75 * PI * R * R) * H;
    for r in [0.5, 1.0, 2.0] {
        for s in [1.0, -1.0] {
            let mut k = Kernel::default();
            k.fixes.fillet_knife_edge_rounds = true;
            let mut b = concave_part(&mut k, s);
            let e = concave_knife_edge(&k, &b);
            fillet_edges(&mut k, &mut b, &[e], r, 1, 1, 1.0).unwrap_or_else(|err| {
                panic!("r {r}, side {s}: concave knife fillet failed: {err:?}")
            });
            let faces = b.face_list().len();
            let manifold = is_manifold_solid(&b).unwrap();
            let v = volume(&k, &mut b);
            let want = before + removed(r);
            assert_eq!(faces, 8, "r {r}, side {s}: faces");
            assert!(manifold, "r {r}, side {s}: not a manifold solid");
            assert!(
                (v - want).abs() <= 1e-9 * want,
                "r {r}, side {s}: volume {v}, expected {want}"
            );
        }
    }
}

/// The volume the round of radius `r` adds to (or takes off from) a 0-degree tangent cusp
/// between a plane and a cylinder of radius `rad`.
fn plane_cylinder_cusp_volume(rad: f64, r: f64) -> f64 {
    let beta = det::acos((rad - r) / (rad + r));
    let dx = (4.0 * rad * r).sqrt();
    let quad = 0.5 * dx * (rad + r);
    (quad - 0.5 * rad * rad * beta - 0.5 * r * r * (PI - beta)) * H
}

/// Find the vertical edge at `(x, y)` spanning height `H`.
fn vertical_edge_at(k: &Kernel, b: &Brep, x: f64, y: f64) -> EdgeId {
    let at_xy = |p: Point3| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6;
    b.edge_list()
        .iter()
        .copied()
        .find(|&e| {
            let curve = edge::curve(b, e).unwrap().unwrap();
            let ivl = edge::interval(b, e).unwrap();
            let p = curve.evaluate_point(k, ivl.min()).unwrap();
            let q = curve.evaluate_point(k, ivl.max()).unwrap();
            at_xy(p) && at_xy(q) && (p.z - q.z).abs() > H / 2.0
        })
        .unwrap_or_else(|| panic!("vertical edge at ({x}, {y})"))
}

/// Find a loop edge use on `e` belonging to the non-void (material) region.
fn material_edgeuse(b: &Brep, e: EdgeId) -> solidcore::topology::EdgeuseId {
    let primary = edge::primary_edgeuse(b, e).unwrap().unwrap();
    let mut eu = primary;
    loop {
        if let Some(fu) = faceuse(b, eu).unwrap() {
            if let Some(sh) = shell(b, eu).unwrap() {
                let reg = b.shell(sh).unwrap().region;
                let is_void = reg.is_some_and(|r| b.region(r).unwrap().is_void != 0);
                let _ = fu;
                if !is_void {
                    return eu;
                }
            }
        }
        eu = radial(b, eu).unwrap().unwrap();
        let m = mate(b, eu).unwrap().unwrap();
        if m == primary {
            break;
        }
        eu = m;
    }
    panic!("no material edgeuse on {e:?}")
}

/// `is_convex_radial_sector` distinguishes concave knife edges (`true` on material,
/// `false` on void) from convex knife edges (`false` on material, `true` on void), while
/// leaving smooth 180-degree tangent edges as `false` on both sides. It does so only in a blend of
/// a concave knife edge (`CuspScope`): before and after one, a knife edge is `false` on both sides.
#[test]
fn is_convex_radial_sector_classifies_concave_convex_and_smooth_tangent_edges() {
    let mut k = Kernel::default();

    // 1. Concave knife edge (material wedge = 360 deg, air cusp = 0 deg).
    let mut b_concave = concave_part(&mut k, 1.0);
    let e_concave = concave_knife_edge(&k, &b_concave);
    let mat_concave = material_edgeuse(&b_concave, e_concave);
    let void_concave = mate(&b_concave, mat_concave).unwrap().unwrap();
    assert!(!is_convex_radial_sector(&k, &mut b_concave, mat_concave, 5, false, 0.0).unwrap());
    let cusps = CuspScope::new(&k);
    assert!(is_convex_radial_sector(&k, &mut b_concave, mat_concave, 5, false, 0.0).unwrap());
    assert!(!is_convex_radial_sector(&k, &mut b_concave, void_concave, 5, false, 0.0).unwrap());

    // 2. Convex knife edge (material wedge = 0 deg, air = 360 deg).
    let mut b_convex = part(&mut k, 1.0);
    let e_convex = knife_edge(&k, &b_convex, 1.0);
    let mat_convex = material_edgeuse(&b_convex, e_convex);
    let void_convex = mate(&b_convex, mat_convex).unwrap().unwrap();
    assert!(!is_convex_radial_sector(&k, &mut b_convex, mat_convex, 5, false, 0.0).unwrap());
    assert!(is_convex_radial_sector(&k, &mut b_convex, void_convex, 5, false, 0.0).unwrap());

    // 3. Smooth 180-degree tangent edge (stadium profile: line tangent to semicircle).
    let r = 10.0;
    let stadium_curves = [
        line((0.0, -r), (20.0, -r)),
        Curve::from(create_arc(Vec3::new(20.0, 0.0, 0.0), r, -90.0, 90.0).unwrap()),
        line((20.0, r), (0.0, r)),
        Curve::from(create_arc(Vec3::new(0.0, 0.0, 0.0), r, 90.0, 270.0).unwrap()),
    ];
    let refs: Vec<Option<&Curve>> = stadium_curves.iter().map(Some).collect();
    let mut b_smooth = create_taper_extrude(&mut k, &refs, H, 0.0, 3, false).unwrap();
    let e_smooth = vertical_edge_at(&k, &b_smooth, 20.0, r);
    let mat_smooth = material_edgeuse(&b_smooth, e_smooth);
    let void_smooth = mate(&b_smooth, mat_smooth).unwrap().unwrap();
    assert!(!is_convex_radial_sector(&k, &mut b_smooth, mat_smooth, 5, false, 0.0).unwrap());
    assert!(!is_convex_radial_sector(&k, &mut b_smooth, void_smooth, 5, false, 0.0).unwrap());

    drop(cusps);
    assert!(!is_convex_radial_sector(&k, &mut b_concave, mat_concave, 5, false, 0.0).unwrap());
}

/// Two symmetric concave knife edges where parallel straight walls of length `l` meet a
/// protruding circular boss of radius `rad` tangentially on both sides: rounding both in
/// one call adds `2 * plane_cylinder_cusp_volume(rad, r)` up to the wall's room, and an
/// oversized radius whose contact `sqrt(4 * rad * r)` runs past `l` is refused cleanly.
#[test]
fn two_symmetric_concave_knife_edges_round_together() {
    let rad = 13.0;
    let l = 8.0;
    let w = 20.0;
    let x_back = 25.0;
    let before = (x_back * 2.0 * w + 2.0 * l * (w - rad) + 0.5 * PI * rad * rad) * H;

    let build = |k: &mut Kernel| -> Brep {
        let curves = [
            line((-l, rad), (0.0, rad)),
            Curve::from(create_arc(Vec3::ZERO, rad, 90.0, 270.0).unwrap()),
            line((0.0, -rad), (-l, -rad)),
            line((-l, -rad), (-l, -w)),
            line((-l, -w), (x_back, -w)),
            line((x_back, -w), (x_back, w)),
            line((x_back, w), (-l, w)),
            line((-l, w), (-l, rad)),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, H, 0.0, 3, false).unwrap()
    };

    for r in [0.25, 0.5, 1.0] {
        let mut k = Kernel::default();
        k.fixes.fillet_knife_edge_rounds = true;
        let mut b = build(&mut k);
        let e_top = vertical_edge_at(&k, &b, 0.0, rad);
        let e_bot = vertical_edge_at(&k, &b, 0.0, -rad);
        fillet_edges(&mut k, &mut b, &[e_top, e_bot], r, 1, 1, 1.0)
            .unwrap_or_else(|err| panic!("r {r}: symmetric concave knife fillet failed: {err:?}"));
        let faces = b.face_list().len();
        let manifold = is_manifold_solid(&b).unwrap();
        let v = volume(&k, &mut b);
        let want = before + 2.0 * plane_cylinder_cusp_volume(rad, r);
        assert_eq!(faces, 12, "r {r}: faces");
        assert!(manifold, "r {r}: not a manifold solid");
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "r {r}: volume {v}, expected {want}"
        );
    }

    // Contact distance along the straight wall is sqrt(4 * 13 * 1.5) = 8.832 > l = 8.0.
    let mut k = Kernel::default();
    k.fixes.fillet_knife_edge_rounds = true;
    let mut b = build(&mut k);
    let e_top = vertical_edge_at(&k, &b, 0.0, rad);
    let e_bot = vertical_edge_at(&k, &b, 0.0, -rad);
    assert!(fillet_edges(&mut k, &mut b, &[e_top, e_bot], 1.5, 1, 1, 1.0).is_err());
}

/// Curved-on-curved concave knife edge: two equal convex cylindrical bosses of radius
/// `rad` meeting tangentially at the origin, extruded `H`.
#[test]
fn two_tangent_cylinders_concave_knife_edge_rounds() {
    let rad = 13.0;
    let x_back = 25.0;
    // Two left-facing semicircles centred at (0, +rad) and (0, -rad), backed by a
    // rectangle [0, x_back] x [-2*rad, 2*rad].
    let before = (x_back * 4.0 * rad + PI * rad * rad) * H;

    let added = |r: f64| -> f64 {
        let d = (2.0 * rad * r + r * r).sqrt();
        let alpha = det::acos(rad / (rad + r));
        (rad * d - rad * rad * alpha - 0.5 * r * r * (PI - 2.0 * alpha)) * H
    };

    for r in [0.5, 1.0, 2.0] {
        let mut k = Kernel::default();
        k.fixes.fillet_knife_edge_rounds = true;
        let curves = [
            Curve::from(create_arc(Vec3::new(0.0, rad, 0.0), rad, 90.0, 270.0).unwrap()),
            Curve::from(create_arc(Vec3::new(0.0, -rad, 0.0), rad, 90.0, 270.0).unwrap()),
            line((0.0, -2.0 * rad), (x_back, -2.0 * rad)),
            line((x_back, -2.0 * rad), (x_back, 2.0 * rad)),
            line((x_back, 2.0 * rad), (0.0, 2.0 * rad)),
        ];
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let mut b = create_taper_extrude(&mut k, &refs, H, 0.0, 3, false).unwrap();
        let e = vertical_edge_at(&k, &b, 0.0, 0.0);
        fillet_edges(&mut k, &mut b, &[e], r, 1, 1, 1.0)
            .unwrap_or_else(|err| panic!("r {r}: tangent-cylinder concave fillet failed: {err:?}"));
        let faces = b.face_list().len();
        let manifold = is_manifold_solid(&b).unwrap();
        let v = volume(&k, &mut b);
        let want = before + added(r);
        assert_eq!(faces, 8, "r {r}: faces");
        assert!(manifold, "r {r}: not a manifold solid");
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "r {r}: volume {v}, expected {want}"
        );
    }
}

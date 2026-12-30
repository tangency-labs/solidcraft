use scx_surface::Surface;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::Vec3;

use crate::*;

/// The three r5 rounds at the corner (60, 40, 20) of a 60 x 40 x 20 box (ladder 07/009 and
/// 07/015).
fn box_corner() -> (Body, [Vec3; 3]) {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
    (b, [Vec3::new(30.0, 40.0, 20.0), Vec3::new(60.0, 20.0, 20.0), Vec3::new(60.0, 40.0, 10.0)])
}

/// The worst curvature jump across the seams of the faces that are none of the box's planes or
/// rounds (the corner's: a sphere, or a patch), and the same clear of the hole's corners: a station counts there when
/// it is at least `share` of its seam's side (its edge, and the edge that continues it smoothly
/// where the side is split in two) from each end of the side at a corner, a vertex where the
/// seam turns. A side may be one edge between two corners (the blend corner's Setback,
/// tangency-labs/solidcore#2988) or two, split at a vertex where it does not turn (the N x N
/// corner before it); the rule is the same for both.
fn corner_seams(body: &Body, share: f64) -> (f64, f64, usize) {
    let rec = crate::blend::Faces::of(body).unwrap();
    let corner_faces: Vec<usize> = (0..rec.face_count())
        .filter(|f| !matches!(rec.brep().face(rec.face_id(*f).unwrap()).unwrap().surface(), Surface::Plane(_) | Surface::Cylinder(_)))
        .collect();
    let edges: Vec<usize> = (0..rec.edge_count()).filter(|e| rec.faces_of(*e).iter().any(|f| corner_faces.contains(&(*f as usize)))).collect();
    let report =
        seam_diagnostics(body, &edges, 65, ContinuityTolerances { gap_mm: 1e-3, angle_deg: 1.0, curvature_per_mm: 1e-6, ..Default::default() })
            .unwrap();
    // Without stations every measure below is 0: refuse rather than pass on nothing.
    assert!(report.seams.iter().any(|s| !s.stations.is_empty()), "no seam stations measured ({} seams)", report.seams.len());
    // The corner's vertices where its boundary turns: an end of two of its seams whose
    // directions there differ.
    let ends: Vec<(Vec3, Vec3, f64)> = report
        .seams
        .iter()
        .flat_map(|s| {
            let (p0, p1) = (s.points[0], *s.points.last().unwrap());
            let d0 = (s.points[1] - p0).normalized().unwrap();
            let d1 = (s.points[s.points.len() - 2] - p1).normalized().unwrap();
            [(p0, d0, s.length), (p1, d1, s.length)]
        })
        .collect();
    let turns =
        |p: Vec3, d: Vec3| ends.iter().any(|(q, e, _)| q.dist(p) < 1e-6 && (d - *e).len() > 1e-6 && d.dot(*e) > -0.9998 && d.dot(*e) < 0.9998);
    let (mut all, mut clear, mut n) = (0.0f64, 0.0f64, 0usize);
    for s in &report.seams {
        let (p0, p1) = (s.points[0], *s.points.last().unwrap());
        let d0 = (s.points[1] - p0).normalized().unwrap();
        let d1 = (s.points[s.points.len() - 2] - p1).normalized().unwrap();
        let (c0, c1) = (turns(p0, d0), turns(p1, d1));
        // The length of the seam continuing this one smoothly at an end that does not turn (it
        // leaves that end the opposite way), 0 where there is none.
        let beyond =
            |p: Vec3, d: Vec3| ends.iter().filter(|(q, e, _)| q.dist(p) < 1e-6 && d.dot(*e) <= -0.9998).map(|(_, _, l)| *l).fold(0.0, f64::max);
        let (l0, l1) = (if c0 { 0.0 } else { beyond(p0, d0) }, if c1 { 0.0 } else { beyond(p1, d1) });
        let side = s.length + l0 + l1;
        for st in &s.stations {
            all = all.max(st.curvature_jump_per_mm);
            // How far along the side the station is from each of its ends.
            let along = st.edge_fraction * s.length;
            let (from0, from1) = (l0 + along, l1 + (s.length - along));
            if !(c0 || c1) || from0.min(from1) >= share * side {
                clear = clear.max(st.curvature_jump_per_mm);
                n += 1;
            }
        }
    }
    (all, clear, n)
}

/// The G2 corner of 07/015, set back the default 7.5 (1.5 r): one closed valid solid of the box's
/// six faces, the three rounds and the patch (10 faces, as the sphere corner's 07/009), within
/// the box, whose volume lies between the corner cube's hull of the body's points on its faces
/// (the body is convex) and the rounds' prisms, as the setback's own does; and across every
/// seam of the patch the curvature jump, a fifth per mm on the rolling ball's, is under
/// `CURVATURE_SHARE / r` clear of the hole's corners.
#[test]
fn the_box_corner_g2_patch_is_a_closed_solid_curvature_continuous_to_its_neighbours() {
    let (body, edges) = box_corner();
    let ball = fillet(&body, &edges, 5.0).unwrap();
    let case = "g2_corner_box_60x40x20_r5";
    let set_back = [(Vec3::new(60., 40., 20.), crate::corner_g2::DEFAULT_SETBACK_FACTOR * 5.)];
    if let Ok(open) = crate::scx::ops::blend::fillet_setback_open(&body, &edges, 5., &set_back, false) {
        crate::test_repro::dump(case, &[("box", &body), ("open_corner", &open.sheet)]);
        crate::test_repro::note(case, &format!("rim edges (index, forward) of open_corner: {:?}", open.holes));
        let patched = crate::fill::matched_patch(&open.sheet, &open.holes[0], f64::INFINITY);
        crate::test_repro::note(case, &format!("patch_loop G2: {:?}", patched.as_ref().map(|(_, r)| r.jumps)));
        if let Ok((p, _)) = &patched {
            crate::test_repro::dump(case, &[("patched", p)]);
        }
    }
    let g2 = fillet_g2_corners(&body, &edges, 5.0, &[]).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    // The check as evaluation rules it: scx leaves 6 seams of the patch undecided (a check
    // quality item for scx, repro g2_corner_box_60x40x20_r5), which pass with a warning.
    assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed);
    let m = measure(&g2).unwrap();
    let mb = measure(&ball).unwrap();
    eprintln!("G2 corner: faces {} edges {} vertices {}, volume {:.6} (ball {:.6})", m.faces, m.edges, m.vertices, m.volume, mb.volume);
    assert_eq!(m.faces, 10);
    // Within the resolution (1e-5 mm), which the model does not resolve: scx's box is a
    // certified bound and its patch may reach that far past a plane it meets tangentially.
    assert!((m.bbox.min - Vec3::ZERO).len() < 1e-5 && (m.bbox.max - Vec3::new(60.0, 40.0, 20.0)).len() < 1e-5, "{:?}", m.bbox);
    let (all, clear, n) = corner_seams(&g2, 0.15);
    let (ball_all, ball_clear, _) = corner_seams(&ball, 0.15);
    eprintln!(
        "G2 corner seams: worst jump {all:.4e} per mm, {clear:.4e} clear of the corners ({n} stations); the ball's {ball_all:.4e} / {ball_clear:.4e}"
    );
    assert!(clear <= CURVATURE_SHARE / 5.0, "{clear}");
}

/// The limit on a G2 patch's curvature jump holds for the fill scx matches to its neighbours too
/// (APP-81): the patch of the box's corner has a miss, is made where that much is allowed, and is
/// refused by name where half of it is.
#[test]
fn a_corner_patch_past_the_curvature_allowed_is_refused() {
    let (body, edges) = box_corner();
    let set_back = [(Vec3::new(60., 40., 20.), crate::corner_g2::DEFAULT_SETBACK_FACTOR * 5.)];
    let open = crate::scx::ops::blend::fillet_setback_open(&body, &edges, 5., &set_back, false).unwrap();
    let patch = |allowed: f64| crate::fill::matched_patch(&open.sheet, &open.holes[0], allowed);
    let miss = patch(f64::INFINITY).unwrap().1.jumps[2].unwrap();
    assert!(miss > 0.0 && miss <= CURVATURE_SHARE / 5.0, "{miss}");
    assert!(patch(miss).is_ok());
    let refused = patch(0.5 * miss).unwrap_err().to_string();
    assert!(refused.contains("a G2 patch's curvature jumps"), "{refused}");
}

/// Set back 8, as the kernel's own setback test: outside the corner cube [52, 60] x [32, 40] x
/// [12, 20] the body is the sphere corner's, and inside it the convex body holds the hull of its
/// points on the cube's faces (299.0201, by a hull of them sampled) and lies within the three
/// rounds' prisms (`fillet_setback_tests`).
#[test]
fn set_back_8_the_g2_corner_lies_between_the_hull_and_the_prisms() {
    let pi = std::f64::consts::PI;
    let (body, edges) = box_corner();
    let sphere = measure(&fillet(&body, &edges, 5.0).unwrap()).unwrap().volume;
    let g2 = fillet_g2_corners(&body, &edges, 5.0, &[(Vec3::new(60.0, 40.0, 20.0), 8.0)]).unwrap();
    let v = measure(&g2).unwrap().volume;
    let outside = sphere - (512.0 - 225.0 * (1.0 - pi / 4.0) - 125.0 * (1.0 - pi / 6.0));
    let prisms = 512.0 - 225.0 * (1.0 - pi / 4.0) - 125.0 * (2f64.sqrt() - 1.0);
    eprintln!("G2 corner set back 8: volume {v:.6} in [{:.6}, {:.6}]", outside + 299.0201, outside + prisms);
    assert!(v > outside + 299.0201 && v < outside + prisms);
    let (_, clear, n) = corner_seams(&g2, 0.15);
    eprintln!("G2 corner set back 8: jump clear of the corners {clear:.3e} ({n} stations)");
    assert!(clear <= CURVATURE_SHARE / 5.0, "{clear}");
}

/// How far past the box (60, 40, 20) face `face` of `rec` reaches within its trim: the highest
/// `max(x - 60, y - 40, z - 20)` on it, bracketed `(lo, hi)` from its exact surface alone, with no
/// mesh. The surface (a polynomial B-spline) is cut into its Bézier patches and those split in
/// four (de Casteljau, exact up to rounding) while they can still hold a higher point: a patch
/// lies in the hull of its control points, so its controls' highest value bounds it from above
/// (`hi`), and its corners are points of the surface (`lo`, where inside the trim). A patch
/// clear of the trim (the face's pcurves, sampled densely in its (u, v)) is dropped; one whose
/// hull cannot beat `lo` by 1e-12 is done; one split 18 times counts its hull in `hi`. Returns
/// the bracket and the (u, v) where `lo` is reached.
fn past_the_box(body: &Body, face: usize) -> (f64, f64, [f64; 2]) {
    use scx_nurbs_surface::ParamAxis;
    use solidcraft_geom::bspline::{HPoint, segment};
    let rec = crate::blend::Faces::of(body).unwrap();
    let brep = rec.brep();
    let fid = rec.face_id(face).unwrap();
    let f = brep.face(fid).unwrap();
    let Surface::Nurbs(n) = f.surface() else {
        panic!("face {face} is no B-spline");
    };
    assert!(!n.is_rational(), "face {face} is no polynomial B-spline");
    let (u_knots, v_knots) = (n.knots(ParamAxis::U), n.knots(ParamAxis::V));
    let points: Vec<Vec<[f64; 3]>> = n.points().rows().map(<[[f64; 3]]>::to_vec).collect();
    let excess = |p: Vec3| (p.x - 60.0).max(p.y - 40.0).max(p.z - 20.0);
    // The trim: every loop's edges, sampled densely and found in (u, v), as one polygon set,
    // inside by the even-odd rule.
    let mut rings: Vec<Vec<[f64; 2]>> = Vec::new();
    for l in f.loops() {
        let mut ring = Vec::new();
        for u in l.uses() {
            let e = rec.edge_index(u.record().edge).unwrap();
            let (c, [t0, t1]) = rec.curve(e).unwrap();
            let mut seg: Vec<[f64; 2]> = (0..=400)
                .map(|k| {
                    let p = c.point(t0 + (t1 - t0) * f64::from(k) / 400.0);
                    crate::scx::with_cx(|cx| {
                        let mut budget = cx.budget();
                        let on = scx_bodyq::face_uv(brep, fid, p, &mut budget, cx.stop).unwrap();
                        [on.uv.x, on.uv.y]
                    })
                })
                .collect();
            if matches!(u.sense(), scx_num::frame::Sense::Reversed) {
                seg.reverse();
            }
            ring.extend(seg);
        }
        rings.push(ring);
    }
    let inside = |w: [f64; 2]| {
        let mut odd = false;
        for r in &rings {
            for k in 0..r.len() {
                let (p, q) = (r[k], r[(k + 1) % r.len()]);
                if (p[1] > w[1]) != (q[1] > w[1]) && w[0] < p[0] + (w[1] - p[1]) * (q[0] - p[0]) / (q[1] - p[1]) {
                    odd = !odd;
                }
            }
        }
        odd
    };
    let touches = |u: [f64; 2], v: [f64; 2]| {
        rings.iter().flatten().any(|w| (u[0]..=u[1]).contains(&w[0]) && (v[0]..=v[1]).contains(&w[1]))
            || [[u[0], v[0]], [u[1], v[0]], [u[0], v[1]], [u[1], v[1]]].into_iter().any(inside)
    };
    // The Bézier patches: each knot span in u, then in v (control point [i][j], i along u).
    let (nu, nv) = (points.len(), points[0].len());
    let (p, q) = (u_knots.len() - nu - 1, v_knots.len() - nv - 1);
    let spans = |k: &[f64], n: usize, d: usize| {
        let mut x: Vec<f64> = k[d..=n].to_vec();
        x.dedup();
        x.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>()
    };
    type Patch = (Vec<Vec<Vec3>>, [f64; 2], [f64; 2], u32);
    let mut todo: Vec<Patch> = Vec::new();
    for su in spans(u_knots, nu, p) {
        // Each v column cut to the u span: (p + 1) x nv.
        let cols: Vec<Vec<HPoint>> = (0..nv)
            .map(|j| {
                let c: Vec<HPoint> = (0..nu).map(|i| HPoint::weighted(Vec3::from(points[i][j]), 1.0)).collect();
                segment(p, u_knots, &c, su[0], su[1]).unwrap().1
            })
            .collect();
        for sv in spans(v_knots, nv, q) {
            let net: Vec<Vec<Vec3>> = (0..=p)
                .map(|i| {
                    segment(q, v_knots, &cols.iter().map(|c| c[i]).collect::<Vec<_>>(), sv[0], sv[1]).unwrap().1.iter().map(|h| h.xyz()).collect()
                })
                .collect();
            todo.push((net, su, sv, 0));
        }
    }
    let half = |c: &[Vec3]| {
        let (mut l, mut r, mut pts) = (Vec::new(), Vec::new(), c.to_vec());
        while let (Some(&a), Some(&z)) = (pts.first(), pts.last()) {
            l.push(a);
            r.push(z);
            pts = pts.windows(2).map(|w| w[0].lerp(w[1], 0.5)).collect();
        }
        r.reverse();
        (l, r)
    };
    let (mut lo, mut hi, mut at) = (f64::NEG_INFINITY, f64::NEG_INFINITY, [f64::NAN; 2]);
    while let Some((net, u, v, depth)) = todo.pop() {
        if !touches(u, v) {
            continue;
        }
        for (i, j, uv) in [(0, 0, [u[0], v[0]]), (p, 0, [u[1], v[0]]), (0, q, [u[0], v[1]]), (p, q, [u[1], v[1]])] {
            let e = excess(net[i][j]);
            if e > lo && inside(uv) {
                (lo, at) = (e, uv);
            }
        }
        let hull = net.iter().flatten().map(|c| excess(*c)).fold(f64::NEG_INFINITY, f64::max);
        if hull <= lo + 1e-12 {
            continue;
        }
        if depth == 18 {
            hi = hi.max(hull);
            continue;
        }
        // Split in u (each column of the net is a v row: split the rows across i), then in v.
        let (mut a, mut z) = (vec![Vec::new(); p + 1], vec![Vec::new(); p + 1]);
        for j in 0..=q {
            let (l, r) = half(&net.iter().map(|row| row[j]).collect::<Vec<_>>());
            for i in 0..=p {
                a[i].push(l[i]);
                z[i].push(r[i]);
            }
        }
        let (um, vm) = (0.5 * (u[0] + u[1]), 0.5 * (v[0] + v[1]));
        for (n, uu) in [(a, [u[0], um]), (z, [um, u[1]])] {
            let (l, r): (Vec<_>, Vec<_>) = n.iter().map(|row| half(row)).unzip();
            todo.push((l, uu, [v[0], vm], depth + 1));
            todo.push((r, uu, [vm, v[1]], depth + 1));
        }
    }
    (lo, hi.max(lo), at)
}

/// Long setbacks, where the kernel's own patch bulges past the faces (beyond about 2 r, by 0.25 at
/// 3 r): the G2 patch is fitted to the faces' own planes along their curves and stays inside the
/// box, G2 clear of the hole's corners. The body is convex (a box with its edges and corner
/// rounded), and a convex face lies on the inner side of every tangent plane: the patch meets
/// each of the box's planes tangentially along its seam there, so it reaches past none of them,
/// up to rounding (1e-9 mm, the patch's seams lie on the planes to 1e-13). Measured on the
/// patch's exact surface within its trim ([`past_the_box`]), not on a mesh of it.
#[test]
#[ignore = "scx PF2211: a long setback bulges the G2 corner patch (the pin fails the same) (was: scx parity (known solidcore bug g2-fill-bulges-past-planes, PF2211): at setbacks 11 to 15 the G2 fill reaches past the box planes inside...)"]
fn a_long_setback_keeps_the_g2_patch_inside_the_box() {
    let (body, edges) = box_corner();
    let mut wrong = Vec::new();
    for s in [11.0, 12.0, 13.0, 14.0, 15.0] {
        let g2 = fillet_g2_corners(&body, &edges, 5.0, &[(Vec3::new(60.0, 40.0, 20.0), s)]).unwrap();
        let rec = crate::blend::Faces::of(&g2).unwrap();
        let patch: Vec<usize> =
            (0..rec.face_count()).filter(|f| matches!(rec.brep().face(rec.face_id(*f).unwrap()).unwrap().surface(), Surface::Nurbs(_))).collect();
        assert_eq!(patch.len(), 1, "{s}: one patch");
        let (lo, hi, at) = past_the_box(&g2, patch[0]);
        let (_, clear, _) = corner_seams(&g2, 0.15);
        eprintln!("set back {s}: past the box by {lo:.4e} at (u, v) {at:?} (at most {hi:.4e}), curvature jump clear of the corners {clear:.3e}");
        if !(hi <= 1e-9 && clear <= CURVATURE_SHARE / 5.0) {
            wrong.push(format!("set back {s}: past the box by {lo:.4e}..{hi:.4e} at (u, v) {at:?}, curvature jump {clear:.3e}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Every edge of a box rounded: eight corners, each set back and filled, one closed solid.
#[test]
fn a_box_with_every_edge_rounded_has_eight_g2_corners() {
    let body = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
    let mut edges = Vec::new();
    for (x, y) in [(0.0, 0.0), (30.0, 0.0), (0.0, 20.0), (30.0, 20.0)] {
        edges.push(Vec3::new(x, y, 5.0));
    }
    for (y, z) in [(0.0, 0.0), (20.0, 0.0), (0.0, 10.0), (20.0, 10.0)] {
        edges.push(Vec3::new(15.0, y, z));
    }
    for (x, z) in [(0.0, 0.0), (30.0, 0.0), (0.0, 10.0), (30.0, 10.0)] {
        edges.push(Vec3::new(x, 10.0, z));
    }
    let g2 = fillet_g2_corners(&body, &edges, 2.0, &[]).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    // The check as evaluation rules it (undecided findings pass with a warning).
    let v = crate::failing_check(&g2).unwrap();
    let m = measure(&g2).unwrap();
    eprintln!("eight G2 corners: {} faces, volume {:.4}, failing {v:?}", m.faces, m.volume);
    assert_eq!(v, crate::validation::Checked::Passed);
    assert_eq!(m.faces, 6 + 12 + 8);
}

/// What the G2 corner cannot do is refused: a setback naming no corner, one that does not reach
/// past where the rounds meet; two rounded edges at a corner are no G2 corner, the plain fillet.
#[test]
fn what_the_g2_corner_cannot_build_is_refused() {
    let (body, edges) = box_corner();
    let off = fillet_g2_corners(&body, &edges, 5.0, &[(Vec3::new(30.0, 20.0, 10.0), 8.0)]).unwrap_err().to_string();
    assert!(off.contains("names no G2 corner"), "{off}");
    let short = fillet_g2_corners(&body, &edges, 5.0, &[(Vec3::new(60.0, 40.0, 20.0), 4.0)]);
    eprintln!("set back 4 at r5: {short:?}");
    assert!(short.is_err());
    let two = fillet_g2_corners(&body, &edges[..2], 5.0, &[]).unwrap();
    let plain = fillet(&body, &edges[..2], 5.0).unwrap();
    assert_eq!(measure(&two).unwrap().faces, measure(&plain).unwrap().faces);
}

/// The 60 x 40 x 20 box with a 20 x 20 x 10 notch cut from its top corner (60, 40, 20): its
/// inner corner (40, 20, 10) where three concave edges meet, and the notch's outer corner
/// (60, 20, 10) where the concave edge along x meets two convex ones.
fn notched() -> Body {
    let a = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 20.0)).unwrap();
    let b = box_solid(Vec3::new(40.0, 20.0, 10.0), Vec3::new(70.0, 50.0, 30.0)).unwrap();
    boolean(&a, &b, BoolOp::Cut).unwrap().unwrap()
}

/// The notch's inner corner, three concave r5 rounds (ladder 07/019): set back 7.5 and filled,
/// one closed valid solid with the faces the ball corner has, the patch's seams G2 clear of the
/// hole's corners where the ball's jump 1/r.
#[test]
fn a_concave_corner_takes_the_g2_patch_too() {
    let body = notched();
    let edges = [Vec3::new(50.0, 20.0, 10.0), Vec3::new(40.0, 30.0, 10.0), Vec3::new(40.0, 20.0, 15.0)];
    let ball = fillet(&body, &edges, 5.0).unwrap();
    let g2 = fillet_g2_corners(&body, &edges, 5.0, &[]).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    // The check as evaluation rules it: scx leaves 6 seams of the patch undecided (a check
    // quality item for scx, repro g2_corner_concave_notch), which pass with a warning.
    assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed);
    let (m, mb) = (measure(&g2).unwrap(), measure(&ball).unwrap());
    let (_, clear, n) = corner_seams(&g2, 0.15);
    let (_, ball_clear, _) = corner_seams(&ball, 0.15);
    eprintln!(
        "concave G2 corner: {} faces (ball {}), volume {:.4} (ball {:.4}), jump clear of the corners {clear:.3e} ({n} stations), ball's {ball_clear:.3e}",
        m.faces, mb.faces, m.volume, mb.volume
    );
    assert_eq!(m.faces, mb.faces);
    assert!(clear <= CURVATURE_SHARE / 5.0 && ball_clear > 0.19, "{clear} {ball_clear}");
}

/// The notch's outer corner, two convex rounds and a concave one: scx sets back only a corner
/// where blended edges meet, so the G2 corner is refused as not supported (the rolling ball builds).
#[test]
fn a_mixed_convexity_corner_is_refused() {
    let body = notched();
    let edges = [Vec3::new(50.0, 20.0, 10.0), Vec3::new(60.0, 30.0, 10.0), Vec3::new(60.0, 20.0, 15.0)];
    assert!(fillet(&body, &edges, 5.0).is_ok());
    let err = fillet_g2_corners(&body, &edges, 5.0, &[]).unwrap_err().to_string();
    eprintln!("mixed corner: {err}");
    // Refused, saying why. Test change (round 35, scx PF5803 42c78628c): scx now refuses a
    // setback at a corner of both convexities up front, naming the corner and its convexities, as
    // solidcore's words did: the notch's outer corner (60, 20, 10) meets two convex rounds and a
    // concave one. Before PF5803 scx took it for a corner where a round ends ("only a corner where
    // blended edges meet is set back").
    assert!(err.contains("(60.000, 20.000, 10.000)") && err.contains("both convexities"), "{err}");
}

/// Curvature-continuous rounds (`fillet_g2`, equivalent radius 5) of the three edges at the box
/// corner: the kernel's own corner between them is its setback corner, whose fill for curvature
/// sections meets the rounds and faces curvature-continuously (G2 for an order 2 section), as the G2 patch filled between the curvature rounds' setback sections does: each
/// one closed valid solid, curvature-continuous across every seam round the corner clear of the
/// hole's corners.
#[test]
fn curvature_rounds_meet_at_a_g2_corner() {
    let (body, edges) = box_corner();
    let own_corner = fillet_g2(&body, &edges, 5.0).unwrap();
    let g2 = fillet_g2_with_g2_corners(&body, &edges, 5.0, &[]).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    // The check as evaluation rules it (undecided findings pass with a warning).
    assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed);
    let (_, clear, n) = corner_seams(&g2, 0.15);
    let (_, own_clear, own_n) = corner_seams(&own_corner, 0.15);
    assert!(n > 0 && clear <= CURVATURE_SHARE / 5.0, "{clear} over {n} stations");
    assert!(own_n > 0 && own_clear <= CURVATURE_SHARE / 5.0, "the kernel's own corner: {own_clear} over {own_n} stations");
    // Both differ only within the setback cube (side 1.5 r = 7.5) at the corner.
    let (a, b) = (measure(&g2).unwrap().volume, measure(&own_corner).unwrap().volume);
    assert!((a - b).abs() < 7.5f64.det_powi(3), "{a} vs {b}");
}

/// The largest curvature jump (per mm) across a seam of scx's setback fill: it meets its
/// neighbours to the second order exactly, so its jumps are rounding (about 1e-13 measured);
/// 1e-9 leaves room for that and fails the patch fitted to the neighbours (jumps of 1e-4 and up)
/// and any corner only tangent to its rounds (about 1 / r).
const EXACT_JUMP: f64 = 1e-9;

/// The faces of `body` within the setback cube of side `s` at the box's corner (60, 40, 20) (the
/// corner's fill: a round runs along its whole edge, out of the cube), and how far past the box
/// their control nets reach: the highest `max(x - 60, y - 40, z - 20)` over the control points
/// of each such face's net (which scx's setback fill is exactly). A B-spline,
/// or a NURBS with positive weights, lies in the convex hull of its control points, and that
/// function is convex, so it bounds the face from above exactly, with no sampling. `None` where
/// such a net has a weight that is not positive (no bound).
fn fill_past_the_box(body: &Body, s: f64) -> Option<(usize, f64)> {
    let corner = [60.0, 40.0, 20.0];
    let past = |p: [f64; 3]| (p[0] - 60.0).max(p[1] - 40.0).max(p[2] - 20.0);
    let inside = |p: [f64; 3]| (0..3).all(|i| p[i] >= corner[i] - s - 1e-9);
    let (mut faces, mut worst) = (0, f64::NEG_INFINITY);
    let rec = crate::blend::Faces::of(body).unwrap();
    for f in rec.brep().faces() {
        let Surface::Nurbs(n) = f.surface() else { continue };
        let mut points: Vec<[f64; 3]> = Vec::new();
        for h in scx_nurbs_surface::parameter_line::homogeneous_net(n) {
            if !(h[3] > 0.0) {
                return None;
            }
            points.push([h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
        }
        if points.iter().all(|p| inside(*p)) {
            faces += 1;
            worst = points.iter().map(|p| past(*p)).fold(worst, f64::max);
        }
    }
    Some((faces, worst))
}

/// Curvature rounds set back further, 7.5 to 15 (1.5 to 3 r): scx's setback fill is G2 to
/// every neighbour at each setback (jumps within [`EXACT_JUMP`] clear of the hole's corners),
/// and stays inside the box, which
/// the fitted patch beside circular rounds does not past about 2 r
/// ([`a_long_setback_keeps_the_g2_patch_inside_the_box`]): its six patches (a setback patch per
/// round and three interior parts) lie in the setback cube, and each one's control net, whose
/// hull holds the patch, reaches past none of the box's planes (up to rounding, 1e-9); the body
/// is one closed valid solid whose volume differs from the rounds' run whole only within the
/// setback cube: outside the cube `[60 - s, 60] x [40 - s, 40] x [20 - s, 20]` each round takes
/// its whole section off along its edge, area `(1 - pi/4) r^2` (the curvature section at the
/// equal-area thumbweight takes what the ball's circle does), over `L - s` of each edge of
/// length L = 60, 40, 20; inside it the body is part of the cube. So the volume is
/// `V_box - s^3 - A (120 - 3 s)` plus between 0 and `s^3`.
#[test]
fn curvature_rounds_set_back_further_stay_g2_and_inside_the_box() {
    let (body, edges) = box_corner();
    let area = (1.0 - std::f64::consts::FRAC_PI_4) * 25.0;
    let mut wrong = Vec::new();
    for s in [7.5f64, 10.0, 12.0, 15.0] {
        let g2 = fillet_g2_with_g2_corners(&body, &edges, 5.0, &[(Vec3::new(60.0, 40.0, 20.0), s)]).unwrap();
        assert!(g2.validity().is_empty(), "{s}: {:?}", g2.validity());
        assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed, "{s}");
        let past = fill_past_the_box(&g2, s);
        let (_, clear, n) = corner_seams(&g2, 0.15);
        let volume = measure(&g2).unwrap().volume;
        let cube = s.det_powi(3);
        let outside = 60.0 * 40.0 * 20.0 - cube - area * (120.0 - 3.0 * s);
        eprintln!(
            "curvature corner set back {s}: control net past the box by {past:?}, jump clear of the corners {clear:.3e} ({n} stations), volume {volume:.4} in [{outside:.4}, {:.4}]",
            outside + cube
        );
        if !(past.is_some_and(|(faces, p)| faces == 6 && p <= 1e-9) && n > 0 && clear <= EXACT_JUMP && volume > outside && volume < outside + cube) {
            wrong.push(format!("set back {s}: past {past:?}, jump {clear:.3e} over {n}, volume {volume}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The notch's inner corner (three concave edges) between curvature rounds: scx's setback
/// fill there too, one closed valid solid, curvature-continuous across every seam round the
/// corner clear of the hole's corners (within [`EXACT_JUMP`]); the rolling ball's corner is one
/// sphere face, the setback fill 2n = 6 faces (a setback patch per round and three interior
/// parts), so five more.
#[test]
fn curvature_rounds_meet_at_a_concave_g2_corner() {
    let body = notched();
    let edges = [Vec3::new(50.0, 20.0, 10.0), Vec3::new(40.0, 30.0, 10.0), Vec3::new(40.0, 20.0, 15.0)];
    let ball = fillet(&body, &edges, 5.0).unwrap();
    let g2 = fillet_g2_with_g2_corners(&body, &edges, 5.0, &[]).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed);
    let (_, clear, n) = corner_seams(&g2, 0.15);
    let (faces, ball_faces) = (measure(&g2).unwrap().faces, measure(&ball).unwrap().faces);
    eprintln!("concave curvature corner: {faces} faces (ball {ball_faces}), jump clear of the corners {clear:.3e} ({n} stations)");
    assert!(n > 0 && clear <= EXACT_JUMP, "{clear} over {n} stations");
    assert_eq!(faces, ball_faces + 5);
}

/// The notch's outer corner, two convex rounds and a concave one, between curvature rounds:
/// circular rounds' G2 corner is refused there ([`a_mixed_convexity_corner_is_refused`]), but
/// scx sets back a corner of mixed convexity for the order-2 fill, a saddle certified by
/// its normal and kept off the faces, and that is the fill between curvature rounds: one closed
/// valid solid, curvature-continuous across every seam round the corner clear of its hole's
/// corners (within [`EXACT_JUMP`], which only the exact fill meets).
#[test]
fn curvature_rounds_meet_at_a_mixed_g2_corner() {
    let body = notched();
    let edges = [Vec3::new(50.0, 20.0, 10.0), Vec3::new(60.0, 30.0, 10.0), Vec3::new(60.0, 20.0, 15.0)];
    let g2 = fillet_g2_with_g2_corners(&body, &edges, 5.0, &[]).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed);
    let (_, clear, n) = corner_seams(&g2, 0.15);
    eprintln!("mixed curvature corner: jump clear of the corners {clear:.3e} ({n} stations)");
    assert!(n > 0 && clear <= EXACT_JUMP, "{clear} over {n} stations");
}

/// Every edge of a box between curvature rounds (r 3): eight corners, each scx's setback
/// fill of six faces, one closed valid solid of 6 planes, 12 rounds and 8 x 6 fill faces, G2
/// across every seam round each corner clear of its hole's corners (within [`EXACT_JUMP`]).
#[test]
fn a_box_with_every_edge_a_curvature_round_has_eight_g2_corners() {
    let body = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 20.0)).unwrap();
    let mut edges = Vec::new();
    for (y, z) in [(0.0, 0.0), (40.0, 0.0), (0.0, 20.0), (40.0, 20.0)] {
        edges.push(Vec3::new(30.0, y, z));
    }
    for (x, z) in [(0.0, 0.0), (60.0, 0.0), (0.0, 20.0), (60.0, 20.0)] {
        edges.push(Vec3::new(x, 20.0, z));
    }
    for (x, y) in [(0.0, 0.0), (60.0, 0.0), (0.0, 40.0), (60.0, 40.0)] {
        edges.push(Vec3::new(x, y, 10.0));
    }
    let g2 = fillet_g2_with_g2_corners(&body, &edges, 3.0, &[]).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed);
    let faces = measure(&g2).unwrap().faces;
    let (_, clear, n) = corner_seams(&g2, 0.15);
    eprintln!("eight curvature corners: {faces} faces, jump clear of the corners {clear:.3e} ({n} stations)");
    assert_eq!(faces, 6 + 12 + 8 * 6);
    assert!(n > 0 && clear <= EXACT_JUMP, "{clear} over {n} stations");
}

/// Runs `f` with scx's setback attempt alone (`crate::blend::setback_attempt`) refused, everything
/// else as it is; the attempt back after, also on a panic.
fn with_the_attempt_refused<R>(f: impl FnOnce() -> R) -> R {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::blend::SETBACK_ATTEMPT_REFUSED.with(|c| c.set(false));
        }
    }
    crate::blend::SETBACK_ATTEMPT_REFUSED.with(|c| c.set(true));
    let _restore = Restore;
    f()
}

/// scx's setback attempt refused is no refusal of the corner (tangency-labs/solidcraft#34784): the
/// fitted patch tried after it builds the box corner between curvature rounds
/// ([`curvature_rounds_meet_at_a_g2_corner`]): one closed valid solid, G2 within the patch's
/// tolerance (`CURVATURE_SHARE / r`) across every seam round the corner clear of the hole's
/// corners, and not scx's exact fill (jumps above [`EXACT_JUMP`]). Main's test runs solidcore's
/// attempt out of its fuel; scx's calls have a work budget each and no such tank, so here the
/// attempt is refused.
#[test]
fn a_refused_setback_attempt_falls_back_to_the_fitted_patch() {
    let (body, edges) = box_corner();
    let g2 = with_the_attempt_refused(|| fillet_g2_with_g2_corners(&body, &edges, 5.0, &[])).unwrap();
    assert!(g2.validity().is_empty(), "{:?}", g2.validity());
    assert_eq!(crate::failing_check(&g2).unwrap(), crate::validation::Checked::Passed);
    let (_, clear, n) = corner_seams(&g2, 0.15);
    eprintln!("curvature corner, attempt refused: jump clear of the corners {clear:.3e} ({n} stations)");
    assert!(n > 0 && clear > EXACT_JUMP && clear <= CURVATURE_SHARE / 5.0, "{clear} over {n} stations");
}

/// A cancel is passed on, never read as the setback attempt's answer nor followed by the fitted
/// patch: under a stopped stop token the G2 corner is a stop; with the caller's watch cancelled
/// and the attempt refused (which alone falls back to the patch,
/// [`a_refused_setback_attempt_falls_back_to_the_fitted_patch`]), the fillet is cancelled rather
/// than built.
#[test]
fn a_cancel_during_the_setback_attempt_is_passed_on() {
    let (body, edges) = box_corner();
    let stop = crate::stop::Stop::new();
    stop.stop();
    let stopped = stop.within(|| fillet_g2_with_g2_corners(&body, &edges, 5.0, &[]));
    assert!(stopped.as_ref().is_err_and(|e| e.to_string().contains("cancelled")), "{stopped:?}");
    struct Cancelled;
    impl crate::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _: &'static str, _: usize, _: usize) {}
    }
    let watched =
        crate::watch::watching(std::sync::Arc::new(Cancelled), || with_the_attempt_refused(|| fillet_g2_with_g2_corners(&body, &edges, 5.0, &[])));
    assert!(watched.as_ref().is_err_and(|e| e.to_string().contains("fillet cancelled")), "{watched:?}");
}

/// fillets/every-box-corner-three-edges-r3-curvature-setback-3-5 (tangency-labs/solidcraft#13913):
/// the 40 x 30 x 20 box's corner (40, 30, 20), its three edges rounded r3, set back 3.5. The
/// refusal names the least setback the corner's fill needs, but the G2 patch replaces that
/// fill, so it must not claim that the setback builds the G2 corner (#14427): scx's patch, like
/// the pin's, refuses setbacks 3.5595 to 3.7 (`patch_match_short`) and builds from 3.8 (PF2026).
#[test]
fn a_setback_too_short_for_the_fill_does_not_claim_to_build_the_g2_corner() {
    let body = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let edges = [Vec3::new(20.0, 30.0, 20.0), Vec3::new(40.0, 15.0, 20.0), Vec3::new(40.0, 30.0, 10.0)];
    let corner = Vec3::new(40.0, 30.0, 20.0);
    // Test change: the port's version expected scx's "1.017 times them builds it" and a G2
    // corner built at 3.57; scx and the pin both refuse the patch there (PF2026). Back to
    // main's contract: the fill's need, named, and no claim that it builds.
    let short = fillet_g2_corners(&body, &edges, 3.0, &[(corner, 3.5)]).unwrap_err().to_string();
    assert!(short.contains("is too short for its corner's fill: the fill needs a setback of at least 3.5595 mm"), "{short}");
    assert!(!short.contains("builds"), "{short}");
}

/// The corner (25, 17.5, 10) of the 53.5 x 37.5 x 10 box of #20961, its three edges rounded r4
/// with the G2 corner (set back the default 6).
fn issue_20961_corner() -> Body {
    let body = box_solid(Vec3::new(-28.5, -20.0, 0.0), Vec3::new(25.0, 17.5, 10.0)).unwrap();
    let edges = [Vec3::new(-1.75, 17.5, 10.0), Vec3::new(25.0, -1.25, 10.0), Vec3::new(25.0, 17.5, 5.0)];
    fillet_g2_corners(&body, &edges, 4.0, &[]).unwrap()
}

/// #20961: shelled from below, a box whose top corner is a G2 patch is refused only by the
/// patch's own curvature, not by the patch's height field where it runs past the face: there,
/// off the face, it bends to under 1 mm, which refused every wall past 0.979. A 1.25 wall now
/// builds one valid solid whose wall is at most the kept faces' area times its thickness (each
/// point of the wall is within the thickness of a kept face, none of which curves tighter),
/// and a 2 wall is refused as folding, naming the largest wall that works on that side between
/// the two (the face's least radius: on the face, near where a round's section ends on the side,
/// the patch bends to about 1.46).
///
/// Test change (scx PF5742): the 2 wall's refusal offered a thinner wall that the hint had tried
/// and built. A fold now takes the pin's route, WallFolds with its room as the largest wall and
/// no thinner wall tried, so the refusal names that largest wall instead; it is still the face's
/// least radius, so it lies between the 1.25 wall that builds and the 2 wall that folds.
#[test]
fn a_shell_under_a_g2_corner_is_sized_by_the_patch_on_its_face() {
    let t = std::time::Instant::now();
    let g2 = issue_20961_corner();
    eprintln!("G2 corner: {} faces in {:.1} s", g2.face_count(), t.elapsed().as_secs_f64());
    crate::test_repro::dump("shell_under_g2_corner", &[("g2_corner", &g2)]);
    let solid = measure(&g2).unwrap();
    let bottom = 53.5 * 37.5 - 16.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    let open = [Vec3::new(-1.75, -1.25, 0.0)];
    let shelled = shell(&g2, &open, 1.25).unwrap();
    assert!(shelled.validity().is_empty(), "{:?}", shelled.validity());
    let m = measure(&shelled).unwrap();
    let upper = 1.25 * (solid.area - bottom);
    assert!(m.volume > 0.0 && m.volume <= upper, "wall volume {} (at most {upper})", m.volume);
    let refused = shell(&g2, &open, 2.0).unwrap_err().to_string();
    // the largest wall the fold names: the face's least radius
    let named: f64 = refused
        .split_once("the largest wall that works on that side is ")
        .and_then(|(_, w)| w.split_once(" mm"))
        .and_then(|(w, _)| w.parse().ok())
        .unwrap_or_else(|| panic!("no wall named: {refused}"));
    assert!(refused.contains("would fold"), "{refused}");
    assert!(named > 1.25 && named < 2.0, "offered {named}: {refused}");
}

/// A rib on a block (#23148), as the product builds one: the block's profile [-20, 0] x [-5, 0]
/// and the rib's, from (0, 0) up the slope to (run, top) and back along the top to x = -15,
/// sketched on the XZ plane (x along X, y along Z) with x scaled by `mirror` (1, or -1 for the
/// mirror image in x), each extruded both ways (the block 10, the rib 1) and the two joined.
fn sloped_rib(mirror: f64, top: f64, run: f64) -> Body {
    let plane = solidcraft_values::Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let region = |points: &[[f64; 2]]| solidcraft_values::Region2 {
        outer: solidcraft_values::Loop2::polygon(&points.iter().map(|p| solidcraft_values::Vec2::new(mirror * p[0], p[1])).collect::<Vec<_>>()),
        holes: vec![],
    };
    let block = extrude_whole_sides(&plane, &[region(&[[0.0, -5.0], [0.0, 0.0], [-20.0, 0.0], [-20.0, -5.0]])], -10.0, 10.0, &|_, _| false)
        .unwrap()
        .remove(0);
    let rib =
        extrude_whole_sides(&plane, &[region(&[[0.0, 0.0], [run, top], [-15.0, top], [-15.0, 0.0]])], -1.0, 1.0, &|_, _| false).unwrap().remove(0);
    boolean(&block, &rib, BoolOp::Union).unwrap().unwrap()
}

/// The rib's convex sloped edge on its side y = `side` and the concave edge where that side
/// meets the block's top, rounded r `r` (the two meet at the slope's foot, where the round of
/// the concave edge rolls over the slope's end): the volume of the body, measured.
fn rib_rounded(mirror: f64, side: f64, top: f64, run: f64, r: f64) -> f64 {
    let body = sloped_rib(mirror, top, run);
    let edges = [Vec3::new(mirror * run / 2.0, side, top / 2.0), Vec3::new(-5.0 * mirror, side, 0.0)];
    let out = fillet(&body, &edges, r).unwrap_or_else(|e| panic!("{top}:{run} r{r}, x {mirror}, side {side}: {e}"));
    assert!(out.validity().is_empty(), "{top}:{run} r{r}, x {mirror}, side {side}: {:?}", out.validity());
    // measured as a reader of its record measures it: every blend face's definition certified
    // on its net again
    measure(&out).unwrap_or_else(|e| panic!("{top}:{run} r{r}, x {mirror}, side {side}: {e}")).volume
}

/// #23148: the rib's mirror image in x builds the same rounded body as the rib does, a solid
/// whose record reads back (before, the mirror image was refused, or built a body whose round's
/// definition did not certify its net where it was read back).
#[test]
fn a_sloped_ribs_mirror_image_rounds_alike() {
    for (top, run, r) in [(6.0, 6.0, 0.3), (6.0, 2.0, 0.3), (5.0, 3.0, 0.5)] {
        let given = rib_rounded(1.0, 1.0, top, run, r);
        let mirrored = rib_rounded(-1.0, 1.0, top, run, r);
        assert!((given - mirrored).abs() <= 1e-9 * given, "{top}:{run} r{r}: {given} vs {mirrored}");
    }
}

/// #23148: the rib turned a half turn about Z (its mirror image in x, rounded on the face
/// y = -1, which the half turn takes y = 1 to) builds the same rounded body as the rib does.
#[test]
fn a_sloped_rib_turned_a_half_turn_rounds_alike() {
    for (top, run, r) in [(6.0, 6.0, 0.3), (6.0, 1.5, 0.3), (6.0, 2.0, 0.5), (5.0, 3.0, 0.3)] {
        let given = rib_rounded(1.0, 1.0, top, run, r);
        let turned = rib_rounded(-1.0, -1.0, top, run, r);
        assert!((given - turned).abs() <= 1e-9 * given, "{top}:{run} r{r}: {given} vs {turned}");
    }
}

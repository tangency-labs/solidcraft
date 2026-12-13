//! The SolidCraft fork's setback corner, `SmBlendSetback` (tangency-labs/smlib PR #79:
//! `870c970`, `beba428`, `3fdb76b`, `52da453`; tangency-labs/solidcore#2273): the capi cases
//! `SETBACK_CASES` of the fork's `capi/tests/ops_kernel.cpp`, with the fork's values and
//! tolerances. `870c970` committed the fill's cases as known failing; `beba428` and `3fdb76b`
//! make every case pass (`52da453` keeps them passing at the whole spoke's speed), which is
//! the end state here: all seven pass. Two of the fork's later cases follow them, with G2 and
//! a Moebius map that changes along the rounds added (tangency-labs/solidcore#2697):
//! `fill_is_the_geometry_s` (fork main `8eac63c`) and `fill_is_the_geometry_across` (the fork's
//! `archive/wip/85c-curved-setback`, `37c9e1d`, known failing there).
//!
//! The box corner is `x, y, z >= 0` at the origin: face f (0, 1, 2) the plane where coordinate
//! f is 0, its normal out of the material `-e_f`; the edge along axis a lies between faces
//! `(a + 1) % 3` and `(a + 2) % 3`.
//!
//! Each fill is graded as the fork grades it: the status and six patches; each setback
//! patch's end row on its round's section and its spring sides on their faces to
//! `1e-12 size`; every seam (the rounds' end sections, the spring curves' halves, the inner
//! curves' halves, the spokes) at nine stations by the graph grader (degree-7 fits through
//! seven points each side, step `0.0005 size`) reaching the fill's order at 1e-9, 1e-7 / mm,
//! 1e-5 / mm^2 and 1e-3 / mm^3, the normals within 1e-12 and for G2 the normal curvatures
//! across within `1e-9 / size`; and no patch past a face by more than `1e-12 size`
//! (`containment`, certified from the control points).
//!
//! What differs from the capi: the normal at a seam is the unit cross product of the
//! surface's first derivatives (the capi's `EvaluateNormal`), and the graph grader's Newton
//! walk evaluates with non-zero tangents (as `fork_ea59e9c_section_orders.rs` does).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::needless_range_loop,
    clippy::neg_cmp_op_on_partial_ord
)] // test helpers

use solidcore::blend::blend_setback::{
    certified_scale, containment, distances, ease_surface, fill_hole, fill_hole_to, EaseRamp, Edge,
    Face, Fill, FillOrders, Round,
};
use solidcore::blend::fillet_section::section::{GnFaces, GnSectionFsg};
use solidcore::error::SolidError;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::vector2d::{Point2, Vec2};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::b_spline_curve::{BSplineCurve, KnotType};
use solidcore::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, SurfParamType,
};
use solidcore::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use solidcore::surface::plane::Plane;
use solidcore::surface::surface::Surface;
use solidcore::Kernel;

fn unit(i: usize) -> Vec3 {
    let mut d = [0.0; 3];
    d[i] = 1.0;
    Vec3::new(d[0], d[1], d[2])
}

/// `box_corner_faces`.
fn box_corner_faces() -> Vec<Face> {
    (0..3)
        .map(|f| Face {
            point: Point3::new(0.0, 0.0, 0.0),
            normal: -unit(f),
            ..Face::default()
        })
        .collect()
}

/// `box_corner_edges`.
fn box_corner_edges(radii: [f64; 3]) -> Vec<Edge> {
    (0..3)
        .map(|a| Edge {
            away: unit(a),
            radius: radii[a],
            faces: [(a + 1) % 3, (a + 2) % 3],
        })
        .collect()
}

/// `axis_point`.
fn axis_point(a: usize, along: f64, f: usize, at_f: f64, g: usize, at_g: f64) -> Point3 {
    let mut p = [0.0; 3];
    p[a] = along;
    p[f] = at_f;
    p[g] = at_g;
    Point3::new(p[0], p[1], p[2])
}

/// `box_corner_round`: the round of radius r along axis a over `[s, s + len]`, u along it,
/// v across from its rail on face `f = (a + 1) % 3` to its rail on face `g = (a + 2) % 3`.
/// Order 1: the ball's circle, the rational quadratic arc. Order 2: the order-2 section at
/// thumbweight 0 between the two planes, in Bernstein form of degree 5 the points `R1`,
/// `(R1 + E) / 2`, `E`, `E`, `(E + R2) / 2`, `R2` with weights 1, 2/5, 1/10, 1/10, 2/5, 1.
fn box_corner_round(a: usize, r: f64, s: f64, len: f64, order: usize) -> BSplineSurface {
    let (f, g) = ((a + 1) % 3, (a + 2) % 3);
    let mut pts = Vec::new();
    let mut w = Vec::new();
    let nv = if order == 1 { 3 } else { 6 };
    for i in 0..2 {
        let t = s + f64::from(i) * len;
        let r1 = axis_point(a, t, f, 0.0, g, r);
        let r2 = axis_point(a, t, f, r, g, 0.0);
        let e = axis_point(a, t, f, 0.0, g, 0.0);
        if order == 1 {
            pts.extend([r1, e, r2]);
            w.extend([1.0, 0.5f64.sqrt(), 1.0]);
        } else {
            pts.extend([r1, (r1 + e) * 0.5, e, e, (e + r2) * 0.5, r2]);
            w.extend([1.0, 0.4, 0.1, 0.1, 0.4, 1.0]);
        }
    }
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 1,
        v_degree: nv - 1,
        control_points: &pts,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &[2, 2],
        v_multiplicities: &[nv, nv],
        u_knots: &[s, s + len],
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&w),
        uv_domain: None,
    })
    .unwrap()
}

fn line(dim: u64, a: Point3, b: Point3) -> BSplineCurve {
    BSplineCurve::create_line_segment(dim, a, b).unwrap()
}

/// `box_corner_gn_round`: the same order-2 round (thumbweight 0) built by the G^n section
/// generator (`SmGnSectionFSG`), from its centre line and rails (lines) on the faces, each
/// face a bilinear B-spline patch 20 square from the corner (uv = `(p.x, p.y) / 20` in its
/// axes). Its end section is checked against the closed form to 1e-12.
fn box_corner_gn_round(k: &Kernel, a: usize, r: f64, s: f64, len: f64) -> BSplineSurface {
    let (f, g) = ((a + 1) % 3, (a + 2) % 3);
    let l = 20.0;
    let plane = |face: usize| {
        let x = unit((face + 1) % 3) * (1.0 / l);
        let y = unit((face + 2) % 3) * (1.0 / l);
        let o = Point3::new(0.0, 0.0, 0.0);
        let srf =
            BSplineSurface::create_bilinear_surface(o, x * (l * l), y * (l * l), (x + y) * (l * l))
                .unwrap();
        (Surface::from(srf), x, y)
    };
    let (pf, xf, yf) = plane(f);
    let (pg, xg, yg) = plane(g);
    let c0 = axis_point(a, s, f, r, g, r);
    let c1 = axis_point(a, s + len, f, r, g, r);
    let r10 = axis_point(a, s, f, 0.0, g, r);
    let r11 = axis_point(a, s + len, f, 0.0, g, r);
    let r20 = axis_point(a, s, f, r, g, 0.0);
    let r21 = axis_point(a, s + len, f, r, g, 0.0);
    let uv = |p: Point3, x: Vec3, y: Vec3| Point3::new(p.dot(x), p.dot(y), 0.0);
    let centre = line(3, c0, c1);
    let mut rail1 = line(3, r10, r11);
    let mut rail2 = line(3, r20, r21);
    let uv1 = line(2, uv(r10, xf, yf), uv(r11, xf, yf));
    let uv2 = line(2, uv(r20, xg, yg), uv(r21, xg, yg));
    let at = uv(r10, xf, yf);
    let on = pf.evaluate_point(k, Point2::new(at.x, at.y)).unwrap();
    assert!(on.distance(r10) <= 1e-14);
    let out = GnSectionFsg::new(2, 0.0)
        .create_surface_from_curves(
            k,
            &centre,
            [&mut rail1, &mut rail2],
            1e-6,
            GnFaces {
                surfaces: [&pf, &pg],
                uv: [&uv1, &uv2],
            },
        )
        .unwrap();
    // the round is its definition; its net is the G^n section's B-spline
    let solidcore::surface::surface::SurfaceKind::ProceduralBlend(out) = out.into_kind() else {
        panic!("the G^n round is not its definition");
    };
    let out = out.net().copy();
    // its end section against the closed form
    let closed = box_corner_round(a, r, s, len, 2);
    let u0 = out.natural_uv_domain().u_interval().min();
    let mut off = 0.0f64;
    for j in 0..=8 {
        let v = f64::from(j) / 8.0;
        let p = out.evaluate_point(Point2::new(u0, v)).unwrap();
        let q = closed.evaluate_point(Point2::new(s, v)).unwrap();
        off = off.max(p.distance(q));
    }
    println!(
        "  SmGnSectionFSG round {a}: degree {} across, end section off the closed form by {off:.3e}",
        out.degree(SurfParamType::V)
    );
    assert!(off <= 1e-12, "round {a}: end section off by {off}");
    out
}

/// A surface's point and unit normal at `uv` (the capi's `EvaluatePoint` and
/// `EvaluateNormal`).
fn point_normal(k: &Kernel, s: &Surface, uv: Point2) -> Option<(Point3, Vec3)> {
    let (p, du, dv) = s.evaluate_1st_derivatives(k, uv, true, true).ok()?;
    Some((p, du.cross(dv).unitize().ok()?))
}

/// `seam_graph`: a surface crossed by the plane through `p` square to `b`: the curve's height
/// along `n` over the line `p + sigma w`, at `sigma = j step` (j = 1..7), walked from `uv` by
/// Newton. Its first four derivatives at 0, from the polynomial of degree 7 through
/// `h(0) = 0` and those seven.
#[allow(clippy::too_many_arguments, clippy::many_single_char_names)]
fn seam_graph(
    k: &Kernel,
    s: &Surface,
    mut uv: Point2,
    p: Point3,
    b: Vec3,
    w: Vec3,
    n: Vec3,
    step: f64,
) -> Option<[f64; 4]> {
    let mut m = [[0.0f64; 8]; 7];
    let along = |q: Point3, d: Vec3| (q.x - p.x) * d.x + (q.y - p.y) * d.y + (q.z - p.z) * d.z;
    for j in 1..=7usize {
        let sigma = j as f64 * step;
        let mut converged = false;
        for _ in 0..40 {
            if converged {
                break;
            }
            let (q, du, dv) = s.evaluate_1st_derivatives(k, uv, true, true).ok()?;
            let (f0, f1) = (along(q, b), along(q, w) - sigma);
            let (a00, a01, a10, a11) = (du.dot(b), dv.dot(b), du.dot(w), dv.dot(w));
            let det = a00 * a11 - a01 * a10;
            if det == 0.0 {
                return None;
            }
            let (ddu, ddv) = ((f0 * a11 - a01 * f1) / det, (a00 * f1 - a10 * f0) / det);
            uv = Point2::new(uv.x - ddu, uv.y - ddv);
            converged = ddu.abs() + ddv.abs() <= 1e-15 * (1.0 + uv.x.abs() + uv.y.abs());
        }
        let q = s.evaluate_point(k, uv).ok()?;
        let mut x = 1.0;
        let row = &mut m[j - 1];
        for cell in row.iter_mut().take(7) {
            x *= sigma;
            *cell = x;
        }
        row[7] = along(q, n);
    }
    for c in 0..7 {
        let mut piv = c;
        for r in c + 1..7 {
            if m[r][c].abs() > m[piv][c].abs() {
                piv = r;
            }
        }
        m.swap(c, piv);
        for r in c + 1..7 {
            let f = m[r][c] / m[c][c];
            for i in c..8 {
                let v = m[c][i];
                m[r][i] -= f * v;
            }
        }
    }
    let mut a = [0.0; 7];
    for c in (0..7).rev() {
        let mut v = m[c][7];
        for i in c + 1..7 {
            v -= m[c][i] * a[i];
        }
        a[c] = v / m[c][c];
    }
    Some([a[0], 2.0 * a[1], 6.0 * a[2], 24.0 * a[3]])
}

/// `seam_order`.
fn seam_order(diff: &[f64; 4], tol: &[f64; 4]) -> usize {
    let mut k = 0;
    while k < 4 && diff[k] <= tol[k] {
        k += 1;
    }
    k
}

/// `cross_curvature`: the normal curvature of `s` at `uv` in the direction of its tangent
/// `w` (`w`'s part in the tangent plane), from its first and second derivatives.
fn cross_curvature(k: &Kernel, s: &Surface, uv: Point2, w: Vec3) -> Option<f64> {
    let flags = EvaluateFlags {
        non_zero_tangents: false,
        ..EvaluateFlags::default()
    };
    let d = s.evaluate(k, uv, 2, 2, flags).ok()?;
    let (su, sv, suu, suv, svv) = (d[1][0], d[0][1], d[2][0], d[1][1], d[0][2]);
    let nrm = su.cross(sv).unitize().ok()?;
    let (g11, g12, g22) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let (b1, b2) = (w.dot(su), w.dot(sv));
    let det = g11 * g22 - g12 * g12;
    if !(det > 0.0) {
        return None;
    }
    let du = (b1 * g22 - b2 * g12) / det;
    let dv = (g11 * b2 - g12 * b1) / det;
    let d1 = su * du + sv * dv;
    let d2 = suu * (du * du) + suv * (2.0 * du * dv) + svv * (dv * dv);
    Some(nrm.dot(d2) / d1.dot(d1))
}

/// The Gaussian curvature of `s` at `uv`, from its first and second derivatives.
fn gaussian_curvature(k: &Kernel, s: &Surface, uv: Point2) -> Option<f64> {
    let flags = EvaluateFlags {
        non_zero_tangents: false,
        ..EvaluateFlags::default()
    };
    let d = s.evaluate(k, uv, 2, 2, flags).ok()?;
    let (su, sv, suu, suv, svv) = (d[1][0], d[0][1], d[2][0], d[1][1], d[0][2]);
    let nrm = su.cross(sv).unitize().ok()?;
    let (g11, g12, g22) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let (l, m, n) = (suu.dot(nrm), suv.dot(nrm), svv.dot(nrm));
    let det = g11 * g22 - g12 * g12;
    if !(det > 0.0) {
        return None;
    }
    Some((l * n - m * m) / det)
}

/// One side of a seam: the surface, its uv along the seam (t in [0, 1]) and a uv step into it.
struct SeamSide<'a> {
    s: &'a Surface,
    uv: Box<dyn Fn(f64) -> Point2 + 'a>,
    inside: Vec2,
}

/// `grade_seam`: the order the surfaces a and b meet to across their common boundary at nine
/// stations, the normals within 1e-12, and for order 2 the normal curvatures across within
/// `1e-9 / size`.
fn grade_seam(k: &Kernel, name: &str, a: &SeamSide<'_>, b: &SeamSide<'_>, size: f64, order: usize) {
    let tight = [1e-9, 1e-7, 1e-5, 1e-3];
    let (mut most, mut normals, mut curvatures) = ([0.0f64; 4], 0.0f64, 0.0f64);
    let mut ok = true;
    for st in 1..=9 {
        let t = f64::from(st) / 10.0;
        let h = 1e-4;
        let uv = (a.uv)(t);
        let station = (|| {
            let (p, n) = point_normal(k, a.s, uv)?;
            let p0 = a.s.evaluate_point(k, (a.uv)(t - h)).ok()?;
            let p1 = a.s.evaluate_point(k, (a.uv)(t + h)).ok()?;
            let along = (p1 - p0).unitize().ok()?;
            let mut w = n.cross(along).unitize().ok()?;
            let q =
                a.s.evaluate_point(
                    k,
                    Point2::new(uv.x + 1e-3 * a.inside.x, uv.y + 1e-3 * a.inside.y),
                )
                .ok()?;
            if (q - p).dot(w) < 0.0 {
                w = -w;
            }
            // the setback patches are small and bend hard: at 0.0005 size the degree-7 fit's
            // truncation is under the tight tolerances
            let step = 0.0005 * size;
            let ha = seam_graph(k, a.s, uv, p, along, w, n, step)?;
            let hb = seam_graph(k, b.s, (b.uv)(t), p, along, w, n, -step)?;
            let (_, nb) = point_normal(k, b.s, (b.uv)(t))?;
            let ka = cross_curvature(k, a.s, uv, w)?;
            let kb = cross_curvature(k, b.s, (b.uv)(t), w)?;
            Some((ha, hb, n.cross(nb).length(), (ka - kb).abs()))
        })();
        let Some((ha, hb, nn, kk)) = station else {
            ok = false;
            break;
        };
        normals = normals.max(nn);
        curvatures = curvatures.max(kk);
        for m in 0..4 {
            most[m] = most[m].max((ha[m] - hb[m]).abs());
        }
    }
    let reached = if ok {
        seam_order(&most, &tight) as i64
    } else {
        -1
    };
    println!(
        "  seam {name}: derivatives 1 to 4 differ by up to {:.3e}, {:.3e}, {:.3e}, {:.3e}: G{reached}; normals {normals:.3e} apart, curvatures across {curvatures:.3e}",
        most[0], most[1], most[2], most[3]
    );
    assert!(
        reached >= order as i64,
        "seam {name}: G{reached} < G{order}"
    );
    assert!(
        ok && normals <= 1e-12 && (order < 2 || curvatures <= 1e-9 / size),
        "seam {name}: normals {normals}, curvatures {curvatures}"
    );
}

/// `setback_box_corner`: the box corner's rounds of radii `radii`, set back by `distances`,
/// made to `round_order` (3: order 2 by the G^n section generator) and eased into the
/// order-2 section over `ease` before their ends when that is positive, filled to `order`.
fn setback_box_corner(radii: [f64; 3], round_order: usize, ease: f64, order: usize) {
    let k = Kernel::default();
    let faces = box_corner_faces();
    let mut setbacks = distances(&faces, &box_corner_edges(radii))
        .unwrap()
        .setbacks;
    assert_eq!(setbacks.len(), 3);
    if order == 1 {
        // a G1 fill is the graph fill (smlib#104), certified convex only past the least
        // scale of the setbacks that certifies it (the fork's capi `box_corner_g1_setbacks`)
        let scale = certified_scale(&k, &faces, &box_corner_edges(radii), &setbacks, None)
            .unwrap()
            .scale;
        assert!(scale >= 1.0);
        for x in &mut setbacks {
            *x *= scale;
        }
    }
    let len = 10.0;
    if order == 2 {
        // the G2 fill is certified convex only past the least scale of the setbacks that
        // certifies it (as the G1's is, certified_scale; #13775): grow to it
        let build = |scale: f64| -> bool {
            let mut rs = Vec::new();
            for a in 0..3 {
                let (r, sb) = (radii[a], setbacks[a] * scale);
                let mut own = if round_order == 3 {
                    box_corner_gn_round(&k, a, r, sb, len)
                } else {
                    box_corner_round(a, r, sb, len, round_order)
                };
                if ease > 0.0 {
                    let g2 = box_corner_round(a, r, sb, len, 2);
                    let ramp = [EaseRamp {
                        from: sb + ease,
                        to: sb,
                    }];
                    own = ease_surface(&own, &g2, SurfParamType::U, &ramp).unwrap();
                }
                rs.push(own);
            }
            let surfaces: Vec<Surface> = rs.iter().cloned().map(Surface::from).collect();
            let input: Vec<Round<'_>> = surfaces
                .iter()
                .map(|own| Round {
                    surface: own,
                    along: SurfParamType::U,
                    end: own
                        .natural_uv_domain_with_nurb(&k)
                        .unwrap()
                        .u_interval()
                        .min(),
                    corner_above: false,
                })
                .collect();
            fill_hole(&k, &faces, &input, order, 1e-9).is_ok()
        };
        assert!(
            build(12.0),
            "no setback up to 12 times the default certifies this corner"
        );
        let (mut lo, mut hi) = (1.0f64, 12.0f64);
        while hi - lo > 0.01 {
            let mid = 0.5 * (lo + hi);
            if build(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        for x in &mut setbacks {
            *x *= hi;
        }
    }
    let mut rounds = Vec::new();
    for a in 0..3 {
        let (r, s) = (radii[a], setbacks[a]);
        let mut own = if round_order == 3 {
            box_corner_gn_round(&k, a, r, s, len)
        } else {
            box_corner_round(a, r, s, len, round_order)
        };
        if ease > 0.0 {
            let g2 = box_corner_round(a, r, s, len, 2);
            let ramp = [EaseRamp {
                from: s + ease,
                to: s,
            }];
            own = ease_surface(&own, &g2, SurfParamType::U, &ramp).unwrap();
        }
        rounds.push(Surface::from(own));
    }
    let input: Vec<Round<'_>> = rounds
        .iter()
        .map(|own| Round {
            surface: own,
            along: SurfParamType::U,
            end: own
                .natural_uv_domain_with_nurb(&k)
                .unwrap()
                .u_interval()
                .min(),
            corner_above: false,
        })
        .collect();
    let fill = fill_hole(&k, &faces, &input, order, 1e-9);
    match &fill {
        Ok(f) => println!(
            "  setbacks {:.9}, {:.9}, {:.9}; fill status 0 (no refusal), interior degree {}",
            setbacks[0], setbacks[1], setbacks[2], f.degree
        ),
        Err(e) => println!(
            "  setbacks {:.9}, {:.9}, {:.9}; fill status {} ({})",
            setbacks[0],
            setbacks[1],
            setbacks[2],
            e.error.sm_status().unwrap_or(0),
            e.reason.unwrap_or("no refusal")
        ),
    }
    let fill = fill.unwrap();
    let size = setbacks.iter().copied().fold(f64::MIN, f64::max);
    let ends: Vec<f64> = input.iter().map(|r| r.end).collect();
    let orders = FillOrders {
        rounds: order,
        faces: order,
    };
    grade_box_fill(
        &k,
        &faces,
        &fill,
        &rounds,
        &ends,
        size,
        orders,
        round_order,
        true,
    );
}

/// A box corner's fill graded as the fork grades it (`setback_box_corner`): its six patches;
/// each setback patch's end row on its round's section (`rounds`, their end sections at
/// `ends`, made to `round_order`) and its spring sides on their faces (`faces`: the box
/// corner's planes, out of the material either way) to `1e-12 size`; every seam by the graph
/// grader, to `orders.faces` at the faces and to `orders.rounds` elsewhere; no patch past a
/// face into the material by more than `1e-12 size` (certified; `convex`: the material
/// behind the faces, else, a pocket's, in front of them); a graph fill's Gaussian curvature
/// not negative; and a G2 fill's seam with its round parabolic.
#[allow(clippy::too_many_arguments)] // the fill, what it was made of, and how it is graded
fn grade_box_fill(
    k: &Kernel,
    faces: &[Face],
    fill: &Fill,
    rounds: &[Surface],
    ends: &[f64],
    size: f64,
    orders: FillOrders,
    round_order: usize,
    convex: bool,
) {
    assert_eq!(fill.patches.len(), 6);
    let planes: Vec<Surface> = (0..3)
        .map(|f| {
            Surface::from(
                Plane::create_canonical(&Axis2Placement::new(
                    Point3::new(0.0, 0.0, 0.0),
                    unit((f + 1) % 3),
                    unit((f + 2) % 3),
                ))
                .unwrap(),
            )
        })
        .collect();
    let patches: Vec<Surface> = fill.patches.iter().cloned().map(Surface::from).collect();
    let round_surfaces = rounds;
    let at = |x: f64, y: f64| Point2::new(x, y);
    let origin = |_: f64| Point2::new(0.0, 0.0);
    for m in 0..3 {
        let sp = &fill.patches[m];
        let rnd = fill.round[m];
        let round = &rounds[rnd];
        let rev = fill.reversed[m];
        let end = ends[rnd];
        let (fa, fb) = (&faces[fill.face[m]], &faces[fill.face[(m + 1) % 3]]);
        // the end row is the round's section, and the spring sides lie on their faces
        let (mut row, mut spring) = (0.0f64, 0.0f64);
        for j in 0..=8 {
            let t = f64::from(j) / 8.0;
            let p = sp.evaluate_point(at(0.0, t)).unwrap();
            let q = round
                .evaluate_point(k, at(end, if rev { 1.0 - t } else { t }))
                .unwrap();
            let pa = sp.evaluate_point(at(t, 0.0)).unwrap();
            let pb = sp.evaluate_point(at(t, 1.0)).unwrap();
            row = row.max(p.distance(q));
            spring = spring
                .max((pa - fa.point).dot(fa.normal).abs())
                .max((pb - fb.point).dot(fb.normal).abs());
        }
        println!(
            "  setback patch {m}: end row off its round's section by {row:.3e}, spring sides off their faces by {spring:.3e}"
        );
        assert!(row <= 1e-12 * size && spring <= 1e-12 * size);
        let sps = &patches[m];
        let side = |s, uv: Box<dyn Fn(f64) -> Point2>, inside| SeamSide { s, uv, inside };
        // the round's end section
        grade_seam(
            k,
            &format!("round {rnd} / setback {m}"),
            &side(sps, Box::new(move |t| at(0.0, t)), Vec2::new(1.0, 0.0)),
            &side(
                &round_surfaces[rnd],
                Box::new(move |t| at(end, if rev { 1.0 - t } else { t })),
                Vec2::new(1.0, 0.0),
            ),
            size,
            orders.rounds,
        );
        // the spring curves' halves
        grade_seam(
            k,
            &format!("setback {m} / face {}", fill.face[m]),
            &side(sps, Box::new(move |t| at(t, 0.0)), Vec2::new(0.0, 1.0)),
            &side(&planes[fill.face[m]], Box::new(origin), Vec2::new(0.0, 0.0)),
            size,
            orders.faces,
        );
        grade_seam(
            k,
            &format!("setback {m} / face {}", fill.face[(m + 1) % 3]),
            &side(sps, Box::new(move |t| at(t, 1.0)), Vec2::new(0.0, -1.0)),
            &side(
                &planes[fill.face[(m + 1) % 3]],
                Box::new(origin),
                Vec2::new(0.0, 0.0),
            ),
            size,
            orders.faces,
        );
        // the inner curve's halves, against interior parts m and m + 1
        let (im, in1) = (&patches[3 + m], &patches[3 + (m + 1) % 3]);
        grade_seam(
            k,
            &format!("setback {m} / interior {m}"),
            &side(
                sps,
                Box::new(move |t| at(1.0, 0.5 * t)),
                Vec2::new(-1.0, 0.0),
            ),
            &side(
                im,
                Box::new(move |t| at(1.0, 1.0 - t)),
                Vec2::new(-1.0, 0.0),
            ),
            size,
            orders.rounds,
        );
        grade_seam(
            k,
            &format!("setback {m} / interior {}", (m + 1) % 3),
            &side(
                sps,
                Box::new(move |t| at(1.0, 0.5 + 0.5 * t)),
                Vec2::new(-1.0, 0.0),
            ),
            &side(in1, Box::new(move |t| at(t, 1.0)), Vec2::new(0.0, -1.0)),
            size,
            orders.rounds,
        );
        // the spoke between interior parts m and m + 1
        grade_seam(
            k,
            &format!("interior {m} / interior {}", (m + 1) % 3),
            &side(im, Box::new(move |t| at(t, 0.0)), Vec2::new(0.0, 1.0)),
            &side(in1, Box::new(move |t| at(0.0, t)), Vec2::new(1.0, 0.0)),
            size,
            orders.rounds,
        );
    }
    let worst = containment(k, fill, faces, convex, 1e-12 * size).unwrap();
    println!("  stands past a face by at most {worst:.3e} (certified)");
    assert!(worst <= 1e-12 * size);
    // a graph fill (G1 at the faces: the G1 fill, and the fill G2 to circular rounds,
    // #13830) is held convex: the Gaussian curvature of every patch is not negative (sampled
    // here; the fill is certified on its Bernstein coefficients before it is returned). The
    // fill G2 at its faces too is the least-energy one, not held convex so (#2347)
    let graph = orders.faces == 1;
    let mut least = f64::MAX;
    for (p, patch) in patches.iter().enumerate().filter(|_| graph) {
        for i in 0..=16 {
            for j in 0..=16 {
                let uv = at(f64::from(i) / 16.0, f64::from(j) / 16.0);
                // only the patch's boundary may hold a degenerate point (a corner where
                // the setback's sides meet); inside, the curvature must evaluate
                let on_boundary = i == 0 || i == 16 || j == 0 || j == 16;
                let Some(kg) = gaussian_curvature(k, patch, uv) else {
                    assert!(
                        on_boundary,
                        "patch {p} at {uv:?}: no curvature inside the patch"
                    );
                    continue;
                };
                least = least.min(kg);
                assert!(
                    kg >= -1e-9 / (size * size),
                    "patch {p} at {uv:?}: Gaussian curvature {kg:e}"
                );
            }
        }
    }
    if graph {
        println!("  least Gaussian curvature over the fill {least:.3e}");
    }
    // a G2 fill's seam with its round is parabolic: the round is its section swept
    // along a line (degree 1 along, so its Gaussian curvature is 0; an eased round's
    // law `10 s^3 - 15 s^4 + 6 s^5` is flat to second order at `to`, so its jets at
    // the end row are the swept section's), and the fill's rows 0..=2, taken from the
    // round's geometry (#14041), carry those jets to the seam whatever the interior
    // solve chooses: the fill's K on the seam u = 0 is 0. Exact rational arithmetic
    // on the returned net finds K exactly 0 at 129 stations — more than the
    // curvature numerator's degree, so the identity holds on the whole seam — and the
    // sampled residual is f64 evaluation rounding alone. #13775's certificate will
    // prove this as an identity of the definition; this keeps it on the returned net.
    // The G^n round (order 3, cubic Hermite along) is not derived here.
    if orders.rounds == 2 && round_order <= 2 {
        let mut worst = 0.0f64;
        for m in 0..3 {
            for j in 0..=16 {
                let uv = at(0.0, f64::from(j) / 16.0);
                let kg = gaussian_curvature(k, &patches[m], uv).unwrap_or_else(|| {
                    panic!("strip {m} at {uv:?}: no curvature on its round seam")
                });
                worst = worst.max(kg.abs());
                assert!(
                    kg.abs() <= 1e-11 / (size * size),
                    "strip {m} at {uv:?}: Gaussian curvature {kg:e} on its round seam, \
                     the parabolic identity broken"
                );
            }
        }
        println!("  worst |K| on the round seams {worst:.3e}");
    }
}

/// `setback_distances_box_corner`: the setbacks by the owner's rule, `max(1.5 r, least +
/// 0.25 r)`. Equal radii 2: least 2, setback 3. Radii 2, 3, 4 along x, y, z: least 4, 4, 3,
/// setbacks 4.5, 4.75 and 6. A face between three edges is refused, with its reason.
#[test]
fn distances_box_corner() {
    let faces = box_corner_faces();
    let d = distances(&faces, &box_corner_edges([2.0, 2.0, 2.0])).unwrap();
    assert_eq!(d.setbacks.len(), 3);
    for i in 0..3 {
        assert!((d.setbacks[i] - 3.0).abs() <= 1e-15 && (d.least[i] - 2.0).abs() <= 1e-15);
    }
    let d = distances(&faces, &box_corner_edges([2.0, 3.0, 4.0])).unwrap();
    let (want, want_least) = ([4.5, 4.75, 6.0], [4.0, 4.0, 3.0]);
    for i in 0..3 {
        println!(
            "  edge {i}: least {:.17}, setback {:.17}",
            d.least[i], d.setbacks[i]
        );
        assert!((d.setbacks[i] - want[i]).abs() <= 1e-15);
        assert!((d.least[i] - want_least[i]).abs() <= 1e-14);
    }
    // a face between three edges is no corner of the rule
    let mut bad = box_corner_edges([2.0, 2.0, 2.0]);
    bad[0].faces[0] = 0;
    let refusal = distances(&faces, &bad).unwrap_err();
    assert!(matches!(refusal.error, SolidError::InvalidInput { .. }));
    let why = refusal.reason.expect("a reason");
    println!("  refused: {why}");
}

/// Three rounds r 2 meeting at a box corner, filled to G1.
#[test]
fn box_corner_g1() {
    setback_box_corner([2.0, 2.0, 2.0], 1, 0.0, 1);
}

/// The same rounds eased into the order-2 section over 2 before their setbacks, filled to G2.
#[test]
fn box_corner_g2_eased() {
    setback_box_corner([2.0, 2.0, 2.0], 1, 2.0, 2);
}

/// A G2 fill at the corner's default setbacks is refused where its convexity certificate
/// does not hold (the fills there carry residual saddles; #13775): the refusal names the
/// certificate, as the G1's does at its own least setbacks.
#[test]
fn box_corner_g2_rounds_refused_at_the_default_setbacks() {
    let k = Kernel::default();
    let faces = box_corner_faces();
    let setbacks = distances(&faces, &box_corner_edges([2.0, 2.0, 2.0]))
        .unwrap()
        .setbacks;
    let rounds: Vec<Surface> = (0..3)
        .map(|a| Surface::from(box_corner_round(a, 2.0, setbacks[a], 10.0, 2)))
        .collect();
    let input: Vec<Round<'_>> = rounds
        .iter()
        .map(|own| Round {
            surface: own,
            along: SurfParamType::U,
            end: own
                .natural_uv_domain_with_nurb(&k)
                .unwrap()
                .u_interval()
                .min(),
            corner_above: false,
        })
        .collect();
    let refusal = fill_hole(&k, &faces, &input, 2, 1e-9).unwrap_err();
    assert!(
        refusal
            .reason
            .unwrap_or_default()
            .contains("no G2 fill up to degree 9 is certified convex"),
        "{refusal:?}"
    );
}

/// Order-2 rounds r 2 (no ease), filled to G2.
#[test]
fn box_corner_g2_rounds() {
    setback_box_corner([2.0, 2.0, 2.0], 2, 0.0, 2);
}

/// Order-2 rounds r 2 as the G^n section generator builds them (degree 7 across, cubic
/// Hermite along), filled to G2.
#[test]
fn box_corner_g2_gn_section_rounds() {
    setback_box_corner([2.0, 2.0, 2.0], 3, 0.0, 2);
}

/// Rounds r 2, 3, 4 along x, y, z: no ball touches all three faces and rounds, so the corner
/// is set back and filled to G1.
#[test]
fn box_corner_unequal_g1() {
    setback_box_corner([2.0, 3.0, 4.0], 1, 0.0, 1);
}

/// A G2 fill of circular rounds not eased first is refused: they meet their faces only to G1.
#[test]
fn g2_fill_of_uneased_rounds_refused() {
    let faces = box_corner_faces();
    let rounds: Vec<Surface> = (0..3)
        .map(|a| Surface::from(box_corner_round(a, 2.0, 3.0, 10.0, 1)))
        .collect();
    let input: Vec<Round<'_>> = rounds
        .iter()
        .map(|s| Round {
            surface: s,
            along: SurfParamType::U,
            end: 3.0,
            corner_above: false,
        })
        .collect();
    let refusal = fill_hole(&Kernel::default(), &faces, &input, 2, 1e-9).unwrap_err();
    assert!(matches!(refusal.error, SolidError::InvalidInput { .. }));
    let why = refusal.reason.expect("a reason");
    println!("  refused: {why}");
}

// ---- the fill is the rounds' geometry's, not their parametrization's ----
// (tangency-labs/solidcore#2697)

/// `C(n, k)`.
fn choose(n: usize, k: usize) -> f64 {
    let mut c: u64 = 1;
    for i in 0..k as u64 {
        c = c * (n as u64 - i) / (i + 1);
    }
    c as f64
}

/// The product of two polynomials in Bernstein form on `[0, 1]`, in Bernstein form.
fn bernstein_product(a: &[f64], b: &[f64]) -> Vec<f64> {
    let (p, q) = (a.len() - 1, b.len() - 1);
    let mut c = vec![0.0; p + q + 1];
    for (i, &ai) in a.iter().enumerate() {
        for (j, &bj) in b.iter().enumerate() {
            c[i + j] += choose(p, i) * choose(q, j) / choose(p + q, i + j) * ai * bj;
        }
    }
    c
}

/// A polynomial in Bernstein form raised to degree `deg` (at least its own).
fn bernstein_raised(a: &[f64], deg: usize) -> Vec<f64> {
    let mut a = a.to_vec();
    while a.len() - 1 < deg {
        let p = a.len() - 1;
        let mut b = vec![0.0; p + 2];
        b[0] = a[0];
        b[p + 1] = a[p];
        for i in 1..=p {
            let t = i as f64 / (p + 1) as f64;
            b[i] = t * a[i - 1] + (1.0 - t) * a[i];
        }
        a = b;
    }
    a
}

/// `box_corner_round` with its across parameter moved by a Moebius map (the fork's
/// `setback_fill_is_the_geometry_across`): column j's weights times `rho^j`, the same
/// surface.
fn box_corner_round_moved(
    a: usize,
    r: f64,
    s: f64,
    len: f64,
    order: usize,
    rho: f64,
) -> BSplineSurface {
    let own = box_corner_round(a, r, s, len, order);
    let c = own.canonical().unwrap();
    let nv = c.v_degree + 1;
    let w: Vec<f64> = c
        .weights
        .iter()
        .enumerate()
        .map(|(i, &w)| w * det::powi(rho, (i % nv) as i32))
        .collect();
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: c.u_degree,
        v_degree: c.v_degree,
        control_points: &c.control_points,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &c.u_multiplicities,
        v_multiplicities: &c.v_multiplicities,
        u_knots: &c.u_knots,
        v_knots: &c.v_knots,
        knot_type: KnotType::Unspecified,
        weights: Some(&w),
        uv_domain: None,
    })
    .unwrap()
}

/// `box_corner_round` with its across parameter moved by a Moebius map that changes along it:
/// column j's homogeneous points (linear along) times `m(u)^j`, m linear from `rho0` at the
/// end section to `rho1` at the far end, of degree `q + 1` along (q its degree across). Each
/// section is the same curve at another parameter, so the surface is the same.
fn box_corner_round_moved_along(
    a: usize,
    r: f64,
    s: f64,
    len: f64,
    order: usize,
    rho0: f64,
    rho1: f64,
) -> BSplineSurface {
    let own = box_corner_round(a, r, s, len, order);
    let c = own.canonical().unwrap();
    assert_eq!(c.u_degree, 1);
    let nv = c.v_degree + 1;
    let deg = nv;
    let mut rows = vec![vec![[0.0f64; 4]; nv]; deg + 1];
    for j in 0..nv {
        let mut power = vec![1.0];
        for _ in 0..j {
            power = bernstein_product(&power, &[rho0, rho1]);
        }
        for comp in 0..4 {
            let at = |i: usize| {
                let (p, w) = (c.control_points[i * nv + j], c.weights[i * nv + j]);
                [p.x * w, p.y * w, p.z * w, w][comp]
            };
            let along = bernstein_raised(&bernstein_product(&power, &[at(0), at(1)]), deg);
            for (i, x) in along.into_iter().enumerate() {
                rows[i][j][comp] = x;
            }
        }
    }
    let (mut pts, mut w) = (Vec::new(), Vec::new());
    for h in rows.iter().flatten() {
        pts.push(Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
        w.push(h[3]);
    }
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: deg,
        v_degree: nv - 1,
        control_points: &pts,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &[deg + 1, deg + 1],
        v_multiplicities: &[nv, nv],
        u_knots: &[s, s + len],
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&w),
        uv_domain: None,
    })
    .unwrap()
}

/// The fork's `box_corner_round_reparametrized`: `box_corner_round` over the same stretch of
/// its edge in another parameter along it, quadratic along, its middle row of sections at
/// `s + mid len` and that row's weights times `wmid`: the same surface, its rails and sections
/// the same curves, at another speed along (not constant unless `mid = 1/2`, `wmid = 1`).
fn box_corner_round_reparametrized(
    a: usize,
    r: f64,
    s: f64,
    len: f64,
    order: usize,
    mid: f64,
    wmid: f64,
) -> BSplineSurface {
    let lin = box_corner_round(a, r, s, len, order);
    let c = lin.canonical().unwrap();
    assert_eq!(c.u_degree, 1);
    let nv = c.v_degree + 1;
    let (mut pts, mut w) = (Vec::new(), Vec::new());
    for (share, rho) in [(0.0, 1.0), (mid, wmid), (1.0, 1.0)] {
        for j in 0..nv {
            // the first row, at s, moved along the edge
            let p = c.control_points[j];
            let mut x = [p.x, p.y, p.z];
            x[a] = s + share * len;
            pts.push(Point3::new(x[0], x[1], x[2]));
            w.push(rho * c.weights[j]);
        }
    }
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 2,
        v_degree: nv - 1,
        control_points: &pts,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &[3, 3],
        v_multiplicities: &[nv, nv],
        u_knots: &[s, s + len],
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&w),
        uv_domain: None,
    })
    .unwrap()
}

/// The box corner's setbacks for rounds of `radii`: the owner's rule, and for a G1 fill grown
/// to the least scale that certifies it convex (the fork's capi `box_corner_g1_setbacks`).
fn corner_setbacks(k: &Kernel, radii: [f64; 3], order: usize) -> Vec<f64> {
    let faces = box_corner_faces();
    let mut setbacks = distances(&faces, &box_corner_edges(radii))
        .unwrap()
        .setbacks;
    if order == 1 {
        let scale = certified_scale(k, &faces, &box_corner_edges(radii), &setbacks, None)
            .unwrap()
            .scale;
        assert!(scale >= 1.0);
        for x in &mut setbacks {
            *x *= scale;
        }
    }
    setbacks
}

/// The setbacks the geometric default grown to the least at which the fill of `orders` of
/// rounds of `section`'s order certifies convex (the G1 by `certified_scale`, the G2 and the
/// fill G2 to circular rounds by a bisection on the grid of hundredths over the same
/// rounds: the convexity certificate needs the corner's room, #13775; the rounds moved or
/// reparametrized are the same geometry and certify at the same setbacks).
fn certifying_setbacks(
    k: &Kernel,
    radii: [f64; 3],
    orders: FillOrders,
    section: usize,
) -> Vec<f64> {
    if orders == G1 {
        return corner_setbacks(k, radii, 1);
    }
    let base = corner_setbacks(k, radii, section.max(1));
    let certifies = |scale: f64| -> bool {
        let rounds: Vec<BSplineSurface> = (0..3)
            .map(|a| box_corner_round(a, radii[a], base[a] * scale, 10.0, section))
            .collect();
        fill_of(k, &rounds, orders).is_ok()
    };
    assert!(
        certifies(12.0),
        "no setback up to 12 times the default certifies this corner"
    );
    // the least certifying scale on the grid of hundredths whose neighbour below fails
    let (mut lo, mut hi) = (1.0f64, 12.0f64);
    while hi - lo > 0.01 {
        let mid = 0.5 * (lo + hi);
        if certifies(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    base.iter().map(|&x| x * hi).collect()
}

/// The box corner's fill to `orders` of `rounds` (u along each, from its end section at its
/// least u, the corner below it) at the fork's tolerance 1e-9, or why it is refused.
fn fill_of(k: &Kernel, rounds: &[BSplineSurface], orders: FillOrders) -> Result<Fill, String> {
    fill_on(k, &box_corner_faces(), rounds, orders)
}

/// [`fill_of`] between `faces`.
fn fill_on(
    k: &Kernel,
    faces: &[Face],
    rounds: &[BSplineSurface],
    orders: FillOrders,
) -> Result<Fill, String> {
    let surfaces: Vec<Surface> = rounds.iter().cloned().map(Surface::from).collect();
    let input: Vec<Round<'_>> = surfaces
        .iter()
        .map(|own| Round {
            surface: own,
            along: SurfParamType::U,
            end: own
                .natural_uv_domain_with_nurb(k)
                .unwrap()
                .u_interval()
                .min(),
            corner_above: false,
        })
        .collect();
    let fill = fill_hole_to(k, faces, &input, orders, 1e-9)
        .map_err(|e| format!("refused ({})", e.reason.unwrap_or("no reason")))?;
    assert_eq!(fill.patches.len(), 6);
    Ok(fill)
}

/// How far two fills of one corner lie apart, patch for patch, at 9 x 9 parameters of each.
fn fill_gap(a: &Fill, b: &Fill) -> f64 {
    assert_eq!(
        (&a.round, &a.face, &a.reversed),
        (&b.round, &b.face, &b.reversed)
    );
    assert_eq!(a.patches.len(), b.patches.len());
    let mut worst = 0.0f64;
    for (pa, pb) in a.patches.iter().zip(&b.patches) {
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = Point2::new(f64::from(i) / 8.0, f64::from(j) / 8.0);
                let (p, q) = (
                    pa.evaluate_point(uv).unwrap(),
                    pb.evaluate_point(uv).unwrap(),
                );
                worst = worst.max(p.distance(q));
            }
        }
    }
    worst
}

/// The box corner's rounds r 2, 3, 4 (sections of `box_corner_round`'s `section`) at the
/// setbacks a fill to `orders` takes (G1: grown to the least scale that certifies it convex;
/// otherwise the rule's), filled once as they are and once with their sections moved across by a
/// Moebius map (`w_j rho0^j`, and with `rho1` one changing along them from `rho0` at the end
/// section to `rho1` at the far end): the same surfaces at another parameter across. Returns how
/// far the two fills lie apart, patch for patch, against `1e-12` of the corner's size, or why the
/// moved rounds' fill is refused. The rounds as they are must fill.
fn fill_moved_across(
    orders: FillOrders,
    section: usize,
    rho0: f64,
    rho1: Option<f64>,
) -> Result<(f64, f64), String> {
    let k = Kernel::default();
    let radii = [2.0, 3.0, 4.0];
    let setbacks = certifying_setbacks(&k, radii, orders, section);
    let size = setbacks.iter().copied().fold(f64::MIN, f64::max);
    let rounds = |moved: bool| -> Vec<BSplineSurface> {
        (0..3)
            .map(|a| {
                let (r, s) = (radii[a], setbacks[a]);
                match (moved, rho1) {
                    (false, _) => box_corner_round(a, r, s, 10.0, section),
                    (true, None) => box_corner_round_moved(a, r, s, 10.0, section, rho0),
                    (true, Some(rho1)) => {
                        box_corner_round_moved_along(a, r, s, 10.0, section, rho0, rho1)
                    }
                }
            })
            .collect()
    };
    let own = fill_of(&k, &rounds(false), orders)
        .unwrap_or_else(|why| panic!("the rounds as they are: {why}"));
    let other = fill_of(&k, &rounds(true), orders)?;
    Ok((fill_gap(&own, &other), 1e-12 * size))
}

/// [`fill_moved_across`]'s case, graded: the same fill to `1e-12` of the corner's size.
fn assert_fill_moved_across(orders: FillOrders, section: usize, rho0: f64, rho1: Option<f64>) {
    let name = format!(
        "{orders:?}, the rounds moved across by {rho0}^j{}",
        rho1.map_or(String::new(), |r| format!(", changing along to {r}^j"))
    );
    let (gap, tol) = fill_moved_across(orders, section, rho0, rho1)
        .unwrap_or_else(|why| panic!("{name}: the fill is {why}"));
    println!("  {name}: the fill off by {gap:.3e} (allowed {tol:.1e})");
    assert!(gap <= tol, "{name}: the fill is off by {gap:e}");
}

const G1: FillOrders = FillOrders {
    rounds: 1,
    faces: 1,
};
const G2: FillOrders = FillOrders {
    rounds: 2,
    faces: 2,
};

/// The fill is the rounds' geometry's across them (the fork's
/// `setback_fill_is_the_geometry_across`, known failing in its `archive/wip/85c-curved-setback`):
/// the G1 fill of circular rounds r 2, 3, 4, their sections moved across by `1.7^j`.
#[test]
fn fill_is_the_geometry_across() {
    assert_fill_moved_across(G1, 1, 1.7, None);
}

/// As [`fill_is_the_geometry_across`], moved only by `1.001^j`: the setbacks are the least that
/// certify, so the fill of rounds moved further (`1.003^j` already) may be refused; this one is
/// still certified convex, and it is the fill's distance that is graded.
#[test]
fn fill_is_the_geometry_across_mildly() {
    assert_fill_moved_across(G1, 1, 1.001, None);
}

/// As [`fill_is_the_geometry_across`], the map changing along the rounds, `1.7^j` at the end
/// section to `1.2^j` at the far end: the rows' derivatives along move too.
#[test]
fn fill_is_the_geometry_across_changing_along() {
    assert_fill_moved_across(G1, 1, 1.7, Some(1.2));
}

/// The G2 fill of order-2 rounds r 2, 3, 4, their sections moved across by `1.7^j`.
#[test]
fn g2_fill_is_the_geometry_across() {
    assert_fill_moved_across(G2, 2, 1.7, None);
}

/// As [`g2_fill_is_the_geometry_across`], the map changing along the rounds (`1.7^j` to
/// `1.2^j`): the rows' first and second derivatives along move too.
#[test]
fn g2_fill_is_the_geometry_across_changing_along() {
    assert_fill_moved_across(G2, 2, 1.7, Some(1.2));
}

/// The fill G2 to circular rounds and G1 to the faces: its rows come from the arc about the
/// ball's centre already, its setback patches' speed across from the spoke, which must be the
/// geometry's too. The circles moved across by `1.7^j`.
#[test]
fn g2_fill_is_the_geometry_across_beside_circles() {
    assert_fill_moved_across(
        FillOrders {
            rounds: 2,
            faces: 1,
        },
        1,
        1.7,
        None,
    );
}

/// The fill is the rounds' geometry's along them (the fork's `setback_fill_is_the_geometry_s`,
/// fork main `8eac63c`): the same rounds linear along their edges and in other parameters along
/// them (polynomial, the middle row at 0.3 of the way; rational, at 0.65 with weight 2.5: other
/// speeds and accelerations at their ends), and for G2 also the circles eased into the order-2
/// sections over 2 before their ends (the sections there the order-2 ones, flat to second
/// order), give the same fill, patch for patch, at every (u, v) to `1e-12` of its size.
#[test]
fn fill_is_the_geometry_s() {
    let k = Kernel::default();
    let radii = [2.0, 3.0, 4.0];
    for order in [1, 2] {
        // the least setbacks at which every parameterization certifies convex: the
        // eased circles are another geometry than the plain rounds and may need more
        // room than they do (#13775)
        let orders = FillOrders {
            rounds: order,
            faces: order,
        };
        let base = corner_setbacks(&k, radii, order);
        let setbacks = if order == 1 {
            base
        } else {
            let rounds_at = |scale: f64, how: usize| -> Vec<BSplineSurface> {
                (0..3)
                    .map(|a| {
                        let (r, sb) = (radii[a], base[a] * scale);
                        match how {
                            0 => box_corner_round(a, r, sb, 10.0, order),
                            1 => box_corner_round_reparametrized(a, r, sb, 10.0, order, 0.3, 1.0),
                            2 => box_corner_round_reparametrized(a, r, sb, 10.0, order, 0.65, 2.5),
                            _ => {
                                let ramp = [EaseRamp {
                                    from: sb + 2.0,
                                    to: sb,
                                }];
                                let circle = box_corner_round(a, r, sb, 10.0, 1);
                                let g2 = box_corner_round(a, r, sb, 10.0, 2);
                                ease_surface(&circle, &g2, SurfParamType::U, &ramp).unwrap()
                            }
                        }
                    })
                    .collect()
            };
            let all_certify = |scale: f64| -> bool {
                (0..4usize).all(|how| fill_of(&k, &rounds_at(scale, how), orders).is_ok())
            };
            assert!(
                all_certify(12.0),
                "G{order}: no setback up to 12 times the default certifies every parameterization"
            );
            let (mut lo, mut hi) = (1.0f64, 12.0f64);
            while hi - lo > 0.01 {
                let mid = 0.5 * (lo + hi);
                if all_certify(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            base.iter().map(|&x| x * hi).collect()
        };
        let size = setbacks.iter().copied().fold(f64::MIN, f64::max);
        let rounds = |how: usize| -> Vec<BSplineSurface> {
            (0..3)
                .map(|a| {
                    let (r, s) = (radii[a], setbacks[a]);
                    match how {
                        0 => box_corner_round(a, r, s, 10.0, order),
                        1 => box_corner_round_reparametrized(a, r, s, 10.0, order, 0.3, 1.0),
                        2 => box_corner_round_reparametrized(a, r, s, 10.0, order, 0.65, 2.5),
                        _ => {
                            let ramp = [EaseRamp {
                                from: s + 2.0,
                                to: s,
                            }];
                            let circle = box_corner_round(a, r, s, 10.0, 1);
                            let g2 = box_corner_round(a, r, s, 10.0, 2);
                            ease_surface(&circle, &g2, SurfParamType::U, &ramp).unwrap()
                        }
                    }
                })
                .collect()
        };
        let own = fill_of(&k, &rounds(0), orders).unwrap();
        let ways: &[(usize, &str)] = if order == 1 {
            &[(1, "polynomial"), (2, "rational")]
        } else {
            &[(1, "polynomial"), (2, "rational"), (3, "eased")]
        };
        for &(how, name) in ways {
            let other = fill_of(&k, &rounds(how), orders)
                .unwrap_or_else(|why| panic!("G{order}, the rounds {name}: {why}"));
            let gap = fill_gap(&own, &other);
            println!("  G{order}: the rounds {name} along: the fill off by {gap:.3e}");
            assert!(
                gap <= 1e-12 * size,
                "G{order}, the rounds {name} along: the fill is off by {gap:e}"
            );
        }
    }
}

/// The fill G2 to circular rounds and G1 to the faces (#13830) on the box corner of circular
/// rounds of `radii`, or (`pocket`) on the pocket's concave corner, the material outside the
/// octant (its rounds the same arcs, its faces' normals turned): at the owner's rule's
/// setbacks, or where the fill is not certified convex there, at the least scale of them on
/// the grid of hundredths at which it is, as the setback corner grows them. The corner
/// builds only where some setback up to twice the rule's certifies (the growth refuses
/// past that, `grow_curved`). The fill there is graded as the fork grades its box corners
/// ([`grade_box_fill`]): G2 at the rounds' end sections and between its own parts, G1 at
/// the faces.
fn g2_beside_circles(radii: [f64; 3], pocket: bool) {
    let k = Kernel::default();
    let faces: Vec<Face> = (0..3)
        .map(|f| Face {
            point: Point3::new(0.0, 0.0, 0.0),
            normal: unit(f) * if pocket { 1.0 } else { -1.0 },
            ..Face::default()
        })
        .collect();
    let orders = FillOrders {
        rounds: 2,
        faces: 1,
    };
    let base = distances(&faces, &box_corner_edges(radii))
        .unwrap()
        .setbacks;
    let rounds_at = |scale: f64| -> Vec<BSplineSurface> {
        (0..3)
            .map(|a| box_corner_round(a, radii[a], base[a] * scale, 10.0, 1))
            .collect()
    };
    // the least certifying scale on the grid of hundredths whose neighbour below fails (the
    // growth's own search is on thousandths; this keeps the test short)
    let certifies = |scale: f64| fill_on(&k, &faces, &rounds_at(scale), orders).is_ok();
    let expect = if certifies(1.0) {
        1.0
    } else {
        assert!(
            certifies(2.0),
            "{radii:?} (pocket {pocket}): no setback up to twice the rule's certifies"
        );
        let (mut lo, mut hi) = (100, 200);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if certifies(f64::from(mid) / 100.0) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        f64::from(hi) / 100.0
    };
    let fill = fill_on(&k, &faces, &rounds_at(expect), orders).unwrap_or_else(|why| {
        panic!("{radii:?} (pocket {pocket}) at {expect} times the rule's setbacks: {why}")
    });
    let setbacks: Vec<f64> = base.iter().map(|b| b * expect).collect();
    println!(
        "{radii:?} (pocket {pocket}): setbacks {:.4}, {:.4}, {:.4} ({expect} times the rule's), interior degree {}",
        setbacks[0], setbacks[1], setbacks[2], fill.degree
    );
    let rounds: Vec<Surface> = rounds_at(expect).into_iter().map(Surface::from).collect();
    let size = setbacks.iter().copied().fold(f64::MIN, f64::max);
    grade_box_fill(
        &k, &faces, &fill, &rounds, &setbacks, size, orders, 1, !pocket,
    );
}

/// The r 5 box corner G2 to its rounds (#13830): SolidCraft's case, a box's corner rounded
/// r 5 on all three edges.
#[test]
fn g2_beside_circles_box_corner_r5() {
    g2_beside_circles([5.0; 3], false);
}

/// The box corner of rounds r 3, 4, 5 G2 to its rounds (#13830): unequal radii, so unequal
/// setbacks and a fill with no symmetry.
#[test]
fn g2_beside_circles_box_corner_r345() {
    g2_beside_circles([3.0, 4.0, 5.0], false);
}

/// The pocket's concave corner of r 5 rounds G2 to its rounds (#13830): the fill bends the
/// other way, a graph over the corner's axis into the void.
#[test]
fn g2_beside_circles_pocket_r5() {
    g2_beside_circles([5.0; 3], true);
}

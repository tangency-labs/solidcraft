//! A round of one radius between a plane and a wall that is the plane's profile pushed
//! straight out of it (an extruded sketch's side and its top or bottom face), built on the
//! profile's own parameter (not the fork's).
//!
//! There the rolling ball's section at the profile's parameter t lies in the profile's normal
//! plane, and its rows are known in closed form: the foot on the wall is the profile itself at
//! the ball centre's height, the arc's corner is the profile in the plane, and the foot on the
//! plane is the profile's offset by the radius in the plane. The arc between the feet is the
//! rational quadratic one, a quarter circle (wall and plane are square). So the round's net is
//! three rows on one knot vector: two copies of the profile, exact, and the offset, fitted
//! as one compact cubic B-spline with a proved bound
//! ([`crate::nurbs::planar_offset::fit_planar_offset`]). Its edges are those rows: the edge on
//! the wall is the profile, the edge on the plane the offset, each one B-spline of about the
//! profile's size, where the traced build gives one cubic Hermite piece per station
//! (hundreds of control points on a spline wall).
//!
//! The net is the definition's to its bound: at s, the definition's ball lies in the plane
//! square to its leader (here the wall's edge, the profile, whose normal plane is the
//! section's), so its rows at s are the exact rows above, and the net's differ only in the
//! offset row, by at most the fit's bound (a rational quadratic arc's point is a convex
//! combination of its control points, the plane foot's weight at most the whole).
//!
//! Anything else is left to the traced build (`None`): a law, another section, a face that is
//! not such a pair, a profile that is not a closed polynomial cubic, a loop that does not run
//! from the profile's start, an offset the fit cannot prove (one that folds), or a result
//! that does not evaluate back onto its faces.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                       | Upstream |
//! |----------------------------|----------|
//! | [`wall_and_plane_round`]   | none     |
//!
//! Deviations: none (no upstream counterpart).

use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::p1::CanonicalSurfaceData;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm};
use crate::nurbs::knots::Side;
use crate::nurbs::planar_offset::{
    bezier_pieces, fit_planar_offset, profile_on_knots, PlanarSpline,
};
use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};
use crate::surface::surface::{Surface, SurfaceKind};

/// The share of the round's tolerance the offset fit may take: the net's bound must stay
/// within a tenth of it for the net to answer for the definition (`NetScope`), and rounding
/// (far below the last hundredth) takes the rest.
const FIT_SHARE: f64 = 0.09;

/// The relative tolerance of the tests that the faces are such a pair (rounding of their
/// stored control points).
const SHAPE_REL: f64 = 1.0e-9;

/// How many spans' middles the net is checked against the definition at.
const DEFINITION_CHECKS: usize = 8;

fn unit(v: Vec3) -> Option<Vec3> {
    let l = v.length();
    (l > 0.0 && l.is_finite()).then(|| v * (1.0 / l))
}

/// The plane as its affine parameter: `S(u, v) = o + u U + v V`.
struct PlaneFrame {
    o: Point3,
    u: Vec3,
    v: Vec3,
    n: Vec3,
}

impl PlaneFrame {
    fn of(k: &Kernel, s: &Surface) -> Result<Option<Self>> {
        if !matches!(s.kind(), SurfaceKind::Plane(_)) {
            return Ok(None);
        }
        let o = s.evaluate_point(k, Point2::new(0.0, 0.0))?;
        let u = s.evaluate_point(k, Point2::new(1.0, 0.0))? - o;
        let v = s.evaluate_point(k, Point2::new(0.0, 1.0))? - o;
        let w = s.evaluate_point(k, Point2::new(1.0, 1.0))? - o;
        let Some(n) = unit(u.cross(v)) else {
            return Ok(None);
        };
        let scale = u.length().max(v.length()).max(1.0);
        if (w - u - v).length() > SHAPE_REL * scale {
            return Ok(None);
        }
        Ok(Some(Self { o, u, v, n }))
    }

    /// The plane's (u, v) of a point on it.
    fn uv(&self, x: Point3) -> Point2 {
        let d = x - self.o;
        let (uu, uv, vv) = (self.u.dot(self.u), self.u.dot(self.v), self.v.dot(self.v));
        let (du, dv) = (d.dot(self.u), d.dot(self.v));
        let det = uu * vv - uv * uv;
        Point2::new((du * vv - dv * uv) / det, (dv * uu - du * uv) / det)
    }
}

/// The wall as a profile pushed along the plane's normal: its curved direction's knots and
/// the profile's control points (`base`, on the wall's first linear row), the push `push`
/// (one linear step), whether the curved direction is the wall's v, and its linear knots.
struct Wall {
    knots: Vec<f64>,
    base: Vec<Point3>,
    push: Vec3,
    swapped: bool,
    lin: [f64; 2],
}

impl Wall {
    fn of(s: &Surface, plane_n: Vec3) -> Result<Option<Self>> {
        let SurfaceKind::BSpline(bs) = s.kind() else {
            return Ok(None);
        };
        let c = bs.canonical()?;
        if !c.weights.is_empty() {
            let w0 = c.weights.first().copied().unwrap_or(1.0);
            if c.weights
                .iter()
                .any(|&w| (w - w0).abs() > SHAPE_REL * w0.abs())
            {
                return Ok(None);
            }
        }
        let expand = |kn: &[f64], m: &[usize]| -> Vec<f64> {
            kn.iter()
                .zip(m)
                .flat_map(|(&x, &n)| core::iter::repeat_n(x, n))
                .collect()
        };
        let uk = expand(&c.u_knots, &c.u_multiplicities);
        let vk = expand(&c.v_knots, &c.v_multiplicities);
        let nu = uk.len().saturating_sub(c.u_degree + 1);
        let nv = vk.len().saturating_sub(c.v_degree + 1);
        if nu * nv != c.control_points.len() {
            return Ok(None);
        }
        let at = |i: usize, j: usize| c.control_points.get(i * nv + j).copied();
        // the linear direction: degree 1, two rows
        let (swapped, count, knots, lin_knots) = if c.v_degree == 1 && nv == 2 && c.u_degree == 3 {
            (false, nu, uk, vk)
        } else if c.u_degree == 1 && nu == 2 && c.v_degree == 3 {
            (true, nv, vk, uk)
        } else {
            return Ok(None);
        };
        let (Some(&l0), Some(&l1)) = (lin_knots.get(1), lin_knots.get(2)) else {
            return Ok(None);
        };
        let mut base = Vec::with_capacity(count);
        let mut push: Option<Vec3> = None;
        let mut scale = 1.0_f64;
        for i in 0..count {
            let (a, b) = if swapped {
                (at(0, i), at(1, i))
            } else {
                (at(i, 0), at(i, 1))
            };
            let (Some(a), Some(b)) = (a, b) else {
                return Ok(None);
            };
            scale = scale.max(a.length()).max(b.length());
            let d = b - a;
            match push {
                None => push = Some(d),
                Some(p) => {
                    if (d - p).length() > SHAPE_REL * scale {
                        return Ok(None);
                    }
                }
            }
            base.push(a);
        }
        let Some(push) = push else {
            return Ok(None);
        };
        // pushed along the plane's normal, and the profile in a plane parallel to it
        if push.cross(plane_n).length() > SHAPE_REL * scale * push.length().max(1.0) {
            return Ok(None);
        }
        let Some(&b0) = base.first() else {
            return Ok(None);
        };
        if base
            .iter()
            .any(|&b| (b - b0).dot(plane_n).abs() > SHAPE_REL * scale)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            knots,
            base,
            push,
            swapped,
            lin: [l0, l1],
        }))
    }
}

/// A cubic curve on the round's s from its control points (3D, or uv with z 0).
fn curve_like(
    model: &BSplineCurve,
    dim: u64,
    cps: &[Point3],
    knots: &[f64],
    mults: &[usize],
) -> Result<BSplineCurve> {
    let mut c = model.clone();
    c.set_canonical(&CanonicalData {
        dim,
        degree: 3,
        control_points: cps,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: mults,
        knots,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    Ok(c)
}

/// The round of `radius` between the plane and the wall among `faces` (the surfaces the
/// ball rolls on), on the profile's parameter mapped onto the traced rails' interval: the
/// net by its definition, and the rails, uv curves and centre line replaced by the net's
/// rows. `None` (nothing changed) where the faces are not such a pair or the closed form
/// does not hold (module notes).
///
/// # Errors
///
/// Those of the evaluations; a failure of the closed form itself is `None`.
#[allow(clippy::too_many_arguments)]
pub fn wall_and_plane_round(
    k: &Kernel,
    tol: f64,
    center: &mut BSplineCurve,
    rails: [&mut BSplineCurve; 2],
    faces: [&Surface; 2],
    uvs: [&mut BSplineCurve; 2],
    radius: f64,
) -> Result<Option<Surface>> {
    if radius <= 0.0 || tol <= 0.0 || !radius.is_finite() || tol.is_nan() {
        return Ok(None);
    }
    let [f0, f1] = faces;
    let (ip, plane) = match (PlaneFrame::of(k, f0)?, PlaneFrame::of(k, f1)?) {
        (Some(p), None) => (0usize, p),
        (None, Some(p)) => (1usize, p),
        _ => return Ok(None),
    };
    let iw = 1 - ip;
    let wall_face = if iw == 0 { f0 } else { f1 };
    let Some(wall) = Wall::of(wall_face, plane.n)? else {
        return Ok(None);
    };
    let [rail0, rail1] = rails;
    let ivl = rail0.natural_interval();
    let (c0, c1) = (ivl.min(), ivl.max());
    if c1 <= c0 || c1.is_nan() || c0.is_nan() {
        return Ok(None);
    }
    let rail_w: &BSplineCurve = if iw == 0 { rail0 } else { rail1 };
    // the ball's centre at the start: its height off the plane is the radius
    let centre0 = center.evaluate_point(c0)?;
    let h = (centre0 - plane.o).dot(plane.n);
    if (h.abs() - radius).abs() > tol {
        return Ok(None);
    }
    // the profile at the centre's height (the wall's foot) and in the plane (the corner)
    let along = wall.push.dot(plane.n);
    if along == 0.0 {
        return Ok(None);
    }
    let Some(&b0) = wall.base.first() else {
        return Ok(None);
    };
    let base_h = (b0 - plane.o).dot(plane.n);
    let lam_c = (h - base_h) / along; // the wall's linear parameter's share at the centre
                                      // the plane's frame: 2D coordinates of the profile
    let Some(ex) = unit(plane.u) else {
        return Ok(None);
    };
    let ey = plane.n.cross(ex);
    let to2 = |x: Point3| Point2::new((x - plane.o).dot(ex), (x - plane.o).dot(ey));
    let at = |p: Point2, height: f64| plane.o + ex * p.x + ey * p.y + plane.n * height;
    let profile = PlanarSpline {
        knots: wall.knots.clone(),
        points: wall.base.iter().map(|&b| to2(b)).collect(),
    };
    let Some(pieces) = bezier_pieces(&profile) else {
        return Ok(None);
    };
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Ok(None);
    };
    let (ta, tb) = (first.a, last.b);
    // a closed profile, and a loop of the round that starts at its start and runs its way
    let p_start = first.cps[0];
    let p_end = last.cps[3];
    let gap = Point2::new(p_end.x - p_start.x, p_end.y - p_start.y);
    if (gap.x * gap.x + gap.y * gap.y).sqrt() > tol * 1.0e-3 {
        return Ok(None);
    }
    let rw0 = rail_w.evaluate_point(c0)?;
    let rw1 = rail_w.evaluate_point(c1)?;
    if (rw1 - rw0).length() > tol {
        return Ok(None);
    }
    if (rw0 - at(p_start, h)).length() > tol {
        return Ok(None);
    }
    let dr = rail_w.evaluate(c0, 1, false, false)?;
    let d_prof = Point2::new(
        first.cps[1].x - first.cps[0].x,
        first.cps[1].y - first.cps[0].y,
    );
    let Some(dr) = dr.get(1).copied() else {
        return Ok(None);
    };
    let d3 = ex * d_prof.x + ey * d_prof.y;
    if dr.dot(d3) <= 0.0 {
        return Ok(None);
    }
    // the side of the profile the ball is on: its right normal's sign
    let len = (d_prof.x * d_prof.x + d_prof.y * d_prof.y).sqrt();
    if len <= 0.0 {
        return Ok(None);
    }
    let n_right = Point2::new(d_prof.y / len, -d_prof.x / len);
    let c2 = to2(centre0);
    let off = Point2::new(c2.x - p_start.x, c2.y - p_start.y);
    let across = off.x * n_right.x + off.y * n_right.y;
    if (across.abs() - radius).abs() > tol {
        return Ok(None);
    }
    let d = if across > 0.0 { radius } else { -radius };
    // the offset, and the profile on its knots
    let Some(fit) = fit_planar_offset(&pieces, d, FIT_SHARE * tol) else {
        return Ok(None);
    };
    let Some(prof) = profile_on_knots(&pieces, &fit.curve.knots) else {
        return Ok(None);
    };
    if prof.points.len() != fit.curve.points.len() {
        return Ok(None);
    }
    // s from t: the traced interval, the same way
    let to_s = |t: f64| c0 + (t - ta) * (c1 - c0) / (tb - ta);
    let mut s_knots: Vec<f64> = Vec::new();
    let mut mults: Vec<usize> = Vec::new();
    for &t in &fit.curve.knots {
        match (s_knots.last(), mults.last_mut()) {
            (Some(&last), Some(m)) if last == to_s(t) => *m += 1,
            _ => {
                s_knots.push(to_s(t));
                mults.push(1);
            }
        }
    }
    // the rows: the wall's foot, the corner, the plane's foot; the centre line
    let wall_row: Vec<Point3> = prof.points.iter().map(|&p| at(p, h)).collect();
    let corner_row: Vec<Point3> = prof.points.iter().map(|&p| at(p, 0.0)).collect();
    let plane_row: Vec<Point3> = fit.curve.points.iter().map(|&p| at(p, 0.0)).collect();
    let centre_row: Vec<Point3> = fit.curve.points.iter().map(|&p| at(p, h)).collect();
    let (row0, row1) = if iw == 0 {
        (&wall_row, &plane_row)
    } else {
        (&plane_row, &wall_row)
    };
    // the quarter circle's weights, scaled as the traced net's (1 / sqrt(w_min w_max))
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let ws = 1.0 / w.sqrt();
    let mut cps = Vec::with_capacity(3 * row0.len());
    let mut wts = Vec::with_capacity(3 * row0.len());
    for ((&a, &m), &b) in row0.iter().zip(&corner_row).zip(row1.iter()) {
        cps.extend([a, m, b]);
        wts.extend([ws, w * ws, ws]);
    }
    let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 3,
        v_degree: 2,
        control_points: &cps,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &mults,
        v_multiplicities: &[3, 3],
        u_knots: &s_knots,
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&wts),
        uv_domain: None,
    })?;
    // the uv curves: the wall's an iso line (its curved parameter t is linear in s: the
    // Greville abscissae of t's knots), the plane's the plane foot's own (u, v)
    let full_t: Vec<f64> = fit.curve.knots.clone();
    let lin = wall.lin[0] + lam_c * (wall.lin[1] - wall.lin[0]);
    let greville: Vec<f64> = (0..prof.points.len())
        .map(|i| {
            let s: f64 = full_t.iter().skip(i + 1).take(3).sum();
            s / 3.0
        })
        .collect();
    let wall_uv: Vec<Point3> = greville
        .iter()
        .map(|&t| {
            if wall.swapped {
                Point3::new(lin, t, 0.0)
            } else {
                Point3::new(t, lin, 0.0)
            }
        })
        .collect();
    let plane_uv: Vec<Point3> = plane_row
        .iter()
        .map(|&x| {
            let q = plane.uv(x);
            Point3::new(q.x, q.y, 0.0)
        })
        .collect();
    let [uv0, uv1] = uvs;
    let (wall_uv_model, plane_uv_model) = if iw == 0 {
        (&*uv0, &*uv1)
    } else {
        (&*uv1, &*uv0)
    };
    let new_wall_uv = curve_like(wall_uv_model, wall_uv_model.dim, &wall_uv, &s_knots, &mults)?;
    let new_plane_uv = curve_like(
        plane_uv_model,
        plane_uv_model.dim,
        &plane_uv,
        &s_knots,
        &mults,
    )?;
    let new_wall_rail = curve_like(rail_w, 3, &wall_row, &s_knots, &mults)?;
    let plane_rail_model: &BSplineCurve = if ip == 0 { rail0 } else { rail1 };
    let new_plane_rail = curve_like(plane_rail_model, 3, &plane_row, &s_knots, &mults)?;
    let new_centre = curve_like(center, 3, &centre_row, &s_knots, &mults)?;
    // the result evaluates back onto its faces: the uv curves on the faces are the rails
    // (rounding only), at every breakpoint and between (plain evaluations, cheap)
    let check_tol = 1.0e-3 * tol;
    for (&sa, &sb) in s_knots.iter().zip(s_knots.iter().skip(1)) {
        for s in [sa, 0.5 * (sa + sb)] {
            let wuv = new_wall_uv.evaluate_point(s)?;
            let pw = wall_face.evaluate_point(k, Point2::new(wuv.x, wuv.y))?;
            if (pw - new_wall_rail.evaluate_point(s)?).length() > check_tol {
                return Ok(None);
            }
            let puv = new_plane_uv.evaluate_point(s)?;
            let pp =
                (if ip == 0 { f0 } else { f1 }).evaluate_point(k, Point2::new(puv.x, puv.y))?;
            if (pp - new_plane_rail.evaluate_point(s)?).length() > check_tol {
                return Ok(None);
            }
        }
    }
    // the sides, as the traced build reads them: from the centre to each foot against the
    // face's normal there
    let (new_uv0, new_uv1, new_rail0, new_rail1) = if iw == 0 {
        (&new_wall_uv, &new_plane_uv, &new_wall_rail, &new_plane_rail)
    } else {
        (&new_plane_uv, &new_wall_uv, &new_plane_rail, &new_wall_rail)
    };
    let mut sides = [0.0_f64; 2];
    let c_start = new_centre.evaluate_point(c0)?;
    for (sd, (face, (uv, rail))) in sides.iter_mut().zip(
        [f0, f1]
            .into_iter()
            .zip([new_uv0, new_uv1].into_iter().zip([new_rail0, new_rail1])),
    ) {
        let q = uv.evaluate_point(c0)?;
        let nrm = face
            .evaluate_normal(k, Point2::new(q.x, q.y), Side::Left, Side::Left)?
            .unitize()?;
        let off = c_start - rail.evaluate_point(c0)?;
        *sd = if off.dot(nrm) >= 0.0 { 1.0 } else { -1.0 };
    }
    let rounding = 3.0 * super::recertify::precision_floor(k, faces, 1, &net)?;
    let input = BlendDefinitionInput {
        supports: faces,
        sides,
        offsets: [radius, radius],
        law: None,
        order: 1,
        thumbweight: 0.0,
        leader: &new_wall_rail,
        seeds: [new_uv0, new_uv1],
        bound: fit.bound + rounding,
        chamfer: None,
    };
    let Ok(blend) = ProceduralBlend::create(k, &net, &input, |order, _| order == 1) else {
        return Ok(None);
    };
    // the net against the definition at the middles of a few spans spread over it: within
    // its bound (a check of the closed form's reading of the faces, not its proof)
    let step = (s_knots.len() / DEFINITION_CHECKS).max(1);
    for (&sa, &sb) in s_knots.iter().zip(s_knots.iter().skip(1)).step_by(step) {
        let s = 0.5 * (sa + sb);
        for v in [0.5, 1.0] {
            let Ok(exact) = super::definition::evaluate_definition(k, &blend, s, v, 0, 0, false)
            else {
                return Ok(None);
            };
            let Some(e) = exact.first().and_then(|r| r.first()).copied() else {
                return Ok(None);
            };
            let n = net.evaluate_point(Point2::new(s, v))?;
            if (n - e).length() > 2.0 * input.bound + 1.0e-9 {
                return Ok(None);
            }
        }
    }
    let (r0, r1) = if iw == 0 {
        (new_wall_rail.clone(), new_plane_rail)
    } else {
        (new_plane_rail, new_wall_rail.clone())
    };
    let (u0, u1) = if iw == 0 {
        (new_wall_uv, new_plane_uv)
    } else {
        (new_plane_uv, new_wall_uv)
    };
    *rail0 = r0;
    *rail1 = r1;
    *uv0 = u0;
    *uv1 = u1;
    *center = new_centre;
    Ok(Some(Surface::from(blend)))
}

//! A round of one radius between a plane and a wall that is the plane's profile pushed
//! straight out of it (an extruded sketch's side and its top or bottom face), built on the
//! profile's own parameter (not the fork's).
//!
//! There the rolling ball's section at the profile's parameter t lies in the profile's normal
//! plane, and its rows are known in closed form: the foot on the wall is the profile itself at
//! the ball centre's height, the arc's corner is the profile in the plane, and the foot on the
//! plane is the profile's offset by the radius in the plane. The arc between the feet is the
//! rational quadratic one, a quarter circle (wall and plane are square). So the round's net is
//! three rows on one knot vector: two copies of the profile, exact (raised to the fit's
//! degree), and the offset, fitted as one compact quintic B-spline with a proved bound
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
//! Its certificate on reload ([`super::recertify`] with "Certify geometry" on) is the same
//! closed form read from the definition alone ([`closed_form_distance`]): the faces read as
//! the build reads them ([`ClosedForm`]), the leader proved the profile, and the net's plane
//! row proved against the exact offset by the fit's own certificate
//! ([`certify_offset_piece`]); a traced net between such faces is proved as before.
//!
//! The round covers the run of the profile its traced rail covers: the whole loop of a closed
//! profile from its start, or, for an open edge, from the profile's parameter nearest the rail's
//! start to the one nearest its end (the rails run on past the edge's vertices, on the wall's
//! own continuation, for the round's ends to be cut).
//!
//! Anything else is left to the traced build (`None`): a law, another section, a face that is
//! not such a pair, a profile that is not a polynomial cubic, a rail that does not lie on it or
//! runs against it, an offset the fit cannot prove (one that folds), or a result that does not
//! evaluate back onto its faces.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                       | Upstream |
//! |----------------------------|----------|
//! | [`wall_and_plane_round`]   | none     |
//! | [`closed_form_distance`]   | none     |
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
    bezier_pieces, certify_offset_piece, elevate_points, fit_planar_offset, nearest_on_pieces,
    profile_on_knots, restrict, split_profile_at, PlanarSpline, ProfilePiece,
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
pub(super) struct PlaneFrame {
    o: Point3,
    u: Vec3,
    v: Vec3,
    n: Vec3,
}

impl PlaneFrame {
    /// The plane's own affine map, unclamped (its evaluation clamps to its domain, and the
    /// round's rails run past the face on an open edge).
    pub(super) fn of(s: &Surface) -> Option<Self> {
        let SurfaceKind::Plane(p) = s.kind() else {
            return None;
        };
        let o = p.evaluate_point_fast(Point2::new(0.0, 0.0));
        let u = p.evaluate_point_fast(Point2::new(1.0, 0.0)) - o;
        let v = p.evaluate_point_fast(Point2::new(0.0, 1.0)) - o;
        let w = p.evaluate_point_fast(Point2::new(1.0, 1.0)) - o;
        let n = unit(u.cross(v))?;
        let scale = u.length().max(v.length()).max(1.0);
        if (w - u - v).length() > SHAPE_REL * scale {
            return None;
        }
        Some(Self { o, u, v, n })
    }

    /// The plane's point at its `(u, v)`.
    fn at(&self, q: Point2) -> Point3 {
        self.o + self.u * q.x + self.v * q.y
    }

    /// The plane's (u, v) of a point on it.
    pub(super) fn uv(&self, x: Point3) -> Point2 {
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
        let mut base = Vec::new();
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

/// A curve of `degree` on the round's s from its control points (3D, or uv with z 0).
fn curve_like(
    model: &BSplineCurve,
    dim: u64,
    degree: usize,
    cps: &[Point3],
    knots: &[f64],
    mults: &[usize],
) -> Result<BSplineCurve> {
    let mut c = model.clone();
    c.set_canonical(&CanonicalData {
        dim,
        degree,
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

/// A definition of one radius between such a pair, in closed form: the plane and its frame,
/// the wall, which support is the plane, the ball centre's height off the plane and the
/// plane foot's offset from the profile along the profile's right normal, and the profile
/// as its Bezier pieces in the plane's frame. One reading of the faces, for the build and
/// for the certificate ([`closed_form_distance`]).
struct ClosedForm {
    plane: PlaneFrame,
    wall: Wall,
    /// The plane's index among the supports.
    ip: usize,
    ex: Vec3,
    ey: Vec3,
    /// The ball centre's height off the plane, along its normal.
    h: f64,
    /// The plane foot's offset from the profile, along its right normal.
    d: f64,
    /// The wall's linear parameter at the centre's height.
    lin: f64,
    profile: Vec<ProfilePiece>,
}

impl ClosedForm {
    /// The closed form of a ball of `radius` on `sides` of `faces` (each +-1 along its
    /// face's normal, as the station's system reads them: the centre is the foot plus the
    /// side times the radius times the unit `S_u x S_v`). `None` where the faces are not a
    /// plane and a wall that is its profile pushed straight out of it, or the centre's
    /// height is off the wall.
    ///
    /// The plane's `S_u x S_v` is its frame's normal `n`, so the centre is at height
    /// `side_plane r`. The wall is `base(t) + lambda push`, `push = along n`, so its
    /// `S_u x S_v` is `base' x push = along (base' x n)`, and `base' x n` is the profile's
    /// right normal in the frame `(ex, ey, n)`; reversed where the wall's u is the push.
    fn of(faces: [&Surface; 2], sides: [f64; 2], radius: f64) -> Result<Option<Self>> {
        if !(radius > 0.0 && radius.is_finite()) || sides.iter().any(|s| s.abs() != 1.0) {
            return Ok(None);
        }
        let [f0, f1] = faces;
        let (ip, plane) = match (PlaneFrame::of(f0), PlaneFrame::of(f1)) {
            (Some(p), None) => (0usize, p),
            (None, Some(p)) => (1usize, p),
            _ => return Ok(None),
        };
        let iw = 1 - ip;
        let Some(wall) = Wall::of(if iw == 0 { f0 } else { f1 }, plane.n)? else {
            return Ok(None);
        };
        let along = wall.push.dot(plane.n);
        let Some(ex) = unit(plane.u) else {
            return Ok(None);
        };
        let ey = plane.n.cross(ex);
        let (Some(&b0), Some(&s_p), Some(&s_w)) = (wall.base.first(), sides.get(ip), sides.get(iw))
        else {
            return Ok(None);
        };
        if along == 0.0 || !along.is_finite() {
            return Ok(None);
        }
        let h = s_p * radius;
        // the wall's linear parameter there: on the wall
        let share = (h - (b0 - plane.o).dot(plane.n)) / along;
        if !(-SHAPE_REL..=1.0 + SHAPE_REL).contains(&share) {
            return Ok(None);
        }
        let lin = wall.lin[0] + share * (wall.lin[1] - wall.lin[0]);
        let flip = if wall.swapped { -1.0 } else { 1.0 };
        let d = s_w * radius * along.signum() * flip;
        let to2 = |x: Point3| Point2::new((x - plane.o).dot(ex), (x - plane.o).dot(ey));
        let profile = PlanarSpline {
            degree: 3,
            knots: wall.knots.clone(),
            points: wall.base.iter().map(|&b| to2(b)).collect(),
        };
        let Some(profile) = bezier_pieces(&profile) else {
            return Ok(None);
        };
        Ok(Some(Self {
            plane,
            wall,
            ip,
            ex,
            ey,
            h,
            d,
            lin,
            profile,
        }))
    }

    /// The run of the profile a round from `start` to `end` (points on the wall, or their
    /// images in the plane) covers: the whole profile where it is closed and so is the run
    /// (`start` and `end` one point), else from the profile's parameter nearest `start` to the
    /// one nearest `end` ([`nearest_on_pieces`]), each within `reach` of the profile, the run
    /// going the profile's way. Its pieces cut there, and its ends' parameters.
    fn run(&self, start: Point2, end: Point2, reach: f64) -> Option<(Vec<ProfilePiece>, f64, f64)> {
        let (first, last) = (self.profile.first()?, self.profile.last()?);
        let (p0, p1) = (*first.cps.first()?, *last.cps.last()?);
        let apart =
            |a: Point2, b: Point2| ((a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y)).sqrt();
        if apart(p0, p1) <= reach && apart(start, end) <= reach && apart(start, p0) <= reach {
            return Some((self.profile.clone(), first.a, last.b));
        }
        let (ts, ds) = nearest_on_pieces(&self.profile, start)?;
        let (te, de) = nearest_on_pieces(&self.profile, end)?;
        if !(ds <= reach && de <= reach && positive(te - ts)) {
            return None;
        }
        let mut breaks = vec![ts];
        breaks.extend(
            self.profile
                .iter()
                .map(|p| p.b)
                .filter(|&b| b > ts && b < te),
        );
        breaks.push(te);
        Some((split_profile_at(&self.profile, &breaks)?, ts, te))
    }

    /// A point's coordinates in the plane's frame.
    fn to2(&self, x: Point3) -> Point2 {
        let r = x - self.plane.o;
        Point2::new(r.dot(self.ex), r.dot(self.ey))
    }

    /// The point of the frame's `p` at `height` off the plane.
    fn at(&self, p: Point2, height: f64) -> Point3 {
        self.plane.o + self.ex * p.x + self.ey * p.y + self.plane.n * height
    }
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
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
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
    let [rail0, rail1] = rails;
    let [uv0, uv1] = uvs;
    let ivl = rail0.natural_interval();
    let (c0, c1) = (ivl.min(), ivl.max());
    if c1 <= c0 || c1.is_nan() || c0.is_nan() {
        return Ok(None);
    }
    // the ball's sides, as the traced build reads them: from its centre to each foot
    // against the face's normal there
    let centre0 = center.evaluate_point(c0)?;
    let mut sides = [0.0_f64; 2];
    for (sd, (face, (uv, rail))) in sides.iter_mut().zip(
        [f0, f1]
            .into_iter()
            .zip([&*uv0, &*uv1].into_iter().zip([&*rail0, &*rail1])),
    ) {
        let q = uv.evaluate_point(c0)?;
        let nrm = face
            .evaluate_normal(k, Point2::new(q.x, q.y), Side::Left, Side::Left)?
            .unitize()?;
        *sd = if (centre0 - rail.evaluate_point(c0)?).dot(nrm) >= 0.0 {
            1.0
        } else {
            -1.0
        };
    }
    let Some(cf) = ClosedForm::of(faces, sides, radius)? else {
        return Ok(None);
    };
    let (ip, iw) = (cf.ip, 1 - cf.ip);
    let wall_face = if iw == 0 { f0 } else { f1 };
    let rail_w: &BSplineCurve = if iw == 0 { rail0 } else { rail1 };
    let (h, d) = (cf.h, cf.d);
    // the run of the profile the traced rail covers: the whole loop of a closed profile, or
    // from its start to its end (an open edge, the rails run on past its vertices)
    let rw0 = rail_w.evaluate_point(c0)?;
    let rw1 = rail_w.evaluate_point(c1)?;
    let Some((run, ta, tb)) = cf.run(cf.to2(rw0), cf.to2(rw1), tol) else {
        return Ok(None);
    };
    // the traced rail lies on that run all the way, not only at its ends: a rail that runs
    // round a closed profile and on past its start (its extension wraps across the seam) ends
    // just past where it began, and the run between its two ends is not the one it covers
    // (19684: a rail of 10.4 round a loop of 8.8 ran from 0.171 to 0.185). Its inner points
    // then lie off the run, and the closed form declines: the traced build builds it
    if !rail_on_run(&cf, rail_w, [c0, c1], [ta, tb], tol)? {
        return Ok(None);
    }
    let pieces = &run;
    let Some(first) = pieces.first() else {
        return Ok(None);
    };
    let (Some(&p_start), Some(&p_second)) = (first.cps.first(), first.cps.get(1)) else {
        return Ok(None);
    };
    if (rw0 - cf.at(p_start, h)).length() > tol {
        return Ok(None);
    }
    let dr = rail_w.evaluate(c0, 1, false, false)?;
    let d_prof = Point2::new(p_second.x - p_start.x, p_second.y - p_start.y);
    let Some(dr) = dr.get(1).copied() else {
        return Ok(None);
    };
    let d3 = cf.ex * d_prof.x + cf.ey * d_prof.y;
    if dr.dot(d3) <= 0.0 {
        return Ok(None);
    }
    // the traced ball's centre at the start is the closed form's
    let len = (d_prof.x * d_prof.x + d_prof.y * d_prof.y).sqrt();
    if len <= 0.0 {
        return Ok(None);
    }
    let n_right = Point2::new(d_prof.y / len, -d_prof.x / len);
    let centre_cf = cf.at(
        Point2::new(p_start.x + d * n_right.x, p_start.y + d * n_right.y),
        h,
    );
    if (centre_cf - centre0).length() > tol {
        return Ok(None);
    }
    // the offset, and the profile on its knots
    let Some(fit) = fit_planar_offset(pieces, d, FIT_SHARE * tol) else {
        return Ok(None);
    };
    let degree = fit.curve.degree;
    let Some(prof) = profile_on_knots(pieces, degree, &fit.curve.knots) else {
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
    let wall_row: Vec<Point3> = prof.points.iter().map(|&p| cf.at(p, h)).collect();
    let corner_row: Vec<Point3> = prof.points.iter().map(|&p| cf.at(p, 0.0)).collect();
    let plane_row: Vec<Point3> = fit.curve.points.iter().map(|&p| cf.at(p, 0.0)).collect();
    let centre_row: Vec<Point3> = fit.curve.points.iter().map(|&p| cf.at(p, h)).collect();
    let (row0, row1) = if iw == 0 {
        (&wall_row, &plane_row)
    } else {
        (&plane_row, &wall_row)
    };
    // the quarter circle's weights, scaled as the traced net's (1 / sqrt(w_min w_max))
    let w = core::f64::consts::FRAC_1_SQRT_2;
    let ws = 1.0 / w.sqrt();
    let mut cps = Vec::new();
    let mut wts = Vec::new();
    for ((&a, &m), &b) in row0.iter().zip(&corner_row).zip(row1.iter()) {
        cps.extend([a, m, b]);
        wts.extend([ws, w * ws, ws]);
    }
    let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: degree,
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
    let lin = cf.lin;
    let greville: Vec<f64> = (0..prof.points.len())
        .map(|i| {
            let s: f64 = full_t.iter().skip(i + 1).take(degree).sum();
            #[allow(clippy::cast_precision_loss)]
            let n = degree as f64;
            s / n
        })
        .collect();
    let wall_uv: Vec<Point3> = greville
        .iter()
        .map(|&t| {
            if cf.wall.swapped {
                Point3::new(lin, t, 0.0)
            } else {
                Point3::new(t, lin, 0.0)
            }
        })
        .collect();
    let plane_uv: Vec<Point3> = plane_row
        .iter()
        .map(|&x| {
            let q = cf.plane.uv(x);
            Point3::new(q.x, q.y, 0.0)
        })
        .collect();
    let (wall_uv_model, plane_uv_model) = if iw == 0 {
        (&*uv0, &*uv1)
    } else {
        (&*uv1, &*uv0)
    };
    let new_wall_uv = curve_like(
        wall_uv_model,
        wall_uv_model.dim,
        degree,
        &wall_uv,
        &s_knots,
        &mults,
    )?;
    let new_plane_uv = curve_like(
        plane_uv_model,
        plane_uv_model.dim,
        degree,
        &plane_uv,
        &s_knots,
        &mults,
    )?;
    let new_wall_rail = curve_like(rail_w, 3, degree, &wall_row, &s_knots, &mults)?;
    let plane_rail_model: &BSplineCurve = if ip == 0 { rail0 } else { rail1 };
    let new_plane_rail = curve_like(plane_rail_model, 3, degree, &plane_row, &s_knots, &mults)?;
    let new_centre = curve_like(center, 3, degree, &centre_row, &s_knots, &mults)?;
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
            let pp = cf.plane.at(Point2::new(puv.x, puv.y));
            if (pp - new_plane_rail.evaluate_point(s)?).length() > check_tol {
                return Ok(None);
            }
        }
    }
    let (new_uv0, new_uv1) = if iw == 0 {
        (&new_wall_uv, &new_plane_uv)
    } else {
        (&new_plane_uv, &new_wall_uv)
    };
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
    let every = s_knots
        .iter()
        .zip(s_knots.iter().skip(1))
        .enumerate()
        .filter(|(i, _)| i.checked_rem(step) == Some(0));
    for (_, (&sa, &sb)) in every {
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

/// How many inner points of a traced rail [`rail_on_run`] checks.
const RUN_SAMPLES: u32 = 9;

/// Whether the traced rail `rail` over `[c0, c1]` lies on the profile's run `[ta, tb]`: each of
/// [`RUN_SAMPLES`] inner points of it within `reach` of the profile, at a profile parameter in
/// the run (give or take a hundredth of the run's length, the samples being well inside it).
fn rail_on_run(
    cf: &ClosedForm,
    rail: &BSplineCurve,
    [c0, c1]: [f64; 2],
    [ta, tb]: [f64; 2],
    reach: f64,
) -> Result<bool> {
    let slack = 0.01 * (tb - ta);
    for i in 1..=RUN_SAMPLES {
        let f = f64::from(i) / f64::from(RUN_SAMPLES + 1);
        let x = rail.evaluate_point(c0 + (c1 - c0) * f)?;
        let Some((t, d)) = nearest_on_pieces(&cf.profile, cf.to2(x)) else {
            return Ok(false);
        };
        if !(d <= reach && t >= ta - slack && t <= tb + slack) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `x` is above zero (false for NaN).
fn positive(x: f64) -> bool {
    x.partial_cmp(&0.0) == Some(core::cmp::Ordering::Greater)
}

/// How far, relative to the profile's size, the leader may be from the wall's profile at
/// the centre's height for its definition to be the closed form: rounding of the build's
/// blossoms and maps (a few units in the last place), far below the bound's floor.
const LEADER_REL: f64 = 1.0e3 * f64::EPSILON;

/// Additional allowance per unit of the blend's distance from the origin before moving to
/// its own frame: moving the stored wall, plane and leader to coordinates of magnitude
/// `reach` rounds each control point independently by `O(u * reach)` (at most `gamma_6` per
/// rigid motion), which convex-combination blossoming and elevation preserve without
/// amplifying; subtracting the centre does not erase those rounded bits. Matches the
/// 64-ulp coordinate-rounding allowance in `station` / `recertify` (#25627).
const LEADER_WORLD_REL: f64 = 64.0 * f64::EPSILON;

/// The certified distance of a blend's net from its definition where the definition is a
/// round of one radius between such a pair, its leader the wall's profile at the centre's
/// height on an increasing affine map of the profile's parameter (the closed form's build);
/// `None` where it is not, or where the net is not proved within `bound` this way (the
/// caller then proves it as a traced net). The blend is in its own frame
/// ([`super::recertify`]); `shift` is that move's rounding, and `reach` is the blend's
/// farthest control point from the origin before moving to its own frame.
///
/// There the definition's rows at s are exact: the wall's foot is the leader `L(s)` (the
/// ball's section is square to it, and the wall's normal there is the profile's), the
/// corner is `L(s)` in the plane, the plane's foot the offset `O(s)` of `L(s)` in the plane
/// by `d` along its right normal, with the quarter circle's weights `[1, cos 45, 1]`. For
/// each Bezier piece of the net, over `[s0, s1] x [t0, t1]` of the definition's (s, t):
///
/// - the reference H: the exact rows on `[s0, s1]` (the leader's piece cut there, at the
///   two heights), the plane's row the net's own (its piece re-expressed over the whole
///   section), on the arc's weights, re-expressed over `[t0, t1]`;
/// - `|B - H|` by the two control nets ([`super::recertify::net_distance`]), with the
///   rounding of that re-expression;
/// - `|H - S|`: H and S differ only in the plane's row, by `F(s) - O(s)`, so at t by
///   `N_j(t) w_j / W(t)` times it, at most `|F - O|` on `[0, 1]` and, past it, the largest of
///   `N_j(t)^2`-type numerators at the ends over `W` at the point nearest `1/2` (each is
///   convex in t, `W` a convex parabola); `|F - O|` is the offset's certificate
///   ([`certify_offset_piece`], the build's) plus the row's height off the plane.
///
/// The bound is the largest over the pieces of those, the leader's distance from the wall
/// profile `apart`, the floor ([`super::recertify::precision_floor`], above the rows'
/// rounding) and `shift`.
///
/// # Errors
///
/// Those of the evaluations; a net that is not this form is `None`, never an error.
pub(super) fn closed_form_distance(
    k: &Kernel,
    pb: &ProceduralBlend,
    bound: f64,
    shift: f64,
    reach: f64,
) -> Result<Option<f64>> {
    use super::recertify::{extrapolate_curve, net_distance, pieces, precision_floor, Hpt};
    let def = pb.definition();
    if def.order != 1
        || def.law.is_some()
        || def.chamfer.is_some()
        || def.offsets[0] != def.offsets[1]
        || !positive(bound)
        || !reach.is_finite()
        || reach < 0.0
    {
        return Ok(None);
    }
    let radius = def.offsets[0];
    let supports = pb.supports();
    let Some(cf) = ClosedForm::of(supports, def.sides, radius)? else {
        return Ok(None);
    };
    // the leader: the profile at the centre's height, on an increasing affine map of its
    // parameter (each of its pieces the profile's cut to its range, to rounding)
    let lc = def.leader.canonical()?;
    let p = lc.degree;
    if p < 3 || lc.knots.len() != lc.knot_multiplicities.len() {
        return Ok(None);
    }
    if let Some(&w0) = lc.weights.first() {
        if lc.weights.iter().any(|&w| w != w0) {
            return Ok(None);
        }
    }
    let full: Vec<f64> = lc
        .knots
        .iter()
        .zip(&lc.knot_multiplicities)
        .flat_map(|(&x, &m)| core::iter::repeat_n(x, m))
        .collect();
    let mut size = radius.max(1.0);
    let mut off = 0.0_f64;
    let mut pts = Vec::new();
    for &x in &lc.control_points {
        let p = cf.to2(x);
        size = size.max(p.x.abs()).max(p.y.abs());
        off = off.max(((x - cf.plane.o).dot(cf.plane.n) - cf.h).abs());
        pts.push(p);
    }
    let Some(leader) = bezier_pieces(&PlanarSpline {
        degree: p,
        knots: full,
        points: pts,
    }) else {
        return Ok(None);
    };
    let (Some(l_first), Some(l_last)) = (leader.first(), leader.last()) else {
        return Ok(None);
    };
    let (Some(&l_start), Some(&l_end)) = (l_first.cps.first(), l_last.cps.last()) else {
        return Ok(None);
    };
    // how far the leader may be from the profile: its blossoms' rounding in the profile's
    // frame, and that of moving it to where it is (each control point rounded on its own)
    let leader_tol = LEADER_REL * size + LEADER_WORLD_REL * reach;
    // the run the leader covers, found as the build found it (its ends are the profile's
    // points to that rounding: a round moved far from the origin rounds them past
    // `LEADER_REL * size` alone)
    let Some((_, ta, tb)) = cf.run(l_start, l_end, leader_tol) else {
        return Ok(None);
    };
    let (la, lb) = (l_first.a, l_last.b);
    if !(positive(lb - la) && positive(tb - ta)) {
        return Ok(None);
    }
    let to_t = |s: f64| ta + (s - la) * (tb - ta) / (lb - la);
    let room = |a: f64, b: f64| LEADER_REL * (a.abs() + b.abs()).max(1.0);
    let mut apart = off;
    for lp in &leader {
        let (ua, ub) = (to_t(lp.a), to_t(lp.b));
        let mid = 0.5 * (ua + ub);
        let Some(pc) = cf.profile.iter().find(|p| p.a <= mid && mid <= p.b) else {
            return Ok(None);
        };
        if ua < pc.a - room(pc.a, pc.b) || ub > pc.b + room(pc.a, pc.b) {
            return Ok(None);
        }
        let span = pc.b - pc.a;
        let cut = elevate_points(
            &restrict(
                &pc.cps,
                ((ua - pc.a) / span).clamp(0.0, 1.0),
                ((ub - pc.a) / span).clamp(0.0, 1.0),
            ),
            p,
        );
        if cut.len() != lp.cps.len() {
            return Ok(None);
        }
        for (p, q) in cut.iter().zip(&lp.cps) {
            apart = apart.max(crate::math::det::hypot(p.x - q.x, p.y - q.y));
        }
    }
    if !matches!(
        apart.partial_cmp(&leader_tol),
        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
    ) {
        return Ok(None);
    }
    // the net, piece by piece
    let floor = precision_floor(k, supports, 1, pb.net())?;
    let Ok(net_pieces) = pieces(pb, 3, p) else {
        return Ok(None);
    };
    let c = core::f64::consts::FRAC_1_SQRT_2;
    let arc_w = [1.0, c, 1.0];
    // the plane's foot is the row of the plane's support
    let jf = if cf.ip == 0 { 0 } else { 2 };
    let jw = 2 - jf;
    let weight = |t: f64| 1.0 - 2.0 * (1.0 - c) * t * (1.0 - t);
    let mut achieved = 0.0_f64;
    for piece in &net_pieces {
        k.check_cancelled("blend::fillet_section::wall_plane")?;
        let ([s0, s1], [t0, t1]) = (piece.s, piece.t);
        if !(positive(s1 - s0) && positive(t1 - t0) && t0.is_finite() && t1.is_finite()) {
            return Ok(None);
        }
        let mid = 0.5 * (s0 + s1);
        let Some(lp) = leader.iter().find(|p| p.a <= mid && mid <= p.b) else {
            return Ok(None);
        };
        if s0 < lp.a - room(lp.a, lp.b) || s1 > lp.b + room(lp.a, lp.b) {
            return Ok(None);
        }
        let span = lp.b - lp.a;
        let exact = restrict(
            &lp.cps,
            ((s0 - lp.a) / span).clamp(0.0, 1.0),
            ((s1 - lp.a) / span).clamp(0.0, 1.0),
        );
        // the net's plane row over the whole section: the piece re-expressed (a reference
        // curve only: its own rounding is not the bound's)
        let (q0, q1) = ((0.0 - t0) / (t1 - t0), (1.0 - t0) / (t1 - t0));
        let mut free = Vec::new();
        for row in &piece.net {
            let (whole, _) = extrapolate_curve(row, q0, q1)?;
            let Some(&(p, w)) = whole.get(jf) else {
                return Ok(None);
            };
            if !positive(w) {
                return Ok(None);
            }
            free.push(p * (1.0 / w));
        }
        if free.len() != p + 1 || exact.len() != p + 1 {
            return Ok(None);
        }
        // H over the section, then over the piece's range across
        let mut h_net: Vec<Vec<Hpt>> = Vec::new();
        let mut rounding = 0.0_f64;
        for (&e, &f) in exact.iter().zip(&free) {
            let row: Vec<Hpt> = (0..3)
                .map(|j| {
                    let x = if j == jf {
                        f
                    } else if j == jw {
                        cf.at(e, cf.h)
                    } else {
                        cf.at(e, 0.0)
                    };
                    {
                        let w = arc_w.get(j).copied().unwrap_or(f64::NAN);
                        (x * w, w)
                    }
                })
                .collect();
            if t0 == 0.0 && t1 == 1.0 {
                h_net.push(row);
            } else {
                let (cut, err) = extrapolate_curve(&row, t0, t1)?;
                rounding = rounding.max(err);
                h_net.push(cut);
            }
        }
        let mut dist = net_distance(&piece.net, &h_net)?;
        if rounding > 0.0 {
            // (as `recertify` counts a re-expression's rounding)
            let flat: Vec<Hpt> = h_net.iter().flatten().copied().collect();
            let w_min = flat.iter().fold(f64::INFINITY, |m, q| m.min(q.1)) - rounding;
            let reach = flat
                .iter()
                .fold(0.0_f64, |m, &(p, w)| m.max(p.length() / w));
            if !positive(w_min) {
                return Ok(None);
            }
            dist += rounding * (2.0 + reach) / w_min;
        }
        // the plane row's share of H at t: N_j w_j / W
        let num = |t: f64| {
            let b = if jf == 0 { 1.0 - t } else { t };
            b * b
        };
        let mut share = num(t0).max(num(t1)) / weight(0.5_f64.max(t0).min(t1));
        if t0 >= 0.0 && t1 <= 1.0 {
            share = share.min(1.0);
        }
        let height = free.iter().fold(0.0_f64, |m, &x| {
            m.max((x - cf.plane.o).dot(cf.plane.n).abs())
        });
        let target = (bound - dist - apart - shift - floor) / share - height;
        if !positive(target) {
            return Ok(None);
        }
        let fz: Vec<Point2> = free.iter().map(|&x| cf.to2(x)).collect();
        let Some(cert) = certify_offset_piece(&exact, &fz, cf.d, target) else {
            return Ok(None);
        };
        let total = dist + share * (cert + height) + apart + shift + floor;
        if total.partial_cmp(&bound) == Some(core::cmp::Ordering::Greater) || total.is_nan() {
            return Ok(None);
        }
        achieved = achieved.max(total);
    }
    // (the closed form read as the definition reads it: its ball at one station, within the
    // bound; a check of the signs above, not the proof)
    if let Some(lp) = leader.first() {
        let s = 0.5 * (lp.a + lp.b);
        let cut = restrict(&lp.cps, 0.0, 0.5);
        let (Some(&p), Some(&q)) = (
            cut.last(),
            cut.len().checked_sub(2).and_then(|i| cut.get(i)),
        ) else {
            return Ok(None);
        };
        let (vx, vy) = (p.x - q.x, p.y - q.y);
        let len = crate::math::det::hypot(vx, vy);
        if !positive(len) {
            return Ok(None);
        }
        let o = Point2::new(p.x + cf.d * vy / len, p.y - cf.d * vx / len);
        let (foot_w, corner, foot_p) = (cf.at(p, cf.h), cf.at(p, 0.0), cf.at(o, 0.0));
        let rows = if jf == 0 {
            [foot_p, corner, foot_w]
        } else {
            [foot_w, corner, foot_p]
        };
        let expect =
            (rows[0] * 0.25 + rows[1] * (0.5 * c) + rows[2] * 0.25) * (1.0 / (0.5 + 0.5 * c));
        let Ok(at) = super::definition::evaluate_definition(k, pb, s, 0.5, 0, 0, false) else {
            return Ok(None);
        };
        let Some(e) = at.first().and_then(|r| r.first()).copied() else {
            return Ok(None);
        };
        if !matches!(
            (e - expect).length().partial_cmp(&bound),
            Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
        ) {
            return Ok(None);
        }
    }
    Ok(Some(achieved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::plane::Plane;

    fn curve(dim: u64, cps: &[Point3], knots: &[f64], mults: &[usize]) -> BSplineCurve {
        BSplineCurve::create_canonical(&CanonicalData {
            dim,
            degree: if cps.len() == 2 { 1 } else { 3 },
            control_points: cps,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: mults,
            knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap()
    }

    /// A closed cubic profile (a rounded blob, counter-clockwise seen from +z, its seam a
    /// C0 joint) pushed from z = -5 to the plane z = 0, and the traced inputs the build reads:
    /// a ball of radius 1 inside it under the plane (the top edge of a boss rounded).
    #[allow(clippy::type_complexity)]
    fn blob_round() -> (Kernel, [Surface; 2], [BSplineCurve; 5]) {
        let k = Kernel::default();
        let pts = [
            (10.0, 0.0),
            (10.0, 6.0),
            (4.0, 9.0),
            (-6.0, 8.0),
            (-10.0, 0.0),
            (-7.0, -8.0),
            (3.0, -9.0),
            (10.0, -6.0),
            (10.0, 0.0),
        ];
        let knots = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let mults = [4, 1, 1, 1, 1, 1, 4];
        let mut cps = Vec::new();
        for &(x, y) in &pts {
            cps.push(Point3::new(x, y, -5.0));
            cps.push(Point3::new(x, y, 0.0));
        }
        let wall = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &cps,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &mults,
            v_multiplicities: &[2, 2],
            u_knots: &knots,
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        // (bounded round the blob: its NURBS form is what the station solves read)
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            crate::math::Vec2::new(1.0, 1.0),
            &crate::geom::extent2d::Extent2d::from_bounds(-30.0, -30.0, 30.0, 30.0),
        ));
        let at_z =
            |z: f64| -> Vec<Point3> { pts.iter().map(|&(x, y)| Point3::new(x, y, z)).collect() };
        // the traced rails on [0, 1]: the wall's at the centre's height, the plane's in it
        let unit_knots: Vec<f64> = knots.iter().map(|t| t / 6.0).collect();
        let rail_w = curve(3, &at_z(-1.0), &unit_knots, &mults);
        let rail_p = curve(3, &at_z(0.0), &unit_knots, &mults);
        // the centre at the start: inside, left of the profile's tangent (0, 1)
        let c0 = Point3::new(9.0, 0.0, -1.0);
        let center = curve(3, &[c0, Point3::new(9.0, 1.0, -1.0)], &[0.0, 1.0], &[2, 2]);
        let uv_w = curve(
            2,
            &[Point3::new(0.0, 0.8, 0.0), Point3::new(6.0, 0.8, 0.0)],
            &[0.0, 1.0],
            &[2, 2],
        );
        let uv_p = curve(
            2,
            &[Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            &[0.0, 1.0],
            &[2, 2],
        );
        (
            k,
            [Surface::from(wall), plane],
            [center, rail_w, rail_p, uv_w, uv_p],
        )
    }

    fn built(k: &Kernel, faces: &[Surface; 2], inputs: &[BSplineCurve; 5]) -> ProceduralBlend {
        let [mut center, mut rail_w, mut rail_p, mut uv_w, mut uv_p] = inputs.clone();
        let s = wall_and_plane_round(
            k,
            1.0e-3,
            &mut center,
            [&mut rail_w, &mut rail_p],
            [&faces[0], &faces[1]],
            [&mut uv_w, &mut uv_p],
            1.0,
        )
        .unwrap()
        .expect("the closed form takes a plane and a wall pushed out of it");
        match s.kind() {
            SurfaceKind::ProceduralBlend(pb) => pb.as_ref().clone(),
            _ => panic!("the closed form is a blend by its definition"),
        }
    }

    #[test]
    fn a_closed_form_round_is_proved_again_by_its_own_certificate() {
        let (k, faces, inputs) = blob_round();
        let pb = built(&k, &faces, &inputs);
        let bound = pb.bound();
        let proved = super::super::recertify::recertify(&k, &pb).expect("proved");
        assert!(proved <= bound, "proved {proved} over the bound {bound}");
        // the same round far from the origin (its own frame)
        let far = pb.translated(&k, Vec3::new(4.0e3, -2.5e3, 7.0e2)).unwrap();
        let proved_far = super::super::recertify::recertify(&k, &far).expect("proved far");
        assert!(proved_far <= far.bound());
    }

    /// Proved once, a round's net and each of its spans are read back: the same bits as proved
    /// again, and as a kernel without a memo proves. Another target, and another radius, are proofs
    /// of their own.
    #[test]
    fn the_same_round_is_proved_once() {
        use super::super::recertify::{net_of_definition, recertify};
        use crate::geom::certificates::lock;
        let (mut k, faces, inputs) = blob_round();
        let pb = built(&k, &faces, &inputs);
        let ran = |k: &Kernel| lock(k).counts().1;
        let target = pb.bound();

        let net = recertify(&k, &pb).unwrap();
        let (_, spans) = net_of_definition(&k, &pb, target).unwrap();
        let first = ran(&k);
        assert!(first > 1, "the net and its spans were proved: {first}");
        assert_eq!(recertify(&k, &pb).unwrap().to_bits(), net.to_bits());
        let again = net_of_definition(&k, &pb, target).unwrap().1;
        assert_eq!(again.to_bits(), spans.to_bits());
        assert_eq!(ran(&k), first, "nothing was proved a second time");

        net_of_definition(&k, &pb, 0.5 * target).unwrap();
        let other_target = ran(&k);
        assert!(other_target > first, "another target is another proof");
        let mut wider = pb.clone();
        wider.def.offsets = [2.0 * wider.def.offsets[0], 2.0 * wider.def.offsets[1]];
        // (this net is not that round's: it is proved, or refused, but never read back)
        assert_ne!(
            recertify(&k, &wider).ok().map(f64::to_bits),
            Some(net.to_bits())
        );

        k.memoize_curve_caches = false;
        assert_eq!(recertify(&k, &pb).unwrap().to_bits(), net.to_bits());
        let fresh = net_of_definition(&k, &pb, target).unwrap().1;
        assert_eq!(fresh.to_bits(), spans.to_bits());
        assert_eq!(
            ran(&k),
            other_target,
            "a kernel without a memo keeps nothing"
        );
    }

    #[test]
    fn small_closed_form_round_moved_far_from_origin_recertifies() {
        let (k, faces, inputs) = blob_round();
        let mut pb = built(&k, &faces, &inputs);
        // Scale to 0.2x (size ~2.0, radius 0.2) like #29322 so moving >= 9000 mm puts
        // world-coordinate rounding past LEADER_REL * local_size.
        pb.transform_at_depth(
            &k,
            &crate::geom::axis2_placement::Axis2Placement::default(),
            Some(Vec3::new(0.2, 0.2, 0.2)),
            0,
        )
        .unwrap();
        let rx = Vec3::new(0.6, 0.72, 0.348_711_915_483_253_86)
            .unitize()
            .unwrap();
        let ry = Vec3::new(-0.72, 0.6, 0.0).unitize().unwrap();
        for &(dx, dy, dz, rotated) in &[
            (9.0e3, 0.0, 0.0, false),
            (1.0e4, 0.0, 0.0, false),
            (-1.0e4, 0.0, 0.0, false),
            (0.0, 1.0e4, 0.0, false),
            (0.0, 0.0, 1.0e4, false),
            (1.0e5, 0.0, 0.0, false),
            (1.0e4, -5.0e3, 3.0e3, true),
            (1.0e5, -5.0e4, 3.0e4, true),
        ] {
            let mut moved = pb.clone();
            let (xd, yd) = if rotated {
                (rx, ry)
            } else {
                (Vec3::X, Vec3::Y)
            };
            let place = crate::geom::axis2_placement::Axis2Placement::from_stored(
                Vec3::new(dx, dy, dz),
                xd,
                yd,
            );
            moved.transform_at_depth(&k, &place, None, 0).unwrap();
            let proved = super::super::recertify::recertify(&k, &moved).unwrap_or_else(|e| {
                panic!("moved ({dx}, {dy}, {dz}, rotated={rotated}) should recertify: {e}")
            });
            assert!(
                proved <= moved.bound(),
                "moved ({dx}, {dy}, {dz}, rotated={rotated}): proved {proved} > bound {}",
                moved.bound()
            );
        }

        // A genuinely perturbed leader at 10 000 mm is still refused.
        let mut tampered = pb.clone();
        let place = crate::geom::axis2_placement::Axis2Placement::from_stored(
            Vec3::new(1.0e4, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
        );
        tampered.transform_at_depth(&k, &place, None, 0).unwrap();
        let lc = tampered.def.leader.canonical().unwrap();
        let mut pts = lc.control_points.clone();
        let mid = pts.len() / 2;
        pts[mid] += Vec3::new(1.0e-5, 0.0, 0.0);
        tampered
            .def
            .leader
            .set_canonical(&CanonicalData {
                dim: lc.dim,
                degree: lc.degree,
                control_points: &pts,
                form: lc.form,
                knot_multiplicities: &lc.knot_multiplicities,
                knots: &lc.knots,
                knot_type: lc.knot_type,
                weights: (!lc.weights.is_empty()).then_some(lc.weights.as_slice()),
                trim: None,
            })
            .unwrap();
        assert!(super::super::recertify::recertify(&k, &tampered).is_err());
    }

    #[test]
    fn a_closed_form_net_moved_off_its_definition_is_refused() {
        let (k, faces, inputs) = blob_round();
        let pb = built(&k, &faces, &inputs);
        let c = pb.net.canonical().unwrap();
        let mut moved = c.control_points.clone();
        // a control point of the plane's row, in the plane, by ten bounds
        let i = 3 * (moved.len() / 6) + 2;
        moved[i] += Vec3::new(10.0 * pb.bound(), 0.0, 0.0);
        let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: c.u_degree,
            v_degree: c.v_degree,
            control_points: &moved,
            form: c.form,
            u_multiplicities: &c.u_multiplicities,
            v_multiplicities: &c.v_multiplicities,
            u_knots: &c.u_knots,
            v_knots: &c.v_knots,
            knot_type: c.knot_type,
            weights: (!c.weights.is_empty()).then_some(c.weights.as_slice()),
            uv_domain: None,
        })
        .unwrap();
        let mut off = pb.clone();
        off.net = net;
        assert!(super::super::recertify::recertify(&k, &off).is_err());
    }
}

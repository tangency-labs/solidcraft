//! Whether a surface is a plane, cylinder, cone, sphere or torus within a tolerance, and which
//! one: a query for the exact algorithms (analytic intersections, blends, offsets), so that a
//! face held as a NURBS (as many STEP files and older designs hold every face) takes them like
//! a face held as its analytic surface. The surface is never changed.
//!
//! A surface of one of those kinds answers with its own numbers. A NURBS form is sampled on a
//! grid of points and unit normals, and the candidates are fitted to the samples:
//!
//! - a plane: every normal one direction, every point on the plane through one of them;
//! - a sphere: the point nearest every normal line in the least-squares sense, the mean
//!   distance to it;
//! - a cylinder, cone or torus: these are surfaces of revolution, whose normal lines all meet
//!   the axis. In Plücker coordinates a line `(d, m)` meets the axis `(a, b)` exactly when
//!   `a . m + d . b = 0`, which is linear in the axis, so the axis is the eigenvector of the
//!   least eigenvalue of the normals' 6 x 6 moment matrix (H. Pottmann and T. Randrup,
//!   "Rotational and helical surface approximation for reverse engineering", Computing 60,
//!   1998). Each sample is then a point `(h, rho)` of the meridian, its height along the axis
//!   and its distance from it, and the meridian is fitted by least squares: a line parallel
//!   to the axis (a cylinder), any line (a cone), a circle (a torus).
//!
//! The first candidate, in that order, that holds every sample within the screening tolerance
//! with numbers within [`NUMBERS_REL`] of the form's size names the kind. Where the form has
//! that kind's standard structure (rational quadratic circles), [`AnalyticSupport::derive`]
//! reads the exact numbers and frame off its control
//! points; otherwise the fitted numbers stand, a cylinder's refined once where they are not
//! proved as they are. Either is then proved on the form: [`lies_on`]
//! (the form is the shape to the rounding of its stored points, `exact`), or, failing that,
//! every point of a grid of at least four samples per control point and direction within the
//! caller's tolerance of it.
//!
//! Upstream: none (not upstream).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`analytic_of`]      | (none)   |
//! | [`analytic_of_form`] | (none)   |
//! | [`revolved_arc_of`]  | (none)   |
//! | [`Recognised`]       | (none)   |
//! | [`torus_of`]         | (none)   |
//! | [`RecognisedTorus`]  | (none)   |
//!
//! Deviations: none (no upstream counterpart). No recursion.

use std::borrow::Cow;

use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::matrix::Matrix;
use crate::geom::tol::{context_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::bezier::{degree_reduce_coefs, reduce_degree};
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_tool::p1::decompose_to_bez;
use crate::surface::implicit::{lies_on, plane_of_net, AnalyticSupport, Implicit, SupportKind};
use crate::surface::surface::Surface;

/// A recognised analytic surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recognised {
    /// The surface's implicit form: its kind and numbers.
    pub implicit: Implicit,
    /// Whether the surface is that analytic surface to the rounding of its stored points (an
    /// analytic surface, or a NURBS form proved by [`lies_on`]); otherwise it is within the
    /// tolerance asked for at every sample checked.
    pub exact: bool,
    /// The analytic support with its frame, where the surface has one: an analytic surface's
    /// own, or the one [`AnalyticSupport::derive`] reads off a NURBS form of the standard
    /// structure (proved by [`lies_on`]). [`AnalyticSupport::build`] makes it the analytic
    /// surface on the form's own parametrisation. `implicit` is then this support's.
    pub support: Option<AnalyticSupport>,
}

/// The analytic kind of an implicit surface.
fn kind_of(a: &Implicit) -> SupportKind {
    match a {
        Implicit::Plane { .. } => SupportKind::Plane,
        Implicit::Cone { tan_angle, .. } if *tan_angle == 0.0 => SupportKind::Cylinder,
        Implicit::Cone { .. } => SupportKind::Cone,
        Implicit::Sphere { .. } => SupportKind::Sphere,
        Implicit::Torus { .. } => SupportKind::Torus,
    }
}

/// The kind `kind` read off `form`'s structure and proved on it ([`lies_on`]): the support
/// [`AnalyticSupport::derive`] reads (a plane's affine net, a revolution's rational quadratic
/// circles), or for a plane whose net is not its affine parametrisation, the plane of its net
/// ([`plane_of_net`]). `None` where the form has no such structure.
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation from the derivation; those of [`lies_on`].
fn structural(
    k: &Kernel,
    kind: SupportKind,
    form: &BSplineSurface,
) -> Result<Option<(Implicit, Option<AnalyticSupport>)>> {
    match AnalyticSupport::derive(k, kind, form) {
        Ok(support) => {
            if lies_on(form, &support.implicit())? {
                return Ok(Some((support.implicit(), Some(support))));
            }
        }
        Err(e @ (SolidError::Unported { .. } | SolidError::Cancelled { .. })) => return Err(e),
        Err(_) => {}
    }
    if kind == SupportKind::Plane {
        return Ok(plane_of_net(form)?.map(|a| (a, None)));
    }
    Ok(None)
}

/// The sample steps per direction the candidates are fitted to (a 13 x 13 grid).
const GRID: usize = 12;

/// The smallest screening tolerance, relative to the form's size: the samples of an exact form
/// lie on its shape to the rounding of evaluating the form (a few hundred ulps of its size),
/// and the fitted numbers are that close, far inside this.
const SCREEN_REL: f64 = 1e-9;

/// The largest multiple of the form's size a fitted number may be (#30527). A number past it
/// has an ulp of its own above the smallest screening tolerance (`SCREEN_REL * size`): the
/// rounding of the number alone then exceeds what a candidate must hold every sample to, so
/// it can hold them only through the cancellation of its equation, not geometry — a cubic
/// Bezier profile extruded and turned about an axis came back an exact torus of major radius
/// 1.4e17 and minor radius 6.1e18 on a 100 mm patch, and a loft wall a cylinder of radius
/// 1.6e19. A least-squares fit of such numbers is ill-conditioned: the meridian or normal
/// data is degenerate enough for the solution to run away, and the cancellation in the
/// implicit equation (which grows with the fourth power of a torus's radii) swallows the
/// residual. The limit is `2^52 * SCREEN_REL` (~4.5e6), rounded down to 1e6; a comparison
/// with it is false for NaN and infinite, which a run-away fit also produces.
const NUMBERS_REL: f64 = 1e6;

/// The analytic surface `s` is within `tol`: its own kind and numbers when it is a plane,
/// cylinder, cone, sphere or torus, else the one its NURBS form is ([`analytic_of_form`]).
/// `None` for a surface of no such shape, or with no NURBS form.
///
/// # Errors
///
/// Those of making the form and of evaluating it.
pub fn analytic_of(k: &Kernel, s: &Surface, tol: f64) -> Result<Option<Recognised>> {
    if let Some(a) = AnalyticSupport::of(s) {
        return Ok(Some(Recognised {
            implicit: a.implicit(),
            exact: true,
            support: Some(a),
        }));
    }
    match crate::blend::fillet_section::station::as_b_spline(k, s)? {
        Some(form) => analytic_of_form(k, &form, tol),
        None => Ok(None),
    }
}

/// The plane, cylinder, cone, sphere or torus the NURBS `form` is, proved on it: exactly
/// ([`lies_on`]) or with every sample of a dense grid within `tol`. `None` where no candidate
/// fits the samples or none is proved.
///
/// # Errors
///
/// Those of evaluating the form and of [`lies_on`].
pub fn analytic_of_form(k: &Kernel, form: &BSplineSurface, tol: f64) -> Result<Option<Recognised>> {
    let Some(samples) = Samples::of(k, form)? else {
        return Ok(None);
    };
    let screen = tol.max(SCREEN_REL * samples.size);
    let Some(implicit) = samples.fit(screen)? else {
        return Ok(None);
    };
    // the kind's own numbers where the form has its standard structure: read off its control
    // circles, they are exact where a least-squares fit is only close
    if let Some((implicit, support)) = structural(k, kind_of(&implicit), form)? {
        return Ok(Some(Recognised {
            implicit,
            exact: true,
            support,
        }));
    }
    if lies_on(form, &implicit)? {
        return Ok(Some(Recognised {
            implicit,
            exact: true,
            support: None,
        }));
    }
    // the axis is an eigenvector of squared numbers, so the fit can miss an exact form by more
    // than the form's own rounding: a cylinder's numbers are refined once and proved again
    if let Some(refined) = samples.refined_cylinder(&implicit)? {
        if lies_on(form, &refined)? {
            return Ok(Some(Recognised {
                implicit: refined,
                exact: true,
                support: None,
            }));
        }
    }
    if tol > 0.0 && within(form, &implicit, tol)? {
        return Ok(Some(Recognised {
            implicit,
            exact: false,
            support: None,
        }));
    }
    Ok(None)
}

/// The circle arc revolved about an axis that the NURBS form of `s` is, every sample of a dense grid
/// within `tol` (at least [`SCREEN_REL`] of its size), as the torus its tube is. `major` is signed: negative
/// where the arc's centre is past the axis, as a barrel's is, whose wall is the inner part of a
/// torus that runs through itself. [`analytic_of`] names no such torus, and only its caller knows
/// that `major` may be negative here. `None` for any other surface, a sphere included (its axis
/// can't be read off it).
///
/// # Errors
///
/// Those of making the form and of evaluating it.
pub fn revolved_arc_of(k: &Kernel, s: &Surface, tol: f64) -> Result<Option<Implicit>> {
    if let Some(a @ Implicit::Torus { .. }) = AnalyticSupport::of(s).map(|a| a.implicit()) {
        return Ok(Some(a));
    }
    let Some(form) = crate::blend::fillet_section::station::as_b_spline(k, s)? else {
        return Ok(None);
    };
    let Some(samples) = Samples::of(k, &form)? else {
        return Ok(None);
    };
    let tol = tol.max(SCREEN_REL * samples.size);
    let fits = |a: &Implicit| samples.sane(a) && samples.holds(a, tol);
    if samples.sphere()?.is_some_and(|a| fits(&a)) {
        return Ok(None);
    }
    let Some((origin, axis)) = samples.axis()? else {
        return Ok(None);
    };
    let Some(arc) = samples.revolved_circle(origin, axis)?.filter(fits) else {
        return Ok(None);
    };
    Ok(within(&form, &arc, tol)?.then_some(arc))
}

/// A torus a surface is ([`torus_of`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecognisedTorus {
    /// The torus ([`Implicit::Torus`]): its centre, its axis, its ring's radius (above 0)
    /// and its tube's.
    pub implicit: Implicit,
    /// Whether the surface lies on the part of the torus past its axis from its tube's
    /// centre: the lemon of a spindle torus (its tube wider than its ring), each of whose
    /// points is the tube's radius from the ring point across the axis.
    pub past_axis: bool,
    /// Whether the surface is that torus to the rounding of its stored points (proved by
    /// [`lies_on`]); otherwise it is within the model's zone tolerance of it at every point of
    /// a dense grid ([`within`]), as a form whose points were written with fewer digits is.
    pub exact: bool,
}

/// The torus the surface `s` is over the parameter box `domain`: its NURBS form cut to the box
/// ([`BSplineSurface::copy_sub_patch`], which only inserts knots, so the part is the same
/// surface), and that part's torus, in two steps.
///
/// First the proof: the torus [`AnalyticSupport::derive`] reads off the form's rational
/// quadratic circles, proved on it to the rounding of its stored points ([`lies_on`]), with
/// numbers within [`NUMBERS_REL`] of its size. These are [`analytic_of_form`]'s proof and bound
/// for a torus, with no candidate fitted first: that fit takes only a ring radius above 0, and
/// a lemon's meridian circle has its centre across the axis. A form of a higher degree than
/// (2, 2) has its circles read at degree 2 ([`circles_at_degree_two`]) and the torus read off
/// them proved on the form itself. Which part of the torus the form lies on is read as the
/// torus's own conventions read it (`Torus::conventions_on`): a point of the torus is on its
/// tube centre's side exactly where its distance from the centre, squared, is above `r² − R²`,
/// which is read at the form's sample point farthest from the axis, the one farthest from where
/// the two parts meet.
///
/// Where the proof fails, the torus fitted to the form's samples: the first kind of
/// [`analytic_of_form`]'s fit that holds them, where it is a torus, and else the torus whose
/// meridian circle has its centre across the axis ([`Samples::revolved_circle`], a lemon), taken
/// where every sample and every point of [`within`]'s grid lies within the model's zone
/// tolerance of it (the session's `SM_ZONE_TOL_3D`, 1e-5 mm by default, within which two
/// surfaces are one to a boolean): `exact` false. This is [`analytic_of_form`]'s second step,
/// at that tolerance, for a form whose points were written with fewer digits (8 significant
/// digits put a point some 5e-6 mm off at 100 mm). It is sampled, not proved. A form that only
/// comes nearer a torus than its points' rounding but farther than the zone tolerance is none;
/// a box that covers part of a longer form is a torus where that part is one.
///
/// `None` for a surface with no NURBS form, a box the form cannot be cut to, a form that spans
/// no area or is no torus by either step, and a ring radius or a tube radius that is not a
/// number above 0.
///
/// # Errors
///
/// Those of making the form; [`SolidError::Unported`] and cancellation from the derivation;
/// those of [`lies_on`] and of evaluating the form.
pub fn torus_of(k: &Kernel, s: &Surface, domain: &Extent2d) -> Result<Option<RecognisedTorus>> {
    let Some(whole) = crate::blend::fillet_section::station::as_b_spline(k, s)? else {
        return Ok(None);
    };
    let Ok(form) = whole.copy_sub_patch(domain) else {
        return Ok(None);
    };
    let Some(samples) = Samples::of(k, &form)? else {
        return Ok(None);
    };
    if let Some(proved) = proved_torus(k, &form, &samples)? {
        return Ok(Some(proved));
    }
    let zone = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
    // the samples' first kind that fits them within the zone tolerance, as `analytic_of_form`
    // takes it: a simpler kind (a sphere, of a ring radius 0) is that kind, not a torus
    let fitted = match samples.fit(zone)? {
        Some(torus @ Implicit::Torus { .. }) => torus,
        Some(_) => return Ok(None),
        None => {
            // a lemon, which that fit leaves out: its meridian circle's centre across the axis
            let Some((origin, axis)) = samples.axis()? else {
                return Ok(None);
            };
            match samples.revolved_circle(origin, axis)? {
                Some(lemon @ Implicit::Torus { major, .. })
                    if major < 0.0 && samples.sane(&lemon) && samples.holds(&lemon, zone) =>
                {
                    lemon
                }
                _ => return Ok(None),
            }
        }
    };
    let Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    } = fitted
    else {
        return Ok(None);
    };
    if !within(&form, &fitted, zone)? {
        return Ok(None);
    }
    Ok(Some(RecognisedTorus {
        implicit: Implicit::Torus {
            centre,
            axis,
            major: major.abs(),
            minor,
        },
        past_axis: major < 0.0,
        exact: false,
    }))
}

/// [`torus_of`]'s first step on the form `form` with its samples `samples`: the torus read off
/// its circles and proved on it, and its part. `None` where none is proved.
///
/// # Errors
///
/// As [`torus_of`].
fn proved_torus(
    k: &Kernel,
    form: &BSplineSurface,
    samples: &Samples,
) -> Result<Option<RecognisedTorus>> {
    let Some(circles) = circles_at_degree_two(form)? else {
        return Ok(None);
    };
    let Some((
        implicit @ Implicit::Torus {
            centre,
            axis,
            major,
            minor,
        },
        _,
    )) = structural(k, SupportKind::Torus, &circles)?
    else {
        return Ok(None);
    };
    if !(major.is_finite() && minor.is_finite() && major > 0.0 && minor > 0.0) {
        return Ok(None);
    }
    // a torus read off circles brought down to degree 2 is proved on the form itself
    if matches!(circles, Cow::Owned(_)) && !lies_on(form, &implicit)? {
        return Ok(None);
    }
    if !samples.sane(&implicit) {
        return Ok(None);
    }
    let from_axis = |p: Vec3| {
        let v = p - centre;
        (v - axis * v.dot(axis)).length()
    };
    let Some(far) = samples
        .points
        .iter()
        .copied()
        .max_by(|a, b| from_axis(*a).total_cmp(&from_axis(*b)))
    else {
        return Ok(None);
    };
    let reach = far - centre;
    let past_axis = at_most(reach.dot(reach) + major * major - minor * minor, 0.0);
    Ok(Some(RecognisedTorus {
        implicit,
        past_axis,
        exact: true,
    }))
}

/// The form to read a torus's circles off at degree (2, 2): `form` itself where both its
/// degrees are 2; where one is higher (a torus's form raised in degree, as a STEP file may hold
/// it), its first Bézier patch with each direction brought down to degree 2 one degree at a
/// time ([`reduce_degree`] on each row and column of homogeneous control points). The lowering
/// gives the patch back exactly where the form is a raised degree-2 form, to its rounding; it
/// is a reading, which [`torus_of`] proves on the form itself. `None` for a degree below 2 or
/// a form of no weights (a polynomial form lies on no torus), and where the lowering refuses
/// the form's degree.
///
/// # Errors
///
/// Those of the Bézier decomposition.
fn circles_at_degree_two(form: &BSplineSurface) -> Result<Option<Cow<'_, BSplineSurface>>> {
    let (p, q) = (form.degree(SurfParamType::U), form.degree(SurfParamType::V));
    if p < 2 || q < 2 {
        return Ok(None);
    }
    if p == 2 && q == 2 {
        return Ok(Some(Cow::Borrowed(form)));
    }
    let Some(nurb) = form.gw_nurb().filter(|_| form.is_rational()) else {
        return Ok(None);
    };
    let patches = decompose_to_bez(nurb)?;
    let Some(first) = patches.first().and_then(|row| row.first()) else {
        return Ok(None);
    };
    // the patch's own parameter range, at degree 2
    let ends = |knots: &[f64]| {
        let (a, b) = (*knots.first()?, *knots.last()?);
        Some(vec![a, a, a, b, b, b])
    };
    let (Some(u_knots), Some(v_knots)) = (ends(first.u_knots()), ends(first.v_knots())) else {
        return Ok(None);
    };
    // the rows run along v; each is brought to degree 2, then each column along u
    let Some(rows) = first
        .rows()
        .map(|row| lowered(row.to_vec(), q))
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let columns = (0..=2).map(|j| {
        lowered(
            rows.iter().filter_map(|row| row.get(j).copied()).collect(),
            p,
        )
    });
    let Some(columns) = columns.collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    let net = (0..=2)
        .map(|i| {
            columns
                .iter()
                .filter_map(|column| column.get(i).copied())
                .collect()
        })
        .collect();
    let Ok(patch) = crate::nurbs::srf_basic::Surface::new(net, 2, 2, u_knots, v_knots) else {
        return Ok(None);
    };
    Ok(Some(Cow::Owned(BSplineSurface::from_nurb(patch, true))))
}

/// The Bézier curve of homogeneous control points `points`, of degree `degree`, brought down
/// to degree 2 ([`reduce_degree`], one degree at a time); `None` where the points are not
/// `degree + 1` or the lowering refuses the degree.
fn lowered(mut points: Vec<CPoint>, degree: usize) -> Option<Vec<CPoint>> {
    if points.len() != degree.checked_add(1)? {
        return None;
    }
    for d in (3..=degree).rev() {
        let coefs = degree_reduce_coefs(d).ok()?;
        points = reduce_degree(&points, d, &coefs).ok()?.qw;
    }
    Some(points)
}

/// Whether every point of a grid of at least four samples per control point (and [`GRID`])
/// in each direction of `form` is within `tol` of `a`.
fn within(form: &BSplineSurface, a: &Implicit, tol: f64) -> Result<bool> {
    let steps = |dir| (4 * form.number_control_points(dir)).max(GRID);
    let (nu, nv) = (steps(SurfParamType::U), steps(SurfParamType::V));
    let d = form.natural_uv_domain();
    for i in 0..=nu {
        for j in 0..=nv {
            let p = form.evaluate_point(d.evaluate(ratio(i, nu), ratio(j, nv)))?;
            if !at_most(a.distance(p), tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether `x <= tol` (false for NaN).
fn at_most(x: f64, tol: f64) -> bool {
    matches!(
        x.partial_cmp(&tol),
        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
    )
}

/// `i / n` as a double.
fn ratio(i: usize, n: usize) -> f64 {
    i as f64 / n as f64
}

/// A form's samples: its points, the unit normals where it has one (not at a pole or apex,
/// where a first derivative vanishes and the cross product is rounding), the points' centroid
/// and the diagonal of their box.
struct Samples {
    points: Vec<Vec3>,
    normals: Vec<(Vec3, Vec3)>,
    centroid: Vec3,
    size: f64,
}

impl Samples {
    /// The samples of `form` on a `(GRID + 1)^2` grid; `None` for a form that spans no area
    /// (its box a point, or fewer than six normals).
    fn of(k: &Kernel, form: &BSplineSurface) -> Result<Option<Self>> {
        let d = form.natural_uv_domain();
        let mut points = Vec::new();
        let mut normals = Vec::new();
        for i in 0..=GRID {
            for j in 0..=GRID {
                let uv: Point2 = d.evaluate(ratio(i, GRID), ratio(j, GRID));
                let (p, su, sv) = crate::surface::surface::p1::evaluate_1st_derivatives(
                    k,
                    form,
                    uv,
                    Side::Left,
                    Side::Left,
                )?;
                points.push(p);
                // a normal only where the tangents span an area well above their rounding
                let c = su.cross(sv);
                let spans = c.length() > f64::EPSILON.sqrt() * su.length() * sv.length();
                if let (true, Ok(n)) = (spans, c.unitize()) {
                    normals.push((p, n));
                }
            }
        }
        let lo = points
            .iter()
            .fold(Vec3::new(f64::MAX, f64::MAX, f64::MAX), |m, p| {
                Vec3::new(m.x.min(p.x), m.y.min(p.y), m.z.min(p.z))
            });
        let hi = points
            .iter()
            .fold(Vec3::new(f64::MIN, f64::MIN, f64::MIN), |m, p| {
                Vec3::new(m.x.max(p.x), m.y.max(p.y), m.z.max(p.z))
            });
        let size = (hi - lo).length();
        if !(size.is_finite() && size > 0.0) || normals.len() < 6 {
            return Ok(None);
        }
        Ok(Some(Self {
            points,
            normals,
            centroid: (lo + hi) * 0.5,
            size,
        }))
    }

    /// Whether every sample point is within `tol` of `a`.
    fn holds(&self, a: &Implicit, tol: f64) -> bool {
        self.points.iter().all(|p| at_most(a.distance(*p), tol))
    }

    /// Whether `a`'s numbers are within [`NUMBERS_REL`] of the samples' scale (see the
    /// constant's derivation): a plane's origin is a sample point, the rest are a centre or
    /// axis point measured from the samples' centroid, and the radii.
    fn sane(&self, a: &Implicit) -> bool {
        let d = NUMBERS_REL * self.size;
        let near = |p: Vec3| (p - self.centroid).length() <= d;
        match a {
            Implicit::Plane { .. } => true,
            Implicit::Sphere { centre, radius } => near(*centre) && *radius <= d,
            Implicit::Cone { origin, radius, .. } => near(*origin) && *radius <= d,
            Implicit::Torus {
                centre,
                major,
                minor,
                ..
            } => near(*centre) && major.abs() <= d && *minor <= d,
        }
    }

    /// The first of a plane, sphere, cylinder, cone or torus that holds every sample within
    /// `tol` and whose numbers are within [`NUMBERS_REL`] of the samples' scale.
    fn fit(&self, tol: f64) -> Result<Option<Implicit>> {
        let fits = |a: Implicit| (self.sane(&a) && self.holds(&a, tol)).then_some(a);
        if let Some(a) = self.plane().and_then(fits) {
            return Ok(Some(a));
        }
        if let Some(a) = self.sphere()?.and_then(fits) {
            return Ok(Some(a));
        }
        for (origin, axis) in self.axes()?.into_iter().flatten() {
            for candidate in self.revolved(origin, axis)? {
                if let Some(a) = fits(candidate) {
                    return Ok(Some(a));
                }
            }
        }
        Ok(None)
    }

    /// The plane through the middle normal's point, square to it.
    fn plane(&self) -> Option<Implicit> {
        let &(origin, normal) = self.normals.get(self.normals.len() / 2)?;
        Some(Implicit::Plane { origin, normal })
    }

    /// The sphere about the point nearest every normal line (least squares: the sum over the
    /// normals of `I - n n^T` applied to the point equals it applied to the sample), of the
    /// mean distance from it.
    fn sphere(&self) -> Result<Option<Implicit>> {
        let mut m = [0.0_f64; 9];
        let mut rhs = [0.0_f64; 3];
        for &(p, n) in &self.normals {
            let q = (p - self.centroid) * (1.0 / self.size);
            let (nv, qv) = ([n.x, n.y, n.z], [q.x, q.y, q.z]);
            for r in 0..3 {
                for c in 0..3 {
                    let eye = if r == c { 1.0 } else { 0.0 };
                    let e = eye - at(&nv, r) * at(&nv, c);
                    if let Some(x) = m.get_mut(r * 3 + c) {
                        *x += e;
                    }
                    if let Some(x) = rhs.get_mut(r) {
                        *x += e * at(&qv, c);
                    }
                }
            }
        }
        let Some(x) = solve(3, &m, &rhs)? else {
            return Ok(None);
        };
        let centre = self.centroid + Vec3::new(at(&x, 0), at(&x, 1), at(&x, 2)) * self.size;
        let radius = mean(self.points.iter().map(|p| (*p - centre).length()));
        Ok((radius.is_finite() && radius > 0.0).then_some(Implicit::Sphere { centre, radius }))
    }

    /// The axis every normal line meets, least squares (the eigenvector of the normals' line
    /// complex of least eigenvalue): a point of it and its unit direction.
    fn axis(&self) -> Result<Option<(Vec3, Vec3)>> {
        let [least, _] = self.axes()?;
        Ok(least)
    }

    /// [`Samples::axis`], and the same read off the eigenvector of the second least eigenvalue.
    /// A cylinder's normals have two null vectors: its axis, and the line at infinity square to
    /// all of them, which has no direction. Rounding alone orders the two, so the axis can be
    /// the second. Neither is trusted here: whoever fits a shape about one checks every sample.
    fn axes(&self) -> Result<[Option<(Vec3, Vec3)>; 2]> {
        let mut m = [0.0_f64; 36];
        for &(p, n) in &self.normals {
            let q = (p - self.centroid) * (1.0 / self.size);
            let moment = q.cross(n);
            let row = [moment.x, moment.y, moment.z, n.x, n.y, n.z];
            for (r, &x) in row.iter().enumerate() {
                for (c, &y) in row.iter().enumerate() {
                    if let Some(e) = m.get_mut(r * 6 + c) {
                        *e += x * y;
                    }
                }
            }
        }
        let Ok(eig) = Matrix::from_row_major(6, 6, m.to_vec())?.eigen_system_jacobi() else {
            return Ok([None, None]);
        };
        // the eigenvalues ascend: column 0 is the least's
        let read = |column| -> Result<Option<(Vec3, Vec3)>> {
            let v = |r| eig.vectors.at(r, column);
            let a = Vec3::new(v(0)?, v(1)?, v(2)?);
            let b = Vec3::new(v(3)?, v(4)?, v(5)?);
            let Some((len, axis)) = a.length_and_unit() else {
                return Ok(None);
            };
            // the axis's point nearest the centroid, `a x b / |a|^2`, back in place
            let near = axis.cross(b * (1.0 / len));
            Ok(Some((self.centroid + near * self.size, axis)))
        };
        Ok([read(0)?, read(1)?])
    }

    /// The cylinder, cone and torus about the axis through `origin` along the unit `axis`
    /// that fit the samples' meridian points `(h, rho)` best, in that order.
    fn revolved(&self, origin: Vec3, axis: Vec3) -> Result<Vec<Implicit>> {
        let meridian: Vec<(f64, f64)> = self
            .points
            .iter()
            .map(|p| {
                let d = *p - origin;
                let h = d.dot(axis);
                (h, (d - axis * h).length())
            })
            .collect();
        let mut out = Vec::new();
        // a cylinder: rho constant
        let radius = mean(meridian.iter().map(|m| m.1));
        out.push(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: 0.0,
        });
        // a cone: rho = r + t h, heights and radii scaled by the size
        let s = 1.0 / self.size;
        let mut m = [0.0_f64; 4];
        let mut rhs = [0.0_f64; 2];
        for &(h, rho) in &meridian {
            let row = [1.0, h * s];
            for r in 0..2 {
                for c in 0..2 {
                    if let Some(x) = m.get_mut(r * 2 + c) {
                        *x += at(&row, r) * at(&row, c);
                    }
                }
                if let Some(x) = rhs.get_mut(r) {
                    *x += at(&row, r) * rho * s;
                }
            }
        }
        if let Some(x) = solve(2, &m, &rhs)? {
            out.push(Implicit::Cone {
                origin,
                axis,
                radius: at(&x, 0) * self.size,
                tan_angle: at(&x, 1),
            });
        }
        // a torus, its tube's centre on the meridian's own side of the axis
        if let Some(torus) = self.revolved_circle(origin, axis)? {
            if matches!(torus, Implicit::Torus { major, .. } if major > 0.0) {
                out.push(torus);
            }
        }
        Ok(out)
    }

    /// The cylinder `a` moved to where it fits the samples best to first order: one Gauss-Newton
    /// step on the distances left over, in its axis's place and direction and its radius. What is
    /// left over is known to the rounding of the samples and the step is small, so the rounding of
    /// the step's own equations no longer counts. `None` for another shape, or where the samples
    /// do not fix the step.
    fn refined_cylinder(&self, a: &Implicit) -> Result<Option<Implicit>> {
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } = *a
        else {
            return Ok(None);
        };
        if tan_angle != 0.0 {
            return Ok(None);
        }
        // two directions square to the axis, off the world axis it leans on least
        let least = [axis.x, axis.y, axis.z]
            .iter()
            .fold(f64::MAX, |m, c| m.min(c.abs()));
        let off = if axis.x.abs() <= least {
            Vec3::new(1.0, 0.0, 0.0)
        } else if axis.y.abs() <= least {
            Vec3::new(0.0, 1.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let Some((_, x)) = axis.cross(off).length_and_unit() else {
            return Ok(None);
        };
        let y = axis.cross(x);
        // with `u` a sample's direction from the axis, `h` its height along it, the distance from
        // the axis less the radius is `u . move + (h / size) u . turn + change` to first order
        let mut m = [0.0_f64; 25];
        let mut rhs = [0.0_f64; 5];
        for p in &self.points {
            let d = *p - origin;
            let h = d.dot(axis);
            let Some((rho, u)) = (d - axis * h).length_and_unit() else {
                return Ok(None);
            };
            let (ux, uy, s) = (u.dot(x), u.dot(y), h / self.size);
            let row = [ux, uy, s * ux, s * uy, 1.0];
            for r in 0..5 {
                for c in 0..5 {
                    if let Some(e) = m.get_mut(r * 5 + c) {
                        *e += at(&row, r) * at(&row, c);
                    }
                }
                if let Some(e) = rhs.get_mut(r) {
                    *e += at(&row, r) * (rho - radius);
                }
            }
        }
        let Some(step) = solve(5, &m, &rhs)? else {
            return Ok(None);
        };
        let turn = (x * at(&step, 2) + y * at(&step, 3)) * (1.0 / self.size);
        let Some((_, axis)) = (axis + turn).length_and_unit() else {
            return Ok(None);
        };
        let refined = Implicit::Cone {
            origin: origin + x * at(&step, 0) + y * at(&step, 1),
            axis,
            radius: radius + at(&step, 4),
            tan_angle,
        };
        Ok(self.sane(&refined).then_some(refined))
    }

    /// The circle that fits the samples' meridian points about the axis through `origin` along the
    /// unit `axis` best, as a torus: `major` negative where its centre is past the axis.
    ///
    /// The points are taken from their mean point. Taken from the axis, the constant `c` is the
    /// circle's radius squared less its centre's distance squared, and for a nearly straight arc both
    /// are far larger than the part: their rounding left the circle off its own points by up to some
    /// 1e-9 of the size, and farther off the arc carried on past them (#41154). The mean point lies
    /// within the arc's sagitta of the circle, so from it `c` is small (twice the radius times that
    /// distance), and the circle holds the points to their own rounding.
    fn revolved_circle(&self, origin: Vec3, axis: Vec3) -> Result<Option<Implicit>> {
        let s = 1.0 / self.size;
        let meridian: Vec<(f64, f64)> = self
            .points
            .iter()
            .map(|p| {
                let d = *p - origin;
                let h = d.dot(axis);
                (h, (d - axis * h).length())
            })
            .collect();
        let (h_mean, rho_mean) = (
            mean(meridian.iter().map(|m| m.0)),
            mean(meridian.iter().map(|m| m.1)),
        );
        // the meridian circle (h - h0)^2 + (rho - R)^2 = r^2, about the mean, linear as
        // h^2 + rho^2 = 2 h0 h + 2 R rho + c
        let mut m = [0.0_f64; 9];
        let mut rhs = [0.0_f64; 3];
        for &(h, rho) in &meridian {
            let (h, rho) = ((h - h_mean) * s, (rho - rho_mean) * s);
            let row = [2.0 * h, 2.0 * rho, 1.0];
            for r in 0..3 {
                for c in 0..3 {
                    if let Some(x) = m.get_mut(r * 3 + c) {
                        *x += at(&row, r) * at(&row, c);
                    }
                }
                if let Some(x) = rhs.get_mut(r) {
                    *x += at(&row, r) * (h * h + rho * rho);
                }
            }
        }
        let Some(x) = solve(3, &m, &rhs)? else {
            return Ok(None);
        };
        let (h0, major, c) = (at(&x, 0), at(&x, 1), at(&x, 2));
        let minor = (c + h0 * h0 + major * major).sqrt();
        Ok((minor.is_finite() && minor > 0.0).then(|| Implicit::Torus {
            centre: origin + axis * (h0 * self.size + h_mean),
            axis,
            major: major * self.size + rho_mean,
            minor: minor * self.size,
        }))
    }
}

/// `v[i]`, or NaN past its end (which no fit accepts).
fn at(v: &[f64], i: usize) -> f64 {
    v.get(i).copied().unwrap_or(f64::NAN)
}

/// The mean of `xs`; NaN for none.
fn mean(xs: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = xs.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    sum / ratio(n, 1)
}

/// The solution of the `n x n` normal equations `m x = rhs`; `None` where they are singular.
fn solve(n: usize, m: &[f64], rhs: &[f64]) -> Result<Option<Vec<f64>>> {
    let s = Matrix::from_row_major(n, n, m.to_vec())?;
    Ok(match s.solve_linear_system(rhs) {
        Ok(sol) if !sol.near_singular && sol.x.iter().all(|x| x.is_finite()) => Some(sol.x),
        _ => None,
    })
}

//! Free curves: a B-spline from the control points a designer places, one of its control points
//! moved, the curve under an affine map, the curve seen in two views, its curvature comb, the
//! blend from one curve's end to another's, circles and arcs, a planar biarc, a curve extended at
//! an end, two curves joined end to end, the point of a curve nearest a given point or a ray, and
//! a planar curve offset in its plane ([`offset_planar`]: the kernel's trimmed offset, its distance measured by
//! [`solidcore::query::deviation::distance_deviation`]), and a curve on a sheet offset along its
//! surface ([`offset_on_surface`]: the kernel's
//! [`solidcore::curve::geodesic_offset::geodesic_offset`]).
//! The curve is the record's ([`Curve`]); the knots, the map's carrying of the control points,
//! the views' meeting, the curvature, the blend, the circles, the extension and the nearest point
//! are the kernel's ([`solidcore::nurbs::knots::clamped_uniform`],
//! [`solidcore::nurbs::crv_basic::Curve::transform`],
//! [`solidcore::intersect::views::curves_from_views`],
//! [`solidcore::query::continuity::curve_comb`], [`solidcore::curve::blend::blend_curve`],
//! [`solidcore::curve::ellipse::Ellipse::arc`],
//! [`solidcore::curve::ellipse::Ellipse::circle_from_3_points`],
//! [`solidcore::nurbs::crv_basic::Curve::extend_by_dist`],
//! [`solidcore::nurbs::b_spline_curve::BSplineCurve::join_with`],
//! [`solidcore::curve::curve::Curve::drop_point`],
//! [`solidcore::intersect::api_intersectors::curve_crossings`]). Ops checks the inputs and
//! converts.

use solidcore::curve::arc::ArcDefinition;
use solidcore::curve::blend::{self as kblend, BlendEnd};
use solidcore::curve::curve::Curve as KCurve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::curve::from_parameters::{from_parameters, record_parameter, EdgeCurve};
use solidcore::geom::certified::Verdict;
use solidcore::geom::global_solver::SolverOperation;
use solidcore::intersect::api_intersectors;
use solidcore::intersect::views::{curves_from_views, views_do_not_meet};
use solidcore::kernel::Kernel;
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::crv_adv::p1::{Continuity, CurveEnd};
use solidcore::nurbs::crv_geom::ToleranceKind;
use solidcore::nurbs::geom::Interval;
use solidcore::nurbs::knots::{clamped_uniform, MAX_DEGREE};
use solidcore::nurbs::math::{MatrixType, RealMatrix};
use solidcore::prism::profile;
use solidcore::query::continuity;
use solidcore::{Point3, SolidError, Vec3};
use solidcore_convert::{record_seg2, record_vec2, vec2};
use solidcore_record::brep::{check_curve, check_interval, Budget, Curve, Invalid, Natural};
use solidcore_record::{Seg2, Vec2};

use crate::body::REGULAR_RATIO;
use crate::continuity::{tooth, CombTooth, MAX_COMB_TEETH, MIN_COMB_TEETH};
use crate::curve_knots::{net_of, nurb_of, record_of};
use crate::session::run;
use crate::sweep::{coord_ok, CURVE_MAX_POINTS};
use crate::{Error, Result};

pub use solidcore_record::curve_query::{
    Crossing, CubicPiece, CubicStanding, CurvePoint, CurveRayPoint, EllipseClosest, EllipseTarget,
    PlanePart, PlaneSection,
};

impl crate::session::Answer for solidcore::curve::hermite_curve::CubicStanding {}

/// [`CubicStanding`] of the cubic Bezier curve through `points` on `[0, 1]`, the curve a profile
/// cubic is built as: its chord where the whole curve (bounded by the larger distance of its
/// inner control points from the finite chord, the convex hull property) lies within the model's
/// zone tolerance of it, else whether the B-spline curve check passes it
/// ([`solidcore::curve::hermite_curve::classify_cubic`]).
///
/// # Errors
/// [`Error::Argument`] if a coordinate is not finite or exceeds the coordinate bound; those of
/// the session.
pub fn classify_cubic(points: [[f64; 3]; 4]) -> Result<CubicStanding> {
    if !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    run("classify_cubic", |k| {
        solidcore::curve::hermite_curve::classify_cubic(k, points.map(point))
    })
    .map(solidcore_convert::record_cubic_standing)
}

impl crate::session::Answer for Vec<CubicPiece> {}

/// The cubic Bezier curve through `points` on `[0, 1]` as pieces the model can keep, in order:
/// the whole curve unless the B-spline curve check refuses it, else the same curve split exactly
/// (de Casteljau) into pieces that each pass the check or lie within the zone tolerance of their
/// chord, or the whole curve, refused, when no such split exists
/// ([`solidcore::curve::hermite_curve::cubic_pieces`]).
///
/// # Errors
/// [`Error::Argument`] if a coordinate is not finite or exceeds the coordinate bound; those of
/// the session.
pub fn cubic_pieces(points: [[f64; 3]; 4]) -> Result<Vec<CubicPiece>> {
    if !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    run("cubic_pieces", |k| {
        let pieces = solidcore::curve::hermite_curve::cubic_pieces(k, points.map(point))?;
        Ok(pieces
            .into_iter()
            .map(|p| CubicPiece {
                points: p.points.map(|q| [q.x, q.y, q.z]),
                standing: solidcore_convert::record_cubic_standing(p.standing),
            })
            .collect())
    })
}

/// Which end of a curve a blend meets, and how ([`blend_curve`]).
pub use solidcore::curve::blend::{Contact, End};

/// The clamped B-spline with `points` as its control points, of `degree` (at most one less than
/// the number of points: two points make a line, three a quadratic), on `[0, 1]` with the
/// kernel's uniform knots. It passes through its first and last point.
///
/// # Errors
/// [`Error::Argument`] for fewer than two points, more than [`CURVE_MAX_POINTS`], a coordinate
/// that is not finite or past the coordinate bound, or a degree of 0 or past the kernel's most.
pub fn cv_curve(points: &[[f64; 3]], degree: usize) -> Result<Curve> {
    if points.len() < 2 || points.len() > CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    if degree == 0 || degree > MAX_DEGREE {
        return Err(Error::Argument);
    }
    let degree = degree.min(points.len() - 1);
    let knots = clamped_uniform(points.len(), degree).map_err(|_| Error::Argument)?;
    Ok(Curve::Spline {
        knots,
        points: points.to_vec(),
    })
}

/// `curve` with its control point `index` at `to`: its knots, degree and every other point as
/// they were. A spline's or a polyline's point. On a closed periodic spline (unclamped knots, its
/// polygon repeating its first `degree` points after its last, as
/// [`crate::curve_fit::closed_cv_curve`] makes it) a repeated point moves with its copy, so the
/// curve stays closed and smooth.
///
/// # Errors
/// [`Error::Argument`] for another kind of curve (a rational spline's point carries its weight),
/// an index past its points, or a point that is not finite or past the coordinate bound.
pub fn move_cv(curve: &Curve, index: usize, to: [f64; 3]) -> Result<Curve> {
    if !coord_ok(&to) {
        return Err(Error::Argument);
    }
    let twin = match curve {
        Curve::Spline { knots, points } => periodic_twin(knots, points, index),
        _ => None,
    };
    let mut moved = curve.clone();
    let (Curve::Spline { points, .. } | Curve::Polyline { points }) = &mut moved else {
        return Err(Error::Argument);
    };
    *points.get_mut(index).ok_or(Error::Argument)? = to;
    if let Some(copy) = twin {
        *points.get_mut(copy).ok_or(Error::Argument)? = to;
    }
    Ok(moved)
}

/// The index of the copy of control point `index` of a closed periodic spline: one whose knots
/// are periodic ([`solidcore::nurbs::knots::is_periodic`]) and whose last `degree` points
/// repeat its first `degree`. `None` for another spline, or a point that is not repeated.
fn periodic_twin(knots: &[f64], points: &[[f64; 3]], index: usize) -> Option<usize> {
    let degree = knots.len().checked_sub(points.len() + 1)?;
    let distinct = points.len().checked_sub(degree)?;
    if !solidcore::nurbs::knots::is_periodic(knots, degree) {
        return None;
    }
    let repeats =
        (0..degree).all(|i| points.get(i).is_some() && points.get(i) == points.get(i + distinct));
    if !repeats {
        return None;
    }
    if index < degree {
        Some(index + distinct)
    } else {
        index.checked_sub(distinct).filter(|i| *i < degree)
    }
}

/// `curve` under the affine `matrix`, as [`Body::transform`](crate::Body::transform) takes it:
/// rows 0-2 the images of x, y and z, row 3 the translation (`p' = p·A + t`), the fourth column
/// `(0, 0, 0, 1)`. Every control point is carried by the map
/// ([`solidcore::nurbs::crv_basic::Curve::transform`], `N_CrvTransform`); the degree, the knots
/// and the weights stay as they were. An affine map
/// commutes with the convex combinations a NURBS curve is made of, so the result is the image of
/// the curve itself, to the rounding of each carried point (none for a map whose entries are 0
/// and ±1 on a spline's points). Reflections, non-uniform scales and shears are maps like any
/// other. A spline or a rational spline, clamped or closed (a closed curve's repeated points are
/// carried alike, so it stays closed).
/// Lines and polylines keep their kinds, with their points carried by the kernel. Circles and
/// ellipses become exact rational quadratics through [`from_parameters`], then follow the same
/// control-point map. Their full-turn knot range is `[0, 360]`, the kernel conic's parameter,
/// not the record's angle in radians.
///
/// # Errors
/// [`Error::Argument`], before the curve is read, for a matrix the kernel does not prove regular
/// ([`solidcore::Transform::is_regular`] at [`REGULAR_RATIO`]: an entry not finite, a fourth
/// column that is not `(0, 0, 0, 1)`, a smallest scale not proved above the ratio of the
/// largest); [`Error::Argument`] for a traced [`Curve::SurfaceIntersection`], one the record
/// refuses, a conic with non-unit or non-square frame axes, or an image the record refuses
/// (out-of-range coordinates or a collapsed line or polyline segment); the kernel's status otherwise.
pub fn transform(curve: &Curve, matrix: &[[f64; 4]; 4]) -> Result<Curve> {
    let map = solidcore::Transform { m: *matrix };
    if map.is_regular(REGULAR_RATIO) != Verdict::Yes {
        return Err(Error::Argument);
    }
    check_curve(curve, &mut Budget::input()).map_err(|_| Error::Argument)?;
    // The kernel's matrix acts on a column (`x' = r00 x + r01 y + r02 z + r03`): the record's
    // row-vector matrix, its entries moved to their transposed places.
    let [[a00, a01, a02, a03], [a10, a11, a12, a13], [a20, a21, a22, a23], [a30, a31, a32, a33]] =
        *matrix;
    let rows = vec![
        vec![a00, a10, a20, a30],
        vec![a01, a11, a21, a31],
        vec![a02, a12, a22, a32],
        vec![a03, a13, a23, a33],
    ];
    run("curve::transform", |k| {
        let polygon = match curve {
            Curve::Line { start, end } => {
                let mut points = [*start, *end];
                map.transform_points(&mut points);
                let [start, end] = points;
                Some(Curve::Line { start, end })
            }
            Curve::Polyline { points } => {
                let mut points = points.clone();
                map.transform_points(&mut points);
                Some(Curve::Polyline { points })
            }
            _ => None,
        };
        if let Some(image) = polygon {
            return Ok(check_curve(&image, &mut Budget::input())
                .map(|()| image)
                .map_err(|_| Error::Argument));
        }
        let mut nurb = match curve {
            Curve::Circle { .. } | Curve::Ellipse { .. } => {
                let Ok(record) = solidcore_convert::curve(curve) else {
                    return Ok(Err(Error::Argument));
                };
                let made = match from_parameters(k, &record, [0.0, std::f64::consts::TAU]) {
                    Ok(made) => made,
                    Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
                    Err(e) => return Err(e),
                };
                let Some(nurb) = made.curve.b_spline_base().and_then(BSplineCurve::gw_nurb) else {
                    return Ok(Err(Error::Argument));
                };
                nurb.clone()
            }
            _ => match net_of(curve) {
                Ok(nurb) => nurb,
                Err(e) => return Ok(Err(e)),
            },
        };
        let columns = RealMatrix::from_rows(3, 3, rows, MatrixType::Full, 3)?;
        nurb.transform(&columns)?;
        Ok(record_of(&nurb))
    })?
}

/// The 3D curves seen as `a` along `a_dir` and as `b` along `b_dir` (a side view and a plan
/// view, say): where `a` extruded both ways along `a_dir` meets `b` extruded along `b_dir`, far
/// enough that none of it is left out ([`curves_from_views`], whose docs give the bound). Each
/// curve is a spline within the kernel's default approximation tolerance of both extrusions.
/// The directions need not be unit vectors; `a` and `b` are splines or rational splines, open or
/// closed.
///
/// # Errors
/// [`Error::Argument`] for a direction not finite or past the coordinate bound, of no length,
/// or (within the kernel's angular zero) parallel to the other, or a curve that is not a spline
/// the record takes; [`Error::Empty`] when the views do not meet; [`Error::Record`] for a
/// meeting curve the record cannot hold; the kernel's status otherwise.
pub fn two_view(a: &Curve, a_dir: [f64; 3], b: &Curve, b_dir: [f64; 3]) -> Result<Vec<Curve>> {
    if !coord_ok(&a_dir) || !coord_ok(&b_dir) {
        return Err(Error::Argument);
    }
    let (a, b) = (net_of(a)?, net_of(b)?);
    let ([ax, ay, az], [bx, by, bz]) = (a_dir, b_dir);
    run("curve::two_view", |k| {
        let curves =
            match curves_from_views(k, &a, Vec3::new(ax, ay, az), &b, Vec3::new(bx, by, bz)) {
                Ok(curves) => curves,
                Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
                Err(e) if views_do_not_meet(&e) => return Ok(Err(Error::Empty)),
                Err(e) => return Err(e),
            };
        let mut records = Vec::new();
        for c in &curves {
            let made = solidcore::curve::from_parameters::record_of(k, c, &c.natural_interval())?;
            match solidcore_convert::record_curve(made.curve) {
                Ok(record) => records.push(record),
                Err(Invalid(why)) => return Ok(Err(Error::Record(why.to_owned()))),
            }
        }
        Ok(Ok(records))
    })?
}

/// The curvature comb of `curve` over `interval` of its parameter: the kernel's curvature vector
/// at `teeth` even steps, both ends included. Stations where the curve has no tangent are left
/// out.
///
/// # Errors
/// [`Error::Argument`] for a tooth count outside [`MIN_COMB_TEETH`]..=[`MAX_COMB_TEETH`], or a
/// curve or interval the kernel refuses; the kernel's status otherwise.
pub fn curve_comb(curve: &Curve, interval: [f64; 2], teeth: usize) -> Result<Vec<CombTooth>> {
    if !(MIN_COMB_TEETH..=MAX_COMB_TEETH).contains(&teeth)
        || !interval.iter().all(|t| t.is_finite())
    {
        return Err(Error::Argument);
    }
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("curve_comb", |k| {
        let made = match from_parameters(k, &record, interval) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        Ok(Ok(continuity::curve_comb(
            k,
            &made.curve,
            made.interval,
            teeth,
            false,
        )?
        .into_iter()
        .map(tooth)
        .collect()))
    })?
}

/// The kernel's curve of `curve` (a spline, a rational spline or a polyline, over its whole
/// parameter range) for a blend: its natural interval the record's, so that its ends are the
/// record's ends.
fn blend_input(k: &Kernel, curve: &Curve) -> solidcore::Result<Result<EdgeCurve>> {
    let kinds = matches!(
        curve,
        Curve::Spline { .. } | Curve::RationalSpline { .. } | Curve::Polyline { .. }
    );
    if !kinds || check_curve(curve, &mut Budget::input()).is_err() {
        return Ok(Err(Error::Argument));
    }
    let Natural::Range(lo, hi) = curve.natural() else {
        return Ok(Err(Error::Argument));
    };
    let Ok(record) = solidcore_convert::curve(curve) else {
        return Ok(Err(Error::Argument));
    };
    let made = match from_parameters(k, &record, [lo, hi]) {
        Ok(made) => made,
        Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
        Err(e) => return Err(e),
    };
    let natural = made.curve.natural_interval();
    if natural.min() != made.interval.min() || natural.max() != made.interval.max() {
        return Ok(Err(Error::Unsupported(
            "a curve whose kernel form runs past its record's interval",
        )));
    }
    Ok(Ok(made))
}

/// The blend from end `a_end` of `a` to end `b_end` of `b`
/// ([`solidcore::curve::blend::blend_curve`]): one Bézier curve of the least degree that meets
/// each end at its contact (G0, G1 or G2; degree 1 from G0 to G0 up to 5 from G2 to G2), its first
/// inner control point off each end along the curve's tangent by the end's shape factor times the
/// chord between the ends. The kernel measures each end's continuity on the curve it built and
/// refuses one short of its contact. `a` and `b` are splines, rational splines or polylines, each
/// over its whole parameter range; the blend is a spline on `[0, 1]` from `a`'s end to `b`'s.
///
/// # Errors
/// - [`Error::Argument`]: another kind of curve, one the record refuses, a shape factor not
///   finite and positive at G1 or G2, ends that coincide, or a zero-length tangent at an end met
///   at G1 or G2;
/// - [`Error::Unsupported`]: a curve whose kernel form runs past the record's interval;
/// - [`Error::Invariant`]: a blend the kernel measures short of a contact;
/// - [`Error::Record`]: a blend the record cannot hold;
/// - the kernel's status otherwise.
#[allow(clippy::too_many_arguments)]
pub fn blend_curve(
    a: &Curve,
    a_end: End,
    a_contact: Contact,
    a_shape: f64,
    b: &Curve,
    b_end: End,
    b_contact: Contact,
    b_shape: f64,
) -> Result<Curve> {
    run("curve::blend_curve", |k| {
        let ka = match blend_input(k, a)? {
            Ok(made) => made,
            Err(e) => return Ok(Err(e)),
        };
        let kb = match blend_input(k, b)? {
            Ok(made) => made,
            Err(e) => return Ok(Err(e)),
        };
        let from = BlendEnd {
            curve: &ka.curve,
            end: a_end,
            contact: a_contact,
            shape: a_shape,
        };
        let to = BlendEnd {
            curve: &kb.curve,
            end: b_end,
            contact: b_contact,
            shape: b_shape,
        };
        let made = match kblend::blend_curve(k, &from, &to) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let interval = made.curve.natural_interval();
        let record = solidcore::curve::from_parameters::record_of(k, &made.curve, &interval)?;
        Ok(match solidcore_convert::record_curve(record.curve) {
            Ok(curve) => Ok(curve),
            Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
        })
    })?
}

/// The full circle about `centre` of `radius` in the plane square to `normal`, starting at
/// `centre + radius * x_dir` (made unit) and running anticlockwise about `normal`: the kernel's
/// circle of that arc definition ([`Ellipse::arc`] of an [`ArcDefinition`] from 0 to a full
/// turn), proved on its plane and sphere ([`solidcore::curve::from_parameters::record_of`]), as
/// its exact rational quadratic on `[0, 1]`, closed (its last control point its first). `normal`
/// and `x_dir` need not be unit vectors; `x_dir` is square to `normal`, as the kernel's
/// definition takes it (it is not projected into the plane).
///
/// # Errors
/// [`Error::Argument`] for a number not finite or past the coordinate bound, a radius not above
/// the kernel's smallest arc ([`solidcore::curve::arc::MIN_ARC`]), a `normal` or `x_dir` of no
/// length, or an `x_dir` not square to `normal` (to the kernel's
/// [`solidcore::curve::arc::SQUARE_TOL`]); [`Error::Record`] for a circle the record cannot
/// hold; the kernel's status otherwise.
pub fn circle(centre: [f64; 3], normal: [f64; 3], x_dir: [f64; 3], radius: f64) -> Result<Curve> {
    if !coord_ok(&centre) || !coord_ok(&normal) || !coord_ok(&x_dir) || !coord_ok(&[radius]) {
        return Err(Error::Argument);
    }
    let definition = ArcDefinition {
        centre: point(centre),
        axis: point(normal),
        reference: point(x_dir),
        radius,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    let made = run("curve::circle", |k| match Ellipse::arc(k, &definition) {
        Ok(circle) => exact_record(k, &KCurve::from(circle)),
        Err(SolidError::InvalidInput { .. }) => Ok(Err(Error::Argument)),
        Err(e) => Err(e),
    })??;
    on_unit(&made)
}

/// The most turns [`helix`] takes: the kernel's helix constructor's bound.
pub const HELIX_MAX_TURNS: f64 = 124.0;

/// The helix of `turns` turns rising `height` about `+z` from `(radius_start, 0, 0)`, its radius
/// going linearly to `radius_end` (a conical helix where they differ), anticlockwise about `+z`
/// when `right_handed` ([`solidcore::primitive::api_curves::create_helix`]: a cubic B-spline
/// within a millionth of the helix's size of the exact helix, at least 1e-6), then carried by the
/// row-vector map `matrix` ([`transform`]). Where it starts and ends, and the map, are the
/// caller's (`cad_geom::helix::place_helix` places one on a round face).
///
/// # Errors
/// [`Error::Argument`] for a number not finite or past the coordinate bound, a height or radius
/// not above the kernel's least (1e-7), turns not above 1e-7 or past [`HELIX_MAX_TURNS`], and
/// a map [`transform`] refuses; [`Error::Record`] for a curve the record cannot hold; the
/// kernel's status otherwise.
pub fn helix(
    matrix: &[[f64; 4]; 4],
    height: f64,
    radius_start: f64,
    radius_end: f64,
    turns: f64,
    right_handed: bool,
) -> Result<Curve> {
    if !coord_ok(&[height, radius_start, radius_end, turns]) || turns > HELIX_MAX_TURNS {
        return Err(Error::Argument);
    }
    let tolerance = cad_geom::helix::helix_tolerance(height, radius_start, radius_end);
    let params = solidcore::primitive::api_curves::HelixParams {
        origin: Point3::new(0.0, 0.0, 0.0),
        height,
        radius_start,
        radius_end,
        num_turns: turns,
        right_handed,
        tolerance,
    };
    let made = run(
        "curve::helix",
        |_| match solidcore::primitive::api_curves::create_helix(&params) {
            Ok(curve) => Ok(match curve.gw_nurb() {
                Some(nurb) => record_of(nurb),
                None => Err(Error::Argument),
            }),
            Err(SolidError::InvalidInput { .. }) => Ok(Err(Error::Argument)),
            Err(e) => Err(e),
        },
    )??;
    transform(&made, matrix)
}

/// The arc about `centre`, right-handed about `normal`, from `start` to the direction of `end`
/// (the kernel's [`ArcDefinition::from_points`]: its radius `start`'s distance from the axis, its
/// sweep the anticlockwise angle to `end`'s direction in `(0, 2 pi]`, a full turn where `end` is in
/// `start`'s direction; `start` and `end` taken into the plane through `centre` square to
/// `normal`), as [`circle`] gives it: the exact rational quadratic on `[0, 1]`, from the start.
///
/// # Errors
/// [`Error::Argument`] for a number not finite or past the coordinate bound, a `normal` of no
/// length, or a start or end on the axis; [`Error::Record`] for an arc the record cannot hold;
/// the kernel's status otherwise.
pub fn arc_about(
    centre: [f64; 3],
    normal: [f64; 3],
    start: [f64; 3],
    end: [f64; 3],
) -> Result<Curve> {
    if ![centre, normal, start, end].iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    let made = run("curve::arc_about", |k| {
        let definition = match ArcDefinition::from_points(
            point(centre),
            point(normal),
            point(start),
            point(end),
        ) {
            Ok(d) => d,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        match Ellipse::arc(k, &definition) {
            Ok(arc) => exact_record(k, &KCurve::from(arc)),
            Err(SolidError::InvalidInput { .. }) => Ok(Err(Error::Argument)),
            Err(e) => Err(e),
        }
    })??;
    on_unit(&made)
}

/// The full circle through `points`, starting at `points[0]` and running from it through
/// `points[1]` to `points[2]` ([`Ellipse::circle_from_3_points`], closed), as [`circle`] gives
/// it: the exact rational quadratic on `[0, 1]`, closed.
///
/// # Errors
/// [`Error::Argument`] for a coordinate not finite or past the coordinate bound, two points
/// that coincide, or three on one line (the kernel's solve for the centre singular or nearly
/// so: any geometry failure of [`Ellipse::circle_from_3_points`], whose failures are all of its
/// input);
/// [`Error::Record`] for a circle the record cannot hold; the kernel's status otherwise.
pub fn circle_through(points: [[f64; 3]; 3]) -> Result<Curve> {
    through(points, true)
}

/// The arc from `points[0]` through `points[1]` to `points[2]`
/// ([`Ellipse::circle_from_3_points`], open), as [`circle`] gives it: the exact rational
/// quadratic on `[0, 1]`, from `points[0]` at 0 to `points[2]` at 1.
///
/// # Errors
/// As [`circle_through`].
pub fn arc_through(points: [[f64; 3]; 3]) -> Result<Curve> {
    through(points, false)
}

/// The joint and two analytic planar segments (circular arcs or straight lines) joining the
/// endpoints with the given forward tangents. The tangents need not have unit length. The
/// `ratio` in `(0, 1)` is the start's fraction of the sum of the auxiliary tangent distances.
///
/// # Errors
/// An invalid endpoint, tangent or ratio, or a tangent configuration that the kernel's
/// positive-distance biarc construction cannot represent at model precision.
pub fn biarc(
    start: Vec2,
    start_tangent: Vec2,
    end: Vec2,
    end_tangent: Vec2,
    ratio: f64,
) -> Result<(Vec2, [Seg2; 2])> {
    // Like the other stateless planar queries, this construction needs no process kernel.
    profile::biarc(
        vec2(start),
        vec2(start_tangent),
        vec2(end),
        vec2(end_tangent),
        ratio,
    )
    .map(|(joint, pieces)| (record_vec2(joint), pieces.map(|piece| record_seg2(&piece))))
    .map_err(crate::error::status)
}

/// An equal-distance biarc for a free-form approximation span with supplied unit tangents.
/// Keeps the kernel arc fitter's input-coordinate rounding and one-or-two-piece cardinality.
/// A negligible bend or a radius above `1e7` may become a line; [`biarc`] retains exact contacts.
///
/// # Errors
/// Non-finite contacts, nonunit tangents, or a span the approximation cannot represent.
pub fn fit_biarc(
    start: Vec2,
    start_tangent: Vec2,
    end: Vec2,
    end_tangent: Vec2,
) -> Result<Vec<Seg2>> {
    profile::fit_biarc(
        vec2(start),
        vec2(start_tangent),
        vec2(end),
        vec2(end_tangent),
    )
    .map(|pieces| pieces.iter().map(record_seg2).collect())
    .map_err(crate::error::status)
}

/// The joint and two analytic segments in start-to-end order, with a straight piece at
/// the start when `straight_start` is true, or at the end otherwise. Both endpoint tangents
/// give forward directions. The fit uses `ratio` in `(0, 1)` to split the span into two
/// straight pieces when both tangents point along the chord.
///
/// # Errors
/// An invalid endpoint, tangent or ratio, or a directed contact configuration that cannot
/// be joined at model precision with the selected straight piece.
pub fn biarc_with_straight_piece(
    start: Vec2,
    start_tangent: Vec2,
    end: Vec2,
    end_tangent: Vec2,
    ratio: f64,
    straight_start: bool,
) -> Result<(Vec2, [Seg2; 2])> {
    profile::biarc_with_straight_piece(
        vec2(start),
        vec2(start_tangent),
        vec2(end),
        vec2(end_tangent),
        ratio,
        straight_start,
    )
    .map(|(joint, pieces)| (record_vec2(joint), pieces.map(|piece| record_seg2(&piece))))
    .map_err(crate::error::status)
}

/// [`circle_through`] (`closed`) and [`arc_through`].
fn through(points: [[f64; 3]; 3], closed: bool) -> Result<Curve> {
    let [a, b, c] = points;
    if !points.iter().all(|p| coord_ok(p)) || a == b || b == c || c == a {
        return Err(Error::Argument);
    }
    let made = run(
        "curve::circle_through",
        |k| match Ellipse::circle_from_3_points(k, point(a), point(b), point(c), 3, closed) {
            Ok(circle) => exact_record(k, &KCurve::from(circle)),
            // every geometry failure of the routine is its input's: points on one line (a
            // centre solve that is singular or nearly so) or on one another
            Err(e) if e.geom_failure().is_some() => Ok(Err(Error::Argument)),
            Err(e) => Err(e),
        },
    )??;
    on_unit(&made)
}

/// The kernel's point (or vector) of `p`.
fn point([x, y, z]: [f64; 3]) -> Point3 {
    Point3::new(x, y, z)
}

/// The record of the kernel's circle or arc `conic`: its NURBS form, proved on the conic's
/// plane and sphere ([`solidcore::curve::from_parameters::record_of`]), over its whole
/// interval.
fn exact_record(k: &Kernel, conic: &KCurve) -> solidcore::Result<Result<Curve>> {
    let made = solidcore::curve::from_parameters::record_of(k, conic, &conic.natural_interval())?;
    // a conic's record is its label beside its NURBS form; a B-spline's is the spline itself
    let nurbs = made.nurbs.unwrap_or(made.curve);
    Ok(match solidcore_convert::record_curve(nurbs) {
        Ok(curve) => Ok(curve),
        Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
    })
}

/// `curve` (a clamped spline or rational spline) with its knots mapped onto `[0, 1]`
/// ([`solidcore::nurbs::crv_basic::Curve::reparam_to_interval`]): the same shape.
fn on_unit(curve: &Curve) -> Result<Curve> {
    let mut nurb = net_of(curve)?;
    run("curve::on_unit", |_| {
        nurb.reparam_to_interval(Interval { ul: 0.0, ur: 1.0 })?;
        Ok(record_of(&nurb))
    })?
}

/// Which end of a curve [`extend_curve`] grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveEndAt {
    /// Back from its start.
    Start,
    /// On from its end.
    End,
    /// Both: the start first, then the end, each by the length.
    Both,
}

/// How [`extend_curve`] continues a curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CurveExtension {
    /// The end span's own polynomial (or rational) continued, with no knot left at the old
    /// end: the curve's derivatives of every order carry on across it (the kernel's
    /// [`Continuity::Cmax`]).
    Natural,
    /// A straight piece along the end tangent, joined to the curve as one spline of its
    /// degree (G1; the kernel's [`Continuity::G1`]).
    Linear,
    /// The same knots and control points, the control polygon stretched along itself from the
    /// other end so each point keeps its share of it (the kernel's
    /// [`solidcore::nurbs::crv_basic::Curve::extend_keeping_proportion`]): the curve grows by the
    /// length, its growth certified within `1e-7` of the growth asked, relatively, its shape slides along the polygon;
    /// refused ([`Error::NotExact`]) where that is not certified.
    Proportion,
}

/// `curve` made longer by `length` (mm, of arc length) at `at`, continued as `how` says
/// ([`solidcore::nurbs::crv_basic::Curve::extend_by_dist`]): the curve over its old domain is
/// the curve as it was, the extension runs on past it (below its start, above its end). A
/// linear extension is `length` long to the rounding; a natural one to the kernel's stop
/// (its secant steps end within 3 % of `length`, or after five). A clamped spline or rational
/// spline, open.
///
/// # Errors
/// [`Error::Argument`] for a `length` not finite and above 0, a curve that is not a valid
/// clamped spline or rational spline, a closed one (a periodic curve, or one whose ends meet
/// to the kernel's model tolerance), or an extension the record cannot hold; the kernel's
/// status otherwise (a natural extension of a rational curve whose weights leave the
/// kernel's range); [`Error::NotExact`] for a proportional extension whose length is not
/// certified.
pub fn extend_curve(
    curve: &Curve,
    at: CurveEndAt,
    length: f64,
    how: CurveExtension,
) -> Result<Curve> {
    if !(length.is_finite() && length > 0.0) {
        return Err(Error::Argument);
    }
    let nurb = nurb_of(curve)?;
    if nurb.is_closed() {
        return Err(Error::Argument);
    }
    let ends: &[CurveEnd] = match at {
        CurveEndAt::Start => &[CurveEnd::Start],
        CurveEndAt::End => &[CurveEnd::End],
        CurveEndAt::Both => &[CurveEnd::Start, CurveEnd::End],
    };
    let continuity = match how {
        CurveExtension::Natural => Continuity::Cmax,
        CurveExtension::Linear => Continuity::G1,
        CurveExtension::Proportion => {
            return run("curve::extend_curve", |_| {
                let mut extended = nurb;
                for &end in ends {
                    extended = match extended.extend_keeping_proportion(length, end) {
                        Ok((curve, _)) => curve,
                        Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
                        Err(SolidError::ExtendRefused { .. }) => return Ok(Err(Error::NotExact)),
                        Err(e) => return Err(e),
                    };
                }
                Ok(record_of(&extended))
            })?;
        }
    };
    run("curve::extend_curve", |_| {
        let mut extended = nurb;
        for &end in ends {
            extended = extended.extend_by_dist(length, ToleranceKind::Absolute, end, continuity)?;
        }
        Ok(record_of(&extended))
    })?
}

/// `a` and `b` joined end to end into one spline (the kernel's `JoinWith`): the end of `a` that
/// meets an end of `b` within `tolerance` (mm) is joined to it, and the joined curve runs from
/// `a`'s other end to `b`'s other end. Both are brought to the higher degree and `b` follows on
/// in parameter, so the joined curve is both curves exactly, with a knot of full multiplicity at
/// the joint: it is as smooth there as the two curves meet (G1 where their tangents line up, as
/// a half section and its mirror do). Two lines that continue each other become one line. The
/// kernel tries `a`'s end first, then its start, each against `b`'s start, then its end.
/// A clamped spline or rational spline each.
///
/// # Errors
/// [`Error::Argument`] for a `tolerance` not finite and above 0, a curve that is not a valid
/// clamped spline or rational spline, or a joined curve the record cannot hold (a spline joined
/// to a rational spline, past the record's size); [`Error::Unsupported`] when no end of `a`
/// meets an end of `b` within `tolerance` (or the kernel could not join the two there); the
/// kernel's unported and cancelled statuses.
pub fn join_curves(a: &Curve, b: &Curve, tolerance: f64) -> Result<Curve> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(Error::Argument);
    }
    let (na, nb) = (nurb_of(a)?, nurb_of(b)?);
    run("curve::join_curves", |k| {
        for (a_end, b_end) in [(true, false), (true, true), (false, false), (false, true)] {
            let mut first = BSplineCurve::from_nurb(na.clone(), 3, false);
            let mut second = BSplineCurve::from_nurb(nb.clone(), 3, false);
            match first.join_with(k, a_end, &mut second, b_end, Some(tolerance)) {
                Ok(()) => {
                    let Some(joined) = first.gw_nurb() else {
                        return Ok(Err(Error::Unsupported(
                            "the joined curve has no NURBS form",
                        )));
                    };
                    return Ok(record_of(joined));
                }
                Err(e) if e.is_unported() || e.is_cancelled() => return Err(e),
                Err(_) => {}
            }
        }
        Ok(Err(Error::Unsupported(
            "no end of one curve meets an end of the other within the tolerance",
        )))
    })?
}

/// How far one curve strays from another curve or from a sheet ([`curve_deviation`],
/// [`curve_surface_deviation`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Deviation {
    /// The largest distance found at the stations.
    pub max: f64,
    /// Where on the first curve it is.
    pub at: [f64; 3],
    /// Its foot on the other curve or the sheet.
    pub to: [f64; 3],
    /// Each station's point and its foot, in order along the first curve: a comb.
    pub comb: Vec<([f64; 3], [f64; 3])>,
    /// The kernel's certified bound of the largest distance, where it applies (two
    /// non-rational splines on one domain); `None` elsewhere.
    pub bound: Option<f64>,
}

fn deviation_of(d: solidcore::query::deviation::Deviation) -> Deviation {
    let a = |p: Point3| [p.x, p.y, p.z];
    Deviation {
        max: d.max,
        at: a(d.at),
        to: a(d.to),
        comb: d.comb.into_iter().map(|(p, q)| (a(p), a(q))).collect(),
        bound: d.bound,
    }
}

/// How far curve `a` strays from curve `b`: `samples` stations at even steps of `a`'s range,
/// each dropped on `b` (the kernel's [`solidcore::query::deviation::curve_deviation`]), the
/// largest distance found with where it is, the station pairs, and the certified bound where it
/// applies. The curves are splines, rational splines or polylines, each over its whole range.
///
/// # Errors
/// [`Error::Argument`] for another kind of curve, one the record refuses, or a station count
/// outside 2..=10000; the kernel's status otherwise (no station dropping onto `b`).
pub fn curve_deviation(a: &Curve, b: &Curve, samples: usize) -> Result<Deviation> {
    run("curve::curve_deviation", |k| {
        let ka = match blend_input(k, a)? {
            Ok(made) => made,
            Err(e) => return Ok(Err(e)),
        };
        let kb = match blend_input(k, b)? {
            Ok(made) => made,
            Err(e) => return Ok(Err(e)),
        };
        Ok(
            match solidcore::query::deviation::curve_deviation(k, &ka.curve, &kb.curve, samples) {
                Ok(d) => Ok(deviation_of(d)),
                Err(SolidError::InvalidInput { .. }) => Err(Error::Argument),
                Err(e) => return Err(e),
            },
        )
    })?
}

/// How far curve `c` strays from the one-face `sheet`: as [`curve_deviation`], each station
/// dropped on the face's surface over its parameter box (the kernel's
/// [`solidcore::query::deviation::curve_surface_deviation`]); no certified bound.
///
/// # Errors
/// As [`curve_deviation`]; [`Error::Argument`] for a sheet that is not one face; those of
/// [`crate::Body::from_record`].
pub fn curve_surface_deviation(
    c: &Curve,
    sheet: &solidcore_record::brep::Brep,
    samples: usize,
) -> Result<Deviation> {
    let (body, _) = crate::Body::from_record(sheet, true)?;
    crate::session::read_body("curve::curve_surface_deviation", &body, |k, b| {
        let [f] = b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let face = b.face(*f)?;
        let Some(surface) = face.surface.as_ref() else {
            return Ok(Err(Error::Argument));
        };
        let kc = match blend_input(k, c)? {
            Ok(made) => made,
            Err(e) => return Ok(Err(e)),
        };
        Ok(
            match solidcore::query::deviation::curve_surface_deviation(
                k,
                &kc.curve,
                surface,
                &face.uv_domain,
                samples,
            ) {
                Ok(d) => Ok(deviation_of(d)),
                Err(SolidError::InvalidInput { .. }) => Err(Error::Argument),
                Err(e) => return Err(e),
            },
        )
    })?
}

/// The record parameter range [`closest_point`] drops over: a line's segment from its start
/// (0) to its end (1), a circle's or ellipse's one turn from its frame's x axis, any other
/// curve's own range; `None` for an unbounded range.
fn own_range(curve: &Curve) -> Option<[f64; 2]> {
    match (curve, curve.natural()) {
        (Curve::Line { .. }, _) => Some([0.0, 1.0]),
        (_, Natural::Periodic) => Some([0.0, std::f64::consts::TAU]),
        (_, Natural::Range(lo, hi)) => (lo.is_finite() && hi.is_finite()).then_some([lo, hi]),
    }
}

/// The point of `curve` nearest `p` over the record's own range (a line between its two
/// points, a circle or ellipse its whole turn, a polyline or spline its whole range): the
/// curve as the kernel's ([`from_parameters`]), the kernel's global minimising drop of `p` onto
/// it ([`KCurve::drop_point`], no guess; a solution within `tolerance` of an end snapped to
/// that end), the curve's point at the parameter it finds ([`KCurve::evaluate_point`]) and that
/// parameter as the record's
/// ([`solidcore::curve::from_parameters::record_parameter`]: radians on a circle or ellipse).
/// `None` where the drop finds no point.
///
/// # Errors
/// [`Error::Argument`] for a point not finite or past the coordinate bound, a tolerance not
/// finite and positive, or a curve the record or the kernel's constructors refuse; the kernel's
/// status otherwise (a traced intersection curve, which has no constructor yet).
pub fn closest_point(curve: &Curve, p: [f64; 3], tolerance: f64) -> Result<Option<CurvePoint>> {
    if check_curve(curve, &mut Budget::input()).is_err() {
        return Err(Error::Argument);
    }
    let range = own_range(curve).ok_or(Error::Argument)?;
    closest_point_over(curve, range, p, tolerance)
}

/// [`closest_point`] over a part of the curve, `range` of the record's parameter (an edge's
/// interval on its curve): the point of that part nearest `p`, an end of it where the nearest
/// point of the whole curve lies outside it.
///
/// # Errors
/// As [`closest_point`]; [`Error::Argument`] also for a range that is not an edge interval of
/// the record ([`check_interval`]).
pub fn closest_point_over(
    curve: &Curve,
    range: [f64; 2],
    p: [f64; 3],
    tolerance: f64,
) -> Result<Option<CurvePoint>> {
    if !coord_ok(&p) || !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(Error::Argument);
    }
    if check_curve(curve, &mut Budget::input()).is_err()
        || check_interval(&range, curve.natural()).is_err()
    {
        return Err(Error::Argument);
    }
    // A non-circular ellipse: cad-geom's certified method (Eberly's root where the range holds
    // its foot, else a certified branch-and-bound over the range), global where the kernel's
    // drop solves locally on each piece of its curve cache.
    let non_circular = matches!(curve, Curve::Ellipse { radii, .. } if radii[0] != radii[1]);
    if let Some(e) = geom_ellipse(curve).filter(|_| non_circular) {
        use cad_geom::ellipse_distance::{closest_over, Cancelled, Target};
        return match closest_over(
            &e,
            range,
            &Target::Point(p.into()),
            &crate::cancel::is_cancelled,
        ) {
            Ok(Some(c)) => Ok(Some(CurvePoint {
                parameter: c.parameter,
                point: c.on_ellipse.into(),
                distance: c.distance,
            })),
            Ok(None) => Ok(None),
            Err(Cancelled) => Err(Error::Cancelled),
        };
    }
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("curve::closest_point", |k| {
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let dropped = match made.curve.drop_point(
            k,
            &made.interval,
            point(p),
            None,
            tolerance,
            None,
            SolverOperation::Minimize,
        ) {
            Ok(dropped) => dropped,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        if !dropped.success {
            return Ok(Ok(None));
        }
        let at = made.curve.evaluate_point(k, dropped.parameter)?;
        Ok(Ok(Some(CurvePoint {
            parameter: record_parameter(&record, range, dropped.parameter, at),
            point: [at.x, at.y, at.z],
            distance: dropped.distance,
        })))
    })?
}

/// The middle of `part` over `part_range` (an edge's curve and interval) where that edge runs along
/// the edge `on` over `on_range`, `None` where it does not: the kernel's
/// [`solidcore::query::deviation::runs_along`]. The edge's ends, middle and quarter points are
/// within `tolerance` of the other, and within a quarter of the edge's own size, so that an edge
/// shorter than `tolerance` that only ends on the other is not taken to run along it.
///
/// # Errors
/// [`Error::Argument`] for a tolerance not finite and positive, a curve the record or the kernel's
/// constructors refuse, or a range that is not an edge interval of the record; the kernel's status
/// otherwise.
pub fn runs_along(
    part: &Curve,
    part_range: [f64; 2],
    on: &Curve,
    on_range: [f64; 2],
    tolerance: f64,
) -> Result<Option<[f64; 3]>> {
    let mut records = Vec::new();
    for (curve, range) in [(part, part_range), (on, on_range)] {
        if check_curve(curve, &mut Budget::input()).is_err()
            || check_interval(&range, curve.natural()).is_err()
        {
            return Err(Error::Argument);
        }
        let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
        records.push((record, range));
    }
    run("curve::runs_along", |k| {
        let mut edges = Vec::new();
        for (record, range) in &records {
            match from_parameters(k, record, *range) {
                Ok(edge) => edges.push(edge),
                Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
                Err(e) => return Err(e),
            }
        }
        let [part, on] = edges.as_slice() else {
            return Ok(Err(Error::Argument));
        };
        let along = solidcore::query::deviation::runs_along(
            k,
            (&part.curve, &part.interval),
            (&on.curve, &on.interval),
            tolerance,
        );
        match along {
            Ok(middle) => Ok(Ok(middle.map(|p| [p.x, p.y, p.z]))),
            Err(SolidError::InvalidInput { .. }) => Ok(Err(Error::Argument)),
            Err(e) => Err(e),
        }
    })?
}

/// An ellipse or circle record as cad-geom's ellipse, `origin + radii[0] cos t x + radii[1] sin t
/// y`: the same parameter. `None` for another curve or one the record's checks refuse.
fn geom_ellipse(curve: &Curve) -> Option<cad_geom::ellipse_distance::Ellipse> {
    if check_curve(curve, &mut Budget::input()).is_err() {
        return None;
    }
    let (frame, a, b) = match curve {
        Curve::Ellipse { frame, radii } => (frame, radii[0], radii[1]),
        Curve::Circle { frame, radius } => (frame, *radius, *radius),
        _ => return None,
    };
    Some(cad_geom::ellipse_distance::Ellipse::from_frame(
        frame.origin.into(),
        frame.x_axis.into(),
        frame.y_axis.into(),
        a,
        b,
    ))
}

/// The closest points of `ellipse` (an ellipse or circle record) over `range` of its parameter
/// (an edge interval, at most one turn) and `target`, with whether they are proved closest
/// ([`EllipseClosest::certified`], [`EllipseClosest::gap`]): cad-geom's certified method
/// (`cad_geom::ellipse_distance`). Eberly's root for a point and a closed form for a plane where
/// the range holds where they come nearest; else a certified Lipschitz branch-and-bound over the
/// range, the target's nearest point to each point of the ellipse a closed form (a segment, a
/// circle or arc) or Eberly's (another ellipse). The search asks `cancelled`, and the token over
/// this thread's ops calls ([`crate::cancel`]), every
/// [`CANCEL_POLL`](cad_geom::ellipse_distance::CANCEL_POLL) splits.
///
/// # Errors
/// [`Error::Argument`] for a curve that is not a valid ellipse or circle record, a range that is
/// not an edge interval of it, or a target that is not finite or has no direction where it needs
/// one (an arc's `angle` outside `(0, 2π]`, its `start` along its normal); [`Error::Cancelled`]
/// once either says to stop.
pub fn ellipse_closest(
    ellipse: &Curve,
    range: [f64; 2],
    target: &EllipseTarget,
    cancelled: &dyn Fn() -> bool,
) -> Result<EllipseClosest> {
    use cad_geom::ellipse_distance::{closest_over, Cancelled, Target};
    use cad_geom::UnitVec3;
    let e = geom_ellipse(ellipse).ok_or(Error::Argument)?;
    if check_interval(&range, Natural::Periodic).is_err() {
        return Err(Error::Argument);
    }
    let finite = |v: &[f64; 3]| coord_ok(v);
    let unit = |v: [f64; 3]| UnitVec3::from_unit(v.into()).ok_or(Error::Argument);
    let target = match target {
        EllipseTarget::Point { point } if finite(point) => Target::Point((*point).into()),
        EllipseTarget::Segment { start, end } if finite(start) && finite(end) => {
            Target::Segment((*start).into(), (*end).into())
        }
        EllipseTarget::Arc {
            center,
            normal,
            start,
            radius,
            angle,
        } if finite(center) && finite(start) => Target::arc(
            (*center).into(),
            unit(*normal)?,
            (*start).into(),
            *radius,
            *angle,
        )
        .ok_or(Error::Argument)?,
        EllipseTarget::Plane { point, normal } if finite(point) => Target::Plane {
            point: (*point).into(),
            normal: unit(*normal)?,
        },
        EllipseTarget::Ellipse { curve } => {
            Target::Ellipse(geom_ellipse(curve).ok_or(Error::Argument)?)
        }
        _ => return Err(Error::Argument),
    };
    let stop = || cancelled() || crate::cancel::is_cancelled();
    match closest_over(&e, range, &target, &stop) {
        Ok(Some(c)) => Ok(EllipseClosest {
            parameter: c.parameter,
            on_ellipse: c.on_ellipse.into(),
            on_target: c.on_target.into(),
            distance: c.distance,
            certified: c.certified,
            gap: c.gap,
        }),
        Ok(None) => Err(Error::Argument),
        Err(Cancelled) => Err(Error::Cancelled),
    }
}

/// Point and unit tangent sampled along a free curve at a given arc length
/// ([`point_at_arc_length`], [`samples_at_fractions`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveSample {
    /// Parameter on the record's curve (radians on a circle or ellipse).
    pub parameter: f64,
    /// Point on the curve.
    pub point: [f64; 3],
    /// Unit tangent along the curve when the derivative is non-zero and finite.
    pub tangent: Option<[f64; 3]>,
    /// `true` when the requested distance reached past the interval's end.
    pub past_end: bool,
}

fn checked_interval(curve: &Curve, interval: Option<[f64; 2]>) -> Result<[f64; 2]> {
    if check_curve(curve, &mut Budget::input()).is_err() {
        return Err(Error::Argument);
    }
    let range = match interval {
        Some([lo, hi]) if lo.is_finite() && hi.is_finite() && lo <= hi => [lo, hi],
        Some(_) => return Err(Error::Argument),
        None => own_range(curve).ok_or(Error::Argument)?,
    };
    Ok(range)
}

/// Exact arc length of `curve` over `interval` (or its natural range when `None`), via
/// [`solidcore::query::api_queries::curve_arc_length`].
///
/// # Errors
/// [`Error::Argument`] for an invalid curve or interval; the kernel's status otherwise.
pub fn arc_length(curve: &Curve, interval: Option<[f64; 2]>) -> Result<f64> {
    let range = checked_interval(curve, interval)?;
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("curve::arc_length", |k| {
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        Ok(
            solidcore::query::api_queries::curve_arc_length(k, &made.curve, &made.interval)
                .map_err(crate::error::status),
        )
    })?
}

/// Exact length of the whole ellipse about `center` that lies in the plane of unit `normal`, its
/// major axis running to `major_end` and its minor radius `minor_radius`: the frame is
/// [`cad_geom::frame::ellipse_axes`]'s and the radii its major radius and `minor_radius`,
/// measured as [`arc_length`] measures an ellipse record over a full turn.
///
/// # Errors
/// [`Error::Argument`] for a `major_end` on `center` (no major direction), a `normal` with no
/// length, or an ellipse [`arc_length`] refuses.
pub fn ellipse_length_in_plane(
    center: [f64; 3],
    major_end: [f64; 3],
    normal: [f64; 3],
    minor_radius: f64,
) -> Result<f64> {
    let (x_axis, y_axis, major) =
        cad_geom::frame::ellipse_axes(center, major_end, normal).ok_or(Error::Argument)?;
    let ellipse = Curve::Ellipse {
        frame: solidcore_record::brep::Frame {
            origin: center,
            x_axis,
            y_axis,
        },
        radii: [major, minor_radius],
    };
    arc_length(&ellipse, Some([0.0, std::f64::consts::TAU]))
}

/// Sample `curve` over `interval` (or its natural range when `None`) at `distance` arc length from
/// its start (or from its end when `from_end` is `true`), via
/// [`solidcore::query::api_queries::curve_point_at_arc_length`].
///
/// # Errors
/// [`Error::Argument`] for invalid inputs or negative `distance`; the kernel's status otherwise.
pub fn point_at_arc_length(
    curve: &Curve,
    interval: Option<[f64; 2]>,
    from_end: bool,
    distance: f64,
) -> Result<CurveSample> {
    if !distance.is_finite() || distance < 0.0 {
        return Err(Error::Argument);
    }
    let range = checked_interval(curve, interval)?;
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("curve::point_at_arc_length", |k| {
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let s = match solidcore::query::api_queries::curve_point_at_arc_length(
            k,
            &made.curve,
            &made.interval,
            from_end,
            distance,
        ) {
            Ok(s) => s,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        Ok(Ok(CurveSample {
            parameter: record_parameter(&record, range, s.parameter, s.point),
            point: [s.point.x, s.point.y, s.point.z],
            tangent: s.tangent.map(|t| [t.x, t.y, t.z]),
            past_end: s.past_end,
        }))
    })?
}

/// `curve`'s arc length over `interval` (or its natural range when `None`) and the point
/// halfway along it, via [`solidcore::query::api_queries::curve_length_and_midpoint`]: what
/// [`arc_length`], then [`point_at_arc_length`] at half that length give. `None` where either
/// refuses, the length is not finite and positive, or the point is not finite.
pub fn length_and_midpoint(curve: &Curve, interval: Option<[f64; 2]>) -> Option<(f64, [f64; 3])> {
    let range = checked_interval(curve, interval).ok()?;
    let record = solidcore_convert::curve(curve).ok()?;
    let found =
        run("curve::length_and_midpoint", |k| {
            let made = match from_parameters(k, &record, range) {
                Ok(made) => made,
                Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
                Err(e) => return Err(e),
            };
            Ok(solidcore::query::api_queries::curve_length_and_midpoint(
                k,
                &made.curve,
                &made.interval,
            )
            .map_err(crate::error::status))
        });
    let (length, mid) = found.ok()?.ok()??;
    Some((length, [mid.x, mid.y, mid.z]))
}

/// Measure `curve`'s total arc length over `interval` (or its natural range when `None`) and
/// sample it at each fraction in `fractions` (clamped to `[0, 1]`), building the kernel curve once.
///
/// # Errors
/// [`Error::Argument`] for invalid inputs or non-finite fractions; the kernel's status otherwise.
pub fn samples_at_fractions(
    curve: &Curve,
    interval: Option<[f64; 2]>,
    fractions: &[f64],
) -> Result<(f64, Vec<CurveSample>)> {
    if fractions.iter().any(|f| !f.is_finite()) {
        return Err(Error::Argument);
    }
    let range = checked_interval(curve, interval)?;
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("curve::samples_at_fractions", |k| {
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let (total, samples) = match solidcore::query::api_queries::curve_samples_at_fractions(
            k,
            &made.curve,
            &made.interval,
            fractions,
        ) {
            Ok(res) => res,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let out = samples
            .into_iter()
            .map(|s| CurveSample {
                parameter: record_parameter(&record, range, s.parameter, s.point),
                point: [s.point.x, s.point.y, s.point.z],
                tangent: s.tangent.map(|t| [t.x, t.y, t.z]),
                past_end: s.past_end,
            })
            .collect();
        Ok(Ok((total, out)))
    })?
}

/// Where curves `a` and `b` cross within `tolerance`, each over the record's own range (as
/// [`closest_point`] takes it), in order along `a`: in space with `along` `None`, or as seen
/// along the direction `along` (curves drawn in different planes, crossing in a view). The
/// curves as the kernel's ([`from_parameters`]), their crossings the kernel's
/// ([`solidcore::intersect::api_intersectors::curve_crossings`]), each curve's point at its
/// parameter the kernel's evaluation, and the parameters the record's
/// ([`solidcore::curve::from_parameters::record_parameter`]: radians on a circle or
/// ellipse). Curves that do not cross give an empty list; an overlap is given by its start.
///
/// # Errors
/// [`Error::Argument`] for a direction not finite, past the coordinate bound or of no length,
/// a tolerance not finite and positive, or a curve the record or the kernel's constructors
/// refuse (or whose range is unbounded); the kernel's status otherwise.
pub fn crossings(
    a: &Curve,
    b: &Curve,
    along: Option<[f64; 3]>,
    tolerance: f64,
) -> Result<Vec<Crossing>> {
    if along.is_some_and(|d| !coord_ok(&d)) || !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(Error::Argument);
    }
    let input = |c: &Curve| -> Result<_> {
        if check_curve(c, &mut Budget::input()).is_err() {
            return Err(Error::Argument);
        }
        let range = own_range(c).ok_or(Error::Argument)?;
        let record = solidcore_convert::curve(c).map_err(|_| Error::Argument)?;
        Ok((record, range))
    };
    let ((ra, range_a), (rb, range_b)) = (input(a)?, input(b)?);
    run("curve::crossings", |k| {
        let made = |record, range| match from_parameters(k, record, range) {
            Ok(made) => Ok(Ok(made)),
            Err(SolidError::InvalidInput { .. }) => Ok(Err(Error::Argument)),
            Err(e) => Err(e),
        };
        let ka = match made(&ra, range_a)? {
            Ok(m) => m,
            Err(e) => return Ok(Err(e)),
        };
        let kb = match made(&rb, range_b)? {
            Ok(m) => m,
            Err(e) => return Ok(Err(e)),
        };
        let found = match api_intersectors::curve_crossings(
            k,
            &ka.curve,
            &ka.interval,
            &kb.curve,
            &kb.interval,
            along.map(point),
            tolerance,
        ) {
            Ok(found) => found,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for (ta, tb) in found {
            let pa = ka.curve.evaluate_point(k, ta)?;
            let pb = kb.curve.evaluate_point(k, tb)?;
            out.push(Crossing {
                a: record_parameter(&ra, range_a, ta, pa),
                b: record_parameter(&rb, range_b, tb, pb),
                on_a: [pa.x, pa.y, pa.z],
                on_b: [pb.x, pb.y, pb.z],
            });
        }
        Ok(Ok(out))
    })?
}

/// The point of `curve` nearest the ray from `origin` along `direction`, over the record's own
/// range (as [`closest_point`] takes it): a pick through the view lands on the curve drawn
/// under the pointer in any view, where the curve point nearest one point of the ray does so
/// only when that point is the nearest. The curve as the kernel's ([`from_parameters`]), the
/// kernel's curve/ray solve ([`solidcore::query::curve::closest_point_to_ray`], the one an
/// edge's pick uses) within `tolerance`, and its parameter as the record's
/// ([`solidcore::curve::from_parameters::record_parameter`]: radians on a circle or ellipse).
/// `None` where the solve finds no point.
///
/// # Errors
/// [`Error::Argument`] for an origin or direction not finite or past the coordinate bound, a
/// direction of no length, a tolerance not finite and positive, or a curve the record or the
/// kernel's constructors refuse; the kernel's status otherwise.
pub fn closest_to_ray(
    curve: &Curve,
    origin: [f64; 3],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<Option<CurveRayPoint>> {
    if !coord_ok(&origin) || !coord_ok(&direction) || !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(Error::Argument);
    }
    if check_curve(curve, &mut Budget::input()).is_err() {
        return Err(Error::Argument);
    }
    let range = own_range(curve).ok_or(Error::Argument)?;
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    run("curve::closest_to_ray", |k| {
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let found = match solidcore::query::curve::closest_point_to_ray(
            k,
            &made.curve,
            &made.interval,
            point(origin),
            point(direction),
            tolerance,
        ) {
            Ok(found) => found,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        Ok(Ok(found.map(|f| CurveRayPoint {
            parameter: record_parameter(&record, range, f.parameter, f.point),
            point: [f.point.x, f.point.y, f.point.z],
            on_ray: [f.on_ray.x, f.on_ray.y, f.on_ray.z],
            distance: f.distance,
        })))
    })?
}

/// Isolated intersections of `curve` over the record's parameter `interval` with `plane`:
/// the crossings of [`plane_section`]. A curve lying in the plane has no isolated
/// intersections and gives an empty list.
///
/// # Errors
/// Those of [`plane_section`].
pub fn plane_crossings(
    curve: &Curve,
    interval: [f64; 2],
    plane: &solidcore_record::Plane,
) -> Result<Vec<Vec2>> {
    Ok(match plane_section(curve, interval, plane)? {
        PlaneSection::InPlane => Vec::new(),
        PlaneSection::Meets { points, .. } => points,
    })
}

/// Where `curve` over the record's parameter `interval` meets `plane`: whether it lies in
/// the plane over the whole interval, or else its isolated intersections and the parts of
/// it lying in the plane. The kernel solves the exact curve against the plane at its model
/// tolerance ([`api_intersectors::curve_plane_section`]); contacts at both interval
/// endpoints count. A part's interval is in the record's parameter
/// ([`solidcore::curve::from_parameters::record_parameter`]).
///
/// # Errors
/// [`Error::Argument`] for invalid curve data, a nonfinite or reversed interval, or a plane
/// that is not finite and orthonormal; the kernel's status otherwise.
pub fn plane_section(
    curve: &Curve,
    interval: [f64; 2],
    plane: &solidcore_record::Plane,
) -> Result<PlaneSection> {
    if !interval.iter().all(|t| t.is_finite())
        || ![plane.origin, plane.x, plane.y]
            .iter()
            .all(|p| coord_ok(&<[f64; 3]>::from(*p)))
        || check_curve(curve, &mut Budget::input()).is_err()
    {
        return Err(Error::Argument);
    }
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    let frame = solidcore_convert::plane(plane);
    run("curve::plane_section", |k| {
        let made = match from_parameters(k, &record, interval) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let found =
            match api_intersectors::curve_plane_section(k, &made.curve, &made.interval, &frame) {
                Ok(found) => found,
                Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
                Err(e) => return Err(e),
            };
        let (points, ranges) = match found {
            api_intersectors::PlaneSection::InPlane => return Ok(Ok(PlaneSection::InPlane)),
            api_intersectors::PlaneSection::Meets { points, in_plane } => (points, in_plane),
        };
        let mut in_plane = Vec::with_capacity(ranges.len());
        for range in ranges {
            let (a, b) = (range.min(), range.max());
            let (pa, pb) = (
                made.curve.evaluate_point(k, a)?,
                made.curve.evaluate_point(k, b)?,
            );
            let vec3 = |p: Point3| solidcore_record::Vec3::new(p.x, p.y, p.z);
            in_plane.push(PlanePart {
                interval: [
                    record_parameter(&record, interval, a, pa),
                    record_parameter(&record, interval, b, pb),
                ],
                ends: [vec3(pa), vec3(pb)],
            });
        }
        Ok(Ok(PlaneSection::Meets {
            points: points.into_iter().map(|p| Vec2::new(p.x, p.y)).collect(),
            in_plane,
        }))
    })?
}

/// Isolated plane intersections of ordered curve pieces, retaining the first hit
/// when pieces meet within the kernel's zone tolerance. This is the same
/// tolerance and inclusive comparison used by the kernel's single-curve
/// [`api_intersectors::curve_plane_crossings`]. Distances are measured by the kernel.
///
/// # Errors
/// The errors of [`plane_crossings`] for any piece.
pub fn piece_plane_crossings(
    pieces: &[(&Curve, [f64; 2])],
    plane: &solidcore_record::Plane,
) -> Result<Vec<Vec2>> {
    let tolerance = run("curve::piece_plane_crossings_tolerance", |k| {
        Ok(solidcore::geom::tol::zone_tol3d(
            k,
            solidcore::geom::tol::USE_DEFAULT,
        ))
    })?;
    let mut points: Vec<Vec2> = Vec::new();
    for (curve, interval) in pieces {
        for hit in plane_crossings(curve, *interval, plane)? {
            let mut duplicate = false;
            for point in &points {
                let distance =
                    crate::measure::point_distance([point.x, point.y, 0.0], [hit.x, hit.y, 0.0])?;
                if distance.value <= tolerance {
                    duplicate = true;
                    break;
                }
            }
            if !duplicate {
                points.push(hit);
            }
        }
    }
    Ok(points)
}

pub use solidcore::curve::stretch::Stretch;

/// `curve` with the control points `picked` stretched by a drag `delta` of point `handle` from
/// point `pivot` (the kernel's [`solidcore::curve::stretch::stretch_points`]): with
/// [`Stretch::Linear`] each moves by `delta` times the control polygon's length from the pivot to
/// it over its length from the pivot to the handle (the pivot stays, the handle moves by `delta`
/// whole); with [`Stretch::None`] each by `delta`. With `plane` (as
/// [`crate::curve_plane::plane_of`] gives it), `delta` is first taken into the plane, so a
/// planar curve stays planar. A closed periodic spline's repeated points are one editable point:
/// picks, pivot and handle use its first occurrence along the stored control polygon, and all
/// copies move together. Picking more than one copy does not change the stretch.
///
/// # Errors
/// [`Error::Argument`] for another kind of curve than a spline or polyline, an index past its
/// points, the handle at the pivot, no polygon length from the pivot to the handle, a number not
/// finite or a moved point past the coordinate bound.
#[allow(clippy::too_many_arguments)]
pub fn stretch_cvs(
    curve: &Curve,
    picked: &[usize],
    pivot: usize,
    handle: usize,
    delta: [f64; 3],
    how: Stretch,
    plane: Option<crate::curve_plane::CurvePlane>,
) -> Result<Curve> {
    let (Curve::Spline { points, .. } | Curve::Polyline { points }) = curve else {
        return Err(Error::Argument);
    };
    let period = match curve {
        Curve::Spline { knots, points } => periodic_twin(knots, points, 0),
        _ => None,
    };
    let canonical = |index: usize| -> Result<usize> {
        if index >= points.len() {
            return Err(Error::Argument);
        }
        match period {
            Some(period) => index.checked_rem(period).ok_or(Error::Argument),
            None => Ok(index),
        }
    };
    let pivot = canonical(pivot)?;
    let handle = canonical(handle)?;
    let mut picked: Vec<usize> = picked
        .iter()
        .map(|&i| canonical(i))
        .collect::<Result<_>>()?;
    picked.sort_unstable();
    picked.dedup();
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let given: Vec<Point3> = points.iter().map(|p| v(*p)).collect();
    let stretched = solidcore::curve::stretch::stretch_points(
        &given,
        &picked,
        pivot,
        handle,
        v(delta),
        how,
        plane.map(|p| v(p.normal)),
    )
    .map_err(|_| Error::Argument)?;
    let mut out = curve.clone();
    let (Curve::Spline { points: moved, .. } | Curve::Polyline { points: moved }) = &mut out else {
        return Err(Error::Argument);
    };
    for (i, point) in moved.iter_mut().enumerate() {
        let i = canonical(i)?;
        if picked.binary_search(&i).is_err() {
            continue;
        }
        let to = stretched
            .get(i)
            .map(|p| [p.x, p.y, p.z])
            .ok_or(Error::Argument)?;
        if !coord_ok(&to) {
            return Err(Error::Argument);
        }
        *point = to;
    }
    Ok(out)
}

#[cfg(test)]
// The tests measure the circles' radii; ops itself computes none.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;

    #[test]
    fn iges_closed_direction_ignores_knot_spacing() {
        let points = vec![
            [1., 0., 0.],
            [0., 1., 0.],
            [-1., 0., 0.],
            [0., -1., 0.],
            [1., 0., 0.],
        ];
        let a = Curve::Spline {
            knots: vec![0., 0., 0.7, 0.8, 0.9, 1., 1.],
            points: points.clone(),
        };
        let b = Curve::Spline {
            knots: vec![0., 0., 0.25, 0.5, 0.75, 1., 1.],
            points: points.clone(),
        };
        assert!(closed_runs_forward(&a, [0., 1.], &b, [0., 1.]).unwrap());
        let mut reversed = points;
        reversed.reverse();
        let c = Curve::Spline {
            knots: vec![0., 0., 0.25, 0.5, 0.75, 1., 1.],
            points: reversed,
        };
        assert!(!closed_runs_forward(&a, [0., 1.], &c, [0., 1.]).unwrap());
    }

    #[test]
    fn iges_edge_samples_use_vertices_inside_longer_curves() {
        let a = Curve::Line {
            start: [-1., 0., 0.],
            end: [11., 0., 0.],
        };
        let ends = [[0., 0., 0.], [10., 0., 0.]];
        let samples = edge_vertex_samples(&a, [0., 1.], ends, 1e-6, &[0., 0.5, 1.]).unwrap();
        // The bounded line is x=10t, hence its midpoint is x=5.
        for (sample, want) in samples.iter().zip([ends[0], [5., 0., 0.], ends[1]]) {
            for (got, expected) in sample.point.iter().zip(want) {
                assert!((got - expected).abs() < 1e-6);
            }
        }
    }

    /// An ellipse in the XY plane, found from its centre, the end of its major axis and the
    /// plane's normal, is as long as the record ellipse with that frame; equal radii make a
    /// circle, and a major end on the centre or a normal of no length are refused.
    #[test]
    fn an_ellipse_in_a_plane_is_as_long_as_its_record_ellipse() {
        let (center, normal) = ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]);
        let len = ellipse_length_in_plane(center, [1.0, 9.0, 3.0], normal, 3.0).unwrap();
        let record = Curve::Ellipse {
            frame: solidcore_record::brep::Frame {
                origin: center,
                x_axis: [0.0, 1.0, 0.0],
                y_axis: [-1.0, 0.0, 0.0],
            },
            radii: [7.0, 3.0],
        };
        let want = arc_length(&record, Some([0.0, std::f64::consts::TAU])).unwrap();
        assert_eq!(len, want);
        let circle = ellipse_length_in_plane(center, [6.0, 2.0, 3.0], normal, 5.0).unwrap();
        assert!(
            (circle - 10.0 * std::f64::consts::PI).abs() < 1e-9,
            "{circle}"
        );
        assert_eq!(
            ellipse_length_in_plane(center, center, normal, 3.0),
            Err(Error::Argument)
        );
        assert_eq!(
            ellipse_length_in_plane(center, [6.0, 2.0, 3.0], [0.0; 3], 3.0),
            Err(Error::Argument)
        );
    }

    /// A line and an arc lying in Z = 0 lie in it over their whole record intervals (the
    /// arc's in radians). The same line tilted out of the plane crosses it once, at its
    /// start, and an arc in a parallel plane misses it.
    #[test]
    fn plane_section_tells_a_curve_in_the_plane_from_one_that_crosses_it() {
        use solidcore_record::{Plane, Vec2};

        let flat = Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [40.0, 3.0, 0.0],
        };
        assert_eq!(
            plane_section(&flat, [0.0, 1.0], &Plane::XY),
            Ok(PlaneSection::InPlane)
        );
        let tilted = Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [40.0, 3.0, 1.0],
        };
        assert_eq!(
            plane_section(&tilted, [0.0, 1.0], &Plane::XY),
            Ok(PlaneSection::Meets {
                points: vec![Vec2::new(0.0, 0.0)],
                in_plane: Vec::new(),
            })
        );
        let arc = |z| Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [5.0, 0.0, z],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        assert_eq!(
            plane_section(&arc(0.0), [0.3, std::f64::consts::PI], &Plane::XY),
            Ok(PlaneSection::InPlane)
        );
        assert_eq!(
            plane_section(&arc(1.0), [0.3, std::f64::consts::PI], &Plane::XY),
            Ok(PlaneSection::Meets {
                points: Vec::new(),
                in_plane: Vec::new(),
            })
        );
    }

    /// A curve lying in Z = 0 over part of its length gives that part, with its record
    /// interval and end points, and no point at the part's ends. A polyline in the plane
    /// over its first segment, then rising, gives that segment, parameter 0 to 1. A cubic
    /// spline in the plane over its first and last spans, with a bump above it between,
    /// gives both spans: its first four and last four control points lie in the plane, and
    /// a cubic span depends on four.
    #[test]
    fn plane_section_gives_the_parts_of_a_curve_lying_in_the_plane() {
        use solidcore_record::{Plane, Vec3};

        let rises = Curve::Polyline {
            points: vec![
                [0.0, 0.0, 0.0],
                [5.0, 0.0, 0.0],
                [5.0, 0.0, 3.0],
                [9.0, 0.0, 3.0],
            ],
        };
        assert_eq!(
            plane_section(&rises, [0.0, 3.0], &Plane::XY),
            Ok(PlaneSection::Meets {
                points: Vec::new(),
                in_plane: vec![PlanePart {
                    interval: [0.0, 1.0],
                    ends: [Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0)],
                }],
            })
        );

        let bump = Curve::Spline {
            knots: vec![
                0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 6.0, 6.0, 6.0,
            ],
            points: vec![
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [20.0, 0.0, 0.0],
                [30.0, 0.0, 0.0],
                [40.0, 0.0, 20.0],
                [50.0, 0.0, 0.0],
                [60.0, 0.0, 0.0],
                [70.0, 0.0, 0.0],
                [80.0, 0.0, 0.0],
            ],
        };
        let Ok(PlaneSection::Meets { points, in_plane }) =
            plane_section(&bump, [0.0, 6.0], &Plane::XY)
        else {
            panic!("the bump spline does not lie in the plane everywhere");
        };
        assert!(points.is_empty(), "{points:?}");
        let near = |a: Vec3, b: [f64; 3]| {
            <[f64; 3]>::from(a)
                .iter()
                .zip(b)
                .all(|(x, y)| (x - y).abs() < 1e-9)
        };
        let [first, last] = in_plane[..] else {
            panic!("{in_plane:?}")
        };
        assert_eq!(first.interval, [0.0, 1.0]);
        assert_eq!(last.interval, [5.0, 6.0]);
        assert!(near(first.ends[0], [0.0, 0.0, 0.0]), "{first:?}");
        assert!(near(last.ends[1], [80.0, 0.0, 0.0]), "{last:?}");
        assert!(first.ends[1].z.abs() < 1e-12 && last.ends[0].z.abs() < 1e-12);
    }

    #[test]
    fn biarc_argument_errors_keep_the_kernel_operation_and_reason() {
        use solidcore_record::Vec2;

        for (result, operation, reason) in [
            (
                biarc(Vec2::ZERO, Vec2::ZERO, Vec2::X, Vec2::X, 0.5).map(|_| ()),
                "prism::profile::biarc",
                "tangents must be finite and nonzero",
            ),
            (
                fit_biarc(Vec2::ZERO, Vec2::ZERO, Vec2::X, Vec2::X).map(|_| ()),
                "prism::profile::fit_biarc",
                "tangents must be finite unit vectors",
            ),
            (
                biarc_with_straight_piece(Vec2::ZERO, Vec2::ZERO, Vec2::X, Vec2::X, 0.5, true)
                    .map(|_| ()),
                "prism::profile::biarc_with_straight_piece",
                "tangents must be finite and nonzero",
            ),
        ] {
            assert_eq!(result, Err(Error::Refused { operation, reason }));
        }
        assert!(matches!(
            biarc(Vec2::ZERO, Vec2::Y, Vec2::X, Vec2::Y, 0.5),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn piece_plane_crossings_keep_shared_endpoints_once() {
        use solidcore_record::Plane;

        let a = Curve::Line {
            start: [-1.0, -1.0, 0.0],
            end: [0.0, 0.0, 0.0],
        };
        let b = Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [1.0, 1.0, 0.0],
        };
        let c = Curve::Line {
            start: [2.0, -1.0, 0.0],
            end: [2.0, 1.0, 0.0],
        };
        let hits = piece_plane_crossings(
            &[(&a, [0.0, 1.0]), (&b, [0.0, 1.0]), (&c, [0.0, 1.0])],
            &Plane::XZ,
        )
        .unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits[0].x.abs() < 1e-7 && hits[0].y.abs() < 1e-7);
        assert!((hits[1].x - 2.0).abs() < 1e-7 && hits[1].y.abs() < 1e-7);
        assert!(piece_plane_crossings(&[], &Plane::XZ).unwrap().is_empty());
    }

    #[test]
    fn piece_plane_crossings_follow_the_kernel_zone_boundary() {
        use solidcore_record::Plane;

        let tolerance = run("test::plane_crossing_tolerance", |k| {
            Ok(solidcore::geom::tol::zone_tol3d(
                k,
                solidcore::geom::tol::USE_DEFAULT,
            ))
        })
        .unwrap();
        let a = Curve::Line {
            start: [-1.0, -1.0, 0.0],
            end: [0.0, 0.0, 0.0],
        };
        let b = Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [1.0, 1.0, 0.0],
        };
        // The first two pieces share an endpoint. The third crosses at a
        // known distance below, on, or above the kernel's coincidence boundary.
        for (factor, expected) in [(0.5, 1), (1.0, 1), (1.5, 2)] {
            let offset = factor * tolerance;
            let c = Curve::Line {
                start: [offset, -1.0, 0.0],
                end: [offset, 1.0, 0.0],
            };
            let hits = piece_plane_crossings(
                &[(&a, [0.0, 1.0]), (&b, [0.0, 1.0]), (&c, [0.0, 1.0])],
                &Plane::XZ,
            )
            .unwrap();
            assert_eq!(
                hits.len(),
                expected,
                "distance = {factor} times zone tolerance"
            );
            assert_eq!(hits[0], Vec2::ZERO);
            if expected == 2 {
                assert_eq!(hits[1], Vec2::new(offset, 0.0));
            }
        }
    }

    #[test]
    fn plane_crossings_keep_line_endpoints_and_refuse_hostile_inputs() {
        use solidcore_record::{Plane, Vec2, Vec3};

        for (start, end, expected) in [
            ([-1.0, -2.0, 0.0], [1.0, 0.0, 0.0], 1.0),
            ([-1.0, 0.0, 0.0], [1.0, -2.0, 0.0], -1.0),
            ([-1.0, -2.0, 0.0], [1.0, 2.0, 0.0], 0.0),
        ] {
            assert_eq!(
                plane_crossings(&Curve::Line { start, end }, [0.0, 1.0], &Plane::XZ),
                Ok(vec![Vec2::new(expected, 0.0)])
            );
        }
        let line = Curve::Line {
            start: [-1.0, -2.0, 0.0],
            end: [1.0, 2.0, 0.0],
        };
        for interval in [[0.0, f64::NAN], [0.0, f64::INFINITY], [1.0, 0.0]] {
            assert_eq!(
                plane_crossings(&line, interval, &Plane::XZ),
                Err(Error::Argument)
            );
        }
        for plane in [
            Plane {
                origin: Vec3::new(f64::NAN, 0.0, 0.0),
                ..Plane::XZ
            },
            Plane {
                x: Vec3::ZERO,
                ..Plane::XZ
            },
            Plane {
                y: Vec3::X,
                ..Plane::XZ
            },
            Plane {
                x: Vec3::new(f64::INFINITY, 0.0, 0.0),
                ..Plane::XZ
            },
        ] {
            assert_eq!(
                plane_crossings(&line, [0.0, 1.0], &plane),
                Err(Error::Argument)
            );
        }
        let invalid = Curve::Line {
            start: [f64::NAN, 0.0, 0.0],
            end: [1.0, 2.0, 0.0],
        };
        assert_eq!(
            plane_crossings(&invalid, [0.0, 1.0], &Plane::XZ),
            Err(Error::Argument)
        );
    }

    const SQUARE: [[f64; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];

    #[test]
    fn a_cubic_is_its_chord_only_within_the_zone_tolerance() {
        // Chord 10 along x; the zone tolerance is 1e-5.
        let off = |y: f64| [[0., 0., 0.], [3., y, 0.], [7., 0., 0.], [10., 0., 0.]];
        let class = |p| classify_cubic(p).unwrap();
        assert_eq!(class(off(0.)), CubicStanding::Chord);
        assert_eq!(class(off(0.9e-5)), CubicStanding::Chord);
        assert_eq!(class(off(1.1e-5)), CubicStanding::Curve);
        assert_eq!(class(off(2.)), CubicStanding::Curve);
        // A point is its own chord.
        assert_eq!(class([[1., 2., 3.]; 4]), CubicStanding::Chord);
        // Inner control points almost on the start, 0.002 off a chord of 100: the speed
        // there falls below the check's tolerance (#16190).
        assert_eq!(
            class([
                [0., 0., 0.],
                [0.001, 0.002, 0.],
                [0.002, 0.001, 0.],
                [0., 100., 0.]
            ]),
            CubicStanding::Refused
        );
        assert!(classify_cubic([[f64::NAN, 0., 0.]; 4]).is_err());
        assert!(classify_cubic([[f64::INFINITY, 0., 0.]; 4]).is_err());
    }

    #[test]
    fn a_cubic_through_four_points_is_clamped_on_its_end_points() {
        let c = cv_curve(&SQUARE, 3).unwrap();
        let Curve::Spline { knots, points } = &c else {
            panic!("a spline")
        };
        assert_eq!(knots, &vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert_eq!(points, &SQUARE.to_vec());
        // Clamped: the curve starts and ends on its first and last points (the comb's end teeth
        // stand on the curve's ends).
        let ends = curve_comb(&c, [0.0, 1.0], 2).unwrap();
        assert_eq!(ends.len(), 2);
        for (tooth, cv) in ends.iter().zip([SQUARE[0], SQUARE[3]]) {
            assert!(
                tooth.at.iter().zip(cv).all(|(a, b)| (a - b).abs() < 1e-12),
                "{:?}",
                tooth.at
            );
        }
        // Fewer points lower the degree: two points make a line, three a quadratic.
        let Curve::Spline { knots, .. } = cv_curve(&SQUARE[..2], 3).unwrap() else {
            panic!()
        };
        assert_eq!(knots, vec![0.0, 0.0, 1.0, 1.0]);
        let Curve::Spline { knots, .. } = cv_curve(&SQUARE[..3], 5).unwrap() else {
            panic!()
        };
        assert_eq!(knots, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn bad_control_points_are_refused() {
        assert_eq!(cv_curve(&SQUARE[..1], 3), Err(Error::Argument));
        assert_eq!(
            cv_curve(&[[0.0; 3], [f64::NAN, 0.0, 0.0]], 1),
            Err(Error::Argument)
        );
        assert_eq!(cv_curve(&SQUARE, 0), Err(Error::Argument));
        assert_eq!(cv_curve(&SQUARE, MAX_DEGREE + 1), Err(Error::Argument));
    }

    #[test]
    fn moving_a_cv_changes_only_that_point() {
        let c = cv_curve(&SQUARE, 3).unwrap();
        let moved = move_cv(&c, 2, [12.0, 14.0, 3.0]).unwrap();
        let (
            Curve::Spline {
                knots: k0,
                points: p0,
            },
            Curve::Spline {
                knots: k1,
                points: p1,
            },
        ) = (&c, &moved)
        else {
            panic!()
        };
        assert_eq!(k0, k1);
        assert_eq!(p1[2], [12.0, 14.0, 3.0]);
        for i in [0, 1, 3] {
            assert_eq!(p0[i], p1[i]);
        }
        assert_eq!(move_cv(&c, 4, [0.0; 3]), Err(Error::Argument));
        assert_eq!(
            move_cv(&c, 1, [f64::INFINITY, 0.0, 0.0]),
            Err(Error::Argument)
        );
        assert_eq!(
            move_cv(
                &Curve::Line {
                    start: [0.0; 3],
                    end: [1.0; 3]
                },
                0,
                [0.0; 3]
            ),
            Err(Error::Argument)
        );
    }

    #[test]
    fn moving_a_repeated_cv_of_a_closed_curve_moves_its_copy() {
        let c = crate::curve_fit::closed_cv_curve(&SQUARE, 3).unwrap();
        // points 0, 1 and 2 are repeated as 4, 5 and 6
        for (index, copy) in [(1, 5), (5, 1), (0, 4), (6, 2)] {
            let moved = move_cv(&c, index, [5.0, -3.0, 2.0]).unwrap();
            let Curve::Spline { points, knots } = &moved else {
                panic!()
            };
            assert_eq!(points[index], [5.0, -3.0, 2.0]);
            assert_eq!(points[copy], [5.0, -3.0, 2.0]);
            let Curve::Spline { knots: k0, .. } = &c else {
                panic!()
            };
            assert_eq!(knots, k0);
        }
        // the one point not repeated moves alone
        let moved = move_cv(&c, 3, [5.0, -3.0, 2.0]).unwrap();
        let (Curve::Spline { points: p0, .. }, Curve::Spline { points: p1, .. }) = (&c, &moved)
        else {
            panic!()
        };
        for i in [0, 1, 2, 4, 5, 6] {
            assert_eq!(p0[i], p1[i]);
        }
        // repeated points on unclamped knots that are not periodic move alone
        let (a, b, c) = ([0.0; 3], [4.0, 0.0, 0.0], [4.0, 4.0, 0.0]);
        let open = Curve::Spline {
            knots: vec![-2.0, -1.0, 0.0, 1.0, 2.0, 4.0, 5.0, 6.0],
            points: vec![a, b, c, a, b],
        };
        let moved = move_cv(&open, 0, [1.0, 1.0, 1.0]).unwrap();
        let Curve::Spline { points, .. } = &moved else {
            panic!()
        };
        assert_eq!((points[0], points[3]), ([1.0, 1.0, 1.0], a));
        // a clamped curve whose last point is its first is not periodic
        let mut ring = SQUARE.to_vec();
        ring.push(SQUARE[0]);
        let open = cv_curve(&ring, 3).unwrap();
        let moved = move_cv(&open, 0, [1.0, 1.0, 1.0]).unwrap();
        let Curve::Spline { points, .. } = &moved else {
            panic!()
        };
        assert_eq!(points[4], SQUARE[0]);
    }

    /// The matrix of the reflection about the plane y = 0.
    const MIRROR_Y: [[f64; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    #[test]
    fn a_record_line_and_polyline_follow_an_affine_map() {
        // x' = 2x + y + 10, y' = -y + 20, z' = z + 30.
        let map = [
            [2.0, 0.0, 0.0, 0.0],
            [1.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [10.0, 20.0, 30.0, 1.0],
        ];
        let line = Curve::Line {
            start: [1.0, 2.0, 3.0],
            end: [4.0, 5.0, 6.0],
        };
        assert_eq!(
            transform(&line, &map).unwrap(),
            Curve::Line {
                start: [14.0, 18.0, 33.0],
                end: [23.0, 15.0, 36.0],
            }
        );
        let polyline = Curve::Polyline {
            points: vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [-1.0, 0.0, 2.0]],
        };
        assert_eq!(
            transform(&polyline, &map).unwrap(),
            Curve::Polyline {
                points: vec![[14.0, 18.0, 33.0], [23.0, 15.0, 36.0], [8.0, 20.0, 32.0]],
            }
        );
    }

    fn assert_quadratic_conic(image: Curve, poles: [[f64; 3]; 9]) {
        let Curve::RationalSpline { knots, homogeneous } = image else {
            panic!("an exact rational quadratic: {image:?}")
        };
        assert_eq!(
            knots,
            vec![0.0, 0.0, 0.0, 90.0, 90.0, 180.0, 180.0, 270.0, 270.0, 360.0, 360.0, 360.0]
        );
        assert_eq!(homogeneous.len(), poles.len());
        for (i, (actual, expected)) in homogeneous.iter().zip(poles).enumerate() {
            let weight = if i % 2 == 0 {
                1.0
            } else {
                std::f64::consts::FRAC_1_SQRT_2
            };
            assert!((actual[3] - weight).abs() < 1e-14);
            for (got, point) in actual.iter().zip(expected) {
                assert!(
                    (got - point * weight).abs() < 1e-12,
                    "pole {i}: {actual:?}, {expected:?}"
                );
            }
        }
    }

    #[test]
    fn a_record_circle_translates_as_an_exact_rational_quadratic() {
        let circle = Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [500.0, 100.0, 250.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 0.0, 1.0],
            },
            radius: 150.0,
        };
        let up = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 100.0, 1.0],
        ];
        assert_quadratic_conic(
            transform(&circle, &up).unwrap(),
            [
                [650.0, 100.0, 350.0],
                [650.0, 100.0, 500.0],
                [500.0, 100.0, 500.0],
                [350.0, 100.0, 500.0],
                [350.0, 100.0, 350.0],
                [350.0, 100.0, 200.0],
                [500.0, 100.0, 200.0],
                [650.0, 100.0, 200.0],
                [650.0, 100.0, 350.0],
            ],
        );
    }

    #[test]
    fn a_record_ellipse_keeps_its_exact_conic_under_shear_scale_and_reflection() {
        let ellipse = Curve::Ellipse {
            frame: solidcore_record::brep::Frame {
                origin: [2.0, 3.0, 4.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radii: [3.0, 2.0],
        };
        let map = [
            [2.0, 0.0, 0.0, 0.0],
            [1.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [10.0, 20.0, 30.0, 1.0],
        ];
        assert_quadratic_conic(
            transform(&ellipse, &map).unwrap(),
            [
                [23.0, 17.0, 34.0],
                [25.0, 15.0, 34.0],
                [19.0, 15.0, 34.0],
                [13.0, 15.0, 34.0],
                [11.0, 17.0, 34.0],
                [9.0, 19.0, 34.0],
                [15.0, 19.0, 34.0],
                [21.0, 19.0, 34.0],
                [23.0, 17.0, 34.0],
            ],
        );
    }

    #[test]
    fn a_cubic_reflected_about_y_0_has_its_cvs_mirrored_exactly() {
        let wave = [
            [0.0, 1.0, 0.5],
            [2.0, 3.0, -1.0],
            [4.0, -2.0, 0.25],
            [6.0, 0.5, 2.0],
            [8.0, 4.0, 0.0],
        ];
        let c = cv_curve(&wave, 3).unwrap();
        let image = transform(&c, &MIRROR_Y).unwrap();
        let (
            Curve::Spline { knots, points },
            Curve::Spline {
                knots: k1,
                points: p1,
            },
        ) = (&c, &image)
        else {
            panic!("a spline: {image:?}")
        };
        assert_eq!(k1, knots);
        let mirrored: Vec<[f64; 3]> = points.iter().map(|&[x, y, z]| [x, -y, z]).collect();
        assert_eq!(p1, &mirrored);
        // Twice is the curve again.
        assert_eq!(transform(&image, &MIRROR_Y).unwrap(), c);
    }

    #[test]
    fn a_rational_curve_keeps_its_weights_and_knots() {
        // A quarter circle of radius 10 about the origin, as a rational quadratic.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [10.0, 0.0, 0.0, 1.0],
                [10.0 * w, 10.0 * w, 0.0, w],
                [0.0, 10.0, 0.0, 1.0],
            ],
        };
        let image = transform(&arc, &MIRROR_Y).unwrap();
        let (
            Curve::RationalSpline { knots, homogeneous },
            Curve::RationalSpline {
                knots: k1,
                homogeneous: h1,
            },
        ) = (&arc, &image)
        else {
            panic!("a rational spline: {image:?}")
        };
        assert_eq!(k1, knots);
        for (p, q) in homogeneous.iter().zip(h1) {
            assert_eq!(q[3], p[3], "the weight");
            let mirrored = [p[0], -p[1], p[2]];
            assert!(
                q.iter().zip(mirrored).all(|(a, b)| (a - b).abs() < 1e-12),
                "{q:?} against {mirrored:?}"
            );
        }
    }

    #[test]
    fn a_motion_takes_rows_as_the_axes_images_and_row_3_as_the_move() {
        // A quarter turn about z (x to y, y to -x), then a move by (1, 2, 3): the convention of
        // `Body::transform`.
        let turn = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 2.0, 3.0, 1.0],
        ];
        let image = transform(&cv_curve(&SQUARE, 3).unwrap(), &turn).unwrap();
        let Curve::Spline { points, .. } = &image else {
            panic!("a spline: {image:?}")
        };
        let moved: Vec<[f64; 3]> = SQUARE
            .iter()
            .map(|&[x, y, z]| [1.0 - y, 2.0 + x, 3.0 + z])
            .collect();
        assert_eq!(points, &moved);
    }

    #[test]
    fn a_closed_curve_stays_closed() {
        let c = crate::curve_fit::closed_cv_curve(&SQUARE, 3).unwrap();
        let image = transform(&c, &MIRROR_Y).unwrap();
        let (Curve::Spline { knots, .. }, Curve::Spline { knots: k1, points }) = (&c, &image)
        else {
            panic!("a spline: {image:?}")
        };
        assert_eq!(k1, knots);
        // points 0, 1 and 2 are repeated as 4, 5 and 6
        for (p, copy) in points.iter().zip(&points[4..]) {
            assert_eq!(p, copy);
        }
        assert_eq!(points[1], [10.0, 0.0, 0.0]);
    }

    #[test]
    fn a_singular_matrix_or_traced_intersection_is_refused() {
        let c = cv_curve(&SQUARE, 3).unwrap();
        let mut flat = MIRROR_Y;
        flat[1][1] = 0.0;
        assert_eq!(transform(&c, &flat), Err(Error::Argument));
        let mut projective = MIRROR_Y;
        projective[0][3] = 1.0;
        assert_eq!(transform(&c, &projective), Err(Error::Argument));
        let mut nan = MIRROR_Y;
        nan[3][0] = f64::NAN;
        assert_eq!(transform(&c, &nan), Err(Error::Argument));
        let line = Curve::Polyline {
            points: vec![[0.0; 3], [1.0, 0.0, 0.0]],
        };
        let plane = solidcore_record::brep::Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        let traced = Curve::SurfaceIntersection {
            surfaces: [Box::new(plane.clone()), Box::new(plane)],
            leader: Box::new(line),
            tolerance: 1e-5,
        };
        check_curve(&traced, &mut Budget::input()).unwrap();
        assert_eq!(transform(&traced, &MIRROR_Y), Err(Error::Argument));
    }

    #[test]
    fn transformed_record_curves_reject_bad_input_and_invalid_images() {
        let frame = solidcore_record::brep::Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        for curve in [
            Curve::Line {
                start: [f64::NAN, 0.0, 0.0],
                end: [1.0; 3],
            },
            Curve::Polyline { points: vec![] },
            Curve::Polyline {
                points: vec![[0.0; 3]; 2],
            },
            Curve::Circle {
                frame: frame.clone(),
                radius: -1.0,
            },
            Curve::Circle {
                frame: solidcore_record::brep::Frame {
                    x_axis: [2.0, 0.0, 0.0],
                    ..frame.clone()
                },
                radius: 1.0,
            },
            Curve::Ellipse {
                frame: solidcore_record::brep::Frame {
                    y_axis: [1.0, 0.0, 0.0],
                    ..frame.clone()
                },
                radii: [1.0, 2.0],
            },
        ] {
            assert_eq!(
                transform(&curve, &MIRROR_Y),
                Err(Error::Argument),
                "{curve:?}"
            );
        }
        let line = Curve::Line {
            start: [0.0; 3],
            end: [1e-6, 0.0, 0.0],
        };
        let polyline = Curve::Polyline {
            points: vec![[0.0; 3], [1e-6, 0.0, 0.0]],
        };
        let mut far = MIRROR_Y;
        far[3][0] = 1e12;
        // The matrix is regular, but translation rounds the distinct endpoints together.
        for curve in [line, polyline] {
            check_curve(&curve, &mut Budget::input()).unwrap();
            assert_eq!(transform(&curve, &far), Err(Error::Argument));
        }
        far[3][0] = 2e12;
        for curve in [
            Curve::Line {
                start: [0.0; 3],
                end: [1.0; 3],
            },
            Curve::Polyline {
                points: vec![[0.0; 3], [1.0; 3]],
            },
            Curve::Circle {
                frame: frame.clone(),
                radius: 1.0,
            },
            Curve::Ellipse {
                frame,
                radii: [1.0, 2.0],
            },
        ] {
            assert_eq!(transform(&curve, &far), Err(Error::Argument));
        }
    }

    /// The kernel's default approximation tolerance of a traced curve: half its zone tolerance
    /// of 1e-5.
    const APPROX_TOL: f64 = 5e-6;

    /// The side view, z = f(x) in the plane y = 0: a cubic Bézier curve whose control points
    /// are evenly spaced in x, so x = 9 t; its slope |dz/dx| at most 1 (its polygon's).
    fn side() -> Curve {
        cv_curve(
            &[
                [0.0, 0.0, 0.0],
                [3.0, 0.0, 2.0],
                [6.0, 0.0, -1.0],
                [9.0, 0.0, 1.0],
            ],
            3,
        )
        .unwrap()
    }

    /// The plan view, y = g(x) in the plane z = 0, x = shift - 3 + 15 t; |dy/dx| at most 0.6.
    fn plan(shift: f64) -> Curve {
        cv_curve(
            &[
                [shift - 3.0, 1.0, 0.0],
                [shift + 2.0, 4.0, 0.0],
                [shift + 7.0, 2.0, 0.0],
                [shift + 12.0, 5.0, 0.0],
            ],
            3,
        )
        .unwrap()
    }

    /// The point of the spline `c` at `t`, by the kernel's evaluator.
    fn at(c: &Curve, t: f64) -> [f64; 3] {
        let p = net_of(c)
            .unwrap()
            .eval(t, solidcore::nurbs::knots::Side::Left)
            .unwrap();
        [p.x, p.y, p.z]
    }

    #[test]
    fn a_side_and_a_plan_view_give_the_curve_on_both_extrusions() {
        let (a, b) = (side(), plan(0.0));
        let curves = two_view(&a, [0.0, 1.0, 0.0], &b, [0.0, 0.0, 2.0]).unwrap();
        assert!(!curves.is_empty());
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for c in &curves {
            let (Curve::Spline { knots, .. } | Curve::RationalSpline { knots, .. }) = c else {
                panic!("a spline: {c:?}")
            };
            let (t0, t1) = (knots[0], knots[knots.len() - 1]);
            for i in 0..=64 {
                let x = at(c, t0 + (t1 - t0) * f64::from(i) / 64.0);
                assert!(
                    (-APPROX_TOL..=9.0 + APPROX_TOL).contains(&x[0]),
                    "past the side view: {x:?}"
                );
                (lo, hi) = (lo.min(x[0]), hi.max(x[0]));
                // On the side view's extrusion along y: a gap measured along z is at most the
                // distance times sqrt(1 + slope²), below 1 + slope, the slope at most 1.
                let on_a = at(&a, (x[0] / 9.0).clamp(0.0, 1.0));
                assert!(
                    (on_a[2] - x[2]).abs() <= 2.0 * APPROX_TOL,
                    "{x:?} against {on_a:?}"
                );
                // On the plan view's extrusion along z, the slope at most 0.6.
                let on_b = at(&b, (x[0] + 3.0) / 15.0);
                assert!(
                    (on_b[1] - x[1]).abs() <= 1.6 * APPROX_TOL,
                    "{x:?} against {on_b:?}"
                );
            }
        }
        // The whole of the side view's run is seen.
        assert!(
            lo <= APPROX_TOL && hi >= 9.0 - APPROX_TOL,
            "from {lo} to {hi}"
        );
    }

    /// A side view in y = 0 (seen along y) and a plan view in z = 0 (seen along z) at model
    /// scale, about 170 mm across: quadratic Bézier curves, both increasing in x.
    const SIDE_Q: [[f64; 3]; 3] = [
        [-92.06693847750134, 0.0, -39.76423812596792],
        [0.0, 0.0, 18.451591211372346],
        [73.55298836314594, 0.0, 15.024361734430357],
    ];
    const PLAN_Q: [[f64; 3]; 3] = [
        [-16.758544054811637, -82.27159357644084, 0.0],
        [42.459806193714414, -83.42331426400659, 0.0],
        [76.37870944288886, -34.86770213654586, 0.0],
    ];

    /// The point of the quadratic Bézier curve `q` at `t` and its derivative, in Bernstein's
    /// form (none of the kernel's evaluators).
    fn bernstein(q: &[[f64; 3]; 3], t: f64) -> ([f64; 3], [f64; 3]) {
        let (b0, b1, b2) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
        (
            [0, 1, 2].map(|i| b0 * q[0][i] + b1 * q[1][i] + b2 * q[2][i]),
            [0, 1, 2]
                .map(|i| 2.0 * (1.0 - t) * (q[1][i] - q[0][i]) + 2.0 * t * (q[2][i] - q[1][i])),
        )
    }

    /// The parameter of `q` (increasing in x) where its x is `x`, by bisection on [0, 1].
    fn at_x(q: &[[f64; 3]; 3], x: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..100 {
            let m = 0.5 * (lo + hi);
            if bernstein(q, m).0[0] < x {
                lo = m;
            } else {
                hi = m;
            }
        }
        0.5 * (lo + hi)
    }

    /// The point at `t` of the record spline with `knots` and homogeneous points `pw`, by
    /// de Boor's algorithm (none of the kernel's evaluators).
    fn de_boor(knots: &[f64], pw: &[[f64; 4]], t: f64) -> [f64; 3] {
        let n = pw.len();
        let p = knots.len() - n - 1;
        let k = (p..n).rev().find(|&k| knots[k] <= t).unwrap_or(p);
        let mut d: Vec<[f64; 4]> = (0..=p).map(|j| pw[j + k - p]).collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let (lo, hi) = (knots[j + k - p], knots[j + 1 + k - r]);
                let alpha = (t - lo) / (hi - lo);
                d[j] = [0, 1, 2, 3].map(|i| (1.0 - alpha) * d[j - 1][i] + alpha * d[j][i]);
            }
        }
        let h = d[p];
        [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
    }

    #[test]
    fn views_at_model_scale_give_the_curve_within_the_tolerance() {
        let side = cv_curve(&SIDE_Q, 2).unwrap();
        let plan = cv_curve(&PLAN_Q, 2).unwrap();
        let curves = two_view(&side, [0.0, 1.0, 0.0], &plan, [0.0, 0.0, 1.0]).unwrap();
        assert!(!curves.is_empty());
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for c in &curves {
            let (knots, pw): (&[f64], Vec<[f64; 4]>) = match c {
                Curve::Spline { knots, points } => (
                    knots,
                    points.iter().map(|&[x, y, z]| [x, y, z, 1.0]).collect(),
                ),
                Curve::RationalSpline { knots, homogeneous } => (knots, homogeneous.clone()),
                _ => panic!("a spline: {c:?}"),
            };
            let p = knots.len() - pw.len() - 1;
            let (t0, t1) = (knots[p], knots[pw.len()]);
            for i in 0..=512 {
                let x = de_boor(knots, &pw, t0 + (t1 - t0) * f64::from(i) / 512.0);
                (lo, hi) = (lo.min(x[0]), hi.max(x[0]));
                // A gap along the view's other axis is at most the distance times
                // sqrt(1 + slope²), below 1 + slope; twice the tolerance, as the intersector
                // checks its spans at interior samples.
                let (q, d) = bernstein(&SIDE_Q, at_x(&SIDE_Q, x[0]));
                let allowed = 2.0 * APPROX_TOL * (1.0 + (d[2] / d[0]).abs());
                assert!(
                    (q[2] - x[2]).abs() <= allowed,
                    "off the side view: {x:?} against {q:?}"
                );
                let (q, d) = bernstein(&PLAN_Q, at_x(&PLAN_Q, x[0]));
                let allowed = 2.0 * APPROX_TOL * (1.0 + (d[1] / d[0]).abs());
                assert!(
                    (q[1] - x[1]).abs() <= allowed,
                    "off the plan view: {x:?} against {q:?}"
                );
            }
        }
        // The overlap of the two runs is seen: from the plan view's start to the side view's end.
        assert!(
            (lo - PLAN_Q[0][0]).abs() <= 2.0 * APPROX_TOL
                && (hi - SIDE_Q[2][0]).abs() <= 2.0 * APPROX_TOL,
            "from {lo} to {hi}"
        );
    }

    #[test]
    fn parallel_directions_are_refused_and_views_apart_are_empty() {
        let (a, b) = (side(), plan(0.0));
        let y = [0.0, 1.0, 0.0];
        assert_eq!(two_view(&a, y, &b, [0.0, -2.0, 0.0]), Err(Error::Argument));
        assert_eq!(two_view(&a, y, &b, [0.0; 3]), Err(Error::Argument));
        assert_eq!(
            two_view(&a, y, &b, [f64::NAN, 0.0, 1.0]),
            Err(Error::Argument)
        );
        let line = Curve::Line {
            start: [0.0; 3],
            end: [1.0; 3],
        };
        assert_eq!(
            two_view(&line, y, &b, [0.0, 0.0, 1.0]),
            Err(Error::Argument)
        );
        // The plan view moved to x in [20, 35], past the side view's [0, 9].
        assert_eq!(
            two_view(&a, y, &plan(23.0), [0.0, 0.0, 1.0]),
            Err(Error::Empty)
        );
    }

    #[test]
    fn an_arcs_comb_points_at_its_centre_with_the_inverse_radius() {
        // A quarter circle of radius 10 about (1, 2, 3) in its z plane, as a rational quadratic.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (cx, cy, cz) = (1.0, 2.0, 3.0);
        let arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [cx + 10.0, cy, cz, 1.0],
                [(cx + 10.0) * w, (cy + 10.0) * w, cz * w, w],
                [cx, cy + 10.0, cz, 1.0],
            ],
        };
        let comb = curve_comb(&arc, [0.0, 1.0], 9).unwrap();
        assert_eq!(comb.len(), 9);
        for t in &comb {
            let to_centre = [cx - t.at[0], cy - t.at[1], cz - t.at[2]];
            let r2 = to_centre.iter().map(|x| x * x).sum::<f64>();
            assert!((r2 - 100.0).abs() < 1e-7, "on the arc: r² = {r2}");
            for (k, d) in t.curvature.iter().zip(to_centre) {
                assert!(
                    (k - d / 100.0).abs() < 1e-9,
                    "κ N = (centre - p) / r²: {:?} at {:?}",
                    t.curvature,
                    t.at
                );
            }
        }
    }

    #[test]
    fn a_straight_splines_comb_is_zero_and_bad_counts_are_refused() {
        let line = cv_curve(&[[0.0; 3], [5.0, 5.0, 0.0], [10.0, 10.0, 0.0]], 2).unwrap();
        let comb = curve_comb(&line, [0.0, 1.0], 5).unwrap();
        assert_eq!(comb.len(), 5);
        assert!(
            comb.iter()
                .all(|t| t.curvature.iter().all(|k| k.abs() < 1e-12)),
            "{comb:?}"
        );
        assert_eq!(
            curve_comb(&line, [0.0, 1.0], MIN_COMB_TEETH - 1),
            Err(Error::Argument)
        );
        assert_eq!(
            curve_comb(&line, [0.0, 1.0], MAX_COMB_TEETH + 1),
            Err(Error::Argument)
        );
        assert_eq!(curve_comb(&line, [0.0, f64::NAN], 5), Err(Error::Argument));
    }

    /// The distance from `a` to `b`.
    fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y) * (x - y))
            .sum::<f64>()
            .sqrt()
    }

    /// `c`'s degree, control point count and knots, for a rational spline.
    fn rational(c: &Curve) -> (usize, &[[f64; 4]], &[f64]) {
        let Curve::RationalSpline { knots, homogeneous } = c else {
            panic!("a rational spline: {c:?}")
        };
        (knots.len() - homogeneous.len() - 1, homogeneous, knots)
    }

    /// Every one of 257 points of `c` across `[0, 1]` is `radius` from `centre` and in the
    /// plane through it square to `normal` (a unit vector), to `tol`.
    fn on_circle(c: &Curve, centre: [f64; 3], normal: [f64; 3], radius: f64, tol: f64) {
        for i in 0..=256 {
            let p = at(c, f64::from(i) / 256.0);
            let r = dist(p, centre);
            assert!(
                (r - radius).abs() <= tol,
                "at {i}: radius {r}, not {radius}"
            );
            let off: f64 = (0..3).map(|j| (p[j] - centre[j]) * normal[j]).sum();
            assert!(off.abs() <= tol, "at {i}: {off} off the plane");
        }
    }

    #[test]
    fn a_circle_is_an_exact_closed_rational_quadratic_on_its_plane() {
        let centre = [1.0, 2.0, 3.0];
        let c = circle(centre, [0.0, 0.0, 2.0], [3.0, 0.0, 0.0], 5.0).unwrap();
        let (degree, cvs, knots) = rational(&c);
        assert_eq!(degree, 2);
        assert_eq!((knots[0], knots[knots.len() - 1]), (0.0, 1.0));
        let (first, last) = (cvs[0], cvs[cvs.len() - 1]);
        assert!(
            first.iter().zip(last).all(|(a, b)| (a - b).abs() < 1e-12),
            "closed: {first:?} and {last:?}"
        );
        on_circle(&c, centre, [0.0, 0.0, 1.0], 5.0, 1e-12 * 10.0);
        // It starts on the reference and turns anticlockwise about the normal: a quarter of
        // the way round it is on y.
        let start = at(&c, 0.0);
        assert!(dist(start, [6.0, 2.0, 3.0]) < 1e-12 * 10.0, "{start:?}");
        let quarter = at(&c, 0.25);
        assert!(quarter[1] > 2.0 + 2.5, "{quarter:?}");
    }

    #[test]
    fn a_tilted_circle_lies_in_the_plane_square_to_its_normal() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let centre = [-4.0, 7.0, 0.5];
        let c = circle(centre, [0.0, 1.0, 1.0], [1.0, 0.0, 0.0], 12.0).unwrap();
        on_circle(&c, centre, [0.0, s, s], 12.0, 1e-12 * 20.0);
        assert!(dist(at(&c, 0.0), [8.0, 7.0, 0.5]) < 1e-12 * 20.0);
    }

    /// A helix of radius 10 rising 20 mm in 2 turns, placed with its frame's x along world Y, its
    /// y along world -X and its base at (1, 2, 5): it starts at (1, 12, 5), ends above it at
    /// (1, 12, 25), keeps 10 from the axis through (1, 2) and turns first toward the frame's y
    /// (world -X) when right-handed, toward its -y when left-handed.
    #[test]
    fn a_placed_helix_starts_on_its_frame_and_winds_on_its_cylinder() {
        let matrix = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 2.0, 5.0, 1.0],
        ];
        for right_handed in [true, false] {
            let c = helix(&matrix, 20.0, 10.0, 10.0, 2.0, right_handed).unwrap();
            let Curve::Spline { knots, .. } = &c else {
                panic!("a spline: {c:?}")
            };
            let (t0, t1) = (knots[0], knots[knots.len() - 1]);
            assert!(
                dist(at(&c, t0), [1.0, 12.0, 5.0]) < 1e-6,
                "{:?}",
                at(&c, t0)
            );
            assert!(
                dist(at(&c, t1), [1.0, 12.0, 25.0]) < 1e-6,
                "{:?}",
                at(&c, t1)
            );
            // Within the tolerance `helix` asks for: max(20, 10) * 1e-6.
            let tol = 20.0 * 1e-6;
            for i in 0..=200 {
                let p = at(&c, t0 + (t1 - t0) * f64::from(i) / 200.0);
                let r = ((p[0] - 1.0).powi(2) + (p[1] - 2.0).powi(2)).sqrt();
                assert!((r - 10.0).abs() < tol, "{i}: radius {r}");
                assert!(p[2] > 5.0 - tol && p[2] < 25.0 + tol, "{i}: {p:?}");
            }
            let early = at(&c, t0 + (t1 - t0) * 0.02);
            assert_eq!(early[0] < 1.0, right_handed, "{early:?}");
        }
    }

    /// A conical helix keeps its radius linear in its height.
    #[test]
    fn a_conical_helix_widens_with_its_height() {
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let c = helix(&identity, 10.0, 5.0, 15.0, 3.0, true).unwrap();
        let Curve::Spline { knots, .. } = &c else {
            panic!("a spline: {c:?}")
        };
        let (t0, t1) = (knots[0], knots[knots.len() - 1]);
        for i in 0..=100 {
            let p = at(&c, t0 + (t1 - t0) * f64::from(i) / 100.0);
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((r - (5.0 + p[2])).abs() < 1e-4, "{i}: radius {r} at {p:?}");
        }
    }

    #[test]
    fn a_helix_with_bad_numbers_is_refused() {
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for (h, r0, r1, t) in [
            (0.0, 1.0, 1.0, 1.0),
            (1.0, 0.0, 1.0, 1.0),
            (1.0, 1.0, -1.0, 1.0),
            (1.0, 1.0, 1.0, 0.0),
            (1.0, 1.0, 1.0, 500.0),
            (f64::NAN, 1.0, 1.0, 1.0),
            (1.0, 1.0, 1.0, f64::INFINITY),
        ] {
            assert_eq!(
                helix(&identity, h, r0, r1, t, true),
                Err(Error::Argument),
                "{h} {r0} {r1} {t}"
            );
        }
        let mut flat = identity;
        flat[2] = [0.0; 4];
        assert_eq!(helix(&flat, 1.0, 1.0, 1.0, 1.0, true), Err(Error::Argument));
    }

    #[test]
    fn a_circle_with_a_bad_radius_or_frame_is_refused() {
        let (o, z, x) = ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        for r in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(circle(o, z, x, r), Err(Error::Argument), "{r}");
        }
        assert_eq!(circle(o, [0.0; 3], x, 1.0), Err(Error::Argument));
        assert_eq!(circle(o, z, [0.0; 3], 1.0), Err(Error::Argument));
        assert_eq!(circle(o, z, [0.0, 0.0, -3.0], 1.0), Err(Error::Argument));
        // the reference is not projected into the plane
        assert_eq!(circle(o, z, [1.0, 0.0, 1.0], 1.0), Err(Error::Argument));
        assert_eq!(
            circle([f64::NAN, 0.0, 0.0], z, x, 1.0),
            Err(Error::Argument)
        );
    }

    #[test]
    fn a_circle_through_three_points_has_their_centre_and_starts_on_the_first() {
        // (0, 0), (10, 0) and (0, 10) are on the circle about (5, 5) of radius sqrt 50.
        let picks = [[0.0, 0.0, 2.0], [10.0, 0.0, 2.0], [0.0, 10.0, 2.0]];
        let c = circle_through(picks).unwrap();
        let (degree, cvs, _) = rational(&c);
        assert_eq!(degree, 2);
        let (first, last) = (cvs[0], cvs[cvs.len() - 1]);
        assert!(
            first.iter().zip(last).all(|(a, b)| (a - b).abs() < 1e-12),
            "closed: {first:?} and {last:?}"
        );
        on_circle(&c, [5.0, 5.0, 2.0], [0.0, 0.0, 1.0], 50f64.sqrt(), 1e-11);
        assert!(dist(at(&c, 0.0), picks[0]) < 1e-11);
        assert!(dist(at(&c, 1.0), picks[0]) < 1e-11);
    }

    #[test]
    fn an_arc_through_three_points_runs_from_the_first_through_the_second_to_the_third() {
        // A half circle over the top, and three quarters round through the top and the left.
        let (east, north, west, south) = (
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [-10.0, 0.0, 0.0],
            [0.0, -10.0, 0.0],
        );
        let half = arc_through([east, north, west]).unwrap();
        assert_eq!(rational(&half).0, 2);
        on_circle(&half, [0.0; 3], [0.0, 0.0, 1.0], 10.0, 1e-11);
        assert!(dist(at(&half, 0.0), east) < 1e-11);
        assert!(dist(at(&half, 1.0), west) < 1e-11);
        // the kernel's half circle is two quarters: the joint is the top
        assert!(dist(at(&half, 0.5), north) < 1e-11, "{:?}", at(&half, 0.5));
        assert!((0..=64).all(|i| at(&half, f64::from(i) / 64.0)[1] > -1e-11));

        let most = arc_through([east, north, south]).unwrap();
        on_circle(&most, [0.0; 3], [0.0, 0.0, 1.0], 10.0, 1e-11);
        assert!(dist(at(&most, 0.0), east) < 1e-11);
        assert!(dist(at(&most, 1.0), south) < 1e-11);
        let samples: Vec<[f64; 3]> = (0..=256).map(|i| at(&most, f64::from(i) / 256.0)).collect();
        assert!(
            samples.iter().any(|p| dist(*p, west) < 0.5),
            "through the west"
        );
        assert!(
            samples.iter().all(|p| p[0] < 1e-11 || p[1] > -1e-11),
            "not the south-east"
        );
    }

    #[test]
    fn three_points_on_a_line_or_two_on_one_another_make_no_circle() {
        let line = [[0.0; 3], [1.0, 1.0, 1.0], [2.0, 2.0, 2.0]];
        assert_eq!(circle_through(line), Err(Error::Argument));
        assert_eq!(arc_through(line), Err(Error::Argument));
        let twice = [[0.0; 3], [0.0; 3], [1.0, 0.0, 0.0]];
        assert_eq!(circle_through(twice), Err(Error::Argument));
        assert_eq!(arc_through(twice), Err(Error::Argument));
        let nan = [[f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        assert_eq!(circle_through(nan), Err(Error::Argument));
    }

    /// A cubic of six control points, two interior knots, bending both ways.
    const WAVE: [[f64; 3]; 6] = [
        [0.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [2.0, -1.0, 0.0],
        [3.0, 3.0, 0.0],
        [4.0, 0.0, 1.0],
        [5.0, 1.0, 0.0],
    ];

    /// The domain of a clamped spline: its first and last knot.
    fn domain(c: &Curve) -> [f64; 2] {
        let (Curve::Spline { knots, .. } | Curve::RationalSpline { knots, .. }) = c else {
            panic!("a spline: {c:?}")
        };
        [knots[0], knots[knots.len() - 1]]
    }

    /// The kernel's arc length bracket (control polygon over chord, halved to a depth of 20)
    /// is asked for [`MEASURE`] of the piece's size: what that depth reaches on these pieces.
    /// A straight piece is measured exactly (the kernel takes it as a line).
    const MEASURE: f64 = 1e-6;

    /// The arc length of `c` from `a` to `b`, by the kernel, within [`MEASURE`] of the piece's
    /// box diagonal.
    fn length(c: &Curve, a: f64, b: f64) -> solidcore::Result<f64> {
        net_of(c)
            .unwrap()
            .arc_length(a, b, MEASURE, ToleranceKind::Relative)
    }

    /// The point, first and second derivative of `c` at `t`, from the side `side`.
    fn jet(c: &Curve, t: f64, side: solidcore::nurbs::knots::Side) -> Vec<Vec3> {
        net_of(c).unwrap().derivs(t, side, 2).unwrap()
    }

    /// `a` and `b` are the same curve over `[0, 1]`: the same point at 201 parameters.
    fn same_on_unit(a: &Curve, b: &Curve, tol: f64) {
        for i in 0..=200 {
            let t = f64::from(i) / 200.0;
            let (p, q) = (at(a, t), at(b, t));
            assert!(dist(p, q) <= tol, "at {t}: {p:?} and {q:?}");
        }
    }

    #[test]
    fn a_linear_extension_is_straight_along_the_end_tangent_and_as_long_as_asked() {
        let c = cv_curve(&WAVE, 3).unwrap();
        let longer = extend_curve(&c, CurveEndAt::End, 2.0, CurveExtension::Linear).unwrap();
        // the old curve is the old domain's: only the extension adds length
        same_on_unit(&c, &longer, 1e-12);
        let [lo, hi] = domain(&longer);
        assert_eq!(lo, 0.0);
        assert!(hi > 1.0, "{hi}");
        let grown = length(&longer, 1.0, hi);
        assert!(
            matches!(grown, Ok(l) if (l - 2.0).abs() < 1e-9),
            "{grown:?}"
        );
        // Straight on from the end along P5 - P4 = (1, 1, -1) / sqrt 3, the clamped end's tangent.
        let end = WAVE[5];
        let s = 1.0 / 3f64.sqrt();
        for i in 1..=20 {
            let t = 1.0 + (hi - 1.0) * f64::from(i) / 20.0;
            let p = at(&longer, t);
            let d = [p[0] - end[0], p[1] - end[1], p[2] - end[2]];
            let along = (d[0] + d[1] - d[2]) * s;
            let off = dist(d, [along * s, along * s, -along * s]);
            assert!(along > 0.0 && off < 1e-12, "at {t}: {p:?}");
        }
        let far = at(&longer, hi);
        assert!((dist(far, end) - 2.0).abs() < 1e-12, "{far:?}");
    }

    #[test]
    fn a_natural_extension_keeps_the_ends_curvature() {
        use solidcore::nurbs::knots::Side;
        let c = cv_curve(&WAVE, 3).unwrap();
        let longer = extend_curve(&c, CurveEndAt::Start, 1.5, CurveExtension::Natural).unwrap();
        same_on_unit(&c, &longer, 1e-12);
        let [lo, hi] = domain(&longer);
        assert!(lo < 0.0 && hi == 1.0, "{lo} {hi}");
        // the kernel's stop: within 3 % of the length asked; the measure within MEASURE of
        // the piece's diagonal, at most its length
        let grown = length(&longer, lo, 0.0);
        assert!(
            matches!(grown, Ok(l) if (l - 1.5).abs() <= 0.03 * 1.5 + MEASURE * 1.6),
            "{grown:?}"
        );
        // The start span's polynomial carries on: the point and its first two derivatives at
        // the old start are the same from the extension's side as on the curve.
        let (was, now) = (jet(&c, 0.0, Side::Right), jet(&longer, 0.0, Side::Left));
        for (a, b) in was.iter().zip(&now) {
            let gap = dist([a.x, a.y, a.z], [b.x, b.y, b.z]);
            assert!(gap < 1e-9 * (1.0 + a.length()), "{a:?} and {b:?}");
        }
    }

    #[test]
    fn both_ends_grow_and_the_curve_between_stays() {
        let c = cv_curve(&WAVE, 3).unwrap();
        let longer = extend_curve(&c, CurveEndAt::Both, 1.0, CurveExtension::Linear).unwrap();
        same_on_unit(&c, &longer, 1e-12);
        let [lo, hi] = domain(&longer);
        assert!(lo < 0.0 && hi > 1.0, "{lo} {hi}");
        for (a, b) in [(lo, 0.0), (1.0, hi)] {
            let grown = length(&longer, a, b);
            assert!(
                matches!(grown, Ok(l) if (l - 1.0).abs() < 1e-9),
                "{grown:?}"
            );
        }
        // a rational arc keeps its circle under the extension
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [10.0, 0.0, 0.0, 1.0],
                [10.0 * w, 10.0 * w, 0.0, w],
                [0.0, 10.0, 0.0, 1.0],
            ],
        };
        let more = extend_curve(&arc, CurveEndAt::End, 3.0, CurveExtension::Natural).unwrap();
        assert!(matches!(more, Curve::RationalSpline { .. }));
        same_on_unit(&arc, &more, 1e-12);
        let [_, hi] = domain(&more);
        for i in 0..=20 {
            let p = at(&more, 1.0 + (hi - 1.0) * f64::from(i) / 20.0);
            assert!(
                (dist(p, [0.0; 3]) - 10.0).abs() < 1e-9,
                "{p:?} off the circle"
            );
        }
    }

    #[test]
    fn a_closed_curve_or_a_bad_length_is_not_extended() {
        let c = cv_curve(&WAVE, 3).unwrap();
        for l in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                extend_curve(&c, CurveEndAt::End, l, CurveExtension::Linear),
                Err(Error::Argument),
                "{l}"
            );
        }
        let periodic = crate::curve_fit::closed_cv_curve(&SQUARE, 3).unwrap();
        assert_eq!(
            extend_curve(&periodic, CurveEndAt::End, 1.0, CurveExtension::Natural),
            Err(Error::Argument)
        );
        let mut ring = SQUARE.to_vec();
        ring.push(SQUARE[0]);
        let clamped_ring = cv_curve(&ring, 3).unwrap();
        assert_eq!(
            extend_curve(
                &clamped_ring,
                CurveEndAt::Start,
                1.0,
                CurveExtension::Linear
            ),
            Err(Error::Argument)
        );
        let line = Curve::Line {
            start: [0.0; 3],
            end: [1.0; 3],
        };
        assert_eq!(
            extend_curve(&line, CurveEndAt::End, 1.0, CurveExtension::Linear),
            Err(Error::Argument)
        );
    }

    /// `length_and_midpoint` is `arc_length`, then `point_at_arc_length` at half that length, to
    /// the bit, and `None` where either refuses or the length is not positive.
    #[test]
    fn length_and_midpoint_is_the_two_queries_in_turn() {
        let arc = Curve::Circle {
            frame: solidcore_record::brep::Frame {
                origin: [5.0, 0.0, 2.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let line = Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [40.0, 3.0, 1.0],
        };
        let bits =
            |found: Option<(f64, [f64; 3])>| found.map(|(l, m)| (l.to_bits(), m.map(f64::to_bits)));
        for (curve, interval) in [
            (&arc, Some([0.3, std::f64::consts::PI])),
            (&arc, None),
            (&line, Some([0.0, 1.0])),
        ] {
            let length = arc_length(curve, interval);
            assert!(length.is_ok(), "{length:?}");
            let expected = length.ok().and_then(|l| {
                Some((
                    l,
                    point_at_arc_length(curve, interval, false, l * 0.5)
                        .ok()?
                        .point,
                ))
            });
            let found = length_and_midpoint(curve, interval);
            assert!(found.is_some());
            assert_eq!(bits(found), bits(expected));
        }
        assert_eq!(arc_length(&arc, Some([1.0, 0.5])), Err(Error::Argument));
        assert_eq!(length_and_midpoint(&arc, Some([1.0, 0.5])), None);
        assert_eq!(length_and_midpoint(&line, Some([0.5, 0.5])), None);
    }
}

/// The curves where the tube of `radius` round `curve` meets the one-face `sheet`: a chamfer's
/// two boundaries on the sheet, each lying `radius` from the curve in space. The kernel's pipe of
/// that radius swept along the curve
/// ([`solidcore::sweep::api_brep::create_pipe_sweep`], uncapped), each of its walls intersected
/// with the sheet's surface over the two faces' parameter boxes (the kernel's
/// `Surface::global_surface_intersect`, traced to `tolerance`; a trimmed sheet is met over its
/// whole box), and every curve found measured from the curve
/// ([`solidcore::query::deviation::distance_deviation`] at [`OFFSET_STATIONS`] stations).
///
/// # Errors
/// [`Error::Argument`] for a radius or a tolerance not finite and positive, a radius past the
/// coordinate bound, a traced intersection curve, a curve the record or the kernel's
/// constructors refuse, or a sheet that is not one face with a surface; [`Error::Unsupported`]
/// for a curve whose kernel form runs past its record's range (a line); [`Error::Empty`] when
/// the tube does not meet the sheet; [`Error::OffsetPastTolerance`] for a curve whose measured
/// distance from `curve` strays past `tolerance`; [`Error::Record`] for a curve the record cannot
/// hold; the kernel's refusals otherwise (a radius that reaches the centre of a bend: the pipe's
/// wall would fold through itself); those of [`crate::Body::from_record`].
pub fn tube_on_surface(
    curve: &Curve,
    sheet: &solidcore_record::brep::Brep,
    radius: f64,
    tolerance: f64,
) -> Result<Vec<Curve>> {
    use solidcore::query::deviation::distance_deviation;
    use solidcore::sweep::api_brep::create_pipe_sweep;
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(radius) || !coord_ok(&[radius]) || !positive(tolerance) {
        return Err(Error::Argument);
    }
    if matches!(curve, Curve::SurfaceIntersection { .. })
        || check_curve(curve, &mut Budget::input()).is_err()
    {
        return Err(Error::Argument);
    }
    let range = own_range(curve).ok_or(Error::Argument)?;
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    let (body, _) = crate::Body::from_record(sheet, true)?;
    crate::session::read_body("curve::tube_on_surface", &body, |k, b| {
        let [f] = b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let face = b.face(*f)?;
        // copies, held by no face: the two surfaces belong to different bodies
        let Some(surface) = face.surface.clone() else {
            return Ok(Err(Error::Argument));
        };
        let domain = face.uv_domain;
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let natural = made.curve.natural_interval();
        if natural.min() != made.interval.min() || natural.max() != made.interval.max() {
            return Ok(Err(Error::Unsupported(
                "a curve whose kernel form runs past its record's interval (a line: give it as a spline)",
            )));
        }
        let path = made.curve;
        let pipe = match create_pipe_sweep(k, radius, Some(&path), false) {
            Ok(pipe) => pipe,
            Err(e) => return Ok(Err(crate::error::status(e))),
        };
        let mut found = Vec::new();
        for &wall in pipe.face_list() {
            let wall_face = pipe.face(wall)?;
            let Some(wall_surface) = wall_face.surface.clone() else {
                continue;
            };
            let met = match wall_surface.global_surface_intersect(
                k,
                &wall_face.uv_domain,
                &surface,
                &domain,
                [true, true],
                Some(tolerance),
                None,
            ) {
                Ok(met) => met,
                Err(e) => return Ok(Err(crate::error::status(e))),
            };
            found.extend(met.curves_3d);
        }
        if found.is_empty() {
            return Ok(Err(Error::Empty));
        }
        let mut out = Vec::new();
        for c in &found {
            let measured = distance_deviation(k, c, &path, radius, OFFSET_STATIONS)?;
            if measured.worst > tolerance {
                return Ok(Err(Error::OffsetPastTolerance {
                    tolerance,
                    worst: measured.worst,
                }));
            }
            let held = solidcore::curve::from_parameters::record_of(k, c, &c.natural_interval())?;
            match solidcore_convert::record_curve(held.curve) {
                Ok(r) => out.push(r),
                Err(Invalid(why)) => return Ok(Err(Error::Record(why.to_owned()))),
            }
        }
        Ok(Ok(out))
    })?
}

/// Which side of a planar curve an offset lies on, looking down the plane's normal
/// ([`PlanarOffset::normal`]): left of the curve's direction of travel, or right of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetSide {
    /// To the left: the side `normal x tangent` points to.
    Left,
    /// To the right.
    Right,
}

/// The stations along each piece of an offset at which its distance from the curve is measured
/// ([`offset_planar`]).
pub const OFFSET_STATIONS: usize = 129;

/// A planar curve's offset ([`offset_planar`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PlanarOffset {
    /// The offset's pieces, in order along the curve.
    pub curves: Vec<Curve>,
    /// The normal of the curve's plane the side is read about (the kernel's
    /// [`crate::curve_plane::plane_of`]).
    pub normal: [f64; 3],
    /// The largest difference found, at [`OFFSET_STATIONS`] stations along each piece, between a
    /// station's distance from the curve and the distance asked: measured, not proved between
    /// the stations.
    pub deviation: f64,
}

/// `curve` offset `distance` in its own plane to `side` (the kernel's trimmed offset of a planar
/// curve, `CompositeCurve::create_trimmed_offsets`): each point moved `distance` square to the
/// curve in the plane, where the offset would cross itself (past a bend tighter than the
/// distance) the loops trimmed off, the pieces approximated by splines within `tolerance`. Each
/// piece is then measured ([`solidcore::query::deviation::distance_deviation`] at
/// [`OFFSET_STATIONS`] stations) and the offset refused when a station lies farther than
/// `tolerance` from `distance`. The plane is the one the kernel proves the curve lies in
/// ([`crate::curve_plane::plane_of`]); a line is in no one plane and is refused.
///
/// # Errors
/// [`Error::Argument`] for a distance or a tolerance not finite and positive, a distance past the
/// coordinate bound, a traced intersection curve or a curve the record or the kernel's
/// constructors refuse; [`Error::Unsupported`] for a curve in no one plane;
/// [`Error::Empty`] when no offset is left; [`Error::OffsetPastTolerance`] for an offset whose
/// measured distance strays past `tolerance`; [`Error::Record`] for a piece the record cannot
/// hold; the kernel's refusals otherwise.
pub fn offset_planar(
    curve: &Curve,
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
) -> Result<PlanarOffset> {
    use solidcore::curve::composite_curve::{
        CompositeCurve, OffsetCornerType, OffsetDirection, OffsetParams,
    };
    use solidcore::query::deviation::distance_deviation;
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(distance) || !coord_ok(&[distance]) || !positive(tolerance) {
        return Err(Error::Argument);
    }
    if matches!(curve, Curve::SurfaceIntersection { .. })
        || check_curve(curve, &mut Budget::input()).is_err()
    {
        return Err(Error::Argument);
    }
    let Some(plane) = crate::curve_plane::plane_of(std::slice::from_ref(curve))? else {
        return Err(Error::Unsupported(
            "the curve lies in no one plane: a planar offset needs a curve that spans a plane",
        ));
    };
    let range = own_range(curve).ok_or(Error::Argument)?;
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    let [nx, ny, nz] = plane.normal;
    let direction = match side {
        OffsetSide::Left => OffsetDirection::LeftHandSide,
        OffsetSide::Right => OffsetDirection::RightHandSide,
    };
    let params = OffsetParams {
        xsect_tol_3d: tolerance,
        approx_tol_3d: tolerance,
        plane_normal: Vec3::new(nx, ny, nz),
        corner: OffsetCornerType::FilletCorner,
        trim_results: true,
        offset_distance: distance,
        match_parameterization: false,
    };
    run("curve::offset_planar", |k| {
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let natural = made.curve.natural_interval();
        if natural.min() != made.interval.min() || natural.max() != made.interval.max() {
            return Ok(Err(Error::Unsupported(
                "a curve whose kernel form runs past its record's interval",
            )));
        }
        let source = made.curve;
        let composite = CompositeCurve::with_curves(3, vec![source.clone()], false, None, None)?;
        let pieces = composite.create_trimmed_offsets(k, direction, &params)?;
        if pieces.is_empty() {
            return Ok(Err(Error::Empty));
        }
        let mut worst = 0.0_f64;
        let mut curves = Vec::with_capacity(pieces.len());
        for piece in &pieces {
            let measured = distance_deviation(k, &piece.curve, &source, distance, OFFSET_STATIONS)?;
            worst = worst.max(measured.worst);
            let held = solidcore::curve::from_parameters::record_of(
                k,
                &piece.curve,
                &piece.curve.natural_interval(),
            )?;
            match solidcore_convert::record_curve(held.curve) {
                Ok(c) => curves.push(c),
                Err(Invalid(why)) => return Ok(Err(Error::Record(why.to_owned()))),
            }
        }
        if worst > tolerance {
            return Ok(Err(Error::OffsetPastTolerance { tolerance, worst }));
        }
        Ok(Ok(PlanarOffset {
            curves,
            normal: plane.normal,
            deviation: worst,
        }))
    })?
}

/// A curve offset along a surface ([`offset_on_surface`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceOffset {
    /// The offset: a cubic spline on the curve's own parameters, through the ends of the
    /// geodesics shot from the curve.
    pub curve: Curve,
    /// The largest distance found, at the middle of each span, between the offset and the end
    /// of the geodesic shot from the curve there: measured, not proved.
    pub deviation: f64,
}

/// `curve` (lying on the one-face `sheet`) offset `distance` along the sheet's surface to `side`
/// (left or right of the curve's direction about the surface's own normal, `S_u x S_v`): each
/// point the end of the geodesic of that length leaving the curve square to it, so the band
/// between the curve and its offset has the same width along the surface everywhere (the
/// kernel's [`solidcore::curve::geodesic_offset::geodesic_offset`], its stations doubled until
/// its measured deviation is within `tolerance`). Refused when the measured deviation is still
/// past `tolerance` at the kernel's most stations.
///
/// # Errors
/// [`Error::Argument`] for a distance or a tolerance not finite and positive, a distance past the
/// coordinate bound, a traced intersection curve, a curve the record or the kernel's
/// constructors refuse, or a sheet that is not one face with a surface;
/// [`Error::OffsetPastTolerance`] for an offset whose measured deviation strays past
/// `tolerance`; [`Error::Record`] for an offset the record cannot hold; the kernel's refusals
/// otherwise (a geodesic leaving the surface, a station off it, a singular surface); those of
/// [`crate::Body::from_record`].
pub fn offset_on_surface(
    curve: &Curve,
    sheet: &solidcore_record::brep::Brep,
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
) -> Result<SurfaceOffset> {
    let range = own_range(curve).ok_or(Error::Argument)?;
    offset_on_surface_over(curve, range, sheet, distance, side, tolerance)
}

/// [`offset_on_surface`] of `curve` over `range` of its record parameter only (a part of it: an
/// edge's interval on its curve). The offset's own parameter runs over the same range.
///
/// # Errors
/// As [`offset_on_surface`]; [`Error::Argument`] also for a range that is not an edge interval
/// of the record ([`check_interval`]): not finite and increasing, outside a bounded curve's
/// parameter domain (a polyline's or spline's), or more than one turn of a circle or ellipse. A
/// line's parameter is unbounded.
pub fn offset_on_surface_over(
    curve: &Curve,
    range: [f64; 2],
    sheet: &solidcore_record::brep::Brep,
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
) -> Result<SurfaceOffset> {
    use solidcore::curve::geodesic_offset::{geodesic_offset, Side};
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(distance) || !coord_ok(&[distance]) || !positive(tolerance) {
        return Err(Error::Argument);
    }
    if matches!(curve, Curve::SurfaceIntersection { .. })
        || check_curve(curve, &mut Budget::input()).is_err()
    {
        return Err(Error::Argument);
    }
    if check_interval(&range, curve.natural()).is_err() {
        return Err(Error::Argument);
    }
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    let side = match side {
        OffsetSide::Left => Side::Left,
        OffsetSide::Right => Side::Right,
    };
    let (body, _) = crate::Body::from_record(sheet, true)?;
    crate::session::read_body("curve::offset_on_surface", &body, |k, b| {
        let [f] = b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let face = b.face(*f)?;
        let Some(surface) = face.surface.as_ref() else {
            return Ok(Err(Error::Argument));
        };
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let offset = match geodesic_offset(
            k,
            surface,
            &face.uv_domain,
            &made.curve,
            &made.interval,
            distance,
            side,
            tolerance,
        ) {
            Ok(o) => o,
            // an overrun reads as the kernel's refusal it always was
            Err(e) => return Ok(Err(crate::error::status(e.into_solid_error()))),
        };
        if offset.worst > tolerance {
            return Ok(Err(Error::OffsetPastTolerance {
                tolerance,
                worst: offset.worst,
            }));
        }
        let held = solidcore::curve::from_parameters::record_of(
            k,
            &offset.curve,
            &offset.curve.natural_interval(),
        )?;
        Ok(match solidcore_convert::record_curve(held.curve) {
            Ok(c) => Ok(SurfaceOffset {
                curve: c,
                deviation: offset.worst,
            }),
            Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
        })
    })?
}

/// The ends of [`offset_on_surface_over`]'s offset over `range`, each the end of its own geodesic,
/// settled to a tenth of `tolerance`, with no curve fitted between them: whether the geodesics
/// there stay on the surface, however short the range is. (The offset of a very short range has
/// its stations nearer each other than they are settled, and can read as folding over itself.)
///
/// # Errors
/// As [`offset_on_surface_over`]'s for one station.
pub fn offset_ends_on_surface_over(
    curve: &Curve,
    range: [f64; 2],
    sheet: &solidcore_record::brep::Brep,
    distance: f64,
    side: OffsetSide,
    tolerance: f64,
) -> Result<[[f64; 3]; 2]> {
    use solidcore::curve::geodesic_offset::{geodesic_end, Side};
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(distance) || !coord_ok(&[distance]) || !positive(tolerance) {
        return Err(Error::Argument);
    }
    if matches!(curve, Curve::SurfaceIntersection { .. })
        || check_curve(curve, &mut Budget::input()).is_err()
        || check_interval(&range, curve.natural()).is_err()
    {
        return Err(Error::Argument);
    }
    let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
    let side = match side {
        OffsetSide::Left => Side::Left,
        OffsetSide::Right => Side::Right,
    };
    let (body, _) = crate::Body::from_record(sheet, true)?;
    crate::session::read_body("curve::offset_ends_on_surface", &body, |k, b| {
        let [f] = b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let face = b.face(*f)?;
        let Some(surface) = face.surface.as_ref() else {
            return Ok(Err(Error::Argument));
        };
        let made = match from_parameters(k, &record, range) {
            Ok(made) => made,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let mut ends = [[0.0; 3]; 2];
        for (end, t) in ends
            .iter_mut()
            .zip([made.interval.min(), made.interval.max()])
        {
            match geodesic_end(
                k,
                surface,
                &face.uv_domain,
                &made.curve,
                t,
                distance,
                side,
                tolerance,
            ) {
                Ok((p, _)) => *end = [p.x, p.y, p.z],
                Err(e) => return Ok(Err(crate::error::status(e.into_solid_error()))),
            }
        }
        Ok(Ok(ends))
    })?
}

/// The arc of radius `radius` about `center` along the one-face `sheet`'s surface: every point
/// the end of the geodesic of that length leaving the centre, its direction turning from `from`
/// to `to` (each taken into the tangent plane there) the short way round (the kernel's
/// [`solidcore::curve::geodesic_offset::geodesic_arc`], its stations doubled until its measured
/// deviation is within `tolerance`), as a cubic spline on the angle turned from 0. On a plane the
/// circle's arc. Refused when the measured deviation is still past `tolerance` at the kernel's
/// most stations.
///
/// # Errors
/// [`Error::Argument`] for a radius or a tolerance not finite and positive, a coordinate past the
/// bound, or a sheet that is not one face with a surface; [`Error::OffsetPastTolerance`] for an
/// arc whose measured deviation strays past `tolerance`; [`Error::Record`] for an arc the record
/// cannot hold; the kernel's refusals otherwise (directions with no short way round, a geodesic
/// leaving the surface, a centre off it, a singular surface); those of
/// [`crate::Body::from_record`].
pub fn geodesic_arc_on(
    sheet: &solidcore_record::brep::Brep,
    center: [f64; 3],
    from: [f64; 3],
    to: [f64; 3],
    radius: f64,
    tolerance: f64,
) -> Result<SurfaceOffset> {
    use solidcore::curve::geodesic_offset::geodesic_arc;
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(radius)
        || !positive(tolerance)
        || !coord_ok(&[radius])
        || !coord_ok(&center)
        || !coord_ok(&from)
        || !coord_ok(&to)
    {
        return Err(Error::Argument);
    }
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let (body, _) = crate::Body::from_record(sheet, true)?;
    crate::session::read_body("curve::geodesic_arc", &body, |k, b| {
        let [f] = b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let face = b.face(*f)?;
        let Some(surface) = face.surface.as_ref() else {
            return Ok(Err(Error::Argument));
        };
        let arc = match geodesic_arc(
            k,
            surface,
            &face.uv_domain,
            v(center),
            v(from),
            v(to),
            radius,
            tolerance,
        ) {
            Ok(a) => a,
            Err(e) => return Ok(Err(crate::error::status(e.into_solid_error()))),
        };
        if arc.worst > tolerance {
            return Ok(Err(Error::OffsetPastTolerance {
                tolerance,
                worst: arc.worst,
            }));
        }
        let held = solidcore::curve::from_parameters::record_of(
            k,
            &arc.curve,
            &arc.curve.natural_interval(),
        )?;
        Ok(match solidcore_convert::record_curve(held.curve) {
            Ok(c) => Ok(SurfaceOffset {
                curve: c,
                deviation: arc.worst,
            }),
            Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
        })
    })?
}

/// The geodesic that leaves `from` on the one-face `sheet` toward `toward` (the direction to it
/// taken into the tangent plane at `from`), `length` long or up to the side of the surface it
/// runs out at, as a cubic spline on its own arc length from 0 (the kernel's
/// [`solidcore::curve::geodesic_offset::geodesic_from`]): the parameter of a point of it is how
/// far that point lies from `from` along the sheet. Refused when the measured deviation is still
/// past `tolerance` at the kernel's most stations.
///
/// # Errors
/// As [`geodesic_arc_on`]'s, for a length and points.
pub fn geodesic_toward(
    sheet: &solidcore_record::brep::Brep,
    from: [f64; 3],
    toward: [f64; 3],
    length: f64,
    tolerance: f64,
) -> Result<SurfaceOffset> {
    use solidcore::curve::geodesic_offset::geodesic_from;
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !positive(length)
        || !positive(tolerance)
        || !coord_ok(&[length])
        || !coord_ok(&from)
        || !coord_ok(&toward)
    {
        return Err(Error::Argument);
    }
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let (body, _) = crate::Body::from_record(sheet, true)?;
    crate::session::read_body("curve::geodesic_toward", &body, |k, b| {
        let [f] = b.face_list() else {
            return Ok(Err(Error::Argument));
        };
        let face = b.face(*f)?;
        let Some(surface) = face.surface.as_ref() else {
            return Ok(Err(Error::Argument));
        };
        let line = match geodesic_from(
            k,
            surface,
            &face.uv_domain,
            v(from),
            v(toward) - v(from),
            length,
            tolerance,
        ) {
            Ok(a) => a,
            Err(e) => return Ok(Err(crate::error::status(e.into_solid_error()))),
        };
        if line.worst > tolerance {
            return Ok(Err(Error::OffsetPastTolerance {
                tolerance,
                worst: line.worst,
            }));
        }
        let held = solidcore::curve::from_parameters::record_of(
            k,
            &line.curve,
            &line.curve.natural_interval(),
        )?;
        Ok(match solidcore_convert::record_curve(held.curve) {
            Ok(c) => Ok(SurfaceOffset {
                curve: c,
                deviation: line.worst,
            }),
            Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
        })
    })?
}

/// How a face's boundary turns where one edge meets the next, for rounding an inset of it about
/// the corner: the normal it turns about, the directions square to each edge into the face (each
/// edge's inset leaves its end along these), and the angle between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerTurn {
    /// The unit normal the face's loop turns about (the face lies to its left about it).
    pub normal: [f64; 3],
    /// Unit, square to the incoming edge into the face.
    pub from: [f64; 3],
    /// Unit, square to the outgoing edge into the face.
    pub to: [f64; 3],
    /// Unit, square to `from` and `normal`, the way `from` turns to `to`: at angle t of the turn
    /// the direction is `cos t * from + sin t * toward`.
    pub toward: [f64; 3],
    /// The angle from `from` to `to`, turning right about `normal`, in (0, π].
    pub sweep: f64,
}

/// The turn at a corner where the face turns in (re-entrant), or `None` where it turns out, runs
/// straight on within `smooth` radians, or the inputs are degenerate. `incoming` and `outgoing`
/// are the loop's unit directions into and out of `corner`; `inward` is any point off `corner`
/// on the face's side of the incoming edge (the end of its inset there), which fixes the normal:
/// the face lies to the left of its loop about it. Turning right about it the face turns in.
#[must_use]
pub fn reentrant_corner_turn(
    corner: [f64; 3],
    inward: [f64; 3],
    incoming: [f64; 3],
    outgoing: [f64; 3],
    smooth: f64,
) -> Option<CornerTurn> {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let a = |p: Vec3| [p.x, p.y, p.z];
    let t = solidcore::curve::geodesic_offset::reentrant_corner_turn(
        v(corner),
        v(inward),
        v(incoming),
        v(outgoing),
        smooth,
    )?;
    Some(CornerTurn {
        normal: a(t.normal),
        from: a(t.from),
        to: a(t.to),
        toward: a(t.toward),
        sweep: t.sweep,
    })
}

/// Whether a path running along unit direction `a` and on along unit direction `b` runs
/// straight on within `angle` radians.
#[must_use]
pub fn runs_straight_on(a: [f64; 3], b: [f64; 3], angle: f64) -> bool {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    solidcore::curve::geodesic_offset::runs_straight_on(v(a), v(b), angle)
}

/// Whether two closed curve runs with the same start traverse in the same direction.
/// Equal arc-length stations avoid dependence on knot spacing.
///
/// # Errors
/// As [`samples_at_fractions`].
pub fn closed_runs_forward(a: &Curve, ar: [f64; 2], b: &Curve, br: [f64; 2]) -> Result<bool> {
    let (_, ap) = samples_at_fractions(a, Some(ar), &[0.25, 0.75])?;
    let (_, bp) = samples_at_fractions(b, Some(br), &[0.25])?;
    let (Some(first), Some(last), Some(candidate)) = (ap.first(), ap.last(), bp.first()) else {
        return Err(Error::Argument);
    };
    let first_distance = crate::measure::point_distance(first.point, candidate.point)?;
    let last_distance = crate::measure::point_distance(last.point, candidate.point)?;
    Ok(first_distance.value < last_distance.value)
}

/// Samples only the portion between an edge's vertices, in vertex order.
/// Closed edges retain their supplied interval.
///
/// # Errors
/// As [`closest_point_over`]; also when a vertex is off the curve.
pub fn edge_vertex_samples(
    curve: &Curve,
    range: [f64; 2],
    ends: [[f64; 3]; 2],
    tolerance: f64,
    fractions: &[f64],
) -> Result<Vec<CurveSample>> {
    let a = closest_point_over(curve, range, ends[0], tolerance)?.ok_or(Error::Argument)?;
    let b = closest_point_over(curve, range, ends[1], tolerance)?.ok_or(Error::Argument)?;
    if a.distance > tolerance || b.distance > tolerance {
        return Err(Error::Argument);
    }
    let closed = ends[0] == ends[1];
    let interval = if closed {
        range
    } else {
        [a.parameter.min(b.parameter), a.parameter.max(b.parameter)]
    };
    let (_, mut samples) = samples_at_fractions(curve, Some(interval), fractions)?;
    if !closed && a.parameter > b.parameter {
        samples.reverse();
    }
    Ok(samples)
}

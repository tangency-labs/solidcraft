//! A record curve's proved distance from a face: the kernel's curve/surface gap
//! ([`solidcore::query::curve_surface_gap`]) on a record spline, exposed on [`Body`]
//! ([`Body::curve_face_gap_bound`]) so applications name no kernel type for it, and the gap of a
//! record pcurve from its edge's curve at equal parameters on a record face's surface
//! ([`GapFace::same_parameter_gap`]), for an importer that sets an edge's tolerance before the
//! body exists, as [`state_pcurve_gaps`] does for a record whose pcurves lie off their edges, and
//! for the straight pcurve of an edge along a side of its face ([`GapFace::corner_line`]). Only the
//! conversion and the call: the bound is the kernel's (for a line, the kernel's bound on its end
//! segment plus the kernel's bound on the segment's distance from it).

use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::curve::curve::CurveKind;
use solidcore::curve::from_parameters::{from_parameters, uv_trim_on_edge, zone_tolerance};
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::crv_basic::Curve as NurbCurve;
use solidcore::nurbs::math::{CPoint, NOW};
use solidcore::query::curve_surface_gap::trim_same_parameter_gap_bound_near;
use solidcore::surface::face_surface::{face_surface, FaceSurface};
use solidcore::surface::from_parameters::from_parameters as surface_from_parameters;
use solidcore::SolidError;
use solidcore_record::brep::{
    check_curve, check_curve2, check_interval, check_surface, Brep, Budget, Curve as Record,
    Curve2, Loop, Surface,
};

use crate::body::Body;
use crate::order::{self, Order};
use crate::session::{read_body, run};
use crate::{Error, Result};

/// The gap (mm) below which [`GapFace::holds`] asks for no tighter bound: a hundredth of the
/// zone of the finest tolerance a file states (1e-7 mm is held within 5e-8).
const LINE_GAP_FLOOR: f64 = 5e-10;

/// A record spline or rational spline read as the kernel's curve.
pub struct GapCurve(BSplineCurve);

impl GapCurve {
    /// `curve` as the kernel's curve; `None` for one that is not a spline or rational spline, or
    /// whose knots and points do not make a curve of degree 1 or more.
    #[must_use]
    pub fn new(curve: &Record) -> Option<GapCurve> {
        let (knots, pw): (&[f64], Vec<CPoint>) = match curve {
            Record::Spline { knots, points } => (
                knots,
                points
                    .iter()
                    .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
                    .collect(),
            ),
            Record::RationalSpline { knots, homogeneous } => (
                knots,
                homogeneous
                    .iter()
                    .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
                    .collect(),
            ),
            _ => return None,
        };
        let degree = knots.len().checked_sub(pw.len() + 1).filter(|d| *d >= 1)?;
        let nurb = NurbCurve::new(pw, degree, knots.to_vec()).ok()?;
        Some(GapCurve(BSplineCurve::from_nurb(nurb, 3, false)))
    }
}

impl GapCurve {
    /// A record circle or ellipse over `interval` (its own parameter, radians) as the kernel's
    /// exact rational B-spline, with the interval in that spline's parameter; `None` for any
    /// other record curve or an interval the kernel refuses.
    ///
    /// # Errors
    /// The kernel's.
    pub fn of_conic(curve: &Record, interval: [f64; 2]) -> Result<Option<(GapCurve, [f64; 2])>> {
        if !matches!(curve, Record::Circle { .. } | Record::Ellipse { .. }) {
            return Ok(None);
        }
        let Ok(record) = solidcore_convert::curve(curve) else {
            return Ok(None);
        };
        run("curve_gap::of_conic", |k| {
            let made = match from_parameters(k, &record, interval) {
                Ok(made) => made,
                Err(SolidError::InvalidInput { .. }) => return Ok(None),
                Err(e) => return Err(e),
            };
            let spline = match made.curve.kind() {
                CurveKind::BSpline(b) => b.clone(),
                CurveKind::Ellipse(e) => e.base().clone(),
                _ => return Ok(None),
            };
            Ok(Some((
                GapCurve(spline),
                [made.interval.min(), made.interval.max()],
            )))
        })
    }
}

/// The surface a record face evaluates as (a spline, a NURBS form or a plane), where the kernel
/// takes the record's pcurves as the face's trims: the surface its pcurves' gaps are bounded on
/// ([`GapFace::same_parameter_gap`]), made once for all of them. A face on a NURBS form is made
/// from the form alone: the record pairs it with its label, which evaluates as the form.
///
/// A spline is the kernel's B-spline of the record's numbers
/// ([`solidcore::surface::from_parameters::from_parameters`]), not the analytic surface the
/// kernel's constructor of a record face's surface may take it for
/// ([`solidcore::surface::face_surface::face_surface`]: a rational spline that is an extruded
/// circle is made its cylinder, holding the spline as its form). The record's face is the
/// spline the file wrote, the form the cylinder holds, and the reader's gaps are the spline's,
/// as the sampled gaps it falls back to are; the cylinder evaluates an angle
/// just short of its seam on the seam, up to about 1.05e-7 mm off its form at the default zone
/// tolerance (`query::curve_surface_gap::cone_residual`), which every bound on it carries and
/// no bisection closes below (#17740). A plane is made by that constructor, which scales its
/// parameters as the kernel's plane takes them.
pub struct GapFace(FaceSurface);

impl GapFace {
    /// `surface` with no NURBS form, over `domain` (the face's parameter box in `surface`'s
    /// parameters), as the record's face evaluates; `None` where the kernel does not take the
    /// record's pcurves as the face's trims (an analytic label, whose trims it builds from the
    /// edges in parameters of its own) or refuses the surface or the box
    /// ([`SolidError::InvalidInput`]: a box past a spline's knots, a plane's box of no area).
    ///
    /// # Errors
    /// [`Error::Argument`] for a surface that is not a valid record or a `domain` that is not
    /// finite; the kernel's error otherwise.
    pub fn new(surface: &Surface, domain: [[f64; 2]; 2]) -> Result<Option<GapFace>> {
        check_surface(surface, &mut Budget::input()).map_err(|_| Error::Argument)?;
        if !domain.iter().flatten().all(|x| x.is_finite()) {
            return Err(Error::Argument);
        }
        let label = solidcore_convert::surface(surface).map_err(|_| Error::Argument)?;
        let spline = matches!(
            surface,
            Surface::Spline { .. } | Surface::RationalSpline { .. }
        );
        run("curve_gap::GapFace::new", |k| {
            let made = if spline {
                surface_from_parameters(k, &label, domain).map(|(surface, uv_domain)| FaceSurface {
                    surface,
                    uv_domain,
                    trims: true,
                    scale: [1.0, 1.0],
                })
            } else {
                face_surface(k, &label, None, domain, &[])
            };
            match made {
                Ok(made) if made.trims => Ok(Some(GapFace(made))),
                Ok(_) | Err(SolidError::InvalidInput { .. }) => Ok(None),
                Err(e) => Err(e),
            }
        })
    }

    /// A proved upper bound on how far the image of `pcurve` on the face's surface lies from
    /// `curve` at each equal parameter of `interval`, `sup |C(t) - S(W(t))|`: the distance the
    /// kernel holds a trim to, within its edge's zone
    /// ([`solidcore::query::curve_surface_gap::trim_same_parameter_gap_bound_near`]: at most
    /// `enough`, or within `floor` of a gap past it), with the curve and the pcurve made as the
    /// kernel makes a record edge's curve and its use's trim
    /// ([`solidcore::curve::from_parameters::from_parameters`],
    /// [`solidcore::curve::from_parameters::uv_trim_on_edge`]). `floor`, `enough` and `over`
    /// mean what they mean there: a bound at most `enough` may be any value up to it, and a gap
    /// shown past `over` is `Some(f64::INFINITY)`. `None` where the kernel refuses the curve or
    /// the pcurve ([`SolidError::InvalidInput`]) or has no exact data to bound the pair from (a
    /// surface without an exact net there); `Some(f64::INFINITY)` where it has but does not
    /// enclose the gap.
    ///
    /// # Errors
    /// [`Error::Argument`] for a curve or a pcurve that is not a valid record, an `interval` that
    /// is not increasing or not in the curve's natural range, a `floor` that is not finite and
    /// non-negative, or an `enough` or `over` that is NaN; the kernel's error otherwise (a curve
    /// it does not make, such as a traced intersection; a cancel).
    pub fn same_parameter_gap(
        &self,
        curve: &Record,
        interval: [f64; 2],
        pcurve: &Curve2,
        floor: f64,
        [enough, over]: [f64; 2],
    ) -> Result<Option<f64>> {
        let mut budget = Budget::input();
        check_curve(curve, &mut budget).map_err(|_| Error::Argument)?;
        check_curve2(pcurve, &mut budget).map_err(|_| Error::Argument)?;
        check_interval(&interval, curve.natural()).map_err(|_| Error::Argument)?;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
        if !(interval[0] < interval[1]
            && floor.is_finite()
            && floor >= 0.0
            && !enough.is_nan()
            && !over.is_nan())
        {
            return Err(Error::Argument);
        }
        let record = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
        let trim = solidcore_convert::curve2(pcurve);
        run("curve_gap::GapFace::same_parameter_gap", |k| {
            let edge = match from_parameters(k, &record, interval) {
                Ok(edge) => edge,
                Err(SolidError::InvalidInput { .. }) => return Ok(None),
                Err(e) => return Err(e),
            };
            // A line is bounded as the segment of its points at the interval's ends, plus the
            // kernel's bound on how far the line is from that segment (`Line::segment_gap_over`).
            // The kernel's own data for a line (its NURB over the line's whole extent) carries a
            // slack of its own, about 4.3e-8 mm on a 30 mm seam of a rational cylinder, which
            // kept every bound on a seam above half a 1e-7 mm tolerance and raised it (#17740).
            let (edge, slack) = match edge.curve.kind() {
                CurveKind::Line(line) => {
                    let Some(([p, q], slack)) = line.segment_gap_over(&edge.interval) else {
                        return Ok(None);
                    };
                    let [t0, t1] = [edge.interval.min(), edge.interval.max()];
                    let segment = Record::Spline {
                        knots: vec![t0, t0, t1, t1],
                        points: vec![[p.x, p.y, p.z], [q.x, q.y, q.z]],
                    };
                    let Ok(segment) = solidcore_convert::curve(&segment) else {
                        return Ok(None);
                    };
                    let made = match from_parameters(k, &segment, [t0, t1]) {
                        Ok(made) => made,
                        Err(SolidError::InvalidInput { .. }) => return Ok(None),
                        Err(e) => return Err(e),
                    };
                    (made, slack)
                }
                _ => (edge, 0.0),
            };
            let uv = match uv_trim_on_edge(&trim, interval, &edge.interval, self.0.scale) {
                Ok(uv) => uv,
                Err(SolidError::InvalidInput { .. }) => return Ok(None),
                Err(e) => return Err(e),
            };
            // The segment's gap within `enough - slack` puts the line's within `enough`; past
            // `over + slack`, the line's past `over` (a cutoff that is not finite stays as it is,
            // one below the rounding is 0).
            let shift = |x: f64, up: bool| {
                if slack > 0.0 && x.is_finite() {
                    if up {
                        (Ivl::from(x) + Ivl::from(slack)).hi
                    } else {
                        (Ivl::from(x) - Ivl::from(slack)).lo.max(0.0)
                    }
                } else {
                    x
                }
            };
            let bound = trim_same_parameter_gap_bound_near(
                k,
                &self.0.surface,
                &edge.curve,
                &uv,
                [edge.interval.min(), edge.interval.max()],
                floor,
                [shift(enough, false), shift(over, true)],
            )?;
            Ok(bound.map(|b| {
                if slack > 0.0 {
                    (Ivl::from(b) + Ivl::from(slack)).hi
                } else {
                    b
                }
            }))
        })
    }

    /// The pcurve of an edge `curve` over `interval` that runs along a side of the face's B-spline
    /// from corner to corner: the straight line from `from` to `to`, the side's ends in (u, v) in
    /// the edge's own direction, at the edge's own pace. `None` where that line is not proved within
    /// the zone of `tolerance` of the edge at every parameter ([`Self::same_parameter_gap`],
    /// [`zone_tolerance`]: what the kernel holds a trim to): an edge that is not that side, runs on
    /// it at another pace, or leaves it anywhere between its ends.
    ///
    /// For a face put on a patch made of its own edges (`surface_cvs::convert_faces`), whose sides
    /// are known: the line's points are the corners given, bit for bit, so the face is the patch's
    /// whole box, where a projected end lies off it by the projection's rounding.
    ///
    /// # Errors
    /// Those of [`Self::same_parameter_gap`]; [`Error::Argument`] for a corner not finite or a
    /// `tolerance` that is not positive.
    pub fn corner_line(
        &self,
        curve: &Record,
        interval: [f64; 2],
        [from, to]: [[f64; 2]; 2],
        tolerance: f64,
    ) -> Result<Option<Curve2>> {
        if tolerance.is_nan() || tolerance <= 0.0 {
            return Err(Error::Argument);
        }
        let [t0, t1] = interval;
        let line = Curve2::Spline {
            knots: vec![t0, t0, t1, t1],
            points: vec![from, to],
        };
        let zone = zone_tolerance(tolerance);
        Ok(self.holds(curve, interval, &line, zone)?.then_some(line))
    }

    /// Whether the image of `pcurve` on the face's surface is proved within `within` (mm) of
    /// `curve` at every parameter of `interval` ([`Self::same_parameter_gap`]).
    ///
    /// # Errors
    /// Those of [`Self::same_parameter_gap`].
    pub fn holds(
        &self,
        curve: &Record,
        interval: [f64; 2],
        pcurve: &Curve2,
        within: f64,
    ) -> Result<bool> {
        let gap =
            self.same_parameter_gap(curve, interval, pcurve, LINE_GAP_FLOOR, [within, within])?;
        Ok(gap.is_some_and(|g| g <= within))
    }
}

/// The scale of [`state_pcurve_gaps`]'s proofs, as a fraction of the tolerance an edge holds: the
/// proof does not tighten a bound to less than this above the gap
/// ([`GapFace::same_parameter_gap`]'s `floor`), so a raised tolerance is a little above the gap.
const STATED_GAP_FLOOR: f64 = 1e-2;

/// `b` with each edge whose pcurve, lifted onto its face's surface, lies off the edge's curve past
/// its tolerance given a proved bound of that gap as its tolerance, and each of the edge's two
/// vertices raised to at least that tolerance: a record that states the gaps it has, such as a
/// body an earlier version built and saved with them. The record check
/// ([`crate::record_check::agreement`]) finds such an edge: it looks at the start, the middle and
/// the end of each use. The bound is over the whole of the edge and over every use of it
/// ([`GapFace::same_parameter_gap`], refined to a hundredth of the edge's tolerance), because the
/// gap can be larger between the places the check looks at. A tolerance is only raised, never
/// lowered (docs/validity-and-tolerances.md §8: a tolerance grows to a bound, never to a sample;
/// §5.1: a vertex holds at least its edges' tolerance).
///
/// `Ok(Some(n))` where the record now agrees with its tolerances: `b` holds them, with `n` edges
/// raised (0 where it agreed already). `Ok(None)`, with `b` as it was, where it cannot be made to:
/// it disagrees in another way (a curve off its vertex, a pcurve on another period, a loop that
/// runs the wrong way, a point that does not evaluate); an edge's gap has no proved bound (a face
/// whose trims the kernel builds itself, a gap the kernel does not enclose) or one past `most` mm;
/// a vertex would reach its limit, `LARGE_SMALL_SIZE_RATIO` times the least tolerance the record
/// states (the body's, as the kernel takes it), at which the kernel's check takes a vertex only
/// where it proves its ball clear (`SmBrep` Test #82); or a raised edge is found off again.
///
/// # Errors
/// [`Error::Argument`] for a `most` that is not finite and positive, and for a record the gap's
/// proof does not take ([`GapFace::new`], [`GapFace::same_parameter_gap`]); the kernel's error
/// otherwise (a cancel).
pub fn state_pcurve_gaps(b: &mut Brep, most: f64) -> Result<Option<usize>> {
    use crate::record_check::{agreement, Mismatch, Problem, Record as At};
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if !(most.is_finite() && most > 0.0) {
        return Err(Error::Argument);
    }
    let least = b
        .edges
        .iter()
        .map(|e| e.tolerance)
        .chain(b.vertices.iter().map(|v| v.tolerance))
        .fold(b.tolerance, f64::min);
    // (rounded down: rounding never lets a vertex past it)
    let limit = (Ivl::from(solidcore::geom::tol::LARGE_SMALL_SIZE_RATIO) * Ivl::from(least)).lo;
    let mut stated = b.clone();
    let mut raised = std::collections::BTreeSet::new();
    loop {
        let (face, r#loop, position) = match agreement(&stated) {
            Ok(()) => break,
            Err(Mismatch {
                record:
                    At::Use {
                        face,
                        r#loop,
                        position,
                    },
                problem: Problem::Off { .. },
            }) => (face, r#loop, position),
            Err(_) => return Ok(None),
        };
        let edge = match stated
            .faces
            .get(face as usize)
            .and_then(|f| f.loops.get(r#loop as usize))
        {
            Some(Loop::Edges { edges }) => edges.get(position as usize).map(|u| u.edge as usize),
            _ => None,
        };
        // (an edge already raised holds every gap its bound encloses: one found off again has no
        // tolerance this can give it)
        let Some(edge) = edge.filter(|e| !raised.contains(e)) else {
            return Ok(None);
        };
        let Some(gap) = edge_pcurve_gap(&stated, edge, most)? else {
            return Ok(None);
        };
        let Some(e) = stated.edges.get_mut(edge) else {
            return Ok(None);
        };
        e.tolerance = e.tolerance.max(gap);
        let (tolerance, ends) = (e.tolerance, e.vertices);
        for v in ends {
            let Some(x) = stated.vertices.get_mut(v as usize) else {
                return Ok(None);
            };
            if x.tolerance < tolerance {
                if tolerance >= limit {
                    return Ok(None);
                }
                x.tolerance = tolerance;
            }
        }
        raised.insert(edge);
    }
    *b = stated;
    Ok(Some(raised.len()))
}

/// A proved bound on the gap between edge `edge`'s curve and each of its uses' pcurves lifted
/// onto their faces' surfaces, at equal parameters over the whole edge: the largest of its uses'
/// ([`GapFace::same_parameter_gap`], refined to a hundredth of the edge's tolerance; a use whose
/// gap is within that tolerance may answer any value up to it). `None` where a use's gap is not
/// proved or is past `most` mm.
fn edge_pcurve_gap(b: &Brep, edge: usize, most: f64) -> Result<Option<f64>> {
    let Some(e) = b.edges.get(edge) else {
        return Ok(None);
    };
    let mut largest = 0.0f64;
    for u in &e.uses {
        let Some(f) = b.faces.get(u.face as usize) else {
            return Ok(None);
        };
        let pcurve = match f.loops.get(u.r#loop as usize) {
            Some(Loop::Edges { edges }) => edges.get(u.position as usize).map(|x| &x.pcurve),
            _ => None,
        };
        let Some(pcurve) = pcurve else {
            return Ok(None);
        };
        let Some(face) = GapFace::new(f.parameters(), f.domain)? else {
            return Ok(None);
        };
        let floor = (Ivl::from(STATED_GAP_FLOOR) * Ivl::from(e.tolerance)).lo;
        let bound = face.same_parameter_gap(
            e.parameters(),
            e.interval,
            pcurve,
            floor,
            [e.tolerance, most],
        )?;
        match bound {
            Some(gap) if gap <= most => largest = largest.max(gap),
            _ => return Ok(None),
        }
    }
    Ok(Some(largest))
}

/// Whether each trim of edge `edge` of `b`, lifted onto its face's surface, is proved within the
/// zone of the edge's tolerance ([`zone_tolerance`]) of the edge's curve at every parameter
/// ([`GapFace::holds`]). It is not proved on a face with no trim of the record's to compare with
/// ([`GapFace::new`] is `None`: an analytic label without the NURBS form a valid record gives it, or
/// a surface the kernel refuses).
///
/// # Errors
/// [`Error::Argument`] for an edge, face or trim that is not in `b`; those of [`GapFace::new`] and
/// [`GapFace::holds`].
pub fn edge_trims_hold(b: &Brep, edge: usize) -> Result<bool> {
    let e = b.edges.get(edge).ok_or(Error::Argument)?;
    let zone = zone_tolerance(e.tolerance);
    for u in &e.uses {
        let f = b.faces.get(u.face as usize).ok_or(Error::Argument)?;
        let Some(Loop::Edges { edges }) = f.loops.get(u.r#loop as usize) else {
            return Err(Error::Argument);
        };
        let trim = edges.get(u.position as usize).ok_or(Error::Argument)?;
        let Some(face) = GapFace::new(f.parameters(), f.domain)? else {
            return Ok(false);
        };
        if !face.holds(e.parameters(), e.interval, &trim.pcurve, zone)? {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Body {
    /// A proved upper bound on the distance from `curve` over `interval` to the surface of record
    /// face `face` ([`solidcore::query::curve_surface_gap::curve_closed_face_gap_bound`]: a piece
    /// that ends at the seam of a closed face, or a hair past it, is read on one side of it);
    /// `None` when the kernel does not enclose the gap (a face without a surface or whose surface
    /// is not a NURBS net, an interval past the curve's domain, or a piece the bisection cannot
    /// bound).
    /// `floor` is the scale below which a tighter bound changes nothing. The body is only read.
    ///
    /// # Errors
    /// [`Error::Argument`] for a `face` index past `order.faces`, a non-finite or non-increasing
    /// `interval`, or a `floor` that is not finite and non-negative; the kernel's error (a
    /// dangling face in `order`, unported steps, cancellation or fuel exhaustion).
    pub fn curve_face_gap_bound(
        &self,
        order: &Order,
        face: usize,
        curve: &GapCurve,
        interval: [f64; 2],
        floor: f64,
    ) -> Result<Option<f64>> {
        let f = order::face(order, face)?;
        if !(interval[0].is_finite()
            && interval[1].is_finite()
            && interval[0] < interval[1]
            && floor.is_finite()
            && floor >= 0.0)
        {
            return Err(Error::Argument);
        }
        read_body("curve_face_gap_bound", self, |k, b| {
            solidcore::query::curve_surface_gap::curve_closed_face_gap_bound(
                k, b, f, &curve.0, interval, floor,
            )
        })
    }

    /// A proved upper bound on the distance from `curve` over `interval` to the side of record
    /// face `face`'s domain that the curve runs along
    /// ([`solidcore::query::curve_surface_gap::curve_face_side_gap_bound`]); `None` when the
    /// kernel does not enclose it. `floor` is as
    /// [`curve_face_gap_bound`](Self::curve_face_gap_bound)'s. The body is only read.
    ///
    /// # Errors
    /// As [`curve_face_gap_bound`](Self::curve_face_gap_bound).
    pub fn curve_face_side_gap_bound(
        &self,
        order: &Order,
        face: usize,
        curve: &GapCurve,
        interval: [f64; 2],
        floor: f64,
    ) -> Result<Option<f64>> {
        let f = order::face(order, face)?;
        if !(interval[0].is_finite()
            && interval[1].is_finite()
            && interval[0] < interval[1]
            && floor.is_finite()
            && floor >= 0.0)
        {
            return Err(Error::Argument);
        }
        read_body("curve_face_side_gap_bound", self, |k, b| {
            solidcore::query::curve_surface_gap::curve_face_side_gap_bound(
                k, b, f, &curve.0, interval, floor,
            )
        })
    }
}

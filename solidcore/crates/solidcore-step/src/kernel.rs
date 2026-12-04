//! The kernel's evaluation and exact NURBS forms (`solidcore::eval`) over the record's curves and
//! surfaces: each call converts its records through `solidcore-convert`, calls the kernel, and
//! converts what it returns back. The reader holds records; the kernel computes.

use crate::assembly::MAX_VERTEX_GAP;
use crate::vec::Vec3Geom as _;
use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::eval as k;
use solidcore_convert as c;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Curve2, Frame, Surface};

pub(crate) use solidcore::eval::uv::{Starts, unwrap};

/// Why a record cannot be evaluated: it does not convert (too deep), or the kernel refuses it.
pub(crate) type Error = String;

/// The kernel's geometric radial order of the faces leaving an edge. Record uses
/// are returned as a permutation, with their side flags unchanged.
pub(crate) fn radial_order(curve: &Curve, interval: [f64; 2], faces: &[(&Surface, &Curve2, bool)]) -> Result<Vec<usize>, Error> {
    let curve = c::curve(curve).map_err(|e| e.to_string())?;
    let converted = faces
        .iter()
        .map(|&(surface, pcurve, forward)| Ok((c::surface(surface).map_err(|e| e.to_string())?, c::curve2(pcurve), forward)))
        .collect::<Result<Vec<_>, Error>>()?;
    let faces: Vec<_> = converted.iter().map(|(surface, pcurve, forward)| k::pcurve::RadialFace { surface, pcurve, forward: *forward }).collect();
    k::pcurve::radial_order(&curve, interval, &faces).map_err(|e| e.to_string())
}

/// Whether `curve`'s length over `interval`, its ends and knots as given, is proved at most
/// `limit` ([`solidcore::curve::curve::Curve::proved_length_at_most`], settled rather than
/// narrowed, within `most` pieces): `Some(true)` where it is, `Some(false)` where it is proved
/// more, `None` where the kernel does not enclose that curve's kind, cannot make the curve, or
/// settles neither within `most`.
pub(crate) fn curve_length_at_most(curve: &Curve, interval: [f64; 2], limit: f64, most: usize) -> Result<Option<bool>, Error> {
    // A line record with one point is that point: its length is 0, while the kernel's line
    // constructor takes only a direction, which this one has none of.
    if matches!(curve, Curve::Line { start, end } if start == end) {
        return Ok(Some(0.0 <= limit));
    }
    let kernel = solidcore::kernel::Kernel::default();
    let Ok(record) = c::curve(curve) else { return Ok(None) };
    let Ok(made) = solidcore::curve::from_parameters::from_parameters(&kernel, &record, interval) else { return Ok(None) };
    match made.curve.proved_length_at_most(&kernel, &made.interval, limit, most) {
        Ok(settled) => Ok(settled),
        Err(_) => Ok(None),
    }
}

/// Whether every point of `a` over `a_on` lies within `tol` of `b` over `b_on`, and every point
/// of `b` within `tol` of `a` ([`solidcore::curve::curve::Curve::proved_together`], a whole-span
/// enclosure, never samples): `None` where the kernel cannot prove it, or make a curve.
pub(crate) fn curves_within(a: &Curve, a_on: [f64; 2], b: &Curve, b_on: [f64; 2], tol: f64) -> Result<Option<bool>, Error> {
    let kernel = solidcore::kernel::Kernel::default();
    let (Ok(a), Ok(b)) = (c::curve(a), c::curve(b)) else { return Ok(None) };
    let (Ok(a), Ok(b)) = (
        solidcore::curve::from_parameters::from_parameters(&kernel, &a, a_on),
        solidcore::curve::from_parameters::from_parameters(&kernel, &b, b_on),
    ) else {
        return Ok(None);
    };
    a.curve.proved_together(&kernel, &a.interval, &b.curve, &b.interval, tol, &[]).map(Some).map_err(|e| e.to_string())
}

/// The range of an edge projected onto an axis. Project the kernel's certified control hull
/// with each point's coordinate error, or project its certified box if it has no piece hull.
pub(crate) fn curve_axis_range(curve: &Curve, interval: [f64; 2], origin: Vec3, axis: Vec3) -> Option<Ivl> {
    let kernel = solidcore::kernel::Kernel::default();
    let made = solidcore::curve::from_parameters::from_parameters(&kernel, &c::curve(curve).ok()?, interval).ok()?;
    let project = |[x, y, z]: [Ivl; 3]| {
        (x - Ivl::from(origin.x)) * Ivl::from(axis.x) + (y - Ivl::from(origin.y)) * Ivl::from(axis.y) + (z - Ivl::from(origin.z)) * Ivl::from(axis.z)
    };
    let range = if let Some(points) = made.curve.piece_hull_points(&made.interval) {
        points
            .into_iter()
            .map(|(point, error)| {
                let slack = Ivl::new(-error, error);
                project([Ivl::from(point.x) + slack, Ivl::from(point.y) + slack, Ivl::from(point.z) + slack])
            })
            .reduce(Ivl::hull)?
    } else {
        let bounds = made.curve.certified_bounding_box(&kernel, &made.interval).ok()??;
        let (lo, hi) = (bounds.min(), bounds.max());
        project([Ivl::new(lo.x, hi.x), Ivl::new(lo.y, hi.y), Ivl::new(lo.z, hi.z)])
    };
    range.is_finite().then_some(range)
}

/// A record curve over an interval of its parameter, made the kernel's once to drop points onto
/// ([`Self::nearest`]).
pub(crate) struct CurveNearest {
    kernel: solidcore::kernel::Kernel,
    record: k::Curve,
    interval: [f64; 2],
    made: solidcore::curve::from_parameters::EdgeCurve,
}

impl CurveNearest {
    /// `curve` over `interval` as the kernel's ([`solidcore::curve::from_parameters::from_parameters`]):
    /// `None` where it does not convert or the kernel cannot make it.
    pub(crate) fn new(curve: &Curve, interval: [f64; 2]) -> Option<Self> {
        let kernel = solidcore::kernel::Kernel::default();
        let record = c::curve(curve).ok()?;
        let made = solidcore::curve::from_parameters::from_parameters(&kernel, &record, interval).ok()?;
        Some(CurveNearest { kernel, record, interval, made })
    }

    /// The record parameter in the interval of the point nearest `p`, and how far it lies: the
    /// kernel's global minimising drop of `p` onto the curve
    /// ([`solidcore::curve::curve::Curve::drop_point`], no guess, no end snapping, `tol` its
    /// distance tolerance) and its parameter as the record's
    /// ([`solidcore::curve::from_parameters::record_parameter`]: radians on a circle or ellipse).
    /// `None` where the drop fails or finds no point.
    pub(crate) fn nearest(&self, p: Vec3, tol: f64) -> Option<(f64, f64)> {
        use solidcore::geom::global_solver::SolverOperation;
        let (k, curve) = (&self.kernel, &self.made.curve);
        let dropped = curve.drop_point(k, &self.made.interval, c::vec3(p), None, tol, None, SolverOperation::Minimize).ok()?;
        if !dropped.success {
            return None;
        }
        let at = curve.evaluate_point(k, dropped.parameter).ok()?;
        let s = solidcore::curve::from_parameters::record_parameter(&self.record, self.interval, dropped.parameter, at);
        Some((s, dropped.distance))
    }
}

/// A curve record ready to evaluate.
pub(crate) struct CurveEval(k::CurveEval);

impl CurveEval {
    pub(crate) fn new(curve: &Curve) -> Result<Self, Error> {
        let curve = c::curve(curve).map_err(|e| e.to_string())?;
        k::CurveEval::new(&curve).map(CurveEval).map_err(|e| e.to_string())
    }
    pub(crate) fn point(&self, t: f64) -> Option<Vec3> {
        self.0.point(t).map(c::record_vec3)
    }
    /// The point and first derivative at `t`; `None` for a traced intersection.
    pub(crate) fn derivs(&self, t: f64) -> Option<(Vec3, Vec3)> {
        self.0.derivs(t).map(|(p, d)| (c::record_vec3(p), c::record_vec3(d)))
    }
}

/// Where a piece `on` of `curve`, its angle about the axis through `origin` (from unit `x`
/// towards unit `y`) monotone and under half a turn, reaches angle `theta`
/// ([`k::ruling::angle_crossing`]): `(true, point, parameter)` where it does, else `(false, the
/// end nearer in angle, its parameter)`. `None` where the curve can't be evaluated.
pub(crate) fn angle_crossing(curve: &CurveEval, origin: Vec3, x: Vec3, y: Vec3, on: [f64; 2], theta: f64) -> Option<(bool, Vec3, f64)> {
    use k::ruling::AngleCrossing as A;
    Some(match k::ruling::angle_crossing(&curve.0, c::vec3(origin), c::vec3(x), c::vec3(y), on, theta)? {
        A::At { point, t } => (true, c::record_vec3(point), t),
        A::Nearer { point, t } => (false, c::record_vec3(point), t),
    })
}

/// The unit axis along `z` and the unit direction of `v`'s component square to it: a record
/// frame's two axes, unit and square to rounding as the record's check asks (the kernel's STEP
/// frame, [`solidcore::Vec3::make_unit_ortho_vectors`]). `None` where `z` has no length or `v`
/// lies along it, where the kernel would take an arbitrary direction instead.
pub(crate) fn square_frame(z: Vec3, v: Vec3) -> Option<(Vec3, Vec3)> {
    let (z, v) = (c::vec3(z), c::vec3(v));
    let unit = z.unitize().ok()?;
    if unit.cross(v).length_squared() <= solidcore::math::EFF_ZERO_SQ {
        return None;
    }
    let [axis, x, _] = z.make_unit_ortho_vectors(Some(v)).ok()?;
    Some((c::record_vec3(axis), c::record_vec3(x)))
}

/// A closed spline or polyline with its seam moved to `start`, exactly.
pub(crate) fn restart_curve(curve: &Curve, start: f64) -> Result<Curve, Error> {
    let curve = c::curve(curve).map_err(|e| e.to_string())?;
    let restarted = k::pcurve::restart_curve(&curve, start).map_err(|e| match e {
        solidcore::SolidError::InvalidInput { reason, .. }
        | solidcore::SolidError::Unsupported { reason, .. }
        | solidcore::SolidError::PortInvariant { reason, .. } => reason.to_string(),
        other => other.to_string(),
    })?;
    // Knot insertion can add control points. Count them on the kernel curve, before the record
    // conversion, which would only report the degree or the size.
    let count = match &restarted {
        k::Curve::Spline { points, .. } => points.len(),
        k::Curve::RationalSpline { homogeneous, .. } => homogeneous.len(),
        _ => 0,
    };
    if count > crate::assembly::MAX_SPLINE_POINTS {
        return Err(format!("a B-spline with {count} control points"));
    }
    c::record_curve(restarted).map_err(|e| e.to_string())
}

/// A surface record ready to evaluate.
pub(crate) struct SurfaceEval(k::SurfaceEval);

impl SurfaceEval {
    pub(crate) fn new(surface: &Surface) -> Result<Self, Error> {
        let surface = c::surface(surface).map_err(|e| e.to_string())?;
        k::SurfaceEval::new(&surface).map(SurfaceEval).map_err(|e| e.to_string())
    }
    pub(crate) fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.0.point(uv).map(c::record_vec3)
    }
    pub(crate) fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.derivs(u, v).map(|(p, su, sv)| (c::record_vec3(p), c::record_vec3(su), c::record_vec3(sv)))
    }
    pub(crate) fn domain(&self) -> k::Domain {
        self.0.domain()
    }
    pub(crate) fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        self.0.project(c::vec3(p), near, accept)
    }
    pub(crate) fn project_with(&self, starts: &Starts, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        self.0.project_with(starts, c::vec3(p), near, accept)
    }
    /// Whether `uv` is at a pole along each direction, or within `reach` mm of one
    /// ([`k::SurfaceEval::pole_within`]); refused where that cannot be decided.
    pub(crate) fn pole_within(&self, uv: [f64; 2], reach: f64) -> Result<[bool; 2], String> {
        self.0.pole_within(uv, reach).map_err(|e| e.to_string())
    }
    /// [`Self::pole_within`], a point off a spline's knot range not certified a pole read as no
    /// pole ([`k::SurfaceEval::pole_if_certified`]), as the record check reads it.
    pub(crate) fn pole_if_certified(&self, uv: [f64; 2], reach: f64) -> Result<[bool; 2], String> {
        self.0.pole_if_certified(uv, reach).map_err(|e| e.to_string())
    }
    /// Whether the piece of the iso-line along `d` through `uv` over the `d` parameters `range`
    /// lies within `reach` mm of `centre`, certified ([`k::SurfaceEval::iso_within`]); refused
    /// where that cannot be decided.
    pub(crate) fn iso_within(&self, uv: [f64; 2], d: usize, range: (f64, f64), centre: Vec3, reach: f64) -> Result<bool, String> {
        self.0.iso_within(uv, d, range, c::vec3(centre), reach).map_err(|e| e.to_string())
    }
    /// Like [`Self::iso_within`], distinguishing a proved excursion from an open decision.
    pub(crate) fn iso_reach(&self, uv: [f64; 2], d: usize, range: (f64, f64), centre: Vec3, reach: f64) -> Result<Option<bool>, k::EvalError> {
        self.0.iso_reach(uv, d, range, c::vec3(centre), reach)
    }
    /// A certified bound on how far the surface moves when a point of the strip `along` x `across`
    /// moves along `d` by at most `o` within it ([`k::SurfaceEval::strip_shift_bound`]), rounded up;
    /// refused for a surface that is not a spline and where no bound is decided.
    pub(crate) fn strip_shift_bound(&self, d: usize, along: [f64; 2], across: [f64; 2], o: f64) -> Result<f64, String> {
        self.0.strip_shift_bound(d, along, across, o).map_err(|e| e.to_string())
    }
    /// `pc` with its control points put on the knot range and a certified bound on how far that
    /// moves the surface under it; `None` when it is on the range, refused where the move is past
    /// `tolerance` or not bounded ([`k::SurfaceEval::pcurve_onto_knots`]).
    pub(crate) fn pcurve_onto_knots(&self, pc: &Curve2, tolerance: f64) -> Result<Option<(Curve2, f64)>, String> {
        let moved = self.0.pcurve_onto_knots(&c::curve2(pc), tolerance).map_err(|e| e.to_string())?;
        Ok(moved.map(|m| (c::record_curve2(m.pcurve), m.displacement)))
    }
}

/// Most control points in one direction of a net the orientation check takes without a bound
/// on its work: the largest a record held before the cap rose to
/// [`solidcore_record::brep::MAX_SPLINE_CONTROLS`]. A shell with a bigger net (a face's
/// surface, an edge's curve or a pcurve) is checked within [`BIG_NET_SIGN_CELLS`].
const SMALL_NET: usize = 4_096;

/// Most enclosure cells the volume sign of a shell with a net past [`SMALL_NET`] may evaluate.
///
/// The enclosure takes one starting cell for each polynomial piece of each pcurve (cut where it
/// crosses a knot line of its surface), and one for each piece of the gap along each edge, and
/// evaluates every one before it refines any. A block whose top is one B-spline of 4,400 x 2
/// control points starts with 27,000 cells, some 55 µs each (a `ci` build): 1.5 s, the
/// import's other work taking as long again; one real assembly's four such faces took 1,300 s.
/// A shell is decided within about a second, its estimate ([`sign_cells_estimate`]) past the
/// cells refused before any is evaluated.
const BIG_NET_SIGN_CELLS: usize = 1 << 14;

/// Control points of a curve in one direction (0 for a curve that is not a spline).
fn curve_controls(curve: &Curve) -> usize {
    match curve {
        Curve::Spline { points, .. } => points.len(),
        Curve::RationalSpline { homogeneous, .. } => homogeneous.len(),
        _ => 0,
    }
}

/// Control points of a pcurve.
fn pcurve_controls(curve: &Curve2) -> usize {
    match curve {
        Curve2::Spline { points, .. } => points.len(),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous.len(),
    }
}

/// The most control points of a surface in either direction (0 for one that is not a spline).
fn surface_controls(surface: &Surface) -> usize {
    match surface {
        Surface::Spline { points, .. } => points.len().max(points.first().map_or(0, Vec::len)),
        Surface::RationalSpline { homogeneous, .. } => homogeneous.len().max(homogeneous.first().map_or(0, Vec::len)),
        _ => 0,
    }
}

/// Whether `shell` of `record` holds a net past [`SMALL_NET`] controls in one direction, and
/// about the starting cells of its volume enclosure, which has one cell for each piece of each
/// pcurve and one for each piece of each edge's gap: for each edge use, the controls of its
/// pcurve or its edge's curve, whichever has more, and half its edge's (26,400 for the block of
/// 4,400 x 2 whose enclosure starts with 27,371).
pub(crate) fn sign_cells_estimate(record: &solidcore_record::brep::Brep, shell: usize) -> (bool, usize) {
    use solidcore_record::brep::{Loop, Shell};
    let Some(Shell::Faces { faces, .. }) = record.shells.get(shell) else {
        return (false, 0);
    };
    let (mut big, mut cells) = (false, 0usize);
    for side in faces {
        let Some(face) = record.faces.get(side.face as usize) else { continue };
        big |= surface_controls(&face.surface) > SMALL_NET || face.nurbs.as_ref().is_some_and(|n| surface_controls(n) > SMALL_NET);
        for lp in &face.loops {
            let Loop::Edges { edges } = lp else { continue };
            for used in edges {
                let n = pcurve_controls(&used.pcurve);
                let curve = record
                    .edges
                    .get(used.edge as usize)
                    .map_or(0, |edge| curve_controls(&edge.curve).max(edge.nurbs.as_ref().map_or(0, curve_controls)));
                big |= n.max(curve) > SMALL_NET;
                // the use's pieces (its pcurve as the kernel makes it has the edge's), and half
                // the edge's gap: its two uses share it
                cells = cells.saturating_add(n.max(curve)).saturating_add(curve / 2);
            }
        }
    }
    (big, cells)
}

/// The curve where surfaces `a` and `b` meet, from `from` to `to` (two points within `reach` of
/// both): the kernel's intersection traced through those two points
/// ([`solidcore::surface::surface::Surface::point_based_surface_intersect`], at `tol`, from
/// `from` towards `to`), as a record curve and its interval. Each surface is made over a box of
/// its parameters round the two points' ([`trace_box`]), so the trace has room to reach `to`.
///
/// The trace sets out from `from` along `start` where given, else towards `to` (the chord):
/// where the surfaces meet in a closed curve, both of its arcs join the two points, and `start`
/// says which is meant.
///
/// A point is looked for on each surface as far off it as a vertex's tolerance may cover
/// ([`MAX_VERTEX_GAP`]): a vertex may lie off a face's surface by more than the file states (a
/// spline surface written a little above the corners of the face it meets). Where the trace
/// fails and one surface is a spline that ends at the two points, a side of its patch through
/// both (within `reach`) that the other surface passes within [`MAX_VERTEX_GAP`] of all along
/// is the curve ([`boundary_between`]): such a spline meets the other surface nowhere, only
/// passes within the gap of it along the edge. The caller's measure of the curve's ends against
/// its vertices gives them their tolerance for any gap, and the edge's pcurves its own, as for
/// an edge whose curve the file gives.
///
/// `Ok(Err(why))` where the surfaces do not meet along the way: a point farther than
/// [`MAX_VERTEX_GAP`] from a surface, a trace that fails, stops or strays (its ends more than
/// `reach` from the two points), or a curve farther than `tol` from either surface by the
/// kernel's own measure, and no side of a spline is the edge. The curve may run from `to` to
/// `from`: the caller reads its ends.
pub(crate) fn intersection_between(
    a: &Surface,
    b: &Surface,
    from: Vec3,
    to: Vec3,
    start: Option<Vec3>,
    tol: f64,
    reach: f64,
) -> Result<Result<(Curve, [f64; 2]), String>, Error> {
    use solidcore::surface::face_evaluation::{face_domain, nearest};
    use solidcore::surface::face_surface::{FaceSurface, face_surface};
    use solidcore::{Point2, Point3};
    let kernel = solidcore::kernel::Kernel::default();
    let (p, q) = (c::vec3(from), c::vec3(to));
    let mut faces = Vec::new();
    let mut ends = Vec::new();
    for s in [a, b] {
        let record = c::surface(s).map_err(|e| e.to_string())?;
        let eval = k::SurfaceEval::new(&record).map_err(|e| e.to_string())?;
        let (Some(uv_p), Some(mut uv_q)) = (eval.project(p, None, MAX_VERTEX_GAP), eval.project(q, None, MAX_VERTEX_GAP)) else {
            return Ok(Err(format!("a vertex lies more than {MAX_VERTEX_GAP:e} mm off a face's surface")));
        };
        // `uv_q` on the period nearest `uv_p`, so the box between them is the short way round;
        // with a `start`, on the period that way along each periodic parameter, so the box holds
        // the arc the trace sets out on.
        let way = start.and_then(|d| uv_direction(&eval, uv_p, c::vec3(d)));
        for (i, t) in eval.domain().period.into_iter().enumerate() {
            if let (Some(t), Some(a), Some(b)) = (t.filter(|t| *t > 0.0), uv_p.get(i).copied(), uv_q.get_mut(i)) {
                *b -= t * ((*b - a) / t).round();
                match way.and_then(|w| w.get(i).copied()) {
                    Some(w) if w > 0.0 && *b < a => *b += t,
                    Some(w) if w < 0.0 && *b > a => *b -= t,
                    _ => {}
                }
            }
        }
        let Some(domain) = trace_box(s, &eval, uv_p, uv_q, p.distance(q)) else {
            return Ok(Err("a face's surface has no parameter box round the vertices".into()));
        };
        let face = face_surface(&kernel, &record, None, domain, &[]).map_err(|e| e.to_string())?;
        // The face's own parameters run over its box as the record's run over `domain` (a
        // cylinder's height from the box's foot, a plane's along its axes made unit): each
        // point's record parameters, carried across, seed its nearest point on the face.
        let own = face_domain(&face);
        let carry = |uv: [f64; 2]| -> [f64; 2] {
            let mut out = uv;
            for ((o, [d0, d1]), [f0, f1]) in out.iter_mut().zip(domain).zip(own) {
                *o = f0 + (*o - d0) * ((f1 - f0) / (d1 - d0));
            }
            out
        };
        let mut uvs = [solidcore::Point2::new(0.0, 0.0); 2];
        for (uv, (point, guess)) in uvs.iter_mut().zip([(p, carry(uv_p)), (q, carry(uv_q))]) {
            let n = match nearest(&kernel, &face, point, guess) {
                Ok(n) => n,
                Err(e) => return Ok(Err(format!("a vertex's nearest point on a face's surface: {e}"))),
            };
            if !(n.distance <= MAX_VERTEX_GAP) {
                return Ok(Err(format!("a vertex lies {:e} mm off a face's surface", n.distance)));
            }
            *uv = solidcore::Point2::new(face.scale[0] * n.uv[0], face.scale[1] * n.uv[1]);
        }
        faces.push(face);
        ends.push(uvs);
    }
    let ([fa, fb], [ea, eb]) = (faces.as_slice(), ends.as_slice()) else { return Err("two surfaces".into()) };
    // The kernel's trace from `p` to `q` on faces `fa` and `fb` (their parameters there `ea`
    // and `eb`, on both surfaces within `tol`), and its checks.
    let trace = |fa: &FaceSurface,
                 fb: &FaceSurface,
                 ea: &[Point2; 2],
                 eb: &[Point2; 2],
                 p: Point3,
                 q: Point3|
     -> Result<Result<(Curve, [f64; 2]), String>, Error> {
        let traced = fa.surface.point_based_surface_intersect(
            &kernel,
            &fa.uv_domain,
            &fb.surface,
            &fb.uv_domain,
            ea,
            eb,
            [false, false],
            [Some(start.map_or(q - p, c::vec3)), None],
            Some(tol),
            None,
        );
        let traced = match traced {
            Ok(t) => t,
            Err(e) => return Ok(Err(format!("the trace: {e}"))),
        };
        let (Some(curve), Some(deviation)) = (traced.curve_3d, traced.deviation) else {
            return Ok(Err("the trace found no single curve".into()));
        };
        if !(deviation <= tol) {
            return Ok(Err(format!("the traced curve lies {deviation:e} mm off the surfaces")));
        }
        let interval = curve.natural_interval();
        let (Ok(start), Ok(end)) = (curve.evaluate_point(&kernel, interval.min()), curve.evaluate_point(&kernel, interval.max())) else {
            return Ok(Err("the traced curve's ends".into()));
        };
        let along = start.distance(p) <= reach && end.distance(q) <= reach;
        let against = start.distance(q) <= reach && end.distance(p) <= reach;
        if !(along || against) {
            return Ok(Err(format!("the trace ends {:e} mm from the far vertex", end.distance(q).min(start.distance(q)))));
        }
        let held = solidcore::curve::from_parameters::record_of(&kernel, &curve, &interval).map_err(|e| e.to_string())?;
        // A traced curve is a spline: its record is that spline (a conic's would be its NURBS form).
        let record = c::record_curve(held.nurbs.unwrap_or(held.curve)).map_err(|e| e.to_string())?;
        Ok(Ok((record, held.interval)))
    };
    let first = trace(fa, fb, ea, eb, p, q)?;
    if first.is_ok() {
        return Ok(first);
    }
    // A spline surface may end at the edge a little short of the other surface (a top written
    // a little above the corners of a side whose spline ends at them): the two then meet
    // nowhere, and only pass within the gap of each other along the edge. The edge is then
    // that boundary of the spline.
    Ok([(a, b), (b, a)].into_iter().find_map(|(s, other)| boundary_between(s, other, from, to, reach)).map_or(first, Ok))
}

/// The boundary curve of spline surface `s` that runs through `from` and `to` (each within
/// `reach` of it) and lies within [`MAX_VERTEX_GAP`] of `other` along the way, over the
/// interval between the two, as a curve record: a side of the patch's parameter box whose iso
/// curve is the side's row of control points (as on a patch clamped there, checked along it).
/// `None` where `s` is no spline, or no side is such a curve.
fn boundary_between(s: &Surface, other: &Surface, from: Vec3, to: Vec3, reach: f64) -> Option<(Curve, [f64; 2])> {
    const SAMPLES: usize = 16;
    let eval = SurfaceEval::new(s).ok()?;
    let near = SurfaceEval::new(other).ok()?;
    let [Some((u0, u1)), Some((v0, v1))] = eval.domain().range else { return None };
    // Each side: its curve, the parameter it runs along (0: u, 1: v) and the other's value.
    let sides: Vec<(Curve, usize, f64)> = match s {
        Surface::Spline { u_knots, v_knots, points } => {
            let column = |last: bool| points.iter().map(|row| if last { row.last() } else { row.first() }.copied()).collect::<Option<Vec<_>>>();
            vec![
                (Curve::Spline { knots: v_knots.clone(), points: points.first()?.clone() }, 1, u0),
                (Curve::Spline { knots: v_knots.clone(), points: points.last()?.clone() }, 1, u1),
                (Curve::Spline { knots: u_knots.clone(), points: column(false)? }, 0, v0),
                (Curve::Spline { knots: u_knots.clone(), points: column(true)? }, 0, v1),
            ]
        }
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            let column = |last: bool| homogeneous.iter().map(|row| if last { row.last() } else { row.first() }.copied()).collect::<Option<Vec<_>>>();
            vec![
                (Curve::RationalSpline { knots: v_knots.clone(), homogeneous: homogeneous.first()?.clone() }, 1, u0),
                (Curve::RationalSpline { knots: v_knots.clone(), homogeneous: homogeneous.last()?.clone() }, 1, u1),
                (Curve::RationalSpline { knots: u_knots.clone(), homogeneous: column(false)? }, 0, v0),
                (Curve::RationalSpline { knots: u_knots.clone(), homogeneous: column(true)? }, 0, v1),
            ]
        }
        _ => return None,
    };
    let [tp, tq] = [from, to].map(|x| eval.project(x, None, reach).map(|[u, v]| (u, v)));
    let (tp, tq) = (tp?, tq?);
    sides.into_iter().find_map(|(curve, along, fixed)| {
        let at = |(u, v): (f64, f64)| if along == 0 { u } else { v };
        let (t0, t1) = (at(tp), at(tq));
        let (lo, hi) = (t0.min(t1), t0.max(t1));
        if !(lo < hi) {
            return None;
        }
        let ce = CurveEval::new(&curve).ok()?;
        let ends = [(t0, from), (t1, to)].iter().all(|&(t, x)| ce.point(t).is_some_and(|c| c.dist(x) <= reach));
        let along_it = (0..=SAMPLES).all(|i| {
            let t = lo + (hi - lo) * (i as f64 / SAMPLES as f64);
            let uv = if along == 0 { [t, fixed] } else { [fixed, t] };
            match (ce.point(t), eval.point(uv)) {
                (Some(c), Some(on)) => c.dist(on) <= reach && near.project(c, None, MAX_VERTEX_GAP).is_some(),
                _ => false,
            }
        });
        (ends && along_it).then_some((curve, [lo, hi]))
    })
}

/// The step in parameters at `uv` that moves along `d` on the surface (the least-squares
/// solution of `su du + sv dv = d`). `None` where the parameters are singular there.
fn uv_direction(eval: &k::SurfaceEval, uv: [f64; 2], d: solidcore::Vec3) -> Option<[f64; 2]> {
    let (_, su, sv) = eval.derivs(uv[0], uv[1])?;
    let (uu, uv_, vv) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let (du, dv) = (d.dot(su), d.dot(sv));
    let gram = uu * vv - uv_ * uv_;
    if !(gram.abs() > 1e-12 * uu * vv) {
        return None;
    }
    Some([(du * vv - dv * uv_) / gram, (dv * uu - du * uv_) / gram])
}

/// The box of a surface's parameters a trace from `uv_p` to `uv_q` (points `chord` apart, on one
/// period) is made over: a spline's knot box; else the two points' box widened on each side by
/// twice the chord in parameter (the chord over the surface's speed along that parameter at
/// `uv_p`), held to the surface's range, to one period, and for a cone to its side of the apex.
/// `None` where the speed is zero or not finite (a pole) and the range is open.
fn trace_box(s: &Surface, eval: &k::SurfaceEval, uv_p: [f64; 2], uv_q: [f64; 2], chord: f64) -> Option<[[f64; 2]; 2]> {
    let domain = eval.domain();
    if matches!(s, Surface::Spline { .. } | Surface::RationalSpline { .. }) {
        let [Some((u0, u1)), Some((v0, v1))] = domain.range else { return None };
        return Some([[u0, u1], [v0, v1]]);
    }
    let (_, su, sv) = eval.derivs(uv_p[0], uv_p[1])?;
    let speeds = [su.length(), sv.length()];
    let mut out = [[0.0; 2]; 2];
    for i in 0..2 {
        let (a, b) = (*uv_p.get(i)?, *uv_q.get(i)?);
        let period = domain.period.get(i).copied().flatten();
        let speed = *speeds.get(i)?;
        let pad = 2.0 * chord / speed;
        let range = domain.range.get(i).copied().flatten();
        let (mut lo, mut hi) = match (pad.is_finite(), range) {
            (true, _) => (a.min(b) - pad, a.max(b) + pad),
            (false, Some(r)) => r,
            (false, None) => return None,
        };
        if let (Some(t), None) = (period, range) {
            let mid = 0.5 * (lo + hi);
            if hi - lo > t {
                (lo, hi) = (mid - 0.5 * t, mid + 0.5 * t);
            }
        } else if let Some((r0, r1)) = range {
            if period.is_some() && hi - lo > r1 - r0 {
                let mid = 0.5 * (a + b);
                (lo, hi) = (mid - 0.5 * (r1 - r0), mid + 0.5 * (r1 - r0));
            } else if period.is_none() {
                (lo, hi) = (lo.max(r0), hi.min(r1));
            }
        }
        *out.get_mut(i)? = [lo, hi];
    }
    // A cone's box stays on the points' side of its apex: the kernel's cone is one nappe.
    if let Surface::Cone { radius_at_origin, half_angle, .. } = s {
        let apex = -radius_at_origin / solidcore::math::det::tan(*half_angle);
        let [lo, hi] = out.get_mut(1)?;
        if uv_p[1].min(uv_q[1]) >= apex {
            *lo = lo.max(apex);
        } else if uv_p[1].max(uv_q[1]) <= apex {
            *hi = hi.min(apex);
        } else {
            return None;
        }
    }
    (out.iter().all(|[lo, hi]| lo.is_finite() && hi.is_finite() && lo < hi)).then_some(out)
}

/// The sign of one closed shell, certified by the kernel's volume enclosure.
/// No numerical estimate decides a repaired shell's absolute direction.
///
/// A shell holding a net past [`SMALL_NET`] controls is decided within
/// [`BIG_NET_SIGN_CELLS`] cells, and refused ("not certified within its work budget") when its
/// estimate is past them or refinement spends them, as a sign not certified is.
pub(crate) fn shell_volume_positive(record: &solidcore_record::brep::Brep, shell: usize) -> Result<bool, Error> {
    use solidcore::mass::enclosure::{VolumeSign, volume_sign, volume_sign_within_cells};
    use solidcore_record::brep::Region;

    let (big, estimate) = sign_cells_estimate(record, shell);
    if big && estimate > BIG_NET_SIGN_CELLS {
        return Err(over_budget(estimate));
    }
    let mut kernel = solidcore::kernel::Kernel::default();
    if let Some(token) = solidcore_ops::cancel::current() {
        token.check("STEP shell volume").map_err(|e| e.to_string())?;
        kernel.set_cancel_token(token);
    }
    let shell = u32::try_from(shell).map_err(|_| "too many shells".to_string())?;
    let mut single = record.clone();
    single.regions = vec![Region { shells: vec![shell], void: false }, Region { shells: vec![shell], void: false }];
    let single = single.canonical().map_err(|e| e.to_string())?.brep;
    let mut body = c::brep::to_kernel_body(&mut kernel, &single, true).map_err(|e| e.to_string())?;
    let sign = if big {
        volume_sign_within_cells(&kernel, &mut body, BIG_NET_SIGN_CELLS).map_err(|_| over_budget(estimate))?
    } else {
        volume_sign(&kernel, &mut body).map_err(|e| e.to_string())?
    };
    match sign {
        VolumeSign::Positive(_) => Ok(true),
        VolumeSign::Negative(_) => Ok(false),
        VolumeSign::Undecided(e) if big && e.stop == solidcore::mass::enclosure::EnclosureStop::Budget => Err(over_budget(estimate)),
        VolumeSign::Undecided(_) => Err("the repaired shell's volume sign is not certified".into()),
    }
}

/// The refusal of a shell whose volume sign would cost more than [`BIG_NET_SIGN_CELLS`].
fn over_budget(estimate: usize) -> Error {
    format!(
        "the shell's volume sign is not certified within its work budget (a net past {SMALL_NET} control points, some {estimate} enclosure cells)"
    )
}

/// The exact NURBS forms of the analytic kinds ([`k::form`]), over records.
pub(crate) mod form {
    use super::{Curve, Frame, Surface, c, k};

    fn surface_in(s: &Surface) -> Option<k::Surface> {
        c::surface(s).ok()
    }
    fn curve_in(cv: &Curve) -> Option<k::Curve> {
        c::curve(cv).ok()
    }
    fn surface_out(s: k::Surface) -> Option<Surface> {
        c::record_surface(s).ok()
    }
    fn curve_out(cv: k::Curve) -> Option<Curve> {
        c::record_curve(cv).ok()
    }

    pub(crate) fn winds(domain: [[f64; 2]; 2]) -> bool {
        k::form::winds(domain)
    }
    pub(crate) fn wound_surface(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<(Surface, [[f64; 2]; 2])> {
        let (form, d) = k::form::wound_surface(&surface_in(s)?, domain, tolerance)?;
        Some((surface_out(form)?, d))
    }
    pub(crate) use solidcore::eval::form::{MAX_WOUND_QUARTERS, angle, param};

    pub(crate) fn frame_of(s: &Surface) -> Option<Frame> {
        k::form::frame_of(&surface_in(s)?).map(|f| c::record_frame(&f))
    }
    pub(crate) fn turned(s: &Surface, angle: f64) -> Option<Surface> {
        surface_out(k::form::turned(&surface_in(s)?, angle)?)
    }
    pub(crate) fn tube_turned(s: &Surface, angle: f64) -> Option<Surface> {
        surface_out(k::form::tube_turned(&surface_in(s)?, angle)?)
    }
    pub(crate) fn turn_quarters(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<usize> {
        k::form::turn_quarters(&surface_in(s)?, domain, tolerance)
    }
    pub(crate) fn tube_quarters(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<usize> {
        k::form::tube_quarters(&surface_in(s)?, domain, tolerance)
    }
    pub(crate) fn surface_within(s: &Surface, domain: [[f64; 2]; 2], tolerance: f64) -> Option<(Surface, [[f64; 2]; 2])> {
        let (form, d) = k::form::surface_within(&surface_in(s)?, domain, tolerance)?;
        Some((surface_out(form)?, d))
    }
    pub(crate) fn curve(cv: &Curve, interval: [f64; 2]) -> Option<(Curve, [f64; 2])> {
        let (form, i) = k::form::curve(&curve_in(cv)?, interval)?;
        Some((curve_out(form)?, i))
    }
    pub(crate) fn on_frame(cv: &Curve, interval: [f64; 2], frame: &Frame, tol: f64) -> Option<(Curve, [f64; 2])> {
        let (form, i) = k::form::on_frame(&curve_in(cv)?, interval, &c::frame(frame), tol)?;
        Some((curve_out(form)?, i))
    }
    pub(crate) fn tube_on_grid(cv: &Curve, interval: [f64; 2], frame: &Frame, torus: &Surface, tol: f64) -> Option<bool> {
        k::form::tube_on_grid(&curve_in(cv)?, interval, &c::frame(frame), &surface_in(torus)?, tol)
    }
    /// An edge's label, interval and NURBS form on the first of `frames` (or `tori`) it lies on
    /// ([`k::form::edge_on`]).
    pub(crate) fn edge_on<'a>(
        cv: &Curve,
        interval: [f64; 2],
        frames: impl IntoIterator<Item = &'a Frame>,
        tori: &[Surface],
        tol: f64,
    ) -> Option<(Curve, [f64; 2], Option<(Curve, [f64; 2])>)> {
        let frames: Vec<k::Frame> = frames.into_iter().map(c::frame).collect();
        let tori: Vec<k::Surface> = tori.iter().map(surface_in).collect::<Option<_>>()?;
        let (label, i, form) = k::form::edge_on(&curve_in(cv)?, interval, &frames, &tori, tol)?;
        let form = match form {
            Some((f, fi)) => Some((curve_out(f)?, fi)),
            None => None,
        };
        Some((curve_out(label)?, i, form))
    }
    /// The parameter box of a face on `label` over its boundary ([`k::form::extent`]), a boundary
    /// point on a pole where the label is collapsed there within `reach` mm (the face's
    /// tolerance).
    pub(crate) fn extent(label: &Surface, loops: &[Vec<(&Curve, [f64; 2], bool)>], reach: f64) -> Option<[[f64; 2]; 2]> {
        let converted: Vec<Vec<(k::Curve, [f64; 2], bool)>> =
            loops.iter().map(|l| l.iter().map(|(cv, i, f)| Some((curve_in(cv)?, *i, *f))).collect::<Option<_>>()).collect::<Option<_>>()?;
        let borrowed: Vec<Vec<(&k::Curve, [f64; 2], bool)>> = converted.iter().map(|l| l.iter().map(|(cv, i, f)| (cv, *i, *f)).collect()).collect();
        k::form::extent(&surface_in(label)?, &borrowed, reach).ok().flatten()
    }
}

/// Recognise a rational B-spline surface that is exactly an analytic surface (cylinder, cone,
/// sphere, ring torus) or a surface of revolution (`Surface::PlacedRevolution`), returning the
/// recognised surface and whether its natural normal opposes the B-spline's.
///
/// Propagates cancellation, fuel stop, and unported errors from the kernel via the caller's active
/// cancel token.
pub(crate) fn recognise_revolved_bspline(mapped: &Surface) -> Result<Option<(Surface, bool)>, String> {
    let Surface::RationalSpline { u_knots, v_knots, .. } = mapped else {
        return Ok(None);
    };
    let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) = (u_knots.first(), u_knots.last(), v_knots.first(), v_knots.last()) else {
        return Ok(None);
    };
    if !(u0.is_finite() && u1.is_finite() && v0.is_finite() && v1.is_finite() && u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let Ok(ksurf) = c::surface(mapped) else {
        return Ok(None);
    };
    let mut kernel = solidcore::kernel::Kernel::default();
    if let Some(token) = solidcore_ops::cancel::current() {
        token.check("STEP B-spline recognition").map_err(|e| e.to_string())?;
        kernel.set_cancel_token(token);
    }
    let Some((rec, flip)) = (match solidcore::surface::face_surface::recognise_revolved(&kernel, &ksurf, [[u0, u1], [v0, v1]]) {
        Ok(found) => found,
        Err(e @ (solidcore::SolidError::Cancelled { .. } | solidcore::SolidError::OutOfFuel { .. } | solidcore::SolidError::Unported { .. })) => {
            return Err(e.to_string());
        }
        Err(_) => return Ok(None),
    }) else {
        return Ok(None);
    };
    let Ok(rec) = c::record_surface(rec) else {
        return Ok(None);
    };
    Ok(Some((rec, flip)))
}

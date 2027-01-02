//! The kernel's evaluation and exact NURBS forms (`solidcore::eval`) over the record's curves and
//! surfaces: each call converts its records through `solidcore-convert`, calls the kernel, and
//! converts what it returns back. The reader holds records; the kernel computes.

use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::eval as k;
use solidcore_convert as c;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Curve2, Frame, Surface};

pub(crate) use solidcore::eval::uv::{Starts, unwrap};

/// Voids proved wholly outside shell zero. A box separates most misplaced shells without
/// casting rays. Otherwise a clear ray from a shell point proves exterior, and a certified
/// distance bound keeps the entire void clear of the outer boundary. An uncertain bound or
/// ray changes nothing. Surface decompositions for the outer shell are shared by all voids.
pub(crate) fn outside_voids(record: &solidcore_record::brep::Brep) -> Vec<usize> {
    use solidcore::kernel::Kernel;
    use solidcore_record::brep::{Loop, Region, Shell};

    if record.shells.len() < 2 {
        return Vec::new();
    }
    let mut kernel = Kernel::default();
    if let Some(token) = solidcore_ops::cancel::current() {
        kernel.set_cancel_token(token);
    }
    let prepare = |shell: usize| -> Option<Vec<VoidFace>> {
        let Shell::Faces { faces, wires } = record.shells.get(shell)? else { return None };
        if faces.is_empty() || !wires.is_empty() {
            return None;
        }
        faces.iter().map(|f| VoidFace::new(&kernel, record.faces.get(f.face as usize)?)).collect()
    };
    let Some(outer) = prepare(0) else { return Vec::new() };
    let Some(outer_box) = void_shell_box(&outer) else { return Vec::new() };
    let query = std::cell::OnceCell::new();
    let mut outside = Vec::new();
    for shell in 1..record.shells.len() {
        if kernel.check_cancelled("STEP void containment").is_err() {
            break;
        }
        let Some(faces) = prepare(shell) else { continue };
        let Some(bounds) = void_shell_box(&faces) else { continue };
        if void_boxes_apart(outer_box, bounds, record.tolerance) {
            outside.push(shell);
            continue;
        }
        #[cfg(test)]
        counts::count_void_probe();
        // Prepare only when boxes overlap, once for all voids. Only the outer boundary
        // participates in the ray query, never the other voids.
        let Some(query) = query.get_or_init(|| {
            let mut single = record.clone();
            single.regions = vec![Region { shells: vec![0], void: false }, Region { shells: vec![0], void: false }];
            let single = single.canonical().ok()?;
            Some(k::query::Query::new(solidcore_ops::query::kernel_record(&single.brep)))
        }) else {
            continue;
        };
        let Some(Shell::Faces { faces, .. }) = record.shells.get(shell) else { continue };
        let point = faces.iter().find_map(|f| {
            let face = record.faces.get(f.face as usize)?;
            face.loops.iter().find_map(|l| {
                let Loop::Edges { edges } = l else { return None };
                let edge_use = edges.first()?;
                let edge = record.edges.get(edge_use.edge as usize)?;
                let uv = solidcore_ops::pcurve::eval(&edge_use.pcurve, *edge.interval.first()?)?;
                let point = SurfaceEval::new(face.parameters()).ok()?.point(uv)?;
                Some(c::vec3(point))
            })
        });
        let Some(point) = point else { continue };
        let point_array = [point.x, point.y, point.z];
        if !point_array.into_iter().zip(bounds.0.into_iter().zip(bounds.1)).all(|(p, (lo, hi))| lo <= p && p <= hi) {
            continue;
        }
        let escapes = (0..3).any(|axis| {
            [-1.0, 1.0].into_iter().any(|sign| {
                let mut direction = [0.0; 3];
                if let Some(d) = direction.get_mut(axis) {
                    *d = sign;
                }
                query.ray(point, c::vec3(direction.into()), record.tolerance, f64::INFINITY).is_ok_and(|hits| hits.is_empty())
            })
        });
        if !escapes {
            continue;
        }
        // The L1 half-diagonal encloses the box without a square root. The ball is padded
        // by tolerance and by the rounding of its centre/radius, so touching stays uncertain.
        let (lo, hi) = bounds;
        let centre: [f64; 3] = std::array::from_fn(|d| 0.5 * lo.get(d).copied().unwrap_or(0.0) + 0.5 * hi.get(d).copied().unwrap_or(0.0));
        let size = lo.into_iter().chain(hi).fold(1.0_f64, |m, x| m.max(x.abs()));
        let radius = lo.into_iter().zip(hi).zip(centre).map(|((a, b), c)| (c - a).abs().max((b - c).abs())).sum::<f64>()
            + record.tolerance
            + 64.0 * f64::EPSILON * size;
        if !radius.is_finite() {
            continue;
        }
        let clear = outer.iter().all(|face| {
            void_boxes_apart(face.bounds, bounds, record.tolerance)
                || face.patches.distance_lower_bound(Some(&face.domain), c::vec3(centre.into()), radius).is_ok_and(|lower| lower > radius)
        });
        if clear {
            outside.push(shell);
        }
    }
    outside
}

/// One face's certified enclosure, reusable for every void's clearance check.
struct VoidFace {
    patches: solidcore::query::distance_bound::BezierPatches,
    domain: solidcore::geom::extent2d::Extent2d,
    bounds: ([f64; 3], [f64; 3]),
}

impl VoidFace {
    fn new(kernel: &solidcore::kernel::Kernel, face: &solidcore_record::brep::Face) -> Option<Self> {
        use solidcore::query::distance_bound::BezierPatches;
        if matches!(face.surface, Surface::Blend { .. } | Surface::Sweep { .. }) {
            return None;
        }
        // The stored domain and pcurves use the exact form's parameters (a cylinder's
        // quarter parameters, for example), not the analytic label's angles.
        let parameters = c::surface(face.parameters()).ok()?;
        let (surface, domain) = solidcore::surface::from_parameters::from_parameters(kernel, &parameters, face.domain).ok()?;
        let patches = BezierPatches::of(kernel, &surface).ok()?;
        let (pieces, slack) = patches.pieces_about(Some(&domain), c::vec3([0.0; 3].into())).ok()?;
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for piece in pieces {
            let (a, b) = piece.widened_box().ok()?;
            for ((lo, hi), (a, b)) in lo.iter_mut().zip(&mut hi).zip(a.into_iter().zip(b)) {
                *lo = lo.min(a - slack);
                *hi = hi.max(b + slack);
            }
        }
        lo.into_iter().zip(hi).all(|(a, b)| a.is_finite() && b.is_finite() && a <= b).then_some(Self { patches, domain, bounds: (lo, hi) })
    }
}

fn void_shell_box(faces: &[VoidFace]) -> Option<([f64; 3], [f64; 3])> {
    let first = faces.first()?;
    Some(faces.iter().skip(1).fold(first.bounds, |(lo, hi), f| {
        let mut bounds = (lo, hi);
        for ((lo, hi), (a, b)) in bounds.0.iter_mut().zip(&mut bounds.1).zip(f.bounds.0.into_iter().zip(f.bounds.1)) {
            *lo = lo.min(a);
            *hi = hi.max(b);
        }
        bounds
    }))
}

fn void_boxes_apart((al, ah): ([f64; 3], [f64; 3]), (bl, bh): ([f64; 3], [f64; 3]), tolerance: f64) -> bool {
    al.into_iter().zip(ah).zip(bl.into_iter().zip(bh)).any(|((al, ah), (bl, bh))| ah + tolerance < bl || bh + tolerance < al)
}

/// Why a record cannot be evaluated: it does not convert (too deep), or the kernel refuses it.
pub(crate) type Error = String;

/// Certified upper bounds on the distance between a spline record's two boundary curves along u
/// and along v, over the whole of the other parameter, rounding counted
/// ([`solidcore::nurbs::b_spline_surface::BSplineSurface::boundary_gap_bound`], docs/
/// definitions-and-certificates.md §4.2, §4.4): `None` in a direction where the net certifies
/// nothing (a weight not a positive normal number), for a record that is not a spline, is not
/// clamped exactly both ways, or does not make the kernel's surface.
pub(crate) fn boundary_gaps(surface: &Surface) -> [Option<f64>; 2] {
    use solidcore::nurbs::b_spline_surface::SurfParamType;
    use solidcore::surface::surface::SurfaceKind;
    let none = [None; 2];
    let (counts, u_knots, v_knots) = match surface {
        Surface::Spline { u_knots, v_knots, points } => ((points.len(), points.first().map_or(0, Vec::len)), u_knots, v_knots),
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => ((homogeneous.len(), homogeneous.first().map_or(0, Vec::len)), u_knots, v_knots),
        _ => return none,
    };
    // Only a net clamped exactly both ways is the kernel's net as it is (a periodic one would be
    // converted by knot insertion, whose rounding the bound does not count).
    if !(clamped_exactly(u_knots, counts.0) && clamped_exactly(v_knots, counts.1)) {
        return none;
    }
    let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) = (u_knots.first(), u_knots.last(), v_knots.first(), v_knots.last()) else { return none };
    let Ok(record) = c::surface(surface) else { return none };
    let kernel = solidcore::kernel::Kernel::default();
    let Ok((made, _)) = solidcore::surface::from_parameters::from_parameters(&kernel, &record, [[u0, u1], [v0, v1]]) else { return none };
    let SurfaceKind::BSpline(net) = made.kind() else { return none };
    // (an error is a net the bound refuses: it certifies nothing, and the flag stays unknown)
    [SurfParamType::U, SurfParamType::V].map(|d| net.boundary_gap_bound(d).ok().flatten())
}

/// Whether full `knots` over `count` control points start and end with exactly `degree + 1` equal
/// knots (`degree = knots.len() - count - 1`).
fn clamped_exactly(knots: &[f64], count: usize) -> bool {
    let Some(degree) = knots.len().checked_sub(count + 1) else { return false };
    let ends = |k: &[f64]| match (k.first(), k.get(degree), k.get(degree + 1)) {
        (Some(a), Some(b), Some(c)) => a == b && b != c,
        _ => false,
    };
    let reversed: Vec<f64> = knots.iter().rev().copied().collect();
    ends(knots) && ends(&reversed)
}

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

/// Whether every curve of `a` is proved to keep clear of every curve of `b` by more than their
/// reaches together ([`solidcore::curve::curve::Curve::proved_apart`], on enclosing hulls, never
/// samples). Each is a curve, its interval and its reach (how far round it counts as on it).
/// `false` where a pair is not proved, a curve cannot be made, or there are more than
/// [`MAX_APART_PAIRS`] pairs.
pub(crate) fn curves_apart(a: &[(&Curve, [f64; 2], f64)], b: &[(&Curve, [f64; 2], f64)]) -> Result<bool, Error> {
    if a.len().saturating_mul(b.len()) > MAX_APART_PAIRS {
        return Ok(false);
    }
    let mut kernel = solidcore::kernel::Kernel::default();
    if let Some(token) = solidcore_ops::cancel::current() {
        kernel.set_cancel_token(token);
    }
    let made = |curves: &[(&Curve, [f64; 2], f64)]| {
        curves
            .iter()
            .map(|&(curve, on, reach)| Some((solidcore::curve::from_parameters::from_parameters(&kernel, &c::curve(curve).ok()?, on).ok()?, reach)))
            .collect::<Option<Vec<_>>>()
    };
    let (Some(a), Some(b)) = (made(a), made(b)) else { return Ok(false) };
    for (p, p_reach) in &a {
        for (q, q_reach) in &b {
            if !p.curve.proved_apart(&kernel, p.interval, &q.curve, q.interval, p_reach + q_reach).map_err(|e| e.to_string())? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Most pairs of curves [`curves_apart`] looks at.
const MAX_APART_PAIRS: usize = 10_000;

/// All meetings of two bounded curves, in their record parameters: isolated points and both
/// ends of coincident ranges. Uses the kernel's global curve intersector, so two crossings
/// within one projection bracket are both kept. A traced surface intersection has no raw
/// curve constructor; it contributes through the reader's projected crossings instead.
pub(crate) fn curve_meetings(a: &Curve, a_on: [f64; 2], b: &Curve, b_on: [f64; 2], tol: f64) -> Result<Vec<[f64; 2]>, Error> {
    use solidcore::curve::curve::p8::CurveIntersectOptions;
    use solidcore::curve::from_parameters::{from_parameters, record_parameter};
    use solidcore::geom::solution_array::SolutionType;
    use solidcore::surface::surface::p4::NoObject;
    if matches!(a, Curve::SurfaceIntersection { .. }) || matches!(b, Curve::SurfaceIntersection { .. }) {
        return Ok(Vec::new());
    }
    let mut kernel = solidcore::kernel::Kernel::default();
    if let Some(token) = solidcore_ops::cancel::current() {
        kernel.set_cancel_token(token);
    }
    let (a, b) = (c::curve(a).map_err(|e| e.to_string())?, c::curve(b).map_err(|e| e.to_string())?);
    let (ca, cb) = (from_parameters(&kernel, &a, a_on).map_err(|e| e.to_string())?, from_parameters(&kernel, &b, b_on).map_err(|e| e.to_string())?);
    let solutions = ca
        .curve
        .global_curve_intersect(&kernel, &ca.interval, &cb.curve, &cb.interval, tol, &CurveIntersectOptions::<NoObject>::default())
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for s in solutions.as_slice() {
        if !matches!(s.solution_type, SolutionType::SingleValue | SolutionType::PolySingleValue | SolutionType::RangeOfValues) {
            continue;
        }
        let ends = std::iter::once(&s.start).chain((s.solution_type == SolutionType::RangeOfValues).then_some(&s.end));
        for end in ends {
            let (ta, tb) = (end.param(0).map_err(|e| e.to_string())?, end.param(1).map_err(|e| e.to_string())?);
            let (pa, pb) =
                (ca.curve.evaluate_point(&kernel, ta).map_err(|e| e.to_string())?, cb.curve.evaluate_point(&kernel, tb).map_err(|e| e.to_string())?);
            out.push([record_parameter(&a, a_on, ta, pa), record_parameter(&b, b_on, tb, pb)]);
        }
    }
    Ok(out)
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
    /// A certified bound on how far the surface moves when a point of the strip `along` × `across`
    /// moves along `d` by at most `o` within it, on each knot span the strip meets by itself
    /// ([`k::SurfaceEval::piece_shift_bound`]); refused where it is not decided.
    pub(crate) fn piece_shift_bound(&self, d: usize, along: [f64; 2], across: [f64; 2], o: f64) -> Result<f64, String> {
        self.0.piece_shift_bound(d, along, across, o).map_err(|e| e.to_string())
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

/// Most control points in one direction of a net eligible for an uncapped orientation check:
/// the largest a record held before the cap rose to
/// [`solidcore_record::brep::MAX_SPLINE_CONTROLS`]. A shell with a bigger net (a face's
/// surface, an edge's curve or a pcurve) is checked within [`SHELL_SIGN_CELLS`].
const SMALL_NET: usize = 4_096;

/// Most cells in a bounded shell sign check, including both seeding and refinement.
///
/// The enclosure takes one starting cell for each polynomial piece of each pcurve (cut where it
/// crosses a knot line of its surface), and one for each piece of the gap along each edge, and
/// evaluates every one before it refines any. A block whose top is one B-spline of 4,400 x 2
/// control points starts with 27,000 cells, some 55 µs each (a `ci` build): 1.5 s, the
/// import's other work taking as long again; one real assembly's four such faces took 1,300 s.
/// For a shell with a large net, skip the enclosure when the estimate ([`sign_cells_estimate`])
/// exceeds the cap.
const SHELL_SIGN_CELLS: usize = 1 << 14;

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
                    .map_or(0, |edge| curve_controls(&edge.curve).max(edge.nurbs.as_deref().map_or(0, curve_controls)));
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
/// `Ok(Err(why))` where the surfaces do not meet along the way: a point farther than `reach`
/// from a surface, a trace that fails, stops or strays (its ends more than `reach` from the two
/// points), or a curve farther than `tol` from either surface by the kernel's own measure. The
/// curve may run from `to` to `from`: the caller reads its ends.
pub(crate) fn intersection_between(
    a: &Surface,
    b: &Surface,
    from: Vec3,
    to: Vec3,
    tol: f64,
    reach: f64,
) -> Result<Result<(Curve, [f64; 2]), String>, Error> {
    use solidcore::surface::face_evaluation::{face_domain, nearest};
    use solidcore::surface::face_surface::face_surface;
    let kernel = solidcore::kernel::Kernel::default();
    let (p, q) = (c::vec3(from), c::vec3(to));
    let mut faces = Vec::new();
    let mut ends = Vec::new();
    for s in [a, b] {
        let record = c::surface(s).map_err(|e| e.to_string())?;
        let eval = k::SurfaceEval::new(&record).map_err(|e| e.to_string())?;
        let (Some(uv_p), Some(mut uv_q)) = (eval.project(p, None, reach), eval.project(q, None, reach)) else {
            return Ok(Err(format!("a vertex lies more than {reach:e} mm off a face's surface")));
        };
        // `uv_q` on the period nearest `uv_p`, so the box between them is the short way round.
        for (i, t) in eval.domain().period.into_iter().enumerate() {
            if let (Some(t), Some(a), Some(b)) = (t.filter(|t| *t > 0.0), uv_p.get(i).copied(), uv_q.get_mut(i)) {
                *b -= t * ((*b - a) / t).round();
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
            if !(n.distance <= reach) {
                return Ok(Err(format!("a vertex lies {:e} mm off a face's surface", n.distance)));
            }
            *uv = solidcore::Point2::new(face.scale[0] * n.uv[0], face.scale[1] * n.uv[1]);
        }
        faces.push(face);
        ends.push(uvs);
    }
    let ([fa, fb], [ea, eb]) = (faces.as_slice(), ends.as_slice()) else { return Err("two surfaces".into()) };
    let traced = fa.surface.point_based_surface_intersect(
        &kernel,
        &fa.uv_domain,
        &fb.surface,
        &fb.uv_domain,
        ea,
        eb,
        [false, false],
        [Some(q - p), None],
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
}

/// Prove a closed conic from a loop's other edge lies on both analytic supports.
/// The complete turn must satisfy both implicit equations. A nondegenerate closed conic
/// cannot cross a cone's apex, so its centre identifies which nappe the curve is on.
pub(crate) fn closed_conic_on_surfaces(curve: &Curve, turn: [f64; 2], surfaces: [&Surface; 2], ends: [Vec3; 2], reach: f64) -> Result<bool, Error> {
    use solidcore::curve::curve::CurveKind;
    use solidcore::curve::from_parameters::from_parameters;
    use solidcore::surface::face_surface::face_surface;
    use solidcore::surface::implicit::{AnalyticSupport, Implicit, curve_lies_on};

    let (Curve::Circle { frame, .. } | Curve::Ellipse { frame, .. }) = curve else {
        return Ok(false);
    };
    let centre = c::vec3(frame.origin.into());
    let kernel = solidcore::kernel::Kernel::default();
    let geometry = c::curve(curve).map_err(|e| e.to_string())?;
    let made = from_parameters(&kernel, &geometry, turn).map_err(|e| e.to_string())?;
    let CurveKind::Ellipse(ellipse) = made.curve.kind() else {
        return Ok(false);
    };
    let [p, q] = ends.map(c::vec3);
    for surface in surfaces {
        let record = c::surface(surface).map_err(|e| e.to_string())?;
        let eval = k::SurfaceEval::new(&record).map_err(|e| e.to_string())?;
        let (Some(uv_p), Some(mut uv_q)) = (eval.project(p, None, reach), eval.project(q, None, reach)) else {
            return Ok(false);
        };
        for (i, period) in eval.domain().period.into_iter().enumerate() {
            if let (Some(t), Some(a), Some(b)) = (period.filter(|t| *t > 0.0), uv_p.get(i).copied(), uv_q.get_mut(i)) {
                *b -= t * ((*b - a) / t).round();
            }
        }
        let Some(domain) = trace_box(surface, &eval, uv_p, uv_q, p.distance(q)) else {
            return Ok(false);
        };
        let face = face_surface(&kernel, &record, None, domain, &[]).map_err(|e| e.to_string())?;
        let Some(support) = AnalyticSupport::of(&face.surface) else {
            return Ok(false);
        };
        let implicit = support.implicit();
        if let Implicit::Cone { origin, axis, radius, tan_angle } = implicit
            && !(radius + tan_angle * (centre - origin).dot(axis) > 0.0)
        {
            return Ok(false);
        }
        if !curve_lies_on(ellipse.base(), &implicit).map_err(|e| e.to_string())? {
            return Ok(false);
        }
    }
    Ok(true)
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

/// The sign of one closed shell, certified by the kernel's volume enclosure. Only a certified
/// sign turns a shell: the volume estimate may keep the side a shell's place gives it
/// ([`shell_volume_positive_at_its_place`]), never turn one.
///
/// A shell holding a net past [`SMALL_NET`] controls is decided within
/// [`SHELL_SIGN_CELLS`] cells, and refused ("not certified within its work budget") when its
/// estimate is past them or refinement spends them, as a sign not certified is.
pub(crate) fn shell_volume_positive(record: &solidcore_record::brep::Brep, shell: usize) -> Result<bool, Error> {
    shell_sign(record, shell, false)
}

/// Certifies the sign within [`SHELL_SIGN_CELLS`] even when the nets are small. A consistently
/// oriented solid without voids can keep the file's sides when this optional check runs out
/// of work. A long spline with fewer than [`SMALL_NET`] controls can still cross many spans.
pub(crate) fn shell_volume_positive_within_budget(record: &solidcore_record::brep::Brep, shell: usize) -> Result<bool, Error> {
    shell_sign(record, shell, true)
}

/// The least share of its faces' summed |flux| a shell's estimated volume must reach before
/// [`solid_faces_out`] or [`shell_volume_positive_at_its_place`] keeps the side the file or the
/// shell's place gives it on the estimate alone. A body whose faces' fluxes mostly cancel (a thin
/// wall about the estimate's centre) falls below it and is certified.
const ESTIMATE_SHARE: f64 = 1.0 / 16.0;

/// Most surface evaluations [`shell_volume_estimate`] may spend (some 0.1 µs to 1 µs each): a
/// shell whose resolved quadrature would take more goes straight to the certified check, as it
/// did before the estimate.
const ESTIMATE_EVALUATIONS: usize = 1 << 22;

/// Pieces of a pcurve per knot span it crosses (its own, and the surface's in u and in v) in
/// [`shell_volume_estimate`], and the least it is cut into.
const ESTIMATE_PIECES_PER_SPAN: usize = 4;
const ESTIMATE_LEAST_PIECES: usize = 32;

/// How far [`pole_line`]'s points may lie apart, as a share of the body's size: past what an
/// edge's ends lie off a pole in a file, and too little to matter to an estimate that decides
/// only by [`ESTIMATE_SHARE`].
const POLE_SHARE: f64 = 1e-5;

/// Counts the shells whose sign the certified enclosure decides, in test builds, so a test can
/// hold an import to the estimate alone. A count, not state: it changes no result.
#[cfg(test)]
mod counts {
    std::thread_local! {
        static SHELL_SIGNS_CERTIFIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        static VOID_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(crate) fn count_void_probe() {
        VOID_PROBES.with(|c| c.set(c.get().saturating_add(1)));
    }

    pub(crate) fn void_probes() -> usize {
        VOID_PROBES.with(std::cell::Cell::get)
    }

    pub(crate) fn count_shell_sign() {
        SHELL_SIGNS_CERTIFIED.with(|c| c.set(c.get().saturating_add(1)));
    }

    pub(crate) fn shell_signs_certified() -> usize {
        SHELL_SIGNS_CERTIFIED.with(std::cell::Cell::get)
    }
}

#[cfg(test)]
pub(crate) use counts::{count_shell_sign, shell_signs_certified, void_probes};

/// Whether the one shell `shell` of a solid without voids, whose faces the file writes
/// consistently, faces out (`Ok(true)`: the file's sides are kept) or is proved to face in
/// (`Ok(false)`: the caller turns it outward, #21738).
///
/// A quadrature estimate of the volume ([`shell_volume_estimate`]) is tried first: positive by
/// at least [`ESTIMATE_SHARE`] of the faces' summed |flux|, it keeps the file's sides with no
/// enclosure. The estimate never turns a shell. Otherwise (an estimate that is negative, near 0
/// or not made) the sign is certified as before ([`shell_volume_positive_within_budget`]): only a
/// certified negative sign turns the shell, and a sign not certified is refused, which keeps the
/// file's sides as well.
///
/// The estimate takes milliseconds. The enclosure of a body whose faces' fluxes cancel over a
/// long trim (a 40-turn coil, a fluted rod with a 720° twist) spends its whole budget, some 0.5 s
/// per solid, and still ends undecided, keeping the file's sides; on such solids the estimate
/// gives the same answer without that cost (#24948).
pub(crate) fn solid_faces_out(record: &solidcore_record::brep::Brep, shell: usize) -> Result<bool, Error> {
    if estimate_supports(record, shell, true) {
        return Ok(true);
    }
    shell_volume_positive_within_budget(record, shell)
}

/// Whether the volume estimate of `shell` supports the side `positive` gives it: a volume
/// signed that way by at least [`ESTIMATE_SHARE`] of its faces' summed |flux|. The estimate
/// may keep the side a file or a shell's place gives it; it never turns a shell.
fn estimate_supports(record: &solidcore_record::brep::Brep, shell: usize, positive: bool) -> bool {
    shell_volume_estimate(record, shell).is_some_and(|(volume, flux)| {
        let signed = if positive { volume } else { -volume };
        signed > ESTIMATE_SHARE * flux
    })
}

/// The sign of one closed shell `shell` of a body with voids when its place decides it: the
/// outer shell faces out (positive volume), a void into its cavity (negative). The
/// translation-invariant volume estimate decides when it supports that side, keeping the
/// file's; otherwise the sign is certified, and only a certified opposite side turns the shell.
/// A void's side is not optional (the file's `ORIENTED_CLOSED_SHELL` flag may already have
/// turned it, #3730), so its certification is not capped as a solid's optional check is.
pub(crate) fn shell_volume_positive_at_its_place(record: &solidcore_record::brep::Brep, shell: usize, cavity: bool) -> Result<bool, Error> {
    let positive = !cavity;
    if estimate_supports(record, shell, positive) {
        return Ok(positive);
    }
    shell_volume_positive(record, shell)
}

/// An estimate of the volume `shell` of `record` encloses, and the sum of its faces' |flux|: the
/// flux of `(p - c) / 3` out through its faces ([`k::face_flux_resolved`], the divergence
/// theorem), `c` the middle of the record's vertices' box, so a body far from the world origin is
/// estimated as well as one at it (#23913). Each face is integrated on the surface its pcurves are
/// in, with its side in the shell, resolved to its pieces: its v range cut at the surface's v
/// knots, and each pcurve cut into [`ESTIMATE_PIECES_PER_SPAN`] pieces for every knot span it
/// crosses (its own, and the surface's u and v knots inside its control hull), so no feature of a
/// spline face lies between two samples. Where a loop is open along a pole of its surface (the
/// file has no edge there), the pole's line closes it ([`pole_line`]): of a ball written as two
/// halves from pole to pole that line is all there is to integrate (#3058). `None` for a shell with a face bounded by no edge loop
/// (the sweep down to the base does not cover a whole closed surface), one whose quadrature would
/// take more than [`ESTIMATE_EVALUATIONS`], or one the quadrature cannot evaluate; the token over
/// this thread's work stops it between faces (`None`).
///
/// No bound comes with it: it may decide to keep a file's sides ([`solid_faces_out`]) or a
/// shell's ([`shell_volume_positive_at_its_place`]), never to turn one.
pub(crate) fn shell_volume_estimate(record: &solidcore_record::brep::Brep, shell: usize) -> Option<(f64, f64)> {
    use solidcore_record::brep::{Loop, Shell};
    let Some(Shell::Faces { faces, .. }) = record.shells.get(shell) else { return None };
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for v in &record.vertices {
        for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip(v.point) {
            *l = l.min(x);
            *h = h.max(x);
        }
    }
    let centre = solidcore::math::Vec3::new(0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2]));
    if !(centre.x.is_finite() && centre.y.is_finite() && centre.z.is_finite()) {
        return None;
    }
    let size = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]);
    // each face's knot lines and each use's pieces, and what the whole quadrature costs, first
    struct Plan<'r> {
        face: &'r solidcore_record::brep::Face,
        eval: k::SurfaceEval,
        forward: bool,
        v_breaks: Vec<f64>,
        loops: Vec<Vec<(k::Curve2, bool, usize)>>,
    }
    let mut plans = Vec::new();
    let mut evaluations = 0usize;
    for side in faces {
        let face = record.faces.get(side.face as usize)?;
        let on = face.nurbs.as_deref().unwrap_or(&face.surface);
        let eval = k::SurfaceEval::new(&c::surface(on).ok()?).ok()?;
        let (u_lines, v_lines) = knot_lines(on);
        let v0 = face.domain.get(1)?.first().copied()?;
        let mut loops = Vec::new();
        for lp in &face.loops {
            let Loop::Edges { edges } = lp else { continue };
            let mut uses = Vec::new();
            let mut add = |pcurve: &Curve2, forward: bool| -> Option<()> {
                let (hull, spans) = pcurve_hull(pcurve)?;
                let crossed = lines_within(&u_lines, hull[0]) + lines_within(&v_lines, hull[1]);
                let pieces = (ESTIMATE_PIECES_PER_SPAN.saturating_mul(spans.saturating_add(crossed))).max(ESTIMATE_LEAST_PIECES);
                // Gauss panels of `G` at the piece's middle: four, and one more for each v knot
                // line between the base and the pcurve's highest v
                let panels = 4usize.saturating_add(lines_within(&v_lines, [v0.min(hull[1][0]), hull[1][1].max(v0)]));
                evaluations = evaluations.saturating_add(pieces.saturating_mul(panels).saturating_mul(4));
                uses.push((c::curve2(pcurve), forward, pieces));
                Some(())
            };
            let nexts = edges.iter().skip(1).chain(edges.first());
            for (used, next) in edges.iter().zip(nexts) {
                add(&used.pcurve, used.forward)?;
                let (end, start) = (pcurve_end(&used.pcurve, used.forward), pcurve_end(&next.pcurve, !next.forward));
                if let Some(line) = pole_line(&eval, end?, start?, size) {
                    add(&line, true)?;
                }
            }
            loops.push(uses);
        }
        if loops.is_empty() || evaluations > ESTIMATE_EVALUATIONS {
            return None;
        }
        plans.push(Plan { face, eval, forward: side.forward, v_breaks: v_lines, loops });
    }
    let token = solidcore_ops::cancel::current();
    let (mut volume, mut flux_sum) = (0.0, 0.0);
    for plan in plans {
        if token.as_ref().is_some_and(|t| t.check("STEP shell volume estimate").is_err()) {
            return None;
        }
        let loops: Vec<Vec<(&k::Curve2, bool, usize)>> =
            plan.loops.iter().map(|lp| lp.iter().map(|(pc, forward, pieces)| (pc, *forward, *pieces)).collect()).collect();
        let v0 = plan.face.domain.get(1)?.first().copied()?;
        let flux = k::face_flux_resolved(&plan.eval, v0, &loops, &|p| (p - centre) * (1.0 / 3.0), &plan.v_breaks)?;
        volume += if plan.forward { flux } else { -flux };
        flux_sum += flux.abs();
    }
    (volume.is_finite() && flux_sum.is_finite()).then_some((volume, flux_sum))
}

/// The straight uv line from `end` to `start`, a loop's end and its next start, where it runs
/// along a pole of the surface: over it the surface stays within [`POLE_SHARE`] of the body's
/// `size` of one point. `None` where the loop goes on where it ended, and where the surface moves
/// between the two (a loop wound round a whole turn ends a period from its start).
fn pole_line(eval: &k::SurfaceEval, end: [f64; 2], start: [f64; 2], size: f64) -> Option<Curve2> {
    if end[0].to_bits() == start[0].to_bits() {
        return None;
    }
    let at = |t: f64| {
        let uv = [0, 1].map(|i: usize| end.get(i).zip(start.get(i)).map_or(f64::NAN, |(a, b)| a + (b - a) * t));
        eval.derivs(uv[0], uv[1]).map(|(p, _, _)| p)
    };
    let first = at(0.0)?;
    let still = [0.25, 0.5, 0.75, 1.0].into_iter().all(|t| at(t).is_some_and(|p| (p - first).length() <= POLE_SHARE * size));
    still.then(|| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![end, start] })
}

/// The uv point `pc` ends at, walked forward or backward.
fn pcurve_end(pc: &Curve2, forward: bool) -> Option<[f64; 2]> {
    let curve = c::curve2(pc);
    let [t0, t1] = curve.interval()?;
    curve.eval(if forward { t1 } else { t0 })
}

/// The distinct interior knots of a spline surface in u and in v, sorted (none for an analytic
/// surface, whose pieces are its whole).
fn knot_lines(surface: &Surface) -> (Vec<f64>, Vec<f64>) {
    let (u, v) = match surface {
        Surface::Spline { u_knots, v_knots, .. } | Surface::RationalSpline { u_knots, v_knots, .. } => (u_knots, v_knots),
        _ => return (Vec::new(), Vec::new()),
    };
    let interior = |knots: &[f64]| {
        let (Some(first), Some(last)) = (knots.first(), knots.last()) else { return Vec::new() };
        let mut out: Vec<f64> = knots.iter().copied().filter(|x| x > first && x < last).collect();
        out.dedup();
        out
    };
    (interior(u), interior(v))
}

/// A pcurve's control hull in u and in v, `[[u0, u1], [v0, v1]]`, and its knot spans (polynomial
/// pieces); `None` for one with no control points.
fn pcurve_hull(pc: &Curve2) -> Option<([[f64; 2]; 2], usize)> {
    let mut hull = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    let mut add = |p: [f64; 2]| {
        for (h, x) in hull.iter_mut().zip(p) {
            h[0] = h[0].min(x);
            h[1] = h[1].max(x);
        }
    };
    let knots = match pc {
        Curve2::Spline { knots, points } => {
            points.iter().for_each(|p| add(*p));
            knots
        }
        Curve2::RationalSpline { knots, homogeneous } => {
            homogeneous.iter().for_each(|h| add([h[0] / h[2], h[1] / h[2]]));
            knots
        }
    };
    let spans = knots.windows(2).filter(|w| w.first() < w.last()).count();
    hull.iter().all(|h| h[0] <= h[1]).then_some((hull, spans))
}

/// How many of the sorted `lines` lie strictly inside `[lo, hi]`.
fn lines_within(lines: &[f64], [lo, hi]: [f64; 2]) -> usize {
    lines.partition_point(|x| *x < hi).saturating_sub(lines.partition_point(|x| *x <= lo))
}

fn shell_sign(record: &solidcore_record::brep::Brep, shell: usize, cap_small_nets: bool) -> Result<bool, Error> {
    use solidcore::mass::enclosure::{EnclosureStop, VolumeSign, volume_sign, volume_sign_within_cells};

    let (big, estimate) = sign_cells_estimate(record, shell);
    let bounded = big || cap_small_nets;
    // Keep the precheck for large nets. The estimate counts all controls on a curve even
    // when the edge uses a short interval, so use the actual cell count for small nets.
    if big && estimate > SHELL_SIGN_CELLS {
        return Err(over_budget(big, estimate));
    }
    #[cfg(test)]
    count_shell_sign();
    let mut kernel = solidcore::kernel::Kernel::default();
    if let Some(token) = solidcore_ops::cancel::current() {
        token.check("STEP shell volume").map_err(|e| e.to_string())?;
        kernel.set_cancel_token(token);
    }
    let shell = u32::try_from(shell).map_err(|_| "too many shells".to_string())?;
    let single = record.shell_alone(shell).map_err(|e| e.to_string())?.brep;
    let mut body = c::brep::to_kernel_body(&mut kernel, &single, true).map_err(|e| e.to_string())?;
    let sign = if bounded {
        volume_sign_within_cells(&kernel, &mut body, SHELL_SIGN_CELLS)
            .map_err(|error| if big && !error.is_cancelled() { over_budget(big, estimate) } else { error.to_string() })?
    } else {
        volume_sign(&kernel, &mut body).map_err(|e| e.to_string())?
    };
    match sign {
        VolumeSign::Positive(_) => Ok(true),
        VolumeSign::Negative(_) => Ok(false),
        VolumeSign::Undecided(e) if bounded && e.stop == EnclosureStop::Budget => Err(over_budget(big, estimate)),
        VolumeSign::Undecided(_) => Err("the repaired shell's volume sign is not certified".into()),
    }
}

/// The refusal of a shell whose volume sign would cost more than [`SHELL_SIGN_CELLS`].
fn over_budget(big: bool, estimate: usize) -> Error {
    if big {
        format!(
            "the shell's volume sign is not certified within its work budget (a net past {SMALL_NET} control points, some {estimate} enclosure cells)"
        )
    } else {
        format!("the shell's volume sign is not certified within its work budget of {SHELL_SIGN_CELLS} enclosure cells")
    }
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
    /// An edge's label, interval and NURBS form on the first of `frames` (or `rounds`) it lies on
    /// ([`k::form::edge_on`]).
    pub(crate) fn edge_on<'a>(
        cv: &Curve,
        interval: [f64; 2],
        frames: impl IntoIterator<Item = &'a Frame>,
        rounds: &[Surface],
        tol: f64,
    ) -> Option<(Curve, [f64; 2], Option<(Curve, [f64; 2])>)> {
        let frames: Vec<k::Frame> = frames.into_iter().map(c::frame).collect();
        let rounds: Vec<k::Surface> = rounds.iter().map(surface_in).collect::<Option<_>>()?;
        let (label, i, form) = k::form::edge_on(&curve_in(cv)?, interval, &frames, &rounds, tol)?;
        let form = match form {
            Some((f, fi)) => Some((curve_out(f)?, fi)),
            None => None,
        };
        Some((curve_out(label)?, i, form))
    }
    /// The parameter box of a face on `label` over its boundary ([`k::form::extent`] through
    /// [`solidcore_ops::eval_surface::extent`]), a boundary point on a pole where the label is
    /// collapsed there within `reach` mm (the face's tolerance). With `sided`, of a face whose
    /// loops are known to run the right way round ([`k::form::extent_by_side`]).
    pub(crate) fn extent(label: &Surface, loops: &[Vec<(&Curve, [f64; 2], bool)>], reach: f64, sided: bool) -> Option<[[f64; 2]; 2]> {
        let of = if sided { solidcore_ops::eval_surface::extent_by_side } else { solidcore_ops::eval_surface::extent };
        of(label, loops, reach).ok().flatten()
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

/// Runs `f` on a kernel under the caller's active cancel token, as [`recognise_revolved_bspline`]
/// does: cancellation, a fuel stop and an unported path are passed on, any other refusal is `None`.
fn on_kernel<T>(what: &'static str, f: impl FnOnce(&solidcore::kernel::Kernel) -> solidcore::Result<Option<T>>) -> Result<Option<T>, String> {
    let mut kernel = solidcore::kernel::Kernel::default();
    if let Some(token) = solidcore_ops::cancel::current() {
        token.check(what).map_err(|e| e.to_string())?;
        kernel.set_cancel_token(token);
    }
    match f(&kernel) {
        Ok(found) => Ok(found),
        Err(e @ (solidcore::SolidError::Cancelled { .. } | solidcore::SolidError::OutOfFuel { .. } | solidcore::SolidError::Unported { .. })) => {
            Err(e.to_string())
        }
        Err(_) => Ok(None),
    }
}

/// The ball patch a rational spline face is, `boundary` the curves of its loops
/// ([`solidcore::surface::face_surface::recognise_ball_patch`]); `None` for any other surface and
/// where the kernel cannot read it. Errors as [`on_kernel`].
pub(crate) fn ball_patch(net: &Surface, boundary: &[&Curve]) -> Result<Option<Surface>, String> {
    let Surface::RationalSpline { u_knots, v_knots, .. } = net else { return Ok(None) };
    let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) = (u_knots.first(), u_knots.last(), v_knots.first(), v_knots.last()) else {
        return Ok(None);
    };
    let (Ok(label), Ok(boundary)) = (c::surface(net), boundary.iter().map(|b| c::curve(b)).collect::<Result<Vec<_>, _>>()) else {
        return Ok(None);
    };
    let found = on_kernel("STEP ball patch recognition", |k| {
        solidcore::surface::face_surface::recognise_ball_patch(k, &label, [[u0, u1], [v0, v1]], &boundary)
    })?;
    Ok(found.and_then(|ball| c::record_surface(ball).ok()))
}

/// Where a spline record over `domain` is below tangent continuity
/// ([`solidcore::surface::face_surface::spline_creases`]); `None` for any other surface and where
/// the kernel cannot read it. Errors as [`on_kernel`].
pub(crate) fn spline_creases(surface: &Surface, domain: [[f64; 2]; 2]) -> Result<Option<solidcore::surface::face_surface::Creases>, String> {
    let Ok(label) = c::surface(surface) else {
        return Ok(None);
    };
    on_kernel("STEP spline creases", |k| solidcore::surface::face_surface::spline_creases(k, &label, domain))
}

/// A spline record over `domain` kept to `piece` ([`solidcore::surface::face_surface::spline_piece`]):
/// the same points and parameters. `None` where the kernel cannot make it or would not keep the
/// piece as asked (a bound with a second knot beside it). Errors as [`on_kernel`].
pub(crate) fn spline_piece(surface: &Surface, domain: [[f64; 2]; 2], piece: [[f64; 2]; 2]) -> Result<Option<Surface>, String> {
    let Ok(label) = c::surface(surface) else {
        return Ok(None);
    };
    let made = on_kernel("STEP spline piece", |k| solidcore::surface::face_surface::spline_piece(k, &label, domain, piece))?;
    Ok(made.and_then(|piece| c::record_surface(piece).ok()))
}

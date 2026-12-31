//! Edge nodes: every edge of a body sampled once, so the faces on either side share the very
//! same boundary points (watertight by construction).

use solidcore::Vec3;
use solidcore_record::brep::{self, Curve};
use solidcore::eval::CurveEval;
use solidcore::eval::plan::EvalSurface;
use solidcore_convert as kernel;
use crate::vec::VecExt as _;

use super::size::{Rules, SizeAt};
use super::surface::Params;
use crate::{Result, TessError};
use solidcore::math::det;

/// How near, as a fraction of its segment's parameter length, a node put in on an edge may lie to
/// another shaping request before it is that node ([`insert_at`]). Crossing events are
/// merged by identity instead and never use this spacing cutoff.
const NEAR: f64 = 1e-6;
/// Most nodes on one edge.
pub(crate) const MAX_EDGE_NODES: usize = 20_000;
/// Deepest bisection of one edge segment.
const MAX_DEPTH: u32 = 24;
/// The most of its curve's turn one segment may span (a quarter turn, with rounding room): the
/// boundary of every face stays a polygon with the face's area, as a closed curve's first four
/// segments keep it.
pub(crate) const QUARTER_TURN: f64 = std::f64::consts::FRAC_PI_2 * (1.0 + 1e-9);

/// An edge's nodes, from its start vertex (interval min) to its end vertex (interval max).
#[derive(Default)]
pub(crate) struct Nodes {
    pub points: Vec<Vec3>,
    /// The curve's parameter at each node (the edge's interval, ends included): where each
    /// face's pcurve of the edge gives the node's (u, v).
    pub params: Vec<f64>,
    /// The parameters of the nodes that are another edge's node, where the two edges touch
    /// within the chord tolerance (see [`snap`]): in a face that runs both edges such a node is
    /// the other's point of the face, a pinch, not a crossing.
    pub snapped: Vec<f64>,
    /// Where a bound of the sampling stopped a chord that still wanted splitting: the bound,
    /// the farthest any of the edge's chords lies from its curve (mm), and the most any chord
    /// exceeds its rules (its sag over the tolerance, its length over the side asked, its turn
    /// over a quarter turn; past 1 for a rule broken).
    pub capped: Option<(crate::EdgeCap, f64, f64)>,
    /// The chord tolerance the edge was sampled to (mm): the plan's, or a finer one where a
    /// narrow band asked for it (#33085), so a capped edge is reported against its own.
    pub tol: f64,
    /// Whether each chord is within the tolerance of its own place, though the farthest one is past
    /// `tol`: in a plan finer in a box the farthest chord may lie outside the box.
    pub held: bool,
}

/// How far past the tolerance, as a factor, a spline may run from a chord between the quarter points
/// that found it within ([`strays`]). A cubic S-bend's farthest point is 1.03 times as far out as
/// its quarter points; a bump they do not see at all is any number of times.
pub(crate) const BETWEEN: f64 = 1.05;

/// Whether a spline leaves the chord over `ts` that its quarter points found within `tol`, between
/// them (#36433): a narrow bump in an otherwise straight side lies between any few points. One
/// polynomial piece of degree 3 or less has no room for it (its distance from the chord vanishes
/// at both ends, so the quarter points settle it), and most chords of a curved spline are such.
/// The others are settled on the control points ([`solidcore::eval::EvalCurve::strays_from_chord`]).
pub(crate) fn strays(curve: &CurveEval, ts: [f64; 2], chord: [Vec3; 2], tol: f64) -> bool {
    let CurveEval::Spline(c) = curve else { return false };
    let from = c.knots().partition_point(|k| *k <= ts[0]);
    let broken = c.knots().get(from).is_some_and(|k| *k < ts[1]);
    (broken || c.degree() > 3) && c.strays_from_chord(ts, chord, BETWEEN * tol)
}

/// The most the straight (u, v) step between two nodes of an edge may leave the edge on a face
/// beside it (mm), whatever the tolerance: farther out the face shows past its own edge, over the
/// neighbour that ends there.
const MAX_TRIM_GAP: f64 = 0.005;

/// An edge as the free-form faces beside it hold it: each such face's surface and the edge's
/// pcurve there. The mesher joins two nodes of an edge by a straight step in the face's (u, v) and
/// fills the face up to it. On a plane, a cylinder or a sphere's meridian that step follows the
/// edge as well as its chord does; on a spline the pcurve of an edge straight in space can bend
/// all the same, and only the face shows it.
struct Charts(Vec<(EvalSurface, Params, solidcore::eval::Curve2Eval)>);

impl Charts {
    fn new(b: &brep::Brep, edge: &brep::Edge) -> Self {
        let chart = |u: &brep::EdgeUseRef| {
            let face = b.faces.get(u.face as usize)?;
            if matches!(
                face.surface,
                brep::Surface::Plane { .. }
                    | brep::Surface::PlaneThrough { .. }
                    | brep::Surface::Cylinder { .. }
                    | brep::Surface::Cone { .. }
                    | brep::Surface::Sphere { .. }
                    | brep::Surface::Torus { .. }
            ) {
                return None;
            }
            let brep::Loop::Edges { edges } = face.loops.get(u.r#loop as usize)? else { return None };
            // A face or pcurve that does not evaluate is refused, by name, where its boundary is read.
            let pcurve = kernel::curve2(&edges.get(u.position as usize)?.pcurve).evaluator()?;
            let (surface, params) = super::surface::eval_face(face).ok()?;
            Some((surface, params, pcurve))
        };
        Self(edge.uses.iter().filter_map(chart).collect())
    }

    /// Whether a face's straight (u, v) step between the edge's points at `ts` leaves the edge by
    /// more than `limit` at its middle or its quarters (an S-shaped pcurve meets the step at its
    /// middle), measured square to `pb - pa`, the points' step in space. It is measured from the
    /// edge's place on that face, so a pcurve that lies off the edge by the edge's tolerance does
    /// not count: no division would mend that.
    fn leave(&self, [a, b]: [f64; 2], [pa, pb]: [Vec3; 2], limit: f64) -> bool {
        let Some(along) = (pb - pa).normalized() else { return false };
        self.0.iter().any(|(surface, params, pcurve)| {
            let q = |t: f64| pcurve.eval(t).map(|q| params.to_eval(q));
            let (Some(qa), Some(qb)) = (q(a), q(b)) else { return false };
            let on = |[u, v]: [f64; 2]| Vec3::from(surface.eval(u, v).0);
            [0.5, 0.25, 0.75].into_iter().any(|t| {
                let Some(edge) = q(a + (b - a) * t) else { return false };
                let step = [qa[0] + (qb[0] - qa[0]) * t, qa[1] + (qb[1] - qa[1]) * t];
                (on(step) - on(edge)).cross(along).len() > limit
            })
        })
    }
}

/// What [`bisect_at`] asks of a curve besides its points.
pub(crate) struct Between<'a> {
    /// Its derivative at a parameter, `None` where it has none.
    pub direction: &'a dyn Fn(f64) -> Option<Vec3>,
    /// Whether it leaves the chord between two parameters, given with the chord's ends.
    pub strays: &'a dyn Fn([f64; 2], [Vec3; 2]) -> bool,
}

impl Between<'_> {
    /// A curve known by its points alone, as a line is.
    const POINTS: Self = Self { direction: &|_| None, strays: &|_, _| false };
}

/// Nodes of edge `ei` of `b` from its start to its end: every chord within the tolerance of
/// the curve (checked at the quarter points, so an S-bend in one segment is not missed, and
/// between them on a spline: [`strays`]), and beside a free-form face so near the straight step in
/// that face's (u, v) that the face ends at the edge ([`Charts`]), at
/// most `h` long, within the rules' facet angle and never spanning more than a quarter turn of
/// the curve. The end nodes are the vertices' own points, so edges meeting at a vertex meet
/// exactly. A curve that does not evaluate somewhere on its interval is an error naming the
/// edge.
pub(crate) fn sample_edge(b: &brep::Brep, ei: usize, rules: &Rules, h: f64) -> Result<Nodes> {
    sample_edge_sized(b, ei, rules, h, None, true)
}

/// What a chord of an edge measures against the rules ([`excess`]): its length and sag (mm),
/// the turn of the curve over it, the turn between the curve's direction at its middle and the
/// chord (radians), and the sag such a turn would have on an arc across the chord (mm).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chord {
    pub length: f64,
    pub sag: f64,
    pub bend: f64,
    pub across: f64,
    pub across_sag: f64,
}

/// By how much a chord a bound stopped breaks its rules: the largest of every rule the sampling
/// applies, each its measure over its limit, so above 1 exactly where the rule is broken: the sag
/// over the tolerance, the length over the side `h`, the bend over a quarter turn, the turn across
/// the chord over half a quarter turn, and each turn (bend, across) over the facet angle where
/// that angle applies to it.
pub(crate) fn excess(turn: Option<super::size::Turn>, tol: f64, h: f64, c: Chord) -> f64 {
    // A turn past the facet angle: its share of the angle (2 for an angle of 0), else 0.
    let facet = |angle: f64, sag: f64| turn.filter(|t| t.exceeds(angle, sag)).map_or(0.0, |t| if t.angle > 0.0 { angle / t.angle } else { 2.0 });
    (c.sag / tol)
        .max(if h > 0.0 { c.length / h } else { 0.0 })
        .max(c.bend / QUARTER_TURN)
        .max(c.across / (0.5 * QUARTER_TURN))
        .max(facet(c.bend, c.sag))
        .max(facet(c.across, c.across_sag))
}

/// [`sample_edge`], where no segment is longer than the size function `size_at` asks at its
/// middle either (the mesh path's, [`super::Purpose::Mesh`]; `None`: `h` alone). A line is
/// divided evenly by `h` as there, then its segments are halved, on the line, wherever the
/// function asks for less; a curve is bisected to both.
///
/// `directed`: whether a chord must also follow the curve's direction at its middle (see
/// [`bisect_at`]), as the display's edges do (#33085); the mesh path (an export) samples by
/// points alone, as before that rule, so its triangles are unchanged. The free-form faces
/// beside the edge ([`Charts`]) are asked for the display alone too.
pub(crate) fn sample_edge_sized(b: &brep::Brep, ei: usize, rules: &Rules, h: f64, size_at: Option<SizeAt<'_>>, directed: bool) -> Result<Nodes> {
    let fail = |why: String| TessError::Failed(format!("tessellation: edge {ei}: {why}"));
    let edge = b.edges.get(ei).ok_or_else(|| fail("no such edge".into()))?;
    let vertex = |k: usize| {
        let v = edge.vertices.get(k).and_then(|&v| b.vertices.get(v as usize)).ok_or_else(|| fail("no such vertex".into()))?;
        let point = Vec3::new(v.point[0], v.point[1], v.point[2]);
        if !point.is_finite() {
            return Err(fail("non-finite vertex".into()));
        }
        Ok(point)
    };
    let (front, back) = (vertex(0)?, vertex(1)?);
    let [t0, t1] = edge.interval;
    if !(t0.is_finite() && t1.is_finite() && t1 > t0) {
        return Err(fail(format!("interval [{t0}, {t1}]")));
    }
    let charts = if directed { Charts::new(b, edge) } else { Charts(Vec::new()) };
    let leaves = |ts: [f64; 2], [a, b]: [Vec3; 2]| charts.leave(ts, [a, b], rules.along(a, b).tol.min(MAX_TRIM_GAP));
    if matches!(edge.curve, Curve::Line { .. }) {
        if h == f64::INFINITY && size_at.is_none() && charts.0.is_empty() {
            return Ok(Nodes { points: vec![front, back], params: vec![t0, t1], ..Nodes::default() });
        }
        // Evenly, as few segments as keep each at most `h`. The ends are the vertices' own
        // points: `front + (back − front) · 1` is not `back` to the last bit, and the face that
        // runs the edge backwards starts its loop with that node, where the face running it
        // forwards takes the next edge's first node (the vertex) — a crack.
        let n = if h > 0.0 { (front.dist(back) / h).ceil().clamp(1.0, (MAX_EDGE_NODES - 1) as f64) as usize } else { 1 };
        if let Some(f) = size_at {
            // The line's even division by `h`, each segment then halved on the line while the
            // size function asks for less at its middle. Its chords lie on it: no sag to split.
            let initial = u32::try_from(n).map_err(|_| fail(format!("{n} segments")))?;
            let along = back - front;
            let on_line = |t: f64| -> Result<Vec3> { Ok(front + along * ((t - t0) / (t1 - t0))) };
            let local = |pa: Vec3, pb: Vec3| super::size::local(h, Some(f), (pa + pb) * 0.5);
            return bisect_at(&on_line, &Between::POINTS, [t0, t1], [front, back], initial, rules, &local);
        }
        if !charts.0.is_empty() {
            let initial = u32::try_from(n).map_err(|_| fail(format!("{n} segments")))?;
            let on_line = |t: f64| -> Result<Vec3> { Ok(front + (back - front) * ((t - t0) / (t1 - t0))) };
            let between = Between { direction: &|_| None, strays: &leaves };
            return bisect(&on_line, &between, [t0, t1], [front, back], initial, rules, h);
        }
        let mut pts: Vec<Vec3> = (0..=n).map(|i| front + (back - front) * (i as f64 / n as f64)).collect();
        let mut params: Vec<f64> = (0..=n).map(|i| t0 + (t1 - t0) * (i as f64 / n as f64)).collect();
        if let (Some(p), Some(t)) = (pts.last_mut(), params.last_mut()) {
            *p = back;
            *t = t1;
        }
        // A line's chords lie on it; past the node bound its sides are longer than asked.
        let side = front.dist(back) / n as f64;
        let capped = (h > 0.0 && side > h * (1.0 + 1e-9)).then(|| (crate::EdgeCap::Nodes, 0.0, side / h));
        return Ok(Nodes { points: pts, params, snapped: Vec::new(), capped, tol: rules.tol, held: false });
    }
    let curve_value = kernel::curve(edge.parameters()).map_err(|e| fail(e.to_string()))?;
    let curve = CurveEval::new(&curve_value).map_err(|e| fail(crate::eval_message(e)))?;
    let at =
        |t: f64| -> Result<Vec3> { curve.point(t).filter(|p| p.is_finite()).ok_or_else(|| fail(format!("the curve does not evaluate at t = {t}"))) };
    // A closed curve's chord between its ends is empty: start it from a few segments. An open
    // one starts whole, so an arc the tolerance leaves flat stays one segment.
    let initial: u32 = if edge.vertices[0] == edge.vertices[1] { 4 } else { 1 };
    // A circle needs no direction: the angle at any point of an arc turning θ gives the point rules
    // its whole turn θ, and its tangents stay within θ/2 of its chord, so an arc within a quarter
    // turn is within half of one of its direction too. Holes and rounds are most curved edges.
    let directed = directed && !matches!(edge.curve, Curve::Circle { .. });
    let direction = |t: f64| if directed { curve.derivs(t).map(|d| d.1).filter(|d| d.is_finite()) } else { None };
    let strays = |ts: [f64; 2], [a, b]: [Vec3; 2]| strays(&curve, ts, [a, b], rules.along(a, b).tol) || leaves(ts, [a, b]);
    let between = Between { direction: &direction, strays: &strays };
    // On a cone a straight segment in the face's (angle, height) chart bows
    // between its ends. A plane cut at a slant to the axis can be nearly
    // straight in 3D, so curve sag alone misses this: the cone's mesh then
    // leaves the plane between the shared nodes. Limit how far the chart
    // midpoint of two nodes lies off the plane before either face takes them,
    // to 5 microns even for a coarse view. A plane square to the axis cuts
    // the cone along a circle, which the chart follows exactly: such an edge
    // keeps the sampling below.
    let surfaces = || edge.uses.iter().filter_map(|u| b.faces.get(u.face as usize).map(|f| &f.surface));
    let v = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    if let Some(frame) = surfaces().find_map(|s| match s {
        brep::Surface::Cone { frame, .. } => Some(frame),
        _ => None,
    }) {
        let (origin, axis) = (v(frame.origin), v(frame.x_axis).cross(v(frame.y_axis)));
        let slanted = surfaces().find_map(|s| {
            let (p, n) = match s {
                brep::Surface::Plane { origin, u_axis, v_axis } => (v(*origin), v(*u_axis).cross(v(*v_axis))),
                brep::Surface::PlaneThrough { origin, u_point, v_point } => {
                    (v(*origin), (v(*u_point) - v(*origin)).cross(v(*v_point) - v(*origin)))
                }
                _ => return None,
            };
            let n = n.normalized()?;
            (n.cross(axis).len() > 1e-9).then_some((p, n))
        });
        if let Some((plane, normal)) = slanted {
            // The cone's point halfway between two of its points in its chart: the mean height,
            // the mean radius (the radius is linear in the height) and the mean angle.
            let chart_mid = |a: Vec3, b: Vec3| {
                let (ha, hb) = ((a - origin).dot(axis), (b - origin).dot(axis));
                let (ra, rb) = (a - origin - axis * ha, b - origin - axis * hb);
                let towards = (ra.normalized()? + rb.normalized()?).normalized()?;
                Some(origin + axis * (0.5 * (ha + hb)) + towards * (0.5 * (ra.len() + rb.len())))
            };
            let local = |a: Vec3, b: Vec3| {
                let limit = rules.along(a, b).tol.min(MAX_TRIM_GAP);
                let side = super::size::local(h, size_at, (a + b) * 0.5);
                // No chart midpoint (at the apex, or half a turn apart): the quarter-turn rule
                // splits the segment anyway.
                let gap = chart_mid(a, b).map_or(0.0, |m| (m - plane).dot(normal).abs());
                if gap > limit { side.min(a.dist(b) * (limit / gap).sqrt()) } else { side }
            };
            return bisect_at(&at, &between, [t0, t1], [front, back], initial, rules, &local);
        }
    }
    match size_at {
        None => bisect(&at, &between, [t0, t1], [front, back], initial, rules, h),
        Some(f) => bisect_at(&at, &between, [t0, t1], [front, back], initial, rules, &|pa: Vec3, pb: Vec3| super::size::local(h, Some(f), (pa + pb) * 0.5)),
    }
}

/// The nodes of a curve over `[t0, t1]` by bisection: from `initial` even segments, each split
/// until its chord is within the tolerance of the curve (checked at the quarter points), at most
/// `h` long, within the rules' facet angle and spanning at most a quarter turn. The end nodes
/// are `ends` themselves, not the curve's points there. `at` evaluates the curve, `between` tells
/// what its points at a few places do not (see [`bisect_at`]).
pub(crate) fn bisect(
    at: &impl Fn(f64) -> Result<Vec3>,
    between: &Between<'_>,
    ts: [f64; 2],
    ends: [Vec3; 2],
    initial: u32,
    rules: &Rules,
    h: f64,
) -> Result<Nodes> {
    bisect_at(at, between, ts, ends, initial, rules, &|_: Vec3, _: Vec3| h)
}

/// [`bisect`], with the longest side asked of each segment given by `h` from its two end
/// points (the mesh path's size function, [`sample_edge_sized`]).
///
/// `between.direction` is the curve's derivative at a parameter (`None` where it has none, as a
/// line's or a traced intersection's). The chord of a segment lies in the cone of the curve's
/// directions over it, so the angle between the chord and the direction at its middle is a
/// lower bound on how far the curve turns there. Points alone cannot show that: a segment
/// spanning whole turns of a coil has its quarter points and middle back at the same angle,
/// on its chord (no sag, no bend), while the coil runs across the chord there (#33085: four
/// turns of a ball screw's crest helix taken as one 20 mm chord, 84 degrees off the coil). A
/// segment whose middle direction leaves its chord by more than half a quarter turn, or by
/// more than the facet angle where such a turn would sag past the angle's floor, is split.
/// The half quarter turn holds where no facet angle does (a crowded face's relaxed rules): an
/// arc's middle direction runs along its chord, so arcs split as before, and a segment it
/// splits besides is only divided finer.
///
/// `between.strays` is asked last, of a chord every other rule takes: whether the curve leaves it
/// between the points looked at ([`strays`]), or a free-form face beside it does ([`Charts`]).
pub(crate) fn bisect_at(
    at: &impl Fn(f64) -> Result<Vec3>,
    &Between { direction, strays }: &Between<'_>,
    [t0, t1]: [f64; 2],
    [front, back]: [Vec3; 2],
    initial: u32,
    rules: &Rules,
    h: &dyn Fn(Vec3, Vec3) -> f64,
) -> Result<Nodes> {
    let initial = initial.max(1);
    let t_at = |i: u32| t0 + (t1 - t0) * f64::from(i) / f64::from(initial);
    let ends: Vec<Vec3> = (0..=initial).map(|i| at(t_at(i))).collect::<Result<_>>()?;
    // Worst-first bisection: every segment that exceeds the rules goes into a max-heap ordered by
    // its worst rule ratio so that when `MAX_EDGE_NODES` is reached, the budget is spent evenly
    // across the curve instead of starving the tail behind an already-refined prefix. When the
    // bound is not reached, every failing segment still splits identically to depth-first order
    // with the same curve evaluations (each segment reuses its parent's quarter points as
    // midpoints).
    struct Pending {
        a: f64,
        b: f64,
        pa: Vec3,
        pb: Vec3,
        m: f64,
        pm: Vec3,
        q1: Vec3,
        q3: Vec3,
        sag: f64,
        tol: f64,
        over: f64,
        depth: u32,
    }
    impl PartialEq for Pending {
        fn eq(&self, other: &Self) -> bool {
            self.over.to_bits() == other.over.to_bits() && self.a.to_bits() == other.a.to_bits()
        }
    }
    impl Eq for Pending {}
    impl PartialOrd for Pending {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }
    impl Ord for Pending {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            self.over.total_cmp(&other.over).then_with(|| other.a.total_cmp(&self.a))
        }
    }
    let evaluate = |a: f64, b: f64, pa: Vec3, pb: Vec3, mid: Option<Vec3>, depth: u32| -> Result<(Pending, bool)> {
        let m = 0.5 * (a + b);
        let pm = match mid {
            Some(p) => p,
            None => at(m)?,
        };
        let (q1, q3) = (at(a + 0.25 * (b - a))?, at(a + 0.75 * (b - a))?);
        let sag = [q1, pm, q3].iter().map(|q| q.dist_to_segment(pa, pb)).fold(0.0, f64::max);
        let h_seg = h(pa, pb);
        let len = pa.dist(pb);
        let rules = rules.along(pa, pb);
        let tol = rules.tol;
        // In the box of a finer plan the facet angle outside holds too, as for the triangles
        // ([`super::size::Turns`]): nothing divides an edge's chords later. Pinned by
        // `a_chord_in_the_box_keeps_to_the_angle_outside_too`.
        let turns = rules.turns();
        // The two half chords of an arc turning θ differ by θ/2.
        let bend = 2.0 * turn(pm - pa, pb - pm);
        // The curve's own direction at the middle against the chord, and the sag such a turn
        // would have on an arc across the chord.
        let across = direction(m).map_or(0.0, |d| turn(d, pb - pa));
        let across_sag = 0.5 * len * det::tan(0.5 * across.min(QUARTER_TURN));
        let short = !(len > h_seg * (1.0 + 1e-9));
        let straight = turns.is_none_or(|t| !t.exceeds(bend, sag));
        // Whatever the tolerance, no segment spans more than a quarter turn of its curve: a
        // small circle split into two half arcs would otherwise be two chords on one line,
        // a hole of no area (the 1 mm hole of a 990 mm plate at its 2 mm chord).
        let quarter = bend <= QUARTER_TURN;
        // The chord follows the curve's direction; the sag decides, as for the bend, whether
        // the facet angle applies.
        let follows = across <= 0.5 * QUARTER_TURN && turns.is_none_or(|t| !t.exceeds(across, across_sag));
        let seen = short && straight && quarter && follows && sag <= tol;
        let strayed = seen && strays([a, b], [pa, pb]);
        let ok = seen && !strayed;
        let broken = |turn| excess(turn, tol, h_seg, Chord { length: len, sag, bend, across, across_sag });
        let over = match turns.and_then(|t| t.outside) {
            Some(outside) => broken(rules.turn).max(broken(Some(outside))),
            None => broken(rules.turn),
        };
        // What it runs from the chord between the points is not measured, only that it is this far.
        let over = if strayed { over.max(BETWEEN) } else { over };
        Ok((Pending { a, b, pa, pb, m, pm, q1, q3, sag, tol, over, depth }, ok))
    };
    let mut capped: Option<(crate::EdgeCap, f64, f64)> = None;
    // The sag that is the most of the tolerance of its own place, and that tolerance.
    let mut worst = (0.0, rules.tol);
    let mut farthest = 0.0f64;
    let worse = |(sag, tol): (f64, f64), sg: &Pending| {
        let more = if sg.tol == tol { sg.sag > sag } else { sg.sag * tol > sag * sg.tol };
        if more { (sg.sag, sg.tol) } else { (sag, tol) }
    };
    let mut record_cap = |cap: crate::EdgeCap, over: f64| {
        capped = Some(match capped {
            Some((c, _, x)) => (if c == cap { c } else { crate::EdgeCap::Nodes }, 0.0, x.max(over)),
            None => (cap, 0.0, over),
        });
    };
    let mut done: Vec<(f64, f64, Vec3)> = Vec::new();
    let mut heap: std::collections::BinaryHeap<Pending> = std::collections::BinaryHeap::new();
    for (i, w) in ends.windows(2).enumerate() {
        let (Some(&pa), Some(&pb)) = (w.first(), w.get(1)) else { continue };
        let i = i as u32;
        let (seg, ok) = evaluate(t_at(i), t_at(i + 1), pa, pb, None, 0)?;
        if ok || seg.depth >= MAX_DEPTH {
            worst = worse(worst, &seg);
            farthest = farthest.max(seg.sag);
            if !ok {
                record_cap(crate::EdgeCap::Depth, seg.over);
            }
            done.push((seg.a, seg.b, seg.pb));
        } else {
            heap.push(seg);
        }
    }
    while 1 + done.len() + heap.len() < MAX_EDGE_NODES {
        let Some(sg) = heap.pop() else { break };
        let children = [
            (sg.a, sg.m, sg.pa, sg.pm, Some(sg.q1), sg.depth + 1),
            (sg.m, sg.b, sg.pm, sg.pb, Some(sg.q3), sg.depth + 1),
        ];
        for (a, b, pa, pb, mid, depth) in children {
            let (child, ok) = evaluate(a, b, pa, pb, mid, depth)?;
            if ok || child.depth >= MAX_DEPTH {
                worst = worse(worst, &child);
                farthest = farthest.max(child.sag);
                if !ok {
                    record_cap(crate::EdgeCap::Depth, child.over);
                }
                done.push((child.a, child.b, child.pb));
            } else {
                heap.push(child);
            }
        }
    }
    for sg in heap {
        worst = worse(worst, &sg);
        farthest = farthest.max(sg.sag);
        record_cap(crate::EdgeCap::Nodes, sg.over);
        done.push((sg.a, sg.b, sg.pb));
    }
    done.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut points: Vec<Vec3> = vec![front];
    let mut params: Vec<f64> = vec![t0];
    for (_, b, pb) in done {
        points.push(pb);
        params.push(b);
    }
    if let (Some(p), Some(t)) = (points.last_mut(), params.last_mut()) {
        *p = back;
        *t = t1;
    }
    let capped = capped.map(|(c, _, x)| (c, farthest, x));
    Ok(Nodes { points, params, snapped: Vec::new(), capped, tol: worst.1, held: worst.0 <= worst.1 })
}

/// Merge exact bounded display parameters once per native edge, preserving its
/// existing canonical endpoints and contact metadata. These are not snapped
/// contacts and never borrow another edge's point.
pub(crate) fn insert_parameters(b: &brep::Brep, ei: usize, nodes: &mut Nodes, parameters: &[f64]) -> Result<()> {
    let fail = |why: &str| TessError::Failed(format!("not supported yet: guided tessellation: edge {ei}: {why}"));
    let edge = b.edges.get(ei).ok_or_else(|| fail("missing edge"))?;
    let [low, high] = edge.interval;
    if nodes.points.len() != nodes.params.len()
        || parameters.len() > MAX_EDGE_NODES
        || parameters.iter().any(|t| !t.is_finite() || *t < low || *t > high)
    {
        return Err(fail("invalid bounded parameter stations"));
    }
    let mut extra = parameters.to_vec();
    extra.sort_by(f64::total_cmp);
    extra.dedup();
    extra.retain(|t| nodes.params.binary_search_by(|p| p.total_cmp(t)).is_err());
    let count = nodes.params.len().checked_add(extra.len()).ok_or_else(|| fail("node count overflow"))?;
    if count > MAX_EDGE_NODES {
        return Err(fail("edge node budget exhausted"));
    }
    let curve = kernel::curve(edge.parameters()).map_err(|error| fail(&error.to_string()))?;
    let curve = CurveEval::new(&curve).map_err(|error| fail(&error.to_string()))?;
    let mut all: Vec<_> = nodes.params.iter().copied().zip(nodes.points.iter().copied()).collect();
    all.try_reserve(extra.len()).map_err(|_| fail("edge allocation refused"))?;
    for parameter in extra {
        let point = curve.point(parameter).filter(|point| point.is_finite()).ok_or_else(|| fail("curve station does not evaluate"))?;
        all.push((parameter, point));
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    nodes.params = all.iter().map(|&(parameter, _)| parameter).collect();
    nodes.points = all.into_iter().map(|(_, point)| point).collect();
    Ok(())
}

/// Edge `ei`'s nodes with each of its segments `segs` (counted from its start) halved at the
/// middle of its curve parameters, the new node on the curve (on a line, halfway between the two,
/// as [`sample_edge`] spaces a line's nodes). A segment too short to halve in floating point keeps
/// its two nodes. More than [`MAX_EDGE_NODES`] nodes, or a curve that does not evaluate there, is
/// an error naming the edge.
pub(crate) fn split_segments(b: &brep::Brep, ei: usize, nodes: &mut Nodes, segs: &[u32]) -> Result<()> {
    let fail = |why: String| TessError::Failed(format!("tessellation: edge {ei}: {why}"));
    let edge = b.edges.get(ei).ok_or_else(|| fail("no such edge".into()))?;
    let mut segs = segs.to_vec();
    segs.sort_unstable();
    segs.dedup();
    let n = nodes.points.len().min(nodes.params.len());
    if n + segs.len() > MAX_EDGE_NODES {
        return Err(fail(format!("more than {MAX_EDGE_NODES} nodes")));
    }
    let curve = match edge.curve {
        Curve::Line { .. } => None,
        _ => Some(CurveEval::new(&kernel::curve(edge.parameters()).map_err(|e| fail(e.to_string()))?).map_err(|e| fail(crate::eval_message(e)))?),
    };
    let (mut points, mut params) = (Vec::with_capacity(n + segs.len()), Vec::with_capacity(n + segs.len()));
    let mut next = segs.iter().copied().peekable();
    for k in 0..n {
        let (Some(&p), Some(&t)) = (nodes.points.get(k), nodes.params.get(k)) else { continue };
        points.push(p);
        params.push(t);
        if next.next_if_eq(&(k as u32)).is_none() {
            continue;
        }
        let (Some(&q), Some(&u)) = (nodes.points.get(k + 1), nodes.params.get(k + 1)) else { continue };
        let m = 0.5 * (t + u);
        if !(m > t.min(u) && m < t.max(u)) {
            continue;
        }
        let pm = match &curve {
            None => (p + q) * 0.5,
            Some(c) => c.point(m).filter(|p| p.is_finite()).ok_or_else(|| fail(format!("the curve does not evaluate at t = {m}")))?,
        };
        points.push(pm);
        params.push(m);
    }
    nodes.points = points;
    nodes.params = params;
    Ok(())
}

/// Edge `ei`'s nodes with a node put in at each of the curve parameters `ts` that lies strictly
/// inside a segment, on the curve (on a line, along its segment, as [`split_segments`] puts a
/// line's), in order: where the mesh path's shaping split a boundary side of a face of the edge,
/// so every face of it takes the node. Two faces splitting one side in a round give its
/// fraction each in its own metric, apart by their rounding: a parameter within [`NEAR`] of
/// its segment's length from a node, or from one put in before it, is the same node and left
/// out. Returns false, leaving the edge unchanged, if the optional shaping would exceed the
/// node limit. A curve which cannot be evaluated is still an error.
pub(crate) fn insert_at(b: &brep::Brep, ei: usize, nodes: &mut Nodes, ts: &[f64]) -> Result<bool> {
    insert(b, ei, nodes, ts, true)
}

/// Insert identity-deduplicated crossing requests, with no minimum spacing. Only parameters
/// strictly inside a segment whose evaluated points differ from its ends can add a node.
pub(crate) fn insert_crossings(
    b: &brep::Brep,
    ei: usize,
    nodes: &mut Nodes,
    ts: &[f64],
) -> Result<()> {
    insert(b, ei, nodes, ts, false).map(|_| ())
}

fn insert(b: &brep::Brep, ei: usize, nodes: &mut Nodes, ts: &[f64], shaping: bool) -> Result<bool> {
    let fail = |why: String| TessError::Failed(format!("tessellation: edge {ei}: {why}"));
    let edge = b.edges.get(ei).ok_or_else(|| fail("no such edge".into()))?;
    let mut ts: Vec<f64> = ts.iter().copied().filter(|t| t.is_finite()).collect();
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    let curve = match edge.curve {
        Curve::Line { .. } => None,
        _ => Some(CurveEval::new(&kernel::curve(edge.parameters()).map_err(|e| fail(e.to_string()))?).map_err(|e| fail(crate::eval_message(e)))?),
    };
    let n = nodes.points.len().min(nodes.params.len());
    let (mut points, mut params) = (Vec::new(), Vec::new());
    let mut next = ts.into_iter().peekable();
    let mut added = 0;
    for k in 0..n {
        let (Some(&p), Some(&t)) = (nodes.points.get(k), nodes.params.get(k)) else { continue };
        points.push(p);
        params.push(t);
        let (Some(&q), Some(&u)) = (nodes.points.get(k + 1), nodes.params.get(k + 1)) else { continue };
        // The last node of the segment so far: the one at `t`, then each put in.
        let mut last = t;
        while let Some(m) = next.next_if(|m| *m < u) {
            let near = if shaping { NEAR * (u - t) } else { 0.0 };
            if !(m - last > near && u - m > near) {
                continue;
            }
            let pm = match &curve {
                None => p + (q - p) * ((m - t) / (u - t)),
                Some(c) => c.point(m).filter(|p| p.is_finite()).ok_or_else(|| fail(format!("the curve does not evaluate at t = {m}")))?,
            };
            // Exact equality protects against a parameter step that evaluates to an existing
            // endpoint or the preceding inserted point: neither can form a new mesh side.
            if pm == p || pm == q || points.last() == Some(&pm) {
                continue;
            }
            last = m;
            if n + added >= MAX_EDGE_NODES {
                return if shaping { Ok(false) } else { Err(fail(format!("more than {MAX_EDGE_NODES} nodes"))) };
            }
            added += 1;
            points.push(pm);
            params.push(m);
        }
    }
    nodes.points = points;
    nodes.params = params;
    Ok(true)
}

/// Edge `ei`'s nodes with `add` (each a parameter strictly inside a segment and the point there)
/// put in, in order, each marked as snapped: the point is another edge's node within the chord
/// tolerance of this edge's chord there (the edges touch), so the two edges share it. A parameter
/// that is not strictly between its segment's two (a node already there) is left out. More than
/// [`MAX_EDGE_NODES`] nodes is an error naming the edge.
pub(crate) fn snap(ei: usize, nodes: &mut Nodes, add: &[(f64, Vec3)]) -> Result<()> {
    let mut add: Vec<(f64, Vec3)> = add.iter().copied().filter(|(t, p)| t.is_finite() && p.is_finite()).collect();
    add.sort_by(|a, b| a.0.total_cmp(&b.0));
    add.dedup_by(|a, b| a.0 == b.0);
    if nodes.points.len() + add.len() > MAX_EDGE_NODES {
        return Err(TessError::Failed(format!("tessellation: edge {ei}: more than {MAX_EDGE_NODES} nodes")));
    }
    let n = nodes.points.len().min(nodes.params.len());
    let (mut points, mut params) = (Vec::with_capacity(n + add.len()), Vec::with_capacity(n + add.len()));
    let mut next = add.iter().peekable();
    for k in 0..n {
        let (Some(&p), Some(&t)) = (nodes.points.get(k), nodes.params.get(k)) else { continue };
        points.push(p);
        params.push(t);
        let Some(&u) = nodes.params.get(k + 1) else { continue };
        while let Some(&&(m, q)) = next.peek() {
            if m >= u {
                break;
            }
            next.next();
            if m > t {
                points.push(q);
                params.push(m);
                nodes.snapped.push(m);
            }
        }
    }
    nodes.points = points;
    nodes.params = params;
    Ok(())
}

/// Angle (radians) between two directions; zero when either is empty or not finite. Each is first
/// scaled by its largest component, so a derivative as long as 1e160 (a spline on a knot span of
/// 1e-160) gives its direction rather than an overflowed length.
pub(crate) fn turn(a: Vec3, b: Vec3) -> f64 {
    let unit = |v: Vec3| {
        // `max` passes over a NaN, so each component is checked on its own.
        let finite = v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let m = v.x.abs().max(v.y.abs()).max(v.z.abs());
        (finite && m > 0.0).then(|| Vec3::new(v.x / m, v.y / m, v.z / m))
    };
    let (Some(a), Some(b)) = (unit(a), unit(b)) else {
        return 0.0;
    };
    det::acos((a.dot(b) / (a.len() * b.len())).clamp(-1.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A direction's angle does not depend on its length: a derivative of 1e160 along a chord
    /// turns 0 from it, not a quarter turn (its squared length overflowed before), and the
    /// angles of ordinary and tiny vectors are kept. A direction that is not finite, also with
    /// one NaN component, turns 0 (none is known), never NaN.
    #[test]
    fn a_turn_is_the_same_whatever_the_lengths() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(turn(Vec3::new(1e160, 0.0, 0.0), x), 0.0);
        let quarter = turn(Vec3::new(0.0, 1e160, 0.0), x);
        assert!((quarter - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{quarter}");
        let tiny = turn(Vec3::new(1e-300, 1e-300, 0.0), x);
        assert!((tiny - std::f64::consts::FRAC_PI_4).abs() < 1e-12, "{tiny}");
        let subnormal = turn(Vec3::new(1e-310, 0.0, 0.0), x);
        assert_eq!(subnormal, 0.0, "a subnormal direction is still a direction");
        assert_eq!(turn(Vec3::new(f64::INFINITY, 0.0, 0.0), x), 0.0);
        assert_eq!(turn(Vec3::new(f64::NAN, 1.0, 0.0), x), 0.0);
    }

    fn sample(b: &brep::Brep, ei: usize, rules: &Rules, h: f64) -> Nodes {
        match sample_edge(b, ei, rules, h) {
            Ok(n) => n,
            Err(e) => panic!("{e}"),
        }
    }

    fn ends(b: &brep::Brep, ei: usize) -> [Vec3; 2] {
        b.edges[ei].vertices.map(|v| {
            let p = b.vertices[v as usize].point;
            Vec3::new(p[0], p[1], p[2])
        })
    }

    #[test]
    fn a_line_with_no_side_limit_keeps_both_finite_vertices() {
        let mut b = crate::fixtures::fixture("cylinder_r10_h5");
        let edge = b.edges.iter().position(|e| matches!(e.curve, Curve::Line { .. })).unwrap();
        let [a, z] = b.edges[edge].vertices.map(|i| i as usize);
        let want = [[-1e200, 0.0, 0.0], [1e200, 0.0, 0.0]];
        b.vertices[a].point = want[0];
        b.vertices[z].point = want[1];
        let tol = crate::MeshTolerance::chord(0.01);
        assert_eq!(crate::edge_curve_points(&b, edge, tol, 0.0).unwrap(), want);

        b.vertices[z].point[0] = f64::INFINITY;
        assert!(crate::edge_curve_points(&b, edge, tol, 0.0).is_err());
    }

    #[test]
    fn circle_edges_are_within_tolerance_and_end_on_vertices() {
        let cyl = crate::fixtures::fixture("cylinder_r10_h5");
        for tol in [0.1, 0.01, 0.001] {
            for (ei, e) in cyl.edges.iter().enumerate() {
                let pts: Vec<_> = crate::edge_curve_points(&cyl, ei, crate::MeshTolerance::chord(tol), 0.0)
                    .unwrap()
                    .into_iter()
                    .map(|[x, y, z]| Vec3::new(x, y, z))
                    .collect();
                assert!(pts.len() >= 2);
                let [front, back] = ends(&cyl, ei);
                assert_eq!(pts.first().copied(), Some(front));
                assert_eq!(pts.last().copied(), Some(back));
                if matches!(e.curve, Curve::Line { .. }) {
                    assert_eq!(pts.len(), 2);
                    continue;
                }
                // Circle of radius 10: every chord's middle sags at most `tol` (plus rounding).
                for w in pts.windows(2) {
                    let m = (w[0] + w[1]) * 0.5;
                    let r = (m.x * m.x + m.y * m.y).sqrt();
                    assert!(10.0 - r <= tol * 1.0001, "sag {} at tol {tol}", 10.0 - r);
                }
            }
        }
    }

    #[test]
    fn edges_are_split_to_the_side_length_and_turn() {
        let cyl = crate::fixtures::fixture("cylinder_r10_h5");
        for (ei, e) in cyl.edges.iter().enumerate() {
            let pts = sample(&cyl, ei, &Rules { tol: 1.0, max_len: f64::INFINITY, turn: None, focus: None }, 1.2).points;
            for w in pts.windows(2) {
                assert!(w[0].dist(w[1]) <= 1.2 + 1e-9, "side {}", w[0].dist(w[1]));
            }
            if matches!(e.curve, Curve::Line { .. }) {
                // 5 mm in sides of at most 1.2: five equal sides.
                assert_eq!(pts.len(), 6);
            }
            // The ends are the vertices' own points, to the last bit.
            let [front, back] = ends(&cyl, ei);
            assert_eq!(pts.first().copied(), Some(front));
            assert_eq!(pts.last().copied(), Some(back));
        }
        // A coarse tolerance alone would leave a few long chords; a 30° facet angle keeps every
        // side within 30° of arc: at least 12 around each of the two circles.
        let thirty =
            Rules { tol: 5.0, max_len: f64::INFINITY, turn: Some(crate::mesher::size::Turn { angle: std::f64::consts::PI / 6.0, floor: 0.0 }), focus: None };
        let sides: usize = (0..cyl.edges.len())
            .filter(|&ei| !matches!(cyl.edges[ei].curve, Curve::Line { .. }))
            .map(|ei| sample(&cyl, ei, &thirty, f64::INFINITY).points.len() - 1)
            .sum();
        assert!(sides >= 24, "{sides}");
    }

    /// #36433: the cubic B-spline along x from 0 to 8 on `n` control points at even knots, point
    /// `at` raised `h`, all others on the line: a bump `2 h / 3` high (a cubic basis function's
    /// peak at even knots) and 4 spans wide.
    fn bumped(n: usize, at: usize, h: f64) -> Curve {
        let last = n - 3;
        let mut knots = vec![0.0; 3];
        knots.extend((0..=last).map(|i| 8.0 * i as f64 / last as f64));
        knots.extend([8.0; 3]);
        let points = (0..n).map(|i| [(knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0, if i == at { h } else { 0.0 }, 0.0]).collect();
        Curve::Spline { knots, points }
    }

    #[test]
    fn a_narrow_bump_between_a_spline_s_quarter_points_is_drawn() {
        let points = |c: &Curve, tol: f64| crate::curve_points(c, [0.0, 8.0], crate::MeshTolerance::chord(tol)).unwrap();
        for (n, at) in [(201, 71), (201, 90), (400, 141), (499, 260)] {
            let pts = points(&bumped(n, at, 0.3), 0.01);
            let top = pts.iter().map(|p| p[1]).fold(0.0, f64::max);
            assert!((top - 0.2).abs() <= 0.0105, "{n} {at}: drawn {top} high");
            // The area under the bump is `h` times the knots' spacing, however it is cut.
            let area: f64 = pts.windows(2).map(|w| (w[1][0] - w[0][0]) * (w[0][1] + w[1][1]) / 2.0).sum();
            let spacing = 8.0 / (n - 3) as f64;
            assert!((area - 0.3 * spacing).abs() < 0.0105 * 4.0 * spacing, "{n} {at}: area {area}");
            assert!(pts.len() < 60, "{n} {at}: {} points", pts.len());
        }
        // A flat one is one chord, and so is one whose bump is within the tolerance.
        assert_eq!(points(&bumped(201, 71, 0.0), 0.01).len(), 2);
        assert_eq!(points(&bumped(201, 71, 0.0149), 0.01).len(), 2);
        assert!(points(&bumped(201, 71, 0.017), 0.01).len() > 2);
    }

    /// The nodes of every edge where two curved faces meet carry their curve parameters: each
    /// face's pcurve of the edge puts each node on that face's surface, at the node.
    #[test]
    fn edge_nodes_carry_their_parameters_on_both_faces() {
        // A pin with a cross hole cut through it.
        let body = crate::fixtures::fixture("cylinder_with_cross_hole");
        let rules = Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus: None };
        let curved = |f: u32| !matches!(body.faces[f as usize].surface, brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. });
        let (mut edges, mut checked) = (0, 0);
        for (ei, e) in body.edges.iter().enumerate() {
            if e.uses.len() != 2 || !e.uses.iter().all(|u| curved(u.face)) {
                continue;
            }
            let n = sample(&body, ei, &rules, f64::INFINITY);
            edges += 1;
            for u in &e.uses {
                let face = &body.faces[u.face as usize];
                let brep::Loop::Edges { edges: loop_edges } = &face.loops[u.r#loop as usize] else { panic!("an edge loop") };
                let oe = &loop_edges[u.position as usize];
                let Ok((s, map)) = crate::mesher::surface::eval_surface(face.parameters(), face.domain) else { panic!("evaluates") };
                for (t, p) in n.params.iter().zip(&n.points) {
                    let Some(q) = solidcore_convert::curve2(&oe.pcurve).eval(*t) else { panic!("pcurve at {t}") };
                    let q = map.to_eval(q);
                    let Some((at, _, _)) = s.derivs(q[0], q[1]).map(crate::vec::k3) else { panic!("evaluates") };
                    assert!(at.dist(*p) < 1e-6 + e.tolerance, "{at:?} vs {p:?}");
                    checked += 1;
                }
            }
        }
        assert!(edges > 0 && checked > 20, "{edges} edges, {checked} nodes");
    }

    /// #35050: when a long curved edge reaches `MAX_EDGE_NODES`, worst-first bisection distributes
    /// nodes evenly across the whole parameter range instead of refining only the start and leaving
    /// multi-turn chords on the tail.
    #[test]
    fn capped_bisection_distributes_nodes_across_the_whole_curve() {
        let turns = 40.3;
        let at = |t: f64| -> Result<Vec3> {
            let a = turns * std::f64::consts::TAU * t;
            Ok(Vec3::new(11.0 * det::cos(a), 11.0 * det::sin(a), 200.0 * t))
        };
        let ends = [at(0.0).unwrap(), at(1.0).unwrap()];
        let rules = Rules { tol: 2.5e-4, max_len: f64::INFINITY, turn: None, focus: None };
        let nodes = bisect(&at, &Between::POINTS, [0.0, 1.0], ends, 1, &rules, f64::INFINITY).unwrap();
        assert_eq!(nodes.points.len(), MAX_EDGE_NODES);
        assert!(nodes.params.windows(2).all(|w| w[0] < w[1]));
        let (cap, sag, _) = nodes.capped.expect("40-turn helix at 2.5e-4 hits MAX_EDGE_NODES");
        assert_eq!(cap, crate::EdgeCap::Nodes);
        assert!(sag < 1e-3, "expected uniform refinement sag < 1e-3, got {sag}");
        let mut quarters = [0usize; 4];
        for &t in &nodes.params {
            let q = ((t * 4.0) as usize).min(3);
            quarters[q] += 1;
        }
        for (i, &count) in quarters.iter().enumerate() {
            assert!(count >= MAX_EDGE_NODES / 8, "quarter {i} starved: {quarters:?}");
        }
    }

    /// In a plan finer in a box, a capped edge names the farthest any of its chords lies from the
    /// curve, not the sag that takes the most of its own tolerance: an arc outside the box sags
    /// 0.3 mm of the 0.4 mm allowed there, one inside it 0.009 mm of 0.01 mm, and a hairpin past
    /// them is what stops at the bound. Every chord is still within its place's tolerance.
    #[test]
    fn a_capped_edge_finer_in_a_box_names_its_farthest_chord() {
        let arc = |r: f64, sag: f64, s: f64| {
            let a = 2.0 * det::acos(1.0 - sag / r) * s;
            Vec3::new(r * det::sin(a), r * (1.0 - det::cos(a)), 0.0)
        };
        let from = arc(10.0, 0.3, 1.0);
        let near = from + Vec3::new(20.0, 0.0, 0.0);
        let bend = near + arc(1.0, 0.009, 1.0);
        let point = |t: f64| {
            let s = 4.0 * t;
            if s <= 1.0 {
                arc(10.0, 0.3, s)
            } else if s <= 2.0 {
                from + (near - from) * (s - 1.0)
            } else if s <= 3.0 {
                near + arc(1.0, 0.009, s - 2.0)
            } else {
                let s = s - 3.0;
                let out = if s < 1.0 / 3.0 { 3.0 * s } else { 1.0 - 3.0 * (s - 1.0 / 3.0) };
                bend + Vec3::new(0.0, 0.1 * out, 0.0)
            }
        };
        let at = |t: f64| -> Result<Vec3> { Ok(point(t)) };
        let b = solidcore_record::Vec3::new(near.x, near.y, near.z);
        let within = cad_geom::Aabb3 { min: b - solidcore_record::Vec3::new(1.0, 1.0, 1.0), max: b + solidcore_record::Vec3::new(1.0, 1.0, 1.0) };
        let focus = Some(crate::mesher::size::Focus { within, tol: 0.4, turn: None });
        let rules = Rules { tol: 0.01, max_len: f64::INFINITY, turn: None, focus };
        let nodes = bisect(&at, &Between::POINTS, [0.0, 1.0], [point(0.0), point(1.0)], 4, &rules, f64::INFINITY).unwrap();
        let (_, sag, _) = nodes.capped.expect("the hairpin never settles");
        assert!((sag - 0.3).abs() < 1e-9, "the farthest chord: {sag}");
        assert!((nodes.tol - 0.01).abs() < 1e-15 && nodes.held, "each within its own tolerance: {}", nodes.tol);
    }

    /// (#42225 review) A circle in the box of a plan with a chord ten times finer than outside and a facet
    /// angle of 30 degrees, where 10 hold outside: every chord keeps to both. By the box's own angle alone it
    /// was 32 chords of 11.25 degrees, coarser than the plan without the box makes it.
    #[test]
    fn a_chord_in_the_box_keeps_to_the_angle_outside_too() {
        use crate::mesher::size::{Focus, Turn};
        let tau = std::f64::consts::TAU;
        let point = |t: f64| Vec3::new(det::cos(tau * t), det::sin(tau * t), 0.0);
        let at = |t: f64| -> Result<Vec3> { Ok(point(t)) };
        let direction = |t: f64| Some(Vec3::new(-det::sin(tau * t), det::cos(tau * t), 0.0));
        let turn = |degrees: f64| Some(Turn { angle: degrees.to_radians(), floor: 0.0 });
        let corner = |x: f64| solidcore_record::Vec3::new(x, x, x);
        let focus = Some(Focus { within: cad_geom::Aabb3 { min: corner(-2.0), max: corner(2.0) }, tol: 0.1, turn: turn(10.0) });
        let chords = |rules: Rules, between: &Between<'_>| {
            let nodes = bisect(&at, between, [0.0, 1.0], [point(0.0), point(1.0)], 4, &rules, f64::INFINITY).unwrap();
            assert!(nodes.capped.is_none());
            nodes.points.len() - 1
        };
        let directed = Between { direction: &direction, strays: &|_, _| false };
        for between in [&directed, &Between::POINTS] {
            assert_eq!(chords(Rules { tol: 0.01, max_len: f64::INFINITY, turn: turn(30.0), focus }, between), 64);
            assert_eq!(chords(Rules { tol: 0.1, max_len: f64::INFINITY, turn: turn(10.0), focus: None }, between), 64);
            assert_eq!(chords(Rules { tol: 0.01, max_len: f64::INFINITY, turn: turn(30.0), focus: None }, between), 32);
        }
    }

    /// #33085: four whole turns of a coil (radius 8, lead 5, the crest helix of the reported ball
    /// screw) taken from one segment, at the display's chord of 0.8 mm and its facet angle. Its
    /// quarter points and middle fall at whole turns, back on the chord, so on points alone the
    /// four turns stayed one 20 mm chord through the coil. With the coil's direction at the
    /// middle checked, every chord stays within the tolerance of the coil along its whole length
    /// (checked at 64 points of each), and no chord spans more than a quarter turn: with the
    /// facet angle, and without it, as a crowded face's relaxed rules sample its edges.
    #[test]
    fn a_coil_taken_whole_turns_at_a_time_is_followed_by_its_chords() {
        use crate::tolerance::ToleranceRules as _;
        let (r, lead, turns) = (8.0, 5.0, 4.0);
        let tau = std::f64::consts::TAU;
        let point = |t: f64| Vec3::new(r * det::cos(tau * t), lead * t, r * det::sin(tau * t));
        let at = |t: f64| -> Result<Vec3> { Ok(point(t)) };
        let direction = |t: f64| Some(Vec3::new(-r * tau * det::sin(tau * t), lead, r * tau * det::cos(tau * t)));
        let (tol, turn) = crate::MeshTolerance { chord: 0.8, angle: Some(crate::DISPLAY_ANGLE) }.rules(0.0);
        for turn in [turn, None] {
            let rules = Rules { tol, max_len: f64::INFINITY, turn, focus: None };
            let between = Between { direction: &direction, strays: &|_, _| false };
            let nodes = bisect(&at, &between, [0.0, turns], [point(0.0), point(turns)], 1, &rules, f64::INFINITY).unwrap();
            assert!(nodes.capped.is_none());
            let mut worst = 0.0f64;
            for (w, p) in nodes.params.windows(2).zip(nodes.points.windows(2)) {
                assert!(w[1] - w[0] <= 0.25 + 1e-9, "a chord spans {} of a turn", w[1] - w[0]);
                for k in 0..=64 {
                    let t = w[0] + (w[1] - w[0]) * f64::from(k) / 64.0;
                    worst = worst.max(point(t).dist_to_segment(p[0], p[1]));
                }
            }
            assert!(worst <= tol * (1.0 + 1e-9), "a chord lies {worst} mm off the coil (tolerance {tol})");
            assert!(nodes.points.len() > 4 * 4, "{} nodes", nodes.points.len());
            // With no direction (the mesh path's sampling, as before the rule) the four turns stay
            // one chord: the rule alone splits it, so an export is left as it was.
            let undirected = bisect(&at, &Between::POINTS, [0.0, turns], [point(0.0), point(turns)], 1, &rules, f64::INFINITY).unwrap();
            assert_eq!(undirected.points.len(), 2, "points alone see no sag on whole turns");
        }
    }
}

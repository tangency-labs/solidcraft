//! 3D sketch curves from the model: curves projected onto faces (on their display meshes), the
//! sides an intersection curve is taken on (bodies, faces and other sketches' curves), and spun profiles.

use std::collections::BTreeMap;

use cad_geom::vec_geom::line_point_distance;
use cad_values::{Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{LinkSource, WireCurve};

use crate::eval::ModelState;
use crate::hole_reference::{exact_face_distances, nearest_exact_face, not_stopped};

/// The body of a body or face reference and, for a face reference, the faces (indices in the
/// body's face order) of the freeform surface its face is part of ([`smooth_patch`]), on the named
/// body or else the one picked ([`picked_face`]), so a spline wall of one face per span meets as a
/// whole (#9009). A mesh body has no faces to choose from: it is taken whole, for the kernel to refuse.
fn part_of<'a>(st: &'a ModelState, src: &LinkSource) -> crate::Result<Option<(&'a crate::ModelBody, Option<Vec<usize>>)>> {
    Ok(match src {
        LinkSource::Body { body } => st.body(body).map(|b| (b, None)),
        LinkSource::Face { body, at } => match st.body(body) {
            Some(b) if b.body.is_mesh() => Some((b, None)),
            named => {
                let among: Vec<&crate::ModelBody> = named.map_or_else(|| st.bodies.iter().filter(|b| !b.body.is_mesh()).collect(), |b| vec![b]);
                picked_face(&among, *at)?.map(|(b, f)| (b, Some(smooth_patch(&b.body, f))))
            }
        },
        _ => None,
    })
}

/// The face of the bodies `among` that the saved point `at` was picked on, by its distance to the
/// exact faces, never to display triangles: those leave a curved wall by more than a point on it
/// can be from the face across an edge (#40364).
///
/// A click saves a point of a display triangle. A flat face's triangles lie in it, so a point off
/// every face, but no further than its body's triangles stand off a curved one, was clicked on a
/// curved face, even where the flat face across an edge is nearer. A point further off, on a model
/// changed since, is on the nearest face of all; of faces as near, the first.
pub(crate) fn picked_face<'a>(among: &[&'a crate::ModelBody], at: Vec3) -> crate::Result<Option<(&'a crate::ModelBody, usize)>> {
    let mut hits: Vec<(u8, f64, &'a crate::ModelBody, usize)> = Vec::new();
    for &b in among {
        // Each body by its own triangles: a large one elsewhere says nothing about this one's.
        let reach = b.display_tol();
        for (face, distance) in faces_near(b, at, reach)? {
            let rank = if distance <= b.body.tolerance() { 0 } else { 1 + u8::from(b.body.planar_face(face).is_some()) };
            hits.push((rank, distance, b, face));
        }
    }
    // A pass over a body does not see a stop, and one stopped may have measured only some faces.
    not_stopped()?;
    if hits.is_empty() {
        for &b in among {
            let near = match nearest_in_one_pass(b, at) {
                None => nearest_exact_face(b, at, f64::INFINITY)?,
                near => near,
            };
            hits.extend(near.map(|(distance, face)| (0, distance, b, face)));
        }
    }
    Ok(hits.into_iter().min_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1))).map(|(_, _, b, face)| (b, face)))
}

/// The faces of `b` within `reach` of `at`, with their distances. A body the kernel can't measure in
/// one pass is measured face by face, so another body's hit doesn't hide it, unless its nearest
/// face is known to be further away.
fn faces_near(b: &crate::ModelBody, at: Vec3, reach: f64) -> crate::Result<Vec<(usize, f64)>> {
    if let Ok(near) = b.body.faces_within(at, reach) {
        return Ok(near);
    }
    if nearest_in_one_pass(b, at).is_some_and(|(distance, _)| distance > reach) {
        return Ok(Vec::new());
    }
    Ok(exact_face_distances(b, at, f64::INFINITY)?.into_iter().filter(|(_, distance)| *distance <= reach).collect())
}

/// The face of `b` nearest `at` and its distance, all faces measured in one pass, where a call for
/// each face takes far longer on a body of many. None where the kernel gives none, or one further
/// than 100 times the body's size: past that it does not look at every face.
fn nearest_in_one_pass(b: &crate::ModelBody, at: Vec3) -> Option<(f64, usize)> {
    b.body.nearest_face(at).filter(|(distance, _)| *distance <= 100. * b.body.size())
}

/// The faces one freeform surface with `face` makes, sorted: `face` and the spline faces joined to
/// it at least tangentially (G1, measured on the exact surfaces), never across a crease. A
/// fit-point spline's wall is one face per span, and a pick on any span means the whole wall; a
/// plane, a fillet or any other analytic face is the face alone, as are faces whose seams cannot
/// be measured.
fn smooth_patch(body: &crate::kernel::Body, face: usize) -> Vec<usize> {
    // The kernel's own label: no surface is read or copied to tell a spline face.
    let freeform = |f: usize| crate::kernel::face_label(body, f) == crate::kernel::FaceLabel::Spline;
    if !freeform(face) {
        return vec![face];
    }
    let topology = body.topology();
    // The two-sided edges between freeform faces, the only seams worth measuring.
    let between: Vec<(usize, [usize; 2])> = (0..topology.edge_count())
        .filter_map(|ei| {
            let mut fs: Vec<usize> = topology.edge_uses(ei).into_iter().flatten().map(|u| u.face as usize).collect();
            fs.sort_unstable();
            fs.dedup();
            match fs[..] {
                [x, y] if freeform(x) && freeform(y) => Some((ei, [x, y])),
                _ => None,
            }
        })
        .collect();
    let edges: Vec<usize> = between.iter().map(|(ei, _)| *ei).collect();
    let tangent: std::collections::BTreeSet<usize> = if edges.is_empty() {
        Default::default()
    } else {
        crate::kernel::seam_diagnostics(body, &edges, crate::kernel::MIN_SAMPLES, crate::kernel::ContinuityTolerances::default())
            .map(|rep| {
                rep.seams
                    .iter()
                    .filter(|s| matches!(s.verdict, crate::kernel::SeamVerdict::Smooth | crate::kernel::SeamVerdict::CurvatureJump))
                    .map(|s| s.edge)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut patch = std::collections::BTreeSet::from([face]);
    let mut todo = vec![face];
    while let Some(f) = todo.pop() {
        for (_, pair) in between.iter().filter(|(ei, pair)| tangent.contains(ei) && pair.contains(&f)) {
            for next in pair {
                if patch.insert(*next) {
                    todo.push(*next);
                }
            }
        }
    }
    patch.into_iter().collect()
}

/// One side of an intersection curve: a body (or a face patch of it), or curves of another sketch.
enum Side<'a> {
    Part(&'a crate::ModelBody, Option<Vec<usize>>),
    Curves(View),
}

/// Curves of a sketch that stand for their extrusion along its normal: each a chain of its own, so
/// that neither their order nor the way each was drawn matters.
struct View {
    sketch: u64,
    plane: Plane,
    chains: Vec<Vec<Seg2>>,
    pts: Vec<Vec3>,
    /// One of the curves that is not a line, an arc or a circle, if any.
    bent: Option<String>,
}

fn side_of<'a>(st: &'a ModelState, src: &LinkSource) -> crate::Result<Option<Side<'a>>> {
    Ok(match src {
        LinkSource::SketchCurve { sketch, curve } => Some(Side::Curves(view_of(st, *sketch, std::slice::from_ref(curve))?)),
        LinkSource::SketchCurves { sketch, curves } => Some(Side::Curves(view_of(st, *sketch, curves)?)),
        _ => part_of(st, src)?.map(|(b, f)| Side::Part(b, f)),
    })
}

/// The `curves` of `sketch`. One gone of several is an error, as is a gap between them or a branch:
/// the others alone would give a curve that ends early.
fn view_of(st: &ModelState, sketch: u64, curves: &[String]) -> crate::Result<View> {
    let mut view = View { sketch, plane: Plane::XY, chains: Vec::new(), pts: Vec::new(), bent: None };
    let mut ends = Vec::new();
    for curve in curves {
        let gone = || crate::DocError::Unknown(format!("sketch curve {curve} no longer exists"));
        let ss = st.sketch(sketch).ok_or_else(gone)?;
        let ci = ss.sketch.curve_index(curve).ok_or_else(gone)?;
        if ss.sketch.shape(ci).is_none() {
            view.bent = Some(curve.clone());
        }
        let segs = ss.sketch.segs(ci);
        let exact = ss.sketch.exact_segs(ci).unwrap_or_else(|| segs.clone());
        let pts: Vec<Vec3> = segs.iter().flat_map(|s| s.polyline(1e-3)).map(|p| ss.plane.to_world(p)).collect();
        let (Some(first), Some(last), true) = (exact.first(), exact.last(), pts.len() >= 2) else { return Err(gone()) };
        ends.push([first.start(), last.end()]);
        view.plane = ss.plane;
        view.chains.push(exact);
        view.pts.extend(pts);
    }
    if !one_chain(&ends) {
        return Err(crate::DocError::Invalid(format!(
            "the sketch curves {} do not form one chain: they must meet end to end, without a branch",
            curves.join(", ")
        )));
    }
    Ok(view)
}

/// Whether curves with these two ends each run on from one to the next as one chain, open or closed,
/// with no gap and no branch. Ends this near are joined in a surface's chain too.
fn one_chain(ends: &[[Vec2; 2]]) -> bool {
    let near = |p: Vec2, q: Vec2| p.dist(q) <= 1e-6;
    let branches = ends.iter().flatten().any(|p| ends.iter().flatten().filter(|q| near(*p, **q)).count() > 2);
    let mut left = ends.to_vec();
    let Some([mut head, mut tail]) = left.pop() else { return false };
    while let Some(i) = left.iter().position(|e| e.iter().any(|p| near(*p, head) || near(*p, tail))) {
        let [s, e] = left.swap_remove(i);
        if near(s, tail) {
            tail = e;
        } else if near(e, tail) {
            tail = s;
        } else {
            head = if near(s, head) { e } else { s };
        }
    }
    left.is_empty() && !branches
}

impl View {
    /// Whether the wall over a free end of the curves (one no other of them goes on from) runs
    /// through `p`, within `tol`.
    fn ends_at(&self, p: Vec3, tol: f64) -> bool {
        let foot = self.plane.to_local(p);
        let ends = self.chains.iter().filter_map(|c| c.first().zip(c.last())).flat_map(|(a, b)| [a.start(), b.end()]);
        // The other end of a closed curve is an end here too, so a curve that closes has none.
        ends.filter(|e| e.dist(foot) < tol).count() == 1
    }

    /// Whether the wall over an end of one of the curves runs along an edge of `part`, within `tol`.
    /// The imprint leaves that line out of the curve.
    fn end_along_an_edge(&self, (body, faces): Part, tol: f64) -> bool {
        let up = self.plane.normal();
        let query = crate::kernel::query::Query::of(body);
        let ends: Vec<Vec3> = self
            .chains
            .iter()
            .filter_map(|c| c.first().zip(c.last()))
            .flat_map(|(a, b)| [a.start(), b.end()])
            .map(|e| self.plane.to_world(e))
            .collect();
        (0..query.record().edges.len()).filter(|e| faces.is_none_or(|f| query.edge_faces(*e).iter().any(|x| f.contains(x)))).any(|e| {
            let Some([t0, t1]) = query.edge_interval(e) else { return false };
            let at: Option<Vec<Vec3>> = [0.2, 0.4, 0.7].iter().map(|t| Some(query.edge_at(e, t0 + (t1 - t0) * t)?.0)).collect();
            at.is_some_and(|at| ends.iter().any(|foot| at.iter().all(|p| line_point_distance(*foot, up, *p) < tol)))
        })
    }
}

/// Where a curve of two views ends because one of them does while the other runs on: the point,
/// the sketch whose curves end there and the other one.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortView {
    pub at: Vec3,
    pub ends: u64,
    pub runs_on: u64,
}

/// The ends of the `wires` the views `a` and `b` meet in where only one of the two ends.
pub fn short_views(st: &ModelState, a: &LinkSource, b: &LinkSource, wires: &[&[Vec3]]) -> crate::Result<Vec<ShortView>> {
    let (Some(Side::Curves(a)), Some(Side::Curves(b))) = (side_of(st, a)?, side_of(st, b)?) else { return Ok(Vec::new()) };
    let Some((lo, hi)) = bounds_of(a.pts.iter().chain(&b.pts)) else { return Ok(Vec::new()) };
    let tol = ((hi - lo).len() * 1e-5).max(1e-5);
    let open = wires.iter().filter_map(|w| Some([*w.first()?, *w.last()?])).filter(|[s, e]| s.dist(*e) > tol);
    Ok(open
        .flatten()
        .filter_map(|at| match (a.ends_at(at, tol), b.ends_at(at, tol)) {
            (true, false) => Some(ShortView { at, ends: a.sketch, runs_on: b.sketch }),
            (false, true) => Some(ShortView { at, ends: b.sketch, runs_on: a.sketch }),
            _ => None,
        })
        .collect())
}

/// Bounds of a point set; `None` when empty or not finite.
fn bounds_of<'a>(pts: impl IntoIterator<Item = &'a Vec3>) -> Option<(Vec3, Vec3)> {
    let mut it = pts.into_iter();
    let first = *it.next()?;
    let (lo, hi) = it.fold((first, first), |(l, h), p| (l.min(*p), h.max(*p)));
    (lo.is_finite() && hi.is_finite()).then_some((lo, hi))
}

/// The offsets along `plane`'s unit normal `n` that cover the box `lo`..`hi`, padded.
fn span_over(plane: &Plane, n: Vec3, lo: Vec3, hi: Vec3) -> (f64, f64) {
    let corners =
        (0..8).map(|i| Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z }));
    let (s0, s1) = corners.map(|c| (c - plane.origin).dot(n)).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), s| (l.min(s), h.max(s)));
    let pad = (hi - lo).len() * 0.02 + 1e-3;
    (s0 - pad, s1 + pad)
}

/// Where intersection sides `a` and `b` meet, as whole curves ([`join_meeting`]): the edges
/// SMLib's imprint of each by the other makes, each its exact record curve, its points at the
/// display tolerance. A sketch's curves stand in for their extrusion along its normal, both ways and
/// as far as the other side reaches: a sheet made here for this alone and never added to the model
/// (#11048).
pub(crate) fn meeting(st: &ModelState, a: &LinkSource, b: &LinkSource) -> crate::Result<Vec<(Vec<Vec3>, Vec<WireCurve>)>> {
    let lost = |s: &LinkSource| crate::DocError::Unknown(format!("{} no longer exists", s.describe()));
    let (sa, sb) = (side_of(st, a)?.ok_or_else(|| lost(a))?, side_of(st, b)?.ok_or_else(|| lost(b))?);
    let unit = |p: &Plane, s: &LinkSource| p.normal().normalized().ok_or_else(|| lost(s));
    // How far each view is swept: across the other side's bounds, or for two views as far as a
    // crossing can lie (a + s·na = b + t·nb with a, b within the curves' bounds, so |s|·sin ≤ |a − b|).
    let (ra, rb) = match (&sa, &sb) {
        (Side::Curves(va), Side::Curves(vb)) => {
            let sin = unit(&va.plane, a)?.cross(unit(&vb.plane, b)?).len();
            if sin < 1e-6 {
                return Err(crate::DocError::Invalid("the two curves' sketches are parallel, so their extrusions never cross in a curve".into()));
            }
            let (lo, hi) = bounds_of(va.pts.iter().chain(&vb.pts)).ok_or_else(|| lost(a))?;
            let reach = (hi - lo).len() / sin * 1.05 + 1e-3;
            ((-reach, reach), (-reach, reach))
        }
        (Side::Curves(v), Side::Part(mb, _)) => {
            let m = mb.body.exact_bounds()?;
            (span_over(&v.plane, unit(&v.plane, a)?, m.min, m.max), (0.0, 0.0))
        }
        (Side::Part(mb, _), Side::Curves(v)) => {
            let m = mb.body.exact_bounds()?;
            ((0.0, 0.0), span_over(&v.plane, unit(&v.plane, b)?, m.min, m.max))
        }
        (Side::Part(..), Side::Part(..)) => ((0.0, 0.0), (0.0, 0.0)),
    };
    // A sheet for each curve: one of curves that cross each other would cut itself, and the imprint
    // leaves parts of such a sheet out without a word.
    let sheets = |s: &Side, (s0, s1): (f64, f64)| -> crate::Result<Vec<crate::kernel::Body>> {
        let Side::Curves(v) = s else { return Ok(Vec::new()) };
        v.chains.iter().map(|c| Ok(crate::kernel::extrude_sheet(&v.plane, std::slice::from_ref(c), s0, s1)?)).collect()
    };
    let (ka, kb) = (sheets(&sa, ra)?, sheets(&sb, rb)?);
    let (pa, pb) = (bodies_of(&sa, &ka), bodies_of(&sb, &kb));
    let most = |of: fn(&crate::kernel::Body) -> f64| pa.iter().chain(&pb).map(|(k, _)| of(k)).fold(0.0, f64::max);
    let size = most(crate::kernel::Body::size);
    let chord = (size * 1e-3).max(1e-3);
    // The pieces end at the imprint's shared vertices, which the kernel places within its
    // intersection tolerance; ten times that, as when it sews sheets, joins them and nothing else.
    let tol = 10.0 * most(crate::kernel::Body::tolerance).max(1e-9);
    let size = size.max(1.0);
    let listed = [a, b].iter().any(|s| matches!(s, LinkSource::SketchCurves { .. }));
    // The imprint leaves parts of a sheet out that cuts itself, as a spline's can on either side.
    let bent = [&sa, &sb].into_iter().find_map(|s| if let Side::Curves(v) = s { v.bent.as_ref() } else { None });
    if let (true, Some(curve)) = (listed, bent) {
        return Err(crate::DocError::Invalid(format!(
            "curves listed together only go with lines, arcs and circles, on both sides, and {curve} is none of these"
        )));
    }
    if let (true, (Side::Curves(v), Side::Part(..)) | (Side::Part(..), Side::Curves(v))) = (listed, (&sa, &sb)) {
        let part = if matches!(sa, Side::Part(..)) { pa.first() } else { pb.first() };
        if part.is_some_and(|part| v.end_along_an_edge(*part, tol)) {
            return Err(crate::DocError::Invalid("one of the curves listed together ends on an edge (or the seam of a round face) of the body that the extrusion runs along, and that part of the curve would be missing: end it beside the edge".into()));
        }
    }
    let mut edges = Vec::new();
    for (x, y) in pa.iter().flat_map(|x| pb.iter().map(move |y| (x, y))) {
        let more = crate::kernel::meeting_edges(x.0, x.1, y.0, y.1, chord)?;
        // What they share there is an area, whose outline would pass for a curve.
        if listed && more.iter().any(|e| on_both(*x, *y, e, tol)) {
            return Err(not_one_curve("an area"));
        }
        // Two sheets that end at the same joint both give the line over it.
        let new: Vec<_> = more.into_iter().filter(|e| !edges.iter().any(|o| same_line(o, e, tol))).collect();
        edges.extend(new);
    }
    let mut wires = if listed { join_listed(edges, tol)? } else { join_meeting(edges, tol) };
    // Each piece without the joints it runs through smoothly: the same curve on fewer control
    // points, the moves within rounding of the bodies' size.
    for (_, curves) in &mut wires {
        for piece in curves.iter_mut() {
            piece.curve = without_smooth_joints(&piece.curve, 1e-9 * size);
        }
    }
    Ok(wires)
}

/// `curve` without the joints it runs through smoothly (within `tolerance`), or `curve` itself
/// where the kernel refuses it (an unclamped spline, a line): the piece is kept as it is, so an
/// intersection or projection that was made is never refused for it.
pub(crate) fn without_smooth_joints(
    curve: &solidcraft_kernel::api::record::brep::Curve,
    tolerance: f64,
) -> solidcraft_kernel::api::record::brep::Curve {
    crate::kernel::curves::without_smooth_joints(curve, tolerance).unwrap_or_else(|_| curve.clone())
}

/// A kernel body, or the faces of it that count.
type Part<'b> = (&'b crate::kernel::Body, Option<&'b [usize]>);

/// The kernel bodies a side is intersected as: its model body (and face patch), or its curves' `sheets`.
fn bodies_of<'b>(side: &'b Side<'b>, sheets: &'b [crate::kernel::Body]) -> Vec<Part<'b>> {
    match side {
        Side::Part(mb, f) => vec![(&mb.body, f.as_deref())],
        Side::Curves(_) => sheets.iter().map(|k| (k, None)).collect(),
    }
}

/// The point of `e` at the fraction `at` of its interval.
fn inner(e: &crate::kernel::MeetingEdge, at: f64) -> Option<Vec3> {
    use crate::kernel::curves::{CurveAt, CurveOrder, curve_at};
    let [t0, t1] = e.interval;
    match curve_at(&e.curve, t0 + (t1 - t0) * at, CurveOrder::Point) {
        Ok(Some(CurveAt::Point(p))) => Some(p),
        _ => None,
    }
}

/// Whether `e` runs in a face of `a` and in one of `b` that lie on one surface, within `tol`.
fn on_both(a: Part, b: Part, e: &crate::kernel::MeetingEdge, tol: f64) -> bool {
    // (over the whole of both: along their common line any two planes are one)
    let (Some(p), Ok(of_a), Ok(of_b)) = (inner(e, 0.5), a.0.exact_bounds(), b.0.exact_bounds()) else { return false };
    let region = of_a.union(&of_b);
    let under = |(k, faces): Part| -> Vec<crate::kernel::FaceSurface> {
        let at = crate::kernel::query::Query::of(k).faces_at(p, tol);
        at.into_iter().filter(|(_, f)| faces.is_none_or(|faces| faces.contains(f))).filter_map(|(_, f)| crate::kernel::face_surface(k, f)).collect()
    };
    let of_b = under(b);
    under(a).iter().any(|x| of_b.iter().any(|y| crate::kernel::same_surface(x, y, tol, &region)))
}

/// Whether two edges are the same straight line (within `tol`), run either way.
fn same_line(a: &crate::kernel::MeetingEdge, b: &crate::kernel::MeetingEdge, tol: f64) -> bool {
    let ends = |e: &crate::kernel::MeetingEdge| Some((*e.points.first()?, *e.points.last()?));
    let (Some((s, e)), Some((p, q))) = (ends(a), ends(b)) else { return false };
    if !(s.dist(p) < tol && e.dist(q) < tol || s.dist(q) < tol && e.dist(p) < tol) {
        return false;
    }
    // (read on the exact curve: a flat arc is drawn as its chord)
    [a, b].iter().all(|x| [0.2, 0.4, 0.7].iter().all(|t| inner(x, *t).is_some_and(|p| line_point_distance(s, e - s, p) < tol)))
}

/// A curve's points and its exact pieces in order along them.
type Joined = (Vec<Vec3>, Vec<WireCurve>);

/// The meeting edges as whole curves: edges whose ends meet (within `tol`) joined end to end, each
/// curve its points and its exact pieces in order along them. The imprint splits a crossing at
/// every face boundary of either side, so one crossing of two spline walls comes as one edge per
/// span; it is one curve.
///
/// A link's curves keep their ids by place. So the edges new to the first side are joined with each
/// other alone, and those along its own edges (#37151) with each other alone, as curves after them,
/// even where the two sorts touch: no curve is lengthened, joined to another or moved by them.
fn join_meeting(edges: Vec<crate::kernel::MeetingEdge>, tol: f64) -> Vec<Joined> {
    let (own, new): (Vec<_>, Vec<_>) = edges.into_iter().filter(|e| !e.points.is_empty()).partition(|e| e.on_own_edge);
    let curve = |e: crate::kernel::MeetingEdge| (e.points, vec![WireCurve { curve: e.curve, interval: e.interval }]);
    let mut out = join_ends(new.into_iter().map(curve).collect(), tol);
    out.extend(join_ends(own.into_iter().map(curve).collect(), tol));
    out
}

/// The refusal of listed curves that meet the other side in `what`.
fn not_one_curve(what: &str) -> crate::DocError {
    crate::DocError::Invalid(format!("the two sides meet in {what}, but curves listed together must give one curve"))
}

/// The meeting edges of curves listed together, joined as [`join_meeting`] does but all with each
/// other, as which are the first side's own depends on which side is first. They make one curve, or
/// it is refused: curves keep their ids by place, so one of several could turn into another after an
/// edit, and where they branch no one of them is the one meant.
fn join_listed(edges: Vec<crate::kernel::MeetingEdge>, tol: f64) -> crate::Result<Vec<Joined>> {
    let edges = edges.into_iter().filter(|e| !e.points.is_empty());
    let curves: Vec<Joined> = edges.map(|e| (e.points, vec![WireCurve { curve: e.curve, interval: e.interval }])).collect();
    // Every end by its number in `smooth_ends`, which leaves out a piece shorter than `tol` too.
    let ends = curves.iter().enumerate().filter_map(|(i, (p, _))| Some((i, p.len(), *p.first()?, *p.last()?)));
    let ends: Vec<_> = ends.filter(|(_, n, s, e)| *n > 2 || s.dist(*e) >= tol).flat_map(|(i, _, s, e)| [(2 * i, s), (2 * i + 1, e)]).collect();
    let partner = smooth_ends(&curves, tol);
    if ends.iter().any(|(i, p)| !partner.contains_key(i) && ends.iter().filter(|(_, q)| p.dist(*q) < tol).count() > 2) {
        return Err(not_one_curve("curves that branch"));
    }
    let wires = join_ends(curves, tol);
    if wires.len() > 1 {
        return Err(not_one_curve(&format!("{} separate curves", wires.len())));
    }
    Ok(wires)
}

/// The curves `left`, from the last to the first, each with the others whose ends meet its own
/// (within `tol`) joined to it: an end of [`smooth_ends`] to its partner alone, any other to the
/// first that is free.
fn join_ends(left: Vec<Joined>, tol: f64) -> Vec<Joined> {
    let partner = smooth_ends(&left, tol);
    let meets = |a: (Vec3, usize), b: (Vec3, usize)| match (partner.get(&a.1), partner.get(&b.1)) {
        (None, None) => a.0.dist(b.0) < tol,
        (of_a, _) => of_a == Some(&b.1),
    };
    // Each with the numbers of its start and end in `smooth_ends`.
    let mut left: Vec<_> = left.into_iter().enumerate().map(|(i, w)| (w, [2 * i, 2 * i + 1])).collect();
    let flip = |((mut p, c), [s, e]): (Joined, [usize; 2])| {
        p.reverse();
        ((p, c.iter().rev().map(reversed).collect::<Vec<_>>()), [e, s])
    };
    let ends = |((p, _), [s, e]): &(Joined, [usize; 2])| Some(((*p.first()?, *s), (*p.last()?, *e)));
    let mut out = Vec::new();
    while let Some(mut cur) = left.pop() {
        while let Some((cs, ce)) = ends(&cur) {
            if cur.0.0.len() > 2 && meets(cs, ce) {
                break;
            }
            let Some(i) = left.iter().position(|w| ends(w).is_some_and(|(s, e)| [s, e].iter().any(|q| meets(*q, ce) || meets(*q, cs)))) else {
                break;
            };
            let next = left.swap_remove(i);
            let Some((s, e)) = ends(&next) else { break };
            // Append after the end or prepend before the start, turning `next` to run on.
            let (mut head, tail) = if meets(s, ce) {
                (cur, next)
            } else if meets(e, ce) {
                (cur, flip(next))
            } else if meets(e, cs) {
                (next, cur)
            } else {
                (flip(next), cur)
            };
            head.0.0.extend(tail.0.0.into_iter().skip(1));
            head.0.1.extend(tail.0.1);
            cur = (head.0, [head.1[0], tail.1[1]]);
        }
        out.push(cur.0);
    }
    out
}

/// Where more than two ends of `curves` meet (within `tol`), the pairs that run on smoothly into each
/// other, each end to its partner, so curves that cross at the ends of their pieces stay whole. The
/// start of curve `i` is end `2 i`, its end is `2 i + 1`.
fn smooth_ends(curves: &[Joined], tol: f64) -> BTreeMap<usize, usize> {
    // (a piece shorter than `tol` has no direction, and would make a branch of any joint)
    let long = |(p, _): &Joined| p.len() > 2 || p.first().zip(p.last()).is_some_and(|(s, e)| s.dist(*e) >= tol);
    let ends = || curves.iter().enumerate().filter(|(_, w)| long(w)).flat_map(|(i, w)| [(2 * i, w.0.first(), w), (2 * i + 1, w.0.last(), w)]);
    let straightest = |(a, p, w): (usize, Option<&Vec3>, &Joined)| {
        let met: Vec<_> = ends().filter(|(b, q, _)| *b != a && p.zip(*q).is_some_and(|(p, q)| p.dist(*q) < tol)).collect();
        if met.len() < 2 {
            return None;
        }
        let on = -way_out(w, a % 2 == 1)?;
        // (two unit directions this close differ by the angle between them)
        let turns = met.into_iter().filter_map(|(b, _, w)| Some((b, way_out(w, b % 2 == 1)?.dist(on))));
        let (b, turn) = turns.min_by(|x, y| x.1.total_cmp(&y.1))?;
        (turn < solidcraft_geom::TANGENT_CHAIN).then_some((a, b))
    };
    let next: BTreeMap<usize, usize> = ends().filter_map(straightest).collect();
    next.iter().filter(|(a, b)| next.get(*b) == Some(*a)).map(|(a, b)| (*a, *b)).collect()
}

/// The unit direction a curve leaves by past its last point, or past its first.
fn way_out((_, pieces): &Joined, last: bool) -> Option<Vec3> {
    use crate::kernel::curves::{CurveAt, CurveOrder, curve_at};
    let piece = if last { pieces.last() } else { pieces.first() }?;
    let [t0, t1] = piece.interval;
    let at = if last { curve_at(&piece.curve, t1, CurveOrder::JetBelow) } else { curve_at(&piece.curve, t0, CurveOrder::Jet) };
    let Ok(Some(CurveAt::Jet { tangent, .. })) = at else { return None };
    Some(if last { tangent } else { -tangent })
}

/// `w` run the other way: the same points, its parameter reversed (record curves have no
/// direction flag, so the curve itself is rewritten).
fn reversed(w: &WireCurve) -> WireCurve {
    use solidcraft_kernel::api::record::brep::Curve;
    let [t0, t1] = w.interval;
    let mirror = |knots: &[f64]| {
        let (a, b) = (knots.first().copied().unwrap_or(0.0), knots.last().copied().unwrap_or(0.0));
        (knots.iter().rev().map(|k| a + b - k).collect::<Vec<_>>(), a + b)
    };
    let (curve, interval) = match &w.curve {
        Curve::Line { start, end } => (Curve::Line { start: *end, end: *start }, [1.0 - t1, 1.0 - t0]),
        Curve::Circle { frame, radius } => (Curve::Circle { frame: flipped(frame), radius: *radius }, [-t1, -t0]),
        Curve::Ellipse { frame, radii } => (Curve::Ellipse { frame: flipped(frame), radii: *radii }, [-t1, -t0]),
        Curve::Polyline { points } => {
            let n = points.len().saturating_sub(1) as f64;
            (Curve::Polyline { points: points.iter().rev().copied().collect() }, [n - t1, n - t0])
        }
        Curve::Spline { knots, points } => {
            let (k, s) = mirror(knots);
            (Curve::Spline { knots: k, points: points.iter().rev().copied().collect() }, [s - t1, s - t0])
        }
        Curve::RationalSpline { knots, homogeneous } => {
            let (k, s) = mirror(knots);
            (Curve::RationalSpline { knots: k, homogeneous: homogeneous.iter().rev().copied().collect() }, [s - t1, s - t0])
        }
        Curve::SurfaceIntersection { surfaces, leader, tolerance } => {
            let r = reversed(&WireCurve { curve: (**leader).clone(), interval: w.interval });
            (Curve::SurfaceIntersection { surfaces: surfaces.clone(), leader: Box::new(r.curve), tolerance: *tolerance }, r.interval)
        }
    };
    WireCurve { curve, interval }
}

/// `f` with its y axis turned over, so a circle or ellipse on it runs the other way.
fn flipped(f: &solidcraft_kernel::api::record::brep::Frame) -> solidcraft_kernel::api::record::brep::Frame {
    let [x, y, z] = f.y_axis;
    solidcraft_kernel::api::record::brep::Frame { origin: f.origin, x_axis: f.x_axis, y_axis: [-x, -y, -z] }
}

fn tris(m: &Mesh, face: Option<u32>) -> Vec<[Vec3; 3]> {
    m.triangles.iter().zip(&m.tri_face).filter(|(_, f)| face.is_none_or(|x| x == **f)).filter_map(|(t, _)| m.tri(t)).collect()
}

/// Ray–triangle hit parameter (Möller–Trumbore), any sign.
fn ray_hit(o: Vec3, d: Vec3, t: &[Vec3; 3]) -> Option<f64> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return None;
    }
    Some(e2.dot(q) * inv)
}

/// Most triangles [`flat_outline`] looks through.
const FLAT_OUTLINE_TRIANGLES: usize = 2_000_000;

/// The outline of the flat patch of a mesh body's triangles at `at`: the triangle nearest `at`
/// and every triangle joined to it edge to edge on its plane, traced as closed loops, each with its
/// first point again at its end. An imported mesh is one face, so this flat patch is what a pick
/// on one of its faces means (#13464). Empty when the mesh has no triangle or is too large.
pub(crate) fn flat_outline(m: &Mesh, at: Vec3) -> Vec<Vec<Vec3>> {
    use std::collections::{HashMap, HashSet, VecDeque};
    if m.triangles.is_empty() || m.triangles.len() > FLAT_OUTLINE_TRIANGLES {
        return Vec::new();
    }
    let size = m.bounds().diagonal().max(1e-9);
    // Corners at one place are one corner: an STL repeats each corner for every triangle.
    let weld = size * 1e-9;
    let mut ids: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut corners: Vec<Vec3> = Vec::new();
    let mut tri: Vec<[usize; 3]> = Vec::with_capacity(m.triangles.len());
    for t in &m.triangles {
        let Some(ps) = m.tri(t) else { continue };
        let mut out = [0; 3];
        for (o, p) in out.iter_mut().zip(ps) {
            if !p.is_finite() {
                return Vec::new();
            }
            let key = ((p.x / weld).round() as i64, (p.y / weld).round() as i64, (p.z / weld).round() as i64);
            *o = *ids.entry(key).or_insert_with(|| {
                corners.push(p);
                corners.len() - 1
            });
        }
        tri.push(out);
    }
    let at_of = |t: &[usize; 3]| t.map(|i| corners.get(i).copied().unwrap_or_default());
    let normal = |t: &[usize; 3]| {
        let [a, b, c] = at_of(t);
        (b - a).cross(c - a).normalized()
    };
    // The triangle nearest the pick, and its plane.
    let Some(seed) = (0..tri.len()).filter(|i| tri.get(*i).and_then(normal).is_some()).min_by(|x, y| {
        let d = |i: &usize| {
            tri.get(*i).map_or(f64::INFINITY, |t| {
                let [a, b, c] = at_of(t);
                cad_geom::simplify::closest_on_triangle(at, a, b, c).dist(at)
            })
        };
        d(x).total_cmp(&d(y))
    }) else {
        return Vec::new();
    };
    let Some((n0, p0)) = tri.get(seed).and_then(|t| Some((normal(t)?, at_of(t)[0]))) else { return Vec::new() };
    let flat = |t: &[usize; 3]| normal(t).is_some_and(|n| n.dot(n0) > 1.0 - 1e-6) && at_of(t).iter().all(|p| (*p - p0).dot(n0).abs() <= size * 1e-6);
    // Triangles by the edges they share.
    let mut by_edge: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, t) in tri.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    // The flat patch: from the seed across shared edges onto triangles on its plane.
    let mut patch: HashSet<usize> = HashSet::from([seed]);
    let mut queue = VecDeque::from([seed]);
    while let Some(i) = queue.pop_front() {
        let Some(t) = tri.get(i) else { continue };
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            for j in by_edge.get(&(a.min(b), a.max(b))).into_iter().flatten() {
                if !patch.contains(j) && tri.get(*j).is_some_and(flat) {
                    patch.insert(*j);
                    queue.push_back(*j);
                }
            }
        }
    }
    // Its outline: the edges only one of its triangles has, each the way its triangle runs.
    let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in &patch {
        let Some(t) = tri.get(*i) else { continue };
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let inside = by_edge.get(&(a.min(b), a.max(b))).map_or(0, |ts| ts.iter().filter(|j| patch.contains(j)).count());
            if inside == 1 {
                next.entry(a).or_default().push(b);
            }
        }
    }
    let mut loops = Vec::new();
    let mut starts: Vec<usize> = next.keys().copied().collect();
    starts.sort_unstable();
    for start in starts {
        while let Some(mut v) = next.get_mut(&start).and_then(Vec::pop) {
            let mut pts: Vec<Vec3> = [start, v].iter().filter_map(|i| corners.get(*i).copied()).collect();
            let mut steps = 0;
            while v != start && steps < patch.len() * 3 {
                let Some(w) = next.get_mut(&v).and_then(Vec::pop) else { break };
                pts.extend(corners.get(w).copied());
                v = w;
                steps += 1;
            }
            if v == start && pts.len() >= 4 {
                // A corner off the line within the single precision a mesh file keeps is on it, but
                // never one farther off than 1e-4 of the loop's own size: far from the origin a small
                // patch's real corners stay.
                let far = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
                let (lo, hi) = pts.iter().fold((far, -far), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
                let precision = (pts.iter().map(|p| p.len()).fold(1.0, f64::max) * 1e-6).min(lo.dist(hi) * 1e-4);
                loops.extend(turning_corners(&pts, precision));
            }
        }
    }
    loops
}

/// A closed loop (its first point again at its end) without the corners where it runs straight
/// on: a mesh's outline often has a corner part way along a side, where a triangle of the patch
/// meets it. A corner within `tol` of the line through its neighbours runs straight on. None when
/// fewer than three corners turn.
fn turning_corners(pts: &[Vec3], tol: f64) -> Option<Vec<Vec3>> {
    let ring = pts.get(..pts.len().saturating_sub(1))?;
    let n = ring.len();
    let turns = |i: usize| {
        let (prev, here, next) = (ring.get((i + n - 1) % n), ring.get(i), ring.get((i + 1) % n));
        let (Some(prev), Some(here), Some(next)) = (prev, here, next) else { return false };
        // How far the corner lies off the line from the one before it to the one after.
        let span = *next - *prev;
        let off = (*here - *prev).cross(span).len() / span.len().max(1e-300);
        span.len() <= tol || off > tol
    };
    let mut out: Vec<Vec3> = (0..n).filter(|i| turns(*i)).filter_map(|i| ring.get(i).copied()).collect();
    if out.len() < 3 {
        return None;
    }
    out.extend(out.first().copied());
    Some(out)
}

/// Project a world polyline onto face `f` along `dir` (either way, nearest hit). Points that
/// miss the face split the result.
pub(crate) fn onto_face(m: &Mesh, f: u32, pts: &[Vec3], dir: Vec3) -> Vec<Vec<Vec3>> {
    let Some(d) = dir.normalized() else { return Vec::new() };
    let ts = tris(m, Some(f));
    let size = m.bounds().diagonal().max(1e-9);
    // Resample so the projected curve follows the surface.
    let step = size / 200.0;
    let mut dense: Vec<Vec3> = Vec::new();
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let n = ((a.dist(b) / step).ceil() as usize).clamp(1, 2000);
        for i in 0..n {
            dense.push(a.lerp(b, i as f64 / n as f64));
        }
        if dense.len() > 200_000 {
            break;
        }
    }
    if let Some(l) = pts.last() {
        dense.push(*l);
    }
    let mut out: Vec<Vec<Vec3>> = Vec::new();
    let mut cur: Vec<Vec3> = Vec::new();
    for p in dense {
        let hit = ts.iter().filter_map(|t| ray_hit(p, d, t)).min_by(|a, b| a.abs().total_cmp(&b.abs()));
        match hit {
            Some(t) => cur.push(p + d * t),
            None => {
                if cur.len() >= 2 {
                    out.push(std::mem::take(&mut cur));
                } else {
                    cur.clear();
                }
            }
        }
    }
    if cur.len() >= 2 {
        out.push(cur);
    }
    out
}

/// Fit the body's outer radii about `origin + t·dir` into sketch curves.
pub(crate) fn spun_outline(body: &crate::ModelBody, origin: Vec3, dir: Vec3, plane: &Plane) -> crate::Result<Vec<solidcraft_sketch::LinkGeom>> {
    use cad_geom::axis_geom::{spun_in_plane, spun_mesh_samples};

    const INTERVALS: u16 = 240;
    let mut out = Vec::new();
    let Some(runs) = crate::kernel::axes::spun_profile(&body.body, origin, dir, plane, INTERVALS)? else {
        if let Some(place) = spun_in_plane(plane, origin, dir) {
            let mesh = body.mesh();
            let stop = crate::kernel::stop_token();
            let samples = spun_mesh_samples(&mesh, origin, dir, INTERVALS, || stop.as_ref().is_some_and(|token| token.is_cancelled()))
                .ok_or_else(|| crate::kernel::KernelError::Stopped("Spun Profile: cancelled".into()))?;
            let points: Vec<_> = samples.into_iter().map(place).collect();
            let tolerance = mesh.bounds().diagonal().max(1e-9) * 2e-3;
            crate::project::fit_chain(&points, Some(tolerance), &mut out);
        }
        return Ok(out);
    };
    if !runs.is_empty() {
        // Keep the sketch fitting tolerance, scaled by the body's own size.
        let tolerance = body.body.exact_bounds()?.diagonal().max(1e-9) * 2e-3;
        for points in runs {
            if body.body.is_mesh() {
                crate::project::fit_chain(&points, Some(tolerance), &mut out);
            } else {
                crate::project::fit_spun_chain(&points, tolerance, &mut out);
            }
        }
    }
    Ok(out)
}

/// An isoparametric curve of face `f` through `p`: the face cut by a plane through `p`. For
/// curved faces `u` runs around (the plane across the face's straight direction, e.g. a
/// cylinder's axis) and `v` along it; planar faces use the face plane's own axes. An explicit
/// direction `"x,y,z"` cuts along it.
pub(crate) fn iso_curve(m: &Mesh, f: u32, p: Vec3, dir: &str) -> Vec<Vec<Vec3>> {
    let ns: Vec<Vec3> = m
        .triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, x)| **x == f)
        .filter_map(|(t, _)| m.tri(t))
        .filter_map(|t| (t[1] - t[0]).cross(t[2] - t[0]).normalized())
        .collect();
    let Some(n0) = crate::project::nearest_face(m, p).and_then(|_| ns.first().copied()) else { return Vec::new() };
    // Normal at p: of the nearest triangle of the face.
    let np = m
        .triangles
        .iter()
        .zip(&m.tri_face)
        .filter(|(_, x)| **x == f)
        .filter_map(|(t, _)| m.tri(t))
        .min_by(|a, b| tri_dist(p, a).total_cmp(&tri_dist(p, b)))
        .and_then(|t| (t[1] - t[0]).cross(t[2] - t[0]).normalized())
        .unwrap_or(n0);
    // The face's straight direction: perpendicular to how its normals vary.
    let straight = ns.iter().map(|n| np.cross(*n)).filter(|c| c.len() > 1e-3).fold(None::<Vec3>, |acc, c| match acc {
        None => c.normalized(),
        Some(a) => (a + if a.dot(c) < 0.0 { -c } else { c }).normalized(),
    });
    let along = match dir.trim().to_ascii_lowercase().as_str() {
        "u" | "v" => {
            let s = straight.unwrap_or_else(|| Plane::from_normal(p, np).map(|pl| pl.x).unwrap_or(Vec3::X));
            if dir.trim().eq_ignore_ascii_case("v") { s } else { np.cross(s) }
        }
        other => {
            let v: Vec<f64> = other.split([',', ' ']).filter_map(|x| x.trim().parse().ok()).collect();
            match v[..] {
                [x, y, z] => Vec3::new(x, y, z),
                _ => return Vec::new(),
            }
        }
    };
    // Cutting plane through p containing the face normal and the curve direction.
    let Some(cut_n) = np.cross(along).normalized() else { return Vec::new() };
    // Nudged off the point so the cut does not run exactly along mesh edges (a seam); the side
    // that cuts more of the face wins.
    let nudge = m.bounds().diagonal().max(1e-9) * 1e-8;
    let cut = |off: f64| -> Vec<Vec<Vec3>> {
        let Some(pl) = Plane::from_normal(p + cut_n * off, cut_n) else { return Vec::new() };
        let geom = crate::project::section(&pl, m, Some(f), false, false);
        let pieces: Vec<Vec<Vec3>> =
            geom.iter().map(|g| link_polyline(g).into_iter().map(|q| pl.to_world(q)).collect()).filter(|w: &Vec<Vec3>| w.len() >= 2).collect();
        join_wires(pieces, m.bounds().diagonal().max(1e-9) * 1e-6)
    };
    let len = |ws: &Vec<Vec<Vec3>>| ws.iter().flat_map(|w| w.windows(2).map(|x| x[0].dist(x[1]))).sum::<f64>();
    let (a, b) = (cut(nudge), cut(-nudge));
    if len(&a) >= len(&b) { a } else { b }
}

/// Join polylines whose ends meet into longer ones.
fn join_wires(mut ws: Vec<Vec<Vec3>>, tol: f64) -> Vec<Vec<Vec3>> {
    let mut out: Vec<Vec<Vec3>> = Vec::new();
    while let Some(mut cur) = ws.pop() {
        let mut grew = true;
        while grew {
            grew = false;
            for i in 0..ws.len() {
                let (Some(cs), Some(ce)) = (cur.first().copied(), cur.last().copied()) else { break };
                let (Some(ws0), Some(we)) = (ws[i].first().copied(), ws[i].last().copied()) else { continue };
                let mut w = if ce.dist(ws0) < tol || cs.dist(we) < tol || ce.dist(we) < tol || cs.dist(ws0) < tol { ws.remove(i) } else { continue };
                if ce.dist(ws0) < tol {
                    cur.extend(w.drain(1..));
                } else if ce.dist(we) < tol {
                    w.reverse();
                    cur.extend(w.drain(1..));
                } else if cs.dist(we) < tol {
                    w.extend(cur.drain(1..));
                    cur = w;
                } else {
                    w.reverse();
                    w.extend(cur.drain(1..));
                    cur = w;
                }
                grew = true;
                break;
            }
        }
        out.push(cur);
    }
    out
}

fn tri_dist(p: Vec3, t: &[Vec3; 3]) -> f64 {
    let c = (t[0] + t[1] + t[2]) / 3.0;
    c.dist(p)
}

/// Sample a fitted planar curve.
fn link_polyline(g: &solidcraft_sketch::LinkGeom) -> Vec<Vec2> {
    use solidcraft_sketch::LinkGeom;
    match *g {
        LinkGeom::Line(a, b) => vec![a, b],
        LinkGeom::Circle(c, r) => (0..=96).map(|i| c + Vec2::from_angle(i as f64 / 96.0 * std::f64::consts::TAU) * r).collect(),
        LinkGeom::Arc { c, a, b } => {
            let (s0, mut sw) = ((a - c).angle(), (b - c).angle() - (a - c).angle());
            while sw <= 1e-12 {
                sw += std::f64::consts::TAU;
            }
            let r = c.dist(a);
            (0..=48).map(|i| c + Vec2::from_angle(s0 + sw * i as f64 / 48.0) * r).collect()
        }
        LinkGeom::Conic { a, apex, b, rho } => (0..=32).map(|i| solidcraft_sketch::conic_point(a, apex, b, rho, i as f64 / 32.0)).collect(),
        LinkGeom::Ellipse { c, major, minor } => {
            (0..=96).map(|i| solidcraft_sketch::ellipse_point(c, major, minor, i as f64 / 96.0 * std::f64::consts::TAU)).collect()
        }
        LinkGeom::Spline { ref pts, control, degree, periodic, ref nurbs } => {
            solidcraft_sketch::spline_polyline_mode(pts, control, degree, periodic, nurbs.as_ref())
        }
        LinkGeom::Point(_) => Vec::new(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use cad_values::Vec3;
    use solidcraft_kernel::api::record::brep::{Curve, Frame};

    use super::WireCurve;
    use crate::kernel::MeetingEdge;

    #[test]
    fn spun_outline_uses_the_display_mesh_for_a_large_tilted_wheel() {
        use crate::kernel::profiles::{ProfileCurve, extrude_curves};
        use cad_values::Plane;
        use std::f64::consts::TAU;

        for (teeth, tilt, use_mesh) in [(200_u16, 0.0, false), (60, 20.0, false), (200, 20.0, true)] {
            let pitch = TAU / f64::from(teeth);
            let points: Vec<_> = (0..teeth)
                .flat_map(|tooth| {
                    [(-0.4, 20.0), (0.0, 23.0), (0.25, 23.0), (0.45, 20.0)].map(|(offset, r)| {
                        let angle = (f64::from(tooth) + offset) * pitch;
                        let (sin, cos) = cad_geom::det::sin_cos(angle);
                        [r * cos, r * sin, 0.0]
                    })
                })
                .collect();
            let sides: Vec<_> = points.iter().zip(points.iter().cycle().skip(1)).map(|(&start, &end)| ProfileCurve::Line { start, end }).collect();
            let wheel = extrude_curves(&sides, [0.0, 0.0, 1.0], 15.0, true).unwrap();
            let angle = f64::to_radians(tilt);
            let (sin, cos) = cad_geom::det::sin_cos(angle);
            let axis = Vec3::new(sin, 0.0, cos);
            let body = crate::ModelBody::new("Wheel".into(), wheel, 1);
            assert_eq!(body.body.face_count(), usize::from(teeth) * 4 + 2);
            assert!(body.cached_mesh().is_none());
            let outline = super::spun_outline(&body, Vec3::ZERO, axis, &Plane::XZ).unwrap();
            assert!(!outline.is_empty());
            assert_eq!(body.cached_mesh().is_some(), use_mesh, "{teeth} teeth at {tilt} degrees");
        }
    }

    /// A straight meeting edge from `a` to `b` in z = 0.
    fn edge(a: [f64; 2], b: [f64; 2], on_own_edge: bool) -> MeetingEdge {
        MeetingEdge {
            curve: Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] },
            interval: [0.0, 1.0],
            points: vec![Vec3::new(a[0], a[1], 0.0), Vec3::new(b[0], b[1], 0.0)],
            on_own_edge,
        }
    }

    /// The curves `edges` join to: each its two ends and how many pieces it has.
    fn joined(edges: Vec<MeetingEdge>) -> Vec<([f64; 2], [f64; 2], usize)> {
        let ends = |(p, pieces): super::Joined| ([p[0].x, p[0].y], [p[p.len() - 1].x, p[p.len() - 1].y], pieces.len());
        super::join_meeting(edges, 1e-6).into_iter().map(ends).collect()
    }

    /// A link's curves keep their ids by place (#37151), so edges along the first side's own edges
    /// change none of the others. A bar over x from 10 to 30 lies across a block of y from 0 to 40:
    /// its sides x = 10 and x = 30 are new to the block, and a third line x = 50 stands apart. The
    /// block's own edges y = 0 and y = 40 bridge the first two, which stay two lines, the third in
    /// its place; they come after, as do two own edges that meet at (70, 9), joined into one curve.
    #[test]
    fn edges_along_the_first_sides_own_leave_the_other_curves_in_place() {
        // Curves are taken from the last edge to the first.
        let sides = || vec![edge([50.0, 0.0], [50.0, 40.0], false), edge([30.0, 0.0], [30.0, 40.0], false), edge([10.0, 0.0], [10.0, 40.0], false)];
        let alone = [([10.0, 0.0], [10.0, 40.0], 1), ([30.0, 0.0], [30.0, 40.0], 1), ([50.0, 0.0], [50.0, 40.0], 1)];
        assert_eq!(joined(sides()), alone);
        let mut edges = sides();
        edges.extend([
            edge([10.0, 0.0], [30.0, 0.0], true),
            edge([10.0, 40.0], [30.0, 40.0], true),
            edge([60.0, 9.0], [70.0, 9.0], true),
            edge([80.0, 9.0], [70.0, 9.0], true),
        ]);
        let all = joined(edges);
        assert_eq!(all[..3], alone);
        assert_eq!(all[3..], [([80.0, 9.0], [60.0, 9.0], 2), ([10.0, 40.0], [30.0, 40.0], 1), ([10.0, 0.0], [30.0, 0.0], 1)]);
    }

    /// Where no piece runs on smoothly, the first in the list is joined, though the second turns off
    /// less: a link's curves keep their shape and place.
    #[test]
    fn at_a_corner_of_three_curves_the_first_is_joined() {
        let edges = vec![edge([0.0, 0.0], [0.0, 1.0], false), edge([0.0, 0.0], [1.0, -1.0], false), edge([-1.0, 0.0], [0.0, 0.0], false)];
        assert_eq!(joined(edges), [([-1.0, 0.0], [0.0, 1.0], 2), ([0.0, 0.0], [1.0, -1.0], 1)]);
    }

    /// A piece shorter than the tolerance makes no branch of the joint it lies at.
    #[test]
    fn a_piece_shorter_than_the_tolerance_is_joined() {
        let edges = vec![edge([-1.0, 0.0], [0.0, 0.0], false), edge([0.0, 0.0], [1.0, 0.0], false), edge([0.0, 0.0], [1e-7, 0.0], false)];
        assert_eq!(joined(edges), [([1.0, 0.0], [-1.0, 0.0], 3)]);
    }

    /// A curve that crosses itself is one curve: along the level line, round corners at (1, 0) and
    /// (0, 1), and down the upright line.
    #[test]
    fn a_curve_that_crosses_itself_is_one_curve() {
        let line = |a, b| edge(a, b, false);
        let edges = vec![
            line([0.0, 0.0], [1.0, 0.0]),
            line([-1.0, 0.0], [0.0, 0.0]),
            line([0.0, -1.0], [0.0, 0.0]),
            line([0.0, 0.0], [0.0, 1.0]),
            line([1.0, 0.0], [0.0, 1.0]),
        ];
        assert_eq!(joined(edges), [([-1.0, 0.0], [0.0, -1.0], 5)]);
        // The same with corners at (2, 0) and (0, 2) and a joint in the upright line.
        let edges = vec![
            line([2.0, 0.0], [0.0, 2.0]),
            line([-1.0, 0.0], [0.0, 0.0]),
            line([0.0, 0.0], [0.0, -1.0]),
            line([0.0, 1.0], [0.0, 0.0]),
            line([0.0, 0.0], [2.0, 0.0]),
            line([0.0, 2.0], [0.0, 1.0]),
        ];
        assert_eq!(joined(edges), [([-1.0, 0.0], [0.0, -1.0], 6)]);
    }

    /// Two curves of known course through (10, 0, 0), cut there and at places in between, their pieces
    /// in any order and direction, come out whole and as two: ellipses, lines, and triangles with
    /// their corners elsewhere, crossing at any angle from 0.05°, or a line that ends on the other.
    #[test]
    fn curves_that_cross_come_out_whole() {
        use crate::kernel::curves::{CurveAt, CurveOrder, curve_at};
        use cad_geom::det::DetMath;
        use std::f64::consts::PI;

        let mut state = 40_198u64;
        let mut unit = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let (cases, mut mixed) = (480, 0);
        for case in 0..cases {
            let first = PI * unit();
            let turn = [0.1 + 2.9 * unit(), 0.001 + 0.034 * unit()][case % 2];
            let (mut edges, mut courses) = (Vec::new(), Vec::new());
            for (angle, kind, apex) in [(first, case / 2 % 3, 15.0), (first + turn, case / 6 % 4, 16.0)] {
                let (s, c) = angle.det_sin_cos();
                let at = |along: f64| [10.0, along * c, along * s];
                let line = |start, end| Curve::Line { start, end };
                // Each curve of the course, with the parameters it is cut at.
                let course = match kind {
                    0 => {
                        let frame = Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, c, s] };
                        vec![(Curve::Ellipse { frame, radii: [10.0, 4.0 + 10.0 * unit()] }, vec![0.0, PI, 2.0 * PI])]
                    }
                    1 => vec![(line(at(-1.0), at(1.0)), vec![0.0, 0.5, 1.0])],
                    2 => {
                        let tip = [apex, 0.0, 0.0];
                        vec![
                            (line(at(-1.0), at(1.0)), vec![0.0, 0.5, 1.0]),
                            (line(at(1.0), tip), vec![0.0, 1.0]),
                            (line(tip, at(-1.0)), vec![0.0, 1.0]),
                        ]
                    }
                    _ => vec![(line(at(0.0), at(1.0)), vec![0.0, 1.0])],
                };
                let mut middles = Vec::new();
                for (curve, cuts) in course {
                    let point = |t| match curve_at(&curve, t, CurveOrder::Point) {
                        Ok(Some(CurveAt::Point(p))) => p,
                        _ => panic!("no point at {t}"),
                    };
                    for w in cuts.windows(2) {
                        let between = w[0] + (w[1] - w[0]) * (0.1 + 0.8 * unit());
                        let parts = if unit() < 0.5 { vec![[w[0], w[1]]] } else { vec![[w[0], between], [between, w[1]]] };
                        for [t0, t1] in parts {
                            let middle = point((t0 + t1) / 2.0);
                            middles.push(middle);
                            let mut points = vec![point(t0), middle, point(t1)];
                            let mut piece = WireCurve { curve: curve.clone(), interval: [t0, t1] };
                            if unit() < 0.5 {
                                points.reverse();
                                piece = super::reversed(&piece);
                            }
                            let place = (unit() * (edges.len() + 1) as f64) as usize;
                            edges.insert(place, MeetingEdge { curve: piece.curve, interval: piece.interval, points, on_own_edge: false });
                        }
                    }
                }
                courses.push(middles);
            }
            let curves = super::join_meeting(edges, 1e-6);
            let whole = |middles: &Vec<Vec3>| curves.iter().any(|(p, c)| c.len() == middles.len() && middles.iter().all(|m| p.contains(m)));
            if curves.len() != 2 || !courses.iter().all(whole) {
                mixed += 1;
            }
        }
        assert_eq!(mixed, 0, "of {cases}");
    }

    /// A loop that does not branch starts where it always did, at the start of its last piece, though
    /// that piece has a corner with the first and another runs on smoothly from its other end.
    #[test]
    fn a_loop_with_corners_keeps_its_start() {
        let line = |a, b| edge(a, b, false);
        let edges = vec![line([2.0, 0.0], [0.0, 2.0]), line([0.0, 0.0], [1.0, 0.0]), line([0.0, 2.0], [0.0, 0.0]), line([1.0, 0.0], [2.0, 0.0])];
        assert_eq!(joined(edges), [([1.0, 0.0], [1.0, 0.0], 4)]);
    }

    /// A piece the kernel refuses to take joints out of comes back as it was, not as an error:
    /// an unclamped spline and a line. A clamped spline of two spans of one polynomial loses the
    /// joint, and so does the same curve as a rational spline (every weight one).
    #[test]
    fn a_piece_the_kernel_refuses_is_kept_as_it_is() {
        let third = 1.0 / 3.0;
        let points = vec![
            [0.0, 0.0, 0.0],
            [third, 0.0, 0.0],
            [2.0 * third, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [4.0 * third, 2.0, 0.0],
            [5.0 * third, 4.0, 0.0],
            [2.0, 8.0, 0.0],
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let clamped = Curve::Spline { knots: knots.clone(), points: points.clone() };
        let Curve::Spline { points: fewer, .. } = super::without_smooth_joints(&clamped, 1e-9) else { panic!("a spline") };
        assert_eq!(fewer.len(), 4);
        let mut open = knots.clone();
        open[0] = -1.0;
        open[10] = 3.0;
        let homogeneous = points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect();
        let Curve::RationalSpline { homogeneous: fewer, .. } = super::without_smooth_joints(&Curve::RationalSpline { knots, homogeneous }, 1e-9)
        else {
            panic!("a rational spline")
        };
        assert_eq!(fewer.len(), 4);
        for curve in [Curve::Spline { knots: open, points: points.clone() }, Curve::Line { start: [0.0, 0.0, 0.0], end: [1.0, 0.0, 0.0] }] {
            assert_eq!(super::without_smooth_joints(&curve, 1e-9), curve);
        }
    }
}

//! Offset of a curve along a face: the curve whose every point is a given distance from a source
//! curve on the face, measured along the face. Each point is the end of the geodesic (the
//! straightest path on the surface) of that length leaving the source square to it, so the band
//! between the source and its offset has the same width along the face everywhere.
//!
//! The geometry is the kernel's: `solidcore::curve::geodesic_offset`, through
//! `solidcore_ops::curve::offset_on_surface_over`, on the face alone as a one-face sheet. It
//! integrates the geodesic equation in the surface's own (u, v) with its metric, fits a cubic
//! B-spline through the geodesics' ends and measures it against the geodesic shot at the middle of
//! every span, doubling the stations until that deviation is within the tolerance. On a plane the
//! geodesics are straight lines (the ordinary offset); on a developable face (a cylinder, cone or
//! extrusion) they unroll to straight lines, so the ends are where the offset in the unrolled flat
//! maps back to.
//!
//! This module picks the source (the face's edge nearest a point, with the side the face is on;
//! or curves lying on the face, with the side a point is on), calls the kernel, and cuts the
//! result to the face: the kernel keeps the geodesics on the face's surface box, and the parts of
//! the offset outside the face's own boundary (its trims, as the isoparametric curves read them)
//! are cut off at that boundary. An offset that leaves the face everywhere, a source not on the
//! face, and the kernel's refusals (a geodesic leaving the surface, a singular point, an offset
//! that folds over itself, a fit past the tolerance) are refused.
//!
//! Where the face is joined to others across smooth edges (#34046: its faces meet within the
//! shaded view's half a degree all along the edge), the offset runs on across them: the
//! geodesics go on along the next face (`solidcore_ops::tangent::across::offset_across_faces`),
//! an edge source runs on along the tangent chain of edges bounding those faces
//! (`solidcore_ops::tangent::across::boundary_chain`), each piece into its own face, and the
//! boundary that cuts the offset is the joined faces' outline. Where the chain or the offset
//! stops (a crease, a corner, the outline) is reported. A face with no smooth neighbour is
//! offset exactly as before.

use solidcore_ops::curve::OffsetSide;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::Vec3;
use solidcore_record::brep;

use crate::body::Body;
use crate::iso::FaceTrims;
use crate::{KernelError, Result};

/// Points along a curve the source and the offset are read at.
const SAMPLES: usize = 128;
/// The points along an edge (less one) that vote on which side of it the face is.
const SIDE_VOTES: usize = 32;
/// Bisection steps that find where the offset crosses the face's boundary.
const EDGE_STEPS: usize = 48;

pub use solidcraft_kernel_api::op_values::OffsetFrom;

pub use solidcraft_kernel_api::op_values::FaceOffset;

pub use solidcraft_kernel_api::op_values::OffsetMeasure;

/// One source curve on its range, the face it lies on (into which an edge's offset goes), and
/// the side to offset to.
#[derive(Clone)]
struct Source {
    curve: brep::Curve,
    range: [f64; 2],
    face: usize,
    side: OffsetSide,
    /// A piece of an edge's tangent chain other than the edge picked: one that cannot be offset
    /// is left out (the chain stops before it) rather than refusing the offset.
    chained: bool,
}

/// The faces an offset runs over: the picked face alone, or it and the faces joined to it across
/// smooth edges with the SMLib form the offset across them reads.
struct Region<'a> {
    body: &'a Body,
    faces: Vec<usize>,
    /// Each of `faces`' trims, read for points on it.
    on: &'a [OnFace<'a>],
    /// The SMLib form the offset across the joined faces reads; none where the face is alone.
    ops: Option<crate::body::OpsForm>,
    /// Along the faces or in a straight line (#34047).
    measure: OffsetMeasure,
}

impl Region<'_> {
    /// Whether `p` lies on face `f` of the region within its trims, off its surface by up to
    /// `tolerance` too: the kernel fits each leg of a geodesic across the faces within the
    /// offset's tolerance, so a leg's sample lies that near its face, not on it.
    fn holds(&self, f: usize, p: Vec3, tolerance: f64) -> bool {
        self.faces.iter().position(|&g| g == f).and_then(|i| self.on.get(i)).is_some_and(|o| o.inside_near(p, tolerance))
    }

    /// `s` over `range` offset `distance` within `tolerance` on its face's own sheet: main's
    /// single-face offset (before #34046).
    fn alone(&self, s: &Source, range: [f64; 2], distance: f64, tolerance: f64) -> std::result::Result<(brep::Curve, f64), solidcore_ops::Error> {
        let sheet = crate::surfaces::face_sheet(self.body, s.face).map_err(|e| solidcore_ops::Error::Record(e.to_string()))?;
        solidcore_ops::curve::offset_on_surface_measured_over(&s.curve, range, sheet.record(), distance, s.side, tolerance, self.ops_measure())
            .map(|o| (o.curve, o.deviation))
    }

    /// The kernel's name for [`Region::measure`].
    fn ops_measure(&self) -> solidcore_ops::curve::OffsetMeasure {
        match self.measure {
            OffsetMeasure::Surface => solidcore_ops::curve::OffsetMeasure::Surface,
            OffsetMeasure::Straight => solidcore_ops::curve::OffsetMeasure::Straight,
        }
    }

    /// `s` over `range` offset `distance` within `tolerance`: on its face alone where the face has
    /// no smooth neighbour, else on across the joined faces. Where the offset across them fails
    /// other than by leaving them or by a stop (a fold past a neighbour's curvature, a fit past
    /// the tolerance), the face alone: nothing that built before is refused. `probe` is the
    /// tolerance a probe of a sliver of the source runs at alone (main's: the distance); across,
    /// the crossing's settling and join need the offset's own. A straight measure's probe runs at
    /// the offset's own tolerance too: its chord search settles to a tenth of it, and a probe
    /// settled to a tenth of the distance could stay where the offset itself leaves.
    fn offset(
        &self,
        s: &Source,
        range: [f64; 2],
        distance: f64,
        tolerance: f64,
        probe: Option<f64>,
    ) -> std::result::Result<(brep::Curve, f64), solidcore_ops::Error> {
        let probe = if self.measure == OffsetMeasure::Straight { None } else { probe };
        let Some(form) = &self.ops else { return self.alone(s, range, distance, probe.unwrap_or(tolerance)) };
        let (ops, order) = &**form;
        // a geodesic over a face's trims (a hole) leaves it
        let on_face = |f: usize, p: [f64; 3]| self.holds(f, Vec3::from(p), tolerance);
        match solidcore_ops::tangent::across::offset_across_faces_measured(
            ops,
            order,
            s.face,
            &s.curve,
            range,
            distance,
            s.side,
            tolerance,
            crate::smooth_edges::ANGLE,
            &on_face,
            self.ops_measure(),
        ) {
            Ok(o) => Ok((o.curve, o.deviation)),
            Err(e) if leaves_surface(&e) || crate::body::ops_stopped(&e) => Err(e),
            // a straight distance the faces do not reach is refused, not tried again on the
            // source's face alone (where its geodesic would only leave the face)
            Err(e) if self.measure == OffsetMeasure::Straight && e.to_string().contains(OUT_OF_REACH) => Err(e),
            Err(_) => self.alone(s, range, distance, probe.unwrap_or(tolerance)),
        }
    }
}

/// The offset of `from` on face `face` of `body` by `distance` (mm, > 0) measured along the face,
/// within `tolerance` mm. From a face's edge the offset goes into the face; from curves lying on
/// the face it goes to the side `toward` (a point on the face) lies on. See the module notes for
/// what is cut and what is refused.
pub fn offset_on_face(body: &Body, face: usize, from: OffsetFrom<'_>, distance: f64, toward: Vec3, tolerance: f64) -> Result<FaceOffset> {
    offset_on_face_to(body, face, from, distance, toward, tolerance, false)
}

/// [`offset_on_face`], to the other side of curves lying on the face than `toward` when `flip`
/// (the side point stays where it was picked; the offset goes the other way). From a face's edge
/// the offset always goes into the face, so `flip` is refused there.
pub fn offset_on_face_to(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: Vec3,
    tolerance: f64,
    flip: bool,
) -> Result<FaceOffset> {
    offset_on_face_measured(body, face, from, distance, toward, tolerance, flip, OffsetMeasure::Surface)
}

/// [`offset_on_face_to`] with the distance measured as `measure` says (#34047): along the face
/// (each point the end of the geodesic of that length leaving the source square to it), or in a
/// straight line (each point that far from the source in 3D, on the face: the kernel's
/// `solidcore::curve::straight_offset`). The source, the side, the faces joined smoothly, the
/// cut to the outline and the refusals are the same; a straight distance the face does not
/// reach from the source is refused.
#[allow(clippy::too_many_arguments)]
pub fn offset_on_face_measured(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: Vec3,
    tolerance: f64,
    flip: bool,
    measure: OffsetMeasure,
) -> Result<FaceOffset> {
    if flip && matches!(from, OffsetFrom::Edge(_)) {
        return Err(KernelError::Invalid(
            "offset curve: from an edge of the face the curve always goes into the face; Flip is for a curve lying on the face".into(),
        ));
    }
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the distance must be a positive number".into()));
    }
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(KernelError::Invalid("offset curve: the tolerance must be a positive number".into()));
    }
    let size = body.size().max(1e-9);
    let accept = size * 1e-6 + 1e-6;
    // the faces joined to this one across smooth edges, this one first (alone where the walk
    // fails; a stop is passed on)
    let form = body.ops_body();
    let faces = match &form {
        Some(form) => {
            let (ops, order) = &**form;
            match solidcore_ops::tangent::tangent_face_chain_ordered(ops, order, &[face], crate::smooth_edges::ANGLE) {
                Ok(chain) => chain.members,
                Err(e) if crate::body::ops_stopped(&e) => return Err(KernelError::Stopped(format!("offset curve: {e}"))),
                Err(_) => vec![face],
            }
        }
        None => vec![face],
    };
    // each joined face's trims; where one cannot be read, the face alone
    let mut trims = Vec::with_capacity(faces.len());
    for &f in &faces {
        match FaceTrims::new(body, f) {
            Ok(t) => trims.push(t),
            Err(e) if f == face => return Err(e),
            Err(_) => {
                trims.clear();
                break;
            }
        }
    }
    let alone = faces.len() < 2 || trims.is_empty();
    if trims.is_empty() {
        trims.push(FaceTrims::new(body, face)?);
    }
    let ons: Vec<OnFace<'_>> = trims.iter().map(|t| OnFace { trims: t, accept, eps: t.widths(size * 1e-6 + 1e-7) }).collect();
    let region = Region { body, ops: if alone { None } else { form.clone() }, faces: if alone { vec![face] } else { faces }, on: &ons, measure };
    let on_face = |f: usize| region.faces.iter().position(|&g| g == f).and_then(|i| ons.get(i));
    let on = on_face(face).ok_or_else(|| KernelError::Failed("offset curve: the face's trims".into()))?;
    let sheet = crate::surfaces::face_sheet(body, face)?;
    let mut edge_at = None;
    let mut stopped_at = Vec::new();
    // the ends of the edge pieces that made a curve: where the chain built stops
    let mut built_ends: Vec<[Vec3; 2]> = Vec::new();
    let sources = match from {
        OffsetFrom::Edge(at) => {
            let (first, on_edge, index) = edge_source(body, face, at, size)?;
            edge_at = Some(on_edge);
            // the tangent chain of edges bounding the joined faces, each piece into its own face
            let pieces = match &form {
                Some(form) => {
                    let (ops, order) = &**form;
                    match solidcore_ops::tangent::across::boundary_chain(ops, order, face, index, crate::smooth_edges::ANGLE) {
                        Ok(chain) => chain.pieces.iter().map(|p| (p.edge, p.face)).collect(),
                        Err(e) if crate::body::ops_stopped(&e) => return Err(KernelError::Stopped(format!("offset curve: {e}"))),
                        Err(_) => vec![(index, face)],
                    }
                }
                None => vec![(index, face)],
            };
            // a lone face's edge alone, as before; its ends are where its chain stops
            let mut pieces: Vec<(usize, usize)> = if region.ops.is_some() { pieces } else { vec![(index, face)] };
            // the picked edge's offset first, as before the chain: a refresh that reuses curve
            // ids by place keeps it where it was (the wires join in any order)
            pieces.sort_by_key(|&p| p != (index, face));
            let mut out = Vec::with_capacity(pieces.len());
            for (e, f) in pieces {
                let step = (size * 1e-3).min(0.5 * distance);
                if e == index && f == face {
                    let mut s = first.clone();
                    s.side = on.edge_side(&s, sheet.record(), step)?;
                    out.push(s);
                    continue;
                }
                // a piece of the chain that cannot be read is left out: the chain stops at it
                let piece = on_face(f).ok_or_else(|| KernelError::Failed("offset curve: a joined face's trims".into())).and_then(|piece_on| {
                    let mut s = edge_piece(body, f, e)?;
                    s.side = piece_on.edge_side(&s, crate::surfaces::face_sheet(body, f)?.record(), step)?;
                    Ok(s)
                });
                match piece {
                    Ok(s) => out.push(s),
                    Err(e @ KernelError::Stopped(_)) => return Err(e),
                    Err(_) => {}
                }
            }
            out
        }
        OffsetFrom::Curves(curves) => {
            if curves.is_empty() {
                return Err(KernelError::Invalid("offset curve: no curve to offset".into()));
            }
            let mut out = Vec::new();
            for (curve, range) in curves {
                check_on_faces(&ons, curve, *range, tolerance)?;
                // each part on the face it lies on (the picked face first): a curve that runs on
                // across a smooth edge (an offset curve's own wire) is offset from each face
                for (i, f) in region.faces.iter().copied().enumerate() {
                    let first =
                        |p: Vec3| ons.get(i).is_some_and(|o| o.inside_near(p, tolerance)) && !ons.iter().take(i).any(|o| o.inside_near(p, tolerance));
                    let (runs, _) = cut(&first, curve, *range)?;
                    for run in runs {
                        // a part of a curve that runs on across a smooth edge (a part on a
                        // joined face, or one of its parts on this face) that cannot be sided is
                        // left out; a curve wholly on this face is sided or refused as before
                        let whole = f == face && run == *range;
                        let side = if whole {
                            curve_side(curve, run, sheet.record(), toward, distance, size, on.accept)?
                        } else {
                            let Ok(part) = crate::surfaces::face_sheet(body, f) else { continue };
                            let Ok(side) = curve_side(curve, run, part.record(), toward, distance, size, on.accept) else { continue };
                            side
                        };
                        let side = match (flip, side) {
                            (false, side) => side,
                            (true, OffsetSide::Left) => OffsetSide::Right,
                            (true, OffsetSide::Right) => OffsetSide::Left,
                        };
                        out.push(Source { curve: curve.clone(), range: run, face: f, side, chained: !whole });
                    }
                }
            }
            out
        }
    };
    // the offset is fitted within `tolerance` of the surface: a point that near a face is on it
    let inside = |p: Vec3| ons.iter().any(|o| o.inside_near(p, tolerance));
    let mut out = FaceOffset { curves: Vec::new(), deviation: 0.0, clipped: false, edge_at, stopped_at: Vec::new() };
    for s in sources {
        let made = match region.offset(&s, s.range, distance, tolerance, None) {
            Ok(o) => Ok(vec![(o, s.range)]),
            // Some geodesics leave the faces: the runs of the source whose geodesics stay (cut,
            // even where none does).
            Err(e) if leaves_surface(&e) => {
                out.clipped = true;
                staying_runs(&s, &region, distance, tolerance).and_then(|runs| {
                    runs.into_iter()
                        .map(|r| region.offset(&s, r, distance, tolerance, None).map(|o| (o, r)).map_err(refused))
                        .collect::<Result<Vec<_>>>()
                })
            }
            Err(e) => Err(refused(e)),
        };
        let offsets = match made {
            Ok(o) => o,
            Err(e @ KernelError::Stopped(_)) => return Err(e),
            Err(e) if leaves_out(s.chained, region.measure == OffsetMeasure::Straight, &e) => continue,
            Err(e) => return Err(e),
        };
        let before = out.curves.len();
        let ends = matches!(from, OffsetFrom::Edge(_)).then(|| source_ends(&s)).flatten();
        for ((curve, deviation), run) in offsets {
            if run != s.range {
                out.clipped = true;
                // where the geodesics stopped staying: the run's offset ends inside the source's
                if let (Ok(c), Some([lo, hi])) = (ExactCurve::read(&curve), curve_range(&curve)) {
                    stopped_at.extend((run[0] != s.range[0]).then(|| c.point(lo)).flatten());
                    stopped_at.extend((run[1] != s.range[1]).then(|| c.point(hi)).flatten());
                }
            }
            out.deviation = out.deviation.max(deviation);
            let range = curve_range(&curve).ok_or_else(|| KernelError::Failed("offset curve: the kernel's offset has no range".into()))?;
            let (pieces, clipped) = cut(&inside, &curve, range)?;
            out.clipped |= clipped;
            if clipped {
                // where the outline cut it: the ends of the pieces kept that are not the offset's own
                if let Ok(c) = ExactCurve::read(&curve) {
                    for t in pieces.iter().flat_map(|&[lo, hi]| [lo, hi]).filter(|&t| t != range[0] && t != range[1]) {
                        stopped_at.extend(c.point(t));
                    }
                }
            }
            out.curves.extend(pieces.into_iter().map(|r| (curve.clone(), r)));
        }
        if out.curves.len() > before {
            built_ends.extend(ends);
        }
    }
    stopped_at.extend(run_ends(&built_ends, accept));
    if out.curves.is_empty() {
        return Err(KernelError::Invalid(format!("offset curve: at {distance} mm the offset runs off the face everywhere; use a smaller distance")));
    }
    out.stopped_at = stopped_at;
    Ok(out)
}

/// The points of a source's two ends, its range's ends on its curve.
fn source_ends(s: &Source) -> Option<[Vec3; 2]> {
    let c = ExactCurve::read(&s.curve).ok()?;
    Some([c.point(s.range[0])?, c.point(s.range[1])?])
}

/// Where a chain of pieces (each its two end points, in any order) stops: the kernel's
/// (`solidcore_ops::tangent::across::chain_stops`), the ends that no other end meets within `tol`.
pub(crate) fn run_ends(pieces: &[[Vec3; 2]], tol: f64) -> Vec<Vec3> {
    let pieces: Vec<[[f64; 3]; 2]> = pieces.iter().map(|[a, b]| [(*a).into(), (*b).into()]).collect();
    solidcore_ops::tangent::across::chain_stops(&pieces, tol).into_iter().map(Vec3::from).collect()
}

/// The kernel's refusal of a geodesic that runs out of the surface's parameter box.
fn leaves_surface(e: &solidcore_ops::Error) -> bool {
    e.to_string().contains("leaves the surface")
}

/// What the kernel's straight measure says when the face does not reach the distance from the
/// source (`solidcore::curve::straight_offset`).
const OUT_OF_REACH: &str = "finds no point that far in a straight line";

/// Whether a source's refusal `e` leaves it out of the offset (the chain stops before it) rather
/// than refusing the offset: only for a piece of an edge's tangent chain other than the edge
/// picked (`chained`). Measured `straight`, only where its points leave the faces (the outline
/// cuts them, as along the face): a station the straight distance does not reach, or one the
/// polish does not settle, refuses the whole offset as it does from the picked edge (#34047).
pub(crate) fn leaves_out(chained: bool, straight: bool, e: &KernelError) -> bool {
    chained && (!straight || e.to_string().contains("leaves the surface"))
}

/// Runs of the source probed along it.
const PROBES: usize = 32;

/// The parts of the source whose geodesics stay on the face's surface: the source probed at
/// [`PROBES`] + 1 points (the kernel's offset of a sliver of it there), each change between
/// staying and leaving found by bisection, each run pulled in by a millionth of the source's range
/// at an end found so. Empty when every probe leaves.
fn staying_runs(s: &Source, region: &Region<'_>, distance: f64, tolerance: f64) -> Result<Vec<[f64; 2]>> {
    let [a, b] = s.range;
    let sliver = (b - a) * 1e-6;
    let stays = |t: f64| -> Result<bool> {
        let r = if t + sliver <= b { [t, t + sliver] } else { [t - sliver, t] };
        match region.offset(s, r, distance, tolerance, Some(distance)) {
            Ok(_) => Ok(true),
            Err(e) if leaves_surface(&e) => Ok(false),
            Err(e) => Err(refused(e)),
        }
    };
    let at = |k: usize| probe(s.range, k);
    let mut valid = Vec::with_capacity(PROBES + 1);
    for k in 0..=PROBES {
        valid.push(stays(at(k))?);
    }
    let edge = |out: f64, inn: f64| -> Result<f64> {
        let (mut out, mut inn) = (out, inn);
        for _ in 0..EDGE_STEPS / 2 {
            let mid = 0.5 * (out + inn);
            if stays(mid)? { inn = mid } else { out = mid }
        }
        // Pulled in, so the run's own end stays too.
        Ok(inn + (out - inn).signum() * -sliver)
    };
    let mut runs = Vec::new();
    let mut k = 0;
    while k <= PROBES {
        if !valid.get(k).copied().unwrap_or(false) {
            k += 1;
            continue;
        }
        let start = k;
        while valid.get(k + 1).copied().unwrap_or(false) {
            k += 1;
        }
        let lo = if start == 0 { a } else { edge(at(start - 1), at(start))? };
        let hi = if k == PROBES { b } else { edge(at(k + 1), at(k))? };
        if hi > lo {
            runs.push([lo, hi]);
        }
        k += 1;
    }
    Ok(runs)
}

/// The `k`th of the [`PROBES`] + 1 probes over `range`, its ends exactly the range's own (in
/// floating point `a + (b - a)` need not be `b`: over [-0.1, 0.2] it is 0.20000000000000004,
/// past the curve's interval).
pub(crate) fn probe([a, b]: [f64; 2], k: usize) -> f64 {
    if k >= PROBES { b } else { a + (b - a) * k as f64 / PROBES as f64 }
}

fn refused(e: solidcore_ops::Error) -> KernelError {
    if crate::body::ops_stopped(&e) {
        return KernelError::Stopped(format!("offset curve: {e}"));
    }
    match e {
        solidcore_ops::Error::Argument => KernelError::Invalid("offset curve: the kernel does not take this curve or distance".into()),
        other => KernelError::Invalid(format!("offset curve: {other}")),
    }
}

/// The face's edge nearest `at` (each edge's closest point to it over its whole interval, the
/// kernel's), on its interval, with the side the face lies on: the face is to the left of its
/// loop's direction about the surface's own normal, so to the left of the edge's curve where the
/// loop runs along it, else to the right. Also that closest point, where the link keeps the edge,
/// and the edge's index.
fn edge_source(body: &Body, face: usize, at: Vec3, size: f64) -> Result<(Source, Vec3, usize)> {
    let r = body.record();
    let f = r.faces.get(face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {face}")))?;
    let mut best: Option<(f64, [f64; 3], usize, bool)> = None;
    for wire in &f.loops {
        let brep::Loop::Edges { edges } = wire else { continue };
        for use_ in edges {
            let edge = r.edges.get(use_.edge as usize).ok_or_else(|| KernelError::Invalid("offset curve: a loop names a missing edge".into()))?;
            let Ok(Some(c)) = solidcore_ops::curve::closest_point_over(edge.parameters(), edge.interval, at.into(), size * 1e-9) else { continue };
            if best.is_none_or(|(bd, ..)| c.distance < bd) {
                best = Some((c.distance, c.point, use_.edge as usize, use_.forward));
            }
        }
    }
    let (d, p, index, forward) = best.ok_or_else(|| KernelError::Invalid("offset curve: the face has no edges".into()))?;
    if d > size * 0.05 {
        return Err(KernelError::Invalid("offset curve: the edge point is not on an edge of the face".into()));
    }
    let edge = r.edges.get(index).ok_or_else(|| KernelError::Invalid("offset curve: a loop names a missing edge".into()))?;
    let side = if forward { OffsetSide::Left } else { OffsetSide::Right };
    Ok((Source { curve: edge.parameters().clone(), range: edge.interval, face, side, chained: false }, Vec3::from(p), index))
}

/// Edge `edge` of face `face` as a source into the face, the side the loop's direction gives
/// (as [`edge_source`]; the vote then decides).
fn edge_piece(body: &Body, face: usize, edge: usize) -> Result<Source> {
    let r = body.record();
    let missing = || KernelError::Invalid("offset curve: the chain names a missing edge".into());
    let f = r.faces.get(face).ok_or_else(missing)?;
    let forward = f
        .loops
        .iter()
        .filter_map(|l| match l {
            brep::Loop::Edges { edges } => Some(edges),
            _ => None,
        })
        .flatten()
        .find(|u| u.edge as usize == edge)
        .map(|u| u.forward)
        .ok_or_else(missing)?;
    let e = r.edges.get(edge).ok_or_else(missing)?;
    let side = if forward { OffsetSide::Left } else { OffsetSide::Right };
    Ok(Source { curve: e.parameters().clone(), range: e.interval, face, side, chained: true })
}

/// The side of a curve on the face `toward` lies on: an offset by a small step to the left, and
/// whether its nearest point to `toward` is nearer than the curve's (each the kernel's closest
/// point). A point within `on` (the face's own tolerance) of the curve lies on it; the step is
/// less than the point's distance, so a point near the curve still has its side.
fn curve_side(curve: &brep::Curve, range: [f64; 2], sheet: &brep::Brep, toward: Vec3, distance: f64, size: f64, on: f64) -> Result<OffsetSide> {
    let nearest = |c: &brep::Curve, r: [f64; 2]| -> Option<f64> {
        solidcore_ops::curve::closest_point_over(c, r, toward.into(), size * 1e-9).ok().flatten().map(|p| p.distance)
    };
    let here = nearest(curve, range).ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
    let on_curve = || KernelError::Invalid("offset curve: the side point lies on the curve; pick a point on the side to offset to".into());
    if here <= on {
        return Err(on_curve());
    }
    let step = (size * 1e-3).min(0.5 * distance).min(0.5 * here);
    for (probe, toward_is) in [(OffsetSide::Left, [OffsetSide::Left, OffsetSide::Right]), (OffsetSide::Right, [OffsetSide::Right, OffsetSide::Left])]
    {
        let Ok(o) = solidcore_ops::curve::offset_on_surface_over(curve, range, sheet, step, probe, step * 1e-2) else { continue };
        let Some(there) = curve_range(&o.curve).and_then(|r| nearest(&o.curve, r)) else { continue };
        if (there - here).abs() <= step * 1e-3 {
            break;
        }
        let [nearer, farther] = toward_is;
        return Ok(if there < here { nearer } else { farther });
    }
    Err(on_curve())
}

/// A record curve's own parameter range: a line's [0, 1], a spline's knots'.
fn curve_range(c: &brep::Curve) -> Option<[f64; 2]> {
    match c {
        brep::Curve::Line { .. } => Some([0.0, 1.0]),
        brep::Curve::Spline { knots, .. } | brep::Curve::RationalSpline { knots, .. } => Some([*knots.first()?, *knots.last()?]),
        _ => None,
    }
}

/// The face's trims, read for points on it.
struct OnFace<'a> {
    trims: &'a FaceTrims<'a>,
    /// How far from the surface a point may lie and still be on it (mm).
    accept: f64,
    /// The (u, v) widths of the boundary's tolerance.
    eps: [f64; 2],
}

impl OnFace<'_> {
    /// The side of an edge the face is on: the side whose offset by a small `step` along the
    /// whole edge lies in the face at more of [`SIDE_VOTES`] points spread along it inside its
    /// ends (the loop's guess on a tie), so a narrow place on the edge (a notch near it) does not
    /// decide; the boundary cut then keeps the parts where the offset fits.
    fn edge_side(&self, s: &Source, sheet: &brep::Brep, step: f64) -> Result<OffsetSide> {
        let other = match s.side {
            OffsetSide::Left => OffsetSide::Right,
            OffsetSide::Right => OffsetSide::Left,
        };
        let votes = |side: OffsetSide, range: [f64; 2]| -> usize {
            let Ok(o) = solidcore_ops::curve::offset_on_surface_over(&s.curve, range, sheet, step, side, step * 1e-2) else { return 0 };
            let Some([lo, hi]) = curve_range(&o.curve) else { return 0 };
            let Ok(e) = ExactCurve::read(&o.curve) else { return 0 };
            (1..SIDE_VOTES).filter(|&k| e.point(lo + (hi - lo) * k as f64 / SIDE_VOTES as f64).is_some_and(|p| self.inside(p))).count()
        };
        // The whole edge; where its offset leaves the surface on both sides, its middle half.
        let [a, b] = s.range;
        for range in [s.range, [a + 0.25 * (b - a), b - 0.25 * (b - a)]] {
            let (guess, against) = (votes(s.side, range), votes(other, range));
            if guess > 0 || against > 0 {
                return Ok(if against > guess { other } else { s.side });
            }
        }
        Err(KernelError::Invalid("offset curve: the face lies on neither side of the edge".into()))
    }

    fn inside(&self, p: Vec3) -> bool {
        self.inside_near(p, 0.0)
    }

    /// [`Self::inside`] for a point that may lie off the surface by `near` too (an offset fitted
    /// within that tolerance).
    fn inside_near(&self, p: Vec3, near: f64) -> bool {
        self.trims.uv_of(p, self.accept.max(near)).is_some_and(|uv| self.trims.contains(uv, self.eps))
    }
}

/// Refused unless the curve lies on one of the faces (`ons`) at every sample, off its surface by
/// up to `tolerance` too (a fitted curve, an offset curve's own, lies within its tolerance of it).
fn check_on_faces(ons: &[OnFace<'_>], curve: &brep::Curve, [a, b]: [f64; 2], tolerance: f64) -> Result<()> {
    let c = ExactCurve::read(curve).map_err(|e| KernelError::Invalid(format!("offset curve: {e}")))?;
    if !(a.is_finite() && b.is_finite() && b > a) {
        return Err(KernelError::Invalid("offset curve: the curve's interval is empty".into()));
    }
    for k in 0..=SAMPLES {
        let p = c
            .point(a + (b - a) * k as f64 / SAMPLES as f64)
            .ok_or_else(|| KernelError::Failed("offset curve: the curve does not evaluate".into()))?;
        if !ons.iter().any(|o| o.inside_near(p, tolerance)) {
            return Err(KernelError::Invalid(format!("offset curve: the curve is not on the face (at {:.4}, {:.4}, {:.4})", p.x, p.y, p.z)));
        }
    }
    Ok(())
}

/// The parts of `curve` over `[a, b]` inside the faces (`inside`), each cut where it crosses their
/// boundary (found by bisection between samples), and whether anything was cut off.
fn cut(inside: &impl Fn(Vec3) -> bool, curve: &brep::Curve, [a, b]: [f64; 2]) -> Result<(Vec<[f64; 2]>, bool)> {
    let c = ExactCurve::read(curve).map_err(|e| KernelError::Failed(format!("offset curve: {e}")))?;
    let at = |k: usize| a + (b - a) * k as f64 / SAMPLES as f64;
    let inside = |t: f64| c.point(t).is_some_and(inside);
    let valid: Vec<bool> = (0..=SAMPLES).map(|k| inside(at(k))).collect();
    let edge = |out: f64, inn: f64| {
        let (mut out, mut inn) = (out, inn);
        for _ in 0..EDGE_STEPS {
            let mid = 0.5 * (out + inn);
            if inside(mid) { inn = mid } else { out = mid }
        }
        inn
    };
    let mut pieces = Vec::new();
    let mut k = 0;
    while k <= SAMPLES {
        if !valid.get(k).copied().unwrap_or(false) {
            k += 1;
            continue;
        }
        let start = k;
        while valid.get(k + 1).copied().unwrap_or(false) {
            k += 1;
        }
        let lo = if start == 0 { a } else { edge(at(start - 1), at(start)) };
        let hi = if k == SAMPLES { b } else { edge(at(k + 1), at(k)) };
        if hi > lo {
            pieces.push([lo, hi]);
        }
        k += 1;
    }
    Ok((pieces, valid.iter().any(|v| !v)))
}

#[cfg(test)]
mod region_tests {
    use super::*;
    use solidcore_record::{Plane, Seg2, Vec2};

    /// The plane y = 0 (x in [0, 20], z in [0, 10]) extruded 10 up from the line (0, 0)-(20, 0).
    /// A leg's sample is fitted within the offset's tolerance of its face, so the region holds a
    /// point 1e-3 off the plane at the tolerance 1e-2 (the default's order), past the face's own
    /// 1e-6-of-its-size reading (about 2.2e-5 here); at the tolerance 1e-4 it does not.
    #[test]
    fn a_region_holds_a_point_off_its_face_within_the_offsets_tolerance() {
        let body = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }]], 0.0, 10.0).unwrap();
        let size = body.size().max(1e-9);
        let trims = FaceTrims::new(&body, 0).unwrap();
        let ons = [OnFace { trims: &trims, accept: size * 1e-6 + 1e-6, eps: trims.widths(size * 1e-6 + 1e-7) }];
        let region = Region { body: &body, faces: vec![0], on: &ons, ops: None, measure: OffsetMeasure::Surface };
        let off = Vec3::new(10.0, 1e-3, 5.0);
        assert!(!ons[0].inside(off));
        assert!(region.holds(0, off, 1e-2));
        assert!(!region.holds(0, off, 1e-4));
        // outside the trims at any tolerance
        assert!(!region.holds(0, Vec3::new(25.0, 0.0, 5.0), 1e-2));
    }
}

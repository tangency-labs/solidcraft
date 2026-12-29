//! Surface lofts all the way round: every section closes, one of them at least a body's edges
//! (main's #37918), each end held to its face with the order asked for.
//!
//! Flat sections held by position are lofted through their own curves (`scx_make::loft::loft_uncapped`)
//! where one has corners, which that loft pairs, or where all are circles. Between other sections
//! without a corner it pairs from where each curve starts, which is only how it was drawn. Every other
//! loft is blended through stations at even lengths along the sections
//! (`scx_make::section_blend_closed`): they pair by position along their length, the way round and the
//! start being the ones [`pair_with`] finds, so how a section is drawn makes no difference. An end above
//! `g0` goes on past the body's edges on one side all the way round ([`Leave::Past`]).

use scx_make::{EndOrder, SectionFrame};
use solidcraft_values::{Plane, Seg2, Vec2};

use super::*;
use crate::loft_shape::{xp, xv};
use crate::point_path::PathPiece;
use crate::{PathSeg, SpaceLoftSection};

/// A section of a loft through closed sections. `B` is the kernel's body.
#[derive(Debug)]
pub enum ClosedLoftSection<'a, B = Body> {
    /// A closed chain of `body`'s edges, each picked by a point on it.
    Edges { body: &'a B, edges: &'a [Vec3] },
    /// A closed chain of sketch curves. Of a planar one, `joins` says which segments go on the drawn
    /// curve of the segment before, and `chords` which are the chord after the segment before on one
    /// drawn curve the sketch gives only as chords (none given: none). A path in space says both
    /// itself.
    Curves { section: &'a SpaceLoftSection, joins: &'a [bool], chords: &'a [bool] },
}

/// What [`closed_loft`] made.
#[derive(Debug)]
pub struct ClosedLoft {
    pub body: Body,
    /// Whether a section has a corner the surface may round.
    pub corners: bool,
    /// Why flat sections held by position were blended through stations after all.
    pub blended: Option<String>,
}

/// The least turn (radians) at a joint of a section's curves that is a corner: one degree, as main's.
const CORNER_TURN: f64 = std::f64::consts::PI / 180.0;

/// A section as the loft reads it.
struct Read<'a> {
    /// The body and its chain of edges, for a section picked on one.
    held: Option<(&'a Body, Chain)>,
    line: ChainLine,
    /// The section's curves, in order, and whether each goes on the curve of the one before.
    segs: Vec<PathSeg>,
    joins: Vec<bool>,
    corners: bool,
    /// The widest gap at a joint of the section's curves: none can lie nearer to all of it.
    loose: f64,
    /// The plane and the segments of a planar sketch section, as drawn.
    drawn: Option<(Plane, Vec<Seg2>)>,
}

impl<'a> Read<'a> {
    fn of(section: &ClosedLoftSection<'a, Body>) -> Result<Read<'a>> {
        let (held, segs, joins, chords, drawn) = match section {
            ClosedLoftSection::Edges { body, edges } => {
                body.require_brep("loft")?;
                let chain = chain(body, edges)?;
                if !closes(body, &chain) {
                    return Err(KernelError::Invalid("the picked edges do not close".into()));
                }
                let (mut segs, mut joins) = (Vec::new(), Vec::new());
                for &(e, forward) in &chain {
                    let mut path = crate::point_path::edge_path(body, e)?;
                    if !forward {
                        path.reverse();
                        path.iter_mut().for_each(|s| *s = s.reversed());
                    }
                    joins.extend((0..path.len()).map(|i| i > 0));
                    segs.extend(path);
                }
                // An edge that closes on itself without a corner goes on round.
                if chain.len() == 1
                    && segs.len() > 1
                    && turn(segs.last(), segs.first()).is_some_and(|a| a <= CORNER_TURN)
                    && let Some(first) = joins.first_mut()
                {
                    *first = true;
                }
                (Some((*body, chain)), segs, joins.clone(), joins, None)
            }
            ClosedLoftSection::Curves { section: SpaceLoftSection::Planar { plane, segs }, joins, chords } => {
                let path = segs.iter().map(|s| PathSeg::of_sketch(plane, s)).collect();
                (None, path, joins.to_vec(), chords.to_vec(), Some((*plane, segs.clone())))
            }
            ClosedLoftSection::Curves { section: SpaceLoftSection::Space(path), .. } => {
                let pieces = path.segs_by_piece()?;
                // A path's first segment starts its first curve.
                let joins: Vec<bool> =
                    std::iter::once(false).chain(pieces.windows(2).map(|w| matches!(w, [a, b] if a.1 == b.1))).take(pieces.len()).collect();
                let by_points = |i: usize| matches!(path.pieces.get(i), Some(PathPiece::Polyline(_)));
                // One curve held by points turns at the point it closes at, as at the others, where the
                // curve does not.
                let alone = path.pieces.len() == 1;
                let chords = joins.iter().zip(&pieces).map(|(j, (_, piece))| (*j || alone) && by_points(*piece)).collect();
                (None, pieces.into_iter().map(|(s, _)| s).collect(), joins, chords, None)
            }
        };
        let line = match &held {
            Some((body, chain)) => ChainLine::of(body, chain)?,
            None => ChainLine::round(segs.iter().map(crate::scx::ops::sweeps::path_curve).collect::<Result<_>>()?)?,
        };
        let before = segs.iter().cycle().skip(segs.len().saturating_sub(1));
        let corners = before
            .zip(&segs)
            .enumerate()
            .any(|(i, (a, b))| !chords.get(i).copied().unwrap_or(false) && turn(Some(a), Some(b)).is_some_and(|a| a > CORNER_TURN));
        let loose = segs.iter().cycle().skip(segs.len().saturating_sub(1)).zip(&segs).map(|(a, b)| a.end().dist(b.start())).fold(0.0, f64::max);
        Ok(Read { held, line, segs, joins, corners, loose, drawn })
    }

    /// Whether the section is one circle, in any number of arcs.
    fn is_circle(&self) -> bool {
        let Some(PathSeg::Arc { a, center, .. }) = self.segs.first() else { return false };
        let r = a.dist(*center);
        let same = |s: &PathSeg| matches!(s, PathSeg::Arc { a, center: c, .. } if c.dist(*center) <= 1e-9 * r && (a.dist(*c) - r).abs() <= 1e-9 * r);
        !self.corners && self.segs.iter().all(same)
    }

    /// The section's plane and its curves on it, exactly; a body's edges' plane faces `towards`.
    /// `None` where it is not flat, or where one of its curves is none a sketch has.
    fn flat(&self, towards: Vec3) -> Option<(Plane, Vec<Seg2>)> {
        if let Some(drawn) = &self.drawn {
            return Some(drawn.clone());
        }
        let n = PathSeg::plane_normal(&self.segs, 1e-9)?;
        let n = if n.dot(towards) < 0.0 { -n } else { n };
        let origin = self.segs.first()?.start();
        let away = self.segs.iter().map(PathSeg::end).chain(self.segs.iter().filter_map(|s| Some(s.along(0.5)?.0)));
        let x = away.map(|p| p - origin).max_by(|a, b| a.len().total_cmp(&b.len()))?;
        let x = (x - n * x.dot(n)).normalized()?;
        let plane = Plane::new(origin, x, n.cross(x))?;
        Some((plane, self.segs.iter().map(|s| flat_seg(s, &plane)).collect::<Option<_>>()?))
    }
}

/// The angle (radians) between the way `a` ends and the way `b` starts.
fn turn(a: Option<&PathSeg>, b: Option<&PathSeg>) -> Option<f64> {
    let (a, b) = (a?.along(1.0)?.1, b?.along(0.0)?.1);
    Some(a.cross(b).len().det_atan2(a.dot(b)))
}

/// A path segment that lies on `plane` as the sketch segment it is there exactly.
fn flat_seg(s: &PathSeg, plane: &Plane) -> Option<Seg2> {
    let at = |p: Vec3| Vec2::new((p - plane.origin).dot(plane.x), (p - plane.origin).dot(plane.y));
    match *s {
        PathSeg::Line { a, b } => Some(Seg2::Line { a: at(a), b: at(b) }),
        PathSeg::Arc { a, center, axis, angle } => {
            let (start, center) = (at(a), at(center));
            let r = start - center;
            let up = axis.dot(plane.x.cross(plane.y));
            Some(Seg2::Arc { center, radius: r.len(), start: r.y.det_atan2(r.x), sweep: angle * up.signum() })
        }
        PathSeg::Curve { .. } | PathSeg::Helix { .. } => None,
        PathSeg::Bezier(b) => {
            let ctrl = b.ctrl();
            let points: Vec<Vec2> = ctrl.iter().map(|h| at(Vec3::new(h.x / h.w, h.y / h.w, h.z / h.w))).collect();
            let w = ctrl.first()?.w;
            let even = ctrl.iter().all(|h| (h.w - w).abs() <= 1e-15 * w.abs());
            match points.as_slice() {
                &[a, b] if even => Some(Seg2::Line { a, b }),
                &[a, q, b] if even => Some(Seg2::Cubic { p0: a, p1: a + (q - a) * (2.0 / 3.0), p2: b + (q - b) * (2.0 / 3.0), p3: b }),
                &[a, apex, b] => {
                    let [h0, h1, h2] = ctrl else { return None };
                    let w = h1.w / (h0.w * h2.w).sqrt();
                    (w.is_finite() && w > 0.0).then_some(Seg2::Conic { a, apex, b, w })
                }
                &[p0, p1, p2, p3] if even => Some(Seg2::Cubic { p0, p1, p2, p3 }),
                points if even && points.len() <= solidcraft_values::MAX_BEZIER_CTRL => {
                    let mut p = [Vec2::ZERO; solidcraft_values::MAX_BEZIER_CTRL];
                    p.iter_mut().zip(points).for_each(|(slot, q)| *slot = *q);
                    Some(Seg2::Bezier { n: u8::try_from(points.len() - 1).ok()?, p })
                }
                _ => None,
            }
        }
    }
}

/// Whether the flat `sections` all lie in one plane. Between two of them there is a sheet, but no
/// solid, and scx's loft of closed sections is a solid's.
fn in_one_plane(sections: &[(Plane, Vec<Seg2>)]) -> bool {
    let Some((first, _)) = sections.first() else { return false };
    let n = first.x.cross(first.y);
    sections.iter().all(|(p, segs)| {
        let off = |q: Vec2| (p.to_world(q) - first.origin).dot(n).abs() <= 1e-9;
        p.x.cross(p.y).cross(n).len() <= 1e-12 && segs.iter().all(|s| off(s.start()) && off(s.point_at(0.5)))
    })
}

/// A sheet through closed `sections`, in order ([module](self)), leaving the first and the last with
/// `orders` and shaped there by `crown` (−0.9 to 3) where that is above `g0`.
///
/// A blended sheet takes `samples` stations of each section, and more where it would otherwise lie
/// further from a body's edges, or from a drawn section without corners at an end, than a stitch sews.
///
/// # Errors
/// Fewer than two sections or more than [`crate::loft_blend::MAX_BLEND_SECTIONS`], a section that does
/// not read or close, sections that meet, an end above `g0` with no direction to leave in, and two
/// ends above `g0` that lie side by side and open the same way.
pub fn closed_loft(sections: &[ClosedLoftSection<'_, Body>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<ClosedLoft> {
    if !(2..=crate::loft_blend::MAX_BLEND_SECTIONS).contains(&sections.len()) {
        return Err(KernelError::Invalid(format!("a loft needs 2 to {} sections", crate::loft_blend::MAX_BLEND_SECTIONS)));
    }
    if !crown.iter().all(|c| c.is_finite() && (-0.9..=3.0).contains(c)) {
        return Err(KernelError::Invalid("a loft's crown must be between -0.9 and 3".into()));
    }
    let ends = [end_order(orders[0])?, end_order(orders[1])?];
    let read = sections.iter().map(Read::of).collect::<Result<Vec<_>>>()?;
    let middles = read.iter().map(|r| r.line.middle()).collect::<Result<Vec<_>>>()?;
    // The way on from section `i`: to the next one, from the last back to the one before.
    let step = |i: usize| {
        let to = if i + 1 < middles.len() { i + 1 } else { i.saturating_sub(1) };
        middles.get(i).zip(middles.get(to)).map_or(Vec3::ZERO, |(a, b)| *b - *a)
    };
    let mut blended = None;
    if ends == [EndOrder::G0; 2]
        && (read.iter().any(|r| r.corners) || read.iter().all(Read::is_circle))
        && let Some(flat) = read.iter().enumerate().map(|(i, r)| r.flat(step(i))).collect::<Option<Vec<_>>>()
        && !in_one_plane(&flat)
    {
        let joins: Vec<Vec<bool>> = read.iter().map(|r| r.joins.clone()).collect();
        match crate::surfaces::loft_closed_sheet(&flat, &joins) {
            Ok(body) => return Ok(ClosedLoft { body, corners: false, blended: None }),
            Err(e @ KernelError::Stopped(_)) => return Err(e),
            Err(e) => blended = Some(format!("the loft through the sections' own curves failed ({e})")),
        }
    }
    let (body, corners) = blend(&read, &step, (orders, ends), crown, samples)?;
    Ok(ClosedLoft { body, corners, blended })
}

fn end_order(g: Continuity) -> Result<EndOrder> {
    g.built_by(Construction::Bridge)?;
    Ok(match g {
        Continuity::G0 => EndOrder::G0,
        Continuity::G1 => EndOrder::G1,
        Continuity::G2 => EndOrder::G2,
        Continuity::G3 => EndOrder::G3,
        Continuity::G4 => return Err(KernelError::Invalid("a blend holds at most G3 at its ends".into())),
    })
}

/// The sheet through stations of the sections, and whether one of them has a corner.
fn blend(
    read: &[Read<'_>],
    step: &dyn Fn(usize) -> Vec3,
    (orders, ends): ([Continuity; 2], [EndOrder; 2]),
    crown: [f64; 2],
    samples: usize,
) -> Result<(Body, bool)> {
    let last = read.len().saturating_sub(1);
    let end_of = |i: usize| {
        if i == 0 {
            orders[0]
        } else if i == last {
            orders[1]
        } else {
            Continuity::G0
        }
    };
    // The faces the ends above g0 leave, and which way each edge runs round its face.
    let mut faces: Vec<Option<(Vec<usize>, Vec<Option<bool>>)>> = Vec::with_capacity(read.len());
    for (i, r) in read.iter().enumerate() {
        faces.push(match &r.held {
            Some((body, chain)) if end_of(i) != Continuity::G0 => {
                let faces = support_faces(body, chain, step(i).normalized(), false, body.size())?.ok_or_else(|| {
                    KernelError::Invalid(
                        "the way to the next section lies in no face beside the picked edges: set that end to Position (G0), or move the section"
                            .into(),
                    )
                })?;
                let runs = chain.iter().zip(&faces).map(|(&(e, _), &face)| boundary_runs_along(body, face, e)).collect();
                Some((faces, runs))
            }
            _ => None,
        });
    }
    // The body's edges say where the seam is, and every other section starts beside it.
    let hold = read.iter().position(|r| r.held.is_some()).unwrap_or(0);
    let near = read.iter().filter_map(|r| r.held.as_ref()).map(|(b, _)| b.tolerance()).fold(f64::INFINITY, f64::min) / 2.0;
    let through = |samples: usize| -> Result<(Body, f64)> {
        let held = read.get(hold).ok_or_else(|| KernelError::Failed("loft: a section".into()))?.line.stations(samples, 0.0, false)?;
        let mut stations = vec![held.clone(); read.len()];
        for way in [&mut (hold + 1..read.len()) as &mut dyn Iterator<Item = usize>, &mut (0..hold).rev()] {
            let mut beside = held.clone();
            for i in way {
                let Some((r, slot)) = read.get(i).zip(stations.get_mut(i)) else { continue };
                beside = pair_with(&beside, &r.line, None)?;
                slot.clone_from(&beside);
            }
        }
        let mut frames = Vec::with_capacity(read.len());
        for (i, ((r, at), faces)) in read.iter().zip(&stations).zip(&faces).enumerate() {
            let mut row: Vec<SectionFrame> = if end_of(i) == Continuity::G0 {
                at.iter().map(|s| SectionFrame::at(xp(s.p))).collect()
            } else if let (Some((body, _)), Some((faces, runs))) = (&r.held, faces) {
                // Along a seam the face lies on both sides, and only the direction says which way.
                let leave = if runs.iter().all(Option::is_some) { Leave::Past(true) } else { Leave::Across(step(i)) };
                frames_on(body, faces, runs, at, &r.line, leave)?
                    .iter()
                    .map(|f| SectionFrame { p: xp(f.p), leave: xv(f.leave), bend: xv(f.bend), bend_change: xv(f.bend_change) })
                    .collect()
            } else {
                // A drawn curve has no face: it is left straight towards the next section.
                let leave = Some(step(i)).filter(|s| s.len() > 1e-6 * r.line.length()).and_then(Vec3::normalized).ok_or_else(|| {
                    KernelError::Invalid(
                        "the loft has no direction to leave a closed curve in: its middle lies on the middle of the next section. Set that end to \
                         Position (G0), or move the curve away from the next section"
                            .into(),
                    )
                })?;
                at.iter().map(|s| SectionFrame { leave: xv(leave), ..SectionFrame::at(xp(s.p)) }).collect()
            };
            // The last station is the first again, to the last bit.
            if let Some(first) = row.first().copied()
                && let Some(end) = row.last_mut()
            {
                *end = first;
            }
            frames.push(row);
        }
        if let ([first, .., end], [Some(_), .., Some(_)]) = (frames.as_slice(), faces.as_slice())
            && folds_back(first, end)
        {
            return Err(KernelError::Invalid(
                "the two end edges lie side by side and open the same way, so the loft would be pinched flat where it bends back. Add a section \
                 across the bend, between the two edges"
                    .into(),
            ));
        }
        let made = scx_make::section_blend_closed(&frames, ends, crown).map_err(|e| match e {
            scx_make::BlendError::Refused(_) => KernelError::Invalid(format!("loft: {e}")),
            e => KernelError::Failed(format!("loft: {e}")),
        })?;
        // How far the sheet is from its ends, over what each may be off by.
        let mut gap = 0.0_f64;
        for (r, u) in read.first().map(|r| (r, 0.0)).into_iter().chain(read.last().map(|r| (r, 1.0))) {
            if r.held.is_some() || !r.corners {
                gap = gap.max(row_gap(&made.surface, u, &r.line)? / (near + 2.0 * r.loose));
            }
        }
        let made =
            crate::scx::with_cx(|cx| scx_make::nurbs_sheet(made.surface, None, cx)).map_err(|e| crate::loft_shape::make_error("a loft's face", e))?;
        Ok((Body::of_brep(made.body), gap))
    };
    // As in `blend_between`: twice the stations bring a smooth section 16 times nearer.
    let (mut body, mut gap) = through(samples)?;
    let mut stations = samples;
    while gap > 1.0 && stations < MOST_STATIONS {
        stations = (2 * stations - 1).min(MOST_STATIONS);
        let finer = through(stations)?;
        if finer.1 > gap / 2.0 {
            break;
        }
        (body, gap) = finer;
    }
    Ok((body, read.iter().any(|r| r.corners)))
}

/// The largest sampled distance of the row `u` of a blend from the section it is through.
fn row_gap(surface: &scx_nurbs_surface::NurbsSurface<3>, u: f64, line: &ChainLine) -> Result<f64> {
    let surface = scx_surface::Surface::Nurbs(std::sync::Arc::new(surface.clone()));
    let mut worst = 0.0_f64;
    for i in 0..=256 {
        let q = v3(surface.point(Point2::new(u, f64::from(i) / 256.0)));
        let off = line.nearest_with_distance(q).1.ok_or_else(|| KernelError::Failed("loft: no point of a section beside the sheet".into()))?;
        worst = worst.max(off);
    }
    Ok(worst)
}

/// Whether the sheet between two paired ends turns inside out on its way, a U between two rims side by
/// side that open the same way (main's `folds_back`, #37918).
///
/// Seen along the way it runs, a tube keeps its way round. It leaves the first end along that end's
/// leaving direction and reaches the last against the last's, so the area vectors taken along those have
/// opposite signs. Equal signs are right only where the sheet rolls over all round: where one end goes
/// round the other's middle, seen along its own leaving direction. An end left no one way (a flat rim,
/// outwards in its plane) says nothing.
fn folds_back(first: &[SectionFrame], last: &[SectionFrame]) -> bool {
    struct End {
        points: Vec<Vec3>,
        way: Vec3,
        middle: Vec3,
        /// Its area seen along `way`, over the square of its size.
        round: f64,
    }
    let read = |frames: &[SectionFrame]| -> Option<End> {
        let frames = frames.get(..frames.len().saturating_sub(1)).filter(|f| !f.is_empty())?;
        let count = frames.len() as f64;
        let points: Vec<Vec3> = frames.iter().map(|f| crate::loft_shape::sp(f.p)).collect();
        let mean = frames.iter().filter_map(|f| crate::loft_shape::sv(f.leave).normalized()).fold(Vec3::ZERO, |a, w| a + w) * (1.0 / count);
        // The mean of directions all 45 degrees off one axis: less is no one way.
        let way = mean.normalized().filter(|_| mean.len() > std::f64::consts::FRAC_1_SQRT_2)?;
        let middle = points.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / count);
        let size = points.iter().map(|p| p.dist(middle)).fold(0.0, f64::max);
        let round = crate::plane_fit::loop_area(&points.iter().map(|p| *p - middle).collect::<Vec<_>>()).dot(way) / (size * size).max(1e-300);
        (round.abs() > 1e-9).then_some(End { points, way, middle, round })
    };
    // Whether `a` goes round `p`, both seen along `a`'s way: the sum of the turns seen from `p`.
    let goes_round = |a: &End, p: Vec3| {
        let flat = |q: Vec3| (q - p) - a.way * (q - p).dot(a.way);
        let next = a.points.iter().cycle().skip(1);
        let sum: f64 = a.points.iter().zip(next).map(|(q, r)| (flat(*q), flat(*r))).map(|(q, r)| q.cross(r).dot(a.way).det_atan2(q.dot(r))).sum();
        sum.abs() > std::f64::consts::PI
    };
    let (Some(a), Some(b)) = (read(first), read(last)) else { return false };
    (a.round > 0.0) == (b.round > 0.0) && !goes_round(&a, b.middle) && !goes_round(&b, a.middle)
}

//! Whether the faces beside the ends of an open face's tangent edge cut a wall's crossing off
//! on that face, so that the face holds it though an edge of the face runs near
//! (solidcraft#34220).
//!
//! Not upstream. A wall that runs smoothly into an open face ends on it along a curve C, where
//! the wall's offset crosses the open face's surface ([`super::opening`]). The open face has to
//! reach C. Its other edges are a hindrance where they come nearer the tangent edge than C is
//! ([`super::opening`]'s `holds`): a capsule's dome with a flat cut down its side has the flat's
//! arc running up from the ends of the tangent edge, and where the dome's seam splits that arc
//! its middle vertex lies below C. The rim was then cut off flat where the dome begins, without
//! a word.
//!
//! Such an edge is no hindrance where the face beyond it, N, is a wall itself. The cavity keeps
//! one wall away from N: it ends on N's inset N', and the part of C inside N' lies on the open
//! face's side of N, a wall away from every edge the open face has with N. What is left to
//! decide is that the cavity's edge is C cut off by N', as the tangent edge is cut off by N:
//!
//! - some of C lies inside the insets of both sides, or the rim has no edge to mate (a dome cut
//!   off by a leaning plane below C);
//! - going along C from there past each end of the tangent edge, the first inset met is that
//!   end's own, and it is passed (a plane that only nicks the dome's foot leaves all of C, the
//!   offset's edge then closes round where the input's ends);
//! - the open face's seam leaves C alone: the offset keeps the seam, and C is cut in two where
//!   the seam runs across it. Where the seam starts at a vertex of the tangent edge, the edge is in
//!   pieces there too, and C's pieces are theirs. Any other seam is proved not to meet C inside the
//!   insets. The pole a seam runs to lies inside both insets and inside the wall's offset: an
//!   inset that has passed it leaves the offset's seam no end;
//! - every other wall beside the open face (a bore down the dome) is farther inside both insets
//!   than the wall is thick, so its own inset meets neither.
//!
//! The tangent edge may come in pieces, split by a seam of either face: the pieces are followed
//! from vertex to vertex, and C runs on from one to the next. An inset may cut C off before the
//! last piece, which then has no part of it. Past the ends C is followed on the edge's own curve
//! where that goes on, and round the rest of its circle.
//!
//! The certificate: C's point over a parameter interval of the edge is enclosed as
//! [`super::opening`] encloses the crossing, and its height over each inset, the signed distance
//! from a plane, cone, cylinder or sphere, in rounded interval arithmetic. The first point is
//! proved at one parameter. From there every interval is proved inside both insets up to the
//! place where C leaves the end's own: there intervals narrower than [`NARROWEST`] of the curve
//! may stay undecided for that inset alone, and C is not inside it again before it is proved more
//! than the body's tolerance outside. Anything else, and an inset of another class, leaves the
//! decision to `holds`.
//!
//! Bounds: no recursion; at most [`MAX_LINKS`] pieces and [`MAX_LOOKS`] intervals a side.

use std::collections::{BTreeSet, VecDeque};

use super::opening::Section;
use super::{
    along_line, edge_nurbs, exact_class, mean_value, plan_of, point_and_tangent, roots, round_up,
    sqrt, Di, Dv, Exact, Implicit, Ivl, Plan,
};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::nurbs::curve_enclosure::NurbsCurve;
use crate::query::face::p1::surface_comparison_extent;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p4::edges as face_edges;
use crate::topology::{edge, loopuse, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "offset::offset_executive::reach::opening_sides";

/// The most pieces a tangent edge may come in.
const MAX_LINKS: usize = 64;

/// The most parameter intervals looked at along one curve, or on the way past one end.
const MAX_LOOKS: usize = 4096;

/// The narrowest interval looked at, as a part of the curve's whole domain.
const NARROWEST: f64 = 1.0 / 1_048_576.0;

/// How many places along each piece are tried for one inside both insets.
const TRIES: u32 = 16;

/// The inset of wall `face` (`None` for a face the shell keeps open, or without one inset).
pub(in crate::offset) type InsetOf<'a> = &'a dyn Fn(&Brep, FaceId) -> Result<Option<Surface>>;

/// An edge of the open face that is no seam of it.
struct Bound {
    open_use: EdgeuseId,
    edge: EdgeId,
    ends: [VertexId; 2],
    beyond: Option<FaceId>,
}

/// A piece of the tangent edge: its crossing, and whether its parameters grow from the lower
/// end of the whole edge to the upper.
struct Link {
    edge: EdgeId,
    section: Section,
    forward: bool,
}

/// The wall beyond an end of the tangent edge: its inset, and the sign its height has outside
/// the cavity.
struct Side {
    face: FaceId,
    inset: Exact,
    out: f64,
    /// How thick the wall is at most: the end's height outside the inset.
    thick: f64,
}

/// Where C lies over an interval, seen from one end's side.
enum Place {
    /// Inside both insets.
    In,
    /// Outside the end's own inset; `clear`, by more than the tolerance.
    Out { clear: bool },
    /// Not decided; `own`, for the end's own inset only.
    Unsure { own: bool },
}

/// Whether the insets of the walls beyond the ends of the tangent edge `open_use` (between the
/// open face and the wall whose offset is `moved`) cut the crossing off at both ends, and every
/// wall of `near`, the faces beyond the edges that run near, is one of them (module docs).
/// `false` where it is not proved.
///
/// # Errors
///
/// Those of the topology, of the insets and of the curves' enclosures; a cancel.
pub(super) fn cut_off_at_both_ends(
    k: &Kernel,
    b: &mut Brep,
    open_use: EdgeuseId,
    moved: &Surface,
    near: &BTreeSet<FaceId>,
    inset: InsetOf<'_>,
) -> Result<bool> {
    let tolerance = b.tolerance();
    let Some((uses, ends, faces)) = rim(k, b, open_use)? else {
        return Ok(false);
    };
    // the walls beyond the pieces, each piece its own: not in the way of one another
    let mut walls = Vec::new();
    for &(open_use, _) in &uses {
        walls.extend(beyond(b, open_use)?);
    }
    if !near.iter().all(|f| faces.contains(f) || walls.contains(f)) {
        return Ok(false);
    }
    let mut sides = Vec::new();
    for (&at, &face) in ends.iter().zip(&faces) {
        let Some(side) = side(k, b, at, face, inset, tolerance)? else {
            return Ok(false);
        };
        sides.push(side);
    }
    let same = matches!(sides.as_slice(), [a, z] if a.face == z.face);
    if same && !matches!(sides.as_slice(), [a, z] if a.out.total_cmp(&z.out).is_eq()) {
        return Ok(false);
    }
    let mut links = Vec::new();
    for (open_use, forward) in uses {
        // a piece on another face of the wall's surface has that face's inset
        let own = match beyond(b, open_use)? {
            Some(wall) => inset(b, wall)?,
            None => None,
        };
        let Some(section) = Section::of(k, b, open_use, own.as_ref().unwrap_or(moved))? else {
            return Ok(false);
        };
        let Some(edge) = eu::edge(b, open_use)? else {
            return Ok(false);
        };
        links.push(Link {
            edge,
            section,
            forward,
        });
    }
    if !others_clear(k, b, open_use, &walls, &sides, tolerance)?
        || !seams_clear(k, b, open_use, &links, &sides, tolerance)?
    {
        return Ok(false);
    }
    let Some((link, start)) = inside(&links, &sides, tolerance)? else {
        return Ok(false);
    };
    for upper in [false, true] {
        let Some(way) = way(&links, link, start, upper) else {
            return Ok(false);
        };
        if !leaves(k, &links, &way, &sides, upper, tolerance)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The tangent edge of `open_use` followed over its pieces: the uses in order with whether each
/// runs from the lower end to the upper, the two end vertices and the two faces beyond them
/// (lower first). `None` for an edge that closes on itself, or that does not go on as one.
#[allow(clippy::type_complexity)]
fn rim(
    k: &Kernel,
    b: &Brep,
    open_use: EdgeuseId,
) -> Result<Option<(Vec<(EdgeuseId, bool)>, [VertexId; 2], [FaceId; 2])>> {
    let bounds = bounds(b, open_use)?;
    let Some(first) = bounds.iter().find(|x| x.open_use == open_use) else {
        return Ok(None);
    };
    let Some(wall) = first.beyond else {
        return Ok(None);
    };
    let mut pieces = VecDeque::from([(first.open_use, true)]);
    let mut taken = BTreeSet::from([first.edge]);
    let mut ends = first.ends;
    let mut beyond = [None; 2];
    for (upper, (end, beyond)) in ends.iter_mut().zip(&mut beyond).enumerate() {
        let upper = upper == 1;
        while beyond.is_none() {
            let mut on = bounds
                .iter()
                .filter(|x| !taken.contains(&x.edge) && x.ends.contains(end));
            let (Some(next), None) = (on.next(), on.next()) else {
                return Ok(None);
            };
            let Some(face) = next.beyond else {
                return Ok(None);
            };
            if face != wall && !one_surface(k, b, face, wall)? {
                *beyond = Some(face);
                break;
            }
            if pieces.len() >= MAX_LINKS {
                return Ok(None);
            }
            taken.insert(next.edge);
            let [s, z] = next.ends;
            // from the lower end to the upper: into the lower end, out of the upper one
            let from_start = s == *end;
            *end = if from_start { z } else { s };
            if upper {
                pieces.push_back((next.open_use, from_start));
            } else {
                pieces.push_front((next.open_use, !from_start));
            }
        }
    }
    Ok(match beyond {
        [Some(lower), Some(upper)] => Some((pieces.into(), ends, [lower, upper])),
        _ => None,
    })
}

/// The face on the other side of the edge of `open_use`.
fn beyond(b: &Brep, open_use: EdgeuseId) -> Result<Option<FaceId>> {
    match eu::radial(b, open_use)? {
        Some(r) if r != open_use => eu::face(b, r),
        _ => Ok(None),
    }
}

/// Whether faces `f` and `g` lie on one cone, cylinder or plane within the kernel's zone
/// tolerance: a wall its surface's seam splits, or a plane split by an imprint.
pub(super) fn one_surface(k: &Kernel, b: &Brep, f: FaceId, g: FaceId) -> Result<bool> {
    let (Some(one), Some(other)) = (b.face(f)?.surface.as_ref(), b.face(g)?.surface.as_ref())
    else {
        return Ok(false);
    };
    let (_, region) = surface_comparison_extent(k, b, f, b, g)?;
    Ok(one.same_analytic_surface(other, k.tolerances.zone_tol_3d, &region) == Some(true))
}

/// The edges of the open face of `open_use` but its seams, each with its two ends; none where
/// an edge or an end is missing.
fn bounds(b: &Brep, open_use: EdgeuseId) -> Result<Vec<Bound>> {
    let mut found = Vec::new();
    let (Some(faceuse), Some(open)) = (eu::faceuse(b, open_use)?, eu::face(b, open_use)?) else {
        return Ok(found);
    };
    for lu in eu::faceuse_loopuses(b, faceuse, false, None)? {
        for u in loopuse::edgeuses(b, lu, None, None)? {
            let Some(e) = eu::edge(b, u)? else {
                return Ok(Vec::new());
            };
            let beyond = beyond(b, u)?;
            if beyond == Some(open) {
                continue;
            }
            let (Some(s), Some(z)) = edge::start_end_vertices(b, e)? else {
                return Ok(Vec::new());
            };
            found.push(Bound {
                open_use: u,
                edge: e,
                ends: [s, z],
                beyond,
            });
        }
    }
    Ok(found)
}

/// The bound of `f` at a curve's points over an interval: their enclosure, that of the point at
/// its middle, and the interval about the middle.
fn along(f: &dyn Fn(Dv) -> Option<Di>, (over, mid, dt): (Dv, Dv, Ivl)) -> Option<Ivl> {
    Some(mean_value(f(over)?, f(mid)?, dt))
}

/// Whether `holds` is proved on pieces that cover `curve` over `span`, halving those where it is
/// not.
fn everywhere(
    k: &Kernel,
    curve: &NurbsCurve,
    span: Extent1d,
    holds: &dyn Fn((Dv, Dv, Ivl)) -> bool,
) -> Result<bool> {
    let narrowest = (span.max() - span.min()) * NARROWEST;
    let mut work = vec![(span.min(), span.max())];
    let mut looks = 0;
    while let Some((lo, hi)) = work.pop() {
        k.check_cancelled(OP)?;
        looks += 1;
        let over = Ivl::new(lo, hi);
        let middle = Ivl::from(over.mid());
        let (Some((p, _)), Some((m, _))) = (
            point_and_tangent(curve, over)?,
            point_and_tangent(curve, middle)?,
        ) else {
            return Ok(false);
        };
        if holds((p, m, over - middle)) {
            continue;
        }
        let half = 0.5 * (lo + hi);
        if looks >= MAX_LOOKS || hi - lo <= narrowest || !(lo < half && half < hi) {
            return Ok(false);
        }
        work.extend([(half, hi), (lo, half)]);
    }
    Ok(true)
}

/// Whether the open face's edges with walls other than those of `links` and `sides` lie deeper
/// inside the sides' insets than the wall is thick, so that those walls' own insets stay clear of
/// the sides'.
fn others_clear(
    k: &Kernel,
    b: &Brep,
    open_use: EdgeuseId,
    walls: &[FaceId],
    sides: &[Side],
    tolerance: f64,
) -> Result<bool> {
    let Some(open) = eu::face(b, open_use)? else {
        return Ok(false);
    };
    for e in face_edges(b, open, None, false, None)? {
        let known = |f: &FaceId| {
            *f == open || walls.contains(f) || sides.iter().any(|side| side.face == *f)
        };
        if edge::faces(b, e, None)?.iter().all(known) {
            continue;
        }
        let Some(curve) = edge_nurbs(b, e)? else {
            return Ok(false);
        };
        let deep = |over: (Dv, Dv, Ivl)| {
            sides.iter().all(|side| {
                along(
                    &|x| height(&side.inset, x).map(|h| h * Di::constant(side.out)),
                    over,
                )
                .is_some_and(|h| h.hi < -(side.thick + tolerance))
            })
        };
        if !everywhere(k, &curve, edge::interval(b, e)?, &deep)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the seams of the open face of `open_use` leave the crossing alone (module docs): each
/// runs to one pole, proved inside every inset of `sides` and the wall's offset, and either starts
/// at a vertex of the tangent edge or is proved nowhere to meet the wall's offset inside the
/// insets.
fn seams_clear(
    k: &Kernel,
    b: &Brep,
    open_use: EdgeuseId,
    links: &[Link],
    sides: &[Side],
    tolerance: f64,
) -> Result<bool> {
    let (Some(open), Some(link)) = (eu::face(b, open_use)?, links.first()) else {
        return Ok(false);
    };
    let mut on_rim = BTreeSet::new();
    for link in links {
        let (start, end) = edge::start_end_vertices(b, link.edge)?;
        on_rim.extend([start, end].into_iter().flatten());
    }
    let mut seams = Vec::new();
    let mut elsewhere = BTreeSet::new();
    for e in face_edges(b, open, None, false, None)? {
        let (start, end) = edge::start_end_vertices(b, e)?;
        let ends: Vec<VertexId> = [start, end].into_iter().flatten().collect();
        if edge::faces(b, e, None)?.as_slice() != [open] {
            elsewhere.extend(ends);
        } else if !seams.iter().any(|(seam, _)| *seam == e) {
            seams.push((e, ends));
        }
    }
    let height_at = |side: &Side, p: Dv| height(&side.inset, p).map(|h| h * Di::constant(side.out));
    // the tangent edge lies on the wall, so outside its offset
    let Some(&rim) = on_rim.first() else {
        return Ok(false);
    };
    let Some(h) = height(link.section.moved(), Dv::constant(vertex::point(b, rim)?)) else {
        return Ok(false);
    };
    let of_wall = Di::constant(if h.v.lo > tolerance {
        1.0
    } else if h.v.hi < -tolerance {
        -1.0
    } else {
        return Ok(false);
    });
    for (seam, ends) in seams {
        let mut poles = ends.iter().filter(|v| !elsewhere.contains(v));
        let (Some(&pole), None) = (poles.next(), poles.next()) else {
            return Ok(false);
        };
        let p = Dv::constant(vertex::point(b, pole)?);
        let mut heights = sides
            .iter()
            .map(|side| height_at(side, p))
            .collect::<Vec<_>>();
        heights.push(height(link.section.moved(), p).map(|h| h * of_wall));
        if !heights
            .iter()
            .all(|h| h.is_some_and(|h| h.v.hi < -tolerance))
        {
            return Ok(false);
        }
        if ends.iter().any(|v| on_rim.contains(v)) {
            continue;
        }
        let Some(curve) = edge_nurbs(b, seam)? else {
            return Ok(false);
        };
        let clear = |over: (Dv, Dv, Ivl)| {
            let off_wall = along(&|x| height(link.section.moved(), x), over)
                .is_some_and(|h| h.lo > tolerance || h.hi < -tolerance);
            off_wall
                || sides
                    .iter()
                    .any(|side| along(&|x| height_at(side, x), over).is_some_and(|h| h.lo > 0.0))
        };
        if !everywhere(k, &curve, edge::interval(b, seam)?, &clear)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The wall `face` beyond the end `at` of the tangent edge: its inset, a plane, cone, cylinder
/// or sphere, with `at`, a point of the wall itself, proved off it by more than the tolerance:
/// that side of the inset is outside the cavity.
fn side(
    k: &Kernel,
    b: &Brep,
    at: VertexId,
    face: FaceId,
    inset: InsetOf<'_>,
    tolerance: f64,
) -> Result<Option<Side>> {
    let Some(surface) = inset(b, face)? else {
        return Ok(None);
    };
    let Some(inset) = exact_class(k, &surface, tolerance)? else {
        return Ok(None);
    };
    let Some(h) = height(&inset, Dv::constant(vertex::point(b, at)?)) else {
        return Ok(None);
    };
    let out = if h.v.lo > tolerance {
        1.0
    } else if h.v.hi < -tolerance {
        -1.0
    } else {
        return Ok(None);
    };
    let thick = h.v.mag();
    Ok(Some(Side {
        face,
        inset,
        out,
        thick,
    }))
}

/// Whether the vertices `v` and `w` lie on different sides of the wall's offset of `section`, each
/// more than `tolerance` from it. An edge on the open face's surface from the one, on the rim, to
/// the other then meets the crossing, which is where that surface and the offset meet.
///
/// # Errors
///
/// Those of the vertices.
pub(super) fn parted_by_the_offset(
    b: &Brep,
    section: &Section,
    v: VertexId,
    w: VertexId,
    tolerance: f64,
) -> Result<bool> {
    let (Some(one), Some(other)) = (
        height(section.moved(), Dv::constant(vertex::point(b, v)?)),
        height(section.moved(), Dv::constant(vertex::point(b, w)?)),
    ) else {
        return Ok(false);
    };
    let (one, other) = (one.v, other.v);
    Ok((one.lo > tolerance && other.hi < -tolerance)
        || (one.hi < -tolerance && other.lo > tolerance))
}

/// The signed distance of `x` from a plane, cone, cylinder or sphere: along the plane's normal
/// as its label gives it, else away from the axis or centre. `None` for another class.
fn height(surface: &Exact, x: Dv) -> Option<Di> {
    let one = Di::constant(1.0);
    match surface {
        Exact::Plane(plane) => {
            let n = Dv::constant(plane.raw);
            let length = n.dot(n);
            (length.v.lo > 0.0).then(|| x.sub(Dv::constant(plane.point)).dot(n) / length.sqrt())
        }
        Exact::Quadric(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }) => {
            let a = Dv::constant(*axis);
            let v = x.sub(Dv::constant(*origin));
            let z = v.dot(a);
            let off = v.sub(a.scale(z));
            let t = Di::constant(*tan_angle);
            Some((length(off) - (Di::constant(*radius) + t * z)) / (one + t * t).sqrt())
        }
        Exact::Quadric(Implicit::Sphere { centre, radius }) => {
            Some(length(x.sub(Dv::constant(*centre))) - Di::constant(*radius))
        }
        Exact::Quadric(Implicit::Plane { .. } | Implicit::Torus { .. })
        | Exact::Net(_)
        | Exact::Torus(_) => None,
    }
}

/// The length of `v`, its rate not known where `v` is not proved apart from zero.
fn length(v: Dv) -> Di {
    let square = v.dot(v);
    if square.v.lo > 0.0 {
        return square.sqrt();
    }
    Di {
        v: Ivl::new(0.0, round_up(sqrt(square.v.hi.max(0.0)))),
        d: Ivl::whole(),
    }
}

impl Section {
    /// The point of C over the parameters `s` of the edge's curve (`past`, of the rest of its
    /// circle): the wall's offset line through each edge point met with the open surface at the
    /// one root on the open face's side. `None` where that is not proved for every one of them.
    fn crossing_point(&self, past: bool, s: Ivl, tolerance: f64) -> Result<Option<Dv>> {
        let Some(curve) = self.curve(past) else {
            return Ok(None);
        };
        let Some((p, t)) = point_and_tangent(curve, s)? else {
            return Ok(None);
        };
        let (Some(line), Some(into)) = (self.trace(p, t), self.open_side(p, t)) else {
            return Ok(None);
        };
        let Some(q) = along_line(self.target(), &line) else {
            return Ok(None);
        };
        let Plan::Roots {
            positive,
            roots: at,
        } = plan_of(&line, &q, self.target(), tolerance)
        else {
            return Ok(None);
        };
        let taus = roots(&q, positive);
        let mut found = None;
        for i in at {
            let Some(tau) = taus.get(i).copied().flatten() else {
                return Ok(None);
            };
            let x = line.x0.add(line.u.scale(tau));
            let side = x.sub(p).dot(into).v;
            if side.hi <= 0.0 {
                continue;
            }
            if side.lo <= 0.0 || found.is_some() {
                return Ok(None);
            }
            found = Some(x);
        }
        Ok(found)
    }

    /// C's height outside each of `sides` over the parameters `s` (negative inside its inset).
    fn heights(
        &self,
        sides: &[Side],
        past: bool,
        s: Ivl,
        tolerance: f64,
    ) -> Result<Vec<Option<Ivl>>> {
        let over = self.crossing_point(past, s, tolerance)?;
        let middle = Ivl::from(s.mid());
        let mid = self.crossing_point(past, middle, tolerance)?;
        Ok(sides
            .iter()
            .map(|side| {
                let out = Di::constant(side.out);
                let at = |x: Option<Dv>| x.and_then(|x| height(&side.inset, x)).map(|h| h * out);
                Some(mean_value(at(over)?, at(mid)?, s - middle))
            })
            .collect())
    }
}

/// A place along `links` (the piece, its parameter) proved inside every inset of `sides` by more
/// than the tolerance, the deepest of those tried.
fn inside(links: &[Link], sides: &[Side], tolerance: f64) -> Result<Option<(usize, f64)>> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, link) in links.iter().enumerate() {
        let span = link.section.interval();
        for n in 0..TRIES {
            let s = span.evaluate((f64::from(n) + 0.5) / f64::from(TRIES));
            let heights = link
                .section
                .heights(sides, false, Ivl::from(s), tolerance)?;
            let worst = heights
                .iter()
                .map(|h| h.map_or(f64::INFINITY, |h| h.hi))
                .fold(f64::NEG_INFINITY, f64::max);
            if worst < -tolerance && best.is_none_or(|(_, _, depth)| worst < depth) {
                best = Some((i, s, worst));
            }
        }
    }
    Ok(best.map(|(i, s, _)| (i, s)))
}

/// A stretch of one piece's curve (`past`, of the rest of its circle) on the way past an end.
struct Stretch {
    link: usize,
    past: bool,
    from: f64,
    to: f64,
    falling: bool,
    narrowest: f64,
}

/// The way along the curves from parameter `start` of piece `link` past the upper or lower end:
/// over the pieces between, then on along the last piece's own curve and the rest of its circle.
/// `None` for a piece whose curve does not cover its edge.
fn way(links: &[Link], link: usize, start: f64, upper: bool) -> Option<Vec<Stretch>> {
    let mut out = Vec::new();
    let onward: Vec<usize> = if upper {
        (link..links.len()).collect()
    } else {
        (0..=link).rev().collect()
    };
    for (n, &i) in onward.iter().enumerate() {
        let piece = links.get(i)?;
        let falling = piece.forward != upper;
        let mut add = |past: bool, from: f64, to: f64, whole: f64| {
            if from < to {
                out.push(Stretch {
                    link: i,
                    past,
                    from,
                    to,
                    falling,
                    narrowest: whole * NARROWEST,
                });
            }
        };
        let span = piece.section.interval();
        let (lo, hi) = (span.min(), span.max());
        let (first, end) = domain(piece.section.curve(false)?)?;
        if !(first <= lo && lo < hi && hi <= end) {
            return None;
        }
        let whole = end - first;
        match (n == 0, falling) {
            (true, true) => add(false, lo, start, whole),
            (true, false) => add(false, start, hi, whole),
            (false, _) => add(false, lo, hi, whole),
        }
        if n + 1 < onward.len() {
            continue;
        }
        if falling {
            add(false, first, lo, whole);
        } else {
            add(false, hi, end, whole);
        }
        if let Some((first, end)) = piece.section.curve(true).and_then(domain) {
            add(true, first, end, end - first);
        }
    }
    Some(out)
}

/// The first and last parameter of a curve.
fn domain(curve: &NurbsCurve) -> Option<(f64, f64)> {
    let (&first, &last) = (curve.u.get(curve.p)?, curve.u.get(curve.n)?);
    (first < last).then_some((first, last))
}

/// Whether C, followed along `way` from a place inside every inset, leaves the inset of the
/// upper or lower side first, and then lies outside that inset by more than the tolerance
/// (module docs).
fn leaves(
    k: &Kernel,
    links: &[Link],
    way: &[Stretch],
    sides: &[Side],
    upper: bool,
    tolerance: f64,
) -> Result<bool> {
    // one wall beyond both ends is one side
    let own = match sides {
        [a, z] if a.face != z.face => usize::from(upper),
        _ => 0,
    };
    let sides = match sides {
        [a, z] if a.face == z.face => core::slice::from_ref(a),
        all => all,
    };
    let mut looks = 0;
    let mut crossed = false;
    for stretch in way {
        let Some(link) = links.get(stretch.link) else {
            return Ok(false);
        };
        let mut work = vec![(stretch.from, stretch.to)];
        while let Some((lo, hi)) = work.pop() {
            k.check_cancelled(OP)?;
            looks += 1;
            if looks > MAX_LOOKS {
                return Ok(false);
            }
            let over = Ivl::new(lo, hi);
            let heights = link.section.heights(sides, stretch.past, over, tolerance)?;
            match place(&heights, own, tolerance) {
                Place::In if crossed => return Ok(false),
                Place::In => {}
                Place::Out { clear: true } => return Ok(true),
                Place::Out { clear: false } => crossed = true,
                Place::Unsure { own } => {
                    let middle = 0.5 * (lo + hi);
                    if hi - lo > stretch.narrowest && lo < middle && middle < hi {
                        // the nearer half is looked at first
                        let (near, far) = if stretch.falling {
                            ((middle, hi), (lo, middle))
                        } else {
                            ((lo, middle), (middle, hi))
                        };
                        work.extend([far, near]);
                    } else if own {
                        crossed = true;
                    } else {
                        return Ok(false);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Where C lies by its `heights` outside the insets, `own` the index of the end's own.
fn place(heights: &[Option<Ivl>], own: usize, tolerance: f64) -> Place {
    let inside = |h: &Option<Ivl>| h.is_some_and(|h| h.hi < 0.0);
    if heights.iter().all(inside) {
        return Place::In;
    }
    let others = heights
        .iter()
        .enumerate()
        .all(|(i, h)| i == own || inside(h));
    match heights.get(own).copied().flatten() {
        Some(h) if h.lo > 0.0 => Place::Out {
            clear: h.lo > tolerance,
        },
        _ => Place::Unsure { own: others },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;

    fn at(surface: Implicit, p: [f64; 3]) -> Ivl {
        let p = Dv::constant(Vec3::new(p[0], p[1], p[2]));
        height(&Exact::Quadric(surface), p).unwrap().v
    }

    /// The heights over a cylinder r 4 about z, a cone r 4 at z = 0 opening by 3 in 4, and a
    /// sphere r 5 about (0, 0, 10): by hand, on both sides, and on the axis and at the centre,
    /// where the radius is the whole distance.
    #[test]
    fn a_height_is_the_signed_distance_from_the_surface() {
        let cone = |tan_angle: f64| Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 4.0,
            tan_angle,
        };
        let sphere = Implicit::Sphere {
            centre: Vec3::new(0.0, 0.0, 10.0),
            radius: 5.0,
        };
        for (surface, p, want) in [
            (cone(0.0), [3.0, 4.0, 7.0], 1.0),
            (cone(0.0), [0.0, 3.0, -2.0], -1.0),
            (cone(0.0), [0.0, 0.0, 5.0], -4.0),
            // the radius at z = 4 is 7, and 5 / 4 of the distance across is measured along z
            (cone(0.75), [12.0, 0.0, 4.0], 4.0),
            (sphere, [0.0, 0.0, 18.0], 3.0),
            (sphere, [0.0, 0.0, 10.0], -5.0),
        ] {
            let h = at(surface, p);
            assert!(h.lo <= want && want <= h.hi, "{p:?}: {h:?} {want}");
            assert!(h.hi - h.lo < 1e-12, "{p:?}: {h:?}");
        }
    }

    /// Where a point lies by its heights over two insets, the first the end's own.
    #[test]
    fn a_place_is_out_only_past_the_ends_own_inset() {
        let h = |lo: f64, hi: f64| Some(Ivl::new(lo, hi));
        let seen = |heights: [Option<Ivl>; 2]| place(&heights, 0, 1e-5);
        assert!(matches!(seen([h(-2.0, -1.0), h(-3.0, -0.5)]), Place::In));
        assert!(matches!(
            seen([h(1.0, 2.0), h(-3.0, -0.5)]),
            Place::Out { clear: true }
        ));
        assert!(matches!(
            seen([h(1e-7, 1e-6), h(-3.0, -0.5)]),
            Place::Out { clear: false }
        ));
        assert!(matches!(
            seen([h(-1.0, 1.0), h(-3.0, -0.5)]),
            Place::Unsure { own: true }
        ));
        // the other inset passed first, or nothing known of it
        assert!(matches!(
            seen([h(-2.0, -1.0), h(0.5, 1.0)]),
            Place::Unsure { own: false }
        ));
        assert!(matches!(seen([None, None]), Place::Unsure { own: false }));
    }
}

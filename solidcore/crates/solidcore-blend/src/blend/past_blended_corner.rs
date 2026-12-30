//! A constant round or an equal chamfer of an inside corner's edge that ends on the blend of
//! another inside corner, whose two walls its contacts run past that blend onto
//! (tangency-labs/solidcraft#42647).
//!
//! Not upstream (solidcore's). Where the upright walls of a pocket carry on into sloping ones,
//! two inside corners' edges meet in a point: the upright one's and the sloping one's. With one
//! of them blended the other ends on that blend's face, and as soon as its own blend is wider
//! than the first's its contacts leave the first's face before they end: on each wall they run
//! on to the edge that wall shares with the first blend's wall. Such an end is on three faces, a
//! plane, the first blend, and a plane again, and the blend is refused for want of room.
//!
//! The part there is what lies behind both corners. Behind one, `W`, are the points behind either
//! of its two walls; the blend adds its wedge `w` to that. With the first corner's `S` and `s`
//! the part is `W` within `S + s`, and wanted is `W + w` within `S + s`. So what the blend adds
//! is `w` within `S + s`, whichever of the two corners was blended first. [`plan`] lays out both as
//! prisms: `w` along its own edge, carried on past the end, and `S + s` along the first
//! corner's. An end at a flat face, a through hole's or a floor's, bounds `w` by that plane.
//! The application intersects them and joins the piece to the part.
//!
//! Everything is read from the faces and the edges' ends; no earlier feature is looked up.

use crate::blend::carried_face::plane_normal;
use crate::blend::fill_past_flat::{across, meet, normal_on, of_face_first, others_at, Flat};
use crate::blend::fill_past_rim::implicit_of;
use crate::blend::straight_wedge::{flat_wedge, StraightWedge, CORNER};
use crate::blend::wall_carried_down::{Prism, Stroke};
use crate::eval::vec::VecExt;
use crate::math::det;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::implicit::Implicit;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

const OP: &str = "blend::past_blended_corner::plan";

/// What the blend of one edge adds, as prisms to be intersected.
#[derive(Debug, Clone, PartialEq)]
pub struct PastBlendedCorner {
    /// The blend's section, swept along the edge past both its ends.
    pub section: Prism,
    /// At the edge's start and end, the space the part's faces there leave the blend.
    pub ends: [Prism; 2],
    /// The face the blend makes.
    made: Made,
    /// The planes, each a point and its unit normal, the piece must meet the part in: the walls,
    /// and the floors it stands on.
    against: Vec<[Vec3; 2]>,
}

/// The face a blend makes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Made {
    /// A round's: a cylinder about the line through `at` along the unit `along`.
    Round {
        at: Point3,
        along: Vec3,
        radius: f64,
    },
    /// A chamfer's plane.
    Flat { at: Point3, normal: Vec3 },
}

/// One wall of the first blend's corner, met by a wall of the edge to blend.
#[derive(Debug, Clone, Copy)]
struct Side {
    /// Its plane, the normal out of the part.
    flat: Flat,
    /// Where the first blend's face leaves it.
    far: Point3,
}

/// The far end of the first blend's face `middle` along `beside`, its edge with the wall `wall`
/// at whose end `near` the edge to blend ends, and the plane of the first corner's wall beyond,
/// where the contact `leaves` from `at` along `into` lies on the edge of the two walls.
#[allow(clippy::too_many_arguments)]
fn side(
    k: &Kernel,
    b: &mut Brep,
    [wall, middle]: [FaceId; 2],
    beside: EdgeId,
    near: VertexId,
    (at, into, leaves): (Point3, Vec3, f64),
    picked: &[EdgeId],
    tol: f64,
) -> Result<Option<Side>> {
    let far = match (edge::start_vertex(b, beside)?, edge::end_vertex(b, beside)?) {
        (Some(s), Some(t)) if s == near && t != near => t,
        (Some(s), Some(t)) if t == near && s != near => s,
        _ => return Ok(None),
    };
    let Some(others) = others_at(b, far, beside)? else {
        return Ok(None);
    };
    let Some([on, seam]) = of_face_first(b, others, wall)? else {
        return Ok(None);
    };
    let Some(beyond) = across(b, on, wall)? else {
        return Ok(None);
    };
    if across(b, seam, middle)? != Some(beyond) || [on, seam].iter().any(|e| picked.contains(e)) {
        return Ok(None);
    }
    let Some(run) = flat_wedge(k, b, on, tol)?.filter(|w| !w.concave) else {
        return Ok(None);
    };
    let Some(normal) = normal_on(&run, beyond) else {
        return Ok(None);
    };
    let end = [run.start, run.end]
        .map(|p| (p - at).dot(into))
        .into_iter()
        .fold(f64::NEG_INFINITY, f64::max);
    Ok((leaves < end - tol).then_some(Side {
        flat: Flat {
            at: run.start,
            normal,
        },
        far: vertex::point(b, far)?,
    }))
}

/// The end of the edge to blend, seen from inside it.
#[derive(Debug, Clone, Copy)]
struct End {
    at: Point3,
    /// The edge's direction out of it there.
    out: Vec3,
}

/// How far along `end`'s direction from the plane square to it the plane `f` lies over `p`.
fn reach(f: Flat, end: End, p: Point3) -> f64 {
    f.normal.dot(f.at - p) / f.normal.dot(end.out)
}

/// The space an end leaves the blend, before it is given its extent.
#[derive(Debug, Clone, Copy)]
enum Space {
    /// Up to a plane, its normal along the edge's way out.
    Plane { flat: Flat, floor: bool },
    /// Behind a blended corner: its sharp edge's point and direction, the walls' planes, and how
    /// far from the edge along each the blend's face leaves it, with its radius where it is round.
    Corner {
        at: Point3,
        along: Vec3,
        normals: [Vec3; 2],
        into: [Vec3; 2],
        leaves: [f64; 2],
        radius: Option<f64>,
    },
}

/// Behind the corner of the planes of `sides`, blended by the face `middle`, or `None` where
/// `middle` is no equal round's cylinder or chamfer's plane between them.
fn behind_corner(
    k: &Kernel,
    b: &Brep,
    middle: FaceId,
    sides: [Side; 2],
    end: End,
    tol: f64,
    loose: f64,
) -> Result<Option<Space>> {
    let [f0, f1] = sides.map(|s| s.flat);
    let (n0, n1) = (f0.normal, f1.normal);
    let line = n0.cross(n1);
    let sine = line.length();
    if sine.is_nan() || sine <= CORNER {
        return Ok(None);
    }
    let along = line * (1.0 / sine);
    let Some(at) = meet(
        [
            f0,
            f1,
            Flat {
                at: end.at,
                normal: along,
            },
        ],
        end.at,
    ) else {
        return Ok(None);
    };
    // out along each wall, on the air's side of the other
    let into = [n0.cross(along), n1.cross(along)];
    let [Some(i0), Some(i1)] = [(into[0], n1), (into[1], n0)].map(|(i, other)| {
        let lean = i.dot(other);
        (lean.abs() > CORNER).then(|| if lean > 0.0 { i } else { -i })
    }) else {
        return Ok(None);
    };
    let far = [(sides[0].far, i0), (sides[1].far, i1)].map(|(p, i)| (p - at).dot(i));
    if far.iter().any(|&d| d.is_nan() || d <= tol) {
        return Ok(None);
    }
    let corner = |leaves: [f64; 2], radius| Space::Corner {
        at,
        along,
        normals: [n0, n1],
        into: [i0, i1],
        leaves,
        radius,
    };
    if let Some(normal) = plane_normal(k, b, middle, tol)? {
        let [p, q] = [at + i0 * far[0], at + i1 * far[1]];
        let flat = normal.dot(along).abs() <= CORNER
            && (p - sides[0].far).dot(normal).abs() <= loose
            && (q - sides[0].far).dot(normal).abs() <= loose;
        return Ok(flat.then(|| corner(far, None)));
    }
    // an earlier blend's face may be held as a B-spline that is a cylinder
    let Some(Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle: 0.0,
    }) = implicit_of(k, b, middle)?
    else {
        return Ok(None);
    };
    let leaves = radius * (1.0 + i0.dot(i1)) / sine;
    let centre = at + i0 * leaves + n0 * radius;
    let off = origin - centre;
    let round = radius > tol
        && axis.cross(along).length() <= CORNER
        && (off - along * off.dot(along)).length() <= loose
        && far.iter().all(|d| (d - leaves).abs() <= loose);
    Ok(round.then(|| corner([leaves; 2], Some(radius))))
}

/// The space the part's faces leave the blend of `w` at its end `v`, its contacts `leaves` from
/// the edge on both walls. `None` where the end is of neither kind.
#[allow(clippy::too_many_arguments)]
fn space(
    k: &Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    v: VertexId,
    end: End,
    leaves: f64,
    picked: &[EdgeId],
    (tol, loose): (f64, f64),
) -> Result<Option<Space>> {
    let [w0, w1] = w.faces;
    let Some(others) = others_at(b, v, w.edge)? else {
        return Ok(None);
    };
    let Some([x, y]) = of_face_first(b, others, w0)? else {
        return Ok(None);
    };
    let Some(middle) = across(b, x, w0)? else {
        return Ok(None);
    };
    if across(b, y, w1)? != Some(middle)
        || w.faces.contains(&middle)
        || [x, y].iter().any(|e| picked.contains(e))
    {
        return Ok(None);
    }
    let [i0, i1] = w.into;
    // on one plane, both contacts within its edges
    if plane_normal(k, b, middle, tol)?.is_some() {
        let mut on = None;
        for (e, into) in [(x, i0), (y, i1)] {
            on = None;
            let Some(foot) = flat_wedge(k, b, e, tol)? else {
                break;
            };
            let Some(normal) = normal_on(&foot, middle) else {
                break;
            };
            let [from, to] = [foot.start, foot.end].map(|p| (p - end.at).dot(into));
            let rise = normal.dot(end.out);
            // a face the edge runs out at is met round a convex edge, a floor in a concave one
            if leaves <= from.min(to) + tol
                || leaves >= from.max(to) - tol
                || rise.abs() <= CORNER
                || foot.concave == (rise > 0.0)
            {
                break;
            }
            on = Some(Space::Plane {
                flat: Flat {
                    at: end.at,
                    normal: if foot.concave { -normal } else { normal },
                },
                floor: foot.concave,
            });
        }
        if on.is_some() {
            return Ok(on);
        }
    }
    let mut sides = Vec::new();
    for (wall, beside, into) in [(w0, x, i0), (w1, y, i1)] {
        let to = (end.at, into, leaves);
        let Some(s) = side(k, b, [wall, middle], beside, v, to, picked, tol)? else {
            return Ok(None);
        };
        if s.flat.normal.dot(end.out) <= CORNER {
            return Ok(None);
        }
        sides.push(s);
    }
    let [s0, s1] = *sides else {
        return Ok(None);
    };
    behind_corner(k, b, middle, [s0, s1], end, tol, loose)
}

/// How far past its end the section, whose points at the end's plane are `points`, may reach
/// within `space`.
fn highest(space: Space, end: End, points: &[Point3]) -> f64 {
    let over = |flat: Flat| {
        points
            .iter()
            .map(|&p| reach(flat, end, p))
            .fold(0.0_f64, |m, h| m.max(h.abs()))
    };
    match space {
        Space::Plane { flat, .. } => over(flat),
        Space::Corner {
            at,
            normals: [n0, n1],
            into: [i0, i1],
            leaves: [l0, l1],
            along,
            ..
        } => {
            // the first blend's face lies within the walls and the plane through where it leaves them
            let (p, q) = (at + i0 * l0, at + i1 * l1);
            let chord = (q - p).cross(along);
            let chord = if chord.dot(end.out) < 0.0 {
                -chord
            } else {
                chord
            };
            [(at, n0), (at, n1), (p, chord)]
                .map(|(at, normal)| over(Flat { at, normal }))
                .into_iter()
                .fold(0.0, f64::max)
        }
    }
}

/// `space` as a prism that holds everything within `size` of the end, where the plane or the
/// corner bounds it.
fn prism_of(space: Space, end: End, size: f64) -> Option<Prism> {
    let line = |start: Point3, end: Point3| Stroke::Line { start, end };
    match space {
        Space::Plane { flat, .. } => {
            let out = flat.normal;
            let across = out.cross(end.out);
            // any direction in the plane; the edge may run square to it
            let across = if across.length() > 0.1 {
                across
            } else if out.x.abs() < 0.8 {
                out.cross(Vec3::new(1.0, 0.0, 0.0))
            } else {
                out.cross(Vec3::new(0.0, 1.0, 0.0))
            };
            let across = across * (size / across.length());
            let up = out.cross(across);
            let [p, q, r, s] =
                [across + up, up - across, -across - up, across - up].map(|d| flat.at + d);
            Some(Prism {
                profile: vec![line(p, q), line(q, r), line(r, s), line(s, p)],
                direction: -out,
                distance: 2.0 * size,
            })
        }
        Space::Corner {
            at,
            along,
            normals: [n0, n1],
            into: [i0, i1],
            leaves: [l0, l1],
            radius,
        } => {
            // from the corner; a square turn or less from one to the next, round its material
            let wide = 2.0 * (size + (end.at - at).length()).max(l0).max(l1);
            let back = i0 + i1 + n0 + n1;
            let back = back * (1.0 / back.length());
            let at = at - along * wide;
            let (from, to) = (at + i0 * l0, at + i1 * l1);
            let mut profile = Vec::new();
            let mut last = from;
            for d in [i0, -n0, -back, -n1, i1] {
                let next = at + d * wide;
                profile.push(line(last, next));
                last = next;
            }
            profile.push(line(last, to));
            profile.push(match radius {
                None => line(to, from),
                Some(radius) => arc(at + i0 * l0 + n0 * radius, to, from, radius)?,
            });
            Some(Prism {
                profile,
                direction: along,
                distance: 2.0 * wide,
            })
        }
    }
}

/// The arc about `centre` from `from` to `to`, less than half a turn.
fn arc(centre: Point3, from: Point3, to: Point3, radius: f64) -> Option<Stroke> {
    let (from, to) = (from - centre, to - centre);
    let axis = from.cross(to);
    let length = axis.length();
    (length > 0.0).then(|| Stroke::Arc {
        centre,
        axis: axis * (1.0 / length),
        reference: from * (1.0 / radius),
        radius,
        angle: det::atan2(length, from.dot(to)),
    })
}

/// Whether one of `edges` ends on a face whose edges with the walls run on to two more, as
/// [`plan`] looks for: by the faces and edges at its ends alone, a read that changes nothing,
/// asked before the body is copied for a plan.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn may_apply(b: &Brep, edges: &[EdgeId]) -> Result<bool> {
    for &e in edges {
        let &[w0, w1] = &*edge::faces(b, e, None)? else {
            return Ok(false);
        };
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            let Some(others) = others_at(b, v, e)? else {
                return Ok(false);
            };
            let Some([x, y]) = of_face_first(b, others, w0)? else {
                return Ok(false);
            };
            let middle = across(b, x, w0)?;
            if middle.is_none() || across(b, y, w1)? != middle {
                return Ok(false);
            }
        }
    }
    Ok(!edges.is_empty())
}

/// What the blends of `edges` add, in their order: constant rounds of the radii `each`, or equal
/// chamfers of those distances where not `round`. `None` unless every edge is an inside corner's
/// between two planes whose ends are on one plane or on another inside corner's blend and
/// walls, at least one of them on the latter, no two edges sharing an end.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations; a cancel.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    round: bool,
) -> Result<Option<Vec<PastBlendedCorner>>> {
    if edges.len() != each.len() || !may_apply(b, edges)? {
        return Ok(None);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tol = (size * 1e-9).max(1e-9);
    let loose = (size * 1e-6).max(1e-9);
    let (mut found, mut ended, mut corners) = (Vec::new(), Vec::new(), 0_usize);
    for (&e, &distance) in edges.iter().zip(each) {
        k.check_cancelled(OP)?;
        let Some(w) = flat_wedge(k, b, e, tol)?.filter(|w| w.concave) else {
            return Ok(None);
        };
        if w.vertices.iter().any(|v| ended.contains(v)) {
            return Ok(None);
        }
        ended.extend(w.vertices);
        let [i0, i1] = w.into;
        let sine = i0.cross(i1).length();
        let leaves = if round {
            distance * (1.0 + i0.dot(i1)) / sine
        } else {
            distance
        };
        if !(leaves > tol && leaves.is_finite()) {
            return Ok(None);
        }
        let ends = [
            End {
                at: w.start,
                out: -w.along,
            },
            End {
                at: w.end,
                out: w.along,
            },
        ];
        let mut spaces = Vec::new();
        for (v, end) in w.vertices.into_iter().zip(ends) {
            let Some(s) = space(k, b, &w, v, end, leaves, edges, (tol, loose))? else {
                return Ok(None);
            };
            corners += usize::from(matches!(s, Space::Corner { .. }));
            spaces.push(s);
        }
        let [s0, s1] = *spaces else {
            return Ok(None);
        };
        let Some(piece) = laid_out(&w, [s0, s1], ends, leaves, round.then_some(distance)) else {
            return Ok(None);
        };
        found.push(piece);
    }
    Ok((corners > 0).then_some(found))
}

/// The prisms of the blend of `w`, whose contacts lie `leaves` from its edge, between `spaces`: a
/// round of `radius`, or a chamfer where that is none.
fn laid_out(
    w: &StraightWedge,
    spaces: [Space; 2],
    ends: [End; 2],
    leaves: f64,
    radius: Option<f64>,
) -> Option<PastBlendedCorner> {
    let ([i0, i1], [n0, _]) = (w.into, w.normals);
    let [s0, s1] = spaces;
    let [e0, e1] = ends;
    let beyond =
        |s: Space, e: End| highest(s, e, &[e.at, e.at + i0 * leaves, e.at + i1 * leaves]) + leaves;
    let (before, after) = (beyond(s0, e0), beyond(s1, e1));
    let distance = before + (w.end - w.start).length() + after;
    let at = w.start - w.along * before;
    let (from, to) = (at + i0 * leaves, at + i1 * leaves);
    let centre = |radius: f64| at + i0 * leaves + n0 * radius;
    let line = |start: Point3, end: Point3| Stroke::Line { start, end };
    let across = match radius {
        None => line(to, from),
        Some(radius) => arc(centre(radius), to, from, radius)?,
    };
    let made = match radius {
        None => {
            let normal = (to - from).cross(w.along);
            Made::Flat {
                at: from,
                normal: normal * (1.0 / normal.length()),
            }
        }
        Some(radius) => Made::Round {
            at: centre(radius),
            along: w.along,
            radius,
        },
    };
    let mut against: Vec<_> = w.normals.map(|n| [w.start, n]).to_vec();
    for s in spaces {
        if let Space::Plane { flat, floor: true } = s {
            against.push([flat.at, flat.normal]);
        }
    }
    let size = 2.0 * (distance + leaves);
    size.is_finite().then_some(())?;
    Some(PastBlendedCorner {
        section: Prism {
            profile: vec![line(from, at), line(at, to), across],
            direction: w.along,
            distance,
        },
        ends: [prism_of(s0, e0, size)?, prism_of(s1, e1, size)?],
        made,
        against,
    })
}

/// The faces of `piece`, `fill`'s piece as a body, by their place: those the blend makes, and
/// those that must vanish once it is joined on, against the walls and a floor. The rest carry on
/// the faces the blend ends on.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn faces_of(k: &Kernel, piece: &Brep, fill: &PastBlendedCorner) -> Result<[Vec<usize>; 2]> {
    let from = match fill.made {
        Made::Round { at, .. } | Made::Flat { at, .. } => at,
    };
    let mut corners = Vec::new();
    let mut size = 0.0_f64;
    for &e in piece.edge_list() {
        for v in [edge::start_vertex(piece, e)?, edge::end_vertex(piece, e)?]
            .into_iter()
            .flatten()
        {
            let p = vertex::point(piece, v)?;
            size = size.max((p - from).length());
            for f in edge::faces(piece, e, None)? {
                corners.push((f, p));
            }
        }
    }
    let tol = (size * 1e-6).max(1e-9);
    let (mut made, mut hidden) = (Vec::new(), Vec::new());
    for (i, &f) in piece.face_list().iter().enumerate() {
        let all = |near: &dyn Fn(Point3) -> bool| {
            corners.iter().any(|&(g, _)| g == f) && corners.iter().all(|&(g, p)| g != f || near(p))
        };
        let on = |[at, normal]: [Vec3; 2]| all(&|p| (p - at).dot(normal).abs() <= tol);
        let is_made = match fill.made {
            Made::Flat { at, normal } => on([at, normal]),
            Made::Round { at, along, radius } => {
                plane_normal(k, piece, f, tol)?.is_none()
                    && all(&|p| {
                        let off = p - at;
                        ((off - along * off.dot(along)).length() - radius).abs() <= tol
                    })
            }
        };
        if is_made {
            made.push(i);
        } else if fill.against.iter().any(|&plane| on(plane)) {
            hidden.push(i);
        }
    }
    Ok([made, hidden])
}

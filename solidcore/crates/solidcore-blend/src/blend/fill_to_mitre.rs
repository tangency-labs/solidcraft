//! A concave constant round whose end lies on two flats that meet in a mitre: both flats run on
//! under the round until they meet (tangency-labs/solidcraft#41764).
//!
//! Not upstream (solidcore's). Where the feet of two walls standing in an inside corner were
//! chamfered, the edge between the walls ends on the two chamfers' flats, and a round of that
//! edge leaves one wall onto one flat and the other wall onto the other. The kernel caps such an
//! end with one of the two flats alone, extended. That flat rises (seen from the material) away
//! from its own wall, so under the round, on the other wall's side, the space between the two
//! flats stays open. The round's end is the further of the two flats everywhere: they are both
//! extended, and meet in their mitre's line carried on.
//!
//! What the one flat's cap leaves out is the prism of the round's section kept between the two
//! flats, on the side of the mitre's line where the other flat is the further one. [`plan`] finds
//! such ends before the round is made and lays out that piece as two prisms to be intersected;
//! the application makes the round and joins the piece on. As either flat may have been the cap,
//! an end has a piece for each; exact subtraction from the rounded body determines which
//! pieces are missing. Where a round ends on both flats already, neither is missing.
//!
//! Two flats of one slope and size meet in the edge's end itself. Otherwise the edge ends on one
//! flat, and a short edge of the other's wall leads backwards, away from the round, from there to
//! the end of the mitre's line. The open corner between that short edge and the line is no part
//! of the round's section, but the two flats meet across it too, so the piece's section takes it
//! in: without it the mitre's line would break off beside the round. Where that line reaches the
//! other wall only past the round's contact with it, the one flat is the further one under the
//! whole round, and that wall runs on down to it as far as the line.
//!
//! The line the two flats meet in has to run up into the part from there, as chamfers' does. Where
//! it runs square to the edge or away from the part, the ends of a block and of an overhanging one
//! on it, the round ends on one of them alone, extended.
//!
//! Everything is read from the planes and the edges' ends; no earlier feature is looked up.

use crate::blend::fill_past_flat::{across, meet, normal_on, of_face_first, others_at, Flat};
use crate::blend::straight_wedge::{flat_wedge, StraightWedge, CORNER};
use crate::blend::wall_carried_down::{Prism, Stroke};
use crate::curve::curve::CurveKind;
use crate::eval::vec::VecExt;
use crate::math::det;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::surface::SurfaceKind;
use crate::topology::{edge, face, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

use super::carried_face::plane_normal;

const OP: &str = "blend::fill_to_mitre::plan";

/// The part of the round's radius by which one flat must reach past the other for the space
/// between them to be a piece: a thinner one is within what a boolean tells apart.
const LEAST: f64 = 1e-4;

/// What a round's end on one of two flats lacks up to the other.
#[derive(Debug, Clone, PartialEq)]
pub struct FillToMitre {
    /// The round's section, swept along the edge past both flats.
    pub section: Prism,
    /// The space between the two flats on the piece's side of the line they meet in.
    pub between: Prism,
    /// A point inside the piece: open air where the round ended on the other flat.
    pub inside: Point3,
    /// A point of the flat the piece ends on, and its unit normal.
    pub end: [Vec3; 2],
    /// The same of the wall that runs on down to that flat, where the two flats meet past the
    /// round's contact with it.
    pub wall: Option<[Vec3; 2]>,
}

/// One wall of the corner where the edge ends: the wall, the flat its foot runs onto, and the
/// edge between the two.
#[derive(Debug, Clone, Copy)]
struct Foot {
    wall: FaceId,
    flat: FaceId,
    edge: EdgeId,
    /// That edge's end at the corner.
    near: VertexId,
}

/// The corner at `e`'s end `v`, its walls in the order of `e`'s faces, or `None` where the edge
/// does not end on two flats that meet beside its walls.
fn corner(b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<[Foot; 2]>> {
    let walls = match *edge::faces(b, e, None)? {
        [x, y] if x != y => [x, y],
        _ => return Ok(None),
    };
    let [w0, w1] = walls;
    let mut others = Vec::new();
    for o in vertex::edges(b, v, None)? {
        if o != e && !others.contains(&o) {
            others.push(o);
        }
    }
    if let [x, y] = *others {
        // the edge ends on one flat; the other is past the short edge of one of the walls
        let Some([a0, a1]) = of_face_first(b, [x, y], w0)? else {
            return Ok(None);
        };
        let (Some(flat), Some(same)) = (across(b, a0, w0)?, across(b, a1, w1)?) else {
            return Ok(None);
        };
        if flat != same || walls.contains(&flat) {
            return Ok(None);
        }
        let first = Foot {
            wall: w0,
            flat,
            edge: a0,
            near: v,
        };
        let second = Foot {
            wall: w1,
            flat,
            edge: a1,
            near: v,
        };
        let Some(top) = far_end(b, e, v)? else {
            return Ok(None);
        };
        let along = vertex::point(b, top)? - vertex::point(b, v)?;
        if let Some(second) = past_short_edge(b, second, along)? {
            return Ok(Some([first, second]));
        }
        return Ok(past_short_edge(b, first, along)?.map(|first| [first, second]));
    }
    // the edge ends where the two flats meet
    let [x, y, z] = *others else {
        return Ok(None);
    };
    let of = |wall: FaceId| -> Result<Option<Foot>> {
        let mut found = None;
        for o in [x, y, z] {
            if edge::faces(b, o, None)?.contains(&wall) {
                if found.is_some() {
                    return Ok(None);
                }
                found = across(b, o, wall)?.map(|flat| Foot {
                    wall,
                    flat,
                    edge: o,
                    near: v,
                });
            }
        }
        Ok(found)
    };
    let (Some(first), Some(second)) = (of(w0)?, of(w1)?) else {
        return Ok(None);
    };
    let flats = [first.flat, second.flat];
    let mitred = |o: EdgeId| -> Result<bool> {
        let faces = edge::faces(b, o, None)?;
        Ok(faces.len() == 2 && flats.iter().all(|f| faces.contains(f)))
    };
    let mut meets = false;
    for o in [x, y, z] {
        if o != first.edge && o != second.edge {
            meets = mitred(o)?;
        }
    }
    let apart = first.flat != second.flat && flats.iter().all(|f| !walls.contains(f));
    Ok((meets && apart).then_some([first, second]))
}

/// The foot past `at`'s edge, where that edge runs backwards from the corner, whose edge between
/// the walls runs along `along`, to where the wall's foot runs onto another flat, which meets
/// `at`'s flat there.
fn past_short_edge(b: &Brep, at: Foot, along: Vec3) -> Result<Option<Foot>> {
    let Some(far) = far_end(b, at.edge, at.near)? else {
        return Ok(None);
    };
    let Some(others) = others_at(b, far, at.edge)? else {
        return Ok(None);
    };
    let Some([on, mitre]) = of_face_first(b, others, at.wall)? else {
        return Ok(None);
    };
    let Some(flat) = across(b, on, at.wall)? else {
        return Ok(None);
    };
    if flat == at.flat || across(b, mitre, at.flat)? != Some(flat) {
        return Ok(None);
    }
    let Some(end) = far_end(b, on, far)? else {
        return Ok(None);
    };
    let near = vertex::point(b, at.near)?;
    let [turn, end] = [vertex::point(b, far)? - near, vertex::point(b, end)? - near];
    // backwards: across the edge between the walls, the foot turns back behind it and then runs
    // on past it
    let over = 1.0 / along.dot(along);
    let across = turn.dot(end) - turn.dot(along) * end.dot(along) * over;
    Ok((across < 0.0).then_some(Foot {
        wall: at.wall,
        flat,
        edge: on,
        near: far,
    }))
}

/// The end of `e` that is not `v`, where it has two.
fn far_end(b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<VertexId>> {
    Ok(match (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) {
        (Some(s), Some(t)) if s == v && t != v => Some(t),
        (Some(s), Some(t)) if t == v && s != v => Some(s),
        _ => None,
    })
}

/// Whether one of `edges` ends as [`plan`] looks for, by the faces and edges at its ends alone:
/// a read that changes nothing, asked before the body is copied for a plan.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn may_apply(b: &Brep, edges: &[EdgeId]) -> Result<bool> {
    for &e in edges {
        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        for v in ends.into_iter().flatten() {
            if corner(b, e, v)?.is_some() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The pieces the rounds of `edges`, of the radii `each`, may lack at their ends on two flats;
/// empty where there is none.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations; a cancel.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
) -> Result<Vec<FillToMitre>> {
    let mut found = Vec::new();
    if edges.len() != each.len() || !may_apply(b, edges)? {
        return Ok(found);
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(found);
    }
    let tol = (size * 1e-9).max(1e-9);
    for (&e, &radius) in edges.iter().zip(each) {
        k.check_cancelled(OP)?;
        let (Some(start), Some(end)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            continue;
        };
        for v in [start, end] {
            let Some(feet) = corner(b, e, v)? else {
                continue;
            };
            // a blend of another edge of the corner builds the corner its own way
            if feet.iter().any(|f| edges.contains(&f.edge)) {
                continue;
            }
            let Some(w) = flat_wedge(k, b, e, tol)?.filter(|w| w.concave) else {
                continue;
            };
            pieces(k, b, &w, v, feet, radius, tol, &mut found)?;
        }
    }
    Ok(found)
}

/// How far along `out` from the plane square to it through the edge's end the flat `f` lies
/// over `p`, a point of that plane.
fn reach(f: Flat, out: Vec3, p: Point3) -> f64 {
    f.normal.dot(f.at - p) / f.normal.dot(out)
}

/// The pieces at the end `v` of `w`'s edge, whose corner is `feet`, added to `found`.
#[allow(clippy::too_many_arguments)]
fn pieces(
    k: &mut Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    v: VertexId,
    feet: [Foot; 2],
    radius: f64,
    tol: f64,
    found: &mut Vec<FillToMitre>,
) -> Result<()> {
    let [start, _] = w.vertices;
    let (at, out) = if v == start {
        (w.start, -w.along)
    } else {
        (w.end, w.along)
    };
    let [first, second] = feet;
    let [f0, _] = w.faces;
    // in the order of the wedge's faces
    let feet = if first.wall == f0 {
        [first, second]
    } else {
        [second, first]
    };
    // how far from the edge the round leaves each wall, and its section's centre
    let ([i0, i1], [n0, n1]) = (w.into, w.normals);
    let (cos, sin) = (i0.dot(i1), i0.cross(i1).length());
    let leaves = radius * (1.0 + cos) / sin;
    let centre = at + i0 * leaves + n0 * radius;
    if !(leaves > tol && leaves.is_finite())
        || (centre - at - i1 * leaves - n1 * radius).length() > tol
    {
        return Ok(());
    }
    let mut flats = Vec::new();
    let mut ends = Vec::new();
    for (foot, into) in feet.iter().zip(w.into) {
        let Some(on) = flat_wedge(k, b, foot.edge, tol)? else {
            return Ok(());
        };
        let Some(normal) = normal_on(&on, foot.flat) else {
            return Ok(());
        };
        if normal.dot(out) <= CORNER {
            return Ok(());
        }
        // the round leaves the wall within that edge
        let [from, to] = [on.start, on.end].map(|p| (p - at).dot(into));
        if leaves <= from.min(to) + tol || leaves >= from.max(to) - tol {
            return Ok(());
        }
        ends.push(from.max(to) - tol);
        flats.push(Flat {
            at: on.start,
            normal,
        });
    }
    let ([e0, e1], [end0, end1]) = (&*flats, &*ends) else {
        return Ok(());
    };
    let walls = [
        Wall {
            flat: *e0,
            into: i0,
            normal: n0,
            end: *end0,
        },
        Wall {
            flat: *e1,
            into: i1,
            normal: n1,
            end: *end1,
        },
    ];
    let [w0, w1] = walls;
    let section = Section {
        at,
        out,
        centre,
        radius,
        leaves,
    };
    for (own, other) in [(w1, w0), (w0, w1)] {
        if let Some(p) = piece(section, own, other, tol) {
            found.push(p);
        }
    }
    Ok(())
}

/// The round's section at the edge's end `at`, seen along `out`, the edge's direction there.
#[derive(Debug, Clone, Copy)]
struct Section {
    at: Point3,
    out: Vec3,
    centre: Point3,
    radius: f64,
    /// How far from the edge the round leaves each wall.
    leaves: f64,
}

/// A wall of the corner and the flat its foot runs onto.
#[derive(Debug, Clone, Copy)]
struct Wall {
    flat: Flat,
    /// The direction into the wall, square to the edge.
    into: Vec3,
    /// Its outward normal.
    normal: Vec3,
    /// How far along `into` the foot runs.
    end: f64,
}

/// The piece from the flat of `other`, the round's end, to the flat of `own`, the further one
/// where the round leaves that wall.
fn piece(section: Section, own: Wall, other: Wall, tol: f64) -> Option<FillToMitre> {
    let Section {
        at,
        out,
        centre,
        radius,
        leaves,
    } = section;
    let (over, under) = (own.flat, other.flat);
    let [own_at, other_at] = [own, other].map(|w| at + w.into * leaves);
    let least = tol.max(radius * LEAST);
    if reach(over, out, own_at) - reach(under, out, own_at) <= least {
        return None;
    }
    let line = over.normal.cross(under.normal);
    let length = line.length();
    if length.is_nan() || length <= CORNER {
        return None;
    }
    let line = line * (1.0 / length);
    // the flats' line, followed in between the walls, runs up into the part, as chamfers' does:
    // where it runs square to the edge or away (an end under an overhang, solidcraft's #3330), the
    // round ends on the one flat
    let inwards = own.into + other.into;
    let rise = line.dot(out);
    if rise.abs() <= CORNER || (rise > 0.0) == (line.dot(inwards) > 0.0) {
        return None;
    }
    // across the line the two flats meet in, square to `out`, to where `over` is the further one
    let grow =
        under.normal * (1.0 / under.normal.dot(out)) - over.normal * (1.0 / over.normal.dot(out));
    let steep = grow.length();
    if steep.is_nan() || steep <= CORNER {
        return None;
    }
    let side = grow * (1.0 / steep);
    let square = Flat { at, normal: line };
    let on_line = meet([over, under, square], at)?;
    let past = |p: Point3| (p - on_line).dot(side);
    // The section: the lines the round leaves the walls in, the arc, and the edge's end. Where the
    // flats meet behind that end, the open corner there too: from the wall `own`, carried on
    // backwards, to the other wall's foot, the line the flats meet in cuts it off.
    let slope = own.into.dot(side);
    let mut corner = vec![other_at, at, own_at];
    let mut wall = None;
    if past(at) > tol {
        let falls = -other.into.dot(side);
        if slope <= CORNER || falls <= CORNER {
            return None;
        }
        let along = past(at) / falls;
        if along >= other.end {
            return None;
        }
        let behind = at - own.into * (2.0 * past(at) / slope);
        corner = vec![other_at];
        if 2.0 * along > leaves {
            corner.push(at + other.into * (2.0 * along));
        }
        corner.push(behind);
        corner.push(own_at);
        if along > leaves {
            wall = Some([at, other.normal]);
        }
    }
    let (from, to) = (own_at - centre, other_at - centre);
    let axis = from.cross(to);
    let axis = axis * (1.0 / axis.length());
    let angle = det::atan2(from.cross(to).length(), from.dot(to));
    // the levels between the flats over the section
    let levels = [at, own_at, other_at].map(|p| [reach(over, out, p), reach(under, out, p)]);
    let (low, high) = levels
        .iter()
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &x| {
            (l.min(x), h.max(x))
        });
    let low = low - leaves;
    let height = high + leaves - low;
    let lift = out * low;
    let mut profile = vec![Stroke::Arc {
        centre: centre + lift,
        axis,
        reference: from * (1.0 / radius),
        radius,
        angle,
    }];
    for (&p, &q) in corner.iter().zip(corner.iter().skip(1)) {
        profile.push(Stroke::Line {
            start: p + lift,
            end: q + lift,
        });
    }
    let section = Prism {
        profile,
        direction: out,
        distance: height,
    };
    // between the flats: a triangle square to their line, its far side past the section
    let far = 2.0 * past(own_at).max(past(at)).max(past(other_at));
    let to_far = |f: Flat| -> Option<Point3> {
        let along = f.normal.cross(line);
        let rate = along.dot(side);
        (rate.abs() > CORNER).then(|| on_line + along * (far / rate))
    };
    let (p, q) = (to_far(over)?, to_far(under)?);
    let half = corner
        .iter()
        .chain([&at])
        .flat_map(|&s| [over, under].map(|f| s + out * reach(f, out, s)))
        .fold(leaves, |m, s| m.max((s - on_line).dot(line).abs()))
        + leaves;
    let [a, p, q] = [on_line, p, q].map(|c| c - line * half);
    let stroke = |start: Point3, end: Point3| Stroke::Line { start, end };
    let between = Prism {
        profile: vec![stroke(a, p), stroke(p, q), stroke(q, a)],
        direction: line,
        distance: 2.0 * half,
    };
    // a point of the wall in the middle of the piece's side there, then half way to the round or
    // to the flats' line, whichever is nearer
    let first = if slope > CORNER {
        (-past(at) / slope).max(0.0)
    } else {
        0.0
    };
    let mid = 0.5 * (first + leaves);
    let foot = at + own.into * mid;
    let short = leaves - mid;
    let to_round = radius - (radius * radius - short * short).max(0.0).sqrt();
    let fall = -own.normal.dot(side);
    let clear = if fall > CORNER {
        to_round.min(past(foot) / fall)
    } else {
        to_round
    };
    let spot = foot + own.normal * (0.5 * clear);
    let inside = spot + out * (0.5 * (reach(over, out, spot) + reach(under, out, spot)));
    let ok = far > 0.0 && height.is_finite() && half.is_finite() && inside.is_finite();
    ok.then_some(FillToMitre {
        section,
        between,
        inside,
        end: [over.at, over.normal],
        wall,
    })
}

/// The faces of `piece`, `fill`'s piece as a body, by their place: those of its round, and those
/// that must vanish once it is joined on, against the walls and the flat the round ended on. The
/// rest carry on the flat it ends on, and the wall that runs down to it.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn faces_of(k: &Kernel, piece: &Brep, fill: &FillToMitre) -> Result<[Vec<usize>; 2]> {
    let mut corners = Vec::new();
    let mut size = 0.0_f64;
    for &e in piece.edge_list() {
        for v in [edge::start_vertex(piece, e)?, edge::end_vertex(piece, e)?]
            .into_iter()
            .flatten()
        {
            let p = vertex::point(piece, v)?;
            size = size.max((p - fill.inside).length());
            for f in edge::faces(piece, e, None)? {
                corners.push((f, p));
            }
        }
    }
    let tol = (size * 1e-6).max(1e-9);
    let (mut round, mut hidden) = (Vec::new(), Vec::new());
    for (i, &f) in piece.face_list().iter().enumerate() {
        let on = |[at, normal]: [Vec3; 2]| {
            corners
                .iter()
                .all(|&(g, p)| g != f || (p - at).dot(normal).abs() <= tol)
        };
        if plane_normal(k, piece, f, tol)?.is_none() {
            round.push(i);
        } else if !on(fill.end) && !fill.wall.is_some_and(on) {
            hidden.push(i);
        }
    }
    Ok([round, hidden])
}

/// One bounded opening, retaining its own straight rim on its exact planar support.
#[derive(Debug)]
pub struct Opening {
    /// Planes facing into the continued void.
    pub(in crate::blend) walls: Vec<[Vec3; 2]>,
    /// The support's origin and normal.
    pub(in crate::blend) support: [Vec3; 2],
    /// Both vertices of every straight rim edge, in the loop's order.
    pub(in crate::blend) rim: Vec<[Point3; 2]>,
}

/// The convex planar openings whose continued void may remove a planned piece, each as
/// planes `[origin, outward]`. These are the trim's own bounded openings, not separate cliffs.
///
/// # Errors
/// The kernel's errors from reading the opening loops and their walls.
pub fn openings(k: &Kernel, original: &Brep) -> Result<Vec<Opening>> {
    super::fillet_executive::session::planar_openings(k, original)
}

/// Whether all of `missing` lies in one opening's continued void. Every bounding face, edge
/// and vertex must be certified on the void's side of every wall of that same opening. A
/// planar face is bounded by its boundary's hull; a curved face needs a certified surface
/// hull over its entire trim domain. Where the opening cut `missing` off the rest, the two
/// share the wall, so contact counts as inside, to the tolerance `missing`'s own vertices
/// carry. Unknown bounds and nonfinite data refuse the certificate; no point is sampled.
///
/// # Errors
/// The kernel's errors from topology, hulls and surface evaluation.
pub fn in_opening(k: &Kernel, missing: &Brep, openings: &[Opening]) -> Result<bool> {
    if missing.face_list().is_empty() || missing.edge_list().is_empty() {
        return Ok(false);
    }
    let mut hull = Vec::new();
    let mut contact = 0.0_f64;
    for &e in missing.edge_list() {
        k.check_cancelled(OP)?;
        let Some(curve) = edge::curve(missing, e)? else {
            return Ok(false);
        };
        let Some(points) = curve.piece_hull_points(&edge::interval(missing, e)?) else {
            return Ok(false);
        };
        if points.is_empty() {
            return Ok(false);
        }
        hull.extend(points);
        let (Some(a), Some(b)) = edge::start_end_vertices(missing, e)? else {
            return Ok(false);
        };
        for v in [a, b] {
            hull.push((vertex::point(missing, v)?, 0.0));
            contact = contact.max(vertex::tolerance(missing, v)?);
        }
    }
    for &f in missing.face_list() {
        k.check_cancelled(OP)?;
        let Some(surface) = face::p2::surface(missing, f)? else {
            return Ok(false);
        };
        if surface.net_is_fitted() {
            return Ok(false);
        }
        if matches!(surface.kind(), SurfaceKind::Plane(_)) {
            // Extrema of a linear functional over a bounded planar face lie on its boundary.
            if crate::query::api_queries::face_get_boundary_loops(missing, f)?
                .edges
                .is_empty()
            {
                return Ok(false);
            }
        } else {
            let domain = face::p2::uv_domain(missing, f)?;
            let Some((points, error)) = surface.certified_hull(k, &domain)? else {
                return Ok(false);
            };
            let mut any = false;
            for p in points.into_iter().flatten() {
                any = true;
                hull.push((p, error));
            }
            if !any {
                return Ok(false);
            }
        }
    }
    Ok(openings.iter().any(|opening| {
        opening.walls.len() >= 3
            && opening.walls.iter().all(|&[at, normal]| {
                hull.iter().all(|&(p, error)| {
                    let scale = p.length() + at.length();
                    let slack = error * (normal.x.abs() + normal.y.abs() + normal.z.abs())
                        + 64.0 * f64::EPSILON * scale * normal.length();
                    p.is_finite()
                        && at.is_finite()
                        && normal.is_finite()
                        && error.is_finite()
                        && error >= 0.0
                        && slack.is_finite()
                        && (p - at).dot(normal) > slack - contact * normal.length()
                })
            })
    }))
}

/// Whether one opening's entire mouth lies strictly inside the piece's footprint on that
/// opening's supporting wall. Only an actual planar face with one straight boundary can
/// certify this. The intersection of its oriented inward edge half-planes lies inside the
/// face (also for a concave boundary). Containing every mouth vertex in that intersection
/// therefore contains every straight rim edge and the enclosed mouth, not just samples.
/// Contact within arithmetic rounding is unknown, never strict containment.
///
/// # Errors
/// The kernel's errors from reading the footprint's topology and geometry; cancellation.
pub fn covers_opening(k: &Kernel, piece: &Brep, openings: &[Opening]) -> Result<bool> {
    for opening in openings {
        if opening.rim.len() < 3 {
            continue;
        }
        for &f in piece.face_list() {
            k.check_cancelled(OP)?;
            if covers_mouth(piece, f, opening)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A rounding allowance for a plane evaluation; it shrinks the accepted footprint.
fn plane_rounding(p: Point3, at: Point3, normal: Vec3) -> f64 {
    64.0 * f64::EPSILON * (p.length() + at.length()) * normal.length()
}

/// The whole rim in one planar footprint's inward edge half-planes.
fn covers_mouth(piece: &Brep, f: FaceId, opening: &Opening) -> Result<bool> {
    let Some(surface) = face::p2::surface(piece, f)? else {
        return Ok(false);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(false);
    };
    if surface.net_is_fitted() {
        return Ok(false);
    }
    let at = plane.position().origin();
    let normal = plane.evaluate_normal();
    let [support_at, support_normal] = opening.support;
    // Coplanarity to arithmetic rounding only, with no model or trim tolerance.
    let parallel = normal.cross(support_normal).length();
    let off = (at - support_at).dot(support_normal).abs();
    if !parallel.is_finite()
        || parallel > 64.0 * f64::EPSILON * normal.length() * support_normal.length()
        || !off.is_finite()
        || off > plane_rounding(at, support_at, support_normal)
    {
        return Ok(false);
    }
    let loops = crate::query::api_queries::face_get_boundary_loops(piece, f)?;
    if loops.edge_counts.len() != 1 || loops.edges.len() < 3 {
        return Ok(false);
    }
    let mut boundary = Vec::new();
    let mut area = 0.0_f64;
    let mut area_error = 0.0_f64;
    for (&e, orientation) in loops.edges.iter().zip(&loops.orientations) {
        let Some(curve) = edge::curve(piece, e)? else {
            return Ok(false);
        };
        if !matches!(curve.kind(), CurveKind::Line(_)) {
            return Ok(false);
        }
        let (Some(a), Some(b)) = edge::start_end_vertices(piece, e)? else {
            return Ok(false);
        };
        let a = vertex::point(piece, a)?;
        let b = vertex::point(piece, b)?;
        let (a, b) = match orientation {
            OrientType::Same => (a, b),
            OrientType::Opposite => (b, a),
            _ => return Ok(false),
        };
        if !a.is_finite() || !b.is_finite() {
            return Ok(false);
        }
        area += (a - at).cross(b - at).dot(normal);
        area_error += plane_rounding(a, at, normal) * (b.length() + at.length());
        boundary.push([a, b]);
    }
    if !area.is_finite() || !area_error.is_finite() || area.abs() <= area_error {
        return Ok(false);
    }
    for [a, b] in boundary {
        let inward = normal.cross(b - a) * area.signum();
        for &p in opening.rim.iter().flatten() {
            let distance = (p - a).dot(inward);
            let slack = plane_rounding(p, a, inward);
            if !p.is_finite() || !distance.is_finite() || !slack.is_finite() || distance <= slack {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

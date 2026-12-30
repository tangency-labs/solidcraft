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
//! an end has a piece for each; the one the round left out is the one whose middle is open air
//! once the round is made, and where a round ends on both flats already, neither is.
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
//! An opening in a wall or a flat of the corner, where the round runs down onto the flats, can
//! keep it from its end on both: [`openings_at_ends`] lays out where that is, for the application
//! to tell a round that failed there.
//!
//! Everything is read from the planes and the edges' ends; no earlier feature is looked up.

use crate::blend::fill_past_flat::{across, meet, normal_on, of_face_first, others_at, Flat};
use crate::blend::straight_wedge::{flat_wedge, StraightWedge, CORNER};
use crate::blend::wall_carried_down::{Prism, Stroke};
use crate::eval::vec::VecExt;
use crate::math::det;
use crate::query::api_queries::face_get_boundary_loops;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

use super::carried_face::plane_normal;

const OP: &str = "blend::fill_to_mitre::plan";

/// The part of the round's radius by which one flat must reach past the other for the space
/// between them to be a piece: a thinner one is within what a boolean tells apart.
const LEAST: f64 = 1e-4;

/// What a round's end on one of two flats lacks up to the other.
#[derive(Debug, Clone, PartialEq)]
pub struct FillToMitre {
    /// Which of the planned edges the round is of, by its place among them.
    pub edge: usize,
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
    /// The two walls of the corner, each as a point and its outward unit normal.
    pub walls: [[Vec3; 2]; 2],
    /// The rims of the openings in those walls and the two flats, each edge as points along it.
    pub rims: Vec<Vec<Point3>>,
}

/// How many points stand for an edge of a rim, its ends with them.
const RIM_POINTS: u8 = 25;

/// The rims of the openings in the corner's walls and flats, `e` the edge between the walls: the
/// loops that hold no edge of the corner. An opening that breaks out over a face's own outline is
/// not among them.
fn rims(k: &Kernel, b: &Brep, e: EdgeId, feet: [Foot; 2]) -> Result<Vec<Vec<Point3>>> {
    let own = [e].into_iter().chain(feet.map(|foot| foot.edge));
    let own: Vec<EdgeId> = own.collect();
    let mut found = Vec::new();
    for f in feet.into_iter().flat_map(|foot| [foot.wall, foot.flat]) {
        let loops = face_get_boundary_loops(b, f)?;
        let mut edges = loops.edges.into_iter();
        for count in loops.edge_counts {
            let rim: Vec<EdgeId> = edges.by_ref().take(count).collect();
            if rim.iter().any(|x| own.contains(x)) {
                continue;
            }
            for x in rim {
                let Some(curve) = edge::curve(b, x)? else {
                    continue;
                };
                let over = edge::interval(b, x)?;
                let points = (0..RIM_POINTS).map(|i| {
                    let part = f64::from(i) / f64::from(RIM_POINTS - 1);
                    curve.evaluate_point(k, over.evaluate(part))
                });
                found.push(points.collect::<Result<Vec<_>>>()?);
            }
        }
    }
    Ok(found)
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
    for_each_end(k, b, edges, each, |k, b, i, end, tol| {
        let [w0, w1] = end.walls;
        for (own, other) in [(w1, w0), (w0, w1)] {
            if let Some(p) = piece(end.section, own, other, tol) {
                found.push(FillToMitre {
                    edge: i,
                    rims: rims(k, b, end.e, end.feet)?,
                    ..p
                });
            }
        }
        Ok(())
    })?;
    Ok(found)
}

/// Where the round of one of the edges at an end on two flats runs down onto them, and the
/// openings in the corner's walls and flats there ([`openings_at_ends`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OpeningsAtEnd {
    /// Which of the edges the round is of, by its place among them.
    pub edge: usize,
    /// The round's section at the end, swept along the edge over the heights at which the two
    /// flats lie under it.
    pub zone: Prism,
    /// The rims of the openings in the corner's walls and flats, as [`FillToMitre::rims`].
    pub rims: Vec<Vec<Point3>>,
}

/// The ends of the rounds of `edges`, of the radii `each`, on two flats whose corner has openings
/// in its walls or flats: where each round runs down onto the flats, and those openings' rims.
/// Asked of a round that failed, where it may have run into one of them; empty where there is
/// none.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations; a cancel.
pub fn openings_at_ends(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
) -> Result<Vec<OpeningsAtEnd>> {
    let mut found = Vec::new();
    for_each_end(k, b, edges, each, |k, b, i, end, tol| {
        let rims = rims(k, b, end.e, end.feet)?;
        if let (false, Some(zone)) = (rims.is_empty(), zone(end.section, end.walls, tol)) {
            found.push(OpeningsAtEnd {
                edge: i,
                zone,
                rims,
            });
        }
        Ok(())
    })?;
    Ok(found)
}

/// A round's end on two flats.
#[derive(Debug, Clone, Copy)]
struct End {
    /// The edge the round is of.
    e: EdgeId,
    /// The round's section there.
    section: Section,
    /// The corner's walls with the flats their feet run onto, in the order of the wedge's faces.
    walls: [Wall; 2],
    /// Their feet, in the same order.
    feet: [Foot; 2],
}

/// `f` of each end on two flats of the rounds of `edges`, of the radii `each`, in their order:
/// with the place of its edge among them and the part's tolerance.
fn for_each_end(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    each: &[f64],
    mut f: impl FnMut(&mut Kernel, &mut Brep, usize, End, f64) -> Result<()>,
) -> Result<()> {
    if edges.len() != each.len() || !may_apply(b, edges)? {
        return Ok(());
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(());
    }
    let tol = (size * 1e-9).max(1e-9);
    for (i, (&e, &radius)) in edges.iter().zip(each).enumerate() {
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
            if let Some(found) = end_on(k, b, &w, v, feet, radius, tol)? {
                f(k, b, i, found, tol)?;
            }
        }
    }
    Ok(())
}

/// How far along `out` from the plane square to it through the edge's end the flat `f` lies
/// over `p`, a point of that plane.
fn reach(f: Flat, out: Vec3, p: Point3) -> f64 {
    f.normal.dot(f.at - p) / f.normal.dot(out)
}

/// The round's end at `v`, an end of `w`'s edge, whose corner is `feet`. `None` where the round
/// does not leave each wall within its foot's edge, or a flat does not face away along the edge.
fn end_on(
    k: &mut Kernel,
    b: &mut Brep,
    w: &StraightWedge,
    v: VertexId,
    feet: [Foot; 2],
    radius: f64,
    tol: f64,
) -> Result<Option<End>> {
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
        return Ok(None);
    }
    let mut flats = Vec::new();
    let mut ends = Vec::new();
    for (foot, into) in feet.iter().zip(w.into) {
        let Some(on) = flat_wedge(k, b, foot.edge, tol)? else {
            return Ok(None);
        };
        let Some(normal) = normal_on(&on, foot.flat) else {
            return Ok(None);
        };
        if normal.dot(out) <= CORNER {
            return Ok(None);
        }
        // the round leaves the wall within that edge
        let [from, to] = [on.start, on.end].map(|p| (p - at).dot(into));
        if leaves <= from.min(to) + tol || leaves >= from.max(to) - tol {
            return Ok(None);
        }
        ends.push(from.max(to) - tol);
        flats.push(Flat {
            at: on.start,
            normal,
        });
    }
    let ([e0, e1], [end0, end1]) = (&*flats, &*ends) else {
        return Ok(None);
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
    let section = Section {
        at,
        out,
        centre,
        radius,
        leaves,
    };
    Ok(Some(End {
        e: w.edge,
        section,
        walls,
        feet,
    }))
}

/// The round's section at an end, swept along the edge over the heights at which the flats of
/// `walls` lie under it: where it runs down onto them. The section lies within the triangle of
/// the edge's end and the two points where the round leaves the walls, so each flat, a plane,
/// lies under it between its heights over those three points. `None` where all those heights
/// are one.
fn zone(section: Section, walls: [Wall; 2], tol: f64) -> Option<Prism> {
    let Section {
        at,
        out,
        centre,
        radius,
        leaves,
    } = section;
    let [w0, w1] = walls;
    let [at0, at1] = [w0, w1].map(|w| at + w.into * leaves);
    let levels = [at, at0, at1].map(|p| [reach(w0.flat, out, p), reach(w1.flat, out, p)]);
    let (low, high) = levels
        .iter()
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), &x| {
            (l.min(x), h.max(x))
        });
    let height = high - low;
    let (from, to) = (at0 - centre, at1 - centre);
    let turn = from.cross(to);
    let length = turn.length();
    if !(height > tol && height.is_finite() && length > 0.0 && length.is_finite()) {
        return None;
    }
    let lift = out * low;
    let mut profile = vec![Stroke::Arc {
        centre: centre + lift,
        axis: turn * (1.0 / length),
        reference: from * (1.0 / radius),
        radius,
        angle: det::atan2(length, from.dot(to)),
    }];
    for (p, q) in [(at1, at), (at, at0)] {
        profile.push(Stroke::Line {
            start: p + lift,
            end: q + lift,
        });
    }
    Some(Prism {
        profile,
        direction: out,
        distance: height,
    })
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
        edge: 0,
        section,
        between,
        inside,
        end: [over.at, over.normal],
        wall,
        walls: [own, other].map(|w| [at, w.normal]),
        rims: Vec::new(),
    })
}

/// Whether a volume `missing` of a piece's `whole` one is no more than what the boolean and the
/// measuring leave.
#[must_use]
pub fn is_leftover(missing: f64, whole: f64) -> bool {
    missing <= whole * 1e-5
}

/// Points that show, where one of them lies in the material of the body as it was before the round,
/// that the round lacks `missing`, a part of `fill`'s piece, and not only what an opening leaves
/// out of it: each lies just behind a wall of the corner, under a corner or an edge's middle of
/// `missing`, and away from the openings' rims.
///
/// # Errors
/// The kernel's errors from the topology walks and evaluations.
pub fn behind_walls(k: &Kernel, missing: &Brep, fill: &FillToMitre) -> Result<Vec<Point3>> {
    let mut points = Vec::new();
    for &e in missing.edge_list() {
        for v in [
            edge::start_vertex(missing, e)?,
            edge::end_vertex(missing, e)?,
        ]
        .into_iter()
        .flatten()
        {
            points.push(vertex::point(missing, v)?);
        }
        if let Some(curve) = edge::curve(missing, e)? {
            points.push(curve.evaluate_point(k, edge::interval(missing, e)?.evaluate(0.5))?);
        }
    }
    let size = points
        .iter()
        .fold(0.0_f64, |m, &p| m.max((p - fill.inside).length()));
    let (tol, step) = ((size * 1e-6).max(1e-9), size * 1e-3);
    let mut behind = Vec::new();
    for p in points {
        let clear = fill
            .rims
            .iter()
            .flat_map(|rim| rim.iter().zip(rim.iter().skip(1)))
            .all(|(&a, &b)| to_segment(p, a, b) > 10.0 * step);
        for [at, normal] in fill.walls {
            if clear && (p - at).dot(normal).abs() <= tol {
                behind.push(p - normal * step);
            }
        }
    }
    Ok(behind)
}

/// How far `p` is from the segment from `a` to `b`.
fn to_segment(p: Point3, a: Point3, b: Point3) -> f64 {
    let along = b - a;
    let long = along.dot(along);
    let part = if long > 0.0 {
        ((p - a).dot(along) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - a - along * part).length()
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

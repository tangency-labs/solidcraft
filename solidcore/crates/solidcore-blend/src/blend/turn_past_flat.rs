//! Convex rounds that turn from one wall of a notch onto the next at a sharp corner, refused
//! because one of them has rolled off the flat face they share before they meet: each wall's
//! rounds on their own, run on past the corner (tangency-labs/solidcraft#41437).
//!
//! Not upstream (solidcore's). At a corner of a notch's rim two convex edges meet the concave
//! edge between the notch's two walls. The rounds of both meet in a mitre, each run on past its
//! edge's end. Where the face beside the rim bends away just past the corner, one round has
//! rolled onto the bend and the other's run-on has to follow it there, along a face for which
//! the part has no edge to roll about, and no corner is found.
//!
//! The part itself makes that edge when the next wall is moved back: the wall then runs on, and
//! its rim with it, over the bend. So the walls are parted into two classes, every corner
//! between one of each ([`Turned::walls`]), and the application
//!
//! 1. moves the walls of one class back into the material: the prism behind each
//!    ([`Slab`]: its sides at the corners the planes of the walls it meets there) is cut away;
//! 2. rounds the edges of the other class on that body, and their run-on along the prisms;
//! 3. does the same with the classes exchanged, and joins the two bodies.
//!
//! What a round takes behind its own walls is missing from both bodies, since the other body has
//! that prism cut away; a prism is whole again but for that, since the prisms of the two classes
//! are apart; and past the corner, outside every prism, only what both rounds take is missing,
//! which is the mitre.

use crate::blend::band_room::plane_normal;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

/// How far a wall is moved back, and how far a prism reaches past an end of its wall's edges
/// where no other wall meets it, in radii, one to try after the other: past what a round takes
/// behind its wall, first well past it, then less, for a part that ends soon behind the wall.
/// Where it is not past it, a moved wall is left on the part ([`Slab::stops`]).
pub const BACK: [f64; 2] = [2.5, 1.5];

/// How far a prism reaches past the edges along the notch, in radii: a round rolling round a
/// bend leaves its edge further behind than on a flat.
const ALONG: f64 = 8.0;

/// The least sine of the angle two walls meet at: flatter or sharper, the prism's side along
/// the next wall's plane runs off sideways.
const LEAST_SINE: f64 = 0.35;

/// The sine under which two directions of the notch are one.
const PARALLEL: f64 = 1e-9;

/// How near an edge's point lies to the edge again on the body with walls moved back, in sizes
/// of the part.
const FIND: f64 = 1e-6;

/// The prism behind one wall.
#[derive(Debug, Clone, PartialEq)]
pub struct Slab {
    /// Its section square to the notch, in [`Turned::frame`], counter-clockwise.
    pub outline: [[f64; 2]; 4],
    /// Its extent along the notch from the frame's origin.
    pub levels: [f64; 2],
    /// A point inside each of its faces that is no carried on wall: none of them is left on the
    /// finished part.
    pub stops: Vec<Point3>,
}

/// One class of walls.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Walls {
    /// The prisms behind them.
    pub slabs: Vec<Slab>,
    /// The picked edges on them, by position in the caller's selection.
    pub edges: Vec<usize>,
}

/// The two classes of walls and where their prisms lie.
#[derive(Debug, Clone, PartialEq)]
pub struct Turned {
    /// The origin and the unit `x` and `y` square to the notch, `x` × `y` along it.
    pub frame: [Vec3; 3],
    /// The classes.
    pub walls: [Walls; 2],
    /// The tolerance for finding the edges again.
    pub tolerance: f64,
}

/// A corner of the rim: two picked edges and the walls they lie on.
struct Corner {
    at: Point3,
    walls: [FaceId; 2],
}

/// A wall with picked edges.
struct Wall {
    face: FaceId,
    /// Unit direction along its section.
    along: [f64; 2],
    /// Unit direction square to that, into the material.
    behind: [f64; 2],
    /// Its corners: the point and the unit direction the next wall's plane runs on in, behind
    /// this one.
    corners: Vec<([f64; 2], [f64; 2])>,
    edges: Vec<usize>,
    class: usize,
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

/// `a` moved by `t` along `d`.
fn moved(a: [f64; 2], d: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + d[0] * t, a[1] + d[1] * t]
}

/// The corner at `v`, if two picked convex edges of the selection meet the concave edge between
/// two flat walls there, and the unit direction of that edge.
fn corner_at(
    k: &mut Kernel,
    b: &mut Brep,
    v: VertexId,
    picked: &[EdgeId],
) -> Result<Option<(Corner, Vec3)>> {
    let edges = vertex::edges(b, v, None)?;
    let on: Vec<EdgeId> = edges
        .iter()
        .copied()
        .filter(|e| picked.contains(e))
        .collect();
    let &[p, q] = on.as_slice() else {
        return Ok(None);
    };
    let on_p = edge::faces(b, p, None)?;
    let on_q = edge::faces(b, q, None)?;
    // the edge between the walls; another edge may end here too, such as the line where the
    // face beside the rim bends away
    let mut found = None;
    for &e in edges.iter().filter(|e| !picked.contains(e)) {
        if let &[f, g] = edge::faces(b, e, None)?.as_slice() {
            if on_p.contains(&f) && on_q.contains(&g) {
                found = Some((e, [f, g]));
            } else if on_p.contains(&g) && on_q.contains(&f) {
                found = Some((e, [g, f]));
            }
        }
    }
    let Some((between, walls)) = found else {
        return Ok(None);
    };
    let (Some(m), Some(n)) = (plane_normal(k, b, walls[0])?, plane_normal(k, b, walls[1])?) else {
        return Ok(None);
    };
    let line = m.cross(n);
    let sine = line.length();
    if sine < LEAST_SINE || !is_concave_edge(k, b, between)? {
        return Ok(None);
    }
    let at = vertex::point(b, v)?;
    Ok(Some((Corner { at, walls }, line * (1.0 / sine))))
}

/// The two ends of `e`, or `None` for an edge without them.
fn ends(b: &Brep, e: EdgeId) -> Result<Option<[Point3; 2]>> {
    Ok(match (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) {
        (Some(s), Some(t)) if s != t => Some([vertex::point(b, s)?, vertex::point(b, t)?]),
        _ => None,
    })
}

/// Whether the convex outlines `a` and `b` lie apart, touching within `tol` at most: a side of
/// one has the other wholly outside it.
fn apart(a: &[[f64; 2]; 4], b: &[[f64; 2]; 4], tol: f64) -> bool {
    let parted = |a: &[[f64; 2]; 4], b: &[[f64; 2]; 4]| {
        a.iter().zip(a.iter().cycle().skip(1)).any(|(&p, &q)| {
            let side = sub(q, p);
            let length = dot(side, side).sqrt();
            let out = [side[1], -side[0]];
            b.iter().all(|&c| dot(out, sub(c, p)) >= -tol * length)
        })
    };
    parted(a, b) || parted(b, a)
}

/// The walls of the selection `picked`, all rounded with `radius`, and their prisms, `back` radii
/// deep (one of [`BACK`]): `None` unless
/// every picked edge is convex and lies on a flat wall with a corner of the rim, every such
/// corner's walls run in one direction, and the walls part into two classes with their prisms
/// apart.
///
/// # Errors
/// The kernel's errors reading the edges, faces and corners.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    radius: f64,
    back: f64,
) -> Result<Option<Turned>> {
    // asking whether an edge is concave may add to the body
    b.with_rollback_untouched(|b| planned(k, b, picked, radius, back), |_| false)
}

#[allow(clippy::too_many_lines)] // one construction, read in order
fn planned(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    radius: f64,
    back: f64,
) -> Result<Option<Turned>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(None);
    }
    let mut seen: Vec<VertexId> = Vec::new();
    let mut corners: Vec<Corner> = Vec::new();
    let mut direction: Option<Vec3> = None;
    for &e in picked {
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            if seen.contains(&v) {
                continue;
            }
            seen.push(v);
            let Some((corner, along)) = corner_at(k, b, v, picked)? else {
                continue;
            };
            match direction {
                Some(d) if d.cross(along).length() > PARALLEL => return Ok(None),
                Some(_) => {}
                None => direction = Some(along),
            }
            corners.push(corner);
        }
    }
    let (Some(z), Some(first)) = (direction, corners.first()) else {
        return Ok(None);
    };
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tol = size * FIND;
    let origin = first.at;
    let x = crate::blend::fill_past_rim::any_square_to(z)?;
    let y = z.cross(x);
    let flat = |p: Point3| [(p - origin).dot(x), (p - origin).dot(y)];

    let mut walls: Vec<Wall> = Vec::new();
    for c in &corners {
        for face in c.walls {
            if walls.iter().any(|w| w.face == face) {
                continue;
            }
            let Some(n) = plane_normal(k, b, face)? else {
                return Ok(None);
            };
            // square to the notch, so its section is a unit direction already
            let behind = [n.dot(x), n.dot(y)];
            walls.push(Wall {
                face,
                along: [-behind[1], behind[0]],
                behind,
                corners: Vec::new(),
                edges: Vec::new(),
                class: 2,
            });
        }
    }
    // every picked edge, convex, on one of the walls; its reach along the notch and the wall
    let mut reach: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for w in &mut walls {
        let mut across = [f64::INFINITY, f64::NEG_INFINITY];
        let mut level = across;
        for (i, &e) in picked.iter().enumerate() {
            if !edge::faces(b, e, None)?.contains(&w.face) {
                continue;
            }
            let Some(two) = ends(b, e)? else {
                return Ok(None);
            };
            w.edges.push(i);
            for p in two {
                let (s, l) = (dot(flat(p), w.along), (p - origin).dot(z));
                across = [across[0].min(s), across[1].max(s)];
                level = [level[0].min(l), level[1].max(l)];
            }
        }
        reach.push((across, level));
    }
    for (i, &e) in picked.iter().enumerate() {
        if walls.iter().filter(|w| w.edges.contains(&i)).count() != 1 || is_concave_edge(k, b, e)? {
            return Ok(None);
        }
    }
    // the notch lies on the side of each wall that the next one stands on: the material behind it
    for c in &corners {
        let at = flat(c.at);
        // each wall from the corner to the middle of its edges
        let mut from = Vec::new();
        for face in c.walls {
            let found = walls.iter().zip(&reach).find(|(w, _)| w.face == face);
            let Some((w, (across, _))) = found else {
                return Ok(None);
            };
            let s = dot(at, w.along);
            let to = if across[1] - s > s - across[0] {
                1.0
            } else {
                -1.0
            };
            from.push([w.along[0] * to, w.along[1] * to]);
        }
        let &[p, q] = from.as_slice() else {
            return Ok(None);
        };
        for (face, other) in [(c.walls[0], q), (c.walls[1], p)] {
            let Some(w) = walls.iter_mut().find(|w| w.face == face) else {
                return Ok(None);
            };
            if dot(w.behind, other) > 0.0 {
                if !w.corners.is_empty() {
                    return Ok(None); // the notch on both sides of one wall
                }
                w.behind = [-w.behind[0], -w.behind[1]];
            }
            w.corners.push((at, [-other[0], -other[1]]));
        }
    }
    let mut slabs: Vec<Slab> = Vec::new();
    for (w, &(across, level)) in walls.iter().zip(&reach) {
        let Some(slab) = slab_behind(
            w,
            across,
            level,
            [radius, back * radius],
            tol,
            [origin, x, y, z],
        ) else {
            return Ok(None);
        };
        slabs.push(slab);
    }
    if !part_in_classes(&mut walls, &corners, &slabs, tol) {
        return Ok(None);
    }
    let mut classes = [Walls::default(), Walls::default()];
    for (w, slab) in walls.into_iter().zip(slabs) {
        let Some(class) = classes.get_mut(w.class) else {
            return Ok(None);
        };
        class.slabs.push(slab);
        class.edges.extend(w.edges);
    }
    Ok(Some(Turned {
        frame: [origin, x, y],
        walls: classes,
        tolerance: tol,
    }))
}

/// The prism behind the wall `w`, whose picked edges reach `across` along it and `level` along
/// the notch: `None` where a corner lies between the ends of its edges, or the planes of the
/// walls at its two ends meet behind it before it is `deep`.
fn slab_behind(
    w: &Wall,
    across: [f64; 2],
    level: [f64; 2],
    [radius, deep]: [f64; 2],
    tol: f64,
    [origin, x, y, z]: [Vec3; 4],
) -> Option<Slab> {
    let &(on, _) = w.corners.first()?;
    // each end of the wall: where it starts on the wall, and where it is `deep` behind it
    let mut sides: [Option<[[f64; 2]; 2]>; 2] = [None, None];
    for &(at, runs) in &w.corners {
        let s = dot(at, w.along);
        let end = if (s - across[0]).abs() <= tol {
            sides.first_mut()?
        } else if (s - across[1]).abs() <= tol {
            sides.last_mut()?
        } else {
            return None;
        };
        let side = [at, moved(at, runs, deep / dot(runs, w.behind))];
        match end {
            Some(old) => {
                let apart = sub(old[1], side[1]);
                if dot(apart, apart).sqrt() > tol {
                    return None;
                }
            }
            None => *end = Some(side),
        }
    }
    let free = |s: f64| {
        let at = moved(on, w.along, s - dot(on, w.along));
        [at, moved(at, w.behind, deep)]
    };
    let [low, high] = sides;
    let ends_free = [low.is_none(), high.is_none()];
    let low = low.unwrap_or_else(|| free(across[0] - deep));
    let high = high.unwrap_or_else(|| free(across[1] + deep));
    if dot(sub(high[1], low[1]), w.along) < radius {
        return None;
    }
    let turned = w.along[0] * w.behind[1] - w.along[1] * w.behind[0] > 0.0;
    let outline = if turned {
        [low[0], high[0], high[1], low[1]]
    } else {
        [low[0], low[1], high[1], high[0]]
    };
    let levels = [level[0] - ALONG * radius, level[1] + ALONG * radius];
    let solid = |p: [f64; 2], l: f64| origin + x * p[0] + y * p[1] + z * l;
    let mean = |p: [f64; 2], q: [f64; 2]| [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
    let middle = 0.5 * (levels[0] + levels[1]);
    let centre = mean(mean(low[0], high[1]), mean(low[1], high[0]));
    let mut stops = vec![
        solid(mean(low[1], high[1]), middle),
        solid(centre, levels[0]),
        solid(centre, levels[1]),
    ];
    for (side, is_free) in [low, high].into_iter().zip(ends_free) {
        if is_free {
            stops.push(solid(mean(side[0], side[1]), middle));
        }
    }
    Some(Slab {
        outline,
        levels,
        stops,
    })
}

/// Part the walls into two classes, the walls of every corner in different ones and the prisms
/// of the two apart: `false` where they do not part. Walls that corners join are parted
/// together; each such group takes the first of its two ways that keeps the prisms apart.
fn part_in_classes(walls: &mut [Wall], corners: &[Corner], slabs: &[Slab], tol: f64) -> bool {
    let class_of = |walls: &[Wall], f: FaceId| walls.iter().find(|w| w.face == f).map(|w| w.class);
    while let Some(start) = walls.iter().position(|w| w.class > 1) {
        let mut group = vec![start];
        if let Some(w) = walls.get_mut(start) {
            w.class = 0;
        }
        // each round takes in every wall next to one already in
        for _ in 0..walls.len() {
            for c in corners {
                for (f, g) in [(c.walls[0], c.walls[1]), (c.walls[1], c.walls[0])] {
                    let (Some(from), Some(to)) = (class_of(walls, f), class_of(walls, g)) else {
                        return false;
                    };
                    if from > 1 || to == 1 - from {
                        continue;
                    }
                    if to == from {
                        return false;
                    }
                    if let Some(i) = walls.iter().position(|w| w.face == g) {
                        group.push(i);
                        if let Some(w) = walls.get_mut(i) {
                            w.class = 1 - from;
                        }
                    }
                }
            }
        }
        let mut fits = clear(walls, slabs, tol);
        if !fits {
            for &i in &group {
                if let Some(w) = walls.get_mut(i) {
                    w.class = 1 - w.class;
                }
            }
            fits = clear(walls, slabs, tol);
        }
        if !fits {
            return false;
        }
    }
    true
}

/// Whether the prisms of walls of different classes, of those in a class, lie apart.
fn clear(walls: &[Wall], slabs: &[Slab], tol: f64) -> bool {
    walls.iter().zip(slabs).enumerate().all(|(i, (w, a))| {
        walls.iter().zip(slabs).take(i).all(|(v, b)| {
            w.class + v.class != 1
                || a.levels[1] < b.levels[0]
                || b.levels[1] < a.levels[0]
                || apart(&a.outline, &b.outline, tol)
        })
    })
}

/// The faces of `b` that hold one of `points`, within `tol`.
///
/// # Errors
/// The kernel's errors placing the points on the faces.
pub fn faces_at(k: &Kernel, b: &mut Brep, points: &[Point3], tol: f64) -> Result<Vec<FaceId>> {
    let mut out = Vec::new();
    for f in b.face_list().to_vec() {
        for &p in points {
            if crate::query::face::p1::point_on_face(k, b, f, p, tol)?.is_some() {
                out.push(f);
                break;
            }
        }
    }
    Ok(out)
}

//! (not upstream) A round's chain through a vertex where its side wall has no height, planned
//! so that the rounds either side of the vertex are built in turns.
//!
//! Upstream: none (SolidCraft #27832). A window cut through a disc, then a ring joined whose
//! ridge just reaches the disc's front face: along the window's side wall `W` (a plane) the
//! ring's two faces `L` and `T` rise to the ridge, and the ridge ends on the wall at a point
//! `V` of the edge between the wall and the front face `F`. The wall is left in two parts,
//! `W1` and `W2`, in one plane, that only touch at `V` (two faces, or one face whose outline
//! touches itself there): between them it has no height. Five
//! edges meet at `V`: the two pieces of the wall's edge with `F` (`F`/`W1` and `F`/`W2`,
//! running on into each other), the wall's edges with the ring (`W1`/`L` and `W2`/`T`) and
//! the ridge (`L`/`T`).
//!
//! A round along the wall's edge passes `V`, where its rail on the wall has no face to roll
//! on: no corner kind builds a vertex of five edges with two of them blended, and no smaller
//! radius fits, since the room on the wall goes to nothing at `V`. Each half of the chain,
//! rounded alone, ends at `V` as the ordinary End of one edge does: its rail on the wall ends
//! where it meets the ring's face (`L` or `T`), and that face, carried on behind the wall,
//! closes the round. So the two halves are two blends, each ending on the ring's face on its
//! side, and the ring's material behind the wall stays: the body the round leaves when it is
//! cut by the ring's faces carried on. The second blend rounds what the first left, and
//! either may go first; an application tries both orders, since the End that builds on the
//! body as it is can differ with the faces' kinds.
//!
//! | Rust       | What                                                                  |
//! |------------|-----------------------------------------------------------------------|
//! | [`plan`]   | each such vertex of the picked edges, and the turn each picked edge is built in |
//!
//! **What is planned.** A vertex of exactly five edges, each between two faces and none
//! closed, two of them picked. The two picked edges are convex, share one face (`F`) and run
//! on into each other at the vertex (within the caller's angle); their other faces (`W1`,
//! `W2`) are plane faces in one plane, facing one way (or one plane face), with no edge
//! between them at the vertex; the three edges not picked lie off `F`, one on `W1`, one on
//! `W2`, both concave (the ridge stands on the wall; a groove cut into it is not planned),
//! the third on neither. Anything else is not planned and is blended as before.
//!
//! **The turns.** Picked edges that share a vertex other than a planned one are built in one
//! turn (a chain, with its corners); the two picked edges at a planned vertex are built in
//! different turns. The turns are two: a colouring of the chains over the planned vertices,
//! breadth first in the picks' order. Where they cannot be coloured so (the chain closes on
//! itself through other vertices), nothing is planned.
//!
//! Deviations: not a port. No recursion: the colouring is a breadth-first walk over at most
//! the picked edges.

use crate::blend::fillet_overflow::{outward_plane, plane_of};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::edge_inward;
use crate::query::continuity::principal_curvatures;
use crate::query::edge_turn::leaving;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::trim_extend::is_straight;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::pinched_wall::plan";

/// A vertex of the chain where its side wall has no height (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct Pinch {
    /// `V`.
    pub vertex: VertexId,
    /// `V`'s point.
    pub at: Point3,
    /// The two picked edges that meet at `V`, as places in the picked edges.
    pub edges: [usize; 2],
}

/// The plan: the planned vertices, and each picked edge's turn (0 or 1).
#[derive(Debug, Clone, PartialEq)]
pub struct PinchedWall {
    /// The vertices where the wall has no height, in the order they were found.
    pub pinches: Vec<Pinch>,
    /// Per picked edge, the turn it is built in.
    pub turn_of: Vec<usize>,
}

/// The angle between unit vectors, radians.
fn angle(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).length(), a.dot(b))
}

/// The two faces of a manifold open edge; `None` for any other edge.
fn two_faces(b: &Brep, e: EdgeId) -> Result<Option<[FaceId; 2]>> {
    if !edge::is_manifold(b, e)? {
        return Ok(None);
    }
    let (start, end) = edge::start_end_vertices(b, e)?;
    if start == end {
        return Ok(None);
    }
    let faces = edge::faces(b, e, None)?;
    match faces[..] {
        [f, g] if f != g => Ok(Some([f, g])),
        _ => Ok(None),
    }
}

/// Whether `v` is a vertex the module plans (module docs, "What is planned"), for the picked
/// edges `first` and `second` that meet there: the wall's two edges with the ridge's faces
/// there, or `None`. The edges' convexity is asked by the caller.
fn pinched_at(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    first: EdgeId,
    second: EdgeId,
    tangent: f64,
) -> Result<Option<Vec<EdgeId>>> {
    let edges = vertex::edges(b, v, None)?;
    if edges.len() != 5 {
        return Ok(None);
    }
    let mut sides: Vec<(EdgeId, [FaceId; 2])> = Vec::with_capacity(5);
    for &e in &edges {
        let Some(faces) = two_faces(b, e)? else {
            return Ok(None);
        };
        sides.push((e, faces));
    }
    let faces_of = |e: EdgeId| sides.iter().find(|&&(x, _)| x == e).map(|&(_, f)| f);
    let (Some(fa), Some(fb)) = (faces_of(first), faces_of(second)) else {
        return Ok(None);
    };
    // the face the two edges share and nothing else at the vertex bounds (`F`), and each
    // edge's other face, the wall's: one face whose outline touches itself at the vertex, or
    // two that only touch there
    let mut wall = None;
    for shared in fa {
        if !fb.contains(&shared) {
            continue;
        }
        let other = |faces: [FaceId; 2]| {
            if faces[0] == shared {
                faces[1]
            } else {
                faces[0]
            }
        };
        let (w1, w2) = (other(fa), other(fb));
        // the three edges not picked: off the shared face, one on each side of the wall, the
        // third on neither, so the wall's two sides share no edge here
        let (mut on_first, mut on_second, mut on_neither, mut off) = (0, 0, 0, true);
        let mut on_wall = Vec::with_capacity(2);
        for &(e, faces) in &sides {
            if e == first || e == second {
                continue;
            }
            if faces.contains(&shared) {
                off = false;
            }
            match (faces.contains(&w1), faces.contains(&w2)) {
                (true, true) if w1 == w2 => on_first += 1,
                (true, true) => off = false,
                (true, false) => on_first += 1,
                (false, true) => on_second += 1,
                (false, false) => {
                    on_neither += 1;
                    continue;
                }
            }
            on_wall.push(e);
        }
        let split = if w1 == w2 {
            (on_first, on_second) == (2, 0)
        } else {
            (on_first, on_second) == (1, 1)
        };
        if off && split && on_neither == 1 {
            wall = Some((w1, w2, on_wall));
            break;
        }
    }
    let Some((w1, w2, on_wall)) = wall else {
        return Ok(None);
    };
    // the wall: plane faces in one plane, facing one way
    for w in [w1, w2] {
        let planar = match face2::surface(b, w)? {
            Some(surface) => plane_of(k, surface)?.is_some(),
            None => false,
        };
        if !planar {
            return Ok(None);
        }
    }
    let (p1, n1) = outward_plane(k, b, w1)?;
    let (p2, n2) = outward_plane(k, b, w2)?;
    let at = vertex::point(b, v)?;
    let tol = b.tolerance();
    let one_plane =
        angle(n1, n2) < tangent && (at - p1).dot(n1).abs() <= tol && (at - p2).dot(n2).abs() <= tol;
    if !one_plane {
        return Ok(None);
    }
    // the picked edges run on into each other
    let (Some(d1), Some(d2)) = (leaving(k, b, first, v)?, leaving(k, b, second, v)?) else {
        return Ok(None);
    };
    Ok((angle(d1, -d2) < tangent).then_some(on_wall))
}

/// The vertices of the edges `picked` where their side wall has no height, and the turn each
/// picked edge is built in (module docs); `tangent` the angle (radians) within which two
/// edges run on into each other and two planes are one. `None` where no vertex is planned or
/// the turns cannot be told apart. The body is read only (convexity is classified on a copy).
///
/// # Errors
/// Cancellation, and failures reading the B-rep or classifying an edge's convexity.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    tangent: f64,
) -> Result<Option<PinchedWall>> {
    plan_with(k, b, picked, tangent, |k, b, v, first, second| {
        let Some(on_wall) = pinched_at(k, b, v, first, second, tangent)? else {
            return Ok(false);
        };
        // the picked edges convex, and the ridge standing on the wall (its faces' edges with
        // the wall concave); convexity may give the edges their UV trims: on a copy
        b.with_rollback_untouched(
            |copy| {
                for e in [first, second] {
                    if is_concave_edge(k, copy, e)? {
                        return Ok(false);
                    }
                }
                for &e in &on_wall {
                    if !is_concave_edge(k, copy, e)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            },
            |_| false,
        )
    })
}

/// (tangency-labs/solidcore#3314) The vertices of the edges `picked` where two of them run on
/// into each other and their rounds would meet in a step ([`run_on_at`]), and the turn each
/// picked edge is built in: the same two turns as [`plan`]'s, split at those vertices. Each
/// side alone ends there as the End of one edge does, on the face across the vertex.
///
/// The order is decided here, from the geometry, and turn 0 is the one built first: at each
/// planned vertex, the side whose round reaches farther onto the shared face F
/// ([`rail_reach`], the round of radius `each[i]` of picked edge `i`). That round's end on the
/// end face then holds the other side's narrower round, which ends against it. Each set of
/// picked edges joined through their vertices is ordered on its own: [`plan`]'s two turns are
/// labels coloured per such set, so two separate step corners each run their farther side
/// first whichever edges were picked first. `None` where a reach cannot be worked out
/// exactly, or the vertices of one set do not agree on which turn reaches farther: the order
/// is then not known, and nothing is planned.
///
/// # Errors
/// Cancellation, and failures reading the B-rep, classifying an edge's convexity or reading a
/// face's curvature.
pub fn plan_run_on(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    each: &[f64],
    tangent: f64,
) -> Result<Option<PinchedWall>> {
    let Some(mut planned) = plan_run_on_turns(k, b, picked, tangent)? else {
        return Ok(None);
    };
    let set_of = joined_sets(b, picked)?;
    // per set (by its label in `set_of`), the turn of its farther side
    let mut first: Vec<Option<usize>> = vec![None; picked.len()];
    for pinch in &planned.pinches {
        let [i, j] = pinch.edges;
        let (Some(&ei), Some(&ej), Some(&ri), Some(&rj)) =
            (picked.get(i), picked.get(j), each.get(i), each.get(j))
        else {
            return Ok(None);
        };
        let (Some(a), Some(z)) = (
            rail_reach(k, b, pinch.vertex, ei, ej, ri)?,
            rail_reach(k, b, pinch.vertex, ej, ei, rj)?,
        ) else {
            return Ok(None);
        };
        let farther = match a.partial_cmp(&z) {
            Some(std::cmp::Ordering::Greater) => i,
            Some(std::cmp::Ordering::Less) => j,
            _ => return Ok(None),
        };
        let (Some(&turn), Some(slot)) = (
            planned.turn_of.get(farther),
            set_of.get(i).and_then(|&set| first.get_mut(set)),
        ) else {
            return Ok(None);
        };
        match *slot {
            Some(t) if t != turn => return Ok(None),
            _ => *slot = Some(turn),
        }
    }
    for (i, t) in planned.turn_of.iter_mut().enumerate() {
        if set_of.get(i).and_then(|&set| first.get(set)) == Some(&Some(1)) {
            *t = 1 - *t;
        }
    }
    Ok(Some(planned))
}

/// Per picked edge, a label of the set of picked edges joined to it through shared vertices
/// (the lowest index in the set).
///
/// # Errors
/// Failures reading the edges' vertices.
fn joined_sets(b: &Brep, picked: &[EdgeId]) -> Result<Vec<usize>> {
    let mut ends = Vec::new();
    for &e in picked {
        let (start, end) = edge::start_end_vertices(b, e)?;
        ends.push([start, end]);
    }
    let mut set_of: Vec<usize> = (0..picked.len()).collect();
    // relabel to the lower label until no shared vertex joins two labels
    let mut changed = true;
    while changed {
        changed = false;
        for (i, a) in ends.iter().enumerate() {
            for (j, z) in ends.iter().enumerate().skip(i + 1) {
                let shares = a
                    .iter()
                    .flatten()
                    .any(|v| z.iter().flatten().any(|w| w == v));
                let (Some(&li), Some(&lj)) = (set_of.get(i), set_of.get(j)) else {
                    continue;
                };
                if shares && li != lj {
                    let (lo, hi) = if li < lj { (li, lj) } else { (lj, li) };
                    for l in &mut set_of {
                        if *l == hi {
                            *l = lo;
                        }
                    }
                    changed = true;
                }
            }
        }
    }
    Ok(set_of)
}

/// The vertices and turns of [`plan_run_on`], before its order.
fn plan_run_on_turns(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    tangent: f64,
) -> Result<Option<PinchedWall>> {
    plan_with(k, b, picked, tangent, |k, b, v, first, second| {
        if !run_on_at(k, b, v, first, second, tangent)? {
            return Ok(false);
        }
        b.with_rollback_untouched(
            |copy| {
                for e in [first, second] {
                    if is_concave_edge(k, copy, e)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            },
            |_| false,
        )
    })
}

/// How far from edge `e` the rail of its round of radius `r` lies on the face F that `e` shares
/// with `other` (the two picked edges that run on into each other at `v`): the distance along F,
/// square to `e`, from `e` to where a ball of radius `r` in the material touches F while it
/// touches `e`'s other face W. Worked out in the section square to `e` at `v`: F a line, W the
/// circle of its normal curvature across `e` there (Euler's formula over its principal
/// curvatures; a line where it is flat). A plane W at material angle `a` gives `r cot(a / 2)`.
/// The reach is worked out only where that section is the faces' exact one, the same at every
/// point of `e` ([`exact_section`]): `e` straight, F a plane, W a plane or a cylinder whose
/// axis runs along `e`. Elsewhere the circle would be an estimate, and an estimate may not
/// pick the order. `None` there, where the section has no such ball (a W that bends back
/// within the ball), or where a direction or curvature cannot be read.
///
/// # Errors
/// Those of reading the faces' directions and W's curvature.
fn rail_reach(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    e: EdgeId,
    other: EdgeId,
    r: f64,
) -> Result<Option<f64>> {
    let (Some(fe), Some(fo)) = (two_faces(b, e)?, two_faces(b, other)?) else {
        return Ok(None);
    };
    let Some(&shared) = fe.iter().find(|f| fo.contains(f)) else {
        return Ok(None);
    };
    let wall = if fe[0] == shared { fe[1] } else { fe[0] };
    if !exact_section(b, e, shared, wall)? {
        return Ok(None);
    }
    let along_f = edge_inward(k, b, e, shared)?;
    let along_w = edge_inward(k, b, e, wall)?;
    let (Ok(x), Ok(w)) = (along_f.unitize(), along_w.unitize()) else {
        return Ok(None);
    };
    // the section's frame: x along F into it, y the rest of W's direction (into the material)
    let (cos_a, y) = (x.dot(w), w - x * x.dot(w));
    let Ok(y) = y.unitize() else {
        return Ok(None);
    };
    let sin_a = w.dot(y);
    let Some(principal) = principal_curvatures(k, b, wall, vertex::point(b, v)?)? else {
        return Ok(None);
    };
    let (c1, c2) = (w.dot(principal.d1), w.dot(principal.d2));
    let bend = principal.k1 * c1 * c1 + principal.k2 * c2 * c2;
    let half = det::atan2(sin_a, cos_a) / 2.0;
    let flat = r * det::cos(half) / det::sin(half);
    if !(bend.is_finite() && flat.is_finite() && r > 0.0) {
        return Ok(None);
    }
    if bend.abs() * r < 1e-9 {
        return Ok(Some(flat));
    }
    // W's circle: radius `rho` (convex positive), its centre `rho` along W's inner normal
    // (sin a, -cos a); the ball's centre (s, r) lies `|rho - r|` from it
    let rho = 1.0 / bend;
    let (ox, oy) = (rho * sin_a, -rho * cos_a);
    let room = (rho - r) * (rho - r) - (r - oy) * (r - oy);
    if room.is_nan() || room < 0.0 {
        return Ok(None);
    }
    let root = room.sqrt();
    let (lo, hi) = (ox - root, ox + root);
    // the root that runs on into the plane's as W flattens
    let s = if (lo - flat).abs() <= (hi - flat).abs() {
        lo
    } else {
        hi
    };
    Ok((s.is_finite() && s > 0.0).then_some(s))
}

/// Whether the section square to edge `e` across its faces `f` and `w` is a line and a line
/// or circle, the same at every point of `e`: `e` straight (a line, or a spline within the
/// body's tolerance of its chord), `f` a plane, and `w` a plane or a cylinder whose axis runs
/// along `e` (within [`crate::math::EFF_ZERO_DEG`]). Then each face's direction square to `e`
/// and `w`'s curvature across it do not vary along `e`, and [`rail_reach`]'s section is exact.
///
/// # Errors
/// Failures reading the edge's curve and the faces' surfaces.
fn exact_section(b: &Brep, e: EdgeId, f: FaceId, w: FaceId) -> Result<bool> {
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(false);
    };
    if !is_straight(curve, b.tolerance())? {
        return Ok(false);
    }
    if !matches!(
        face2::surface(b, f)?.map(crate::surface::surface::Surface::kind),
        Some(SurfaceKind::Plane(_))
    ) {
        return Ok(false);
    }
    match face2::surface(b, w)?.map(crate::surface::surface::Surface::kind) {
        Some(SurfaceKind::Plane(_)) => Ok(true),
        Some(SurfaceKind::Cone(cone)) if cone.is_cylinder() => {
            let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
                return Ok(false);
            };
            let along = vertex::point(b, t)? - vertex::point(b, s)?;
            let axis = cone.rev().position().z_axis();
            Ok(along.is_parallel_to(axis, crate::math::EFF_ZERO_DEG))
        }
        _ => Ok(false),
    }
}

/// Whether `v` is a vertex of four edges where the picked edges `first` and `second` run on
/// into each other (#3314): they share one face `F`, their other faces differ (a plane and an
/// earlier round tangent to it), and the two edges not picked lie off `F`, one on each of those
/// faces, and share a face across the vertex (the end face `E`). Rounded together the two
/// rounds would meet in a step on `F`; each alone ends at `v` on `E`.
fn run_on_at(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    first: EdgeId,
    second: EdgeId,
    tangent: f64,
) -> Result<bool> {
    let edges = vertex::edges(b, v, None)?;
    if edges.len() != 4 {
        return Ok(false);
    }
    let (Some(fa), Some(fb)) = (two_faces(b, first)?, two_faces(b, second)?) else {
        return Ok(false);
    };
    let Some(&shared) = fa.iter().find(|f| fb.contains(f)) else {
        return Ok(false);
    };
    let other = |faces: [FaceId; 2]| {
        if faces[0] == shared {
            faces[1]
        } else {
            faces[0]
        }
    };
    let (w1, w2) = (other(fa), other(fb));
    if w1 == w2 || fb.contains(&w1) {
        return Ok(false);
    }
    let mut rest = Vec::new();
    for &e in &edges {
        if e == first || e == second {
            continue;
        }
        let Some(faces) = two_faces(b, e)? else {
            return Ok(false);
        };
        if faces.contains(&shared) {
            return Ok(false);
        }
        rest.push(faces);
    }
    let [r1, r2] = rest[..] else {
        return Ok(false);
    };
    let ends = |r: [FaceId; 2], w: FaceId| r.contains(&w);
    let across = (ends(r1, w1) && ends(r2, w2)) || (ends(r1, w2) && ends(r2, w1));
    let end_face = r1.iter().any(|f| r2.contains(f) && *f != w1 && *f != w2);
    if !(across && end_face) {
        return Ok(false);
    }
    let (Some(d1), Some(d2)) = (leaving(k, b, first, v)?, leaving(k, b, second, v)?) else {
        return Ok(false);
    };
    Ok(angle(d1, -d2) < tangent)
}

/// The vertices of the edges `picked` that `at` plans (it is given the vertex and the two
/// picked edges that end there), and the turn each picked edge is built in: the chains
/// coloured over the planned vertices (module docs, "The turns").
fn plan_with(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    tangent: f64,
    mut at: impl FnMut(&Kernel, &mut Brep, VertexId, EdgeId, EdgeId) -> Result<bool>,
) -> Result<Option<PinchedWall>> {
    k.check_cancelled(OP)?;
    if picked.len() < 2 || !(tangent > 0.0 && tangent < std::f64::consts::FRAC_PI_2) {
        return Ok(None);
    }
    // each vertex of the picked edges, with the picked edges that end there
    let mut at_vertex: Vec<(VertexId, Vec<usize>)> = Vec::new();
    for (i, &e) in picked.iter().enumerate() {
        let (start, end) = edge::start_end_vertices(b, e)?;
        for v in [start, end].into_iter().flatten() {
            match at_vertex.iter_mut().find(|(x, _)| *x == v) {
                Some((_, ends)) => {
                    if !ends.contains(&i) {
                        ends.push(i);
                    }
                }
                None => at_vertex.push((v, vec![i])),
            }
        }
    }
    let mut pinches = Vec::new();
    for (v, ends) in &at_vertex {
        k.check_cancelled(OP)?;
        let [i, j] = ends[..] else {
            continue;
        };
        let (Some(&first), Some(&second)) = (picked.get(i), picked.get(j)) else {
            continue;
        };
        if at(k, b, *v, first, second)? {
            pinches.push(Pinch {
                vertex: *v,
                at: vertex::point(b, *v)?,
                edges: [i, j],
            });
        }
    }
    if pinches.is_empty() {
        return Ok(None);
    }
    // the chains: picked edges joined at every vertex that is not planned
    let mut chain_of: Vec<usize> = (0..picked.len()).collect();
    for (v, ends) in &at_vertex {
        if pinches.iter().any(|p| p.vertex == *v) {
            continue;
        }
        let Some(&head) = ends.first() else {
            continue;
        };
        let to = chain_of.get(head).copied().unwrap_or(head);
        for &i in ends {
            let from = chain_of.get(i).copied().unwrap_or(i);
            for c in &mut chain_of {
                if *c == from {
                    *c = to;
                }
            }
        }
    }
    let chain = |i: usize| chain_of.get(i).copied().unwrap_or(i);
    // two turns: the chains coloured over the planned vertices, breadth first
    let mut turn_of_chain: Vec<Option<usize>> = vec![None; picked.len()];
    for start in 0..picked.len() {
        let root = chain(start);
        if turn_of_chain.get(root).copied().flatten().is_some() {
            continue;
        }
        if let Some(slot) = turn_of_chain.get_mut(root) {
            *slot = Some(0);
        }
        let mut queue = vec![root];
        let mut head = 0;
        while let Some(&c) = queue.get(head) {
            head += 1;
            let turn = turn_of_chain.get(c).copied().flatten().unwrap_or(0);
            for p in &pinches {
                let (a, z) = (chain(p.edges[0]), chain(p.edges[1]));
                let next = if a == c {
                    z
                } else if z == c {
                    a
                } else {
                    continue;
                };
                match turn_of_chain.get(next).copied().flatten() {
                    // the chain closes on itself past the vertex: no two turns
                    Some(t) if t == turn => return Ok(None),
                    Some(_) => {}
                    None => {
                        if let Some(slot) = turn_of_chain.get_mut(next) {
                            *slot = Some(1 - turn);
                        }
                        queue.push(next);
                    }
                }
            }
        }
    }
    let turn_of = (0..picked.len())
        .map(|i| turn_of_chain.get(chain(i)).copied().flatten().unwrap_or(0))
        .collect();
    Ok(Some(PinchedWall { pinches, turn_of }))
}

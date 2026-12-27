//! Convex polyhedra from planes, and the local operations on a body's faces: shell (hollow out
//! with open faces), draft (tilt faces about a neutral plane) and offset faces, which are SMLib's
//! ([`crate::offset_backend`]). A polyhedron is its schema 4 record built directly from its
//! planes (vertices are triple-plane intersections, edges lines, faces planes, pcurves exact),
//! taken by SMLib and checked there.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::collections::HashMap;

use solidcore_record::Vec3;
use solidcore_record::brep::{self as rec, Curve2, EdgeUseRef, Loop, OrientedEdge, OrientedFace};

use crate::body::Body;
use crate::{KernelError, Result};

/// A half-space `n · x <= d` (n is the outward unit normal).
#[derive(Clone, Copy, Debug)]
pub struct HalfSpace {
    pub n: Vec3,
    pub d: f64,
}

fn det3(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    a.dot(b.cross(c))
}

/// Vertices, and per half-space with a face its vertex loop (counter-clockwise about the
/// outward normal), of the convex polyhedron bounded by the half-spaces.
fn combinatorics(hs: &[HalfSpace]) -> Result<(Vec<Vec3>, Vec<(usize, Vec<usize>)>)> {
    if hs.len() < 4 || hs.len() > 200 {
        return Err(KernelError::Invalid("a polyhedron needs 4…200 planes".into()));
    }
    let scale = hs.iter().map(|h| h.d.abs()).fold(1.0, f64::max);
    let eps = scale * 1e-9;
    // Vertices: intersections of three planes inside all others.
    let mut verts: Vec<Vec3> = Vec::new();
    for i in 0..hs.len() {
        for j in (i + 1)..hs.len() {
            for k in (j + 1)..hs.len() {
                let (a, b, c) = (hs[i], hs[j], hs[k]);
                let den = det3(a.n, b.n, c.n);
                if den.abs() < 1e-12 {
                    continue;
                }
                let x = (b.n.cross(c.n) * a.d + c.n.cross(a.n) * b.d + a.n.cross(b.n) * c.d) / den;
                if !x.is_finite() || hs.iter().any(|h| h.n.dot(x) > h.d + eps * 10.0) {
                    continue;
                }
                if !verts.iter().any(|v| v.dist(x) < scale * 1e-8) {
                    verts.push(x);
                }
            }
        }
    }
    if verts.len() < 4 {
        return Err(KernelError::Invalid("the planes don't enclose a solid".into()));
    }
    // Faces: the vertices on each plane, ordered counter-clockwise about its outward normal.
    let mut faces_idx: Vec<(usize, Vec<usize>)> = Vec::new();
    for (hi, h) in hs.iter().enumerate() {
        let on: Vec<usize> = (0..verts.len()).filter(|i| verts.get(*i).is_some_and(|v| (h.n.dot(*v) - h.d).abs() < scale * 1e-7)).collect();
        if on.len() < 3 {
            continue;
        }
        let c = on.iter().filter_map(|i| verts.get(*i)).fold(Vec3::ZERO, |a, v| a + *v) / on.len() as f64;
        let u = h.n.any_perp();
        let w = h.n.cross(u);
        let mut ordered = on.clone();
        ordered.sort_by(|a, b| {
            let ang = |i: usize| verts.get(i).map(|v| (*v - c).dot(w).det_atan2((*v - c).dot(u))).unwrap_or(0.0);
            ang(*a).total_cmp(&ang(*b))
        });
        faces_idx.push((hi, ordered));
    }
    Ok((verts, faces_idx))
}

/// The convex polyhedron bounded by the half-spaces.
pub fn convex_polyhedron(hs: &[HalfSpace]) -> Result<Body> {
    convex_polyhedron_sides(hs).map(|(b, _)| b)
}

/// [`convex_polyhedron`], with the half-space each of its faces lies on (an index into `hs`), face
/// by face in the body's face order: a half-space that bounds no face of it has none.
pub(crate) fn convex_polyhedron_sides(hs: &[HalfSpace]) -> Result<(Body, Vec<usize>)> {
    let (verts, faces) = combinatorics(hs)?;
    let body = crate::smlib_sweeps::body_from_record(&polyhedron_record(hs, &verts, &faces)?, "polyhedron")?;
    if body.record().faces.len() != faces.len() {
        return Err(KernelError::Failed("polyhedron: the solid made has other faces than its planes".into()));
    }
    Ok((body, faces.iter().map(|(hi, _)| *hi).collect()))
}

/// The record of the closed polyhedron with corners `verts` whose faces are `faces` (the
/// half-space each lies on, and its corners counter-clockwise about that half-space's outward
/// normal): each face on its plane with the outward normal as the natural one, each edge a line
/// used by its two faces, everything numbered in canonical order (faces as given, edges and
/// vertices as the faces first meet them).
fn polyhedron_record(hs: &[HalfSpace], verts: &[Vec3], faces: &[(usize, Vec<usize>)]) -> Result<rec::Brep> {
    let bad = || KernelError::Failed("polyhedron: the planes do not close a solid".into());
    let p = |i: usize| verts.get(i).map(|v| [v.x, v.y, v.z]).ok_or_else(bad);
    let scale = verts.iter().map(|v| v.len()).fold(1.0, f64::max);
    let tolerance = (scale * 1e-9).max(1e-7);
    // Each edge by its corners as first met, with its uses in walking order.
    let mut edge_of: HashMap<(usize, usize), u32> = HashMap::new();
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut uses: Vec<Vec<EdgeUseRef>> = Vec::new();
    let mut out = Vec::with_capacity(faces.len());
    for (fi, (hi, cycle)) in faces.iter().enumerate() {
        let n = hs.get(*hi).and_then(|h| h.n.normalized()).ok_or_else(bad)?;
        let first = cycle.first().ok_or_else(bad)?;
        let o = verts.get(*first).copied().ok_or_else(bad)?;
        let (u, v) = (n.any_perp(), n.cross(n.any_perp()));
        let uv = |q: [f64; 3]| {
            let d = Vec3::new(q[0], q[1], q[2]) - o;
            [d.dot(u), d.dot(v)]
        };
        let (mut lo, mut hi_uv) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        let mut edges = Vec::with_capacity(cycle.len());
        for k in 0..cycle.len() {
            let (Some(&a), Some(&b)) = (cycle.get(k), cycle.get((k + 1) % cycle.len())) else { return Err(bad()) };
            let (e, forward) = match edge_of.get(&(b, a)) {
                Some(&e) => (e, false),
                None => {
                    if edge_of.contains_key(&(a, b)) {
                        return Err(bad());
                    }
                    let e = u32::try_from(ends.len()).map_err(|_| bad())?;
                    edge_of.insert((a, b), e);
                    ends.push((a, b));
                    uses.push(Vec::new());
                    (e, true)
                }
            };
            let face = u32::try_from(fi).map_err(|_| bad())?;
            let position = u32::try_from(k).map_err(|_| bad())?;
            uses.get_mut(e as usize).ok_or_else(bad)?.push(EdgeUseRef { face, r#loop: 0, position, upper: !forward });
            let &(s, t) = ends.get(e as usize).ok_or_else(bad)?;
            let (ps, pt) = (uv(p(s)?), uv(p(t)?));
            for q in [ps, pt] {
                for i in 0..2 {
                    lo[i] = lo[i].min(q[i]);
                    hi_uv[i] = hi_uv[i].max(q[i]);
                }
            }
            // The line in the plane's parameters, on the edge's interval in its direction.
            edges.push(OrientedEdge { edge: e, forward, pcurve: Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![ps, pt] } });
        }
        let w = |x: Vec3| [x.x, x.y, x.z];
        out.push(rec::Face {
            nurbs: None,
            surface: rec::Surface::Plane { origin: w(o), u_axis: w(u), v_axis: w(v) },
            domain: [[lo[0], hi_uv[0]], [lo[1], hi_uv[1]]],
            loops: vec![Loop::Edges { edges }],
        });
    }
    // Vertices as the edges first meet them.
    let mut vertex_of: HashMap<usize, u32> = HashMap::new();
    let mut vertices: Vec<rec::Vertex> = Vec::new();
    let mut edges = Vec::with_capacity(ends.len());
    for ((s, t), uses) in ends.iter().copied().zip(uses) {
        if uses.len() != 2 {
            return Err(bad());
        }
        let mut number = |c: usize| -> Result<u32> {
            if let Some(&i) = vertex_of.get(&c) {
                return Ok(i);
            }
            let i = u32::try_from(vertices.len()).map_err(|_| bad())?;
            vertices.push(rec::Vertex { point: p(c)?, tolerance });
            vertex_of.insert(c, i);
            Ok(i)
        };
        let vs = [number(s)?, number(t)?];
        edges.push(rec::Edge {
            nurbs: None,
            curve: rec::Curve::Line { start: p(s)?, end: p(t)? },
            interval: [0.0, 1.0],
            vertices: vs,
            tolerance,
            uses,
        });
    }
    let count = u32::try_from(out.len()).map_err(|_| bad())?;
    let brep = rec::Brep {
        version: rec::VERSION,
        tolerance,
        regions: vec![rec::Region { shells: vec![0], void: false }, rec::Region { shells: vec![0], void: false }],
        shells: vec![rec::Shell::Faces { faces: (0..count).map(|face| OrientedFace { face, forward: true }).collect(), wires: vec![] }],
        faces: out,
        edges,
        vertices,
    };
    solidcore_ops::record_check::validate(&brep).map_err(|e| KernelError::Failed(format!("polyhedron: {e}")))?;
    Ok(brep)
}

/// Hollow a body: walls of `thickness` inside, open at the faces under `open` (SMLib's shell).
/// The result's history is over `[b]`: the inner walls are offsets of the faces they line. Each
/// kept planar wall and its inner lining carry the outer and inner shell roles of the face they
/// came from (face certificates: sketches and press-pulls attach to them), and the body keeps
/// the lines its faces were split along on purpose.
pub fn shell(b: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
    shell_with_walls(b, open, thickness).map(|(made, _)| made)
}

/// [`shell`], with each place where a feature it left solid leaves the wall thicker than asked.
pub(crate) fn shell_with_walls(b: &Body, open: &[Vec3], thickness: f64) -> Result<(Body, Vec<solidcraft_kernel_api::ThickWall>)> {
    let _span = solidcraft_profile::span("kernel", "shell");
    // SMLib's limit, which it reports only as "invalid argument".
    if thickness.is_finite() && thickness > 1e6 {
        return Err(KernelError::Invalid("shell: the thickness must be at most 1000000 mm".into()));
    }
    let (made, walls) = crate::offset_backend::shell_with_walls(b, open, thickness)?;
    Ok((made.inherit_split_lines(&[b]).with_shell_planar_sources(b, thickness, open)?, walls))
}

/// Grow the closed solid `b` by `distance` along its faces' outward normals (negative: shrink it),
/// SMLib's offset of the whole body: the convex edges are extended until the moved faces meet, or
/// with `round` rounded with `distance` as the radius, so every point of the result's surface is
/// `distance` from the body's.
pub fn offset_solid(b: &Body, distance: f64, round: bool) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "offset_solid");
    b.require_brep("offset")?;
    crate::offset_backend::offset_solid(b, distance, round)
}

/// A tool grown for a cut's clearance: the faces of the closed solid `b` (every face, or the
/// faces at the points `faces`) moved `distance` along their outward normals (negative: in), the
/// faces around them extended or trimmed to meet them. With `round`, each edge between two moved
/// faces that the move opens (convex for a tool grown, concave for one shrunk) is rounded with
/// that radius; a radius equal to the distance makes every point of a moved face's surround the
/// distance from the tool, as a rolling ball. A radius too large for the faces round an edge is
/// the fillet's refusal ([`KernelError::TooLarge`]).
pub fn offset_tool(b: &Body, faces: Option<&[Vec3]>, distance: f64, round: Option<f64>) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "offset_tool");
    b.require_brep("offset")?;
    if !(distance.is_finite() && distance.abs() > 1e-9 && distance.abs() <= 1e6) {
        return Err(KernelError::Invalid("the offset distance must be non-zero and at most 1e6 mm".into()));
    }
    if let Some(r) = round
        && !(r.is_finite() && r > 1e-9 && r <= 1e6)
    {
        return Err(KernelError::Invalid("the rounding radius must be positive and at most 1e6 mm".into()));
    }
    let (grown, moved) = match faces {
        // Every face, rounded by the distance: the rolling offset itself.
        None if round.is_some_and(|r| (r - distance.abs()).abs() <= 1e-9 * r.max(1.0)) => {
            return crate::offset_backend::offset_solid(b, distance, true);
        }
        None => {
            let grown = crate::offset_backend::offset_solid(b, distance, false)?;
            let all = (0..grown.face_count()).collect::<Vec<_>>();
            (grown, all)
        }
        Some(at) => {
            let healed = crate::boolean_record::healed(b)?.with_split_lines(b.splits.clone());
            let (step, chosen) = crate::offset_backend::offset_faces(&healed, at, distance)?;
            if round.is_none() {
                return Ok(crate::record::after(step, &healed, &crate::record::counts(&[b])));
            }
            // The moved faces, for the rounds: those still made from a chosen face.
            let moved = step
                .history()
                .map(|h| {
                    h.faces
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| {
                            f.origins.iter().any(|o| matches!(o, crate::history::FaceOrigin::Face { operand: 0, face } if chosen.contains(face)))
                        })
                        .map(|(i, _)| i)
                        .collect::<Vec<_>>()
                })
                .ok_or_else(|| KernelError::Failed("offset: which faces moved is not known".into()))?;
            (crate::record::after(step, &healed, &crate::record::counts(&[b])), moved)
        }
    };
    let Some(r) = round else { return Ok(grown) };
    let edges = crate::blend::offset_round_edges(&grown, &moved, distance > 0.0)?;
    if edges.is_empty() {
        return Ok(grown);
    }
    let rounded = crate::blend::fillet(&grown, &edges, r)?;
    Ok(crate::record::after(rounded, &grown, &crate::record::counts(&[b])))
}

/// Tilt the faces near `faces` by `angle` about their line on the neutral plane, so that they
/// lean in (positive angle) going along `pull` (SMLib's draft). The lines `b`'s faces were split
/// along on purpose stay on the result, as a shell's do.
pub fn draft(b: &Body, faces: &[Vec3], neutral: &solidcore_record::Plane, pull: Vec3, angle: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "draft");
    b.require_brep("draft")?;
    Ok(crate::offset_backend::draft(b, faces, neutral, pull, angle)?.inherit_split_lines(&[b]))
}

/// [`draft`] with the full rounds between the drafted walls kept as they are, not following the
/// walls: a draft as builds before they followed made it, for a Draft saved then, so its design
/// keeps its result (a later step on the creases beside the round).
pub fn draft_keeping_full_rounds(b: &Body, faces: &[Vec3], neutral: &solidcore_record::Plane, pull: Vec3, angle: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "draft");
    b.require_brep("draft")?;
    Ok(crate::offset_backend::draft_rounds(b, faces, neutral, pull, angle, false)?.inherit_split_lines(&[b]))
}

/// [`draft`] of the faces given by their numbers in `b`'s face order (Parting Draft), handed to
/// SMLib by index.
///
/// # Errors
/// A face number past the body's faces; those of [`draft`].
pub fn draft_faces(b: &Body, faces: &[usize], neutral: &solidcore_record::Plane, pull: Vec3, angle: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "draft");
    b.require_brep("draft")?;
    crate::offset_backend::draft(b, crate::offset_backend::Draft::Numbered(faces), neutral, pull, angle)
}

/// [`draft_faces`], with the faces of `b` (by number in its face order) of the full rounds that
/// followed the drafted walls: none where no round followed, or where the draft with them
/// following failed and the one with them kept built the body. A caller that expected a round
/// to follow reads here whether it did (Parting Draft).
///
/// # Errors
/// Those of [`draft_faces`].
pub fn draft_faces_reporting(b: &Body, faces: &[usize], neutral: &solidcore_record::Plane, pull: Vec3, angle: f64) -> Result<(Body, Vec<usize>)> {
    let _span = solidcraft_profile::span("kernel", "draft");
    b.require_brep("draft")?;
    crate::offset_backend::draft_reporting(b, crate::offset_backend::Draft::Numbered(faces), neutral, pull, angle)
}

/// What [`draft_faces`] of `faces` would do with the full rounds beside them, read without
/// drafting: the faces of `b` (by number in its face order) of the rounds that follow the
/// drafted walls, then those of the rounds a hole through their tip keeps as they are
/// (solidcore's reading; Parting Draft decides by it).
///
/// # Errors
/// A mesh body; why solidcore can't take an exact body's record; solidcore's refusal of the
/// draft's arguments and its failure, a stop passed on as one.
pub fn draft_full_rounds(b: &Body, faces: &[usize], neutral: &solidcore_record::Plane, pull: Vec3, angle: f64) -> Result<(Vec<usize>, Vec<usize>)> {
    let form = b.ops_body_result("draft", || KernelError::Failed("draft: the body has no exact faces".into()))?;
    let (body, order) = &*form;
    let normal = neutral.normal();
    let o = neutral.origin;
    solidcore_ops::offset::draft_full_rounds(body, order, faces, [o.x, o.y, o.z], [normal.x, normal.y, normal.z], [pull.x, pull.y, pull.z], angle)
        .map_err(|e| crate::body::ops_failure("draft", e))
}

/// Move the faces at the given points along their outward normals by `distance` (negative: into
/// the body), SMLib's offset of faces: the faces around them are extended or trimmed to meet them.
/// The lines `b`'s faces were split along on purpose stay on the result, as a shell's do.
pub fn offset_faces(b: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "offset_faces");
    b.require_brep("offset faces")?;
    if !distance.is_finite() {
        return Err(KernelError::Invalid("the offset distance must be finite".into()));
    }
    if distance.abs() > 1e6 {
        return Err(KernelError::Invalid("the offset distance must be at most 1000000 mm either way".into()));
    }
    let healed = crate::boolean_record::healed(b)?.with_split_lines(b.splits.clone());
    let (moved, _) = crate::offset_backend::offset_faces(&healed, at, distance)?;
    // (an Offset Face of several faces can come here more than once: the rounds of each move)
    let extended = match (&b.rounds_extended, &moved.rounds_extended) {
        (Some(before), Some(now)) => Some(std::sync::Arc::new([before.as_slice(), now].concat())),
        (before, now) => now.clone().or_else(|| before.clone()),
    };
    let mut moved = crate::record::after(moved, &healed, &crate::record::counts(&[b])).inherit_split_lines(&[b]);
    moved.rounds_extended = extended;
    Ok(moved)
}

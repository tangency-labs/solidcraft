//! A boundary representation of the painted part: every group on an analytic surface becomes one face on that
//! surface, its corners where its surfaces meet and its edges along their intersections (a line or a circle where
//! the edge is one, else a cubic B-spline through points on both surfaces: the boundary's vertices moved onto them,
//! and more between where a chord strays from either). Facets with no trusted surface (freeform, unpainted, likely
//! wrong) stay one planar face each, and so does a face whose corners or edges its neighbours' surfaces do not meet
//! near the mesh: the shell is closed whenever the mesh is. Math only: untessellator-export writes it as STEP.

use super::deviation::Verdict;
use super::geom::*;
use super::mesh::Mesh;
use super::paint::Painted;
use super::surface::Surface;
use super::watch::{Error, Stage, Watch};
use cad_geom::det::DetMath;
use std::collections::HashMap;

/// The solid: its bodies' faces, their edges and those edges' end vertices, every curve and surface with its
/// placement (as STEP gives them: a frame's reference direction square to its axis).
pub struct Brep {
    /// The distance within which its vertices, edges and faces meet.
    pub tolerance: f64,
    pub bodies: usize,
    pub vertices: Vec<V3>,
    pub edges: Vec<Edge>,
    pub faces: Vec<Face>,
    /// Faces on a surface left as facets because their neighbours' surfaces do not meet them near the mesh.
    pub demoted: usize,
}

/// An edge from one vertex to another (they are the same on a closed one) along its curve.
pub struct Edge {
    pub start: usize,
    pub end: usize,
    pub curve: EdgeCurve,
}

/// An edge's curve, run from its start to its end.
pub enum EdgeCurve {
    /// From `origin` along the unit `dir`, `length` long.
    Line { origin: V3, dir: V3, length: f64 },
    /// Round `frame.axis` from `frame.ref_dir`.
    Circle { frame: Frame, radius: f64 },
    /// Clamped, non-rational; `knots` in full (each repeated as many times as it counts).
    BSpline { degree: usize, control: Vec<V3>, knots: Vec<f64> },
}

/// A face: its surface, whether its normal points out of the body (`same_sense`) or in, its boundary loops of
/// (edge, run forward), and its body.
pub struct Face {
    pub surface: FaceSurface,
    pub same_sense: bool,
    pub loops: Vec<Vec<(usize, bool)>>,
    pub body: usize,
    /// The fitted surface it lies on; None: a planar facet of the mesh.
    pub fit: Option<Surface>,
}

/// A face's surface placed by its frame (axis: a plane's normal, a cylinder's, cone's or torus's axis).
pub enum FaceSurface {
    Plane {
        frame: Frame,
    },
    Cylinder {
        frame: Frame,
        radius: f64,
    },
    /// Its radius where the frame's origin is, and its half angle.
    Cone {
        frame: Frame,
        radius: f64,
        half_angle: f64,
    },
    Sphere {
        frame: Frame,
        radius: f64,
    },
    Torus {
        frame: Frame,
        major: f64,
        minor: f64,
    },
}

/// A right-handed placement: its origin, unit axis, and unit reference direction square to the axis.
#[derive(Clone, Copy)]
pub struct Frame {
    pub origin: V3,
    pub axis: V3,
    pub ref_dir: V3,
}

impl Frame {
    /// At `origin` round `axis`, the reference direction `toward` made square to it.
    pub fn new(origin: V3, axis: V3, toward: V3) -> Frame {
        let ref_dir = normalize(sub(toward, scale(axis, dot(toward, axis))));
        Frame { origin, axis, ref_dir }
    }
}

impl Brep {
    /// Faces on an analytic surface.
    pub fn surface_faces(&self) -> usize {
        self.faces.iter().filter(|f| f.fit.is_some()).count()
    }
    /// Faces left as planar facets of the mesh.
    pub fn facet_faces(&self) -> usize {
        self.faces.len() - self.surface_faces()
    }
    /// Edges as lines, circles and B-splines.
    pub fn curve_counts(&self) -> [usize; 3] {
        let mut c = [0; 3];
        for e in &self.edges {
            c[match e.curve {
                EdgeCurve::Line { .. } => 0,
                EdgeCurve::Circle { .. } => 1,
                EdgeCurve::BSpline { .. } => 2,
            }] += 1;
        }
        c
    }
}

const NONE: usize = usize::MAX;

/// A face on a surface it may keep: its surface, whether its fit is only doubtful, and its facets.
struct Candidate {
    surface: Surface,
    doubtful: bool,
    tris: Vec<usize>,
}

/// The topology and geometry of one choice of faces.
struct Layout {
    /// Each face's surface (None: a facet).
    surfaces: Vec<Option<Surface>>,
    tri_face: Vec<usize>,
    pos: Vec<V3>,
    /// Each edge's points, start to end, on both its faces' surfaces.
    edges: Vec<Vec<V3>>,
    /// Each edge's curve where its surfaces' intersection is a known line or circle.
    known: Vec<Option<Curve>>,
    /// Each edge's two surfaces, where both faces have one.
    on: Vec<Option<[Surface; 2]>>,
    /// Each edge's end vertices.
    ends: Vec<(usize, usize)>,
    /// Each face's loops of (edge, forward).
    loops: Vec<Vec<Vec<(usize, bool)>>>,
}

/// The B-rep of a closed, consistently oriented mesh; an error names what is wrong with one that is not.
pub fn build(mesh: &Mesh, painted: &Painted) -> Result<Brep, String> {
    build_watched(mesh, painted, &Watch::none()).map_err(|e| e.to_string())
}

/// The steps of [`build_watched`], each a step of [`Stage::Building`].
const BUILDING_STEPS: usize = 4;

/// [`build`], watched: it stops when `watch` says to, and tells it each step done (welded, oriented, laid out,
/// assembled).
///
/// # Errors
/// [`Error::Cancelled`] when the watch said to stop; [`Error::Refused`] for what build refuses.
pub fn build_watched(mesh: &Mesh, painted: &Painted, watch: &Watch) -> Result<Brep, Error> {
    build_as(mesh, painted, watch, true)
}

/// [`build_watched`] with each sphere's axis upright and no corners joined.
///
/// # Errors
/// As [`build_watched`].
pub fn build_upright_watched(mesh: &Mesh, painted: &Painted, watch: &Watch) -> Result<Brep, Error> {
    build_as(mesh, painted, watch, false)
}

/// The B-rep, with its spheres turned and its double corners joined where `turned` says.
fn build_as(mesh: &Mesh, painted: &Painted, watch: &Watch, turned: bool) -> Result<Brep, Error> {
    let step = |k: usize| -> Result<(), Error> {
        watch.check()?;
        watch.progress(Stage::Building, k, BUILDING_STEPS);
        Ok(())
    };
    let (verts, mut tv, src) = weld(mesh, watch);
    step(1)?;
    if tv.is_empty() {
        return Err(String::from("the mesh has no facets with area").into());
    }
    // each mesh facet's facets here (a facet a sliver was split into is two)
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); mesh.count];
    for (t, &m) in src.iter().enumerate() {
        at[m].push(t);
    }
    let (body, twin) = orient(&verts, &mut tv)?;
    step(2)?;
    let bodies = body.iter().max().map_or(0, |b| b + 1);
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); bodies];
    for (t, &b) in body.iter().enumerate() {
        members[b].push(t);
    }
    for m in &members {
        let area: f64 = m
            .iter()
            .map(|&t| {
                let [a, b, c] = tv[t].map(|i| verts[i as usize]);
                0.5 * norm(cross(sub(b, a), sub(c, a)))
            })
            .sum();
        if !(volume(&verts, &tv, m) / 6.0 > 1e-9 * area.det_powf(1.5)) {
            return Err(String::from("a body encloses no volume (its facets lie flat on each other)").into());
        }
    }
    let tol = mesh.exact().max(1e-9 * mesh.diagonal);

    // the faces that may keep a surface: each group on one it holds, one per connected part
    let mut cands = Vec::new();
    for g in &painted.groups {
        let Some(fit) = g.fit.filter(|_| g.kind.is_some()) else {
            continue;
        };
        let verdict = Verdict::of(g.max_deviation / mesh.diagonal, mesh.on_rel);
        if verdict == Verdict::Off {
            continue;
        }
        for part in mesh.parts(&g.tris) {
            let tris: Vec<usize> = part.iter().flat_map(|&t| at[t].iter().copied()).collect();
            if !tris.is_empty() {
                cands.push(Candidate { surface: fit.surface, doubtful: verdict == Verdict::Maybe, tris });
            }
        }
    }
    // a face its neighbours' surfaces do not meet near the mesh becomes facets, the weaker of two first
    let mut keep = vec![true; cands.len()];
    let layout = loop {
        watch.check()?;
        let mut tri_face = vec![NONE; tv.len()];
        let mut surfaces = Vec::new();
        let mut cand_of = Vec::new();
        for (c, cand) in cands.iter().enumerate().filter(|(c, _)| keep[*c]) {
            for &t in &cand.tris {
                tri_face[t] = surfaces.len();
            }
            surfaces.push(Some(cand.surface));
            cand_of.push(c);
        }
        for f in tri_face.iter_mut().filter(|f| **f == NONE) {
            *f = surfaces.len();
            surfaces.push(None);
            cand_of.push(NONE);
        }
        match lay_out(&verts, &tv, &twin, &body, tri_face, surfaces, tol, turned)? {
            Ok(l) => break l,
            // each set's weakest face, all in one round (a set one of whose faces already went is settled)
            Err(sets) => {
                let mut gone = 0;
                for (faces, _) in &sets {
                    let mut out: Vec<usize> = faces.iter().map(|&f| cand_of[f]).filter(|&c| c != NONE).collect();
                    if out.iter().any(|&c| !keep[c]) {
                        continue;
                    }
                    out.sort_by_key(|&c| (!cands[c].doubtful, cands[c].tris.len()));
                    if let Some(&c) = out.first() {
                        keep[c] = false;
                        gone += 1;
                    }
                }
                if gone == 0 {
                    // facets alone meet on their own corners, so no mesh is known to get here
                    let [x, y, z] = sets.first().map_or([0.0; 3], |s| s.1);
                    return Err(format!(
                        "the facets at ({x:.3}, {y:.3}, {z:.3}) mm do not meet: remesh them there, or convert with the Standard method"
                    )
                    .into());
                }
            }
        }
    };
    step(3)?;
    let brep = assemble(tol, &tv, &body, bodies, layout, keep.iter().filter(|k| !**k).count(), turned);
    step(4)?;
    Ok(brep)
}

/// Faces of which one should become facets, and a point of the mesh where they fail to meet.
type Unmet = (Vec<usize>, V3);

/// The faces' topology and geometry; Ok(Err(sets)) when some corners, edges or facets cannot lie on all their faces'
/// surfaces near the mesh.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn lay_out(
    verts: &[V3],
    tv: &[[u32; 3]],
    twin: &[usize],
    body: &[usize],
    tri_face: Vec<usize>,
    surfaces: Vec<Option<Surface>>,
    tol: f64,
    join: bool,
) -> Result<Result<Layout, Vec<Unmet>>, String> {
    let he_from = |h: usize| tv[h / 3][h % 3] as usize;
    let he_to = |h: usize| tv[h / 3][(h % 3 + 1) % 3] as usize;
    let face = |h: usize| tri_face[h / 3];
    let boundary = |h: usize| face(h) != face(twin[h]);

    // corners: where three faces of a body meet, every facet's vertices, and where a body's boundary forks (bodies
    // that touch at a vertex share it, each with its own corners)
    let nv = verts.len();
    let mut faces_at: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for (t, v) in tv.iter().enumerate() {
        for &i in v {
            let f = &mut faces_at[i as usize];
            if !f.contains(&tri_face[t]) {
                f.push(tri_face[t]);
            }
        }
    }
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for h in (0..tv.len() * 3).filter(|&h| boundary(h)) {
        out[he_from(h)].push(h);
    }
    let mut face_body = vec![NONE; surfaces.len()];
    for (t, &f) in tri_face.iter().enumerate() {
        face_body[f] = body[t];
    }
    let mut corner: Vec<bool> = (0..nv)
        .map(|v| {
            let mut bodies: Vec<usize> = faces_at[v].iter().map(|&f| face_body[f]).collect();
            bodies.sort_unstable();
            bodies.dedup();
            faces_at[v].iter().any(|&f| surfaces[f].is_none())
                || bodies.iter().any(|&b| {
                    let faces = faces_at[v].iter().filter(|&&f| face_body[f] == b).count();
                    let leaving = out[v].iter().filter(|&&h| face_body[face(h)] == b).count();
                    faces >= 3 || !(leaving == 0 || leaving == 2)
                })
        })
        .collect();

    // vertices moved onto every surface they lie on
    let mut pos = verts.to_vec();
    for v in (0..nv).filter(|&v| !out[v].is_empty()) {
        let on: Vec<Surface> = faces_at[v].iter().filter_map(|&f| surfaces[f]).collect();
        match snap(verts[v], &on, tol, 100.0 * tol) {
            Some((p, _)) => pos[v] = p,
            None => return Ok(Err(vec![(faces_at[v].clone(), verts[v])])),
        }
    }

    // a facet its neighbours' surfaces have pressed onto a line or a point (a narrow step between them, its corners
    // moved onto them) has no face left: one of those surfaces becomes facets, and its corners stay apart
    let pressed: Vec<Unmet> = (0..tv.len())
        .filter(|&t| surfaces[tri_face[t]].is_none())
        .filter_map(|t| {
            let ids = tv[t].map(|i| i as usize);
            let now = facet_height(ids.map(|i| pos[i]));
            (now <= FLAT * tol && now < 1e-3 * facet_height(ids.map(|i| verts[i]))).then(|| {
                let mut on: Vec<usize> = ids.iter().flat_map(|&i| faces_at[i].iter().copied()).filter(|&f| surfaces[f].is_some()).collect();
                on.sort_unstable();
                on.dedup();
                (on, verts[ids[0]])
            })
        })
        .collect();
    if !pressed.is_empty() {
        return Ok(Err(pressed));
    }

    // each face's surface for its edges: a facet's own plane through its corners where they now are, so an edge
    // between a facet and a curved face follows where they meet, not the chord between its ends
    let mut geo = surfaces.clone();
    for (t, &f) in tri_face.iter().enumerate() {
        if surfaces[f].is_none() {
            let p = tv[t].map(|i| pos[i as usize]);
            geo[f] = facet_normal(p, tol).map(|normal| Surface::Plane { origin: p[0], normal });
        }
    }

    // edges: chains of boundary half-edges between corners, each with its twin chain
    let mut he_edge = vec![NONE; tv.len() * 3];
    let mut chains: Vec<Vec<usize>> = Vec::new(); // vertices, forward
    let mut sides: Vec<(usize, usize)> = Vec::new(); // the faces left of the chain forward, and backward
    let mut chain_from = |h0: usize, corner: &[bool], he_edge: &mut Vec<usize>| -> Result<(), String> {
        let f = face(h0);
        let mut pts = vec![he_from(h0), he_to(h0)];
        let mut h = h0;
        loop {
            he_edge[h] = chains.len();
            he_edge[twin[h]] = chains.len();
            let v = he_to(h);
            if corner[v] {
                break;
            }
            h = *out[v].iter().find(|&&n| face(n) == f).ok_or("a boundary that does not continue")?;
            pts.push(he_to(h));
        }
        chains.push(pts);
        sides.push((f, face(twin[h0])));
        Ok(())
    };
    for h in 0..tv.len() * 3 {
        if boundary(h) && corner[he_from(h)] && he_edge[h] == NONE {
            chain_from(h, &corner, &mut he_edge)?;
        }
    }
    for h in 0..tv.len() * 3 {
        if boundary(h) && he_edge[h] == NONE {
            corner[he_from(h)] = true; // a loop without corners: one of its vertices starts it
            chain_from(h, &corner, &mut he_edge)?;
        }
    }

    // two corners that are one point of all their surfaces become one, and the edge between them goes
    if join {
        join_corners(&mut chains, &mut sides, &pos, &faces_at, &surfaces, tol);
    }

    // an edge whose ends their surfaces have put within the tolerance of each other (or that starts and ends at one
    // corner) has no extent left when the surfaces pinned two corners together (they are as close as their places
    // are known: a hundred times what `snap` leaves a corner off its surfaces, and a thousandth of their distance in
    // the mesh or less), or when the surfaces made it run out and back (the loop it makes, closed across its gap, is
    // narrower than the tolerance, twice its area over its length, and is not the loop the mesh had: it is over twice
    // as long, or under half as wide for its length; a spike of its face pressed flat onto the other). Its face is a
    // sliver of the mesh (a needle, a spike, or a loop round nothing), often on a surface that nearly repeats a
    // neighbour's, so the surfaces at each corner meet in one point, and a loop round nothing would be taken for a
    // whole circle. One of its two faces becomes facets, whose corners then follow the other surfaces apart. A short
    // edge the surfaces only shorten keeps its faces, and so does a loop the surfaces left as the mesh had it, however
    // small: the rim of a hole no wider than the tolerance
    let pinned: Vec<Unmet> = chains
        .iter()
        .zip(&sides)
        .filter(|&(c, &(fa, fb))| {
            let (va, vb) = (c[0], c[c.len() - 1]);
            let gap = norm(sub(pos[va], pos[vb]));
            let surfaced = surfaces[fa].is_some() || surfaces[fb].is_some();
            if !(surfaced && gap <= tol) {
                return false;
            }
            if va != vb && gap <= 1e-4 * tol && gap < 1e-3 * norm(sub(verts[va], verts[vb])) {
                return true;
            }
            let along: f64 = c.windows(2).map(|w| norm(sub(pos[w[1]], pos[w[0]]))).sum();
            let o = pos[va];
            let twice_area = norm(c.windows(2).fold([0.0; 3], |s, w| add(s, cross(sub(pos[w[0]], o), sub(pos[w[1]], o)))));
            if !(along > tol && twice_area < tol * along) {
                return false;
            }
            let along_mesh: f64 = c.windows(2).map(|w| norm(sub(verts[w[1]], verts[w[0]]))).sum();
            let o = verts[va];
            let twice_area_mesh = norm(c.windows(2).fold([0.0; 3], |s, w| add(s, cross(sub(verts[w[0]], o), sub(verts[w[1]], o)))));
            along > 2.0 * along_mesh || twice_area * along_mesh * along_mesh < 0.5 * twice_area_mesh * along * along
        })
        .map(|(c, &(fa, fb))| (vec![fa, fb], verts[c[0]]))
        .collect();
    if !pinned.is_empty() {
        return Ok(Err(pinned));
    }

    // the edges whose surfaces meet in a known line or circle (a tangent one too: a fillet's) through both its ends:
    // corners stay where their surfaces put them, and a tangent curve, which is only known to the band where the two
    // surfaces are within the tolerance of each other, is moved through them; a loop's own vertex moves onto it
    let mut known: Vec<Option<Curve>> = Vec::with_capacity(chains.len());
    for (c, &(fa, fb)) in chains.iter().zip(&sides) {
        let (va, vb) = (c[0], c[c.len() - 1]);
        let p: Vec<V3> = c.iter().map(|&v| pos[v]).collect();
        let Some(k) = geo[fa].zip(geo[fb]).and_then(|(a, b)| Curve::meeting(&a, &b, &p, tol)) else {
            known.push(None);
            continue;
        };
        if va == vb && out[va].len() == 2 {
            pos[va] = k.project(pos[va]);
        }
        known.push(k.through(pos[va], pos[vb], tol));
    }

    // each edge's points on both its surfaces
    let mut edges = Vec::with_capacity(chains.len());
    for ((c, &(fa, fb)), k) in chains.iter().zip(&sides).zip(&known) {
        let mut p: Vec<V3> = c.iter().map(|&v| pos[v]).collect();
        let last = p.len() - 1;
        match (geo[fa], geo[fb], k) {
            (_, _, Some(k)) => {
                for q in &mut p[1..last] {
                    *q = k.project(*q);
                }
                edges.push(p)
            }
            (Some(a), Some(b), None) => match refine(&p, &[a, b], tol) {
                Some(q) => edges.push(q),
                None => return Ok(Err(vec![(vec![fa, fb], verts[c[0]])])),
            },
            _ => edges.push(p),
        }
    }

    // loops: each face's chains, end to start (a chain runs forward on its first side, backward on its second)
    let nf = surfaces.len();
    let mut by_face: Vec<Vec<(usize, bool)>> = vec![Vec::new(); nf];
    for (e, &(fa, fb)) in sides.iter().enumerate() {
        by_face[fa].push((e, true));
        by_face[fb].push((e, false));
    }
    let ends: Vec<(usize, usize)> = chains.iter().map(|c| (c[0], c[c.len() - 1])).collect();
    let start = |(e, fw): (usize, bool)| if fw { ends[e].0 } else { ends[e].1 };
    let end = |(e, fw): (usize, bool)| if fw { ends[e].1 } else { ends[e].0 };
    let mut loops: Vec<Vec<Vec<(usize, bool)>>> = vec![Vec::new(); nf];
    for f in 0..nf {
        let mine = &by_face[f];
        let mut used = vec![false; mine.len()];
        for s in 0..mine.len() {
            if used[s] {
                continue;
            }
            used[s] = true;
            let mut lp = vec![mine[s]];
            let mut at = end(mine[s]);
            while at != start(mine[s]) {
                let n = (0..mine.len()).find(|&i| !used[i] && start(mine[i]) == at).ok_or_else(|| format!("face {f}: a loop that does not close"))?;
                used[n] = true;
                lp.push(mine[n]);
                at = end(mine[n]);
            }
            loops[f].push(lp);
        }
    }
    let on = sides.iter().map(|&(fa, fb)| Some([geo[fa]?, geo[fb]?])).collect();
    Ok(Ok(Layout { surfaces, tri_face, pos, edges, known, on, ends, loops }))
}

/// Joins two corners an edge runs between where they are one point: where four faces or more touch at one (a side of
/// a block, the rounds of its top and of its upright edge, and the ball between them, all tangent there), a mesh's
/// facets part them into two corners of three, up to the width of the band where the faces are within the tolerance
/// of each other. Their surfaces bring both back to the point, but the edge between them, where two tangent surfaces
/// have no certain meeting, is left with no extent or running out along the band and back over itself. So the edge
/// goes, and both corners' other edges end at the one of the two nearer all the surfaces.
///
/// Only where nothing of the shape goes with it: the corners are within the tolerance, the edge encloses nothing
/// between them, every face there is on a surface, and all those surfaces hold one of the corners far closer than
/// the corners are apart (surfaces that cross tell two corners apart as far as they are). That is their distance from
/// the corner, not the corner's from the point they solve to: where they are tangent, a corner can lie on them all
/// and still be far along the tangent band from that point. Each of the edge's faces keeps three edges or more, and
/// no other face has both corners (it would touch itself there).
///
/// Fitted surfaces miss that point by their own error, which the corners can be closer together than. So where the
/// edge's two faces touch and it runs out to over ten times its ends' distance and back over itself (no edge of a shape
/// does), the surfaces need only hold a corner to the tolerance, as they hold every other corner. Its way out and its
/// way back stand for one line, each within the tolerance of it, so such an edge may be twice the tolerance wide.
fn join_corners(
    chains: &mut Vec<Vec<usize>>,
    sides: &mut Vec<(usize, usize)>,
    pos: &[V3],
    faces_at: &[Vec<usize>],
    surfaces: &[Option<Surface>],
    tol: f64,
) {
    let ends = |c: &[usize]| c.first().copied().zip(c.last().copied());
    // each corner's chains and faces, as the joins so far leave them
    let mut chains_at: HashMap<usize, Vec<usize>> = HashMap::new();
    for (e, c) in chains.iter().enumerate() {
        if let Some((a, b)) = ends(c) {
            chains_at.entry(a).or_default().push(e);
            if b != a {
                chains_at.entry(b).or_default().push(e);
            }
        }
    }
    let mut joined: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut gone = vec![false; chains.len()];
    for e in 0..chains.len() {
        let (fa, fb) = sides[e];
        let Some((va, vb)) = ends(&chains[e]).filter(|(a, b)| a != b) else { continue };
        let gap = norm(sub(pos[va], pos[vb]));
        if !(gap <= tol) {
            continue;
        }
        // an edge that goes round something on its way back (all but a whole rim) is part of the shape. Its width is
        // twice the area it encloses over its length
        let c = &chains[e];
        let along: f64 = c.windows(2).map(|w| norm(sub(pos[w[1]], pos[w[0]]))).sum();
        let twice_area = norm(c.windows(2).fold([0.0; 3], |s, w| add(s, cross(sub(pos[w[0]], pos[va]), sub(pos[w[1]], pos[va])))));
        // out and back between two faces that touch there (the sine of the angle between their normals)
        let touching = surfaces[fa].zip(surfaces[fb]).is_some_and(|(a, b)| norm(cross(a.normal(pos[va]), b.normal(pos[va]))) <= 0.01);
        let back = touching && along > 10.0 * gap;
        let width = if back { 2.0 * tol } else { tol };
        let narrow = twice_area < width * along;
        if along > tol && !narrow {
            continue;
        }
        let at = |v: usize| joined.get(&v).unwrap_or(&faces_at[v]);
        let (at_a, at_b) = (at(va), at(vb));
        if at_a.iter().any(|&f| f != fa && f != fb && at_b.contains(&f)) {
            continue;
        }
        let mut faces = at_a.clone();
        faces.extend(at_b.iter().copied().filter(|f| !at_a.contains(f)));
        let on: Vec<Surface> = faces.iter().filter_map(|&f| surfaces[f]).collect();
        if on.len() != faces.len() {
            continue;
        }
        let doubled = back && narrow;
        // how far the surfaces are from a corner, where they all hold it
        let near = if doubled { tol } else { (0.01 * gap).max(1e-3 * tol) };
        let off = |v: usize| snap(pos[v], &on, near, f64::INFINITY).map(|(_, off)| off).filter(|&off| off <= near);
        let (keep, other) = match (off(va), off(vb)) {
            (Some(a), Some(b)) if b < a => (vb, va),
            (Some(_), _) => (va, vb),
            (None, Some(_)) => (vb, va),
            (None, None) => continue,
        };
        // where face f's boundary goes on to from corner v, away from this edge: the one other edge it has there
        let onward = |f: usize, v: usize| -> Option<usize> {
            let mut next = chains_at.get(&v)?.iter().filter(|&&n| n != e && !gone[n] && (sides[n].0 == f || sides[n].1 == f));
            let n = *next.next()?;
            let (a, b) = ends(&chains[n])?;
            (next.next().is_none() && a != b).then_some(if a == v { b } else { a })
        };
        let stays_open = |f: usize| onward(f, va).zip(onward(f, vb)).is_some_and(|(a, b)| a != b && a != vb && b != va);
        if !(stays_open(fa) && stays_open(fb)) {
            continue;
        }
        gone[e] = true;
        let moved = chains_at.remove(&other).unwrap_or_default();
        for &n in &moved {
            let c = &mut chains[n];
            for end in [0, c.len() - 1] {
                if c[end] == other {
                    c[end] = keep;
                }
            }
        }
        chains_at.entry(keep).or_default().extend(moved.into_iter().filter(|&n| n != e));
        joined.insert(keep, faces);
    }
    let mut at = 0;
    chains.retain(|_| (!gone[at], at += 1).0);
    let mut at = 0;
    sides.retain(|_| (!gone[at], at += 1).0);
}

/// The solid from its layout: each edge's curve and each face's surface placed, the vertices numbered as the edges
/// first reach them.
fn assemble(tol: f64, tv: &[[u32; 3]], body: &[usize], bodies: usize, l: Layout, demoted: usize, turn: bool) -> Brep {
    let mut vertex_of = HashMap::new();
    let mut vertices = Vec::new();
    let mut edges = Vec::with_capacity(l.edges.len());
    for (((p, &(va, vb)), k), on) in l.edges.iter().zip(&l.ends).zip(&l.known).zip(&l.on) {
        let mut vx = |v: usize| {
            *vertex_of.entry(v).or_insert_with(|| {
                vertices.push(l.pos[v]);
                vertices.len() - 1
            })
        };
        let (start, end) = (vx(va), vx(vb));
        let curve = match k {
            Some(k) => known_curve(k, p),
            None => curve_through(p, on.as_ref(), tol),
        };
        edges.push(Edge { start, end, curve });
    }
    let nf = l.surfaces.len();
    let mut tris_of: Vec<Vec<usize>> = vec![Vec::new(); nf];
    for (t, &f) in l.tri_face.iter().enumerate() {
        tris_of[f].push(t);
    }
    let corners = |t: usize| tv[t].map(|i| l.pos[i as usize]);
    let mut faces = Vec::with_capacity(nf);
    for f in 0..nf {
        let (surface, same_sense) = match l.surfaces[f] {
            Some(s) => {
                let along: f64 = tris_of[f]
                    .iter()
                    .map(|&t| {
                        let [a, b, c] = corners(t);
                        dot(cross(sub(b, a), sub(c, a)), s.normal(scale(add(add(a, b), c), 1.0 / 3.0)))
                    })
                    .sum();
                let pts: Vec<V3> = tris_of[f].iter().flat_map(|&t| corners(t)).collect();
                // a sphere with no edges to keep clear of stays upright
                let rim: Vec<V3> = l.loops[f].iter().filter(|_| turn).flatten().flat_map(|&(e, _)| l.edges[e].iter().copied()).collect();
                (placed(&s, &pts, &rim), along >= 0.0)
            }
            None => {
                // a facet with no height (a sliver of the mesh that could not be split away) takes any plane along it
                let p = corners(tris_of[f][0]);
                let frame = match facet_normal(p, tol) {
                    Some(n) => Frame::new(p[0], n, sub(p[1], p[0])),
                    None => {
                        let along = longest_edge(p).1;
                        Frame::new(p[0], perp(along), along)
                    }
                };
                (FaceSurface::Plane { frame }, true)
            }
        };
        faces.push(Face { surface, same_sense, loops: l.loops[f].clone(), body: body[tris_of[f][0]], fit: l.surfaces[f] });
    }
    Brep { tolerance: tol, bodies, vertices, edges, faces, demoted }
}

/// A facet no taller than this times the tolerance has no plane of its own: its corners are on one line as closely
/// as their places are known.
const FLAT: f64 = 1e-4;

/// A facet's longest edge, from which corner and along what.
fn longest_edge(p: [V3; 3]) -> (usize, V3) {
    let [a, b, c] = p;
    let edges = [sub(b, a), sub(c, b), sub(a, c)];
    let mut long = (0, edges[0]);
    for (k, e) in edges.into_iter().enumerate().skip(1) {
        if norm(e) > norm(long.1) {
            long = (k, e);
        }
    }
    long
}

/// Twice a facet's area as a vector, taken at the corner its longest edge starts from.
fn area_vector(p: [V3; 3]) -> V3 {
    let (k, e) = longest_edge(p);
    let [a, b, c] = p;
    let (from, third) = [(a, c), (b, a), (c, b)][k];
    cross(e, sub(third, from))
}

/// A facet's height over its longest edge; 0 where its corners are one point.
fn facet_height(p: [V3; 3]) -> f64 {
    let long = norm(longest_edge(p).1);
    if long > 0.0 { norm(area_vector(p)) / long } else { 0.0 }
}

/// A facet's unit normal, however small the facet; None where its corners lie on one line.
fn facet_normal(p: [V3; 3], tol: f64) -> Option<V3> {
    let n = area_vector(p);
    (facet_height(p) > FLAT * tol).then(|| scale(n, 1.0 / norm(n)))
}

/// Distinct vertices (as the mesh pairs them, to 1e-6 of the diagonal), each facet with three of them, and the mesh
/// facet each came from. A sliver, a facet whose middle vertex lies on its long edge (an STL's way of filling a
/// T-junction), is dropped and the facet across that edge split at the vertex instead: the same surface, closed.
fn weld(mesh: &Mesh, watch: &Watch) -> (Vec<V3>, Vec<[u32; 3]>, Vec<usize>) {
    let grid = 1e-6 * mesh.diagonal.max(1e-300);
    let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
    let mut verts = Vec::new();
    let (mut tv, mut src) = (Vec::new(), Vec::new());
    for t in 0..mesh.count {
        let v = [0, 1, 2].map(|k| {
            let p = mesh.corner(t, k);
            let key = p.map(|c| (c / grid + 0.5).floor() as i64);
            *ids.entry(key).or_insert_with(|| {
                verts.push(p);
                (verts.len() - 1) as u32
            })
        });
        if v[0] != v[1] && v[1] != v[2] && v[0] != v[2] {
            tv.push(v);
            src.push(t);
        }
    }
    if split_slivers(&verts, &mut tv, &mut src, grid, watch) {
        tv.clear();
        src.clear();
    }
    (verts, tv, src)
}

/// Each sliver (a vertex within `flat` of the opposite, longest edge) removed, the facet across that edge split in
/// two at the vertex; repeated while any is left that can be. One that cannot (no single facet across, or a sliver
/// lying on another) stays. Returns whether every facet is a sliver.
fn split_slivers(verts: &[V3], tv: &mut Vec<[u32; 3]>, src: &mut Vec<usize>, flat: f64, watch: &Watch) -> bool {
    let p = |i: u32| verts[i as usize];
    for _ in 0..100 {
        // stopped: the caller asks again and returns Cancelled
        if watch.cancelled() {
            return false;
        }
        // the sliver's long edge as (k: from corner k to k + 1), where it is one
        let sliver = |t: &[u32; 3]| -> Option<usize> {
            let k = (0..3)
                .max_by(|&i, &j| {
                    let l = |k: usize| norm(sub(p(t[(k + 1) % 3]), p(t[k])));
                    l(i).total_cmp(&l(j))
                })
                .unwrap_or(0);
            let (a, b, c) = (p(t[k]), p(t[(k + 1) % 3]), p(t[(k + 2) % 3]));
            let e = sub(b, a);
            (norm(cross(sub(c, a), e)) <= flat * norm(e)).then_some(k)
        };
        let slivers: Vec<(usize, usize)> = (0..tv.len()).filter_map(|t| sliver(&tv[t]).map(|k| (t, k))).collect();
        if slivers.is_empty() {
            return false;
        }
        if slivers.len() == tv.len() {
            return true;
        }
        let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        for (t, v) in tv.iter().enumerate() {
            for k in 0..3 {
                by_edge.entry((v[k], v[(k + 1) % 3])).or_default().push(t);
            }
        }
        let (mut dead, mut touched) = (vec![false; tv.len()], vec![false; tv.len()]);
        let mut split = false;
        // edges the splits so far made: two splits must not make one edge twice
        let mut made: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
        for (t, k) in slivers {
            let v = tv[t];
            let (a, b, c) = (v[k], v[(k + 1) % 3], v[(k + 2) % 3]);
            let across = by_edge.get(&(b, a)).map_or(&[][..], |n| &n[..]);
            let [n] = across else { continue };
            let n = *n;
            if touched[t] || touched[n] || dead[n] {
                continue;
            }
            // n runs b to a, then d: it becomes (b, c, d) and (c, a, d)
            let w = tv[n];
            let Some(j) = (0..3).find(|&j| w[j] == b && w[(j + 1) % 3] == a) else { continue };
            let d = w[(j + 2) % 3];
            // two slivers on each other, or a vertex already joined to d (a thin face of a real solid, not a
            // T-junction: the split would lay two facets on the ones there): nothing to split
            let joined = |p: u32, q: u32| by_edge.contains_key(&(p, q)) || by_edge.contains_key(&(q, p)) || made.contains(&(p.min(q), p.max(q)));
            if d == c || joined(c, d) {
                continue;
            }
            made.insert((c.min(d), c.max(d)));
            dead[t] = true;
            touched[t] = true;
            touched[n] = true;
            tv[n] = [b, c, d];
            tv.push([c, a, d]);
            src.push(src[n]);
            dead.push(false);
            touched.push(true);
            split = true;
        }
        let keep: Vec<bool> = dead.iter().map(|d| !d).collect();
        let mut i = 0;
        tv.retain(|_| (keep[i], i += 1).0);
        let mut i = 0;
        src.retain(|_| (keep[i], i += 1).0);
        if !split {
            return false;
        }
    }
    false
}

/// Each half-edge's twin (half-edge t * 3 + k runs from corner k to k + 1), for a closed mesh. Where more than two
/// facets share an edge (bodies that touch along it), each pairs with the next facet the other way round the edge,
/// turning through its own material (behind its outward normal), so touching bodies come apart.
fn twins(verts: &[V3], tv: &[[u32; 3]]) -> Result<Vec<usize>, String> {
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::with_capacity(tv.len() * 3 / 2);
    for (t, v) in tv.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(t * 3 + k);
        }
    }
    let from = |h: usize| tv[h / 3][h % 3];
    let mut twin = vec![NONE; tv.len() * 3];
    let mut open = 0;
    for (&(a, b), hs) in &by_edge {
        let (fwd, back): (Vec<usize>, Vec<usize>) = hs.iter().partition(|&&h| from(h) == a);
        if fwd.len() != back.len() {
            if fwd.len() + back.len() == 1 {
                open += 1;
                continue;
            }
            return Err("the mesh is not manifold or not consistently oriented (an edge is used twice the same way)".into());
        }
        if fwd.len() == 1 {
            twin[fwd[0]] = back[0];
            twin[back[0]] = fwd[0];
            continue;
        }
        // round the edge: each facet's angle, and which way its material lies
        let (pa, pb) = (verts[a as usize], verts[b as usize]);
        let e = normalize(sub(pb, pa));
        let (x, y) = (perp(e), cross(e, perp(e)));
        let fan: Vec<(usize, f64, V3, V3)> = hs
            .iter()
            .map(|&h| {
                let c = verts[tv[h / 3][(h % 3 + 2) % 3] as usize];
                let w = sub(c, pa);
                let w = normalize(sub(w, scale(e, dot(w, e))));
                let n = normal_of(tv[h / 3].map(|i| verts[i as usize]));
                (h, dot(w, y).det_atan2(dot(w, x)), cross(e, w), n)
            })
            .collect();
        for &(h, ang, turn, n) in &fan {
            // turning from this facet towards -n, through its material: the way `sense` says about e
            let sense = -dot(n, turn).signum();
            // a facet at this one's own angle (a body lying on it) is a whole turn away, not none
            let into = |g: &(usize, f64, V3, V3)| match ((g.1 - ang) * sense).rem_euclid(std::f64::consts::TAU) {
                t if t <= 1e-12 => std::f64::consts::TAU,
                t => t,
            };
            // the facet that ends the material faces on along the turn (a facet lying on another, of a body
            // touching this one face to face, faces back)
            let next = fan
                .iter()
                .filter(|g| g.0 != h && (from(g.0) == a) != (from(h) == a) && dot(g.3, g.2) * sense > 0.0)
                .min_by(|p, q| into(p).total_cmp(&into(q)))
                .map(|g| g.0);
            match next {
                Some(g) => twin[h] = g,
                None => return Err("the mesh is not manifold (an edge's facets do not pair)".into()),
            }
        }
        if fan.iter().any(|&(h, ..)| twin[twin[h]] != h) {
            return Err("the mesh is not manifold (facets touching along an edge overlap)".into());
        }
    }
    match open {
        0 => Ok(twin),
        open => Err(format!("the mesh is not closed: {open} edges have one facet (holes, or T-junctions where facets meet mid-edge)")),
    }
}

fn normal_of([a, b, c]: [V3; 3]) -> V3 {
    normalize(cross(sub(b, a), sub(c, a)))
}

/// Each facet's body and each half-edge's twin, every body turned outward (positive volume). Pairing facets round
/// an edge that bodies share needs the bodies outward first, so they are first found and turned by the edges with
/// two facets alone, then paired and turned again until none turns.
fn orient(verts: &[V3], tv: &mut [[u32; 3]]) -> Result<(Vec<usize>, Vec<usize>), String> {
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::with_capacity(tv.len() * 3 / 2);
    for (t, v) in tv.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(t * 3 + k);
        }
    }
    let mut plain = vec![NONE; tv.len() * 3];
    for hs in by_edge.values() {
        if let [h, g] = hs[..] {
            plain[h] = g;
            plain[g] = h;
        }
    }
    turn_outward(verts, tv, &plain);
    for _ in 0..4 {
        let twin = twins(verts, tv)?;
        let (body, turned) = turn_outward(verts, tv, &twin);
        if !turned {
            return Ok((body, twin));
        }
    }
    Err("the mesh's bodies cannot be turned outward (facets touching along an edge overlap)".into())
}

/// Each facet's connected part over `twin` (NONE: no neighbour there), each turned outward; whether any turned.
fn turn_outward(verts: &[V3], tv: &mut [[u32; 3]], twin: &[usize]) -> (Vec<usize>, bool) {
    let mut body = vec![NONE; tv.len()];
    let (mut bodies, mut turned) = (0, false);
    for s in 0..tv.len() {
        if body[s] != NONE {
            continue;
        }
        let (mut stack, mut members) = (vec![s], vec![]);
        body[s] = bodies;
        while let Some(t) = stack.pop() {
            members.push(t);
            for k in 0..3 {
                let h = twin[t * 3 + k];
                if h != NONE && body[h / 3] == NONE {
                    body[h / 3] = bodies;
                    stack.push(h / 3);
                }
            }
        }
        if volume(verts, tv, &members) < 0.0 {
            for &t in &members {
                tv[t].swap(1, 2);
            }
            turned = true;
        }
        bodies += 1;
    }
    (body, turned)
}

/// Six times the volume the facets enclose (about their first vertex, for precision).
fn volume(verts: &[V3], tv: &[[u32; 3]], tris: &[usize]) -> f64 {
    let o = verts[tv[tris[0]][0] as usize];
    tris.iter()
        .map(|&t| {
            let [a, b, c] = tv[t].map(|i| sub(verts[i as usize], o));
            dot(a, cross(b, c))
        })
        .sum()
}

/// The point nearest `x0` on every surface (Gauss-Newton, the least-norm step, halved while it does not bring the
/// point closer; least squares past three surfaces), with how far `x0` itself is off them at most, or None when they
/// do not meet within `reach` of it, to `tol`.
/// Where a step cannot be solved, the point so far is judged.
/// Steps stop short of the surfaces only where they are tangent and the point is on both already.
fn snap(x0: V3, on: &[Surface], tol: f64, reach: f64) -> Option<(V3, f64)> {
    let worst = |x: V3| on.iter().map(|f| f.distance(x).abs()).fold(0.0, f64::max);
    let mut x = x0;
    let mut now = worst(x);
    let off = now;
    for _ in 0..50 {
        if !(now > 1e-6 * tol) {
            break;
        }
        let s: Vec<f64> = on.iter().map(|f| f.distance(x)).collect();
        let n: Vec<V3> = on.iter().map(|f| f.normal(x)).collect();
        let mut dx = if on.len() <= 3 {
            let g: Vec<Vec<f64>> = (0..n.len()).map(|i| (0..n.len()).map(|j| dot(n[i], n[j]) + if i == j { 1e-12 } else { 0.0 }).collect()).collect();
            let Some(y) = solve_n(&g, &s) else { break };
            (0..n.len()).fold([0.0; 3], |d, i| sub(d, scale(n[i], y[i])))
        } else {
            // damped: surfaces whose normals agree (a plane tangent to a cylinder) leave a direction free
            let mut a = [[1e-12, 0.0, 0.0], [0.0, 1e-12, 0.0], [0.0, 0.0, 1e-12]];
            let mut r = [0.0; 3];
            for (ni, si) in n.iter().zip(&s) {
                for i in 0..3 {
                    r[i] -= ni[i] * si;
                    for j in 0..3 {
                        a[i][j] += ni[i] * ni[j];
                    }
                }
            }
            let Some(d) = solve3(a, r) else { break };
            d
        };
        let mut halvings = 0;
        while !(worst(add(x, dx)) < now) {
            halvings += 1;
            if halvings > 40 {
                break;
            }
            dx = scale(dx, 0.5);
        }
        if halvings > 40 {
            break;
        }
        x = add(x, dx);
        now = worst(x);
    }
    (finite3(x) && now <= tol && norm(sub(x, x0)) <= reach).then_some((x, off))
}

/// Points along an edge on both surfaces: between each two, while the chord's middle strays from either by more
/// than `tol`, the middle moved onto both (at most a quarter of the chord away: a curve farther off is not this
/// boundary). None when that fails.
fn refine(p: &[V3], on: &[Surface; 2], tol: f64) -> Option<Vec<V3>> {
    fn split(a: V3, b: V3, on: &[Surface; 2], tol: f64, depth: u32, out: &mut Vec<V3>) -> Option<()> {
        let m = scale(add(a, b), 0.5);
        if on.iter().all(|f| f.distance(m).abs() <= tol) {
            out.push(b);
            return Some(());
        }
        let reach = (0.25 * norm(sub(b, a))).max(100.0 * tol);
        let m = if depth > 0 {
            snap(m, on, tol, reach)?.0
        } else {
            return None;
        };
        split(a, m, on, tol, depth - 1, out)?;
        split(m, b, on, tol, depth - 1, out)
    }
    let mut out = vec![p[0]];
    for w in p.windows(2) {
        split(w[0], w[1], on, tol, 12, &mut out)?;
    }
    Some(out)
}

/// A fitted surface placed: a cone at the face's mean height above its apex (`pts`: the face's points), where its
/// radius is, a sphere turned to have its poles and seam clear of the face's edges (`rim`: their points).
fn placed(s: &Surface, pts: &[V3], rim: &[V3]) -> FaceSurface {
    match *s {
        Surface::Plane { origin, normal } => FaceSurface::Plane { frame: Frame::new(origin, normal, perp(normal)) },
        Surface::Cylinder { axis, point, radius } => FaceSurface::Cylinder { frame: Frame::new(point, axis, perp(axis)), radius },
        Surface::Cone { axis, apex, half_angle } => {
            let h = pts.iter().map(|&p| dot(sub(p, apex), axis)).sum::<f64>() / pts.len().max(1) as f64;
            FaceSurface::Cone { frame: Frame::new(add(apex, scale(axis, h)), axis, perp(axis)), radius: h * half_angle.det_tan(), half_angle }
        }
        Surface::Sphere { center, radius } => FaceSurface::Sphere { frame: sphere_frame(center, pts, rim), radius },
        Surface::Torus { axis, center, major, minor } => FaceSurface::Torus { frame: Frame::new(center, axis, perp(axis)), major, minor },
    }
}

/// The frame of a face's sphere about `center`. A sphere has no axis of its own, but its parameters have two poles
/// and a seam (the half circle between them on the reference direction's side), and an edge that ends beside a pole,
/// or runs along the seam, has no certain place in them: the round of a block's corner touches the flat top just
/// where a sphere with its axis upright has its pole. So a face within a cap (every point under `CAP` from its
/// middle) has the axis square to its middle, turned to keep the poles farthest from it, and the seam behind it. A
/// larger face, which no axis may clear, keeps the upright axis where its edges stay clear of the poles, else has
/// its middle for a pole if that is clearer (a half ball on the end of a lying rod).
fn sphere_frame(center: V3, pts: &[V3], rim: &[V3]) -> Frame {
    /// The cosine of the widest cap's half angle, 75 degrees: its poles are 15 degrees clear of it at least.
    const CAP: f64 = 0.258_819_045_102_520_74;
    /// The most of the poles' direction (a cosine) an edge of a larger face may have for the axis to stay: 10 degrees.
    const CLEAR: f64 = 0.984_807_753_012_208;
    /// The axes tried for a cap, evenly over a half turn (either end of an axis is a pole).
    const TURNS: u32 = 12;
    let upright = Frame::new(center, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let toward = |q: &V3| normalize(sub(*q, center));
    let sum = pts.iter().fold([0.0; 3], |s, q| add(s, toward(q)));
    if rim.is_empty() || !(norm(sum) > 1e-9 * pts.len() as f64) {
        return upright;
    }
    let middle = normalize(sum);
    // how near an axis's poles come to the points: the largest cosine between them
    let nearest = |axis: V3, of: &[V3]| of.iter().map(|q| dot(toward(q), axis).abs()).fold(0.0, f64::max);
    if pts.iter().chain(rim).all(|q| dot(toward(q), middle) >= CAP) {
        let (e1, e2) = (perp(middle), cross(middle, perp(middle)));
        let (mut best, mut least) = (e1, f64::INFINITY);
        for k in 0..TURNS {
            let a = std::f64::consts::PI * f64::from(k) / f64::from(TURNS);
            let axis = add(scale(e1, a.det_cos()), scale(e2, a.det_sin()));
            let near = nearest(axis, pts).max(nearest(axis, rim));
            if near < least {
                (best, least) = (axis, near);
            }
        }
        return Frame::new(center, best, neg(middle));
    }
    let near = nearest(upright.axis, rim);
    if near > CLEAR && nearest(middle, rim) < near { Frame::new(center, middle, perp(middle)) } else { upright }
}

/// A known line or circle, run the way `p` goes along it, through both its end vertices exactly (they are on it to
/// the tolerance; a reader checks a vertex's gap to its edge against its own, smaller one).
fn known_curve(k: &Curve, p: &[V3]) -> EdgeCurve {
    let (a, z) = (p[0], p[p.len() - 1]);
    match *k {
        Curve::Line { dir, .. } => {
            let len = norm(sub(z, a));
            let d = if len > 0.0 { scale(sub(z, a), 1.0 / len) } else { dir };
            EdgeCurve::Line { origin: a, dir: d, length: len.max(1e-12) }
        }
        Curve::Circle { centre, axis, radius } => {
            // an arc: the circle through its ends and its middle, on the known one
            let mid = if p.len() >= 3 { p[p.len() / 2] } else { k.project(scale(add(a, z), 0.5)) };
            let (centre, axis, radius) = match circle(a, mid, z) {
                Some((c, n, r)) if a != z && dot(n, axis).abs() > 0.5 => (c, if dot(n, axis) >= 0.0 { n } else { neg(n) }, r),
                _ => (centre, axis, radius),
            };
            let turn: f64 = p.windows(2).map(|w| dot(cross(sub(w[0], centre), sub(w[1], centre)), axis)).sum();
            let ax = if turn >= 0.0 { axis } else { neg(axis) };
            EdgeCurve::Circle { frame: Frame::new(centre, ax, sub(p[0], centre)), radius }
        }
    }
}

/// The curve through `p` in order: a line or a circle when every point is within `tol` of one, else a cubic
/// B-spline through them.
fn curve_through(p: &[V3], on: Option<&[Surface; 2]>, tol: f64) -> EdgeCurve {
    let (a, z) = (p[0], p[p.len() - 1]);
    let d = sub(z, a);
    let len = norm(d);
    if len > tol && p.iter().all(|&q| norm(cross(sub(q, a), d)) / len <= tol) {
        return EdgeCurve::Line { origin: a, dir: scale(d, 1.0 / len), length: len };
    }
    if p.len() >= 3 {
        let n = p.len() - 1;
        let closed = len <= tol;
        let (i, j) = if closed { (n / 3, 2 * n / 3) } else { (n / 2, n) };
        if let Some((c, ax, rad)) = circle(p[0], p[i], p[j]) {
            let fits = p.iter().all(|&q| dot(sub(q, c), ax).abs() <= tol && (norm(sub(q, c)) - rad).abs() <= tol);
            // and turns one way: every step goes round the axis the same way
            let one_way = p.windows(2).all(|w| dot(cross(sub(w[0], c), sub(w[1], c)), ax) > 0.0);
            if fits && one_way && i > 0 && j > i {
                return EdgeCurve::Circle { frame: Frame::new(c, ax, sub(p[0], c)), radius: rad };
            }
        }
    }
    bspline(p, on, tol)
}

/// The cubic (or lower) B-spline through every point, at chord-length parameters with knots by averaging (The NURBS
/// Book 9.8).
fn bspline(p: &[V3], on: Option<&[Surface; 2]>, tol: f64) -> EdgeCurve {
    let n = p.len();
    let deg = 3.min(n - 1);
    let mut t = vec![0.0; n];
    for k in 1..n {
        t[k] = t[k - 1] + norm(sub(p[k], p[k - 1])).max(1e-300);
    }
    let total = t[n - 1];
    t.iter_mut().for_each(|v| *v /= total);
    let mut knots = vec![0.0; deg + 1];
    for j in 1..n - deg {
        knots.push(t[j..j + deg].iter().sum::<f64>() / deg as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, deg + 1));
    // the cubic where it stays on both surfaces between its points (it can swing out where they bunch up)
    let ctrl = if deg <= 1 {
        Some(p.to_vec())
    } else {
        interpolate(&knots, deg, &t, p).filter(|c| {
            on.is_none_or(|on| {
                t.windows(2).all(|w| {
                    let q = eval(&knots, deg, c, 0.5 * (w[0] + w[1]));
                    on.iter().all(|f| f.distance(q).abs() <= tol)
                })
            })
        })
    };
    match ctrl {
        Some(control) => EdgeCurve::BSpline { degree: deg, control, knots },
        // a singular system, or a cubic that strays: the polyline through them, as close as the points are
        None => {
            let mut knots = vec![0.0];
            knots.extend(t.iter().copied());
            knots.push(1.0);
            EdgeCurve::BSpline { degree: 1, control: p.to_vec(), knots }
        }
    }
}

/// The control points of the B-spline through `p` at parameters `t`: the collocation system is banded (a row's
/// nonzeros are one span's deg + 1 basis functions), solved by elimination within the band without pivoting, which
/// it needs none of (The NURBS Book 9.2.1).
fn interpolate(knots: &[f64], deg: usize, t: &[f64], p: &[V3]) -> Option<Vec<V3>> {
    let n = p.len();
    let rows: Vec<(usize, Vec<f64>)> = t.iter().map(|&u| basis(knots, deg, n, u)).collect();
    let bw = rows.iter().enumerate().map(|(i, (s, _))| (i as isize - *s as isize).unsigned_abs().max((*s + deg).abs_diff(i))).max().unwrap_or(0);
    let width = 2 * bw + 1;
    let mut a = vec![0.0; n * width];
    let at = |i: usize, k: usize| i * width + k + bw - i;
    for (i, (s, nb)) in rows.iter().enumerate() {
        for (j, &v) in nb.iter().enumerate() {
            a[at(i, s + j)] = v;
        }
    }
    let mut x = p.to_vec();
    for j in 0..n {
        let piv = a[at(j, j)];
        if !(piv.abs() > 1e-14) {
            return None;
        }
        for i in j + 1..n.min(j + bw + 1) {
            let f = a[at(i, j)] / piv;
            if f == 0.0 {
                continue;
            }
            for k in j..n.min(j + bw + 1) {
                a[at(i, k)] -= f * a[at(j, k)];
            }
            x[i] = sub(x[i], scale(x[j], f));
        }
    }
    for j in (0..n).rev() {
        let mut v = x[j];
        for k in j + 1..n.min(j + bw + 1) {
            v = sub(v, scale(x[k], a[at(j, k)]));
        }
        x[j] = scale(v, 1.0 / a[at(j, j)]);
    }
    x.iter().all(|&q| finite3(q)).then_some(x)
}

/// The B-spline's point at u.
fn eval(knots: &[f64], deg: usize, ctrl: &[V3], u: f64) -> V3 {
    let (first, nb) = basis(knots, deg, ctrl.len(), u);
    nb.iter().enumerate().fold([0.0; 3], |s, (j, &w)| add(s, scale(ctrl[first + j], w)))
}

/// The deg + 1 basis functions not zero at u, and the first one's control point (Cox-de Boor; u = 1 is the last
/// span's end).
fn basis(knots: &[f64], deg: usize, n: usize, u: f64) -> (usize, Vec<f64>) {
    let mut span = deg;
    while span < n - 1 && knots[span + 1] <= u {
        span += 1;
    }
    let mut nb = vec![0.0; deg + 1];
    nb[0] = 1.0;
    let (mut left, mut right) = (vec![0.0; deg + 1], vec![0.0; deg + 1]);
    for j in 1..=deg {
        left[j] = u - knots[span + 1 - j];
        right[j] = knots[span + j] - u;
        let mut saved = 0.0;
        for k in 0..j {
            let den = right[k + 1] + left[j - k];
            let tmp = if den != 0.0 { nb[k] / den } else { 0.0 };
            nb[k] = saved + right[k + 1] * tmp;
            saved = left[j - k] * tmp;
        }
        nb[j] = saved;
    }
    (span - deg, nb)
}

/// The circle through three points: its centre, unit normal (turning a to b to c) and radius.
fn circle(a: V3, b: V3, c: V3) -> Option<(V3, V3, f64)> {
    let (u, v) = (sub(b, a), sub(c, a));
    let n = cross(u, v);
    let nn = dot(n, n);
    if !(nn > 1e-24 * dot(u, u) * dot(v, v)) {
        return None;
    }
    let off = scale(add(scale(cross(n, u), dot(v, v)), scale(cross(v, n), dot(u, u))), 0.5 / nn);
    let centre = add(a, off);
    Some((centre, scale(n, 1.0 / nn.sqrt()), norm(off)))
}

/// A line or a circle where two surfaces meet.
#[derive(Clone, Copy, Debug)]
enum Curve {
    Line { at: V3, dir: V3 },
    Circle { centre: V3, axis: V3, radius: f64 },
}

/// A surface's section in a plane of 2D coordinates: a line (a point and a unit direction) or a circle.
#[derive(Clone, Copy)]
enum Section {
    Line([f64; 2], [f64; 2]),
    Circle([f64; 2], f64),
}

impl Curve {
    /// The curve through both points, within `tol`: as it is, or moved to them along its own direction (a line) or
    /// axis (a circle, to their height and radius).
    fn through(&self, a: V3, b: V3, tol: f64) -> Option<Curve> {
        let on = |k: &Curve| [a, b].iter().all(|&q| norm(sub(k.project(q), q)) <= tol);
        if on(self) {
            return Some(*self);
        }
        let moved = match *self {
            Curve::Line { dir, .. } => Curve::Line { at: a, dir },
            Curve::Circle { centre, axis, .. } => {
                let (ha, hb) = (dot(sub(a, centre), axis), dot(sub(b, centre), axis));
                let centre = add(centre, scale(axis, 0.5 * (ha + hb)));
                let radial = |q: V3| norm(sub(sub(q, centre), scale(axis, dot(sub(q, centre), axis))));
                Curve::Circle { centre, axis, radius: 0.5 * (radial(a) + radial(b)) }
            }
        };
        on(&moved).then_some(moved)
    }

    fn project(&self, q: V3) -> V3 {
        match *self {
            Curve::Line { at, dir } => add(at, scale(dir, dot(sub(q, at), dir))),
            Curve::Circle { centre, axis, radius } => {
                let d = sub(q, centre);
                let rad = sub(d, scale(axis, dot(d, axis)));
                let u = if norm(rad) > 1e-300 { normalize(rad) } else { perp(axis) };
                add(centre, scale(u, radius))
            }
        }
    }

    /// Where two surfaces meet along points `p`, when that is a line or a circle: coaxial surfaces of revolution (a
    /// plane square to the axis among them) meet in circles, where their profiles in (height, radius) meet; surfaces
    /// along one direction (planes, cylinders) in lines, where their sections square to it meet. Tangent ones too:
    /// the profiles' meeting is solved in closed form, so a fillet's edge is its tangent circle or line, not points
    /// scattered across the band where the two surfaces are within the tolerance of each other.
    fn meeting(a: &Surface, b: &Surface, p: &[V3], tol: f64) -> Option<Curve> {
        let mean = scale(p.iter().fold([0.0; 3], |s, &q| add(s, q)), 1.0 / p.len() as f64);
        let extent = p.iter().map(|&q| norm(sub(q, mean))).fold(1000.0 * tol, f64::max);
        let parallel = |u: V3, v: V3| norm(cross(u, v)) * extent <= tol;
        let square = |u: V3, v: V3| dot(u, v).abs() * extent <= tol;
        let curve = Self::revolved(a, b, mean, tol, &parallel).or_else(|| Self::extruded(a, b, mean, tol, &parallel, &square))?;
        // it must be this edge: through its points
        p.iter().all(|&q| norm(sub(curve.project(q), q)) <= 100.0 * tol).then_some(curve)
    }

    /// Coaxial surfaces of revolution: a circle about the axis, where their profiles (height, radius) meet.
    fn revolved(a: &Surface, b: &Surface, mean: V3, tol: f64, parallel: &dyn Fn(V3, V3) -> bool) -> Option<Curve> {
        use Surface::*;
        // the axis: a cylinder's, cone's or torus's, else a plane's normal through a sphere's centre, or two spheres'
        let axis_of = |s: &Surface| match *s {
            Cylinder { axis, point, .. } => Some((point, axis)),
            Cone { axis, apex, .. } => Some((apex, axis)),
            Torus { axis, center, .. } => Some((center, axis)),
            _ => None,
        };
        let (o, ax) = match (axis_of(a).or(axis_of(b)), a, b) {
            (Some(x), _, _) => x,
            (None, Plane { normal, .. }, Sphere { center, .. }) | (None, Sphere { center, .. }, Plane { normal, .. }) => (*center, *normal),
            (None, Sphere { center: c1, .. }, Sphere { center: c2, .. }) => (*c1, normalize(sub(*c2, *c1))),
            _ => return None,
        };
        if !finite3(ax) {
            return None;
        }
        let on_axis = |q: V3| {
            let d = sub(q, o);
            norm(sub(d, scale(ax, dot(d, ax)))) <= tol
        };
        let height = |q: V3| dot(sub(q, o), ax);
        let profile = |s: &Surface| -> Option<Section> {
            match *s {
                Plane { origin, normal } if parallel(normal, ax) => Some(Section::Line([height(origin), 0.0], [0.0, 1.0])),
                Cylinder { axis, point, radius } if parallel(axis, ax) && on_axis(point) => Some(Section::Line([0.0, radius], [1.0, 0.0])),
                Cone { axis, apex, half_angle } if parallel(axis, ax) && on_axis(apex) => {
                    let s = dot(axis, ax).signum();
                    Some(Section::Line([height(apex), 0.0], [s * half_angle.det_cos(), half_angle.det_sin()]))
                }
                Sphere { center, radius } if on_axis(center) => Some(Section::Circle([height(center), 0.0], radius)),
                Torus { axis, center, major, minor } if parallel(axis, ax) && on_axis(center) => {
                    Some(Section::Circle([height(center), major], minor))
                }
                _ => None,
            }
        };
        let (pa, pb) = (profile(a)?, profile(b)?);
        let z = height(mean);
        let near = [z, norm(sub(sub(mean, o), scale(ax, z)))];
        let [z, r] = meet(pa, pb, near, tol)?;
        (r > tol).then(|| Curve::Circle { centre: add(o, scale(ax, z)), axis: ax, radius: r })
    }

    /// Surfaces along one direction (planes along it, cylinders about it): a line along it, where their sections
    /// square to it meet.
    fn extruded(a: &Surface, b: &Surface, mean: V3, tol: f64, parallel: &dyn Fn(V3, V3) -> bool, square: &dyn Fn(V3, V3) -> bool) -> Option<Curve> {
        use Surface::*;
        let dir = match (a, b) {
            (Cylinder { axis, .. }, _) | (_, Cylinder { axis, .. }) => *axis,
            (Plane { normal: n1, .. }, Plane { normal: n2, .. }) => normalize(cross(*n1, *n2)),
            _ => return None,
        };
        if !finite3(dir) {
            return None;
        }
        let (e1, e2) = (perp(dir), cross(dir, perp(dir)));
        let flat = |q: V3| [dot(sub(q, mean), e1), dot(sub(q, mean), e2)];
        let section = |s: &Surface| -> Option<Section> {
            match *s {
                // a plane along the direction: its normal square to it
                Plane { origin, normal } if square(normal, dir) => {
                    let along = normalize(cross(normal, dir));
                    Some(Section::Line(flat(origin), [dot(along, e1), dot(along, e2)]))
                }
                Cylinder { axis, point, radius } if parallel(axis, dir) => Some(Section::Circle(flat(point), radius)),
                _ => None,
            }
        };
        let [u, v] = meet(section(a)?, section(b)?, [0.0, 0.0], tol)?;
        Some(Curve::Line { at: add(mean, add(scale(e1, u), scale(e2, v))), dir })
    }
}

/// Where two sections meet nearest `near`; where they touch, or cross within `tol` of touching (fits of tangent
/// surfaces), the touching point.
fn meet(a: Section, b: Section, near: [f64; 2], tol: f64) -> Option<[f64; 2]> {
    let dist = |p: [f64; 2]| (p[0] - near[0]).det_hypot(p[1] - near[1]);
    let nearer = |p: [f64; 2], q: [f64; 2]| if dist(p) <= dist(q) { p } else { q };
    match (a, b) {
        (Section::Line(p, d), Section::Line(q, e)) => {
            let den = d[0] * e[1] - d[1] * e[0];
            if den.abs() < 1e-12 {
                return None;
            }
            let t = ((q[0] - p[0]) * e[1] - (q[1] - p[1]) * e[0]) / den;
            Some([p[0] + t * d[0], p[1] + t * d[1]])
        }
        (Section::Line(p, d), Section::Circle(c, r)) | (Section::Circle(c, r), Section::Line(p, d)) => {
            let t = (c[0] - p[0]) * d[0] + (c[1] - p[1]) * d[1];
            let foot = [p[0] + t * d[0], p[1] + t * d[1]];
            let h = (c[0] - foot[0]).det_hypot(c[1] - foot[1]);
            if h > r + tol {
                return None;
            }
            let s = if r - h <= tol { 0.0 } else { (r * r - h * h).sqrt() };
            Some(nearer([foot[0] + s * d[0], foot[1] + s * d[1]], [foot[0] - s * d[0], foot[1] - s * d[1]]))
        }
        (Section::Circle(c1, r1), Section::Circle(c2, r2)) => {
            let (dx, dy) = (c2[0] - c1[0], c2[1] - c1[1]);
            let d = dx.det_hypot(dy);
            if d < 1e-12 {
                return None;
            }
            let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
            let touching = (d - (r1 + r2)).abs() <= tol || (d - (r1 - r2).abs()).abs() <= tol;
            if !touching && (d > r1 + r2 || d < (r1 - r2).abs()) {
                return None;
            }
            let h = if touching { 0.0 } else { (r1 * r1 - a * a).max(0.0).sqrt() };
            let m = [c1[0] + a * dx / d, c1[1] + a * dy / d];
            Some(nearer([m[0] - h * dy / d, m[1] + h * dx / d], [m[0] + h * dy / d, m[1] - h * dx / d]))
        }
    }
}
